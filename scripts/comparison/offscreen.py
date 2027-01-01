"""Exercise the Blood app on an offscreen Metal texture with a real PTY."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
from statistics import median
import subprocess
import tempfile
import time

from build import HERE, checkout, digest, output, run
from measure import NS_PER_TICK
from projects import contents, environment, make, profile, verify
from stress import check_peer, fixture, state

FILES = ("offscreen.py", "offscreen.c", "gutter.inc", "peer.c", "verify_tail.c", "projects.py",
         "build.py", "stress.py", "measure.py", "agent.py", "exercise.py")


def build(dest, revision, rc1=False):
    dest.mkdir(parents=True)
    for name in FILES:
        shutil.copyfile(HERE / name, dest / name)
    (dest / "exercise.py").chmod(0o700)
    for name, flags in [("peer", []), ("verify_tail", ["-framework", "CoreFoundation",
                          "-framework", "CoreGraphics", "-framework", "ImageIO"])]:
        run(dest, "/usr/bin/clang", "-Wall", "-Werror", "-O2", "-mmacosx-version-min=15.0",
            name + ".c", *flags, "-o", name)
    with tempfile.TemporaryDirectory(dir=dest) as tmp:
        source = Path(tmp) / "tree"
        commit = checkout(HERE.parents[1], revision, source)
        run(source, "git", "init", "-q")
        run(source, "scripts/platform.sh")
        package = source / "packages/beak"
        commands = re.findall(r"^    Command \{ what: \.(\w+),",
                              (package / "src/commands.blood").read_text(), re.M)
        if commands.count("Terminal") != 1:
            raise ValueError("No unique Terminal command")
        terminal = commands.index("Terminal") + 1
        if commands.count("SendReviewNotesToTerminal") != 1:
            raise ValueError("No unique Send Review command")
        review = commands.index("SendReviewNotesToTerminal") + 1
        # The hook lives exclusively in a temporary archive, at the same
        # completion check used by the headless renderer.
        metal = source / "vendor/ui/mac/metal_mac.m"
        hook = "            atomic_store(&m->offscreen_fresh, completed);\n            if (tracing)"
        body = metal.read_text()
        if body.count(hook) != 1:
            raise ValueError("Unexpected offscreen completion point")
        metal.write_text(body.replace(hook, hook.replace("if (tracing)",
                         (dest / "gutter.inc").read_text() + "\n            if (tracing)")))
        shutil.copyfile(dest / "offscreen.c", package / "offscreen.c")
        manifest = package / "package.blood"
        before = 'macos: Link { frameworks: ["AppKit"] }'
        if manifest.read_text().count(before) != 1:
            raise ValueError("Unexpected Beak package")
        manifest.write_text(manifest.read_text().replace(
            before, 'macos: Link { c_sources: ["offscreen.c"], '
            f'c_flags: ["-O2", "-DTERMINAL_COMMAND={terminal}", "-DREVIEW_COMMAND={review}"], '
            'frameworks: ["AppKit"] }'
        ))
        os.environ["BLOOD_DB"] = str(Path(tmp) / "db")
        entry = "beak.rc1.main" if rc1 else "beak.main"
        run(source, "blood", "build", entry, "--release", "-o", dest / "blood")
        info = dict(commit=commit, entry=entry, compiler=output(source, "blood", "--version"),
                    terminal_command=terminal, review_command=review, files=hashes(dest))
        (dest / "input.json").write_text(json.dumps(info, indent=2) + "\n")


def hashes(dest):
    return {f: digest(dest / f) for f in (*FILES, "blood", "peer", "verify_tail")}


def open_input(dest):
    meta = json.loads((dest / "input.json").read_bytes())
    if meta["files"] != hashes(dest):
        raise ValueError("Build or driver has changed")
    return meta


def initial(root):
    return dict(
        root=str(root), id=93, used=999, tabs=[dict(path="tide.rs", source=True, caret=348)],
        active=0, frame=dict(position=[100, 100], content_position=[100, 100],
                             content_size=[1180, 760], scale=1, maximized=False, full_screen=False,
                             display=[[0, 0], [1920, 1080]]),
    )


def observe(p, out, build, units):
    """Check each endpoint independently of the app using the published draft."""
    deadline = time.monotonic() + units * 10 + 60
    with (out / "log").open() as progress, (out / "observed").open("x") as samples:
        for i in range(units * 2):
            # Leave a margin before the next gesture. The driver reports
            # 0.95 s after motion ends. The snapshot timer is 0.7 s.
            while True:
                if p.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(f"Lost endpoint {i + 1}")
                line = progress.readline()
                if line.startswith("GUTTER "):
                    break
                if not line:
                    time.sleep(0.06)
            saved = state(out, profile(out, build))
            tab, = saved["tabs"]
            draft, = saved["drafts"]
            if (draft["path"] != "tide.rs" or tab["path"] != "tide.rs" or saved["active"] != 0
                    or saved["root"] != str(out / "Sources")):
                raise RuntimeError("Unexpected editor state")
            print(*line.split()[1:3], *tab["scroll"], tab["caret"],
                  hashlib.sha256(draft["disk"].encode()).hexdigest(),
                  hashlib.sha256(draft["text"].encode()).hexdigest(), file=samples, flush=True)


def live(dest, tag, kind, units):
    if not tag.isalnum() or not 2 <= units <= 8640:
        raise ValueError("Choose a fresh name and between 2 and 8640 ten-second cycles")
    build = open_input(dest)
    out = dest / "endurance" / tag
    out.mkdir(parents=True)
    root = make(out, "Sources", fixture("terminal"), {})
    verify(root)
    old = contents(root)
    env = environment(out, out)
    prior = out / profile(out, build) / "windows/previous"
    prior.mkdir(parents=True)
    (prior / "main.json").write_text(json.dumps(initial(root)))
    env["LAB_APP_SOAK"] = str(10 * units)
    env["LAB_STRIP"] = str(out / "gutter.bits")
    if kind == "editor":
        env["LAB_EDITOR_ONLY"] = "1"
    else:
        env["SHELL"] = str(dest / "peer")
        if kind == "output":
            env["LAB_OUTPUT_ONLY"] = "1"
    record = dict(build=build, kind=kind, units=units, root=str(root), began=time.time(),
                  ns_per_tick=NS_PER_TICK)
    (out / "plan.json").write_text(json.dumps(record, indent=2) + "\n")
    with (out / "log").open("xb") as f:
        with subprocess.Popen([dest / "blood", root, "--headless-render", out / "end.png"],
                              env=env, cwd=root, stdout=f, stderr=f, start_new_session=True) as p:
            try:
                deadline = time.monotonic() + units * 10 + 60
                (out / "pid").write_text(str(p.pid) + "\n")
                if kind != "editor":
                    for _ in range(120):
                        if (out / "home/peer.log").exists() or p.poll() is not None:
                            break
                        time.sleep(0.1)
                    if not (out / "home/peer.log").exists():
                        raise RuntimeError("Terminal did not start")
                if kind != "output":
                    observe(p, out, build, units)
                if p.wait(timeout=max(1, deadline - time.monotonic())) != 0:
                    raise RuntimeError(f"Unexpected exit {p.returncode}")
            finally:
                if p.poll() is None:
                    p.kill()
    if old != contents(root):
        raise RuntimeError("Unintended write to file")
    data = validate(dest, tag)
    (out / "receipt.json").write_text(json.dumps(data, indent=2) + "\n")
    print("Validated", kind, tag, units, "cycles,", data["seconds"], "seconds",
          data["frames"], "frames")


def checkpoints(raw, kind, units, ns_per_tick):
    if kind not in ("editor", "terminal", "output") or not 2 <= units <= 8640 or not 0 < ns_per_tick < 1e4:
        raise ValueError("Invalid trial")
    frames = re.search(r"frames: (\d+) paint, (\d+) relayout, (\d+) rebuild", raw)
    if not frames or "saved PNG:" not in raw or " (ok)" not in raw:
        raise ValueError("Missing offscreen frame")
    marks = [line.split()[1:] for line in raw.splitlines() if line.startswith("OFFSCREEN ")]
    if len(marks) != units + 1:
        raise ValueError("Incomplete checkpoints")
    if any(len(mark) != 9 for mark in marks):
        raise ValueError("Incomplete checkpoint")
    times = [float(m[1]) for m in marks]
    for i, mark in enumerate(marks):
        if (int(mark[0]) != i
                or int(mark[2]) != i * (0 if kind == "output" else 130)
                or not abs(times[i] - times[0] - i * 10) < 3
                or not all(int(n) > 0 for n in mark[3:])
                or int(mark[7]) < int(mark[6])
                or i and int(mark[8]) < int(marks[i-1][8])):
            raise ValueError(f"Bad checkpoint {i}")
    data = dict(seconds=round(times[-1] - times[0], 5), checkpoints=len(times),
                wheels_posted=int(marks[-1][2]), frames=sum(map(int, frames.groups())),
                fds=[int(row[3]) for row in marks], heap=[int(row[4]) for row in marks],
                blocks=[int(row[5]) for row in marks], footprint=[int(row[6]) for row in marks],
                peak=max(int(row[7]) for row in marks),
                cpu_ms=round((int(marks[-1][8]) - int(marks[0][8])) * ns_per_tick / 1e6, 4))
    if data["frames"] < units * (4 if kind == "output" else 30):
        raise ValueError("Too few frames")
    return data


def growth(data, units):
    """Compare complete post-warmup blocks; tiny pilots only exercise the driver."""
    if units < 90:
        return None
    start, size = min(units // 4, 180), min(units // 8, 60)
    # Include the last full block even if the run has a partial one.
    ends = sorted({*range(start + size, units + 2, size), units + 1})
    limits = {"fds": 1, "heap": 6 * 1024**2, "blocks": 12000, "footprint": 16 * 1024**2}
    medians = {}
    for key, limit in limits.items():
        values = data[key]
        if len(values) != units + 1:
            raise ValueError(f"Wrong length for {key}")
        series = [median(values[end-size:end]) for end in ends]
        if max(series) - series[0] > limit:
            raise ValueError(f"Excessive {key} growth after warmup: {max(series) - series[0]}")
        medians[key] = series
    return dict(start=start, size=size, ends=ends, limits=limits, medians=medians)


def painted(raw, units, kind):
    marks = [line.split()[1:] for line in raw.splitlines() if line.startswith("METAL ")]
    if len(marks) != units + 1:
        raise ValueError("Missing Metal receipts")
    frames = []
    for i, row in enumerate(marks):
        cycle, count, missed = map(int, row)
        if (cycle != i or missed or count < 1
                or i and count - frames[-1] < (4 if kind == "output" else 30)):
            raise ValueError(f"Missing Metal completions in cycle {i}")
        frames.append(count)
    return frames


def endpoints(raw, observed, strips, original, frames):
    # Gutter pixel grid is fixed and independent of the growing horizontal line.
    # Require identical strips for each direction throughout the run. The two
    # directions must differ: one-digit line numbers versus two-digit numbers.
    units = len(frames) - 1
    marks = [line.split()[1:] for line in raw.splitlines() if line.startswith("GUTTER ")]
    starts = [float(line.split()[2]) for line in raw.splitlines() if line.startswith("OFFSCREEN ")]
    rows = observed.splitlines()
    size = 80 * 240 // 8
    if (len(strips) != units * 2 * size or len(marks) != units * 2
            or len(starts) != units + 1 or len(rows) != units * 2):
        raise ValueError("Missing scroll samples")
    refs = [strips[:size], strips[size:2*size]]
    for phase, mask in enumerate(refs):
        for row in range(6):
            pixels = mask[row*400:(row+1)*400]
            left = sum(bin(c).count("1") for j, c in enumerate(pixels) if j % 10 < 3)
            right = sum(bin(c).count("1") for j, c in enumerate(pixels) if j % 10 >= 3)
            if left < 25 or (right < 25 if phase == 0 else right > 5):
                raise ValueError("Incorrect gutter digits")
    base = hashlib.sha256(original.encode()).hexdigest()
    for i, (row, mark) in enumerate(zip(rows, marks)):
        step, phase = i // 2 + 1, i % 2
        cycle, turn, at, frame, samples = mark
        n, side, x, y, caret, disk, draft = row.split()
        want = original[:348] + "a" * step + original[348:]
        prev = int(marks[i-1][3]) if phase else frames[step-1]
        if (int(cycle) != step or n != cycle or int(turn) != phase or side != turn
                or not abs(float(at) - starts[step-1] - (2.55 + 3 * phase)) < 0.6
                or not prev + 15 <= int(frame) <= frames[step] or int(samples) < 1
                or not 0 <= float(x) < 1e6 or float(y) != (0 if phase else 1560)
                or int(caret) != 348 + step or disk != base
                or draft != hashlib.sha256(want.encode()).hexdigest()
                or strips[i*size:(i+1)*size] != refs[phase]):
            raise ValueError(f"Bad editor evidence in cycle {step}, turn {phase}")
    return dict(endpoints=len(rows), observations=hashlib.sha256(observed.encode()).hexdigest(),
                strips=hashlib.sha256(strips).hexdigest(),
                gutters=[hashlib.sha256(r).hexdigest() for r in refs])


def validate(dest, tag):
    out = dest / "endurance" / tag
    plan = json.loads((out / "plan.json").read_bytes())
    if plan["build"] != open_input(dest):
        raise ValueError("Wrong executable")
    units, kind = plan["units"], plan["kind"]
    original = fixture("terminal")["tide.rs"]
    if contents(out / "Sources") != {"tide.rs": original.encode()}:
        raise ValueError("Wrong test file")
    saved = state(out, profile(out, plan["build"]))
    tab, = saved["tabs"]
    if tab["path"] != "tide.rs" or saved["root"] != plan["root"] or saved["active"] != 0:
        raise ValueError("Unexpected session")
    raw = (out / "log").read_text()
    data = checkpoints(raw, kind, units, plan["ns_per_tick"])
    data["growth"] = growth(data, units)
    data["completed"] = painted(raw, units, kind)
    if kind != "output":
        data.update(endpoints(raw, (out / "observed").read_text(),
                              (out / "gutter.bits").read_bytes(), original, data["completed"]))
        if tab["scroll"][1] != 0:
            raise ValueError("Did not return to top")
    data.update(plan=plan, log=digest(out / "log"), picture=digest(out / "end.png"),
                session=hashlib.sha256(json.dumps(saved, sort_keys=True).encode()).hexdigest())
    if kind != "editor":
        data["terminal"] = digest(out / "home/peer.log")
        data.update(check_peer((out / "home/peer.log").read_text(), units))
        data["tail"] = int(subprocess.check_output([dest / "verify_tail", out / "end.png"]))
    if kind != "output":
        draft, = saved["drafts"]
        want = original[:348] + "a" * units + original[348:]
        if (draft != dict(path="tide.rs", disk=original, text=want)
                or tab.get("caret") != 348 + units):
            raise ValueError("Unexpected draft or caret")
        data.update(caret=tab["caret"], draft=hashlib.sha256(want.encode()).hexdigest())
    elif saved.get("drafts"):
        raise ValueError("Unexpected edit")
    return data


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    op = parser.add_mutually_exclusive_group(required=True)
    op.add_argument("--build", help="revision, using its pinned toolchain")
    op.add_argument("--live", help="fresh alphanumeric trial name")
    op.add_argument("--audit", help="recheck a trusted archived run without launching Beak")
    parser.add_argument("--kind", choices=("terminal", "editor", "output"), default="terminal")
    parser.add_argument("--rc1", action="store_true", help="build the private RC1 entry point")
    parser.add_argument("--units", type=int, default=3, help="ten-second cycles")
    args = parser.parse_args()
    base = args.folder.resolve()
    if args.rc1 and not args.build:
        parser.error("--rc1 requires --build")
    if args.build:
        build(base, args.build, args.rc1)
    elif args.live:
        live(base, args.live, args.kind, args.units)
    else:
        receipt = json.loads((base / "endurance" / args.audit / "receipt.json").read_bytes())
        if validate(base, args.audit) != receipt:
            raise RuntimeError("Evidence changed")
        print("Verified", args.audit, receipt["seconds"], "seconds")
