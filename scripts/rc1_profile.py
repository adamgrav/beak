"""Inspect a trusted Rust 0.1.12 profile or copy it once to fresh RC1 directories."""

import argparse
from contextlib import ExitStack
import ctypes
import fcntl
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import tempfile


# Both writers use JSON arrays for tuples. Unknown fields in a newer snapshot
# would be dropped when RC1 next wrote it, so refuse them even inside worktrees.
def number(value):
    return type(value) in (float, int) and math.isfinite(value) and abs(value) <= 3.40282346e38


def unsigned(value):
    return type(value) is int and 0 <= value < 2**64


def index(value):
    return unsigned(value) and value < 2**32


def signed(value):
    return type(value) is int and -(2**31) <= value < 2**31


def optional(shape):
    return lambda v: v is None or valid(v, shape)


def valid(value, shape):
    if shape is str:
        return type(value) is str and not re.search(r"[\ud800-\udfff]", value)
    if shape is bool:
        return type(value) is bool
    if isinstance(shape, dict):
        if not isinstance(value, dict) or not all(
            k in shape and valid(v, shape[k]) for k, v in value.items()
        ):
            return False
        # The Rust writer always emits all three strings. A missing baseline
        # is different from an empty file. Restore indexes by path within
        # each window, so a repeated draft could silently replace another.
        if shape is DRAFT:
            return value.keys() == DRAFT.keys() and bool(value["path"])
        if shape is WINDOW:
            drafts = value.get("drafts", [])
            return len({d["path"] for d in drafts}) == len(drafts)
        return True
    if isinstance(shape, list):
        return isinstance(value, list) and all(valid(v, shape[0]) for v in value)
    if isinstance(shape, tuple):
        return isinstance(value, list) and len(value) == len(shape) and all(
            valid(v, s) for v, s in zip(value, shape)
        )
    return shape(value)


NOTE = dict(id=unsigned, path=str, old=bool, staged=bool, commit=optional((str, str)),
            lines=(index, index), code=[str], before=[str], after=[str], text=str,
            copied=bool, outdated=bool)
FRAME = dict(position=(signed, signed), content_position=(signed, signed),
             content_size=(index, index), scale=number, maximized=bool, full_screen=bool,
             display=optional(((signed, signed), (index, index))))
TAB = dict(path=str, source=bool, preview=bool, caret=unsigned,
           scroll=(number, number), page_scroll=number)
SIDE = dict(tabs=[TAB], active=unsigned, right=bool, share=number)
DRAFT = dict(path=str, disk=str, text=str)
WINDOW = dict(root=str, id=unsigned, owner=optional(unsigned), used=unsigned,
              frame=optional(FRAME), screen=str, sidebar=optional((number, bool)),
              unified=bool, pages=bool, blame=bool, outline=bool, message=str,
              note=optional(dict(note=NOTE, text=str)), tabs=[TAB], active=unsigned,
              beside=optional(SIDE), drafts=[DRAFT])
WINDOW["aside"] = [WINDOW]
SETTINGS = dict(font=str, size=lambda v: number(v) and 6 <= v <= 40,
                tabWidth=lambda v: unsigned(v) and 1 <= v <= 16)
KEY = r"(?:main|window-[1-9][0-9]*)"


def unique(pairs):
    record = {}
    for key, value in pairs:
        if key in record:
            raise ValueError("Duplicate JSON field")
        record[key] = value
    return record


def check(kind, data):
    text = data.decode("utf-8")
    if kind == "folders":
        ok = all(row.startswith(("recent\t", "pinned\t")) for row in text.split("\n") if row)
    elif kind == "zoom":
        ok = float(text) in (.75, .8, .9, 1, 1.1, 1.25, 1.5, 1.75, 2)
    elif kind == "settings" and not text.strip():
        ok = True
    else:
        value = json.loads(text, object_pairs_hook=unique)
        if kind == "transfer":
            ok = isinstance(value, dict) and value and all(
                re.fullmatch(KEY, k) and (k == "main" or unsigned(int(k[7:])))
                and valid(v, WINDOW) for k, v in value.items()
            )
        elif kind == "reviewed":
            ok = isinstance(value, dict) and all(
                re.fullmatch(r"(?:0|[1-9][0-9]*)", k) and unsigned(int(k)) and unsigned(v)
                for k, v in value.items()
            )
        else:
            ok = valid(value, {"notes": [NOTE], "window": WINDOW, "settings": SETTINGS}[kind])
    if not ok:
        raise ValueError(f"Unrecognized {kind} format")


def exists(path):
    return os.path.lexists(path)


def directory(path):
    if path.is_symlink() or not path.is_dir():
        raise ValueError(f"Expected a real directory at {path}")
    return sorted(path.iterdir())


def regular(path):
    if not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError(f"Expected a regular file at {path}")
    return os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb")


