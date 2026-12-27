//! What the windows of the app know of each other: which one opens what the Finder, the Dock or the
//! `beak` command hands to the app, and which small windows belong to which.
//!
//! A small window has tabs and nothing else. It belongs to the window that they were dragged out of,
//! and a file is open in only one of those that belong together.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rune::{Tx, Waker};

use crate::buffers::Buffer;
use crate::diff_tabs::View;
use crate::edit::Then;
use crate::entries::after_move;
use crate::files::{is_untitled, path_in};
use crate::tabs::Act;
use crate::{State, commands, panes};

/// What a window asks of another.
#[derive(Clone)]
pub enum Note {
    Open(PathBuf),
    /// Goes to the tab of this file, and to a line.
    Go(String, Option<u32>),
    /// Runs the command at this place among all.
    Run(usize),
    /// Does this with the file at this path.
    Tab(Act, String),
    Commit(String),
    /// Takes these tabs, of which the one at this path shows.
    Take(Vec<Taken>, Option<String>),
    /// Gives its tabs to the window that it belongs to.
    Return,
    /// The tabs that were to come stay where they are.
    Stay,
    Close,
    /// A file or folder has another name.
    Moved(String, String),
    /// These went to the Trash.
    Gone(Vec<String>),
}

/// A tab on its way to another window.
pub struct Taken {
    tab: Buffer,
    disk: String,
    unsaved: Option<String>,
}

impl Clone for Taken {
    fn clone(&self) -> Taken {
        Taken {
            tab: self.tab.again(),
            disk: self.disk.clone(),
            unsaved: self.unsaved.clone(),
        }
    }
}

struct Window {
    key: String,
    place: Place,
    /// Empty when no folder is open.
    root: PathBuf,
    waker: Waker,
    /// To do as soon as it wakes up.
    inbox: Vec<Note>,
    /// The files that it has open, and those with unsaved text.
    open: Vec<String>,
    unsaved: Vec<String>,
}

/// What a window is called from one run to the next, and which one it belongs to if it is small.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub id: u64,
    pub owner: Option<u64>,
}

impl Place {
    pub fn new() -> Place {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // No two runs start in the same millisecond, or open thousands of windows.
        let _ = NEXT.compare_exchange(
            0,
            crate::kept::now() * 1000,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        Place {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            owner: None,
        }
    }

    /// The window that this one and the small ones around it belong to.
    pub fn family(self) -> u64 {
        self.owner.unwrap_or(self.id)
    }
}

thread_local! {
    /// The one used last comes last.
    static WINDOWS: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
}

/// Notes that the window `key` shows `root`.
pub fn shows(key: &str, place: Place, root: &Path, waker: Waker) {
    let before = WINDOWS.with_borrow_mut(|all| match all.iter_mut().find(|w| w.key == key) {
        Some(w) => {
            root.clone_into(&mut w.root);
            w.waker = waker;
            Some(std::mem::replace(&mut w.place, place).id)
        }
        None => {
            all.push(Window {
                key: key.to_owned(),
                place,
                root: root.to_owned(),
                waker,
                inbox: Vec::new(),
                open: Vec::new(),
                unsaved: Vec::new(),
            });
            None
        }
    });
    if let Some(before) = before.filter(|id| *id != place.id) {
        // Those that belonged to what it was are on their own now.
        wake(|w| w.place.owner == Some(before), None);
    }
}

pub fn focused(key: &str) {
    WINDOWS.with_borrow_mut(|all| {
        if let Some(at) = all.iter().position(|w| w.key == key) {
            all[at..].rotate_left(1);
        }
    });
}

pub fn closed(key: &str) {
    WINDOWS.with_borrow_mut(|all| all.retain(|w| w.key != key));
}

/// Wakes the windows that are `meant`, with something to do. Says whether there are any.
fn wake(meant: impl Fn(&Window) -> bool, note: Option<Note>) -> bool {
    let wakers: Vec<_> = WINDOWS.with_borrow_mut(|all| {
        let meant = all.iter_mut().filter(|w| meant(w));
        let told = meant.map(|w| {
            w.inbox.extend(note.clone());
            w.waker.clone()
        });
        told.collect()
    });
    wakers.iter().for_each(|wake| wake());
    !wakers.is_empty()
}

/// Goes to the window that shows `folder`, if there is one.
pub fn go_to_folder(folder: &Path) -> bool {
    let shows = |w: &Window| w.place.owner.is_none() && w.root == folder;
    wake(shows, Some(Note::Open(folder.to_owned())))
}

/// Has all windows look at what they share.
pub fn wake_all() {
    wake(|_| true, None);
}

fn any(is: impl Fn(&Window) -> bool) -> bool {
    WINDOWS.with_borrow(|all| all.iter().any(is))
}

/// Which of the windows on `roots` is to open `path`: the one that shows that folder, or the
/// innermost folder with that file, or else the one used last.
fn pick(roots: &[&Path], path: &Path, folder: bool) -> Option<usize> {
    let holds = |root: &Path| {
        !root.as_os_str().is_empty() && (path == root || !folder && path.starts_with(root))
    };
    let held = (0..roots.len()).filter(|i| holds(roots[*i]));
    held.max_by_key(|i| roots[*i].components().count())
        .or(roots.len().checked_sub(1))
}

impl State {
    /// Whether this window has tabs and nothing else, and belongs to another.
    pub fn is_small(&self) -> bool {
        self.place.owner.is_some()
    }

