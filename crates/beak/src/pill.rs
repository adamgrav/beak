//! What there is to say about updating Beak, in one line at the bottom right that is in nobody's way.
use std::time::{Duration, Instant};

use rune::{Color, Cursor, Edge, El, Icon, Spring, Transition, Tx, icon, row, text};
use rune_kit::{Kit, Loader, ProgressCircle};

use crate::theme::{ADDED, DELETED, MODIFIED, MUTED, PANEL, RENAMED, SEPARATOR, TEXT, hex};
use crate::update::{self, Phase};
use crate::{State, commands, icons};

/// How long it stays when there is nothing to do.
const STAYS: Duration = Duration::from_secs(4);
const INSET: f32 = 16.0;

/// Whether a window shows it, and until when.
#[derive(Default)]
pub struct Pill {
    pub open: bool,
    until: Option<Instant>,
}

impl State {
    fn close_pill(&mut self) {
        self.pill = Pill::default();
        update::settle();
    }

    /// Takes it away once it was there for long enough. Says whether it is gone now.
    pub fn poll_pill(&mut self, tx: &mut Tx) -> bool {
        if !self.pill.open || !matches!(update::now(), Phase::Current | Phase::Updated) {
            self.pill.until = None;
            return false;
        }
        let until = *self
            .pill
            .until
            .get_or_insert_with(|| Instant::now() + STAYS);
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.close_pill();
            return true;
        }
        tx.wake_after(left);
        false
    }

    fn open_releases(&mut self, tx: &mut Tx) {
        self.close_pill();
        if let Err(e) = tx.open_url(update::RELEASES) {
            self.notice("Couldn\u{2019}t open the page", e.to_string());
        }
    }
}

/// The programs that end, by name if there is only one.
fn ends(programs: &[String]) -> String {
    match programs {
        [one] => format!("Restarting ends {one}"),
        all => format!("Restarting ends {} programs", all.len()),
    }
}

fn line(phase: &Phase) -> String {
    match phase {
        Phase::Idle | Phase::Checking => "Looking for updates\u{2026}",
        Phase::Current | Phase::Updated => "Beak is up to date",
        Phase::Available => "Update available",
        Phase::Loading(_) => "Downloading update",
        Phase::Ready => "Update ready",
        Phase::Busy(programs) => return ends(&crate::terminal::names(programs)),
        Phase::Restarting => "Restarting\u{2026}",
        Phase::ByHand(why) => why,
        Phase::Failed(_) => "Couldn\u{2019}t update. Nothing has changed.",
    }
    .to_owned()
}

/// What to say to whoever points at it.
fn more(phase: &Phase) -> Option<String> {
    match phase {
        Phase::Failed(why) => Some(why.clone()),
        Phase::Busy(programs) if programs.len() > 1 => {
            Some(crate::terminal::names(programs).join(", "))
        }
        _ => None,
    }
}

fn sign(phase: &Phase, k: &Kit) -> El {
    let glyph = |glyph: &'static Icon, color| icon(glyph, 16.0).color(hex(color));
    match phase {
        Phase::Idle | Phase::Checking | Phase::Restarting => {
            Loader::new().size(16.0).color(hex(TEXT)).build(k)
        }
        Phase::Loading(percent) => ProgressCircle::new(*percent as f32 / 100.0)
            .size(16.0)
            .color(hex(MODIFIED))
            .track_color(hex(SEPARATOR))
            .label("Downloading update")
            .build(k),
        Phase::Available => glyph(&icons::DOWNLOAD, MODIFIED),
        Phase::Ready | Phase::Current | Phase::Updated => glyph(&icons::DONE, ADDED),
        Phase::Busy(_) => glyph(&icons::TERMINAL, RENAMED),
        Phase::ByHand(_) => glyph(&icons::ALERT, RENAMED),
        Phase::Failed(_) => glyph(&icons::ALERT, DELETED),
    }
}

struct Look {
    fill: Color,
    hover: Color,
    text: Color,
}

