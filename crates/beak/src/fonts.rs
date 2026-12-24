//! Loads the styles that code is drawn with. Rune by itself loads every one that a family has, and
//! some have dozens, each with thousands of characters.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use rune_text_fonts::fonts::full_faces::add_font;
use rune_text_fonts::fonts::system_fonts::installed_family_files;

/// The weights that text and what is bold have.
const WEIGHTS: [u16; 2] = [400, 600];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Style {
    weight: u16,
    /// 5 is neither condensed nor expanded.
    width: u16,
    italic: bool,
}

/// The style of the font in the file at `path`. None if it isn't a file with one plain font.
fn style(path: &Path) -> Option<Style> {
    let mut file = File::open(path).ok()?;
    let mut head = [0; 12];
    file.read_exact(&mut head).ok()?;
    if head[..4] != [0, 1, 0, 0] && head[..4] != *b"OTTO" {
        return None;
    }
    let mut tables = vec![0; usize::from(u16::from_be_bytes([head[4], head[5]])) * 16];
    file.read_exact(&mut tables).ok()?;
    let tables = || tables.as_chunks::<16>().0.iter();
    // It has every style in it.
    if tables().any(|t| t[..4] == *b"fvar") {
        return None;
    }
    let found = tables().find(|t| t[..4] == *b"OS/2")?;
    let at = u32::from_be_bytes(found[8..12].try_into().ok()?);
    let mut os2 = [0; 64];
    file.seek(SeekFrom::Start(at.into())).ok()?;
    file.read_exact(&mut os2).ok()?;
    let number = |at: usize| u16::from_be_bytes([os2[at], os2[at + 1]]);
    Some(Style {
        weight: number(4),
        width: number(6),
        italic: number(62) & 1 != 0,
    })
}

/// Which of `styles` to load.
fn needed(styles: &[Style]) -> Vec<usize> {
    let mut found = Vec::new();
    for italic in [false, true] {
        for weight in WEIGHTS {
            let of = styles
                .iter()
                .enumerate()
                .filter(|(_, s)| s.italic == italic);
            let best = of.min_by_key(|(_, s)| (s.width.abs_diff(5), s.weight.abs_diff(weight)));
            found.extend(best.map(|(i, _)| i).filter(|i| !found.contains(i)));
        }
    }
    found
}

/// Loads the installed family `name`, and gives the name it then has. None leaves it to Rune, as
/// for a family that isn't installed, or has no more styles than are needed.
pub fn load(name: &str) -> Option<String> {
    let files = installed_family_files(name);
    let styles: Vec<_> = files.iter().map(|f| style(f)).collect::<Option<_>>()?;
    let needed = needed(&styles);
    if needed.len() == files.len() {
        return None;
    }
    let mut named = None;
    for i in needed {
        named = add_font(std::fs::read(&files[i]).ok()?).into_iter().next();
    }
    named
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_two_weights_upright_and_italic() {
        let style = |weight, width, italic| Style {
            weight,
            width,
            italic,
        };
        let all: Vec<_> = [false, true]
            .into_iter()
            .flat_map(|italic| (1..=8).map(move |w| style(w * 100, 5, italic)))
            .collect();
        assert_eq!(needed(&all), [3, 5, 11, 13]);
        assert_eq!(
            needed(&[style(400, 5, false), style(700, 5, false)]),
            [0, 1]
        );
        assert_eq!(needed(&[style(400, 3, false), style(500, 5, false)]), [1]);
        assert!(needed(&[]).is_empty());
    }

    #[test]
    fn reads_no_style_from_other_files() {
        assert_eq!(style(Path::new(file!())), None);
        assert_eq!(style(Path::new("/dev/null")), None);
    }
}
