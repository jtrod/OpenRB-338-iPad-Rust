# The Standard MIDI Mapping of ReBirth 2.01 (task-182)

The original's predefined remote-control mapping: which MIDI message moves which panel control.
The manual calls it **Standard Mapping** ("Remote MIDI Control", printed pages 127-134; the
tables of "Appendix C: Standard MIDI Mapping Tables", pages 195-204). Its other mode, **Quick
Mapping** (a user table of controller numbers), is task-188's; `docs/midi.md` is the original's
MIDI input as a whole (the input callback, the settings, the timing) and what orb does with it.

Read in a read-only headless copy of `Rebirth.exe.i64` (2026-11-15). Every address is the exe's.
Every entry was checked against the manual's tables; the disagreements are in section 9. orb
follows the binary, never the manual, and lists where it deliberately differs from the binary in
section 10. Marks: [C] read in the disassembly, [G] guessed or inferred.

orb: `crates/orb-player/src/midi.rs` (`StandardMapping`, `control_change`), tested in the module
and in `crates/orb-ui/tests/midi.rs`.

**The plugin's note mapping is a different one.** The VST3 plugin has orb's own note
mapping (devices on MIDI channels 1..4, pattern notes 0..31, the 303 played by pitch, General
MIDI drum notes, accent by velocity): `docs/midi.md` section 5. The two use different channels:
the device channels are 1..4, and the Standard Mapping, off by default in the plugin, listens on
one channel outside 1..4 (16 by default; task-207).

## 1. Channel, messages, dispatch [C]

- **One channel.** The input callback `sub_408FD4` (`CReBirthMIDIInputParser`, vtable 0x4BA624
  slot 1) keeps a message only when Remote MIDI Control is on (`sub_409855`: byte `+0x530` of the
  settings object), its channel `status & 0x0F` equals the preferences' channel (`sub_409882`,
  compared at 0x409071), and its type `status & 0xF0` is 0x80, 0x90 or 0xB0 (0x4090A6). The same
  channel addresses every device: there is no channel per device. Every other message (pitch bend,
  aftertouch, program change, other channels) is dropped for remote control. (MIDI clock and the
  other sync messages go to the DLL before this test, 0x40901B; task-184.)
- **Dispatch.** The song window's idle handler `sub_42AC5D` (the window class's vtable slot at
  0x4BBFD8) drains up to 100 queued messages per idle call (0x42AD62) and hands each to
  `sub_42EAAF`, only for the window of the playing song (0x42AD58). `sub_42EAAF` takes 0x90 and
  0x80 as notes (section 4..7) and 0xB0 as control changes (section 2..3).
- **Note on, note off.** For a note the handler passes "on" = `status == 0x90` (`setz` at
  0x42EAFC). The velocity byte is never read (OB-24): a note-on of velocity 0 is a note-on.
- **Value range.** A control change's value is the data byte, 0..127 by the protocol. No handler
  checks it further except where section 2 and 3 give a scaling.

## 2. Control changes: mixer, synths, drum machines [C]

`device controller n` is the panel's own knob or switch message (`docs/song_load.md` 4.10: the
303's msg 41 sub 40 `sub_43EC83`, the 808's 57 `sub_441C82`, the 909's 74 `sub_445C41`); the
mixer's are msg 145 `{id, v}` (`sub_4131BC`) and 147 `{c, k, v}` (`sub_413206`). Each handler
stores the value in its view and sends the message, the same message as a mouse move, so the
DLL's record hook records it in song mode with record on (`docs/initial_investigation.md` 5.3).
"raw" is the CC value unchanged; "switch" is `v >= 64` (0 or 1).

### 2.1 Mixer (`sub_4137E2`, from 0x42EED9; manual p. 195)

| CC | Control | Message | Value |
|---|---|---|---|
| 7 | Master level | 145 `{0, v}` | raw |
| 11, 12, 13 | Synth 1 level, pan, delay | 147 `{0, 1..3, v}` | raw |
| 14, 15, 16 | Synth 2 level, pan, delay | 147 `{1, 1..3, v}` | raw (CC 16: below) |
| 17, 18, 19 | 808 level, pan, delay | 147 `{2, 1..3, v}` | raw |
| 20, 21, 22 | 909 level, pan, delay | 147 `{3, 1..3, v}` | raw (CC 21: below) |
| 8, 9, 10 | nothing | | |

