//! Updating, in a whole window without a screen.
use std::path::Path;

use rune::Runtime;

use super::{DT, Files, OPENED, cut_off, send, start};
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
    update::pretend(Phase::Busy(vec![crate::terminal::Job::example("cargo")]));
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

/// Lets the line at the bottom come to rest.
fn rest(rt: &mut Runtime<State>) {
    for _ in 0..60 {
        rt.frame(DT);
    }
}

#[test]
fn fits_in_a_window_without_a_folder() {
    windows::closed("main");
    let mut rt = start(app("main".to_owned(), None, None));
    assert_eq!(cut_off(&rt), [""; 0]);
    update::pretend(Phase::Available);
    rt.state.pill.open = true;
    rest(&mut rt);
    assert!(rt.find_by_role("button", "Download").is_ok());
    assert_eq!(cut_off(&rt), [""; 0]);
}

#[test]
fn shortens_the_path_before_the_name_of_the_folder() {
    let files = Files::new();
    let mut rt = window(&files.root);
    rt.state.title = "a-folder".to_owned();
    let path = format!("{}b.txt", "folder/".repeat(40));
    std::fs::create_dir_all(files.root.join(&path).parent().unwrap()).unwrap();
    std::fs::write(files.root.join(&path), "b").unwrap();
    let open = path.clone();
    send(&rt, move |s, tx| s.open(&open, None, true, tx));
    rest(&mut rt);
    let cut = |rt: &Runtime<State>, shown: &str| {
        let all = rt.elements();
        let bar = all.iter().filter(|e| e.path.starts_with("#0/bar"));
        let mut texts = bar.filter(|e| e.text.as_deref() == Some(shown));
        texts.next().expect("it is shown").text_cut
    };
    assert!(cut(&rt, &path));
    assert!(!cut(&rt, "a-folder"));
}

#[test]
fn fits_in_a_small_window() {
    let files = Files::new();
    let mut rt = window(&files.root);
    send(&rt, |s, tx| s.open("a.txt", None, true, tx));
    rt.frame(DT);
    send(&rt, |s, tx| {
        commands::choose("Move Tab to a New Window", s, tx)
    });
    rt.frame(DT);
    let (_, small) = OPENED.take().pop().expect("it was asked for");
    let mut small = start(small);
    rest(&mut small);
    assert!(small.state.is_small());
    assert_eq!(cut_off(&small), [""; 0]);
}
