//! Tables on a Markdown page, to edit a cell at a time.
use std::ops::Range;

use rune::{
    Cursor, El, GridTrack, Key, KeyEvent, PointerPress, PopupItem, PopupMenu, TextEdit, TextStyle,
    Tx, col, icon, row, text_input,
};
use rune_kit::Kit;
use rune_kit::headless::TextField;

use crate::buffers::Buffer;
use crate::live::Page;
use crate::markdown::{self, LINE, RULES, WIDTH};
use crate::table::{Align, Table, difference};
use crate::theme::{self, MUTED, PANEL, TEXT, hex};
use crate::{State, icons};

const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 6.0;
/// How wide the buttons are that add a column or a row, which lie outside the table.
const RAIL: f32 = 18.0;
const RAIL_GAP: f32 = 4.0;
/// Up and Down leave a cell this short at once, as it takes up one line.
const SHORT: usize = 24;

/// The cell that is being edited.
pub struct Editing {
    /// Where its table starts.
    table: usize,
    row: usize,
    col: usize,
    pub edit: TextEdit,
    /// The table's source before the cell was changed, and as it is now.
    before: String,
    now: String,
}

impl Editing {
    /// Whether `text` still has the table that it was made for.
    fn holds(&self, text: &str) -> bool {
        text.get(self.table..)
            .is_some_and(|rest| rest.starts_with(&self.now))
    }
}

/// Where the caret goes in a cell.
#[derive(Clone, Copy)]
pub enum Place {
    Start,
    End,
    At(usize),
}

/// A change to a table that is made from its menu or its buttons.
#[derive(Clone, Copy)]
enum Change {
    AddRow(usize),
    AddColumn(usize),
    MoveRow(usize, usize),
    MoveColumn(usize, usize),
    Align(usize, Align),
    RemoveRow(usize),
    RemoveColumn(usize),
}

/// The table in `block`, if that is where `text` has one.
fn table_in(text: &str, block: &Range<usize>) -> Option<Table> {
    Table::parse(text.get(block.clone())?)
}

/// Whether a cell would be read as a list or a heading by itself.
fn block_mark(cell: &str) -> bool {
    let first = cell.split(' ').next().unwrap_or_default();
    let number = first.trim_end_matches(['.', ')']);
    let numbered = number != first && number.bytes().all(|b| b.is_ascii_digit());
    numbered
        || matches!(first, "-" | "*" | "+")
        || ["#", ">", "```", "~~~", "---", "***", "___", "==="]
            .iter()
            .any(|s| cell.starts_with(s))
}

/// The source of a cell by itself, with the links by name, in one string.
fn cell_source(cell: &str, names: &str) -> String {
    let mut source = String::with_capacity(cell.len() + 5 + names.len());
    if block_mark(cell) {
        source.push('\u{200b}');
    }
    source.push_str(cell);
    source.push_str("\n\n");
    source.push_str(names);
    source
}

pub struct Shown<'a> {
    /// The table's place in the text, and its key.
    pub block: Range<usize>,
    pub key: &'a str,
    /// Where the links by name in the text lead.
    pub names: &'a str,
}

