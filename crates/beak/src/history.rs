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

    fn ask_for_history(&mut self, path: &str) {
        let root = self.edits.root.clone();
        let read = move |path: String| History::read(&root, &path);
        self.history_request.request(path.to_owned(), read);
    }

    /// There are new commits, perhaps of the file whose history shows.
    pub fn read_history_again(&mut self) {
        if let Some(path) = self.history.as_ref().map(|h| h.path.clone()) {
            self.ask_for_history(&path);
        }
    }

    pub fn show_history(&mut self, history: Result<History, String>) {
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
pub fn blame_bar(s: &State, p: &Buffers, b: &Buffer, k: &Kit) -> Option<El> {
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
    let subject = row()
        .key("commit")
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
                .child(
                    said(format!("{}, {}", c.author, ago(now - c.time)))
                        .truncate()
                        .min_w(0.0)
                        .shrink_by(crate::LAST),
                )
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
