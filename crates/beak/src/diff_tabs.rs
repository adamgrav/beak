//! Diffs as tabs: that of one file, whole and at its first change, or those of all on one page.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use repo::Change;
use rune::{Cursor, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::Kit;
use rune_kit::diff::{DiffRowKind, LineRef, Side};

use crate::buffers::{Buffer, Buffers};
use crate::source::{Shown, commit_bar};
use crate::theme::{ADDED, DELETED, MODIFIED, MUTED, SEPARATOR, hex};
use crate::{State, changes, find, icons, settings};

/// What the path of a tab with a diff starts with. No file can have such a path.
const DIFF: char = '\0';
/// What the diff scrolls in.
const VIEWPORT: &str = "diff/scroll-scroll-area/scroll";
/// How many lines show above a change that was gone to.
const ABOVE: usize = 3;
const MARK_W: f32 = 4.0;

/// Whether `path` is that of a tab with a diff.
pub fn is_diff(path: &str) -> bool {
    path.starts_with(DIFF)
}

/// What a tab with a diff shows.
#[derive(Clone)]
pub struct View {
    /// The commit, or none for what is not committed.
    pub commit: Option<Rc<Shown>>,
    /// Whether the change is staged and the path of its file, or none for all of them.
    pub file: Option<(bool, String)>,
}

/// A diff that is to open, at a line if given.
pub struct Opening {
    pub view: View,
    pub keep: bool,
    pub line: Option<LineRef>,
}

impl View {
    pub fn all(commit: Option<Rc<Shown>>) -> View {
        View { commit, file: None }
    }

    /// The diff of one change of `commit`, or of those that are not committed.
    pub fn of(commit: Option<Rc<Shown>>, change: &Change) -> View {
        View {
            commit,
            file: Some((change.staged, change.path.clone())),
        }
    }

    /// Whether `self` and `other` are the same view of the diff.
    fn same(&self, other: &View) -> bool {
        fn id(v: &View) -> Option<&str> {
            v.commit.as_ref().map(|c| c.about.id.as_str())
        }
        self.file == other.file && id(self) == id(other)
    }

    /// The path of its tab.
    pub fn key(&self) -> String {
        let of = match (&self.commit, &self.file) {
            (Some(c), _) => &c.about.id,
            (None, Some((true, _))) => "staged",
            (None, _) => "changes",
        };
        match &self.file {
            Some((_, path)) => format!("{DIFF}{of}/{path}"),
            None => format!("{DIFF}{of}"),
        }
    }

    /// The one whose tab has the path `key`, if it is of what is not committed.
    pub fn from_key(key: &str) -> Option<View> {
        let key = key.strip_prefix(DIFF)?;
        let file = match key.split_once('/') {
            Some(("changes", path)) => Some((false, path.to_owned())),
            Some(("staged", path)) => Some((true, path.to_owned())),
            None if key == "changes" => None,
            _ => return None,
        };
        Some(View { commit: None, file })
    }

    /// What its tab is called.
    pub fn name(&self) -> String {
        let id = self.commit.as_ref();
        let id = id.map(|c| match &c.against {
            Some(base) => format!("since {}", base.label()),
            None => c.about.id[..7.min(c.about.id.len())].to_owned(),
        });
        match (&self.file, id.as_deref()) {
            (None, None) => "All changes".to_owned(),
            (None, Some(id)) => format!("All changes ({id})"),
            (Some((staged, path)), id) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                let of = id.unwrap_or(if *staged { "staged" } else { "changes" });
                format!("{name} ({of})")
            }
        }
    }
}

/// Going from change to change in the diff of one file.
#[derive(Default)]
pub struct Walk {
    /// The change that was gone to last.
    at: Option<usize>,
    /// The row that each change starts in, and which rows these are.
    rows: RefCell<(u64, Rc<Vec<usize>>)>,
    /// Which rows were drawn last.
    drawn: Cell<u64>,
}

impl State {
    /// The tab with a diff that shows, on either side.
    pub fn front_diff(&self) -> Option<&Buffer> {
        let mut shown = self.panes().filter_map(Buffers::current);
        shown.find(|b| b.diff.is_some())
    }

    /// Whether the tab in use shows a diff.
    pub fn in_diff(&self) -> bool {
        self.buffers.current().is_some_and(|b| b.diff.is_some())
    }

