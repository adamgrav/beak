//! Keeping what the window shows in step with the disk.
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use repo::{Change, Status};
use rune_kit::FileTree;

use crate::diff_tabs::View;
use crate::edit::Ask;
use crate::entries::row_in;
use crate::files::unnamed_id;
use crate::graph::Graph;
use crate::ignored::Ignored;
use crate::lang::Colors;
use crate::source::Shown;
use crate::windows::Note;
use crate::work::{Answer, Fresh, Op, Sync, Worker, diff};
use crate::{Screen, State, windows};

/// The status of each changed file: what became of it since the last commit, staged or not.
fn statuses(changes: &[Change]) -> BTreeMap<String, Status> {
    let mut out = BTreeMap::new();
    // Staged ones come first.
    for c in changes {
        let status = match (out.get(&c.path), c.status) {
            // A new file that was changed again is still new.
            (Some(first @ (Status::Added | Status::Renamed)), Status::Modified) => *first,
            (_, status) => status,
        };
        out.insert(c.path.clone(), status);
    }
    out
}

impl State {
    /// Opens the folder, and starts reading what changed in it.
    pub fn start(&mut self, waker: rune::Waker) {
        self.waker = Some(waker.clone());
        windows::shows(&self.key, self.place, &self.edits.root, waker.clone());
        self.search.set_waker(waker.clone());
        self.commit_request.set_waker(waker.clone());
        self.compare_request.set_waker(waker.clone());
        self.choices.set_waker(waker.clone());
        self.glances.set_waker(waker.clone());
        self.installing.set_waker(waker.clone());
        self.history_request.set_waker(waker.clone());
        self.blame.request.set_waker(waker.clone());
        self.images.start(waker.clone());
        // Models bring their own, or do without.
        if !cfg!(test) && self.error.is_none() && self.edits.has_folder() {
            let root = self.edits.root.clone();
            self.worker = Some(Worker::start(root, self.edits.git, waker));
        }
    }

    /// Takes in what was done in the background. Says whether anything was.
    pub fn poll(&mut self) -> bool {
        self.poll_start();
        let mut any = self.poll_search() | self.images.arrived() | self.start_page.poll();
        while let Some(answer) = self.worker.as_ref().and_then(Worker::answer) {
            any = true;
            match answer {
                Answer::Fresh(fresh) => self.take_in(fresh),
                Answer::Touched => {
                    self.refresh();
                    self.look_in_ignored(None);
                }
                Answer::Failed(e) => {
                    self.scan_failed(e);
                }
                Answer::Done(op, result) => {
                    self.finished();
                    self.done(&op, result);
                }
                Answer::Synced(sync, result) => self.synced(&sync, result),
                Answer::Replaced(replaced, result) => {
                    self.finished();
                    self.replaced(replaced);
                    if let Err(e) = result {
                        let title = "Couldn\u{2019}t replace in every file";
                        self.edits.ask = Some(Ask::Notice(title, e));
                    }
                }
            }
        }
        if let Some(how) = self.installing.take() {
            any = true;
            self.installed(how);
        }
        if let Some(list) = self.choices.take() {
            any = true;
            self.offer(list);
        }
        if let Some(seen) = self.glances.take() {
            any = true;
            self.saw_worktrees(seen);
        }
        if let Some(found) = self.compare_request.take() {
            any = true;
            self.take_comparison(found);
        }
        if let Some(history) = self.history_request.take() {
            any = true;
            self.show_history(history);
        }
        if let Some(shown) = self.commit_request.take() {
            any = true;
            match shown {
                Ok((about, changes, diffs)) => self.take_commit(Rc::new(Shown {
                    about,
                    changes,
                    diffs: Rc::new(diffs),
                    against: None,
                })),
                Err(e) => {
                    self.edits.ask = Some(Ask::Notice("Can\u{2019}t show this commit", e));
                }
            }
        }
        any
    }

