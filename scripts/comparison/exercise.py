#!/usr/bin/python3 -B
"""A disposable PTY peer, run as SHELL by the private Beak test process.

The leader accepts no commands. A separate foreground group runs a scripted
full-screen review session. Neither process reads a user's shell configuration.
"""

import json
import os
from pathlib import Path
import select
import signal
import sys
import time
import traceback
import tty

HOME = Path(os.environ["HOME"])
ESC = "\x1b"
CSI = ESC + "["
START = time.monotonic()


def send(s):
    data = s.encode()
    while data:
        n = os.write(1, data)
        if n <= 0:
            raise OSError("no PTY write")
        data = data[n:]


def receive(want):
    data = b""
    until = time.monotonic() + 6
    while not data.endswith(want):
        if len(data) > 32768 or not select.select([0], [], [], max(0, until - time.monotonic()))[0]:
            raise RuntimeError(("expected", want, data[:100]))
        chunk = os.read(0, 32768)
        if not chunk:
            raise EOFError
        data += chunk
    return data


def exact(want):
    data = receive(want)
    if data != want:
        raise ValueError(("extra input", repr(data[:100])))
    return data


def idle(dt=0.1):
    if select.select([0], [], [], dt)[0]:
        raise ValueError(("unexpected input", os.read(0, 80)))


def log(name, **kv):
    report = dict(seconds=round(time.monotonic() - START, 6), pid=os.getpid(),
                  group=os.getpgrp(), shell=os.getsid(0), foreground=os.tcgetpgrp(0))
    path = HOME / name
    temp = HOME / ("." + name)
    temp.write_text(json.dumps(dict(report, **kv), indent=2))
    temp.replace(path)


def wait(name):
    until = time.monotonic() + 15
    while not (HOME / name).is_file():
        if time.monotonic() > until:
            raise TimeoutError(name)
        idle(0.01)


def cursor(row, col):
    begin = time.monotonic()
    send(f"{ESC}7{CSI}{row};{col}H{CSI}6n{ESC}8")
    exact(f"{CSI}{row};{col}R".encode())
    return round(1000 * (time.monotonic() - begin), 3)


def size():
    s = os.get_terminal_size(0)
    return [s.columns, s.lines]


def resize(start, target=None):
    until = time.monotonic() + 6
    while time.monotonic() < until:
        box = size()
        if box != start and (target is None or box == target):
            return box
        time.sleep(0.02)
    raise RuntimeError(("no change in terminal dimensions", start, size(), target))


def draw(turn, row):
    glyph = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏"[turn % 10]
    width, height = size()
    text = [
        f"{CSI}H{CSI}1;38;5;110m{glyph} Reviewing tide.rs {turn:04}   {width}×{height}{CSI}0m{CSI}K",
        f"{CSI}2;1H{ESC}]8;;file://localhost/tide.rs{ESC}\\tide.rs{ESC}]8;;{ESC}\\{CSI}K",
    ]
    for n in range(3, max(4, height - 2)):
        color = "196" if n % 2 else "78"
        sign = "-" if n % 2 else "+"
        text.append(f"{CSI}{n};1H{CSI}38;5;{color}m{sign}  {row+n:06}  sample({turn})  /  λ  水  🌱  e\u0301{CSI}0m{CSI}K")
    text.append(f"{CSI}{height};1H{CSI}7m Changes preview   ↑ previous   ^C stop  {CSI}0m{CSI}K")
    send("".join(text))


def review():
    send(CSI + "?1049h" + CSI + "?25l" + CSI + "?1h" + CSI + "?2004h")
    draw(0, 0)
    home = size()
    log("agent", initial=home, rtt=cursor(3, 10))
    keys = exact("aλ水🌱\x1bOA\r".encode())
    log("keys", bytes=keys.hex())
    small = resize(home)
    draw(1, 5)
    log("small", size=small, rtt=cursor(4, 17))
    if resize(small, home) != home:
        raise ValueError("terminal size did not recover")
    total = int(os.environ["LAB_TUI"])
    if not 4 <= total <= 3600:
        raise ValueError(total)
    start = time.monotonic()
    times = []
    for i in range(total):
        time.sleep(max(0, start + i / 30 - time.monotonic()))
        draw(i, 7 * i)
        if i % 12 == 0:
            times.append(cursor(2 + (i // 12) % 4, 3 + i % 30))
    log("redraw", size=size(), draws=total, rtt=times)
    note = receive(b"\x1b[201~")
    idle(0.18)
    log("note", bytes=note.hex())
    # Input posted while the quit sheet is up must not reach this job.
    # After Cancel the user can type and interrupt it again.
    after = exact(b"y")
    log("resumed", bytes=after.hex(), rtt=cursor(3, 8))
    interrupt = exact(b"\x03")
    send(CSI + "?1l" + CSI + "?2004l" + CSI + "?25h" + CSI + "?1049l")
    log("interrupted", bytes=interrupt.hex())


def exercise():
    if os.getpid() != os.getsid(0) or os.getpgrp() != os.tcgetpgrp(0):
        raise RuntimeError("expected the PTY's original shell")
    tty.setraw(0)
    signal.signal(signal.SIGTTOU, signal.SIG_IGN)
    send(CSI + "?2004h$ waiting")
    log("prompt", size=size(), rtt=cursor(2, 5))
    wait("start")
    # Keep the child off the tty until it owns the foreground group.
    read, write = os.pipe()
    pid = os.fork()
    if pid == 0:
        os.close(write)
        if os.read(read, 1) != b"+":
            os._exit(5)
        os.close(read)
        review()
        os._exit(0)
    os.close(read)
    os.setpgid(pid, pid)
    os.tcsetpgrp(0, pid)
    os.write(write, b"+")
    os.close(write)
    _, status = os.waitpid(pid, 0)
    os.tcsetpgrp(0, os.getpgrp())
    if status:
        if (HOME / "failure").exists():
            sys.exit(3)
        raise RuntimeError(("job exit status", status))
    # A scrollback burst plus a unique four-color signature in the last
    # row. verify_tail checks the final image produced by the renderer.
    for block in range(100):
        send("".join(f"{CSI}38;5;{70 + i%5}mtest {block*100+i:05} ✓{CSI}0m\r\n"
                     for i in range(100)))
    send("\x1b[48;2;232;52;44m   \x1b[48;2;26;211;72m   "
         "\x1b[48;2;49;82;244m   \x1b[48;2;233;208;33m   "
         "\x1b[0;1;32m End of review\x1b[0m\r\n")
    log("finished", rows=10000, rtt=cursor(3, 13))
    while os.read(0, 1):
        pass


if __name__ == "__main__":
    if ("LAB_TUI" not in os.environ or HOME.parent.parent.name != "interactive"
            or not os.isatty(0) or not os.isatty(1)
            or Path.cwd() != HOME.parent / "Sources"):
        sys.exit(2)
    try:
        exercise()
    except Exception:
        (HOME / "failure").write_text(traceback.format_exc())
        sys.exit(3)
