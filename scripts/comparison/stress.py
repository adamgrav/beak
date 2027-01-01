"""Observe open tabs and a live terminal. Use only a spare, unlocked Mac desktop."""

import argparse
import hashlib
import json
import shutil
import statistics
import subprocess
import time
from pathlib import Path

from build import CANDIDATES, HERE, NAMES, digest
from measure import counters, quantiles
from projects import code, contents, environment, make, profile, verify


def compile_helpers(base):
    for source, name, flags in [
        ("peer.c", "peer", []),
        ("verify_tail.c", "verify_tail",
         ["-framework", "CoreFoundation", "-framework", "CoreGraphics", "-framework", "ImageIO"]),
        (
            "soak.m",
            "soak.dylib",
            [
                "-fobjc-arc",
                "-dynamiclib",
                "-framework",
                "AppKit",
                "-install_name",
                "@loader_path/soak.dylib",
            ],
        ),
    ]:
        dest = base / "bin" / name
        src = base / "tools" / source
        for path in (dest, src, dest.with_suffix(".json")):
            if path.exists() or path.is_symlink():
                raise ValueError(f"Existing output {path}")
        shutil.copyfile(HERE / source, src)
        subprocess.run(
            [
                "/usr/bin/clang",
                "-Wall",
                "-Werror",
                "-mmacosx-version-min=15.0",
                "-O2",
                *flags,
                src,
                "-o",
                dest,
            ],
            check=True,
        )
        subprocess.run(["/usr/bin/codesign", "--verify", "--strict", dest], check=True)
        dest.with_suffix(".json").write_text(
            json.dumps({"binary": digest(dest), "source": digest(src)}, indent=2) + "\n"
        )


def open_at(i):
    y = 82 + i * 24
    return f"move 110 {y}\nwait 50\nclick 110 {y} twice\nwait 300\n"


def script(kind, units):
    actions = "wait 600\nsize 1180 760\nshow\ncorner\nwait 650\n"
    if kind == "tabs":
        actions += "mark start\n"
        for i in range(25):
            actions += open_at(i)
            if i == 0 or (i + 1) % 5 == 0:
                actions += f"mark tab{i + 1}\n"
        actions += "wait 1900\nmark loaded\nwait 14000\nmark quiet\n"
        actions += "".join(open_at(i) for i in [23, 24] * 5) + "mark warm\n"
        actions += "".join(open_at(i) for i in range(5)) + "mark revisit\nwait 1450\n"
    else:
        actions += "click 92 82\nwait 2560\n"
        if kind != "output":
            # Focus once, then type at the live caret. Auto-scroll may move the
            # view as the line grows, but must never move the insertion point.
            actions += "click 600 207\nwait 200\n"
        actions += f"mark start\ncycles {units}\n"
        if kind == "output":
            actions += "wait 7850\n"
        else:
            actions += (
                "key 0 a\nwait 320\n"
                + "scroll 600 260 24\npace 20\n" * 65
                + "wait 1680\n"
                + "scroll 600 260 -24\npace 20\n" * 65
                + "wait 3200\n"
            )
        actions += "cycle\nwait 1600\n"
    return actions + "mark finish\nshot\nwait 900\nquit\n"


def state(out, folder="state"):
    (doc,) = [
        json.loads(p.read_bytes())
        for p in (out / folder).rglob("*.json")
        if p.parent.parent.name == "windows" and p.name != "settings.json"
    ]
    return doc