    /// Notes that the worker is done with what it was asked for first.
    fn finished(&mut self) {
        self.busy.end();
        if let Some(Ask::Busy(then)) = self.edits.ask.take_if(|a| matches!(a, Ask::Busy(_))) {
            self.leaving = Some(then);
        }
    }

    fn done(&mut self, op: &Op, result: Result<(), String>) {
        if let Op::Commit(message, _) | Op::Amend(message, _) = op {
            self.source.committing = false;
            if result.is_ok() {
                let amended = matches!(op, Op::Amend(..));
                let before = self.source.amending.take_if(|_| amended);
                // What was typed meanwhile is for the next one.
                if self.source.message.text == *message {
                    let typed = before.map_or(String::new(), |a| a.typed);
                    self.source.message = rune::TextEdit::new(typed);
                }
                if amended {
                    // It is no longer among the commits.
                    self.close_commit();
                }
            }
        }
        if *op == Op::FastForward {
            self.source.syncing = None;
        }
        if let (Op::Trash(paths), Ok(())) = (op, &result) {
            self.drop_tabs(paths);
            self.tell_family(Note::Gone(paths.clone()));
        }
        if let (Op::Copy(from, folder), Ok(())) = (op, &result) {
            self.show_copied(from, folder);
        }
        if let (Op::Discard { unsaved, .. }, Ok(())) = (op, &result) {
            for (path, text) in unsaved {
                // What was typed after the question stays.
                if self.edits.draft(path) == Some(text) {
                    self.edits.forget(path);
                }
            }
            self.refresh();
            self.compare_open();
            self.refill();
        }
        if matches!(op, Op::Restore(_)) {
            self.start_search();
        }
        // Whoever stopped it knows.
        if let Err(e) = result
            && e != repo::STOPPED
        {
            let title = match op {
                Op::Stage { .. } => "Couldn\u{2019}t stage",
                Op::Unstage(_) => "Couldn\u{2019}t unstage",
                Op::Discard { .. } => "Couldn\u{2019}t discard",
                Op::Amend(..) => "Couldn\u{2019}t change the commit",
                Op::Commit(..) => "Couldn\u{2019}t commit",
                Op::Index { staged: false, .. } => "Couldn\u{2019}t stage",
                Op::Index { staged: true, .. } => "Couldn\u{2019}t unstage",
                Op::Rewrite { .. } => "Couldn\u{2019}t discard",
                Op::Trash(_) => "Couldn\u{2019}t move to the Trash",
                Op::Copy(..) => "Couldn\u{2019}t copy everything",
                Op::Switch(..) => "Couldn\u{2019}t switch branches",
                Op::Branch(_) => "Couldn\u{2019}t make the branch",
                Op::Take(..) => "Couldn\u{2019}t take that version",
                Op::Continue(_) => "Couldn\u{2019}t continue",
                Op::Abort(..) => "Couldn\u{2019}t abort",
                Op::FastForward => "Couldn\u{2019}t pull",
                Op::Replace(_) => "Couldn\u{2019}t replace",
                Op::Restore(_) => "Couldn\u{2019}t undo everything",
            };
            self.edits.ask = Some(Ask::Notice(title, e));
        }
    }

    fn synced(&mut self, sync: &Sync, result: Result<(), String>) {
        if result.is_ok() && *sync == Sync::Pull {
            self.run(Op::FastForward);
            return;
        }
        self.source.syncing = None;
        if let Some(worker) = &self.worker {
            worker.read();
        }
        if let Err(e) = result
            && e != repo::STOPPED
        {
            let title = match sync {
                Sync::Fetch => "Couldn\u{2019}t fetch",
                Sync::Pull => "Couldn\u{2019}t pull",
                Sync::Push => "Couldn\u{2019}t push",
                Sync::Publish(_) => "Couldn\u{2019}t publish the branch",
            };
            self.edits.ask = Some(Ask::Notice(title, e));
        }
    }

    /// Reads the files again, though nothing says that they changed.
    pub fn reload(&mut self) {
        self.refresh();
        if let Some(worker) = &self.worker {
            worker.read();
        }
    }

