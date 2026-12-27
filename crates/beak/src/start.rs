//! The page of a window without a folder: the folders that were open before, and those pinned.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::{env, fs, io};

use nucleo_matcher::{Config, Matcher};
use repo::Glance;
use rune::{
    Cursor, El, Icon, Key, KeyEvent, Mods, ScrollSpec, TextEdit, Tx, Waker, col, icon, row, text,
};
use rune_kit::{Button, ButtonVariant, Kit, TextInput};

use crate::palette::{marked, rank};
use crate::theme::{ADDED, BG, MODIFIED, MUTED, PANEL, RENAMED, SEPARATOR, TEXT, hex, strong};
use crate::{State, icons};

/// How many folders are kept, besides those pinned.
const KEPT: usize = 50;
/// How many of those show before anything is typed.
const SHOWN: usize = 8;
const ROW_H: f32 = 44.0;
const WIDTH: f32 = 640.0;

/// The folders kept from one run to the next.
#[derive(Clone, Debug, Default, PartialEq)]
struct Folders {
    pinned: Vec<PathBuf>,
    /// The last one first. Those pinned are in it too, for when they no longer are.
    recent: Vec<PathBuf>,
}

impl Folders {
    fn parse(text: &str) -> Folders {
        let mut all = Folders::default();
        for line in text.lines() {
            match line.split_once('\t') {
                Some(("pinned", path)) => all.pinned.push(path.into()),
                Some(("recent", path)) => all.recent.push(path.into()),
                _ => {}
            }
        }
        all
    }

    fn print(&self) -> String {
        let lines = |kind: &'static str, paths: &[PathBuf]| {
            let paths = paths.iter().filter_map(|p| p.to_str());
            let paths = paths.filter(|p| !p.contains('\n'));
            paths.map(|p| format!("{kind}\t{p}\n")).collect::<String>()
        };
        lines("pinned", &self.pinned) + &lines("recent", &self.recent)
    }

    fn opened(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(KEPT);
    }

    fn pin(&mut self, path: &Path, on: bool) {
        self.pinned.retain(|p| p != path);
        if on {
            self.pinned.push(path.to_owned());
        }
    }

    fn forget(&mut self, path: &Path) {
        self.pin(path, false);
        self.recent.retain(|p| p != path);
    }
}

/// Where Beak keeps things. A build for testing keeps nothing unless told where.
pub fn state_dir() -> Option<PathBuf> {
    let told = env::var_os("BEAK_STATE").map(PathBuf::from);
    let usual = || {
        let home = PathBuf::from(env::var_os("HOME")?);
        Some(if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Beak")
        } else {
            home.join(".local/state/beak")
        })
    };
    let testing = cfg!(any(test, feature = "tooling"));
    told.or_else(|| if testing { None } else { usual() })
}

fn file() -> Option<PathBuf> {
    Some(state_dir()?.join("folders"))
}

fn read() -> Folders {
    let text = file().and_then(|f| fs::read_to_string(f).ok());
    Folders::parse(&text.unwrap_or_default())
}

/// Changes the folders kept, as they are now: another window may have changed them.
fn change(how: impl FnOnce(&mut Folders)) -> io::Result<Folders> {
    let Some(file) = file() else {
        return Ok(Folders::default());
    };
    let mut all = match fs::read_to_string(&file) {
        Ok(text) => Folders::parse(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Folders::default(),
        // Rather than write over what can't be read.
        Err(e) => return Err(e),
    };
    how(&mut all);
    fs::create_dir_all(file.parent().expect("in a folder"))?;
    let new = file.with_extension("new");
    fs::write(&new, all.print())?;
    fs::rename(new, file)?;
    Ok(all)
}

/// Remembers that `folder` was open.
pub fn opened(folder: &Path) {
    // It is not worth a question if this fails.
    let _ = change(|all| all.opened(folder));
}

enum News {
    /// How a folder is, if it is still there.
    Seen(PathBuf, Option<Glance>),
    /// Repositories beside those that are kept.
    Nearby(Vec<PathBuf>),
}

#[derive(Default)]
pub struct Start {
    field: TextEdit,
    folders: Folders,
    nearby: Vec<PathBuf>,
    seen: HashMap<PathBuf, Option<Glance>>,
    news: Option<Receiver<News>>,
    at: usize,
    /// Whether it was on show when last looked.
    shows: bool,
}

/// A folder in the list.
struct Line {
    path: PathBuf,
    /// The bytes of its shown path that were typed.
    marks: Vec<usize>,
    group: &'static str,
}

pub fn home() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from)
}

