//! task-341: a song file's chunk bytes above their range (OB-29, `docs/original_bugs.md`), each at
//! 128 and at 255, render without a panic, with the behavior decided in task-340:
//! - the knob bytes the original uses as table indices with no bound (the 303 resonance, the 808
//!   and 909 tone, decay, attack and snare tables, the tom tune, the mixer's level, pan, send and
//!   master) are clamped to 127 at the lookup, so the song renders exactly as with 127, except the
//!   303 resonance, which the original also scales with no table (the accent, the 2.0 cutoff slope,
//!   the Vintage feedback) and orb too, unclamped;
//! - a pattern number of 32..255 reads the pattern header past the 32 patterns as the original does
//!   (pattern 32: the live block; from 33 on zeros, task-339 A), a length of 0 and so the step's
//!   divide error (`Fault::PatternZeroLength`, OB-27).

mod common;

use std::sync::Arc;

use orb_engine::frame::export;
use orb_engine::frame::{Devices, Engine, Fault};
use orb_engine::song::Device;
use orb_engine::tables::Tables;

/// Every device playing pattern 1 (each step on), the effects at 64, the mixer channels at 100
/// with a delay send of 50, for both sound models.
fn base(vintage: bool) -> rbs::Song {
    let mut f = rbs::Song::empty();
    f.glob.vintage = vintage as u8;
    f.mixer.master = 100;
    for c in &mut f.mixer.channels {
        c.level = 100;
        c.delay_send = 50;
    }
    for t in &mut f.tb303 {
        t.params = [1, 0, 64, 64, 64, 64, 64, 64, 0];
        for (i, s) in t.patterns[0].steps.iter_mut().enumerate() {
            s.note = 5 + i as u8;
            s.rest = 0;
            s.accent = (i % 2) as u8;
        }
    }
    for d in [&mut f.tr808, &mut f.tr909] {
        d.params.iter_mut().for_each(|v| *v = 64);
        (d.params[0], d.params[1]) = (1, 0);
        d.patterns[0].steps.iter_mut().for_each(|s| *s = [1; 12]);
    }
    for p in [&mut f.delay, &mut f.pcf, &mut f.dist, &mut f.comp] {
        p.values.iter_mut().for_each(|v| *v = 64);
    }
    f
}

/// The export of `f` and the engine's first fault.
fn render(tables: &Arc<Tables>, f: &rbs::Song) -> (Vec<i16>, Option<Fault>) {
    let s = orb_engine::load::convert(f).unwrap();
    let mut eng = Engine::new(
        tables.clone(),
        Devices::implemented(Some(common::samples())),
    );
    let out = export::export_song(&mut eng, &s, 0).unwrap();
    (out, eng.fault().map(|r| r.first))
}

type Set = fn(&mut rbs::Song, u8);

/// The knob bytes of OB-29, by name (rbs indices: `rbs::TR808_PARAMS`, `rbs::TR909_PARAMS`).
const KNOBS: &[(&str, Set)] = &[
    ("808 bass tone", |f, v| f.tr808.params[4] = v),
    ("808 bass decay", |f, v| f.tr808.params[5] = v),
    ("808 snare tone", |f, v| f.tr808.params[7] = v),
    ("808 low tom tune", |f, v| f.tr808.params[10] = v),
    ("808 mid tom tune", |f, v| f.tr808.params[13] = v),
    ("808 high tom tune", |f, v| f.tr808.params[16] = v),
    ("808 cymbal tone", |f, v| f.tr808.params[24] = v),
    ("808 cymbal decay", |f, v| f.tr808.params[25] = v),
    ("909 bass attack", |f, v| f.tr909.params[5] = v),
    ("909 bass decay", |f, v| f.tr909.params[6] = v),
    ("909 snare tune", |f, v| f.tr909.params[8] = v),
    ("909 low tom tune", |f, v| f.tr909.params[12] = v),
    ("909 low tom decay", |f, v| f.tr909.params[13] = v),
    ("909 mid tom tune", |f, v| f.tr909.params[15] = v),
    ("909 high tom tune", |f, v| f.tr909.params[18] = v),
    ("909 high tom decay", |f, v| f.tr909.params[19] = v),
    ("909 closed hat decay", |f, v| f.tr909.params[23] = v),
    ("909 open hat decay", |f, v| f.tr909.params[24] = v),
    ("909 crash tune", |f, v| f.tr909.params[26] = v),
    ("909 ride tune", |f, v| f.tr909.params[28] = v),
    ("mixer master", |f, v| f.mixer.master = v),
    ("mixer 1 level", |f, v| f.mixer.channels[0].level = v),
    ("mixer 2 pan", |f, v| f.mixer.channels[1].pan = v),
    ("mixer 3 send", |f, v| f.mixer.channels[2].delay_send = v),
    ("mixer 4 level", |f, v| f.mixer.channels[3].level = v),
    ("mixer 4 pan", |f, v| f.mixer.channels[3].pan = v),
];

