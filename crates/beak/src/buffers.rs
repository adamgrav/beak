//! Whole files open for editing, and their tabs.
use std::borrow::Cow;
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
    /// The unwrapped source has its own horizontal viewport inside the vertical one.
    pub scroll_x: Rc<Cell<f32>>,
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
    /// A draft can have no breaks or contain a literal CR. Only decode CRLF
    /// if the saved baseline used it, even if the file has since changed.
    pub fn from_edit(
        path: &str,
        text: &str,
        locked: Option<&'static str>,
        preview: bool,
        edits: &Edits,
    ) -> Buffer {
        if !edits.is_unsaved(path) {
            return Self::new(path, text, locked, preview);
        }
        let crlf = edits.disk(path).is_some_and(uses_crlf);
        let plain = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        };
        Self::from_plain(path, plain, crlf, locked, preview)
    }

    pub fn new(path: &str, text: &str, locked: Option<&'static str>, preview: bool) -> Buffer {
        let (crlf, plain) = plain_lines(text);
        Self::from_plain(path, plain.into_owned(), crlf, locked, preview)
    }

    fn from_plain(
        path: &str,
        plain: String,
        crlf: bool,
        locked: Option<&'static str>,
        preview: bool,
    ) -> Buffer {
        let indent = indent(&plain);
        let mut edit = TextEdit::new(plain);
        edit.set_caret(0);
        Buffer {
            id: next_id(),
            path: path.to_owned(),
            edit,
            crlf,
            indent,
            locked,
            preview,
            scroll_x: Rc::default(),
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
    fn file_text(&self) -> Cow<'_, str> {
        if self.crlf {
            Cow::Owned(self.edit.text.replace('\n', "\r\n"))
        } else {
            Cow::Borrowed(&self.edit.text)
        }
    }

    fn read_disk(&mut self, text: &str, locked: Option<&'static str>) {
        let (crlf, plain) = plain_lines(text);
        // Saving a single line does not change how the next line will end.
        if !self.crlf || text.contains('\n') || self.edit.text != text {
            self.crlf = crlf;
        }
        self.locked = locked;
        self.set_plain(&plain);
    }

    pub(crate) fn follow(&mut self, source: &Buffer) {
        self.crlf = source.crlf;
        self.locked = source.locked;
        self.set_plain(&source.edit.text);
        self.edit.clear_history();
    }

    fn read_draft(&mut self, edits: &Edits) -> bool {
        if let Some(text) = edits.draft(&self.path) {
            // The draft of a plain buffer may contain a literal CR at
            // the end of a line. Only convert endings we encoded.
            if self.crlf {
                self.set_text(text);
            } else {
                self.set_plain(text);
            }
            return true;
        }
        false
    }

    /// Refresh just this tab, including a move onto an open, deleted destination.
    pub fn refresh(&mut self, edits: &mut Edits) {
        if self.read_draft(edits) {
            return;
        }
        let full = edits.root.join(&self.path);
        if !install::is_part(&full)
            && let Ok((text, locked)) = repo::read(&full)
        {
            edits.opened(&self.path, &text);
            self.read_disk(&text, locked);
        } else if let Some(text) = edits.text(&self.path) {
            self.set_text(text);
        } else {
            // Not on disk, or no more: what is typed from here on is unsaved.
            let text = self.text();
            edits.opened(&self.path, &text);
            self.set_text(&text);
        }
    }

    /// The text as the file holds it.
    pub fn text(&self) -> String {
        self.file_text().into_owned()
    }

    /// Takes in `text`, as an edit that can be undone.
    pub fn set_text(&mut self, text: &str) {
        let (_, plain) = plain_lines(text);
        self.set_plain(&plain);
    }

    /// Takes in `text`, with its lines already ending in line feeds, as an edit that can be undone.
    pub(crate) fn set_plain(&mut self, text: &str) {
        if self.edit.text == text {
            return;
        }
        let (range, with) = difference(&self.edit.text, text);
        let caret = self.edit.focus;
        // Past what differs, it stays with the text around it.
        let caret = if caret >= range.end {
            caret - range.len() + with.len()
        } else {
            caret
        };
        self.edit.set_selection(range.start, range.end);
        self.edit.insert(with);
        self.edit.set_caret(floor(text, caret));
    }

    /// Only the active side of a split owns undo and redo. Transfer on
    /// pane changes, leaving model identity, IME and selections in place.
    pub fn give_steps(&mut self, to: &mut Buffer) {
        if self.edit.move_plain_history_to(&mut to.edit) {
            CodeEditor::handoff_highlighting(&self.edit, &to.edit);
        }
    }

    /// The same file once more, to be open beside this.
    pub fn again(&self) -> Buffer {
        let mut b = Buffer::from_plain(
            &self.path,
            self.edit.text.clone(),
            self.crlf,
            self.locked,
            false,
        );
        b.shown = self.shown;
        b.edit.set_caret(self.edit.focus);
        b.scroll_x.set(self.scroll_x.get());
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
        self.scroll_x.set(0.0);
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
        tx.scroll_to_instant(self.scroll_x_key(), x, 0.0);
    }

    fn scroll_x_key(&self) -> String {
        format!("{}/{}", self.scroll_key(), HORIZONTAL.join("/"))
    }

    /// The editor's viewport, inside the box Rune puts around it for the scroll bar.
    pub fn scroll_key(&self) -> String {
        format!("{}/{}", self.key(), VIEWPORT.join("/"))
    }
}

