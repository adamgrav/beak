# Beak Blood at the 0.1.11 comparison

## Decision

Keep Rust as the installed editor. Blood is ready to try on a copy of a project.
It has a substantial advantage when typing, especially in large files. The size of
that advantage depends on the workload. It does not settle launch latency, display
smoothness, accessibility or compatibility with existing sessions. Keep rollback
possible by leaving the installed app and its profile alone.

The [parity ledger](parity-0.1.11.md) follows all 44 Rust commits since 0.1.2.
The [manual](manual.md) describes the controls. The review tests compare stock
Rust `e6afd7f`, the Rust lab at `04f12e5` and Blood at `278f308`. The two Blood
versions also have a smaller matched comparison against `841b4b7`.
The historical app used Blood 0.0.23. It had a different UI and fewer features.

## What runs in the app

| Responsibility | Implementation | Decision |
| --- | --- | --- |
| Editor, line and word diffs, review and conflict UI | Blood | Keep the document, visible rows and edit ownership in the same process. |
| Highlighting | Blood with [generated lexers](../packages/highlights/codegen/src/translate.blood) | Translate lexer instructions ahead of time. The running app needs no WebAssembly engine. Preserve the upstream licences. |
| Markdown, diagrams and SVG | Blood | Share text and scene measurements for layout, drawing and interaction. Keep image work off the input path where possible. See the [limits](differences.md) for filters, curved text and embedded HTML. |
| Terminal and worktrees | Blood, Blood VT, a native PTY and the user’s shell | Keep terminal emulation in the app. Let real tools handle the commands. A terminal keeps the worktree where it began. |
| Git, hooks, attributes and credentials | Blood drives the installed Git executable | Existing repositories depend on Git’s behavior. Beak handles comparisons, selections, staging intent and refresh. Reimplementing Git would introduce a second interpretation of the user’s repository. |
| Windowing, fonts, graphics and accessibility | Vendored Blood UI, AppKit, Core Text and Metal | Use the Mac’s text system, graphics driver, accessibility objects and event queue. Native host code and shaders remain. |
| Update verification | Blood policy and a small [CryptoKit adapter](../packages/repo/platform/Verify.swift) | Apple provides the signature and digest primitives. The [build step](../scripts/platform.sh) separates verification from the release signing tool. Private builds refuse handover and cannot install updates. |

The Blood binary has no Rust or Rune runtime dependency. The two apps are built
independently. The private checks verify ad hoc signatures, app identifiers, licence
files, executable hashes and dynamic library paths. These are local builds for
Apple silicon. Rust targets macOS 14, Blood targets macOS 15.

## Edits, colours and memory

The [text store](../packages/editor/src/text.blood) keeps pieces of whole lines
near 4 KiB with separate byte and line indexes. A single very long line can exceed
that size. This avoids copying an entire document for a small edit. Updating the
index after an edit still has a cost proportional to the number of later pieces.

The [lexer session](../packages/highlights/src/session.blood) resumes near the
change, prioritises the viewport and stops when the old lexer state and the new
state agree. Beak reuses gutter data after validating the underlying revision.
The active pane owns the edit history for a shared document. Selection and scroll
remain local to each pane.

One session per open file makes repeat visits cheap and retains substantial state.
The [colour policy](../packages/beak/src/colours.blood) keeps the active lexer and
the most recently used other lexer, then budgets **16 MiB per pane** for the
remaining sessions, in order of recency. This is an estimate of lexer storage.
It excludes the two favoured files and the document, history and GPU resources.
The budget is checked on a tab or tab-count change. Typing and scrolling do not
walk every tab. Older tabs can keep up to 4,096 slots of settled visible colour
information. The path and revision must still match. Returning to a cold document
can cost another lex. The tab exercise measures both frequent switches and returns
to older files.

## Recovery, saves and Git work

A [draft](../packages/beak/src/draft_parts.blood) can store the exact changes
against its disk revision and materialise the full contents when needed. A whole
replacement still works. Readers use the disk baseline, line endings and active
buffer identity. A late Git scan must not silently overwrite a newer edit.