    /// The commit that the diff is of, if it is of one.
    pub fn viewed_commit(&self) -> Option<&Rc<Shown>> {
        self.view.as_ref()?.commit.as_ref()
    }

    /// Whether the diff is that of a single file.
    pub fn one_file(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.file.is_some())
    }

    /// The changes that the diff shows some of.
    pub fn viewed_changes(&self) -> &[Change] {
        match self.viewed_commit() {
            Some(shown) => &shown.changes,
            None => &self.snapshot.changes,
        }
    }

    /// What `file` of the diff was made from.
    pub fn change(&self, file: usize) -> Option<&Change> {
        self.viewed_changes().get(*self.places.get(file)?)
    }

    /// Whether the text of the file at `path` can be seen and edited in the tab `b`.
    fn has_text(&self, b: &Buffer, path: &str) -> bool {
        let changed = || {
            let mut changes = self.snapshot.changes.iter();
            changes.any(|c| crate::edit::holds_text(c) && c.path == path)
        };
        match &b.diff {
            None => b.path == path,
            Some(View { commit: None, file }) => {
                let is = |(staged, p): &(bool, String)| !staged && p == path;
                file.as_ref().is_none_or(is) && (changed() || self.edits.waiting_for_diff(path))
            }
            Some(_) => false,
        }
    }

    /// Whether any tab has the text of the file at `path`.
    pub fn is_held(&self, path: &str) -> bool {
        let mut open = self.panes().flat_map(|p| &p.open);
        open.any(|b| self.has_text(b, path))
    }

    /// Whether the tab `b` has text that is not saved.
    pub fn is_dirty(&self, b: &Buffer) -> bool {
        self.edits.unsaved().any(|path| self.has_text(b, path))
    }

    /// A preview of a deleted or unreadable file can gain the draft from a
    /// regular tab when a scan makes the working file editable.
    pub fn keep_dirty_previews(&mut self) {
        let dirty = |p: &Buffers| p.open.iter().position(|b| b.preview && self.is_dirty(b));
        let active = dirty(&self.buffers);
        let other = self.beside.as_ref().and_then(dirty);
        if let Some(i) = active {
            self.buffers.open[i].preview = false;
        }
        if let (Some(p), Some(i)) = (&mut self.beside, other) {
            p.open[i].preview = false;
        }
    }

    /// The unsaved files that no tab would have any more without these of the side in use.
    pub fn lost_with(&self, tabs: &[String]) -> Vec<String> {
        let (closed, left): (Vec<&Buffer>, Vec<&Buffer>) = self
            .buffers
            .open
            .iter()
            .partition(|b| tabs.contains(&b.path));
        let beside = self.beside.iter().flat_map(|p| &p.open);
        let left: Vec<_> = left.into_iter().chain(beside).collect();
        let unsaved = self.edits.unsaved();
        let lost = unsaved.filter(|path| {
            let held = |all: &[&Buffer]| all.iter().any(|b| self.has_text(b, path));
            held(&closed) && !held(&left)
        });
        lost.map(str::to_owned).collect()
    }

    /// Opens a diff. Without `keep`, the next file or diff opened that way takes its place.
    pub fn open_diff(&mut self, view: View, keep: bool, tx: &mut Tx) {
        // There is one diff to draw, so all of them are on one side.
        let beside = self.beside.as_ref();
        let beside = beside.filter(|p| p.open.iter().any(|b| b.diff.is_some()));
        if let Some(id) = beside.map(|p| p.id) {
            self.use_pane(id);
        }
        let key = view.key();
        let at = self.buffers.open.iter().position(|b| b.path == key);
        let at = at.unwrap_or_else(|| self.put_tab(Buffer::of_diff(view), true));
        self.buffers.activate(at, tx);
        if keep || self.is_dirty(&self.buffers.open[at]) {
            self.buffers.open[at].preview = false;
        }
        self.face_diff(tx);
    }

    pub fn open_all(&mut self, tx: &mut Tx) {
        if self.edits.git {
            self.open_diff(View::all(None), true, tx);
        }
    }

    /// Goes to a change: in the page with all of them if that is in front, or else in a tab of its
    /// own.
    pub fn show_diff(&mut self, view: View, keep: bool, tx: &mut Tx) {
        fn of(v: &View) -> Option<&str> {
            v.commit.as_ref().map(|c| c.about.id.as_str())
        }
        let front = self.front_diff().and_then(|b| b.diff.as_ref());
        let on_page = front.is_some_and(|f| f.file.is_none() && of(f) == of(&view));
        if let (true, false, Some((staged, path))) = (on_page, keep, &view.file) {
            let mut shown = self.shown.iter();
            let file = shown.position(|(_, s, p)| s == staged && p == path);
            if let Some(file) = file {
                self.diff.scroll_to_file(file, tx);
            }
            return;
        }
        self.open_diff(view, keep, tx);
    }

    /// Opens what was waited for, and has the diff be that of the tab that shows.
    pub fn face_diff(&mut self, tx: &mut Tx) {
        if let Some(Opening { view, keep, line }) = self.opening.take() {
            self.open_diff(view, keep, tx);
            if let Some(line) = line {
                self.go_to_line(line, tx);
            }
            return;
        }
        let front = self.front_diff();
        let front = front.and_then(|b| Some((b.id, b.diff.clone()?)));
        let Some((id, view)) = front else {
            if self.facing.take().is_some() {
                self.diff.stop_edit();
                self.look();
            }
            let key = self.view.as_ref().map(View::key);
            if key.is_some_and(|key| !self.has(&key)) {
                self.view = None;
                self.fill_diff();
            }
            return;
        };
        if self.loading && view.commit.is_none() {
            return;
        }
        let comes = self.facing != Some(id);
        // A long page is not made again for each letter that is typed beside it.
        let typed = self.retyped && (view.file.is_some() || self.in_diff());
        if self.view.as_ref().is_none_or(|v| !v.same(&view)) {
            self.diff.stop_edit();
            self.view = Some(view);
            self.fill_diff();
        } else if self.stale && comes || typed {
            self.refill();
        }
        if !comes {
            return;
        }
        self.facing = Some(id);
        self.walk.at = None;
        self.choose_change();
        self.look();
        let Some(b) = self.buffer_mut(id) else {
            return;
        };
        let was_open = std::mem::replace(&mut b.placed, true);
        tx.scroll_to_instant(VIEWPORT, b.scroll_x.get(), b.scroll.get());
        if !was_open && self.one_file() {
            self.go_to_change(0, tx);
        }
    }

    /// Fills the diff again, unless it is that of a commit, which stays as it is.
    pub fn refill(&mut self) {
        if self.viewed_commit().is_none() {
            self.fill_diff();
        } else {
            self.retyped = false;
            self.adopt_lost();
        }
    }

    /// The row in which each change of the only file starts.
    fn change_rows(&self) -> Rc<Vec<usize>> {
        if !self.one_file() || self.blocks.first().is_none_or(Vec::is_empty) {
            return Rc::default();
        }
        let rev = self.diff.rev();
        let mut known = self.walk.rows.borrow_mut();
        if known.0 != rev {
            let (mut rows, mut last) = (Vec::new(), None);
            for meta in (0..self.diff.row_count()).filter_map(|i| self.diff.row_meta(i)) {
                if !matches!(meta.kind, DiffRowKind::Line) {
                    continue;
                }
                let at = self.block_of(meta);
                if at.is_some() && at != last {
                    rows.push(meta.index);
                    last = at;
                }
            }
            *known = (rev, Rc::new(rows));
        }
        known.1.clone()
    }

    /// The change that was gone to if it still shows, or else the first that does or, with none in
    /// sight, the last one above.
    fn change_at(&self, rows: &[usize]) -> Option<usize> {
        let shown = self.diff.visible_rows();
        let sees = |i: &usize| rows.get(*i).is_some_and(|r| shown.contains(r));
        let first = rows.partition_point(|r| *r < shown.start);
        let near = if sees(&first) {
            Some(first)
        } else {
            first.checked_sub(1)
        };
        self.walk.at.filter(sees).or(near)
    }

    /// Goes to a line of the only file.
    pub fn go_to_line(&mut self, line: LineRef, tx: &mut Tx) {
        let drawn = self.walk.drawn.get() == self.diff.rev();
        // Shows the line if it is folded away.
        self.diff.scroll_to_line(0, line, tx);
        if drawn {
            return;
        }
        // Rune can't find a row before it was drawn once, so this goes by how high the rows are.
        let mut y = -changes::HEADER_H;
        for meta in (0..self.diff.row_count()).filter_map(|i| self.diff.row_meta(i)) {
            let at = match line.side {
                Side::Old => meta.old_line,
                Side::New => meta.new_line,
            };
            if at == Some(line.line) {
                tx.scroll_to_instant(VIEWPORT, 0.0, y.max(0.0));
                return;
            }
            y += match meta.kind {
                DiffRowKind::Line => settings::line_h(),
                DiffRowKind::Gap(gap) => changes::gap_h(gap),
                DiffRowKind::FileHeader | DiffRowKind::FileNote => changes::HEADER_H,
            };
        }
    }

    /// Goes to a change, with some context above it.
    fn go_to_change(&mut self, i: usize, tx: &mut Tx) {
        let Some(row) = self.change_rows().get(i).copied() else {
            return;
        };
        let line = |row: usize| {
            let meta = self.diff.row_meta(row)?;
            let new = meta.new_line.map(|line| LineRef::new(Side::New, line));
            new.or(meta.old_line.map(|line| LineRef::new(Side::Old, line)))
        };
        if let Some(line) = (row.saturating_sub(ABOVE)..=row).find_map(line) {
            self.go_to_line(line, tx);
        }
        self.walk.at = Some(i);
    }

    /// Goes to the next or previous change in the diff, and on to the next file after the last one.
    pub fn step_in_changes(&mut self, forward: bool, tx: &mut Tx) {
        if !self.one_file() {
            self.diff.next_hunk(forward, tx);
            return;
        }
        let rows = self.change_rows();
        let shown = self.diff.visible_rows();
        let gone_to = self
            .walk
            .at
            .filter(|i| rows.get(*i).is_some_and(|r| shown.contains(r)));
        let next = match gone_to {
            Some(i) if forward => i + 1,
            Some(i) => i.wrapping_sub(1),
            // From what shows on.
            None if forward => rows.partition_point(|r| *r < shown.start),
            None => rows.partition_point(|r| *r < shown.start).wrapping_sub(1),
        };
        if next < rows.len() {
            self.go_to_change(next, tx);
        } else if self.step_file(forward, tx) && !forward {
            let last = self.change_rows().len().saturating_sub(1);
            self.go_to_change(last, tx);
        }
    }

    /// Where the only file of the diff is among the changes, and how many there are.
    fn file_at(&self) -> (Option<usize>, usize) {
        (self.places.first().copied(), self.viewed_changes().len())
    }

    /// Goes to the next or previous file of the changes. Says whether there is one.
    pub fn step_file(&mut self, forward: bool, tx: &mut Tx) -> bool {
        if !self.one_file() {
            return self.diff.next_file(forward, tx);
        }
        let next = match self.file_at() {
            (Some(i), _) if forward => i + 1,
            (Some(i), _) => i.wrapping_sub(1),
            (None, _) => 0,
        };
        let commit = self.viewed_commit().cloned();
        let view = self.viewed_changes().get(next).map(|c| View::of(commit, c));
        let Some(view) = view else {
            return false;
        };
        self.open_diff(view, false, tx);
        true
    }

    /// Shows the diffs of single files whole, or without most of what did not change.
    fn show_whole(&mut self, whole: bool, tx: &mut Tx) {
        let at = self.change_at(&self.change_rows());
        self.whole = whole;
        self.diff.set_gaps_expanded(whole);
        if let Some(at) = at {
            self.go_to_change(at, tx);
        }
    }

    /// The keys that go through the diff of one file.
    pub fn diff_key(&mut self, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
        let free =
            !tx.text_focused() && !self.terminals.focused && ev.mods == rune::Mods::default();
        if free && self.one_file() {
            match &ev.key {
                rune::Key::Text(t) if t == "j" || t == "k" => {
                    self.step_in_changes(t == "j", tx);
                    return true;
                }
                rune::Key::Text(t) if t == "]" || t == "[" => {
                    self.step_file(t == "]", tx);
                    return true;
                }
                _ => {}
            }
        }
        self.diff.key(ev, tx)
    }
}