/// Where Rune puts the viewport in an editor with a scroll bar.
const VIEWPORT: [&str; 2] = ["scroll-scroll-area", "scroll"];

const HORIZONTAL: [&str; 3] = ["body", "scroll-x-scroll-area", "scroll-x"];

/// Keeps both offsets without measuring all lines or drawing twice as a line grows.
fn scrolls(mut code: El, b: &Buffer) -> El {
    let mut at = &mut code;
    for (keys, offset, axis) in [
        (VIEWPORT.as_slice(), &b.scroll, 1),
        (HORIZONTAL.as_slice(), &b.scroll_x, 0),
    ] {
        let Some(viewport) = keys.iter().try_fold(at, |node, key| {
            node.children.iter_mut().find(|c| c.key_ref() == Some(key))
        }) else {
            debug_assert!(false, "Rune builds its editor differently");
            return code;
        };
        let to = offset.clone();
        *viewport = std::mem::replace(viewport, el())
            .chain_scroll_offset(move |pos: ScrollPos| to.set(pos.offset[axis].max(0.0)));
        at = viewport;
    }
    code
}

// Converting a mixed file to one convention would change untouched lines
// even in a read-only buffer. Keep its original bytes.
fn uses_crlf(text: &str) -> bool {
    text.contains("\r\n")
        && text
            .split_inclusive('\n')
            .all(|line| !line.ends_with('\n') || line.ends_with("\r\n"))
}

