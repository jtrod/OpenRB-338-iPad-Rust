COMPOSING: songs that sound good
================================

This guide is about the craft: how to write a ReBirth song that sounds good, as JSON, and how
to check it with orb. The format itself, every field and what it means, is the other guide:

    orb help song-json

Read that one first. This guide does not repeat it: it names the fields and tells you what to
do with them. Its numbers about "the demo songs" come from the 16 songs that came with
ReBirth 2.01 (its two default songs left out).


1. The way of working
---------------------

Write a document, turn it into a song, listen, change one thing, listen again:

    orb from-json song.json -o song.rbs
    orb info song.rbs
    orb render song.rbs -o song.wav
    orb play song.rbs --bar 8 --seconds 20

`orb info` shows the mode, the tempo and the loop (song positions: "Loop: on, 1.1 to 9.1 (8
bars)"), the first things to check when a song does not play as you expected. `orb render`
writes the loop as a file to open in any player; `orb play` plays the song with no window,
here from 9.1 for 20 seconds.

Bar numbers. The song's positions count bars from 1, as ReBirth's display does ("9.1" is the
start of bar 9), but --range and --bar count them from 0: add 1 to get the song's bar. So
`--bar 8` starts at 9.1, and `--range 8:12` renders from 9.1 to the end of 12.16 (the end
bar of a range is not included).

Render or play a few bars at a time while you work: `orb render song.rbs -o part.wav --range
8:12` renders the bars 9.1 to 12.16. Such a range is a preview: it starts from a fresh
engine, without the delay's echoes and the notes still sounding from the bars before it, so
its samples differ from the same bars of a full render, though its levels are close. It
matches the full render only when it starts where the loop starts. To compare two versions,
render the same range of both, or the whole loop of both, never a range against a full
render.

Keep the last version that sounded right, and change one thing at a time. Section 10 shows how
to check that a change reached the sound.


2. The machines and their jobs
------------------------------

    303-1, 303-2   Two monophonic bass synthesizers with a resonant filter. One plays the
                   bass, the other a lead or acid line, or both play bass lines that answer
                   each other.
    808            A drum machine with a deep, booming bass drum: hip-hop, electro, slower
                   grooves.
    909            A drum machine with a punchy bass drum and a crisp snare: house and
                   techno.

Each 303 plays one note at a time, so harmony comes from the two 303s together, from the
delay (section 7) and from the drums' tuned toms (section 8). Fifteen of the demo songs use
both drum machines.


3. A first song
---------------

