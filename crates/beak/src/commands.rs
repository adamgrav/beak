//! What the menus and keys do.
use rune::{Chord, Key, KeyEvent, MenuItem, Tx};
use rune_kit::diff::DiffMode;

use crate::buffers::As;
use crate::carets::More;
use crate::edit::{Ask, Then};
use crate::entries::Entry;
use crate::tabs::Act;
use crate::update::Phase;
use crate::windows::Note;
use crate::{Screen, State, review, settings, update};

struct Command {
    /// Empty for that of the app itself.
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
const PALETTE: &str = "Command Palette\u{2026}";

/// Those that a small window leaves to the one it belongs to.
const FOR_OWNER: [&str; 14] = [
    "New Folder\u{2026}",
    "Collapse Folders",
    "Duplicate Window",
    "Replace in All Files",
    "Search",
    "Files",
    "Changes",
    TERMINAL,
    "New Terminal",
    "Switch Worktree\u{2026}",
    "Amend Last Commit\u{2026}",
    "Compare with Branch\u{2026}",
    "Copy Review Notes",
    "Send Review Notes to Terminal",
];
const TERMINAL: &str = "Terminal";
const DAILY: &str = "Look for Updates Once a Day";
const RESTART: &str = "Restart to Update";
pub const RESTART_KEYS: &str = "mod+shift+u";

static COMMANDS: [Command; 81] = [
    command("File", "New Tab", "mod+t", State::new_tab),
    command("File", "New File", "mod+n", State::new_tab),
    command("File", "New Folder\u{2026}", "", |s, tx| {
        s.add_entry(Entry::NewFolder, tx);
    }),
    command("File", "New Window", "mod+shift+n", |_, _| {
        crate::open_window(None);
    }),
    command("File", "Duplicate Window", "", |s, _| s.duplicate()),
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
        if let Some(path) = open.filter(|_| !s.in_diff()) {
            s.save_as(path, Vec::new(), Then::Stay, tx);
        }
    }),
    command("File", "Save All", "mod+alt+s", State::save_all),
    command("File", "Reload from Disk", "mod+r", |s, tx| {
        s.reload();
        s.focus_editor(tx);
    }),
    command("File", "Rename\u{2026}", "f2", |s, tx| {
        s.on_open_file(Entry::Rename, tx)
    }),
    command("File", "Duplicate File", "", |s, tx| {
        s.on_open_file(Entry::Duplicate, tx)
    }),
    command("File", "Move File to Trash", "", |s, tx| {
        s.on_open_file(Entry::Trash, tx)
    }),
    command("File", "Reveal in Finder", "mod+alt+r", |s, tx| {
        s.on_open_file(Entry::Reveal, tx)
    }),
    command("File", "Copy Path", "mod+alt+c", |s, tx| {
        s.on_open_file(Entry::Copy, tx)
    }),
    command("File", "Copy Relative Path", "mod+alt+shift+c", |s, tx| {
        s.on_open_file(Entry::CopyRelative, tx)
    }),
    // Without an item of our own for these keys, macOS closes the window instead.
    command("File", "Close Tab", "mod+w", |s, tx| {
        if s.terminals.focused {
            s.hide_terminal(tx);
            return;
        }
        let open = s.buffers.current().map(|b| b.path.clone());
        match open {
            Some(path) => s.close_tab(path, tx),
            None => s.close_window(tx),
        }
    }),
    command("File", "Close Other Tabs", "mod+alt+t", |s, tx| {
        s.on_open_tab(Act::CloseOthers, tx);
    }),
    command("File", "Close Saved Tabs", "", |s, tx| {
        s.on_open_tab(Act::CloseSaved, tx);
    }),
    command("File", "Close All Tabs", "", |s, tx| {
        s.on_open_tab(Act::CloseAll, tx);
    }),
    command(
        "File",
        "Reopen Closed Tab",
        "mod+shift+t",
        State::reopen_tab,
    ),
    command("File", "Settings\u{2026}", "mod+,", State::open_settings),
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
    command(
        "Edit",
        "Comment or Uncomment Lines",
        "mod+/",
        State::toggle_comment,
    ),
    command("Edit", "Select Next Occurrence", "mod+d", |s, tx| {
        s.add_carets(More::Next, tx);
    }),
    command("Edit", "Select All Occurrences", "mod+shift+l", |s, tx| {
        s.add_carets(More::All, tx);
    }),
    command("Edit", "Add Caret Above", "mod+alt+up", |s, tx| {
        s.add_carets(More::Above, tx);
    }),
    command("Edit", "Add Caret Below", "mod+alt+down", |s, tx| {
        s.add_carets(More::Below, tx);
    }),
    command("Edit", "Next Change", "alt+f5", |s, tx| {
        s.step_change(true, tx);
    }),
    command("Edit", "Previous Change", "alt+shift+f5", |s, tx| {
        s.step_change(false, tx);
    }),
    command("View", PALETTE, "mod+shift+p", |s, _| s.open_palette(">")),
    command("View", "Search", "mod+shift+f", State::open_search),
    command("View", "Files", "mod+shift+e", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Files, tx);
        s.focus_editor(tx);
    }),
    command("View", "Collapse Folders", "", |s, _| s.collapse_folders()),
    command("View", "Changes", "ctrl+shift+g", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Changes, tx);
    }),
    command("View", "All Changes on One Page", "", State::open_all),
    command("View", "Markdown Source", "mod+shift+v", |s, tx| {
        let shown = s.buffers.current().map(|b| b.shown);
        if s.in_diff() {
            s.show_pages(!s.pages.on);
        } else {
            let page = shown == Some(As::Page);
            s.show_as(if page { As::Source } else { As::Page }, tx);
        }
    }),
    command("View", "Show or Hide Outline", "mod+alt+o", |s, _| {
        s.outline = !s.outline;
    }),
    command("View", "Go to Heading\u{2026}", "", |s, _| {
        s.open_palette("@");
    }),
    command("View", "Next Tab", "ctrl+tab", |s, tx| s.step_tab(true, tx)),
    command("View", "Previous Tab", "ctrl+shift+tab", |s, tx| {
        s.step_tab(false, tx)
    }),
    command("View", "Split Editor", "mod+\\", |s, tx| {
        s.on_open_tab(Act::Split, tx);
    }),
    command("View", "Move Tab to the Other Side", "", |s, tx| {
        s.on_open_tab(Act::Move, tx);
    }),
    command("View", "Move Tab to a New Window", "", |s, tx| {
        s.on_open_tab(Act::Window, tx);
    }),
    command("View", "Move Tabs Back to Main Window", "", |s, _| {
        if s.is_small() {
            s.return_tabs();
        }
    }),
    command("View", "Left Side of Split", "mod+1", |s, tx| {
        s.use_side(false, tx);
    }),
    command("View", "Right Side of Split", "mod+2", |s, tx| {
        s.use_side(true, tx);
    }),
    command("View", "Zoom In", "mod+=", |_, _| {
        settings::set_zoom(Some(true))
    }),
    command("View", "Zoom Out", "mod+-", |_, _| {
        settings::set_zoom(Some(false))
    }),
    command("View", "Actual Size", "mod+0", |_, _| {
        settings::set_zoom(None)
    }),
    command("View", "Show or Hide Sidebar", "mod+b", |s, _| {
        s.sidebar.toggle();
    }),
    command("View", TERMINAL, "mod+j", State::toggle_terminal),
    command("View", "New Terminal", "mod+shift+j", State::new_terminal),
    command("View", "Unified or Split Diff", "", |s, _| {
        let split = s.diff.mode() == DiffMode::Split;
        let mode = if split {
            DiffMode::Unified
        } else {
            DiffMode::Split
        };
        s.diff.set_mode(mode);
    }),
    command("View", "Edit in Diff", "mod+e", |s, tx| {
        if s.in_diff() {
            let file = s.diff.editing().unwrap_or(s.diff.visible_file());
            s.toggle_edit(file, tx);
        }
    }),
    command("Git", "Switch Branch\u{2026}", "", |s, _| s.choose_branch()),
    command("Git", "Switch Worktree\u{2026}", "ctrl+shift+w", |s, _| {
        s.choose_worktree();
    }),
    command(
        "Git",
        "Compare with Branch\u{2026}",
        "mod+alt+shift+b",
        |s, _| s.choose_base(),
    ),
    command("Git", "Amend Last Commit\u{2026}", "", |s, tx| {
        s.sidebar.set_open(true);
        s.show(Screen::Changes, tx);
        s.start_amending();
    }),
    command("Git", "File History", "", |s, tx| {
        s.on_open_file(Entry::History, tx);
    }),
    command("Git", "Show or Hide Blame", "mod+alt+b", |s, _| {
        s.blame.on = !s.blame.on;
    }),
    command("Git", "Mark as Reviewed or Not", "mod+alt+m", |s, tx| {
        if s.in_diff() {
            s.toggle_reviewed(s.diff.visible_file(), tx);
        }
    }),
    command("Git", "Add Review Note", "mod+alt+n", |s, _| {
        match s.diff.selection().filter(|_| review::can_note(s)) {
            Some(lines) => s.write_note(lines),
            None => s.notice(
                "No lines selected",
                "Click or drag over the line numbers in a diff, or press + beside them.".to_owned(),
            ),
        }
    }),
    command("Git", "Copy Review Notes", "mod+alt+shift+n", |s, tx| {
        s.copy_notes(tx);
    }),
    command(
        "Git",
        "Send Review Notes to Terminal",
        "mod+alt+j",
        State::send_notes,
    ),
    command("Git", "Fetch", "", |s, _| s.fetch()),
    command("Git", "Pull", "", |s, _| s.pull()),
    command("Git", "Push", "", |s, _| s.push()),
    command("", "Check for Updates\u{2026}", "", |s, _| s.show_updates()),
    command("", DAILY, "", |s, _| s.set_daily(!update::is_daily())),
    command("", RESTART, RESTART_KEYS, |s, _| s.restart_updated()),
    command("", "Install beak Command\u{2026}", "", |s, _| {
        s.install_command();
    }),
    command("Help", "Licences", "", State::show_licences),
];

