# Beak manual

This manual describes Beak Blood. The paths, command and update instructions below apply to the
regular build. [Beak Blood RC1](rc1.md) keeps a separate profile. It cannot install a command or
apply updates. The private Review build has [its own paths](differences.md).

- [Opening files and folders](#opening-files-and-folders)
- [Editing](#editing)
- [Source control](#source-control)
- [Review notes](#review-notes)
- [Markdown](#markdown)
- [Replacing](#replacing)
- [Terminal](#terminal)
- [Settings](#settings)
- [Quitting and closing](#quitting-and-closing)
- [Updating](#updating)

## Opening files and folders

"Install beak Command…" in the Beak Blood menu installs `/usr/local/bin/beak-blood`. macOS may ask
for your password. The command keeps its own name so you can also use `beak` for the Rust app.
`just install` installs the app and command together.

`beak-blood` opens files and folders. A folder in a repository opens the whole repository, in the window
that shows it already if there is one, and otherwise in a new one. A file opens in the window whose
folder it is in, or else in the one used last. The Finder's Open With and the Dock icon do the same.

A window without a folder lists the folders that were open before, with their branch, the commits to
push and the number of changes. The pin at the end of a line keeps a folder at the top. Type a name to
find a recent folder or a nearby repository. You can also enter a path such as `~/notes`.
Return opens it, and Cmd-Return opens it in a new window.

The list is in `~/Library/Application Support/Beak Blood/folders`.

## Editing

| Keys | |
| --- | --- |
| Cmd-T, Cmd-N | New tab. Use Cmd-S to choose where to save the file |
| Cmd-Shift-N | New window |
| Cmd-O | Open a file or folder in this window |
| Cmd-Shift-O | Open a folder in a new window |
| Cmd-P | Go to a file by name, a line with `name:12`, or headings with `@` |
| Cmd-Shift-P | Any command by its name |
| Ctrl-G | Go to a line |
| Cmd-F, Cmd-G, Cmd-Shift-G | Find in the open file or the diff, next, previous |
| Cmd-Option-F, Cmd-Shift-H | Replace in the open file, in all files |
| Cmd-Shift-E, Cmd-Shift-F, Ctrl-Shift-G | Files, Search, Changes |
| Option-F5, Option-Shift-F5 | Next change in the file or the diff, previous |
| J and K, ] and [ in a diff | Next change and previous, next file and previous |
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
| Cmd-Option-Shift-B | Compare with another branch |
| Ctrl-Shift-W | Switch to another worktree |
| Cmd-Option-M | Mark the file in the diff as reviewed, or not |
| Cmd-Option-N | Write a review note on the selected lines of the diff |
| Cmd-Option-Shift-N | Copy the review notes |
| Cmd-Option-J | Send the review notes to the program in the terminal |
| Cmd-click in the terminal | Open the path or address under the pointer |

Right-click a file or folder to rename, duplicate or move it to the Trash, to see it in the Finder or
to copy its path. The command palette does the same for the open file. A new name such as
`src/name.rs` moves it, and unsaved edits come along. Right-click a tab to close it or others, too.

Drag a tab along the row to put it elsewhere, onto the left or right half of the editor to split it,
or out of the window to give it a small one of its own. Another window takes it as well, with its
unsaved text. There are at most two sides. A file open on both shares its text and Undo and Redo
history. Each side keeps its own selection and scroll position. If the source changes while tabs
are moving, check the original window and try the move again.

A small window has only tabs and belongs to the window they came from. The arrow beside the branch moves
them back. A file is open in one of these windows only, so opening it in another one goes to where it is.
Search, changes and the terminal are in the main window, where their keys lead. Closing that closes its
small windows too, after asking once about all that is not saved. "Duplicate Window" makes a second full
one.

One click previews a file. Double-click or type in it to keep its tab. In the diff,
double-click a line on the new side to edit it there. Unsaved text is the same in both places.

The buttons above the file tree, which show while the pointer is over the sidebar, make a new file or
folder in the folder that is selected, and close all folders. Right-clicking in the tree makes them where
you click, or at the top level below the last row. A name such as `sub/name.txt` makes the folder too.
Click below the last row to select nothing, so that the buttons use the top level.

Drag a file or folder onto another folder to move it there, or below the last row for the top level.
Unsaved edits come along, and nothing is replaced. Folders that hold only one other folder share a row,
such as `a/b/c`. You can click, right-click, drag or drop onto each name separately.

Drag files or folders from the Finder into the tree to copy them to the folder that you drop them on, or
to the top level below the last row. Beak skips any names that are already taken and tells you which ones.

What Git ignores is in the tree as well, in grey, and can be opened, edited, renamed and moved like the
rest. Cmd-P, Search and Changes leave it out. A folder that Git ignores, such as `node_modules`, is read
when you open it.

Files from outside the open folder can be edited as well, but Search, Changes and Cmd-P leave
them out.

- Saving replaces a file whole or not at all, keeps its permissions, and asks before overwriting a
  version that changed on disk since it was loaded. Save As also checks the loaded version when
  you choose the file's original name.
- Symlinks, binary files and files with mixed line endings open read-only to protect their contents.
- A folder outside Git opens too, without its changes, up to its first 20,000 files.
- The search leaves out what Git ignores. It also skips symlinks and
  files that aren't UTF-8 text, looks through unsaved text, and stops at 10,000 matches.
- Syntax colours fill in gradually in large files. Lines longer than 20 KiB have no syntax colours.

## Source control

Changes on disk show by themselves, with unsaved edits kept. The buttons on a file, folder or group
stage, unstage or discard it. Click a commit to list the files that it changed below it, and again to
close the list.

Click a file to open the full diff at the first change. As with files, one click
previews it and a double click keeps the tab. The name of the tab says what the diff is of, such as
`main.rs (changes)`, `main.rs (staged)` or `main.rs (a41f09c)`. The file itself has another tab.

- The marks at the right edge show where the changes are. Click one to go there.
- The arrows go to the next and previous change, and on to the next file after the last one, or
  straight to another file. The button beside them hides the lines that did not change.
- The button with three sheets, on Changes, Staged and a commit, shows all diffs on one page, which is a
  tab too. While that is in front, a click on a file goes to it there, and a double click opens its own tab.
- The tabs with diffs are all on one side of a split editor, and can't be dragged to another window.
- After a restart, those of commits are not opened again.

Choose "Compare with Branch…" in the Git menu to review everything since the branches parted.
The list above the notes follows commits, staged and unstaged changes, and new files on your side.
Changes made only on the other branch stay out.

- Comparison diffs are read-only. Double-click a line to open its file.
- Notes on what is there now belong to the file, and show in its other diffs too.
- Save your edits to include them. Restarting Beak ends the comparison.

The tick in a file's header, or Cmd-Option-M, marks it as reviewed. Then the next file without a mark
opens or, on the page with all diffs, the file folds. The lists show which files are marked.

- The mark belongs to the change you saw. Editing the file clears the mark. Staging or committing
  that same change keeps it. A file with unsaved text can't be marked.
- Beak stores marks in `~/Library/Application Support/Beak Blood/reviewed`.

"File History", in the menu of a file or its tab and in the palette, lists only the commits that changed
that file, also from before it was renamed. Each opens what it did to that file, and a link there opens
the rest of the commit. When you move a file or folder in Beak, you can still open that file's history
in the same window before committing the move. The cross beside the title goes back to all commits.

"Show or Hide Blame" adds a line below the open file with who last changed the line with the caret, when,
and in which commit. Click the commit to see it.

Click the branch at the top to switch to another one or to make one, by typing its name. Changes that
are not committed come along. If they block the switch, Beak lists the files and stays on the branch. A
branch that is checked out in another worktree leads to that worktree.

"Switch Worktree…" in the Git menu lists the folders that the repository is checked out in, with their
branch and the number of changes. Return shows one in this window, or goes to the window that has it, and
Cmd-Return opens it in a new window. Each worktree keeps its tabs and unfinished commit message.
A worktree you open for the first time opens the same files. A comparison with a branch goes on in the other
worktree. Terminal programs keep running. A terminal in another worktree shows its name in the tab.
Its paths lead to that worktree's files and it cannot receive this worktree's notes.

Pictures (PNG, JPEG, GIF and WebP) show before and after next to each other, both at the same scale.
Press one to enlarge it.

Before you push, "Amend the last commit" loads its message into the field. Staged changes go into
that commit. With nothing staged, you can still edit the message.

Point at a run of changed lines to stage, unstage or discard only that. This needs the file to be
saved, and one that is new or deleted only goes as a whole.

The marks beside line numbers compare the open file with the staged or committed version.
New lines are green, changed ones are blue and a red dot marks a deletion. Click one to see
what was there and to put it back, which can be undone. A Markdown file shows them in its source.

Page, at the top right, shows changed Markdown files as they read, with the words, table cells and
checkboxes that changed marked. Source shows their lines again.

- On a page, use the button in the file header to open the file for editing. Find skips pages.
  Changes to images, diagrams and HTML appear in full, with the old version above the new one.
- The page with all changes lists staged changes first. Double-click a staged line to open its file.
- Find searches visible lines and skips folded sections and collapsed files. It stops at 10,000
  matches and scrolls sideways to reveal a match in a long line.
- With nothing staged, Commit All stages every change shown and commits it. It asks first about
  unsaved edits to those files, and refuses while a file has conflicts.
- Discarding asks first. Untracked files go to the Trash. Tracked files lose their changes.
  If a selected file or the Git version that would replace it has changed since the diff was
  read, review the refreshed diff before trying again.
- Beak uses your login shell's environment for Git operations, including when opened from the Dock.
  The initial file list can use the environment that launched Beak. A login script can change the
  Git executable on the search path. Repository and index overrides stay as they were at launch.
- Git runs the repository's hooks, and what it says when a commit fails is shown. When Git takes longer
  than a second, the title bar says what it does, with a link that stops it.
- To Git, a conflict is settled once its file is staged. Beak asks before it stages a file that still has
  conflict markers in it.
- Changes lists files it cannot read and files larger than 50 MiB without showing their contents.
  Discard, Choose a Version and Abort stop when they need to verify such a file.

### Conflicts

When a merge, rebase, cherry-pick or revert stops at conflicts, the sidebar says so, with links to continue
once all are resolved and to abort. Click a file with conflicts to open it at the first one.
Git's names appear beside the two
sides, with ours in blue and theirs in green. The bar above the file keeps ours,
theirs or both, ours first, and goes on to the next. You can also edit the text yourself, and undo.

Beak reads the [conflict-marker-size attribute](https://git-scm.com/docs/gitattributes)
for each conflicted file. If two lines could both be the separator, for example when a Markdown
heading has an underline of equals signs, edit that conflict by hand. Beak leaves the text intact.

When none are left, "Mark as Resolved" saves and stages the file.

- Deleted and binary files have no lines to edit. "Choose a Version…" in the header of
  its diff takes one side's version whole.
- In a rebase, ours is the branch that your commits go on top of, and theirs is your commit.
- Continuing takes the message that Git has ready. To write your own for a merge, commit as usual.
- Going to the next or previous change goes from conflict to conflict in such a file.

The buttons beside Commits, and the Git menu, fetch, pull and push. They count the commits to pull,
as of the last fetch, and to push. A branch that is on no remote yet can be published, to `origin` if
there is one.

- Pulling only moves the branch forward. If both sides have new commits, use the terminal to merge or
  rebase. Nothing is ever force-pushed.
- Git can't ask for a password here. Keys and tokens have to come from an SSH agent, the keychain or
  a credential helper. Connect to a new SSH host once in the terminal.

## Review notes

In a diff, press the + that shows beside the line numbers, or drag over the numbers first for several
lines, and write what should change (⌥⌘N does the same for the selected lines). It works in a commit, too.
"Copy Notes" in the sidebar, or ⇧⌥⌘N, copies notes as one message with the file, the lines and
their code, to paste to a coding agent or a colleague.

If a coding agent runs in the terminal, "Send Notes" or ⌥⌘J puts that message where you type to it, for
you to add to and send with Return. Without a program that takes pasted text as a whole, such as with only
a shell, Beak says so and sends nothing. Only terminals started in the current project are
eligible. Beak skips common shells, SSH and terminal multiplexers such as tmux. Check the
foreground program before sending.

- A note follows its lines as the file changes. When they are edited or gone, it is marked as outdated.
  A note you are writing follows a file or folder moved in this window. A move in another copy
  of the window can leave an outdated note under the old path. A note on a commit keeps its path
  in that commit.
- Notes that you copied or sent stay, marked as passed on, until you remove them. The next time, only the
  new ones go along. If there are no new notes, Beak includes them all.
- Beak stores notes in `~/Library/Application Support/Beak Blood/notes`.
- Switch a Markdown page to Source to add a note at a line number.

## Markdown

A Markdown file opens as a page that reads as it would elsewhere. Click in it to edit it there, and
press Escape to only read. Cmd-Shift-V goes to its source and back.

The page hides marks like `**` until the caret is at them, and changes nothing you don't type. Lines
within a paragraph are joined, so Return starts a new paragraph, or goes on with a list or quote,
and Shift-Return breaks the line. Tab moves a list item in. Click a checkbox to tick it, and a link
to follow it to a file, line or heading in the folder, or to the browser.

Click a cell of a table to edit it. Tab and Return go on to the next cell and the row below, and make
a row at the end. The bars beside a table add a column or row. Right-click a cell to move, align or
delete one. Only the cells that you change are written differently.

Images, Mermaid diagrams and HTML are drawn, and show their source while the caret is in it. So do
lists, quotes and paragraphs that contain them or a table. In a file too long for typing to keep up
they always show it. Click an image to see it large. A button copies each code block.
In a long file, the button appears
only near the caret.

The button left of Source and Page lists the headings beside the text, if there is room. Click one to go
there. The current heading stands out. Or type `@` and part of a heading after Cmd-P.

There are pages to try in [examples/markdown](../examples/markdown).

- To keep your reading private, Beak shows the description of a remote image without contacting its
  server. Local pictures can be PNG, JPEG, GIF, WebP, SVG or compressed SVG (`.svgz`).
- Some SVG filters and animations are unsupported. If Beak cannot read a Mermaid diagram, the error
  appears above its source.
- Common HTML tags in READMEs are read as Markdown. Beak drops other tags and ignores centring.

## Replacing

In the open file, Enter in the replace field replaces the match and goes on to the next, and
Cmd-Enter replaces them all, as one step for Cmd-Z. In all files, each result shows what would
become of it. Replace one, all in a file, or all results with Cmd-Enter.

- Only the listed results are replaced. If a file changed since, what no longer matches is skipped.
- Files are saved right away, except those with unsaved edits, which stay unsaved. Undo in the
  sidebar takes the last replacing back, but not in files that changed since.
- With a regular expression, `$1`, `${name}` and `$&` stand for what matched, `\n` and `\t` for a
  line break and a tab, and `$$` and `\\` for the signs themselves.
- Replacing in 3,000 files takes several seconds, as each is flushed to disk.

## Terminal

The panel below the editor runs your login shell in the open folder. Drag its top edge to resize it.
Cmd-K clears it. Cmd-W hides it while it has the keyboard, and Shift selects text in programs that use the mouse.

- Hidden terminals keep running when the window changes to another folder. Each terminal keeps
  its original folder. Relative file links open from there, and its tab shows the folder name.
- Closing a window ends its terminals, and quitting ends all of them. Beak asks about foreground
  programs and checks them again after waiting. Jobs running in the background can end without a prompt.
- Hold Cmd and click a path to open the file, at the line in `src/a.rs:42`, `src/a.rs#L42` or
  `a.ts(42,7)`, and an address to open it in the browser. A path from another folder than the open one works
  if only one file ends like that.
- Shift-Return starts a new line in what you type to a shell or a coding agent, without sending it.
- When a program rings the bell while you are elsewhere, as coding agents can when they are done or need an
  answer, its tab gets a dot. With the panel hidden, the title bar says so.
- It scrolls back 10,000 lines, and there is no search.

## Settings

Cmd-, opens `~/.config/beak-blood/settings.json`. Changes take effect when you save the file.

```json
{
  "font": "JetBrains Mono",
  "size": 13,
  "tabWidth": 4
}
```

`font` and `size` apply to code and the terminal. An empty `font` selects SF Mono. Of a font
with many weights only regular and semibold are used. `tabWidth` is how many spaces Tab inserts in a
file that doesn't show its own indentation. Tab characters always look four wide.

The caret stops blinking ten seconds after the last key or click.

## Quitting and closing

When you quit, Beak asks first if any programs are running in the terminal. The next launch restores
the windows, tabs, scroll positions and unsaved edits. After a crash the last second of work may be
missing. Close a tab or window to put it away for good. Beak asks about unsaved files before closing.
Terminals do not come back.

- The regular Blood build keeps this in `~/Library/Application Support/Beak Blood/windows`. RC1 uses
  `~/Library/Application Support/Beak Blood RC1/windows`. Both store unsaved text in private folders.
- If the final session write fails, Beak asks before quitting with a commit message or work saved
  only in another worktree’s session. Cancel to save a copy or fix the problem and retry. Closing a
  window deliberately forgets its session.
- If a file changed on disk meanwhile, saving asks which text to keep.
- After an interrupted tab move, reopen the same build to finish recovery. The [RC1 guide](rc1.md)
  explains how to work with a copy of a Rust 0.1.12 profile and how to switch back.
- Closing and quitting wait for Git to finish. If that takes long, you can stop it.

## Updating

"Check for Updates" in the Beak Blood menu asks GitHub for the last release. What it finds shows at the bottom
right of the window, where you choose when to download it and when to restart. Dismiss it, and the title
bar still says that there is an update. Once it is downloaded, "Restart to update" there or Cmd-Shift-U
restarts Beak. Windows and unsaved text come back, but programs in terminals end, so Beak asks first if
any are running.

Beak looks by itself only if you tick "Look for Updates Once a Day" in the Beak Blood menu. It then says in the
title bar that there is an update, and nothing more.

Beak Blood accepts updates signed for its own release channel. A local development build cannot
replace itself. To update an installation you built from source, pull the changes and run `just install`.
