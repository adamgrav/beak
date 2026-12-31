use rune::{Key, KeyEvent, PayloadDragOutcome, Runtime, Shell, Tx};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tear_host::Failure;

use super::{
    Button, DT, FILES, Files, Model, OPENED, asked, check, current, send, shown, start,
    verify_fits, verify_tabs,
};
use crate::files::is_untitled;
use crate::kept::Kept;
use crate::panes::Target;
use crate::{State, app, commands, open_as, windows};

const MOST: usize = 4;

/// A window and the small ones that belong to it.
pub struct Windows {
    /// The main one comes first.
    all: Vec<(String, Runtime<State>)>,
    files: Files,
    /// The texts that were typed in files without a name, which change when they move.
    untitled: Vec<String>,
    /// A program runs in a terminal of the main window.
    program: bool,
}

/// The first number says in which window.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Step {
    /// One click on a file, which opens a preview, or two.
    Peek(usize, usize),
    Open(usize, usize),
    New(usize),
    Type(usize),
    Undo(usize),
    Save(usize),
    Close(usize),
    Reopen(usize),
    Split(usize),
    OtherSide(usize),
    /// Moves the tab to a small window of its own.
    Detach(usize),
    /// Drags the tab to another window.
    Drag(usize, usize),
    /// Moves all tabs back to the main window.
    Back(usize),
    CloseWindow(usize),
    /// Starts something in a terminal of the main window.
    Program,
    /// Something else writes this file.
    Written(usize),
    /// The app ends, and starts again from what was kept.
    Restart,
    /// The button of a question.
    Press(usize, Button),
}

/// Which window this is, whose it is, and its files and unsaved text.
fn brief(kept: &Value) -> [Value; 4] {
    let sides = [&kept["tabs"], &kept["beside"]["tabs"]];
    let tabs = sides.into_iter().filter_map(Value::as_array).flatten();
    let paths = tabs.map(|t| t["path"].clone()).collect();
    [&kept["id"], &kept["owner"], &paths, &kept["drafts"]].map(Value::clone)
}

impl Windows {
    fn state(&self, w: usize) -> &State {
        &self.all[w].1.state
    }

    /// Lets all windows do what they asked of each other.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.all.retain_mut(|(_, rt)| {
                rt.frame(DT);
                let closes = rt.take_shell_request() == Some(Shell::Close);
                if closes {
                    rt.state.closed();
                }
                !closes
            });
            let opened = OPENED.take();
            let started = opened.into_iter().map(|(key, app)| (key, start(app)));
            self.all.extend(started);
        }
    }

    fn run(&mut self, w: usize, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.all[w].1, f);
        self.settle();
    }

    fn menu(&mut self, w: usize, title: &'static str) {
        self.run(w, move |s, tx| commands::choose(title, s, tx));
    }

    fn key(&mut self, w: usize, key: Key) {
        self.run(w, |s, _| s.buffers.focus());
        self.all[w].1.key(KeyEvent::from(key));
        self.settle();
    }

    /// Notes that the text in the open tab of `w` was `before`.
    fn edited(&mut self, w: usize, before: &str) {
        let after = shown(self.state(w));
        if let Some(i) = current(self.state(w)) {
            return self.files.edited(i, after);
        }
        self.forget(before);
        self.untitled.extend((!after.is_empty()).then_some(after));
    }

    fn forget(&mut self, text: &str) {
        if let Some(at) = self.untitled.iter().position(|t| t == text) {
            self.untitled.remove(at);
        }
    }

    /// Checks that all text that was typed is there, once.
    fn nothing_lost(&self) -> Result<(), Failure> {
        let states = || self.all.iter().map(|(_, rt)| &rt.state);
        for ((name, _), typed) in FILES.iter().zip(&self.files.typed) {
            let drafts: Vec<_> = states().filter_map(|s| s.edits.draft(name)).collect();
            let expected: Vec<_> = typed.as_deref().into_iter().collect();
            check("nothing-lost", drafts == expected, || {
                format!("{name}: {drafts:?} is unsaved, not {expected:?}")
            })?;
            let open = states().filter(|s| s.has(name)).count();
            check("open-in-one-window", open <= 1, || {
                format!("{name} is open in {open} windows")
            })?;
        }
        let drafts = states().flat_map(|s| s.edits.drafts());
        let drafts = drafts.filter(|(path, ..)| is_untitled(path));
        let mut drafts: Vec<_> = drafts.map(|(.., text)| text.to_owned()).collect();
        let mut expected = self.untitled.clone();
        drafts.sort();
        expected.sort();
        check("nothing-untitled-lost", drafts == expected, || {
            format!("{drafts:?} is unsaved, not {expected:?}")
        })?;
        Ok(())
    }

    /// What is kept of each window that has anything open.
    fn kept(&self) -> Vec<Value> {
        let all = self.all.iter().map(|(_, rt)| rt.state.as_kept());
        let mut all: Vec<_> = all.map(|k| serde_json::to_value(k).unwrap()).collect();
        let none = Value::Array(Vec::new());
        all.retain(|k| k["owner"].is_null() || k["tabs"] != none || !k["beside"].is_null());
        all.sort_by_key(|k| k["id"].as_u64());
        all
    }

    /// The files that are open in any window.
    fn open_files(&self) -> Vec<&'static str> {
        let open = |name: &&str| self.all.iter().any(|(_, rt)| rt.state.has(name));
        FILES.iter().map(|(name, _)| *name).filter(open).collect()
    }

    fn forget_windows(&mut self) {
        for (key, _) in self.all.drain(..) {
            windows::closed(&key);
        }
    }

    fn open_main(&mut self, kept: Option<Kept>) {
        let root = Some(self.files.root.clone());
        let app = app("main".to_owned(), root, kept);
        self.all.push(("main".to_owned(), start(app)));
    }
}

