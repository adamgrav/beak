use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Key, KeyEvent, Runtime, Tx};
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{DT, Model, OPENED, check, cut_off, send, start};
use crate::edit::{Ask, Then};
use crate::update::{self, Phase};
use crate::work::Worker;
use crate::{LEAST, RAIL_W, State, app, commands, settings, windows};

/// How large windows are made.
const SIZES: [(f32, f32); 5] = [
    (1440.0, 900.0),
    (1000.0, 1200.0),
    (900.0, 600.0),
    (700.0, 900.0),
    LEAST,
];
/// How much the sidebar has to leave for the rest to fit.
const ROOM: f32 = 290.0;
const LONG: &str = "docs/a folder with quite a long name/another file whose name is far too long for \
                    any tab or sidebar.md";
const FILES: [&str; 4] = ["a.txt", "page.md", "lines.rs", LONG];

/// What is chosen from the menus. The rest asks the system for something, or shows nothing.
const COMMANDS: [&str; 32] = [
    "New Tab",
    "New Folder\u{2026}",
    "Go to File\u{2026}",
    "Rename\u{2026}",
    "Close Tab",
    "Close Saved Tabs",
    "Reopen Closed Tab",
    "Find",
    "Replace",
    "Replace in All Files",
    "Go to Line\u{2026}",
    "Next Change",
    "Command Palette\u{2026}",
    "Search",
    "Files",
    "Changes",
    "Markdown Source",
    "Show or Hide Outline",
    "Go to Heading\u{2026}",
    "Next Tab",
    "Split Editor",
    "Move Tab to the Other Side",
    "Zoom In",
    "Zoom Out",
    "Actual Size",
    "Show or Hide Sidebar",
    "Terminal",
    "Unified or Split Diff",
    "Edit in Diff",
    "Amend Last Commit\u{2026}",
    "Show or Hide Blame",
    "Add Review Note",
];

