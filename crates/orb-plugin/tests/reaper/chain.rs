//! task-351: a ReBirth song as a REAPER project that rebuilds ReBirth's mixer and effects with
//! the instrument's per-device outputs and the effect plugins (`docs/plugin.md` section 14).
//! Shared by `examples/reaper_chain.rs` (the tool behind `tools/reaper_chain.py`) and the
//! opt-in REAPER test (`tests/reaper.rs`).
//!
//! The project, for REAPER 7.86 at 44.1 kHz and the song's tempo:
//! - track 1, "OpenRB-338": the instrument with the song, in Latch Pattern Mode (the host's
//!   transport plays it from bar 1), its inserts and the delay off (`d0c1`, `d0c2`, the channels'
//!   distortion switches, `d5c0`) and every channel out of the Mix (Options > Output Routing); no
//!   master send;
//! - per device (303-1, 303-2, 808, 909) a track that takes the instrument's per-device output
//!   (`AUXRECV` of its channels) through the Distortion, the PCF and the Compressor, in ReBirth's
//!   order (0x100135AF..0x100135F1), with the channel's level and pan on its fader and pan, to the
//!   master;
//! - "Delay", ReBirth's one delay on its send bus (0x10013844; the user's decision of 2026-12-02):
//!   a bus track with the Delay (a send effect: the echoes only, panned by the delay's pan), to the
//!   master, with a send from each device track after its fader and pan (REAPER's post-fader send)
//!   whose volume is the channel's DELAY level `T[send]` (the mixer's `T[level] * T[send]`,
//!   0x10012CCD, with `T[level]` on the fader and the Delay's reference gain `T[127] * T[127]` = 1,
//!   `orb_plugin::fx::send_gain`);
//! - the master: the Compressor with Stereo Link on (ReBirth's master compressor, 0x10013883, one
//!   detector over both sides; task-356) and the master level (0x100138AE) on the master fader.
//!
//! The values come from the song played as the instrument plays it in a host (the load,
//! [`IDLE_BLOCKS`] idle blocks, then the loop from its start, as `orb render --idle-blocks 256`),
//! read block by block: the effects' live parameters after each block (their track events are
//! applied in the block's clock step), the mixer's at each mixer update (every 16 blocks,
//! `sub_10012C14`), each channel's gains at the block's start and the master gain of the block.
//! An effect parameter that changes becomes automation, a square point at the block's first
//! frame; a channel's gains glide as ReBirth's do (0x100136B7, `old*0.93 + target*0.07` per
//! block, ramped across the block), as linear volume and pan points at each block's start; the
//! master gain, constant over a block, as square points; a channel's DELAY level, set at a mixer
//! update, as square points of its send's volume envelope. What does not change is the
//! plugin's state or the fader's (the send's) setting.
//!
//! REAPER's balance (measured in 7.86): `PANMODE 0` with `PANLAW 1` keeps the near side and
//! scales the far side by `1 - |pan|`, so a volume and a pan give any pair of side gains
//! ([`volume_pan`]); a volume envelope multiplies the fader, a pan envelope adds to the fader's
//! pan and holds the pan negated, so under an envelope the fader stays at 1 and the center; a
//! send's volume envelope (`AUXVOLENV`, linear amplitude) multiplies the send's volume, so
//! under it the send's volume is 1.
//!
//! What the project cannot reproduce (`docs/plugin.md` section 14.4): a panned channel feeds the
//! delay `(L + R) / 2` of its panned signal, where ReBirth feeds it the unpanned signal; the
//! effects' 16-block parameter update runs
//! at the plugins' own phase; the PCF plugin settles longer than the instrument's own PCF before
//! the start.

#![allow(dead_code)]

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use nice_plug::prelude::Params;
use orb_engine::frame::export::{ExportRange, frame_count, render_idle};
use orb_engine::frame::{Activation, Devices, Engine, MixerParams};
use orb_engine::song::Song;
use orb_plugin::fx::{Effect, FxParams};
use orb_plugin::instance::{Mode, OrbParams, set_param, tables};
use orb_plugin::routing;

/// The project's rate.
pub const RATE: u32 = 44_100;
/// The idle blocks before the loop: the instrument's settle in a host
/// ([`orb_plugin::core::SETTLE_BLOCKS`]), so that the devices play as in `orb render
/// --idle-blocks 256`, the test's reference.
pub const IDLE_BLOCKS: u32 = orb_plugin::core::SETTLE_BLOCKS as u32;
/// The frames of an engine block.
const BLOCK: usize = 64;

