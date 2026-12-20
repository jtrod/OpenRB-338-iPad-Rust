# MIDI in ReBirth 2.01 and in orb

MIDI came into scope on 2026-11-13 (milestone m-7). This is the general MIDI document: the
original's MIDI input, its settings, and what orb does with them. Tasks extend it: task-182 (this
document and the Standard Mapping), task-183 (notes played live: the original has none, section
4), task-184 (MIDI clock), task-373 (the standalone app's input port, its window and the MIDI
LED, section 6), task-188 (Quick Mapping, recording by MIDI), task-199 (the plugin's own note
mapping, section 5).

**The mapping itself** (which CC and which note moves which control, with the addresses and the
differences from the manual) is `docs/standard_midi_mapping.md`; this document does not repeat it.

Sources: the manual (`rebirth_2.01_manual.pdf`, "Remote MIDI Control", printed pages 127-134;
"Synchronization", pp. 113-125; Appendix C, pp. 195-204) and a read-only headless copy of
`Rebirth.exe.i64` (2026-11-15). Marks: [C] read in the disassembly, [G] guessed.

## 1. The original's MIDI input

- **One input port, receive only** (manual p. 134). The input is a `CReBirthMIDIInputParser`
  (vtable 0x4BA624) opened on the port the preferences name (`sub_4092C0`; the port list
  `sub_4A2432`, matched by name at start, 0x40E0E5) [C]. ReBirth sends no MIDI (p. 127).
- **The callback** `sub_408FD4(time_ms, status, d1, d2)` (the parser's slot 1) [C]:
  1. when Sync to MIDI Clock is on (`sub_409FD0`), passes every message to the DLL's sync handler
     `dword_4DA5D4` with `time * 1000` (0x40901B; task-184);
  2. when Remote MIDI Control is on (`sub_409855`), the channel matches the preferences' and the
     type is note off, note on or control change (0x409071..0x4090A6), it maps the message through
     the Quick Mapping table when Quick Mapping is chosen (`sub_409531`, `sub_410F74`; task-188),
     queues it in a ring of 512 16-byte records (`+0x538`, write index `+0x2538`, 0x409104), and
     stores the first data byte at `+0x532` (0x40913D; [G] the controller number the Quick
     Mapping dialog's Learn field shows, task-188), then calls `sub_47FE66` (not read).

  Before both, every message stamps the time of the MIDI LED (`sub_4091E5` at 0x408FF5;
  section 6.1) [C].
- **The dispatch.** The playing song's window drains the ring at idle time, up to 100 messages
  per call (`sub_42AC5D` → `sub_42EAAF`; `docs/standard_midi_mapping.md` section 1) [C]. A MIDI
  change so takes effect like a mouse change: the panel's message, then the next engine call that
  drains the message queue (`docs/export_state.md` 2.3). Its time inside the stream is not kept.
- **The panel follows.** Every handler stores the value in its view and redraws (`sub_42590B`),
  so "the controls move on the screen when they receive MIDI messages" (p. 132) [C].
- **Recording.** The handlers send the panel's own messages, which call the DLL's record hook,
  so in song mode with record on a MIDI move is recorded like a mouse move (p. 133;
  `docs/initial_investigation.md` 5.3) [C: the messages; G: not observed].

## 2. The original's MIDI settings (Preferences, "MIDI" section; manual p. 128)

| Setting | Where | Default |
|---|---|---|
| MIDI Input (port) | name at `+0x18C` of the stored preferences; `sub_4092C0` | the first port that opens (0x40E16F..0x40E1C3) [C] |
| Sync to MIDI Clock | Options menu and the dialog; `sub_4094FA` | [G] off |
| Remote MIDI Control on/off | `+0x530` (`sub_40983C` / `sub_409855`) | [G] off (`sub_41C210` 0x41C293) |
| Channel 1..16 (stored 0..15) | `sub_409869` sets, `sub_409882` reads; the dialog's popup (0x41EBA9) | [G] channel 1 (0x41C2B8) |
| Standard / Quick Mapping | `+0x528`: 40 Standard, 41 Quick (`sub_40964B`, `sub_409545`) | Standard (0x41C29D) [G: the field shift below] |
| Quick Mapping table | `PERSISTENT_QUICK_MIDI_MAP` (vtable 0x4BA634): 20 controller numbers and 20 functions (`sub_410808`) | task-188 |
| Keyboard mode | Options menu (Program Synth / Select Patterns from Keyboard); `+0x4F8` | Select Patterns, mode 11 (0x41C272) [C] |

The defaults are the preference constructor's (`sub_41C210`); the loader (`sub_40DEF2`) reads
the MIDI fields 44 bytes lower in the stored layout than the constructor writes them (remote at
`+0x22C` against `+0x258`, mapping `+0x230` against `+0x25C`, channel `+0x270` against
`+0x29C`), while the keyboard mode is at `+0x214` in both; the two layouts were not reconciled, so
the defaults of the three shifted fields are [G]. On the test machine the MIDI section is greyed
(no port: `docs/test_machine.md` section 5).

## 3. What orb does (task-182)

- **The layer.** `crates/orb-player/src/midi.rs`: a MIDI byte parser (`Parser`: running status,
  real-time bytes inside messages, system exclusive skipped, stray data bytes dropped) and the
  Standard Mapping (`StandardMapping`), which turns timed MIDI bytes into timed `Action`s, each
  with the player's `Command` (`Action::command`) or a view change (the shown bank, the focus,
  the selected drum instrument, the keyboard mode). It does not know where the bytes come from:
  the VST3 plugin feeds it the host's events with their sample offsets, the standalone app a
  MIDI port (task-373, section 6). Which 64-frame block applies an action is the caller's choice (the plugin: the first
  block that starts at or after its time, never an earlier one, task-227); the layer only
  keeps the time.
