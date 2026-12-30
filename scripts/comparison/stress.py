"""Observe open tabs and a live terminal. Use only a spare, unlocked Mac desktop."""

import argparse
import hashlib
import json
import shutil
import statistics
import subprocess
import time
from pathlib import Path

from build import HERE, NAMES, digest
from measure import counters
from projects import code, contents, environment, make, verify


def compile_helpers(base):
    for source, name, flags in [
        ("peer.c", "peer", []),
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
        actions += "click 92 82\nwait 2560\nmark start\n"
        for i in range(units):
            actions += (
                "click 600 207\nwait 200\nkey 0 a\nwait 320\n"
                + "scroll 600 260 24\npace 20\n" * 65
                + "wait 1680\n"
                + "scroll 600 260 -24\npace 20\n" * 65
                + f"wait 5200\nmark cycle{i + 1}\n"
            )
        actions += "wait 1600\n"
    return actions + "mark finish\nshot\nwait 900\nquit\n"


def state(out):
    (doc,) = [
        json.loads(p.read_bytes())
        for p in (out / "state").rglob("*.json")
        if p.parent.parent.name == "windows" and p.name != "settings.json"
    ]
    return doc


def readout(out, old, kind, units):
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
    doc = state(out)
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
        if (
            data["wheels_delivered"] != units * 130
            or data["wheels_pending"]
            or paths != ["tide.rs"]
        ):
            raise RuntimeError("Missing scrolling or tab")
        (draft,) = doc["drafts"]
        raw = old["tide.rs"]
        want = raw[:348] + b"a" * units + raw[348:]
        data["draft_sha256"] = hashlib.sha256(want).hexdigest()
        if draft["text"].encode() != want or draft["disk"].encode() != raw:
            raise RuntimeError("Unexpected draft or baseline")
        peer = (out / "home/peer.log").read_text()
        (out / "peer.log").write_text(peer)
        status, rows, amount, elapsed = peer.splitlines()[-1].split()
        if (
            status != "complete"
            or int(rows) != 1200 * units
            or abs(10 * units - float(elapsed)) > 2
        ):
            raise RuntimeError("Unconfirmed terminal delivery")
        fds = [int(row.split()[3]) for row in lines if row.startswith("SOAK handles ")]
        if len(fds) < units or min(fds) < 0:
            raise RuntimeError("Missing descriptor samples")
        data.update(rows=int(rows), payload_bytes=int(amount), peer_seconds=float(elapsed), fds=fds)
        samples = [table[f"cycle{i + 1}"]["mib"] for i in range(units)]
        n = min(6, units // 2)
        data.update(
            first_mib=statistics.median(samples[:n]),
            last_mib=statistics.median(samples[-n:]),
            max_mib=max(samples),
        )
    return data


def live(base, tag, names, kind, units):
    at = base / "endurance" / tag
    if (
        not tag.replace("-", "").isalnum()
        or at.exists()
        or at.is_symlink()
        or not 2 <= units <= 360
    ):
        raise ValueError("Choose a fresh name and between 2 and 360 ten-second cycles")
    at.mkdir(parents=True)
    files = (
        {f"{i:02}.rs": code(3500, i) for i in range(25)}
        if kind == "tabs"
        else {"tide.rs": code(1800)}
    )
    root = make(at, "Sources", files, {})
    old = contents(root)
    for name in names:
        exe = base / "bin" / name
        info = json.loads(exe.with_suffix(".json").read_bytes())
        if (
            exe.is_symlink()
            or info["binary"] != digest(exe)
            or info["driver"] != digest(HERE / "driver.m")
            or info["name"] != name
        ):
            raise ValueError("Wrong test build")
        verify(root)
        out = at / name
        env = environment(out, root.parent)
        commands = out / "actions.txt"
        commands.write_text(script(kind, units))
        env["LAB_SCRIPT"] = str(commands)
        if name.startswith("rust"):
            env["LAB_RESPONDER"] = "1"
        if kind == "terminal":
            for helper, src in (("peer", "peer.c"), ("soak.dylib", "soak.m")):
                path = base / "bin" / helper
                meta = json.loads(path.with_suffix(".json").read_bytes())
                if (
                    path.is_symlink()
                    or meta["binary"] != digest(path)
                    or meta["source"] != digest(HERE / src)
                ):
                    raise ValueError("Unrecognized terminal fixture")
            env.update(
                LAB_APP_SOAK=str(units * 10),
                SHELL=str(base / "bin/peer"),
                DYLD_INSERT_LIBRARIES=str(base / "bin/soak.dylib"),
            )
        print("starting", kind, name, flush=True)
        with (
            (out / "log").open("xb") as f,
            subprocess.Popen(
                [exe, root], env=env, cwd=root, stdout=f, stderr=f, start_new_session=True
            ) as p,
        ):
            try:
                if kind == "terminal":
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
        data = readout(out, old, kind, units)
        data.update(build=info, kind=kind, script=digest(commands))
        (out / "receipt.json").write_text(json.dumps(data, indent=2) + "\n")
        print(name, data["wall_ms"], data["footprint_mib"], flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("base", type=Path)
    p.add_argument("--names", nargs="+", choices=NAMES, default=NAMES)
    m = p.add_mutually_exclusive_group(required=True)
    m.add_argument("--build", action="store_true")
    m.add_argument("--live", metavar="TAG")
    p.add_argument("--kind", choices=("tabs", "terminal"), default="tabs")
    p.add_argument("--units", type=int, default=2, help="ten-second cycles for the terminal case")
    args = p.parse_args()
    base = args.base.resolve()
    if args.build:
        compile_helpers(base)
    else:
        live(base, args.live, args.names, args.kind, args.units)
