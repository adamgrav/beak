"""Rehearse a coding agent, review notes and quit protection in Beak's PTY.

Use only the disposable offscreen.py build. The peer is a test program,
with no shell, user credentials or external service. No desktop events.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess as sp
import time

from offscreen import initial, open_input, profile
from projects import code, contents, environment, make, verify
from stress import state

BODY = "Check λ and 水 together.\nKeep the empty case."
LINE = "// tide levels"
TEXT = LINE + "\n" + code(120)
DOCUMENT = dict(id=79, path="tide.rs", lines=[1, 1], code=[LINE], text=BODY)
STEPS = ("prompt", "agent", "keys", "small", "redraw", "note", "resumed", "interrupted", "finished")


def filename(root):
    # Same stable name as repo.notes_file. Never open the original state tree.
    value = 14695981039346656037
    for b in str(root).encode():
        value = ((value ^ b) * 1099511628211) & 0xFFFFFFFFFFFFFFFF
    return f"{value:016x}.json"


def note_message():
    fence = chr(96) * 3
    return ("\x1b[200~Review notes on the changes in Sources:\n\n1. tide.rs:1\n\n"
            f"{fence}rust\n{LINE}\n{fence}\n\n{BODY}\n\x1b[201~").encode()


def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def validate_events(entries, turns):
    if set(entries) != set(STEPS):
        raise ValueError("Missing or unexpected agent checkpoints")
    shell = entries["prompt"]["shell"]
    job = entries["agent"]["pid"]
    previous = -1
    if shell <= 1 or job <= 1 or shell == job:
        raise ValueError("No foreground job")
    for step in STEPS:
        event = entries[step]
        leader = shell if step in ("prompt", "finished") else job
        if not (event["shell"] == shell and event["foreground"] == event["group"]
                == event["pid"] == leader and previous < event["seconds"]):
            raise ValueError(f"Unexpected owner or clock at {step}")
        previous = event["seconds"]
    if bytes.fromhex(entries["keys"]["bytes"]) != "aλ水🌱\x1bOA\r".encode():
        raise ValueError("Text or application cursor mode changed")
    size = entries["agent"]["initial"]
    if (len(size) != 2 or not (32 <= entries["small"]["size"][0] < size[0])
            or entries["redraw"]["size"] != size):
        raise ValueError("Resize did not reach the child and return to the original width")
    delays = entries["redraw"]["rtt"]
    if (entries["redraw"]["draws"] != turns or len(delays) != (turns + 11) // 12
            or not all(0 <= x < 6000 for x in delays)):
        raise ValueError("Missing screen redraws or terminal replies")
    if bytes.fromhex(entries["note"]["bytes"]) != note_message():
        raise ValueError("Review did not arrive as one paste without Return")
    if entries["resumed"]["bytes"] != "79" or entries["interrupted"]["bytes"] != "03":
        raise ValueError("Quit prompt leaked input or job did not recover")
    if entries["finished"]["rows"] != 10000:
        raise ValueError("Incomplete scrollback burst")


def audit(dest, out):
    plan = json.loads((out / "plan.json").read_bytes())
    if open_input(dest) != plan["build"]:
        raise ValueError("Build changed")
    if contents(out / "Sources") != {"tide.rs": TEXT.encode()}:
        raise ValueError("The terminal exercise edited a file")
    home = out / "home"
    if (home / "failure").exists():
        raise ValueError("The terminal peer failed")
    events = {step: json.loads((home / step).read_bytes()) for step in STEPS}
    validate_events(events, plan["turns"])
    private = profile(out, plan["build"])
    saved = state(out, private)
    if saved.get("drafts") or saved["root"] != plan["root"] or saved["tabs"][0]["path"] != "tide.rs":
        raise ValueError("Keystrokes affected the editor or opened the wrong project")
    notes = out / private / "notes" / filename(plan["root"])
    note, = json.loads(notes.read_bytes())
    if (note["text"] != BODY or note["copied"] is not True or note["id"] != DOCUMENT["id"]
            or note["path"] != "tide.rs" or note["lines"] != [1, 1]):
        raise ValueError("Review ownership or sent marker is wrong")
    if json.loads((out / "unsent.json").read_bytes())[0].get("copied", False):
        raise ValueError("A shell prompt was treated as a recipient")
    actions = re.findall(r"^ACTION (\d+) ([A-Z])$", (out / "log").read_text(), re.M)
    expect = "TPCTKSLPQXCTYIQ"
    if actions != [(str(i + 1), c) for i, c in enumerate(expect)]:
        raise ValueError(f"Unexpected event sequence {actions}")
    tail = int(sp.check_output([dest / "verify_tail", out / "end.png"]))
    return dict(plan=plan, checkpoints=events, notes=digest(notes), dialog=digest(out / "unsent.json"),
                image=digest(out / "end.png"), log=digest(out / "log"), tail=tail,
                actions=expect, source=digest(out / "Sources/tide.rs"))


def drive(p, out, notes, turns):
    home = out / "home"

    def action(c):
        p.stdin.write(c.encode())
        p.stdin.flush()

    def wait(step, limit=15):
        until = time.monotonic() + limit
        while not (home / step).is_file():
            if (home / "failure").exists():
                raise RuntimeError((home / "failure").read_text())
            if p.poll() is not None or time.monotonic() > until:
                raise RuntimeError((step, p.poll(), (out / "log").read_text()[-360:]))
            time.sleep(0.02)

    time.sleep(1.7)
    action("T")
    wait("prompt")
    action("P")
    time.sleep(0.65)
    (out / "unsent.json").write_bytes(notes.read_bytes())
    # Dismissing a notice returns focus to the editor in both Beaks.
    action("C")
    time.sleep(0.15)
    action("T")
    time.sleep(0.25)
    (home / "start").touch(exist_ok=False)
    wait("agent")
    action("K")
    wait("keys")
    action("S")
    wait("small")
    action("L")
    wait("redraw", 20 + turns / 20)
    action("P")
    wait("note")
    action("Q")
    time.sleep(0.45)
    action("X")
    time.sleep(0.3)
    action("C")
    time.sleep(0.15)
    action("T")
    time.sleep(0.25)
    action("Y")
    wait("resumed")
    action("I")
    wait("interrupted")
    wait("finished")
    time.sleep(0.75)
    action("Q")
    if p.wait(timeout=12) != 0:
        raise RuntimeError(("Beak exit", p.returncode))


def run(dest, out, turns):
    if not 4 <= turns <= 3600:
        raise ValueError("Use 4 to 3600 full-screen updates")
    build = open_input(dest)
    out.mkdir(parents=True)
    root = make(out, "Sources", {"tide.rs": code(120)}, {"tide.rs": TEXT})
    verify(root)
    env = environment(out, out)
    env.update(SHELL=str(dest / "exercise.py"), LAB_TUI=str(turns), LAB_APP_SOAK="0")
    private = profile(out, build)
    previous = out / private / "windows/previous"
    previous.mkdir(parents=True)
    (previous / "main.json").write_text(json.dumps(initial(root)))
    notes = out / private / "notes" / filename(root)
    notes.parent.mkdir()
    notes.write_text(json.dumps([DOCUMENT]))
    plan = dict(root=str(root), turns=turns, build=build)
    (out / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
    with (out / "log").open("xb") as f:
        with sp.Popen([dest / "blood", root, "--headless-render", out / "end.png"],
                      env=env, cwd=root, stdin=sp.PIPE, stdout=f, stderr=f,
                      start_new_session=True) as p:
            try:
                drive(p, out, notes, turns)
            finally:
                if p.poll() is None:
                    p.kill()
    result = audit(dest, out)
    (out / "receipt.json").write_text(json.dumps(result, indent=2) + "\n")
    print("Validated", turns, "updates, review transfer, resize, job protection and output tail")


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    op = parser.add_mutually_exclusive_group(required=True)
    op.add_argument("--live", help="fresh alphanumeric trial name")
    op.add_argument("--audit", help="verify a trusted archived exercise")
    parser.add_argument("--turns", type=int, default=360)
    args = parser.parse_args()
    base = args.folder.resolve()
    tag = args.live or args.audit
    if not tag or not tag.isalnum():
        raise ValueError("Use an alphanumeric trial name")
    trial = base / "interactive" / tag
    if args.live:
        run(base, trial, args.turns)
    elif audit(base, trial) != json.loads((trial / "receipt.json").read_bytes()):
        raise RuntimeError("Evidence changed")
    else:
        print("Verified", tag)
