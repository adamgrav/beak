# Beak Blood RC1 architecture

The [parity ledger](parity-0.1.12.md) compares features with Rust 0.1.12.
The [private trial guide](rc1.md) explains how to open a project and go back
to Rust. This review records which parts of Beak run in Blood, where the Mac
still does the work, and what to measure when changing those boundaries.

## What ships

The [workspace](../workspace.blood) has 14 application and tool packages,
and nine local UI and VT packages. All 12 dependencies in the
[lockfile](../package.lock) come from
[Blood 0.0.30](https://github.com/anomalyco/blood/tree/c28f09053cb2fdabfd3bd6ee6aa8222ad3614309).
The [toolkit overlay](../vendor/README.md) records the local differences
from that revision. See the [earlier review](architecture-0.1.11.md) for
the starting design.

| Part | Runtime and decision |
| --- | --- |
| Editing, Git views, diffs, review and project search | Keep the models and algorithms in Blood. A buffer owns a view, while a split shares the edit history for the same document. |
| Git, hooks, attributes and credentials | Ask the installed Git to operate on the repository. The Blood code checks the selected paths, working files and index before destructive actions. A second Git implementation could change the result of a command. |
| Syntax colours | The [translator](../packages/highlights/codegen/src/translate.blood) turns the pinned [Highlights module](../packages/highlights/vendor/README.md) into checked-in Blood. The [runtime](../packages/highlights/src/lexers/runtime.blood) bounds execution. The app ships without a WebAssembly engine or the source module. `just check` compares the generated output byte for byte. |
| Markdown, diagrams, SVG and text | Keep parsing, layout, vector processing and interaction in Blood. Use Core Text for native typefaces and Apple frameworks for image and graphics services. See [rendering limits](differences.md). |
| Terminal | Blood VT owns the grid, history and escape sequences. A pseudoterminal connects the real shell and foreground process group. Keep job control, resizing and signals in the OS. |
| UI and display | Blood builds the scene and encodes the draw list. The [native host](../vendor/ui/mac/shell_mac.m) handles AppKit events, text input and display timing. [Metal](../vendor/ui/mac/metal_mac.m) draws the scene. The native accessibility adapter updates live elements in reading order. |
| Private profile and distribution | Blood selects separate state, settings and a private application identity. The [builder](../scripts/review.py) accepts only Apple system paths for dynamic libraries. It signs locally. The regular channel uses a [CryptoKit adapter](../packages/repo/platform/Verify.swift). The [signing tool](../packages/update-sign) is separate. RC1 refuses update handover. |

The workspace has no Cargo build or Rune runtime. The optional CLI importer
uses Python's standard library. The Mac app runs independently of the importer.
Neither Git repositories nor files that a project opens are cloned by changing
profiles. Edits saved to the same checkout affect both editors.

## What changed in RC1

### First window

[Startup](../packages/beak/src/main.blood) starts [display discovery](https://developer.apple.com/documentation/coregraphics/quartz-display-services) as settings load.
AppKit still picks the current screen on the main thread. Desktop setup and
the first Metal queue overlap workspace restoration. Beak keeps the first window
hidden through the initial draw. The first regular window opens without
an animation. The host restores the window’s animation policy before any
later minimize or reopen. A recovered dependent window
keeps its owner only if their worktree and owner ID agree. The journal
reconciles unfinished transfers before claiming windows. Up to three
independent folder reads can run at once. The saved order controls the
claims, tabs and frontmost window even when a read fails.

The [Git listing](../packages/repo/src/list.blood) collects tracked,
untracked and missing paths with a single [ls-files](https://git-scm.com/docs/git-ls-files) call. The first listing can use the
process environment while the login shell starts. Subsequent commands
use the login environment's Git. Git workers and terminals share the
login program path on demand. A Finder launch without `SHELL` no longer
has to run `dscl` before setting up the window. The [shell merge](../packages/repo/src/shell.blood)
preserves the launching process's choice of repository, working tree,
index, object directory and discovery settings. A shell startup script
can otherwise redirect a later read or write with [Git environment
variables](https://git-scm.com/docs/git#_environment_variables). If Git
finds a different root during a scan, the worker reports the change. A
matching retry can recover a failed initial listing without losing drafts.

The [generated icon font](../packages/kit/src/icons/font.blood) declares its
symbols in the [OpenType metadata table](https://learn.microsoft.com/en-us/typography/opentype/spec/meta).
The language component [zxx](https://www.loc.gov/standards/iso639-2/php/langcodes_name.php?code_ID=504)
describes content without a natural language. The first native raster
was spending time identifying languages. The metadata keeps the existing
outlines, metrics and character map.

### Editing and scrolling

- The [text store](../packages/editor/src/text.blood) marks pieces that can
  be treated as one byte per column. A piece can still contain a very long
  line. [Code painting](../packages/editor/src/paint_code.blood) skips
  invisible stretches of those lines. Other text keeps grapheme boundaries,
  tab stops, fallback fonts and measured widths.
- [Code layout](../packages/editor/src/code.blood) reuses the measured part
  of overlapping viewports. A provisional width must be revisited once
  real font measurements arrive. [Blame](../packages/beak/src/history.blood)
  tracks the disk version separately from the active edit revision.
  [Find](../packages/beak/src/find.blood) can reuse unchanged matches.
- The [wheel checks](../scripts/wheel-tests.blood) exercise the boundary
  between handling events and drawing. The runner can share a refresh
  between eligible, consecutive inputs already in the queue. The final
  scroll still gets its paint. A key, click, change of target, new scene
  or a pending layout can require an earlier paint. No input event is
  thrown away to improve a counter.
- Repeated text runs can share an exact clip. Short repeated monochrome
  labels can also reuse glyph geometry under the [renderer guards](../vendor/README.md).
  The [replay check](../scripts/glyph-replay.m) tests the new placement
  against ordinary emission. Fractional motion, negative bearings and
  atlas changes matter. Keep shaping through Core Text for fallback.
- A [page](../packages/editor/src/page.blood) tracks the range of paragraphs
  that can have a layout. While scrolling, discard only the edges that
  leave the retention window. Refresh estimated text widths within the
  range and rebuild it when edits move paragraphs. Each paragraph keeps
  one extra 32-bit height including adjacent rooms. Summing this compact
  array in the original order preserves the same floating-point offsets.
  [The layout tests](../packages/editor/src/page_tests.blood) compare eviction
  with a full scan and check heights after jumps, edits and font changes.
- [Markdown diff pages](../packages/beak/src/pages.blood) estimate distant
  content and reconcile measured heights around a source position. The
  [pairing algorithm](../packages/markdown/src/pairing.blood) bounds score
  storage. Page selection must still refer to the same text after an image
  arrives.

### Retention and recovery

The native event loop drains temporary AppKit objects after host lookups.
[Window probes](../scripts/comparison/pools.py) repeat each operation
without opening a visible editor. Measure live allocated bytes and blocks
alongside the process footprint. A renderer filling a bounded cache,
a growing draft and an unreleased object need different fixes.

Beak requests 10,000 rows of primary terminal history. The byte ceiling
still applies. A very wide grid can reach it before the row count.
The alternate screen has its own contents and no history. The
[PTY exercises](../scripts/comparison/README.md) check a foreground
job, resize, exact input, terminal replies and final rendered rows.

The [checkpoint timer](../packages/repo/src/keeper.blood) is armed for
700 ms after the first event in a batch. A pending write can be replaced
until the writer takes it or a move, immediate save or close seals it.
The [transfer receipt](../packages/repo/src/transfer.blood) records both
sides of a move. Tests force interrupted prefixes and verify that stale
proposals fail before any draft changes hands. An abrupt exit can still
lose edits made after the last durable checkpoint. A process kill after
a verified checkpoint does not simulate loss of power.

## Keeping the boundary small

Three patterns from the other Blood apps apply here. Moro keeps visible rows attached
to the same items across reordering. Lamina scans bounded ranges
and returns owned results only where they are needed. Endpaper makes
the visible page useful before refining distant estimates and keeps a
source position through reflow. The corresponding Beak checks concern
accessible row order, text ranges and Markdown anchors. None of those
applications needs to ship with Beak.

The toolchain moved through 0.0.29 to 0.0.30. The
[AppKit interface](../packages/mac/src/mac.blood) now passes C-compatible
points, rectangles and ranges by value. Borrowing each host with its scene
avoids moving the window list for host operations. Controlled compiler
comparisons should use identical sources and workloads. Intrinsic application
costs remain, including updating piece indexes, running Git, serializing
large dirty sessions and shaping unfamiliar glyphs. A compiler upgrade
alone cannot establish a speedup for those tasks.

Recheck the [overlay](../scripts/check-ui.py) on each upgrade. Compare
the resulting binary's system libraries, generated font, dynamic text
metrics, keyboard focus, first actual edit and steady scrolling. Report
counter experiments separately from window capture and physical use.