CC 16 and CC 21 compute their store offset and their message's channel from globals
(`dword_4D9610`, `dword_4DFB24 + 0x140`, `dword_4D9514`, `dword_4D9490`, `GetCurrentProcessId`
for CC 16; `dword_4D8B74` for CC 21): copy-protection arithmetic like `docs/song_load.md`
section 9. [G] Their intended results are the ones of their neighbors' pattern: CC 16 stores
`+0x101` and sends `{1, 3, v}`, CC 21 stores `+0x10C` (the byte the send reads) and sends
`{3, 2, v}`; orb uses these.

### 2.2 Synths (`sub_4405B5`, from 0x42EF0F for 303-1 and 0x42EF46 for 303-2; p. 195)

| CC synth 1 | CC synth 2 | Control | 303 controller | Value |
|---|---|---|---|---|
| 23 | 30 | Waveform | 8 | switch (0x4405F9) |
| 24 | 31 | Tune | 2 | raw |
| 25 | 32 | Cutoff | 3 | raw |
| 26 | 33 | Reso | 4 | raw |
| 27 | 34 | Env Mod | 5 | raw |
| 28 | 35 | Decay | 6 | raw |
| 29 | 36 | Accent | 7 | raw |

### 2.3 TR-808 (`sub_443C92`, from 0x42EF7C; p. 196)

CC 37..63 are the 808's controllers 2..28 in order (`controller = CC - 35`): AC level (37), BD
level, tone, decay (38..40), SD level, tone, snappy (41..43), LT level, tune, switch (44..46), MT
level, tune, switch (47..49), HT level, tune, switch (50..52), RS level, switch (53, 54), CP level,
switch (55, 56), CB level (57), CY level, tone, decay (58..60), OH level, decay (61, 62), CH level
(63). The five switches (the shared-slot selectors LT/LC, MT/MC, HT/HC, RS/CL, CP/MA: CC 46, 49,
52, 54, 56, controllers 11, 14, 17, 19, 21) take `v >= 64`; the others raw.

CC 64 is **Instrument Selection**: `sub_4433C4(12 * v / 128)` (0x443C92's last case), the
instrument 0..11 whose steps the step buttons show (`+0x34` of the view, a word). No message.

### 2.4 TR-909 (`sub_447D9D`, from 0x42EFB2; p. 197)

CC 65..82 are controllers 2..19 (`CC - 63`): AC level, BD level, tune, attack, decay, SD level,
tune, tone, snappy, LT level, tune, decay, MT level, tune, decay, HT level, tune, decay. Then
CC 83 Hi-hat level (controller 22), CC 84 RS level (20), CC 85 CP level (21), and CC 86..92 are
controllers 23..29 (`CC - 63`): CH decay, OH decay, CC level, CC tune, RC level, RC tune, Flam.
All raw. (The panel's numbering puts RS, CP and HH at 20, 21, 22; the DLL stores them permuted,
`docs/song_load.md` 4.8.)

CC 93 is **Instrument Selection**, `sub_4474D6(12 * v / 128)`, as the 808's.

## 3. Control changes: master section, effects, shuffle [C] (p. 198)

| CC | Section, control | Handler, message | Value |
|---|---|---|---|
| 94 | PCF Pattern | `sub_41BE94`, PCF controller 4 | `clamp(v, 0, 54)` (`sub_467EBB(v, 0, 0x36)`, 0x41BEC5) |
| 95 | PCF Mode (LP/HP) | PCF 6 | switch |
| 96 | PCF Freq | PCF 1 | raw |
| 97 | PCF Q | PCF 2 | raw |
| 98 | PCF Amount | PCF 3 | raw |
| 99 | PCF Decay | PCF 5 | raw |
| 100 | Delay Steps | `sub_40827C`, delay controller 1 | `32 * v / D + 1`, below |
| 101 | Delay Triplet mode | delay 2 | 1 when `v >= 64`, else below |
| 102 | Delay Pan | delay 4 | raw |
| 103 | Delay Feedback | delay 3 | raw |
| 104 | Dist Shape | `sub_408C98`, distortion controller 2 | raw |
| 105 | Dist Amount | distortion 1 | raw |
| 106 | Compressor Ratio | `sub_404798`, compressor controller 1 | raw |
| 107 | Compressor Threshold | compressor 2 | raw |
| 108 | Shuffle Amount | `sub_429CF7`, song msg 35 `{20, v}` | raw |
| 109..127, 0..6 | nothing | | |

The delay's two values go through copy-protection arithmetic again (0x4082BD..0x408301: the
divisor `D = ((dword_4DA0AC >> 16) & 0xFFFF) - ([dword_4DFB24 + 0x13C](.., -6) & 0x7F) + 1`;
0x40833F..0x408381 for the triplet's "off" value from `dword_4D9F2C`, `dword_4D8AF8`,
`dword_4D90BC`). [G] The intended values: `D = 128`, so Steps = `v / 4 + 1` = 1..32, the panel's
range; the triplet's off value 0. orb uses these.

