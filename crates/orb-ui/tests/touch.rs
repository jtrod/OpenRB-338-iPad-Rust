//! The panel's touch path (`controller::touch`, the iPad app's multi-touch): egui `Event::Touch`es are run through `App::show` frame
//! by frame on the panel at 1:1 (window 624 x 510 points, so panel pixels are screen points),
//! as `interaction.rs` runs the mouse.

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, TouchDeviceId};
use eframe::egui::{TouchId, TouchPhase, Vec2};
use orb_ui::app::App;
use orb_ui::controller::enable_touch;
use orb_ui::layout::{self, LAYOUT_TSV, PANEL_H, PANEL_W};
use orb_ui::model::Panel;
use orb_ui::skin::{Layout, table};

struct Harness {
    ctx: egui::Context,
    app: App,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        let h = Self::without_touch();
        enable_touch(&h.ctx);
        h
    }

    /// The panel without [`enable_touch`]: the desktop's and the web's.
    fn without_touch() -> Self {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut h = Self {
            ctx,
            app: App::new(Panel::new(), None),
            time: 0.0,
        };
        h.frame(vec![]);
        h
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.016;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(PANEL_W, PANEL_H))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| app.show(ui));
        out.textures_delta.clear();
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, pos: Pos2) {
        self.frame(vec![touch(id, phase, pos)]);
    }

    fn knob(&self, id: &str) -> i32 {
        self.app.panel.knob(id)
    }
}

fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch {
        device_id: TouchDeviceId(0),
        id: TouchId(id),
        phase,
        pos,
        force: None,
    }
}

/// The center of the control `id` (the first of that id), panel pixels = points.
fn center(id: &str) -> Pos2 {
    let c = layout::controls().into_iter().find(|c| c.id == id).unwrap();
    Pos2::new(c.x + c.w / 2.0, c.y + c.h / 2.0)
}

/// The 808's step `i` (0-based) on its strip (`tr808.strip`: x 104, 16 cells of 16).
fn step808(i: usize) -> Pos2 {
    Pos2::new(104.0 + 16.0 * i as f32 + 8.0, 379.0)
}

const CUTOFF: &str = "tb303_1.cutoff";
const RESO: &str = "tb303_1.reso";

#[test]
fn one_finger_knob_drag_without_a_jump() {
    let mut h = Harness::new();
    h.app.panel.set_knob(CUTOFF, 0);
    let p = center(CUTOFF);
    h.touch(1, TouchPhase::Start, p);
    assert_eq!(h.knob(CUTOFF), 0, "touch-down grabs the knob where it is");
    // the mouse's numbers (interaction.rs): 31 points up of a 62 span is half the range
    h.touch(1, TouchPhase::Move, p - Vec2::new(0.0, 31.0));
    assert_eq!(h.knob(CUTOFF), 500);
    h.touch(1, TouchPhase::Move, p - Vec2::new(-20.0, 31.0));
    assert_eq!(h.knob(CUTOFF), 500, "horizontal motion is ignored");
    h.touch(1, TouchPhase::End, p - Vec2::new(-20.0, 31.0));
    assert_eq!(h.knob(CUTOFF), 500);
    // a new touch starts from the value it finds
    h.touch(2, TouchPhase::Start, p);
    h.touch(2, TouchPhase::Move, p + Vec2::new(0.0, 15.5));
    assert_eq!(h.knob(CUTOFF), 250);
}

#[test]
fn tap_on_a_step_toggles_it() {
    let mut h = Harness::new();
    assert_eq!(h.app.panel.inst808, 1);
    assert!(!h.app.panel.steps808[1][2]);
    h.touch(7, TouchPhase::Start, step808(2));
    h.touch(7, TouchPhase::End, step808(2));
    assert!(h.app.panel.steps808[1][2], "a tap lights the step");
    h.touch(8, TouchPhase::Start, step808(2));
    h.touch(8, TouchPhase::End, step808(2));
    assert!(!h.app.panel.steps808[1][2], "a second tap clears it");
    // a drag paints every step crossed, as the mouse does
    h.touch(9, TouchPhase::Start, step808(0));
    h.touch(9, TouchPhase::Move, step808(3));
    h.touch(9, TouchPhase::End, step808(3));
    assert_eq!(
        &h.app.panel.steps808[1][..5],
        &[true, true, true, true, false]
    );
}