- **The state.** The toggles read a `State` (the mixer's switches, the effects' on switches, the
  sections' on switches and patterns, the transport) that the caller refreshes from the player's
  snapshot (`StandardMapping::follow`); the layer updates it with each action it gives, so two
  toggles in a row work before the engine has run.
- **The panel.** `orb_ui::link::Link::send` sends the commands as the panel's own, and the panel
  shows the new values from the snapshot (`Link::follow`), as for a mouse change
  (`crates/orb-ui/tests/midi.rs`).
- **Settings.** One channel (`StandardMapping::channel`, default channel 1), the keyboard mode
  (`StandardMapping::mode`, default Select Patterns); no menu item, setting, port, LED or Quick
  Mapping (task-188). No Remote MIDI Control on/off: the original's is off by default [G]
  (section 2), orb's layer acts whenever a source feeds it (a deliberate difference; the plugin
  and the standalone app's input, section 6, decide when to feed it). The layer's default channel is 1; the plugin
  (`docs/plugin.md` section 8) feeds it only when its own Standard Mapping setting is on (off by
  default) and sets the channel to 16 by default, since channels 1..4 are the plugin's device
  channels (303-1, 303-2, 808, 909).
- **Program Synth notes** (step programming; `docs/standard_midi_mapping.md` section 7,
  task-189): panel actions (`Action::Synth`, `Action::DrumStep`, `Action::Instrument`,
  `Action::Flam`) for the section the layer's focus names; the standalone app applies them to
  its panel (section 6.2), the plugin drops them (`docs/plugin.md` section 8).
- **Differences from the original**: `docs/standard_midi_mapping.md` section 10.

## 4. Live play: notes that sound a device (task-183)

**The original plays no device from MIDI notes**: not the two 303s, not the 808, not the 909.
A note on the remote channel is always a panel function of the Standard Mapping (pattern
selection, step programming, switches; `docs/standard_midi_mapping.md` sections 4..7), and a
note on another channel is dropped (section 1). The manual says so: "you can not play the sounds
in ReBirth RB-338 via MIDI. It would feel just awful." ("About Latency", printed page 183). The
DLL facts below were read in a read-only headless copy of `ReBirth.dll.i64` (2026-11-15); the
exe's note dispatch is task-182's reading of `Rebirth.exe.i64` (`docs/standard_midi_mapping.md`),
not re-read here.

### 4.1 The evidence

- **The 303's voice has one caller** [C]. Its note-on `0x10023CD4` is called only by the step
  function `0x100253A0` (at 0x10025589), its note-off `0x10023C74` only by the step function
  (0x10025442, 0x10025499, 0x1002556B) and by slot 6 (0x1002563D, stop). Nothing outside the
  sequencer starts or ends a 303 note.
- **The exe's MIDI input** sends notes to `sub_42EAAF` only (section 1), whose every case is a
  Standard Mapping function (task-182; `docs/standard_midi_mapping.md`). None reaches a voice.
- **The drums have no MIDI handler** [C]. The device vtable's slot 12 (offset 0x30, the slot of
  `sub_100261F0`, 4.2) is `nullsub_4` (0x10010380, `retn 0Ch`) in every device class but the
  303: 24 vtable references, among them the 808's at 0x10034184 and the 909's at 0x100342C4.
- **The only MIDI status test in the DLL** is in `sub_100261F0` (0x1002621C `cmp edx, 90h`,
  0x10026228 `cmp edx, 0B0h`); a search of `.text` for compares with 0x80, 0x90, 0xB0 and
  0xF0..0xFF finds no other MIDI one.

### 4.2 `sub_100261F0`: a copy of the 303's remote control, apparently unreachable

`docs/initial_investigation.md` 5.3 called `sub_100261F0` "the 303's MIDI input". It is slot 12
of the `CTB303Device` vtable (base 0x10033FD4, the entry at 0x10034004, between setParam
0x10026180 and the panel update 0x10026700), `(msg*, on, programMode)`, `retn 0Ch`; it reads the
status at `msg+8`, the data bytes at `+0xC` and `+0xD`. It plays nothing: it is the 303's part of
the Standard Mapping, done on the device's own bytes (`dev` = `sub_10010350`, 1 or 2):