/// `path` with `~` for the home folder.
pub fn short(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The folder that was typed as a path, if there is one.
fn typed_folder(typed: &str, home: Option<&Path>) -> Option<PathBuf> {
    let typed = typed.trim();
    let path = match typed.strip_prefix('~') {
        Some("") => home?.to_owned(),
        Some(rest) => home?.join(rest.strip_prefix('/')?),
        None => PathBuf::from(typed),
    };
    (path.is_absolute() && path.is_dir()).then(|| path.components().collect())
}

/// The repositories in the folders that hold `known`, without those in it.
fn beside(known: &[PathBuf], home: Option<&Path>) -> Vec<PathBuf> {
    let mut parents: Vec<&Path> = known.iter().filter_map(|p| p.parent()).collect();
    parents.sort_unstable();
    parents.dedup();
    // macOS asks before an app looks in some folders at home, and nobody chose to look there.
    parents.retain(|p| p.parent().is_some() && Some(*p) != home);
    let inside = parents.into_iter().filter_map(|p| fs::read_dir(p).ok());
    let paths = inside.flat_map(|dir| dir.flatten().map(|e| e.path()));
    let mut found: Vec<_> = paths
        .filter(|p| !known.contains(p) && p.join(".git").exists())
        .collect();
    found.sort_unstable();
    found
}

/// Looks at `folders` a few at a time, and then for others beside them.
fn look(folders: Vec<PathBuf>, to: &Sender<News>, wake: &(dyn Fn() + Sync)) {
    let next = Mutex::new(folders.iter());
    let work = || {
        loop {
            let Some(path) = next.lock().expect("no panic").next() else {
                return;
            };
            let seen = path
                .is_dir()
                .then(|| repo::glance(path).unwrap_or_default());
            if to.send(News::Seen(path.clone(), seen)).is_err() {
                return;
            }
            wake();
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(work);
        }
    });
    let _ = to.send(News::Nearby(beside(&folders, home().as_deref())));
    wake();
}

impl Start {
    /// Reads the folders again, and how each of them is.
    pub fn refresh(&mut self, waker: Waker) {
        self.folders = read();
        let mut all = self.folders.pinned.clone();
        let recent = self.folders.recent.iter();
        all.extend(recent.filter(|p| !self.folders.pinned.contains(p)).cloned());
        let (to, news) = channel();
        self.news = Some(news);
        std::thread::spawn(move || look(all, &to, &move || waker()));
    }

    /// Whether there was news.
    pub fn poll(&mut self) -> bool {
        let news = self.news.iter().flat_map(Receiver::try_iter);
        let news: Vec<_> = news.collect();
        let any = !news.is_empty();
        for news in news {
            match news {
                News::Seen(path, seen) => {
                    self.seen.insert(path, seen);
                }
                News::Nearby(paths) => self.nearby = paths,
            }
        }
        any
    }

    pub fn focus(&mut self) {
        self.field.focused = true;
    }

