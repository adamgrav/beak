//! Notes on lines of the diff, to hand to whoever is to change them.
//!
//! They are kept for each repository, outside of it. A note follows its lines as the files change, and
//! says so when they are not there any more.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{Cursor, El, Key, ScrollSpec, TextEdit, Tx, col, icon, row, text};
use rune_kit::diff::{Annotation, DiffMode, DiffView, LineRange, LineRef, Side};
use rune_kit::{Button, ButtonVariant, Kit, TextArea};
use serde::{Deserialize, Serialize};

use crate::diff_tabs::View;
use crate::entries::after_move;
use crate::sidebar::{GAP, PADDING, ROW_H};
use crate::source::Shown;
use crate::source::Wish;
use crate::source::action;
use crate::theme::{MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{State, compare, icons, kept, lang, start};

/// How many lines around those of a note help to find them again.
const AROUND: usize = 3;
/// How many lines of code go along with a note.
const QUOTED: usize = 20;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Note {
    id: u64,
    path: String,
    /// Whether it is on lines that the change took away.
    old: bool,
    /// Whether it was put on what is staged.
    staged: bool,
    /// The commit it is on, and the subject of that, or none for what is not committed.
    commit: Option<(String, String)>,
    /// The first and last line, counted from 1.
    lines: (u32, u32),
    /// Those lines, and the ones around them.
    code: Vec<String>,
    before: Vec<String>,
    after: Vec<String>,
    text: String,
    copied: bool,
    /// The lines are no longer there as they were.
    outdated: bool,
}

impl Note {
    /// Where it is, for people to read.
    fn place(&self) -> String {
        match self.lines {
            (a, b) if a == b => format!("{}:{a}", self.path),
            (a, b) => format!("{}:{a}-{b}", self.path),
        }
    }

    /// Finds its lines in `text`, which is what the file holds now.
    fn find(&mut self, text: &str) {
        let all: Vec<&str> = text.lines().collect();
        let count = self.code.len();
        // How many of the lines around are as they were, going away from the note.
        let around = |at: usize| {
            let above = all[..at].iter().rev().zip(self.before.iter().rev());
            let below = all[at + count..].iter().zip(&self.after);
            above.take_while(|(a, b)| a == b).count() + below.take_while(|(a, b)| a == b).count()
        };
        let here = self.lines.0 as usize - 1;
        let starts = 0..(all.len() + 1).saturating_sub(count);
        let found: Vec<usize> = starts
            .filter(|at| all[*at..at + count].iter().eq(self.code.iter()))
            .collect();
        let best = found
            .iter()
            .copied()
            .max_by_key(|at| (around(*at), std::cmp::Reverse(at.abs_diff(here))));
        // A lone brace is everywhere, so without anything familiar around it is another one.
        let telling = self.code.iter().flat_map(|l| l.chars());
        let telling = found.len() == 1 && telling.filter(|c| c.is_alphanumeric()).count() > 3;
        let alone = self.before.is_empty() && self.after.is_empty();
        let best = best.filter(|at| telling || alone || around(*at) > 0);
        self.outdated = best.is_none();
        if let Some(at) = best {
            self.lines = (at as u32 + 1, (at + count) as u32);
            self.take_in(&all, at, count);
        }
    }

    fn take_in(&mut self, all: &[&str], at: usize, count: usize) {
        let own = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect();
        self.code = own(&all[at..at + count]);
        self.before = own(&all[at.saturating_sub(AROUND)..at]);
        self.after = own(&all[at + count..(at + count + AROUND).min(all.len())]);
    }
}

/// The note that is being written.
struct Draft {
    edit: TextEdit,
    /// Everything but its text. One that is there already is changed.
    note: Note,
}

/// A note that was being written, to go on with later.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Writing {
    note: Note,
    text: String,
}

#[derive(Default)]
pub struct Review {
    notes: Vec<Note>,
    draft: Option<Draft>,
}

