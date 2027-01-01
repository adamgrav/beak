"""Exercise accounting, fixture fences and result checks without opening windows."""

import json
import sys
import tempfile
import unittest
from itertools import permutations
from pathlib import Path

from build import STOCK
from projects import git, make, verify
from summarize import NAMES, checked, describe, summarize


def records():
    builds = {n: dict(name=n, driver="fixture") for n in NAMES}
    plan = dict(
        builds=builds,
        measurements=["type"],
        rounds=6,
        events=200,
        machine="probe",
        timestamp="local",
        seed=1,
        scripts={},
    )
    data = []
    for i, order in enumerate(permutations(NAMES)):
        for position, name in enumerate(order):
            cpu = (i + 1) * {"rust": 8, "rust-tuned": 4, "blood": 3}[name]
            data.append(
                dict(
                    block=i,
                    case="type",
                    position=position,
                    name=name,
                    workload="type",
                    project="code",
                    events=200,
                    injections=200,
                    covered=200,
                    presented=200,
                    size=[1180, 760, 1],
                    size_end=[1180, 760, 1],
                    valid=True,
                    visible=True,
                    footprint_mib=42,
                    peak_mib=52,
                    wall_ms=8200,
                    cpu_ms=cpu,
                    draft_matches=True,
                    draft_sha256="same",
                    injection_to_present_ms=dict(p95=25),
                    pacing_ms=dict(p95=50),
                )
            )
    return plan, data


