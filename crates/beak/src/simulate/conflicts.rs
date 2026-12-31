use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use repo::Status;
use repo::merge::Doing;
use rune::{Runtime, Tx};
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{Button, DT, Model, asked, check, git, send, start, verify_fits, verify_tabs};
use crate::conflicts::Keep;
use crate::edit::{Ask, Then};
use crate::work::{Op, Worker};
use crate::{Screen, State, app, windows};

/// What the files with markers hold at first, on our side and on theirs.
const FILES: [(&str, [&str; 3]); 2] = [
    (
        "a.txt",
        [
            "0\n1\n2\n3\n4\n5\n6\n7\n8\n",
            "0\nours 1\n2\n3\nours 4\nand more\n5\n6\nours 7\n8\n",
            "0\ntheirs 1\n2\n3\n5\n6\ntheirs 7\n8\n",
        ],
    ),
    ("b.txt", ["0\r\n1", "0\r\nours", "0\r\ntheirs\r\n"]),
];
/// The one that they deleted, and what it holds on our side.
const GONE: (&str, &str) = ("gone.txt", "ours\n");

/// A merge that stopped at conflicts, which are settled in any order, finished and called off.
pub struct Conflicts {
    rt: Runtime<State>,
    root: PathBuf,
    texts: [Text; 2],
}

/// The text of a file as it is to show, with "\n" at the end of each line.
#[derive(Default)]
struct Text {
    now: String,
    /// What it was before, to go back to.
    before: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Step {
    Open(usize),
    Ours,
    Theirs,
    Both,
    Walk(bool),
    Undo,
    Save,
    /// Presses the button that says so.
    Resolved,
    /// Asks which version of the deleted file to take.
    Version,
    Continue,
    Abort,
    /// The worker does what comes next, and the app hears of it.
    Work,
    /// Merges the same again, once that is over.
    Again,
    Press(Button),
}

const OPEN: &str = "<<<<<<< HEAD\n";

/// `text` with its conflict `at` settled.
fn settle(text: &str, at: usize, keep: Keep) -> String {
    let mut parts = text.split(OPEN);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (i, part) in parts.enumerate() {
        if i != at {
            out = out + OPEN + part;
            continue;
        }
        let (ours, rest) = part.split_once("=======\n").expect("a whole conflict");
        let (theirs, after) = rest.split_once(">>>>>>> side\n").expect("a whole conflict");
        out += match keep {
            Keep::Theirs => "",
            _ => ours,
        };
        out += match keep {
            Keep::Ours => "",
            _ => theirs,
        };
        out += after;
    }
    out
}

impl Conflicts {
    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.rt, f);
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn git(&self, args: &[&str]) -> (bool, String) {
        git(&self.root, args)
    }

