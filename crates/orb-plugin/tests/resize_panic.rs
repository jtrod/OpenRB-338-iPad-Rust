//! A background rasterization that panics (task-359's review): it is counted out of
//! `orb_ui::app::background_rasters` and marks the sizes it had failed, so the settling after a
//! resize ends and the parts take the normal path, instead of drawing their old textures
//! forever. A test binary of its own: the panic hook is process-wide.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Pos2, RawInput, Rect, Vec2};
use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::*;
use orb_plugin::fx::{Effect, FxParams};
use orb_plugin::fx_editor::{FxApp, size};
use orb_ui::app::{
    background_rasters, hold_background_rasters, panic_background_rasters, resize_settling,
};

struct Host;

impl GuiContextInner for Host {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Vst3
    }
    unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}
    unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
        unsafe { param._internal_set_normalized_value(normalized) };
    }
    unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}
    fn get_state(&self) -> PluginState {
        unimplemented!()
    }
    fn set_state(&self, _state: PluginState) {}
    fn request_restart(&self) {}
}

/// A frame's input in a window of `s` points at a pixel density of 2 at egui time `t`.
fn raw(s: Vec2, t: f64) -> RawInput {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, s)),
        time: Some(t),
        ..Default::default()
    };
    let v = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    v.native_pixels_per_point = Some(2.0);
    v.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, s));
    input
}

#[test]
fn a_panicking_background_rasterization_ends_the_settling() {
    let mut fx = FxApp::new(Arc::new(FxParams::new(Effect::Delay)));
    fx.set_gui(GuiContext::new(Arc::new(Host)));
    let (w, h) = size(Effect::Delay);
    let start = Vec2::new(w as f32, h as f32) * 0.5 + Vec2::new(11.0, 13.0);
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let mut t = 0.0;
    let mut frame = |s: Vec2| {
        t += 1.0 / 60.0;
        let mut o = ctx.run_ui(raw(s, t), |ui| fx.show(ui));
        o.textures_delta.clear();
    };
    let limit = Instant::now() + Duration::from_secs(300);
    // opened and settled, the previews refined (by count, not by time)
    loop {
        frame(start);
        if background_rasters() == 0 {
            frame(start);
            if background_rasters() == 0 {
                break;
            }
        }
        assert!(Instant::now() < limit, "the open never settled");
        std::thread::sleep(Duration::from_millis(1));
    }
    // the drag; the background rasterization held so the stop's job panics, not an earlier one
    hold_background_rasters(true);
    let mut end = start;
    for k in 1..=20 {
        end = start + Vec2::new(9.0, 11.0) * k as f32;
        frame(end);
    }
    // the stop: settling, the sizes asked for behind the old textures
    for _ in 0..60 {
        frame(end);
    }
    assert!(resize_settling(&ctx), "the stop is settling");
    assert!(background_rasters() > 0, "the stop asked for its sizes");
    panic_background_rasters(true);
    hold_background_rasters(false);
    // the panicked jobs are counted out and the settling ends (the parts take the normal path,
    // whose own background refinement panics too)
    let mut frames = 0;
    while background_rasters() > 0 || resize_settling(&ctx) {
        frame(end);
        frames += 1;
        assert!(
            Instant::now() < limit,
            "after the panic: {} in flight, settling {} ({frames} frames)",
            background_rasters(),
            resize_settling(&ctx)
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    panic_background_rasters(false);
    // and stays ended
    for _ in 0..10 {
        frame(end);
    }
    assert!(!resize_settling(&ctx));
    eprintln!("PANIC settled {frames} frames after the panic");
}
