//! ReBirth's effects as plugins of their own (task-351, `docs/plugin.md` section 14): OpenRB-338
//! PCF, Distortion, Delay and Compressor, in the instrument's bundle.
//!
//! The DSP is the engine's own: each plugin runs the engine's effect object
//! (`orb_engine::pcf::Pcf`, `dist::Distortion`, `comp::Compressor`, `delay::Delay`) in 64-frame
//! blocks at 44.1 kHz with a [`BlockContext`] per block, as the mixer block does
//! (`Frame::block_taps`).
//!
//! - **Stereo.** The PCF, the distortion and the compressor run two objects, one per side: on a
//!   mono input (L = R) each side is ReBirth's mono insert (slot 15).
//! - **The delay is a send effect** (the user's decision of 2026-12-02), as ReBirth's one delay on
//!   its send bus: it mixes its input to mono, `(L + R) / 2` (L = R = x gives x), and its send bus
//!   is ReBirth's, `f32(mono * g + 1e-6)` on the 1e-6 the delay leaves there, with the reference
//!   gain `g` ([`SEND_GAIN`]) of a channel at level 127 whose DELAY knob is at 127 (the mixer
//!   update's `T[level] * T[send] + 1e-6`, 0x10012CCD: `f32(1 * 1 + 1e-6)`); the engine's delay
//!   block (slot 14, 0x1000F940) adds the echoes, panned by the delay's pan, into silence: the
//!   plugin's output is the echoes only, no dry signal. A host's send level (a send to the plugin's
//!   bus) is the channel's DELAY level, `T[send]`.
//! - **Timing.** Host frame `j` (from the activation) plays the input frame `j - 64`: a block is
//!   processed when its last input frame has come, and the plugin reports 64 frames of latency. The
//!   parameters a block uses are those of its first frame (an automation point reaches the first
//!   block that starts at or after it, as the instrument's events, `crate::core`). At another host
//!   rate the input goes to 44.1 kHz and the output back through [`Converter`]s (the instrument's
//!   windowed sinc), and the latency is the sum of the delays, rounded up.
//! - **Host sync.** The PCF's step follows the song position's tick (0x10016756) and the delay's
//!   length the tempo (0x1000F7E2). Block `m`'s tick is the instrument's: the host's tick (192 a
//!   quarter note) at the block's first frame plus the clock's advance `tempo * TEMPO_STEP`,
//!   truncated, while the host plays and reports its position (extrapolated from the first call of
//!   the host's run, `crate::core::HostClock`, task-263); otherwise the clock runs free at the
//!   tempo from where it was. The tempo is the host's (BPM * 1000, rounded), 120 BPM when the host
//!   reports none.
//! - **Settle.** At the activation [`SETTLE`] silent blocks run at tick 0 with the parameters (and
//!   are not heard), as `orb render`'s idle blocks before an export: the gains' smoothing (the
//!   distortion's, the delay's pan, the compressor's fade-in from 0), the PCF's cutoff smoother and
//!   the envelope of its first step have reached their fixed points when the host's audio comes, as
//!   an effect in ReBirth has by the time a song plays.
//!
//! Nothing in `process` allocates or locks.

use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use nice_plug::prelude::*;
use orb_engine::comp::Compressor;
use orb_engine::delay::Delay;
use orb_engine::dist::Distortion;
use orb_engine::frame::{Block, BlockContext, GUARD, InsertEffect, SendEffect, SongDevice};
use orb_engine::pcf::Pcf;
use orb_engine::process::ProcessState;
use orb_engine::seq::{TEMPO_STEP, trunc};
use orb_engine::song::Device;
use orb_engine::tables::Tables;

use crate::core::{HostClock, HostTransport};
use crate::instance::{self, HostParam};
use crate::params::{self, Kind as ParamKind, Spec, Target};
use crate::resample::{Converter, ENGINE_RATE};