Sixteen bars at 126 BPM: four bars of drums, the bass from bar 5, an acid line from bar 9
whose filter opens bar by bar, and a fill at the end of each eight bars. Save it as
first.json; the later examples change it.

    orb from-json first.json -o first.rbs
    orb render first.rbs -o first.wav

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "info": {"title": "First Song"},
  "global": {
    "mode": "song",
    "tempo": 126,
    "shuffle": 40,
    "loop": {"on": true, "start": "1.1", "end": "17.1"}
  },
  "patterns": {
    "909": {
      "A1": {"shuffle": true, "lanes": {
        "bd": "X... X... X... X...",
        "cp": ".... X... .... X...",
        "ch": "xx.x xx.x xx.x xx.x",
        "oh": "..x. ..x. ..x. ..x."
      }},
      "A2": {"shuffle": true, "lanes": {
        "bd": "X... X... X... X.X.",
        "sd": ".... .... x.x. xXXX",
        "cp": ".... X... .... ....",
        "ch": "xx.x xx.x xx.x ....",
        "oh": "..x. ..x. ..x. ...."
      }},
      "A3": {"shuffle": true, "lanes": {
        "bd": "X... X... X... X...",
        "ch": "xx.x xx.x xx.x xx.x"
      }}
    },
    "303-1": {
      "A1": {"steps": ["Cv", ".", "C", ".", "Cv!", ".", "A#v", "C~",
                       "C", ".", "Cv", "D#", ".", "Cv", "G~", "F"]},
      "A2": {"steps": ["Cv", ".", "C", ".", "Cv!", ".", "A#v", "C~",
                       "C", ".", "D#", "F~", "G", ".", "A#~", "C^"]}
    },
    "303-2": {
      "A1": {"steps": ["C!", "C^", "D#~", "F", ".", "G~", "A#!", "G",
                       "C^~", "C", ".", "F~", "D#!", ".", "A#v~", "C"]}
    }
  },
  "song": {
    "mixer": {
      "1.1": {"909.level": 106, "303-1.level": 108, "303-2.level": 96,
              "303-2.delay_send": 100, "303-2.pan": 80}
    },
    "909": {
      "1.1": {"enabled": true, "pattern": "A3"},
      "5.1": {"pattern": "A1"},
      "8.1": {"pattern": "A2"},
      "9.1": {"pattern": "A1"},
      "16.1": {"pattern": "A2"}
    },
    "303-1": {
      "1.1": {"enabled": false, "pattern": "A1", "cutoff": 35, "resonance": 60,
              "env_mod": 45, "decay": 50, "accent": 70},
      "5.1": {"enabled": true},
      "12.1": {"pattern": "A2"},
      "13.1": {"pattern": "A1"},
      "16.1": {"pattern": "A2"}
    },
    "303-2": {
      "1.1": {"enabled": false, "pattern": "A1", "cutoff": 25, "resonance": 105,
              "env_mod": 70, "decay": 45, "accent": 90},
      "9.1": {"enabled": true},
      "10.1": {"cutoff": 40},
      "11.1": {"cutoff": 55},
      "12.1": {"cutoff": 70},
      "13.1": {"cutoff": 85, "resonance": 115},
      "15.1": {"cutoff": 60}
    },
    "808": {"1.1": {"enabled": false}},
    "delay": {"1.1": {"steps": 3, "feedback": 55}}
  }
}
```

Every starting value is written at "1.1" on the song tracks, not under "devices" or "mixer":
in song mode those are pattern mode's values.


4. Bass lines
-------------

The notes. Of the 303 notes the demo songs play, half are the line's own most played note, its
root. Counted from the root, the others are mostly the minor seventh (12 percent of all notes),
the minor third (10), the fifth (7), the fourth (6) and the major third (5); each of the other
six notes is 2 percent or less. So the root and four notes of the minor pentatonic scale make
85 percent of the bass. Over some 5,700 songs written by ReBirth's users the picture is the
same: half the notes on the root, the same four notes 78 percent with it. With C as the root
they are C, D#, F, G and A#: a line that returns to C and moves among those four sounds at
home in this music. Use the octave marks "^" and "v" for wide jumps; they cost nothing in
harmony.

A slide on the last step ties over the bar line into whatever plays next: the first step of
the pattern's repeat, or of the next pattern (orb help song-json, section 4). End a line on
"~" only when that tie is wanted; a line that ends on a plain note starts each repeat afresh.
A slide into a rest does not stop the note either: the rest plays tied, at its own note (a
plain "." is a C, so the line glides down to it). Write the rest with the slid note (".A"
after "A~") to hold it, or leave the slide off to stop on the rest.

Pitch and weight. At "tune" 64 a C is 65.4 Hz and an A 110 Hz, so "Cv" (32.7 Hz) is a
sub-bass that small speakers hardly play, and "A^" (220 Hz) already sits above the kick.
An accented note is much louder than a plain one: at an "accent" of 32, 64, 100 and 127 it
peaks about 4, 7, 9 and 10.5 dB above it, on a plain bass and on a resonant acid sound alike.
The examples here use 70 to 100, so their accented notes stand 7 to 9 dB out: with many
accents, set the channel's level by the accented notes, not the plain ones.

How many notes. The 303 patterns the demo songs play hold from 1 to 16 notes, 11 in the
middle one: rests are part of the line. A sparse bass leaves room for the drums; a full one
drives.

Slide and accent. A slide ties a note into the next one, with no new attack, and the pitch
glides; an accent makes a note louder and brighter. They are the 303's phrasing. In the demo
songs, from 8 to 87 percent of a song's notes slide (42 in the middle song), and up to 37
percent are accented (19 in the middle). A line with neither sounds stiff; one where
everything slides sounds smeared.

The sound. The filter knobs decide what kind of instrument the 303 is:

    cutoff      Low is dark and round, high is bright. Most of the work is here.
    resonance   High makes the filter sing and squelch; low is a plain bass.
    env_mod     How far each note opens the filter: the "wow" of every note.
    decay       How long that opening lasts: short is plucked, long is a sweep.
    accent      How much more an accented note gets of all that.

A bass to start from: "saw", cutoff 30 to 45, resonance 40 to 70, env_mod 30 to 50, decay 40
to 60. An acid line: resonance 100 or more, env_mod 60 to 90, and the cutoff moving (section
6). A "square" waveform is hollower and sits further back. The demo songs use the whole range
of every knob; these are places to start, not rules.

Two 303s. Give them different jobs: different octaves, different rhythms, or one long note
against a busy line. Two busy lines in the same octave blur into one.


5. Drums
--------

The backbeat. A kick on every beat and a clap or snare on beats 2 and 4 is house and techno;
a kick on 1 and the "and" of 2 with a snare on 2 and 4 is the hip-hop shape. Write the kick
first, then the backbeat, then the hats, and listen after each.

Hi-hats. The closed hi-hat cuts off the open one (orb help song-json, section 5), so the pair
is one gesture: an open hat on the off-beat, a closed one a step later to shut it. Where the
next closed hat falls sets how long the open one rings.

Accents. Accents are strong: at the default "accent_level" an accented step plays its sounds
2.25 times as loud on the 808 (about 7 dB) and 3 times on the 909 (about 10 dB). Put them on a
few steps, or lower "accent_level" for a gentler lift. Accent the beats of a flat hi-hat line
and it starts to groove. On the 909 a loud "X" hit is 2.5 times a soft "x" one, so mixing the
two within a lane accents one instrument alone. An accent lifts every sound on its step, so
keep it off the loud ones: at the default levels a 909 clap written "X" peaks at -8.7 dBFS
alone and at full scale (it clips) with the accent; an "X" snare goes up from -13.6 dBFS to
-4.1.

Shuffle. Shuffle delays the second 16th of each 8th by shuffle/6 ticks of the 48 of a 16th.
At 96 it lands at two thirds of the 8th, the triplet swing; 64 is a light swing, 127 heavier
than triplets. In the demo songs it goes from 30 to 127 (64 in five of the 16). It only
swings the patterns whose "shuffle" is true: of the patterns the demo songs hold, 38 percent
of the 909's swing, 19 percent of the 808's and 3 percent of the 303s'. Swinging the drums
while the bass plays straight is the common mix.

Variation. A drum pattern that never changes tires the ear. Make copies of the main pattern
with one hit moved or added (a snare one step late, a kick pickup before the bar line), and
alternate them; save the fills for the last bar of four or eight.


6. From a loop to a song
------------------------

A song is the loop changing over time. The demo songs change something every bar or two:
patterns, mutes, levels and knobs. What they do, counted over the 16 songs:

- Every song changes patterns as it goes, many of them every one or two bars.
- Every song has something playing in its first two bars. Half of them start with drums;
  the others bring the drums in after 4 to 12 bars (one after 28). The parts mostly enter
  after a multiple of 4 bars.
- Twelve songs mute and unmute machines with the machine switch ("enabled" on the machine's
  track; the change waits for the next bar line: an event at "5.1" acts from bar 5), and all
  16 move the channels' levels, four of
  them starting a channel at 0 and bringing it in later.
- Fourteen or fifteen move each 303's cutoff, with thousands of events in a song: the knob is
  played like an instrument, recorded live. Most also move the 303s' resonance and env_mod
  (13 to 15 songs), the PCF's frequency (14) and the delay's feedback and sends (11 to 13).

Building a song this way:

- Let something new arrive every 4 or 8 bars. An intro can be the drums alone or a 303
  alone, but not for long.
- Mark a section with a pattern change on the bar line and a fill in the bar before it.
- A break: take the kick away (a pattern without "bd", or the machine switch "enabled" false
  on its track; the mixer channel's switch cannot change in a song) for 4 or 8 bars,
  and let the bass or the delay carry the space. Bring the kick back on a section line.
- Filter sweeps: cutoff events on the 303's track. One event a bar is a slow opening; for a
  smooth sweep write one every step or every 32nd ("5.3+"). Close it again before the next
  section so the opening can come back.

A riser before a return. The bars before a section comes back can build: more notes bar by
bar (a snare roll in 16ths, the hats from 8ths to 16ths), the 303's cutoff rising over them,
the delay's feedback going up. Keep the riser's last bar under the level of the bar that
returns, or the return sounds like a step down: measure both with orb levels (section 10).
Resonant accented notes and loud snares stack up there: an accented 303 note at an accent of
100 peaks 9 dB above a plain one, a 909 snare written "X" with an accent peaks at -4.1 dBFS
alone, and hits on one step add up (section 9), so a roll of accented "X" snares under an
accented acid line clips easily.

Ending. The render stops at the loop's end and cuts off whatever still sounds: the delay's
echoes, a long cymbal, a held note. To end cleanly, let the parts stop a bar or more before
the end, switch the machines off at the end position (their machine switches, "enabled"
false) and turn the loop off: with the loop on, the file's last frames already hold the
start of the loop's first hits (orb help song-json, section 2.3), which suits a file meant
to loop. Let the delay ring out in the empty bars. Each echo is quieter than the one before
by 20 x log10(feedback / 127) dB:

    feedback   each echo   echoes to fall 60 dB   at 3 steps and 126 BPM
       40      -10.0 dB             6                  2 seconds
       64       -6.0 dB            10                  4 seconds
       92       -2.8 dB            21                  8 seconds
      112       -1.1 dB            55                 20 seconds
      127        0 dB           never

A break in bars 9 to 12 of the first song, with a longer delay in it, merged onto first.rbs.
The document gives the 909's whole track and the delay's track again, because a track given
replaces the base song's:

    orb from-json break.json --merge-onto first.rbs -o break.rbs

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "patterns": {
    "909": {
      "B1": {"shuffle": true, "lanes": {
        "cp": ".... X... .... X...",
        "ch": "x.x. x.x. x.x. x.xx"
      }}
    }
  },
  "song": {
    "909": {
      "1.1": {"enabled": true, "pattern": "A3"},
      "5.1": {"pattern": "A1"},
      "8.1": {"pattern": "A2"},
      "9.1": {"pattern": "B1"},
      "12.1": {"pattern": "A2"},
      "13.1": {"pattern": "A1"},
      "16.1": {"pattern": "A2"}
    },
    "delay": {
      "1.1": {"steps": 3, "feedback": 55},
      "9.1": {"feedback": 85},
      "13.1": {"feedback": 55}
    }
  }
}
```


