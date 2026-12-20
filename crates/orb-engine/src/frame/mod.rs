//! The engine frame: the 64-frame block loop, the mixer, the int16 output conversion
//! (`docs/initial_investigation.md` sections 3 and 4) and, in [`export`], the export driver.
//!
//! The DLL's song object (ctor `sub_10011350`) renders through `sub_100139E0` (one
//! `SafeSoundCallback` worth of frames, the leftover buffer and the int16 conversion), which calls
//! the mixer block `sub_10013444` once per 64 frames; every 16 blocks that block runs the mixer
//! update `sub_10012C14`. [`Engine`] is that song object: [`Engine::render`] is `sub_100139E0`,
//! [`Frame::block`] is `sub_10013444`, [`Frame::mixer_update`] is `sub_10012C14`.
//!
//! The channel devices, the insert effects and the send effect plug in through the traits
//! [`ChannelDevice`], [`InsertEffect`] and [`SendEffect`], which share the slots the sequencer
//! and the song messages call, [`SongDevice`]; [`Silent`], [`Bypass`] and [`IdleSend`] are the
//! placeholders until their tasks implement them. The mixer device is [`MixerDevice`], and the
//! sequencer ([`crate::seq::Sequencer`]) runs at the start of every block.
//!
//! Every computation follows the crate's numerics rules: f64 arithmetic in the original's operand
//! order, an f32 rounding at every `fstp dword`/`fst dword`, no FMA.

pub mod edit;
pub mod export;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::process::{EchoLines, ProcessState};
use crate::samples::{Retired, SampleSet};
use crate::seq::Sequencer;
use crate::song;
use crate::tables::Tables;

/// Frames per block.
pub const BLOCK: usize = 64;
/// One block of one mono bus.
pub type Block = [f32; BLOCK];
/// The denormal guard every bus is filled with before it accumulates (`0x358637BD`, the
/// immediate at 0x10013471 and 0x10013AD3).
pub const GUARD: f32 = f32::from_bits(0x3586_37BD);
/// The most frames one [`Engine::render`] call renders (`cmp eax, 4000h` at 0x100139ED).
pub const MAX_FRAMES: usize = 0x4000;
/// The mixer runs its update when `counter & 15 == 0` (0x10013453).
pub const UPDATE_PERIOD: u32 = 16;
/// The block counter's constructor value (0x1001145A).
pub const COUNTER_INIT: u32 = 10;

// The constants of the mixer block, update and conversion, decoded from their bytes.
/// `dbl_10151F48`: the smoothing's "keep" factor.
const KEEP: f64 = f64::from_bits(0x3FED_C28F_5C28_F5C3); // 0.93
/// `dbl_10151F50`: the smoothing's "take" factor.
const TAKE: f64 = f64::from_bits(0x3FB1_EB85_1EB8_51EC); // 0.07
/// `dbl_10151F58`: 1/32, the per-pair ramp step factor.
const RAMP: f64 = f64::from_bits(0x3FA0_0000_0000_0000);
/// `dbl_10151F70`: the int16 scale.
const SCALE: f64 = 32768.0;
/// `flt_10151F78`, `flt_10151F7C`: the int16 clamp.
const CLAMP_HI: f32 = f32::from_bits(0x46FF_FE00); // 32767.0
const CLAMP_LO: f32 = f32::from_bits(0xC700_0000); // -32768.0
/// `flt_10151F30`, `flt_10151F44`: the 1e-6 the update adds to every target.
const OFFSET: f32 = GUARD;
/// `dbl_10151F20`: the Vintage send's factor.
const VINTAGE_SEND: f64 = 0.5;
/// `dbl_10151F28`: 1e-6 as an f32 widened to f64 (`0x3EB0C6F7A0000000`).
const VINTAGE_OFFSET: f64 = f64::from_bits(0x3EB0_C6F7_A000_0000);
/// `flt_10151F34`: the meters' full scale.
const METER_FULL: f32 = 1.0;
/// `flt_10151F38`: the meters' decay per update.
const METER_DECAY: f32 = f32::from_bits(0x3F6B_851F); // 0.92
/// `flt_10151F3C`: the meter byte scale.
const METER_SCALE: f32 = 127.0;
/// `flt_10151F40`: the master gain factor.
const MASTER_SCALE: f32 = 2.0;
/// The meter index step per block (`add eax, 17h` at 0x10013481).
const METER_STEP: u16 = 23;

/// What every device and effect may read while it renders a block.
pub struct BlockContext<'a> {
    pub tables: &'a Tables,
    /// The song's meter sample index (`song+0xA0`), already advanced for this block; the
    /// devices' and effects' peak meters read their bus at this index (e.g. the delay,
    /// `sub_10003AD0(this)+160` in 0x1000F940).
    pub meter_index: usize,
    /// The song's tempo, BPM*1000 (`sub_1001FCF0`), which the delay's update reads.
    pub tempo: u32,
    /// The tick of the song's position (`sub_1001F870`), already advanced by this block's
    /// sequencer step; the PCF's pattern step follows it (0x10016756). With the song stopped
    /// and the note-mode clock on ([`Frame::note_clock`], not in the original) it is that
    /// clock's tick.
    pub tick: i32,
    /// The dword at an insert's entry `esp - 0x1C` when it is called ([`Frame::stack_word`]):
    /// the inserts are called from the same `esp` as the channel's audio slot (0x10013580,
    /// 0x100135C3), so it is what the PCF's uninitialised slot `var_1C` holds
    /// ([`crate::pcf::Pcf::quotient`]). `None` outside a channel's inserts, or where it is not
    /// known.
    pub stack_word: Option<i32>,
}

/// A block aborted by a CPU exception in the original: the PCF's division by a zero pattern
/// length (0x10016811), or a 303's, the 808's or the 909's (their step functions' `div`, OB-27).
/// `SafeSoundCallback` (0x1001AE40) runs the render inside a C++ `try` with a `catch (...)`
/// (FuncInfo 0x10152AD8, handler 0x1001B055), which catches the divide error (the all-zero
/// references of `pcf_*_wave127` show it); it resumes at 0x1001B03D, past both the render and the
/// zero fill of the buffer, so the call returns with the int16 buffer as the caller left it and
/// with the song's state as far as the block got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The PCF's step `q % len` (`idiv` at 0x10016811) with a pattern length of 0: the 17
    /// waves 55, 111 and 113..127 read one past the 55 patterns ([`crate::pcf::pattern`]).
    PcfZeroLength { wave: u8 },
    /// A 303's, the 808's or the 909's step function with a current pattern of length 0: the
    /// unsigned `(t - base) mod (48*len)` by `div` (303 0x10025423, 808 0x10027713, 909
    /// 0x1002AB49) divides by zero before anything is stored, so the device never leaves the
    /// pattern; the clock's step loop (0x1001F464) is left before the last tick is stored
    /// (0x1001F479), so every later block faults there again ([`SongDevice::step`]).
    PatternZeroLength { device: song::Device, pattern: u8 },
}

impl Fault {
    /// The address of the faulting division.
    pub fn address(&self) -> u32 {
        match self {
            Fault::PcfZeroLength { .. } => 0x1001_6811,
            Fault::PatternZeroLength { device, .. } => match device {
                song::Device::Tr808 => 0x1002_7713,
                song::Device::Tr909 => 0x1002_AB49,
                _ => 0x1002_5423,
            },
        }
    }
}

/// A step function's division by a pattern length of 0 ([`Fault::PatternZeroLength`]): the
/// device's current pattern, 0..255.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZeroLength {
    pub pattern: u8,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::PcfZeroLength { wave } => write!(
                f,
                "the PCF's wave {wave} has pattern length 0 and divides by zero (0x10016811)"
            ),
            Fault::PatternZeroLength { device, pattern } => {
                let name = match device {
                    song::Device::Tb303_1 => "303 1",
                    song::Device::Tb303_2 => "303 2",
                    song::Device::Tr808 => "808",
                    _ => "909",
                };
                write!(
                    f,
                    "the {name}'s pattern {} has length 0 and divides by zero (0x{:08X})",
                    pattern_name(*pattern),
                    self.address()
                )
            }
        }
    }
}

/// A pattern's panel name, `A1`..`D8` for 0..31; past them its number.
fn pattern_name(p: u8) -> String {
    if p < 32 {
        format!("{}{}", (b'A' + p / 8) as char, p % 8 + 1)
    } else {
        format!("{p}")
    }
}

/// The faults of an [`Engine`]'s render calls: the first one and how many calls faulted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaultRecord {
    /// The first fault.
    pub first: Fault,
    /// The block it ended, counted from 0 over every block the engine started
    /// ([`Frame::blocks`]).
    pub block: u64,
    /// The render calls that faulted (each left its int16 buffer unwritten).
    pub calls: u64,
}

/// A msg-37 batch the DLL refused (`sub_10021010`: more events than free nodes in the pool,
/// reply `['K', 22]`). The exe then throws `XOutOfMemory` (0x436E95, 1.x 0x430305), sends no
/// further batch and no msg 32, shows the alert "There is not enough memory for opening the
/// Song." and opens no song window (`docs/song_load.md` section 5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadRefused {
    /// The batch's track.
    pub track: u8,
    /// The header's `first`: the track's events before the batch.
    pub first: u32,
    /// The batch's event count (`last - first`).
    pub count: u32,
    /// The pool's free nodes it was checked against.
    pub free: u32,
}

impl LoadRefused {
    /// The exe's alert text (sub_40B575, alert id 0x1DCF592A).
    pub const ALERT: &'static str = "There is not enough memory for opening the Song.";
}

impl std::fmt::Display for LoadRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "There is not enough memory for opening the Song (the engine refused {} events of \
             track {} after its first {}: {} nodes free of {})",
            self.count,
            self.track,
            self.first,
            self.free,
            crate::seq::POOL_NODES
        )
    }
}

impl std::error::Error for LoadRefused {}

