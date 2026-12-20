//! Multi-touch on the panel (the iPad app):
//! every finger is tracked on its own. A touch grabs the control under it at touch-down and
//! feeds that control the same gesture math as the mouse ([`behavior`]), with its own
//! position, so several controls can be held and dragged at once.
//!
//! The path reads egui's `Event::Touch` and is off unless the host turns it on
//! ([`enable_touch`]): eframe's web runner and egui-winit also turn the first touch into
//! pointer events, which the mouse path already handles. The iPad app sends touches only as
//! `Event::Touch`, so there the mouse path stays idle.
//!
//! A cancelled touch (iPadOS took it for a system gesture) puts back what the touch changed
//! on a knob, a fader or a step strip, and lets go of what it held. A button that acts at
//! touch-down cannot be put back, so a touch that starts within [`EDGE`] points of the
//! screen's edge, where the system's swipes start, holds a button's action until it lifts:
//! a cancel then leaves the button as it was.

use egui::{Event, Id, Pos2, TouchPhase, Ui};

use crate::app::{App, View};
use crate::behavior;
use crate::skin::Layout;

/// The key, in egui's temporary data, of the switch that turns the touch path on.
const ENABLED: &str = "orb_ui.touch.enabled";
/// The key of the touches' state.
const STATE: &str = "orb_ui.touch.state";

/// Turns the panel's touch path on for `ctx` (the iPad app does, once).
pub fn enable_touch(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(Id::unique(ENABLED), true));
}

/// How many times the finger travels for the same change when fine: the desktop's Shift on a
/// knob (`behavior::knob_drag`), applied to faders too.
pub const FINE_TRAVEL: f32 = 5.0;

/// Fine adjustment by touch, the touch's Shift drag (the gesture chosen in task
/// 5.5): a knob's or fader's drag is fine while the finger is more than this far left or right
/// of the control's center (skin units; the 303's knobs are 30 wide).
pub const FINE_DISTANCE: f32 = 48.0;

/// How near the screen's edge (points) a touch starts for its button to act at touch-up
/// instead of touch-down.
pub const EDGE: f32 = 20.0;

/// What a touch grabbed at touch-down: a layout control, a step strip or an instrument hit
/// area, by its place in the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Control(usize),
    Strip(usize),
    Select(usize),
}

/// One touch on the panel.
#[derive(Clone, Debug)]
struct Grab {
    /// egui's touch id (the host's identifier of the finger).
    id: u64,
    target: Target,
    /// The latest position, in skin units.
    pos: Pos2,
    /// A knob or fader: the position at the start of the drag and where the finger was.
    p0: i32,
    y0: f32,
    /// A knob or fader: its position before the touch (put back on cancel).
    before: i32,
    /// A knob or fader: whether its drag is fine now ([`FINE_DISTANCE`]).
    fine: bool,
    /// A repeat or wind button: when it went down and the steps taken.
    t0: f64,
    taken: u32,
    /// A button whose touch started near the screen's edge: it acts when the touch ends, and
    /// not at all when the touch is cancelled.
    deferred: bool,
    /// A step strip: the value the drag paints, the last step painted, the machine's steps
    /// before the touch (put back on cancel).
    new_value: u8,
    last_step: i32,
    steps_before: Option<Box<[[u8; 16]; 12]>>,
}

/// The touches on the panel, in the order they went down.
#[derive(Clone, Debug, Default)]
struct Touches {
    grabs: Vec<Grab>,
}

/// What the touch path tells the panel after a frame.
#[derive(Default)]
pub(crate) struct TouchFrame {
    /// The layout controls a touch holds (shown pressed).
    pub pressed: Vec<usize>,
}