- **0xB0**: CC `7*dev + 16 + k` (23..29, 30..36): k = 0 the waveform, `v >= 64` (0x100262B9);
  k = 1..6 tune, cutoff, reso, env mod, decay, accent, raw. Each stores the live byte
  (`+0xC7E..+0xC84`), sets its changed flag (`+0xC88` + controller) and calls the record hook
  `sub_10012BC0(dev, ctrl, v)`. The same as the exe's `sub_4405B5`.
- **0x90, programMode 0**: note `13*dev - 1 + k` (12..24, 25..37): k = 0 toggles the enable
  `+0xC7C` (`setz`, 0x100264DD) and records controller 0; k = 1..4 set the shown bank `+0xC86`;
  k = 5..12 set the pattern `8*bank + k - 5` (`+0xC7D`, 0x1002654B) and record controller 1. The
  `on` argument is not tested here.
- **0x90, programMode set, on**: edits the step under the cursor `+0xC87` of the live pattern
  (`+0x3C + 98*pattern + 2 + 6*step`): notes 12..24 set the pitch `n - 12` (0x100265D3); 25 toggles
  octave down, 26 octave up, 27 accent, 28 slide, 29 the rest flag; 30 moves the cursor back
  (0 wraps to 15, 0x1002669E), 31 forward (15 wraps to 0, 0x100266B8); 32 does nothing (the jump
  table 0x10153D38 sends it to the default).
- **0x80** is never tested: a note-off does nothing. No velocity byte is read.

What it does (the list above) is [C], read in the disassembly.

**It seems to have no caller** [G]. What was checked: IDA's cross-references to 0x100261F0 are
only the vtable entry (data, 0x10034004); the DLL's virtual calls load the slot into a register
and call it (`mov reg, [reg+N]` / `call reg`), and none of the 57 `+30h]` operands in `.text` is
such a load of slot 12. Not ruled out: a dispatch that reaches the slot by an indexed, `add` or
`lea` address. Whether it is called or not, it plays nothing, and the "no live play" conclusion
rests on the voice's callers (4.1), which are [C]. In 2.01 the exe does all of this itself
(`docs/standard_midi_mapping.md`). [G] A leftover of an earlier DLL-side remote control: its note
31 steps forward, as the manual's "G0 31 Step" (p. 202), where the exe's presses Back (OB-25).

### 4.3 What orb does

orb follows the original: its MIDI layer (`crates/orb-player/src/midi.rs`) gives no action that
sounds a device, on any channel, in either keyboard mode (tested there). Live play as the plugin
would use it (pitch = note, accent = velocity, slide = overlapping notes, the conventions of the
303 clones) is not in the original, so adding it is a decision: task-194 (Decide), implemented
by task-195 if chosen. `sub_100261F0` is not modelled: no caller of it was found ([G], 4.2), and the Standard
Mapping already does what it does (task-182; its step editing is task-189's, following the
exe).

**Differences from the manual**: none on this point (p. 183 and the binary agree).

## 5. The plugin's note mapping (task-185, task-199)

orb's own mapping of MIDI notes for the VST3 plugin (`docs/plugin.md`), decided in task-185
(2026-11-15/16; channels changed on 2026-11-16, task-207). It is not the original's: the
original plays no device from notes (section 4), and its Standard Mapping
(`docs/standard_midi_mapping.md`) stays as it is, on a channel of its own. Four features use
this mapping: Latch Pattern Mode's pattern selection (task-198), Gate Pattern Mode's gates
(task-218), note mode's live play (task-200) and the pattern drag-out (task-203). The engine facts below carry the DLL's addresses; [C] means read
in the disassembly of a read-only headless copy of `ReBirth.dll.i64` (2026-11-16), and the engine
code named matches the corpus byte for byte.

### 5.1 Channels

| MIDI channel (1-based) | Device |
|---|---|
| 1 | 303-1 |
| 2 | 303-2 |
| 3 | TR-808 |
| 4 | TR-909 |

The same channels serve both modes and the drag-out. Channels 5..16 carry no device. The
Standard Mapping is off by default in the plugin; turned on, it listens on one channel outside
1..4, 16 by default, and a device channel is refused for it (task-207, which replaced the
earlier 2..5 layout; `docs/plugin.md` 5 and 8.2). A keyboard on its default channel 1 plays
303-1 without setup.

### 5.2 Latch Pattern Mode: pattern selection

Notes 0..31 on a device's channel select that device's pattern n + 1, i.e. banks A-D x patterns
1..8 (note 0 = A1, 7 = A8, 8 = B1, 31 = D8). Latched: the pattern changes at once and stays until
the next note on that channel (or a panel change; the last write wins). A note-off, a velocity-0
note-on and notes 32..127 do nothing. `docs/plugin.md` 8.2 has how it reaches the engine.

