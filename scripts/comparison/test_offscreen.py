"""Incomplete edits, PTY exchanges and timing receipts must never pass as a soak."""

from pathlib import Path
import tempfile
import unittest
from offscreen import checkpoints, profile


class Profiles(unittest.TestCase):
    def test_candidate_ignores_regular_profile(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "state").mkdir()
            rc1 = {"entry": "beak.rc1.main"}
            self.assertEqual(profile(root, {}), Path("state"))
            self.assertEqual(profile(root, rc1), Path("home/Library/Application Support/Beak Blood RC1"))
            with self.assertRaises(ValueError):
                profile(root, {"entry": "other.main"})
            (root / "state/changed").touch()
            with self.assertRaises(ValueError):
                profile(root, rc1)


class Clocks(unittest.TestCase):
    raw = """OFFSCREEN 0 950.9 0 29 12004 250 15400 15600 12000
OFFSCREEN 1 960.9 130 29 12005 251 15401 15600 14000
OFFSCREEN 2 970.9 260 30 12006 252 15402 15600 37000
saved PNG: fixture (ok)
frames: 323 paint, 1 relayout, 2 rebuild
"""

    def test_valid(self):
        actual = checkpoints(self.raw, "terminal", 2, 40)
        self.assertEqual(actual["seconds"], 20)
        self.assertEqual(actual["cpu_ms"], 1)
        self.assertEqual(actual["wheels_posted"], 260)
        self.assertEqual(actual["fds"], [29, 29, 30])
        self.assertEqual(actual["frames"], 326)
        self.assertEqual(actual, checkpoints(self.raw, "editor", 2, 40))

    def test_reject(self):
        for old, new in (("OFFSCREEN 1", "OFFSCREEN 0"), ("OFFSCREEN 2", ""),
                         ("260", "259"), ("37000", "100"), ("970.9", "975.4"),
                         ("15600", "11200"), (" (ok)", ""), ("323 paint", "5 paint"),
                         (" 29 ", "  0 "), (" 251 ", " ")):
            with self.assertRaises(ValueError, msg=old):
                checkpoints(self.raw.replace(old, new), "terminal", 2, 40)
        for args in (("editor", 2880, 40), ("terminal", 2, 0), ("output", 2, 40)):
            with self.assertRaises(ValueError):
                checkpoints(self.raw, *args)

    def test_output_only(self):
        data = checkpoints(self.raw.replace(" 130 ", " 0 ").replace(" 260 ", " 0 "),
                           "output", 2, 40)
        self.assertEqual(data["wheels_posted"], 0)


if __name__ == "__main__":
    unittest.main()