/// The device vtable slots that the sequencer ([`crate::seq`]) and the song messages call
/// (`CDevice`, vtable 0x10032DB4; the 303 0x10033FD4, the 808 0x10034154, the 909 0x10034294).
///
/// **Timing.** Every call arrives between two blocks: the sequencer runs at the start of a block,
/// after the mixer update and before any device renders (0x1001346A), and song messages are
/// applied at the start of a `SafeSoundCallback` call. A step, a note and a parameter change
/// therefore take effect at sample 0 of the next block the device renders; the original has no
/// sub-block positions. Within one block the sequencer makes every set-param call (track order,
/// then list order) before any step call (song order).
///
/// Slots 1..3 are no-ops (`retn` at 0x10010380, 0x1001BF40, 0x10012C00) for the mixer, the delay
/// and the inserts; only the 303s, the 808 and the 909 override them.
///
/// `Send`, so that a whole [`Engine`] can be built on one thread and rendered on another (the
/// real-time player builds a song on the UI thread and renders it in the audio callback).
pub trait SongDevice: Send {
    /// Slot 1: the clock reached a new tick (0x1001F464): `tick` is `trunc(pos)`, `shuffled` its
    /// shuffled tick ([`crate::seq::shuffled`]), `tempo` the song's BPM*1000. Called in every
    /// block whose tick passed the last one, playing, in either mode; the 303's step function
    /// uses `shuffled` when the pattern's shuffle flag is set (0x100253D0). A current pattern
    /// of length 0 is the original's divide error ([`Fault::PatternZeroLength`]): `Err`, with
    /// nothing changed.
    fn step(&mut self, _tick: i32, _shuffled: i32, _tempo: i32) -> Result<(), ZeroLength> {
        Ok(())
    }
    /// Slot 2: the position moved to `tick` (locate, the loop wrap, pattern mode). `now` is
    /// `trunc(pos)` of the song's position at the call (`sub_1001F870`), which the 303's slot 2
    /// reads instead of its argument (0x100255E9); it differs from `tick` at the loop wrap and
    /// when pattern mode is entered.
    fn relocate(&mut self, _tick: i32, _now: i32) {}
    /// Slot 3: play started (0x1001F7E4); `now` is `trunc(pos)` (the 303 reads it, 0x100255B9).
    fn start(&mut self, _now: i32) {}
    /// Slot 4: stop (`sub_10021840`, only when the song was playing).
    fn stop(&mut self) {}
    /// Slot 5: msg 33's reset (0x100141D2).
    fn reset(&mut self) {}
    /// Slot 6: note-off and silence (song switch, `sub_10013D40`). The delay's slot 6
    /// (0x100100E0) clears the process-global delay buffer only.
    fn silence(&mut self) {}
    /// Slot 9: the song mode changed (`sub_10013FB0`).
    fn set_song_mode(&mut self, _on: bool) {}
    /// Slot 10 with the device's data `sub` (song msg 41): the parameter and pattern block of
    /// `song::Song::device_payload`. `song_mode` is the global byte 0 (`sub_1001FCB0`), which
    /// decides whether the block also goes live (`docs/song_load.md` section 4).
    fn data(&mut self, _payload: &[u8], _song_mode: bool) {}
    /// Slot 11: set controller `ctrl` (a track event, the chase).
    fn set_param(&mut self, _ctrl: u8, _value: u8) {}
    /// Slot 10 with the device's `{ctrl, v}` sub, the panel's knobs and switches
    /// ([`Engine::device_param`], `docs/song_load.md` section 4.10): for every controller slot 11
    /// accepts, the same store. The 303, 808 and 909 override it for their one extra byte.
    fn param_message(&mut self, ctrl: u8, value: u8) {
        self.set_param(ctrl, value);
    }
    /// Not a slot: the song's sound-model byte (`song+0x16D`, msg 36 byte 21) changed. The 303
    /// reads the byte at note-on, note-off and in its audio (`sub_10013DA0()+0x15`).
    fn set_sound_model(&mut self, _vintage: bool) {}
    /// Slots 7 and 8, called once on every device by the song ctor (0x10011941, 0x10011985,
    /// slot 8 with tick 0) with the device's own track: [`SongDevice::quantise`], then
    /// [`SongDevice::insert_pattern`] at tick 0.
    fn init_track(&mut self, track: &mut crate::seq::TrackMut) {
        self.quantise(track);
        self.insert_pattern(track, 0);
    }
    /// Slot 7 (the song ctor, 0x10011941): the 303s', 808's and 909's (0x10026C40) quantise
    /// controllers 0 and 1 of the track to a bar; every other device's is the no-op 0x1000F4E0.
    fn quantise(&mut self, _track: &mut crate::seq::TrackMut) {}
    /// Slot 8: an event at `tick` of every automatable controller with the pattern-mode copy's
    /// value, into the device's own track (`sub_1001F900` → `sub_10014750`, in the device's
    /// controller order). The song ctor calls it with tick 0 (0x10011985), song msg 28 with 0
    /// (0x10012405) and msg 29 with the loop start (0x100124B5).
    fn insert_pattern(&mut self, _track: &mut crate::seq::TrackMut, _tick: i32) {}
    /// Not a slot: the live parameter block, the bytes the audio reads and the panel polls
    /// (controllers by number, plus the bytes the device writes itself: the 303's, 808's and
    /// 909's last step at 9, 29 and 30, the delay's meter at 5). Empty for a placeholder; the
    /// mixer's live set is [`MixerDevice::live`].
    fn live(&self) -> &[u8] {
        &[]
    }
    /// Not a slot: the pattern-mode copy of the parameter block (the 303's, 808's and 909's
    /// `+0x30`, the delay's `+0x3A`, the distortion's and the compressor's `+0x3D`, the PCF's
    /// `+0x40`), indexed as [`SongDevice::live`]. Empty for a placeholder.
    fn pattern_params(&self) -> &[u8] {
        &[]
    }
    /// Not a slot: the parameter block the device's whole-block query replies with, which the
    /// exe's save writes into the song file (303 31 at 0x10025751, 808 48 at 0x10028321, 909 65
    /// at 0x1002B951, delay 83 at 0x1000FC66, distortion 91 at 0x10010E7C, PCF 113 at
    /// 0x10016D80, compressor 101 at 0x1000F0FD; `docs/song_load.md` section 4.10): in pattern
    /// mode the query first copies the live block into the pattern copy, so it is the live
    /// block; in song mode it is the pattern copy as it is.
    fn saved_block(&self, song_mode: bool) -> &[u8] {
        if song_mode {
            self.pattern_params()
        } else {
            self.live()
        }
    }
}

/// A mixer channel's sound source: TB-303 #1, #2, TR-808 or TR-909.
pub trait ChannelDevice: SongDevice {
    /// Vtable slot 14 (0x10013580): render one block into `bus`, overwriting all of it.
    fn process(&mut self, bus: &mut Block, ctx: &BlockContext);
    /// Slot 14 with the drum machine's own outputs (not in the original's export path,
    /// task-300; ReWire's per-instrument entries, `docs/rewire.md` section 4): as
    /// [`ChannelDevice::process`], and each output of `split` gets its voices
    /// ([`crate::drums::render_split`]). Only the 808 and the 909 have outputs; the others
    /// render as [`ChannelDevice::process`] and zero the outputs of `split`.
    fn process_split(&mut self, bus: &mut Block, split: Split<'_>, ctx: &BlockContext) {
        for o in split.outs.iter_mut() {
            o.fill(0.0);
        }
        self.process(bus, ctx);
    }
    /// Not a slot: the pattern the device plays (the 303's `+0xC94`, the 808's `+0x18D0`, the
    /// 909's `+0x18D3`), latched from controller 1 at a bar line. `None` for a placeholder.
    fn playing_pattern(&self) -> Option<u8> {
        None
    }
    /// Not a slot: the 32 patterns as the data block holds them (the 303's `+0x3C`, the 808's
    /// `+0x50`, the 909's `+0x51`), which the panel's pattern messages write
    /// ([`edit::PatternShape`]). `None` for a placeholder.
    fn patterns_mut(&mut self) -> Option<&mut [u8]> {
        None
    }
    /// Not a slot: the dword slot 14 leaves at its entry `esp - 0x1C` in every block, whatever
    /// the device's state (the return address of its last call, which is made from
    /// `esp0 - 0x18`), or `None` when the audio slot does not write that stack address: the
    /// 303s' 0x10023F10 (locals at most at `esp0 - 0x64`, calls from `esp0 - 0x1AC`, the vintage
    /// 0x100248C4 called from `esp0 - 0x1B0`; task-072). [`Frame::stack_word`] takes it.
    fn stack_word(&self) -> Option<i32> {
        None
    }
    /// Not a slot: the drum machine's part of song msg 19, the mod change (`sub_10028290` for
    /// the 808, `sub_1002B8C0` for the 909): slot 6, then the sample table (`+0x18D8`,
    /// `+0x18DC`) becomes `samples`. The old table and the samples the voices held go into
    /// `retired`. The 303s and the placeholders have no table and do nothing.
    fn set_samples(&mut self, _samples: &Arc<SampleSet>, _retired: &mut Retired) {}
    /// Not in the original (task-200, the plugin's note mode, `docs/plugin.md` section 9): a
    /// MIDI note-on (`velocity` 1..127) plays the device through its own step machinery, by the
    /// note mapping of `docs/midi.md` section 5. Only for a stopped song ([`Engine::live_note`]).
    fn live_note_on(&mut self, _note: u8, _velocity: u8) {}
    /// Not in the original: a MIDI note-off for [`ChannelDevice::live_note_on`].
    fn live_note_off(&mut self, _note: u8) {}
    /// Not in the original (task-258): every note [`ChannelDevice::live_note_on`] holds is let
    /// go (the plugin's all-notes-off and all-sound-off, the host's stop).
    fn live_notes_off(&mut self) {}
    /// Not in the original: which of the device's sounds are sounding after the last block and
    /// whether their last hit had accent (the plugin's note-mode lights, task-202). Empty for
    /// the 303s and the placeholders.
    fn sounding(&self) -> Sounding {
        Sounding::default()
    }
    /// Not in the original (task-218): the device's [`Gate`]. Off for the placeholders.
    fn gate(&self) -> Gate {
        Gate::default()
    }
    /// Not in the original (task-218, [`Engine::set_gate`]): the device's gate becomes `g` at
    /// the song's position `c`. Off: the original's path. On and closed: the device steps no
    /// more; [`Frame::block`] fades its bus out over the next block, then runs slot 6 and
    /// zeroes the bus. On and open (opening, or another pattern): the gate's pattern plays
    /// from the position (the pattern, `patStart` and the enable latch as slot 2 sets them; a
    /// 303's sounding note ends), and the bar line and slot 2 latch it instead of controller 1.
    /// The step at the position triggers at once (slot 1 runs while the song plays; a 303's
    /// note then ends by the step's end), unless the next step is within the snap window
    /// ([`gate_arm`]), which then triggers on time. The placeholders ignore it.
    fn set_gate(&mut self, _g: Gate, _c: &GateClock) {}
}

/// Not in the original (task-218): the song's position when a gate changes
/// ([`Engine::set_gate`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateClock {
    /// The tick, its shuffled tick, and the tempo, as the step loop passes them to slot 1.
    pub now: i32,
    pub shuffled: i32,
    pub tempo: i32,
    /// The song plays.
    pub playing: bool,
    /// How far the position is past `now` (the fractional tick) plus the snap window, in
    /// ticks: a step that starts within this many ticks of `now` is the one that plays.
    pub lead: f64,
}

/// The snap window of a gate opening (task-218, the user's choice of 2026-11-16): a note-on
/// within this time before a step boundary takes that step instead of the one it falls in.
pub const GATE_SNAP_MS: f64 = 5.0;
/// The window's cap in ticks, a quarter of a step: at very fast tempos 5 ms would be most of a
/// step (at 999 BPM a step lasts 15 ms).
pub const GATE_SNAP_MAX_TICKS: f64 = 12.0;

/// Not in the original (task-218): whether a gate opening in pattern `p` (its header: the
/// shuffle flag, the length) of a step device whose pattern starts at tick `base`, at `c`,
/// plays the step at the position (`Ok`; also for a pattern of no length) or waits for the
/// next step, which starts within `c.lead` ticks (`Err(v)`, `v` the pattern position as slot
/// 1 computes it).
pub(crate) fn gate_arm(p: &[u8], base: i32, c: &GateClock) -> Result<(), i32> {
    let t = if p[0] != 0 { c.shuffled } else { c.now };
    let period = 48 * p[1] as u32;
    if period == 0 {
        return Ok(());
    }
    let v = (t.wrapping_sub(base) as u32 % period) as i32;
    if ((48 - v % 48) as f64) <= c.lead {
        Err(v)
    } else {
        Ok(())
    }
}

/// The plugin's Gate Pattern Mode on one pattern section (not in the original; task-218,
/// `docs/plugin.md` section 11): the section sounds only while the gate is open, and then plays
/// the gate's pattern, from the moment it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Gate {
    /// The gate is in use; off (the default) is the original's behavior.
    pub on: bool,
    /// The gate is open (only read when `on`).
    pub open: bool,
    /// The pattern it plays while open, 0..31.
    pub pattern: u8,
}

impl Gate {
    /// On and closed: the device is silent and does not step.
    pub fn closed(&self) -> bool {
        self.on && !self.open
    }

    /// The pattern the bar line and slot 2 latch: the gate's while it is on and open, else the
    /// pattern controller's `ctrl`.
    pub fn latch(&self, ctrl: u8) -> u8 {
        if self.on && self.open {
            self.pattern
        } else {
            ctrl
        }
    }

    /// The change from `old` to `self` opens the gate or switches it to another pattern.
    pub fn starts(&self, old: &Gate) -> bool {
        self.on && self.open && (!old.on || !old.open || old.pattern != self.pattern)
    }

    /// The change from `old` to `self` closes an open (or unused) gate.
    pub fn stops(&self, old: &Gate) -> bool {
        self.closed() && !old.closed()
    }
}

/// What a drum machine sounds (not in the original; task-200): bit `n` of `mask` is set while
/// sound `n` (`crate::tr808::sound`, `crate::tr909::sound`) is sounding, i.e. one of its voices
/// is active with a peak gain at or above [`AUDIBLE`]; bit `n` of `ac` is set when the sound's
/// last hit had accent (a step with AC, or an accented note). `hits[n]` counts the hits of
/// sound `n` (wrapping; every trigger, a retrigger of a sounding voice too): a reader that
/// keeps the counts it saw sees a hit that began and ended between two reads (task-202).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sounding {
    pub mask: u32,
    pub ac: u32,
    pub hits: [u32; 16],
}

