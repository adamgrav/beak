"""Rehearse a Rust tab handoff, forced exit, RC1 restart and return to Rust."""

import argparse
import json
import os
from pathlib import Path
import plistlib
import shutil
import signal
import subprocess
import time

from build import HERE, STOCK, digest
from projects import code, contents, environment, make, verify

NAME = "Beak Blood RC1.app"
IDENTIFIER = "io.github.adamgrav.BeakBlood.RC1"
PROGRAM = "Contents/MacOS/beak"
DOC = "tide.rs"


def build(base, app):
    """Add the separate test driver to a fresh comparison stage, outside the app."""
    if app.name != NAME or (base / NAME).exists():
        raise ValueError("Supply the RC1 app and a fresh stage")
    tools = base / "tools"
    staged = base / NAME
    subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", app], check=True)
    shutil.copytree(app, staged)
    for path in (HERE / "recovery.py", HERE.parent / "rc1_profile.py"):
        if (tools / path.name).exists():
            raise ValueError("Stage already has a recovery check")
        shutil.copyfile(path, tools / path.name)
    source = tools / "driver.m"
    text = source.read_text()
    guard = "__attribute__((constructor)) static void install_test_driver(void) {"
    if text.count(guard) != 1 or source.read_bytes() != (HERE / "driver.m").read_bytes():
        raise ValueError("Unexpected driver")
    # Keep the driver out of every subprocess and any other bundle.
    text = text.replace(guard, guard + '''
    unsetenv("DYLD_INSERT_LIBRARIES");
    @autoreleasepool {
        if (![NSBundle.mainBundle.bundleIdentifier isEqualToString:@"io.github.adamgrav.BeakBlood.RC1"])
            _exit(81);
    }''')
    helper = base / "bin/recovery.dylib"
    generated = tools / "recovery_driver.m"
    if helper.exists() or generated.exists():
        raise ValueError("Helper already present")
    generated.write_text(text)
    flags = []
    for framework in ("AppKit", "ScreenCaptureKit", "Metal", "QuartzCore"):
        flags += ["-framework", framework]
    subprocess.run(["/usr/bin/clang", "-O2", "-fobjc-arc", "-dynamiclib",
                    "-install_name", "@loader_path/recovery.dylib", "-mmacosx-version-min=15.0",
                    generated, *flags, "-o", helper], check=True)
    files = [source, generated, helper, staged / PROGRAM, tools / "recovery.py",
             tools / "rc1_profile.py", tools / "projects.py"]
    (tools / "recovery.json").write_text(json.dumps({str(p.relative_to(base)): digest(p)
                                                     for p in files}, indent=2) + "\n")


def profile(root):
    return {str(p.relative_to(root)): digest(p) for p in root.rglob("*") if p.is_file()}


def latest(state):
    paths = list((state / "windows").glob("*/*.json"))
    if len(paths) != 1:
        raise ValueError("Expected exactly one window")
    path = paths[0]
    with path.open("rb") as f:
        return path, json.load(f)


def assert_draft(state, root, disk, expected, caret):
    path, saved = latest(state)
    draft, = saved["drafts"]
    tab, = saved["tabs"]
    if (saved["root"] != str(root) or saved["active"] != 0 or tab["path"] != DOC
            or tab["caret"] != caret or draft != dict(path=DOC, text=expected, disk=disk)
            or list((state / "windows").glob("*/transfer-v1"))):
        raise ValueError("Unexpected recovered tab, draft, baseline, caret or pending transfer")
    return path, saved


def session(exe, env, root, tag, press=False, interrupt=None):
    out = root.parent / tag
    out.mkdir()
    script = out / "actions.txt"
    script.write_text("wait 1050\n" + ("key 0 a\n" if press else "") +
                      "wait 1450\nmark checked\nshot\nwait " +
                      ("18000" if interrupt else "650") + "\nquit\n")
    options = dict(env, LAB_SCRIPT=str(script), LAB_BOOT="1")
    if exe.name == "beak":
        options["DYLD_INSERT_LIBRARIES"] = str(exe.parents[3] / "bin/recovery.dylib")
    verify(root)
    old = contents(root)
    with (out / "log").open("xb") as f:
        with subprocess.Popen([exe] if exe.name == "beak" else [exe, root], cwd=root,
                              env=options, start_new_session=True, stdout=f, stderr=f) as process:
            try:
                if interrupt:
                    until = time.monotonic() + 17
                    while time.monotonic() < until and process.poll() is None:
                        if (out / "end.png").is_file() and (out / "end.png").stat().st_size:
                            try:
                                assert_draft(*interrupt)
                            except (KeyError, ValueError, FileNotFoundError):
                                time.sleep(0.1)
                                continue
                            process.kill()
                            break
                        time.sleep(0.05)
                    else:
                        raise ValueError("Edited draft never reached recovery storage")
                rc = process.wait(timeout=35)
                if rc != (-signal.SIGKILL if interrupt else 0):
                    raise ValueError(f"{tag} exited with {rc}")
            finally:
                if process.poll() is None:
                    process.kill()
    validate_sessions(out, bool(interrupt))
    if contents(root) != old:
        raise ValueError("The test project changed")
    print(tag, "verified", flush=True)
    return dict(exit=rc, picture=digest(out / "end.png"), log=digest(out / "log"))