/// A small button that is only an icon, and does nothing if it is not `on`.
fn step(
    label: &'static str,
    glyph: &'static Icon,
    turn: f32,
    on: bool,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = row()
        .key(label)
        .w(22.0)
        .h(24.0)
        .center()
        .shrink_by(0.0)
        .radius(5.0)
        .role("button")
        .label(label)
        .disabled(!on)
        .child(
            icon(glyph, 16.0)
                .icon_rotation(turn)
                .color(hex(MUTED).alpha(if on { 1.0 } else { 0.4 })),
        );
    if on {
        b.help(label)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .on_press(run)
    } else {
        // The header would take it for a press on itself.
        b.on_press(|_: &mut State, _: &mut Tx| {})
    }
}

/// What goes through the changes and the files, for the header of the only file. `room` is how wide
/// that is.
pub fn steps(s: &State, room: f32, k: &Kit) -> Vec<El> {
    use std::f32::consts::{FRAC_PI_2, PI};
    if !s.one_file() || room < 420.0 {
        return Vec::new();
    }
    let said = |words: String| {
        let words = text(words).font(k.ty.ui).color(hex(MUTED));
        (room >= 860.0).then(|| words.shrink_by(0.0).mr(4.0))
    };
    let group = |key: &'static str| row().key(key).items_center().shrink_by(0.0);
    let mut out = Vec::new();
    let rows = s.change_rows();
    let (file, files) = s.file_at();
    if !rows.is_empty() {
        let at = s.change_at(&rows).unwrap_or(0);
        let (first, last) = (file == Some(0), file.is_some_and(|f| f + 1 == files));
        out.push(
            group("changes")
                .children(said(format!("Change {} of {}", at + 1, rows.len())))
                .child(step(
                    "Previous change",
                    &icons::EXPAND,
                    PI,
                    !(first && at == 0),
                    |s, tx| s.step_in_changes(false, tx),
                ))
                .child(step(
                    "Next change",
                    &icons::EXPAND,
                    0.0,
                    !(last && at + 1 == rows.len()),
                    |s, tx| s.step_in_changes(true, tx),
                )),
        );
    }
    if room >= 560.0 {
        if let Some(at) = file.filter(|_| files > 1) {
            out.push(
                group("files")
                    .children(said(format!("File {} of {files}", at + 1)))
                    .child(step(
                        "Previous file",
                        &icons::EXPAND,
                        FRAC_PI_2,
                        at > 0,
                        |s, tx| {
                            s.step_file(false, tx);
                        },
                    ))
                    .child(step(
                        "Next file",
                        &icons::EXPAND,
                        -FRAC_PI_2,
                        at + 1 < files,
                        |s, tx| {
                            s.step_file(true, tx);
                        },
                    )),
            );
        }
        let folds = s.diff.files().first();
        let folds = folds.is_some_and(|f| !f.hunks.is_empty()) && !s.is_page(0);
        out.extend((folds && s.diff.can_expand(0)).then(|| {
            let whole = s.whole;
            let label = if whole {
                "Fold what did not change"
            } else {
                "Show the whole file"
            };
            let b = step(label, &icons::EXPAND_ALL, 0.0, true, move |s, tx| {
                s.show_whole(!whole, tx);
            });
            if whole { b } else { b.fill(hex(SEPARATOR)) }
        }));
    }
    out
}

