//! The tree of all files, drawn as `@pierre/trees` draws it.
use std::collections::BTreeSet;
use std::path::PathBuf;

use repo::Status;
use rune::{
    Color, DragPayload, El, PayloadDragOutcome, PayloadHover, TextStyle, Tx, col, row, text,
};
use rune_kit::{FileNode, Kit, Tree, TreeItem, TreeRow, TreeStyle};

use crate::State;
use crate::entries::{Entry, place_in};
use crate::source::{button, parts, within};
use crate::theme::{ADDED, DELETED, IGNORED, MODIFIED, MUTED, PANEL, RENAMED, TEXT, hex};
use crate::{edit, files, icons, theme};

pub const INDENT: f32 = 18.0;
pub const PADDING: f32 = 8.0;
pub const CHEVRON: f32 = 16.0;
pub const GAP: f32 = 5.0;
pub const ROW_H: f32 = 24.0;

pub fn mark(s: Status) -> (&'static str, Color) {
    match s {
        Status::Added => ("A", hex(ADDED)),
        Status::Untracked => ("U", hex(ADDED)),
        Status::Modified => ("M", hex(MODIFIED)),
        Status::Renamed => ("R", hex(RENAMED)),
        Status::Deleted => ("D", hex(DELETED)),
        Status::Conflicted => ("!", hex(DELETED)),
    }
}

pub fn style(k: &Kit) -> TreeStyle {
    let mut style = TreeStyle::from_kit(k)
        .label(k.ty.ui, hex(MUTED), hex(TEXT))
        .chevron_only_folders(true)
        .chevron(&icons::TREE_CHEVRON)
        .chevron_colors(hex(MUTED), hex(TEXT))
        .hover(hex("#19283c59"))
        .radius(6.0)
        .gap(GAP);
    style.row_height = ROW_H;
    style.indent = INDENT;
    style.padding = PADDING;
    style.selected = hex("#19283c99");
    style.guide = hex("#fafafa1a");
    style
}

fn panel(title: Option<El>, tree: El) -> El {
    col()
        .key("sidebar")
        .w_full()
        .h_full()
        .px(10.0)
        .py(1.0)
        .fill(hex(PANEL))
        .hover_group()
        .children(title)
        .child(tree.grow(1.0).min_h(0.0))
}

/// What is above the tree: buttons that show while the pointer is over the sidebar.
fn title(k: &Kit) -> El {
    let add = |entry| {
        move |s: &mut State, tx: &mut Tx| {
            if s.edits.ask.is_none() {
                s.add_entry(entry, tx);
            }
        }
    };
    let buttons = row()
        .key("actions")
        .gap(2.0)
        .group_opacity(0.0, 1.0)
        .child(button(
            "New File\u{2026}",
            &icons::NEW_FILE,
            add(Entry::New),
        ))
        .child(button(
            "New Folder\u{2026}",
            &icons::NEW_FOLDER,
            add(Entry::NewFolder),
        ))
        .child(button(
            "Collapse Folders",
            &icons::COLLAPSE,
            |s: &mut State, _: &mut Tx| s.collapse_folders(),
        ));
    row()
        .key("title")
        .w_full()
        .h(ROW_H + 4.0)
        .px(PADDING)
        .items_center()
        .shrink_by(0.0)
        .child(text("Files").font(k.ty.ui).color(hex(TEXT)))
        .child(row().grow(1.0))
        .child(buttons)
}

/// What stands at the right end of a changed file's row: its status, or a dot while unsaved.
pub fn badge(status: Option<Status>, unsaved: bool, k: &Kit) -> Option<El> {
    let mark = match status {
        _ if unsaved => edit::dot(),
        Some(status) => {
            let (letter, color) = mark(status);
            text(letter).font(theme::strong(k)).color(color)
        }
        None => return None,
    };
    // As wide as a folder's dot and its margins, so the two line up.
    Some(row().w(16.0).center().child(mark))
}

/// Marks a file that was looked through.
pub fn reviewed(k: &Kit) -> El {
    let tick = text("\u{2713}").font(k.ty.small).color(hex(MUTED));
    tick.label("Reviewed").shrink_by(0.0)
}