    fn disk(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.root.join(name)).ok()
    }

    /// The files that Git has in conflict.
    fn left(&self) -> BTreeSet<String> {
        let (_, listed) = self.git(&["ls-files", "-u", "-z"]);
        let names = listed
            .split('\0')
            .filter_map(|e| Some(e.split_once('\t')?.1));
        names.map(str::to_owned).collect()
    }

    fn merges(&self) -> bool {
        self.root.join(".git/MERGE_HEAD").exists()
    }

    /// Which of the files the tab in front is of.
    fn front(&self) -> Option<usize> {
        let b = self.rt.state.buffers.current()?;
        FILES.iter().position(|(name, _)| *name == b.path)
    }

    fn is_unsaved(&self, i: usize) -> bool {
        self.rt.state.edits.is_unsaved(FILES[i].0)
    }

    /// Takes in what the files hold that have no unsaved text.
    fn read(&mut self) {
        for (i, (name, _)) in FILES.iter().enumerate() {
            if !self.is_unsaved(i) {
                let now = self.disk(name).unwrap_or_default();
                self.set(i, now.replace("\r\n", "\n"));
            }
        }
    }

    fn set(&mut self, i: usize, now: String) {
        let text = &mut self.texts[i];
        if text.now != now {
            text.before.push(std::mem::replace(&mut text.now, now));
        }
    }

    fn keep(&mut self, keep: Keep) {
        let Some(i) = self.front() else {
            return;
        };
        let s = &self.rt.state;
        let b = s.buffers.current().unwrap();
        // The one that the caret is in or before, or else the last.
        let past = &b.edit.text[b.edit.focus..];
        let count = |text: &str, what: &str| text.matches(what).count();
        let all = s.conflicts_in(b).len();
        if all > 0 {
            let next = all
                .saturating_sub(count(past, ">>>>>>> side\n"))
                .min(all - 1);
            let now = settle(&self.texts[i].now, next, keep);
            self.set(i, now);
        }
        self.run(move |s, tx| s.keep_side(keep, tx));
    }

    fn work(&mut self) -> Result<(), Failure> {
        let (left, merged) = (self.left(), self.merges());
        let index = |s: &Self| FILES.map(|(name, _)| s.git(&["show", &format!(":{name}")]).1);
        let staged = index(self);
        let working = FILES.map(|(name, _)| self.disk(name));
        let gone_index = |s: &Self| {
            let (present, text) = s.git(&["show", &format!(":{}", GONE.0)]);
            present.then_some(text)
        };
        let gone_staged = gone_index(self);
        let gone_working = self.disk(GONE.0);
        let notice = |s: &Self| matches!(s.rt.state.edits.ask, Some(Ask::Notice(..)));
        let before = notice(self);
        let shown = repo::snapshot(&self.root, repo::Compare::Stages)
            .unwrap()
            .stamps();
        let op = self.rt.state.worker.as_ref().unwrap().deliver();
        self.rt.frame(DT);
        self.rt.frame(DT);
        let told = notice(self);
        let mut then = left.clone();
        let mut done = true;
        match &op {
            None => {}
            Some(Op::Stage {
                paths,
                check: clean,
            }) => {
                done = !clean.iter().any(|p| {
                    self.disk(p)
                        .is_some_and(|text| crate::conflicts::has_markers(&text))
                });
                if done {
                    then.retain(|p| !paths.contains(p));
                }
                for (i, (name, _)) in FILES.iter().enumerate().filter(|_| done) {
                    if paths.iter().any(|p| p == name) {
                        let (now, disk) = (&index(self)[i], self.disk(name));
                        let same = Some(now) == disk.as_ref();
                        check("stages", same, || format!("{now:?} of {disk:?}"))?;
                    }
                }
            }
            Some(Op::Take(expected, ours)) => {
                done = then.remove(&expected.path);
                let there = self.disk(GONE.0).is_some();
                check("takes", !done || there == *ours, || {
                    format!("there: {there}")
                })?;
            }
            Some(Op::Continue(_)) => {
                done = merged;
                if done && left.is_empty() {
                    let (_, parents) = self.git(&["log", "-1", "--format=%P"]);
                    let two = parents.split_whitespace().count() == 2;
                    check("merges", two && !self.merges(), || parents.clone())?;
                    check("commits", index(self) == staged, || format!("{staged:?}"))?;
                }
            }
            Some(Op::Abort(_, expected)) => {
                // git merge --abort keeps unstaged changes where the index is
                // already at HEAD. If it would have to overwrite a later save
                // to a staged resolution, Git refuses the abort instead.
                let blocked = FILES.iter().enumerate().any(|(i, (name, [_, ours, _]))| {
                    !left.contains(*name)
                        && staged[i] != *ours
                        && working[i].as_ref() != Some(&staged[i])
                });
                let gone_blocked = !left.contains(GONE.0)
                    && gone_staged.as_deref() != Some(GONE.1)
                    && gone_working != gone_staged;
                done = merged && *expected == shown && !blocked && !gone_blocked;
                let now = index(self);
                if done {
                    then.clear();
                }
                let gone_on_disk = if done && gone_staged.as_deref() != Some(GONE.1) {
                    Some(GONE.1)
                } else {
                    gone_working.as_deref()
                };
                let gone_at = if done {
                    Some(GONE.1)
                } else {
                    gone_staged.as_deref()
                };
                let current = (self.disk(GONE.0), gone_index(self));
                check(
                    "aborts-deletion",
                    (current.0.as_deref(), current.1.as_deref()) == (gone_on_disk, gone_at),
                    || {
                        format!(
                            "{} has {current:?}, expected {gone_on_disk:?} and {gone_at:?}",
                            GONE.0
                        )
                    },
                )?;
                for (i, (name, [_, ours, _])) in FILES.into_iter().enumerate() {
                    let disk = self.disk(name);
                    let want = if done && staged[i] != ours {
                        Some(ours)
                    } else {
                        working[i].as_deref()
                    };
                    let at = if done { ours } else { &staged[i] };
                    let back = disk.as_deref() == want
                        && now[i] == at
                        && self.merges() == (merged && !done);
                    check("aborts", back, || {
                        format!(
                            "{name} is {disk:?} expected {want:?}, index {:?} expected {at:?}",
                            now[i]
                        )
                    })?;
                }
            }
            Some(op) => return Err(Failure::assert("known", format!("{op:?}"))),
        }
        check("says-so", done || told, || {
            format!("nothing says that {op:?} failed")
        })?;
        check("done", before || !told || !done, || {
            format!("{op:?} failed")
        })?;
        let left = self.left();
        check("conflicts", left == then, || {
            format!("{left:?} after {op:?}")
        })?;
        let snapshot = &self.rt.state.snapshot;
        let shown = snapshot.changes.iter();
        let shown = shown.filter(|c| c.status == Status::Conflicted);
        let shown: BTreeSet<String> = shown.map(|c| c.path.clone()).collect();
        check("shows", shown == left, || format!("{shown:?} for {left:?}"))?;
        let merges = snapshot.doing == Some(Doing::Merge);
        check("banner", merges == self.merges(), || format!("{merges}"))?;
        self.read();
        Ok(())
    }
}

