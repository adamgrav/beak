//! Tear uses a whole window without a screen, in ways that nobody would think of, and checks after
//! every step that no text was lost. `just simulate` starts it.
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Env, Key, KeyEvent, Runtime, Tx};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};

use crate::edit::Ask;
use crate::kept::Kept;
use crate::{State, app, commands, windows};

const DT: f64 = 1.0 / 60.0;
const FILES: [(&str, &str); 3] = [("a.txt", "a\n"), ("b.txt", "b\r\nb\r\n"), ("c.rs", "")];

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
enum Step {
    /// One click on a file, which opens a preview, or two.
    Peek(usize),
    Open(usize),
    Type,
    Undo,
    Save,
    Close,
    CloseOthers,
    CloseAll,
    Reopen,
    Split,
    Move,
    OtherSide,
    /// Something else writes the file.
    Written(usize),
    /// The app ends, and starts again from what was kept.
    Restart,
    /// The button of a question.
    Press(Button),
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
enum Button {
    Save,
    Discard,
    Cancel,
    DiscardMine,
    Overwrite,
    Ok,
}

impl Button {
    fn label(self) -> &'static str {
        match self {
            Button::Save => "Save",
            Button::Discard => "Discard edits",
            Button::Cancel => "Cancel",
            Button::DiscardMine => "Discard mine",
            Button::Overwrite => "Overwrite",
            Button::Ok => "OK",
        }
    }
}

struct Window {
    rt: Runtime<State>,
    root: PathBuf,
    /// What each file holds, and the unsaved text that the user typed.
    disk: [String; 3],
    typed: [Option<String>; 3],
    /// What the text was typed over.
    base: [String; 3],
    count: usize,
}

fn check(name: &str, ok: bool, what: impl FnOnce() -> String) -> Result<(), Failure> {
    if ok {
        Ok(())
    } else {
        Err(Failure::assert(name, what()))
    }
}

fn open(root: &std::path::Path, kept: Option<Kept>) -> Runtime<State> {
    windows::closed("main");
    let app = app("main".to_owned(), Some(root.to_owned()), kept);
    let mut rt = app.headless_runtime((1200.0, 800.0), Env::new(true, 1.0));
    // It would answer whenever it likes. The steps say when files changed.
    rt.state.worker = None;
    rt.state.loading = false;
    rt.frame(DT);
    rt
}

impl Window {
    fn new() -> Window {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("beak-model-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for (name, text) in FILES {
            fs::write(root.join(name), text).unwrap();
        }
        let root = fs::canonicalize(root).unwrap();
        let disk = FILES.map(|(_, text)| text.to_owned());
        Window {
            rt: open(&root, None),
            root,
            base: disk.clone(),
            disk,
            typed: [const { None }; 3],
            count: 0,
        }
    }

