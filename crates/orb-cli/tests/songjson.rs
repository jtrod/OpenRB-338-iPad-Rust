//! `orb to-json` and `orb from-json` (task-319, docs/song_json.md).
//!
//! - The round trip: every song of `tests/songs` (the corpus, RBS 4.x) and, with
//!   `ORB_THIRDPARTY_SONGS_DIR` set, every song of that folder (RBS 4.x and ReBirth 1.x) goes
//!   through to-json and from-json; the RBS 4.2 song it gives must load into the same engine state,
//!   render to the same samples and show the same `orb info` (the format aside), and its document
//!   must validate against `schema/song-v1.json`. The gated run renders thousands of songs on all
//!   cores (run it in release with `--nocapture` for the counts):
//!
//!   ```text
//!   ORB_THIRDPARTY_SONGS_DIR=~/rb-songs/songs cargo test --release -p orb-cli --test songjson \
//!       thirdparty -- --nocapture
//!   ```
//! - The command line: partial documents, `--merge-onto`, `--check`, the refusals.
//! - The worked example of docs/song_json.md converts and renders, and so do the examples of
//!   docs/composing.md.
//! - `orb help` prints both guides, which stand alone.

mod common;
#[path = "../../../tests/common/python.rs"]
mod python;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use common::root;
use orb_cli::info::SongFacts;
use orb_cli::mods::ModOpts;
use orb_cli::render::{Parsed, Renderer, read_song};
use orb_cli::songjson;
use orb_engine::song::{Device, LoadForm, Song as EngineSong};
use serde_json::Value;

fn orb() -> Command {
    Command::new(env!("CARGO_BIN_EXE_orb"))
}

/// The two schemas, compiled.
struct Validator {
    schemas: boon::Schemas,
    song: boon::SchemaIndex,
    pattern: boon::SchemaIndex,
}

impl Validator {
    fn new() -> Self {
        let read = |n: &str| -> Value {
            serde_json::from_slice(&std::fs::read(root().join("schema").join(n)).unwrap()).unwrap()
        };
        let mut c = boon::Compiler::new();
        c.add_resource(rbs::json::SONG_SCHEMA, read("song-v1.json"))
            .unwrap();
        c.add_resource(rbs::json::PATTERN_SCHEMA, read("pattern-v1.json"))
            .unwrap();
        let mut schemas = boon::Schemas::new();
        let song = c.compile(rbs::json::SONG_SCHEMA, &mut schemas).unwrap();
        let pattern = c.compile(rbs::json::PATTERN_SCHEMA, &mut schemas).unwrap();
        Validator {
            schemas,
            song,
            pattern,
        }
    }

    fn song(&self, text: &str) -> Result<(), String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        self.schemas
            .validate(&v, self.song)
            .map_err(|e| format!("{e:#}"))
    }

    fn pattern(&self, text: &str) -> Result<(), String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        self.schemas
            .validate(&v, self.pattern)
            .map_err(|e| format!("{e:#}"))
    }
}

/// Each track as the DLL's list after the inserts: one value per tick and controller, the last
/// inserted (`sub_10014750`, docs/song_load.md 12.6).
fn lists(s: &EngineSong) -> Vec<BTreeMap<(u32, u8), u8>> {
    s.tracks
        .iter()
        .map(|t| t.iter().map(|e| ((e.tick, e.ctrl), e.value)).collect())
        .collect()
}

/// The device blocks of `s` as the engine receives them, each byte as it plays: a 1.x import's
/// 909 is the ctor's with the live enabled byte its `4/74 {0, 0}` sets, a pattern's shuffle
/// flag is tested against zero (0x100253D0), a 909 drum byte from 5 up plays as 5 (only the
/// flam retrigger, 0x1002AAC0), and a 303 tone of 13..24 without "up" as tone - 12 with it
/// (0x10023E61). The document writes these as their equals; the renders check that they are.
fn blocks(s: &EngineSong) -> Vec<Vec<u8>> {
    let mut s = s.clone();
    if s.form == LoadForm::Rb1x {
        s.tr909.params[0] = 0;
    }
    for t in &mut s.tb303 {
        for p in &mut t.patterns {
            p.shuffle = (p.shuffle != 0) as u8;
            for st in &mut p.steps {
                if st.note > 12 && st.up == 0 {
                    st.note -= 12;
                    st.up = 1;
                }
            }
        }
    }
    for (d, p) in s
        .tr808
        .patterns
        .iter_mut()
        .map(|p| (8, p))
        .chain(s.tr909.patterns.iter_mut().map(|p| (9, p)))
    {
        p.shuffle = (p.shuffle != 0) as u8;
        for st in &mut p.steps {
            for (c, x) in st.iter_mut().enumerate() {
                if d == 9 && c > 0 {
                    *x = (*x).min(5);
                }
            }
        }
    }
    Device::ALL.iter().map(|&d| s.device_payload(d)).collect()
}

fn facts_of(parsed: &Parsed, song: &EngineSong) -> SongFacts {
    let mut f = match parsed {
        Parsed::Rbs(s) => SongFacts::of_loaded(s, song),
        Parsed::Rb1x(s) => SongFacts::of_1x(s, song),
    };
    f.rb1x = false;
    f.version = String::new();
    f
}

