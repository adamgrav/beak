//! What has been edited, in a diff or in a whole file, and saving it to the working tree.
use std::collections::BTreeMap;
use std::path::PathBuf;

use repo::{SaveError, Snapshot};
use rune::{Cursor, El, Icon, Tx, col, icon, row, text};
use rune_kit::diff::{DiffEdit, DiffRowKind, FileStatus, Side};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::entries;
use crate::files::{is_untitled, shown};
use crate::replace::{Replace, amount};
use crate::theme::{BG, MODIFIED, MUTED, SEPARATOR, TEXT, hex};
use crate::update::{self, Phase};
use crate::work::{Op, diff_options};
use crate::{Screen, State, icons};

/// The text of every file that was opened for editing, wherever it is edited.
#[derive(Default)]
pub struct Edits {
    pub root: PathBuf,
    /// Whether `root` is a Git repository. It is empty while no folder is open.
    pub git: bool,
    drafts: BTreeMap<String, Draft>,
    pub ask: Option<Ask>,
}

struct Draft {
    /// The text the file on disk is known to hold.
    disk: String,
    /// The text that is not saved yet.
    unsaved: Option<String>,
}

/// A dialog waiting for an answer.
#[derive(Clone)]
pub enum Ask {
    /// Going on would lose the edits to these files.
    Unsaved(Vec<String>, Then),
    /// These files changed on disk after they were loaded.
    Changed(Vec<String>, Then),
    /// This would throw away changes for good.
    Discard(Op),
    Replace(Replace),
    Notice(&'static str, String),
    /// How far updating has come.
    Update,
}

/// What to do once a question is settled.
#[derive(Clone)]
pub enum Then {
    Stay,
    /// Close these tabs.
    Close(Vec<String>),
    CloseWindow,
    Quit,
    /// Open this folder in place of the one that is.
    Folder(PathBuf),
    Run(Op),
}

impl Edits {
    pub fn has_folder(&self) -> bool {
        !self.root.as_os_str().is_empty()
    }

    pub fn forget(&mut self, path: &str) {
        self.drafts.remove(path);
    }

    /// Follows a file or folder that is called `new` now.
    pub fn moved(&mut self, old: &str, new: &str) {
        let drafts = std::mem::take(&mut self.drafts);
        let drafts = drafts.into_iter();
        self.drafts = drafts
            .map(|(p, d)| (entries::after_move(&p, old, new).unwrap_or(p), d))
            .collect();
    }

    /// The unsaved text of the file at `path`.
    pub fn draft(&self, path: &str) -> Option<&str> {
        self.drafts.get(path)?.unsaved.as_deref()
    }

    pub fn is_unsaved(&self, path: &str) -> bool {
        self.draft(path).is_some()
    }

    pub fn unsaved(&self) -> impl Iterator<Item = &str> {
        let unsaved = self.drafts.iter().filter(|(_, d)| d.unsaved.is_some());
        unsaved.map(|(path, _)| path.as_str())
    }

    /// Each file with unsaved text: its path, the text on disk that it goes back to, and its own.
    pub fn drafts(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        let drafts = self.drafts.iter();
        drafts.filter_map(|(path, d)| Some((&**path, &*d.disk, d.unsaved.as_deref()?)))
    }

    /// The text that the file at `path` is known to hold on disk.
    pub fn disk(&self, path: &str) -> Option<&str> {
        self.drafts.get(path).map(|d| &*d.disk)
    }

    /// The text a file has here, saved or not.
    pub fn text(&self, path: &str) -> Option<&str> {
        let draft = self.drafts.get(path)?;
        Some(draft.unsaved.as_ref().unwrap_or(&draft.disk))
    }

    /// Takes in the files as they are on disk now, keeping what is unsaved.
    pub fn loaded(&mut self, snapshot: &Snapshot) {
        for c in snapshot.changes.iter().filter(|c| !c.staged) {
            // Something else wrote the same text.
            if let Some(d) = self.drafts.get_mut(&c.path)
                && d.unsaved.as_ref() == Some(&c.new)
            {
                d.disk = d.unsaved.take().unwrap_or_default();
            }
        }
        self.drafts.retain(|_, d| d.unsaved.is_some());
    }