/// The gain from which a drum voice counts as sounding: -60 dB of full scale, for a full-scale
/// sample ([`crate::drums::Voice::peak`]).
pub const AUDIBLE: f64 = 0.001;

/// An insert effect: the distortion, the PCF or the compressor.
pub trait InsertEffect: SongDevice {
    /// Slot 15 (0x100135C3): process a channel bus in place.
    fn process(&mut self, bus: &mut Block, ctx: &BlockContext);
    /// Slot 14 (0x100138AC): process the master in place (only the compressor sits there).
    fn process_stereo(&mut self, _l: &mut Block, _r: &mut Block, _ctx: &BlockContext) {}
    /// Slot 16 (0x100130B2): the parameter update, run by every mixer update.
    fn update(&mut self, _ctx: &BlockContext) {}
    /// Not a slot: the fault of the last [`InsertEffect::process`], if it faulted; reading it
    /// clears it. Only the PCF faults.
    fn faulted(&mut self) -> Option<Fault> {
        None
    }
    /// Not a slot: the dword the last [`InsertEffect::process`] left at its entry `esp - 0x1C`
    /// ([`Frame::stack_word`]), `prev` when it did not write there.
    fn stack_word(&self, prev: Option<i32>) -> Option<i32> {
        prev
    }
}

/// The send effect (the delay).
pub trait SendEffect: SongDevice {
    /// Slot 14 (0x10013865): read the send bus, add into the master and refill the send bus with
    /// [`GUARD`] (the delay does that in both its enabled and disabled paths, 0x1000F940).
    fn process(&mut self, send: &mut Block, l: &mut Block, r: &mut Block, ctx: &BlockContext);
    /// Not a slot: the dword the last [`SendEffect::process`] left at the channel slots'
    /// `esp - 0x1C` ([`Frame::stack_word`]), `prev` when it did not write there; `out_end` is
    /// [`Frame::out_end`].
    fn stack_word(&self, _out_end: Option<i32>, prev: Option<i32>) -> Option<i32> {
        prev
    }
    /// Not in the original (task-364, the plugin's Output Routing Delay boxes): after
    /// [`SendEffect::process`] of the same block, the per-channel echo lines. Channel c's line
    /// starts (cleared to 0) when `start[c]` and it is not live; a live line reads its own send
    /// `sends[c]` as the shared line reads the send bus, writes its echo into `outs[2c]` (left)
    /// and `outs[2c + 1]` (right) instead of the master, and empties `sends[c]` to 0 (no
    /// guard, [`EchoLines`]); a line that is not live gives 0. A send effect without lines
    /// (this default) stops every line and gives 0.
    fn echoes(
        &mut self,
        lines: &EchoLines,
        _start: [bool; 4],
        sends: &mut [Block; 4],
        outs: &mut [Block],
    ) {
        lines.stop_all();
        for s in sends.iter_mut() {
            s.fill(0.0);
        }
        for o in outs.iter_mut() {
            o.fill(0.0);
        }
    }
}

/// The song's devices, in the roles the mixer gives them.
pub struct Devices {
    /// Device 0, the mixer device (`CMixerDevice`, vtable 0x10033214), whose parameters the mixer
    /// update reads.
    pub mixer: MixerDevice,
    /// Channel c's source: 0 TB-303 #1, 1 TB-303 #2, 2 TR-808, 3 TR-909 (`song+0x1C8` list,
    /// filled by `sub_10014064` in the ctor's order).
    pub channels: [Box<dyn ChannelDevice>; 4],
    pub dist: Box<dyn InsertEffect>,
    pub pcf: Box<dyn InsertEffect>,
    pub comp: Box<dyn InsertEffect>,
    pub delay: Box<dyn SendEffect>,
    /// The process globals the devices share (the drum counters); a caller may preset them
    /// before an export ([`ProcessState::set_drum_counters`]).
    pub process: ProcessState,
}

impl Devices {
    /// Placeholders everywhere: silent sources, bypassing inserts, an idle send.
    pub fn placeholders() -> Self {
        Devices {
            mixer: MixerDevice::default(),
            channels: std::array::from_fn(|_| Box::new(Silent) as Box<dyn ChannelDevice>),
            dist: Box::new(Bypass),
            pcf: Box::new(Bypass),
            comp: Box::new(Bypass),
            delay: Box::new(IdleSend),
            process: ProcessState::new(),
        }
    }

    /// The engine's devices: the two TB-303s ([`crate::tb303::Tb303`]), the distortion
    /// ([`crate::dist::Distortion`]), the PCF ([`crate::pcf::Pcf`]), the compressor
    /// ([`crate::comp::Compressor`]), the delay ([`crate::delay::Delay`]) and, given the drum
    /// samples, the TR-808 ([`crate::tr808::Tr808`]) and the TR-909 ([`crate::tr909::Tr909`]);
    /// without samples silent drum machines (exact for a song whose drum machines play no
    /// step).
    pub fn implemented(samples: Option<Arc<SampleSet>>) -> Self {
        Self::implemented_with(samples, ProcessState::new())
    }

    /// [`Devices::implemented`] sharing the process globals `process` (the drum counters and
    /// the delay line) with the songs already built on it: in the original every song of the
    /// process shares the DLL's globals ([`crate::process`]).
    pub fn implemented_with(samples: Option<Arc<SampleSet>>, process: ProcessState) -> Self {
        let mut d = Self::placeholders();
        d.process = process;
        d.channels[0] = Box::new(crate::tb303::Tb303::new());
        d.channels[1] = Box::new(crate::tb303::Tb303::new());
        d.dist = Box::new(crate::dist::Distortion::new());
        d.pcf = Box::new(crate::pcf::Pcf::new());
        d.comp = Box::new(crate::comp::Compressor::new());
        d.delay = Box::new(crate::delay::Delay::new(d.process.clone()));
        if let Some(s) = samples {
            d.channels[2] = Box::new(crate::tr808::Tr808::new(s.clone(), d.process.clone()));
            d.channels[3] = Box::new(crate::tr909::Tr909::new(s, d.process.clone()));
        }
        d
    }

    /// The device with id `d` (`sub_10011E60`, `sub_10012B40`: the device list searched by id).
    pub fn device_mut(&mut self, d: song::Device) -> &mut dyn SongDevice {
        use song::Device as D;
        match d {
            D::Mixer => &mut self.mixer,
            D::Tb303_1 => &mut *self.channels[0],
            D::Tb303_2 => &mut *self.channels[1],
            D::Tr808 => &mut *self.channels[2],
            D::Tr909 => &mut *self.channels[3],
            D::Delay => &mut *self.delay,
            D::Distortion => &mut *self.dist,
            D::Pcf => &mut *self.pcf,
            D::Compressor => &mut *self.comp,
        }
    }

    /// Calls `f` on every device in the song's device order (`song+0x18C`, `song+0x1C4`
    /// entries, filled in the ctor's order: mixer, 303, 303, 808, 909, delay, dist, PCF, comp),
    /// which every loop over the devices uses.
    pub fn for_each(&mut self, mut f: impl FnMut(&mut dyn SongDevice)) {
        f(&mut self.mixer);
        for d in &mut self.channels {
            f(&mut **d);
        }
        f(&mut *self.delay);
        f(&mut *self.dist);
        f(&mut *self.pcf);
        f(&mut *self.comp);
    }

    /// Slot 1 on every device in [`Devices::for_each`]'s order (the clock's step loop
    /// 0x1001F433..0x1001F473): a step that divides by zero ends the loop there, as the
    /// original's exception does, so the devices after it do not step.
    pub fn step_all(&mut self, tick: i32, shuffled: i32, tempo: i32) -> Result<(), Fault> {
        let zero = |device: song::Device| {
            move |z: ZeroLength| Fault::PatternZeroLength {
                device,
                pattern: z.pattern,
            }
        };
        self.mixer
            .step(tick, shuffled, tempo)
            .map_err(zero(song::Device::Mixer))?;
        for (c, d) in self.channels.iter_mut().enumerate() {
            let id = song::Device::from_id(1 + c as u8).expect("a channel's device");
            d.step(tick, shuffled, tempo).map_err(zero(id))?;
        }
        self.delay
            .step(tick, shuffled, tempo)
            .map_err(zero(song::Device::Delay))?;
        self.dist
            .step(tick, shuffled, tempo)
            .map_err(zero(song::Device::Distortion))?;
        self.pcf
            .step(tick, shuffled, tempo)
            .map_err(zero(song::Device::Pcf))?;
        self.comp
            .step(tick, shuffled, tempo)
            .map_err(zero(song::Device::Compressor))?;
        Ok(())
    }

    /// Slot 4 on every device.
    pub fn stop_all(&mut self) {
        self.for_each(|d| d.stop());
    }

    /// Slot 5 on every device (msg 33, 0x100141BA..0x100141E5).
    pub fn reset_all(&mut self) {
        self.for_each(|d| d.reset());
    }

    /// Slot 6 on every device (`sub_10013D40`).
    pub fn silence_all(&mut self) {
        self.for_each(|d| d.silence());
    }
}

/// A placeholder source that outputs zeros: what an idle TR-808 or TR-909 outputs (their audio
/// slots 0x100280B0 and 0x1002B6F0 zero the bus, and a voice that is not active adds nothing:
/// the tests of its byte `+8` at 0x1001E4D7, 0x1001E707, 0x1001E9A7; task-023).
pub struct Silent;
impl SongDevice for Silent {}
impl ChannelDevice for Silent {
    fn process(&mut self, bus: &mut Block, _ctx: &BlockContext) {
        bus.fill(0.0);
    }
}

/// A placeholder insert that leaves the signal alone.
pub struct Bypass;
impl SongDevice for Bypass {}
impl InsertEffect for Bypass {
    fn process(&mut self, _bus: &mut Block, _ctx: &BlockContext) {}
}

/// A placeholder send effect that only refills the send bus, as the delay does
/// (0x1000F940; the disabled delay adds nothing to the master).
pub struct IdleSend;
impl SongDevice for IdleSend {}
impl SendEffect for IdleSend {
    fn process(&mut self, send: &mut Block, _l: &mut Block, _r: &mut Block, _ctx: &BlockContext) {
        send.fill(GUARD);
    }
}

/// One mixer channel's parameters (the mixer device's channel block, `sub_10015D10`: mixer
/// `+0x40 + 6c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelParams {
    pub enabled: u8,
    pub level: u8,
    pub pan: u8,
    pub send: u8,
    pub dist: u8,
}

impl Default for ChannelParams {
    /// The mixer device ctor's values (`sub_10019D50`): enabled, level 100, centered, no send,
    /// no distortion.
    fn default() -> Self {
        ChannelParams {
            enabled: 1,
            level: 100,
            pan: 64,
            send: 0,
            dist: 0,
        }
    }
}

/// The mixer device's parameters, which the mixer update reads (`sub_10015D30`: mixer `+0x30`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerParams {
    pub master: u8,
    /// 0 off, 1 the master, 2..5 channel 0..3.
    pub comp_id: u8,
    /// 0 off, 1..4 channel 0..3.
    pub pcf_id: u8,
    pub channels: [ChannelParams; 4],
}

impl Default for MixerParams {
    /// The mixer device ctor's values (`sub_10015400` → `sub_10019CC0`: master 100, comp and PCF
    /// off).
    fn default() -> Self {
        MixerParams {
            master: 100,
            comp_id: 0,
            pcf_id: 0,
            channels: [ChannelParams::default(); 4],
        }
    }
}

impl From<&song::Mixer> for MixerParams {
    fn from(m: &song::Mixer) -> Self {
        MixerParams {
            master: m.master,
            comp_id: m.comp_id,
            pcf_id: m.pcf_id,
            channels: m.channels.map(|c| ChannelParams {
                enabled: c.enabled,
                level: c.level,
                pan: c.pan,
                send: c.delay_send,
                dist: c.dist,
            }),
        }
    }
}

