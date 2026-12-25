"""Startup time and memory of Beak on a repository.

    python3 scripts/bench.py REPO [ROUNDS]

Startup runs from process launch to the first frame, when Beak makes the file that an update waits for. Memory is the
physical footprint five seconds later.
"""
import os, pathlib, re, statistics, subprocess, sys, tempfile, time

BEAK = pathlib.Path(__file__).resolve().parent.parent / "target/release/beak"
REPO = sys.argv[1]
ROUNDS = int(sys.argv[2]) if len(sys.argv) > 2 else 5


def footprint(pid):
    out = subprocess.run(["/usr/bin/footprint", str(pid)], capture_output=True, text=True).stdout
    m = re.search(r"Footprint: ([\d.]+) (KB|MB|GB)", out)
    if not m:
        raise RuntimeError(f"no footprint for {pid}")
    return float(m[1]) * {"KB": 1 / 1024, "MB": 1, "GB": 1024}[m[2]]


def run():
    with tempfile.TemporaryDirectory() as ready, tempfile.TemporaryDirectory() as state:
        # With a state of its own, no windows of earlier runs come back.
        first = os.path.join(ready, "first-frame")
        env = os.environ | {"BEAK_READY": first, "BEAK_STATE": state}
        t0 = time.time()
        p = subprocess.Popen([BEAK, REPO], env=env)
        try:
            while not os.path.exists(first):
                if time.time() - t0 > 8 or p.poll() is not None:
                    raise RuntimeError("Beak did not get ready")
                time.sleep(0.002)
            ms = (time.time() - t0) * 1000
            time.sleep(5)
            return ms, footprint(p.pid)
        finally:
            p.terminate()
            p.wait()


ms, mb = zip(*(run() for _ in range(ROUNDS)))
print(f"startup {statistics.median(ms):5.0f} ms ({min(ms):.0f}-{max(ms):.0f})   "
      f"memory {statistics.median(mb):4.0f} MB ({min(mb):.0f}-{max(mb):.0f})")
