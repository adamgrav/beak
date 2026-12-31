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
    /// An empty window can adopt a project. Route the remaining files
    /// after it has decided whether to use that window or a new one.
    OpenProject(PathBuf, Vec<PathBuf>),
    /// Goes to the tab of this file, and to a line.
    Go(String, Option<u32>),
    /// Runs the command at this place among all.
    Run(usize),
    /// Does this with the file at this path.
    Tab(Act, String),
    Commit(String),
    /// Considers the offer still held by this window.
    Take(String),
    Accepted(Place, Vec<Receipt>, std::sync::Weak<()>),
    Refused(String),
    /// Gives its tabs to the window that it belongs to.
    Return,
    /// The tabs that were to come stay where they are.
    Stay(Vec<String>, std::sync::Weak<()>),
    Close,
    /// A file or folder has another name.
    Moved(String, String),
    /// These went to the Trash.
    Gone(Vec<String>),
}

/// Untitled tabs can have a different name in each window.
#[derive(Clone)]
pub struct Receipt {
    from: String,
    to: String,
    text: Option<String>,
}

/// Keep the tabs in the small window until the owner actually accepts.
struct Offer {
    ticket: std::sync::Weak<()>,
    tabs: Vec<Taken>,
    current: Option<String>,
}

struct Taken {
    tab: Buffer,
    disk: String,
    unsaved: Option<String>,
}

