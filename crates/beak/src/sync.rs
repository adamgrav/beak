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
                    // The files can still be edited, whatever is wrong with the repository.
                    self.loading = false;
                    self.trouble = Some(e);
                    self.count();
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
                Op::Stage(_) => "Couldn\u{2019}t stage",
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
                Op::Abort(_) => "Couldn\u{2019}t abort",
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
        if log != self.graph.log {
            self.graph = Graph::new(log);
            self.read_history_again();
        }
        if changed {
            self.diffs = Rc::new(diffs);
            self.statuses = Rc::new(statuses(&self.snapshot.changes));
            self.source.list(&self.snapshot.changes);
        }
        if changed || self.stale {
            self.refill();
            // They may be on files that the diff doesn't show.
            self.find_notes();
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
        let (places, mut diffs): (Vec<usize>, _) = match &self.view {
            None => (Vec::new(), Rc::default()),
            Some(View { file: None, .. }) => ((0..changes.len()).collect(), all.clone()),
            Some(View {
                file: Some((staged, path)),
                ..
            }) => {
                let mut changes = changes.iter();
                let at = changes.position(|c| c.staged == *staged && c.path == *path);
                let diff = at.map(|i| all[i].clone());
                (at.into_iter().collect(), Rc::new(Vec::from_iter(diff)))
            }
        };
        if of.is_none() {
            for (file, c) in places.iter().map(|i| &changes[*i]).enumerate() {
                if let (false, None, Some(text)) = (c.staged, c.locked, self.edits.draft(&c.path)) {
                    // The first one copies them all.
                    Rc::make_mut(&mut diffs)[file] = diff(c, Some(text));
                }
            }
        }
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
        // Rune goes on editing a file whose text came back the same, wherever it is now.
        if let Some(file) = self.diff.editing() {
            if !self.is_live(file) {
                self.diff.stop_edit();
            } else if let Some((path, text)) = self.change(file).map(|c| (&c.path, &c.new)) {
                self.edits.opened(&path.clone(), &text.clone());
            }
        }
        if of.is_none() {
            self.stale = false;
            self.retyped = false;
        }
        self.adopt_lost();
        self.count();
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
        let live = |i: usize| self.places.iter().position(|p| live && *p == i);
        let files = self.diffs.iter().enumerate();
        let files = files.map(|(i, f)| live(i).map_or(f, |file| &self.diff.files()[file]));
        let (added, removed) =
            files.fold((0, 0), |(a, r), f| (a + f.additions(), r + f.deletions()));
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
}
