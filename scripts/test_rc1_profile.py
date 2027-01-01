"""Offline rehearsal with only disposable projects, state and settings."""

import fcntl
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import rc1_profile as rc


def file_map(root):
    return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}


class ProfileTest(unittest.TestCase):
    def setUp(self):
        fixture = tempfile.TemporaryDirectory()
        self.addCleanup(fixture.cleanup)
        self.root = Path(fixture.name)
        self.source = self.root / "Rust"
        self.run = self.source / "windows/123-9"
        self.run.mkdir(parents=True)
        for directory in (self.run.parent, self.run):
            (directory / "lock").touch()
        self.settings = self.root / "prefs"
        self.settings.write_text('{"font":"SF Mono","size":14,"tabWidth":4}')
        self.home = self.root / "Candidate"
        self.state = self.home / "Library/Application Support/Beak Blood RC1"
        self.config = self.home / ".config/beak-blood-rc1"
        self.other = {"root": "/discardable/project", "owner": 3, "id": 8, "used": 77,
                      "tabs": [{"path": "b.md", "caret": 4, "scroll": [0.0, 7]}],
                      "drafts": [{"path": "b.md", "disk": "日\r\n", "text": "日🙂\r\n"}]}
        self.owner = {"id": 3, "root": "/discardable/project", "used": 89,
                      "tabs": [{"path": "a.md"}], "beside": {"tabs": [{"path": "a.md"}]},
                      "aside": [{"root": "/discardable/worktree", "message": "keep"}],
                      "note": {"text": "writing", "note": {"lines": [1, 2]}}}
        self.receipt = self.run / "transfer-v1"
        self.receipt.write_text(json.dumps({"main": self.owner, "window-1": self.other}))
        (self.run / "main.json").write_text(json.dumps({**self.owner, "drafts": self.other["drafts"]}))
        (self.source / "zoom").write_text("1.25\n")
        (self.source / "folders").write_text("recent\t/discardable/project\n")
        for folder, data in [("notes", '[{"id": 2, "path":"a.md", "code":["code"]}]'),
                             ("reviewed", '{"18349335380573415238": 123}')]:
            child = self.source / folder
            child.mkdir()
            (child / "89abcdef01234567.json").write_text(data)
        (self.source / "Updates").mkdir()
        (self.source / "Updates/future").write_bytes(b"not a transferable file")
        (self.source / "daily-check").touch()

    def copy(self):
        return rc.migrate(self.source, self.settings, self.home)

    def test_rust_profile_is_the_rollback_even_with_incomplete_transfers(self):
        for prefix in range(3):
            with self.subTest(prefix=prefix):
                if prefix:
                    (self.run / "window-1.json").write_text(json.dumps(self.other))
                if prefix == 2:
                    (self.run / "main.json").write_text(json.dumps(self.owner))
                original = file_map(self.source)
                config = self.settings.read_bytes()
                trial = self.home / str(prefix)
                plan = rc.migrate(self.source, self.settings)
                self.assertFalse(plan["copied"])
                self.assertFalse(trial.exists())
                stats = rc.migrate(self.source, self.settings, trial)
                self.assertEqual(stats, dict(plan, copied=True))
                self.assertEqual(stats["transfer"], 1)
                state = trial / self.state.relative_to(self.home)
                dest = trial / self.config.relative_to(self.home) / "settings.json"
                self.assertEqual(dest.read_bytes(), config)
                self.assertEqual(file_map(state), {
                    p: v for p, v in original.items()
                    if p.name != "lock" and p.parts[0] not in ("Updates", "daily-check")
                })
                for p in [state, dest, *state.rglob("*")]:
                    self.assertEqual(p.stat().st_mode & 0o777, 0o700 if p.is_dir() else 0o600)
                dest.write_text("{}")
                (state / self.receipt.relative_to(self.source)).unlink()
                self.assertEqual(file_map(self.source), original)
                self.assertEqual(self.settings.read_bytes(), config)

    def test_active_runs_are_refused(self):
        for directory in (self.run.parent, self.run):
            with (directory / "lock").open("rb") as f:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                with self.assertRaisesRegex(ValueError, "active"):
                    self.copy()
        self.assertFalse(self.home.exists())

    def test_respect_existing_state_and_settings_even_when_empty(self):
        for p in (self.state, self.config):
            p.mkdir(parents=True)
            with self.assertRaises(ValueError):
                self.copy()
            self.assertEqual(list(p.iterdir()), [])
            p.rmdir()
        self.copy()
        with self.assertRaises(ValueError):
            self.copy()

    def test_links_and_incomplete_writes_stay_in_place(self):
        p = self.run / "window-2.json"
        p.symlink_to(self.settings)
        with self.assertRaises(ValueError):
            self.copy()
        p.unlink()
        (self.run / ".writing-data").write_text("preserve")
        with self.assertRaises(ValueError):
            self.copy()
        self.assertFalse(self.home.exists())
        self.assertEqual((self.run / ".writing-data").read_text(), "preserve")

    def test_unknown_nested_and_duplicate_fields_abort_before_publication(self):
        for body in [
            '{"main": {}, "main": {}}', '{"../elsewhere": {}}', '{"window-01": {}}',
            '{"main":{"tabs":[{"caret":-1}]}}', '{"main":{"note":{"note":{"new":0}}}}',
            '{"main":{"beside":{"tabs":[{"unsupported":false}]}}}',
            '{"main":{"aside":[{"drafts":[{"future":2}]}]}}',
            '{"main":{"frame":{"display":[[1,2],[-1,0]]}}}',
            '{"main":{"id":18446744073709551616}}', '{"main":{"owner":true}}',
            '{"main":{"tabs":[{"page_scroll":1e309}]}}', '{"main":{"message":"\\udcff"}}',
        ]:
            with self.subTest(body=body):
                self.receipt.write_text(body)
                with self.assertRaises(ValueError):
                    self.copy()
                self.assertFalse(self.home.exists())

    def test_require_complete_drafts_and_one_baseline_per_path_in_each_window(self):
        complete = self.other["drafts"][0]
        cases = [
            [{k: v for k, v in complete.items() if k != drop}]
            for drop in ("disk", "path", "text")
        ] + [
            [dict(complete, path="")],
            [complete, dict(complete, text="later edit")],
            [complete, dict(complete, disk="different original")],
        ]
        for i, drafts in enumerate(cases):
            with self.subTest(drafts=drafts):
                self.receipt.write_text(json.dumps({"main": {"aside": [{"drafts": drafts}]}}))
                before = file_map(self.source)
                home = self.home / str(i)
                with self.assertRaisesRegex(ValueError, "transfer"):
                    rc.migrate(self.source, self.settings, home)
                self.assertEqual(file_map(self.source), before)
                self.assertFalse(home.exists())

    def test_same_relative_path_in_separate_windows_and_worktrees_is_valid(self):
        draft = self.other["drafts"][0]
        owner = dict(self.owner, drafts=[dict(draft, text="first")],
                     aside=[dict(self.owner["aside"][0], drafts=[dict(draft, text="second")])])
        self.receipt.write_text(json.dumps({"main": owner, "window-1": self.other}))
        self.assertTrue(self.copy()["copied"])
        copied = self.state / self.receipt.relative_to(self.source)
        self.assertEqual(copied.read_bytes(), self.receipt.read_bytes())

    def test_refuse_newer_settings_and_wrong_data_types(self):
        for content in ['{"tabWidth":false}', '{"new":1}', '{"size":45}', '{"font":null}']:
            self.settings.write_text(content)
            with self.assertRaises(ValueError):
                self.copy()
        self.assertFalse(self.home.exists())

    def test_different_configuration_home_and_no_settings(self):
        rc.migrate(self.source, self.settings, self.home, self.root / "Other")
        self.assertEqual((self.root / "Other/beak-blood-rc1/settings.json").read_bytes(),
                         self.settings.read_bytes())
        self.assertFalse(self.config.exists())
        rc.migrate(self.source, home=self.root / "another")
        self.assertFalse((self.root / "another/.config").exists())

    def test_source_change_after_inspection_prevents_publication(self):
        original = rc.digest
        def change(path, kind, write_to=None):
            if write_to and kind == "transfer":
                path.write_text('{"main": {}}')
            return original(path, kind, write_to)
        with patch.object(rc, "digest", side_effect=change):
            with self.assertRaisesRegex(ValueError, "changed"):
                self.copy()
        self.assertFalse(self.state.exists())
        self.assertFalse(self.config.exists())

    def test_second_publication_failure_preserves_both_profiles(self):
        before = file_map(self.source)
        original = rc.publish
        def fail(stage, dest):
            if dest == self.state.resolve():
                dest.mkdir()
                (dest / "marker").write_text("competing RC")
            original(stage, dest)
        with patch.object(rc, "publish", side_effect=fail):
            with self.assertRaisesRegex(ValueError, "Settings were installed"):
                self.copy()
        self.assertEqual(file_map(self.source), before)
        self.assertEqual(file_map(self.state), {Path("marker"): b"competing RC"})
        self.assertEqual(file_map(self.config), {Path("settings.json"): self.settings.read_bytes()})
        with self.assertRaisesRegex(ValueError, "fresh"):
            self.copy()

    def test_late_collision_cannot_replace_the_new_profile(self):
        first = self.root / "first"
        second = self.root / "second"
        first.mkdir()
        second.mkdir()
        (first / "marker").touch()
        with self.assertRaises(FileExistsError):
            rc.publish(first, second)
        self.assertTrue((first / "marker").exists())
        self.assertEqual(list(second.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
