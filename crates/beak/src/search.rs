//! Searching all files, in the sidebar.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use repo::search::{Found, Hit, Matcher, Query};
use rune::{Anim, Cursor, El, GrowthSpec, Key, KeyEvent, Latest, ScrollSpec, TextEdit};
use rune::{TextHighlight, Tx, col, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::edit::Ask;
use crate::find::expander;
use crate::replace::{Replace, Replaced, amount, button};
use crate::theme::{self, ADDED, BG, DELETED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{Screen, State, icons};

const LIMIT: usize = 10_000;
const ROW_H: f32 = 24.0;

/// A field for a [`Query`].
#[derive(Default)]
pub struct Field {
    pub edit: TextEdit,
    case: bool,
    word: bool,
    regex: bool,
}

impl Field {
    /// What to look for, unless the field is empty.
    pub fn matcher(&self) -> Option<Result<Matcher, String>> {
        (!self.edit.text.is_empty()).then(|| self.query().matcher())
    }

    fn query(&self) -> Query {
        Query {
            text: self.edit.text.clone(),
            case: self.case,
            word: self.word,
            regex: self.regex,
        }
    }

    /// Puts the caret in the field, with its text, or `text`, selected.
    pub fn focus(&mut self, text: Option<String>) {
        if let Some(text) = text {
            self.edit = TextEdit::new(text);
        }
        self.edit.set_selection(0, self.edit.text.len());
        self.edit.focused = true;
    }
}

/// The buttons at the end of a [`Field`] that say how to match.
pub fn toggles(
    field: &Field,
    lens: fn(&mut State) -> &mut Field,
    changed: fn(&mut State, &mut Tx),
) -> El {
    let button = |label: &'static str, glyph, on: bool, flag: fn(&mut Field) -> &mut bool| {
        let b = row()
            .key(label)
            .w(20.0)
            .h(20.0)
            .center()
            .radius(4.0)
            .role("checkbox")
            .label(label)
            .help(label)
            .checked(on)
            .keeps_text_selection()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                let on = flag(lens(s));
                *on = !*on;
                changed(s, tx);
            })
            .child(icon(glyph, 16.0).color(hex(if on { TEXT } else { MUTED })));
        if on {
            b.fill(hex("#009fff4d"))
        } else {
            b.hover(hex(SEPARATOR))
        }
    };
    row()
        .key("match")
        .gap(2.0)
        .child(button("Match Case", &icons::CASE, field.case, |f| {
            &mut f.case
        }))
        .child(button("Match Whole Word", &icons::WORD, field.word, |f| {
            &mut f.word
        }))
        .child(button(
            "Use Regular Expression",
            &icons::REGEX,
            field.regex,
            |f| &mut f.regex,
        ))
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    File(usize),
    Hit(usize, usize),
}

pub struct Search {
    pub field: Field,
    /// The sidebar also has a field for the text to replace results with.
    pub replacing: bool,
    pub with: TextEdit,
    request: Latest<Result<Found, String>>,
    /// The query and replacement that `found` answers.
    asked: (Query, String),
    /// Whether `found` is up to date, so that its results may be replaced.
    pub settled: bool,
    /// The last replacing, until something else is searched for.
    pub replaced: Option<Replaced>,
    /// Ends the search that is running, once its answer is no longer wanted.
    stop: Arc<AtomicBool>,
    found: Found,
    /// What the list shows: `found` without the files that are folded away.
    rows: Vec<Row>,
    folded: BTreeSet<String>,
    at: Option<usize>,
    pub status: Result<String, String>,
}

impl Default for Search {
    fn default() -> Search {
        Search {
            field: Field::default(),
            replacing: false,
            with: TextEdit::new(""),
            asked: Default::default(),
            settled: false,
            replaced: None,
            request: Latest::default().debounce(Duration::from_millis(80)),
            stop: Arc::default(),
            found: Found::default(),
            rows: Vec::new(),
            folded: BTreeSet::new(),
            at: None,
            status: Ok(String::new()),
        }
    }
}

impl Search {
    pub fn set_waker(&self, waker: rune::Waker) {
        self.request.set_waker(waker);
    }

    pub fn blur(&mut self) {
        self.field.edit.focused = false;
        self.with.focused = false;
    }

