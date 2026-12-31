//! The source of a Markdown table, and changes to it that leave the rest of it as it is written.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// A line of a table, in the pieces that its unescaped pipes part it into.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    indent: String,
    /// Whether it starts, and ends, with a pipe.
    opened: bool,
    closed: bool,
    /// What is between the pipes, with the spaces around it.
    cells: Vec<String>,
    after: String,
}

impl Line {
    fn parse(line: &str) -> Line {
        let body = line.trim();
        let indent = &line[..line.len() - line.trim_start().len()];
        let after = &line[indent.len() + body.len()..];
        let mut cells = vec![String::new()];
        let mut escaped = false;
        for c in body.chars() {
            if c == '|' && !escaped {
                cells.push(String::new());
            } else if let Some(cell) = cells.last_mut() {
                cell.push(c);
            }
            escaped = c == '\\' && !escaped;
        }
        let opened = cells.len() > 1 && cells[0].is_empty();
        if opened {
            cells.remove(0);
        }
        let closed = cells.len() > 1 && cells.last().is_some_and(String::is_empty)
            || opened && cells.len() > 1 && body.ends_with('|') && !body.ends_with("\\|");
        if closed {
            cells.pop();
        }
        Line {
            indent: indent.to_owned(),
            opened,
            closed,
            cells,
            after: after.to_owned(),
        }
    }

    fn text(&self) -> String {
        let pipe = |on: bool| if on { "|" } else { "" };
        [
            &self.indent,
            pipe(self.opened),
            &self.cells.join("|"),
            pipe(self.closed),
            &self.after,
        ]
        .concat()
    }

    /// Gives it `count` cells at least, and a pipe at both ends, so that empty ones count.
    fn fill(&mut self, count: usize, with: &str) {
        if !(self.opened && self.closed) {
            for cell in &mut self.cells {
                if !cell.starts_with(' ') {
                    cell.insert(0, ' ');
                }
                if !cell.ends_with(' ') {
                    cell.push(' ');
                }
            }
        }
        (self.opened, self.closed) = (true, true);
        while self.cells.len() < count {
            self.cells.push(with.to_owned());
        }
    }
}

/// A table. Row 0 is its header; the line of dashes is not a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    lines: Vec<Line>,
}

const EMPTY: &str = "   ";
const DASHES: &str = " --- ";

impl Table {
    pub fn parse(source: &str) -> Option<Table> {
        let lines: Vec<_> = source.split('\n').map(Line::parse).collect();
        (lines.len() > 1).then_some(Table { lines })
    }

    pub fn text(&self) -> String {
        let lines: Vec<_> = self.lines.iter().map(Line::text).collect();
        lines.join("\n")
    }

    pub fn rows(&self) -> usize {
        self.lines.len() - 1
    }

    pub fn columns(&self) -> usize {
        self.lines[1].cells.len()
    }

    /// Where the line of `row` is in `lines`.
    fn at(row: usize) -> usize {
        row + usize::from(row > 0)
    }

    pub fn align(&self, col: usize) -> Align {
        let dashes = self.lines[1].cells.get(col).map_or("", |c| c.trim());
        match (dashes.starts_with(':'), dashes.ends_with(':')) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::None,
        }
    }

    /// What a cell says, with its pipes as they read.
    pub fn cell(&self, row: usize, col: usize) -> String {
        let cell = self.lines[Self::at(row)].cells.get(col);
        cell.map_or_else(String::new, |c| c.trim().replace("\\|", "|"))
    }

    /// Puts `text` in a cell. It keeps the cell's width if there is room.
    pub fn set(&mut self, row: usize, col: usize, text: &str) {
        let text = text.trim().replace('\n', " ").replace('|', "\\|");
        let right = self.align(col) == Align::Right;
        let line = &mut self.lines[Self::at(row)];
        if line.cells.get(col).map_or("", |c| c.trim()) == text {
            return;
        }
        if col >= line.cells.len() || text.is_empty() {
            line.fill(col + 1, EMPTY);
        }
        let cell = &mut line.cells[col];
        let count = |s: &str| s.chars().count();
        let content = cell.trim().len();
        let lead = cell.len() - cell.trim_start().len();
        // The spaces of an empty one are all in front.
        let (lead, trail) = if content == 0 {
            (lead.min(1), lead.saturating_sub(1))
        } else {
            (lead, cell.len() - lead - content)
        };
        let width = count(cell);
        let fit =
            |kept: usize, other: usize| width.saturating_sub(kept + count(&text)).max(other.min(1));
        let (lead, trail) = if right {
            let trail = trail.min(1);
            (fit(trail, lead), trail)
        } else {
            (lead, fit(lead, trail))
        };
        *cell = [&" ".repeat(lead), text.as_str(), &" ".repeat(trail)].concat();
    }

    /// Adds an empty row, to be `row`, which is not the header.
    pub fn add_row(&mut self, row: usize) {
        let dashes = &self.lines[1];
        let cells = dashes.cells.iter();
        let line = Line {
            cells: cells
                .map(|c| " ".repeat(c.chars().count().max(3)))
                .collect(),
            opened: true,
            closed: true,
            ..dashes.clone()
        };
        self.lines.insert(row.max(1) + 1, line);
    }

    /// Adds an empty column, to be `col`.
    pub fn add_column(&mut self, col: usize) {
        for (i, line) in self.lines.iter_mut().enumerate() {
            let with = if i == 1 { DASHES } else { EMPTY };
            line.fill(col, with);
            line.cells.insert(col, with.to_owned());
        }
    }

    pub fn remove_row(&mut self, row: usize) {
        if row > 0 && row < self.rows() {
            self.lines.remove(Self::at(row));
        }
    }

    pub fn remove_column(&mut self, col: usize) {
        if self.columns() < 2 {
            return;
        }
        for line in &mut self.lines {
            line.fill(1, EMPTY);
            if col < line.cells.len() {
                line.cells.remove(col);
            }
            line.fill(1, EMPTY);
        }
    }

    /// Swaps two rows, neither of them the header.
    pub fn swap_rows(&mut self, a: usize, b: usize) {
        self.lines.swap(Self::at(a), Self::at(b));
    }

    pub fn swap_columns(&mut self, a: usize, b: usize) {
        for line in &mut self.lines {
            line.fill(a.max(b) + 1, EMPTY);
            line.cells.swap(a, b);
        }
    }

    pub fn set_align(&mut self, col: usize, align: Align) {
        let Some(cell) = self.lines[1].cells.get_mut(col) else {
            return;
        };
        let bare = cell.trim();
        let (left, right) = match align {
            Align::None => ("", ""),
            Align::Left => (":", ""),
            Align::Center => (":", ":"),
            Align::Right => ("", ":"),
        };
        let dashes = bare.len().saturating_sub(left.len() + right.len()).max(1);
        let new = [left, &"-".repeat(dashes), right].concat();
        *cell = cell.replacen(bare, &new, 1);
    }
}

