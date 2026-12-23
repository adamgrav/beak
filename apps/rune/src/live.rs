//! Markdown edited as it reads. The text stays the file's own: marks like `**` are hidden until
//! the caret is at them, and nothing is rewritten.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use rune::{
    El, Key, KeyEvent, LineFill, LineLayout, ScrollSpec, Span, TextEdit, TextHighlight, TextStyle,
    Tx, col, text_input,
};
use rune_kit::Kit;
use rune_kit::headless::TextField;
use rune_kit::syntax::Highlighter;
use rune_markdown::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag};

use crate::State;
use crate::buffers::Buffer;
use crate::files::shown;
use crate::markdown::{self, WIDTH, front_matter};
use crate::theme::{self, CODE_CHAR_W, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};

const CODE_BG: &str = "#262626";
const PAD: f32 = 12.0;
const NOWRAP: LineLayout = LineLayout {
    first_line_x: 0.0,
    wrap_x: 0.0,
    nowrap: true,
};
/// A line as wide as the page.
static RULE: LazyLock<String> = LazyLock::new(|| "\u{2500}".repeat(104));

/// Text that is left out, or shown as something else, until the selection touches `near`.
#[derive(Debug, PartialEq)]
struct Mark {
    range: Range<usize>,
    shown_as: &'static str,
    near: Range<usize>,
}

/// A block that is drawn as it reads, in place of its source until the selection touches it.
#[derive(Debug, PartialEq)]
struct Drawn {
    range: Range<usize>,
    /// Whether it stays under its source while that shows.
    stays: bool,
    /// Where the caret goes in it, unless a place in it was pressed.
    into: usize,
}

impl Drawn {
    fn touches(&self, (a, b): (usize, usize)) -> bool {
        a <= self.range.end && self.range.start <= b
    }

    /// What to leave out for it: its lines, or all but an empty one for it to hang from.
    fn hidden(&self, text: &str) -> Range<usize> {
        let end = self.range.end + usize::from(self.range.start > 0);
        self.range.start..end.min(text.len())
    }
}

/// How a text looks, whatever is selected.
#[derive(Default)]
pub struct Page {
    text: String,
    marks: Vec<Mark>,
    spans: Vec<Span>,
    fills: Vec<LineFill>,
    lines: Vec<LineLayout>,
    /// The code in each fenced block.
    code: Vec<Range<usize>>,
    /// Where each block of the page starts.
    pub blocks: Vec<usize>,
    drawn: Vec<Drawn>,
    /// The lines that say where links by name lead, which a block drawn alone needs too.
    names: String,
}

/// The page last drawn, for as long as the text stays the same.
#[derive(Clone, Default)]
pub struct Cache {
    page: RefCell<Rc<Page>>,
    /// How high each source is when drawn. Rune takes long to find out.
    heights: Rc<RefCell<HashMap<String, f32>>>,
}

impl Cache {
    pub fn page(&self, text: &str, k: &Kit) -> Rc<Page> {
        if self.page.borrow().text != text {
            self.page.replace(Rc::new(Page::new(text, k)));
        }
        self.page.borrow().clone()
    }
}

/// An element that is still open, and what of it is inside its marks.
struct Open<'a> {
    tag: Tag<'a>,
    range: Range<usize>,
    inner: Option<Range<usize>>,
}

/// The start of the line that `at` is in.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The end of the line that `at` is in, before its line break.
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// The lines of `text` in `range`.
fn lines(text: &str, range: Range<usize>) -> impl Iterator<Item = Range<usize>> {
    let mut at = range.start;
    std::iter::from_fn(move || {
        (at < range.end).then(|| {
            let line = at..line_end(text, at);
            at = line.end + 1;
            line
        })
    })
}

/// The marker of the list item in `line`, with the space after it.
struct Marker {
    /// Where the marker starts, after the indentation.
    at: usize,
    /// Its length, as in `-` or `10.`.
    len: usize,
    /// Where the text begins.
    end: usize,
}

