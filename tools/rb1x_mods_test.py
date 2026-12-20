"""Tests of rb1x_mods.py on synthetic archives (the real one is the user's and no test needs it:
the conversion's own code, `orb mod pack-1x`, is tested in crates/orb-cli)."""
import io
import os
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rb1x_mods  # noqa: E402


def zip_of(files):
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        for name, data in files.items():
            z.writestr(name, data)
    return b.getvalue()


class Rb1xModsTest(unittest.TestCase):
    def test_the_exes_of_an_archive_and_a_folder(self):
        inner = zip_of({"Alien Birth.exe": b"MZ1", "Alien Birth sources/1000.aif": b"x"})
        outer = zip_of({"mods/alien.zip": inner, "mods/notes.txt": b"n"})
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "a.zip")
            with open(path, "wb") as f:
                f.write(outer)
            self.assertEqual(rb1x_mods.inner_zips(path), [("alien.zip", inner)])
            os.mkdir(os.path.join(tmp, "dir"))
            with open(os.path.join(tmp, "dir", "alien.zip"), "wb") as f:
                f.write(inner)
            self.assertEqual(rb1x_mods.inner_zips(os.path.join(tmp, "dir")),
                             [("alien.zip", inner)])
        self.assertEqual(rb1x_mods.exes(inner), {"Alien Birth.exe": b"MZ1"})

    def test_the_original_line_names_the_exe(self):
        m = rb1x_mods.ORIGINAL.search('Original: RB339.EXE, 1998-02-02.\\r')
        self.assertEqual(m.group(1), "RB339.EXE")

    def test_pairing_ignores_case_and_prefers_the_closest_zip(self):
        sources = {"alien.zip": ["Alien Birth.exe"],
                   "rb33-industrial (cracked).zip": ["RB33i3o3iND.exe"],
                   "rb33i industrial (3o3ind).zip": ["RB33i3o3iND.exe"],
                   "rb33L (2).zip": ["RB-33L (2).exe"]}
        originals = {"(1.x) Alien Birth.rbm": "alien birth.EXE",
                     "(1.x) rb33i industrial (RB33i3o3iND).rbm": "RB33i3o3iND.exe",
                     "(1.x) Lost.rbm": "lost.exe",
                     "(1.x) NoLine.rbm": None}
        pairs, zips, mods = rb1x_mods.pair(sources, originals)
        self.assertEqual(pairs, [
            ("(1.x) Alien Birth.rbm", "alien.zip", "Alien Birth.exe"),
            ("(1.x) rb33i industrial (RB33i3o3iND).rbm", "rb33i industrial (3o3ind).zip",
             "RB33i3o3iND.exe"),
        ])
        self.assertEqual(zips, ["rb33-industrial (cracked).zip", "rb33L (2).zip"])
        self.assertEqual(mods, ["(1.x) Lost.rbm", "(1.x) NoLine.rbm"])


if __name__ == "__main__":
    unittest.main()
