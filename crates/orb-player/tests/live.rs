//! The player's live behavior (task-043, AC #1): transport, pattern and song mode, live
//! parameters sent from another thread, the pattern latch, the mute, the song switch, the
//! readback, the resampled output, and the mixer's constructor track (task-034).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{manifest, run, samples, send, song, tables};
use orb_engine::song::{Device, Song, TrackEvent};
use orb_player::output::Output;
use orb_player::{Audio, CALL_FRAMES, Command, Player};

const BAR: i32 = 768;

fn diag(name: &str) -> Song {
    song(&manifest()["diag"][name])
}

/// A player with `s` loaded and the first call made.
fn player(s: &Song) -> (Player, Audio) {
    let (mut p, mut a) = Player::new(tables(), Some(samples()));
    assert!(p.load(s, Some(samples())).is_ok());
    run(&mut a, 1);
    assert_eq!(p.snapshot().generation, 1);
    (p, a)
}

/// Engine calls until the snapshot's tick reaches `tick` (at most `max` calls).
fn run_to(p: &mut Player, a: &mut Audio, tick: i32, max: usize) {
    for _ in 0..max {
        if p.snapshot().tick >= tick {
            return;
        }
        run(a, 1);
    }
    panic!("tick {tick} not reached: {}", p.snapshot().tick);
}

fn peak(x: &[i16]) -> i32 {
    x.iter().map(|&s| (s as i32).abs()).max().unwrap_or(0)
}

#[test]
fn transport_play_stop_locate() {
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    let s = *p.snapshot();
    assert!(!s.playing && s.song_mode && s.tick == 0 && s.frames == CALL_FRAMES as u64);
    send(&mut p, Command::Play);
    run(&mut a, 20);
    let s = *p.snapshot();
    assert!(s.playing && s.tick > 0);
    // 20 calls of 1024 frames: 20 * 16 blocks of tempo * TEMPO_STEP ticks
    let inc = s.tempo as f64 * orb_engine::seq::TEMPO_STEP;
    assert_eq!(s.tick, (20.0 * 16.0 * inc) as i32);
    send(&mut p, Command::Locate(5 * BAR as u32 + 100));
    run(&mut a, 1);
    assert!(p.snapshot().tick >= 5 * BAR + 100);
    // stop locates to the start of the bar
    send(&mut p, Command::Stop);
    run(&mut a, 2);
    let s = *p.snapshot();
    assert!(!s.playing);
    assert_eq!(s.tick, 5 * BAR);
    // the song plays: silence while stopped is not silence while playing
    send(&mut p, Command::Locate(0));
    send(&mut p, Command::Play);
    assert!(peak(&run(&mut a, 40)) > 1000);
}

#[test]
fn pattern_mode_and_song_mode() {
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    send(&mut p, Command::Locate(3 * BAR as u32));
    send(&mut p, Command::SongMode(false));
    run(&mut a, 1);
    let s = *p.snapshot();
    assert!(!s.song_mode);
    send(&mut p, Command::Play);
    let out = run(&mut a, 40);
    assert!(p.snapshot().playing && peak(&out) > 1000);
    // back to song mode: the position is the song-mode tick saved when pattern mode was entered
    send(&mut p, Command::Stop);
    send(&mut p, Command::SongMode(true));
    run(&mut a, 1);
    let s = *p.snapshot();
    assert!(s.song_mode && !s.playing);
    assert_eq!(s.tick, 3 * BAR);
}

#[test]
fn a_pattern_change_waits_for_the_bar_line() {
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    send(&mut p, Command::SongMode(false));
    send(&mut p, Command::Play);
    run_to(&mut p, &mut a, BAR / 4, 200);
    let before = p.snapshot().patterns[0].unwrap();
    let new = (before + 5) % 32;
    send(
        &mut p,
        Command::Param {
            device: Device::Tb303_1,
            ctrl: 1,
            value: new,
        },
    );
    run(&mut a, 1);
    // the controller is live at once, the playing pattern only from the next bar line
    assert_eq!(p.snapshot().live[1].as_slice()[1], new);
    assert_eq!(p.snapshot().patterns[0], Some(before));
    run_to(&mut p, &mut a, BAR - 30, 400);
    assert_eq!(p.snapshot().patterns[0], Some(before));
    run_to(&mut p, &mut a, BAR + 30, 400);
    assert_eq!(p.snapshot().patterns[0], Some(new));
}

