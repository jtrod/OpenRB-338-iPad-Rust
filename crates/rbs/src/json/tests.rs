use super::*;

fn step(note: u8, flags: [u8; 5]) -> Step303 {
    let [slide, accent, up, down, rest] = flags;
    Step303 {
        note,
        slide,
        accent,
        up,
        down,
        rest,
        flags_hi: 0,
    }
}

#[test]
fn every_step_token_reads_back() {
    for note in 0..=12u8 {
        for bits in 0..32u8 {
            let flags = std::array::from_fn(|i| bits >> i & 1);
            let s = step(note, flags);
            let t = step_token(&s).unwrap();
            let back = parse_step(&t).unwrap();
            if s.rest == 1 && note == 0 && bits & 0b01111 == 0 {
                assert_eq!(t, ".");
            }
            assert_eq!(back, s, "{t}");
        }
    }
}

#[test]
fn tokens_read_as_the_doc_says() {
    let t = |s: &str| parse_step(s).unwrap();
    assert_eq!(t("C"), step(0, [0, 0, 0, 0, 0]));
    assert_eq!(t("C^!"), step(0, [0, 1, 1, 0, 0]));
    assert_eq!(t("D#~"), step(3, [1, 0, 0, 0, 0]));
    assert_eq!(t(".G"), step(7, [0, 0, 0, 0, 1]));
    assert_eq!(t("."), step(0, [0, 0, 0, 0, 1]));
    assert_eq!(t("C'"), step(12, [0, 0, 0, 0, 0]));
    assert_eq!(t("A#v"), step(10, [0, 0, 0, 1, 0]));
    // any order of the marks, and the flat names
    assert_eq!(t("C~!v^"), t("C^v!~"));
    assert_eq!(t("Bb!"), t("A#!"));
    for bad in ["", "H", "C#'", "c", "C!!", "C^x", "..C", "C.", "E#", "B#"] {
        assert!(parse_step(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_tone_above_12_is_written_an_octave_up_where_it_sounds_the_same() {
    let s = step(13, [0, 1, 0, 0, 0]);
    assert_eq!(step_token(&s).unwrap(), "C#^!");
    let s = step(24, [0, 0, 0, 1, 1]);
    assert_eq!(step_token(&s).unwrap(), ".C'^v");
    assert!(step_token(&step(25, [0; 5])).is_err());
    assert!(step_token(&step(13, [0, 0, 1, 0, 0])).is_err());
}

#[test]
fn positions_name_32nds() {
    assert_eq!(position_name(0), "1.1");
    assert_eq!(position_name(1), "1.1+");
    assert_eq!(position_name(31), "1.16+");
    assert_eq!(position_name(32 * 285 + 24), "286.13");
    for p in [0, 1, 2, 31, 32, 33, 31999, 1 << 27] {
        assert_eq!(position_of(&position_name(p)), Some(p));
    }
    for bad in [
        "", "1", "0.1", "1.0", "1.17", "01.1", "1.01", "1.1++", "+1.1", "1.1.1", "a.1",
    ] {
        assert_eq!(position_of(bad), None, "{bad}");
    }
}

#[test]
fn bank_names() {
    assert_eq!(bank_name(0), "A1");
    assert_eq!(bank_name(31), "D8");
    for i in 0..32 {
        assert_eq!(bank_index(&bank_name(i)), Some(i));
    }
    assert_eq!(bank_index("E1"), None);
    assert_eq!(bank_index("A9"), None);
}

/// A song with a value of every kind set off its default.
fn busy() -> Song {
    let mut s = default_song();
    s.usri.window_title = "Acid Sketch".into();
    s.usri.text = "line one\rline two \u{e9}".into();
    s.head.copyright = "(c) me".into();
    s.glob.song_mode = 1;
    s.glob.tempo = 128_500;
    s.glob.loop_on = 1;
    s.glob.loop_start = 768 * 2 + 24;
    s.glob.loop_end = 768 * 9;
    s.mixer.comp_id = 104; // a byte with no name stays a number
    s.mixer.channels[1].dist = 1;
    s.tb303[0].params[8] = 127;
    s.tb303[0].patterns[0].steps[3] = step(5, [1, 1, 0, 1, 0]);
    s.tb303[1].patterns[31].length = 32;
    s.tb303[1].patterns[31].shuffle = 1;
    s.tr808.patterns[2].steps[0] = [1; 12];
    for (i, b) in [0u8, 1, 2, 3, 4, 5].iter().enumerate() {
        s.tr909.patterns[0].steps[i][1] = *b;
    }
    s.tr909.patterns[0].steps[0][0] = 32;
    s.tr909.patterns[0].steps[1][0] = 2;
    s.tracks[0].events = vec![
        Event {
            pos: 0,
            ctrl: 1,
            value: 1,
        },
        Event {
            pos: 0,
            ctrl: 6,
            value: 100,
        },
        Event {
            pos: 64,
            ctrl: 27,
            value: 1,
        },
    ];
    s.tracks[1].events = vec![
        Event {
            pos: 0,
            ctrl: 0,
            value: 1,
        },
        Event {
            pos: 0,
            ctrl: 1,
            value: 3,
        },
        Event {
            pos: 33,
            ctrl: 3,
            value: 70,
        },
    ];
    s.tracks[5].events = vec![Event {
        pos: 31999,
        ctrl: 1,
        value: 32,
    }];
    s
}

#[test]
fn a_song_reads_back_as_written() {
    let s = busy();
    let text = song_to_json(&s).unwrap();
    let back = song_from_json(&text, &Song::empty()).unwrap();
    assert_eq!(back, s, "{text}");
    // and the empty default song
    let d = default_song();
    assert_eq!(
        song_from_json(&song_to_json(&d).unwrap(), &Song::empty()).unwrap(),
        d
    );
    // the file written reads back the same
    let bytes = back.write().unwrap();
    assert_eq!(Song::parse(&bytes).unwrap().write().unwrap(), bytes);
}

#[test]
fn the_written_text_looks_as_the_doc_shows() {
    let text = song_to_json(&busy()).unwrap();
    for want in [
        "\"text\": \"line one\\nline two \u{e9}\"",
        "\"tempo\": 128.5,",
        "\"loop\": {\"on\": true, \"start\": \"3.1+\", \"end\": \"10.1\"}",
        "\"comp\": 104,",
        "\"waveform\": 127}",
        "\"A2\": {},",
        "\"bd\": \".xXf Fg.. .... ....\",",
        "\"ac\": [32, \"X\", \".\",",
        "\"cb\": \"x... .... .... ....\",",
        "\"1.1\": {\"comp\": \"master\", \"303-1.level\": 100},",
        "\"3.1\": {\"909.dist\": true}",
        "\"2.1+\": {\"cutoff\": 70}",
        "\"1000.16+\": {\"steps\": 32}",
        "\"dist\": {},",
    ] {
        assert!(text.contains(want), "{want}\n{text}");
    }
    assert!(
        text.lines()
            .all(|l| l.len() <= 100 || l.contains("\"text\""))
    );
}

#[test]
fn a_partial_document_takes_the_base() {
    let base = busy();
    let doc = format!(
        "{{\"$schema\": \"{SONG_SCHEMA}\", \"patterns\": {{\"303-1\": {{\"B1\": {{\"steps\": \
         [\"C\", \".\", \"C'^!\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \
         \".\", \".\", \".\", \".\"]}}}}}}, \"global\": {{\"tempo\": 99}}, \"song\": {{\"dist\": \
         {{\"2.1\": {{\"amount\": 3}}}}}}}}"
    );
    let s = song_from_json(&doc, &base).unwrap();
    let mut want = base.clone();
    want.glob.tempo = 99_000;
    want.tb303[0].patterns[8] = empty_303();
    want.tb303[0].patterns[8].steps[0] = step(0, [0; 5]);
    want.tb303[0].patterns[8].steps[2] = step(12, [0, 1, 1, 0, 0]);
    want.tracks[6].events = vec![Event {
        pos: 32,
        ctrl: 1,
        value: 3,
    }];
    assert_eq!(s, want);
    // the schema alone is the default song
    let d = song_from_json(
        &format!("{{\"$schema\": \"{SONG_SCHEMA}\"}}"),
        &default_song(),
    );
    assert_eq!(d.unwrap(), default_song());
}

fn refused(doc: &str) -> JsonError {
    let text = format!("{{\"$schema\": \"{SONG_SCHEMA}\", {doc}}}");
    song_from_json(&text, &default_song()).unwrap_err()
}

#[test]
fn a_wrong_value_is_refused_with_its_path() {
    let steps = |s: &str| {
        let mut v = vec!["\".\""; 16];
        v[5] = s;
        format!(
            "\"patterns\": {{\"303-1\": {{\"A3\": {{\"steps\": [{}]}}}}}}",
            v.join(",")
        )
    };
    let e = refused(&steps("\"H\""));
    assert_eq!(e.path, "/patterns/303-1/A3/steps/5");
    assert!(e.msg.contains("\"H\" is not a note"), "{e}");
    let cases = [
        ("\"global\": {\"tempo\": 0}", "/global/tempo"),
        ("\"global\": {\"tempo\": 120.0001}", "/global/tempo"),
        (
            "\"global\": {\"loop\": {\"start\": \"0.1\"}}",
            "/global/loop/start",
        ),
        ("\"global\": {\"mode\": \"jam\"}", "/global/mode"),
        ("\"info\": {\"title\": \"\u{263a}\"}", "/info/title"),
        (
            "\"info\": {\"title\": \"12345678901234567890123456789012345678901\"}",
            "/info/title",
        ),
        (
            "\"devices\": {\"303-1\": {\"cutoff\": 256}}",
            "/devices/303-1/cutoff",
        ),
        (
            "\"devices\": {\"303-1\": {\"pattern\": \"E1\"}}",
            "/devices/303-1/pattern",
        ),
        ("\"devices\": {\"808\": {\"cutoff\": 1}}", "/devices/808"),
        (
            "\"patterns\": {\"808\": {\"A1\": {\"lanes\": {\"bd\": \"X...\"}}}}",
            "/patterns/808/A1/lanes/bd",
        ),
        (
            "\"patterns\": {\"909\": {\"A1\": {\"lanes\": {\"bd\": \"x...x\"}}}}",
            "/patterns/909/A1/lanes/bd",
        ),
        (
            "\"patterns\": {\"909\": {\"A1\": {\"length\": 256}}}",
            "/patterns/909/A1/length",
        ),
        ("\"patterns\": {\"909\": {\"E1\": {}}}", "/patterns/909"),
        (
            "\"song\": {\"303-1\": {\"1.17\": {\"cutoff\": 1}}}",
            "/song/303-1/1.17",
        ),
        (
            "\"song\": {\"303-1\": {\"1001.1\": {\"cutoff\": 1}}}",
            "/song/303-1/1001.1",
        ),
        (
            "\"song\": {\"303-1\": {\"1.1\": {\"cutoff\": 128}}}",
            "/song/303-1/1.1/cutoff",
        ),
        (
            "\"song\": {\"delay\": {\"1.1\": {\"steps\": 0}}}",
            "/song/delay/1.1/steps",
        ),
        (
            "\"song\": {\"mixer\": {\"1.1\": {\"comp\": 6}}}",
            "/song/mixer/1.1/comp",
        ),
        (
            "\"song\": {\"mixer\": {\"1.1\": {\"303-1.mute\": 1}}}",
            "/song/mixer/1.1",
        ),
        ("\"extra\": 1", ""),
    ];
    for (doc, path) in cases {
        let e = refused(doc);
        assert_eq!(e.path, path, "{doc}: {e}");
    }
}

#[test]
fn identification_and_duplicate_keys() {
    let e = song_from_json("{}", &default_song()).unwrap_err();
    assert!(e.msg.contains("no \"$schema\""), "{e}");
    let other = SONG_SCHEMA.replace("song-v1", "song-v2");
    let e = song_from_json(&format!("{{\"$schema\": \"{other}\"}}"), &default_song()).unwrap_err();
    assert!(e.msg.contains("song-v2 is not supported"), "{e}");
    let e = song_from_json(
        &format!("{{\"$schema\": \"{SONG_SCHEMA}\", \"global\": {{\"tempo\": 1, \"tempo\": 2}}}}"),
        &default_song(),
    )
    .unwrap_err();
    assert!(e.msg.contains("\"tempo\" is written twice"), "{e}");
    assert!(
        song_from_json("[1", &default_song())
            .unwrap_err()
            .msg
            .contains("not valid JSON")
    );
}

#[test]
fn the_clipboard_reads_documents_and_bare_objects() {
    let mut p = empty_303();
    p.steps[0] = step(3, [1, 1, 0, 0, 0]);
    let text = clipboard_text("303", &Pattern::Tb303(p.clone())).unwrap();
    assert!(
        text.starts_with(&format!("{{\n  \"$schema\": \"{PATTERN_SCHEMA}\",\n")),
        "{text}"
    );
    let c = read_clipboard(&text, "909").unwrap();
    assert_eq!(
        c,
        ClipPattern {
            device: "303",
            pattern: Pattern::Tb303(p.clone())
        }
    );
    // the object of a song document, without the header
    let bare = concat!(
        "{\"length\": 16, \"shuffle\": false, \"steps\": [\"D#!~\", \".\", \".\", \".\", ",
        "\".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\"]}"
    );
    assert_eq!(
        read_clipboard(bare, "808").unwrap().pattern,
        Pattern::Tb303(p)
    );
    let lanes = "{\"lanes\": {\"bd\": \"x... x... x... x...\"}}";
    let c = read_clipboard(lanes, "909").unwrap();
    assert_eq!(c.device, "909");
    assert_eq!(read_clipboard(lanes, "303").unwrap().device, "808");
    let lanes909 = "{\"lanes\": {\"cc\": \"X... .... .... ....\"}}";
    assert_eq!(read_clipboard(lanes909, "303").unwrap().device, "909");
    for no in [
        "",
        "hello",
        "[1]",
        "{}",
        "{\"a\": 1",
        "42",
        "{\"$schema\": \"x\"}",
    ] {
        assert_eq!(read_clipboard(no, "303"), Err(Refused::NotPattern), "{no}");
    }
    // the old version 1 is no pattern
    let v1 = "{\"openrb338\": \"pattern\", \"version\": 1, \"device\": \"303\", \"length\": 16, \
              \"shuffle\": false, \"steps\": []}";
    assert_eq!(read_clipboard(v1, "303"), Err(Refused::NotPattern));
    let invalid = |t: &str| match read_clipboard(t, "303") {
        Err(Refused::Invalid(m)) => m,
        r => panic!("{r:?}"),
    };
    let m = invalid(&text.replace("\"length\": 16", "\"length\": 17"));
    assert!(m.contains("/length") && m.contains("1 to 16"), "{m}");
    let m = invalid(&text.replace("pattern-v1", "pattern-v2"));
    assert!(m.contains("pattern-v2 is not supported"), "{m}");
    let m = invalid(&text.replace("\"device\": \"303\"", "\"device\": \"707\""));
    assert!(m.contains("/device"), "{m}");
    let m = invalid(&text.replace("\"length\": 16,", "\"length\": 16, \"length\": 15,"));
    assert!(m.contains("written twice"), "{m}");
}

#[test]
fn the_drum_lanes_round_trip_on_the_clipboard() {
    let mut p = empty_drum();
    for (s, row) in p.steps.iter_mut().enumerate() {
        for (i, b) in row.iter_mut().enumerate() {
            *b = ((s + i) % 6) as u8;
        }
        row[0] = [0, 1, 2, 77][s % 4];
    }
    p.length = 12;
    p.shuffle = 1;
    let text = clipboard_text("909", &Pattern::Drum(DrumKind::Tr909, p.clone())).unwrap();
    let c = read_clipboard(&text, "909").unwrap();
    assert_eq!(c.pattern, Pattern::Drum(DrumKind::Tr909, p));
    // an 808 step is on or off
    let mut p = empty_drum();
    p.steps[0] = [1; 12];
    let text = clipboard_text("808", &Pattern::Drum(DrumKind::Tr808, p.clone())).unwrap();
    assert!(text.contains("\"oh\": \"x... .... .... ....\","), "{text}");
    assert_eq!(
        read_clipboard(&text, "808").unwrap().pattern,
        Pattern::Drum(DrumKind::Tr808, p)
    );
}

#[test]
fn a_song_keeps_any_length_and_the_clipboard_only_1_to_16() {
    let mut s = default_song();
    s.tb303[0].patterns[1].length = 0;
    s.tr909.patterns[2].length = 32;
    let text = song_to_json(&s).unwrap();
    assert!(text.contains("\"length\": 0,"), "{text}");
    assert_eq!(song_from_json(&text, &Song::empty()).unwrap(), s);
    for n in [0u8, 17, 32] {
        let mut p = empty_drum();
        p.length = n;
        let e = clipboard_text("909", &Pattern::Drum(DrumKind::Tr909, p)).unwrap_err();
        assert_eq!(e, format!("length {n}; the clipboard holds 1 to 16"));
    }
}