    fn scan_failed(&mut self, e: String) {
        self.loading = false;
        self.trouble = Some(e);
        self.edits.stop_waiting();
        self.adopt_lost();
        self.count();
    }

    /// Shows the repository as it is now. What is not saved yet stays, in the diff as well.
    fn take_in(&mut self, fresh: Fresh) {
        let Fresh {
            snapshot,
            diffs,
            listing,
            log,
        } = fresh;
        self.loading = false;
        self.trouble = None;
        let changed = snapshot.changes != self.snapshot.changes;
        let listed = listing.files != self.paths;
        let folders = listing.folders != self.folders;
        self.snapshot = snapshot;
        self.edits.loaded(&self.snapshot);
        self.refresh();
        self.compare_open();
        let log_changed = log != self.graph.log;
        let lost_move = changed && self.prune_history_moves();
        if log_changed {
            self.graph = Graph::new(log);
        }
        if log_changed || lost_move {
            self.read_history_again();
        }
        if changed {
            self.keep_dirty_previews();
            self.diffs = Rc::new(diffs);
            self.statuses = Rc::new(statuses(&self.snapshot.changes));
            self.source.list(&self.snapshot.changes);
        }
        if changed || self.stale {
            self.refill();
            // A live fill has already placed the notes. A commit view
            // stands still, but other files may have moved underneath it.
            if self.viewed_commit().is_some() {
                self.find_notes();
            }
        } else {
            self.keep_inline();
            self.adopt_lost();
        }
        self.compare_again();
        let ignored = self.hold_ignored(listing.ignored);
        if listed || folders || ignored {
            self.folders = listing.folders;
            self.list_files(listing.files);
        }
        // Without Git, nothing tells whether a file's text changed.
        if (changed || listed || !self.edits.git) && self.screen == Screen::Search {
            self.start_search();
        }
        self.count();
    }

    /// Whether the diff shows the working tree, not a commit or what is staged, at `file`.
    pub fn is_live(&self, file: usize) -> bool {
        self.viewed_commit().is_none() && self.change(file).is_some_and(|c| !c.staged)
    }

    /// Fills the diff with what it is to show of a commit, or of the changes with their unsaved text.
    pub fn fill_diff(&mut self) {
        let old = self.diff.files().iter().zip(&self.shown);
        let folded = old.enumerate().filter(|(i, _)| self.diff.collapsed(*i));
        let folded: BTreeSet<_> = folded.map(|(_, (_, key))| key.clone()).collect();

        let commit = self.viewed_commit();
        let of = commit.map(|c| c.about.id.clone());
        let all = commit.map_or(&self.diffs, |c| &c.diffs);
        let changes = self.viewed_changes();
        let places: Vec<usize> = match &self.view {
            None => Vec::new(),
            Some(View { file: None, .. }) => (0..changes.len()).collect(),
            Some(View {
                file: Some((staged, path)),
                ..
            }) => changes
                .iter()
                .position(|c| c.staged == *staged && c.path == *path)
                .into_iter()
                .collect(),
        };
        let draft = |c: &Change| {
            if of.is_none() && crate::edit::holds_text(c) {
                self.edits.overlay(&c.path)
            } else {
                None
            }
        };
        let whole = self.view.as_ref().is_some_and(|v| v.file.is_none());
        let diffs = if whole && !places.iter().any(|&i| draft(&changes[i]).is_some()) {
            all.clone()
        } else {
            // Build drafted files directly. Copying all of them first would
            // discard the biggest copies on the very next line.
            Rc::new(
                places
                    .iter()
                    .map(|&i| {
                        let c = &changes[i];
                        match draft(c) {
                            Some(text) => diff(c, Some(text)),
                            None => all[i].clone(),
                        }
                    })
                    .collect(),
            )
        };
        self.shown = places
            .iter()
            .map(|i| &changes[*i])
            .map(|c| (of.clone(), c.staged, c.path.clone()))
            .collect();
        self.places = places;
        self.colors = Rc::new(Colors::new(diffs.clone()));
        self.blocks = diffs.iter().map(crate::blocks::of).collect();
        self.diff.set_shared_files(diffs);
        self.diff.set_highlight_provider(self.colors.clone());
        if self.whole && self.one_file() {
            self.diff.set_gaps_expanded(true);
        }
        for (i, key) in self.shown.iter().enumerate() {
            if folded.contains(key) {
                self.diff.set_collapsed(i, true);
            }
        }
        self.keep_pages();
        self.fold_reviewed();
        self.find_notes();
        self.keep_inline();
        if of.is_none() {
            self.stale = self.edits.awaiting_scan();
            self.retyped = false;
        }
        self.adopt_lost();
        self.count();
    }

