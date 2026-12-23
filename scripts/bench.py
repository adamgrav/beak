"""Startup time and memory of both viewers, alternating them.

    python3 scripts/bench.py REPO [ROUNDS]

Startup runs from process launch to the first diff on screen: Tauri's page reports it after two
animation frames, and Rune writes a receipt when it presents its first frame. Memory is the
physical footprint five seconds later, with the WebKit processes that Tauri's web view started.
"""
import os, pathlib, re, statistics, subprocess, sys, tempfile, time

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPO = sys.argv[1]
ROUNDS = int(sys.argv[2]) if len(sys.argv) > 2 else 5


def webkit():
    out = subprocess.run(["pgrep", "-f", "com.apple.WebKit"], capture_output=True, text=True).stdout
    return {int(p) for p in out.split()}


def footprint(pids):
    total = 0.0
    for pid in pids:
        out = subprocess.run(["/usr/bin/footprint", str(pid)], capture_output=True, text=True).stdout
        m = re.search(r"Footprint: ([\d.]+) (KB|MB|GB)", out)
        if not m:
            raise RuntimeError(f"no footprint for {pid}")
        total += float(m[1]) * {"KB": 1 / 1024, "MB": 1, "GB": 1024}[m[2]]
    return total


def run(app):
    before = webkit()
    with tempfile.TemporaryDirectory() as ready, open(f"{ready}/.log", "w+") as log:
        t0 = time.time()
        env = os.environ | {"RUNE_READY_DIR": ready, "VIEWER_T0": str(t0 * 1000)}
        p = subprocess.Popen([ROOT / "target/release" / {"rune": "carbon", "tauri": "viewer-tauri"}[app], REPO], env=env, stdout=log)
        try:
            ms = None
            while ms is None:
                if time.time() - t0 > 8 or p.poll() is not None:
                    raise RuntimeError(f"{app} did not get ready")
                if app == "rune":
                    if any(not f.startswith(".") for f in os.listdir(ready)):
                        ms = (time.time() - t0) * 1000
                else:
                    m = re.search(r"ready (\d+)", pathlib.Path(log.name).read_text())
                    ms = float(m[1]) if m else None
                time.sleep(0.002)
            time.sleep(5)
            helpers = webkit() - before if app == "tauri" else set()
            return ms, footprint({p.pid} | helpers), len(helpers)
        finally:
            p.terminate()
            p.wait()


results = {"rune": [], "tauri": []}
for i in range(ROUNDS):
    for app in list(results) if i % 2 else reversed(list(results)):
        try:
            results[app].append(run(app))
        except RuntimeError as e:
            # WebKit pauses animation frames while its window is covered, so the page never reports.
            print(f"skipped a round: {e}", file=sys.stderr)
        time.sleep(0.5)
for app, rows in results.items():
    if not rows:
        continue
    ms, mb, helpers = zip(*rows)
    print(f"{app:6} startup {statistics.median(ms):5.0f} ms ({min(ms):.0f}-{max(ms):.0f})   "
          f"memory {statistics.median(mb):4.0f} MB ({min(mb):.0f}-{max(mb):.0f})   helpers {set(helpers)}")
