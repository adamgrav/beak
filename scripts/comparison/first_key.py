"""Time the first typed character in a restored draft on a dedicated test Mac."""

import argparse
import hashlib
import json
import shutil
import subprocess
import time
from pathlib import Path
from statistics import median

from build import CANDIDATES, HERE, digest
from measure import NS_PER_TICK, clock, compositor, launch
from projects import code, contents, environment, make, profile, verify
from run import machine, orders

WIDTH, HEIGHT = 340, 60
LENGTH = WIDTH * HEIGHT
LABEL = "tide.rs"
PREFIX = "// Parallel waves carry 49 boats out past beacon 3.\n"
DELAY = 800


def build(base):
    src = base / "tools"
    if digest(src / "window.m") != digest(HERE / "window.m"):
        raise ValueError("Stage the matching window observer first.")
    target = base / "bin/key-window.dylib"
    for path in (src / "first_key.h", src / "first_key.py", target, target.with_suffix(".json")):
        if path.exists() or path.is_symlink():
            raise ValueError("Use a fresh stage")
    for f in ("first_key.h", "first_key.py"):
        shutil.copyfile(HERE / f, src / f)
    subprocess.run(
        [
            "/usr/bin/clang", "-Wall", "-Werror", "-fobjc-arc", "-O2",
            "-mmacosx-version-min=15.0", "-dynamiclib", "-DBEAK_FIRST_KEY",
            src / "window.m", "-framework", "AppKit", "-framework", "QuartzCore",
            "-framework", "ScreenCaptureKit", "-framework", "CoreMedia",
            "-framework", "CoreVideo", "-install_name", "@loader_path/key-window.dylib",
            "-o", target,
        ],
        check=True,
    )
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", target], check=True)
    metadata = dict(
        binary=digest(target), sources={p: digest(src / p) for p in ("window.m", "first_key.h", "first_key.py")}
    )
    target.with_suffix(".json").write_text(json.dumps(metadata, indent=2) + "\n")


def now():
    return clock.mach_absolute_time() * NS_PER_TICK * 1.0e-9


def restore(out, root, old, extra, build=None):
    """Use disposable state with one open draft. Nothing points to the user's files."""
    path = out / profile(out, build) / "windows/previous"
    path.mkdir(mode=0o700, parents=True)
    disk = old[LABEL].decode()
    text = PREFIX + disk
    kept = dict(
        root=str(root),
        id=81313,
        used=1,
        tabs=[dict(path=LABEL, source=True, caret=3)]
        + [dict(path=f"extra{i}.rs", source=True) for i in range(extra)],
        drafts=[dict(path=LABEL, disk=disk, text=text)],
        active=0,
        frame=dict(
            position=[100, 100], content_position=[100, 100], content_size=[1180, 760],
            scale=1, maximized=False, full_screen=False, display=[[0, 0], [1920, 1080]],
        ),
    )
    (path / "window-1.json").write_text(json.dumps(kept))
    return text


def samples(out):
    lines = (out / "log").read_text(errors="replace").splitlines()
    sizes = [s.split()[3:5] for s in lines if s.startswith("OBS request ")]
    windows = [s.split()[-3:] for s in lines if s.startswith("LAB mark end ")]
    if sizes != [["1180", "760"]] or windows != [["1180", "760", "1.0"]]:
        raise ValueError("Unexpected capture or restored window geometry")
    stamps = []
    displayed = []
    for line in lines:
        if line.startswith("COMPOSITOR "):
            displayed.append(float(line.split()[1]))
        if line.startswith("KEY strip "):
            _, _, stamp, seq = line.split()
            stamps.append(float(stamp))
            if int(seq) != len(stamps):
                raise ValueError("Missing or repeated sample")
        elif line.startswith("KEY ") and not line.startswith(("KEY focus ", "KEY sent ")):
            raise ValueError(line)
    raw = (out / "strips.dat").read_bytes()
    if stamps != displayed:
        raise ValueError("Mismatched WindowServer timestamps and recorded strips")
    if not stamps or len(raw) != LENGTH * len(stamps):
        raise ValueError("Incomplete pixel evidence")
    return sorted((t, raw[i * LENGTH:(i + 1) * LENGTH]) for i, t in enumerate(stamps))