    /// Re-register a surviving inline edit even if the snapshot did not change.
    /// Edits::loaded has removed the clean disk copies, including this editor's base.
    fn keep_inline(&mut self) {
        let Some(file) = self.diff.editing() else {
            return;
        };
        if !self.is_live(file) || !self.change(file).is_some_and(crate::edit::holds_text) {
            self.diff.stop_edit();
        } else if let Some(f) = self.diff.files().get(file)
            && let Some(text) = f.text(rune_kit::diff::Side::New)
        {
            self.edits.opened(f.path(), text);
        }
    }

    /// Opens a tab for each unsaved file that no tab shows any more.
    pub fn adopt_lost(&mut self) {
        let lost = self.edits.unsaved().filter(|path| !self.is_held(path));
        let lost: Vec<String> = lost.map(str::to_owned).collect();
        for path in lost {
            self.buffers.adopt(&path, &self.edits);
        }
    }

    /// Lists the files again, leaving open folders open.
    pub fn list_files(&mut self, paths: Vec<String>) {
        let naming = self.naming();
        let renaming = self.renaming();
        self.paths = paths;
        if let Some((folder, dir, name)) = naming {
            self.name_new(&folder, dir, &name);
        } else {
            self.build_tree(None);
        }
        if let Some((id, name)) = renaming.filter(|(id, _)| self.explorer.contains(id)) {
            self.explorer.begin_edit(&id, name);
        }
    }

    /// The folders of the tree that are open, also inside closed ones.
    pub fn open_folders(&self) -> Vec<String> {
        let mut open = Vec::new();
        let mut left: Vec<&str> = self.explorer.children(None).collect();
        while let Some(id) = left.pop() {
            if self.explorer.is_expanded(id) {
                open.push(id.to_owned());
            }
            left.extend(self.explorer.children(Some(id)));
        }
        open
    }

    /// Fills the tree, with a row for something new in a folder if given.
    pub fn build_tree(&mut self, new: Option<(&str, bool)>) {
        let new = new.map(|(folder, dir)| unnamed_id(folder, dir));
        let Ignored { outer, inside } = &*self.ignored;
        let folders = outer.folders.iter().chain(&inside.folders);
        let ignored = outer.files.iter().chain(&inside.files);
        // A new one is among the others until everything is read again.
        let ignored = ignored.filter(|p| self.paths.binary_search(p).is_err());
        let files = self.paths.iter().chain(ignored);
        let mut tree = FileTree::new()
            .key(crate::entries::TREE)
            .dirs(self.folders.iter().chain(folders))
            .build(files.chain(&new).map(|p| (p, ())));
        for id in self.open_folders() {
            if !tree.contains(&id)
                && self.ignored.holds(&id)
                && let Some(row) = row_in(&tree, &id)
            {
                // It was read since, and shares a row with the only folder in it.
                tree.set_expanded(&row, true);
            }
            tree.set_expanded(&id, true);
            // A row for several folders comes apart when there is more in one of them.
            for (at, _) in id.match_indices('/') {
                if !self.explorer.contains(&id[..at]) {
                    tree.set_expanded(&id[..at], true);
                }
            }
        }
        let open = self.buffers.current().map(|b| b.path.clone());
        // A folder stays chosen, or nothing, as that says where the next new file goes.
        let chosen = self.chosen().map(str::to_owned);
        let nothing =
            chosen.is_none() && open.as_ref().is_some_and(|id| self.explorer.contains(id));
        let folder = chosen.filter(|id| self.is_folder(id));
        self.explorer = tree;
        if !nothing
            && !folder.is_some_and(|id| self.choose_entry(&id))
            && let Some(open) = open
        {
            self.explorer.select(&open);
        }
    }