impl Command {
    /// Runs it, unless a dialog is waiting for an answer.
    fn run(&self, s: &mut State, tx: &mut Tx) {
        if s.edits.ask.is_some() {
            return;
        }
        if let Some(p) = &s.palette {
            let again = match self.title {
                GO_TO_FILE => p.is_of_files(),
                PALETTE => p.is_of_commands(),
                _ => false,
            };
            s.close_palette(tx);
            if again {
                return;
            }
        }
        if FOR_OWNER.contains(&self.title)
            && let Some(at) = COMMANDS.iter().position(|c| c.title == self.title)
            && s.ask_owner(Note::Run(at))
        {
            return;
        }
        (self.run)(s, tx);
    }
}

/// What the palette offers: the place of each command, with its title and keys.
pub fn listed() -> impl Iterator<Item = (usize, String, String)> {
    let all = COMMANDS.iter().enumerate();
    let ready = update::now() == Phase::Ready;
    let all = all.filter(move |(_, c)| c.title != PALETTE && (ready || c.title != RESTART));
    all.map(|(i, c)| {
        let title = c.title.trim_end_matches('\u{2026}');
        let title = if c.menu == "Git" {
            format!("Git: {title}")
        } else {
            title.to_owned()
        };
        (i, title, symbols(c.keys))
    })
}