#[test]
fn live_parameters_from_another_thread() {
    // Pattern mode on purpose: in song mode the free-running audio thread replays the tracks'
    // tick-0 controller state at every loop wrap, which overwrites the commands before the
    // polling thread sees them (task-073: that was the flake). The chase and the event replay
    // run only in song mode.
    let (mut p, mut a) = player(&diag("full_mix"));
    send(&mut p, Command::SongMode(false));
    send(&mut p, Command::Play);
    let done = Arc::new(AtomicBool::new(false));
    // a failing wait must not leave the audio thread spinning
    struct Stop(Arc<AtomicBool>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let _stop = Stop(done.clone());
    let audio = {
        let done = done.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0i16; 2 * 256];
            while !done.load(Ordering::Relaxed) {
                a.render_i16(&mut buf);
            }
            a
        })
    };
    let wait = |p: &mut Player, f: &dyn Fn(&orb_player::Snapshot) -> bool| {
        // bounded by wall-clock time, not by iterations: a loaded machine may starve the
        // audio thread for a long while
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline {
            if f(p.snapshot()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        panic!("the change never showed: {:?}", p.snapshot());
    };
    let cmds = [
        (Device::Tb303_1, 3u8, 17u8),
        (Device::Tb303_2, 4, 99),
        (Device::Tr808, 3, 5),
        (Device::Tr909, 3, 6),
        (Device::Delay, 3, 33),
        (Device::Distortion, 1, 44),
        (Device::Pcf, 2, 55),
        (Device::Compressor, 1, 66),
    ];
    for (device, ctrl, value) in cmds {
        send(
            &mut p,
            Command::Param {
                device,
                ctrl,
                value,
            },
        );
        wait(&mut p, &|s| {
            s.playing && !s.song_mode && s.live[device as usize].as_slice()[ctrl as usize] == value
        });
    }
    send(
        &mut p,
        Command::Param {
            device: Device::Mixer,
            ctrl: 7,
            value: 3,
        },
    );
    send(&mut p, Command::Master(77));
    send(
        &mut p,
        Command::ChannelEnabled {
            channel: 1,
            on: false,
        },
    );
    send(&mut p, Command::Tempo(97_000));
    send(&mut p, Command::Shuffle(127));
    send(&mut p, Command::Vintage(true));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::LoopStart(BAR as u32));
    send(&mut p, Command::LoopEnd(4 * BAR as u32));
    wait(&mut p, &|s| {
        s.playing
            && !s.song_mode
            && s.mixer.channels[0].pan == 3
            && s.mixer.master == 77
            && s.mixer.channels[1].enabled == 0
            && s.tempo == 97_000
            && s.shuffle == 127
            && s.vintage
            && s.loop_on
            && s.loop_start == BAR as u32
            && s.loop_end == 4 * BAR as u32
    });
    done.store(true, Ordering::Relaxed);
    let a = audio.join().unwrap();
    assert!(a.current().frame.vintage);
}

#[test]
fn the_mute_silences_its_channel() {
    // the 303 is the only source; the delay's echo of it fades with it
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    send(&mut p, Command::Play);
    assert!(peak(&run(&mut a, 30)) > 1000);
    send(
        &mut p,
        Command::ChannelEnabled {
            channel: 0,
            on: false,
        },
    );
    run(&mut a, 60);
    assert!(peak(&run(&mut a, 20)) < 50);
    send(
        &mut p,
        Command::ChannelEnabled {
            channel: 0,
            on: true,
        },
    );
    run(&mut a, 10);
    assert!(peak(&run(&mut a, 20)) > 1000);
}

