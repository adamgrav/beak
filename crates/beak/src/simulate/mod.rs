//! Tear uses whole windows without a screen, in ways that nobody would think of, and checks after
//! every step that no text was lost. `just simulate` starts it.
mod changes;
mod layout;
mod tabs;
mod tree;
mod updates;
mod windows;

use std::cell::RefCell;
use std::fs;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{App, ElementInfo, Env, OverflowKind, Runtime, Tx};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tear_host::{Choice, ErasedTest, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};

use crate::State;
use crate::edit::Ask;

const DT: f64 = 1.0 / 60.0;
const FILES: [(&str, &str); 3] = [("a.txt", "a\n"), ("b.txt", "b\r\nb\r\n"), ("c.rs", "")];

/// What is done to the app, and what has to be true of it.
trait Model: Sized + 'static {
    const ID: &'static str;
    const ABOUT: &'static str;
    type Step: Serialize + DeserializeOwned + Send;

    fn start() -> Self;
    /// What can be done now.
    fn steps(&self) -> Vec<Self::Step>;
    fn step(&mut self, step: Self::Step) -> Result<(), Failure>;
    fn verify(&self) -> Result<(), Failure>;
}

struct Driver<M>(PhantomData<fn() -> M>);

impl<M: Model> Host for Driver<M> {
    type App = M;
    type Action = M::Step;
    type Reply = ();
    type Snap = Value;

    fn open(&self, _: &HostCtx) -> Result<M, Failure> {
        let m = M::start();
        m.verify()?;
        Ok(m)
    }

    fn act(&self, m: &mut M, step: M::Step, _: &HostCtx) -> Result<(), Failure> {
        m.step(step)?;
        m.verify()
    }

    fn observe(&self, m: &M, _: &HostCtx) -> Option<Value> {
        Some(json!(m.steps()))
    }
}

impl<M: Model> Test for Driver<M> {
    type Action = M::Step;
    type State = ();