/// Where something about the repository at `root` is kept, in `folder`.
pub fn file(folder: &str, root: &Path) -> Option<PathBuf> {
    // The same from one version to the next, which Rust's own hashes need not be.
    let bytes = root.as_os_str().as_encoded_bytes().iter();
    let hash = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(start::state_dir()?.join(format!("{folder}/{hash:016x}.json")))
}

/// Keeps `all` in `file`, or no file if there is nothing.
pub fn write<T: Serialize>(file: &Path, all: Option<T>) -> io::Result<()> {
    let Some(all) = all else {
        return match fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    kept::private(file.parent().expect("in a folder"))?;
    let new = file.with_extension("new");
    fs::write(&new, serde_json::to_vec(&all)?)?;
    fs::rename(new, file)
}

impl Review {
    /// Reads the notes on the repository at `root`. Says whether they are others than before.
    pub fn read(&mut self, root: &Path) -> bool {
        let Some(file) = file("notes", root) else {
            return false;
        };
        let notes = match fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        let Some(notes) = notes.filter(|n| *n != self.notes) else {
            return false;
        };
        self.notes = notes;
        true
    }

    pub fn writing(&self) -> Option<Writing> {
        let draft = self.draft.as_ref();
        draft.map(|d| Writing {
            note: d.note.clone(),
            text: d.edit.text.clone(),
        })
    }

    pub fn go_on(&mut self, with: Option<Writing>) {
        self.draft = with.map(|w| Draft {
            edit: TextEdit::new(w.text),
            note: w.note,
        });
    }

    /// Those to copy: what was not copied yet, or else all.
    fn to_copy(&self) -> Vec<&Note> {
        let new: Vec<_> = self.notes.iter().filter(|n| !n.copied).collect();
        if new.is_empty() {
            self.notes.iter().collect()
        } else {
            new
        }
    }
}

/// The notes as one message.
fn message(notes: &[&Note], title: &str) -> String {
    let mut out = format!("Review notes on the changes in {title}:\n");
    for (i, n) in notes.iter().enumerate() {
        out += &format!("\n{}. {}", i + 1, n.place());
        let several = n.code.len() > 1;
        if n.old {
            out += if several {
                " (removed lines, numbered as before the change)"
            } else {
                " (a removed line, numbered as before the change)"
            };
        }
        if let Some(branch) = n.commit.as_ref().and_then(|c| compare::branch_of(&c.0)) {
            out += &format!(" when compared with {branch}");
        } else if let Some((id, subject)) = &n.commit {
            let id = &id[..10.min(id.len())];
            out += &format!(" in commit {id}, \u{201c}{subject}\u{201d}");
        }
        if n.outdated {
            out += " (the code has changed since, and was then:)";
        }
        // A fence has to be longer than any in the code.
        let ticks = |l: &String| l.trim_start().chars().take_while(|c| *c == '`').count();
        let longest = n.code.iter().map(ticks).max().unwrap_or(0);
        let fence = "`".repeat((longest + 1).max(3));
        let lang = lang::of(&n.path, "").unwrap_or_default();
        out += &format!("\n\n{fence}{lang}\n");
        for line in n.code.iter().take(QUOTED) {
            out += line;
            out.push('\n');
        }
        if n.code.len() > QUOTED {
            out += &format!("\u{2026} {} more lines\n", n.code.len() - QUOTED);
        }
        out += &format!("{fence}\n\n{}\n", n.text.trim());
    }
    out
}

impl State {
    /// Keeps the notes as they are now, and shows them under their lines.
    fn notes_changed(&mut self) {
        self.show_notes();
        let notes = &self.review.notes;
        if let Some(file) = file("notes", &self.edits.root)
            && let Err(e) = write(&file, (!notes.is_empty()).then_some(notes))
        {
            self.notice("Couldn\u{2019}t keep the notes", e.to_string());
        }
    }

    /// Takes in what another window did to the notes.
    pub fn read_notes(&mut self) {
        if !self.edits.git {
            return;
        }
        if self.review.read(&self.edits.root) {
            self.show_notes();
        }
        self.reviewed.read(&self.edits.root);
        self.fold_reviewed();
    }

    /// The file of the diff that `note` is on, if it is there.
    fn file_of(&self, note: &Note) -> Option<usize> {
        let commit = self.viewed_commit();
        let here = match &note.commit {
            // The new side of a comparison is the file as it is.
            None => commit.is_none_or(|c| c.against.is_some() && !note.old),
            Some((id, _)) => commit.is_some_and(|c| c.about.id == *id),
        };
        if !here {
            return None;
        }
        let is = |staged: Option<bool>| {
            let mut shown = self.shown.iter();
            shown.position(|(_, s, path)| *path == note.path && staged.is_none_or(|w| w == *s))
        };
        // Staging a file takes its notes along.
        is(Some(note.staged)).or_else(|| is(None))
    }

    /// Finds the lines of the notes in the files as they are now.
    pub fn find_notes(&mut self) {
        if !self.edits.git {
            return;
        }
        // Another window on this repository may have changed them.
        self.review.read(&self.edits.root);
        let mut notes = std::mem::take(&mut self.review.notes);
        let before = notes.clone();
        for n in notes.iter_mut().filter(|n| n.commit.is_none()) {
            self.find_note(n);
        }
        self.review.notes = notes;
        if let Some(mut draft) = self.review.draft.take() {
            if draft.note.commit.is_none() {
                self.find_note(&mut draft.note);
            }
            let shown = self.file_of(&draft.note).is_some();
            self.review.draft = Some(draft);
            if !shown {
                // There is no place to go on writing it.
                self.keep_note();
                return;
            }
        }
        if self.review.notes == before {
            self.show_notes();
        } else {
            self.notes_changed();
        }
    }

    fn find_note(&self, n: &mut Note) {
        let changes = &self.snapshot.changes;
        let is = |staged: Option<bool>| {
            let mut changes = changes.iter();
            changes.find(|c| c.path == n.path && staged.is_none_or(|w| w == c.staged))
        };
        // Staging a file takes its notes along.
        if let Some(c) = is(Some(n.staged)).or_else(|| is(None)) {
            n.staged = c.staged;
            let draft = self.edits.draft(&c.path);
            let draft = draft.filter(|_| !c.staged && c.locked.is_none());
            n.find(if n.old {
                &c.old
            } else {
                draft.unwrap_or(&c.new)
            });
        } else if n.old {
            n.outdated = true;
        } else {
            // It has no change any more, but may still be there.
            match repo::read(&self.edits.root.join(&n.path)) {
                Ok((text, _)) => n.find(&text),
                Err(_) => n.outdated = true,
            }
        }
    }

    /// Puts the notes under their lines in the diff.
    fn show_notes(&mut self) {
        let draft = self.review.draft.as_ref();
        let notes = self.review.notes.iter();
        let notes = notes.filter(|n| draft.is_none_or(|d| d.note.id != n.id));
        let place = |n: &Note, id: String| {
            let file = self.file_of(n)?;
            let side = if n.old { Side::Old } else { Side::New };
            Some(Annotation::new(file, LineRef::new(side, n.lines.1), id))
        };
        let mut all: Vec<_> = notes.filter_map(|n| place(n, n.id.to_string())).collect();
        all.extend(draft.and_then(|d| place(&d.note, DRAFT.to_owned())));
        if self.diff.annotations() != all {
            self.diff.set_annotations(all);
        }
    }

    /// Starts a note on `range` of the diff.
    pub fn write_note(&mut self, range: LineRange) {
        // What was typed is not to be lost.
        self.keep_note();
        let Some((_, staged, path)) = self.shown.get(range.file).cloned() else {
            return;
        };
        // A range may go from one side to the other: the side that it ends on counts.
        let side = range.end.side;
        let start = if range.start.side == side {
            range.start.line
        } else {
            range.end.line
        };
        let lines = (start.min(range.end.line), start.max(range.end.line));
        let commit = self.viewed_commit();
        let commit = commit.filter(|c| c.against.is_none() || side == Side::Old);
        let commit = commit.map(|c| (c.about.id.clone(), c.about.subject.clone()));
        let mut note = Note {
            id: kept::now(),
            path,
            old: side == Side::Old,
            staged,
            commit,
            lines,
            ..Note::default()
        };
        let Some(text) = self.diff.files()[range.file].text(side) else {
            return;
        };
        let all: Vec<&str> = text.lines().collect();
        let (from, to) = (lines.0 as usize - 1, lines.1 as usize);
        if from >= to || to > all.len() {
            return;
        }
        note.take_in(&all, from, to - from);
        self.draft_note(note);
    }

    fn draft_note(&mut self, note: Note) {
        let mut edit = TextEdit::new(note.text.as_str());
        edit.focused = true;
        edit.set_caret(note.text.len());
        self.review.draft = Some(Draft { edit, note });
        self.show_notes();
    }

    fn change_note(&mut self, id: u64) {
        self.keep_note();
        let note = self.review.notes.iter().find(|n| n.id == id).cloned();
        if let Some(note) = note {
            self.draft_note(note);
        }
    }

    /// Makes a note of what is being written, if there is anything.
    pub fn keep_note(&mut self) {
        let Some(d) = self.review.draft.take() else {
            return;
        };
        self.review.read(&self.edits.root);
        let text = d.edit.text.trim().to_owned();
        let notes = &mut self.review.notes;
        if let Some(n) = notes.iter_mut().find(|n| n.id == d.note.id) {
            if !text.is_empty() && n.text != text {
                n.text = text;
                n.copied = false;
            }
        } else if !text.is_empty() {
            notes.push(Note { text, ..d.note });
            notes.sort_by(|a, b| (&a.path, a.lines).cmp(&(&b.path, b.lines)));
        }
        self.notes_changed();
    }

    fn drop_draft(&mut self) {
        self.review.draft = None;
        self.show_notes();
    }

    fn drop_notes(&mut self, which: impl Fn(&Note) -> bool) {
        self.review.read(&self.edits.root);
        self.review.notes.retain(|n| !which(n));
        self.notes_changed();
    }

    /// Has the notes on what was `old` go by its new name.
    pub fn move_notes(&mut self, old: &str, new: &str) {
        self.review.read(&self.edits.root);
        for n in self.review.notes.iter_mut().filter(|n| n.commit.is_none()) {
            if let Some(path) = after_move(&n.path, old, new) {
                n.path = path;
            }
        }
        if !self.review.notes.is_empty() {
            self.notes_changed();
        }
    }

    /// Copies the notes that were not copied yet as one message, or else all of them.
    pub fn copy_notes(&mut self, tx: &mut Tx) {
        self.keep_note();
        self.review.read(&self.edits.root);
        let notes = self.review.to_copy();
        if notes.is_empty() {
            return;
        }
        tx.copy(message(&notes, &self.title));
        self.review.notes.iter_mut().for_each(|n| n.copied = true);
        self.notes_changed();
    }

    /// Puts a note on a line of the new side.
    #[cfg(test)]
    pub fn note_for_test(&mut self, file: usize, line: u32, text: &str) {
        let at = LineRef::new(Side::New, line);
        self.write_note(LineRange {
            file,
            start: at,
            end: at,
        });
        self.review.draft.as_mut().unwrap().edit = TextEdit::new(text);
        self.keep_note();
    }

    /// Hands the notes that copying would copy to the program in a terminal, as if they were pasted
    /// there.
    pub fn send_notes(&mut self, tx: &mut Tx) {
        self.keep_note();
        self.review.read(&self.edits.root);
        let notes = self.review.to_copy();
        if notes.is_empty() {
            return;
        }
        let message = message(&notes, &self.title);
        if self.hand_to_program(&message, tx) {
            self.review.notes.iter_mut().for_each(|n| n.copied = true);
            self.notes_changed();
        } else {
            self.notice(
                "Nothing to send the notes to",
                "Start a coding agent in the terminal first. A shell would take the notes for \
                 commands."
                    .to_owned(),
            );
        }
    }

    /// Goes to the lines of a note.
    fn go_to_note(&mut self, id: u64, tx: &mut Tx) {
        let Some(n) = self.review.notes.iter().find(|n| n.id == id).cloned() else {
            return;
        };
        let side = if n.old { Side::Old } else { Side::New };
        let line = LineRef::new(side, n.lines.0);
        if self.front_diff().is_none() || self.file_of(&n).is_none() {
            let mut changes = self.snapshot.changes.iter();
            let change = changes.find(|c| c.path == n.path && c.staged == n.staged);
            let shown = self.comparison.clone();
            let compared = shown.filter(|c| c.changes.iter().any(|c| c.path == n.path));
            let is_old = |c: &Rc<Shown>| n.commit.as_ref().is_some_and(|n| n.0 == c.about.id);
            if let Some((id, _)) = n
                .commit
                .as_ref()
                .filter(|c| compare::branch_of(&c.0).is_some())
            {
                let branch = compare::branch_of(id).unwrap_or_default();
                match compared.filter(is_old) {
                    Some(shown) => {
                        let file = Some((false, n.path.clone()));
                        let commit = Some(shown);
                        self.open_diff(View { commit, file }, false, tx);
                    }
                    None => {
                        let message = format!("Compare with {branch} to see the removed lines.");
                        self.notice("Not shown now", message);
                        return;
                    }
                }
            } else if let Some((commit, _)) = &n.commit {
                self.ask_for_commit(commit, Wish::File(n.path.clone(), Some(line)));
            } else if let Some(c) = change {
                let view = View::of(None, c);
                self.open_diff(view, false, tx);
            } else if self.paths.contains(&n.path) {
                self.open(&n.path, Some(n.lines.0), true, tx);
            }
        }
        if let Some(file) = self.file_of(&n) {
            if self.is_page(file) {
                self.show_pages(false);
            }
            self.fold(file, false);
            if self.one_file() {
                self.go_to_line(line, tx);
            } else {
                self.diff.scroll_to_line(file, line, tx);
            }
        }
    }
}

const DRAFT: &str = "draft";

/// A note under its lines, or the field to write one in.
pub fn under(s: &State, a: &Annotation, k: &Kit) -> El {
    let inside = match &s.review.draft {
        Some(d) if a.id == DRAFT => composer(d, s.caret.blinks(), k),
        _ => {
            let mut notes = s.review.notes.iter();
            match notes.find(|n| a.id == n.id.to_string()) {
                Some(n) => card(n, k),
                None => return row(),
            }
        }
    };
    let card = col()
        .key("note")
        .w_full()
        .max_w(640.0)
        .padding(10.0)
        .gap(8.0)
        .radius(8.0)
        .fill(hex(PANEL))
        .border(1.0, hex(SEPARATOR))
        // The line would be edited.
        .on_double_press(|_: &mut State, _: &mut Tx| {})
        .children(inside);
    let line = row().w_full().px(16.0).py(8.0).child(card);
    // Two sides scroll within themselves, so what is on one is already as wide as that.
    if s.diff.mode() == DiffMode::Split && s.diff.single_column(a.file).is_none() {
        line
    } else {
        DiffView::<State>::sticky_annotation(&s.diff, line)
    }
}

fn composer(d: &Draft, blinks: bool, k: &Kit) -> Vec<El> {
    let there = !d.note.text.is_empty();
    let area = TextArea::new(&d.edit)
        .caret_blink(blinks)
        .label("Note")
        .placeholder("What should change here?")
        .width(None)
        .auto_grow(2, 12)
        .on_edit_opt(|s: &mut State| s.review.draft.as_mut().map(|d| &mut d.edit))
        .on_key_preview(|s: &mut State, ev, _| match ev.key {
            Key::Enter if ev.mods.cmd => {
                s.keep_note();
                true
            }
            Key::Escape => {
                // Only a button throws away what was typed.
                let same = |d: &Draft| d.edit.text.trim() == d.note.text;
                if s.review.draft.as_ref().is_some_and(same) {
                    s.drop_draft();
                }
                true
            }
            _ => false,
        })
        .build(k);
    let cancel = Button::new("Cancel")
        .variant(ButtonVariant::Neutral)
        .on_press(|s: &mut State, _: &mut Tx| s.drop_draft());
    let keep = Button::new(if there { "Save Note" } else { "Add Note" })
        .variant(ButtonVariant::Submit)
        .on_press(|s: &mut State, _: &mut Tx| s.keep_note());
    let buttons = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text("\u{2318}\u{21a9} to add")
                .font(k.ty.small)
                .color(hex(MUTED)),
        )
        .child(row().grow(1.0))
        .child(cancel.build(k))
        .child(keep.build(k));
    vec![area, buttons]
}

