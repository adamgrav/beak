"""Read the counters of a single test process and verify the resulting document."""

import ctypes
import hashlib
import json
import math
import subprocess
import time

from projects import contents, environment, profile, verify

clock = ctypes.CDLL(None)
timebase = (ctypes.c_uint32 * 2)()
if clock.mach_timebase_info(ctypes.byref(timebase)):
    raise RuntimeError("No Mach timebase")
clock.mach_absolute_time.restype = ctypes.c_uint64
NS_PER_TICK = timebase[0] / timebase[1]


def quantiles(a):
    s = sorted(a)
    if not s:
        return {}
    return {f"p{p}": round(s[math.ceil(p * len(s) / 100) - 1], 4) for p in (50, 95, 99, 100)}


def command(project, kind, n, shot, original=False):
    if kind == "launch":
        return "wait 900\nquit\n"
    prefix = "wait 350\nsize 1180 760\nshow\ncorner\nwait 350\n"
    if project == "changes-25":
        prefix += "click 21 131\nwait 650\nmove 256 152\nwait 150\nclick 256 152\nwait 1050\nmove 760 315\nwait 350\n"
    elif project != "empty":
        y = 53 if original else 82  # No Files header in the original rewrite.
        prefix += f"click 92 {y}\nwait " + ("2400" if project == "long" else "700") + "\n"
        if project != "markdown":
            prefix += "click 600 207\n"
        prefix += "move 600 260\nwait 420\n"
    if kind == "type":
        actions = "key 0 a\npace 40\n" * n
    elif kind == "scroll":
        x = 760 if project == "changes-25" else 600
        if project == "glide":
            # 20 signed deltas cover exactly 480 points. Keep any partial
            # cycle uniform so the same displacement check works for any n.
            pulse = (4, 10, 20, 34, 46, 58, 66, 68, 58, 49, 38, 25, 18, 11, 6, 3, -7, -13, -10, -4)
            cycles, tail = divmod(n, len(pulse))
            actions = "".join(
                f"scroll {x} 260 {step}\npace 8.33333\n"
                for step in (pulse * cycles + (24,) * tail)
            )
        else:
            actions = f"scroll {x} 260 24\npace 8.33333\n" * n
    elif kind in ("idle", "hidden"):
        prefix += "wait 7000\n"
        actions = "wait 10000\n"
    else:
        raise ValueError(kind)
    prefix += "front\nwait 300\n"
    if kind == "hidden":
        prefix += "park\nwait 1100\n"
    suffix = "wait 150\nmark finish\n"
    if kind == "hidden":
        suffix += "unpark\nwait 510\n"
    if kind in ("idle", "hidden"):
        # Observe the end of the app's ten-second blink policy separately
        # from steady idle, even when the window was ordered out.
        prefix += "mark settling\nwait 6000\n"
    if shot:
        suffix += "shot\nwait 500\n"
    return prefix + "mark start\n" + actions + suffix + "wait 250\nquit\n"


def run(exe, root, out, commands, kind, old, window=False, wait_ready=True, rust_wheel="marker", home=None):
    verify(root)
    if contents(root) != old:
        raise ValueError("The fixture has changed")
    env = environment(home or out, root.parent)
    script = out / "actions.txt"
    script.write_text(commands)
    env["LAB_SCRIPT"] = str(script)
    if kind == "launch":
        env["LAB_BOOT"] = "1"
    else:
        env["LAB_TIMING"] = "1"
    if window:
        env.update(LAB_WINDOW_SAMPLES="1", DYLD_INSERT_LIBRARIES=str(exe.parent / "window.dylib"))
    if exe.name.startswith("rust") and rust_wheel != "native":
        env["LAB_RESPONDER"] = "1"
        if rust_wheel == "consume":
            env["LAB_CONSUME"] = "1"
    with (out / "log").open("wb") as log:
        begin = clock.mach_absolute_time() * NS_PER_TICK * 1e-9
        with subprocess.Popen(
            [exe, root], env=env, cwd=root, stdout=log, stderr=log, start_new_session=True
        ) as p:
            try:
                ready = None
                if wait_ready:
                    until = time.monotonic() + 30
                    while not any(not f.name.startswith(".") for f in (out / "ready").iterdir()):
                        if p.poll() is not None or time.monotonic() > until:
                            raise RuntimeError("No ready receipt")
                        time.sleep(0.001)
                    ready = (clock.mach_absolute_time() * NS_PER_TICK * 1e-9 - begin) * 1000
                if p.wait(timeout=135) != 0:
                    raise RuntimeError(f"Unexpected return {p.returncode}")
            finally:
                if p.poll() is None:
                    p.kill()
    if contents(root) != old:
        raise ValueError("Unexpected fixture write")
    return begin, ready