impl App {
    /// The touches' input this frame on `layout` at `view`; nothing unless [`enable_touch`]
    /// was called.
    pub(crate) fn touch_input(&mut self, ui: &mut Ui, view: &View, layout: &Layout) -> TouchFrame {
        let ctx = ui.ctx().clone();
        if !ctx.data(|d| d.get_temp::<bool>(Id::unique(ENABLED)).unwrap_or(false)) {
            return TouchFrame::default();
        }
        let mut st: Touches = ctx.data(|d| d.get_temp(Id::unique(STATE)).unwrap_or_default());
        let now = ui.input(|i| i.time);
        let radius = ui.style().interaction.interact_radius / view.scale;
        let events: Vec<(u64, TouchPhase, Pos2)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Touch { id, phase, pos, .. } => Some((id.0, *phase, *pos)),
                    _ => None,
                })
                .collect()
        });
        let screen = ctx.content_rect();
        for (id, phase, pos) in events {
            let p = view.to_panel(pos);
            let near_edge = pos.x - screen.left() < EDGE
                || screen.right() - pos.x < EDGE
                || pos.y - screen.top() < EDGE
                || screen.bottom() - pos.y < EDGE;
            match phase {
                TouchPhase::Start => {
                    // a finger that went down again without its end (a host that lost one)
                    // lets go of the old grab first
                    self.release_touch(layout, &mut st, id, false);
                    self.touch_focus(p, layout);
                    if let Some(target) = touch_target_at(self, layout, p, radius) {
                        let g = self.begin_touch(layout, id, target, p, now, near_edge);
                        st.grabs.push(g);
                    }
                }
                TouchPhase::Move => {
                    if let Some(i) = st.grabs.iter().position(|g| g.id == id) {
                        let mut g = st.grabs[i].clone();
                        g.pos = p;
                        self.fine_touch(layout, &mut g);
                        self.drag_touch(layout, &mut g);
                        st.grabs[i] = g;
                    }
                }
                TouchPhase::End => {
                    self.release_touch(layout, &mut st, id, false);
                }
                TouchPhase::Cancel => {
                    self.release_touch(layout, &mut st, id, true);
                }
            }
        }
        // Grabs left after this frame's touches while no finger is down lost their end: the
        // panel's input does not run while a modal box is open, so an end then goes unseen.
        if !ui.input(|i| i.any_touches()) {
            for id in st.grabs.iter().map(|g| g.id).collect::<Vec<_>>() {
                self.release_touch(layout, &mut st, id, false);
            }
        }
        // held repeat and wind buttons keep stepping
        for g in &mut st.grabs {
            if let Target::Control(n) = g.target
                && !g.deferred
            {
                let c = &layout.controls[n];
                if matches!(c.kind.as_str(), "repeat" | "wind") {
                    let t = ((now - g.t0) * 1000.0) as u32;
                    let total = 1 + behavior::repeat_extra_steps(t);
                    while g.taken < total {
                        self.panel.arrow(&c.id);
                        g.taken += 1;
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
            }
        }
        self.panel.touch_held = st
            .grabs
            .iter()
            .filter_map(|g| match g.target {
                Target::Control(n) => Some(layout.controls[n].id.clone()),
                _ => None,
            })
            .collect();
        let pressed = st
            .grabs
            .iter()
            .filter_map(|g| match g.target {
                Target::Control(n)
                    if !matches!(layout.controls[n].kind.as_str(), "knob" | "fader") =>
                {
                    Some(n)
                }
                _ => None,
            })
            .collect();
        ctx.data_mut(|d| d.insert_temp(Id::unique(STATE), st));
        TouchFrame { pressed }
    }

    /// Whether the knob's or fader's drag of `g` is fine at its new position: while the finger
    /// is more than [`FINE_DISTANCE`] left or right of the control's center. A drag that turns
    /// fine or coarse goes on from where the control is and where the finger is, so it does not
    /// jump.
    fn fine_touch(&mut self, layout: &Layout, g: &mut Grab) {
        let Target::Control(n) = g.target else {
            return;
        };
        let c = &layout.controls[n];
        let knob = c.kind == "knob";
        if !knob && c.kind != "fader" {
            return;
        }
        let fine = (g.pos.x - (c.x + c.w / 2.0)).abs() > FINE_DISTANCE;
        if fine != g.fine {
            g.fine = fine;
            g.p0 = if knob {
                self.panel.knob(&c.id)
            } else {
                self.panel.fader(&c.id)
            };
            g.y0 = g.pos.y;
        }
    }

    /// A touch-down gives the row under it the focus, takes the focus from the pattern
    /// editors and plays the startup sound on the logo, as a mouse press does
    /// ([`App::focus_click`]).
    fn touch_focus(&mut self, p: Pos2, layout: &Layout) {
        if p.x >= 0.0 && p.y >= 0.0 && p.x < layout.size.x && p.y < layout.size.y {
            self.editor_focus = None;
        }
        if let Some(r) = layout.row_at(p) {
            self.panel.focus = r;
        }
        if layout.on_logo(p)
            && let Some(link) = &mut self.link
        {
            link.startup_sound();
        }
    }

    /// Touch-down on `target` at `p`: what a mouse press there does; a button touched `near_edge`
    /// waits for the touch's end.
    fn begin_touch(
        &mut self,
        layout: &Layout,
        id: u64,
        target: Target,
        p: Pos2,
        now: f64,
        near_edge: bool,
    ) -> Grab {
        let mut g = Grab {
            id,
            target,
            pos: p,
            p0: 0,
            y0: p.y,
            before: 0,
            fine: false,
            t0: now,
            taken: 0,
            deferred: false,
            new_value: 0,
            last_step: 0,
            steps_before: None,
        };
        match target {
            Target::Control(n) => {
                let c = &layout.controls[n];
                let panel = &mut self.panel;
                match c.kind.as_str() {
                    // grabbed where it is: no jump
                    "knob" => {
                        g.p0 = panel.knob(&c.id);
                        g.before = g.p0;
                    }
                    // off the handle the handle's center jumps to the finger, as for the mouse
                    "fader" => {
                        let f = c.fader();
                        let y = p.y - c.y;
                        g.before = panel.fader(&c.id);
                        if !behavior::fader_on_handle(g.before, y, &f) {
                            panel.set_fader(&c.id, behavior::fader_jump(y, &f));
                        }
                        g.p0 = panel.fader(&c.id);
                    }
                    kind if acts_at_press(kind) && near_edge => g.deferred = true,
                    "switch" | "toggle" | "radio" | "trigger" | "grid" | "hswitch" | "vswitch" => {
                        press_button(panel, &c.kind, &c.id, now);
                    }
                    // repeat and wind step in the frame loop; the rest only shows pressed
                    _ => {}
                }
            }
            Target::Strip(n) => {
                let s = &layout.strips[n];
                let panel = &mut self.panel;
                let is808 = s.section == "tr808";
                g.steps_before = Some(Box::new(if is808 {
                    panel.steps808.map(|row| row.map(u8::from))
                } else {
                    panel.steps909
                }));
                if let Some(step) = behavior::strip_step(s.x, s.cell(), p.x) {
                    g.new_value = if is808 {
                        u8::from(!panel.steps808[panel.inst808][step])
                    } else {
                        let m = behavior::step_mods(egui::Modifiers::NONE);
                        panel.step909_new_value(step, m)
                    };
                    g.last_step = step as i32;
                }
                self.drag_touch(layout, &mut g);
            }
            Target::Select(_) => self.drag_touch(layout, &mut g),
        }
        g
    }

    /// The touch `g` at its new position: the control it grabbed follows it.
    fn drag_touch(&mut self, layout: &Layout, g: &mut Grab) {
        let panel = &mut self.panel;
        match g.target {
            Target::Control(n) => {
                let c = &layout.controls[n];
                match c.kind.as_str() {
                    "knob" => {
                        let v = behavior::knob_drag(g.p0, g.y0, g.pos.y, c.knob_span(), g.fine);
                        panel.set_knob(&c.id, v);
                    }
                    "fader" => {
                        // fine: 5 times the travel, as for a knob (the desktop's faders have
                        // no fine mode; a design decision)
                        let y = if g.fine {
                            g.y0 + (g.pos.y - g.y0) / FINE_TRAVEL
                        } else {
                            g.pos.y
                        };
                        let v = behavior::fader_drag(g.p0, g.y0, y, &c.fader());
                        panel.set_fader(&c.id, v);
                    }
                    _ => {}
                }
            }
            Target::Strip(n) => {
                let s = &layout.strips[n];
                let Some(step) = behavior::strip_step(s.x, s.cell(), g.pos.x) else {
                    return;
                };
                let step = step as i32;
                // every step crossed since the last position
                for k in g.last_step.min(step)..=g.last_step.max(step) {
                    if s.section == "tr808" {
                        panel.set_step808(k as usize, g.new_value != 0);
                    } else {
                        panel.set_step909(k as usize, g.new_value);
                    }
                }
                g.last_step = step;
            }
            Target::Select(n) => {
                let a = &layout.selects[n];
                if let Some(i) = layout.select_hit(&a.section, g.pos) {
                    panel.select_instrument(a.section == "tr808", i);
                }
            }
        }
    }

    /// Lets go of the touch `id`; a cancelled touch first puts back what it changed on a
    /// knob, a fader or a step strip.
    fn release_touch(&mut self, layout: &Layout, st: &mut Touches, id: u64, cancel: bool) {
        let Some(i) = st.grabs.iter().position(|g| g.id == id) else {
            return;
        };
        let g = st.grabs.remove(i);
        if !cancel {
            // a button touched near the edge acts now, once
            if g.deferred
                && let Target::Control(n) = g.target
            {
                let c = &layout.controls[n];
                match c.kind.as_str() {
                    "repeat" | "wind" => self.panel.arrow(&c.id),
                    kind => press_button(&mut self.panel, kind, &c.id, g.t0),
                }
            }
            return;
        }
        let panel = &mut self.panel;
        match g.target {
            Target::Control(n) => {
                let c = &layout.controls[n];
                match c.kind.as_str() {
                    "knob" => panel.set_knob(&c.id, g.before),
                    "fader" => panel.set_fader(&c.id, g.before),
                    _ => {}
                }
            }
            Target::Strip(n) => {
                if let Some(before) = &g.steps_before {
                    panel.restore_steps(layout.strips[n].section == "tr808", before);
                }
            }
            Target::Select(_) => {}
        }
    }
}

