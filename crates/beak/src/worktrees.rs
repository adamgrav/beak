//! Going from one worktree of a repository to another in the same window. Each keeps its tabs and
//! the message being written for when the window comes back to it, and programs go on in terminals.
use std::path::{Path, PathBuf};

use repo::Glance;
use repo::worktrees::{Worktree, glances};
use rune::Tx;

use crate::edit::Then;
use crate::palette::List;
use crate::source::Wish;
use crate::windows::{self, Note};
use crate::{State, open_window};

/// Worktrees to go to, and how those are that were looked at by now.
pub struct Worktrees {
    pub all: Vec<Worktree>,
    pub seen: Vec<(PathBuf, Glance)>,
}

impl Worktrees {
    /// What stands beside `w` in the list.
    pub fn note(&self, w: &Worktree) -> String {
        let branch = w.branch.clone().unwrap_or_else(|| "no branch".to_owned());
        let seen = self.seen.iter().find(|(path, _)| *path == w.path);
        let changes = match seen.map_or(0, |(_, seen)| seen.changes) {
            0 => None,
            1 => Some("1 change".to_owned()),
            n => Some(format!("{n} changes")),
        };
        let here = w.current.then(|| "current".to_owned());
        let parts: Vec<_> = [Some(branch), changes, here]
            .into_iter()
            .flatten()
            .collect();
        parts.join(", ")
    }
}

impl State {
    /// Offers the worktrees, as soon as Git has listed them.
    pub fn choose_worktree(&mut self) {
        if !self.edits.git {
            return;
        }
        let root = self.edits.root.clone();
        self.choices.request((), move |()| {
            let mut all = repo::worktrees::worktrees(&root).map_err(|e| e.to_string())?;
            // Return is to lead to another one.
            all.sort_by_key(|w| w.current);
            let seen = Vec::new();
            Ok(List::Worktrees(Worktrees { all, seen }))
        });
    }

    /// Counts what was changed in each, which may take a while.
    pub fn look_at_worktrees(&mut self, all: Vec<PathBuf>) {
        self.glances.request(all, |all| glances(&all));
    }

    /// Goes to the window that shows the worktree at `path`, or else shows it in this one, or in a
    /// new one if it is to be `apart`.
    pub fn go_to_worktree(&mut self, path: &Path, apart: bool, tx: &mut Tx) {
        if path == self.edits.root {
            return;
        }
        if !path.is_dir() {
            let message = format!("{} is no longer there.", path.display());
            self.notice("Can\u{2019}t open", message);
        } else if windows::go_to_folder(path) {
            // It is in front now.
        } else if apart {
            open_window(Some(path.to_owned()));
        } else if !self.ask_owner(Note::Open(path.to_owned())) {
            let unsaved = self.edits.unsaved().map(str::to_owned).collect();
            self.leave(unsaved, Then::Worktree(path.to_owned()), tx);
        }
    }

    /// Shows the worktree at `path` in place of this one.
    pub fn change_worktree(&mut self, path: &Path, tx: &mut Tx) {
        let mut here = self.as_kept();
        let mut aside = std::mem::take(&mut here.aside);
        let compared = self.compared_with.clone();
        self.replace_folder(path, true, tx);
        if self.edits.root == here.root {
            // That one can't be opened, which was said.
            self.aside = aside;
            return;
        }
        let at = aside.iter().position(|k| k.root == self.edits.root);
        let there = at.map(|at| aside.remove(at));
        let mut kept = here.for_worktree(&self.edits.root, there);
        aside.push(here);
        kept.aside = aside;
        self.bring_back(kept);
        self.terminals.go_to(&self.edits.root);
        if let Some(branch) = compared {
            self.compare_with(branch, Wish::List);
        }
        self.focus_editor(tx);
    }