## 4. Notes in both keyboard modes (`sub_42EAAF`; manual p. 199 "Various Switches") [C]

Every function below acts on the note-on only (each handler tests its "on" argument), so a note
off does nothing. "Toggle" flips the value the view holds and sends it.

| Note | Function | What it does (address) |
|---|---|---|
| 64 | Select Pattern / Program Synth | flips the keyboard mode 10 <-> 11 (0x42EB0D..0x42EB33), section 6 |
| 65..68 | Focus to Synth 1, Synth 2, 808, 909 | `sub_42A89E(1..4)`: the focus byte `+0x8C`, and song msg 35 `{22, row}` |
| 69 | Transport Play | `sub_429FCF`: song msg 35 `{1, 1}` |
| 70 | Transport Stop | `sub_429FE6`: record off `{2, 0}` if on; then stop `{1, 0}` if playing, else locate to the loop start, or to 0 when the loop start is at or after the position (the Stop button's code, `docs/ui_spec.md` 3) |
| 71 | Transport Record | in song mode only (transport `+0x2C`, 0x429C62): toggles record, `{2, v}` |
| 72, 73 | Transport "Bar -", "Bar +" | in song mode only: `sub_429DF2(-7680)` / `(+7680)`, a locate to the start of the current bar minus / plus **10 bars**, clamped to 0..766464 (`sub_429DBF`): the Rewind / Fast Forward step. [G] When the transport's `+0x4C` flag is set it moves a held position `+0x48` instead of locating |
| 74 | PCF Enable | `sub_41BE32`: toggles PCF controller 0 |
| 75 | Delay Enable | `sub_40821A`: toggles delay controller 0 |
| 76 | Dist Enable | `sub_408C36`: toggles distortion controller 0 |
| 77 | Comp Enable | `sub_404736`: toggles compressor controller 0 |
| 78, 82, 86, 90 | Synth 1, Synth 2, 808, 909 Mix On/Off | `sub_413256`: toggles the channel's on byte, 147 `{c, 0, v}` |
| 79, 83, 87, 91 | the same channels' Dist On/Off | toggles the channel's dist byte, 147 `{c, 4, v}` |
| 80, 84, 88, 92 | the same channels' PCF On/Off | PCF id = 0 if it is `c + 1`, else `c + 1`; 145 `{2, id}` |
| 81, 85, 89, 93 | the same channels' Comp On/Off | compressor id = 0 if it is `c + 2`, else `c + 2`; 145 `{1, id}` |
| 94 | Master Comp On/Off | compressor id = 0 if it is 1, else 1; 145 `{1, id}` |
| 95 | Program Synths from Keyboard | keyboard mode 10 (0x42EB5C) |
| 96 | Select Patterns from Keyboard | keyboard mode 11 (0x42EB86) |

Notes 0..11 and 97..127 do nothing; notes 12..63 are section 5 or 7 by the mode.

## 5. Pattern selection (notes 12..63 in mode 11; `sub_41AE84`; manual pp. 200-201) [C]

In "Select Patterns from Keyboard" mode (11) each pattern section has 13 notes from its base
`12 + 13r` (r = 0..3: Synth 1 at 12, Synth 2 at 25, the 808 at 38, the 909 at 51), each to the
section's view (`+0x1C4`, `+0x354`, `+0x4E4`, `+0x674` of the window, 0x42ED71..0x42EE14):

| Note | Function | What it does |
|---|---|---|
| base | Pattern On/Off | toggles the section's on button (`+0x128`, a `CToggleBitmapButton`; vtable 0x4BBC0C slot +0x60 `sub_4250D8` toggles on a note-on when the button is enabled), which sends the device's controller 0 as a click does |
| base + 1..4 | Bank A..D | the view's bank select (vtable +0x84): the shown bank, no message |
| base + 5..12 | Pattern 1..8 | pattern `i + 8 * bank` (the shown bank, vtable +0x88), the view's pattern select (vtable +0x64): the device's controller 1, as a pattern button does; it takes effect at the end of the playing pattern as any pattern change |

The 909's 13 notes end at 63. (The range tests at 0x42ED4E..0x42EE07 test 25..37, 25..50 and
25..63 after 12..24; the earlier tests catch the lower notes first, so each note reaches its own
section.)