impl MixerParams {
    /// The msg 41 `0/143` block (`sub_10019DE0`): master, comp id, PCF id, two unused bytes,
    /// then per channel enabled, level, pan, send, dist and an unused byte.
    fn from_payload(b: &[u8]) -> Self {
        let mut p = MixerParams {
            master: b[0],
            comp_id: b[1],
            pcf_id: b[2],
            channels: [ChannelParams::default(); 4],
        };
        for (c, ch) in p.channels.iter_mut().enumerate() {
            let o = 5 + 6 * c;
            *ch = ChannelParams {
                enabled: b[o],
                level: b[o + 1],
                pan: b[o + 2],
                send: b[o + 3],
                dist: b[o + 4],
            };
        }
        p
    }
}

/// The mixer device (`CMixerDevice`, vtable 0x10033214, ctor `sub_10015400`): the live
/// parameters at `+0x30`, which the mixer update reads, and the pattern-mode copy at `+0x58`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MixerDevice {
    pub live: MixerParams,
    pub pattern: MixerParams,
}

impl MixerDevice {
    /// The set the mixer's whole-block query 138 (0x100155DA) replies with, which the exe's
    /// save (`sub_438BCE`, 0x438C1A) writes into the song file: pattern mode first copies the
    /// whole live set into the pattern copy (0x100155F4), song mode only the live master and
    /// channel enables (0x10015635..0x10015662), which no controller reaches; the reply is the
    /// pattern copy (0x10015671). The mixer view's query 137 (0x10015589) replies the live set.
    pub fn saved(&self, song_mode: bool) -> MixerParams {
        if !song_mode {
            return self.live;
        }
        let mut p = self.pattern;
        p.master = self.live.master;
        for c in 0..4 {
            p.channels[c].enabled = self.live.channels[c].enabled;
        }
        p
    }
}

impl SongDevice for MixerDevice {
    /// Slot 9, 0x10016280: entering song mode saves the live set into the pattern copy; leaving
    /// it carries the live master and channel enables into the pattern copy, then restores the
    /// live set from it.
    fn set_song_mode(&mut self, on: bool) {
        if on {
            self.pattern = self.live;
        } else {
            self.pattern.master = self.live.master;
            for c in 0..4 {
                self.pattern.channels[c].enabled = self.live.channels[c].enabled;
            }
            self.live = self.pattern;
        }
    }

    /// Msg 143, 0x1001588F: the block goes into the pattern copy; then song mode copies only the
    /// master and the channel enables live (no controller reaches them), pattern mode all of it.
    fn data(&mut self, payload: &[u8], song_mode: bool) {
        self.pattern = MixerParams::from_payload(payload);
        if song_mode {
            self.live.master = self.pattern.master;
            for c in 0..4 {
                self.live.channels[c].enabled = self.pattern.channels[c].enabled;
            }
        } else {
            self.live = self.pattern;
        }
    }

    /// Slot 8, 0x100160F0, at `tick` (slot 7 is the no-op 0x1000F4E0): the pattern copy's
    /// compressor id (controller 1, `+0x5C`) and PCF id (2, `+0x60`), then for each channel c
    /// its level, pan, send and dist (`6..9 + 6c`, `+0x69..+0x6C + 6c`) inserted into the
    /// mixer's track (`sub_1001F900`). The master and the enables have no controller.
    fn insert_pattern(&mut self, track: &mut crate::seq::TrackMut, tick: i32) {
        let p = self.pattern;
        track.insert(tick, 1, p.comp_id);
        track.insert(tick, 2, p.pcf_id);
        for (c, ch) in p.channels.iter().enumerate() {
            let base = 5 + 6 * c as u8;
            track.insert(tick, base + 1, ch.level);
            track.insert(tick, base + 2, ch.pan);
            track.insert(tick, base + 3, ch.send);
            track.insert(tick, base + 4, ch.dist);
        }
    }

    /// Slot 11, 0x10015C00: controller 1 is the compressor id, 2 the PCF id, and `5 + 6c + k`
    /// sets channel c's field k (1 level, 2 pan, 3 send, 4 dist); field 0 (enabled) and the
    /// controllers below 5 are not set. The exe accepts only 1, 2 and `6..9 + 6c` (c = 0..3) on
    /// track 0 at load (`sub_42F8F0`, `docs/song_load.md` section 5; `load::control_range`), so
    /// c is at most 3 (a larger c would write past the channel blocks in the original).
    fn set_param(&mut self, ctrl: u8, value: u8) {
        match ctrl {
            1 => self.live.comp_id = value,
            2 => self.live.pcf_id = value,
            _ => {
                let x = ctrl as i32 - 5;
                let (c, k) = ((x / 6) as u8 as usize, (x % 6) as u8);
                if let Some(ch) = self.live.channels.get_mut(c) {
                    match k {
                        1 => ch.level = value,
                        2 => ch.pan = value,
                        3 => ch.send = value,
                        4 => ch.dist = value,
                        _ => {}
                    }
                }
            }
        }
    }

    /// The mixer has no `{ctrl, v}` message: its live messages are 145 and 147
    /// ([`Engine::mixer_global`], [`Engine::mixer_channel`]).
    fn param_message(&mut self, _ctrl: u8, _value: u8) {}
}

impl MixerDevice {
    /// Msg 145 `{0, v}` (0x10015928): the live master level. It has no controller, so the
    /// record hook is not called.
    pub fn set_master(&mut self, v: u8) {
        self.live.master = v;
    }

    /// Msg 147 `{c, 0, v}` (0x10015A12): channel c's live enabled byte (the panel's mute). It
    /// has no controller, so the record hook is not called. A channel above 3 is ignored (the
    /// original would write past the channel blocks; the panel sends only 0..3).
    pub fn set_enabled(&mut self, c: usize, v: u8) {
        if let Some(ch) = self.live.channels.get_mut(c) {
            ch.enabled = v;
        }
    }
}

/// The insert slots a mixer channel routes its bus through, in processing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Routing {
    /// `+0xC4` of the channel block.
    pub dist: bool,
    /// `+0xC8`.
    pub pcf: bool,
    /// `+0xCC`.
    pub comp: bool,
}

/// One mixer channel's state: the 44-byte block at `song+0xA4 + 44c`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelState {
    /// `+0xA8`: the left gain's target.
    pub target_l: f32,
    /// `+0xA4`: the right gain's target.
    pub target_r: f32,
    /// `+0xB0`: the left gain at the start of the next block.
    pub gain_l: f32,
    /// `+0xAC`.
    pub gain_r: f32,
    /// `+0xB4`: the send gain (no smoothing).
    pub send: f32,
    /// `+0xB8`: the peak meter (display only).
    pub peak: f32,
    /// The meter byte the update writes into the mixer device's channel block (`+5`).
    pub meter: u8,
    pub routing: Routing,
}

impl Default for ChannelState {
    /// The song ctor's values (0x100113AF..0x100113D1): every gain 1e-6, no peak, no insert.
    fn default() -> Self {
        ChannelState {
            target_l: GUARD,
            target_r: GUARD,
            gain_l: GUARD,
            gain_r: GUARD,
            send: GUARD,
            peak: 0.0,
            meter: 0,
            routing: Routing::default(),
        }
    }
}

/// The mixer's state in the song object.
#[derive(Debug, Clone, PartialEq)]
pub struct MixerState {
    /// `song+0x188`: the block counter; the update runs when `counter & 15 == 0`.
    pub counter: u32,
    /// `song+0xA0`: the meter sample index, `(i + 23) & 63` per block.
    pub meter_index: u16,
    pub channels: [ChannelState; 4],
    /// `song+0x17C`.
    pub master_target: f32,
    /// `song+0x180`.
    pub master: f32,
    /// `song+0x184` non-null: the compressor on the master.
    pub master_comp: bool,
    /// `song+0`, `song+4`: the master peak meters (display only).
    pub master_peak: [f32; 2],
    /// The master meter bytes (mixer device `+0x3C`, `+0x3D`).
    pub master_meter: [u8; 2],
    /// `song+0x160C`: the send bus (the delay's input), filled with 1e-6 at load and by msg 33.
    pub send: Block,
}

impl Default for MixerState {
    /// The song ctor's values, before its one mixer update (0x100119D4).
    fn default() -> Self {
        MixerState {
            counter: COUNTER_INIT,
            meter_index: 0,
            channels: [ChannelState::default(); 4],
            master_target: 1.0,
            master: 1.0,
            master_comp: false,
            master_peak: [0.0; 2],
            master_meter: [0; 2],
            send: [GUARD; BLOCK],
        }
    }
}

/// The output side of `sub_100139E0`: the leftover block and its position.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputState {
    /// `song+0x208`: `L > 0` means samples `L..64` of the leftover block are still to be output.
    pub leftover_pos: i32,
    /// `song+0x20C`, channels 0 (L) and 1 (R) of the 18 (the others are never enabled).
    pub leftover: [Block; 2],
}

impl Default for OutputState {
    /// The song ctor's values (0x10011406, 0x10011519): position 0, zeros.
    fn default() -> Self {
        OutputState {
            leftover_pos: 0,
            leftover: [[0.0; BLOCK]; 2],
        }
    }
}

/// The frame's whole state, which a caller may set to reproduce a capture protocol
/// (`docs/export_state.md`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EngineState {
    pub mixer: MixerState,
    pub output: OutputState,
}

/// The mono taps of one block ([`Frame::block_taps`]): `[0..4]` mixer channel c's bus (0
/// 303-1, 1 303-2, 2 808, 3 909) after its inserts, where ReWire's channels 2, 3, 4 and 11 are
/// taken (task-256, `docs/rewire.md` section 4); from [`TAP_808`] the 808's own outputs and from
/// [`TAP_909`] the 909's, one per entry of their tables (task-300, [`crate::tr808::OUTPUTS`],
/// [`crate::tr909::OUTPUTS`]).
pub type Taps = [Block; TAP_WIDTH];

/// The first tap of the 808's own outputs.
pub const TAP_808: usize = 4;
/// The first tap of the 909's own outputs.
pub const TAP_909: usize = TAP_808 + crate::tr808::OUTPUTS.len();
/// Not in the original (task-364): the first of the echo taps, two per mixer channel, the left
/// and right echo of channel c at `TAP_ECHO + 2c` and `TAP_ECHO + 2c + 1`: its echoes when its
/// Delay box is unchecked ([`OutputRouting::delay_to_mix`]), else 0. The taps before it are one
/// per plugin aux output.
pub const TAP_ECHO: usize = TAP_909 + crate::tr909::OUTPUTS.len();
/// The tap values one frame of [`Engine::render_taps`] holds: one per mixer channel, then one
/// per drum output, then the echoes.
pub const TAP_WIDTH: usize = TAP_ECHO + 2 * 4;
/// The bits of [`OutputRouting::to_bits`]: one per tap before [`TAP_ECHO`], then one per mixer
/// channel's Delay box.
pub const ROUTING_BITS: usize = TAP_ECHO + 4;

/// The taps of mixer channel c's own outputs (the 808's and the 909's; empty for the 303s).
pub const fn drum_taps(c: usize) -> std::ops::Range<usize> {
    match c {
        2 => TAP_808..TAP_909,
        3 => TAP_909..TAP_WIDTH,
        _ => 0..0,
    }
}

/// Not in the original's export path (task-300, the plugin's Options > Output Routing): what
/// goes into the master and into the drum machines' buses, as ReWire's enabled channels decide
/// it (`docs/rewire.md` section 4). The default, everything in, is the export's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputRouting {
    /// Mixer channel c goes to Mix-L/R. Off, the channel skips its gain smoothing and its pan
    /// and mix loop (ReWire's bypass, 0x100136AB/0x100136B1; its gains freeze, quirk Q-6) but
    /// keeps its meter and its delay send.
    pub to_mix: [bool; 4],
    /// The 808's outputs ([`crate::tr808::OUTPUTS`]) go to its bus. Off, the output's voices add
    /// into the output only.
    pub to_808: [bool; crate::tr808::OUTPUTS.len()],
    /// The same for the 909 ([`crate::tr909::OUTPUTS`]).
    pub to_909: [bool; crate::tr909::OUTPUTS.len()],
    /// Not in ReWire (task-364, the Delay boxes): mixer channel c's delay send goes to the
    /// shared send bus, so its echoes are in Mix-L/R. Off, the send goes to the channel's own
    /// echo line ([`EchoLines`], when its process has them), whose echoes are its echo taps
    /// ([`TAP_ECHO`]) and not in the master.
    pub delay_to_mix: [bool; 4],
}

