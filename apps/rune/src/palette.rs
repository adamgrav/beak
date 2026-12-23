//! Opening a file by typing part of its name.
use std::ops::Range;

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use rune::text;
use rune::{Cursor, El, Key, KeyEvent, Mods, ScrollSpec, Span, TextEdit, Tx, col, icon, rich, row};
use rune_kit::{Kit, TextInput};

use crate::theme::{MODIFIED, MUTED, SEPARATOR, TEXT, hex};
use crate::{State, icons};

const SHOWN: usize = 50;
const ROW_H: f32 = 28.0;

pub struct Palette {
    edit: TextEdit,
    rows: Vec<Match>,
    at: usize,
    matcher: Matcher,
}

#[derive(Debug, PartialEq)]
pub struct Match {
    pub path: String,
    /// The bytes of `path` that were typed.
    pub marks: Vec<usize>,
}

/// Splits `name:12` into the name and the line.
fn split_line(typed: &str) -> (&str, Option<u32>) {
    match typed.rsplit_once(':') {
        Some((name, "")) => (name, None),
        Some((name, line)) => match line.parse() {
            Ok(line) => (name, Some(u32::max(line, 1))),
            Err(_) => (typed, None),
        },
        None => (typed, None),
    }
}

/// `path` for the matcher, which counts in characters.
fn haystack<'a>(path: &'a str, chars: &'a mut Vec<char>) -> Utf32Str<'a> {
    if path.is_ascii() {
        return Utf32Str::Ascii(path.as_bytes());
    }
    chars.clear();
    chars.extend(path.chars());
    Utf32Str::Unicode(chars)
}

/// The paths that hold what was typed, best first: those that hold it in the file's name lead.
pub fn rank(paths: &[String], typed: &str, matcher: &mut Matcher) -> Vec<Match> {
    let pattern = Pattern::new(
        typed,
        CaseMatching::Smart,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut chars = Vec::new();
    let name_at = |path: &str| path.rfind('/').map_or(0, |i| i + 1);
    let mut found: Vec<_> = paths
        .iter()
        .filter_map(|path| {
            let whole = pattern.score(haystack(path, &mut chars), matcher)?;
            let name = pattern.score(haystack(&path[name_at(path)..], &mut chars), matcher);
            Some((name.is_some(), name.unwrap_or(whole), path))
        })
        .collect();
    found.sort_by(|a, b| {
        let best = (b.0, b.1).cmp(&(a.0, a.1));
        best.then_with(|| a.2.len().cmp(&b.2.len()))
            .then_with(|| a.2.cmp(b.2))
    });
    found.truncate(SHOWN);
    let rows = found.into_iter().map(|(in_name, _, path)| {
        let from = if in_name { name_at(path) } else { 0 };
        let mut at = Vec::new();
        pattern.indices(haystack(&path[from..], &mut chars), matcher, &mut at);
        at.sort_unstable();
        at.dedup();
        let starts: Vec<usize> = path[from..].char_indices().map(|(i, _)| from + i).collect();
        Match {
            path: path.clone(),
            marks: at.into_iter().map(|i| starts[i as usize]).collect(),
        }
    });
    rows.collect()
}

impl State {
    pub fn open_palette(&mut self, typed: &str) {
        self.buffers.blur();
        self.search.field.edit.focused = false;
        self.find.blur();
        let mut edit = TextEdit::new(typed);
        edit.focused = true;
        self.palette = Some(Palette {
            edit,
            rows: Vec::new(),
            at: 0,
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
        });
        self.fill_palette();
    }

    pub fn close_palette(&mut self, tx: &mut Tx) {
        self.palette = None;
        self.focus_editor(tx);
    }

    fn fill_palette(&mut self) {
        let Some(p) = &mut self.palette else {
            return;
        };
        p.at = 0;
        let (name, line) = split_line(&p.edit.text);
        p.rows = if name.trim().is_empty() {
            if line.is_some() || p.edit.text.starts_with(':') {
                Vec::new()
            } else {
                // The files seen last, then all others.
                let recent = self.buffers.recent.iter();
                let others = self.paths.iter();
                let others = others.filter(|p| !self.buffers.recent.contains(p));
                let current = self.buffers.current().map(|b| &b.path);
                let paths = recent.chain(others).filter(|p| Some(*p) != current);
                let row = |path: &String| Match {
                    path: path.clone(),
                    marks: Vec::new(),
                };
                paths.take(SHOWN).map(row).collect()
            }
        } else {
            rank(&self.paths, name, &mut p.matcher)
        };
    }

    fn pick(&mut self, at: usize, tx: &mut Tx) {
        let Some(p) = &self.palette else {
            return;
        };
        let line = split_line(&p.edit.text).1;
        let path = match p.rows.get(at) {
            Some(row) => Some(row.path.clone()),
            None if line.is_some() => self.buffers.current().map(|b| b.path.clone()),
            None => None,
        };
        if let Some(path) = path {
            self.palette = None;
            self.open(&path, line, true, tx);
        }
    }

    fn palette_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(p) = &mut self.palette else {
            return false;
        };
        let count = p.rows.len();
        match ev.key {
            Key::Enter => {
                let at = p.at;
                self.pick(at, tx);
                return true;
            }
            Key::Down if ev.mods == Mods::default() && count > 0 => p.at = (p.at + 1) % count,
            Key::Up if ev.mods == Mods::default() && count > 0 => {
                p.at = (p.at + count - 1) % count;
            }
            _ => return false,
        }
        tx.scroll_into_view_in("choices", p.rows[p.at].path.clone());
        true
    }
}