pub fn run(at: usize, s: &mut State, tx: &mut Tx) {
    COMMANDS[at].run(s, tx);
}

/// Runs what the menu calls `title`.
#[cfg(test)]
pub fn choose(title: &str, s: &mut State, tx: &mut Tx) {
    let at = COMMANDS.iter().position(|c| c.title == title);
    run(at.expect("there is such a command"), s, tx);
}

/// Runs what was asked for in another window.
pub fn run_for_other(at: usize, s: &mut State, tx: &mut Tx) {
    // Whoever asks from there wants to see it, not to hide it.
    if COMMANDS[at].title == TERMINAL {
        s.terminals.focused = false;
    }
    run(at, s, tx);
}

/// `keys` as menus show them.
pub fn symbols(keys: &str) -> String {
    let part = |part: &str| match part {
        "ctrl" => "\u{2303}".to_owned(),
        "alt" => "\u{2325}".to_owned(),
        "shift" => "\u{21e7}".to_owned(),
        "mod" => "\u{2318}".to_owned(),
        "up" => "\u{2191}".to_owned(),
        "down" => "\u{2193}".to_owned(),
        "enter" => "\u{21a9}".to_owned(),
        "backspace" => "\u{232b}".to_owned(),
        key => key.to_uppercase(),
    };
    let mut parts: Vec<&str> = keys.split('+').collect();
    // In the order that macOS has them.
    let order = ["ctrl", "alt", "shift", "mod"];
    parts.sort_by_key(|p| order.iter().position(|o| o == p).unwrap_or(order.len()));
    parts.into_iter().map(part).collect()
}

/// Whether the menu offers to restart, and has the daily check ticked.
pub fn menu_shows() -> (bool, bool) {
    (update::now() == Phase::Ready, update::is_daily())
}

pub fn menu_items() -> impl Iterator<Item = MenuItem<State>> {
    let (ready, daily) = menu_shows();
    COMMANDS.iter().map(move |c| {
        let item = MenuItem::with_action(c.title, |s: &mut State, tx: &mut Tx| c.run(s, tx));
        let item = match c.title {
            DAILY => item.checked(daily),
            RESTART => item.enabled(ready),
            _ => item,
        };
        let item = if c.menu.is_empty() {
            item
        } else {
            item.menu(c.menu)
        };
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
    if s.in_diff() {
        return s.diff_key(ev, tx);
    }
    !s.terminals.focused && s.undo_unfocused(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_keys_as_menus_do() {
        assert_eq!(symbols("mod+shift+p"), "\u{21e7}\u{2318}P");
        assert_eq!(symbols("alt+f5"), "\u{2325}F5");
        assert_eq!(symbols(""), "");
    }

    #[test]
    fn small_windows_leave_what_there_is() {
        for title in FOR_OWNER {
            assert_eq!(
                COMMANDS.iter().filter(|c| c.title == title).count(),
                1,
                "{title}"
            );
        }
    }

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