/// The table at `shown.block`, with a text field in the cell being edited.
pub fn view(s: &State, b: &Buffer, shown: &Shown, k: &Kit) -> Option<El> {
    let table = table_in(&b.edit.text, &shown.block)?;
    let editing = b.cell.as_ref().filter(|c| c.table == shown.block.start);
    let editing = editing.filter(|c| c.holds(&b.edit.text));
    let (rows, columns) = (table.rows(), table.columns());
    let free = b.locked.is_none();
    let body_font = TextStyle {
        size: 14.0,
        line_height: 23.0,
        weight: 400.0,
        ..k.ty.ui
    };
    let header_font = TextStyle {
        weight: 600.0,
        ..body_font
    };
    let header_style = markdown::style(k).body_font(header_font);
    let mut grid = col()
        .key("grid")
        .role("table")
        .grid_columns(&vec![GridTrack::auto(); columns])
        .border(1.0, hex(LINE))
        .radius(6.0);
    for r in 0..rows {
        for c in 0..columns {
            let active = editing.filter(|e| (e.row, e.col) == (r, c));
            let key = format!("{}-{r}-{c}", shown.key);
            let source = table.cell(r, c);
            let font = if r == 0 { header_font } else { body_font };
            let inside = match active {
                Some(e) => field(b.id, e, s.caret.blinks(), font, table.align(c), k),
                None if source.is_empty() => row().h(font.line_height),
                None => {
                    let source = cell_source(&source, shown.names);
                    let reads = markdown::reader(s, &b.path, &source, k);
                    let reads = if r == 0 {
                        reads.style(header_style.clone())
                    } else {
                        reads
                    };
                    col().min_w(0.0).shrink().child(reads.build(k))
                }
            };
            let sides = [
                0.0,
                f32::from(c + 1 < columns),
                f32::from(r + 1 < rows),
                0.0,
            ];
            let cell = row()
                .key(key.clone())
                .role(if r == 0 { "columnheader" } else { "cell" })
                .w_full()
                .min_w(48.0)
                .min_h(font.line_height + 2.0 * PAD_Y)
                .px(PAD_X)
                .py(PAD_Y)
                .border_sides(sides, hex(RULES))
                .child(inside);
            let cell = match table.align(c) {
                Align::None | Align::Left => cell,
                Align::Center => cell.justify_center(),
                Align::Right => cell.justify_end(),
            };
            let block = shown.block.clone();
            let cell = if !free {
                cell
            } else {
                let under = block.clone();
                cell.cursor(Cursor::Text)
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        s.press_cell(under.clone(), [r, c], key.clone(), tx);
                    })
                    .on_secondary_press(move |s: &mut State, at, tx| {
                        s.table_menu(block.clone(), [r, c], at, tx);
                    })
            };
            grid = grid.child(cell.grid_place(c, 1, r, 1));
        }
    }
    let rail = |name: &str, change: Change| {
        let block = shown.block.clone();
        row()
            .key(name.to_owned())
            .role("button")
            .label(name.to_owned())
            .center()
            .radius(4.0)
            .fill(hex(PANEL))
            .border(1.0, hex(RULES))
            .cursor(Cursor::Pointer)
            .group_opacity(0.0, 1.0)
            .child(icon(&icons::PLUS, 12.0).color(hex(MUTED)))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.change_table(block.clone(), change, tx);
            })
    };
    let around = col()
        .hover_group()
        .max_w(WIDTH - RAIL - RAIL_GAP)
        .child(grid);
    let around = if free {
        let out = -RAIL - RAIL_GAP;
        let right = rail("Add column", Change::AddColumn(columns))
            .w(RAIL)
            .h_full();
        let below = rail("Add row", Change::AddRow(rows)).h(RAIL - 4.0).w_full();
        around
            .child(right.pin(None, Some(0.0), Some(out), None))
            .child(below.pin(Some(0.0), None, None, Some(out + 4.0)))
    } else {
        around
    };
    Some(row().key(shown.key.to_owned()).w_full().child(around))
}

fn field(id: u32, e: &Editing, blinks: bool, font: TextStyle, align: Align, k: &Kit) -> El {
    let area = text_input(&e.edit, font)
        .caret_blink(blinks)
        .key("cell")
        .label("Cell")
        .color(hex(TEXT))
        .caret(hex(TEXT), k.selection())
        .w_full()
        .align(match align {
            Align::None | Align::Left => rune::Align::Start,
            Align::Center => rune::Align::Center,
            Align::Right => rune::Align::End,
        })
        .wrap_anywhere();
    // As the rest of the page: marks show where the caret is.
    let page = Page::new(&e.edit.text, k);
    let area = if page.is_prose() {
        let (gone, other) = page.hidden(Some(e.edit.range()));
        area.conceal(gone)
            .replace_ranges(other)
            .spans(page.spans())
            .strikes(page.strikes())
    } else {
        area
    };
    let area = area.on_edit_opt(move |s: &mut State| {
        let cell = s.buffer_mut(id)?.cell.as_mut()?;
        Some(&mut cell.edit)
    });
    TextField::wrap(area)
        .on_key(|s: &mut State, ev, tx| s.cell_key(ev, tx))
        .on_change(|s: &mut State, _: &mut Tx| s.cell_typed())
        .build()
}

