//! A song and a pattern as readable JSON (task-319, `docs/song_json.md`): the song document of
//! `orb to-json` / `orb from-json` (`schema/song-v1.json`) and the clipboard document of Edit >
//! Copy/Paste Pattern (`schema/pattern-v1.json`). Both share one pattern object, written and read
//! here.
//!
//! The documents keep what a song sounds like and what `orb info` shows, not the file's bytes:
//! the writer takes a song as the engine loads it (orb-cli normalizes it first), and the reader
//! builds a canonical RBS 4.2 song. A document is identified by its `"$schema"` URL. Every
//! refusal names the JSON path of the value and the reason ([`JsonError`]).

use std::collections::BTreeMap;
use std::fmt;
use std::ops::RangeInclusive;

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::{DrumKind, Event, Pattern303, PatternDrum, Song, Step303, TR808_PARAMS, TR909_PARAMS};

/// The `"$schema"` of a song document.
pub const SONG_SCHEMA: &str = "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json";
/// The `"$schema"` of a clipboard document (one pattern).
pub const PATTERN_SCHEMA: &str = "https://pingw33n.github.io/OpenRB-338/schema/pattern-v1.json";
const SCHEMA_BASE: &str = "https://pingw33n.github.io/OpenRB-338/schema/";

/// The pattern devices, by row: the keys of `"devices"` and `"patterns"`.
pub const DEVICES: [&str; 4] = ["303-1", "303-2", "808", "909"];
/// The song tracks in file order: the keys of `"song"`.
pub const TRACKS: [&str; 9] = [
    "mixer", "303-1", "303-2", "808", "909", "delay", "dist", "pcf", "comp",
];
/// The 303's notes: tone 0 is C, 12 is the C an octave above.
pub const NOTES: [&str; 13] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B", "C'",
];
/// The flat names a reader also takes.
const FLATS: [(&str, u8); 5] = [("Db", 1), ("Eb", 3), ("Gb", 6), ("Ab", 8), ("Bb", 10)];
/// The 808 lanes in the pattern's byte order.
pub const LANES_808: [&str; 12] = [
    "ac", "bd", "sd", "lt", "mt", "ht", "rs", "cp", "cb", "cy", "oh", "ch",
];
/// The 909 lanes in the pattern's byte order.
pub const LANES_909: [&str; 12] = [
    "ac", "bd", "sd", "lt", "mt", "ht", "rs", "cp", "ch", "oh", "cc", "rc",
];
/// The 909 drum lane characters for the bytes 0..=5 (5 stands for every byte from 5 up: the
/// step function 0x1002AAC0 plays them alike, the flam retrigger alone).
const LEVELS_909: [char; 6] = ['.', 'x', 'X', 'f', 'F', 'g'];
/// The 909 AC lane characters for the bytes 0..=2; any other byte is a number in a list.
const AC_909: [char; 3] = ['.', 'x', 'X'];
/// The 808 lane characters: the load reads any nonzero step byte as 1 (`sub_432F8D`).
const ON_808: [char; 2] = ['.', 'x'];

const WIDTH: usize = 100;

// ------------------------------------------------------------------------------ errors

/// A refused document: the JSON pointer of the value (`""` for the whole text) and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub path: String,
    pub msg: String,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            write!(f, "{}", self.msg)
        } else {
            write!(f, "{}: {}", self.path, self.msg)
        }
    }
}

impl std::error::Error for JsonError {}

fn bad<T>(path: &str, msg: impl Into<String>) -> Result<T, JsonError> {
    Err(JsonError {
        path: path.into(),
        msg: msg.into(),
    })
}

fn join(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

/// `v` as an error message shows it: at most 40 characters, then an ellipsis.
fn shown(v: &Value) -> String {
    let s = v.to_string();
    match s.char_indices().nth(40) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}

// ------------------------------------------------------------------------ strict reading

/// A JSON value read with every object's keys distinct: a key written twice is an error, not
/// the last one winning.
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Strict, E> {
        Ok(Strict(Value::Bool(v)))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Strict, E> {
        Ok(Strict(Value::from(v)))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Strict, E> {
        Ok(Strict(Value::from(v)))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Strict, E> {
        Ok(Strict(
            serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number),
        ))
    }
    fn visit_str<E>(self, v: &str) -> Result<Strict, E> {
        Ok(Strict(Value::String(v.into())))
    }
    fn visit_string<E>(self, v: String) -> Result<Strict, E> {
        Ok(Strict(Value::String(v)))
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_none<E>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
        let mut v = Vec::new();
        while let Some(Strict(x)) = a.next_element()? {
            v.push(x);
        }
        Ok(Strict(Value::Array(v)))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
        let mut m = Map::new();
        while let Some(k) = a.next_key::<String>()? {
            if m.contains_key(&k) {
                let mut s: String = k.chars().take(40).collect();
                if k.chars().count() > 40 {
                    s.push_str("...");
                }
                return Err(de::Error::custom(format!(
                    "the key \"{s}\" is written twice"
                )));
            }
            let Strict(v) = a.next_value()?;
            m.insert(k, v);
        }
        Ok(Strict(Value::Object(m)))
    }
}

/// Parses `text` (a leading byte order mark is skipped), refusing a key written twice.
pub fn parse_strict(text: &str) -> Result<Value, JsonError> {
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str::<Strict>(text)
        .map(|s| s.0)
        .or_else(|e| bad("", format!("not valid JSON: {e}")))
}

/// The object `v`, whose keys are all among `keys`.
fn object<'a>(
    v: &'a Value,
    path: &str,
    keys: &[&str],
) -> Result<&'a Map<String, Value>, JsonError> {
    let Some(m) = v.as_object() else {
        return bad(path, format!("must be an object, not {}", shown(v)));
    };
    if let Some(k) = m.keys().find(|k| !keys.contains(&k.as_str())) {
        let mut s: String = k.chars().take(40).collect();
        if k.chars().count() > 40 {
            s.push_str("...");
        }
        return bad(
            path,
            format!("unknown key \"{s}\" (the keys are {})", quoted(keys)),
        );
    }
    Ok(m)
}

fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Reads a byte: a whole number 0..=255.
fn byte(v: &Value, path: &str) -> Result<u8, JsonError> {
    match v.as_u64().and_then(|n| u8::try_from(n).ok()) {
        Some(b) => Ok(b),
        None => bad(
            path,
            format!("must be a whole number 0 to 255, not {}", shown(v)),
        ),
    }
}

fn string(v: &Value, path: &str, max: usize) -> Result<String, JsonError> {
    let Some(s) = v.as_str() else {
        return bad(path, format!("must be a string, not {}", shown(v)));
    };
    if let Some(c) = s.chars().find(|&c| c as u32 > 0xFF || c == '\0') {
        return bad(
            path,
            format!(
                "the character U+{:04X} cannot be stored (a song's text is Latin-1, without \
                 U+0000)",
                c as u32
            ),
        );
    }
    let n = s.chars().count();
    if n > max {
        return bad(path, format!("is {n} characters long; at most {max} fit"));
    }
    Ok(s.to_string())
}

