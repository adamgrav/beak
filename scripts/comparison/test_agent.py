from copy import deepcopy
import unittest

from agent import STEPS, filename, note_message, validate_events


def session():
    result = {}
    for i, step in enumerate(STEPS):
        owner = 46 if step in ("prompt", "finished") else 47
        result[step] = dict(pid=owner, group=owner, shell=46, foreground=owner, seconds=0.1 * i)
    result["agent"]["initial"] = [101, 14]
    result["keys"]["bytes"] = "aλ水🌱\x1bOA\r".encode().hex()
    result["small"]["size"] = [72, 14]
    result["redraw"].update(size=[101, 14], draws=36, rtt=[0.1, 0.3, 0.2])
    result["note"]["bytes"] = note_message().hex()
    result["resumed"]["bytes"] = "79"
    result["interrupted"]["bytes"] = "03"
    result["finished"]["rows"] = 10000
    return result


class AgentChecks(unittest.TestCase):
    def test_round_trip(self):
        validate_events(session(), 36)
        self.assertEqual(filename("a"), "af63dc4c8601ec8c.json")

    def test_fails_when_a_shell_receives_notes_or_the_job_changes(self):
        for key in ["pid", "group", "foreground", "shell"]:
            for value in (46, 48):
                if key == "shell" and value == 46:
                    continue
                trace = session()
                trace["note"][key] = value
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    validate_events(trace, 36)

    def test_keys_and_paste_are_exact(self):
        for step, actual in (
            ("note", note_message() + b"\r"), ("note", note_message()[6:-6]),
            ("note", note_message() * 2), ("resumed", b"xy"),
            ("keys", "aλ水🌱\x1b[A\r".encode()), ("interrupted", b"c"),
        ):
            trace = session()
            trace[step]["bytes"] = actual.hex()
            with self.subTest(step=step), self.assertRaises(ValueError):
                validate_events(trace, 36)

    def test_complete_ordered_session_required(self):
        trace = session()
        for step, field, value in (
            ("resumed", "seconds", 0), ("finished", "rows", 9999),
            ("small", "size", [101, 14]), ("redraw", "size", [72, 14]),
            ("redraw", "draws", 35), ("redraw", "rtt", [0.1, 0.2]),
        ):
            changed = deepcopy(trace)
            changed[step][field] = value
            with self.subTest(step=step, field=field), self.assertRaises(ValueError):
                validate_events(changed, 36)
        del trace["note"]
        with self.assertRaises(ValueError):
            validate_events(trace, 36)