/// The frames of an engine block, and the latency at 44.1 kHz.
pub const BLOCK: usize = 64;
/// The silent blocks run at the activation ([`FxCore::new`]): `orb render`'s default idle
/// blocks before an export (`--idle-blocks`), a multiple of the effects' 16-block update period.
/// The instrument's 256 (`core::settle`) are too few for the PCF: its cutoff smoother and the
/// envelope of the step it starts on take about 1.7 s at decay 64 to reach their fixed points
/// (task-351's notes); with 9088 an instance's PCF has the state of an export's.
pub const SETTLE: usize = 9088;
/// The tempo when the host reports none, BPM * 1000 (a new song's).
pub const DEFAULT_TEMPO: u32 = 120_000;
/// The engine's ticks per quarter note.
const TICKS_PER_BEAT: f64 = 192.0;
/// The largest tick the clock reaches.
const MAX_TICK: f64 = 1.0e9;
/// The meter index's step per block (the mixer block's `add eax, 17h`, 0x10013481).
const METER_STEP: usize = 23;
/// The delay's send gain: a channel's at level 127 with its DELAY knob at 127, `f32(T[127] *
/// T[127] + 1e-6)` (0x10012CCD, `T[127]` = 1), the reference a host's send level is relative to.
pub fn send_gain(t: &Tables) -> f32 {
    let top = t.level[127] as f64;
    (top * top + GUARD as f64) as f32
}
/// [`send_gain`]'s value.
pub const SEND_GAIN: f32 = 1.000_001;
/// The controller number of the compressor's stereo link, a parameter of the plugin only
/// (task-356).
pub const LINK: u8 = 0x81;
/// The parameters of a plugin at most.
pub const MAX_PARAMS: usize = 7;

/// The four effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Pcf,
    Distortion,
    Delay,
    Compressor,
}

/// A parameter of an effect plugin.
#[derive(Clone, Copy, Debug)]
pub struct FxParam {
    /// The parameter's id (the host's automation and state key; never changes once released).
    pub id: &'static str,
    /// The engine controller it sets ([`LINK`]: the compressor's stereo link).
    pub ctrl: u8,
    /// The section control it is on the panel (a layout id), `""` for none.
    pub ui: &'static str,
    /// Its range, default and kind: the instrument's parameter of the same controller.
    pub spec: Spec,
}

const fn p(id: &'static str, d: Device, ctrl: u8, ui: &'static str) -> FxParam {
    FxParam {
        id,
        ctrl,
        ui,
        spec: params::effect(d, ctrl),
    }
}

/// The PCF's parameters: the controllers 0..6 (`orb_engine::pcf`).
pub const PCF_PARAMS: [FxParam; 7] = [
    p("pcf.on", Device::Pcf, 0, "pcf.on"),
    p("pcf.frequency", Device::Pcf, 1, "pcf.freq"),
    p("pcf.resonance", Device::Pcf, 2, "pcf.q"),
    p("pcf.amount", Device::Pcf, 3, "pcf.amt"),
    p("pcf.wave", Device::Pcf, 4, "pcf.pattern"),
    p("pcf.decay", Device::Pcf, 5, "pcf.dec"),
    p("pcf.lowpass", Device::Pcf, 6, "pcf.mode"),
];
/// The distortion's: the controllers 0..2.
pub const DIST_PARAMS: [FxParam; 3] = [
    p("dist.on", Device::Distortion, 0, "dist.on"),
    p("dist.amount", Device::Distortion, 1, "dist.amount"),
    p("dist.shape", Device::Distortion, 2, "dist.shape"),
];
/// The delay's: the controllers 0..4 (its input's level is the host's send, [`SEND_GAIN`]).
pub const DELAY_PARAMS: [FxParam; 5] = [
    p("delay.on", Device::Delay, 0, "delay.on"),
    p("delay.steps", Device::Delay, 1, "delay.steps"),
    p("delay.sixteenths", Device::Delay, 2, "delay.triplet"),
    p("delay.feedback", Device::Delay, 3, "delay.feedback"),
    p("delay.pan", Device::Delay, 4, "delay.pan"),
];
/// The compressor's: the controllers 0..2 and the stereo link (task-356, the user's decision
/// of 2026-12-02: off, each side on its own as a channel insert; on, one detector over both
/// sides and one gain for both, as ReBirth's master compressor, `Compressor::process_stereo`
/// at 0x10013883). Set by the editor's Options > Stereo Link; off by default.
pub const COMP_PARAMS: [FxParam; 4] = [
    p("comp.on", Device::Compressor, 0, "comp.on"),
    p("comp.ratio", Device::Compressor, 1, "comp.ratio"),
    p("comp.threshold", Device::Compressor, 2, "comp.threshold"),
    FxParam {
        id: "comp.link",
        ctrl: LINK,
        ui: "",
        spec: Spec {
            target: Target::Ctrl(Device::Compressor, LINK),
            kind: ParamKind::Switch,
            min: 0,
            max: 1,
            default: 0,
        },
    },
];

