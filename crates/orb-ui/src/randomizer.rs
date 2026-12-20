//! The 303 pattern editor's randomizer (task-379, docs/ui_spec.md section 23, "The
//! randomizer"): the pure part. The panel's settings ([`Settings`]: Random or Alter, the rows it
//! changes, the Note, Accent and Slide amounts), a roll ([`Roll`]: fixed random numbers per
//! step) and the overlay they make of a pattern ([`overlay`]), recomputed whenever the base
//! pattern, the settings or the roll change. The editor plays it live and Apply writes it
//! (`crate::pattern_editor`).
//!
//! The randomizer's ideas and scales come from lovkov-ops' pull request 9 (its `random.rs` and
//! `scale.rs`), redesigned by the user on 2026-12-04.

use crate::pattern_editor::{Flag, PITCHES, STEPS, length};

/// The share of steps Random makes notes at the Note amount 100% (the natural random line).
pub const NOTE_LINE: f64 = 0.75;
/// The share of note steps Random gives an Up (or a Down) at the Note amount 100%.
pub const UPDOWN_LINE: f64 = 0.25;

/// The note rows of the piano roll as a mask: bit `n` for pitch `n` (0 = C .. 12 = high C).
pub type Notes = u16;

/// All 13 rows.
pub const ALL_NOTES: Notes = (1 << PITCHES) - 1;

/// The Scale list after "None" and "Chromatic (All Notes)": rooted on C (the 303's octave is C
/// to high C, so there is no key), the notes as semitones above C.
pub const SCALES: [(&str, &[u8]); 11] = [
    ("Major", &[0, 2, 4, 5, 7, 9, 11]),
    ("Minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("Harmonic minor", &[0, 2, 3, 5, 7, 8, 11]),
    ("Dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("Phrygian", &[0, 1, 3, 5, 7, 8, 10]),
    ("Major pentatonic", &[0, 2, 4, 7, 9]),
    ("Minor pentatonic", &[0, 3, 5, 7, 10]),
    ("Blues", &[0, 3, 5, 6, 7, 10]),
    ("Whole-tone", &[0, 2, 4, 6, 8, 10]),
    // whole-half
    ("Diminished", &[0, 2, 3, 5, 6, 8, 9, 11]),
    // root, fifth, flat seventh
    ("Bass", &[0, 7, 10]),
];

/// The entries of the Scale dropdown, top to bottom.
pub fn scale_names() -> Vec<&'static str> {
    let mut v = vec!["None", "Chromatic (All Notes)"];
    v.extend(SCALES.iter().map(|(n, _)| *n));
    v
}

/// The note rows of the dropdown's entry `i` ([`scale_names`]): the scale's notes, with high C
/// when C is one.
pub fn scale_notes(i: usize) -> Notes {
    match i {
        0 => 0,
        1 => ALL_NOTES,
        _ => SCALES.get(i - 2).map_or(0, |(_, steps)| {
            let m = steps.iter().fold(0u16, |m, &s| m | 1 << s);
            if m & 1 != 0 { m | 1 << 12 } else { m }
        }),
    }
}

/// The dropdown's entry the rows `notes` are, `None` for a manual highlight that is none of
/// them (the dropdown then shows nothing).
pub fn scale_of(notes: Notes) -> Option<usize> {
    (0..scale_names().len()).find(|&i| scale_notes(i) == notes & ALL_NOTES)
}

/// Random makes new values; Alter moves the values the pattern has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Random,
    Alter,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Random => "random",
            Mode::Alter => "alter",
        }
    }

    pub fn from_name(s: &str) -> Option<Mode> {
        match s {
            "random" => Some(Mode::Random),
            "alter" => Some(Mode::Alter),
            _ => None,
        }
    }
}

/// The amounts, in the panel's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Amount {
    Note,
    Accent,
    Slide,
}

impl Amount {
    pub const ALL: [Amount; 3] = [Amount::Note, Amount::Accent, Amount::Slide];

    pub fn label(self) -> &'static str {
        match self {
            Amount::Note => "Note",
            Amount::Accent => "Accent",
            Amount::Slide => "Slide",
        }
    }
}

