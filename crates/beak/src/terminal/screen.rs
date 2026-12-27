//! Drawing what is on a terminal's screen.
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color as Ansi, CursorShape, NamedColor};
use rune::{Color, El, Span, col, rich, row, text};
use rune_kit::Kit;

use super::links::Place;
use super::session::Session;
use crate::settings;
use crate::theme::{self, PANEL, hex};

const FOREGROUND: &str = "#bcbcbc";
/// Those of `pierre-dark`, but for the bright black: there it is the background, and shells write
/// their suggestions in it.
const COLORS: [&str; 16] = [
    "#171717", "#ff2e3f", "#0dbe4e", "#ffca00", "#009fff", "#e130ac", "#08c0ef", "#bcbcbc",
    "#737373", "#ff2e3f", "#86c427", "#ffca00", "#009fff", "#e130ac", "#08c0ef", "#fafafa",
];

/// The colour with this number, or that of the text, the background or the cursor.
pub fn rgb(index: usize) -> (u8, u8, u8) {
    let hex = match index {
        0..16 => COLORS[index],
        // Six steps of each of red, green and blue.
        16..232 => {
            let at = index - 16;
            let step = |i: usize| if i == 0 { 0 } else { 55 + 40 * i as u8 };
            return (step(at / 36), step(at / 6 % 6), step(at % 6));
        }
        232..=255 => {
            let gray = 8 + 10 * (index - 232) as u8;
            return (gray, gray, gray);
        }
        257 => PANEL,
        _ => FOREGROUND,
    };
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
    (part(1), part(3), part(5))
}

fn color(of: Ansi, bold: bool) -> Color {
    let index = match of {
        Ansi::Spec(c) => return Color::srgb_u8(c.r, c.g, c.b),
        Ansi::Indexed(i) => usize::from(i),
        Ansi::Named(NamedColor::Background) => 257,
        Ansi::Named(NamedColor::Foreground) if bold => 15,
        // The dim ones are drawn faint, not in another colour.
        Ansi::Named(name) => name as usize,
    };
    let (r, g, b) = rgb(index);
    Color::srgb_u8(r, g, b)
}

/// How a cell looks, apart from its character.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    color: Color,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

/// Neighbouring cells that are drawn as one text.
struct Run {
    column: usize,
    text: String,
    looks: Vec<(usize, Look)>,
}

/// Whether the font has `c` exactly one cell wide, so that what follows it stays in its column.
fn fits(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{a1}'..='\u{17f}' | '\u{2500}'..='\u{259f}')
}

#[derive(Default)]
struct Line {
    runs: Vec<Run>,
    /// From one column to before another.
    fills: Vec<(usize, usize, Color)>,
    /// The next character starts a run of its own.
    broken: bool,
}

impl Line {
    fn fill(&mut self, column: usize, width: usize, color: Color) {
        match self.fills.last_mut() {
            Some((_, end, c)) if *end == column && *c == color => *end += width,
            _ => self.fills.push((column, column + width, color)),
        }
    }

    fn put(&mut self, column: usize, cell: &Cell, look: Look) {
        let blank = cell.c == ' ' && !look.underline && !look.strike;
        let alone = !fits(cell.c) || cell.extra.is_some();
        if alone || self.broken || self.runs.is_empty() {
            if blank {
                return;
            }
            self.runs.push(Run {
                column,
                text: String::new(),
                looks: Vec::new(),
            });
        }
        self.broken = alone;
        let Some(run) = self.runs.last_mut() else {
            return;
        };
        // The colour of a space can't be seen, but the line under the word before it must end.
        let same = |l: &Look| *l == look || blank && !l.underline && !l.strike;
        if !run.looks.last().is_some_and(|(_, l)| same(l)) {
            run.looks.push((run.text.len(), look));
        }
        run.text.push(cell.c);
        run.text.extend(cell.zerowidth().into_iter().flatten());
    }
}

fn draw_run(run: &Run, y: f32, k: &Kit) -> Option<El> {
    let content = run.text.trim_end();
    let content = match run.looks.last() {
        Some((_, l)) if l.underline || l.strike => run.text.as_str(),
        _ => content,
    };
    let first = run.looks.first()?.1;
    let ends = run.looks.iter().skip(1).map(|(at, _)| *at);
    let ends = ends.chain([content.len()]);
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    for ((start, look), end) in run.looks.iter().zip(ends) {
        let mut span = Span::new(*start, end).color(look.color);
        if look.bold {
            span = span.bold();
        }
        span.italic = look.italic;
        span.underline = look.underline.then_some(look.color);
        spans.push(span);
        if look.strike {
            strikes.push((*start, end, Some(look.color)));
        }
    }
    let mut font = theme::code_font(k);
    font.line_height = settings::cell_h();
    let mut el = rich(content.to_owned(), spans)
        .font(font)
        .color(first.color)
        .nowrap()
        .absolute(run.column as f32 * settings::char_w(), y);
    if !strikes.is_empty() {
        el = el.strikes(strikes);
    }
    Some(el)
}

