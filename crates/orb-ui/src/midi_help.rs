//! Help > Standard MIDI Mapping... (task-373): the original's Standard MIDI Mapping as the
//! standalone app applies it, in a scrollable window like Help > Plugin Usage's (its Markdown
//! blocks and drawing, [`crate::plugin_usage`]).
//!
//! The page is **generated from the mapping layer itself** ([`orb_player::midi`]): every control
//! change 0..127 and every note 0..127 is put through [`control_change`] and
//! [`StandardMapping`], and what they do is written out, named after the panel's controls
//! ([`crate::link::controls`]). So the page cannot drift from what the app does; the tests check
//! it against `docs/standard_midi_mapping.md` (the original's tables with their addresses).
//!
//! The standalone app's only: the plugin's Standard Mapping is off and has no setting in the
//! editor (`docs/plugin.md` section 8; its section notes are Help > Plugin Usage's), and the web
//! page has no MIDI input (`docs/web.md` section 6).

use std::collections::{BTreeMap, HashMap};

use egui::{self, Context, Key, Modifiers, RichText};
use orb_engine::song::Device;
use orb_player::midi::{
    Action, KeyMode, ROWS, StandardMapping, State, SynthButton, Timed, control_change,
};

use crate::app::App;
use crate::palette::AMBER;
use crate::plugin_usage::Block;

/// The window's title and the menu item's text without the dots.
pub const TITLE: &str = "Standard MIDI Mapping";

/// The pattern sections' names, by row.
pub const ROW_NAMES: [&str; 4] = ["303-1", "303-2", "808", "909"];

/// A device's name on the page.
fn device_name(d: Device) -> &'static str {
    match d {
        Device::Tb303_1 => "303-1",
        Device::Tb303_2 => "303-2",
        Device::Tr808 => "808",
        Device::Tr909 => "909",
        Device::Delay => "Delay",
        Device::Distortion => "Dist",
        Device::Pcf => "PCF",
        Device::Compressor => "Comp",
        _ => "?",
    }
}

/// A word of a control id as the panel's labels write it.
fn word(w: &str) -> String {
    match w {
        "ac" | "bd" | "sd" | "lt" | "mt" | "ht" | "rs" | "cp" | "cb" | "cy" | "oh" | "ch"
        | "hh" | "cc" | "rc" | "pcf" => w.to_uppercase(),
        "envmod" => "Env Mod".into(),
        "wave" => "Waveform".into(),
        "amt" => "Amount".into(),
        "dec" => "Decay".into(),
        "freq" => "Freq".into(),
        "q" => "Q".into(),
        "triplet" => "Triplet".into(),
        _ => {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }
    }
}

/// The 808's shared-slot switches, by its controller.
fn slot_switch(ctrl: u8) -> Option<&'static str> {
    Some(match ctrl {
        11 => "LT/LC switch",
        14 => "MT/MC switch",
        17 => "HT/HC switch",
        19 => "RS/CL switch",
        21 => "CP/MA switch",
        _ => return None,
    })
}

/// A device controller's name ("Cutoff", "BD Level"), from the panel's control ids.
fn control_name(names: &HashMap<(Device, u8), String>, d: Device, ctrl: u8) -> String {
    if d == Device::Tr808
        && let Some(s) = slot_switch(ctrl)
    {
        return s.into();
    }
    let id = names.get(&(d, ctrl)).map_or("", String::as_str);
    let name = id.split_once('.').map_or(id, |(_, n)| n);
    name.split('_').map(word).collect::<Vec<_>>().join(" ")
}

/// A mixer channel's field.
fn mixer_field(field: u8) -> &'static str {
    match field {
        0 => "Mix on/off",
        1 => "Level",
        2 => "Pan",
        3 => "Delay send",
        _ => "Dist on/off",
    }
}

/// The section of the CC table a control change belongs to, and its control's name.
fn cc_control(names: &HashMap<(Device, u8), String>, a: &Action) -> (String, String) {
    match *a {
        Action::DeviceParam { device, ctrl, .. } => (
            device_name(device).into(),
            control_name(names, device, ctrl),
        ),
        Action::MixerGlobal { id: 0, .. } => ("Mixer".into(), "Master level".into()),
        Action::MixerGlobal { id, .. } => ("Mixer".into(), format!("global {id}")),
        Action::MixerChannel { channel, field, .. } => (
            "Mixer".into(),
            format!("{} {}", ROW_NAMES[channel as usize & 3], mixer_field(field)),
        ),
        Action::Shuffle(_) => ("Transport".into(), "Shuffle".into()),
        Action::Instrument { device, .. } => (
            device_name(device).into(),
            "Instrument select (the step buttons' instrument)".into(),
        ),
        _ => ("?".into(), format!("{a:?}")),
    }
}