impl Default for OutputRouting {
    fn default() -> Self {
        OutputRouting {
            to_mix: [true; 4],
            to_808: [true; crate::tr808::OUTPUTS.len()],
            to_909: [true; crate::tr909::OUTPUTS.len()],
            delay_to_mix: [true; 4],
        }
    }
}

impl OutputRouting {
    /// Which of mixer channel c's own outputs go to its bus (empty for the 303s).
    pub fn to_bus(&self, c: usize) -> &[bool] {
        match c {
            2 => &self.to_808,
            3 => &self.to_909,
            _ => &[],
        }
    }

    /// The routing as bits, bit k for tap k before [`TAP_ECHO`] ([`Taps`]: the mixer channels
    /// to the Mix, then the 808's and the 909's outputs to their bus), then bit
    /// `TAP_ECHO + c` for channel c's Delay box; set is in, the default all set.
    pub fn to_bits(&self) -> u32 {
        let all = self
            .to_mix
            .iter()
            .chain(&self.to_808)
            .chain(&self.to_909)
            .chain(&self.delay_to_mix);
        all.enumerate()
            .fold(0, |b, (k, &on)| b | ((on as u32) << k))
    }

    /// [`OutputRouting::to_bits`] back; bits past [`ROUTING_BITS`] are ignored.
    pub fn from_bits(bits: u32) -> OutputRouting {
        let mut r = OutputRouting::default();
        let all = r
            .to_mix
            .iter_mut()
            .chain(&mut r.to_808)
            .chain(&mut r.to_909)
            .chain(&mut r.delay_to_mix);
        for (k, on) in all.enumerate() {
            *on = bits & (1 << k) != 0;
        }
        r
    }
}

const _: () = assert!(ROUTING_BITS <= 32, "the routing's bits fit a u32");

/// The drum machine's own outputs of one block ([`ChannelDevice::process_split`],
/// [`crate::drums::render_split`]): `outs[o]` is output o's block, `to_bus[o]` whether its
/// voices also go to the bus, and with `copy` an output on the bus gets the same terms too.
pub struct Split<'a> {
    pub outs: &'a mut [Block],
    pub to_bus: &'a [bool],
    pub copy: bool,
}

/// The mixer and its devices: everything one block touches.
pub struct Frame {
    pub state: MixerState,
    /// `song+0x16D`, the sound-model byte non-zero: the pan-dependent send.
    pub vintage: bool,
    pub devices: Devices,
    /// `song+8`, run by every block.
    pub seq: Sequencer,
    tables: Arc<Tables>,
    /// `unk_1010012C`: the channel bus every device renders into in turn (a process global).
    bus: Block,
    /// Not in the original: the blocks started so far, for [`FaultRecord::block`].
    pub blocks: u64,
    /// The dword at the mixer block's `esp - 0x24`, which is the entry `esp - 0x1C` of the
    /// channel devices' and inserts' slots and so the PCF's uninitialised `var_1C`
    /// ([`BlockContext::stack_word`], [`crate::pcf::Pcf::quotient`]); `None` where the original
    /// leaves a heap address or something else the engine cannot know. Every code that writes
    /// that address sets it, in the original's order ([`Frame::block`], [`Engine::render`]).
    pub stack_word: Option<i32>,
    /// The address of the last right-channel sample the current block renders into, at the
    /// preferred base: `unk_100F012C + 4*(pos + 63)` for a whole block at frame `pos` of the
    /// call, `None` for the partial block, which renders into the leftover block in the song
    /// object (`song+0x30C`, a heap address). Set by [`Engine::render`]; the delay leaves it on
    /// the stack ([`SendEffect::stack_word`]).
    pub out_end: Option<i32>,
    /// Not in the original (task-218, the user's decision of task-222): channel c's pattern
    /// gate has just closed; its next block fades the bus out linearly
    /// ([`gate_fade_gain`]), then slot 6 runs on the device.
    pub gate_fade: [bool; 4],
    /// Not in the original (task-242): the note-mode clock, a fractional tick, or `None` (off,
    /// as every song starts). While it runs and the song is stopped, each block advances it as
    /// the song's clock advances its position and the inserts see its tick
    /// ([`BlockContext::tick`]) in place of the stopped song's, so that the PCF steps through
    /// its wave in the plugin's note mode ([`Engine::set_note_clock`]).
    pub note_clock: Option<f64>,
    /// Not in the original's export path (task-300): the plugin's output routing.
    pub routing: OutputRouting,
    /// Not in the original: where the drum outputs a block renders without taps go.
    scratch: Box<Taps>,
    /// Not in the original (task-364): each mixer channel's own send bus, for its echo line
    /// ([`OutputRouting::delay_to_mix`] off), 0 between blocks (no guard, [`EchoLines`]).
    echo_send: [Block; 4],
}

/// What [`Engine::set_note_clock`] does to the note-mode clock ([`Frame::note_clock`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteClock {
    /// Off: the blocks see the song's tick.
    Off,
    /// Running on from where it is; a clock that was off starts at the song's position.
    Run,
    /// At this fractional tick (the host's position), running.
    At(f64),
}

/// The gain of sample `i` (0..64) of a closed gate's fade-out block: `(63 - i) / 64`, from
/// 63/64 to 0 (task-222: one 64-frame block, 1.45 ms, linear).
pub fn gate_fade_gain(i: usize) -> f64 {
    (BLOCK - 1 - i) as f64 / BLOCK as f64
}

/// `unk_100F012C`: the right channel's float output of a render call (0x10013A3A), at the
/// preferred base 0x10000000.
pub const OUT_RIGHT: i32 = 0x100F_012C;

/// What the render call's try-lock (`sub_10009450` at 0x10013A5E: `WaitForSingleObject(h, 0)`
/// through `[0x1002F00C]`) leaves at [`Frame::stack_word`]'s address: the system DLLs' code
/// below it writes there, last a 0 (ntdll; measured with a write watchpoint on the test
/// machine's Windows 11 in every render call, task-072). It is the slot's value at the start of
/// every call's first block.
pub const LOCK_WORD: i32 = 0;

fn st(x: f64) -> f32 {
    x as f32
}

fn abs_bits(x: f32) -> f32 {
    // `cmp dword, 80000000h; jbe` then `fchs`: the sign cleared for every negative value
    f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
}

/// The meter byte: `0x7F` above full scale, else `trunc(x * 127)` (`fistp` with truncation; the
/// low byte is stored).
fn meter_byte(x: f64, full: bool) -> u8 {
    if full {
        0x7F
    } else {
        (x * METER_SCALE as f64) as i64 as u8
    }
}

impl Frame {
    pub fn new(tables: Arc<Tables>, devices: Devices) -> Self {
        Frame {
            state: MixerState::default(),
            vintage: false,
            devices,
            seq: Sequencer::default(),
            tables,
            bus: [0.0; BLOCK],
            blocks: 0,
            stack_word: None,
            out_end: None,
            gate_fade: [false; 4],
            note_clock: None,
            routing: OutputRouting::default(),
            scratch: Box::new([[0.0; BLOCK]; TAP_WIDTH]),
            echo_send: [[0.0; BLOCK]; 4],
        }
    }

    /// The tick the block's devices and inserts see ([`BlockContext::tick`]), after the song's
    /// clock ran: the song's tick, or, with the note-mode clock on and the song stopped, the
    /// note-mode clock's after this block's advance (not in the original, task-242; the
    /// advance is the song clock's, `tempo * TEMPO_STEP` added to the position, 0x1001EF51).
    fn block_tick(&mut self) -> i32 {
        match &mut self.note_clock {
            Some(c) if self.seq.globals.play == 0 => {
                let tempo = self.seq.globals.tempo as i32;
                *c += tempo as f64 * crate::seq::TEMPO_STEP;
                crate::seq::trunc(*c)
            }
            _ => self.seq.tick_pos(),
        }
    }

    pub fn tables(&self) -> &Tables {
        &self.tables
    }

    /// The mixer update `sub_10012C14`, every 16 blocks and once at the end of the song ctor.
    pub fn mixer_update(&mut self) {
        let t = &self.tables.level;
        let pan = &self.tables.pan;
        let p = self.devices.mixer.live;
        let ctx = BlockContext {
            tables: &self.tables,
            meter_index: self.state.meter_index as usize,
            tempo: self.seq.globals.tempo,
            tick: self.seq.tick_pos(),
            stack_word: None,
        };
        for (c, ch) in self.state.channels.iter_mut().enumerate() {
            let cp = p.channels[c];
            // 0x10012C9A..0x10012CA7 `PAN[level*128 + pan]`, 0x10012CCD/0x10012D1A `T[level]`,
            // 0x10012CD4 `T[send]`, no bound: each byte above 127 is clamped to 127 (OB-29,
            // task-340 A)
            let lev = if cp.enabled != 0 {
                cp.level.min(127)
            } else {
                0
            } as usize;
            let pg = pan[lev][cp.pan.min(127) as usize];
            // 0x10012C8C..0x10012CBC: fld 1e-6; fadd PAN[0] → +0xA8; fadd PAN[1] → +0xA4
            ch.target_l = st(OFFSET as f64 + pg[0] as f64);
            ch.target_r = st(OFFSET as f64 + pg[1] as f64);
            let ts = t[cp.send.min(127) as usize] as f64;
            ch.send = if !self.vintage {
                // 0x10012CCD: T[lev] * T[send] + 1e-6
                st(t[lev] as f64 * ts + OFFSET as f64)
            } else {
                // 0x10012CF2: (PAN[0] + PAN[1]) * T[send] * 0.5 + 1e-6
                st((pg[0] as f64 + pg[1] as f64) * ts * VINTAGE_SEND + VINTAGE_OFFSET)
            };
            // 0x10012D1A..0x10012D96: the meter byte, then the peak decays
            let m = t[lev] as f64 * ch.peak as f64;
            ch.meter = meter_byte(m, m > METER_FULL as f64);
            ch.peak = st(ch.peak as f64 * METER_DECAY as f64);
            ch.routing = Routing {
                dist: cp.dist != 0,
                pcf: p.pcf_id as usize == c + 1,
                comp: p.comp_id as usize == c + 2,
            };
        }
        // 0x100130A4: slot 16 of every insert, in list order (`song+0x1EC`: dist, PCF, comp)
        self.devices.dist.update(&ctx);
        self.devices.pcf.update(&ctx);
        self.devices.comp.update(&ctx);
        // 0x100130D7: 2 * T[master] + 1e-6; 0x100130DF reads `T[master]` with no bound: a byte
        // above 127 is clamped to 127 (OB-29)
        self.state.master_target =
            st(MASTER_SCALE as f64 * t[p.master.min(127) as usize] as f64 + OFFSET as f64);
        self.state.master_comp = p.comp_id == 1;
        // 0x10013189..0x100131FD: the master meters (an integer compare of the float bits)
        for k in 0..2 {
            let pk = self.state.master_peak[k];
            if pk.to_bits() as i32 > 1.0f32.to_bits() as i32 {
                self.state.master_peak[k] = 1.0;
                self.state.master_meter[k] = 0x7F;
            } else {
                self.state.master_meter[k] = meter_byte(pk as f64, false);
            }
        }
        for k in 0..2 {
            self.state.master_peak[k] = st(self.state.master_peak[k] as f64 * METER_DECAY as f64);
        }
    }

    /// Not in the original (task-358, the plugin's preview): mixer channel c's L and R gains
    /// jump to their targets, f32 copies of the last mixer update's (`+0xA8`, `+0xA4` into
    /// `+0xB0`, `+0xAC`). A channel out of Mix-L/R keeps its gains frozen ([`OutputRouting`],
    /// quirk Q-6); the plugin's preview, which puts every channel in the Mix, snaps them so
    /// that the channel enters at its level and pan instead of gliding from stale gains. The
    /// next block's smoothing then starts from the targets.
    pub fn snap_gains(&mut self, c: usize) {
        let ch = &mut self.state.channels[c];
        ch.gain_l = ch.target_l;
        ch.gain_r = ch.target_r;
    }

    /// The mixer block `sub_10013444`: one block into the master buses `l` and `r`. A
    /// [`Fault`] ends it where the original's exception does, right after the faulting insert:
    /// the rest of the block (later channels, the send, the master) does not run.
    pub fn block(&mut self, l: &mut Block, r: &mut Block) -> Result<(), Fault> {
        self.block_taps(l, r, None)
    }