/// The text as the editor holds it, and whether to write CRLF.
fn plain_lines(text: &str) -> (bool, Cow<'_, str>) {
    if uses_crlf(text) {
        (true, Cow::Owned(text.replace("\r\n", "\n")))
    } else {
        (false, Cow::Borrowed(text))
    }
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
                tx.scroll_to_instant(b.scroll_x_key(), b.scroll_x.get(), 0.0);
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
            self.open
                .push(Buffer::from_edit(path, text, None, false, edits));
        }
    }

    /// Brings the open files up to date with `edits` and, where nothing is unsaved, the disk.
    pub fn refresh(&mut self, edits: &mut Edits) {
        for b in self.open.iter_mut().filter(|b| b.diff.is_none()) {
            b.refresh(edits);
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
        // The disk baseline is now shared. Advance the older view from
        // this same read before either pane can save against that baseline.
        let other = self
            .beside
            .as_mut()
            .and_then(|p| p.open.iter_mut().find(|b| b.path == path));
        let buffer = if let Some(b) = other {
            if !b.read_draft(&self.edits) {
                b.read_disk(&disk, locked);
            }
            Buffer::from_plain(path, b.edit.text.clone(), b.crlf, b.locked, true)
        } else {
            let text = self.edits.text(path).unwrap_or(&disk);
            Buffer::from_edit(path, text, locked, true, &self.edits)
        };
        Some(self.put_tab(buffer, replace))
    }

    /// Puts a new tab in place of the preview if that is to be `replace`d, or else beside the one
    /// that shows. Returns where.
    pub fn put_tab(&mut self, mut new: Buffer, replace: bool) -> usize {
        let open = &self.buffers.open;
        let passing = |b: &Buffer| b.preview && !self.is_dirty(b);
        let at = open.iter().position(|b| replace && passing(b));
        let open = &mut self.buffers.open;
        if let Some(other) = &mut self.beside {
            other.give_steps(&mut new);
        }
        if let Some(i) = at {
            if let Some(other) = &mut self.beside {
                other.receive_steps(&mut open[i]);
            }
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
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        b.preview = false;
        let path = b.path.clone();
        let became_clean = self.edits.changed_lines(&path, &b.edit.text, b.crlf);
        if became_clean {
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
pub fn editor(s: &State, p: &Buffers, [width, height]: [f32; 2], k: &Kit, scale: f32) -> El {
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
    let blame = history::blame_bar(s, p, b, width, k);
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
                        // Splitting one source file should not alternate two
                        // oversized lexer sessions and evict both on each frame.
                        let source = s
                            .buffers
                            .current()
                            .filter(|other| {
                                !in_use
                                    && other.path == b.path
                                    && other.diff.is_none()
                                    && other.shown == As::Source
                            })
                            .map(|other| &other.edit);
                        let code = code()
                            .height(height)
                            .build_for_panes(k, scale, source)
                            .key(b.key());
                        let code = scrolls(code, b);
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
                        .then(|| gutter::peek(s, b, [width, height], k))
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
    fn draft_recovery_keeps_crlf_while_a_line_has_no_breaks() {
        let mut b = Buffer::new("x", "a\r\nb\r\n", None, false);
        b.set_text("x");
        let mut split = b.again();
        split.edit.set_caret(1);
        split.edit.insert("\n");
        assert_eq!(split.text(), "x\r\n");
        let mut edits = Edits::default();
        edits.opened("x", "a\r\nb\r\n");
        edits.changed("x", "y".to_owned());
        let mut pane = Buffers::default();
        pane.adopt("x", &edits);
        pane.open[0].edit.set_caret(1);
        pane.open[0].edit.insert("\n");
        assert_eq!(pane.open[0].text(), "y\r\n");
    }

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
    fn setting_the_same_crlf_text_keeps_undo() {
        let mut b = Buffer::new("a", "a\r\nb\r\n", None, false);
        b.edit.set_caret(0);
        b.edit.insert("x");
        b.set_text("xa\r\nb\r\n");
        b.edit.undo();
        assert_eq!(b.text(), "a\r\nb\r\n");
    }

    #[test]
    fn refreshing_keeps_crlf_and_unsaved_text_until_it_matches_disk() {
        use std::fs;
        use std::sync::atomic::AtomicUsize;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "beak-crlf-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("a.txt");
        fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let mut edits = Edits::default();
        edits.root = root.clone();
        edits.opened("a.txt", "one\r\ntwo\r\n");
        let buffer = Buffer::new("a.txt", edits.text("a.txt").unwrap(), None, false);
        let mut buffers = Buffers {
            open: vec![buffer],
            active: 0,
            ..Default::default()
        };
        buffers.refresh(&mut edits);
        assert!(buffers.open[0].crlf);
        assert_eq!(buffers.open[0].text(), "one\r\ntwo\r\n");

        // Something else changes the file on disk.
        fs::write(&path, "one\r\nchanged\r\n").unwrap();
        buffers.refresh(&mut edits);
        assert_eq!(buffers.open[0].text(), "one\r\nchanged\r\n");
        assert_eq!(edits.disk("a.txt"), Some("one\r\nchanged\r\n"));
        assert!(!edits.is_unsaved("a.txt"));

        // Typing keeps the old disk text and both sides of a file can stay clean.
        buffers.open[0].edit.set_caret(0);
        buffers.open[0].edit.insert("typed\n");
        let typed = buffers.open[0].file_text().into_owned();
        assert!(!edits.changed_ref("a.txt", &typed));
        assert_eq!(edits.draft("a.txt"), Some(typed.as_str()));
        fs::write(&path, "outside\r\n").unwrap();
        buffers.refresh(&mut edits);
        assert_eq!(buffers.open[0].text(), typed);
        assert_eq!(edits.draft("a.txt"), Some(typed.as_str()));
        assert_eq!(edits.disk("a.txt"), Some("one\r\nchanged\r\n"));

        // Typing back to the disk text clears it and then takes the file as it is now.
        buffers.open[0].set_text("one\r\nchanged\r\n");
        let plain = buffers.open[0].file_text().into_owned();
        assert!(edits.changed_ref("a.txt", &plain));
        assert!(!edits.is_unsaved("a.txt"));
        buffers.refresh(&mut edits);
        assert_eq!(buffers.open[0].text(), "outside\r\n");
        assert_eq!(edits.disk("a.txt"), Some("outside\r\n"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refreshing_a_split_leaves_no_side_stale() {
        use std::fs;
        use std::path::PathBuf;
        use std::sync::atomic::AtomicUsize;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root: PathBuf = std::env::temp_dir().join(format!(
            "beak-split-refresh-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("a.txt");
        fs::write(&path, "one\n").unwrap();
        let mut edits = Edits::default();
        edits.root = root.clone();
        edits.opened("a.txt", "one\n");
        let mut left = Buffers {
            open: vec![Buffer::new("a.txt", "one\n", None, false)],
            active: 0,
            ..Default::default()
        };
        let mut right = Buffers {
            open: vec![Buffer::new("a.txt", "one\n", None, false)],
            active: 0,
            ..Default::default()
        };

        fs::write(&path, "two\r\n").unwrap();
        left.refresh(&mut edits);
        assert_eq!(left.open[0].text(), "two\r\n");
        assert_eq!(edits.disk("a.txt"), Some("two\r\n"));
        // The draft already holds the new disk text; the other side still has to take it.
        right.refresh(&mut edits);
        assert_eq!(right.open[0].text(), "two\r\n");
        assert!(right.open[0].crlf);

        fs::write(&path, "three\n").unwrap();
        left.refresh(&mut edits);
        right.refresh(&mut edits);
        assert_eq!(left.open[0].text(), "three\n");
        assert_eq!(right.open[0].text(), "three\n");
        assert!(!left.open[0].crlf && !right.open[0].crlf);
        let _ = fs::remove_dir_all(&root);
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
        let view = |tabs: &Buffers, _: &mut rune::Cx<Buffers>| {
            let b = tabs.current().unwrap();
            let code = CodeEditor::new(&b.edit).scroll_bar(true).height(100.0);
            scrolls(code.build(&theme::kit()).key(b.key()), b)
        };
        let b = Buffer::new("a", &("line".repeat(60) + "\n").repeat(99), None, false);
        let tabs = Buffers {
            open: vec![b],
            ..Default::default()
        };
        let mut rt = rune::Runtime::new(tabs, view, (200.0, 100.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        let left = |rt: &rune::Runtime<Buffers>| {
            rt.elements()
                .into_iter()
                .find(|e| e.path.ends_with("/code-pane"))
                .expect("editor body")
                .rect[0]
        };
        let start = left(&rt);
        rt.update(|tabs, tx| {
            let b = tabs.current().unwrap();
            tx.scroll_to_instant(b.scroll_key(), 0.0, 55.0);
            tx.scroll_to_instant(b.scroll_x_key(), 157.0, 0.0);
        });
        rt.frame(0.0);
        let b = rt.state.current().unwrap();
        assert_eq!(b.scroll.get(), 55.0);
        assert_eq!(b.scroll_x.get(), 157.0);
        let saved = b.again();
        assert_eq!(saved.scroll_x.get(), 157.0);
        assert_eq!(start - left(&rt), 157.0);
        rt.update(|tabs, tx| {
            tx.scroll_to_instant(tabs.current().unwrap().scroll_x_key(), 0.0, 0.0);
        });
        rt.frame(0.0);
        assert_eq!(left(&rt), start);
        assert_eq!(saved.scroll_x.get(), 157.0);
        rt.update(move |tabs, tx| {
            tabs.current().unwrap().scroll_x.set(saved.scroll_x.get());
            tabs.restore_scroll(tx);
        });
        rt.frame(0.0);
        assert_eq!(start - left(&rt), 157.0);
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
