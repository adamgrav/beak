"""Build a pair of disposable projects for manual review. Requires Git 2.48 or later."""

import argparse
import subprocess
import tempfile
from pathlib import Path

from projects import environment

GUIDE = """# Soundings

Use the compass to follow the route from the breakwater into the inner harbor.
Keep the red buoy to port and the green buoy to starboard.

## Reading the chart

| Leg | Bearing | Mark |
| --- | ---: | --- |
| West pier | 090° | White light |
| Outer bar | 045° | Red buoy |
| Basin | 015° | Green buoy |

## Departure

- [x] Read the tide table
- [ ] Plot a return course
- [ ] Note the evening wind

The distance in nautical miles is `speed * hours` for a steady speed in knots.
Each observation is recorded in the **logbook**.
"""

ROUTE = """/// Distance through the water, in nautical miles.
pub fn distance(knots: f64, hours: f64) -> f64 {
    knots * hours
}

/// Convert a compass course into a mathematical angle.
pub fn angle(bearing: f64) -> f64 {
    90.0 - bearing
}
"""


def project(root, scratch):
    repo = root / "Compass"
    repo.mkdir(parents=True)
    env = environment(scratch, root)
    env["GIT_TEMPLATE_DIR"] = ""
    env.update(GIT_AUTHOR_DATE="2026-01-05T13:00:00Z", GIT_COMMITTER_DATE="2026-01-05T13:00:00Z")

    def git(*args, cwd=repo):
        return subprocess.check_output(
            ["/usr/bin/git", "-c", "core.hooksPath=/dev/null", "-C", cwd, *args], env=env, text=True
        ).strip()

    git("init", "-q", "--initial-branch=main", "--template=")
    if Path(git("rev-parse", "--show-toplevel")).resolve() != repo:
        raise ValueError("Missing sample repository")
    for option, value in [
        ("user.name", "Beak Demo"),
        ("user.email", "crew@example.invalid"),
        ("core.hooksPath", "/dev/null"),
    ]:
        git("config", "--local", option, value)
    for name, text in {
        "README.md": GUIDE,
        "src/route.rs": ROUTE,
        "src/lib.rs": "pub mod route;\n",
        "charts/marks.txt": "West pier\nOuter bar\nBasin\n",
        ".gitignore": "out/\n",
    }.items():
        dest = repo / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text)
    git("add", "-A")
    git("commit", "-qm", "Chart the harbor entrance")
    git("switch", "-qc", "passage")
    route = repo / "src/route.rs"
    updated = ROUTE.replace("90.0 - bearing", "(90.0 - bearing).rem_euclid(360.0)")
    route.write_text(updated)
    git("add", "src/route.rs")
    git("commit", "-qm", "Wrap negative angles at the end of the dial")
    route.write_text(
        updated.replace(
            "    knots * hours",
            "    if hours <= 0.0 {\n        return 0.0;\n    }\n    knots * hours",
        )
        + "\n#[test]\nfn at_the_dock() {\n    assert_eq!(distance(5.0, -1.0), 0.0);\n}\n"
    )
    (repo / "README.md").write_text(
        GUIDE.replace("Soundings", "Evening passage")
        .replace("045°", "043°")
        .replace("[ ] Plot", "[x] Plot")
    )
    (repo / "charts/marks.txt").write_text("West pier\nOuter bar\nNorth wall\nBasin\n")
    git("add", "charts/marks.txt")
    (repo / "charts/notes.txt").write_text("A steady wind from the west.\n")
    linked = root / "Harbor"
    git("worktree", "add", "--relative-paths", "-q", str(linked), "main")
    if Path(git("rev-parse", "--show-toplevel", cwd=linked)).resolve() != linked:
        raise ValueError("Linked project did not stay inside the sample")
    return git("rev-parse", "HEAD"), git("status", "--short")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="new folder for the two projects")
    args = parser.parse_args()
    base = args.out.resolve()
    base.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory() as tmp:
        a, b = [project(base / name, Path(tmp) / name) for name in ("Rust", "Blood")]
    if a != b:
        raise ValueError("Inconsistent samples")
    print(a[0], base)


if __name__ == "__main__":
    main()
