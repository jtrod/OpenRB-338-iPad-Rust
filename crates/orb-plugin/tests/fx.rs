//! task-351: ReBirth's effects as plugins of their own (`docs/plugin.md` section 14).
//!
//! - AC 2: the PCF, the distortion and the compressor process each side separately, and on a mono
//!   input each side is the instrument's insert on that signal sample for sample: the instrument's
//!   per-device output with the insert on equals the effect plugin's output on the same output with
//!   the insert off.
//! - AC 3: the delay, a send effect (the user's decision of 2026-12-02), outputs only the echoes of
//!   the mono mix, panned by its pan, no dry signal; on a mono input they are the engine delay's
//!   return.
//! - AC 4: the PCF's step and the delay's time follow the host's tempo and position.
//! - The latency, the resampled path, the parameter list.

mod common;

use common::{activate, set, with_song};
use orb_engine::frame::{Block, BlockContext, GUARD, InsertEffect, SendEffect, SongDevice};
use orb_engine::seq::{TEMPO_STEP, trunc};
use orb_plugin::core::{AUX_OUTPUTS, AuxOut, HostTransport};
use orb_plugin::fx::{
    BLOCK, DEFAULT_TEMPO, Effect, FxCore, FxParams, FxShared, MAX_PARAMS, SETTLE,
};
use orb_plugin::instance::{OrbParams, tables};
use orb_plugin::params;

const EFFECTS: [Effect; 4] = [
    Effect::Pcf,
    Effect::Distortion,
    Effect::Delay,
    Effect::Compressor,
];

/// The host's transport at host frame `f`: playing at `bpm` from beat `start`.
fn rolling(bpm: f64, start: f64, rate: u32, f: i64) -> HostTransport {
    HostTransport {
        playing: true,
        tempo: Some(bpm),
        pos_beats: Some(start + f as f64 * bpm / 60.0 / rate as f64),
    }
}

/// The effect's default values.
fn defaults(e: Effect) -> [i32; MAX_PARAMS] {
    let mut v = [0; MAX_PARAMS];
    for (x, f) in v.iter_mut().zip(e.params()) {
        *x = f.spec.default as i32;
    }
    v
}

/// The value of the parameter `id` of the effect set to `x` in `v`.
fn with(mut v: [i32; MAX_PARAMS], id: &str, x: i32) -> [i32; MAX_PARAMS] {
    let i = EFFECTS
        .iter()
        .find_map(|e| e.params().iter().position(|f| f.id == id))
        .unwrap_or_else(|| panic!("no parameter {id}"));
    v[i] = x;
    v
}

/// Runs `core` over `l`, `r` in calls of `buf` frames, the transport of each call from
/// `transport(first frame)`.
fn run(
    core: &mut FxCore,
    l: &mut [f32],
    r: &mut [f32],
    buf: usize,
    values: &[i32; MAX_PARAMS],
    transport: impl Fn(i64) -> HostTransport,
) {
    let mut pos = 0;
    while pos < l.len() {
        let end = (pos + buf).min(l.len());
        core.process(
            &mut l[pos..end],
            &mut r[pos..end],
            values,
            &transport(pos as i64),
        );
        pos = end;
    }
}

/// A test signal: a decaying noise burst every 5000 frames over a slow sine, `seed` choosing
/// the noise.
fn signal(n: usize, seed: u32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(2_654_435_761).max(1);
    (0..n)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let noise = (s as f64 / u32::MAX as f64) * 2.0 - 1.0;
            let env = (-((i % 5000) as f64) / 800.0).exp();
            (0.6 * noise * env + 0.2 * (i as f64 * 0.013).sin()) as f32
        })
        .collect()
}

/// The first frame where `a` and `b` differ in their bits, with both values; `None` when they
/// are equal (and as long).
fn diff(a: &[f32], b: &[f32]) -> Option<(usize, f32, f32)> {
    if a.len() != b.len() {
        return Some((a.len().min(b.len()), f32::NAN, f32::NAN));
    }
    let i = a
        .iter()
        .zip(b)
        .position(|(x, y)| x.to_bits() != y.to_bits())?;
    Some((i, a[i], b[i]))
}

