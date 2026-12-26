//! Runs of changed lines, which can be staged, unstaged or discarded one by one.
use std::ops::Range;

use rune::{Cursor, El, Icon, Tx, col, icon, row};
use rune_kit::diff::{DiffRowMeta, FileDiff};

use crate::edit::Ask;
use crate::theme::{BG, FAINT, SEPARATOR, TEXT, hex};
use crate::work::Op;
use crate::{State, icons};

/// The lines, counted from 0, that stand in for each other in the old and the new text.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// The blocks of `file`, from top to bottom.
pub fn of(file: &FileDiff) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for hunk in &file.hunks {
        // The lines that come next. A side without any starts at the line before.
        let first = |start: u32, count: u32| start as usize - usize::from(count > 0);
        let mut old = first(hunk.old_start, hunk.old_count);
        let mut new = first(hunk.new_start, hunk.new_count);
        let mut open = false;
        for line in &hunk.lines {
            if line.old.is_some() && line.new.is_some() {
                (old, new, open) = (old + 1, new + 1, false);
                continue;
            }
            if !open {
                out.push(Block {
                    old: old..old,
                    new: new..new,
                });
                open = true;
            }
            let block = out.last_mut().expect("just made");
            if line.old.is_some() {
                old += 1;
                block.old.end = old;
            } else {
                new += 1;
                block.new.end = new;
            }
        }
    }
    out
}

/// `text` with its lines `at` replaced by the lines `from` of `other`.
pub fn swap(text: &str, at: Range<usize>, other: &str, from: Range<usize>) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let others: Vec<&str> = other.split_inclusive('\n').collect();
    let part = |lines: &[&str], r: Range<usize>| {
        lines[r.start.min(lines.len())..r.end.min(lines.len())].concat()
    };
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::new();
    for part in [
        part(&lines, 0..at.start),
        part(&others, from),
        part(&lines, at.end..lines.len()),
    ] {
        // What was the last line of a text may not be any more.
        if !part.is_empty() && !out.is_empty() && !out.ends_with('\n') {
            out += end;
        }
        out += &part;
    }
    out
}

impl State {
    /// The block that the line `meta` of the diff is in, if it can be staged by itself.
    fn block_at(&self, meta: DiffRowMeta) -> Option<(usize, &Block)> {
        let change = self.change(meta.file)?;
        // Until the files are read again, the blocks may be of a newer text than the change.
        if self.viewed_commit().is_some()
            || self.stale
            || !change.status.is_edit()
            || change.binary
            || (!change.staged && self.edits.is_unsaved(&change.path))
        {
            return None;
        }
        let at = self.block_of(meta)?;
        Some((at, &self.blocks[meta.file][at]))
    }

    /// Which block of its file the line `meta` of the diff is in.
    pub fn block_of(&self, meta: DiffRowMeta) -> Option<usize> {
        let blocks = self.blocks.get(meta.file)?;
        // Most of them lie apart, so either side finds it.
        let find = |line: Option<u32>, side: fn(&Block) -> &Range<usize>| {
            let line = line? as usize - 1;
            let at = blocks.partition_point(|b| side(b).end <= line);
            side(blocks.get(at)?).contains(&line).then_some(at)
        };
        find(meta.old_line, |b| &b.old).or_else(|| find(meta.new_line, |b| &b.new))
    }

    /// Every block with buttons: its file, and its place there.
    #[cfg(test)]
    pub fn blocks_shown(&self) -> Vec<(usize, usize)> {
        let rows = (0..self.diff.row_count()).filter_map(|i| self.diff.row_meta(i));
        let mut all: Vec<_> = rows
            .filter_map(|meta| Some((meta.file, self.block_at(meta)?.0)))
            .collect();
        all.dedup();
        all
    }

    /// Stages the block, or unstages it if it is staged.
    pub fn stage_block(&mut self, file: usize, at: usize) {
        let Some(c) = self.change(file) else {
            return;
        };
        let b = &self.blocks[file][at];
        let (from, to) = if c.staged {
            (&c.new, swap(&c.new, b.new.clone(), &c.old, b.old.clone()))
        } else {
            (&c.old, swap(&c.old, b.old.clone(), &c.new, b.new.clone()))
        };
        self.run(Op::Index {
            path: c.path.clone(),
            from: from.clone(),
            to,
            staged: c.staged,
        });
    }

