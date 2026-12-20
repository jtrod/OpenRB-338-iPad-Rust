//! An effect plugin's editor (task-351) in a window of its own, for looking at it and for
//! screenshots without a host:
//!
//! ```text
//! cargo run --release -p orb-plugin --example fx_preview -- pcf|dist|delay|comp
//!     [--click X,Y]... [--screenshot OUT.png]
//! ```
//!
//! The window is the editor's size (`orb_plugin::fx_editor::size`). A stand-in host applies the
//! parameters the section sets at once, and the effect's process side runs on a test signal
//! (drum-like bursts) in step with the frames, so the meters move. Each `--click X,Y` clicks
//! the window at that point (in points; one click every 6 frames from frame 10, e.g. Help >
//! About); `--screenshot` saves the window after the clicks and quits.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::*;
use orb_plugin::core::HostTransport;
use orb_plugin::fx::{Effect, FxCore, FxParams};
use orb_plugin::fx_editor::{FxApp, size};

/// A host that applies a parameter change at once.
struct Host(PluginApi);

impl GuiContextInner for Host {
    fn plugin_api(&self) -> PluginApi {
        self.0
    }

    unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}

    unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
        unsafe { param._internal_set_normalized_value(normalized) };
    }

    unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}

    fn get_state(&self) -> PluginState {
        unimplemented!("not in the preview")
    }

    fn set_state(&self, _state: PluginState) {}

    fn request_restart(&self) {}
}

struct Preview {
    params: Arc<FxParams>,
    core: FxCore,
    app: FxApp,
    frames: u64,
    clicks: Vec<egui::Pos2>,
    shot: Option<PathBuf>,
    shown: u32,
}

impl Preview {
    /// A frame's worth (1/60 s) of the test signal through the process side.
    fn host(&mut self) {
        let n = 735;
        let mut l: Vec<f32> = (0..n)
            .map(|i| {
                let f = self.frames + i as u64;
                let t = (f % 11_025) as f32;
                0.7 * (-t / 1500.0).exp() * ((f as f32) * 0.07).sin()
            })
            .collect();
        let mut r = l.clone();
        let t = HostTransport {
            playing: true,
            tempo: Some(120.0),
            pos_beats: Some(self.frames as f64 * 2.0 / 44_100.0),
        };
        self.core.process(&mut l, &mut r, &self.params.values(), &t);
        self.frames += n as u64;
    }
}

impl eframe::App for Preview {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let f = self.shown as usize;
        if f < 10 {
            return;
        }
        let k = (f - 10) / 6;
        let Some(&pos) = self.clicks.get(k) else {
            return;
        };
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match (f - 10) % 6 {
            0 => raw.events.push(egui::Event::PointerMoved(pos)),
            1 => raw.events.push(button(true)),
            3 => raw.events.push(button(false)),
            _ => {}
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.host();
        self.app.show(ui);
        ui.ctx().request_repaint();
        self.shown += 1;
        let shot_at = 30.max(10 + 6 * self.clicks.len() as u32 + 24);
        if self.shown >= shot_at
            && let Some(path) = self.shot.take()
        {
            ui.ctx()
                .request_screenshot(Box::new(move |image: Arc<egui::ColorImage>| {
                    orb_ui::app::save_png(&path, &image).expect("writing the screenshot");
                    std::process::exit(0);
                }));
        }
    }
}

fn main() -> eframe::Result {
    let mut it = std::env::args().skip(1);
    let effect = match it.next().as_deref() {
        Some("pcf") => Effect::Pcf,
        Some("dist") => Effect::Distortion,
        Some("delay") => Effect::Delay,
        Some("comp") => Effect::Compressor,
        e => panic!("pcf, dist, delay or comp, not {e:?}"),
    };
    let mut clicks = Vec::new();
    let mut shot = None;
    while let Some(s) = it.next() {
        match s.as_str() {
            "--click" => {
                let v = it.next().expect("--click X,Y");
                let (x, y) = v.split_once(',').expect("X,Y");
                clicks.push(egui::pos2(x.parse().unwrap(), y.parse().unwrap()));
            }
            "--screenshot" => shot = Some(it.next().expect("--screenshot OUT.png").into()),
            s => panic!("unknown option {s}"),
        }
    }
    let params = Arc::new(FxParams::new(effect));
    let core = FxCore::new(effect, 44_100, &params.values(), params.shared.clone());
    let mut app = FxApp::new(params.clone());
    app.set_gui(GuiContext::new(Arc::new(Host(PluginApi::Vst3))));
    let (w, h) = size(effect);
    let viewport = egui::ViewportBuilder::default()
        .with_title(format!("{} (preview)", effect.name()))
        .with_inner_size([w as f32, h as f32]);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "orb-plugin fx preview",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(Preview {
                params,
                core,
                app,
                frames: 0,
                clicks,
                shot,
                shown: 0,
            }))
        }),
    )
}
