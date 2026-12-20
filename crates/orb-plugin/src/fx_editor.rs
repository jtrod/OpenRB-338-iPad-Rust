//! An effect plugin's editor (task-351, `docs/plugin.md` section 14.1): orb-ui's
//! [`orb_ui::fx_view::FxView`], the effect's section of the panel under a menu bar (Help,
//! About; the compressor's Options, Stereo Link), through nice-plug's egui adapter as the
//! instrument's editor. A control the user moves sets its host parameter (one gesture), so the
//! host records and saves it; the section shows the parameters' values and the process side's
//! meter.
//!
//! The window is resizable as the instrument's (the user's request of 2026-12-02): any size of
//! at least the effect's minimum ([`min_size`]), the section letterboxed in it, a grip on the
//! section's corner that asks the host for the exact fit through the instrument's way to the
//! host ([`HostRoute`]), and the size kept in the plugin's state ([`FxParams::editor_size`]).

use std::error::Error;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::{LogicalSize, NativeSize, Size};
use nice_plug::editor::{HostMethods, SpawnedEditor};
use nice_plug::prelude::*;
use nice_plug_egui::baseview::{HandlerError, WindowSize};
use nice_plug_egui::{
    EguiEditorState, EguiNiceSettings, Frame, KeyCapture, NiceEguiApp, RepaintNotifier,
    create_egui_editor,
};
use orb_ui::fx_view::FxView;

use crate::editor::{HostRoute, OrbHandle, RepaintClock, guard};
use crate::fx::{Effect, FxParams};
use crate::instance::HostParam;
use crate::params;

/// The section's scale in the editor's default size.
pub const SCALE: f32 = 3.0;
/// How often the meters are drawn anew, seconds.
const METER_FRAME: f64 = 1.0 / 30.0;

/// The compressor's Options > Stereo Link (task-356): the parameter, the label, the tooltip.
pub const LINK_OPTION: (&str, &str, &str) = (
    "comp.link",
    "Stereo Link",
    "On: one detector over both sides and one gain for both, as ReBirth's master compressor; \
     for the master bus. Off: each side on its own, as a channel insert.",
);

/// The effect's section, with its Options.
pub fn view(effect: Effect) -> Option<FxView> {
    let mut v = FxView::new(effect.section(), effect.name()).ok()?;
    if effect == Effect::Compressor {
        let (id, label, tip) = LINK_OPTION;
        v.add_option(id, label, tip);
    }
    Some(v)
}

fn whole(v: egui::Vec2) -> (u32, u32) {
    (v.x.round() as u32, v.y.round() as u32)
}

/// The editor's default size in logical points: the section's exact fit at [`SCALE`], at least
/// the About window's room ([`FxView::default_size`]).
pub fn size(effect: Effect) -> (u32, u32) {
    whole(
        view(effect)
            .expect("the effect's section")
            .default_size(SCALE),
    )
}

/// The editor's smallest size in logical points ([`FxView::min_size`]).
pub fn min_size(effect: Effect) -> (u32, u32) {
    whole(view(effect).expect("the effect's section").min_size())
}

/// How the host may resize the editor: both ways, to any size of at least [`min_size`].
pub fn resize_hint(effect: Effect) -> ResizeHint {
    let (w, h) = min_size(effect);
    ResizeHint::RESIZABLE.with_min_max_logical_size(
        Some(LogicalSize {
            width: w as f32,
            height: h as f32,
        }),
        None,
    )
}

/// The editor of an effect plugin.
pub struct FxEditor {
    params: Arc<FxParams>,
    /// The window's scale factor last seen (logical to physical), for [`Editor::size`].
    scale: Arc<Mutex<f64>>,
}

/// The editor of the plugin's parameters `params`.
pub fn editor(params: Arc<FxParams>) -> Option<FxEditor> {
    Some(FxEditor {
        params,
        scale: Arc::new(Mutex::new(1.0)),
    })
}

impl FxEditor {
    /// The size the state keeps, or the default [`size`] (logical points), at least the
    /// minimum.
    pub fn logical_size(&self) -> (u32, u32) {
        let e = self.params.effect;
        let (mw, mh) = min_size(e);
        let (w, h) = self.params.editor_size().unwrap_or_else(|| size(e));
        (w.max(mw), h.max(mh))
    }

