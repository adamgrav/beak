//! Changes to Markdown files as they read, in place of their lines in the diff.
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use rune::{
    Color, Cursor, El, GridTrack, Span, TextHighlight, TextStyle, Tx, col, rich, row, text,
};
use rune_kit::Kit;
use rune_kit::syntax::Highlighter;

use crate::State;
use crate::markdown::{self, BOX, LINE, OUTLINE, QUOTE, RULES, WIDTH, is_markdown};
use crate::prose::{self, Block, Body, Edit, Marker, Pair, Word, Words};
use crate::table::Align;
use crate::theme::{self, ADDED, DELETED, FAINT, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};

/// The commit, side and path of a file in the diff.
type Key = (Option<String>, bool, String);

/// How many blocks show around one that changed.
const AROUND: usize = 1;
/// Fewer than this are not worth hiding.
const FEW: usize = 3;
const INDENT: f32 = 32.0;
/// How far left of the page the bars stand that mark what changed.
const BAR_AT: f32 = -16.0;

#[derive(Default)]
pub struct Pages {
    /// Whether Markdown files show as they read.
    pub on: bool,
    /// The files that show their name alone.
    folded: BTreeSet<Key>,
    /// The runs of unchanged blocks that were opened, by their first block.
    opened: HashSet<(Key, usize)>,
    cache: RefCell<HashMap<Key, Rc<Compared>>>,
}

/// Two versions of a file, and what changed between them.
struct Compared {
    old: Version,
    new: Version,
    pairs: Vec<Pair>,
    shows: Vec<bool>,
    details: HashMap<usize, Details>,
}

/// The layout estimate and the visible page must include the same removed rows.
struct Details {
    rows: Vec<Pair>,
    columns: Vec<Pair>,
}

impl Details {
    fn compare(old: &Body, new: &Body) -> Option<Details> {
        let (columns, rows) = match (old, new) {
            (Body::Prose(a), Body::Prose(b)) => (Vec::new(), prose::compare_lines(a, b)),
            (Body::Table(_, a), Body::Table(_, b)) => prose::compare_tables(a, b),
            (Body::Code(_, a), Body::Code(_, b)) => (Vec::new(), prose::compare_code(a, b)),
            _ => return None,
        };
        Some(Self { rows, columns })
    }
}

struct Version {
    text: String,
    blocks: Vec<Block>,
    /// The lines that say where links by name lead.
    names: String,
}

impl Version {
    fn new(text: &str) -> Version {
        let named = |l: &&str| l.trim_start().starts_with('[') && l.contains("]:");
        Version {
            text: text.to_owned(),
            blocks: prose::blocks(text),
            names: text.lines().filter(named).collect::<Vec<_>>().join("\n"),
        }
    }

    /// The source of block `i`, to be read by itself.
    fn source(&self, i: usize) -> String {
        let source = self.text[self.blocks[i].range.clone()].trim_end();
        format!("{source}\n\n{}", self.names)
    }
}

/// What became of something, for its colours.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Same,
    Changed,
    Removed,
    Added,
}

impl Fate {
    fn of(pair: Pair) -> Fate {
        match pair {
            Pair::Same(..) => Fate::Same,
            Pair::Changed(..) => Fate::Changed,
            Pair::Removed(_) => Fate::Removed,
            Pair::Added(_) => Fate::Added,
        }
    }

    fn color(self) -> Color {
        match self {
            Fate::Same => Color::TRANSPARENT,
            Fate::Changed => hex(MODIFIED),
            Fate::Removed => hex(DELETED),
            Fate::Added => hex(ADDED),
        }
    }

    /// The ground of a whole line or block.
    fn ground(self) -> Color {
        match self {
            Fate::Removed | Fate::Added => self.color().alpha(0.1),
            _ => Color::TRANSPARENT,
        }
    }
}

impl State {
    /// Whether the diff shows `file` as it reads.
    pub fn is_page(&self, file: usize) -> bool {
        let path = self.shown.get(file).map(|(_, _, path)| path);
        self.pages.on && path.is_some_and(|p| is_markdown(p)) && self.versions(file).is_some()
    }