/// `part` of `path`, with the bytes at `marks` standing out.
pub fn marked(path: &str, part: Range<usize>, marks: &[usize], color: &str) -> El {
    let marks = marks.iter().filter(|at| part.contains(*at));
    let spans = marks.map(|at| {
        let len = path[*at..].chars().next().map_or(1, char::len_utf8);
        Span::new(at - part.start, at - part.start + len)
            .color(hex(MODIFIED))
            .weight(600.0)
    });
    let spans = spans.collect::<Vec<_>>();
    rich(path[part].to_owned(), spans).color(hex(color))
}

fn choice(m: &Match, i: usize, on: bool, k: &Kit) -> El {
    let split = m.path.rfind('/').map_or(0, |i| i + 1);
    let part = |from, to, color| marked(&m.path, from..to, &m.marks, color);
    let (glyph, color) = icons::for_path(&m.path);
    let e = row()
        .key(m.path.clone())
        .w_full()
        .h(ROW_H)
        .shrink_by(0.0)
        .px(10.0)
        .gap(7.0)
        .items_center()
        .radius(6.0)
        .role("option")
        .label(m.path.clone())
        .a11y_selected(on)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State, tx: &mut Tx| s.pick(i, tx))
        .child(icon(glyph, 16.0).color(color))
        .child(part(split, m.path.len(), TEXT).font(k.ty.ui));
    let e = if split > 0 {
        let folder = part(0, split - 1, MUTED).font(k.ty.small);
        e.child(folder.truncate_head().shrink())
    } else {
        e
    };
    if on {
        e.fill(hex("#19283c"))
    } else {
        e.hover(hex("#19283c80"))
    }
}

pub fn view(s: &State, k: &Kit) -> Option<El> {
    let p = s.palette.as_ref()?;
    let field = TextInput::new(&p.edit)
        .label("Open file")
        .placeholder("Type part of a file\u{2019}s name, or :12 to go to a line")
        .width(None)
        .height(36.0)
        .plain()
        .on_edit_opt(|s: &mut State| s.palette.as_mut().map(|p| &mut p.edit))
        .on_change(|s: &mut State, tx: &mut Tx| {
            s.fill_palette();
            tx.scroll_to_instant("choices", 0.0, 0.0);
        })
        .on_key_preview(|s: &mut State, ev, tx| s.palette_key(ev, tx))
        .build(k);
    let mut list = col()
        .key("choices")
        .w_full()
        .max_h(ROW_H * 12.0 + 12.0)
        .padding(6.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("listbox")
        .label("Files");
    for (i, m) in p.rows.iter().enumerate() {
        list = list.child(choice(m, i, i == p.at, k));
    }
    if p.rows.is_empty() {
        let (name, line) = split_line(&p.edit.text);
        let open = s.buffers.current().is_some();
        let note = match line {
            _ if !name.trim().is_empty() => "No files match.".to_owned(),
            _ if !open => "Open a file first to go to a line in it.".to_owned(),
            Some(line) => format!("Return goes to line {line}."),
            None => "Type the number of a line.".to_owned(),
        };
        list = list.child(
            row()
                .h(ROW_H)
                .px(10.0)
                .items_center()
                .child(text(note).font(k.ty.ui).color(hex(MUTED))),
        );
    }
    let card = col()
        .key("card")
        .w(600.0)
        .radius(10.0)
        .fill(hex("#1c1c1c"))
        .child(row().w_full().px(8.0).child(field))
        .child(row().w_full().h(1.0).fill(hex(SEPARATOR)))
        .child(list);
    let card = k.elevate(card.border(0.5, hex("#3a3a3a")), &k.elevation.floating);
    Some(
        col()
            .key("palette")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .items_center()
            .pt(8.0)
            .child(
                card.role("dialog")
                    .label("Open file")
                    .modal_tx(true, |s: &mut State, tx: &mut Tx| s.close_palette(tx)),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_off_a_line() {
        assert_eq!(split_line("a.rs"), ("a.rs", None));
        assert_eq!(split_line("a.rs:12"), ("a.rs", Some(12)));
        assert_eq!(split_line("a.rs:"), ("a.rs", None));
        assert_eq!(split_line(":0"), ("", Some(1)));
        assert_eq!(split_line("a:b"), ("a:b", None));
    }

    #[test]
    fn prefers_the_name_of_the_file() {
        let paths = [
            "main/other.rs",
            "docs/domain.md",
            "src/main.rs",
            "é/mäin.rs",
            "src/lib.rs",
        ];
        let paths = paths.map(str::to_owned);
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut rank = |typed| {
            let found = rank(&paths, typed, &mut matcher).into_iter();
            found.map(|m| (m.path, m.marks)).collect::<Vec<_>>()
        };
        let found = rank("main");
        assert_eq!(found[0], ("src/main.rs".into(), vec![4, 5, 6, 7]));
        assert_eq!(found.last().unwrap().0, "main/other.rs");
        assert!(found.contains(&("é/mäin.rs".into(), vec![3, 4, 6, 7])));
        assert_eq!(rank("src lib")[0].0, "src/lib.rs");
        assert_eq!(rank("zzz"), []);
    }
}
