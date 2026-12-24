//! The diffs, with the headers, fold bars and stripes of `@pierre/diffs`.
use std::f32::consts::PI;

use rune::{
    Anim, Cursor, El, Icon, Path, Shape, Span, Tx, canvas_with, col, icon, rich, row, text,
};
use rune_kit::Kit;
use rune_kit::diff::{
    DiffMode, DiffRowKind, DiffRowMeta, DiffView, Expand, FileStatus, FoldRow, Side,
};

use crate::theme::{
    self, ADDED, BG, DELETED, EMPTY_GUTTER, FAINT, MODIFIED, MUTED, SEPARATOR, STRIPE, TEXT, hex,
};
use crate::{State, blocks, edit, icons, pages, pictures, review, settings};

const INSET: f32 = 8.0;
const RADIUS: f32 = 6.0;
const LINE: f32 = 2.0;
const BAR_H: f32 = 32.0;
/// How many lines a press on a fold bar opens, as Rune's own does.
const STEP: u32 = 20;

fn base(k: &Kit) -> DiffView<State> {
    DiffView::new(|s: &State| &s.diff, |s: &mut State| &mut s.diff).look(theme::look(k))
}

/// The diffs, in a column of this width.
pub fn changes(s: &State, width: f32, k: &Kit) -> El {
    let (header_kit, row_kit) = (k.clone(), k.clone());
    let (find_kit, note_kit) = (k.clone(), k.clone());
    base(k)
        .syntax_theme(theme::syntax(k))
        .fold_row(FoldRow::LineInfo)
        .scroll_bar(true)
        .on_edit(State::on_edit)
        .on_comment(|s: &mut State, lines, _: &mut Tx| s.write_note(lines))
        .annotation(move |s: &State, a| review::under(s, a, &note_kit))
        .text_highlights(move |s: &State, file, at| {
            s.diff_find.highlights(&s.diff, file, at, &find_kit)
        })
        .file_header(move |s: &State, file, _| header(s, file, &header_kit))
        .decorate_row(move |s: &State, meta, el| match meta.kind {
            DiffRowKind::Gap(gap) => fold_bar(s, meta.file, gap, &row_kit),
            DiffRowKind::Line => blocks::hovered(s, meta, line(s, meta, el, &row_kit)),
            DiffRowKind::FileHeader if s.is_page(meta.file) && !s.is_folded(meta.file) => {
                // As wide as the window, though lines of other files may be wider.
                let page = pages::view(s, meta.file, &row_kit);
                let page = page.map(|p| DiffView::<State>::sticky_annotation(&s.diff, p));
                col().w_full().child(el).children(page)
            }
            DiffRowKind::FileNote => pictures::compared(s, meta.file, width, &row_kit)
                .map_or(el, |p| DiffView::<State>::sticky_annotation(&s.diff, p)),
            _ => el,
        })
        .build(s, k)
}

fn header(s: &State, file: usize, k: &Kit) -> El {
    let f = &s.diff.files()[file];
    let (glyph, color) = match f.status {
        FileStatus::Added => (&icons::SYMBOL_ADDED, ADDED),
        FileStatus::Deleted => (&icons::SYMBOL_DELETED, DELETED),
        FileStatus::Renamed | FileStatus::Copied => (&icons::SYMBOL_MOVED, MODIFIED),
        FileStatus::Modified => (&icons::SYMBOL_MODIFIED, MODIFIED),
    };
    let path = |p: &str, color: &str| {
        text(p.to_owned())
            .font(theme::strong(k))
            .color(hex(color))
            .truncate_head()
            .min_w(0.0)
            .shrink()
    };
    let mut bar = row()
        .key("header")
        .w_full()
        .h_full()
        .px(16.0)
        .gap(8.0)
        .items_center()
        .fill(hex(BG))
        .cursor(Cursor::Pointer)
        .expanded(!s.is_folded(file))
        .label(format!(
            "{} {}",
            if s.is_folded(file) {
                "Expand"
            } else {
                "Collapse"
            },
            f.path()
        ))
        .on_press(move |s: &mut State, _: &mut Tx| {
            let folded = s.is_folded(file);
            if s.diff.editing() == Some(file) {
                s.diff.stop_edit();
            }
            s.fold(file, !folded);
        })
        .child(icon(glyph, 16.0).color(hex(color)));
    if let (FileStatus::Renamed | FileStatus::Copied, Some(old)) = (f.status, f.old_path.as_deref())
    {
        bar = bar
            .child(path(old, MUTED).key("old"))
            .child(text("\u{2192}").font(k.ty.ui).color(hex(MUTED)));
    }
    bar = bar
        .child(path(f.path(), TEXT).key("path"))
        .children(staged(s, file, k))
        .child(row().key("space").grow(1.0));
    let code = theme::code_font(k);
    for (sign, count, color) in [
        ("\u{2212}", f.deletions(), DELETED),
        ("+", f.additions(), ADDED),
    ] {
        if count > 0 {
            bar = bar.child(text(format!("{sign}{count}")).font(code).color(hex(color)));
        }
    }
    bar.children(edit::controls(s, file, k))
}

