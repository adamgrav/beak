//! Updating, in a whole window without a screen.
use std::path::Path;

use rune::Runtime;

use super::{DT, Files, send, start};
use crate::update::{self, Phase};
use crate::{State, app, commands, windows};

fn window(root: &Path) -> Runtime<State> {
    windows::closed("main");
    start(app("main".to_owned(), Some(root.to_owned()), None))
}

#[test]
fn restarts_after_another_folder_was_opened() {
    let (one, two) = (Files::new(), Files::new());
    let mut rt = window(&one.root);
    let root = two.root.clone();
    send(&rt, move |s, tx| s.change_folder(&root, tx));
    rt.frame(DT);
    assert_eq!(rt.state.edits.root, two.root);
    update::pretend(Phase::Ready);
    rt.state.restart_updated();
    assert_eq!(update::now(), Phase::Restarting);
}

#[test]
fn says_what_there_is_and_can_be_sent_away() {
    let files = Files::new();
    let mut rt = window(&files.root);
    let press = |rt: &mut Runtime<State>, label: &str| {
        let pressed = rt.try_click_by_role("button", label).is_ok();
        rt.frame(DT);
        pressed
    };
    update::pretend(Phase::Available);
    rt.frame(DT);
    // Nobody asked, so only the title bar says it.
    assert!(!rt.state.pill.open);
    assert!(press(&mut rt, "Update available"));
    assert!(rt.state.pill.open);
    assert!(press(&mut rt, "Dismiss"));
    assert!(!rt.state.pill.open);
    assert_eq!(update::now(), Phase::Available);
    // It does not end programs that nobody was told of, whichever window is asked next.
    update::pretend(Phase::Busy(vec!["cargo".to_owned()]));
    rt.frame(DT);
    assert!(press(&mut rt, "Restart to update"));
    assert!(matches!(update::now(), Phase::Busy(_)));
    assert!(press(&mut rt, "Dismiss"));
    assert_eq!(update::now(), Phase::Ready);
    assert!(!rt.state.pill.open);
    assert!(press(&mut rt, "Restart to update"));
    // Without a screen, nothing may quit, so it is ready again by now.
    assert!(rt.state.pill.open);
}

#[test]
fn restarts_with_its_keys_only_when_there_is_something_to_restart_for() {
    let files = Files::new();
    let mut rt = window(&files.root);
    for phase in [Phase::Idle, Phase::Available, Phase::Loading(5)] {
        update::pretend(phase.clone());
        send(&rt, |s, tx| commands::choose("Restart to Update", s, tx));
        rt.frame(DT);
        assert_eq!(update::now(), phase);
    }
    let listed = || commands::listed().any(|(_, title, _)| title == "Restart to Update");
    assert!(!listed());
    update::pretend(Phase::Ready);
    assert!(listed());
    send(&rt, |s, tx| {
        commands::choose("Restart to Update", s, tx);
        assert_eq!(update::now(), Phase::Restarting);
    });
    rt.frame(DT);
    assert!(rt.state.pill.open);
}
