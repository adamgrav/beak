//! Editing a file inside its diff, and saving it to the working tree.
use std::collections::BTreeMap;
use std::path::PathBuf;

use repo::{SaveError, Snapshot};
use rune::{Cursor, El, Tx, icon, row, text};
use rune_kit::diff::{DiffEdit, DiffRowKind, Side};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::theme::{BG, MUTED, SEPARATOR, TEXT, hex};
use crate::{State, diff_options, icons};

/// What saving needs to know about the files on disk.
#[derive(Default)]
pub struct Edits {
    root: PathBuf,
    /// Why some files can't be edited, by path.
    locked: BTreeMap<String, &'static str>,
    /// Every file edited since it was loaded, by path.
    drafts: BTreeMap<String, Draft>,
    pub ask: Option<Ask>,
}

struct Draft {
    /// The text the file on disk is known to hold.
    disk: String,
    unsaved: bool,
}

/// A dialog waiting for an answer.
#[derive(Clone)]
pub enum Ask {
    Unsaved(Then),
    /// These files changed on disk after they were loaded.
    Changed(Vec<String>, Option<Then>),
    Notice(&'static str, String),
}

/// What to do once nothing is unsaved.
#[derive(Clone, Copy)]
pub enum Then {
    Reload,
    Quit,
}

impl Edits {
    pub fn is_unsaved(&self, path: &str) -> bool {
        self.drafts.get(path).is_some_and(|d| d.unsaved)
    }

    pub fn unsaved(&self) -> impl Iterator<Item = &str> {
        let unsaved = self.drafts.iter().filter(|(_, d)| d.unsaved);
        unsaved.map(|(path, _)| path.as_str())
    }

    pub fn loaded(&mut self, snapshot: &Snapshot) {
        self.root.clone_from(&snapshot.root);
        self.drafts.clear();
        let locked = snapshot.changes.iter();
        self.locked = locked
            .filter_map(|c| Some((c.path.clone(), c.locked?)))
            .collect();
    }

    pub fn opened(&mut self, path: &str, text: &str) {
        self.drafts.entry(path.to_owned()).or_insert_with(|| Draft {
            disk: text.to_owned(),
            unsaved: false,
        });
    }

    fn refuse(&mut self, path: &str) -> bool {
        let Some(why) = self.locked.get(path) else {
            return false;
        };
        let message = format!("{path} is read-only here because {why}.");
        self.ask = Some(Ask::Notice("Can\u{2019}t edit this file", message));
        true
    }
}

impl State {
    /// Starts editing `file` at `line` of its new side.
    pub fn edit(&mut self, file: usize, line: u32, tx: &mut Tx) {
        let Some(f) = self.diff.files().get(file) else {
            return;
        };
        if self.edits.refuse(f.path()) || !self.diff.can_edit(file) {
            return;
        }
        if let Some(text) = f.text(Side::New) {
            self.edits.opened(f.path(), text);
        }
        if self.diff.start_edit(file, line, diff_options()) {
            self.focus_editor(tx);
        }
    }

    pub fn focus_editor(&self, tx: &mut Tx) {
        if let Some(key) = self.diff.edit_key() {
            tx.focus_when_shown_in(key, "field", false);
        }
    }

    /// Starts editing `file` at its first line on screen, or stops if it is being edited.
    pub fn toggle_edit(&mut self, file: usize, tx: &mut Tx) {
        if self.diff.editing() == Some(file) {
            self.diff.stop_edit();
            return;
        }
        let shown = self.diff.visible_rows();
        let line = shown
            .filter_map(|i| self.diff.row_meta(i))
            .filter(|m| m.file == file && m.kind == DiffRowKind::Line)
            .find_map(|m| m.new_line);
        self.edit(file, line.unwrap_or(1), tx);
    }

    pub fn on_edit(&mut self, file: usize, event: DiffEdit, tx: &mut Tx) {
        let path = self.diff.files()[file].path().to_owned();
        match event {
            DiffEdit::Started => {
                if self.edits.refuse(&path) {
                    self.diff.cancel_edit();
                } else if let Some(text) = self.diff.edit_text() {
                    self.edits.opened(&path, &text);
                    self.focus_editor(tx);
                }
            }
            DiffEdit::Changed => {
                let text = self.diff.edit_text();
                if let (Some(draft), Some(text)) = (self.edits.drafts.get_mut(&path), text) {
                    draft.unsaved = text != draft.disk;
                }
                self.count();
            }
            // The text stays, marked as unsaved.
            DiffEdit::Escape => self.diff.stop_edit(),
            _ => {}
        }
    }

    fn text_of(&self, path: &str) -> Option<String> {
        let file = self.diff.file_index(path)?;
        if self.diff.editing() == Some(file) {
            self.diff.edit_text()
        } else {
            self.diff.files()[file].text(Side::New).map(str::to_owned)
        }
    }