    /// Notes the text on disk of a file about to be edited.
    pub fn opened(&mut self, path: &str, text: &str) {
        if !self.is_unsaved(path) {
            let draft = Draft {
                disk: text.to_owned(),
                unsaved: None,
            };
            self.drafts.insert(path.to_owned(), draft);
        }
    }

    pub fn changed(&mut self, path: &str, text: String) {
        if let Some(draft) = self.drafts.get_mut(path) {
            draft.unsaved = (text != draft.disk).then_some(text);
        }
    }

    pub fn refuse(&mut self, path: &str, why: &str) {
        let message = format!("{path} is read-only here because {why}.");
        self.ask = Some(Ask::Notice("Can\u{2019}t edit this file", message));
    }
}

impl State {
    /// Starts editing `file` of the diff at `line` of its new side.
    pub fn edit(&mut self, file: usize, line: u32, tx: &mut Tx) {
        let Some(f) = self.diff.files().get(file) else {
            return;
        };
        if !self.is_live(file) || self.is_page(file) {
            // What is staged or committed stays as it is, and so does a page: this goes to the file instead.
            let path = f.path().to_owned();
            if self.paths.contains(&path) {
                self.open(&path, Some(line), true, tx);
            }
            return;
        }
        if let Some(why) = self.snapshot.changes[file].locked {
            self.edits.refuse(f.path(), why);
            return;
        }
        if !self.diff.can_edit(file) || self.go_elsewhere(f.path(), Some(line)) {
            return;
        }
        if let Some(text) = f.text(Side::New) {
            self.edits.opened(f.path(), text);
        }
        if self.diff.start_edit(file, line, diff_options()) {
            self.focus_editor(tx);
        }
    }

    pub fn focus_editor(&mut self, tx: &mut Tx) {
        match self.screen {
            Screen::Files | Screen::Search => self.buffers.focus(),
            Screen::Changes => {
                if let Some(key) = self.diff.edit_key() {
                    tx.focus_when_shown_in(key, "field", false);
                }
            }
        }
    }

    /// The first line of `file`'s new side on screen.
    pub fn line_on_screen(&self, file: usize) -> u32 {
        let shown = self.diff.visible_rows();
        shown
            .filter_map(|i| self.diff.row_meta(i))
            .filter(|m| m.file == file && m.kind == DiffRowKind::Line)
            .find_map(|m| m.new_line)
            .unwrap_or(1)
    }

    /// Starts editing `file` at its first line on screen, or stops if it is being edited.
    pub fn toggle_edit(&mut self, file: usize, tx: &mut Tx) {
        if self.diff.editing() == Some(file) {
            self.diff.stop_edit();
        } else {
            self.edit(file, self.line_on_screen(file), tx);
        }
    }

    pub fn on_edit(&mut self, file: usize, event: DiffEdit, tx: &mut Tx) {
        let path = self.diff.files()[file].path().to_owned();
        match event {
            DiffEdit::Started => {
                if !self.is_live(file) || self.go_elsewhere(&path, None) {
                    self.diff.cancel_edit();
                } else if let Some(why) = self.snapshot.changes[file].locked {
                    self.edits.refuse(&path, why);
                    self.diff.cancel_edit();
                } else if let Some(text) = self.diff.edit_text() {
                    self.edits.opened(&path, &text);
                    self.focus_editor(tx);
                }
            }
            DiffEdit::Changed => {
                if let Some(text) = self.diff.edit_text() {
                    self.colors.edited(file, text.clone());
                    self.edits.changed(&path, text);
                }
                self.count();
            }
            // The text stays, marked as unsaved.
            DiffEdit::Escape => self.diff.stop_edit(),
            _ => {}
        }
    }

