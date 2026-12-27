//! Whole files open for editing, and their tabs.
use std::cell::Cell;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use rune::{El, Key, MultiCaretClick, ScrollPos, TextEdit, Tx, col, el, row, text};
use rune_kit::{CodeEditor, IndentStyle, Kit};

use crate::diff_tabs::{self, View};
use crate::edit::Edits;
use crate::files::{self, is_untitled, shown};
use crate::find::{self, Marks};
use crate::table::difference;
use crate::theme::{self, MUTED, hex};
use crate::{
    Screen, State, cells, conflicts, gutter, history, install, lang, live, markdown, outline,
    panes, pictures, settings,
};

pub struct Buffer {
    /// What its elements are called after: the same file may be open twice.
    pub id: u32,
    pub path: String,
    pub edit: TextEdit,
    /// The file ends its lines with CRLF; `edit` holds plain line feeds.
    crlf: bool,
    indent: IndentStyle,
    /// Why the text can't be edited, if so.
    pub locked: Option<&'static str>,
    /// Opened with one click: the next file opened that way takes its place.
    pub preview: bool,
    /// How far the source is scrolled down.
    pub scroll: Rc<Cell<f32>>,
    /// How the text differs from what is staged.
    pub since: gutter::Since,
    pub shown: As,
    pub live: live::Cache,
    /// The table cell that is being edited, in place of the text around it.
    pub cell: Option<cells::Editing>,
    pub live_scroll: Rc<Cell<f32>>,
    /// The diff that shows in place of a file. The path is none of a file then.
    pub diff: Option<View>,
    /// It is scrolled to where it is to be.
    pub placed: bool,
}