/// Marks down the right edge where the changes of the only file are.
fn marks(s: &State, height: f32) -> Option<El> {
    let rows = s.change_rows();
    let count = s.diff.row_count();
    if rows.is_empty() || s.blocks.is_empty() {
        return None;
    }
    // What the rows take, and the room that they have at least.
    let whole = (changes::HEADER_H + count as f32 * settings::line_h()).max(height);
    let y =
        |row: usize| (changes::HEADER_H + (row as f32 - 1.0) * settings::line_h()) / whole * height;
    let mut lane = col()
        .key("marks")
        .pin(None, Some(0.0), Some(0.0), None)
        .w(MARK_W)
        .h(height);
    for (i, row_) in rows.iter().enumerate() {
        let meta = s.diff.row_meta(*row_)?;
        let block = s.blocks[0].get(s.block_of(meta)?)?;
        let color = match (block.old.is_empty(), block.new.is_empty()) {
            (true, _) => ADDED,
            (_, true) => DELETED,
            _ => MODIFIED,
        };
        let lines = block.old.len().max(block.new.len());
        let h = (y(row_ + lines) - y(*row_)).max(3.0);
        lane = lane.child(
            el().key(format!("mark-{i}"))
                .absolute(0.0, y(*row_).min(height - h))
                .w(MARK_W)
                .h(h)
                .fill(hex(color))
                .cursor(Cursor::Pointer)
                .label(format!("Go to change {}", i + 1))
                .on_press(move |s: &mut State, tx: &mut Tx| s.go_to_change(i, tx)),
        );
    }
    Some(lane)
}

