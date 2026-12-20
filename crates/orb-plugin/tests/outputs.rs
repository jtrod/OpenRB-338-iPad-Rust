//! task-256: the per-device outputs 303-1, 303-2, 808 and 909, tapped where ReWire taps them
//! (task-259): after the channel's inserts, before its level, pan and on switch, mono on both
//! sides.
//!
//! - AC 3: the main Mix output is bit-identical whether the host connects none, some or all of the
//!   per-device buses, at 44.1 kHz and at a resampled rate, for any buffer size.
//! - AC 2: a device playing alone with an insert on its channel (the distortion on a 303, the
//!   compressor on the 808, the PCF on the 909) reproduces the main mix from its own bus: the Mix
//!   is the bus times the channel's gain and the master gain, as int16, and the other buses are
//!   silent; the channel's level, pan and on switch change the Mix but not the bus.
//!
//! task-300: the 22 drum outputs after them, and Options > Output Routing (the engine's exact
//! semantics are `orb-engine`'s `frame::tests::routing`):
//! - with every box checked, the Mix is bit-identical with none, some or all 26 buses connected,
//!   and the drum outputs sound;
//! - a device out of Mix-L/R leaves the Mix (its delay send stays) and its own output as it was;
//! - a drum instrument out of its machine's bus changes the Mix and the machine's output, and its
//!   own output and the other drum outputs stay what they were.

mod common;

use common::{PLAYING, activate, peak, set, with_song};
use orb_engine::frame::to_i16;
use orb_engine::frame::{OutputRouting, TAP_808};
use orb_plugin::core::{AUX_OUTPUTS, AuxOut, Core};
use orb_plugin::instance::OrbParams;

/// The host's output: the Mix and the 26 buses, each interleaved stereo.
struct Out {
    mix: Vec<f32>,
    buses: Vec<Vec<f32>>,
}

/// The first four buses (the devices') as `four` says, and the drum buses connected or not.
fn first(four: [bool; 4], drums: bool) -> [bool; AUX_OUTPUTS] {
    std::array::from_fn(|k| if k < 4 { four[k] } else { drums })
}

/// Plays `frames` host frames of `p` at `rate` in buffers of `buf` frames, with the buses of
/// `connected` given buffers (a `[bool; 4]` is the first four, the drum buses unconnected).
fn play(
    p: &OrbParams,
    rate: u32,
    frames: usize,
    buf: usize,
    connected: impl Into<Connected>,
) -> Out {
    let connected = connected.into().0;
    let mut core = activate(p, rate);
    let (mut l, mut r) = (vec![0f32; frames], vec![0f32; frames]);
    let mut buses = vec![vec![0f32; frames]; 2 * AUX_OUTPUTS];
    let values = p.values();
    let mut pos = 0;
    while pos < frames {
        let end = (pos + buf).min(frames);
        let mut it = buses.iter_mut();
        let mut aux: AuxOut = std::array::from_fn(|c| {
            let (bl, br) = (it.next().unwrap(), it.next().unwrap());
            connected[c].then_some([&mut bl[pos..end], &mut br[pos..end]])
        });
        core.process_aux(
            &mut l[pos..end],
            &mut r[pos..end],
            &mut aux,
            &values,
            &PLAYING,
            &[],
        );
        pos = end;
    }
    let inter = |a: &[f32], b: &[f32]| a.iter().zip(b).flat_map(|(&x, &y)| [x, y]).collect();
    Out {
        mix: inter(&l, &r),
        buses: buses.chunks(2).map(|p| inter(&p[0], &p[1])).collect(),
    }
}

/// Which buses get buffers.
struct Connected([bool; AUX_OUTPUTS]);

impl From<[bool; 4]> for Connected {
    fn from(four: [bool; 4]) -> Connected {
        Connected(first(four, false))
    }
}