/// What a touch at `p` (skin units) grabs: egui's hit test for the mouse path's areas, so a
/// finger takes what a mouse press there takes. The areas are tried in the order the mouse
/// path adds them (the controls, the step strips, the instrument areas; the last added is on
/// top): the topmost area that holds `p`, else the closest one within `radius` (skin units:
/// egui's `interact_radius` over the view's scale), the topmost on a tie.
pub fn touch_target_at(app: &App, layout: &Layout, p: Pos2, radius: f32) -> Option<Target> {
    let controls = layout
        .controls
        .iter()
        .enumerate()
        .filter(|(_, c)| takes_input(&c.kind) && !app.hidden(&c.id))
        .map(|(n, c)| (Target::Control(n), c));
    let strips = layout
        .strips
        .iter()
        .enumerate()
        .map(|(n, c)| (Target::Strip(n), c));
    let selects = layout
        .selects
        .iter()
        .enumerate()
        .map(|(n, c)| (Target::Select(n), c));
    let mut best: Option<(f32, Target)> = None;
    for (t, c) in controls.chain(strips).chain(selects) {
        // egui's `Rect::distance_sq_to_pos` (its edges count as inside)
        let dx = (c.x - p.x).max(p.x - (c.x + c.w)).max(0.0);
        let dy = (c.y - p.y).max(p.y - (c.y + c.h)).max(0.0);
        let d = dx * dx + dy * dy;
        if d <= radius * radius && best.is_none_or(|(b, _)| d <= b) {
            best = Some((d, t));
        }
    }
    best.map(|(_, t)| t)
}

/// Whether a control kind acts at touch-down (a press or a first step) rather than by a drag.
fn acts_at_press(kind: &str) -> bool {
    matches!(
        kind,
        "switch"
            | "toggle"
            | "radio"
            | "trigger"
            | "grid"
            | "hswitch"
            | "vswitch"
            | "repeat"
            | "wind"
    )
}

/// What a press does to the button `id` of `kind`, as the mouse path's first press.
fn press_button(panel: &mut crate::model::Panel, kind: &str, id: &str, now: f64) {
    match kind {
        "switch" | "toggle" | "radio" | "trigger" | "grid" => panel.press(id, now),
        "hswitch" | "vswitch" => {
            let v = 1 - panel.switch_position(id);
            panel.set_switch(id, v);
        }
        _ => {}
    }
}

/// Whether a control kind takes a press (the display kinds of [`super::control_input`] do
/// not).
fn takes_input(kind: &str) -> bool {
    !matches!(
        kind,
        "area" | "steps" | "display" | "led" | "meter" | "modview"
    )
}
