//! Paths and addresses in what programs write, for a click to go there.
use std::ops::Range;
use std::path::{Component, Path};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;

/// How many rows one line may take up here.
const ROWS: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Web(String),
    /// A path as it was written, and the line in it.
    File(String, Option<u32>),
}

/// The places from the first to the last cell of a link.
pub type Place = (Point, Point);

/// What may be a link at `at`, the more likely first. Only whoever knows the files can tell.
pub fn at<T>(term: &Term<T>, at: Point) -> Vec<(Place, Link)> {
    let grid = term.grid();
    let last = Column(grid.columns() - 1);
    let wraps = |line: Line| grid[line][last].flags.contains(Flags::WRAPLINE);
    // Programs can name the target themselves, whatever the text is.
    let named = |p: Point| grid[p.line][p.column].hyperlink();
    if let Some(link) = named(at) {
        let same = |p: &Point| named(*p).as_ref() == Some(&link);
        let row = |c: usize| Point::new(at.line, Column(c));
        let left = (0..=at.column.0).rev().map(row).take_while(same).last();
        let right = (at.column.0..=last.0).map(row).take_while(same).last();
        let place = (left.unwrap_or(at), right.unwrap_or(at));
        return target(link.uri())
            .map(|link| (place, link))
            .into_iter()
            .collect();
    }
    let (mut first, mut end) = (at.line, at.line);
    while first > grid.topmost_line() && (at.line - first).0 < ROWS as i32 && wraps(first - 1) {
        first -= 1;
    }
    while end < grid.bottommost_line() && (end - at.line).0 < ROWS as i32 && wraps(end) {
        end += 1;
    }
    let (mut text, mut places) = (Vec::new(), Vec::new());
    for line in first.0..=end.0 {
        for column in 0..=last.0 {
            let point = Point::new(Line(line), Column(column));
            let cell = &grid[point.line][point.column];
            let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
            if !cell.flags.intersects(spacer) {
                text.push(cell.c);
                places.push(point);
            }
        }
    }
    let Some(i) = places.iter().rposition(|p| *p <= at) else {
        return Vec::new();
    };
    let found = find(&text, i).into_iter();
    found
        .map(|(range, link)| ((places[range.start], places[range.end - 1]), link))
        .collect()
}

/// What a program says that a link leads to.
fn target(uri: &str) -> Option<Link> {
    if is_web(uri) {
        return Some(Link::Web(uri.to_owned()));
    }
    let rest = uri.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let path = crate::markdown::percent(path);
    let (path, line) = split(&path.chars().collect::<Vec<_>>());
    Some(Link::File(path, line.map(|(line, _)| line)))
}

fn is_web(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

fn ends_word(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '\u{2018}'..='\u{201f}')
        // Boxes are drawn around text.
        || ('\u{2500}'..='\u{259f}').contains(&c)
}

fn is_bracket(c: char) -> bool {
    matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '=' | ',')
}

/// What may be a link in `text` around the character `at`, with where it is.
fn find(text: &[char], at: usize) -> Vec<(Range<usize>, Link)> {
    let around = |ends: &dyn Fn(char) -> bool| {
        let start = text[..at].iter().rposition(|c| ends(*c));
        let end = text[at..].iter().position(|c| ends(*c));
        start.map_or(0, |i| i + 1)..end.map_or(text.len(), |i| at + i)
    };
    if ends_word(text[at]) {
        return Vec::new();
    }
    let word = around(&ends_word);
    let said: String = text[word.clone()].iter().collect();
    if let Some(start) = said.find("https://").or_else(|| said.find("http://")) {
        let start = word.start + said[..start].chars().count();
        let range = trim(text, start..word.end);
        let url: String = text[range.clone()].iter().collect();
        return if range.contains(&at) {
            vec![(range, Link::Web(url))]
        } else {
            Vec::new()
        };
    }
    let mut out: Vec<(Range<usize>, Link)> = Vec::new();
    let mut add = |range: Range<usize>| {
        let mut range = trim(text, range);
        while range.start < range.end && matches!(text[range.start], '(' | '[' | '{' | '@') {
            range.start += 1;
        }
        let (path, line) = split(&text[range.clone()]);
        if let Some((_, end)) = line {
            range.end = range.start + end;
        }
        let link = Link::File(path, line.map(|(line, _)| line));
        if range.contains(&at) && !out.iter().any(|(_, l)| *l == link) {
            out.push((range, link));
        }
    };
    // A path may have brackets in it, and may as well be in brackets.
    add(word);
    if !is_bracket(text[at]) {
        add(around(&|c| ends_word(c) || is_bracket(c)));
    }
    out
}

