//! Where one types: in several places at once, and how that shows.
use std::time::{Duration, Instant};

use rune::{Caret, Chord, KeyEvent, TextEdit, Tx, WindowEvent};

use crate::buffers::As;
use crate::{Screen, State};

/// How long the caret goes on blinking after the last key or click. Once nothing is drawn for a
/// second, macOS takes back about 100 MB that it holds for drawing.
const BLINKS: Duration = Duration::from_secs(10);

/// Whether the caret has stopped blinking.
pub struct Rest {
    used: Instant,
    rests: bool,
}

impl Default for Rest {
    fn default() -> Rest {
        Rest {
            used: Instant::now(),
            rests: false,
        }
    }
}

impl Rest {
    pub fn saw(&mut self, ev: &WindowEvent) {
        let used = match ev {
            WindowEvent::Key(key) => key.pressed,
            WindowEvent::PointerButton { pressed, .. } => *pressed,
            WindowEvent::Focused(on) => *on,
            WindowEvent::Ime(_) => true,
            _ => false,
        };
        if used {
            self.used = Instant::now();
        }
    }

    /// Says whether that changed.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let left = BLINKS.saturating_sub(self.used.elapsed());
        if !left.is_zero() {
            tx.wake_after(left);
        }
        std::mem::replace(&mut self.rests, left.is_zero()) != left.is_zero()
    }

    pub fn blinks(&self) -> bool {
        !self.rests
    }
}

/// Where another caret goes.
#[derive(Clone, Copy, PartialEq)]
pub enum More {
    /// To the next place that has the selected text. With nothing selected, selects the word.
    Next,
    /// To all of them.
    All,
    Above,
    Below,
}

fn select_all(edit: &mut TextEdit) {
    if edit.range().0 == edit.range().1 {
        edit.add_next_occurrence();
    }
    let (a, b) = edit.range();
    if a == b {
        return;
    }
    let text = edit.text.to_string();
    let found = text.match_indices(&text[a..b]).map(|(i, _)| i);
    // One that overlaps the selection is no other place.
    let others = found.filter(|i| i + (b - a) <= a || *i >= b);
    let others: Vec<_> = others.map(|i| Caret::selection(i, i + b - a)).collect();
    edit.set_carets(Caret::selection(a, b), others);
}

impl State {
    /// Keys that the text would otherwise take to go to its start or end.
    pub fn caret_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let is = |keys: &str| keys.parse::<Chord>().is_ok_and(|keys| keys.matches(ev));
        let more = if is("mod+alt+up") {
            More::Above
        } else if is("mod+alt+down") {
            More::Below
        } else {
            return false;
        };
        let typing = self.buffers.current().is_some_and(|b| b.edit.focused);
        if typing {
            self.add_carets(more, tx);
        }
        typing
    }

    pub fn add_carets(&mut self, more: More, tx: &mut Tx) {
        let view = self.buffers.view.get();
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        if self.screen == Screen::Changes || b.cell.is_some() {
            return;
        }
        let before = b.edit.carets();
        b.edit.focused = true;
        match more {
            More::Next => _ = b.edit.add_next_occurrence(),
            More::All => select_all(&mut b.edit),
            More::Above => _ = b.edit.add_caret_above(None),
            More::Below => _ = b.edit.add_caret_below(None),
        }
        let after = b.edit.carets();
        let new = after.iter().find(|c| !before.contains(c));
        if let Some(new) = new.filter(|_| b.shown == As::Source && more != More::All) {
            let (from, to) = new.range();
            b.reveal(from..to, view, tx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_every_place_with_the_word() {
        let mut edit = TextEdit::new("ab x ab yab");
        edit.set_caret(6);
        select_all(&mut edit);
        edit.insert("c");
        assert_eq!(edit.text.as_str(), "c x c yc");
        edit.undo();
        assert_eq!(edit.text.as_str(), "ab x ab yab");
    }
}
