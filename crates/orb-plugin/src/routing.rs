//! The plugin's outputs and Options > Output Routing (task-256, task-300; `docs/plugin.md`
//! section 13): the aux buses in the engine's tap order ([`orb_engine::frame::Taps`]), their
//! names, the routing's keys in the state (the Delay boxes of task-364 too) and how a device's
//! bus adds its echoes. Everything here follows the drum machines' output tables
//! ([`orb_engine::tr808::OUTPUTS`], [`orb_engine::tr909::OUTPUTS`]).

use std::collections::BTreeMap;

use orb_engine::drums::DrumOutput;
use orb_engine::frame::{OutputRouting, ROUTING_BITS, TAP_808, TAP_909, TAP_ECHO};
use orb_engine::{tr808, tr909};

/// The aux buses: bus k (1-based in the hosts and the routing window: output k + 1) carries
/// tap k (the per-device buses also their echoes, [`device_side`]).
pub const AUX_OUTPUTS: usize = TAP_ECHO;

/// The per-device outputs (task-256): 303-1, 303-2, 808, 909, the mixer's channels 0 to 3,
/// the first four aux buses.
pub const DEVICE_OUTPUTS: usize = 4;

/// The per-device outputs' names, the mixer's channels 0 to 3 in order.
pub const DEVICE_NAMES: [&str; DEVICE_OUTPUTS] = ["303-1", "303-2", "808", "909"];

/// The state's keys of the per-device outputs' Mix-L/R boxes; never changed once released.
pub const DEVICE_IDS: [&str; DEVICE_OUTPUTS] = ["mix.303-1", "mix.303-2", "mix.808", "mix.909"];

/// The state's keys of the per-device Delay boxes (task-364): bit `TAP_ECHO + c` of
/// [`OutputRouting::to_bits`].
pub const DELAY_IDS: [&str; DEVICE_OUTPUTS] =
    ["delay.303-1", "delay.303-2", "delay.808", "delay.909"];

/// The aux buses' names: the four devices', then each drum output's ([`DrumOutput::bus`],
/// "808 BD" .. "909 RC"), in tap order.
pub const OUTPUT_NAMES: [&str; AUX_OUTPUTS] = table(DEVICE_NAMES, false);

/// The state's key of each box of the routing window, by bit of [`OutputRouting::to_bits`]:
/// the devices' [`DEVICE_IDS`], then each drum output's [`DrumOutput::id`] ("808.bd" ..
/// "909.rc"), then the Delay boxes' [`DELAY_IDS`].
pub const ROUTING_IDS: [&str; ROUTING_BITS] = {
    let mut out = [""; ROUTING_BITS];
    let buses = table(DEVICE_IDS, true);
    let mut k = 0;
    while k < AUX_OUTPUTS {
        out[k] = buses[k];
        k += 1;
    }
    while k < ROUTING_BITS {
        out[k] = DELAY_IDS[k - AUX_OUTPUTS];
        k += 1;
    }
    out
};

const fn table(devices: [&'static str; DEVICE_OUTPUTS], ids: bool) -> [&'static str; AUX_OUTPUTS] {
    let mut out = [""; AUX_OUTPUTS];
    let mut k = 0;
    while k < DEVICE_OUTPUTS {
        out[k] = devices[k];
        k += 1;
    }
    const fn pick(o: &DrumOutput, ids: bool) -> &'static str {
        if ids { o.id } else { o.bus }
    }
    let mut i = 0;
    while i < tr808::OUTPUTS.len() {
        out[TAP_808 + i] = pick(&tr808::OUTPUTS[i], ids);
        i += 1;
    }
    let mut i = 0;
    while i < tr909::OUTPUTS.len() {
        out[TAP_909 + i] = pick(&tr909::OUTPUTS[i], ids);
        i += 1;
    }
    out
}

/// The routing as the state saves it: every box by its key, checked `true`.
pub fn to_saved(r: &OutputRouting) -> BTreeMap<String, bool> {
    let bits = r.to_bits();
    ROUTING_IDS
        .iter()
        .enumerate()
        .map(|(k, id)| (id.to_string(), bits & (1 << k) != 0))
        .collect()
}

/// The routing of a saved state: a key it lacks is checked (a state of the released build,
/// v2026.1118.0919, has none, and one of task-300's has no Delay box), a key it does not know
/// is ignored. A device in Mix-L/R has its Delay box checked (the window's coupling, task-364).
pub fn from_saved(m: &BTreeMap<String, bool>) -> OutputRouting {
    let mut bits = 0u32;
    for (k, id) in ROUTING_IDS.iter().enumerate() {
        if m.get(*id).copied().unwrap_or(true) {
            bits |= 1 << k;
        }
    }
    let mut r = OutputRouting::from_bits(bits);
    for c in 0..DEVICE_OUTPUTS {
        r.delay_to_mix[c] |= r.to_mix[c];
    }
    r
}

