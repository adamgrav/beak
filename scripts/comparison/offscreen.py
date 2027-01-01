"""Exercise the Blood app on an offscreen Metal texture with a real PTY."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

from build import HERE, checkout, digest, output, run
from measure import NS_PER_TICK
from projects import contents, environment, make, verify
from stress import check_peer, fixture, state

FILES = ("offscreen.py", "offscreen.c", "peer.c", "verify_tail.c", "projects.py",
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


def profile(out, build):
    """Select the entry point's real state tree inside the synthetic home."""
    entry = build.get("entry", "beak.main")
    if entry == "beak.main":
        return Path("state")
    if entry != "beak.rc1.main":
        raise ValueError("Unknown entry point")
    if any((out / "state").iterdir()):
        raise ValueError("The private app touched the regular profile")
    return Path("home/Library/Application Support/Beak Blood RC1")


def initial(root):
    return dict(
        root=str(root), id=93, used=999, tabs=[dict(path="tide.rs", source=True, caret=348)],
        active=0, frame=dict(position=[100, 100], content_position=[100, 100],
                             content_size=[1180, 760], scale=1, maximized=False, full_screen=False,
                             display=[[0, 0], [1920, 1080]]),
    )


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
                (out / "pid").write_text(str(p.pid) + "\n")
                if kind != "editor":
                    for _ in range(120):
                        if (out / "home/peer.log").exists() or p.poll() is not None:
                            break
                        time.sleep(0.1)
                    if not (out / "home/peer.log").exists():
                        raise RuntimeError("Terminal did not start")
                if p.wait(timeout=units * 10 + 60) != 0:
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
