//! What the menus and keys do.
use rune::{Chord, KeyEvent, MenuItem, Tx};

use crate::{Screen, State};

struct Command {
    menu: &'static str,
    title: &'static str,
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

static COMMANDS: [Command; 8] = [
    command("File", "Save", "mod+s", State::save_current),
    command("File", "Save All", "mod+alt+s", State::save_all),
    command("File", "Reload from Disk", "mod+r", |s, tx| {
        s.reload();
        s.focus_editor(tx);
    }),
    // Without an item of our own for these keys, macOS closes the window instead.
    command("File", "Close Tab", "mod+w", |s, tx| {
        let open = s.buffers.current().map(|b| b.path.clone());
        match open {
            Some(path) if s.screen == Screen::Files => s.close_tab(path, tx),
            _ => tx.request_quit(),
        }
    }),
    command("View", "Files", "mod+shift+e", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Files, tx);
        s.focus_editor(tx);
    }),
    command("View", "Changes", "ctrl+shift+g", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Changes, tx);
    }),
    command("View", "Show or Hide Sidebar", "mod+b", |s, _| {
        s.sidebar.toggle();
    }),
    command("View", "Edit in Diff", "mod+e", |s, tx| {
        if s.screen == Screen::Changes {
            let file = s.diff.editing().unwrap_or(s.diff.visible_file());
            s.toggle_edit(file, tx);
        }
    }),
];

impl Command {
    /// Runs it, unless a dialog is waiting for an answer.
    fn run(&self, s: &mut State, tx: &mut Tx) {
        if s.edits.ask.is_none() {
            (self.run)(s, tx);
        }
    }
}

pub fn menu_items() -> impl Iterator<Item = MenuItem<State>> {
    COMMANDS.iter().map(|c| {
        MenuItem::with_action(c.title, |s: &mut State, tx: &mut Tx| c.run(s, tx))
            .menu(c.menu)
            .key_equivalent(c.keys.parse().expect("a valid shortcut"))
    })
}

pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.edits.ask.is_some() {
        return false;
    }
    let pressed = |c: &&Command| c.keys.parse::<Chord>().is_ok_and(|keys| keys.matches(ev));
    if let Some(command) = COMMANDS.iter().find(pressed) {
        command.run(s, tx);
        return true;
    }
    s.screen == Screen::Changes && s.diff.key(ev, tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_keys_of_its_own() {
        let mut seen = std::collections::BTreeSet::new();
        for c in &COMMANDS {
            assert!(c.keys.parse::<Chord>().is_ok(), "{}", c.keys);
            assert!(c.keys.parse::<rune::Shortcut>().is_ok(), "{}", c.keys);
            assert!(seen.insert(c.keys), "{} is taken", c.keys);
        }
    }
}
