//! What Git ignores, which the tree shows as well, in grey. A folder of it may hold any number of
//! files, so what is in one is only read while it is open.
use std::path::Path;
use std::rc::Rc;

use repo::Paths;

use crate::State;
use crate::entries::after_move;
use crate::source::within;

#[derive(Clone, Default, PartialEq)]
pub struct Ignored {
    /// Of the folders only the outermost ones, as Git says it.
    pub outer: Paths,
    /// What is in those that are open.
    pub inside: Paths,
}

/// The folders that `path` is in, from the outside in.
fn above(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(i, _)| &path[..i])
}

fn has(sorted: &[String], path: &str) -> bool {
    sorted.binary_search_by(|p| (**p).cmp(path)).is_ok()
}

impl Ignored {
    /// Whether `path` is in a folder that Git ignores as a whole.
    pub fn is_inside(&self, path: &str) -> bool {
        above(path).any(|folder| has(&self.outer.folders, folder))
    }

    /// Whether Git ignores `path`.
    pub fn holds(&self, path: &str) -> bool {
        has(&self.outer.files, path) || has(&self.outer.folders, path) || self.is_inside(path)
    }

    /// Reads what is in the folders that are, or lead to, one of `open`.
    fn look(&mut self, root: &Path, open: &[String]) {
        let mut found = Paths::default();
        let is_open = |folder: &str| open.iter().any(|o| within(o, folder));
        let outer = self.outer.folders.iter();
        let mut left: Vec<String> = outer.filter(|f| is_open(f)).cloned().collect();
        while let Some(folder) = left.pop() {
            // It may be gone by now, or closed to us.
            let mut level = repo::look_in(root, &folder).unwrap_or_default();
            // One that is alone shares the row of the folder it is in, and opens with it.
            let alone = level.files.is_empty() && level.folders.len() == 1;
            left.extend(
                level
                    .folders
                    .iter()
                    .filter(|f| alone || is_open(f))
                    .cloned(),
            );
            found.files.append(&mut level.files);
            found.folders.append(&mut level.folders);
            if found.files.len() + found.folders.len() >= repo::FOLDER_LIMIT {
                break;
            }
        }
        found.sort();
        self.inside = found;
    }

    /// Has what is at or in `old`, which may be a folder, be called `new`.
    pub fn moved(&mut self, old: &str, new: &str, is_folder: bool) {
        // What left an ignored folder is only known once Git says what it is now.
        if self.is_inside(old) && !self.is_inside(new) {
            let paths = &mut self.outer;
            let all = if is_folder {
                &mut paths.folders
            } else {
                &mut paths.files
            };
            all.push(old.to_owned());
        }
        for paths in [&mut self.outer, &mut self.inside] {
            for path in paths.files.iter_mut().chain(&mut paths.folders) {
                if let Some(new) = after_move(path, old, new) {
                    *path = new;
                }
            }
            paths.sort();
        }
    }
}

impl State {
    /// Takes in what Git ignores now. Says whether that is news, which the tree does not show yet.
    pub fn hold_ignored(&mut self, outer: Paths) -> bool {
        let news = self.ignored.outer != outer;
        if news {
            Rc::make_mut(&mut self.ignored).outer = outer;
        }
        // Either may have changed.
        self.read_ignored(None) | news
    }

    /// Reads what is in the ignored folders that are open in the tree, and in `also`. Says whether
    /// that is news, which the tree does not show yet.
    pub fn read_ignored(&mut self, also: Option<&str>) -> bool {
        if self.ignored.outer.folders.is_empty() && self.ignored.inside == Paths::default() {
            return false;
        }
        let mut open = self.open_folders();
        open.extend(also.map(str::to_owned));
        let mut new = (*self.ignored).clone();
        new.look(&self.edits.root, &open);
        let news = new != *self.ignored;
        if news {
            self.ignored = new.into();
        }
        news
    }

    /// Shows what is in the ignored folders that are open, and in `also`, as it is now.
    pub fn look_in_ignored(&mut self, also: Option<&str>) {
        if self.read_ignored(also) {
            let paths = std::mem::take(&mut self.paths);
            self.list_files(paths);
        }
    }

    /// Sees to it that the tree has rows for `path` and what is beside it, if that is in an ignored
    /// folder.
    pub fn find_ignored(&mut self, path: &str) {
        if self.ignored.is_inside(path)
            && let Some((folder, _)) = path.rsplit_once('/')
        {
            self.look_in_ignored(Some(folder));
        }
    }

    /// Follows a row of the tree that was opened or closed.
    pub fn toggled(&mut self, id: &str) {
        if self.explorer.is_expanded(id) && self.ignored.holds(id) {
            self.look_in_ignored(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_is_in_an_ignored_folder() {
        let mut i = Ignored::default();
        i.outer.files = vec!["a/.env".to_owned()];
        i.outer.folders = vec!["out".to_owned()];
        for path in ["a/.env", "out", "out/x", "out/x/y"] {
            assert!(i.holds(path), "{path}");
        }
        for path in ["a", "outer", "a/out", "a/.env2"] {
            assert!(!i.holds(path), "{path}");
        }
        assert!(i.is_inside("out/x") && !i.is_inside("out"));
        i.moved("out", "b/new", true);
        assert!(i.holds("b/new/x") && !i.holds("out"));
        // Nothing is known yet of what is in it.
        i.moved("b/new/deep", "deep", true);
        assert!(i.holds("deep/y") && i.holds("b/new"));
    }
}
