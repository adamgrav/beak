//! What can be done with a file or folder of the tree, besides opening it.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use rune::{Chord, Key, KeyEvent, PointerPress, PopupItem, PopupMenu, Tx};
use rune_kit::{FileNode, TreeModel};

use crate::edit::Then;
use crate::files::{is_untitled, path_of, unnamed};
use crate::source::within;
use crate::tabs::Act;
use crate::windows::Note;
use crate::work::Op;
use crate::{Screen, State};

#[derive(Clone, Copy, PartialEq)]
pub enum Entry {
    New,
    NewFolder,
    Rename,
    Duplicate,
    Trash,
    Reveal,
    Copy,
    CopyRelative,
    History,
}

/// The menu of a row, in groups.
const MENU: [&[(Entry, &str, &str, &str)]; 3] = [
    &[
        (Entry::New, "new", "New File\u{2026}", ""),
        (Entry::NewFolder, "new-folder", "New Folder\u{2026}", ""),
    ],
    &[
        (Entry::Rename, "rename", "Rename\u{2026}", "enter"),
        (Entry::Duplicate, "duplicate", "Duplicate", ""),
        (Entry::Trash, "trash", "Move to Trash", "mod+backspace"),
    ],
    &[
        (Entry::Reveal, "reveal", "Reveal in Finder", "mod+alt+r"),
        (Entry::Copy, "copy", "Copy Path", "mod+alt+c"),
        (
            Entry::CopyRelative,
            "copy-relative",
            "Copy Relative Path",
            "mod+alt+shift+c",
        ),
        (Entry::History, "history", "File History", ""),
    ],
];

/// The key of the tree in the window.
pub const TREE: &str = "explorer";

/// An item of a menu, with the keys that do the same.
pub fn item(key: &str, title: &str, keys: &str) -> PopupItem {
    let item = PopupItem::new(key, title);
    match keys.parse() {
        Ok(keys) => item.key_equivalent(keys),
        Err(_) => item,
    }
}

/// Where the file at `path` is once `old`, which it is or is in, is called `new`.
pub fn after_move(path: &str, old: &str, new: &str) -> Option<String> {
    let rest = path.strip_prefix(old)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{new}{rest}"))
}

/// Whether the folder at `part` is one of those before the last in the row for `path`, which shows
/// them as `name`.
fn is_part(path: &str, name: &str, part: &str) -> bool {
    part != path && within(path, part) && part.len() > path.len() - name.len()
}

/// The path of `old` once it is moved into `folder`, if that is possible and makes a difference.
pub fn place_in(folder: &str, old: &str) -> Option<String> {
    let (from, name) = old.rsplit_once('/').unwrap_or(("", old));
    if from == folder || (within(folder, old)) {
        return None;
    }
    Some(if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    })
}

/// Moves `old` to `new` in `root`, unless something is there. With `git`, that is a repository.
fn rename(root: &Path, old: &str, new: &str, git: bool) -> io::Result<()> {
    let (from, to) = (root.join(old), root.join(new));
    let taken = fs::symlink_metadata(&to).is_ok();
    if taken && !same(&from, &to) {
        return Err(io::Error::other("it exists already"));
    }
    // Found out later, it would have made folders on the way.
    if new != old && within(new, old) && from.is_dir() {
        return Err(io::Error::other("a folder can\u{2019}t go into itself"));
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::rename(&from, &to)?;
    // Two names of one file may also be links to it.
    let recased = taken && old != new && old.to_lowercase() == new.to_lowercase();
    if git && recased {
        // Git goes on with the old name unless it is told.
        repo::git::recase(root, old, new).inspect_err(|_| {
            let _ = fs::rename(&to, &from);
        })?;
    }
    Ok(())
}

/// Whether both are names of one file, as on a disk that doesn't tell `A` from `a`.
pub(crate) fn same(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| fs::symlink_metadata(p).ok().map(|m| (m.dev(), m.ino()));
        id(a).is_some() && id(a) == id(b)
    }
    #[cfg(not(unix))]
    {
        a == b
    }
}

