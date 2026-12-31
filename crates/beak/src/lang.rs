//! Which language a file is in, and its colours in the diff.
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use rune_kit::diff::{DiffHighlightProvider, FileDiff, LineRef, ProvidedHighlights, Side};
use rune_kit::syntax::{Highlight, Highlighter, SyntaxSession, lang_for_path};

/// Rune's name for the language of the file at `path`, which holds `text`.
pub fn of(path: &str, text: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let known = by_name(&name).or_else(|| lang_for_path(path));
    // `auto` is a guess at any language: what the file says of itself is better.
    match known {
        Some(lang) if lang != "auto" => Some(lang),
        _ => by_shebang(text).or(known),
    }
}

/// The files that Rune leaves plain, though it knows their language.
fn by_name(name: &str) -> Option<&'static str> {
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    Some(match name {
        "justfile" | ".justfile" => "just",
        ".envrc" | ".profile" | ".bashrc" | ".bash_profile" | ".bash_aliases" | ".bash_logout"
        | ".zshrc" | ".zshenv" | ".zprofile" | ".zlogin" | ".zlogout" | ".xinitrc" | "pkgbuild" => {
            "bash"
        }
        "cargo.lock" | "poetry.lock" | "uv.lock" | "pdm.lock" | "pipfile" => "toml",
        "flake.lock" | "composer.lock" | "deno.lock" | "bun.lock" | "pipfile.lock"
        | ".prettierrc" | ".eslintrc" | ".babelrc" | ".swcrc" | ".jshintrc" => "json",
        "yarn.lock" | ".clang-format" | ".clang-tidy" | ".clangd" => "yaml",
        "gemfile.lock" | "podfile.lock" => "yaml",
        "podfile" => "ruby",
        "sconstruct" | "sconscript" | "tiltfile" => "python",
        "jenkinsfile" => "groovy",
        "caddyfile" => "nginx",
        "containerfile" => "dockerfile",
        "gnumakefile" => "makefile",
        ".vimrc" | ".gvimrc" => "vim",
        ".luacheckrc" => "lua",
        ".editorconfig" | ".gitconfig" | ".gitmodules" | ".npmrc" | ".hgrc" | ".flake8"
        | ".pylintrc" | ".coveragerc" => "ini",
        // A comment or a pattern on each line.
        ".gitignore"
        | ".gitattributes"
        | ".dockerignore"
        | ".npmignore"
        | ".prettierignore"
        | ".eslintignore"
        | ".ignore"
        | ".rgignore"
        | ".fdignore"
        | ".helmignore"
        | ".git-blame-ignore-revs"
        | ".mailmap"
        | "codeowners" => "codeowners",
        _ if name == ".env" || name.starts_with(".env.") || extension == "env" => "dotenv",
        _ if name.starts_with("dockerfile.") => "dockerfile",
        _ => match extension {
            "just" => "just",
            "ini" | "cfg" | "conf" | "properties" | "desktop" | "service" | "socket" | "timer"
            | "mount" | "target" | "network" | "netdev" => "ini",
            "plist" | "entitlements" | "storyboard" | "xib" | "xcscheme" | "tmtheme" => "xml",
            "webmanifest" | "geojson" | "code-workspace" | "sublime-project" | "ipynb" => "json",
            "csv" | "tsv" => "csv",
            "sh" | "bash" | "zsh" => "bash",
            _ => return None,
        },
    })
}

/// The language of a script, from the program its first line names.
fn by_shebang(text: &str) -> Option<&'static str> {
    let line = text.strip_prefix("#!")?.lines().next()?;
    let mut words = line
        .split([' ', '\t', '/'])
        .filter(|w| !w.is_empty() && !w.starts_with('-') && !w.contains('='));
    let program = words.rfind(|w| {
        let w = w.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        PROGRAMS.iter().any(|(name, _)| *name == w)
    })?;
    let program = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let found = PROGRAMS.iter().find(|(name, _)| *name == program);
    found.map(|(_, lang)| *lang)
}

