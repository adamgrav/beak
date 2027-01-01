"""Check balanced three-way runs and summarize matched blocks. Standard library only."""

import argparse
import json
import math
from collections import Counter, defaultdict
from itertools import permutations
from pathlib import Path
from statistics import quantiles

from build import CANDIDATES, NAMES, STOCK

HISTORICAL = ("blood-original", "blood")
UPGRADE = ("blood", "blood-next")
LABELS = {
    "rust": "Stock Rust",
    "rust-tuned": "Tuned Rust",
    "blood": "Blood",
    "blood-original": "Original Blood",
    "blood-next": "Updated Blood",
}
CASES = {
    "start": ("code", "launch"),
    "type": ("code", "type"),
    "large": ("long", "type"),
    "source": ("code", "scroll"),
    "diff": ("changes-25", "scroll"),
    "markdown": ("markdown", "scroll"),
    "idle": ("code", "idle"),
    "empty": ("empty", "idle"),
    "hidden": ("code", "hidden"),
    "module": ("module", "scroll"),
    "dense": ("dense", "scroll"),
    "longscroll": ("long", "scroll"),
    "glide": ("glide", "scroll"),
}
START = ("first_present_ms", "first_key_ms", "first_unoccluded_ms", "ready_ms", "first_request_ms")
WINDOW_START = ("first_window_ms", "registration_ms") + START[1:]
WINDOW_TAILS = tuple(
    f"{name}.{p}"
    for name in ("input_to_window_ms", "window_pacing_ms", "sample_lag_ms", "schedule_lateness_ms")
    for p in ("p50", "p95", "p99", "p100")
)
COMMON = (
    "cpu_ms",
    "instructions_m",
    "cycles_m",
    "footprint_mib",
    "peak_mib",
    "start_mib",
    "wall_ms",
    "irq_wakes",
    "idle_wakes",
    "child_cpu_ms",
    "cpu_energy_mj",
    "p_cpu_ms",
    "gpu_total_ms",
    "presented",
    "submitted",
    "not_presented",
    "io_read",
    "io_write",
)
TAILS = tuple(
    f"{name}.{p}"
    for name in ("pacing_ms", "injection_to_present_ms", "schedule_lateness_ms", "gpu_ms")
    for p in ("p50", "p95", "p99", "p100")
)
SETTLING = tuple(
    "settling." + k
    for k in ("cpu_ms", "wall_ms", "irq_wakes", "submitted", "presented", "cpu_energy_mj")
)
TOTALS = (
    "injections",
    "covered",
    "presented",
    "submitted",
    "not_presented",
    "intervals",
    "gaps_over_25ms",
    "gaps_over_50ms",
    "gaps_over_100ms",
    "delay_over_50ms",
    "delay_over_100ms",
    "window_samples",
    "window_covered",
    "window_intervals",
    "window_gaps_over_25ms",
    "window_gaps_over_50ms",
    "window_gaps_over_100ms",
    "window_delay_over_50ms",
    "window_delay_over_100ms",
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def stats(values):
    q1, mid, q3 = quantiles(values, n=4, method="inclusive")
    return dict(n=len(values), min=min(values), q1=q1, median=mid, q3=q3, max=max(values))


def sample(row, key):
    value = row
    for part in key.split("."):
        value = value.get(part)
        if value is None:
            return None
    require(math.isfinite(value) and value >= 0, f"Bad {key}")
    return value


def names_for(builds):
    for names in (NAMES, CANDIDATES, HISTORICAL, UPGRADE):
        if set(builds) == set(names):
            return names
    raise ValueError("Need all three builds or a separate Blood pair")


def checked(plan, records):
    rounds = plan["rounds"]
    cases = plan["measurements"]
    mode = plan.get("mode", "metal")
    require(mode in ("resources", "metal", "window"), "Unknown measurement mode")
    require(mode != "window" or plan.get("observer"), "No observer provenance")
    require(
        mode != "resources" or (plan.get("pictures") and "start" not in cases),
        "Resource trials require app captures and exclude launch",
    )
    require(rounds >= 6 and rounds % 6 == 0, "Need complete six-block cycles")
    names = names_for(plan["builds"])
    if "rust_wheel" in plan:
        require(plan["rust_wheel"] in ("marker", "consume", "native"), "Unknown Rust wheel route")
        for r in records:
            if r["workload"] == "scroll":
                expected = plan["rust_wheel"] if r["name"].startswith("rust") else "native"
                require(r.get("wheel_route") == expected, "Wrong wheel route")
    private = [n for n, b in plan["builds"].items() if b.get("entry") == "beak.rc1.main"]
    require(not private or private == ["blood-next"], "Unexpected RC1 profile")
    require(plan.get("wait_ready", True) is (not private), "Inconsistent ready polling")
    if names == CANDIDATES:
        rust, base, candidate = (plan["builds"][name] for name in names)
        require(
            rust["commit"] == STOCK
            and all(b["compiler"].split()[:1] == ["blood"] for b in (base, candidate))
            and base["commit"] != candidate["commit"]
            and base["binary"] != candidate["binary"],
            "Expected released Rust and two different Blood revisions",
        )
    if names == UPGRADE:
        old, new = (plan["builds"][name] for name in names)
        require(
            old["compiler"].split()[:1] == new["compiler"].split()[:1] == ["blood"]
            and len(old["compiler"].split()) > 1
            and len(new["compiler"].split()) > 1
            and old["compiler"].split()[1] != new["compiler"].split()[1]
            and old["binary"] != new["binary"],
            "Expected two distinct Blood releases and binaries",
        )
    if names == HISTORICAL:
        require(
            mode == "resources" and "diff" not in cases,
            "Only matching original Blood workloads are supported",
        )
    require(len({v["driver"] for v in plan["builds"].values()}) == 1, "Mixed test drivers")
    require(all(v["name"] == k for k, v in plan["builds"].items()), "Wrong build names")
    require(cases and len(set(cases)) == len(cases) and set(cases) <= CASES.keys(), "Bad case list")
    grouped = {case: defaultdict(dict) for case in cases}
    for r in records:
        case, i, name = r["case"], r["block"], r["name"]
        context = f"{case} block {i} {name}"
        require(r["valid"] is True, context + " failed: " + str(r.get("error", "unknown")))
        require(case in grouped and 0 <= i < rounds and name in names, context + " unplanned trial")
        require(r.get("mode", "metal") == mode, context + " different measurement mode")
        if plan.get("pictures") and case != "start":
            require(len(r.get("capture_sha256", "")) == 64, context + " missing capture")
        block = grouped[case][i]
        require(name not in block, context + " duplicate")
        require((r["project"], r["workload"]) == CASES[case], context + " wrong case")
        active = CASES[case][1] in ("type", "scroll")
        require(r["events"] == (plan["events"] if active else 0), context + " wrong workload size")
        if private:
            require(r.get("ready_ms") is None, context + " invalid ready-file claim")
        if case == "start":
            required = WINDOW_START if mode == "window" else START
            if private:
                required = tuple(k for k in required if k != "ready_ms")
            require(
                all(sample(r, key) for key in required), context + " missing startup measurement"
            )
            require(("repeat" in r) == plan.get("repeat_start", False), context + " missing relaunch")
            if "repeat" in r:
                other = r["repeat"]
                require(private and mode == "window" and other["size"] == r["size"]
                        and other.get("launch_window") and other.get("restored_session")
                        and other.get("initial_session") and all(sample(other, k) for k in required),
                        context + " mismatched repeat launch")
        else:
            require(
                r["size"] == r["size_end"] and r["size"] in ([1180, 760, 1], [1180, 760, 2]),
                context + " geometry",
            )
            require(r["hidden" if case == "hidden" else "visible"], context + " occluded")
            require(r["injections"] == r["events"], context + " missed inputs")
            require(
                all(
                    sample(r, key) > 0 for key in ("cpu_ms", "footprint_mib", "peak_mib", "wall_ms")
                ),
                context + " missing counters",
            )
            if active:
                if mode == "resources":
                    require(
                        r["submitted"] > 0
                        and r["gpu_total_ms"] > 0
                        and "presented" not in r
                        and "pacing_ms" not in r,
                        context + " ambiguous resource trace",
                    )
                else:
                    if mode == "window":
                        count, covered = "window_samples", "window_covered"
                        keys = ("input_to_window_ms.p95", "window_pacing_ms.p95")
                    else:
                        count, covered = "presented", "covered"
                        keys = ("injection_to_present_ms.p95", "pacing_ms.p95")
                    require(
                        r[covered] >= 0.95 * r["events"] and r[count] > 0,
                        context + " missing presentations",
                    )
                    require(
                        all(sample(r, key) is not None for key in keys), context + " missing tails"
                    )
                if r["workload"] == "type":
                    require(r["draft_matches"] and r["draft_sha256"], context + " draft")
                else:
                    require(
                        r["scroll_matches"] and r["distance"] == r["events"] * 24,
                        context + " scroll",
                    )
        block[name] = r
    for case, found in grouped.items():
        require(len(found) == rounds, case + " missing block")
        orders = Counter()
        for block in found.values():
            require(set(block) == set(names), case + " missing build")
            require(
                {r["position"] for r in block.values()} == set(range(len(names))),
                case + " wrong positions",
            )
            orders[tuple(sorted(block, key=lambda name: block[name]["position"]))] += 1
        require(
            orders
            == Counter({p: rounds // math.factorial(len(names)) for p in permutations(names)}),
            case + " unbalanced",
        )
        rows = [r for b in found.values() for r in b.values()]
        for field in ("size", "max_hz", "low_power", "path", "draft_sha256", "distance"):
            require(
                len({json.dumps(r.get(field)) for r in rows}) == 1, case + " mismatched " + field
            )
    return {case: [found[i] for i in range(rounds)] for case, found in grouped.items()}


def describe(case, blocks):
    names = names_for(blocks[0])
    pairs = [(value, ref) for i, value in enumerate(names) for ref in names[:i]]
    active = CASES[case][1] in ("type", "scroll")
    keys = START if case == "start" else COMMON + (TAILS if active else SETTLING)
    rows = [r for b in blocks for r in b.values()]
    if rows[0].get("mode") == "window":
        # Capturing a window has a cost. Keep resource measurements separate.
        keys = WINDOW_START if case == "start" else WINDOW_TAILS + ("window_samples",)
        if case == "start" and "repeat" in rows[0]:
            keys += tuple("repeat." + k for k in WINDOW_START)
    result = dict(
        rounds=len(blocks),
        max_hz=rows[0].get("max_hz"),
        size=rows[0].get("size"),
        events=rows[0]["events"],
        thermal=dict(Counter(r["thermal"] for r in rows if "thermal" in r)),
        metrics={},
        totals={},
        ratios={},
    )
    for key in keys:
        series = {name: [sample(row[name], key) for row in blocks] for name in names}
        # Never compare unequal sample sizes, e.g. if ri_cpu_energy is unavailable.
        if any(None in a for a in series.values()):
            continue
        result["metrics"][key] = {name: stats(a) for name, a in series.items()}
        for name, base in pairs:
            if min(series[base]) <= 0:
                continue
            ratios = [a / b for a, b in zip(series[name], series[base])]
            result["ratios"].setdefault(name + "/" + base, {})[key] = dict(
                **stats(ratios), lower=sum(r < 1 for r in ratios), equal=sum(r == 1 for r in ratios)
            )
    if active:
        for key in TOTALS:
            if all(key in r for r in rows):
                result["totals"][key] = {name: sum(b[name][key] for b in blocks) for name in names}
    return result


def summarize(folders):
    results = {}
    runs = []
    header = None
    for folder in folders:
        plan = json.loads((folder / "plan.json").read_bytes())
        records = [json.loads(line) for line in (folder / "results.jsonl").read_text().splitlines()]
        by_case = checked(plan, records)
        require(not results.keys() & by_case.keys(), "Duplicate case across series")
        shared = {key: plan[key] for key in ("machine", "builds", "scripts")}
        shared.update(mode=plan.get("mode", "metal"), observer=plan.get("observer"),
                      rust_wheel=plan.get("rust_wheel"))
        if header is None:
            header = shared
        require(header == shared, "Different hosts, builds or scripts. Summarize separately.")
        runs.append(
            dict(
                series=folder.name,
                trials=len(records),
                timestamp=plan["timestamp"],
                seed=plan["seed"],
            )
        )
        for case, blocks in by_case.items():
            results[case] = describe(case, blocks)
    sizes = {tuple(r["size"]) for c, r in results.items() if c != "start"}
    require(len(sizes) <= 1, "Different window geometry between workloads")
    require(len({r["size"][2] for r in results.values() if r["size"]}) <= 1, "Mixed backing scales")
    require(len({r["max_hz"] for r in results.values() if r["max_hz"]}) <= 1, "Mixed refresh rates")
    return dict(**header, runs=runs, cases={c: results[c] for c in CASES if c in results})


def markdown(report):
    names = names_for(report["builds"])
    heading = {
        NAMES: "Three-way measurements",
        CANDIDATES: "Released Rust, reference Blood and candidate",
        HISTORICAL: "Original and current Blood",
        UPGRADE: "Blood toolchain comparison",
    }
    print("# " + heading[names] + "\n")
    print(
        "Medians across complete blocks. The last columns use the median of within-block ratios. Negative changes mean lower values.\n"
    )
    cells = [LABELS[n] for n in names] + [
        LABELS[names[-1]] + " vs " + LABELS[n] for n in names[:-1]
    ]
    print("| Case | Blocks | Metric | " + " | ".join(cells) + " |")
    print("|---|---:|---|" + "---:|" * len(cells))
    for case, result in report["cases"].items():
        for key in (
            "first_request_ms",
            "first_present_ms",
            "first_window_ms",
            "repeat.first_request_ms",
            "repeat.first_key_ms",
            "repeat.first_window_ms",
            "input_to_window_ms.p95",
            "input_to_window_ms.p99",
            "window_pacing_ms.p95",
            "window_pacing_ms.p99",
            "first_key_ms",
            "cpu_ms",
            "instructions_m",
            "footprint_mib",
            "peak_mib",
            "cpu_energy_mj",
            "gpu_total_ms",
            "injection_to_present_ms.p95",
            "injection_to_present_ms.p99",
            "pacing_ms.p95",
            "pacing_ms.p99",
        ):
            if key not in result["metrics"]:
                continue
            nums = [f"{result['metrics'][key][name]['median']:.2f}" for name in names]
            for ref in names[:-1]:
                change = result["ratios"].get(names[-1] + "/" + ref, {}).get(key)
                nums.append(f"{(change['median'] - 1) * 100:+.1f}%" if change else "—")
            print(f"| {case} | {result['rounds']} | {key} | " + " | ".join(nums) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "folders", nargs="+", type=Path, help="series directories from one test host"
    )
    parser.add_argument(
        "--json", action="store_true", help="retain all metrics, ranges, counts and ratios"
    )
    args = parser.parse_args()
    try:
        report = summarize(args.folders)
    except (ValueError, TypeError, OSError, KeyError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(report, indent=2, allow_nan=False))
    else:
        markdown(report)


if __name__ == "__main__":
    main()
