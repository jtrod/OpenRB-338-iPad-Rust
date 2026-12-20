SONG-JSON: ReBirth songs and patterns as JSON
=============================================

A ReBirth RB-338 song can be written as readable JSON, edited by hand or by a program, and
turned back into a song that ReBirth and OpenRB-338 open. This guide says what every field
means musically, so that a whole song can be composed from it alone. Section 9 is a worked
example. How to make a song that sounds good, and how to check it, is the other guide:
orb help composing.

    orb to-json SONG.rbs [-o OUT.json]
        Writes the song (RBS 4.x or a ReBirth 1.x song) as a song document, to standard
        output unless -o is given.

    orb from-json IN.json -o OUT.rbs [--merge-onto BASE.rbs]
        Writes the song of a document as an RBS 4.2 file. A value the document leaves out
        takes the value of a new song (section 8), or with --merge-onto the base song's.
        A pattern or a song track the document gives replaces the base's whole pattern
        or track.

    orb from-json --check IN.json [--merge-onto BASE.rbs]
        Checks a document and writes nothing.

A document that is refused is named with the place of the wrong value and the reason, as in

    IN.json: /patterns/303-1/A3/steps/5: "H": "H" is not a note (...)

and orb exits with code 1. `orb info` and `orb render` check the song that comes out.

In OpenRB-338, Edit > Copy Pattern puts one pattern on the clipboard in this format
(section 7), and Edit > Paste Pattern reads it back.

The JSON Schemas of the two documents are published, so an editor that knows JSON Schema
completes and checks them:

    https://pingw33n.github.io/OpenRB-338/schema/song-v1.json      the song document
    https://pingw33n.github.io/OpenRB-338/schema/pattern-v1.json   the clipboard document


1. What a document keeps
------------------------

A document keeps what the song sounds like and what `orb info` shows. It does not keep the
bytes of the file: `orb from-json` always writes an RBS 4.2 file, which plays the same as the
song the document came from. A ReBirth 1.x song or an older RBS file becomes an RBS 4.2 song.

Data that plays no part is left out: unused bytes of the file, and song events ReBirth itself
ignores (an unknown control, a value out of range, an event after bar 1000). A value that
plays the same as a named one is written as that name.


2. The song document
--------------------

    {
      "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
      "info":     the song information (File > Info)
      "mod":      the mod (drum kit and look) the song names
      "global":   tempo, shuffle, mode, sound model, loop
      "mixer":    master, compressor and PCF placement, the four channels
      "effects":  delay, PCF, distortion, compressor
      "devices":  the knobs and switches of the four machines
      "patterns": the 32 patterns of each machine
      "song":     the song tracks: what changes when, in song mode
    }

"$schema" says what the document is. It is the only key a document must have; every other
key may be left out.

Values. A knob is a whole number, normally 0 to 127 (ReBirth takes any number 0 to 255 and
uses it as it is; where ReBirth would read past its tables, orb clamps a knob above 127 to
127, but the 303's resonance still uses the raw value elsewhere, so it sounds different
from 127). A switch is written by its name (true, "saw", "A3"); a value no name
stands for is written as its number in the same place. Text holds Latin-1 characters only.


2.1 "info"

    title          The window title, at most 40 characters.
    text           The song information text, at most 400 characters; "\n" is a line break.
    web_page       A web address shown with the text, at most 100 characters.
    show_on_open   true: ReBirth shows the information when the song opens.
    copyright      A copyright line, at most 128 characters.


2.2 "mod"

    name   The mod the song plays: its drum sounds and its look. "Standard ReBirth" is the
           built-in kit. At most 64 characters.
    ftp    Where the mod can be downloaded.
    www    The mod's web page.