impl State {
    fn press_cell(&mut self, block: Range<usize>, [r, c]: [usize; 2], key: String, tx: &mut Tx) {
        let Some(point) = tx.press_point() else {
            return;
        };
        let (x, y) = (point.window_x, point.window_y);
        tx.text_at_in(key, x, y, true, move |s: &mut State, hit, tx| {
            let Some(hit) = hit else {
                s.edit_cell(block.start, r, c, Place::End);
                return;
            };
            tx.read_elements(move |s: &mut State, all, _| {
                let shown = all.iter().find(|e| e.path == hit.path());
                let shown = shown.and_then(|e| e.text.clone()).unwrap_or_default();
                let text = s.buffers.current().map(|b| b.edit.text.as_str());
                let source = text.and_then(|t| table_in(t, &block));
                let source = source.map_or_else(String::new, |t| t.cell(r, c));
                let at = markdown::source_of(&source, 0..source.len(), &shown, 0, hit.offset());
                s.edit_cell(block.start, r, c, at.map_or(Place::End, Place::At));
            });
        });
    }

    /// Puts the caret in a cell of the table that starts at `table`.
    pub fn edit_cell(&mut self, table: usize, row: usize, col: usize, place: Place) {
        self.buffers.blur();
        let Some(b) = self.buffers.current_mut().filter(|b| b.locked.is_none()) else {
            return;
        };
        let page = b.live.page(&b.edit.text, &theme::kit());
        let Some(block) = page.table_at(table) else {
            return;
        };
        let Some(source) = table_in(&b.edit.text, &block) else {
            return;
        };
        let row = row.min(source.rows() - 1);
        let col = col.min(source.columns() - 1);
        let mut edit = TextEdit::new(source.cell(row, col));
        edit.set_caret(match place {
            Place::Start => 0,
            Place::End => edit.text.len(),
            Place::At(at) => at,
        });
        edit.focused = true;
        let now = b.edit.text[block.clone()].to_owned();
        b.edit.set_caret(block.start);
        b.cell = Some(Editing {
            table: block.start,
            row,
            col,
            edit,
            before: now.clone(),
            now,
        });
    }

    /// Takes what was typed in the cell into the text, where all of it is one step to undo.
    fn cell_typed(&mut self) {
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        let Some(cell) = b.cell.as_mut().filter(|c| c.holds(&b.edit.text)) else {
            b.cell = None;
            return;
        };
        let Some(mut table) = Table::parse(&cell.before) else {
            return;
        };
        table.set(cell.row, cell.col, &cell.edit.text);
        let new = table.text();
        if new == cell.now {
            return;
        }
        if cell.now != cell.before {
            b.edit.undo();
        }
        let old = cell.table..cell.table + cell.before.len();
        // Undoing goes no further back than its history.
        let old = if b.edit.text.get(old.clone()) == Some(&cell.before) {
            old
        } else {
            cell.table..cell.table + cell.now.len()
        };
        put(&mut b.edit, old, &new);
        cell.now = new;
        self.typed();
    }