/// Leaves out what ends a sentence, and brackets that were opened before.
fn trim(text: &[char], mut range: Range<usize>) -> Range<usize> {
    while range.start < range.end {
        let inside = &text[range.clone()];
        let count = |c: char| inside.iter().filter(|o| **o == c).count();
        let extra = match inside[inside.len() - 1] {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => count(')') > count('('),
            ']' => count(']') > count('['),
            '}' => count('}') > count('{'),
            _ => false,
        };
        if !extra {
            break;
        }
        range.end -= 1;
    }
    range
}

/// The path that `text` starts with, and the line that comes after it, with where that ends:
/// `a.rs:4`, `a.rs:4:2`, `a.rs#L4` or `a.ts(4,2)`.
fn split(text: &[char]) -> (String, Option<(u32, usize)>) {
    let digits = |from: usize| {
        let count = text[from..].iter().take_while(|c| c.is_ascii_digit());
        from + count.count()
    };
    for (i, c) in text.iter().enumerate().skip(1) {
        let from = match c {
            ':' | '(' => i + 1,
            '#' if text.get(i + 1) == Some(&'L') => i + 2,
            _ => continue,
        };
        let end = digits(from);
        let number: String = text[from..end].iter().collect();
        let Some(line) = number.parse().ok().filter(|n| *n > 0) else {
            continue;
        };
        let mut last = end;
        // The column, or the last line.
        if matches!(text.get(end), Some(':' | '-' | ',')) && digits(end + 1) > end + 1 {
            last = digits(end + 1);
        }
        if *c == '(' {
            if text.get(last) != Some(&')') {
                continue;
            }
            last += 1;
        }
        return (text[..i].iter().collect(), Some((line, last)));
    }
    (text.iter().collect(), None)
}