// -------------------------------------------------------------------- the value kinds

/// How a parameter byte is written: its name where it has one, else its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `false` 0, `true` 1.
    Bool,
    /// "A1".."D8" for 0..=31.
    Pattern,
    /// A number; in a track 0..=127.
    Knob,
    /// The delay's steps: a number; in a track 1..=32.
    Steps,
    /// One of the names, by index.
    Names(&'static [&'static str]),
}

const WAVEFORMS: [&str; 2] = ["saw", "square"];
const DELAY_MODES: [&str; 2] = ["triplets", "sixteenths"];
const PCF_MODES: [&str; 2] = ["bandpass", "lowpass"];
const COMP_IDS: [&str; 6] = ["off", "master", "303-1", "303-2", "808", "909"];
const PCF_IDS: [&str; 5] = ["off", "303-1", "303-2", "808", "909"];
const MODES: [&str; 2] = ["pattern", "song"];

impl Kind {
    /// The values a song track accepts (the exe's ranges, `docs/song_load.md` section 5).
    fn track_range(self) -> (u8, u8) {
        match self {
            Kind::Bool => (0, 1),
            Kind::Pattern => (0, 31),
            Kind::Knob => (0, 127),
            Kind::Steps => (1, 32),
            Kind::Names(n) => (0, n.len() as u8 - 1),
        }
    }

    fn write(self, b: u8) -> String {
        match self {
            Kind::Bool if b <= 1 => (b == 1).to_string(),
            Kind::Pattern if b < 32 => format!("\"{}\"", bank_name(b)),
            Kind::Names(n) if (b as usize) < n.len() => format!("\"{}\"", n[b as usize]),
            _ => b.to_string(),
        }
    }

    fn read(self, v: &Value, path: &str) -> Result<u8, JsonError> {
        match (self, v) {
            (Kind::Bool, Value::Bool(b)) => Ok(*b as u8),
            (Kind::Pattern, Value::String(s)) => match bank_index(s) {
                Some(i) => Ok(i),
                None => bad(path, format!("\"{s}\" is no pattern: A1 to D8")),
            },
            (Kind::Names(n), Value::String(s)) => match n.iter().position(|x| x == s) {
                Some(i) => Ok(i as u8),
                None => bad(path, format!("\"{s}\" is none of {}", quoted(n))),
            },
            (Kind::Knob | Kind::Steps, _) | (_, Value::Number(_)) => byte(v, path),
            (Kind::Bool, _) => bad(path, format!("must be true or false, not {}", shown(v))),
            (Kind::Pattern, _) => bad(
                path,
                format!("must be a pattern A1 to D8, not {}", shown(v)),
            ),
            (Kind::Names(n), _) => bad(
                path,
                format!("must be one of {}, not {}", quoted(n), shown(v)),
            ),
        }
    }
}

/// "A1".."D8" for 0..=31.
pub fn bank_name(i: u8) -> String {
    format!("{}{}", (b'A' + i / 8) as char, i % 8 + 1)
}

/// The index of "A1".."D8".
pub fn bank_index(s: &str) -> Option<u8> {
    let b = s.as_bytes();
    match b {
        [l @ b'A'..=b'D', n @ b'1'..=b'8'] => Some((l - b'A') * 8 + (n - b'1')),
        _ => None,
    }
}

/// The parameters of a device chunk, by byte: name and kind; `None` for a byte the document
/// does not carry.
fn params_of(dev: usize) -> Vec<(&'static str, Kind)> {
    match dev {
        0 | 1 => vec![
            ("enabled", Kind::Bool),
            ("pattern", Kind::Pattern),
            ("tune", Kind::Knob),
            ("cutoff", Kind::Knob),
            ("resonance", Kind::Knob),
            ("env_mod", Kind::Knob),
            ("decay", Kind::Knob),
            ("accent", Kind::Knob),
            ("waveform", Kind::Names(&WAVEFORMS)),
        ],
        2 => drum_params(&TR808_PARAMS),
        _ => drum_params(&TR909_PARAMS),
    }
}

fn drum_params(names: &'static [&'static str]) -> Vec<(&'static str, Kind)> {
    names
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let k = match i {
                0 => Kind::Bool,
                1 => Kind::Pattern,
                _ => Kind::Knob,
            };
            (n, k)
        })
        .collect()
}

/// The effects: key, then parameters by byte.
const EFFECTS: [(&str, &[(&str, Kind)]); 4] = [
    (
        "delay",
        &[
            ("enabled", Kind::Bool),
            ("steps", Kind::Steps),
            ("mode", Kind::Names(&DELAY_MODES)),
            ("feedback", Kind::Knob),
            ("pan", Kind::Knob),
        ],
    ),
    (
        "pcf",
        &[
            ("enabled", Kind::Bool),
            ("frequency", Kind::Knob),
            ("resonance", Kind::Knob),
            ("amount", Kind::Knob),
            ("wave", Kind::Knob),
            ("decay", Kind::Knob),
            ("mode", Kind::Names(&PCF_MODES)),
        ],
    ),
    (
        "dist",
        &[
            ("enabled", Kind::Bool),
            ("amount", Kind::Knob),
            ("shape", Kind::Knob),
        ],
    ),
    (
        "comp",
        &[
            ("enabled", Kind::Bool),
            ("amount", Kind::Knob),
            ("threshold", Kind::Knob),
        ],
    ),
];

const CHANNEL_KEYS: [(&str, Kind); 5] = [
    ("enabled", Kind::Bool),
    ("level", Kind::Knob),
    ("pan", Kind::Knob),
    ("delay_send", Kind::Knob),
    ("dist", Kind::Bool),
];

