"""Build the optional process-local, single-window timing observer in a staged experiment."""

import json
import shutil
import subprocess
import sys
from pathlib import Path

from build import HERE, digest


def build(base):
    out = base / "bin/window.dylib"
    src = base / "tools/window.m"
    if (
        out.exists()
        or out.is_symlink()
        or src.exists()
        or src.is_symlink()
        or out.with_suffix(".json").exists()
    ):
        raise ValueError("Use a new staged directory")
    if (base / "tools/driver.m").read_bytes() != (HERE / "driver.m").read_bytes():
        raise ValueError("Test driver does not match")
    shutil.copyfile(HERE / "window.m", src)
    subprocess.run(
        [
            "/usr/bin/clang",
            "-Wall",
            "-Werror",
            "-fobjc-arc",
            "-O2",
            "-mmacosx-version-min=15.0",
            "-dynamiclib",
            src,
            "-framework",
            "AppKit",
            "-framework",
            "QuartzCore",
            "-framework",
            "ScreenCaptureKit",
            "-framework",
            "CoreMedia",
            "-install_name",
            "@loader_path/window.dylib",
            "-o",
            out,
        ],
        check=True,
    )
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", out], check=True)
    out.with_suffix(".json").write_text(
        json.dumps({"binary": digest(out), "source": digest(src)}, indent=2) + "\n"
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("observer.py STAGED_DIRECTORY")
    build(Path(sys.argv[1]).resolve())
