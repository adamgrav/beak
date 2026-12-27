//! Marks beside the lines of an open file that differ from what is staged, or else committed. A
//! click on one shows what was there before.
use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cursor, El, ScrollSpec, Tx, col, icon, rich, row, text};
use rune_kit::diff::{DiffOptions, FileDiff};
use rune_kit::syntax::Highlighter;
use rune_kit::{Button, ButtonVariant, GutterEvent, GutterLineFill, GutterPhase, Kit};

use crate::blocks::{self, Block};
use crate::buffers::{As, Buffer};
use crate::table::difference;
use crate::theme::{self, ADDED, DELETED, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{State, icons, lang, panes, settings};

/// How many of the old lines show without scrolling.
const MOST: usize = 12;

/// What an open file is compared with, and how it differs.
#[derive(Default)]
pub struct Since {
    /// None if there is nothing to compare with.
    base: Option<String>,
    /// For the text it was worked out for.
    found: RefCell<(String, Rc<Vec<Block>>)>,
}

impl Since {
    fn set(&mut self, base: Option<String>) {
        if self.base != base {
            self.base = base;
            self.found.take();
        }
    }

    pub fn again(&self) -> Since {
        Since {
            base: self.base.clone(),
            found: RefCell::default(),
        }
    }

    fn blocks(&self, text: &str) -> Rc<Vec<Block>> {
        let Some(base) = &self.base else {
            return Rc::default();
        };
        let mut found = self.found.borrow_mut();
        if found.0 != text {
            *found = (text.to_owned(), Rc::new(between(base, text)));
        }
        found.1.clone()
    }
}

/// The blocks that differ between two texts.
fn between(old: &str, new: &str) -> Vec<Block> {
    // Most of a file is the same at both ends, which is quicker to tell than to compare.
    let (range, with) = difference(old, new);
    let start = old[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let end = |text: &str, at: usize| text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
    let (a, b) = (end(old, range.end), end(new, range.start + with.len()));
    if old == new {
        return Vec::new();
    }
    let options = DiffOptions::new().context(0);
    let diff = FileDiff::between_with(
        Some(String::new()),
        Some(String::new()),
        &old[start..a],
        &new[start..b],
        options,
    );
    let above = old[..start].matches('\n').count();
    let mut blocks = blocks::of(&diff);
    for r in blocks.iter_mut().flat_map(|b| [&mut b.old, &mut b.new]) {
        *r = r.start + above..r.end + above;
    }
    blocks
}

/// The line that a block is marked at: the one above, where lines are gone.
fn marked(b: &Block) -> std::ops::Range<usize> {
    if b.new.is_empty() {
        let line = b.new.start.saturating_sub(1);
        line..line + 1
    } else {
        b.new.clone()
    }
}

pub fn fills(b: &Buffer) -> Vec<GutterLineFill> {
    let blocks = b.since.blocks(&b.edit.text);
    let fill = |b: &Block| {
        let at = marked(b);
        let fill = GutterLineFill::new(at.start, at.end - 1);
        if b.new.is_empty() {
            fill.dot(hex(DELETED))
        } else {
            let color = if b.old.is_empty() { ADDED } else { MODIFIED };
            fill.left_bar(3.0, hex(color))
        }
    };
    blocks.iter().map(fill).collect()
}

/// The block whose old text shows: that of the file at `path` marked at `line`.
#[derive(Clone, PartialEq)]
pub struct Peek {
    path: String,
    line: usize,
}

impl State {
    /// Notes what the open files are to be compared with.
    pub fn compare_open(&mut self) {
        for b in panes::all(&mut self.buffers, &mut self.beside) {
            let mut changes = self.snapshot.changes.iter();
            let base = match changes.find(|c| !c.staged && c.path == b.path) {
                Some(c) if c.status.is_edit() && !c.binary => Some(&*c.old),
                Some(_) => None,
                None if self.edits.git && self.paths.binary_search(&b.path).is_ok() => {
                    self.edits.disk(&b.path)
                }
                None => None,
            };
            b.since.set(base.map(|t| t.replace("\r\n", "\n")));
        }
    }

    /// A press on the numbers beside the open file. Says whether it was on a mark.
    pub fn press_mark(&mut self, ev: GutterEvent) -> bool {
        let Some(b) = self
            .buffers
            .current()
            .filter(|_| ev.phase == GutterPhase::Down)
        else {
            return false;
        };
        let blocks = b.since.blocks(&b.edit.text);
        let Some(block) = blocks.iter().find(|b| marked(b).contains(&ev.line)) else {
            self.peek = None;
            return false;
        };
        let peek = Some(Peek {
            path: b.path.clone(),
            line: marked(block).start,
        });
        self.peek = if self.peek == peek { None } else { peek };
        true
    }

    /// Goes to the next or previous change in the open file, and shows what was there.
    pub fn step_change(&mut self, forward: bool, tx: &mut Tx) {
        if self.in_diff() {
            self.step_in_changes(forward, tx);
            return;
        }
        if self.step_conflict(forward, tx) {
            return;
        }
        let view = self.buffers.view.get();
        let Some(b) = self.buffers.current_mut().filter(|b| b.shown == As::Source) else {
            return;
        };
        let blocks = b.since.blocks(&b.edit.text);
        let caret = b.edit.text[..b.edit.focus].matches('\n').count();
        let mut starts = blocks.iter().map(|b| marked(b).start);
        let next = if forward {
            starts.clone().find(|l| *l > caret).or(starts.next())
        } else {
            let last = starts.clone().next_back();
            starts.rfind(|l| *l < caret).or(last)
        };
        let Some(line) = next else {
            return;
        };
        let at = b.line(line as u32 + 1).start;
        b.edit.set_caret(at);
        b.edit.focused = true;
        b.reveal(at..at, view, tx);
        self.peek = Some(Peek {
            path: b.path.clone(),
            line,
        });
    }

    /// Puts back what was there before the block marked at `line`, which can be undone.
    fn revert(&mut self, line: usize, tx: &mut Tx) {
        self.peek = None;
        let Some(b) = self.buffers.current_mut().filter(|b| b.locked.is_none()) else {
            return;
        };
        let blocks = b.since.blocks(&b.edit.text);
        let block = blocks.iter().find(|b| marked(b).start == line);
        let (Some(block), Some(base)) = (block, &b.since.base) else {
            return;
        };
        let text = &b.edit.text;
        let new = blocks::swap(text, block.new.clone(), base, block.old.clone());
        let (range, with) = difference(text, &new);
        b.edit.set_selection(range.start, range.end);
        b.edit.insert(with);
        self.typed();
        self.focus_editor(tx);
    }
}

/// What was there before the block that was clicked, right below it in a file that is as high as
/// `height`.
pub fn peek(s: &State, b: &Buffer, height: f32, k: &Kit) -> Option<El> {
    let line = s.peek.as_ref().filter(|p| p.path == b.path)?.line;
    let blocks = b.since.blocks(&b.edit.text);
    let block = blocks.iter().find(|b| marked(b).start == line)?;
    let old: Vec<&str> = b.since.base.as_ref()?.lines().collect();
    let old = old.get(block.old.clone()).unwrap_or_default();
    let title = match (block.old.len(), block.new.len()) {
        (0, 1) => "Added line".to_owned(),
        (0, n) => format!("{n} added lines"),
        (1, 0) => "Deleted line".to_owned(),
        (n, 0) => format!("{n} deleted lines"),
        _ => "Before".to_owned(),
    };
    let font = theme::code_font(k);
    let lang = lang::of(&b.path, &b.edit.text);
    let code = old.join("\n");
    let colors = Highlighter::builtin().highlight(lang, &code);
    let spans = theme::syntax(k).spans(&colors, 0);
    let bar = row()
        .key("bar")
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .items_center()
        .child(text(title).font(k.ty.ui).color(hex(MUTED)))
        .child(row().grow(1.0))
        .children(b.locked.is_none().then(|| {
            Button::new("Revert")
                .variant(ButtonVariant::Neutral)
                .on_press(move |s: &mut State, tx: &mut Tx| s.revert(line, tx))
                .build(k)
        }))
        .child(
            row()
                .key("close")
                .w(24.0)
                .h(24.0)
                .center()
                .radius(5.0)
                .hover(hex(SEPARATOR))
                .cursor(Cursor::Pointer)
                .label("Close")
                .on_press(|s: &mut State, _: &mut Tx| s.peek = None)
                .child(icon(&icons::CLOSE, 16.0).color(hex(MUTED))),
        );
    let shown = old.len().min(MOST) as f32 * settings::line_h();
    let lines = (!old.is_empty()).then(|| {
        col()
            .key("old")
            .w_full()
            .h(shown + 12.0)
            .scroll(ScrollSpec::default())
            .child(
                row()
                    .py(6.0)
                    .px(12.0)
                    .min_w(0.0)
                    .fill(hex(DELETED).alpha(0.12))
                    .child(rich(code, spans).font(font).color(hex(TEXT))),
            )
    });
    let high = 36.0 + if old.is_empty() { 0.0 } else { shown + 12.0 };
    let below = marked(block).end as f32 * settings::line_h() - b.scroll.get();
    // Below the block if there is room for it, or else at the bottom.
    let top = below.min(height - high - 12.0).max(0.0);
    Some(
        col()
            .key("peek")
            .pin(Some(64.0), Some(top + 4.0), Some(24.0), None)
            .max_w(820.0)
            .radius(8.0)
            .clip_rounded(8.0)
            .fill(hex(PANEL))
            .border(1.0, hex(SEPARATOR))
            .role("dialog")
            .label("What was there before")
            .child(bar)
            .children(lines),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_differs_at_its_own_lines() {
        let old: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 20\n", "changed\n");
        let new = new
            .replace("line 30\n", "")
            .replace("line 40\n", "line 40\nmore\n");
        let got = between(&old, &new);
        let at = |b: &Block| (b.old.clone(), b.new.clone());
        let got: Vec<_> = got.iter().map(at).collect();
        assert_eq!(got, [(20..21, 20..21), (30..31, 30..30), (41..41, 40..41)]);
        assert!(between(&old, &old).is_empty());
        assert_eq!(between("a", "a\nb").len(), 1);
        for (old, new) in [("", "a\n"), ("a\n", ""), ("é\n", "è\n")] {
            assert_eq!(between(old, new).len(), 1, "{old:?} {new:?}");
        }
    }
}
