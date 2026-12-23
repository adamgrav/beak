//! Whole files open for editing, and their tabs.
use rune::{Cursor, El, TextEdit, Tx, col, icon, row, text};
use rune_kit::syntax::lang_for_path;
use rune_kit::{CodeEditor, CodeLayoutHandle, IndentStyle, Kit};

use crate::edit::{Edits, Then, dot};
use crate::theme::{self, BG, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{Screen, State, icons};

pub const TABS_H: f32 = 36.0;

pub struct Buffer {
    pub path: String,
    edit: TextEdit,
    /// The file ends its lines with CRLF; `edit` holds plain line feeds.
    crlf: bool,
    indent: IndentStyle,
    /// Why the text can't be edited, if so.
    locked: Option<&'static str>,
    /// Opened with one click: the next file opened that way takes its place.
    preview: bool,
    scroll: CodeLayoutHandle,
}

impl Buffer {
    fn new(path: &str, text: &str, locked: Option<&'static str>, preview: bool) -> Buffer {
        let mut edit = TextEdit::new(text.replace("\r\n", "\n"));
        edit.set_caret(0);
        Buffer {
            path: path.to_owned(),
            edit,
            crlf: text.contains("\r\n"),
            indent: indent(text),
            locked,
            preview,
            scroll: CodeLayoutHandle::new(),
        }
    }

    /// The text as the file holds it.
    fn text(&self) -> String {
        if self.crlf {
            self.edit.text.replace('\n', "\r\n")
        } else {
            self.edit.text.clone()
        }
    }

    /// Takes in `text`, as an edit that can be undone.
    fn set_text(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        if self.edit.text == text {
            return;
        }
        let caret = self.edit.focus;
        self.edit.set_selection(0, self.edit.text.len());
        self.edit.insert(&text);
        self.edit.set_caret(floor(&text, caret));
    }

    fn go_to_line(&mut self, line: u32) {
        let starts = self.edit.text.match_indices('\n').map(|(i, _)| i + 1);
        let start = std::iter::once(0).chain(starts).nth(line as usize - 1);
        self.edit.set_caret(start.unwrap_or(self.edit.text.len()));
        // A few lines down from the top, for some context.
        let above = line.saturating_sub(6) as f32;
        self.scroll
            .set_scroll_offset([0.0, above * theme::CODE_LINE_H]);
    }

    /// The editor's viewport, inside the box Rune puts around it for the scroll bar.
    fn scroll_key(&self) -> String {
        format!("{}/scroll-scroll-area/scroll", self.path)
    }
}

/// The last character boundary of `text` at or before `at`.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// How `text` indents: by tabs when most indented lines do, else by its smallest step.
fn indent(text: &str) -> IndentStyle {
    let (mut tabs, mut spaces, mut step) = (0, 0, usize::MAX);
    for line in text.lines() {
        let width = line.len() - line.trim_start_matches(' ').len();
        if line.starts_with('\t') {
            tabs += 1;
        } else if width > 1 && width < line.len() {
            spaces += 1;
            step = step.min(width);
        }
    }
    if tabs > spaces {
        IndentStyle::Tabs
    } else if spaces > 0 {
        IndentStyle::Spaces(step.min(8))
    } else {
        IndentStyle::Spaces(4)
    }
}

#[derive(Default)]
pub struct Buffers {
    open: Vec<Buffer>,
    active: usize,
}

impl Buffers {
    pub fn current(&self) -> Option<&Buffer> {
        self.open.get(self.active)
    }

    fn current_mut(&mut self) -> Option<&mut Buffer> {
        self.open.get_mut(self.active)
    }

    pub fn has(&self, path: &str) -> bool {
        self.open.iter().any(|b| b.path == path)
    }

    pub fn focus(&mut self) {
        if let Some(b) = self.current_mut() {
            b.edit.focused = true;
        }
    }

    /// Shows the tab at `i` where it was last scrolled to.
    fn activate(&mut self, i: usize, tx: &mut Tx) {
        for b in &mut self.open {
            b.edit.focused = false;
        }
        self.active = i;
        self.restore_scroll(tx);
    }

    pub fn restore_scroll(&self, tx: &mut Tx) {
        if let Some(b) = self.current() {
            let [x, y] = b.scroll.scroll_offset();
            tx.scroll_to_instant(b.scroll_key(), x, y);
        }
    }

    pub fn close(&mut self, path: &str, tx: &mut Tx) {
        let Some(i) = self.open.iter().position(|b| b.path == path) else {
            return;
        };
        self.open.remove(i);
        let active = if i < self.active || self.active == self.open.len() {
            self.active.saturating_sub(1)
        } else {
            self.active
        };
        self.activate(active, tx);
        self.focus();
    }

    /// Opens a tab for an unsaved file that has none.
    pub fn adopt(&mut self, path: &str, edits: &Edits) {
        if let Some(text) = edits.text(path) {
            self.open.push(Buffer::new(path, text, None, false));
        }
    }

    /// Brings the open files up to date with `edits` and, where nothing is unsaved, the disk.
    pub fn refresh(&mut self, edits: &mut Edits) {
        for b in &mut self.open {
            if !edits.is_unsaved(&b.path)
                && let Ok((text, locked)) = repo::read(&edits.root.join(&b.path))
            {
                edits.opened(&b.path, &text);
                b.crlf = text.contains("\r\n");
                b.locked = locked;
            }
            if let Some(text) = edits.text(&b.path) {
                b.set_text(text);
            }
        }
    }
}

impl State {
    /// Opens the file at `path`, at `line` if given. Without `keep`, the next file opened that
    /// way takes its place, unless it was edited.
    pub fn open(&mut self, path: &str, line: Option<u32>, keep: bool, tx: &mut Tx) {
        let at = self.buffers.open.iter().position(|b| b.path == path);
        let at = match at {
            Some(i) => i,
            None => {
                let (disk, locked) = match repo::read(&self.edits.root.join(path)) {
                    Ok(read) => read,
                    Err(e) => {
                        let message = format!("{path} can\u{2019}t be opened: {e}.");
                        self.edits.ask =
                            Some(crate::edit::Ask::Notice("Can\u{2019}t open", message));
                        return;
                    }
                };
                self.edits.opened(path, &disk);
                let text = self.edits.text(path).unwrap_or(&disk);
                let buffer = Buffer::new(path, text, locked, true);
                let open = &mut self.buffers.open;
                if let Some(i) = open.iter().position(|b| b.preview) {
                    open[i] = buffer;
                    i
                } else {
                    let i = open.len().min(self.buffers.active + 1);
                    open.insert(i, buffer);
                    i
                }
            }
        };
        self.show(Screen::Files, tx);
        if let Some(line) = line {
            self.buffers.open[at].go_to_line(line);
        }
        self.buffers.activate(at, tx);
        let b = &mut self.buffers.open[at];
        if keep || self.edits.is_unsaved(path) {
            b.preview = false;
        }
        if keep {
            b.edit.focused = true;
        }
        self.explorer.reveal(path, tx);
    }

    fn typed(&mut self) {
        if let Some(b) = self.buffers.current_mut() {
            b.preview = false;
            let text = b.text();
            self.edits.changed(&b.path, text);
            self.stale = true;
        }
    }

    /// Closes a tab, asking first if it is unsaved.
    pub fn close_tab(&mut self, path: String, tx: &mut Tx) {
        self.leave(vec![path.clone()], Then::Close(path), tx);
    }
}

fn tabs(s: &State, k: &Kit) -> El {
    let mut bar = row()
        .key("tabs")
        .w_full()
        .h(TABS_H)
        .fill(hex(PANEL))
        .scroll_x()
        .role("tablist")
        .label("Open files");
    for (i, b) in s.buffers.open.iter().enumerate() {
        let on = i == s.buffers.active;
        let name = b.path.rsplit('/').next().unwrap_or(&b.path);
        let (glyph, color) = icons::for_path(&b.path);
        let mut font = k.ty.ui;
        font.italic = b.preview;
        let path = b.path.clone();
        let unsaved = s.edits.is_unsaved(&b.path);
        let close = row()
            .key("close")
            .w(20.0)
            .h(20.0)
            .center()
            .radius(5.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(format!("Close {name}"))
            .on_press(move |s: &mut State, tx: &mut Tx| s.close_tab(path.clone(), tx))
            .child(if unsaved {
                dot()
            } else {
                icon(&icons::CLOSE, 16.0).color(hex(MUTED))
            });
        let path = b.path.clone();
        let tab = row()
            .key(b.path.clone())
            .h(TABS_H)
            .shrink_by(0.0)
            .pl(12.0)
            .pr(8.0)
            .gap(6.0)
            .items_center()
            .role("tab")
            .label(b.path.clone())
            .a11y_selected(on)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.buffers.activate(i, tx);
                s.buffers.focus();
                s.explorer.reveal(&path, tx);
            })
            .on_double_press(move |s: &mut State, _: &mut Tx| {
                if let Some(b) = s.buffers.open.get_mut(i) {
                    b.preview = false;
                }
            })
            .child(icon(glyph, 16.0).color(color))
            .child(
                text(name.to_owned())
                    .font(font)
                    .color(hex(if on { TEXT } else { MUTED })),
            )
            .child(close);
        bar = bar.child(if on { tab.fill(hex(BG)) } else { tab });
    }
    bar
}