/// A number that nothing had yet.
pub fn next_id() -> u32 {
    static LAST: AtomicU32 = AtomicU32::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// How a file shows. All but Markdown shows as its source.
#[derive(Clone, Copy, PartialEq)]
pub enum As {
    Source,
    /// As it reads.
    Page,
}

impl Buffer {
    pub fn new(path: &str, text: &str, locked: Option<&'static str>, preview: bool) -> Buffer {
        let mut edit = TextEdit::new(text.replace("\r\n", "\n"));
        edit.set_caret(0);
        Buffer {
            id: next_id(),
            path: path.to_owned(),
            edit,
            crlf: text.contains("\r\n"),
            indent: indent(text),
            locked,
            preview,
            scroll: Rc::default(),
            since: gutter::Since::default(),
            shown: if markdown::is_markdown(path) {
                As::Page
            } else {
                As::Source
            },
            live: live::Cache::default(),
            cell: None,
            live_scroll: Rc::default(),
            diff: None,
            placed: false,
        }
    }

    /// A tab with a diff.
    pub fn of_diff(view: View) -> Buffer {
        let mut b = Buffer::new(&view.key(), "", None, true);
        b.shown = As::Source;
        b.diff = Some(view);
        b
    }

    /// The path of the file that it is about. A diff of several files is about none.
    pub fn file(&self) -> Option<&str> {
        match &self.diff {
            None => Some(&self.path),
            Some(view) => view.file.as_ref().map(|(_, path)| path.as_str()),
        }
    }

    /// What it is called in full.
    pub fn title(&self) -> String {
        let name = |v: &View| match v.file.as_ref().and_then(|(_, p)| p.rsplit_once('/')) {
            Some((folder, _)) => format!("{folder}/{}", v.name()),
            None => v.name(),
        };
        let diff = self.diff.as_ref().map(name);
        diff.unwrap_or_else(|| shown(&self.path).to_owned())
    }

    /// Lets it be typed in, unless it is a page that nobody has clicked in yet. That is to be read
    /// first.
    pub fn focus(&mut self) {
        if self.cell.is_some() || self.diff.is_some() {
            return;
        }
        let unread = self.shown == As::Page && self.edit.range() == (0, 0);
        self.edit.focused = !unread || self.edit.text.trim().is_empty();
    }

    /// The text as the file holds it.
    pub fn text(&self) -> String {
        if self.crlf {
            self.edit.text.replace('\n', "\r\n")
        } else {
            self.edit.text.clone()
        }
    }

    /// Takes in `text`, as an edit that can be undone.
    pub fn set_text(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        if self.edit.text == text {
            return;
        }
        let caret = self.edit.focus;
        let (range, with) = difference(&self.edit.text, &text);
        // Past what differs, it stays with the text around it.
        let caret = if caret >= range.end {
            caret - range.len() + with.len()
        } else {
            caret
        };
        self.edit.set_selection(range.start, range.end);
        self.edit.insert(with);
        self.edit.set_caret(floor(&text, caret));
    }

    /// The same file once more, to be open beside this.
    pub fn again(&self) -> Buffer {
        let mut b = Buffer::new(&self.path, &self.text(), self.locked, false);
        b.shown = self.shown;
        b.edit.set_caret(self.edit.focus);
        b.scroll.set(self.scroll.get());
        b.live_scroll.set(self.live_scroll.get());
        b.since = self.since.again();
        b
    }

    /// The key of the editor.
    pub fn key(&self) -> String {
        format!("editor-{}", self.id)
    }

    /// Where `line`, counted from 1, starts and ends.
    pub fn line(&self, line: u32) -> Range<usize> {
        let text = &self.edit.text;
        let starts = text.match_indices('\n').map(|(i, _)| i + 1);
        let start = std::iter::once(0).chain(starts).nth(line as usize - 1);
        let start = start.unwrap_or(text.len());
        let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        start..end
    }

    fn go_to_line(&mut self, line: u32) {
        self.edit.set_caret(self.line(line).start);
        // A few lines down from the top, for some context.
        let above = line.saturating_sub(6) as f32;
        self.scroll.set(above * settings::line_h());
    }

    /// Scrolls to `range` if it is out of sight in a `view` this wide and high.
    pub fn reveal(&self, range: Range<usize>, view: [f32; 2], tx: &mut Tx) {
        let before = &self.edit.text[..range.start];
        let y = before.matches('\n').count() as f32 * settings::line_h();
        let top = self.scroll.get();
        // The find bar may cover the first lines.
        let margin = 2.0 * settings::line_h();
        if (y < top + margin && top > 0.0) || y + margin > top + view[1] {
            let y = (y - view[1] / 2.0).max(0.0);
            tx.scroll_to_instant(self.scroll_key(), 0.0, y);
        }
        // Near enough: tabs and wide characters only make for more room to the right.
        let columns = |s: &str| {
            s.chars()
                .map(|c| if c == '\t' { 4.0 } else { 1.0 })
                .sum::<f32>()
        };
        let line = before.rfind('\n').map_or(0, |i| i + 1);
        let to = columns(&self.edit.text[line..range.end]) * settings::char_w();
        // As far to the left as shows it.
        let x = if to + 80.0 > view[0] {
            to + 160.0 - view[0]
        } else {
            0.0
        };
        let key = format!("{}/body/scroll-x-scroll-area/scroll-x", self.scroll_key());
        tx.scroll_to_instant(key, x, 0.0);
    }

    /// The editor's viewport, inside the box Rune puts around it for the scroll bar.
    pub fn scroll_key(&self) -> String {
        format!("{}/{}", self.key(), VIEWPORT.join("/"))
    }
}

/// Where Rune puts the viewport in an editor with a scroll bar.
const VIEWPORT: [&str; 2] = ["scroll-scroll-area", "scroll"];

/// Keeps how far the editor `code` is scrolled in `to`.
///
/// Rune's `layout_handle` tells this too, but goes through all lines for each letter that is typed
/// to do so, and draws a second time when that made the longest line longer.
fn scrolls(mut code: El, to: &Rc<Cell<f32>>) -> El {
    let to = to.clone();
    let viewport = VIEWPORT.iter().try_fold(&mut code, |at, key| {
        at.children.iter_mut().find(|c| c.key_ref() == Some(key))
    });
    debug_assert!(viewport.is_some(), "Rune builds its editor differently");
    if let Some(viewport) = viewport {
        *viewport = std::mem::replace(viewport, el())
            .chain_scroll_offset(move |at: ScrollPos| to.set(at.offset[1].max(0.0)));
    }
    code
}

/// The last character boundary of `text` at or before `at`.
pub fn floor(text: &str, at: usize) -> usize {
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
        IndentStyle::Spaces(settings::tab_width())
    }
}

/// A row of tabs, and the file that shows.
#[derive(Default)]
pub struct Buffers {
    pub id: u32,
    pub open: Vec<Buffer>,
    pub active: usize,
    /// The files shown last, the latest first.
    pub recent: Vec<String>,
    /// The tabs that were closed, the last one last.
    pub closed: Vec<String>,
    pub marks: Marks,
    /// How much of a file shows, as last drawn.
    pub view: Cell<[f32; 2]>,
}

impl Buffers {
    pub fn current(&self) -> Option<&Buffer> {
        self.open.get(self.active)
    }