fn marker(line: &str) -> Option<Marker> {
    let at = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[at..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let len = match rest.as_bytes().get(digits)? {
        b'-' | b'*' | b'+' if digits == 0 => 1,
        b'.' | b')' if (1..10).contains(&digits) => digits + 1,
        _ => return None,
    };
    let after = &rest[len..];
    let space = after.len() - after.trim_start_matches(' ').len();
    (space > 0).then_some(Marker {
        at,
        len,
        end: at + len + space,
    })
}

/// A page in the making.
struct Reader<'a> {
    text: &'a str,
    /// Where each line starts.
    starts: Vec<usize>,
    page: Page,
    /// Whether the paragraph has pictures, and whether it has anything else.
    pictures: bool,
    words: bool,
}

impl Page {
    fn new(text: &str, k: &Kit) -> Page {
        let starts = text.match_indices('\n').map(|(i, _)| i + 1);
        let mut page = Reader {
            text,
            starts: std::iter::once(0).chain(starts).collect(),
            page: Page::default(),
            pictures: false,
            words: false,
        };
        let front = front_matter(text).unwrap_or(0);
        if front > 0 {
            page.code(0..text[..front].trim_end().len(), Some("yaml"), k);
        }
        let options = [
            Options::ENABLE_TABLES,
            Options::ENABLE_STRIKETHROUGH,
            Options::ENABLE_TASKLISTS,
            Options::ENABLE_AUTOLINKS,
        ];
        let options = options.into_iter().fold(Options::empty(), Options::union);
        let mut open: Vec<Open> = Vec::new();
        for (event, range) in Parser::new_ext(&text[front..], options).into_offset_iter() {
            let range = range.start + front..range.end + front;
            if let Event::End(_) = event {
                if let Some(closed) = open.pop() {
                    let quoted = open.iter().any(|o| matches!(o.tag, Tag::BlockQuote(_)));
                    page.element(&closed, quoted, k);
                    if open.is_empty() {
                        page.draw(&closed);
                    }
                }
                continue;
            }
            if open.is_empty() {
                page.page.blocks.push(line_start(text, range.start));
            }
            if let Some(o) = open.last_mut() {
                let from = o.inner.as_ref().map_or(range.start, |i| i.start);
                o.inner = Some(from..range.end);
            }
            let pictured = open.iter().any(|o| matches!(o.tag, Tag::Image { .. }));
            match &event {
                Event::Start(Tag::Paragraph) => (page.pictures, page.words) = (false, false),
                Event::Start(Tag::Image { .. }) => page.pictures = true,
                Event::Text(text) => page.words |= !pictured && !text.trim().is_empty(),
                Event::Start(_) | Event::SoftBreak | Event::HardBreak => {}
                _ => page.words |= !pictured,
            }
            match event {
                Event::Start(tag) => open.push(Open {
                    tag,
                    range,
                    inner: None,
                }),
                Event::Code(_) => {
                    let ticks = text[range.clone()].bytes().take_while(|b| *b == b'`');
                    let ticks = ticks.count();
                    page.around(&range, range.start + ticks..range.end - ticks);
                    page.style(&range, |s| s.mono().size(12.5).bg(hex(CODE_BG), 2.0));
                }
                Event::Rule => page.rule(range),
                Event::TaskListMarker(done) => {
                    // With the `- ` before it, which its item has made a bullet of.
                    page.hide(
                        range.clone(),
                        if done { "\u{2611}" } else { "\u{2610}" },
                        None,
                    );
                }
                Event::Html(_) | Event::InlineHtml(_) => {
                    page.style(&range, |s| s.mono().size(12.5).color(hex(MUTED)));
                }
                _ => {}
            }
        }
        // Typing would lag with this much in a text field.
        const ROOM: usize = 8 << 20;
        if page.page.drawn.len() * text.len() > ROOM {
            page.page.drawn.clear();
        }
        let named = |l: &&str| l.trim_start().starts_with('[') && l.contains("]:");
        Page {
            text: text.to_owned(),
            names: text.lines().filter(named).collect::<Vec<_>>().join("\n"),
            ..page.page
        }
    }
}