    fn info(&self) -> TestInfo {
        TestInfo {
            id: M::ID.into(),
            description: Some(M::ABOUT.into()),
            max_steps: Some(30),
            ..Default::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("beak", Driver::<M>(PhantomData))
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<M::Step>> {
        let steps = w.snapshot("beak").expect("it was observed").clone();
        let steps: Vec<M::Step> = serde_json::from_value(steps).expect("they were steps");
        steps.into_iter().map(Choice::exact).collect()
    }

    fn act(&self, w: &mut World<'_, ()>, step: M::Step) -> Result<(), Failure> {
        w.send("beak", step);
        Ok(())
    }
}

fn test<M: Model>() -> Box<dyn ErasedTest> {
    Box::new(Driver::<M>(PhantomData))
}

#[test]
#[ignore = "started by just simulate"]
fn serve() -> std::io::Result<()> {
    assert!(
        std::env::var_os("TEAR_CHANNEL_FDS").is_some(),
        "run just simulate"
    );
    tear_host::serve_tests(vec![
        test::<tabs::Tabs>(),
        test::<windows::Windows>(),
        test::<changes::Changes>(),
        test::<layout::Layout>(),
        test::<tree::Tree>(),
    ])
}

thread_local! {
    /// The windows that the app asked for, which are still to be started.
    static OPENED: RefCell<Vec<(String, App<State>)>> = const { RefCell::new(Vec::new()) };
}

pub fn opened(key: String, app: App<State>) {
    OPENED.with_borrow_mut(|all| all.push((key, app)));
}

fn start(app: App<State>) -> Runtime<State> {
    let mut rt = app.headless_runtime((1200.0, 800.0), Env::new(true, 1.0));
    // The steps say when files changed.
    rt.state.loading = false;
    rt.frame(DT);
    rt
}

/// Does this in the next frame, as a click would.
fn send(rt: &Runtime<State>, f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
    rt.state.handle.get().expect("it is set").update(f);
}

/// The file that a window shows.
fn current(s: &State) -> Option<usize> {
    let b = s.buffers.current()?;
    FILES.iter().position(|(name, _)| *name == b.path)
}

/// The text that the open file would be saved as.
fn shown(s: &State) -> String {
    s.buffers.current().map(|b| b.text()).unwrap_or_default()
}

/// A folder with some files, and what the user did to them.
struct Files {
    root: PathBuf,
    /// What each file holds, and the unsaved text that the user typed.
    disk: [String; 3],
    typed: [Option<String>; 3],
    /// What the text was typed over.
    base: [String; 3],
    count: usize,
}

impl Files {
    fn new() -> Files {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("beak-model-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for (name, text) in FILES {
            fs::write(root.join(name), text).unwrap();
        }
        let disk = FILES.map(|(_, text)| text.to_owned());
        Files {
            root: fs::canonicalize(root).unwrap(),
            base: disk.clone(),
            disk,
            typed: [const { None }; 3],
            count: 0,
        }
    }

    fn letter(&mut self) -> char {
        self.count += 1;
        char::from(b'A' + (self.count % 26) as u8)
    }

    /// Something else writes the file `i`.
    fn write(&mut self, i: usize) {
        self.count += 1;
        self.disk[i] = format!("written {}\n", self.count);
        fs::write(self.root.join(FILES[i].0), &self.disk[i]).unwrap();
        self.follow();
    }

    /// Whether the file `i` is written, given that it was not changed by something else meanwhile.
    fn saved(&mut self, i: usize, over: bool) {
        if (over || self.disk[i] == self.base[i])
            && let Some(text) = self.typed[i].take()
        {
            self.disk[i] = text;
        }
        self.follow();
    }

    /// Notes what became of the files that a question was about.
    fn answered(&mut self, button: Button, paths: &[String]) {
        for i in (0..3).filter(|i| paths.iter().any(|p| p == FILES[*i].0)) {
            match button {
                Button::Save => self.saved(i, false),
                Button::Overwrite => self.saved(i, true),
                Button::Discard | Button::DiscardMine => self.typed[i] = None,
                Button::Cancel | Button::Ok | Button::Lose => {}
            }
        }
        self.follow();
    }

    /// Notes that the text of the file `i` is this one now.
    fn edited(&mut self, i: usize, text: String) {
        let saved = text == self.base[i] || text == self.disk[i];
        self.typed[i] = (!saved).then_some(text);
        self.follow();
    }

    /// Without unsaved text, a file is what it is on disk.
    fn follow(&mut self) {
        for i in 0..3 {
            if self.typed[i].is_none() {
                self.base[i].clone_from(&self.disk[i]);
            }
        }
    }

    fn verify(&self) -> Result<(), Failure> {
        for (i, (name, _)) in FILES.iter().enumerate() {
            let disk = fs::read_to_string(self.root.join(name)).unwrap();
            check("disk", disk == self.disk[i], || {
                format!("{name} holds {disk:?}, not {:?}", self.disk[i])
            })?;
        }
        Ok(())
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Button {
    Save,
    Discard,
    Cancel,
    DiscardMine,
    Overwrite,
    Ok,
    /// Of the question whether to lose changes.
    Lose,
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
            Button::Lose => "Discard",
        }
    }

    fn press(self, rt: &mut Runtime<State>) -> Result<(), Failure> {
        let pressed = rt.try_click_by_role("button", self.label());
        pressed.map_err(|e| Failure::assert("button", e.to_string()))?;
        rt.frame(DT);
        Ok(())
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
        Ask::Discard(_) => (Vec::new(), vec![Button::Lose, Button::Cancel]),
        _ => (Vec::new(), vec![Button::Ok]),
    })
}

fn check(name: &str, ok: bool, what: impl FnOnce() -> String) -> Result<(), Failure> {
    if ok {
        Ok(())
    } else {
        Err(Failure::assert(name, what()))
    }
}

/// What of a window does not fit in it. Only what scrolls may go on past an edge.
fn cut_off(rt: &Runtime<State>) -> Vec<String> {
    let (w, h) = rt.viewport();
    let all = rt.elements();
    let scrolls = |e: &ElementInfo| {
        let mut at = e.parent;
        while let Some(parent) = at.and_then(|i| all.get(i)) {
            if parent.scroll_axes != [false; 2] || parent.virtual_extent {
                return true;
            }
            at = parent.parent;
        }
        false
    };
    let shows = |e: &&ElementInfo| {
        let [_, _, w, h] = e.rect;
        !e.exiting && !e.moving && e.opacity > 0.0 && w > 0.0 && h > 0.0
    };
    // Both as a corner and a size.
    let past = |[x, y, w, h]: [f32; 4], [l, t, over, down]: [f32; 4]| {
        x < l - 1.0 || y < t - 1.0 || x + w > l + over + 1.0 || y + h > t + down + 1.0
    };
    let mut found = Vec::new();
    for e in all.iter().filter(shows).filter(|e| !scrolls(e)) {
        if past(e.rect, [0.0, 0.0, w, h]) {
            found.push(format!("{} is at {:?} of {w} x {h}", e.path, e.rect));
        } else if matches!(e.role, "button" | "status") && past(e.rect, e.visible) {
            found.push(format!("{} at {:?} shows {:?}", e.path, e.rect, e.visible));
        }
    }
    // A word may be longer than any line has room for.
    let wide = rt.overflow_warnings().into_iter();
    let wide = wide.filter(|w| w.kind != OverflowKind::UnbreakableWord);
    found.extend(wide.map(|w| format!("{} is {} too wide", w.path, w.overflow_pt)));
    found
}

fn verify_fits(rt: &Runtime<State>) -> Result<(), Failure> {
    let cut = cut_off(rt);
    check("fits", cut.is_empty(), || cut.join("\n"))
}

/// Checks what has to be true of the tabs of every window.
fn verify_tabs(s: &State) -> Result<(), Failure> {
    for path in s.edits.unsaved() {
        check("unsaved-has-tab", s.has(path), || {
            format!("{path} has unsaved text and no tab")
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
