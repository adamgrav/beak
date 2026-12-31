//! Choosing folders, making new files, and saving them where the user says.
use std::fs;
use std::io;
use std::path::{Component, Path};

use rune::{El, FileDialogOptions, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Kit};

use crate::State;
use crate::buffers::Buffer;
use crate::commands::symbols;
use crate::edit::{Ask, Then};
use crate::source::within;
use crate::theme::{MUTED, hex};
use crate::windows::Note;

/// What the path of a file that was never saved starts with. Paths in the open folder are relative
/// and nothing is ever written to the top of the disk, so no real file has such a path.
const UNTITLED: &str = "/Untitled-";
/// The names in the tree of a file and a folder that are still to be named.
const UNNAMED: [&str; 2] = ["\0", "\0\0"];

/// The folder that the row `id` is for something new in, and whether that is a folder.
pub fn unnamed(id: &str) -> Option<(&str, bool)> {
    let [file, folder] = UNNAMED;
    let inside = |name, dir| Some((id.strip_suffix(name)?.trim_end_matches('/'), dir));
    inside(folder, true).or_else(|| inside(file, false))
}

/// The row for something new in `folder`.
pub fn unnamed_id(folder: &str, dir: bool) -> String {
    let name = UNNAMED[usize::from(dir)];
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

pub fn is_untitled(path: &str) -> bool {
    path.starts_with(UNTITLED)
}

/// `path` for people to read.
pub fn shown(path: &str) -> &str {
    if is_untitled(path) { &path[1..] } else { path }
}

/// What the file at `target` is called here: by its path in `root`, or by the whole path when it
/// is outside.
pub fn path_in(root: &Path, target: &Path) -> String {
    // The folder may be reached through a link.
    let real = target
        .parent()
        .and_then(|dir| fs::canonicalize(dir).ok())
        .zip(target.file_name())
        .map_or_else(|| target.to_owned(), |(dir, name)| dir.join(name));
    let inside = real.strip_prefix(root).ok();
    let inside = inside.filter(|_| !root.as_os_str().is_empty());
    inside.unwrap_or(&real).to_string_lossy().into_owned()
}

/// The path of what is called `name` in `folder`. The name may lead through more folders.
pub fn path_of(folder: &str, name: &str) -> io::Result<String> {
    let name = name.trim();
    let plain = |c| matches!(c, Component::Normal(_));
    if name.is_empty() || name.ends_with('/') || !Path::new(name).components().all(plain) {
        return Err(io::Error::other("this name can\u{2019}t be used"));
    }
    Ok(if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    })
}

/// Makes an empty file or folder called `name`, which may lead through new folders, and returns its
/// path in `root`.
fn make(root: &Path, folder: &str, dir: bool, name: &str) -> io::Result<String> {
    let name = name.trim();
    let name = name.strip_suffix('/').filter(|_| dir).unwrap_or(name);
    let path = path_of(folder, name)?;
    let target = root.join(&path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let made = if dir {
        fs::create_dir(target)
    } else {
        fs::File::create_new(target).map(drop)
    };
    match made {
        Ok(()) => Ok(path),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            Err(io::Error::other("it exists already"))
        }
        Err(e) => Err(e),
    }
}

impl State {
    /// What a file is called that has no name yet.
    pub fn free_name(&self) -> String {
        let mut names = (1..).map(|n| format!("{UNTITLED}{n}"));
        names.find(|p| !self.has(p)).expect("no end")
    }

    /// Opens a tab for a file that has no name yet.
    pub fn new_tab(&mut self, tx: &mut Tx) {
        let path = self.free_name();
        self.edits.opened(&path, "");
        let at = self.buffers.open.len().min(self.buffers.active + 1);
        let buffer = Buffer::new(&path, "", None, false);
        self.buffers.open.insert(at, buffer);
        self.buffers.activate(at, tx);
        self.buffers.focus();
    }