Pattern mode is a setting of the plugin's state since task-217 (no longer the host parameter
`g1`), named Latch Pattern Mode since task-218: orb plays the patterns only while the host
plays. With the host stopped there is no sound, and a pattern-select note only changes the
section's selected pattern (the panel shows it; the host's start plays it). Stopping from MIDI
is the host's transport stop; there is no stop note.

### 5.2.1 Gate Pattern Mode: a pattern while its note is held (task-218)

The same notes 0..31 on the same channels, as gates (the user's design of 2026-11-16,
`docs/plugin.md` section 11):

- A section sounds only while a note 0..31 on its channel is held, and then plays pattern
  n + 1. The note-on starts it at once (at the first of the plugin's 64-frame blocks at or
  after the event, task-227), the note-off stops it at once, with no bar-line wait (a linear
  fade over that one block, 1.45 ms, task-222); a gap between notes is silence.
- With the host playing the pattern plays from the step at the host's position, in step with
  the song, and follows the host's loops and seeks. The step at the position plays at once,
  except for a note within 5 ms (at most a quarter step) before the next step boundary, which
  takes that step, on time: a clip note on the grid lands on its own step.
- With the host stopped a held note plays its pattern from step 1, free-running at the host's
  tempo (the song's when the host reports none): live triggering from a keyboard. A second
  section's note joins the running one in step; step 1 again only when nothing plays.
- Several notes held on one channel: the last note-on wins; releasing it falls back to the most
  recent note still held, or stops the section. The four channels gate independently.
- A velocity-0 note-on is a note-off; notes 32..127 do nothing.
- Notes change no parameter: the section's On/off switch stays the user's mute (a section
  sounds only when it is on and its gate is open), and the pattern parameter only changes
  what the panel shows. The panel shows the held note's pattern and keeps the last one after
  the note-off.
- The Standard Mapping's pattern notes (on the remote channel) only select, in both pattern
  modes: they open no gate.

**The preview** (the panel's Play, task-217, `docs/plugin.md` 4.2) ignores every host MIDI
message on every channel (pattern selects, note-mode notes, the Standard Mapping) while it runs;
the MIDI LED still blinks.

### 5.3 The 303 in note mode

Implemented by task-200 (`docs/plugin.md` section 9: the held notes, the release, what the
section's On/off does). In note mode orb's song is stopped and notes play the devices whatever
the host's transport does (task-217: the no-sound-while-stopped rule is pattern mode's only).

**Pitch = note.** The MIDI note of ReBirth's C at the Tune knob's center is **36** (C2 in the
convention where middle C, 60, is C4), and ReBirth's tuning is **concert pitch**: A4 = 440 Hz,
equal temperament, exact to the f32 rounding of the pitch table (about 1e-4 cent). The
derivation [C]:

- The note-on 0x10023CD4 sets the pitch target at 0x10023E61..0x10023EBF:
  `target = ((tuneTab[tune >> 2] << 6) + ((i16)(note + 12*up - 12*down) << 6) + 0xC00) << 4`,
  `tuneTab` = `word_10033F90` (bytes read: -12, -12, -11..-1, 0 x6, 1..12, 12), tune the live
  byte `+0xC7E`. Without a slide the gliding pitch `+0xCB4` takes the target at once.
- The audio (2.0 sound `sub_100248C4`, 0x100248EB..0x1002499E; Vintage 0x10023F9F) glides
  `p = (11*p + target) / 12` (`lea`, `add`, unsigned `div` by 12) and loads the phase increment
  `flt_10125364[p >> 4]`: index `i = 64*(tuneTab + semitones) + 3072`, 64 steps a semitone. No
  bound is checked.
- The pitch table (6144 f32, ctor `sub_10023920`; `docs/initial_investigation.md` 6.1) is
  `tab[i] = f32(2^(i/768) * k)` with `k = (2^(3/12)*110/44100) / 2^4`. The oscillator's phase
  runs from -1 to 1 and wraps once per sample (`crates/orb-engine/src/tb303.rs`, `Voice::sample`),
  so the frequency is `tab[i] * 22050` = `65.406 Hz * 2^((i - 3072)/768)`. Index 3072 is
  `55 * 2^(3/12)` = 65.406 Hz, the C two octaves below middle C when A is 440 Hz.
- Pattern note 0 is C (the 303's pitch keys C..C' are notes 0..12, `docs/ui_spec.md`), and the
  Tune knob gives 0 semitones over 52..75 (`tune >> 2` = 13..18), so its center 64 is untransposed.

So note mode plays MIDI note `m` as `semitones = m - 36`, with the Tune knob's semitones added as
the original adds them; `target = (64*(tuneTab[tune >> 2] + m - 36) + 3072) * 16`. The tune is
read at the note-on only (0x10023E88), as in the original: turning the knob does not bend a held
note.

**Range.** The table covers `tuneTab + m - 36` from -48 to 47 (index 0..6080 of 0..6143); a
higher or lower note reads past the table (the next bytes are the filter table at 0x1012B364),
so note mode must not play it.

| | MIDI notes | Frequencies |
|---|---|---|
| The table, Tune at center | 0..83 (B5) | 8.18 Hz .. 987.8 Hz (index 768..6080) |
| The table, any Tune setting | 0..71 always; up to 95 with Tune at -12 | |
| A pattern step (notes 0..12, Up, Down), Tune at center | 24..60 | 32.7 .. 261.6 Hz |
| A pattern step, Tune -12..+12 | 12..72 | 16.4 .. 523.3 Hz |

Recommended note-mode range: every MIDI note whose index is in the table (`-48 <= tuneTab + m -
36 <= 47`); other notes are ignored. All of it is computed sensibly: the saw and the square are
not band-limited, so even the subsonic fundamentals below MIDI 12 (16 Hz) sound, as a click
train; the DC blocker (`o = (y - y1) + o*0.985853374` per sample, `flt_10153BD0`) is a one-pole
high-pass at about 100 Hz, so fundamentals below about MIDI 43 are already weaker in the
original's own range. The top note, 988 Hz, aliases little (its increment is 0.045 phase units a
sample, 0.022 of the 2-wide span).

**Glide.** A slide rising in pitch ends up to 11 units of `p` short of the target: `(11p + t)/12`
truncates to `p` once `t - p < 12`, so the index stays one below (1/64 semitone, 1.56 cents flat)
until the next note. A falling slide reaches the target exactly. Note mode inherits this by using
the same glide ([Q-5](original_bugs.md)).

**Velocity, overlap.** Accent = velocity >= 100 (a fixed threshold; a setting later). A note
that overlaps the held one slides to it (no new attack; the glide above); an overlapping note of
the same pitch is a tie; last-note priority, legato. Velocity changes nothing else.

### 5.4 The drums (General MIDI notes)

| Note | 808 | 909 |
|---|---|---|
| 36 | BD | BD |
| 37 | RS (the rim shot of the RS/CL slot) | RS |
| 38 | SD | SD |
| 39 | CP (the clap of the CP/MA slot) | CP |
| 42 | CH | CH |
| 46 | OH | OH |
| 43, 47, 50 | LT, MT, HT (tom of the LT/LC, MT/MC, HT/HC slot) | LT, MT, HT |
| 64, 63, 62 | the 808's low, mid, high conga (LC, MC, HC; orb's labels: GM names 64 low conga, 63 open high conga, 62 mute high conga) | - |
| 75 | claves (CL) | - |
| 70 | maracas (MA) | - |
| 56 | cowbell (CB) | - |
| 49 | cymbal (CY) | crash (CC) |
| 51 | - | ride (RC) |

