//! MIDI input in the standalone app (task-373): Options > MIDI Input..., the window that
//! chooses the input and the Standard Mapping's channel, and the app's side of the input: each
//! frame the messages the open inputs queued go through the Standard Mapping
//! ([`orb_player::midi::StandardMapping`]) to the player, as the panel's own changes, and light
//! the MIDI LED.
//!
//! The ports themselves are [`orb_player::midi_in`]. The choice ([`MidiChoice`]) is saved at
//! once and read at the start; a named input that disappears switches the choice to Any and a
//! failing input is a warning on the status line (`App::notify`), never a box.
//! `docs/midi.md` section 6 and `docs/ui_spec.md` section 18.

use std::time::Instant;

use egui::{self, Context, Key, Modifiers, RichText};
use orb_player::midi::{Action, KeyMode as MidiKeyMode, StandardMapping, Timed};
use orb_player::midi_in::{self, Backend, Device, Event, MidiIn, Packet, Wake};

use crate::app::App;
use crate::keys::KeyMode;
use crate::layout::DIALOG_MARGIN;
use crate::palette::INK_DIM;
use crate::settings::MidiChoice;

/// The window's title and the menu item's text without the dots.
pub const TITLE: &str = "MIDI Input";
/// The Device list's first two entries.
pub const ANY: &str = "Any";
pub const NONE: &str = "None";

/// The app's MIDI input: the open ports, the Standard Mapping and the LED's last message.
pub struct MidiInput {
    pub(crate) input: MidiIn,
    pub(crate) mapping: StandardMapping,
    /// When the last message came (the MIDI LED).
    pub(crate) last: Option<Instant>,
    packets: Vec<Packet>,
    actions: Vec<Timed<Action>>,
    /// What the 303 buttons MIDI holds were pressed under ([`Held`]); `None` while none is.
    held: Option<Held>,
}

/// What a 303 button that a MIDI note holds depends on: when any of it changes (the channel,
/// the keyboard mode, the song, the device choice or the open inputs), the note-off may never
/// come, so the buttons are let go (`docs/standard_midi_mapping.md` section 10).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    channel: u8,
    mode: KeyMode,
    doc: u64,
    device: Device,
    ports: Vec<String>,
}

/// The text the Device list shows for `d`.
pub fn device_text(d: &Device) -> String {
    match d {
        Device::Any => ANY.to_string(),
        Device::Off => NONE.to_string(),
        Device::Named(n) => n.clone(),
    }
}

/// The id of the window of an open (`App::midi_serial`).
pub fn midi_window_id(serial: u32) -> egui::Id {
    egui::Id::unique(("orb_midi_input_window", serial))
}

impl App {
    /// Starts the MIDI input on `backend` with the saved choice (the app's start): its
    /// warnings go to the status line.
    pub fn start_midi(&mut self, backend: Box<dyn Backend>, wake: Option<Wake>) {
        let choice = self.settings.midi.clone();
        let (input, events) = MidiIn::new(backend, choice.device.clone(), wake);
        self.midi = Some(MidiInput {
            input,
            mapping: StandardMapping::new(),
            last: None,
            packets: Vec::new(),
            actions: Vec::new(),
            held: None,
        });
        self.midi_events(events);
    }

    /// MIDI could not start (no MIDI system): a warning, and no input.
    pub fn midi_unavailable(&mut self, why: &str) {
        self.notify("midi", format!("MIDI input: {why}"));
    }

    /// The input's events: warnings on the status line; a switch to Any is saved.
    fn midi_events(&mut self, events: Vec<Event>) {
        for e in events {
            match e {
                Event::Warning(w) => self.notify("midi", w),
                Event::Switched(device, why) => {
                    self.notify("midi", why);
                    let choice = MidiChoice {
                        device,
                        ..self.settings.midi.clone()
                    };
                    self.settings.set_midi(choice);
                    // a background change: a failed write is a notice too
                    if let Err(e) = self.settings.save() {
                        self.notify("settings", e);
                    }
                }
            }
        }
    }

    /// What the MIDI-held buttons depend on now (made once per hold).
    fn midi_held_context(&self) -> Option<Held> {
        let m = self.midi.as_ref()?;
        Some(Held {
            channel: self.settings.midi.channel,
            mode: self.key_mode,
            doc: self.doc_serial(),
            device: m.input.device().clone(),
            ports: m.input.open_iter().map(String::from).collect(),
        })
    }

    /// Whether `h` is what the MIDI-held buttons depend on now, compared without allocating
    /// (each frame while a button is held).
    fn midi_held_same(&self, h: &Held) -> bool {
        let Some(m) = self.midi.as_ref() else {
            return false;
        };
        h.channel == self.settings.midi.channel
            && h.mode == self.key_mode
            && h.doc == self.doc_serial()
            && h.device == *m.input.device()
            && m.input.open_iter().eq(h.ports.iter().map(String::as_str))
    }

