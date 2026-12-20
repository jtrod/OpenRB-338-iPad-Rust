//! The 303 pattern editors (task-274, docs/ui_spec.md section 23): two floating windows over the
//! panel, "303-1 Pattern Editor" and "303-2 Pattern Editor" (task-290), each fixed to its 303,
//! that edit one 303 pattern on a step grid with a 13-key piano roll and the Up, Down, Accent
//! and Slide rows. It edits only what the song stores for a 303 pattern (the 98
//! bytes of `docs/RBS42.txt`'s "303 " chunk: the shuffle flag, the length and 16 steps of note,
//! slide, accent, up, down and rest).
//!
//! Every change is one whole-pattern write through [`App::write_pattern`], the path of the Edit
//! menu's pattern commands and of the 303's Clear (`crate::link::Link::set_pattern`: the link's
//! pattern mirror, msg 41 sub 44 to the engine, the panel's step views; the song is marked
//! modified and the one-level Undo holds the former bytes). A drag is one change: its writes
//! keep the Undo of its first.
//!
//! The pure functions over a pattern's bytes ([`with_note`], [`shifted`], [`transposed`] and
//! the like) are the edits; [`Act`] is what the window asks for, run by [`App::editor_act`].
//! The window's frame (its placing, the header's controls, the grid's geometry and painting) is
//! shared with the drum editors (`crate::editor_frame`, task-280).
//!
//! The randomizer (task-379): the dice button after Shuffle opens a panel at the window's right
//! (Scale, Random or Alter, the Note, Accent and Slide amounts, Reroll, Apply) and highlights
//! the rows it changes on the piano roll and the flag rows. Its overlay
//! ([`crate::randomizer::overlay`] of the pattern) is a live preview: the engine plays it while
//! the window and its panel are open, sent as a whole pattern the song does not keep
//! ([`crate::link::Link::send_unsaved_pattern`]); the link's mirror, the song, its saving and
//! export keep the base, and the song is not marked modified. Apply writes the overlay as one
//! edit (one Undo). [`App::randomizer_sync`] keeps the engine's copy right every frame.

use egui::{Color32, Context, CornerRadius, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::editor_frame::{
    self as frame, ARROW, CELL_H, CELL_W, GAP, HEAD_H, KEY_W, LABEL_SIZE, Number, Placing, Press,
    SPLIT_H, cell_rect, dimmed, paint_columns,
};
pub use crate::editor_frame::{STEPS, step_pattern};
use crate::palette::{AMBER, BG, INK, INK_DIM, SLATE_DARK, SLATE_LINE};
use crate::randomizer::{self as rnd, Amount, Roll};

/// The pitches of the piano roll: C to the C an octave above (note bytes 0..=12).
pub const PITCHES: u8 = 13;
/// The bytes of a 303 pattern: the shuffle flag, the length, 16 steps of 6 bytes.
pub const PATTERN_BYTES: usize = 98;

/// Where step `s`'s six bytes start (note, slide, accent, up, down, rest).
fn step_at(s: usize) -> usize {
    2 + 6 * s
}

/// The note fields of a step.
const NOTE: usize = 0;
const REST: usize = 5;

/// A flag row of the editor, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Up,
    Down,
    Accent,
    Slide,
}

impl Flag {
    pub const ALL: [Flag; 4] = [Flag::Up, Flag::Down, Flag::Accent, Flag::Slide];

    /// The step byte the flag is (docs/song_load.md section 4.6: 1 slide, 2 accent, 3 up, 4
    /// down).
    pub fn field(self) -> usize {
        match self {
            Flag::Up => 3,
            Flag::Down => 4,
            Flag::Accent => 2,
            Flag::Slide => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Flag::Up => "Up",
            Flag::Down => "Down",
            Flag::Accent => "Accent",
            Flag::Slide => "Slide",
        }
    }
}

/// The pattern's length as the editor uses it: 1..=16 (a stored 0 or more than 16 is clamped).
pub fn length(bytes: &[u8]) -> usize {
    bytes[1].clamp(1, STEPS as u8) as usize
}

/// The pitch step `s` plays, `None` for a pause. A pause's stored pitch is not shown.
pub fn note(bytes: &[u8], s: usize) -> Option<u8> {
    let b = &bytes[step_at(s)..];
    (b[REST] == 0).then_some(b[NOTE])
}

/// Whether flag `f` of step `s` is on.
pub fn flag(bytes: &[u8], s: usize, f: Flag) -> bool {
    bytes[step_at(s) + f.field()] != 0
}

/// `bytes` with step `s` a note at `pitch` (rest off, the flags kept).
pub fn with_note(bytes: &[u8], s: usize, pitch: u8) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[step_at(s) + NOTE] = pitch;
    b[step_at(s) + REST] = 0;
    b
}

/// `bytes` with step `s` a pause: rest on, the stored pitch and the flags kept.
pub fn with_pause(bytes: &[u8], s: usize) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[step_at(s) + REST] = 1;
    b
}

/// `bytes` with flag `f` of step `s` set to `on`.
pub fn with_flag(bytes: &[u8], s: usize, f: Flag, on: bool) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[step_at(s) + f.field()] = u8::from(on);
    b
}

/// `bytes` with its length `n` (1..=16).
pub fn with_length(bytes: &[u8], n: u8) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[1] = n.clamp(1, STEPS as u8);
    b
}

/// `bytes` with its shuffle flag `on`.
pub fn with_shuffle(bytes: &[u8], on: bool) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[0] = u8::from(on);
    b
}

/// `bytes` with the steps rotated by one step, right (later) or left, wrapping within the
/// pattern's length; the steps beyond the length stay.
pub fn shifted(bytes: &[u8], right: bool) -> Vec<u8> {
    frame::shifted(bytes, 6, right)
}

/// `bytes` with every step's pitch moved by one semitone, up or down, wrapping over the 13
/// rows (12 up is 0, 0 down is 12). Pauses move too (their stored pitch); the Up and Down
/// flags stay. A stored pitch above 12 (not one of the rows) is left alone.
pub fn transposed(bytes: &[u8], up: bool) -> Vec<u8> {
    let mut b = bytes.to_vec();
    for s in 0..STEPS {
        let n = &mut b[step_at(s) + NOTE];
        if *n < PITCHES {
            *n = if up {
                (*n + 1) % PITCHES
            } else {
                (*n + PITCHES - 1) % PITCHES
            };
        }
    }
    b
}

/// Whether `pitch` (0 = C) is a black key.
pub fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// The key's name: C, C#, ... B, C.
pub fn pitch_name(pitch: u8) -> &'static str {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    NAMES[(pitch % 12) as usize]
}

/// The steps a drag from step `s0` at `p0` to step `s1` at `p1` crosses after `s0`, each at the
/// pitch on the straight line between the two (the line is followed when the mouse skips
/// steps between two frames). The same step gives `[(s1, p1)]`.
pub fn crossed(s0: usize, p0: u8, s1: usize, p1: u8) -> Vec<(usize, u8)> {
    if s0 == s1 {
        return vec![(s1, p1)];
    }
    let n = s0.abs_diff(s1);
    (1..=n)
        .map(|i| {
            let s = if s1 > s0 { s0 + i } else { s0 - i };
            let p = f64::from(p0) + (f64::from(p1) - f64::from(p0)) * i as f64 / n as f64;
            (s, p.round() as u8)
        })
        .collect()
}