A note on a shared 808 slot plays the voice it names for that hit only; the slot's switch
parameter (controllers 11, 14, 17, 19, 21) is not changed and governs pattern mode. The slot has
one voice, so its two sounds cannot sound at once. Notes not in the table do nothing. A note-off
does nothing (the drum voices run their own decay).

**909 flam: by velocity, no note of its own** (task-245, decided in task-246). A note in one of
the flam slices of the velocity bands (5.5) plays the hit and its flam; two notes in quick
succession play as two hits.

The drums' note mode is implemented by task-200 (`docs/plugin.md` section 9.2; the sounding
mask for the note-mode lights in 9.3).

### 5.5 Accent and velocity

The engine facts, the same in `crates/orb-engine/src/tr808.rs` and `tr909.rs`; the accent and
gain formulas and the 909 snare are [C] in the disassembly, which instruments the 808's accent
scales is from the engine code:

- **808** (step 0x10027821..0x10027848): `accent = f32((AC*knob) * 0.03125f + 1.0)` at
  `+0x190C` (`flt_10153F48`, `dbl_10153F40`), AC the step's 0/1 AC byte, knob the Accent knob
  (live byte 2, default 40). Every instrument's level is multiplied by it (`level`, `snare` g1,
  `tom`); the snare's snappy level g2 is not.
- **909** (step 0x1002ACAF..0x1002ACD1): the same accent at `+0x1918` (`flt_10154368` = 0.03125,
  `dbl_10154348` = 1.0), with the AC byte the panel writes: **2**, not 1 (`CTR909PatternView`'s
  AC row stores 2, `docs/ui_spec.md`; the shipped songs hold 0 or 2), so the factor is
  `1 + knob/16`. Then each instrument's gain `+0x191C` is `f32(accent * 0.8)` for step value 1
  or 3 (0x1002B011, `dbl_10154358` = 0x3FE999999999999A) and `f32(accent * 2.0)` for 2 or 4
  (0x1002AD02, `dbl_10154360`), and multiplies the instrument's level. The snare's snappy level
  is not scaled by it (`sub_1002DC54`: g2 = `snappy * flt_10154648` at 0x1002DC77, g1 times
  `+0x191C` at 0x1002DCDB). Knob default 32.