def ownership(lines, begin):
    """Match the first successful layer, focus, visibility and any observer to one window."""
    records = [s.split() for s in lines if s.startswith("LAB owner ")]
    if not records:
        return {}  # Earlier generic comparison stages predate this independent check.
    (owner,) = records
    if len(owner) != 7 or owner[4:] != ["1", "1", "1"] or int(owner[3]) <= 0:
        raise ValueError("First drawable, keyboard focus or visibility belonged to a different window")
    attached = [s.split() for s in lines if s.startswith(("OBS request ", "KEY focus "))]
    if any(s[-1] != owner[3] for s in attached):
        raise ValueError("Observer or key was attached to another window")
    offset = 1000 * (float(owner[2]) - begin)
    if not math.isfinite(offset) or offset <= 0:
        raise ValueError("Missing or implausible first drawable request")
    return dict(launch_window=int(owner[3]), first_request_ms=offset)


def wheel_route(lines, wanted):
    if [s for s in lines if s.startswith("LAB wheel-route ")] != ["LAB wheel-route " + wanted]:
        raise ValueError("Wheel dispatch did not use the requested route")


def launch(lines, begin):
    result = {}
    for line in lines:
        if line.startswith("LAB mark end "):
            result["size"] = list(map(float, line.split()[-3:]))
        if not line.startswith("BOOT "):
            continue
        _, event, *values = line.split()
        offset = (float(values[0]) - begin) * 1000
        if event == "drawable":
            result["first_request_ms"] = min(offset, result.get("first_request_ms", math.inf))
            if float(values[2]) > 0:
                visible = (float(values[2]) - begin) * 1000
                result["first_present_ms"] = min(visible, result.get("first_present_ms", math.inf))
        elif event == "NSWindowDidChangeOcclusionStateNotification" and values[1] == "1":
            result.setdefault("first_unoccluded_ms", offset)
        elif event == "NSWindowDidBecomeKeyNotification":
            result.setdefault("first_key_ms", offset)
        elif event == "constructor":
            result["constructor_ms"] = offset
    # The first acquired drawable might never call its presented handler.
    # Record the request even then. No claim that acquisition means display.
    owned = ownership(lines, begin)
    if owned and owned["first_request_ms"] > result.get("first_request_ms", math.inf) + 1e-4:
        raise ValueError("Earlier drawable does not match the recorded owner")
    result.update(owned)
    return result


