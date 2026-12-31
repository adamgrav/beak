//! The diffs, with the headers, fold bars and stripes of `@pierre/diffs`.
use std::cell::Cell;
use std::f32::consts::{PI, SQRT_2};
use std::sync::LazyLock;

use rune::{Anim, Cursor, El, Icon, Pixels, PixelsWrap, Span, Tx, col, icon, rich, row, text};
use rune_kit::Kit;
use rune_kit::diff::{
    DiffMode, DiffRowKind, DiffRowMeta, DiffView, Expand, FileStatus, FoldRow, Side,
};

use crate::buffers::Buffer;
use crate::theme::{
    self, ADDED, BG, DELETED, EMPTY_GUTTER, FAINT, MODIFIED, MUTED, SEPARATOR, STRIPE, TEXT, hex,
};
use crate::{State, blocks, diff_tabs, edit, icons, pages, pictures, review, settings};

/// How high the header of a file is, as Rune has it.
pub const HEADER_H: f32 = 44.0;
const INSET: f32 = 8.0;
const RADIUS: f32 = 6.0;
const LINE: f32 = 2.0;
const BAR_H: f32 = 32.0;
/// How many lines a press on a fold bar opens, as Rune's own does.
const STEP: u32 = 20;

/// How high the bar in place of the unchanged lines before hunk `gap` is, with the room around it.
pub fn gap_h(gap: usize) -> f32 {
    BAR_H + if gap == 0 { INSET } else { 2.0 * INSET }
}

fn base(k: &Kit) -> DiffView<State> {
    DiffView::new(|s: &State| &s.diff, |s: &mut State| &mut s.diff).look(theme::look(k))
}

/// The diffs, in a column of this width.
///
/// Each tab keeps its own position in the shared diff viewer.
pub fn changes(s: &State, width: f32, b: &Buffer, k: &Kit) -> El {
    let (x, y) = (b.scroll_x.clone(), b.scroll.clone());
    let (header_kit, row_kit) = (k.clone(), k.clone());
    let (find_kit, note_kit) = (k.clone(), k.clone());
    // Consecutive rows generally belong to the same file.
    let gutters = base(k);
    let last = Cell::new((usize::MAX, 0.0));
    let line_h = settings::line_h();
    base(k)
        .syntax_theme(theme::syntax(k))
        .fold_row(FoldRow::LineInfo)
        .scroll_bar(true)
        .on_scroll_offset(move |at| {
            x.set(at.offset[0].max(0.0));
            y.set(at.offset[1].max(0.0));
        })
        .on_edit(State::on_edit)
        .on_comment(|s: &mut State, lines, _: &mut Tx| s.write_note(lines))
        .annotation(move |s: &State, a| review::under(s, a, width, &note_kit))
        .text_highlights(move |s: &State, file, at| {
            s.diff_find.highlights(&s.diff, file, at, &find_kit)
        })
        .file_header(move |s: &State, file, _| header(s, file, width, &header_kit))
        .row_estimates(s.diff.keys_rev(), estimate_row)
        .decorate_row(move |s: &State, meta, el| match meta.kind {
            DiffRowKind::Gap(gap) => fold_bar(s, meta.file, gap, &row_kit),
            DiffRowKind::Line => {
                let (file, mut gutter) = last.get();
                if file != meta.file {
                    gutter = gutters.annotation_gutter_w(&s.diff, meta.file);
                    last.set((meta.file, gutter));
                }
                blocks::hovered(s, meta, line(s, meta, el, width, gutter, line_h))
            }
            DiffRowKind::FileNote if s.is_page(meta.file) => pages::view(s, meta.file, &row_kit)
                .map_or(el, |p| DiffView::<State>::sticky_annotation(&s.diff, p)),
            DiffRowKind::FileNote => pictures::compared(s, meta.file, width, &row_kit)
                .or_else(|| unread(s, meta.file, &row_kit))
                .map_or(el, |p| DiffView::<State>::sticky_annotation(&s.diff, p)),
            _ => el,
        })
        .build(s, k)
}

/// Jumping past a boundary before it has mounted should land on the same line
/// as scrolling through it. Leave variable content like previews to layout.
fn estimate_row(s: &State, index: usize) -> Option<f32> {
    let meta = s.diff.row_meta(index)?;
    match meta.kind {
        DiffRowKind::FileHeader => Some(HEADER_H),
        DiffRowKind::Gap(gap) => {
            let last = gap == s.diff.files().get(meta.file)?.hunks.len();
            Some(gap_h(gap) - if last { INSET } else { 0.0 })
        }
        DiffRowKind::Line => {
            let next = s.diff.row_meta(index + 1).map(|row| row.kind);
            matches!(next, None | Some(DiffRowKind::FileHeader)).then(|| settings::line_h() + INSET)
        }
        DiffRowKind::FileNote if s.is_page(meta.file) => pages::estimate(s, meta.file),
        DiffRowKind::FileNote => {
            let c = s.change(meta.file)?;
            if c.pictures.iter().any(Option::is_some) {
                return None;
            }
            let unread = unread_reason(s, meta.file).is_some();
            Some(if unread { HEADER_H } else { 40.0 })
        }
    }
}