/// The panel's settings of one 303 window, kept in the app's settings file (not in the song).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    /// The highlighted note rows: the notes Random draws from; Alter moves the notes when any
    /// is highlighted.
    pub notes: Notes,
    /// The highlighted flag rows, in [`Flag::ALL`]'s order (Up, Down, Accent, Slide).
    pub flags: [bool; 4],
    /// Note, Accent and Slide, 0..=100 (%).
    pub amounts: [u8; 3],
}

impl Default for Settings {
    /// Random, the Minor scale, Accent and Slide highlighted, Note 100%, Accent and Slide 25%.
    fn default() -> Self {
        Self {
            mode: Mode::Random,
            notes: scale_notes(3),
            flags: [false, false, true, true],
            amounts: [100, 25, 25],
        }
    }
}

impl Settings {
    /// Whether flag row `f` is highlighted.
    pub fn flag(&self, f: Flag) -> bool {
        self.flags[flag_index(f)]
    }

    pub fn set_flag(&mut self, f: Flag, on: bool) {
        self.flags[flag_index(f)] = on;
    }

    /// Whether note row `pitch` is highlighted.
    pub fn note(&self, pitch: u8) -> bool {
        pitch < PITCHES && self.notes & (1 << pitch) != 0
    }

    pub fn set_note(&mut self, pitch: u8, on: bool) {
        if pitch < PITCHES {
            if on {
                self.notes |= 1 << pitch;
            } else {
                self.notes &= !(1 << pitch);
            }
        }
    }

    /// Amount `a` as a share, 0..=1.
    pub fn amount(&self, a: Amount) -> f64 {
        f64::from(self.amounts[a as usize].min(100)) / 100.0
    }
}

fn flag_index(f: Flag) -> usize {
    Flag::ALL.iter().position(|&x| x == f).unwrap_or(0)
}

/// A small random number generator (xorshift64*, as pull request 9's): enough for musical
/// randomness, no crate.
#[derive(Clone, Copy, Debug)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        // splitmix64 of the seed, so near seeds give unrelated streams; never 0
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        Self(if z == 0 { 0x9e37_79b9_7f4a_7c15 } else { z })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number in 0.0..1.0.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The numbers of one step in a roll, each in 0..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepNumbers {
    /// Random: a note when below the Note amount x [`NOTE_LINE`].
    pub note: f64,
    /// Random: the note row drawn from the highlighted ones.
    pub pitch: f64,
    /// Random: an Up or a Down on a note step when below the Note amount x [`UPDOWN_LINE`]
    /// (one of the two rows) or x 2 [`UPDOWN_LINE`] (both).
    pub updown: f64,
    /// Random, both Up and Down highlighted: Up below 0.5, else Down.
    pub dir: f64,
    pub accent: f64,
    pub slide: f64,
    /// Alter: the step takes part in a row's shuffle when below the row's amount (one number
    /// for all the rows).
    pub alter: f64,
    /// Alter: the step's place in the one shuffle order.
    pub order: f64,
}

/// A roll: the fixed numbers of every step, from a seed. Moving an amount compares the same
/// numbers with another threshold, so values come and go at the edge and nothing reshuffles;
/// Reroll takes a new seed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub seed: u64,
    pub steps: [StepNumbers; STEPS],
}

impl Roll {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let steps = std::array::from_fn(|_| StepNumbers {
            note: rng.unit(),
            pitch: rng.unit(),
            updown: rng.unit(),
            dir: rng.unit(),
            accent: rng.unit(),
            slide: rng.unit(),
            alter: rng.unit(),
            order: rng.unit(),
        });
        Self { seed, steps }
    }
}

/// A seed for a new roll: the clock (the page's on the web) and a counter.
pub fn fresh_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    #[cfg(not(target_arch = "wasm32"))]
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    #[cfg(target_arch = "wasm32")]
    let t = (js_sys::Date::now() as u64) ^ ((js_sys::Math::random() * 9.0e15) as u64);
    Rng::new(t ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15)).next_u64()
}

/// The step fields (docs/song_load.md section 4.6).
const NOTE: usize = 0;
const REST: usize = 5;