    pub fn current_mut(&mut self) -> Option<&mut Buffer> {
        self.open.get_mut(self.active)
    }

    pub fn has(&self, path: &str) -> bool {
        self.open.iter().any(|b| b.path == path)
    }

    pub fn focus(&mut self) {
        if let Some(b) = self.current_mut() {
            b.focus();
        }
    }

    pub fn blur(&mut self) {
        for b in &mut self.open {
            b.edit.focused = false;
            b.cell = None;
        }
    }

    /// Shows the tab at `i` where it was last scrolled to.
    pub fn activate(&mut self, i: usize, tx: &mut Tx) {
        self.blur();
        self.active = i;
        let path = self.current().map(|b| b.path.clone());
        if let Some(path) = path.filter(|p| !is_untitled(p) && !diff_tabs::is_diff(p)) {
            self.recent.retain(|p| *p != path);
            self.recent.insert(0, path);
            self.recent.truncate(20);
        }
        self.mark();
        self.restore_scroll(tx);
    }

    /// Finds the matches in the current file again.
    pub fn mark(&mut self) {
        let text = self.open.get(self.active).map_or("", |b| &b.edit.text);
        self.marks.update(text);
    }

    pub fn restore_scroll(&self, tx: &mut Tx) {
        // The diff is one for all tabs, and `face_diff` scrolls it.
        let Some(b) = self.current().filter(|b| b.diff.is_none()) else {
            return;
        };
        match b.shown {
            As::Page => {
                tx.scroll_to_instant(live::scroll_key(b.id), 0.0, b.live_scroll.get());
            }
            As::Source => {
                tx.scroll_to_instant(b.scroll_key(), 0.0, b.scroll.get());
            }
        }
    }

    /// Takes the tab at `i` out, to put it elsewhere.
    pub fn take(&mut self, i: usize) -> Buffer {
        let b = self.open.remove(i);
        if i < self.active || self.active == self.open.len() {
            self.active = self.active.saturating_sub(1);
        }
        b
    }

    pub fn close(&mut self, path: &str, tx: &mut Tx) {
        let Some(i) = self.open.iter().position(|b| b.path == path) else {
            return;
        };
        self.open.remove(i);
        if !is_untitled(path) && !diff_tabs::is_diff(path) {
            self.closed.retain(|p| p != path);
            self.closed.push(path.to_owned());
        }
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
        for b in self.open.iter_mut().filter(|b| b.diff.is_none()) {
            if !edits.is_unsaved(&b.path)
                && let Ok((text, locked)) = repo::read(&edits.root.join(&b.path))
                && !install::is_part(&edits.root.join(&b.path))
            {
                edits.opened(&b.path, &text);
                b.crlf = text.contains("\r\n");
                b.locked = locked;
            } else if edits.text(&b.path).is_none() {
                // Not on disk, or no more: what is typed from here on is unsaved.
                edits.opened(&b.path, &b.text());
            }
            if let Some(text) = edits.text(&b.path) {
                b.set_text(text);
            }
        }
        self.mark();
    }
}

impl State {
    /// Opens the file at `path`, at `line` if given. Without `keep`, the next file opened that
    /// way takes its place, unless it was edited.
    ///
    /// If it is open in another window that belongs together with this one, goes there.
    pub fn open(&mut self, path: &str, line: Option<u32>, keep: bool, tx: &mut Tx) {
        if self.has(path) || !self.go_elsewhere(path, line) {
            self.open_in_window(path, line, keep, tx);
        }
    }

    /// The tab of the file at `path`, which is read if it has none yet. A new one takes the place
    /// of a preview only if that is to be `replace`d.
    pub fn load_tab(&mut self, path: &str, replace: bool) -> Option<usize> {
        if let Some(at) = self.buffers.open.iter().position(|b| b.path == path) {
            return Some(at);
        }
        let (disk, locked) = match read(&self.edits.root, path) {
            Ok(read) => read,
            Err(e) => {
                let message = format!("{path} can\u{2019}t be opened: {e}.");
                self.edits.ask = Some(crate::edit::Ask::Notice("Can\u{2019}t open", message));
                return None;
            }
        };
        self.edits.opened(path, &disk);
        let text = self.edits.text(path).unwrap_or(&disk);
        let buffer = Buffer::new(path, text, locked, true);
        Some(self.put_tab(buffer, replace))
    }