    fn open(
        &self,
        parent: Option<ParentWindowHandle>,
        wait_for_parent: bool,
        fallback_scale_factor: Option<f64>,
        gui_context: GuiContext,
        host: Option<HostMethods>,
    ) -> Result<SpawnedEditor<OrbHandle>, Box<dyn Error>> {
        let effect = self.params.effect;
        let (w, h) = self.logical_size();
        let state =
            EguiEditorState::from_size(Size::Logical(LogicalSize::new(w as f64, h as f64)), 1.0);
        let settings = EguiNiceSettings::new()
            .with_tile(effect.name())
            .with_resize_hint(resize_hint(effect))
            .with_graphics_config(crate::plugin_log::graphics_config());
        // the host's callbacks through a proxy, so that the grip reaches them (as the
        // instrument's editor)
        let (route, host) = match host {
            Some(h) => {
                let (route, proxy) = HostRoute::register(h.callbacks, self.scale.clone());
                if parent.is_some() {
                    route.set_parented();
                }
                let h = HostMethods {
                    callbacks: proxy,
                    main_thread_caller: h.main_thread_caller,
                };
                (Some(route), Some(h))
            }
            None => (None, None),
        };
        let mut app = FxApp::new(self.params.clone());
        app.route = route.clone();
        app.scale = Some(self.scale.clone());
        let notifier = app.notifier.clone();
        let editor = create_egui_editor(state, notifier, settings, app)
            .ok_or("the egui editor could not be made")?;
        let s = editor.spawn(
            parent,
            wait_for_parent,
            fallback_scale_factor,
            gui_context,
            host,
        )?;
        let (mw, mh) = min_size(effect);
        Ok(SpawnedEditor {
            handle: OrbHandle::new(s.handle, route, (mw as f64, mh as f64)),
            window: s.window,
        })
    }
}

impl Editor for FxEditor {
    type Handle = OrbHandle;

    fn spawn(
        &self,
        parent: Option<ParentWindowHandle>,
        wait_for_parent: bool,
        fallback_scale_factor: Option<f64>,
        gui_context: GuiContext,
        host: Option<HostMethods>,
    ) -> Result<SpawnedEditor<Self::Handle>, Box<dyn Error>> {
        guard("spawn", || {
            self.open(
                parent,
                wait_for_parent,
                fallback_scale_factor,
                gui_context,
                host,
            )
        })
        .unwrap_or_else(|e| Err(e.into()))
    }

    fn size(&self) -> NativeSize<u32> {
        let (w, h) =
            guard("size", || self.logical_size()).unwrap_or_else(|_| size(self.params.effect));
        let scale = *self.scale.lock().unwrap_or_else(|e| e.into_inner());
        NativeSize::from_size(Size::Logical(LogicalSize::new(w as f64, h as f64)), scale)
    }

    fn resize_hint(&self) -> ResizeHint {
        guard("resize_hint", || resize_hint(self.params.effect)).unwrap_or_default()
    }
}

/// The egui app of an effect plugin's editor.
pub struct FxApp {
    params: Arc<FxParams>,
    notifier: RepaintNotifier,
    clock: Option<RepaintClock>,
    gui: Option<GuiContext>,
    view: Option<FxView>,
    /// The way to the host's resize request (`None`: the window resizes itself).
    route: Option<HostRoute>,
    scale: Option<Arc<Mutex<f64>>>,
}

/// Sets the parameter `p` to `v` through the host, as one gesture; nothing when it holds `v`.
fn set_param(gui: &GuiContext, p: &HostParam, v: i32) {
    if p.value() == v {
        return;
    }
    let s = gui.param_setter();
    match p {
        HostParam::Stepped(p) => {
            s.begin_set_parameter(p);
            s.set_parameter(p, v);
            s.end_set_parameter(p);
        }
        HostParam::Continuous(p, _) => {
            s.begin_set_parameter(p);
            s.set_parameter(p, v as f32);
            s.end_set_parameter(p);
        }
    }
}