fn at(s: usize) -> usize {
    2 + 6 * s
}

/// The overlay of `base` (98 bytes): what the randomizer's `settings` and `roll` make of it.
/// Only the highlighted rows change, and only within the pattern's length; the header and the
/// steps beyond the length stay.
pub fn overlay(base: &[u8], settings: &Settings, roll: &Roll) -> Vec<u8> {
    match settings.mode {
        Mode::Random => random(base, settings, roll),
        Mode::Alter => alter(base, settings, roll),
    }
}

/// Random: new values in the highlighted rows.
/// - Note (when any note row is highlighted): a step is a note when its number is below the Note
///   amount x 0.75 (100%: about 3 steps in 4; less thins them in a fixed order; 0%: all rests), its
///   pitch drawn from the highlighted rows; a rest keeps its stored pitch.
/// - Up and Down follow the Note amount on the note steps: on when the step's number is below the
///   amount x 0.25 (each), with both highlighted split between them by a second number (never both
///   on one step); off on a rest.
/// - Accent and Slide: on when the step's number is below the amount.
fn random(base: &[u8], s: &Settings, roll: &Roll) -> Vec<u8> {
    let mut b = base.to_vec();
    let len = length(base);
    let pool: Vec<u8> = (0..PITCHES).filter(|&p| s.note(p)).collect();
    let note = s.amount(Amount::Note);
    let (up, down) = (s.flag(Flag::Up), s.flag(Flag::Down));
    for (st, n) in roll.steps.iter().enumerate().take(len) {
        let i = at(st);
        if !pool.is_empty() {
            if n.note < note * NOTE_LINE {
                let k = ((n.pitch * pool.len() as f64) as usize).min(pool.len() - 1);
                b[i + NOTE] = pool[k];
                b[i + REST] = 0;
            } else {
                b[i + REST] = 1;
            }
        }
        let is_note = b[i + REST] == 0;
        let (fu, fd) = (i + Flag::Up.field(), i + Flag::Down.field());
        match (up, down) {
            (true, true) => {
                let on = is_note && n.updown < note * 2.0 * UPDOWN_LINE;
                b[fu] = u8::from(on && n.dir < 0.5);
                b[fd] = u8::from(on && n.dir >= 0.5);
            }
            (true, false) => {
                b[fu] = u8::from(is_note && n.updown < note * UPDOWN_LINE);
                if b[fu] != 0 {
                    b[fd] = 0;
                }
            }
            (false, true) => {
                b[fd] = u8::from(is_note && n.updown < note * UPDOWN_LINE);
                if b[fd] != 0 {
                    b[fu] = 0;
                }
            }
            (false, false) => {}
        }
        if s.flag(Flag::Accent) {
            b[i + Flag::Accent.field()] = u8::from(n.accent < s.amount(Amount::Accent));
        }
        if s.flag(Flag::Slide) {
            b[i + Flag::Slide.field()] = u8::from(n.slide < s.amount(Amount::Slide));
        }
    }
    b
}

/// The steps that take part in a row's shuffle at `amount` (those within `len` whose number is
/// below it and that `may` lets take part), in the roll's one shuffle order.
fn taking_part(roll: &Roll, len: usize, amount: f64, may: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut v: Vec<usize> = (0..len)
        .filter(|&s| roll.steps[s].alter < amount && may(s))
        .collect();
    v.sort_by(|&a, &b| {
        roll.steps[a]
            .order
            .total_cmp(&roll.steps[b].order)
            .then(a.cmp(&b))
    });
    v
}

/// Whether step `st` of `base` may take part in Alter's Note row: a rest, or a note on a
/// highlighted row.
fn note_or_rest(base: &[u8], st: usize, s: &Settings) -> bool {
    base[at(st) + REST] != 0 || s.note(base[at(st) + NOTE])
}

