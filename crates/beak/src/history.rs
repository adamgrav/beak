//! The commits that changed one file, and which commit the line with the caret is from.
use repo::git::Blame;
use rune::{Cursor, El, Latest, Tx, icon, row, text};
use rune_kit::Kit;

use crate::buffers::{Buffer, Buffers};
use crate::entries::Entry;
use crate::graph::{Graph, ago};
use crate::sidebar::{GAP, PADDING, ROW_H};
use crate::source::Wish;
use crate::source::action;
use crate::table::difference;
use crate::tabs::Act;
use crate::theme::{MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::windows::Note;
use crate::{Screen, State, icons};

/// How many commits of a file show.
const COMMITS: usize = 500;

pub const BAR_H: f32 = 26.0;

/// The name in HEAD may differ from the live path even while Git is reading it.
pub struct Pending {
    path: String,
    source: String,
}

pub struct History {
    path: String,
    graph: Graph,
    /// What the file was called in each commit.
    names: Vec<String>,
}

impl History {
    fn read(root: &std::path::Path, path: &str) -> Result<History, String> {
        let log = repo::git::file_log(root, path, COMMITS).map_err(|e| e.to_string())?;
        let (log, names) = log.into_iter().unzip();
        Ok(History {
            path: path.to_owned(),
            graph: Graph::in_line(log),
            names,
        })
    }

    /// What the file was called in the commit `id`.
    pub fn path_at(&self, id: &str) -> Option<&str> {
        let at = self.graph.log.iter().position(|c| c.id == id)?;
        self.names.get(at).map(String::as_str)
    }
}

/// Which commit the lines of the open file are from.
#[derive(Default)]
pub struct Blames {
    pub on: bool,
    pub request: Latest<(Asked, Option<Blame>)>,
    /// What was asked for last.
    asked: Option<Asked>,
    /// None if Git has nothing to say about the file.
    found: Option<(Asked, Option<Blame>)>,
}

/// A file, what it holds on disk, and the last commit.
#[derive(Clone, PartialEq)]
pub struct Asked {
    path: String,
    disk: String,
    head: Option<String>,
}

/// Where the line of `now` with the byte `at` is in `then`, which is what the text was before some
/// part of it was edited. None if that line was.
fn line_before(then: &str, now: &str, at: usize) -> Option<usize> {
    let line = |text: &str, at: usize| text[..at].matches('\n').count();
    let (range, with) = difference(then, now);
    let edited = range.start..range.start + with.len();
    let start = now[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = now[at..].find('\n').map_or(now.len(), |i| at + i);
    if then == now || end < edited.start {
        Some(line(now, at))
    } else if start >= edited.end && (start > edited.end || now[..start].ends_with('\n')) {
        // As many lines from the end as before.
        let below = now[start..].matches('\n').count();
        then.matches('\n').count().checked_sub(below)
    } else {
        None
    }
}

impl State {
    /// The commits that are listed: those of one file, or all.
    pub fn commits(&self) -> &Graph {
        self.history.as_ref().map_or(&self.graph, |h| &h.graph)
    }

    /// Lists the commits that changed the file at `path`, and shows the last one.
    pub fn open_history(&mut self, path: &str, tx: &mut Tx) {
        let there = Note::Tab(Act::File(Entry::History), path.to_owned());
        if !self.edits.git || self.ask_owner(there) {
            return;
        }
        self.sidebar.set_open(true);
        self.source.graph_open = true;
        self.show(Screen::Changes, tx);
        // From the last commit on, wherever the list of all of them was.
        tx.scroll_to_instant("graph", 0.0, 0.0);
        self.ask_for_history(path);
    }

    pub fn move_history(&mut self, old: &str, new: &str) {
        // Git shows an unstaged move as a deletion and an untracked file.
        // Keep the original name even if history has never been opened.
        for path in &self.paths {
            let Some(target) = crate::entries::after_move(path, old, new) else {
                continue;
            };
            let source = self.history_moves.remove(path);
            if source.is_none()
                && matches!(
                    self.statuses.get(path),
                    Some(repo::Status::Added | repo::Status::Untracked)
                )
            {
                continue;
            }
            let source = source.unwrap_or_else(|| path.clone());
            if source != target {
                self.history_moves.insert(target, source);
            }
        }
        let paths = self
            .history
            .iter_mut()
            .map(|h| &mut h.path)
            .chain(self.pending_history.iter_mut().map(|h| &mut h.path));
        for path in paths {
            if let Some(target) = crate::entries::after_move(path, old, new) {
                *path = target;
            }
        }
    }

    fn ask_for_history(&mut self, path: &str) {
        let previous = self
            .pending_history
            .as_ref()
            .filter(|h| h.path == path)
            .map(|h| h.source.as_str())
            .or_else(|| {
                self.history
                    .as_ref()
                    .filter(|h| h.path == path)
                    .and_then(|h| h.names.first().map(String::as_str))
            });
        // A path may have been discarded and reused by an unrelated file.
        let previous = previous.filter(|old| {
            self.snapshot
                .changes
                .iter()
                .any(|c| c.status == repo::Status::Deleted && c.path == *old)
        });
        // Until a move reaches HEAD, --follow needs the name from before the move.
        let source = self
            .snapshot
            .changes
            .iter()
            .filter(|c| c.path == path)
            .find_map(|c| match c.status {
                repo::Status::Renamed => c.old_path.as_deref(),
                repo::Status::Added | repo::Status::Untracked => previous,
                _ => None,
            })
            .or_else(|| self.history_moves.get(path).map(String::as_str))
            .unwrap_or(path)
            .to_owned();
        self.pending_history = Some(Pending {
            path: path.to_owned(),
            source: source.clone(),
        });
        let root = self.edits.root.clone();
        let read = move |path: String| History::read(&root, &path);
        self.history_request.request(source, read);
    }

    /// Follow moves only while the original is gone and the new name is
    /// still a change. A discard can undo the move without changing HEAD.
    pub fn prune_history_moves(&mut self) -> bool {
        if self.history_moves.is_empty() {
            return false;
        }
        let mut added = std::collections::BTreeSet::new();
        let mut gone = std::collections::BTreeSet::new();
        for c in &self.snapshot.changes {
            use repo::Status::{Added, Deleted, Renamed, Untracked};
            match c.status {
                Added | Untracked | Renamed => {
                    added.insert(c.path.as_str());
                    if let Some(old) = &c.old_path {
                        gone.insert(old.as_str());
                    }
                }
                Deleted => {
                    gone.insert(c.path.as_str());
                }
                _ => {}
            }
        }
        let before = self.history_moves.len();
        self.history_moves
            .retain(|path, old| added.contains(path.as_str()) && gone.contains(old.as_str()));
        self.history_moves.len() != before
    }

    /// A later request takes precedence over the history still on screen.
    pub fn read_history_again(&mut self) {
        if let Some(path) = self
            .pending_history
            .as_ref()
            .map(|p| p.path.clone())
            .or_else(|| self.history.as_ref().map(|h| h.path.clone()))
        {
            self.ask_for_history(&path);
        }
    }

    pub fn show_history(&mut self, mut history: Result<History, String>) {
        if let Some(pending) = self.pending_history.take()
            && let Ok(h) = &mut history
        {
            h.path = pending.path;
        }
        match history {
            Ok(h) if h.graph.log.is_empty() => {
                self.close_history();
                let message = format!("No commit has {} yet.", h.path);
                self.notice("No history", message);
            }
            Ok(h) => {
                let again = self.history.as_ref().is_some_and(|old| old.path == h.path);
                if !again {
                    let id = h.graph.log[0].id.clone();
                    if let Some(path) = h.names.first() {
                        self.ask_for_commit(&id, Wish::File(path.clone(), None));
                    }
                }
                self.history = Some(h);
            }
            Err(e) => self.notice("Can\u{2019}t read the history", e),
        }
    }

    pub fn close_history(&mut self) {
        self.pending_history = None;
        self.history_request.cancel();
        if self.history.take().is_some() {
            self.close_commit();
        }
    }

    /// Asks which commit the lines of the open file are from, if that is to show and isn't known.
    pub fn poll_blame(&mut self) -> bool {
        let answer = self.blame.request.take();
        let any = answer.is_some();
        if any {
            self.blame.found = answer;
        }
        if !self.blame.on || !self.edits.git {
            return any;
        }
        let Some(b) = self.buffers.current() else {
            return any;
        };
        let head = self.graph.log.first().map(|c| &c.id);
        let disk = self.edits.disk(&b.path).unwrap_or_default();
        let known = |a: &Asked| a.path == b.path && a.disk == disk && a.head.as_ref() == head;
        if self.blame.asked.as_ref().is_some_and(known) || !self.is_in_git(&b.path) {
            return any;
        }
        let asked = Asked {
            path: b.path.clone(),
            disk: disk.to_owned(),
            head: head.cloned(),
        };
        self.blame.asked = Some(asked.clone());
        let root = self.edits.root.clone();
        self.blame.request.request(asked, move |asked| {
            let blame = repo::git::blame(&root, &asked.path).ok();
            (asked, blame)
        });
        any
    }

    /// Whether Git may know something about the file at `path`.
    fn is_in_git(&self, path: &str) -> bool {
        self.explorer.contains(path) && !self.ignored.holds(path)
    }

    /// Shows the commit that a line is from.
    pub fn go_to_commit(&mut self, id: &str, tx: &mut Tx) {
        if self.ask_owner(Note::Commit(id.to_owned())) {
            return;
        }
        self.pending_history = None;
        self.history_request.cancel();
        self.history = None;
        self.show(Screen::Changes, tx);
        self.ask_for_commit(id, Wish::All);
    }
}

/// Words to press.
pub fn link(key: &'static str, label: String, k: &Kit) -> El {
    row()
        .key(key)
        .h(20.0)
        .px(6.0)
        .items_center()
        .shrink_by(0.0)
        .radius(5.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .label(label.clone())
        .child(text(label).font(k.ty.ui).color(hex(TEXT)))
}

/// What stands above the commits while they are those of one file.
pub fn title(s: &State, k: &Kit) -> Option<El> {
    let path = &s.history.as_ref()?.path;
    let name = path.rsplit('/').next().unwrap_or(path);
    Some(
        row()
            .key("history-title")
            .w_full()
            .h(ROW_H + 4.0)
            .px(PADDING)
            .gap(GAP)
            .items_center()
            .shrink_by(0.0)
            .child(
                text(format!("History of {name}"))
                    .font(k.ty.ui)
                    .color(hex(TEXT))
                    .truncate()
                    .shrink(),
            )
            .child(row().grow(1.0))
            .child(action(
                "Back to all commits".to_owned(),
                &icons::CLOSE,
                State::close_history,
            )),
    )
}

/// Says below the open file `b` who wrote the line with the caret, when and why.
pub fn blame_bar(s: &State, p: &Buffers, b: &Buffer, width: f32, k: &Kit) -> Option<El> {
    if !s.blame.on || !s.edits.git || p.id != s.buffers.id || !s.is_in_git(&b.path) {
        return None;
    }
    let bar = row()
        .key("blame")
        .w_full()
        .h(BAR_H)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .fill(hex(PANEL));
    let found = s.blame.found.as_ref().filter(|(a, _)| a.path == b.path);
    let Some((_, blame)) = found else {
        // The room for it, at least.
        return Some(bar);
    };
    let said = |words: String| text(words).font(k.ty.ui).color(hex(MUTED));
    let commit = blame.as_ref().and_then(|blame| {
        let text = blame.text.replace("\r\n", "\n");
        // Git ends the last line, which the file may not.
        let whole = text
            .strip_suffix('\n')
            .filter(|_| !b.edit.text.ends_with('\n'));
        let line = line_before(whole.unwrap_or(&text), &b.edit.text, b.edit.focus)?;
        let commit = (*blame.lines.get(line)?)?;
        blame.commits.get(commit)
    });
    let Some(c) = commit else {
        return Some(bar.child(said("Not committed yet".to_owned())));
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.map_or(0, |t| t.as_secs() as i64);
    let (id, path) = (c.id.clone(), b.path.clone());
    // Reserve the icon, both link targets and the file history label.
    // Fractional flex shrink can leave a long author wider than a split pane.
    let measure = |s: &str| rune::text::measure(s, &[], k.ty.ui, None).0;
    let room = (width - 16.0 - 14.0 - 3.0 * 6.0 - 2.0 * 12.0 - measure("File history")).max(0.0);
    let author = format!("{}, {}", c.author, ago(now - c.time));
    let by = measure(&author).min(room);
    let subject = row()
        .key("commit")
        .max_w(room - by + 12.0)
        .h(20.0)
        .px(6.0)
        .shrink()
        // What is beside the words.
        .min_w(12.0)
        .items_center()
        .radius(5.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .label(format!("Show the commit {}", c.subject))
        .on_press(move |s: &mut State, tx: &mut Tx| s.go_to_commit(&id, tx))
        .child(
            text(c.subject.clone())
                .font(k.ty.ui)
                .color(hex(TEXT))
                .truncate()
                .shrink(),
        );
    Some(
        bar.child(
            row()
                .shrink_by(0.0)
                .child(icon(&icons::CHANGES, 14.0).color(hex(MUTED))),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .items_center()
                .child(said(author).truncate().w(by).min_w(0.0).shrink())
                .child(subject),
        )
        .child(
            link("history", "File history".to_owned(), k)
                .on_press(move |s: &mut State, tx: &mut Tx| s.open_history(&path, tx)),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish_history(state: &mut State) {
        for _ in 0..400 {
            if let Some(result) = state.history_request.take() {
                state.show_history(result);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no file history result")
    }

    #[test]
    fn history_does_not_follow_a_discarded_move_to_an_unrelated_file() {
        for already_open in [false, true] {
            let mut scene = crate::simulate::Scene::new("history-recreated");
            scene.write("old", "first\n");
            scene.commit("original");
            scene.work();
            std::fs::rename(scene.root.join("old"), scene.root.join("new")).unwrap();
            scene.rt.state.follow_move("old", "new");
            scene.work();
            if already_open {
                let s = &mut scene.rt.state;
                s.ask_for_history("new");
                finish_history(s);
                assert!(s.history.is_some());
            }
            std::fs::remove_file(scene.root.join("new")).unwrap();
            scene.git(&["restore", "old"]);
            // The new file can appear before the next scan.
            if !already_open {
                scene.work();
            }
            scene.write("new", "unrelated\n");
            scene.work();
            let s = &mut scene.rt.state;
            assert!(s.history_moves.is_empty());
            s.ask_for_history("new");
            finish_history(s);
            assert!(s.history.is_none());
        }
    }

    #[test]
    fn history_can_first_open_after_renaming_a_folder() {
        let mut scene = crate::simulate::Scene::new("history-aftermove");
        scene.write("old/a", "a\n");
        scene.commit("original");
        scene.work();
        std::fs::rename(scene.root.join("old"), scene.root.join("new")).unwrap();
        scene.rt.state.follow_move("old", "new");
        let s = &mut scene.rt.state;
        s.snapshot = repo::snapshot(&scene.root, repo::Compare::Stages).unwrap();
        s.ask_for_history("new/a");
        finish_history(s);
        let history = s.history.as_ref().unwrap();
        assert_eq!(history.path, "new/a");
        assert_eq!(history.names, ["old/a"]);
        s.close_history();
        scene.commit("move");
        scene.work();
        let s = &mut scene.rt.state;
        assert!(s.history_moves.is_empty());
        s.ask_for_history("new/a");
        finish_history(s);
        assert_eq!(s.history.as_ref().unwrap().names, ["new/a", "old/a"]);
    }

    #[test]
    fn history_can_open_before_the_scan_and_follow_two_moves() {
        let mut scene = crate::simulate::Scene::new("history-two-moves");
        scene.write("a", "initial\n");
        scene.commit("original");
        scene.work();
        for (old, new) in [("a", "b"), ("b", "c")] {
            std::fs::rename(scene.root.join(old), scene.root.join(new)).unwrap();
            let s = &mut scene.rt.state;
            s.follow_move(old, new);
            s.ask_for_history(new);
            finish_history(s);
            assert_eq!(s.history.as_ref().unwrap().names, ["a"]);
            s.close_history();
            scene.work();
        }
    }

    #[test]
    fn history_follows_a_move_during_the_read_and_keeps_commit_paths() {
        let mut scene = crate::simulate::Scene::new("history-move");
        scene.write("old/a", "a\n");
        scene.write("b", "b\n");
        scene.commit("original");
        scene.work();
        let refresh = |scene: &mut crate::simulate::Scene| {
            let state = &mut scene.rt.state;
            state.snapshot = repo::snapshot(&scene.root, repo::Compare::Stages).unwrap();
            state.prune_history_moves();
            state.read_history_again();
            finish_history(state);
        };
        scene.rt.state.ask_for_history("old/a");
        std::fs::rename(scene.root.join("old"), scene.root.join("new")).unwrap();
        scene.rt.state.follow_move("old", "new");
        finish_history(&mut scene.rt.state);
        let check = |state: &State, names: &[&str]| {
            let shown = state.history.as_ref().unwrap();
            assert_eq!(shown.path, "new/a");
            assert_eq!(shown.names, names);
        };
        check(&scene.rt.state, &["old/a"]);
        scene.write("b", "another\n");
        scene.git(&["commit", "-qm", "unrelated", "--", "b"]);
        refresh(&mut scene);
        check(&scene.rt.state, &["old/a"]);
        scene.git(&["add", "-A"]);
        refresh(&mut scene);
        check(&scene.rt.state, &["old/a"]);
        scene.commit("moved");
        refresh(&mut scene);
        check(&scene.rt.state, &["new/a", "old/a"]);
        scene.rt.state.follow_move("new/a", "renamed");
        let shown = scene.rt.state.history.as_ref().unwrap();
        assert_eq!(shown.path, "renamed");
        assert_eq!(shown.names, ["new/a", "old/a"]);
        scene.rt.state.follow_move("renamed", "new/a");

        // A log refresh must not supersede a later click on another file.
        scene.rt.state.ask_for_history("b");
        refresh(&mut scene);
        assert_eq!(scene.rt.state.history.as_ref().unwrap().path, "b");
    }

    #[test]
    fn finds_the_line_before_an_edit() {
        let then = "a\nb\nc\nd\n";
        let of = |now: &str, line: &str| line_before(then, now, now.find(line).unwrap());
        assert_eq!(of(then, "c"), Some(2));
        let now = "a\nb\nnew\nmore\nc\nd\n";
        assert_eq!(of(now, "b"), Some(1));
        assert_eq!(of(now, "new"), None);
        assert_eq!(of(now, "more"), None);
        assert_eq!((of(now, "c"), of(now, "d")), (Some(2), Some(3)));
        assert_eq!(of("a\nd\n", "d"), Some(3));
        assert_eq!(of("a\nbx\nc\nd\n", "b"), None);
        assert_eq!(of("a\nbx\nc\nd\n", "c"), Some(2));
    }
}
