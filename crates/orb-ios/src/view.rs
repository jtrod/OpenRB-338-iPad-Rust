//! The panel's renderer on the app's own `CAMetalLayer`: no eframe and no winit.
//! Swift owns the view, its layer and the display link; each tick it calls [`orb_view_frame`],
//! which runs one egui pass of upstream's panel ([`OrbApp::show`]) and paints it with
//! egui-wgpu on the layer, as eframe does on a window.
//!
//! Sizes cross the interface in physical pixels with the screen's scale (pixels per point), as
//! UIKit gives them (`bounds.size * contentScaleFactor`).

use std::ffi::c_void;

use egui_wgpu::wgpu;

use crate::OrbApp;

/// The renderer of one layer.
pub struct OrbView {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: egui_wgpu::Renderer,
    ctx: egui::Context,
    scale: f32,
    /// Frames drawn, for the checks.
    frames: u64,
    /// The panel's images are loaded again at the next frame ([`OrbView::reload_images`]).
    reload: bool,
}

impl OrbView {
    /// A renderer on `layer` (a `CAMetalLayer *`), `width` x `height` pixels at `scale`.
    ///
    /// # Safety
    /// `layer` is a live `CAMetalLayer` that outlives the view.
    pub unsafe fn new(
        layer: *mut c_void,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer))
        }
        .map_err(|e| format!("surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("adapter: {e}"))?;
        // downlevel limits with the adapter's texture size: wgpu's defaults (egui-wgpu's
        // request) ask for 16 inter-stage variables, which the iOS simulator's GPU lacks (15)
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("panel"),
            required_limits: limits,
            ..Default::default()
        }))
        .map_err(|e| format!("device: {e}"))?;
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or("the layer has no configuration for this adapter")?;
        // egui's colors are sRGB: a non-sRGB format, as eframe picks on Metal
        let caps = surface.get_capabilities(&adapter);
        if let Some(f) = caps.formats.iter().find(|f| !f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);
        let renderer = egui_wgpu::Renderer::new(&device, config.format, Default::default());
        let ctx = egui::Context::default();
        // as the desktop binary: always dark (task-127), images for the About and Mods windows
        ctx.set_theme(egui::ThemePreference::Dark);
        egui_extras::install_image_loaders(&ctx);
        Ok(OrbView {
            surface,
            device,
            queue,
            config,
            renderer,
            ctx,
            scale,
            frames: 0,
            reload: false,
        })
    }

    /// The layer's new size, in pixels, at `scale`.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.scale = scale;
        if width == 0 || height == 0 {
            return;
        }
        if (width, height) != (self.config.width, self.config.height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Runs one egui pass of `app`'s panel at time `now` (seconds) and paints it. `false` when
    /// no frame could be drawn this time (the layer is hidden or being resized); the next tick
    /// tries again.
    pub fn frame(&mut self, now: f64, app: &mut OrbApp) -> bool {
        if std::mem::take(&mut self.reload) {
            self.ctx.forget_all_images();
        }
        let size = egui::vec2(self.config.width as f32, self.config.height as f32) / self.scale;
        self.ctx.set_pixels_per_point(self.scale);
        let out = app.run_pass(&self.ctx, size, now);
        let jobs = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        // egui sends a texture once: its uploads reach the renderer even when this frame is not
        // drawn, or the images go missing for good (after a trip to the background, the layer
        // has no drawable for a while)
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                self.renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
        }

        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                self.free_textures(&out.textures_delta.free);
                return false;
            }
            _ => {
                self.free_textures(&out.textures_delta.free);
                return false;
            }
        };
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: out.pixels_per_point,
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let commands =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &screen);
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("panel"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        self.queue
            .submit(commands.into_iter().chain([encoder.finish()]));
        // freed after the submit, as eframe does (orb's egui-baseview fork, task-292)
        self.free_textures(&out.textures_delta.free);
        self.queue.present(texture);
        self.frames += 1;
        true
    }

    fn free_textures<'a>(&mut self, ids: impl IntoIterator<Item = &'a egui::TextureId>) {
        for id in ids {
            self.renderer.free_texture(id);
        }
    }

    /// Loads the panel's images again, into new textures, at the next frame. The host calls it
    /// when the app becomes active again: iPadOS drops GPU work sent while the app is not
    /// active, and an image uploaded then stays unfilled (drawn as garbage, magenta on the
    /// iPad).
    pub fn reload_images(&mut self) {
        self.reload = true;
    }

    /// Frames drawn so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// A renderer on `layer`; null when the GPU setup fails.
///
/// # Safety
/// `layer` is a live `CAMetalLayer *` that outlives the view.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_view_new(
    layer: *mut c_void,
    width: u32,
    height: u32,
    scale: f32,
) -> *mut OrbView {
    match unsafe { OrbView::new(layer, width, height, scale) } {
        Ok(v) => Box::into_raw(Box::new(v)),
        Err(e) => {
            eprintln!("orb_view_new: {e}");
            std::ptr::null_mut()
        }
    }
}

/// The layer's new size in pixels at `scale`.
///
/// # Safety
/// `view` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_view_resize(view: *mut OrbView, width: u32, height: u32, scale: f32) {
    unsafe { &mut *view }.resize(width, height, scale);
}

/// One frame of `app`'s panel at `now` seconds; `false` when none could be drawn this time.
///
/// # Safety
/// `view` and `app` are live; called on the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_view_frame(view: *mut OrbView, app: *mut OrbApp, now: f64) -> bool {
    unsafe { &mut *view }.frame(now, unsafe { &mut *app })
}

/// Loads the panel's images again at the next frame (the app became active again).
///
/// # Safety
/// `view` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_view_reload_images(view: *mut OrbView) {
    unsafe { &mut *view }.reload_images();
}

/// Frames drawn so far.
///
/// # Safety
/// `view` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_view_frames(view: *const OrbView) -> u64 {
    unsafe { &*view }.frames()
}

/// Frees a view. Null is ignored.
///
/// # Safety
/// `view` is null or from [`orb_view_new`], not freed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_view_free(view: *mut OrbView) {
    if !view.is_null() {
        drop(unsafe { Box::from_raw(view) });
    }
}
