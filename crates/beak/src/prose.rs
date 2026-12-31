//! What changed between two versions of a Markdown text, as a reader of it would see it.
use std::collections::HashMap;
use std::ops::Range;

use rune_markdown::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::markdown::front_matter;
use crate::table::Align;

/// How a word looks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub struck: bool,
    /// Where it leads.
    pub link: Option<String>,
}

/// A run of letters and digits, a space, or any other sign.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub look: Look,
}

pub type Words = Vec<Word>;

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

/// A line of prose: a paragraph, a heading, or a part of a list or quote.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// How many lists and quotes it is in.
    pub depth: usize,
    pub quotes: usize,
    pub marker: Option<Marker>,
    /// Of a heading, from 1, or else 0.
    pub level: u8,
    pub words: Words,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Prose(Vec<Line>),
    Table(Vec<Align>, Vec<Vec<Words>>),
    /// The language and the lines.
    Code(String, Vec<String>),
    /// Anything else, as its source.
    Other(String),
}

/// A block of the text at its top level.
#[derive(Clone, Debug)]
pub struct Block {
    pub range: Range<usize>,
    pub body: Body,
}

/// What became of something.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit<T> {
    Same(T),
    Removed(T),
    Added(T),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pair {
    Same(usize, usize),
    Changed(usize, usize),
    Removed(usize),
    Added(usize),
}

fn words(text: &str, look: &Look, out: &mut Words) {
    let kind = |c: char| match c {
        c if c.is_alphanumeric() => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut last = None;
    for c in text.chars() {
        let kind = kind(c);
        match out.last_mut() {
            Some(word) if last == Some(kind) && kind < 2 => word.text.push(c),
            _ => out.push(Word {
                text: c.to_string(),
                look: look.clone(),
            }),
        }
        last = Some(kind);
    }
}

fn align(a: &Alignment) -> Align {
    match a {
        Alignment::None => Align::None,
        Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

fn level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// A block in the making.
#[derive(Default)]
struct Reader {
    /// The number of the next item of each list that is open.
    lists: Vec<Option<u64>>,
    quotes: usize,
    look: Look,
    lines: Vec<Line>,
    /// The marker of an item whose first line is still to come.
    marker: Option<Marker>,
    /// Whether the next words go on in the last line.
    going: bool,
    table: Option<(Vec<Align>, Vec<Vec<Words>>)>,
    code: Option<(String, String)>,
    /// It has something that is not made of words.
    other: bool,
}

impl Reader {
    fn line(&mut self, level: u8) {
        self.lines.push(Line {
            depth: self.lists.len(),
            quotes: self.quotes,
            marker: self.marker.take(),
            level,
            words: Vec::new(),
        });
        self.going = true;
    }

    fn say(&mut self, text: &str) {
        if let Some((_, rows)) = &mut self.table {
            if let Some(cell) = rows.last_mut().and_then(|r| r.last_mut()) {
                words(text, &self.look, cell);
            }
            return;
        }
        if !self.going {
            self.line(0);
        }
        if let Some(line) = self.lines.last_mut() {
            words(text, &self.look, &mut line.words);
        }
    }

    fn take(&mut self, event: &Event, depth: usize) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => self.going = false,
                Tag::Heading { level: l, .. } => self.line(level(*l)),
                Tag::BlockQuote(_) => {
                    self.quotes += 1;
                    self.going = false;
                }
                Tag::List(first) => {
                    // An item that starts with a list has a line for its marker.
                    if self.marker.is_some() {
                        self.line(0);
                    }
                    self.lists.push(*first);
                    self.going = false;
                }
                Tag::Item => {
                    self.going = false;
                    self.marker = Some(match self.lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            Marker::Number(*n - 1)
                        }
                        _ => Marker::Bullet,
                    });
                }
                Tag::Table(aligns) if depth == 0 => {
                    self.table = Some((aligns.iter().map(align).collect(), Vec::new()));
                }
                Tag::TableHead | Tag::TableRow => {
                    if let Some((_, rows)) = &mut self.table {
                        rows.push(Vec::new());
                    }
                }
                Tag::TableCell => {
                    if let Some(row) = self.table.as_mut().and_then(|(_, rows)| rows.last_mut()) {
                        row.push(Vec::new());
                    }
                }
                Tag::CodeBlock(kind) if depth == 0 => {
                    let info = match kind {
                        CodeBlockKind::Fenced(info) => info.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    self.other |= info.split([' ', ',']).next() == Some("mermaid");
                    self.code = Some((info, String::new()));
                }
                Tag::Emphasis => self.look.italic = true,
                Tag::Strong => self.look.bold = true,
                Tag::Strikethrough => self.look.struck = true,
                Tag::Link { dest_url, .. } => self.look.link = Some(dest_url.to_string()),
                _ => self.other = true,
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => self.going = false,
                TagEnd::Item => {
                    if self.marker.is_some() {
                        self.line(0);
                    }
                    self.going = false;
                }
                TagEnd::BlockQuote(_) => {
                    self.quotes -= 1;
                    self.going = false;
                }
                TagEnd::List(_) => {
                    self.lists.pop();
                    self.going = false;
                }
                TagEnd::Emphasis => self.look.italic = false,
                TagEnd::Strong => self.look.bold = false,
                TagEnd::Strikethrough => self.look.struck = false,
                TagEnd::Link => self.look.link = None,
                _ => {}
            },
            Event::Text(text) => match &mut self.code {
                Some((_, code)) => code.push_str(text),
                None => self.say(text),
            },
            Event::Code(text) => {
                self.look.code = true;
                self.say(text);
                self.look.code = false;
            }
            Event::SoftBreak => self.say(" "),
            Event::HardBreak => self.say("\n"),
            Event::TaskListMarker(done) => self.marker = Some(Marker::Task(*done)),
            Event::Html(html) | Event::InlineHtml(html) => {
                self.other |= !html.trim_start().starts_with("<!--");
            }
            _ => self.other = true,
        }
    }

    fn body(self, source: &str) -> Body {
        if self.other {
            return Body::Other(source.trim_end().to_owned());
        }
        if let Some((aligns, rows)) = self.table {
            return Body::Table(aligns, rows);
        }
        if let Some((info, code)) = self.code {
            return Body::Code(info, code.lines().map(str::to_owned).collect());
        }
        Body::Prose(self.lines)
    }
}

