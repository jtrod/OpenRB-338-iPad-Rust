#!/usr/bin/env python3
"""Writes the JSON Schemas of the song and the clipboard documents (task-319, docs/song_json.md):
schema/song-v1.json and schema/pattern-v1.json, from the tables below. The names must agree with
crates/rbs/src/json.rs; crates/orb-cli/tests/songjson.rs validates every to-json document of the
corpus against the files and runs this script with --check.

    tools/song_schema.py            # rewrite the two files
    tools/song_schema.py --check    # exit 1 when a file is not what this script writes
"""
import argparse
import itertools
import json
import os
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
BASE = "https://pingw33n.github.io/OpenRB-338/schema/"
SONG, PAT = BASE + "song-v1.json", BASE + "pattern-v1.json"
TR808 = ["enabled","pattern","accent_level","bass_level","bass_tone","bass_decay","snare_level","snare_tone","snare_snappy","low_tom_level","low_tom_tuning","low_tom_selector","mid_tom_level","mid_tom_tuning","mid_tom_selector","hi_tom_level","hi_tom_tuning","hi_tom_selector","rim_shot_level","rim_shot_selector","clap_level","clap_selector","cow_bell_level","cymbal_level","cymbal_tone","cymbal_decay","open_hihat_level","open_hihat_decay","closed_hihat_level"]
TR909 = ["enabled","pattern","accent_level","bass_level","bass_tune","bass_attack","bass_decay","snare_level","snare_tune","snare_tone","snare_snappy","low_tom_level","low_tom_tune","low_tom_decay","mid_tom_level","mid_tom_tune","mid_tom_decay","hi_tom_level","hi_tom_tune","hi_tom_decay","rim_shot_level","clap_level","hihat_level","closed_hihat_decay","open_hihat_decay","crash_level","crash_tune","ride_level","ride_tune","flam_interval"]
DEV = ["303-1","303-2","808","909"]
L808 = ["ac","bd","sd","lt","mt","ht","rs","cp","cb","cy","oh","ch"]
L909 = ["ac","bd","sd","lt","mt","ht","rs","cp","ch","oh","cc","rc"]
# a note and each of the marks ^ v ! ~ at most once, in any order (the 64 orders spelled out:
# JSON Schema regexes have no back-references)
MARKS = "|".join("".join(p) for k in range(1, 5)
                 for p in itertools.permutations([r"\^", "v", "!", "~"], k))
STEP = r"^(\.|\.?(C#|D#|F#|G#|A#|Db|Eb|Gb|Ab|Bb|C'|[CDEFGAB])(" + MARKS + r")?)$"

def ref(n, f=""): return {"$ref": f + "#/$defs/" + n}
def byte(lo=0, hi=255): return {"type": "integer", "minimum": lo, "maximum": hi}
def anyof(*a): return {"anyOf": list(a)}
def lane(chars): return {"type": "string", "pattern": "^( *[%s]){16} *$" % chars}

pdefs = {
    "step303": {"type": "string", "pattern": STEP,
                "description": "A 303 step: [.]NOTE[^][v][!][~]. NOTE is C C# D D# E F F# G G# A A# B C' (or Db Eb Gb Ab Bb); ^ up an octave, v down an octave, ! accent, ~ slide; a leading . is a pause that keeps its note and marks; . alone is an empty pause."},
    "steps303": {"type": "array", "items": ref("step303"), "minItems": 16, "maxItems": 16},
    "lane808": dict(lane(".x"), description="16 steps: . off, x on; spaces are ignored."),
    "lane909": dict(lane(".xXfFg"), description="16 steps: . off, x low, X high, f low flam, F high flam, g the flam alone; spaces are ignored."),
    "lane909ac": anyof(
        dict(lane(".xX"), description="16 steps of the accent: . off, x byte 1, X byte 2 (the panel's accent)."),
        {"type": "array", "minItems": 16, "maxItems": 16,
         "items": anyof({"enum": [".", "x", "X"]}, byte()),
         "description": "16 steps, a number for an accent byte other than 0, 1, 2."}),
    "shuffle": {"type": "boolean"},
}
def lanes(names, kind):
    props = {n: (ref("lane909ac") if kind == "909" and n == "ac" else ref("lane" + kind)) for n in names}
    return {"type": "object", "properties": props, "additionalProperties": False}