/// A window of any size, with anything open.
pub struct Layout {
    rt: Runtime<State>,
    /// The one that a small window belongs to.
    owner: Option<Runtime<State>>,
    root: PathBuf,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Kind {
    Blank,
    Folder,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Notice {
    Said,
    Unsaved,
    Changed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum Step {
    Window(Kind),
    /// Goes on in a small window with the tab that is open.
    Detach,
    Size(usize),
    Open(usize),
    /// One of the menu's, by its place.
    Choose(usize),
    /// What there is to say about updates, by its place.
    Update(usize),
    Dismiss,
    Ask(Notice),
    Answer,
    Type(char),
    Press(Pressed),
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Pressed {
    Escape,
    Enter,
    Down,
}

fn phases() -> [Phase; 10] {
    let why =
        "The download did not arrive whole, and there was no way to go on with it from there.";
    [
        Phase::Checking,
        Phase::Current,
        Phase::Available,
        Phase::Loading(100),
        Phase::Ready,
        Phase::Busy(vec![crate::terminal::Job::example(
            "a-program-with-a-long-name",
        )]),
        Phase::Busy(vec![
            crate::terminal::Job::example("cargo"),
            crate::terminal::Job::example("vim"),
        ]),
        Phase::ByHand(why),
        Phase::Failed(why.to_owned()),
        Phase::Updated,
    ]
}

fn git(root: &PathBuf, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(root).args(args).output();
    assert!(out.unwrap().status.success(), "{args:?}");
}

impl Layout {
    /// Lets what moves come to rest.
    fn rest(&mut self) {
        for _ in 0..40 {
            self.rt.frame(DT);
        }
    }

    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.rt, f);
        self.rest();
    }

    fn open(root: &std::path::Path, kind: Kind) -> Runtime<State> {
        windows::closed("main");
        let folder = matches!(kind, Kind::Folder).then(|| root.to_owned());
        let mut rt = start(app("main".to_owned(), folder, None));
        if matches!(kind, Kind::Folder) {
            let worker = Worker::hold(root.to_owned());
            worker.deliver();
            rt.state.worker = Some(worker);
        }
        rt
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        OPENED.take();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn blame_fits_a_zoomed_split_with_a_long_subject() {
    let mut scene = Layout::start();
    for step in [
        Step::Size(3),
        Step::Update(0),
        Step::Choose(30),
        Step::Open(1),
        Step::Choose(20),
        Step::Choose(22),
    ] {
        scene.step(step).unwrap();
    }
    for _ in 0..40 {
        if scene
            .rt
            .elements()
            .iter()
            .any(|e| e.path.contains("/blame/") && e.path.ends_with("/commit"))
        {
            scene.verify().unwrap();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        scene.rest();
    }
    panic!("the blame result never appeared");
}

#[test]
fn the_change_preview_keeps_revert_and_close_visible_in_a_narrow_split() {
    let mut scene = Layout::start();
    for step in [
        Step::Size(3),
        Step::Update(0),
        Step::Open(0),
        Step::Press(Pressed::Enter),
        Step::Choose(20),
        Step::Choose(11),
    ] {
        scene.step(step).unwrap();
    }
    for size in [3, 4, 0] {
        scene.step(Step::Size(size)).unwrap();
        scene.verify().unwrap();
        for name in ["Revert", "Close"] {
            assert!(
                scene.rt.elements().iter().any(|e| {
                    e.path.contains("/peek/bar/")
                        && e.label.as_deref() == Some(name)
                        && e.visible[2] >= 22.0
                        && e.visible[3] >= 22.0
                }),
                "{name} isn't visible"
            );
        }
    }
}

#[test]
fn keep_note_and_cancel_stay_visible_on_a_split_diff() {
    use rune_kit::diff::{LineRange, LineRef, Side};
    for side in [Side::New, Side::Old] {
        let mut scene = Layout::start();
        scene.run(|s, tx| {
            s.show(crate::Screen::Changes, tx);
            s.open_all(tx);
        });
        scene.run(move |s, _| {
            let at = LineRef::new(side, 8);
            s.write_note(LineRange {
                file: 0,
                start: at,
                end: at,
            });
        });
        for width in [1180.0, 820.0, 700.0, LEAST.0] {
            scene.rt.set_viewport((width, 760.0), 1.0);
            scene.rest();
            let elements = scene.rt.elements();
            for (name, least) in [("Cancel", 36.0), ("Add Note", 46.0)] {
                let button = elements
                    .iter()
                    .find(|e| e.path.contains("/note/") && e.label.as_deref() == Some(name))
                    .unwrap_or_else(|| panic!("no {name} with window width {width}"));
                assert!(
                    button.visible[2] >= least && button.visible[3] >= 24.0,
                    "{name} at {width} is clipped to {:?}",
                    button.visible
                );
            }
        }
    }
}

impl Model for Layout {
    const ID: &'static str = "layout";
    const ABOUT: &'static str = "Show anything in a window of any size";
    type Step = Step;

    fn start() -> Layout {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("beak-layout-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(LONG).parent().unwrap()).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let wide = "a word and another ".repeat(30);
        let page = format!(
            "# Heading\n\n{wide}\n\n## A heading that goes on for {wide}\n\n| a | {wide} |\n|---|---|\n\
             | 1 | 2 |\n\n```rust\nfn main() {{}} // {wide}\n```\n\n- [ ] {wide}\n"
        );
        let lines: String = (0..200)
            .map(|i| format!("let line_{i} = \"{i}\";\n"))
            .collect();
        fs::write(root.join("a.txt"), "a\n").unwrap();
        fs::write(root.join("page.md"), &page).unwrap();
        fs::write(root.join("lines.rs"), &lines).unwrap();
        fs::write(root.join(LONG), &page).unwrap();
        let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
        git(
            &root,
            &[
                "init",
                "-q",
                "-b",
                &format!("a-branch/{}", "long-".repeat(12)),
            ],
        );
        git(&root, &["add", "-A"]);
        git(&root, &[&who[..], &["commit", "-qm", &wide]].concat());
        fs::write(root.join("lines.rs"), lines.replace("_7", "_seven")).unwrap();
        fs::write(root.join(LONG), page.replace("word", "phrase")).unwrap();
        git(&root, &["add", "lines.rs"]);
        fs::write(root.join("new.txt"), &wide).unwrap();
        settings::set_zoom(None);
        update::pretend(Phase::Idle);
        let rt = Layout::open(&root, Kind::Folder);
        let mut all = Layout {
            rt,
            owner: None,
            root,
        };
        all.rest();
        all
    }

    fn steps(&self) -> Vec<Step> {
        let s = &self.rt.state;
        let mut steps: Vec<_> = (0..SIZES.len()).map(Step::Size).collect();
        steps.extend((0..phases().len()).map(Step::Update));
        if s.pill.open {
            steps.push(Step::Dismiss);
        }
        if s.edits.ask.is_some() {
            steps.extend(std::iter::repeat_n(Step::Answer, 6));
            return steps;
        }
        steps.extend([Step::Window(Kind::Blank), Step::Window(Kind::Folder)]);
        steps.extend([Notice::Said, Notice::Unsaved, Notice::Changed].map(Step::Ask));
        steps.extend([Pressed::Escape, Pressed::Enter, Pressed::Down].map(Step::Press));
        steps.extend(['a', '/'].map(Step::Type));
        if s.edits.has_folder() {
            for _ in 0..3 {
                steps.extend((0..FILES.len()).map(Step::Open));
            }
        }
        if !s.is_small() && s.buffers.current().is_some() {
            steps.extend([Step::Detach, Step::Detach]);
        }
        steps.extend((0..COMMANDS.len()).map(Step::Choose));
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        match step {
            Step::Window(kind) => {
                self.owner = None;
                self.rt = Layout::open(&self.root, kind);
                self.rest();
            }
            Step::Detach => {
                self.run(|s, tx| commands::choose("Move Tab to a New Window", s, tx));
                if let Some((_, small)) = OPENED.take().pop() {
                    let small = start(small);
                    self.owner = Some(std::mem::replace(&mut self.rt, small));
                }
                self.rest();
            }
            Step::Size(i) => {
                self.rt.set_viewport(SIZES[i], 1.0);
                self.rest();
            }
            Step::Open(i) => self.run(move |s, tx| s.open(FILES[i], None, true, tx)),
            Step::Choose(i) => {
                self.run(move |s, tx| commands::choose(COMMANDS[i], s, tx));
                // What it leaves to the other window is not to be seen here.
                OPENED.take();
            }
            Step::Update(i) => {
                update::pretend(phases()[i].clone());
                self.run(|s, _| s.pill.open = true);
            }
            Step::Dismiss => {
                // It may have gone by itself.
                let _ = self.rt.try_click_by_role("button", "Dismiss");
                self.rest();
            }
            Step::Ask(notice) => self.run(move |s, _| {
                let paths = FILES.map(str::to_owned).to_vec();
                s.edits.ask = Some(match notice {
                    Notice::Said => Ask::Notice("Couldn\u{2019}t save", LONG.repeat(4)),
                    Notice::Unsaved => Ask::Unsaved(paths, Then::Stay),
                    Notice::Changed => Ask::Changed(paths, Then::Stay),
                });
            }),
            Step::Answer => self.run(|s, _| s.edits.ask = None),
            Step::Type(c) => {
                self.rt.key(KeyEvent::from(Key::Text(c.to_string())));
                self.rest();
            }
            Step::Press(key) => {
                let key = match key {
                    Pressed::Escape => Key::Escape,
                    Pressed::Enter => Key::Enter,
                    Pressed::Down => Key::Down,
                };
                self.rt.key(KeyEvent::from(key));
                self.rest();
            }
        }
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        let mut cut = cut_off(&self.rt);
        // Zoomed in, the sidebar may leave next to nothing. Whoever does that can close it.
        let s = &self.rt.state;
        let beside = self.rt.viewport().0 - RAIL_W - s.sidebar.shown_width();
        if !s.is_small() && beside < ROOM {
            cut.retain(|at| !at.starts_with("#0/body/shell"));
        }
        check("fits", cut.is_empty(), || cut.join("\n"))
    }
}
