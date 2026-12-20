//! The touches Swift forwards: each `UITouch`'s phase, position (points)
//! and a stable identifier from its start to its end or cancel. They are queued on the
//! [`OrbApp`](crate::OrbApp) and become the next pass's input:
//!
//! - a touch on the panel becomes an egui `Event::Touch`, which the panel's touch path
//!   (`orb_ui::controller::enable_touch`) reads, one grab per finger;
//! - a touch that starts over an egui window above the panel (the error box, which the panel's own
//!   input does not reach) becomes the pointer instead, so that a finger can press the window's
//!   buttons. One such finger at a time; the others stay touches.

use egui::{Event, LayerId, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase};

/// `ORB_TOUCH_BEGAN` .. `ORB_TOUCH_CANCELLED` of the header.
pub fn phase(code: u32) -> Option<TouchPhase> {
    Some(match code {
        0 => TouchPhase::Start,
        1 => TouchPhase::Move,
        2 => TouchPhase::End,
        3 => TouchPhase::Cancel,
        _ => return None,
    })
}

/// The touches since the last pass, and which one drives the pointer.
#[derive(Default)]
pub struct Touches {
    queue: Vec<(u64, TouchPhase, Pos2)>,
    pointer: Option<u64>,
}

impl Touches {
    pub fn push(&mut self, id: u64, phase: TouchPhase, pos: Pos2) {
        self.queue.push((id, phase, pos));
    }

    /// The queued touches as the next pass's events. `layer_at` says which layer of the last
    /// pass is under a position; `panel` is the panel's layer.
    pub fn take_events(
        &mut self,
        layer_at: impl Fn(Pos2) -> Option<LayerId>,
        panel: Option<LayerId>,
    ) -> Vec<Event> {
        let mut out = Vec::new();
        for (id, phase, pos) in std::mem::take(&mut self.queue) {
            if phase == TouchPhase::Start
                && self.pointer.is_none()
                && layer_at(pos).is_some_and(|l| Some(l) != panel)
            {
                self.pointer = Some(id);
            }
            if self.pointer != Some(id) {
                out.push(Event::Touch {
                    device_id: TouchDeviceId(0),
                    id: TouchId(id),
                    phase,
                    pos,
                    force: None,
                });
                continue;
            }
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            match phase {
                TouchPhase::Start => out.extend([Event::PointerMoved(pos), button(true)]),
                TouchPhase::Move => out.push(Event::PointerMoved(pos)),
                TouchPhase::End | TouchPhase::Cancel => {
                    out.extend([button(false), Event::PointerGone]);
                    self.pointer = None;
                }
            }
        }
        out
    }
}