## 6. The keyboard mode [C]

The Options menu's "Program Synth from Keyboard" and "Select Patterns from Keyboard" are one value
(`+0x4F8` of the settings object, `sub_408F4C`), mode 10 or 11; the menu commands 401 and 402
(`sub_40C163`) and the MIDI notes 95, 96 and 64 set it with `sub_408F60`, which also sends
top-level msg 76 `{6, 1}` for mode 10 and `{6, 0}` for 11 (the DLL's use of it not read). The
preferences save it (`+0x214` of the stored preferences, read at 0x40E2E0); a new preference set
has mode 11 (`sub_41C210`, 0x41C272).

## 7. Program Synth from Keyboard (notes 12..63 in mode 10; pp. 202-204) [C]

Read again for task-189 (2026-12-04) in a read-only headless copy of `Rebirth.exe.i64`. In mode
10 (`setz` at 0x42EB96) a note below 64 (`cmp 40h` / `jge` at 0x42EBB6) goes to the focused
section (the focus byte `+0x8C`, 1..4, read at 0x42EBC4): `sub_4402AB` for the 303-1 (view
`+0x14B8`) and the 303-2 (`+0x2600`), `sub_4435D9` for the 808 (`+0x3748`), `sub_447680` for
the 909 (`+0x55F8`), each with the note and the "on" flag, **for the note-off too**. Notes 0..11
fall to each handler's default and do nothing.

### 7.1 The 303s (`sub_4402AB`)

A jump table on `note - 12` (21 cases, 0x4402C2); each case calls slot `+0x60` of a button with
the "on" flag.

| Note | Button | Member | The view's layout (`sub_43FB06`), x, y | orb's id |
|---|---|---|---|---|
| 12..24 | Pitch keys C to the high C | `+0x18C`..`+0x1BC` (pointers) | (52, 89) ... (199, 89) | `key0`..`key12` |
| 25 | Octave Down | `+0x1C0` | (224, 89) | `down` |
| 26 | Octave Up | `+0x1F0` | (249, 89) | `up` |
| 27 | Accent | `+0x250` | (274, 89) | `accent` |
| 28 | Slide | `+0x220` | 299 [G: copy-protection arithmetic, 0x44008E..0x4400A4], 89 | `slide` |
| 29 | Note/Pause | `+0x2E0` | (294, 58) | `note_pause` |
| 30, 31 | Back | `+0x2B0` (0x44050C, 0x440527: the same code) | (328, 62) | `back` |
| 32 | Pitch Mode | `+0x310` | (20, 74) | `pitch_button` |

The buttons are named by their places: the layout's positions plus the 303 section's origin
(90, 50) are the classic skin's (`assets/ui/classic.tsv`: `tb303_1.down` at (314, 139),
`back` at (418, 112), `pitch_button` at (110, 124)). Step (`+0x280`, (325, 90)) and Clear
(`+0x340`) have no note: notes 30 and 31 both press Back (OB-25; the manual says 31 is Step,
section 9 item 4; the DLL's copy `sub_100261F0`, with no caller found, does step forward).

**Press and release.** The buttons are `CTriggerBitmapButton`s (ctor `sub_425118`, vtable
0x4BBC74); slot `+0x60` is `sub_425227`: "on" presses the button (`sub_424FBC(1)`, pressed flag
`+0x2C` = 1) when it is enabled and not already pressed; "off" releases a pressed one
(`sub_424FBC(0)`, the flag cleared). The 303 view's poll `sub_43ED76` acts on a button's change
only when the new value is nonzero, the keys through `sub_43F590(i, v)`, which also returns at
once for 0 (0x43F5AE). So a note acts on its note-on, as a mouse down; its note-off only lets the
button up; a second note-on on a held button does nothing (30 and 31 held together step back
once), and either note's note-off releases Back.

**A pitch key sets only the pitch.** `sub_43F590` stores the key's index in byte 0 of the edit
step (`*sub_43EA04(this) = a2`, 0x43F5BB) and sends field 0 (`sub_43ED1D(0, ..)`, 0x43F5D4),
then in pitch mode moves on (`sub_43F543(1)`, 0x43F5EA); the step's note/rest byte (field 5) is
the Note/Pause button's alone (`v16[5]` toggled in `sub_43ED76`). A cleared step is a rest, so
a pattern programmed with pitch keys alone stays silent: each step needs its Note/Pause too
(the computer keyboard's keys press the same buttons and behave the same). The
`midi_source synth` example's sequence (`orb_player::midi::PROGRAM_SYNTH_DEMO`, task-189's
review) gives each step its Note/Pause before its key.

### 7.2 The 808 and the 909 (`sub_4435D9`, `sub_447680`)

Every case tests the "on" flag first: a note-off does nothing.

| Note | 808 | 909 |
|---|---|---|
| 12..27 | Steps 1..16 of the selected instrument, on/off | Steps 1..16 of the selected instrument, on/off |
| 28..39 | Select AC, BD, SD, LT, MT, HT, RS, CP, CB, CY, OH, CH | Select AC, BD, SD, LT, MT, HT, RS, CP, CH, OH, CC, RC |
| 40 | nothing | Flam button on/off |

- **A step note** reads the step of the selected instrument in the shown pattern and writes
  `v = (c == 0)`: the 808 `sub_4430B7` / `sub_44305C` (message 62), the 909 `sub_4471A0` /
  `sub_447153` (message 79; `neg`, `sbb`, `inc` at 0x4476D5..0x4476D9). So the 909's value is 1
  (a low note) for every instrument, the AC row too (whose mouse value is 2), and an accented or
  flam step (2, 3) becomes 0. The note does not clear the other hi-hat: the 909's mouse handler
  does that with a second `sub_447153` call of its own (`docs/ui_spec.md` section 7), the note
  calls `sub_447153` once.
- **The instrument notes** call `sub_4433C4(0..11)` (808) and `sub_4474D6(0..11)` (909). The
  909's 34 and 36 compute the index from copy-protection globals,
  `((u8)dword_4D991C | dword_4D995C & 0xFF00) - dword_4D9D9C` (0x447C3C..0x447C60) and
  `(dword_4D8C4C - 731) / 3 - 13` (0x447C90..0x447CAC), all four 0 in the file (set at run
  time); [G] intended 6 (RS) and 8 (CH), the sequence of the other notes.
- **Note 40** (909 only) flips the view's byte `+0x6BC` (1724; 0x447D1D), the Flam button's state
  (`docs/ui_spec.md` section 7, `+1724`), with no redraw call; the manual does not list it.

orb: `crates/orb-player/src/midi.rs` gives these as panel actions (`Action::Synth` with the
button and pressed / released, `Action::DrumStep`, `Action::Instrument`, `Action::Flam`) to the
section the layer's focus names (the focus notes 65..68, or `StandardMapping::set_focus` from the
panel); the standalone app applies them to the panel (`Panel::midi_button`,
`Panel::toggle_drum_step`, the Flam button's press; `crates/orb-ui/src/midi_window.rs`), whose
step edits go to the engine as the mouse's do. The plugin drops them with the other view actions
(`docs/plugin.md` section 8).

## 8. Defaults and settings

The mapping depends on the preferences' MIDI channel (default channel 1 [G]: a new preference
set's byte for it is 0, `sub_41C210` 0x41C2B8, read at 0x40E267 as `+0x270` under a 44-byte shift
of the stored layout that was not traced), on Remote MIDI Control being on (default off [G],
0x41C293), on Standard (40) rather than Quick (41) mapping (default Standard, 0x41C29D; the
dialog's radio, `sub_41E959` 0x41EABE / 0x41EACA), and on the keyboard mode (section 6).
`docs/midi.md` has the settings. orb's layer listens to one channel (`StandardMapping::channel`,
default 0 = channel 1), is on when its source feeds it, and has the mode. The plugin
(`docs/plugin.md` section 8) feeds it only when its Remote MIDI setting is on (off by default)
and sets the channel to 16 by default (channels 1..4 are its device channels). The standalone
app feeds it from the input Options > MIDI Input... chooses, on the window's channel (default 1;
Device "None" turns it off, the original's Remote MIDI Control off), with the keyboard mode of
the Options menu (task-373, `docs/midi.md` section 6).