/// The PCF, the distortion and the compressor each run one engine object per side: the left
/// output is the left input through an object driven as the plugin drives it (the settle, then
/// a block per 64 frames at the host's tick), the right the right through another, whatever
/// the other side carries; and with L = R the two sides are equal.
#[test]
fn each_side_is_its_own_engine_object() {
    let n = 44_100 * 2;
    let bpm = 120.0;
    let cases = [
        (
            Effect::Pcf,
            with(
                with(defaults(Effect::Pcf), "pcf.wave", 0),
                "pcf.resonance",
                100,
            ),
        ),
        (
            Effect::Distortion,
            with(defaults(Effect::Distortion), "dist.shape", 64),
        ),
        (
            Effect::Compressor,
            with(defaults(Effect::Compressor), "comp.ratio", 120),
        ),
    ];
    for (e, values) in cases {
        let (a, b) = (signal(n, 1), signal(n, 2));
        // the reference: one engine object fed the left input alone, as the plugin drives it
        let reference = |x: &[f32]| -> Vec<f32> {
            let t = tables();
            let mut unit: Box<dyn InsertEffect> = match e {
                Effect::Pcf => Box::new(orb_engine::pcf::Pcf::new()),
                Effect::Distortion => Box::new(orb_engine::dist::Distortion::new()),
                _ => Box::new(orb_engine::comp::Compressor::new()),
            };
            // the engine's controllers (not the plugin's own send and link)
            for (f, &v) in e.params().iter().zip(&values) {
                if f.ctrl < 0x80 {
                    unit.set_param(f.ctrl, v as u8);
                }
            }
            let mut mi = 0;
            let mut blocks = 0u64;
            let mut block = |unit: &mut Box<dyn InsertEffect>, b: &mut Block, tick: i32| {
                mi = (mi + 23) & 63;
                let ctx = BlockContext {
                    tables: &t,
                    meter_index: mi,
                    tempo: DEFAULT_TEMPO,
                    tick,
                    stack_word: None,
                };
                if blocks.is_multiple_of(16) {
                    unit.update(&ctx);
                }
                blocks += 1;
                unit.process(b, &ctx);
            };
            for _ in 0..SETTLE {
                block(&mut unit, &mut [0.0; BLOCK], 0);
            }
            let inc = DEFAULT_TEMPO as f64 * TEMPO_STEP;
            let mut out = vec![0.0f32; x.len()];
            for (m, chunk) in x.chunks(BLOCK).enumerate() {
                if chunk.len() < BLOCK {
                    break;
                }
                let host = (m * BLOCK) as f64 * bpm / 60.0 / 44_100.0 * 192.0;
                let mut b: Block = chunk.try_into().unwrap();
                block(&mut unit, &mut b, trunc(host + inc));
                let at = (m + 1) * BLOCK;
                let end = (at + BLOCK).min(out.len());
                if at < end {
                    out[at..end].copy_from_slice(&b[..end - at]);
                }
            }
            out
        };
        let shared = std::sync::Arc::new(FxShared::default());
        let mut core = FxCore::new(e, 44_100, &values, shared);
        assert_eq!(core.latency(), 64);
        let (mut l, mut r) = (a.clone(), b.clone());
        run(&mut core, &mut l, &mut r, 333, &values, |f| {
            rolling(bpm, 0.0, 44_100, f)
        });
        let want_l = reference(&a);
        let want_r = reference(&b);
        assert_eq!(diff(&l, &want_l), None, "{e:?}: the left side");
        assert_eq!(diff(&r, &want_r), None, "{e:?}: the right side");
        assert!(l != a, "{e:?}: the effect changes the signal");
        // mono: both sides equal, and the same as the left of the stereo run
        let shared = std::sync::Arc::new(FxShared::default());
        let mut core = FxCore::new(e, 44_100, &values, shared);
        let (mut l, mut r) = (a.clone(), a.clone());
        run(&mut core, &mut l, &mut r, 64, &values, |f| {
            rolling(bpm, 0.0, 44_100, f)
        });
        assert_eq!(diff(&l, &r), None, "{e:?}: mono");
        assert_eq!(diff(&l, &want_l), None, "{e:?}: mono is the left side");
    }
}