impl Effect {
    /// The plugin's name.
    pub const fn name(self) -> &'static str {
        match self {
            Effect::Pcf => "OpenRB-338 PCF",
            Effect::Distortion => "OpenRB-338 Distortion",
            Effect::Delay => "OpenRB-338 Delay",
            Effect::Compressor => "OpenRB-338 Compressor",
        }
    }

    /// The panel's section ([`orb_ui::fx_view::SECTIONS`]).
    pub const fn section(self) -> &'static str {
        match self {
            Effect::Pcf => "pcf",
            Effect::Distortion => "dist",
            Effect::Delay => "delay",
            Effect::Compressor => "comp",
        }
    }

    pub const fn params(self) -> &'static [FxParam] {
        match self {
            Effect::Pcf => &PCF_PARAMS,
            Effect::Distortion => &DIST_PARAMS,
            Effect::Delay => &DELAY_PARAMS,
            Effect::Compressor => &COMP_PARAMS,
        }
    }

    /// The parameter's name for the host: the instrument's ("PCF Frequency"), "Compressor
    /// Stereo Link" for the link.
    pub fn param_name(self, f: &FxParam) -> String {
        match f.ctrl {
            LINK => "Compressor Stereo Link".into(),
            _ => params::name(f.spec.target),
        }
    }

    /// The byte of the meter the panel's header shows: the input's peak (the delay: the send
    /// bus's), each object's live meter byte.
    fn meter_byte(self) -> usize {
        match self {
            Effect::Pcf => orb_engine::pcf::METER,
            Effect::Distortion => orb_engine::dist::METER,
            Effect::Delay => orb_engine::delay::METER,
            Effect::Compressor => orb_engine::comp::PEAK_METER,
        }
    }
}

/// What the process side tells the editor: the left side's meter bytes.
#[derive(Debug, Default)]
pub struct FxShared {
    /// The header meter's byte.
    pub meter: AtomicU8,
    /// The compressor's gain byte (its live byte 3), which the gain-reduction LEDs show.
    pub gr: AtomicU8,
}

/// The state's key of the editor's size (logical points, `[w, h]`), as the instrument keeps
/// its editor's size in its state.
pub const EDITOR_SIZE_KEY: &str = "editor_size";

/// An effect plugin's parameters.
pub struct FxParams {
    pub effect: Effect,
    params: Vec<HostParam>,
    pub shared: Arc<FxShared>,
    /// The editor's size the user or the host last gave it, saved in the state: `w << 32 | h`,
    /// 0 for none (an atomic, so that this file holds no lock; the process side never reads it).
    editor_size: AtomicU64,
}

impl FxParams {
    pub fn new(effect: Effect) -> Self {
        let params = effect
            .params()
            .iter()
            .map(|f| HostParam::named(&f.spec, effect.param_name(f)))
            .collect();
        FxParams {
            effect,
            params,
            shared: Arc::default(),
            editor_size: AtomicU64::new(0),
        }
    }