/// Marks a file whose staged changes these are.
fn staged(s: &State, file: usize, k: &Kit) -> Option<El> {
    let change = s.snapshot.changes.get(file);
    let staged = s.commit.is_none() && change.is_some_and(|c| c.staged);
    staged.then(|| {
        row()
            .h(16.0)
            .px(5.0)
            .items_center()
            .radius(4.0)
            .fill(hex(ADDED).alpha(0.2))
            .child(text("Staged").font(k.ty.small).color(hex(ADDED)))
    })
}

/// Unchanged lines between two hunks: a rounded bar, parted at its buttons and, in split mode,
/// where the two sides meet.
fn fold_bar(s: &State, file: usize, gap: usize, k: &Kit) -> El {
    let hidden = s.diff.hidden(file, gap).unwrap_or(0);
    let last = gap == s.diff.files()[file].hunks.len();
    let steps: Vec<(Expand, &'static Icon, f32, String)> = if !s.diff.can_expand(file) {
        Vec::new()
    } else if gap == 0 {
        let label = format!("Show {} more lines above", hidden.min(STEP));
        vec![(Expand::Up, &icons::EXPAND, PI, label)]
    } else if last {
        let label = format!("Show {} more lines below", hidden.min(STEP));
        vec![(Expand::Down, &icons::EXPAND, 0.0, label)]
    } else if hidden <= STEP {
        let label = format!("Show {hidden} hidden lines");
        vec![(Expand::All, &icons::EXPAND_ALL, 0.0, label)]
    } else {
        vec![
            (
                Expand::Down,
                &icons::EXPAND,
                0.0,
                format!("Show {STEP} more lines below"),
            ),
            (
                Expand::Up,
                &icons::EXPAND,
                PI,
                format!("Show {STEP} more lines above"),
            ),
        ]
    };
    let count = if hidden == 1 {
        "1 unmodified line".to_owned()
    } else {
        format!("{hidden} unmodified lines")
    };
    let open = !steps.is_empty();
    let mut bar = row()
        .key("bar")
        .w_full()
        .h(BAR_H)
        .clip_rounded(RADIUS)
        .fill(hex(SEPARATOR));
    if open {
        let halves = steps.len() as f32;
        let h = (BAR_H - LINE * (halves - 1.0)) / halves;
        let buttons = steps.into_iter().map(|(how, glyph, turn, label)| {
            row()
                .key(format!("{how:?}"))
                .w_full()
                .h(h)
                .center()
                .fill(hex(SEPARATOR))
                .hover_group()
                .hover_motion(Anim::INSTANT, Anim::INSTANT)
                .cursor(Cursor::Pointer)
                .label(label)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let how = if tx.mods().shift { Expand::All } else { how };
                    s.diff.request_expand(file, gap, how);
                })
                .child(
                    icon(glyph, 16.0)
                        .icon_rotation(turn)
                        .color(hex(FAINT))
                        .group_color(hex(TEXT)),
                )
        });
        bar = bar
            .child(
                col()
                    .key("buttons")
                    .w(BAR_H)
                    .h(BAR_H)
                    .gap(LINE)
                    .fill(hex(BG))
                    .children(buttons),
            )
            .child(row().key("parting").w(LINE).h(BAR_H).fill(hex(BG)));
    }
    let faint = hex(FAINT);
    let underline = vec![Span::new(0, count.len()).underline(faint)];
    let mut words = row()
        .key("words")
        .grow(1.0)
        .h(BAR_H)
        .px(8.0)
        .items_center()
        .child(
            text(count.clone())
                .font(k.ty.ui)
                .color(faint)
                .group_opacity(1.0, 0.0),
        );
    if open {
        words = words
            .hover_group()
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .cursor(Cursor::Pointer)
            .label(count.clone())
            .on_press(move |s: &mut State, _: &mut Tx| {
                s.diff.request_expand_around(file, gap);
            })
            .child(
                row()
                    .absolute(8.0, 0.0)
                    .h(BAR_H)
                    .center_y()
                    .group_opacity(0.0, 1.0)
                    .a11y_hidden()
                    .child(rich(count, underline).font(k.ty.ui).color(faint)),
            );
    }
    bar = bar.child(words);
    let mut out = row()
        .w_full()
        .px(INSET)
        .pt(if gap == 0 { 0.0 } else { INSET })
        .pb(if last { 0.0 } else { INSET })
        .fill(hex(BG))
        .child(bar);
    if s.diff.mode() == DiffMode::Split && s.diff.single_column(file).is_none() {
        out = out.child(middle());
    }
    DiffView::<State>::sticky_annotation(&s.diff, out)
}