/// The host frames the instrument's host stays stopped before it plays (3 s): the instrument's
/// inserts run on silence from its own settle on (the mixer's first update, block 6 of the
/// settle, routes them) until they hold the state the plugin's longer settle gives them
/// (the PCF's envelope and cutoff smoother have converged; with 250 blocks they had not, and
/// the PCF differed for the first 1.7 s).
const STOPPED: usize = 44_100 * 3;

/// An instance of the diag song `song` with the parameters `edits` in Latch Pattern Mode, its
/// host stopped for [`STOPPED`] frames and then rolling at 120 BPM from beat 0, in calls of
/// 256 frames: the four per-device outputs (their left sides).
fn device_outputs(song: &str, edits: &[(&str, i32)], frames: usize) -> [Vec<f32>; 4] {
    let p = with_song(song);
    for &(id, v) in edits {
        set(&p, id, v);
    }
    let mut core = activate(&p, 44_100);
    let (mut l, mut r) = (vec![0f32; frames], vec![0f32; frames]);
    let mut buses = vec![vec![0f32; frames]; 8];
    let values = p.values();
    let mut pos = 0;
    while pos < frames {
        let end = (pos + 256)
            .min(frames)
            .min(if pos < STOPPED { STOPPED } else { frames });
        let mut it = buses.iter_mut();
        let mut aux: AuxOut = std::array::from_fn(|c| {
            if c < 4 {
                let (bl, br) = (it.next().unwrap(), it.next().unwrap());
                Some([&mut bl[pos..end], &mut br[pos..end]])
            } else {
                None
            }
        });
        assert_eq!(aux.len(), AUX_OUTPUTS);
        let t = if pos < STOPPED {
            HostTransport {
                playing: false,
                tempo: Some(120.0),
                pos_beats: Some(0.0),
            }
        } else {
            rolling(120.0, 0.0, 44_100, (pos - STOPPED) as i64)
        };
        core.process_aux(
            &mut l[pos..end],
            &mut r[pos..end],
            &mut aux,
            &values,
            &t,
            &[],
        );
        pos = end;
    }
    let mut it = buses.into_iter().step_by(2);
    std::array::from_fn(|_| it.next().unwrap())
}

/// The effect's values as the instrument `p` holds them (its controllers' parameters).
fn values_of(e: Effect, p: &OrbParams) -> [i32; MAX_PARAMS] {
    let mut v = defaults(e);
    for (x, f) in v.iter_mut().zip(e.params()) {
        if let Some(q) = p.param(&params::id(f.spec.target)) {
            *x = q.value();
        }
    }
    v
}

/// AC 2: on a mono input each side is ReBirth's insert. The instrument plays a diag song with
/// an insert on a channel, and the same song with the insert taken off the channel; the effect
/// plugin with the song's settings on the second's per-device output (L = R) gives the first's
/// per-device output sample for sample, 64 frames later (its latency), on both sides. The
/// plugin's host is the instrument's one block (its latency) earlier, as the audio it gets is:
/// at beat 0 while the instrument's is stopped there, then rolling.
#[test]
fn a_mono_input_is_the_instruments_insert() {
    let frames = STOPPED + 44_100 * 3;
    // (effect, song, edits, channel, the parameter that takes the insert off the channel); the
    // PCF's waves within the plugin's 0..54 (the diag songs' 64 reads past the patterns)
    type Case<'a> = (Effect, &'a str, &'a [(&'a str, i32)], usize, (&'a str, i32));
    let cases: [Case; 4] = [
        (Effect::Distortion, "dist_a100_s64", &[], 0, ("d0c9", 0)),
        (Effect::Pcf, "pcf_lp_wave0", &[], 2, ("d0c2", 0)),
        (
            Effect::Pcf,
            "pcf_bp_freq10_res100",
            &[("d7c4", 10)],
            0,
            ("d0c2", 0),
        ),
        (Effect::Compressor, "comp_ch_808", &[], 2, ("d0c1", 0)),
    ];
    for (e, song, edits, c, off) in cases {
        let on = device_outputs(song, edits, frames);
        let mut dry_edits = edits.to_vec();
        dry_edits.push(off);
        let dry = device_outputs(song, &dry_edits, frames);
        assert!(common::peak(&dry[c]) > 0.01, "{song}: the device plays");
        assert_ne!(diff(&on[c], &dry[c]), None, "{song}: the insert acts");
        let p = with_song(song);
        for &(id, v) in edits {
            set(&p, id, v);
        }
        let values = values_of(e, &p);
        let shared = std::sync::Arc::new(FxShared::default());
        let mut core = FxCore::new(e, 44_100, &values, shared);
        let (mut l, mut r) = (dry[c].clone(), dry[c].clone());
        run(&mut core, &mut l, &mut r, 100, &values, |f| {
            let at = f - 64 - STOPPED as i64;
            if at < 0 {
                HostTransport {
                    playing: true,
                    tempo: Some(120.0),
                    pos_beats: Some(0.0),
                }
            } else {
                rolling(120.0, 0.0, 44_100, at)
            }
        });
        assert_eq!(diff(&l, &r), None, "{song}: L = R");
        assert_eq!(
            diff(&l[64..], &on[c][..frames - 64]),
            None,
            "{song}: the plugin against the instrument's insert"
        );
    }
}

