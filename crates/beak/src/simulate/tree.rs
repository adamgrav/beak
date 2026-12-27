use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Key, KeyEvent, Runtime, Tx};
use serde::{Deserialize, Serialize};
use tear_host::Failure;

use super::{Button, DT, Model, asked, check, send, shown, start, verify_fits, verify_tabs};
use crate::edit::Ask;
use crate::entries::{Entry, after_move};
use crate::files::unnamed_id;
use crate::source::within;
use crate::work::Worker;
use crate::{State, app, windows};

const FILES: [&str; 5] = [
    "a.txt",
    "d/b.txt",
    "d/e/c.txt",
    "f/g/h/x.txt",
    "f/g/h/y.txt",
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
            let last = path.rsplit('/').next().unwrap_or(path);
            // Git takes a folder for the file that it knows by that name in another case.
            let fits = |n: &usize| {
                let name = NAMES[*n];
                name.to_lowercase() == name || name.to_lowercase() == last.to_lowercase()
            };
            let names = (0..NAMES.len()).filter(fits);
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
        let listed: Vec<_> = s.paths.iter().collect();
        check("lists-files", listed == files, || {
            format!("{listed:?}, not {files:?}")
        })?;
        // Which folders are left is only known once they are read.
        if !self.read {
            return Ok(());
        }
        for folder in disk.iter().filter(|(_, t)| t.is_none()).map(|(p, _)| p) {
            check("lists-folders", s.is_folder(folder), || {
                format!("{folder} is not in the tree")
            })?;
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

    // The tree doesn't show what Git ignores, so that is told.
    fs::write(t.root.join(".gitignore"), ".env\n").unwrap();
    fs::write(outside.join(".env"), "secret").unwrap();
    t.rt.drop_files(vec![outside.join(".env")], Some((x, 700.0)));
    t.rt.frame(DT);
    t.rt.state.worker.as_ref().unwrap().deliver();
    t.rt.frame(DT);
    assert!(t.root.join(".env").exists());
    let Some(Ask::Notice(title, message)) = &t.rt.state.edits.ask else {
        panic!("nothing was said");
    };
    assert_eq!(*title, "Copied, but not shown");
    assert!(message.ends_with("\n.env"), "{message}");
    fs::remove_dir_all(&outside).unwrap();
}