/// Why there is no diff in the tab of `view`.
fn message(s: &State, view: &View) -> String {
    match &view.file {
        _ if s.loading && view.commit.is_none() => "Reading the changes\u{2026}".to_owned(),
        Some((true, path)) => format!("{path} has no staged changes any more."),
        Some((false, path)) if view.commit.is_none() => {
            format!("{path} has no changes any more that aren\u{2019}t staged.")
        }
        file if view.commit.as_ref().is_some_and(|c| c.against.is_some()) => match file {
            Some((_, path)) => format!("{path} is as it was."),
            None => "Nothing changed since.".to_owned(),
        },
        _ if view.commit.is_some() => "This commit changed no files.".to_owned(),
        _ => "No changes in the working tree.".to_owned(),
    }
}

/// The diff in the tab `b` of `p`, in as much room as given.
pub fn view(s: &State, p: &Buffers, b: &Buffer, [width, height]: [f32; 2], k: &Kit) -> El {
    let out = col().w_full().h_full();
    let Some(view) = &b.diff else {
        return out;
    };
    let faces = s.facing == Some(b.id);
    if !faces && !s.loading {
        // It is filled before the next frame.
        return out;
    }
    let bar = commit_bar(s, view, width, k);
    let height = height - bar.as_ref().map_or(0.0, |_| crate::source::COMMIT_H);
    let out = out.children(bar);
    if !faces || s.diff.files().is_empty() {
        let message = text(message(s, view)).font(k.ty.ui).color(hex(MUTED));
        let place = col().w_full().h(height).padding(48.0).center();
        return out.child(place.child(message.wrap()));
    }
    s.walk.drawn.set(s.diff.rev());
    let in_use = p.id == s.buffers.id;
    out.child(
        col()
            .key("diff-tab")
            .w_full()
            .h(height)
            .child(changes::changes(s, width, b, k))
            .children(marks(s, height))
            .children(in_use.then(|| find::bar(s, width, k)).flatten()),
    )
}