/// What the editor's window asks for; [`App::editor_act`] runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// A bank button or the pattern number: show this pattern (0..=31) of the editor's 303,
    /// selected on the panel too, in both modes.
    Select(u8),
    Copy,
    Paste,
    Clear,
    /// The Length value; `drag` while its value is dragged (a drag is one change).
    Length {
        n: u8,
        drag: bool,
    },
    Shuffle,
    /// Shift right (later) or left.
    Shift {
        right: bool,
    },
    Transpose {
        up: bool,
    },
    /// The mouse went down on the piano roll at step `step`, pitch `pitch`.
    NoteDown {
        step: usize,
        pitch: u8,
    },
    /// The held mouse is over step `step`, pitch `pitch` of the piano roll.
    NoteMove {
        step: usize,
        pitch: u8,
    },
    /// The mouse went down on flag `flag` of step `step`.
    FlagDown {
        flag: Flag,
        step: usize,
    },
    /// The held mouse is over step `step`'s column (the drag stays in its row).
    FlagMove {
        step: usize,
    },
    /// The mouse went up: the end of a drag.
    Release,
    /// The dice button: opens or closes the randomizer panel (task-379).
    Dice,
    /// The randomizer's settings changed (the Scale, Random or Alter, an amount, a row's
    /// highlight).
    Randomizer(rnd::Settings),
    /// Reroll: a new roll with the same settings.
    Reroll,
    /// Apply: the overlay is written into the pattern (one Undo).
    Apply,
}

/// The randomizer of a window (task-379).
#[derive(Clone, Debug)]
pub struct Rand {
    /// The dice is latched: the panel is open.
    pub open: bool,
    /// The roll the overlay is made from.
    pub roll: Roll,
    /// The pattern Apply wrote the overlay into: the overlay rests on it (the engine plays the
    /// applied pattern) until the settings, the roll or the pattern change.
    applied: Option<u8>,
    /// What the engine holds instead of the base, if anything.
    sent: Option<Sent>,
    /// The song ([`App::doc_serial`]) the panel was opened on: a new song closes it.
    serial: u64,
    /// A drag over the row labels: the piano keys or the flag labels, the value its first row
    /// took, the last row set.
    rows_drag: Option<RowsDrag>,
    keys_down: bool,
    labels_down: bool,
    /// The settings changed since the settings file was written (it is written once no mouse
    /// button is down, not at every step of a slider's drag).
    unsaved: bool,
}

impl Default for Rand {
    fn default() -> Self {
        Self {
            open: false,
            roll: Roll::new(rnd::fresh_seed()),
            applied: None,
            sent: None,
            serial: 0,
            rows_drag: None,
            keys_down: false,
            labels_down: false,
            unsaved: false,
        }
    }
}

/// An overlay sent to the engine: its pattern, the link's pattern revision then
/// ([`crate::link::Link::pattern_rev`]: a new one means the engine may hold another copy now)
/// and the bytes.
#[derive(Clone, Debug)]
struct Sent {
    pattern: u8,
    rev: u64,
    bytes: Vec<u8>,
}

/// A drag over the row labels: the piano keys (`notes`) or the flag labels.
#[derive(Clone, Copy, Debug)]
struct RowsDrag {
    notes: bool,
    on: bool,
    last: usize,
}

/// A drag on a grid.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    /// On the piano roll: the last cell painted; `pause` while the press on a lit cell has not
    /// moved (a click there makes the step a pause); `wrote` once the drag changed the pattern.
    Notes {
        last: (usize, u8),
        pause: bool,
        wrote: bool,
    },
    /// On a flag row: the row, the value the first cell set, the last step painted.
    Flags {
        flag: Flag,
        on: bool,
        last: usize,
        wrote: bool,
    },
}

/// An editor's state, kept by the app (one per 303, `App::editors`).
#[derive(Clone, Debug, Default)]
pub struct Editor {
    /// Whether the window is open.
    pub open: bool,
    /// The 303 it edits (0 or 1; fixed, task-290) and the pattern shown (0..=31).
    pub synth: usize,
    pub pattern: u8,
    /// The window's placing and place.
    win: Placing,
    gesture: Option<Gesture>,
    /// A drag of the Length value wrote already (it keeps the Undo of its first change).
    length_wrote: bool,
    /// Whether the mouse was down on the piano roll and on the flag rows at the last frame.
    notes_down: bool,
    flags_down: bool,
    /// Where the window drew its parts last (for tests and the pointer).
    hits: Hits,
    /// The randomizer panel (task-379).
    pub rand: Rand,
}

/// Where the window drew its grids and buttons last.
#[derive(Clone, Debug, Default)]
struct Hits {
    notes: Option<Rect>,
    flags: Option<Rect>,
    buttons: Vec<(&'static str, Rect)>,
    /// The playing step the grid showed, and whether the steps beyond the length were dimmed.
    playing: Option<usize>,
    dimmed: bool,
    /// The piano keys' column and the flag rows' labels (the randomizer's row toggles).
    keys: Option<Rect>,
    labels: Option<Rect>,
}

/// The pairs of white keys that meet (E-F, B-high C), lower pitch first: a line on the grid
/// between their rows.
const WHITE_PAIRS: [(u8, u8); 2] = [(4, 5), (11, 12)];

/// The rows of a white and a black key on the grid, from the app's palette (the same in the
/// Classic and Modern skins).
const WHITE_ROW: Color32 = SLATE_DARK;
const BLACK_ROW: Color32 = BG;

/// The fill of the grid row of `pitch`: black-key rows darker than white-key rows.
pub fn row_fill(pitch: u8) -> Color32 {
    if is_black(pitch) {
        BLACK_ROW
    } else {
        WHITE_ROW
    }
}

impl Editor {
    /// An Apply rests only on its pattern: a change of the window's pattern ends it (section
    /// 23.1), so the overlay plays on the new pattern and again on the applied one after a
    /// switch back.
    fn rand_pattern_seen(&mut self) {
        if self.rand.applied.is_some_and(|p| p != self.pattern) {
            self.rand.applied = None;
        }
    }

    /// The editor of 303 `synth` (0 or 1), closed.
    pub fn new(synth: usize) -> Self {
        Self {
            synth: synth.min(1),
            ..Self::default()
        }
    }
}

/// The window's title of 303 `k` (0 or 1).
pub fn title(k: usize) -> &'static str {
    ["303-1 Pattern Editor", "303-2 Pattern Editor"][k.min(1)]
}

/// The Edit menu's item that opens the editor of 303 `k` (the ellipsis: it opens a window).
pub fn menu_item(k: usize) -> &'static str {
    ["303-1 Pattern Editor...", "303-2 Pattern Editor..."][k.min(1)]
}

/// The salt of the ids of the window of 303 `k` (the window's id is
/// `egui::Id::unique(salt(k))`).
pub fn salt(k: usize) -> &'static str {
    ["orb_pattern_editor_303_1", "orb_pattern_editor_303_2"][k.min(1)]
}