impl Offer {
    fn still_current(&self, s: &State) -> bool {
        self.tabs
            .iter()
            .all(|t| s.has(&t.tab.path) && s.edits.draft(&t.tab.path) == t.unsaved.as_deref())
            && s.edits
                .unsaved()
                .all(|p| self.tabs.iter().any(|t| t.tab.path == p))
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
    /// A window registered by open_as can still be waiting for its first poll.
    ready: bool,
    finder_front: bool,
    offer: Option<Offer>,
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
            if w.place != place || w.root != root {
                w.offer = None;
            }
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
                ready: false,
                finder_front: false,
                offer: None,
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
    let owner = WINDOWS.with_borrow_mut(|all| {
        let i = all.iter().position(|w| w.key == key)?;
        all.remove(i).place.owner
    });
    if let Some(id) = owner {
        wake(|w| w.place.id == id, None);
    }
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

/// Focus requests made in earlier windows can run again as their inboxes
/// are drained. Remember the final destination until all windows have run.
fn finder_front(path: &Path, folder: bool) {
    WINDOWS.with_borrow_mut(|all| {
        let mains: Vec<_> = all.iter().filter(|w| w.place.owner.is_none()).collect();
        let roots: Vec<_> = mains.iter().map(|w| w.root.as_path()).collect();
        let Some(at) = pick(&roots, path, folder) else {
            return;
        };
        let main = mains[at];
        let mut target = main;
        if !folder {
            let file = path_in(&main.root, path);
            if let Some(owner) = all
                .iter()
                .find(|w| w.place.owner == Some(main.place.id) && w.open.contains(&file))
            {
                target = owner;
            }
        }
        let key = target.key.clone();
        let pending = all.iter().any(opening);
        for w in all {
            w.finder_front = pending && w.key == key;
        }
    });
}

fn opening(w: &Window) -> bool {
    !w.ready
        || w.inbox
            .iter()
            .any(|n| matches!(n, Note::Open(_) | Note::OpenProject(..) | Note::Go(..)))
}

fn take_finder_front(all: &mut [Window]) -> Option<String> {
    let i = all.iter().position(|w| w.finder_front)?;
    if all.iter().any(opening) {
        return None;
    }
    all[i].finder_front = false;
    Some(all[i].key.clone())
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
        owner.is_some_and(|id| {
            wake(
                |w| w.place.id == id && w.root == self.edits.root,
                Some(note),
            )
        })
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
        // AppKit can send the next batch before a blank window has
        // adopted its project. Finish that decision before picking roots
        // again, including when the first batch was just the folder.
        if WINDOWS.with_borrow_mut(|all| {
            for w in all {
                for note in &mut w.inbox {
                    if let Note::OpenProject(_, rest) = note {
                        rest.extend_from_slice(paths);
                        return true;
                    }
                }
            }
            false
        }) {
            return;
        }
        let mut last = None;
        for (i, path) in paths.iter().enumerate() {
            let folder = path.is_dir();
            let real = if folder {
                repo::open(path).map(|(root, _)| root).ok()
            } else {
                std::fs::canonicalize(path).ok()
            };
            let real = real.unwrap_or_else(|| path.clone());
            if i + 1 == paths.len() {
                last = Some((real.clone(), folder));
            }
            let target = WINDOWS.with_borrow(|all| {
                let all: Vec<_> = all.iter().filter(|w| w.place.owner.is_none()).collect();
                let roots: Vec<&Path> = all.iter().map(|w| w.root.as_path()).collect();
                let w = all[pick(&roots, &real, folder)?];
                let new = folder && w.root != real;
                Some((w.key.clone(), new, w.root.as_os_str().is_empty()))
            });
            let Some((key, new, empty)) = target.filter(|(key, ..)| *key != self.key) else {
                self.open_here(&real, tx);
                continue;
            };
            // Register a new root immediately. Deferring this to the last
            // window's inbox could misroute files later in the same batch.
            if new && !empty {
                crate::open_window(Some(real));
                continue;
            }
            let note = if new {
                Note::OpenProject(real.clone(), paths[i + 1..].to_vec())
            } else {
                Note::Open(real.clone())
            };
            if !wake(|w| w.key == key, Some(note)) {
                self.open_here(&real, tx);
            } else if new {
                return;
            }
        }
        if let Some((path, folder)) = last {
            finder_front(&path, folder);
        }
    }

    /// Does what other windows asked of this one, and sees to it that they know what it has open.
    pub fn poll_windows(&mut self, tx: &mut Tx) -> bool {
        let notes = WINDOWS.with_borrow_mut(|all| {
            let window = all.iter_mut().find(|w| w.key == self.key);
            window.map(|w| {
                w.ready = true;
                std::mem::take(&mut w.inbox)
            })
        });
        let notes = notes.unwrap_or_default();
        let mut changed = !notes.is_empty();
        for note in notes {
            self.on_note(note, tx);
        }
        if let Some(key) = WINDOWS.with_borrow_mut(|all| take_finder_front(all)) {
            tx.focus_window(key);
        }
        if let Some(owner) = self.place.owner
            && !any(|w| w.place.id == owner && w.root == self.edits.root)
        {
            // It gave up what this one belonged to.
            self.place.owner = None;
            if let Some(waker) = self.waker.clone() {
                shows(&self.key, self.place, &self.edits.root, waker);
            }
            changed = true;
        }
        let released = WINDOWS.with_borrow_mut(|all| {
            if let Some(w) = all.iter_mut().find(|w| w.key == self.key) {
                if w.offer.as_ref().is_some_and(|o| !o.still_current(self)) {
                    w.offer = None;
                }
                let open = self.panes().flat_map(|p| &p.open);
                w.open = open.map(|b| b.path.clone()).collect();
                let dirty = !w.unsaved.is_empty();
                w.unsaved = self.edits.unsaved().map(str::to_owned).collect();
                return dirty && w.unsaved.is_empty();
            }
            false
        });
        if released && let Some(id) = self.place.owner {
            // The owner could be waiting to ask about all the drafts at once.
            wake(|w| w.place.id == id, None);
        }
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

    /// Quit can run between the owner's transfer and the next poll here.
    /// Settle replies to transfers before writing the last snapshot.
    pub fn finish_return(&mut self, tx: &mut Tx) {
        while let Some(note) = WINDOWS.with_borrow_mut(|all| {
            let w = all.iter_mut().find(|w| w.key == self.key)?;
            let i = w
                .inbox
                .iter()
                .position(|n| matches!(n, Note::Accepted(..) | Note::Stay(..)))?;
            Some(w.inbox.remove(i))
        }) {
            self.on_note(note, tx);
        }
    }

    fn on_note(&mut self, note: Note, tx: &mut Tx) {
        match note {
            Note::Open(path) => return self.open_here(&path, tx),
            Note::OpenProject(path, rest) => {
                self.open_here(&path, tx);
                return self.open_from_outside(&rest, tx);
            }
            Note::Go(path, line) => {
                self.use_pane_of(&path);
                self.open_in_window(&path, line, true, tx);
            }
            Note::Run(at) => commands::run_for_other(at, self, tx),
            Note::Tab(act, path) => self.on_tab(act, &path, tx),
            Note::Commit(id) => self.go_to_commit(&id, tx),
            Note::Take(from) => {
                let pending = WINDOWS.with_borrow_mut(|all| {
                    let w = all.iter_mut().find(|w| w.key == from)?;
                    if w.place.owner != Some(self.place.id) || w.root != self.edits.root {
                        return None;
                    }
                    let offer = w.offer.take()?;
                    offer.ticket.upgrade()?;
                    Some((w.place, offer))
                });
                let Some((place, offer)) = pending else {
                    self.closing = false;
                    return;
                };
                for t in &offer.tabs {
                    let path = &t.tab.path;
                    if !is_untitled(path) && self.edits.is_unsaved(path) {
                        self.closing = false;
                        wake(|w| w.key == from, Some(Note::Refused(path.clone())));
                        return;
                    }
                }
                let tabs = self.take_tabs(offer.tabs, offer.current, tx);
                self.keep_with(from.clone(), crate::kept::Kept::default());
                let accepted = Note::Accepted(place, tabs, self.edits.ticket());
                wake(|w| w.key == from, Some(accepted));
            }
            Note::Accepted(place, tabs, ticket) => {
                if self.place != place {
                    return;
                }
                let mut released = Vec::new();
                let mut stayed = Vec::new();
                for Receipt { from, to, text } in tabs {
                    if self.edits.draft(&from) == text.as_deref() {
                        self.edits.forget(&from);
                        released.push(from);
                    } else if self.has(&from) {
                        stayed.push(to);
                    }
                }
                self.drop_tabs(&released);
                if !stayed.is_empty() || self.edits.unsaved().next().is_some() {
                    // A late keystroke kept the file here. Checkpoint it before
                    // asking the owner to give up its earlier copy.
                    if !self.keep(true) && crate::kept::enabled() {
                        stayed.clear();
                    }
                    self.ask_owner(Note::Stay(stayed, ticket));
                } else {
                    self.edits.ask = None;
                }
                return;
            }
            Note::Refused(path) => {
                let message =
                    format!("{path} has other changes in the main window. Save them first.");
                self.notice("Can\u{2019}t move back", message);
            }
            Note::Return => return self.return_tabs(),
            Note::Stay(paths, ticket) => {
                self.closing = false;
                // Any intervening edit revokes this ticket. Keep both drafts
                // if the other copy might now be useful in its own right.
                if !paths.is_empty() && ticket.upgrade().is_some() {
                    for path in &paths {
                        self.edits.forget(path);
                    }
                    self.drop_tabs(&paths);
                    let _ = self.keep(false);
                }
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
        // What is on both sides goes there once.
        let here = &self.buffers;
        let twice = |b: &&Buffer| here.has(&b.path) && !here.open.iter().any(|o| o.id == b.id);
        let tabs = open().filter(|b| !twice(b)).map(|b| Taken {
            tab: b.again(),
            disk: self.edits.disk(&b.path).unwrap_or_default().to_owned(),
            unsaved: self.edits.draft(&b.path).map(str::to_owned),
        });
        let current = self.buffers.current().map(|b| b.path.clone());
        let offer = Offer {
            ticket: self.edits.ticket(),
            tabs: tabs.collect(),
            current,
        };
        let ready = WINDOWS.with_borrow_mut(|all| {
            let Some(w) = all.iter_mut().find(|w| w.key == self.key) else {
                return false;
            };
            if w.offer.is_some() || w.inbox.iter().any(|n| matches!(n, Note::Accepted(..))) {
                return false;
            }
            w.offer = Some(offer);
            true
        });
        if ready && !self.ask_owner(Note::Take(self.key.clone())) {
            WINDOWS.with_borrow_mut(|all| {
                if let Some(w) = all.iter_mut().find(|w| w.key == self.key) {
                    w.offer = None;
                }
            });
        }
    }

    fn take_tabs(
        &mut self,
        tabs: Vec<Taken>,
        current: Option<String>,
        tx: &mut Tx,
    ) -> Vec<Receipt> {
        let mut receipts = Vec::with_capacity(tabs.len());
        let mut shown = self.buffers.active;
        for t in tabs {
            let Taken {
                mut tab,
                disk,
                unsaved,
            } = t;
            let on = Some(&tab.path) == current.as_ref();
            let from = tab.path.clone();
            if is_untitled(&tab.path) {
                tab.path = self.free_name();
            }
            let path = tab.path.clone();
            receipts.push(Receipt {
                from,
                to: path.clone(),
                text: unsaved.clone(),
            });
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
        receipts
    }

    /// Whether an open file at or in `old` would get the path of another one once that is `new`,
    /// which is no longer on disk but may be the last there is of its text.
    pub fn is_taken_by_text(&self, old: &str, new: &str) -> bool {
        let family = self.place.family();
        let replaced = |p: &str| crate::source::within(p, new) && !crate::source::within(p, old);
        self.edits.would_displace(old, new)
            || WINDOWS.with_borrow(|all| {
                let others = all
                    .iter()
                    .filter(|w| w.key != self.key && w.place.family() == family);
                others
                    .flat_map(|w| w.open.iter().chain(&w.unsaved))
                    .any(|p| replaced(p))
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
        if self.edits.would_displace(old, new) {
            self.notice("File moved", format!("{old} moved to {new} while you were editing. Your drafts still have their original names."));
            return;
        }
        self.make_way(old, new);
        let moved = |p: &mut String| {
            if let Some(new) = after_move(p, old, new) {
                *p = new;
            }
        };
        self.edits.moved(old, new);
        self.move_notes(old, new);
        self.move_history(old, new);
        for b in panes::all(&mut self.buffers, &mut self.beside) {
            if b.diff.is_none()
                && crate::source::within(&b.path, new)
                && !crate::source::within(&b.path, old)
            {
                b.refresh(&mut self.edits);
            }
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

    fn participating(key: &str, owner: Option<u64>) -> State {
        let mut s = State::load(key.into(), None);
        s.place.owner = owner;
        shows(key, s.place, &s.edits.root, std::sync::Arc::new(|| {}));
        s
    }

    fn edit(s: &mut State, text: &str) {
        s.edits.opened("a", "base");
        s.edits.changed("a", text.into());
        s.adopt_lost();
    }

    #[test]
    fn a_late_edit_after_return_does_not_leave_an_outdated_copy() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "draft");
        one.poll_windows(tx);
        one.return_tabs();
        main.poll_windows(tx);
        edit(&mut one, "later");
        one.poll_windows(tx);
        main.poll_windows(tx);
        assert_eq!(one.edits.draft("a"), Some("later"));
        assert!(!main.has("a"));
        assert!(!main.edits.is_unsaved("a"));
        closed("main");
        closed("first");
    }

    #[test]
    fn receiving_an_edit_before_the_reply_does_not_restore_the_earlier_copy() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "draft");
        one.return_tabs();
        main.poll_windows(tx);
        assert_eq!(main.edits.draft("a"), Some("draft"));
        edit(&mut main, "newer");
        one.finish_return(tx);
        assert!(!one.edits.is_unsaved("a"));
        assert_eq!(main.edits.draft("a"), Some("newer"));
        closed("main");
        closed("first");
    }

    #[test]
    fn edits_in_both_windows_after_acceptance_are_both_kept() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "draft");
        one.return_tabs();
        main.poll_windows(tx);
        edit(&mut one, "later");
        one.finish_return(tx);
        edit(&mut main, "also later");
        main.finish_return(tx);
        assert_eq!(one.edits.draft("a"), Some("later"));
        assert_eq!(main.edits.draft("a"), Some("also later"));
        closed("main");
        closed("first");
    }

    #[test]
    fn a_late_edit_to_an_untitled_tab_keeps_its_own_name() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        main.new_tab(tx);
        one.new_tab(tx);
        let first = one.buffers.current().unwrap().path.clone();
        main.edits.changed(&first, "original".into());
        one.edits.changed(&first, "draft".into());
        one.return_tabs();
        main.poll_windows(tx);
        let second = main.buffers.current().unwrap().path.clone();
        assert_ne!(first, second);
        one.edits.changed(&first, "later".into());
        one.finish_return(tx);
        main.finish_return(tx);
        assert_eq!(one.edits.draft(&first), Some("later"));
        assert_eq!(main.edits.draft(&first), Some("original"));
        assert!(!main.has(&second));
        closed("main");
        closed("first");
    }

    #[test]
    fn switching_worktrees_detaches_the_old_folders_windows() {
        let f = crate::simulate::Scene::new("worktree-child");
        f.write("a", "before");
        f.commit("base");
        let other = f.worktree("other");
        let mut main = State::load("main".into(), Some(&f.root));
        main.start(std::sync::Arc::new(|| {}));
        let mut one = State::load("child".into(), Some(&f.root));
        one.place.owner = Some(main.place.id);
        one.start(std::sync::Arc::new(|| {}));
        let tx = &mut Tx::default();
        edit(&mut one, "later");
        one.poll_windows(tx);
        assert!(main.is_elsewhere("a"));
        main.change_worktree(&other, tx);
        assert_eq!(main.edits.root, other);
        one.poll_windows(tx);
        assert!(!one.is_small());
        assert!(!main.is_elsewhere("a"));
        assert_eq!(one.edits.draft("a"), Some("later"));
        closed("main");
        closed("child");
    }

    #[test]
    fn quitting_between_acceptance_and_release_keeps_just_one_draft() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "unsaved");
        one.return_tabs();
        main.poll_windows(tx);
        one.finish_return(tx);
        assert!(one.edits.unsaved().next().is_none() && !one.has("a"));
        assert_eq!(main.edits.draft("a"), Some("unsaved"));
        closed("main");
        closed("first");
    }