    /// [`Frame::block`], and with `taps` the signals ReWire's device channels 2, 3, 4 and 11
    /// carry (not in the original's export path, task-256: the plugin's per-device outputs;
    /// `docs/rewire.md` section 4), as copies: `taps[c]` is mixer channel c's bus after its
    /// inserts (0x100135AF..0x100135F1), before its meter, send, level, pan and on switch. The
    /// bus is stored f32, so the tap is exact. Nothing is taken out of the master, so `l` and
    /// `r` are bit-identical to [`Frame::block`]'s. A fault leaves the taps of the channels it
    /// did not reach as they were.
    ///
    /// The drum machines' own outputs (task-300) are their taps from [`TAP_808`]: each output's
    /// voice sum, a copy when the output goes to the bus. [`Frame::routing`] takes channels
    /// out of the master and drum outputs out of their bus, as ReWire does; with the default
    /// routing nothing changes.
    pub fn block_taps(
        &mut self,
        l: &mut Block,
        r: &mut Block,
        mut taps: Option<&mut Taps>,
    ) -> Result<(), Fault> {
        self.blocks += 1;
        if self.state.counter & (UPDATE_PERIOD - 1) == 0 {
            self.mixer_update();
            // 0x10012C3A: the compressor id (the dword at the mixer data's +4) into its local at
            // the slot's address
            self.stack_word = Some(self.devices.mixer.live.comp_id as i32);
        }
        self.state.counter = self.state.counter.wrapping_add(1);
        if self.seq.tick(&mut self.devices)? {
            // 0x1001F3B3: the tempo (globals +4) the step loop passes, into its local there
            self.stack_word = Some(self.seq.globals.tempo as i32);
        }
        let mi = (self.state.meter_index + METER_STEP) & 63;
        self.state.meter_index = mi;
        let mi = mi as usize;
        l.fill(GUARD);
        r.fill(GUARD);
        let tick = self.block_tick();
        let mut ctx = BlockContext {
            tables: &self.tables,
            meter_index: mi,
            tempo: self.seq.globals.tempo,
            tick,
            stack_word: None,
        };
        let bus = &mut self.bus;
        let routing = self.routing;
        let copy = taps.is_some();
        // task-364: the per-channel echo lines, when the process has them
        let echo = self.devices.process.echo_lines().is_some();
        for (c, ch) in self.state.channels.iter_mut().enumerate() {
            // task-300: the drum machine's own outputs, when they are tapped or some leave the
            // bus; else the export's render
            let to_bus = routing.to_bus(c);
            let mut outs = if to_bus.is_empty() || (!copy && !to_bus.contains(&false)) {
                None
            } else {
                let r = drum_taps(c);
                Some(match taps.as_deref_mut() {
                    Some(t) => &mut t[r],
                    None => &mut self.scratch[r],
                })
            };
            match outs.as_deref_mut() {
                None => self.devices.channels[c].process(bus, &ctx),
                Some(o) => {
                    let split = Split {
                        outs: o,
                        to_bus,
                        copy,
                    };
                    self.devices.channels[c].process_split(bus, split, &ctx);
                }
            }
            if self.devices.channels[c].gate().closed() {
                // not in the original (task-218): a gate that has just closed fades the section
                // out over this block (task-222), then its voices are silenced (slot 6); a
                // closed gate's section is silent, its own outputs too (task-300)
                let own = outs.into_iter().flat_map(|o| o.iter_mut());
                if self.gate_fade[c] {
                    self.gate_fade[c] = false;
                    for b in std::iter::once(&mut *bus).chain(own) {
                        for (i, x) in b.iter_mut().enumerate() {
                            *x = st(*x as f64 * gate_fade_gain(i));
                        }
                    }
                    self.devices.channels[c].silence();
                } else {
                    for b in std::iter::once(&mut *bus).chain(own) {
                        b.fill(0.0);
                    }
                }
            }
            // the word the audio slot leaves at its esp0 - 0x1C (the 303s leave the slot as it
            // was); the distortion (0x10010A50: no local there, calls only below its esp) leaves
            // it for the PCF after it
            if let Some(w) = self.devices.channels[c].stack_word() {
                self.stack_word = Some(w);
            }
            let inserts = [
                (ch.routing.dist, &mut self.devices.dist),
                (ch.routing.pcf, &mut self.devices.pcf),
                (ch.routing.comp, &mut self.devices.comp),
            ];
            for (routed, ins) in inserts {
                if routed {
                    ctx.stack_word = self.stack_word;
                    ins.process(bus, &ctx);
                    if let Some(f) = ins.faulted() {
                        return Err(f);
                    }
                    self.stack_word = ins.stack_word(self.stack_word);
                }
            }
            // task-256: the channel's tap, where ReWire's channel buffer is (after the inserts
            // 0x100135AF..0x100135F1, before the meter, the send, the level and the pan)
            if let Some(t) = taps.as_deref_mut() {
                t[c] = *bus;
            }
            // 0x100135FA: the channel's peak meter
            let v = abs_bits(bus[mi]);
            if v > ch.peak {
                ch.peak = v;
            }
            // 0x1001364A..0x1001369D (entered at 0x10013650): send += bus * sendGain; task-364:
            // into the channel's own send bus when its Delay box is unchecked
            let send = if echo && !routing.delay_to_mix[c] {
                &mut self.echo_send[c]
            } else {
                &mut self.state.send
            };
            let sg = ch.send as f64;
            for (s, &b) in send.iter_mut().zip(bus.iter()) {
                *s = st(b as f64 * sg + *s as f64);
            }
            // task-300: a channel out of Mix-L/R skips the smoothing and the pan and mix loop,
            // as a channel on its ReWire output does (`cmp eax, ebp` 0x100136AB, `jnz` 0x100136B1)
            if !routing.to_mix[c] {
                continue;
            }
            // 0x100136B7: smoothing, n = old*0.93 + target*0.07 stored as f32; the ramp steps
            // from the stored old value by (n_unrounded - old)/32 every two samples
            let old_l = ch.gain_l as f64;
            let old_r = ch.gain_r as f64;
            let new_l = old_l * KEEP + ch.target_l as f64 * TAKE;
            let new_r = old_r * KEEP + ch.target_r as f64 * TAKE;
            ch.gain_l = st(new_l);
            ch.gain_r = st(new_r);
            let dl = (new_l - old_l) * RAMP;
            let dr = (new_r - old_r) * RAMP;
            // 0x10013742: the pan and mix loop
            let (mut gl, mut gr) = (old_l, old_r);
            for i in (0..BLOCK).step_by(2) {
                for j in i..i + 2 {
                    let b = bus[j] as f64;
                    l[j] = st(b * gl + l[j] as f64);
                    r[j] = st(b * gr + r[j] as f64);
                }
                gl += dl;
                gr += dr;
            }
        }
        // 0x10013844: the send effect
        ctx.stack_word = None;
        self.devices.delay.process(&mut self.state.send, l, r, &ctx);
        self.stack_word = self.devices.delay.stack_word(self.out_end, self.stack_word);
        // task-364: the echo lines of the channels whose echoes leave the Mix, with this
        // block's delay settings; their echoes go to the echo taps, not to the master
        let outs = match taps {
            Some(t) => Some(&mut t[TAP_ECHO..]),
            None if echo => Some(&mut self.scratch[TAP_ECHO..]),
            None => None,
        };
        if let Some(outs) = outs {
            let start = routing.delay_to_mix.map(|on| !on);
            match self.devices.process.echo_lines() {
                Some(lines) if lines.any_live() || start.contains(&true) => {
                    self.devices
                        .delay
                        .echoes(lines, start, &mut self.echo_send, outs);
                }
                _ => {
                    for o in outs.iter_mut() {
                        o.fill(0.0);
                    }
                }
            }
        }
        // 0x10013883: the compressor on the master
        if self.state.master_comp {
            self.devices.comp.process_stereo(l, r, &ctx);
        }
        // 0x100138AE: the master gain, constant over the block, unrounded
        let m = self.state.master as f64 * KEEP + self.state.master_target as f64 * TAKE;
        self.state.master = st(m);
        for x in l.iter_mut().chain(r.iter_mut()) {
            *x = st(*x as f64 * m);
        }
        // 0x10013960: the master peak meters
        for (k, buf) in [&*l, &*r].into_iter().enumerate() {
            let v = abs_bits(buf[mi]);
            if v > self.state.master_peak[k] {
                self.state.master_peak[k] = v;
            }
        }
        Ok(())
    }
}

/// The float-to-int16 conversion of `sub_100139E0` (0x10013C4E): `x = f * 32768` in f64,
/// clamped to the f32 constants 32767 and -32768 (a NaN takes the lower bound), truncated
/// toward zero (`fistp` under a truncating control word).
pub fn to_i16(f: f32) -> i16 {
    let x = f as f64 * SCALE;
    let x = if x > CLAMP_HI as f64 {
        CLAMP_HI as f64
    } else if x.is_nan() || x < CLAMP_LO as f64 {
        CLAMP_LO as f64
    } else {
        x
    };
    x as i64 as i16
}

/// What top-level msg 53 finds when it makes a song current (`sub_1001BDA4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    /// Another song was current: in the app always ("Untitled song" exists from the start, and
    /// an opened song replaces it), and in rbhost by default.
    ReplacesCurrent {
        /// The current song's play flag (`sub_10013DA0()+1`, its globals byte 1 at
        /// `song+0x159`, set by play 0x1001F80A and cleared by stop 0x100218CA), tested at
        /// 0x1001BDC7. `false` in every corpus capture: the untitled song is never played.
        current_playing: bool,
    },
    /// No song was current (rbhost `--no-untitled`).
    NoneCurrent,
}

/// The song object as `SafeSoundCallback` drives it.
pub struct Engine {
    pub frame: Frame,
    pub output: OutputState,
    /// `unk_100E012C`, `unk_100F012C`: the float output of the current call.
    out: [Box<[f32; MAX_FRAMES]>; 2],
    /// Not in the original: the render calls that ended in a [`Fault`].
    fault: Option<FaultRecord>,
    /// Not in the original: the batch [`Engine::load`] stopped at.
    refused: Option<LoadRefused>,
    /// Not in the original (task-256): the taps of the whole block being rendered, and those
    /// of the partial block whose leftover frames the next [`Engine::render_taps`] outputs
    /// first.
    taps: Box<[Taps; 2]>,
    /// Not in the original (task-306): the track lists before the last Initialize command,
    /// for orb's Undo ([`Engine::keep_undo`], [`Engine::undo_init`]).
    undo: Option<Box<crate::seq::Pool>>,
    /// Not in the original (task-171): an id the engine's builder may give it, 0 by default.
    /// The engine never reads it; the web player names the engines it built with it
    /// (orb-player's `remote::Player`), so it can tell them from any other engine.
    pub build_id: u64,
}

fn zero_buf() -> Box<[f32; MAX_FRAMES]> {
    vec![0.0; MAX_FRAMES]
        .into_boxed_slice()
        .try_into()
        .ok()
        .unwrap()
}

fn block_mut(buf: &mut [f32], at: usize) -> &mut Block {
    (&mut buf[at..at + BLOCK]).try_into().unwrap()
}

/// Frames `src` of the block taps `t` into the frame-interleaved `out` from frame `at`
/// ([`Engine::render_taps`]).
fn put_taps(t: &Taps, src: std::ops::Range<usize>, out: &mut [f32], at: usize) {
    for (k, i) in src.enumerate() {
        let f = &mut out[TAP_WIDTH * (at + k)..TAP_WIDTH * (at + k + 1)];
        for (x, tap) in f.iter_mut().zip(t.iter()) {
            *x = tap[i];
        }
    }
}

impl Engine {
    /// A new song as the ctor `sub_10011350` leaves it: the constructor state, every device's
    /// slot 7 then slot 8 with its own track ([`SongDevice::init_track`], 0x10011941 and
    /// 0x10011985), the tempo 140000 (`sub_1001FCD0`, 0x100119BF), a locate to 0 (0x100119CC,
    /// which relocates every device), then one mixer update with the mixer device's default
    /// parameters (0x100119D4).
    pub fn new(tables: Arc<Tables>, devices: Devices) -> Self {
        let mut e = Engine::with_state(tables, devices, EngineState::default());
        let f = &mut e.frame;
        for d in song::Device::ALL {
            f.devices
                .device_mut(d)
                .init_track(&mut f.seq.track_mut(d.id() as usize));
        }
        f.seq.set_tempo(140_000);
        f.seq.locate(0, &mut f.devices);
        f.mixer_update();
        e
    }

