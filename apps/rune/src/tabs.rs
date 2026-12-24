//! The tabs of the open files, and what can be done with one.
use rune::{Cursor, El, PointerPress, PopupMenu, Tx, icon, row, text};
use rune_kit::Kit;

use crate::buffers::Buffers;
use crate::edit::{Then, dot};
use crate::entries::{Entry, item};
use crate::files::{is_untitled, shown};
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
        // The other side keeps the text.
        let last = |p: &&String| !self.beside.as_ref().is_some_and(|b| b.has(p));
        let lost = paths.iter().filter(last).cloned().collect();
        self.leave(lost, Then::Close(paths), tx);
    }

    /// The tabs that `act` on the one of `path` closes.
    fn to_close(&self, act: Act, path: &str) -> Vec<String> {
        let open = &self.buffers.open;
        let at = open.iter().position(|b| b.path == path).unwrap_or(0);
        let closes = |(i, p): &(usize, &String)| match act {
            Act::Close => *i == at,
            Act::CloseOthers => *i != at,
            Act::CloseRight => *i > at,
            Act::CloseSaved => !self.edits.is_unsaved(p),
            Act::CloseAll => true,
            _ => false,
        };
        let paths = open.iter().map(|b| &b.path).enumerate();
        paths.filter(closes).map(|(_, p)| p.clone()).collect()
    }

    /// Whether `act` would do anything to the tab of `path`.
    fn can(&self, act: Act, path: &str) -> bool {
        match act {
            Act::Keep => {
                let mut open = self.buffers.open.iter();
                open.any(|b| b.path == path && b.preview)
            }
            Act::Split => true,
            // Alone, it has one already.
            Act::Window => !self.is_small() || self.beside.is_some() || self.buffers.open.len() > 1,
            Act::Move => self.beside.is_some() || self.buffers.open.len() > 1,
            Act::ShowInTree | Act::File(Entry::Rename) => self.explorer.contains(path),
            Act::File(Entry::History) => self.edits.git && self.explorer.contains(path),
            Act::File(_) => !is_untitled(path),
            _ => !self.to_close(act, path).is_empty(),
        }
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
        if let Some(path) = open.filter(|_| self.screen != Screen::Changes) {
            self.on_tab(act, &path, tx);
        }
    }

    pub fn on_tab(&mut self, act: Act, path: &str, tx: &mut Tx) {
        if act == Act::ShowInTree && self.ask_owner(Note::Tab(act, path.to_owned())) {
            return;
        }
        match act {
            Act::Back => self.return_tabs(),
            Act::File(entry) => self.on_file(entry, path, tx),
            Act::Keep => {
                let mut open = self.buffers.open.iter_mut();
                if let Some(b) = open.find(|b| b.path == path) {
                    b.preview = false;
                }
            }
            Act::ShowInTree => {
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
        let name = b.path.rsplit('/').next().unwrap_or(&b.path);
        let (glyph, color) = icons::for_path(&b.path);
        let mut font = k.ty.ui;
        font.italic = b.preview;
        let path = b.path.clone();
        let unsaved = s.edits.is_unsaved(&b.path);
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
        let path = b.path.clone();
        let tab = row()
            .key(format!("tab-{}", b.id))
            .h(HEIGHT)
            .shrink_by(0.0)
            .pl(12.0)
            .pr(8.0)
            .gap(6.0)
            .items_center()
            .role("tab")
            .label(shown(&b.path).to_owned())
            .a11y_selected(on)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.buffers.activate(i, tx);
                s.buffers.focus();
                s.explorer.reveal(&path, tx);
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
            .child(text(name.to_owned()).font(font).color(hex(if on && in_use {
                TEXT
            } else {
                MUTED
            })))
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
