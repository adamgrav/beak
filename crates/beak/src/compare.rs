//! All work since the branch parted from another one, in commits or not, to look through at once.
use std::rc::Rc;

use repo::git::{Branch, Commit};
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, row, text};
use rune_kit::Kit;
use rune_kit::diff::FileDiff;

use crate::diff_tabs::{Opening, View};
use crate::edit::Ask;
use crate::graph::file_row;
use crate::sidebar::{GAP, PADDING, ROW_H};
use crate::source::{Shown, Wish, action, button, sort};
use crate::theme::{MUTED, SEPARATOR, TEXT, hex};
use crate::work::diffs;
use crate::{State, icons, panes};

/// How many files show before they scroll.
const FILES: usize = 10;
/// What the id of a comparison starts with, to tell it from a commit.
const ID: &str = "compared:";

/// What a thread found, which can't share it yet.
pub type Found = (Branch, Commit, Vec<repo::Change>, Vec<FileDiff>);

/// The branch that `id` stands for, if it is not that of a commit.
pub fn branch_of(id: &str) -> Option<&str> {
    id.strip_prefix(ID)
}

impl State {
    /// Compares with `branch`, now and whenever something changes, and does what is wished for.
    pub fn compare_with(&mut self, branch: Branch, wish: Wish) {
        self.compare_wish = Some(wish);
        self.compared_with = Some(branch);
        self.compare_again();
    }

    /// Looks again at what is compared, if anything is.
    pub fn compare_again(&mut self) {
        let Some(branch) = self.compared_with.clone() else {
            return;
        };
        let root = self.edits.root.clone();
        self.compare_request.request(branch, move |branch| {
            let found = repo::compare::compare(&root, &branch).map_err(|e| e.to_string())?;
            let mut changes = found.changes;
            sort(&mut changes);
            let diffs = diffs(&changes);
            let label = branch.label();
            let about = Commit {
                id: format!("{ID}{label}"),
                parents: vec![found.since],
                refs: Vec::new(),
                author: String::new(),
                time: 0,
                subject: format!("Compared with {label}"),
            };
            Ok((branch, about, changes, diffs))
        });
    }

    pub fn take_comparison(&mut self, found: Result<Found, String>) {
        let wish = self.compare_wish.take();
        let (branch, about, changes, diffs) = match found {
            Ok(found) => found,
            Err(e) => {
                if wish.is_none() {
                    // What it shows is not so any more.
                    self.close_comparison();
                } else {
                    let shown = self.comparison.as_ref();
                    self.compared_with = shown.and_then(|c| c.against.clone());
                }
                self.edits.ask = Some(Ask::Notice("Can\u{2019}t compare", e));
                return;
            }
        };
        let old = self.comparison.take();
        let same = |c: &Rc<Shown>| c.about == about && c.changes == changes;
        let shown = old.clone().filter(same).unwrap_or_else(|| {
            Rc::new(Shown {
                about,
                changes,
                diffs: Rc::new(diffs),
                against: Some(branch),
            })
        });
        if old.as_ref().is_some_and(|c| c.about.id != shown.about.id) {
            self.close_compared_tabs();
        }
        self.comparison = Some(shown.clone());
        if old.is_none_or(|c| !Rc::ptr_eq(&c, &shown)) {
            self.renew_comparison(&shown);
        }
        let view = match wish {
            None | Some(Wish::List) => return,
            Some(Wish::All) => (View::all(Some(shown)), None),
            Some(Wish::File(path, line)) => {
                let change = shown.changes.iter().find(|c| c.path == path);
                let view = change.map(|c| View::of(Some(shown.clone()), c));
                (view.unwrap_or_else(|| View::all(Some(shown))), line)
            }
        };
        self.opening = Some(Opening {
            view: view.0,
            keep: true,
            line: view.1,
        });
    }