/// What the window shows of the song in a frame.
struct Shown {
    /// The pattern as it plays: the randomizer's overlay while there is one.
    bytes: Vec<u8>,
    /// The base under an overlay that differs from it (its notes and flags are outlined).
    base: Option<Vec<u8>>,
    /// The randomizer's settings while its panel is open.
    rand: Option<rnd::Settings>,
    synth: usize,
    pattern: u8,
    /// The step the 303 plays in this pattern, if it plays it.
    playing: Option<usize>,
    paste: bool,
}

impl App {
    /// The editor of 303 `k` (0 or 1).
    pub fn pattern_editor(&self, k: usize) -> &Editor {
        &self.editors[k.min(1)]
    }

    /// Edit > 303-1 or 303-2 Pattern Editor... and Cmd/Ctrl+E with that 303 focused: opens the
    /// window of 303 `k` on its selected pattern, or brings it to the front and switches it to
    /// that pattern; the editor takes the focus (`App::editor_focus`). Nothing without a song.
    pub fn open_pattern_editor(&mut self, k: usize) {
        if self.link.is_none() {
            return;
        }
        let k = k.min(1);
        let pattern = self.panel.rows[k].pattern;
        let e = &mut self.editors[k];
        e.pattern = pattern;
        e.win.open(e.open);
        e.open = true;
        e.gesture = None;
        self.editor_focus = Some(k);
    }

    /// Where the window of 303 `k` drew step `step`'s cell at `pitch` of the piano roll last.
    pub fn pattern_editor_note_cell(&self, k: usize, step: usize, pitch: u8) -> Option<Rect> {
        let r = self.pattern_editor(k).hits.notes?;
        Some(cell_rect(r, step, (PITCHES - 1 - pitch) as usize))
    }

    /// Where the window of 303 `k` drew step `step`'s cell of flag row `flag` last.
    pub fn pattern_editor_flag_cell(&self, k: usize, flag: Flag, step: usize) -> Option<Rect> {
        let r = self.pattern_editor(k).hits.flags?;
        let row = Flag::ALL.iter().position(|&f| f == flag)?;
        Some(cell_rect(r, step, row))
    }

    /// Where the window of 303 `k` was drawn last (`None` when closed).
    pub fn pattern_editor_window(&self, k: usize) -> Option<Rect> {
        let e = self.pattern_editor(k);
        e.win.window.filter(|_| e.open)
    }

    /// The playing step the grid of 303 `k` showed last, and whether it dimmed the steps beyond
    /// the pattern's length.
    pub fn pattern_editor_shown(&self, k: usize) -> (Option<usize>, bool) {
        let h = &self.pattern_editor(k).hits;
        (h.playing, h.dimmed)
    }

    /// Where the window of 303 `k` drew its button or value `name` last ("A", "number",
    /// "Copy", "Length", "Shuffle", "shift_left", "transpose_up", ...).
    pub fn pattern_editor_hit(&self, k: usize, name: &str) -> Option<Rect> {
        self.pattern_editor(k)
            .hits
            .buttons
            .iter()
            .find(|(n, _)| *n == name)
            .map(|&(_, r)| r)
    }

    /// Whether the randomizer panel of the window of 303 `k` is open (task-379).
    pub fn randomizer_open(&self, k: usize) -> bool {
        self.pattern_editor(k).rand.open
    }

    /// Restarts the roll of the window of 303 `k` from `seed` (tests, screenshots).
    pub fn set_randomizer_seed(&mut self, k: usize, seed: u64) {
        let r = &mut self.editors[k.min(1)].rand;
        r.roll = Roll::new(seed);
        r.applied = None;
    }

    /// The overlay the window of 303 `k` plays on its pattern: `None` unless the window and
    /// its panel are open on a song and no Apply rests on the pattern (task-379).
    pub fn randomizer_overlay(&self, k: usize) -> Option<Vec<u8>> {
        let k = k.min(1);
        let e = &self.editors[k];
        if !(e.open && e.rand.open) || e.rand.applied == Some(e.pattern) {
            return None;
        }
        let base = self.link.as_ref()?.pattern(k, e.pattern);
        Some(rnd::overlay(
            base,
            &self.settings.randomizer[k],
            &e.rand.roll,
        ))
    }

    /// Keeps the engine's copy of the randomizer's overlay right (task-379), every frame: the
    /// overlay of the window of 303 `k` goes to the engine when it changed or the engine may
    /// hold another copy of the pattern (an edit of the base, a song loaded); the base goes
    /// back where an overlay was sent and no longer plays (the panel or the window closed, the
    /// window switched patterns, Apply). Neither touches the song: the mirror keeps the base.
    /// A new song closes the panel. What the engine does not take now is sent at a later frame.
    pub(crate) fn randomizer_sync(&mut self, k: usize) {
        self.editors[k].rand_pattern_seen();
        let r = &mut self.editors[k].rand;
        if r.open && r.serial != self.doc_serial {
            r.open = false;
            r.applied = None;
        }
        let want = self
            .randomizer_overlay(k)
            .map(|o| (self.editors[k].pattern, o));
        let Some(link) = self.link.as_mut() else {
            self.editors[k].rand.sent = None;
            return;
        };
        let r = &mut self.editors[k].rand;
        let rev = link.pattern_rev();
        if let Some(s) = &r.sent
            && want.as_ref().is_none_or(|(p, _)| *p != s.pattern)
        {
            let base = link.pattern(k, s.pattern).to_vec();
            if !link.send_unsaved_pattern(k, s.pattern, &base) {
                return;
            }
            r.sent = None;
        }
        let Some((p, o)) = want else {
            return;
        };
        let current = r
            .sent
            .as_ref()
            .is_some_and(|s| s.pattern == p && s.rev == rev && s.bytes == o);
        // with nothing sent the engine holds the base
        if current || (r.sent.is_none() && o == link.pattern(k, p)) {
            return;
        }
        if link.send_unsaved_pattern(k, p, &o) {
            r.sent = Some(Sent {
                pattern: p,
                rev,
                bytes: o,
            });
        }
    }

    /// The selection rule (docs/ui_spec.md section 23), the drum editors' (task-290), in both
    /// modes: the editor shows its 303's selected pattern (a selection on the panel moves it,
    /// song playback's too; so does the switch of mode).
    pub(crate) fn editor_follow(&mut self, k: usize) {
        self.editors[k].pattern = self.panel.rows[k].pattern;
        self.editors[k].rand_pattern_seen();
    }

    /// The pattern of the editor of 303 `k` as the link holds it, after the panel's pending
    /// events were noted (an edit of the panel forgets the Undo first) and sent; `None` without
    /// a song.
    fn editor_bytes(&mut self, k: usize) -> Option<Vec<u8>> {
        self.link.as_ref()?;
        self.note_edits();
        let link = self.link.as_mut()?;
        link.forward(&mut self.panel);
        Some(link.pattern(k, self.editors[k].pattern).to_vec())
    }

    /// Writes `f` of the pattern of the editor of 303 `k` for the command `what`; with `keep` (a
    /// drag that wrote already) the Undo stays the one of the drag's first write. Whether it
    /// changed.
    fn editor_edit(
        &mut self,
        k: usize,
        what: &'static str,
        keep: bool,
        f: impl FnOnce(&[u8]) -> Vec<u8>,
    ) -> bool {
        let Some(before) = self.editor_bytes(k) else {
            return false;
        };
        let p = self.editors[k].pattern;
        let after = f(&before);
        let prev = if keep { self.undo.clone() } else { None };
        let changed = self.write_pattern(k, p, &after, what);
        if changed
            && let Some(u) = prev
            && u.row == k
            && u.pattern == p
        {
            self.undo = Some(u);
        }
        changed
    }