#[test]
fn two_knobs_at_once_each_follow_their_finger() {
    let mut h = Harness::new();
    h.app.panel.set_knob(CUTOFF, 0);
    h.app.panel.set_knob(RESO, 1000);
    let (a, b) = (center(CUTOFF), center(RESO));
    h.frame(vec![
        touch(1, TouchPhase::Start, a),
        touch(2, TouchPhase::Start, b),
    ]);
    // both fingers move in the same frame, in opposite directions
    h.frame(vec![
        touch(1, TouchPhase::Move, a - Vec2::new(0.0, 31.0)),
        touch(2, TouchPhase::Move, b + Vec2::new(0.0, 31.0)),
    ]);
    assert_eq!(h.knob(CUTOFF), 500);
    assert_eq!(h.knob(RESO), 500);
    // the second finger passing over the first knob does not take it: the resonance follows
    // its 15.5 points below where it went down (the knobs share a row)
    h.touch(2, TouchPhase::Move, a + Vec2::new(0.0, 15.5));
    assert_eq!(h.knob(CUTOFF), 500);
    assert_eq!(h.knob(RESO), 750);
}

#[test]
fn a_held_button_stays_pressed_while_another_finger_turns_a_knob() {
    let mut h = Harness::new();
    h.app.panel.set_knob(CUTOFF, 0);
    let up = "transport.tempo_up";
    h.touch(1, TouchPhase::Start, center(up));
    let a = center(CUTOFF);
    h.touch(2, TouchPhase::Start, a);
    for k in 1..=31 {
        h.touch(2, TouchPhase::Move, a - Vec2::new(0.0, k as f32));
        assert!(h.app.panel.touch_held.iter().any(|i| i == up));
    }
    assert_eq!(h.knob(CUTOFF), 500, "the knob follows its finger");
    h.touch(1, TouchPhase::End, center(up));
    assert!(!h.app.panel.touch_held.iter().any(|i| i == up));
    assert!(h.app.panel.touch_held.iter().any(|i| i == CUTOFF));
}

#[test]
fn one_of_two_fingers_lifting_releases_only_its_control() {
    let mut h = Harness::new();
    h.app.panel.set_knob(CUTOFF, 0);
    h.app.panel.set_knob(RESO, 0);
    let (a, b) = (center(CUTOFF), center(RESO));
    h.touch(1, TouchPhase::Start, a);
    h.touch(2, TouchPhase::Start, b);
    h.touch(1, TouchPhase::Move, a - Vec2::new(0.0, 15.5));
    h.touch(1, TouchPhase::End, a - Vec2::new(0.0, 15.5));
    assert_eq!(h.knob(CUTOFF), 250);
    h.touch(2, TouchPhase::Move, b - Vec2::new(0.0, 31.0));
    assert_eq!(
        h.knob(RESO),
        500,
        "the other knob keeps following its finger"
    );
    assert_eq!(
        h.knob(CUTOFF),
        250,
        "the lifted finger's knob stays where it was left"
    );
    assert_eq!(h.app.panel.touch_held, vec![RESO.to_string()]);
}

#[test]
fn a_cancelled_touch_puts_back_what_it_changed() {
    let mut h = Harness::new();
    h.app.panel.set_knob(CUTOFF, 100);
    let a = center(CUTOFF);
    h.touch(1, TouchPhase::Start, a);
    h.touch(1, TouchPhase::Move, a - Vec2::new(0.0, 31.0));
    assert_ne!(h.knob(CUTOFF), 100);
    h.touch(1, TouchPhase::Cancel, a - Vec2::new(0.0, 31.0));
    assert_eq!(h.knob(CUTOFF), 100);
    assert!(h.app.panel.touch_held.is_empty());
    // a step strip too
    h.touch(2, TouchPhase::Start, step808(0));
    h.touch(2, TouchPhase::Move, step808(3));
    assert!(h.app.panel.steps808[1][3]);
    h.touch(2, TouchPhase::Cancel, step808(3));
    assert_eq!(&h.app.panel.steps808[1][..4], &[false; 4]);
}

#[test]
fn touches_do_nothing_unless_the_host_turns_them_on() {
    let mut h = Harness::without_touch();
    h.app.panel.set_knob(CUTOFF, 0);
    let a = center(CUTOFF);
    h.touch(1, TouchPhase::Start, a);
    h.touch(1, TouchPhase::Move, a - Vec2::new(0.0, 31.0));
    h.touch(1, TouchPhase::End, a - Vec2::new(0.0, 31.0));
    assert_eq!(h.knob(CUTOFF), 0);
    h.touch(2, TouchPhase::Start, step808(2));
    h.touch(2, TouchPhase::End, step808(2));
    assert!(!h.app.panel.steps808[1][2]);
}

