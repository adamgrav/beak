# Diff viewer

A small, native code editor built around reading diffs: every file or every change on the left, the
file or its diff on the right. It is written in Rust with [Rune](https://github.com/anomalyco/rune).
A Tauri app showing only the diffs stays alongside as the reference for how Pierre's own components
look and behave.

- `apps/rune`: the editor, using `rune-kit`'s tree, code editor and diff with Pierre's dark colours and icons.
  `just icons` copies the icons from the installed packages; file types Pierre has none for are in
  `src/icons/mod.rs`.
- `apps/tauri`: `@pierre/diffs` and `@pierre/trees` in a Tauri web view.
- `crates/repo`: the Git reader both use, and saving.

```sh
nix develop
just rune ~/some/repo
just tauri ~/some/repo
just check
just bench ~/some/repo
```

## Editing

| Keys | |
| --- | --- |
| Cmd-P | Open a file by part of its name; `name:12` goes to a line |
| Ctrl-G | Go to a line |
| Cmd-F, Cmd-G, Cmd-Shift-G | Find in the open file, next, previous |
| Cmd-Shift-E, Cmd-Shift-F, Ctrl-Shift-G | Files, Search, Changes |
| Cmd-B | Show or hide the sidebar |
| Cmd-S, Cmd-Option-S | Save the file being edited, or all of them |
| Cmd-W | Close the tab |
| Cmd-R | Read the files from disk again, keeping unsaved edits |
| Cmd-E | Edit inside the diff |

One click on a file previews it; a double click, or typing in it, keeps its tab. In the diff,
double-click a line on the new side to edit it there. Unsaved text is the same in both places.

- Saving replaces a file whole or not at all, keeps its permissions, and asks before overwriting a
  version that changed on disk since it was loaded.
- Symlinks, binary files and files that mix line endings can't be edited: saving would damage them.
- A folder outside Git opens too, without its changes, up to its first 20,000 files.
- The file tree and the search leave out what Git ignores. The search also skips symlinks and
  files that aren't UTF-8 text, looks through unsaved text, and stops at 10,000 matches.
- Inside the diff only one line at a time is a text field (`DiffState::start_edit` in Rune), so a
  selection can't span lines. Whole files have no such limit.
- Syntax colours stop after the first 128 KiB of a file, a limit in Rune.

Not there yet: finding text inside the diff, replacing text, rendering Markdown, staging,
committing, and noticing changes on disk without Cmd-R.

## Measurements

Release builds, 23 December 2026. Medians of three or four launches.

| | Rune | Tauri |
| --- | ---: | ---: |
| 4 files: first diff on screen | 135 ms | 462 ms |
| 4 files: memory | 110 MB | 268 MB |
| 200 files, 106,000 lines: first diff on screen | 1,622 ms | 681 ms |
| 200 files, 106,000 lines: memory | 207 MB | 482 MB |

- VS Code 1.150 with an empty profile and no extensions used 995 MB on the 4-file repository (one run).
- Scrolling the large repository 36,000 px: Rune needed 4.7 ms of CPU per frame at p95,
  measured offscreen. Tauri's frames were 17 ms apart at the median and 20 to 21 ms at p95 in a
  visible window. The two methods are not directly comparable.
- Rune's slow start on the large repository is mostly `DiffState` measuring the length of every
  line before the first frame. Loading full texts only when needed might avoid it; untested.

## Licence

MIT. Icons taken from Pierre keep their own terms: see `apps/rune/src/icons/LICENSES.md`.