#[test]
fn a_song_loaded_while_playing_waits_for_play() {
    let first = diag("303_slide_accent");
    let mut second = diag("delay_automated");
    second.globals.tempo = 123_000;
    let (mut p, mut a) = player(&first);
    send(&mut p, Command::Play);
    run(&mut a, 10);
    // over a playing song: pending, not rendered; the commands go to it
    assert!(p.load(&second, Some(samples())).is_ok());
    send(&mut p, Command::Shuffle(5));
    run(&mut a, 5);
    let s = *p.snapshot();
    assert!(s.pending && s.playing && s.generation == 1);
    assert_eq!(s.tempo, first.globals.tempo);
    assert_eq!(s.shuffle, first.globals.shuffle);
    // play on it: the old song is halted and silenced, the new one starts
    send(&mut p, Command::Play);
    run(&mut a, 1);
    let s = *p.snapshot();
    assert!(!s.pending && s.playing && s.generation == 2);
    assert_eq!((s.tempo, s.shuffle), (123_000, 5));
    // over a stopped song: at once
    send(&mut p, Command::Stop);
    run(&mut a, 1);
    assert!(p.load(&first, Some(samples())).is_ok());
    run(&mut a, 1);
    let s = *p.snapshot();
    assert!(!s.pending && !s.playing && s.generation == 3);
    assert_eq!(s.tempo, first.globals.tempo);
    // every song shares the process globals: the new song's delay line is the player's
    assert!(a.current().process_state().same(p.process()));
}

#[test]
fn a_data_block_of_the_wrong_length_is_refused() {
    let (mut p, _a) = player(&diag("303_slide_accent"));
    let c = Command::DeviceData {
        device: Device::Tb303_1,
        payload: vec![0; 5].into_boxed_slice(),
    };
    assert!(p.send(c).is_err());
}

/// task-034: the mixer's constructor inserts a tick-0 event of every automatable controller with
/// its constructor value (`MixerDevice::init_track`), so a mixer controller that the song
/// automates only later returns to that value on a chase back to before its first event: a
/// locate while playing, a stop and locate, and the loop wrap. No export can hear it (an export is
/// one pass from one locate); the player can.
#[test]
fn a_mixer_controller_chased_back_returns_to_its_constructor_value() {
    let mut s = diag("303_slide_accent");
    // channel 0's pan (controller 7): the chunk says 20 (it goes to the pattern copy only, in
    // song mode), no tick-0 event, an event at bar 1 to 0
    s.mixer.channels[0].pan = 20;
    s.tracks[0].retain(|e| e.ctrl != 7);
    s.tracks[0].push(TrackEvent {
        tick: BAR as u32,
        ctrl: 7,
        value: 0,
    });
    s.globals.loop_on = 0;
    let pan = |p: &mut Player| p.snapshot().mixer.channels[0].pan;
    let (mut p, mut a) = player(&s);
    assert!(p.snapshot().song_mode);
    assert_eq!(pan(&mut p), 64);
    send(&mut p, Command::Play);
    run_to(&mut p, &mut a, BAR + 24, 400);
    assert_eq!(pan(&mut p), 0);
    // a locate back while playing
    send(&mut p, Command::Locate(0));
    run(&mut a, 1);
    assert_eq!(pan(&mut p), 64);
    run_to(&mut p, &mut a, BAR + 24, 400);
    assert_eq!(pan(&mut p), 0);
    // stop, then locate to the start
    send(&mut p, Command::Stop);
    run(&mut a, 1);
    assert_eq!(pan(&mut p), 0);
    send(&mut p, Command::Locate(0));
    run(&mut a, 1);
    assert_eq!(pan(&mut p), 64);
    // the loop wrap: bars 0..2 looped, the event at bar 1 undone at every wrap
    send(&mut p, Command::LoopStart(0));
    send(&mut p, Command::LoopEnd(2 * BAR as u32));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::Play);
    run_to(&mut p, &mut a, BAR + 24, 400);
    assert_eq!(pan(&mut p), 0);
    let mut wrapped = false;
    for _ in 0..400 {
        let t = p.snapshot().tick;
        run(&mut a, 1);
        if p.snapshot().tick < t {
            wrapped = true;
            break;
        }
    }
    assert!(wrapped && p.snapshot().tick < BAR);
    assert_eq!(pan(&mut p), 64);
}

