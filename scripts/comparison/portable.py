"""Stage local comparison builds for a second Apple silicon Mac. No installation."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path

from build import CANDIDATES, HERE, NAMES, digest


def stage(root, folder, name):
    origin = root / "bin" / name
    meta = json.loads(origin.with_suffix(".json").read_bytes())
    if (
        origin.is_symlink()
        or meta["binary"] != digest(origin)
        or meta["name"] != name
        or meta["driver"] != digest(HERE / "driver.m")
    ):
        raise ValueError(f"{name} does not match the recorded build and driver")
    exe = folder / "bin" / name
    shutil.copy(origin, exe)
    changed = False
    # Match the private Rust app's packaging. Only the staged copy is relinked.
    for row in subprocess.check_output(["otool", "-L", exe], text=True).splitlines()[1:]:
        dep = row.strip().split(" (compatibility", 1)[0]
        if dep.startswith(("/System/Library/", "/usr/lib/")):
            continue
        if not (
            name.startswith("rust")
            and dep.startswith("/nix/store/")
            and Path(dep).name == "libiconv.2.dylib"
        ):
            raise ValueError(f"Unrecognized dependency in {name}: {dep}")
        subprocess.run(
            ["install_name_tool", "-change", dep, "/usr/lib/libiconv.2.dylib", exe], check=True
        )
        changed = True
    if changed:
        subprocess.run(
            ["/usr/bin/codesign", "--force", "--sign", "-", "--timestamp=none", exe], check=True
        )
        meta.update(
            built_binary=meta["binary"],
            binary=digest(exe),
            bytes=exe.stat().st_size,
            portability="Apple libiconv.2, ad hoc signed",
        )
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", exe], check=True)
    exe.with_suffix(".json").write_text(json.dumps(meta, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("builds", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--original",
        action="store_true",
        help="also stage the previous Blood rewrite for a separate pair",
    )
    parser.add_argument(
        "--upgrade", action="store_true", help="stage only the two Blood toolchain builds"
    )
    parser.add_argument("--candidates", action="store_true", help="stage released Rust and two Blood builds")
    args = parser.parse_args()
    if args.candidates and (args.upgrade or args.original):
        parser.error("Use --candidates alone.")
    if args.upgrade and args.original:
        parser.error("Stage the toolchain pair separately.")
    args.out.mkdir(mode=0o700)
    for folder in ("tools", "bin"):
        (args.out / folder).mkdir()
    if args.original:
        stage(args.builds, args.out, "blood-original")
    names = CANDIDATES if args.candidates else NAMES
    for name in ("blood", "blood-next") if args.upgrade else names:
        stage(args.builds, args.out, name)
    for name in (
        "build.py",
        "projects.py",
        "measure.py",
        "run.py",
        "driver.m",
        "samples.py",
        "showcase.py",
        "stress.py",
    ):
        shutil.copyfile(HERE / name, args.out / "tools" / name)


if __name__ == "__main__":
    main()