impl Reader<'_> {
    fn style(&mut self, range: &Range<usize>, with: impl Fn(Span) -> Span) {
        if !range.is_empty() {
            self.page
                .spans
                .push(with(Span::new(range.start, range.end)));
        }
    }

    /// Has the block drawn if Rune's text field can't show it as it reads.
    fn draw(&mut self, o: &Open) {
        let source = self.text[o.range.clone()].trim_end();
        let stays = match &o.tag {
            Tag::Table(_) => false,
            Tag::Paragraph => self.pictures && !self.words,
            Tag::HtmlBlock => {
                if markdown::without_html(source).trim().is_empty() {
                    return;
                }
                false
            }
            Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                info.split([' ', ',']).next() == Some("mermaid")
            }
            _ => return,
        };
        if stays || !matches!(o.tag, Tag::Paragraph | Tag::CodeBlock(_)) {
            let range = o.range.start..o.range.start + source.len();
            let into = match o.tag {
                // Before the `)`, as around it the picture would stop being alone.
                Tag::Paragraph => range.end - 1,
                Tag::CodeBlock(_) => (line_end(self.text, range.start) + 1).min(range.end),
                _ => range.start,
            };
            self.page.drawn.push(Drawn { range, stays, into });
        }
    }

    fn hide(&mut self, range: Range<usize>, shown_as: &'static str, near: Option<Range<usize>>) {
        if !range.is_empty() {
            self.page.marks.push(Mark {
                near: near.unwrap_or_else(|| range.clone()),
                range,
                shown_as,
            });
        }
    }

    /// Hides what of `outer` is not in `inner`.
    fn around(&mut self, outer: &Range<usize>, inner: Range<usize>) {
        if outer.start <= inner.start && inner.start < inner.end && inner.end <= outer.end {
            self.hide(outer.start..inner.start, "", Some(outer.clone()));
            self.hide(inner.end..outer.end, "", Some(outer.clone()));
        }
    }

    /// Which line `at` is in.
    fn line(&self, at: usize) -> usize {
        self.starts.partition_point(|s| *s <= at) - 1
    }

    fn layout(&mut self, at: usize, layout: LineLayout) {
        let line = self.line(at);
        if self.page.lines.len() <= line {
            self.page.lines.resize(line + 1, LineLayout::default());
        }
        let old = &mut self.page.lines[line];
        old.first_line_x += layout.first_line_x;
        old.wrap_x += layout.wrap_x;
        old.nowrap |= layout.nowrap;
    }

    fn element(&mut self, o: &Open, quoted: bool, k: &Kit) {
        let trimmed = self.text[o.range.clone()].trim_end().len();
        let range = o.range.start..o.range.start + trimmed;
        let sides = |n: usize| range.start + n..range.end.saturating_sub(n);
        match &o.tag {
            Tag::Heading { level, .. } => {
                let size = match level {
                    HeadingLevel::H1 => 26.0,
                    HeadingLevel::H2 => 20.0,
                    HeadingLevel::H3 => 17.0,
                    HeadingLevel::H4 => 15.0,
                    _ => 14.0,
                };
                let muted = *level == HeadingLevel::H6;
                let color = hex(if muted { MUTED } else { TEXT });
                let first = range.start..line_end(self.text, range.start).min(range.end);
                self.style(&first, |s| s.size(size).bold().color(color));
                let Some(inner) = o.inner.clone() else {
                    return;
                };
                if self.text[range.clone()].starts_with('#') {
                    self.around(&range, inner);
                } else {
                    // The line of `=` or `-` under it.
                    let under = line_start(self.text, range.end)..range.end;
                    self.style(&under, |s| s.color(hex(MUTED)));
                }
            }
            Tag::Strong => {
                self.around(&range, sides(2));
                self.style(&range, Span::bold);
            }
            Tag::Emphasis => {
                self.around(&range, sides(1));
                self.style(&range, Span::italic);
            }
            Tag::Strikethrough => {
                let tildes = self.text[range.clone()].bytes();
                self.around(&range, sides(tildes.take_while(|b| *b == b'~').count()));
                self.style(&range, |s| s.color(hex(MUTED)));
            }
            Tag::Link { .. } => {
                if let Some(inner) = o.inner.clone() {
                    self.around(&range, inner);
                }
                self.style(&range, |s| s.color(hex(MODIFIED)));
            }
            Tag::Image { .. } => {
                if let Some(inner) = o.inner.clone() {
                    self.around(&range, inner);
                }
                self.style(&range, |s| s.color(hex(MUTED)));
            }
            Tag::Item => self.item(range),
            Tag::BlockQuote(_) if !quoted => self.quote(range),
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split([' ', ',']).next(),
                    CodeBlockKind::Indented => None,
                };
                self.fenced(range, lang.filter(|l| !l.is_empty()), k);
            }
            Tag::Table(_) => {
                self.style(&range, |s| s.mono().size(12.5));
                for line in lines(self.text, range) {
                    self.layout(line.start, NOWRAP);
                }
            }
            Tag::TableHead => self.style(&range, Span::bold),
            _ => {}
        }
    }

    /// A list item, whose marker is as wide as it is in the source, so that nothing moves.
    fn item(&mut self, range: Range<usize>) {
        let line = line_start(self.text, range.start)..line_end(self.text, range.start);
        // In a quote, or on the line of the item around it.
        let before = &self.text[line.start..range.start];
        let from = if before.trim().is_empty() {
            line.start
        } else {
            range.start
        };
        let Some(m) = marker(&self.text[from..line.end]) else {
            return;
        };
        let (at, end) = (from + m.at, from + m.end);
        self.style(&(from..end), |s| s.mono().size(13.0));
        self.style(&(at..end), |s| s.color(hex(MUTED)));
        if m.len == 1 {
            self.page.marks.push(Mark {
                range: at..at + 1,
                shown_as: "\u{2022}",
                // The same width, so there is no need to show it.
                near: usize::MAX..usize::MAX,
            });
        }
        if from == line.start {
            let wrap_x = self.text[from..end].chars().count() as f32 * CODE_CHAR_W;
            let layout = LineLayout {
                wrap_x,
                ..LineLayout::default()
            };
            self.layout(from, layout);
        }
        // The lines it goes on over are indented as far as its text.
        for line in lines(self.text, (line.end + 1).min(range.end)..range.end) {
            let text = &self.text[line.clone()];
            let indent = text.len() - text.trim_start_matches(' ').len();
            let at = self.line(line.start);
            let done = self.page.lines.get(at).is_some_and(|l| !l.is_default());
            if indent > 0 && !done {
                self.style(&(line.start..line.start + indent), |s| s.mono().size(13.0));
                let layout = LineLayout {
                    wrap_x: indent as f32 * CODE_CHAR_W,
                    ..LineLayout::default()
                };
                self.layout(line.start, layout);
            }
        }
    }

    fn quote(&mut self, range: Range<usize>) {
        const INDENT: f32 = 16.0;
        let start = line_start(self.text, range.start);
        self.page
            .fills
            .push(LineFill::new(start, range.end).left_bar(3.0, hex("#404040")));
        self.style(&(start..range.end), |s| s.color(hex(MUTED)));
        for line in lines(self.text, start..range.end) {
            let marks = self.text[line.clone()].trim_start_matches([' ', '>']).len();
            self.hide(line.start..line.end - marks, "", Some(line.clone()));
            let layout = LineLayout {
                first_line_x: INDENT,
                wrap_x: INDENT,
                nowrap: false,
            };
            self.layout(line.start, layout);
        }
    }

    fn fenced(&mut self, range: Range<usize>, lang: Option<&str>, k: &Kit) {
        let first = range.start..line_end(self.text, range.start).min(range.end);
        let fence = self.text[first.clone()].trim_start_matches(' ');
        if !fence.starts_with(['`', '~']) {
            self.code(range, lang, k);
            return;
        }
        let last = line_start(self.text, range.end)..range.end;
        let closing = self.text[last.clone()].trim();
        let closed = last.start > first.start && closing.starts_with(&fence[..3]);
        let end = if closed { last.start } else { range.end };
        let inner = (first.end + 1).min(end)..end;
        let colors = Highlighter::builtin().highlight(lang, &self.text[inner.clone()]);
        if !self.text[inner.clone()].trim().is_empty() {
            self.page.code.push(inner.clone());
        }
        self.code(range.clone(), None, k);
        self.page
            .spans
            .extend(theme::syntax(k).spans(&colors, inner.start));
        self.style(&first, |s| s.color(hex(MUTED)));
        self.hide(first, "", Some(range.clone()));
        if closed {
            self.style(&last, |s| s.color(hex(MUTED)));
            // Not empty, for the ground to reach below it.
            self.hide(last, " ", Some(range));
        }
    }

    /// Lines of code on a ground of their own.
    fn code(&mut self, range: Range<usize>, lang: Option<&str>, k: &Kit) {
        self.style(&range, |s| s.mono().size(12.5));
        if lang.is_some() {
            let colors = Highlighter::builtin().highlight(lang, &self.text[range.clone()]);
            self.page
                .spans
                .extend(theme::syntax(k).spans(&colors, range.start));
        }
        self.page
            .fills
            .push(LineFill::new(range.start, range.end).bg(hex(PANEL)));
        for line in lines(self.text, range) {
            let layout = LineLayout {
                first_line_x: PAD,
                wrap_x: PAD,
                nowrap: false,
            };
            self.layout(line.start, layout);
        }
    }

    fn rule(&mut self, range: Range<usize>) {
        let end = range.start + self.text[range.clone()].trim_end().len();
        self.style(&(range.start..end), |s| s.color(hex(SEPARATOR)));
        self.layout(range.start, NOWRAP);
        self.hide(range.start..end, &RULE, None);
    }
}

