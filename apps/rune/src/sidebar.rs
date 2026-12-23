//! The tree of changed files, drawn as `@pierre/trees` draws it.
use std::collections::BTreeSet;

use repo::Status;
use rune::{Anim, Color, Cursor, El, Span, Tx, col, rich, row, text};
use rune_kit::{FileNode, Kit, Tree, TreeItem, TreeRow, TreeStyle};

use crate::State;
use crate::theme::{ADDED, DELETED, MODIFIED, MUTED, PANEL, RENAMED, TEXT, hex};
use crate::{edit, icons, theme};

const INDENT: f32 = 18.0;
const PADDING: f32 = 8.0;
const CHEVRON: f32 = 16.0;
const GAP: f32 = 5.0;
const ROW_H: f32 = 24.0;

fn mark(s: Status) -> (&'static str, Color) {
    match s {
        Status::Added => ("A", hex(ADDED)),
        Status::Untracked => ("U", hex(ADDED)),
        Status::Modified => ("M", hex(MODIFIED)),
        Status::Renamed => ("R", hex(RENAMED)),
        Status::Deleted => ("D", hex(DELETED)),
    }
}

pub fn sidebar(s: &State, k: &Kit) -> El {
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
    let font = k.ty.ui;
    let badge = theme::strong(k);
    let unsaved: BTreeSet<String> = s.edits.unsaved().map(str::to_owned).collect();
    let tree = Tree::new(
        |s: &State| &s.files,
        |s: &mut State| &mut s.files,
        |n: &FileNode<Status>| &n.name,
    )
    .name("Changed files")
    .style(style)
    .row(move |n, r| {
        let Some(status) = n.data else {
            let item = TreeItem::new(n.name.clone()).dot(hex("#009fff80"));
            // `folder_parts` draws these over the row, each part on its own.
            return if n.name.contains('/') {
                item.label_color(Color::TRANSPARENT)
            } else {
                item
            };
        };
        let (letter, color) = mark(status);
        let (icon, icon_color) = icons::for_path(&n.path);
        let _ = r;
        let letter = text(letter).font(badge).color(color);
        TreeItem::new(n.name.clone())
            .icon(icon)
            .icon_color(icon_color)
            .label_color(color)
            // As wide as a folder's dot and its margins, so the two line up.
            .trailing(row().w(16.0).center().child(if unsaved.contains(&n.path) {
                edit::dot()
            } else {
                letter
            }))
    })
    .row_el(move |s: &State, n: &FileNode<Status>, r: &TreeRow, e: El| {
        let e = if n.dir && n.name.contains('/') {
            e.child(folder_parts(s, n, r, font))
        } else {
            e
        };
        if r.selected {
            e.outline(1.0, -1.0, hex(MODIFIED))
        } else {
            e
        }
    })
    .on_select(|s: &mut State, id: &str, tx: &mut Tx| {
        s.folder = None;
        s.show_path(id, tx);
    })
    .build(s, k)
    .grow(1.0)
    .min_h(0.0);
    col()
        .key("sidebar")
        .w_full()
        .h_full()
        .px(10.0)
        .py(1.0)
        .fill(hex(PANEL))
        .child(tree)
}

/// The path of each part of a row that shows several folders as one: `a/b/c` at `x/a/b/c` is
/// `x/a`, `x/a/b` and `x/a/b/c`.
fn part_paths<'a>(path: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let start = path.len() - name.len();
    let mut at = start;
    name.split('/').map(move |part| {
        let end = at + part.len();
        at = end + 1;
        (part, &path[..end])
    })
}

/// The folders of a compacted row, each underlined under the pointer and selected by a click.
fn folder_parts(s: &State, n: &FileNode<Status>, r: &TreeRow, font: rune::TextStyle) -> El {
    let color = hex(if r.selected { TEXT } else { MUTED });
    let x = PADDING + r.depth as f32 * INDENT + CHEVRON + GAP;
    let mut parts = row().key("parts").h(ROW_H).center_y().absolute(x, 0.0);
    for (i, (part, path)) in part_paths(&n.path, &n.name).enumerate() {
        if i > 0 {
            parts = parts.child(text("/").font(font).color(color).mx(2.0).a11y_hidden());
        }
        let chosen = r.selected && s.folder.as_deref() == Some(path);
        let line = Span::new(0, part.len()).underline(color);
        let underlined = rich(part.to_owned(), vec![line]).font(font).color(color);
        let (id, target) = (n.path.clone(), path.to_owned());
        let mut folder = row()
            .key(path.to_owned())
            .h(ROW_H)
            .center_y()
            .hover_group()
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .cursor(Cursor::Pointer)
            .label(format!("Select folder {path}"))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.files.select(&id);
                s.folder = Some(target.clone());
                s.show_path(&target, tx);
            });
        folder = if chosen {
            folder.child(underlined)
        } else {
            folder
                .child(text(part.to_owned()).font(font).color(color))
                .child(
                    row()
                        .absolute(0.0, 0.0)
                        .h(ROW_H)
                        .center_y()
                        .group_opacity(0.0, 1.0)
                        .a11y_hidden()
                        .child(underlined),
                )
        };
        parts = parts.child(folder);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::part_paths;

    #[test]
    fn each_part_of_a_compacted_folder_has_its_own_path() {
        let parts: Vec<_> = part_paths("x/a/b/c", "a/b/c").collect();
        assert_eq!(parts, [("a", "x/a"), ("b", "x/a/b"), ("c", "x/a/b/c")]);
        assert_eq!(
            part_paths("docs", "docs").collect::<Vec<_>>(),
            [("docs", "docs")]
        );
    }
}