    /// The results to replace: the one in `row` or those of its file, or else all of them.
    fn replace(&self, row: Option<usize>) -> Option<Replace> {
        let usable = self.settled && self.replacing && (row.is_some() || !self.found.more);
        let row = row.map(|row| self.rows.get(row));
        let files = self
            .found
            .files
            .iter()
            .enumerate()
            .filter_map(|(f, (path, hits))| {
                let wanted = |h: usize| match row {
                    Some(Some(Row::File(file))) => *file == f,
                    Some(Some(Row::Hit(file, hit))) => (*file, *hit) == (f, h),
                    Some(None) => false,
                    None => true,
                };
                let hits = hits.iter().enumerate().filter(|(h, _)| wanted(*h));
                let places: Vec<_> = hits.map(|(_, hit)| (hit.line, hit.range.start)).collect();
                (!places.is_empty()).then(|| (path.clone(), places))
            });
        let files: Vec<_> = files.collect();
        let (query, with) = self.asked.clone();
        (usable && !files.is_empty()).then_some(Replace { query, with, files })
    }

    fn show(&mut self, found: Found) {
        let chosen = self.at.and_then(|i| self.key(i));
        self.found = found;
        self.list();
        self.at = chosen.and_then(|key| {
            let mut rows = 0..self.rows.len();
            rows.find(|i| self.key(*i).as_ref() == Some(&key))
        });
    }

    fn list(&mut self) {
        self.rows.clear();
        for (f, (path, hits)) in self.found.files.iter().enumerate() {
            self.rows.push(Row::File(f));
            if !self.folded.contains(path) {
                self.rows.extend((0..hits.len()).map(|h| Row::Hit(f, h)));
            }
        }
    }

    fn key(&self, row: usize) -> Option<String> {
        Some(match *self.rows.get(row)? {
            Row::File(f) => self.found.files[f].0.clone(),
            Row::Hit(f, h) => {
                let (path, hits) = &self.found.files[f];
                format!("{path}:{}:{}", hits[h].line, hits[h].range.start)
            }
        })
    }

    fn hit(&self, row: usize) -> Option<(&str, &Hit)> {
        match *self.rows.get(row)? {
            Row::File(_) => None,
            Row::Hit(f, h) => {
                let (path, hits) = &self.found.files[f];
                Some((path, &hits[h]))
            }
        }
    }

    /// The next match in the list after the chosen one, or before it.
    fn next(&self, forward: bool) -> Option<usize> {
        let is_hit = |i: &usize| matches!(self.rows[*i], Row::Hit(..));
        match (forward, self.at) {
            (true, at) => (at.map_or(0, |i| i + 1)..self.rows.len()).find(is_hit),
            (false, at) => (0..at?).rev().find(is_hit),
        }
    }

    fn count(&self) -> String {
        let hits: usize = self.found.files.iter().map(|f| f.1.len()).sum();
        let files = self.found.files.len();
        match hits {
            0 => "No results".to_owned(),
            _ if self.found.more => format!("More than {hits} results, not all shown"),
            _ => amount(hits, files),
        }
    }
}

impl State {
    /// Shows the search, for the selected text if there is any.
    pub fn open_search(&mut self, tx: &mut Tx) {
        let selected = self.selected_text();
        self.sidebar.set_open(true);
        self.show(Screen::Search, tx);
        self.buffers.blur();
        let changed = selected.is_some() || self.search.replacing;
        self.search.field.focus(selected);
        if changed {
            self.start_search();
        }
    }

    pub fn start_search(&mut self) {
        self.look();
        let s = &mut self.search;
        s.settled = false;
        s.stop.store(true, Relaxed);
        s.request.cancel();
        let matcher = match s.field.matcher() {
            Some(Ok(matcher)) => matcher,
            other => {
                s.show(Found::default());
                s.status = match other {
                    Some(Err(e)) => Err(e),
                    _ => Ok(String::new()),
                };
                return;
            }
        };
        if !self.edits.has_folder() {
            s.show(Found::default());
            s.status = Ok("No folder is open".to_owned());
            return;
        }
        let stop = Arc::<AtomicBool>::default();
        s.stop = stop.clone();
        let edits = &self.edits;
        let drafts = edits.unsaved().filter_map(|path| {
            let text = edits.text(path)?;
            Some((path.to_owned(), text.to_owned()))
        });
        let drafts: BTreeMap<_, _> = drafts.collect();
        let git = edits.git;
        s.asked = (s.field.query(), s.with.text.clone());
        let with = s.replacing.then(|| matcher.replacement(&s.with.text));
        s.request.request(edits.root.clone(), move |root| {
            repo::search::search(&root, git, (&matcher, with.as_ref()), &drafts, LIMIT, &stop)
                .map_err(|e| e.to_string())
        });
    }

    /// Takes in the answer to a search. Says whether there was one.
    pub fn poll_search(&mut self) -> bool {
        let s = &mut self.search;
        match s.request.take() {
            Some(Ok(found)) => {
                s.show(found);
                s.status = Ok(s.count());
                s.settled = true;
            }
            Some(Err(e)) => s.status = Err(e),
            None => return false,
        }
        true
    }