    /// Runs what the window of 303 `k` asked for.
    pub fn editor_act(&mut self, k: usize, a: Act) {
        const EDIT: &str = "Edit Pattern";
        if self.link.is_none() {
            return;
        }
        let k = k.min(1);
        let p = self.editors[k].pattern;
        match a {
            Act::Select(pattern) => self.editor_select(k, pattern),
            Act::Copy => {
                if self.editor_bytes(k).is_some() {
                    self.copy_pattern_at(k, p, false);
                }
            }
            Act::Paste => {
                if self.editor_bytes(k).is_some() {
                    self.paste_pattern_at(k, p);
                }
            }
            Act::Clear => {
                if self.editor_bytes(k).is_some() {
                    self.clear_pattern_at(k, p);
                }
            }
            Act::Length { n, drag } => {
                let keep = drag && self.editors[k].length_wrote;
                let changed = self.editor_edit(k, "Pattern Length", keep, |b| with_length(b, n));
                self.editors[k].length_wrote = drag && (keep || changed);
            }
            Act::Shuffle => {
                self.editor_edit(k, "Pattern Shuffle", false, |b| with_shuffle(b, b[0] == 0));
            }
            Act::Shift { right } => {
                self.editor_edit(k, "Shift Pattern", false, |b| shifted(b, right));
            }
            Act::Transpose { up } => {
                self.editor_edit(k, "Transpose Pattern", false, |b| transposed(b, up));
            }
            Act::NoteDown { step, pitch } => {
                let Some(bytes) = self.editor_bytes(k) else {
                    return;
                };
                let lit = note(&bytes, step) == Some(pitch);
                // a press on the lit cell waits: a click there makes a pause, a drag paints
                let wrote = !lit && self.editor_edit(k, EDIT, false, |b| with_note(b, step, pitch));
                self.editors[k].gesture = Some(Gesture::Notes {
                    last: (step, pitch),
                    pause: lit,
                    wrote,
                });
            }
            Act::NoteMove { step, pitch } => {
                let Some(Gesture::Notes { last, wrote, .. }) = self.editors[k].gesture else {
                    return;
                };
                if last == (step, pitch) {
                    return;
                }
                let cells = crossed(last.0, last.1, step, pitch);
                let changed = self.editor_edit(k, EDIT, wrote, |b| {
                    cells
                        .iter()
                        .fold(b.to_vec(), |b, &(s, n)| with_note(&b, s, n))
                });
                self.editors[k].gesture = Some(Gesture::Notes {
                    last: (step, pitch),
                    pause: false,
                    wrote: wrote || changed,
                });
            }
            Act::FlagDown { flag: f, step } => {
                let Some(bytes) = self.editor_bytes(k) else {
                    return;
                };
                let on = !flag(&bytes, step, f);
                let wrote = self.editor_edit(k, EDIT, false, |b| with_flag(b, step, f, on));
                self.editors[k].gesture = Some(Gesture::Flags {
                    flag: f,
                    on,
                    last: step,
                    wrote,
                });
            }
            Act::FlagMove { step } => {
                let Some(Gesture::Flags {
                    flag: f,
                    on,
                    last,
                    wrote,
                }) = self.editors[k].gesture
                else {
                    return;
                };
                if last == step {
                    return;
                }
                let changed = self.editor_edit(k, EDIT, wrote, |b| {
                    (last.min(step)..=last.max(step))
                        .fold(b.to_vec(), |b, s| with_flag(&b, s, f, on))
                });
                self.editors[k].gesture = Some(Gesture::Flags {
                    flag: f,
                    on,
                    last: step,
                    wrote: wrote || changed,
                });
            }
            Act::Release => {
                if let Some(Gesture::Notes {
                    last: (step, _),
                    pause: true,
                    ..
                }) = self.editors[k].gesture.take()
                {
                    self.editor_edit(k, EDIT, false, |b| with_pause(b, step));
                }
            }
            Act::Dice => {
                let serial = self.doc_serial;
                let r = &mut self.editors[k].rand;
                r.open = !r.open;
                r.serial = serial;
                // an Apply keeps resting through a close and a reopening (section 23.1)
                r.rows_drag = None;
            }
            Act::Randomizer(set) => {
                if self.settings.randomizer[k] != set {
                    self.settings.set_randomizer(k, set);
                    let r = &mut self.editors[k].rand;
                    r.unsaved = true;
                    r.applied = None;
                }
            }
            Act::Reroll => {
                let r = &mut self.editors[k].rand;
                r.roll = Roll::new(rnd::fresh_seed());
                r.applied = None;
            }
            Act::Apply => {
                let Some(o) = self.randomizer_overlay(k) else {
                    return;
                };
                let what = match self.settings.randomizer[k].mode {
                    rnd::Mode::Random => "Randomize Pattern",
                    rnd::Mode::Alter => "Alter Pattern",
                };
                self.editor_edit(k, what, false, |_| o);
                self.editors[k].rand.applied = Some(p);
            }
        }
    }

    /// The editor's selector: the pattern is selected on the panel, as a click on its button
    /// selects it (in song mode too, where a click records with record on).
    fn editor_select(&mut self, k: usize, pattern: u8) {
        let pattern = pattern.min(31);
        let e = &mut self.editors[k];
        e.pattern = pattern;
        e.gesture = None;
        e.rand_pattern_seen();
        if self.panel.rows[k].pattern != pattern {
            self.select_pattern(k, pattern);
        }
    }

    /// Draws the 303 editors' windows that are open, and runs what they ask for.
    pub(crate) fn pattern_editors_ui(&mut self, ctx: &Context) {
        for k in 0..2 {
            self.pattern_editor_ui(ctx, k);
            self.randomizer_sync(k);
        }
    }