impl From<[bool; AUX_OUTPUTS]> for Connected {
    fn from(all: [bool; AUX_OUTPUTS]) -> Connected {
        Connected(all)
    }
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn the_mix_does_not_depend_on_the_buses() {
    // every device, the delay, the PCF on the 909 and the compressor on the master
    let p = with_song("full_mix");
    for rate in [44_100, 48_000] {
        let frames = rate as usize * 2;
        let none = play(&p, rate, frames, 512, [false; 4]);
        assert!(peak(&none.mix) > 0.05, "the song sounds");
        for (buf, connected) in [
            (512, first([true; 4], false)),
            (100, first([true, false, true, false], false)),
            (1, first([false, false, false, true], false)),
            (4096, first([true; 4], false)),
            // task-300: the drum buses too
            (333, [true; AUX_OUTPUTS]),
            (64, std::array::from_fn(|k| k % 3 == 1)),
        ] {
            let with = play(&p, rate, frames, buf, connected);
            assert_eq!(
                bits(&none.mix),
                bits(&with.mix),
                "rate {rate}, buffer {buf}, {connected:?}"
            );
        }
        // the buses do not depend on the buffer size either, and an unconnected one is left
        // as the host had it
        let a = play(&p, rate, frames, 512, [true; 4]);
        let b = play(&p, rate, frames, 100, [true, false, true, false]);
        assert_eq!(bits(&a.buses[0]), bits(&b.buses[0]));
        assert_eq!(bits(&a.buses[2]), bits(&b.buses[2]));
        assert!(b.buses[1].iter().all(|&x| x == 0.0));
        for (c, bus) in a.buses[..4].iter().enumerate() {
            assert!(peak(bus) > 0.01, "rate {rate}: bus {c} sounds");
        }
        // the drum outputs: some of each machine sound
        let all = play(&p, rate, frames, 512, [true; AUX_OUTPUTS]);
        assert_eq!(bits(&all.buses[0]), bits(&a.buses[0]));
        for (m, range) in [("808", TAP_808..15), ("909", 15..AUX_OUTPUTS)] {
            let sounding = all.buses[range].iter().filter(|b| peak(b) > 0.01).count();
            assert!(sounding > 0, "rate {rate}: some {m} outputs sound");
        }
    }
}

#[test]
fn a_device_alone_with_an_insert_is_its_share_of_the_mix() {
    // the 303-1 through the distortion, the 909 through the PCF, the 808 through the compressor
    for (song, c) in [("dist_a100_s64", 0), ("pcf_on_909", 3), ("comp_ch_808", 2)] {
        let p = with_song(song);
        let frames = 44_100 * 3;
        let out = play(&p, 44_100, frames, 256, [true; 4]);
        // the master gain, steady: `f32(2 T[master] + 1e-6)` smoothed to its fixed point, and
        // the channel's gain (level 100, centered: left and right alike) likewise
        let core = activate(&p, 44_100);
        let state = &core.audio().current().frame.state;
        let m = state.master as f64;
        let g = state.channels[c].gain_l as f64;
        assert_eq!(state.channels[c].gain_l, state.channels[c].gain_r);
        let bus = &out.buses[c];
        assert!(peak(bus) > 0.05, "{song}: the device sounds");
        // mono: the same signal on both sides
        for f in bus.chunks(2) {
            assert_eq!(f[0].to_bits(), f[1].to_bits());
        }
        for (o, other) in out.buses[..4].iter().enumerate() {
            if o != c {
                // an idle 303 outputs about 3e-6 (its amp adds 1e-6 every block, 0x1002494C)
                assert!(
                    peak(other) < 1e-5,
                    "{song}: bus {o} is silent: {}",
                    peak(other)
                );
            }
        }
        // the Mix is the guard plus the bus times the channel's gain, times the master gain,
        // truncated to int16 (the send is off, so the delay returns at most 1e-6 of it)
        let mut worst = 0;
        for (j, (&x, &mix)) in bus.iter().zip(&out.mix).enumerate() {
            let pre = (1e-6f32 as f64 + x as f64 * g) as f32;
            let want = to_i16((pre as f64 * m) as f32) as i32;
            let got = (mix * 32768.0) as i32;
            let d = (got - want).abs();
            worst = worst.max(d);
            assert!(
                d <= 1,
                "{song}: sample {j}: Mix {got}, bus times master {want}"
            );
        }
        eprintln!("{song}: master {m}, worst difference {worst} LSB");
    }
}

#[test]
fn a_device_output_is_before_its_level_pan_and_on_switch() {
    // the 303-1 through the distortion; its mixer channel 0: on d0c5, level d0c6, pan d0c7
    let frames = 44_100 * 2;
    let base = play(&with_song("dist_a100_s64"), 44_100, frames, 512, [true; 4]);
    assert!(peak(&base.buses[0]) > 0.05);
    for changes in [
        &[("d0c6", 40)][..],
        &[("d0c7", 0)],
        &[("d0c6", 127), ("d0c7", 127)],
        &[("d0c5", 0)],
    ] {
        let p = with_song("dist_a100_s64");
        for &(id, v) in changes {
            set(&p, id, v);
        }
        let out = play(&p, 44_100, frames, 512, [true; 4]);
        assert_eq!(
            bits(&base.buses[0]),
            bits(&out.buses[0]),
            "{changes:?}: the device output does not change"
        );
        assert_ne!(bits(&base.mix), bits(&out.mix), "{changes:?}: the Mix does");
        if changes == [("d0c5", 0)] {
            // the channel off: out of the Mix, still on its own output
            assert!(peak(&out.mix) < 1e-3, "the Mix is silent");
        }
    }
}

/// task-300: a device out of Mix-L/R (the 303-1, through the distortion, alone in its song, the
/// send off) leaves the Mix silent, and its own output as it was.
#[test]
fn a_device_out_of_the_mix_keeps_its_own_output() {
    let frames = 44_100 * 2;
    let base = play(&with_song("dist_a100_s64"), 44_100, frames, 512, [true; 4]);
    assert!(peak(&base.mix) > 0.05);
    let p = with_song("dist_a100_s64");
    let mut r = OutputRouting::default();
    r.to_mix[0] = false;
    p.set_routing(r);
    let out = play(&p, 44_100, frames, 512, [true; 4]);
    assert_eq!(bits(&base.buses[0]), bits(&out.buses[0]));
    assert!(
        peak(&out.mix) < 1e-3,
        "the Mix is silent: {}",
        peak(&out.mix)
    );
    // back in: the Mix again
    p.set_routing(OutputRouting::default());
    let back = play(&p, 44_100, frames, 512, [true; 4]);
    assert_eq!(bits(&base.mix), bits(&back.mix));
}

/// task-300: each sounding drum instrument out of its machine's bus: its own output and the
/// other drum outputs stay as they were, the machine's output and the Mix change.
#[test]
fn a_drum_instrument_out_of_its_bus_keeps_its_own_output() {
    let frames = 44_100;
    let p = with_song("full_mix");
    let base = play(&p, 44_100, frames, 512, [true; AUX_OUTPUTS]);
    let mut tried = 0;
    for k in TAP_808..AUX_OUTPUTS {
        if peak(&base.buses[k]) < 0.01 {
            continue;
        }
        tried += 1;
        let mut bits_on = OutputRouting::default().to_bits();
        bits_on &= !(1 << k);
        let p = with_song("full_mix");
        p.set_routing(OutputRouting::from_bits(bits_on));
        let out = play(&p, 44_100, frames, 512, [true; AUX_OUTPUTS]);
        for j in TAP_808..AUX_OUTPUTS {
            assert_eq!(
                bits(&base.buses[j]),
                bits(&out.buses[j]),
                "bus {k} off: bus {j}"
            );
        }
        let machine = if k < 15 { 2 } else { 3 };
        assert_ne!(
            bits(&base.buses[machine]),
            bits(&out.buses[machine]),
            "bus {k} off"
        );
        assert_ne!(bits(&base.mix), bits(&out.mix), "bus {k} off");
        // the routing is in the state
        assert_eq!(p.routing(), OutputRouting::from_bits(bits_on));
    }
    assert!(tried >= 4, "{tried} drum outputs sound");
}

/// task-358: `frames` more host frames of `core` in buffers of `buf` frames, every bus
/// connected, the host playing.
fn more(p: &OrbParams, core: &mut Core, frames: usize, buf: usize) -> Out {
    let (mut l, mut r) = (vec![0f32; frames], vec![0f32; frames]);
    let mut buses = vec![vec![f32::NAN; frames]; 2 * AUX_OUTPUTS];
    let values = p.values();
    let mut pos = 0;
    while pos < frames {
        let end = (pos + buf).min(frames);
        let mut it = buses.iter_mut();
        let mut aux: AuxOut = std::array::from_fn(|_| {
            let (bl, br) = (it.next().unwrap(), it.next().unwrap());
            Some([&mut bl[pos..end], &mut br[pos..end]])
        });
        core.process_aux(
            &mut l[pos..end],
            &mut r[pos..end],
            &mut aux,
            &values,
            &PLAYING,
            &[],
        );
        pos = end;
    }
    let inter = |a: &[f32], b: &[f32]| a.iter().zip(b).flat_map(|(&x, &y)| [x, y]).collect();
    Out {
        mix: inter(&l, &r),
        buses: buses.chunks(2).map(|p| inter(&p[0], &p[1])).collect(),
    }
}

/// task-358: the routing of the preview tests: the 303-1 and the 808 out of Mix-L/R, the
/// 808's BD and the 909's SD and CP out of their machine's bus.
fn routed() -> OutputRouting {
    let mut r = OutputRouting::default();
    r.to_mix[0] = false;
    r.to_mix[2] = false;
    r.to_808[0] = false;
    r.to_909[1] = false;
    r.to_909[6] = false;
    r
}

/// task-358: the preview ignores Output Routing. With devices out of the Mix and drum
/// instruments out of their bus, the preview's Mix is bit-identical to the default routing's
/// and every aux output is silent, at 44.1 kHz and resampled; the routing stays as it was.
/// Leaving the preview, the routing applies again: the buses sound and the Mix changes.
#[test]
fn the_preview_plays_everything_in_the_mix_and_silences_the_buses() {
    for rate in [44_100, 48_000] {
        let frames = rate as usize;
        let mut runs = vec![];
        for r in [OutputRouting::default(), routed()] {
            let p = with_song("full_mix");
            p.set_routing(r);
            p.set_preview(true);
            let mut core = activate(&p, rate);
            let preview = more(&p, &mut core, frames, 333);
            assert!(core.previewing());
            // the routing itself is not changed
            assert_eq!(p.routing(), r);
            p.set_preview(false);
            let after = more(&p, &mut core, frames, 333);
            assert!(!core.previewing());
            runs.push((preview, after));
        }
        let [(d, d_after), (o, o_after)] = &runs[..] else {
            unreachable!()
        };
        assert!(peak(&d.mix) > 0.05, "rate {rate}: the preview sounds");
        assert_eq!(
            bits(&d.mix),
            bits(&o.mix),
            "rate {rate}: the Mix as fully checked"
        );
        for (k, (a, b)) in d.buses.iter().zip(&o.buses).enumerate() {
            assert!(a.iter().chain(b).all(|&x| x == 0.0), "rate {rate}: bus {k}");
        }
        // after the preview: the buses again, the same whatever the routing but for the
        // drum machines' outputs, which lose the instruments out of their bus
        for (k, (a, b)) in d_after.buses.iter().zip(&o_after.buses).enumerate() {
            if k < 4 {
                assert!(peak(a) > 0.01, "rate {rate}: bus {k} sounds again");
            }
            if k == 2 || k == 3 {
                assert_ne!(bits(a), bits(b), "rate {rate}: bus {k}");
            } else {
                assert_eq!(bits(a), bits(b), "rate {rate}: bus {k}");
            }
        }
        for k in [TAP_808, TAP_808 + 11 + 1, TAP_808 + 11 + 6] {
            assert!(
                peak(&o_after.buses[k]) > 0.01,
                "rate {rate}: bus {k} sounds"
            );
        }
        assert_ne!(bits(&d_after.mix), bits(&o_after.mix), "rate {rate}");
    }
}

/// task-358: entering the preview, a device that sat out of the Mix while its level changed
/// enters at its new level, not gliding from the gains it froze (quirk Q-6): its gains are
/// snapped to their targets, and the preview's Mix is within one LSB of a run where the
/// device never left the Mix. Leaving the preview, it leaves the Mix again, its gains frozen
/// where the preview left them.
#[test]
fn a_device_out_of_the_mix_enters_the_preview_at_its_level() {
    let half = 44_100 / 2;
    let mut runs = vec![];
    for r in [OutputRouting::default(), routed()] {
        // the 303-1 through the distortion, alone, the send off
        let p = with_song("dist_a100_s64");
        p.set_routing(r);
        let mut core = activate(&p, 44_100);
        let before = more(&p, &mut core, half, 256);
        // its level from 100 to 40 (mixer channel 0, d0c6), long enough before the preview
        // for the smoothing to settle (0.93^k below 2^-24 takes 230 blocks, 0.33 s)
        set(&p, "d0c6", 40);
        let level = more(&p, &mut core, 2 * half, 256);
        let ch = core.audio().current().frame.state.channels[0];
        if !r.to_mix[0] {
            // frozen at level 100's gains
            assert!(ch.gain_l > 1.5 * ch.target_l, "{ch:?}");
        }
        p.set_preview(true);
        // the entry block: the gains at the targets
        let entry = more(&p, &mut core, 64, 64);
        let ch = core.audio().current().frame.state.channels[0];
        assert!((ch.gain_l - ch.target_l).abs() < 1e-6, "{ch:?}");
        assert!((ch.gain_r - ch.target_r).abs() < 1e-6, "{ch:?}");
        let preview = more(&p, &mut core, half, 256);
        p.set_preview(false);
        let exit = more(&p, &mut core, 64, 64);
        let frozen = core.audio().current().frame.state.channels[0];
        let after = more(&p, &mut core, half, 256);
        let ch = core.audio().current().frame.state.channels[0];
        if !r.to_mix[0] {
            assert_eq!((ch.gain_l, ch.gain_r), (frozen.gain_l, frozen.gain_r));
        }
        runs.push([before, level, entry, preview, exit, after]);
    }
    let [d, o] = &runs[..] else { unreachable!() };
    // before the preview: the Mix silent without the 303-1
    assert!(peak(&d[1].mix) > 0.05);
    assert!(peak(&o[1].mix) < 1e-3, "{}", peak(&o[1].mix));
    // the preview, from the entry block on: the Mix as if the 303-1 had stayed in it
    for part in 2..4 {
        let worst = d[part]
            .mix
            .iter()
            .zip(&o[part].mix)
            .map(|(a, b)| ((a - b) * 32768.0).abs())
            .fold(0.0, f32::max);
        assert!(worst <= 1.0, "part {part}: {worst} LSB");
    }
    assert!(peak(&d[3].mix) > 0.003, "{}", peak(&d[3].mix));
    // after it: out of the Mix again
    assert!(peak(&o[5].mix) < 1e-3, "{}", peak(&o[5].mix));
    assert!(peak(&d[5].mix) > 0.003);
    // the device's own output: silent in the preview, the same whatever the routing
    for part in 0..6 {
        let (a, b) = (&d[part].buses[0], &o[part].buses[0]);
        assert_eq!(bits(a), bits(b), "part {part}");
        if part == 3 {
            assert!(a.iter().all(|&x| x == 0.0));
        }
    }
    assert!(peak(&o[5].buses[0]) > 0.05);
}

/// task-364: the routing of a device out of Mix-L/R, its Delay box checked or not.
fn delay_routing(c: usize, delay: bool) -> OutputRouting {
    let mut r = OutputRouting::default();
    r.to_mix[c] = false;
    r.delay_to_mix[c] = delay;
    r
}

/// task-364: a device alone in its song and sending to the delay (the 303-1 in `delay_303`, the
/// 808's clap panned hard left in `delay_pan0`) out of Mix-L/R: with its Delay box checked its
/// echoes are in the Mix and its bus is its dry tap on both sides; unchecked,
/// the Mix is silent and the echoes are on its bus, the left and right echo on each side. The
/// Mix with the echoes in it is the silent Mix plus the echoes times the master gain within
/// the int16 output's truncation, at 44.1 kHz and resampled; the other buses do not change.
#[test]
fn a_device_with_its_delay_unchecked_has_its_echoes_on_its_own_output() {
    for (song, c, rate) in [
        ("delay_303", 0, 44_100),
        ("delay_303", 0, 48_000),
        ("delay_pan0", 2, 44_100),
    ] {
        let frames = rate as usize * 3;
        let run = |delay: bool| {
            let p = with_song(song);
            p.set_routing(delay_routing(c, delay));
            let mut core = activate(&p, rate);
            let out = more(&p, &mut core, frames, 512);
            // the master gain, settled (0x100138AE)
            (out, core.audio().current().frame.state.master as f64)
        };
        let ((shared, m), (own, _)) = (run(true), run(false));
        assert!(peak(&shared.mix) > 0.02, "{song}: the echoes in the Mix");
        assert!(peak(&own.mix) < 1e-3, "{song}: the Mix: {}", peak(&own.mix));
        // with the Delay checked the bus is the dry tap on both sides
        let dry = &shared.buses[c];
        assert!(dry.chunks(2).all(|f| f[0].to_bits() == f[1].to_bits()));
        let echo: Vec<f32> = own.buses[c].iter().zip(dry).map(|(a, b)| a - b).collect();
        assert!(peak(&echo) > 0.01, "{song}: the echoes on the bus");
        for k in (0..AUX_OUTPUTS).filter(|&k| k != c) {
            assert_eq!(
                bits(&shared.buses[k]),
                bits(&own.buses[k]),
                "{song}: bus {k}"
            );
        }
        assert!((0.3..1.0).contains(&m), "{song}: master gain {m}");
        let worst = shared
            .mix
            .iter()
            .zip(&own.mix)
            .zip(&echo)
            .map(|((&s, &o), &e)| ((s as f64 - o as f64 - m * e as f64) * 32768.0).abs())
            .fold(0.0, f64::max);
        assert!(worst <= 2.5, "{song} at {rate}: {worst} LSB");
        if song == "delay_pan0" {
            // panned hard left: the echoes on the left side
            let side =
                |s: usize| peak(&echo.iter().skip(s).step_by(2).copied().collect::<Vec<_>>());
            assert!(side(0) > 100.0 * side(1), "{} {}", side(0), side(1));
        }
    }
}

/// task-364: the preview ignores the Delay boxes as it ignores the rest of the routing: with
/// the 303-1 out of the Mix and its Delay unchecked, its Mix is bit-identical to the default
/// routing's and every bus is silent; after it, the echoes are on the 303-1's bus again.
#[test]
fn the_preview_ignores_the_delay_boxes() {
    let frames = 44_100;
    let mut runs = vec![];
    for r in [OutputRouting::default(), delay_routing(0, false)] {
        let p = with_song("delay_303");
        p.set_routing(r);
        p.set_preview(true);
        let mut core = activate(&p, 44_100);
        let preview = more(&p, &mut core, frames, 333);
        p.set_preview(false);
        let after = more(&p, &mut core, frames, 333);
        runs.push((preview, after));
    }
    let [(d, d_after), (o, o_after)] = &runs[..] else {
        unreachable!()
    };
    assert!(peak(&d.mix) > 0.02);
    assert_eq!(bits(&d.mix), bits(&o.mix));
    assert!(o.buses.iter().flatten().all(|&x| x == 0.0));
    // the echoes of the preview ring out in the Mix, the new ones are on the bus
    assert_ne!(bits(&d_after.mix), bits(&o_after.mix));
    let echo: Vec<f32> = (o_after.buses[0].iter().zip(&d_after.buses[0]))
        .map(|(a, b)| a - b)
        .collect();
    assert!(peak(&echo) > 0.01);
}