    fn cell_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(b) = self.buffers.current_mut() else {
            return false;
        };
        let Some(cell) = b.cell.as_mut() else {
            return false;
        };
        let m = ev.mods;
        let is = |keys: &str| {
            keys.parse::<rune::Chord>()
                .is_ok_and(|keys| keys.matches(ev))
        };
        let (undo, redo) = (is("mod+z"), is("mod+shift+z"));
        let (table, r, c) = (cell.table, cell.row, cell.col);
        if undo || redo {
            let was = cell.edit.text.clone();
            if undo {
                cell.edit.undo();
            } else {
                cell.edit.redo();
            }
            if cell.edit.text != was {
                self.cell_typed();
                return true;
            }
            // What was done before the caret came here.
            if undo {
                b.edit.undo();
            } else {
                b.edit.redo();
            }
            self.typed();
            self.edit_cell(table, r, c, Place::End);
            return true;
        }
        let Some(source) = Table::parse(&cell.now) else {
            return false;
        };
        let (rows, columns) = (source.rows(), source.columns());
        let end = cell.edit.text.len();
        let (from, to) = cell.edit.range();
        let short = cell.edit.text.chars().count() <= SHORT;
        if m.cmd || m.ctrl || m.alt {
            return false;
        }
        match ev.key {
            Key::Escape => {
                self.buffers.blur();
                // It would go to the page's own field.
                tx.blur();
            }
            Key::Tab if m.shift => match (r, c) {
                (0, 0) => {}
                (_, 0) => self.edit_cell(table, r - 1, columns - 1, Place::End),
                _ => self.edit_cell(table, r, c - 1, Place::End),
            },
            Key::Tab if c + 1 < columns => self.edit_cell(table, r, c + 1, Place::End),
            Key::Tab => self.next_row(table, r, 0, rows, tx),
            Key::Enter if m.shift => {
                self.edit_cell(table, r.saturating_sub(1), c, Place::End);
            }
            Key::Enter => self.next_row(table, r, c, rows, tx),
            Key::Up if !m.shift && (short || to == 0) => {
                if r > 0 {
                    self.edit_cell(table, r - 1, c, Place::End);
                } else {
                    self.leave_table(false);
                }
            }
            Key::Down if !m.shift && (short || from == end) => {
                if r + 1 < rows {
                    self.edit_cell(table, r + 1, c, Place::End);
                } else {
                    self.leave_table(true);
                }
            }
            Key::Left if !m.shift && to == 0 => match (r, c) {
                (0, 0) => self.leave_table(false),
                (_, 0) => self.edit_cell(table, r - 1, columns - 1, Place::End),
                _ => self.edit_cell(table, r, c - 1, Place::End),
            },
            Key::Right if !m.shift && from == end => {
                if c + 1 < columns {
                    self.edit_cell(table, r, c + 1, Place::Start);
                } else if r + 1 < rows {
                    self.edit_cell(table, r + 1, 0, Place::Start);
                } else {
                    self.leave_table(true);
                }
            }
            _ => return false,
        }
        true
    }

    /// Goes to the row below `r`, which is made if there is none.
    fn next_row(&mut self, table: usize, r: usize, c: usize, rows: usize, tx: &mut Tx) {
        if r + 1 < rows {
            self.edit_cell(table, r + 1, c, Place::End);
            return;
        }
        let block = self.buffers.current().and_then(|b| {
            let page = b.live.page(&b.edit.text, &theme::kit());
            page.table_at(table)
        });
        if let Some(block) = block {
            self.change_table(block, Change::AddRow(rows), tx);
            self.edit_cell(table, rows, c, Place::End);
        }
    }

    /// Puts the caret in the text before or after the table.
    fn leave_table(&mut self, down: bool) {
        let Some(b) = self.buffers.current_mut() else {
            return;
        };
        let Some(cell) = b.cell.take() else {
            return;
        };
        let end = cell.table + cell.now.len();
        let mut wrote = false;
        if down && b.edit.text[end..].trim().is_empty() {
            // There is nothing after it to go to.
            b.edit.set_selection(end, b.edit.text.len());
            b.edit.insert("\n\n\n");
            b.edit.set_caret(end + 2);
            wrote = true;
        } else {
            let page = b.live.page(&b.edit.text, &theme::kit());
            match page.beside(cell.table..end, down) {
                Some(at) if page.table_at(at).is_some() => {
                    let table = page.table_at(at).map_or(at, |t| t.start);
                    let (r, place) = if down {
                        (0, Place::Start)
                    } else {
                        (usize::MAX, Place::End)
                    };
                    self.edit_cell(table, r, 0, place);
                    return;
                }
                Some(at) => b.edit.set_caret(at),
                None => {
                    b.cell = Some(cell);
                    return;
                }
            }
        }
        b.edit.focused = true;
        if wrote {
            self.typed();
        }
    }

    fn change_table(&mut self, block: Range<usize>, change: Change, _: &mut Tx) {
        let Some(b) = self.buffers.current_mut().filter(|b| b.locked.is_none()) else {
            return;
        };
        let Some(mut table) = table_in(&b.edit.text, &block) else {
            return;
        };
        let at = b.cell.as_ref().filter(|c| c.table == block.start);
        let (mut r, mut c) = at.map_or((0, 0), |e| (e.row, e.col));
        match change {
            Change::AddRow(i) => {
                table.add_row(i);
                r = i.max(1);
                c = 0;
            }
            Change::AddColumn(i) => {
                table.add_column(i);
                c = i;
            }
            Change::MoveRow(from, to) => {
                table.swap_rows(from, to);
                r = to;
            }
            Change::MoveColumn(from, to) => {
                table.swap_columns(from, to);
                c = to;
            }
            Change::Align(i, align) => {
                table.set_align(i, align);
                c = i;
            }
            Change::RemoveRow(i) => {
                table.remove_row(i);
                r = i;
            }
            Change::RemoveColumn(i) => {
                table.remove_column(i);
                c = i;
            }
        }
        let new = table.text();
        put(&mut b.edit, block.clone(), &new);
        self.typed();
        self.edit_cell(block.start, r, c, Place::End);
    }

    fn table_menu(
        &mut self,
        block: Range<usize>,
        [r, c]: [usize; 2],
        at: PointerPress,
        tx: &mut Tx,
    ) {
        let text = self.buffers.current().map(|b| b.edit.text.as_str());
        let Some(table) = text.and_then(|t| table_in(t, &block)) else {
            return;
        };
        let (rows, columns) = (table.rows(), table.columns());
        let aligned = table.align(c);
        let align = |i: usize, name: &str, to: Align| {
            let on = aligned == to || (aligned, to) == (Align::None, Align::Left);
            let to = if on { aligned } else { to };
            (
                PopupItem::new(i.to_string(), name).checked(on),
                Change::Align(c, to),
            )
        };
        let item = |i: usize, name: &str, on: bool, change| {
            (PopupItem::new(i.to_string(), name).enabled(on), change)
        };
        let groups = [
            vec![
                item(0, "Add Row Above", r > 0, Change::AddRow(r)),
                item(1, "Add Row Below", true, Change::AddRow(r + 1)),
                item(2, "Add Column to the Left", true, Change::AddColumn(c)),
                item(3, "Add Column to the Right", true, Change::AddColumn(c + 1)),
            ],
            vec![
                item(4, "Move Row Up", r > 1, Change::MoveRow(r, r.max(1) - 1)),
                item(
                    5,
                    "Move Row Down",
                    r > 0 && r + 1 < rows,
                    Change::MoveRow(r, r + 1),
                ),
                item(
                    6,
                    "Move Column Left",
                    c > 0,
                    Change::MoveColumn(c, c.max(1) - 1),
                ),
                item(
                    7,
                    "Move Column Right",
                    c + 1 < columns,
                    Change::MoveColumn(c, c + 1),
                ),
            ],
            vec![
                align(8, "Align Left", Align::Left),
                align(9, "Align Center", Align::Center),
                align(10, "Align Right", Align::Right),
            ],
            vec![
                item(11, "Delete Row", r > 0, Change::RemoveRow(r)),
                item(12, "Delete Column", columns > 1, Change::RemoveColumn(c)),
            ],
        ];
        let mut menu = PopupMenu::new();
        let mut changes = Vec::new();
        for (i, group) in groups.into_iter().enumerate() {
            if i > 0 {
                menu = menu.separator();
            }
            for (item, change) in group {
                menu = menu.item(item);
                changes.push(change);
            }
        }
        tx.popup_menu(menu, at, move |s: &mut State, picked, tx| {
            let change = picked.and_then(|p| changes.get(p.parse::<usize>().ok()?));
            if let Some(change) = change {
                s.change_table(block.clone(), *change, tx);
            }
        });
    }
}

/// Replaces `range` by `new`, touching only what differs.
fn put(edit: &mut TextEdit, range: Range<usize>, new: &str) {
    let (gone, with) = difference(&edit.text[range.clone()], new);
    if gone.is_empty() && with.is_empty() {
        return;
    }
    let with = with.to_owned();
    edit.set_selection(range.start + gone.start, range.start + gone.end);
    edit.insert(&with);
    edit.set_caret(range.start);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_source_separates_lists_and_headings() {
        assert_eq!(
            cell_source("- item", "[a]: /x"),
            "\u{200b}- item\n\n[a]: /x"
        );
        assert_eq!(cell_source("1. one", ""), "\u{200b}1. one\n\n");
        assert_eq!(cell_source("plain", ""), "plain\n\n");
    }
}