    /// Asks this of the window that this one belongs to. Says whether there is one.
    pub fn ask_owner(&self, note: Note) -> bool {
        let owner = self.place.owner;
        owner.is_some_and(|id| wake(|w| w.place.id == id, Some(note)))
    }

    /// Tells the others that belong together with this one.
    pub fn tell_family(&self, note: Note) {
        let family = self.place.family();
        wake(
            |w| w.key != self.key && w.place.family() == family,
            Some(note),
        );
    }

    /// Goes to the file at `path` in the other window that has it open, if one does that belongs
    /// together with this one.
    pub fn go_elsewhere(&self, path: &str, line: Option<u32>) -> bool {
        self.is_elsewhere(path)
            && wake(
                |w| self.holds(w, path),
                Some(Note::Go(path.to_owned(), line)),
            )
    }

    pub fn is_elsewhere(&self, path: &str) -> bool {
        !is_untitled(path) && any(|w| self.holds(w, path))
    }

    /// Whether `w` is another window, belongs together with this one, and has `path` open.
    fn holds(&self, w: &Window, path: &str) -> bool {
        let family = self.place.family();
        w.key != self.key && w.place.family() == family && w.open.iter().any(|p| p == path)
    }

    /// Opens `paths`, each in the window that suits it.
    pub fn open_from_outside(&mut self, paths: &[PathBuf], tx: &mut Tx) {
        for path in paths {
            let folder = path.is_dir();
            let real = if folder {
                repo::open(path).map(|(root, _)| root).ok()
            } else {
                std::fs::canonicalize(path).ok()
            };
            let real = real.unwrap_or_else(|| path.clone());
            let key = WINDOWS.with_borrow(|all| {
                let all: Vec<_> = all.iter().filter(|w| w.place.owner.is_none()).collect();
                let roots: Vec<&Path> = all.iter().map(|w| w.root.as_path()).collect();
                pick(&roots, &real, folder).map(|at| all[at].key.clone())
            });
            let there = key.filter(|key| *key != self.key);
            let note = || Some(Note::Open(real.clone()));
            if !there.is_some_and(|key| wake(|w| w.key == key, note())) {
                self.open_here(&real, tx);
            }
        }
    }

    /// Does what other windows asked of this one, and sees to it that they know what it has open.
    pub fn poll_windows(&mut self, tx: &mut Tx) -> bool {
        let notes = WINDOWS.with_borrow_mut(|all| {
            let window = all.iter_mut().find(|w| w.key == self.key);
            window.map(|w| std::mem::take(&mut w.inbox))
        });
        let notes = notes.unwrap_or_default();
        let mut changed = !notes.is_empty();
        for note in notes {
            self.on_note(note, tx);
        }
        if let Some(owner) = self.place.owner
            && !any(|w| w.place.id == owner)
        {
            // It gave up what this one belonged to.
            self.place.owner = None;
            if let Some(waker) = self.waker.clone() {
                shows(&self.key, self.place, &self.edits.root, waker);
            }
            changed = true;
        }
        WINDOWS.with_borrow_mut(|all| {
            if let Some(w) = all.iter_mut().find(|w| w.key == self.key) {
                let open = self.panes().flat_map(|p| &p.open);
                w.open = open.map(|b| b.path.clone()).collect();
                w.unsaved = self.edits.unsaved().map(str::to_owned).collect();
            }
        });
        if self.closing && !self.waits_for_small() {
            self.closing = false;
            self.close_window(tx);
            changed = true;
        }
        let empty = self.panes().all(|p| p.open.is_empty());
        if self.is_small() && empty && self.edits.ask.is_none() && self.leaving.is_none() {
            self.give_up(Then::CloseWindow, tx);
        }
        changed
    }