/// The screen of `session`. `preedit` is what the input method is putting together at the cursor.
/// The link at `link` is underlined.
pub fn draw(session: &Session, focused: bool, preedit: &str, link: Option<Place>, k: &Kit) -> El {
    let term = session.term.lock();
    let content = term.renderable_content();
    let scrolled = content.display_offset as i32;
    let shape = match content.cursor.shape {
        _ if !content.mode.contains(TermMode::SHOW_CURSOR) => CursorShape::Hidden,
        CursorShape::Block if !focused || !preedit.is_empty() => CursorShape::HollowBlock,
        shape => shape,
    };
    let cursor = content.cursor.point;
    let selected: Option<SelectionRange> = content.selection;
    let background = hex(PANEL);

    let mut lines: Vec<Line> = Vec::new();
    lines.resize_with(session.size.lines, Line::default);
    let mut cursor_width = 1;
    for indexed in content.display_iter {
        let (point, cell) = (indexed.point, indexed.cell);
        let Some(line) = usize::try_from(point.line.0 + scrolled)
            .ok()
            .and_then(|i| lines.get_mut(i))
        else {
            continue;
        };
        let flags = cell.flags;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let width = if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        let mut fore = color(cell.fg, flags.contains(Flags::BOLD));
        let mut back = color(cell.bg, false);
        if flags.contains(Flags::INVERSE) {
            (fore, back) = (back, fore);
        }
        if flags.contains(Flags::DIM) {
            fore = fore.alpha(0.6);
        }
        if selected.is_some_and(|s| s.contains(point)) {
            back = hex("#264f78");
        }
        if point == cursor {
            cursor_width = width;
            if shape == CursorShape::Block {
                fore = background;
                back = hex(FOREGROUND);
            }
        }
        if flags.contains(Flags::HIDDEN) {
            fore = back;
        }
        if back != background {
            line.fill(point.column.0, width, back);
        }
        let look = Look {
            color: fore,
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES)
                || link.is_some_and(|(from, to)| from <= point && point <= to),
            strike: flags.contains(Flags::STRIKEOUT),
        };
        line.put(point.column.0, cell, look);
    }
    drop(term);

    let mut out = col()
        .w(session.size.columns as f32 * settings::char_w())
        .h(session.size.lines as f32 * settings::cell_h());
    for (i, line) in lines.iter().enumerate() {
        let y = i as f32 * settings::cell_h();
        for (from, to, color) in &line.fills {
            out = out.child(
                row()
                    .absolute(*from as f32 * settings::char_w(), y)
                    .w((to - from) as f32 * settings::char_w())
                    .h(settings::cell_h())
                    .fill(*color),
            );
        }
        for run in &line.runs {
            out = out.children(draw_run(run, y, k));
        }
    }
    let line = cursor.line.0 + scrolled;
    if (0..session.size.lines as i32).contains(&line) {
        let (x, y) = (
            cursor.column.0 as f32 * settings::char_w(),
            line as f32 * settings::cell_h(),
        );
        let width = cursor_width as f32 * settings::char_w();
        let color = hex(FOREGROUND);
        let caret = match shape {
            CursorShape::Beam => row().w(1.5).fill(color),
            CursorShape::Underline => row().w(width).child(
                row()
                    .absolute(0.0, settings::cell_h() - 2.0)
                    .w(width)
                    .h(2.0)
                    .fill(color),
            ),
            CursorShape::HollowBlock => row().w(width).border(1.0, color),
            CursorShape::Block | CursorShape::Hidden => row().w(width),
        };
        let mut caret = caret.key("caret").absolute(x, y).h(settings::cell_h());
        if focused {
            caret = caret.ime_cursor();
        }
        out = out.child(caret);
        if !preedit.is_empty() {
            let mut font = theme::code_font(k);
            font.line_height = settings::cell_h();
            out = out.child(
                text(preedit.to_owned())
                    .font(font)
                    .color(color)
                    .nowrap()
                    .absolute(x, y)
                    .fill(hex(theme::SEPARATOR)),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_by_number() {
        assert_eq!(rgb(1), (0xff, 0x2e, 0x3f));
        assert_eq!(rgb(16), (0, 0, 0));
        assert_eq!(rgb(196), (255, 0, 0));
        assert_eq!(rgb(231), (255, 255, 255));
        assert_eq!(rgb(255), (238, 238, 238));
        assert_eq!(rgb(257), (0x17, 0x17, 0x17));
    }

    #[test]
    fn characters_that_may_not_fit_stand_alone() {
        let look = Look {
            color: hex(FOREGROUND),
            bold: false,
            italic: false,
            underline: false,
            strike: false,
        };
        let mut line = Line::default();
        for (i, c) in "  ab 漢 c ".chars().enumerate() {
            let cell = Cell {
                c,
                ..Cell::default()
            };
            line.put(i, &cell, look);
        }
        let runs: Vec<_> = line.runs.iter().map(|r| (r.column, &*r.text)).collect();
        assert_eq!(runs, [(2, "ab "), (5, "漢"), (7, "c ")]);
    }
}