#[test]
fn knobs_above_127_play_as_127() {
    let tables = Arc::new(Tables::new());
    for vintage in [false, true] {
        for (name, set) in KNOBS {
            let mut f = base(vintage);
            set(&mut f, 127);
            let (at127, fault) = render(&tables, &f);
            assert!(fault.is_none(), "{name}");
            assert!(at127.iter().any(|&x| x != 0), "{name}: silent");
            for v in [128, 255] {
                set(&mut f, v);
                let (out, fault) = render(&tables, &f);
                assert!(fault.is_none(), "{name} {v}");
                assert!(out == at127, "{name} {v}, vintage {vintage}: not as 127");
            }
        }
    }
}

/// The 909 bass tune: not a table lookup (the sample slot `25 + tune/32`, 0x1002DB5E), so not
/// clamped: 128..255 pick slots 29..32 as the original does; it renders without a panic.
#[test]
fn bass_tune_above_127_plays() {
    let tables = Arc::new(Tables::new());
    for vintage in [false, true] {
        let mut f = base(vintage);
        for v in [128, 255] {
            f.tr909.params[4] = v;
            let (out, fault) = render(&tables, &f);
            assert!(fault.is_none(), "909 bass tune {v}");
            assert!(out.iter().any(|&x| x != 0), "909 bass tune {v}: silent");
        }
    }
}

/// The 303 resonance: only its filter-row lookups are clamped, so 128 and 255 render without a
/// panic and not as 127.
#[test]
fn resonance_above_127_plays() {
    let tables = Arc::new(Tables::new());
    for vintage in [false, true] {
        for d in 0..2 {
            let mut f = base(vintage);
            f.tb303[d].params[4] = 127;
            let (at127, _) = render(&tables, &f);
            for v in [128, 255] {
                f.tb303[d].params[4] = v;
                let (out, fault) = render(&tables, &f);
                assert!(fault.is_none(), "303 {d} {v}");
                assert_eq!(out.len(), at127.len());
                assert!(out.iter().any(|&x| x != 0), "303 {d} {v}: silent");
                assert!(out != at127, "303 {d} {v}, vintage {vintage}");
            }
        }
    }
}

#[test]
fn pattern_numbers_past_31_read_after_the_patterns() {
    let tables = Arc::new(Tables::new());
    let sets: [(Device, Set); 4] = [
        (Device::Tb303_1, |f, v| f.tb303[0].params[1] = v),
        (Device::Tb303_2, |f, v| f.tb303[1].params[1] = v),
        (Device::Tr808, |f, v| f.tr808.params[1] = v),
        (Device::Tr909, |f, v| f.tr909.params[1] = v),
    ];
    let (normal, _) = render(&tables, &base(false));
    for (device, set) in sets {
        // pattern 32's header is the live block's enabled and pattern bytes: playing, length 32
        let mut f = base(false);
        set(&mut f, 32);
        let (out, fault) = render(&tables, &f);
        assert!(fault.is_none(), "{device:?} 32");
        assert_eq!(out.len(), normal.len());
        assert_ne!(out, normal, "{device:?} 32");
        // from 33 on the header is past the live block: zeros, the step's divide error
        for p in [128, 255] {
            set(&mut f, p);
            let (_, fault) = render(&tables, &f);
            assert_eq!(
                fault,
                Some(Fault::PatternZeroLength { device, pattern: p }),
                "{device:?} {p}"
            );
        }
    }
}
