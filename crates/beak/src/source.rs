//! Source control: the message, the staged and other changes, and the commits below them.
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use repo::git::{Branch, Commit};
use repo::{Change, Link, Status};
use rune::{Anim, Color, Cursor, El, Icon, Key, Span, TextEdit, Tx, col, icon, rich, row, text};
use rune_kit::diff::{FileDiff, LineRef};
use rune_kit::{FileNode, FileTree, Kit, SplitPane, TextArea};
use rune_kit::{Tree, TreeItem, TreeModel, TreeRow};

use crate::conflicts::has_markers;
use crate::diff_tabs::{Opening, View};
use crate::edit::{Ask, Then};
use crate::sidebar::{CHEVRON, GAP, INDENT, PADDING, ROW_H, badge, mark, reviewed, style};
use crate::theme::{self, BG, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::work::{Op, Sync, diffs};
use crate::{State, compare, conflicts, graph, history, icons, review};

/// A row of the tree of changes.
struct Node {
    name: String,
    path: String,
    staged: bool,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// All staged changes, or all others, and how many there are.
    Group(usize),
    Folder,
    File(Status),
}

pub struct Source {
    pub message: TextEdit,
    pub committing: bool,
    pub amending: Option<Amending>,
    /// What is going on with the remote.
    pub syncing: Option<Sync>,
    tree: TreeModel<Node>,
    /// The folder chosen in a row that shows several as one.
    folder: Option<String>,
    /// The part of the height that the commits don't take.
    share: f32,
    pub graph_open: bool,
    /// How far the commits are scrolled down, and where they are to be instead.
    pub graph_at: Rc<Cell<f32>>,
    pub graph_to: Option<f32>,
}

/// The last commit, while its message is in the field to be changed.
pub struct Amending {
    id: String,
    /// What was in the field before.
    pub typed: String,
}

impl Source {
    /// The message typed for the next commit.
    pub fn typed(&self) -> &str {
        let before = self.amending.as_ref().map(|a| &a.typed);
        before.unwrap_or(&self.message.text)
    }
}

impl Default for Source {
    fn default() -> Source {
        Source {
            message: TextEdit::new(""),
            committing: false,
            amending: None,
            syncing: None,
            tree: TreeModel::new().key("changes"),
            folder: None,
            share: 0.6,
            graph_open: true,
            graph_at: Rc::default(),
            graph_to: None,
        }
    }
}

/// The same file may be staged and changed again, so a path alone does not name a row.
fn id(staged: bool, path: &str) -> String {
    format!("{}/{path}", if staged { "staged" } else { "changed" })
}

fn tree(changes: &[Change]) -> TreeModel<Node> {
    let mut out = TreeModel::new().key("changes");
    for staged in [true, false] {
        let of = || changes.iter().filter(|c| c.staged == staged);
        let count = of().count();
        if count == 0 {
            continue;
        }
        let name = if staged { "Staged Changes" } else { "Changes" };
        let top = id(staged, "");
        let group = Node {
            name: name.to_owned(),
            path: String::new(),
            staged,
            kind: Kind::Group(count),
        };
        out.insert_branch(None, top.clone(), group);
        let files = FileTree::new().build(of().map(|c| (c.path.as_str(), c.status)));
        let children = |parent: Option<&str>| {
            let mut ids: Vec<_> = files.children(parent).map(str::to_owned).collect();
            ids.reverse();
            ids
        };
        let mut left: Vec<_> = children(None);
        let mut parents = vec![top.clone(); left.len()];
        while let (Some(path), Some(parent)) = (left.pop(), parents.pop()) {
            let Some(FileNode {
                name, dir, data, ..
            }) = files.get(&path)
            else {
                continue;
            };
            let key = id(staged, &path);
            let node = Node {
                name: name.clone(),
                path: path.clone(),
                staged,
                kind: data.map_or(Kind::Folder, Kind::File),
            };
            if *dir {
                out.insert_branch(Some(&parent), key.clone(), node);
                let inside = children(Some(&path));
                parents.extend(vec![key; inside.len()]);
                left.extend(inside);
            } else {
                out.insert(Some(&parent), key, node);
            }
        }
    }
    out.expand_all();
    out
}

/// Puts `changes` in the order in which the tree lists them, for the diffs to follow it.
pub fn sort(changes: &mut [Change]) {
    let tree = tree(changes);
    let ids = (0..tree.visible_len()).filter_map(|i| Some((tree.visible_id(i)?, i)));
    let places: HashMap<&str, usize> = ids.collect();
    // A file that a folder took the place of has no row: it goes where the folder is, or last if
    // the folder shares its row with one inside it.
    changes.sort_by_cached_key(|c| {
        let place = places.get(id(c.staged, &c.path).as_str());
        (!c.staged, place.copied().unwrap_or(usize::MAX))
    });
}

/// Whether `path` is at or under `folder`.
pub fn within(path: &str, folder: &str) -> bool {
    let rest = path.strip_prefix(folder);
    folder.is_empty() || rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

impl Source {
    /// Lists `changes`, leaving closed folders closed.
    pub fn list(&mut self, changes: &[Change]) {
        let mut new = tree(changes);
        let mut ids: Vec<&str> = self.tree.children(None).collect();
        while let Some(id) = ids.pop() {
            if self.tree.is_branch(id) && !self.tree.is_expanded(id) {
                new.set_expanded(id, false);
            }
            ids.extend(self.tree.children(Some(id)));
        }
        if let Some(id) = self.tree.selected().next().filter(|id| new.contains(id)) {
            new.select(id);
        } else {
            self.folder = None;
        }
        self.tree = new;
    }
}

impl State {
    /// The changes at or under `path`, on one side.
    fn changes_in(&self, staged: bool, path: &str) -> impl Iterator<Item = &Change> {
        let changes = self.snapshot.changes.iter();
        changes.filter(move |c| c.staged == staged && within(&c.path, path))
    }

    /// Shows the diff of the row `id`, if that is a file.
    pub fn show_change(&mut self, id: &str, keep: bool, tx: &mut Tx) {
        let node = self.source.tree.get(id);
        if let Some(n) = node.filter(|n| matches!(n.kind, Kind::File(_))) {
            let view = View {
                commit: None,
                file: Some((n.staged, n.path.clone())),
            };
            let mut changes = self.snapshot.changes.iter();
            let conflict = changes.find(|c| c.path == n.path && c.status == Status::Conflicted);
            let conflict = conflict.cloned();
            if conflict.is_some_and(|c| self.open_conflict(&c, keep, tx)) {
                return;
            }
            self.show_diff(view, keep, tx);
        }
    }

    /// Chooses the change whose diff is in front.
    pub fn choose_change(&mut self) {
        if let Some(View {
            commit: None,
            file: Some((staged, path)),
        }) = &self.view
        {
            let id = id(*staged, path);
            if self.source.tree.contains(&id) {
                self.source.folder = None;
                self.source.tree.select(&id);
            }
        }
    }

    pub fn run(&mut self, op: Op) {
        if let Some(worker) = &self.worker {
            self.source.committing |= matches!(op, Op::Commit(..) | Op::Amend(..));
            self.busy.begin(&op);
            worker.run(op);
        }
    }

    pub fn stage(&mut self, staged: bool, path: &str) {
        let changes = self.changes_in(staged, path);
        if staged {
            let shown = changes.map(Change::stamp).collect();
            self.run(Op::Unstage(shown));
            return;
        }
        let paths = changes.flat_map(|c| [Some(&c.path), c.old_path.as_ref()]);
        let paths = paths.flatten().cloned().collect();
        // To Git, a conflict is settled once the file is staged, whatever is in it.
        let conflicts = self.changes_in(false, path);
        let conflicts = conflicts.filter(|c| c.status == Status::Conflicted);
        let (marked, check): (Vec<_>, Vec<_>) = conflicts.map(|c| c.path.clone()).partition(|p| {
            repo::read(&self.edits.root.join(p)).is_ok_and(|(text, _)| has_markers(&text))
        });
        if marked.is_empty() {
            self.run(Op::Stage { paths, check });
        } else {
            self.edits.ask = Some(Ask::Markers {
                marked,
                paths,
                check,
            });
        }
    }

    pub fn ask_to_discard(&mut self, path: &str) {
        // There is no version to go back to before one is chosen.
        let settled = |c: &&Change| c.status != Status::Conflicted;
        let changes = self.changes_in(false, path);
        let (untracked, tracked): (Vec<_>, Vec<_>) = changes
            .filter(settled)
            .partition(|c| c.status == Status::Untracked);
        if untracked.is_empty() && tracked.is_empty() {
            let conflicts = self.changes_in(false, path).map(|c| c.path.clone());
            let conflicts = crate::edit::some(&conflicts.collect::<Vec<_>>());
            let message = format!("Resolve the conflicts in these files first:\n{conflicts}");
            self.notice("Can\u{2019}t discard yet", message);
            return;
        }
        let unsaved = |c: &Change| Some((c.path.clone(), self.edits.draft(&c.path)?.to_owned()));
        let op = Op::Discard {
            unsaved: self
                .changes_in(false, path)
                .filter(settled)
                .filter_map(unsaved)
                .collect(),
            tracked: tracked.into_iter().cloned().collect(),
            untracked: untracked.into_iter().map(Change::stamp).collect(),
        };
        self.edits.ask = Some(Ask::Discard(op));
    }

    /// The files a commit would take in though they aren't staged: all of them, if none is.
    fn unstaged_to_commit(&self) -> Vec<String> {
        if self.snapshot.changes.iter().any(|c| c.staged) {
            return Vec::new();
        }
        let changes = self.snapshot.changes.iter();
        let paths = changes.flat_map(|c| [Some(&c.path), c.old_path.as_ref()]);
        paths.flatten().cloned().collect()
    }

    fn can_commit(&self) -> bool {
        !self.source.message.text.trim().is_empty()
            && (self.source.amending.is_some() || !self.snapshot.changes.is_empty())
            && !self.source.committing
    }

    pub fn commit(&mut self, tx: &mut Tx) {
        if !self.can_commit() {
            return;
        }
        if let Some(amending) = &self.source.amending {
            let message = self.source.message.text.clone();
            self.run(Op::Amend(message, amending.id.clone()));
            return;
        }
        // Staging a file tells Git that its conflicts are resolved, so that is not done unasked.
        let changes = self.snapshot.changes.iter();
        let conflicts = changes.filter(|c| c.status == Status::Conflicted);
        let conflicts: Vec<&str> = conflicts.map(|c| c.path.as_str()).collect();
        if !conflicts.is_empty() {
            let list = conflicts.join("\n");
            self.edits.ask = Some(Ask::Notice(
                "Can\u{2019}t commit yet",
                format!("Resolve the conflicts in these files, then stage them:\n{list}"),
            ));
            return;
        }
        // What is staged already stays as it is, whatever is unsaved.
        let paths = self.unstaged_to_commit();
        let op = Op::Commit(self.source.message.text.clone(), paths.clone());
        self.leave(paths, Then::Run(op), tx);
    }

    /// Whether the last commit can be another yet, as far as is known.
    fn can_amend(&self) -> bool {
        let pushed = matches!(
            self.snapshot.link,
            Link::Upstream {
                ahead: 0,
                gone: false,
                ..
            }
        );
        !pushed && !self.graph.log.is_empty() && self.snapshot.doing.is_none()
    }

    /// Puts the message of the last commit in the field, to change that commit.
    pub fn start_amending(&mut self) {
        if self.source.amending.is_some() || !self.edits.git {
            return;
        }
        match repo::git::last_commit(&self.edits.root) {
            Ok((id, message)) => {
                let mut field = TextEdit::new(message);
                field.focused = true;
                let typed = std::mem::replace(&mut self.source.message, field);
                let typed = typed.text.to_string();
                self.source.amending = Some(Amending { id, typed });
            }
            Err(e) => {
                let title = "Can\u{2019}t change the last commit";
                self.edits.ask = Some(Ask::Notice(title, e.to_string()));
            }
        }
    }

    fn stop_amending(&mut self) {
        if let Some(before) = self.source.amending.take() {
            self.source.message = TextEdit::new(before.typed);
        }
    }

    fn sync(&mut self, sync: Sync) {
        if let (Some(worker), None) = (&self.worker, &self.source.syncing) {
            worker.sync(sync.clone());
            self.source.syncing = Some(sync);
        }
    }

    pub fn fetch(&mut self) {
        if self.snapshot.link != Link::None {
            self.sync(Sync::Fetch);
        }
    }

    pub fn pull(&mut self) {
        if matches!(self.snapshot.link, Link::Upstream { gone: false, .. }) {
            self.sync(Sync::Pull);
        }
    }

    /// Pushes the branch, or publishes one that is not on a remote yet.
    pub fn push(&mut self) {
        match &self.snapshot.link {
            Link::None => {}
            Link::Remote(remote) => self.sync(Sync::Publish(remote.clone())),
            Link::Upstream { .. } => self.sync(Sync::Push),
        }
    }

    /// Lists what a commit changed below it, or no longer. In the history of a file, shows what the
    /// commit did to that.
    pub fn show_commit(&mut self, id: &str, _: &mut Tx) {
        let path = self.history.as_ref().and_then(|h| h.path_at(id));
        if let Some(path) = path.map(str::to_owned) {
            self.ask_for_commit(id, Wish::File(path, None));
        } else if self.commit.as_ref().is_some_and(|c| c.about.id == id) {
            self.close_commit();
        } else {
            self.ask_for_commit(id, Wish::List);
        }
    }

    /// Lists what a commit changed, and opens what is wished for.
    pub fn ask_for_commit(&mut self, id: &str, wish: Wish) {
        self.wish = wish;
        if let Some(shown) = self.commit.clone().filter(|c| c.about.id == id) {
            self.commit_request.cancel();
            self.take_commit(shown);
            return;
        }
        let root = self.edits.root.clone();
        self.commit_request.request(id.to_owned(), move |id| {
            let said = |e: std::io::Error| e.to_string();
            let about = repo::git::find_commit(&root, &id).map_err(said)?;
            let mut changes = repo::git::commit_changes(&root, &id).map_err(said)?;
            sort(&mut changes);
            let diffs = diffs(&changes);
            Ok((about, changes, diffs))
        });
    }

    /// Lists the files of `shown`, and has what was wished for opened in the next frame.
    pub fn take_commit(&mut self, shown: Rc<Shown>) {
        let opening = |view, keep, line| Opening { view, keep, line };
        self.opening = match std::mem::replace(&mut self.wish, Wish::List) {
            Wish::List => None,
            Wish::All => Some(opening(View::all(Some(shown.clone())), false, None)),
            Wish::File(path, line) => {
                let change = shown.changes.iter().find(|c| c.path == path);
                let view = change.map(|c| View::of(Some(shown.clone()), c));
                let view = view.unwrap_or_else(|| View::all(Some(shown.clone())));
                Some(opening(view, false, line))
            }
        };
        self.keep_commits_still(|s| s.commit = Some(shown));
    }

    /// Lists the files of no commit.
    pub fn close_commit(&mut self) {
        self.commit_request.cancel();
        self.commit = None;
    }
}

/// What to do with a commit once it is read.
#[derive(Default)]
pub enum Wish {
    /// Only list its files.
    #[default]
    List,
    /// Show all of them on one page.
    All,
    /// Show what it did to this file, at a line if given.
    File(String, Option<LineRef>),
}

/// A commit, and what it changed.
pub struct Shown {
    pub about: Commit,
    pub changes: Vec<Change>,
    /// The diff of each change.
    pub diffs: Rc<Vec<FileDiff>>,
    /// The branch that all work since is compared with, if this is no commit.
    pub against: Option<Branch>,
}

/// What a commit was found to be, by a thread that can't share it yet.
pub type Read = (Commit, Vec<Change>, Vec<FileDiff>);

pub fn action(label: String, glyph: &'static Icon, run: impl Fn(&mut State) + 'static) -> El {
    button(label, glyph, move |s, _| run(s))
}

/// A small button that is only an icon.
pub fn button(
    label: impl Into<String>,
    glyph: &'static Icon,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let label = label.into();
    row()
        .key(label.clone())
        .min_w(20.0)
        .h(20.0)
        .center()
        .shrink_by(0.0)
        .radius(4.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .help(label.clone())
        .label(label)
        .on_press(run)
        .child(icon(glyph, 16.0).color(hex(MUTED)))
}

/// The buttons at the end of a row, which show while the pointer is on it.
fn actions(n: &Node) -> El {
    let what = match n.kind {
        Kind::Group(_) => "all".to_owned(),
        _ => n.name.clone(),
    };
    let mut out = row()
        .key("actions")
        .pin(None, Some(2.0), Some(28.0), None)
        .h(20.0)
        .radius(4.0)
        .fill(hex(PANEL))
        .group_opacity(0.0, 1.0);
    if matches!(n.kind, Kind::Group(_)) {
        let label = "Show all on one page";
        out = out.child(button(label, &icons::ALL, State::open_all));
    }
    if !n.staged {
        let path = n.path.clone();
        let label = format!("Discard {what}");
        out = out.child(action(label, &icons::UNDO, move |s| {
            s.ask_to_discard(&path)
        }));
    }
    let (staged, path) = (n.staged, n.path.clone());
    let (word, glyph) = if staged {
        ("Unstage", &icons::MINUS)
    } else {
        ("Stage", &icons::PLUS)
    };
    let label = format!("{word} {what}");
    out.child(action(label, glyph, move |s| s.stage(staged, &path)))
}

fn message(s: &State, k: &Kit) -> El {
    let branch = &s.snapshot.branch;
    let area = TextArea::new(&s.source.message)
        .caret_blink(s.caret.blinks())
        .label("Commit message")
        .placeholder(format!("Message for {branch}"))
        .width(None)
        .auto_grow(1, 8)
        .on_edit(|s: &mut State| &mut s.source.message)
        .on_key_preview(|s: &mut State, ev, tx| {
            let commit = ev.key == Key::Enter && ev.mods.cmd;
            if commit {
                s.commit(tx);
            }
            commit
        })
        .build(k)
        .fill(hex(BG));
    let staged = s.snapshot.changes.iter().filter(|c| c.staged).count();
    let amending = s.source.amending.is_some();
    let label = match staged {
        _ if s.source.committing => "Committing\u{2026}".to_owned(),
        0 if amending => "Change Message".to_owned(),
        n if amending => format!("Amend with {n} Staged"),
        0 => "Commit All".to_owned(),
        n => format!("Commit {n} Staged"),
    };
    let ready = s.can_commit();
    let button = row()
        .key("commit")
        .w_full()
        .h(28.0)
        .center()
        .radius(6.0)
        .role("button")
        .label(label.clone())
        .disabled(!ready)
        .fill(hex(if ready { "#0a84d6" } else { "#242424" }))
        .on_press(|s: &mut State, tx: &mut Tx| s.commit(tx))
        .child(
            text(label)
                .font(theme::strong(k))
                .color(hex(if ready { TEXT } else { "#737373" })),
        );
    let button = if ready {
        button.hover(hex("#1a93e5")).cursor(Cursor::Pointer)
    } else {
        button
    };
    col()
        .key("message")
        .w_full()
        .gap(6.0)
        .pb(6.0)
        .child(area)
        .child(button)
        .children((amending || s.can_amend()).then(|| {
            let label = if amending {
                "Keep the last commit as it is"
            } else {
                "Amend the last commit"
            };
            row().child(
                row()
                    .key("amend")
                    .h(20.0)
                    .px(6.0)
                    .items_center()
                    .radius(4.0)
                    .hover(hex("#262626"))
                    .role("button")
                    .label(label)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut State, _: &mut Tx| {
                        if amending {
                            s.stop_amending();
                        } else {
                            s.start_amending();
                        }
                    })
                    .child(text(label).font(k.ty.small).color(hex(MUTED))),
            )
        }))
}

fn changes(s: &State, k: &Kit) -> El {
    let font = k.ty.ui;
    let kit = k.clone();
    let unsaved: BTreeSet<String> = s.edits.unsaved().map(str::to_owned).collect();
    let seen = s.snapshot.changes.iter().filter(|c| s.reviewed.has(c));
    let seen: BTreeSet<_> = seen.map(|c| (c.staged, c.path.clone())).collect();
    Tree::new(
        |s: &State| &s.source.tree,
        |s: &mut State| &mut s.source.tree,
        |n: &Node| &n.name,
    )
    .name("Changes")
    .style(style(k))
    .row(move |n: &Node, _| {
        let item = TreeItem::new(n.name.clone());
        match n.kind {
            Kind::Group(count) => {
                let count = text(count.to_string()).font(kit.ty.small).color(hex(MUTED));
                item.label_color(hex(TEXT))
                    .trailing(row().min_w(16.0).justify_center().child(count))
            }
            // `folder_parts` draws these over the row, each part on its own.
            Kind::Folder if n.name.contains('/') => {
                item.dot(hex("#009fff80")).label_color(Color::TRANSPARENT)
            }
            Kind::Folder => item.dot(hex("#009fff80")),
            Kind::File(status) => {
                let (icon, icon_color) = icons::for_path(&n.path);
                let item = item
                    .icon(icon)
                    .icon_color(icon_color)
                    .label_color(mark(status).1);
                let is_unsaved = !n.staged && unsaved.contains(&n.path);
                let badge = badge(Some(status), is_unsaved, &kit);
                if !is_unsaved && seen.contains(&(n.staged, n.path.clone())) {
                    let marks = row().items_center().gap(4.0).child(reviewed(&kit));
                    return item.label_color(hex(MUTED)).trailing(marks.children(badge));
                }
                match badge {
                    Some(badge) => item.trailing(badge),
                    None => item,
                }
            }
        }
    })
    .row_el(move |s: &State, n: &Node, r: &TreeRow, e: El| {
        let e = if n.kind == Kind::Folder && n.name.contains('/') {
            e.child(folder_parts(s, n, r, font))
        } else {
            e
        };
        let e = e
            .hover_group()
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .child(actions(n));
        if r.selected {
            e.outline(1.0, -1.0, hex(MODIFIED))
        } else {
            e
        }
    })
    .on_select(|s: &mut State, id: &str, tx: &mut Tx| {
        s.source.folder = None;
        s.show_change(id, false, tx);
    })
    .on_open(|s: &mut State, id: &str, tx: &mut Tx| {
        s.show_change(id, true, tx);
    })
    .build(s, k)
}

/// The buttons that fetch, pull and push, with how many commits there are for each.
fn remote(s: &State, k: &Kit) -> Option<El> {
    let (name, ahead, behind) = match &s.snapshot.link {
        Link::None => return None,
        Link::Remote(name) => (name, None, None),
        Link::Upstream {
            name,
            ahead,
            behind,
            gone,
        } => (name, Some(*ahead), (!gone).then_some(*behind)),
    };
    let doing = s.source.syncing.as_ref().map(|sync| match sync {
        Sync::Fetch => "Fetching\u{2026}",
        Sync::Pull => "Pulling\u{2026}",
        Sync::Push => "Pushing\u{2026}",
        Sync::Publish(_) => "Publishing\u{2026}",
    });
    let out = row().key("remote").h(20.0).items_center().gap(2.0);
    if let Some(doing) = doing {
        let stop = |s: &mut State| {
            if let Some(worker) = &s.worker {
                worker.stop_sync();
            }
        };
        let doing = text(doing).font(k.ty.small).color(hex(MUTED));
        return Some(
            out.child(doing)
                .child(action("Stop".to_owned(), &icons::CLOSE, stop)),
        );
    }
    let button = |label: String, glyph, count: usize, run: fn(&mut State)| {
        let b = action(label, glyph, run);
        if count == 0 {
            return b;
        }
        let count = text(count.to_string()).font(k.ty.small).color(hex(TEXT));
        b.px(4.0).gap(2.0).child(count)
    };
    let fetch = button(format!("Fetch {name}"), &icons::FETCH, 0, State::fetch);
    let pull = |n| button(format!("Pull from {name}"), &icons::PULL, n, State::pull);
    let push = match ahead {
        Some(n) => button(format!("Push to {name}"), &icons::PUSH, n, State::push),
        None => {
            let label = format!("Publish {} to {name}", s.snapshot.branch);
            let word = text("Publish").font(k.ty.small).color(hex(TEXT));
            let b = action(label, &icons::PUSH, State::push);
            b.px(4.0).gap(2.0).child(word)
        }
    };
    Some(out.child(fetch).children(behind.map(pull)).child(push))
}

pub fn sidebar(s: &State, k: &Kit) -> El {
    let panel = col()
        .key("sidebar")
        .w_full()
        .h_full()
        .px(10.0)
        .py(1.0)
        .fill(hex(PANEL));
    let why = if !s.edits.has_folder() {
        "Open a folder to see its changes."
    } else if !s.edits.git {
        "This folder is not in a Git repository, so there are no changes to show."
    } else if let Some(trouble) = &s.trouble {
        trouble
    } else if s.loading {
        "Reading the changes\u{2026}"
    } else {
        "No changes in the working tree."
    };
    let why = text(why).font(k.ty.ui).color(hex(MUTED)).wrap();
    let why = row().key("why").w_full().px(PADDING).py(6.0).child(why);
    if !s.edits.git {
        return panel.child(why);
    }
    let top = col()
        .key("top")
        .w_full()
        .h_full()
        .children(conflicts::banner(s, k))
        .child(message(s, k))
        .children((s.trouble.is_some() || s.snapshot.changes.is_empty()).then_some(why))
        .children(s.trouble.is_some().then(|| {
            history::link("again", "Try Again".to_owned(), k)
                .on_press(|s: &mut State, _: &mut Tx| s.reload())
        }))
        .child(changes(s, k).grow(1.0).min_h(0.0))
        .children(compare::list(s, k))
        .children(review::list(s, k));
    let open = s.source.graph_open;
    let title = row()
        .key("title")
        .w_full()
        .h(ROW_H + 4.0)
        .px(PADDING)
        .gap(GAP)
        .items_center()
        .shrink_by(0.0)
        .cursor(Cursor::Pointer)
        .expanded(open)
        .label("Commits")
        .on_press(|s: &mut State, _: &mut Tx| s.source.graph_open = !s.source.graph_open)
        .child(
            icon(&icons::TREE_CHEVRON, 16.0)
                .color(hex(MUTED))
                .rotate(if open {
                    0.0
                } else {
                    -std::f32::consts::FRAC_PI_2
                }),
        )
        .child(text("Commits").font(k.ty.ui).color(hex(TEXT)))
        .child(row().grow(1.0))
        .children(remote(s, k));
    if !open {
        return panel
            .child(top.grow(1.0).min_h(0.0))
            .child(row().w_full().h(1.0).fill(hex(SEPARATOR)))
            .child(title);
    }
    let title = history::title(s, k).unwrap_or(title);
    let commits = col()
        .w_full()
        .h_full()
        .child(title)
        .child(graph::view(s, k));
    let split = SplitPane::vertical(s.source.share, top, commits)
        .key("source")
        .min_sizes(140.0, 80.0)
        .divider_color(hex(SEPARATOR))
        .label("Resize the commits")
        .on_change(|s: &mut State, share| s.source.share = share)
        .on_double_press(|s: &mut State| s.source.share = 0.6)
        .build(k);
    panel.child(split.grow(1.0).min_h(0.0))
}

/// How high the bar of a commit is.
pub const COMMIT_H: f32 = 36.0;

/// What is above the diff `view`, `width` wide, if that is of a commit.
pub fn commit_bar(s: &State, view: &View, width: f32, k: &Kit) -> Option<El> {
    let shown = view.commit.as_ref()?;
    let (subject, author) = (&shown.about.subject, &shown.about.author);
    let count = shown.changes.len();
    let files = if count == 1 { "file" } else { "files" };
    let id = &shown.about.id[..10.min(shown.about.id.len())];
    let about = if shown.against.is_some() {
        let since = shown.about.parents.first().map_or("", String::as_str);
        let since = &since[..10.min(since.len())];
        format!("{count} {files}, committed or not, since {since}")
    } else if view.file.is_none() {
        format!("{author}  \u{b7}  {id}  \u{b7}  {count} {files}")
    } else {
        format!("{author}  \u{b7}  {id}")
    };
    let about = match s.reviewed.count(&shown.changes) {
        0 => about,
        seen => format!("{about}  \u{b7}  {seen} of {count} reviewed"),
    };
    let bar = row()
        .key("commit")
        .w_full()
        .h(COMMIT_H)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .shrink_by(0.0)
        .fill(hex(PANEL))
        .child(
            text(subject.to_owned())
                .font(theme::strong(k))
                .color(hex(TEXT))
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
        .children((width >= 480.0).then(|| {
            text(about)
                .font(k.ty.ui)
                .color(hex(MUTED))
                .truncate()
                .min_w(0.0)
                .shrink()
        }))
        .child(row().grow(1.0))
        .children((view.file.is_some() && count > 1).then(|| {
            let shown = shown.clone();
            let label = format!("All {count} files");
            history::link("all", label, k).on_press(move |s: &mut State, tx: &mut Tx| {
                s.open_diff(View::all(Some(shown.clone())), true, tx);
            })
        }));
    Some(bar)
}

/// The path of each part of a row that shows several folders as one: `a/b/c` at `x/a/b/c` is
/// `x/a`, `x/a/b` and `x/a/b/c`.
fn part_paths<'a>(path: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let start = path.len() - name.len();
    let mut at = start;
    name.split('/').map(move |part| {
        let end = at + part.len();
        at = end + 1;
        (part, &path[..end])
    })
}

/// The folders of a compacted row, each selected by a click.
fn folder_parts(s: &State, n: &Node, r: &TreeRow, font: rune::TextStyle) -> El {
    let id = id(n.staged, &n.path);
    parts(
        (&n.path, &n.name),
        s.source.folder.as_deref(),
        r,
        (font, MUTED),
        |folder, path| {
            let (target, id) = (path.to_owned(), id.clone());
            folder.on_press(move |s: &mut State, _: &mut Tx| {
                s.source.tree.select(&id);
                s.source.folder = Some(target.clone());
            })
        },
    )
}

/// The folders that a row for `path` shows as `name`, each underlined under the pointer or when it
/// is the one chosen, and in the colour `rest` otherwise. `wire` says what each does.
pub fn parts(
    (path, name): (&str, &str),
    chosen: Option<&str>,
    r: &TreeRow,
    (font, rest): (rune::TextStyle, &str),
    wire: impl Fn(El, &str) -> El,
) -> El {
    let color = hex(if r.selected { TEXT } else { rest });
    let x = PADDING + r.depth as f32 * INDENT + CHEVRON + GAP;
    let mut parts = row().key("parts").h(ROW_H).center_y().absolute(x, 0.0);
    for (i, (part, path)) in part_paths(path, name).enumerate() {
        if i > 0 {
            parts = parts.child(text("/").font(font).color(color).mx(2.0).a11y_hidden());
        }
        let chosen = r.selected && chosen == Some(path);
        let line = Span::new(0, part.len()).underline(color);
        let underlined = rich(part.to_owned(), vec![line]).font(font).color(color);
        let folder = row()
            .key(path.to_owned())
            .h(ROW_H)
            .center_y()
            .hover_group()
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .cursor(Cursor::Pointer)
            .label(format!("Select folder {path}"));
        let mut folder = wire(folder, path);
        folder = if chosen {
            folder.child(underlined)
        } else {
            folder
                .child(text(part.to_owned()).font(font).color(color))
                .child(
                    row()
                        .absolute(0.0, 0.0)
                        .h(ROW_H)
                        .center_y()
                        .group_opacity(0.0, 1.0)
                        .a11y_hidden()
                        .child(underlined),
                )
        };
        parts = parts.child(folder);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_part_of_a_compacted_folder_has_its_own_path() {
        let parts: Vec<_> = part_paths("x/a/b/c", "a/b/c").collect();
        assert_eq!(parts, [("a", "x/a"), ("b", "x/a/b"), ("c", "x/a/b/c")]);
        assert_eq!(
            part_paths("docs", "docs").collect::<Vec<_>>(),
            [("docs", "docs")]
        );
    }

    fn change(path: &str, staged: bool) -> Change {
        Change {
            path: path.to_owned(),
            old_path: None,
            status: Status::Modified,
            staged,
            old: String::new(),
            new: String::new(),
            binary: false,
            pictures: [None, None],
            locked: None,
            print: 1,
            sides: None,
        }
    }

    #[test]
    fn lists_a_file_on_both_sides_and_keeps_folders_closed() {
        let mut source = Source::default();
        let all = [
            change("a/b/c", true),
            change("a/b/c", false),
            change("d", false),
        ];
        source.list(&all);
        let rows = |s: &Source| {
            let rows = (0..s.tree.visible_len()).map(|i| s.tree.visible_id(i).unwrap().to_owned());
            rows.collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&source),
            [
                "staged/",
                "staged/a/b",
                "staged/a/b/c",
                "changed/",
                "changed/a/b",
                "changed/a/b/c",
                "changed/d"
            ]
        );
        source.tree.set_expanded("changed/a/b", false);
        source.tree.select("changed/d");
        source.list(&all[1..]);
        assert_eq!(rows(&source), ["changed/", "changed/a/b", "changed/d"]);
        assert!(source.tree.is_selected("changed/d"));
    }

    #[test]
    fn changes_go_in_the_order_of_the_tree() {
        let sorted = |mut all: Vec<Change>| {
            sort(&mut all);
            let ids = all.iter().map(|c| id(c.staged, &c.path));
            ids.collect::<Vec<_>>()
        };
        let all = [
            "AGENTS.md",
            "README.md",
            "docs/f10",
            "docs/f2",
            "docs/sub/x",
        ];
        let mut all: Vec<_> = all.iter().map(|path| change(path, false)).collect();
        all.push(change("z", true));
        assert_eq!(
            sorted(all),
            [
                "staged/z",
                "changed/docs/sub/x",
                "changed/docs/f2",
                "changed/docs/f10",
                "changed/AGENTS.md",
                "changed/README.md"
            ]
        );
        // A folder took the place of a file, which has no row then but is still there.
        let all = vec![change("c", false), change("a/b", false), change("a", false)];
        assert_eq!(sorted(all), ["changed/a", "changed/a/b", "changed/c"]);
        let all = vec![change("a", false), change("a/b/c", false)];
        assert_eq!(sorted(all), ["changed/a/b/c", "changed/a"]);
    }

    #[test]
    fn a_folder_holds_only_what_is_under_it() {
        assert!(within("a/b", "a") && within("a", "a") && within("a", ""));
        assert!(!within("ab", "a"));
    }
}
