#!/usr/bin/env python3
"""A ReBirth song as a REAPER project that rebuilds ReBirth's mixer and effects with
OpenRB-338's per-device outputs and its effect plugins (task-351, docs/plugin.md section 14).

    reaper_chain.py SONG.rbs [SONG.rbs ...] [-o DIR] [--stems]

Writes DIR/NAME.RPP for each song (DIR defaults to target/reaper_chain under the repository).
The projects are made by orb-plugin's `reaper_chain` example (crates/orb-plugin/tests/
reaper/chain.rs), which this runs through cargo; `--stems` also renders each device's track.

A song is an RBS 4.x song in song mode whose devices play one pattern each: the instrument
plays it in Latch Pattern Mode from the project's start, its inserts and delay off and every
channel out of the Mix; each device's output goes through the Distortion, the PCF and the
Compressor with the channel's level and pan, then a Delay; the master has the Compressor and
the master level. The mixer's and the effects' song-track changes become automation.

Open a project in REAPER with the bundle installed (`cargo xtask bundle orb-plugin --release`,
then copy target/bundled/OpenRB-338.vst3 to ~/Library/Audio/Plug-Ins/VST3 on macOS) and play
or render it; File > Render, or `REAPER -renderproject NAME.RPP`, writes out/Master.wav.
"""
import argparse
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("songs", nargs="+", help="RBS 4.x songs in song mode")
    ap.add_argument("-o", "--out", default=os.path.join(ROOT, "target", "reaper_chain"),
                    help="the folder of the projects")
    ap.add_argument("--stems", action="store_true", help="also render each device's track")
    a = ap.parse_args(argv)
    os.makedirs(a.out, exist_ok=True)
    subprocess.check_call(["cargo", "build", "--release", "-q", "-p", "orb-plugin",
                           "--example", "reaper_chain"], cwd=ROOT)
    target = os.environ.get("CARGO_TARGET_DIR", os.path.join(ROOT, "target"))
    exe = os.path.join(target, "release", "examples", "reaper_chain")
    if sys.platform == "win32":
        exe += ".exe"
    for song in a.songs:
        name = os.path.splitext(os.path.basename(song))[0]
        cmd = [exe, os.path.abspath(song), "-o", os.path.join(a.out, name + ".RPP")]
        if a.stems:
            cmd.append("--stems")
        subprocess.check_call(cmd)
    return 0


if __name__ == "__main__":
    sys.exit(main())
