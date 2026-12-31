# Beak manual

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

"Install beak Command" in the Beak menu puts the `beak` command in `/usr/local/bin`, for which macOS may
ask for your password. `just install` does it by itself.

`beak` opens files and folders. A folder in a repository opens the whole repository, in the window
that shows it already if there is one, and otherwise in a new one. A file opens in the window whose
folder it is in, or else in the one used last. The Finder's Open With and the Dock icon do the same.

A window without a folder lists the folders that were open before, with their branch, the commits to
push and the number of changes. The pin at the end of a line keeps a folder at the top. Type to
find one: repositories that lie beside those you opened are found as well, and so is any path, such
as `~/notes`. Return opens it, and Cmd-Return opens it in a new window.

The list is in `~/Library/Application Support/Beak/folders`.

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
unsaved text. There are at most two sides. A file open on both shares its text, Undo and Redo history.
Each side keeps its selection and scroll position.

A small window has only tabs and belongs to the window they came from. The arrow beside the branch moves
them back. A file is open in one of these windows only, so opening it in another one goes to where it is.
Search, changes and the terminal are in the main window, where their keys lead. Closing that closes its
small windows too, after asking once about all that is not saved. "Duplicate Window" makes a second full
one.

One click on a file previews it; a double click, or typing in it, keeps its tab. In the diff,
double-click a line on the new side to edit it there. Unsaved text is the same in both places.

The buttons above the file tree, which show while the pointer is over the sidebar, make a new file or
folder in the folder that is selected, and close all folders. Right-clicking in the tree makes them where
you click, or at the top level below the last row. A name such as `sub/name.txt` makes the folder too.
Click below the last row to select nothing, so that the buttons use the top level.

Drag a file or folder onto another folder to move it there, or below the last row for the top level.
Unsaved edits come along, and nothing is replaced. Folders that hold only one other folder share a row,
such as `a/b/c`; each name in it can be clicked, right-clicked, dragged and dropped on by itself.

Drag files or folders from the Finder into the tree to copy them to the folder that you drop them on, or
to the top level below the last row. Nothing is replaced: what has a name that is taken there is left
out, and Beak says so.

What Git ignores is in the tree as well, in grey, and can be opened, edited, renamed and moved like the
rest. Cmd-P, Search and Changes leave it out. A folder that Git ignores, such as `node_modules`, is read
when you open it.

Files from outside the open folder can be edited as well, but Search, Changes and Cmd-P leave
them out.

- Saving replaces a file whole or not at all, keeps its permissions, and asks before overwriting a
  version that changed on disk since it was loaded.
- Symlinks, binary files and files that mix line endings can't be edited: saving would damage them.
- A folder outside Git opens too, without its changes, up to its first 20,000 files.
- The search leaves out what Git ignores. It also skips symlinks and
  files that aren't UTF-8 text, looks through unsaved text, and stops at 10,000 matches.
- Inside the diff only one line at a time is a text field (`DiffState::start_edit` in Rune), so a
  selection can't span lines. Whole files have no such limit.
- In large files, syntax colours can take a moment to fill in around the caret.

## Source control

Changes on disk show by themselves, with unsaved edits kept. The buttons on a file, folder or group
stage, unstage or discard it. Click a commit to list the files that it changed below it, and again to
close the list.

Click a file to see its diff in a tab: the whole file, at the first change. As with files, one click
previews it and a double click keeps the tab. The name of the tab says what the diff is of, such as
`main.rs (changes)`, `main.rs (staged)` or `main.rs (a41f09c)`. The file itself has another tab.

- The marks at the right edge show where the changes are. Click one to go there.
- The arrows go to the next and previous change, and on to the next file after the last one, or
  straight to another file. The button beside them hides the lines that did not change.
- The button with three sheets, on Changes, Staged and a commit, shows all diffs on one page, which is a
  tab too. While that is in front, a click on a file goes to it there, and a double click opens its own tab.
- The tabs with diffs are all on one side of a split editor, and can't be dragged to another window.
- After a restart, those of commits are not opened again.

"Compare with Branch…" in the Git menu shows all work since this branch and another one parted, to look
through at once: in commits, staged, not staged, and new files. What came to the other branch since is left
out. The files are listed above the notes, and follow what changes until you close the list.

