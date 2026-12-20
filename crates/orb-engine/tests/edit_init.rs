//! Song msgs 28 and 29, the Edit menu's "Initialize Song from Pattern Mode" and "Initialize Loop
//! from Pattern Mode" (task-306, `docs/ui_spec.md` section 12): each song of
//! `tests/songs/edit_init` is loaded, the command runs, and every track's list must equal, node
//! for node in list order, the TRAK chunks of the file the original saved after the same command
//! (the original's save writes each track's list in order, `sub_437CFF`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use orb_engine::frame::{Activation, Devices, Engine};
use orb_engine::seq::Pool;
use orb_engine::song::{Device, Song};
use orb_engine::tables::Tables;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/songs/edit_init")
}

fn song(name: &str) -> Song {
    let data = std::fs::read(dir().join(name)).unwrap();
    orb_engine::load::convert(&rbs::Song::parse(&data).unwrap()).unwrap()
}

fn loaded(name: &str) -> Engine {
    let mut e = Engine::new(
        Arc::new(Tables::new()),
        Devices::implemented(Some(rbm::standard::builtin_samples())),
    );
    e.load(&song(name)).unwrap();
    e
}

/// Track i's list as `(tick, ctrl, value)`.
fn lists(e: &Engine) -> Vec<Vec<(u32, u8, u8)>> {
    (0..9)
        .map(|i| {
            e.frame
                .seq
                .events(i)
                .iter()
                .map(|n| (n.tick as u32, n.ctrl, n.value))
                .collect()
        })
        .collect()
}

fn expected(name: &str) -> Vec<Vec<(u32, u8, u8)>> {
    song(name)
        .tracks
        .iter()
        .map(|t| t.iter().map(|n| (n.tick, n.ctrl, n.value)).collect())
        .collect()
}

fn check(input: &str, command: fn(&mut Engine), saved: &str) {
    let mut e = loaded(input);
    command(&mut e);
    let (got, want) = (lists(&e), expected(saved));
    for i in 0..9 {
        assert_eq!(got[i], want[i], "{input} -> {saved}: track {i}");
    }
}

#[test]
fn initialize_loop_equals_the_originals_save() {
    check(
        "init_loop.rbs",
        Engine::init_loop,
        "init_loop.after_init_loop.rbs",
    );
    check(
        "init_zero.rbs",
        Engine::init_loop,
        "init_zero.after_init_loop.rbs",
    );
}

#[test]
fn initialize_song_equals_the_originals_save() {
    check(
        "init_loop.rbs",
        Engine::init_song,
        "init_loop.after_init_song.rbs",
    );
    check(
        "init_zero.rbs",
        Engine::init_song,
        "init_zero.after_init_song.rbs",
    );
}

/// After the command the devices hold the chased values of the current position (the
/// `sub_1001FDC0` chase): at tick 0 after Initialize Song, every controller is the pattern copy's.
#[test]
fn initialize_song_applies_the_pattern_values_at_once() {
    let mut e = loaded("init_loop.rbs");
    let d = orb_engine::song::Device::Tb303_1;
    let before = e.frame.devices.device_mut(d).live().to_vec();
    e.init_song();
    let after = e.frame.devices.device_mut(d).live().to_vec();
    let pattern = e.frame.devices.device_mut(d).pattern_params().to_vec();
    assert_ne!(before[..9], pattern[..9]);
    assert_eq!(after[..9], pattern[..9]);
}

/// orb's Undo of the commands (task-306, not the original's): the lists come back as they were.
#[test]
fn undo_puts_the_tracks_back() {
    for name in ["init_loop.rbs", "init_zero.rbs"] {
        for command in [Engine::init_loop, Engine::init_song] {
            let mut e = loaded(name);
            let before = lists(&e);
            assert!(e.keep_undo(Box::new(Pool::new())).is_none());
            command(&mut e);
            assert_ne!(lists(&e), before);
            assert!(e.undo_init().is_some());
            assert_eq!(lists(&e), before, "{name}");
            assert!(e.undo_init().is_none(), "one level");
        }
    }
}

/// Every device's live parameters, the mixer's included.
fn live(e: &mut Engine) -> (orb_engine::frame::MixerParams, Vec<Vec<u8>>) {
    let mixer = e.frame.devices.mixer.live;
    let devices = Device::ALL
        .iter()
        .map(|&d| e.frame.devices.device_mut(d).live().to_vec())
        .collect();
    (mixer, devices)
}

/// Undo while playing: the song goes on, and the devices then hold what a song that never had
/// the command holds at the same place.
#[test]
fn undo_while_playing() {
    let mut buf = vec![0i16; 2 * 1024];
    let mut run = |e: &mut Engine, calls: usize| {
        for _ in 0..calls {
            e.render(&mut buf, 1024);
        }
    };
    for command in [Engine::init_loop, Engine::init_song] {
        let mut a = loaded("init_loop.rbs");
        let mut b = loaded("init_loop.rbs");
        for e in [&mut a, &mut b] {
            e.activate(Activation::ReplacesCurrent {
                current_playing: false,
            });
            e.locate(1536);
            e.play();
        }
        run(&mut a, 20);
        a.keep_undo(Box::new(Pool::new()));
        command(&mut a);
        run(&mut a, 20);
        let during = live(&mut a);
        a.undo_init();
        assert!(a.playing());
        run(&mut a, 60);
        run(&mut b, 100);
        assert_eq!(a.frame.seq.pos, b.frame.seq.pos);
        assert_eq!(lists(&a), lists(&b));
        let after = live(&mut a);
        assert_ne!(during, after, "the command's values are gone");
        assert_eq!(after, live(&mut b));
    }
}

