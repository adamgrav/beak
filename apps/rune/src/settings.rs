//! What can be set in a file, and how large the windows show everything.
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::{env, fs, io};

use rune::Tx;
use rune::tok::{Family, TextStyle};
use serde::Deserialize;

use crate::State;
use crate::start::state_dir;

const USUAL: &str = "{\n  \"font\": \"\",\n  \"size\": 13,\n  \"tabWidth\": 4\n}\n";
const ZOOMS: [f32; 9] = [0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Settings {
    /// The face of code and of the terminal. Empty for the one that comes with the app.
    font: String,
    size: f32,
    /// How many spaces a level of indentation has, in a file that doesn't show it.
    tab_width: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            font: String::new(),
            size: 13.0,
            tab_width: 4,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Result<Settings, String> {
        let set: Settings = if text.trim().is_empty() {
            Settings::default()
        } else {
            serde_json::from_str(text).map_err(|e| e.to_string())?
        };
        if !(6.0..=40.0).contains(&set.size) {
            return Err("size has to be from 6 to 40".to_owned());
        }
        if !(1..=16).contains(&set.tab_width) {
            return Err("tabWidth has to be from 1 to 16".to_owned());
        }
        Ok(set)
    }
}

/// The settings as code is drawn with them.
#[derive(Clone, Copy)]
struct Code {
    family: Family,
    size: f32,
    /// How wide a character is.
    width: Option<f32>,
    tab_width: usize,
}

// Windows are all drawn on one thread.
thread_local! {
    static CODE: Cell<Code> = const {
        Cell::new(Code { family: Family::Mono, size: 13.0, width: None, tab_width: 4 })
    };
    /// What the file said when it was last read.
    static READ: RefCell<Option<String>> = const { RefCell::new(None) };
    static ZOOM: Cell<Option<f32>> = const { Cell::new(None) };
}

pub fn code_font(base: TextStyle) -> TextStyle {
    let code = CODE.get();
    TextStyle {
        size: code.size,
        line_height: line_h(),
        family: code.family,
        ..base
    }
}

/// How high a line of code is.
pub fn line_h() -> f32 {
    (CODE.get().size * 20.0 / 13.0).round()
}

/// How high a line of the terminal is: low enough that lines drawn with characters meet.
pub fn cell_h() -> f32 {
    (CODE.get().size * 17.0 / 13.0).round()
}

/// How wide a character of code is.
pub fn char_w() -> f32 {
    let mut code = CODE.get();
    *code.width.get_or_insert_with(|| {
        let font = code_font(TextStyle::new(code.size, 400.0));
        let width = rune::text::measure(&"0".repeat(100), &[], font, None).0 / 100.0;
        let width = if width > 1.0 { width } else { code.size * 0.6 };
        CODE.set(Code {
            width: Some(width),
            ..code
        });
        width
    })
}

pub fn tab_width() -> usize {
    CODE.get().tab_width
}

fn file() -> Option<PathBuf> {
    // A build for testing leaves those of the user alone.
    if cfg!(any(test, feature = "tooling")) {
        return Some(state_dir()?.join("settings.json"));
    }
    let set = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let set = set.filter(|p| p.is_absolute());
    let config = set.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".config")))?;
    Some(config.join("beak/settings.json"))
}

/// Reads the file again if it changed. Goes on with what was set before if it makes no sense.
pub fn read() -> Result<(), String> {
    let Some(file) = file() else {
        return Ok(());
    };
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if READ.with_borrow(|read| read.as_ref() == Some(&text)) {
        return Ok(());
    }
    let set = Settings::parse(&text);
    READ.set(Some(text));
    let set = set.map_err(|e| format!("{}: {e}", file.display()))?;
    let name = set.font.replace(['"', ',', '\\'], "");
    let family = if name.trim().is_empty() {
        Family::Mono
    } else {
        // The others are for when it is not installed.
        let list = format!("\"{}\", Menlo, \"DejaVu Sans Mono\"", name.trim());
        Family::try_intern(&list).unwrap_or(Family::Mono)
    };
    CODE.set(Code {
        family,
        size: set.size,
        width: None,
        tab_width: set.tab_width,
    });
    Ok(())
}

fn zoom_file() -> Option<PathBuf> {
    Some(state_dir()?.join("zoom"))
}

/// How many times their size the windows show everything.
pub fn zoom() -> f32 {
    ZOOM.get().unwrap_or_else(|| {
        let kept = zoom_file().and_then(|f| fs::read_to_string(f).ok());
        let kept = kept.and_then(|t| t.trim().parse().ok());
        let zoom = kept.filter(|z| ZOOMS.contains(z)).unwrap_or(1.0);
        ZOOM.set(Some(zoom));
        zoom
    })
}

/// Shows everything a step larger or smaller, or with neither as it is meant to be.
pub fn set_zoom(larger: Option<bool>) {
    let now = zoom();
    let new = match larger {
        Some(true) => ZOOMS.into_iter().find(|z| *z > now),
        Some(false) => ZOOMS.into_iter().rev().find(|z| *z < now),
        None => Some(1.0),
    };
    let Some(new) = new else {
        return;
    };
    ZOOM.set(Some(new));
    if let Some(file) = zoom_file() {
        // It is not worth a question if this fails.
        let _ = file.parent().map(fs::create_dir_all);
        let _ = fs::write(file, new.to_string());
    }
}

impl State {
    pub fn read_settings(&mut self) {
        if let Err(e) = read() {
            self.notice("Couldn\u{2019}t read the settings", e);
        }
    }

    /// Opens the file with the settings, which is made if there is none.
    pub fn open_settings(&mut self, tx: &mut Tx) {
        let Some(file) = file() else {
            return;
        };
        let made = file.parent().map_or(Ok(()), fs::create_dir_all);
        let made = made.and_then(|()| match fs::File::create_new(&file) {
            Ok(mut new) => io::Write::write_all(&mut new, USUAL.as_bytes()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        });
        match made {
            Ok(()) => self.open(&file.to_string_lossy(), None, true, tx),
            Err(e) => self.notice("Couldn\u{2019}t make the settings", e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings() {
        assert_eq!(Settings::parse(USUAL).unwrap(), Settings::default());
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        let set = Settings::parse("{\"size\": 15.5}").unwrap();
        assert_eq!((set.size, set.tab_width), (15.5, 4));
        for wrong in ["{\"sise\": 3}", "{\"size\": 900}", "{\"tabWidth\": 0}", "{"] {
            assert!(Settings::parse(wrong).is_err(), "{wrong}");
        }
    }
}
