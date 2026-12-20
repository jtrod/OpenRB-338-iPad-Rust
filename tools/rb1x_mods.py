#!/usr/bin/python3
"""Reconverts the user's ReBirth 1.x mods from their original executables (task-368).

    rb1x_mods.py --archive ARCHIVE --mods MODS -o OUT [--rebirth15 ReBirth.exe] [--orb PATH]

ARCHIVE is "ReBirth 1.5 mods (rebirth.cz) + sources.zip" (or the folder it unpacks to): one zip
per mod, each holding the mod's patched ReBirth 1.x .exe (and the earlier extraction of its
resources, which is not used). MODS is the folder of the earlier conversions, the recrypted
"(1.x) <name>.rbm" files: each one's description names its original ("Original: <exe>, <date>."),
which pairs it with an .exe of the archive (by name, ignoring case).

For each pair, `orb mod pack-1x --exe EXE --like MOD -o OUT/<same file name>` writes the
reconverted mod: the panel bitmaps at the exe's own sizes, unscaled, its samples byte for byte,
and the earlier conversion's name, description, URLs and Demo.rbs (docs/rbm.md 17.4). With
--rebirth15, `orb mod pack-standard-1x` also writes "(1.x) Standard ReBirth.rbm".

The .exe files are only read as data (their resources); nothing is run but orb. Every zip is
read in memory with zipfile and only the .exe is written, to a temporary folder. The tool
prints each mod written and, at the end, the sources no mod names and the mods with no source;
it exits 1 when a conversion fails. Stdlib only.
"""
import argparse
import io
import os
import re
import subprocess
import sys
import tempfile
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ORIGINAL = re.compile(r"Original: (.+?\.exe), ", re.IGNORECASE)


def find_orb(orb):
    """The orb binary: `orb` if given, else target/release/orb after a release build."""
    if orb:
        return orb
    subprocess.run(["cargo", "build", "--release", "-q", "-p", "orb-cli"], cwd=ROOT, check=True)
    return os.path.join(ROOT, "target", "release", "orb" + (".exe" if os.name == "nt" else ""))


def inner_zips(archive):
    """[(name, bytes)] of the per-mod zips of the archive (a .zip or a folder)."""
    if os.path.isdir(archive):
        out = []
        for root, _, files in os.walk(archive):
            for f in sorted(files):
                if f.lower().endswith(".zip"):
                    with open(os.path.join(root, f), "rb") as fh:
                        out.append((f, fh.read()))
        return sorted(out)
    with zipfile.ZipFile(archive) as z:
        return sorted((os.path.basename(n), z.read(n)) for n in z.namelist()
                      if n.lower().endswith(".zip"))


def exes(zip_bytes):
    """{exe file name: bytes} of the .exe files at any depth of one mod's zip."""
    with zipfile.ZipFile(io.BytesIO(zip_bytes)) as z:
        return {os.path.basename(n): z.read(n) for n in z.namelist()
                if n.lower().endswith(".exe")}


def original_of(orb, mod, tmp):
    """The original's .exe name in a recrypted mod's description, or None."""
    out = os.path.join(tmp, "unpack-" + os.path.basename(mod))
    subprocess.run([orb, "mod", "unpack", mod, "-o", out], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    with open(os.path.join(out, "mod.toml"), encoding="utf-8") as f:
        m = ORIGINAL.search(f.read())
    return m.group(1) if m else None


def pair(sources, originals):
    """Pairs the archive's exes with the mods. `sources`: {zip name: [exe name]};
    `originals`: {mod file: exe name or None}. Returns ([(mod file, zip name, exe name)],
    unmatched zips, unmatched mods)."""
    by_exe = {}
    for zname, names in sorted(sources.items()):
        for e in names:
            by_exe.setdefault(e.lower(), []).append((zname, e))

    def common(a, b):
        n = 0
        while n < min(len(a), len(b)) and a[n] == b[n]:
            n += 1
        return n

    pairs, used = [], set()
    for mod, exe in sorted(originals.items()):
        hits = by_exe.get(exe.lower(), []) if exe else []
        if hits:
            # several zips with the exe: the one whose name starts most like the mod's
            stem = mod[len("(1.x) "):].lower()
            hit = max(hits, key=lambda h: (common(h[0].lower(), stem), h[0]))
            pairs.append((mod, hit[0], hit[1]))
            used.add(hit[0])
    lonely_mods = sorted(m for m in originals if m not in {p[0] for p in pairs})
    lonely_zips = sorted(z for z in sources if z not in used)
    return pairs, lonely_zips, lonely_mods


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--archive", required=True, help="the archive of 1.x mods (.zip or folder)")
    ap.add_argument("--mods", required=True, help="the folder of the earlier conversions")
    ap.add_argument("-o", "--out", required=True, help="the folder to write the mods to")
    ap.add_argument("--rebirth15", help="ReBirth 1.5's ReBirth.exe: also write the standard mod")
    ap.add_argument("--orb", help="the orb binary (default: build target/release/orb)")
    a = ap.parse_args(argv)
    orb = find_orb(a.orb)
    os.makedirs(a.out, exist_ok=True)
    zips = dict(inner_zips(a.archive))
    sources = {z: sorted(exes(b)) for z, b in zips.items()}
    failed = 0
    with tempfile.TemporaryDirectory() as tmp:
        mods = sorted(f for f in os.listdir(a.mods)
                      if f.startswith("(1.x) ") and f.lower().endswith(".rbm")
                      and f != "(1.x) Standard ReBirth.rbm")
        originals = {m: original_of(orb, os.path.join(a.mods, m), tmp) for m in mods}
        pairs, lonely_zips, lonely_mods = pair(sources, originals)
        for mod, zname, exe in pairs:
            path = os.path.join(tmp, "exe", zname, exe)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "wb") as f:
                f.write(exes(zips[zname])[exe])
            r = subprocess.run([orb, "mod", "pack-1x", "--exe", path,
                                "--like", os.path.join(a.mods, mod),
                                "-o", os.path.join(a.out, mod)],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            print("%s <- %s/%s: %s" % (mod, zname, exe, r.stderr.strip().split("\n")[-1]))
            failed += r.returncode != 0
        if a.rebirth15:
            out = os.path.join(a.out, "(1.x) Standard ReBirth.rbm")
            r = subprocess.run([orb, "mod", "pack-standard-1x", "--rebirth-exe", a.rebirth15,
                                "-o", out], stderr=subprocess.PIPE, text=True)
            print(r.stderr.strip())
            failed += r.returncode != 0
    for z in lonely_zips:
        print("no mod names the source %s (%s)" % (z, ", ".join(sources[z]) or "no .exe"))
    for m in lonely_mods:
        print("no source for the mod %s (its original: %s)" % (m, originals[m]))
    print("%d converted, %d failed" % (len(pairs) - failed, failed))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
