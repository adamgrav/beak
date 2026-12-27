//! Which files of a diff were looked through already.
//!
//! A mark is on what changed in the file, not on the file: it goes away by itself when that is no
//! longer what was seen, and stays when the same change is staged or committed.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use repo::Change;
use rune::Tx;

use crate::diff_tabs::View;
use crate::{State, kept, review};

/// How many marks are kept for a repository. The oldest go first.
const MOST: usize = 5000;

#[derive(Default)]
pub struct Reviewed {
    /// What was seen, by `Change::print`, and when it was marked.
    marks: BTreeMap<u64, u64>,
    /// The files on the page that are folded because they are marked.
    folded: BTreeSet<(Option<String>, bool, String)>,
}

impl Reviewed {
    /// Reads the marks for the repository at `root`, which another window may have changed.
    pub fn read(&mut self, root: &Path) {
        let Some(file) = review::file("reviewed", root) else {
            return;
        };
        let marks = match std::fs::read(file) {
            Ok(text) => serde_json::from_slice(&text).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(BTreeMap::new()),
            Err(_) => None,
        };
        if let Some(marks) = marks {
            self.marks = marks;
        }
    }

    pub fn has(&self, c: &Change) -> bool {
        c.print != 0 && self.marks.contains_key(&c.print)
    }

    /// How many of `changes` are marked.
    pub fn count(&self, changes: &[Change]) -> usize {
        changes.iter().filter(|c| self.has(c)).count()
    }

    fn set(&mut self, print: u64, on: bool) {
        if !on {
            self.marks.remove(&print);
            return;
        }
        self.marks.insert(print, kept::now());
        while self.marks.len() > MOST {
            let oldest = self.marks.iter().min_by_key(|(_, at)| **at);
            let oldest = *oldest.expect("there are some").0;
            self.marks.remove(&oldest);
        }
    }
}

impl State {
    /// Whether `file` of the diff is marked. Unsaved text was not there when it was.
    pub fn is_reviewed(&self, file: usize) -> bool {
        self.can_review(file) && self.change(file).is_some_and(|c| self.reviewed.has(c))
    }

    /// Whether `file` of the diff can be marked: not while it has unsaved text, or if what it holds
    /// could not be read.
    pub fn can_review(&self, file: usize) -> bool {
        let Some(c) = self.change(file) else {
            return false;
        };
        c.print != 0 && !(self.is_live(file) && self.edits.is_unsaved(&c.path))
    }

    /// Marks `file` of the diff, or takes the mark away. After a mark this goes on: to the next file
    /// without one or, on the page with all files, by folding this one.
    pub fn toggle_reviewed(&mut self, file: usize, tx: &mut Tx) {
        let print = self.change(file).map(|c| c.print);
        let Some(print) = print.filter(|_| self.can_review(file)) else {
            return;
        };
        let on = !self.is_reviewed(file);
        let root = self.edits.root.clone();
        self.reviewed.read(&root);
        self.reviewed.set(print, on);
        if let Some(to) = review::file("reviewed", &root) {
            let marks = &self.reviewed.marks;
            if let Err(e) = review::write(&to, (!marks.is_empty()).then_some(marks)) {
                self.notice("Couldn\u{2019}t keep the mark", e.to_string());
            }
        }
        if !self.one_file() {
            self.fold_reviewed();
        } else if on {
            self.go_to_unreviewed(tx);
        }
    }

    /// Opens the next file that is not marked, or the first one if there is none after this.
    fn go_to_unreviewed(&mut self, tx: &mut Tx) {
        let changes = self.viewed_changes();
        let at = self.places.first().map_or(0, |at| at + 1);
        let order = (at..changes.len()).chain(0..at.min(changes.len()));
        let mut left = order.filter(|i| !self.reviewed.has(&changes[*i]));
        let commit = self.viewed_commit().cloned();
        let next = left.next().map(|i| View::of(commit, &changes[i]));
        if let Some(view) = next {
            self.open_diff(view, false, tx);
        }
    }