/// The blocks of `text`. What shows nothing is left out.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let front = front_matter(text).unwrap_or(0);
    if front > 0 {
        let source = text[..front].trim_end();
        out.push(Block {
            range: 0..source.len(),
            body: Body::Code("yaml".into(), source.lines().map(str::to_owned).collect()),
        });
    }
    let options = [
        Options::ENABLE_TABLES,
        Options::ENABLE_STRIKETHROUGH,
        Options::ENABLE_TASKLISTS,
        Options::ENABLE_AUTOLINKS,
    ];
    let options = options.into_iter().fold(Options::empty(), Options::union);
    let mut depth = 0;
    let mut start = 0;
    let mut reader = Reader::default();
    for (event, range) in Parser::new_ext(&text[front..], options).into_offset_iter() {
        let range = range.start + front..range.end + front;
        if depth == 0 {
            start = range.start;
            reader = Reader::default();
        }
        match event {
            Event::End(_) => depth -= 1,
            _ => reader.take(&event, depth),
        }
        if let Event::End(_) = event {
            reader.take(&event, depth);
        }
        if let Event::Start(_) = event {
            depth += 1;
        }
        if depth == 0 {
            let body = std::mem::take(&mut reader).body(&text[start..range.end]);
            if body != Body::Prose(Vec::new()) {
                out.push(Block {
                    range: start..range.end,
                    body,
                });
            }
        }
    }
    out
}