/// The tree of every file.
pub fn explorer(s: &State, k: &Kit) -> El {
    if !s.edits.has_folder() {
        return panel(None, files::no_folder(k));
    }
    let unsaved: BTreeSet<String> = s.edits.unsaved().map(str::to_owned).collect();
    let statuses = s.statuses.clone();
    let ignored = s.ignored.clone();
    let folders: BTreeSet<String> = statuses
        .keys()
        .flat_map(|path| path.match_indices('/').map(|(i, _)| path[..i].to_owned()))
        .collect();
    let kit = k.clone();
    let font = k.ty.ui;
    let tree = Tree::new(
        |s: &State| &s.explorer,
        |s: &mut State| &mut s.explorer,
        |n: &FileNode<()>| &n.name,
    )
    .name("Files")
    .style(style(k))
    .row(move |n, r| {
        let grey = ignored.holds(&n.path) && !r.selected;
        let item = TreeItem::new(n.name.clone());
        if let Some((_, true)) = files::unnamed(&n.path) {
            return item;
        }
        if n.dir {
            // `parts` draws these over the row, each on its own.
            let item = if n.name.contains('/') {
                item.label_color(Color::TRANSPARENT)
            } else if grey {
                item.label_color(hex(IGNORED))
            } else {
                item
            };
            return if folders.contains(&n.path) {
                item.dot(hex("#009fff80"))
            } else {
                item
            };
        }
        let status = statuses.get(&n.path).copied();
        let (icon, icon_color) = icons::for_path(&n.path);
        let mut item = item.icon(icon).icon_color(if ignored.holds(&n.path) {
            icon_color.alpha(0.5)
        } else {
            icon_color
        });
        if grey {
            item = item.label_color(hex(IGNORED));
        }
        if let Some(status) = status {
            item = item.label_color(mark(status).1);
        }
        match badge(status, unsaved.contains(&n.path), &kit) {
            Some(badge) => item.trailing(badge),
            None => item,
        }
    })
    .row_el(move |s: &State, n: &FileNode<()>, r: &TreeRow, e: El| {
        if r.is_editing() {
            return e;
        }
        let e = if n.dir && n.name.contains('/') {
            e.child(folders_of_row(s, n, r, font))
        } else {
            e
        };
        let over = s.landing.as_ref().filter(|f| !f.is_empty());
        let e = if over.is_some_and(|f| within(&n.path, f)) {
            e.fill(hex(MODIFIED).alpha(0.16))
        } else {
            e
        };
        landing(e, s.folder_of(&n.path)).on_payload_drag_end(drag_ended)
    })
    .on_drag_payload(|s: &State, id: &str| Some(s.dragged_entry(id)))
    .on_select(|s: &mut State, id: &str, tx: &mut Tx| {
        s.part = None;
        // Going past a file with the arrow keys brings no other window to the front.
        let past = s.stepping && s.is_elsewhere(id);
        if s.explorer.get(id).is_some_and(|n| !n.dir) && !past {
            s.open(id, None, false, tx);
        }
    })
    .on_toggle(|s: &mut State, id, _, _| s.toggled(id))
    .on_menu(|s: &mut State, id, at, tx| s.tree_menu(id, at, tx))
    .on_background_menu(|s: &mut State, at, tx| s.tree_menu("", at, tx))
    .on_rename(|s: &mut State, id, name, tx| s.named(id, name, tx))
    .on_rename_cancel(|s: &mut State, id, tx| s.named(id, "", tx))
    .on_open(|s: &mut State, id: &str, tx: &mut Tx| s.open(id, None, true, tx))
    .build(s, k)
    .chain_on_background_press(|s: &mut State, _: &mut Tx| {
        s.choose_entry("");
    });
    // Below the rows is the folder that is open.
    let tree = landing(col().key("below").w_full(), String::new()).child(tree.grow(1.0).min_h(0.0));
    let tree = if s.landing.as_deref() == Some("") {
        tree.outline(1.0, -1.0, hex(MODIFIED))
    } else {
        tree
    };
    panel(Some(title(k)), tree)
}

/// A file or folder of the tree as it is dragged.
struct Dragged {
    root: PathBuf,
    path: String,
}

impl State {
    fn dragged_entry(&self, id: &str) -> DragPayload {
        DragPayload::new(Dragged {
            root: self.edits.root.clone(),
            path: id.to_owned(),
        })
    }
}

fn drag_ended(s: &mut State, _: PayloadDragOutcome, _: &mut Tx) {
    s.landing = None;
}

/// Lets files and folders be dropped on `el`: those of the tree move into `folder`, and those from
/// other apps are copied there.
fn landing(el: El, folder: String) -> El {
    let target = folder.clone();
    let (over_from_outside, from_outside) = (folder.clone(), folder.clone());
    el.accepts_payload(|_: &State, payload| payload.is::<Dragged>())
        .on_payload_hover(move |s: &mut State, ev: &PayloadHover, _: &mut Tx| {
            let fits = ev
                .payload()
                .downcast_ref::<Dragged>()
                .is_some_and(|d| d.root == s.edits.root && place_in(&folder, &d.path).is_some());
            if ev.over() {
                s.landing = fits.then(|| folder.clone());
            } else if s.landing.as_ref() == Some(&folder) {
                s.landing = None;
            }
        })
        .on_payload_drop_as(move |s: &mut State, d: &Dragged, _, tx: &mut Tx| {
            s.landing = None;
            // Another window may show another folder.
            if d.root == s.edits.root {
                s.move_into(&d.path, &target, tx);
            }
        })
        .on_drop_hover(move |s: &mut State, over, _: &mut Tx| {
            if over {
                s.landing = Some(over_from_outside.clone());
            } else if s.landing.as_ref() == Some(&over_from_outside) {
                s.landing = None;
            }
        })
        .on_drop_files(move |s: &mut State, files, _: &mut Tx| {
            s.landing = None;
            s.copy_into(files, &from_outside);
        })
}

/// The folders of a row that shows several, each to be used as if it had a row of its own.
fn folders_of_row(s: &State, n: &FileNode<()>, r: &TreeRow, font: TextStyle) -> El {
    let rest = if s.ignored.holds(&n.path) {
        IGNORED
    } else {
        MUTED
    };
    let look = (font, rest);
    parts((&n.path, &n.name), s.chosen(), r, look, |el, path| {
        let [pick, menu, drag] = [(); 3].map(|()| path.to_owned());
        let row = n.path.clone();
        let el = el
            .focusable(false)
            .on_press(move |s: &mut State, _: &mut Tx| {
                s.choose_entry(&pick);
                s.explorer.toggle(&row);
                s.toggled(&row);
            })
            .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| s.tree_menu(&menu, at, tx))
            .on_drag_payload(move |s: &State| Some(s.dragged_entry(&drag)))
            .on_payload_drag_end(drag_ended);
        landing(el, path.to_owned())
    })
}
