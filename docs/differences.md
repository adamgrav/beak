# Comparing Beak Blood with Rust 0.1.11

The reference is the Rust app at `e6afd7f`. The two builds can run side by side.
This is a development branch. The version in the Blood release configuration belongs
to its own channel. It does not identify a Rust release.

The **private review** build uses a third profile under
`~/Library/Application Support/Beak Review/Blood` and settings in
`~/.config/beak-review/blood/settings.json`. Its Rust companion uses
`Beak Review/Rust` and `beak-review/rust`. Neither review build installs
the command or applies updates. An absolute `XDG_CONFIG_HOME` replaces
`~/.config`. The usual development and release paths are listed below.

See [the parity ledger](parity-0.1.11.md) for per-change evidence and
[the architecture review](architecture-0.1.11.md) for the decisions behind it.

## What to try

See the [manual](manual.md) for keys and limits.

- Open one changed file in a tab and then all changes on one page. Switch between
  unified and split views, scroll sideways, open folded context and select lines to
  stage. Look for rounded highlights on changed words.
- Mark a file reviewed. Leave a note on a line and follow it through a refresh.
  The terminal only accepts notes for an eligible program in the same worktree.
- Switch worktrees, return to a draft and resolve a merge. Check the prompts before
  staging a file with unresolved markers, discarding changes or aborting.
- Open a Markdown table, edit a cell, move the pointer over a diagram and inspect a
  picture. The viewer supports pinch zoom, panning and momentum.
- Use the accessibility inspector on a diff. The file controls, context expanders
  and line actions have individual names and targets. Diagrams expose a description.

## Differences to keep in mind

- Blood 0.0.29 requires macOS 15 on Apple silicon. The reference app supports
  macOS 14. Building the Blood branch uses the Apple Swift toolchain for CryptoKit.
- The regular Blood app is called **Beak Blood**. Its command is `beak-blood`, its settings live
  in `~/.config/beak-blood` and its saved windows, drafts and review state live
  under `~/Library/Application Support/Beak Blood`. It does not import Rust's
  unsaved state or use Rust's update channel. Both apps can edit the same files on
  disk. Use a disposable checkout for comparisons.
- Beak Blood uses the [Blood UI and terminal packages](../vendor/README.md).
  Core Text shapes the letters. Differences in rasterization, selection geometry
  and fallback fonts can show up under magnification. Accessibility actions can be
  inspected programmatically. Spoken order and pronunciation still need a user
  pass with VoiceOver.
- The Blood SVG reader displays static SVG and compressed SVG. It can show styled
  text inside `textPath` and plain text inside `foreignObject`. It does not bend
  text around a curve, run scripts or lay out arbitrary HTML. Some filter primitives
  and animation are unsupported. It limits work on cyclic or deeply nested pictures.
- A dirty buffer, an edited note or a changed file waiting on a Git operation can
  cause a retry or refusal where the release app would continue. Keep the saved
  draft and recheck the file before trying again.

## Earlier measurements

The [December 25 measurements](measurements.md) compare earlier builds based on
Rust 0.1.2 and Blood 0.0.23. They describe a different editor, compiler, UI toolkit
and display setup. Use them only to interpret that earlier experiment.