/// One song's round trip; `Ok` with whether it was rendered.
fn round_trip(path: &Path, v: &Validator, r: Option<&mut Renderer>) -> Result<(), String> {
    let orig = read_song(path).map_err(|e| format!("read: {}", e.1))?;
    let text = songjson::to_json(path).map_err(|e| format!("to-json: {}", e.1))?;
    v.song(&text).map_err(|e| format!("schema: {e}"))?;
    let song =
        songjson::from_json(&text, "doc", None).map_err(|e| format!("from-json: {}", e.1))?;
    let bytes = song.write().map_err(|e| format!("write: {e}"))?;
    let back = rbs::Song::parse(&bytes).map_err(|e| format!("re-read: {e}"))?;
    assert_eq!(back.head.version(), "4.2");
    let engine = orb_engine::load::convert(&back).map_err(|e| format!("load: {e}"))?;
    if engine.globals != orig.song.globals {
        return Err(format!(
            "globals {:?} != {:?}",
            engine.globals, orig.song.globals
        ));
    }
    let (a, b) = (blocks(&orig.song), blocks(&engine));
    if let Some(d) = (0..9).find(|&d| a[d] != b[d]) {
        return Err(format!("device {:?} differs", Device::ALL[d]));
    }
    if lists(&orig.song) != lists(&engine) {
        return Err("the tracks differ".into());
    }
    if engine.mod_name != orig.song.mod_name {
        return Err("the mod differs".into());
    }
    let f0 = facts_of(&orig.parsed, &orig.song);
    let f1 = facts_of(&Parsed::Rbs(Box::new(back)), &engine);
    if f0 != f1 {
        return Err(format!("orb info differs: {f0:?} != {f1:?}"));
    }
    if let Some(r) = r {
        let render = |r: &mut Renderer, s: &EngineSong| {
            let mut s = s.clone();
            // the comparison is of the two songs; the built-in kit plays both
            s.mod_name = "Standard ReBirth".into();
            r.render("song", &s, 9088).map_err(|e| e.1)
        };
        let x = render(r, &orig.song)?;
        let y = render(r, &engine)?;
        if x != y {
            let i = x.iter().zip(&y).position(|(a, b)| a != b);
            return Err(format!(
                "the renders differ: {} and {} samples, first at {i:?}",
                x.len(),
                y.len()
            ));
        }
    }
    Ok(())
}

fn songs_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            songs_under(&p, out);
        } else if p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(".rbs"))
        {
            out.push(p);
        }
    }
}

/// Runs [`round_trip`] over `songs` on all cores; returns the failures and the counts.
fn run_all(songs: &[PathBuf], render: bool) -> (Vec<String>, BTreeMap<String, usize>) {
    let v = Validator::new();
    let next = Mutex::new(0usize);
    let out = Mutex::new((Vec::new(), BTreeMap::new()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut r = Renderer::new(ModOpts::default());
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    let Some(p) = songs.get(i) else { break };
                    let data = std::fs::read(p).unwrap();
                    let kind = if data.starts_with(b"MThd") {
                        "1.x"
                    } else if data.starts_with(b"CAT ") {
                        "4.x"
                    } else {
                        "other"
                    };
                    let res = if kind == "other" || read_song(p).is_err() {
                        // a file no orb command reads (no song): not a round trip
                        Err(None)
                    } else {
                        round_trip(p, &v, render.then_some(&mut r)).map_err(Some)
                    };
                    let mut o = out.lock().unwrap();
                    let key = match &res {
                        Ok(()) => format!("{kind} equal"),
                        Err(None) => "not a song orb reads".to_string(),
                        Err(Some(_)) => format!("{kind} FAIL"),
                    };
                    *o.1.entry(key).or_insert(0) += 1;
                    if let Err(Some(e)) = res {
                        o.0.push(format!("{}: {e}", p.display()));
                    }
                }
            });
        }
    });
    out.into_inner().unwrap()
}

#[test]
fn every_corpus_song_round_trips() {
    let mut songs = Vec::new();
    songs_under(&root().join("tests/songs"), &mut songs);
    // the songs of the corpus manifest are all among them
    let m: Value =
        serde_json::from_slice(&std::fs::read(root().join("tests/refs/manifest.json")).unwrap())
            .unwrap();
    for set in m.as_object().unwrap().values() {
        for e in set.as_object().unwrap().values() {
            if let Some(s) = e.get("song").and_then(Value::as_str) {
                let p = root().join(s);
                assert!(songs.iter().any(|x| x == &p), "{s}");
            }
        }
    }
    let (fails, counts) = run_all(&songs, true);
    println!("tests/songs: {counts:?}");
    assert!(fails.is_empty(), "{}", fails.join("\n"));
    assert_eq!(counts.get("4.x equal"), Some(&songs.len()));
}