    /// The editor's saved size, if any.
    pub fn editor_size(&self) -> Option<(u32, u32)> {
        let v = self.editor_size.load(Ordering::Relaxed);
        (v != 0).then_some(((v >> 32) as u32, v as u32))
    }

    /// Keeps the editor's size for the state.
    pub fn set_editor_size(&self, size: (u32, u32)) {
        let v = (size.0 as u64) << 32 | size.1 as u64;
        self.editor_size.store(v, Ordering::Relaxed);
    }

    /// The parameters, in [`Effect::params`]' order.
    pub fn params(&self) -> &[HostParam] {
        &self.params
    }

    /// The parameter `id`.
    pub fn param(&self, id: &str) -> Option<&HostParam> {
        let i = self.effect.params().iter().position(|f| f.id == id)?;
        Some(&self.params[i])
    }

    /// The parameters' integer values (atomics only).
    pub fn values(&self) -> [i32; MAX_PARAMS] {
        let mut v = [0; MAX_PARAMS];
        for (x, p) in v.iter_mut().zip(&self.params) {
            *x = p.value();
        }
        v
    }
}

unsafe impl Params for FxParams {
    fn param_map(&self) -> Vec<(String, ParamPtr, String)> {
        self.effect
            .params()
            .iter()
            .zip(&self.params)
            .map(|(f, p)| (f.id.to_string(), p.as_ptr(), String::new()))
            .collect()
    }

    fn serialize_fields(&self) -> std::collections::BTreeMap<String, String> {
        let mut m = std::collections::BTreeMap::new();
        if let Some((w, h)) = self.editor_size() {
            m.insert(EDITOR_SIZE_KEY.to_string(), format!("[{w},{h}]"));
        }
        m
    }

    /// A state's editor size; a state without one (or one that does not parse) keeps none.
    fn deserialize_fields(&self, serialized: &std::collections::BTreeMap<String, String>) {
        let size = serialized
            .get(EDITOR_SIZE_KEY)
            .and_then(|j| serde_json::from_str::<(u32, u32)>(j).ok());
        let v = size.map_or(0, |(w, h)| (w as u64) << 32 | h as u64);
        self.editor_size.store(v, Ordering::Relaxed);
    }
}

/// The engine objects of one plugin instance.
enum Units {
    /// The PCF, the distortion or the compressor: the left side's object and the right's.
    Insert([Box<dyn InsertEffect>; 2]),
    /// The delay and its send bus.
    Delay(Box<Delay>, Box<Block>),
}

impl Units {
    fn new(effect: Effect) -> Units {
        fn two<T: InsertEffect + 'static>(f: fn() -> T) -> [Box<dyn InsertEffect>; 2] {
            [Box::new(f()), Box::new(f())]
        }
        match effect {
            Effect::Pcf => Units::Insert(two(Pcf::new)),
            Effect::Distortion => Units::Insert(two(Distortion::new)),
            Effect::Compressor => Units::Insert(two(Compressor::new)),
            Effect::Delay => {
                // a line of its own, refilled with 1e-6 as a song's load does (slot 5)
                let mut d = Delay::new(ProcessState::new());
                d.reset();
                Units::Delay(Box::new(d), Box::new([GUARD; BLOCK]))
            }
        }
    }

    /// Controller `ctrl` at `value` (the delay's send is the plugin's own).
    fn set(&mut self, ctrl: u8, value: u8) {
        match self {
            Units::Insert(u) => {
                for x in u.iter_mut() {
                    x.set_param(ctrl, value);
                }
            }
            Units::Delay(d, _) => d.set_param(ctrl, value),
        }
    }

    /// The left side's live parameter block.
    fn live(&self) -> &[u8] {
        match self {
            Units::Insert(u) => u[0].live(),
            Units::Delay(d, _) => d.live(),
        }
    }
}

