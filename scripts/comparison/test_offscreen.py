"""Incomplete edits, PTY exchanges and timing receipts must never pass as a soak."""

import hashlib
from pathlib import Path
import tempfile
import unittest
from offscreen import checkpoints, endpoints, growth, painted, profile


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


class Evidence(unittest.TestCase):
    def test_completions_must_span_each_cycle(self):
        raw = "METAL 0 10 0\nMETAL 1 50 0\nMETAL 2 120 0\n"
        self.assertEqual(painted(raw, 2, "editor"), [10, 50, 120])
        for bad in [raw.replace("50", "28"), raw.replace("50", "111"), raw[18:],
                    raw.replace("120 0", "120 1")]:
            with self.assertRaises(ValueError):
                painted(bad, 2, "terminal")

    def test_growth(self):
        units = 2880
        data = {k: [v] * (units+1) for k, v in
                zip(("fds", "heap", "blocks", "footprint"), (30, 45_000_000, 78000, 62_000_000))}
        self.assertIsNone(growth(data, 3))
        data["heap"][0] = 4_000_000
        data["fds"][-30:-29] = [32]
        self.assertEqual(growth(data, units)["start"], 180)
        for k, rate in [("fds", 1), ("heap", 4096), ("blocks", 6), ("footprint", 8192)]:
            leaking = {**data, k: [v + i*rate for i, v in enumerate(data[k])]}
            with self.assertRaisesRegex(ValueError, k):
                growth(leaking, units)
        data["fds"][1200:1320] = [36] * 120
        with self.assertRaisesRegex(ValueError, "fds"):
            growth(data, units)

    def test_snapshots_and_pixels(self):
        original = "q" * 355
        base = hashlib.sha256(original.encode()).hexdigest()
        observed, raw = "", ""
        for i in [1, 2]:
            want = original[:348] + "a" * i + original[348:]
            draft = hashlib.sha256(want.encode()).hexdigest()
            for phase, y in enumerate((1560, 0)):
                observed += f"{i} {phase} 12 {y} {348+i} {base} {draft}\n"
                raw += f"GUTTER {i} {phase} {i*10 + phase*3 + 2.55} {i*100 + 50*phase} 7\n"
        down = (b"\xff\x00\x00\xff" + bytes(6)) * 240
        up = (b"\xff" + bytes(9)) * 240
        pictures = (down + up) * 2
        args = ("OFFSCREEN 0 10\nOFFSCREEN 1 20\nOFFSCREEN 2 30\n" + raw,
                observed, pictures, original, [50, 175, 275])
        self.assertEqual(endpoints(*args)["endpoints"], 4)
        for ix, bad in [
            (0, args[0].replace("100 7", "60 7")), (1, observed.replace("1560", "1500")),
            (1, observed.replace("349 ", "348 ")), (1, observed.replace(base, "a" * 64)),
            (1, observed.replace(draft, base)), (2, down * 4), (2, pictures[:2400]),
            (2, pictures[:-1] + b"\x01"), (2, (up + down) * 2),
        ]:
            changed = list(args)
            changed[ix] = bad
            with self.assertRaises(ValueError):
                endpoints(*changed)


if __name__ == "__main__":
    unittest.main()
