"""Replay the clock, input and PTY accounting without starting Beak."""

import unittest

from stress import check_cycles, check_peer, payload_bytes, script


class Endurance(unittest.TestCase):
    def test_constant_size(self):
        for kind in ("terminal", "editor", "output"):
            short, long = script(kind, 2), script(kind, 2880)
            self.assertEqual(short.replace("cycles 2\n", "cycles 2880\n"), long)
            self.assertEqual(long.count("scroll "), 0 if kind == "output" else 130)
            self.assertEqual(long.count("key "), 0 if kind == "output" else 1)

    def test_cycles(self):
        rows = ["LAB meter cycle1 130 0", "LAB meter cycle2 260 0"]
        check_cycles(rows, 2, 130)
        for altered in (rows[:1], rows[::-1], [rows[0], rows[0]],
                        [rows[0], "LAB meter cycle2 260 1"],
                        ["LAB meter cycle1 129 0", rows[1]]):
            with self.assertRaises(RuntimeError):
                check_cycles(altered, 2, 130)

    def test_every_query_and_write(self):
        sample = ("progress 20 1420 0.000\ncursor 1 3 3 0.5\n"
                  "progress 1220 86620 10.001\ncursor 2 4 4 0.25\n"
                  "complete 2400 170400 19.841\n")
        self.assertEqual(check_peer(sample, 2)["round_trips"], 2)
        for field in ("20 ", "86620 ", "cursor 2", "3 3", "170400 ", "2400 ", "19.841"):
            with self.assertRaises(RuntimeError, msg=field):
                check_peer(sample.replace(field, " ".join("0" for _ in field.split()) + " ", 1), 2)
        with self.assertRaises(RuntimeError):
            check_peer(sample + sample, 2)

    def test_counter_width(self):
        # A wider row number at 1 million and a wider batch number at
        # 10 and 100 thousand change the exact expected payload.
        for batch in (9999, 10000, 49999, 50000, 99999, 100000, 172799, 499999):
            total = 0
            for i in range(20):
                line = 20 * batch + i + 1
                row = f"\x1b[32m{line:06d}\x1b[0m  verified  \x1b[1mstarboard\x1b[0m   chart {batch:04d}   水   ✓\r\n"
                total += len(row.encode())
            self.assertEqual(payload_bytes(20 * batch + 20) - payload_bytes(20 * batch), total)


if __name__ == "__main__":
    unittest.main()