/// Alter: the values move instead of new ones being made. A row's amount is the share of the
/// steps that take part; they pass their values along one cycle in the roll's shuffle order,
/// so at 100% every step's value moves elsewhere. All the rows share the numbers and the order,
/// so rows with equal amounts move together. The Note row (note and rest together, when any
/// note row is highlighted), Up and Down use the Note amount; Accent and Slide their own. The
/// highlighted note rows filter the Note row (the user's decision of 2026-12-04, task-380): only
/// rests and notes on highlighted rows take part, a note on another row keeps its step, and the
/// cycle runs over the remaining steps (Up and Down, flags, are not filtered). When Up or Down
/// moves alone onto a step that has the other, the one moved in stays and the other is
/// cleared.
fn alter(base: &[u8], s: &Settings, roll: &Roll) -> Vec<u8> {
    let mut b = base.to_vec();
    let len = length(base);
    // (the fields a row moves, its amount, whether the note rows filter its steps)
    let mut rows: Vec<(&[usize], Amount, bool)> = Vec::new();
    if s.notes & ALL_NOTES != 0 {
        rows.push((&[NOTE, REST], Amount::Note, true));
    }
    const UP: [usize; 1] = [3];
    const DOWN: [usize; 1] = [4];
    const ACCENT: [usize; 1] = [2];
    const SLIDE: [usize; 1] = [1];
    if s.flag(Flag::Up) {
        rows.push((&UP, Amount::Note, false));
    }
    if s.flag(Flag::Down) {
        rows.push((&DOWN, Amount::Note, false));
    }
    if s.flag(Flag::Accent) {
        rows.push((&ACCENT, Amount::Accent, false));
    }
    if s.flag(Flag::Slide) {
        rows.push((&SLIDE, Amount::Slide, false));
    }
    for (fields, a, filtered) in rows {
        // a rest, or a note on a highlighted row
        let may = |st: usize| !filtered || note_or_rest(base, st, s);
        let order = taking_part(roll, len, s.amount(a), may);
        let n = order.len();
        if n < 2 {
            continue;
        }
        for (j, &from) in order.iter().enumerate() {
            let to = order[(j + 1) % n];
            for &f in fields {
                b[at(to) + f] = base[at(from) + f];
            }
        }
    }
    let (up, down) = (s.flag(Flag::Up), s.flag(Flag::Down));
    if up != down {
        for st in 0..len {
            let i = at(st);
            if up && b[i + 3] != 0 {
                b[i + 4] = 0;
            }
            if down && b[i + 4] != 0 {
                b[i + 3] = 0;
            }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern_editor::{PATTERN_BYTES, flag, note, with_flag, with_length, with_note};

    /// A pattern of rests, length 16.
    fn empty() -> Vec<u8> {
        let mut b = vec![0u8; PATTERN_BYTES];
        b[1] = 16;
        for s in 0..STEPS {
            b[at(s) + REST] = 1;
        }
        b
    }

    /// Every step its own note (step mod 13) and some flags, so a moved value is seen.
    fn varied() -> Vec<u8> {
        let mut b = empty();
        for s in 0..STEPS {
            b = with_note(&b, s, s as u8 % 13);
            b = with_flag(&b, s, Flag::Accent, s % 3 == 0);
            b = with_flag(&b, s, Flag::Slide, s % 4 == 1);
            b = with_flag(&b, s, Flag::Up, s % 5 == 2);
        }
        b
    }

    fn random_settings(notes: Notes, flags: [bool; 4], amounts: [u8; 3]) -> Settings {
        Settings {
            mode: Mode::Random,
            notes,
            flags,
            amounts,
        }
    }

    fn notes_of(b: &[u8]) -> Vec<Option<u8>> {
        (0..STEPS).map(|s| note(b, s)).collect()
    }

    #[test]
    fn the_scale_list_is_rooted_on_c_and_a_manual_highlight_shows_its_scale() {
        let names = scale_names();
        assert_eq!(names[0], "None");
        assert_eq!(names[1], "Chromatic (All Notes)");
        assert_eq!(names.len(), 13);
        assert_eq!(scale_notes(0), 0);
        assert_eq!(scale_notes(1), ALL_NOTES);
        let rows = |name: &str| {
            let i = names.iter().position(|n| *n == name).unwrap();
            (0..PITCHES)
                .filter(|&p| scale_notes(i) & (1 << p) != 0)
                .collect::<Vec<u8>>()
        };
        assert_eq!(rows("Major"), [0, 2, 4, 5, 7, 9, 11, 12]);
        assert_eq!(rows("Minor"), [0, 2, 3, 5, 7, 8, 10, 12]);
        assert_eq!(rows("Harmonic minor"), [0, 2, 3, 5, 7, 8, 11, 12]);
        assert_eq!(rows("Dorian"), [0, 2, 3, 5, 7, 9, 10, 12]);
        assert_eq!(rows("Phrygian"), [0, 1, 3, 5, 7, 8, 10, 12]);
        assert_eq!(rows("Major pentatonic"), [0, 2, 4, 7, 9, 12]);
        assert_eq!(rows("Minor pentatonic"), [0, 3, 5, 7, 10, 12]);
        assert_eq!(rows("Blues"), [0, 3, 5, 6, 7, 10, 12]);
        assert_eq!(rows("Whole-tone"), [0, 2, 4, 6, 8, 10, 12]);
        assert_eq!(rows("Diminished"), [0, 2, 3, 5, 6, 8, 9, 11, 12]);
        assert_eq!(rows("Bass"), [0, 7, 10, 12]);
        // every entry maps back to itself; a manual highlight that is none shows nothing
        for (i, name) in names.iter().enumerate() {
            assert_eq!(scale_of(scale_notes(i)), Some(i), "{name}");
        }
        let mut s = Settings::default();
        assert_eq!(scale_of(s.notes), Some(3), "the default is Minor");
        s.set_note(1, true);
        assert_eq!(scale_of(s.notes), None);
        s.set_note(1, false);
        assert_eq!(scale_of(s.notes), Some(3));
    }

    #[test]
    fn a_roll_is_fixed_by_its_seed() {
        assert_eq!(Roll::new(5), Roll::new(5));
        assert_ne!(Roll::new(5).steps, Roll::new(6).steps);
        for n in Roll::new(9).steps {
            for v in [
                n.note, n.pitch, n.updown, n.dir, n.accent, n.slide, n.alter, n.order,
            ] {
                assert!((0.0..1.0).contains(&v));
            }
        }
        assert_ne!(fresh_seed(), fresh_seed());
    }

    #[test]
    fn random_notes_thin_in_a_fixed_order_and_come_from_the_highlighted_rows() {
        let roll = Roll::new(42);
        let minor = scale_notes(3);
        let at = |a: u8| {
            let s = random_settings(minor, [false; 4], [a, 0, 0]);
            notes_of(&overlay(&empty(), &s, &roll))
        };
        // 100%: the natural line, about 3 in 4 over many rolls
        let mut count = 0;
        for seed in 0..200 {
            let s = random_settings(minor, [false; 4], [100, 0, 0]);
            let o = overlay(&empty(), &s, &Roll::new(seed));
            count += notes_of(&o).iter().flatten().count();
            for p in notes_of(&o).into_iter().flatten() {
                assert!(minor & (1 << p) != 0, "{p} is a highlighted row");
            }
        }
        let share = count as f64 / 3200.0;
        assert!((0.70..0.80).contains(&share), "{share}");
        // 0%: all rests
        assert!(at(0).iter().all(Option::is_none));
        // a lower amount only removes notes, and the notes that stay keep their pitch
        let mut prev = at(100);
        for a in (0..100).rev().step_by(7) {
            let now = at(a);
            for (p, n) in prev.iter().zip(&now) {
                assert!(n.is_none() || n == p, "{a}: {p:?} -> {n:?}");
            }
            prev = now;
        }
        // the base's flags stay when their rows are not highlighted
        let base = with_flag(&empty(), 4, Flag::Accent, true);
        let s = random_settings(minor, [false; 4], [100, 0, 0]);
        assert!(flag(&overlay(&base, &s, &roll), 4, Flag::Accent));
        // no note rows: the notes stay as they are
        let s = random_settings(0, [false, false, true, false], [100, 50, 0]);
        assert_eq!(
            notes_of(&overlay(&varied(), &s, &roll)),
            notes_of(&varied())
        );
    }

    #[test]
    fn random_accent_and_slide_follow_their_amounts_exactly_at_the_ends() {
        let roll = Roll::new(7);
        let flags = |a: u8, f: Flag| {
            let s = random_settings(0, [false, false, true, true], [100, a, a]);
            let o = overlay(&varied(), &s, &roll);
            (0..STEPS).map(|st| flag(&o, st, f)).collect::<Vec<bool>>()
        };
        for f in [Flag::Accent, Flag::Slide] {
            assert!(flags(0, f).iter().all(|&x| !x), "0%: none");
            assert!(flags(100, f).iter().all(|&x| x), "100%: every step");
            // raising the amount only adds
            let mut prev = flags(0, f);
            for a in (0..=100).step_by(5) {
                let now = flags(a, f);
                assert!(prev.iter().zip(&now).all(|(p, n)| !p || *n), "{a}");
                prev = now;
            }
        }
        // 50%: about a fair coin over many rolls
        let mut on = 0;
        for seed in 0..200 {
            let s = random_settings(0, [false, false, true, false], [0, 50, 0]);
            let o = overlay(&empty(), &s, &Roll::new(seed));
            on += (0..STEPS).filter(|&st| flag(&o, st, Flag::Accent)).count();
        }
        let share = on as f64 / 3200.0;
        assert!((0.45..0.55).contains(&share), "{share}");
    }

    #[test]
    fn random_up_and_down_split_the_note_steps_and_are_never_both_on() {
        let mut ups = 0;
        let mut downs = 0;
        let mut notes = 0;
        for seed in 0..300 {
            let s = random_settings(ALL_NOTES, [true, true, false, false], [100, 0, 0]);
            let o = overlay(&varied(), &s, &Roll::new(seed));
            for st in 0..STEPS {
                let (u, d) = (flag(&o, st, Flag::Up), flag(&o, st, Flag::Down));
                assert!(!(u && d));
                if note(&o, st).is_none() {
                    assert!(!u && !d, "a rest has neither");
                } else {
                    notes += 1;
                }
                ups += usize::from(u);
                downs += usize::from(d);
            }
        }
        for n in [ups, downs] {
            let share = n as f64 / notes as f64;
            assert!((0.20..0.30).contains(&share), "{share}");
        }
        // Up alone clears a Down where it sets an Up, and leaves the other Downs
        let base = with_flag(
            &with_flag(&empty(), 0, Flag::Down, true),
            1,
            Flag::Down,
            true,
        );
        let roll = Roll::new(3);
        let s = random_settings(ALL_NOTES, [true, false, false, false], [100, 0, 0]);
        let o = overlay(&base, &s, &roll);
        for st in 0..STEPS {
            assert!(!(flag(&o, st, Flag::Up) && flag(&o, st, Flag::Down)));
        }
    }

    #[test]
    fn alter_moves_values_with_equal_amounts_together() {
        let base = varied();
        let roll = Roll::new(11);
        let s = Settings {
            mode: Mode::Alter,
            notes: ALL_NOTES,
            flags: [false, false, true, false],
            amounts: [100, 100, 0],
        };
        let o = overlay(&base, &s, &roll);
        // 100%: every step's note moved elsewhere, and its accent with it
        let before: Vec<(Option<u8>, bool)> = (0..STEPS)
            .map(|st| (note(&base, st), flag(&base, st, Flag::Accent)))
            .collect();
        let after: Vec<(Option<u8>, bool)> = (0..STEPS)
            .map(|st| (note(&o, st), flag(&o, st, Flag::Accent)))
            .collect();
        let moved = (0..STEPS)
            .filter(|&st| note(&o, st) != note(&base, st))
            .count();
        assert!(moved >= 12, "{moved}");
        // each pair moved together: it is one of the base's pairs
        assert!(after.iter().all(|pair| before.contains(pair)));
        let mut a = before.clone();
        let mut b = after.clone();
        a.sort();
        b.sort();
        assert_eq!(a, b, "the same values, in other places");
        // Slide (not highlighted) stays
        for st in 0..STEPS {
            assert_eq!(flag(&o, st, Flag::Slide), flag(&base, st, Flag::Slide));
        }
        // 0%: no change
        let s0 = Settings {
            amounts: [0, 0, 0],
            ..s
        };
        assert_eq!(overlay(&base, &s0, &roll), base);
    }

    #[test]
    fn alter_amounts_add_steps_at_the_edge_and_different_amounts_drift_apart() {
        let base = varied();
        let roll = Roll::new(23);
        let parts = |a: u8| taking_part(&roll, 16, f64::from(a) / 100.0, |_| true);
        // a larger amount keeps the steps of a smaller one, in the same order
        let mut prev = parts(0);
        assert!(prev.is_empty());
        for a in (0..=100).step_by(10) {
            let now = parts(a);
            let kept: Vec<usize> = now.iter().copied().filter(|s| prev.contains(s)).collect();
            assert_eq!(kept, prev, "{a}");
            prev = now;
        }
        assert_eq!(prev.len(), 16);
        // the note at 100% and the accent at 40%: the accents no longer move with the notes
        let s = Settings {
            mode: Mode::Alter,
            notes: ALL_NOTES,
            flags: [false, false, true, false],
            amounts: [100, 40, 0],
        };
        let o = overlay(&base, &s, &roll);
        let moved = (0..STEPS)
            .filter(|&st| flag(&o, st, Flag::Accent) != flag(&base, st, Flag::Accent))
            .count();
        assert!(moved <= parts(40).len());
    }

    #[test]
    fn everything_stays_within_the_length() {
        let base = with_length(&varied(), 6);
        for mode in [Mode::Random, Mode::Alter] {
            for seed in 0..20 {
                let s = Settings {
                    mode,
                    notes: ALL_NOTES,
                    flags: [true; 4],
                    amounts: [100, 100, 100],
                };
                let o = overlay(&base, &s, &Roll::new(seed));
                assert_eq!(&o[..2], &base[..2], "the header stays");
                assert_eq!(
                    &o[at(6)..],
                    &base[at(6)..],
                    "{mode:?}: the steps past 6 stay"
                );
            }
        }
    }

    #[test]
    fn alter_moves_only_rests_and_notes_on_highlighted_rows() {
        // C and C# highlighted; the steps hold notes on all rows, and some rests
        let mut base = varied();
        for st in [4, 9, 14] {
            base[at(st) + REST] = 1;
        }
        let lit = |b: &[u8], st: usize| b[at(st) + REST] != 0 || b[at(st) + NOTE] <= 1;
        for seed in 0..40 {
            let s = Settings {
                mode: Mode::Alter,
                notes: 0b11,
                flags: [false; 4],
                amounts: [100, 0, 0],
            };
            let o = overlay(&base, &s, &Roll::new(seed));
            for st in 0..STEPS {
                if !lit(&base, st) {
                    assert_eq!(
                        &o[at(st)..at(st) + 6],
                        &base[at(st)..at(st) + 6],
                        "{st} stays"
                    );
                } else {
                    // a highlighted note or a rest lands only where one was
                    assert!(lit(&o, st), "{seed} {st}");
                }
            }
            let mut a: Vec<_> = (0..STEPS)
                .filter(|&st| lit(&base, st))
                .map(|st| note(&base, st))
                .collect();
            let mut b: Vec<_> = (0..STEPS)
                .filter(|&st| lit(&base, st))
                .map(|st| note(&o, st))
                .collect();
            a.sort();
            b.sort();
            assert_eq!(a, b, "the same values among the taking-part steps");
        }
    }

    #[test]
    fn alter_never_leaves_up_and_down_on_one_step() {
        let mut base = varied();
        for s in 0..STEPS {
            base = with_flag(&base, s, Flag::Down, s % 5 == 4);
        }
        for flags in [[true, false, false, false], [false, true, false, false]] {
            for seed in 0..30 {
                let s = Settings {
                    mode: Mode::Alter,
                    notes: 0,
                    flags,
                    amounts: [100, 0, 0],
                };
                let o = overlay(&base, &s, &Roll::new(seed));
                for st in 0..STEPS {
                    assert!(!(flag(&o, st, Flag::Up) && flag(&o, st, Flag::Down)));
                }
            }
        }
    }
}
