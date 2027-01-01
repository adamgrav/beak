"""Replay a restored-window typing series from saved controls, strips, logs and drafts."""

import argparse
import json
import math
from pathlib import Path
from statistics import median

from build import CANDIDATES, digest
from first_key import DELAY, LABEL, PREFIX, check_state, evaluate, line_count, reference, samples
from measure import compositor, launch
from projects import code, contents
from run import orders


def recover(out, name, block, delay, old, extra, build):
    data = json.loads((out / "result.json").read_bytes())
    begin = data["begin"]
    lines = (out / "log").read_text(errors="replace").splitlines()
    (focus,) = [row.split() for row in lines if row.startswith("KEY focus ")]
    sent = [row.split() for row in lines if row.startswith("KEY sent ")]
    if not math.isfinite(begin) or len(sent) != int(delay >= 0) or (sent and sent[0][3] != focus[3]):
        raise ValueError(f"{out} invalid time, event count or recipient")
    stamp = float(sent[0][2]) if sent else None
    if stamp is not None and not math.isfinite(stamp):
        raise ValueError(f"{out} invalid key time")
    strip_times = [t for t, _ in samples(out)]
    timestamps = sorted(float(l.split()[1]) for l in lines if l.startswith("COMPOSITOR "))
    if strip_times != timestamps:
        raise ValueError(f"{out} mismatched WindowServer timestamps")
    initial = PREFIX + old[LABEL].decode()
    expected = initial if delay < 0 else initial[:3] + "a" + initial[3:]
    actual = dict(
        name=name, block=block, delay=delay, begin=begin, sent=stamp,
        draft_sha256=check_state(out, expected, old, extra, build),
        capture_sha256=digest(out / "end.png"), strip_sha256=digest(out / "strips.dat"),
        log_sha256=digest(out / "log"), **launch(lines, begin), **compositor(lines, begin, True),
    )
    if data != actual or abs(data["first_key_ms"] - 1000 * (float(focus[2]) - begin)) > 10:
        raise ValueError(f"{out} launch measurements or evidence differed")
    if not 0 <= data["constructor_ms"] <= data["first_request_ms"] <= data["first_window_ms"]:
        raise ValueError(f"{out} implausible launch order")
    return actual


def check(folder, stage=None):
    rows = [json.loads(l) for l in (folder / "results.jsonl").read_text().splitlines()]
    plan = json.loads((folder / "plan.json").read_bytes())
    names = list(plan["builds"])
    rounds, extra = plan["rounds"], plan["extra"]
    lines = line_count(plan.get("lines", 1800))
    if not names or not set(names) <= set(CANDIDATES) or not (1 <= rounds <= 30 and 0 <= extra <= 24):
        raise ValueError("Invalid trial plan")
    if stage:
        for name, info in plan["builds"].items():
            if (info["name"] != name or info["binary"] != digest(stage / "bin" / name)
                    or info["driver"] != digest(stage / "tools/driver.m")):
                raise ValueError("Build or driver differs from the frozen stage")
        obs = plan["observer"]
        if obs["binary"] != digest(stage / "bin/key-window.dylib") or any(
            digest(stage / "tools" / f) != h for f, h in obs["sources"].items()
        ):
            raise ValueError("Observer differs from the frozen stage")
    old = {LABEL: code(lines).encode(), **{f"extra{i}.rs": code(500, i).encode() for i in range(extra)}}
    if contents(folder / "source") != old:
        raise ValueError("The source changed")
    by_key = {(r["block"], r["name"]): r for r in rows}
    if len(by_key) != len(rows) or len(rows) != (rounds + 2) * len(names):
        raise ValueError("Repeated, incomplete or unexpected trials")
    order = orders(names) if len(names) > 1 else [names]
    controls = {}
    refs = {}
    for block in range(-2, rounds):
        for pos, name in enumerate(order[block % len(order)]):
            delay = {-2: -1, -1: DELAY}.get(block, 0)
            out = folder / str(block) / name
            data = recover(out, name, block, delay, old, extra, plan["builds"][name])
            data["position"] = pos
            if block == -2:
                controls[name] = data
                continue
            if block == -1:
                refs[name] = reference(
                    samples(folder / "-2" / name), samples(out), data["sent"]
                )
                if evaluate(folder, controls[name], refs[name]) != by_key[-2, name]:
                    raise ValueError("The no-input control differed")
            if evaluate(folder, data, refs[name]) != by_key[block, name]:
                raise ValueError(f"{out} first visible edit or trial position differed")
    return dict(
        series=folder.name, verified=len(rows), restored_tabs=extra + 1, source_lines=lines,
        controls=len(names) * 2,
        observed_edit_ms={
            name: round(median(by_key[i, name]["observed_edit_ms"] for i in range(rounds)), 2)
            for name in names
        },
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("series", type=Path, nargs="+")
    parser.add_argument("--stage", type=Path)
    args = parser.parse_args()
    print(json.dumps([check(folder, args.stage) for folder in args.series], indent=2))