    /// Asks for a file or folder to open in this window.
    pub fn choose_what_to_open(&mut self, tx: &mut Tx) {
        let mut options = FileDialogOptions::new().allow_directories(true);
        options.directory = self.edits.has_folder().then(|| self.edits.root.clone());
        tx.open_file(options, |s: &mut State, answer, tx| match answer {
            // A folder is not for a small window.
            Ok(Some(path)) if path.is_dir() && s.ask_owner(Note::Open(path.clone())) => {}
            Ok(Some(path)) if path.is_dir() => {
                let unsaved = s.edits.unsaved().map(str::to_owned).collect();
                s.leave(unsaved, Then::Folder(path), tx);
            }
            Ok(Some(path)) => {
                let path = path_in(&s.edits.root, &path);
                s.open(&path, None, true, tx);
            }
            Ok(None) => {}
            Err(e) => s.notice("Can\u{2019}t open", e.to_string()),
        });
    }

    pub fn choose_for_new_window(&mut self, tx: &mut Tx) {
        let mut options = FileDialogOptions::new();
        options.directory = self.edits.has_folder().then(|| self.edits.root.clone());
        tx.open_folder(options, |s: &mut State, answer, _| match answer {
            Ok(Some(path)) => crate::open_window(Some(path)),
            Ok(None) => {}
            Err(e) => s.notice("Can\u{2019}t open", e.to_string()),
        });
    }

    /// Opens `folder` in place of what the window shows.
    pub fn change_folder(&mut self, folder: &Path, tx: &mut Tx) {
        self.replace_folder(folder, false, tx);
    }

    pub fn replace_folder(&mut self, folder: &Path, worktree: bool, tx: &mut Tx) {
        let mut new = State::load(self.key.clone(), Some(folder));
        if let Some(e) = new.error.take() {
            self.notice("Can\u{2019}t open", format!("{}: {e}", folder.display()));
            return;
        }
        // The target may now resolve to this very worktree. Keep its live
        // tabs and editor state rather than replacing them with an empty set.
        if worktree && new.edits.root == self.edits.root {
            return;
        }
        if !worktree && !self.leave_note() {
            return;
        }
        new.keeper = std::mem::take(&mut self.keeper);
        new.sidebar = std::mem::replace(&mut self.sidebar, rune_kit::PaneState::new(0.0));
        new.sidebar.set_open(true);
        new.titled = std::mem::take(&mut self.titled);
        new.pill = std::mem::take(&mut self.pill);
        new.handle = std::mem::take(&mut self.handle);
        new.menu_shows = self.menu_shows;
        // What runs in them goes on.
        new.terminals = std::mem::take(&mut self.terminals);
        let waker = self.waker.take();
        *self = new;
        if let Some(waker) = waker {
            self.start(waker);
        }
        self.focus_editor(tx);
    }

    /// Nothing says when a file outside the folder changes, so that is looked up now and then.
    pub fn look_outside(&mut self) {
        if self
            .panes()
            .flat_map(|p| &p.open)
            .any(|b| b.path.starts_with('/'))
        {
            self.refresh();
        }
    }

    pub fn notice(&mut self, title: &'static str, message: String) {
        self.edits.ask = Some(Ask::Notice(title, message));
    }

    /// Asks where to save the open file at `path`. Then saves `rest` and goes on with `then`.
    pub fn save_as(&mut self, path: String, rest: Vec<String>, then: Then, tx: &mut Tx) {
        self.use_pane_of(&path);
        if let Some(at) = self.buffers.open.iter().position(|b| b.path == path) {
            // So that it can be seen which one is meant.
            self.buffers.activate(at, tx);
        }
        let mut options = FileDialogOptions::new();
        let folder = if is_untitled(&path) {
            options.message = Some(format!("Save {} as", shown(&path)));
            // Without an extension, as it would stay behind the one that is typed.
            options.file_name = Some("Untitled".to_owned());
            let chosen = self.chosen().map(|id| self.folder_of(id));
            Some(self.edits.root.join(chosen.unwrap_or_default()))
        } else {
            let old = self.edits.root.join(&path);
            let name = old.file_name().map(|n| n.to_string_lossy().into_owned());
            options.file_name = name;
            old.parent().map(Path::to_owned)
        };
        options.directory = folder.filter(|f| f.is_dir());
        tx.save_file(options, move |s: &mut State, answer, tx| match answer {
            Ok(Some(target)) => match s.write_as(&path, &target, tx) {
                Ok(new) => {
                    let mut then = then;
                    if let Then::Close(paths) = &mut then
                        && let Some(old) = paths.iter_mut().find(|p| **p == path)
                    {
                        *old = new;
                    }
                    s.save(rest, false, then, tx);
                }
                Err(e) => {
                    s.notice("Couldn\u{2019}t save", format!("{}: {e}", target.display()));
                    tx.cancel_quit();
                }
            },
            Ok(None) => {
                tx.cancel_quit();
                s.focus_editor(tx);
            }
            Err(e) => {
                s.notice("Couldn\u{2019}t save", e.to_string());
                tx.cancel_quit();
            }
        });
    }