def counters(lines, start="start", end="finish"):
    log = [s.split() for s in lines if s.startswith(("LAB ", "INPUT ", "GPU ", "FRAME "))]
    marks = {row[2]: list(map(float, row[3:])) for row in log if row[1] == "mark"}
    a, b = marks[start], marks[end]
    r = {
        "visible": bool(a[8] and b[8]),
        "hidden": not (a[8] or b[8]),
        "size": a[9:12],
        "size_end": b[9:12],
        "wall_ms": (b[0] - a[0]) * 1000,
        "instructions_m": (b[1] - a[1]) / 1e6,
        "cycles_m": (b[2] - a[2]) / 1e6,
        "cpu_ms": ((b[3] - a[3]) + (b[4] - a[4])) * NS_PER_TICK / 1e6,
        "footprint_mib": b[5] / 1048576,
        "start_mib": a[5] / 1048576,
        "peak_mib": b[6] / 1048576,
    }
    meters = {row[2]: list(map(int, row[3:])) for row in log if row[1] == "meter"}
    first, last = meters[start], meters[end]
    r.update(
        wheels_delivered=last[0] - first[0],
        wheels_pending=last[1],
        idle_wakes=last[2] - first[2],
        irq_wakes=last[3] - first[3],
        io_read=last[4] - first[4],
        io_write=last[5] - first[5],
    )
    cpu = {row[2]: list(map(int, row[3:])) for row in log if row[1] == "cpu"}
    a0, b0 = cpu[start], cpu[end]
    us, pu, ps, pi, pc, nj, pnj, cu, cs = [x - y for x, y in zip(b0[1:], a0[1:])]
    r.update(getrusage_ms=us / 1e3, child_cpu_ms=(cu + cs) * NS_PER_TICK / 1e6)
    if a0[0] == b0[0] == 0:
        r.update(
            p_cpu_ms=(pu + ps) * NS_PER_TICK / 1e6, p_instructions_m=pi / 1e6, p_cycles_m=pc / 1e6
        )
        if nj > 0:
            r.update(cpu_energy_mj=nj / 1e6, p_energy_mj=pnj / 1e6)
    for row in log:
        if row[:2] == ["LAB", "display"]:
            r.update(max_hz=int(row[2]), low_power=int(row[5]), thermal=int(row[7]))
    ti = [
        (float(row[2]), float(row[3]))
        for row in log
        if row[0] == "INPUT" and a[0] <= float(row[3]) < b[0]
    ]
    times = [event for target, event in ti]
    frames = [
        tuple(map(float, row[1:]))
        for row in log
        if row[0] == "FRAME" and a[0] <= float(row[1]) < b[0]
    ]
    shown = sorted(f[2] for f in frames if f[2] > 0)
    gpu = [
        (float(row[3]) - float(row[2])) * 1e3
        for row in log
        if row[0] == "GPU" and a[0] <= float(row[1]) < b[0] and float(row[3]) > float(row[2])
    ]
    # First presentation of a drawable acquired after injection. Includes queuing.
    # This is not hardware-to-glass latency or proof of the first frame carrying an edit.
    delay = []
    for event in times:
        presentation = min((f[2] for f in frames if f[0] > event and f[2]), default=None)
        if presentation:
            delay.append((presentation - event) * 1000)
    delta = [(v - u) * 1e3 for u, v in zip(shown, shown[1:])]
    r.update(
        submitted=len(frames),
        presented=len(shown),
        not_presented=len(frames) - len(shown),
        gpu_total_ms=sum(gpu),
        gpu_ms=quantiles(gpu),
        injections=len(ti),
        covered=len(delay),
        injection_to_present_ms=quantiles(delay),
        pacing_ms=quantiles(delta),
        gaps_over_25ms=sum(d > 25 for d in delta),
        gaps_over_50ms=sum(d > 50 for d in delta),
        gaps_over_100ms=sum(d > 100 for d in delta),
        intervals=len(delta),
        delay_over_50ms=sum(d > 50 for d in delay),
        delay_over_100ms=sum(d > 100 for d in delay),
        schedule_lateness_ms=quantiles([(event - target) * 1e3 for target, event in ti]),
    )
    return r


def validate(out, old, project, kind, n, result, build=None):
    state = [
        json.loads(p.read_bytes())
        for p in (out / profile(out, build)).rglob("*.json")
        if p.parent.parent.name == "windows" and p.name != "settings.json"
    ]
    if len(state) != 1:
        raise RuntimeError("Expected exactly one saved window")
    doc = state[0]
    if project == "empty":
        if doc.get("drafts") or doc.get("tabs"):
            raise RuntimeError("Expected an empty window")
        result.update(path=None)
        return
    tab = doc["tabs"][doc.get("active", 0)]
    result.update(
        path=tab["path"],
        caret=tab["caret"],
        scroll=tab["scroll"],
        page_scroll=tab.get("page_scroll"),
    )
    expected_path = {"markdown": "guide.md", "changes-25": "\0changes"}.get(project, "tide.rs")
    if tab["path"] != expected_path:
        raise RuntimeError("Incorrect tab")
    if kind == "type":
        offset = 346 if project == "long" else 348
        base = old["tide.rs"]
        want = base[:offset] + b"a" * n + base[offset:]
        (draft,) = doc["drafts"]
        text = draft["text"].encode()
        result.update(
            draft_sha256=hashlib.sha256(text).hexdigest(),
            draft_matches=(
                text == want
                and draft["disk"].encode() == base
                and draft["path"] == tab["path"]
                and tab["caret"] == offset + n
            ),
        )
        if not result["draft_matches"]:
            raise RuntimeError("Wrong draft, baseline or caret")
    elif doc.get("drafts"):
        raise RuntimeError("Untouched file acquired a draft")
    if kind == "scroll":
        where = result["page_scroll"] if project == "markdown" else result["scroll"][1]
        result.update(
            distance=where,
            scroll_matches=where == 24 * n
            and result["wheels_delivered"] == n
            and result["wheels_pending"] == 0,
        )
        if not result["scroll_matches"]:
            raise RuntimeError("Wrong scroll distance or missed wheels")