#[cfg(test)]
mod tests {
    use crate::simulate::Scene;

    use super::*;

    #[test]
    fn tabs_of_changes_are_known_by_their_path() {
        let file = |staged, path: &str| View {
            commit: None,
            file: Some((staged, path.to_owned())),
        };
        let views = [View::all(None), file(false, "a/b.rs"), file(true, "a/b.rs")];
        let names = ["All changes", "b.rs (changes)", "b.rs (staged)"];
        for (view, name) in views.iter().zip(names) {
            assert!(is_diff(&view.key()));
            assert_eq!(view.name(), name);
            let again = View::from_key(&view.key()).unwrap();
            assert_eq!(
                (again.key(), again.file.clone()),
                (view.key(), view.file.clone())
            );
            assert!(view.same(&again));
        }
        assert!(!views[1].same(&views[2]));
        assert!(!views[0].same(&views[1]));
        assert!(View::from_key("a/b.rs").is_none());
        assert!(View::from_key("\0a41f09c/b.rs").is_none());
    }

    fn changed(name: &str) -> Scene {
        let mut s = Scene::new(name);
        s.write("a.txt", "one\n");
        s.write("b.txt", "one\n");
        s.commit("start");
        s.write("a.txt", "two\n");
        s.git(&["add", "a.txt"]);
        s.write("a.txt", "three\n");
        s.write("b.txt", "two\n");
        s.work();
        s
    }

    fn change(s: &State, path: &str, staged: bool) -> repo::Change {
        s.snapshot
            .changes
            .iter()
            .find(|c| c.path == path && c.staged == staged)
            .cloned()
            .expect("the change is there")
    }

