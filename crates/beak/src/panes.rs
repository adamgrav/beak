//! The editor split in two, and dragging tabs about: along the row, to the other side, and into
//! another window or one of their own.
use std::cell::Cell;
use std::path::PathBuf;

use rune::{
    Cursor, Drag, DragPayload, El, PayloadDragOutcome, PayloadHover, Phase, PointerButton,
    PointerEvent, Tx, col, el, row,
};
use rune_kit::Kit;

use crate::buffers::{self, Buffer, Buffers, next_id};
use crate::diff_tabs::is_diff;
use crate::files::{is_untitled, path_in};
use crate::theme::{MODIFIED, SEPARATOR, hex};
use crate::{State, tabs};

/// The least that a side is wide.
const LEAST_W: f32 = 160.0;

/// Where a tab is put.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// Among those of this side, at a place if given.
    In(u32, Option<usize>),
    /// On a side of its own, which is the right one if so.
    Side(bool),
}

/// Where a dragged tab would go: over the tabs or the text of this side.
#[derive(Clone, Copy, PartialEq)]
pub enum Spot {
    Tab(u32, usize),
    Text(u32, Target),
}

/// A tab as it is dragged.
pub struct Dragged {
    ticket: std::sync::Weak<()>,
    window: String,
    side: u32,
    root: PathBuf,
    path: String,
    /// The text on disk and the one that is not saved.
    unsaved: Option<(String, String)>,
}

/// Keep the destination's snapshot until the drag is acknowledged by the
/// source. Only that pair may retire the source copy of the draft.
struct Accepted {
    source: String,
    root: PathBuf,
    unsaved: Option<String>,
    path: String,
    side: u32,
    dest: String,
    window: Box<crate::kept::Kept>,
}

thread_local! {
    static TAKEN: Cell<Option<Accepted>> = const { Cell::new(None) };
}

/// The open files of both sides.
pub fn all<'a>(
    here: &'a mut Buffers,
    beside: &'a mut Option<Buffers>,
) -> impl Iterator<Item = &'a mut Buffer> {
    let beside = beside.iter_mut().flat_map(|p| &mut p.open);
    here.open.iter_mut().chain(beside)
}

impl Buffers {
    pub fn give_steps(&mut self, to: &mut Buffer) {
        if let Some(b) = self.open.iter_mut().find(|b| b.path == to.path) {
            b.give_steps(to);
        }
    }

    pub fn receive_steps(&mut self, from: &mut Buffer) {
        if let Some(b) = self.open.iter_mut().find(|b| b.path == from.path) {
            from.give_steps(b);
        }
    }
}

impl State {
    pub fn panes(&self) -> impl Iterator<Item = &Buffers> {
        std::iter::once(&self.buffers).chain(&self.beside)
    }

    pub fn has(&self, path: &str) -> bool {
        self.panes().any(|p| p.has(path))
    }

    pub fn buffer_mut(&mut self, id: u32) -> Option<&mut Buffer> {
        all(&mut self.buffers, &mut self.beside).find(|b| b.id == id)
    }

    /// Brings the open files up to date with the unsaved text and the disk.
    pub fn refresh(&mut self) {
        self.buffers.refresh(&mut self.edits);
        if let Some(beside) = &mut self.beside {
            for b in &mut beside.open {
                // Both panes must reflect one read even during an external write.
                if let Some(source) = self.buffers.open.iter().find(|o| o.path == b.path) {
                    b.follow(source);
                } else {
                    b.refresh(&mut self.edits);
                }
            }
        }
    }

    /// Has the same file on the other side show what was typed in the open one.
    pub fn show_beside(&mut self) {
        let Some(b) = self.buffers.current() else {
            return;
        };
        let mut open = self.beside.iter_mut().flat_map(|p| &mut p.open);
        if let Some(other) = open.find(|o| o.path == b.path) {
            other.follow(b);
            other.preview = false;
        }
    }

