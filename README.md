# Beak

A small, native code editor built around reading diffs: every file or every change on the left, the
file or its diff on the right. It is written in Rust with [Rune](https://github.com/anomalyco/rune).
A Tauri app showing only the diffs stays alongside as the reference for how Pierre's own components
look and behave.

- `apps/rune`: Beak itself, using `rune-kit`'s tree, code editor and diff with Pierre's dark colours and icons.
  `just icons` copies the icons from the installed packages; file types Pierre has none for are in
  `src/icons/mod.rs`.
- `apps/tauri`: `@pierre/diffs` and `@pierre/trees` in a Tauri web view.
- `crates/repo`: the Git reader both use, and saving.

## Installing

On an Apple silicon Mac with [Nix](https://nixos.org):

```sh
nix develop -c just install
beak .
```

That puts `Beak.app` in `/Applications` and the `beak` command in `/usr/local/bin`; name another
folder with `just install ~/bin`. The app is signed for your own computer only, unless
`CODESIGN_IDENTITY` names a certificate.

`beak` opens files and folders. A folder in a repository opens the whole repository, in the window
that shows it already if there is one, and otherwise in a new one. A file opens in the window whose
folder it is in, or else in the one used last. The Finder's Open With and the Dock icon do the same.

## Developing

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
| Cmd-T, Cmd-N | New file in a tab; Cmd-S asks where to save it |
| Cmd-Shift-N | New window |
| Cmd-O | Open a file or folder in this window |
| Cmd-Shift-O | Open a folder in a new window |
| Cmd-P | Go to a file by part of its name; `name:12` goes to a line, `@` lists headings |
| Cmd-Shift-P | Any command by its name |
| Ctrl-G | Go to a line |
| Cmd-F, Cmd-G, Cmd-Shift-G | Find in the open file or the diff, next, previous |
| Cmd-Option-F, Cmd-Shift-H | Replace in the open file, in all files |
| Cmd-Shift-E, Cmd-Shift-F, Ctrl-Shift-G | Files, Search, Changes |
| Option-F5, Option-Shift-F5 | Next change in the file, previous |
| Cmd-Shift-V | Show a Markdown file as it reads, or its source |
| Cmd-B | Show or hide the sidebar |
| Cmd-J, Cmd-Shift-J | Show or hide the terminal, open another one |
| Cmd-S, Cmd-Shift-S, Cmd-Option-S | Save the file being edited, under another name, or all of them |
| Cmd-W, Cmd-Shift-W | Close the tab, the window |
| Cmd-Option-T | Close the other tabs |
| Cmd-Shift-T | Open the tab again that was closed last |
| Ctrl-Tab, Ctrl-Shift-Tab | Next tab, previous one |
| F2, or Return in the file tree | Rename |
| Cmd-Delete in the file tree | Move to the Trash |
| Cmd-Option-C, Cmd-Option-Shift-C | Copy the path of the file, or that in the folder |
| Cmd-Option-R | Reveal in the Finder |
| Cmd-\ | Show the file on both sides of a split editor |
| Cmd-1, Cmd-2 | Left side, right side |
| Cmd-D, Cmd-Shift-L | Select the next place with the same text, or all of them |
| Cmd-Option-Up, Cmd-Option-Down, Option-click | Another caret above, below, or where you click |
| Cmd-/ | Comment or uncomment lines |
| Cmd-Plus, Cmd-Minus, Cmd-0 | Show everything larger, smaller, at its usual size |
| Cmd-, | Settings |
| Cmd-Option-O | Show or hide the outline of a Markdown file |
| Cmd-Option-B | Show or hide who last changed the line with the caret |
| Cmd-Enter | Commit, in the message box |
| Cmd-R | Read the files from disk again, keeping unsaved edits |
| Cmd-E | Edit inside the diff |

Right-click a file or folder to rename, duplicate or move it to the Trash, to see it in the Finder or
to copy its path. The command palette does the same for the open file. A new name such as
`src/name.rs` moves it, and unsaved edits come along. Right-click a tab to close it or others, too.

Drag a tab along the row to put it elsewhere, onto the left or right half of the editor to split it,
or out of the window to give it a small one of its own. Another window takes it as well, with its
unsaved text. A file that is open on both sides has the same text in both. There are at most two sides.

A small window has only tabs and belongs to the window they came from. The arrow beside the branch moves
them back. A file is open in one of these windows only, so opening it in another one goes to where it is.
Search, changes and the terminal are in the main window, where their keys lead. Closing that closes its
small windows too, after asking once about all that is not saved. "Duplicate Window" makes a second full
one.

One click on a file previews it; a double click, or typing in it, keeps its tab. In the diff,
double-click a line on the new side to edit it there. Unsaved text is the same in both places.

Right-click in the file tree to make a new file there; a name such as `sub/name.txt` makes the folder
too. Files from outside the open folder can be edited as well, but Search, Changes and Cmd-P leave
them out.

- Saving replaces a file whole or not at all, keeps its permissions, and asks before overwriting a
  version that changed on disk since it was loaded.
- Symlinks, binary files and files that mix line endings can't be edited: saving would damage them.
- A folder outside Git opens too, without its changes, up to its first 20,000 files.
- The file tree and the search leave out what Git ignores. The search also skips symlinks and
  files that aren't UTF-8 text, looks through unsaved text, and stops at 10,000 matches.
- Inside the diff only one line at a time is a text field (`DiffState::start_edit` in Rune), so a
  selection can't span lines. Whole files have no such limit.
- Syntax colours stop after the first 128 KiB of a file, a limit in Rune.

## Terminal

The panel below the editor runs your login shell in the open folder, on the terminal of
[Alacritty](https://github.com/alacritty/alacritty). Drag its top edge to resize it. Cmd-K clears it,
Cmd-W hides it while it has the keyboard, and Shift selects text in programs that use the mouse.

- Hidden terminals keep running, also when the window changes to another folder.
- Closing a window ends its terminals without asking, whatever runs in them.
- It scrolls back 10,000 lines. Links can't be clicked, and there is no search.

## Replacing

In the open file, Enter in the replace field replaces the match and goes on to the next, and
Cmd-Enter replaces them all, as one step for Cmd-Z. In all files, each result shows what would
become of it; replace one, a file's, or with Cmd-Enter all.

- Only the listed results are replaced. If a file changed since, what no longer matches is skipped.
- Files are saved right away, except those with unsaved edits, which stay unsaved. Undo in the
  sidebar takes the last replacing back, but not in files that changed since.
- With a regular expression, `$1`, `${name}` and `$&` stand for what matched, `\n` and `\t` for a
  line break and a tab, and `$$` and `\\` for the signs themselves.
- Replacing in 3,000 files takes several seconds, as each is flushed to disk.

## Opening screen

A window without a folder lists the folders that were open before, with their branch, the commits to
push and the number of changes. The pin at the end of a line keeps a folder at the top. Type to
find one: repositories that lie beside those you opened are found as well, and so is any path, such
as `~/notes`. Return opens it, and Cmd-Return opens it in a new window.

The list is in `~/Library/Application Support/Beak/folders`.

## Settings

Cmd-, opens `~/.config/beak/settings.json`, which takes effect when it is saved:

```json
{
  "font": "JetBrains Mono",
  "size": 13,
  "tabWidth": 4
}
```

`font` and `size` are for code and the terminal; an empty `font` is the usual one. `tabWidth` is how
many spaces Tab inserts in a file that doesn't show its own indentation. Tab characters always look
four wide, a limit in Rune.

## Review notes

In Changes, press the + that shows beside the line numbers, or drag over the numbers first for several
lines, and write what should change (⌥⌘N does the same for the selected lines). It works in a commit, too.
"Copy Notes" in the sidebar, or ⇧⌥⌘N, copies all notes as one message with the file, the lines and
their code, to paste to a coding agent or a colleague.

- A note follows its lines as the file changes. When they are edited or gone, it is marked as outdated.
- Copied notes stay, marked as such, until you remove them. The next copy has only the new ones.
- They are kept in `~/Library/Application Support/Beak/notes`, not in the repository.
- Markdown shown as a page has no line numbers: switch to its source to add a note.

## Quitting

Quitting asks nothing: the next start brings back the windows, their tabs, how far they were scrolled
and what was not saved, which also outlasts a crash, but for the last second. Closing a tab or window
does ask, as that is for good. Terminals don't come back.

- This is kept in `~/Library/Application Support/Beak/windows`, unsaved text included, readable only
  by you.
- If a file changed on disk meanwhile, saving asks which text to keep.

## Markdown

A Markdown file opens as a page that reads as it would elsewhere. Click in it to edit it there, and
press Escape to only read. Cmd-Shift-V goes to its source and back.

The page hides marks like `**` until the caret is at them, and changes nothing you don't type. Lines
within a paragraph are joined, so Return starts a new paragraph, or goes on with a list or quote,
and Shift-Return breaks the line. Tab moves a list item in. Click a checkbox to tick it, and a link
to follow it to a file, line or heading in the folder, or to the browser.

Click a cell of a table to edit it. Tab and Return go on to the next cell and the row below, and make
a row at the end. The bars beside a table add a column or row; right-click a cell to move, align or
delete one. Only the cells that you change are written differently.

Images, Mermaid diagrams and HTML are drawn, and show their source while the caret is in it. So do
lists, quotes and paragraphs that contain them or a table. In a file too long for typing to keep up
they always show it. Click an image to see it large. Code blocks have a button that copies them; in
a long file, only those near the caret do.

The button left of Source and Page lists the headings beside the text, if there is room. Click one to go
there; the one that the caret is under stands out. Or type `@` and part of a heading after Cmd-P.

There are pages to try in [examples/markdown](examples/markdown).

- Pictures from the web are not fetched, as that would tell their server that the file was opened:
  their description shows instead. Those in the folder can be PNG, JPEG, GIF, WebP or SVG.
- Rune leaves HTML out. The tags that READMEs tend to use are read as Markdown; others are dropped,
  and so is centring.

## Source control

Changes on disk show by themselves, with unsaved edits kept. The buttons on a file, folder or group
stage, unstage or discard it. Click a commit to see what it changed, and again to go back.

"File History", in the menu of a file or its tab and in the palette, lists only the commits that changed
that file, also from before it was renamed. Each shows what it did to that file, and a button shows the
rest of the commit. The cross beside the title goes back to all commits.

"Show or Hide Blame" adds a line below the open file with who last changed the line with the caret, when,
and in which commit. Click the commit to see it.

Click the branch at the top to switch to another one or to make one, by typing its name. Changes that
are not committed come along; if they are in the way, nothing happens and Beak says which files.

Pictures (PNG, JPEG, GIF and WebP) show before and after next to each other, both at the same scale.
Press one to enlarge it.

Until the last commit is pushed, "Amend the last commit" puts its message in the field: what is staged
then goes into that commit, and with nothing staged only the message changes.

Point at a run of changed lines to stage, unstage or discard only that. This needs the file to be
saved, and one that is new or deleted only goes as a whole.

In an open file, bars beside the line numbers mark what differs from what is staged, or else committed:
green for new lines, blue for changed ones, and a red dot below which lines are gone. Click one to see
what was there and to put it back, which can be undone. A Markdown file shows them in its source.

Page, at the top right, shows changed Markdown files as they read, with the words, table cells and
checkboxes that changed marked. Source shows their lines again.

- Pages are only to read: the button in a file's header opens it to edit. Finding skips them. Images,
  diagrams and HTML that changed show whole, the old above the new.
- The diff lists staged changes first. They can't be edited there: a double click opens the file.
- Finding looks through the lines on show: not in folds and collapsed files, and up to 10,000
  matches. A match in a long line may be past the edge, as the diff can't be scrolled to it.
- With nothing staged, Commit All stages every change shown and commits it. It asks first about
  unsaved edits to those files, and refuses while a file has conflicts.
- Discarding asks first. Untracked files go to the Trash; changes to tracked files are lost.
- Beak uses the Git and the environment of your login shell, also when opened from the Dock.
- Git runs the repository's hooks, and what it says when a commit fails is shown.

The buttons beside Commits, and the Git menu, fetch, pull and push. They count the commits to pull,
as of the last fetch, and to push. A branch that is on no remote yet can be published, to `origin` if
there is one.

- Pulling only moves the branch forward. If both sides have new commits, it changes nothing: merge or
  rebase in the terminal. Nothing is ever force-pushed.
- Git can't ask for a password here. Keys and tokens have to come from an SSH agent, the keychain or
  a credential helper; connect to a new SSH host once in the terminal.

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
- The table is from when Rune opened on the diff. It now opens on the files, in about 130 ms for both
  repositories, and reads the changes in the background. On the large one, showing the diff for the
  first time takes one frame of about 560 ms, and a change on disk one of about 65 ms.
- That slow first diff is mostly `DiffState` measuring the length of every
  line before it is drawn. Loading full texts only when needed might avoid it; untested.

## Licence

MIT. Icons taken from Pierre keep their own terms: see `apps/rune/src/icons/LICENSES.md`.
