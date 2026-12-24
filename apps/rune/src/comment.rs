//! Makes lines into comments, and back.
use rune::{TextEdit, Tx};

use crate::buffers::As;
use crate::{Screen, State, lang};

/// What a comment starts with in `lang`, and ends with unless the line ends it.
fn marks(lang: &str) -> Option<(&'static str, &'static str)> {
    Some(match lang {
        "rust" | "javascript" | "typescript" | "tsx" | "jsx" | "c" | "cpp" | "go" | "java"
        | "kotlin" | "swift" | "scala" | "csharp" | "dart" | "zig" | "php" | "groovy" | "json"
        | "jsonc" | "json5" | "scss" | "less" | "proto" | "protobuf" | "wgsl" | "glsl"
        | "solidity" | "objc" | "objective-c" => ("//", ""),
        "python" | "ruby" | "bash" | "shell" | "toml" | "yaml" | "just" | "makefile"
        | "dockerfile" | "perl" | "nix" | "r" | "elixir" | "ini" | "codeowners" | "dotenv"
        | "nginx" | "fish" | "nushell" | "awk" | "julia" | "hcl" | "terraform" | "graphql"
        | "powershell" | "cmake" => ("#", ""),
        "sql" | "lua" | "haskell" | "elm" => ("--", ""),
        "clojure" | "lisp" | "scheme" | "elisp" => (";", ""),
        "latex" | "tex" | "erlang" => ("%", ""),
        "vim" => ("\"", ""),
        "css" => ("/*", "*/"),
        "html" | "xml" | "markdown" | "svelte" | "vue" => ("<!--", "-->"),
        _ => return None,
    })
}

/// Turns the lines that are selected into comments, or back if they all are, as one step.
fn toggle(edit: &mut TextEdit, (open, close): (&str, &str)) {
    let (a, b) = edit.range();
    let text = &edit.text;
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    // Of a line that the selection only just reaches, nothing is selected.
    let last = if b > a && text[..b].ends_with('\n') {
        b - 1
    } else {
        b
    };
    let end = text[last..].find('\n').map_or(text.len(), |i| last + i);

    let mut lines = Vec::new();
    let mut at = start;
    for line in text[start..end].split('\n') {
        let indent = line.len() - line.trim_start().len();
        // A lone empty line is made a comment to type in.
        if !line.trim().is_empty() || start + line.len() == end {
            lines.push((at, line, indent));
        }
        at += line.len() + 1;
    }
    let is_comment = |(_, line, indent): &(usize, &str, usize)| {
        let line = line[*indent..].trim_end();
        line.len() >= open.len() + close.len() && line.starts_with(open) && line.ends_with(close)
    };
    // Where in the text how much goes, and what comes in its place.
    let mut changes: Vec<(usize, usize, String)> = Vec::new();
    if lines.iter().all(is_comment) {
        for (at, line, indent) in &lines {
            let after = indent + open.len();
            let space = usize::from(line[after..].starts_with(' '));
            changes.push((at + indent, open.len() + space, String::new()));
            if !close.is_empty() {
                let end = line.trim_end().len();
                let before = &line[after + space..end - close.len()];
                let space = usize::from(before.ends_with(' '));
                let gone = close.len() + space;
                changes.push((at + end - gone, gone, String::new()));
            }
        }
    } else {
        let indent = lines.iter().map(|l| l.2).min().unwrap_or(0);
        for (at, line, _) in &lines {
            changes.push((at + indent, 0, format!("{open} ")));
            if !close.is_empty() {
                changes.push((at + line.len(), 0, format!(" {close}")));
            }
        }
    }
    let mut new = String::new();
    let mut from = start;
    for (at, gone, with) in &changes {
        new.push_str(&text[from..*at]);
        new.push_str(with);
        from = at + gone;
    }
    new.push_str(&text[from..end]);
    let moved = |i: usize| {
        let before = changes.iter().filter(|(at, ..)| *at <= i);
        before.fold(i, |to, (at, gone, with)| {
            // What ends a comment stays behind the caret.
            let ends = gone == &0 && !close.is_empty() && with.ends_with(close);
            let added = if ends && *at == i { 0 } else { with.len() };
            to + added - (*gone).min(i - at)
        })
    };
    let (a, b) = (moved(a), moved(b));
    edit.set_selection(start, end);
    edit.insert(&new);
    edit.set_selection(a, b);
}

impl State {
    pub fn toggle_comment(&mut self, _: &mut Tx) {
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        if self.screen == Screen::Changes || b.shown == As::Page || b.locked.is_some() {
            return;
        }
        let Some(marks) = lang::of(&b.path, &b.edit.text).and_then(marks) else {
            return;
        };
        toggle(&mut b.edit, marks);
        self.typed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toggled(
        text: &str,
        (a, b): (usize, usize),
        marks: (&str, &str),
    ) -> (String, (usize, usize)) {
        let mut edit = TextEdit::new(text);
        edit.set_selection(a, b);
        toggle(&mut edit, marks);
        (edit.text.to_string(), edit.range())
    }

    #[test]
    fn makes_comments_and_back() {
        let text = "a {\n    b\n\n      c\n}\n";
        let commented = "a {\n    // b\n\n    //   c\n}\n";
        assert_eq!(toggled(text, (8, 17), ("//", "")).0, commented);
        assert_eq!(toggled(commented, (4, 24), ("//", "")).0, text);
        // The caret stays by the same letter.
        assert_eq!(toggled("ab", (1, 1), ("#", "")), ("# ab".into(), (3, 3)));
        assert_eq!(toggled("# ab", (3, 3), ("#", "")), ("ab".into(), (1, 1)));
        assert_eq!(toggled("", (0, 0), ("#", "")), ("# ".into(), (2, 2)));
        // The line after the selection is left alone.
        assert_eq!(toggled("a\nb", (0, 2), ("#", "")).0, "# a\nb");
    }

    #[test]
    fn closes_comments_that_need_it() {
        let html = ("<!--", "-->");
        assert_eq!(
            toggled("  <b>", (5, 5), html),
            ("  <!-- <b> -->".into(), (10, 10))
        );
        assert_eq!(toggled("  <!-- <b> -->", (10, 10), html).0, "  <b>");
        assert_eq!(toggled("<!---->", (0, 0), html).0, "");
    }
}