    fn lines(&self) -> Vec<Line> {
        let Folders { pinned, recent } = &self.folders;
        let recent: Vec<_> = recent.iter().filter(|p| !pinned.contains(p)).collect();
        let line = |path: &PathBuf, group| Line {
            path: path.clone(),
            marks: Vec::new(),
            group,
        };
        let typed = self.field.text.trim();
        if typed.is_empty() {
            let pinned = pinned.iter().map(|p| line(p, "Pinned"));
            let recent = recent.into_iter().take(SHOWN).map(|p| line(p, "Recent"));
            return pinned.chain(recent).collect();
        }
        let home = home();
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut matching = |paths: Vec<&PathBuf>, group| {
            let shown: Vec<_> = paths.iter().map(|p| short(p, home.as_deref())).collect();
            let found = rank(&shown, typed, &mut matcher).into_iter();
            let found = found.filter_map(|m| {
                let i = shown.iter().position(|s| *s == m.path)?;
                // Letters from here and there on the way to a folder say little.
                let name = m.path.rfind('/').map_or(0, |i| i + 1);
                if !typed.contains('/') && m.marks.iter().any(|at| *at < name) {
                    return None;
                }
                Some(Line {
                    path: paths[i].clone(),
                    marks: m.marks,
                    group,
                })
            });
            found.collect::<Vec<_>>()
        };
        let known = matching(pinned.iter().chain(recent).collect(), "Opened before");
        let nearby = matching(self.nearby.iter().collect(), "Nearby");
        let mut lines: Vec<_> = known.into_iter().chain(nearby).collect();
        if let Some(path) = typed_folder(typed, home.as_deref())
            && !lines.iter().any(|l| l.path == path)
        {
            lines.insert(0, line(&path, "Folder"));
        }
        lines
    }
}

impl State {
    /// Whether there is nothing in this window yet.
    pub fn is_blank(&self) -> bool {
        !self.edits.has_folder() && self.buffers.open.is_empty() && self.error.is_none()
    }

    /// Gets the page ready when it comes on show.
    pub fn poll_start(&mut self) {
        let shows = self.is_blank();
        if shows && !self.start_page.shows {
            self.start_page.focus();
            self.refresh_start();
        }
        self.start_page.shows = shows;
    }

    pub fn refresh_start(&mut self) {
        if let Some(waker) = self.waker.clone().filter(|_| self.is_blank()) {
            self.start_page.refresh(waker);
        }
    }

    fn open_line(&mut self, path: PathBuf, apart: bool, tx: &mut Tx) {
        if !path.is_dir() {
            let message = format!("{} is no longer there.", path.display());
            self.edits.ask = Some(crate::edit::Ask::Notice("Can\u{2019}t open", message));
        } else if apart {
            crate::open_window(Some(path));
        } else {
            self.open_from_outside(&[path], tx);
        }
    }

    fn change_folders(&mut self, how: impl FnOnce(&mut Folders)) {
        // The button that was pressed took the keys.
        self.start_page.focus();
        match change(how) {
            Ok(all) => self.start_page.folders = all,
            Err(e) => {
                let message = format!("The list of folders can\u{2019}t be kept: {e}.");
                self.edits.ask = Some(crate::edit::Ask::Notice("Couldn\u{2019}t save", message));
            }
        }
    }

    fn start_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let lines = self.start_page.lines();
        let (at, count) = (self.start_page.at, lines.len());
        let plain = ev.mods == Mods::default();
        let next = match ev.key {
            Key::Enter => {
                if let Some(line) = lines.into_iter().nth(at) {
                    self.open_line(line.path, ev.mods.cmd, tx);
                }
                return true;
            }
            Key::Escape if !self.start_page.field.text.is_empty() => {
                self.start_page.field = TextEdit::new("");
                self.start_page.field.focused = true;
                self.start_page.at = 0;
                return true;
            }
            Key::Down if plain && count > 0 => (at + 1) % count,
            Key::Up if plain && count > 0 => (at + count - 1) % count,
            _ => return false,
        };
        self.start_page.at = next;
        tx.scroll_into_view_in("folders", key(&lines[next].path));
        true
    }
}

fn key(path: &Path) -> String {
    // A slash would part it.
    format!("folder {}", path.display()).replace('/', "\u{2215}")
}

/// A button at the end of a line, which shows while the pointer is on the line unless `stays`.
fn action(
    label: String,
    glyph: &'static Icon,
    stays: bool,
    act: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let button = row()
        .key(label.clone())
        .w(24.0)
        .h(24.0)
        .center()
        .shrink_by(0.0)
        .radius(5.0)
        .role("button")
        .label(label)
        .cursor(Cursor::Pointer)
        .hover(hex(SEPARATOR))
        .on_press(act)
        .child(icon(glyph, 16.0).color(hex(if stays { TEXT } else { MUTED })));
    if stays {
        button
    } else {
        button.group_opacity(0.0, 1.0)
    }
}

