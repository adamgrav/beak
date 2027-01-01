"""Build a process-local AppKit allocation probe from a committed Blood tree."""

import argparse
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile

from build import HERE, checkout, digest, run

LOOKUPS = ("pointer_in", "placement", "magnify", "drops", "stack", "keep_scroll_bars",
           "is_pressed", "file_target", "pointer")


def build(dest, revision):
    dest.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=dest) as tmp:
        source = Path(tmp) / "tree"
        commit = checkout(HERE.parents[1], revision, source)
        run(source, "git", "init", "-q")
        run(source, "scripts/platform.sh")
        package = source / "packages/beak"
        shutil.copyfile(HERE / "pools.blood", package / "src/pools.blood")
        shutil.copyfile(HERE / "pools.m", package / "pools.m")
        path = package / "package.blood"
        before = 'macos: Link { frameworks: ["AppKit"] }'
        if path.read_text().count(before) != 1:
            raise ValueError("Unexpected package")
        path.write_text(path.read_text().replace(
            before, 'macos: Link { c_sources: ["pools.m"], c_flags: ["-fobjc-arc", "-O2"], '
            'frameworks: ["AppKit"] }'
        ))
        os.environ["BLOOD_DB"] = str(Path(tmp) / "db")
        run(source, "blood", "build", "beak.probe.main", "--release", "-o", dest / "measure")
    (dest / "input").write_text(commit + "\n" + digest(dest / "measure") + "\n")
    for name in ("build.py", "projects.py", "pools.py"):
        shutil.copyfile(HERE / name, dest / name)


def measure(dest, tag):
    from projects import environment

    if not tag.isalnum():
        raise ValueError("Use a fresh alphanumeric name")
    exe = dest / "measure"
    commit, sha = (dest / "input").read_text().splitlines()
    if exe.is_symlink() or digest(exe) != sha:
        raise ValueError("Build changed")
    root = dest / tag
    root.mkdir(mode=0o700)
    env = environment(root, root)
    log = root / "trial.txt"
    with log.open("xb") as f:
        subprocess.run([exe], cwd=root, env=env, stdout=f, stderr=f, timeout=90, check=True)
    rows = [line.split()[1:] for line in log.read_text().splitlines() if line.startswith("POOL ")]
    print(commit, "median change in live allocations and bytes per 1000 calls")
    for i, method in enumerate(LOOKUPS):
        samples = [list(map(int, row[1:])) for row in rows if row[0] == str(i)]
        if [row[0] for row in samples] != list(range(1, 21)):
            raise ValueError("Missing or repeated sample")
        print(method, *(statistics.median(s[j] for s in samples) for j in (1, 2)))


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    op = parser.add_mutually_exclusive_group(required=True)
    op.add_argument("--build", help="revision, using its pinned toolchain")
    op.add_argument("--measure", help="fresh trial name")
    args = parser.parse_args()
    if args.build:
        build(args.folder.resolve(), args.build)
    else:
        measure(args.folder.resolve(), args.measure)