pdefs["lanes808"] = lanes(L808, "808")
pdefs["lanes909"] = lanes(L909, "909")
def pattern(body, maxlen):
    props = {"length": byte(0, maxlen), "shuffle": ref("shuffle")}
    props.update(body)
    return {"type": "object", "properties": props, "additionalProperties": False}
pdefs["pattern303"] = pattern({"steps": ref("steps303")}, 255)
pdefs["pattern808"] = pattern({"lanes": ref("lanes808")}, 255)
pdefs["pattern909"] = pattern({"lanes": ref("lanes909")}, 255)
def clip(dev, body):
    props = {"$schema": {"const": PAT}, "device": {"const": dev}, "length": byte(1, 16), "shuffle": ref("shuffle")}
    props.update(body)
    return {"type": "object", "properties": props, "required": ["$schema", "device"], "additionalProperties": False}
pattern_schema = {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "$id": PAT,
    "title": "OpenRB-338 pattern (Edit > Copy Pattern)",
    "description": "One pattern of a 303, an 808 or a 909, the text of OpenRB-338's Edit > Copy Pattern. Without $schema and device it is the pattern object of a song document (song-v1.json). docs/song_json.md describes every field.",
    "oneOf": [clip("303", {"steps": ref("steps303")}), clip("808", {"lanes": ref("lanes808")}), clip("909", {"lanes": ref("lanes909")})],
    "$defs": pdefs,
}

B = ref("bool8"); K = ref("byte"); P = ref("patternName")
def names(*n): return anyof({"enum": list(n)}, ref("byte"))
sdefs = {
    "byte": byte(),
    "bool8": anyof({"type": "boolean"}, ref("byte")),
    "patternName": anyof({"type": "string", "pattern": "^[A-D][1-8]$"}, ref("byte")),
    "position": {"type": "string", "pattern": r"^[1-9][0-9]*\.([1-9]|1[0-6])\+?$",
                 "description": "bar.step: the bar from 1, the step 1 to 16 (a 16th note), + for the second 32nd of the step."},
}
def obj(props):
    return {"type": "object", "properties": props, "additionalProperties": False}
def params(nms, special):
    return obj({n: special.get(n, K) for n in nms})
dev303 = params(["enabled","pattern","tune","cutoff","resonance","env_mod","decay","accent","waveform"],
                {"enabled": B, "pattern": P, "waveform": names("saw", "square")})
dev808 = params(TR808, {"enabled": B, "pattern": P})
dev909 = params(TR909, {"enabled": B, "pattern": P})
effects = {
    "delay": params(["enabled","steps","mode","feedback","pan"], {"enabled": B, "mode": names("triplets","sixteenths")}),
    "pcf": params(["enabled","frequency","resonance","amount","wave","decay","mode"], {"enabled": B, "mode": names("bandpass","lowpass")}),
    "dist": params(["enabled","amount","shape"], {"enabled": B}),
    "comp": params(["enabled","amount","threshold"], {"enabled": B}),
}
channel = obj({"enabled": B, "level": K, "pan": K, "delay_send": K, "dist": B})
# the song tracks: the values the engine accepts
TB = anyof({"type": "boolean"}, byte(0, 1)); TK = byte(0, 127)
TP = anyof({"type": "string", "pattern": "^[A-D][1-8]$"}, byte(0, 31))
def tnames(*n): return anyof({"enum": list(n)}, byte(0, len(n) - 1))
def track(controls):
    ev = {"type": "object", "properties": controls, "additionalProperties": False, "minProperties": 1}
    return {"type": "object", "propertyNames": ref("position"), "additionalProperties": ev}
