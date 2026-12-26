//! The tree of all files, drawn as `@pierre/trees` draws it.
use std::collections::BTreeSet;

use repo::Status;
use rune::{Color, El, Tx, col, row, text};
use rune_kit::{FileNode, Kit, Tree, TreeItem, TreeStyle};

use crate::State;
use crate::entries::Entry;
use crate::source::button;
use crate::theme::{ADDED, DELETED, MODIFIED, MUTED, PANEL, RENAMED, TEXT, hex};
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

/// The tree of every file.
pub fn explorer(s: &State, k: &Kit) -> El {
    if !s.edits.has_folder() {
        return panel(None, files::no_folder(k));
    }
    let unsaved: BTreeSet<String> = s.edits.unsaved().map(str::to_owned).collect();
    let statuses = s.statuses.clone();
    let folders: BTreeSet<String> = statuses
        .keys()
        .flat_map(|path| path.match_indices('/').map(|(i, _)| path[..i].to_owned()))
        .collect();
    let kit = k.clone();
    let tree = Tree::new(
        |s: &State| &s.explorer,
        |s: &mut State| &mut s.explorer,
        |n: &FileNode<()>| &n.name,
    )
    .name("Files")
    .style(style(k))
    .row(move |n, _| {
        let item = TreeItem::new(n.name.clone());
        if n.dir {
            return if folders.contains(&n.path) {
                item.dot(hex("#009fff80"))
            } else {
                item
            };
        }
        let status = statuses.get(&n.path).copied();
        let (icon, icon_color) = icons::for_path(&n.path);
        let mut item = item.icon(icon).icon_color(icon_color);
        if let Some(status) = status {
            item = item.label_color(mark(status).1);
        }
        match badge(status, unsaved.contains(&n.path), &kit) {
            Some(badge) => item.trailing(badge),
            None => item,
        }
    })
    .on_select(|s: &mut State, id: &str, tx: &mut Tx| {
        // Going past a file with the arrow keys brings no other window to the front.
        let past = s.stepping && s.is_elsewhere(id);
        if s.explorer.get(id).is_some_and(|n| !n.dir) && !past {
            s.open(id, None, false, tx);
        }
    })
    .on_menu(|s: &mut State, id, at, tx| s.tree_menu(id, at, tx))
    .on_background_menu(|s: &mut State, at, tx| s.tree_menu("", at, tx))
    .on_rename(|s: &mut State, id, name, tx| s.named(id, name, tx))
    .on_rename_cancel(|s: &mut State, id, tx| s.named(id, "", tx))
    .on_open(|s: &mut State, id: &str, tx: &mut Tx| s.open(id, None, true, tx))
    .build(s, k);
    panel(Some(title(k)), tree)
}
