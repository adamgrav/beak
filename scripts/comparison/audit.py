"""Replay the numerical checks on archived Beak captures and logs. No UI, Apple silicon host."""

import argparse
import hashlib
import json
import math
import struct
from functools import lru_cache
from pathlib import Path

from build import digest
from measure import command, compositor, counters, launch, launch_state, resource_counters, same_window, validate, wheel_route
from projects import EXTRA_SOURCES, code, profile
from summarize import checked, require


def compare(checks, row, context):
    for k, v in checks.items():
        w = row[k]
        if isinstance(v, float):
            require(math.isclose(v, w, abs_tol=1.0e-4), context + " " + k)
        else:
            require(v == w, context + " " + k)


@lru_cache(maxsize=16)
def draft_hash(project, n):
    size, index = {"code": (1800, 348), "long": (100000, 346)}[project]
    original = code(size).encode()
    return hashlib.sha256(original[:index] + b"a" * n + original[index:]).hexdigest()


def trial(folder, row, build, check_saved):
    context = f"{folder.name} {row['block']} {row['case']} {row['name']}"
    run = folder / str(row["block"]) / row["case"] / row["name"]
    data = json.loads((run / "result.json").read_bytes())
    # These three fields are added by the block runner after the trial has stopped.
    require(
        {k: v for k, v in row.items() if k not in ("position", "case", "block")} == data,
        context + " inconsistent records",
    )
    lines = (run / "log").read_text(errors="replace").splitlines()
    active = row["workload"] in ("type", "scroll")
    picture = row.get("capture_sha256")
    launch_case = row["workload"] == "launch"
    want = command(
        row["project"],
        row["workload"],
        row["events"],
        bool(picture),
        row["name"] == "blood-original",
    )
    require((run / "actions.txt").read_text() == want, context + " wrong script")
    if picture:
        png = run / "end.png"
        require(digest(png) == picture, context + " picture digest")
        with png.open("rb") as f:
            header = f.read(24)
        require(header[:8] == b"\x89PNG\r\n\x1a\n", context + " picture type")
        require(
            struct.unpack(">II", header[16:]) in ((1180, 760), (2360, 1520)),
            context + " picture size",
        )
    profile(run, build)
    if launch_case:
        # The parent records the absolute origin only through offsets. Re-anchor the
        # first constructor timestamp and verify all other intervals independently.
        ctor = next(
            float(line.split()[2]) for line in lines if line.startswith("BOOT constructor ")
        )
        origin = ctor - row["constructor_ms"] / 1000
        compare(launch(lines, origin), row, context)
        if row["mode"] == "window":
            compare(compositor(lines, origin, True), row, context)
        if "repeat" in row:
            again = row["repeat"]
            folder = run / "repeat"
            require((folder / "actions.txt").read_text() == want, context + " wrong repeat script")
            before = (folder / "before.json").read_bytes()
            compare(same_window(before, launch_state(run, build)), again, context)
            extra = (folder / "log").read_text(errors="replace").splitlines()
            (ctor,) = [float(s.split()[2]) for s in extra if s.startswith("BOOT constructor ")]
            origin = ctor - again["constructor_ms"] / 1000
            clocks = launch(extra, origin)
            require(clocks.get("launch_window"), context + " unowned repeat launch")
            compare(clocks, again, context)
            compare(compositor(extra, origin, True), again, context)
        return
    result = counters(lines)
    if row["mode"] in ("resources", "window"):
        resource_counters(result)
    compare(result, row, context)
    if not active:
        earlier = counters(lines, "settling", "start")
        if row["mode"] == "resources":
            resource_counters(earlier)
        compare(earlier, row["settling"], context + " settling")
    if row["mode"] == "window":
        compare(compositor(lines, 0, False), row, context)
    # Reopen the exact saved window, independently of the initial verdict.
    if check_saved:
        source = {}
        if row["workload"] == "type":
            source["tide.rs"] = code(100000 if row["project"] == "long" else 1800).encode()
        extra = {key: result[key] for key in ("wheels_delivered", "wheels_pending") if key in result}
        validate(run, source, row["project"], row["workload"], row["events"], extra, build)
        compare(extra, row, context)
    if row["workload"] == "type":
        require(
            row["draft_sha256"] == draft_hash(row["project"], row["events"]),
            context + " draft bytes",
        )
        require(
            row["caret"] == row["events"] + (346 if row["project"] == "long" else 348),
            context + " caret",
        )
    if row["workload"] == "scroll":
        if "wheel_route" in row:
            wheel_route(lines, row["wheel_route"])
        require(
            row["distance"] == row["events"] * 24
            and row["events"] == row["wheels_delivered"]
            and not row["wheels_pending"],
            context + " wheels",
        )


def verify_scroll_inputs(folder, cases):
    for case in set(cases) & {"module", "dense", "glide", "longscroll"}:
        project = "long" if case == "longscroll" else case
        expected = code(100000) if project == "long" else EXTRA_SOURCES[project]()
        file = folder / "fixtures" / project / "tide.rs"
        require(
            not file.is_symlink() and not file.parent.is_symlink()
            and file.read_bytes() == expected.encode(),
            case + " wrong scroll fixture",
        )


def check(folder, source=None):
    rows = [json.loads(line) for line in (folder / "results.jsonl").read_text().splitlines()]
    plan = json.loads((folder / "plan.json").read_bytes())
    checked(plan, rows)
    verify_scroll_inputs(folder, plan["measurements"])
    if source:
        for name, value in plan["scripts"].items():
            require(
                Path(name).name == name and digest(source / name) == value,
                "Script mismatch " + name,
            )
        require(
            all(meta["driver"] == digest(source / "driver.m") for meta in plan["builds"].values()),
            "Driver mismatch",
        )
        if plan.get("observer"):
            require(plan["observer"]["source"] == digest(source / "window.m"), "Observer mismatch")
    for row in rows:
        trial(folder, row, plan["builds"][row["name"]], plan.get("wait_ready") is False)
    return dict(
        series=folder.name,
        verified=len(rows),
        pictures=sum("capture_sha256" in r for r in rows),
        inputs=sum(r["events"] for r in rows),
        drafts=sum("draft_matches" in r for r in rows),
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("series", type=Path, nargs="+")
    p.add_argument("--source", type=Path, help="frozen tools folder for this series")
    args = p.parse_args()
    print(json.dumps([check(folder, args.source) for folder in args.series], indent=2))