    /// Saves the file being edited, or every file when none is.
    pub fn save_current(&mut self, tx: &mut Tx) {
        let current = match self.screen {
            Screen::Files | Screen::Search => self.buffers.current().map(|b| b.path.clone()),
            Screen::Changes => {
                let file = self.diff.editing();
                file.map(|f| self.diff.files()[f].path().to_owned())
            }
        };
        match current {
            Some(path) if is_untitled(&path) => self.save_as(path, Vec::new(), Then::Stay, tx),
            Some(path) => self.save(vec![path], false, Then::Stay, tx),
            None => self.save_all(tx),
        }
    }

    pub fn save_all(&mut self, tx: &mut Tx) {
        let paths = self.edits.unsaved().map(str::to_owned).collect();
        self.save(paths, false, Then::Stay, tx);
    }

    /// Saves those of `paths` that are unsaved, then goes on with `then` if all of them were.
    /// With `over`, replaces files that changed on disk too.
    pub fn save(&mut self, paths: Vec<String>, over: bool, then: Then, tx: &mut Tx) {
        self.edits.ask = None;
        let (mut untitled, paths): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|p| is_untitled(p));
        untitled.retain(|p| self.edits.is_unsaved(p));
        let (mut changed, mut failed, mut saved) = (Vec::new(), Vec::new(), false);
        for path in paths {
            let Some(draft) = self.edits.drafts.get_mut(&path) else {
                continue;
            };
            let Some(text) = &draft.unsaved else {
                continue;
            };
            let expected = (!over).then_some(draft.disk.as_str());
            match repo::save(&self.edits.root.join(&path), expected, text) {
                Ok(()) => {
                    draft.disk.clone_from(text);
                    draft.unsaved = None;
                    saved = true;
                }
                Err(SaveError::Changed) => changed.push(path),
                Err(SaveError::Io(e)) => failed.push(format!("{path}: {e}")),
            }
        }
        if saved {
            self.after_save();
        }
        if !failed.is_empty() {
            let title = "Couldn\u{2019}t save";
            self.edits.ask = Some(Ask::Notice(title, failed.join("\n")));
        } else if !changed.is_empty() {
            // The others are still to be saved after these.
            changed.extend(untitled);
            self.edits.ask = Some(Ask::Changed(changed, then));
        } else if !untitled.is_empty() {
            let first = untitled.remove(0);
            self.save_as(first, untitled, then, tx);
        } else {
            self.go_on(then, tx);
        }
        if saved && self.edits.ask.is_none() {
            self.read_settings();
        }
    }

    /// Goes on with `then`, asking first if that would lose edits to any of `paths`.
    pub fn leave(&mut self, paths: Vec<String>, then: Then, tx: &mut Tx) {
        let paths: Vec<_> = paths
            .into_iter()
            .filter(|p| self.edits.is_unsaved(p))
            .collect();
        if paths.is_empty() {
            self.go_on(then, tx);
        } else {
            self.edits.ask = Some(Ask::Unsaved(paths, then));
        }
    }

    /// Asks about all unsaved text if there is more than in `paths`: tabs may have come from a small
    /// window since the first question.
    fn ask_again(&mut self, paths: &[String], then: &Then) -> bool {
        let unsaved: Vec<_> = self.edits.unsaved().map(str::to_owned).collect();
        let more = unsaved.iter().any(|p| !paths.contains(p));
        if more {
            self.edits.ask = Some(Ask::Unsaved(unsaved, then.clone()));
        }
        more
    }

    fn discard(&mut self, paths: &[String], then: Then, tx: &mut Tx) {
        let leaves = matches!(then, Then::Quit | Then::CloseWindow | Then::Folder(_));
        if leaves && self.ask_again(paths, &then) {
            return;
        }
        for path in paths {
            self.edits.drafts.remove(path);
        }
        if !leaves {
            self.refresh();
            if self.commit.is_none() {
                self.fill_diff();
            }
            self.reload();
        }
        self.go_on(then, tx);
    }