impl Drop for Conflicts {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn queued_version_never_deletes_an_edit_saved_after_the_question() {
    let mut scene = Conflicts::start();
    scene.step(Step::Version).unwrap();
    scene.step(Step::Press(Button::DeleteFile)).unwrap();
    fs::write(scene.root.join(GONE.0), "a later save\n").unwrap();
    let op = scene.rt.state.worker.as_ref().unwrap().deliver();
    assert!(matches!(op, Some(Op::Take(..))));
    scene.rt.frame(DT);
    scene.rt.frame(DT);
    assert_eq!(scene.disk(GONE.0).as_deref(), Some("a later save\n"));
    assert!(scene.left().contains(GONE.0));
    assert!(matches!(scene.rt.state.edits.ask, Some(Ask::Notice(..))));
}

#[test]
fn abort_restores_a_file_after_either_choice_on_a_deletion() {
    for choice in [Button::KeepFile, Button::DeleteFile] {
        let mut scene = Conflicts::start();
        for step in [
            Step::Version,
            Step::Press(choice),
            Step::Work,
            Step::Abort,
            Step::Press(Button::Abort),
            Step::Work,
        ] {
            scene.step(step).unwrap();
        }
        assert!(!scene.merges());
        assert_eq!(scene.disk(GONE.0).as_deref(), Some(GONE.1));
        assert_eq!(
            scene.git(&["show", &format!(":{}", GONE.0)]),
            (true, GONE.1.to_owned())
        );
    }
}

#[test]
fn queued_abort_never_replaces_a_save_made_after_confirmation() {
    let mut scene = Conflicts::start();
    scene.step(Step::Abort).unwrap();
    scene.step(Step::Press(Button::Abort)).unwrap();
    fs::write(scene.root.join("a.txt"), "a later save\n").unwrap();
    let op = scene.rt.state.worker.as_ref().unwrap().deliver();
    assert!(matches!(op, Some(Op::Abort(..))));
    scene.rt.frame(DT);
    scene.rt.frame(DT);
    assert_eq!(scene.disk("a.txt").as_deref(), Some("a later save\n"));
    assert!(scene.merges());
    assert!(matches!(scene.rt.state.edits.ask, Some(Ask::Notice(..))));
}

#[test]
fn save_instead_of_discard_cancels_the_destructive_choice() {
    for abort in [false, true] {
        let mut scene = Conflicts::start();
        scene.step(Step::Open(0)).unwrap();
        scene.step(Step::Ours).unwrap();
        let wanted = scene.texts[0].now.clone();
        assert!(scene.rt.state.edits.is_unsaved("a.txt"));
        if abort {
            scene.step(Step::Abort).unwrap();
            scene.step(Step::Press(Button::Abort)).unwrap();
        } else {
            scene.run(|s, _| s.choose_version("a.txt"));
            scene.step(Step::Press(Button::KeepTheirs)).unwrap();
        }
        scene.step(Step::Press(Button::Save)).unwrap();
        assert!(!scene.rt.state.busy.any());
        assert!(scene.rt.state.worker.as_ref().unwrap().deliver().is_none());
        assert_eq!(scene.disk("a.txt"), Some(wanted));
        assert!(scene.merges() && scene.left().contains("a.txt"));
    }
}

#[test]
fn save_after_an_abort_compares_the_result_with_the_actual_draft() {
    for (choice, matches) in [(Step::Ours, true), (Step::Theirs, false)] {
        let mut scene = Conflicts::start();
        for step in [
            Step::Open(0),
            Step::Abort,
            Step::Press(Button::Abort),
            choice,
            Step::Work,
        ] {
            scene.step(step).unwrap();
            scene.verify().unwrap();
        }
        let name = FILES[0].0;
        let restored = scene.disk(name).unwrap();
        assert_eq!(restored, FILES[0].1[1]);
        let edits = &scene.rt.state.edits;
        assert_ne!(edits.disk(name), Some(restored.as_str()));
        let draft = edits.draft(name).unwrap().to_owned();
        assert_eq!(draft == restored, matches);
        scene.step(Step::Save).unwrap();
        scene.verify().unwrap();
        assert_eq!(scene.disk(name).unwrap(), restored);
        let edits = &scene.rt.state.edits;
        assert_eq!(edits.draft(name), (!matches).then_some(draft.as_str()));
        assert_eq!(matches!(edits.ask, Some(Ask::Changed(..))), !matches);
    }
}

#[test]
fn abort_respects_edits_saved_after_staging_a_resolution() {
    for choice in [Step::Ours, Step::Theirs] {
        let mut scene = Conflicts::start();
        for step in [
            Step::Open(0),
            choice,
            Step::Resolved,
            Step::Work,
            Step::Work,
            Step::Undo,
            Step::Save,
            Step::Work,
        ] {
            scene.step(step).unwrap();
            scene.verify().unwrap();
        }
        let name = FILES[0].0;
        let saved = scene.disk(name).unwrap();
        assert!(saved.contains("<<<<<<< HEAD"));
        assert!(!scene.left().contains(name));
        for step in [Step::Abort, Step::Press(Button::Abort), Step::Work] {
            scene.step(step).unwrap();
            scene.verify().unwrap();
        }
        assert_eq!(scene.disk(name).unwrap(), saved);
        assert_eq!(scene.merges(), matches!(choice, Step::Theirs));
        assert_eq!(
            matches!(scene.rt.state.edits.ask, Some(Ask::Notice(..))),
            scene.merges()
        );
    }
}

#[test]
fn undoing_the_last_choice_after_abort_refreshes_from_disk() {
    let mut scene = Conflicts::start();
    for step in [
        Step::Abort,
        Step::Press(Button::Abort),
        Step::Open(0),
        Step::Theirs,
        Step::Work,
        Step::Undo,
    ] {
        scene.step(step).unwrap();
        scene.verify().unwrap();
    }
    assert_eq!(
        scene.rt.state.buffers.current().unwrap().edit.text,
        FILES[0].1[1]
    );
}

impl Model for Conflicts {
    const ID: &'static str = "conflicts";
    const ABOUT: &'static str = "Settle the conflicts of a merge, finish it and call it off";
    type Step = Step;