fn button(label: &str, keys: &str, look: Look, k: &Kit, run: fn(&mut State, &mut Tx)) -> El {
    row()
        .key("do")
        .h(28.0)
        .px(12.0)
        .gap(8.0)
        .center()
        .shrink_by(0.0)
        .radius(14.0)
        .fill(look.fill)
        .hover(look.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.to_owned())
        .on_press(run)
        .child(text(label.to_owned()).font(k.ty.ui).color(look.text))
        .children((!keys.is_empty()).then(|| {
            text(commands::symbols(keys))
                .font(k.ty.ui)
                .color(look.text.alpha(0.8))
        }))
}

fn action(phase: &Phase, k: &Kit) -> Option<El> {
    let plain = || Look {
        fill: hex(SEPARATOR),
        hover: hex("#383838"),
        text: hex(TEXT),
    };
    let blue = Look {
        fill: hex("#0a2c43"),
        hover: hex("#0e3b59"),
        text: hex("#6cc6ff"),
    };
    let red = Look {
        fill: hex("#4a1d20"),
        hover: hex("#5d2529"),
        text: hex("#ff9aa2"),
    };
    Some(match phase {
        Phase::Available => button("Download", "", plain(), k, |s, _| s.load_update()),
        Phase::Ready => button("Restart", commands::RESTART_KEYS, blue, k, |s, _| {
            s.restart_updated();
        }),
        Phase::Busy(_) => button("Restart anyway", "", red, k, |s, _| s.restart_anyway()),
        Phase::ByHand(_) | Phase::Failed(_) => {
            button("Open Releases", "", plain(), k, State::open_releases)
        }
        _ => return None,
    })
}

/// The pill of this window, if it shows one. The window is `width` wide, and has something of the
/// height `above` at the bottom that it stays clear of.
pub fn view(s: &State, width: f32, above: f32, k: &Kit) -> Option<El> {
    if !s.pill.open {
        return None;
    }
    let phase = update::now();
    let said = text(line(&phase)).font(k.ty.ui).color(hex(TEXT));
    let said = said.truncate().shrink();
    let percent = match phase {
        Phase::Loading(percent) => Some(percent),
        _ => None,
    };
    let percent = percent.map(|percent| {
        // As wide with one digit as with three.
        row().w(40.0).justify_end().shrink_by(0.0).child(
            text(format!("{percent}%"))
                .font(k.ty.ui.features("'tnum' 1"))
                .color(hex(MUTED)),
        )
    });
    let close = (phase != Phase::Restarting).then(|| {
        row()
            .key("close")
            .w(28.0)
            .h(28.0)
            .center()
            .shrink_by(0.0)
            .radius(14.0)
            .hover(hex(SEPARATOR))
            .cursor(Cursor::Pointer)
            .role("button")
            .label("Dismiss")
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.close_pill();
                s.focus_editor(tx);
            })
            .child(icon(&icons::CLOSE, 16.0).color(hex(MUTED)))
    });
    let pill = row()
        .key("update-pill")
        .pin(None, None, Some(INSET), Some(above + INSET))
        .h(40.0)
        .max_w((width - 2.0 * INSET).max(0.0))
        .pl(13.0)
        .pr(if close.is_some() { 6.0 } else { 16.0 })
        .gap(10.0)
        .items_center()
        .radius(20.0)
        .fill(hex(PANEL))
        .border(1.0, hex(SEPARATOR))
        .role("status")
        .label(line(&phase))
        .child(row().shrink_by(0.0).child(sign(&phase, k)))
        .child(match more(&phase) {
            Some(more) => said.help(more),
            None => said,
        })
        .children(percent)
        .children(action(&phase, k))
        .children(close);
    let pill = k.elevate(pill, &k.elevation.floating);
    Some(
        pill.transition(Transition::move_edge(Edge::Bottom))
            .motion(Spring::new(0.28, 0.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_what_ends_and_no_version() {
        let all = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(ends(&all(&["cargo"])), "Restarting ends cargo");
        assert_eq!(ends(&all(&["cargo", "vim"])), "Restarting ends 2 programs");
        for phase in [Phase::Available, Phase::Loading(5), Phase::Ready] {
            assert!(!line(&phase).contains(|c: char| c.is_ascii_digit()));
        }
    }
}
