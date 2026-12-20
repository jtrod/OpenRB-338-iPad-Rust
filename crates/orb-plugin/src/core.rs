//! The plugin's process side (task-197, task-198): the engine in 64-frame blocks for any host
//! buffer size, with the host's parameter changes, MIDI events and transport, and the
//! resampler when the host is not at 44.1 kHz (`docs/plugin.md` sections 4 and 8).
//!
//! # Timing
//!
//! The engine runs in calls of one block ([`BLOCK`] frames, `orb_player::Audio` made with
//! `Player::with_call_frames`). Host frame `j` (counted from the activation) plays engine frame
//! `j - 64`: one block is rendered ahead, and the plugin reports 64 frames of latency. After the
//! host's latency compensation block `m` plays at host frames `[64m, 64m + 64)`. A host event at
//! frame `t` (a parameter change, a MIDI message) reaches the first block with `64m >= t`, never
//! an earlier one (task-227, the user's decision of 2026-11-16): before applying it the blocks
//! that start before `t` are rendered, ahead of their time if need be (at most one beyond the
//! one being handed out); a block is otherwise rendered when its first frame is due. An event
//! sounds 0 to 63 frames late, never early (an early one lost its start at a realtime start off
//! the block grid, where the host drops what comes before the play position), and the output is
//! a function of the events' times alone, not of the host's buffer sizes.
//!
//! With a resampler ([`Resampler`]) host frame `j` plays the engine at
//! `j * 44100 / rate - (64 + W)`; the blocks whose first frame plays at or before host frame
//! `t - 1` after the compensation are rendered before an event at `t`
//! ([`Resampler::render_before`]), the others when a host frame needs them.
//!
//! # Parameters
//!
//! Each call gets every parameter's value. One that differs from the value seen in the call
//! before is a change at the call's first frame: it is sent as the panel's message
//! ([`params::command`]) unless the engine already holds that value (a song's out-of-range
//! byte that the value stands for is kept).
//!
//! # The mode and the preview (task-217)
//!
//! The mode ([`crate::instance::Mode`]) and the preview are the main thread's settings
//! ([`Shared`]), read before each block. Outside the preview, the pattern modes (Latch and
//! Gate) play the song only while the host plays and stop it when the host stops (Gate also
//! while a gate note is held); note mode keeps it stopped. The
//! preview (the panel's Play) plays the song free-running (its step does not follow the host's
//! position) at the host's tempo (the song's when the host reports none), with the preview
//! set's values: entering it applies them, a change of the set is applied at the next block,
//! and leaving it applies the parameters' latest values. While it runs, host notes, the
//! Standard Mapping and parameter changes are ignored (the changes are kept for its end; the
//! MIDI LED still counts the messages). The preview also ignores Options > Output Routing
//! (task-358): everything plays in the Mix, and the aux outputs are silent.
//!
//! # Host sync (task-198)
//!
//! Each call records the host's transport at its first frame ([`HostTransport`]). Engine block
//! `m` belongs to host timeline frame `h = 64m * rate / 44100`; before it renders, the host's
//! tempo and position at `h` are taken from the last record that starts at or before `h`
//! (extrapolated at its tempo while the host plays, from the first record of the run of
//! records that agree with it, `HostClock`, task-263):
//!
//! - the tempo (song msg 35 `{4, v}`) is the host's, rounded to BPM*1000, or the song's when the
//!   host reports none;
//! - in pattern mode while the host plays, the position follows the host's, 192 ticks per quarter
//!   note: when the host starts (or pattern mode or the preview's end comes while it plays) the
//!   song is stopped, located to the host's tick and played again; when the position jumps (a seek,
//!   a loop) by a tick or more from where the last block's position and the tempo put it, the song
//!   is located there; otherwise only the position is set (`Command::Position`), as the original's
//!   TopHat sync does in every audio call (`sub_1001C2F4`, `docs/plugin.md` section 8);
//! - while the host is stopped the song is stopped (no sound in pattern mode);
//! - in note mode the song is stopped, and the note-mode clock (`Command::NoteClock`, task-242)
//!   gives the PCF its tick: the host's, set before each block, while the host plays with a
//!   position, and free-running at the tempo from where it was otherwise.
//!
//! # MIDI
//!
//! A note-on 0..31 on channel 1..4 (303-1, 303-2, 808, 909) in Latch Pattern Mode selects
//! that section's pattern: the pattern controller (as the panel's message), then, while the song
//! plays, slot 2 on that device (`Command::Relocate`), which takes a pending pattern at once
//! where the panel's waits for the bar line; with the host stopped only the selection changes.
//! A note-off does nothing. In Gate Pattern Mode (task-218, `docs/plugin.md` section 11) the
//! notes 0..31 held on a channel open that section's pattern gate (`Command::Gate`) on the last
//! one's pattern, and the section is silent while none is held; with the host stopped the first
//! open gate plays the song from step 1, free-running. In note mode (task-200) a note-on or
//! note-off on those channels
//! plays the device (`Command::Note`, `docs/plugin.md` section 9), whatever the host's
//! transport does; there an all-notes-off or all-sound-off (CC 123, CC 120) on one of those
//! channels, and the host's stop, let go of the notes held (`Command::NotesOff`, task-258).
//! Every other message goes, when the Standard Mapping is on (off by default),
//! to it on the remote channel (default 16, [`crate::instance::Shared`]); of its actions the
//! controls are applied, the transport ones (Play, Stop, Record, Locate) are not: the
//! transport is the host's. The preview ignores every message.
//!
//! # A full garbage queue (task-225)
//!
//! Every host event is applied at once (`Audio::apply_now`), even while the garbage queue is
//! full of what the main thread's edits, loads and mods handed back and has not collected yet:
//! none of the process side's commands carries a box, and orb-player refuses only those that
//! do (`Audio::room_for`; a song's Play while it is pending finds the slot kept for it). The
//! main thread's commands wait in their queue, in order, from the first one with a box that
//! does not fit.
//!
//! Nothing here allocates, frees or locks: the queues and the snapshot are orb-player's
//! lock-free ones, the parameter table is a constant, and the buffers are made at activation.