**808 in note mode:** velocity 1..99 = normal (x1), 100..127 = AC (x`(1 + knob/32)`, AC = 1 as
the 808's row). AC is louder for any knob above 0 and equal at 0.

**909 in note mode:** four bands, the hit's gain relative to the level (k = the Accent knob,
AC = 2 as the panel's row). Each band has a flam slice at its bottom (task-245, decided in
task-246): 1..7, 48..55, 96..99 and 112..115 play the band's hit and its flam, as step values
3 (low + flam) and 4 (high + flam) do (`tr909::velocity_band`).

| Velocity | Step | Gain | k = 0 | k = 16 | k = 24 | k = 32 (default) | k = 127 |
|---|---|---|---|---|---|---|---|
| 1..47 (flam 1..7) | low (value 1; 3) | 0.8 | 0.8 | 0.8 | 0.8 | 0.8 | 0.8 |
| 48..95 (flam 48..55) | high (value 2; 4) | 2.0 | 2.0 | 2.0 | 2.0 | 2.0 | 2.0 |
| 96..111 (flam 96..99) | low + AC | 0.8 (1 + k/16) | 0.8 | 1.6 | 2.0 | 2.4 | 7.15 |
| 112..127 (flam 112..115) | high + AC | 2.0 (1 + k/16) | 2.0 | 4.0 | 5.0 | 6.0 | 17.875 |