    fn go_on(&mut self, then: Then, tx: &mut Tx) {
        self.edits.ask = None;
        match then {
            Then::Stay => {}
            Then::Close(paths) => self.close_here(&paths, tx),
            Then::Quit | Then::CloseWindow | Then::Folder(_) => {
                if !self.ask_again(&[], &then) {
                    self.give_up(then, tx);
                }
            }
            Then::Run(op) => {
                if let Op::Discard { tracked, untracked } = &op {
                    for path in tracked.iter().chain(untracked) {
                        self.edits.drafts.remove(path);
                    }
                }
                self.run(op);
            }
        }
    }
}

fn button(key: &'static str, label: String) -> El {
    row()
        .key(key)
        .h(24.0)
        .center()
        .radius(5.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .label(label)
}

fn icon_button(key: &'static str, label: String, glyph: &'static Icon, on: bool) -> El {
    let button = button(key, label)
        .w(24.0)
        .child(icon(glyph, 16.0).color(hex(if on { TEXT } else { MUTED })));
    if on {
        button.fill(hex(SEPARATOR))
    } else {
        button
    }
}

/// The buttons of a file's header in the diff.
pub fn controls(s: &State, file: usize, k: &Kit) -> Vec<El> {
    let f = &s.diff.files()[file];
    let path = f.path();
    let mut out = Vec::new();
    if s.is_live(file) && s.edits.is_unsaved(path) {
        let (to_save, to_drop) = (path.to_owned(), path.to_owned());
        out.push(
            button("discard", format!("Discard edits to {path}"))
                .px(8.0)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.leave(vec![to_drop.clone()], Then::Stay, tx);
                })
                .child(text("Discard").font(k.ty.ui).color(hex(MUTED))),
        );
        out.push(
            button("save", format!("Save {path}"))
                .px(8.0)
                .gap(6.0)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.save(vec![to_save.clone()], false, Then::Stay, tx);
                    s.focus_editor(tx);
                })
                .child(dot())
                .child(text("Save").font(k.ty.ui).color(hex(TEXT))),
        );
    }
    if f.status != FileStatus::Deleted && s.paths.binary_search_by(|p| (**p).cmp(path)).is_ok() {
        let target = path.to_owned();
        out.push(
            icon_button("open", format!("Open {path}"), &icons::OPEN, false).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    let line = s.line_on_screen(file);
                    s.open(&target, Some(line), true, tx);
                },
            ),
        );
    }
    if s.is_live(file) && s.diff.can_edit(file) && !s.is_page(file) {
        let on = s.diff.editing() == Some(file);
        let label = if on { "Stop editing" } else { "Edit" };
        out.push(
            icon_button("edit", format!("{label} {path}"), &icons::PENCIL, on)
                .on_press(move |s: &mut State, tx: &mut Tx| s.toggle_edit(file, tx)),
        );
    }
    out
}

/// Marks a file with unsaved text.
pub fn dot() -> El {
    row().w(6.0).h(6.0).radius(3.0).fill(hex(TEXT))
}

/// `paths`, one on each line, or the first of them when there are many.
pub fn some(paths: &[String]) -> String {
    const MOST: usize = 12;
    let first = paths.iter().take(MOST).map(|p| shown(p));
    let mut out = first.collect::<Vec<_>>().join("\n");
    if paths.len() > MOST {
        out += &format!("\nand {} more", paths.len() - MOST);
    }
    out
}