/// A resampler error outputs silence for the rest of that device callback, is counted in the
/// snapshot, and the next callback plays on.
#[test]
fn a_resampler_error_gives_silence_and_is_counted() {
    let (mut p, a) = player(&diag("303_slide_accent"));
    send(&mut p, Command::Play);
    let mut out = Output::new(a, 2, 48_000).unwrap();
    let mut buf = vec![0f32; 2 * 4096];
    for _ in 0..10 {
        out.fill(&mut buf);
    }
    assert!(buf.iter().any(|&x| x.abs() > 0.01));
    assert_eq!(p.snapshot().output_errors, 0);
    assert!(out.inject_resampler_error());
    out.fill(&mut buf);
    assert!(
        buf.iter().all(|&x| x == 0.0),
        "the failed callback is not silent"
    );
    out.fill(&mut buf);
    assert!(
        buf.iter().any(|&x| x.abs() > 0.01),
        "playback did not resume"
    );
    for _ in 0..2 {
        out.fill(&mut buf);
    }
    assert_eq!(p.snapshot().output_errors, 1);
}

#[test]
fn the_resampled_output_follows_the_engine() {
    let s = diag("303_slide_accent");
    // the engine's own output at 44.1 kHz
    let (mut p, mut a) = player(&s);
    send(&mut p, Command::Play);
    let direct = run(&mut a, 43);
    let rms = |x: &mut dyn Iterator<Item = f64>| {
        let (mut sum, mut n) = (0.0, 0.0);
        for v in x {
            sum += v * v;
            n += 1.0;
        }
        (sum / n).sqrt()
    };
    let want = rms(&mut direct.iter().map(|&v| v as f64 / 32768.0));
    // the same through the resampler at 48 kHz
    let (mut p, a) = player(&s);
    send(&mut p, Command::Play);
    let mut out = Output::new(a, 2, 48_000).unwrap();
    let mut buf = vec![0f32; 2 * 48_000];
    out.fill(&mut buf);
    // one second at 48 kHz took one second of engine output (plus the first call and the
    // resampler's look-ahead)
    let frames = out.audio().current().frame.blocks * 64;
    assert!(
        (44_100..44_100 + 6 * CALL_FRAMES as u64).contains(&frames),
        "{frames}"
    );
    let got = rms(&mut buf.iter().map(|&v| v as f64));
    assert!((got - want).abs() < 0.05 * want, "rms {got} against {want}");
}

type LoopCall = (Vec<i16>, (u32, bool, i32));

/// Renders `calls` calls of the diag song looping over bars 0..2 from a Play, with the stop at
/// the loop end `stop`; the output of each call and the snapshot's `(loop_ends, playing, tick)`
/// after it.
fn loop_render(stop: bool, calls: usize) -> Vec<LoopCall> {
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    send(&mut p, Command::LoopStart(0));
    send(&mut p, Command::LoopEnd(2 * BAR as u32));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::StopAtLoopEnd(stop));
    send(&mut p, Command::Play);
    (0..calls)
        .map(|_| {
            let out = run(&mut a, 1);
            let s = *p.snapshot();
            (out, (s.loop_ends, s.playing, s.tick))
        })
        .collect()
}

/// Task-347: with the stop at the loop end on, the song stops at the block where it would wrap
/// (the output is the looping render's up to there, then only the devices' tail), the snapshot
/// counts it, and the position is the loop start; with it off the render loops as before.
#[test]
fn the_stop_at_the_loop_end_leaves_no_loop_start() {
    let calls = 240;
    let on = loop_render(true, calls);
    let off = loop_render(false, calls);
    assert!(off.iter().all(|(_, (n, playing, _))| *n == 0 && *playing));
    let end = on.iter().position(|(_, (n, ..))| *n == 1).expect("no end");
    assert!(end > 10 && end < calls - 40, "the end at call {end}");
    // the calls before the end are the looping render's, bit for bit
    for k in 0..end {
        assert_eq!(on[k].0, off[k].0, "call {k}");
    }
    // the song stopped at the loop start, once
    let (_, (n, playing, tick)) = on[end];
    assert!(n == 1 && !playing && tick == 0, "{n} {playing} {tick}");
    assert!(on[calls - 1].1.0 == 1 && !on[calls - 1].1.1);
    // the looping render plays on from the loop start; the stopped one dies away
    let tail = |r: &[LoopCall]| r[calls - 20..].iter().map(|(o, _)| peak(o)).max().unwrap();
    assert!(tail(&off) > 1000, "the loop plays: {}", tail(&off));
    assert!(tail(&on) < 50, "the stop is not silent: {}", tail(&on));
}