const PROGRAMS: [(&str, &str); 17] = [
    ("sh", "bash"),
    ("bash", "bash"),
    ("dash", "bash"),
    ("ksh", "bash"),
    ("zsh", "bash"),
    ("fish", "fish"),
    ("nu", "nushell"),
    ("python", "python"),
    ("node", "javascript"),
    ("bun", "typescript"),
    ("deno", "typescript"),
    ("ruby", "ruby"),
    ("perl", "perl"),
    ("lua", "lua"),
    ("php", "php"),
    ("awk", "awk"),
    ("just", "just"),
];

/// The colours of the files in the diff, each read whole, so that a string or comment that
/// begins in a folded part has its colour in the lines below as well.
pub struct Colors {
    diffs: Rc<Vec<FileDiff>>,
    files: Vec<File>,
}

struct File {
    lang: Option<&'static str>,
    old: OnceCell<Vec<Line>>,
    new: OnceCell<Vec<Line>>,
    edited: RefCell<Option<Edited>>,
}

/// The new side, once it was edited.
struct Edited {
    text: String,
    revision: u64,
    lines: Vec<Line>,
}

struct Line {
    start: usize,
    colors: Box<[Highlight]>,
}

/// The colours of line `n` of `text`, counted from 1, if it reads `line`.
fn of_line(lines: &[Line], text: &str, n: u32, line: &str) -> Option<Vec<Highlight>> {
    let found = lines.get(n.checked_sub(1)? as usize)?;
    let same = text[found.start..].starts_with(line);
    same.then(|| {
        let within = found.colors.iter().filter(|h| h.0.end <= line.len());
        within.cloned().collect()
    })
}

impl File {
    fn colors(&self, diff: &FileDiff, at: LineRef, line: &str) -> Option<Vec<Highlight>> {
        let lang = self.lang?;
        if at.side == Side::New
            && let Some(e) = &*self.edited.borrow()
        {
            return of_line(&e.lines, &e.text, at.line, line);
        }
        let text = diff.text(at.side)?;
        let side = match at.side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        of_line(side.get_or_init(|| lines(lang, text)), text, at.line, line)
    }
}

fn lines(lang: &'static str, text: &str) -> Vec<Line> {
    let mut session = SyntaxSession::new(Some(lang), text);
    session.flush();
    let mut colors = Vec::new();
    // In a live Rune session line_byte_offset(i) sums all i preceding lengths.
    // Walk the original UTF-8 once. Rune treats CRLF as one ending and also
    // accepts lone CR, including a final empty line after a terminator.
    let breaks = text.match_indices(['\r', '\n']).filter_map(|(i, end)| {
        (end != "\r" || text.as_bytes().get(i + 1) != Some(&b'\n')).then_some(i + 1)
    });
    let mut starts = std::iter::once(0).chain(breaks);
    (0..session.line_count())
        .map(|i| {
            session.line_highlights_into(i, &mut colors);
            Line {
                start: starts.next().unwrap_or(text.len()),
                colors: colors.as_slice().into(),
            }
        })
        .collect()
}

impl Colors {
    pub fn new(diffs: Rc<Vec<FileDiff>>) -> Colors {
        let file = |diff: &FileDiff| {
            let text = |side| diff.text(side).filter(|t| !t.is_empty());
            let text = text(Side::New).or(text(Side::Old)).unwrap_or_default();
            File {
                lang: of(diff.path(), text),
                old: OnceCell::new(),
                new: OnceCell::new(),
                edited: RefCell::new(None),
            }
        };
        let files = diffs.iter().map(file).collect();
        Colors { diffs, files }
    }

    /// Takes in an edit of a file's new side.
    pub fn edited(&self, file: usize, text: String) {
        if let Some(f) = self.files.get(file) {
            let revision = f.edited.borrow().as_ref().map_or(0, |e| e.revision) + 1;
            let lines = f.lang.map_or_else(Vec::new, |lang| lines(lang, &text));
            f.edited.replace(Some(Edited {
                text,
                revision,
                lines,
            }));
        }
    }
}

impl DiffHighlightProvider for Colors {
    fn line_version(&self, file: usize, at: LineRef) -> u64 {
        match (self.files.get(file), at.side) {
            (Some(f), Side::New) => f.edited.borrow().as_ref().map_or(0, |e| e.revision),
            _ => 0,
        }
    }