2.3 "global"

    mode      "pattern": the machines play their selected patterns over and over and the song
              tracks are ignored. "song": the song tracks play (section 6).
    tempo     Beats (quarter notes) per minute, at most 3 decimals: 128, 97.3.
    shuffle   The swing, 0 (none) to 127 (the panel's range), for the patterns whose own
              "shuffle" is true: the second 16th of each 8th note comes shuffle/6 ticks
              late (rounded down; an 8th is 96 ticks, a 16th 48). Up to 255 is taken and
              swings further.
    vintage   false: the ReBirth 2.0 sound. true: the "Vintage ReBirth Synth Sound" of the
              303s and of the mixer's delay sends.
    loop      {"on": true, "start": POSITION, "end": POSITION}. In song mode with "on",
              playback jumps from "end" back to "start". `orb render`, like ReBirth's
              Export Loop as Audio File, renders the time from "start" to "end", whether
              the loop is on or not. The engine works in blocks of 64 frames, so every hit
              and note starts up to 63 frames (1.4 ms) before its exact time, and the last
              frames of a render can already hold the start of what follows "end": with
              the loop on, the first hits at "start"; with it off, those at "end".

POSITIONS are written "bar.step": the bar counted from 1, as ReBirth's bar display counts,
and the step from 1 to 16 (a 16th note; a bar is four beats). A "+" after the step is the
second 32nd note of that step. "5.1" is the start of bar 5, "5.3+" is a 32nd note after the
third step of bar 5. No leading zeros.


2.4 "mixer"

    master     The master level, 0 to 127, in the same steps as a channel's level.
               Nothing clips inside the mix: only the output's 16-bit conversion
               does, so a master above 100 is safe while the peaks stay under full
               scale.
    comp       Where the compressor sits: "off", "master" (on the whole mix) or a channel:
               "303-1", "303-2", "808", "909".
    pcf        Where the PCF (pattern-controlled filter) sits: "off" or a channel.
    channels   One object per channel: "303-1", "303-2", "808", "909".

A channel:

    enabled      The channel switch: false mutes the channel for the whole song, in both
                 modes (no song track changes it). To mute a machine for some bars of a
                 song, use the machine switch instead (section 2.6).
    level        The channel's volume, 0 to 127. A step is about 0.37 dB: 100 is 10 dB
                 below 127, and 0 is silent.
    pan          0 left, 64 center, 127 right.
    delay_send   How much of the channel goes to the delay, 0 to 127, after the channel's
                 level and in the same steps of 0.37 dB: at 127 the first echo is as loud as
                 the dry sound, at 100 10 dB under it, at 60 25 dB and at 40 32 dB under.
    dist         true: the distortion is on this channel.

In song mode only "master" and the channel switches ("enabled") come from here. "comp",
"pcf" and the channels' level, pan, delay_send and dist are pattern mode's: a song sets them
with "mixer" track events (section 6), and without an event at "1.1" it plays a new song's
value. So a compressor placed only here is off in a song. A level set by a song track
comes in gradually: the mixer reads its settings only every 1024 frames (23 ms) and then
glides to them, so a level or pan change at a bar line reaches its new value about 75 ms
later (measured at 120 BPM), and a note on that bar line starts at the old level. Write such
a change a 16th earlier, on step 16 of the bar before ("4.16" for bar 5); whatever plays on
that 16th then gets the new level too, so end the note before it or accept the change there.
A channel can start a song at 0 and come in later.


2.5 "effects"

In song mode these are pattern mode's values too: a song sets them with its effect tracks
(section 6).

"delay":

    enabled    true or false.
    steps      The delay time, 1 to 32 steps of "mode". It is at most about 3 seconds: a
               longer one (at 120 BPM, more than 23 sixteenths) is cut to that.
    mode       "sixteenths" (a step is a 16th note) or "triplets" (a step is a 16th-note
               triplet, a third of a beat). 3 sixteenths is a dotted eighth.
    feedback   How long the echoes go on, 0 to 127. At 127 they repeat for ever without
               fading.
    pan        Where the echoes sit, 0 left to 127 right.

"pcf", the pattern-controlled filter. It filters the one channel that "pcf" under "mixer"
names:

    enabled     true or false.
    frequency   The filter's cutoff, 0 to 127. On a bass note, up to about 30 lets
                little more than the fundamental through, about 50 the first few
                harmonics, and from about 70 up nearly all of it.
    resonance   0 to 127.
    amount      How far each hit of the filter's rhythm opens it, 0 to 127.
    wave        Which of the 55 filter rhythms plays, 0 to 54 (orb help composing,
                section 7, lists the plainest).
    decay       How fast each hit closes again, 0 to 127.
    mode        "lowpass" or "bandpass".

"dist", the distortion. It acts on the channels whose "dist" is true:

    enabled   true or false.
    amount    The drive, 0 to 127: higher is harsher and flatter.
    shape     The curve, 0 to 127; 0 is a hard clipper, and higher shapes saturate
              sooner. Even at amount 0 the distortion changes the sound.

"comp", the compressor. It acts where "comp" under "mixer" puts it:

    enabled     true or false.
    amount      How much it compresses, 0 to 127: 0 does nothing.
    threshold   0 to 127: higher gives a quieter result. Near 0 it lifts quiet
                passages so far that the output can clip.


2.6 "devices"

The knobs and switches of the four machines as pattern mode plays them. In song mode the song
tracks set them instead (section 6): a value given only here is not heard in a song, which
plays a new song's value (section 8) unless the machine's track sets one at "1.1".

Every machine has:

    enabled   The machine switch: false silences the machine. It is a song-track control,
              and a change takes effect at the next bar line, so it is the one that mutes
              and unmutes a machine during a song. It stops new hits and notes: a drum's
              ringing sound (a crash, an open hi-hat) rings on, and a 303's sounding note
              is released, fading out in about 0.15 s. The channel switch (section 2.4)
              mutes the channel for the whole song.
    pattern   The pattern that plays, "A1" to "D8" (section 3).

"303-1" and "303-2", two bass synthesizers:

    waveform    "saw" or "square".
    tune        The transposition in semitones, a semitone every 4 steps:

                    0 to 7       -12 (an octave down)
                    8 to 51      tune / 4 - 13, rounded down: 8 is -11, 48 is -1
                    52 to 75     0 (in tune)
                    76 to 119    tune / 4 - 18, rounded down: 76 is +1, 116 is +11
                    120 to 127   +12 (an octave up)

    cutoff      The filter's cutoff.
    resonance   The filter's resonance.
    env_mod     How far each note's envelope opens the filter.
    decay       How fast the envelope closes.
    accent      How much an accented step adds.

A drum instrument's own level (bass_level, snare_level and the other _level knobs below)
counts differently from a channel's: the sound's amplitude goes with the square of the
level. So 127 is 4.1 dB above 100, 64 is 7.8 dB below it, halving a level takes 12 dB off,
and 0 is silent.

"808", a drum machine. Each group of knobs sets the instrument of one lane (section 5), named
on the right; "bass" is the kick:

    accent_level                               "ac"  How much louder an accented step is.
    bass_level, bass_tone, bass_decay          "bd"  the bass drum (the kick)
    snare_level, snare_tone, snare_snappy      "sd"  snare_snappy: the snare wires
    low_tom_level, low_tom_tuning, low_tom_selector     "lt"
    mid_tom_level, mid_tom_tuning, mid_tom_selector     "mt"
    hi_tom_level, hi_tom_tuning, hi_tom_selector        "ht"
                       A selector of 0 plays the conga, any other value the tom.
    rim_shot_level, rim_shot_selector          "rs"  0 claves, any other value rim shot.
    clap_level, clap_selector                  "cp"  0 maracas, any other value hand clap.
    cow_bell_level                             "cb"
    cymbal_level, cymbal_tone, cymbal_decay    "cy"
    open_hihat_level, open_hihat_decay         "oh"
    closed_hihat_level                         "ch"

"909", a drum machine, its knobs with their lanes in the same way:

    accent_level                                     "ac"
    bass_level, bass_tune, bass_attack, bass_decay   "bd"  the bass drum (the kick)
                       bass_tune picks one of 4 kick sounds: 0-31, 32-63, 64-95, 96-127.
                       Higher ones start higher (about 54, 55, 59 and 74 Hz) and all fall
                       to about 55 Hz; their length is the same.
    snare_level, snare_tune, snare_tone, snare_snappy      "sd"
                       snare_tune picks one of 5 snare sounds, in equal fifths of 0-127.
    low_tom_level, low_tom_tune, low_tom_decay       "lt"
    mid_tom_level, mid_tom_tune, mid_tom_decay       "mt"
    hi_tom_level, hi_tom_tune, hi_tom_decay          "ht"
    rim_shot_level                                   "rs"
    clap_level                                       "cp"
    hihat_level                                      "ch" and "oh": both hi-hats.
    closed_hihat_decay                               "ch"
    open_hihat_decay                                 "oh"
    crash_level, crash_tune                          "cc"
    ride_level, ride_tune                            "rc"
                       The toms', the crash's and the ride's tunes are pitch: 64 is the
                       sound's own pitch, 12 steps a semitone (on the 808's toms, 16).
    flam_interval      The time between the two hits of a flam, in every lane.