#[test]
fn thirdparty() {
    let Some(dir) = orb_testkit::thirdparty_songs() else {
        return;
    };
    let mut songs = Vec::new();
    songs_under(&dir, &mut songs);
    let (fails, counts) = run_all(&songs, true);
    println!("{}: {} files: {counts:?}", dir.display(), songs.len());
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

#[test]
fn the_schemas_are_what_the_tool_writes() {
    let o = python::python()
        .arg(root().join("tools/song_schema.py"))
        .arg("--check")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn the_default_song_is_the_engines_new_song() {
    let d = rbs::json::default_song();
    let e = orb_engine::load::convert(&d).unwrap();
    assert_eq!(e.tb303[0].params, orb_engine::tb303::DEFAULT_PARAMS);
    assert_eq!(e.tb303[1].params, orb_engine::tb303::DEFAULT_PARAMS);
    assert_eq!(e.tr808.params, orb_engine::tr808::DEFAULT_PARAMS);
    assert_eq!(e.tr909.params, orb_engine::tr909::DEFAULT_PARAMS);
    assert_eq!(e.delay.params, orb_engine::delay::DEFAULTS);
    assert_eq!(e.dist.params, orb_engine::dist::DEFAULTS);
    assert_eq!(e.pcf.params, orb_engine::pcf::DEFAULTS);
    assert_eq!(e.comp.params, orb_engine::comp::DEFAULTS);
    let m = orb_engine::frame::MixerParams::from(&e.mixer);
    assert_eq!(m, orb_engine::frame::MixerParams::default());
    // the globals ctor sub_10018AC0 (docs/initial_investigation.md): tempo 120000, loop end
    // 768, shuffle 64, the rest 0
    let g = &e.globals;
    assert_eq!(
        (g.tempo, g.loop_start, g.loop_end, g.shuffle),
        (120_000, 0, 768, 64)
    );
    assert_eq!((g.song_mode, g.loop_on, g.vintage), (0, 0, 0));
}

#[test]
fn the_track_ranges_are_the_loads() {
    for t in 0..9u8 {
        for c in 0..=255u8 {
            assert_eq!(
                rbs::json::track_range(t as usize, c),
                orb_engine::load::control_range(t, c),
                "track {t} controller {c}"
            );
        }
    }
}

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn shipped(name: &str) -> PathBuf {
    root().join("tests/songs/shipped").join(name)
}

#[test]
fn the_commands_convert_and_merge() {
    let d = tmp();
    let song = shipped("Fast Forward.rbs");
    // to-json to stdout and to a file give the same text
    let o = orb().arg("to-json").arg(&song).output().unwrap();
    assert!(o.status.success());
    let json = d.path().join("ff.json");
    assert!(
        orb()
            .arg("to-json")
            .arg(&song)
            .arg("-o")
            .arg(&json)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(std::fs::read(&json).unwrap(), o.stdout);
    // from-json writes a 4.2 song
    let out = d.path().join("ff.rbs");
    assert!(
        orb()
            .args(["from-json"])
            .arg(&json)
            .arg("-o")
            .arg(&out)
            .status()
            .unwrap()
            .success()
    );
    let back = rbs::Song::parse(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(back.head.version(), "4.2");
    // --check writes nothing
    let o = orb()
        .args(["from-json", "--check"])
        .arg(&json)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // a pattern set merges into another song: only B1 of the first 303 and the tempo change
    let set = d.path().join("set.json");
    std::fs::write(
        &set,
        format!(
            "{{\"$schema\": \"{}\",\n \"global\": {{\"tempo\": 133.25}},\n \"patterns\": \
             {{\"303-1\": {{\"B1\": {{\"length\": 4, \"steps\": [\"C!\", \"D#~\", \".\", \
             \"G^\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \".\", \
             \".\", \".\"]}}}}}}}}",
            rbs::json::SONG_SCHEMA
        ),
    )
    .unwrap();
    let base = shipped("Calm.rbs");
    let merged = d.path().join("merged.rbs");
    let o = orb()
        .arg("from-json")
        .arg(&set)
        .arg("--merge-onto")
        .arg(&base)
        .arg("-o")
        .arg(&merged)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let m = rbs::Song::parse(&std::fs::read(&merged).unwrap()).unwrap();
    let mut want = songjson::engine_view(&read_song(&base).unwrap());
    want.glob.tempo = 133_250;
    let p = &mut want.tb303[0].patterns[8];
    *p = rbs::json::empty_303();
    p.length = 4;
    for (i, t) in ["C!", "D#~", ".", "G^"].iter().enumerate() {
        p.steps[i] = rbs::json::parse_step(t).unwrap();
    }
    let reparse = |s: &rbs::Song| rbs::Song::parse(&s.write().unwrap()).unwrap();
    assert_eq!(m, reparse(&want));
    // without --merge-onto the rest is the default new song
    let alone = d.path().join("alone.rbs");
    assert!(
        orb()
            .arg("from-json")
            .arg(&set)
            .arg("-o")
            .arg(&alone)
            .status()
            .unwrap()
            .success()
    );
    let a = rbs::Song::parse(&std::fs::read(&alone).unwrap()).unwrap();
    let mut want = rbs::json::default_song();
    want.glob.tempo = 133_250;
    want.tb303[0].patterns[8] = m.tb303[0].patterns[8].clone();
    assert_eq!(a, reparse(&want));
    // and it renders
    let o = orb()
        .arg("render")
        .arg(&alone)
        .arg("-o")
        .arg(d.path().join("a.wav"))
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_refusal_names_the_path_and_writes_nothing() {
    let d = tmp();
    let doc = d.path().join("bad.json");
    let mut steps = vec!["\".\""; 16];
    steps[5] = "\"H\"";
    std::fs::write(
        &doc,
        format!(
            "{{\"$schema\": \"{}\", \"patterns\": {{\"303-1\": {{\"A3\": {{\"steps\": [{}]}}}}}}}}",
            rbs::json::SONG_SCHEMA,
            steps.join(", ")
        ),
    )
    .unwrap();
    let out = d.path().join("bad.rbs");
    for check in [false, true] {
        let mut c = orb();
        c.arg("from-json").arg(&doc);
        if check {
            c.arg("--check");
        } else {
            c.arg("-o").arg(&out);
        }
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(1));
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.contains("/patterns/303-1/A3/steps/5: \"H\": \"H\" is not a note"),
            "{err}"
        );
        assert!(!out.exists());
    }
    // a document that is no song
    std::fs::write(&doc, "{\"tempo\": 120}").unwrap();
    let o = orb()
        .arg("from-json")
        .arg("--check")
        .arg(&doc)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no \"$schema\""));
    // -o or --check is needed
    let o = orb().arg("from-json").arg(&doc).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
}

/// The first ```json block after the heading "9. A worked example" of docs/song_json.md.
fn worked_example() -> String {
    let doc = std::fs::read_to_string(root().join("docs/song_json.md")).unwrap();
    let at = doc
        .find("\n9. A worked example\n")
        .expect("the example's heading");
    let rest = &doc[at..];
    let start = rest.find("```json\n").unwrap() + 8;
    let end = start + rest[start..].find("```").unwrap();
    rest[start..end].to_string()
}

#[test]
fn the_worked_example_converts_and_renders() {
    let d = tmp();
    let text = worked_example();
    Validator::new().song(&text).unwrap();
    assert_eq!(pattern_mode_values(&text, false), Vec::<String>::new());
    // the check finds the trap: a compressor and a level given only at the top of a song
    let mut trap = pattern_mode_values(
        r#"{"global": {"mode": "song"}, "devices": {"808": {"bass_level": 1}},
            "mixer": {"master": 90, "comp": "master",
                      "channels": {"808": {"enabled": false, "level": 3}}}}"#,
        false,
    );
    trap.sort();
    assert_eq!(
        trap,
        ["/devices", "/mixer/channels/808/level", "/mixer/comp"]
    );
    let doc = d.path().join("example.json");
    std::fs::write(&doc, &text).unwrap();
    let song = d.path().join("example.rbs");
    let o = orb()
        .arg("from-json")
        .arg(&doc)
        .arg("-o")
        .arg(&song)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let wav = d.path().join("example.wav");
    let o = orb()
        .arg("render")
        .arg(&song)
        .arg("-o")
        .arg(&wav)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // it is not silence
    let pcm = std::fs::read(&wav).unwrap();
    assert!(
        pcm[44..]
            .chunks(2)
            .any(|s| i16::from_le_bytes([s[0], s[1]]).abs() > 1000)
    );
    // and to-json gives back what the example says, every value the example omits aside
    let back = String::from_utf8(orb().arg("to-json").arg(&song).output().unwrap().stdout).unwrap();
    let a = rbs::json::song_from_json(&text, &rbs::json::default_song()).unwrap();
    let b = rbs::json::song_from_json(&back, &rbs::json::default_song()).unwrap();
    assert_eq!(a, b);
}

