"""Exercise the edited-line detector with artificial strips, without opening a window."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from first_key import LENGTH, WIDTH, evaluate, reference, samples, score


class PrivateDraft(unittest.TestCase):
    def test_exact_lengths_in_both_source_files(self):
        from first_key import LABEL, check_state, line_count, restore
        from projects import code, environment

        for bad in (True, 1800.0, 3200, "100000", -1):
            with self.assertRaises(ValueError):
                line_count(bad)
        for n in (1800, 100000):
            with tempfile.TemporaryDirectory() as d:
                root = Path(d)
                environment(root, root)
                files = {LABEL: code(line_count(n)).encode()}
                self.assertEqual(files[LABEL].count(b"\n"), n)
                original = restore(root, root / "files", files, 0)
                check_state(root, original, files, 0)
                wrong = {LABEL: files[LABEL][:-1]}
                with self.assertRaises(ValueError):
                    check_state(root, original, wrong, 0)

    def test_uses_the_private_profile_for_both_creation_and_replay(self):
        from first_key import LABEL, check_state, restore
        from projects import environment

        build = {"entry": "beak.rc1.main"}
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            environment(root, root)
            files = {LABEL: b"source"}
            original = restore(root, root, files, 0, build)
            self.assertEqual(len(check_state(root, original, files, 0, build)), 64)
            self.assertEqual(list((root / "state").iterdir()), [])
            self.assertEqual(len(list((root / "home").rglob("window-1.json"))), 1)
            with self.assertRaises(ValueError):
                check_state(root, original, files, 0)
            for sub in ("state", "ready"):
                file = root / sub / "unexpected"
                file.touch()
                with self.assertRaises(ValueError):
                    check_state(root, original, files, 0, build)
                file.unlink()


def strip(edited, offset=0, blink=False):
    image = bytearray(LENGTH)
    for y in range(14, 20):
        for x in range(20, 320, 3):
            image[y * WIDTH + offset + x] = 200 if edited else 10
    for y in range(34, 41):
        for x in range(12, 326):
            if (x + 5 * y) % 17 < 3:
                image[y * WIDTH + x + offset] = 150
    if blink:
        for y in range(8, 24):
            image[y * WIDTH + 53 + offset] = 255
    return bytes(image)


GEOMETRY = "OBS request 1.4 1180 760 15\nLAB mark end 3.5 0 0 0 0 0 0 0 1 1180 760 1.0\n"


def controls():
    return reference(
        [(0.8, strip(False, -2))],
        [(0.6, strip(False)), (0.7, strip(False, blink=True)),
         (1.3, strip(True, blink=True)), (2, strip(True))],
        1,
    )


class KeyObserver(unittest.TestCase):
    def test_rounding_and_blink(self):
        for x in range(-3, 4):
            images = [(0.7, strip(False, x, True)), (1.1, strip(True, x))]
            self.assertEqual(score(images, controls()), [[0.7, 1.0], [1.1, 0.0]])

    def test_caret_alone_does_not_count(self):
        with self.assertRaisesRegex(ValueError, "barely changed"):
            reference([(0.9, strip(False))], [(0.8, strip(False)), (1.3, strip(False, blink=True))], 1)

    def test_uncertain_or_disappearing_input_fails(self):
        row = dict(name="blood", block=0, begin=0.0, sent=1.0, first_key_ms=1000, delay=0)
        for images in (
            [(0.9, strip(True)), (1.3, strip(True))],
            [(1.2, strip(True)), (1.3, strip(False))],
            [(1.2, strip(False))],
        ):
            with patch("first_key.samples", return_value=images), self.assertRaises(ValueError):
                evaluate(Path("."), row.copy(), controls())
        with patch("first_key.samples", return_value=[(1.3, strip(True))]), self.assertRaises(ValueError):
            evaluate(Path("."), dict(row, sent=None), controls())

    def test_unpaired_window_receipt_rejected(self):
        with tempfile.TemporaryDirectory() as work:
            out = Path(work)
            pair = "COMPOSITOR 1.5 1.6\nKEY strip 1.5 1\n"
            (out / "strips.dat").write_bytes(strip(True))
            (out / "log").write_text(GEOMETRY + pair)
            self.assertEqual(samples(out), [(1.5, strip(True))])
            for bad in (pair + "COMPOSITOR 2.5 2.6\n", pair.replace("strip 1.5", "strip 1.4"),
                        "KEY strip 1.5 1\n"):
                (out / "log").write_text(GEOMETRY + bad)
                with self.assertRaises(ValueError):
                    samples(out)

    def test_reject_sample_size_from_opening_animation(self):
        with tempfile.TemporaryDirectory() as work:
            out = Path(work)
            pair = "COMPOSITOR 1.5 1.6\nKEY strip 1.5 1\n"
            (out / "strips.dat").write_bytes(strip(True))
            for bad in (GEOMETRY.replace("1180 760", "1158 746", 1),
                        GEOMETRY.replace("760 1.0", "760 2.0"), GEOMETRY * 2, ""):
                (out / "log").write_text(bad + pair)
                with self.assertRaisesRegex(ValueError, "geometry"):
                    samples(out)

    def test_partial_strips_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out / "log").write_text(GEOMETRY + "COMPOSITOR 1.5 1.6\nKEY strip 1.5 1\n")
            (out / "strips.dat").write_bytes(strip(True)[:-1])
            with self.assertRaisesRegex(ValueError, "Incomplete"):
                samples(out)


if __name__ == "__main__":
    unittest.main()