impl Drop for Windows {
    fn drop(&mut self) {
        self.forget_windows();
        OPENED.take();
    }
}

#[test]
fn finder_batches_match_the_project_opened_by_the_previous_path() {
    use std::fs;

    let mut scene = Windows::start();
    let main = scene.files.root.clone();
    let project = main.join("one");
    let nested = project.join("two");
    let last = main.join("three");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir(&last).unwrap();
    for dir in [&project, &nested, &last] {
        fs::write(dir.join("new.txt"), "hello").unwrap();
    }
    let paths = [
        project.clone(),
        project.join("new.txt"),
        nested.clone(),
        nested.join("new.txt"),
        nested.clone(),
        last.clone(),
        last.join("new.txt"),
        main.join("a.txt"),
    ];
    scene.run(0, move |s, tx| s.open_from_outside(&paths, tx));
    scene.settle();
    let occurrences = |dir: &std::path::Path| {
        scene
            .all
            .iter()
            .filter(|(_, rt)| rt.state.edits.root == dir)
            .count()
    };
    for root in [&main, &project, &nested, &last] {
        assert_eq!(occurrences(root), 1, "{root:?}");
        let s = &scene
            .all
            .iter()
            .find(|(_, rt)| rt.state.edits.root == *root)
            .unwrap()
            .1
            .state;
        assert_eq!(s.buffers.open.len(), 1);
        assert!(s.has(if *root == main { "a.txt" } else { "new.txt" }));
    }
    assert_eq!(scene.all.len(), 4);
}

#[test]
fn finder_lets_another_blank_window_adopt_the_nested_folder_first() {
    let mut scene = Windows::start();
    let nested = scene.files.root.join("nested");
    std::fs::create_dir(&nested).unwrap();
    let file = nested.join("note");
    std::fs::write(&file, "draft").unwrap();
    let paths = [nested.clone(), file, nested.clone()];
    open_as(None, |_| None);
    scene.settle();
    windows::focused(&scene.all[1].0);
    scene.run(0, move |s, tx| s.open_from_outside(&paths, tx));
    assert_eq!(scene.all.len(), 2);
    assert!(scene.state(0).buffers.open.is_empty());
    assert_eq!(scene.state(1).edits.root, nested);
    assert!(scene.state(1).has("note"));
}