/// What there is to say and do about updating Beak.
fn update_dialog(buttons: El, k: &Kit) -> (&'static str, String, El) {
    let button = |label: &str, variant, run: fn(&mut State, &mut Tx)| {
        Button::new(label).variant(variant).on_press(run).build(k)
    };
    let close = |label| {
        button(label, ButtonVariant::Neutral, |s, tx| {
            s.edits.ask = None;
            s.focus_editor(tx);
        })
    };
    let releases = || {
        button("Open Releases", ButtonVariant::Submit, |s, tx| {
            s.edits.ask = None;
            if let Err(e) = tx.open_url(update::RELEASES) {
                s.notice("Couldn\u{2019}t open the page", e.to_string());
            }
        })
    };
    let restart = |label, variant| button(label, variant, |s, _| s.restart_updated());
    let (phase, version) = update::now();
    let (title, message, buttons) = match phase {
        Phase::Idle | Phase::Checking => (
            "Looking for updates\u{2026}",
            "Asking GitHub for the last release.".to_owned(),
            buttons.child(close("Close")),
        ),
        Phase::Current => (
            "Beak is up to date",
            format!("{} is the last version.", env!("CARGO_PKG_VERSION")),
            buttons.child(close("Close")),
        ),
        Phase::Available => (
            "There is a new version",
            format!(
                "Beak {version} is available. This is {}. You choose when to restart after it is \
                 downloaded.",
                env!("CARGO_PKG_VERSION")
            ),
            buttons.child(close("Later")).child(button(
                "Download",
                ButtonVariant::Submit,
                |s, _| {
                    s.load_update();
                },
            )),
        ),
        Phase::Loading(percent) => (
            "Downloading\u{2026}",
            match percent {
                100.. => format!("Checking Beak {version}."),
                _ => format!("{percent}% of Beak {version} is here. You can go on working."),
            },
            buttons.child(close("Close")),
        ),
        Phase::Ready | Phase::Restarting => (
            "Ready to update",
            format!("Beak restarts as {version}. Your windows and unsaved text come back."),
            buttons
                .child(close("Later"))
                .child(restart("Restart", ButtonVariant::Submit)),
        ),
        Phase::Busy(programs) => (
            "Stop what is running?",
            format!(
                "These run in a terminal, and end when Beak restarts:\n{}",
                some(&programs)
            ),
            buttons
                .child(close("Later"))
                .child(restart("Stop and Restart", ButtonVariant::Danger)),
        ),
        Phase::ByHand(why) => (
            "Beak can\u{2019}t update itself",
            why.to_owned(),
            buttons.child(close("Close")).child(releases()),
        ),
        Phase::Failed(why) => (
            "Couldn\u{2019}t update",
            format!("Nothing has changed.\n{why}"),
            buttons.child(close("Close")).child(releases()),
        ),
    };
    (title, message, buttons)
}

/// Whether to look for updates once a day.
fn daily(k: &Kit) -> El {
    let on = update::is_daily();
    let tick = row()
        .w(16.0)
        .h(16.0)
        .center()
        .radius(4.0)
        .border(1.0, hex(if on { MODIFIED } else { MUTED }))
        .fill(hex(if on { MODIFIED } else { BG }))
        .children(on.then(|| text("\u{2713}").font(k.ty.ui).color(hex(BG))));
    row()
        .key("daily")
        .gap(8.0)
        .items_center()
        .role("checkbox")
        .label("Look for updates once a day")
        .checked(on)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State, _: &mut Tx| s.set_daily(!on))
        .child(tick)
        .child(
            text("Look for updates once a day")
                .font(k.ty.ui)
                .color(hex(MUTED)),
        )
}

