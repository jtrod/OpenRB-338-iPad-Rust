//! Help > Standard MIDI Mapping... (task-373): the window's page is generated from the mapping
//! layer; these tests hold it to the original's tables in `docs/standard_midi_mapping.md`.

use std::collections::BTreeSet;

use orb_player::midi::KeyMode;
use orb_ui::midi_help::{
    self, CcRow, PatternRow, cc_rows, note_text, page, pattern_rows, synth_note_text, synth_rows,
};
use orb_ui::plugin_usage::Block;

const DOC: &str = include_str!("../../../docs/standard_midi_mapping.md");

/// The numbers of a cell like "11, 12, 13", "23", "109..127, 0..6".
fn numbers(cell: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for part in cell.split(',') {
        let part = part.trim();
        if let Some((a, b)) = part.split_once("..") {
            if let (Ok(a), Ok(b)) = (a.parse::<u8>(), b.parse::<u8>()) {
                out.extend(a..=b);
            }
        } else if let Ok(n) = part.parse::<u8>() {
            out.push(n);
        }
    }
    out
}

/// The rows of the doc's tables under the heading that starts with `heading`.
fn doc_rows(heading: &str) -> Vec<Vec<String>> {
    let mut on = false;
    let mut rows = Vec::new();
    for l in DOC.lines() {
        if l.starts_with('#') {
            on = l.trim_start_matches('#').trim().starts_with(heading);
            continue;
        }
        if on && l.starts_with('|') && !l.starts_with("|---") {
            rows.push(
                l.trim_matches('|')
                    .split('|')
                    .map(|c| c.trim().to_string())
                    .collect(),
            );
        }
    }
    // the header row
    rows.into_iter().skip(1).collect()
}

fn row(cc: u8) -> CcRow {
    cc_rows()
        .into_iter()
        .find(|r| r.cc == cc)
        .unwrap_or_else(|| panic!("CC {cc} not on the page"))
}

/// Every CC the doc maps is on the page, and nothing else: the mixer's 7 and 11..22, the 303s'
/// 23..36, the 808's 37..64, the 909's 65..93, the effects and shuffle 94..108.
#[test]
fn the_cc_tables_are_the_docs() {
    let shown: BTreeSet<u8> = cc_rows().iter().map(|r| r.cc).collect();
    let mut want = BTreeSet::new();
    for r in doc_rows("2.1 Mixer")
        .into_iter()
        .chain(doc_rows("3. Control changes"))
    {
        if r.len() > 1 && !r[1].is_empty() && r[1] != "nothing" {
            want.extend(numbers(&r[0]));
        }
    }
    for r in doc_rows("2.2 Synths") {
        want.extend(numbers(&r[0]));
        want.extend(numbers(&r[1]));
    }
    // 2.3 and 2.4 are prose: "CC 37..63 ... CC 64 is Instrument Selection", "CC 65..82 ...
    // CC 83 .. CC 86..92 ... CC 93"
    for (text, ccs) in [
        ("CC 37..63 are the 808's controllers 2..28", 37..=63),
        ("CC 64 is **Instrument Selection**", 64..=64),
        ("CC 65..82 are controllers 2..19", 65..=82),
        ("CC 83 Hi-hat level", 83..=85),
        ("CC 86..92 are", 86..=92),
        ("CC 93 is **Instrument Selection**", 93..=93),
    ] {
        assert!(DOC.contains(text), "{text:?} in the doc");
        want.extend(ccs);
    }
    assert_eq!(shown, want);
    // the names and the values, checked against the doc's rows
    for (cc, section, control, value) in [
        (7, "Mixer", "Master level", "0..127"),
        (14, "Mixer", "303-2 Level", "0..127"),
        (21, "Mixer", "909 Pan", "0..127"),
        (23, "303-1", "Waveform", "off below 64, on from 64"),
        (25, "303-1", "Cutoff", "0..127"),
        (34, "303-2", "Env Mod", "0..127"),
        (37, "808", "AC Level", "0..127"),
        (46, "808", "LT/LC switch", "off below 64, on from 64"),
        (63, "808", "CH Level", "0..127"),
        (83, "909", "HH Level", "0..127"),
        (92, "909", "Flam", "0..127"),
        (94, "PCF", "Pattern", "0..54"),
        (95, "PCF", "Mode", "off below 64, on from 64"),
        (100, "Delay", "Steps", "1..32"),
        (105, "Dist", "Amount", "0..127"),
        (107, "Comp", "Threshold", "0..127"),
        (108, "Transport", "Shuffle", "0..127"),
    ] {
        let r = row(cc);
        assert_eq!(
            (r.section.as_str(), r.control.as_str(), r.value.as_str()),
            (section, control, value),
            "CC {cc}"
        );
    }
    assert!(row(64).control.starts_with("Instrument select"));
    assert_eq!(row(64).value, "12 steps: instruments 1..12");
    assert_eq!(row(93).section, "909");
    // the doc's 303 table: the control names
    for r in doc_rows("2.2 Synths") {
        let want = r[2].to_lowercase();
        for cc in numbers(&r[0]).into_iter().chain(numbers(&r[1])) {
            assert_eq!(row(cc).control.to_lowercase(), want, "CC {cc}");
        }
    }
    // the doc's section 3: the control names
    for r in doc_rows("3. Control changes") {
        let Some(&cc) = numbers(&r[0]).first() else {
            continue;
        };
        if r[1] == "nothing" || r.len() < 2 {
            continue;
        }
        let shown = format!("{} {}", row(cc).section, row(cc).control).to_lowercase();
        let words: Vec<String> = r[1]
            .split_whitespace()
            .filter(|w| !w.starts_with('(') && *w != "PCF")
            .map(str::to_lowercase)
            .collect();
        assert!(
            words.iter().any(|w| shown.contains(w)),
            "CC {cc}: {shown:?} for the doc's {:?}",
            r[1]
        );
    }
}