/// The original's exports of the loop after each command (task-306, the WAVs of
/// `tests/songs/edit_init/README.md`, by SHA-256) are orb's command made live (task-308): the
/// original song loaded and activated, `n1` idle blocks, the command, then the export after
/// `n2` more idle blocks. The split hardly matters (any `n1` of 32..4096 gives the same
/// export); what a render of the saved file at one idle count misses is the 303 cutoff
/// smoother's history (`docs/song_load.md` section 14): it settles on one of the f32 fixed
/// points of its dead band, which one depending on the cutoff it came from.
#[test]
fn the_exports_are_the_command_made_live() {
    use orb_engine::frame::export::{ExportRange, export, render_idle, wav_bytes};
    use sha2::{Digest, Sha256};
    let tables = Arc::new(Tables::new());
    let render = |name: &str, command: Option<fn(&mut Engine)>, n1: u32, n2: u32| {
        let mut e = Engine::new(
            tables.clone(),
            Devices::implemented(Some(rbm::standard::builtin_samples())),
        );
        e.load(&song(name)).unwrap();
        e.activate(Activation::ReplacesCurrent {
            current_playing: false,
        });
        render_idle(&mut e, n1);
        if let Some(c) = command {
            c(&mut e);
        }
        let g = &e.frame.seq.globals;
        let range = ExportRange {
            tempo: g.tempo,
            loop_start: g.loop_start,
            loop_end: g.loop_end,
        };
        export(&mut e, range, n2)
    };
    let hex = |pcm: &[i16]| {
        Sha256::digest(wav_bytes(pcm))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let loop_: fn(&mut Engine) = Engine::init_loop;
    let song_: fn(&mut Engine) = Engine::init_song;
    // (song, command, saved, n2, SHA-256 of the export); n1 is 2064 (about 3 s)
    let cases = [
        // the first session
        (
            "init_loop",
            loop_,
            "after_init_loop",
            30688,
            "4c900d18faec2fbfe69f750849a57865d48cc13a38e08a565736dd1e787399d5",
        ),
        (
            "init_loop",
            song_,
            "after_init_song",
            24768,
            "49726aa726ff381e47af8911c90d465f784a731e049147f798854fcd8efa222d",
        ),
        (
            "init_zero",
            loop_,
            "after_init_loop",
            8784,
            "fe18178a181ede61cc700503a82fde42a4a1a18fc79d3eef74e84b07ece3a46d",
        ),
        (
            "init_zero",
            song_,
            "after_init_song",
            9920,
            "efa0b9d29854a063eaa32c2bb321cf57ccd9b2cc5853466263fb38f961aa1dbf",
        ),
        // fresh sessions
        (
            "init_loop",
            song_,
            "after_init_song",
            5328,
            "74b16a9248c8a54bc648d105d1bd7696d005b2fbd77554b17f940471be81a2a9",
        ),
        (
            "init_zero",
            loop_,
            "after_init_loop",
            4496,
            "45a49359ad8fef1432fdbb982267e71d665b4eeee1d13a487b16f4f8a435a726",
        ),
        (
            "init_zero",
            song_,
            "after_init_song",
            5344,
            "125306fd2dc73bc1d7097b1076c9a8cbe3f5086a8052beb2bf4ccb88070038bc",
        ),
        (
            "init_loop",
            loop_,
            "after_init_loop",
            3952,
            "2a0622be86b712c2191ae94e65e1ad9fe4df235b6e8dfc554aa278e888572997",
        ),
    ];
    for (name, command, saved, n2, sha) in cases {
        let input = format!("{name}.rbs");
        let live = render(&input, Some(command), 2064, n2);
        assert_eq!(hex(&live), sha, "{input} n2 {n2}");
        // the saved file at the same total: equal only where the command changed no live
        // cutoff (Initialize Loop on init_loop.rbs, whose loop starts at bar 3); otherwise
        // the first 303 note of the loop (frame 83 or 93 here; 66 is its first sample) differs
        let file = render(&format!("{name}.{saved}.rbs"), None, 0, 2064 + n2);
        assert_eq!(live.len(), file.len(), "{input} -> {saved}");
        let first = live
            .iter()
            .zip(&file)
            .position(|(a, b)| a != b)
            .map(|i| i / 2);
        let want = (name, saved) != ("init_loop", "after_init_loop");
        assert_eq!(first.is_some(), want, "{input} -> {saved}");
        assert!(
            first.is_none_or(|f| (66..1000).contains(&f)),
            "{input} -> {saved}"
        );
    }
}