def tparams(nms, special): return {n: special.get(n, TK) for n in nms}
mixer_ctl = {"comp": tnames("off","master","303-1","303-2","808","909"), "pcf": tnames("off","303-1","303-2","808","909")}
for d in DEV:
    mixer_ctl.update({d + ".level": TK, d + ".pan": TK, d + ".delay_send": TK, d + ".dist": TB})
t303 = tparams(["enabled","pattern","tune","cutoff","resonance","env_mod","decay","accent","waveform"], {"enabled": TB, "pattern": TP, "waveform": tnames("saw","square")})
tracks = {
    "mixer": track(mixer_ctl), "303-1": track(t303), "303-2": track(t303),
    "808": track(tparams(TR808, {"enabled": TB, "pattern": TP})),
    "909": track(tparams(TR909, {"enabled": TB, "pattern": TP})),
    "delay": track(tparams(["enabled","steps","mode","feedback","pan"], {"enabled": TB, "steps": byte(1, 32), "mode": tnames("triplets","sixteenths")})),
    "dist": track(tparams(["enabled","amount","shape"], {"enabled": TB})),
    "pcf": track(tparams(["enabled","frequency","resonance","amount","wave","decay","mode"], {"enabled": TB, "mode": tnames("bandpass","lowpass")})),
    "comp": track(tparams(["enabled","amount","threshold"], {"enabled": TB})),
}
def banks(pref):
    return {"type": "object", "propertyNames": {"pattern": "^[A-D][1-8]$"}, "additionalProperties": {"$ref": PAT + "#/$defs/" + pref}}
def latin1(n): return {"type": "string", "maxLength": n, "pattern": "^[\\u0001-\\u00ff]*$"}
song_schema = {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "$id": SONG,
    "title": "OpenRB-338 song",
    "description": "A ReBirth RB-338 song as readable JSON (orb to-json, orb from-json). Every key but $schema may be omitted: it then takes a new song's value, or with orb from-json --merge-onto the base song's. docs/song_json.md describes every field.",
    "type": "object",
    "required": ["$schema"],
    "additionalProperties": False,
    "properties": {
        "$schema": {"const": SONG},
        "info": obj({"title": latin1(40), "text": dict(latin1(400), description="\\n is a line break"), "web_page": latin1(100), "show_on_open": B, "copyright": latin1(128)}),
        "mod": obj({"name": latin1(64), "ftp": latin1(200), "www": latin1(200)}),
        "global": obj({
            "mode": names("pattern", "song"),
            "tempo": {"type": "number", "exclusiveMinimum": 0, "description": "beats per minute, at most 3 decimals"},
            "shuffle": K, "vintage": B,
            "loop": obj({"on": B, "start": ref("position"), "end": ref("position")}),
        }),
        "mixer": obj({"master": K, "comp": names("off","master","303-1","303-2","808","909"), "pcf": names("off","303-1","303-2","808","909"),
                      "channels": obj({d: channel for d in DEV})}),
        "effects": obj(effects),
        "devices": obj({"303-1": dev303, "303-2": dev303, "808": dev808, "909": dev909}),
        "patterns": obj({"303-1": banks("pattern303"), "303-2": banks("pattern303"), "808": banks("pattern808"), "909": banks("pattern909")}),
        "song": obj(tracks),
    },
    "$defs": sdefs,
}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true", help="compare instead of writing")
    a = ap.parse_args(argv)
    stale = []
    for name, s in (("song-v1.json", song_schema), ("pattern-v1.json", pattern_schema)):
        path = os.path.join(ROOT, "schema", name)
        text = json.dumps(s, indent=2, ensure_ascii=False) + "\n"
        if a.check:
            with open(path, encoding="utf-8") as f:
                if f.read() != text:
                    stale.append(path)
        else:
            with open(path, "w", encoding="utf-8", newline="\n") as f:
                f.write(text)
    if stale:
        sys.exit("not what tools/song_schema.py writes (run it): " + ", ".join(stale))


if __name__ == "__main__":
    main()
