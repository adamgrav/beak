# Diff viewer prototypes

The same screen built twice: changed files on the left, their diffs on the right, compared with
`HEAD`. Rune is the one being developed; the Tauri app stays as the reference for how Pierre's own
components look and behave.

- `apps/rune`: all Rust, using `rune-kit`'s tree and diff with Pierre's dark colours and icons.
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

Cmd-R reloads the changes. Neither app watches for changes, stages or commits.

## Editing (Rune app)

Double-click a line on the new side, press a file's pencil, or press Cmd-E. While editing, a click on
any other file's new side moves the caret there. Escape stops editing and keeps the text unsaved;
Cmd-S saves every unsaved file. A dot marks unsaved files.

- Saving replaces a file whole or not at all, keeps its permissions, and asks before overwriting
  a version that changed on disk since it was loaded.
- Symlinks, binary files and files that mix line endings can't be edited: saving would damage them.
- Only one line at a time is a text field (`DiffState::start_edit` in Rune), so a selection can't
  span lines, and undo history ends when editing stops or moves to another file.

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