impl Page {
    /// Where the caret goes in a drawn block, if that is the line below or above `at`.
    fn enter_drawn(&self, at: usize, down: bool) -> Option<usize> {
        let near = if down {
            line_end(&self.text, at) + 1
        } else {
            line_start(&self.text, at).checked_sub(1)?
        };
        let within = |r: &Range<usize>, at| r.start <= at && at <= r.end;
        let mut drawn = self.drawn.iter().map(|d| &d.range);
        let range = drawn.find(|r| within(r, near) && !within(r, at))?;
        Some(if down {
            near
        } else {
            line_start(&self.text, range.end)
        })
    }

    /// The marks to leave out while `selected` is, and those to show as something else.
    fn hidden(&self, selected: Option<(usize, usize)>) -> (Vec<Range<usize>>, Vec<Shown>) {
        let near = |m: &&Mark| {
            let touches = |(a, b): (usize, usize)| a <= m.near.end && m.near.start <= b;
            !selected.is_some_and(touches)
        };
        let (gone, other): (Vec<_>, Vec<_>) = self
            .marks
            .iter()
            .filter(near)
            .partition(|m| m.shown_as.is_empty());
        (
            gone.into_iter().map(|m| m.range.clone()).collect(),
            other
                .into_iter()
                .map(|m| (m.range.clone(), m.shown_as))
                .collect(),
        )
    }
}