    #[test]
    fn closing_owner_wakes_as_the_last_draft_returns() {
        let mut main = participating("main", None);
        let wakes = std::sync::Arc::new(AtomicU64::new(0));
        let count = wakes.clone();
        shows(
            "main",
            main.place,
            &main.edits.root,
            std::sync::Arc::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "unsaved");
        one.poll_windows(tx);
        main.close_window(tx);
        one.poll_windows(tx);
        main.poll_windows(tx);
        assert!(main.closing);
        let before = wakes.load(Ordering::Relaxed);
        one.poll_windows(tx);
        assert!(wakes.load(Ordering::Relaxed) > before);
        main.poll_windows(tx);
        assert!(!main.closing && main.edits.ask.is_some());
        assert_eq!(main.edits.draft("a"), Some("unsaved"));
        closed("main");
        closed("first");
    }

    #[test]
    fn a_changed_offer_moves_no_tabs_even_before_the_source_polls() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "one");
        one.edits.opened("b", "base");
        one.edits.changed("b", "two".into());
        one.adopt_lost();
        one.poll_windows(tx);
        one.return_tabs();
        one.edits.changed_lines("b", "later", false);
        main.poll_windows(tx);
        one.poll_windows(tx);
        assert!(main.edits.draft("a").is_none() && main.edits.draft("b").is_none());
        assert_eq!(one.edits.draft("a"), Some("one"));
        assert_eq!(one.edits.draft("b"), Some("later"));
        closed("main");
        closed("first");
    }

    #[test]
    fn two_handoffs_during_close_do_not_overwrite_one_another() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let mut two = participating("second", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "one");
        edit(&mut two, "two");
        one.poll_windows(tx);
        two.poll_windows(tx);
        main.close_window(tx);
        for _ in 0..3 {
            one.poll_windows(tx);
            two.poll_windows(tx);
            main.poll_windows(tx);
        }
        assert_eq!(main.edits.draft("a"), Some("one"));
        assert_eq!(two.edits.draft("a"), Some("two"));
        assert!(one.edits.draft("a").is_none());
        assert!(!main.closing && two.edits.ask.is_some());
        for key in ["main", "first", "second"] {
            closed(key)
        }
    }

    #[test]
    fn a_handoff_requires_the_same_owner_and_the_same_text() {
        let mut main = participating("main", None);
        let mut one = participating("first", Some(main.place.id));
        let tx = &mut Tx::default();
        edit(&mut one, "draft");
        one.return_tabs();
        main.place = Place::new();
        shows(
            "main",
            main.place,
            &main.edits.root,
            std::sync::Arc::new(|| {}),
        );
        main.poll_windows(tx);
        one.poll_windows(tx);
        assert!(main.edits.draft("a").is_none());
        assert_eq!(one.edits.draft("a"), Some("draft"));
        assert!(!one.is_small());
        one.place.owner = Some(main.place.id);
        shows(
            "first",
            one.place,
            &one.edits.root,
            std::sync::Arc::new(|| {}),
        );
        one.return_tabs();
        main.poll_windows(tx);
        edit(&mut one, "later");
        one.poll_windows(tx);
        assert_eq!(main.edits.draft("a"), Some("draft"));
        assert_eq!(one.edits.draft("a"), Some("later"));
        closed("main");
        closed("first");
    }

    #[test]
    fn finder_preserves_the_final_target_until_earlier_windows_are_ready() {
        let base = Path::new("/test/main");
        let project = base.join("project");
        let wake = std::sync::Arc::new(|| {});
        shows("main", Place::new(), base, wake.clone());
        shows("incoming", Place::new(), &project, wake);
        finder_front(&project, true);
        finder_front(&base.join("selected.txt"), false);
        WINDOWS.with_borrow_mut(|all| {
            assert_eq!(all.len(), 2);
            all[0].ready = true;
            assert_eq!(take_finder_front(all), None);
            all[1].ready = true;
            all[1].inbox.push(Note::Open(project.join("other.txt")));
            assert_eq!(take_finder_front(all), None);
            all[1].inbox.clear();
            assert_eq!(take_finder_front(all).as_deref(), Some("main"));
            assert_eq!(take_finder_front(all), None);
        });
        closed("incoming");
        closed("main");
    }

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