    /// Writes the open file at `path` to `target`, which its tab shows from then on. The dialog has
    /// asked already whether to replace a file there.
    fn write_as(&mut self, path: &str, target: &Path, tx: &mut Tx) -> io::Result<String> {
        let text = self
            .edits
            .text(path)
            .ok_or_else(|| io::Error::other("the original file is no longer open"))?;
        // The sheet confirms replacing bytes on disk. It knows nothing of a live draft.
        let new = path_in(&self.edits.root, target);
        if new != path && self.is_taken_by_text(path, &new) {
            return Err(io::Error::other(
                "this file has unsaved edits or is open in another window. Save or close it first.",
            ));
        }
        if self.edits.unsaved().any(|other| {
            other != path
                && !is_untitled(other)
                && crate::entries::same(&self.edits.root.join(other), target)
        }) {
            return Err(io::Error::other(
                "this file has unsaved edits. Save or close it first.",
            ));
        }
        // Saving back to this file (including another name for it) still needs
        // the same disk check as Save. A missing file may be recreated here.
        let expected =
            if !is_untitled(path) && crate::entries::same(&self.edits.root.join(path), target) {
                self.edits.disk(path)
            } else {
                None
            };
        let text = text.to_owned();
        repo::save(target, expected, &text).map_err(|e| match e {
            repo::SaveError::Io(e) => e,
            repo::SaveError::Changed => io::Error::other("it changed on disk"),
        })?;
        self.edits.forget(path);
        self.edits.forget(&new);
        self.edits.opened(&new, &text);
        if new != path {
            // Its text was just replaced.
            self.buffers.open.retain(|b| b.path != new);
            if let Some(beside) = &mut self.beside {
                beside.open.retain(|b| b.path != new);
                beside.active = beside.active.min(beside.open.len().saturating_sub(1));
            }
        }
        for b in self.beside.iter_mut().flat_map(|p| &mut p.open) {
            if b.path == path {
                b.path.clone_from(&new);
                b.locked = None;
            }
        }
        let at = self.buffers.open.iter().position(|b| b.path == path);
        if let Some(at) = at {
            let b = &mut self.buffers.open[at];
            b.path.clone_from(&new);
            b.locked = None;
            self.buffers.activate(at, tx);
            self.buffers.focus();
        }
        self.settle();
        self.list_file(&new);
        self.after_save();
        self.explorer.reveal(&new, tx);
        Ok(new)
    }

    /// Lists the new file at `path` without waiting for the folder to be read again.
    pub fn list_file(&mut self, path: &str) {
        if path.starts_with('/') {
            return;
        }
        if self.ignored.is_inside(path) {
            return self.find_ignored(path);
        }
        if let Err(at) = self.paths.binary_search_by(|p| (**p).cmp(path)) {
            let mut paths = std::mem::take(&mut self.paths);
            paths.insert(at, path.to_owned());
            self.list_files(paths);
        }
    }

    /// The folder that `id` in the tree is, or is in.
    pub fn folder_of(&self, id: &str) -> String {
        if self.is_folder(id) {
            return id.to_owned();
        }
        id.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned()
    }

    /// Adds a row to the tree for the name of a new file or folder in `folder`.
    pub fn name_new(&mut self, folder: &str, dir: bool, typed: &str) {
        if self.ignored.holds(folder) {
            self.read_ignored(Some(folder));
        }
        self.build_tree(Some((folder, dir)));
        let id = unnamed_id(folder, dir);
        self.buffers.blur();
        self.explorer.expand_to(&id);
        self.explorer.begin_edit(&id, typed);
        if let Some(edit) = self.explorer.editor_mut() {
            edit.set_caret(typed.len());
        }
    }

