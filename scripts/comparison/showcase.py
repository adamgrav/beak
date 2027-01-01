"""Record the same review in three test-only builds. On a dedicated desktop only."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path

from build import HERE, NAMES, digest
from projects import contents, environment, make, verify
from samples import GUIDE, ROUTE

ACTIONS = (
    "wait 350\nsize 1180 760\nshow\ncorner\nwait 1150\n"
    "move 90 82\nwait 120\nclick 90 82\nwait 2220\n"
    "move 21 131\nwait 150\nclick 21 131\nwait 740\n"
    "move 256 152\nwait 280\nclick 256 152\nwait 1240\n"
    "move 760 315\nwait 140\nmark start\n"
    + "scroll 760 260 9\npace 20\n" * 99
    + "wait 580\nmove 1085 20\nwait 120\nclick 1085 20\nwait 1140\n"
    + "scroll 760 260 -10\npace 20\n" * 80
    + "wait 320\nmove 1144 20\nwait 140\nclick 1144 20\n"
    "move 760 300\nmark finish\nwait 3600\nquit\n"
)


def compile_movie(base):
    src = base / "tools/showcase.m"
    dest = base / "bin/showcase.dylib"
    for path in (src, dest, dest.with_suffix(".json")):
        if path.exists() or path.is_symlink():
            raise ValueError(f"Existing output {path}")
    if not (base / "bin").is_dir():
        raise ValueError("Build the test players first")
    shutil.copyfile(HERE / src.name, src)
    subprocess.run(
        [
            "/usr/bin/clang",
            "-O2",
            "-fobjc-arc",
            "-Wall",
            "-Werror",
            "-dynamiclib",
            "-mmacosx-version-min=15.0",
            src,
            "-framework",
            "AppKit",
            "-framework",
            "ScreenCaptureKit",
            "-framework",
            "CoreMedia",
            "-framework",
            "AVFoundation",
            "-install_name",
            "@loader_path/showcase.dylib",
            "-o",
            dest,
        ],
        check=True,
    )
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", dest], check=True)
    dest.with_suffix(".json").write_text(
        json.dumps({"binary": digest(dest), "source": digest(src)}, indent=2) + "\n"
    )


def scene(base):
    draft = (
        GUIDE.replace("Soundings", "Evening passage")
        .replace("045°", "043°")
        .replace("[ ] Plot", "[x] Plot")
    )
    initial = {"guide.md": GUIDE, "route.rs": ROUTE, "marks.txt": "West pier\nOuter bar\nBasin\n"}
    working = {
        "guide.md": draft,
        "route.rs": ROUTE.replace("90.0 - bearing", "(90.0 - bearing).rem_euclid(360.0)").replace(
            "    knots * hours",
            "    if hours <= 0.0 {\n        return 0.0;\n    }\n    knots * hours",
        )
        + "\n#[test]\nfn at_the_dock() {\n    assert_eq!(distance(5.0, -1.0), 0.0);\n}\n",
        "marks.txt": "West pier\nOuter bar\nNorth wall\nBasin\n",
    }
    return make(base, "Compass", initial, working)


def live(base, tag, names):
    addon = base / "bin/showcase.dylib"
    stamp = json.loads(addon.with_suffix(".json").read_bytes())
    if (
        addon.is_symlink()
        or digest(addon) != stamp["binary"]
        or digest(HERE / "showcase.m") != stamp["source"]
    ):
        raise ValueError("Check movie build")
    at = base / "movies" / tag
    if not tag.replace("-", "").isalnum() or at.exists() or at.is_symlink():
        raise ValueError("Choose a fresh short movie name")
    at.mkdir(parents=True)
    root = scene(at)
    files = contents(root)
    for name in names:
        exe = base / "bin" / name
        info = json.loads(exe.with_suffix(".json").read_bytes())
        if (
            exe.is_symlink()
            or info["binary"] != digest(exe)
            or info["driver"] != digest(HERE / "driver.m")
            or info["name"] != name
        ):
            raise ValueError("Check driver and executable")
        verify(root)
        out = at / name
        env = environment(out, root.parent)
        commands = out / "actions.txt"
        commands.write_text(ACTIONS)
        env.update(LAB_SCRIPT=str(commands), LAB_APP_MOVIE="1", DYLD_INSERT_LIBRARIES=str(addon))
        if exe.name.startswith("rust"):
            env["LAB_RESPONDER"] = "1"
        with (out / "log").open("xb") as f:
            subprocess.run(
                [exe, root], env=env, cwd=root, stdout=f, stderr=f, timeout=30, check=True
            )
        log = (out / "log").read_text(errors="replace")
        movie = out / "review.mp4"
        print(name, [s for s in log.splitlines() if s.startswith("MOVIE ")], flush=True)
        if (
            "MOVIE failed" in log
            or "MOVIE complete" not in log
            or not movie.is_file()
            or movie.stat().st_size < 16384
        ):
            raise ValueError("No recording")
        if contents(root) != files:
            raise ValueError("Unexpected write")
        (out / "receipt.json").write_text(
            json.dumps(
                dict(build=info, camera=stamp, script=digest(commands), sha256=digest(movie)),
                indent=2,
            )
            + "\n"
        )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("base", type=Path)
    p.add_argument("--names", nargs="+", choices=NAMES, default=NAMES)
    m = p.add_mutually_exclusive_group(required=True)
    m.add_argument("--build", action="store_true")
    m.add_argument("--live", metavar="TAG")
    args = p.parse_args()
    base = args.base.resolve()
    if args.build:
        compile_movie(base)
    else:
        live(base, args.live, args.names)