/// Copies the file at `path` in `root` to a name beside it that is free, and returns that.
fn duplicate(root: &Path, path: &str) -> io::Result<String> {
    let start = path.rfind('/').map_or(0, |i| i + 1);
    // A name that starts with a dot is no extension.
    let dot = path[start..].rfind('.').filter(|i| *i > 0);
    let (stem, extension) = path.split_at(dot.map_or(path.len(), |i| start + i));
    let names = (1..).map(|n| match n {
        1 => format!("{stem} copy{extension}"),
        n => format!("{stem} copy {n}{extension}"),
    });
    for name in names {
        match copy_file(&root.join(path), &root.join(&name)) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("there is no end to names")
}

/// Copies all of `from`, which may be anywhere, into `folder` in `root`. What can't be copied is
/// left out, and told in the end.
pub fn copy_all(root: &Path, from: &[PathBuf], folder: &str) -> Result<(), String> {
    let into = root.join(folder);
    let failed = from.iter().filter_map(|from| {
        let e = copy_in(from, &into).err()?;
        let name = from.file_name().unwrap_or(from.as_os_str());
        Some(format!("{}: {e}", name.to_string_lossy()))
    });
    let failed: Vec<String> = failed.collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// Copies `from` into the folder `into`, whole or not at all, unless its name is taken there.
fn copy_in(from: &Path, into: &Path) -> io::Result<()> {
    let name = from
        .file_name()
        .ok_or_else(|| io::Error::other("it has no name"))?;
    let to = into.join(name);
    if fs::symlink_metadata(&to).is_ok() {
        return Err(io::Error::other("it exists already"));
    }
    let is_dir = fs::symlink_metadata(from)?.is_dir();
    // There would be no end to it.
    if is_dir && fs::canonicalize(into)?.starts_with(fs::canonicalize(from)?) {
        return Err(io::Error::other("a folder can\u{2019}t go into itself"));
    }
    // Delay read-only modes until every sibling has been copied. Otherwise
    // an error in a later sibling could leave a folder we cannot remove.
    let mut modes = Vec::new();
    copy(from, &to, &mut modes)?;
    for (i, (path, mode)) in modes.iter().enumerate() {
        if let Err(e) = fs::set_permissions(path, mode.clone()) {
            use std::os::unix::fs::PermissionsExt;
            // Only directories just created by this copy, parents first.
            for (p, _) in modes[..i].iter().rev() {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
            }
            let _ = fs::remove_dir_all(&to);
            return Err(e);
        }
    }
    Ok(())
}

/// Copies a file, a link or a folder with all that is in it to `to`, where nothing may be. Takes
/// away again what it made if that fails.
fn copy(from: &Path, to: &Path, modes: &mut Vec<(PathBuf, fs::Permissions)>) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if meta.is_dir() {
        fs::create_dir(to)?;
        let copied = fs::read_dir(from).and_then(|mut all| {
            all.try_for_each(|entry| {
                let entry = entry?;
                copy(&entry.path(), &to.join(entry.file_name()), modes)
            })
        });
        copied.inspect_err(|_| {
            let _ = fs::remove_dir_all(to);
        })?;
        modes.push((to.to_owned(), meta.permissions()));
        return Ok(());
    }
    copy_file(from, to)
}

fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    if !fs::metadata(from)?.is_file() {
        // Reading a pipe could wait forever.
        return Err(io::Error::other("it is no file or folder"));
    }
    fs::File::create_new(to)?;
    fs::copy(from, to).map(drop).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

fn reveal(path: &Path) -> io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut open = Command::new("/usr/bin/open");
        open.arg("-R").arg(path);
        open
    } else {
        let mut open = Command::new("xdg-open");
        open.arg(path.parent().unwrap_or(path));
        open
    };
    command.spawn().map(drop)
}

/// The row of `tree` that shows `id`, alone or with the folders in it.
pub fn row_in(tree: &TreeModel<FileNode<()>>, id: &str) -> Option<String> {
    if tree.contains(id) {
        return Some(id.to_owned());
    }
    let mut parent = None;
    loop {
        let mut rows = tree.children(parent);
        let row = rows.find(|row| within(row, id) || within(id, row))?;
        if within(row, id) {
            return Some(row.to_owned());
        }
        parent = Some(row);
    }
}

impl State {
    /// What is chosen in the tree, which may be one folder of a row that shows several.
    pub fn chosen(&self) -> Option<&str> {
        let id = self.explorer.selected().next()?;
        let node = self.explorer.get(id)?;
        let part = self.part.as_deref();
        Some(
            part.filter(|p| is_part(&node.path, &node.name, p))
                .unwrap_or(id),
        )
    }

