//! Finding text in the lines that the diff shows.
use std::cell::{Ref, RefCell};
use std::ops::Range;

use repo::search::Matcher;
use rune::{TextHighlight, Tx};
use rune_kit::Kit;
use rune_kit::diff::{DiffState, LineRef, Side};

use crate::State;

/// Past this many, the rest are not looked for.
const LIMIT: usize = 10_000;

#[derive(Clone, Debug, PartialEq)]
struct Hit {
    file: usize,
    at: LineRef,
    range: Range<usize>,
}

#[derive(Default)]
pub struct DiffFind {
    pub matcher: Option<Matcher>,
    /// The match that was gone to last.
    current: Option<Hit>,
    /// The first row on screen when the search began.
    pub origin: usize,
    found: RefCell<Found>,
}

/// The matches in the order of the rows they are in.
#[derive(Default)]
struct Found {
    /// The revision of the diff that these are from.
    of: Option<u64>,
    hits: Vec<(usize, Hit)>,
}

impl DiffFind {
    pub fn set(&mut self, matcher: Option<Matcher>) {
        self.matcher = matcher;
        self.current = None;
        self.found.get_mut().of = None;
    }

    /// Looks again only if lines came or went: many things do that, such as opening a fold.
    fn hits(&self, diff: &DiffState) -> Ref<'_, [(usize, Hit)]> {
        if self.found.borrow().of != Some(diff.rev()) {
            let hits = match &self.matcher {
                Some(matcher) => find(diff, matcher),
                None => Vec::new(),
            };
            *self.found.borrow_mut() = Found {
                of: Some(diff.rev()),
                hits,
            };
        }
        Ref::map(self.found.borrow(), |f| &f.hits[..])
    }

    /// Which match was gone to last, and how many there are.
    pub fn count(&self, diff: &DiffState) -> (Option<usize>, usize) {
        let hits = self.hits(diff);
        let current = self.current.as_ref();
        let at = current.and_then(|c| hits.iter().position(|(_, h)| h == c));
        (at, hits.len())
    }

    pub fn highlights(
        &self,
        diff: &DiffState,
        file: usize,
        at: LineRef,
        k: &Kit,
    ) -> Vec<TextHighlight> {
        let (Some(matcher), Some(text)) = (&self.matcher, diff.line_text(file, at)) else {
            return Vec::new();
        };
        let current = self.current.as_ref();
        let current = current.filter(|c| c.file == file && c.at == at);
        let hits = matcher.find(text);
        hits.map(|hit| {
            let on = current.is_some_and(|c| c.range == hit);
            k.find_highlight(hit, on).radius(2.0).pad(0.0)
        })
        .collect()
    }
}

fn find(diff: &DiffState, matcher: &Matcher) -> Vec<(usize, Hit)> {
    let mut hits = Vec::new();
    for row in 0..diff.row_count() {
        let Some(meta) = diff.row_meta(row) else {
            continue;
        };
        let line = |side, line: Option<u32>| {
            let at = LineRef { side, line: line? };
            Some((at, diff.line_text(meta.file, at)?))
        };
        let old = line(Side::Old, meta.old_line);
        let new = line(Side::New, meta.new_line);
        // An unchanged line is there once, though a split diff shows it on both sides.
        let same = matches!((&old, &new), (Some((_, a)), Some((_, b))) if a == b);
        for (at, text) in old.filter(|_| !same).into_iter().chain(new) {
            hits.extend(matcher.find(text).map(|range| {
                let file = meta.file;
                (row, Hit { file, at, range })
            }));
        }
        if hits.len() >= LIMIT {
            hits.truncate(LIMIT);
            break;
        }
    }
    hits
}

impl State {
    /// Goes to the next match in the diff, or the previous one, going round at the ends.
    pub fn step_in_diff(&mut self, forward: bool, tx: &mut Tx) {
        let hits = self.diff_find.hits(&self.diff);
        let current = self.diff_find.current.as_ref();
        let current = current.and_then(|c| hits.iter().position(|(_, h)| h == c));
        let last = hits.len().checked_sub(1);
        let next = match current {
            Some(i) if forward => i + 1,
            Some(i) => i.checked_sub(1).or(last).unwrap_or(0),
            None => {
                let i = hits.partition_point(|(row, _)| *row < self.diff_find.origin);
                if forward {
                    i
                } else {
                    i.checked_sub(1).or(last).unwrap_or(0)
                }
            }
        };
        let hit = hits.get(next).or(hits.first()).cloned();
        drop(hits);
        let Some((row, hit)) = hit else {
            return;
        };
        // The first rows are below the header of their file and the find bar, and the last may be
        // cut off.
        let shown = self.diff.visible_rows();
        if row < shown.start + 5 || row + 2 >= shown.end {
            let above = (row.saturating_sub(3)..row).find_map(|r| {
                let meta = self.diff.row_meta(r).filter(|m| m.file == hit.file)?;
                let new = meta.new_line.map(|line| (Side::New, line));
                let (side, line) = new.or(meta.old_line.map(|line| (Side::Old, line)))?;
                Some(LineRef { side, line })
            });
            self.diff
                .scroll_to_line(hit.file, above.unwrap_or(hit.at), tx);
        }
        self.diff_find.current = Some(hit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_kit::diff::{DiffMode, FileDiff};

    #[test]
    fn finds_each_line_once_in_the_order_shown() {
        let old = "same ab\nold ab\nend\n";
        let new = "same ab\nnew ab ab\nend\n";
        let file = FileDiff::from_texts("a.txt", old, new);
        let mut diff = DiffState::default();
        diff.set_files(vec![file]);
        let query = repo::search::Query {
            text: "ab".into(),
            ..Default::default()
        };
        let mut finder = DiffFind::default();
        assert_eq!(finder.count(&diff), (None, 0));
        finder.set(query.matcher().ok());
        let sides = |finder: &DiffFind, diff: &DiffState| {
            let hits = finder.hits(diff);
            let hits = hits
                .iter()
                .map(|(_, h)| (h.at.side, h.at.line, h.range.start));
            hits.collect::<Vec<_>>()
        };
        let want = [
            (Side::New, 1, 5),
            (Side::Old, 2, 4),
            (Side::New, 2, 4),
            (Side::New, 2, 7),
        ];
        for mode in [DiffMode::Unified, DiffMode::Split] {
            diff.set_mode(mode);
            assert_eq!(sides(&finder, &diff), want);
        }
        diff.set_collapsed(0, true);
        assert_eq!(finder.count(&diff), (None, 0));
    }
}