fn chip(label: &'static str, color: &str, k: &Kit) -> El {
    row()
        .h(16.0)
        .px(5.0)
        .items_center()
        .shrink_by(0.0)
        .radius(4.0)
        .fill(hex(color).alpha(0.2))
        .child(text(label).font(k.ty.small).color(hex(color)))
}

fn chips(n: &Note, k: &Kit) -> Vec<El> {
    let outdated = n.outdated.then(|| chip("Outdated", "#ffca00", k));
    let copied = n.copied.then(|| chip("Passed on", MUTED, k));
    outdated.into_iter().chain(copied).collect()
}

fn card(n: &Note, k: &Kit) -> Vec<El> {
    let id = n.id;
    let lines = match n.lines {
        (a, b) if a == b => format!("Line {a}"),
        (a, b) => format!("Lines {a}\u{2013}{b}"),
    };
    let head = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(text(lines).font(k.ty.small).color(hex(MUTED)))
        .children(chips(n, k))
        .child(row().grow(1.0))
        .child(action("Edit Note".to_owned(), &icons::PENCIL, move |s| {
            s.change_note(id);
        }))
        .child(action("Remove Note".to_owned(), &icons::CLOSE, move |s| {
            s.drop_notes(|n| n.id == id);
        }));
    let words = text(n.text.clone())
        .font(k.ty.ui)
        .color(hex(TEXT))
        .wrap()
        .w_full()
        .selectable(true);
    vec![head, words]
}

