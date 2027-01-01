"""Replay blocked, balanced Beak comparisons on fresh temporary projects."""

import argparse
import datetime
import itertools
import json
import platform
import random
import subprocess
import sys
import time
from pathlib import Path

from build import CANDIDATES, HERE, NAMES, digest
from measure import trial
from projects import prepare

DEFAULT_CASES = {
    "start": ("code", "launch"),
    "type": ("code", "type"),
    "large": ("long", "type"),
    "source": ("code", "scroll"),
    "diff": ("changes-25", "scroll"),
    "markdown": ("markdown", "scroll"),
    "idle": ("code", "idle"),
    "empty": ("empty", "idle"),
    "hidden": ("code", "hidden"),
}
CASES = {
    **DEFAULT_CASES,
    "module": ("module", "scroll"),
    "dense": ("dense", "scroll"),
    "longscroll": ("long", "scroll"),
    "glide": ("glide", "scroll"),
}


def orders(names):
    # Every name occupies every position equally and follows each other name
    # equally often, including a reverse for every forward permutation.
    options = list(itertools.permutations(names))
    return [options[i] for j in range(len(options) // 2) for i in (j, -j - 1)]


def machine():
    def read(*args):
        return subprocess.check_output(args, text=True).strip()

    return dict(
        os=platform.mac_ver()[0],
        chip=read("/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"),
        ram=int(read("/usr/sbin/sysctl", "-n", "hw.memsize")),
        cpu_count=int(read("/usr/sbin/sysctl", "-n", "hw.ncpu")),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="directory prepared by build.py")
    parser.add_argument("tag", help="new measurement series, e.g. local-1")
    parser.add_argument(
        "--names", nargs="+", choices=(*NAMES, "blood-original", "blood-next"), default=NAMES
    )
    parser.add_argument("--cases", nargs="+", choices=CASES, default=list(DEFAULT_CASES))
    parser.add_argument("--events", type=int, default=200)
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--seed", type=int, default=317)
    parser.add_argument(
        "--stop-on-error", action="store_true", help="stop immediately on a failed trial"
    )
    parser.add_argument(
        "--pictures", action="store_true", help="save each final window after measuring"
    )
    parser.add_argument(
        "--resources-only",
        action="store_true",
        help="measure process counters without using Metal timestamps. Requires --pictures and excludes start",
    )
    parser.add_argument(
        "--window-samples",
        action="store_true",
        help="observe WindowServer display times using the optional app-only ScreenCaptureKit observer",
    )
    parser.add_argument("--rust-wheel", choices=("marker", "consume", "native"), default="marker",
                        help="delivery control for synthetic Rust scroll events")
    parser.add_argument("--repeat-start", action="store_true",
                        help="also launch a second process with the same project and saved window")
    args = parser.parse_args()
    if args.rust_wheel != "marker" and (
        "rust" not in args.names or any(CASES[c][1] != "scroll" for c in args.cases)
    ):
        parser.error("Use --rust-wheel for scroll comparisons including rust.")
    observer = None
    if args.window_samples:
        if args.resources_only or set(args.cases) & {"empty", "hidden", "idle"}:
            parser.error(
                "--window-samples is for separate startup, typing and scrolling trials only"
            )
        addon = args.out.resolve() / "bin/window.dylib"
        observer = json.loads(addon.with_suffix(".json").read_bytes())
        if (
            addon.is_symlink()
            or digest(addon) != observer["binary"]
            or digest(HERE / "window.m") != observer["source"]
        ):
            parser.error("Unexpected window observer. Restage and run observer.py.")
    if args.resources_only and ("start" in args.cases or not args.pictures):
        parser.error("--resources-only needs --pictures and explicit non-startup cases")
    base = args.out.resolve()
    target = base / "series" / args.tag
    if not args.tag.replace("-", "").isalnum() or target.exists() or target.is_symlink():
        parser.error("Use a new alphanumeric tag")
    if not (1 <= args.events <= 1000 and 1 <= args.rounds <= 100):
        parser.error("Out of range")
    if len(set(args.names)) != len(args.names) or len(set(args.cases)) != len(args.cases):
        parser.error("Repeated names or cases")
    if "blood-original" in args.names and (
        set(args.names) != {"blood-original", "blood"}
        or not args.resources_only
        or "diff" in args.cases
    ):
        parser.error(
            "Use a separate --resources-only pair of blood-original and blood. Their diff interfaces differ."
        )
    if "blood-next" in args.names and not set(args.names) <= set(CANDIDATES):
        parser.error("Use released Rust or the reference Blood build with blood-next.")
    binaries = {}
    for name in args.names:
        exe = base / "bin" / name
        record = json.loads(exe.with_suffix(".json").read_bytes())
        if (
            record["name"] != name
            or record["binary"] != digest(exe)
            or record["driver"] != digest(HERE / "driver.m")
            or exe.is_symlink()
        ):
            parser.error("Unrecognized build or driver mismatch. Rebuild in a fresh directory.")
        binaries[name] = record
    # RC1 doesn't produce the updater's file. Keep the parent process out
    # of the polling loop for every build in these series.
    wait_ready = not any(meta.get("entry") == "beak.rc1.main" for meta in binaries.values())
    if args.repeat_start and (args.cases != ["start"] or not args.window_samples or wait_ready):
        parser.error("--repeat-start requires --cases start --window-samples and a private build.")
    target.mkdir(parents=True)
    fixtures = target / "fixtures"
    expected = prepare(fixtures, args.cases)
    series = dict(
        timestamp=datetime.datetime.now().astimezone().isoformat(),
        machine=machine(),
        builds=binaries,
        wait_ready=wait_ready,
        rust_wheel=args.rust_wheel,
        repeat_start=args.repeat_start,
        seed=args.seed,
        rounds=args.rounds,
        events=args.events,
        measurements=args.cases,
        mode="resources" if args.resources_only else "window" if args.window_samples else "metal",
        observer=observer,
        pictures=args.pictures,
        scripts={p.name: digest(p) for p in sorted(HERE.glob("*.py"))},
    )
    (target / "plan.json").write_text(json.dumps(series, indent=2) + "\n")
    rng = random.Random(args.seed)
    order = orders(args.names) if len(args.names) > 1 else [args.names]
    offsets = {k: rng.randrange(len(order)) for k in args.cases}
    failed = []
    total = 0
    with (target / "results.jsonl").open("x") as stream:
        for index in range(args.rounds):
            cases = list(args.cases)
            rng.shuffle(cases)
            for case in cases:
                project, kind = CASES[case]
                names = order[(index + offsets[case]) % len(order)]
                for position, name in enumerate(names):
                    out = target / str(index) / case / name
                    row = trial(
                        base / "bin" / name,
                        fixtures,
                        out,
                        kind,
                        project,
                        args.events,
                        expected,
                        args.pictures,
                        args.resources_only,
                        args.window_samples,
                        binaries[name],
                        wait_ready,
                        args.rust_wheel,
                        args.repeat_start,
                    )
                    row.update(block=index, case=case, position=position)
                    print(json.dumps(row, separators=(",", ":")), file=stream, flush=True)
                    total += 1
                    if not row["valid"]:
                        failed.append([index, case, name])
                    value = row.get(
                        "cpu_ms", row.get("first_window_ms", row.get("first_present_ms", 0))
                    )
                    print(index, case, name, round(value, 2), row.get("error", "ok"), flush=True)
                    if failed and args.stop_on_error:
                        sys.exit(1)
                    time.sleep(0.25)
    print(total, "trials, incomplete:", failed, flush=True)
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