- A diff here is only to read: a double click on a line opens the file.
- Notes on what is there now belong to the file, and show in its other diffs too.
- Unsaved text isn't compared, and after a restart nothing is.

The tick in a file's header, or Cmd-Option-M, marks it as reviewed. Then the next file without a mark
opens or, on the page with all diffs, the file folds. The lists show which files are marked.

- A mark is on the change that you saw. When the file changes, the mark is gone; staged or committed as it
  is, the change keeps it. A file with unsaved text can't be marked.
- Marks are kept in `~/Library/Application Support/Beak/reviewed`, not in the repository.

"File History", in the menu of a file or its tab and in the palette, lists only the commits that changed
that file, also from before it was renamed. Each opens what it did to that file, and a link there opens
the rest of the commit. If you move a file or its folder in Beak, you can still open its history in
that window before you commit the move. The cross beside the title goes back to all commits.

"Show or Hide Blame" adds a line below the open file with who last changed the line with the caret, when,
and in which commit. Click the commit to see it.

Click the branch at the top to switch to another one or to make one, by typing its name. Changes that
are not committed come along; if they are in the way, nothing happens and Beak says which files. A
branch that is checked out in another worktree leads to that worktree.

"Switch Worktree…" in the Git menu lists the folders that the repository is checked out in, with their
branch and the number of changes. Return shows one in this window, or goes to the window that has it, and
Cmd-Return opens it in a new window. Each worktree keeps its tabs and the commit message you were writing;
one that you see for the first time opens the same files. A comparison with a branch goes on in the other
worktree. So do programs in terminals: those started in another worktree have its name in their tab,
paths in them lead to its files, and review notes are not sent to them.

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
- The page with all changes has the staged ones first. They can't be edited in a diff: a double click on a
  line opens the file.
- Finding looks through the lines on show: not in folds and collapsed files, and up to 10,000
  matches. A match in a long line may be past the edge, as the diff can't be scrolled to it.
- With nothing staged, Commit All stages every change shown and commits it. It asks first about
  unsaved edits to those files, and refuses while a file has conflicts.
- Discarding asks first. Untracked files go to the Trash. Changes to tracked files are lost.
  If a selected file or the version Git would restore has changed since you saw it, review the
  refreshed diff before trying again.
- Beak uses the Git and the environment of your login shell, also when opened from the Dock.
- Git runs the repository's hooks, and what it says when a commit fails is shown. When Git takes longer
  than a second, the title bar says what it does, with a link that stops it.
- To Git, a conflict is settled once its file is staged. Beak asks before it stages a file that still has
  conflict markers in it.
- Beak lists a working file it can't read, or one larger than 50 MiB, without its text. It can't
  tell whether that file changed again. Discard, Choose a Version and Abort stop if they would
  have to rely on that check.

### Conflicts

When a merge, rebase, cherry-pick or revert stops at conflicts, the sidebar says so, with links to continue
once all are resolved and to abort. Click a file with conflicts to open it at the first one: ours is
marked in blue, theirs in green, each with the name that Git gives it. The bar above the file keeps ours,
theirs or both, ours first, and goes on to the next. You can also edit the text yourself, and undo.

When none are left, "Mark as Resolved" saves and stages the file.

- A file that one side deleted, or that isn't text, has no such places. "Choose a Version…" in the header of
  its diff takes one side's version whole.
- In a rebase, ours is the branch that your commits go on top of, and theirs is your commit.
- Continuing takes the message that Git has ready. To write your own for a merge, commit as usual.
- Going to the next or previous change goes from conflict to conflict in such a file.

The buttons beside Commits, and the Git menu, fetch, pull and push. They count the commits to pull,
as of the last fetch, and to push. A branch that is on no remote yet can be published, to `origin` if
there is one.

- Pulling only moves the branch forward. If both sides have new commits, it changes nothing: merge or
  rebase in the terminal. Nothing is ever force-pushed.
- Git can't ask for a password here. Keys and tokens have to come from an SSH agent, the keychain or
  a credential helper; connect to a new SSH host once in the terminal.

## Review notes

In a diff, press the + that shows beside the line numbers, or drag over the numbers first for several
lines, and write what should change (⌥⌘N does the same for the selected lines). It works in a commit, too.
"Copy Notes" in the sidebar, or ⇧⌥⌘N, copies all notes as one message with the file, the lines and
their code, to paste to a coding agent or a colleague.