    /// What is being named: the folder it is in, whether it is one too, and the name so far.
    pub fn naming(&self) -> Option<(String, bool, String)> {
        let (folder, dir) = unnamed(self.explorer.editing()?)?;
        let typed = self.explorer.editor()?.text.clone();
        Some((folder.to_owned(), dir, typed))
    }

    /// Gives up the name being typed, with the row of something new.
    pub fn stop_naming(&mut self) {
        if self.explorer.cancel_edit().is_some() {
            let paths = std::mem::take(&mut self.paths);
            self.list_files(paths);
        }
    }

    /// Makes what was given a name in the row at `id`, or with no name, does not.
    pub fn named(&mut self, id: &str, name: &str, tx: &mut Tx) {
        let Some((folder, dir)) = unnamed(id) else {
            let part = self.renamed_part.take();
            let old = part.filter(|part| within(id, part));
            return self.renamed(old.as_deref().unwrap_or(id), name, tx);
        };
        // Takes the row for the name away.
        let paths = std::mem::take(&mut self.paths);
        self.list_files(paths);
        // Chosen as before, for another try, unless that is a file in there.
        let chosen = self.chosen().map(|id| self.folder_of(id));
        if chosen.as_deref() != Some(folder) {
            self.choose_entry(folder);
        }
        let mut made = None;
        if !name.trim().is_empty() {
            match make(&self.edits.root, folder, dir, name) {
                Ok(path) => made = Some(path),
                Err(e) => {
                    let title = if dir {
                        "Couldn\u{2019}t make the folder"
                    } else {
                        "Couldn\u{2019}t make the file"
                    };
                    self.notice(title, format!("{name}: {e}"));
                }
            }
        }
        if let Some(path) = made.take_if(|_| dir) {
            // Those in an ignored folder are read when they are shown.
            if !self.ignored.is_inside(&path) {
                self.folders.push(path.clone());
                self.folders.sort_unstable();
                let paths = std::mem::take(&mut self.paths);
                self.list_files(paths);
            }
            self.after_save();
            self.reveal(&path, tx);
        }
        if let Some(path) = made {
            self.list_file(&path);
            self.after_save();
            self.open(&path, None, true, tx);
        }
    }
}

fn open_button(k: &Kit) -> El {
    Button::new("Open\u{2026}")
        .variant(ButtonVariant::Submit)
        .on_press(|s: &mut State, tx: &mut Tx| s.choose_what_to_open(tx))
        .build(k)
}

fn note(message: &'static str, k: &Kit) -> El {
    text(message).font(k.ty.ui).color(hex(MUTED))
}

/// Stands in for the tree.
pub fn no_folder(k: &Kit) -> El {
    col()
        .w_full()
        .padding(8.0)
        .gap(10.0)
        .child(note("No folder is open.", k))
        .child(row().child(open_button(k)))
}

