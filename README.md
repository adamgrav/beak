# Beak

A small, native code editor for macOS, built around reading diffs. This branch is Beak written
again from the ground up in [Blood](https://blood-lang.org), with the looks of the first one and the
colours and icons of [Pierre](https://pierre.computer)'s Diffs and Trees. It takes no libraries but Blood's
own and one for syntax colours: the lexers that Rune and Pierre's highlighter use as well, translated
from WebAssembly to Blood. How it compares with the one in Rust is [measured](docs/measurements.md), and
what differs is [listed](docs/differences.md).

![Changes in two files side by side, with a review note under a line](docs/images/changes.png)

- **Read changes.** All of them on one page, side by side or unified, while files change on disk. Stage,
  unstage or discard a file or a few lines, commit, and look through the history.
- **Leave notes for an agent.** Write notes on lines of the diff, then copy them all as one message with
  the files, lines and code.
- **Edit.** Tabs, a split editor, several carets, find and replace in all files, a terminal, and marks for
  what changed. Unsaved text is still there after you quit, or after a crash up to its last second.
- **Write Markdown as it reads.** Tables, checkboxes, pictures and diagrams on one page that you can type
  in, and changes to it shown the same way.

![Two files open next to each other](docs/images/editor.png)

![A Markdown file shown as a page, with a table and a list to tick off](docs/images/markdown.png)

The [manual](docs/manual.md) has all keys and the details, limits included.

There are no language servers, extensions or tools for merge conflicts, and only a dark theme.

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
- `vendor` contains [the UI renderer and terminal support](vendor/README.md) from Blood 0.0.26 with the Beak changes.
- `scripts/icons`: `just icons` copies the icons from Pierre's packages again.
- `scripts/dmg`: `just dmg` builds the disk image. `CODESIGN_IDENTITY` signs it and the app in it.
- `just release` makes the files of a release, and `docs/releases` has the notes for them.
- [Measurements](docs/measurements.md) of startup, memory, scrolling and the rest, next to the Beak in Rust.

See [CONTRIBUTING.md](CONTRIBUTING.md) before you send a change.

## Licence

MIT. Icons taken from Pierre keep their own terms: see `packages/kit/LICENSES.md`.
