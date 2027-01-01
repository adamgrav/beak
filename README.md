# Beak

A native code editor for macOS, built around reading diffs. This branch is a rewrite of
Beak in [Blood](https://blood-lang.org), with the colours and icons of
[Pierre](https://pierre.computer)'s Diffs and Trees. The reference release is Rust 0.1.12.
The [manual](docs/manual.md) covers the controls. The [parity ledger](docs/parity-0.1.12.md)
connects each of the 19 changes since 0.1.11 to its checks and [remaining differences](docs/differences.md).

For a private trial, follow the [RC1 guide](docs/rc1.md). It covers the separate profile,
optional import before first launch and how to return to Rust. See also the
[benchmark instructions](scripts/comparison/README.md) and [architecture review](docs/architecture-0.1.12.md).

![Changes in two files side by side, with a review note under a line](docs/images/changes.png)

- **Read changes.** Compare one file or all changes, side by side or unified. Stage, unstage or
  discard individual lines. Mark a file reviewed and jump to the next one.
- **Work with Git.** Switch worktrees, compare branches, resolve conflicts, commit and read history.
- **Leave notes for an agent.** Write notes on diff lines. Copy them as one message with the files,
  lines and code, or send them to a supported agent in the terminal.
- **Edit.** Use tabs, split panes, multiple carets, project search and replace, change marks and a
  terminal. Beak keeps drafts when you quit and writes recovery snapshots while you work.
- **Write Markdown as it reads.** Tables, checkboxes, pictures and diagrams on one page that you can type
  in, and changes to it shown the same way.

![Two files open next to each other](docs/images/editor.png)

![A Markdown file shown as a page, with a table and a list to tick off](docs/images/markdown.png)

Beak has a dark theme. There are no language servers or extensions.

The editor, diffs, Markdown, diagrams, SVG and Git integration are written in Blood. Syntax
colours use lexers translated from WebAssembly to Blood. The app uses the system Git, Apple
frameworks and the [Blood UI and terminal packages](vendor/README.md).

## Private comparison

This companion branch uses [Blood 0.0.30](https://github.com/anomalyco/blood/releases/tag/v0.0.30).
The previous builds used 0.0.26 at `278f308`, 0.0.28 at `7d82f9c` and 0.0.29 at
`ecb6543`. Review builds share the private
Blood profile. For an independent trial, use one at a time in a separate test account or
temporary home. The [toolchain comparison](scripts/comparison/README.md#compare-blood-releases)
uses its own isolated homes and the same driver for both releases.

Run `nix develop --command just review` to build `target/review/Beak Blood.app`
with the local review entry point.
For another copy, pass a fresh folder to `just review`. The app is signed for this Mac only.
It stays in that folder and cannot install the terminal command or check for updates.

The app keeps its windows, drafts and recent folders under
`~/Library/Application Support/Beak Review/Blood`. It ignores `BEAK_STATE` and uses
`~/.config/beak-review/blood/settings.json` for settings. An absolute `XDG_CONFIG_HOME`
replaces `~/.config`. Files you open, Git operations and the terminal work as usual.
For side-by-side testing use separate copies of the same repository.

## Installing

It needs a Mac with Apple silicon and macOS 15 or later, and has to be built from source. It is called
"Beak Blood" and keeps its windows, settings and unsaved text apart from those of the Beak in Rust, so both
can be installed.

With [Nix](https://nixos.org) and [direnv](https://direnv.net):

```sh
direnv allow
just install
beak-blood .
```

That puts `Beak Blood.app` in `/Applications` and the `beak-blood` command in `/usr/local/bin`; name another
folder with `just install ~/bin`. The app is signed for your own computer only, unless
`CODESIGN_IDENTITY` names a certificate. Without direnv, run `nix develop` first.

## Developing

Use the Apple developer tools with Swift. We tested with Swift 6.4.4.
The recipes below build a small adapter for Apple CryptoKit. Before calling
`blood` directly on a fresh checkout, run `just platform`. Only the release
tool links the signing functions. No key is required to build or test Beak.

```sh
just run ~/some/repo
just check
```

- `packages/beak`: the app. `just simulate` uses it at random and checks that no text is lost.
- `packages/repo`: Git repositories, files, search, settings, windows that are kept, and updates.
- `packages/diffs`, `packages/diffview`: finding what differs, and showing it.
- `packages/editor`: the text editor. `packages/highlights`: its syntax colours.
- `packages/markdown`: Markdown as a page to type in, `packages/vector`: SVG files, `packages/diagrams`: Mermaid.
- `packages/terminal`: the terminal and the shells in it.
- `packages/kit`, `packages/widgets`, `packages/mac`: fonts and icons, lists and trees, and what only macOS has.
- `packages/update-sign`: signs releases for the updater.
- `vendor` contains [the UI renderer and terminal support](vendor/README.md) from Blood 0.0.30 with the Beak changes.
- `scripts/icons`: `just icons` copies the icons from Pierre's packages again.
- `scripts/dmg`: `just dmg` builds the disk image. `CODESIGN_IDENTITY` signs it and the app in it.
- `just release` makes the files of a release, and `docs/releases` has the notes for them.
- [Measurements](docs/measurements.md) of startup, memory, scrolling and the rest, next to the Beak in Rust.

See [CONTRIBUTING.md](CONTRIBUTING.md) before you send a change.

## Licence

MIT. Icons taken from Pierre keep their own terms: see `packages/kit/LICENSES.md`.