/// Stands in for the editor.
pub fn nothing_open(k: &Kit) -> El {
    let hint = |(title, keys): (&'static str, String)| {
        let line = |text_: String| text(text_).font(k.ty.ui).color(hex(MUTED));
        row()
            .w_full()
            .h(26.0)
            .items_center()
            .child(line(title.to_owned()).truncate().shrink())
            .child(row().grow(1.0))
            .child(line(keys))
    };
    let hints = [
        ("Go to File", "mod+p"),
        ("Search in All Files", "mod+shift+f"),
        ("Changes", "ctrl+shift+g"),
        ("Terminal", "mod+j"),
        ("All Commands", "mod+shift+p"),
    ];
    let hints = hints.map(|(title, keys)| hint((title, symbols(keys))));
    col()
        .w_full()
        .h_full()
        .center()
        .px(16.0)
        .child(col().w_full().max_w(240.0).children(hints))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_folder_keeps_where_the_window_is() {
        let base = std::env::temp_dir().join(format!("beak-switch-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let (one, two) = (base.join("one"), base.join("two"));
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&two).unwrap();
        let (one, two) = (
            fs::canonicalize(one).unwrap(),
            fs::canonicalize(two).unwrap(),
        );
        let mut s = State::load("switch".into(), Some(&one));
        s.source.message.text = "half a mess".to_owned();
        let mut tx = Tx::default();
        s.moved(rune::WindowPlacement {
            position: (11, 22),
            content_position: (13, 24),
            content_size: (1000, 700),
            scale: 2.0,
            ..Default::default()
        });
        s.used();
        let placed = serde_json::to_value(s.as_kept()).unwrap();

        s.change_folder(&two, &mut tx);
        let after = serde_json::to_value(s.as_kept()).unwrap();
        assert_eq!(s.edits.root, two);
        assert_eq!(after["frame"], placed["frame"]);
        assert_eq!(after["used"], placed["used"]);
        assert_eq!(after["message"], "");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn save_as_checks_for_external_edits_to_the_original_file() {
        let f = crate::simulate::Scene::new("source-write-as");
        f.write("a", "old");
        let mut s = State::load("save-as".into(), None);
        s.edits.root.clone_from(&f.root);
        s.load_tab("a", false).unwrap();
        s.edits.changed("a", "mine".into());
        f.write("a", "external");
        let target = f.root.join("a");
        let alias = f.root.join("alias");
        fs::hard_link(&target, &alias).unwrap();
        let tx = &mut Tx::default();
        assert!(s.write_as("a", &alias, tx).is_err());
        assert_eq!(f.text("alias"), "external");
        let result = s.write_as("a", &target, tx);
        assert_eq!(f.text("a"), "external");
        assert!(result.is_err());
        assert_eq!(s.edits.draft("a"), Some("mine"));
    }

    #[test]
    fn save_as_preserves_unsaved_destination_and_rejects_missing_source() {
        let dir = std::env::temp_dir().join(format!("beak-destination-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let root = fs::canonicalize(&dir).unwrap();
        let mut s = State::load("save-as".into(), None);
        s.edits.root.clone_from(&root);
        let mut tx = Tx::default();
        for path in ["a", "b"] {
            fs::write(root.join(path), path).unwrap();
            s.load_tab(path, false).unwrap();
            s.edits.changed(path, format!("mine {path}"));
        }
        let b = root.join("b");
        let refused = s.write_as("a", &b, &mut tx);
        let after = fs::read_to_string(&b).unwrap();
        let missing = s.write_as("gone", &root.join("other"), &mut tx);
        let created = root.join("other").exists();
        fs::remove_dir_all(&root).unwrap();
        assert!(refused.unwrap_err().to_string().contains("unsaved"));
        assert_eq!(after, "b");
        assert_eq!(s.edits.draft("a"), Some("mine a"));
        assert_eq!(s.edits.draft("b"), Some("mine b"));
        assert_eq!(s.buffers.open.len(), 2);
        assert!(missing.is_err());
        assert!(!created);
    }

    #[test]
    fn makes_files_only_inside() {
        let root = std::env::temp_dir().join(format!("viewer-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        assert_eq!(make(&root, "", false, "a.txt").unwrap(), "a.txt");
        assert_eq!(make(&root, "sub", false, " b/c.rs ").unwrap(), "sub/b/c.rs");
        for name in ["a.txt", "../x", "/x", "x/", "."] {
            assert!(make(&root, "", false, name).is_err(), "{name}");
        }
        assert_eq!(make(&root, "sub", true, "d/e/").unwrap(), "sub/d/e");
        assert!(root.join("sub/d/e").is_dir());
        for name in ["sub", "a.txt", "../x", "/", "/x"] {
            assert!(make(&root, "", true, name).is_err(), "{name}");
        }
        assert_eq!(path_in(&root, &root.join("sub/new")), "sub/new");
        let outside = path_in(&root.join("sub"), &root.join("a.txt"));
        assert_eq!(Path::new(&outside), root.join("a.txt"));
        assert!(path_in(Path::new(""), &root.join("a.txt")).starts_with('/'));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn knows_the_rows_of_new_things() {
        for new in [("", false), ("", true), ("a/b", false), ("a/b", true)] {
            assert_eq!(unnamed(&unnamed_id(new.0, new.1)), Some(new));
        }
        assert_eq!(unnamed("a/b"), None);
    }

    #[test]
    fn untitled_files_have_no_real_path() {
        assert!(is_untitled("/Untitled-1") && !is_untitled("Untitled-1"));
        assert_eq!(shown("/Untitled-1"), "Untitled-1");
        assert_eq!(shown("/tmp/a"), "/tmp/a");
    }
}