/// AC 3: the delay, a send effect. Its output is the engine delay's return on the mono mix
/// `(L + R) / 2` and nothing else: an engine delay object fed the send bus `f32(m * g + 1e-6)`
/// with the reference gain `g = f32(T[127] * T[127] + 1e-6)` (a channel at level 127 with its
/// DELAY knob at 127, 0x10012CCD), adding its echoes into silence, is the plugin's output sample
/// for sample; an impulse gives no dry sample, and its first echo comes the delay's length (3
/// sixteenths at 120 BPM: 16537 frames) after it, panned by the delay's pan.
#[test]
fn the_delay_returns_the_echoes_of_the_mono_mix() {
    let e = Effect::Delay;
    let n = 44_100 * 3;
    let values = with(defaults(e), "delay.feedback", 100);
    let (a, b) = (signal(n, 3), signal(n, 4));
    let reference = {
        let t = tables();
        let mut d = orb_engine::delay::Delay::new(orb_engine::process::ProcessState::new());
        d.reset();
        for (f, &v) in e.params().iter().zip(&values) {
            if f.ctrl < 0x80 {
                d.set_param(f.ctrl, v as u8);
            }
        }
        let g = (t.level[127] as f64 * t.level[127] as f64 + GUARD as f64) as f32;
        assert_eq!(g, orb_plugin::fx::SEND_GAIN);
        assert_eq!(g, orb_plugin::fx::send_gain(&t));
        let g = g as f64;
        let mut send: Block = [GUARD; BLOCK];
        let mut mi = 0;
        let mut block = |d: &mut orb_engine::delay::Delay, l: &mut Block, r: &mut Block| {
            for ((s, &x), &y) in send.iter_mut().zip(l.iter()).zip(r.iter()) {
                *s = ((x as f64 + y as f64) * 0.5 * g + *s as f64) as f32;
            }
            mi = (mi + 23) & 63;
            // a send effect: the echoes only
            l.fill(0.0);
            r.fill(0.0);
            let ctx = BlockContext {
                tables: &t,
                meter_index: mi,
                tempo: DEFAULT_TEMPO,
                tick: 0,
                stack_word: None,
            };
            d.process(&mut send, l, r, &ctx);
        };
        for _ in 0..SETTLE {
            block(&mut d, &mut [0.0; BLOCK], &mut [0.0; BLOCK]);
        }
        let (mut ol, mut or) = (vec![0f32; n], vec![0f32; n]);
        for m in 0..n / BLOCK - 1 {
            let mut l: Block = a[m * BLOCK..(m + 1) * BLOCK].try_into().unwrap();
            let mut r: Block = b[m * BLOCK..(m + 1) * BLOCK].try_into().unwrap();
            block(&mut d, &mut l, &mut r);
            ol[(m + 1) * BLOCK..(m + 2) * BLOCK].copy_from_slice(&l);
            or[(m + 1) * BLOCK..(m + 2) * BLOCK].copy_from_slice(&r);
        }
        (ol, or)
    };
    let shared = std::sync::Arc::new(FxShared::default());
    let mut core = FxCore::new(e, 44_100, &values, shared);
    let (mut l, mut r) = (a.clone(), b.clone());
    // no tempo from the host: 120 BPM
    run(&mut core, &mut l, &mut r, 500, &values, |_| {
        HostTransport::default()
    });
    let k = n / BLOCK * BLOCK;
    assert_eq!(diff(&l[..k], &reference.0[..k]), None, "left");
    assert_eq!(diff(&r[..k], &reference.1[..k]), None, "right");

    // an impulse: nothing at the latency (no dry), the first echo the length later, panned
    for (pan, louder) in [(64, None), (0, Some(true)), (127, Some(false))] {
        let values = with(with(defaults(e), "delay.pan", pan), "delay.feedback", 0);
        let shared = std::sync::Arc::new(FxShared::default());
        let mut core = FxCore::new(e, 44_100, &values, shared);
        let mut l = vec![0f32; n];
        l[1000] = 1.0;
        let mut r = l.clone();
        run(&mut core, &mut l, &mut r, 512, &values, |_| {
            HostTransport::default()
        });
        // (the line's silence is the 1e-6 guard)
        assert!(
            l[1064].abs() < 1e-5 && r[1064].abs() < 1e-5,
            "pan {pan}: no dry sample"
        );
        let echo = 1064 + 16_537;
        let (el, er) = (l[echo], r[echo]);
        let rest = l
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != 1064 && i != echo)
            .fold(0f32, |m, (_, v)| m.max(v.abs()));
        assert!(el.max(er) > 0.3, "pan {pan}: the echo at {echo}: {el} {er}");
        assert!(rest < 1e-4, "pan {pan}: nothing else, {rest}");
        match louder {
            None => assert_eq!(el, er, "centered"),
            Some(left) => assert_eq!(el > er, left, "pan {pan}: {el} {er}"),
        }
    }
}