def reference(unchanged, delayed, sent):
    """Use only the stable pixels of the shifted text in the delayed control."""
    before = [image for t, image in delayed if sent - 0.55 < t < sent - 0.05]
    after = [image for t, image in delayed if t > sent + 0.12]
    if not before or not after or not unchanged:
        raise ValueError("The delayed run did not bracket the edit")
    a, b = before[-1], after[-1]
    mask = [
        i for i in range(LENGTH)
        if 3 <= i % WIDTH < WIDTH - 3 and abs(a[i] - b[i]) >= 48
        and all(abs(a[i] - prior[i]) <= 12 for prior in before)
        and all(abs(b[i] - edited[i]) <= 12 for edited in after)
    ]
    # A blinking caret or tab decoration cannot be sufficient evidence.
    if len(mask) < 150 or len({i % WIDTH for i in mask}) < 80:
        raise ValueError("The rendered line barely changed in the delayed control")
    refs = a, b, mask
    if score(unchanged, (b, a, mask))[-1][1] > 0.18:
        raise ValueError("The two unedited controls differed")
    return refs


def score(images, refs):
    a, b, mask = refs
    span = sum(abs(a[i] - b[i]) for i in mask)
    values = []
    # The window's origin can move by a few pixels between launches. Align
    # to the next (unchanged) code line, independently of the edit pixels.
    anchor = [
        i for i in range(31 * WIDTH, 51 * WIDTH)
        if 3 <= i % WIDTH < WIDTH - 3 and b[i] > 45
    ][::4]
    if len(anchor) < 60:
        raise ValueError("Missing second-line alignment reference")
    for t, image in images:
        dx = min(range(-3, 4), key=lambda x: sum(abs(image[i + x] - b[i]) for i in anchor))
        error = sum(abs(image[i + dx] - b[i]) for i in mask) / span
        values.append([t, round(error, 5)])
    return values


def check_state(out, expected, old, extra, build=None):
    (kept,) = (json.loads(p.read_bytes()) for p in (out / profile(out, build) / "windows").glob("*/*.json"))
    (draft,) = kept["drafts"]
    tabs = kept["tabs"]
    typed = expected != PREFIX + old[LABEL].decode()
    if (
        draft != dict(path=LABEL, disk=old[LABEL].decode(), text=expected)
        or tabs[kept["active"]]["path"] != LABEL
        or tabs[kept["active"]]["caret"] != 3 + int(typed)
        or len(tabs) != 1 + extra
        or sorted(t["path"] for t in tabs) != sorted(old)
    ):
        raise ValueError("Restored draft, tabs, disk baseline or caret differed")
    return hashlib.sha256(draft["text"].encode()).hexdigest()


def trial(base, folder, name, block, delay, root, old, extra, build):
    exe = base / "bin" / name
    out = folder / str(block) / name
    verify(root)
    if contents(root) != old:
        raise ValueError("Test source changed")
    out.mkdir(parents=True)
    env = environment(out, root.parent)
    initial = restore(out, root, old, extra, build)
    actions = out / "actions.txt"
    actions.write_text("wait 1850\nshot\nwait 360\nquit\n")
    env.update(
        LAB_SCRIPT=str(actions), LAB_BOOT="1", LAB_WINDOW_SAMPLES="1",
        DYLD_INSERT_LIBRARIES=str(base / "bin/key-window.dylib"),
        LAB_STRIPS=str(out / "strips.dat"), LAB_FIRST_KEY=str(delay),
    )
    with (out / "log").open("xb") as log:
        begin = now()
        subprocess.run(
            [exe, root], cwd=root, env=env, stdout=log, stderr=log,
            start_new_session=True, timeout=30, check=True,
        )
    lines = (out / "log").read_text(errors="replace").splitlines()
    if contents(root) != old:
        raise ValueError("Test source changed")
    (focused,) = [row.split() for row in lines if row.startswith("KEY focus ")]
    sent = [row.split() for row in lines if row.startswith("KEY sent ")]
    if len(sent) != int(delay >= 0) or (sent and sent[0][3] != focused[3]):
        raise ValueError("Key target or count mismatch")
    expected = initial if delay < 0 else initial[:3] + "a" + initial[3:]
    data = dict(
        name=name, block=block, delay=delay, begin=begin,
        sent=float(sent[0][2]) if sent else None,
        draft_sha256=check_state(out, expected, old, extra, build), capture_sha256=digest(out / "end.png"),
        strip_sha256=digest(out / "strips.dat"), log_sha256=digest(out / "log"),
        **launch(lines, begin), **compositor(lines, begin, True),
    )
    if abs(data["first_key_ms"] - 1000 * (float(focused[2]) - begin)) > 10:
        raise ValueError("Focus notifications disagree")
    (out / "result.json").write_text(json.dumps(data, indent=2) + "\n")
    return data


