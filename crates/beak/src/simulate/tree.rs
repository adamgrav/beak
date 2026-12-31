use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Key, KeyEvent, Runtime, Tx};
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{Button, DT, Model, asked, check, send, shown, start, verify_fits, verify_tabs};
use crate::entries::{Entry, after_move};
use crate::files::unnamed_id;
use crate::source::within;
use crate::work::Worker;
use crate::{State, app, windows};

const FILES: [&str; 8] = [
    "a.txt",
    "d/b.txt",
    "d/e/c.txt",
    "f/g/h/x.txt",
    "f/g/h/y.txt",
    // Git ignores these.
    "run.log",
    "skip/deep/z.txt",
    "skip/deep/er/w.txt",
];
/// What things are renamed to: names that are free, taken, in other folders, or differ from
/// another only by case, and no names.
const NAMES: [&str; 11] = [
    "a.txt",
    "c.txt",
    "b.txt",
    "d",
    "e",
    "new",
    "new/deep/one",
    "../out",
    "",
    "A.txt",
    "D",
];

/// A folder of which files and folders are made, renamed and moved while some are being edited.
pub struct Tree {
    rt: Runtime<State>,
    root: PathBuf,
    count: usize,
    /// The unsaved text of each file.
    typed: BTreeMap<String, String>,
    /// Something else changed what there is, and the app was not told yet.
    behind: bool,
    /// Nothing happened since the folder was read.
    read: bool,
}

/// What there is on disk: the text of each file, and nothing for a folder.
type Disk = BTreeMap<String, Option<String>>;

/// The numbers are places in the list of what there is on disk.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Step {
    Open(usize),
    Type,
    Save,
    Close,
    /// Gives it one of the names.
    Rename(usize, usize),
    /// Drops it on another, or on the folder that is open.
    Move(usize, Option<usize>),
    Duplicate(usize),
    /// Makes a file or folder with one of the names beside or in it.
    New(usize, usize, bool),
    Collapse,
    /// Opens or closes a folder.
    Toggle(usize),
    /// Something else writes, or takes away, a file.
    Written(usize),
    Removed(usize),
    /// The folder is read again.
    Read,
    Press(Button),
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(root).args(args).output();
    assert!(out.unwrap().status.success(), "{args:?}");
}

fn walk(root: &Path, dir: &Path, all: &mut Disk) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.ends_with(".git") {
            continue;
        }
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        if path.is_dir() {
            all.insert(name, None);
            walk(root, &path, all);
        } else {
            all.insert(name, Some(fs::read_to_string(&path).unwrap()));
        }
    }
}

/// The folders that `path` is in.
fn above(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(i, _)| &path[..i])
}

impl Tree {
    fn disk(&self) -> Disk {
        let mut all = Disk::new();
        walk(&self.root, &self.root, &mut all);
        all
    }

    fn at(&self, i: usize) -> String {
        self.disk().into_keys().nth(i).expect("it was offered")
    }

    fn run(&mut self, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
        send(&self.rt, f);
        self.rt.frame(DT);
        self.rt.frame(DT);
    }

    fn tabs(&self) -> BTreeSet<String> {
        let all = self.rt.state.panes().flat_map(|p| &p.open);
        all.map(|b| b.path.clone()).collect()
    }