/// The controllers of song track `t` (an index into [`TRACKS`]): (controller id, name, kind).
fn controls(t: usize) -> Vec<(u8, String, Kind)> {
    let plain = |p: &[(&'static str, Kind)]| {
        p.iter()
            .enumerate()
            .map(|(i, &(n, k))| (i as u8, n.to_string(), k))
            .collect()
    };
    match t {
        0 => {
            let mut v = vec![
                (1, "comp".to_string(), Kind::Names(&COMP_IDS)),
                (2, "pcf".to_string(), Kind::Names(&PCF_IDS)),
            ];
            for (c, dev) in DEVICES.iter().enumerate() {
                for (k, &(n, kind)) in CHANNEL_KEYS[1..].iter().enumerate() {
                    v.push(((6 + 6 * c + k) as u8, format!("{dev}.{n}"), kind));
                }
            }
            v
        }
        1..=4 => plain(&params_of(t - 1)),
        5 => plain(EFFECTS[0].1),
        6 => plain(EFFECTS[2].1),
        7 => plain(EFFECTS[1].1),
        _ => plain(EFFECTS[3].1),
    }
}

/// The values the exe accepts for controller `ctrl` of track `t` (`docs/song_load.md` section
/// 5), `None` for a controller it drops.
pub fn track_range(t: usize, ctrl: u8) -> Option<(u8, u8)> {
    controls(t)
        .into_iter()
        .find(|c| c.0 == ctrl)
        .map(|c| c.2.track_range())
}

// --------------------------------------------------------------------------- positions

/// The highest track position the engine plays (bar 1000's last 32nd): an event at or after
/// tick 768000 is dropped at load (`sub_42FD60`).
const MAX_TRACK_POS: u32 = 32000;

/// A position in 32nd notes as "bar.step", with "+" for the step's second 32nd.
pub fn position_name(pos: u32) -> String {
    let plus = if pos % 2 == 1 { "+" } else { "" };
    format!("{}.{}{plus}", pos / 32 + 1, pos % 32 / 2 + 1)
}

/// The position of "bar.step" / "bar.step+" in 32nd notes.
pub fn position_of(s: &str) -> Option<u32> {
    let (body, plus) = match s.strip_suffix('+') {
        Some(b) => (b, 1),
        None => (s, 0),
    };
    let (bar, step) = body.split_once('.')?;
    let num = |t: &str| -> Option<u32> {
        if t.is_empty() || t.starts_with('0') || !t.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        t.parse().ok()
    };
    let (bar, step) = (num(bar)?, num(step)?);
    if !(1..=16).contains(&step) {
        return None;
    }
    (bar - 1)
        .checked_mul(32)?
        .checked_add((step - 1) * 2 + plus)
}

/// A tick (24 a 32nd) as a position name, when it is on a 32nd.
fn tick_name(tick: u32) -> Option<String> {
    tick.is_multiple_of(24).then(|| position_name(tick / 24))
}

// ------------------------------------------------------------------------- 303 steps

/// The token of a 303 step: `["."] NOTE [^][v][!][~]`, "." alone for the empty pause. A tone of
/// 13..=24 without "up" is written as tone - 12 with "up" (the same pitch: the note-on adds
/// `note + 12*up - 12*down`, 0x10023E61); any other tone above 12 has no token. The flag bits
/// 5..7 are not written (the load drops them, `sub_434309`).
pub fn step_token(s: &Step303) -> Result<String, String> {
    let (mut note, mut up) = (s.note, s.up != 0);
    if note > 12 {
        if note <= 24 && !up {
            note -= 12;
            up = true;
        } else {
            return Err(format!(
                "the tone {note} (with transpose {}) has no note name",
                if up { "up" } else { "off" }
            ));
        }
    }
    let rest = s.rest != 0;
    let flags = up || s.down != 0 || s.accent != 0 || s.slide != 0;
    if rest && note == 0 && !flags {
        return Ok(".".into());
    }
    let mut t = String::new();
    if rest {
        t.push('.');
    }
    t.push_str(NOTES[note as usize]);
    for (on, c) in [
        (up, '^'),
        (s.down != 0, 'v'),
        (s.accent != 0, '!'),
        (s.slide != 0, '~'),
    ] {
        if on {
            t.push(c);
        }
    }
    Ok(t)
}

/// The step of a token.
pub fn parse_step(t: &str) -> Result<Step303, String> {
    let (rest, body) = match t.strip_prefix('.') {
        Some(b) => (1, b),
        None => (0, t),
    };
    let mut s = Step303 {
        note: 0,
        slide: 0,
        accent: 0,
        up: 0,
        down: 0,
        rest,
        flags_hi: 0,
    };
    if body.is_empty() {
        if rest == 1 {
            return Ok(s);
        }
        return Err("an empty step: write \".\" for a pause".into());
    }
    let n = body.find(['^', 'v', '!', '~']).unwrap_or(body.len());
    let (name, mods) = body.split_at(n);
    s.note = match NOTES.iter().position(|&x| x == name) {
        Some(i) => i as u8,
        None => match FLATS.iter().find(|f| f.0 == name) {
            Some(f) => f.1,
            None => {
                return Err(format!(
                    "\"{name}\" is not a note (C C# D D# E F F# G G# A A# B C', or Db Eb Gb Ab \
                     Bb)"
                ));
            }
        },
    };
    for c in mods.chars() {
        let f = match c {
            '^' => &mut s.up,
            'v' => &mut s.down,
            '!' => &mut s.accent,
            '~' => &mut s.slide,
            _ => {
                return Err(format!(
                    "'{c}' is not a mark (^ up, v down, ! accent, ~ slide)"
                ));
            }
        };
        if *f == 1 {
            return Err(format!("\"{c}\" is written twice"));
        }
        *f = 1;
    }
    Ok(s)
}

fn step_err(t: &str, why: String) -> String {
    let mut s: String = t.chars().take(20).collect();
    if t.chars().count() > 20 {
        s.push_str("...");
    }
    format!("\"{s}\": {why}")
}

// -------------------------------------------------------------------------- patterns

/// A pattern of one of the four rows.
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    Tb303(Pattern303),
    Drum(DrumKind, PatternDrum),
}

/// An empty 303 pattern: 16 steps, every step a pause on C without flags.
pub fn empty_303() -> Pattern303 {
    Pattern303 {
        shuffle: 0,
        length: 16,
        steps: [Step303 {
            note: 0,
            slide: 0,
            accent: 0,
            up: 0,
            down: 0,
            rest: 1,
            flags_hi: 0,
        }; 16],
    }
}

/// An empty drum pattern: 16 steps, every byte 0.
pub fn empty_drum() -> PatternDrum {
    PatternDrum {
        shuffle: 0,
        length: 16,
        steps: [[0; 12]; 16],
    }
}

/// The lines of a pattern object's fields, each without the indent, the last without a comma.
fn pattern_lines(p: &Pattern) -> Result<Vec<String>, String> {
    let (shuffle, length) = match p {
        Pattern::Tb303(p) => (p.shuffle, p.length),
        Pattern::Drum(_, p) => (p.shuffle, p.length),
    };
    let mut out = vec![
        format!("\"length\": {length},"),
        // the step functions test the flag against zero (0x100253D0)
        format!("\"shuffle\": {},", shuffle != 0),
    ];
    match p {
        Pattern::Tb303(p) => {
            let mut t = Vec::new();
            for (i, s) in p.steps.iter().enumerate() {
                t.push(format!(
                    "\"{}\"",
                    step_token(s).map_err(|e| format!("step {}: {e}", i + 1))?
                ));
            }
            out.push(format!("\"steps\": [{},", t[..8].join(", ")));
            out.push(format!("          {}]", t[8..].join(", ")));
        }
        Pattern::Drum(kind, p) => {
            out.push("\"lanes\": {".into());
            let names = match kind {
                DrumKind::Tr808 => &LANES_808,
                DrumKind::Tr909 => &LANES_909,
            };
            for (i, name) in names.iter().enumerate() {
                let bytes: Vec<u8> = p.steps.iter().map(|s| s[i]).collect();
                let comma = if i < 11 { "," } else { "" };
                out.push(format!(
                    "  \"{name}\": {}{comma}",
                    lane_text(*kind, i, &bytes)
                ));
            }
            out.push("}".into());
        }
    }
    Ok(out)
}