    pub fn ask_to_discard_block(&mut self, file: usize, at: usize) {
        let Some(c) = self.change(file) else {
            return;
        };
        let b = &self.blocks[file][at];
        let op = Op::Rewrite {
            path: c.path.clone(),
            from: c.new.clone(),
            to: swap(&c.new, b.new.clone(), &c.old, b.old.clone()),
        };
        self.edits.ask = Some(Ask::Discard(op));
    }
}

/// Lets the pointer on any line of a block show its buttons, which are on the first.
pub fn hovered(s: &State, meta: DiffRowMeta, line: El) -> El {
    let Some((at, block)) = s.block_at(meta) else {
        return line;
    };
    let file = meta.file;
    let staged = s.change(file).is_some_and(|c| c.staged);
    let line = col()
        .w_full()
        .child(line)
        .hover_group_shared(format!("block-{file}-{at}"));
    let is = |line: Option<u32>, start| line.is_some_and(|n| n as usize == start + 1);
    let first = if block.old.is_empty() {
        is(meta.new_line, block.new.start)
    } else {
        is(meta.old_line, block.old.start)
    };
    if !first {
        return line;
    }
    let discard = (!staged).then(|| {
        button("Discard this block", &icons::UNDO)
            .on_press(move |s: &mut State, _: &mut Tx| s.ask_to_discard_block(file, at))
    });
    let (label, glyph) = if staged {
        ("Unstage this block", &icons::MINUS)
    } else {
        ("Stage this block", &icons::PLUS)
    };
    let stage =
        button(label, glyph).on_press(move |s: &mut State, _: &mut Tx| s.stage_block(file, at));
    let buttons = row()
        .key("buttons")
        .h(20.0)
        .px(2.0)
        .gap(2.0)
        .items_center()
        .radius(5.0)
        .fill(hex(BG))
        .border(1.0, hex(SEPARATOR))
        .group_opacity(0.0, 1.0)
        .children(discard)
        .child(stage);
    line.child(
        row()
            .key("block")
            .absolute(0.0, 0.0)
            .sticky_left(0.0)
            .w_full()
            .h(20.0)
            .pr(16.0)
            .justify_end()
            .child(buttons),
    )
}

fn button(label: &'static str, glyph: &'static Icon) -> El {
    row()
        .key(label)
        .w(22.0)
        .h(18.0)
        .center()
        .radius(4.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .label(label)
        .hover_group()
        .child(icon(glyph, 14.0).color(hex(FAINT)).group_color(hex(TEXT)))
}

#[cfg(test)]
mod tests {
    use rune_kit::diff::DiffOptions;

    use super::*;

    fn blocks(old: &str, new: &str) -> Vec<Block> {
        let path = || Some("a".to_owned());
        let options = DiffOptions::new().context(1);
        of(&FileDiff::between_with(path(), path(), old, new, options))
    }

    /// Stages each block of the change alone, and then all of them one after the other.
    fn stage(old: &str, new: &str) -> Vec<String> {
        let each = blocks(old, new).into_iter();
        let mut out: Vec<String> = each.map(|b| swap(old, b.old, new, b.new)).collect();
        let mut all = old.to_owned();
        while let Some(b) = blocks(&all, new).into_iter().next() {
            all = swap(&all, b.old, new, b.new);
        }
        assert_eq!(all, new);
        // And back.
        while let Some(b) = blocks(old, &all).into_iter().next() {
            all = swap(&all, b.new, old, b.old);
        }
        assert_eq!(all, old);
        out.sort();
        out
    }

    #[test]
    fn stages_one_block_and_leaves_the_others() {
        assert_eq!(
            stage("a\nb\nc\nd\ne\n", "a\nB\nc\ne\nf\n"),
            ["a\nB\nc\nd\ne\n", "a\nb\nc\nd\ne\nf\n", "a\nb\nc\ne\n"]
        );
        assert_eq!(stage("", "a\nb\n"), ["a\nb\n"]);
        assert_eq!(stage("b\n", "a\nb\n"), ["a\nb\n"]);
        assert_eq!(stage("a\nb\n", "b\n"), ["b\n"]);
    }

    #[test]
    fn keeps_line_breaks() {
        assert_eq!(stage("a\r\nb\r\n", "a\r\nc\r\nb\r\n"), ["a\r\nc\r\nb\r\n"]);
        assert_eq!(stage("a\nb", "x\na\nb\nc"), ["a\nb\nc", "x\na\nb"]);
    }
}