    /// Whether the diff has files that can show as they read.
    pub fn has_pages(&self) -> bool {
        self.shown.iter().any(|(_, _, path)| is_markdown(path))
    }

    /// The text of `file` before and after.
    fn versions(&self, file: usize) -> Option<(&str, &str)> {
        let c = self.change(file).filter(|c| !c.binary)?;
        let draft =
            (self.is_live(file) && crate::edit::holds_text(c)).then(|| self.edits.overlay(&c.path));
        Some((&c.old, draft.flatten().unwrap_or(&c.new)))
    }

    /// Whether `file` shows its name alone.
    pub fn is_folded(&self, file: usize) -> bool {
        if self.is_page(file) {
            self.pages.folded.contains(&self.shown[file])
        } else {
            self.diff.collapsed(file)
        }
    }

    pub fn fold(&mut self, file: usize, folded: bool) {
        if !self.is_page(file) {
            self.diff.set_collapsed(file, folded);
        } else if folded {
            self.pages.folded.insert(self.shown[file].clone());
            self.diff.set_collapsed(file, true);
        } else {
            self.pages.folded.remove(&self.shown[file]);
            self.diff.show_file_note(file);
        }
    }

    /// Has the page of a file that does not show be open the next time.
    pub fn unfold_page(&mut self, key: &Key) {
        if self.pages.folded.remove(key)
            && let Some(file) = self.shown.iter().position(|k| k == key)
            && self.is_page(file)
        {
            self.diff.show_file_note(file);
        }
    }

    /// Shows Markdown files as they read, or their lines.
    pub fn show_pages(&mut self, on: bool) {
        if self.pages.on == on {
            return;
        }
        self.diff.stop_edit();
        let folded: Vec<bool> = (0..self.shown.len()).map(|i| self.is_folded(i)).collect();
        self.pages.on = on;
        for (file, folded) in folded.into_iter().enumerate() {
            self.fold(file, folded);
        }
    }

    /// Forgets the files that the diff doesn't show any more.
    pub fn keep_pages(&mut self) {
        let shown: HashSet<&Key> = self.shown.iter().collect();
        self.pages.cache.get_mut().retain(|k, _| shown.contains(k));
        self.pages.opened.retain(|(k, _)| shown.contains(k));
        for file in 0..self.shown.len() {
            if self.is_page(file) {
                self.fold(file, self.is_folded(file));
            }
        }
    }

    fn compared(&self, file: usize) -> Option<Rc<Compared>> {
        let (old, new) = self.versions(file)?;
        Some(self.compare_page(file, old, new, true))
    }

    fn compare_page(&self, file: usize, old: &str, new: &str, keep: bool) -> Rc<Compared> {
        let key = &self.shown[file];
        let mut cache = self.pages.cache.borrow_mut();
        if let Some(c) = cache.get(key)
            && c.old.text == old
            && c.new.text == new
        {
            return c.clone();
        }
        let (old, new) = (Version::new(old), Version::new(new));
        let pairs = prose::compare(&old.blocks, &new.blocks);
        let shows = shows(&pairs);
        let details = pairs
            .iter()
            .enumerate()
            .filter_map(|(at, pair)| {
                let Pair::Changed(i, j) = *pair else {
                    return None;
                };
                let rows = Details::compare(&old.blocks[i].body, &new.blocks[j].body)?;
                Some((at, rows))
            })
            .collect();
        let compared = Rc::new(Compared {
            details,
            old,
            new,
            pairs,
            shows,
        });
        if keep {
            cache.insert(key.clone(), compared.clone());
        }
        compared
    }
}

/// The pairs that changed, or are next to one that changed.
fn shows(pairs: &[Pair]) -> Vec<bool> {
    (0..pairs.len())
        .map(|i| {
            let near = i.saturating_sub(AROUND)..(i + AROUND + 1).min(pairs.len());
            pairs[near].iter().any(|p| Fate::of(*p) != Fate::Same)
        })
        .collect()
}