/// AC 4: the PCF's steps follow the host's position: a bar later the same, a beat later not;
/// and with the host stopped the clock runs free. The delay's time follows the host's tempo.
#[test]
fn the_pcf_and_the_delay_follow_the_host() {
    let n = 44_100 * 2;
    let e = Effect::Pcf;
    let values = with(defaults(e), "pcf.wave", 0);
    let input = vec![0.25f32; n];
    let render = |t: &dyn Fn(i64) -> HostTransport| {
        let shared = std::sync::Arc::new(FxShared::default());
        let mut core = FxCore::new(e, 44_100, &values, shared);
        let (mut l, mut r) = (input.clone(), input.clone());
        run(&mut core, &mut l, &mut r, 256, &values, t);
        l
    };
    let bar0 = render(&|f| rolling(120.0, 0.0, 44_100, f));
    let bar1 = render(&|f| rolling(120.0, 4.0, 44_100, f));
    let beat1 = render(&|f| rolling(120.0, 1.0, 44_100, f));
    let stopped = render(&|_| HostTransport {
        playing: false,
        tempo: Some(120.0),
        pos_beats: Some(0.0),
    });
    assert_eq!(diff(&bar0, &bar1), None, "a bar later the same steps");
    assert_ne!(diff(&bar0, &beat1), None, "a beat later other steps");
    // stopped, the clock runs free from 0 at the tempo: the steps come as when rolling
    // from 0, a block (its advance) apart at most
    let peak = |x: &[f32]| x.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak(&stopped[44_100..]) > 0.01, "the PCF runs");

    // the delay's length from the host's tempo: 3 sixteenths at 140 BPM is 14175 frames
    let e = Effect::Delay;
    let values = with(defaults(e), "delay.feedback", 0);
    let shared = std::sync::Arc::new(FxShared::default());
    let mut core = FxCore::new(e, 44_100, &values, shared);
    let mut l = vec![0f32; n];
    l[2000] = 1.0;
    let mut r = l.clone();
    run(&mut core, &mut l, &mut r, 128, &values, |f| {
        rolling(140.0, 0.0, 44_100, f)
    });
    let len = orb_engine::delay::length(140_000, 3, 1) as usize;
    assert_eq!(len, 14_175);
    assert!(l[2064 + len] > 0.3, "the echo at the host tempo's length");
}

