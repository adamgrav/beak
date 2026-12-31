//! Marks beside the lines of an open file that differ from what is staged, or else committed. A
//! click on one shows what was there before.
use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cursor, El, TextEdit, Tx, col, icon, rich, row, text};
use rune_kit::diff::{DiffOptions, FileDiff};
use rune_kit::syntax::Highlighter;
use rune_kit::{Button, ButtonVariant, GutterEvent, GutterLineFill, GutterPhase, Kit};

use crate::blocks::{self, Block};
use crate::buffers::{As, Buffer};
use crate::table::{difference, difference_inside};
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
    found: RefCell<Found>,
}

#[derive(Default)]
struct Found {
    blocks: Rc<Vec<Block>>,
    /// The revision and exact common ends of the text they are for.
    rev: Option<(u64, u64)>,
    bounds: Bounds,
}

#[derive(Default, Clone, Copy)]
struct Bounds {
    head: usize,
    tail: usize,
    size: usize,
}

impl Since {
    fn set(&mut self, base: Option<&str>) {
        if let (Some(t), Some(previous)) = (base, self.base.as_deref())
            && same_base(t, previous)
        {
            return;
        }
        match base {
            Some(t) => {
                let out = self.base.get_or_insert_with(String::new);
                if t.contains('\r') {
                    out.clear();
                    out.reserve(t.len());
                    let mut rest = t;
                    while let Some((line, next)) = rest.split_once("\r\n") {
                        out.push_str(line);
                        out.push('\n');
                        rest = next;
                    }
                    out.push_str(rest);
                } else {
                    t.clone_into(out);
                }
            }
            None if self.base.is_none() => return,
            None => self.base = None,
        }
        self.found.take();
    }

    pub fn again(&self) -> Since {
        Since {
            base: self.base.clone(),
            found: RefCell::default(),
        }
    }

    fn blocks(&self, edit: &TextEdit) -> Rc<Vec<Block>> {
        let Some(base) = &self.base else {
            return Rc::default();
        };
        let text = edit.text.as_str();
        // Each Buffer owns one TextEdit. All content changes use Rune's
        // edit APIs and a newly opened model gets its own identity.
        let model = edit.model_id();
        let rev = edit.content_revision();
        let mut found = self.found.borrow_mut();
        if found.rev == Some((model, rev)) && found.bounds.size == text.len() {
            return found.blocks.clone();
        }
        let mut bounds = Bounds::default();
        let mut chained = false;
        if let Some((id, rev_at)) = found.rev
            && id == model
        {
            bounds = found.bounds;
            let last = edit.last_edit();
            let previous = edit.prev_edit();
            chained = (match (previous, last) {
                (Some(p), Some(l))
                    if p.prev_rev == rev_at && p.new_rev == l.prev_rev && l.new_rev == rev =>
                {
                    follow(&mut bounds, p.at, p.removed, p.inserted)
                        && follow(&mut bounds, l.at, l.removed, l.inserted)
                }
                (_, Some(l)) if l.prev_rev == rev_at && l.new_rev == rev => {
                    follow(&mut bounds, l.at, l.removed, l.inserted)
                }
                _ => false,
            }) && bounds.size == text.len();
        }
        let (head, tail) = if chained {
            (bounds.head, bounds.tail)
        } else {
            (0, 0)
        };
        let (blocks, (head, tail)) = between_within(base, text, head, tail, Some(edit));
        found.blocks = Rc::new(blocks);
        found.rev = Some((model, rev));
        found.bounds = Bounds {
            head,
            tail,
            size: text.len(),
        };
        found.blocks.clone()
    }
}

/// Follows one single-range edit, narrowing the known equal ends.
fn follow(bounds: &mut Bounds, at: u32, removed: u32, inserted: u32) -> bool {
    let (at, removed, inserted) = (at as usize, removed as usize, inserted as usize);
    let Some(end) = at.checked_add(removed) else {
        return false;
    };
    if end > bounds.size {
        return false;
    }
    let Some(size) = bounds
        .size
        .checked_sub(removed)
        .and_then(|s| s.checked_add(inserted))
    else {
        return false;
    };
    bounds.head = bounds.head.min(at);
    bounds.tail = bounds.tail.min(bounds.size - end);
    bounds.size = size;
    true
}