#[test]
fn finder_waits_for_a_pending_project_across_separate_batches() {
    for with_first_file in [false, true] {
        let mut scene = Windows::start();
        let nested = scene.files.root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let mut first = vec![nested.clone()];
        if with_first_file {
            let path = nested.join("first");
            std::fs::write(&path, "first").unwrap();
            first.push(path);
        }
        let second = [nested.join("second")];
        std::fs::write(&second[0], "second").unwrap();
        open_as(None, |_| None);
        scene.settle();
        windows::focused(&scene.all[1].0);
        scene.run(0, move |s, tx| {
            s.open_from_outside(&first, tx);
            windows::focused(&s.key);
            s.open_from_outside(&second, tx);
        });
        assert_eq!(scene.all.len(), 2);
        assert!(scene.state(0).buffers.open.is_empty());
        assert_eq!(scene.state(1).edits.root, nested);
        assert_eq!(scene.state(1).has("first"), with_first_file);
        assert!(scene.state(1).has("second"));
    }
}

impl Model for Windows {
    const ID: &'static str = "windows";
    const ABOUT: &'static str = "Move tabs between a window and its small ones";
    type Step = Step;

    fn start() -> Windows {
        windows::closed("main");
        let mut all = Windows {
            all: Vec::new(),
            files: Files::new(),
            untitled: Vec::new(),
            program: false,
        };
        all.open_main(None);
        all
    }