    /// A song with an explicit frame state, the sequencer's ctor state and no constructor
    /// update.
    pub fn with_state(tables: Arc<Tables>, devices: Devices, state: EngineState) -> Self {
        let mut frame = Frame::new(tables, devices);
        frame.state = state.mixer;
        Engine {
            frame,
            output: state.output,
            out: [zero_buf(), zero_buf()],
            fault: None,
            refused: None,
            taps: Box::new([[[0.0; BLOCK]; TAP_WIDTH]; 2]),
            undo: None,
            build_id: 0,
        }
    }

    /// The faults of the render calls so far: the first, and how many calls faulted. A faulting
    /// call leaves its int16 buffer as the caller had it, as the original does.
    pub fn fault(&self) -> Option<&FaultRecord> {
        self.fault.as_ref()
    }

    /// The batch the last [`Engine::load`] stopped at, if the pool refused one.
    pub fn load_refused(&self) -> Option<&LoadRefused> {
        self.refused.as_ref()
    }

    /// The song load's messages (`docs/song_load.md` section 2, steps 5 and 6), in order: msg
    /// 36, the msg-41 device blocks of the song's [`song::LoadForm`] in the exe's order (for a
    /// 1.x song then the 909's msg 74), the msg-37 batches of [`song::Song::batches`], then
    /// msg 32. None of them runs a mixer update.
    ///
    /// A batch the pool refuses ([`crate::seq::Sequencer::add_events`]) ends the load there, as
    /// the exe's `XOutOfMemory` does: no later batch and no msg 32. The engine keeps the events
    /// of the batches before it, as the DLL's song does (the exe never closes that song,
    /// `docs/original_bugs.md` OB-20); the exe opens no window for it, so the caller should not
    /// play it. The refusal is returned and kept ([`Engine::load_refused`]).
    pub fn load(&mut self, song: &impl song::LoadSource) -> Result<(), LoadRefused> {
        self.refused = None;
        self.set_globals(song.globals());
        for &d in song.form().device_blocks() {
            self.device_data(d, &song.device_payload(d));
        }
        if song.form() == song::LoadForm::Rb1x {
            // 909 msg 74 {0, 0} (0x1002BF12): the live enabled byte, then the record hook,
            // which does nothing with record off
            self.set_param(song::Device::Tr909, 0, 0);
        }
        // the batches, then what they leave of each track as one more batch
        let tracks = song.tracks();
        let rest = (0..tracks.len()).map(|t| (t, usize::MAX));
        let plan = song
            .batches()
            .iter()
            .map(|b| (b.track as usize, b.len as usize));
        let mut sent = [0usize; 9];
        for (t, len) in plan.chain(rest) {
            let left = &tracks[t][sent[t]..];
            let batch = &left[..len.min(left.len())];
            // sub_436B6F and sub_430163 send no batch without events
            if batch.is_empty() {
                continue;
            }
            let free = self.frame.seq.free_nodes();
            if !self.frame.seq.add_events(t, batch) {
                let r = LoadRefused {
                    track: t as u8,
                    first: sent[t] as u32,
                    count: batch.len() as u32,
                    free: free as u32,
                };
                self.refused = Some(r);
                return Err(r);
            }
            sent[t] += batch.len();
        }
        self.relocate();
        Ok(())
    }

    /// Song msg 36, 0x100126B2: the global struct, applied field by field in this order: song
    /// mode, play or stop, record, loop on, tempo, locate, loop start, loop end, shuffle, then
    /// the stores of byte 21 (`+0x16D`, the sound model) and byte 22 (`+0x16E`).
    pub fn set_globals(&mut self, g: &song::Globals) {
        let f = &mut self.frame;
        let (seq, d) = (&mut f.seq, &mut f.devices);
        seq.set_song_mode(g.song_mode, d);
        if g.play == 0 {
            seq.stop(d);
        } else {
            seq.play(d);
        }
        seq.set_record(g.byte2, d);
        seq.set_loop_on(g.loop_on);
        seq.set_tempo(g.tempo);
        seq.locate(g.locate as i32, d);
        seq.set_loop_start(g.loop_start);
        seq.set_loop_end(g.loop_end);
        seq.set_shuffle(g.shuffle);
        seq.globals.vintage = g.vintage;
        seq.globals.byte22 = g.byte22;
        f.vintage = g.is_vintage();
        let v = f.vintage;
        f.devices.for_each(|d| d.set_sound_model(v));
    }

    /// Song msg 41 (0x1001285E): device `d`'s data block, with the current song mode.
    pub fn device_data(&mut self, d: song::Device, payload: &[u8]) {
        let f = &mut self.frame;
        let song_mode = f.seq.globals.song_mode != 0;
        f.devices.device_mut(d).data(payload, song_mode);
    }

    /// Song msg 32 (0x10012526): locate to the current tick, which chases the tracks in song
    /// mode and relocates the devices.
    pub fn relocate(&mut self) {
        let f = &mut self.frame;
        let t = f.seq.tick_pos();
        f.seq.locate(t, &mut f.devices);
    }

    /// Top-level msg 53, `sub_1001BDA4`, making this song the pending one (0x1001BDB6) and, unless
    /// the current song is playing, the current one.
    pub fn activate(&mut self, a: Activation) {
        match a {
            // 0x1001BDC7..0x1001BDCC: the current song is playing, so the routine returns at
            // 0x1001BE03 with no slot 6 and no switch; the switch is made later by
            // `sub_1001BE74`, when the pending song is played (msg 35 `{1,1}`, `sub_1001BF50`) or
            // on a MIDI Start (`sub_1001C524`). The engine holds one song, so this arm leaves the
            // new song not current; the real-time player (`orb-player`) models the switch
            // (docs/export_state.md §3)
            Activation::ReplacesCurrent {
                current_playing: true,
            } => {}
            // 0x1001BDD0: the old song's slot 6 (`sub_10013D40`); of it only the delay's
            // 0x100100E0 reaches this song: it refills the process-global delay line and sets
            // its gate. Every delay's slot 6 does only that, so this song's delay stands in for
            // the old one's ([`crate::delay::Delay`] refills [`ProcessState`]'s line).
            Activation::ReplacesCurrent {
                current_playing: false,
            } => self.frame.devices.delay.silence(),
            // 0x1001BDF3: slot 6 on this song's own devices
            Activation::NoneCurrent => self.frame.devices.silence_all(),
        }
    }

    /// The process globals of this song's devices.
    pub fn process_state(&self) -> &ProcessState {
        &self.frame.devices.process
    }

    pub fn state(&self) -> EngineState {
        EngineState {
            mixer: self.frame.state.clone(),
            output: self.output.clone(),
        }
    }

    /// `sub_100139E0(song, buf, n)`: renders `n` frames (clamped to 16384) of interleaved int16
    /// stereo into `buf[..2n]`, through the leftover block. A call with `n = 0` renders nothing
    /// but drops a pending leftover (`L` becomes `L - 64`).
    pub fn render(&mut self, buf: &mut [i16], n: usize) {
        self.render_with(buf, n, None);
    }

    /// [`Engine::render`], and the mono taps of the frames rendered (not in the original,
    /// task-256; [`Frame::block_taps`]): frame i of tap k is `taps[TAP_WIDTH * i + k]`, `taps`
    /// at least `TAP_WIDTH * n` long. The
    /// int16 output is bit-identical to [`Engine::render`]'s. A faulting call leaves `taps` as
    /// the caller had it (or partly written), as it leaves `buf`. The leftover frames of a
    /// partial block have taps only when the call that rendered it was a `render_taps` too.
    pub fn render_taps(&mut self, buf: &mut [i16], n: usize, taps: &mut [f32]) {
        self.render_with(buf, n, Some(taps));
    }

    fn render_with(&mut self, buf: &mut [i16], n: usize, mut taps: Option<&mut [f32]>) {
        let n = n.min(MAX_FRAMES);
        // 0x10013A5E: the song's try-lock, before the leftover and the first block
        self.frame.stack_word = Some(LOCK_WORD);
        let [ol, or] = &mut self.out;
        let [tb, tlo] = &mut *self.taps;
        let lp = self.output.leftover_pos;
        let mut pos = 0usize;
        let mut rem = n as i32;
        if lp > 0 {
            // 0x10013AE6: samples L..63 of the leftover block first, refilled with the guard
            let lp = lp as usize;
            for (o, lo) in [&mut **ol, &mut **or]
                .into_iter()
                .zip(self.output.leftover.iter_mut())
            {
                o[..BLOCK - lp].copy_from_slice(&lo[lp..]);
                lo[lp..].fill(GUARD);
            }
            if let Some(t) = taps.as_deref_mut() {
                put_taps(tlo, lp..BLOCK, t, 0);
            }
            pos = BLOCK - lp;
            rem -= pos as i32;
        }
        while rem > 0 {
            let whole = rem > 63;
            let done = if whole {
                self.frame.out_end = Some(OUT_RIGHT + 4 * (pos + BLOCK - 1) as i32);
                let (l, r) = (block_mut(&mut ol[..], pos), block_mut(&mut or[..], pos));
                match taps.as_deref_mut() {
                    None => self.frame.block(l, r),
                    Some(t) => self.frame.block_taps(l, r, Some(tb)).map(|()| {
                        put_taps(tb, 0..BLOCK, t, pos);
                    }),
                }
            } else {
                // 0x10013BAA: the partial block is rendered whole into the leftover block
                self.frame.out_end = None;
                let [ll, lr] = &mut self.output.leftover;
                let t = taps.is_some().then_some(&mut *tlo);
                self.frame.block_taps(ll, lr, t)
            };
            if let Err(f) = done {
                // a fault ([`Fault`]): the call ends here, before the leftover position is
                // stored (0x10013BBA) and before the int16 conversion, so `buf` keeps what the
                // caller had in it
                let block = self.frame.blocks - 1;
                let r = self.fault.get_or_insert(FaultRecord {
                    first: f,
                    block,
                    calls: 0,
                });
                r.calls += 1;
                return;
            }
            if !whole {
                break;
            }
            pos += BLOCK;
            rem -= BLOCK as i32;
        }
        self.output.leftover_pos = rem;
        if rem > 0 {
            let k = rem as usize;
            for (o, lo) in [&mut **ol, &mut **or]
                .into_iter()
                .zip(self.output.leftover.iter_mut())
            {
                o[pos..pos + k].copy_from_slice(&lo[..k]);
                lo[..k].fill(GUARD);
            }
            if let Some(t) = taps {
                put_taps(tlo, 0..k, t, pos);
            }
        }
        for i in 0..n {
            buf[2 * i] = to_i16(ol[i]);
            buf[2 * i + 1] = to_i16(or[i]);
        }
    }

    /// Song msg 35 `{1,0}` (`sub_1001E100`).
    pub fn stop(&mut self) {
        let f = &mut self.frame;
        f.seq.stop(&mut f.devices);
    }

    /// Song msg 35 `{8,tick}` (`sub_1001BF70`; the u32 is used as a signed tick).
    pub fn locate(&mut self, tick: u32) {
        let f = &mut self.frame;
        f.seq.locate(tick as i32, &mut f.devices);
    }

    /// The position alone (`sub_1001F8B0`; [`crate::seq::Sequencer::set_pos`]).
    pub fn set_position(&mut self, pos: f64) {
        self.frame.seq.set_pos(pos);
    }

    /// Not in the original (task-242): the note-mode clock ([`Frame::note_clock`]), which the
    /// plugin's note mode runs so that the PCF steps through its wave while the song is
    /// stopped: at the host's position while the host plays ([`NoteClock::At`], set before
    /// each block as [`Engine::set_position`] in pattern mode), free-running at the tempo
    /// otherwise ([`NoteClock::Run`]).
    pub fn set_note_clock(&mut self, c: NoteClock) {
        let f = &mut self.frame;
        f.note_clock = match c {
            NoteClock::Off => None,
            NoteClock::Run => Some(f.note_clock.unwrap_or(f.seq.pos)),
            NoteClock::At(t) => Some(t),
        };
    }