/// Compare with the already-normalized base without copying the file.
fn same_base(mut raw: &str, mut plain: &str) -> bool {
    if raw.len() == plain.len() {
        return raw == plain && !raw.contains("\r\n");
    }
    while let Some((line, next)) = raw.split_once("\r\n") {
        let Some(rest) = plain.strip_prefix(line).and_then(|s| s.strip_prefix('\n')) else {
            return false;
        };
        raw = next;
        plain = rest;
    }
    raw == plain
}

/// The blocks that differ between two texts.
#[cfg(test)]
fn between(old: &str, new: &str) -> Vec<Block> {
    between_within(old, new, 0, 0, None).0
}

/// The blocks and exact common ends, knowing at least `head` and `tail` bytes match at each end.
fn between_within(
    old: &str,
    new: &str,
    head: usize,
    tail: usize,
    edit: Option<&TextEdit>,
) -> (Vec<Block>, (usize, usize)) {
    let (range, with) = difference_inside(old, new, head, tail);
    let start = range.start;
    let old_end = range.end;
    let new_end = start + with.len();
    if old_end == start && new_end == start {
        return (Vec::new(), (old.len(), old.len()));
    }
    let line = old[..start].rfind('\n').map_or(0, |i| i + 1);
    let end = |text: &str, at: usize| text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
    let (a, b) = (end(old, old_end), end(new, new_end));
    let above = match edit {
        Some(edit) => edit.line_of_byte(line),
        None => old.as_bytes()[..line]
            .iter()
            .filter(|&&b| b == b'\n')
            .count(),
    };
    let mut blocks = changed_lines(&old[line..a], &new[line..b]);
    for r in blocks.iter_mut().flat_map(|b| [&mut b.old, &mut b.new]) {
        *r = r.start + above..r.end + above;
    }
    (blocks, (start, old.len() - old_end))
}

/// Inserting a large paste into one line leaves a single changed block
/// unless that original line could still match. Use Rune for any ambiguity.
fn changed_lines(old: &str, new: &str) -> Vec<Block> {
    let line = old.strip_suffix('\n').unwrap_or(old);
    if !line.contains('\n')
        && !line.ends_with('\r')
        && (old.is_empty() || (!line.is_empty() && !new.contains(line)))
    {
        if new.is_empty() && old.is_empty() || old.contains('\0') || new.contains('\0') {
            return Vec::new();
        }
        let count =
            new.matches('\n').count() + usize::from(!new.is_empty() && !new.ends_with('\n'));
        return vec![Block {
            old: 0..usize::from(!old.is_empty()),
            new: 0..count,
        }];
    }
    full_comparison(old, new)
}