/// How the folder is: its branch, what is to be pushed, and how much was changed.
fn glance(seen: Option<&Option<Glance>>, k: &Kit) -> El {
    let note = |s: String, color| text(s).font(k.ty.small).color(hex(color)).shrink_by(0.0);
    let line = row().gap(10.0).items_center().shrink_by(0.0);
    let Some(seen) = seen else {
        return line;
    };
    let Some(seen) = seen else {
        return line.child(note("Not found".to_owned(), RENAMED));
    };
    let changed = (seen.changes > 0).then(|| {
        let s = if seen.changes == 1 { "" } else { "s" };
        note(format!("{} change{s}", seen.changes), MODIFIED)
    });
    let ahead = (seen.ahead > 0).then(|| note(format!("\u{2191}{}", seen.ahead), ADDED));
    let branch = seen.branch.clone().map(|b| {
        text(b)
            .font(k.ty.small)
            .color(hex(MUTED))
            .truncate()
            .max_w(160.0)
    });
    line.children(changed).children(ahead).children(branch)
}

fn folder(s: &State, line: &Line, i: usize, k: &Kit) -> El {
    let start = &s.start_page;
    let on = i == start.at;
    let pinned = start.folders.pinned.contains(&line.path);
    let known = pinned || start.folders.recent.contains(&line.path);
    let shown = short(&line.path, home().as_deref());
    let split = shown.rfind('/').map_or(0, |i| i + 1);
    let name = marked(&shown, split..shown.len(), &line.marks, TEXT).font(strong(k));
    let parent = marked(&shown, 0..split.saturating_sub(1), &line.marks, MUTED).font(k.ty.small);
    let (path, again) = (line.path.clone(), line.path.clone());
    let pin = action(
        format!("{} {shown}", if pinned { "Unpin" } else { "Pin" }),
        if pinned { &icons::PINNED } else { &icons::PIN },
        pinned,
        move |s: &mut State, _: &mut Tx| s.change_folders(|all| all.pin(&path, !pinned)),
    );
    let forget = known.then(|| {
        action(
            format!("Remove {shown} from the list"),
            &icons::CLOSE,
            false,
            move |s: &mut State, _: &mut Tx| s.change_folders(|all| all.forget(&again)),
        )
    });
    let path = line.path.clone();
    let e = row()
        .key(key(&line.path))
        .w_full()
        .h(ROW_H)
        .shrink_by(0.0)
        .pl(12.0)
        .pr(8.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .hover_group()
        .role("option")
        .label(shown.clone())
        .a11y_selected(on)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State, tx: &mut Tx| s.open_line(path.clone(), false, tx))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(name)
                .child(parent.truncate_head()),
        )
        .child(glance(start.seen.get(&line.path), k))
        .child(row().shrink_by(0.0).children(forget).child(pin));
    if on {
        e.fill(hex("#19283c"))
    } else {
        e.hover(hex(PANEL))
    }
}