/// At another host rate the input goes to 44.1 kHz and back: with the effect off a sine comes
/// out as it went in, delayed by the reported latency.
#[test]
fn another_rate_is_resampled_with_its_latency() {
    for rate in [48_000u32, 96_000, 22_050] {
        for e in EFFECTS {
            let values = with(defaults(e), &format!("{}.on", e.section()), 0);
            let shared = std::sync::Arc::new(FxShared::default());
            let mut core = FxCore::new(e, rate, &values, shared);
            let lat = core.latency() as usize;
            assert!(lat > 64, "{e:?} at {rate}: {lat}");
            let n = rate as usize;
            let f = 440.0 / rate as f64;
            let x: Vec<f32> = (0..n)
                .map(|i| (0.5 * (2.0 * std::f64::consts::PI * f * i as f64).sin()) as f32)
                .collect();
            let (mut l, mut r) = (x.clone(), x.clone());
            run(&mut core, &mut l, &mut r, 300, &values, |_| {
                HostTransport::default()
            });
            assert_eq!(diff(&l, &r), None);
            if e == Effect::Delay {
                // a send effect off returns nothing (its echoes at 44.1 kHz:
                // another_rate_runs_the_effect_as_44_1_khz)
                let peak = l.iter().fold(0f32, |m, v| m.max(v.abs()));
                assert!(peak < 1e-4, "the Delay off at {rate}: {peak}");
                continue;
            }
            // the rounded-up latency leaves a fraction of a frame, which a 440 Hz sine shows
            // as a small difference
            let worst = (lat + 2000..n)
                .map(|j| (l[j] - x[j - lat]).abs())
                .fold(0f32, f32::max);
            assert!(worst < 0.03, "{e:?} at {rate}: {worst}");
        }
    }
}