    /// Whether `folder` is another worktree that this window showed before.
    pub fn is_aside(&self, folder: &Path) -> bool {
        folder != self.edits.root && self.aside.iter().any(|k| k.root == folder)
    }
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent, Mods};

    use super::*;
    use crate::simulate::{Button, Scene};

    impl Scene {
        /// Opens the list, and waits until the worktrees were looked at.
        fn list(&mut self) {
            self.run(|s, tx| crate::commands::choose("Switch Worktree\u{2026}", s, tx));
            self.until(|s| s.palette.is_some());
            self.until(|s| !s.glances.is_busy());
            self.frames();
        }

        fn rows(&self) -> Vec<(String, String)> {
            let rows = self.rt.state.palette.as_ref().unwrap().shown();
            let name = |path: &str| path.rsplit('/').next().unwrap().to_owned();
            rows.map(|(path, note)| (name(path), note.to_owned()))
                .collect()
        }

        fn enter(&mut self, cmd: bool) {
            let mods = Mods {
                cmd,
                ..Mods::default()
            };
            self.rt.key(KeyEvent {
                key: Key::Enter,
                mods,
            });
            self.frames();
        }

        fn open_files(&self) -> Vec<&str> {
            let open = self.rt.state.buffers.open.iter();
            open.map(|b| b.path.as_str()).collect()
        }

        fn open(&mut self, path: &'static str) {
            self.run(move |s, tx| s.open(path, None, true, tx));
        }
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_owned(), b.to_owned())
    }

    /// A repository with two files and a worktree beside it.
    fn scene(name: &str) -> (Scene, PathBuf) {
        let s = Scene::new(name);
        s.write("a", "1\n");
        s.write("b", "b\n");
        s.commit("start");
        let other = s.worktree("other");
        (s, other)
    }

    #[test]
    fn a_worktree_that_leads_to_this_one_keeps_its_tabs() {
        let (mut s, other) = scene("worktrees-same-root");
        let main = s.root.clone();
        s.open("a");
        s.open("b");
        s.run(|s, _| s.source.message.text = "half a mess".to_owned());
        let away = other.clone();
        s.run(move |s, tx| s.go_to_worktree(&away, false, tx));
        s.run(move |s, tx| s.go_to_worktree(&main, false, tx));
        let before = serde_json::to_value(s.rt.state.as_kept()).unwrap();
        let same = s.root.join(".");
        s.run(move |s, tx| s.change_worktree(&same, tx));
        assert_eq!(serde_json::to_value(s.rt.state.as_kept()).unwrap(), before);
    }

    #[test]
    fn goes_there_and_back() {
        let (mut s, other) = scene("worktrees");
        let main = s.root.clone();
        let here = main.file_name().unwrap().to_str().unwrap().to_owned();
        std::fs::write(other.join("a"), "2\n").unwrap();
        s.open("a");
        s.open("b");
        s.run(|s, _| s.source.message.text = "half a mess".to_owned());
        s.list();
        let rows = [
            pair("other", "other, 1 change"),
            pair(&here, "main, current"),
        ];
        assert_eq!(s.rows(), rows);
        s.enter(false);
        assert_eq!(s.rt.state.edits.root, other);
        assert_eq!(s.open_files(), ["a", "b"]);
        assert_eq!(s.rt.state.buffers.open[0].edit.text, "2\n");
        assert_eq!(s.rt.state.source.message.text, "");

        s.run(|s, tx| crate::commands::choose("Close Tab", s, tx));
        assert_eq!(s.open_files(), ["a"]);
        s.list();
        assert_eq!(s.rows()[0], pair(&here, "main"));
        s.enter(false);
        assert_eq!(s.rt.state.edits.root, main);
        assert_eq!(s.open_files(), ["a", "b"]);
        assert_eq!(s.rt.state.source.message.text, "half a mess");
        s.run(move |s, tx| s.go_to_worktree(&other, false, tx));
        assert_eq!(s.open_files(), ["a"]);
    }

    #[test]
    fn asks_about_unsaved_text_first() {
        let (mut s, other) = scene("worktrees-ask");
        s.open("a");
        s.rt.key(KeyEvent::from(Key::Text("x".to_owned())));
        s.frames();
        let there = other.clone();
        s.run(move |s, tx| s.go_to_worktree(&there, false, tx));
        assert_eq!(s.rt.state.edits.root, s.root);
        s.press(Button::Save);
        assert_eq!(s.rt.state.edits.root, other);
        assert_eq!(s.text("a").trim().len(), 2);
        assert_eq!(s.rt.state.buffers.open[0].edit.text, "1\n");
    }

    #[test]
    fn finds_them_by_folder_and_by_branch() {
        let (mut s, other) = scene("worktrees-find");
        s.git(&["-C", other.to_str().unwrap(), "switch", "-qc", "ai/login"]);
        s.list();
        let mut typed = |words: &'static str| {
            s.run(move |s, _| s.type_in_palette(words));
            s.rows().into_iter().map(|r| r.1).collect::<Vec<_>>()
        };
        assert_eq!(typed("oth"), ["ai/login"]);
        assert_eq!(typed("login"), ["ai/login"]);
        assert_eq!(typed("zzz"), [""; 0]);
        // One that is gone by now is said to be.
        typed("login");
        std::fs::remove_dir_all(&other).unwrap();
        s.enter(false);
        let ask = &s.rt.state.edits.ask;
        assert!(matches!(ask, Some(crate::edit::Ask::Notice(..))));
        assert_eq!(s.rt.state.edits.root, s.root);
    }

    #[test]
    fn a_branch_that_is_checked_out_elsewhere_leads_there() {
        let (mut s, other) = scene("worktrees-branch");
        s.run(|s, _| s.choose_branch());
        s.until(|s| s.palette.is_some());
        s.run(|s, _| s.type_in_palette("other"));
        assert!(s.rows()[0].1.starts_with("in other, "), "{:?}", s.rows());
        s.enter(false);
        assert_eq!(s.rt.state.edits.root, other);
    }

    #[test]
    fn opens_another_window_when_asked_to() {
        let (mut s, other) = scene("worktrees-apart");
        s.list();
        s.enter(true);
        assert_eq!(s.rt.state.edits.root, s.root);
        let opened = crate::simulate::take_opened();
        assert_eq!(opened.len(), 1);
        // From now on that window is gone to.
        let mut rt = crate::simulate::start(opened.into_iter().next().unwrap().1);
        rt.frame(0.1);
        assert_eq!(rt.state.edits.root, other);
        s.list();
        s.enter(false);
        assert_eq!(s.rt.state.edits.root, s.root);
        assert!(crate::simulate::take_opened().is_empty());
        windows::closed(&rt.state.key);
    }

    #[test]
    fn goes_on_comparing_with_the_same_branch() {
        let (mut s, other) = scene("worktrees-compare");
        std::fs::write(other.join("b"), "theirs\n").unwrap();
        let all = repo::git::branches(&s.root).unwrap();
        let main = all.into_iter().find(|b| b.name == "main").unwrap();
        s.run(move |s, _| s.compare_with(main, Wish::List));
        s.until(|s| !s.compare_request.is_busy());
        assert!(s.rt.state.comparison.as_ref().unwrap().changes.is_empty());
        s.run(move |s, tx| s.go_to_worktree(&other, false, tx));
        s.until(|s| s.comparison.is_some());
        let shown = s.rt.state.comparison.as_ref().unwrap();
        assert_eq!(shown.changes[0].path, "b");
    }
}
