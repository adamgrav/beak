//! Finds text in one file or in all of them.
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use regex::{Regex, RegexBuilder};

/// What to look for, and how strictly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

pub struct Matcher {
    pattern: Regex,
    /// The query was an expression, so replacements may refer to its groups.
    regex: bool,
}

/// What to put in place of each match.
pub struct Replacement(Vec<Part>);

#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Group(usize),
}

impl Query {
    /// Fails with a message for the user when `text` is no valid expression.
    pub fn matcher(&self) -> Result<Matcher, String> {
        let mut pattern = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        if self.regex {
            // On its own first, so that a stray bracket can't pair up with ours.
            Regex::new(&pattern).map_err(|e| explain(&e))?;
        }
        if self.word {
            pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
        }
        RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .crlf(true)
            .build()
            .map(|pattern| Matcher {
                pattern,
                regex: self.regex,
            })
            .map_err(|e| explain(&e))
    }
}

/// The last line of a syntax error says what is wrong; those above it draw the place.
fn explain(e: &regex::Error) -> String {
    let e = e.to_string();
    let last = e.lines().last().unwrap_or_default().trim();
    last.strip_prefix("error: ").unwrap_or(last).to_owned()
}

impl Matcher {
    /// The matches in `text` that aren't empty, in order.
    pub fn find<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        let found = self.pattern.find_iter(text).map(|m| m.range());
        found.filter(|r| !r.is_empty())
    }

    /// Reads `with` as what to replace matches with. For an expression, `$1` and `${name}` stand
    /// for what its groups matched, `$0` or `$&` for the whole match, `$$` for a dollar sign, and
    /// `\n`, `\t` and `\\` for a line break, a tab and a backslash. Anything else is as written.
    pub fn replacement(&self, with: &str) -> Replacement {
        if !self.regex {
            return Replacement(vec![Part::Text(with.to_owned())]);
        }
        let groups = self.pattern.captures_len();
        let mut parts = Vec::new();
        let mut plain = String::new();
        let mut rest = with;
        while let Some(at) = rest.find(['$', '\\']) {
            plain.push_str(&rest[..at]);
            rest = &rest[at..];
            let escape = [("\\n", '\n'), ("\\t", '\t'), ("\\\\", '\\'), ("$$", '$')];
            if let Some((from, to)) = escape.iter().find(|(from, _)| rest.starts_with(from)) {
                plain.push(*to);
                rest = &rest[from.len()..];
            } else if let Some((group, length)) = self.group(rest, groups) {
                if !plain.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut plain)));
                }
                parts.push(Part::Group(group));
                rest = &rest[length..];
            } else {
                plain.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
        plain.push_str(rest);
        if !plain.is_empty() {
            parts.push(Part::Text(plain));
        }
        Replacement(parts)
    }

    /// The group that `text` begins by naming, and how long its name is.
    fn group(&self, text: &str, groups: usize) -> Option<(usize, usize)> {
        let name = text.strip_prefix('$')?;
        if name.starts_with('&') {
            return Some((0, 2));
        }
        if let Some(name) = name.strip_prefix('{') {
            let name = &name[..name.find('}')?];
            let mut names = self.pattern.capture_names();
            let named = names.position(|n| n == Some(name));
            let group = named.or_else(|| name.parse().ok().filter(|g| *g < groups))?;
            return Some((group, name.len() + 3));
        }
        // `$12` is the first group and a 2 when there is no twelfth.
        [2, 1].into_iter().find_map(|digits| {
            let digits = name.get(..digits)?;
            let number = digits.bytes().all(|b| b.is_ascii_digit());
            let group = digits.parse().ok().filter(|g| number && *g < groups)?;
            Some((group, digits.len() + 1))
        })
    }

    /// The matches in `text`, as [`Matcher::find`] has them, and what takes the place of each.
    pub fn replacements<'a>(
        &'a self,
        text: &'a str,
        with: &'a Replacement,
    ) -> impl Iterator<Item = (Range<usize>, String)> + 'a {
        self.pattern.captures_iter(text).filter_map(|groups| {
            let whole = groups.get(0)?.range();
            let part = |part: &Part| match part {
                Part::Text(text) => text.clone(),
                Part::Group(n) => groups.get(*n).map_or(String::new(), |m| m.as_str().into()),
            };
            (!whole.is_empty()).then(|| (whole, with.0.iter().map(part).collect()))
        })
    }

    /// Replaces the matches in `text` that start at one of `places`, or all of them. Returns how
    /// many as well. The line breaks stay what they are in `text`.
    pub fn replace(
        &self,
        text: &str,
        with: &Replacement,
        places: Option<&[Place]>,
    ) -> (String, usize) {
        let plain = plain_breaks(text);
        let (mut out, count) = self.replace_plain(&plain, with, places);
        if matches!(plain, Cow::Owned(_)) {
            out = out.replace('\n', "\r\n");
        }
        (out, count)
    }

    /// The editor already uses LF. A CR next to a line break is part of the text.
    pub fn replace_plain(
        &self,
        plain: &str,
        with: &Replacement,
        places: Option<&[Place]>,
    ) -> (String, usize) {
        let (mut out, mut done, mut count) = (String::new(), 0, 0);
        let mut place = Counter::default();
        for (range, new) in self.replacements(plain, with) {
            let here = place.of(plain, range.start);
            if places.is_some_and(|places| !places.contains(&here)) {
                continue;
            }
            out.push_str(&plain[done..range.start]);
            out.push_str(&new);
            done = range.end;
            count += 1;
        }
        out.push_str(&plain[done..]);
        (out, count)
    }
}

