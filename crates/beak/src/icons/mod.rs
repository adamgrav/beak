//! Which icon a file gets: Pierre's set, and a few of our own for types it has none for.
mod pierre;

use rune::{Color, Icon};

pub use pierre::{
    EXPAND, EXPAND_ALL, FileIcon, SYMBOL_ADDED, SYMBOL_DELETED, SYMBOL_MODIFIED, SYMBOL_MOVED,
    TREE_CHEVRON,
};

const GRAY: &str = "#adadb1";

/// The icon for the file at `path`, and its colour.
pub fn for_path(path: &str) -> (&'static Icon, Color) {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let (icon, color) = lookup(&name).unwrap_or((&pierre::DEFAULT, GRAY));
    (icon, rune::hex(color).expect("a valid colour"))
}

fn lookup(name: &str) -> Option<FileIcon> {
    if let Some(found) = own_name(name).or_else(|| pierre::by_name(name)) {
        return Some(found);
    }
    // The longest extension first, so `a.test.ts` is a test before it is TypeScript.
    let mut rest = name;
    while let Some((_, extension)) = rest.split_once('.') {
        if let Some(found) = own_extension(extension).or_else(|| pierre::by_extension(extension)) {
            return Some(found);
        }
        rest = extension;
    }
    None
}

fn own_name(name: &str) -> Option<FileIcon> {
    Some(match name {
        "justfile" | ".justfile" | "makefile" | "gnumakefile" | "cmakelists.txt" => {
            (&TERMINAL, "#ffd452")
        }
        ".envrc" => (&pierre::BASH, "#5ecc71"),
        "flake.lock" | "go.sum" => (&LOCK, GRAY),
        "license" | "licence" | "copying" | "notice" => (&pierre::TEXT, GRAY),
        _ => return None,
    })
}

fn own_extension(extension: &str) -> Option<FileIcon> {
    Some(match extension {
        "nix" => (&NIX, "#69b1ff"),
        "lock" => (&LOCK, GRAY),
        "fish" | "nu" => (&pierre::BASH, "#5ecc71"),
        "ps1" | "psm1" | "bat" | "cmd" => (&TERMINAL, "#69b1ff"),
        "toml" | "ini" | "cfg" | "conf" | "plist" | "env" | "service" | "desktop" => {
            (&SETTINGS, GRAY)
        }
        "java" | "scala" | "lua" | "php" | "dart" | "hs" | "ml" | "clj" | "r" | "jl" | "wgsl"
        | "glsl" | "metal" => (&CODE, "#64d1db"),
        "diff" | "patch" => (&DIFF, "#d568ea"),
        _ => return None,
    })
}

const fn own(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}

