//! Finds text in one file or in all of them.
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

pub struct Matcher(Regex);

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
            .map(Matcher)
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
        let found = self.0.find_iter(text).map(|m| m.range());
        found.filter(|r| !r.is_empty())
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
}

#[derive(Debug, Default)]
pub struct Found {
    /// The files with matches, sorted by path.
    pub files: Vec<(String, Vec<Hit>)>,
    /// There were more matches than asked for.
    pub more: bool,
}

/// Finds up to `limit` matches in the files that [`crate::files`] lists, taking the text in
/// `drafts` over what is on disk. Gives up soon after `stop` is set.
pub fn search(
    root: &Path,
    git: bool,
    matcher: &Matcher,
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
                Some(text) => hits(matcher, text, limit + 1),
                None => match read(&root.join(path)) {
                    Some(text) => hits(matcher, &text, limit + 1),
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

fn hits(matcher: &Matcher, text: &str, limit: usize) -> Vec<Hit> {
    let (mut line, mut start) = (1, 0);
    let found = matcher.find(text).take(limit);
    found
        .map(|m| {
            let before = &text[start..m.start];
            line += before.matches('\n').count() as u32;
            start += before.rfind('\n').map_or(0, |i| i + 1);
            let rest = &text[start..];
            let end = rest.find('\n').unwrap_or(rest.len());
            let whole = rest[..end].trim_end_matches('\r');
            let range = m.start - start..(m.end - start).min(whole.len());
            let (excerpt, mark) = excerpt(whole, &range);
            Hit {
                line,
                range,
                excerpt,
                mark,
            }
        })
        .collect()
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
        let got = hits(&matcher, "b\r\n\n\t\tab b\r\nü b", 9);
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
        assert_eq!(hits(&matcher, "xa\r\n b", 9)[0].range, 1..2);

        let long = format!("{}needle{}", "é".repeat(500), "é".repeat(500));
        let hit = &hits(&query("needle", "").matcher().unwrap(), &long, 9)[0];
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
            let found =
                search(&dir, true, &matcher, &drafts, limit, &AtomicBool::new(stop)).unwrap();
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
}