As in ReBirth, the 909's mid tom takes the low tom's decay in pattern mode: "mid_tom_decay"
under "devices" shows the value that plays, and only a song track event changes it.


3. Patterns
-----------

Each machine has 32 patterns in four banks, A to D, of eight: "A1" to "A8", "B1" and so on
to "D8". "patterns" holds, for each machine, an object of patterns by name. `orb to-json`
writes all 32, an empty one as {}.

A pattern:

    length    How many steps it plays before it starts over, 1 to 16 (left out: 16).
              On the clipboard it is 1 to 16. A song document also takes 0 and 17 to 255,
              as a file may hold them; write 1 to 16. With 17 to 255 the pattern lasts
              that many steps before it starts over, and the steps after the 16th play
              whatever bytes follow the pattern in ReBirth's memory: the next pattern's
              length and steps, shifted, and after D8 the machine's live settings (the
              on switch, the pattern, the knobs). orb plays the same up to the end of
              those settings; past them ReBirth reads its internal state, and orb plays
              zeros there instead, so a long pattern near D8 can sound different. With
              0 ReBirth stops rendering when the machine plays that pattern, even
              switched off: the rest of the song is silent or repeats a moment of
              sound, and orb renders the same and warns.
    shuffle   true: the global shuffle swings this pattern (left out: false).
    steps     A 303's 16 steps (section 4).
    lanes     A drum machine's instruments, each with 16 steps (section 5).