/// A lane's JSON: a string of 16 characters grouped by 4, or (a 909 AC lane holding a byte
/// other than 0, 1, 2) a list of characters and numbers.
fn lane_text(kind: DrumKind, lane: usize, bytes: &[u8]) -> String {
    let ch = |b: u8| -> Option<char> {
        match (kind, lane) {
            (DrumKind::Tr808, _) => Some(ON_808[(b != 0) as usize]),
            (DrumKind::Tr909, 0) => AC_909.get(b as usize).copied(),
            (DrumKind::Tr909, _) => Some(LEVELS_909[b.min(5) as usize]),
        }
    };
    if bytes.iter().all(|&b| ch(b).is_some()) {
        let mut s = String::from("\"");
        for (i, &b) in bytes.iter().enumerate() {
            if i > 0 && i % 4 == 0 {
                s.push(' ');
            }
            s.push(ch(b).unwrap());
        }
        s.push('"');
        s
    } else {
        let items: Vec<String> = bytes
            .iter()
            .map(|&b| ch(b).map_or(b.to_string(), |c| format!("\"{c}\"")))
            .collect();
        format!("[{}]", items.join(", "))
    }
}

/// The text of `p` as a pattern object at `indent`: `{}` for an empty pattern when
/// `empty_short`.
fn pattern_object(p: &Pattern, indent: usize, empty_short: bool) -> Result<String, String> {
    let empty = match p {
        Pattern::Tb303(x) => *x == empty_303(),
        Pattern::Drum(_, x) => *x == empty_drum(),
    };
    if empty && empty_short {
        return Ok("{}".into());
    }
    let pad = " ".repeat(indent + 2);
    let mut s = String::from("{\n");
    for l in pattern_lines(p)? {
        s.push_str(&pad);
        s.push_str(&l);
        s.push('\n');
    }
    s.push_str(&" ".repeat(indent));
    s.push('}');
    Ok(s)
}

/// The clipboard text of a pattern of `device` ("303", "808" or "909"); an error for what a
/// paste would refuse (a length outside 1 to 16) and for a 303 tone without a note name.
pub fn clipboard_text(device: &str, p: &Pattern) -> Result<String, String> {
    let length = match p {
        Pattern::Tb303(p) => p.length,
        Pattern::Drum(_, p) => p.length,
    };
    if !CLIPBOARD_LENGTHS.contains(&length) {
        return Err(format!("length {length}; the clipboard holds 1 to 16"));
    }
    let mut s = format!("{{\n  \"$schema\": \"{PATTERN_SCHEMA}\",\n  \"device\": \"{device}\",\n");
    for l in pattern_lines(p)? {
        s.push_str("  ");
        s.push_str(&l);
        s.push('\n');
    }
    s.push_str("}\n");
    Ok(s)
}

/// The lengths a clipboard pattern takes, the panel's.
pub const CLIPBOARD_LENGTHS: RangeInclusive<u8> = 1..=16;

/// The lengths a song's pattern takes: any byte, as a file may hold it (a third-party song has
/// 32). The engine plays a step past the 16th from the bytes after the pattern and faults on a
/// pattern of length 0, as the original does (docs/song_load.md 4.6, OB-27, task-337).
pub const SONG_LENGTHS: RangeInclusive<u8> = 0..=255;

/// Reads a 303 pattern object whose length is in `lengths` ([`CLIPBOARD_LENGTHS`] or
/// [`SONG_LENGTHS`]).
pub fn read_303(
    v: &Value,
    path: &str,
    lengths: RangeInclusive<u8>,
) -> Result<Pattern303, JsonError> {
    let m = object(v, path, &["length", "shuffle", "steps"])?;
    let mut p = empty_303();
    read_head(m, path, lengths, &mut p.length, &mut p.shuffle)?;
    if let Some(s) = m.get("steps") {
        let at = join(path, "steps");
        let Some(a) = s.as_array() else {
            return bad(&at, "must be a list of 16 steps");
        };
        if a.len() != 16 {
            return bad(&at, format!("must hold 16 steps, not {}", a.len()));
        }
        for (i, t) in a.iter().enumerate() {
            let at = join(&at, &i.to_string());
            let Some(t) = t.as_str() else {
                return bad(
                    &at,
                    format!("a step is a string such as \"C#!\", not {}", shown(t)),
                );
            };
            p.steps[i] = parse_step(t).or_else(|e| bad(&at, step_err(t, e)))?;
        }
    }
    Ok(p)
}

fn read_head(
    m: &Map<String, Value>,
    path: &str,
    lengths: RangeInclusive<u8>,
    length: &mut u8,
    shuffle: &mut u8,
) -> Result<(), JsonError> {
    if let Some(l) = m.get("length") {
        let at = join(path, "length");
        let n = byte(l, &at)?;
        if !lengths.contains(&n) {
            let (min, max) = (lengths.start(), lengths.end());
            return bad(&at, format!("must be {min} to {max}, not {n}"));
        }
        *length = n;
    }
    if let Some(s) = m.get("shuffle") {
        let Some(b) = s.as_bool() else {
            return bad(
                &join(path, "shuffle"),
                format!("must be true or false, not {}", shown(s)),
            );
        };
        *shuffle = b as u8;
    }
    Ok(())
}

/// Reads a drum pattern object of `kind` whose length is in `lengths`.
pub fn read_drum(
    v: &Value,
    kind: DrumKind,
    path: &str,
    lengths: RangeInclusive<u8>,
) -> Result<PatternDrum, JsonError> {
    let m = object(v, path, &["length", "shuffle", "lanes"])?;
    let mut p = empty_drum();
    read_head(m, path, lengths, &mut p.length, &mut p.shuffle)?;
    let names: &[&str] = match kind {
        DrumKind::Tr808 => &LANES_808,
        DrumKind::Tr909 => &LANES_909,
    };
    if let Some(l) = m.get("lanes") {
        let at = join(path, "lanes");
        let lanes = object(l, &at, names)?;
        for (i, name) in names.iter().enumerate() {
            if let Some(lane) = lanes.get(*name) {
                let bytes = read_lane(lane, kind, i, &join(&at, name))?;
                for (s, b) in bytes.into_iter().enumerate() {
                    p.steps[s][i] = b;
                }
            }
        }
    }
    Ok(p)
}