    fn on_note(&mut self, note: Note, tx: &mut Tx) {
        match note {
            Note::Open(path) => return self.open_here(&path, tx),
            Note::Go(path, line) => {
                self.use_pane_of(&path);
                self.open_in_window(&path, line, true, tx);
            }
            Note::Run(at) => commands::run_for_other(at, self, tx),
            Note::Tab(act, path) => self.on_tab(act, &path, tx),
            Note::Commit(id) => self.go_to_commit(&id, tx),
            Note::Take(tabs, current) => self.take_tabs(tabs, current, tx),
            Note::Return => return self.return_tabs(),
            Note::Stay => {
                self.closing = false;
                return;
            }
            Note::Close => return self.close_window(tx),
            Note::Moved(old, new) => return self.follow_move(&old, &new),
            Note::Gone(paths) => {
                // Text that is not saved is the last there is.
                let gone = |p: &str| paths.iter().any(|g| after_move(p, g, "").is_some());
                let open = self.panes().flat_map(|p| &p.open).map(|b| &b.path);
                let open = open.filter(|p| gone(p) && !self.edits.is_unsaved(p));
                let open: Vec<_> = open.cloned().collect();
                return self.drop_tabs(&open);
            }
        }
        tx.focus_window(self.key.clone());
    }

    fn open_here(&mut self, path: &Path, tx: &mut Tx) {
        if path.is_dir() {
            let blank = !self.edits.has_folder() && self.buffers.open.is_empty();
            if blank {
                self.change_folder(path, tx);
            } else if self.edits.root != path {
                crate::open_window(Some(path.to_owned()));
                return;
            }
        } else {
            let path = path_in(&self.edits.root, path);
            if !self.has(&path) && self.go_elsewhere(&path, None) {
                return;
            }
            self.open(&path, None, true, tx);
        }
        tx.focus_window(self.key.clone());
    }

    /// Whether unsaved text in small windows is still to be brought here.
    fn waits_for_small(&self) -> bool {
        any(|w| w.place.owner == Some(self.place.id) && !w.unsaved.is_empty())
    }

    /// Closes the window, after asking about what runs in its terminals, and what is not saved in it and
    /// those that belong to it.
    pub fn close_window(&mut self, tx: &mut Tx) {
        if self.waits_for_small() {
            // One question for all is asked here, once they gave their tabs back.
            self.closing = true;
            let id = Some(self.place.id);
            wake(
                |w| w.place.owner == id && !w.unsaved.is_empty(),
                Some(Note::Return),
            );
            return;
        }
        // First, as text that is thrown away for a window that stays would be a loss.
        if self.asks_to_end(&Then::CloseWindow) {
            return;
        }
        let unsaved = self.edits.unsaved().map(str::to_owned).collect();
        self.leave(unsaved, Then::CloseWindow, tx);
    }

    /// Closes the small windows of this one, which has closed.
    pub fn close_small(&self) {
        let id = Some(self.place.id);
        wake(|w| w.place.owner == id, Some(Note::Close));
    }

    /// Gives the tabs to the window that this one belongs to. Without any, this one closes.
    pub fn return_tabs(&mut self) {
        // Diffs stay behind, but not what was typed in them.
        let open = self.panes().flat_map(|p| &p.open);
        let diffs = open.filter(|b| b.diff.is_some()).map(|b| b.path.clone());
        let diffs: Vec<_> = diffs.collect();
        self.drop_tabs(&diffs);
        self.adopt_lost();
        let open = || self.panes().flat_map(|p| &p.open);
        let owner = self.place.owner;
        let taken = open().find(|b| {
            let there = |w: &Window| Some(w.place.id) == owner && w.unsaved.contains(&b.path);
            !is_untitled(&b.path) && any(there)
        });
        if let Some(path) = taken.map(|b| b.path.clone()) {
            let message = format!("{path} has other changes in the main window. Save them first.");
            self.ask_owner(Note::Stay);
            self.notice("Can\u{2019}t move back", message);
            return;
        }
        // What is on both sides goes there once.
        let here = &self.buffers;
        let twice = |b: &&Buffer| here.has(&b.path) && !here.open.iter().any(|o| o.id == b.id);
        let tabs = open().filter(|b| !twice(b)).map(|b| Taken {
            tab: b.again(),
            disk: self.edits.disk(&b.path).unwrap_or_default().to_owned(),
            unsaved: self.edits.draft(&b.path).map(str::to_owned),
        });
        let current = self.buffers.current().map(|b| b.path.clone());
        if !self.ask_owner(Note::Take(tabs.collect(), current)) {
            return;
        }
        let open: Vec<_> = open().map(|b| b.path.clone()).collect();
        for path in &open {
            self.edits.forget(path);
        }
        // Whatever was asked about them no longer is for this window.
        self.edits.ask = None;
        self.drop_tabs(&open);
    }

