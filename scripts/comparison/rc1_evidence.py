"""Audit an RC1 claim against the frozen three builds, raw runs and Git objects."""

import argparse
import json
from pathlib import Path
import re
import subprocess

import audit
import audit_key
from build import CANDIDATES, HERE, STOCK, digest
from projects import profile
from summarize import require

BASE = "7d82f9c37598aac56ac89e1326b14ea8782ed38a"


def revisions(candidate):
    require(bool(re.fullmatch(r"[a-f0-9]{40}", candidate)) and candidate not in (BASE, STOCK),
            "Use the full commit hash of the private candidate")
    return dict(zip(CANDIDATES, (STOCK, BASE, candidate)))


def identity(builds, candidate, trees, driver):
    require(set(builds) == set(CANDIDATES), "Need all three RC1 comparison builds")
    for name, commit in revisions(candidate).items():
        b = builds[name]
        require(b["name"] == name and b["commit"] == commit and b.get("tree") == trees[commit],
                "Unexpected commit or tree for " + name)
        require(b.get("entry") == ("beak.rc1.main" if name == "blood-next" else None),
                "Not the private RC1 comparison")
        require(b["driver"] == driver, "Test driver mismatch")
    require(len({b["binary"] for b in builds.values()}) == 3, "Duplicate executables")


def verified(stage, repo, candidate):
    def git(*args):
        return subprocess.check_output(["git", "-C", repo, *args])
    commits = revisions(candidate)
    trees = {sha: git("rev-parse", "--verify", sha + "^{tree}").decode().strip()
             for sha in commits.values()}
    builds = {}
    for name in commits:
        exe = stage / "bin" / name
        b = json.loads(exe.with_suffix(".json").read_bytes())
        require(not exe.is_symlink() and digest(exe) == b["binary"], name + " binary differs")
        builds[name] = b
    files = ("driver.m", "window.m", "first_key.h", "first_key.py", "projects.py",
             "run.py", "build.py", "measure.py")
    tools = stage / "tools"
    for filename in files:
        expected = git("show", candidate + ":scripts/comparison/" + filename)
        require((tools / filename).read_bytes() == expected, "Source mismatch " + filename)
    identity(builds, candidate, trees, digest(tools / "driver.m"))
    return builds


def check(folder, stage, builds):
    plan = json.loads((folder / "plan.json").read_bytes())
    require(plan["builds"] == builds, "Series metadata differs from frozen builds")
    require(plan["rounds"] >= 6 and plan["rounds"] % 6 == 0, "Incomplete counterbalance")
    keys = "extra" in plan
    if not keys:
        require(plan.get("wait_ready") is False and "rust_wheel" in plan,
                "Missing or incompatible launch or scroll settings")
    observer = plan.get("observer")
    if keys or plan.get("mode") == "window":
        lib = stage / "bin" / ("key-window.dylib" if keys else "window.dylib")
        require(observer == json.loads(lib.with_suffix(".json").read_bytes()) and
                digest(lib) == observer["binary"], "Observer differs")
    result = audit_key.check(folder, stage) if keys else audit.check(folder, stage / "tools")
    for line in (folder / "results.jsonl").read_text().splitlines():
        row = json.loads(line)
        if not keys and row["workload"] != "launch":
            continue
        out = folder / str(row["block"])
        out = (out if keys else out / row["case"]) / row["name"]
        owners = [s for s in (out / "log").read_text(errors="replace").splitlines()
                  if s.startswith("LAB owner ")]
        require(len(owners) == 1 and row.get("launch_window", 0) > 0,
                "Unattributed launch in " + str(out))
        root = out / profile(out, builds[row["name"]])
        require(len(list(root.glob("windows/*/*.json"))) == 1,
                "No unique saved window in " + str(root))
    result.update(plan_sha256=digest(folder / "plan.json"),
                  results_sha256=digest(folder / "results.jsonl"))
    if not keys:
        result.update(rust_wheel=plan["rust_wheel"])
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rc1-revision", required=True, help="exact 40-digit private candidate SHA")
    parser.add_argument("--repo", type=Path, default=HERE.parents[1])
    parser.add_argument("--stage", type=Path, required=True)
    parser.add_argument("series", type=Path, nargs="+")
    args = parser.parse_args()
    frozen = verified(args.stage, args.repo, args.rc1_revision)
    print(json.dumps(dict(builds=frozen, verified=[check(f, args.stage, frozen) for f in args.series]),
                     indent=2))