    /// Chooses `id` in the tree, or nothing if that is empty. Returns whether it is there.
    pub fn choose_entry(&mut self, id: &str) -> bool {
        self.part = None;
        if id.is_empty() {
            self.explorer.clear_selection();
            return true;
        }
        let Some(row) = self.row_of(id) else {
            return false;
        };
        self.explorer.select(&row);
        self.part = (row != id).then(|| id.to_owned());
        true
    }

    fn row_of(&self, id: &str) -> Option<String> {
        row_in(&self.explorer, id)
    }

    pub fn is_folder(&self, id: &str) -> bool {
        match self.explorer.get(id) {
            Some(node) => node.dir,
            None => !id.is_empty() && self.row_of(id).is_some(),
        }
    }

    /// Chooses `id` in the tree and scrolls to it.
    pub fn reveal(&mut self, id: &str, tx: &mut Tx) {
        self.find_ignored(id);
        if let Some(row) = self.row_of(id) {
            self.choose_entry(id);
            self.explorer.reveal(&row, tx);
        }
    }

    /// The menu of the row `id` of the tree, or of the folder itself if that is empty.
    pub fn tree_menu(&mut self, id: &str, at: PointerPress, tx: &mut Tx) {
        let dir = self.is_folder(id);
        let mut menu = PopupMenu::new();
        for (i, group) in MENU.iter().enumerate() {
            if i > 0 {
                menu = menu.separator();
            }
            for (entry, key, title, keys) in *group {
                let fits = match entry {
                    Entry::New | Entry::NewFolder | Entry::Reveal | Entry::Copy => true,
                    Entry::Duplicate => !dir && !id.is_empty(),
                    Entry::History => {
                        !dir && !id.is_empty() && self.edits.git && !self.ignored.holds(id)
                    }
                    _ => !id.is_empty(),
                };
                if fits {
                    menu = menu.item(item(key, title, keys));
                }
            }
        }
        let id = id.to_owned();
        tx.popup_menu(menu, at, move |s: &mut State, picked, tx| {
            let mut all = MENU.iter().copied().flatten();
            if let Some((entry, ..)) = all.find(|(_, key, ..)| picked == Some(*key)) {
                s.on_entry(*entry, &id, tx);
            }
        });
    }

    /// The row that the keyboard is on, while it is in the tree and no name is being typed.
    fn row_in_use(&self, tx: &Tx) -> Option<String> {
        let id = self.chosen().filter(|_| tx.focus_within(TREE))?;
        self.explorer.editing().is_none().then(|| id.to_owned())
    }