/// A line, counted from 1, and a byte in it.
pub type Place = (u32, usize);

/// Turns places in a text, asked for from its start to its end, into lines.
struct Counter {
    line: u32,
    start: usize,
}

impl Default for Counter {
    fn default() -> Counter {
        Counter { line: 1, start: 0 }
    }
}

impl Counter {
    fn of(&mut self, text: &str, at: usize) -> Place {
        let before = &text[self.start..at];
        self.line += before.matches('\n').count() as u32;
        self.start += before.rfind('\n').map_or(0, |i| i + 1);
        (self.line, at - self.start)
    }
}

/// `text` with every line break a line feed, as the editor holds it: so a search finds the same
/// in a file as in the editor.
fn plain_breaks(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// A match, or the part of it on its first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Counted from 1.
    pub line: u32,
    /// Bytes into the line.
    pub range: Range<usize>,
    /// The line around the match, without its indentation and cut short if long.
    pub excerpt: String,
    /// The match in `excerpt`.
    pub mark: Range<usize>,
    /// What would take the place of the match, if that was asked for.
    pub new: Option<String>,
}

#[derive(Debug, Default)]
pub struct Found {
    /// The files with matches, sorted by path.
    pub files: Vec<(String, Vec<Hit>)>,
    /// There were more matches than asked for.
    pub more: bool,
}