enum Entry {
    Fold(usize, usize),
    Block(usize),
}

/// Keep the same runs of unchanged blocks in layout and in the scroll estimate.
fn entries<'a>(s: &'a State, file: usize, c: &'a Compared) -> impl Iterator<Item = Entry> + 'a {
    let mut at = 0;
    let mut until = 0;
    std::iter::from_fn(move || {
        if at >= c.pairs.len() {
            return None;
        }
        let start = at;
        if at >= until {
            let count = c.shows[at..].iter().take_while(|show| !**show).count();
            until = at + count;
            if count >= FEW && !s.pages.opened.contains(&(s.shown[file].clone(), at)) {
                at = until;
                return Some(Entry::Fold(start, count));
            }
        }
        at += 1;
        Some(Entry::Block(start))
    })
}

/// Estimate a page before the virtual list mounts it. Count the blocks,
/// line heights, rules and padding, without building any controls or decoding
/// images. Layout takes over for wrapped lines and variable-size content.
pub fn estimate(s: &State, file: usize) -> Option<f32> {
    let (old, new) = s.versions(file)?;
    // Rune can ask about every unseen page in one frame. For large files
    // use the hunk counts already computed by the worker. A page may be
    // taller than the largest estimate Rune accepts.
    if old.len() + new.len() > 32 * 1024 {
        let rows: usize = s
            .diff
            .files()
            .get(file)?
            .hunks
            .iter()
            .map(|h| h.new_count.max(h.old_count) as usize)
            .sum();
        return Some((56.0 + 23.0 * rows.max(1) as f32).min(1_000_000.0));
    }
    let c = s.compare_page(file, old, new, false);
    let mut height = 48.0;
    for (n, item) in entries(s, file, &c).enumerate() {
        let Entry::Block(at) = item else {
            height += 56.0;
            continue;
        };
        let pair = c.pairs[at];
        let body = match pair {
            Pair::Same(_, j) | Pair::Added(j) | Pair::Changed(_, j) => &c.new.blocks[j].body,
            Pair::Removed(i) => &c.old.blocks[i].body,
        };
        height += if n == 0 { 8.0 } else { above(body) };
        let rows = c.details.get(&at).map(|d| d.rows.as_slice());
        let count = |n| rows.map_or(n, <[Pair]>::len) as f32;
        height += match body {
            Body::Prose(lines) => {
                let measure = |i: usize, line: &prose::Line| {
                    let gap = if i == 0 {
                        0.0
                    } else if line.marker.is_some() {
                        4.0
                    } else {
                        8.0
                    };
                    let text = if line.level == 0 {
                        23.0
                    } else {
                        markdown::HEADINGS[usize::from(line.level) - 1].1
                    };
                    let rule = match (rows.is_some(), line.level) {
                        (false, 1) => 9.0,
                        (false, 2) => 7.0,
                        _ => 0.0,
                    };
                    let breaks: usize = line
                        .words
                        .iter()
                        .map(|w| w.text.matches('\n').count())
                        .sum();
                    gap + text * (1 + breaks) as f32 + rule
                };
                if let (Pair::Changed(i, _), Some(rows)) = (pair, rows)
                    && let Body::Prose(old) = &c.old.blocks[i].body
                {
                    rows.iter()
                        .enumerate()
                        .map(|(n, pair)| {
                            let line = match *pair {
                                Pair::Removed(i) => &old[i],
                                Pair::Same(_, j) | Pair::Added(j) | Pair::Changed(_, j) => {
                                    &lines[j]
                                }
                            };
                            measure(n, line)
                        })
                        .sum::<f32>()
                } else {
                    lines
                        .iter()
                        .enumerate()
                        .map(|(i, line)| measure(i, line))
                        .sum()
                }
            }
            Body::Table(_, lines) => 2.0 + 35.0 * count(lines.len()),
            Body::Code(_, lines) => 20.0 + 19.0 * count(lines.len()),
            Body::Other(source) => 23.0 * source.lines().count().max(1) as f32,
        };
    }
    if c.pairs.iter().all(|p| Fate::of(*p) == Fate::Same) {
        height += 40.0;
    }
    Some(height)
}