def evaluate(folder, row, refs):
    path = folder / str(row["block"]) / row["name"]
    frames = samples(path)
    errors = score(frames, refs)
    hits = [t for t, error in errors if error <= 0.18]
    row.update(mask_pixels=len(refs[2]), errors=errors)
    if row["sent"] is None:
        if hits:
            raise ValueError("A frame with no keystroke matched the edit")
    else:
        sent = row["sent"]
        if not hits or min(hits) < sent or errors[-1][1] > 0.18:
            raise ValueError("No stable, attributable first keystroke sample")
        row.update(
            sent_ms=(sent - row["begin"]) * 1000,
            observed_edit_ms=(min(hits) - row["begin"]) * 1000,
            sent_to_sample_ms=(min(hits) - sent) * 1000,
        )
        if row["sent_ms"] < row["first_key_ms"] + row["delay"] - 10:
            raise ValueError("Input before the scheduled key")
    return row


def line_count(lines):
    if type(lines) is not int or lines not in (1800, 100000):
        raise ValueError("Expected 1,800 or 100,000 source lines")
    return lines


def run(base, tag, rounds, names, extra, lines=1800):
    line_count(lines)
    if not tag.replace("-", "").isalnum() or not (1 <= rounds <= 30 and 0 <= extra <= 24):
        raise ValueError("Bad tag, count or number of additional tabs")
    if len(set(names)) != len(names):
        raise ValueError("Duplicate build")
    lib = base / "bin/key-window.dylib"
    obs = json.loads(lib.with_suffix(".json").read_bytes())
    if lib.is_symlink() or digest(lib) != obs["binary"] or any(
        digest(HERE / f) != h for f, h in obs["sources"].items()
    ):
        raise ValueError("Observer or source mismatch")
    builds = {}
    for name in names:
        exe = base / "bin" / name
        info = json.loads(exe.with_suffix(".json").read_bytes())
        if (info["name"] != name or exe.is_symlink() or digest(exe) != info["binary"]
                or info["driver"] != digest(HERE / "driver.m")):
            raise ValueError("Unrecognized build or driver")
        builds[name] = info
    folder = base / "keystroke" / tag
    folder.mkdir(mode=0o700, parents=True)
    files = {LABEL: code(lines), **{f"extra{i}.rs": code(500, i) for i in range(extra)}}
    root = make(folder, "source", files, {})
    old = contents(root)
    plan = dict(machine=machine(), builds=builds, observer=obs, rounds=rounds, extra=extra, lines=lines)
    (folder / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
    sequence = orders(names) if len(names) > 1 else [names]
    controls = {}
    rows = []
    with (folder / "results.jsonl").open("x") as stream:
        for i in range(-2, rounds):
            for position, name in enumerate(sequence[i % len(sequence)]):
                delay = {-2: -1, -1: DELAY}.get(i, 0)
                data = trial(base, folder, name, i, delay, root, old, extra, builds[name])
                data["position"] = position
                if i == -2:
                    controls[name] = data
                    print(name, "no-input control", flush=True)
                else:
                    if i == -1:
                        refs = reference(
                            samples(folder / "-2" / name), samples(folder / "-1" / name), data["sent"]
                        )
                        old_row = evaluate(folder, controls[name], refs)
                        stream.write(json.dumps(old_row) + "\n")
                        controls[name] = refs
                    row = evaluate(folder, data, controls[name])
                    stream.write(json.dumps(row) + "\n")
                    stream.flush()
                    rows.append(row)
                    print(name, i, round(row["observed_edit_ms"], 2), "ms", flush=True)
                time.sleep(0.25)
    for name in names:
        values = [r["observed_edit_ms"] for r in rows if r["name"] == name and r["block"] >= 0]
        print(name, "median", round(median(values), 2), flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("base", type=Path)
    p.add_argument("--names", nargs="+", choices=CANDIDATES, default=CANDIDATES)
    p.add_argument("--rounds", type=int, default=6)
    p.add_argument("--lines", type=int, choices=(1800, 100000), default=1800,
                   help="line count in the source file under the restored draft")
    p.add_argument("--extra", type=int, default=0, help="additional tabs restored with the draft")
    action = p.add_mutually_exclusive_group(required=True)
    action.add_argument("--build", action="store_true")
    action.add_argument("--live")
    args = p.parse_args()
    base = args.base.resolve()
    if args.build:
        build(base)
    else:
        run(base, args.live, args.rounds, args.names, args.extra, args.lines)