    /// Draws the window of 303 `k` when it is open, and runs what it asks for.
    fn pattern_editor_ui(&mut self, ctx: &Context, k: usize) {
        if !self.editors[k].open {
            return;
        }
        if self.link.is_none() {
            self.editors[k].open = false;
            return;
        }
        self.editor_follow(k);
        let Some(link) = &self.link else {
            return;
        };
        let p = self.editors[k].pattern;
        let base = link.pattern(k, p).to_vec();
        let over = self.randomizer_overlay(k);
        let rand = self.editors[k]
            .rand
            .open
            .then_some(self.settings.randomizer[k]);
        let shown = Shown {
            bytes: over.clone().unwrap_or_else(|| base.clone()),
            base: over.filter(|o| *o != base).map(|_| base),
            rand,
            synth: k,
            pattern: p,
            playing: self.panel.playing_step303[k].filter(|_| self.panel.rows[k].pattern == p),
            // the system clipboard is not read every frame: Paste is always enabled, and a text
            // that is no pattern of this device is answered on the status line
            paste: true,
        };
        let plugin = self.is_plugin();
        let saved = if plugin {
            None
        } else if k == 0 {
            self.settings.pattern_editor_303_1_pos
        } else {
            self.settings.pattern_editor_303_2_pos
        };
        let mut acts = Vec::new();
        let mut length_drag = false;
        let mut win = std::mem::take(&mut self.editors[k].win);
        let editor = &mut self.editors[k];
        let spec = frame::Spec {
            id: egui::Id::unique(salt(k)),
            title: title(k),
            saved,
            guess: vec2(480.0, 340.0),
            keep: !plugin,
        };
        let out = frame::show_window(ctx, spec, &mut win, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let left = ui
                    .vertical(|ui| {
                        length_drag = window_ui(ui, editor, &shown, &mut acts);
                    })
                    .response
                    .rect;
                if let Some(set) = shown.rand {
                    // a line as high as the editor (egui's separator would take the whole
                    // height the screen leaves, and the window with it)
                    let (line, _) =
                        ui.allocate_exact_size(vec2(5.0, left.height()), Sense::hover());
                    ui.painter().line_segment(
                        [line.center_top(), line.center_bottom()],
                        Stroke::new(1.0, SLATE_LINE),
                    );
                    ui.vertical(|ui| randomizer_ui(ui, editor, set, &mut acts));
                }
            });
        });
        self.editors[k].win = win;
        if out.pressed {
            self.editor_focus = Some(k);
        }
        if !length_drag {
            self.editors[k].length_wrote = false;
        }
        for a in acts {
            self.editor_act(k, a);
        }
        // the place is saved once the window is let go (the standalone app's only)
        if let Some(pos) = out.save {
            if k == 0 {
                self.settings.set_pattern_editor_303_1_pos(Some(pos));
            } else {
                self.settings.set_pattern_editor_303_2_pos(Some(pos));
            }
            if let Err(e) = self.settings.save() {
                self.fail(e);
            }
        }
        // the randomizer's settings are written once the mouse is let go
        if self.editors[k].rand.unsaved && !ctx.input(|i| i.pointer.any_down()) {
            self.editors[k].rand.unsaved = false;
            if let Err(e) = self.settings.save() {
                self.fail(e);
            }
        }
        if !out.open {
            let e = &mut self.editors[k];
            e.open = false;
            e.gesture = None;
            // the overlay goes with the window: a reopened editor shows what plays
            e.rand.open = false;
            e.rand.rows_drag = None;
            self.editor_unfocus(k);
        }
    }
}