/// The value a control change's action carries.
fn action_value(a: &Action) -> Option<u8> {
    match *a {
        Action::DeviceParam { value, .. }
        | Action::MixerGlobal { value, .. }
        | Action::MixerChannel { value, .. }
        | Action::Shuffle(value) => Some(value),
        Action::Instrument { index, .. } => Some(index),
        _ => None,
    }
}

/// How a control change's value 0..127 becomes the control's: "0..127", "on from 64", a range.
fn value_text(values: &[u8; 128], instrument: bool) -> String {
    if values.iter().enumerate().all(|(v, &x)| x as usize == v) {
        return "0..127".into();
    }
    if values
        .iter()
        .enumerate()
        .all(|(v, &x)| x == u8::from(v >= 64))
    {
        return "off below 64, on from 64".into();
    }
    let (lo, hi) = (values[0], values[127]);
    if instrument {
        return format!("12 steps: instruments {}..{}", lo + 1, hi + 1);
    }
    format!("{lo}..{hi}")
}

/// One row of the CC table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CcRow {
    pub cc: u8,
    /// The table it is in: "303-1", "808", "Mixer", "PCF" ...
    pub section: String,
    pub control: String,
    pub value: String,
}

/// Every control change the layer maps, in CC order.
pub fn cc_rows() -> Vec<CcRow> {
    let names: HashMap<(Device, u8), String> = crate::link::controls()
        .into_iter()
        .map(|(id, k)| (k, id))
        .collect();
    let mut out = Vec::new();
    for cc in 0..=127u8 {
        let Some(a) = control_change(cc, 100) else {
            continue;
        };
        let mut values = [0u8; 128];
        for v in 0..=127u8 {
            values[v as usize] = control_change(cc, v)
                .as_ref()
                .and_then(action_value)
                .unwrap_or(0);
        }
        let (section, control) = cc_control(&names, &a);
        let instrument = matches!(a, Action::Instrument { .. });
        out.push(CcRow {
            cc,
            section,
            control,
            value: value_text(&values, instrument),
        });
    }
    out
}

/// What a note does in a mode, from a state where the song plays in song mode (so that the
/// song-mode notes show), as the page's words.
pub fn note_text(note: u8, mode: KeyMode) -> Option<String> {
    let mut m = StandardMapping::new();
    m.mode = mode;
    m.set_state(State {
        song_mode: true,
        ..State::default()
    });
    let mut out: Vec<Timed<Action>> = Vec::new();
    m.feed(0, &[0x90, note, 100], &mut out);
    let a = out.first()?.event;
    Some(match a {
        Action::KeyMode(_) if note == 64 => {
            "Switches between Program Synth and Select Patterns".into()
        }
        Action::KeyMode(KeyMode::Synth) => "Program Synth mode".into(),
        Action::KeyMode(KeyMode::Patterns) => "Select Patterns mode".into(),
        Action::Focus(r) => format!("Focus to the {}", ROW_NAMES[r as usize & 3]),
        Action::Play => "Play".into(),
        Action::Stop | Action::Locate(_) if note == 70 => {
            "Stop (stopped: to the loop start, then to bar 1)".into()
        }
        Action::Record(_) => "Record on/off (song mode only)".into(),
        Action::Locate(_) if note == 72 => "10 bars back (song mode only)".into(),
        Action::Locate(_) if note == 73 => "10 bars forward (song mode only)".into(),
        Action::DeviceParam {
            device, ctrl: 0, ..
        } => {
            if let Some(r) = ROWS.iter().position(|&d| d == device) {
                format!("{} pattern section on/off", ROW_NAMES[r])
            } else {
                format!("{} on/off", device_name(device))
            }
        }
        Action::MixerChannel { channel, field, .. } => {
            format!("{} {}", ROW_NAMES[channel as usize & 3], mixer_field(field))
        }
        Action::MixerGlobal { id: 2, value } => {
            format!("{} PCF on/off", ROW_NAMES[(value.max(1) - 1) as usize & 3])
        }
        Action::MixerGlobal { id: 1, value: 1 } => "Master Comp on/off".into(),
        Action::MixerGlobal { id: 1, value } => {
            format!("{} Comp on/off", ROW_NAMES[(value.max(2) - 2) as usize & 3])
        }
        other => format!("{other:?}"),
    })
}

/// The notes of one pattern section in Select Patterns mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternRow {
    pub section: &'static str,
    pub on_off: u8,
    /// Banks A..D.
    pub banks: [u8; 4],
    /// Patterns 1..8 of the shown bank.
    pub patterns: [u8; 8],
}

