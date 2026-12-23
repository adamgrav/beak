//! Finding text in the open file.
use std::ops::Range;

use repo::search::Matcher;
use rune::{El, TextHighlight, Tx, row};
use rune_kit::{FindBar, FindBarStatusPlacement, Kit};

use crate::buffers::Buffers;
use crate::search::{Field, toggles};
use crate::{Screen, State};

#[derive(Default)]
pub struct Find {
    pub open: bool,
    field: Field,
    error: Option<String>,
    /// Where the caret was when the search began: typing more of a word starts from there again.
    origin: usize,
}

/// The matches to point out in the open file.
#[derive(Default)]
pub struct Marks {
    matcher: Option<Matcher>,
    hits: Vec<Range<usize>>,
}

impl Marks {
    pub fn update(&mut self, text: &str) {
        self.hits.clear();
        if let Some(matcher) = &self.matcher {
            self.hits.extend(matcher.find(text));
        }
    }

    /// The match that starts where the selection does.
    fn current(&self, selection: (usize, usize)) -> Option<usize> {
        let at = self.hits.binary_search_by_key(&selection.0, |h| h.start);
        at.ok().filter(|_| selection.0 < selection.1)
    }

    pub fn highlights(&self, selection: (usize, usize), k: &Kit) -> Vec<TextHighlight> {
        let current = self.current(selection);
        let hits = self.hits.iter().cloned().enumerate();
        hits.map(|(i, hit)| {
            let on = current == Some(i);
            k.find_highlight(hit, on).radius(2.0).pad(0.0)
        })
        .collect()
    }

    /// The match after `selection`, or before it, going round at the ends.
    fn next(&self, selection: (usize, usize), forward: bool) -> Option<Range<usize>> {
        let hits = &self.hits;
        let i = if forward {
            let i = hits.partition_point(|h| h.start < selection.1);
            if i == hits.len() { 0 } else { i }
        } else {
            let i = hits.partition_point(|h| h.end <= selection.0);
            i.checked_sub(1).or(hits.len().checked_sub(1))?
        };
        hits.get(i).cloned()
    }
}

impl Find {
    pub fn blur(&mut self) {
        self.field.edit.focused = false;
    }
}

impl Buffers {
    fn step(&mut self, forward: bool, tx: &mut Tx) {
        let Some(b) = self.open.get_mut(self.active) else {
            return;
        };
        if let Some(hit) = self.marks.next(b.edit.range(), forward) {
            b.edit.set_selection(hit.start, hit.end);
            b.reveal(hit, self.view.get(), tx);
        }
    }
}

impl State {
    /// The text selected in the open file, if it is part of one line.
    pub fn selected_text(&self) -> Option<String> {
        let selected = self.buffers.current()?.edit.selected();
        let ok = self.screen != Screen::Changes && !selected.is_empty() && !selected.contains('\n');
        ok.then(|| selected.to_owned())
    }

    /// Points out what the find bar asks for or, while searching all files, what that does.
    pub fn look(&mut self) {
        let field = if self.find.open {
            Some(&self.find.field)
        } else if self.screen == Screen::Search {
            Some(&self.search.field)
        } else {
            None
        };
        let matcher = field.and_then(Field::matcher).transpose();
        self.find.error = matcher.as_ref().err().cloned();
        self.buffers.marks.matcher = matcher.ok().flatten();
        self.buffers.mark();
    }

    pub fn open_find(&mut self, _: &mut Tx) {
        let selected = self.selected_text();
        let Some(b) = self
            .buffers
            .current()
            .filter(|_| self.screen != Screen::Changes)
        else {
            return;
        };
        self.find.origin = b.edit.range().0;
        self.find.open = true;
        self.buffers.blur();
        self.search.field.edit.focused = false;
        self.find.field.focus(selected);
        self.look();
    }

    /// Goes to the next match, or the previous one.
    pub fn find_next(&mut self, forward: bool, tx: &mut Tx) {
        if self.screen == Screen::Changes {
            return;
        }
        if !self.find.open {
            self.find.open = true;
            self.look();
        }
        self.buffers.step(forward, tx);
    }

    fn find_changed(&mut self, tx: &mut Tx) {
        self.look();
        let origin = self.find.origin;
        if let Some(b) = self.buffers.current_mut() {
            b.edit.set_caret(origin.min(b.edit.text.len()));
        }
        self.buffers.step(true, tx);
    }

    fn close_find(&mut self) {
        self.find.open = false;
        self.look();
        self.buffers.focus();
    }
}

/// The find bar, over the top right corner of the editor.
pub fn bar(s: &State, k: &Kit) -> Option<El> {
    let b = s.buffers.current().filter(|_| s.find.open)?;
    let marks = &s.buffers.marks;
    let mut bar = FindBar::new(&s.find.field.edit)
        .label("Find in file")
        .placeholder("Find")
        .width(Some(440.0))
        .show_search_icon(false)
        .status_placement(FindBarStatusPlacement::Beside)
        .option(toggles(
            &s.find.field,
            |s| &mut s.find.field,
            State::find_changed,
        ))
        .matches(marks.current(b.edit.range()), marks.hits.len())
        .on_edit(|s: &mut State| &mut s.find.field.edit)
        .on_change(State::find_changed)
        .on_step(|s: &mut State, forward, tx| s.find_next(forward, tx))
        .on_close(|s: &mut State, _: &mut Tx| s.close_find());
    if let Some(e) = &s.find.error {
        bar = bar.status_text(e.clone());
    }
    Some(
        row()
            .key("find")
            .pin(None, Some(8.0), Some(20.0), None)
            .child(bar.build(k)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_through_matches_and_around() {
        let query = repo::search::Query {
            text: "ab".into(),
            ..Default::default()
        };
        let mut marks = Marks {
            matcher: query.matcher().ok(),
            ..Default::default()
        };
        assert_eq!(marks.next((0, 0), true), None);
        assert_eq!(marks.next((0, 0), false), None);
        marks.update("ab ab ab");
        assert_eq!(marks.next((0, 0), true), Some(0..2));
        assert_eq!(marks.next((0, 2), true), Some(3..5));
        assert_eq!(marks.next((6, 8), true), Some(0..2));
        assert_eq!(marks.next((3, 5), false), Some(0..2));
        assert_eq!(marks.next((0, 2), false), Some(6..8));
        assert_eq!(marks.current((3, 5)), Some(1));
        assert_eq!(marks.current((3, 3)), None);
    }
}