    fn ask_to_replace(&mut self) {
        if let Some(replace) = self.search.replace(None) {
            self.edits.ask = Some(Ask::Replace(replace));
        }
    }

    fn choose(&mut self, row: usize, keep: bool, tx: &mut Tx) {
        self.search.at = Some(row);
        if let Some((path, hit)) = self.search.hit(row) {
            let (path, line, range) = (path.to_owned(), hit.line, hit.range.clone());
            self.open_hit(&path, line, range, keep, tx);
        }
    }

    fn search_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let row = match ev.key {
            Key::Down | Key::Up if ev.mods == rune::Mods::default() => {
                self.search.next(ev.key == Key::Down)
            }
            Key::Enter => {
                if let Some(row) = self.search.at.or(self.search.next(true)) {
                    self.choose(row, true, tx);
                }
                return true;
            }
            _ => return false,
        };
        if let Some(row) = row {
            self.choose(row, false, tx);
            // Opening a file takes the focus from every field.
            self.search.field.edit.focused = true;
            if let Some(key) = self.search.key(row) {
                tx.scroll_into_view_in("results", key);
            }
        }
        true
    }
}

/// The line of `hit`, with what would replace the match after it, and where both are.
fn preview(hit: &Hit) -> (String, Option<Range<usize>>, Range<usize>) {
    let Some(new) = &hit.new else {
        return (hit.excerpt.clone(), None, 0..0);
    };
    let new = new.replace('\n', "\u{21b5}").replace('\t', " ");
    let (before, after) = hit.excerpt.split_at(hit.mark.end);
    let shown = format!("{before}{new}{after}");
    (
        shown,
        Some(hit.mark.clone()),
        before.len()..before.len() + new.len(),
    )
}

fn result(s: &State, i: usize, k: &Kit) -> El {
    let search = &s.search;
    let chosen = search.at == Some(i);
    let key = search.key(i).unwrap_or_default();
    let base = row()
        .w_full()
        .h(ROW_H)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .role("treeitem")
        .hover_group()
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .a11y_selected(chosen);
    let base = if chosen {
        base.fill(hex("#19283c99"))
            .outline(1.0, -1.0, hex(theme::MODIFIED))
    } else {
        base.hover(hex("#19283c59"))
    };
    // A row may be built before others appear above it, so its handlers look it up by key.
    let find =
        move |s: &State| (0..s.search.rows.len()).find(|i| s.search.key(*i).as_ref() == Some(&key));
    let replaceable = search.replacing && search.settled;
    let one = |label: &'static str| {
        let find = find.clone();
        replaceable.then(|| {
            row()
                .key("replace")
                .pin(None, Some(2.0), Some(4.0), None)
                .w(20.0)
                .h(20.0)
                .center()
                .radius(4.0)
                .fill(hex(PANEL))
                .hover(hex(SEPARATOR))
                .cursor(Cursor::Pointer)
                .group_opacity(0.0, 1.0)
                .label(label)
                .help(label)
                .on_press(move |s: &mut State, _: &mut Tx| {
                    let row = find(s);
                    if let Some(replace) = row.and_then(|row| s.search.replace(Some(row))) {
                        s.replace(replace);
                    }
                })
                .child(icon(&icons::REPLACE, 16.0).color(hex(MUTED)))
        })
    };
    match search.rows[i] {
        Row::File(f) => {
            let (path, hits) = &search.found.files[f];
            let open = !search.folded.contains(path);
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let (glyph, color) = icons::for_path(path);
            let path = path.clone();
            let one = one("Replace all in this file");
            base.children(one)
                .label(path.clone())
                .expanded(open)
                .on_press(move |s: &mut State, _: &mut Tx| {
                    let folded = &mut s.search.folded;
                    if !folded.remove(&path) {
                        folded.insert(path.clone());
                    }
                    s.search.list();
                    s.search.at = None;
                })
                .child(
                    icon(&icons::TREE_CHEVRON, 16.0)
                        .color(hex(MUTED))
                        .rotate(if open {
                            0.0
                        } else {
                            -std::f32::consts::FRAC_PI_2
                        }),
                )
                .child(icon(glyph, 16.0).color(color))
                .child(text(name.to_owned()).font(k.ty.ui).color(hex(TEXT)))
                .child(
                    text(folder.to_owned())
                        .font(k.ty.small)
                        .color(hex(MUTED))
                        .truncate_head()
                        .shrink()
                        .grow(1.0),
                )
                .child(
                    text(hits.len().to_string())
                        .font(k.ty.small)
                        .color(hex(MUTED)),
                )
        }
        Row::Hit(f, h) => {
            let hit = &search.found.files[f].1[h];
            let again = find.clone();
            let one = one("Replace");
            let (shown, struck, new) = preview(hit);
            let mut line = text(shown)
                .font(k.ty.ui)
                .color(hex(if chosen { TEXT } else { MUTED }));
            line = if new.is_empty() && struck.is_none() {
                line.text_highlight(k.find_highlight(hit.mark.clone(), false))
            } else {
                let tint =
                    |range, color| TextHighlight::new(range, hex(color).alpha(0.3)).radius(2.0);
                let old = hit.mark.clone();
                line.strike(old.start, old.end, Some(hex(DELETED)))
                    .text_highlights([tint(old, DELETED), tint(new, ADDED)])
            };
            base.pl(34.0)
                .label(format!("Line {}: {}", hit.line, hit.excerpt))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if let Some(i) = find(s) {
                        s.choose(i, false, tx);
                    }
                })
                .on_double_press(move |s: &mut State, tx: &mut Tx| {
                    if let Some(i) = again(s) {
                        s.choose(i, true, tx);
                    }
                })
                .child(line.truncate().shrink().grow(1.0))
                .children(one)
        }
    }
}