fn header(s: &State, file: usize, width: f32, k: &Kit) -> El {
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
    let bar = row()
        .key("header")
        .w_full()
        .h_full()
        .px(16.0)
        .gap(8.0)
        .items_center()
        .fill(hex(BG));
    // With nothing below it, a single file would only be in the way folded.
    let bar = if s.one_file() {
        bar
    } else {
        let does = if s.is_folded(file) {
            "Expand"
        } else {
            "Collapse"
        };
        bar.cursor(Cursor::Pointer)
            .expanded(!s.is_folded(file))
            .label(format!("{does} {}", f.path()))
            .on_press(move |s: &mut State, _: &mut Tx| {
                let folded = s.is_folded(file);
                if s.diff.editing() == Some(file) {
                    s.diff.stop_edit();
                }
                s.fold(file, !folded);
            })
    };
    let mut bar = bar.child(icon(glyph, 16.0).color(hex(color)));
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
    bar.children(diff_tabs::steps(s, width, k))
        .children(edit::controls(s, file, k))
}

fn unread_reason(s: &State, file: usize) -> Option<&'static str> {
    let c = s.change(file).filter(|c| c.binary)?;
    c.locked.filter(|_| {
        let committed = s.viewed_commit().is_some_and(|c| c.against.is_none());
        !committed && !c.staged && !c.is_not_text()
    })
}

/// Says why a file does not show that may well be text.
fn unread(s: &State, file: usize, k: &Kit) -> Option<El> {
    let why = unread_reason(s, file)?;
    let why = format!("Not shown, because {why}.");
    let why = text(why).font(k.ty.ui).color(hex(MUTED));
    let row = row().w_full().h(HEADER_H).px(16.0).items_center();
    Some(row.child(why))
}