Window recovery uses a [locked directory](../packages/repo/src/keeper.blood)
for each running instance. Transferring a tab between windows records [both
sides](../packages/repo/src/transfer.blood) before cleaning up. A background
writer can coalesce superseded timer snapshots. A failed write must remain
eligible for retry. The event loop wakes on a deadline even when no redraw
is due. A recovered editor also needs to own native input before the first
frame. The [first-input regression](../packages/beak/src/input_probe_tests.blood)
covers immediate text entry and verifies that a modal prompt or a read-only
page does not receive that edit.

For a large single draft, the [JSON writer](../packages/repo/src/draft_json.blood)
can reuse one quoted disk string, bounding each input and the retained string
at 8 MiB. It compares aligned 16 KiB regions, respects UTF-8 boundaries and
quotes the changed middle. The app writes a complete atomic replacement.
Other window shapes use ordinary serialisation. The extra work of writing
large checkpoints still matters on a busy or slow filesystem.

An explicit [file save](../packages/repo/src/text_file.blood) uses an exclusive
temporary file, flushes it, checks the destination again and replaces it. The
platform path falls back only for specific unsupported sync operations. Race
windows and filesystem semantics still matter, particularly on network volumes.
Simulated failures and a forced process exit after a checkpoint cannot certify
power-loss durability or the time between keystrokes and the next checkpoint.

The [repository worker](../packages/repo/src/worker.blood) keeps Git and
filesystem work away from the editor loop. Worktree changes keep distinct
sessions. A pending action checks that its choice still applies on completion.
An agent must be the eligible foreground program in the right terminal and
worktree before review notes can be pasted. Confirmations refer to the jobs
the user saw. The automated exercises do not send notes to a live agent.

## Drawing, input and accessibility

The [UI change list](../vendor/README.md) explains how to reconstruct the
upstream import and test the overlay. Several changes belong together.

- Build the initial viewport with the restored placement and scale. Share
  the AppKit event queue across windows while respecting each window’s
  wakeups. Avoid a 16 ms poll when nothing needs painting.
- Limit drawing and hit testing to visible source lines, diff rows and
  Markdown blocks. Reuse prepared input draws only when a display tick
  cannot change the scene. A spring, a pending measurement or a viewport
  change still requires a new draw.
- Retain bounded Core Text positions and glyphs per renderer. Clear them
  on binding, face or scale changes. Keep two display surfaces and three
  upload slots. Retained text and visible geometry avoid duplicating a
  whole window texture. The encoder still processes visible work on scroll.
- Index diagrams and images by identity and generation. A late result for
  another folder cannot claim a reused slot. Bound cold history separately
  from active pictures. A zoom change can trigger new drawing work.
- Separate a native key from an input method committing text. Preserve an
  accepted composition followed immediately by another character. Expose
  named controls, editable values and actions through visible accessibility
  targets. The native event tests cannot judge the spoken experience.

The 2× and 1× displays exposed different questions. On the earlier 2× set
the largest measured displacement over 782 Markdown text bands was 0.75
points. In the 1× long page example, identical saved offsets can still place
headings 8–10 points higher in Blood after scrolling 4,800 points. Compare
the repeated table, list and heading spacing on both displays before changing
rounding. Verify both the saved offset and the visible content.

## What the Rust control does

The Rust lab uses a separate worktree. Its preparation script patches a
disposable copy of Rune `6e57ad7`, keeps the locked versions and checks
the result before building. It shares a syntax session only across equal
text and compatible revisions, reuses retired storage only under exclusive
ownership, caches uniform gutter runs and clips long diff lines. Better
height estimates reduce jumps over unvisited headers and folded context.
The patches also address marked input, Shift shortcuts, Markdown widgets,
sidebar geometry and rollback of parked nodes. The Beak changes address
draft safety, long paths, job identity and asynchronous operations.

Stock Rust remains the baseline. The private Rust app includes all lab changes.
The separate review patches for draft safety, narrow panes and Rune rollback
can be evaluated independently of the speed work. Four Rune dependency
assertions reproduced on the clean pin. The app’s passing checks do not close
those upstream issues.

