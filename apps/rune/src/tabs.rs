//! The tabs of the open files, and what can be done with one.
use rune::{Cursor, El, PointerPress, PopupMenu, Tx, icon, row, text};
use rune_kit::Kit;

use crate::edit::{Then, dot};
use crate::entries::{Entry, item};
use crate::files::{is_untitled, shown};
use crate::theme::{BG, MUTED, PANEL, SEPARATOR, TEXT, hex};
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
    File(Entry),
}

/// The menu of a tab, in groups.
const MENU: [&[(Act, &str, &str, &str)]; 4] = [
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
    ],
    &[(Act::Keep, "keep", "Keep Open", "")],
];

impl State {
    /// Closes a tab, asking first if it is unsaved.
    pub fn close_tab(&mut self, path: String, tx: &mut Tx) {
        self.close_tabs(vec![path], tx);
    }

    fn close_tabs(&mut self, paths: Vec<String>, tx: &mut Tx) {
        self.leave(paths.clone(), Then::Close(paths), tx);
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
            Act::ShowInTree | Act::File(Entry::Rename) => self.explorer.contains(path),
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

    fn on_tab(&mut self, act: Act, path: &str, tx: &mut Tx) {
        match act {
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
            _ => self.close_tabs(self.to_close(act, path), tx),
        }
    }
}

pub fn view(s: &State, k: &Kit) -> El {
    let mut bar = row()
        .key("tabs")
        .w_full()
        .h(HEIGHT)
        .fill(hex(PANEL))
        .scroll_x()
        .role("tablist")
        .label("Open files");
    for (i, b) in s.buffers.open.iter().enumerate() {
        let on = i == s.buffers.active;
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
            .key(b.path.clone())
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
            .child(
                text(name.to_owned())
                    .font(font)
                    .color(hex(if on { TEXT } else { MUTED })),
            )
            .child(close);
        bar = bar.child(if on {
            tab.fill(hex(BG))
        } else {
            tab.hover(hex("#1f1f1f"))
        });
    }
    bar
}