/// The host transport of the current call and the frame it starts at.
#[derive(Clone, Copy, Debug, Default)]
struct Call {
    start: u64,
    t: HostTransport,
}

/// The process side of an effect plugin: the engine object(s) in 64-frame blocks.
pub struct FxCore {
    effect: Effect,
    tables: Arc<Tables>,
    units: Units,
    shared: Arc<FxShared>,
    rate: u32,
    /// The converters at another host rate: the input to 44.1 kHz, the output back.
    conv: Option<Box<(Converter, Converter)>>,
    /// At another host rate, the input converter's delay in host frames ([`Converter::half`]):
    /// kept apart from `conv`, which [`FxCore::process`] takes out while it runs the blocks
    /// (task-351: [`FxCore::host_frame`] read `conv` and found it taken, so at 48 kHz a block's
    /// host frame was its engine frame and the PCF's clock ran at 44100/48000 of the host's).
    in_half: Option<usize>,
    /// The block being filled, and the frames in it.
    input: Box<[Block; 2]>,
    fill: usize,
    /// At 44.1 kHz: the last block processed, the output of the next 64 host frames.
    output: Box<[Block; 2]>,
    /// The values the engine holds, and the values of the block being filled (taken at its
    /// first frame).
    applied: [i32; MAX_PARAMS],
    block_values: [i32; MAX_PARAMS],
    /// The delay's send gain ([`send_gain`]).
    send_gain: f32,
    /// The compressor's stereo link: the left side's object compresses both sides.
    link: bool,
    /// The clock's position (ticks) and the block's tick and tempo, taken at its first frame.
    pos: f64,
    block_tick: i32,
    block_tempo: u32,
    /// The blocks processed (the settle's included).
    blocks: u64,
    meter_index: usize,
    /// The host frames processed since the activation.
    frame: u64,
    call: Call,
    /// The host's position from the calls, as the instrument's (task-263).
    clock: HostClock,
}

impl FxCore {
    /// A fresh process side at the host rate `rate` with the parameter values `values`, after
    /// the settle ([`SETTLE`]). Allocates: the main thread's (the activation).
    pub fn new(
        effect: Effect,
        rate: u32,
        values: &[i32; MAX_PARAMS],
        shared: Arc<FxShared>,
    ) -> Self {
        let conv = (rate != ENGINE_RATE).then(|| {
            let mut out = Converter::new(ENGINE_RATE, rate);
            // the block the output is behind its input (the frames before the first block)
            for _ in 0..BLOCK {
                out.push([0.0; 2]);
            }
            Box::new((Converter::new(rate, ENGINE_RATE), out))
        });
        let in_half = conv.as_ref().map(|c| c.0.half());
        let mut c = FxCore {
            effect,
            tables: instance::tables(),
            units: Units::new(effect),
            shared,
            rate,
            conv,
            in_half,
            input: Box::new([[0.0; BLOCK]; 2]),
            fill: 0,
            output: Box::new([[0.0; BLOCK]; 2]),
            applied: [i32::MIN; MAX_PARAMS],
            block_values: *values,
            send_gain: send_gain(&instance::tables()),
            link: false,
            pos: 0.0,
            block_tick: 0,
            block_tempo: DEFAULT_TEMPO,
            blocks: 0,
            meter_index: 0,
            frame: 0,
            call: Call::default(),
            clock: HostClock::default(),
        };
        // the settle: silent blocks at tick 0, not heard
        for _ in 0..SETTLE {
            c.block_values = *values;
            *c.input = [[0.0; BLOCK]; 2];
            c.run_block();
        }
        *c.input = [[0.0; BLOCK]; 2];
        c
    }

    /// The effect.
    pub fn effect(&self) -> Effect {
        self.effect
    }