    /// Moves something with `f`, and checks that nothing but its place changed, or nothing at all.
    fn moves(
        &mut self,
        old: &str,
        f: impl FnOnce(&mut State, &mut Tx) + Send + 'static,
    ) -> Result<(), Failure> {
        let (before, tabs) = (self.disk(), self.tabs());
        self.run(f);
        let after = self.disk();
        let told = self.rt.state.edits.ask.is_some();
        if told || after == before {
            check("moves-nothing", after == before, || {
                format!("it said that {old} did not move, but {before:?} became {after:?}")
            })?;
            let now = self.tabs();
            return check("keeps-tabs", tabs == now, || {
                format!("{tabs:?} became {now:?}")
            });
        }
        // Of the new folders on the way, an empty one could be any.
        let new = after.keys().rfind(|p| {
            let as_new = |q: &String| after_move(q, old, p).unwrap_or_else(|| q.clone());
            before
                .iter()
                .all(|(q, text)| after.get(&as_new(q)) == Some(text))
                && !before.contains_key(*p)
        });
        let Some(new) = new.cloned() else {
            return Err(Failure::assert(
                "moves-whole",
                format!("{old} moved, and {before:?} became {after:?}"),
            ));
        };
        let place = |q: &String| after_move(q, old, &new).unwrap_or_else(|| q.clone());
        let mut expected: Disk = before.iter().map(|(q, t)| (place(q), t.clone())).collect();
        expected.extend(above(&new).map(|dir| (dir.to_owned(), None)));
        check("moves-only-that", after == expected, || {
            format!("{old} became {new}, and there is {after:?}, not {expected:?}")
        })?;
        self.typed = std::mem::take(&mut self.typed)
            .into_iter()
            .map(|(q, text)| (place(&q), text))
            .collect();
        let (tabs, now) = (tabs.iter().map(place).collect(), self.tabs());
        check("tabs-follow", now == tabs, || {
            format!("{old} became {new}, and the tabs are {now:?}, not {tabs:?}")
        })
    }