/// Select Patterns: each section's 13 notes from `12 + 13r` (doc section 5).
#[test]
fn the_pattern_notes_are_the_docs() {
    assert!(DOC.contains("each pattern section has 13 notes from its base\n`12 + 13r`"));
    let rows = pattern_rows();
    assert_eq!(rows.len(), 4);
    for (r, row) in rows.iter().enumerate() {
        let base = 12 + 13 * r as u8;
        assert_eq!(
            *row,
            PatternRow {
                section: midi_help::ROW_NAMES[r],
                on_off: base,
                banks: [base + 1, base + 2, base + 3, base + 4],
                patterns: std::array::from_fn(|k| base + 5 + k as u8),
            }
        );
    }
}

/// The switch notes are the doc's section 4 table, function by function.
#[test]
fn the_switch_notes_are_the_docs() {
    let rows = doc_rows("4. Notes in both keyboard modes");
    assert!(rows.len() > 15);
    let mut seen = BTreeSet::new();
    for r in rows {
        for n in numbers(&r[0]) {
            seen.insert(n);
            let text = note_text(n, KeyMode::Patterns).unwrap_or_else(|| panic!("note {n}"));
            // the same in Program Synth mode: these notes work in both
            assert_eq!(note_text(n, KeyMode::Synth).as_ref(), Some(&text));
            let doc = r[1].to_lowercase();
            let key = [
                ("play", "Play"),
                ("stop", "Stop"),
                ("record", "Record"),
                ("bar -", "10 bars"),
                ("pcf enable", "PCF on/off"),
                ("delay enable", "Delay on/off"),
                ("dist enable", "Dist on/off"),
                ("comp enable", "Comp on/off"),
                ("master comp", "Master Comp"),
                ("program synths", "Program Synth mode"),
                ("select patterns from", "Select Patterns mode"),
                ("focus", "Focus to"),
                ("mix on/off", "Mix on/off"),
                ("dist on/off", "Dist on/off"),
                ("pcf on/off", "PCF on/off"),
                ("comp on/off", "Comp on/off"),
                ("select pattern / program", "Switches between"),
            ]
            .iter()
            .find(|(d, _)| doc.contains(d))
            .map(|(_, s)| *s)
            .unwrap_or_else(|| panic!("note {n}: {doc:?} not known to the test"));
            assert!(
                text.contains(key),
                "note {n}: {text:?} for the doc's {doc:?}"
            );
        }
    }
    assert_eq!(seen, (64..=96).collect());
    // the channels' order: 78..81 the 303-1's, 90..93 the 909's
    assert_eq!(
        note_text(78, KeyMode::Patterns).unwrap(),
        "303-1 Mix on/off"
    );
    assert_eq!(note_text(93, KeyMode::Patterns).unwrap(), "909 Comp on/off");
    assert_eq!(
        note_text(82, KeyMode::Patterns).unwrap(),
        "303-2 Mix on/off"
    );
    assert_eq!(note_text(92, KeyMode::Patterns).unwrap(), "909 PCF on/off");
    // nothing below 12 or above 96
    for n in (0..12).chain(97..=127) {
        assert_eq!(note_text(n, KeyMode::Patterns), None, "note {n}");
    }
}