use std::sync::Arc;

use orb_engine::frame::{Gate, NoteClock, OutputRouting, TAP_ECHO, TAP_WIDTH};
use orb_engine::seq::TEMPO_STEP;
use orb_engine::song::Device;
use orb_player::midi::{Action, Message, StandardMapping, Timed};
use orb_player::{Audio, Command};

use crate::instance::{Mode, ROWS, Shared};
use crate::params::{self, COUNT, SPECS};
use crate::resample::{Blocks, ENGINE_RATE, Resampler};

/// The frames of one engine block, and of the reported latency at 44.1 kHz.
pub const BLOCK: usize = 64;

pub use crate::routing::{AUX_OUTPUTS, DEVICE_OUTPUTS};

/// The host's aux output buffers of one call: `aux[k]` is tap k's left and right (as long as
/// the call's main output; the per-device outputs, task-256, then the drum outputs, task-300,
/// [`crate::routing`]), `None` when the host gave no buffer: such a bus is skipped.
pub type AuxOut<'a> = [Option<[&'a mut [f32]; 2]>; AUX_OUTPUTS];

/// One engine block as [`Blocks::next_block`] gives it: the main output, [`BLOCK`] frames of
/// interleaved stereo int16, and the per-channel taps, [`TAP_WIDTH`] f32 values per frame
/// ([`orb_player::Audio::taps`]).
pub struct BlockOut<'a> {
    pub main: &'a [i16],
    pub taps: &'a [f32],
}
/// The engine's ticks per quarter note (`docs/initial_investigation.md` section 5).
pub const TICKS_PER_BEAT: f64 = 192.0;
/// The transport records kept: more than the calls one block can lie back (a call has at least
/// one frame, and a block is at most the latency behind the call that renders it).
const RECORDS: usize = 1024;
/// The largest tick the plugin locates to.
const MAX_TICK: f64 = 1.0e9;
/// The MIDI actions one message can give (the Standard Mapping gives at most two).
const ACTIONS: usize = 8;
/// The channel mode messages that let go of note mode's held notes (task-258): All Sound Off
/// and All Notes Off.
const ALL_SOUND_OFF: u8 = 120;
const ALL_NOTES_OFF: u8 = 123;

/// What the host says about its transport at a call's first frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostTransport {
    pub playing: bool,
    /// BPM; `None` when the host reports none.
    pub tempo: Option<f64>,
    /// The position in quarter notes; `None` when the host reports none.
    pub pos_beats: Option<f64>,
}

/// A host MIDI message at a frame of the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostEvent {
    pub frame: u32,
    pub message: Message,
}

/// The transport of the call that starts at host frame `start`.
#[derive(Clone, Copy, Debug, Default)]
struct Record {
    start: u64,
    t: HostTransport,
}

/// How far, in host frames, a call's position may lie from where the anchor's position and
/// tempo put it and still continue the anchor's run ([`HostClock`]): a thousandth of a frame,
/// far above the rounding of an f64 position (2^-52 relative) and far below any seek or loop.
const ANCHOR_TOLERANCE_FRAMES: f64 = 1.0e-3;

/// The host's position while it plays, extrapolated at its tempo (task-263): the beat at host
/// frame `h` is `p + (h - start) * bpm / 60 / rate` from an anchor, a call that starts at host
/// frame `start` at beat `p`. The anchor is the first call of a run of calls that agree with
/// it: the same tempo and a position within [`ANCHOR_TOLERANCE_FRAMES`] of the anchor's
/// extrapolated to the call's start. A call that does not agree (a seek, a loop, a tempo
/// change, a start) is the new anchor, and a host that stops or reports no position ends the
/// run. Each call's own position is a rounded f64 that differs from the anchor's extrapolation
/// by an ULP or two, so a block extrapolated from the call in force came out on either side of
/// an exact tick (768.0 or 767.9999999999999) by where the host had split its calls; from the
/// anchor the block's position depends on the host's timeline alone.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HostClock {
    /// The anchor's start, beat and BPM.
    anchor: Option<(u64, f64, f64)>,
}

impl HostClock {
    /// The beat at host frame `h` (at `rate`) for the call that starts at host frame `start` at
    /// beat `p` and `bpm` (positive, finite).
    pub(crate) fn beats(&mut self, start: u64, p: f64, bpm: f64, rate: u32, h: f64) -> f64 {
        let at = |(s, b, t): (u64, f64, f64), x: f64| b + (x - s as f64) * t / 60.0 / rate as f64;
        let keeps = self.anchor.is_some_and(|a| {
            a.2 == bpm
                && a.0 <= start
                && (at(a, start as f64) - p).abs()
                    <= ANCHOR_TOLERANCE_FRAMES * bpm / 60.0 / rate as f64
        });
        if !keeps {
            self.anchor = Some((start, p, bpm));
        }
        at(self.anchor.unwrap_or((start, p, bpm)), h)
    }