fn read_lane(v: &Value, kind: DrumKind, lane: usize, path: &str) -> Result<Vec<u8>, JsonError> {
    let alphabet: &[char] = match (kind, lane) {
        (DrumKind::Tr808, _) => &ON_808,
        (DrumKind::Tr909, 0) => &AC_909,
        (DrumKind::Tr909, _) => &LEVELS_909,
    };
    let letters: String = alphabet
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(" ");
    let of = |c: char| alphabet.iter().position(|&a| a == c).map(|i| i as u8);
    match v {
        Value::String(s) => {
            let mut out = Vec::new();
            for c in s.chars().filter(|&c| c != ' ') {
                match of(c) {
                    Some(b) => out.push(b),
                    None => {
                        return bad(
                            path,
                            format!("'{c}' is not a step of this lane (the steps are {letters})"),
                        );
                    }
                }
            }
            if out.len() != 16 {
                return bad(path, format!("must hold 16 steps, not {}", out.len()));
            }
            Ok(out)
        }
        Value::Array(a) if kind == DrumKind::Tr909 && lane == 0 => {
            if a.len() != 16 {
                return bad(path, format!("must hold 16 steps, not {}", a.len()));
            }
            let mut out = Vec::new();
            for (i, x) in a.iter().enumerate() {
                let at = join(path, &i.to_string());
                let b = match x {
                    Value::String(s) if s.chars().count() == 1 => {
                        match of(s.chars().next().unwrap()) {
                            Some(b) => b,
                            None => {
                                return bad(&at, format!("must be one of {letters} or a number"));
                            }
                        }
                    }
                    Value::Number(_) => byte(x, &at)?,
                    _ => return bad(&at, format!("must be one of {letters} or a number")),
                };
                out.push(b);
            }
            Ok(out)
        }
        _ => bad(
            path,
            format!(
                "must be a string of 16 steps such as \"x... x... x... x...\", not {}",
                shown(v)
            ),
        ),
    }
}

/// Why a clipboard text is no pattern to paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not a pattern document and no pattern object: the clipboard holds something else.
    NotPattern,
    /// A pattern, but a value is wrong; the text says which.
    Invalid(String),
}

/// A pattern read from the clipboard: its device ("303", "808" or "909") and the pattern.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPattern {
    pub device: &'static str,
    pub pattern: Pattern,
}

/// Reads clipboard text: a pattern document (its `"$schema"` is [`PATTERN_SCHEMA`]), or a bare
/// pattern object taken from a song document (it has `"steps"` or `"lanes"`), which is read for
/// `target` ("303", "808" or "909", the row pasted into; a 303 object is always a 303's).
pub fn read_clipboard(text: &str, target: &'static str) -> Result<ClipPattern, Refused> {
    let Ok(loose) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
        return Err(Refused::NotPattern);
    };
    let Some(m) = loose.as_object() else {
        return Err(Refused::NotPattern);
    };
    let inv = |e: JsonError| Refused::Invalid(e.to_string());
    match m.get("$schema") {
        Some(Value::String(s)) if s == PATTERN_SCHEMA => {
            let v = parse_strict(text).map_err(inv)?;
            let device = match v.get("device").and_then(Value::as_str) {
                Some("303") => "303",
                Some("808") => "808",
                Some("909") => "909",
                _ => {
                    return Err(Refused::Invalid(
                        "/device: must be \"303\", \"808\" or \"909\"".into(),
                    ));
                }
            };
            let keys = ["$schema", "device", "length", "shuffle", "steps", "lanes"];
            let m = object(&v, "", &keys).map_err(inv)?;
            let mut body = m.clone();
            body.remove("$schema");
            body.remove("device");
            let pattern = read_device(&Value::Object(body), device).map_err(inv)?;
            Ok(ClipPattern { device, pattern })
        }
        Some(Value::String(s)) if s.starts_with(&format!("{SCHEMA_BASE}pattern-v")) => {
            Err(Refused::Invalid(format!(
                "{} is not supported (this program reads pattern-v1)",
                s.trim_start_matches(SCHEMA_BASE).trim_end_matches(".json")
            )))
        }
        Some(_) => Err(Refused::NotPattern),
        None if (m.contains_key("steps") || m.contains_key("lanes"))
            && m.keys()
                .all(|k| ["length", "shuffle", "steps", "lanes"].contains(&k.as_str())) =>
        {
            let v = parse_strict(text).map_err(inv)?;
            let device = if m.contains_key("steps") {
                "303"
            } else if target != "303" {
                target
            } else if read_drum(&v, DrumKind::Tr808, "", CLIPBOARD_LENGTHS).is_ok() {
                "808"
            } else {
                "909"
            };
            let pattern = read_device(&v, device).map_err(inv)?;
            Ok(ClipPattern { device, pattern })
        }
        None => Err(Refused::NotPattern),
    }
}

fn read_device(v: &Value, device: &str) -> Result<Pattern, JsonError> {
    Ok(match device {
        "303" => Pattern::Tb303(read_303(v, "", CLIPBOARD_LENGTHS)?),
        "808" => Pattern::Drum(
            DrumKind::Tr808,
            read_drum(v, DrumKind::Tr808, "", CLIPBOARD_LENGTHS)?,
        ),
        _ => Pattern::Drum(
            DrumKind::Tr909,
            read_drum(v, DrumKind::Tr909, "", CLIPBOARD_LENGTHS)?,
        ),
    })
}

// --------------------------------------------------------------------- the song writer

/// The text of `"tempo"`: BPM with at most 3 decimals.
fn tempo_text(t: u32) -> String {
    let (w, f) = (t / 1000, t % 1000);
    if f == 0 {
        w.to_string()
    } else {
        format!("{w}.{f:03}").trim_end_matches('0').to_string()
    }
}