/// Marks a file whose staged changes these are.
fn staged(s: &State, file: usize, k: &Kit) -> Option<El> {
    let staged = s.viewed_commit().is_none() && s.change(file).is_some_and(|c| c.staged);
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
/// striped where it has no such line. Each line in view has these parts, so they are as few as can be.
fn line(s: &State, meta: DiffRowMeta, el: El, width: f32, gutter: f32, line_h: f32) -> El {
    let cursor = s.diff.cursor().filter(|c| c.file == meta.file);
    let part = |key: &str, x: f32, w: f32| {
        let part = row().key(key).absolute(x, 0.0).w(w);
        part.h(line_h).a11y_hidden()
    };
    // It makes way for the button for a note, which the pointed at and the selected line have.
    let edge = |key: &str, x: f32, old: Option<u32>, new: Option<u32>| {
        let here = cursor.is_some_and(|c| match c.at.side {
            Side::Old => old == Some(c.at.line),
            Side::New => new == Some(c.at.line),
        });
        part(key, x + gutter - LINE, LINE)
            .fill(hex(BG))
            .group_opacity(if here { 0.0 } else { 1.0 }, 0.0)
    };
    let split = s.diff.mode() == DiffMode::Split && s.diff.single_column(meta.file).is_none();
    let mut out = col()
        .w_full()
        .hover_group()
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .child(el);
    if split {
        let half = width / 2.0;
        // Held in place as the line is, or the line would cover it.
        let mut over = part("over", 0.0, width).sticky_left(0.0);
        for (keys, x, old, new) in [
            (["old", "no old", "old stripes"], 0.0, meta.old_line, None),
            (["new", "no new", "new stripes"], half, None, meta.new_line),
        ] {
            over = if old.or(new).is_some() {
                over.child(edge(keys[0], x, old, new))
            } else {
                let room = (half - gutter).max(0.0);
                over.child(part(keys[1], x, gutter - LINE).fill(hex(EMPTY_GUTTER)))
                    .child(striped(part(keys[2], x + gutter, room), meta.index, line_h))
            };
        }
        // Where the two sides meet.
        let middle = part("middle", half - LINE / 2.0, LINE).fill(hex(BG));
        out = out.child(over.child(middle));
    } else {
        // The numbers hold still while the code scrolls sideways under them.
        let edge = edge("edge", 0.0, meta.old_line, meta.new_line);
        out = out.child(edge.sticky_left(gutter - LINE));
    }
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

/// Draws diagonal stripes 8 points apart on `el`, which carry on from one line to the next.
fn striped(el: El, index: usize, line_h: f32) -> El {
    const PITCH: f32 = 8.0;
    /// One picture that repeats, which is quicker than to draw each stripe. Two pixels a point.
    static TILE: LazyLock<Pixels> = LazyLock::new(|| {
        const SIDE: u32 = 16;
        let alpha = |x, y| (covered(x + y, SIDE) * 255.0).round() as u8;
        let pixels = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
        let rgba = pixels.flat_map(|(x, y)| [255, 255, 255, alpha(x, y)]);
        Pixels::from_rgba(SIDE, SIDE, rgba.collect())
    });
    let phase = (index as f32 * line_h) % PITCH;
    el.pixels_wrap(&TILE, [-phase, 0.0, PITCH, PITCH], PixelsWrap::Repeat)
        .pixels_tint(hex(STRIPE))
}

/// How much a stripe, one point thick, covers of the pixels on a `diagonal` of the tile.
fn covered(diagonal: u32, side: u32) -> f32 {
    // Of a pixel, what lies before a line across it that is at `t` along its top edge.
    let before = |t: f32| match t.clamp(0.0, 2.0) {
        t if t < 1.0 => t * t / 2.0,
        t => 1.0 - (2.0 - t).powi(2) / 2.0,
    };
    let stripes = [0, side, 2 * side].map(|start| start as f32 - diagonal as f32);
    let cover = stripes.map(|at| before(at + 2.0 * SQRT_2) - before(at));
    cover.iter().sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulate::Scene;

    fn story(title: &str, v: &str) -> String {
        (1..=50)
            .map(|j| format!("## {title} {j:02}\n\nThe {v} crossing.\n\n"))
            .collect()
    }

    #[test]
    fn markdown_has_a_separate_row_before_it_scrolls_into_view() {
        let mut scene = Scene::new("unvisited-pages");

        scene.write("a.rs", &"// previous\n".repeat(400));
        scene.write("b.md", &story("Amber", "previous"));
        scene.commit("base");
        scene.write("a.rs", &"// next\n".repeat(400));
        scene.write("b.md", &story("Amber", "next"));
        scene.work();
        scene.run(|s, tx| {
            s.open_diff(diff_tabs::View::all(None), true, tx);
            s.show_pages(true);
        });

        let heights = |s: &State| {
            (0..s.diff.row_count())
                .filter(|&i| s.diff.row_meta(i).unwrap().file == 1)
                .map(|i| estimate_row(s, i))
                .collect::<Vec<_>>()
        };
        // One 28-pt heading with a 7-pt rule, plus a paragraph and spacing.
        // The first heading has 8 points above it instead of 24.
        let open = [Some(44.0), Some(48.0 + 50.0 * 94.0 - 16.0)];
        assert_eq!(heights(&scene.rt.state), open);
        let rev = scene.rt.state.diff.keys_rev();
        scene.run(|s, tx| s.toggle_reviewed(1, tx));
        assert_ne!(scene.rt.state.diff.keys_rev(), rev);
        assert_eq!(heights(&scene.rt.state), [Some(44.0)]);
        scene.run(|s, tx| s.toggle_reviewed(1, tx));
        assert_eq!(heights(&scene.rt.state), open);
        scene.run(|s, _| s.show_pages(false));
        assert!(heights(&scene.rt.state).len() > 2);
        scene.run(|s, _| s.show_pages(true));
        assert_eq!(heights(&scene.rt.state), open);
    }

    #[test]
    fn marking_a_tall_page_immediately_reveals_its_neighbor() {
        let mut scene = Scene::new("folded-pages");

        let files = ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md"];
        for file in files {
            scene.write(file, &story(file, "previous"));
        }
        scene.commit("base");
        for file in files {
            scene.write(file, &story(file, "next"));
        }
        scene.work();
        scene.run(|s, tx| {
            s.open_diff(diff_tabs::View::all(None), true, tx);
            s.show_pages(true);
        });
        for _ in 0..12 {
            scene.frames();
        }
        for y in [7250.0, 0.0] {
            scene.run(move |_, tx| tx.scroll_to_instant("diff/scroll-scroll-area/scroll", 0.0, y));
            for _ in 0..6 {
                scene.frames();
            }
        }
        scene
            .rt
            .try_click_by_role("button", "Mark a.md as reviewed")
            .unwrap();
        for _ in 0..5 {
            scene.frames();
        }
        let rows = scene.rt.elements();
        let top = |label: &str| {
            rows.iter()
                .find(|e| !e.exiting && e.label.as_deref() == Some(label))
                .unwrap_or_else(|| panic!("missing {label}"))
                .rect[1]
        };
        let gap = top("Collapse b.md") - top("Expand a.md");
        assert!(
            (gap - HEADER_H).abs() <= 0.1,
            "next header {gap} points down"
        );
    }

    #[test]
    fn unvisited_file_boundaries_use_their_decorated_heights() {
        let mut scene = Scene::new("unvisited-file-heights");
        let text = |line: &str| {
            format!(
                "{}{}\n{}",
                "before\n".repeat(12),
                line,
                "after\n".repeat(15)
            )
        };
        scene.write("a.txt", &text("old"));
        scene.write("b.txt", "old\n");
        scene.commit("base");
        scene.write("a.txt", &text("new"));
        scene.write("b.txt", "new\n");
        scene.work();
        scene.run(|s, tx| s.open_diff(diff_tabs::View::all(None), true, tx));

        let state = &scene.rt.state;
        let diff = &state.diff;
        assert_eq!(diff.files().len(), 2);
        let special: Vec<_> = (0..diff.row_count())
            .filter_map(|i| estimate_row(state, i))
            .collect();
        assert_eq!(special, [44.0, 40.0, 40.0, 44.0, settings::line_h() + 8.0]);
        assert_eq!(estimate_row(state, diff.row_count()), None);
    }
}