def resource_counters(row):
    # Some virtual displays call the Metal handlers with presentedTime == 0.
    # Do not interpret that as either a frame or a measured drop.
    row["metal_timestamps"] = row.pop("presented")
    for key in (
        "covered",
        "not_presented",
        "injection_to_present_ms",
        "pacing_ms",
        "intervals",
        "gaps_over_25ms",
        "gaps_over_50ms",
        "gaps_over_100ms",
        "delay_over_50ms",
        "delay_over_100ms",
    ):
        row.pop(key, None)


def compositor(lines, begin, launching):
    # Display times are Mach ticks in SCStreamFrameInfo, converted to seconds in window.m.
    # No frame samples from the display as a whole, other apps or other Beak windows.
    log = [
        s.split()
        for s in lines
        if s.startswith(("COMPOSITOR ", "OBS ", "LAB mark ", "INPUT ", "FRAME "))
    ]
    frames = [(float(s[1]), float(s[2])) for s in log if s[0] == "COMPOSITOR"]
    if not frames or any(
        t < begin or t > callback + 0.015 or callback - t > 1 for t, callback in frames
    ):
        raise RuntimeError("Missing or implausible WindowServer timestamps")
    stamps = sorted(set(t for t, _ in frames))
    # Registration precedes the first sample. The asynchronous start
    # callback can follow it, but must confirm a successful capture.
    requests = [float(s[2]) for s in log if s[:2] == ["OBS", "request"]]
    started = [s[3] for s in log if s[:2] == ["OBS", "start"]]
    if len(requests) != 1 or started != ["0"] or requests[0] > stamps[0]:
        raise RuntimeError("Incomplete window capture registration")
    if launching:
        attached = requests[0]
        return {
            "first_window_ms": (stamps[0] - begin) * 1000,
            "registration_ms": (attached - begin) * 1000,
            "window_samples": len(stamps),
        }
    marks = {s[2]: float(s[3]) for s in log if s[:2] == ["LAB", "mark"]}
    start, end = marks["start"], marks["finish"]
    shown = [t for t in stamps if start <= t < end]
    events = [float(s[3]) for s in log if s[0] == "INPUT" and start <= float(s[3]) < end]
    acquired = sorted(float(s[1]) for s in log if s[0] == "FRAME" and start <= float(s[1]) < end)
    after = []
    for event in events:
        request = next((t for t in acquired if t > event), None)
        if request is None:
            continue
        update = next((t for t in shown if t >= request), None)
        if update is not None:
            after.append(1000 * (update - event))
    gaps = [1000 * (v - u) for u, v in zip(shown, shown[1:])]
    if not gaps or not events or len(after) < 0.95 * len(events):
        raise RuntimeError("Incomplete window update trace")
    return dict(
        window_samples=len(shown),
        window_covered=len(after),
        window_intervals=len(gaps),
        input_to_window_ms=quantiles(after),
        window_pacing_ms=quantiles(gaps),
        sample_lag_ms=quantiles([(c - t) * 1e3 for t, c in frames if start <= t < end]),
        window_gaps_over_25ms=sum(d > 25 for d in gaps),
        window_gaps_over_50ms=sum(d > 50 for d in gaps),
        window_gaps_over_100ms=sum(d > 100 for d in gaps),
        window_delay_over_50ms=sum(d > 50 for d in after),
        window_delay_over_100ms=sum(d > 100 for d in after),
    )


def launch_state(out, build):
    (window,) = (out / profile(out, build)).glob("windows/*/*.json")
    if window.name not in ("main.json", "window-1.json"):
        raise ValueError("Unexpected launch window name")
    return window.read_bytes()


def same_window(before, after):
    a, b = json.loads(before), json.loads(after)
    if (not a["id"] or a["id"] != b["id"] or a["root"] != b["root"] or not a["root"]
            or any(d.get(k) for d in (a, b) for k in ("tabs", "beside", "drafts", "aside"))):
        raise ValueError("Relaunch did not restore the same empty project window")
    return dict(initial_session=hashlib.sha256(before).hexdigest(),
                restored_session=hashlib.sha256(after).hexdigest())