/// All notes, for the sidebar.
pub fn list(s: &State, k: &Kit) -> Option<El> {
    let notes = &s.review.notes;
    if notes.is_empty() {
        return None;
    }
    let new = notes.iter().filter(|n| !n.copied).count();
    let label = |does: &str| match new {
        0 => format!("{does} Again"),
        1 => format!("{does} 1 Note"),
        n => format!("{does} {n} Notes"),
    };
    let button = |key: &'static str, label: String, first: bool| {
        row()
            .key(key)
            .h(22.0)
            .px(8.0)
            .items_center()
            .shrink_by(0.0)
            .radius(5.0)
            .fill(hex(if first { "#0a84d6" } else { "#242424" }))
            .cursor(Cursor::Pointer)
            .role("button")
            .label(label.clone())
            .child(text(label).font(k.ty.small).color(hex(TEXT)))
    };
    let sends = s.terminals.any();
    let send = sends.then(|| {
        button("send-notes", label("Send"), new > 0)
            .help("Send to the program in the terminal")
            .on_press(State::send_notes)
    });
    let does = if sends {
        "Copy".to_owned()
    } else {
        label("Copy")
    };
    let copy = button("copy-notes", does, new > 0 && !sends).on_press(State::copy_notes);
    let copied = notes.iter().any(|n| n.copied).then(|| {
        action("Remove Notes Passed On".to_owned(), &icons::CLOSE, |s| {
            s.drop_notes(|n| n.copied);
        })
    });
    let title = row()
        .key("title")
        .w_full()
        .h(ROW_H + 4.0)
        .px(PADDING)
        .gap(GAP)
        .items_center()
        .shrink_by(0.0)
        .child(text("Notes").font(k.ty.ui).color(hex(TEXT)))
        .child(row().grow(1.0))
        .children(send)
        .child(copy)
        .children(copied);
    let rows = notes.iter().map(|n| {
        let id = n.id;
        let name = n.place();
        let name = name.rsplit('/').next().unwrap_or_default().to_owned();
        let first = n.text.lines().next().unwrap_or_default().to_owned();
        let color = if n.outdated {
            "#ffca00"
        } else if n.copied {
            MUTED
        } else {
            MODIFIED
        };
        row()
            .key(format!("note-{id}"))
            .w_full()
            .h(ROW_H)
            .px(PADDING)
            .gap(6.0)
            .items_center()
            .shrink_by(0.0)
            .radius(5.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(format!("{}: {}", n.place(), n.text))
            .help(n.text.clone())
            .on_press(move |s: &mut State, tx: &mut Tx| s.go_to_note(id, tx))
            .child(icon(&icons::NOTE, 14.0).color(hex(color)))
            .child(
                text(first)
                    .font(k.ty.ui)
                    .color(hex(if n.copied { MUTED } else { TEXT }))
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink(),
            )
            .child(text(name).font(k.ty.small).color(hex(MUTED)).shrink_by(0.0))
    });
    let rows = col()
        .key("rows")
        .w_full()
        .max_h(ROW_H * 6.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .children(rows);
    Some(
        col()
            .key("notes")
            .w_full()
            .shrink_by(0.0)
            .pb(4.0)
            .child(row().w_full().h(1.0).fill(hex(SEPARATOR)))
            .child(title)
            .child(rows),
    )
}

/// Whether notes can be put on the diff.
pub fn can_note(s: &State) -> bool {
    s.front_diff().is_some() && s.edits.git
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(text: &str, line: usize, count: usize) -> Note {
        let mut n = Note {
            path: "src/a.rs".to_owned(),
            lines: (line as u32, (line + count - 1) as u32),
            text: "Rename it".to_owned(),
            ..Note::default()
        };
        let all: Vec<&str> = text.lines().collect();
        n.take_in(&all, line - 1, count);
        n
    }

    const CODE: &str = "fn a() {\n    one();\n}\n\nfn b() {\n    two();\n}\n";

    #[test]
    fn follows_its_lines() {
        let mut n = on(CODE, 6, 1);
        n.find(&format!("// new\n\n{CODE}"));
        assert_eq!((n.lines, n.outdated), ((8, 8), false));
        n.find(&CODE.replace("two", "three"));
        assert!(n.outdated);
        // It is back.
        n.find(CODE);
        assert_eq!((n.lines, n.outdated), ((6, 6), false));
    }

    #[test]
    fn takes_no_brace_for_another() {
        let mut n = on(CODE, 7, 1);
        n.find(&format!("fn c() {{\n    x();\n}}\n\n{CODE}"));
        assert_eq!((n.lines, n.outdated), ((11, 11), false));
        n.find("mod x {\n    y();\n}\nend\n");
        assert!(n.outdated);
        let mut n = on("a\n", 1, 1);
        n.find("");
        assert!(n.outdated);
    }

    #[test]
    fn makes_one_message() {
        let mut a = on(CODE, 5, 2);
        a.outdated = true;
        let mut b = on("```\nx\n", 1, 1);
        (b.path, b.old) = ("b.md".to_owned(), true);
        b.commit = Some(("0123456789abcdef".to_owned(), "Fix".to_owned()));
        let got = message(&[&a, &b], "beak");
        assert_eq!(
            got,
            "Review notes on the changes in beak:\n\n\
             1. src/a.rs:5-6 (the code has changed since, and was then:)\n\n\
             ```rust\nfn b() {\n    two();\n```\n\nRename it\n\n\
             2. b.md:1 (a removed line, numbered as before the change) in commit 0123456789, \
             \u{201c}Fix\u{201d}\n\n````markdown\n```\n````\n\nRename it\n"
        );
    }

    #[test]
    fn keeps_notes_and_forgets_them() {
        let dir = std::env::temp_dir().join(format!("beak-notes-{}", std::process::id()));
        let file = dir.join("notes/x.json");
        let notes = vec![on(CODE, 2, 1)];
        write(&file, Some(&notes)).unwrap();
        let read: Vec<Note> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(read, notes);
        write(&file, None::<&[Note]>).unwrap();
        write(&file, None::<&[Note]>).unwrap();
        assert!(!file.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