/// A player with the diag song looping over bars 0..2, the stop at the loop end on, playing.
fn stopping_player() -> (Player, Audio) {
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    send(&mut p, Command::LoopStart(0));
    send(&mut p, Command::LoopEnd(2 * BAR as u32));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::StopAtLoopEnd(true));
    send(&mut p, Command::Play);
    run(&mut a, 1);
    assert!(p.snapshot().stop_at_loop_end);
    (p, a)
}

/// Task-347, criterion 2: a locate back to the loop start while playing is not an end.
#[test]
fn a_locate_to_the_loop_start_is_not_a_loop_end() {
    let (mut p, mut a) = stopping_player();
    run_to(&mut p, &mut a, BAR + 200, 400);
    send(&mut p, Command::Locate(0));
    run(&mut a, 3);
    let s = *p.snapshot();
    assert!(
        s.playing && s.loop_ends == 0,
        "{} {}",
        s.playing,
        s.loop_ends
    );
    assert!(s.tick < BAR, "{}", s.tick);
    // the loop end still ends the song, once
    run(&mut a, 240);
    let s = *p.snapshot();
    assert!(!s.playing && s.loop_ends == 1 && s.tick == 0);
}

/// Task-347, criterion 2: one stretch of calls longer than a bar, with no snapshot read between,
/// that crosses the loop end gives exactly one end.
#[test]
fn a_stretch_longer_than_a_bar_across_the_loop_end_is_one_end() {
    let (mut p, mut a) = stopping_player();
    let s = *p.snapshot();
    let inc = s.tempo as f64 * orb_engine::seq::TEMPO_STEP;
    let calls = 240;
    // the stretch is longer than the loop and so than a bar
    assert!(calls as f64 * 16.0 * inc > BAR as f64 + 1.0);
    run(&mut a, calls);
    let s = *p.snapshot();
    assert!(!s.playing && s.loop_ends == 1 && s.tick == 0);
    run(&mut a, 20);
    assert_eq!(p.snapshot().loop_ends, 1);
}

type Call = (Vec<i16>, orb_player::Snapshot);

/// Renders the diag song looping over bars 0..2 with the stop at the loop end on, from a Play,
/// to the loop end (at most 240 calls) and one call more, with `next` as the waiting song
/// (task-354), dropped again by NextClear when `clear`; the output of each call and the
/// snapshot after it.
fn waiting_render(next: Option<&Song>, clear: bool) -> Vec<Call> {
    let (mut p, mut a) = stopping_player();
    if let Some(s) = next {
        let e = p.build(s, Some(samples())).expect("builds");
        send(&mut p, Command::Next { id: 7, song: e });
    }
    if clear {
        send(&mut p, Command::NextClear);
    }
    let mut out: Vec<Call> = Vec::new();
    for _ in 0..240 {
        let o = run(&mut a, 1);
        let s = *p.snapshot();
        out.push((o, s));
        if s.loop_ends == 1 || s.next_started == 7 {
            break;
        }
    }
    out.push((run(&mut a, 1), *p.snapshot()));
    out
}