pub fn view(s: &State, k: &Kit) -> El {
    let start = &s.start_page;
    let note = |s: &'static str| text(s).font(k.ty.small).color(hex(MUTED));
    let field = TextInput::new(&start.field)
        .caret_blink(s.caret.blinks())
        .label("Find a folder")
        .placeholder("Find a folder, or type a path")
        .width(None)
        .height(40.0)
        .plain()
        .on_edit(|s: &mut State| &mut s.start_page.field)
        .on_change(|s: &mut State, tx: &mut Tx| {
            s.start_page.at = 0;
            tx.scroll_to_instant("folders", 0.0, 0.0);
        })
        .on_key_preview(|s: &mut State, ev, tx| s.start_key(ev, tx))
        .build(k);
    let field = row()
        .key("find")
        .w_full()
        .pl(12.0)
        .pr(4.0)
        .items_center()
        .radius(10.0)
        .fill(hex(PANEL))
        .border(1.0, hex(SEPARATOR))
        .child(icon(&icons::SEARCH, 16.0).color(hex(MUTED)))
        .child(col().grow(1.0).min_w(0.0).child(field));
    let mut list = col()
        .key("folders")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("listbox")
        .label("Folders");
    let lines = start.lines();
    let mut group = "";
    for (i, line) in lines.iter().enumerate() {
        if line.group != group {
            group = line.group;
            let top = if i == 0 { 0.0 } else { 14.0 };
            let heading = row().key(group).px(12.0).pt(top).pb(6.0);
            list = list.child(heading.shrink_by(0.0).child(note(group)));
        }
        list = list.child(folder(s, line, i, k));
    }
    if lines.is_empty() {
        let nothing = if start.field.text.trim().is_empty() {
            "The folders you open will be listed here."
        } else {
            "No folders match."
        };
        list = list.child(row().h(56.0).px(12.0).items_center().child(note(nothing)));
    }
    let buttons = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .shrink_by(0.0)
        .child(
            Button::new("Open\u{2026}")
                .variant(ButtonVariant::Submit)
                .on_press(|s: &mut State, tx: &mut Tx| s.choose_what_to_open(tx))
                .build(k),
        )
        .child(
            Button::new("New File")
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut State, tx: &mut Tx| s.new_tab(tx))
                .build(k),
        )
        .child(row().grow(1.0))
        .child(note("\u{21a9} opens, \u{2318}\u{21a9} in a new window"));
    col()
        .key("start")
        .w_full()
        .h_full()
        .fill(hex(BG))
        .items_center()
        .px(24.0)
        .pt(56.0)
        .pb(32.0)
        .child(
            col()
                .w_full()
                .max_w(WIDTH)
                .max_h_full()
                .min_h(0.0)
                .gap(16.0)
                .child(field)
                .child(list)
                .child(buttons),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(all: &[&str]) -> Vec<PathBuf> {
        all.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn keeps_folders() {
        let mut all = Folders::parse("recent\t/a\nrecent\t/b c\nother\t/x\njunk\npinned\t/d\n");
        assert_eq!(all.recent, paths(&["/a", "/b c"]));
        all.opened(Path::new("/b c"));
        all.pin(Path::new("/a"), true);
        assert_eq!(all.recent, paths(&["/b c", "/a"]));
        assert_eq!(all.pinned, paths(&["/d", "/a"]));
        assert_eq!(Folders::parse(&all.print()), all);
        all.pin(Path::new("/a"), false);
        assert_eq!(all.recent, paths(&["/b c", "/a"]));
        all.forget(Path::new("/a"));
        all.forget(Path::new("/d"));
        assert_eq!(all.print(), "recent\t/b c\n");
        for i in 0..KEPT + 5 {
            all.opened(Path::new(&format!("/{i}")));
        }
        assert_eq!(all.recent.len(), KEPT);
    }

    #[test]
    fn shortens_paths() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(short(Path::new("/home/me/a/b"), home), "~/a/b");
        assert_eq!(short(Path::new("/home/me"), home), "~");
        assert_eq!(short(Path::new("/home/meet"), home), "/home/meet");
    }

    #[test]
    fn lists_what_was_typed() {
        let mut start = Start {
            folders: Folders {
                pinned: paths(&["/x/beak"]),
                recent: paths(&["/x/beak", "/x/other"]),
            },
            nearby: paths(&["/x/bear"]),
            ..Start::default()
        };
        let lines = |start: &Start| {
            let lines = start.lines().into_iter();
            lines.map(|l| (l.group, l.path)).collect::<Vec<_>>()
        };
        let (beak, other) = (PathBuf::from("/x/beak"), PathBuf::from("/x/other"));
        assert_eq!(lines(&start), [("Pinned", beak.clone()), ("Recent", other)]);
        start.field = TextEdit::new("bea");
        let bear = PathBuf::from("/x/bear");
        assert_eq!(lines(&start), [("Opened before", beak), ("Nearby", bear)]);
        start.field = TextEdit::new("xb");
        assert_eq!(lines(&start), []);
        start.field = TextEdit::new("x/bear");
        assert_eq!(lines(&start).len(), 1);
        start.field = TextEdit::new("/");
        assert_eq!(lines(&start)[0], ("Folder", PathBuf::from("/")));
    }
}
