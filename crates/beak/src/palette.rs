//! Choosing a file, a command or a branch by typing part of its name.
use std::ops::Range;

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use repo::git::Branch;
use rune::text;
use rune::{Cursor, El, Key, KeyEvent, Mods, ScrollSpec, Span, TextEdit, Tx, col, icon, rich, row};
use rune_kit::{Kit, TextInput};

use crate::edit::{Ask, Then};
use crate::graph::ago;
use crate::markdown::{headings, is_markdown};
use crate::source::Wish;
use crate::theme::{MODIFIED, MUTED, SEPARATOR, TEXT, hex};
use crate::work::Op;
use crate::{Screen, State, commands, icons};

const SHOWN: usize = 50;
const ROW_H: f32 = 28.0;

/// Branches to switch to, or to compare with.
pub struct Branches {
    all: Vec<Branch>,
    compares: bool,
}

pub struct Palette {
    edit: TextEdit,
    rows: Vec<Row>,
    /// The branches, when they are what there is to choose from.
    branches: Option<Branches>,
    at: usize,
    matcher: Matcher,
}

#[derive(Debug, PartialEq)]
pub struct Match {
    pub path: String,
    /// The bytes of `path` that were typed.
    pub marks: Vec<usize>,
}

/// One of the things to choose from.
struct Row {
    what: What,
    /// What was typed is marked in this.
    name: Match,
    /// Stands at the end.
    note: String,
}

enum What {
    File,
    /// The place of the command among all.
    Command(usize),
    Branch(Branch),
    NewBranch,
    /// Where in the open file the heading is.
    Heading(usize),
}

impl Palette {
    /// What was typed after the `>` that asks for commands.
    fn command(&self) -> Option<&str> {
        let typed = self.edit.text.strip_prefix('>');
        typed.filter(|_| self.branches.is_none())
    }

    /// What was typed after the `@` that asks for the headings of the open file.
    fn heading(&self) -> Option<&str> {
        let typed = self.edit.text.strip_prefix('@');
        typed.filter(|_| self.branches.is_none())
    }

    pub fn is_of_commands(&self) -> bool {
        self.command().is_some()
    }

    pub fn is_of_files(&self) -> bool {
        self.branches.is_none() && !self.is_of_commands() && self.heading().is_none()
    }
}

/// Those of `all` whose names hold what was typed, best first, or all if nothing was.
fn among<T>(mut all: Vec<(String, T)>, typed: &str, matcher: &mut Matcher) -> Vec<(Match, T)> {
    if typed.trim().is_empty() {
        let whole = |(path, it)| {
            (
                Match {
                    path,
                    marks: Vec::new(),
                },
                it,
            )
        };
        return all.into_iter().take(SHOWN).map(whole).collect();
    }
    let names: Vec<String> = all.iter().map(|(name, _)| name.clone()).collect();
    let found = rank(&names, typed, matcher).into_iter();
    let found = found.filter_map(|m| {
        let at = all.iter().position(|(name, _)| *name == m.path)?;
        Some((m, all.swap_remove(at).1))
    });
    found.collect()
}