    /// The keys of the tree that it would otherwise do something else with, or nothing.
    pub fn tree_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let is = |keys: &str| keys.parse::<Chord>().is_ok_and(|keys| keys.matches(ev));
        self.stepping = matches!(ev.key, Key::Up | Key::Down);
        let entry = if is("enter") {
            Entry::Rename
        } else if is("mod+backspace") {
            Entry::Trash
        } else {
            return false;
        };
        let row = self.row_in_use(tx).filter(|_| self.edits.ask.is_none());
        let Some(id) = row else {
            return false;
        };
        self.on_entry(entry, &id, tx);
        true
    }

    /// Does this with the row the keyboard is on in the tree, or else with the open file.
    pub fn on_open_file(&mut self, entry: Entry, tx: &mut Tx) {
        if let Some(id) = self.row_in_use(tx) {
            if !matches!(entry, Entry::Duplicate | Entry::History) || !self.is_folder(&id) {
                self.on_entry(entry, &id, tx);
            }
            return;
        }
        let open = self.buffers.current().and_then(|b| b.file());
        if let Some(path) = open.map(str::to_owned) {
            self.on_file(entry, &path, tx);
        }
    }

    /// Asks for the name of a new file or folder, in the folder that is chosen in the tree.
    pub fn add_entry(&mut self, entry: Entry, tx: &mut Tx) {
        if !self.edits.has_folder() {
            return;
        }
        self.sidebar.set_open(true);
        self.show(Screen::Files, tx);
        let id = self.chosen().unwrap_or_default().to_owned();
        self.on_entry(entry, &id, tx);
    }

    pub fn collapse_folders(&mut self) {
        self.stop_naming();
        self.explorer.collapse_all();
    }

    /// Does this with the file at `path`, which is open.
    pub fn on_file(&mut self, entry: Entry, path: &str, tx: &mut Tx) {
        let Some(path) = Some(path.to_owned()).filter(|p| !is_untitled(p)) else {
            return;
        };
        // That needs its place in the tree.
        if entry == Entry::Rename && self.ask_owner(Note::Tab(Act::File(entry), path.clone())) {
            return;
        }
        if entry == Entry::Rename {
            self.find_ignored(&path);
        }
        if entry == Entry::Rename && !self.explorer.contains(&path) {
            return;
        }
        if entry == Entry::Rename {
            self.sidebar.set_open(true);
            self.show(Screen::Files, tx);
        }
        self.on_entry(entry, &path, tx);
    }

    fn on_entry(&mut self, entry: Entry, id: &str, tx: &mut Tx) {
        let whole = self.edits.root.join(id);
        match entry {
            Entry::New | Entry::NewFolder => {
                self.stop_naming();
                self.name_new(&self.folder_of(id), entry == Entry::NewFolder, "");
                if let Some(id) = self.explorer.editing().map(str::to_owned) {
                    self.explorer.reveal(&id, tx);
                }
            }
            Entry::Rename => {
                self.stop_naming();
                if !self.choose_entry(id) {
                    return;
                }
                let Some(row) = self.explorer.selected().next().map(str::to_owned) else {
                    return;
                };
                self.renamed_part = (row != id).then(|| id.to_owned());
                self.buffers.blur();
                self.explorer.expand_to(&row);
                let name = id.rsplit('/').next().unwrap_or(id);
                self.explorer.begin_edit(&row, name);
                if let Some(edit) = self.explorer.editor_mut() {
                    // What is most likely to change.
                    let end = name.rfind('.').filter(|i| *i > 0);
                    edit.set_selection(0, end.unwrap_or(name.len()));
                }
                self.explorer.reveal(&row, tx);
            }
            Entry::Duplicate => match duplicate(&self.edits.root, id) {
                Ok(path) => {
                    self.list_file(&path);
                    self.after_save();
                    self.open(&path, None, true, tx);
                }
                Err(e) => self.notice("Couldn\u{2019}t duplicate", format!("{id}: {e}")),
            },
            Entry::Trash => {
                let unsaved = self
                    .edits
                    .unsaved()
                    .filter(|p| after_move(p, id, "").is_some());
                let unsaved = unsaved.map(str::to_owned).collect();
                self.leave(unsaved, Then::Run(Op::Trash(vec![id.to_owned()])), tx);
            }
            Entry::Reveal => {
                if let Err(e) = reveal(&whole) {
                    self.notice("Couldn\u{2019}t show it", e.to_string());
                }
            }
            Entry::Copy => tx.copy(whole.to_string_lossy().trim_end_matches('/')),
            Entry::CopyRelative => tx.copy(id),
            Entry::History => self.open_history(id, tx),
        }
    }

    /// The row of the tree that is being given another name, and that name so far.
    pub fn renaming(&self) -> Option<(String, String)> {
        let id = self.explorer.editing().filter(|id| unnamed(id).is_none())?;
        Some((id.to_owned(), self.explorer.editor()?.text.clone()))
    }

    /// Moves `old` to `new`, unless something is there, or unsaved text of what was.
    fn rename(&self, old: &str, new: &str) -> io::Result<()> {
        if self.is_taken_by_text(old, new) {
            let message = "a deleted file with that name is still open with unsaved text";
            return Err(io::Error::other(message));
        }
        rename(&self.edits.root, old, new, self.edits.git)
    }

    /// Gives `old` the name that was typed, if any.
    pub fn renamed(&mut self, old: &str, name: &str, tx: &mut Tx) {
        let folder = old.rsplit_once('/').map_or("", |(dir, _)| dir);
        let done = if name.trim().is_empty() {
            Ok(old.to_owned())
        } else {
            path_of(folder, name).and_then(|new| {
                if new != old {
                    self.rename(old, &new)?;
                }
                Ok(new)
            })
        };
        let done = done.map_err(|e| ("Couldn\u{2019}t rename", format!("{name}: {e}")));
        self.settle_move(old, done, tx);
    }

    /// Moves `old` into `folder`, unless it is there already.
    pub fn move_into(&mut self, old: &str, folder: &str, tx: &mut Tx) {
        if let Some(new) = place_in(folder, old) {
            let done = match self.rename(old, &new) {
                Ok(()) => Ok(new),
                Err(e) => Err(("Couldn\u{2019}t move it", format!("{new}: {e}"))),
            };
            self.settle_move(old, done, tx);
        }
    }

    /// Copies files and folders from outside into `folder`, away from the window as they may be large.
    pub fn copy_into(&mut self, from: &[PathBuf], folder: &str) {
        self.run(Op::Copy(from.to_vec(), folder.to_owned()));
    }

    /// Chooses the first of what was copied into `folder`, with the folders around it open.
    pub fn show_copied(&mut self, from: &[PathBuf], folder: &str) {
        let first = from.first().and_then(|p| p.file_name());
        let Some(id) = first.and_then(|name| path_of(folder, &name.to_string_lossy()).ok()) else {
            return;
        };
        if self.ignored.is_inside(&id) {
            self.look_in_ignored(Some(folder));
        }
        if self.explorer.editing().is_none()
            && let Some(row) = self.row_of(&id)
        {
            self.explorer.expand_to(&row);
            self.choose_entry(&id);
        }
    }

    /// Shows `old` where it is now, or says why it did not move.
    fn settle_move(
        &mut self,
        old: &str,
        done: Result<String, (&'static str, String)>,
        tx: &mut Tx,
    ) {
        let new = match done {
            Ok(new) => new,
            Err((title, message)) => {
                self.notice(title, message);
                old.to_owned()
            }
        };
        let moved = |p: &String| after_move(p, old, &new).unwrap_or_else(|| p.clone());
        let mut paths: Vec<String> = self.paths.iter().map(moved).collect();
        paths.sort_unstable();
        self.folders = self.folders.iter().map(moved).collect();
        self.folders.sort_unstable();
        if new != old {
            let is_folder = self.edits.root.join(&new).is_dir();
            Rc::make_mut(&mut self.ignored).moved(old, &new, is_folder);
            self.follow_move(old, &new);
            self.tell_family(Note::Moved(old.to_owned(), new.clone()));
            self.after_save();
        }
        let open = self.open_folders();
        self.list_files(paths);
        // Those that moved are still open.
        for id in open.iter().filter_map(|id| after_move(id, old, &new)) {
            self.explorer.set_expanded(&id, true);
        }
        self.reveal(&new, tx);
        self.buffers.restore_scroll(tx);
        self.focus_editor(tx);
    }

    /// Closes the tabs of files that are at or in `paths`, and no longer there.
    pub fn drop_tabs(&mut self, paths: &[String]) {
        if !paths.is_empty() {
            self.edits.revoke_transfer();
        }
        let gone = |p: &str| paths.iter().any(|g| after_move(p, g, "").is_some());
        self.buffers.recent.retain(|p| !gone(p));
        for pane in std::iter::once(&mut self.buffers).chain(&mut self.beside) {
            while let Some(i) = pane.open.iter().position(|b| gone(&b.path)) {
                pane.take(i);
            }
        }
        self.settle();
        self.scroll_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_duplicate_leaves_no_empty_file() {
        let f = crate::simulate::Scene::new("failed-duplicate");
        assert!(duplicate(&f.root, "gone").is_err());
        assert!(!f.root.join("gone copy").exists());
    }

    #[test]
    fn renames_and_duplicates_without_writing_over() {
        let root = std::env::temp_dir().join(format!("beak-entries-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("b/.env"), "b").unwrap();

        assert!(rename(&root, "a.txt", "b/.env", false).is_err());
        rename(&root, "a.txt", "A.txt", false).unwrap();
        rename(&root, "A.txt", "new/c.tar.gz", false).unwrap();
        assert_eq!(
            duplicate(&root, "new/c.tar.gz").unwrap(),
            "new/c.tar copy.gz"
        );
        assert_eq!(
            duplicate(&root, "new/c.tar.gz").unwrap(),
            "new/c.tar copy 2.gz"
        );
        assert_eq!(duplicate(&root, "b/.env").unwrap(), "b/.env copy");
        assert_eq!(fs::read_to_string(root.join("b/.env copy")).unwrap(), "b");
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(after_move("a/b", "a", "c").as_deref(), Some("c/b"));
        assert_eq!(after_move("ab", "a", "c"), None);
    }

    #[test]
    fn copies_whole_folders_without_writing_over() {
        let root = std::env::temp_dir().join(format!("beak-copies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (outside, open) = (root.join("outside"), root.join("open"));
        fs::create_dir_all(outside.join("d/empty")).unwrap();
        fs::create_dir_all(open.join("sub")).unwrap();
        fs::write(outside.join("a.txt"), "new").unwrap();
        fs::write(outside.join("d/b.txt"), "b").unwrap();
        fs::write(open.join("a.txt"), "old").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("b.txt", outside.join("d/link")).unwrap();

        // What can't be copied doesn't keep the rest from it.
        let both = [outside.join("a.txt"), outside.join("d")];
        let said = copy_all(&open, &both, "").unwrap_err();
        assert_eq!(said, "a.txt: it exists already");
        assert_eq!(fs::read_to_string(open.join("a.txt")).unwrap(), "old");
        assert_eq!(fs::read_to_string(open.join("d/b.txt")).unwrap(), "b");
        assert!(open.join("d/empty").is_dir());
        #[cfg(unix)]
        assert_eq!(
            fs::read_link(open.join("d/link")).unwrap(),
            Path::new("b.txt")
        );

        copy_all(&open, &both, "sub").unwrap();
        assert_eq!(fs::read_to_string(open.join("sub/a.txt")).unwrap(), "new");
        assert!(outside.join("a.txt").exists() && outside.join("d/b.txt").exists());

        for (from, folder) in [(&root, ""), (&open, "sub"), (&open.join("sub"), "sub")] {
            let said = copy_all(&open, std::slice::from_ref(from), folder).unwrap_err();
            assert!(said.ends_with("into itself"), "{said}");
        }
        assert!(!open.join("sub/open").exists() && !open.join("sub/sub").exists());

        // A folder that can't be copied whole leaves nothing behind.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let nested = outside.join("d/empty");
            fs::write(nested.join("child"), "keep").unwrap();
            fs::set_permissions(&nested, fs::Permissions::from_mode(0o555)).unwrap();
            let pipe = outside.join("d/pipe");
            assert!(Command::new("mkfifo").arg(pipe).status().unwrap().success());
            fs::create_dir(open.join("other")).unwrap();
            assert!(copy_all(&open, &both[1..], "other").is_err());
            assert!(!open.join("other/d").exists());
            assert_eq!(fs::read_to_string(nested.join("child")).unwrap(), "keep");
            fs::remove_file(outside.join("d/pipe")).unwrap();
            copy_all(&open, &both[1..], "other").unwrap();
            let copied = open.join("other/d/empty");
            assert_eq!(
                fs::metadata(&copied).unwrap().permissions().mode() & 0o777,
                0o555
            );
            for dir in [copied, nested] {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn moves_only_to_where_it_is_not() {
        assert_eq!(place_in("b", "a/x").as_deref(), Some("b/x"));
        assert_eq!(place_in("", "a/x").as_deref(), Some("x"));
        assert_eq!(place_in("ab", "a").as_deref(), Some("ab/a"));
        for (folder, old) in [("a", "a/x"), ("", "a"), ("a", "a"), ("a/b", "a")] {
            assert_eq!(place_in(folder, old), None, "{old} into {folder}");
        }
    }

    #[test]
    fn a_part_is_a_folder_that_the_row_shows() {
        assert!(is_part("x/a/b", "a/b", "x/a"));
        assert!(!is_part("x/a/b", "a/b", "x"));
        assert!(!is_part("x/a/b", "a/b", "x/a/b"));
        assert!(!is_part("x/a", "a", "x"));
    }

    #[test]
    fn finds_and_keeps_the_folder_chosen_in_a_row_of_several() {
        let mut s = State::load(String::new(), None);
        s.folders = vec!["a/b/c".to_owned()];
        s.list_files(vec!["d".to_owned()]);
        assert!(s.explorer.contains("a/b/c") && !s.explorer.contains("a"));
        assert!(s.choose_entry("a/b"));
        assert_eq!(s.chosen(), Some("a/b"));
        assert!(s.is_folder("a/b") && !s.is_folder("d") && !s.is_folder("e"));

        // The row comes apart around a new one, and is whole again without it.
        s.name_new("a/b", true, "");
        assert!(s.explorer.contains("a/b") && s.explorer.contains("a/b/c"));
        assert_eq!(s.naming(), Some(("a/b".to_owned(), true, String::new())));
        s.stop_naming();
        assert!(s.explorer.contains("a/b/c") && !s.explorer.contains("a/b"));

        s.choose_entry("a");
        s.list_files(vec!["a/x".to_owned(), "d".to_owned()]);
        assert_eq!(s.chosen(), Some("a"));
        s.choose_entry("");
        assert_eq!(s.chosen(), None);
    }
}