/// Task-354: at the loop end the player starts the waiting song by itself, at the end of the
/// call where the song stopped: the output is that of a Load and a Play queued right after the
/// end, bit for bit, the new song sounds in the very next call (no silent gap), and the
/// snapshot names the waiting song started.
#[test]
fn the_waiting_song_starts_at_the_loop_end_with_no_gap() {
    let next = diag("808_bass");
    let got = waiting_render(Some(&next), false);
    let end = got.len() - 2;
    let s = got[end].1;
    assert!(end > 10, "the end at call {end}");
    assert!(s.playing && s.next_started == 7 && !s.next_waiting, "{s:?}");
    assert_eq!((s.generation, s.loop_ends, s.tick), (2, 0, 0));
    // the reference: the same song with no waiting song, then a Load and a Play after the end
    let (mut p, mut a) = stopping_player();
    let mut want = Vec::new();
    for _ in 0..=end {
        want.push(run(&mut a, 1));
    }
    let r = *p.snapshot();
    assert!(
        !r.playing && r.loop_ends == 1 && r.next_started == 0,
        "{r:?}"
    );
    assert!(p.load(&next, Some(samples())).is_ok());
    send(&mut p, Command::Play);
    want.push(run(&mut a, 1));
    for (k, (o, _)) in got.iter().enumerate() {
        assert_eq!(*o, want[k], "call {k}");
    }
    // before the end the waiting song changes nothing; after it the new song sounds at once
    assert!(got[..end].iter().all(|(_, s)| s.next_waiting && s.playing));
    assert!(peak(&got[end + 1].0) > 1000, "{}", peak(&got[end + 1].0));
    let s = *p.snapshot();
    assert!(s.playing && s.generation == 2);
}

/// Task-354: with no waiting song, or one dropped by NextClear, the loop end stops the song
/// as before, bit for bit; with the stop at the loop end off a waiting song changes nothing,
/// and StopAtLoopEnd(false) drops it.
#[test]
fn without_a_waiting_song_or_the_stop_nothing_changes() {
    let none = waiting_render(None, false);
    let cleared = waiting_render(Some(&diag("808_bass")), true);
    assert_eq!(none.len(), cleared.len());
    for (k, ((a, s), (b, t))) in none.iter().zip(&cleared).enumerate() {
        assert_eq!(a, b, "call {k}");
        assert!(!t.next_waiting && t.next_started == 0 && s.generation == t.generation);
    }
    let last = none.last().unwrap().1;
    assert!(!last.playing && last.loop_ends == 1 && last.generation == 1);

    // the stop off: the loop wraps with a waiting song as without one
    let calls = 240;
    let off = loop_render(false, calls);
    let (mut p, mut a) = player(&diag("303_slide_accent"));
    let e = p.build(&diag("808_bass"), Some(samples())).expect("builds");
    send(&mut p, Command::LoopStart(0));
    send(&mut p, Command::LoopEnd(2 * BAR as u32));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::StopAtLoopEnd(false));
    send(&mut p, Command::Next { id: 3, song: e });
    send(&mut p, Command::Play);
    for (k, (o, _)) in off.iter().enumerate() {
        assert_eq!(run(&mut a, 1), *o, "call {k}");
    }
    let s = *p.snapshot();
    assert!(s.playing && s.next_waiting && s.next_started == 0 && s.generation == 1);
    send(&mut p, Command::StopAtLoopEnd(false));
    run(&mut a, 1);
    assert!(!p.snapshot().next_waiting);
}

/// Engine calls until the snapshot says the waiting song `id` started (at most `max`); the
/// calls made.
fn run_to_next(p: &mut Player, a: &mut Audio, id: u32, max: usize) -> usize {
    for k in 0..max {
        if p.snapshot().next_started == id {
            return k;
        }
        run(a, 1);
    }
    panic!("the waiting song {id} did not start");
}

