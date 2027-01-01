"""Temporary projects. No paths or Git options are inherited from the shell."""

import os
import subprocess
from pathlib import Path


def profile(out, build=None):
    """Select the entry point's real state tree inside the synthetic home."""
    entry = (build or {}).get("entry", "beak.main")
    if entry == "beak.main":
        return Path("state")
    if entry != "beak.rc1.main":
        raise ValueError("Unknown entry point")
    if any((out / "state").iterdir()):
        raise ValueError("The private app touched the regular profile")
    if (out / "ready").exists() and any((out / "ready").iterdir()):
        raise ValueError("Unexpected updater receipt in a private trial")
    return Path("home/Library/Application Support/Beak Blood RC1")


def environment(home, fence):
    for sub in ("home", "config", "state", "ready", "temp", "feed"):
        (home / sub).mkdir(parents=True, exist_ok=True)
    env = dict(
        HOME=str(home / "home"),
        CFFIXED_USER_HOME=str(home / "home"),
        PATH="/usr/bin:/bin:/usr/sbin:/sbin",
        TMPDIR=str(home / "temp") + "/",
        SHELL="/usr/bin/false",
        LANG="en_US.UTF-8",
        LC_ALL="en_US.UTF-8",
        GIT_CEILING_DIRECTORIES=str(fence),
        GIT_CONFIG_GLOBAL="/dev/null",
        GIT_CONFIG_NOSYSTEM="1",
        GIT_TERMINAL_PROMPT="0",
        XDG_CONFIG_HOME=str(home / "config"),
        BEAK_STATE=str(home / "state"),
        BEAK_READY=str(home / "ready" / "first-frame"),
        BEAK_FEED=str(home / "feed"),
        RUNE_READY_DIR=str(home / "ready"),
    )
    for key in ("USER", "LOGNAME", "__CF_USER_TEXT_ENCODING"):
        if key in os.environ:
            env[key] = os.environ[key]
    return env


def git(root, *args):
    env = environment(root.parent / "setup", root.parent)
    env.update(GIT_AUTHOR_DATE="2026-01-05T13:00:00Z", GIT_COMMITTER_DATE="2026-01-05T13:00:00Z")
    return subprocess.check_output(
        [
            "/usr/bin/git",
            "-c",
            "user.name=Studio",
            "-c",
            "user.email=demo@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
            root,
            *args,
        ],
        text=True,
        env=env,
    )


def verify(root):
    # If .git is absent Beak may open a parent project. Neither a worktree
    # pointer nor a symlink is appropriate for these single-root fixtures.
    info = root / ".git"
    if (
        root.is_symlink()
        or not info.is_dir()
        or info.is_symlink()
        or Path(git(root, "rev-parse", "--show-toplevel").strip()).resolve() != root
        or Path(
            git(root, "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
        ).resolve()
        != info
    ):
        raise ValueError(f"Expected an independent temporary Git repository in {root}")


def contents(root):
    return {p.name: p.read_bytes() for p in root.iterdir() if p.name != ".git"}


def module_text():
    """Vary blank lines, Unicode notes, punctuation and indentation."""
    blocks = []
    for i in range(160):
        comment = ("Målinger · 風速 → knots", "West buoy", "North channel", "Wet sensor")[i % 4]
        adjustment = 3 + i % 23
        blocks.append(
            f"""/// {comment} (station {i})
pub fn report_{i}(samples: &[i32], threshold: i32) -> Option<String> {{
    let mut peak = None;
    for &reading in samples.iter().skip({i % 7}) {{
        let knots = match reading {{
            i32::MIN => continue,
            1..=90 => reading,
            _ => reading.saturating_sub({adjustment}),
        }};

        if knots > threshold && peak.map_or(true, |v| v < knots) {{
            peak = Some(knots);
        }}
    }}

    peak.map(|highest| format!("Station {i} ({{highest}} kn)"))
}}

"""
        )
    return "".join(blocks)


def dense_text():
    return "pub fn levels(x: i64) -> [i64; 2400] {\n    [\n" + "".join(
        f"        (x & {i + 1}) + (x >> {i % 31}) / {i % 13 + 1} - (x ^ {i % 9}) / 9,\n"
        for i in range(2400)
    ) + "    ]\n}\n"


EXTRA_SOURCES = {"module": module_text, "dense": dense_text, "glide": module_text}


def prepare(at, extras=()):
    at.mkdir(parents=True)
    for name, file, data in [
        ("code", "tide.rs", code(1800)),
        ("long", "tide.rs", code(100000)),
        ("markdown", "guide.md", article(120)),
    ]:
        make(at, name, {file: data}, {})
    optional = sorted(set(extras) & EXTRA_SOURCES.keys())
    for name in optional:
        make(at, name, {"tide.rs": EXTRA_SOURCES[name]()}, {})
    project(at, 25)
    expected = {}
    for name in ("code", "long", "markdown", "changes-25", *optional):
        root = at / name
        verify(root)
        expected[name] = contents(root)
    return expected


def article(n):
    return "# Field guide\n\n" + "".join(
        f"## Section {i + 1}\n\nThe wind moves the sail. **North** is the fixed bearing on this \x60compass\x60.\n\n- Port\n- Starboard\n- [ ] Check the chart\n\n| Id | Signal |\n|---|---|\n| {i} | Blue |\n\n"
        for i in range(n)
    )


def code(n, k=0):
    return "".join(
        f"pub fn sample_{i:06}(value: i32) -> i32 {{ value + {i + k} }}\n" for i in range(n)
    )


def make(at, name, base, change):
    d = at / name
    if d.exists():
        raise ValueError(f"Use a fresh destination for {d}")
    d.mkdir(parents=True)
    git(d, "init", "--initial-branch=main", "--quiet")
    for f, s in base.items():
        path = d / f
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(s)
    git(d, "add", "-A")
    git(d, "commit", "-qm", "Initial reference")
    for f, s in change.items():
        (d / f).write_text(s)
    return d


def project(at, count):
    base = {f"signal_{i:03}.rs": code(530, i) for i in range(count)}

    def edit(s, i):
        lines = s.splitlines(True)
        for k in range(489, 0, -59):
            lines[k : k + 3] = [f"// Adjust channel {i}\n", lines[k].replace(" + ", " - ")]
        if i % 7 == 0:
            del lines[71:130]
        return "".join(lines)

    return make(
        at, f"changes-{count}", base, {f: edit(s, i) for i, (f, s) in enumerate(base.items())}
    )
