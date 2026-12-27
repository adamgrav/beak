//! The tabs of the open files, and what can be done with one.
use rune::{Cursor, El, PointerPress, PopupMenu, Tx, icon, row, text};
use rune_kit::Kit;

use crate::buffers::{Buffer, Buffers};
use crate::diff_tabs::is_diff;
use crate::edit::{Then, dot};
use crate::entries::{Entry, item};
use crate::files::is_untitled;
use crate::panes::{self, Target};
use crate::theme::{BG, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::windows::Note;
use crate::{Screen, State, icons};

pub const HEIGHT: f32 = 36.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    Close,
    CloseOthers,
    CloseRight,
    CloseSaved,
    CloseAll,
    /// The next file opened with one click doesn't take its place.
    Keep,
    ShowInTree,
    /// Shows the file on the other side too.
    Split,
    Move,
    Window,
    /// Returns all tabs to the window that this one belongs to.
    Back,
    File(Entry),
}

/// The menu of a tab, in groups.
const MENU: [&[(Act, &str, &str, &str)]; 5] = [
    &[
        (Act::Close, "close", "Close", "mod+w"),
        (
            Act::CloseOthers,
            "close-others",
            "Close Others",
            "mod+alt+t",
        ),
        (Act::CloseRight, "close-right", "Close to the Right", ""),
        (Act::CloseSaved, "close-saved", "Close Saved", ""),
        (Act::CloseAll, "close-all", "Close All", ""),
    ],
    &[
        (Act::File(Entry::Copy), "copy", "Copy Path", "mod+alt+c"),
        (
            Act::File(Entry::CopyRelative),
            "copy-relative",
            "Copy Relative Path",
            "mod+alt+shift+c",
        ),
    ],
    &[
        (Act::File(Entry::Rename), "rename", "Rename\u{2026}", "f2"),
        (
            Act::File(Entry::Reveal),
            "reveal",
            "Reveal in Finder",
            "mod+alt+r",
        ),
        (Act::ShowInTree, "tree", "Show in File Tree", ""),
        (Act::File(Entry::History), "history", "File History", ""),
    ],
    &[(Act::Keep, "keep", "Keep Open", "")],
    &[
        (Act::Split, "split", "Split Right", "mod+\\"),
        (Act::Move, "move", "Move to the Other Side", ""),
        (Act::Window, "window", "Move to New Window", ""),
        (Act::Back, "back", "Move All Back to Main Window", ""),
    ],
];

impl State {
    /// Closes a tab, asking first if it is unsaved.
    pub fn close_tab(&mut self, path: String, tx: &mut Tx) {
        self.close_tabs(vec![path], tx);
    }

    fn close_tabs(&mut self, paths: Vec<String>, tx: &mut Tx) {
        let lost = self.lost_with(&paths);
        self.leave(lost, Then::Close(paths), tx);
    }

    /// The tabs that `act` on the one of `path` closes.
    fn to_close(&self, act: Act, path: &str) -> Vec<String> {
        let open = &self.buffers.open;
        let at = open.iter().position(|b| b.path == path).unwrap_or(0);
        let closes = |(i, b): &(usize, &Buffer)| match act {
            Act::Close => *i == at,
            Act::CloseOthers => *i != at,
            Act::CloseRight => *i > at,
            Act::CloseSaved => !self.is_dirty(b),
            Act::CloseAll => true,
            _ => false,
        };
        let tabs = open.iter().enumerate().filter(closes);
        tabs.map(|(_, b)| b.path.clone()).collect()
    }

    /// Whether `act` would do anything to the tab of `path`.
    fn can(&self, act: Act, path: &str) -> bool {
        let file = self.file_of_tab(path);
        let file = file.as_deref();
        let in_tree = file.is_some_and(|p| self.explorer.contains(p) || self.ignored.holds(p));
        match act {
            Act::Keep => {
                let mut open = self.buffers.open.iter();
                open.any(|b| b.path == path && b.preview)
            }
            // There is one diff to draw, so all of them stay where they are.
            Act::Split | Act::Move | Act::Window if is_diff(path) => false,
            Act::Split => true,
            // Alone, it has one already.
            Act::Window => !self.is_small() || self.beside.is_some() || self.buffers.open.len() > 1,
            Act::Move => self.beside.is_some() || self.buffers.open.len() > 1,
            Act::ShowInTree | Act::File(Entry::Rename) => in_tree,
            Act::File(Entry::History) => self.edits.git && in_tree,
            Act::File(_) => file.is_some_and(|p| !is_untitled(p)),
            _ => !self.to_close(act, path).is_empty(),
        }
    }

    /// The file that the tab of `path` is about.
    fn file_of_tab(&self, path: &str) -> Option<String> {
        if !is_diff(path) {
            return Some(path.to_owned());
        }
        let b = self.buffers.open.iter().find(|b| b.path == path)?;
        b.file().map(str::to_owned)
    }