type Shown = (Range<usize>, &'static str);

pub fn scroll_key(path: &str) -> String {
    format!("live {path}")
}

fn match_key(i: usize) -> String {
    format!("match {i}")
}

/// Scrolls to match `i` of the search in the file at `path`, if it is out of sight.
/// What finds the caret's place.
pub const PLACE: &str = "place";

pub fn reveal(path: &str, i: usize, tx: &mut Tx) {
    tx.scroll_center_highlight_unless_visible_in(scroll_key(path), "text", match_key(i));
}

pub fn view(s: &State, b: &Buffer, height: f32, k: &Kit) -> El {
    let page = b.live.page(&b.edit.text, k);
    // Without the caret in it, the page reads as it would elsewhere. A match may be in a mark.
    let selected = (b.edit.focused || s.find.open).then(|| b.edit.range());
    let (mut gone, shown_as) = page.hidden(selected);
    let source_shows = |d: &Drawn| selected.is_some_and(|s| d.touches(s));
    let covered = |at: usize| {
        let mut drawn = page.drawn.iter();
        drawn.any(|d| d.range.contains(&at) && !source_shows(d))
    };
    gone.extend(
        page.drawn
            .iter()
            .filter(|d| !source_shows(d))
            .map(|d| d.hidden(&b.edit.text)),
    );
    let found = s.buffers.marks.found(b.edit.range()).enumerate();
    let found = found.map(|(i, (hit, on))| k.find_highlight(hit, on).key(match_key(i)));
    let spot = |at: usize, key: String| {
        let end = b.edit.text[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8());
        TextHighlight::new(at..end, hex(TEXT).alpha(0.0)).key(key)
    };
    let caret = spot(b.edit.range().0, PLACE.to_owned());
    let style = TextStyle {
        size: 14.0,
        line_height: 23.0,
        weight: 400.0,
        ..k.ty.ui
    };
    let area = text_input(&b.edit, style)
        .key("text")
        .label(shown(&b.path).to_owned())
        .color(hex(TEXT))
        .caret(hex(TEXT), k.selection())
        .w_full()
        .wrap_anywhere()
        .return_inserts_newline(true)
        .line_home_end(true)
        .conceal(gone)
        .replace_ranges(shown_as)
        .line_layouts(page.lines.clone())
        .line_fills(
            page.fills
                .iter()
                .copied()
                .filter(|f| !covered(f.start as usize)),
        )
        .spans(page.spans.clone())
        .text_highlights(found.chain([caret]))
        .on_edit_opt(|s: &mut State| s.buffers.current_mut().map(|b| &mut b.edit));
    // Each hangs from the line of its fence, taking next to no room of its own.
    // Rune takes longer over each the longer the text, so a long one has only those by the caret.
    const ROOM: usize = 1 << 20;
    let code = page.code.iter().enumerate();
    let mut code: Vec<_> = code.filter(|(_, code)| !covered(code.start)).collect();
    let at = b.edit.range().0;
    code.sort_by_key(|(_, code)| code.start.abs_diff(at).min(code.end.abs_diff(at)));
    code.truncate((ROOM / b.edit.text.len().max(1)).max(1));
    let area = code.into_iter().fold(area, |area, (i, code)| {
        let source = b.edit.text[code.clone()].trim_end_matches('\n');
        let button = s.copies.button(i, source, k);
        let button = button.pin(None, Some(-20.0), Some(6.0), None);
        let hung = col().key(format!("copy-{i}")).child(button);
        area.line_widget(code.start - 1, 0.5, hung)
    });
    let drawn = page.drawn.iter().enumerate();
    let drawn = drawn.filter(|(_, d)| d.stays || !source_shows(d));
    let area = drawn.fold(area, |area, (i, d)| {
        let source = format!("{}\n\n{}", &b.edit.text[d.range.clone()], page.names);
        let key = format!("drawn-{i}");
        let (under, range, into) = (key.clone(), d.range.clone(), d.into);
        let known = b.live.heights.borrow().get(&source).copied();
        let reads = markdown::reader(s, b, &source, k).build(k);
        let heights = b.live.heights.clone();
        let reads = col().w_full().child(reads.w_full());
        let reads = reads.on_layout_tx(move |_: &mut State, [_, _, _, height], tx| {
            let mut heights = heights.borrow_mut();
            if heights.get(&source) == Some(&height) {
                tx.live_only();
                return;
            }
            // Of what was typed on the way here, most is not coming back.
            if heights.len() > 1000 {
                heights.clear();
            }
            heights.insert(source.clone(), height);
        });
        let block =
            col()
                .key(key)
                .w_full()
                .child(reads)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.edit_drawn(under.clone(), range.clone(), into, tx);
                });
        let at = if source_shows(d) {
            d.range.end
        } else {
            d.range.start.saturating_sub(1)
        };
        match known {
            Some(height) => area.line_widget(at, height, block),
            None => area.line_widget_auto(at, block),
        }
    });
    let area = TextField::wrap(area)
        .read_only(b.locked.is_some())
        .on_key(|s: &mut State, ev, tx| s.live_key(ev, tx))
        .on_change(|s: &mut State, _: &mut Tx| s.typed())
        .build();
    let scroll = b.live_scroll.clone();
    col()
        .key(scroll_key(&b.path))
        .w_full()
        .h(height)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |at| scroll.set(at.offset[1]))
        .child(
            col()
                .w_full()
                .px(40.0)
                .pt(28.0)
                .pb(80.0)
                .items_center()
                .child(col().w_full().max_w(WIDTH).clip_x().child(area)),
        )
}