pub static CLOSE: Icon = own(
    "close",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="m4.75 4.75 6.5 6.5M11.25 4.75l-6.5 6.5"/>"#,
);
/// An arrow out of a box.
pub static OPEN: Icon = own(
    "open",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M9.5 2.75h3.75V6.5M13 3 7.75 8.25M6.75 3.75H4.5A1.75 1.75 0 0 0 2.75 5.5v6a1.75 1.75 0 0 0 1.75 1.75h6a1.75 1.75 0 0 0 1.75-1.75V9.25"/>"#,
);
/// Lines, the lower ones further in.
pub static OUTLINE: Icon = own(
    "outline",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M2.75 4h10.5M5.75 8h7.5M5.75 12h7.5"/>"#,
);
/// A speech bubble.
pub static NOTE: Icon = own(
    "note",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M4.25 2.75h7.5a1.5 1.5 0 0 1 1.5 1.5v5a1.5 1.5 0 0 1-1.5 1.5H7.5L4.75 13.25v-2.5h-.5a1.5 1.5 0 0 1-1.5-1.5v-5a1.5 1.5 0 0 1 1.5-1.5"/>"#,
);
/// Two sheets of paper.
pub static FILES: Icon = own(
    "files",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M6.75 1.75h3.5l3 3v4.5a1.5 1.5 0 0 1-1.5 1.5h-5a1.5 1.5 0 0 1-1.5-1.5v-6a1.5 1.5 0 0 1 1.5-1.5M10 2v3h3M2.75 5.25v7a2 2 0 0 0 2 2h5"/>"#,
);
pub static SEARCH: Icon = own(
    "search",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M7 2.5a4.5 4.5 0 1 1 0 9 4.5 4.5 0 0 1 0-9M10.25 10.25l3.25 3.25"/>"#,
);
/// Aa
pub static CASE: Icon = own(
    "match-case",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M1.75 11.5 4.75 4l3 7.5M2.75 9h4M14 7v4.5M11.75 7a2.25 2.25 0 1 1 0 4.5 2.25 2.25 0 0 1 0-4.5"/>"#,
);
/// ab between the ends of a word.
pub static WORD: Icon = own(
    "match-word",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M1.75 11.5v2h12.5v-2M6.5 5.5V10M4.5 5.5a2.25 2.25 0 1 1 0 4.5 2.25 2.25 0 0 1 0-4.5M9.5 2.75V10M11.5 5.5a2.25 2.25 0 1 1 0 4.5 2.25 2.25 0 0 1 0-4.5"/>"#,
);
/// .*
pub static REGEX: Icon = own(
    "match-regex",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M10 2.75v6.5M7.2 4.4l5.6 3.2M12.8 4.4 7.2 7.6"/><path fill="currentColor" d="M4 10.5a1.25 1.25 0 1 1 0 2.5 1.25 1.25 0 0 1 0-2.5"/>"#,
);
pub static PLUS: Icon = own(
    "plus",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M8 3.5v9M3.5 8h9"/>"#,
);
/// A sheet of paper with a plus.
pub static NEW_FILE: Icon = own(
    "new-file",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M12.75 6.75v-2l-3-3h-5a1.5 1.5 0 0 0-1.5 1.5v9.5a1.5 1.5 0 0 0 1.5 1.5h2.5M9.5 2v3h3M11.75 9.25v5M9.25 11.75h5"/>"#,
);
/// A folder with a plus.
pub static NEW_FOLDER: Icon = own(
    "new-folder",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M14.25 7.25v-1.5a1.5 1.5 0 0 0-1.5-1.5H8l-1.5-1.5H3.25a1.5 1.5 0 0 0-1.5 1.5v7.5a1.5 1.5 0 0 0 1.5 1.5h4M11.75 9.25v5M9.25 11.75h5"/>"#,
);
/// Two boxes, the front one with a minus.
pub static COLLAPSE: Icon = own(
    "collapse",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M3.75 5.25h5.5a1.5 1.5 0 0 1 1.5 1.5v5.5a1.5 1.5 0 0 1-1.5 1.5h-5.5a1.5 1.5 0 0 1-1.5-1.5v-5.5a1.5 1.5 0 0 1 1.5-1.5M4.75 9.5h3.5M5.25 2.75h6.5a1.5 1.5 0 0 1 1.5 1.5v6.5"/>"#,
);
pub static MINUS: Icon = own(
    "minus",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M3.5 8h9"/>"#,
);
/// One box turning into another.
pub static REPLACE: Icon = own(
    "replace",
    r#"<g stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path fill="none" d="M2.75 2.75h4v4h-4zM10 3.5h1.5a1 1 0 0 1 1 1V7M10.9 5.6l1.6 1.6 1.6-1.6"/><path fill="currentColor" d="M9.25 9.75h4v3.5h-4z"/></g>"#,
);
/// An arrow onto a line.
pub static DOWNLOAD: Icon = own(
    "download",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M8 2.75v7M5 7l3 3 3-3M3.25 13.25h9.5"/>"#,
);
/// A tick cut out of a disc.
pub static DONE: Icon = own(
    "done",
    r#"<path fill="currentColor" fill-rule="evenodd" d="M8 1a7 7 0 1 1 0 14A7 7 0 0 1 8 1M4.4 8.9l2.7 2.7 4.55-4.75-1.3-1.25-3.28 3.45L5.65 7.6z"/>"#,
);
/// An exclamation mark in a circle.
pub static ALERT: Icon = own(
    "alert",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M8 1.75a6.25 6.25 0 1 1 0 12.5 6.25 6.25 0 0 1 0-12.5M8 4.75v4M8 11.2v.05"/>"#,
);
/// An arrow turning back.
pub static UNDO: Icon = own(
    "undo",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M5.75 2.75 3 5.5l2.75 2.75M3.25 5.5h6a3.75 3.75 0 0 1 0 7.5H6"/>"#,
);
/// A branch leaving a line of commits and joining it again.
pub static CHANGES: Icon = own(
    "changes",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M4.5 5.25v5.5M11.5 7.25c0 2.5-3.5 1.75-6 3.75"/><path fill="none" stroke="currentColor" stroke-width="1.25" d="M4.5 1.75a1.75 1.75 0 1 1 0 3.5 1.75 1.75 0 0 1 0-3.5M4.5 10.75a1.75 1.75 0 1 1 0 3.5 1.75 1.75 0 0 1 0-3.5M11.5 3.75a1.75 1.75 0 1 1 0 3.5 1.75 1.75 0 0 1 0-3.5"/>"#,
);
/// Three sheets one below the other.
pub static ALL: Icon = own(
    "all",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M3 2.75h10v2.5H3zM3 6.75h10v2.5H3zM3 10.75h10v2.5H3z"/>"#,
);
/// A pushpin.
pub static PIN: Icon = own(
    "pin",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M5.75 2.75h4.5M6.5 2.75v3.5L4.25 9h7.5L9.5 6.25v-3.5M8 9v4.25"/>"#,
);
pub static PINNED: Icon = own(
    "pinned",
    r#"<path fill="currentColor" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M5.75 2.75h4.5M6.5 2.75v3.5L4.25 9h7.5L9.5 6.25v-3.5zM8 9v4.25"/>"#,
);
/// An arrow going round.
pub static FETCH: Icon = own(
    "fetch",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M12.9 6.5A5.1 5.1 0 1 0 13.1 8.6M13.25 3.5v3.25H10"/>"#,
);
pub static PULL: Icon = own(
    "pull",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M8 3v10M4.25 9.25 8 13l3.75-3.75"/>"#,
);
pub static PUSH: Icon = own(
    "push",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M8 13V3M4.25 6.75 8 3l3.75 3.75"/>"#,
);
pub static PENCIL: Icon = own(
    "pencil",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M10.6 3.1a1.2 1.2 0 0 1 1.7 0l.6.6a1.2 1.2 0 0 1 0 1.7l-7.2 7.2-2.9.6.6-2.9zM9.4 4.3l2.3 2.3"/>"#,
);
/// A snowflake of six arms.
static NIX: Icon = own(
    "file-nix",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M8 1.5v13M2.37 4.75l11.26 6.5M13.63 4.75l-11.26 6.5M6.2 2.6 8 4.4l1.8-1.8M6.2 13.4 8 11.6l1.8 1.8M2.4 7.2l2.45-.66-.65-2.46M13.6 8.8l-2.45.66.65 2.46M4.2 11.92l.65-2.46-2.45-.66M11.8 4.08l-.65 2.46 2.45.66"/>"#,
);
static LOCK: Icon = own(
    "file-lock",
    r#"<path fill="currentColor" opacity=".3" d="M4 7h8a1.5 1.5 0 0 1 1.5 1.5v4A1.5 1.5 0 0 1 12 14H4a1.5 1.5 0 0 1-1.5-1.5v-4A1.5 1.5 0 0 1 4 7"/><path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M5 7V5a3 3 0 0 1 6 0v2M8 9.75v1.5"/>"#,
);
static SETTINGS: Icon = own(
    "file-settings",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M2 4.75h5.5M12.5 4.75H14M2 11.25h1.5M8.5 11.25H14"/><path fill="currentColor" d="M10 2.75a2 2 0 1 1 0 4 2 2 0 0 1 0-4M6 9.25a2 2 0 1 1 0 4 2 2 0 0 1 0-4"/>"#,
);
pub static TERMINAL: Icon = own(
    "file-terminal",
    r#"<path fill="currentColor" opacity=".25" d="M3.5 2h9A1.5 1.5 0 0 1 14 3.5v9a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 12.5v-9A1.5 1.5 0 0 1 3.5 2"/><path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="m5 5.5 2.5 2.5L5 10.5M9 10.5h2"/>"#,
);
static CODE: Icon = own(
    "file-code",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" d="M5 4 1.5 8 5 12M11 4l3.5 4-3.5 4M9.25 3l-2.5 10"/>"#,
);
static DIFF: Icon = own(
    "file-diff",
    r#"<path fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" d="M8 2v7M4.5 5.5h7M4.5 13h7"/>"#,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_an_icon_by_name_then_longest_extension() {
        let name = |path| for_path(path).0.name;
        assert_eq!(name("docs/README.md"), "pierre-markdown");
        assert_eq!(name("src/a.test.ts"), "pierre-typescript-test");
        assert_eq!(name("src/a.b.ts"), "pierre-typescript");
        assert_eq!(name("Dockerfile"), "pierre-docker");
        assert_eq!(name("nixos/flake.nix"), "file-nix");
        assert_eq!(name("nixos/flake.lock"), "file-lock");
        assert_eq!(name("Justfile"), "file-terminal");
        assert_eq!(name("no-extension"), "pierre-default");
    }
}