7. The effects as instruments
-----------------------------

The delay. A send to the delay doubles the notes in time. The send counts after the
channel's level, in its steps of 0.37 dB: the first echo is as loud as the dry sound at 127,
6 dB under it at 110, 10 dB at 100, 14 dB at 90, 25 dB at 60 and 32 dB at 40, where it is
hardly heard. For an echo you hear, start between 90 and 120. Three sixteenths (a dotted 8th) is
the demo songs' favorite: 10 of the 16 start with it, most with a feedback near 60. A short
arpeggio on a 303 with a long feedback lets the notes pile up into a chord, which leaves the
other 303 free for the bass. A feedback of 127 repeats for ever: with a delay of 16 steps
(one bar, at tempos above about 81 BPM, since the delay is at most about 3 seconds), let a
bar into the delay, turn the send down, and it loops that bar under the rest; turn the
feedback down to end it. Move the send and the feedback with song events to throw single
notes into the delay.

The PCF. The pattern-controlled filter opens and closes in one of 55 rhythms ("wave") on the
one channel the mixer gives it. On a held note it turns one long sound into a rhythm (section
8); on a drum machine it makes the hats and claps move. "frequency" is where the filter
rests between hits: on a bass note, up to about 30 it lets little more than the fundamental
through, around 50 the first harmonics, from about 70 nearly everything. Each hit opens it
by "amount" and closes again with "decay".

