//! The panel of terminals below the editor.
mod keys;
mod screen;
mod session;

pub use session::{agree, running, to_end, users_shell};

use alacritty_terminal::event::Event;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::Rgb;
use rune::{Cursor, Drag, El, Ime, Key, KeyEvent, Phase, Tx, WheelEvent, col, icon, row, text};
use rune_kit::Kit;

use crate::edit::Ask;
use crate::theme::{BG, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{State, icons, settings};
use keys::Mouse;
use session::{Session, Size};

const HEADER_H: f32 = 32.0;
const LEAST_H: f32 = 100.0;
/// How much of the editor stays in sight.
const REST_H: f32 = 120.0;
const PAD: f32 = 10.0;
const SCREEN: &str = "terminal-screen";

pub struct Terminals {
    pub open: bool,
    height: f32,
    list: Vec<Session>,
    active: usize,
    /// Start one as soon as it is known how large it is.
    wanted: bool,
    size: Option<Size>,
    pub focused: bool,
    /// Scrolled, but by less than a line.
    wheel: f32,
    /// What the input method is still putting together.
    preedit: String,
    /// Programs that are taken to run, for models.
    #[cfg(test)]
    pub pretended: Vec<String>,
}

impl Default for Terminals {
    fn default() -> Self {
        Terminals {
            open: false,
            height: 280.0,
            list: Vec::new(),
            active: 0,
            wanted: false,
            size: None,
            focused: false,
            wheel: 0.0,
            preedit: String::new(),
            #[cfg(test)]
            pretended: Vec::new(),
        }
    }
}

impl Terminals {
    fn current(&self) -> Option<&Session> {
        self.list.get(self.active)
    }

    #[cfg(test)]
    pub fn any(&self) -> bool {
        !self.list.is_empty()
    }

    fn shells(&self) -> Vec<u32> {
        self.list.iter().map(|s| s.shell).collect()
    }

    /// The programs in them that would end with the window, unless the user agreed to that.
    pub fn to_end(&self) -> Vec<String> {
        #[cfg(test)]
        if !self.pretended.is_empty() {
            return self.pretended.clone();
        }
        session::to_end(Some(&self.shells()))
    }

    /// Notes that the user agreed to end them.
    pub fn agree(&mut self) {
        #[cfg(test)]
        self.pretended.clear();
        session::agree(Some(&self.shells()));
    }

    /// The height of the panel in a window that has room for `height`.
    pub fn shown_height(&self, height: f32) -> f32 {
        if !self.open {
            return 0.0;
        }
        self.height.min(height - REST_H).max(LEAST_H).round()
    }
}

/// The cell at `x`, `y`, and which half of it.
fn cell(x: f32, y: f32, size: Size) -> (usize, usize, Side) {
    let column = ((x - PAD) / settings::char_w()).max(0.0);
    let line = (y.max(0.0) / settings::cell_h()) as usize;
    let side = if column.fract() < 0.5 {
        Side::Left
    } else {
        Side::Right
    };
    let last = size.columns - 1;
    if column as usize > last {
        return (last, line.min(size.lines - 1), Side::Right);
    }
    (column as usize, line.min(size.lines - 1), side)
}

impl State {
    /// Shows the terminal with the keyboard in it, or hides it if it has the keyboard already.
    pub fn toggle_terminal(&mut self, tx: &mut Tx) {
        if self.terminals.open && self.terminals.focused {
            self.hide_terminal(tx);
        } else {
            self.terminals.wanted |= self.terminals.list.is_empty();
            self.show_terminal(tx);
        }
    }

    pub fn new_terminal(&mut self, tx: &mut Tx) {
        self.terminals.wanted = true;
        self.show_terminal(tx);
    }

    fn show_terminal(&mut self, tx: &mut Tx) {
        let known = self.terminals.open.then_some(self.terminals.size).flatten();
        self.terminals.open = true;
        tx.focus(SCREEN, false);
        if let Some(size) = known {
            self.size_terminals(size);
        }
    }

    pub fn hide_terminal(&mut self, tx: &mut Tx) {
        self.terminals.open = false;
        self.terminals.focused = false;
        self.focus_editor(tx);
    }

    /// Fits the terminals into the panel, and starts the one that is waiting for that.
    fn size_terminals(&mut self, size: Size) {
        let t = &mut self.terminals;
        t.size = Some(size);
        for session in &mut t.list {
            session.resize(size);
        }
        if !std::mem::take(&mut t.wanted) {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let folder = if self.edits.has_folder() {
            Some(self.edits.root.clone())
        } else {
            std::env::var_os("HOME").map(Into::into)
        };
        #[cfg(test)]
        let shell = "/bin/sh";
        #[cfg(not(test))]
        let shell = &session::users_shell();
        match Session::start(shell, folder, size, waker) {
            Ok(session) => {
                t.list.push(session);
                t.active = t.list.len() - 1;
            }
            Err(e) => {
                t.open = !t.list.is_empty();
                let title = "Couldn\u{2019}t start a terminal";
                self.edits.ask = Some(Ask::Notice(title, e.to_string()));
            }
        }
    }

    fn close_terminal(&mut self, at: usize, tx: &mut Tx) {
        let t = &mut self.terminals;
        t.list.remove(at);
        if at < t.active || t.active == t.list.len() {
            t.active = t.active.saturating_sub(1);
        }
        t.preedit.clear();
        if t.list.is_empty() {
            let had_keyboard = t.focused;
            t.open = false;
            t.focused = false;
            if had_keyboard {
                self.focus_editor(tx);
            }
        }
    }

    /// Takes in what the shells did. Says whether anything has to be drawn.
    pub fn poll_terminals(&mut self, tx: &mut Tx) -> bool {
        let mut any = false;
        for at in (0..self.terminals.list.len()).rev() {
            let active = at == self.terminals.active;
            let s = &mut self.terminals.list[at];
            any |= s.changed() && active;
            let mut ended = false;
            while let Some(event) = s.event() {
                any = true;
                match event {
                    Event::Title(title) if !title.trim().is_empty() => s.title = title,
                    Event::ClipboardStore(_, text) => tx.copy(text),
                    Event::PtyWrite(text) => s.send(text.into_bytes()),
                    Event::TextAreaSizeRequest(reply) => s.send(reply(s.window()).into_bytes()),
                    Event::ColorRequest(index, reply) => {
                        let (r, g, b) = screen::rgb(index);
                        s.send(reply(Rgb { r, g, b }).into_bytes());
                    }
                    Event::Exit => ended = true,
                    _ => {}
                }
            }
            if ended {
                self.close_terminal(at, tx);
            }
        }
        any
    }

    fn terminal_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(s) = self.terminals.current() else {
            return false;
        };
        let mut term = s.term.lock();
        match ev.key {
            Key::Command('c') => {
                // With nothing selected, there is nothing that anyone else should copy.
                if let Some(text) = term.selection_to_string().filter(|t| !t.is_empty()) {
                    tx.copy(text);
                }
                return true;
            }
            Key::Command('a') => {
                let grid = term.grid();
                let first = Point::new(Line(-(grid.history_size() as i32)), Column(0));
                let last = Point::new(Line(s.size.lines as i32 - 1), Column(s.size.columns - 1));
                let mut all = Selection::new(SelectionType::Simple, first, Side::Left);
                all.update(last, Side::Right);
                term.selection = Some(all);
                return true;
            }
            Key::Command('k') => {
                term.grid_mut().clear_history();
                drop(term);
                // The shell draws its prompt again at the top.
                s.typed(vec![0x0c]);
                return true;
            }
            Key::PageUp | Key::PageDown if ev.mods.shift => {
                term.scroll_display(if ev.key == Key::PageUp {
                    Scroll::PageUp
                } else {
                    Scroll::PageDown
                });
                return true;
            }
            _ => {}
        }
        let mode = *term.mode();
        drop(term);
        let bytes = keys::encode(ev, mode);
        let taken = bytes.is_some();
        if let Some(bytes) = bytes {
            s.typed(bytes);
        }
        taken
    }

    #[cfg(test)]
    pub fn type_in_terminal(&self, text: &str) {
        let session = self.terminals.current().expect("there is one");
        session.typed(text.as_bytes().to_vec());
    }

    /// Text that was pasted while no text field had the keyboard.
    pub fn paste_in_terminal(&mut self, text: &str) {
        if !self.terminals.focused {
            return;
        }
        if let Some(s) = self.terminals.current() {
            let mode = *s.term.lock().mode();
            s.typed(keys::paste(text, mode));
        }
    }

    /// Dead keys, and languages that take more than a key for a character.
    pub fn terminal_ime(&mut self, ime: &Ime) -> bool {
        if !self.terminals.focused {
            return false;
        }
        match ime {
            Ime::Preedit(text, ..) => self.terminals.preedit.clone_from(text),
            Ime::Commit(text) => {
                self.terminals.preedit.clear();
                if let Some(s) = self.terminals.current() {
                    s.typed(text.clone().into_bytes());
                }
            }
            _ => return false,
        }
        true
    }

    fn terminal_wheel(&mut self, ev: &WheelEvent) {
        let t = &mut self.terminals;
        t.wheel += ev.dy / settings::cell_h();
        let lines = t.wheel.trunc();
        t.wheel -= lines;
        let lines = lines as i32;
        let Some(s) = self.terminals.current().filter(|_| lines != 0) else {
            return;
        };
        let up = lines > 0;
        let mut term = s.term.lock();
        let mode = *term.mode();
        let what = if up { Mouse::WheelUp } else { Mouse::WheelDown };
        let (column, line, _) = cell(ev.x, ev.y, s.size);
        let one = if let Some(bytes) = keys::mouse(what, column, line, mode) {
            bytes
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // Pagers and the like have nothing to scroll back to, but move with the arrows.
            let key = if up { Key::Up } else { Key::Down };
            let ev = KeyEvent {
                key,
                mods: rune::Mods::default(),
            };
            keys::encode(&ev, mode).unwrap_or_default()
        } else {
            term.scroll_display(Scroll::Delta(lines));
            return;
        };
        drop(term);
        s.send(one.repeat(lines.unsigned_abs() as usize));
    }

    fn terminal_drag(&mut self, d: &Drag, tx: &mut Tx) {
        let Some(s) = self.terminals.current() else {
            return;
        };
        let (column, line, side) = cell(d.x, d.y, s.size);
        let mut term = s.term.lock();
        let mode = *term.mode();
        // Shift selects also where the program wants the mouse.
        if mode.intersects(TermMode::MOUSE_MODE) && !tx.mods().shift {
            let what = match d.phase {
                Phase::Down => Mouse::Press,
                Phase::Move => Mouse::Drag,
                Phase::Up => Mouse::Release,
            };
            drop(term);
            if let Some(bytes) = keys::mouse(what, column, line, mode) {
                s.send(bytes);
            }
            return;
        }
        let point = |term: &alacritty_terminal::Term<_>| {
            let scrolled = term.grid().display_offset() as i32;
            Point::new(Line(line as i32 - scrolled), Column(column))
        };
        match d.phase {
            Phase::Down => {
                let kind = match d.clicks {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ => SelectionType::Simple,
                };
                term.selection = Some(Selection::new(kind, point(&term), side));
            }
            Phase::Move => {
                // Past an edge, there is more to select.
                if d.y < 0.0 {
                    term.scroll_display(Scroll::Delta(1));
                } else if d.y > d.h {
                    term.scroll_display(Scroll::Delta(-1));
                }
                let to = point(&term);
                if let Some(selection) = &mut term.selection {
                    selection.update(to, side);
                }
            }
            Phase::Up => {
                if term.selection.as_ref().is_some_and(Selection::is_empty) {
                    term.selection = None;
                }
            }
        }
    }
}

fn button(label: &'static str, glyph: &'static rune::Icon) -> El {
    row()
        .key(label)
        .w(24.0)
        .h(24.0)
        .center()
        .radius(5.0)
        .shrink_by(0.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .label(label)
        .child(icon(glyph, 16.0).color(hex(MUTED)))
}

fn tabs(s: &State, k: &Kit) -> El {
    let t = &s.terminals;
    let mut tabs = row()
        .key("terminals")
        .gap(2.0)
        .items_center()
        .min_w(0.0)
        .scroll_x()
        .role("tablist")
        .label("Terminals");
    for (i, session) in t.list.iter().enumerate() {
        let on = i == t.active;
        let close = row()
            .key("close")
            .w(18.0)
            .h(18.0)
            .center()
            .radius(4.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(format!("Close {}", session.title))
            .on_press(move |s: &mut State, tx: &mut Tx| s.close_terminal(i, tx))
            .child(icon(&icons::CLOSE, 14.0).color(hex(MUTED)));
        let tab = row()
            .key(i.to_string())
            .h(24.0)
            .max_w(220.0)
            .shrink_by(0.0)
            .pl(10.0)
            .pr(4.0)
            .gap(4.0)
            .items_center()
            .radius(5.0)
            .role("tab")
            .label(session.title.clone())
            .a11y_selected(on)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.terminals.active = i;
                tx.focus(SCREEN, false);
            })
            .child(
                text(session.title.clone())
                    .font(k.ty.ui)
                    .color(hex(if on { TEXT } else { MUTED }))
                    .truncate()
                    .min_w(0.0)
                    .shrink(),
            )
            .child(close);
        tabs = tabs.child(if on { tab.fill(hex(SEPARATOR)) } else { tab });
    }
    row()
        .key("terminal-bar")
        .w_full()
        .h(HEADER_H)
        .shrink_by(0.0)
        .px(8.0)
        .gap(4.0)
        .items_center()
        .child(tabs)
        .child(
            button("New Terminal", &icons::PLUS)
                .on_press(|s: &mut State, tx: &mut Tx| s.new_terminal(tx)),
        )
        .child(row().grow(1.0))
        .child(
            button("Hide Terminal", &icons::CLOSE)
                .on_press(|s: &mut State, tx: &mut Tx| s.hide_terminal(tx)),
        )
}

/// The panel, `height` high.
pub fn panel(s: &State, height: f32, k: &Kit) -> El {
    let t = &s.terminals;
    let screen_h = height - HEADER_H - 1.0;
    let mut screen = col()
        .key(SCREEN)
        .w_full()
        .h(screen_h)
        .clip_x()
        .clip_y()
        .focusable(true)
        .no_focus_ring()
        .cursor(Cursor::Text)
        .role("terminal")
        .label("Terminal")
        .on_key(State::terminal_key)
        .on_wheel(|s: &mut State, ev, _| {
            s.terminal_wheel(&ev);
            true
        })
        .on_drag(|s: &mut State, d: &mut Drag, tx| s.terminal_drag(d, tx))
        .on_focus_change(|s: &mut State, on, _| {
            s.terminals.focused = on;
            if on {
                s.buffers.blur();
            } else {
                s.terminals.preedit.clear();
            }
        })
        .on_layout(|s: &mut State, [_, _, w, h]| {
            let size = Size {
                columns: (((w - 2.0 * PAD) / settings::char_w()) as usize).max(2),
                lines: ((h / settings::cell_h()) as usize).max(1),
            };
            s.size_terminals(size);
        });
    if let Some(session) = t.current() {
        screen = screen.child(screen::draw(session, t.focused, &t.preedit, k).absolute(PAD, 0.0));
    }
    let grip = row()
        .key("terminal-grip")
        .absolute(0.0, -3.0)
        .w_full()
        .h(7.0)
        .cursor(Cursor::ResizeNs)
        .keeps_text_selection()
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                d.data = height;
            }
            s.terminals.height = (d.data - d.dy).max(LEAST_H);
        });
    col()
        .key("terminal")
        .w_full()
        .h(height)
        .shrink_by(0.0)
        .fill(hex(PANEL))
        .child(row().w_full().h(1.0).shrink_by(0.0).fill(hex(BG)))
        .child(tabs(s, k))
        .child(screen)
        .child(grip)
}