If a coding agent runs in the terminal, "Send Notes" or ⌥⌘J puts that message where you type to it, for
you to add to and send with Return. Without a program that takes pasted text as a whole, such as with only
a shell, Beak says so and sends nothing. Only terminals started in the current folder are eligible.
Beak skips common shells, SSH and terminal multiplexers such as tmux. It looks at the foreground
program, so check which terminal is active before sending.

- A note follows its lines as the file changes. When they are edited or gone, it is marked as outdated.
  A note you're still writing follows a file or folder you move in that window. A move in a
  separate copy of the window can leave an outdated note under the old name. Notes on commits
  keep the name in the commit.
- Notes that you copied or sent stay, marked as passed on, until you remove them. The next time, only the
  new ones go along.
- They are kept in `~/Library/Application Support/Beak/notes`, not in the repository.
- Markdown shown as a page has no line numbers: switch to its source to add a note.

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

There are pages to try in [examples/markdown](../examples/markdown).

- Pictures from the web are not fetched, as that would tell their server that the file was opened:
  their description shows instead. Those in the folder can be PNG, JPEG, GIF, WebP or SVG.
- Rune leaves HTML out. The tags that READMEs tend to use are read as Markdown; others are dropped,
  and so is centring.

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

## Terminal

The panel below the editor runs your login shell in the open folder, on the terminal of
[Alacritty](https://github.com/alacritty/alacritty). Drag its top edge to resize it. Cmd-K clears it,
Cmd-W hides it while it has the keyboard, and Shift selects text in programs that use the mouse.

- Hidden terminals keep running when the window changes to another folder. Their tabs show
  the folder they started in, and relative paths open from there.
- Closing a window ends its terminals, and quitting ends all of them. Beak asks first if programs run
  in them.
- Hold Cmd and click a path to open the file, at the line in `src/a.rs:42`, `src/a.rs#L42` or
  `a.ts(42,7)`, and an address to open it in the browser. A path from another folder than the open one works
  if only one file ends like that.
- Shift-Return starts a new line in what you type to a shell or a coding agent, without sending it.
- When a program rings the bell while you are elsewhere, as coding agents can when they are done or need an
  answer, its tab gets a dot. With the panel hidden, the title bar says so.
- It scrolls back 10,000 lines, and there is no search.

## Settings

Cmd-, opens `~/.config/beak/settings.json`, which takes effect when it is saved:

```json
{
  "font": "JetBrains Mono",
  "size": 13,
  "tabWidth": 4
}
```

`font` and `size` are for code and the terminal; an empty `font` is the usual one, SF Mono. Of a font
with many weights only regular and semibold are used. `tabWidth` is how many spaces Tab inserts in a
file that doesn't show its own indentation. Tab characters always look four wide, a limit in Rune.

In most fields the caret stops blinking ten seconds after the last key or click, which lets macOS take
back memory. The find bar and text edited within the diff take a minute.

## Quitting and closing

Quitting asks nothing, unless programs run in terminals: the next start brings back the windows, their tabs, how far they were scrolled
and what was not saved, which also outlasts a crash, but for the last second. Closing a tab or window
does ask, as that is for good. Terminals don't come back.

- This is kept in `~/Library/Application Support/Beak/windows`, unsaved text included, readable only
  by you.
- If a file changed on disk meanwhile, saving asks which text to keep.
- If Beak stops during a tab move, reopen it with 0.1.12 or later to finish recovering both windows
  before going back to an older version.
- Closing and quitting wait for Git to finish. If that takes long, you can stop it.

## Updating

"Check for Updates" in the Beak menu asks GitHub for the last release. What it finds shows at the bottom
right of the window, where you choose when to download it and when to restart. Dismiss it, and the title
bar still says that there is an update. Once it is downloaded, "Restart to update" there or Cmd-Shift-U
restarts Beak. Windows and unsaved text come back, but programs in terminals end, so Beak asks first if
any are running.

Beak looks by itself only if you tick "Look for Updates Once a Day" in the Beak menu. It then says in the
title bar that there is an update, and nothing more.

An update has to be signed by Beak's developer, or it is not used. A copy that you built yourself does
not replace itself: pull and run `just install` again.