fn str_json(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// The text a song file holds as JSON: each line break (CR, CR LF or LF) is "\n".
fn text_out(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// A JSON line break as the file's: CR (`docs/song_load.md` 13).
fn text_in(s: &str) -> String {
    s.replace("\r\n", "\r").replace('\n', "\r")
}

/// `{"a": 1, "b": 2}` filled to [`WIDTH`] columns, continuation lines aligned after the brace.
fn wrapped(pairs: &[String], col: usize) -> String {
    let mut s = String::from("{");
    let mut line = col + 1;
    for (i, p) in pairs.iter().enumerate() {
        let piece = if i + 1 < pairs.len() {
            format!("{p},")
        } else {
            format!("{p}}}")
        };
        if i > 0 {
            if line + 1 + piece.len() > WIDTH {
                s.push('\n');
                s.push_str(&" ".repeat(col + 1));
                line = col + 1;
            } else {
                s.push(' ');
                line += 1;
            }
        }
        s.push_str(&piece);
        line += piece.len();
    }
    if pairs.is_empty() {
        s.push('}');
    }
    s
}

fn kv(k: &str, v: String) -> String {
    format!("\"{k}\": {v}")
}

/// The song document of `song`, a song as the engine holds it after its load (orb-cli builds
/// it). Refused only for what the document cannot hold: a 303 tone without a note name, a loop
/// point finer than a 32nd, or a track event the engine would not accept.
pub fn song_to_json(song: &Song) -> Result<String, JsonError> {
    let mut o = String::from("{\n");
    o.push_str(&format!("  \"$schema\": \"{SONG_SCHEMA}\",\n"));
    let u = &song.usri;
    o.push_str("  \"info\": {\n");
    o.push_str(&format!("    \"title\": {},\n", str_json(&u.window_title)));
    o.push_str(&format!(
        "    \"text\": {},\n",
        str_json(&text_out(&u.text))
    ));
    o.push_str(&format!("    \"web_page\": {},\n", str_json(&u.web_page)));
    o.push_str(&format!(
        "    \"show_on_open\": {},\n",
        Kind::Bool.write(u.show_on_open)
    ));
    o.push_str(&format!(
        "    \"copyright\": {}\n",
        str_json(&song.head.copyright)
    ));
    o.push_str("  },\n");
    let g = &song.glob;
    o.push_str(&format!(
        "  \"mod\": {{\"name\": {}, \"ftp\": {}, \"www\": {}}},\n",
        str_json(&g.mod_name),
        str_json(&g.mod_ftp),
        str_json(&g.mod_www)
    ));
    let loop_pos = |t: u32, key: &str| {
        tick_name(t).ok_or_else(|| JsonError {
            path: format!("/global/loop/{key}"),
            msg: format!("the loop point at tick {t} is not on a 32nd note"),
        })
    };
    o.push_str("  \"global\": {\n");
    o.push_str(&format!(
        "    \"mode\": {},\n",
        Kind::Names(&MODES).write(g.song_mode)
    ));
    o.push_str(&format!("    \"tempo\": {},\n", tempo_text(g.tempo)));
    o.push_str(&format!("    \"shuffle\": {},\n", g.shuffle));
    o.push_str(&format!(
        "    \"vintage\": {},\n",
        Kind::Bool.write(g.vintage)
    ));
    o.push_str(&format!(
        "    \"loop\": {{\"on\": {}, \"start\": \"{}\", \"end\": \"{}\"}}\n",
        Kind::Bool.write(g.loop_on),
        loop_pos(g.loop_start, "start")?,
        loop_pos(g.loop_end, "end")?
    ));
    o.push_str("  },\n");
    let mx = &song.mixer;
    o.push_str("  \"mixer\": {\n");
    o.push_str(&format!("    \"master\": {},\n", mx.master));
    o.push_str(&format!(
        "    \"comp\": {},\n",
        Kind::Names(&COMP_IDS).write(mx.comp_id)
    ));
    o.push_str(&format!(
        "    \"pcf\": {},\n",
        Kind::Names(&PCF_IDS).write(mx.pcf_id)
    ));
    o.push_str("    \"channels\": {\n");
    for (c, ch) in mx.channels.iter().enumerate() {
        let vals = [ch.enabled, ch.level, ch.pan, ch.delay_send, ch.dist];
        let pairs: Vec<String> = CHANNEL_KEYS
            .iter()
            .zip(vals)
            .map(|(&(k, kind), b)| kv(k, kind.write(b)))
            .collect();
        let head = format!("      \"{}\": ", DEVICES[c]);
        let comma = if c < 3 { "," } else { "" };
        o.push_str(&format!("{head}{}{comma}\n", wrapped(&pairs, head.len())));
    }
    o.push_str("    }\n  },\n");
    o.push_str("  \"effects\": {\n");
    let effect_values = [
        &song.delay.values,
        &song.pcf.values,
        &song.dist.values,
        &song.comp.values,
    ];
    for (i, (name, params)) in EFFECTS.iter().enumerate() {
        let pairs: Vec<String> = params
            .iter()
            .zip(effect_values[i].iter())
            .map(|(&(k, kind), &b)| kv(k, kind.write(b)))
            .collect();
        let head = format!("    \"{name}\": ");
        let comma = if i < 3 { "," } else { "" };
        o.push_str(&format!("{head}{}{comma}\n", wrapped(&pairs, head.len())));
    }
    o.push_str("  },\n");
    o.push_str("  \"devices\": {\n");
    for (d, name) in DEVICES.iter().enumerate() {
        let values: &[u8] = match d {
            0 | 1 => &song.tb303[d].params,
            2 => &song.tr808.params,
            _ => &song.tr909.params,
        };
        let pairs: Vec<String> = params_of(d)
            .iter()
            .zip(values)
            .map(|(&(k, kind), &b)| kv(k, kind.write(b)))
            .collect();
        let head = format!("    \"{name}\": ");
        let comma = if d < 3 { "," } else { "" };
        o.push_str(&format!("{head}{}{comma}\n", wrapped(&pairs, head.len())));
    }
    o.push_str("  },\n");
    o.push_str("  \"patterns\": {\n");
    for (d, name) in DEVICES.iter().enumerate() {
        o.push_str(&format!("    \"{name}\": {{\n"));
        for i in 0..32 {
            let p = match d {
                0 | 1 => Pattern::Tb303(song.tb303[d].patterns[i].clone()),
                2 => Pattern::Drum(DrumKind::Tr808, song.tr808.patterns[i].clone()),
                _ => Pattern::Drum(DrumKind::Tr909, song.tr909.patterns[i].clone()),
            };
            let bank = bank_name(i as u8);
            let text = pattern_object(&p, 6, true).map_err(|msg| JsonError {
                path: format!("/patterns/{name}/{bank}"),
                msg,
            })?;
            let comma = if i < 31 { "," } else { "" };
            o.push_str(&format!("      \"{bank}\": {text}{comma}\n"));
        }
        let comma = if d < 3 { "," } else { "" };
        o.push_str(&format!("    }}{comma}\n"));
    }
    o.push_str("  },\n");
    o.push_str("  \"song\": {\n");
    for (t, name) in TRACKS.iter().enumerate() {
        let comma = if t < 8 { "," } else { "" };
        let ctl = controls(t);
        let mut by_pos: BTreeMap<u32, BTreeMap<u8, u8>> = BTreeMap::new();
        for e in &song.tracks[t].events {
            by_pos.entry(e.pos).or_default().insert(e.ctrl, e.value);
        }
        if by_pos.is_empty() {
            o.push_str(&format!("    \"{name}\": {{}}{comma}\n"));
            continue;
        }
        o.push_str(&format!("    \"{name}\": {{\n"));
        let n = by_pos.len();
        for (i, (pos, evs)) in by_pos.into_iter().enumerate() {
            let at = format!("/song/{name}/{}", position_name(pos));
            if pos >= MAX_TRACK_POS {
                return bad(&at, "an event after bar 1000, which the engine drops");
            }
            let mut pairs = Vec::new();
            for (c, v) in evs {
                let Some((_, cname, kind)) = ctl.iter().find(|x| x.0 == c) else {
                    return bad(&at, format!("controller {c}, which the engine drops"));
                };
                let (lo, hi) = kind.track_range();
                if !(lo..=hi).contains(&v) {
                    return bad(&at, format!("{cname} = {v}, which the engine drops"));
                }
                pairs.push(kv(cname, kind.write(v)));
            }
            let head = format!("      \"{}\": ", position_name(pos));
            let comma = if i + 1 < n { "," } else { "" };
            o.push_str(&format!("{head}{}{comma}\n", wrapped(&pairs, head.len())));
        }
        o.push_str(&format!("    }}{comma}\n"));
    }
    o.push_str("  }\n}\n");
    Ok(o)
}

// --------------------------------------------------------------------- the song reader

/// The song a document with no value but `"$schema"` stands for: a new song as the engine's
/// song constructor builds it (`docs/song_load.md` 4.9 and section 3: tempo 120, shuffle 64, the
/// loop on bar 1, pattern mode), with empty patterns and empty tracks, the built-in kit.
pub fn default_song() -> Song {
    let mut s = Song::empty();
    s.glob.tempo = 120_000;
    s.glob.shuffle = 64;
    s.glob.loop_start = 0;
    s.glob.loop_end = 768;
    s.mixer.master = 100;
    s.mixer.channels.fill(crate::MixChannel {
        enabled: 1,
        level: 100,
        pan: 64,
        delay_send: 0,
        dist: 0,
    });
    s.delay.values = vec![1, 3, 1, 80, 64];
    s.pcf.values = vec![1, 70, 64, 40, 24, 90, 1];
    s.dist.values = vec![1, 70, 0];
    s.comp.values = vec![1, 70, 64];
    for t in &mut s.tb303 {
        t.params = [1, 0, 64, 20, 90, 20, 100, 64, 0];
    }
    s.tr808.params = vec![
        1, 0, 40, 100, 64, 64, 100, 64, 64, 100, 64, 0, 100, 64, 0, 100, 64, 0, 100, 0, 100, 0,
        100, 100, 0, 100, 100, 100, 100,
    ];
    s.tr909.params = vec![
        1, 0, 32, 100, 64, 64, 127, 100, 64, 64, 64, 100, 64, 127, 100, 64, 127, 100, 64, 127, 100,
        100, 100, 32, 127, 100, 64, 100, 64, 64,
    ];
    s
}

/// The song of a song document: `base` (the `--merge-onto` song, or [`default_song`]) with every
/// value the document gives. A pattern or a track the document gives replaces the base's whole;
/// an omitted one stays.
pub fn song_from_json(text: &str, base: &Song) -> Result<Song, JsonError> {
    let v = parse_strict(text)?;
    if !v.is_object() {
        return bad("", "a song document is a JSON object");
    }
    match v.get("$schema") {
        Some(Value::String(s)) if s == SONG_SCHEMA => {}
        Some(Value::String(s)) if s.starts_with(&format!("{SCHEMA_BASE}song-v")) => {
            return bad(
                "/$schema",
                format!(
                    "{} is not supported (this program reads song-v1)",
                    s.trim_start_matches(SCHEMA_BASE).trim_end_matches(".json")
                ),
            );
        }
        Some(Value::String(s)) if s == PATTERN_SCHEMA => {
            return bad(
                "/$schema",
                "this is a clipboard pattern document, not a song: put its pattern object under \
                 \"patterns\" of a song document",
            );
        }
        Some(x) => {
            return bad(
                "/$schema",
                format!("not an OpenRB-338 song document: {}", shown(x)),
            );
        }
        None => {
            return bad(
                "",
                format!("no \"$schema\": a song document has \"$schema\": \"{SONG_SCHEMA}\""),
            );
        }
    }
    let top = [
        "$schema", "info", "mod", "global", "mixer", "effects", "devices", "patterns", "song",
    ];
    let m = object(&v, "", &top)?;
    let mut s = base.clone();
    if let Some(x) = m.get("info") {
        let i = object(
            x,
            "/info",
            &["title", "text", "web_page", "show_on_open", "copyright"],
        )?;
        if let Some(x) = i.get("title") {
            s.usri.window_title = string(x, "/info/title", 40)?;
        }
        if let Some(x) = i.get("text") {
            let t = text_in(&string(x, "/info/text", 400)?);
            if t.chars().count() > 400 {
                return bad("/info/text", "is longer than 400 characters");
            }
            s.usri.text = t;
        }
        if let Some(x) = i.get("web_page") {
            s.usri.web_page = string(x, "/info/web_page", 100)?;
        }
        if let Some(x) = i.get("show_on_open") {
            s.usri.show_on_open = Kind::Bool.read(x, "/info/show_on_open")?;
        }
        if let Some(x) = i.get("copyright") {
            s.head.copyright = string(x, "/info/copyright", 128)?;
        }
    }
    if let Some(x) = m.get("mod") {
        let i = object(x, "/mod", &["name", "ftp", "www"])?;
        if let Some(x) = i.get("name") {
            s.glob.mod_name = string(x, "/mod/name", 64)?;
        }
        if let Some(x) = i.get("ftp") {
            s.glob.mod_ftp = string(x, "/mod/ftp", 200)?;
        }
        if let Some(x) = i.get("www") {
            s.glob.mod_www = string(x, "/mod/www", 200)?;
        }
    }
    if let Some(x) = m.get("global") {
        read_global(x, &mut s)?;
    }
    if let Some(x) = m.get("mixer") {
        let i = object(x, "/mixer", &["master", "comp", "pcf", "channels"])?;
        if let Some(x) = i.get("master") {
            s.mixer.master = Kind::Knob.read(x, "/mixer/master")?;
        }
        if let Some(x) = i.get("comp") {
            s.mixer.comp_id = Kind::Names(&COMP_IDS).read(x, "/mixer/comp")?;
        }
        if let Some(x) = i.get("pcf") {
            s.mixer.pcf_id = Kind::Names(&PCF_IDS).read(x, "/mixer/pcf")?;
        }
        if let Some(x) = i.get("channels") {
            let chans = object(x, "/mixer/channels", &DEVICES)?;
            for (c, dev) in DEVICES.iter().enumerate() {
                let Some(x) = chans.get(*dev) else { continue };
                let at = format!("/mixer/channels/{dev}");
                let keys: Vec<&str> = CHANNEL_KEYS.iter().map(|k| k.0).collect();
                let o = object(x, &at, &keys)?;
                let ch = &mut s.mixer.channels[c];
                let slots = [
                    &mut ch.enabled,
                    &mut ch.level,
                    &mut ch.pan,
                    &mut ch.delay_send,
                    &mut ch.dist,
                ];
                for ((k, kind), slot) in CHANNEL_KEYS.iter().zip(slots) {
                    if let Some(x) = o.get(*k) {
                        *slot = kind.read(x, &join(&at, k))?;
                    }
                }
            }
        }
    }
    if let Some(x) = m.get("effects") {
        let names: Vec<&str> = EFFECTS.iter().map(|e| e.0).collect();
        let e = object(x, "/effects", &names)?;
        for (i, (name, params)) in EFFECTS.iter().enumerate() {
            let Some(x) = e.get(*name) else { continue };
            let values = match i {
                0 => &mut s.delay.values,
                1 => &mut s.pcf.values,
                2 => &mut s.dist.values,
                _ => &mut s.comp.values,
            };
            read_params(x, &format!("/effects/{name}"), params, values)?;
        }
    }
    if let Some(x) = m.get("devices") {
        let d = object(x, "/devices", &DEVICES)?;
        for (i, dev) in DEVICES.iter().enumerate() {
            let Some(x) = d.get(*dev) else { continue };
            let at = format!("/devices/{dev}");
            let params = params_of(i);
            match i {
                0 | 1 => {
                    let mut v = s.tb303[i].params.to_vec();
                    read_params(x, &at, &params, &mut v)?;
                    s.tb303[i].params.copy_from_slice(&v);
                }
                2 => read_params(x, &at, &params, &mut s.tr808.params)?,
                _ => read_params(x, &at, &params, &mut s.tr909.params)?,
            }
        }
    }
    if let Some(x) = m.get("patterns") {
        let d = object(x, "/patterns", &DEVICES)?;
        let banks: Vec<String> = (0..32).map(bank_name).collect();
        let bank_refs: Vec<&str> = banks.iter().map(String::as_str).collect();
        for (i, dev) in DEVICES.iter().enumerate() {
            let Some(x) = d.get(*dev) else { continue };
            let at = format!("/patterns/{dev}");
            let pats = object(x, &at, &bank_refs)?;
            for (b, bank) in banks.iter().enumerate() {
                let Some(x) = pats.get(bank) else { continue };
                let at = join(&at, bank);
                match i {
                    0 | 1 => s.tb303[i].patterns[b] = read_303(x, &at, SONG_LENGTHS)?,
                    2 => s.tr808.patterns[b] = read_drum(x, DrumKind::Tr808, &at, SONG_LENGTHS)?,
                    _ => s.tr909.patterns[b] = read_drum(x, DrumKind::Tr909, &at, SONG_LENGTHS)?,
                }
            }
        }
    }
    if let Some(x) = m.get("song") {
        let t = object(x, "/song", &TRACKS)?;
        for (i, name) in TRACKS.iter().enumerate() {
            if let Some(x) = t.get(*name) {
                s.tracks[i].events = read_track(x, i, &format!("/song/{name}"))?;
            }
        }
    }
    Ok(s)
}

fn read_params(
    v: &Value,
    path: &str,
    params: &[(&str, Kind)],
    values: &mut [u8],
) -> Result<(), JsonError> {
    let keys: Vec<&str> = params.iter().map(|p| p.0).collect();
    let o = object(v, path, &keys)?;
    for (i, (k, kind)) in params.iter().enumerate() {
        if let Some(x) = o.get(*k) {
            values[i] = kind.read(x, &join(path, k))?;
        }
    }
    Ok(())
}

fn read_global(v: &Value, s: &mut Song) -> Result<(), JsonError> {
    let g = object(
        v,
        "/global",
        &["mode", "tempo", "shuffle", "vintage", "loop"],
    )?;
    if let Some(x) = g.get("mode") {
        s.glob.song_mode = Kind::Names(&MODES).read(x, "/global/mode")?;
    }
    if let Some(x) = g.get("tempo") {
        let bpm = x.as_f64().filter(|b| b.is_finite());
        let milli = bpm.map(|b| (b * 1000.0).round());
        match (bpm, milli) {
            (Some(b), Some(m))
                if (b * 1000.0 - m).abs() < 1e-6 && m >= 1.0 && m <= u32::MAX as f64 =>
            {
                s.glob.tempo = m as u32;
            }
            _ => {
                return bad(
                    "/global/tempo",
                    format!(
                        "must be beats per minute above 0 with at most 3 decimals, not {}",
                        shown(x)
                    ),
                );
            }
        }
    }
    if let Some(x) = g.get("shuffle") {
        s.glob.shuffle = Kind::Knob.read(x, "/global/shuffle")?;
    }
    if let Some(x) = g.get("vintage") {
        s.glob.vintage = Kind::Bool.read(x, "/global/vintage")?;
    }
    if let Some(x) = g.get("loop") {
        let l = object(x, "/global/loop", &["on", "start", "end"])?;
        if let Some(x) = l.get("on") {
            s.glob.loop_on = Kind::Bool.read(x, "/global/loop/on")?;
        }
        for (k, slot) in [
            ("start", &mut s.glob.loop_start),
            ("end", &mut s.glob.loop_end),
        ] {
            let Some(x) = l.get(k) else { continue };
            let at = format!("/global/loop/{k}");
            let tick = x
                .as_str()
                .and_then(position_of)
                .and_then(|p| p.checked_mul(24));
            match tick {
                Some(t) => *slot = t,
                None => {
                    return bad(
                        &at,
                        format!(
                            "must be a position \"bar.step\" such as \"5.1\" (step 1 to 16, \"+\" \
                             for the second 32nd), not {}",
                            shown(x)
                        ),
                    );
                }
            }
        }
    }
    Ok(())
}

fn read_track(v: &Value, t: usize, path: &str) -> Result<Vec<Event>, JsonError> {
    let Some(m) = v.as_object() else {
        return bad(
            path,
            format!("must be an object of positions, not {}", shown(v)),
        );
    };
    let ctl = controls(t);
    let names: Vec<&str> = ctl.iter().map(|c| c.1.as_str()).collect();
    let mut out = BTreeMap::new();
    for (k, x) in m {
        let at = join(path, k);
        let Some(pos) = position_of(k) else {
            return bad(
                &at,
                "is not a position: \"bar.step\" such as \"5.1\" (bar from 1, step 1 to 16, \
                 \"+\" for the second 32nd, no leading zeros)",
            );
        };
        if pos >= MAX_TRACK_POS {
            return bad(&at, "is after bar 1000: the engine drops such an event");
        }
        let o = object(x, &at, &names)?;
        if o.is_empty() {
            return bad(&at, "holds no control");
        }
        for (c, name, kind) in &ctl {
            let Some(x) = o.get(name) else { continue };
            let at = join(&at, name);
            let b = kind.read(x, &at)?;
            let (lo, hi) = kind.track_range();
            if !(lo..=hi).contains(&b) {
                return bad(
                    &at,
                    format!("{b} is out of range: a song track takes {lo} to {hi} here"),
                );
            }
            out.insert((pos, *c), b);
        }
    }
    Ok(out
        .into_iter()
        .map(|((pos, ctrl), value)| Event { pos, ctrl, value })
        .collect())
}

#[cfg(test)]
mod tests;