/// `file` as it reads, with what changed in it marked.
pub fn view(s: &State, file: usize, k: &Kit) -> Option<El> {
    let c = s.compared(file)?;
    let mut page = col().w_full().max_w(WIDTH);
    for (n, item) in entries(s, file, &c).enumerate() {
        page = page.child(match item {
            Entry::Fold(at, count) => fold((s.shown[file].clone(), at), count, k),
            Entry::Block(at) => block(s, file, &c, at, n == 0, k),
        });
    }
    if c.pairs.iter().all(|p| Fate::of(*p) == Fate::Same) {
        let words = "Nothing that shows on the page has changed. See Source for the lines.";
        page = page.child(
            row()
                .key("same")
                .py(12.0)
                .child(text(words).font(k.ty.ui).color(hex(MUTED))),
        );
    }
    Some(
        col()
            .key("page")
            .w_full()
            .px(48.0)
            .pt(8.0)
            .pb(40.0)
            .items_center()
            .child(page),
    )
}

fn fold(id: (Key, usize), hidden: usize, k: &Kit) -> El {
    let label = format!("{hidden} unmodified blocks");
    row()
        .key(format!("fold-{}", id.1))
        .w_full()
        .my(12.0)
        .h(32.0)
        .px(12.0)
        .items_center()
        .radius(6.0)
        .fill(hex(SEPARATOR))
        .role("button")
        .label(format!("Show {label}"))
        .hover(hex("#333333"))
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State, _: &mut Tx| {
            s.pages.opened.insert(id.clone());
        })
        .child(text(label).font(k.ty.ui).color(hex(FAINT)))
}

/// The room above a block.
fn above(body: &Body) -> f32 {
    match body {
        Body::Prose(lines) => match lines.first().map_or(0, |l| l.level) {
            0 => 12.0,
            1 | 2 => 24.0,
            _ => 20.0,
        },
        _ => 14.0,
    }
}

fn block(s: &State, file: usize, c: &Compared, at: usize, first: bool, k: &Kit) -> El {
    let pair = c.pairs[at];
    let fate = Fate::of(pair);
    let path = &s.shown[file].2;
    let whole = |v: &Version, i: usize| {
        let source = v.source(i);
        col()
            .w_full()
            .child(markdown::reader(s, path, &source, k).build(k))
    };
    let (body, inside) = match pair {
        Pair::Same(_, j) => (&c.new.blocks[j].body, whole(&c.new, j)),
        Pair::Added(j) => (&c.new.blocks[j].body, whole(&c.new, j)),
        Pair::Removed(i) => (&c.old.blocks[i].body, whole(&c.old, i)),
        Pair::Changed(i, j) => {
            let (a, b) = (&c.old.blocks[i].body, &c.new.blocks[j].body);
            let inside = match (a, b, c.details.get(&at)) {
                (Body::Prose(a), Body::Prose(b), Some(d)) => lines(a, b, &d.rows, k),
                (Body::Table(_, a), Body::Table(aligns, b), Some(d)) => table(a, b, aligns, d, k),
                (Body::Code(_, a), Body::Code(info, b), Some(d)) => code(a, b, info, &d.rows, k),
                _ => col()
                    .w_full()
                    .child(whole(&c.old, i))
                    .child(whole(&c.new, j)),
            };
            (b, inside)
        }
    };
    let room = if first { 8.0 } else { above(body) };
    let outer = col().key(format!("block-{at}")).w_full().pt(room);
    let mut inner = row().w_full().child(inside);
    // The lines of a list each have their own.
    let listed = fate == Fate::Changed && matches!(body, Body::Prose(lines) if lines.len() > 1);
    if fate != Fate::Same && !listed {
        inner = inner.child(bar(fate));
    }
    if matches!(fate, Fate::Added | Fate::Removed) {
        // Behind the text, and a little wider than it.
        let ground = row().radius(4.0).fill(fate.ground());
        let ground = ground.pin(Some(-8.0), Some(-3.0), Some(-8.0), Some(-3.0));
        inner = row().w_full().child(ground).child(inner);
    }
    let label = match fate {
        Fate::Added => "Added",
        Fate::Removed => "Removed",
        Fate::Changed => "Changed",
        Fate::Same => return outer.child(inner),
    };
    outer.role("group").label(label).child(inner)
}

