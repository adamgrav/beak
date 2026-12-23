//! What the menus and keys do.
use rune::{Chord, Key, KeyEvent, MenuItem, Tx};

use crate::buffers::As;
use crate::edit::{Ask, Then};
use crate::{Screen, State};

struct Command {
    menu: &'static str,
    title: &'static str,
    /// Empty if there are none.
    keys: &'static str,
    run: fn(&mut State, &mut Tx),
}

const fn command(
    menu: &'static str,
    title: &'static str,
    keys: &'static str,
    run: fn(&mut State, &mut Tx),
) -> Command {
    Command {
        menu,
        title,
        keys,
        run,
    }
}

const GO_TO_FILE: &str = "Go to File\u{2026}";

static COMMANDS: [Command; 31] = [
    command("File", "New Tab", "mod+t", State::new_tab),
    command("File", "New File", "mod+n", State::new_tab),
    command("File", "New Window", "mod+shift+n", |_, _| {
        crate::open_window(None);
    }),
    command("File", "Open\u{2026}", "mod+o", State::choose_what_to_open),
    command(
        "File",
        "Open Folder in New Window\u{2026}",
        "mod+shift+o",
        State::choose_for_new_window,
    ),
    command("File", GO_TO_FILE, "mod+p", |s, _| s.open_palette("")),
    command("File", "Save", "mod+s", State::save_current),
    command("File", "Save As\u{2026}", "mod+shift+s", |s, tx| {
        let open = s.buffers.current().map(|b| b.path.clone());
        if let Some(path) = open.filter(|_| s.screen != Screen::Changes) {
            s.save_as(path, Vec::new(), Then::Stay, tx);
        }
    }),
    command("File", "Save All", "mod+alt+s", State::save_all),
    command("File", "Reload from Disk", "mod+r", |s, tx| {
        s.reload();
        s.focus_editor(tx);
    }),
    // Without an item of our own for these keys, macOS closes the window instead.
    command("File", "Close Tab", "mod+w", |s, tx| {
        if s.terminals.focused {
            s.hide_terminal(tx);
            return;
        }
        let open = s.buffers.current().map(|b| b.path.clone());
        match open {
            Some(path) if s.screen != Screen::Changes => s.close_tab(path, tx),
            _ => s.close_window(tx),
        }
    }),
    command("File", "Close Window", "mod+shift+w", State::close_window),
    command("Edit", "Find", "mod+f", State::open_find),
    command("Edit", "Find Next", "mod+g", |s, tx| s.find_next(true, tx)),
    command("Edit", "Find Previous", "mod+shift+g", |s, tx| {
        s.find_next(false, tx);
    }),
    command("Edit", "Replace", "mod+alt+f", State::open_replace),
    command("Edit", "Replace in All Files", "mod+shift+h", |s, tx| {
        s.search.replacing = true;
        s.open_search(tx);
    }),
    command("Edit", "Go to Line\u{2026}", "ctrl+g", |s, _| {
        s.open_palette(":");
    }),
    command("Edit", "Next Change", "alt+f5", |s, tx| {
        s.step_change(true, tx);
    }),
    command("Edit", "Previous Change", "alt+shift+f5", |s, tx| {
        s.step_change(false, tx);
    }),
    command("View", "Search", "mod+shift+f", State::open_search),
    command("View", "Files", "mod+shift+e", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Files, tx);
        s.focus_editor(tx);
    }),
    command("View", "Changes", "ctrl+shift+g", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Changes, tx);
    }),
    command("View", "Markdown Source", "mod+shift+v", |s, tx| {
        let shown = s.buffers.current().map(|b| b.shown);
        if s.screen != Screen::Changes {
            let page = shown == Some(As::Page);
            s.show_as(if page { As::Source } else { As::Page }, tx);
        }
    }),
    command("View", "Show or Hide Sidebar", "mod+b", |s, _| {
        s.sidebar.toggle();
    }),
    command("View", "Terminal", "mod+j", State::toggle_terminal),
    command("View", "New Terminal", "mod+shift+j", State::new_terminal),
    command("View", "Edit in Diff", "mod+e", |s, tx| {
        if s.screen == Screen::Changes {
            let file = s.diff.editing().unwrap_or(s.diff.visible_file());
            s.toggle_edit(file, tx);
        }
    }),
    command("Git", "Fetch", "", |s, _| s.fetch()),
    command("Git", "Pull", "", |s, _| s.pull()),
    command("Git", "Push", "", |s, _| s.push()),
];

impl Command {
    /// Runs it, unless a dialog is waiting for an answer.
    fn run(&self, s: &mut State, tx: &mut Tx) {
        if s.edits.ask.is_some() {
            return;
        }
        if s.palette.is_some() {
            s.close_palette(tx);
            if self.title == GO_TO_FILE {
                return;
            }
        }
        (self.run)(s, tx);
    }
}

pub fn menu_items() -> impl Iterator<Item = MenuItem<State>> {
    COMMANDS.iter().map(|c| {
        let item =
            MenuItem::with_action(c.title, |s: &mut State, tx: &mut Tx| c.run(s, tx)).menu(c.menu);
        if c.keys.is_empty() {
            return item;
        }
        let item = item.key_equivalent(c.keys.parse().expect("a valid shortcut"));
        // The terminal has a use for most of these.
        if c.keys.starts_with("ctrl") {
            item.keys_first()
        } else {
            item
        }
    })
}

pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(ask) = &s.edits.ask {
        // What can be taken back needs no more than the return key.
        let sure = ev.key == Key::Enter && matches!(ask, Ask::Replace(_) | Ask::Notice(..));
        if sure && let Some(Ask::Replace(replace)) = s.edits.ask.take() {
            s.replace(replace);
        }
        return sure;
    }
    let pressed = |c: &&Command| c.keys.parse::<Chord>().is_ok_and(|keys| keys.matches(ev));
    if let Some(command) = COMMANDS.iter().find(pressed) {
        command.run(s, tx);
        return true;
    }
    if ev.key == Key::Escape && s.peek.take().is_some() {
        return true;
    }
    if s.screen == Screen::Changes {
        return s.diff.key(ev, tx);
    }
    !s.terminals.focused && s.undo_unfocused(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_keys_of_its_own() {
        let mut seen = std::collections::BTreeSet::new();
        for c in COMMANDS.iter().filter(|c| !c.keys.is_empty()) {
            assert!(c.keys.parse::<Chord>().is_ok(), "{}", c.keys);
            assert!(c.keys.parse::<rune::Shortcut>().is_ok(), "{}", c.keys);
            assert!(seen.insert(c.keys), "{} is taken", c.keys);
        }
    }
}
