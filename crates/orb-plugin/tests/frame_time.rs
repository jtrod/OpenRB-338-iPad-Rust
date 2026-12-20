//! The editors' frame time (task-351), measured headless: egui's pass, its tessellation and the
//! part textures rasterized in the frame (`flush_part_textures`), for a steady frame and for a
//! resize (the window grows by a few points each frame, as a host's drag does), for the
//! instrument's editor and the PCF's. The GPU's share (texture upload, drawing) is not in it.
//!
//! ```text
//! cargo test --release -p orb-plugin --test frame_time -- --ignored --nocapture
//! ```
//!
//! Not ignored: [`a_host_resize_never_draws_coarser_after_it_stops`], the images a window
//! draws through a host's resize and after it.

use std::sync::Arc;
use std::time::Instant;

use egui::{Pos2, RawInput, Rect, Vec2};
use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::*;
use orb_plugin::editor::{DEFAULT_SIZE, editor_app};
use orb_plugin::fx::{Effect, FxParams};
use orb_plugin::fx_editor::{FxApp, size};
use orb_plugin::instance::OrbParams;
use orb_ui::settings::Settings;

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

/// A frame's input in a window of `s` points at a pixel density of 2 (as a host window gives
/// it, from the first frame on) at egui time `t`.
fn raw(s: Vec2, t: f64) -> RawInput {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, s)),
        time: Some(t),
        ..Default::default()
    };
    // as egui-baseview gives them (`window.rs`: the size and the scale in the viewport too)
    let v = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    v.native_pixels_per_point = Some(2.0);
    v.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, s));
    input
}

