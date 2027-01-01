"""Build three instrumented local releases from immutable Git snapshots (macOS arm64)."""

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
STOCK = "dfdc258e01331e7338a3bb88bc9b969438ca1c4e"
PREVIOUS = "e6afd7f8c0cd4f65255ddcc8dc4541d3a073e8e2"
LEGACY = "841b4b7f6551a9d8af4db1facfdb4a67ad2ef02b"
NAMES = ("rust", "rust-tuned", "blood")
CANDIDATES = ("rust", "blood", "blood-next")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(cwd, *args, **kwargs):
    subprocess.run(args, cwd=cwd, check=True, **kwargs)


def output(cwd, *args):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def checkout(repo, revision, target):
    # The stock tree comes from the Rust lab's own history. No operation on main.
    sha = output(repo, "git", "rev-parse", "--verify", "--end-of-options", revision + "^{commit}")
    target.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        archive = Path(tmp) / "source.tar"
        run(repo, "git", "archive", "--format=tar", "-o", archive, sha)
        run(target, "tar", "-xf", archive)
    return sha


def compile_rust(source, name, binary):
    run(
        source,
        "/usr/bin/clang",
        "-O2",
        "-Wall",
        "-Werror",
        "-fobjc-arc",
        "-mmacosx-version-min=15.0",
        "-c",
        HERE / "driver.m",
        "-o",
        source / "driver.o",
    )
    if name == "rust-tuned":
        app = Path(output(source, sys.executable, "scripts/tuned.py", "prepare"))
        if not app.is_relative_to(source / "target/tuned"):
            raise RuntimeError("Unexpected tuned workspace")
    else:
        app = source
    target = source / "target/comparison"
    # Link this single test object with the last binary. Leave all dependencies and
    # the normal release profile intact. No library is loaded into a running app.
    args = ["-C", f"link-arg={source}/driver.o"]
    for framework in ("AppKit", "ScreenCaptureKit", "Metal", "QuartzCore"):
        args += ["-C", "link-arg=-framework", "-C", "link-arg=" + framework]
    run(
        app,
        "cargo",
        "rustc",
        "--locked",
        "--offline",
        "--target-dir",
        target,
        "-p",
        "beak",
        "--release",
        "--bin",
        "beak",
        "--",
        *args,
    )
    shutil.copy(target / "release/beak", binary)
    return output(source, "rustc", "--version")


def compile_blood(source, binary, rc1=False):
    run(source, "git", "init", "-q")
    if binary.name != "blood-original":
        run(source, "scripts/platform.sh")
    package = source / "packages/beak/package.blood"
    shutil.copy(HERE / "driver.m", package.parent)
    start = 'macos: Link { frameworks: ["AppKit"] }'
    instead = 'macos: Link { c_sources: ["driver.m"], c_flags: ["-fobjc-arc", "-O2"], frameworks: ["AppKit", "ScreenCaptureKit", "Metal", "QuartzCore"] }'
    text = package.read_text()
    if text.count(start) != 1:
        raise RuntimeError("Unexpected native dependencies in the Blood package")
    package.write_text(text.replace(start, instead))
    entry = "beak.rc1.main" if rc1 else "beak.main"
    run(source, "blood", "build", entry, "--release", "-o", binary)
    return output(source, "blood", "--version")


def inner(source, name, binary, sha, tree, rc1):
    os.environ.update(
        CARGO_NET_OFFLINE="true",
        GIT_CONFIG_GLOBAL="/dev/null",
        GIT_CONFIG_NOSYSTEM="1",
        GIT_TERMINAL_PROMPT="0",
        BLOOD_DB=str(binary.parent.parent / ("blood-db-" + name)),
    )
    compiler = (
        compile_blood(source, binary, rc1)
        if name in ("blood", "blood-original", "blood-next")
        else compile_rust(source, name, binary)
    )
    record = dict(
        name=name,
        commit=sha,
        tree=tree,
        compiler=compiler,
        platform=platform.mac_ver()[0],
        driver=digest(HERE / "driver.m"),
        binary=digest(binary),
        bytes=binary.stat().st_size,
    )
    if rc1:
        record["entry"] = "beak.rc1.main"
    binary.with_suffix(".json").write_text(json.dumps(record, indent=2) + "\n")
    print(name, sha[:12], compiler, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="dedicated comparison directory")
    parser.add_argument("name", choices=(*NAMES, "blood-original", "blood-next"))
    parser.add_argument(
        "repo", type=Path, help="Rust lab checkout for either Rust build, Blood checkout for Blood"
    )
    parser.add_argument("--revision", default="HEAD")
    parser.add_argument("--rust-011", action="store_true", help="use the historical 0.1.11 control")
    parser.add_argument("--rc1", action="store_true", help="use the private RC1 profile for blood-next")
    args = parser.parse_args()
    if args.rc1 and args.name != "blood-next":
        parser.error("--rc1 is only for blood-next")
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("This comparison needs Apple silicon and macOS 15 or newer.")
    out = args.out.resolve()
    repo = args.repo.resolve(strict=True)
    source = out / "sources" / args.name
    binary = out / "bin" / args.name
    if (
        source.exists()
        or binary.exists()
        or binary.is_symlink()
        or binary.with_suffix(".json").exists()
    ):
        parser.error(f"Use a fresh destination for {args.name}")
    binary.parent.mkdir(parents=True, exist_ok=True)
    if args.rust_011 and args.name != "rust":
        parser.error("--rust-011 is only for the historical rust control")
    pinned = {"rust": PREVIOUS if args.rust_011 else STOCK, "blood-original": LEGACY}
    sha = checkout(repo, pinned.get(args.name, args.revision), source)
    # Enter the locked shell of the archived revision, before producing compiler output.
    run(
        source,
        "nix",
        "develop",
        "--offline",
        "path:" + str(source),
        "--command",
        "python3",
        Path(__file__).resolve(),
        "_compile",
        source,
        args.name,
        binary,
        sha,
        output(repo, "git", "rev-parse", sha + "^{tree}"),
        "rc1" if args.rc1 else "regular",
    )


if __name__ == "__main__":
    if len(sys.argv) == 8 and sys.argv[1] == "_compile" and sys.argv[7] in ("rc1", "regular"):
        inner(Path(sys.argv[2]), sys.argv[3], Path(sys.argv[4]), sys.argv[5], sys.argv[6], sys.argv[7] == "rc1")
    else:
        main()