    fn steps(&self) -> Vec<Step> {
        let mut steps = Vec::new();
        for (w, (_, rt)) in self.all.iter().enumerate() {
            let s = &rt.state;
            if let Some((paths, buttons)) = asked(s) {
                // Saving a file without a name would ask where.
                let ok = |b: &Button| {
                    !matches!(b, Button::Save) || !paths.iter().any(|p| is_untitled(p))
                };
                let buttons = buttons.into_iter().filter(ok);
                steps.extend(buttons.map(|b| Step::Press(w, b)));
                continue;
            }
            steps.extend((0..FILES.len()).flat_map(|i| [Step::Peek(w, i), Step::Open(w, i)]));
            steps.extend([Step::New(w), Step::Reopen(w), Step::CloseWindow(w)]);
            if s.is_small() {
                steps.push(Step::Back(w));
            }
            if s.beside.is_some() {
                steps.push(Step::OtherSide(w));
            }
            if s.buffers.open.is_empty() {
                continue;
            }
            steps.extend([Step::Type(w), Step::Type(w), Step::Undo(w)]);
            steps.extend([Step::Close(w), Step::Split(w)]);
            if current(s).is_some() {
                steps.push(Step::Save(w));
            }
            if self.all.len() < MOST {
                steps.push(Step::Detach(w));
            }
            let free = |to: &usize| *to != w && self.state(*to).edits.ask.is_none();
            let others = (0..self.all.len()).filter(free);
            steps.extend(others.map(|to| Step::Drag(w, to)));
        }
        steps.extend((0..FILES.len()).map(Step::Written));
        steps.push(Step::Restart);
        let starts = !self.program && self.state(0).edits.ask.is_none();
        steps.extend(starts.then_some(Step::Program));
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        match step {
            Step::Peek(w, i) | Step::Open(w, i) => {
                let keep = matches!(step, Step::Open(..));
                self.run(w, move |s, tx| s.open(FILES[i].0, None, keep, tx));
                let shows = self.all.iter().any(|(_, rt)| current(&rt.state) == Some(i));
                check("opens", shows, || format!("no window shows {}", FILES[i].0))?;
            }
            Step::New(w) => self.run(w, State::new_tab),
            Step::Type(w) => {
                let letter = self.files.letter();
                let before = shown(self.state(w));
                self.key(w, Key::Text(letter.to_string()));
                let after = shown(self.state(w));
                check("types", after != before && after.contains(letter), || {
                    format!("{before:?} became {after:?}")
                })?;
                self.edited(w, &before);
            }
            Step::Undo(w) => {
                let before = shown(self.state(w));
                self.key(w, Key::Command('z'));
                self.edited(w, &before);
            }
            Step::Save(w) => {
                let i = current(self.state(w)).unwrap();
                self.menu(w, "Save");
                self.files.saved(i, false);
            }
            Step::Close(w) => self.menu(w, "Close Tab"),
            Step::Reopen(w) => self.menu(w, "Reopen Closed Tab"),
            Step::Split(w) => self.menu(w, "Split Editor"),
            Step::OtherSide(w) => self.run(w, |s, tx| s.use_side(!s.right, tx)),
            Step::Detach(w) => self.menu(w, "Move Tab to a New Window"),
            Step::Back(w) => self.menu(w, "Move Tabs Back to Main Window"),
            Step::Drag(from, to) => {
                let before = self.open_files();
                let s = self.state(from);
                let (side, path) = (s.buffers.id, s.buffers.current().unwrap().path.clone());
                let tab = s.dragged(side, &path);
                send(&self.all[to].1, move |s, tx| {
                    s.dropped(&tab, Target::In(s.buffers.id, None), tx);
                });
                // It hears of it before anything else happens.
                self.all[to].1.frame(DT);
                self.run(from, move |s, tx| {
                    s.drag_ended(side, &path, PayloadDragOutcome::Dropped, tx);
                });
                let after = self.open_files();
                check("drag-keeps-tabs", before == after, || {
                    format!("{before:?} became {after:?}")
                })?;
            }
            Step::CloseWindow(w) => self.menu(w, "Close Window"),
            Step::Written(i) => {
                self.files.write(i);
                for (_, rt) in &self.all {
                    send(rt, |s, _| s.refresh());
                }
                self.settle();
            }
            Step::Program => {
                self.run(0, |s, _| s.terminals.pretended.push("vim".to_owned()));
                self.program = true;
            }
            Step::Restart => {
                self.program = false;
                let before = self.kept();
                self.forget_windows();
                let (main, small): (Vec<_>, Vec<_>) =
                    before.iter().partition(|k| k["owner"].is_null());
                let kept = |k: &Value| serde_json::from_value::<Kept>(k.clone()).unwrap();
                self.open_main(main.first().map(|k| kept(k)));
                for k in small {
                    let k = kept(k);
                    open_as(k.folder(), |_| Some(k));
                }
                self.settle();
                // A side with nothing but an empty tab does not come back.
                let brief = |all: &[Value]| all.iter().map(brief).collect::<Vec<_>>();
                let (before, after) = (brief(&before), brief(&self.kept()));
                check("comes-back", before == after, || {
                    format!("{before:?} became {after:?}")
                })?;
            }
            Step::Press(w, button) => {
                let s = self.state(w);
                let (paths, _) = asked(s).unwrap_or_default();
                let untitled = paths.iter().filter(|p| is_untitled(p));
                let untitled = untitled.filter_map(|p| Some(s.edits.draft(p)?.to_owned()));
                let untitled: Vec<_> = untitled.collect();
                button.press(&mut self.all[w].1)?;
                self.settle();
                // With more unsaved text by now, it asks about all of it before it discards any.
                let asks = self.all.get(w).and_then(|(_, rt)| asked(&rt.state));
                let again = asks.is_some_and(|(all, _)| {
                    all.len() > paths.len() && paths.iter().all(|p| all.contains(p))
                });
                if again && matches!(button, Button::Discard | Button::DiscardMine) {
                    return self.nothing_lost();
                }
                self.program &= !matches!(button, Button::CloseAnyway);
                self.files.answered(button, &paths);
                if matches!(button, Button::Discard) {
                    untitled.iter().for_each(|t| self.forget(t));
                }
            }
        }
        self.nothing_lost()?;
        if self.all.first().is_none_or(|(key, _)| key != "main") {
            check("asks-before-it-ends-programs", !self.program, String::new)?;
            // Those with text that was typed meanwhile ask about it, on their own from now on.
            for (_, rt) in &self.all {
                let asks = asked(&rt.state).is_some() && !rt.state.is_small();
                check("small-ones-close-or-ask", asks, String::new)?;
            }
            if !self.all.is_empty() {
                self.forget_windows();
                self.files = Files::new();
                self.untitled.clear();
            }
            self.open_main(None);
        }
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        self.files.verify()?;
        self.nothing_lost()?;
        for (w, (_, rt)) in self.all.iter().enumerate() {
            let s = &rt.state;
            verify_fits(rt)?;
            verify_tabs(s)?;
            check("others-are-small", s.is_small() == (w > 0), || {
                format!("window {w}")
            })?;
            let empty = s.panes().all(|p| p.open.is_empty()) && s.edits.ask.is_none();
            check("empty-small-one-closes", w == 0 || !empty, || {
                format!("window {w}")
            })?;
        }
        Ok(())
    }
}