/// What differs between two texts: where in `from`, and what is there in `to`.
pub fn difference<'a>(from: &str, to: &'a str) -> (Range<usize>, &'a str) {
    difference_inside(from, to, 0, 0)
}

/// The first head and last tail bytes are known equal. Search the prefix
/// right through that suffix: repeated lines must be attributed exactly
/// as in a fresh comparison.
pub fn difference_inside<'a>(
    from: &str,
    to: &'a str,
    head: usize,
    tail: usize,
) -> (Range<usize>, &'a str) {
    // It runs for each letter that is typed, so many bytes at a time.
    const BLOCK: usize = 64;
    let (a, b) = (from.as_bytes(), to.as_bytes());
    let shortest = a.len().min(b.len());
    let head = head.min(shortest);
    let blocks = a[head..]
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(b[head..].as_chunks().0);
    let mut start = head + blocks.take_while(|(a, b)| a == b).count() * BLOCK;
    let bytes = a[start..].iter().zip(&b[start..]);
    start += bytes.take_while(|(a, b)| a == b).count();
    while !from.is_char_boundary(start) {
        start -= 1;
    }
    let tail = tail.min(shortest - start);
    let (a, b) = (&a[start..a.len() - tail], &b[start..b.len() - tail]);
    let (ends, others) = (a.as_rchunks::<BLOCK>().1, b.as_rchunks().1);
    let blocks = ends.iter().rev().zip(others.iter().rev());
    let mut same = blocks.take_while(|(a, b)| a == b).count() * BLOCK;
    let rest = (&a[..a.len() - same], &b[..b.len() - same]);
    let bytes = rest.0.iter().rev().zip(rest.1.iter().rev());
    same += bytes.take_while(|(a, b)| a == b).count();
    same += tail;
    while !from.is_char_boundary(from.len() - same) {
        same -= 1;
    }
    (start..from.len() - same, &to[start..to.len() - same])
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRUIT: &str = "| Fruit | Price |\n| :---- | ----: |\n| Apple |  1.20 |";

    fn changed(source: &str, change: impl Fn(&mut Table)) -> String {
        let mut table = Table::parse(source).unwrap();
        change(&mut table);
        table.text()
    }

    #[test]
    fn keeps_the_source_as_written() {
        for source in [
            FRUIT,
            "a | b\n-|-\nc | d",
            "|a|b|\n|-|-|\n|c|",
            "  | a |  \n  | - |\n  | `\\|` |",
            "| a | b |\n| - | - |\n|   |   |\n|  |",
            "|a|\n|-|\n||",
        ] {
            assert_eq!(changed(source, |_| ()), source);
        }
    }

    #[test]
    fn reads_cells() {
        let table = Table::parse("| a | `\\|` |\n| - | :-: |\n| b |\n| | c |").unwrap();
        assert_eq!((table.rows(), table.columns()), (3, 2));
        let row = |r| [table.cell(r, 0), table.cell(r, 1)];
        assert_eq!(row(0), ["a", "`|`"]);
        assert_eq!(row(1), ["b", ""]);
        assert_eq!(row(2), ["", "c"]);
        assert_eq!(table.align(1), Align::Center);
    }

    #[test]
    fn puts_text_in_a_cell() {
        let set = |source, row, col, text: &str| changed(source, |t| t.set(row, col, text));
        assert_eq!(set(FRUIT, 1, 0, "Fig"), FRUIT.replace("Apple", "Fig  "));
        assert_eq!(set(FRUIT, 1, 0, "Banana"), FRUIT.replace("Apple", "Banana"));
        assert_eq!(set(FRUIT, 1, 1, "12.00"), FRUIT.replace(" 1.20", "12.00"));
        assert_eq!(set(FRUIT, 1, 1, "a|b"), FRUIT.replace(" 1.20", " a\\|b"));
        let bare = "a | b\n-|-\nc";
        assert_eq!(set(bare, 1, 1, "d"), "a | b\n-|-\n| c | d |");
        assert_eq!(set(bare, 0, 0, ""), "|   | b |\n-|-\nc");
        assert_eq!(set("|a|b|\n|-|-|", 0, 0, "cd"), "|cd|b|\n|-|-|");
    }

    #[test]
    fn adds_and_removes() {
        let table = "| a | b |\n| - | - |\n| c | d |";
        assert_eq!(
            changed(table, |t| t.add_row(2)),
            "| a | b |\n| - | - |\n| c | d |\n|   |   |"
        );
        assert_eq!(
            changed(table, |t| t.add_row(1)),
            "| a | b |\n| - | - |\n|   |   |\n| c | d |"
        );
        assert_eq!(
            changed(table, |t| t.add_column(2)),
            "| a | b |   |\n| - | - | --- |\n| c | d |   |"
        );
        assert_eq!(
            changed(table, |t| t.add_column(0)),
            "|   | a | b |\n| --- | - | - |\n|   | c | d |"
        );
        assert_eq!(changed(table, |t| t.remove_row(1)), "| a | b |\n| - | - |");
        assert_eq!(changed(table, |t| t.remove_row(0)), table);
        assert_eq!(
            changed(table, |t| t.remove_column(0)),
            "| b |\n| - |\n| d |"
        );
        assert_eq!(
            changed("a | b\n-|-", |t| t.add_column(1)),
            "| a |   | b |\n| - | --- | - |"
        );
    }

    #[test]
    fn moves_and_aligns() {
        let table = "| a | b |\n| - | :- |\n| c | d |\n| e | f |";
        assert_eq!(
            changed(table, |t| t.swap_rows(1, 2)),
            "| a | b |\n| - | :- |\n| e | f |\n| c | d |"
        );
        assert_eq!(
            changed(table, |t| t.swap_columns(0, 1)),
            "| b | a |\n| :- | - |\n| d | c |\n| f | e |"
        );
        assert_eq!(
            changed(FRUIT, |t| t.set_align(0, Align::Center)),
            FRUIT.replace(":----", ":---:")
        );
        assert_eq!(
            changed(FRUIT, |t| t.set_align(1, Align::None)),
            FRUIT.replace("----:", "-----")
        );
    }

    #[test]
    fn finds_what_differs() {
        assert_eq!(difference("abc", "abxc"), (2..2, "x"));
        assert_eq!(difference("aa", "aaa"), (2..2, "a"));
        assert_eq!(difference("a\u{e9}b", "a\u{e8}b"), (1..3, "\u{e8}"));
        assert_eq!(difference("a", "a"), (1..1, ""));
    }

    #[test]
    fn finds_what_differs_as_letter_by_letter() {
        let slow = |from: &str, to: &str| {
            let same = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| {
                let same = a.zip(b).take_while(|(a, b)| a == b);
                same.map(|(a, _)| a.len_utf8()).sum::<usize>()
            };
            let start = same(&mut from.chars(), &mut to.chars());
            let ends = (&from[start..], &to[start..]);
            let end = same(&mut ends.0.chars().rev(), &mut ends.1.chars().rev());
            (
                start..from.len() - end,
                to[start..to.len() - end].to_owned(),
            )
        };
        // Letters that share their first or last bytes, and few of them, so that much is the same.
        let letters = [
            'a',
            '\n',
            '\u{e9}',
            '\u{e8}',
            '\u{129}',
            '\u{1f600}',
            '\u{1f640}',
        ];
        let mut seed = 1u64;
        let mut next = move |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize % below
        };
        for _ in 0..3000 {
            let count = next(200);
            let kinds = 1 + next(letters.len());
            let from: Vec<char> = (0..count).map(|_| letters[next(kinds)]).collect();
            let mut to = from.clone();
            for _ in 0..next(3) {
                let at = next(to.len() + 1);
                let gone = next(4).min(to.len() - at);
                let new: Vec<char> = (0..next(4)).map(|_| letters[next(7)]).collect();
                to.splice(at..at + gone, new);
            }
            let (from, to): (String, String) = (from.iter().collect(), to.iter().collect());
            let (range, with) = difference(&from, &to);
            assert_eq!(
                (range, with.to_owned()),
                slow(&from, &to),
                "{from:?} {to:?}"
            );
        }
    }
}
