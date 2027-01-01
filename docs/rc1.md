# Trying Beak Blood RC1

Use the private build on an Apple silicon Mac running macOS 15 or newer. To build
from the Blood worktree, use `nix develop --command just rc1`. The output is
`target/rc1/Beak Blood RC1.app`. Choose an empty output directory with
`just rc1 /path/to/another/folder` for another build. The bundle is ad hoc signed
for local testing. Nothing is installed. The bundle identifier is
`io.github.adamgrav.BeakBlood.RC1`. Automatic updating and command-line
installation are disabled. Keep using the existing Rust app for any release
or command-line management.

Open the bundle directly in Finder. Start with a disposable checkout. A clean
start is the simplest trial. The optional profile copy below must happen
**before the first launch**. RC1 uses these locations even when `BEAK_STATE`
is set.

- Session, drafts, review data, folders and zoom live in
  `~/Library/Application Support/Beak Blood RC1`.
- Settings live in `~/.config/beak-blood-rc1/settings.json`. An absolute
  `XDG_CONFIG_HOME` in the app's environment replaces `~/.config`.

**Project files remain shared.** Saving a file, changing Git history or running a
terminal command affects the real checkout. An imported session can reopen the
original paths. Avoid editing the same project in both apps. Keep a backup of
important work and check unsaved buffers before switching.

## Optional one-time import from Rust 0.1.12

Quit both apps. Keep the originals in place. In this worktree run the following
with Python 3.9 or newer on macOS. Set `cfg` to the directory used by the apps
if their environment differs from the terminal.

```sh
state="$HOME/Library/Application Support/Beak"
cfg="$HOME/.config"
case "${XDG_CONFIG_HOME-}" in /*) cfg="$XDG_CONFIG_HOME" ;; esac
args=("$state")
if [ -f "$cfg/beak/settings.json" ]; then
    args+=(--settings "$cfg/beak/settings.json")
fi
python3 -B scripts/rc1_profile.py "${args[@]}"
```

This checks the file formats and prints counts without copying anything.
After reviewing those counts, in the same zsh or bash session run

```sh
python3 -B scripts/rc1_profile.py "${args[@]}" --copy-to-home "$HOME" --config-home "$cfg"
```

The tool copies only recognized profile files, including window drafts and any
pending transfer record. Each draft needs a path, disk baseline and edited text.
Two drafts for the same path in one window stop the import. The same relative
path in a different window or worktree is fine.

The tool skips updater files and locks, verifies the bytes
and requires fresh RC1 destinations. It checks active locks and rechecks the
source before publishing. Keep both apps closed throughout. Treat an unknown
format as a reason to stop the import and inspect a separate copy. Never remove
a recovery file to get past a check.

State and settings can live on different volumes. Publication is atomic per
directory. An interruption can leave only RC1's settings installed. If either
destination already exists, preserve the RC1 folders elsewhere while the apps
are closed before attempting another import. Never merge recovery directories.

## Returning to Rust

Save any new RC1 edits you need. Use **Save As** to separate files if the two
apps have different drafts or a project has changed. Check the saved copies.
Quit RC1, then open the installed Rust app. Rust retains its own earlier
session and drafts. Compare those with the current files before saving.
There is no automatic copy back. Leave the RC1 profile in place until any
changes, notes and drafts have been accounted for. To revisit RC1, quit Rust
and open that same private bundle again.