    /// The host stops or reports no position: the run ends.
    pub(crate) fn reset(&mut self) {
        self.anchor = None;
    }
}

/// The notes 0..31 held on one section's channel in Gate Pattern Mode, oldest first.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    notes: [u8; 32],
    len: usize,
}

impl Held {
    /// The note that selects the pattern: the last one pressed of those still held.
    fn top(&self) -> Option<u8> {
        self.len.checked_sub(1).map(|i| self.notes[i])
    }

    /// Removes `note`; whether it was held.
    fn remove(&mut self, note: u8) -> bool {
        let Some(i) = self.notes[..self.len].iter().position(|&n| n == note) else {
            return false;
        };
        self.notes.copy_within(i + 1..self.len, i);
        self.len -= 1;
        true
    }

    /// `note` (0..31) is pressed: it becomes the last one.
    fn press(&mut self, note: u8) {
        self.remove(note);
        self.notes[self.len] = note;
        self.len += 1;
    }
}

/// The engine and its block source.
struct Engine {
    audio: Audio,
    /// The mode, as of the last block or message.
    mode: Mode,
    /// The pattern gates are in use (Gate Pattern Mode outside the preview).
    gating: bool,
    /// The notes held on each section's channel while gating.
    held: [Held; 4],
    /// The preview ran in the last block.
    preview: bool,
    /// The parameters' values as last seen (the host's).
    host: [i32; COUNT],
    /// The preview set's values as last applied.
    shown: [i32; COUNT],
    /// The commands `Audio::apply_now` refused. It refuses only a command that carries a box
    /// and finds the garbage queue full (`Audio::room_for`), and the process side sends none,
    /// so this stays 0 (task-225); a diagnostic.
    dropped: u64,
    /// The parameter messages sent ([`Engine::apply_one`]); a diagnostic (task-275).
    param_messages: u64,
    /// The host rate.
    rate: u32,
    /// The blocks rendered.
    blocks: u64,
    /// The transport records, a ring; `next` the next slot, `len` the records held.
    records: Box<[Record]>,
    next: usize,
    len: usize,
    /// The host's position from the records (task-263).
    clock: HostClock,
    /// The block before followed the host's position, which was `last_tick`.
    following: bool,
    last_tick: f64,
    /// The host played at the block before (its record's transport): its stop lets go of
    /// note mode's held notes (task-258).
    host_was_playing: bool,
    /// The newest song seen (the player's load count when it came) and its own tempo,
    /// BPM*1000.
    song: Option<u64>,
    song_tempo: u32,
    mapping: StandardMapping,
    actions: Vec<Timed<Action>>,
    shared: Arc<Shared>,
}

impl Engine {
    fn send(&mut self, c: Command) {
        if self.audio.apply_now(c).is_err() {
            self.dropped += 1;
        }
    }

    /// The song plays: Play when it is stopped, or when a song loaded over the playing one
    /// waits (pending) for Play, which switches to it.
    fn ensure_playing(&mut self) {
        let a = &self.audio;
        if !a.current().playing() || a.has_pending() {
            self.send(Command::Play);
        }
    }

    /// The song is stopped (song msg 35 `{1,0}`, which locates to the bar start). A song
    /// loaded over the playing one is switched to first, so that the newest song is the one
    /// stopped.
    fn ensure_stopped(&mut self) {
        if self.audio.has_pending() {
            self.send(Command::Play);
        }
        if self.audio.current().playing() {
            self.send(Command::Stop);
        }
    }

    /// Whether the preview runs or is about to (the main thread has turned it on).
    fn previewing(&self) -> bool {
        self.preview || self.shared.previewing()
    }

    /// Parameter `i` at `v`: its message unless the engine already plays it.
    fn apply_one(&mut self, i: usize, v: i32) {
        let s = &SPECS[i];
        let holds = params::engine_byte(self.audio.newest(), s.target)
            .is_some_and(|b| params::value_of(s, b) == v);
        if holds {
            return;
        }
        if let Some(c) = params::command(s, v) {
            self.param_messages += 1;
            self.send(c);
        }
    }

    /// Every parameter at `values` (entering or leaving the preview).
    fn apply_all(&mut self, values: &[i32; COUNT]) {
        for (i, &v) in values.iter().enumerate() {
            self.apply_one(i, v);
        }
    }

    /// The gate of section `c` as its held notes say (gating), else off.
    fn gate_of(&self, c: usize) -> Gate {
        if !self.gating {
            return Gate::default();
        }
        let top = self.held[c].top();
        Gate {
            on: true,
            open: top.is_some(),
            pattern: top.unwrap_or(0),
        }
    }

    /// Sends section `c`'s gate; an open one first shows its pattern on the panel (the pattern
    /// controller's message, as a Latch Pattern Mode note; the parameter does not change).
    fn send_gate(&mut self, c: usize) {
        let device = ROWS[c];
        let gate = self.gate_of(c);
        if gate.open {
            self.send(Command::DeviceParam {
                device,
                ctrl: 1,
                value: gate.pattern,
            });
        }
        self.send(Command::Gate { device, gate });
    }