/// A touch-down at the center of every control, strip and instrument area of the layout, and
/// just outside each of its edges, grabs what a mouse press there grabs: egui's hit test (the
/// widget that becomes active) and the touch path's agree.
#[test]
fn touch_grabs_what_the_mouse_grabs() {
    let rows = table::parse(LAYOUT_TSV).unwrap();
    let layout = Layout::from_rows(&rows).unwrap();
    let mut points = vec![];
    for c in layout
        .controls
        .iter()
        .chain(&layout.strips)
        .chain(&layout.selects)
    {
        let (cx, cy) = (c.x + c.w / 2.0, c.y + c.h / 2.0);
        // the center, and 2 units outside each edge (egui's radius picks the closest there)
        points.extend([
            Pos2::new(cx, cy),
            Pos2::new(c.x - 2.0, cy),
            Pos2::new(c.x + c.w + 2.0, cy),
            Pos2::new(cx, c.y - 2.0),
            Pos2::new(cx, c.y + c.h + 2.0),
        ]);
    }
    let mut checked = 0;
    for p in points {
        // the mouse: the hit widget the press makes active
        let mut m = Harness::without_touch();
        m.frame(vec![Event::PointerMoved(p)]);
        m.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        let mouse = hit_at(&m, &layout);
        // the touch, with egui's radius at 1:1
        let t = Harness::new();
        let radius = t.ctx.global_style().interaction.interact_radius;
        let touch = orb_ui::controller::touch_target_at(&t.app, &layout, p, radius);
        assert_eq!(touch, mouse, "at {p:?}");
        checked += 1;
    }
    assert!(checked > 500);
}

/// Which hit area of `layout` the mouse is down on after the press frame (the mouse path's
/// ids, `controller.rs`).
fn hit_at(h: &Harness, layout: &Layout) -> Option<orb_ui::controller::Target> {
    use orb_ui::controller::Target;
    let active = |id: egui::Id| {
        h.ctx
            .read_response(id)
            .is_some_and(|r| r.is_pointer_button_down_on())
    };
    for (n, c) in layout.controls.iter().enumerate() {
        if active(egui::Id::unique(("hit", c.kind.as_str(), c.id.as_str(), n))) {
            return Some(Target::Control(n));
        }
    }
    for (n, s) in layout.strips.iter().enumerate() {
        if active(egui::Id::unique(("hit", "strip", s.id.as_str(), n))) {
            return Some(Target::Strip(n));
        }
    }
    for (n, a) in layout.selects.iter().enumerate() {
        if active(egui::Id::unique(("hit", "select", a.id.as_str(), n))) {
            return Some(Target::Select(n));
        }
    }
    None
}

/// Fine adjustment: the same 31 points
/// of travel give 500 coarse (half the range of a 62 span) and 100 fine, the desktop's Shift:
/// 5 times the travel.
#[test]
fn fine_while_the_finger_is_away_from_the_knob_sideways() {
    let mut h = Harness::new();
    h.app.panel.set_knob(CUTOFF, 0);
    let a = center(CUTOFF);
    h.touch(1, TouchPhase::Start, a);
    h.touch(1, TouchPhase::Move, a - Vec2::new(0.0, 31.0));
    assert_eq!(h.knob(CUTOFF), 500, "over the knob: coarse");
    h.touch(1, TouchPhase::End, a - Vec2::new(0.0, 31.0));

    h.app.panel.set_knob(CUTOFF, 0);
    h.touch(2, TouchPhase::Start, a);
    // sideways first: the knob stays, then the same 31 up is fine
    h.touch(2, TouchPhase::Move, a + Vec2::new(60.0, 0.0));
    assert_eq!(h.knob(CUTOFF), 0);
    h.touch(2, TouchPhase::Move, a + Vec2::new(60.0, -31.0));
    assert_eq!(h.knob(CUTOFF), 100, "sideways: a fifth of the change");
    // either side
    h.touch(2, TouchPhase::Move, a + Vec2::new(-60.0, -31.0));
    assert_eq!(h.knob(CUTOFF), 100);
    h.touch(2, TouchPhase::Move, a + Vec2::new(-60.0, -62.0));
    assert_eq!(h.knob(CUTOFF), 200);
    // back over the knob: coarse from there, without a jump
    h.touch(2, TouchPhase::Move, a + Vec2::new(0.0, -62.0));
    assert_eq!(h.knob(CUTOFF), 200);
    h.touch(2, TouchPhase::Move, a + Vec2::new(0.0, -93.0));
    assert_eq!(h.knob(CUTOFF), 700);
}