    fn take_tabs(&mut self, tabs: Vec<Taken>, current: Option<String>, tx: &mut Tx) {
        let mut shown = self.buffers.active;
        for t in tabs {
            let Taken {
                mut tab,
                disk,
                unsaved,
            } = t;
            let on = Some(&tab.path) == current.as_ref();
            if is_untitled(&tab.path) {
                tab.path = self.free_name();
            }
            let path = tab.path.clone();
            self.edits.opened(&path, &disk);
            if let Some(text) = unsaved {
                self.edits.changed(&path, text);
            }
            let open = &mut self.buffers.open;
            let at = open.iter().position(|b| b.path == path);
            let at = at.unwrap_or_else(|| {
                open.push(tab);
                open.len() - 1
            });
            if on {
                shown = at;
            }
        }
        self.refresh();
        self.stale = true;
        self.buffers.activate(shown, tx);
        self.buffers.focus();
        self.scroll_back();
    }

    /// Whether an open file at or in `old` would get the path of another one once that is `new`,
    /// which is no longer on disk but may be the last there is of its text.
    pub fn is_taken_by_text(&self, old: &str, new: &str) -> bool {
        let family = self.place.family();
        let mut open: Vec<String> = WINDOWS.with_borrow(|all| {
            let others = all.iter();
            let others = others.filter(|w| w.key != self.key && w.place.family() == family);
            others.flat_map(|w| w.open.iter().cloned()).collect()
        });
        let own = self.panes().flat_map(|p| &p.open);
        open.extend(own.map(|b| b.path.clone()));
        let mut targets = open.iter().filter_map(|p| after_move(p, old, new));
        // Nobody knows here what is unsaved in another window.
        targets.any(|p| {
            after_move(&p, old, new).is_none()
                && (self.edits.is_unsaved(&p) || self.is_elsewhere(&p))
        })
    }

    /// Closes the tabs of deleted files whose paths open ones get as `old` becomes `new`.
    fn make_way(&mut self, old: &str, new: &str) {
        let stays = |p: &str| after_move(p, old, new).is_none();
        let path_of = |b: &Buffer| match &b.diff {
            Some(View {
                commit: None,
                file: Some((_, path)),
            }) => Some(path.clone()),
            Some(_) => None,
            None => Some(b.path.clone()),
        };
        // A diff and a file may both be open for one path.
        let kind = |b: &Buffer| match &b.diff {
            Some(View { file, .. }) => file.as_ref().map(|(staged, _)| *staged),
            None => None,
        };
        let open = self.panes().flat_map(|p| &p.open);
        let coming: Vec<_> = open
            .filter_map(|b| Some((kind(b), after_move(&path_of(b)?, old, new)?)))
            .collect();
        let mut any = false;
        for pane in std::iter::once(&mut self.buffers).chain(&mut self.beside) {
            let goes = |b: &Buffer| {
                path_of(b).is_some_and(|p| stays(&p) && coming.contains(&(kind(b), p)))
            };
            while let Some(i) = pane.open.iter().position(goes) {
                pane.take(i);
                any = true;
            }
        }
        for (_, path) in coming.iter().filter(|(kind, p)| kind.is_none() && stays(p)) {
            self.edits.forget(path);
            self.buffers.recent.retain(|p| p != path);
        }
        if any {
            self.settle();
        }
    }

    /// Has the tabs of what was `old` go by its new name.
    pub fn follow_move(&mut self, old: &str, new: &str) {
        self.make_way(old, new);
        let moved = |p: &mut String| {
            if let Some(new) = after_move(p, old, new) {
                *p = new;
            }
        };
        self.edits.moved(old, new);
        self.move_notes(old, new);
        for b in panes::all(&mut self.buffers, &mut self.beside) {
            moved(&mut b.path);
            // One of a commit stays what it was.
            if let Some(View {
                commit: None,
                file: Some((_, path)),
            }) = &mut b.diff
            {
                moved(path);
                b.path = b.diff.as_ref().map(View::key).unwrap_or_default();
            }
        }
        self.buffers.recent.iter_mut().for_each(moved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_window_that_shows_it_or_the_last() {
        let roots = ["/a", "", "/a/b", "/c"].map(Path::new);
        let of = |path: &str, folder| pick(&roots, Path::new(path), folder);
        assert_eq!(of("/a/x", false), Some(0));
        assert_eq!(of("/a/b/x", false), Some(2));
        assert_eq!(of("/ab", false), Some(3));
        assert_eq!(of("/a", true), Some(0));
        assert_eq!(of("/a/x", true), Some(3));
        assert_eq!(pick(&[], Path::new("/a"), true), None);
    }
}