    fn start() -> Conflicts {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        windows::closed("main");
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("beak-conflicts-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let run = |args: &[&str]| assert!(git(&root, args).0, "{args:?}");
        let write = |side: usize| {
            for (name, texts) in FILES {
                fs::write(root.join(name), texts[side]).unwrap();
            }
        };
        run(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "a"),
            ("user.email", "a@example.com"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
            ("merge.conflictstyle", "merge"),
        ] {
            run(&["config", key, value]);
        }
        write(0);
        fs::write(root.join(GONE.0), "start\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "start"]);
        run(&["switch", "-qc", "side"]);
        write(2);
        fs::remove_file(root.join(GONE.0)).unwrap();
        run(&["commit", "-qam", "theirs"]);
        run(&["switch", "-q", "main"]);
        write(1);
        fs::write(root.join(GONE.0), GONE.1).unwrap();
        run(&["commit", "-qam", "ours"]);
        run(&["tag", "ours"]);
        assert!(!git(&root, &["merge", "side"]).0);
        let mut rt = start(app("main".to_owned(), Some(root.clone()), None));
        rt.state.worker = Some(Worker::hold(root.clone()));
        let mut all = Conflicts {
            rt,
            root,
            texts: Default::default(),
        };
        all.run(|s, tx| s.show(Screen::Changes, tx));
        all.work().expect("it only reads");
        all
    }

    fn steps(&self) -> Vec<Step> {
        let s = &self.rt.state;
        let mut steps = vec![Step::Work; 3];
        if let Some((_, buttons)) = asked(s) {
            for _ in 0..4 {
                steps.extend(buttons.iter().copied().map(Step::Press));
            }
            return steps;
        }
        steps.extend([Step::Open(0), Step::Open(1), Step::Abort]);
        if self.front().is_some() {
            for _ in 0..3 {
                steps.extend([Step::Ours, Step::Theirs, Step::Both]);
            }
            steps.extend([Step::Walk(true), Step::Walk(false), Step::Undo, Step::Save]);
        }
        let shows = |words| {
            let all = self.rt.elements();
            // One that fades out can't be pressed any more.
            all.iter()
                .any(|e| e.label.as_deref() == Some(words) && !e.exiting)
        };
        if shows("Mark as Resolved") {
            steps.extend([Step::Resolved; 6]);
        }
        if shows("Continue Merge") {
            steps.extend([Step::Continue; 6]);
        }
        let mut changes = s.snapshot.changes.iter();
        if changes.any(|c| c.path == GONE.0 && c.status == Status::Conflicted) {
            steps.extend([Step::Version; 3]);
        }
        if !self.merges() && s.edits.unsaved().next().is_none() && !s.busy.any() {
            steps.extend([Step::Again; 6]);
        }
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        match step {
            Step::Open(i) => self.run(move |s, tx| {
                let id = format!("changed/{}", FILES[i].0);
                let mut changes = s.snapshot.changes.iter();
                if changes.any(|c| c.path == FILES[i].0 && c.status == Status::Conflicted) {
                    s.show_change(&id, true, tx);
                } else {
                    s.open(FILES[i].0, None, true, tx);
                }
            }),
            Step::Ours => self.keep(Keep::Ours),
            Step::Theirs => self.keep(Keep::Theirs),
            Step::Both => self.keep(Keep::Both),
            Step::Walk(forward) => self.run(move |s, tx| s.step_change(forward, tx)),
            Step::Undo => {
                // Undo can clear the draft. In that case typed() immediately
                // shows a newer disk version (for example after an abort).
                // Check the actual undo first, then model that refresh.
                let (send, received) = std::sync::mpsc::channel();
                self.run(move |s, _| {
                    let Some(b) = s.buffers.current_mut() else {
                        return;
                    };
                    let before = b.edit.text.clone();
                    b.edit.undo();
                    if b.edit.text != before {
                        send.send(b.edit.text.clone()).unwrap();
                        s.typed();
                    }
                });
                if let (Some(i), Ok(now)) = (self.front(), received.try_recv()) {
                    let text = &mut self.texts[i];
                    if now != text.now {
                        let at = text.before.iter().rposition(|t| *t == now);
                        let Some(at) = at else {
                            return Err(Failure::assert("undoes", format!("{now:?} is new")));
                        };
                        text.before.truncate(at);
                        text.now = now;
                    }
                    if !self.is_unsaved(i) {
                        self.read();
                    }
                }
            }
            Step::Save => {
                let Some(i) = self.front() else {
                    return Ok(());
                };
                let name = FILES[i].0;
                let before = self.disk(name);
                let edits = &self.rt.state.edits;
                let draft = edits.draft(name).map(str::to_owned);
                // After Abort, Git can already have written the chosen side.
                // A third version still needs the user's decision.
                let asks =
                    draft.is_some() && before.as_deref() != edits.disk(name) && before != draft;
                self.run(|s, tx| s.save_current(tx));
                let is = matches!(self.rt.state.edits.ask, Some(Ask::Changed(..)));
                check("asks-first", is == asks, || format!("asks: {is}"))?;
                let expected = if asks { before } else { draft.or(before) };
                let disk = self.disk(name);
                check("save", disk == expected, || {
                    format!("{name} holds {disk:?}, expected {expected:?}")
                })?;
                check("keeps-draft", self.is_unsaved(i) == asks, || {
                    format!("unsaved after Save: {}", self.is_unsaved(i))
                })?;
            }
            Step::Resolved => {
                let pressed = self.rt.try_click_by_role("button", "Mark as Resolved");
                pressed.map_err(|e| Failure::assert("button", e.to_string()))?;
                self.rt.frame(DT);
            }
            Step::Continue => {
                let pressed = self.rt.try_click_by_role("button", "Continue Merge");
                pressed.map_err(|e| Failure::assert("button", e.to_string()))?;
                self.rt.frame(DT);
            }
            Step::Version => self.run(|s, _| s.choose_version(GONE.0)),
            Step::Abort => self.run(|s, _| {
                if let Some(doing) = s.snapshot.doing {
                    s.edits.ask = Some(Ask::Abort(doing, s.snapshot.stamps()));
                }
            }),
            Step::Work => self.work()?,
            Step::Again => {
                assert!(self.git(&["reset", "-q", "--hard", "ours"]).0);
                assert!(!self.git(&["merge", "side"]).0);
                self.work()?;
            }
            Step::Press(button) => {
                let (paths, _) = asked(&self.rt.state).unwrap_or_default();
                button.press(&mut self.rt)?;
                self.rt.frame(DT);
                if matches!(button, Button::Discard | Button::DiscardMine) {
                    for i in (0..FILES.len()).filter(|i| paths.iter().any(|p| p == FILES[*i].0)) {
                        let kept = self.is_unsaved(i);
                        check("discards", !kept, || "it is still unsaved".to_owned())?;
                    }
                    self.read();
                }
            }
        }
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        let s = &self.rt.state;
        for ((name, _), text) in FILES.iter().zip(&self.texts) {
            let open = s.panes().flat_map(|p| &p.open);
            for b in open.filter(|b| b.path == *name) {
                check("text", b.edit.text == text.now, || {
                    format!("{name} shows {:?}, not {:?}", b.edit.text, text.now)
                })?;
            }
        }
        // To go on waits for an answer only as long as the question is there.
        let waits = matches!(&s.edits.ask, Some(Ask::Unsaved(_, Then::Stay)));
        check("question", !waits, || "it asks for nothing".to_owned())?;
        verify_fits(&self.rt)?;
        verify_tabs(s)
    }
}