    /// The latency in host frames: 64 at 44.1 kHz; else the input converter's delay, the block
    /// and the output converter's delay, rounded up.
    pub fn latency(&self) -> u32 {
        match &self.conv {
            None => BLOCK as u32,
            Some(c) => {
                let (i, o) = (&c.0, &c.1);
                let r = self.rate as u64;
                let e = ENGINE_RATE as u64;
                ((i.half() as u64 * e + (BLOCK + o.half()) as u64 * r).div_ceil(e)) as u32
            }
        }
    }

    /// The engine frame `e`'s host frame (the input's).
    fn host_frame(&self, e: u64) -> f64 {
        match self.in_half {
            None => e as f64,
            Some(w) => e as f64 * self.rate as f64 / ENGINE_RATE as f64 - w as f64,
        }
    }

    /// At a block's first frame: the parameters, the tempo and the tick it uses (the host's at
    /// host frame `h`, or the free-running clock's).
    fn begin_block(&mut self, values: &[i32; MAX_PARAMS], h: f64) {
        self.block_values = *values;
        let t = self.call.t;
        let host_tempo = t.tempo.filter(|x| x.is_finite() && *x > 0.0);
        let tempo = match host_tempo {
            Some(x) => (x * 1000.0).round().clamp(1.0, u32::MAX as f64) as u32,
            None => DEFAULT_TEMPO,
        };
        self.block_tempo = tempo;
        if let Some(p) = t.pos_beats.filter(|p| t.playing && p.is_finite()) {
            let bpm = tempo as f64 / 1000.0;
            let beats = self.clock.beats(self.call.start, p, bpm, self.rate, h);
            self.pos = (beats * TICKS_PER_BEAT).clamp(0.0, MAX_TICK);
        } else {
            self.clock.reset();
        }
        // the clock's advance (`sub_1001EF20`: pos + tempo * TEMPO_STEP)
        self.pos = (self.pos + tempo as i32 as f64 * TEMPO_STEP).min(MAX_TICK);
        self.block_tick = trunc(self.pos);
    }

    /// Processes the block in `input` (in place) with the block's values, tick and tempo.
    fn run_block(&mut self) {
        let params = self.effect.params();
        for (i, f) in params.iter().enumerate() {
            let v = self.block_values[i];
            if v == self.applied[i] {
                continue;
            }
            self.applied[i] = v;
            let byte = v.clamp(0, 255) as u8;
            if f.ctrl == LINK {
                self.link = byte != 0;
            } else {
                self.units.set(f.ctrl, byte);
            }
        }
        // the mixer block's meter index and the inserts' update (slot 16) every 16 blocks
        let update = self.blocks.is_multiple_of(16);
        self.blocks += 1;
        self.meter_index = (self.meter_index + METER_STEP) & 63;
        let ctx = BlockContext {
            tables: &self.tables,
            meter_index: self.meter_index,
            tempo: self.block_tempo,
            tick: self.block_tick,
            stack_word: None,
        };
        let [l, r] = &mut *self.input;
        match &mut self.units {
            Units::Insert(u) => {
                if update {
                    for x in u.iter_mut() {
                        x.update(&ctx);
                    }
                }
                if self.link {
                    // ReBirth's master compressor (0x10013883): one object, both sides; the
                    // right side's object waits, updated, for the link to go off
                    u[0].process_stereo(l, r, &ctx);
                } else {
                    u[0].process(l, &ctx);
                    u[1].process(r, &ctx);
                }
                // the waves 0..54 do not fault (the faulting ones are 55, 111, 113..127)
                for x in u.iter_mut() {
                    let _ = x.faulted();
                }
            }
            Units::Delay(d, send) => {
                // the send bus: `send += mono * g` on the 1e-6 the delay left there
                let g = self.send_gain as f64;
                for ((s, &a), &b) in send.iter_mut().zip(l.iter()).zip(r.iter()) {
                    let m = (a as f64 + b as f64) * 0.5;
                    *s = (m * g + *s as f64) as f32;
                }
                // a send effect: the echoes only, added into silence
                l.fill(0.0);
                r.fill(0.0);
                d.process(send, l, r, &ctx);
            }
        }
        let live = self.units.live();
        let m = live.get(self.effect.meter_byte()).copied().unwrap_or(0);
        self.shared.meter.store(m, Ordering::Relaxed);
        if self.effect == Effect::Compressor {
            let g = live[orb_engine::comp::GAIN_METER];
            self.shared.gr.store(g, Ordering::Relaxed);
        }
    }