    /// Has the tabs show what is compared as it is now.
    fn renew_comparison(&mut self, shown: &Rc<Shown>) {
        let renew = |view: &mut View| {
            let of = view.commit.as_mut();
            let of = of.filter(|c| c.about.id == shown.about.id);
            of.map(|c| *c = shown.clone()).is_some()
        };
        for b in panes::all(&mut self.buffers, &mut self.beside) {
            b.diff.as_mut().map(renew);
        }
        if self.view.as_mut().is_some_and(renew) {
            self.fill_diff();
        }
    }

    fn close_compared_tabs(&mut self) {
        let open = self.panes().flat_map(|p| &p.open);
        let compared = open.filter(|b| {
            let commit = b.diff.as_ref().and_then(|v| v.commit.as_ref());
            commit.is_some_and(|c| c.against.is_some())
        });
        let compared: Vec<String> = compared.map(|b| b.path.clone()).collect();
        if !compared.is_empty() {
            self.drop_tabs(&compared);
        }
    }

    pub fn close_comparison(&mut self) {
        self.compare_request.cancel();
        self.compare_wish = None;
        self.compared_with = None;
        self.comparison = None;
        self.close_compared_tabs();
    }
}

/// The files that are compared, for the sidebar.
pub fn list(s: &State, k: &Kit) -> Option<El> {
    let shown = s.comparison.as_ref()?;
    let count = shown.changes.len();
    let all = shown.clone();
    let title = row()
        .key("title")
        .w_full()
        .h(ROW_H + 4.0)
        .px(PADDING)
        .gap(GAP)
        .items_center()
        .shrink_by(0.0)
        .child(
            text(shown.about.subject.clone())
                .font(k.ty.ui)
                .color(hex(TEXT))
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
        .child(row().grow(1.0))
        .child(
            text(match s.reviewed.count(&shown.changes) {
                0 => count.to_string(),
                seen => format!("{seen} of {count}"),
            })
            .font(k.ty.small)
            .color(hex(MUTED))
            .shrink_by(0.0),
        )
        .children((count > 0).then(|| {
            let label = "Show all on one page";
            button(label, &icons::ALL, move |s: &mut State, tx: &mut Tx| {
                s.open_diff(View::all(Some(all.clone())), true, tx);
            })
        }))
        .child(action(
            "Stop comparing".to_owned(),
            &icons::CLOSE,
            State::close_comparison,
        ));
    let kit = k.clone();
    let row_of = |s: &State| s.comparison.clone();
    let rows = col()
        .key("files")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            ROW_H,
            move |s: &State, i| {
                let shown = row_of(s);
                let change = shown.as_ref().and_then(|c| c.changes.get(i));
                change
                    .map_or_else(|| format!("file-{i}"), |c| c.path.clone())
                    .into()
            },
            move |s: &State, i| match row_of(s) {
                Some(shown) if i < shown.changes.len() => file_row(s, &shown, i, None, &kit),
                _ => row(),
            },
        );
    let rows = col()
        .key("rows")
        .w_full()
        .h(ROW_H * count.min(FILES) as f32)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("listbox")
        .label(shown.about.subject.clone())
        .child(rows);
    Some(
        col()
            .key("compared")
            .w_full()
            .shrink_by(0.0)
            .pb(4.0)
            .child(row().w_full().h(1.0).fill(hex(SEPARATOR)))
            .child(title)
            .child(rows),
    )
}

#[cfg(test)]
mod tests {
    use rune_kit::diff::Side;

    use super::*;
    use crate::simulate::{Button, Scene};

    impl Scene {
        /// Has the worker look, and waits for the comparison to be as things are.
        fn look(&mut self) {
            self.work();
            self.compared();
        }

        fn compared(&mut self) {
            self.until(|s| !s.compare_request.is_busy());
            self.frames();
        }

        fn files(&self) -> Vec<&str> {
            let shown = self.rt.state.comparison.as_ref().unwrap();
            shown.changes.iter().map(|c| c.path.as_str()).collect()
        }

