//! Finding text in the open file.
use std::ops::Range;

use repo::search::Matcher;
use rune::{Color, Cursor, El, Key, TextEdit, TextHighlight, Tx, col, icon, row};
use rune_kit::{FindBar, FindBarAppearance, FindBarStatusPlacement, Kit, TextInput};

use crate::buffers::{As, Buffers};
use crate::replace::button;
use crate::search::{Field, toggles};
use crate::theme::{MUTED, SEPARATOR, hex};
use crate::{Screen, State, icons, live};

#[derive(Default)]
pub struct Find {
    pub open: bool,
    field: Field,
    /// The bar also has a field for the text to replace matches with.
    replacing: bool,
    with: TextEdit,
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
        let found = self.found(selection);
        found
            .map(|(hit, on)| k.find_highlight(hit, on).radius(2.0).pad(0.0))
            .collect()
    }

    /// The matches, and whether each is the selected one.
    pub fn found(&self, selection: (usize, usize)) -> impl Iterator<Item = (Range<usize>, bool)> {
        let current = self.current(selection);
        let hits = self.hits.iter().cloned().enumerate();
        hits.map(move |(i, hit)| (hit, current == Some(i)))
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
        self.with.focused = false;
    }
}

impl Buffers {
    fn step(&mut self, forward: bool, tx: &mut Tx) {
        let Some(b) = self.open.get_mut(self.active) else {
            return;
        };
        if let Some(hit) = self.marks.next(b.edit.range(), forward) {
            b.edit.set_selection(hit.start, hit.end);
            match (b.shown, self.marks.current(b.edit.range())) {
                (As::Source, _) => b.reveal(hit, self.view.get(), tx),
                (As::Page, Some(i)) => live::reveal(b.id, i, tx),
                (_, None) => {}
            }
        }
    }
}

impl State {
    /// The text selected in the open file, if it is part of one line.
    pub fn selected_text(&self) -> Option<String> {
        let selected = self.buffers.current()?.edit.selected();
        let ok = !self.in_diff() && !selected.is_empty() && !selected.contains('\n');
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
        let matcher = matcher.ok().flatten();
        if self.in_diff() {
            self.diff_find.set(matcher);
            return;
        }
        self.diff_find.set(None);
        self.buffers.marks.matcher = matcher;
        self.buffers.mark();
    }

    pub fn open_find(&mut self, tx: &mut Tx) {
        let selected = if self.in_diff() {
            self.diff_find.origin = self.diff.visible_rows().start;
            let selected = tx.text_selection().map(|s| s.text.clone());
            selected.filter(|s| !s.is_empty() && !s.contains('\n'))
        } else {
            let Some(b) = self.buffers.current() else {
                return;
            };
            self.find.origin = b.edit.range().0;
            self.selected_text()
        };
        self.find.open = true;
        self.buffers.blur();
        self.search.blur();
        self.find.field.focus(selected);
        self.look();
    }

    pub fn open_replace(&mut self, tx: &mut Tx) {
        self.find.replacing |= !self.in_diff();
        self.open_find(tx);
    }

    /// The open file, unless it can't be edited: then says so.
    fn replaceable(&mut self) -> bool {
        let Some(b) = self.buffers.current() else {
            return false;
        };
        if let Some(why) = b.locked {
            self.edits.refuse(&b.path, why);
        }
        b.locked.is_none()
    }

    /// Replaces the match that is selected and goes to the next. With none selected, only goes.
    fn replace_one(&mut self, tx: &mut Tx) {
        if !self.replaceable() {
            return;
        }
        let with = &self.find.with.text;
        let marks = &self.buffers.marks;
        if let (Some(b), Some(matcher)) = (
            self.buffers.open.get_mut(self.buffers.active),
            &marks.matcher,
        ) && marks.current(b.edit.range()).is_some()
        {
            let with = matcher.replacement(with);
            let at = b.edit.range().0;
            let new = matcher.replacements(&b.edit.text, &with);
            let new = new.into_iter().find(|(m, _)| m.start == at);
            if let Some((_, new)) = new {
                b.edit.insert(&new);
                self.find.origin = b.edit.range().1;
                self.typed();
            }
        }
        self.buffers.step(true, tx);
    }

    /// Replaces every match in the open file, which takes one undo to take back.
    fn replace_all(&mut self) {
        if !self.replaceable() {
            return;
        }
        let with = &self.find.with.text;
        let marks = &self.buffers.marks;
        if let (Some(b), Some(matcher)) = (
            self.buffers.open.get_mut(self.buffers.active),
            &marks.matcher,
        ) {
            let with = matcher.replacement(with);
            let (new, _) = matcher.replace_plain(&b.edit.text, &with, None);
            b.set_plain(&new);
            self.typed();
        }
    }

    /// Goes to the next match, or the previous one.
    pub fn find_next(&mut self, forward: bool, tx: &mut Tx) {
        if !self.find.open {
            self.diff_find.origin = self.diff.visible_rows().start;
            self.find.open = true;
            self.look();
        }
        if self.in_diff() {
            self.step_in_diff(forward, tx);
            return;
        }
        self.buffers.step(forward, tx);
    }

    fn find_changed(&mut self, tx: &mut Tx) {
        self.look();
        if self.in_diff() {
            self.step_in_diff(true, tx);
            return;
        }
        let origin = self.find.origin;
        if let Some(b) = self.buffers.current_mut() {
            b.edit.set_caret(origin.min(b.edit.text.len()));
        }
        self.buffers.step(true, tx);
    }

    fn close_find(&mut self, tx: &mut Tx) {
        self.find.open = false;
        self.find.blur();
        self.look();
        self.focus_editor(tx);
    }
}

