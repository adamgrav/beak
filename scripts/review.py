"""Build the independent Beak Blood review app for this Mac. Does not install it."""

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


def build(exe, licences):
    compiler = Path(shutil.which("blood")).resolve()
    run(compiler, "build", "beak.review.main", "--release", "-o", exe)
    run(sys.executable, "scripts/licences.py", compiler.parent, licences)
    package = (BUNDLE.parent / "package.blood").read_text()
    return re.search(r'^    version: "([^"]+)"', package, re.M)[1]


def main():
    folder = Path(sys.argv[1]).resolve()
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / (APP + ".app")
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
        version = build(exe, resources / "Licences.txt")
        for icon in ("Assets.car", "Beak.icns"):
            shutil.copyfile(ICONS / icon, resources / icon)
        info = plistlib.loads((BUNDLE / "Info.plist").read_bytes())
        info.update(CFBundleName=APP, CFBundleDisplayName=APP, CFBundleIdentifier=ID,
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