    /// Lets go of every 303 button a MIDI note holds, in the mapping and on the panel.
    pub fn midi_release_held(&mut self) {
        if let Some(m) = &mut self.midi {
            // the mapping's releases are dropped: the panel's held buttons are cleared directly
            m.mapping.release_held(0, &mut Vec::new());
            m.held = None;
        }
        self.panel.midi_held.clear();
    }

    /// Once a frame: the held buttons are let go when what they were pressed under changed.
    fn midi_check_held(&mut self) {
        if self.panel.midi_held.is_empty() {
            // the mapping's held notes without a held panel button (a second press of a held
            // button) are stale: forgotten
            if let Some(m) = &mut self.midi {
                m.mapping.release_held(0, &mut Vec::new());
                m.held = None;
            }
            return;
        }
        let Some(m) = &self.midi else {
            self.panel.midi_held.clear();
            return;
        };
        match &m.held {
            None => {
                let now = self.midi_held_context();
                if let Some(m) = &mut self.midi {
                    m.held = now;
                }
            }
            Some(h) if !self.midi_held_same(h) => self.midi_release_held(),
            Some(_) => {}
        }
    }

    /// Applies `choice` at once (the window): the inputs it names are opened and it is saved.
    pub fn midi_choose(&mut self, choice: MidiChoice) {
        self.midi_release_held();
        self.settings.set_midi(choice.clone());
        if let Err(e) = self.settings.save() {
            self.fail(e);
        }
        let events = match &mut self.midi {
            Some(m) => m.input.choose(choice.device),
            None => Vec::new(),
        };
        self.midi_events(events);
    }

    /// Once a frame, before the panel is drawn: lists the inputs again when it is time, takes
    /// the queued messages through the Standard Mapping to the player, and lights the LED.
    pub(crate) fn midi_frame(&mut self, ctx: &Context, now: f64) {
        let Some(m) = &mut self.midi else {
            return;
        };
        let at = Instant::now();
        let events = m.input.poll(at);
        // the input is listed again once a SCAN, also while nothing else repaints
        ctx.request_repaint_after(midi_in::SCAN);
        m.packets.clear();
        m.input.drain(&mut m.packets);
        if let Some(p) = m.packets.last() {
            m.last = Some(m.last.map_or(p.at, |l| l.max(p.at)));
        }
        // the LED, in the panel's time
        self.panel.midi_until = match m.last {
            Some(l) if midi_in::led_lit(Some(l), at) => {
                let left = midi_in::LED_TIME.saturating_sub(at.saturating_duration_since(l));
                now + left.as_secs_f64()
            }
            _ => f64::NEG_INFINITY,
        };
        // a change of the channel, the mode, the song or the inputs since the last frame lets go
        // of the held buttons before the new messages
        self.midi_check_held();
        if self.midi.as_ref().is_some_and(|m| !m.packets.is_empty()) {
            self.midi_map(now);
        }
        self.midi_events(events);
        self.midi_check_held();
    }

    /// The drained messages through the mapping: the commands to the player, the view's
    /// changes to the panel and the Options menu.
    fn midi_map(&mut self, now: f64) {
        let Some(m) = &mut self.midi else {
            return;
        };
        m.mapping.channel = self.settings.midi.channel.clamp(1, 16) - 1;
        m.mapping.mode = match self.key_mode {
            KeyMode::Synth => MidiKeyMode::Synth,
            KeyMode::Patterns => MidiKeyMode::Patterns,
        };
        if let Some(link) = &mut self.link {
            m.mapping.follow(link.player().snapshot());
        }
        // the banks the panel shows (a click on a bank button changes them too), and its focus
        // (the row Program Synth's notes program)
        for (r, row) in self.panel.rows.iter().enumerate() {
            m.mapping.set_bank(r, row.bank);
        }
        m.mapping.set_focus(self.panel.focus as u8);
        m.actions.clear();
        for p in &m.packets {
            let t = m.input.time_of(p);
            m.mapping.feed(t, p.bytes(), &mut m.actions);
        }
        let actions = std::mem::take(&mut m.actions);
        let mut commands = Vec::new();
        for a in &actions {
            match a.event {
                Action::Bank { row, bank } => self.panel.rows[row as usize & 3].bank = bank,
                Action::Focus(row) => self.panel.focus = row as usize & 3,
                Action::Instrument { device, index } => self
                    .panel
                    .select_instrument(device == orb_engine::song::Device::Tr808, index as usize),
                Action::KeyMode(k) => {
                    self.key_mode = match k {
                        MidiKeyMode::Synth => KeyMode::Synth,
                        MidiKeyMode::Patterns => KeyMode::Patterns,
                    }
                }
                // Program Synth: the panel's step editor, as the mouse; its edits are the
                // panel's events, which `Link::sync` sends and which mark the song modified
                Action::Synth {
                    synth,
                    button,
                    pressed,
                } => {
                    let id = format!("tb303_{}.{}", synth.min(1) + 1, button.name());
                    self.panel.midi_button(&id, pressed, now);
                }
                Action::DrumStep { device, step } => {
                    let is808 = device == orb_engine::song::Device::Tr808;
                    self.panel.toggle_drum_step(is808, step as usize);
                }
                Action::Flam => self.panel.press("tr909.flam_button", now),
                Action::Play | Action::Stop | Action::Record(_) | Action::Locate(_) => {
                    commands.extend(a.event.command());
                }
                _ => {
                    // a change of the song, as a mouse change of the panel: the song is modified
                    if let Some(c) = a.event.command() {
                        commands.push(c);
                        self.doc.modified = true;
                    }
                }
            }
        }
        if let Some(link) = &mut self.link
            && !commands.is_empty()
        {
            link.send(commands);
        }
        if let Some(m) = &mut self.midi {
            m.actions = actions;
        }
    }