/// A name for a branch from what was typed: Git allows no spaces.
fn branch_name(typed: &str) -> String {
    typed.split_whitespace().collect::<Vec<_>>().join("-")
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
            branches: None,
            at: 0,
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
        });
        self.fill_palette();
    }

    pub fn close_palette(&mut self, tx: &mut Tx) {
        self.palette = None;
        self.focus_editor(tx);
    }

    /// Offers the branches, as soon as Git has listed them.
    pub fn choose_branch(&mut self) {
        if !self.edits.git {
            return;
        }
        self.offer_branches(false);
    }

    /// Offers the branches to compare with.
    pub fn choose_base(&mut self) {
        if self.edits.git {
            self.offer_branches(true);
        }
    }

    fn offer_branches(&mut self, compares: bool) {
        let root = self.edits.root.clone();
        self.branches.request((), move |()| {
            let all = if compares {
                repo::compare::bases(&root)
            } else {
                repo::git::branches(&root)
            };
            let all = all.map_err(|e| e.to_string())?;
            Ok(Branches { all, compares })
        });
    }

    pub fn list_branches(&mut self, branches: Result<Branches, String>) {
        match branches {
            Ok(branches) => {
                self.open_palette("");
                if let Some(p) = &mut self.palette {
                    p.branches = Some(branches);
                }
                self.fill_palette();
            }
            Err(e) => self.edits.ask = Some(Ask::Notice("Can\u{2019}t list the branches", e)),
        }
    }

    fn fill_palette(&mut self) {
        let Some(p) = &mut self.palette else {
            return;
        };
        p.at = 0;
        if let Some(Branches { all, compares }) = &p.branches {
            let (branches, compares) = (all, *compares);
            let typed = p.edit.text.trim();
            let name = |b: &Branch| if compares { b.label() } else { b.name.clone() };
            let all = branches.iter().map(|b| (name(b), b.clone())).collect();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let now = now.map_or(0, |d| d.as_secs() as i64);
            let rows = among(all, typed, &mut p.matcher).into_iter();
            let rows = rows.map(|(name, branch)| Row {
                name,
                note: match &branch.remote {
                    _ if branch.current => "current".to_owned(),
                    Some(remote) if !compares => format!("{remote}, {}", ago(now - branch.time)),
                    _ => ago(now - branch.time),
                },
                what: What::Branch(branch),
            });
            let new = branch_name(typed);
            let taken = new.is_empty() || branches.iter().any(|b| b.name == new);
            let new = (!taken && !compares).then(|| Row {
                what: What::NewBranch,
                name: Match {
                    path: new,
                    marks: Vec::new(),
                },
                note: "new branch".to_owned(),
            });
            p.rows = rows.chain(new).collect();
            return;
        }
        if let Some(typed) = p.command() {
            let typed = typed.to_owned();
            let all = commands::listed().map(|(at, title, keys)| (title, (at, keys)));
            let rows = among(all.collect(), &typed, &mut p.matcher).into_iter();
            let rows = rows.map(|(name, (at, keys))| Row {
                what: What::Command(at),
                name,
                note: keys,
            });
            p.rows = rows.collect();
            return;
        }
        if let Some(typed) = p.heading() {
            let typed = typed.to_owned();
            let open = self.buffers.current().filter(|b| is_markdown(&b.path));
            let all = open.map(|b| headings(&b.edit.text)).unwrap_or_default();
            // Some may have the same name, so they are told apart by where they are.
            let some = !typed.trim().is_empty();
            let mut left = all;
            let names: Vec<_> = left.iter().map(|h| (h.title.clone(), ())).collect();
            let found: Vec<Match> = if some {
                let found = among(names, &typed, &mut p.matcher).into_iter();
                found.map(|(name, ())| name).collect()
            } else {
                let whole = |(path, ())| Match {
                    path,
                    marks: Vec::new(),
                };
                names.into_iter().map(whole).collect()
            };
            let rows = found.into_iter().filter_map(|name| {
                let i = left.iter().position(|h| h.title == name.path)?;
                Some(Row {
                    what: What::Heading(left.remove(i).at),
                    name,
                    note: String::new(),
                })
            });
            p.rows = rows.collect();
            return;
        }
        let (name, line) = split_line(&p.edit.text);
        let files = if name.trim().is_empty() {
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
        let row = |name| Row {
            what: What::File,
            name,
            note: String::new(),
        };
        p.rows = files.into_iter().map(row).collect();
    }

    fn pick(&mut self, at: usize, tx: &mut Tx) {
        let Some(p) = &self.palette else {
            return;
        };
        let line = split_line(&p.edit.text).1.filter(|_| p.is_of_files());
        let Some(row) = p.rows.get(at) else {
            let open = self
                .buffers
                .current()
                .and_then(|b| b.file())
                .map(str::to_owned);
            if let (Some(path), Some(_)) = (open, line) {
                self.palette = None;
                self.open(&path, line, true, tx);
            }
            return;
        };
        let name = row.name.path.clone();
        match &row.what {
            What::File => {
                self.palette = None;
                self.open(&name, line, true, tx);
            }
            What::Command(at) => {
                let at = *at;
                self.close_palette(tx);
                commands::run(at, self, tx);
            }
            What::Branch(branch) if p.branches.as_ref().is_some_and(|b| b.compares) => {
                let branch = branch.clone();
                self.close_palette(tx);
                self.sidebar.set_open(true);
                self.show(Screen::Changes, tx);
                self.compare_with(branch, Wish::All);
            }
            What::Branch(branch) => {
                let op = Op::Switch(name, branch.remote.clone());
                let stay = branch.current;
                self.close_palette(tx);
                if !stay {
                    let unsaved = self.edits.unsaved().map(str::to_owned).collect();
                    self.leave(unsaved, Then::Run(op), tx);
                }
            }
            What::Heading(at) => {
                let at = *at;
                self.close_palette(tx);
                if let Some(id) = self.buffers.current().map(|b| b.id) {
                    self.go_to_place(id, at, tx);
                }
            }
            What::NewBranch => {
                self.close_palette(tx);
                self.run(Op::Branch(name));
            }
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
        tx.scroll_into_view_in("choices", choice_key(&p.rows[p.at]));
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

fn choice_key(r: &Row) -> String {
    let of = match &r.what {
        What::File => "",
        What::Command(_) => "command ",
        What::Branch(b) => b.remote.as_deref().unwrap_or("branch "),
        What::NewBranch => "new ",
        What::Heading(at) => return format!("heading {at}"),
    };
    format!("{of}{}", r.name.path)
}

fn choice(r: &Row, i: usize, on: bool, k: &Kit) -> El {
    let m = &r.name;
    let file = matches!(r.what, What::File);
    let split = m.path.rfind('/').filter(|_| file).map_or(0, |i| i + 1);
    let part = |from, to, color| marked(&m.path, from..to, &m.marks, color);
    let glyph = match r.what {
        What::File => {
            let (glyph, color) = icons::for_path(&m.path);
            Some(icon(glyph, 16.0).color(color))
        }
        What::Command(_) | What::Heading(_) => None,
        What::Branch(_) => Some(icon(&icons::CHANGES, 16.0).color(hex(MUTED))),
        What::NewBranch => Some(icon(&icons::PLUS, 16.0).color(hex(MUTED))),
    };
    let e = row()
        .key(choice_key(r))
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
        .children(glyph)
        .child(part(split, m.path.len(), TEXT).font(k.ty.ui));
    let e = if split > 0 {
        let folder = part(0, split - 1, MUTED).font(k.ty.small);
        e.child(folder.truncate_head().shrink())
    } else {
        e
    };
    let e = if r.note.is_empty() {
        e
    } else {
        let note = text(r.note.clone()).font(k.ty.ui).color(hex(MUTED));
        e.child(row().grow(1.0)).child(note.shrink_by(0.0))
    };
    if on {
        e.fill(hex("#19283c"))
    } else {
        e.hover(hex("#19283c80"))
    }
}

pub fn view(s: &State, k: &Kit) -> Option<El> {
    let p = s.palette.as_ref()?;
    let (label, hint) = if p.branches.as_ref().is_some_and(|b| b.compares) {
        (
            "Compare with branch",
            "Type part of the name of the branch to compare with",
        )
    } else if p.branches.is_some() {
        (
            "Switch branch",
            "Type part of a branch\u{2019}s name, or a new one",
        )
    } else {
        let hint =
            "Type part of a file\u{2019}s name, :12 for a line, @ for headings, or > for commands";
        ("Open file", hint)
    };
    let field = TextInput::new(&p.edit)
        .caret_blink(s.caret.blinks())
        .label(label)
        .placeholder(hint)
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
        .shrink()
        .min_h(0.0)
        .padding(6.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("listbox")
        .label("Choices");
    for (i, m) in p.rows.iter().enumerate() {
        list = list.child(choice(m, i, i == p.at, k));
    }
    if p.rows.is_empty() {
        let (name, line) = split_line(&p.edit.text);
        let open = s.buffers.current().is_some();
        let note = match line {
            _ if p.is_of_commands() => "No commands match.".to_owned(),
            _ if p.heading().is_some() => "No headings match.".to_owned(),
            _ if p.branches.is_some() => "There are no branches yet.".to_owned(),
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
        .w_full()
        .max_w(600.0)
        .max_h_full()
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
            .px(8.0)
            .py(8.0)
            .child(
                card.role("dialog")
                    .label(label)
                    .modal_tx(true, |s: &mut State, tx: &mut Tx| s.close_palette(tx)),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_all_until_something_is_typed() {
        let mut matcher = Matcher::new(Config::DEFAULT);
        let all = || {
            ["Save", "Save All", "Fetch"]
                .map(|n| (n.to_owned(), n.len()))
                .to_vec()
        };
        let mut names = |typed| {
            let found = among(all(), typed, &mut matcher).into_iter();
            found.map(|(m, len)| (m.path, len)).collect::<Vec<_>>()
        };
        assert_eq!(names(" ").len(), 3);
        assert_eq!(
            names("save"),
            [("Save".to_owned(), 4), ("Save All".to_owned(), 8)]
        );
        assert_eq!(branch_name(" fix  the bug "), "fix-the-bug");
    }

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
