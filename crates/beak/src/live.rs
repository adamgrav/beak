//! A Markdown file as it reads, to edit in place. The text stays the file's own: marks like `**`
//! are hidden until the caret is at them, and nothing is rewritten.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use rune::{
    Color, Cursor, El, InputPress, Key, KeyEvent, LineFill, LineLayout, MultiCaretClick,
    ScrollSpec, Span, TextEdit, TextHighlight, TextStyle, Tx, col, row, text_input,
};
use rune_kit::Kit;
use rune_kit::headless::TextField;
use rune_kit::syntax::Highlighter;
use rune_markdown::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag};

use crate::buffers::{Buffer, Buffers};
use crate::cells::{self, Place};
use crate::files::shown;
use crate::markdown::{self, BOX, OUTLINE, QUOTE, WIDTH, front_matter, without_html};
use crate::theme::{self, BG, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{As, State};

const CODE_BG: &str = "#262626";
const PAD: f32 = 12.0;
const SIZE: f32 = 14.0;
/// How wide a character is before the text of a list item.
const CHAR_W: f32 = 7.8;
const LINE_H: f32 = 23.0;
/// How far each list is set in, up to its text.
const INDENT: f32 = 32.0;
/// The space after a list's marker makes its line this much higher than others.
const ITEM_GAP: f32 = 4.0;
/// Between the items of a list with empty lines between them.
const LOOSE_GAP: f32 = 8.0;
/// Shown in place of a line break, which leaves an empty line one that can have a height. What
/// follows the break keeps Up and Down from going past the line, as they go to the nearer end of
/// what is shown for something else.
const EMPTY: &str = " \n\u{200b}";
/// How far under a heading its line is.
const RULE_AT: f32 = 4.0;
/// The room above the page.
const TOP: f32 = 28.0;
/// For a mark that never shows as it is written.
const NEVER: Range<usize> = usize::MAX..usize::MAX;
/// How wide a tick is between its thin spaces.
const TICK_W: f32 = 12.0;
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
    /// Whether it is a table, to edit a cell at a time.
    table: bool,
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

/// A list item's checkbox, `[x]`.
#[derive(Debug, PartialEq)]
struct Task {
    range: Range<usize>,
    done: bool,
}

/// Room below the line at `at`, where no empty line makes it.
#[derive(Debug, PartialEq)]
struct Room {
    at: usize,
    height: f32,
    /// Whether a line runs across the page in it.
    rule: bool,
}

/// A block of the page, and the least room above and below it.
struct Block {
    range: Range<usize>,
    above: f32,
    below: f32,
    /// Whether a line runs across the page under it.
    rule: bool,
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
    tasks: Vec<Task>,
    /// Where links lead.
    links: Vec<(Range<usize>, String)>,
    struck: Vec<Range<usize>>,
    /// The empty lines that only part two blocks. They are as high as the room between those.
    gaps: Vec<Range<usize>>,
    rooms: Vec<Room>,
    /// The indentation and marker of each list item, up to its text.
    markers: Vec<Range<usize>>,
    /// What keeps its line breaks: code, tables and HTML.
    raw: Vec<Range<usize>>,
    /// The line breaks within paragraphs, which read as spaces.
    soft: Vec<usize>,
    drawn: Vec<Drawn>,
    /// The lines that say where links by name lead, which a block drawn alone needs too.
    names: String,
}

#[derive(Clone, Default)]
struct Outline {
    version: Option<(u64, u64, usize)>,
    headings: Rc<Vec<markdown::Heading>>,
}

/// The page last drawn, for as long as the text stays the same.
#[derive(Clone, Default)]
pub struct Cache {
    page: RefCell<Rc<Page>>,
    outline: RefCell<Outline>,
    /// How high each source is when drawn. Rune takes long to find out.
    heights: Rc<RefCell<HashMap<String, f32>>>,
    /// The page as of the last move of the caret, and the key that made the one under way.
    moved_in: RefCell<Rc<Page>>,
    went: RefCell<Option<KeyEvent>>,
    /// Whether the pointer is over something to press.
    over: Rc<Cell<bool>>,
}

impl Cache {
    /// The outline also appears while showing source, when there may be no page.
    pub fn outline(&self, edit: &TextEdit) -> Rc<Vec<markdown::Heading>> {
        // Like the gutter, this cache belongs to one buffer. All of its
        // changes go through TextEdit, so no second copy of the file is needed.
        let version = (edit.model_id(), edit.content_revision(), edit.text.len());
        let mut last = self.outline.borrow_mut();
        if last.version != Some(version) {
            last.headings = Rc::new(markdown::headings(&edit.text));
            last.version = Some(version);
        }
        last.headings.clone()
    }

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
    /// Whether the block at the top has something that only Rune's reader can show.
    rich: bool,
    /// The lines whose place in a list is settled.
    settled: HashSet<usize>,
}

impl Page {
    pub fn new(text: &str, k: &Kit) -> Page {
        let starts = text.match_indices('\n').map(|(i, _)| i + 1);
        let mut page = Reader {
            text,
            starts: std::iter::once(0).chain(starts).collect(),
            page: Page::default(),
            pictures: false,
            words: false,
            rich: false,
            settled: HashSet::new(),
        };
        let mut blocks: Vec<Block> = Vec::new();
        let front = front_matter(text).unwrap_or(0);
        if front > 0 {
            let range = 0..text[..front].trim_end().len();
            page.code(range.clone(), Some("yaml"), k);
            blocks.push(page.block(&Tag::CodeBlock(CodeBlockKind::Indented), range));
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
                    page.table_after_text(&closed);
                    page.element(&closed, &open, k);
                    if open.is_empty() {
                        page.draw(&closed);
                        let block = page.block(&closed.tag, closed.range);
                        blocks.push(block);
                    }
                }
                continue;
            }
            if open.is_empty() {
                page.rich = false;
            }
            if let Some(o) = open.last_mut() {
                let from = o.inner.as_ref().map_or(range.start, |i| i.start);
                o.inner = Some(from..range.end);
            }
            let pictured = open.iter().any(|o| matches!(o.tag, Tag::Image { .. }));
            match &event {
                Event::Start(Tag::Paragraph) => (page.pictures, page.words) = (false, false),
                Event::Start(Tag::Image { .. }) => {
                    page.pictures = true;
                    page.rich |= !matches!(open.first().map(|o| &o.tag), Some(Tag::Paragraph));
                }
                Event::Start(Tag::Table(_)) => page.rich |= !open.is_empty(),
                Event::InlineHtml(html) => {
                    page.rich |= !html.starts_with("<!--") && without_html(html) != **html;
                    page.words = true;
                }
                Event::Html(html) => {
                    let nested = !matches!(open.first().map(|o| &o.tag), Some(Tag::HtmlBlock));
                    page.rich |= nested && !without_html(html).trim().is_empty();
                }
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
                Event::Rule => {
                    page.rule(range.clone());
                    if open.is_empty() {
                        blocks.push(Block {
                            range: range.start..line_end(text, range.start),
                            above: 20.0,
                            below: 20.0,
                            rule: false,
                        });
                    }
                }
                Event::TaskListMarker(done) => {
                    // Thin spaces make the glyph as wide as its box.
                    page.hide(range.clone(), "\u{2009}\u{2713}\u{2009}", None);
                    page.style(&range, |s| s.size(11.0));
                    page.page.tasks.push(Task { range, done });
                }
                Event::SoftBreak => {
                    if let Some(i) = text[range.clone()].find('\n') {
                        page.page.soft.push(range.start + i);
                    }
                }
                Event::HardBreak if text[range.clone()].starts_with('\\') => {
                    page.hide(range.start..range.start + 1, "", None);
                }
                Event::Html(_) | Event::InlineHtml(_) => {
                    page.style(&range, |s| s.mono().size(12.5).color(hex(MUTED)));
                }
                _ => {}
            }
        }
        page.space(&blocks);
        // Typing would lag with this much in a text field.
        const ROOM: usize = 8 << 20;
        if page.page.drawn.len() * text.len() > ROOM {
            page.page.drawn.clear();
        }
        if page.page.rooms.len() * text.len() > ROOM {
            page.page.rooms.clear();
        }
        let named = |l: &&str| l.trim_start().starts_with('[') && l.contains("]:");
        for line in lines(text, 0..text.len()) {
            if named(&&text[line.clone()]) && !page.page.raw_at(line.start) {
                page.style(&line, |s| s.color(hex(MUTED)));
            }
        }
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

    /// Has a paragraph drawn that goes on with a table. Rune's reader sees one there, as GitHub
    /// does, but its parser sees text.
    fn table_after_text(&mut self, o: &Open) {
        let row = |line: &str| {
            let mut cells = line.trim().trim_matches('|').split('|');
            let rule = |c: &str| {
                c.contains('-') && c.trim().trim_matches(':').trim_matches('-').is_empty()
            };
            line.contains('|') && cells.all(rule)
        };
        let text = &self.text[o.range.clone()];
        if matches!(o.tag, Tag::Paragraph) && text.lines().skip(1).any(row) {
            self.rich = true;
            self.page.soft.retain(|at| !o.range.contains(at));
            self.page.raw.push(o.range.clone());
        }
    }

    /// The room around a block, and where it is.
    fn block(&self, tag: &Tag, range: Range<usize>) -> Block {
        // Above and below a heading's text, which is higher here than it needs to be.
        let (above, below) = match tag {
            Tag::Heading { level, .. } => match level {
                HeadingLevel::H1 => (24.0, 17.0),
                HeadingLevel::H2 => (22.0, 15.0),
                _ => (18.0, 6.0),
            },
            Tag::List(_) => (8.0, 12.0),
            Tag::BlockQuote(_) => (16.0, 16.0),
            Tag::Table(_) => (12.0, 16.0),
            Tag::CodeBlock(_) => (12.0, 20.0),
            Tag::Paragraph if self.pictures && !self.words => (20.0, 20.0),
            _ => (0.0, 12.0),
        };
        let end = range.start + self.text[range.clone()].trim_end().len();
        Block {
            range: range.start..end,
            above,
            below,
            rule: matches!(
                tag,
                Tag::Heading {
                    level: HeadingLevel::H1 | HeadingLevel::H2,
                    ..
                }
            ),
        }
    }

    /// Draws a line under the heading in `range`, as the edge of a ground that sticks out from
    /// under another. The edge at the top goes under a third, on the empty line there.
    fn underline(&mut self, range: &Range<usize>, next: Option<&Block>) {
        if own_rule(range, next) {
            self.page.rooms.push(Room {
                at: range.end,
                height: RULE_AT + 1.0,
                rule: true,
            });
            return;
        }
        let ground = |range: &Range<usize>, color: &str, out: f32| {
            let fill = LineFill::new(range.start, range.end).bg(hex(color));
            fill.radius(0.0).outset(0.0, out)
        };
        self.page
            .fills
            .push(ground(range, SEPARATOR, RULE_AT + 1.0));
        self.page.fills.push(ground(range, BG, RULE_AT));
        if range.start > 0 {
            let above = line_start(self.text, range.start - 1)..range.start;
            if self.text[above.clone()].trim().is_empty() {
                self.page.fills.push(ground(&above, BG, 0.0));
            }
        }
    }

    /// Sets the blocks apart, by the empty lines between them if there are any.
    fn space(&mut self, blocks: &[Block]) {
        let text = self.text;
        let size = |height: f32| height * SIZE / LINE_H;
        // Other grounds go over these.
        let others = std::mem::take(&mut self.page.fills);
        for (i, a) in blocks.iter().enumerate() {
            let Some(b) = blocks.get(i + 1) else {
                if a.rule {
                    self.underline(&a.range, blocks.get(i + 1));
                }
                continue;
            };
            let between = &text[a.range.end..b.range.start.max(a.range.end)];
            let close = between.matches('\n').count() < 2;
            let drawn = |d: &Drawn| d.range.end == a.range.end;
            if close && !self.page.drawn.iter().any(drawn) {
                self.page.rooms.push(Room {
                    at: a.range.end,
                    height: a.below.max(b.above).max(1.0),
                    rule: a.rule,
                });
            } else if a.rule {
                self.underline(&a.range, blocks.get(i + 1));
            }
        }
        self.page.fills.extend(others);
        let mut at = 0;
        let mut run: Vec<Range<usize>> = Vec::new();
        while at <= text.len() {
            let line = at..line_end(text, at);
            at = line.end + 1;
            let raw = self.page.raw_at(line.start);
            let blank = text[line.clone()].trim().is_empty();
            if line.end == text.len() || raw || !blank {
                self.blanks(
                    std::mem::take(&mut run),
                    line.end == text.len() && blank,
                    blocks,
                );
                // Nothing else gives a line its height if all of it is hidden.
                let quoted = text[line.clone()].trim_matches([' ', '>']).is_empty();
                if line.end < text.len() && (blank || quoted) {
                    self.hide(line.end..line.end + 1, EMPTY, Some(NEVER));
                    if !raw {
                        self.style(&(line.end..at), |s| s.size(size(12.0)));
                    }
                }
            } else {
                run.push(line.start..at);
            }
        }
        for at in std::mem::take(&mut self.page.soft) {
            self.hide(at..at + 1, " ", Some(NEVER));
            self.page.soft.push(at);
        }
    }

    /// Lays out empty lines that follow each other, which may be the last ones.
    fn blanks(&mut self, run: Vec<Range<usize>>, last: bool, blocks: &[Block]) {
        let count = run.len();
        for (i, line) in run.into_iter().enumerate() {
            let next = blocks.partition_point(|b| b.range.start < line.start);
            let before = next.checked_sub(1).map(|i| &blocks[i]);
            let inside = before.is_some_and(|b| line.start < b.range.end);
            // Between those, a caret has a line to itself.
            let gap = before.is_some() && (i == 0 || i + 1 == count && !last && count > 2);
            let height = if inside {
                LOOSE_GAP
            } else if gap {
                // The room for a heading's line has part of it.
                let above = before.map_or(0.0, |b| {
                    let taken = b.rule && own_rule(&b.range, blocks.get(next));
                    b.below - if taken { RULE_AT + 1.0 } else { 0.0 }
                });
                above.max(blocks.get(next).map_or(0.0, |b| b.above))
            } else {
                LINE_H
            };
            self.hide(line.clone(), EMPTY, Some(NEVER));
            self.style(&line, |s| s.size(height * SIZE / LINE_H));
            if gap || inside {
                self.page.gaps.push(line);
            }
        }
    }

    /// Has the block drawn if Rune's text field can't show it as it reads.
    fn draw(&mut self, o: &Open) {
        let source = self.text[o.range.clone()].trim_end();
        let stays = match &o.tag {
            _ if self.rich => false,
            Tag::Table(_) => false,
            Tag::Paragraph if self.words => {
                if !self.pictures {
                    return;
                }
                false
            }
            Tag::Paragraph if !self.pictures => return,
            Tag::Paragraph => true,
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
        if stays || self.rich || !matches!(o.tag, Tag::CodeBlock(_)) {
            let range = o.range.start..o.range.start + source.len();
            let into = match o.tag {
                _ if self.rich => range.start,
                // Before the `)`, as around it the picture would stop being alone.
                Tag::Paragraph if stays => range.end - 1,
                Tag::CodeBlock(_) => (line_end(self.text, range.start) + 1).min(range.end),
                _ => range.start,
            };
            let table = matches!(o.tag, Tag::Table(_));
            self.page.drawn.push(Drawn {
                range,
                stays,
                into,
                table,
            });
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

    fn element(&mut self, o: &Open, around: &[Open], k: &Kit) {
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
                self.page.struck.push(range);
            }
            Tag::Link { dest_url, .. } => {
                if let Some(inner) = o.inner.clone() {
                    self.around(&range, inner);
                }
                self.style(&range, |s| {
                    let color = hex(MODIFIED);
                    s.color(color).underline(color.alpha(0.4))
                });
                self.page.links.push((range, dest_url.to_string()));
            }
            Tag::Image { .. } => {
                if let Some(inner) = o.inner.clone() {
                    self.around(&range, inner);
                }
                self.style(&range, |s| s.color(hex(MUTED)));
            }
            Tag::Item => {
                let depth = around.iter().filter(|o| matches!(o.tag, Tag::List(_)));
                self.item(range, depth.count());
            }
            Tag::BlockQuote(_) => {
                if !around.iter().any(|o| matches!(o.tag, Tag::BlockQuote(_))) {
                    self.quote(range);
                }
            }
            Tag::HtmlBlock => self.page.raw.push(range),
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split([' ', ',']).next(),
                    CodeBlockKind::Indented => None,
                };
                self.fenced(range, lang.filter(|l| !l.is_empty()), k);
            }
            Tag::Table(_) => {
                self.page.raw.push(range.clone());
                self.style(&range, |s| s.mono().size(12.5));
                for line in lines(self.text, range) {
                    self.layout(line.start, NOWRAP);
                }
            }
            Tag::TableHead => self.style(&range, Span::bold),
            _ => {}
        }
    }

    /// A list item in `depth` lists, set in as far as those are, whatever its source is.
    fn item(&mut self, range: Range<usize>, depth: usize) {
        let line = line_start(self.text, range.start)..line_end(self.text, range.start);
        // In a quote, or on the line of the item around it.
        let before = &self.text[line.start..range.start];
        let first = before.trim_matches([' ', '\t', '>']).is_empty();
        let from = if before.trim().is_empty() {
            line.start
        } else {
            range.start
        };
        let Some(m) = marker(&self.text[from..line.end]) else {
            return;
        };
        let (at, end) = (from + m.at, from + m.end);
        let task = self.page.tasks.iter().rev();
        let task = task.map(|t| t.range.clone()).find(|t| t.start == end);
        let tasked = task.is_some();
        let tall = 13.0 * (LINE_H + ITEM_GAP) / LINE_H;
        let char_w = CHAR_W / 13.0;
        let mut width = char_w * (13.0 * (m.end - m.at - 1) as f32 + tall);
        self.style(&(at..end), |s| s.mono().size(13.0).color(hex(MUTED)));
        if let Some(task) = task {
            self.hide(at..end, "", Some(NEVER));
            // The box is wider than its glyph, by as much on either side.
            width = BOX + 8.0 - (BOX - TICK_W) / 2.0;
            self.style(&(task.end..task.end + 1), |s| {
                s.mono().size((width - TICK_W) / char_w)
            });
        } else {
            self.style(&(end - 1..end), |s| s.size(tall));
            if m.len == 1 {
                self.hide(at..at + 1, "\u{2022}", Some(NEVER));
            }
        }
        let text_x = INDENT * depth as f32;
        if first && self.settled.insert(self.line(line.start)) {
            let box_len = if tasked { 4 } else { 0 };
            self.page
                .markers
                .push(line.start..(end + box_len).min(line.end));
            self.hide(from..at, "", Some(NEVER));
            let layout = LineLayout {
                first_line_x: (text_x - width).max(0.0),
                wrap_x: text_x,
                nowrap: false,
            };
            self.layout(line.start, layout);
        }
        // The lines it goes on over are indented as far as its text.
        for line in lines(self.text, (line.end + 1).min(range.end)..range.end) {
            if !self.settled.insert(self.line(line.start)) {
                continue;
            }
            let text = &self.text[line.clone()];
            let indent = text.len() - text.trim_start_matches(' ').len();
            if !text.trim().is_empty() {
                let indent = indent.min(end - from);
                self.hide(line.start..line.start + indent, "", Some(NEVER));
            }
            let layout = LineLayout {
                first_line_x: text_x,
                wrap_x: text_x,
                nowrap: false,
            };
            self.layout(line.start, layout);
        }
    }

    fn quote(&mut self, range: Range<usize>) {
        const PAD: f32 = 16.0;
        let start = line_start(self.text, range.start);
        self.page
            .fills
            .push(LineFill::new(start, range.end).left_bar(3.0, hex(QUOTE)));
        for line in lines(self.text, start..range.end) {
            let marks = self.text[line.clone()].trim_start_matches([' ', '>']).len();
            self.hide(line.start..line.end - marks, "", Some(line.clone()));
            let layout = LineLayout {
                first_line_x: PAD,
                wrap_x: PAD,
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
        let indent = self.text[last.clone()].len() - self.text[last.clone()].trim_start().len();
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
        // Not empty, for the lines to be as high as they are when they show.
        self.hide(first, " ", Some(range.clone()));
        if closed {
            self.style(&last, |s| s.color(hex(MUTED)));
            self.hide(last.start + indent..last.end, " ", Some(range));
        }
    }

    /// Lines of code on a ground of their own.
    fn code(&mut self, range: Range<usize>, lang: Option<&str>, k: &Kit) {
        self.page.raw.push(range.clone());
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
    /// Whether the line break at the end of the line at `at` is one that shows.
    fn raw_at(&self, at: usize) -> bool {
        self.raw.iter().any(|r| r.start <= at && at <= r.end)
    }

    fn gap_at(&self, at: usize) -> Option<&Range<usize>> {
        let i = self.gaps.partition_point(|g| g.end <= at);
        self.gaps.get(i).filter(|g| g.start <= at)
    }

    /// Where the caret goes instead of `at`: a line that only parts two blocks, the one after the
    /// last, or a list item's marker. `went` is the key that took it there.
    fn settle(&self, at: usize, went: Option<&Key>) -> usize {
        let within = |m: &&Range<usize>| m.start <= at && at < m.end;
        if let Some(marker) = self.markers.iter().find(within) {
            return match went {
                Some(Key::Left) if marker.start > 0 => self.settle(marker.start - 1, went),
                _ => marker.end,
            };
        }
        let len = self.text.len();
        let after_all = at == len && self.text.ends_with('\n');
        let at = if after_all { len - 1 } else { at };
        match self.gap_at(at) {
            Some(gap) if went == Some(&Key::Right) && gap.end < len => self.settle(gap.end, went),
            Some(gap) => gap.start.saturating_sub(1),
            None => at,
        }
    }

    /// Where the link leads whose text is at `at`.
    fn link_at(&self, at: usize) -> Option<&(Range<usize>, String)> {
        self.links.iter().find(|(range, _)| range.contains(&at))
    }

    /// The checkbox at `at`, or before the space there.
    fn task_at(&self, at: usize) -> Option<&Task> {
        let mut tasks = self.tasks.iter();
        tasks.find(|t| t.range.start <= at && at <= t.range.end)
    }

    /// Where the caret goes in a drawn block, if that is the line below or above `at`.
    /// The table that `at` is in.
    pub fn table_at(&self, at: usize) -> Option<Range<usize>> {
        let mut tables = self.drawn.iter().filter(|d| d.table).map(|d| &d.range);
        tables.find(|r| r.start <= at && at <= r.end).cloned()
    }

    /// The cell of `table` that `at` is in, and the place in it that is nearest.
    fn cell_at(&self, table: &Range<usize>, at: usize) -> (usize, usize, Place) {
        if at >= table.end {
            return (usize::MAX, usize::MAX, Place::End);
        }
        let before = &self.text[table.start..at];
        let line = before.matches('\n').count();
        let row = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
        let pipes = row.matches('|').count() - row.matches("\\|").count();
        let place = if at == table.start {
            Place::Start
        } else {
            Place::End
        };
        (line - usize::from(line > 0), pipes.saturating_sub(1), place)
    }

    /// Where the caret goes from `block` on its way up or down.
    pub fn beside(&self, block: Range<usize>, down: bool) -> Option<usize> {
        if down {
            let next = (block.end + 1).min(self.text.len());
            return Some(self.settle(next, Some(&Key::Right)));
        }
        let at = block.start.checked_sub(1)?;
        Some(self.settle(at, None)).filter(|at| *at < block.start)
    }

    /// Whether it is text with nothing that takes a line of its own.
    pub fn is_prose(&self) -> bool {
        self.drawn.is_empty() && self.fills.is_empty() && self.markers.is_empty()
    }

    pub fn spans(&self) -> Vec<Span> {
        self.spans.clone()
    }

    pub fn strikes(&self) -> Vec<(usize, usize, Option<Color>)> {
        self.struck.iter().map(|r| (r.start, r.end, None)).collect()
    }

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
    pub fn hidden(&self, selected: Option<(usize, usize)>) -> (Vec<Range<usize>>, Vec<Shown>) {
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

/// The key of the page of the open file `id`.
pub fn scroll_key(id: u32) -> String {
    format!("page-{id}")
}

fn match_key(i: usize) -> String {
    format!("match {i}")
}

/// What finds the caret's place.
const PLACE: &str = "place";

/// Has the line with the caret at the top of the page, once that is laid out.
pub fn scroll_to_caret(id: u32, tx: &mut Tx) {
    const ABOVE: f32 = 20.0;
    let key = scroll_key(id);
    tx.read_highlights_after_layout(key.clone(), [PLACE], move |_: &mut State, at, tx| {
        if let Some(Some(place)) = at.highlights.first() {
            let to = at.scroll_offset[1] + place.viewport_rect[1] - ABOVE;
            tx.scroll_to_instant(key, 0.0, to.max(0.0));
        }
    });
}

/// Scrolls to match `i` of the search in the open file `id`, if it is out of sight.
pub fn reveal(id: u32, i: usize, tx: &mut Tx) {
    tx.scroll_center_highlight_unless_visible_in(scroll_key(id), "text", match_key(i));
}

pub fn view(s: &State, p: &Buffers, b: &Buffer, height: f32, k: &Kit) -> El {
    let page = b.live.page(&b.edit.text, k);
    // Without the caret in it, the page reads as it would elsewhere. A match may be in a mark.
    let id = b.id;
    let finding = s.find.open && p.id == s.buffers.id;
    let selected = (b.edit.focused || finding).then(|| b.edit.range());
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
    let found = p.marks.found(b.edit.range()).enumerate();
    let found = found.map(|(i, (hit, on))| k.find_highlight(hit, on).key(match_key(i)));
    let spot = |at: usize, key: String| {
        let end = b.edit.text[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8());
        TextHighlight::new(at..end, hex(TEXT).alpha(0.0)).key(key)
    };
    // What is hidden has no place, so that of a heading's marks is where its words start.
    let mut place = b.edit.range().0;
    while let Some(hidden) = gone.iter().find(|r| r.contains(&place)) {
        place = hidden.end;
    }
    let caret = spot(place, PLACE.to_owned());
    // No line is lower than this, not even one that is there to set two blocks apart. The spans
    // give the others their height.
    let least = if b.edit.text.trim().is_empty() {
        LINE_H
    } else {
        4.0
    };
    let style = TextStyle {
        size: SIZE * least / LINE_H,
        line_height: least,
        weight: 400.0,
        ..k.ty.ui
    };
    let mut spans = vec![Span::new(0, b.edit.text.len()).size(SIZE)];
    spans.extend(page.spans.iter().cloned());
    // Something is about to be typed there.
    if let Some(gap) = selected.and_then(|(a, b)| page.gap_at(a).filter(|_| a == b)) {
        spans.push(Span::new(gap.start, gap.end).size(SIZE));
    }
    let boxes = page.tasks.iter().filter(|t| {
        let raw = selected.is_some_and(|(a, b)| a <= t.range.end && t.range.start <= b);
        !raw && !covered(t.range.start)
    });
    let boxes = boxes.map(|t| {
        let ground = if t.done {
            k.c.surface_weak
        } else {
            Color::TRANSPARENT
        };
        TextHighlight::new(t.range.clone(), ground)
            .color(hex(TEXT).alpha(if t.done { 1.0 } else { 0.0 }))
            .ring(hex(OUTLINE), 1.0)
            .radius(4.0)
            .pad((BOX - TICK_W) / 2.0)
            .vpad(1.5)
    });
    // Rune goes through all that the field has with each thing it is given, so what takes longest,
    // the spans, is last.
    let area = text_input(&b.edit, style).caret_blink(s.caret.blinks());
    let rooms = page.rooms.iter().filter(|r| !covered(r.at.max(1) - 1));
    let area = rooms.fold(area, |area, room| {
        let line = room.rule.then(|| {
            let line = row().w_full().h(1.0).fill(hex(SEPARATOR));
            line.pin(Some(RULE_AT), Some(0.0), None, Some(0.0))
        });
        let room_el = col().w_full().h(room.height).fill(hex(BG)).children(line);
        area.line_widget(room.at, room.height, room_el)
    });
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
        let key = format!("drawn-{id}-{i}");
        let (under, range, into) = (key.clone(), d.range.clone(), d.into);
        let known = b.live.heights.borrow().get(&source).copied();
        let start = d.range.start;
        let shown = cells::Shown {
            block: range.clone(),
            key: &key,
            names: &page.names,
        };
        let table = d.table.then(|| cells::view(s, b, &shown, k)).flatten();
        let is_table = table.is_some();
        let reads = table.unwrap_or_else(|| {
            let reads = markdown::reader(s, &b.path, &source, k);
            let reads = if b.locked.is_none() {
                reads.on_task_tx(move |s: &mut State, _, at, _, _| s.toggle_task(start + at))
            } else {
                reads
            };
            reads.build(k)
        });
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
        let block = col().key(key).w_full().child(reads);
        let block = if is_table {
            block
        } else {
            block.on_press(move |s: &mut State, tx: &mut Tx| {
                s.edit_drawn(under.clone(), range.clone(), into, tx);
            })
        };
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
    let area = area
        .key("text")
        .label(shown(&b.path).to_owned())
        .color(hex(TEXT))
        .caret(hex(TEXT), k.selection())
        .w_full()
        .wrap_anywhere()
        .return_inserts_newline(true)
        .multi_caret_click(MultiCaretClick::Alt)
        .line_home_end(true)
        .line_layouts(page.lines.clone())
        .line_fills(
            page.fills
                .iter()
                .copied()
                .filter(|f| !covered(f.start as usize)),
        )
        .strikes(page.struck.iter().map(|r| (r.start, r.end, None)))
        .text_highlights(boxes.chain(found).chain([caret]))
        .conceal(gone)
        .replace_ranges(shown_as)
        .spans(spans)
        .on_edit_opt(move |s: &mut State| s.buffer_mut(id).map(|b| &mut b.edit))
        .on_input_press(State::press_page)
        .on_hover_offset(move |s: &mut State, at, tx: &mut Tx| s.hover_page(id, at, tx));
    let area = if b.live.over.get() {
        area.cursor(Cursor::Pointer)
    } else {
        area
    };
    let area = TextField::wrap(area)
        .read_only(b.locked.is_some())
        .on_key(|s: &mut State, ev, _| s.live_key(ev))
        .on_change(|s: &mut State, _: &mut Tx| s.typed())
        .on_selection(State::caret_moved)
        .build();
    let scroll = b.live_scroll.clone();
    col()
        .key(scroll_key(id))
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
                .pt(TOP)
                .pb(80.0)
                .items_center()
                .child(col().w_full().max_w(WIDTH).clip_x().child(area))
                // Over the edge that the line under a heading at the top leaves above it.
                .child(row().w_full().h(TOP - 2.0).fill(hex(BG)).pin(
                    Some(0.0),
                    Some(0.0),
                    None,
                    Some(0.0),
                )),
        )
}

/// Whether the line under the heading in `range` has to be an element, which costs more than the
/// edge of a ground: what goes over the one above the `next` heading would hide this one's.
fn own_rule(range: &Range<usize>, next: Option<&Block>) -> bool {
    range.start > 0 && next.is_some_and(|b| b.rule)
}

/// Starts a paragraph at the caret, set apart from what is before and after it.
fn new_paragraph(edit: &mut TextEdit, page: &Page) {
    let (a, b) = edit.range();
    let text = &edit.text;
    // What the paragraph is split at, and not between.
    let line = line_start(text, a);
    let start = line + text[line..a].trim_end_matches(' ').len();
    let spaces = text[b..].len() - text[b..].trim_start_matches(' ').len();
    let end = b + spaces;
    let end = end + usize::from(page.soft.contains(&end));
    let last = end == text.len();
    edit.set_selection(start, end);
    edit.insert(if last { "\n\n\n" } else { "\n\n" });
    if last {
        edit.set_caret(edit.text.len() - 1);
    }
}

/// Return begins the next paragraph, or the next item in a list or line in a quote. In an empty
/// one it goes up a level or ends the list. False if it only breaks the line.
fn new_line(edit: &mut TextEdit, page: &Page) -> bool {
    let (a, b) = edit.range();
    let line = line_start(&edit.text, a)..line_end(&edit.text, a);
    let text = &edit.text[line.clone()];
    let front = edit.text.starts_with("---\n") && !edit.text[4.min(a)..a].contains("\n---");
    let starts = |marks: &[&str]| marks.iter().any(|m| text.trim_start().starts_with(m));
    if page.raw_at(a) || front || text.trim().is_empty() || starts(&["|", "```", "~~~"]) {
        return false;
    }
    if text.starts_with('>') {
        if text.trim_matches(['>', ' ']).is_empty() && a == b {
            // The empty line above it in the quote goes too.
            let above = line_start(&edit.text, line.start.saturating_sub(1));
            let empty = edit.text[above..line.start].trim_matches(['>', ' ', '\n']);
            let from = if empty.is_empty() { above } else { line.start };
            edit.set_selection(from.saturating_sub(1), line.end);
            edit.insert("");
            new_paragraph(edit, page);
        } else {
            edit.insert("\n>\n> ");
        }
        return true;
    }
    let Some(m) = marker(text).filter(|m| a == b && a >= line.start + m.end) else {
        new_paragraph(edit, page);
        return true;
    };
    let (rest, task) = match &text[m.end..] {
        t if ["[ ] ", "[x] ", "[X] "].iter().any(|b| t.starts_with(b)) => (&t[4..], "[ ] "),
        t => (t, ""),
    };
    if rest.trim().is_empty() && m.at > 0 {
        return indent(edit, true);
    }
    if rest.trim().is_empty() {
        edit.set_selection(line.start.saturating_sub(1), line.end);
        edit.insert("");
        new_paragraph(edit, page);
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

/// Deletes backwards what doesn't show as a character: the marker of a list item, or what parts
/// two paragraphs.
fn delete_back(edit: &mut TextEdit, page: &Page) -> bool {
    let (a, b) = edit.range();
    if a != b || page.raw_at(a) {
        return false;
    }
    let text = &edit.text;
    let line = line_start(text, a)..line_end(text, a);
    if let Some(m) = marker(&text[line.clone()]) {
        let content = line.start + m.end;
        let task = page.tasks.iter().any(|t| t.range.start == content);
        if a != content + if task { 4 } else { 0 } {
            return false;
        }
        if m.at > 0 {
            return indent(edit, true);
        }
        let above = line_start(text, line.start.saturating_sub(1));
        let apart = line.start > 0 && !text[above..line.start].trim().is_empty();
        edit.set_selection(line.start, a);
        edit.insert(if apart { "\n" } else { "" });
        return true;
    }
    let before = text[..a].trim_end_matches([' ', '\n']).len();
    if a != line.start || before == 0 || !text[before..a].contains("\n\n") {
        return false;
    }
    if page.raw_at(before) && (line.is_empty() || page.table_at(before).is_some()) {
        edit.set_caret(before);
    } else if page.raw_at(before) {
        return false;
    } else {
        edit.set_selection(before, a);
        edit.insert("");
    }
    true
}

/// Keep tabs that fit in the requested indentation. A tab advances to the next
/// four-column boundary, so its byte length alone cannot give the level.
fn indent_prefix(line: &str, limit: usize) -> (usize, usize) {
    let mut columns = 0;
    for (i, b) in line.bytes().enumerate() {
        let next = match b {
            b' ' => columns + 1,
            b'\t' => columns + 4 - columns % 4,
            _ => return (i, columns),
        };
        if next > limit {
            return (i, columns);
        }
        columns = next;
    }
    (line.len(), columns)
}

/// A child starts under the text of its parent, even when their markers differ.
/// Skip earlier children and continuation lines, stopping at an unrelated block.
fn list_column(before: &str, current: usize, m: &Marker, out: bool) -> usize {
    if out && current == 0 {
        return 0;
    }
    for line in before.lines().rev() {
        let (at, col) = indent_prefix(line, usize::MAX);
        if at == line.len() || col > current {
            continue;
        }
        let Some(p) = marker(line) else {
            if col == 0 {
                break;
            }
            continue;
        };
        // Five or more spaces introduce indented code under the item.
        let gap = p.end - p.at - p.len;
        let gap = if gap > 4 || p.end == line.len() {
            1
        } else {
            gap
        };
        let body = col + p.len + gap;
        if out {
            // A partly indented item can sit at the same level as the one before it. Only an
            // item whose text starts before the current one encloses it.
            if col < current && current >= body {
                return col;
            }
        } else {
            if body > current {
                return body;
            }
            break;
        }
    }
    if out { 0 } else { current + m.len + 1 }
}

/// Shift all selected lines together, using the first nonblank line's
/// list level (or one tab stop in ordinary prose). Keep whole tabs.
fn indent_lines(edit: &mut TextEdit, start: usize, until: usize, out: bool) {
    let (mut anchor, mut focus) = (edit.anchor, edit.focus);
    let mut shift = None;
    let mut result = String::new();
    let mut from = start;
    for range in lines(&edit.text, start..until) {
        let line = &edit.text[range.clone()];
        let (bytes, current) = indent_prefix(line, usize::MAX);
        if bytes == line.len() {
            continue;
        }
        let by = *shift.get_or_insert_with(|| {
            marker(line).map_or(4, |m| {
                let col = list_column(&edit.text[..range.start], current, &m, out);
                current.abs_diff(col)
            })
        });
        if by == 0 {
            return;
        }
        let target = if out {
            current.saturating_sub(by)
        } else {
            current + by
        };
        if target == current {
            continue;
        }
        let (keep, col) = indent_prefix(line, target);
        result.push_str(&edit.text[from..range.start + keep]);
        let at = start + result.len();
        let add = target - col;
        let less = bytes - keep;
        for pos in [&mut anchor, &mut focus] {
            if *pos >= at + less {
                *pos = *pos - less + add;
            } else if *pos > at {
                *pos = at;
            }
        }
        result.extend(std::iter::repeat_n(' ', add));
        from = range.start + bytes;
    }
    if from != start || !result.is_empty() {
        edit.undo_group(|edit| {
            edit.set_selection(start, from);
            edit.insert(&result);
            edit.set_selection(anchor, focus);
        });
    }
}

/// Moves the list item at the caret in or out by a level.
fn indent(edit: &mut TextEdit, out: bool) -> bool {
    let (a, b) = edit.range();
    let line = line_start(&edit.text, a)..line_end(&edit.text, a);
    if b > line.end {
        indent_lines(edit, line.start, b, out);
        return true;
    }
    let Some(m) = marker(&edit.text[line.clone()]) else {
        return false;
    };
    let prefix = &edit.text[line.start..line.start + m.at];
    let (_, current) = indent_prefix(prefix, usize::MAX);
    let target = list_column(&edit.text[..line.start], current, &m, out);
    if target == current {
        return true;
    }
    let (keep, col) = indent_prefix(prefix, target);
    let add = target - col;
    edit.set_selection(line.start + keep, line.start + m.at);
    edit.insert(&" ".repeat(add));
    let shifted = |i: usize| i.saturating_sub(m.at - keep).max(line.start) + add;
    edit.set_selection(shifted(a), shifted(b));
    true
}

impl State {
    /// Follows a link or ticks a checkbox. Where the caret is, they are text.
    fn press_page(&mut self, press: &InputPress, tx: &mut Tx) -> bool {
        if let Some(b) = self.buffers.current_mut() {
            b.cell = None;
        }
        let Some(b) = self.buffers.current() else {
            return false;
        };
        let page = b.live.page(&b.edit.text, &theme::kit());
        let m = press.mods();
        let Some(at) = press.glyph_offset().filter(|_| !m.shift && !m.alt) else {
            return false;
        };
        let caret = b.edit.focused.then(|| b.edit.range());
        let shown = |r: &Range<usize>| caret.is_some_and(|(a, b)| a <= r.end && r.start <= b);
        if let Some(task) = page.task_at(at).filter(|t| !shown(&t.range)) {
            if b.locked.is_none() {
                self.toggle_task(task.range.start);
            }
            return true;
        }
        match page.link_at(at) {
            Some((range, to)) if press.mods().cmd || !shown(range) => {
                self.follow(to, tx);
                true
            }
            _ => false,
        }
    }

    fn hover_page(&mut self, id: u32, at: Option<usize>, tx: &mut Tx) {
        let Some(b) = self.buffer_mut(id) else {
            return;
        };
        let page = b.live.page(&b.edit.text, &theme::kit());
        let over = at.is_some_and(|at| page.task_at(at).is_some() || page.link_at(at).is_some());
        if b.live.over.replace(over) == over {
            tx.live_only();
        }
    }

    /// Ticks the checkbox at `at`, or unticks it, and leaves the caret where it is.
    fn toggle_task(&mut self, at: usize) {
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        let Some(mark @ (" " | "x" | "X")) = b.edit.text.get(at + 1..at + 2) else {
            return;
        };
        let with = if mark == " " { "x" } else { " " };
        let (anchor, focus) = (b.edit.anchor, b.edit.focus);
        b.edit.set_selection(at + 1, at + 2);
        b.edit.insert(with);
        b.edit.set_selection(anchor, focus);
        self.typed();
    }

    /// Undoes or redoes on a page that is only read, where a checkbox can be ticked all the same.
    pub fn undo_unfocused(&mut self, ev: &KeyEvent) -> bool {
        let is = |keys: &str| {
            keys.parse::<rune::Chord>()
                .is_ok_and(|keys| keys.matches(ev))
        };
        let (undo, redo) = (is("mod+z"), is("mod+shift+z"));
        let Some(b) = self.buffers.current_mut() else {
            return false;
        };
        let read = b.shown == As::Page && !b.edit.focused && b.locked.is_none();
        if !read || !(undo || redo) {
            return false;
        }
        if undo {
            b.edit.undo();
        } else {
            b.edit.redo();
        }
        self.typed();
        true
    }

    /// Takes the caret past lines that are only there to set blocks apart.
    fn caret_moved(&mut self, tx: &mut Tx) {
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        let page = b.live.page(&b.edit.text, &theme::kit());
        let went = b.live.went.take();
        let typed = !Rc::ptr_eq(&b.live.moved_in.replace(page.clone()), &page);
        let (at, to) = b.edit.range();
        if typed || at != to || b.edit.has_extra_carets() {
            return;
        }
        let key = went.as_ref().map(|ev| &ev.key);
        let to = page.settle(at, key);
        if let Some(table) = page.table_at(to).filter(|_| b.locked.is_none()) {
            let (r, c, place) = page.cell_at(&table, to);
            self.edit_cell(table.start, r, c, place);
            return;
        }
        if to == at {
            return;
        }
        let gap = page.gap_at(at).is_some_and(|g| g.end < page.text.len());
        match went {
            // On to the next line, at the column it came from.
            Some(ev) if gap && matches!(ev.key, Key::Up | Key::Down) => tx.send_key(ev),
            _ => b.edit.set_caret(to),
        }
    }

    fn live_key(&mut self, ev: &KeyEvent) -> bool {
        // A cell has its own.
        if self.buffers.current().is_some_and(|b| b.cell.is_some()) {
            return false;
        }
        let m = ev.mods;
        let several = |b: &Buffer| b.edit.has_extra_carets();
        let several = self.buffers.current().is_some_and(several);
        // Escape leaves one caret first.
        if ev.key == Key::Escape && !self.find.open && !several {
            self.buffers.blur();
            return true;
        }
        if let Some(b) = self.buffers.current() {
            b.live.went.replace(Some(ev.clone()));
            // The page as it is before the key, for telling whether that types.
            let page = b.live.page(&b.edit.text, &theme::kit());
            b.live.moved_in.replace(page);
        }
        let Some(b) = self.buffers.current_mut().filter(|b| b.locked.is_none()) else {
            return false;
        };
        // What follows is for one caret.
        if b.edit.has_extra_carets() {
            return false;
        }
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
                if let Some((at, table)) = into.map(|at| (at, page.table_at(at))) {
                    if let Some(table) = table {
                        let (r, c, place) = page.cell_at(&table, at);
                        self.edit_cell(table.start, r, c, place);
                    } else {
                        b.edit.set_caret(at);
                    }
                }
                return into.is_some();
            }
            Key::Enter => {
                let page = b.live.page(&b.edit.text, &theme::kit());
                if !m.shift {
                    new_line(&mut b.edit, &page)
                } else if page.raw_at(b.edit.focus) {
                    false
                } else {
                    // One that Markdown keeps.
                    b.edit.insert("\\\n");
                    true
                }
            }
            Key::Backspace => {
                let page = b.live.page(&b.edit.text, &theme::kit());
                let done = delete_back(&mut b.edit, &page);
                let (from, to) = b.edit.range();
                let table = page.table_at(from).filter(|t| from == to && t.end == from);
                if let Some(table) = table.filter(|_| done && b.edit.text == page.text) {
                    self.edit_cell(table.start, usize::MAX, usize::MAX, Place::End);
                    return true;
                }
                done
            }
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
            ("# One #\n\ntwo", "One\n~two"),
            ("**a** _b_ ~~c~~ `d` ***e***", "a b c d e"),
            ("[a](b) <https://c> https://d", "a https://c https://d"),
            ("[**a**](b)", "a"),
            ("- a\n  - b\n1. c", "\u{2022} a\n\u{2022} b\n1. c"),
            ("> a\n> b\nc", "a b c"),
            ("a\\\nb", "a\nb"),
            (
                "- [x] a\n- [ ] b",
                "\u{2009}\u{2713}\u{2009} a\n\u{2009}\u{2713}\u{2009} b",
            ),
            ("```rust\nlet x;\n```\n", " \nlet x;\n \n"),
            ("---\na: b\n---\n**c**", "---\na: b\n---\nc"),
            ("2 * 3 ** a", "2 * 3 ** a"),
            ("caf\u{e9} **\u{e9}**", "caf\u{e9} \u{e9}"),
            ("#", "#"),
            ("```", " "),
        ] {
            assert_eq!(shows(text, None).replace(EMPTY, "~"), want);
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
        for whole in [
            "a ![b](c)",
            "- ![a](b)",
            "`a` ![b](c)",
            "- a\n\n  | b |\n  | - |",
            "press <kbd>a</kbd>",
            "a\n| b | c |\n| - | :-: |\n| d | e |",
        ] {
            assert_eq!(drawn(whole), [(whole.into(), false)]);
        }
        for not in [
            "<!-- a -->",
            "```rust\n```",
            "a <!-- b --> c",
            "<https://a>",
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
        assert_eq!(shows("> a\n> b", Some((3, 3))), "> a b");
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
        let new_line = |e: &mut TextEdit| new_line(e, &Page::new(&e.text, &theme::kit()));
        let at_end = |text: &str| typed(text, text.len(), new_line);
        assert_eq!(at_end("- a").as_deref(), Some("- a\n- |"));
        assert_eq!(at_end("  9. a").as_deref(), Some("  9. a\n  10. |"));
        assert_eq!(at_end("- [x] a").as_deref(), Some("- [x] a\n- [ ] |"));
        assert_eq!(at_end("- a\n- ").as_deref(), Some("- a\n\n|\n"));
        assert_eq!(at_end("- a\n  - ").as_deref(), Some("- a\n- |"));
        assert_eq!(at_end("> a").as_deref(), Some("> a\n>\n> |"));
        assert_eq!(at_end("> a\n>\n> ").as_deref(), Some("> a\n\n|\n"));
    }

    #[test]
    fn return_starts_a_paragraph() {
        let new_line = |text: &str, at| {
            typed(text, at, |e| {
                new_line(e, &Page::new(&e.text, &theme::kit()))
            })
        };
        assert_eq!(new_line("a - b", 5).as_deref(), Some("a - b\n\n|\n"));
        assert_eq!(new_line("a\n", 1).as_deref(), Some("a\n\n|\n"));
        assert_eq!(new_line("a\n\nb", 1).as_deref(), Some("a\n\n|\n\nb"));
        assert_eq!(new_line("a b", 2).as_deref(), Some("a\n\n|b"));
        assert_eq!(new_line("a\nb", 1).as_deref(), Some("a\n\n|b"));
        for (text, at) in [
            ("```\na\n```\n", 5),
            ("---\na: b", 8),
            ("| a |", 5),
            ("```rust", 7),
            ("a\n\n", 3),
        ] {
            assert_eq!(new_line(text, at), None, "{text}");
        }
    }

    #[test]
    fn backspace_joins_what_shows_apart() {
        let back = |text: &str, at| {
            typed(text, at, |e| {
                delete_back(e, &Page::new(&e.text, &theme::kit()))
            })
        };
        assert_eq!(back("a\n\nb", 3).as_deref(), Some("a|b"));
        assert_eq!(back("- a\n- b", 6).as_deref(), Some("- a\n\n|b"));
        assert_eq!(back("- [ ] a", 6).as_deref(), Some("|a"));
        assert_eq!(back("- a\n  - b", 8).as_deref(), Some("- a\n- |b"));
        assert_eq!(back("ab", 1), None);
        assert_eq!(back("```\na\n```\n\nb", 11), None);
    }

    #[test]
    fn keeps_the_caret_off_what_sets_blocks_apart() {
        let settle = |text: &str, at, key| Page::new(text, &theme::kit()).settle(at, key);
        let text = "a\n\nb\n";
        assert_eq!(settle(text, 2, None), 1);
        assert_eq!(settle(text, 2, Some(&Key::Right)), 3);
        assert_eq!(settle(text, text.len(), None), 4);
        assert_eq!(settle("a\n\n\n\nb", 3, None), 3);
        let list = "- a\n  - [ ] b";
        assert_eq!(settle(list, 5, None), 12);
        assert_eq!(settle(list, 11, Some(&Key::Left)), 3);
        assert_eq!(settle(list, 0, Some(&Key::Left)), 2);
        assert_eq!(settle("a\n\n- b", 3, Some(&Key::Left)), 1);
        assert_eq!(settle("```\n\n```", 4, None), 4);
    }

    #[test]
    fn tab_nests_under_the_parent_marker() {
        for (text, nested) in [
            ("1. one\n- two", "1. one\n   - two"),
            ("1. one\n\n- two", "1. one\n\n   - two"),
            (
                "10. [x] first\n- [ ] second",
                "10. [x] first\n    - [ ] second",
            ),
            ("- first\n1. second", "- first\n  1. second"),
            ("- a\n  1. one\n  - two", "- a\n  1. one\n     - two"),
            ("- a\n  1. b\n  2. c\n- d", "- a\n  1. b\n  2. c\n  - d"),
            ("-   a\n- b", "-   a\n    - b"),
            ("1. a\n  continuation\n- b", "1. a\n  continuation\n   - b"),
            ("1. a\n\ntext\n\n- b", "1. a\n\ntext\n\n  - b"),
            ("- a\n  9. x\n  10. b", "- a\n  9. x\n     10. b"),
            ("10. a\n\t- b\n\t1. c", "10. a\n\t- b\n\t  1. c"),
        ] {
            let mut edit = TextEdit::new(text);
            let start = text.len() - 1;
            edit.set_selection(start, text.len());
            assert!(indent(&mut edit, false));
            assert_eq!(edit.text, nested);
            assert_eq!(edit.range(), (nested.len() - 1, nested.len()));
            assert!(indent(&mut edit, true));
            assert_eq!(edit.text, text);
            assert_eq!(edit.range(), (start, text.len()));
        }
        let page = Page::new("1. one\n   - two", &theme::kit());
        assert_eq!(page.lines[1].wrap_x, 2.0 * page.lines[0].wrap_x);
        let mut edit = TextEdit::new("1. one\n   - a\n   - b");
        edit.set_caret(edit.text.len());
        assert!(indent(&mut edit, true));
        assert_eq!(edit.text, "1. one\n   - a\n- b");
    }

    #[test]
    fn tab_keeps_multiline_selections_and_list_children_together() {
        for (before, words, moved, tail, offset) in [
            (
                "1. parent\n",
                "- café\n  details\n\t- 二\n\n- c\n",
                "   - café\n     details\n\t   - 二\n\n   - c\n",
                "- last",
                0,
            ),
            ("", "- a\n- b", "  - a\n  - b", "", 0),
            (
                "",
                "\n\nplain\n\ttext\n",
                "\n\n    plain\n\t    text\n",
                "end",
                0,
            ),
            ("", "- é\n- b", "  - é\n  - b", "", 2),
        ] {
            let text = format!("{before}{words}{tail}");
            let shifted = format!("{before}{moved}{tail}");
            let mut edit = TextEdit::new(text.as_str());
            let (a, b) = (before.len() + offset, before.len() + words.len());
            edit.set_selection(b, a);
            assert!(indent(&mut edit, false));
            assert_eq!(edit.text, shifted);
            assert!(edit.focus < edit.anchor);
            assert_eq!(edit.anchor, before.len() + moved.len());
            edit.undo();
            assert_eq!(edit.text, text);
            assert_eq!((edit.anchor, edit.focus), (b, a));
            edit.redo();
            assert_eq!(edit.text, shifted);
            assert!(indent(&mut edit, true));
            assert_eq!(edit.text, text);
            assert_eq!((edit.anchor, edit.focus), (b, a));
        }
    }

    #[test]
    fn shift_tab_outdents_to_the_enclosing_list() {
        for (text, want) in [
            ("- a\n  - b\n   - c", "- a\n  - b\n- c|"),
            ("1. a\n   1. b\n    1. c", "1. a\n   1. b\n1. c|"),
            ("- a\n  1. b\n    - c", "- a\n  1. b\n- c|"),
            (
                "- a\n  - b\n    - c\n     - d",
                "- a\n  - b\n    - c\n  - d|",
            ),
            (
                "1. a\n   - b\n     - c\n      - d",
                "1. a\n   - b\n     - c\n   - d|",
            ),
            ("   - a", "- a|"),
        ] {
            assert_eq!(
                typed(text, text.len(), |e| indent(e, true)).as_deref(),
                Some(want)
            );
        }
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