    /// Makes `new` the side in use, and returns the one that was.
    fn replace_pane(&mut self, mut new: Buffers) -> Buffers {
        self.buffers.blur();
        for b in &mut new.open {
            self.buffers.give_steps(b);
        }
        let mut old = std::mem::replace(&mut self.buffers, new);
        // Those are of the window.
        self.buffers.recent = std::mem::take(&mut old.recent);
        self.buffers.closed = std::mem::take(&mut old.closed);
        old.marks = Default::default();
        self.peek = None;
        self.look();
        old
    }

    /// Makes the side `id` the one that keys and menus work on.
    pub fn use_pane(&mut self, id: u32) {
        if let Some(beside) = self.beside.take_if(|b| b.id == id) {
            self.beside = Some(self.replace_pane(beside));
            self.right = !self.right;
        }
    }

    /// Makes the side with the file at `path` the one in use, if the other has not got it.
    pub fn use_pane_of(&mut self, path: &str) {
        let beside = self.beside.as_ref().filter(|p| p.has(path));
        if let Some(id) = beside.map(|p| p.id).filter(|_| !self.buffers.has(path)) {
            self.use_pane(id);
        }
    }

    /// Goes to the left or right side.
    pub fn use_side(&mut self, right: bool, tx: &mut Tx) {
        if self.right != right
            && let Some(id) = self.beside.as_ref().map(|b| b.id)
        {
            self.use_pane(id);
            self.focus_editor(tx);
        }
    }

    /// Leaves one side when the other has no tabs any more.
    pub fn settle(&mut self) {
        if self.buffers.open.is_empty()
            && let Some(beside) = self.beside.take()
        {
            self.replace_pane(beside);
        }
        self.beside.take_if(|b| b.open.is_empty());
        if self.beside.is_none() {
            self.right = false;
        }
    }

    pub fn close_here(&mut self, paths: &[String], tx: &mut Tx) {
        self.edits.revoke_transfer();
        for path in paths {
            if let Some(other) = &mut self.beside
                && let Some(b) = self.buffers.open.iter_mut().find(|b| b.path == *path)
            {
                other.receive_steps(b);
            }
            self.buffers.close(path, tx);
        }
        self.settle();
        self.focus_editor(tx);
    }

    /// Puts the tab of the file at `path` on the side `from` elsewhere, or a copy of it.
    pub fn send_tab(&mut self, path: &str, from: u32, to: Target, copy: bool, tx: &mut Tx) {
        // There is one diff to draw, so all of them stay where they are.
        if is_diff(path) && !matches!(to, Target::In(id, _) if id == from) {
            return;
        }
        self.use_pane(from);
        let open = &self.buffers.open;
        let Some(i) = open.iter().position(|b| b.path == path) else {
            return;
        };
        // Alone, it would only change sides with nothing.
        let copy = copy || open.len() == 1 && matches!(to, Target::Side(_));
        let mut tab = if copy {
            open[i].again()
        } else {
            self.buffers.take(i)
        };
        tab.preview = false;
        let mut at = match to {
            Target::In(_, at) => at,
            Target::Side(_) => None,
        };
        match to {
            Target::In(id, _) if id == from => at = at.map(|at| at - usize::from(at > i)),
            Target::In(id, _) => self.use_pane(id),
            Target::Side(right) => {
                let new = Buffers {
                    id: next_id(),
                    ..Buffers::default()
                };
                self.beside = Some(self.replace_pane(new));
                self.right = right;
                self.share = 0.5;
            }
        }
        let open = &mut self.buffers.open;
        let at = if let Some(there) = open.iter().position(|b| b.path == path) {
            if !copy {
                tab.give_steps(&mut open[there]);
            }
            open[there].preview = false;
            there
        } else {
            if copy && let Some(other) = &mut self.beside {
                other.give_steps(&mut tab);
            }
            let at = at.unwrap_or(self.buffers.active + 1).min(open.len());
            open.insert(at, tab);
            at
        };
        if let Some(beside) = &self.beside {
            beside.restore_scroll(tx);
        }
        self.settle();
        self.buffers.activate(at, tx);
        self.buffers.focus();
    }