/// Task-354 review: the start lets go of the stopped song even when the UI side collects
/// nothing. The box commands leave the garbage queue at its floor of one free slot
/// (`Audio::room_for`), the start takes that slot, and nothing is dropped: the UI side
/// collects every box afterwards, and the commands that did not fit wait for it. (The guard
/// for a full queue in `Audio::start_next` is a safety net the page's commands do not reach.)
#[test]
fn the_waiting_song_starts_with_the_garbage_queue_at_its_floor() {
    let (mut p, mut a) = stopping_player();
    let e = p.build(&diag("808_bass"), Some(samples())).expect("builds");
    send(&mut p, Command::Next { id: 7, song: e });
    let pattern = vec![0u8; 98].into_boxed_slice();
    let extra = 10;
    for _ in 0..orb_player::GARBAGE + extra {
        let c = Command::Pattern {
            device: Device::Tb303_1,
            pattern: 5,
            bytes: pattern.clone(),
        };
        send(&mut p, c);
    }
    run(&mut a, 1);
    // each pattern needs two free slots and lets go of one: the queue stops at one free slot
    assert_eq!(a.garbage_room(), 1);
    run_to_next(&mut p, &mut a, 7, 300);
    let s = *p.snapshot();
    assert!(s.playing && s.generation == 2 && !s.next_waiting, "{s:?}");
    assert_eq!(a.garbage_room(), 0);
    // every box comes back: the patterns applied and the stopped song
    assert_eq!(p.collect_garbage(), orb_player::GARBAGE);
    run(&mut a, 1);
    // the patterns that waited apply now, to the new song
    assert_eq!(
        p.collect_garbage(),
        orb_player::GARBAGE + extra - (orb_player::GARBAGE - 1)
    );
}

/// Task-354 review: a Stop before the loop end keeps the waiting song (no loop end passes),
/// and the next Play's loop end starts it; a Load (with the page's Stop before it) makes its
/// song current and keeps the waiting song too, which that song's loop end then starts (the
/// page drops it with NextClear when another document opens).
#[test]
fn a_stop_or_a_load_while_a_song_waits_keeps_it() {
    let next = diag("808_bass");
    let (mut p, mut a) = stopping_player();
    let e = p.build(&next, Some(samples())).expect("builds");
    send(&mut p, Command::Next { id: 7, song: e });
    run(&mut a, 10);
    send(&mut p, Command::Stop);
    run(&mut a, 300);
    let s = *p.snapshot();
    assert!(!s.playing && s.next_waiting && s.next_started == 0 && s.generation == 1);
    send(&mut p, Command::Play);
    run_to_next(&mut p, &mut a, 7, 300);
    assert!(p.snapshot().playing && p.snapshot().generation == 2);

    let (mut p, mut a) = stopping_player();
    let e = p.build(&next, Some(samples())).expect("builds");
    send(&mut p, Command::Next { id: 8, song: e });
    run(&mut a, 10);
    send(&mut p, Command::Stop);
    assert!(p.load(&diag("303_slide_accent"), Some(samples())).is_ok());
    run(&mut a, 2);
    let s = *p.snapshot();
    assert!(!s.playing && s.next_waiting && s.generation == 2 && s.next_started == 0);
    send(&mut p, Command::LoopStart(0));
    send(&mut p, Command::LoopEnd(2 * BAR as u32));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::Play);
    run_to_next(&mut p, &mut a, 8, 300);
    let s = *p.snapshot();
    assert!(s.playing && s.generation == 3 && !s.next_waiting);
}

/// Task-354 review: NextClear while a loaded song is pending behind the playing one drops the
/// waiting song and leaves the pending song to its Play; the loop end then stops the song with
/// nothing to start.
#[test]
fn next_clear_with_a_pending_song() {
    let (mut p, mut a) = stopping_player();
    let e = p.build(&diag("808_bass"), Some(samples())).expect("builds");
    send(&mut p, Command::Next { id: 7, song: e });
    run(&mut a, 2);
    assert!(p.load(&diag("303_slide_accent"), Some(samples())).is_ok());
    send(&mut p, Command::NextClear);
    run(&mut a, 1);
    let s = *p.snapshot();
    assert!(
        s.pending && !s.next_waiting && s.playing && s.generation == 1,
        "{s:?}"
    );
    // the pending song's Play switches to it
    send(&mut p, Command::LoopStart(0));
    send(&mut p, Command::LoopEnd(2 * BAR as u32));
    send(&mut p, Command::LoopOn(true));
    send(&mut p, Command::Play);
    run(&mut a, 1);
    let s = *p.snapshot();
    assert!(!s.pending && s.playing && s.generation == 2, "{s:?}");
    run(&mut a, 300);
    let s = *p.snapshot();
    assert!(!s.playing && s.loop_ends == 1 && s.generation == 2 && s.next_started == 0);
}