    /// Does this between two frames, as a click would.
    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        self.rt.state.handle.get().unwrap().update(f);
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn menu(&mut self, title: &'static str) {
        self.run(move |s, tx| commands::choose(title, s, tx));
    }

    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent::from(key));
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn current(&self) -> Option<usize> {
        let b = self.rt.state.buffers.current()?;
        FILES.iter().position(|(name, _)| *name == b.path)
    }

    /// The text that the open file would be saved as.
    fn shown(&self) -> String {
        self.rt.state.buffers.current().unwrap().text()
    }

    /// Whether the file `i` is written, given that it was not changed by something else meanwhile.
    fn saved(&mut self, i: usize, over: bool) {
        if (over || self.disk[i] == self.base[i])
            && let Some(text) = self.typed[i].take()
        {
            self.base[i].clone_from(&text);
            self.disk[i] = text;
        }
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        match step {
            Step::Peek(i) | Step::Open(i) => {
                let keep = matches!(step, Step::Open(_));
                self.run(move |s, tx| s.open(FILES[i].0, None, keep, tx));
                check("opens", self.current() == Some(i), || {
                    format!("{:?}", self.current())
                })?;
            }
            Step::Type => {
                let i = self.current().unwrap();
                let letter = char::from(b'A' + (self.count % 26) as u8);
                self.count += 1;
                let before = self.shown();
                self.run(|s, _| s.buffers.focus());
                self.key(Key::Text(letter.to_string()));
                let after = self.shown();
                // What an undo brought back is selected, and is typed over.
                check("types", after != before && after.contains(letter), || {
                    format!("{before:?} became {after:?}")
                })?;
                self.typed[i] = (after != self.base[i]).then_some(after);
            }
            Step::Undo => {
                let i = self.current().unwrap();
                self.run(|s, _| s.buffers.focus());
                self.key(Key::Command('z'));
                let after = self.shown();
                // Back at what the file held, it shows what the file holds now.
                let saved = after == self.disk[i];
                self.typed[i] = (!saved).then_some(after);
            }
            Step::Save => {
                let i = self.current().unwrap();
                self.menu("Save");
                self.saved(i, false);
            }
            Step::Close => self.menu("Close Tab"),
            Step::CloseOthers => self.menu("Close Other Tabs"),
            Step::CloseAll => self.menu("Close All Tabs"),
            Step::Reopen => self.menu("Reopen Closed Tab"),
            Step::Split => self.menu("Split Editor"),
            Step::Move => self.menu("Move Tab to the Other Side"),
            Step::OtherSide => self.run(|s, tx| s.use_side(!s.right, tx)),
            Step::Written(i) => {
                self.count += 1;
                self.disk[i] = format!("written {}\n", self.count);
                fs::write(self.root.join(FILES[i].0), &self.disk[i]).unwrap();
                self.run(|s, _| s.refresh());
            }
            Step::Restart => {
                let before = serde_json::to_value(self.rt.state.as_kept()).unwrap();
                let kept = serde_json::from_value(before.clone()).unwrap();
                self.rt = open(&self.root, Some(kept));
                let after = serde_json::to_value(self.rt.state.as_kept()).unwrap();
                check("comes-back", before == after, || {
                    format!("{before}\n{after}")
                })?;
            }
            Step::Press(button) => {
                let (paths, _) = asked(&self.rt.state).unwrap_or_default();
                let pressed = self.rt.try_click_by_role("button", button.label());
                pressed.map_err(|e| Failure::assert("button", e.to_string()))?;
                self.rt.frame(DT);
                for i in (0..3).filter(|i| paths.iter().any(|p| p == FILES[*i].0)) {
                    match button {
                        Button::Save => self.saved(i, false),
                        Button::Overwrite => self.saved(i, true),
                        Button::Discard | Button::DiscardMine => self.typed[i] = None,
                        Button::Cancel | Button::Ok => {}
                    }
                }
            }
        }
        // Without unsaved text, a file is what it is on disk.
        for i in 0..3 {
            if self.typed[i].is_none() {
                self.base[i].clone_from(&self.disk[i]);
            }
        }
        self.verify()
    }

    fn verify(&self) -> Result<(), Failure> {
        let s = &self.rt.state;
        for (i, (name, _)) in FILES.iter().enumerate() {
            let disk = fs::read_to_string(self.root.join(name)).unwrap();
            check("disk", disk == self.disk[i], || {
                format!("{name} holds {disk:?}, not {:?}", self.disk[i])
            })?;
            let draft = s.edits.draft(name);
            check("nothing-lost", draft == self.typed[i].as_deref(), || {
                format!("{name}: {draft:?} is unsaved, not {:?}", self.typed[i])
            })?;
            check("unsaved-has-tab", draft.is_none() || s.has(name), || {
                format!("{name} has unsaved text and no tab")
            })?;
        }
        for p in s.panes() {
            let mut paths: Vec<_> = p.open.iter().map(|b| &b.path).collect();
            check("shows-one", p.active < p.open.len().max(1), || {
                format!("{} of {paths:?}", p.active)
            })?;
            paths.sort();
            let all = paths.len();
            paths.dedup();
            check("open-once", paths.len() == all, || format!("{paths:?}"))?;
            let previews = p.open.iter().filter(|b| b.preview).count();
            check("one-preview", previews <= 1, || {
                format!("{previews} previews")
            })?;
            for b in &p.open {
                let is = s
                    .edits
                    .text(&b.path)
                    .unwrap_or_default()
                    .replace("\r\n", "\n");
                check("tab-shows-text", b.edit.text == is, || {
                    format!("{} shows {:?}, not {is:?}", b.path, b.edit.text)
                })?;
                check(
                    "preview-is-saved",
                    !b.preview || !s.edits.is_unsaved(&b.path),
                    || b.path.clone(),
                )?;
            }
        }
        let empty = s.beside.is_some() && s.panes().any(|p| p.open.is_empty());
        check("no-empty-side", !empty, String::new)
    }
}