## Experiments left out

| Option | Finding | Decision |
| --- | --- | --- |
| Clone a recovery file and patch changed blocks | A two-order pilot on the 100,000-line file cut writes from about 118 MB to 12 MB. Validating the clone added about 106 MB of reads and increased CPU and peak memory. | Keep the streaming atomic writer. |
| Thin or full link-time optimisation, profile-guided code generation | Some builds retired fewer instructions. Runs varied in CPU and energy. The profile also left many functions uncovered. | Retain the normal release profile on both sides. Retest only with a reproducible training corpus and startup controls. |
| Retain whole window pixels for scrolling | Selection, overlay, caret, clipping and scale changes invalidate different parts of a frame. A full-size backing copy costs memory. | Retain smaller inputs to drawing. Reconsider tiles only after profiling the outstanding source-scroll cost. This was a design decision. |
| Keep every inactive lexer indefinitely | A prototype reduced the 25-tab idle footprint by releasing older sessions, at the cost of more work on a cold return. | Bound old sessions while preserving their settled visible colours where possible. |
| Extract a new general library now | Lexer retention and recovery depend on Beak’s pane identity and draft rules. The native text and accessibility changes fit Blood UI itself. | Keep app policy here. Upstream narrowly tested UI fixes separately if desired. |

## Upstream since the comparison began

The reviewed build pins [Blood 0.0.26](https://github.com/anomalyco/blood/releases/tag/v0.0.26)
in the [workspace](../workspace.blood), [lock](../package.lock), Nix toolchain and
[UI import](../scripts/import-ui.py). Two releases appeared during this run.

1. [0.0.27](https://github.com/anomalyco/blood/releases/tag/v0.0.27) changes
   capability grants, ownership checking and some service requirements.
   The root grant for `watch` and `walk` needs an explicit source in a migration.
   Audit the ownership changes and all native declarations with that compiler.
2. [0.0.28](https://github.com/anomalyco/blood/releases/tag/v0.0.28) adds discrete
   wheel easing and updates accessibility and text behavior. Compare the new
   wheel fields and easing with Beak’s point scaling and momentum handling.
   The [0.0.27 decoder](https://github.com/anomalyco/blood/blob/v0.0.27/pkg/ui/window/core.blood#L628-L639)
   and [0.0.28 decoder](https://github.com/anomalyco/blood/blob/v0.0.28/pkg/ui/window/core.blood#L630-L643)
   both divide the packed deltas by 16. The latter also reads notch and page
   flags. Beak further divides precise movement by the current UI scale.
   The [event pass](../vendor/ui/step.blood) has exhaustive wheel matches.
   Rebase them along with [host translation](../vendor/ui/window/core.blood)
   and rerun gesture, keyboard, accessibility and scroll tests on both scales.

The three-way measurements still use the original 0.0.26 pin. This companion
branch moves the compiler, the 12 locked packages and the UI and VT source
overlay together to 0.0.28. It names Blood as the source for the transitive
watcher grant, keeping its permissions unchanged. The Mac host retains the
splitter role and clears both the alert and input state when resetting. The
scroll decoder carries notch and page flags separately from point precision.
[Tests](../packages/beak/src/wheel_zoom_tests.blood) exercise all three at
multiple scales. The image pressure tests fill the new 1,024-slot Metal table.

Use the [separate two-build protocol](../scripts/comparison/README.md#compare-blood-releases)
to compare the complete versions. The release changes include more than compiler
code generation. The result cannot attribute a delta to the compiler alone.

## Before changing the default

Use the [dedicated Mac procedure](../scripts/comparison/README.md) on an
unlocked physical display with valid Metal timestamps. Check presentation
tails at the intended refresh rate, startup and the long Markdown example.
Then try a real input method, VoiceOver, a disposable network checkout and
the intended terminal workflow. A switch also needs a macOS support choice,
a draft and settings migration rehearsal, a tested rollback and a separate
decision about signing and updates.
