# Beak

A small, native code editor for macOS, built around reading diffs. It is written in Rust with
[Rune](https://github.com/anomalyco/rune), and has the colours and icons of
[Pierre](https://pierre.computer)'s Diffs and Trees.

![Changes in two files side by side, with a review note under a line](docs/images/changes.png)

- **Read changes.** One file at a time or all on one page, side by side or unified, while files change on
  disk. Stage, unstage or discard a file or a few lines, commit, and look through the history.
- **Leave notes for an agent.** Write notes on lines of the diff, then copy them all as one message with
  the files, lines and code.
- **Edit.** Tabs, a split editor, several carets, find and replace in all files, a terminal, and marks for
  what changed. Unsaved text is still there after you quit, or after a crash up to its last second.
- **Write Markdown as it reads.** Tables, checkboxes, pictures and diagrams on one page that you can type
  in, and changes to it shown the same way.

![Two files open next to each other](docs/images/editor.png)

![A Markdown file shown as a page, with a table and a list to tick off](docs/images/markdown.png)

The [manual](docs/manual.md) has all keys and the details, limits included.

There are no language servers or extensions, and only a dark theme.

## Installing

Beak needs a Mac with Apple silicon and macOS 14 or later. Download the disk image of the
[latest release](https://github.com/adamgrav/beak/releases/latest), open it, and drag Beak to
Applications. "Install beak Command" in the Beak menu adds the `beak` command, and "Check for Updates" gets
later versions.

### From source

With [Nix](https://nixos.org) and [direnv](https://direnv.net):

```sh
direnv allow
just install
beak .
```

That puts `Beak.app` in `/Applications` and the `beak` command in `/usr/local/bin`; name another
folder with `just install ~/bin`. The app is signed for your own computer only, unless
`CODESIGN_IDENTITY` names a certificate. Without direnv, run `nix develop` first.

## Developing

```sh
just run ~/some/repo
just check
```

The development shell prepares [Rune with Beak's patches](patches/rune/README.md)
at `target/rune`. Reload the shell if the patches change.

- `crates/beak`: the app.
- `crates/repo`: reading Git repositories, and saving files.
- `crates/update-sign`: signs releases for the updater.
- `scripts/icons`: `just icons` copies the icons from Pierre's packages again. File types that Pierre has
  none for are in `crates/beak/src/icons/mod.rs`.
- `scripts/dmg`: `just dmg` builds the disk image. `CODESIGN_IDENTITY` signs it and the app in it.
- `just release` makes the files of a release, `just publish` puts them on GitHub, and `docs/releases` has
  the notes for them.
- [Measurements](docs/measurements.md) of startup, memory and scrolling.

See [CONTRIBUTING.md](CONTRIBUTING.md) before you send a change.

## Licence

MIT. Icons taken from Pierre keep their own terms: see `crates/beak/src/icons/LICENSES.md`.