    fn tab_menu(&mut self, path: &str, at: PointerPress, tx: &mut Tx) {
        let mut menu = PopupMenu::new();
        for (i, group) in MENU.iter().enumerate() {
            if i > 0 {
                menu = menu.separator();
            }
            for (act, key, title, keys) in *group {
                if *act == Act::Back && !self.is_small() {
                    continue;
                }
                menu = menu.item(item(key, title, keys).enabled(self.can(*act, path)));
            }
        }
        let path = path.to_owned();
        tx.popup_menu(menu, at, move |s: &mut State, picked, tx| {
            let mut all = MENU.iter().copied().flatten();
            if let Some((act, ..)) = all.find(|(_, key, ..)| picked == Some(*key)) {
                s.on_tab(*act, &path, tx);
            }
        });
    }

    /// Does this with the tab that is open.
    pub fn on_open_tab(&mut self, act: Act, tx: &mut Tx) {
        let open = self.buffers.current().map(|b| b.path.clone());
        if let Some(path) = open.filter(|path| self.can(act, path)) {
            self.on_tab(act, &path, tx);
        }
    }

    pub fn on_tab(&mut self, act: Act, path: &str, tx: &mut Tx) {
        if act == Act::ShowInTree && self.ask_owner(Note::Tab(act, path.to_owned())) {
            return;
        }
        match act {
            Act::Back => self.return_tabs(),
            Act::File(entry) => {
                if let Some(path) = self.file_of_tab(path) {
                    self.on_file(entry, &path, tx);
                }
            }
            Act::Keep => {
                let mut open = self.buffers.open.iter_mut();
                if let Some(b) = open.find(|b| b.path == path) {
                    b.preview = false;
                }
            }
            Act::ShowInTree => {
                let Some(path) = &self.file_of_tab(path) else {
                    return;
                };
                self.find_ignored(path);
                self.sidebar.set_open(true);
                self.show(Screen::Files, tx);
                self.explorer.expand_to(path);
                self.explorer.select(path);
                self.explorer.reveal(path, tx);
            }
            Act::Split | Act::Move => {
                let to = match &self.beside {
                    Some(b) => Target::In(b.id, None),
                    None => Target::Side(true),
                };
                self.send_tab(path, self.buffers.id, to, act == Act::Split, tx);
            }
            Act::Window => self.tab_to_window(path, None, tx),
            _ => self.close_tabs(self.to_close(act, path), tx),
        }
    }
}

/// The tabs of `p`.
pub fn view(s: &State, p: &Buffers, k: &Kit) -> El {
    let in_use = p.id == s.buffers.id;
    let mut bar = row()
        .key("tabs")
        .w_full()
        .h(HEIGHT)
        .fill(hex(PANEL))
        .scroll_x()
        .role("tablist")
        .label("Open files");
    for (i, b) in p.open.iter().enumerate() {
        let on = i == p.active;
        let name = match &b.diff {
            Some(view) => view.name(),
            None => b.path.rsplit('/').next().unwrap_or(&b.path).to_owned(),
        };
        let (glyph, color) = match b.file() {
            Some(path) => icons::for_path(path),
            None => (&icons::CHANGES, hex(MUTED)),
        };
        let mut font = k.ty.ui;
        font.italic = b.preview;
        let path = b.path.clone();
        let unsaved = s.is_dirty(b);
        let close = row()
            .key("close")
            .w(20.0)
            .h(20.0)
            .center()
            .radius(5.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(format!("Close {name}"))
            .on_press(move |s: &mut State, tx: &mut Tx| s.close_tab(path.clone(), tx))
            .child(if unsaved {
                dot()
            } else {
                icon(&icons::CLOSE, 16.0).color(hex(MUTED))
            });
        let tab = row()
            .key(format!("tab-{}", b.id))
            .h(HEIGHT)
            .shrink_by(0.0)
            .pl(12.0)
            .pr(8.0)
            .gap(6.0)
            .items_center()
            .role("tab")
            .label(b.title())
            .a11y_selected(on)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.buffers.activate(i, tx);
                s.buffers.focus();
                s.reveal_open(tx);
            })
            .on_secondary_press({
                let path = b.path.clone();
                move |s: &mut State, at, tx: &mut Tx| s.tab_menu(&path, at, tx)
            })
            .on_double_press(move |s: &mut State, _: &mut Tx| {
                if let Some(b) = s.buffers.open.get_mut(i) {
                    b.preview = false;
                }
            })
            .child(icon(glyph, 16.0).color(color))
            .child(
                text(name)
                    .font(font)
                    .color(hex(if on && in_use { TEXT } else { MUTED })),
            )
            .child(close);
        let tab = panes::draggable(s, p, i, tab);
        bar = bar.child(if on {
            tab.fill(hex(BG))
        } else {
            tab.hover(hex("#1f1f1f"))
        });
    }
    panes::end_of_tabs(s, p, bar)
}