**The flam slices.** They are at the bottom of each band, so the four velocities the drag-out
wrote before (40, 80, 104, 127) keep their meaning and a hard hit within a band never flams.
Velocity 0 is the note-off, not the bottom of the 1..7 slice: `Engine::live_note` sends a
velocity-0 note-on to the note-off, and `Tr909::key_on` ignores velocity 0 as well, so it
neither plays nor arms a flam (task-245's review).
A note in a flam slice plays its hit at the band's gain, then the flam as the step function's
flam pass does (0x1002AAC0; `docs/initial_investigation.md` 5 [C]): the first block after the
note sets the flam's tick, `tick + (Flam * tempo) / 700000 + 1` in 32-bit integers
(0x1002ABBC) with the Flam knob and the tempo of that block, and the first block whose tick is
past it (signed) retriggers the instrument at `f32(accent * 1.5)` (0x1002B320,
`dbl_10154350`), its accent recomputed from the note's AC byte, before the block's audio. The
tick is the note-mode clock's (`docs/plugin.md` 9.5): at knob 54 and 120 BPM the retrigger is
11 ticks (28.6 ms) after the note's block. The flam is per instrument: a later note of the same
instrument in a plain band forgets it (as a new step disarms the step's flam), one in a flam
slice re-arms it, and Stop, a reset or Play (slots 3 and 6) forget every one. Notes of one step
fire in one block, columns 11 down to 1 as the flam pass. Without the note-mode clock (the song
stopped and the clock off: not the plugin's note mode) the tick does not move and a flam never
fires. The slice edges are a first choice, to be tuned by ear like the bands.

**The loudness order.** Low < high and low + AC < high + AC always; low + AC is at least low
and high + AC at least high (equal at k = 0). The bands rise with velocity (low < high < low +
AC < high + AC) only when `0.8 (1 + k/16) > 2.0`, i.e. **from Accent knob 25 up** (at 24 low +
AC equals high: `f32(2.5 * 0.8)` = 2.0); the default 32 is inside it. Below 25 the 96..111 band is
quieter than the 48..95 band. (task-185 wrote "from 16 up", which holds for neither AC value;
with AC = 1, as an 808-style row or a hand-made file could hold, the order would hold from 49 up.
The band edges are task-185's, to be tuned by ear.)

### 5.6 Export velocities (the pattern drag-out, task-203)

The clip writes fixed velocities that fall in the bands above, so it plays back in note mode as
the pattern sounds:

| Device | Case | Velocity |
|---|---|---|
| 303 | normal / accent | 80 / 127 |
| 808 | step without / with AC (every instrument of the step) | 80 / 127 |
| 909 | value 1 (low), value 2 (high) | 40, 80 |
| 909 | value 1 + AC, value 2 + AC | 104, 127 |
| 909 | value 3 (low + flam), value 4 (high + flam) | 4, 52 |
| 909 | value 3 + AC, value 4 + AC | 98, 114 |

80 stays below any accent threshold above 80 and 127 above any threshold, should the threshold
become a setting. A 909 AC byte other than 0 counts as AC (a value of 1 from a hand-made file
plays back as 2: louder). The 909's flam pass retriggers every step value above 2 at accent x1.5
(0x1002B320; `docs/initial_investigation.md` 5, 7.2); the clip writes values 3 and 4 in the
flam slices (5.5, task-245), whose note plays the hit and the flam as the pattern does. A value
5..255 (a hand-made file: no step hit, the flam hit alone at x1.5) has no band and is exported
as value 2 (80 or 127), the band whose gain (x2.0) is nearest, at the step's start.
The AC row writes no note. The 808's shared slots (LT/LC, MT/MC, HT/HC, RS/CL, CP/MA) write the
note of the voice the slot's switch selects when the clip is made (the LT/LC slot: 43 when it
says tom, 64 when conga; RS/CL: 37 or 75; CP/MA: 39 or 70), as the pattern plays it. The 303's
note is `36 + note + 12*up - 12*down` (Tune is applied at playback, as in the pattern).

**The 303's notes follow its gate** (task-203; `crates/orb-plugin/src/clip.rs`, from the step
function 0x100253A0, the note-on 0x10023CD4 and the note-off 0x10023C74, all [C] through
`crates/orb-engine/src/tb303.rs`):
- A played step opens the gate at its start. The gate closes 24 ticks (half a step) later
  (`gate_off = v + 24`, 0x100254D3), unless the step slides: the note-off is skipped while the
  slide flag is set.
- A step after a sliding one is legato: no new attack, and the pitch glides. Its note starts
  at the step and overlaps the sounding note, which ends 12 ticks later.
- The same pitch is a tie, written as one long note to the tie's end (as the task asks: hosts
  correct or re-trigger overlapping notes of one pitch). The note takes the first step's
  velocity.
- A rest step after a slide is legato too, at the rest step's pitch and accent: a rest keeps
  the gate as it is and still sets the pitch and the accent. A rest after a closed gate writes
  no note.
- A slide out of the pattern's last step: in the original the slide flag carries over the
  loop, so step 0 of the next loop is legato (no new attack, the pitch glides from the last
  step's). The clip is one loop, so the last step's note ends with the clip, and a host looping
  the item plays step 0 with a new attack.

With these rules the clip played back in note mode is bit for bit the pattern for a pattern
without the cases below (the tests play both through two `Tb303`s, both sound models,
straight and shuffled). Three things the clip cannot carry, each pinned by a test
(`the_clip_cannot_carry_a_rest_or_a_ties_own_accent`), make the sound differ from that step on:
- A tie loses the second step's own accent (its note-on sets the accent anew).
- A played step after a rest that slid, with the gate closed: the original opens the gate
  without a new attack (no envelope restart, the note-on's `if !slide` test) and glides from
  the rest's pitch, which never sounded. Note mode attacks a note when nothing is held, so the
  clip's note attacks.
- A rest after a closed gate still runs the note-on: it sets the release tail's pitch at once
  and cuts short a glide that the step before began (`pitch = target` without the slide flag).
  For example, the falling slide from 51 to 29 had glided only to 54234 of its target 41984
  six blocks later. Note mode's tail glides on, and the oscillator's phase differs from then
  on.

**Shuffle is baked in** (decided in task-203). With the pattern's Shuffle on, the clip's times
are the engine's: the shuffled tick `96*(t/96) + max(0, t%96 - shuffle/6)` (0x1001F3D0,
`seq::shuffled`) moves the second 16th of each 8th `s = shuffle/6` ticks late (0..21 ticks at
shuffle 0..127, the panel's Shuffle knob when the clip is made), and every 303 gate closes `s`
ticks late. Note mode plays notes when they come and has no shuffle of its own, so a straight
clip would lose the groove. A host's own swing can still be applied to a pattern saved without
Shuffle.

## 6. The standalone app's MIDI input (task-373)

The user's design of 2026-12-04 (task-373; task-194 decided A: no live play). Quick Mapping,
recording by MIDI and the Standard Mapping's other settings are task-188; MIDI clock task-184.

### 6.1 The original's MIDI LED [C]

Read in a read-only headless copy of `Rebirth.exe.i64` (2026-12-04):
- **The stamp.** The input callback `sub_408FD4` calls `sub_4091E5` first (0x408FF5), before
  the sync test, the Remote MIDI Control test and the channel test (section 1). It stores
  `sub_48D5E6()` at `+0x504` of the MIDI object (0x4091F4; the object's ctor `sub_40D1D2` zeroes
  it, 0x40D28F). `sub_48D5E6` calls slot `+0x14` of `dword_4DFB34`, the WinMM table
  `sub_499090` fills with `GetProcAddress`: slot 5 is the name at 0x4D23C0, stored encoded
  (each byte plus the next; decoding from the end, `b[j] -= b[j + 1]`, gives `timeGetTime`;
  0x4D2360 gives `WinMM.dll`, 0x4D2370 `timeBeginPeriod`). So the stamp is in milliseconds, of
  every message the port delivers: any channel, any type, with Remote MIDI Control off too.
- **The test.** `sub_4091FE`: lit while `now > last` (0x409215, `jle`) and
  `now < last + 300` (0x409226 `add eax, 12Ch`, 0x40922E `jge`), signed compares: **300 ms**
  after the last message.
- **The LED.** Its one caller is the transport's poll `sub_42A058` (vtable entry 0x4BBF80), at
  0x42A6AE: lit, it sets the MIDI LED view (`+0x8C`) to frame 1 (0x42A6BC..0x42A6C7), else to
  frame 0 (0x42A6CE..0x42A6D9). Bitmap 12041's frames are off, green, red: **green**, never red.
  The Sync LED (`+0xB8`) after it takes `sub_40B4EF`'s value (0x42A6E5..0x42A6F9; task-184).
  The poll samples the time, so a lit LED goes dark at the first poll 300 ms on.

### 6.2 What orb does

- **The window.** Options > MIDI Input... (`crates/orb-ui/src/midi_window.rs`;
  `docs/ui_spec.md` section 18): **Device** ("Any", the default: every input, also those
  connected later; "None": MIDI input off, the original's Remote MIDI Control off; then each
  input by name) and **Channel** (1..16, default 1: the Standard Mapping's channel, the
  original's preference, section 2). The standalone app only, natively: a plugin's MIDI is the
  host's, and the web page has none (`docs/web.md` section 6).
- **Saved at once** in the settings file (`midi_input` = `any`, `none` or `device`,
  `midi_input_device`, `midi_channel`; `crates/orb-ui/src/settings.rs`) and restored at the
  start.
- **The ports** (`crates/orb-player/src/midi_in.rs`): midir (CoreMIDI on macOS, WinMM on
  Windows, ALSA on Linux). The inputs are listed again once a second: with Any a new input opens
  and a gone one closes, silently. **A named input that disappears** (or is missing at the start)
  switches the choice to Any, saved, with the status-line warning "MIDI input: NAME is not
  available; listening to any input". **An input that cannot be opened** gives "MIDI input: NAME
  cannot be opened: REASON" and is not tried again until it is unplugged and back or the choice
  changes. MIDI that cannot start ("MIDI support could not be initialized", e.g. no ALSA
  sequencer) is a warning too. Warnings are status-line notifications (`App::notify`), never a
  box, and nothing panics. An error while an input is open: none of the three systems reports
  one through midir; an input that stops working is seen when it leaves the list.
- **The path.** Each driver callback (on the driver's thread) queues the message in a lock-free
  ring of its own (`rtrb`, 1024 messages, dropped when full) and wakes the window (a repaint; the
  system real-time bytes, MIDI clock, at most every 50 ms). Each frame the UI drains the rings
  through the Standard Mapping (`StandardMapping::feed`, with the time in microseconds since the
  input started) and sends the commands through `Link::send`, the panel's own path to the
  player's command queue. The audio thread sees only the commands: as in the original, MIDI is
  applied at the UI's time (its idle dispatch, section 1), at the next engine call. The channel
  is the window's; the keyboard mode is Options > Program Synth / Select Patterns
  (`App::key_mode`), which notes 64, 95 and 96 set
  (`docs/standard_midi_mapping.md` section 6); the pattern notes use the bank the panel shows.
  The view actions go to the panel: the shown bank, the focus, the drum machines' selected
  instrument. The transport notes (Play, Stop, Record, locate) act, unlike the plugin's, whose
  transport is the host's. A change of the song (a knob, a switch, a pattern) marks the song
  modified, as a mouse change. **Program Synth** (task-189, `docs/standard_midi_mapping.md`
  section 7): the layer takes the panel's focus each frame (`StandardMapping::set_focus`); a
  303 note presses the panel's button (`Panel::midi_button`: a mouse down, the button shown
  pressed until the note-off, as a computer key holds it, `App::key_held`), a drum step note
  toggles the step of the panel's selected instrument (`Panel::toggle_drum_step`: the
  original's `v = (c == 0)`, no hi-hat clear), note 40 presses the 909's Flam button; their
  edits go to the engine as the mouse's do and mark the song modified.
- **The MIDI LED** lights green for 300 ms after any message of an open input (any channel,
  also one that maps to nothing), as 6.1: `orb_player::midi_in::led_lit` and `Panel::midi_until`
  (the panel asks for the repaint that turns it off). The classic skin draws 12041's frame 1 from
  its table's row (`transport.midi_led`, kind `led`, in `classic.tsv` and `classic_1x.tsv`), the
  modern skin the part `led_transport_on` over its dark LED (the plugin's lit part). One
  difference: the original's `now > last` leaves the LED dark within the millisecond of the
  message; orb lights it at once. The plugin's MIDI LED lights for 300 ms too, as the
  standalone's (`docs/plugin.md`, the editor).
- **The crate.** midir 0.11 (task-373's choice): the one maintained cross-platform input crate
  with CoreMIDI, WinMM and ALSA in one API, hot-plug by listing again, no system library beyond
  the ALSA one cpal already links on Linux, and the `windows` and `alsa` crates' versions the
  workspace already has. Its WinRT and JACK back ends are not enabled.
- **Help > Standard MIDI Mapping...** (the user's request in the review, 2026-12-04) shows the
  mapping with the listening channel, generated from the layer (`crates/orb-ui/src/midi_help.rs`,
  `docs/ui_spec.md` section 18); the standalone app's only.
- **Checked by hand** (macOS, 2026-12-04): the task's notes have the commands. The user's
  check: the window, the device choice and the mapping work with the test source in Select
  Patterns mode.

