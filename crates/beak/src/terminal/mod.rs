//! The panel of terminals below the editor.
mod keys;
mod links;
mod screen;
mod session;

pub use session::{Job, agree, names, running, to_end, users_shell};

use std::path::Path;

use alacritty_terminal::event::Event;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::Rgb;
use rune::{Cursor, Drag, El, Ime, Key, KeyEvent, Phase, Tx, WheelEvent, col, icon, row, text};
use rune_kit::Kit;

use crate::edit::Ask;
use crate::theme::{BG, MODIFIED, MUTED, PANEL, SEPARATOR, TEXT, hex};
use crate::{State, icons, settings};
use keys::Mouse;
use links::Link;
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
    /// Where the pointer is on the screen.
    pointer: Option<(f32, f32)>,
    /// Command is held, which makes links of paths and addresses.
    command: bool,
    /// The one under the pointer.
    link: Option<links::Place>,
    /// The mouse was pressed on a link, and is of no other use until it is let go.
    following: bool,
    /// Another app is in front.
    away: bool,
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
            pointer: None,
            command: false,
            link: None,
            following: false,
            away: false,
            #[cfg(test)]
            pretended: Vec::new(),
        }
    }
}

impl Terminals {
    fn current(&self) -> Option<&Session> {
        self.list.get(self.active)
    }

    pub fn any(&self) -> bool {
        !self.list.is_empty()
    }

    /// Brings one to the front that was started in `folder`, if there is any.
    pub fn go_to(&mut self, folder: &Path) {
        let is = |s: &Session| s.folder.as_deref() == Some(folder);
        if !self.current().is_some_and(is)
            && let Some(at) = self.list.iter().rposition(is)
        {
            self.active = at;
        }
    }

    /// Whether the user looks at the one that is in front.
    fn is_watched(&self) -> bool {
        self.open && self.focused && !self.away
    }

    /// Notes that whoever looks at a terminal has heard its bell.
    fn watched(&mut self) {
        if self.is_watched()
            && let Some(s) = self.list.get_mut(self.active)
        {
            s.rang = false;
        }
    }

    pub fn window_focused(&mut self, on: bool) {
        self.away = !on;
        self.watched();
    }

    /// Whether Command is held, or no longer. Says whether that makes a difference.
    pub fn held(&mut self, command: bool) -> bool {
        self.command = command;
        self.pointer.is_some()
    }

    /// The one with a program that can be handed text as a whole, the one in front if possible.
    /// Notes refer to paths in the folder where the terminal was started.
    fn taker(&self, root: &Path) -> Option<usize> {
        let all = std::iter::once(self.active).chain(0..self.list.len());
        let mut all = all.filter(|i| self.list.get(*i).is_some());
        all.find(|i| {
            let s = &self.list[*i];
            if s.folder.as_deref() != Some(root) {
                return false;
            }
            // Without that, each line would be sent off by itself.
            let whole = s.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
            whole && session::has_recipient(s.shell)
        })
    }

    fn shells(&self) -> Vec<u32> {
        self.list.iter().map(|s| s.shell).collect()
    }

    /// The programs in them that would end with the window, unless the user agreed to that.
    pub fn to_end(&self) -> Vec<Job> {
        #[cfg(test)]
        if !self.pretended.is_empty() {
            return self.pretended.iter().map(|n| Job::example(n)).collect();
        }
        session::to_end(Some(&self.shells()))
    }

