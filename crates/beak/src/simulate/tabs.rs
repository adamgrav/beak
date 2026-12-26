use rune::{Key, KeyEvent, Runtime, Tx};
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{
    Button, DT, FILES, Files, Model, asked, check, current, send, shown, start, verify_fits,
    verify_tabs,
};
use crate::{State, app, commands, windows};

/// One window, split or not.
pub struct Tabs {
    rt: Runtime<State>,
    files: Files,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Step {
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

impl Tabs {
    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.rt, f);
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn menu(&mut self, title: &'static str) {
        self.run(move |s, tx| commands::choose(title, s, tx));
    }

    fn key(&mut self, key: Key) {
        self.run(|s, _| s.buffers.focus());
        self.rt.key(KeyEvent::from(key));
        self.rt.frame(DT);
        self.rt.frame(DT);
    }
}

impl Model for Tabs {
    const ID: &'static str = "tabs";
    const ABOUT: &'static str = "Open, type, split, save, close and restart";
    type Step = Step;

    fn start() -> Tabs {
        windows::closed("main");
        let files = Files::new();
        let app = app("main".to_owned(), Some(files.root.clone()), None);
        Tabs {
            rt: start(app),
            files,
        }
    }

    fn steps(&self) -> Vec<Step> {
        let s = &self.rt.state;
        if let Some((_, buttons)) = asked(s) {
            return buttons.into_iter().map(Step::Press).collect();
        }
        let mut steps = Vec::new();
        for i in 0..FILES.len() {
            steps.extend([Step::Peek(i), Step::Open(i), Step::Written(i)]);
        }
        if !s.buffers.open.is_empty() {
            steps.extend([Step::Type, Step::Type, Step::Undo, Step::Save, Step::Close]);
            steps.extend([Step::CloseOthers, Step::CloseAll, Step::Split, Step::Move]);
        }
        if s.beside.is_some() {
            steps.push(Step::OtherSide);
        }
        steps.extend([Step::Reopen, Step::Restart]);
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        match step {
            Step::Peek(i) | Step::Open(i) => {
                let keep = matches!(step, Step::Open(_));
                self.run(move |s, tx| s.open(FILES[i].0, None, keep, tx));
                let now = current(&self.rt.state);
                check("opens", now == Some(i), || format!("{now:?}"))?;
            }
            Step::Type => {
                let i = current(&self.rt.state).unwrap();
                let letter = self.files.letter();
                let before = shown(&self.rt.state);
                self.key(Key::Text(letter.to_string()));
                let after = shown(&self.rt.state);
                // What an undo brought back is selected, and is typed over.
                check("types", after != before && after.contains(letter), || {
                    format!("{before:?} became {after:?}")
                })?;
                self.files.edited(i, after);
            }
            Step::Undo => {
                let i = current(&self.rt.state).unwrap();
                self.key(Key::Command('z'));
                self.files.edited(i, shown(&self.rt.state));
            }
            Step::Save => {
                let i = current(&self.rt.state).unwrap();
                self.menu("Save");
                self.files.saved(i, false);
            }
            Step::Close => self.menu("Close Tab"),
            Step::CloseOthers => self.menu("Close Other Tabs"),
            Step::CloseAll => self.menu("Close All Tabs"),
            Step::Reopen => self.menu("Reopen Closed Tab"),
            Step::Split => self.menu("Split Editor"),
            Step::Move => self.menu("Move Tab to the Other Side"),
            Step::OtherSide => self.run(|s, tx| s.use_side(!s.right, tx)),
            Step::Written(i) => {
                self.files.write(i);
                self.run(|s, _| s.refresh());
            }
            Step::Restart => {
                let before = serde_json::to_value(self.rt.state.as_kept()).unwrap();
                let kept = serde_json::from_value(before.clone()).unwrap();
                windows::closed("main");
                let root = Some(self.files.root.clone());
                self.rt = start(app("main".to_owned(), root, Some(kept)));
                let after = serde_json::to_value(self.rt.state.as_kept()).unwrap();
                check("comes-back", before == after, || {
                    format!("{before}\n{after}")
                })?;
            }
            Step::Press(button) => {
                let (paths, _) = asked(&self.rt.state).unwrap_or_default();
                button.press(&mut self.rt)?;
                self.files.answered(button, &paths);
            }
        }
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        self.files.verify()?;
        for ((name, _), typed) in FILES.iter().zip(&self.files.typed) {
            let draft = self.rt.state.edits.draft(name);
            check("nothing-lost", draft == typed.as_deref(), || {
                format!("{name}: {draft:?} is unsaved, not {typed:?}")
            })?;
        }
        verify_fits(&self.rt)?;
        verify_tabs(&self.rt.state)
    }
}