#[test]
fn a_clipboard_document_validates() {
    let v = Validator::new();
    let mut p = rbs::json::empty_303();
    p.steps[0] = rbs::json::parse_step("C#^!~").unwrap();
    let t = rbs::json::clipboard_text("303", &rbs::json::Pattern::Tb303(p)).unwrap();
    v.pattern(&t).unwrap();
    // each mark at most once, in any order, as the reader takes them
    assert!(v.pattern(&t.replace("C#^!~", "C#~!v^")).is_ok());
    for bad in ["C#!!", "C#^^", "C#~v~", "H", "C#x"] {
        assert!(v.pattern(&t.replace("C#^!~", bad)).is_err(), "{bad}");
        assert!(rbs::json::parse_step(bad).is_err(), "{bad}");
    }
    let mut p = rbs::json::empty_drum();
    p.steps[0] = [77, 1, 2, 3, 4, 5, 6, 0, 0, 0, 0, 0];
    let t = rbs::json::clipboard_text("909", &rbs::json::Pattern::Drum(rbs::DrumKind::Tr909, p))
        .unwrap();
    v.pattern(&t).unwrap();
    assert!(v.pattern(&t.replace("\"909\"", "\"808\"")).is_err());
}

fn out(args: &[&str]) -> (Option<i32>, String, String) {
    let o = orb().args(args).output().unwrap();
    (
        o.status.code(),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

/// `orb help` is clap's help for a command and prints a guide by its name, as `git help`.
#[test]
fn orb_help_prints_the_commands_and_the_guide() {
    assert_eq!(out(&["help"]), out(&["--help"]));
    assert_eq!(out(&["help"]).0, Some(0));
    for cmd in [
        &["render"][..],
        &["to-json"],
        &["from-json"],
        &["mod", "pack"],
        &["help"],
    ] {
        let mut with = cmd.to_vec();
        with.push("--help");
        let mut via = vec!["help"];
        via.extend_from_slice(cmd);
        assert_eq!(out(&via), out(&with), "{cmd:?}");
    }
    // the top level's list still ends with help, as clap's own help subcommand wrote it
    let top = out(&["--help"]).1;
    assert!(
        top.contains("\n  help       Print this message or the help of the given subcommand(s)\n"),
        "{top}"
    );
    // each guide is its document as it is, and the top level's help lists it
    for (guide, file) in GUIDES {
        let (code, text, _) = out(&["help", guide]);
        assert_eq!(code, Some(0));
        let doc = std::fs::read_to_string(root().join("docs").join(file)).unwrap();
        assert_eq!(text, doc);
        assert!(top.contains(&format!("\n  orb help {guide}   ")), "{top}");
    }
    // an unknown topic lists the guides
    let (code, _, err) = out(&["help", "nope"]);
    assert_eq!(code, Some(2));
    assert!(
        err.contains("no command or guide 'nope'")
            && err.contains("song-json")
            && err.contains("composing"),
        "{err}"
    );
    // to-json's and from-json's help end with the guide
    for cmd in ["to-json", "from-json"] {
        let h = out(&[cmd, "--help"]).1;
        assert_eq!(
            h.trim_end().lines().last(),
            Some("The format: orb help song-json"),
            "{h}"
        );
    }
}

/// The guides `orb help GUIDE` prints and their documents under docs/.
const GUIDES: [(&str, &str); 2] = [("song-json", "song_json.md"), ("composing", "composing.md")];

/// The guides read as plain text in a terminal and stand alone, for a user of the installed
/// app: short lines, no references to the repository or its tools (the schema URLs are the one
/// link).
#[test]
fn the_guides_are_self_contained() {
    for (_, file) in GUIDES {
        let doc = std::fs::read_to_string(root().join("docs").join(file)).unwrap();
        for (i, l) in doc.lines().enumerate() {
            assert!(
                l.chars().count() < 100,
                "{file} line {}: {} columns",
                i + 1,
                l.chars().count()
            );
            let l2 = l.replace("https://pingw33n.github.io/OpenRB-338/schema/", "");
            for bad in [
                "task-", "crates/", "docs/", "tools/", "target/", ".rs", "cargo", "MCP", "0x",
                "OB-", "http", "<", "|",
            ] {
                assert!(!l2.contains(bad), "{file} line {}: {bad:?} in {l:?}", i + 1);
            }
        }
    }
}

/// The values of a song-mode example that only pattern mode plays: anything under "devices" or
/// "effects", and under "mixer" anything but "master" and the channel switches ("enabled"). A
/// song plays its tracks' values instead (docs/song_json.md 2.4 to 2.6), so such a value in an
/// example is the trap the guides warn about. An example merged onto a song-mode song counts as
/// song mode; one whose "info" text says "pattern mode only" is exempt.
fn pattern_mode_values(text: &str, merged_onto_song: bool) -> Vec<String> {
    let v: Value = serde_json::from_str(text).unwrap();
    let song_mode = merged_onto_song || v["global"]["mode"] == "song";
    let exempt = v["info"]["text"]
        .as_str()
        .is_some_and(|t| t.contains("pattern mode only"));
    if !song_mode || exempt {
        return Vec::new();
    }
    let mut out = Vec::new();
    for key in ["devices", "effects"] {
        if v.get(key).is_some() {
            out.push(format!("/{key}"));
        }
    }
    if let Some(m) = v.get("mixer").and_then(Value::as_object) {
        for (k, x) in m {
            match k.as_str() {
                "master" => {}
                "channels" => {
                    for (c, ch) in x.as_object().unwrap() {
                        for f in ch.as_object().unwrap().keys() {
                            if f != "enabled" {
                                out.push(format!("/mixer/channels/{c}/{f}"));
                            }
                        }
                    }
                }
                _ => out.push(format!("/mixer/{k}")),
            }
        }
    }
    out
}

/// The 16-bit samples of a rendered WAV, after its 44-byte header.
fn pcm(wav: &Path) -> Vec<i16> {
    std::fs::read(wav).unwrap()[44..]
        .chunks(2)
        .map(|s| i16::from_le_bytes([s[0], s[1]]))
        .collect()
}

/// orb from-json and orb render of a document; the samples.
fn render_doc(dir: &Path, name: &str, text: &str, range: Option<&str>) -> Vec<i16> {
    let doc = dir.join(format!("{name}.json"));
    let song = dir.join(format!("{name}.rbs"));
    let wav = dir.join(format!("{name}.wav"));
    std::fs::write(&doc, text).unwrap();
    let o = orb()
        .arg("from-json")
        .arg(&doc)
        .arg("-o")
        .arg(&song)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mut c = orb();
    c.arg("render").arg(&song).arg("-o").arg(&wav);
    if let Some(r) = range {
        c.arg("--range").arg(r);
    }
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    pcm(&wav)
}

/// What docs/song_json.md section 4 says of a slide on the last step: it ties over the bar
/// line into the next step that plays, the pattern's repeat or the next pattern, so the gate
/// stays open through the end of step 16 (the 303's note-off is skipped while the slide flag is
/// set). Measured: the RMS of the last quarter of step 16 at 120 BPM, about 137 without the
/// slide and 1039 with it.
#[test]
fn a_slide_on_the_last_step_ties_over_the_bar_line() {
    let d = tmp();
    let tail_rms = |last: &str, changed: bool| -> f64 {
        let steps: Vec<String> = std::iter::once("\"C\"".to_string())
            .chain(std::iter::repeat_n("\".\"".to_string(), 14))
            .chain(std::iter::once(format!("\"{last}\"")))
            .collect();
        let steps = steps.join(", ");
        let change = if changed {
            r#", "2.1": {"pattern": "A2"}"#
        } else {
            ""
        };
        let text = format!(
            r#"{{"$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
                "global": {{"mode": "song", "tempo": 120,
                            "loop": {{"on": true, "start": "1.1", "end": "3.1"}}}},
                "patterns": {{"303-1": {{"A1": {{"steps": [{steps}]}},
                                         "A2": {{"steps": [{steps}]}}}}}},
                "song": {{"303-1": {{"1.1": {{"enabled": true, "pattern": "A1"}}{change}}},
                          "303-2": {{"1.1": {{"enabled": false}}}},
                          "808": {{"1.1": {{"enabled": false}}}},
                          "909": {{"1.1": {{"enabled": false}}}}}}}}"#
        );
        let suffix = if changed { "_change" } else { "" };
        let name = format!("slide{}{suffix}", last.replace('~', "s"));
        let s = render_doc(d.path(), &name, &text, None);
        // a 16th is 5512.5 frames at 120 BPM: the last quarter of step 16 of bar 1
        let (a, b) = (2 * (15.75 * 5512.5) as usize, 2 * (16.0 * 5512.5) as usize);
        let x = &s[a..b];
        (x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / x.len() as f64).sqrt()
    };
    for changed in [false, true] {
        let (plain, slide) = (tail_rms("G", changed), tail_rms("G~", changed));
        assert!(slide > 4.0 * plain, "change {changed}: {plain} {slide}");
    }
}