    /// Notes that the user agreed to end them.
    pub fn agree(&mut self, jobs: &[Job]) {
        #[cfg(test)]
        self.pretended.clear();
        session::agree(jobs);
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
        let watched = self.terminals.is_watched();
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
                    Event::Bell => s.rang |= !(watched && active),
                    _ => {}
                }
            }
            if ended {
                self.close_terminal(at, tx);
            }
        }
        any | self.look_for_link()
    }

    /// The link at `x`, `y` of the screen, and what it leads to.
    fn link_at(&self, x: f32, y: f32) -> Option<(links::Place, Link)> {
        let s = self.terminals.current()?;
        let (column, line, _) = cell(x, y, s.size);
        let term = s.term.lock();
        let line = Line(line as i32 - term.grid().display_offset() as i32);
        let found = links::at(&term, Point::new(line, Column(column)));
        drop(term);
        found.into_iter().find_map(|(place, link)| match link {
            Link::Web(_) => Some((place, link)),
            Link::File(path, line) => {
                let root = &self.edits.root;
                let path = match s.folder.as_ref().filter(|f| *f != root) {
                    Some(folder) => {
                        let path = links::file(folder, &[], &path)?;
                        crate::files::path_in(root, &folder.join(path))
                    }
                    None => links::file(root, &self.paths, &path)?,
                };
                Some((place, Link::File(path, line)))
            }
        })
    }

    /// Finds the link under the pointer, if Command is held. Says whether that is another one.
    fn look_for_link(&mut self) -> bool {
        let t = &self.terminals;
        let at = t.pointer.filter(|_| t.command && t.open);
        let link = at.and_then(|(x, y)| Some(self.link_at(x, y)?.0));
        std::mem::replace(&mut self.terminals.link, link) != link
    }

    /// Goes to what is at `x`, `y` of the screen, if that is a path or an address.
    fn follow_in_terminal(&mut self, x: f32, y: f32, tx: &mut Tx) -> bool {
        match self.link_at(x, y) {
            Some((_, Link::Web(url))) => {
                if let Err(e) = tx.open_url(&url) {
                    self.notice("Couldn\u{2019}t open the page", e.to_string());
                }
            }
            Some((_, Link::File(path, line))) => self.open(&path, line, true, tx),
            None => return false,
        }
        true
    }

    /// Shows the terminal that rang its bell.
    fn answer_bell(&mut self, tx: &mut Tx) {
        if let Some(at) = self.terminals.list.iter().position(|s| s.rang) {
            self.terminals.active = at;
            self.show_terminal(tx);
        }
    }

    /// Puts `text` where a program in a terminal takes what is typed, for the user to look at and
    /// send. Says whether there is such a program.
    pub fn hand_to_program(&mut self, text: &str, tx: &mut Tx) -> bool {
        let Some(at) = self.terminals.taker(&self.edits.root) else {
            return false;
        };
        self.terminals.active = at;
        let s = &self.terminals.list[at];
        let mode = *s.term.lock().mode();
        s.typed(keys::paste(text, mode));
        self.show_terminal(tx);
        true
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
        if d.phase == Phase::Down {
            self.terminals.following = tx.mods().cmd && self.follow_in_terminal(d.x, d.y, tx);
        }
        if self.terminals.following {
            return;
        }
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

/// Marks what rang its bell.
fn dot() -> El {
    let dot = row().w(6.0).h(6.0).radius(3.0).fill(hex(MODIFIED));
    row().shrink_by(0.0).child(dot)
}

/// Says that a terminal rang its bell while the panel is hidden.
pub fn bell(s: &State, k: &Kit) -> Option<El> {
    let mut all = s.terminals.list.iter();
    let one = all.find(|t| t.rang).filter(|_| !s.terminals.open)?;
    let label = format!("{} wants attention", one.title);
    Some(
        row()
            .key("bell")
            .h(24.0)
            .px(6.0)
            .gap(6.0)
            .items_center()
            .min_w(24.0)
            .shrink()
            .radius(5.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(label.clone())
            .on_press(State::answer_bell)
            .child(dot())
            .child(
                text(label)
                    .font(k.ty.ui)
                    .color(hex(MUTED))
                    .truncate()
                    .min_w(0.0)
                    .shrink(),
            ),
    )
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
        let elsewhere = session.folder.as_deref().filter(|f| *f != s.edits.root);
        let title = match elsewhere {
            Some(folder) => format!("{} \u{2014} {}", session.title, repo::name(folder)),
            None => session.title.clone(),
        };
        let close = row()
            .key("close")
            .w(18.0)
            .h(18.0)
            .center()
            .radius(4.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .label(format!("Close {title}"))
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
            .label(if session.rang {
                format!("{title}, wants attention")
            } else {
                title.clone()
            })
            .a11y_selected(on)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.terminals.active = i;
                s.terminals.watched();
                tx.focus(SCREEN, false);
            })
            .children(session.rang.then(dot))
            .child(
                text(title)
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
        .cursor(if t.link.is_some() {
            Cursor::Pointer
        } else {
            Cursor::Text
        })
        .role("terminal")
        .label("Terminal")
        .on_key(State::terminal_key)
        .on_wheel(|s: &mut State, ev, _| {
            s.terminal_wheel(&ev);
            true
        })
        .on_drag(|s: &mut State, d: &mut Drag, tx| s.terminal_drag(d, tx))
        .on_pointer_move_local(|s: &mut State, p, tx| {
            s.terminals.pointer = Some((p.x, p.y));
            if !s.look_for_link() {
                tx.live_only();
            }
        })
        .on_hover_change(|s: &mut State, on, tx| {
            if !on {
                s.terminals.pointer = None;
            }
            if !s.look_for_link() {
                tx.live_only();
            }
        })
        .on_focus_change(|s: &mut State, on, _| {
            s.terminals.focused = on;
            if on {
                s.buffers.blur();
                s.terminals.watched();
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
        screen = screen
            .child(screen::draw(session, t.focused, &t.preedit, t.link, k).absolute(PAD, 0.0));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulate::{Button, Scene};

    impl Scene {
        fn screen(&self) -> String {
            let t = &self.rt.state.terminals;
            t.current().map(Session::text).unwrap_or_default()
        }

        fn terminal(name: &str) -> Scene {
            let mut s = Scene::new(name);
            s.run(|s, tx| s.new_terminal(tx));
            s.until(|s| s.terminals.any());
            s
        }

        /// Types a command, and waits until `said` is on the screen.
        fn command(&mut self, command: &str, said: &str) {
            self.rt.state.type_in_terminal(&format!("{command}\r"));
            self.until(|s| s.terminals.current().unwrap().text().contains(said));
        }

        /// The middle of the last `words` on the screen.
        fn place(&self, words: &str) -> (f32, f32) {
            let screen = self.screen();
            let lines = screen.lines().enumerate();
            let (line, column) = lines
                .filter(|(_, l)| l.contains(words))
                .last()
                .map(|(i, l)| (i, l[..l.find(words).unwrap()].chars().count()))
                .unwrap();
            let x = PAD + (column as f32 + 1.5) * settings::char_w();
            (x, (line as f32 + 0.5) * settings::cell_h())
        }
    }

    #[test]
    fn notes_do_not_go_to_a_terminal_left_over_from_another_folder() {
        let mut s = Scene::terminal("previous-folder");
        let other = Scene::new("new-folder");
        s.command("printf '\\033[?2004h'; echo rea''dy; cat -v", "ready");
        s.until(|s| super::names(&s.terminals.to_end()) == ["cat"]);
        let there = other.root.clone();
        s.run(move |s, tx| s.change_folder(&there, tx));
        assert_eq!(s.rt.state.edits.root, other.root);
        s.run(|s, tx| assert!(!s.hand_to_program("new folder note", tx)));
    }

    #[test]
    fn goes_to_a_path_in_what_a_program_wrote() {
        let mut s = Scene::terminal("follows");
        s.write("src/a.rs", "1\n2\n3\n4\n");
        s.commit("a");
        s.work();
        s.command(
            "printf 'at %s/a.rs:3:1 or x.rs:3\\n' src",
            "at src/a.rs:3:1",
        );
        let at = s.place("src/a.rs");
        s.rt.state.terminals.pointer = Some(at);
        assert!(!s.rt.state.look_for_link());
        assert!(s.rt.state.terminals.held(true) && s.rt.state.look_for_link());
        let (from, to) = s.rt.state.terminals.link.unwrap();
        assert_eq!(to.column.0 - from.column.0 + 1, "src/a.rs:3:1".len());

        // There is no such file.
        let other = s.place("x.rs");
        s.run(move |s, tx| assert!(!s.follow_in_terminal(other.0, other.1, tx)));
        s.run(move |s, tx| assert!(s.follow_in_terminal(at.0, at.1, tx)));
        let b = s.rt.state.buffers.current().unwrap();
        assert_eq!(b.path, "src/a.rs");
        assert_eq!(b.edit.focus, "1\n2\n".len());
    }

    #[test]
    fn marks_the_bell_until_someone_looks() {
        let mut s = Scene::terminal("bell");
        let rang = |s: &State| s.terminals.list[0].rang;
        s.until(|s| s.terminals.focused);
        s.command("printf 'x\\007y\\n'", "xy");
        s.frames();
        assert!(!rang(&s.rt.state), "it is in front");

        s.rt.state.type_in_terminal("sleep 0.2; printf '\\007'\r");
        s.run(|s, tx| s.hide_terminal(tx));
        s.until(rang);
        s.frames();
        assert!(s.shows("sh wants attention"));
        s.run(State::answer_bell);
        s.frames();
        assert!(!rang(&s.rt.state) && !s.shows("sh wants attention"));

        s.rt.state.terminals.window_focused(false);
        s.rt.state.type_in_terminal("printf '\\007'\r");
        s.until(rang);
        s.rt.state.terminals.window_focused(true);
        assert!(!rang(&s.rt.state));
    }

    #[test]
    fn a_restart_warning_only_covers_the_jobs_that_were_shown() {
        use crate::update::{self, Phase};

        let mut s = Scene::terminal("restart-jobs");
        s.rt.state.type_in_terminal("sleep 60\r");
        s.until(|s| super::names(&s.terminals.to_end()) == ["sleep"]);
        update::pretend(Phase::Ready);
        s.rt.state.restart_updated();
        let first = update::now();
        assert_eq!(first, Phase::Busy(running()));
        s.rt.state.type_in_terminal("\x03");
        s.until(|_| running().is_empty());
        s.rt.state.type_in_terminal("sleep 60\r");
        s.until(|s| super::names(&s.terminals.to_end()) == ["sleep"]);
        s.rt.state.restart_anyway();
        assert_eq!(update::now(), Phase::Busy(running()));
        assert_ne!(update::now(), first);
        update::pretend(Phase::Idle);
    }

    #[test]
    fn a_shell_started_inside_the_terminal_cannot_receive_review_notes() {
        let mut s = Scene::terminal("nested-shell");
        s.rt.state.type_in_terminal(
            "/usr/bin/env -i HOME=/ PATH=/usr/bin:/bin ENV=/dev/null /bin/sh -i\r",
        );
        s.command("printf '\\033[?2004h'; echo nest''ready", "nestready");
        let t = &s.rt.state.terminals;
        assert_eq!(t.to_end().len(), 1);
        assert!(
            t.current()
                .unwrap()
                .term
                .lock()
                .mode()
                .contains(TermMode::BRACKETED_PASTE)
        );
        assert_eq!(t.taker(&s.rt.state.edits.root), None);
        s.rt.state.type_in_terminal("exit\r");
        s.until(|s| s.terminals.to_end().is_empty());
    }

    #[test]
    fn hands_text_only_to_programs_that_take_it_whole() {
        let mut s = Scene::terminal("hands");
        s.run(|s, tx| assert!(!s.hand_to_program("rm\n", tx)));
        // This one runs, but would take each line by itself.
        s.rt.state.type_in_terminal("cat -v\r");
        s.until(|s| super::names(&s.terminals.to_end()) == ["cat"]);
        s.run(|s, tx| assert!(!s.hand_to_program("rm\n", tx)));
        s.rt.state.type_in_terminal("\x03");
        s.until(|s| s.terminals.to_end().is_empty());
        s.command("printf '\\033[?2004h'; echo rea''dy; cat -v", "ready");
        s.until(|s| super::names(&s.terminals.to_end()) == ["cat"]);
        s.run(|s, tx| s.hide_terminal(tx));
        s.run(|s, tx| assert!(s.hand_to_program("one\ntwo", tx)));
        assert!(s.rt.state.terminals.open);
        s.until(|s| s.terminals.current().unwrap().text().contains("two"));
    }

    #[test]
    fn sends_notes_to_an_agent() {
        let mut s = Scene::terminal("notes");
        s.write("a.txt", "1\n2\n");
        s.commit("a");
        s.write("a.txt", "1\nnew\n");
        s.work();
        s.run(|s, tx| {
            s.show(crate::Screen::Changes, tx);
            s.open_all(tx);
        });
        s.frames();
        s.run(|s, _| s.note_for_test(0, 2, "Say more"));
        assert!(s.shows("Send 1 Note"));
        s.run(State::send_notes);
        assert!(matches!(s.rt.state.edits.ask, Some(Ask::Notice(..))));
        s.press(Button::Ok);
        assert!(s.shows("Send 1 Note"), "it is still to be sent");

        s.command("printf '\\033[?2004h'; echo rea''dy; cat -v", "ready");
        s.until(|s| super::names(&s.terminals.to_end()) == ["cat"]);
        s.run(State::send_notes);
        s.until(|s| s.terminals.current().unwrap().text().contains("Say more"));
        assert!(s.screen().contains("1. a.txt:2"));
        assert!(s.shows("Send Again"));
    }

    #[test]
    fn terminals_belong_to_the_worktree_they_were_started_in() {
        let mut s = Scene::terminal("belongs");
        s.write("a.txt", "1\n2\n");
        s.commit("a");
        let other = s.worktree("other");
        s.command(
            "printf '\\033[?2004h'; echo a.txt:2 rea''dy; cat -v",
            "ready",
        );
        s.until(|s| super::names(&s.terminals.to_end()) == ["cat"]);
        let (at, root) = (s.place("a.txt:2"), s.root.clone());

        let there = other.clone();
        s.run(move |s, tx| s.go_to_worktree(&there, false, tx));
        assert_eq!(s.rt.state.edits.root, other);
        assert_eq!(
            super::names(&s.rt.state.terminals.to_end()),
            ["cat"],
            "it goes on"
        );
        let name = root.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(s.shows(&format!("sh \u{2014} {name}")));
        // It would look for the files in its own folder.
        s.run(|s, tx| assert!(!s.hand_to_program("note", tx)));
        s.run(move |s, tx| assert!(s.follow_in_terminal(at.0, at.1, tx)));
        let path = s.rt.state.buffers.current().unwrap().path.clone();
        assert_eq!(std::path::Path::new(&path), root.join("a.txt"));

        s.run(|s, tx| s.new_terminal(tx));
        s.until(|s| s.terminals.list.len() == 2);
        assert_eq!(s.rt.state.terminals.active, 1);
        let back = root.clone();
        s.run(move |s, tx| s.go_to_worktree(&back, false, tx));
        assert_eq!(s.rt.state.terminals.active, 0, "the one of this worktree");
        assert!(s.shows("sh"));
        s.run(|s, tx| assert!(s.hand_to_program("note", tx)));
    }
}