/// The window's content; what it asks for goes to `acts`. Whether the Length value is being
/// dragged.
fn window_ui(ui: &mut Ui, e: &mut Editor, s: &Shown, acts: &mut Vec<Act>) -> bool {
    e.hits.buttons.clear();
    let mut length_drag = false;
    let bank = s.pattern / 8;
    // ---- the top row ----
    ui.horizontal(|ui| {
        frame::compact(ui);
        if let Some(b) = frame::bank_buttons(ui, s.pattern, &mut e.hits.buttons) {
            acts.push(Act::Select(b * 8 + s.pattern % 8));
        }
        // the number between its arrows, which step through the 303's A1..D8 and stop at the
        // two ends (`step_pattern`; each window is fixed to its 303, task-290)
        let prev = step_pattern(s.pattern, false);
        let next = step_pattern(s.pattern, true);
        let n = frame::number_field(
            ui,
            s.pattern,
            prev.is_some(),
            next.is_some(),
            &mut e.hits.buttons,
        );
        let to = match n {
            Some(Number::Prev) => prev,
            Some(Number::Next) => next,
            Some(Number::Set(n)) => Some(bank * 8 + n),
            None => None,
        };
        if let Some(pattern) = to {
            acts.push(Act::Select(pattern));
        }
        ui.separator();
        match frame::edit_buttons(ui, s.paste, &mut e.hits.buttons) {
            Some("Copy") => acts.push(Act::Copy),
            Some("Paste") => acts.push(Act::Paste),
            Some(_) => acts.push(Act::Clear),
            None => {}
        }
        ui.separator();
        let h = frame::length_shuffle(ui, &s.bytes, &mut e.hits.buttons);
        length_drag = h.length_drag;
        if let Some((n, drag)) = h.length {
            acts.push(Act::Length { n, drag });
        }
        if h.shuffle {
            acts.push(Act::Shuffle);
        }
        if dice_button(ui, s.rand.is_some(), &mut e.hits.buttons) {
            acts.push(Act::Dice);
        }
    });
    ui.add_space(6.0);

    let len = length(&s.bytes);
    // the step columns take the width the top row gives, up to the Transpose column
    let content_w = ui.min_rect().width();
    let grid_w = (content_w - KEY_W - GAP - ARROW.x).max(CELL_W * STEPS as f32);
    let cw = grid_w / STEPS as f32;
    let block_w = KEY_W + grid_w + GAP + ARROW.x;
    // ---- the step numbers ----
    let (head, _) = ui.allocate_exact_size(vec2(block_w, HEAD_H), Sense::hover());
    frame::step_numbers(ui, head, head.left() + KEY_W, cw, len, s.playing);

    // ---- the piano roll ----
    let rows = PITCHES as usize;
    let (block, _) = ui.allocate_exact_size(vec2(block_w, CELL_H * rows as f32), Sense::hover());
    let keys = Rect::from_min_size(block.min, vec2(KEY_W, block.height()));
    let grid = Rect::from_min_size(
        pos2(block.left() + KEY_W, block.top()),
        vec2(grid_w, block.height()),
    );
    e.hits.notes = Some(grid);
    let painter = ui.painter().clone();
    for r in 0..rows {
        let pitch = PITCHES - 1 - r as u8;
        let black = is_black(pitch);
        let key = Rect::from_min_size(
            pos2(keys.left(), keys.top() + r as f32 * CELL_H),
            vec2(KEY_W, CELL_H),
        );
        // every key the column's full width, so all the names end at one right edge (the
        // user's review, round 1)
        let (fill, ink) = if black { (BG, INK_DIM) } else { (INK, BG) };
        painter.rect_filled(key.shrink(0.5), CornerRadius::same(2), fill);
        painter.text(
            pos2(key.right() - 5.0, key.center().y),
            egui::Align2::RIGHT_CENTER,
            pitch_name(pitch),
            egui::FontId::proportional(LABEL_SIZE),
            ink,
        );
        let row = Rect::from_min_size(
            pos2(grid.left(), grid.top() + r as f32 * CELL_H),
            vec2(grid_w, CELL_H),
        );
        painter.rect_filled(row, 0.0, row_fill(pitch));
        if s.rand.is_some_and(|r| r.note(pitch)) {
            paint_highlight(&painter, key, row);
        }
    }
    paint_columns(&painter, grid, len, s.playing);
    // a line where two white rows meet (E-F, B-C)
    for (_, upper) in WHITE_PAIRS {
        let y = grid.top() + (PITCHES - upper) as f32 * CELL_H;
        painter.line_segment(
            [pos2(grid.left(), y), pos2(grid.right(), y)],
            Stroke::new(1.0, SLATE_LINE),
        );
    }
    e.hits.playing = s.playing;
    e.hits.dimmed = len < STEPS;
    for st in 0..STEPS {
        if let Some(n) = note(&s.bytes, st).filter(|&n| n < PITCHES) {
            let c = cell_rect(grid, st, (PITCHES - 1 - n) as usize).shrink2(vec2(2.0, 2.0));
            painter.rect_filled(c, CornerRadius::same(2), dimmed(AMBER, st >= len));
        }
        // under an overlay, the base's note where the overlay has another
        if let Some(base) = &s.base
            && let Some(n) = note(base, st).filter(|&n| n < PITCHES)
            && note(&s.bytes, st) != Some(n)
        {
            let c = cell_rect(grid, st, (PITCHES - 1 - n) as usize).shrink2(vec2(3.0, 3.0));
            paint_base(&painter, c);
        }
    }
    e.hits.keys = s.rand.map(|_| keys);
    if let Some(mut set) = s.rand {
        let id = egui::Id::unique((salt(s.synth), "keys"));
        let pitch = |r: usize| PITCHES - 1 - r as u8;
        let r = &mut e.rand;
        let press = RowsPress {
            id,
            rect: keys,
            rows,
            notes: true,
        };
        let set_rows = press.run(ui, &mut r.keys_down, &mut r.rows_drag, |row| {
            set.note(pitch(row))
        });
        if !set_rows.is_empty() {
            for (row, on) in set_rows {
                set.set_note(pitch(row), on);
            }
            acts.push(Act::Randomizer(set));
        }
    }
    let id = egui::Id::unique((salt(s.synth), "notes"));
    match frame::grid_press(ui, id, grid, rows, &mut e.notes_down) {
        Some(Press::Down(step, row)) => acts.push(Act::NoteDown {
            step,
            pitch: PITCHES - 1 - row as u8,
        }),
        Some(Press::Held {
            cell: Some((step, row)),
            ..
        }) => acts.push(Act::NoteMove {
            step,
            pitch: PITCHES - 1 - row as u8,
        }),
        Some(Press::Release) => acts.push(Act::Release),
        _ => {}
    }
    // Transpose up and down at the grid's right, the pair centered on the piano roll
    let mid_y = grid.center().y;
    let tx = grid.right() + GAP;
    let up = Rect::from_min_size(pos2(tx, mid_y - 2.0 - ARROW.y), ARROW);
    let dn = Rect::from_min_size(pos2(tx, mid_y + 2.0), ARROW);
    let b = &mut e.hits.buttons;
    let sa = salt(s.synth);
    if frame::arrow_button(ui, up, vec2(0.0, -1.0), b, sa, "transpose_up") {
        acts.push(Act::Transpose { up: true });
    }
    if frame::arrow_button(ui, dn, vec2(0.0, 1.0), b, sa, "transpose_down") {
        acts.push(Act::Transpose { up: false });
    }

    // ---- the divider between the piano roll and the flag rows ----
    let (split, _) = ui.allocate_exact_size(vec2(block_w, SPLIT_H), Sense::hover());
    frame::divider(&painter, split, grid.right());

    // ---- the flag rows ----
    let frows = Flag::ALL.len();
    let (block, _) = ui.allocate_exact_size(vec2(block_w, CELL_H * frows as f32), Sense::hover());
    let flags = Rect::from_min_size(
        pos2(block.left() + KEY_W, block.top()),
        vec2(grid_w, block.height()),
    );
    e.hits.flags = Some(flags);
    let labels = Rect::from_min_size(block.min, vec2(KEY_W, block.height()));
    for (r, f) in Flag::ALL.into_iter().enumerate() {
        let y = block.top() + (r as f32 + 0.5) * CELL_H;
        let row = Rect::from_min_size(
            pos2(flags.left(), flags.top() + r as f32 * CELL_H),
            vec2(grid_w, CELL_H),
        );
        painter.rect_filled(row, 0.0, if r % 2 == 0 { WHITE_ROW } else { BLACK_ROW });
        let lit = s.rand.is_some_and(|set| set.flag(f));
        if lit {
            let label = Rect::from_min_size(
                pos2(labels.left(), labels.top() + r as f32 * CELL_H),
                vec2(KEY_W, CELL_H),
            );
            paint_highlight(&painter, label, row);
        }
        painter.text(
            pos2(block.left() + KEY_W - 6.0, y),
            egui::Align2::RIGHT_CENTER,
            f.label(),
            egui::FontId::proportional(LABEL_SIZE),
            if lit { INK } else { INK_DIM },
        );
    }
    paint_columns(&painter, flags, len, s.playing);
    for (r, f) in Flag::ALL.into_iter().enumerate() {
        for st in 0..STEPS {
            let cell = cell_rect(flags, st, r);
            if flag(&s.bytes, st, f) {
                let c = cell.shrink2(vec2(4.0, 4.0));
                painter.rect_filled(c, CornerRadius::same(2), dimmed(AMBER, st >= len));
            } else if s.base.as_ref().is_some_and(|b| flag(b, st, f)) {
                paint_base(&painter, cell.shrink2(vec2(5.0, 5.0)));
            }
        }
    }
    e.hits.labels = s.rand.map(|_| labels);
    if let Some(mut set) = s.rand {
        let id = egui::Id::unique((salt(s.synth), "labels"));
        let r = &mut e.rand;
        let press = RowsPress {
            id,
            rect: labels,
            rows: frows,
            notes: false,
        };
        let set_rows = press.run(ui, &mut r.labels_down, &mut r.rows_drag, |row| {
            set.flag(Flag::ALL[row])
        });
        if !set_rows.is_empty() {
            for (row, on) in set_rows {
                set.set_flag(Flag::ALL[row], on);
            }
            acts.push(Act::Randomizer(set));
        }
    }
    let id = egui::Id::unique((salt(s.synth), "flags"));
    match frame::grid_press(ui, id, flags, frows, &mut e.flags_down) {
        Some(Press::Down(step, row)) => acts.push(Act::FlagDown {
            flag: Flag::ALL[row],
            step,
        }),
        // the drag stays in its row: only the column counts
        Some(Press::Held {
            column: Some(step), ..
        }) => acts.push(Act::FlagMove { step }),
        Some(Press::Release) => acts.push(Act::Release),
        _ => {}
    }

    // ---- Shift at the bottom, centered under the step grid ----
    ui.add_space(6.0);
    let (row, _) = ui.allocate_exact_size(vec2(block_w, ARROW.y), Sense::hover());
    let mid = grid.center().x;
    let left = Rect::from_min_size(pos2(mid - 2.0 - ARROW.x, row.top()), ARROW);
    let right = Rect::from_min_size(pos2(mid + 2.0, row.top()), ARROW);
    let b = &mut e.hits.buttons;
    if frame::arrow_button(ui, left, vec2(-1.0, 0.0), b, sa, "shift_left") {
        acts.push(Act::Shift { right: false });
    }
    if frame::arrow_button(ui, right, vec2(1.0, 0.0), b, sa, "shift_right") {
        acts.push(Act::Shift { right: true });
    }
    length_drag
}

/// The tint of a row the randomizer changes, over the grid's row.
const HIGHLIGHT: Color32 = Color32::from_rgba_premultiplied(0x26, 0x1a, 0x00, 0x26);

/// A highlighted row (task-379): its label (`key`, a piano key or a flag row's label) gets an
/// amber bar at its left edge, its grid row an amber tint.
fn paint_highlight(painter: &egui::Painter, key: Rect, row: Rect) {
    painter.rect_filled(row, 0.0, HIGHLIGHT);
    let bar = Rect::from_min_size(key.min + vec2(1.0, 2.0), vec2(4.0, key.height() - 4.0));
    painter.rect_filled(bar, CornerRadius::same(1), AMBER);
}