/// A one-bar song-mode document at 120 BPM: `patterns` and the `song` tracks given, every
/// machine not named there switched off.
fn one_bar(patterns: &str, tracks: &str) -> String {
    let mut off = String::new();
    for m in ["303-1", "303-2", "808", "909"] {
        if !tracks.contains(&format!("\"{m}\":")) {
            off.push_str(&format!(r#", "{m}": {{"1.1": {{"enabled": false}}}}"#));
        }
    }
    format!(
        r#"{{"$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
            "global": {{"mode": "song", "tempo": 120,
                        "loop": {{"on": true, "start": "1.1", "end": "2.1"}}}},
            "patterns": {{{patterns}}},
            "song": {{{tracks}{off}}}}}"#
    )
}

fn peak_db(s: &[i16]) -> f64 {
    let p = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
    20.0 * (p as f64 / 32768.0).log10()
}

/// What the guides say of the levels: a channel's level is 0.37 dB a step everywhere (27
/// steps are 10 dB), a drum instrument's level is squared (halving it takes 12 dB off).
/// Measured on one 808 kick.
#[test]
fn the_level_steps_are_as_the_guides_say() {
    let d = tmp();
    let kick = |name: &str, channel: u8, bass: u8| -> f64 {
        let text = one_bar(
            r#""808": {"A1": {"lanes": {"bd": "x... .... .... ...."}}}"#,
            &format!(
                r#""mixer": {{"1.1": {{"808.level": {channel}}}}},
                   "808": {{"1.1": {{"enabled": true, "pattern": "A1", "bass_level": {bass}}}}}"#
            ),
        );
        peak_db(&render_doc(d.path(), name, &text, None))
    };
    let at = kick("k100", 100, 100);
    let steps = at - kick("k73", 73, 100);
    assert!(
        (steps - 27.0 * 0.37).abs() < 0.2,
        "27 channel steps: {steps} dB"
    );
    let low = at - kick("k37", 37, 100);
    assert!(
        (low - 63.0 * 0.37).abs() < 0.3,
        "63 channel steps: {low} dB"
    );
    let half = at - kick("b50", 100, 50);
    assert!((half - 12.04).abs() < 0.2, "bass_level halved: {half} dB");
}