    /// Slot 2 on one device at the current tick ([`crate::seq::Sequencer::relocate_device`]).
    pub fn relocate_device(&mut self, d: crate::song::Device) {
        let f = &mut self.frame;
        f.seq.relocate_device(d, &mut f.devices);
    }

    /// Not in the original (task-200): a MIDI note for channel device `d` (a 303, the 808 or
    /// the 909; nothing for the others), `velocity` 0 a note-off
    /// ([`ChannelDevice::live_note_on`]). Ignored while the song plays: note mode is the
    /// stopped song's, and the step machinery owns the devices while it plays.
    pub fn live_note(&mut self, d: song::Device, note: u8, velocity: u8) {
        use song::Device as D;
        if self.playing() {
            return;
        }
        let c = match d {
            D::Tb303_1 => 0,
            D::Tb303_2 => 1,
            D::Tr808 => 2,
            D::Tr909 => 3,
            _ => return,
        };
        let dev = &mut self.frame.devices.channels[c];
        if velocity == 0 {
            dev.live_note_off(note);
        } else {
            dev.live_note_on(note, velocity);
        }
    }

    /// Not in the original (task-258): every live note channel device `d` holds is let go
    /// ([`ChannelDevice::live_notes_off`]; a 303's gate closes as at its last note-off).
    /// Ignored while the song plays, as [`Engine::live_note`].
    pub fn live_notes_off(&mut self, d: song::Device) {
        use song::Device as D;
        if self.playing() {
            return;
        }
        let c = match d {
            D::Tb303_1 => 0,
            D::Tb303_2 => 1,
            D::Tr808 => 2,
            D::Tr909 => 3,
            _ => return,
        };
        self.frame.devices.channels[c].live_notes_off();
    }

    /// Not in the original (task-218): the gate of channel device `d` (a 303, the 808 or the
    /// 909; nothing for the others) becomes `g` at the song's position
    /// ([`ChannelDevice::set_gate`]). An opening or a switch plays the step at the position at
    /// once (the device runs slot 1 with the current tick, as the step loop calls it, so it
    /// sounds from the next block rather than from the next tick change: a tick is 1.8 blocks
    /// at 120 BPM), unless the next step boundary is within [`GATE_SNAP_MS`] (at most
    /// [`GATE_SNAP_MAX_TICKS`]) of the position. A close starts the one-block fade-out
    /// ([`Frame::gate_fade`]); anything else cancels a fade that has not run.
    pub fn set_gate(&mut self, d: song::Device, g: Gate) {
        use song::Device as D;
        let c = match d {
            D::Tb303_1 => 0,
            D::Tb303_2 => 1,
            D::Tr808 => 2,
            D::Tr909 => 3,
            _ => return,
        };
        let seq = &self.frame.seq;
        let now = seq.tick_pos();
        let tempo = seq.globals.tempo;
        // ticks per frame: the clock's advance of a 64-frame block over 64
        let per_frame = tempo as f64 * crate::seq::TEMPO_STEP / BLOCK as f64;
        let frames = GATE_SNAP_MS / 1000.0 * crate::compare::RATE as f64;
        let window = (frames * per_frame).min(GATE_SNAP_MAX_TICKS);
        let clock = GateClock {
            now,
            shuffled: crate::seq::shuffled(now, seq.globals.shuffle),
            tempo: tempo as i32,
            playing: seq.globals.play != 0,
            lead: (seq.pos - now as f64) + window,
        };
        let dev = &mut self.frame.devices.channels[c];
        self.frame.gate_fade[c] = g.stops(&dev.gate());
        dev.set_gate(g, &clock);
    }

    /// Song msg 35 `{1,1}` (`sub_1001BF50`).
    pub fn play(&mut self) {
        let f = &mut self.frame;
        f.seq.play(&mut f.devices);
    }

    /// The song's play flag (`song+0x159`, globals byte 1): what msg 53 and `sub_1001BE74` test
    /// on the current song.
    pub fn playing(&self) -> bool {
        self.frame.seq.globals.play != 0
    }

    /// `sub_100218A0`: the stop of `sub_1001BE74`'s song switch, without the bar locate of msg
    /// 35 `{1,0}`: when playing, clear the play flag and run slot 4; prune every track; in song
    /// mode chase every track to the current tick.
    pub fn halt(&mut self) {
        let f = &mut self.frame;
        f.seq.halt(&mut f.devices);
    }

    /// Song msg 19 `{u16 mod}`, the mod change of the Mods menu (`docs/rbm.md` section 14):
    /// the DLL defers it to its idle loop (top-level msg 78, 0x10011F67 → 0x1001D7B9 →
    /// `sub_10012940`), finds the loaded mod by id (`sub_1001A860`) and runs `sub_10011D84`:
    /// the song's mod pointer (`+0x174`), then the TR-808 (slot 6 and its table) and the
    /// TR-909 (the same), in that order. Nothing else changes: no new song, the transport,
    /// position and play state, the 303s, the effects, the mixer and the shared delay line
    /// stay as they are. What the drum machines let go of goes into `retired`.
    pub fn set_samples(&mut self, samples: &Arc<SampleSet>, retired: &mut Retired) {
        let d = &mut self.frame.devices;
        d.channels[2].set_samples(samples, retired);
        d.channels[3].set_samples(samples, retired);
    }

    /// Song msg 35 `{0,m}` (`sub_1001FBE0`): song mode (1) or pattern mode (0).
    pub fn set_song_mode(&mut self, mode: u8) {
        let f = &mut self.frame;
        f.seq.set_song_mode(mode, &mut f.devices);
    }

    /// Song msg 35 `{2,v}` (`sub_10021194`): record on (non-zero) or off. Off while on merges
    /// every track's recording and, in song mode, chases ([`crate::seq::Sequencer::set_record`]).
    pub fn set_record(&mut self, v: u8) {
        let f = &mut self.frame;
        f.seq.set_record(v, &mut f.devices);
    }

    /// Song msg 28 (0x100123C7), the Edit menu's "Initialize Song from Pattern Mode" (command
    /// 307, `docs/ui_spec.md` section 12): every track loses every event but those at tick 0
    /// ([`crate::seq::Sequencer::clear_tracks`]), every device inserts its pattern-mode copy at
    /// tick 0 (slot 8, 0x10012405, [`SongDevice::insert_pattern`]), which replaces the tick-0
    /// values of its controllers, then in song mode every track is chased to the current tick
    /// ([`crate::seq::Sequencer::refresh`]).
    pub fn init_song(&mut self) {
        let f = &mut self.frame;
        f.seq.clear_tracks();
        for d in song::Device::ALL {
            f.devices
                .device_mut(d)
                .insert_pattern(&mut f.seq.track_mut(d.id() as usize), 0);
        }
        f.seq.refresh(&mut f.devices);
    }

    /// Song msg 29 (0x1001243A), the Edit menu's "Initialize Loop from Pattern Mode" (command
    /// 306): every track's state at the loop end is inserted there and the events of `loop
    /// start <= tick < loop end` but those at tick 0 are removed
    /// ([`crate::seq::Sequencer::clear_range`]), every device inserts its pattern-mode copy at
    /// the loop start (slot 8 with `sub_1001F8C0`, the globals' loop start, 0x100124B5), then
    /// in song mode every track is chased to the current tick. The loop switch is not read.
    pub fn init_loop(&mut self) {
        let f = &mut self.frame;
        // sub_1001F8E0 / sub_1001F8C0: the global struct's dwords +4 and +3 as int
        let start = f.seq.globals.loop_start as i32;
        let end = f.seq.globals.loop_end as i32;
        f.seq.clear_range(start, end);
        for d in song::Device::ALL {
            f.devices
                .device_mut(d)
                .insert_pattern(&mut f.seq.track_mut(d.id() as usize), start);
        }
        f.seq.refresh(&mut f.devices);
    }

    /// Not in the original (task-306): before an Initialize command, the track lists as they
    /// are (every list, the recordings too) are copied into `snapshot`, a pool the caller made
    /// off the audio thread ([`crate::seq::Pool::new`] reserves its whole capacity, so the copy
    /// allocates nothing), and kept for [`Engine::undo_init`]. Returns the snapshot it
    /// replaces, for the caller to drop off the audio thread.
    pub fn keep_undo(
        &mut self,
        mut snapshot: Box<crate::seq::Pool>,
    ) -> Option<Box<crate::seq::Pool>> {
        snapshot.copy_from(&self.frame.seq.pool);
        self.undo.replace(snapshot)
    }

    /// Not in the original (task-306): orb's Undo of the last Initialize command. The kept
    /// lists come back in one swap ([`crate::seq::Sequencer::swap_pool`]), and in song mode the
    /// tracks are applied at the current tick, as the command's last step does. Returns the
    /// lists the swap let go of (the song as it was before the Undo), for the caller to drop
    /// off the audio thread; `None` when nothing was kept.
    pub fn undo_init(&mut self) -> Option<Box<crate::seq::Pool>> {
        let mut pool = self.undo.take()?;
        let f = &mut self.frame;
        f.seq.swap_pool(&mut pool, &mut f.devices);
        Some(pool)
    }

    /// Globals byte 2: record is on.
    pub fn recording(&self) -> bool {
        self.frame.seq.globals.byte2 != 0
    }

    /// Song msg 35 `{3,v}`: the loop switch.
    pub fn set_loop_on(&mut self, v: u8) {
        self.frame.seq.set_loop_on(v);
    }

    /// Song msg 35 `{4,v}`: the tempo, BPM*1000.
    pub fn set_tempo(&mut self, v: u32) {
        self.frame.seq.set_tempo(v);
    }

    /// Not in the original (task-347): the song stops at the loop end instead of wrapping
    /// ([`crate::seq::Sequencer::stop_at_loop_end`]).
    pub fn set_stop_at_loop_end(&mut self, on: bool) {
        self.frame.seq.stop_at_loop_end = on;
    }

    /// Song msg 35 `{12,v}`: the loop start in ticks.
    pub fn set_loop_start(&mut self, v: u32) {
        self.frame.seq.set_loop_start(v);
    }

    /// Song msg 35 `{16,v}`: the loop end in ticks.
    pub fn set_loop_end(&mut self, v: u32) {
        self.frame.seq.set_loop_end(v);
    }

    /// Song msg 35 `{20,v}`: the shuffle amount.
    pub fn set_shuffle(&mut self, v: u8) {
        self.frame.seq.set_shuffle(v);
    }

    /// Song msg 35 `{21,v}`: the sound-model byte (`song+0x16D`; the menu's "Vintage ReBirth
    /// Synth Sound", `docs/song_load.md` section 3), stored as msg 36 stores it; the 303s read
    /// it at note-on, note-off and in their audio, the mixer update in its send.
    pub fn set_vintage(&mut self, v: u8) {
        let f = &mut self.frame;
        f.seq.globals.vintage = v;
        f.vintage = v != 0;
        let on = f.vintage;
        f.devices.for_each(|d| d.set_sound_model(on));
    }

    /// Slot 11 of device `d` with controller `ctrl` (`sub_10012B40`): what a track event does.
    /// The panel's knob and switch messages store as slot 11 does and then call the record hook
    /// (`Engine::device_param` and its siblings in [`edit`]); this does not.
    pub fn set_param(&mut self, d: song::Device, ctrl: u8, value: u8) {
        self.frame.devices.device_mut(d).set_param(ctrl, value);
    }

    /// Song msg 33, `sub_10014140`: the master's current gain and peaks to 0, the send buses to
    /// the guard, the leftover blocks to 0 (not its position), then slot 5 on every device.
    /// The three send buses are `song+0x160C + 0x100k`, one per send-effect slot registered by
    /// `sub_100140B4` (bus pointers `song+0x1FC + 4k`, count `song+0x1E8`); the ctor registers
    /// only the delay, so buses 1 and 2 (`+0x170C`, `+0x180C`) are never read and are not
    /// modelled.
    pub fn reset(&mut self) {
        let s = &mut self.frame.state;
        s.master = 0.0;
        s.master_peak = [0.0; 2];
        s.send = [GUARD; BLOCK];
        self.output.leftover = [[0.0; BLOCK]; 2];
        self.frame.devices.reset_all();
    }
}
