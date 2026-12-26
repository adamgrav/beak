use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use repo::Status;
use rune::{Key, KeyEvent, Runtime, Tx};
use rune_kit::diff::Side;
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{Button, DT, Model, asked, check, send, shown, start, verify_fits};
use crate::edit::Ask;
use crate::work::{Op, Worker};
use crate::{Screen, State, app, windows};

/// Other line breaks, and none at the end.
const FILES: [(&str, &str); 3] = [
    ("a.txt", "1\n2\n3\n4\n5\n6\n"),
    ("b.txt", "1\r\n2\r\n3\r\n4\r\n"),
    ("c.txt", "1\n2\n3"),
];

/// A repository, of which parts of the changes are staged and discarded while something else
/// writes to it.
pub struct Changes {
    rt: Runtime<State>,
    root: PathBuf,
    count: usize,
    /// The unsaved text of each file.
    typed: [Option<String>; 3],
    /// Another Git holds the index.
    locked: bool,
    /// What each file held when the open question was asked.
    seen: Texts,
    /// The blocks that are to be staged or unstaged.
    asked: VecDeque<Swap>,
}

/// The text of each file, without those that are not there.
type Texts = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Step {
    /// Something else changes a file at a line. The app does not know yet.
    Change(usize, usize),
    Insert(usize, usize),
    Delete(usize, usize),
    /// Ends the last line, or does no longer.
    End(usize),
    Remove(usize),
    /// Another Git takes or leaves the index.
    Lock,
    /// The worker does what comes next, and the app hears of it.
    Work,
    /// Of the blocks with buttons, this one.
    StageBlock(usize),
    DiscardBlock(usize),
    /// Of the changes, this one.
    StageFile(usize),
    DiscardFile(usize),
    Type(usize),
    Save(usize),
    Press(Button),
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let mut git = Command::new("git");
    let out = git.arg("-C").arg(root).args(args).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    out.status.success().then_some(text)
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The lines of `text`, however they end.
fn bare(text: &str) -> Vec<&str> {
    lines(text)
        .into_iter()
        .map(|l| l.trim_end_matches(['\r', '\n']))
        .collect()
}

impl Changes {
    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.rt, f);
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn disk(&self) -> Texts {
        let read = |name: &str| {
            Some((
                name.to_owned(),
                fs::read_to_string(self.root.join(name)).ok()?,
            ))
        };
        FILES.iter().filter_map(|(name, _)| read(name)).collect()
    }

    fn index(&self) -> Texts {
        let read = |name: &str| {
            Some((
                name.to_owned(),
                git(&self.root, &["show", &format!(":{name}")])?,
            ))
        };
        FILES.iter().filter_map(|(name, _)| read(name)).collect()
    }

    fn write(&mut self, i: usize, f: impl FnOnce(&mut Vec<String>, String)) {
        self.count += 1;
        let path = self.root.join(FILES[i].0);
        let text = fs::read_to_string(&path).unwrap_or_default();
        let mut all: Vec<String> = lines(&text).into_iter().map(str::to_owned).collect();
        let end = if i == 1 { "\r\n" } else { "\n" };
        f(&mut all, format!("new {}{end}", self.count));
        // Only the last line may go without an end.
        let last = all.len().saturating_sub(1);
        for line in &mut all[..last] {
            if !line.ends_with('\n') {
                *line += end;
            }
        }
        fs::write(path, all.concat()).unwrap();
    }

    fn work(&mut self) -> Result<(), Failure> {
        let (disk, index) = (self.disk(), self.index());
        let op = self.rt.state.worker.as_ref().unwrap().deliver();
        self.rt.frame(DT);
        self.rt.frame(DT);
        let told = matches!(self.rt.state.edits.ask, Some(Ask::Notice(..)));
        let (mut disk_then, mut index_then) = (disk.clone(), index.clone());
        let mut done = true;
        match &op {
            None => {}
            Some(Op::Index { path, from, to, .. }) => {
                let swap = self.asked.pop_front().expect("it was asked for");
                swap.check(to)?;
                done = !self.locked && index.get(path) == Some(from);
                if done {
                    index_then.insert(path.clone(), to.clone());
                }
            }
            Some(Op::Rewrite { path, from, to }) => {
                done = disk.get(path) == Some(from);
                if done {
                    disk_then.insert(path.clone(), to.clone());
                }
            }
            Some(Op::Stage(paths)) => {
                done = !self.locked;
                for path in paths.iter().filter(|_| done) {
                    match disk.get(path) {
                        Some(text) => index_then.insert(path.clone(), text.clone()),
                        None => index_then.remove(path),
                    };
                }
            }
            Some(Op::Unstage(paths)) => {
                done = !self.locked;
                for path in paths.iter().filter(|_| done) {
                    let (_, text) = FILES.iter().find(|(name, _)| name == path).unwrap();
                    index_then.insert(path.clone(), (*text).to_owned());
                }
            }
            Some(Op::Discard {
                tracked, unsaved, ..
            }) => {
                // What nobody was asked about must not get lost.
                let paths: Vec<_> = tracked.iter().map(|c| &c.path).collect();
                let same = |p: &&String| disk.get(*p) == self.seen.get(*p);
                done = !self.locked && paths.iter().all(same);
                for path in paths.into_iter().filter(|_| done) {
                    disk_then.insert(path.clone(), index[path].clone());
                    if let Some(i) = FILES.iter().position(|(name, _)| name == path) {
                        // What was typed after the question stays.
                        let asked = unsaved.iter().find(|(p, _)| p == path);
                        let asked = asked.map(|(_, text)| text);
                        self.typed[i].take_if(|text| Some(&*text) == asked);
                    }
                }
            }
            Some(op) => return Err(Failure::assert("known", format!("{op:?}"))),
        }
        let (disk, index) = (self.disk(), self.index());
        check("disk", disk == disk_then, || {
            format!("after {op:?}, the files are {disk:?}, not {disk_then:?}")
        })?;
        check("index", index == index_then, || {
            format!("after {op:?}, {index:?} is staged, not {index_then:?}")
        })?;
        check("says-so", done || told, || {
            format!("nothing says that {op:?} failed")
        })?;
        // What it shows is how it is.
        for c in &self.rt.state.snapshot.changes {
            let (old, new) = if c.staged {
                let committed = FILES.iter().find(|(name, _)| *name == c.path);
                (
                    committed.map(|(_, text)| (*text).to_owned()),
                    index.get(&c.path).cloned(),
                )
            } else {
                (index.get(&c.path).cloned(), disk.get(&c.path).cloned())
            };
            let is = (old.unwrap_or_default(), new.unwrap_or_default());
            check("shows", (&c.old, &c.new) == (&is.0, &is.1), || {
                format!("{c:?} is shown for {is:?}")
            })?;
        }
        Ok(())
    }
}