/// The base's note or flag under an overlay that moved or removed it: an outline.
fn paint_base(painter: &egui::Painter, c: Rect) {
    painter.rect_stroke(
        c,
        CornerRadius::same(2),
        Stroke::new(1.0, INK_DIM.gamma_multiply(0.7)),
        egui::StrokeKind::Inside,
    );
}

/// The mouse on a column of row labels (the piano keys or the flag rows' labels), which toggle
/// the randomizer's rows as the step grid's cells toggle: a press toggles the row under it, a
/// drag gives every row it crosses the value the first row took.
struct RowsPress {
    id: egui::Id,
    rect: Rect,
    rows: usize,
    /// The piano keys (else the flag labels): a drag stays on the column it began on.
    notes: bool,
}

impl RowsPress {
    /// The rows to set in this frame, each with its value; `lit(row)` is a row's highlight;
    /// `was_down` is the column's press at the last frame, updated.
    fn run(
        self,
        ui: &Ui,
        was_down: &mut bool,
        drag: &mut Option<RowsDrag>,
        lit: impl Fn(usize) -> bool,
    ) -> Vec<(usize, bool)> {
        let r = ui.interact(self.rect, self.id, Sense::click_and_drag());
        let row_at = |p: egui::Pos2| {
            let row = ((p.y - self.rect.top()) / CELL_H).floor();
            (row >= 0.0).then_some((row as usize).min(self.rows - 1))
        };
        if let Some(row) = r.hover_pos().and_then(row_at) {
            let h = Rect::from_min_size(
                pos2(self.rect.left(), self.rect.top() + row as f32 * CELL_H),
                vec2(self.rect.width(), CELL_H),
            );
            ui.painter()
                .rect_filled(h, 0.0, Color32::from_white_alpha(18));
        }
        let down = r.is_pointer_button_down_on();
        let first = !*was_down;
        *was_down = down;
        if !down {
            if !first && drag.is_some_and(|d| d.notes == self.notes) {
                *drag = None;
            }
            return Vec::new();
        }
        let p = ui.input(|i| {
            if first {
                i.pointer.press_origin().or(i.pointer.latest_pos())
            } else {
                i.pointer.latest_pos()
            }
        });
        let Some(row) = p.and_then(row_at) else {
            return Vec::new();
        };
        if first {
            let on = !lit(row);
            *drag = Some(RowsDrag {
                notes: self.notes,
                on,
                last: row,
            });
            return vec![(row, on)];
        }
        let Some(d) = drag.as_mut().filter(|d| d.notes == self.notes) else {
            return Vec::new();
        };
        let (a, b) = (d.last.min(row), d.last.max(row));
        d.last = row;
        let on = d.on;
        (a..=b).filter(|&r| lit(r) != on).map(|r| (r, on)).collect()
    }
}

/// The dice button after Shuffle (task-379), latched while the randomizer's panel is open: a
/// die's face with five pips, painted in code as the editor's arrows are. Whether clicked.
fn dice_button(ui: &mut Ui, latched: bool, buttons: &mut Vec<(&'static str, Rect)>) -> bool {
    let h = ui.spacing().interact_size.y;
    let (rect, r) = ui.allocate_exact_size(vec2(h + 6.0, h), Sense::click());
    buttons.push(("dice", rect));
    let v = ui.style().interact_selectable(&r, latched);
    let fill = if latched {
        ui.visuals().selection.bg_fill
    } else {
        v.weak_bg_fill
    };
    ui.painter().rect(
        rect,
        v.corner_radius,
        fill,
        v.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let face = Rect::from_center_size(rect.center(), vec2(h - 5.0, h - 5.0));
    let ink = if latched || r.hovered() { INK } else { INK_DIM };
    ui.painter().rect_stroke(
        face,
        CornerRadius::same(3),
        Stroke::new(1.2, ink),
        egui::StrokeKind::Inside,
    );
    let q = face.width() * 0.27;
    let c = face.center();
    for d in [
        vec2(0.0, 0.0),
        vec2(-q, -q),
        vec2(q, -q),
        vec2(-q, q),
        vec2(q, q),
    ] {
        ui.painter().circle_filled(c + d, 1.4, ink);
    }
    r.on_hover_text("Randomizer").clicked()
}

/// The width of the randomizer's panel.
const RAND_W: f32 = 96.0;

/// The randomizer's panel at the window's right (task-379), top to bottom: the Scale dropdown,
/// Random and Alter (one selected), the Note, Accent and Slide amounts, Reroll and Apply.
fn randomizer_ui(ui: &mut Ui, e: &mut Editor, mut set: rnd::Settings, acts: &mut Vec<Act>) {
    let before = set;
    let b = &mut e.hits.buttons;
    ui.set_width(RAND_W);
    frame::compact(ui);
    // the header: the title's font, larger and brighter than the section labels, over a line
    let (head, _) = ui.allocate_exact_size(vec2(RAND_W, 22.0), Sense::hover());
    ui.painter().text(
        head.left_center(),
        egui::Align2::LEFT_CENTER,
        "Randomizer",
        egui::TextStyle::Heading.resolve(ui.style()),
        INK,
    );
    b.push(("randomizer_header", head));
    let (line, _) = ui.allocate_exact_size(vec2(RAND_W, 5.0), Sense::hover());
    ui.painter().line_segment(
        [line.left_center(), line.right_center()],
        Stroke::new(1.0, SLATE_LINE),
    );
    ui.label("Scale");
    let names = rnd::scale_names();
    let chosen = rnd::scale_of(set.notes);
    let r = egui::ComboBox::from_id_salt(egui::Id::unique((salt(e.synth), "scale")))
        .width(RAND_W)
        .height(400.0)
        .selected_text(chosen.map_or("", |i| names[i]))
        .show_ui(ui, |ui| {
            for (i, n) in names.iter().enumerate() {
                let r = ui.selectable_label(chosen == Some(i), *n);
                b.push((n, r.rect));
                if r.clicked() {
                    set.notes = rnd::scale_notes(i);
                }
            }
        });
    b.push(("scale", r.response.rect));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().button_padding.x = 2.0;
        for (m, name, label) in [
            (rnd::Mode::Random, "random", "Random"),
            (rnd::Mode::Alter, "alter", "Alter"),
        ] {
            let r = ui.add(egui::Button::selectable(set.mode == m, label));
            b.push((name, r.rect));
            if r.clicked() {
                set.mode = m;
            }
        }
    });
    ui.add_space(6.0);
    ui.label("Amount");
    for a in Amount::ALL {
        // the name over its slider: the panel stays narrow enough for the window to fit the
        // panel's native width (624 points)
        ui.label(egui::RichText::new(a.label()).size(12.0).color(INK_DIM));
        ui.spacing_mut().slider_width = RAND_W - 48.0;
        let mut v = set.amounts[a as usize];
        let r = ui.add(egui::Slider::new(&mut v, 0..=100).suffix("%"));
        b.push((AMOUNT_HITS[a as usize], r.rect));
        set.amounts[a as usize] = v;
    }
    ui.add_space(8.0);
    let size = vec2(RAND_W, ui.spacing().interact_size.y + 2.0);
    let r = ui.add_sized(size, egui::Button::new("Reroll"));
    b.push(("reroll", r.rect));
    if r.clicked() {
        acts.push(Act::Reroll);
    }
    let r = ui.add_sized(size, egui::Button::new("Apply"));
    b.push(("apply", r.rect));
    if r.clicked() {
        acts.push(Act::Apply);
    }
    if set != before {
        acts.push(Act::Randomizer(set));
    }
}