class Comparison(unittest.TestCase):
    def test_scrolling_projects_are_deterministic(self):
        from projects import dense_text, module_text

        for generate in (dense_text, module_text):
            source = generate()
            self.assertEqual(source, generate())
            self.assertGreater(len(source.splitlines()), 2000)
        self.assertIn("風速", module_text())
        self.assertIn("\n\n", module_text())

    @unittest.skipUnless(sys.platform == "darwin", "Mach timestamps")
    def test_optional_scrolling_cases_keep_default_events_and_distance(self):
        from measure import command
        from run import CASES, DEFAULT_CASES
        from summarize import CASES as audited

        self.assertEqual(CASES, audited)
        self.assertEqual(set(CASES.keys() - DEFAULT_CASES.keys()),
                         {"module", "dense", "glide", "longscroll"})
        for n in (10, 20, 41, 200):
            for project in ("code", "long", "module", "glide", "dense"):
                actions = command(project, "scroll", n, True).splitlines()
                steps = [int(s.split()[-1]) for s in actions if s.startswith("scroll ")]
                self.assertEqual(len(steps), n)
                self.assertEqual(sum(steps), n * 24)
                self.assertEqual(actions.count("pace 8.33333"), n)
                if project == "glide" and n >= 20:
                    self.assertLess(min(steps), 0)
                    self.assertGreater(max(steps), 24)
                else:
                    self.assertEqual(steps, [24] * n)

    @unittest.skipUnless(sys.platform == "darwin", "Mach timestamps")
    def test_disturbed_scroll_project_invalidates_audit(self):
        from audit import verify_scroll_inputs
        from projects import module_text

        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            file = directory / "fixtures" / "glide" / "tide.rs"
            file.parent.mkdir(parents=True)
            file.write_text(module_text())
            verify_scroll_inputs(directory, ["glide"])
            file.write_text(file.read_text().replace("風速", "test"))
            with self.assertRaises(ValueError):
                verify_scroll_inputs(directory, ["glide"])

    @unittest.skipUnless(sys.platform == "darwin", "Mach timestamps")
    def test_repeat_launch_checks_project_window_and_empty_panes(self):
        from measure import same_window

        before = dict(root="/trial", id=93, tabs=[], aside=[], drafts=[])
        old = json.dumps(before).encode()
        other = json.dumps(dict(before, used=2)).encode()
        receipts = same_window(old, other)
        self.assertNotEqual(receipts["initial_session"], receipts["restored_session"])
        for field, value in (("id", 94), ("root", "/other"), ("tabs", [{}]), ("drafts", [{}]),
                             ("beside", {"tabs": [{}]}), ("aside", [{}])):
            wrong = json.dumps({**before, field: value}).encode()
            with self.assertRaises(ValueError):
                same_window(old, wrong)

    def test_paired_launch_rejects_mixed_or_mismatched_results(self):
        from build import CANDIDATES

        plan, triples = records()
        plan.update(builds={name: dict(name=name, driver="same", commit=STOCK if name == "rust" else name,
                                       compiler="rustc" if name == "rust" else "blood 0.0.30", binary=name)
                            for name in CANDIDATES}, repeat_start=True, wait_ready=False,
                    measurements=["start"], mode="window", observer={"sha": "test"})
        plan["builds"]["blood-next"]["entry"] = "beak.rc1.main"
        names = dict(zip(NAMES, CANDIDATES))
        clocks = dict(first_window_ms=170, first_unoccluded_ms=120, registration_ms=124,
                      first_key_ms=140, first_request_ms=88, size=[1160, 770, 1], launch_window=9)
        again = dict(**clocks, initial_session="a", restored_session="b")
        rows = [dict(block=r["block"], position=r["position"], name=names[r["name"]],
                     case="start", workload="launch", project="code", events=0, valid=True,
                     repeat=again, mode="window", **clocks) for r in triples]
        result = describe("start", checked(plan, rows)["start"])
        self.assertEqual(result["metrics"]["repeat.first_request_ms"]["blood-next"]["median"], 88)
        for key, value in (("first_key_ms", None), ("launch_window", None),
                           ("size", [900, 600, 1]), ("initial_session", "")):
            with self.assertRaises(ValueError):
                bad = dict(rows[0], repeat=dict(again, **{key: value}))
                checked(plan, [bad, *rows[1:]])
        with self.assertRaises(ValueError):
            checked(dict(plan, repeat_start=False), rows)

    def test_candidate_claim_pins_the_entry_both_references_and_driver(self):
        from rc1_evidence import BASE, identity, revisions

        sha = "1" * 40
        commits = revisions(sha)
        trees = {v: "tree-" + v for v in commits.values()}
        builds = {name: dict(name=name, commit=c, driver="same", binary=name, tree=trees[c])
                  for name, c in commits.items()}
        builds["blood-next"]["entry"] = "beak.rc1.main"
        identity(builds, sha, trees, "same")
        for name, key, value in (("blood-next", "entry", None), ("blood-next", "commit", BASE),
                                 ("blood", "commit", "2" * 40), ("rust", "driver", "different"),
                                 ("rust", "tree", "x"), ("blood", "entry", "beak.rc1.main"),
                                 ("blood", "binary", "blood-next")):
            with self.assertRaises(ValueError):
                identity({**builds, name: {**builds[name], key: value}}, sha, trees, "same")
        for incorrect in (sha[:8], "HEAD", BASE, STOCK):
            with self.assertRaises(ValueError):
                revisions(incorrect)

    @unittest.skipUnless(sys.platform == "darwin", "Mach timestamps")
    def test_drawable_and_focus_belong_to_only_the_observed_window(self):
        from measure import launch, wheel_route

        lines = ["BOOT drawable 8.25 8.26 0 8.30", "OBS request 8.28 800 600 39", "KEY focus 8.23 39"]
        owner = "LAB owner 8.125 39 1 1 1"
        result = launch([*lines, owner], 8.0)
        self.assertEqual(result["first_request_ms"], 125)
        self.assertEqual(result["launch_window"], 39)
        for bad in ("8.125 39 0 1 1", "8.125 39 1 0 1", "8.125 39 1 1 0", "8.125 40 1 1 1",
                    "8.30 39 1 1 1", "nan 39 1 1 1"):
            with self.assertRaises(ValueError):
                launch([*lines, "LAB owner " + bad], 8.0)
        wheel_route(["LAB wheel-route consume"], "consume")
        for unknown in ([], ["LAB wheel-route marker"], ["LAB wheel-route native"] * 2):
            with self.assertRaises(ValueError):
                wheel_route(unknown, "native")

    @unittest.skipUnless(sys.platform == "darwin", "Mach timestamps require macOS")
    def test_launch_records_do_not_depend_on_callback_order(self):
        from measure import compositor, launch

        lines = ["BOOT drawable 8.25 8.26 0 8.30", "BOOT drawable 8.125 8.13 0 8.40"]
        self.assertEqual(launch(lines, 8)["first_request_ms"], 125)
        observation = ["OBS request 8.10 800 600", "COMPOSITOR 8.15 8.20", "OBS start 8.18 0"]
        self.assertAlmostEqual(compositor(observation, 8, True)["first_window_ms"], 150)
        for incomplete in (observation[1:], observation[:2], observation[:2] + ["OBS start 8.18 5"],
                           ["OBS request 8.17 800 600", *observation[1:]]):
            with self.assertRaises(RuntimeError):
                compositor(incomplete, 8, True)

    def test_paired_statistics(self):
        plan, data = records()
        result = describe("type", checked(plan, list(reversed(data)))["type"])
        self.assertEqual(result["rounds"], 6)
        self.assertEqual(result["metrics"]["cpu_ms"]["rust"]["median"], 28)
        self.assertEqual(result["ratios"]["blood/rust"]["cpu_ms"]["median"], 0.375)
        self.assertEqual(result["ratios"]["blood/rust-tuned"]["cpu_ms"]["lower"], 6)
        self.assertEqual(result["totals"]["presented"]["blood"], 1200)
        self.assertNotIn("cpu_energy_mj", result["metrics"])

    def test_candidate_trio_needs_two_revisions_and_released_rust(self):
        plan, triples = records()
        names = {"rust": "rust", "rust-tuned": "blood", "blood": "blood-next"}
        plan["builds"] = {
            k: dict(name=k, commit=STOCK if k == "rust" else k, driver="fixture",
                    compiler="rustc" if k == "rust" else "blood 0.0.29", binary=k)
            for k in names.values()
        }
        rows = [dict(row, name=names[row["name"]]) for row in triples]
        result = describe("type", checked(plan, rows)["type"])
        self.assertEqual(result["ratios"]["blood-next/blood"]["cpu_ms"]["median"], 0.75)
        self.assertEqual(result["ratios"]["blood-next/rust"]["cpu_ms"]["median"], 0.375)
        for build, key in (("rust", "commit"), ("blood-next", "commit"), ("blood-next", "binary")):
            saved = plan["builds"][build][key]
            plan["builds"][build][key] = "blood"
            with self.assertRaises(ValueError):
                checked(plan, rows)
            plan["builds"][build][key] = saved

    def test_private_entry_drops_only_the_file_receipt_for_the_entire_set(self):
        plan, triples = records()
        names = {"rust": "rust", "rust-tuned": "blood", "blood": "blood-next"}
        plan["builds"] = {
            k: dict(name=k, commit=STOCK if k == "rust" else k, driver="fixture",
                    compiler="rustc" if k == "rust" else "blood 0.0.30", binary=k)
            for k in names.values()
        }
        plan["builds"]["blood-next"]["entry"] = "beak.rc1.main"
        plan.update(measurements=["start"], wait_ready=False)
        rows = [dict(block=r["block"], position=r["position"], name=names[r["name"]],
                     case="start", workload="launch", project="code", events=0, valid=True,
                     ready_ms=None, first_present_ms=172, first_key_ms=160,
                     first_unoccluded_ms=165, first_request_ms=125) for r in triples]
        result = describe("start", checked(plan, rows)["start"])
        self.assertNotIn("ready_ms", result["metrics"])
        self.assertEqual(result["metrics"]["first_key_ms"]["rust"]["median"], 160)
        for key, value in (("ready_ms", 180), ("first_request_ms", None), ("first_key_ms", 0)):
            with self.assertRaises(ValueError):
                checked(plan, [dict(rows[0], **{key: value}), *rows[1:]])
        with self.assertRaises(ValueError):
            checked(dict(plan, wait_ready=True), rows)
        del plan["builds"]["blood-next"]["entry"]
        with self.assertRaises(ValueError):
            checked(dict(plan, wait_ready=True), rows)

    def test_toolchain_pair_has_its_own_reference(self):
        plan, triples = records()
        plan["builds"] = {
            key: dict(name=key, compiler="blood " + release, binary=key, driver="fixture")
            for key, release in (("blood", "0.0.26"), ("blood-next", "0.0.28"))
        }
        pair = []
        for row in triples:
            if row["name"] == "rust":
                continue
            new = row["name"] == "blood"
            pair.append(
                dict(
                    row,
                    name="blood-next" if new else "blood",
                    position=(int(new) + row["block"]) % 2,
                )
            )
        value = describe("type", checked(plan, pair)["type"])
        self.assertEqual(value["ratios"]["blood-next/blood"]["cpu_ms"]["median"], 0.75)
        self.assertEqual(list(value["metrics"]["cpu_ms"]), ["blood", "blood-next"])
        for field in ("binary", "compiler"):
            build = plan["builds"]["blood-next"]
            old = build[field]
            build[field] = plan["builds"]["blood"][field]
            with self.assertRaisesRegex(ValueError, "distinct Blood"):
                checked(plan, pair)
            build[field] = old

    def test_pairing_precedes_median(self):
        plan, data = records()
        for row in data:
            if row["name"] == "blood":
                row["cpu_ms"] = [3, 6, 9, 1, 1, 1][row["block"]]
        result = describe("type", checked(plan, data)["type"])
        self.assertAlmostEqual(
            result["ratios"]["blood/rust"]["cpu_ms"]["median"], (1 / 32 + 3 / 8) / 2
        )

    def test_refuse_corrupt_or_unmatched_runs(self):
        for corruption in (
            dict(valid=False),
            dict(draft_matches=False),
            dict(cpu_ms=float("nan")),
            dict(covered=189),
            dict(draft_sha256="different"),
            dict(visible=False),
            dict(events=120),
            dict(position=2),
            dict(size=[1180, 760, 2], size_end=[1180, 760, 2]),
        ):
            plan, data = records()
            data[0].update(corruption)
            with self.subTest(corruption=corruption), self.assertRaises(ValueError):
                checked(plan, data)
        plan, data = records()
        for incomplete in (
            data[1:],
            data[:-3],
            data + [data[0]],
            data[:-3] + [dict(r, block=5) for r in data[:3]],
        ):
            with self.assertRaises(ValueError):
                checked(plan, incomplete)

    def test_no_pooling(self):
        with tempfile.TemporaryDirectory() as d:
            paths = [Path(d) / n for n in ("one", "two")]
            for index, path in enumerate(paths):
                path.mkdir()
                plan, data = records()
                if index:
                    plan.update(machine="second", measurements=["large"])
                    for r in data:
                        r.update(case="large", project="long")
                (path / "plan.json").write_text(json.dumps(plan))
                (path / "results.jsonl").write_text("".join(json.dumps(r) + "\n" for r in data))
            self.assertEqual(summarize(paths[:1])["runs"][0]["trials"], 18)
            with self.assertRaisesRegex(ValueError, "Different hosts"):
                summarize(paths)
            with self.assertRaisesRegex(ValueError, "Duplicate case"):
                summarize(paths[:1] * 2)

    def test_resources_have_no_presentation_claim(self):
        plan, data = records()
        plan.update(pictures=True, mode="resources")
        for r in data:
            r.update(capture_sha256="b" * 64, mode="resources", submitted=170, gpu_total_ms=94)
            for key in ("injection_to_present_ms", "pacing_ms", "covered", "presented"):
                del r[key]
        result = describe("type", checked(plan, data)["type"])
        self.assertIn("cpu_ms", result["metrics"])
        self.assertNotIn("pacing_ms.p95", result["metrics"])
        data[0].update(presented=0)
        with self.assertRaises(ValueError):
            checked(plan, data)

    def test_compositor_excludes_cpu(self):
        plan, data = records()
        plan.update(mode="window", observer={"binary": "abc"})
        for r in data:
            r.update(
                mode="window",
                window_samples=122,
                window_covered=199,
                input_to_window_ms={"p95": 39},
                window_pacing_ms={"p95": 16.6},
            )
        result = describe("type", checked(plan, data)["type"])
        self.assertNotIn("cpu_ms", result["metrics"])
        self.assertNotIn("pacing_ms.p95", result["metrics"])
        self.assertIn("window_pacing_ms.p95", result["metrics"])
        data[0].update(window_covered=188)
        with self.assertRaises(ValueError):
            checked(plan, data)

    def test_git_fence(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            repo = make(root, "project", {"file": "sample"}, {})
            verify(repo)
            child = repo / "no-repo"
            child.mkdir()
            with self.assertRaises(ValueError):
                verify(child)
            link = root / "alias"
            link.symlink_to(repo)
            with self.assertRaises(ValueError):
                verify(link)
            work = root / "linked"
            git(repo, "worktree", "add", "--quiet", "--detach", str(work))
            with self.assertRaises(ValueError):
                verify(work)
            self.assertEqual((repo / "file").read_text(), "sample")


if __name__ == "__main__":
    unittest.main()