impl FxApp {
    /// The editor of the plugin's parameters `params`, before a window opens.
    pub fn new(params: Arc<FxParams>) -> Self {
        FxApp {
            params,
            notifier: RepaintNotifier::new(),
            clock: None,
            gui: None,
            view: None,
            route: None,
            scale: None,
        }
    }

    /// The host's context, through which the parameters are set.
    pub fn set_gui(&mut self, gui: GuiContext) {
        self.gui = Some(gui);
    }

    /// One frame in `ui` (for a window of the caller's: the previews and the tests); the
    /// section is made at the first.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.view.is_none() {
            self.view = view(self.params.effect);
        }
        self.frame(ui);
    }

    /// The section shown (for the tests).
    pub fn view(&self) -> Option<&FxView> {
        self.view.as_ref()
    }

    /// One frame of the view: the values in, the user's changes out to the host, and the
    /// grip's resize request to the host after the frame.
    fn frame(&mut self, ui: &mut egui::Ui) {
        let Some(view) = &mut self.view else {
            return;
        };
        let effect = self.params.effect;
        let specs = effect.params();
        // the panel's controls by their layout ids, the Options by their parameter ids
        let values: Vec<(&str, i32)> = specs
            .iter()
            .zip(self.params.params())
            .map(|(f, p)| (if f.ui.is_empty() { f.id } else { f.ui }, p.value()))
            .collect();
        let meter = self.params.shared.meter.load(Ordering::Relaxed);
        let gr = self.params.shared.gr.load(Ordering::Relaxed);
        let knob_default = |id: &str| specs.iter().find(|f| f.ui == id).map(|f| f.spec.default);
        let changes = view.show(ui, &values, meter, gr, &knob_default);
        if let Some(gui) = &self.gui {
            for (id, byte) in changes {
                let i = specs
                    .iter()
                    .position(|f| f.ui == id)
                    .or_else(|| specs.iter().position(|f| f.id == id));
                if let Some(i) = i {
                    let v = params::value_of(&specs[i].spec, byte.clamp(0, 255) as u8);
                    set_param(gui, &self.params.params()[i], v);
                }
            }
        }
        if let Some(want) = view.take_resize() {
            // the host sizes the window; without a way to it the window resizes itself
            let asked = self.route.as_ref().and_then(|r| r.request(want.x, want.y));
            if asked.is_none() {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
            }
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(METER_FRAME));
    }
}

impl NiceEguiApp for FxApp {
    fn build(
        &mut self,
        egui_ctx: egui::Context,
        gui_context: GuiContext,
        frame: &mut Frame,
    ) -> Result<(), HandlerError> {
        frame.set_key_capture(KeyCapture::IgnoreAll);
        let clock = RepaintClock::start({
            let n = self.notifier.clone();
            move || n.request_repaint()
        });
        let requests = clock.handle();
        egui_ctx.set_request_repaint_callback(move |info| requests.request_after(info.delay));
        self.clock = Some(clock);
        self.gui = Some(gui_context);
        let effect = self.params.effect;
        self.view = guard("build", || {
            egui_extras::install_image_loaders(&egui_ctx);
            egui_ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
            egui_ctx.set_theme(egui::ThemePreference::Dark);
            view(effect)
        })
        .ok()
        .flatten();
        Ok(())
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut Frame) {
        if guard("frame", || self.frame(ui)).is_err() {
            // the section is gone until the editor is opened again
            self.view = None;
        }
        frame.set_key_capture(KeyCapture::IgnoreAll);
    }

    /// The host or the grip resized the window: the size goes into the state.
    fn resized(&mut self, size: WindowSize) {
        let _ = guard("resized", || {
            if let Some(s) = &self.scale {
                *s.lock().unwrap_or_else(|e| e.into_inner()) = size.scale_factor;
            }
            self.params.set_editor_size((
                size.logical.width.round() as u32,
                size.logical.height.round() as u32,
            ));
        });
    }

    fn editor_closed(&mut self) {
        self.clock = None;
        self.view = None;
        self.gui = None;
    }
}