/// The files that a question is about, and its buttons.
fn asked(s: &State) -> Option<(Vec<String>, Vec<Button>)> {
    Some(match s.edits.ask.as_ref()? {
        Ask::Unsaved(paths, _) => (
            paths.clone(),
            vec![Button::Save, Button::Discard, Button::Cancel],
        ),
        Ask::Changed(paths, _) => (
            paths.clone(),
            vec![Button::DiscardMine, Button::Overwrite, Button::Cancel],
        ),
        _ => (Vec::new(), vec![Button::Ok]),
    })
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Tabs;

impl Host for Tabs {
    type App = Window;
    type Action = Step;
    type Reply = ();
    type Snap = Value;

    fn open(&self, _: &HostCtx) -> Result<Window, Failure> {
        let w = Window::new();
        w.verify()?;
        Ok(w)
    }

    fn act(&self, w: &mut Window, step: Step, _: &HostCtx) -> Result<(), Failure> {
        w.step(step)
    }

    fn observe(&self, w: &Window, _: &HostCtx) -> Option<Value> {
        let s = &w.rt.state;
        Some(json!({
            "buttons": asked(s).map(|(_, buttons)| buttons),
            "open": s.buffers.open.len(),
            "split": s.beside.is_some(),
            "typed": w.typed,
        }))
    }
}

impl Test for Tabs {
    type Action = Step;
    type State = ();

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "tabs".into(),
            description: Some("Open, type, split, save, close and restart".into()),
            max_steps: Some(30),
            ..Default::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("beak", Tabs)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<Step>> {
        let seen = w.snapshot("beak").expect("it was observed");
        let mut steps = Vec::new();
        if let Ok(buttons) = serde_json::from_value::<Vec<Button>>(seen["buttons"].clone()) {
            steps.extend(buttons.into_iter().map(Step::Press));
        } else {
            for i in 0..FILES.len() {
                steps.extend([Step::Peek(i), Step::Open(i), Step::Written(i)]);
            }
            if seen["open"] != 0 {
                steps.extend([Step::Type, Step::Type, Step::Undo, Step::Save, Step::Close]);
                steps.extend([Step::CloseOthers, Step::CloseAll, Step::Split, Step::Move]);
            }
            if seen["split"] == true {
                steps.push(Step::OtherSide);
            }
            steps.extend([Step::Reopen, Step::Restart]);
        }
        steps.into_iter().map(Choice::exact).collect()
    }

    fn act(&self, w: &mut World<'_, ()>, step: Step) -> Result<(), Failure> {
        w.send("beak", step);
        Ok(())
    }
}

#[test]
#[ignore = "started by just simulate"]
fn serve() -> std::io::Result<()> {
    assert!(
        std::env::var_os("TEAR_CHANNEL_FDS").is_some(),
        "run just simulate"
    );
    tear_host::serve_tests(vec![Box::new(Tabs)])
}