## 9. Differences from the manual

Each: the manual's statement and page; what the binary does; what orb does (always the binary,
except where section 10 says otherwise).

1. **Stop and Record note numbers** (p. 199, "Various Switches"): "B3 70 Transport - Record",
   "A#3 71 Transport - Stop". The binary: note 70 is Stop and 71 is Record (`sub_429BEC` cases
   0x46 → `sub_429FE6` at 0x429C46, 0x47 → the record toggle at 0x429C62..0x429C88). The manual's
   key names agree with the binary under its own numbering (C4 = 72, so A#3 = 70, B3 = 71); its
   number column is swapped. orb: 70 Stop, 71 Record.
2. **"Bar -" / "Bar +"** (p. 199): notes 72, 73 "Transport - Bar -, Bar +". The binary moves 10
   bars, from the start of the current bar (`sub_429DF2(-7680 / +7680)`, 0x429CB0 / 0x429CD8): the
   Rewind and Fast Forward step, not the Bar arrows' one bar. orb: 10 bars.
3. **Transport notes need song mode** (p. 199, "keys that can be used in all modes"): Record (71)
   and the two bar notes (72, 73) do nothing in pattern mode (transport `+0x2C` tested at
   0x429C62, 0x429CA1, 0x429CC9). orb: the same.
4. **Synth "Step" and "Back"** (p. 202, "Synth Section Switches"): "G0 31 Step", "F#0 30 Back".
   The binary sends both notes to the Back button (section 7.1, OB-25); Step has no note. orb:
   the same, both Back. (The DLL holds a copy of the 303's mapping with no caller found, `sub_100261F0`,
   whose note 31 does step forward as the manual says; the exe never uses it: `docs/midi.md`
   4.2.)
5. **909 note 40** (p. 204 lists 12..39): in Program Synth mode the binary toggles the 909 view's
   byte `+0x6BC`, the Flam button, on note 40 (section 7.2). orb: the same.
6. **PCF Pattern range** (p. 198 gives no range; p. 206, Appendix D: "the 34 PCF patterns"): CC
   94 is clamped to 0..54, the 55 patterns the DLL has (`docs/initial_investigation.md`, the PCF).
   orb: 0..54.
7. **Value scalings the manual does not give** (pp. 195-198). The binary:
   - `v >= 64` (`cmp ..., 40h`): the waveform, CC 23 and 30 (`sub_4405B5`, 0x4405F0); the 808's
     five switches, CC 46, 49, 52, 54, 56 (`sub_443C92`, 0x443E7D, 0x443F1B, 0x443FB9, 0x444027,
     0x444094); the PCF mode, CC 95 (`sub_41BE94`, 0x41BF17); the delay's triplet mode, CC 101
     (`sub_40827C`, 0x40833A).
   - `12 * v / 128` (`imul eax, 0Ch`, `sar eax, 7`): the instrument selections, CC 64
     (0x444216..0x44421F) and CC 93 (`sub_447D9D`, 0x44830D..0x448316).
   - `32 * v / D + 1` (`shl eax, 5`, `div ecx`, `add eax, 1`; 0x4082DA..0x408301, [G] D = 128):
     the delay steps, CC 100.

   orb: the same.
8. **Velocity 0** (pp. 199-204 speak of notes only): a note-on of velocity 0 acts as a note-on.
   The binary sets "on" from the status alone (`cmp dword ptr [ecx+8], 90h` / `setz dl`,
   0x42EAF5..0x42EAFC) and never reads a note's velocity (OB-24). orb differs, section 10.
9. **Only the note-on acts** (pp. 199-201 do not say). Every toggle and selection in sections 4
   and 5 tests the "on" flag of 0x42EAFC before acting: the mode and focus notes at 0x42EB1A and
   0x42EC7B..0x42ECCE (disassembly), and inside the handlers it passes the flag to: the
   transport `sub_429BEC`, the effect enables (`sub_41BE32`, `sub_40821A`, `sub_408C36`,
   `sub_404736`), the mixer `sub_413256`, the pattern rows `sub_41AE84` and the on button
   `sub_4250D8` (each `if (on)` read in Hex-Rays only). A note-off does nothing. orb: the same.

Everything else in the manual's tables (pp. 195-204) matches the binary: every CC number and the
control it names, the mixer's, the 808's and the 909's order (the 909's 83 Hi-hat, 84 RS, 85 CP
are its controllers 22, 20, 21), every note of "Various Switches" but the ones above, and the
pattern-selection table.