fn bar(fate: Fate) -> El {
    row()
        .key("bar")
        .w(3.0)
        .h_full()
        .radius(1.5)
        .fill(fate.color())
        .pin(Some(BAR_AT), Some(0.0), None, None)
}

fn body_font(level: u8, k: &Kit) -> TextStyle {
    let (size, line_height, weight) = match level {
        0 => (14.0, 23.0, 400.0),
        level => {
            let (size, line_height) = markdown::HEADINGS[usize::from(level) - 1];
            (size, line_height, 600.0)
        }
    };
    TextStyle {
        size,
        line_height,
        weight,
        ..k.ty.ui
    }
}

/// Words with those that came and went marked.
fn sentence(words: &[Edit<Word>], font: TextStyle) -> El {
    let mut all = String::new();
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    let mut marks: Vec<(Range<usize>, Color)> = Vec::new();
    for word in words {
        let (word, fate) = match word {
            Edit::Same(w) => (w, Fate::Same),
            Edit::Removed(w) => (w, Fate::Removed),
            Edit::Added(w) => (w, Fate::Added),
        };
        let start = all.len();
        // One that only moved the end of a line would show as nothing.
        let text = if fate == Fate::Removed {
            word.text.replace('\n', " ")
        } else {
            word.text.clone()
        };
        all.push_str(&text);
        let range = start..all.len();
        let mut span = Span::new(range.start, range.end);
        let look = &word.look;
        if look.bold {
            span = span.weight(600.0);
        }
        if look.italic {
            span = span.italic();
        }
        if look.code {
            span = span.mono().size(font.size * 0.89);
            if fate == Fate::Same {
                span = span.bg(hex("#262626"), 2.0);
            }
        }
        if look.link.is_some() {
            span = span.color(hex(MODIFIED));
        }
        if fate == Fate::Removed {
            span = span.color(hex("#ff8a93"));
        }
        spans.push(span);
        if look.struck || fate == Fate::Removed {
            strikes.push((range.start, range.end, None));
        }
        if fate != Fate::Same {
            let ground = fate.color().alpha(0.28);
            match marks.last_mut() {
                Some((last, color)) if last.end == start && *color == ground => {
                    last.end = range.end;
                }
                _ => marks.push((range, ground)),
            }
        }
    }
    let marks = marks.into_iter();
    let marks = marks.map(|(r, color)| TextHighlight::new(r, color).radius(3.0).vpad(1.0));
    rich(all, spans)
        .font(font)
        .color(hex(TEXT))
        .strikes(strikes)
        .text_highlights(marks)
        .min_w(0.0)
        .shrink()
}

fn all_same(words: &Words) -> Vec<Edit<Word>> {
    words.iter().cloned().map(Edit::Same).collect()
}

/// A checkbox, with a ring in the colour of what became of it.
fn tick(done: bool, fate: Fate, k: &Kit) -> El {
    let ring = if fate == Fate::Same {
        hex(OUTLINE)
    } else {
        fate.color()
    };
    let mark = done.then(|| {
        text("\u{2713}")
            .font(TextStyle {
                size: 11.0,
                line_height: BOX,
                ..k.ty.ui
            })
            .color(hex(TEXT))
    });
    row()
        .w(BOX)
        .h(BOX)
        .center()
        .shrink_by(0.0)
        .radius(4.0)
        .border(1.0, ring)
        .role("checkbox")
        .checked(done)
        .children(mark)
}