/// Return in a list begins the next item. In an empty one it goes up a level or ends the list.
fn new_line(edit: &mut TextEdit) -> bool {
    let (a, b) = edit.range();
    let line = line_start(&edit.text, a)..line_end(&edit.text, a);
    let text = &edit.text[line.clone()];
    let Some(m) = marker(text) else {
        return false;
    };
    if a != b || a < line.start + m.end {
        return false;
    }
    let (rest, task) = match &text[m.end..] {
        t if ["[ ] ", "[x] ", "[X] "].iter().any(|b| t.starts_with(b)) => (&t[4..], "[ ] "),
        t => (t, ""),
    };
    if rest.trim().is_empty() && m.at > 0 {
        return indent(edit, true);
    }
    if rest.trim().is_empty() {
        edit.set_selection(line.start, line.end);
        edit.insert("");
        return true;
    }
    let mark = &text[m.at..m.at + m.len];
    let next = match mark[..m.len - 1].parse::<u32>() {
        Ok(n) => format!("{}{}", n + 1, &mark[m.len - 1..]),
        Err(_) => mark.to_owned(),
    };
    let space = &text[m.at + m.len..m.end];
    let insert = format!("\n{}{next}{space}{task}", &text[..m.at]);
    edit.insert(&insert);
    true
}