/// The field for the replacement.
fn with(s: &State, k: &Kit) -> El {
    TextInput::new(&s.search.with)
        .caret_blink(s.caret.blinks())
        .label("Replace with")
        .placeholder("Replace")
        .width(None)
        .on_edit(|s: &mut State| &mut s.search.with)
        .on_change(|s: &mut State, _: &mut Tx| {
            s.search.replaced = None;
            s.start_search();
        })
        .on_key_preview(|s: &mut State, ev, _| {
            let all = ev.key == Key::Enter && ev.mods.cmd;
            if all {
                s.ask_to_replace();
            }
            all
        })
        .build(k)
        .fill(hex(BG))
}

pub fn sidebar(s: &State, k: &Kit) -> El {
    let search = &s.search;
    let field = TextInput::new(&search.field.edit)
        .caret_blink(s.caret.blinks())
        .label("Search all files")
        .placeholder("Search")
        .width(None)
        .invalid(search.status.is_err())
        .trailing(toggles(
            &search.field,
            |s| &mut s.search.field,
            |s, _| s.start_search(),
        ))
        .on_edit(|s: &mut State| &mut s.search.field.edit)
        .on_change(|s: &mut State, _: &mut Tx| {
            s.search.at = None;
            s.search.replaced = None;
            s.start_search();
        })
        .on_key_preview(|s: &mut State, ev, tx| s.search_key(ev, tx))
        .build(k)
        .fill(hex(BG));
    let (status, color) = match &search.status {
        Ok(status) => (status, MUTED),
        Err(e) => (e, DELETED),
    };
    // What was just done matters more than what is left, until something else is searched for.
    let (status, color) = match &search.replaced {
        Some(done) if search.status.is_ok() && search.settled => (done.summary(), TEXT),
        _ => (status.clone(), color),
    };
    let undo = search.replaced.is_some().then(|| {
        let help = "Take the last replacing back";
        button("Undo", help, search.settled, k, |s, _| s.undo_replace())
    });
    let all = search.replacing.then(|| {
        let help = if search.found.more {
            "There are too many results: search for something narrower"
        } else {
            "Replace every result (\u{2318}\u{23ce})"
        };
        let any = search.settled && !search.found.more && !search.rows.is_empty();
        button("Replace All", help, any, k, |s, _| s.ask_to_replace())
    });
    let kit = k.clone();
    let rows = col()
        .key("rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            search.rows.len(),
            ROW_H,
            |s: &State, i| s.search.key(i).unwrap_or_default().into(),
            move |s: &State, i| result(s, i, &kit),
        );
    col()
        .key("search")
        .w_full()
        .h_full()
        .px(10.0)
        .fill(hex(PANEL))
        .child(
            row()
                .key("fields")
                .w_full()
                .gap(2.0)
                .child(expander(search.replacing, |s| {
                    s.search.replacing ^= true;
                    s.start_search();
                }))
                .child(
                    col()
                        .key("both")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .child(field)
                        .children(search.replacing.then(|| with(s, k))),
                ),
        )
        .child(
            row()
                .key("status")
                .w_full()
                .h(32.0)
                .px(2.0)
                .gap(6.0)
                .items_center()
                .child(
                    text(status)
                        .font(k.ty.small)
                        .color(hex(color))
                        .role("status")
                        .truncate()
                        .shrink()
                        .grow(1.0),
                )
                .children(undo)
                .children(all),
        )
        .child(
            col()
                .key("results")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .role("tree")
                .label("Results")
                .child(rows),
        )
}
