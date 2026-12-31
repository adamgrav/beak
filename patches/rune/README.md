# Rune in Beak

The [flake](../../flake.nix) pins [Rune](https://github.com/anomalyco/rune/tree/6e57ad774e94b3409cd24ba138678b43e7e9ff5a)
and applies these patches in order with no fuzz. Rune's [MIT licence](LICENSE)
also ships in the app. Beak builds from the same sources for development,
tests, simulations and releases.

Entering `nix develop` or loading direnv links `target/rune` to the patched
sources in the Nix store. This leaves Cargo's checkouts alone. Each set of
sources gets its own Cargo build directory because files in the Nix store
have fixed timestamps. After changing a patch, add any new files to Git
and reload the development shell. `just check` checks that the shell still
matches the checkout. Use `cargo fmt` for Beak. `cargo fmt --all` also tries
to format the read-only copy of Rune.

- [editor.patch](editor.patch) reuses the storage of unreferenced syntax
  frames, bounds the spare and reuses line metrics after a verified edit on
  a single line. It groups gutter numbers that share a pixel grid. In a split,
  the active editor can pass Undo, Redo and a matching lexer session directly
  to the other pane. Each pane keeps its own selection and scroll position.
- [rollback.patch](rollback.patch) preserves parked nodes when an element
  tree grows past a word boundary and the changes are rolled back.
- [menu.patch](menu.patch) represents shifted letters in uppercase for AppKit
  so that ⇧⌘E and ⌘E invoke their own commands.
- [diff.patch](diff.patch) lets Beak supply heights for unvisited rows,
  including file headers, folds and Markdown pages. It measures code widths
  once per pass, follows composition during resize and clips long lines to
  the visible part when panning.
- [widgets.patch](widgets.patch) keeps line widgets such as Markdown Copy
  buttons anchored as text is replaced.
- [sidebar.patch](sidebar.patch) makes the splitter start from its visible
  width after a resize or zoom. Cancelling a drag or bringing the splitter
  back to its starting point restores the preferred width.
- [input.patch](input.patch) distinguishes committing text from cancelling
  composition. It clears stale replacement ranges, keeps a character that
  follows a commit in the same event, and leaves deletion and Tab with the
  input method while it owns the text.

## Testing Rune

Run Beak's `just check` and `just simulate` in the project root. To exercise
the affected Rune libraries separately, use a writable copy in the same shell.

```sh
work=$(mktemp -d)
cp -R "$BEAK_RUNE/." "$work/"
chmod -R u+w "$work"
cd "$work"
unset CARGO_BUILD_BUILD_DIR
cargo test --locked --lib -p rune-window --features macos macos::ime
cargo test --locked --lib -p rune-shell key_equivalent
cargo test --locked --lib -p rune-edit
cargo test --locked --lib -p rune-el --features text-edit -- --test-threads=1
for part in code_editor:: diff:: shell::pane::; do
    cargo test --locked --lib -p rune-kit-core --features code-editor,shell-layout "$part" -- --test-threads=1
done
cargo test --locked --lib -p rune-runtime -- --test-threads=1
cargo test --locked --lib -p rune-runtime-paint -- --test-threads=1
```

Four assertions failed on the test Mac with both the original and the patched
revision. The first concerns decorations after revealing a secure editor,
the second a cached layout for wrapped text. The last two set up parent links
in slots with no live nodes and fail in `mark_topo_synced` before checking
the paint cache. The patches leave all four tests enabled.

- `code_editor_decorations_shift_across_ime_preedit_and_clear_when_masked_secure`
- `carried_wrapped_perform_layout_skips_lay_out_text_and_rejects_mismatches`
- `patch_cur_topo_handles_parked_unparked_removed_inserted_and_unsynced`
- `sync_cur_topo_patches_across_two_frame_swap_and_falls_back`