def relaunch(exe, root, out, old, build):
    """Reuse the same synthetic home and project in a second process after clean exit."""
    folder = out / "repeat"
    folder.mkdir()
    before = launch_state(out, build)
    (folder / "before.json").write_bytes(before)
    # The updater receipt may have been produced by a control. Retain it
    # separately so it cannot make a repeat launch look ready.
    (out / "ready").rename(folder / "first-ready")
    time.sleep(0.25)
    actions = command("code", "launch", 0, False)
    begin, _ = run(exe, root, folder, actions, "launch", old, window=True, wait_ready=False,
                   home=out)
    lines = (folder / "log").read_text(errors="replace").splitlines()
    result = dict(**launch(lines, begin), **compositor(lines, begin, True),
                  **same_window(before, launch_state(out, build)))
    if not result.get("launch_window") or json.loads(before)["root"] != str(root):
        raise ValueError("Relaunch target differs")
    return result


def trial(exe, fixtures, out, kind, project, n, expected, shot, resources=False, window=False,
          build=None, wait_ready=True, rust_wheel="marker", repeat_start=False):
    out.mkdir(parents=True)
    name = exe.name
    r = dict(
        name=name,
        project=project,
        workload=kind,
        events=n if kind in ("type", "scroll") else 0,
        mode="resources" if resources else "window" if window else "metal",
    )
    root = fixtures / ("code" if project == "empty" else project)
    old = expected[root.name]
    try:
        begin, r["ready_ms"] = run(
            exe,
            root,
            out,
            command(project, kind, n, shot, name == "blood-original"),
            kind,
            old,
            window,
            wait_ready,
            rust_wheel,
        )
        profile(out, build)
        log = (out / "log").read_text(errors="replace").splitlines()
        if kind == "scroll":
            route = rust_wheel if name.startswith("rust") else "native"
            wheel_route(log, route)
            r["wheel_route"] = route
        if window:
            r.update(compositor(log, begin, kind == "launch"))
        if kind == "launch":
            r.update(launch(log, begin))
            if not r.get("first_window_ms" if window else "first_present_ms") or not r.get(
                "first_unoccluded_ms"
            ):
                raise RuntimeError("No confirmed visible presentation")
            if not r.get("first_key_ms"):
                raise RuntimeError("Window never obtained keyboard focus")
            if repeat_start:
                r["repeat"] = relaunch(exe, root, out, old, build)
        else:
            r.update(counters(log))
            if kind in ("idle", "hidden"):
                recent = counters(log, "settling", "start")
                r["settling"] = recent
                if not recent["hidden" if kind == "hidden" else "visible"]:
                    raise RuntimeError("Occlusion changed while settling")
            if r["size"] not in ([1180, 760, 1], [1180, 760, 2]) or r["size_end"] != r["size"]:
                raise RuntimeError("Expected a steady 1180 by 760 point window at 1x or 2x")
            if not r["hidden" if kind == "hidden" else "visible"]:
                raise RuntimeError("Occlusion mismatch")
            if r["injections"] != r["events"]:
                raise RuntimeError("Input count mismatch")
            if resources or window:
                if (resources and not shot) or (
                    r["events"] and (not r["submitted"] or r["gpu_total_ms"] <= 0)
                ):
                    raise RuntimeError("Resource trial lacks a capture or GPU work")
                resource_counters(r)
                if "settling" in r:
                    resource_counters(r["settling"])
            elif r["events"] and (not r["presented"] or r["covered"] < n * 0.95):
                raise RuntimeError("Incomplete Metal presentation trace")
            if abs(r["cpu_ms"] - r["getrusage_ms"]) > max(1, r["cpu_ms"] * 0.02):
                raise RuntimeError("CPU counters disagree")
            if shot:
                picture = out / "end.png"
                if not picture.is_file() or picture.stat().st_size < 1024:
                    raise RuntimeError("Missing capture")
                r["capture_sha256"] = hashlib.sha256(picture.read_bytes()).hexdigest()
            validate(out, old, project, kind, n, r, build)
        r["valid"] = True
    except (ValueError, RuntimeError, KeyError, IndexError, subprocess.SubprocessError) as e:
        r.update(valid=False, error=str(e))
    (out / "result.json").write_text(json.dumps(r, indent=2) + "\n")
    return r