    /// The pattern gates follow the mode and the preview: Gate Pattern Mode outside the preview
    /// closes the four gates (no note is held yet), anything else turns them off (the original's
    /// path); either change forgets the held notes. Any engine gate that is not as it should
    /// be is sent again: a newly loaded song's (its gates are off).
    fn gates(&mut self) {
        let want = self.mode == Mode::Gate && !self.previewing();
        if want != self.gating {
            self.held = Default::default();
            self.gating = want;
        }
        for c in 0..ROWS.len() {
            let g = if want {
                self.gate_of(c)
            } else {
                Gate::default()
            };
            if self.audio.newest().frame.devices.channels[c].gate() != g {
                self.send_gate(c);
            }
        }
    }

    /// Whether a section's gate is open.
    fn any_open(&self) -> bool {
        self.gating && self.held.iter().any(|h| h.len > 0)
    }

    /// A gate note on section `c`'s channel: a note-on (`on`) opens the gate on its pattern or
    /// switches it there; a note-off of the last note pressed falls back to the newest note
    /// still held, or closes the gate. With the song stopped (the host stopped), the first open
    /// gate starts it at step 1.
    fn gate_note(&mut self, c: usize, note: u8, on: bool) {
        let top = self.held[c].top();
        if on {
            self.held[c].press(note);
        } else if !self.held[c].remove(note) {
            return;
        }
        if self.held[c].top() == top {
            return;
        }
        self.send_gate(c);
        if self.held[c].len > 0
            && !self.host_playing()
            && !self.audio.has_pending()
            && !self.audio.current().playing()
        {
            // the host is stopped and nothing plays: a held note plays its pattern from step 1,
            // free-running at the host's tempo (`sync`); a gate that opens while another
            // section plays joins it in step (the user, 2026-11-16)
            self.send(Command::Locate(0));
            self.send(Command::Play);
        }
    }

    /// Before a block: the mode, and the preview's entry, exit and changes (task-217).
    fn modes(&mut self) {
        self.mode = self.shared.mode();
        let preview = self.shared.previewing();
        if preview != self.preview {
            self.preview = preview;
            self.following = false;
            if preview {
                for (i, v) in self.shown.iter_mut().enumerate() {
                    *v = self.shared.preview_value(i);
                }
                let v = self.shown;
                self.apply_all(&v);
            } else {
                // back to the host's values, the latest ones
                let v = self.host;
                self.apply_all(&v);
            }
        } else if preview {
            for i in 0..COUNT {
                let v = self.shared.preview_value(i);
                if v != self.shown[i] {
                    self.shown[i] = v;
                    self.apply_one(i, v);
                }
            }
        }
        self.gates();
    }

    fn record(&mut self, start: u64, t: HostTransport) {
        self.records[self.next] = Record { start, t };
        self.next = (self.next + 1) % RECORDS;
        self.len = (self.len + 1).min(RECORDS);
    }

    /// The record in force at host frame `h`: the newest that starts at or before it, else the
    /// oldest held.
    fn record_at(&self, h: f64) -> Record {
        let mut oldest = Record::default();
        for k in 1..=self.len {
            let r = self.records[(self.next + RECORDS - k) % RECORDS];
            if r.start as f64 <= h {
                return r;
            }
            oldest = r;
        }
        oldest
    }

    /// Whether the host plays in the current call (its newest record): the next block's
    /// [`Engine::sync`] then starts the song itself, at the host's position.
    fn host_playing(&self) -> bool {
        self.len > 0 && self.records[(self.next + RECORDS - 1) % RECORDS].t.playing
    }

    /// Before block `blocks` renders: the tempo, whether the song plays, and the position while
    /// it follows the host.
    fn sync(&mut self) {
        let id = Some(self.audio.loads());
        if id != self.song {
            self.song = id;
            self.song_tempo = self.audio.newest().frame.seq.globals.tempo;
        }
        // the block's host timeline frame
        let h = (self.blocks * BLOCK as u64) as f64 * self.rate as f64 / ENGINE_RATE as f64;
        let rec = self.record_at(h);
        // the host stops: note mode lets go of every held note, which a note-off the host
        // lost would otherwise keep sliding (task-258)
        if self.host_was_playing && !rec.t.playing && self.mode == Mode::Note && !self.preview {
            self.notes_off_all();
        }
        self.host_was_playing = rec.t.playing;
        // the host's tempo also in the preview and while the host is stopped (hosts report it
        // then; the user, 2026-11-16); the song's only when the host reports none
        let host_tempo = rec.t.tempo.filter(|t| t.is_finite() && *t > 0.0);
        let tempo = match host_tempo {
            Some(t) => (t * 1000.0).round().clamp(1.0, u32::MAX as f64) as u32,
            None => self.song_tempo,
        };
        if self.audio.newest().frame.seq.globals.tempo != tempo {
            self.send(Command::Tempo(tempo));
        }
        let host_plays = self.mode.patterns() && rec.t.playing;
        // the host's tick at `h` while it plays with a position, 192 a quarter note
        let host_tick = match rec.t.pos_beats {
            Some(p) if rec.t.playing && p.is_finite() => {
                let bpm = host_tempo.unwrap_or(tempo as f64 / 1000.0);
                let beats = self.clock.beats(rec.start, p, bpm, self.rate, h);
                Some((beats * TICKS_PER_BEAT).clamp(0.0, MAX_TICK))
            }
            _ => {
                self.clock.reset();
                None
            }
        };
        let tick = match host_tick {
            Some(t) if !self.preview && host_plays => t,
            _ => {
                self.following = false;
                self.audio.set_host_sync(false);
                // before the Stop note mode owes: a clock that starts takes the position the
                // playing song (the preview's) has reached, not the bar start the Stop locates to
                self.note_clock(host_tick);
                let fading = self.audio.newest().frame.gate_fade.contains(&true);
                if self.preview || host_plays || self.any_open() || fading {
                    // the preview, a host that plays without a position, or a held gate note
                    // with the host stopped (or the fade-out of the last one's close, which a
                    // Stop's slot 6 would cut): free-running
                    self.ensure_playing();
                } else {
                    // note mode, or a pattern mode with the host stopped: no pattern sounds
                    self.ensure_stopped();
                }
                return;
            }
        };
        self.note_clock(None);
        let at = tick as u32;
        if self.audio.has_pending() || !self.audio.current().playing() {
            // a song loaded over the playing one: switch to it, then start it cleanly
            if self.audio.has_pending() {
                self.send(Command::Play);
            }
            self.following = false;
        }
        if !self.following {
            // the host starts: a clean start at its position
            self.send(Command::Stop);
            self.send(Command::Locate(at));
            self.send(Command::Play);
        } else {
            let expected = self.last_tick + tempo as f64 * TEMPO_STEP;
            if (tick - expected).abs() >= 1.0 {
                self.send(Command::Locate(at));
            }
        }
        self.send(Command::Position(tick));
        self.following = true;
        self.last_tick = tick;
        self.audio.set_host_sync(true);
    }