    /// Takes the tab of `path` away, as it is in another window from now on.
    fn let_go(&mut self, path: &str, tx: &mut Tx) {
        let Some(i) = self.buffers.open.iter().position(|b| b.path == path) else {
            return;
        };
        self.buffers.take(i);
        // A file is open in one window only, so the other side gives it up too.
        if let Some(beside) = &mut self.beside
            && let Some(i) = beside.open.iter().position(|b| b.path == path)
        {
            beside.take(i);
        }
        self.edits.forget(path);
        self.stale = true;
        self.settle();
        if !self.buffers.open.is_empty() {
            self.buffers.activate(self.buffers.active, tx);
            self.buffers.focus();
        }
    }

    /// Moves the tab of `path` to a small window of its own, at this point of the screen if given.
    pub fn tab_to_window(&mut self, path: &str, at: Option<(i32, i32)>, tx: &mut Tx) {
        let mut open = self.buffers.open.iter();
        let Some(b) = open.find(|b| b.path == path && b.diff.is_none()) else {
            return;
        };
        let kept = self.window_of(b, at);
        self.let_go(path, tx);
        crate::open_as(kept.folder(), |key| {
            self.keep_with(key.to_owned(), kept.clone());
            Some(kept)
        });
    }

    pub fn dragged(&self, side: u32, path: &str) -> Dragged {
        let mut unsaved = self.edits.drafts().filter(|(p, ..)| *p == path);
        Dragged {
            ticket: self.edits.ticket(),
            window: self.key.clone(),
            side,
            root: self.edits.root.clone(),
            path: path.to_owned(),
            unsaved: unsaved
                .next()
                .map(|(_, disk, text)| (disk.to_owned(), text.to_owned())),
        }
    }

    /// Gives the tab of `path` up if another window took it, or a window of its own.
    pub fn drag_ended(&mut self, side: u32, path: &str, how: PayloadDragOutcome, tx: &mut Tx) {
        self.spot = None;
        let taken = TAKEN.take();
        match how {
            PayloadDragOutcome::Dropped => {
                if let Some(t) = taken
                    && t.source == self.key
                    && t.side == side
                    && t.path == path
                    && t.root == self.edits.root
                    && t.unsaved.as_deref() == self.edits.draft(path)
                {
                    self.use_pane(side);
                    self.let_go(path, tx);
                    self.keep_with(t.dest, *t.window);
                }
            }
            PayloadDragOutcome::ReleasedOutside { screen } => {
                self.use_pane(side);
                self.tab_to_window(path, screen, tx);
            }
            _ => {}
        }
    }

    pub fn dropped(&mut self, d: &Dragged, to: Target, tx: &mut Tx) {
        self.spot = None;
        if d.window == self.key {
            // On the text it is over already.
            if to != Target::In(d.side, None) {
                self.send_tab(&d.path, d.side, to, false, tx);
            }
            return;
        }
        if is_diff(&d.path) || d.ticket.upgrade().is_none() {
            return;
        }
        let path = if is_untitled(&d.path) {
            self.new_tab(tx);
            self.buffers.current().map(|b| b.path.clone())
        } else {
            Some(path_in(&self.edits.root, &d.root.join(&d.path)))
        };
        let Some(path) = path else {
            return;
        };
        if d.unsaved.is_some() && self.edits.is_unsaved(&path) {
            let message = format!("{path} has other changes in this window. Save them first.");
            self.notice("Can\u{2019}t move it here", message);
            return;
        }
        let empty = self.buffers.open.is_empty();
        // A new editor must start with the draft. Installing it after
        // opening the file would add an undo step for unrelated disk text.
        let before = d
            .unsaved
            .as_ref()
            .and_then(|_| self.edits.disk(&path).map(str::to_owned));
        if let Some((disk, text)) = &d.unsaved {
            self.edits.opened(&path, disk);
            self.edits.changed(&path, text.clone());
        }
        if !is_untitled(&path) && self.load_tab(&path, false).is_none() {
            if d.unsaved.is_some() {
                self.edits.forget(&path);
                if let Some(disk) = before {
                    self.edits.opened(&path, &disk);
                }
            }
            return;
        }
        if d.unsaved.is_some() {
            self.refresh();
            self.stale = true;
        }
        if !is_untitled(&path) {
            self.open_in_window(&path, None, true, tx);
        }
        if self.has(&path) {
            let here = self.buffers.id;
            let to = if empty { Target::In(here, None) } else { to };
            if to != Target::In(here, None) {
                self.send_tab(&path, here, to, false, tx);
            }
            TAKEN.set(Some(Accepted {
                source: d.window.clone(),
                root: d.root.clone(),
                unsaved: d.unsaved.as_ref().map(|(_, text)| text.clone()),
                path: d.path.clone(),
                side: d.side,
                dest: self.key.clone(),
                window: Box::new(self.as_kept()),
            }));
            tx.focus_window(self.key.clone());
        }
    }
}