def validate_sessions(out, interrupted):
    log = (out / "log").read_text(errors="replace").splitlines()
    marks = [line.split() for line in log if line.startswith("LAB mark checked ")]
    owners = [line.split() for line in log if line.startswith("LAB owner ")]
    if (len(marks) != 1 or len(marks[0]) != 15 or marks[0][11] != "1"
            or not any(s.startswith("BOOT NSWindowDidBecomeKeyNotification") for s in log)
            or not any(s.startswith("BOOT drawable ") for s in log)):
        raise ValueError(f"{out.name} lacked focus or a visible draw")
    # Ownership is published at orderly shutdown, never required of a killed child.
    if not interrupted and (len(owners) != 1 or owners[0][4:] != ["1", "1", "1"]
                            or int(owners[0][3]) <= 0):
        raise ValueError(f"{out.name} launch window mismatch")
    picture = (out / "end.png").read_bytes()
    if (not picture.startswith(b"\x89PNG\r\n\x1a\n") or not picture.endswith(b"IEND\xaeB\x60\x82")
            or min(int.from_bytes(picture[off:off + 4], "big") for off in (16, 20)) < 320):
        raise ValueError("Missing or incomplete test window image")


def audit(at, app, rust):
    """Check a saved rehearsal, including when copied to another machine."""
    result = json.loads((at / "receipt.json").read_bytes())
    if (result["app"] != app or result["rust"] != rust or rust["commit"] != STOCK
            or result["import"]["copied"] is not True or result["import"]["files"] != 5
            or any(result["import"].get(k) != 1 for k in ("window", "transfer", "zoom", "settings"))):
        raise ValueError("Build or import mismatch")
    for step, folder in (("start", "original"), ("kill", "edited"),
                         ("restart", "restart"), ("return", "rollback")):
        out = at / folder
        validate_sessions(out, step == "kill")
        actions = (out / "actions.txt").read_text().splitlines()
        if (result[step] != dict(exit=-signal.SIGKILL if step == "kill" else 0,
                                 picture=digest(out / "end.png"), log=digest(out / "log"))
                or [x for x in actions if not x.startswith("wait ")] !=
                (["key 0 a"] if step in ("start", "kill") else []) + ["mark checked", "shot", "quit"]):
            raise ValueError("Trial record or input mismatch")
    src = at / "rust/state"
    dst = at / "candidate/home/Library/Application Support/Beak Blood RC1"
    prefs = at / "candidate/config/beak-blood-rc1/settings.json"
    root = Path(latest(src)[1]["root"])
    disk = code(1800)
    if (root.name != "Sources" or contents(at / "Sources") != {DOC: disk.encode()}
            or (dst / "Updates").exists() or (src / "Updates/EXCLUDED").read_text() != "unrelated"
            or prefs.read_bytes() != (at / "rust/settings.json").read_bytes()
            or json.loads(prefs.read_bytes()) != {"size": 14, "tabWidth": 2}
            or (dst / "zoom").read_text() != "1.1" or (src / "zoom").read_text() != "1.1"
            or profile(at / "candidate/state") or profile(at / "candidate/ready")):
        raise ValueError("Profile, preferences or project contents changed")
    assert_draft(src, root, disk, "// a→inherited αβ 水 🙂\n" + disk, 7)
    assert_draft(dst, root, disk, "// a→ainherited αβ 水 🙂\n" + disk, 8)