/// REAPER 7.86's ids of the bundle's classes (the decimal before the class id in a project's
/// `<VST` line), as its plugin cache lists them.
pub const INSTRUMENT_ID: u32 = 1_476_801_187;

pub fn reaper_id(e: Effect) -> u32 {
    match e {
        Effect::Pcf => 1_181_073_566,
        Effect::Distortion => 1_675_620_853,
        Effect::Delay => 1_515_124_828,
        Effect::Compressor => 1_564_896_438,
    }
}

fn class_id(e: Effect) -> &'static str {
    match e {
        Effect::Pcf => "238D10FE0A194FC59BDE6FECB058E8A4",
        Effect::Distortion => "B74DC5A5C4F04F268EC11FDB752D3AD6",
        Effect::Delay => "B5B482F7A4B14F4E956179A3C095B9BB",
        Effect::Compressor => "5FE1B0478B7842269551C07EC4712353",
    }
}

/// The devices' names, the output tracks', in the mixer's channel order.
pub const DEVICES: [&str; 4] = ["303-1", "303-2", "808", "909"];

/// What block `m` of the export plays with: the mixer's parameters as of the last mixer update,
/// the effects' live parameters, the channels' gains and the master gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockValues {
    pub mixer: MixerParams,
    /// Each channel's gains `[L, R]` at the block's start: the block's ramp goes from them to
    /// the next block's (0x100136B7: `n = old*0.93 + target*0.07`, stepped every two frames).
    pub gains: [[f32; 2]; 4],
    /// The master gain over the block (0x100138AE), after the master compressor.
    pub master: f32,
    pub dist: [u8; 3],
    pub pcf: [u8; 7],
    pub comp: [u8; 3],
    pub delay: [u8; 5],
}

/// The song's values block by block over `blocks` blocks of its export (`orb render`'s: the
/// load, [`IDLE_BLOCKS`] idle blocks, then stop, locate to the loop start and play).
pub fn timeline(song: &Song, blocks: usize) -> Vec<BlockValues> {
    // no drum samples: the values do not depend on the sound
    let mut e = Engine::new(tables(), Devices::implemented(None));
    e.load(song).expect("the song loads");
    e.activate(Activation::ReplacesCurrent {
        current_playing: false,
    });
    render_idle(&mut e, IDLE_BLOCKS);
    e.stop();
    e.render(&mut [], 0);
    e.locate(song.globals.loop_start);
    e.play();
    e.render(&mut [], 0);
    let mut mixer = e.frame.devices.mixer.live;
    let mut buf = [0i16; 2 * BLOCK];
    let mut out = Vec::with_capacity(blocks);
    let take = |x: &[u8], n: usize| -> Vec<u8> { x[..n].to_vec() };
    for _ in 0..blocks {
        // the mixer update runs first in a block, before the clock applies the block's events
        if e.frame.state.counter & 15 == 0 {
            mixer = e.frame.devices.mixer.live;
        }
        let gains = e.frame.state.channels.map(|ch| [ch.gain_l, ch.gain_r]);
        e.render(&mut buf, BLOCK);
        let d = &e.frame.devices;
        out.push(BlockValues {
            mixer,
            gains,
            master: e.frame.state.master,
            dist: take(d.dist.live(), 3).try_into().unwrap(),
            pcf: take(d.pcf.live(), 7).try_into().unwrap(),
            comp: take(d.comp.live(), 3).try_into().unwrap(),
            delay: take(d.delay.live(), 5).try_into().unwrap(),
        });
    }
    out
}

/// A parameter's value of block `b` for the plugin `e` on channel `c` (`None`: the master).
fn fx_values(e: Effect, b: &BlockValues, c: Option<usize>) -> Vec<i32> {
    let m = &b.mixer;
    let on = |routed: bool, enabled: u8| i32::from(routed && enabled != 0);
    match e {
        Effect::Distortion => {
            let c = c.unwrap();
            let v = b.dist;
            vec![on(m.channels[c].dist != 0, v[0]), v[1] as i32, v[2] as i32]
        }
        Effect::Pcf => {
            let c = c.unwrap();
            let v = b.pcf;
            let mut out = vec![on(m.pcf_id as usize == c + 1, v[0])];
            out.extend(v[1..6].iter().map(|&x| x as i32));
            // the parameter is low-pass at 1 only, as the engine's byte
            out.push(i32::from(v[6] == 1));
            out
        }
        Effect::Compressor => {
            let v = b.comp;
            let at = match c {
                None => 1,
                Some(c) => c + 2,
            };
            // the master's compressor is stereo-linked, as ReBirth's (task-356)
            let link = i32::from(c.is_none());
            vec![
                on(m.comp_id as usize == at, v[0]),
                v[1] as i32,
                v[2] as i32,
                link,
            ]
        }
        Effect::Delay => {
            let v = b.delay;
            vec![
                i32::from(v[0] != 0),
                v[1].clamp(1, 32) as i32,
                i32::from(v[2] != 0),
                v[3] as i32,
                v[4] as i32,
            ]
        }
    }
}