/// Moves the list item at the caret in or out by a level.
fn indent(edit: &mut TextEdit, out: bool) -> bool {
    let (a, b) = edit.range();
    let line = line_start(&edit.text, a)..line_end(&edit.text, a);
    let Some(m) = marker(&edit.text[line.clone()]) else {
        return false;
    };
    if b > line.end {
        return false;
    }
    let width = m.len + 1;
    if out {
        let less = width.min(m.at);
        if less > 0 {
            edit.set_selection(line.start, line.start + less);
            edit.insert("");
        }
        let back = |i: usize| i.saturating_sub(less).max(line.start);
        edit.set_selection(back(a), back(b));
    } else {
        edit.set_caret(line.start);
        edit.insert(&" ".repeat(width));
        edit.set_selection(a + width, b + width);
    }
    true
}

impl State {
    fn live_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let m = ev.mods;
        if ev.key == Key::Escape && !self.find.open {
            self.read_here(tx);
            return true;
        }
        let Some(b) = self.buffers.current_mut().filter(|b| b.locked.is_none()) else {
            return false;
        };
        if m.ctrl || m.alt || m.cmd {
            return false;
        }
        let done = match ev.key {
            // The caret would step over a block that is drawn.
            Key::Up | Key::Down if !m.shift => {
                let page = b.live.page(&b.edit.text, &theme::kit());
                let (from, to) = b.edit.range();
                let into = page
                    .enter_drawn(from, ev.key == Key::Down)
                    .filter(|_| from == to);
                if let Some(at) = into {
                    b.edit.set_caret(at);
                }
                return into.is_some();
            }
            Key::Enter if !m.shift => new_line(&mut b.edit),
            Key::Tab => {
                if !indent(&mut b.edit, m.shift) && !m.shift {
                    b.edit.insert("    ");
                }
                true
            }
            _ => false,
        };
        if done {
            self.typed();
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` as it shows with `selected`.
    fn shows(text: &str, selected: Option<(usize, usize)>) -> String {
        let (gone, other) = Page::new(text, &theme::kit()).hidden(selected);
        let gone = gone.into_iter().map(|r| (r, ""));
        let mut all: Vec<_> = gone.chain(other).collect();
        all.sort_by_key(|(r, _)| r.start);
        let mut out = text.to_owned();
        for (range, with) in all.into_iter().rev() {
            out.replace_range(range, with);
        }
        out
    }

    #[test]
    fn hides_marks_away_from_the_caret() {
        for (text, want) in [
            ("# One #\n\ntwo", "One\n\ntwo"),
            ("**a** _b_ ~~c~~ `d` ***e***", "a b c d e"),
            ("[a](b) <https://c> https://d", "a https://c https://d"),
            ("[**a**](b)", "a"),
            ("- a\n  - b\n1. c", "\u{2022} a\n  \u{2022} b\n1. c"),
            ("> a\n> b\nc", "a\nb\nc"),
            ("```rust\nlet x;\n```\n", "\nlet x;\n \n"),
            ("---\na: b\n---\n**c**", "---\na: b\n---\nc"),
            ("2 * 3 ** a", "2 * 3 ** a"),
            ("caf\u{e9} **\u{e9}**", "caf\u{e9} \u{e9}"),
            ("#", "#"),
            ("```", ""),
        ] {
            assert_eq!(shows(text, None), want);
        }
    }

    #[test]
    fn draws_tables_pictures_and_diagrams() {
        let drawn = |text: &str| {
            let page = Page::new(text, &theme::kit());
            let drawn = page.drawn.iter();
            let drawn = drawn.map(|d| (text[d.range.clone()].to_owned(), d.stays));
            drawn.collect::<Vec<_>>()
        };
        let table = "| a |\n| --- |\n| b |";
        assert_eq!(
            drawn(&format!("x\n\n{table}\n\ny")),
            [(table.into(), false)]
        );
        for alone in [
            "![a](b.png)",
            "[![a](b)](c) ![d](e)",
            "```mermaid\npie\n```",
        ] {
            assert_eq!(drawn(alone), [(alone.into(), true)]);
        }
        let image = "<img src=\"a.png\">";
        assert_eq!(drawn(image), [(image.into(), false)]);
        for not in [
            "a ![b](c)",
            "- ![a](b)",
            "<!-- a -->",
            "```rust\n```",
            "`a` ![b](c)",
        ] {
            assert_eq!(drawn(not), []);
        }
    }

    #[test]
    fn goes_into_what_is_drawn() {
        let text = "a\n\n| b |\n| --- |\n| c |\n\nd";
        let page = Page::new(text, &theme::kit());
        let (first, last) = (3, text.find("| c").unwrap());
        assert_eq!(page.enter_drawn(2, true), Some(first));
        assert_eq!(page.enter_drawn(0, true), None);
        assert_eq!(page.enter_drawn(first, true), None);
        assert_eq!(page.enter_drawn(text.len() - 2, false), Some(last));
        assert_eq!(page.enter_drawn(0, false), None);
        assert_eq!(page.enter_drawn(text.len(), true), None);
    }

    #[test]
    fn shows_marks_at_the_caret() {
        let text = "**a** _b_";
        assert_eq!(shows(text, Some((3, 3))), "**a** b");
        assert_eq!(shows(text, Some((5, 5))), "**a** b");
        assert_eq!(shows(text, Some((7, 7))), "a _b_");
        assert_eq!(shows(text, Some((0, 9))), text);
        assert_eq!(shows("> a\n> b", Some((3, 3))), "> a\nb");
    }

    fn typed(text: &str, at: usize, f: impl Fn(&mut TextEdit) -> bool) -> Option<String> {
        let mut edit = TextEdit::new(text);
        edit.set_caret(at);
        f(&mut edit).then(|| {
            let mut out = edit.text.clone();
            out.insert(edit.focus, '|');
            out
        })
    }

    #[test]
    fn return_goes_on_with_a_list() {
        let at_end = |text: &str| typed(text, text.len(), new_line);
        assert_eq!(at_end("- a").as_deref(), Some("- a\n- |"));
        assert_eq!(at_end("  9. a").as_deref(), Some("  9. a\n  10. |"));
        assert_eq!(at_end("- [x] a").as_deref(), Some("- [x] a\n- [ ] |"));
        assert_eq!(at_end("- a\n- ").as_deref(), Some("- a\n|"));
        assert_eq!(at_end("- a\n  - ").as_deref(), Some("- a\n- |"));
        assert_eq!(at_end("a - b"), None);
        assert_eq!(typed("- a", 0, new_line), None);
    }

    #[test]
    fn tab_moves_a_list_item() {
        let tab = |text: &str, out| typed(text, text.len(), |e| indent(e, out));
        assert_eq!(tab("- a", false).as_deref(), Some("  - a|"));
        assert_eq!(tab("1. a", false).as_deref(), Some("   1. a|"));
        assert_eq!(tab("  - a", true).as_deref(), Some("- a|"));
        assert_eq!(tab("- a", true).as_deref(), Some("- a|"));
        assert_eq!(tab("a", false), None);
    }
}