/// Lets the tab at `i` of `p` be dragged, and others be put beside it.
pub fn draggable(s: &State, p: &Buffers, i: usize, tab: El) -> El {
    let (side, path) = (p.id, p.open[i].path.clone());
    let from = path.clone();
    // Before it or after it.
    let place = move |at: PointerEvent| i + usize::from(at.x > at.w / 2.0);
    let bar = |right: bool| {
        let bar = el().w(2.0).h_full().fill(hex(MODIFIED));
        let edge = |on: bool| on.then_some(0.0);
        bar.pin(edge(!right), Some(0.0), edge(right), Some(0.0))
    };
    let spot = |at: usize| s.spot == Some(Spot::Tab(side, at));
    let last = i + 1 == p.open.len();
    target(
        tab.on_drag_payload(move |s: &State| Some(DragPayload::new(s.dragged(side, &from))))
            .on_payload_drag_end(move |s: &mut State, how, tx: &mut Tx| {
                s.drag_ended(side, &path, how, tx);
            }),
        Some(side),
        move |at| Spot::Tab(side, place(at)),
    )
    .children(spot(i).then(|| bar(false)))
    .children((last && spot(i + 1)).then(|| bar(true)))
}

/// Lets tabs be put after the last one of `p`.
pub fn end_of_tabs(_: &State, p: &Buffers, bar: El) -> El {
    let (side, end) = (p.id, p.open.len());
    target(bar, Some(side), move |_| Spot::Tab(side, end))
}

/// Lets tabs be dropped on `el`, where `spot` says. One with a diff can go only along its own row,
/// which `el` is in if it is `among` the tabs of that side.
fn target(el: El, among: Option<u32>, spot: impl Fn(PointerEvent) -> Spot + Copy + 'static) -> El {
    el.accepts_payload(move |s: &State, payload| {
        let tab = payload.downcast_ref::<Dragged>();
        tab.is_some_and(|d| {
            !is_diff(&d.path) || d.window == s.key && among.is_some_and(|side| side == d.side)
        })
    })
    .on_payload_hover(move |s: &mut State, ev: &PayloadHover, _: &mut Tx| {
        s.spot = ev.point().filter(|_| ev.over()).map(spot);
    })
    .on_payload_drop_as(move |s: &mut State, d: &Dragged, at, tx: &mut Tx| {
        let to = match spot(at) {
            Spot::Tab(side, at) => Target::In(side, Some(at)),
            Spot::Text(_, to) => to,
        };
        s.dropped(d, to, tx);
    })
}