    #[test]
    fn staged_and_unstaged_tabs_keep_their_own_place() {
        let mut s = changed("diff-tabs-staged");
        let staged = change(&s.rt.state, "a.txt", true);
        s.run(move |s, tx| s.open_diff(View::of(None, &staged), true, tx));
        assert!(s.rt.state.one_file());
        assert_eq!(
            s.rt.state.view.as_ref().unwrap().file,
            Some((true, "a.txt".to_owned()))
        );
        let shown = s.rt.state.change(0).map(|c| (c.staged, c.new.as_str()));
        assert_eq!(shown, Some((true, "two\n")));
        assert!(s.shows("Go to change 1"));
        let staged_key = s.rt.state.buffers.current().unwrap().path.clone();
        assert_eq!(staged_key, format!("{DIFF}staged/a.txt"));
        let rows = s.rt.state.change_rows();
        assert!(!rows.is_empty());

        let unstaged = change(&s.rt.state, "a.txt", false);
        s.run(move |s, tx| s.open_diff(View::of(None, &unstaged), true, tx));
        assert_eq!(
            s.rt.state.view.as_ref().unwrap().file,
            Some((false, "a.txt".to_owned()))
        );
        let shown = s.rt.state.change(0).map(|c| (c.staged, c.new.as_str()));
        assert_eq!(shown, Some((false, "three\n")));
        let unstaged_key = s.rt.state.buffers.current().unwrap().path.clone();
        assert_eq!(unstaged_key, format!("{DIFF}changes/a.txt"));
        let paths: Vec<_> =
            s.rt.state
                .buffers
                .open
                .iter()
                .map(|b| b.path.clone())
                .collect();
        assert_eq!(paths, [staged_key.clone(), unstaged_key]);
        assert!(!Rc::ptr_eq(&rows, &s.rt.state.change_rows()));

        let at =
            s.rt.state
                .buffers
                .open
                .iter()
                .position(|b| b.path == staged_key)
                .unwrap();
        s.run(move |s, tx| s.buffers.activate(at, tx));
        assert_eq!(
            s.rt.state.view.as_ref().unwrap().file,
            Some((true, "a.txt".to_owned()))
        );
        let shown = s.rt.state.change(0).map(|c| (c.staged, c.new.as_str()));
        assert_eq!(shown, Some((true, "two\n")));
    }

    #[test]
    fn single_tab_and_aggregate_transition() {
        let mut s = changed("diff-tabs-aggregate");
        let staged = change(&s.rt.state, "a.txt", true);
        s.run(move |s, tx| s.open_diff(View::of(None, &staged), true, tx));
        let rows = s.rt.state.change_rows();
        assert!(!rows.is_empty());

        s.run(|s, tx| s.open_diff(View::all(None), true, tx));
        assert!(!s.rt.state.one_file());
        assert_eq!(s.rt.state.diff.files().len(), 3);
        assert!(s.rt.state.change_rows().is_empty());
        assert!(marks(&s.rt.state, 100.0).is_none());

        // Going to a file from the aggregate page keeps the page and its staged mapping.
        let staged = change(&s.rt.state, "a.txt", true);
        s.run(move |s, tx| s.show_diff(View::of(None, &staged), false, tx));
        assert!(!s.rt.state.one_file());
        assert!(s.rt.state.view.as_ref().unwrap().file.is_none());
        let at =
            s.rt.state
                .shown
                .iter()
                .position(|(_, staged, path)| *staged && path == "a.txt")
                .unwrap();
        assert_eq!(s.rt.state.change(at).map(|c| c.staged), Some(true));

        let unstaged = change(&s.rt.state, "b.txt", false);
        s.run(move |s, tx| s.open_diff(View::of(None, &unstaged), true, tx));
        assert!(s.rt.state.one_file());
        let next = s.rt.state.change_rows();
        assert!(!next.is_empty());
        assert!(!Rc::ptr_eq(&rows, &next));
        assert_eq!(
            s.rt.state.view.as_ref().unwrap().file,
            Some((false, "b.txt".to_owned()))
        );
    }