    /// Puts a new tab in place of the preview if that is to be `replace`d, or else beside the one
    /// that shows. Returns where.
    pub fn put_tab(&mut self, new: Buffer, replace: bool) -> usize {
        let open = &self.buffers.open;
        let passing = |b: &Buffer| b.preview && !self.is_dirty(b);
        let at = open.iter().position(|b| replace && passing(b));
        let open = &mut self.buffers.open;
        if let Some(i) = at {
            open[i] = new;
            return i;
        }
        let i = open.len().min(self.buffers.active + 1);
        open.insert(i, new);
        i
    }

    /// The same, whatever other windows have open.
    pub fn open_in_window(&mut self, path: &str, line: Option<u32>, keep: bool, tx: &mut Tx) {
        let Some(at) = self.load_tab(path, true) else {
            return;
        };
        if let Some(line) = line {
            self.buffers.open[at].shown = As::Source;
            self.buffers.open[at].go_to_line(line);
        }
        self.compare_open();
        self.buffers.activate(at, tx);
        let b = &mut self.buffers.open[at];
        if keep || self.edits.is_unsaved(path) {
            b.preview = false;
        }
        if keep {
            b.focus();
        }
        self.explorer.reveal(path, tx);
    }

    /// Opens the file at `path` with `range` of `line` selected.
    pub fn open_hit(
        &mut self,
        path: &str,
        line: u32,
        range: Range<usize>,
        keep: bool,
        tx: &mut Tx,
    ) {
        let shown = self.buffers.current().is_some_and(|b| b.path == path);
        self.open(path, (!shown).then_some(line), keep, tx);
        let Some(b) = self.buffers.current_mut().filter(|b| b.path == path) else {
            return;
        };
        b.shown = As::Source;
        // The text may have changed since it was searched.
        let line = b.line(line);
        let at = |i: usize| line.start + floor(&b.edit.text[line.clone()], i);
        b.edit.set_selection(at(range.start), at(range.end));
        let (start, end) = b.edit.range();
        let view = self.buffers.view.get();
        self.buffers.open[self.buffers.active].reveal(start..end, view, tx);
    }

    pub fn typed(&mut self) {
        if let Some(b) = self.buffers.current_mut() {
            b.preview = false;
            let (path, text) = (b.path.clone(), b.text());
            let before = self.edits.is_unsaved(&path);
            self.edits.changed(&path, text);
            if before && !self.edits.is_unsaved(&path) {
                // It is what the file held once. Something else may have written it since.
                self.refresh();
            }
            self.stale = true;
            self.retyped = true;
            self.peek = None;
            self.show_beside();
            self.keep_tabs_of(&path);
            self.buffers.mark();
            if self.screen == Screen::Search {
                self.start_search();
            }
        }
    }

    /// Has the tabs of the file at `path` stay, as it was edited.
    pub fn keep_tabs_of(&mut self, path: &str) {
        for b in panes::all(&mut self.buffers, &mut self.beside) {
            b.preview &= b.file() != Some(path);
        }
    }

    /// Shows the open file in the tree.
    pub fn reveal_open(&mut self, tx: &mut Tx) {
        let path = self.buffers.current().and_then(Buffer::file);
        if let Some(path) = path.map(str::to_owned) {
            self.explorer.reveal(&path, tx);
        }
    }

    /// Opens the tab again that was closed last, of those whose file is still there.
    pub fn reopen_tab(&mut self, tx: &mut Tx) {
        while let Some(path) = self.buffers.closed.pop() {
            if !self.buffers.has(&path) && self.edits.root.join(&path).is_file() {
                self.open(&path, None, true, tx);
                return;
            }
        }
    }

    /// Goes to the tab beside the open one, and from the last to the first.
    pub fn step_tab(&mut self, forward: bool, tx: &mut Tx) {
        let count = self.buffers.open.len();
        if count > 1 {
            let step = if forward { 1 } else { count - 1 };
            self.buffers
                .activate((self.buffers.active + step) % count, tx);
        }
        self.reveal_open(tx);
        self.focus_editor(tx);
    }
}

/// The text of the file at `path`, and why it can't be edited if so. A picture has none.
pub fn read(root: &Path, path: &str) -> io::Result<(String, Option<&'static str>)> {
    let path = root.join(path);
    match repo::read(&path) {
        Ok((text, _)) if install::is_part(&path) => Ok((text, Some("it is a part of Beak"))),
        Err(_) if path.is_file() && repo::is_picture(&path.to_string_lossy()) => {
            Ok((String::new(), Some("it is a picture")))
        }
        read => read,
    }
}