/// The open question, if any.
pub fn dialog(s: &State, k: &Kit) -> Vec<El> {
    let mut layer = Vec::new();
    let Some(ask) = &s.edits.ask else {
        return layer;
    };
    let close = |s: &mut State, tx: &mut Tx| {
        if let Some(Ask::Unsaved(_, Then::Quit) | Ask::Changed(_, Then::Quit)) = s.edits.ask.take()
        {
            tx.cancel_quit();
        }
        s.focus_editor(tx);
    };
    let button = |label: &str, variant| Button::new(label).variant(variant);
    let discard = |label: &str, paths: &[String], then: &Then| {
        let (paths, then) = (paths.to_vec(), then.clone());
        button(label, ButtonVariant::Danger).on_press(move |s: &mut State, tx: &mut Tx| {
            s.discard(&paths, then.clone(), tx);
        })
    };
    let save = |label: &str, variant, paths: &[String], over: bool, then: &Then| {
        let (paths, then) = (paths.to_vec(), then.clone());
        button(label, variant).on_press(move |s: &mut State, tx: &mut Tx| {
            s.save(paths.clone(), over, then.clone(), tx);
        })
    };
    let cancel = || button("Cancel", ButtonVariant::Neutral).on_press(close);
    let buttons = row().w_full().gap(8.0).justify_end();
    let mut below = None;
    let (title, message, buttons) = match ask {
        Ask::Update => {
            let never = update::now().0 == Phase::ByHand(update::BUILT_HERE);
            below = (!never).then(|| daily(k));
            update_dialog(buttons, k)
        }
        Ask::Unsaved(paths, then) => {
            let why = match then {
                Then::Stay => "Save or discard your edits to:",
                Then::Close(_) => "Closing would lose your edits to:",
                Then::CloseWindow => "Closing the window would lose your edits to:",
                Then::Folder(_) => "Opening another folder would lose your edits to:",
                Then::Quit => "Quitting would lose your edits to:",
                Then::Run(Op::Trash(_)) => "In the Trash, your edits to these would be missing:",
                Then::Run(Op::Switch(..)) => "Save or discard these before switching branches:",
                Then::Run(_) => "The commit would not have your unsaved edits to:",
            };
            let without = if let Then::Run(Op::Commit(..)) = then {
                let then = then.clone();
                button("Leave out", ButtonVariant::Neutral)
                    .on_press(move |s: &mut State, tx: &mut Tx| s.go_on(then.clone(), tx))
            } else {
                discard("Discard edits", paths, then)
            };
            let buttons = buttons
                .child(without.build(k))
                .child(row().grow(1.0))
                .child(cancel().build(k))
                .child(save("Save", ButtonVariant::Submit, paths, false, then).build(k));
            let message = format!("{why}\n{}", some(paths));
            ("Unsaved edits", message, buttons)
        }
        Ask::Changed(paths, then) => {
            let buttons = buttons
                .child(discard("Discard mine", paths, then).build(k))
                .child(save("Overwrite", ButtonVariant::Danger, paths, true, then).build(k))
                .child(row().grow(1.0))
                .child(cancel().build(k));
            let message = format!(
                "Something else changed these since they were loaded:\n{}",
                some(paths)
            );
            ("Changed on disk", message, buttons)
        }
        Ask::Discard(op) => {
            let mut message = Vec::new();
            let (tracked, untracked): (&[_], &[_]) = match op {
                Op::Discard { tracked, untracked } => (tracked, untracked),
                Op::Rewrite { path, .. } => {
                    message.push(format!("This change to {path} is lost for good."));
                    (&[], &[])
                }
                _ => return layer,
            };
            if !tracked.is_empty() {
                message.push(format!(
                    "The changes to these are lost for good:\n{}",
                    some(tracked)
                ));
            }
            if !untracked.is_empty() {
                message.push(format!("These go to the Trash:\n{}", some(untracked)));
            }
            let then = Then::Run(op.clone());
            let go = button("Discard", ButtonVariant::Danger)
                .on_press(move |s: &mut State, tx: &mut Tx| s.go_on(then.clone(), tx));
            let buttons = buttons.child(cancel().build(k)).child(go.build(k));
            ("Discard changes?", message.join("\n\n"), buttons)
        }
        Ask::Replace(replace) => {
            let what = amount(replace.hits(), replace.files.len());
            let with = if replace.with.is_empty() {
                "nothing".to_owned()
            } else {
                format!("\u{201c}{}\u{201d}", replace.with)
            };
            let mut message = format!("Replace {what} with {with}?");
            let mut paths = replace.files.iter().map(|f| &f.0);
            if paths.any(|p| s.edits.is_unsaved(p)) {
                message += "\nFiles with unsaved edits stay unsaved.";
            }
            let replace = replace.clone();
            let go = button("Replace", ButtonVariant::Submit).on_press(
                move |s: &mut State, _: &mut Tx| {
                    s.edits.ask = None;
                    s.replace(replace.clone());
                },
            );
            let buttons = buttons.child(cancel().build(k)).child(go.build(k));
            ("Replace all?", message, buttons)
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
            col()
                .w_full()
                .padding(16.0)
                .gap(16.0)
                .child(text(message).font(k.ty.ui).color(hex(TEXT)).wrap().w_full())
                .children(below),
        )
        .footer(buttons)
        .footer_fill(hex(BG))
        .build(k, &mut layer);
    layer
}