def live(base, tag, audit_only=False):
    from rc1_profile import migrate
    if not tag.replace("-", "").isalnum() or HERE != base / "tools":
        raise ValueError("Run from tools in a fresh stage")
    meta = json.loads((HERE / "recovery.json").read_bytes())
    for name, value in meta.items():
        path = base / name
        if not path.resolve().is_relative_to(base) or path.is_symlink() or digest(path) != value:
            raise ValueError(f"Changed build input {name}")
    app = base / NAME
    exe = app / PROGRAM
    rust = base / "bin/rust"
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    rev = json.loads(rust.with_suffix(".json").read_bytes())
    if (rev["commit"] != STOCK or rev["binary"] != digest(rust)
            or rev["driver"] != digest(HERE / "driver.m")
            or info["CFBundleIdentifier"] != IDENTIFIER or b"LAB_SCRIPT" in exe.read_bytes()):
        raise ValueError("Wrong baseline, app identity or driver")
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--deep", app], check=True)
    at = base / "recovery" / tag
    if audit_only:
        audit(at, digest(exe), rev)
        print("Saved transfer, both profiles, window records and rollback verified.")
        return
    at.mkdir(parents=True)
    disk = code(1800)
    root = make(at, "Sources", {DOC: disk}, {})
    rust_env = environment(at / "rust", at)
    src = Path(rust_env["BEAK_STATE"])
    profile_dir = src / "windows/previous"
    profile_dir.mkdir(parents=True)
    seed = "// inherited αβ 水 🙂\n" + disk
    kept = dict(root=str(root), id=468, used=999, tabs=[dict(path=DOC, source=True, caret=3)],
                active=0, drafts=[dict(path=DOC, disk=disk, text=seed)])
    (profile_dir / "main.json").write_text(json.dumps(kept))
    results = dict(app=digest(exe), rust=rev)
    results["start"] = session(rust, rust_env, root, "original", press=True)
    first = seed[:3] + "a" + seed[3:]
    path, edited = assert_draft(src, root, disk, first, 4)
    if path.name != "main.json":
        raise ValueError("Expected the Rust main window")
    # Interrupt the transfer after the intent has been persisted, before writing either half.
    transfer = path.parent / "transfer-v1"
    moved = first[:4] + "→" + first[4:]
    edited["drafts"][0]["text"] = moved
    edited["tabs"][0]["caret"] = 7
    transfer.write_text(json.dumps({"main": {}, "window-1": edited}, ensure_ascii=False))
    settings = at / "rust/settings.json"
    settings.write_text('{"size":14,"tabWidth":2}')
    (src / "zoom").write_text("1.1")
    (src / "Updates").mkdir()
    (src / "Updates/EXCLUDED").write_text("unrelated")
    saved = profile(at / "rust")
    env = environment(at / "candidate", at)
    home, config = Path(env["HOME"]), Path(env["XDG_CONFIG_HOME"])
    state = home / "Library/Application Support/Beak Blood RC1"
    prefs = config / "beak-blood-rc1/settings.json"
    results["import"] = migrate(src, settings, home, config)
    if (results["import"].get("transfer") != 1 or not (state / transfer.relative_to(src)).is_file()
            or (state / "Updates").exists() or prefs.read_bytes() != settings.read_bytes()):
        raise ValueError("Incorrect import")
    second = moved[:5] + "a" + moved[5:]
    expected = state, root, disk, second, 8
    results["kill"] = session(exe, env, root, "edited", press=True, interrupt=expected)
    results["restart"] = session(exe, env, root, "restart")
    assert_draft(*expected)
    if (profile(at / "rust") != saved or profile(Path(env["BEAK_STATE"]))
            or profile(Path(env["BEAK_READY"]).parent) or (state / "Updates").exists()
            or (home / "Library/Application Support/Beak Blood").exists()
            or (home / "Library/Application Support/Beak Review").exists()
            or (home / "Library/Application Support/Beak").exists()
            or prefs.read_bytes() != settings.read_bytes()):
        raise ValueError("Unexpected writes outside the candidate profile")
    results["return"] = session(rust, rust_env, root, "rollback")
    assert_draft(src, root, disk, moved, 7)
    assert_draft(*expected)
    if contents(root) != {DOC: disk.encode()}:
        raise ValueError("The test file changed")
    (at / "receipt.json").write_text(json.dumps(results, indent=2) + "\n")
    audit(at, digest(exe), rev)
    print("Both independent drafts, initial disk contents and rollback verified.")


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", type=Path)
    op = parser.add_mutually_exclusive_group(required=True)
    op.add_argument("--build", type=Path, help="copy an RC1 app and compile its separate driver")
    op.add_argument("--live", help="choose a fresh test name on an unused, unlocked Mac")
    op.add_argument("--audit", help="recheck evidence copied back into the same stage")
    args = parser.parse_args()
    base = args.stage.resolve()
    if args.build:
        build(base, args.build.resolve())
    else:
        live(base, args.live or args.audit, audit_only=bool(args.audit))