fn full_comparison(old: &str, new: &str) -> Vec<Block> {
    blocks::of(&FileDiff::between_with(
        Some(String::new()),
        Some(String::new()),
        old,
        new,
        DiffOptions::new().context(0),
    ))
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
    let blocks = b.since.blocks(&b.edit);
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
            b.since.set(base);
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
        let blocks = b.since.blocks(&b.edit);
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
        let blocks = b.since.blocks(&b.edit);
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
        let blocks = b.since.blocks(&b.edit);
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

/// What was there before the block that was clicked, right below it in the current pane.
pub fn peek(s: &State, b: &Buffer, [width, height]: [f32; 2], k: &Kit) -> Option<El> {
    let line = s.peek.as_ref().filter(|p| p.path == b.path)?.line;
    let blocks = b.since.blocks(&b.edit);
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
    // Give up the margins before truncating the title. Revert and Close
    // must stay reachable even when the editor is split in a small window.
    let inset = (width - 220.0).clamp(0.0, 88.0);
    let left = (inset * (64.0 / 88.0)).round();
    let compact = width < 220.0;
    let bar = row()
        .key("bar")
        .w_full()
        .h(36.0)
        .pl(if compact { 6.0 } else { 12.0 })
        .pr(6.0)
        .gap(if compact { 4.0 } else { 8.0 })
        .items_center()
        .child(
            text(title.clone())
                .label(title)
                .font(k.ty.ui)
                .color(hex(MUTED))
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
        .child(row().grow(1.0))
        .children(b.locked.is_none().then(|| {
            Button::new("Revert")
                .variant(ButtonVariant::Neutral)
                .on_press(move |s: &mut State, tx: &mut Tx| s.revert(line, tx))
                .build(k)
                .shrink_by(0.0)
        }))
        .child(
            row()
                .key("close")
                .shrink_by(0.0)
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
    let shown =
        (old.len().min(MOST) as f32 * settings::line_h() + 12.0).min((height - 48.0).max(0.0));
    let lines = (!old.is_empty()).then(|| {
        col().key("old").w_full().h(shown).scroll_xy().child(
            row()
                .py(6.0)
                .px(12.0)
                .min_w(0.0)
                .fill(hex(DELETED).alpha(0.12))
                .child(rich(code, spans).font(font).color(hex(TEXT))),
        )
    });
    let high = 36.0 + if old.is_empty() { 0.0 } else { shown };
    let below = marked(block).end as f32 * settings::line_h() - b.scroll.get();
    // Below the block if there is room for it, or else at the bottom.
    let top = below.min(height - high - 12.0).max(0.0);
    Some(
        col()
            .key("peek")
            .pin(Some(left), Some(top + 4.0), Some(inset - left), None)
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
    fn an_empty_buffer_shows_deletions_even_on_its_first_frame() {
        let mut since = Since::default();
        since.set(Some("one\ntwo\n"));
        let blocks = since.blocks(&TextEdit::new(""));
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].new.is_empty());
        assert_eq!(blocks[0].old, 0..2);
        assert_eq!(marked(&blocks[0]), 0..1);
    }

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

    #[test]
    fn one_original_line_matches_the_full_diff_after_pasting() {
        let cases = [
            "", "prefix", "é", "é\r", "é\r\n", "a", "a\n", "\n", "\r", "\r\n", "a\nb", "\0", "b\0b",
        ];
        for old in cases {
            for a in cases {
                for b in cases {
                    let new = format!("{a}{b}");
                    assert_eq!(
                        changed_lines(old, &new),
                        full_comparison(old, &new),
                        "{old:?} -> {new:?}"
                    );
                }
            }
        }
        let new = format!(
            "lead\none {}more original line\ntrailing\n",
            "😀e\u{301}  line.\n".repeat(90000)
        );
        assert_eq!(
            between("lead\none original line\ntrailing\n", &new),
            [Block {
                old: 1..2,
                new: 1..90002
            }]
        );
    }

    #[test]
    fn reuses_blocks_for_an_unchanged_revision_and_recomputes_an_edit() {
        let mut since = Since::default();
        since.set(Some("one\n"));
        let mut edit = TextEdit::new("one\n");
        let first = since.blocks(&edit);
        assert!(first.is_empty());
        assert!(Rc::ptr_eq(&first, &since.blocks(&edit)));
        edit.set_selection(0, 3);
        edit.insert("two");
        let changed = since.blocks(&edit);
        assert_eq!(changed.len(), 1);
        assert!(!Rc::ptr_eq(&first, &changed));
    }

    #[test]
    fn normalizes_base_line_endings_without_replacing_equal_base() {
        for raw in ["a\r\nb\n", "a\r\r\n", "\r\n", "x\n\r", "x", ""] {
            let plain = raw.replace("\r\n", "\n");
            assert!(same_base(raw, &plain));
            assert!(!same_base(raw, &(plain + "x")));
        }
        let mut since = Since::default();
        since.set(Some("one\n"));
        let edit = TextEdit::new("one\n");
        assert!(since.blocks(&edit).is_empty());
        let at = since.base.as_ref().unwrap().as_ptr();
        since.set(Some("one\r\n"));
        assert_eq!(since.base.as_deref(), Some("one\n"));
        assert_eq!(since.base.as_ref().unwrap().as_ptr(), at);
        assert!(since.blocks(&edit).is_empty());
        since.set(Some("two\r\n"));
        assert_eq!(since.base.as_deref(), Some("two\n"));
        assert_eq!(since.blocks(&edit).len(), 1);
        since.set(None);
        assert!(since.base.is_none());
    }

    #[test]
    fn identical_lines_prefer_the_longest_prefix_even_with_a_known_tail() {
        let base = "same\nsame\nsame\n";
        let mut edit = TextEdit::new(base);
        let mut since = Since::default();
        since.set(Some(base));
        assert!(since.blocks(&edit).is_empty());
        edit.set_caret(0);
        edit.insert("same\n");
        assert_eq!(since.blocks(&edit).as_slice(), between(base, &edit.text));
        edit.undo();
        edit.set_selection(0, 5);
        edit.insert("");
        assert_eq!(since.blocks(&edit).as_slice(), between(base, &edit.text));
    }

    #[test]
    fn a_replacement_editor_can_start_at_the_same_revision_and_size() {
        let mut since = Since::default();
        since.set(Some("one\n"));
        assert!(since.blocks(&TextEdit::new("one\n")).is_empty());
        assert_eq!(since.blocks(&TextEdit::new("two\n")).len(), 1);
    }

    #[test]
    fn incremental_marks_match_fresh_ones_after_mixed_edits() {
        let base = "café\né\na\na\n漢\na\n".repeat(4);
        let mut edit = TextEdit::new(&base);
        let mut since = Since::default();
        since.set(Some(&base));
        let mut seed = 41_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as usize
        };
        let inserts = ["", "café", "a\n", "\n", "漢", "a\na\n", "🙋"];
        for i in 0..1500 {
            for _ in 0..=next() % 3 {
                match next() % 9 {
                    0 => {
                        edit.undo();
                    }
                    1 => {
                        edit.redo();
                    }
                    _ => {
                        let positions = edit
                            .text
                            .char_indices()
                            .map(|(i, _)| i)
                            .chain([edit.text.len()])
                            .collect::<Vec<_>>();
                        let at = next() % positions.len();
                        let end = (at + next() % 4).min(positions.len() - 1);
                        edit.set_selection(positions[at], positions[end]);
                        edit.insert(inserts[next() % inserts.len()]);
                    }
                }
            }
            assert_eq!(
                since.blocks(&edit).as_slice(),
                between(&base, &edit.text),
                "iteration {i}"
            );
        }
    }

    #[test]
    fn bounded_marks_match_full_comparison_across_near_top_edits_and_undo() {
        use std::fmt::Write;
        let mut base = String::with_capacity(1_500_000);
        for i in 0..100_000 {
            writeln!(base, "line {i} café value_{i} = compute({i});").unwrap();
        }
        let mut since = Since::default();
        since.set(Some(&base));
        let mut edit = TextEdit::new(base.as_str());
        let check = |since: &Since, edit: &TextEdit| {
            let want = between(&base, &edit.text);
            assert_eq!(since.blocks(edit).as_slice(), want.as_slice());
        };
        check(&since, &edit);
        let at = base.find("line 5 ").unwrap() + 5;
        edit.set_caret(at);
        edit.insert("typed é");
        check(&since, &edit);
        let from = base.find("line 2 ").unwrap();
        let to = base.find("line 8 ").unwrap() + "typed é".len();
        edit.set_selection(from, to);
        edit.insert("dragged\nover\nlines\né");
        check(&since, &edit);
        edit.undo();
        check(&since, &edit);
        edit.redo();
        check(&since, &edit);
        edit.undo();
        edit.undo();
        check(&since, &edit);
        assert_eq!(edit.text, base);
    }
}