What the PCF does not do is make a sound brighter than the channel gives it: it only takes
away. On the held-note example of section 8 (a "Cv" at cutoff 100 and env_mod 0, which
reads 200 Hz in orb levels' "bright" without the PCF), the PCF opened with frequency 70 to
127 left it near 200 Hz and 4 dB quieter, and at frequency 30 it read 53 Hz. With wave 5
hitting on every 16th at decay 60, a sweep of the frequency from 30 to 80 even made it
duller, 520 down to 205 Hz: the hits open the filter further above a low resting point.
The resonance also makes the level follow the frequency: with amount 0 and resonance 80 the
same note read -30.6 dBFS at frequency 30, -28.6 at 50 and -34.1 from 70 up. And a wave that
hits on every 16th, such as 5 (or one on every 32nd, 34 or 41), gives no rhythm you can
hear at any decay, since the filter never has time to close: under 1 dB from one 16th to the
next, against about 5 dB for waves 0, 2 and 24 at the same settings. For a sound that
brightens, as in a riser, sweep the 303's own cutoff (and env_mod) on notes that start again:
16th notes at cutoff 20, 60 and 100 read 295, 455 and 692 Hz.

Bandpass clips. In "bandpass" mode a high "amount" makes the filter ring far above the
signal: a held 303 note at the channel's level 100 peaked at full scale and clipped with
amount 96 or 127 (resonance 100, frequency 10), while amount 64 peaked at -10.4 dBFS and
the "lowpass" mode at amount 127 stayed near -12 to -16 dBFS at any resonance. Use bandpass
with an amount of 64 or less, or lower the channel's level (at 60 it no longer clipped),
and check for "CLIPS" (section 10).

Some waves, as the steps of a bar of 16ths where the filter opens ("X" a strong hit, "x" a
weak one; a wave shorter than a bar repeats across the bar lines):

    0   X... .... .... ....     once a bar
    1   X... .... X... ....     every half bar
    2   X... X... X... X...     every beat
    3   X..X ..X. .X.. X..X     every three 16ths, against the beat
    4   X.X. X.X. X.X. X.X.     every 8th
    5   XXXX XXXX XXXX XXXX     every 16th
    6   X..X X..X X..X X..X
    8   X.X. .X.. X..X ..X.
    9   .X.. X..X .X.X ..X.
    10  XX.. X.XX .X.X X.X.
    24  X.X. X..X x..X Xx..     the default
    41  every 32nd note; 34 every 32nd, strong and weak in turn
    53  one slow swell over four bars, in 8ths


The distortion. It adds grit to the channels whose "dist" is on and makes a 303 cut
through. "amount" is the drive: on an acid line, the gap between the peak and the RMS that
orb levels shows (section 10) shrinks from 18 dB at amount 0 to 7 dB at 70 and 2.5 dB at 127
(shape 0): the sound gets harsher and flatter. "shape" 0 is a hard clipper; higher shapes
saturate sooner, so at a low amount they already flatten more (6 dB at amount 0, shape 64).
Even at amount 0 it changes the sound, and it changes the level: measure the channel again
after turning it on. A start for an acid lead: amount 32, shape 32, then more amount for
more bite.

The compressor. It evens out the level of what it is placed on: the whole mix on the master, or
one machine on its channel. "amount" is how much it acts, from nothing at 0 to all at 127; a
higher "threshold" leaves a quieter result. Near 0 the threshold lifts quiet passages so far
that the output clips: on the first song, threshold 0 with amount 70 or more sent the peaks to
full scale. A start for the master: amount 127, threshold 32. It acts more between bars than
within one: on the first song it brought the bars' RMS values (orb levels) from a spread of 3.6
dB to 1.8 dB, while each bar's gap between peak and RMS stayed about the same. In a song both
effects are placed with "mixer" events at "1.1".


8. Tricks
---------

A 32-step line. A pattern holds 16 steps. For a two-bar line, write it as two patterns and
change between them every bar on the song track: "1.1" "A1", "2.1" "A2", "3.1" "A1" and so
on. Merged onto the first song, an acid line of 32 steps on the second 303:

    orb from-json long.json --merge-onto first.rbs -o long.rbs

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "patterns": {
    "303-2": {
      "B1": {"steps": ["C", ".", "C^~", "A#", "G!", ".", "F~", "D#",
                       "C", "C^!", ".", "G~", "F", "D#~", "C", "."]},
      "B2": {"steps": ["D#!", ".", "F~", "G", "A#~", "C^", ".", "G",
                       "F!", "D#~", "C", ".", "A#v~", "C", "G!", "."]}
    }
  },
  "song": {
    "303-2": {
      "1.1": {"enabled": false, "pattern": "B1", "cutoff": 50, "resonance": 110,
              "env_mod": 75, "decay": 40, "accent": 100},
      "9.1": {"enabled": true},
      "10.1": {"pattern": "B2"},
      "11.1": {"pattern": "B1"},
      "12.1": {"pattern": "B2"},
      "13.1": {"pattern": "B1"},
      "14.1": {"pattern": "B2"},
      "15.1": {"pattern": "B1"},
      "16.1": {"pattern": "B2"}
    }
  }
}
```

Rolls in 32nd notes. A step is a 16th note. For 32nds, double the tempo and write every part
at half speed: what was a 16th note takes two steps. Double the delay's steps with it, so that
the echo keeps its time.

Three beats to the bar. Give the patterns a length of 12 (three beats of four steps). In song
mode a 12-step pattern keeps cycling across the bar lines, and a pattern change waits for a
bar line, which only meets the 12-step cycle every 3 bars (orb help song-json, section 3). So
change patterns every 3 bars, and make the loop a multiple of 3 bars:

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "info": {"title": "Waltz"},
  "global": {"mode": "song", "tempo": 132, "loop": {"on": true, "start": "1.1", "end": "7.1"}},
  "patterns": {
    "808": {
      "A1": {"length": 12, "lanes": {
        "bd": "x... .... .... ....",
        "cp": ".... x... x... ....",
        "ch": "x.x. x.x. x.x. ...."
      }}
    },
    "303-1": {
      "A1": {"length": 12, "steps": ["C", ".", ".", ".", "G", ".", "D#", ".",
                                     "G", ".", "A#", ".", ".", ".", ".", "."]},
      "A2": {"length": 12, "steps": ["F", ".", ".", ".", "C^", ".", "G#", ".",
                                     "C^", ".", "D#", ".", ".", ".", ".", "."]}
    }
  },
  "song": {
    "303-1": {"1.1": {"enabled": true, "pattern": "A1", "cutoff": 45, "resonance": 50},
              "4.1": {"pattern": "A2"}},
    "303-2": {"1.1": {"enabled": false}},
    "808": {"1.1": {"enabled": true, "pattern": "A1", "clap_selector": 1}},
    "909": {"1.1": {"enabled": false}}
  }
}
```