def payload_bytes(rows):
    # Every numbered UTF-8 row is 71 bytes until a counter outgrows its
    # minimum field. The line number starts at one, the batch number at zero.
    return (71 * rows + sum(max(0, rows + 1 - n) for n in (1_000_000, 10_000_000))
            + 20 * sum(max(0, rows // 20 - n) for n in (10_000, 100_000)))


def check_peer(peer, units):
    lines = [line.split() for line in peer.splitlines()]
    if len(lines) != 2 * units + 1:
        raise RuntimeError("Missing or repeated terminal checkpoint")
    delays = []
    for i in range(units):
        progress, rows, sent, elapsed = lines[2 * i]
        if (progress != "progress" or int(rows) != i * 1200 + 20
                or int(sent) != payload_bytes(int(rows)) or not abs(float(elapsed) - i * 10) < 3):
            raise RuntimeError(f"Bad terminal progress at {i + 1}")
        cursor, cycle, row, column, ms = lines[2 * i + 1]
        if (cursor != "cursor" or int(cycle) != i + 1 or int(row) != 2 + (i + 1) % 3
                or int(column) != 2 + (i + 1) % 35 or not 0 <= float(ms) < 3000):
            raise RuntimeError(f"Missing cursor response at {i + 1}")
        delays.append(float(ms))
    status, rows, amount, elapsed = lines[-1]
    if (status != "complete" or int(rows) != 1200 * units or int(amount) != payload_bytes(int(rows))
            or not abs(10 * units - float(elapsed)) < 3):
        raise RuntimeError("Unconfirmed terminal delivery")
    return dict(rows=int(rows), payload_bytes=int(amount), peer_seconds=float(elapsed),
                round_trips=len(delays), reply_ms=quantiles(delays))


def check_cycles(lines, units, per_cycle):
    steps = [l.split() for l in lines if l.startswith("LAB meter cycle")]
    if len(steps) != units:
        raise RuntimeError("Incomplete cycle count")
    for i, step in enumerate(steps, start=1):
        if (step[2] != f"cycle{i}" or int(step[3]) != per_cycle * i or int(step[4])):
            raise RuntimeError(f"Incomplete input at cycle {i}")


def readout(out, old, kind, units, build=None):
    lines = (out / "log").read_text(errors="replace").splitlines()
    marks = [s.split() for s in lines if s.startswith("LAB mark ")]
    table = {
        row[2]: dict(
            time=float(row[3]),
            mib=int(row[8]) / 1048576,
            peak=int(row[9]) / 1048576,
            visible=int(row[11]),
        )
        for row in marks
    }
    if not table or not all(v["visible"] for v in table.values()):
        raise RuntimeError("Occluded window")
    stats = counters(lines)
    data = {
        k: stats[k]
        for k in (
            "wall_ms",
            "cpu_ms",
            "start_mib",
            "footprint_mib",
            "peak_mib",
            "wheels_delivered",
            "wheels_pending",
            "size",
            "size_end",
        )
    }
    if data["size"] != data["size_end"] or data["size"] not in ([1180, 760, 1], [1180, 760, 2]):
        raise RuntimeError("Wrong window")
    data.update(marks=table, sha256=digest(out / "end.png"))
    doc = state(out, profile(out, build))
    paths = [k["path"] for k in doc["tabs"]]
    data.update(paths=paths, ended=paths[doc["active"]])
    if kind == "tabs":
        if (
            len(paths) != 25
            or set(paths) != set(old)
            or data["ended"] != "04.rs"
            or doc.get("drafts")
        ):
            raise RuntimeError("Tab sequence failed")
        for label, a, b in [
            ("open", "start", "loaded"),
            ("warm", "quiet", "warm"),
            ("revisit", "warm", "revisit"),
        ]:
            data[label + "_cpu_ms"] = counters(lines, a, b)["cpu_ms"]
    else:
        per_cycle = 0 if kind == "output" else 130
        check_cycles(lines, units, per_cycle)
        if (data["wheels_delivered"] != units * per_cycle or data["wheels_pending"]
                or paths != ["tide.rs"] or data["wall_ms"] < units * 10_000):
            raise RuntimeError("Missing scrolling, elapsed time or tab")
        if kind != "output":
            (draft,) = doc["drafts"]
            raw = old["tide.rs"]
            want = raw[:348] + b"a" * units + raw[348:]
            data.update(draft_sha256=hashlib.sha256(want).hexdigest(),
                        caret=doc["tabs"][0]["caret"], scroll=doc["tabs"][0]["scroll"])
            if (draft["path"] != "tide.rs" or draft["text"].encode() != want
                    or draft["disk"].encode() != raw or data["caret"] != 348 + units
                    or data["scroll"][1] != 0):
                raise RuntimeError("Unexpected draft, caret, scroll or baseline")
        elif doc.get("drafts"):
            raise RuntimeError("Output-only test changed editor contents")
        if kind != "editor":
            peer = (out / "home/peer.log").read_text()
            data.update(check_peer(peer, units))
            checker = out.parents[2] / "bin/verify_tail"
            data["footer_pixels_high"] = int(subprocess.check_output([checker, out / "end.png"]))
        fds = [int(row.split()[3]) for row in lines if row.startswith("SOAK handles ")]
        heaps = [list(map(float, row.split()[2:])) for row in lines if row.startswith("SOAK heap ")]
        if len(fds) < units or min(fds) < 0 or len(heaps) < max(1, units // 3):
            raise RuntimeError("Missing descriptor or heap samples")
        data.update(fds=fds, heap=heaps)
        samples = [table[f"cycle{i + 1}"]["mib"] for i in range(units)]
        n = min(6, units // 2)
        data.update(
            first_mib=statistics.median(samples[:n]),
            last_mib=statistics.median(samples[-n:]),
            max_mib=max(samples),
        )
    return data


def fixture(kind):
    return (
        {f"{i:02}.rs": code(3500, i) for i in range(25)}
        if kind == "tabs"
        else {"tide.rs": code(1800)}
    )


def check_build(base, name, kind):
    exe = base / "bin" / name
    info = json.loads(exe.with_suffix(".json").read_bytes())
    if (
        exe.is_symlink()
        or info["binary"] != digest(exe)
        or info["driver"] != digest(HERE / "driver.m")
        or info["name"] != name
    ):
        raise ValueError("Wrong test build")
    if kind != "tabs":
        for helper, src in (("peer", "peer.c"), ("soak.dylib", "soak.m"),
                            ("verify_tail", "verify_tail.c")):
            path = base / "bin" / helper
            meta = json.loads(path.with_suffix(".json").read_bytes())
            if (
                path.is_symlink()
                or meta["binary"] != digest(path)
                or meta["source"] != digest(HERE / src)
            ):
                raise ValueError("Unrecognized terminal fixture")
    return info


def evidence(out, info, old, kind, units):
    commands = out / "actions.txt"
    if commands.read_text() != script(kind, units):
        raise ValueError("Wrong action sequence")
    data = readout(out, old, kind, units, info)
    data.update(build=info, kind=kind, units=units, script=digest(commands), log=digest(out / "log"))
    if kind in ("output", "terminal"):
        data.update(peer=digest(out / "home/peer.log"))
    return data


def audit(base, tag, names):
    if not tag.replace("-", "").isalnum():
        raise ValueError("Invalid run name")
    at = base / "endurance" / tag
    for name in names:
        out = at / name
        saved = json.loads((out / "receipt.json").read_bytes())
        kind, units = saved["kind"], saved["units"]
        info = check_build(base, name, kind)
        expected = {key: value.encode() for key, value in fixture(kind).items()}
        if (contents(at / "Sources") != expected
                or evidence(out, info, expected, kind, units) != saved):
            raise ValueError(f"{name} failed to reproduce its {kind} receipt")
        print(name, kind, units, "verified")


def live(base, tag, names, kind, units):
    at = base / "endurance" / tag
    if (
        not tag.replace("-", "").isalnum()
        or at.exists()
        or at.is_symlink()
        or not 2 <= units <= 8640
    ):
        raise ValueError("Choose a fresh name and between 2 and 8640 ten-second cycles")
    at.mkdir(parents=True)
    files = fixture(kind)
    root = make(at, "Sources", files, {})
    old = contents(root)
    for name in names:
        info = check_build(base, name, kind)
        exe = base / "bin" / name
        verify(root)
        out = at / name
        env = environment(out, root.parent)
        commands = out / "actions.txt"
        commands.write_text(script(kind, units))
        env["LAB_SCRIPT"] = str(commands)
        if name.startswith("rust"):
            env["LAB_RESPONDER"] = "1"
        if kind != "tabs":
            env.update(
                LAB_APP_SOAK=str(units * 10),
                SHELL="/usr/bin/false" if kind == "editor" else str(base / "bin/peer"),
                DYLD_INSERT_LIBRARIES=str(base / "bin/soak.dylib"),
            )
            if kind == "editor":
                env["LAB_EDITOR_ONLY"] = "1"
        print("starting", kind, name, flush=True)
        with (
            (out / "log").open("xb") as f,
            subprocess.Popen(
                [exe, root], env=env, cwd=root, stdout=f, stderr=f, start_new_session=True
            ) as p,
        ):
            try:
                (out / "pid").write_text(str(p.pid) + "\n")
                if kind in ("terminal", "output"):
                    for _ in range(100):
                        if (out / "home/peer.log").exists():
                            break
                        if p.poll() is not None:
                            break
                        time.sleep(0.1)
                    if not (out / "home/peer.log").exists():
                        raise RuntimeError("Terminal did not start")
                if p.wait(timeout=units * 10 + 80) != 0:
                    raise RuntimeError(f"Unexpected return {p.returncode}")
            finally:
                if p.poll() is None:
                    p.kill()
        if contents(root) != old:
            raise RuntimeError("Unexpected write")
        data = evidence(out, info, old, kind, units)
        (out / "receipt.json").write_text(json.dumps(data, indent=2) + "\n")
        print(name, data["wall_ms"], data["footprint_mib"], flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("base", type=Path)
    p.add_argument("--names", nargs="+", choices=sorted(set(NAMES + CANDIDATES)), default=NAMES)
    m = p.add_mutually_exclusive_group(required=True)
    m.add_argument("--build", action="store_true")
    m.add_argument("--live", metavar="TAG")
    m.add_argument("--audit", metavar="TAG", help="recheck a trusted archived run without launching Beak")
    p.add_argument("--kind", choices=("tabs", "terminal", "output", "editor"), default="tabs")
    p.add_argument("--units", type=int, default=2, help="ten-second cycles for the terminal case")
    args = p.parse_args()
    base = args.base.resolve()
    if args.build:
        compile_helpers(base)
    elif args.audit:
        audit(base, args.audit, args.names)
    else:
        live(base, args.live, args.names, args.kind, args.units)
