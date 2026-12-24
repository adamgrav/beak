//! Pictures: before and after next to each other in the diff, or the open file by itself.
use std::sync::Arc;

use repo::Change;
use rune::image::Image;
use rune::{Color, Cursor, El, Tx, col, row, text};
use rune_kit::Kit;

use crate::State;
use crate::theme::{ADDED, DELETED, MUTED, PANEL, SEPARATOR, hex};

const PADDING: f32 = 24.0;
const GAP: f32 = 24.0;
/// The most room that a picture takes in the diff.
const HEIGHT: f32 = 480.0;
const CAPTION_H: f32 = 28.0;

fn bytes(n: u64) -> String {
    match n {
        0..1000 => format!("{n} bytes"),
        1000..1_000_000 => format!("{:.1} KB", n as f64 / 1e3),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}

/// How much smaller the pictures of these sizes have to be, all alike, for each to fit in `room`.
fn scale(sizes: impl Iterator<Item = [u32; 2]>, room: [f32; 2]) -> f32 {
    let fits = |[w, h]: [u32; 2]| (room[0] / w.max(1) as f32).min(room[1] / h.max(1) as f32);
    sizes.map(fits).fold(1.0, f32::min).max(0.0)
}

/// A picture at `scale`, which a press shows as large as the window allows.
fn picture(image: &Image, name: &str, key: &'static str, scale: f32, border: Color) -> El {
    let Some([w, h]) = image.size() else {
        return col().key(key);
    };
    let shown = (image.clone(), name.to_owned());
    // Around the picture, not over its edges.
    col()
        .fill(hex(PANEL))
        .border(1.0, border)
        .padding(1.0)
        .child(
            row()
                .key(key)
                .role("image")
                .label(name.to_owned())
                .w((w as f32 * scale).max(1.0))
                .h((h as f32 * scale).max(1.0))
                .pixels(image.pixels())
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State, _: &mut Tx| s.enlarged = Some(shown.clone())),
        )
}

impl State {
    /// What `file` of the diff was made from.
    pub fn change(&self, file: usize) -> Option<&Change> {
        let changes = match &self.commit {
            Some(shown) => &shown.changes,
            None => &self.snapshot.changes,
        };
        changes.get(file)
    }
}

/// `file` of the diff before and after, if it is a picture.
pub fn compared(s: &State, file: usize, width: f32, k: &Kit) -> Option<El> {
    let change = s.change(file)?;
    let sides = [
        ("Before", DELETED, change.pictures[0].as_ref()),
        ("After", ADDED, change.pictures[1].as_ref()),
    ];
    let sides: Vec<(&'static str, &str, &Arc<[u8]>, Image)> = sides
        .into_iter()
        .filter_map(|(name, color, bytes)| Some((name, color, bytes?, s.images.of(bytes?)?)))
        .collect();
    if sides.is_empty() {
        return None;
    }
    let count = sides.len() as f32;
    let room = width - 2.0 * PADDING - (count - 1.0) * GAP;
    let room = [(room / count - 4.0).max(1.0), HEIGHT];
    let scale = scale(sides.iter().filter_map(|s| s.3.size()), room);
    let sides = sides.into_iter().map(|(name, color, data, image)| {
        let about = match (image.size(), image.error()) {
            (Some([w, h]), _) => {
                let len = bytes(data.len() as u64);
                format!("{name}   {w} \u{d7} {h}   {len}")
            }
            (None, Some(_)) => format!("{name}   This picture can\u{2019}t be read."),
            (None, None) => name.to_owned(),
        };
        let label = format!("{}, {}", change.path, name.to_lowercase());
        col()
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .items_center()
            .child(picture(&image, &label, name, scale, hex(color).alpha(0.6)))
            .child(
                row()
                    .h(CAPTION_H)
                    .items_center()
                    .child(text(about).font(k.ty.ui).color(hex(MUTED))),
            )
    });
    let row = row()
        .key("pictures")
        .w_full()
        .px(PADDING)
        .pt(16.0)
        .pb(8.0)
        .gap(GAP)
        .items_end()
        .children(sides);
    Some(row)
}

/// The picture in the file at `path`, in the middle of a room of this size.
pub fn alone(s: &State, path: &str, [width, height]: [f32; 2], k: &Kit) -> El {
    let page = col().w_full().h(height).center();
    let Some(image) = s.images.get(&s.edits.root.join(path)) else {
        return page;
    };
    if image.error().is_some() {
        let note = text("This picture can\u{2019}t be read.");
        return page.child(note.font(k.ty.ui).color(hex(MUTED)));
    }
    let Some([w, h]) = image.size() else {
        return page;
    };
    let room = [width - 2.0 * PADDING, height - 2.0 * PADDING - CAPTION_H];
    let scale = scale(std::iter::once([w, h]), room.map(|r| r.max(1.0)));
    let about = text(format!("{w} \u{d7} {h}")).font(k.ty.ui);
    let about = row()
        .h(CAPTION_H)
        .items_center()
        .child(about.color(hex(MUTED)));
    page.child(picture(&image, path, "picture", scale, hex(SEPARATOR)))
        .child(about)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_both_smaller_alike() {
        let sizes = [[100, 100], [400, 100]];
        assert_eq!(scale(sizes.into_iter(), [200.0, 200.0]), 0.5);
        assert_eq!(scale(sizes.into_iter(), [900.0, 900.0]), 1.0);
        assert_eq!(scale(std::iter::once([0, 0]), [9.0, 9.0]), 1.0);
        assert_eq!([bytes(12), bytes(4200)], ["12 bytes", "4.2 KB"]);
    }
}