/// Pairs up what is the same in `a` and `b`, in order: as much of it as there is, unless they are
/// very long.
fn common<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    const MOST: usize = 4 << 20;
    let start = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let ends = a[start..].iter().rev().zip(b[start..].iter().rev());
    let end = ends.take_while(|(a, b)| a == b).count();
    let mut out: Vec<_> = (0..start).map(|i| (i, i)).collect();
    let (x, y) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    if !x.is_empty() && !y.is_empty() && x.len().saturating_mul(y.len()) <= MOST {
        let wide = y.len() + 1;
        let mut most = vec![0u32; (x.len() + 1) * wide];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                most[i * wide + j] = if x[i] == y[j] {
                    most[(i + 1) * wide + j + 1] + 1
                } else {
                    most[(i + 1) * wide + j].max(most[i * wide + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() && j < y.len() {
            if x[i] == y[j] {
                out.push((start + i, start + j));
                (i, j) = (i + 1, j + 1);
            } else if most[(i + 1) * wide + j] >= most[i * wide + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..end).rev().map(|i| (a.len() - 1 - i, b.len() - 1 - i)));
    out
}

/// How alike two runs of words are, from 0 to 1.
fn alike<'a>(a: impl Iterator<Item = &'a str>, b: impl Iterator<Item = &'a str>) -> f32 {
    let mut count: HashMap<&str, i32> = HashMap::new();
    let (mut all, mut both) = (0, 0);
    for word in a.filter(|w| !w.trim().is_empty()) {
        *count.entry(word).or_default() += 1;
        all += 1;
    }
    for word in b.filter(|w| !w.trim().is_empty()) {
        all += 1;
        if let Some(n) = count.get_mut(word).filter(|n| **n > 0) {
            *n -= 1;
            both += 2;
        }
    }
    if all == 0 {
        1.0
    } else {
        both as f32 / all as f32
    }
}

fn said(words: &Words) -> impl Iterator<Item = &str> {
    words.iter().map(|w| w.text.as_str())
}

fn alike_lines(a: &Line, b: &Line) -> f32 {
    if a.marker.is_some() == b.marker.is_some() && a.quotes == b.quotes {
        alike(said(&a.words), said(&b.words))
    } else {
        0.0
    }
}

fn alike_blocks(a: &Block, b: &Block) -> f32 {
    match (&a.body, &b.body) {
        (Body::Prose(a), Body::Prose(b)) => {
            let listed = |l: &[Line]| l.first().is_some_and(|l| l.marker.is_some());
            let headed = |l: &[Line]| l.first().is_some_and(|l| l.level > 0);
            if listed(a) != listed(b) || headed(a) != headed(b) {
                return 0.0;
            }
            let all = |l: &'_ [Line]| l.iter().flat_map(|l| l.words.clone()).collect::<Words>();
            let (a, b) = (all(a), all(b));
            alike(said(&a), said(&b))
        }
        (Body::Table(_, a), Body::Table(_, b)) => {
            let all = |t: &[Vec<Words>]| t.concat().concat();
            let (a, b) = (all(a), all(b));
            // Two tables where one was are likely the same one.
            alike(said(&a), said(&b)).max(0.5)
        }
        (Body::Code(_, a), Body::Code(_, b)) => {
            let words = |l: &'_ [String]| l.join(" ");
            let (a, b) = (words(a), words(b));
            alike(a.split(' '), b.split(' '))
        }
        _ => 0.0,
    }
}

/// Lines up `a` and `b`. What is not the same but `alike` enough is one thing that changed.
fn pairs<T>(
    a: &[T],
    b: &[T],
    same: Vec<(usize, usize)>,
    alike: impl Fn(&T, &T) -> f32,
) -> Vec<Pair> {
    const ENOUGH: f32 = 0.4;
    const MOST: usize = 10_000;
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let end = std::iter::once((a.len(), b.len()));
    for (to_i, to_j) in same.into_iter().chain(end) {
        let (n, m) = (to_i - i, to_j - j);
        let (mut x, mut y) = (0, 0);
        // Beyond the pairing limit the whole run is removed and added.
        // Don't allocate a matrix for a comparison we won't make.
        if n > 0 && m > 0 && n.saturating_mul(m) <= MOST {
            let mut score = vec![0.0f32; (n + 1) * (m + 1)];
            let mut fits = vec![0.0f32; n * m];
            let at = |x: usize, y: usize| x * (m + 1) + y;
            for x in (0..n).rev() {
                for y in (0..m).rev() {
                    let fit = alike(&a[i + x], &b[j + y]);
                    fits[x * m + y] = fit;
                    let both = if fit >= ENOUGH {
                        fit + score[at(x + 1, y + 1)]
                    } else {
                        0.0
                    };
                    score[at(x, y)] = both.max(score[at(x + 1, y)]).max(score[at(x, y + 1)]);
                }
            }
            while x < n && y < m {
                let fit = fits[x * m + y];
                let best = score[at(x, y)];
                if fit >= ENOUGH && best <= fit + score[at(x + 1, y + 1)] {
                    out.push(Pair::Changed(i + x, j + y));
                    (x, y) = (x + 1, y + 1);
                } else if best <= score[at(x + 1, y)] {
                    out.push(Pair::Removed(i + x));
                    x += 1;
                } else {
                    out.push(Pair::Added(j + y));
                    y += 1;
                }
            }
        }
        out.extend((x..n).map(|x| Pair::Removed(i + x)));
        out.extend((y..m).map(|y| Pair::Added(j + y)));
        if to_i < a.len() {
            out.push(Pair::Same(to_i, to_j));
        }
        (i, j) = (to_i + 1, to_j + 1);
    }
    out
}

pub fn compare(a: &[Block], b: &[Block]) -> Vec<Pair> {
    let bodies = |blocks: &'_ [Block]| blocks.iter().map(|b| b.body.clone()).collect::<Vec<_>>();
    pairs(a, b, common(&bodies(a), &bodies(b)), alike_blocks)
}

/// The number of an item changes with those above it, which nobody did.
fn numberless(line: &Line) -> Line {
    let mut line = line.clone();
    if let Some(Marker::Number(n)) = &mut line.marker {
        *n = 0;
    }
    line
}

pub fn compare_lines(a: &[Line], b: &[Line]) -> Vec<Pair> {
    let bare = |lines: &'_ [Line]| lines.iter().map(numberless).collect::<Vec<_>>();
    let (x, y) = (bare(a), bare(b));
    pairs(&x, &y, common(&x, &y), alike_lines)
}

pub fn compare_code(a: &[String], b: &[String]) -> Vec<Pair> {
    pairs(a, b, common(a, b), |_, _| 0.0)
}

/// Lines up the columns of two tables by their headers, and their rows.
pub fn compare_tables(a: &[Vec<Words>], b: &[Vec<Words>]) -> (Vec<Pair>, Vec<Pair>) {
    let head = |t: &'_ [Vec<Words>]| t.first().cloned().unwrap_or_default();
    let (x, y) = (head(a), head(b));
    let columns = if x.len() == y.len() {
        (0..x.len()).map(|i| Pair::Same(i, i)).collect()
    } else {
        pairs(&x, &y, common(&x, &y), |a, b| alike(said(a), said(b)))
    };
    // A row is the same if it is so in the columns that both have.
    let of = |t: &'_ [Vec<Words>], first: bool| -> Vec<Vec<Words>> {
        let cell = |row: &Vec<Words>, p: &Pair| match p {
            Pair::Same(i, j) | Pair::Changed(i, j) => Some(
                row.get(if first { *i } else { *j })
                    .cloned()
                    .unwrap_or_default(),
            ),
            _ => None,
        };
        let row = |row: &Vec<Words>| columns.iter().filter_map(|p| cell(row, p)).collect();
        t.iter().map(row).collect()
    };
    let (p, q) = (of(a, true), of(b, false));
    let alike_rows = |a: &Vec<Words>, b: &Vec<Words>| {
        // The first cell often says what a row is about.
        let named = a.first() == b.first() && a.first().is_some_and(|w| !w.is_empty());
        let (a, b) = (a.concat(), b.concat());
        let alike = alike(said(&a), said(&b));
        match (named, alike > 0.6) {
            (true, _) => alike.max(0.5),
            (false, true) => alike,
            (false, false) => 0.0,
        }
    };
    let rows = match (p.split_first(), q.split_first()) {
        (Some((head_a, p)), Some((head_b, q))) => {
            let head = if head_a == head_b {
                Pair::Same(0, 0)
            } else {
                Pair::Changed(0, 0)
            };
            let below = pairs(p, q, common(p, q), alike_rows).into_iter();
            let below = below.map(|pair| match pair {
                Pair::Same(i, j) => Pair::Same(i + 1, j + 1),
                Pair::Changed(i, j) => Pair::Changed(i + 1, j + 1),
                Pair::Removed(i) => Pair::Removed(i + 1),
                Pair::Added(j) => Pair::Added(j + 1),
            });
            std::iter::once(head).chain(below).collect()
        }
        _ => Vec::new(),
    };
    (columns, rows)
}

/// Both versions of a run of words in one.
pub fn merge(a: &Words, b: &Words) -> Vec<Edit<Word>> {
    let mut same = common(a, b);
    // With only a space the same between two changes, they are one.
    let kept = same.clone();
    let mut at = 0usize;
    same.retain(|&(i, j)| {
        let before = at.checked_sub(1).map(|n: usize| kept[n]);
        let after = kept.get(at + 1).copied();
        at += 1;
        // Something came or went on both sides of it, and in both versions.
        let joined = |(p, q): (usize, usize), (r, s): (usize, usize)| (r == p + 1, s == q + 1);
        let apart = before.zip(after).is_some_and(|(before, after)| {
            let (x, y) = (joined(before, (i, j)), joined((i, j), after));
            x != (true, true) && y != (true, true) && !(x.0 && y.0) && !(x.1 && y.1)
        });
        !(apart && a[i].text.trim().is_empty())
    });
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (to_i, to_j) in same.into_iter().chain([(a.len(), b.len())]) {
        out.extend(a[i..to_i].iter().cloned().map(Edit::Removed));
        out.extend(b[j..to_j].iter().cloned().map(Edit::Added));
        if let Some(word) = b.get(to_j) {
            out.push(Edit::Same(word.clone()));
        }
        (i, j) = (to_i + 1, to_j + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The changes as `[-removed-]` and `{+added+}`, block by block.
    fn shown(a: &str, b: &str) -> String {
        let (x, y) = (blocks(a), blocks(b));
        let lines = |block: &Block| match &block.body {
            Body::Prose(lines) => lines.clone(),
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        for pair in compare(&x, &y) {
            out.push(match pair {
                Pair::Same(..) => "=".to_owned(),
                Pair::Removed(i) => format!("- {}", a[x[i].range.clone()].trim_end()),
                Pair::Added(j) => format!("+ {}", b[y[j].range.clone()].trim_end()),
                Pair::Changed(i, j) => {
                    let (p, q) = (lines(&x[i]), lines(&y[j]));
                    let each = compare_lines(&p, &q).into_iter().map(|pair| match pair {
                        Pair::Same(..) => "=".to_owned(),
                        Pair::Removed(i) => format!("-{i}"),
                        Pair::Added(j) => format!("+{j}"),
                        Pair::Changed(i, j) => inline(&merge(&p[i].words, &q[j].words)),
                    });
                    format!("~ {}", each.collect::<Vec<_>>().join(" / "))
                }
            });
        }
        out.join("\n")
    }

    fn inline(words: &[Edit<Word>]) -> String {
        let mut out = String::new();
        for word in words {
            match word {
                Edit::Same(w) => out.push_str(&w.text),
                Edit::Removed(w) => out.push_str(&format!("[-{}-]", w.text)),
                Edit::Added(w) => out.push_str(&format!("{{+{}+}}", w.text)),
            }
        }
        out.replace("-][-", "").replace("+}{+", "")
    }

    #[test]
    fn marks_the_words_that_changed() {
        assert_eq!(
            shown("# A\n\nOne two three.", "# A\n\nOne four three."),
            "=\n~ One [-two-]{+four+} three."
        );
        assert_eq!(
            shown("a b c d e f", "a x y d e f"),
            "~ a [-b c-]{+x y+} d e f"
        );
        assert_eq!(shown("a small thing", "a small, new thing"), {
            "~ a small{+, new+} thing"
        });
        assert_eq!(shown("one two three", "one **two** three"), {
            "~ one [-two-]{+two+} three"
        });
    }

    #[test]
    fn long_disjoint_runs_keep_their_order_without_scoring_pairs() {
        let a = vec![0; 2100];
        let b = vec![1; 2100];
        let out = pairs(&a, &b, common(&a, &b), |_, _| panic!("over the limit"));
        let expected = (0..a.len())
            .map(Pair::Removed)
            .chain((0..b.len()).map(Pair::Added));
        assert!(out.into_iter().eq(expected));
    }

    #[test]
    fn lines_up_blocks() {
        assert_eq!(shown("a\n\nb\n\nc", "a\n\nc\n\nd"), "=\n- b\n=\n+ d");
        // Nothing that shows has changed.
        assert_eq!(shown("a\nb *c*", "a b _c_\n"), "=");
        assert_eq!(shown("", "a"), "+ a");
        assert_eq!(shown("# Same words here", "Same words here"), {
            "- # Same words here\n+ Same words here"
        });
    }

    #[test]
    fn lines_up_items() {
        assert_eq!(
            shown(
                "1. one\n2. two\n3. three",
                "1. one\n2. new\n3. two\n4. three"
            ),
            "~ = / +1 / = / ="
        );
        assert_eq!(shown("- [ ] do it\n- b", "- [x] do it\n- b"), "~ do it / =");
        let list = blocks("- a\n  - [x] b\n\n  c\n- d");
        let Body::Prose(lines) = &list[0].body else {
            panic!()
        };
        let got: Vec<_> = lines.iter().map(|l| (l.depth, l.marker.clone())).collect();
        assert_eq!(
            got,
            [
                (1, Some(Marker::Bullet)),
                (2, Some(Marker::Task(true))),
                (1, None),
                (1, Some(Marker::Bullet))
            ]
        );
    }

    #[test]
    fn lines_up_tables() {
        let rows = |text: &str| match &blocks(text)[0].body {
            Body::Table(_, rows) => rows.clone(),
            other => panic!("{other:?}"),
        };
        let a = rows("| A | B |\n| - | - |\n| x | 1 |\n| y | 2 |");
        let b = rows("| A | N | B |\n| - | - | - |\n| x | n | 1 |\n| z | n | 9 |\n| y | n | 3 |");
        let (columns, rows) = compare_tables(&a, &b);
        assert_eq!(
            columns,
            [Pair::Same(0, 0), Pair::Added(1), Pair::Same(1, 2)]
        );
        assert_eq!(
            rows,
            [
                Pair::Same(0, 0),
                Pair::Same(1, 1),
                Pair::Added(2),
                Pair::Changed(2, 3)
            ]
        );
    }

    #[test]
    fn keeps_what_is_not_words_whole() {
        for text in [
            "![a](b.png)",
            "```mermaid\na\n```",
            "<div>a</div>",
            "- a\n\n  ```\n  b\n  ```",
        ] {
            assert_eq!(blocks(text)[0].body, Body::Other(text.into()), "{text}");
        }
        let front = blocks("---\na: b\n---\n\nc");
        assert_eq!(front.len(), 2);
        assert_eq!(front[0].range, 0..12);
    }
}