    /// One engine frame of input: the block is begun at its first frame and processed at its
    /// last. Returns whether a block was processed.
    fn engine_frame(&mut self, x: [f32; 2], values: &[i32; MAX_PARAMS], e: u64) -> bool {
        if self.fill == 0 {
            let h = self.host_frame(e);
            self.begin_block(values, h);
        }
        self.input[0][self.fill] = x[0];
        self.input[1][self.fill] = x[1];
        self.fill += 1;
        if self.fill == BLOCK {
            self.fill = 0;
            self.run_block();
            true
        } else {
            false
        }
    }

    /// One host call, in place: `l` and `r` hold the input and get the output; `values` are
    /// the parameters' values (constant over the call: nice-plug splits a call at each
    /// automation point), `t` the host's transport at the call's first frame.
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        values: &[i32; MAX_PARAMS],
        t: &HostTransport,
    ) {
        self.call = Call {
            start: self.frame,
            t: *t,
        };
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let x = [*a, *b];
            let y = match self.conv.take() {
                None => {
                    // engine frame = host frame
                    let k = self.fill;
                    let y = [self.output[0][k], self.output[1][k]];
                    if self.engine_frame(x, values, self.frame) {
                        *self.output = *self.input;
                    }
                    y
                }
                Some(mut c) => {
                    c.0.push(x);
                    while let Some(e) = c.0.pull() {
                        let n = self.blocks - SETTLE as u64;
                        let at = n * BLOCK as u64 + self.fill as u64;
                        if self.engine_frame(e, values, at) {
                            for i in 0..BLOCK {
                                c.1.push([self.input[0][i], self.input[1][i]]);
                            }
                        }
                    }
                    let y = c.1.pull().unwrap_or([0.0; 2]);
                    self.conv = Some(c);
                    y
                }
            };
            *a = y[0];
            *b = y[1];
            self.frame += 1;
        }
    }
}

/// An effect plugin's identity: the effect and its VST3 class id.
pub trait FxKind: Send + Sync + 'static {
    const EFFECT: Effect;
    /// The VST3 class id, made once with `uuidgen` (2026-12-02, task-351); it never changes.
    const CLASS_ID: [u8; 16];
    const SUBCATEGORIES: &'static [Vst3SubCategory];
}

/// OpenRB-338 PCF: 238D10FE-0A19-4FC5-9BDE-6FECB058E8A4.
pub struct PcfKind;
/// OpenRB-338 Distortion: B74DC5A5-C4F0-4F26-8EC1-1FDB752D3AD6.
pub struct DistKind;
/// OpenRB-338 Delay: B5B482F7-A4B1-4F4E-9561-79A3C095B9BB.
pub struct DelayKind;
/// OpenRB-338 Compressor: 5FE1B047-8B78-4226-9551-C07EC4712353.
pub struct CompKind;