fn lines(a: &[prose::Line], b: &[prose::Line], pairs: &[Pair], k: &Kit) -> El {
    let alone = b.len() == 1;
    let mut out = col().w_full();
    for (n, &pair) in pairs.iter().enumerate() {
        let fate = Fate::of(pair);
        let (line, words) = match pair {
            Pair::Same(_, j) | Pair::Added(j) => (&b[j], all_same(&b[j].words)),
            Pair::Removed(i) => (&a[i], all_same(&a[i].words)),
            Pair::Changed(i, j) => (&b[j], prose::merge(&a[i].words, &b[j].words)),
        };
        let font = body_font(line.level, k);
        let muted = |s: String| text(s).font(font).color(hex(MUTED));
        let marker = line.marker.as_ref().map(|marker| {
            let before = match pair {
                Pair::Changed(i, _) => a[i].marker.as_ref(),
                _ => None,
            };
            let mark = match marker {
                Marker::Bullet => row().child(muted("\u{2022}".into())),
                Marker::Number(n) => row().child(muted(format!("{n}."))),
                Marker::Task(done) => match before {
                    Some(Marker::Task(was)) if was != done => row()
                        .gap(4.0)
                        .child(tick(*was, Fate::Removed, k))
                        .child(tick(*done, Fate::Added, k)),
                    _ => row().child(tick(*done, Fate::Same, k)),
                },
            };
            mark.h(font.line_height)
                .items_center()
                .pin(None, Some(0.0), None, None)
        });
        let twice = matches!(
            (pair, &line.marker),
            (Pair::Changed(i, _), Some(Marker::Task(done)))
                if a[i].marker == Some(Marker::Task(!done))
        );
        let indent = INDENT * line.depth as f32;
        let at = indent - if line.marker.is_some() { 24.0 } else { 0.0 };
        let marker = marker.map(|m| m.pin(Some(at.max(0.0)), Some(0.0), None, None));
        let quotes = (0..line.quotes).map(|q| {
            row()
                .key(format!("quote-{q}"))
                .w(3.0)
                .h_full()
                .fill(hex(QUOTE))
                .pin(Some(q as f32 * 16.0), Some(0.0), None, None)
        });
        let left = indent + 16.0 * line.quotes as f32 + if twice { 20.0 } else { 0.0 };
        let apart = if line.marker.is_some() { 4.0 } else { 8.0 };
        let el = row()
            .key(format!("line-{n}"))
            .w_full()
            .mt(if n == 0 { 0.0 } else { apart })
            .pl(left)
            .radius(3.0)
            .fill(fate.ground())
            .child(sentence(&words, font))
            .children(quotes)
            .children(marker);
        // The block has a bar of its own.
        let el = if alone || fate == Fate::Same {
            el
        } else {
            el.child(bar(fate))
        };
        out = out.child(el);
    }
    out
}

