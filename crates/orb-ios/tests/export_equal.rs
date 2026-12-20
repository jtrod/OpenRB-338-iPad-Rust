//! The iPad build's sound is the engine's own (spec, "The sound is the
//! engine's own"): a corpus song played through orb-ios's audio half at 44.1 kHz equals the offline
//! export, which is what `orb render` writes, sample for sample, and so the corpus reference.
//!
//! As `crates/orb-player/tests/export_equal.rs` does for the player: the export loads the song,
//! renders `idle_blocks` idle blocks, then stops, locates to the loop start and plays. Through
//! the interface the song is loaded, `idle_blocks * 64` frames are rendered, then Stop, Locate
//! and Play are sent, and the loop is rendered in uneven render sizes. Every `diag`, `app` and
//! `shipped` entry that uses the built-in kit and whose export does not fault is checked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use orb_engine::frame::export::{self, ExportRange};
use orb_engine::frame::{Devices, Engine};
use orb_engine::tables::Tables;
use orb_ios::OrbApp;
use orb_player::Command;
use sha2::{Digest, Sha256};

const SIZES: [usize; 6] = [441, 1000, 64, 4096, 7, 513];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The WAV the export writes for `frames` (the manifest's `wav_sha256` covers the header).
fn wav_sha(frames: &[i16]) -> String {
    let data = (frames.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&44_100u32.to_le_bytes());
    w.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
    w.extend_from_slice(&4u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for s in frames {
        w.extend_from_slice(&s.to_le_bytes());
    }
    format!("{:x}", Sha256::digest(&w))
}

/// `None` when the song is skipped (its export faults), else whether all three agree.
fn check(entry: &serde_json::Value) -> Option<(bool, bool)> {
    let bytes = std::fs::read(root().join(entry["song"].as_str().unwrap())).unwrap();
    let song = orb_engine::load::convert(&rbs::Song::parse(&bytes).unwrap()).unwrap();
    let idle = entry["idle_blocks"].as_u64().unwrap() as u32;
    let samples = rbm::standard::builtin_samples();
    let mut eng = Engine::new(Arc::new(Tables::new()), Devices::implemented(Some(samples)));
    let want = export::export_song(&mut eng, &song, idle).unwrap();
    if eng.fault().is_some() {
        return None;
    }
    let mut got = vec![0i16; want.len()];
    let mut app = OrbApp::new();
    let mut audio = app.take_audio(44_100).unwrap();
    // the app's start (the template song) is replaced before the first render, as the
    // export's fresh engine
    let samples = rbm::standard::builtin_samples();
    let e = app.port().build(&song, Some(samples)).unwrap();
    assert!(app.port().send(Command::Load(e)).is_ok());
    let mut l = vec![0f32; 4096];
    let mut r = vec![0f32; 4096];
    let mut left = idle as usize * 64;
    while left > 0 {
        let n = left.min(4096);
        audio.render(&mut l[..n], &mut r[..n]);
        left -= n;
    }
    for c in [
        Command::Stop,
        Command::Locate(ExportRange::from(&song.globals).loop_start),
        Command::Play,
    ] {
        assert!(app.port().send(c).is_ok());
    }
    let mut at = 0;
    for &n in SIZES.iter().cycle() {
        let n = n.min((got.len() - at) / 2);
        if n == 0 {
            break;
        }
        audio.render(&mut l[..n], &mut r[..n]);
        for k in 0..n {
            // the player's f32 is the engine's i16 / 32768, exact both ways
            got[at + 2 * k] = (l[k] * 32768.0) as i16;
            got[at + 2 * k + 1] = (r[k] * 32768.0) as i16;
        }
        at += 2 * n;
        app.tick();
    }
    let sha_ok = wav_sha(&got) == entry["wav_sha256"].as_str().unwrap();
    Some((got == want, sha_ok))
}

#[test]
fn corpus_songs_through_the_interface_equal_the_export() {
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root().join("tests/refs/manifest.json")).unwrap())
            .unwrap();
    let mut checked = 0;
    let mut bad = Vec::new();
    for set in ["diag", "app", "shipped"] {
        for (name, e) in m[set].as_object().unwrap() {
            match check(e) {
                None => {}
                Some((true, true)) => checked += 1,
                Some(r) => bad.push(format!("{set}/{name}: equal export, reference: {r:?}")),
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(checked >= 150, "only {checked} songs checked");
    eprintln!("{checked} corpus songs equal through the app's player");
}