def hold(folder, stack):
    path = folder / "lock"
    if exists(path):
        f = stack.enter_context(regular(path))
        try:
            fcntl.flock(f, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("A Beak run is active. Quit both apps before copying.") from None


def inventory(source, settings, locks):
    paths = {}
    names = {p.name for p in directory(source)}
    for key in ("folders", "zoom"):
        if key in names:
            paths[source / key] = key
    for key in ("notes", "reviewed"):
        if key in names:
            for p in directory(source / key):
                if not re.fullmatch(r"[a-f0-9]{16}\.json", p.name):
                    raise ValueError(f"Unexpected {key} entry at {p}")
                paths[p] = key
    if "windows" in names:
        windows = source / "windows"
        directory(windows)
        hold(windows, locks)
        for run in directory(windows):
            if run.name == "lock":
                continue
            directory(run)
            hold(run, locks)
            for p in directory(run):
                if p.name == "lock":
                    continue
                if p.name == "transfer-v1":
                    paths[p] = "transfer"
                elif re.fullmatch(rf"(?:{KEY}|taken-[0-9]+)\.json", p.name):
                    paths[p] = "window"
                else:
                    raise ValueError(f"Unknown window file at {p}. Preserve it for recovery.")
    if settings is not None:
        if settings in paths:
            raise ValueError("Settings must be a separate file")
        paths[settings] = "settings"
    if not paths:
        raise ValueError("No compatible files in the selected profile")
    return paths


def digest(path, kind, write_to=None):
    with regular(path) as f:
        data = f.read()
    try:
        check(kind, data)
    except (ValueError, RecursionError, OverflowError) as e:
        raise ValueError(f"Cannot copy {path}. Check the {kind} format.") from e
    if write_to:
        write_to.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with write_to.open("xb") as f:
            os.fchmod(f.fileno(), 0o600)
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        with regular(write_to) as f:
            if f.read() != data:
                raise ValueError("Staged copy differs")
    return len(data), hashlib.sha256(data).hexdigest()


def publish(staged, dest):
    # macOS atomic directory publication without replacing even an empty folder.
    rename = ctypes.CDLL(None, use_errno=True).renamex_np
    rename.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint]
    rename.restype = ctypes.c_int
    if rename(os.fsencode(staged), os.fsencode(dest), 0x4):  # RENAME_EXCL
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err), dest)


def migrate(source, settings=None, home=None, config=None):
    source = source.absolute()
    if settings is None and exists(source / "settings.json"):
        settings = source / "settings.json"
    if settings:
        settings = settings.absolute()
    with ExitStack() as stack:
        paths = inventory(source, settings, stack)
        originals = {p: digest(p, kind) for p, kind in paths.items()}
        result = {k: list(paths.values()).count(k) for k in sorted(set(paths.values()))}
        result.update(files=len(paths), bytes=sum(v[0] for v in originals.values()), copied=False)
        if not home:
            return result
        if not home.is_absolute() or (config and not config.is_absolute()):
            raise ValueError("Choose absolute destination paths")
        state = (home / "Library/Application Support").resolve() / "Beak Blood RC1"
        prefs = (config or home / ".config").resolve() / "beak-blood-rc1"
        for target in (state, prefs):
            if exists(target) or target.is_relative_to(source.resolve()):
                raise ValueError(f"Need a fresh, separate target at {target}")
        if state.is_relative_to(prefs) or prefs.is_relative_to(state):
            raise ValueError("State and settings destinations overlap")
        destinations = {}
        for dest in ([prefs] if settings else []) + [state]:
            dest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            folder = stack.enter_context(tempfile.TemporaryDirectory(dir=dest.parent))
            staging = Path(folder) / "copy"
            staging.mkdir(mode=0o700)
            destinations[dest] = staging
        for p, kind in paths.items():
            dest = (destinations[prefs] / "settings.json" if kind == "settings" else
                    destinations[state] / p.relative_to(source))
            if digest(p, kind, dest) != originals[p]:
                raise ValueError("Source changed during copy")
        if paths != inventory(source, settings, stack) or any(
            digest(p, k) != originals[p] for p, k in paths.items()
        ):
            raise ValueError("Source changed during copy")
        installed = []
        try:
            for dest, stage in destinations.items():
                for child in stage.rglob("*"):
                    if child.is_dir():
                        child.chmod(0o700)
                publish(stage, dest)
                installed.append(dest)
        except OSError as error:
            if prefs in installed:
                # The two destinations may be on different volumes. Never
                # remove or overwrite files that could now belong to RC1.
                raise ValueError(
                    f"State was not installed ({error}). Settings were installed at {prefs}. "
                    "Quit RC1 and preserve that folder elsewhere before retrying."
                ) from error
            raise
        result["copied"] = True
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("state", type=Path, help="trusted Rust application support folder")
    parser.add_argument("--settings", type=Path, help="Rust settings.json, if separate")
    parser.add_argument("--copy-to-home", type=Path, help="publish to new RC1 directories in this home")
    parser.add_argument("--config-home", type=Path, help="destination XDG configuration root")
    args = parser.parse_args()
    if args.config_home and not args.copy_to_home:
        parser.error("--config-home requires --copy-to-home")
    try:
        print(json.dumps(migrate(args.state, args.settings, args.copy_to_home, args.config_home),
                         indent=2))
    except (OSError, ValueError) as error:
        parser.exit(1, f"Could not migrate. {error}\n")


if __name__ == "__main__":
    main()
