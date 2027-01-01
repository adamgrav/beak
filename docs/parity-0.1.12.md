# Beak Blood RC1 and Rust 0.1.12

> Historical notes from the rewrite. For the current app, see the [Beak manual](manual.md).

RC1 is a private candidate for a side-by-side trial. The reference is
[Rust 0.1.12 at `dfdc258`](https://github.com/adamgrav/beak/releases/tag/v0.1.12).
Keep the original app and its profile. If you plan to copy a profile, read the
[trial and rollback instructions](rc1.md) **before opening RC1**.

## How to read the evidence

This review continues the [0.1.11 ledger](parity-0.1.11.md). It covers all
19 Rust commits from `e6afd7f8` through the 0.1.12 tag, including changes to
the toolkit, documentation and release controls. The app-wide review follows
the table. The [regression index](parity-checks.md) maps **130** added
application and library tests, **31** tests added inside Rune patches and
**21** existing tests with changed bodies to their Blood counterparts.
It separates user-visible behavior from differences in data structures and
toolkit internals. Shared test links do not count as separate executions.

The [command comparison](../scripts/compare-commands.py) matches **81**
commands in order, **58** shortcuts and **14** actions tied to a control or
window. The native menu tests check shifted letters too. Some commands are
intentionally unavailable in a private build.

The checks establish specific behaviors on synthetic projects. They cannot
establish identical rendering, document compatibility or every sequence of
input. The [differences](differences.md) include hardware and OS support,
private profiles, stricter checks before destructive changes, and limits
of the static SVG reader.

## Changes since 0.1.11

| Rust commit | Area | Behavior in RC1 | Checks |
|---|---|---|---|
| [`fa3e77e`](https://github.com/adamgrav/beak/commit/fa3e77e515bb9ec3648a90fad2016b01a94bd924) | Editing, Git and windows | Preserve split selections and scroll positions, share draft history, reuse colors and gutter work, match staged and unstaged tabs, carry unsaved text between windows, and track which job a prompt covers. | [split drafts](../packages/beak/src/split_drafts_tests.blood) · [mirror undo](../packages/beak/src/mirror_undo_tests.blood) · [diff tab](../packages/beak/src/diff_tab_tests.blood) · [diff edit compare](../packages/beak/src/diff_edit_compare_tests.blood) · [roll tabs](../packages/beak/src/roll_tabs_tests.blood) · [busy](../packages/beak/src/busy_tests.blood) |
| [`5331108`](https://github.com/adamgrav/beak/commit/5331108e9950fb8fa17261aee100523014afba91) | Rune patches | Blood has its own model for each of the seven patch areas. The [Rune index](parity-checks.md#rune-patches) identifies the cases with toolkit-specific APIs. Test row heights, widths, selections, composition and simultaneous edits independently. | [fit again](../packages/diffview/src/fit_again_tests.blood) · [editing](../packages/diffview/src/editing_tests.blood) · [sequence](../packages/editor/src/sequence_tests.blood) · [session](../packages/highlights/src/session_tests.blood) · [commands](../packages/beak/src/commands_tests.blood) |
| [`49aba65`](https://github.com/adamgrav/beak/commit/49aba65be7c8ba622a856fb7bb554be782dff409) | New files and discard | Complete and sync the contents before publishing a new name. Refuse a whole discard when a selected path cannot be checked. | [text file](../packages/repo/src/text_file_tests.blood) · [snapshot](../packages/repo/src/snapshot_tests.blood) · [git](../packages/repo/src/git_tests.blood) |
| [`3c314ab`](https://github.com/adamgrav/beak/commit/3c314abd553596bd29bbd5a2f58128dcb0fa5b9c) | Late edits and line endings | Verify both owners and the outgoing draft again when accepting a transfer. Recover a literal carriage return and the line ending preference even in a draft with no line breaks. | [roll tabs](../packages/beak/src/roll_tabs_tests.blood) · [twins](../packages/beak/src/twins_tests.blood) · [draft recovery](../packages/beak/src/draft_recovery_tests.blood) · [kept](../packages/repo/src/kept_tests.blood) |
| [`5f82c5a`](https://github.com/adamgrav/beak/commit/5f82c5adf191ab606fda1c22dea1ce0d17b0ca0c) | Review notes | Match the terminal’s starting folder and foreground process before pasting. A prompt or another worktree cannot receive a review. | [send](../packages/terminal/src/send_tests.blood) · [shells](../packages/terminal/src/shells_tests.blood) · [notes sent](../packages/beak/src/notes_sent_tests.blood) |
| [`51222a3`](https://github.com/adamgrav/beak/commit/51222a3a479e5c52bdfc83181b61fb7ad20409bb) | Moves and zoom | Keep history and note drafts attached through file and folder moves. Reserve room for the editor and its controls in a narrow, zoomed window. | [history tabs](../packages/beak/src/history_tabs_tests.blood) · [review index](../packages/beak/src/review_index_tests.blood) · [simulate layout](../packages/beak/src/simulate_layout_tests.blood) · [room](../packages/beak/src/room_tests.blood) |
| [`d6c8281`](https://github.com/adamgrav/beak/commit/d6c8281cf7ee7e0b79f48a881f2ab7eafbbbe791) | Markdown changes | Use the latest draft or just-saved version through a scan, count deletions, and bound the allocation for matching large blocks. | [page fold](../packages/beak/src/page_fold_tests.blood) · [changed page](../packages/markdown/src/changed_page_tests.blood) · [changed runs](../packages/markdown/src/changed_runs_tests.blood) |
| [`897a0e9`](https://github.com/adamgrav/beak/commit/897a0e9b62c104a3886a6b3abc7b8819e17f52ce) | Staging and conflicts | Re-read the selected index entries before unstaging or discarding. Exercise both sides of deleted conflicts, including a stale answer. | [git](../packages/repo/src/git_tests.blood) · [merge](../packages/repo/src/merge_tests.blood) · [simulate conflicts](../packages/beak/src/simulate_conflicts_tests.blood) |
| [`834f728`](https://github.com/adamgrav/beak/commit/834f72863e2aeaa9d40cf5fc6dc7dce48e91199e) | Copy and Duplicate | Reproduce read-only subfolders after the contents succeed. Roll back a partial copy and retain names already present at the destination. | [relocate more](../packages/repo/src/relocate_more_tests.blood) · [path collision](../packages/repo/src/path_collision_tests.blood) · [relocate](../packages/repo/src/relocate_tests.blood) |
| [`0c9f771`](https://github.com/adamgrav/beak/commit/0c9f771d3795829139cc52df9287ddeabf1dcfe8) | Outline | Cache headings by buffer and edit revision. An earlier list can remain visible during a refresh without retaining the whole source text. | [headings list](../packages/beak/src/headings_list_tests.blood) · [headings](../packages/markdown/src/headings_tests.blood) |
| [`0086076`](https://github.com/adamgrav/beak/commit/0086076bba9b6d389c620891f68e5fd5fcd1e73e) | Release preparation | Update the [manual](manual.md) and [profile guide](rc1.md) for private use. The earlier Rust memory figures refer to its own release workload. | [commands](../packages/beak/src/commands_tests.blood) · [settings parity](../packages/repo/src/settings_parity_tests.blood) |
| [`d98d22b`](https://github.com/adamgrav/beak/commit/d98d22b30d8f8f5c0f680488f3488737a8bae510) | Sidebar | Recover the stored preference when a drag returns to the constrained edge. Verify the range and the keyboard-accessible splitter too. | [room](../packages/beak/src/room_tests.blood) · [simulate layout](../packages/beak/src/simulate_layout_tests.blood) |
| [`b2fd58b`](https://github.com/adamgrav/beak/commit/b2fd58bfa6db1676398f19e4e4c12c3c3fbdcd14) | Replace All and Save As | Retain literal CRs across replacements. An alternate spelling of the source file still requires the original-content check. | [shared find](../packages/beak/src/shared_find_tests.blood) · [replace](../packages/repo/src/replace_tests.blood) · [save as](../packages/beak/src/save_as_tests.blood) |
| [`90ee9cd`](https://github.com/adamgrav/beak/commit/90ee9cdaa70c1c971e331506ae2175c0cc35833c) | Folders and merge abort | Refuse to discard unknown directory contents. Unrelated untracked paths can remain in place on abort. | [git](../packages/repo/src/git_tests.blood) · [op](../packages/repo/src/op_tests.blood) |
| [`911a7ef`](https://github.com/adamgrav/beak/commit/911a7ef74f46f5956e0e1d690e52dbcb4f7a9240) | Late replies | Invalidate consent for a replacement terminal job before quitting or restarting. Reject late tab responses when either owner changed. | [pill](../packages/beak/src/pill_tests.blood) · [roll tabs](../packages/beak/src/roll_tabs_tests.blood) · [twins](../packages/beak/src/twins_tests.blood) |
| [`03bc1a9`](https://github.com/adamgrav/beak/commit/03bc1a9992824381b3e81217d6871e45db40bcb9) | Discarded moves | Discard old path hints so a new file with the former destination name gets its own history. | [choice stale](../packages/beak/src/choice_stale_tests.blood) · [history tabs](../packages/beak/src/history_tabs_tests.blood) |
| [`7fd1cd2`](https://github.com/adamgrav/beak/commit/7fd1cd2ada3c50f15e285138133e3c1dd61a0751) | Offscreen Markdown | Use hunk information for large unseen pages. Include hard breaks, folds and actual header spacing. Retain the reader’s place as estimates settle. | [changed page](../packages/markdown/src/changed_page_tests.blood) · [page fold](../packages/beak/src/page_fold_tests.blood) · [fit again](../packages/diffview/src/fit_again_tests.blood) |
| [`99f3ef0`](https://github.com/adamgrav/beak/commit/99f3ef0df23bbb0e4b3f6e5c44293c589896d898) | Review documentation | Explain when a note follows an in-window move and how revisions affect the target. See the [manual](manual.md). | [review index](../packages/beak/src/review_index_tests.blood) · [note anchors](../packages/repo/src/note_anchors_tests.blood) |
| [`dfdc258`](https://github.com/adamgrav/beak/commit/dfdc258e01331e7338a3bb88bc9b969438ca1c4e) | Rust release | Keep the tag frozen. RC1 uses a separate identity and profile. It has no command installer or automatic updates. | [commands](../packages/beak/src/commands_tests.blood) · [settings](../packages/repo/src/settings_tests.blood) |

## App-wide checks

The [earlier ledger](parity-0.1.11.md#cross-cutting-behavior-and-gaps-in-the-earlier-port)
has more background on these features. The linked suites below are in the
current tree.

| Area | Scope | Checks |
|---|---|---|
| Opening, restoration and settings | Launch with several roots, restore placement and zoom, filter missing entries and keep user settings isolated. Follow the [RC1 guide](rc1.md) for separate profile paths. | [placement](../packages/beak/src/placement_tests.blood) · [start parity](../packages/beak/src/start_parity_tests.blood) · [settings live](../packages/beak/src/settings_live_tests.blood) · [parity](../packages/repo/src/parity_tests.blood) · [transfer](../packages/repo/src/transfer_tests.blood) |
| Files, projects and worktrees | Test ignore rules and changes while watching, directory operations, undo of file moves, tab ownership and drafts when switching worktrees. | [list](../packages/repo/src/list_tests.blood) · [worker](../packages/repo/src/worker_tests.blood) · [sidebar undo](../packages/beak/src/sidebar_undo_tests.blood) · [simulate worktrees](../packages/beak/src/simulate_worktrees_tests.blood) · [keeping](../packages/beak/src/keeping_tests.blood) |
| Editing and navigation | Repeat edits, selections, Undo and Redo on both sides. Check independent strings, Unicode boundaries, search across dirty buffers, huge lines, active results, gutters and file blame. | [sequence](../packages/editor/src/sequence_tests.blood) · [text storage](../packages/editor/src/text_storage_tests.blood) · [shared find](../packages/beak/src/shared_find_tests.blood) · [local undo](../packages/beak/src/local_undo_tests.blood) · [blame span](../packages/beak/src/blame_span_tests.blood) |
| Git history and review | Check log navigation, compare, source control, lane and hunk actions, notes, merge, abort, review flags and stale replies. Check the user’s own hooks and remotes separately in a disposable clone. | [compare keep](../packages/beak/src/compare_keep_tests.blood) · [history tabs](../packages/beak/src/history_tabs_tests.blood) · [replay](../packages/repo/src/replay_tests.blood) · [op](../packages/repo/src/op_tests.blood) · [reviewed](../packages/repo/src/reviewed_tests.blood) · [shell](../packages/repo/src/shell_tests.blood) |
| Reading and pictures | Check tables, checkboxes, images, diagrams, SVG and zoom. See the [SVG limits](differences.md#differences-to-keep-in-mind) for rendering gaps. | [cell hit](../packages/markdown/src/cell_hit_tests.blood) · [live draw](../packages/markdown/src/live_draw_tests.blood) · [picture turn](../packages/beak/src/picture_turn_tests.blood) · [diagram hover](../packages/beak/src/diagram_hover_tests.blood) · [svg](../packages/vector/src/svg_tests.blood) |
| Terminal | Exercise PTY startup, foreground jobs, streams, marks, selection, links, paste, resize and delayed exit. The [agent session](../scripts/comparison/agent.py) uses a local foreground process with a scripted conversation and a real PTY. | [shells](../packages/terminal/src/shells_tests.blood) · [stream sequences](../packages/terminal/src/stream_sequences_tests.blood) · [selection](../packages/terminal/src/selection_tests.blood) · [send](../packages/terminal/src/send_tests.blood) |
| Keyboard, menus and focus | Compare command ordering, shortcuts and owner actions from the source. Check key handling across menus, composition, search, popups and terminal modes. | [commands](../packages/beak/src/commands_tests.blood) · [world keys](../packages/beak/src/world_keys_tests.blood) · [field preedit](../packages/beak/src/field_preedit_tests.blood) · [shifted](../packages/terminal/src/shifted_tests.blood) |
| Accessibility, scrolling and zoom | Check semantic roles, labels, splitter ranges, focus and wheel distances. Exercise [native list updates](../scripts/a11y-order.m) with additions, removals, repeated ids and reorderings. VoiceOver speech and physical gesture feel remain manual checks. | [tab ax](../packages/beak/src/tab_ax_tests.blood) · [fields ax](../packages/beak/src/fields_ax_tests.blood) · [tree ax](../packages/widgets/src/tree_ax_tests.blood) · [paint ax](../packages/editor/src/paint_ax_tests.blood) · [controls](../packages/diffview/src/controls_tests.blood) · [term ax](../packages/terminal/src/term_ax_tests.blood) · [wheel zoom](../packages/beak/src/wheel_zoom_tests.blood) |
| Profiles and updates | [Import checks](../scripts/test_rc1_profile.py) use disposable files. Check the ordinary app’s update logic in isolation. RC1 cannot take over an installed version or its update channel. | [atomic state](../packages/repo/src/atomic_state_tests.blood) · [update](../packages/repo/src/update_tests.blood) · [updated](../packages/repo/src/updated_tests.blood) · [sign](../packages/update-sign/src/sign_tests.blood) |

## What to verify before replacing Rust

1. **Actual files and recovery.** Start in a disposable project. Check drafts,
   worktree switches, a split undo, a tab transfer, a conflicting save and
   restoration after a forced quit. Check any network volume you rely on.
   A completed checkpoint establishes a recovery point. A power cut or a
   second writer racing a file operation can still lose later changes.
2. **Your Mac.** Compare native scrolling and momentum, horizontal movement,
   zoom, font coverage, selection, text input and accessibility. Try an
   input method with candidates in source, a diff, a note and the terminal.
   Inspect the spoken order, focus changes and actions with VoiceOver.
3. **Your environment.** Check repository settings, Git hooks, worktrees,
   a test remote and the actual terminal program used for coding. Review
   a pasted note before pressing Return. Check the recipient and whether
   a newly started job prompts again on close.
4. **Distribution.** The current target is Apple silicon on macOS 15 or
   later. Rust supports macOS 14. Decide that compatibility boundary,
   signing, distribution, updates and migration policy separately. RC1 is
   ad hoc signed for local use.

## Reproducing the checks

Use the Blood worktree and a separate checkout of the exact Rust release.
Pass the path to the Rust tree to the comparison command. The UI script
needs a local checkout of the Blood source at the version pinned in this
branch. Run these commands in the development shell.

```sh
just check
just simulate
python3 -B scripts/compare-commands.py "$rust_release"
python3 -B scripts/check-ui.py "$blood_source"
(cd scripts && python3 -B -m unittest test_rc1_profile)
(cd scripts/comparison && python3 -B -m unittest discover)
```

See the [overlay notes](../vendor/README.md) for expectations that differ
from upstream, the [architecture review](architecture-0.1.12.md) for the
current design, and the [benchmark instructions](../scripts/comparison/README.md)
for workload definitions and measurement limits.