/// The open file of `p`, in as much room as given.
pub fn editor(s: &State, p: &Buffers, [width, height]: [f32; 2], k: &Kit) -> El {
    let Some(b) = p.current() else {
        return files::nothing_open(k);
    };
    if b.diff.is_some() {
        return diff_tabs::view(s, p, b, [width, height], k);
    }
    let list = outline::view(s, b, width, k);
    let width = width - list.as_ref().map_or(0.0, |_| outline::WIDTH);
    let id = b.id;
    // What there is one of goes with the one that is in use.
    let in_use = p.id == s.buffers.id;
    let conflicts = s.conflicts_in(b);
    // Only made when it shows: a long text takes a while.
    let code = || {
        let (lines, mut gutter) = conflicts::fills(b, &conflicts);
        gutter.extend(gutter::fills(b));
        CodeEditor::new(&b.edit)
            .caret_blink(s.caret.blinks())
            .label(shown(&b.path).to_owned())
            .language_opt(lang::of(&b.path, &b.edit.text).map(str::to_owned))
            .syntax_theme(theme::syntax(k))
            .style(theme::code_font(k))
            .plain()
            .scroll_bar(true)
            .indent(b.indent)
            .read_only(b.locked.is_some())
            .multi_caret_click(MultiCaretClick::Alt)
            .text_highlights(p.marks.highlights(b.edit.range(), k))
            .cache_key(b.key())
            .line_fills(lines)
            .gutter_line_fills(gutter)
            // Without this, the key would leave the text as well.
            .on_key(|s: &mut State, ev, _: &mut Tx| {
                ev.key == Key::Escape && s.peek.take().is_some()
            })
            .on_gutter_press(|s: &mut State, ev, _: &mut Tx| s.press_mark(ev))
            .on_edit_opt(move |s: &mut State| s.buffer_mut(id).map(|b| &mut b.edit))
            .on_change(|s: &mut State, _: &mut Tx| s.typed())
    };
    let mut out = col().w_full().h_full();
    let (mut height, mut top) = (height, 0.0);
    if repo::is_picture(&b.path) && b.edit.text.is_empty() {
        return out.child(pictures::alone(s, &b.path, [width, height], k));
    }
    if let Some(why) = b.locked {
        const NOTE_H: f32 = 28.0;
        height -= NOTE_H;
        top = NOTE_H;
        out = out.child(
            row().h(NOTE_H).px(16.0).items_center().child(
                text(format!("Read-only, because {why}."))
                    .font(k.ty.ui)
                    .color(hex(MUTED)),
            ),
        );
    }
    // Its buttons are for the tab in use.
    let settle = in_use.then(|| conflicts::bar(s, b, &conflicts, width, k));
    if let Some(bar) = settle.flatten() {
        height -= conflicts::BAR_H;
        top += conflicts::BAR_H;
        out = out.child(bar);
    }
    let blame = history::blame_bar(s, p, b, k);
    if blame.is_some() {
        height -= history::BAR_H;
    }
    const GUTTER_W: f32 = 60.0;
    p.view.set([width - GUTTER_W, height]);
    let out = out
        .child(
            col()
                .key("page")
                .w(width)
                .child(match b.shown {
                    As::Page => live::view(s, p, b, height, k),
                    As::Source => {
                        let code = code().height(height).build(k).key(b.key());
                        let code = scrolls(code, &b.scroll);
                        if s.peek.is_some() {
                            // It would stay behind where it is.
                            code.on_wheel(|s: &mut State, _, _: &mut Tx| {
                                s.peek = None;
                                false
                            })
                        } else {
                            code
                        }
                    }
                })
                .children(
                    (in_use && b.shown == As::Source)
                        .then(|| gutter::peek(s, b, height, k))
                        .flatten(),
                )
                .children(in_use.then(|| find::bar(s, width, k)).flatten()),
        )
        .children(blame);
    // Laid over the side, as a click soon after the file opens is lost if it is put in a row.
    out.children(list.map(|list| list.absolute(width, top).h(height)))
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
    fn keeps_how_far_a_file_is_scrolled() {
        let view = |b: &Buffer, _: &mut rune::Cx<Buffer>| {
            let code = CodeEditor::new(&b.edit).scroll_bar(true).height(100.0);
            scrolls(code.build(&theme::kit()).key(b.key()), &b.scroll)
        };
        let b = Buffer::new("a", &"line\n".repeat(99), None, false);
        let mut rt = rune::Runtime::new(b, view, (200.0, 100.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|b, tx| tx.scroll_to_instant(b.scroll_key(), 0.0, 55.0));
        rt.frame(0.0);
        assert_eq!(rt.state.scroll.get(), 55.0);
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
