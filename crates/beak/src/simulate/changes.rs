use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use repo::Status;
use repo::git::Branch;
use rune::{Key, KeyEvent, Runtime, Tx};
use rune_kit::diff::Side;
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{Button, DT, Model, asked, check, send, shown, start, verify_fits, verify_tabs};
use crate::diff_tabs::View;
use crate::edit::Ask;
use crate::source::Wish;
use crate::work::{Op, Worker};
use crate::{Screen, State, app, commands, windows};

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
    /// The exact version approved in each queued discard, in worker order.
    agreed: VecDeque<Texts>,
    /// Index entry visible when the user asked to unstage a whole file.
    staged: VecDeque<Option<String>>,
    /// The blocks that are to be staged or unstaged.
    asked: VecDeque<Swap>,
    /// The path and both texts of each change that is marked as reviewed.
    marked: BTreeSet<[String; 3]>,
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
    /// Types in this file of the diff.
    TypeInDiff(usize),
    /// Goes to the diff of this one of the changes, and may keep its tab.
    Diff(usize, bool),
    /// Shows all diffs on one page.
    All,
    /// Goes to the next or previous file, or else change.
    Walk {
        file: bool,
        forward: bool,
    },
    Close,
    Reopen,
    Split,
    OtherSide,
    /// Compares with the branch that everything started from, or no longer.
    Compare,
    /// Marks this file of the diff as reviewed, or no longer.
    Mark(usize),
    /// Shows this file of what is compared.
    Compared(usize),
    /// The app ends before it did what it still had to, and starts again from what was kept.
    Restart,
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
    fn mark(c: &repo::Change) -> [String; 3] {
        [&c.path, &c.old, &c.new].map(String::clone)
    }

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
            Some(Op::Stage { paths, .. }) => {
                done = !self.locked;
                for path in paths.iter().filter(|_| done) {
                    match disk.get(path) {
                        Some(text) => index_then.insert(path.clone(), text.clone()),
                        None => index_then.remove(path),
                    };
                }
            }
            Some(Op::Unstage(shown)) => {
                let staged = self.staged.pop_front().expect("unstage was requested");
                assert_eq!(shown.len(), 1);
                done = !self.locked && index.get(&shown[0].path) == staged.as_ref();
                for path in shown.iter().map(|c| &c.path).filter(|_| done) {
                    let (_, text) = FILES.iter().find(|(name, _)| name == path).unwrap();
                    index_then.insert(path.clone(), (*text).to_owned());
                }
            }
            Some(Op::Discard {
                tracked, unsaved, ..
            }) => {
                // What nobody was asked about must not get lost.
                let paths: Vec<_> = tracked.iter().map(|c| &c.path).collect();
                let seen = self.agreed.pop_front().expect("the discard was confirmed");
                let same = |p: &&String| disk.get(*p) == seen.get(*p);
                done = !self.locked
                    && paths.iter().all(same)
                    && tracked.iter().all(|c| index.get(&c.path) == Some(&c.old));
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
        self.compared()
    }

    /// Checks that what is compared is how the files are, once that is known.
    fn compared(&mut self) -> Result<(), Failure> {
        while self.rt.state.compare_request.is_busy() {
            std::thread::yield_now();
            self.rt.frame(DT);
        }
        self.rt.frame(DT);
        let Some(shown) = &self.rt.state.comparison else {
            return Ok(());
        };
        let disk = self.disk();
        let is = FILES
            .iter()
            .map(|(name, old)| (*name, *old, disk.get(*name)));
        let is = is.filter(|(_, old, new)| new.is_none_or(|new| new != old));
        let is: Vec<_> = is
            .map(|(name, old, new)| (name, old, new.map_or("", |t| t)))
            .collect();
        let shows = shown.changes.iter();
        let shows: Vec<_> = shows.map(|c| (&*c.path, &*c.old, &*c.new)).collect();
        check("compares", shows == is, || {
            format!("{shows:?} is shown for {is:?}")
        })?;
        let view = self.rt.state.view.as_ref();
        if view.is_some_and(|v| v.commit.is_some()) {
            let files = self.rt.state.diff.files().iter();
            let texts = files.map(|f| (f.path(), f.text(Side::New).unwrap_or_default()));
            let stale = texts
                .clone()
                .find(|(p, t)| !is.iter().any(|i| i.0 == *p && i.2 == *t));
            check("compared-diff", stale.is_none(), || {
                format!("{stale:?} is not one of {is:?}")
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
        let c = s.change(file).expect("the diff has it");
        let b = &s.blocks[file][at];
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
            &["branch", "base"],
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
            agreed: VecDeque::new(),
            staged: VecDeque::new(),
            asked: VecDeque::new(),
            marked: BTreeSet::new(),
        };
        all.run(|s, tx| {
            s.show(Screen::Changes, tx);
            s.open_all(tx);
        });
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
        steps.extend([Step::All, Step::All, Step::Close, Step::Close]);
        steps.extend([Step::Reopen, Step::Split, Step::Restart, Step::Compare]);
        if let Some(shown) = &s.comparison {
            steps.extend((0..shown.changes.len()).map(Step::Compared));
        }
        if s.beside.is_some() {
            steps.push(Step::OtherSide);
        }
        if s.in_diff() {
            for file in [false, true] {
                steps.extend([false, true].map(|forward| Step::Walk { file, forward }));
            }
            let files = 0..s.diff.files().len();
            steps.extend(files.clone().filter(|f| s.can_review(*f)).map(Step::Mark));
            steps.extend(files.filter(|f| s.is_live(*f)).map(Step::TypeInDiff));
        }
        for n in 0..s.snapshot.changes.len() {
            steps.extend([Step::Diff(n, false), Step::Diff(n, true)]);
        }
        for _ in 0..4 {
            let blocks = s.in_diff().then(|| s.blocks_shown());
            for (n, (file, _)) in blocks.into_iter().flatten().enumerate() {
                steps.push(Step::StageBlock(n));
                if s.change(file).is_some_and(|c| !c.staged) {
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
                if staged {
                    self.staged
                        .push_back((c.status != Status::Deleted).then(|| c.new.clone()));
                }
                self.run(move |s, _| s.stage(staged, &path));
            }
            Step::DiscardFile(n) => {
                let c = &self.rt.state.snapshot.changes[n];
                let path = c.path.clone();
                self.seen.clear();
                if c.status != Status::Deleted {
                    self.seen.insert(path.clone(), c.new.clone());
                }
                self.run(move |s, _| s.ask_to_discard(&path));
            }
            Step::Type(i) => {
                self.count += 1;
                self.run(move |s, tx| s.open(FILES[i].0, None, true, tx));
                // It may be gone since.
                if self.rt.state.edits.ask.is_none() {
                    self.run(|s, _| s.buffers.focus());
                    let letter = char::from(b'A' + (self.count % 26) as u8);
                    self.rt.key(KeyEvent::from(Key::Text(letter.to_string())));
                    self.rt.frame(DT);
                    self.typed[i] = Some(shown(&self.rt.state));
                }
            }
            Step::TypeInDiff(file) => {
                self.run(move |s, tx| s.edit(file, 1, tx));
                let s = &self.rt.state;
                if s.diff.editing() == Some(file) {
                    let name = s.diff.files()[file].path().to_owned();
                    let i = FILES.iter().position(|(n, _)| *n == name).unwrap();
                    self.count += 1;
                    let letter = char::from(b'A' + (self.count % 26) as u8);
                    self.rt.key(KeyEvent::from(Key::Text(letter.to_string())));
                    self.rt.frame(DT);
                    let draft = self.rt.state.edits.draft(&name).map(str::to_owned);
                    let typed = draft.as_ref().is_some_and(|d| d.contains(letter));
                    check("types", typed, || format!("{letter} made {draft:?}"))?;
                    self.typed[i] = draft;
                }
            }
            Step::Diff(n, keep) => {
                let key = View::of(None, &self.rt.state.snapshot.changes[n]).key();
                let all = View::all(None).key();
                self.run(move |s, tx| {
                    let view = View::of(None, &s.snapshot.changes[n]);
                    s.show_diff(view, keep, tx);
                });
                let front = self.rt.state.front_diff().map(|b| b.path.clone());
                let is = front.as_ref() == Some(&key) || !keep && front == Some(all);
                check("opens", is, || format!("{front:?} shows, not {key:?}"))?;
            }
            Step::All => self.run(|s, tx| s.open_all(tx)),
            Step::Walk { file, forward } => self.run(move |s, tx| {
                if file {
                    s.step_file(forward, tx);
                } else {
                    s.step_in_changes(forward, tx);
                }
            }),
            Step::Close => self.run(|s, tx| commands::choose("Close Tab", s, tx)),
            Step::Reopen => self.run(|s, tx| commands::choose("Reopen Closed Tab", s, tx)),
            Step::Split => self.run(|s, tx| commands::choose("Split Editor", s, tx)),
            Step::Compare => {
                self.run(|s, _| {
                    if s.comparison.is_some() {
                        s.close_comparison();
                    } else {
                        let base = Branch {
                            worktree: None,
                            name: "base".to_owned(),
                            remote: None,
                            current: false,
                            time: 0,
                        };
                        s.compare_with(base, Wish::All);
                    }
                });
                self.compared()?;
            }
            Step::Compared(n) => self.run(move |s, tx| {
                let shown = s.comparison.clone().unwrap();
                let view = View::of(Some(shown.clone()), &shown.changes[n]);
                s.show_diff(view, false, tx);
            }),
            Step::Mark(file) => {
                let mark = Self::mark(self.rt.state.change(file).unwrap());
                if !self.marked.remove(&mark) {
                    self.marked.insert(mark);
                }
                self.run(move |s, tx| s.toggle_reviewed(file, tx));
            }
            Step::OtherSide => self.run(|s, tx| s.use_side(!s.right, tx)),
            Step::Restart => {
                let before = serde_json::to_value(self.rt.state.as_kept()).unwrap();
                let kept = serde_json::from_value(before).unwrap();
                windows::closed("main");
                let root = Some(self.root.clone());
                self.rt = start(app("main".to_owned(), root, Some(kept)));
                self.rt.state.worker = Some(Worker::hold(self.root.clone()));
                self.asked.clear();
                self.agreed.clear();
                self.staged.clear();
                self.marked.clear();
                self.rt.frame(DT);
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
                let about = (0..FILES.len()).filter(|i| paths.iter().any(|p| p == FILES[*i].0));
                let about: Vec<usize> = about.collect();
                // Only what nothing else changed is saved without another question.
                let disk = self.disk();
                let same = |i: &usize| {
                    let name = FILES[*i].0;
                    disk.get(name).map(String::as_str) == self.rt.state.edits.disk(name)
                };
                let same: Vec<bool> = about.iter().map(same).collect();
                if matches!(button, Button::Lose)
                    && matches!(
                        self.rt.state.edits.ask,
                        Some(Ask::Discard(Op::Discard { .. }))
                    )
                {
                    self.agreed.push_back(std::mem::take(&mut self.seen));
                }
                button.press(&mut self.rt)?;
                match button {
                    Button::Overwrite | Button::Save => {
                        let over = matches!(button, Button::Overwrite);
                        let asks = !over && same.contains(&false);
                        let is = self.rt.state.edits.ask.is_some();
                        check("asks-first", is == asks, || format!("asks: {is}"))?;
                        for (i, same) in about.into_iter().zip(same) {
                            if over || same {
                                self.written(i)?;
                            }
                        }
                    }
                    Button::DiscardMine | Button::Discard => {
                        for i in about {
                            self.typed[i] = None;
                        }
                    }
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
        let s = &self.rt.state;
        verify_tabs(s)?;
        if !s.in_diff() {
            return Ok(());
        }
        for file in (0..s.shown.len()).filter(|f| s.can_review(*f)) {
            let c = s.change(file).expect("the diff has it");
            let marked = self.marked.contains(&Self::mark(c));
            let is = s.is_reviewed(file);
            check("reviewed", is == marked, || {
                format!("{c:?} is marked: {is}")
            })?;
        }
        // Otherwise the lines of one text would be taken for those of another.
        for (file, _) in s.blocks_shown() {
            let c = s.change(file).expect("the diff has it");
            let shown = &s.diff.files()[file];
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
        if is { self.written(i) } else { Ok(()) }
    }

    fn written(&mut self, i: usize) -> Result<(), Failure> {
        let text = self.typed[i].take();
        let now = self.disk().get(FILES[i].0).cloned();
        check("saves", now == text, || format!("{now:?}, not {text:?}"))
    }
}