fn pane(s: &State, p: &Buffers, [width, height]: [f32; 2], k: &Kit, scale: f32) -> El {
    let id = p.id;
    let split = s.beside.is_some();
    let text = [width, height - tabs::HEIGHT];
    let below = col()
        .key("below")
        .w_full()
        .h(text[1])
        .child(buffers::editor(s, p, text, k, scale));
    let below = target(below, None, move |at| {
        let right = at.x > at.w / 2.0;
        Spot::Text(
            id,
            if split {
                Target::In(id, None)
            } else {
                Target::Side(right)
            },
        )
    });
    let over = match s.spot {
        Some(Spot::Text(side, to)) if side == id => Some(to),
        _ => None,
    };
    let over = over.map(|to| {
        let half = |on: bool| Some(if on { width / 2.0 } else { 0.0 });
        let (left, right) = match to {
            Target::Side(right) => (half(right), half(!right)),
            Target::In(..) => (Some(0.0), Some(0.0)),
        };
        el().fill(hex(MODIFIED).alpha(0.12))
            .border(1.0, hex(MODIFIED).alpha(0.5))
            .pin(left, Some(0.0), right, Some(0.0))
    });
    col()
        .key(format!("pane-{id}"))
        .w(width)
        .h(height)
        .shrink_by(0.0)
        // Before anything in it hears of the press.
        .on_any_press(move |s: &mut State, _: PointerButton, at, _: &mut Tx| {
            let inside = (0.0..at.w).contains(&at.x) && (0.0..at.h).contains(&at.y);
            let covered = s.palette.is_some() || s.edits.ask.is_some() || s.enlarged.is_some();
            if inside && !covered {
                s.use_pane(id);
            }
        })
        .child(tabs::view(s, p, k))
        .child(below.children(over))
}