    /// The note-mode clock (task-242, `docs/plugin.md` 9.5), before the song's Stop the mode
    /// owes: in note mode outside the preview the PCF's tick is the host's (`host_tick`) while
    /// the host plays with a position, set before the block as pattern mode's
    /// `Command::Position`, and free-running at the tempo from where it was otherwise (a clock
    /// that starts takes the song's position, which a song still playing, the preview's, has
    /// not yet lost to the Stop's locate); in the pattern modes and the preview the clock is
    /// off.
    fn note_clock(&mut self, host_tick: Option<f64>) {
        let on = self.mode == Mode::Note && !self.preview;
        let running = self.audio.newest().frame.note_clock.is_some();
        let c = match (on, host_tick) {
            (true, Some(t)) => NoteClock::At(t),
            (true, None) if !running => NoteClock::Run,
            (false, _) if running => NoteClock::Off,
            _ => return,
        };
        self.send(Command::NoteClock(c));
    }

    /// Note mode's held notes on the four devices are let go (task-258).
    fn notes_off_all(&mut self) {
        for device in ROWS {
            self.send(Command::NotesOff(device));
        }
    }

    /// One host MIDI message.
    fn message(&mut self, m: &Message) {
        // the MIDI LED counts it even in the preview, which ignores it
        self.audio.midi_received(1);
        if self.previewing() {
            return;
        }
        if let Message::ControlChange {
            channel: c @ 0..=3,
            controller: ALL_SOUND_OFF | ALL_NOTES_OFF,
            ..
        } = *m
        {
            // note mode: the section's held notes are let go (task-258); the message then goes
            // on to the Standard Mapping as any other, which maps neither
            if self.shared.mode() == Mode::Note {
                self.send(Command::NotesOff(ROWS[c as usize]));
            }
        }
        let (c, note, velocity) = match *m {
            Message::NoteOn {
                channel: c @ 0..=3,
                note,
                velocity,
            } => (c, note, velocity),
            Message::NoteOff {
                channel: c @ 0..=3,
                note,
                ..
            } => (c, note, 0),
            _ => (u8::MAX, 0, 0),
        };
        if c != u8::MAX {
            // a section's channel
            let device: Device = ROWS[c as usize];
            // the mode as the main thread has it now, not as of the last block
            self.mode = self.shared.mode();
            self.gates();
            match self.mode {
                Mode::Note => {
                    // note mode (task-200), whatever the host's transport does: a Stop the mode
                    // still owes the engine comes first, so that it does not silence the note
                    self.ensure_stopped();
                    self.send(Command::Note {
                        device,
                        note,
                        velocity,
                    });
                }
                Mode::Latch if velocity > 0 && note < 32 => {
                    // the note selects a pattern, at once while the song plays; with the song
                    // stopped (the host stopped) only the selection changes, and the next
                    // start takes it (its locate relocates every device)
                    self.send(Command::DeviceParam {
                        device,
                        ctrl: 1,
                        value: note,
                    });
                    if self.audio.current().playing() {
                        self.send(Command::Relocate(device));
                    }
                }
                Mode::Gate if note < 32 => self.gate_note(c as usize, note, velocity > 0),
                _ => {}
            }
            return;
        }
        if !self.shared.remote_enabled() {
            return;
        }
        self.mapping.channel = self.shared.remote_channel();
        self.actions.clear();
        self.mapping.message(0, m, &mut self.actions);
        for k in 0..self.actions.len() {
            let a = self.actions[k].event;
            if matches!(
                a,
                Action::Play | Action::Stop | Action::Record(_) | Action::Locate(_)
            ) {
                continue;
            }
            if let Some(c) = a.command() {
                self.send(c);
            }
        }
    }
}