Tuned toms. The toms' tuning knobs are in semitones of their own: on the 808, 16 steps of
"low_tom_tuning" (and the mid and high) make a semitone, and 64 is the sound's own pitch, so
the range is about 4 semitones down to 4 up; on the 909, 12 steps of "low_tom_tune" make a
semitone, 64 is the sound's own pitch, and the range is about 5 down to 5 up. A tom's tuning
can change at any position, and each hit plays at the tuning it finds, so one tom can play a
melody. On the 909, the tunings 4, 40, 64, 100 and 124 are a minor pentatonic scale (5 and 2
semitones down, the root, 3 and 5 up):

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "info": {"title": "Tom Tune"},
  "global": {"mode": "song", "tempo": 112, "loop": {"on": true, "start": "1.1", "end": "3.1"}},
  "patterns": {
    "909": {
      "A1": {"lanes": {
        "bd": "X... .... X... ....",
        "lt": "x..x ..x. x.x. .x..",
        "ch": "x.x. x.x. x.x. x.x."
      }}
    }
  },
  "song": {
    "909": {
      "1.1": {"enabled": true, "pattern": "A1", "low_tom_tune": 64, "low_tom_decay": 90},
      "1.4": {"low_tom_tune": 100},
      "1.7": {"low_tom_tune": 124},
      "1.9": {"low_tom_tune": 100},
      "1.11": {"low_tom_tune": 64},
      "1.14": {"low_tom_tune": 40},
      "2.1": {"low_tom_tune": 4},
      "2.4": {"low_tom_tune": 40},
      "2.7": {"low_tom_tune": 64},
      "2.11": {"low_tom_tune": 100}
    },
    "303-1": {"1.1": {"enabled": false}},
    "303-2": {"1.1": {"enabled": false}},
    "808": {"1.1": {"enabled": false}}
  }
}
```

A held note with a rhythm. Tie one note through the bar (a slide on every step) and put the
PCF on its channel: the filter's rhythm chops the held note into a pattern, and the 303 keeps
time while playing a single note. How deep the gaps between the hits are depends most on
"frequency", where the filter rests, against the note's pitch. Measured on a held A (110 Hz)
with wave 24, resonance 100 and amount 127, as the spread between the loudest and the
quietest 16th of a bar:

    frequency   decay 40   decay 70   decay 127
       10        31 dB      35 dB      34 dB      separate stabs
       30        10 dB      11 dB       2 dB      a pulse
       50         3 dB       5 dB       4 dB      a gentle movement
       70         2 dB       3 dB       2 dB      hardly any

At frequency 10 the decay changes little: the note becomes stabs. On the low "Cv" of the
example below the same settings leave 12 dB, because its 33 Hz fundamental passes the
resting filter. Raise "frequency" for a held sound that pulses rather than stops. The PCF
does not brighten the note (section 7): for that, use the 303's cutoff.

```json
{
  "$schema": "https://pingw33n.github.io/OpenRB-338/schema/song-v1.json",
  "info": {"title": "Held Note"},
  "global": {"mode": "song", "tempo": 120, "loop": {"on": true, "start": "1.1", "end": "5.1"}},
  "patterns": {
    "303-1": {
      "A1": {"steps": ["Cv~", "Cv~", "Cv~", "Cv~", "Cv~", "Cv~", "Cv~", "Cv~",
                       "Cv~", "Cv~", "Cv~", "Cv~", "Cv~", "Cv~", "Cv~", "Cv~"]}
    },
    "909": {"A1": {"lanes": {"bd": "X... X... X... X..."}}}
  },
  "song": {
    "mixer": {"1.1": {"pcf": "303-1"}},
    "pcf": {"1.1": {"enabled": true, "wave": 24, "frequency": 10, "resonance": 100,
                    "amount": 127, "decay": 40, "mode": "lowpass"}},
    "303-1": {"1.1": {"enabled": true, "pattern": "A1", "cutoff": 100, "resonance": 30,
                      "env_mod": 0}},
    "303-2": {"1.1": {"enabled": false}},
    "808": {"1.1": {"enabled": false}},
    "909": {"1.1": {"enabled": true, "pattern": "A1"}}
  }
}
```

Try other waves: each of the 55 is a different rhythm. In a break, a held note at frequency
10 is a rhythm of stabs, not a bass under it: to keep the low end, raise "frequency" to 30 or
more; for a thinner break, play the note an octave up as well.


9. Mixing
---------

A step of a channel's level or of the master is 0.37 dB at every point of the range, so 10
steps are almost 4 dB and 27 are 10 dB (orb help song-json, section 2.4). A drum instrument's
own level (bass_level and the like) is squared instead: from 100 to 127 is 4.1 dB, from 100 to
64 is 7.8 dB down, and halving it takes 12 dB off (section 2.6 there). In the demo songs the
master is 100 in 10 of the 16 (70 to 106 in the others), and the channels mostly start between
80 and 127. Start from 100 everywhere, then:

- Make one thing the loudest: the kick, or the bass in a song with no kick. Fit the rest
  around it, a few steps at a time. Judge a drum by its peak, since its hits are short, and a
  part that sounds all the time, such as a 303 line, by its RMS; a solo render measured with
  orb levels (section 10) gives both. A 303 is peakier than it sounds: a held note peaks 9
  dB above its RMS, a line of 16th notes 14 to 17 dB and a line with rests 17 to 20 dB,
  against 21 dB for a 909 beat. So a bass whose peaks reach the kick's can sit 5 dB or more
  under the drums in RMS, which is what the ear follows.
- A part that plays all the time sets the floor of the whole song: keep it lower, so the
  parts above it are heard coming and going.
- Separate the two 303s by octave and by pan ("pan" on the "mixer" track), not only by level.
- The output clips hard at full scale. A render that distorts where you did not ask for it is
  too hot: lower the master, the loudest channel or the drums' "accent_level". Accents on every
  beat of a loud kick, or on a loud clap or snare, are the usual cause. (The demo songs are
  mixed hot, and most of them clip now and then.) Nothing clips before the output, so a
  master above 100 is fine while the peaks stay under full scale.
- Leave about 3 dB of headroom: aim the loudest peaks near -3 dBFS rather than trimming to
  the last dB. The 303's oscillator runs on without restarting at each note, so changing an
  earlier note shifts its waveform against the drums later on: each part measures the same,
  but where their peaks meet moves, and the mix's peak with it (0.3 dB in a short test, about
  2 dB in a long song).
- Send to the delay what has space around it; a delayed kick or bass muddies the low end.

The machines are not equally loud. The peak of single hits in dBFS, at the defaults (the
instrument's level 100, the channel's level 100, the master 100, no accent):

    808         bd -24.4  sd -16.8  lt -23.8  mt -22.9  ht -23.6  rs -23.7
                cp -25.1  cb -24.3  cy -24.5  oh -36.8  ch -32.7
    808, the selectors at 0: low, mid and high conga -24.8, -27.5, -24.9; claves -27.1;
                maracas -23.2
    909, "x"    bd -22.9  sd -21.6  lt -21.4  mt -22.2  ht -20.6  rs -22.7
                cp -16.6  ch -24.1  oh -21.2  cc -27.2  rc -27.6
    909, "X"    bd -14.9  sd -13.6  lt -13.5  mt -14.2  ht -12.7  rs -14.7
                cp  -8.7  ch -16.1  oh -13.2  cc -19.2  rc -19.6
    303         -18.1 for a bar of 16th notes at the default knobs

These are single hits. Hits on the same step add up: two equal hits can peak up to 6 dB
above one, so a kick, a clap and an accent on one step can clip where none does alone.

Quiet by nature: the 808's hi-hats (8 to 12 dB below its kick), its mid conga and claves,
and the 909's crash and ride (about 5 dB below its other sounds). Loud by nature: the 808's
snare and the 909's clap.

The kick ("bd", set by the bass knobs) shows the gap most. At the maximum (bass_level and
the channel's level 127) an 808 kick peaks at -10.3 dBFS, a 909 kick written "x" at -8.7 and
one written "X" at -0.8; of the 14 dB gained from the defaults, the channel's 27 steps give
10 and bass_level's 4. So a 909 whose kicks are "X" wants its channel about 26 steps (9.5
dB) below an 808's for the two kicks to match: the 808 at 127 and the 909 at about 100, or
the 909's kicks written "x". On the 808 the snare is about 8 dB above the kick and the
hi-hats 8 to 12 dB below it: start the 808's snare level lower and its hi-hat levels higher
than the rest. Then measure the mix (section 10).


10. Checking the result
-----------------------

Listen, if you can. The ear decides. After each change, render or play the bars around it
and listen before going on:

    orb render song.rbs -o part.wav --range 8:12
    orb play song.rbs --bar 8 --seconds 15

The first renders the bars 9.1 to 12.16, the second plays from 9.1 (section 1: --range and
--bar count bars from 0). Keep the render of the last version that sounded right, and play the
two one after the other: a change you cannot hear did nothing, or too little.

Measure. A program that cannot listen measures the render instead. `orb levels` renders the
song as `orb render` does (the same options for mods) and prints, for each bar, the peak and
the RMS in dBFS (0 is full scale) and the brightness, and marks a bar whose peak stays below
-60 dBFS "silent" and a bar that reaches full scale "CLIPS":

    orb levels song.rbs

It also reads a render, a .wav or a .flac of 16-bit stereo samples at 44.1 kHz, given the
tempo: `orb levels song.wav --tempo 126`. Its options, each described in `orb levels --help`:

    --steps                the RMS of each 16th of the bar, after the brightness
    --range 8:12           the bars 9 to 12 only, as in orb render
    --solo 303-2           one machine alone: 303-1, 303-2, 808 or 909
    --sections 1:8,9:24    one line per range of bars instead of one per bar
    --json                 the same numbers as JSON, for a program

The bars are song positions, from 1: with --range 8:12 the lines are the bars 9 to 12 (a
render read from a file starts at bar 1). Hits and notes start up to 63 frames before their
time (orb help song-json, section 2.3), so each bar is measured from 64 frames before its
start: a hit on the first step of the next bar then counts in its own bar, and a bar before
an entry still reads "silent". Measure the same range of both versions, or the whole loop of
both: a range starts from a fresh engine (section 1). What the numbers show:

- Silence shows as "silent" bars: a song with no notes, its machines off or a level at 0
  still renders a file of the right length.
- A change that did nothing leaves every number as it was: measure the last good render and
  the new one, and compare the two lists. (A very small change can round to the same
  numbers; then check where the value is, below.)
- A part coming in or going out shows as a step in the RMS at its bar.
- What a bar hides, the 16ths show (`orb levels song.rbs --steps`): the PCF's rhythm, an echo
  landing between the notes, a first note that is louder than the rest, or a change on a bar
  line that arrives late (orb help song-json, section 6). On the held-note example of
  section 8 each bar reads, from its first 16th, -25 -33 -30 -36 -23 ...: the filter's hits
  and the gaps between them.
- A filter that opens shows in "bright", not in the RMS. "bright" is the frequency of a sine
  wave as steep as the bar's sound: a closed filter brings it down, an open one up. On the
  first song's acid line alone, whose cutoff rises from 25 to 85 over bars 9 to 13, the RMS
  stayed at -33 dBFS while "bright" rose from 562 to 1367 Hz. Read it on a solo render: in a
  full mix the hi-hats set it.
- Clipping shows as "CLIPS" bars: lower the master, the loudest channel or an
  "accent_level" (section 9).

Sections and solos. To judge a whole part, give the ranges of bars: `orb levels song.rbs
--sections 1:8,9:24` prints one line for the bars 1 to 8 (both ends count) and one for the
bars 9 to 24, each with the peak and the RMS of the whole range. To measure one part alone,
render with the other channels off: for the first song's acid line,

    orb levels first.rbs --solo 303-2

The solo is the song with the other channels' switches off in "mixer" (the song itself is not
changed).

Any other audio tool measures the same render too: render a .wav, or a .flac (lossless and
smaller) or an .ogg to listen to and to share (`orb render` picks the format by the
extension), and read it with the tool you have.

If ffmpeg is installed, it gives a summary of the whole file; nothing here needs it. The
first prints the peak and the mean level, the second the silent stretches:

    ffmpeg -i song.wav -af volumedetect -f null -
    ffmpeg -i song.wav -af silencedetect -f null -

Check what plays. `orb info song.rbs` shows the mode, the tempo, the loop and the position of
the last song event ("Last event: 7.4"). A song in pattern mode plays the selected patterns over
and over and ignores the song tracks; a loop that ends too early renders too little, and the
events after its end are not in the render.

Check where a value is. When a change makes no difference, the usual cause is a value written
only under "devices", "mixer" or "effects" of a song in song mode: those are pattern mode's
values, and the song plays its tracks' values instead. `orb to-json song.rbs` writes back what
the song holds: look for the value under "song", on the track of the machine that plays it,
at or before the bars you listen to. An event on the other 303's track, or a pattern that no
track selects, are the other common slips.


Based on a cookbook by gaolivaresm.
