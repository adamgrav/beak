//! `pierre-dark`, as Rune's kit, diff and syntax colours.
use rune::Color;
use rune::tok::{Family, TextStyle};
use rune_kit::Kit;
use rune_kit::diff::DiffLook;
use rune_kit::syntax::{Syntax, SyntaxTheme};

pub const BG: &str = "#0a0a0a";
pub const PANEL: &str = "#171717";
pub const TEXT: &str = "#fafafa";
pub const MUTED: &str = "#a3a3a3";
pub const FAINT: &str = "#9d9d9d";
pub const ADDED: &str = "#07c480";
pub const DELETED: &str = "#ff2e3f";
pub const MODIFIED: &str = "#009fff";
pub const SEPARATOR: &str = "#2b2b2b";
pub const RENAMED: &str = "#ffd452";
pub const EMPTY_GUTTER: &str = "#141414";
pub const STRIPE: &str = "#1d1d1d";

pub const CODE_LINE_H: f32 = 20.0;
pub const CODE_CHAR_W: f32 = 7.8;

pub fn hex(s: &str) -> Color {
    rune::hex(s).expect("a valid colour")
}

/// Rune's neutral dark kit in the colours of `pierre-dark`.
pub fn kit() -> Kit {
    let mut k = Kit::neutral(true);
    let c = &mut k.c;
    c.page = hex(BG);
    c.bg_base = hex(BG);
    c.layer_01 = hex(BG);
    c.text_base = hex(TEXT);
    c.text_muted = hex(MUTED);
    c.text_faint = hex("#737373");
    c.border_weak = hex("#1f1f1f");
    k
}

/// The interface face, a step heavier, on the same baseline.
pub fn strong(k: &Kit) -> TextStyle {
    TextStyle {
        weight: 510.0,
        ..k.ty.ui
    }
}

pub fn code_font(k: &Kit) -> TextStyle {
    TextStyle {
        size: 13.0,
        line_height: CODE_LINE_H,
        family: Family::Mono,
        ..k.ty.ui
    }
}

/// The colours `@pierre/diffs` mixes from `pierre-dark`, worked out in Lab as its CSS does.
pub fn look(k: &Kit) -> DiffLook {
    let (add, del) = (hex(ADDED), hex(DELETED));
    DiffLook::from_kit(k)
        .bg(hex(BG))
        .header(hex(BG))
        .text(hex(TEXT))
        .faint(hex(FAINT))
        .separator(hex(SEPARATOR))
        .empty(hex(BG))
        .added(hex("#182d21"), hex("#182d21"), hex("#154b34"))
        .added_bar(add)
        .added_number(add)
        .added_count(add)
        .removed(hex("#381917"), hex("#381917"), hex("#601d1f"))
        .removed_bar(del)
        .removed_number(del)
        .removed_count(del)
        .code_font(code_font(k))
}

pub fn syntax(k: &Kit) -> SyntaxTheme {
    [
        (Syntax::Keyword, "#ff678d"),
        (Syntax::String, "#5ecc71"),
        (Syntax::Number, "#68cdf2"),
        (Syntax::Comment, "#737373"),
        (Syntax::Type, "#d568ea"),
        (Syntax::Function, "#9d6afb"),
        (Syntax::Property, "#ffa359"),
        (Syntax::Variable, "#ffa359"),
        (Syntax::Parameter, "#a3a3a3"),
        (Syntax::Punctuation, "#636363"),
        (Syntax::Operator, "#08c0ef"),
        (Syntax::Heading, "#ff855e"),
        (Syntax::Link, "#9d6afb"),
    ]
    .into_iter()
    .fold(SyntaxTheme::from_kit(k), |theme, (kind, color)| {
        theme.with(kind, hex(color))
    })
}