/// The parameters of each plugin: their ids (the host's automation and state keys, permanent
/// once released), names and ranges, as `tests/fx_param_ids.txt` lists them.
#[test]
fn the_parameters_are_the_list() {
    let mut s = String::new();
    for e in EFFECTS {
        let p = FxParams::new(e);
        for (f, q) in e.params().iter().zip(p.params()) {
            s.push_str(&format!(
                "{}\t{}\t{}\t{}..{}\t{}\t{}\n",
                e.name(),
                f.id,
                e.param_name(f),
                f.spec.min,
                f.spec.max,
                f.spec.default,
                if q.is_continuous() {
                    "continuous"
                } else {
                    "stepped"
                },
            ));
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fx_param_ids.txt");
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(s, want, "the effect plugins' parameters changed:\n{s}");
}

/// task-356: with Stereo Link on, OpenRB-338 Compressor is ReBirth's master compressor
/// (0x10013883): one engine `Compressor` run by `process_stereo` on both sides (one detector
/// over L and R, one gain), driven as the plugin drives it (the settle, then a block per 64
/// frames), sample for sample on both sides; and it differs from the per-side mode on a stereo
/// input whose sides differ.
#[test]
fn the_linked_compressor_is_the_master_compressor() {
    let n = 44_100 * 2;
    let e = Effect::Compressor;
    let values = with(
        with(with(defaults(e), "comp.ratio", 120), "comp.threshold", 30),
        "comp.link",
        1,
    );
    // a loud left side and a quiet right side: their own gains would differ
    let a = signal(n, 3);
    let b: Vec<f32> = signal(n, 4).iter().map(|x| x * 0.2).collect();
    let t = tables();
    let mut unit = orb_engine::comp::Compressor::new();
    for (f, &v) in e.params().iter().zip(&values) {
        if f.ctrl < 0x80 {
            <orb_engine::comp::Compressor as SongDevice>::set_param(&mut unit, f.ctrl, v as u8);
        }
    }
    let mut mi = 0;
    let mut blocks = 0u64;
    let mut block = |unit: &mut orb_engine::comp::Compressor, l: &mut Block, r: &mut Block| {
        mi = (mi + 23) & 63;
        let ctx = BlockContext {
            tables: &t,
            meter_index: mi,
            tempo: DEFAULT_TEMPO,
            tick: 0,
            stack_word: None,
        };
        if blocks.is_multiple_of(16) {
            unit.update(&ctx);
        }
        blocks += 1;
        unit.process_stereo(l, r, &ctx);
    };
    for _ in 0..SETTLE {
        block(&mut unit, &mut [0.0; BLOCK], &mut [0.0; BLOCK]);
    }
    let (mut want_l, mut want_r) = (vec![0.0f32; n], vec![0.0f32; n]);
    for (m, (ca, cb)) in a.chunks(BLOCK).zip(b.chunks(BLOCK)).enumerate() {
        if ca.len() < BLOCK {
            break;
        }
        let mut l: Block = ca.try_into().unwrap();
        let mut r: Block = cb.try_into().unwrap();
        block(&mut unit, &mut l, &mut r);
        let at = (m + 1) * BLOCK;
        let end = (at + BLOCK).min(n);
        if at < end {
            want_l[at..end].copy_from_slice(&l[..end - at]);
            want_r[at..end].copy_from_slice(&r[..end - at]);
        }
    }
    let shared = std::sync::Arc::new(FxShared::default());
    let mut core = FxCore::new(e, 44_100, &values, shared);
    let (mut l, mut r) = (a.clone(), b.clone());
    run(&mut core, &mut l, &mut r, 333, &values, |_| {
        HostTransport::default()
    });
    assert_eq!(diff(&l, &want_l), None, "linked: the left side");
    assert_eq!(diff(&r, &want_r), None, "linked: the right side");
    // per side (the default) the quiet side keeps more of its level
    let unlinked = with(values, "comp.link", 0);
    let shared = std::sync::Arc::new(FxShared::default());
    let mut core = FxCore::new(e, 44_100, &unlinked, shared);
    let (mut l2, mut r2) = (a.clone(), b.clone());
    run(&mut core, &mut l2, &mut r2, 333, &unlinked, |_| {
        HostTransport::default()
    });
    assert!(r2 != r, "the link changes the quiet side's gain");
    assert_eq!(defaults(e)[3], 0, "the link is off by default");
}

/// task-351, the user's check of 2026-12-02 (the PCF inaudible in their REAPER at 48 kHz): at
/// 48 kHz each effect, with its knobs set and with its defaults, does at any call size (1,
/// 333, 512 and 4096 frames, none a multiple of a block but 512 and 4096) exactly what it does
/// at 64, and changes its input as much as at 44.1 kHz: the difference from the dry input (the
/// output's frame j against the input's j - latency) is within 15% of the 44.1 kHz one, the
/// loudness over 50 ms windows follows the 44.1 kHz output's (correlation above 0.95), and it
/// is not the dry input.
#[test]
fn another_rate_runs_the_effect_as_44_1_khz() {
    let secs = 3.0;
    let cases = [
        (Effect::Pcf, defaults(Effect::Pcf)),
        (
            Effect::Pcf,
            with(
                with(
                    with(defaults(Effect::Pcf), "pcf.frequency", 0),
                    "pcf.amount",
                    127,
                ),
                "pcf.decay",
                127,
            ),
        ),
        (Effect::Distortion, defaults(Effect::Distortion)),
        (Effect::Delay, defaults(Effect::Delay)),
        (
            Effect::Compressor,
            with(defaults(Effect::Compressor), "comp.threshold", 20),
        ),
    ];
    // a 110 Hz saw with a swell, at `rate`
    let saw = |rate: u32| -> Vec<f32> {
        let n = (secs * rate as f64) as usize;
        let period = rate as f64 / 110.0;
        (0..n)
            .map(|i| {
                let t = i as f64 / rate as f64;
                let s = (i as f64 % period) / period * 2.0 - 1.0;
                (s * (0.3 + 0.5 * (t * 1.3).sin().abs())) as f32
            })
            .collect()
    };
    // the output at `rate` with calls of `call` frames, rolling from 0 at 120 BPM
    let play = |e: Effect, values: &[i32; MAX_PARAMS], rate: u32, call: usize| {
        let x = saw(rate);
        let mut core = FxCore::new(e, rate, values, std::sync::Arc::default());
        let lat = core.latency() as usize;
        let (mut l, mut r) = (x.clone(), x.clone());
        run(&mut core, &mut l, &mut r, call, values, |f| {
            rolling(120.0, 0.0, rate, f)
        });
        assert_eq!(diff(&l, &r), None, "{e:?}: L = R in, L = R out");
        (x, l, lat)
    };
    // the difference from the dry input against the dry input, and the 50 ms loudness
    let measure = |x: &[f32], y: &[f32], lat: usize, rate: u32| {
        let from = rate as usize / 2;
        let (mut d2, mut p2) = (0f64, 0f64);
        for j in from..y.len() {
            let a = x[j - lat] as f64;
            d2 += (y[j] as f64 - a).powi(2);
            p2 += a * a;
        }
        let w = rate as usize / 20;
        let env: Vec<f64> = (from / w..y.len() / w)
            .map(|k| {
                let s = &y[k * w..(k + 1) * w];
                (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / w as f64).sqrt()
            })
            .collect();
        ((d2 / p2).sqrt(), env)
    };
    let corr = |a: &[f64], b: &[f64]| {
        let n = a.len().min(b.len());
        let (a, b) = (&a[..n], &b[..n]);
        let ma = a.iter().sum::<f64>() / n as f64;
        let mb = b.iter().sum::<f64>() / n as f64;
        let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
        for (x, y) in a.iter().zip(b) {
            sab += (x - ma) * (y - mb);
            saa += (x - ma).powi(2);
            sbb += (y - mb).powi(2);
        }
        sab / (saa * sbb).sqrt()
    };
    for (e, values) in cases {
        let (x44, y44, lat44) = play(e, &values, 44_100, 64);
        let (change44, env44) = measure(&x44, &y44, lat44, 44_100);
        assert!(
            change44 > 0.05,
            "{e:?} {values:?}: 44.1 kHz changes {change44}"
        );
        let (x48, y48, lat48) = play(e, &values, 48_000, 64);
        for call in [1, 333, 512, 4096] {
            let (_, y, _) = play(e, &values, 48_000, call);
            assert_eq!(diff(&y, &y48), None, "{e:?}: 48 kHz, calls of {call}");
        }
        let (change48, env48) = measure(&x48, &y48, lat48, 48_000);
        assert!(
            (change48 / change44 - 1.0).abs() < 0.15,
            "{e:?} {values:?}: the change at 48 kHz {change48} against 44.1 kHz {change44}"
        );
        let c = corr(&env44, &env48);
        assert!(
            c > 0.95,
            "{e:?} {values:?}: the loudness follows 44.1 kHz's: {c}"
        );
        assert!(diff(&y48, &x48).is_some(), "{e:?}: not the dry input");
    }
}

/// task-263: the host rolls from beat 0 at 125 BPM, where a block's tick after the clock's
/// advance is exactly a PCF step's (768, block 1322 at 44.1 kHz); calls of any size give the
/// same output, at 44.1 and at 48 kHz.
#[test]
fn buffer_sizes_give_the_same_pcf_steps_on_an_exact_tick() {
    let e = Effect::Pcf;
    let values = with(defaults(e), "pcf.wave", 0);
    for rate in [44_100u32, 48_000] {
        let n = 4 * rate as usize;
        let input = signal(n, 7);
        let render = |buf: usize| {
            let shared = std::sync::Arc::new(FxShared::default());
            let mut core = FxCore::new(e, rate, &values, shared);
            let (mut l, mut r) = (input.clone(), input.clone());
            run(&mut core, &mut l, &mut r, buf, &values, |f| {
                rolling(125.0, 0.0, rate, f)
            });
            l
        };
        let want = render(64);
        for buf in [256, 512, 1024] {
            assert_eq!(diff(&want, &render(buf)), None, "{rate} Hz, calls of {buf}");
        }
    }
}