fn table(a: &[Vec<Words>], b: &[Vec<Words>], aligns: &[Align], details: &Details, k: &Kit) -> El {
    let Details { columns, rows } = details;
    let cell_of = |t: &[Vec<Words>], r: usize, c: usize| -> Words {
        t.get(r).and_then(|r| r.get(c)).cloned().unwrap_or_default()
    };
    let mut grid = col()
        .key("table")
        .role("table")
        .grid_columns(&vec![GridTrack::auto(); columns.len()])
        .border(1.0, hex(LINE))
        .radius(6.0);
    for (r, pair) in rows.iter().enumerate() {
        for (c, column) in columns.iter().enumerate() {
            // An added column has nothing in a row that is gone, and the other way around.
            let (old, new) = match *pair {
                Pair::Same(i, j) | Pair::Changed(i, j) => (Some(i), Some(j)),
                Pair::Removed(i) => (Some(i), None),
                Pair::Added(j) => (None, Some(j)),
            };
            let (from, to) = match *column {
                Pair::Same(i, j) | Pair::Changed(i, j) => (Some(i), Some(j)),
                Pair::Removed(i) => (Some(i), None),
                Pair::Added(j) => (None, Some(j)),
            };
            let was = old.zip(from).map(|(r, c)| cell_of(a, r, c));
            let is = new.zip(to).map(|(r, c)| cell_of(b, r, c));
            let (words, fate) = match (was, is) {
                (Some(was), Some(is)) => (prose::merge(&was, &is), Fate::Same),
                (Some(was), None) => (all_same(&was), Fate::Removed),
                (None, Some(is)) => (all_same(&is), Fate::Added),
                (None, None) => (Vec::new(), Fate::of(*pair)),
            };
            let mut font = body_font(0, k);
            if r == 0 {
                font.weight = 600.0;
            }
            let sides = [
                0.0,
                f32::from(c + 1 < columns.len()),
                f32::from(r + 1 < rows.len()),
                0.0,
            ];
            let cell = row()
                .key(format!("{r}-{c}"))
                .role("cell")
                .w_full()
                .min_h(35.0)
                .px(10.0)
                .py(6.0)
                .fill(fate.ground())
                .border_sides(sides, hex(RULES))
                .child(sentence(&words, font));
            let align = to.and_then(|to| aligns.get(to));
            let cell = match align {
                Some(Align::Right) => cell.justify_end(),
                Some(Align::Center) => cell.justify_center(),
                _ => cell,
            };
            grid = grid.child(cell.grid_place(c, 1, r, 1));
        }
    }
    row().w_full().child(col().max_w(WIDTH).child(grid))
}