    /// Folds what is marked on the page with all files, and opens again what is not any more. What
    /// was opened by hand stays open.
    pub fn fold_reviewed(&mut self) {
        let page = !self.one_file();
        let was = std::mem::take(&mut self.reviewed.folded);
        for key in &was {
            if !page || !self.shown.contains(key) {
                self.unfold_page(key);
            }
        }
        if !page {
            return;
        }
        for file in 0..self.shown.len() {
            let folded = was.contains(&self.shown[file]);
            let on = self.is_reviewed(file);
            if on != folded {
                if self.diff.editing() == Some(file) {
                    self.diff.stop_edit();
                }
                self.fold(file, on);
            }
            if on {
                self.reviewed.folded.insert(self.shown[file].clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulate::Scene;

    impl Scene {
        fn mark(&mut self, file: usize) {
            self.run(move |s, tx| s.toggle_reviewed(file, tx));
        }

        /// The files of the diff, and whether each is marked and folded.
        fn marks(&self) -> Vec<(&str, bool, bool)> {
            let s = &self.rt.state;
            let files = s.shown.iter().enumerate();
            files
                .map(|(i, (_, _, path))| (path.as_str(), s.is_reviewed(i), s.is_folded(i)))
                .collect()
        }
    }

    /// Two files and a page that changed, all on one page.
    fn changed(name: &str) -> Scene {
        let mut s = Scene::new(name);
        for file in ["a", "b", "c.md"] {
            s.write(file, "1\n");
        }
        s.commit("start");
        for file in ["a", "b", "c.md"] {
            s.write(file, "2\n");
        }
        s.work();
        s.run(|s, tx| {
            s.show(crate::Screen::Changes, tx);
            s.open_all(tx);
        });
        s
    }

    #[test]
    fn a_mark_lasts_as_long_as_the_change() {
        let mut s = changed("reviewed");
        let left = |path| (path, false, false);
        let seen = |path| (path, true, true);
        assert_eq!(s.marks(), ["a", "b", "c.md"].map(left));
        s.mark(0);
        s.mark(2);
        assert_eq!(s.marks(), [seen("a"), left("b"), seen("c.md")]);
        // Opened by hand, it stays open.
        s.run(|s, _| s.fold(0, false));
        s.write("b", "3\n");
        s.work();
        assert_eq!(s.marks(), [("a", true, false), left("b"), seen("c.md")]);
        // Staged, it is the same change.
        s.git(&["add", "a"]);
        s.work();
        assert_eq!(s.marks(), [seen("a"), left("b"), seen("c.md")]);
        s.write("c.md", "3\n");
        s.work();
        assert_eq!(s.marks(), [seen("a"), left("b"), left("c.md")]);
        // And back again.
        s.write("c.md", "2\n");
        s.work();
        assert_eq!(s.marks(), [seen("a"), left("b"), seen("c.md")]);
        s.mark(2);
        assert_eq!(s.marks(), [seen("a"), left("b"), left("c.md")]);
    }

    #[test]
    fn goes_on_to_what_is_left() {
        let mut s = changed("reviewed-one");
        let front = |s: &Scene| s.marks()[0].0.to_owned();
        s.run(|s, tx| {
            let view = View::of(None, &s.snapshot.changes[1]);
            s.show_diff(view.clone(), true, tx);
            s.open_diff(view, true, tx);
        });
        assert_eq!(front(&s), "b");
        s.mark(0);
        assert_eq!(front(&s), "c.md");
        s.mark(0);
        assert_eq!(front(&s), "a");
        s.mark(0);
        assert_eq!(s.marks(), [("a", true, false)]);
        s.mark(0);
        assert_eq!(s.marks(), [("a", false, false)]);
        s.run(|s, tx| s.open_all(tx));
        assert_eq!(
            s.marks(),
            [("a", false, false), ("b", true, true), ("c.md", true, true)]
        );
    }

    #[test]
    fn unsaved_text_was_not_seen() {
        let mut s = changed("reviewed-unsaved");
        s.mark(0);
        s.run(|s, _| {
            s.edits.opened("a", "2\n");
            s.edits.changed("a", "typed\n".to_owned());
        });
        assert!(!s.rt.state.is_reviewed(0));
        s.mark(0);
        s.run(|s, _| s.edits.changed("a", "2\n".to_owned()));
        assert!(s.rt.state.is_reviewed(0));
    }

    #[test]
    fn forgets_the_oldest() {
        let mut r = Reviewed {
            marks: (1..=MOST as u64).map(|n| (n, n)).collect(),
            folded: BTreeSet::new(),
        };
        r.set(0xffff_ffff, true);
        assert_eq!(r.marks.len(), MOST);
        assert!(!r.marks.contains_key(&1) && r.marks.contains_key(&0xffff_ffff));
        let text = serde_json::to_vec(&r.marks).unwrap();
        let again: BTreeMap<u64, u64> = serde_json::from_slice(&text).unwrap();
        assert_eq!(again, r.marks);
    }
}
