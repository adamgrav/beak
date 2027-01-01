"""Build the independent Beak Blood review app for this Mac. Does not install it."""

import argparse
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[1]
APP = "Beak Blood"
ID = "io.github.adamgrav.BeakBlood.Review"
BUNDLE = ROOT / "packages/beak/bundle"
ICONS = BUNDLE


def run(*args):
    subprocess.run(args, cwd=ROOT, check=True)


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def build(exe, licences, entry):
    compiler = Path(shutil.which("blood")).resolve()
    run(compiler, "build", entry, "--release", "-o", exe)
    run(sys.executable, "scripts/licences.py", compiler.parent, licences)
    package = (BUNDLE.parent / "package.blood").read_text()
    return re.search(r'^    version: "([^"]+)"', package, re.M)[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--rc1", action="store_true", help="use the independent candidate profile")
    args = parser.parse_args()
    name = "Beak Blood RC1" if args.rc1 else APP
    identifier = "io.github.adamgrav.BeakBlood.RC1" if args.rc1 else ID
    entry = "beak.rc1.main" if args.rc1 else "beak.review.main"
    folder = args.folder.resolve()
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / (name + ".app")
    if target.exists() or target.is_symlink():
        raise SystemExit(f"{target} already exists. Choose another output folder.")
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        app = Path(temp) / target.name
        contents = app / "Contents"
        resources = contents / "Resources"
        exe = contents / "MacOS/beak"
        resources.mkdir(parents=True)
        exe.parent.mkdir()
        # Omit the command-line installer and never use a release identity.
        version = build(exe, resources / "Licences.txt", entry)
        for icon in ("Assets.car", "Beak.icns"):
            shutil.copyfile(ICONS / icon, resources / icon)
        info = plistlib.loads((BUNDLE / "Info.plist").read_bytes())
        info.update(CFBundleName=name, CFBundleDisplayName=name, CFBundleIdentifier=identifier,
                    CFBundleVersion=version, CFBundleShortVersionString=version)
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        deps = output("otool", "-L", exe).splitlines()[1:]
        if any(not row.lstrip().startswith(("/System/", "/usr/lib/")) for row in deps):
            raise SystemExit(f"Unexpected dynamic dependencies: {deps}")
        run("/usr/bin/plutil", "-lint", "-s", contents / "Info.plist")
        run("/usr/bin/codesign", "--force", "--sign", "-", "--timestamp=none", app)
        run("/usr/bin/codesign", "--verify", "--strict", "--deep", app)
        app.rename(target)
    print(target)


if __name__ == "__main__":
    main()