/// A side of the editor that is less wide has room for the field and the buttons that matter most.
const NARROW: f32 = 320.0;

/// The find bar, over the top right corner of an editor or diff that is `width` wide.
pub fn bar(s: &State, width: f32, k: &Kit) -> Option<El> {
    if !s.find.open {
        return None;
    }
    let narrow = width < NARROW;
    let in_diff = s.in_diff();
    let (current, count) = if in_diff {
        s.diff_find.count(&s.diff)
    } else {
        let marks = &s.buffers.marks;
        let selection = s.buffers.current()?.edit.range();
        (marks.current(selection), marks.hits.len())
    };
    let mut bar = FindBar::new(&s.find.field.edit)
        .label("Find in file")
        .placeholder("Find")
        .width(None)
        .show_search_icon(false)
        .status_placement(FindBarStatusPlacement::Beside)
        .on_edit(|s: &mut State| &mut s.find.field.edit)
        .on_change(State::find_changed)
        .on_step(|s: &mut State, forward, tx| s.find_next(forward, tx))
        .on_close(|s: &mut State, tx: &mut Tx| s.close_find(tx))
        // Straight to the other field, past the buttons.
        .on_key(move |s: &mut State, ev, _: &mut Tx| {
            let other = ev.key == Key::Tab && !ev.mods.shift && s.find.replacing && !in_diff;
            if other {
                s.find.field.edit.focused = false;
                let with = &mut s.find.with;
                with.set_selection(0, with.text.len());
                with.focused = true;
            }
            other
        })
        .appearance(FindBarAppearance::Inline);
    if !narrow {
        let field = &s.find.field;
        bar = bar
            .option(toggles(field, |s| &mut s.find.field, State::find_changed))
            .matches(current, count);
        if let Some(e) = &s.find.error {
            bar = bar.status_text(e.clone());
        }
    }
    // The card is ours, to hold the other field as well.
    let bar = bar
        .build(k)
        .fill(Color::TRANSPARENT)
        .px(0.0)
        .py(0.0)
        .border_sides([0.0; 4], Color::TRANSPARENT);
    let replacing = s.find.replacing && !in_diff;
    // Clear of the buttons on the header of a file.
    let top = if in_diff { 52.0 } else { 8.0 };
    let fields = col()
        .key("fields")
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(bar)
        .children(replacing.then(|| replace_row(s, narrow, k)));
    let card = row()
        .key("card")
        .w_full()
        .max_w(480.0)
        .padding(4.0)
        .gap(2.0)
        .radius(k.radius.md)
        .fill(k.c.surface_raised)
        .border(0.5, k.c.border_base)
        .children((!in_diff && !narrow).then(|| expander(replacing, |s| s.find.replacing ^= true)))
        .child(fields);
    // As wide as it likes to be, unless the editor is narrower.
    let place = row()
        .key("find")
        .pin(
            Some(8.0),
            Some(top),
            Some(if narrow { 8.0 } else { 20.0 }),
            None,
        )
        .justify_end();
    Some(place.child(k.elevate(card, &k.elevation.floating)))
}

/// Shows or hides the field for the replacement.
pub fn expander(open: bool, toggle: fn(&mut State)) -> El {
    row()
        .key("replacing")
        .w(18.0)
        .h(28.0)
        .center()
        .shrink_by(0.0)
        .radius(4.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .label("Replace")
        .help("Replace")
        .expanded(open)
        .on_press(move |s: &mut State, _: &mut Tx| toggle(s))
        .child(
            icon(&icons::TREE_CHEVRON, 16.0)
                .color(hex(MUTED))
                .rotate(if open {
                    0.0
                } else {
                    -std::f32::consts::FRAC_PI_2
                }),
        )
}

fn replace_row(s: &State, narrow: bool, k: &Kit) -> El {
    let any = !s.buffers.marks.hits.is_empty();
    let field = TextInput::new(&s.find.with)
        .caret_blink(s.caret.blinks())
        .label("Replace with")
        .placeholder("Replace")
        .width(None)
        .plain()
        .on_edit(|s: &mut State| &mut s.find.with)
        .on_key_preview(|s: &mut State, ev, tx| {
            match ev.key {
                Key::Enter if ev.mods.cmd => s.replace_all(),
                Key::Enter => s.replace_one(tx),
                Key::Escape => s.close_find(tx),
                Key::Tab if ev.mods.shift => {
                    s.find.with.focused = false;
                    s.find.field.focus(None);
                }
                _ => return false,
            }
            true
        })
        .build(k)
        .key("with")
        .grow(1.0)
        .min_w(0.0);
    let all = "Replace every match in this file (\u{2318}\u{23ce})";
    row()
        .key("replace")
        .w_full()
        .gap(4.0)
        .items_center()
        .child(field)
        .children((!narrow).then(|| {
            let help = "Replace this match (\u{23ce})";
            button("Replace", help, any, k, State::replace_one)
        }))
        .child(button("All", all, any, k, |s, _| s.replace_all()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_all_preserves_a_literal_carriage_return_in_an_lf_draft() {
        let f = crate::simulate::Scene::new("literal-replace");
        f.write("a", "ab\nc");
        let tx = &mut Tx::default();
        let mut s = State::load("before".to_owned(), Some(&f.root));
        s.open("a", None, true, tx);
        let b = s.buffers.current_mut().unwrap();
        b.edit.set_caret(1);
        b.edit.insert("\r");
        b.edit.insert("\n");
        s.typed();
        s.buffers.marks.matcher = Some(
            repo::search::Query {
                text: "b".into(),
                ..Default::default()
            }
            .matcher()
            .unwrap(),
        );
        s.find.with.text = "B".into();
        s.replace_all();
        assert_eq!(s.edits.draft("a"), Some("a\r\nB\nc"));
    }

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