    fn line_highlights(&self, file: usize, at: LineRef, line: &str) -> ProvidedHighlights {
        let of = self.files.get(file).zip(self.diffs.get(file));
        let runs = of.and_then(|(f, diff)| {
            f.colors(diff, at, line).or_else(|| {
                let alone = Highlighter::builtin().highlight(Some(f.lang?), line);
                Some(alone.to_vec())
            })
        });
        ProvidedHighlights {
            runs: runs.unwrap_or_default(),
            pending: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_files_by_name_then_by_what_runs_them() {
        for (path, lang) in [
            ("a/justfile", "just"),
            ("Cargo.lock", "toml"),
            (".envrc", "bash"),
            (".env.local", "dotenv"),
            (".gitignore", "codeowners"),
            ("README.md", "markdown"),
            ("src/a.rs", "rust"),
        ] {
            assert_eq!(of(path, ""), Some(lang), "{path}");
        }
        assert_eq!(of("LICENSE", "text"), None);
        for (text, lang) in [
            ("#!/bin/sh\n", Some("bash")),
            ("#!/usr/bin/env -S python3.12 -u\n", Some("python")),
            ("#!/usr/bin/env FOO=1 node\n", Some("javascript")),
            ("#!/usr/bin/env\n", None),
            ("# node", None),
        ] {
            assert_eq!(of("run", text), lang, "{text}");
        }
    }

    #[test]
    fn names_only_languages_that_rune_has() {
        let names = ["just", "bash", "toml", "json", "yaml", "ruby", "python"];
        let more = ["groovy", "nginx", "dockerfile", "makefile", "vim", "lua"];
        let rest = ["ini", "codeowners", "dotenv", "xml", "csv"];
        let programs = PROGRAMS.iter().map(|p| p.1);
        for name in names.into_iter().chain(more).chain(rest).chain(programs) {
            let found = SyntaxSession::new(Some(name), "").lang_name();
            assert_ne!(found, "auto", "{name}");
        }
    }

    #[test]
    fn diff_offsets_and_highlights_match_rune_through_mixed_endings() {
        for lang in ["rust", "markdown", "toml", "python"] {
            for text in [
                "",
                "\r",
                "\n",
                "\r\n",
                "a\r\n\r\n\r",
                "a\rβ\n🪶\r\n\nend",
                "/* wide\r\nλ */\nlet x = 1;\r// fin\r",
                "\u{feff}title\n\n☃\r\n",
                "\r\r\n\n\r\r🗺️\u{2028}a\u{2029}\0\n",
            ] {
                let mut reference = SyntaxSession::new(Some(lang), text);
                reference.flush();
                let actual = lines(lang, text);
                assert_eq!(actual.len(), reference.line_count());
                let mut expected = Vec::new();
                for (i, line) in actual.iter().enumerate() {
                    let start = reference.line_byte_offset(i).unwrap_or(text.len());
                    assert_eq!(line.start, start, "{lang} {text:?} row {i}");
                    reference.line_highlights_into(i, &mut expected);
                    assert_eq!(line.colors.as_ref(), expected, "{lang} {text:?} row {i}");
                }
                assert!(of_line(&actual, text, 0, "").is_none());
            }
        }
    }

    #[test]
    fn colours_a_line_by_what_comes_before_it() {
        let text = "/* one\ntwo */\nfn a() {}\n";
        let colors = Colors::new(Rc::new(vec![FileDiff::from_texts("a.rs", "", text)]));
        let at = |line| LineRef::new(Side::New, line);
        let of = |line, text: &str| colors.line_highlights(0, at(line), text).runs;
        assert_eq!(of(2, "two */").len(), 1);
        assert_eq!(of(2, "two */")[0].0, 0..6);
        // Asked about another text, it looks at that alone.
        assert_ne!(of(2, "let two = 2;"), of(2, "two */"));
        assert_eq!(colors.line_version(0, at(2)), 0);
        colors.edited(0, "fn b() {}\n".to_owned());
        assert_eq!(colors.line_version(0, at(2)), 1);
        assert!(!of(1, "fn b() {}").is_empty());
        assert!(of(9, "").is_empty());
    }
}