/// Frames of `draw` in a context at `sizes` (one frame each, 1/60 s apart); the milliseconds of
/// each (the pass and its tessellation at a pixel density of 2).
fn frames(
    ctx: &egui::Context,
    t: &mut f64,
    sizes: &[Vec2],
    draw: &mut dyn FnMut(&mut egui::Ui),
) -> Vec<f64> {
    let mut out = Vec::new();
    for &s in sizes {
        *t += 1.0 / 60.0;
        let input = raw(s, *t);
        let t0 = Instant::now();
        let mut o = ctx.run_ui(input, |ui| draw(ui));
        let shapes = std::mem::take(&mut o.shapes);
        let _ = ctx.tessellate(shapes, 2.0);
        o.textures_delta.clear();
        out.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    out
}

fn stats(xs: &[f64]) -> String {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    format!(
        "mean {mean:.2} ms, median {:.2}, max {:.2}",
        v[v.len() / 2],
        v[v.len() - 1]
    )
}

/// The steady frames at the size `s`, after warming up, and a resize from `s` growing by
/// `step` points a frame for 60 frames, then 30 frames at the end size (the settle).
fn measure(name: &str, s: Vec2, step: Vec2, draw: &mut dyn FnMut(&mut egui::Ui)) {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let mut t = 0.0;
    frames(&ctx, &mut t, &vec![s; 30], draw);
    let steady = frames(&ctx, &mut t, &vec![s; 120], draw);
    let sizes: Vec<Vec2> = (1..=60).map(|k| s + step * k as f32).collect();
    let resize = frames(&ctx, &mut t, &sizes, draw);
    let end = *sizes.last().unwrap();
    let settle = frames(&ctx, &mut t, &vec![end; 30], draw);
    eprintln!("FRAME {name} steady: {}", stats(&steady));
    eprintln!("FRAME {name} resize: {}", stats(&resize));
    eprintln!("FRAME {name} after the resize: {}", stats(&settle));
}

#[test]
#[ignore]
fn the_editors_frame_time() {
    let params = Arc::new(OrbParams::new());
    let gui = GuiContext::new(Arc::new(Host));
    let mut app = editor_app(params, gui, Settings::default());
    let s = Vec2::new(DEFAULT_SIZE.0 as f32, DEFAULT_SIZE.1 as f32);
    measure("instrument", s, Vec2::new(4.0, 3.0), &mut |ui| app.show(ui));
    let p = Arc::new(FxParams::new(Effect::Pcf));
    let mut fx = FxApp::new(p);
    fx.set_gui(GuiContext::new(Arc::new(Host)));
    let (w, h) = size(Effect::Pcf);
    let s = Vec2::new(w as f32, h as f32);
    measure("PCF", s, Vec2::new(2.0, 3.0), &mut |ui| fx.show(ui));
}

/// One editor window: a new egui context (a new window has its own GPU textures) drawing
/// `draw` at the size `s` for 60 frames (a millisecond apart: the time is the frames' own). The
/// first fully painted frame is the first whose textured meshes all show a real image (no
/// 1 x 1 placeholder of a part still to be rasterized) and are as many as the 60th frame's.
/// Returns the milliseconds from the start to the end of that frame, its number, and the
/// images of the 60th frame.
fn open(s: Vec2, draw: &mut dyn FnMut(&mut egui::Ui)) -> (f64, usize, usize) {
    let mut seen = Vec::new();
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let mut sizes: std::collections::HashMap<egui::TextureId, [usize; 2]> = Default::default();
    let t0 = Instant::now();
    let mut t = 0.0;
    for _ in 1..=60 {
        t += 1.0 / 60.0;
        let input = raw(s, t);
        let mut o = ctx.run_ui(input, |ui| draw(ui));
        for (id, ds) in &o.textures_delta.set {
            for d in ds {
                if d.pos.is_none() {
                    sizes.insert(*id, d.image.size());
                }
            }
        }
        o.textures_delta.clear();
        let prims = ctx.tessellate(o.shapes, 2.0);
        let mut images = 0;
        let mut blank = 0;
        for p in &prims {
            if let egui::epaint::Primitive::Mesh(m) = &p.primitive
                && m.texture_id != egui::TextureId::default()
            {
                match sizes.get(&m.texture_id) {
                    Some(sz) if sz[0] > 1 || sz[1] > 1 => images += 1,
                    _ => blank += 1,
                }
            }
        }
        seen.push((t0.elapsed().as_secs_f64() * 1000.0, images, blank));
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let full = seen.last().unwrap().1;
    let (n, &(ms, _, _)) = seen
        .iter()
        .enumerate()
        .find(|(_, (_, i, b))| *b == 0 && *i >= full)
        .unwrap();
    // the sleeps are not the editor's
    (ms - n as f64, n + 1, full)
}

/// A window's drawing.
type Draw<'a> = &'a mut dyn FnMut(&mut egui::Ui);

/// Makes a window's drawing (a new editor each call).
type MakeDraw = Box<dyn FnMut() -> Box<dyn FnMut(&mut egui::Ui)>>;

/// The time from a window's opening to its first fully painted frame, for a first open and for
/// a second one in the same process (an editor closed and opened again, another instance).
#[test]
#[ignore]
fn the_editors_open_time() {
    let mut cases: Vec<(String, Vec2, MakeDraw)> = Vec::new();
    cases.push((
        "instrument".into(),
        Vec2::new(DEFAULT_SIZE.0 as f32, DEFAULT_SIZE.1 as f32),
        Box::new(|| {
            let params = Arc::new(OrbParams::new());
            let gui = GuiContext::new(Arc::new(Host));
            let mut app = editor_app(params, gui, Settings::default());
            Box::new(move |ui: &mut egui::Ui| app.show(ui))
        }),
    ));
    for e in [
        Effect::Pcf,
        Effect::Distortion,
        Effect::Delay,
        Effect::Compressor,
    ] {
        let (w, h) = size(e);
        cases.push((
            format!("{e:?}"),
            Vec2::new(w as f32, h as f32),
            Box::new(move || {
                let mut fx = FxApp::new(Arc::new(FxParams::new(e)));
                fx.set_gui(GuiContext::new(Arc::new(Host)));
                Box::new(move |ui: &mut egui::Ui| fx.show(ui))
            }),
        ));
    }
    for (name, s, make) in &mut cases {
        let (ms1, n1, full) = open(*s, &mut make());
        // the full sizes after the previews are rasterized on a background thread: a reopen
        // comes later than they do
        std::thread::sleep(std::time::Duration::from_secs(3));
        let (ms2, n2, imgs) = open(*s, &mut make());
        eprintln!(
            "OPEN {name}: first open {ms1:.1} ms ({n1} frames, {full} images), again {ms2:.1} ms \
             ({n2} frames, {imgs} images)"
        );
    }
    let (n, bytes) = orb_ui::app::raster_cache_stats();
    eprintln!(
        "OPEN the process's images: {n}, {:.1} MB",
        bytes as f64 / 1e6
    );
}

/// The images a frame draws: the pixels of its meshes' textures, each at most the pixels the
/// mesh covers (a texture larger than its mesh, another size of the same image, is as sharp as
/// the exact one), and the meshes drawn with a 1 x 1 placeholder (a part still to be
/// rasterized). `sizes` keeps each texture's image size from the frames' deltas.
fn drawn(
    mut o: egui::FullOutput,
    ctx: &egui::Context,
    sizes: &mut std::collections::HashMap<egui::TextureId, [usize; 2]>,
) -> (usize, usize) {
    for (id, ds) in &o.textures_delta.set {
        for d in ds {
            if d.pos.is_none() {
                sizes.insert(*id, d.image.size());
            }
        }
    }
    o.textures_delta.clear();
    let (mut pixels, mut blank) = (0, 0);
    for p in ctx.tessellate(o.shapes, 2.0) {
        if let egui::epaint::Primitive::Mesh(m) = &p.primitive
            && m.texture_id != egui::TextureId::default()
        {
            match sizes.get(&m.texture_id) {
                Some(sz) if sz[0] > 1 || sz[1] > 1 => {
                    let r = m.calc_bounds();
                    let w = sz[0].min((r.width() * 2.0) as usize);
                    let h = sz[1].min((r.height() * 2.0) as usize);
                    pixels += w * h;
                }
                _ => blank += 1,
            }
        }
    }
    (pixels, blank)
}

/// Draws frames at `s` until the window's images are final: no background rasterization in
/// flight before a frame ([`orb_ui::app::background_rasters`]: its images are set or in the
/// process's cache) nor after it (the frame started none), no placeholder, and the same images as
/// the frame before. Each frame is pushed to `got`. Waits by that count, not by time: a slow
/// machine takes more frames, with the same images (task-359). `limit` bounds the wait (a hang is a
/// failure, not a pass).
fn until_final(
    frame: &mut dyn FnMut(Vec2) -> (usize, usize),
    s: Vec2,
    got: &mut Vec<(usize, usize)>,
    what: &str,
) {
    let limit = Instant::now() + std::time::Duration::from_secs(300);
    loop {
        // none in flight before the frame, and none it started
        let before = orb_ui::app::background_rasters() == 0;
        let d = frame(s);
        let idle = before && orb_ui::app::background_rasters() == 0;
        let same = got.last() == Some(&d);
        got.push(d);
        if idle && same && d.1 == 0 {
            return;
        }
        assert!(
            Instant::now() < limit,
            "{what}: the images never settled: {got:?}"
        );
        if !idle {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// The user's check of 2026-12-02 (a recording of REAPER's FX window dragged larger: the
/// Delay's panel sharp during the drag, then blurred for a second after the release, then
/// sharp): a host resizes the window by a series of sizes, a frame each (REAPER's window edge:
/// setSize, the editor's frames at each size), then stops. From the stop on, the images drawn
/// never get coarser (their pixels never go down from one frame to the next) and no part is a
/// placeholder, until the exact size replaces the old images (more pixels than at the stop).
/// A frame's pixels are [`drawn`]'s: each mesh's texture capped at the pixels it covers.
/// For the Delay's editor and the instrument's, each at sizes no other test draws (the
/// process's cache is shared).
///
/// A slow machine (task-359: the CI's Linux runner, where the instrument's 427 parts took
/// longer than the 2 s of egui time after which the old textures gave way to previews): the
/// background rasterization is held for [`HELD_FRAMES`] frames after the stop (4 s of egui time),
/// then let go; the test waits for it by count, not by time, so it draws the same frames on
/// any machine.
#[test]
fn a_host_resize_never_draws_coarser_after_it_stops() {
    let p = Arc::new(FxParams::new(Effect::Delay));
    let mut fx = FxApp::new(p);
    fx.set_gui(GuiContext::new(Arc::new(Host)));
    let (w, h) = size(Effect::Delay);
    let delay = Vec2::new(w as f32, h as f32) * 0.5 + Vec2::new(3.0, 7.0);
    let params = Arc::new(OrbParams::new());
    let gui = GuiContext::new(Arc::new(Host));
    let mut app = editor_app(params, gui, Settings::default());
    let inst = Vec2::new(DEFAULT_SIZE.0 as f32, DEFAULT_SIZE.1 as f32) + Vec2::new(5.0, 3.0);
    let cases: [(&str, Vec2, Vec2, Draw); 2] = [
        ("Delay", delay, Vec2::new(9.0, 11.0), &mut |ui| fx.show(ui)),
        ("instrument", inst, Vec2::new(7.0, 5.0), &mut |ui| {
            app.show(ui)
        }),
    ];
    for (name, start, step, draw) in cases {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut sizes = Default::default();
        let mut t = 0.0;
        let mut frame = |s: Vec2| {
            t += 1.0 / 60.0;
            let o = ctx.run_ui(raw(s, t), |ui| draw(ui));
            drawn(o, &ctx, &mut sizes)
        };
        // opened and settled: every part at its exact size (the previews refined)
        until_final(&mut frame, start, &mut Vec::new(), name);
        // the drag: 40 sizes, growing
        let mut end = start;
        for k in 1..=40 {
            end = start + step * k as f32;
            frame(end);
        }
        // the stop, on a slow machine: the exact sizes come after HELD_FRAMES frames
        orb_ui::app::hold_background_rasters(true);
        let mut got: Vec<_> = (0..HELD_FRAMES).map(|_| frame(end)).collect();
        orb_ui::app::hold_background_rasters(false);
        until_final(&mut frame, end, &mut got, name);
        eprintln!(
            "RESIZE {name}: {} frames after the stop, pixels {} at the stop, {} at the end",
            got.len(),
            got[0].0,
            got.last().unwrap().0
        );
        for (i, w) in got.windows(2).enumerate() {
            // a part's exact size may differ by a pixel between two frames (its rect's rounding):
            // 0.5%; a preview is many times coarser (1 pixel per panel pixel)
            assert!(
                w[1].0 as f64 >= w[0].0 as f64 * 0.995,
                "{name}: frame {} after the stop draws coarser images: {:?}",
                i + 1,
                &got[..=i + 1]
            );
        }
        assert!(
            got.iter().all(|d| d.1 == 0),
            "{name}: a placeholder: {got:?}"
        );
        assert!(
            got.last().unwrap().0 > got[0].0,
            "{name}: the exact size never replaced the old images: {got:?}"
        );
    }
}

/// The frames [`a_host_resize_never_draws_coarser_after_it_stops`] draws after the stop before
/// the background rasterization starts: 4 s of egui time (1/60 s a frame), more than a resize's
/// settling and the 2 s after which the old textures gave way to previews before task-359.
const HELD_FRAMES: usize = 240;