/// The open files, in as much room as given.
pub fn view(s: &State, [width, height]: [f32; 2], k: &Kit, scale: f32) -> El {
    let panes = row().key("panes").w_full().h_full();
    let Some(beside) = &s.beside else {
        return panes.child(pane(s, &s.buffers, [width, height], k, scale));
    };
    let (left, right) = if s.right {
        (beside, &s.buffers)
    } else {
        (&s.buffers, beside)
    };
    let room = width - 1.0;
    let least = LEAST_W.min(room.max(0.0) / 2.0);
    let most = (room - least).max(least);
    let left_w = (room * s.share).clamp(least, most).round();
    let grip = row()
        .key("split-grip")
        .absolute(left_w - 3.0, 0.0)
        .w(7.0)
        .h_full()
        .cursor(Cursor::ResizeEw)
        .keeps_text_selection()
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                d.data = left_w;
            }
            s.share = ((d.data + d.dx).clamp(least, most) / room).clamp(0.0, 1.0);
        });
    // Resolve the active file first. The second view can now share
    // its tokens even while a large file is still being highlighted.
    let draw_left = || pane(s, left, [left_w, height], k, scale);
    let draw_right = || pane(s, right, [room - left_w, height], k, scale);
    let (left, right) = if s.right {
        let right = draw_right();
        (draw_left(), right)
    } else {
        (draw_left(), draw_right())
    };
    panes
        .child(left)
        .child(row().w(1.0).h_full().shrink_by(0.0).fill(hex(SEPARATOR)))
        .child(right)
        .child(grip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn window(key: &str, root: &std::path::Path, open: &[&str], tx: &mut Tx) -> State {
        let mut s = State::load(key.to_owned(), Some(root));
        for path in open {
            s.open(path, None, true, tx);
        }
        s
    }

    fn names(p: &Buffers) -> Vec<&str> {
        p.open.iter().map(|b| b.path.as_str()).collect()
    }

    #[test]
    fn recovery_preserves_a_literal_carriage_return_in_an_lf_draft() {
        let f = crate::simulate::Scene::new("recover-literal");
        f.write("a", "ab\nc");
        let tx = &mut Tx::default();
        let mut s = window("before", &f.root, &["a"], tx);
        let b = s.buffers.current_mut().unwrap();
        b.edit.set_caret(1);
        b.edit.insert("\r");
        b.edit.insert("\n");
        s.typed();
        let expected = "a\r\nb\nc";
        assert_eq!(s.edits.draft("a"), Some(expected));
        let mut reopened = State::load("after".into(), Some(&f.root));
        reopened.bring_back(s.as_kept());
        let b = reopened.buffers.current().unwrap();
        assert_eq!(b.text(), expected);
        assert_eq!(b.edit.text, expected);
        reopened.save_current(tx);
        assert_eq!(f.text("a"), expected);
        reopened.refresh();
        let b = reopened.buffers.current().unwrap();
        assert_eq!(b.text(), expected);
        // The on-disk file now has mixed endings and stays read-only.
        assert!(b.locked.is_some());
    }

    #[test]
    fn failed_handoff_never_creates_a_second_draft() {
        let missing = std::env::temp_dir().join(format!(
            "beak-drag-{}-{}",
            std::process::id(),
            crate::kept::now()
        ));
        fs::create_dir(&missing).unwrap();
        let root = fs::canonicalize(&missing).unwrap();
        fs::write(root.join("a"), "a").unwrap();
        let tx = &mut Tx::default();
        let mut from = window("one", &root, &["a"], tx);
        let mut to = window("two", &root, &[], tx);
        from.edits.changed("a", "new a".into());
        let d = from.dragged(from.buffers.id, "a");
        fs::remove_file(root.join("a")).unwrap();
        to.dropped(&d, Target::Side(true), tx);
        assert!(TAKEN.take().is_none());
        assert_eq!(from.edits.draft("a"), Some("new a"));
        assert!(!to.edits.is_unsaved("a") && !to.has("a"));
        assert!(to.edits.ask.is_some());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_late_handoff_cannot_retire_a_newer_edit() {
        let tx = &mut Tx::default();
        let mut from = State::load("one".into(), None);
        let mut to = State::load("two".into(), None);
        from.new_tab(tx);
        from.buffers.current_mut().unwrap().edit.insert("first");
        from.typed();
        let side = from.buffers.id;
        let path = from.buffers.current().unwrap().path.clone();
        let d = from.dragged(side, &path);
        from.buffers.current_mut().unwrap().edit.insert(" second");
        from.typed();
        to.dropped(&d, Target::Side(true), tx);
        from.drag_ended(side, &path, PayloadDragOutcome::Dropped, tx);
        assert_eq!(from.edits.draft(&path), Some("first second"));
        assert!(from.has(&path));
        assert!(to.edits.unsaved().next().is_none() && to.buffers.open.is_empty());
    }

    #[test]
    fn a_dropped_tab_replaces_no_preview() {
        let root = std::env::temp_dir().join(format!("beak-previews-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(root.join(name), name).unwrap();
        }
        let tx = &mut Tx::default();
        let mut from = window("one", &root, &[], tx);
        from.open("b", None, false, tx);
        let mut to = window("two", &root, &[], tx);
        to.open("a", None, false, tx);
        let (side, here) = (from.buffers.id, to.buffers.id);
        to.dropped(&from.dragged(side, "b"), Target::In(here, None), tx);
        assert_eq!(names(&to.buffers), ["a", "b"]);
        assert!(to.buffers.open[0].preview && !to.buffers.open[1].preview);
        // The next preview still takes the place of the one before.
        to.open("c", None, false, tx);
        assert_eq!(names(&to.buffers), ["c", "b"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_split_copies_internal_cr_and_lf_without_normalizing_twice() {
        let f = crate::simulate::Scene::new("split-cr");
        f.write("a", "ab\nc");
        let tx = &mut Tx::default();
        let mut s = window("split-cr", &f.root, &["a"], tx);
        let b = s.buffers.current_mut().unwrap();
        b.edit.set_caret(1);
        b.edit.insert("\r");
        b.edit.insert("\n");
        assert_eq!(b.text(), "a\r\nb\nc");
        s.typed();
        s.send_tab("a", s.buffers.id, Target::Side(true), true, tx);
        for p in s.panes() {
            assert_eq!(p.current().unwrap().text(), "a\r\nb\nc");
            assert_eq!(p.current().unwrap().edit.focus, 3);
        }
        s.refresh();
        for p in s.panes() {
            assert_eq!(p.current().unwrap().text(), "a\r\nb\nc");
        }
        s.buffers.current_mut().unwrap().edit.insert("z");
        s.typed();
        for p in s.panes() {
            assert_eq!(p.current().unwrap().text(), "a\r\nzb\nc");
        }
    }

    #[test]
    fn split_reopen_after_one_line_save_preserves_the_shared_line_endings() {
        let f = crate::simulate::Scene::new("split-reopen");
        f.write("a", "base\r\n");
        f.write("b", "other");
        let tx = &mut Tx::default();
        let mut s = window("split-reopen", &f.root, &["a"], tx);
        let left = s.buffers.id;
        let b = s.buffers.current_mut().unwrap();
        b.edit.set_selection(0, 5);
        b.edit.insert("one");
        s.typed();
        s.save_current(tx);
        assert_eq!(fs::read_to_string(f.root.join("a")).unwrap(), "one");

        s.open("b", None, true, tx);
        s.send_tab("b", left, Target::Side(true), false, tx);
        let right = s.buffers.id;
        assert_ne!(left, right);
        s.open_in_window("a", None, true, tx);
        s.use_pane(left);
        s.buffers.current_mut().unwrap().edit.insert("\n");
        s.typed();
        assert_eq!(s.edits.draft("a"), Some("one\r\n"));
        s.refresh();
        for p in s.panes() {
            assert_eq!(p.current().unwrap().edit.text, "one\n");
            assert_eq!(p.current().unwrap().text(), "one\r\n");
        }
        s.use_pane(right);
        s.buffers.current_mut().unwrap().edit.undo();
        s.typed();
        assert_eq!(s.edits.draft("a"), None);
        for p in s.panes() {
            assert_eq!(p.current().unwrap().edit.text, "one");
        }
    }

    #[test]
    fn opening_the_same_file_after_a_disk_edit_updates_both_panes_before_saving() {
        let f = crate::simulate::Scene::new("split-new-disk");
        f.write("a", "old\n");
        f.write("b", "other");
        let tx = &mut Tx::default();
        let mut s = window("split-new-disk", &f.root, &["a", "b"], tx);
        let left = s.buffers.id;
        s.send_tab("b", left, Target::Side(true), false, tx);
        f.write("a", "new\r\n");
        s.open_in_window("a", None, true, tx);
        s.use_pane(left);
        let b = s.buffers.current_mut().unwrap();
        b.edit.set_caret(0);
        b.edit.insert("!");
        s.typed();
        s.save_current(tx);
        assert_eq!(fs::read_to_string(f.root.join("a")).unwrap(), "!new\r\n");
    }

    #[test]
    fn reopening_a_draft_does_not_decode_a_literal_cr_as_a_line_ending() {
        let f = crate::simulate::Scene::new("split-literal");
        f.write("a", "ab\nc");
        f.write("b", "other");
        let tx = &mut Tx::default();
        let mut s = window("split-literal", &f.root, &["a"], tx);
        let left = s.buffers.id;
        let b = s.buffers.current_mut().unwrap();
        b.edit.set_caret(1);
        b.edit.insert("\r");
        b.edit.insert("\n");
        s.typed();
        s.open("b", None, true, tx);
        s.send_tab("b", left, Target::Side(true), false, tx);
        s.open_in_window("a", None, true, tx);
        s.refresh();
        for p in s.panes() {
            assert_eq!(p.current().unwrap().edit.text, "a\r\nb\nc");
            assert_eq!(p.current().unwrap().text(), "a\r\nb\nc");
        }
    }

    #[test]
    fn undo_crosses_a_split_without_undoing_the_mirror() {
        let f = crate::simulate::Scene::new("split-undo");
        f.write("a", "base\r\n");
        let tx = &mut Tx::default();
        let mut s = window("split-undo", &f.root, &["a"], tx);
        let left = s.buffers.id;
        s.buffers.current_mut().unwrap().edit.set_caret(3);
        s.send_tab("a", left, Target::Side(true), true, tx);
        let right = s.buffers.id;
        let check = |s: &State, plain: &str, draft: Option<&str>| {
            for p in s.panes() {
                assert_eq!(p.current().unwrap().edit.text, plain);
            }
            assert_eq!(s.edits.draft("a"), draft);
        };

        s.buffers.current_mut().unwrap().edit.set_caret(0);
        s.buffers.current_mut().unwrap().edit.insert("ab");
        s.typed();
        check(&s, "abbase\n", Some("abbase\r\n"));
        s.buffers.current_mut().unwrap().edit.undo();
        s.typed();
        check(&s, "base\n", None);
        s.use_pane(left);
        assert_eq!(s.buffers.current().unwrap().edit.focus, 3);

        s.buffers.current_mut().unwrap().edit.undo();
        s.typed();
        check(&s, "base\n", None);
        s.buffers.current_mut().unwrap().edit.redo();
        s.typed();
        check(&s, "abbase\n", Some("abbase\r\n"));
        s.close_here(&["a".to_owned()], tx);
        assert_eq!(s.buffers.id, right);
        s.buffers.current_mut().unwrap().edit.undo();
        s.typed();
        check(&s, "base\n", None);
        assert_eq!(fs::read_to_string(f.root.join("a")).unwrap(), "base\r\n");
    }

    #[test]
    fn tabs_go_from_side_to_side_and_between_windows() {
        let root = std::env::temp_dir().join(format!("beak-panes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(root.join(name), name).unwrap();
        }
        let tx = &mut Tx::default();
        let mut s = window("one", &root, &["a", "b", "c"], tx);
        let first = s.buffers.id;

        // Along the row, to a side of its own, and to one that has it already.
        s.send_tab("a", first, Target::In(first, Some(3)), false, tx);
        assert_eq!(names(&s.buffers), ["b", "c", "a"]);
        s.send_tab("c", first, Target::Side(false), false, tx);
        assert_eq!(names(&s.buffers), ["c"]);
        assert!(!s.right && names(s.beside.as_ref().unwrap()) == ["b", "a"]);
        let second = s.buffers.id;
        s.send_tab("a", first, Target::In(second, None), true, tx);
        assert_eq!(names(&s.buffers), ["c", "a"]);
        s.send_tab("a", second, Target::In(first, Some(0)), false, tx);
        assert_eq!(names(&s.buffers), ["b", "a"]);
        assert!(s.right);

        // What is typed shows on both sides.
        s.send_tab("a", first, Target::In(second, None), true, tx);
        s.buffers.current_mut().unwrap().edit.insert("new ");
        s.typed();
        let texts: Vec<_> = s.panes().flat_map(|p| &p.open).collect();
        let texts = texts.iter().filter(|b| b.path == "a");
        assert!(texts.map(|b| &b.edit.text).eq(["new a", "new a"]));

        // The other window gets the unsaved text, unless it has its own.
        let mut other = window("two", &root, &["b"], tx);
        let to = Target::Side(true);
        let dragged = s.dragged(second, "a");
        other.dropped(&dragged, to, tx);
        assert!(TAKEN.take().is_some());
        assert_eq!(names(&other.buffers), ["a"]);
        assert_eq!(other.edits.draft("a"), Some("new a"));
        other.dropped(&dragged, to, tx);
        assert!(TAKEN.take().is_none() && other.edits.ask.is_some());

        // This one gives it up on both sides, as the text is there now.
        s.let_go("a", tx);
        assert!(!s.has("a") && !s.edits.is_unsaved("a"));
        s.use_pane(first);

        // The last tab takes its side along.
        s.close_here(&["b".to_owned()], tx);
        assert!(s.beside.is_none() && names(&s.buffers) == ["c"]);
        fs::remove_dir_all(&root).unwrap();
    }
}