/// The pattern notes, from the layer in Select Patterns mode.
pub fn pattern_rows() -> Vec<PatternRow> {
    let mut rows: BTreeMap<usize, PatternRow> = BTreeMap::new();
    for note in 0..=127u8 {
        let mut m = StandardMapping::new();
        m.mode = KeyMode::Patterns;
        let mut out: Vec<Timed<Action>> = Vec::new();
        m.feed(0, &[0x90, note, 100], &mut out);
        let Some(a) = out.first().map(|t| t.event) else {
            continue;
        };
        let (r, slot) = match a {
            Action::DeviceParam {
                device, ctrl: 0, ..
            } if ROWS.contains(&device) => (ROWS.iter().position(|&d| d == device), 0),
            Action::Bank { row, bank } => (Some(row as usize), 1 + bank as usize),
            Action::DeviceParam {
                device,
                ctrl: 1,
                value,
            } => (ROWS.iter().position(|&d| d == device), 5 + value as usize),
            _ => continue,
        };
        let Some(r) = r else { continue };
        let row = rows.entry(r).or_insert(PatternRow {
            section: ROW_NAMES[r],
            on_off: 0,
            banks: [0; 4],
            patterns: [0; 8],
        });
        match slot {
            0 => row.on_off = note,
            1..=4 => row.banks[slot - 1] = note,
            _ => row.patterns[(slot - 5).min(7)] = note,
        }
    }
    rows.into_values().collect()
}

/// The 808's and the 909's instruments in their selection order (0 = AC; the notes 28..39 and
/// CC 64 / 93, `docs/standard_midi_mapping.md` section 7).
pub const INSTRUMENTS_808: [&str; 12] = [
    "AC", "BD", "SD", "LT", "MT", "HT", "RS", "CP", "CB", "CY", "OH", "CH",
];
pub const INSTRUMENTS_909: [&str; 12] = [
    "AC", "BD", "SD", "LT", "MT", "HT", "RS", "CP", "CH", "OH", "CC", "RC",
];

/// What the note-on of `note` does in Program Synth mode with the focus on row `r` (0..=3),
/// as the page's words; `None`: nothing.
pub fn synth_note_text(note: u8, r: u8) -> Option<String> {
    let mut m = StandardMapping::new();
    m.mode = KeyMode::Synth;
    m.set_focus(r);
    let mut out: Vec<Timed<Action>> = Vec::new();
    m.feed(0, &[0x90, note, 100], &mut out);
    Some(match out.first()?.event {
        Action::Synth { button, .. } => match button {
            SynthButton::Key(_) => "Pitch keys C to the high C".into(),
            SynthButton::Down => "Octave Down".into(),
            SynthButton::Up => "Octave Up".into(),
            SynthButton::Accent => "Accent".into(),
            SynthButton::Slide => "Slide".into(),
            SynthButton::NotePause => "Note/Pause".into(),
            SynthButton::Back => "Back".into(),
            SynthButton::PitchMode => "Pitch Mode".into(),
        },
        Action::DrumStep { .. } => "Steps 1..16 of the selected instrument, on/off".into(),
        Action::Instrument { device, index } => {
            let names = if device == Device::Tr808 {
                INSTRUMENTS_808
            } else {
                INSTRUMENTS_909
            };
            format!("Select {}", names[index as usize % 12])
        }
        Action::Flam => "Flam button on/off".into(),
        // the notes from 64 up: the switches' table
        _ => return None,
    })
}

/// The Program Synth notes of row `r` (0..=3), below 64: runs of notes that do the same, as
/// (the notes, what they do).
pub fn synth_rows(r: u8) -> Vec<(Vec<u8>, String)> {
    let mut rows: Vec<(Vec<u8>, String)> = Vec::new();
    for n in 0..64u8 {
        let Some(t) = synth_note_text(n, r) else {
            continue;
        };
        match rows.last_mut() {
            Some((notes, last)) if *last == t && notes.last() == Some(&(n - 1)) => notes.push(n),
            _ => rows.push((vec![n], t)),
        }
    }
    rows
}

/// A range of note numbers as text: "17..24".
fn span(notes: &[u8]) -> String {
    match (notes.first(), notes.last()) {
        (Some(a), Some(b)) if a != b => format!("{a}..{b}"),
        (Some(a), _) => a.to_string(),
        _ => String::new(),
    }
}

