//! A pattern as readable JSON, the text Edit > Copy Pattern puts on the system clipboard and
//! Edit > Paste Pattern reads back (task-287, task-319; docs/ui_spec.md section 16,
//! docs/song_json.md).
//!
//! The text is the clipboard document of `schema/pattern-v1.json`: `"$schema"`, `"device"` and
//! the pattern object of the song document, written and read by [`rbs::json`]. Paste also takes
//! the bare pattern object of a song document (no `"$schema"`), for the row pasted into.
//!
//! The link holds a pattern as the engine does (98 bytes for a 303, 194 for an 808 or a 909):
//! the shuffle flag, the length and 16 steps. The text keeps what plays: a 303 flag byte is on
//! or off, an 808 step byte is on or off (the load reads `!= 0`), a 909 drum byte from 5 up is
//! the flam alone (all such bytes play alike), and a 303 tone of 13..24 is written an octave
//! lower with "up" when it has none (the same pitch). So copy then paste gives back the bytes of
//! every pattern of length 1 to 16 a song file can hold, and a pattern that plays the same for
//! any other. A pattern the clipboard cannot hold is not copied: a length outside 1 to 16 (a
//! third-party song has 32), or a 303 tone no note name stands for.

pub use rbs::json::Refused;
use rbs::json::{self, ClipPattern, Pattern as Json};
use rbs::{DrumKind, Pattern303, PatternDrum, Step303};

/// A pattern read from clipboard text: its device ("303", "808" or "909") and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    pub device: &'static str,
    pub bytes: Vec<u8>,
}

/// The device of row `row` (0..=3).
pub fn device_of_row(row: usize) -> &'static str {
    ["303", "303", "808", "909"][row]
}

/// The bytes of one pattern of `device`: the shuffle flag, the length, 16 steps.
fn pattern_len(device: &str) -> usize {
    if device == "303" { 98 } else { 194 }
}

/// The pattern `bytes` of row `row` as the song model's.
fn model(row: usize, bytes: &[u8]) -> Json {
    if row < 2 {
        Json::Tb303(Pattern303 {
            shuffle: bytes[0],
            length: bytes[1],
            steps: std::array::from_fn(|i| {
                let s = &bytes[2 + 6 * i..8 + 6 * i];
                Step303 {
                    note: s[0],
                    slide: (s[1] != 0) as u8,
                    accent: (s[2] != 0) as u8,
                    up: (s[3] != 0) as u8,
                    down: (s[4] != 0) as u8,
                    rest: (s[5] != 0) as u8,
                    flags_hi: 0,
                }
            }),
        })
    } else {
        let kind = if row == 2 {
            DrumKind::Tr808
        } else {
            DrumKind::Tr909
        };
        Json::Drum(
            kind,
            PatternDrum {
                shuffle: bytes[0],
                length: bytes[1],
                steps: std::array::from_fn(|i| bytes[2 + 12 * i..14 + 12 * i].try_into().unwrap()),
            },
        )
    }
}

/// The link's bytes of a pattern of the song model.
fn bytes_of(p: &Json) -> Vec<u8> {
    match p {
        Json::Tb303(p) => {
            let mut b = vec![p.shuffle, p.length];
            for s in &p.steps {
                b.extend([s.note, s.slide, s.accent, s.up, s.down, s.rest]);
            }
            b
        }
        Json::Drum(_, p) => {
            let mut b = vec![p.shuffle, p.length];
            for s in &p.steps {
                b.extend_from_slice(s);
            }
            b
        }
    }
}

/// The clipboard text of `bytes`, a whole pattern of row `row` (0..=3); an error for a length
/// outside 1 to 16 and for a 303 tone that has no note name (above 24, or above 12 with "up").
pub fn to_json(row: usize, bytes: &[u8]) -> Result<String, String> {
    let device = device_of_row(row);
    assert_eq!(
        bytes.len(),
        pattern_len(device),
        "a whole pattern of row {row}"
    );
    json::clipboard_text(device, &model(row, bytes))
}