/// Finds up to `limit` matches in the files that [`crate::files`] lists, taking the text in
/// `drafts` over what is on disk, and what `with` would make of each. Gives up soon after `stop` is set.
pub fn search(
    root: &Path,
    git: bool,
    (matcher, with): (&Matcher, Option<&Replacement>),
    drafts: &BTreeMap<String, String>,
    limit: usize,
    stop: &AtomicBool,
) -> std::io::Result<Found> {
    let paths = crate::files(root, git)?;
    let (next, count) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let found = Mutex::new(Vec::new());
    let work = || {
        while let Some(path) = paths.get(next.fetch_add(1, Relaxed)) {
            if stop.load(Relaxed) || count.load(Relaxed) > limit {
                return;
            }
            let hits = match drafts.get(path) {
                Some(text) => hits(matcher, with, text, limit + 1),
                None => match read(&root.join(path)) {
                    Some(text) => hits(matcher, with, &text, limit + 1),
                    None => continue,
                },
            };
            if !hits.is_empty() {
                count.fetch_add(hits.len(), Relaxed);
                found.lock().expect("no panic").push((path.clone(), hits));
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads.min(paths.len()) {
            scope.spawn(work);
        }
    });
    let mut files = found.into_inner().expect("no panic");
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut left = limit;
    for (_, hits) in &mut files {
        hits.truncate(left);
        left -= hits.len();
    }
    files.retain(|(_, hits)| !hits.is_empty());
    let more = count.into_inner() > limit;
    Ok(Found { files, more })
}

/// The text of a regular file, unless it looks binary from its first bytes.
fn read(path: &Path) -> Option<String> {
    const HEAD: u64 = 8000;
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref().take(HEAD).read_to_end(&mut bytes).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

fn hits(matcher: &Matcher, with: Option<&Replacement>, text: &str, limit: usize) -> Vec<Hit> {
    let text = &*plain_breaks(text);
    let mut place = Counter::default();
    let mut hit = |m: Range<usize>, new: Option<String>| {
        let (line, column) = place.of(text, m.start);
        let start = m.start - column;
        let rest = &text[start..];
        let whole = &rest[..rest.find('\n').unwrap_or(rest.len())];
        let range = column..(m.end - start).min(whole.len());
        let (excerpt, mark) = excerpt(whole, &range);
        Hit {
            line,
            range,
            excerpt,
            mark,
            new,
        }
    };
    match with {
        Some(with) => {
            let found = matcher.replacements(text, with).take(limit);
            found.map(|(m, new)| hit(m, Some(new))).collect()
        }
        None => matcher
            .find(text)
            .take(limit)
            .map(|m| hit(m, None))
            .collect(),
    }
}

/// The part of `line` to show for a match at `range`, and where the match is in it.
fn excerpt(line: &str, range: &Range<usize>) -> (String, Range<usize>) {
    const BEFORE: usize = 16;
    const LENGTH: usize = 250;
    let indent = line.len() - line.trim_start().len();
    let mut from = indent.min(range.start);
    let mut out = String::new();
    if range.start - from > BEFORE {
        from = line.floor_char_boundary(range.start - BEFORE);
        out.push('\u{2026}');
    }
    let to = line.floor_char_boundary((from + LENGTH).min(line.len()));
    let shift = |at: usize| at.min(to) - from + out.len();
    let mark = shift(range.start)..shift(range.end);
    // Tabs would be drawn as wide as in the file.
    out.push_str(&line[from..to].replace('\t', " "));
    (out, mark)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str, flags: &str) -> Query {
        let on = |c| flags.contains(c);
        Query {
            text: text.to_owned(),
            case: on('c'),
            word: on('w'),
            regex: on('r'),
        }
    }

    #[test]
    fn matches_as_asked() {
        let count = |q: &str, flags: &str, text: &str| {
            let matcher = query(q, flags).matcher().unwrap();
            matcher.find(text).count()
        };
        assert_eq!(count("ab", "", "ab AB cab"), 3);
        assert_eq!(count("ab", "c", "ab AB cab"), 2);
        assert_eq!(count("ab", "w", "ab AB cab"), 2);
        assert_eq!(count("ab", "cw", "ab AB cab"), 1);
        assert_eq!(count("a.", "", "a. ab"), 1);
        assert_eq!(count("a.", "r", "a. ab"), 2);
        assert_eq!(count("&x", "w", "&x &xy"), 1);
        assert_eq!(count("a$", "r", "a\r\nba\nab"), 2);
        assert_eq!(count("x*", "r", "abc"), 0);
        assert_eq!(count("É", "", "é"), 1);
        assert!(query("a(", "").matcher().is_ok());
        assert_eq!(
            query("a(", "r").matcher().err().as_deref(),
            Some("unclosed group")
        );
        assert!(query("a)(b", "rw").matcher().is_err());
    }

    #[test]
    fn places_matches_in_their_lines() {
        let matcher = query("b", "").matcher().unwrap();
        let got = hits(&matcher, None, "b\r\n\n\t\tab b\r\nü b", 9);
        let got: Vec<_> = got
            .iter()
            .map(|h| (h.line, h.range.clone(), &*h.excerpt, h.mark.clone()))
            .collect();
        assert_eq!(
            got,
            [
                (1, 0..1, "b", 0..1),
                (3, 3..4, "ab b", 1..2),
                (3, 5..6, "ab b", 3..4),
                (4, 3..4, "ü b", 3..4),
            ]
        );
        // A match over several lines is cut to its first.
        let matcher = query(r"a\s+b", "r").matcher().unwrap();
        assert_eq!(hits(&matcher, None, "xa\r\n b", 9)[0].range, 1..2);

        let long = format!("{}needle{}", "é".repeat(500), "é".repeat(500));
        let hit = &hits(&query("needle", "").matcher().unwrap(), None, &long, 9)[0];
        assert_eq!(&hit.excerpt[hit.mark.clone()], "needle");
        assert!(hit.excerpt.len() < 260);
    }

    #[test]
    fn searches_what_git_does_not_ignore_and_unsaved_text() {
        let dir = std::env::temp_dir().join(format!("repo-search-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let init = crate::git(&dir).args(["init", "-q"]).status().unwrap();
        assert!(init.success());
        for (name, text) in [
            (".gitignore", "out\n"),
            ("a", "one needle\n"),
            ("b", "needle\nneedle\n"),
            ("bin", "\0needle"),
            ("edited", "needle"),
            ("out", "needle"),
        ] {
            fs::write(dir.join(name), text).unwrap();
        }
        std::os::unix::fs::symlink("a", dir.join("link")).unwrap();
        let matcher = query("needle", "").matcher().unwrap();
        let drafts = BTreeMap::from([("edited".to_owned(), "\nneedles".to_owned())]);
        let run = |limit, stop| {
            let found = search(
                &dir,
                true,
                (&matcher, None),
                &drafts,
                limit,
                &AtomicBool::new(stop),
            )
            .unwrap();
            let files = found.files.into_iter();
            let files: Vec<_> = files.map(|(p, h)| (p, h.len(), h[0].line)).collect();
            (files, found.more)
        };
        let all = vec![
            ("a".to_owned(), 1, 1),
            ("b".to_owned(), 2, 1),
            ("edited".to_owned(), 1, 2),
        ];
        assert_eq!(run(4, false), (all, false));
        let (some, more) = run(2, false);
        assert_eq!((some.iter().map(|f| f.1).sum::<usize>(), more), (2, true));
        assert_eq!(run(4, true), (vec![], false));
        fs::remove_dir_all(&dir).unwrap();
    }

    fn replaced(find: &str, flags: &str, with: &str, text: &str) -> String {
        let matcher = query(find, flags).matcher().unwrap();
        matcher.replace(text, &matcher.replacement(with), None).0
    }

    #[test]
    fn replaces_plain_text_as_written() {
        assert_eq!(
            replaced("a.b", "", r"$1\n", "a.b axb A.B"),
            r"$1\n axb $1\n"
        );
        assert_eq!(replaced("ab", "w", "", "ab cab ab"), " cab ");
    }

    #[test]
    fn replaces_with_groups() {
        let swap = |with| replaced(r"(\w+)=(?<value>\w+)", "r", with, "a=1, b=2");
        assert_eq!(swap("$2=$1"), "1=a, 2=b");
        assert_eq!(swap("${value}_$1x"), "1_ax, 2_bx");
        assert_eq!(swap("[$&]$$"), "[a=1]$, [b=2]$");
        assert_eq!(swap("$12"), "a2, b2");
        assert_eq!(
            swap("$7 ${no} \u{e9}$"),
            "$7 ${no} \u{e9}$, $7 ${no} \u{e9}$"
        );
        assert_eq!(swap(r"\t\\n\n\d"), "\t\\n\n\\d, \t\\n\n\\d");
    }

    #[test]
    fn replacing_keeps_the_line_breaks() {
        assert_eq!(
            replaced(r"b\n", "r", r"x\ny\n", "a\r\nb\r\nc"),
            "a\r\nx\r\ny\r\nc"
        );
        assert_eq!(replaced(r"\s+$", "r", "", "a \r\nb"), "a\r\nb");
    }

    #[test]
    fn replaces_only_the_chosen_places() {
        let matcher = query("a", "").matcher().unwrap();
        let with = matcher.replacement("bb");
        let at = |places: &[Place]| matcher.replace("a a\na a", &with, Some(places));
        assert_eq!(at(&[(1, 2), (2, 0)]), ("a bb\nbb a".to_owned(), 2));
        // What has moved since is left alone.
        assert_eq!(at(&[(1, 1), (3, 0)]), ("a a\na a".to_owned(), 0));
    }

    #[test]
    fn hits_say_what_would_replace_them() {
        let matcher = query("(a)b", "r").matcher().unwrap();
        let with = matcher.replacement("$1");
        let hits = hits(&matcher, Some(&with), "ab\r\n  ab", 9);
        let got = hits
            .iter()
            .map(|h| (h.line, h.range.clone(), h.new.as_deref()));
        assert_eq!(
            got.collect::<Vec<_>>(),
            [(1, 0..2, Some("a")), (2, 2..4, Some("a"))]
        );
    }
}