/// The open files, `height` points high.
pub fn editor(s: &State, height: f32, k: &Kit) -> El {
    let Some(b) = s.buffers.current() else {
        return col().w_full().h_full().center().child(
            text("Choose a file to open it.")
                .font(k.ty.ui)
                .color(hex(MUTED)),
        );
    };
    let code = CodeEditor::new(&b.edit)
        .label(b.path.clone())
        .language_opt(lang_for_path(&b.path).map(str::to_owned))
        .syntax_theme(theme::syntax(k))
        .style(theme::code_font(k))
        .plain()
        .scroll_bar(true)
        .indent(b.indent)
        .read_only(b.locked.is_some())
        .layout_handle(&b.scroll)
        .cache_key(&b.path)
        .on_edit_opt(|s: &mut State| s.buffers.current_mut().map(|b| &mut b.edit))
        .on_change(|s: &mut State, _: &mut Tx| s.typed());
    let mut out = col().w_full().h_full().child(tabs(s, k));
    let mut height = height - TABS_H;
    if let Some(why) = b.locked {
        const NOTE_H: f32 = 28.0;
        height -= NOTE_H;
        out = out.child(
            row().h(NOTE_H).px(16.0).items_center().child(
                text(format!("Read-only, because {why}."))
                    .font(k.ty.ui)
                    .color(hex(MUTED)),
            ),
        );
    }
    out.child(code.height(height).build(k).key(b.path.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_line_breaks_of_the_file() {
        for text in ["a\r\nb\r\n", "a\nb", ""] {
            assert_eq!(Buffer::new("a", text, None, false).text(), text);
        }
        let mut b = Buffer::new("a", "a\r\nb\r\n", None, false);
        b.edit.insert("x\n");
        assert!(b.text().starts_with("x\r\na\r\n"));
        assert_eq!(
            b.text().matches('\n').count(),
            b.text().matches("\r\n").count()
        );
    }

    #[test]
    fn goes_to_a_line() {
        let mut b = Buffer::new("a", "one\ntwo\nthree", None, false);
        for (line, at) in [(1, 0), (2, 4), (3, 8), (9, 13)] {
            b.go_to_line(line);
            assert_eq!(b.edit.focus, at);
        }
    }

    #[test]
    fn finds_how_a_file_indents() {
        assert_eq!(indent("a\n  b\n    c\n"), IndentStyle::Spaces(2));
        assert_eq!(indent("a\n\tb\n"), IndentStyle::Tabs);
        assert_eq!(indent("a\n"), IndentStyle::Spaces(4));
        // The stars of a block comment are no indentation.
        assert_eq!(indent("/*\n * a\n */\n    b\n"), IndentStyle::Spaces(4));
    }
}