impl Blocks for Engine {
    /// One engine call: the UI side's queued commands, the mode and the preview, the host
    /// sync, then the block.
    fn next_block(&mut self) -> BlockOut<'_> {
        self.audio.drain();
        self.modes();
        self.sync();
        self.route();
        self.audio.render_call();
        self.blocks += 1;
        self.mapping.follow(self.audio.last_snapshot());
        BlockOut {
            main: self.audio.output(),
            // enabled by `Core::new`; the preview's aux outputs are silent (task-358)
            taps: match self.audio.taps() {
                Some(t) if !self.preview => t,
                _ => &[0.0; TAP_WIDTH * BLOCK],
            },
        }
    }
}

impl Engine {
    /// Before a block, after [`Engine::modes`]: the routing it renders with (task-300:
    /// Options > Output Routing, read before each block as the mode is). The preview ignores
    /// it (task-358): every device in Mix-L/R and every drum instrument in its machine's bus,
    /// as with every box checked; the routing itself (the document, `Shared`, the state) is
    /// not changed. A channel the current song's last block left out of the Mix enters the
    /// preview at its gains' targets ([`orb_engine::frame::Frame::snap_gains`]), not gliding
    /// from the gains it froze (quirk Q-6). Outside the preview the routing applies as before,
    /// so a channel out of the Mix freezes its gains where the preview left them.
    fn route(&mut self) {
        if !self.preview {
            let r = OutputRouting::from_bits(self.shared.routing_bits());
            self.audio.set_routing(r);
            return;
        }
        let frame = &mut self.audio.current_mut().frame;
        for c in 0..frame.routing.to_mix.len() {
            if !frame.routing.to_mix[c] {
                frame.snap_gains(c);
            }
        }
        self.audio.set_routing(OutputRouting::default());
    }
}

/// Side `s` (0 left, 1 right) of aux bus `c` at one engine frame of taps `t`: the bus's mono
/// tap, and for a per-device bus its echoes on that side ([`crate::routing::device_side`],
/// task-364).
pub(crate) fn side(t: &[f32], c: usize, s: usize) -> f32 {
    if c < DEVICE_OUTPUTS {
        crate::routing::device_side(t[c], t[TAP_ECHO + 2 * c + s])
    } else {
        t[c]
    }
}

/// The silent blocks [`settle`] renders: enough for the mixer's per-block gain smoothing
/// (`g = f32(g*0.93 + t*0.07)`, 0x100136B7) to reach its f32 fixed point from the new song's
/// 1e-6 (`0.93^k` below `2^-24` takes 230 blocks, after the first mixer update at block 6),
/// and a multiple of the mixer update's 16-block period.
pub const SETTLE_BLOCKS: usize = 256;

/// Readies a new player's callback side at the activation, on the main thread: applies the
/// queued commands (the activation's `Command::Load`), then renders [`SETTLE_BLOCKS`] silent
/// blocks (the song is stopped, nothing sounds) and drops them, so that the mixer's gains have
/// risen from the new song's 1e-6 to their targets.
///
/// Without it a host event of the first host frames was applied to `Player`'s placeholder
/// song and lost when the first block's `Audio::drain` loaded the activation's song over it
/// (a note at the start of an offline render), and a note in the first blocks after the load
/// sounded softer, under the fade-in of a song load (task-226).
pub fn settle(audio: &mut Audio) {
    audio.drain();
    for _ in 0..SETTLE_BLOCKS {
        audio.render_call();
    }
}

/// The blocks [`Out::Direct`] holds: the one being handed out and the ones rendered ahead.
const AHEAD: usize = 3;

/// How engine frames become host frames.
enum Out {
    /// At 44.1 kHz: the blocks rendered and not yet handed out, `ring[(front + k) % AHEAD]` for
    /// `k` in `0..=queued` (the front one is being handed out, its next frame `pos`).
    Direct {
        ring: Box<[[i16; 2 * BLOCK]; AHEAD]>,
        /// The taps of the blocks in `ring`, slot for slot.
        taps: Box<[[f32; TAP_WIDTH * BLOCK]; AHEAD]>,
        front: usize,
        queued: usize,
        pos: usize,
    },
    Resampled(Resampler),
}

/// The process side of one plugin instance.
pub struct Core {
    engine: Engine,
    out: Out,
    rate: u32,
    /// The host frames produced.
    frames: u64,
}

impl Core {
    /// The process side for host rate `rate`, with the parameter values `values` as the ones
    /// already seen (the engine was built with them, `crate::instance`) and the main thread's
    /// settings `shared`. `audio` must run [`BLOCK`]-frame calls.
    ///
    /// The activation's song is put in place here, on the main thread, before the first call
    /// ([`settle`]): a host event of the first call reaches it, and its first block plays at
    /// the mixer's full gain (task-226).
    pub fn new(mut audio: Audio, rate: u32, values: &[i32; COUNT], shared: Arc<Shared>) -> Core {
        assert_eq!(audio.call_frames(), BLOCK);
        // the per-device outputs' taps (task-256), allocated here, on the main thread
        audio.enable_taps();
        settle(&mut audio);
        let out = if rate == ENGINE_RATE {
            // the block ahead: the first 64 host frames are silence
            Out::Direct {
                // made here, on the main thread
                ring: Box::new([[0; 2 * BLOCK]; AHEAD]),
                taps: Box::new([[0.0; TAP_WIDTH * BLOCK]; AHEAD]),
                front: 0,
                queued: 0,
                pos: 0,
            }
        } else {
            Out::Resampled(Resampler::new(rate))
        };
        let mut mapping = StandardMapping::new();
        mapping.channel = shared.remote_channel();
        Core {
            engine: Engine {
                audio,
                mode: shared.mode(),
                // the first block turns the gates on in Gate Pattern Mode
                gating: false,
                held: Default::default(),
                // a preview that runs is entered at the first block
                preview: false,
                host: *values,
                shown: *values,
                dropped: 0,
                param_messages: 0,
                rate,
                blocks: 0,
                records: vec![Record::default(); RECORDS].into_boxed_slice(),
                next: 0,
                len: 0,
                clock: HostClock::default(),
                following: false,
                last_tick: 0.0,
                host_was_playing: false,
                song: None,
                song_tempo: 0,
                mapping,
                actions: Vec::with_capacity(ACTIONS),
                shared,
            },
            out,
            rate,
            frames: 0,
        }
    }