/// The file in `root` that a program calls `path`, or its whole path if it is elsewhere. Programs
/// may run in another folder, so the end of a path will do if only one of `paths` has it.
pub fn file(root: &Path, paths: &[String], path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let home = path.strip_prefix("~/").and_then(|rest| {
        let home = std::env::var_os("HOME")?;
        Some(Path::new(&home).join(rest))
    });
    let whole = home.or_else(|| path.starts_with('/').then(|| path.into()));
    if let Some(whole) = whole {
        return whole.is_file().then(|| crate::files::path_in(root, &whole));
    }
    let clean = |path: &str| {
        let parts = Path::new(path).components();
        let parts = parts.filter(|c| !matches!(c, Component::CurDir));
        let parts: Vec<_> = parts.map(|c| c.as_os_str().to_string_lossy()).collect();
        parts.join("/")
    };
    let path = clean(path);
    // Git puts these before the old and the new name.
    let bare = path.strip_prefix("a/").or_else(|| path.strip_prefix("b/"));
    for path in [Some(path.as_str()), bare].into_iter().flatten() {
        let there = !root.as_os_str().is_empty() && root.join(path).is_file();
        if there && !path.contains("..") {
            return Some(path.to_owned());
        }
        if there {
            return Some(crate::files::path_in(root, &root.join(path)));
        }
        let rest = path.trim_start_matches("../");
        let ends = |p: &&String| {
            let before = p.strip_suffix(rest);
            before.is_some_and(|b| b.is_empty() || b.ends_with('/'))
        };
        let mut found = paths.iter().filter(ends);
        if let (Some(one), None) = (found.next(), found.next())
            && !rest.is_empty()
        {
            return Some(one.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is found where `text` has a `^`, by its words.
    fn found(text: &str) -> Vec<(String, Link)> {
        let at = text.chars().position(|c| c == '^').unwrap();
        let text: Vec<char> = text.chars().filter(|c| *c != '^').collect();
        let found = find(&text, at).into_iter();
        found
            .map(|(range, link)| (text[range].iter().collect(), link))
            .collect()
    }

    fn file_at(path: &str, line: u32) -> Link {
        Link::File(path.to_owned(), (line > 0).then_some(line))
    }

    #[test]
    fn finds_paths_as_programs_write_them() {
        for (text, said, link) in [
            ("see s^rc/a.rs:42", "src/a.rs:42", file_at("src/a.rs", 42)),
            (
                "  --> src/a.rs:4:1^2",
                "src/a.rs:4:12",
                file_at("src/a.rs", 4),
            ),
            (
                "s^rc/a.rs:42:fn main()",
                "src/a.rs:42",
                file_at("src/a.rs", 42),
            ),
            (
                "lines s^rc/a.rs:4-9.",
                "src/a.rs:4-9",
                file_at("src/a.rs", 4),
            ),
            ("a.t^s(12,5): error", "a.ts(12,5)", file_at("a.ts", 12)),
            ("a.m^d#L7", "a.md#L7", file_at("a.md", 7)),
            ("\"é/^a.rs\"", "é/a.rs", file_at("é/a.rs", 0)),
            ("@s^rc/a.rs,", "src/a.rs", file_at("src/a.rs", 0)),
            ("│s^rc/a.rs│", "src/a.rs", file_at("src/a.rs", 0)),
        ] {
            assert_eq!(
                found(text).first(),
                Some(&(said.to_owned(), link)),
                "{text}"
            );
        }
        // In brackets, or with brackets.
        let all = found("Update(s^rc/a.rs)");
        assert!(all.contains(&("src/a.rs".to_owned(), file_at("src/a.rs", 0))));
        let all = found("app/(x)/[i^d]/page.tsx:3");
        assert_eq!(all[0].1, file_at("app/(x)/[id]/page.tsx", 3));
        assert_eq!(found("a ^ b"), []);
        // Beside the line number, there is something else.
        assert_eq!(found("src/a.rs:42:f^n"), []);
    }

    #[test]
    fn finds_addresses() {
        for (text, url) in [
            ("(https://a.b/c^_(d)).", "https://a.b/c_(d)"),
            ("at http://localhost:30^00/", "http://localhost:3000/"),
        ] {
            assert_eq!(
                found(text),
                [(url.to_owned(), Link::Web(url.to_owned()))],
                "{text}"
            );
        }
        assert_eq!(target("javascript:alert(1)"), None);
        assert_eq!(
            target("file://host/a%20b.rs#L3"),
            Some(file_at("/a b.rs", 3))
        );
    }

    #[test]
    fn knows_which_file_is_meant() {
        let root = std::env::temp_dir().join(format!("beak-links-{}", std::process::id()));
        std::fs::create_dir_all(root.join("x/src")).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        for name in ["a.rs", "x/src/a.rs", "x/src/one.rs"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let paths = ["a.rs", "x/src/a.rs", "x/src/one.rs"].map(str::to_owned);
        let file = |path: &str| file(&root, &paths, path);
        let whole = root.join("x/src/one.rs");
        for (path, is) in [
            ("a.rs", Some("a.rs")),
            ("./a.rs", Some("a.rs")),
            ("b/x/src/a.rs", Some("x/src/a.rs")),
            ("src/one.rs", Some("x/src/one.rs")),
            ("../src/one.rs", Some("x/src/one.rs")),
            ("x/../a.rs", Some("a.rs")),
            (whole.to_str().unwrap(), Some("x/src/one.rs")),
            ("e.rs", None),
            ("x/src", None),
            ("", None),
            (".", None),
        ] {
            assert_eq!(file(path).as_deref(), is, "{path}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