/// What docs/song_json.md sections 2.4 and 6 say of a level change on a bar line: written at
/// "2.1" it is still on its way through the first note of bar 2 (the mixer reads its settings
/// every 16 blocks and glides to them), written a 16th earlier ("1.16") it is in place.
#[test]
fn a_level_change_on_a_bar_line_arrives_late() {
    let d = tmp();
    let song = |name: &str, change: Option<&str>| -> Vec<i16> {
        let (first, second) = match change {
            Some(at) => (112, format!(r#", "{at}": {{"303-1.level": 97}}"#)),
            None => (97, String::new()),
        };
        let text = one_bar(
            r#""303-1": {"A1": {"steps": ["C", ".", "C", ".", "C", ".", "C", ".",
                                         "C", ".", "C", ".", "C", ".", "C", "."]}}"#,
            &format!(
                r#""mixer": {{"1.1": {{"303-1.level": {first}}}{second}}},
                   "303-1": {{"1.1": {{"enabled": true, "pattern": "A1"}}}}"#
            ),
        )
        .replace(r#""end": "2.1""#, r#""end": "3.1""#);
        render_doc(d.path(), name, &text, None)
    };
    let reference = song("lv_ref", None);
    // the first 16th of bar 2 (88200 frames at 120 BPM): its RMS against the reference's
    let first = |s: &[i16]| {
        let x = &s[2 * 88200..2 * (88200 + 5512)];
        (x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / x.len() as f64).sqrt()
    };
    let late = 20.0 * (first(&song("lv_bar", Some("2.1"))) / first(&reference)).log10();
    let early = 20.0 * (first(&song("lv_16th", Some("1.16"))) / first(&reference)).log10();
    assert!(
        late > 1.0,
        "at 2.1 the first note is {late:.2} dB above the new level"
    );
    assert!(
        early.abs() < 0.05,
        "at 1.16 the first note is {early:.2} dB off"
    );
}