    /// The host rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The latency the plugin reports, in host frames.
    pub fn latency(&self) -> u32 {
        match &self.out {
            Out::Direct { .. } => BLOCK as u32,
            Out::Resampled(r) => r.latency(),
        }
    }

    /// The callback side of the player (for tests and diagnostics).
    pub fn audio(&self) -> &Audio {
        &self.engine.audio
    }

    /// The same, mutable (for tests: the engine's pattern arrays are read through it).
    #[doc(hidden)]
    pub fn audio_mut(&mut self) -> &mut Audio {
        &mut self.engine.audio
    }

    /// The process side's commands `Audio::apply_now` refused: 0, as none of them carries a box,
    /// and only such a command is refused when the garbage queue is full (task-225).
    pub fn dropped_events(&self) -> u64 {
        self.engine.dropped
    }

    /// The parameter messages sent to the engine since the activation (for tests: a host's
    /// changes that keep a continuous parameter's rounded integer send none, task-275).
    pub fn param_messages(&self) -> u64 {
        self.engine.param_messages
    }

    /// Whether the last block followed the host's position (the Sync LED).
    pub fn following(&self) -> bool {
        self.engine.following
    }

    /// The engine blocks rendered since the activation; block `m` belongs to host timeline
    /// frame `64m * rate / 44100`.
    pub fn blocks(&self) -> u64 {
        self.engine.blocks
    }