    /// Saves every unsaved file, and those in `over` even if they changed on disk, then goes on
    /// with `then` if all of them were saved.
    pub fn save(&mut self, over: &[String], then: Option<Then>, tx: &mut Tx) {
        self.edits.ask = None;
        let paths: Vec<String> = self.edits.unsaved().map(str::to_owned).collect();
        let (mut changed, mut failed) = (Vec::new(), Vec::new());
        for path in paths {
            let Some(text) = self.text_of(&path) else {
                failed.push(format!("{path}: its text is no longer loaded"));
                continue;
            };
            let Some(draft) = self.edits.drafts.get_mut(&path) else {
                continue;
            };
            let expected = (!over.contains(&path)).then_some(draft.disk.as_str());
            match repo::save(&self.edits.root.join(&path), expected, &text) {
                Ok(()) => {
                    draft.disk = text;
                    draft.unsaved = false;
                }
                Err(SaveError::Changed) => changed.push(path),
                Err(SaveError::Io(e)) => failed.push(format!("{path}: {e}")),
            }
        }
        if !failed.is_empty() {
            let title = "Couldn\u{2019}t save";
            self.edits.ask = Some(Ask::Notice(title, failed.join("\n")));
        } else if !changed.is_empty() {
            self.edits.ask = Some(Ask::Changed(changed, then));
        } else if let Some(then) = then {
            self.go_on(then, tx);
        }
    }

    /// Does `then` now, or asks first when that would lose unsaved text.
    pub fn leave(&mut self, then: Then, tx: &mut Tx) {
        if self.edits.unsaved().next().is_some() {
            self.edits.ask = Some(Ask::Unsaved(then));
        } else {
            self.go_on(then, tx);
        }
    }

    fn go_on(&mut self, then: Then, tx: &mut Tx) {
        self.edits.ask = None;
        match then {
            Then::Reload => {
                self.reload();
                self.focus_editor(tx);
            }
            Then::Quit => tx.quit(),
        }
    }
}

/// The unsaved mark, Save and Edit buttons of a file's header.
pub fn controls(s: &State, file: usize, k: &Kit) -> Vec<El> {
    let path = s.diff.files()[file].path();
    let button = |key: &'static str, label: String| {
        row()
            .key(key)
            .h(24.0)
            .center()
            .radius(5.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(label)
    };
    let mut out = Vec::new();
    if s.edits.is_unsaved(path) {
        out.push(
            button("save", format!("Save {path}"))
                .px(8.0)
                .gap(6.0)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.save(&[], None, tx);
                    s.focus_editor(tx);
                })
                .child(dot())
                .child(text("Save").font(k.ty.ui).color(hex(TEXT))),
        );
    }
    if s.diff.can_edit(file) {
        let on = s.diff.editing() == Some(file);
        let label = if on { "Stop editing" } else { "Edit" };
        let pencil = button("edit", format!("{label} {path}"))
            .w(24.0)
            .on_press(move |s: &mut State, tx: &mut Tx| s.toggle_edit(file, tx))
            .child(icon(&icons::PENCIL, 16.0).color(hex(if on { TEXT } else { MUTED })));
        out.push(if on {
            pencil.fill(hex(SEPARATOR))
        } else {
            pencil
        });
    }
    out
}

/// Marks a file with unsaved text.
pub fn dot() -> El {
    row().w(6.0).h(6.0).radius(3.0).fill(hex(TEXT))
}

/// The open question, if any.
pub fn dialog(s: &State, k: &Kit) -> Vec<El> {
    let mut layer = Vec::new();
    let Some(ask) = &s.edits.ask else {
        return layer;
    };
    let close = |s: &mut State, tx: &mut Tx| {
        s.edits.ask = None;
        s.focus_editor(tx);
    };
    let button = |label: &str, variant| Button::new(label).variant(variant);
    let list = |paths: &[String]| paths.join("\n");
    let buttons = row().w_full().gap(8.0).justify_end();
    let (title, message, buttons) = match ask {
        Ask::Unsaved(then) => {
            let then = *then;
            let paths: Vec<String> = s.edits.unsaved().map(str::to_owned).collect();
            let doing = match then {
                Then::Reload => "Reloading",
                Then::Quit => "Quitting",
            };
            let message = format!("{doing} would lose your edits to:\n{}", list(&paths));
            let discard = button("Discard edits", ButtonVariant::Danger)
                .on_press(move |s: &mut State, tx: &mut Tx| s.go_on(then, tx));
            let save = button("Save", ButtonVariant::Submit)
                .on_press(move |s: &mut State, tx: &mut Tx| s.save(&[], Some(then), tx));
            let buttons = buttons
                .child(discard.build(k))
                .child(row().grow(1.0))
                .child(
                    button("Cancel", ButtonVariant::Neutral)
                        .on_press(close)
                        .build(k),
                )
                .child(save.build(k));
            ("Unsaved edits", message, buttons)
        }
        Ask::Changed(paths, then) => {
            let (over, then) = (paths.clone(), *then);
            let message = format!(
                "Something else changed these since they were loaded. Overwriting replaces that \
                 version with yours:\n{}",
                list(paths)
            );
            let overwrite = button("Overwrite", ButtonVariant::Danger)
                .on_press(move |s: &mut State, tx: &mut Tx| s.save(&over, then, tx));
            let buttons = buttons.child(overwrite.build(k)).child(
                button("Cancel", ButtonVariant::Submit)
                    .on_press(close)
                    .build(k),
            );
            ("Changed on disk", message, buttons)
        }
        Ask::Notice(title, message) => {
            let ok = button("OK", ButtonVariant::Submit).on_press(close);
            (*title, message.clone(), buttons.child(ok.build(k)))
        }
    };
    Dialog::alert("ask", title)
        .open(true)
        .fit()
        .on_close_tx(close)
        .child(
            row()
                .w_full()
                .padding(16.0)
                .child(text(message).font(k.ty.ui).color(hex(TEXT)).wrap().w_full()),
        )
        .footer(buttons)
        .footer_fill(hex(BG))
        .build(k, &mut layer);
    layer
}