/// The panel's input does not run while the error box is open, so a touch's end then is not
/// seen; once no finger is down, what such a touch held is let go.
#[test]
fn a_touch_that_ended_under_the_error_box_lets_go() {
    let mut h = Harness::new();
    let a = center(CUTOFF);
    h.touch(1, TouchPhase::Start, a);
    assert_eq!(h.app.panel.touch_held, [CUTOFF]);
    h.app
        .open_song(std::path::Path::new("/no/such/dir/song.rbs"));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    assert!(h.app.error_open());
    h.touch(1, TouchPhase::End, a);
    h.frame(vec![
        Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
        Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    for _ in 0..3 {
        h.frame(vec![]);
    }
    assert!(!h.app.error_open());
    assert!(h.app.panel.touch_held.is_empty());
}

const LEVEL: &str = "mixer1.level";

/// A point on `mixer1.level`'s handle at position 500 (track 109..163, handle 11 high: its top
/// at 21.5 from the track's top), so the touch grabs it without a jump.
fn on_level_handle() -> Pos2 {
    Pos2::new(466.0 + 7.5, 109.0 + 21.5 + 5.5)
}

/// Faders: 10 units up is 232 coarse (k = 10000 / 43 travel, over 10); fine is 5 times the
/// travel (2 units: 46), as for a knob (a design decision).
#[test]
fn fine_on_a_fader_sideways() {
    let up = |y: f32| Vec2::new(0.0, -y);
    let mut h = Harness::new();
    h.app.panel.set_fader(LEVEL, 500);
    let a = on_level_handle();
    h.touch(1, TouchPhase::Start, a);
    assert_eq!(h.app.panel.fader(LEVEL), 500, "on the handle: no jump");
    h.touch(1, TouchPhase::Move, a + up(10.0));
    assert_eq!(h.app.panel.fader(LEVEL), 732);
    h.touch(1, TouchPhase::End, a + up(10.0));

    h.app.panel.set_fader(LEVEL, 500);
    h.touch(2, TouchPhase::Start, a);
    h.touch(2, TouchPhase::Move, a + Vec2::new(60.0, 0.0));
    h.touch(2, TouchPhase::Move, a + Vec2::new(60.0, -10.0));
    assert_eq!(h.app.panel.fader(LEVEL), 546);
}

/// The spec's "A swipe from the bottom edge": a button touched near the screen's
/// edge acts at touch-up, so a touch the system cancels leaves it as it was.
#[test]
fn a_cancelled_touch_near_the_edge_does_not_fire_a_button() {
    let mut h = Harness::new();
    // pattern4.shuffle and tr909.flam_button sit by the bottom edge, transport.loop by the top
    for id in ["pattern4.shuffle", "tr909.flam_button", "transport.loop"] {
        let before = h.app.panel.toggle_on(id);
        h.touch(1, TouchPhase::Start, center(id));
        assert_eq!(
            h.app.panel.toggle_on(id),
            before,
            "{id}: nothing at touch-down"
        );
        h.touch(1, TouchPhase::Move, center(id) - Vec2::new(0.0, 30.0));
        h.touch(1, TouchPhase::Cancel, center(id) - Vec2::new(0.0, 30.0));
        assert_eq!(
            h.app.panel.toggle_on(id),
            before,
            "{id}: unchanged after a cancel"
        );
        assert!(h.app.panel.touch_held.is_empty(), "{id}: not left pressed");
        // a tap still toggles it, at touch-up
        h.touch(2, TouchPhase::Start, center(id));
        h.touch(2, TouchPhase::End, center(id));
        assert_eq!(h.app.panel.toggle_on(id), !before, "{id}: a tap toggles it");
    }
}

#[test]
fn a_cancelled_touch_near_the_edge_does_not_step_a_repeat_button() {
    let mut h = Harness::new();
    let snapshot = |h: &Harness| format!("{:?}", h.app.panel.rows[3]);
    let before = snapshot(&h);
    h.touch(1, TouchPhase::Start, center("pattern4.steps_down"));
    for _ in 0..40 {
        h.frame(vec![]);
    }
    h.touch(1, TouchPhase::Cancel, center("pattern4.steps_down"));
    assert_eq!(snapshot(&h), before, "no step taken");
    h.touch(2, TouchPhase::Start, center("pattern4.steps_down"));
    h.touch(2, TouchPhase::End, center("pattern4.steps_down"));
    assert_ne!(snapshot(&h), before, "a tap takes one step");
}

#[test]
fn a_button_away_from_the_edge_still_acts_at_touch_down() {
    let mut h = Harness::new();
    let id = "pattern1.shuffle";
    let before = h.app.panel.toggle_on(id);
    h.touch(1, TouchPhase::Start, center(id));
    assert_eq!(h.app.panel.toggle_on(id), !before);
    h.touch(1, TouchPhase::End, center(id));
}