/// The page for a listening `channel` (1..16).
pub fn page(channel: u8) -> Vec<Block> {
    let mut b = vec![
        Block::Para(format!(
            "OpenRB-338 listens on **MIDI channel {channel}**, the channel set in Options > \
             MIDI Input... (Device \"None\" turns MIDI input off). Only note-ons and control \
             changes on that channel act; a note-off only lets go of a 303 button that a \
             Program Synth note holds. The controls move on the panel as for a mouse change."
        )),
        Block::Heading(2, "Notes: pattern selection (Select Patterns mode)".into()),
        Block::Para(
            "With Options > Select Patterns on, each pattern section has 13 notes: its on/off \
             switch, the banks A..D it shows, and the patterns 1..8 of the shown bank. A \
             pattern note selects that pattern of the bank the section shows."
                .into(),
        ),
    ];
    let rows = pattern_rows()
        .into_iter()
        .map(|r| {
            vec![
                r.section.to_string(),
                r.on_off.to_string(),
                span(&r.banks),
                span(&r.patterns),
            ]
        })
        .collect();
    b.push(Block::Table(
        vec![
            "Section".into(),
            "On/off".into(),
            "Banks A..D".into(),
            "Patterns 1..8".into(),
        ],
        rows,
    ));
    b.push(Block::Heading(2, "Notes: Program Synth mode".into()));
    b.push(Block::Para(
        "With Options > Program Synth on, the notes below 64 program the steps of the section \
         with the focus (a click in a row, the arrow keys or the focus notes 65..68), as its \
         buttons do. On a 303 a note presses its button and the note-off lets it go; a pitch \
         key sets only the pitch of the edit step, and Note/Pause makes the step a note or a \
         rest (a cleared step is a rest); on the 808 and the 909 a step note sets the step \
         of the selected instrument in the shown pattern to on (a low note on the 909) or \
         off. The notes from 64 up work as below."
            .into(),
    ));
    b.push(Block::Heading(3, "303-1, 303-2".into()));
    let rows = synth_rows(0)
        .into_iter()
        .map(|(notes, t)| vec![span(&notes), t])
        .collect();
    b.push(Block::Table(vec!["Note".into(), "Button".into()], rows));
    b.push(Block::Heading(3, "808, 909".into()));
    let (r808, r909) = (synth_rows(2), synth_rows(3));
    let mut rows = Vec::new();
    for (notes, t) in &r909 {
        let other = r808
            .iter()
            .find(|(n, _)| n == notes)
            .map_or("nothing".to_string(), |(_, t)| t.clone());
        rows.push(vec![span(notes), other, t.clone()]);
    }
    b.push(Block::Table(
        vec!["Note".into(), "808".into(), "909".into()],
        rows,
    ));
    b.push(Block::Heading(2, "Notes: switches (both modes)".into()));
    let rows = (64..=127u8)
        .filter_map(|n| note_text(n, KeyMode::Patterns).map(|t| vec![n.to_string(), t]))
        .collect();
    b.push(Block::Table(vec!["Note".into(), "Function".into()], rows));
    b.push(Block::Heading(2, "Control changes".into()));
    b.push(Block::Para(
        "Each control's value is the CC's value 0..127 unless the table says otherwise.".into(),
    ));
    let mut by_section: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    for r in cc_rows() {
        let row = vec![r.cc.to_string(), r.control, r.value];
        match by_section.iter_mut().find(|(s, _)| *s == r.section) {
            Some((_, v)) => v.push(row),
            None => by_section.push((r.section, vec![row])),
        }
    }
    for (section, rows) in by_section {
        b.push(Block::Heading(3, section));
        b.push(Block::Table(
            vec!["CC".into(), "Control".into(), "Value".into()],
            rows,
        ));
    }
    b
}

/// The id of the window of an open (`App::midi_help_serial`).
pub fn window_id(serial: u32) -> egui::Id {
    egui::Id::unique(("orb_midi_help_window", serial))
}

impl App {
    /// Help > Standard MIDI Mapping...
    pub fn show_midi_help(&mut self) {
        if !self.midi_help_open {
            self.midi_help_serial += 1;
        } else {
            self.raise_window(self.midi_help_id());
        }
        self.midi_help_open = true;
    }

    /// The id of the window now (for tests).
    pub fn midi_help_id(&self) -> egui::Id {
        window_id(self.midi_help_serial)
    }

    /// Whether the window is open.
    pub fn midi_help_is_open(&self) -> bool {
        self.midi_help_open
    }

    /// Draws the window when it is open. Escape and the close button close it.
    pub fn midi_help_ui(&mut self, ctx: &Context) {
        if !self.midi_help_open {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.midi_help_open = false;
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect();
        let size = egui::vec2(
            (screen.width() - 24.0).clamp(200.0, 580.0),
            (screen.height() - 40.0).clamp(150.0, 520.0),
        );
        let channel = self.settings.midi.channel.clamp(1, 16);
        let blocks = ctx.memory_mut(|m| {
            m.data
                .get_temp_mut_or_insert_with(
                    egui::Id::unique(("orb_midi_help_page", channel)),
                    || std::sync::Arc::new(page(channel)),
                )
                .clone()
        });
        egui::Window::new(TITLE)
            .id(self.midi_help_id())
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen.center())
            .default_size(size)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("Listening on channel {channel}"))
                        .strong()
                        .color(AMBER),
                );
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| crate::plugin_usage::draw(ui, &blocks));
            });
        if !open {
            self.midi_help_open = false;
        }
    }
}