/// A text of which a block is to be replaced by that of another.
struct Swap {
    text: (String, Range<usize>),
    other: (String, Range<usize>),
}

impl Swap {
    /// The block `at` of `file` as it is shown.
    fn of(s: &State, file: usize, at: usize, discard: bool) -> Swap {
        let (c, b) = (&s.snapshot.changes[file], &s.blocks[file][at]);
        let old = (c.old.clone(), b.old.clone());
        let new = (c.new.clone(), b.new.clone());
        let (text, other) = if c.staged || discard {
            (new, old)
        } else {
            (old, new)
        };
        Swap { text, other }
    }

    /// Checks that `to` has the other block, and nothing else that is new.
    fn check(&self, to: &str) -> Result<(), Failure> {
        let Swap { text, other } = self;
        let (old, new) = (bare(&text.0), bare(&other.0));
        let block = &new[other.1.clone()];
        let expected = [&old[..text.1.start], block, &old[text.1.end..]].concat();
        check("one-block", bare(to) == expected, || {
            format!("{to:?} came of {text:?} and {other:?}, not {expected:?}")
        })?;
        // A line keeps its end, unless it was the last and had none.
        let known = [lines(&text.0), lines(&other.0)].concat();
        let bare = |l: &str| l.trim_end_matches(['\r', '\n']).to_owned();
        let odd = lines(to)
            .into_iter()
            .find(|l| !known.contains(l) && !known.contains(&&*bare(l)));
        check("line-ends", odd.is_none(), || format!("{odd:?} in {to:?}"))
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Model for Changes {
    const ID: &'static str = "changes";
    const ABOUT: &'static str = "Stage and discard while something else writes the files";
    type Step = Step;

    fn start() -> Changes {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        windows::closed("main");
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("beak-changes-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        for (name, text) in FILES {
            fs::write(root.join(name), text).unwrap();
        }
        let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
        for args in [
            &["init", "-q"][..],
            &["config", "core.autocrlf", "false"],
            &["add", "-A"],
            &[&who[..], &["commit", "-qm", "a"]].concat(),
        ] {
            git(&root, args).expect("Git works");
        }
        let mut rt = start(app("main".to_owned(), Some(root.clone()), None));
        rt.state.worker = Some(Worker::hold(root.clone()));
        let mut all = Changes {
            rt,
            root,
            count: 0,
            typed: [const { None }; 3],
            locked: false,
            seen: Texts::new(),
            asked: VecDeque::new(),
        };
        all.run(|s, tx| s.show(Screen::Changes, tx));
        all
    }

    fn steps(&self) -> Vec<Step> {
        let s = &self.rt.state;
        let mut steps = vec![Step::Work, Step::Work, Step::Work, Step::Lock];
        for i in 0..FILES.len() {
            for line in [0, 1, 3] {
                steps.extend([
                    Step::Change(i, line),
                    Step::Insert(i, line),
                    Step::Delete(i, line),
                ]);
            }
            steps.extend([Step::End(i), Step::Remove(i)]);
        }
        if let Some((_, buttons)) = asked(s) {
            for _ in 0..8 {
                steps.extend(buttons.iter().copied().map(Step::Press));
            }
            return steps;
        }
        for _ in 0..4 {
            for (n, (file, _)) in s.blocks_shown().into_iter().enumerate() {
                steps.push(Step::StageBlock(n));
                if !s.snapshot.changes[file].staged {
                    steps.push(Step::DiscardBlock(n));
                }
            }
            for (n, c) in s.snapshot.changes.iter().enumerate() {
                steps.push(Step::StageFile(n));
                // That one would go to the Trash of whoever runs this.
                if !c.staged && c.status != Status::Untracked {
                    steps.push(Step::DiscardFile(n));
                }
            }
        }
        for (i, (name, _)) in FILES.iter().enumerate() {
            if self.root.join(name).exists() || self.typed[i].is_some() {
                steps.push(Step::Type(i));
            }
            if self.typed[i].is_some() {
                steps.extend([Step::Save(i); 3]);
            }
        }
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        match step {
            Step::Change(i, n) => self.write(i, |all, new| match all.get_mut(n) {
                Some(line) => *line = new,
                None => all.push(new),
            }),
            Step::Insert(i, n) => self.write(i, |all, new| all.insert(n.min(all.len()), new)),
            Step::Delete(i, n) => self.write(i, |all, _| {
                if n < all.len() {
                    all.remove(n);
                }
            }),
            Step::End(i) => self.write(i, |all, new| {
                let end = new
                    .trim_start_matches(|c| c != '\r' && c != '\n')
                    .to_owned();
                if let Some(last) = all.last_mut() {
                    match last.strip_suffix(&end) {
                        Some(bare) => *last = bare.to_owned(),
                        None => *last += &end,
                    }
                }
                all.retain(|l| !l.is_empty());
            }),
            Step::Remove(i) => {
                let _ = fs::remove_file(self.root.join(FILES[i].0));
            }
            Step::Lock => {
                let lock = self.root.join(".git/index.lock");
                self.locked = !self.locked;
                if self.locked {
                    fs::write(lock, "").unwrap();
                } else {
                    fs::remove_file(lock).unwrap();
                }
            }
            Step::Work => self.work()?,
            Step::StageBlock(n) => {
                let (file, at) = self.rt.state.blocks_shown()[n];
                let swap = Swap::of(&self.rt.state, file, at, false);
                self.asked.push_back(swap);
                self.run(move |s, _| s.stage_block(file, at));
            }
            Step::DiscardBlock(n) => {
                let (file, at) = self.rt.state.blocks_shown()[n];
                self.run(move |s, _| s.ask_to_discard_block(file, at));
                let s = &self.rt.state;
                let Some(Ask::Discard(Op::Rewrite { to, .. })) = &s.edits.ask else {
                    return Err(Failure::assert("asks", "it did not ask".to_owned()));
                };
                Swap::of(s, file, at, true).check(to)?;
            }
            Step::StageFile(n) => {
                let c = &self.rt.state.snapshot.changes[n];
                let (staged, path) = (c.staged, c.path.clone());
                self.run(move |s, _| s.stage(staged, &path));
            }
            Step::DiscardFile(n) => {
                let c = &self.rt.state.snapshot.changes[n];
                let path = c.path.clone();
                self.seen.remove(&path);
                if c.status != Status::Deleted {
                    self.seen.insert(path.clone(), c.new.clone());
                }
                self.run(move |s, _| s.ask_to_discard(&path));
            }
            Step::Type(i) => {
                self.count += 1;
                self.run(move |s, tx| {
                    s.show(Screen::Files, tx);
                    s.open(FILES[i].0, None, true, tx);
                });
                // It may be gone since.
                if self.rt.state.edits.ask.is_none() {
                    self.run(|s, _| s.buffers.focus());
                    let letter = char::from(b'A' + (self.count % 26) as u8);
                    self.rt.key(KeyEvent::from(Key::Text(letter.to_string())));
                    self.rt.frame(DT);
                    self.typed[i] = Some(shown(&self.rt.state));
                }
                self.run(|s, tx| s.show(Screen::Changes, tx));
            }
            Step::Save(i) => {
                let before = self.disk();
                let base = self.rt.state.edits.disk(FILES[i].0).map(str::to_owned);
                self.run(move |s, tx| {
                    s.save(
                        vec![FILES[i].0.to_owned()],
                        false,
                        crate::edit::Then::Stay,
                        tx,
                    )
                });
                self.saved(i, before.get(FILES[i].0) == base.as_ref())?;
            }
            Step::Press(button) => {
                let (paths, _) = asked(&self.rt.state).unwrap_or_default();
                let i = FILES
                    .iter()
                    .position(|(name, _)| paths.iter().any(|p| p == name));
                button.press(&mut self.rt)?;
                match (button, i) {
                    (Button::Overwrite, Some(i)) => self.saved(i, true)?,
                    (Button::DiscardMine, Some(i)) => self.typed[i] = None,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        for ((name, _), typed) in FILES.iter().zip(&self.typed) {
            let draft = self.rt.state.edits.draft(name);
            check("nothing-lost", draft == typed.as_deref(), || {
                format!("{name}: {draft:?} is unsaved, not {typed:?}")
            })?;
        }
        verify_fits(&self.rt)?;
        // Otherwise the lines of one text would be taken for those of another.
        let s = &self.rt.state;
        for (file, _) in s.blocks_shown() {
            let (c, shown) = (&s.snapshot.changes[file], &s.diff.files()[file]);
            let shown = [Side::Old, Side::New].map(|side| shown.text(side).unwrap_or_default());
            check(
                "blocks-are-of-the-text",
                shown == [&*c.old, &*c.new],
                || format!("{shown:?} is shown for {c:?}"),
            )?;
        }
        Ok(())
    }
}

impl Changes {
    /// Notes that the unsaved text of the file `i` was written, if it was to be.
    fn saved(&mut self, i: usize, is: bool) -> Result<(), Failure> {
        let asks = self.rt.state.edits.ask.is_some();
        check("asks-first", is != asks, || format!("asks: {asks}"))?;
        if is {
            let text = self.typed[i].take();
            let now = self.disk().get(FILES[i].0).cloned();
            check("saves", now == text, || format!("{now:?}, not {text:?}"))?;
        }
        Ok(())
    }
}