/// The names [`App::pattern_editor_hit`] knows the amounts' sliders by.
const AMOUNT_HITS: [&str; 3] = ["amount_note", "amount_accent", "amount_slide"];

impl App {
    /// Where the window of 303 `k` drew the piano key of `pitch` last while its randomizer's
    /// panel was open (a press there toggles the row's highlight).
    pub fn pattern_editor_key(&self, k: usize, pitch: u8) -> Option<Rect> {
        let r = self.pattern_editor(k).hits.keys?;
        let row = (PITCHES - 1).checked_sub(pitch)? as f32;
        Some(Rect::from_min_size(
            pos2(r.left(), r.top() + row * CELL_H),
            vec2(r.width(), CELL_H),
        ))
    }

    /// Where the window of 303 `k` drew the label of flag row `f` last while its randomizer's
    /// panel was open.
    pub fn pattern_editor_label(&self, k: usize, f: Flag) -> Option<Rect> {
        let r = self.pattern_editor(k).hits.labels?;
        let row = Flag::ALL.iter().position(|&x| x == f)? as f32;
        Some(Rect::from_min_size(
            pos2(r.left(), r.top() + row * CELL_H),
            vec2(r.width(), CELL_H),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pattern: the cleared steps (note 0, rest on), length 16, no shuffle.
    fn empty() -> Vec<u8> {
        let mut b = vec![0u8; PATTERN_BYTES];
        b[1] = 16;
        for s in 0..STEPS {
            b[step_at(s) + REST] = 1;
        }
        b
    }

    #[test]
    fn a_note_clears_the_rest_and_a_pause_keeps_the_pitch() {
        let b = with_note(&empty(), 3, 7);
        assert_eq!(note(&b, 3), Some(7));
        let b = with_pause(&b, 3);
        assert_eq!(note(&b, 3), None);
        assert_eq!(b[step_at(3) + NOTE], 7, "the stored pitch stays");
        assert_eq!(note(&with_note(&b, 3, 12), 3), Some(12));
    }

    #[test]
    fn up_and_down_are_independent_fields() {
        let b = with_flag(&empty(), 0, Flag::Up, true);
        let b = with_flag(&b, 0, Flag::Down, true);
        assert!(flag(&b, 0, Flag::Up) && flag(&b, 0, Flag::Down));
        assert_eq!(&b[step_at(0)..step_at(0) + 6], &[0, 0, 0, 1, 1, 1]);
        let b = with_flag(&b, 0, Flag::Slide, true);
        let b = with_flag(&b, 0, Flag::Accent, true);
        assert_eq!(&b[step_at(0)..step_at(0) + 6], &[0, 1, 1, 1, 1, 1]);
        let b = with_flag(&b, 0, Flag::Up, false);
        assert_eq!(&b[step_at(0)..step_at(0) + 6], &[0, 1, 1, 0, 1, 1]);
    }

    #[test]
    fn shift_wraps_within_the_length() {
        let mut b = with_length(&empty(), 4);
        for s in 0..STEPS {
            b = with_note(&b, s, s as u8 % 13);
        }
        let r = shifted(&b, true);
        let notes: Vec<_> = (0..STEPS).map(|s| note(&r, s).unwrap()).collect();
        assert_eq!(&notes[..4], &[3, 0, 1, 2]);
        assert_eq!(
            &notes[4..],
            &(4..16).map(|n| n % 13).collect::<Vec<u8>>()[..]
        );
        assert_eq!(shifted(&r, false), b, "left undoes right");
        // the whole step moves, flags and rest with it
        let f = with_flag(&with_pause(&b, 0), 0, Flag::Accent, true);
        let r = shifted(&f, false);
        assert_eq!(note(&r, 3), None);
        assert!(flag(&r, 3, Flag::Accent));
    }

    #[test]
    fn transpose_wraps_over_13_rows_and_keeps_up_and_down() {
        let b = with_flag(&with_note(&empty(), 0, 12), 0, Flag::Up, true);
        let b = with_note(&b, 1, 0);
        let up = transposed(&b, true);
        assert_eq!(note(&up, 0), Some(0), "12 up is 0");
        assert_eq!(note(&up, 1), Some(1));
        assert!(flag(&up, 0, Flag::Up));
        let dn = transposed(&b, false);
        assert_eq!(note(&dn, 0), Some(11));
        assert_eq!(note(&dn, 1), Some(12), "0 down is 12");
        // a pause's pitch moves too, unseen; a pitch above 12 stays
        assert_eq!(up[step_at(2) + NOTE], 1);
        let mut odd = empty();
        odd[step_at(5) + NOTE] = 20;
        assert_eq!(transposed(&odd, true)[step_at(5) + NOTE], 20);
        assert_eq!(transposed(&transposed(&b, true), false), b);
    }

    #[test]
    fn length_and_shuffle_are_the_header() {
        let b = with_shuffle(&with_length(&empty(), 7), true);
        assert_eq!(&b[..2], &[1, 7]);
        assert_eq!(with_length(&b, 0)[1], 1);
        assert_eq!(with_length(&b, 30)[1], 16);
        assert_eq!(length(&with_length(&b, 0)), 1);
    }

    #[test]
    fn a_drag_crosses_every_step_on_the_line() {
        assert_eq!(crossed(2, 5, 2, 7), vec![(2, 7)]);
        assert_eq!(crossed(0, 0, 4, 4), vec![(1, 1), (2, 2), (3, 3), (4, 4)]);
        assert_eq!(crossed(5, 12, 3, 12), vec![(4, 12), (3, 12)]);
    }

    #[test]
    fn the_number_arrows_run_a1_to_d8_of_the_303_and_stop_at_the_ends() {
        assert_eq!(step_pattern(7, true), Some(8), "A8 to B1");
        assert_eq!(step_pattern(8, false), Some(7));
        assert_eq!(step_pattern(0, false), None, "A1 is the first");
        assert_eq!(step_pattern(31, true), None, "D8 is the last");
    }

    #[test]
    fn each_303_has_its_own_window() {
        assert_eq!(title(0), "303-1 Pattern Editor");
        assert_eq!(title(1), "303-2 Pattern Editor");
        assert_eq!(menu_item(0), "303-1 Pattern Editor...");
        assert_eq!(menu_item(1), "303-2 Pattern Editor...");
        assert_ne!(salt(0), salt(1));
        assert_eq!(Editor::new(1).synth, 1);
        assert!(!Editor::new(0).open);
    }

    #[test]
    fn the_black_keys() {
        let black: Vec<u8> = (0..PITCHES).filter(|&p| is_black(p)).collect();
        assert_eq!(black, vec![1, 3, 6, 8, 10]);
        // the app's palette, not the skin's: black-key rows darker than white-key rows
        assert_eq!(row_fill(0), SLATE_DARK);
        assert_eq!(row_fill(1), BG);
        assert_eq!(row_fill(12), SLATE_DARK);
        assert_eq!(pitch_name(12), "C");
        assert_eq!(pitch_name(1), "C#");
    }
}