    /// Options > MIDI Input...
    pub fn show_midi(&mut self) {
        if !self.midi_open {
            self.midi_serial += 1;
            self.midi_refresh();
        } else {
            self.raise_window(self.midi_id());
        }
        self.midi_open = true;
    }

    /// Lists the inputs again for the window (also while MIDI is off).
    fn midi_refresh(&mut self) {
        if let Some(m) = &mut self.midi {
            let device = m.input.device().clone();
            if device == Device::Off {
                // list without opening: Any for a moment would open every input
                self.midi_ports = m.input.list().unwrap_or_default();
            } else {
                self.midi_rescan();
                if let Some(m) = &self.midi {
                    self.midi_ports = m.input.ports().to_vec();
                }
            }
        }
    }

    /// Lists the inputs again now (as the once-a-second scan does): new inputs open with Any, a
    /// gone named input switches to Any.
    pub fn midi_rescan(&mut self) {
        if let Some(m) = &mut self.midi {
            let events = m.input.scan(Instant::now());
            self.midi_events(events);
        }
    }

    /// The id of the window now (for tests).
    pub fn midi_id(&self) -> egui::Id {
        midi_window_id(self.midi_serial)
    }

    /// Whether the window is open.
    pub fn midi_is_open(&self) -> bool {
        self.midi_open
    }

    /// Draws the window when it is open. Escape and the close button close it.
    pub fn midi_ui(&mut self, ctx: &Context) {
        if !self.midi_open {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.midi_open = false;
            return;
        }
        let mut open = true;
        let mut chosen: Option<MidiChoice> = None;
        let mut refresh = false;
        let choice = self.settings.midi.clone();
        let ports = &self.midi_ports;
        let running = self.midi.is_some();
        let open_names: Vec<String> = self.midi.as_ref().map_or(Vec::new(), |m| {
            m.input.open_names().into_iter().map(String::from).collect()
        });
        let screen = ctx.content_rect();
        egui::Window::new(TITLE)
            .id(midi_window_id(self.midi_serial))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen.center())
            .max_width(screen.width() - 2.0 * DIALOG_MARGIN)
            .show(ctx, |ui| {
                egui::Grid::new("midi_settings")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Device");
                        let missing = matches!(&choice.device, Device::Named(n)
                            if !ports.iter().any(|p| p.name == *n));
                        let shown = match &choice.device {
                            Device::Named(n) if missing => format!("{n} (not available)"),
                            d => device_text(d),
                        };
                        let r = egui::ComboBox::from_id_salt("midi_device")
                            .selected_text(shown)
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                let mut entries = vec![Device::Any, Device::Off];
                                for p in ports {
                                    let d = Device::Named(p.name.clone());
                                    if !entries.contains(&d) {
                                        entries.push(d);
                                    }
                                }
                                for d in entries {
                                    let on = choice.device == d;
                                    if ui.selectable_label(on, device_text(&d)).clicked() && !on {
                                        chosen = Some(MidiChoice {
                                            device: d,
                                            ..choice.clone()
                                        });
                                    }
                                }
                            });
                        refresh |= r.response.clicked();
                        ui.end_row();
                        ui.label("Channel");
                        egui::ComboBox::from_id_salt("midi_channel")
                            .selected_text(choice.channel.to_string())
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                for c in 1..=16u8 {
                                    let on = choice.channel == c;
                                    if ui.selectable_label(on, c.to_string()).clicked() && !on {
                                        chosen = Some(MidiChoice {
                                            channel: c,
                                            ..choice.clone()
                                        });
                                    }
                                }
                            });
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Remote control by the Standard MIDI Mapping; its notes follow \
                         Options > Program Synth / Select Patterns.",
                    )
                    .color(INK_DIM),
                );
                ui.add_space(6.0);
                ui.separator();
                ui.label(RichText::new("In use").strong());
                ui.add_space(2.0);
                let text = if !running {
                    "no MIDI input".to_string()
                } else if open_names.is_empty() {
                    "no input open".to_string()
                } else {
                    open_names.join(", ")
                };
                ui.label(text);
            });
        if !open {
            self.midi_open = false;
        }
        if refresh {
            self.midi_refresh();
        }
        if let Some(c) = chosen {
            self.midi_choose(c);
            self.midi_refresh();
        }
    }
}