    /// Counts the changes for the title bar.
    pub fn count(&mut self) {
        if self.trouble.is_some() {
            self.summary = "Couldn\u{2019}t read the changes".to_owned();
            return;
        }
        if !self.edits.git {
            self.summary.clear();
            if self.paths.len() == repo::FOLDER_LIMIT {
                self.summary = format!("First {} files", repo::FOLDER_LIMIT);
            }
            return;
        }
        // The diff has the unsaved text too.
        let live = self.viewed_commit().is_none();
        // fill_diff records places in change order. Consume each at most once.
        let mut shown = self.places.iter().zip(self.diff.files()).peekable();
        let (mut added, mut removed) = (0, 0);
        for (i, original) in self.diffs.iter().enumerate() {
            let f = if live && let Some((_, f)) = shown.next_if(|(at, _)| **at == i) {
                f
            } else {
                original
            };
            added += f.additions();
            removed += f.deletions();
        }
        let files = self.statuses.len();
        let noun = if files == 1 { "file" } else { "files" };
        self.summary = match files {
            0 => String::new(),
            _ => format!("{files} {noun}  +{added} \u{2212}{removed}"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> Change {
        Change {
            path: "a".into(),
            old_path: None,
            status: Status::Modified,
            staged: false,
            old: "before".into(),
            new: text.into(),
            binary: false,
            pictures: [None, None],
            locked: None,
            print: 1,
            sides: None,
        }
    }

    fn update(change: Change) -> Fresh {
        Fresh {
            diffs: vec![diff(&change, None)],
            snapshot: repo::Snapshot {
                changes: vec![change],
                ..repo::Snapshot::default()
            },
            listing: repo::Listing::default(),
            log: Vec::new(),
        }
    }

    #[test]
    fn a_preview_that_starts_showing_a_draft_stays_after_the_next_scan() {
        let files = crate::simulate::Scene::new("draft-preview");
        files.write("a", "on disk");
        for restart in [false, true] {
            let mut s = State::load("draft-preview".into(), Some(&files.root));
            s.edits.git = true;
            s.take_in(update(file("on disk")));
            let tx = &mut rune::Tx::default();
            s.open("a", None, true, tx);
            s.edits.changed("a", "edited".into());
            let mut deleted = file("");
            deleted.status = Status::Deleted;
            let view = View::of(None, &deleted);
            s.take_in(update(deleted));
            s.open_diff(view, false, tx);
            let b = s.buffers.current().unwrap();
            assert!(b.preview && !s.is_dirty(b));
            if restart {
                let kept = s.as_kept();
                s = State::load("draft-preview".into(), Some(&files.root));
                s.edits.git = true;
                s.bring_back(kept);
            }
            s.take_in(update(file("on disk")));
            let b = s.buffers.current().unwrap();
            assert!(s.is_dirty(b));
            assert!(!b.preview);
            let mut other = file("c");
            other.path = "c".into();
            s.open_diff(View::of(None, &other), false, tx);
            assert_eq!(s.buffers.open.len(), 3);
            assert!(s.buffers.current().unwrap().preview);
            assert_eq!(s.edits.draft("a"), Some("edited"));
        }
    }

    #[test]
    fn draft_safety_while_a_restored_diff_waits_for_the_first_scan() {
        let files = crate::simulate::Scene::new("waiting-draft");
        files.write("a", "on disk");
        for all in [true, false] {
            for mode in 0..4 {
                let mut s = State::load("waiting-draft".into(), Some(&files.root));
                s.edits.git = true;
                s.take_in(update(file("on disk")));
                let view = if all {
                    View::all(None)
                } else {
                    View::of(None, &file("on disk"))
                };
                s.open_diff(view, true, &mut rune::Tx::default());
                s.edits.opened("a", "on disk");
                s.edits.changed("a", "edited".into());
                assert!(s.is_held("a") && !s.has("a"));
                let k = serde_json::from_value(serde_json::to_value(s.as_kept()).unwrap()).unwrap();
                let mut fresh = State::load("waiting-draft".into(), Some(&files.root));
                fresh.edits.git = mode != 3;
                fresh.bring_back(k);
                assert!(fresh.is_held("a"));
                if mode != 3 {
                    assert!(!fresh.has("a"));
                    let diff = fresh.buffers.current().unwrap();
                    assert!(fresh.is_dirty(diff));
                    assert_eq!(fresh.lost_with(std::slice::from_ref(&diff.path)), ["a"]);
                }
                match mode {
                    0 => fresh.take_in(update(file("on disk"))),
                    1 => {
                        let mut staged = file("on disk");
                        staged.staged = true;
                        fresh.take_in(update(staged));
                    }
                    2 => fresh.scan_failed("read failed".into()),
                    _ => {}
                }
                assert!(fresh.is_held("a"));
                assert_eq!(fresh.has("a"), mode != 0);
                assert_eq!(fresh.edits.draft("a"), Some("edited"));
                if mode != 0 {
                    let tab = fresh.buffers.open.iter().find(|t| t.path == "a").unwrap();
                    assert_eq!(tab.edit.text, "edited");
                }
            }
        }
    }

    #[test]
    fn draft_safety_for_an_empty_draft_and_missing_text() {
        let files = crate::simulate::Scene::new("empty-draft");
        files.write("a", "");
        for kind in 0..5 {
            let mut change = file("");
            match kind {
                0 => change.status = Status::Deleted,
                1 => change.binary = true,
                2 => change.locked = Some("unreadable"),
                3 => change.staged = true,
                _ => {}
            }
            let mut s = State::load("empty".into(), Some(&files.root));
            s.edits.opened("a", "base");
            s.edits.changed("a", String::new());
            s.edits.loaded(&update(change).snapshot);
            assert_eq!(s.edits.draft("a"), (kind < 4).then_some(""), "case {kind}");
        }
    }

    #[test]
    fn draft_safety_for_a_scan_from_before_saving_and_undoing() {
        let files = crate::simulate::Scene::new("stale-scan");
        files.write("a", "a");
        let mut s = State::load("scan".into(), Some(&files.root));
        let tx = &mut rune::Tx::default();
        s.open("a", None, true, tx);
        let old = update(file("a"));
        s.buffers.current_mut().unwrap().edit.insert("saved ");
        s.typed();
        s.save_current(tx);
        assert_eq!(files.text("a"), "saved a");
        s.buffers.current_mut().unwrap().edit.undo();
        s.typed();
        assert_eq!(s.edits.draft("a"), Some("a"));
        s.take_in(old);
        assert_eq!(s.edits.draft("a"), Some("a"));
        assert_eq!(s.buffers.current().unwrap().text(), "a");
        assert_eq!(s.edits.disk("a"), Some("saved a"));
        files.write("a", "a");
        s.take_in(update(file("a")));
        assert!(!s.edits.is_unsaved("a"));
        assert_eq!(s.buffers.current().unwrap().text(), "a");
    }

    #[test]
    fn draft_safety_for_a_live_edit_across_identical_snapshots() {
        let mut s = State::load("live".into(), None);
        s.view = Some(View::all(None));
        s.take_in(update(file("a")));
        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.edits.opened("a", "a");
        s.take_in(update(file("a")));
        assert_eq!(s.diff.editing(), Some(0));
        s.edits.changed("a", "typed a".to_owned());
        assert_eq!(s.edits.draft("a"), Some("typed a"));
    }

    #[test]
    fn draft_safety_for_replace_all_and_undo_replace_while_editing_inline() {
        use rune_kit::diff::Side;
        let mut s = State::load("inline-replace".into(), None);
        s.view = Some(View::all(None));
        s.take_in(update(file("a")));
        s.edits.opened("a", "a");
        s.edits.changed("a", "mine a".into());
        s.fill_diff();
        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.replace(crate::replace::Replace {
            query: repo::search::Query {
                text: "mine".into(),
                ..Default::default()
            },
            with: "ours".into(),
            files: vec![("a".into(), vec![(1, 0)])],
        });
        assert_eq!(s.edits.draft("a"), Some("ours a"));
        assert_eq!(s.diff.files()[0].text(Side::New), Some("ours a"));
        assert_eq!(s.diff.editing(), None);
        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.undo_replace();
        assert_eq!(s.edits.draft("a"), Some("mine a"));
        assert_eq!(s.diff.files()[0].text(Side::New), Some("mine a"));
        assert_eq!(s.diff.editing(), None);
    }

    #[test]
    fn draft_safety_for_reopening_a_diff_before_the_save_reaches_the_worker() {
        use rune_kit::diff::Side;
        let files = crate::simulate::Scene::new("inline-save");
        files.write("a", "a");
        let mut s = State::load("inline-save".into(), Some(&files.root));
        s.view = Some(View::all(None));
        s.take_in(update(file("a")));
        s.edits.opened("a", "a");
        s.edits.changed("a", "mine a".into());
        s.fill_diff();
        let tx = &mut rune::Tx::default();
        s.save(vec!["a".into()], false, crate::edit::Then::Stay, tx);
        assert_eq!(files.text("a"), "mine a");
        s.fill_diff();
        assert_eq!(s.diff.files()[0].text(Side::New), Some("mine a"));
        s.take_in(update(file("a")));
        assert_eq!(s.diff.files()[0].text(Side::New), Some("mine a"));
        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.on_edit(0, rune_kit::diff::DiffEdit::Started, tx);
        s.edits.changed("a", "more mine a".into());
        s.save(vec!["a".into()], false, crate::edit::Then::Stay, tx);
        assert_eq!(files.text("a"), "more mine a");
        assert!(!s.edits.is_unsaved("a"));
        // A real external write back to the old value must still win.
        files.write("a", "a");
        s.take_in(update(file("a")));
        assert_eq!(s.diff.files()[0].text(Side::New), Some("a"));
        assert!(!s.stale && s.diff.editing().is_none());
    }

    #[test]
    fn draft_safety_for_a_pending_external_change_on_undo() {
        use rune_kit::diff::DiffEdit;
        let mut s = State::load("undo".into(), None);
        s.view = Some(View::all(None));
        s.take_in(update(file("base")));
        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.edits.opened("a", "base");
        // The text field has undone back to "base", but the newly arrived snapshot on disk
        // differs and the app still has the unsaved value from the previous event.
        s.edits.changed("a", "typed".to_owned());
        s.snapshot.changes[0].new = "external".into();
        s.diffs = Rc::new(vec![diff(&s.snapshot.changes[0], None)]);
        // Another file was saved while this draft survived.
        s.stale = true;
        s.on_edit(0, DiffEdit::Changed, &mut rune::Tx::default());
        assert!(!s.edits.is_unsaved("a"));
        assert_eq!(
            s.diff.files()[0].text(rune_kit::diff::Side::New),
            Some("external")
        );
        assert_eq!(s.diff.editing(), None);
    }

    #[test]
    fn draft_safety_when_a_closed_file_takes_the_name_of_an_open_file() {
        let dir = std::env::temp_dir().join(format!(
            "beak-destination-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let mut s = State::load("stale".into(), Some(&dir));
        let path = dir.join("b");
        std::fs::write(&path, "original").unwrap();
        s.open("b", None, true, &mut rune::Tx::default());
        std::fs::write(&path, "replacement").unwrap();
        s.follow_move("a", "b");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(s.edits.text("b"), Some("replacement"));
        assert_eq!(s.buffers.open[0].text(), "replacement");
    }

    #[test]
    fn draft_safety_when_a_file_becomes_uneditable() {
        let mut s = State::load("gone".into(), None);
        s.edits.git = true;
        s.view = Some(View::all(None));
        s.take_in(update(file("a")));
        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.edits.opened("a", "a");
        s.edits.changed("a", String::new());
        let mut gone = file("");
        gone.status = Status::Deleted;
        s.take_in(update(gone));
        s.adopt_lost();
        assert_eq!(s.diff.editing(), None);
        assert!(s.has("a"));
        assert_eq!(s.edits.draft("a"), Some(""));
        assert!(s.is_taken_by_text("closed", "a"));
    }

    #[test]
    fn one_status_for_a_file_on_both_sides() {
        let change = |path: &str, staged, status| Change {
            path: path.to_owned(),
            old_path: None,
            status,
            staged,
            old: String::new(),
            new: String::new(),
            binary: false,
            pictures: [None, None],
            locked: None,
            print: 1,
            sides: None,
        };
        let got = statuses(&[
            change("new", true, Status::Added),
            change("old", true, Status::Modified),
            change("gone", false, Status::Deleted),
            change("new", false, Status::Modified),
            change("old", false, Status::Deleted),
        ]);
        let got: Vec<_> = got.iter().map(|(p, s)| (&**p, *s)).collect();
        assert_eq!(
            got,
            [
                ("gone", Status::Deleted),
                ("new", Status::Added),
                ("old", Status::Deleted)
            ]
        );
    }
    #[test]
    fn filling_a_single_file_diff_applies_its_draft_without_losing_it() {
        let mut s = State::load("single-draft".into(), None);
        let c = file("base");
        s.snapshot.changes = vec![c.clone()];
        s.diffs = Rc::new(vec![diff(&c, None)]);
        s.view = Some(View::of(None, &c));
        s.fill_diff();
        assert_eq!(s.diff.files().len(), 1);
        assert_eq!(
            s.diff.files()[0].text(rune_kit::diff::Side::New),
            Some("base")
        );

        s.edits.opened("a", "base");
        s.edits.changed("a", "typed".to_owned());
        s.fill_diff();
        assert_eq!(s.diff.files().len(), 1);
        assert_eq!(
            s.diff.files()[0].text(rune_kit::diff::Side::New),
            Some("typed")
        );
        assert_eq!(s.edits.draft("a"), Some("typed"));

        assert!(s.diff.start_edit(0, 1, crate::work::diff_options()));
        s.fill_diff();
        assert_eq!(s.diff.editing(), Some(0));
        assert_eq!(
            s.diff.files()[0].text(rune_kit::diff::Side::New),
            Some("typed")
        );
    }

    #[test]
    fn count_uses_the_shown_diffs_for_live_files() {
        let change = |path: &str, old: &str, new: &str| Change {
            path: path.to_owned(),
            old_path: None,
            status: Status::Modified,
            staged: false,
            old: old.to_owned(),
            new: new.to_owned(),
            binary: false,
            pictures: [None, None],
            locked: None,
            print: 1,
            sides: None,
        };
        let a = change("a", "a\nold\n", "a\n");
        let b = change("b", "b\n", "B\n");
        let c = change("c", "c\n1\n2\n", "c\n");
        let raw = vec![diff(&a, None), diff(&b, None), diff(&c, None)];
        let shown = vec![diff(&a, Some("a\nmore\nnew\n")), diff(&c, Some("c\nnew\n"))];
        let mut s = State::load("count".into(), None);
        s.edits.git = true;
        s.view = Some(View::all(None));
        s.snapshot.changes = vec![a, b, c];
        s.statuses = Rc::new(statuses(&s.snapshot.changes));
        s.places = vec![0, 2];
        let added = shown[0].additions() + raw[1].additions() + shown[1].additions();
        let removed = shown[0].deletions() + raw[1].deletions() + shown[1].deletions();
        s.diffs = Rc::new(raw);
        s.diff.set_shared_files(Rc::new(shown));
        s.count();
        assert_eq!(s.summary, format!("3 files  +{added} \u{2212}{removed}"));
    }
}