    /// [`Core::process_with`] for a host that reports no transport and sends no MIDI.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], values: &[i32; COUNT]) {
        self.process_with(l, r, values, &HostTransport::default(), &[]);
    }

    /// Fills `l` and `r` (the same length) with the next host frames; `values` are the
    /// parameters' values for this call, `transport` the host's transport at its first frame
    /// and `events` its MIDI messages, by frame (a frame past the call is its last). A call of
    /// no frames takes nothing: its changes are seen at the next call's first frame, where they
    /// belong.
    pub fn process_with(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        values: &[i32; COUNT],
        transport: &HostTransport,
        events: &[HostEvent],
    ) {
        self.process_aux(
            l,
            r,
            &mut [const { None }; AUX_OUTPUTS],
            values,
            transport,
            events,
        );
    }

    /// [`Core::process_with`], and the aux outputs `aux` (task-256, task-300): each bus the
    /// host gave a buffer for gets its tap over the same frames as `l` and `r`, at the same
    /// latency; a `None` bus is skipped. `l` and `r` do not depend on `aux` (they do on the
    /// routing, [`crate::instance::OrbParams::set_routing`], outside the preview). The blocks
    /// of the preview give every bus 0 (task-358).
    pub fn process_aux(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        aux: &mut AuxOut,
        values: &[i32; COUNT],
        transport: &HostTransport,
        events: &[HostEvent],
    ) {
        let n = l.len().min(r.len());
        // a bus shorter than the call (a host's error) is skipped too
        for a in aux.iter_mut() {
            if a.as_ref()
                .is_some_and(|[al, ar]| al.len() < n || ar.len() < n)
            {
                *a = None;
            }
        }
        if n == 0 {
            return;
        }
        self.engine.record(self.frames, *transport);
        // the changes reach the blocks at or after their frame, never one before it (see the
        // module doc)
        self.render_before(self.frames);
        self.apply(values);
        let mut done = 0;
        for e in events {
            let t = (e.frame as usize).min(n - 1);
            if t > done {
                self.produce(&mut l[done..t], &mut r[done..t], aux, done);
                done = t;
            }
            self.render_before(self.frames + t as u64);
            self.engine.message(&e.message);
        }
        self.produce(&mut l[done..n], &mut r[done..n], aux, done);
        self.frames += n as u64;
    }

    /// Applies the parameter values that changed since the last call; during the preview they
    /// are only kept, for its end.
    fn apply(&mut self, values: &[i32; COUNT]) {
        let preview = self.engine.previewing();
        for (i, &v) in values.iter().enumerate() {
            if v == self.engine.host[i] {
                continue;
            }
            self.engine.host[i] = v;
            if !preview {
                self.engine.apply_one(i, v);
            }
        }
    }

    /// Whether the last block played the preview.
    pub fn previewing(&self) -> bool {
        self.engine.preview
    }

    /// Renders, ahead of their time, the engine blocks whose first frame plays before host frame
    /// `host` after the host's latency compensation, so that an event at `host` reaches only the
    /// blocks at or after it (task-226). At 44.1 kHz block `m` plays from host frame
    /// `64m + 64`, `64m` compensated: the blocks with `64m < host`.
    fn render_before(&mut self, host: u64) {
        match &mut self.out {
            Out::Direct {
                ring,
                taps,
                front,
                queued,
                ..
            } => {
                while self.engine.blocks * (BLOCK as u64) < host {
                    // at most the playing block and one more (`host` is the next frame to play)
                    assert!(*queued + 1 < AHEAD, "the blocks ahead fit");
                    let slot = (*front + 1 + *queued) % AHEAD;
                    let b = self.engine.next_block();
                    ring[slot].copy_from_slice(b.main);
                    taps[slot].copy_from_slice(b.taps);
                    *queued += 1;
                }
            }
            Out::Resampled(rs) => rs.render_before(host, &mut self.engine),
        }
    }

    /// Fills `l` and `r`, and frames `at..at + l.len()` of the buses of `aux`.
    fn produce(&mut self, l: &mut [f32], r: &mut [f32], aux: &mut AuxOut, at: usize) {
        match &mut self.out {
            Out::Direct {
                ring,
                taps,
                front,
                queued,
                pos,
            } => {
                for (k, (ol, or)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
                    if *pos == BLOCK {
                        if *queued == 0 {
                            let slot = (*front + 1) % AHEAD;
                            let b = self.engine.next_block();
                            ring[slot].copy_from_slice(b.main);
                            taps[slot].copy_from_slice(b.taps);
                            *queued = 1;
                        }
                        *front = (*front + 1) % AHEAD;
                        *queued -= 1;
                        *pos = 0;
                    }
                    let block = &ring[*front];
                    // exact: an int16 over 32768
                    *ol = block[2 * *pos] as f32 / 32768.0;
                    *or = block[2 * *pos + 1] as f32 / 32768.0;
                    let t = &taps[*front][TAP_WIDTH * *pos..TAP_WIDTH * (*pos + 1)];
                    for (c, a) in aux.iter_mut().enumerate() {
                        if let Some([al, ar]) = a {
                            // the mono tap on both sides; a device's with its echoes (task-364)
                            al[at + k] = side(t, c, 0);
                            ar[at + k] = side(t, c, 1);
                        }
                    }
                    *pos += 1;
                }
            }
            Out::Resampled(rs) => rs.fill(l, r, aux, at, &mut self.engine),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HostClock;

    /// The host's own position at host frame `f`, rolling from beat `b` at frame `s`.
    fn host(s: u64, b: f64, bpm: f64, rate: u32, f: u64) -> f64 {
        b + (f - s) as f64 * bpm / 60.0 / rate as f64
    }

    /// The extrapolation from one call: `p` at frame `s`, the beat at `h`.
    fn from(s: u64, p: f64, bpm: f64, rate: u32, h: f64) -> f64 {
        p + (h - s as f64) * bpm / 60.0 / rate as f64
    }

    /// task-263: block 1323 at 48 kHz (host frame 92160) at 125 BPM is bar 2's tick, 768,
    /// whatever the calls; extrapolated from the call in force (here the last call that starts
    /// before the block's frame: a block renders ahead, in an earlier call) it was not.
    #[test]
    fn the_block_tick_does_not_depend_on_the_calls() {
        let (rate, bpm, h) = (48_000, 125.0, 92_160.0);
        let mut by_call = Vec::new();
        for buf in [128u64, 256, 512, 1024, 2048] {
            let mut c = HostClock::default();
            let mut start = 0;
            let mut tick = None;
            while (start as f64) < h {
                let p = host(0, 0.0, bpm, rate, start);
                let t = c.beats(start, p, bpm, rate, h) * 192.0;
                if (start + buf) as f64 >= h {
                    tick = Some(t);
                    by_call.push(from(start, p, bpm, rate, h) * 192.0);
                }
                start += buf;
            }
            assert_eq!(tick, Some(768.0), "calls of {buf}");
        }
        // the old extrapolation, from the call in force, landed on either side
        assert!(by_call.contains(&768.0), "{by_call:?}");
        assert!(by_call.contains(&767.9999999999999), "{by_call:?}");
    }

    /// The first call of a run is its own anchor (the old value, bit for bit); a seek, a tempo
    /// change and a stop start a new run.
    #[test]
    fn a_jump_a_tempo_change_or_a_stop_reanchors() {
        let rate = 44_100;
        let mut c = HostClock::default();
        let (p, h) = (3.3, 1000.5);
        assert_eq!(
            c.beats(500, p, 120.0, rate, h),
            from(500, p, 120.0, rate, h)
        );
        // the run goes on: the anchor's extrapolation, not the call's
        let q = host(500, p, 120.0, rate, 900);
        assert_eq!(
            c.beats(900, q, 120.0, rate, h),
            from(500, p, 120.0, rate, h)
        );
        // a seek by a hundredth of a frame is a new anchor
        let s = q + 0.01 * 120.0 / 60.0 / rate as f64;
        assert_eq!(
            c.beats(900, s, 120.0, rate, h),
            from(900, s, 120.0, rate, h)
        );
        // a tempo change at the same position
        let a = host(900, s, 120.0, rate, 1000);
        assert_eq!(
            c.beats(1000, a, 130.0, rate, 1200.0),
            from(1000, a, 130.0, rate, 1200.0)
        );
        // a stop ends the run: the next start is its own anchor
        c.reset();
        let b = host(1000, a, 130.0, rate, 5000);
        assert_eq!(
            c.beats(5000, b, 130.0, rate, 5100.0),
            from(5000, b, 130.0, rate, 5100.0)
        );
    }
}
