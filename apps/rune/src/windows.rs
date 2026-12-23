//! Which window opens what the Finder, the Dock or the `beak` command hands to the app.
use std::cell::RefCell;
use std::path::{Path, PathBuf};

use rune::{Tx, Waker};

use crate::State;

struct Window {
    key: String,
    /// Empty when no folder is open.
    root: PathBuf,
    waker: Waker,
    /// To open as soon as it wakes up.
    inbox: Vec<PathBuf>,
}

thread_local! {
    /// The one used last comes last.
    static WINDOWS: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
}

/// Notes that the window `key` shows `root`.
pub fn shows(key: &str, root: &Path, waker: Waker) {
    WINDOWS.with_borrow_mut(|all| match all.iter_mut().find(|w| w.key == key) {
        Some(w) => {
            root.clone_into(&mut w.root);
            w.waker = waker;
        }
        None => all.push(Window {
            key: key.to_owned(),
            root: root.to_owned(),
            waker,
            inbox: Vec::new(),
        }),
    });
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
            let elsewhere = WINDOWS.with_borrow_mut(|all| {
                let roots: Vec<&Path> = all.iter().map(|w| w.root.as_path()).collect();
                let at = pick(&roots, &real, folder)?;
                let window = &mut all[at];
                (window.key != self.key).then(|| {
                    window.inbox.push(real.clone());
                    window.waker.clone()
                })
            });
            match elsewhere {
                Some(wake) => wake(),
                None => self.open_here(&real, tx),
            }
        }
    }

    /// Opens what another window passed on to this one.
    pub fn open_passed_on(&mut self, tx: &mut Tx) -> bool {
        let paths = WINDOWS.with_borrow_mut(|all| {
            let window = all.iter_mut().find(|w| w.key == self.key);
            window.map(|w| std::mem::take(&mut w.inbox))
        });
        let paths = paths.unwrap_or_default();
        for path in &paths {
            self.open_here(path, tx);
        }
        !paths.is_empty()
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
            let path = crate::files::path_in(&self.edits.root, path);
            self.open(&path, None, true, tx);
        }
        tx.focus_window(self.key.clone());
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
