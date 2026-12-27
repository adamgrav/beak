//! What a terminal sends to the program in it for keys, the mouse and pasted text.
use alacritty_terminal::term::TermMode;
use rune::{Key, KeyEvent, Mods};

/// The bytes for `ev`, or none when the key is not for the program.
pub fn encode(ev: &KeyEvent, mode: TermMode) -> Option<Vec<u8>> {
    let Mods {
        shift,
        alt,
        ctrl,
        cmd,
        ..
    } = ev.mods;
    if cmd {
        // As in the other text fields of macOS, in terms that shells know.
        return match ev.key {
            Key::Left => Some(b"\x01".into()),
            Key::Right => Some(b"\x05".into()),
            Key::Backspace => Some(b"\x15".into()),
            _ => None,
        };
    }
    // Shift, Option and Control, as xterm counts them.
    let held = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    if mode.intersects(TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALL_KEYS_AS_ESC)
        && let Some(told) = tell_apart(&ev.key, shift, ctrl, held, mode)
    {
        return told;
    }
    let letter = |c: char| {
        if held > 1 {
            format!("\x1b[1;{held}{c}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
    };
    let number = |n: u8| {
        if held > 1 {
            format!("\x1b[{n};{held}~")
        } else {
            format!("\x1b[{n}~")
        }
    };
    let meta = |s: &str| {
        if alt {
            format!("\x1b{s}")
        } else {
            s.to_owned()
        }
    };
    let only_alt = held == 3;
    let out = match &ev.key {
        Key::Text(text) if ctrl => return control(text, shift).map(|b| vec![b]),
        // With Option, this is already the character that the layout makes of it.
        Key::Text(text) => text.clone(),
        // Most shells and coding agents take this for a new line in what is typed. Programs that
        // have the whole screen would see Escape first.
        Key::Enter if shift && !mode.contains(TermMode::ALT_SCREEN) => "\x1b\r".to_owned(),
        Key::Enter => meta("\r"),
        Key::Backspace => meta(if ctrl { "\x08" } else { "\x7f" }),
        Key::Tab if shift => "\x1b[Z".to_owned(),
        Key::Tab if ctrl => return None,
        Key::Tab => meta("\t"),
        Key::Escape => meta("\x1b"),
        // By words.
        Key::Left if only_alt => "\x1bb".to_owned(),
        Key::Right if only_alt => "\x1bf".to_owned(),
        Key::Up => letter('A'),
        Key::Down => letter('B'),
        Key::Right => letter('C'),
        Key::Left => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::Function(n @ 1..=4) => {
            let c = char::from(b'P' + n - 1);
            if held > 1 {
                format!("\x1b[1;{held}{c}")
            } else {
                format!("\x1bO{c}")
            }
        }
        Key::Function(n @ 5..=12) => number([15, 17, 18, 19, 20, 21, 23, 24][usize::from(*n) - 5]),
        _ => return None,
    };
    Some(out.into_bytes())
}

/// The bytes for `key` in the way that kitty came up with, where no two keys send the same. None
/// if it is sent as ever, and `Some(None)` if it is not for the program.
/// <https://sw.kovidgoyal.net/kitty/keyboard-protocol/>
fn tell_apart(
    key: &Key,
    shift: bool,
    ctrl: bool,
    held: u8,
    mode: TermMode,
) -> Option<Option<Vec<u8>>> {
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let coded = |code: u32| {
        Some(Some(if held > 1 {
            format!("\x1b[{code};{held}u").into_bytes()
        } else {
            format!("\x1b[{code}u").into_bytes()
        }))
    };
    let letter = |c: char| {
        Some(Some(if held > 1 {
            format!("\x1b[1;{held}{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }))
    };
    match key {
        Key::Escape => coded(27),
        Key::Enter if all || held > 1 => coded(13),
        Key::Tab if ctrl => Some(None),
        Key::Tab if all || held > 1 => coded(9),
        Key::Backspace if all || held > 1 => coded(127),
        Key::Text(text) if ctrl => {
            // What is the app's own stays that.
            if control(text, shift).is_none() {
                return Some(None);
            }
            coded(u32::from(text.chars().next()?.to_ascii_lowercase()))
        }
        Key::Text(text) if all => {
            let mut chars = text.chars();
            let (c, None) = (chars.next()?, chars.next()) else {
                return None;
            };
            let code = u32::from(c.to_lowercase().next()?);
            // Option made another character of it already.
            let held = 1 + u8::from(shift);
            let shifted = shift && mode.contains(TermMode::REPORT_ALTERNATE_KEYS);
            let mut out = format!("\x1b[{code}");
            if shifted && u32::from(c) != code {
                out += &format!(":{}", u32::from(c));
            }
            let says = mode.contains(TermMode::REPORT_ASSOCIATED_TEXT);
            if held > 1 || says {
                out += &format!(";{held}");
            }
            if says {
                out += &format!(";{}", u32::from(c));
            }
            Some(Some((out + "u").into_bytes()))
        }
        Key::Up => letter('A'),
        Key::Down => letter('B'),
        Key::Right => letter('C'),
        Key::Left => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Function(1) => letter('P'),
        Key::Function(2) => letter('Q'),
        Key::Function(3) => Some(Some(if held > 1 {
            format!("\x1b[13;{held}~").into_bytes()
        } else {
            b"\x1b[13~".to_vec()
        })),
        Key::Function(4) => letter('S'),
        _ => None,
    }
}

/// The control character of `text`.
fn control(text: &str, shift: bool) -> Option<u8> {
    let mut chars = text.chars();
    let (c, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    match c.to_ascii_uppercase() {
        // Those with Shift are the app's own shortcuts.
        c @ 'A'..='Z' if !shift => Some(c as u8 & 0x1f),
        ' ' | '@' => Some(0),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' | '-' | '/' => Some(0x1f),
        _ => None,
    }
}

/// Pasted text. A program that asks for it is told where it starts and ends, so that it does not
/// run each line; the text must not say so itself.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let text = text.replace(['\x1b', '\x03'], "");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// What the mouse did in a cell.
#[derive(Clone, Copy)]
pub enum Mouse {
    Press,
    Drag,
    Release,
    WheelUp,
    WheelDown,
}

pub fn mouse(what: Mouse, column: usize, line: usize, mode: TermMode) -> Option<Vec<u8>> {
    let wanted = match what {
        Mouse::Drag => TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
        _ => TermMode::MOUSE_MODE,
    };
    // Every program of today understands this form; the older ones can't say where past column 223.
    if !mode.intersects(wanted) || !mode.contains(TermMode::SGR_MOUSE) {
        return None;
    }
    let button = match what {
        Mouse::Press | Mouse::Release => 0,
        Mouse::Drag => 32,
        Mouse::WheelUp => 64,
        Mouse::WheelDown => 65,
    };
    let end = if matches!(what, Mouse::Release) {
        'm'
    } else {
        'M'
    };
    Some(format!("\x1b[<{button};{};{}{end}", column + 1, line + 1).into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_xterm_sends_them() {
        let mods = |held: &str| Mods {
            shift: held.contains('s'),
            alt: held.contains('a'),
            ctrl: held.contains('c'),
            cmd: held.contains('m'),
            ..Mods::default()
        };
        let sent = |key: Key, held: &str, mode| {
            let ev = KeyEvent {
                key,
                mods: mods(held),
            };
            encode(&ev, mode).map(|b| String::from_utf8(b).unwrap())
        };
        let text = |s: &str| Key::Text(s.to_owned());
        let none = TermMode::empty();
        for (key, held, want) in [
            (text("é"), "", "é"),
            (text("å"), "a", "å"),
            (text("c"), "c", "\x03"),
            (text(" "), "c", "\0"),
            (Key::Enter, "", "\r"),
            (Key::Enter, "a", "\x1b\r"),
            (Key::Backspace, "a", "\x1b\x7f"),
            (Key::Tab, "s", "\x1b[Z"),
            (Key::Up, "", "\x1b[A"),
            (Key::Left, "a", "\x1bb"),
            (Key::Right, "s", "\x1b[1;2C"),
            (Key::Right, "c", "\x1b[1;5C"),
            (Key::Left, "m", "\x01"),
            (Key::Delete, "", "\x1b[3~"),
            (Key::Function(1), "", "\x1bOP"),
            (Key::Function(5), "s", "\x1b[15;2~"),
        ] {
            let name = format!("{key:?} {held}");
            assert_eq!(sent(key, held, none).as_deref(), Some(want), "{name}");
        }
        let app = TermMode::APP_CURSOR;
        assert_eq!(sent(Key::Up, "", app).as_deref(), Some("\x1bOA"));
        assert_eq!(sent(Key::Enter, "s", none).as_deref(), Some("\x1b\r"));
        let whole = TermMode::ALT_SCREEN;
        assert_eq!(sent(Key::Enter, "s", whole).as_deref(), Some("\r"));

        // Programs that ask for it can tell keys apart.
        let apart = TermMode::DISAMBIGUATE_ESC_CODES;
        let all = apart | TermMode::REPORT_ALL_KEYS_AS_ESC;
        let full = all | TermMode::REPORT_ALTERNATE_KEYS | TermMode::REPORT_ASSOCIATED_TEXT;
        for (key, held, mode, want) in [
            (Key::Enter, "", apart, "\r"),
            (Key::Enter, "s", apart, "\x1b[13;2u"),
            (Key::Enter, "s", apart | TermMode::ALT_SCREEN, "\x1b[13;2u"),
            (Key::Escape, "", apart, "\x1b[27u"),
            (Key::Tab, "s", apart, "\x1b[9;2u"),
            (Key::Backspace, "a", apart, "\x1b[127;3u"),
            (text("c"), "c", apart, "\x1b[99;5u"),
            (text("c"), "", apart, "c"),
            (text("å"), "a", apart, "å"),
            (Key::Left, "a", apart, "\x1b[1;3D"),
            (Key::Up, "", apart | app, "\x1b[A"),
            (Key::Delete, "", apart, "\x1b[3~"),
            (Key::Enter, "", all, "\x1b[13u"),
            (text("A"), "s", all, "\x1b[97;2u"),
            (text("A"), "s", full, "\x1b[97:65;2;65u"),
        ] {
            let name = format!("{key:?} {held} {mode:?}");
            assert_eq!(sent(key, held, mode).as_deref(), Some(want), "{name}");
        }
        assert_eq!(sent(text("`"), "c", apart), None);
        assert_eq!(sent(Key::Tab, "c", apart), None);
        // The app's own.
        for (key, held) in [
            (Key::Command('s'), "m"),
            (text("`"), "c"),
            (text("g"), "cs"),
        ] {
            assert_eq!(sent(key, held, none), None);
        }
    }

    #[test]
    fn pasted_text_can_not_end_the_paste() {
        let on = TermMode::BRACKETED_PASTE;
        let pasted = paste("a\x1b[201~\nrm", on);
        assert_eq!(pasted, b"\x1b[200~a[201~\nrm\x1b[201~");
        assert_eq!(paste("a\r\nb\n", TermMode::empty()), b"a\rb\r");
    }

    #[test]
    fn mouse_only_when_asked_for() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        let sent = mouse(Mouse::Press, 0, 4, mode).unwrap();
        assert_eq!(sent, b"\x1b[<0;1;5M");
        assert!(mouse(Mouse::Drag, 0, 4, mode).is_none());
        assert!(mouse(Mouse::Press, 0, 4, TermMode::empty()).is_none());
    }
}