    #[test]
    fn offscreen_diff_keeps_state_and_resumes() {
        let mut s = changed("diff-tabs-offscreen");
        let unstaged = change(&s.rt.state, "a.txt", false);
        s.run(move |s, tx| s.open_diff(View::of(None, &unstaged), true, tx));
        assert!(s.rt.state.one_file());
        let rows = s.rt.state.change_rows();
        let rev = s.rt.state.diff.rev();
        let files = s.rt.state.diff.files_ptr();
        let diff_id = s.rt.state.buffers.current().unwrap().id;
        let diff_path = s.rt.state.buffers.current().unwrap().path.clone();
        // Another tab in front leaves the diff filled where it was.
        s.run(|s, tx| {
            let b = s.buffers.current_mut().unwrap();
            b.scroll.set(42.0);
            b.placed = true;
            s.open("b.txt", None, true, tx);
        });
        assert!(s.rt.state.front_diff().is_none());
        assert_eq!(s.rt.state.facing, None);
        assert_eq!(
            s.rt.state.view.as_ref().unwrap().file,
            Some((false, "a.txt".to_owned()))
        );
        assert_eq!(s.rt.state.diff.rev(), rev);
        assert_eq!(s.rt.state.diff.files_ptr(), files);
        assert!(Rc::ptr_eq(&rows, &s.rt.state.change_rows()));
        let kept =
            s.rt.state
                .buffers
                .open
                .iter()
                .find(|b| b.path == diff_path)
                .unwrap();
        assert_eq!((kept.scroll.get(), kept.placed), (42.0, true));

        // A change while it is offscreen is read in, and going back shows it.
        s.write("a.txt", "four\n");
        s.work();
        assert!(s.rt.state.front_diff().is_none());
        assert_ne!(s.rt.state.diff.rev(), rev);
        let shown = s.rt.state.change(0).map(|c| (c.staged, c.new.as_str()));
        assert_eq!(shown, Some((false, "four\n")));

        let at =
            s.rt.state
                .buffers
                .open
                .iter()
                .position(|b| b.path == diff_path)
                .unwrap();
        s.run(move |s, tx| s.buffers.activate(at, tx));
        assert_eq!(s.rt.state.front_diff().map(|b| b.id), Some(diff_id));
        assert_eq!(s.rt.state.facing, Some(diff_id));
        assert_eq!(
            s.rt.state.view.as_ref().unwrap().file,
            Some((false, "a.txt".to_owned()))
        );
        let rows = s.rt.state.change_rows();
        assert!(!rows.is_empty());
        let shown = s.rt.state.change(0).map(|c| (c.staged, c.new.as_str()));
        assert_eq!(shown, Some((false, "four\n")));
    }

    #[test]
    fn diff_scroll_keeps_both_axes_across_tabs() {
        let mut s = changed("diff-tabs-scroll");
        let wide = "x".repeat(400);
        let long: String = (0..120).map(|i| format!("a {i} {wide}\n")).collect();
        s.write("a.txt", &long);
        s.work();
        let a = change(&s.rt.state, "a.txt", false);
        s.run(move |s, tx| s.open_diff(View::of(None, &a), true, tx));
        s.frames();
        let first = s.rt.state.buffers.current().unwrap().id;
        s.run(|_, tx| {
            tx.scroll_to_instant(VIEWPORT, 37.0, 53.0);
        });
        s.frames();
        let b = s.rt.state.buffers.current().unwrap();
        assert_eq!(
            (b.id, b.scroll_x.get(), b.scroll.get()),
            (first, 37.0, 53.0)
        );

        let other = change(&s.rt.state, "b.txt", false);
        s.run(move |s, tx| s.open_diff(View::of(None, &other), true, tx));
        let second = s.rt.state.buffers.current().unwrap();
        assert_eq!(second.path, format!("{DIFF}changes/b.txt"));
        assert_eq!(s.rt.state.facing, Some(second.id));

        let at =
            s.rt.state
                .buffers
                .open
                .iter()
                .position(|b| b.id == first)
                .unwrap();
        s.run(move |s, tx| s.buffers.activate(at, tx));
        s.frames();
        let b = s.rt.state.buffers.current().unwrap();
        assert_eq!(b.id, first);
        assert_eq!((b.scroll_x.get(), b.scroll.get()), (37.0, 53.0));
    }
}
