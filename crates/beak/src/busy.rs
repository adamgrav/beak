//! What the worker was asked to do and has not finished. A hook, or a prompt for a key that nobody
//! sees, may keep Git from ever finishing, so what takes long is named and can be stopped.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use rune::{El, Tx, row, text};
use rune_kit::Kit;

use crate::State;
use crate::edit::{Ask, Then};
use crate::history;
use crate::theme::{MUTED, hex};
use crate::work::Op;

/// How long something takes before that is worth a word.
const LONG: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Busy {
    /// The first one is being done. Each with whether it can be stopped.
    ops: VecDeque<(&'static str, bool)>,
    since: Option<Instant>,
    /// The first one takes long.
    long: bool,
    stopping: bool,
}

impl Busy {
    pub fn begin(&mut self, op: &Op) {
        self.ops.push_back(op.doing());
        self.since.get_or_insert_with(Instant::now);
    }

    pub fn end(&mut self) {
        self.ops.pop_front();
        self.since = self.any().then(Instant::now);
        (self.long, self.stopping) = (false, false);
    }

    pub fn any(&self) -> bool {
        !self.ops.is_empty()
    }
}

impl State {
    /// Notes what takes long, and asks about it if it keeps the window from closing. Says whether
    /// there is something new to show.
    pub fn poll_busy(&mut self, tx: &mut Tx) -> bool {
        let Some(since) = self.busy.since else {
            return false;
        };
        let mut any = false;
        if !self.busy.long {
            let left = LONG.saturating_sub(since.elapsed());
            if !left.is_zero() {
                tx.wake_after(left);
                return false;
            }
            self.busy.long = true;
            any = true;
        }
        if !self.busy.stopping
            && self.edits.ask.is_none()
            && let Some(then) = self.leaving.take()
        {
            self.edits.ask = Some(Ask::Busy(then));
            any = true;
        }
        any
    }

    /// What is being done, and whether it can be stopped.
    pub fn doing(&self) -> Option<(&'static str, bool)> {
        self.busy.ops.front().copied()
    }

    /// Has Git stop what it does, and goes on with `then` after that, if given.
    pub fn stop_git(&mut self, then: Option<Then>) {
        self.edits.ask.take_if(|ask| matches!(ask, Ask::Busy(_)));
        self.leaving = then;
        if let Some(worker) = &self.worker {
            self.busy.stopping = true;
            worker.stop();
        }
    }
}

/// Names what takes long, for the bar at the top.
pub fn view(s: &State, k: &Kit) -> Option<El> {
    let (doing, stops) = s.doing().filter(|_| s.busy.long)?;
    let doing = if s.busy.stopping {
        "Stopping\u{2026}"
    } else {
        doing
    };
    let stop = (stops && !s.busy.stopping).then(|| {
        history::link("stop", "Stop".to_owned(), k)
            .on_press(|s: &mut State, _: &mut Tx| s.stop_git(None))
    });
    Some(
        row()
            .key("busy")
            .items_center()
            .shrink()
            .min_w(44.0)
            .child(
                text(doing)
                    .font(k.ty.ui)
                    .color(hex(MUTED))
                    .truncate()
                    .min_w(0.0)
                    .shrink(),
            )
            .children(stop),
    )
}

#[cfg(test)]
mod tests {
    use rune::{QuitReason, QuitResponse};

    use super::*;
    use crate::simulate::{Button, Scene};

    impl Scene {
        fn quit(&mut self) -> QuitResponse {
            let answer = self.rt.request_quit(QuitReason::User);
            self.frames();
            answer
        }

        fn asks(&self) -> Option<&Ask> {
            self.rt.state.edits.ask.as_ref()
        }
    }

    #[test]
    fn finishing_git_asks_about_text_typed_while_waiting_to_close() {
        let mut scene = Scene::new("while-closing");
        scene.write("a", "initial\n");
        scene.run(|s, tx| {
            s.open("a", None, true, tx);
            s.run(Op::Stage {
                paths: vec!["a".to_owned()],
                check: vec![],
            });
            s.give_up(Then::CloseWindow, tx);
            assert!(s.leaving.is_some());
            s.buffers.current_mut().unwrap().edit.insert("later ");
            s.typed();
        });
        scene.work();
        assert_eq!(scene.rt.state.edits.draft("a"), Some("later initial\n"));
        assert!(
            matches!(scene.asks(), Some(Ask::Unsaved(paths, Then::CloseWindow)) if paths == &["a"])
        );
    }

    #[test]
    fn quitting_waits_for_git_until_that_is_stopped() {
        let mut s = Scene::new("busy");
        s.write("a", "a\n");
        s.run(|s, _| {
            s.run(Op::Stage {
                paths: vec!["a".to_owned()],
                check: vec![],
            })
        });
        assert_eq!(s.quit(), QuitResponse::Defer);
        assert!(s.asks().is_none() && !s.shows("Stop"));

        std::thread::sleep(LONG);
        s.frames();
        assert!(matches!(s.asks(), Some(Ask::Busy(Then::Quit))));
        assert!(s.shows("Stop"));
        s.press(Button::Cancel);
        assert!(s.asks().is_none() && s.rt.state.leaving.is_none());

        assert_eq!(s.quit(), QuitResponse::Defer);
        s.press(Button::StopIt);
        assert!(s.asks().is_none() && s.rt.state.leaving.is_some());
        s.work();
        // It goes on by itself once Git is done.
        assert!(s.rt.state.doing().is_none() && s.rt.state.leaving.is_none());
        assert_eq!(s.quit(), QuitResponse::Quit);
    }

    #[test]
    fn quitting_asks_before_it_ends_programs() {
        let mut s = Scene::new("ends");
        s.run(|s, tx| s.new_terminal(tx));
        s.until(|s| s.terminals.any());
        s.rt.state.type_in_terminal("sleep 60\r");
        s.until(|s| crate::terminal::names(&s.terminals.to_end()) == ["sleep"]);
        assert_eq!(s.quit(), QuitResponse::Defer);
        assert!(
            matches!(s.asks(), Some(Ask::Ends(all, _)) if crate::terminal::names(all) == ["sleep"])
        );
        s.press(Button::Cancel);
        assert_eq!(s.quit(), QuitResponse::Defer);
        s.press(Button::QuitAnyway);
        assert_eq!(s.quit(), QuitResponse::Quit);
    }

    #[test]
    fn nothing_is_asked_when_the_computer_shuts_down() {
        let mut s = Scene::new("shuts-down");
        s.rt.state.terminals.pretended.push("vim".to_owned());
        let end = s.rt.request_quit(QuitReason::SessionEnd);
        assert_eq!(end, QuitResponse::Quit);
    }

    #[test]
    fn says_what_is_wrong_with_the_repository_beside_the_files() {
        let mut s = Scene::new("trouble");
        s.write("a", "a\n");
        s.commit("a");
        s.work();
        let index = s.root.join(".git/index");
        let good = std::fs::read(&index).unwrap();
        std::fs::write(&index, "no index").unwrap();
        s.run(|s, tx| s.show(crate::Screen::Changes, tx));
        s.work();
        assert!(s.rt.state.error.is_none() && s.rt.state.trouble.is_some());
        assert!(s.shows("Try Again"));
        s.run(|s, tx| s.open("a", None, true, tx));
        assert!(s.rt.state.has("a"));
        std::fs::write(&index, good).unwrap();
        s.work();
        assert!(s.rt.state.trouble.is_none() && !s.shows("Try Again"));
    }
}