## 10. Where orb differs from the binary

- **Velocity-0 note-on** is a note-off in orb (the MIDI convention: many keyboards and every
  sequencer send it for a release). The original's would toggle twice per key press on such a
  keyboard (OB-24).
- **The copy-protected values** (CC 16, CC 21, CC 100, CC 101) take their intended values [G]
  (sections 2.1, 3), not a computation from the protection globals; so do the 909's Program
  Synth notes 34 and 36 (instruments 6 and 8, section 7.2).
- **Always on.** The original's Remote MIDI Control is a preference, off by default [G] (section 8:
  `sub_41C210` stores 0 at 0x41C293, under the unreconciled layout shift); orb's layer has no
  on/off: it acts whenever a source feeds it. Whether a source feeds it is the plugin's choice
  and, in the standalone app, Options > MIDI Input's Device (None: off; Any, the default: on;
  task-373).
- **Timing.** The original applies MIDI at the song window's idle time, up to 100 messages a call
  (section 1); orb's layer keeps each message's time and leaves when to apply it to the caller
  (`docs/midi.md`).
- **A 303 button held by a Program Synth note is released by that note's note-off**, whatever
  the focus or the keyboard mode is by then (the layer remembers the button each note pressed,
  `StandardMapping::note_off`); and every held button is let go when the keyboard mode changes
  (a note: the releases come first; the Options menu), when the channel, the input device or
  the open inputs change, and when another song comes (`StandardMapping::release_held`,
  `App::midi_release_held` in `crates/orb-ui/src/midi_window.rs`). The original routes the
  note-off by the focus and the mode of the moment (section 7: `sub_42EAAF` sends it to the
  focused section only in mode 10), so after a focus or mode change, or a lost note-off, its
  button keeps its pressed flag (`sub_425227`'s `+0x2C`), shows pressed and takes no further
  note-on until a note-off reaches it. orb recovers instead. A note that comes again without
  its note-off, now for another button (the focus moved), lets go of the button it held first.
  Notes 30 and 31 held together (both Back) behave as in the original: releasing either
  releases Back.
- **A Program Synth note on the 909's Flam button** (40) redraws it at once; the original's
  `sub_447680` flips the byte without a redraw call (0x447D1D), so its button shows the change
  at the next redraw.
- **The Program Synth notes in the plugin** are dropped with the other view actions
  (`docs/plugin.md` section 8): the plugin applies MIDI on its audio side, which has no panel.
- **The focus note** (65..68) gives orb's view its focus; the original's song msg 35 `{22, row}`
  is not sent (orb's engine has no use for it; the original has no live notes that could need
  it, `docs/midi.md` section 4).