/// The page: the channel, the three groups of notes, the CC tables, every generated row.
#[test]
fn the_page_shows_the_channel_and_every_row() {
    let p = page(7);
    let text = format!("{p:?}");
    assert!(text.contains("MIDI channel 7"));
    assert!(text.contains("Options > MIDI Input..."));
    let headings: Vec<String> = p
        .iter()
        .filter_map(|b| match b {
            Block::Heading(2, t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        headings,
        [
            "Notes: pattern selection (Select Patterns mode)",
            "Notes: Program Synth mode",
            "Notes: switches (both modes)",
            "Control changes",
        ]
    );
    // Program Synth notes (task-189): the page says what they do
    assert!(text.contains("the notes below 64 program the steps"));
    assert!(text.contains("a note-off only lets go of a 303 button"));
    for s in ["303-1, 303-2", "808, 909"] {
        assert!(
            p.contains(&Block::Heading(3, s.into())),
            "a Program Synth table for {s}"
        );
    }
    let table_rows: usize = p
        .iter()
        .map(|b| match b {
            Block::Table(_, r) => r.len(),
            _ => 0,
        })
        .sum();
    // 4 pattern rows, 8 rows of the 303's Program Synth notes (the keys, 25..29, 30..31, 32),
    // 14 of the drums' (the steps, the 12 instruments, the Flam), 33 switch notes, every CC row
    assert_eq!(synth_rows(0).len(), 8);
    assert_eq!(synth_rows(3).len(), 14);
    assert_eq!(table_rows, 4 + 8 + 14 + 33 + cc_rows().len());
    for s in [
        "303-1", "303-2", "808", "909", "Mixer", "PCF", "Delay", "Dist", "Comp",
    ] {
        assert!(
            p.contains(&Block::Heading(3, s.into())),
            "a CC table for {s}"
        );
    }
}

/// No row of the page comes from a fallback: no "?" section or device, no Debug text of an
/// action, no unnamed mixer global, no empty cell (`midi_help.rs`'s `device_name`,
/// `cc_control` and `note_text` fallbacks are unreachable with the current mapping).
#[test]
fn the_page_has_no_fallback_rows() {
    let mut cells = Vec::new();
    for b in page(1) {
        match b {
            Block::Table(h, rows) => {
                cells.extend(h);
                cells.extend(rows.into_iter().flatten());
            }
            Block::Heading(_, t) | Block::Para(t) => cells.push(t),
            Block::List(_, v) => cells.extend(v),
            Block::Logo => panic!("a logo on the page"),
        }
    }
    for c in &cells {
        assert!(!c.trim().is_empty(), "an empty cell");
        assert!(!c.contains('?') && !c.contains('{'), "fallback text: {c:?}");
        for debug in [
            "DeviceParam",
            "MixerChannel",
            "MixerGlobal",
            "Timed",
            "global ",
            "Tb303",
            "Tr808",
            "Tr909",
            "KeyMode(",
        ] {
            assert!(!c.contains(debug), "Debug text {debug:?} in {c:?}");
        }
    }
    for r in cc_rows() {
        assert!(
            !r.control.is_empty() && r.section != "?",
            "CC {}: {r:?}",
            r.cc
        );
    }
}

/// Program Synth (doc section 7): the 303's table, row by row, and the drums' note by note.
#[test]
fn the_program_synth_notes_are_the_docs() {
    let doc303 = doc_rows("7.1 The 303s");
    assert_eq!(doc303.len(), 8);
    for r in 0..2 {
        let shown: Vec<(Vec<u8>, String)> = synth_rows(r);
        let want: Vec<(Vec<u8>, String)> = doc303
            .iter()
            .map(|row| (numbers(&row[0]), row[1].clone()))
            .collect();
        assert_eq!(shown, want, "303-{}", r + 1);
    }
    let drums = doc_rows("7.2 The 808 and the 909");
    assert_eq!(drums.len(), 3);
    let mut seen = BTreeSet::new();
    for row in &drums {
        for (k, n) in numbers(&row[0]).into_iter().enumerate() {
            seen.insert(n);
            for (r, cell) in [(2, &row[1]), (3, &row[2])] {
                let shown = synth_note_text(n, r);
                let want = if cell == "nothing" {
                    None
                } else if let Some(list) = cell.strip_prefix("Select ") {
                    Some(format!("Select {}", list.split(", ").nth(k).unwrap()))
                } else {
                    Some(cell.clone())
                };
                assert_eq!(shown, want, "note {n}, row {r}");
            }
        }
    }
    assert_eq!(seen, (12..=40).collect());
    // nothing else below 64
    for n in (0..12).chain(41..64) {
        for r in 0..4 {
            assert_eq!(synth_note_text(n, r), None, "note {n}, row {r}");
        }
    }
    for n in 33..64 {
        assert_eq!(synth_note_text(n, 0), None, "note {n}");
    }
}