/// REAPER's volume and pan for the gains `[L, R]` of a mono signal on both sides: the volume
/// the louder side's gain, the pan (-1 left .. 1 right) the balance that takes the other side
/// down to its gain, under the project's pan law: `PANMODE 0` (REAPER 3.x balance) with
/// `PANLAW 1` (0 dB) keeps the near side and scales the far side by `1 - |pan|`, measured in
/// REAPER 7.86 (the default `PANMODE 3` boosts the near side, by 1.23 at a pan of 0.5).
pub fn volume_pan(g: [f32; 2]) -> (f64, f64) {
    let (l, r) = (g[0] as f64, g[1] as f64);
    if l > r {
        (l, -(1.0 - r / l))
    } else if r > l {
        (r, 1.0 - l / r)
    } else {
        (l, 0.0)
    }
}

/// A number as REAPER writes it: no trailing zeros.
pub fn num(x: f64) -> String {
    let s = format!("{x:.12}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// `data` as base64 lines of 96 bytes (128 characters), REAPER's width, each indented.
fn b64_lines(out: &mut String, indent: &str, data: &[u8]) {
    for chunk in data.chunks(96) {
        out.push_str(indent);
        out.push_str(&B64.encode(chunk));
        out.push('\n');
    }
}

/// A plugin's block in an FX chain, as REAPER 7.86 saves a VST3 (`tests/reaper/cases.rs`'s
/// `fx_block`): the `<VST` line, then base64 lines: the header (the class's REAPER id,
/// 0xFEED5EEE, the input count and each input's u64 pin mask, the output count and each
/// output's), a line of the data's length, 1 and 0xFFFF, the data (the component state's
/// length and 1, nice-plug's JSON state, then 0 and 0) and six zero bytes.
fn vst_block(line: &str, id: u32, ins: u32, outs: u32, json: &str) -> String {
    let mut s = format!("      {line}\n");
    let mut head = Vec::new();
    head.extend(id.to_le_bytes());
    head.extend(0xFEED_5EEEu32.to_le_bytes());
    head.extend(ins.to_le_bytes());
    for n in 0..ins {
        head.extend((1u64 << n).to_le_bytes());
    }
    head.extend(outs.to_le_bytes());
    for n in 0..outs {
        head.extend((1u64 << n).to_le_bytes());
    }
    let mut data = Vec::new();
    data.extend((json.len() as u32).to_le_bytes());
    data.extend(1u32.to_le_bytes());
    data.extend(json.as_bytes());
    data.extend(0u32.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    let mut size = Vec::new();
    size.extend((data.len() as u32).to_le_bytes());
    size.extend(1u32.to_le_bytes());
    size.extend(0xFFFFu32.to_le_bytes());
    b64_lines(&mut s, "        ", &head);
    b64_lines(&mut s, "        ", &size);
    b64_lines(&mut s, "        ", &data);
    b64_lines(&mut s, "        ", &[0; 6]);
    s.push_str("      >\n");
    s
}

/// nice-plug's VST3 id of a parameter (`wrapper/util.rs` `hash_param_id`), which REAPER's
/// envelopes name.
pub fn vst3_param_id(id: &str) -> u32 {
    let mut h: u32 = 0;
    for b in id.bytes() {
        h = h.wrapping_mul(31).wrapping_add(b as u32);
    }
    h & !(1 << 31)
}

/// The points of a value over the blocks: `(block, value)` where it changes, the first at 0.
fn changes<T: PartialEq + Copy>(v: impl Iterator<Item = T>) -> Vec<(usize, T)> {
    let mut out: Vec<(usize, T)> = Vec::new();
    for (m, x) in v.enumerate() {
        if out.last().is_none_or(|&(_, y)| y != x) {
            out.push((m, x));
        }
    }
    out
}

/// The time of block `m`'s first frame, seconds.
fn at(m: usize) -> f64 {
    (m * BLOCK) as f64 / RATE as f64
}

/// The points of a value that glides from block to block: `(block, value)` at the first block,
/// the last, and every block that is not inside a run of equal values, so that linear points
/// give the value's ramp across each block and hold it where it stays.
fn ramp<T: PartialEq + Copy>(v: &[T]) -> Vec<(usize, T)> {
    (0..v.len())
        .filter(|&m| m == 0 || m + 1 == v.len() || v[m] != v[m - 1] || v[m + 1] != v[m])
        .map(|m| (m, v[m]))
        .collect()
}

/// The envelope shapes REAPER's points use.
const LINEAR: u8 = 0;
const SQUARE: u8 = 1;

/// An envelope block: `head` (`<PARMENV ...`, `<VOLENV2`, ...) with points of `shape`.
fn envelope(head: &str, points: &[(usize, f64)], shape: u8, indent: &str) -> String {
    let mut s = format!("{indent}{head}\n");
    let def = format!("DEFSHAPE {shape} -1 -1");
    for l in [
        "ACT 1 -1",
        "VIS 1 1 1",
        "LANEHEIGHT 0 0",
        "ARM 0",
        def.as_str(),
    ] {
        s.push_str(&format!("{indent}  {l}\n"));
    }
    for &(m, v) in points {
        s.push_str(&format!("{indent}  PT {} {} {shape}\n", num(at(m)), num(v)));
    }
    s.push_str(&format!("{indent}>\n"));
    s
}

/// An effect plugin in an FX chain with the values of the timeline: its state holds the first
/// block's, a parameter that changes gets an envelope.
fn effect_block(e: Effect, tl: &[BlockValues], c: Option<usize>) -> String {
    let specs = e.params();
    let per_block: Vec<Vec<i32>> = tl.iter().map(|b| fx_values(e, b, c)).collect();
    let mut s = effect_state(e, &per_block[0]);
    for (i, f) in specs.iter().enumerate() {
        let pts = changes(per_block.iter().map(|v| v[i]));
        if pts.len() < 2 {
            continue;
        }
        let span = (f.spec.max - f.spec.min) as f64;
        let norm = |v: i32| (v - f.spec.min as i32) as f64 / span;
        let points: Vec<(usize, f64)> = pts.iter().map(|&(m, v)| (m, norm(v))).collect();
        let head = format!(
            "<PARMENV {i}:{} 0 1 {}",
            vst3_param_id(f.id),
            num(norm(f.spec.default as i32))
        );
        s.push_str(&envelope(&head, &points, SQUARE, "      "));
    }
    s.push_str("      WAK 0 0\n");
    s
}

/// An effect plugin's block in an FX chain whose state holds `values` (in [`Effect::params`]'
/// order), without envelopes and without the closing `WAK` line.
pub fn effect_state(e: Effect, values: &[i32]) -> String {
    let specs = e.params();
    let p = FxParams::new(e);
    let mut params = BTreeMap::new();
    for (i, (f, q)) in specs.iter().zip(p.params()).enumerate() {
        let v = values[i];
        let val = if q.is_continuous() {
            serde_json::json!({ "f32": v as f32 })
        } else {
            serde_json::json!({ "i32": v })
        };
        params.insert(f.id.to_string(), val);
    }
    let json = serde_json::to_string(&serde_json::json!({
        "version": orb_ui::about::VERSION,
        "params": params,
        "fields": {},
    }))
    .unwrap();
    let line = format!(
        "<VST \"VST3: {} (OpenRB-338)\" OpenRB-338.vst3 0 \"\" {}{{{}}} \"\"",
        e.name(),
        reaper_id(e),
        class_id(e)
    );
    let mut s = vst_block(&line, reaper_id(e), 2, 2, &json);
    s.push_str("      FLOATPOS 0 0 0 0\n");
    s
}

/// An FX chain of `blocks`.
pub fn fx_chain(tag: &str, blocks: &[String]) -> String {
    let mut s = format!("    <{tag}\n      SHOW 0\n      LASTSEL 0\n      DOCKED 0\n");
    for b in blocks {
        s.push_str("      BYPASS 0 0 0\n");
        s.push_str(b);
    }
    s.push_str("    >\n");
    s
}

/// The instrument with the song, its inserts and delay off and every channel out of the Mix,
/// in Latch Pattern Mode: nice-plug's state JSON.
pub fn instrument(song: &[u8]) -> Result<OrbParams, String> {
    let p = OrbParams::new();
    let set = |id: &str, v: i32| {
        let q = p.param(id).unwrap_or_else(|| panic!("no parameter {id}"));
        unsafe { set_param(q, v) };
    };
    for (id, v) in p.load_song(song.to_vec())? {
        set(&id, v);
    }
    // the inserts off: the compressor and the PCF nowhere, no channel's distortion; the delay
    // off (a channel out of the Mix keeps its send, task-300)
    set("d0c1", 0);
    set("d0c2", 0);
    for c in 0..4 {
        set(&format!("d0c{}", 9 + 6 * c), 0);
    }
    set("d5c0", 0);
    p.set_mode(Mode::Latch);
    let mut off = BTreeMap::new();
    for id in routing::ROUTING_IDS
        .iter()
        .filter(|i| i.starts_with("mix."))
    {
        off.insert(id.to_string(), false);
    }
    p.set_routing(routing::from_saved(&off));
    Ok(p)
}

/// nice-plug's state of the instrument (as `cases::state_json`).
fn instrument_json(p: &OrbParams) -> String {
    let params: BTreeMap<String, serde_json::Value> = p
        .ids()
        .iter()
        .zip(p.values())
        .map(|(id, v)| (id.clone(), serde_json::json!({ "i32": v })))
        .collect();
    serde_json::to_string(&serde_json::json!({
        "version": orb_ui::about::VERSION,
        "params": params,
        "fields": p.serialize_fields(),
    }))
    .unwrap()
}

/// The channels of the instrument's outputs the project maps: the Mix and the four device
/// outputs (REAPER's channels 1/2 .. 9/10).
const INSTRUMENT_CHANNELS: u32 = 10;

/// A generated project: its text and what it renders.
pub struct Project {
    pub rpp: String,
    /// The rendered length, seconds: the export's frames.
    pub seconds: f64,
    /// The export's frames (`orb render`'s length).
    pub frames: usize,
    pub tempo: f64,
}

/// The REAPER project of the song `bytes` (an RBS 4.x song in song mode): see the module's
/// documentation. `stems`: render a stem of each device's folder track besides the master.
pub fn project(bytes: &[u8], stems: bool) -> Result<Project, String> {
    let song = orb_plugin::instance::parse_song(bytes)?;
    let range = ExportRange::from(&song.globals);
    let frames = frame_count(range);
    let blocks = frames.div_ceil(BLOCK);
    let tl = timeline(&song, blocks);
    let tempo = song.globals.tempo as f64 / 1000.0;
    let inst = instrument(bytes)?;
    let mut tracks = String::new();
    // the instrument
    tracks.push_str("  <TRACK\n    NAME \"OpenRB-338\"\n");
    tracks.push_str(&format!(
        "    NCHAN {INSTRUMENT_CHANNELS}\n    MAINSEND 0 0\n"
    ));
    let line = format!(
        "<VST \"VST3i: OpenRB-338 (OpenRB-338) ({INSTRUMENT_CHANNELS} out)\" OpenRB-338.vst3 0 \
         \"\" {INSTRUMENT_ID}{{EFAB08AFB39D43998A803DC1F84ED3D6}} \"\""
    );
    let mut b = vst_block(
        &line,
        INSTRUMENT_ID,
        0,
        INSTRUMENT_CHANNELS,
        &instrument_json(&inst),
    );
    b.push_str("      FLOATPOS 0 0 0 0\n      WAK 0 0\n");
    tracks.push_str(&fx_chain("FXCHAIN", &[b]));
    tracks.push_str("  >\n");
    for (c, name) in DEVICES.iter().enumerate() {
        // the channel: the device's output through its inserts, its level and pan
        let gains: Vec<(f64, f64)> = tl.iter().map(|b| volume_pan(b.gains[c])).collect();
        // REAPER multiplies a volume envelope by the fader and adds a pan envelope to the
        // fader's pan (measured): under an envelope the fader stays at 1 and the center
        let vol = ramp(&gains.iter().map(|g| g.0).collect::<Vec<_>>());
        let pan = ramp(&gains.iter().map(|g| g.1).collect::<Vec<_>>());
        let v0 = if vol.len() > 2 { 1.0 } else { gains[0].0 };
        let p0 = if pan.len() > 2 { 0.0 } else { gains[0].1 };
        tracks.push_str(&format!(
            "  <TRACK\n    NAME \"{name}\"\n    VOLPAN {} {} -1 -1 1\n",
            num(v0),
            num(p0)
        ));
        if stems {
            tracks.push_str("    SEL 1\n");
        }
        tracks.push_str("    NCHAN 2\n    MAINSEND 1 0\n");
        // the instrument's output `c + 1` (its channels 2c+3/2c+4, 0-based 2c+2), before the
        // fader (post-FX)
        tracks.push_str(&format!(
            "    AUXRECV 0 3 1 0 0 0 0 {} 0 -1:U 0 -1 ''\n",
            2 * (c + 1)
        ));
        if vol.len() > 2 {
            tracks.push_str(&envelope("<VOLENV2", &vol, LINEAR, "    "));
        }
        if pan.len() > 2 {
            // a pan envelope's value is the pan negated (1 left .. -1 right), measured
            let pts: Vec<(usize, f64)> = pan.iter().map(|&(m, v)| (m, -v)).collect();
            tracks.push_str(&envelope("<PANENV2", &pts, LINEAR, "    "));
        }
        tracks.push_str(&fx_chain(
            "FXCHAIN",
            &[
                effect_block(Effect::Distortion, &tl, Some(c)),
                effect_block(Effect::Pcf, &tl, Some(c)),
                effect_block(Effect::Compressor, &tl, Some(c)),
            ],
        ));
        tracks.push_str("  >\n");
    }
    // the delay's send bus: a send from each device track (tracks 1..4) after its fader and pan
    tracks.push_str("  <TRACK\n    NAME \"Delay\"\n");
    if stems {
        tracks.push_str("    SEL 1\n");
    }
    tracks.push_str("    NCHAN 2\n    MAINSEND 1 0\n");
    let level = &orb_plugin::instance::tables().level;
    for c in 0..DEVICES.len() {
        let send = changes(
            tl.iter()
                .map(|b| level[b.mixer.channels[c].send.min(127) as usize] as f64),
        );
        // REAPER multiplies a send's volume envelope by the send's volume (measured): under an
        // envelope the volume is 1
        let vol = if send.len() > 1 { 1.0 } else { send[0].1 };
        tracks.push_str(&format!(
            "    AUXRECV {} 0 {} 0 0 0 0 0 0 -1:U 0 -1 ''\n",
            c + 1,
            num(vol)
        ));
        if send.len() > 1 {
            tracks.push_str(&envelope("<AUXVOLENV", &send, SQUARE, "    "));
        }
    }
    tracks.push_str(&fx_chain(
        "FXCHAIN",
        &[effect_block(Effect::Delay, &tl, None)],
    ));
    tracks.push_str("  >\n");
    // the master: the compressor and the master gain
    let mut master = fx_chain(
        "MASTERFXLIST",
        &[effect_block(Effect::Compressor, &tl, None)],
    );
    let mg: Vec<f64> = tl.iter().map(|b| b.master as f64).collect();
    let mv = changes(mg.iter().copied());
    let master_volume = if mv.len() > 1 { 1.0 } else { mg[0] };
    if mv.len() > 1 {
        master.push_str(&envelope("<MASTERVOLENV2", &mv, SQUARE, "  "));
    }
    let seconds = frames as f64 / RATE as f64;
    let rpp = format!(
        "<REAPER_PROJECT 0.1 \"7.86/macOS-arm64\" 0\n  SAMPLERATE {RATE} 1 0\n  TEMPO {} 4 4\n  \
         LOOP 0\n  SELECTION 0 0\n  PANLAW 1\n  PANMODE 0\n  MASTER_NCH 2 2\n  MASTER_VOLUME {} 0 \
         -1 -1 1\n{master}  RENDER_FILE \"out\"\n  RENDER_PATTERN \"$track\"\n  RENDER_FMT 0 2 \
         {RATE}\n  RENDER_1X 0\n  RENDER_RANGE 0 0 {} 0 0\n  RENDER_RESAMPLE 3 0 1\n  \
         RENDER_ADDTOPROJ 0\n  RENDER_STEMS {}\n  RENDER_DITHER 0\n  <RENDER_CFG\n    \
         ZXZhdyAAAA==\n  >\n{tracks}>\n",
        num(tempo),
        num(master_volume),
        num(seconds),
        if stems { 1 } else { 0 },
    );
    Ok(Project {
        rpp,
        seconds,
        frames,
        tempo,
    })
}
