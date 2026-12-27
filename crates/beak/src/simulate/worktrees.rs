use std::collections::BTreeSet;
use std::fs;

use rune::{Key, KeyEvent, Runtime, Tx};
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{
    Button, DT, FILES, Files, Model, asked, check, current, git, send, shown, start, verify_fits,
    verify_tabs,
};
use crate::edit::{Ask, Then};
use crate::{State, app, commands, windows};

/// A window that goes from one worktree to another.
pub struct Worktrees {
    rt: Runtime<State>,
    trees: [Files; 3],
    /// The tabs and the message of each when the window went elsewhere.
    left: [Option<Left>; 3],
    at: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Left {
    tabs: BTreeSet<String>,
    message: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Step {
    Open(usize),
    Type,
    Save,
    Close,
    Split,
    /// Types more of the commit message.
    Message,
    Go(usize),
    /// Something else writes this file in this worktree.
    Written(usize, usize),
    /// The app ends, and starts again from what was kept.
    Restart,
    Press(Button),
}

impl Worktrees {
    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.rt, f);
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn now(&self) -> Left {
        let s = &self.rt.state;
        let open = s.panes().flat_map(|p| &p.open);
        Left {
            tabs: open.map(|b| b.path.clone()).collect(),
            message: s.source.message.text.clone(),
        }
    }

    /// Checks that the window is as it was left if it went to another worktree, or has the same
    /// files if it is there for the first time.
    fn arrived(&mut self, before: Left) -> Result<(), Failure> {
        let root = &self.rt.state.edits.root;
        let at = self.trees.iter().position(|t| t.root == *root);
        let at = at.ok_or_else(|| Failure::assert("goes", format!("to {root:?}")))?;
        if at == self.at {
            return Ok(());
        }
        let typed = &self.trees[self.at].typed;
        check(
            "nothing-left-unsaved",
            typed.iter().all(Option::is_none),
            || format!("{typed:?}"),
        )?;
        let first = || Left {
            message: String::new(),
            ..before.clone()
        };
        let expected = self.left[at].take().unwrap_or_else(first);
        self.left[self.at] = Some(before);
        self.at = at;
        let now = self.now();
        check("as-it-was", now == expected, || {
            format!("{now:?}, not {expected:?}")
        })
    }
}

impl Drop for Worktrees {
    fn drop(&mut self) {
        // The folders go with the files, which are dropped next.
        windows::closed("main");
    }
}

impl Model for Worktrees {
    const ID: &'static str = "worktrees";
    const ABOUT: &'static str = "Go from one worktree to another and back";
    type Step = Step;

    fn start() -> Worktrees {
        windows::closed("main");
        let trees = [Files::new(), Files::new(), Files::new()];
        let run = |args: &[&str]| assert!(git(&trees[0].root, args).0, "{args:?}");
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "a"]);
        run(&["config", "user.email", "a@example.com"]);
        run(&["config", "core.autocrlf", "false"]);
        run(&["config", "commit.gpgsign", "false"]);
        run(&["add", "-A"]);
        run(&["commit", "-qm", "start"]);
        for (tree, name) in trees[1..].iter().zip(["one", "two"]) {
            fs::remove_dir_all(&tree.root).unwrap();
            let path = tree.root.to_str().unwrap();
            run(&["worktree", "add", "-q", "-b", name, path]);
        }
        let app = app("main".to_owned(), Some(trees[0].root.clone()), None);
        Worktrees {
            rt: start(app),
            trees,
            left: [const { None }; 3],
            at: 0,
        }
    }

    fn steps(&self) -> Vec<Step> {
        let s = &self.rt.state;
        if let Some((_, buttons)) = asked(s) {
            return buttons.into_iter().map(Step::Press).collect();
        }
        let mut steps = vec![Step::Message, Step::Restart];
        for i in 0..FILES.len() {
            steps.push(Step::Open(i));
            steps.extend((0..3).map(|tree| Step::Written(tree, i)));
        }
        for _ in 0..3 {
            steps.extend((0..3).map(Step::Go));
        }
        if !s.buffers.open.is_empty() {
            steps.extend([Step::Type, Step::Type, Step::Save, Step::Close, Step::Split]);
        }
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        let before = self.now();
        match step {
            Step::Open(i) => self.run(move |s, tx| s.open(FILES[i].0, None, true, tx)),
            Step::Type => {
                let i = current(&self.rt.state).unwrap();
                let letter = self.trees[self.at].letter();
                self.run(|s, _| s.buffers.focus());
                self.rt.key(KeyEvent::from(Key::Text(letter.to_string())));
                self.rt.frame(DT);
                self.trees[self.at].edited(i, shown(&self.rt.state));
            }
            Step::Save => {
                let i = current(&self.rt.state).unwrap();
                self.run(|s, tx| commands::choose("Save", s, tx));
                self.trees[self.at].saved(i, false);
            }
            Step::Close => self.run(|s, tx| commands::choose("Close Tab", s, tx)),
            Step::Split => self.run(|s, tx| commands::choose("Split Editor", s, tx)),
            Step::Message => {
                let letter = self.trees[self.at].letter();
                self.run(move |s, _| s.source.message.text.push(letter));
            }
            Step::Go(tree) => {
                let path = self.trees[tree].root.clone();
                let unsaved = self.rt.state.edits.unsaved().next().is_some();
                let from = self.at;
                self.run(move |s, tx| s.go_to_worktree(&path, false, tx));
                let ask = &self.rt.state.edits.ask;
                let asks = matches!(ask, Some(Ask::Unsaved(_, Then::Worktree(_))));
                check("asks-first", asks == (unsaved && tree != from), || {
                    format!("asks: {asks}")
                })?;
                let there = self.rt.state.edits.root == self.trees[tree].root;
                check("goes", asks || there, || format!("not to {tree}"))?;
            }
            Step::Written(tree, i) => {
                self.trees[tree].write(i);
                self.run(|s, _| s.refresh());
            }
            Step::Restart => {
                let before = serde_json::to_value(self.rt.state.as_kept()).unwrap();
                let kept = serde_json::from_value(before).unwrap();
                windows::closed("main");
                let root = Some(self.trees[self.at].root.clone());
                self.rt = start(app("main".to_owned(), root, Some(kept)));
            }
            Step::Press(button) => {
                let (paths, _) = asked(&self.rt.state).unwrap_or_default();
                button.press(&mut self.rt)?;
                self.rt.frame(DT);
                self.trees[self.at].answered(button, &paths);
            }
        }
        self.arrived(before)
    }

    fn verify(&self) -> Result<(), Failure> {
        for tree in &self.trees {
            tree.verify()?;
        }
        let s = &self.rt.state;
        for ((name, _), typed) in FILES.iter().zip(&self.trees[self.at].typed) {
            let draft = s.edits.draft(name);
            check("nothing-lost", draft == typed.as_deref(), || {
                format!("{name}: {draft:?} is unsaved, not {typed:?}")
            })?;
        }
        for b in s.panes().flat_map(|p| &p.open) {
            let i = FILES.iter().position(|(name, _)| *name == b.path);
            let tree = &self.trees[self.at];
            let is = i.map(|i| tree.typed[i].as_ref().unwrap_or(&tree.disk[i]));
            let is = is.map(|text| text.replace("\r\n", "\n"));
            check(
                "text-of-this-one",
                is.as_ref() == Some(&b.edit.text),
                || format!("{} shows {:?}, not {is:?}", b.path, b.edit.text),
            )?;
        }
        verify_fits(&self.rt)?;
        verify_tabs(s)
    }
}