fn code(a: &[String], b: &[String], info: &str, pairs: &[Pair], k: &Kit) -> El {
    let font = TextStyle {
        size: 12.5,
        line_height: 19.0,
        ..theme::code_font(k)
    };
    let lang = info.split([' ', ',']).next().filter(|l| !l.is_empty());
    let mut out = col()
        .w_full()
        .py(10.0)
        .radius(6.0)
        .fill(hex(PANEL))
        .border(1.0, hex(SEPARATOR));
    for (n, &pair) in pairs.iter().enumerate() {
        let line = match pair {
            Pair::Same(_, j) | Pair::Added(j) | Pair::Changed(_, j) => &b[j],
            Pair::Removed(i) => &a[i],
        };
        let colors = Highlighter::builtin().highlight(lang, line);
        let spans = theme::syntax(k).spans(&colors, 0);
        let fate = Fate::of(pair);
        out = out.child(
            row()
                .key(format!("code-{n}"))
                .w_full()
                .px(12.0)
                .min_h(font.line_height)
                .fill(fate.ground())
                .child(
                    rich(line.clone(), spans)
                        .font(font)
                        .color(hex(TEXT))
                        .min_w(0.0)
                        .shrink(),
                ),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unvisited_page_counts_hard_breaks_in_unchanged_prose() {
        let mut f = crate::simulate::Scene::new("hard-breaks");
        let text = "line  \n".repeat(19) + "last\n\n";
        f.write("a.md", &(text.clone() + "before\n"));
        f.commit("original");
        f.write("a.md", &(text + "after\n"));
        f.work();
        f.run(|s, tx| {
            s.open_diff(crate::diff_tabs::View::all(None), true, tx);
            s.show_pages(true);
            let height = estimate(s, 0).unwrap();
            assert!(height >= 21.0 * 23.0, "height for 21 lines was {height}");
            assert!(s.pages.cache.borrow().is_empty());
        });
    }

    #[test]
    fn estimating_a_large_unvisited_page_uses_only_the_diff() {
        let mut f = crate::simulate::Scene::new("estimate-large-page");
        f.write("a.md", "# Before\n");
        f.commit("base");
        f.write("a.md", &"word word word word\n\n".repeat(2000));
        f.work();
        f.run(|s, tx| {
            s.open_diff(crate::diff_tabs::View::all(None), true, tx);
            s.show_pages(true);
            let height = estimate(s, 0).unwrap();
            assert!(height >= 2000.0 * 23.0);
            assert!(s.pages.cache.borrow().is_empty());
        });
    }

    #[test]
    fn unvisited_pages_count_removed_lines_too() {
        let mut f = crate::simulate::Scene::new("page-removed");
        f.write("a.md", "- a\n- b\n- c\n- d\n");
        f.write("b.md", "~~~\nfoo\nbar\nbaz\n~~~\n");
        f.write("c.md", "| Key |\n| --- |\n| first |\n| second |\n");
        f.commit("base");
        f.write("a.md", "- a\n- c\n- d\n");
        f.write("b.md", "~~~\nfoo\nbaz\n~~~\n");
        f.write("c.md", "| Key |\n| --- |\n| first |\n");
        f.work();
        f.run(|s, tx| {
            s.open_diff(crate::diff_tabs::View::all(None), true, tx);
            s.show_pages(true);
            for i in 0..3 {
                assert!(matches!(
                    s.compared(i).unwrap().pairs[..],
                    [Pair::Changed(0, 0)]
                ));
            }
            assert_eq!(estimate(s, 0), Some(56.0 + 4.0 * 23.0 + 3.0 * 4.0));
            assert_eq!(estimate(s, 1), Some(56.0 + 20.0 + 3.0 * 19.0));
            assert_eq!(estimate(s, 2), Some(56.0 + 2.0 + 3.0 * 35.0));
        });
    }

    #[test]
    fn a_page_keeps_the_saved_version_while_waiting_for_git() {
        let mut f = crate::simulate::Scene::new("page-saved");
        f.write("a.md", "# Before\n");
        f.commit("base");
        f.write("a.md", "# On disk\n");
        f.work();
        f.run(|s, tx| {
            s.open_diff(crate::diff_tabs::View::all(None), true, tx);
            s.show_pages(true);
            s.edits.opened("a.md", "# On disk\n");
            s.edits.changed("a.md", "# My edit\n".into());
            s.fill_diff();
            assert_eq!(s.compared(0).unwrap().new.text, "# My edit\n");
            s.save(vec!["a.md".into()], false, crate::edit::Then::Stay, tx);
            assert!(s.edits.draft("a.md").is_none());
            s.fill_diff();
            assert_eq!(s.compared(0).unwrap().new.text, "# My edit\n");
        });
        assert_eq!(f.text("a.md"), "# My edit\n");
    }

    #[test]
    fn opening_an_unchanged_run_reveals_every_block() {
        let mut s = State::load("fold".into(), None);
        let key = (None, false, "story.md".into());
        s.shown.push(key.clone());
        let pairs = vec![
            Pair::Same(0, 0),
            Pair::Same(1, 1),
            Pair::Same(2, 2),
            Pair::Same(3, 3),
            Pair::Same(4, 4),
            Pair::Changed(5, 5),
        ];
        let c = Compared {
            old: Version::new(""),
            new: Version::new(""),
            shows: shows(&pairs),
            details: HashMap::new(),
            pairs,
        };
        assert!(matches!(entries(&s, 0, &c).next(), Some(Entry::Fold(0, 4))));
        s.pages.opened.insert((key, 0));
        assert!(
            entries(&s, 0, &c)
                .enumerate()
                .all(|(i, e)| matches!(e, Entry::Block(j) if j == i))
        );
        assert_eq!(entries(&s, 0, &c).count(), 6);
    }

    #[test]
    fn shows_changed_blocks_and_their_neighbours() {
        let pairs = [
            Pair::Removed(0),
            Pair::Same(1, 1),
            Pair::Same(2, 2),
            Pair::Same(3, 3),
            Pair::Same(4, 4),
            Pair::Same(5, 5),
            Pair::Added(6),
        ];
        assert_eq!(
            shows(&pairs),
            vec![true, true, false, false, false, true, true]
        );
        let same = [Pair::Same(0, 0), Pair::Same(1, 1)];
        assert!(shows(&same).iter().all(|shown| !shown));
    }
}
