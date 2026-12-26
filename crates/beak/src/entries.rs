//! What can be done with a file or folder of the tree, besides opening it.
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use rune::{Chord, Key, KeyEvent, PointerPress, PopupItem, PopupMenu, Tx};

use crate::edit::Then;
use crate::files::{is_untitled, path_of, unnamed};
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

/// Moves `old` to `new` in `root`, unless something is there.
fn rename(root: &Path, old: &str, new: &str) -> io::Result<()> {
    let (from, to) = (root.join(old), root.join(new));
    if fs::symlink_metadata(&to).is_ok() && !same(&from, &to) {
        return Err(io::Error::other("it exists already"));
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::rename(from, to)
}

/// Whether both are names of one file, as on a disk that doesn't tell `A` from `a`.
fn same(a: &Path, b: &Path) -> bool {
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
        match fs::File::create_new(root.join(&name)) {
            Ok(_) => {
                fs::copy(root.join(path), root.join(&name))?;
                return Ok(name);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("there is no end to names")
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

impl State {
    /// The menu of the row `id` of the tree, or of the folder itself if that is empty.
    pub fn tree_menu(&mut self, id: &str, at: PointerPress, tx: &mut Tx) {
        let dir = self.explorer.get(id).is_some_and(|n| n.dir);
        let mut menu = PopupMenu::new();
        for (i, group) in MENU.iter().enumerate() {
            if i > 0 {
                menu = menu.separator();
            }
            for (entry, key, title, keys) in *group {
                let fits = match entry {
                    Entry::New | Entry::NewFolder | Entry::Reveal | Entry::Copy => true,
                    Entry::Duplicate => !dir && !id.is_empty(),
                    Entry::History => !dir && !id.is_empty() && self.edits.git,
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
        let id = self.explorer.cursor().filter(|_| tx.focus_within(TREE))?;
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
            if !matches!(entry, Entry::Duplicate | Entry::History)
                || self.explorer.get(&id).is_some_and(|n| !n.dir)
            {
                self.on_entry(entry, &id, tx);
            }
            return;
        }
        let open = self.buffers.current().map(|b| b.path.clone());
        if let Some(path) = open {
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
        let id = self.explorer.cursor().unwrap_or_default().to_owned();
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
                self.buffers.blur();
                self.explorer.expand_to(id);
                let name = id.rsplit('/').next().unwrap_or(id);
                self.explorer.begin_edit(id, name);
                if let Some(edit) = self.explorer.editor_mut() {
                    // What is most likely to change.
                    let end = name.rfind('.').filter(|i| *i > 0);
                    edit.set_selection(0, end.unwrap_or(name.len()));
                }
                self.explorer.reveal(id, tx);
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

    /// Gives `old` the name that was typed, if any.
    pub fn renamed(&mut self, old: &str, name: &str, tx: &mut Tx) {
        let paths = std::mem::take(&mut self.paths);
        let folder = old.rsplit_once('/').map_or("", |(dir, _)| dir);
        let done = if name.trim().is_empty() {
            Ok(old.to_owned())
        } else {
            path_of(folder, name).and_then(|new| {
                if new != old {
                    rename(&self.edits.root, old, &new)?;
                }
                Ok(new)
            })
        };
        let new = match done {
            Ok(new) => new,
            Err(e) => {
                self.notice("Couldn\u{2019}t rename", format!("{name}: {e}"));
                old.to_owned()
            }
        };
        let moved = |p: &String| after_move(p, old, &new).unwrap_or_else(|| p.clone());
        let mut paths: Vec<String> = paths.iter().map(moved).collect();
        paths.sort_unstable();
        self.folders = self.folders.iter().map(moved).collect();
        self.folders.sort_unstable();
        if new != old {
            self.follow_move(old, &new);
            self.tell_family(Note::Moved(old.to_owned(), new.clone()));
            self.after_save();
        }
        self.list_files(paths);
        self.explorer.reveal(&new, tx);
        self.buffers.restore_scroll(tx);
        self.focus_editor(tx);
    }

    /// Closes the tabs of files that are at or in `paths`, and no longer there.
    pub fn drop_tabs(&mut self, paths: &[String]) {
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
    fn renames_and_duplicates_without_writing_over() {
        let root = std::env::temp_dir().join(format!("beak-entries-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("b/.env"), "b").unwrap();

        assert!(rename(&root, "a.txt", "b/.env").is_err());
        rename(&root, "a.txt", "A.txt").unwrap();
        rename(&root, "A.txt", "new/c.tar.gz").unwrap();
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
}