All 16 steps are written, also the ones past the length. Left out, "steps" is 16 rests and a
lane is silent.

In song mode a machine starts a pattern from its first step when it changes to it, at a bar
line; changing to the pattern it already plays does not restart it. A pattern shorter than 16
steps keeps cycling across the bar lines: a 12-step pattern starts over at the 13th, 25th and
37th steps, and its start meets a bar line again every 3 bars.


4. 303 steps
------------

"steps" is a list of exactly 16 steps, one per 16th note. At "tune" 64 a C is 65.4 Hz and
an A 110 Hz; "v" halves a pitch and "^" doubles it. A step is written

    [.]NOTE[^][v][!][~]

  NOTE   C C# D D# E F F# G G# A A# B C'  - the 13 keys of the 303's keyboard, from C up to
         the C an octave above (C'). Db Eb Gb Ab Bb are read as C# D# F# G# A#.
  ^      the note an octave up.
  v      the note an octave down (^ and v together cancel).
  !      accent: louder, with a brighter filter sweep (how much: the "accent" knob). At
         an "accent" of 32, 64, 100 and 127 an accented note peaks about 4, 7, 9 and 10.5
         dB above a plain one; at 0 it is no louder.
  ~      slide: the note glides into the next step's note and the two notes tie. Acid lines
         are notes that slide into accented notes. A slide on the last step that plays
         ties into the step that comes after it in time: the pattern's first step when it
         starts over, or the first step of the next pattern after a change at the bar
         line. A note tied over many bars does not fade: it holds its level.
  .      in front: a rest. No note sounds, but the rest keeps its note and marks, because they
         still count: a slide that follows starts from that note. "." alone is a plain rest
         that keeps a C. A slide into a rest does not stop the note: the rest plays tied,
         exactly as its note without the "." would, so "A~" then ".A" holds the A through
         the rest, and "A~" then "." glides down to C; the note then ends as any note does.
         To stop the note on the rest, leave the slide off the step before it.

Examples: "C", "D#!" (an accented D#), "G^~" (G an octave up, sliding into the next step),
"." (a rest), ".A" (a rest that keeps A).


5. Drum lanes
-------------

"lanes" holds the instruments, each a string of exactly 16 steps. Spaces do not count; to-json
groups the steps by four: "x... x... x... x...".

808 lanes:

    ac   accent: every instrument of the step plays louder ("accent_level"). An accent is
         no sound: a step with only "ac" is silent.
    bd   bass drum        sd   snare drum
    lt   low tom (or conga)   mt   mid tom (or conga)   ht   high tom (or conga)
    rs   rim shot (or claves)     cp   hand clap (or maracas)
    cb   cow bell         cy   cymbal
    oh   open hi-hat      ch   closed hi-hat

An 808 step is "." (off) or "x" (on).

909 lanes:

    ac   accent           bd   bass drum        sd   snare drum
    lt   low tom          mt   mid tom          ht   high tom
    rs   rim shot         cp   hand clap
    ch   closed hi-hat    oh   open hi-hat
    cc   crash cymbal     rc   ride cymbal

A 909 drum step is one of

    .   off
    x   a soft hit
    X   a loud hit
    f   a soft hit with a flam (a second hit "flam_interval" later)
    F   a loud hit with a flam
    g   the flam's second hit alone

The 909's "ac" lane is "." (off) or "X" (accent, as ReBirth's panel sets it); "x" is a weaker
accent some songs hold. A song with another accent value (some hold 32) writes that lane as a
list of 16 steps with numbers: ["X", ".", 32, ".", ...]. As on the 808, the accent lifts
every instrument of its step, the loud clap included: "X" multiplies them by 1 +
accent_level/16 (3 times at the default 32, about 10 dB), "x" by 1 + accent_level/32. On
the 808 an accent multiplies them by 1 + accent_level/32 (2.25 at the default 40). A step
with only an accent is silent, and with "accent_level" 0 an accent changes nothing.

The hi-hats of both machines choke each other: a closed hi-hat cuts off an open one that still
rings, and an open and a closed hi-hat on the same step sound about as short as a closed one
(the open one is cut at once). An open hi-hat after a closed one rings in full.


6. The song tracks (song mode)
------------------------------

"song" holds nine tracks: "mixer", "303-1", "303-2", "808", "909", "delay", "dist", "pcf"
and "comp". A track is an object of positions (section 2.3); at each position, an object of
the controls that change there and their new values:

    "303-1": {
      "1.1": {"enabled": true, "pattern": "A1", "cutoff": 40},
      "3.1": {"cutoff": 52},
      "3.9+": {"cutoff": 64},
      "5.1": {"pattern": "A2"}
    }

- A machine's track takes the controls of "devices" (section 2.6). "enabled", the machine
  switch, mutes or unmutes the machine, and "pattern" changes its pattern; both take effect at
  the next bar line, so write them at the start of a bar: an event at "5.1" acts from bar 5 on,
  one at "5.2" from bar 6. Every knob and switch can change at any position, but some take time
  to arrive. The mixer track's controls and the distortion's, compressor's and delay's settings
  wait for the mixer's next reading, up to 23 ms, and the levels and pans then glide for about
  50 ms more; a 303's cutoff glides over about 0.15 s. So a change meant for the first note of
  a bar goes a 16th earlier ("4.16" for bar 5), and then whatever plays on that 16th gets the
  new setting too: end the note before it, or accept the change there. A PCF "wave" change at a
  bar line can lose the bar's first hit of the filter: write it a 32nd earlier ("4.16+"). A
  303's accent and decay are read as each note starts, so they act at once. A track takes knobs
  0 to 127, patterns "A1" to "D8" and switches by their names.
- The "mixer" track takes "comp" and "pcf" (where they sit, section 2.4), and for each
  channel "303-1.level", "303-1.pan", "303-1.delay_send" and "303-1.dist", the same with
  "303-2", "808" and "909". The master level and the channel switches cannot change in a
  song.
- The effect tracks take the controls of section 2.5 ("steps" 1 to 32 on "delay").
- A value holds until the next change.
- When a song starts, every control without an event at "1.1" takes its value of a new song
  (section 8), not the value under "devices", "mixer" or "effects": those are pattern mode's.
  So a song writes its starting values at "1.1".
- Positions go up to bar 1000. `orb render` renders the loop (section 2.3).
- In pattern mode the tracks are kept but do not play.


7. The clipboard document (Edit > Copy Pattern)
-----------------------------------------------

    {
      "$schema": "https://pingw33n.github.io/OpenRB-338/schema/pattern-v1.json",
      "device": "909",
      "length": 16,
      "shuffle": false,
      "lanes": {
        "ac": "X... .... X... ....",
        "bd": "X... x... X... x...",
        "sd": ".f.. x... .... x...",
        "lt": ".... .... .... ....",
        "mt": ".... .... .... ....",
        "ht": ".... .... .... ....",
        "rs": ".... .... .... ....",
        "cp": ".... F... .... ....",
        "ch": "x.x. x.x. x.x. x.x.",
        "oh": ".... .... .... ....",
        "cc": "g... .... .... ....",
        "rc": ".... .... .... ...."
      }
    }

"device" is "303" (it pastes into either 303), "808" or "909". The rest is a pattern
(section 3) with a length of 1 to 16. Without "$schema" and "device" it is a pattern of a
song document: a pattern copied in OpenRB-338 can go into a song document, and Paste Pattern
also takes a pattern copied out of a song document, for the row it pastes into.

In both documents a key written twice in one object is an error.


8. A new song
-------------

What a document leaves out (without --merge-onto) is the value of a new song:

    global    pattern mode, tempo 120, shuffle 64, the loop from "1.1" to "2.1" and off,
              the ReBirth 2.0 sound; the built-in kit ("Standard ReBirth"); no text.
    mixer     master 100; every channel enabled, level 100, pan 64, no delay send, no
              distortion; the compressor and the PCF "off".
    delay     on, 3 sixteenths, feedback 80, pan 64.
    pcf       on, frequency 70, resonance 64, amount 40, wave 24, decay 90, "lowpass".
    dist      on, amount 70, shape 0.
    comp      on, amount 70, threshold 64.
    303s      on, pattern "A1", "saw", tune 64, cutoff 20, resonance 90, env_mod 20,
              decay 100, accent 64.
    808       on, pattern "A1", accent_level 40, cymbal_tone 0, cymbal_decay 100,
              open_hihat_decay 100, the selectors 0 (congas, claves and maracas), the
              other levels 100, the other tones,
              tunings, decays and snare_snappy 64.
    909       on, pattern "A1", accent_level 32, every decay 127 but closed_hihat_decay 32,
              flam_interval 64, the levels 100, the tunes, tones, attack and snappy 64.
    patterns  all empty, length 16.
    song      no events.

The effects only sound where the mixer sends them: a delay send, a "dist" channel, the
"comp" and "pcf" placement.


9. A worked example
-------------------

Eight bars at 128 BPM in song mode, looped: an acid line on the first 303 with a filter that
opens bar by bar, the 808 playing a beat with a fill in bar 8, the second 303 and the 909
silent. Everything not written takes the value of a new song (section 8).

    orb from-json example.json -o example.rbs
    orb render example.rbs -o example.wav

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "info": {"title": "Acid Sketch", "text": "Eight bars of acid.\nWritten as JSON."},
  "global": {
    "mode": "song",
    "tempo": 128,
    "shuffle": 30,
    "loop": {"on": true, "start": "1.1", "end": "9.1"}
  },
  "patterns": {
    "303-1": {
      "A1": {"length": 16, "shuffle": true,
             "steps": ["C", "C^!", ".", "D#~", "D#", ".G", "F!", "G~",
                       "C'", ".", "A#v", "A#", "C!", ".", "G^~", "F"]}
    },
    "808": {
      "A1": {"length": 16, "lanes": {
        "ac": "x... .... x... ....",
        "bd": "x... x... x... x...",
        "sd": ".... x... .... x...",
        "ch": "x.x. x.x. x.x. x.x.",
        "oh": "..x. ..x. ..x. ..x."
      }},
      "A2": {"length": 16, "lanes": {
        "ac": "x... .... x... x.x.",
        "bd": "x... x... x... x.x.",
        "sd": ".... x... ..x. xxxx",
        "cp": ".... x... .... x...",
        "ch": "x.x. x.x. x.x. ...."
      }}
    }
  },
  "song": {
    "mixer": {
      "1.1": {"comp": "master", "303-1.level": 100, "303-1.delay_send": 100,
              "808.level": 115}
    },
    "303-1": {
      "1.1": {"enabled": true, "pattern": "A1", "cutoff": 30, "resonance": 100,
              "env_mod": 70, "decay": 60, "accent": 90},
      "3.1": {"cutoff": 45},
      "4.1": {"cutoff": 60},
      "5.1": {"cutoff": 75},
      "6.1": {"cutoff": 90},
      "7.1": {"cutoff": 70, "resonance": 110}
    },
    "303-2": {"1.1": {"enabled": false}},
    "808": {
      "1.1": {"enabled": true, "pattern": "A1", "clap_selector": 1},
      "8.1": {"pattern": "A2"}
    },
    "909": {"1.1": {"enabled": false}},
    "delay": {"1.1": {"steps": 3, "feedback": 50}}
  }
}
```

To change an existing song instead, write only what changes (a few patterns, the tempo) and
merge it:

    orb from-json changes.json --merge-onto song.rbs -o new.rbs
    orb info new.rbs
    orb render new.rbs -o new.wav

A pattern or a song track that changes.json gives replaces the whole pattern or track of
song.rbs, so a change to one event of a track writes that track again in full.