    /// Saves these with `f`, which has to ask first about those that changed on disk.
    fn saves(
        &mut self,
        paths: &[String],
        over: bool,
        f: impl FnOnce(&mut Tree) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let mut expected = self.disk();
        for path in paths {
            let base = self.rt.state.edits.disk(path).map(str::to_owned);
            let same = expected.get(path).is_some_and(|now| *now == base);
            if let Some(text) = self.typed.get(path).filter(|_| same || over).cloned() {
                self.typed.remove(path);
                expected.insert(path.clone(), Some(text));
            }
        }
        f(self)?;
        let after = self.disk();
        check("saves", after == expected, || {
            format!("{after:?}, not {expected:?}")
        })
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Model for Tree {
    const ID: &'static str = "tree";
    const ABOUT: &'static str = "Make, rename and move files and folders while editing them";
    type Step = Step;

    fn start() -> Tree {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        windows::closed("main");
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("beak-tree-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for name in FILES {
            let file = root.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, format!("{name}\n")).unwrap();
        }
        let root = fs::canonicalize(root).unwrap();
        git(&root, &["init", "-q"]);
        fs::write(root.join(".git/info/exclude"), "*.log\nskip/\n").unwrap();
        // Git tracks some of them.
        git(&root, &["add", "a.txt", "d/e", "f/g/h/x.txt"]);
        let mut rt = start(app("main".to_owned(), Some(root.clone()), None));
        rt.state.worker = Some(Worker::hold(root.clone()));
        Tree {
            rt,
            root,
            count: 0,
            typed: BTreeMap::new(),
            behind: false,
            read: true,
        }
    }

    fn steps(&self) -> Vec<Step> {
        let s = &self.rt.state;
        if let Some((_, buttons)) = asked(s) {
            return buttons.into_iter().map(Step::Press).collect();
        }
        let disk = self.disk();
        let mut steps = vec![Step::Collapse, Step::Read, Step::Read];
        for (i, (path, text)) in disk.iter().enumerate() {
            // Nobody can do anything with what doesn't show.
            if s.ignored.is_inside(path) && !s.explorer.contains(path) {
                continue;
            }
            if text.is_none() && s.explorer.contains(path) {
                steps.extend([Step::Toggle(i); 3]);
            }
            let last = path.rsplit('/').next().unwrap_or(path);
            // Git takes a folder for the file that it knows by that name in another case.
            let fits = |n: &usize| {
                let name = NAMES[*n];
                name.to_lowercase() == name || name.to_lowercase() == last.to_lowercase()
            };
            // Nor does it list all of a folder called what a file is that it tracks.
            let beside = path.strip_suffix(last).unwrap_or_default();
            let clear = |n: &usize| {
                text.is_some()
                    || !NAMES[*n].ends_with(".txt")
                    || disk.contains_key(&format!("{beside}{}", NAMES[*n]))
            };
            let names = (0..NAMES.len()).filter(fits).filter(clear);
            steps.extend(names.map(|n| Step::Rename(i, n)));
            steps.extend((0..disk.len()).map(|to| Step::Move(i, Some(to))));
            steps.push(Step::Move(i, None));
            let names = [0, 3, 5, 6];
            steps.extend(names.map(|n| Step::New(i, n, n % 2 == 1)));
            if text.is_some() {
                steps.extend([Step::Open(i); 8]);
                steps.extend([Step::Duplicate(i), Step::Written(i), Step::Removed(i)]);
            }
        }
        if s.buffers.current().is_some() {
            steps.extend([Step::Type; 40]);
            steps.extend([Step::Save; 10]);
            steps.extend([Step::Close; 5]);
        }
        steps
    }

    fn step(&mut self, step: Step) -> Result<(), Failure> {
        self.read = matches!(step, Step::Read);
        match step {
            Step::Open(i) => {
                let path = self.at(i);
                self.run(move |s, tx| s.open(&path, None, true, tx));
            }
            Step::Type => {
                self.count += 1;
                let path = self.rt.state.buffers.current().unwrap().path.clone();
                self.run(|s, _| s.buffers.focus());
                let letter = char::from(b'A' + (self.count % 26) as u8);
                self.rt.key(KeyEvent::from(Key::Text(letter.to_string())));
                self.rt.frame(DT);
                self.typed.insert(path, shown(&self.rt.state));
            }
            Step::Save => {
                let path = self.rt.state.buffers.current().unwrap().path.clone();
                self.saves(&[path], false, |t| {
                    t.run(State::save_current);
                    Ok(())
                })?;
            }
            Step::Close => {
                let path = self.rt.state.buffers.current().unwrap().path.clone();
                self.run(move |s, tx| s.close_tab(path, tx));
            }
            Step::Rename(i, n) => {
                let old = self.at(i);
                let id = old.clone();
                self.moves(&old, move |s, tx| s.renamed(&id, NAMES[n], tx))?;
            }
            Step::Move(i, to) => {
                let old = self.at(i);
                let to = to.map(|to| self.at(to)).unwrap_or_default();
                let id = old.clone();
                self.moves(&old, move |s, tx| {
                    let folder = s.folder_of(&to);
                    s.move_into(&id, &folder, tx);
                })?;
            }
            Step::Duplicate(i) => {
                let path = self.at(i);
                let mut expected = self.disk();
                self.run(move |s, tx| s.on_file(Entry::Duplicate, &path, tx));
                let after = self.disk();
                expected.retain(|p, text| after.get(p) != Some(text));
                check("duplicates", expected.is_empty(), || {
                    format!("{expected:?} is lost")
                })?;
            }
            Step::New(i, n, dir) => {
                let beside = self.at(i);
                let before = self.disk();
                self.run(move |s, tx| {
                    let folder = s.folder_of(&beside);
                    s.name_new(&folder, dir, "");
                    s.named(&unnamed_id(&folder, dir), NAMES[n], tx);
                });
                let after = self.disk();
                let kept = before.iter().all(|(p, text)| after.get(p) == Some(text));
                check("makes", kept, || format!("{before:?} became {after:?}"))?;
                if self.rt.state.edits.ask.is_some() {
                    check("makes-nothing", before == after, || {
                        format!("it failed, but {before:?} became {after:?}")
                    })?;
                }
            }
            Step::Toggle(i) => {
                let id = self.at(i);
                self.run(move |s, _| {
                    s.explorer.toggle(&id);
                    s.toggled(&id);
                });
            }
            Step::Collapse => self.run(|s, _| s.collapse_folders()),
            Step::Written(i) => {
                self.count += 1;
                let path = self.at(i);
                fs::write(self.root.join(path), format!("written {}\n", self.count)).unwrap();
                self.run(|s, _| s.refresh());
            }
            Step::Removed(i) => {
                fs::remove_file(self.root.join(self.at(i))).unwrap();
                self.behind = true;
            }
            Step::Read => {
                self.rt.state.worker.as_ref().unwrap().deliver();
                self.rt.frame(DT);
                self.rt.frame(DT);
                self.behind = false;
            }
            Step::Press(button) => {
                let (paths, _) = asked(&self.rt.state).unwrap_or_default();
                let press = |t: &mut Tree| button.press(&mut t.rt);
                match button {
                    Button::Save | Button::Overwrite => {
                        let over = matches!(button, Button::Overwrite);
                        self.saves(&paths, over, press)?;
                    }
                    _ => press(self)?,
                }
                if matches!(button, Button::Discard | Button::DiscardMine) {
                    self.typed.retain(|p, _| !paths.contains(p));
                }
            }
        }
        // What was typed back to what is on disk is not unsaved.
        let edits = &self.rt.state.edits;
        self.typed.retain(|p, text| edits.disk(p) != Some(text));
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        let s = &self.rt.state;
        let drafts = s
            .edits
            .drafts()
            .map(|(p, _, text)| (p.to_owned(), text.to_owned()));
        let drafts: BTreeMap<_, _> = drafts.collect();
        check("nothing-lost", drafts == self.typed, || {
            format!("{drafts:?} is unsaved, not {:?}", self.typed)
        })?;
        verify_tabs(s)?;
        verify_fits(&self.rt)?;
        if self.behind {
            return Ok(());
        }
        let disk = self.disk();
        let files: Vec<_> = disk
            .iter()
            .filter(|(_, t)| t.is_some())
            .map(|(p, _)| p)
            .collect();
        // What is in an ignored folder may not have been read.
        for file in &files {
            let shows = s.explorer.contains(file) || s.ignored.is_inside(file);
            check("lists-files", shows, || {
                format!("{file} is not in the tree")
            })?;
        }
        let ignored = s.ignored.outer.files.iter().chain(&s.ignored.inside.files);
        for file in s.paths.iter().chain(ignored) {
            // Git goes on listing one that it tracks when a folder takes its name.
            check("no-old-files", disk.contains_key(file), || {
                format!("{file} is no longer there")
            })?;
        }
        // Which folders are left is only known once they are read.
        if !self.read {
            return Ok(());
        }
        for folder in disk.iter().filter(|(_, t)| t.is_none()).map(|(p, _)| p) {
            let shows = s.is_folder(folder) || s.ignored.is_inside(folder);
            check("lists-folders", shows, || {
                format!("{folder} is not in the tree")
            })?;
        }
        for (path, text) in &disk {
            let mut folders = above(path).chain(text.is_none().then_some(&**path));
            let is = path.ends_with(".log")
                || folders.any(|folder| folder.rsplit('/').next() == Some("skip"));
            check("greys-ignored", s.ignored.holds(path) == is, || {
                format!(
                    "{path} is taken for {}",
                    if is { "known" } else { "ignored" }
                )
            })?;
        }
        // An open one shows all that is in it.
        for path in disk.keys().filter(|p| s.ignored.is_inside(p)) {
            let (folder, _) = path.rsplit_once('/').expect("it is inside");
            if s.explorer.is_expanded(folder) {
                check(
                    "reads-open-folders",
                    s.explorer.contains(path) || s.is_folder(path),
                    || format!("{path} is not in the tree"),
                )?;
            }
        }
        for folder in &s.folders {
            let is = disk.keys().any(|p| within(p, folder));
            check("no-old-folders", is, || {
                format!("{folder} is no longer there")
            })?;
        }
        Ok(())
    }
}

/// Where the row for `name` is.
fn row_at(rt: &Runtime<State>, name: &str) -> (f32, f32) {
    let all = rt.elements();
    let row = all.iter().find(|e| {
        e.path.contains("explorer") && e.text.as_deref() == Some(name) && e.rect[3] > 0.0
    });
    let [x, y, w, h] = row.unwrap_or_else(|| panic!("no row {name}")).rect;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn files_dropped_from_outside_are_copied_to_where_they_land() {
    let mut t = Tree::start();
    let outside = t.root.with_extension("outside");
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(outside.join("pack")).unwrap();
    fs::write(outside.join("new.txt"), "new").unwrap();
    fs::write(outside.join("pack/in.txt"), "in").unwrap();
    t.step(Step::Read).unwrap();
    let mut before = t.disk();

    // Onto a closed folder, which opens to show what came.
    let file = vec![outside.join("new.txt")];
    let at = row_at(&t.rt, "d");
    t.rt.drag_files(file.clone(), Some(at));
    t.rt.frame(DT);
    t.rt.frame(DT);
    assert_eq!(t.rt.state.landing.as_deref(), Some("d"));
    t.rt.drag_files_leave();
    t.rt.frame(DT);
    assert_eq!(t.rt.state.landing, None);
    t.rt.drop_files(file.clone(), Some(at));
    t.rt.frame(DT);
    t.step(Step::Read).unwrap();
    before.insert("d/new.txt".to_owned(), Some("new".to_owned()));
    assert_eq!(t.disk(), before);
    assert_eq!(t.rt.state.landing, None);
    assert_eq!(t.rt.state.chosen(), Some("d/new.txt"));
    row_at(&t.rt, "new.txt");

    // Below the rows is the folder that is open.
    let (x, _) = at;
    let both = vec![outside.join("new.txt"), outside.join("pack")];
    t.rt.drop_files(both, Some((x, 700.0)));
    t.rt.frame(DT);
    t.step(Step::Read).unwrap();
    before.insert("new.txt".to_owned(), Some("new".to_owned()));
    before.insert("pack".to_owned(), None);
    before.insert("pack/in.txt".to_owned(), Some("in".to_owned()));
    assert_eq!(t.disk(), before);

    // Nothing is replaced, and it says so.
    fs::write(outside.join("new.txt"), "newer").unwrap();
    t.rt.drop_files(file, Some((x, 700.0)));
    t.rt.frame(DT);
    t.step(Step::Read).unwrap();
    assert_eq!(t.disk(), before);
    assert!(t.rt.state.edits.ask.is_some());
    t.step(Step::Press(Button::Ok)).unwrap();
    // Nothing can be dropped until the dialog is gone.
    for _ in 0..40 {
        t.rt.frame(DT);
    }

    // What Git ignores shows as well, also in a folder that was not read yet.
    fs::write(outside.join("new.log"), "log").unwrap();
    let log = vec![outside.join("new.log")];
    t.rt.drop_files(log.clone(), Some((x, 700.0)));
    t.rt.frame(DT);
    t.step(Step::Read).unwrap();
    assert!(t.rt.state.edits.ask.is_none());
    assert!(t.rt.state.ignored.holds("new.log"));
    row_at(&t.rt, "new.log");
    let at = row_at(&t.rt, "skip");
    t.rt.drop_files(log, Some(at));
    t.rt.frame(DT);
    t.step(Step::Read).unwrap();
    assert_eq!(t.rt.state.chosen(), Some("skip/new.log"));
    t.verify().unwrap();
    fs::remove_dir_all(&outside).unwrap();
}

#[test]
fn a_click_opens_what_git_ignores() {
    let mut t = Tree::start();
    fs::write(t.root.join("skip/y.txt"), "why").unwrap();
    // Longer than a double click takes, between them.
    let click = |t: &mut Tree, name: &str| {
        let (x, y) = row_at(&t.rt, name);
        t.rt.pointer_move(x, y);
        t.rt.pointer_down(x, y);
        t.rt.pointer_up(x, y);
        for _ in 0..60 {
            t.rt.frame(DT);
        }
    };
    click(&mut t, "skip");
    // This one shares a row with the only folder in it once that is known.
    click(&mut t, "deep");
    assert!(t.rt.state.explorer.contains("skip/deep/z.txt"));
    click(&mut t, "y.txt");
    let open = t.rt.state.buffers.current().unwrap();
    assert_eq!((&*open.path, &*open.edit.text), ("skip/y.txt", "why"));

    // One that is alone in the folder opens along with it.
    fs::remove_file(t.root.join("skip/y.txt")).unwrap();
    fs::remove_file(t.root.join("skip/deep/z.txt")).unwrap();
    t.run(|s, _| s.collapse_folders());
    t.step(Step::Read).unwrap();
    click(&mut t, "skip");
    assert!(t.rt.state.explorer.contains("skip/deep/er/w.txt"));
    assert!(t.rt.state.explorer.is_expanded("skip/deep/er"));
}

/// Has a file with this unsaved text take the place of one that something else deleted while it
/// was open, with unsaved text or not. Tells the tabs, and the unsaved text of each file.
fn takes_the_place(gone: Option<&str>, coming: Option<&str>) -> (Tree, Vec<String>) {
    let mut t = Tree::start();
    for (path, typed) in [("d/b.txt", gone), ("a.txt", coming)] {
        t.run(move |s, tx| s.open(path, None, true, tx));
        if let Some(letter) = typed {
            t.rt.key(KeyEvent::from(Key::Text(letter.to_owned())));
            t.rt.frame(DT);
        }
    }
    fs::remove_file(t.root.join("d/b.txt")).unwrap();
    // It is called that first, then goes there.
    t.run(|s, tx| s.renamed("a.txt", "b.txt", tx));
    t.run(|s, tx| s.move_into("b.txt", "d", tx));
    let open = t.rt.state.buffers.open.iter();
    let open = open.map(|b| b.path.clone()).collect();
    (t, open)
}

#[test]
fn a_file_that_takes_the_place_of_a_deleted_one_takes_its_tab() {
    for coming in [None, Some("X")] {
        let (t, open) = takes_the_place(None, coming);
        assert_eq!(open, ["d/b.txt"]);
        let text = &t.rt.state.buffers.open[0].edit.text;
        assert!(text.contains("a.txt"), "{text}");
        assert_eq!(text.contains('X'), coming.is_some());
        assert_eq!(
            t.rt.state.edits.draft("d/b.txt").is_some(),
            coming.is_some()
        );
        verify_tabs(&t.rt.state).unwrap();
    }
}

#[test]
fn saving_a_deleted_draft_lists_it_before_the_next_scan() {
    let mut t = Tree::start();
    let i = t.disk().keys().position(|p| p == "d/b.txt").unwrap();
    t.step(Step::Read).unwrap();
    t.step(Step::Open(i)).unwrap();
    t.step(Step::Type).unwrap();
    let expected = shown(&t.rt.state);
    t.step(Step::Removed(i)).unwrap();
    t.step(Step::Read).unwrap();
    assert!(!t.rt.state.explorer.contains("d/b.txt"));
    t.step(Step::Save).unwrap();
    assert!(!t.root.join("d/b.txt").exists());
    t.step(Step::Press(Button::Overwrite)).unwrap();
    assert_eq!(
        fs::read_to_string(t.root.join("d/b.txt")).unwrap(),
        expected
    );
    assert!(t.rt.state.explorer.contains("d/b.txt"));
    t.verify().unwrap();
}

#[test]
fn unsaved_text_of_a_deleted_file_keeps_its_place() {
    for coming in [None, Some("X")] {
        let (t, open) = takes_the_place(Some("Y"), coming);
        assert_eq!(open, ["d/b.txt", "b.txt"]);
        let s = &t.rt.state;
        assert!(s.edits.draft("d/b.txt").unwrap().contains('Y'));
        assert_eq!(s.edits.draft("b.txt").is_some(), coming.is_some());
        assert!(s.edits.ask.is_some() && t.root.join("b.txt").exists());
        verify_tabs(s).unwrap();
    }
}

#[test]
fn a_moved_folder_takes_the_tabs_of_deleted_files_on_both_sides() {
    let mut t = Tree::start();
    t.run(|s, tx| s.open("f/g/h/x.txt", None, true, tx));
    t.run(|s, tx| {
        let from = s.buffers.id;
        s.send_tab(
            "f/g/h/x.txt",
            from,
            crate::panes::Target::Side(true),
            true,
            tx,
        );
    });
    assert!(t.rt.state.beside.is_some());
    // Another folder with a file of that name, open on one side.
    fs::create_dir(t.root.join("other")).unwrap();
    fs::write(t.root.join("other/x.txt"), "other").unwrap();
    t.run(|s, tx| s.open("other/x.txt", None, true, tx));
    fs::remove_dir_all(t.root.join("f/g/h")).unwrap();
    t.run(|s, tx| s.renamed("other", "h", tx));
    t.run(|s, tx| s.move_into("h", "f/g", tx));
    let s = &t.rt.state;
    let open: Vec<_> = s.panes().flat_map(|p| &p.open).collect();
    assert_eq!(open.len(), 1);
    assert_eq!(
        (&*open[0].path, &*open[0].edit.text),
        ("f/g/h/x.txt", "other")
    );
    assert!(s.beside.is_none());
    verify_tabs(s).unwrap();
}