/// One side of a per-device bus at one engine frame (task-364): the device's mono tap plus
/// that side's echo tap, `f32(dry + echo)`; the tap itself when the echo is 0 (its Delay box
/// checked, or no echo yet), so that with every Delay box checked the bus is the tap exactly
/// (a -0.0 tap stays -0.0).
pub fn device_side(dry: f32, echo: f32) -> f32 {
    if echo == 0.0 { dry } else { dry + echo }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buses_are_the_devices_then_the_instruments() {
        assert_eq!(AUX_OUTPUTS, 26);
        assert_eq!(OUTPUT_NAMES[..4], DEVICE_NAMES);
        assert_eq!(
            OUTPUT_NAMES[4..],
            [
                "808 BD", "808 SD", "808 LT", "808 MT", "808 HT", "808 RS", "808 CP", "808 CB",
                "808 OH", "808 CH", "808 CY", "909 BD", "909 SD", "909 LT", "909 MT", "909 HT",
                "909 RS", "909 CP", "909 CH", "909 OH", "909 CC", "909 RC",
            ]
        );
        // no Roland names, no prefix
        for n in OUTPUT_NAMES {
            assert!(
                !n.contains("TR") && !n.contains("TB") && !n.contains("ORB"),
                "{n}"
            );
        }
    }

    #[test]
    fn the_keys_are_unique_and_stable() {
        let mut ids = ROUTING_IDS.to_vec();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ROUTING_BITS);
        // released keys never change: these are the ones task-300 shipped, then task-364's
        assert_eq!(
            ROUTING_IDS.join(" "),
            "mix.303-1 mix.303-2 mix.808 mix.909 808.bd 808.sd 808.lt 808.mt 808.ht 808.rs \
             808.cp 808.cb 808.oh 808.ch 808.cy 909.bd 909.sd 909.lt 909.mt 909.ht 909.rs \
             909.cp 909.ch 909.oh 909.cc 909.rc delay.303-1 delay.303-2 delay.808 delay.909"
        );
    }

    #[test]
    fn the_saved_routing_round_trips_and_an_absent_key_is_checked() {
        let d = OutputRouting::default();
        assert_eq!(from_saved(&BTreeMap::new()), d);
        assert_eq!(from_saved(&to_saved(&d)), d);
        for k in 0..AUX_OUTPUTS {
            let r = OutputRouting::from_bits(d.to_bits() & !(1 << k));
            let s = to_saved(&r);
            assert!(!s[ROUTING_IDS[k]]);
            assert_eq!(from_saved(&s), r);
        }
        let mut m = BTreeMap::new();
        m.insert("808.lt".to_string(), false);
        m.insert("unknown".to_string(), false);
        let r = from_saved(&m);
        assert!(!r.to_808[2]);
        assert_eq!(r.to_bits().count_ones() as usize, ROUTING_BITS - 1);
    }

    /// task-364: a state of task-300 (no Delay keys) restores every Delay box checked; the
    /// reachable states of a device and its Delay box round trip; a device in Mix-L/R with its
    /// Delay unchecked (not reachable in the window) restores with the Delay checked.
    #[test]
    fn the_delay_boxes_default_to_checked_and_follow_their_device() {
        let mut task300 = to_saved(&OutputRouting::default());
        for id in DELAY_IDS {
            task300.remove(id);
        }
        task300.insert("mix.808".into(), false);
        let r = from_saved(&task300);
        assert_eq!(r.delay_to_mix, [true; 4]);
        assert_eq!(r.to_mix, [true, true, false, true]);
        for c in 0..DEVICE_OUTPUTS {
            for (mix, delay) in [(true, true), (false, true), (false, false)] {
                let mut r = OutputRouting::default();
                r.to_mix[c] = mix;
                r.delay_to_mix[c] = delay;
                let s = to_saved(&r);
                assert_eq!(s[DELAY_IDS[c]], delay);
                assert_eq!(from_saved(&s), r);
            }
            let mut r = OutputRouting::default();
            r.delay_to_mix[c] = false;
            assert_eq!(from_saved(&to_saved(&r)), OutputRouting::default());
        }
    }

    #[test]
    fn a_device_side_is_its_tap_while_the_echo_is_zero() {
        for dry in [0.25f32, -0.0, 0.0, -1.5e-6] {
            assert_eq!(device_side(dry, 0.0).to_bits(), dry.to_bits());
            assert_eq!(device_side(dry, -0.0).to_bits(), dry.to_bits());
        }
        assert_eq!(device_side(0.25, 0.125), 0.375);
    }
}