        /// The paths and texts that the diff shows.
        fn on_show(&self) -> Vec<(String, String)> {
            let files = self.rt.state.diff.files().iter();
            let text = |f: &FileDiff| f.text(Side::New).unwrap_or_default().to_owned();
            files.map(|f| (f.path().to_owned(), text(f))).collect()
        }
    }

    fn branch(name: &str) -> Branch {
        Branch {
            name: name.to_owned(),
            remote: None,
            current: false,
            worktree: None,
            time: 0,
        }
    }

    /// A branch with one commit, compared with the one that it came from.
    fn working(name: &str) -> Scene {
        let mut s = Scene::new(name);
        s.write("a", "1\n2\n");
        s.write("b", "b\n");
        s.commit("start");
        s.git(&["switch", "-qc", "work"]);
        s.write("a", "1\nwork\n");
        s.commit("work");
        s.work();
        s.run(|s, tx| {
            s.show(crate::Screen::Changes, tx);
            s.compare_with(branch("main"), Wish::All);
        });
        s.compared();
        s
    }

    #[test]
    fn follows_what_changes() {
        let mut s = working("compares");
        assert_eq!(s.files(), ["a"]);
        assert!(s.shows("Compared with main"));
        let name = |s: &Scene| {
            s.rt.state
                .front_diff()
                .map(|b| b.diff.as_ref().unwrap().name())
        };
        assert_eq!(name(&s).as_deref(), Some("All changes (since main)"));

        s.write("b", "more\n");
        s.look();
        assert_eq!(s.files(), ["a", "b"]);
        let shown =
            |a: &str| [("a", a), ("b", "more\n")].map(|(p, t)| (p.to_owned(), t.to_owned()));
        assert_eq!(s.on_show(), shown("1\nwork\n"));
        // Whether it is committed makes no difference.
        s.commit("b");
        s.look();
        assert_eq!(s.on_show(), shown("1\nwork\n"));

        s.run(|s, tx| {
            let shown = s.comparison.clone().unwrap();
            let view = View::of(Some(shown.clone()), &shown.changes[0]);
            s.show_diff(view, true, tx);
        });
        assert_eq!(name(&s).as_deref(), Some("a (since main)"));
        s.write("a", "again\n");
        s.look();
        assert_eq!(s.on_show(), shown("again\n")[..1]);
        s.write("a", "1\n2\n");
        s.look();
        assert_eq!((s.on_show(), s.files()), (Vec::new(), vec!["b"]));

        s.git(&["branch", "-qD", "main"]);
        s.look();
        assert!(matches!(s.rt.state.edits.ask, Some(Ask::Notice(..))));
        s.press(Button::Ok);
        assert!(s.rt.state.comparison.is_none() && s.rt.state.front_diff().is_none());
    }

    #[test]
    fn one_that_fails_leaves_the_one_before() {
        let mut s = working("compares-wrong");
        s.run(|s, _| s.compare_with(branch("nothing"), Wish::All));
        s.compared();
        s.press(Button::Ok);
        assert!(s.shows("Compared with main"));
        s.write("b", "more\n");
        s.look();
        assert_eq!(s.files(), ["a", "b"]);
        s.run(|s, _| s.close_comparison());
        s.frames();
        assert!(!s.shows("Compared with main") && s.rt.state.front_diff().is_none());
        s.look();
        assert!(s.rt.state.comparison.is_none());
    }

    #[test]
    fn notes_on_the_new_side_are_on_the_file() {
        let mut s = working("compares-notes");
        s.run(|s, _| s.note_for_test(0, 2, "Say more"));
        let places = |s: &Scene| -> Vec<_> {
            let all = s.rt.state.diff.annotations().iter();
            all.map(|a| (a.at.side, a.at.line)).collect()
        };
        assert_eq!(places(&s), [(Side::New, 2)]);
        // It goes along with its line.
        s.write("a", "0\n1\nwork\n");
        s.look();
        assert_eq!(places(&s), [(Side::New, 3)]);
        s.run(|s, tx| s.open_all(tx));
        assert_eq!(places(&s), [(Side::New, 3)]);
    }
}