/// What docs/song_json.md section 4 says of a slide into a rest: the rest plays tied, exactly
/// as its note without the "." would, so "A~" then ".A" renders as "A~" then "A".
#[test]
fn a_slide_into_a_rest_plays_the_rest_tied() {
    let d = tmp();
    let line = |name: &str, first: &str, second: &str| -> Vec<i16> {
        let mut steps = vec![format!("\"{first}\""), format!("\"{second}\"")];
        steps.extend(std::iter::repeat_n("\".\"".to_string(), 14));
        let text = one_bar(
            &format!(r#""303-1": {{"A1": {{"steps": [{}]}}}}"#, steps.join(", ")),
            r#""303-1": {"1.1": {"enabled": true, "pattern": "A1"}}"#,
        );
        render_doc(d.path(), name, &text, None)
    };
    assert_eq!(line("tie_rest", "A~", ".A"), line("tie_note", "A~", "A"));
    // without the slide the rest is silent: the note ends in step 1
    let plain = line("plain", "A", ".A");
    let step2 = 2 * 5512..2 * 11025;
    let tied = line("tie_rest2", "A~", ".A");
    let rms =
        |s: &[i16]| (s.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / s.len() as f64).sqrt();
    assert!(rms(&tied[step2.clone()]) > 10.0 * rms(&plain[step2]));
}

/// The JSON examples of docs/composing.md, in order, each with whether the text before it
/// merges it onto the first example's song (`--merge-onto first.rbs`).
fn composing_examples() -> Vec<(String, bool)> {
    let doc = std::fs::read_to_string(root().join("docs/composing.md")).unwrap();
    let mut out = Vec::new();
    let mut rest = doc.as_str();
    while let Some(at) = rest.find("```json\n") {
        let before = &rest[..at];
        let start = at + 8;
        let end = start + rest[start..].find("```").unwrap();
        out.push((
            rest[start..end].to_string(),
            before.contains("--merge-onto first.rbs"),
        ));
        rest = &rest[end + 3..];
    }
    out
}

/// Every example of `orb help composing` is a valid document that converts (alone, or merged
/// onto the first example's song where the guide says so) and renders, not silent and not
/// clipping.
#[test]
fn the_composing_examples_convert_and_render() {
    let d = tmp();
    let v = Validator::new();
    let examples = composing_examples();
    assert!(examples.len() >= 6, "{}", examples.len());
    assert!(!examples[0].1, "the first example stands alone");
    let first = d.path().join("first.rbs");
    for (i, (text, merge)) in examples.iter().enumerate() {
        v.song(text)
            .unwrap_or_else(|e| panic!("example {}: {e}", i + 1));
        assert_eq!(
            pattern_mode_values(text, *merge),
            Vec::<String>::new(),
            "example {}",
            i + 1
        );
        let doc = d.path().join(format!("x{i}.json"));
        std::fs::write(&doc, text).unwrap();
        let song = if i == 0 {
            first.clone()
        } else {
            d.path().join(format!("x{i}.rbs"))
        };
        let mut c = orb();
        c.arg("from-json").arg(&doc).arg("-o").arg(&song);
        if *merge {
            c.arg("--merge-onto").arg(&first);
        }
        let o = c.output().unwrap();
        assert!(
            o.status.success(),
            "example {}: {}",
            i + 1,
            String::from_utf8_lossy(&o.stderr)
        );
        let wav = d.path().join(format!("x{i}.wav"));
        let o = orb()
            .arg("render")
            .arg(&song)
            .arg("-o")
            .arg(&wav)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "example {}: {}",
            i + 1,
            String::from_utf8_lossy(&o.stderr)
        );
        let pcm = std::fs::read(&wav).unwrap();
        let peak = pcm[44..]
            .chunks(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
            .max()
            .unwrap();
        assert!(peak > 1000, "example {}: silent (peak {peak})", i + 1);
        assert!(peak < 32767, "example {}: clips", i + 1);
    }
    // `orb levels` on the renders: one line per bar of the first example (16 bars at 126 BPM),
    // none clipping and none silent; and every bar of a silent song marked silent
    let run_with = |wav: &Path, tempo: &str, more: &[&str]| -> Vec<String> {
        let o = orb()
            .arg("levels")
            .arg(wav)
            .args(["--tempo", tempo])
            .args(more)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    };
    let run = |wav: &Path, tempo: &str| run_with(wav, tempo, &[]);
    // what section 1 says of --range: a range from the loop's start is the full render's
    // start, a range from a later bar starts from a fresh engine and differs
    let full = pcm(&d.path().join("x0.wav"));
    let first_text = &examples[0].0;
    let r0 = render_doc(d.path(), "r0", first_text, Some("0:4"));
    assert_eq!(r0[..], full[..r0.len()]);
    let r8 = render_doc(d.path(), "r8", first_text, Some("8:12"));
    let at = 2 * (8.0 * 44100.0 * 240.0 / 126.0_f64).round() as usize;
    assert_ne!(r8[..], full[at..at + r8.len()]);
    let bars = run(&d.path().join("x0.wav"), "126");
    assert_eq!(bars.len(), 16, "{bars:?}");
    for (i, l) in bars.iter().enumerate() {
        assert!(l.starts_with(&format!("bar {:4}  peak ", i + 1)), "{l}");
        assert!(!l.contains("CLIPS") && !l.contains("silent"), "{l}");
    }
    let doc = d.path().join("silent.json");
    std::fs::write(
        &doc,
        r#"{"$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
            "global": {"mode": "song", "tempo": 100,
                       "loop": {"on": true, "start": "1.1", "end": "5.1"}}}"#,
    )
    .unwrap();
    let song = d.path().join("silent.rbs");
    let wav = d.path().join("silent.wav");
    assert!(
        orb()
            .args([
                "from-json".as_ref(),
                doc.as_os_str(),
                "-o".as_ref(),
                song.as_os_str()
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        orb()
            .args([
                "render".as_ref(),
                song.as_os_str(),
                "-o".as_ref(),
                wav.as_os_str()
            ])
            .status()
            .unwrap()
            .success()
    );
    let bars = run(&wav, "100");
    assert_eq!(bars.len(), 4, "{bars:?}");
    assert!(bars.iter().all(|l| l.ends_with("  silent")), "{bars:?}");
    // the bar before an entry reads silent, though the entry's first hit starts in its last
    // frames (the 64-frame blocks)
    let text = one_bar(
        r#""808": {"A1": {"lanes": {"bd": "x... .... .... ...."}}}"#,
        r#""808": {"1.1": {"enabled": false, "pattern": "A1"}, "2.1": {"enabled": true}}"#,
    )
    .replace(r#""end": "2.1""#, r#""end": "3.1""#);
    render_doc(d.path(), "entry", &text, None);
    let bars = run(&d.path().join("entry.wav"), "120");
    assert_eq!(bars.len(), 2, "{bars:?}");
    assert!(
        bars[0].ends_with("  silent") && !bars[1].contains("silent"),
        "{bars:?}"
    );
    // the acid line alone (--solo 303-2): its cutoff rises over bars 9 to 13, so "bright" rises
    // while the RMS stays within 1 dB, as section 10 says
    let o = orb()
        .arg("levels")
        .arg(&first)
        .args(["--solo", "303-2"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let solo: Vec<String> = String::from_utf8(o.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let field = |l: &str, name: &str| -> f64 {
        let at = l.find(name).unwrap() + name.len();
        l[at..].split_whitespace().next().unwrap().parse().unwrap()
    };
    // "steps": 16 values a bar; on the held-note example (the PCF's stabs on a held note) the
    // 16ths of a bar spread over more than 10 dB, as section 10 shows
    let held = examples
        .iter()
        .position(|e| e.0.contains("Held Note"))
        .unwrap();
    let rows = run_with(&d.path().join(format!("x{held}.wav")), "120", &["--steps"]);
    assert_eq!(rows.len(), 4, "{rows:?}");
    for r in &rows {
        let v: Vec<f64> = r
            .split("steps")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        assert_eq!(v.len(), 16, "{r}");
        let (lo, hi) = v
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        assert!(hi - lo > 10.0, "{r}");
    }
    let (b9, b13) = (&solo[8], &solo[12]);
    assert!(
        solo[..8].iter().all(|l| l.ends_with("  silent")),
        "{solo:?}"
    );
    assert!(
        field(b13, "bright") > 2.0 * field(b9, "bright"),
        "{b9} {b13}"
    );
    assert!(
        (field(b13, "rms") - field(b9, "rms")).abs() < 1.0,
        "{b9} {b13}"
    );
}

/// `orb levels` on the first example of the guide: a song and its render measure the same, a
/// FLAC too; --range numbers bars as song positions; --solo is the other channels' switches
/// off in a merge document (the recipe the guide used to give); --sections and --json give the
/// same numbers; the refusals name the fix.
#[test]
fn orb_levels_measures_a_song_by_bar_section_and_machine() {
    let d = tmp();
    let p = |n: &str| d.path().join(n);
    let ok = |c: &mut Command| -> String {
        let o = c.output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let first = p("first.rbs");
    std::fs::write(p("first.json"), &composing_examples()[0].0).unwrap();
    ok(orb()
        .args(["from-json".as_ref(), p("first.json").as_os_str()])
        .arg("-o")
        .arg(&first));
    for ext in ["wav", "flac"] {
        ok(orb()
            .arg("render")
            .arg(&first)
            .arg("-o")
            .arg(p(&format!("first.{ext}"))));
    }
    let song = ok(orb().arg("levels").arg(&first));
    assert_eq!(song.lines().count(), 16);
    for ext in ["wav", "flac"] {
        let file = ok(orb()
            .arg("levels")
            .arg(p(&format!("first.{ext}")))
            .args(["--tempo", "126"]));
        assert_eq!(file, song, "{ext}");
    }
    // a range renders from a fresh engine and numbers its bars as the song's positions
    let r = ok(orb().arg("levels").arg(&first).args(["--range", "8:10"]));
    let bars: Vec<&str> = r.lines().map(|l| &l[..8]).collect();
    assert_eq!(bars, ["bar    9", "bar   10"], "{r}");
    // the steps: 16 values a bar
    let s = ok(orb().arg("levels").arg(&first).arg("--steps"));
    assert!(
        s.lines()
            .all(|l| l.split("steps").nth(1).unwrap().split_whitespace().count() >= 16)
    );
    // --solo equals the recipe: the other channels' switches off in a merge document
    std::fs::write(
        p("solo.json"),
        r#"{"$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
            "mixer": {"channels": {"303-1": {"enabled": false}, "808": {"enabled": false},
                                   "909": {"enabled": false}}}}"#,
    )
    .unwrap();
    ok(orb()
        .args([
            "from-json".as_ref(),
            p("solo.json").as_os_str(),
            "--merge-onto".as_ref(),
        ])
        .arg(&first)
        .arg("-o")
        .arg(p("solo.rbs")));
    let recipe = ok(orb().arg("levels").arg(p("solo.rbs")));
    let solo = ok(orb().arg("levels").arg(&first).args(["--solo", "303-2"]));
    assert_eq!(solo, recipe);
    assert_ne!(solo, song);
    // sections: both ends count, one line each
    let sec = ok(orb()
        .arg("levels")
        .arg(&first)
        .args(["--sections", "1:8,9:16"]));
    let heads: Vec<&str> = sec
        .lines()
        .map(|l| l.split("  peak").next().unwrap())
        .collect();
    assert_eq!(heads, ["bars 1-8", "bars 9-16"], "{sec}");
    // JSON: the same peak as the text, null for silence
    let js: Value = serde_json::from_str(&ok(orb()
        .arg("levels")
        .arg(&first)
        .args(["--solo", "303-2", "--json", "--steps"])))
    .unwrap();
    let bars = js["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 16);
    assert_eq!(bars[0]["bar"], 1);
    assert!(bars[0]["peak_db"].is_null() && bars[0]["mark"] == "silent");
    assert_eq!(bars[0]["steps_db"].as_array().unwrap().len(), 16);
    assert!(
        (bars[8]["peak_db"].as_f64().unwrap() + 8.9).abs() < 0.05,
        "{}",
        bars[8]
    );
    assert!(bars[8]["mark"].is_null());
    // a WAV of another rate is refused; WAVE_FORMAT_EXTENSIBLE 16-bit stereo PCM reads the same
    let wav = std::fs::read(p("first.wav")).unwrap();
    let mut rate48 = wav.clone();
    rate48[24..28].copy_from_slice(&48000u32.to_le_bytes());
    std::fs::write(p("r48.wav"), &rate48).unwrap();
    let mut ext = wav[..12].to_vec();
    ext.extend_from_slice(b"fmt ");
    ext.extend_from_slice(&40u32.to_le_bytes());
    ext.extend_from_slice(&0xFFFEu16.to_le_bytes());
    ext.extend_from_slice(&wav[22..36]); // channels, rate, byte rate, block align, bits
    ext.extend_from_slice(&22u16.to_le_bytes());
    ext.extend_from_slice(&16u16.to_le_bytes());
    ext.extend_from_slice(&3u32.to_le_bytes());
    ext.extend_from_slice(&1u16.to_le_bytes()); // the PCM subformat
    ext.extend_from_slice(&[0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    ext.extend_from_slice(&wav[36..]);
    std::fs::write(p("ext.wav"), &ext).unwrap();
    let e = ok(orb()
        .arg("levels")
        .arg(p("ext.wav"))
        .args(["--tempo", "126"]));
    assert_eq!(e, song);
    // the refusals
    for (args, said) in [
        (vec!["r48.wav", "--tempo", "126"], "48000 Hz"),
        (vec!["first.rbs", "--tempo", "126"], "a song has its own"),
        (vec!["first.wav", "--tempo", "inf"], "1 to 1000"),
        (vec!["first.wav", "--tempo", "1e300"], "1 to 1000"),
        (vec!["first.wav", "--tempo", "0.5"], "1 to 1000"),
        (
            vec!["first.rbs", "--steps", "--sections", "1:4"],
            "cannot be combined",
        ),
        (vec!["first.wav"], "--tempo"),
        (
            vec!["first.wav", "--tempo", "126", "--solo", "808"],
            "give an .rbs",
        ),
        (vec!["first.rbs", "--solo", "808909"], "expected 303-1"),
        (vec!["first.rbs", "--sections", "0:3"], "count from 1"),
        (vec!["first.rbs", "--sections", "40:50"], "no such bars"),
    ] {
        let o = orb()
            .current_dir(d.path())
            .arg("levels")
            .args(&args)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains(said), "{args:?}: {err}");
    }
}