/// A gap in the background's colour where the two sides of a split diff meet.
fn middle() -> El {
    row()
        .key("middle")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .justify_center()
        .a11y_hidden()
        .child(row().w(LINE).h_full().fill(hex(BG)))
}

/// A code line, parted from its line numbers and, in split mode, from the other side, which is
/// striped where it has no such line.
fn line(s: &State, meta: DiffRowMeta, el: El, k: &Kit) -> El {
    let gutter = base(k).annotation_gutter_w(&s.diff, meta.file);
    let cursor = s.diff.cursor().filter(|c| c.file == meta.file);
    // It makes way for the button for a note, which the pointed at and the selected line have.
    let edge = |old: Option<u32>, new: Option<u32>| {
        let here = cursor.is_some_and(|c| match c.at.side {
            Side::Old => old == Some(c.at.line),
            Side::New => new == Some(c.at.line),
        });
        row()
            .absolute(gutter - LINE, 0.0)
            .w(LINE)
            .h_full()
            .fill(hex(BG))
            .group_opacity(if here { 0.0 } else { 1.0 }, 0.0)
    };
    let split = s.diff.mode() == DiffMode::Split && s.diff.single_column(meta.file).is_none();
    let over = row()
        .key("over")
        .absolute(0.0, 0.0)
        .sticky_left(0.0)
        .w_full()
        .h(settings::line_h())
        .a11y_hidden();
    let over = if split {
        let half = |side: Side| {
            let (old, new) = match side {
                Side::Old => (meta.old_line, None),
                Side::New => (None, meta.new_line),
            };
            let half = row().grow(1.0).w(0.0).h_full();
            if old.or(new).is_some() {
                half.child(edge(old, new))
            } else {
                half.child(row().w(gutter - LINE).h_full().fill(hex(EMPTY_GUTTER)))
                    .child(row().w(LINE).h_full())
                    .child(
                        row()
                            .grow(1.0)
                            .w(0.0)
                            .h_full()
                            .clip_soft(0.0)
                            .child(stripes(meta.index)),
                    )
            }
        };
        over.child(half(Side::Old))
            .child(half(Side::New))
            .child(middle())
    } else {
        // The numbers hold still while the code scrolls sideways under them.
        let edge = edge(meta.old_line, meta.new_line);
        over.child(row().sticky_left(0.0).w(gutter).h_full().child(edge))
    };
    let mut out = col()
        .w_full()
        .hover_group()
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .child(el)
        .child(over);
    // The last line of a file stands clear of the next file's header.
    let next = s.diff.row_meta(meta.index + 1).map(|m| m.kind);
    if matches!(next, None | Some(DiffRowKind::FileHeader)) {
        out = out.pb(INSET);
    }
    if let (None, Some(n)) = (s.diff.editing(), meta.new_line) {
        let file = meta.file;
        out = out.on_double_press(move |s: &mut State, tx: &mut Tx| s.edit(file, n, tx));
    }
    if split {
        DiffView::<State>::sticky_annotation(&s.diff, out)
    } else {
        out
    }
}

/// Diagonal stripes 8 points apart, which carry on from one line to the next.
fn stripes(index: usize) -> El {
    const PITCH: f32 = 8.0;
    let phase = (index as f32 * settings::line_h()) % PITCH;
    canvas_with(move |[w, h], _| {
        // A stripe is one point thick, so this wide along the row's edge.
        let thick = std::f32::consts::SQRT_2;
        let mut path = Path::new();
        let mut x = -phase;
        while x < w + h {
            path = path.polygon(vec![
                [x, 0.0],
                [x + thick, 0.0],
                [x + thick - h, h],
                [x - h, h],
            ]);
            x += PITCH;
        }
        Shape::new().fill_path(&path, hex(STRIPE))
    })
    .w_full()
    .h_full()
}