impl FxKind for PcfKind {
    const EFFECT: Effect = Effect::Pcf;
    const CLASS_ID: [u8; 16] = [
        0x23, 0x8D, 0x10, 0xFE, 0x0A, 0x19, 0x4F, 0xC5, 0x9B, 0xDE, 0x6F, 0xEC, 0xB0, 0x58, 0xE8,
        0xA4,
    ];
    const SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

impl FxKind for DistKind {
    const EFFECT: Effect = Effect::Distortion;
    const CLASS_ID: [u8; 16] = [
        0xB7, 0x4D, 0xC5, 0xA5, 0xC4, 0xF0, 0x4F, 0x26, 0x8E, 0xC1, 0x1F, 0xDB, 0x75, 0x2D, 0x3A,
        0xD6,
    ];
    const SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

impl FxKind for DelayKind {
    const EFFECT: Effect = Effect::Delay;
    const CLASS_ID: [u8; 16] = [
        0xB5, 0xB4, 0x82, 0xF7, 0xA4, 0xB1, 0x4F, 0x4E, 0x95, 0x61, 0x79, 0xA3, 0xC0, 0x95, 0xB9,
        0xBB,
    ];
    const SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

impl FxKind for CompKind {
    const EFFECT: Effect = Effect::Compressor;
    const CLASS_ID: [u8; 16] = [
        0x5F, 0xE1, 0xB0, 0x47, 0x8B, 0x78, 0x42, 0x26, 0x95, 0x51, 0xC0, 0x7E, 0xC4, 0x71, 0x23,
        0x53,
    ];
    const SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

/// An effect plugin: stereo in, stereo out, no MIDI.
pub struct FxPlugin<K: FxKind> {
    params: Arc<FxParams>,
    core: Option<FxCore>,
    _kind: PhantomData<K>,
}

/// The four plugins.
pub type PcfPlugin = FxPlugin<PcfKind>;
pub type DistPlugin = FxPlugin<DistKind>;
pub type DelayPlugin = FxPlugin<DelayKind>;
pub type CompPlugin = FxPlugin<CompKind>;

impl<K: FxKind> Default for FxPlugin<K> {
    fn default() -> Self {
        crate::plugin_log::created();
        FxPlugin {
            params: Arc::new(FxParams::new(K::EFFECT)),
            core: None,
            _kind: PhantomData,
        }
    }
}

impl<K: FxKind> FxPlugin<K> {
    /// The parameters (the editor's handle, the tests').
    pub fn fx_params(&self) -> &Arc<FxParams> {
        &self.params
    }
}

const STEREO: NonZeroU32 = NonZeroU32::new(2).unwrap();

impl<K: FxKind> Plugin for FxPlugin<K> {
    const NAME: &'static str = K::EFFECT.name();
    const VENDOR: &'static str = crate::VENDOR;
    const URL: &'static str = crate::URL;
    const EMAIL: &'static str = "";
    const VERSION: &'static str = orb_ui::about::VERSION;

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: Some(STEREO),
        main_output_channels: Some(STEREO),
        ..AudioIOLayout::const_default()
    }];
    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type Editor = crate::fx_editor::FxEditor;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        crate::fx_editor::editor(self.params.clone())
    }

    /// A fresh process side for the host's rate: every activation starts from the same state,
    /// so an offline bounce does not depend on what played before it.
    fn activate(
        &mut self,
        _layout: &AudioIOLayout,
        config: &BufferConfig,
        context: &mut impl ActivateContext<Self>,
    ) -> bool {
        let rate = config.sample_rate.round() as u32;
        crate::plugin_log::activated(rate);
        self.core = None;
        let core = FxCore::new(
            K::EFFECT,
            rate,
            &self.params.values(),
            self.params.shared.clone(),
        );
        context.set_latency_samples(core.latency());
        self.core = Some(core);
        true
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let t = context.transport();
        let transport = HostTransport {
            playing: t.playing,
            tempo: t.tempo,
            pos_beats: t.pos_beats(),
        };
        let values = self.params.values();
        match (&mut self.core, buffer.as_slice()) {
            (Some(core), [l, r, ..]) => core.process(l, r, &values, &transport),
            (_, out) => {
                for ch in out.iter_mut() {
                    ch.fill(0.0);
                }
            }
        }
        ProcessStatus::KeepAlive
    }
}

impl<K: FxKind> Vst3Plugin for FxPlugin<K> {
    const VST3_CLASS_ID: [u8; 16] = K::CLASS_ID;
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = K::SUBCATEGORIES;
}
