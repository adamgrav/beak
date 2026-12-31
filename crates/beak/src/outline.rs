//! The headings of a Markdown file, listed beside it.
use rune::{Cursor, El, ScrollSpec, Tx, col, row, text};
use rune_kit::Kit;

use crate::buffers::{As, Buffer};
use crate::markdown::is_markdown;
use crate::source::action;
use crate::theme::{BG, MUTED, SEPARATOR, TEXT, hex};
use crate::{State, icons, live, settings};

pub const WIDTH: f32 = 220.0;
/// With less room than this for both, the text gets it all.
const LEAST_W: f32 = 560.0;
const ROW_H: f32 = 24.0;

impl State {
    /// Has the byte `at` of the open file `id` at the top, with the caret there.
    pub fn go_to_place(&mut self, id: u32, at: usize, tx: &mut Tx) {
        let Some(b) = self.buffer_mut(id) else {
            return;
        };
        let at = at.min(b.edit.text.len());
        b.edit.set_caret(at);
        match b.shown {
            As::Page => {
                // So that the heading reads as it did, without its marks.
                b.edit.focused = false;
                live::scroll_to_caret(id, tx);
            }
            As::Source => {
                let line = b.edit.text[..at].matches('\n').count();
                let y = line as f32 * settings::line_h();
                tx.scroll_to_instant(b.scroll_key(), 0.0, y);
                self.focus_editor(tx);
            }
        }
    }
}

pub fn button(s: &State) -> El {
    let label = if s.outline {
        "Hide Outline"
    } else {
        "Show Outline"
    };
    action(label.to_owned(), &icons::OUTLINE, |s| {
        s.outline = !s.outline;
    })
}

/// The headings of `b`, if they are to show and there is room in `width`.
pub fn view(s: &State, b: &Buffer, width: f32, k: &Kit) -> Option<El> {
    if !s.outline || width < LEAST_W || !is_markdown(&b.path) {
        return None;
    }
    let all = b.live.outline(&b.edit);
    let least = all.iter().map(|h| h.level).min().unwrap_or(1);
    // The one that the caret is under.
    let on = all.iter().rposition(|h| h.at <= b.edit.focus);
    let id = b.id;
    let rows = all.iter().enumerate().map(|(i, h)| {
        let at = h.at;
        let on = on == Some(i);
        row()
            .key(format!("heading-{i}"))
            .w_full()
            .h(ROW_H)
            .shrink_by(0.0)
            .pl(8.0 + 12.0 * (h.level - least) as f32)
            .pr(8.0)
            .items_center()
            .radius(5.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .role("option")
            .label(h.title.clone())
            .a11y_selected(on)
            .on_press(move |s: &mut State, tx: &mut Tx| s.go_to_place(id, at, tx))
            .child(
                text(h.title.clone())
                    .font(k.ty.ui)
                    .color(hex(if on { TEXT } else { MUTED }))
                    .truncate()
                    .shrink(),
            )
    });
    let none = all
        .is_empty()
        .then(|| text("No headings").font(k.ty.ui).color(hex(MUTED)).px(8.0));
    Some(
        col()
            .key(format!("outline-{id}"))
            .w(WIDTH)
            .px(8.0)
            .py(10.0)
            .fill(hex(BG))
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .role("listbox")
            .label("Outline")
            .children(none)
            .children(rows),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headings_follow_the_text_while_older_rows_are_still_visible() {
        let cached = live::Cache::default();
        let mut edit = rune::TextEdit::new("# One\n## Two\n".to_owned());
        let a = cached.outline(&edit);
        edit.set_selection(9, 12);
        assert!(std::rc::Rc::ptr_eq(&a, &cached.outline(&edit)));
        edit.insert("Six");
        let b = cached.outline(&edit);
        assert_eq!(a[1].title, "Two");
        assert_eq!(b[1].title, "Six");
        edit.undo();
        assert_eq!(cached.outline(&edit)[1].title, "Two");
        let other = rune::TextEdit::new("# One\n## Ten\n".to_owned());
        assert_eq!(cached.outline(&other)[1].title, "Ten");
        assert!(
            cached
                .outline(&rune::TextEdit::new(String::new()))
                .is_empty()
        );
    }
}