/// The pattern in `text`, the clipboard's text, for a paste into a row of `target` ("303",
/// "808" or "909"): a pattern document, or a bare pattern object (which takes the target's
/// device). Only the identification decides that a text is no pattern; after it every value is
/// checked.
pub fn parse_for(text: &str, target: &'static str) -> Result<Pattern, Refused> {
    let ClipPattern { device, pattern } = json::read_clipboard(text, target)?;
    let bytes = bytes_of(&pattern);
    debug_assert_eq!(bytes.len(), pattern_len(device));
    Ok(Pattern { device, bytes })
}

/// [`parse_for`] a 303 row: a bare drum pattern is taken for the 808 when it fits it.
pub fn parse(text: &str) -> Result<Pattern, Refused> {
    parse_for(text, "303")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A xorshift stream of bytes, the same on every run.
    fn bytes(n: usize, seed: u64, max: u64) -> Vec<u8> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % max) as u8
            })
            .collect()
    }

    /// What a paste of the copy of `b` holds: each byte as it plays.
    fn played(row: usize, b: &[u8]) -> Vec<u8> {
        let mut out = b.to_vec();
        out[0] = (b[0] != 0) as u8;
        for i in 0..16 {
            if row < 2 {
                let s = &mut out[2 + 6 * i..8 + 6 * i];
                for f in &mut s[1..] {
                    *f = (*f != 0) as u8;
                }
                if s[0] > 12 && s[3] == 0 {
                    s[0] -= 12;
                    s[3] = 1;
                }
            } else {
                for (c, x) in out[2 + 12 * i..14 + 12 * i].iter_mut().enumerate() {
                    *x = match (row, c) {
                        (2, _) => (*x != 0) as u8,
                        (_, 0) => *x,
                        _ => (*x).min(5),
                    };
                }
            }
        }
        out
    }

    #[test]
    fn every_byte_pastes_as_it_plays() {
        for row in [0, 2, 3] {
            let len = pattern_len(device_of_row(row));
            for seed in 1..400u64 {
                let mut b = bytes(len, seed, if seed % 2 == 0 { 256 } else { 5 });
                b[1] = 1 + b[1] % 16;
                if row < 2 {
                    for i in 0..16 {
                        // a tone the text can name: 0..24, above 12 without "up"
                        b[2 + 6 * i] %= 25;
                        if b[2 + 6 * i] > 12 {
                            b[5 + 6 * i] = 0;
                        }
                    }
                }
                let text = to_json(row, &b).unwrap();
                let p = parse_for(&text, device_of_row(row)).unwrap();
                assert_eq!(p.device, device_of_row(row));
                assert_eq!(p.bytes, played(row, &b), "{row} {seed}\n{text}");
                // and a pattern a song can hold comes back byte for byte
                assert_eq!(
                    parse(&to_json(row, &p.bytes).unwrap()).unwrap().bytes,
                    p.bytes
                );
            }
        }
    }

    #[test]
    fn a_tone_without_a_name_or_a_long_pattern_is_not_copied() {
        let mut b = vec![0u8; 98];
        b[1] = 16;
        b[2] = 25;
        assert!(to_json(0, &b).unwrap_err().contains("step 1"));
        let mut b = vec![0u8; 194];
        b[1] = 32;
        assert_eq!(
            to_json(3, &b).unwrap_err(),
            "length 32; the clipboard holds 1 to 16"
        );
    }

    #[test]
    fn the_text_is_the_clipboard_document() {
        let mut b = vec![0u8; 194];
        b[0] = 1;
        b[1] = 12;
        b[2..14].copy_from_slice(&[2, 3, 0, 1, 2, 0, 0, 0, 0, 0, 0, 0]);
        let text = to_json(3, &b).unwrap();
        assert!(
            text.starts_with(&format!(
                "{{\n  \"$schema\": \"{}\",\n  \"device\": \"909\",\n  \"length\": 12,\n  \
                 \"shuffle\": true,\n  \"lanes\": {{\n    \"ac\": \"X... .... .... ....\",\n    \
                 \"bd\": \"f... .... .... ....\",\n",
                json::PATTERN_SCHEMA
            )),
            "{text}"
        );
        assert_eq!(text.lines().count(), 6 + 12 + 2);
    }
}
