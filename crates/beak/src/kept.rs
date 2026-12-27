//! What is kept of each window while it is open, unsaved text included, so that quitting or a
//! crash loses nothing: the next start brings the windows back.
//!
//! Every run of the app keeps its windows in a folder of its own, which it holds locked. A folder
//! that nobody holds is of a run that ended, and the next one takes its windows over.
use std::cell::Cell;
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{LazyLock, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rune::{Tx, WindowPlacement};
use rune_kit::diff::DiffMode;
use serde::{Deserialize, Serialize};

use crate::buffers::{As, Buffer, Buffers, floor, next_id};
use crate::diff_tabs::View;
use crate::files::is_untitled;
use crate::review::Writing;
use crate::windows::Place;
use crate::{Screen, State, start};

/// How long after something happened the window is kept as it is then.
const AFTER: Duration = Duration::from_millis(700);

/// A window as it was.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Kept {
    /// Empty when no folder was open.
    pub root: PathBuf,
    /// What the window is called from one run to the next, and the one it belongs to if it is small.
    id: u64,
    owner: Option<u64>,
    /// When the window was used last, in milliseconds since 1970.
    used: u64,
    frame: Option<Frame>,
    screen: String,
    sidebar: Option<(f32, bool)>,
    unified: bool,
    pages: bool,
    blame: bool,
    outline: bool,
    /// The commit message being written.
    message: String,
    note: Option<Writing>,
    tabs: Vec<Tab>,
    active: usize,
    /// The other side of a split editor.
    beside: Option<Side>,
    drafts: Vec<Draft>,
    /// Other worktrees that the window showed before, as they were left.
    pub aside: Vec<Kept>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Side {
    tabs: Vec<Tab>,
    active: usize,
    /// Whether this is the right one.
    right: bool,
    /// The part of the width that the left one takes.
    share: f32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Tab {
    path: String,
    source: bool,
    preview: bool,
    caret: usize,
    /// How far the source is scrolled, and the page.
    scroll: [f32; 2],
    page_scroll: f32,
}

/// Text that was not saved, and what the file held on disk.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Draft {
    path: String,
    disk: String,
    text: String,
}

impl Draft {
    fn of((path, disk, text): (&str, &str, &str)) -> Draft {
        Draft {
            path: path.to_owned(),
            disk: disk.to_owned(),
            text: text.to_owned(),
        }
    }
}

/// Where a window stood, in physical pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Frame {
    position: (i32, i32),
    content_position: (i32, i32),
    content_size: (u32, u32),
    scale: f64,
    maximized: bool,
    full_screen: bool,
    display: Option<((i32, i32), (u32, u32))>,
}

impl Kept {
    /// Whether there is nothing to bring back.
    fn is_empty(&self) -> bool {
        self.root.as_os_str().is_empty() && self.tabs.is_empty() && self.drafts.is_empty()
    }

    pub fn folder(&self) -> Option<PathBuf> {
        (!self.root.as_os_str().is_empty()).then(|| self.root.clone())
    }

    pub fn is_small(&self) -> bool {
        self.owner.is_some()
    }

    pub fn place(&self) -> Place {
        Place {
            id: self.id,
            owner: self.owner,
        }
    }

    pub fn placement(&self) -> Option<WindowPlacement> {
        let f = self.frame.filter(|f| f.content_size.0 > 0)?;
        Some(WindowPlacement {
            position: f.position,
            content_position: f.content_position,
            content_size: f.content_size,
            scale: f.scale,
            maximized: f.maximized,
            full_screen: f.full_screen,
            display: f.display,
            ..WindowPlacement::default()
        })
    }
}

/// A window of a run that ended.
pub struct Found {
    pub kept: Kept,
    file: PathBuf,
}

/// The folder of this run, and the lock on it.
static OWN: OnceLock<(PathBuf, File)> = OnceLock::new();

fn own(key: &str) -> Option<PathBuf> {
    OWN.get().map(|(dir, _)| dir.join(format!("{key}.json")))
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as u64)
}

/// Starts keeping windows, and returns those of runs that ended, the one used last at the end.
pub fn begin() -> Vec<Found> {
    let Some(all) = start::state_dir().map(|d| d.join("windows")) else {
        return Vec::new();
    };
    // Without this, windows are not kept, and quitting asks about unsaved text.
    begin_in(&all).map_or_else(
        |_| Vec::new(),
        |(dir, lock, found)| {
            let _ = OWN.set((dir, lock));
            found
        },
    )
}

/// Makes the folder `dir`, for nobody but the user to read.
pub fn private(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn lock_file(dir: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(false);
    options.open(dir.join("lock"))
}

fn begin_in(all: &Path) -> io::Result<(PathBuf, File, Vec<Found>)> {
    private(all)?;
    // One at a time, so that nobody takes a folder for abandoned that is being made.
    let turn = lock_file(all)?;
    turn.lock()?;
    let mut found = Vec::new();
    for dir in fs::read_dir(all)?.flatten().map(|e| e.path()) {
        if !dir.is_dir() {
            continue;
        }
        let lock = lock_file(&dir)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(e)) => return Err(e),
        }
        let before = found.len();
        let mut others = 0;
        for file in fs::read_dir(&dir)?.flatten().map(|e| e.path()) {
            if file.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let text = fs::read_to_string(&file).ok();
            match text.and_then(|t| serde_json::from_str(&t).ok()) {
                Some(kept) => found.push(Found { kept, file }),
                // Perhaps of a later version: that one may still want it.
                None => others += 1,
            }
        }
        if found.len() == before && others == 0 {
            let _ = fs::remove_dir_all(&dir);
        }
    }
    found.sort_by_key(|f| f.kept.used);
    let dir = all.join(format!("{}-{}", now(), std::process::id()));
    private(&dir)?;
    let lock = lock_file(&dir)?;
    lock.lock()?;
    Ok((dir, lock, found))
}

impl Found {
    /// Makes this the window `key` of this run.
    pub fn claim(self, key: &str) -> Kept {
        if let Some(own) = own(key) {
            // If it can't be moved, the window is written anew, and comes back twice next time.
            let _ = fs::rename(&self.file, own);
        }
        self.kept
    }

    /// Whether it can be brought back: there is unsaved text, or its folder or files are there.
    pub fn is_useful(&self) -> bool {
        let k = &self.kept;
        let there = |p: &Path| !p.as_os_str().is_empty() && p.exists();
        !k.drafts.is_empty()
            || there(&k.root)
            || k.tabs.iter().any(|t| there(&k.root.join(&t.path)))
    }

    pub fn forget(self) {
        let _ = fs::remove_file(self.file);
    }
}

/// Puts the small windows after the ones that they belong to. Without that one, they are no longer
/// small.
pub fn sort(found: &mut [Found]) {
    let full = |f: &&Found| !f.kept.is_small();
    let full: Vec<u64> = found.iter().filter(full).map(|f| f.kept.id).collect();
    for f in &mut *found {
        f.kept.owner = f.kept.owner.filter(|id| full.contains(id));
    }
    found.sort_by_key(|f| f.kept.is_small());
}

enum Job {
    Write(PathBuf, Box<Kept>, Sender<bool>),
    Remove(PathBuf),
    /// Says when everything before it is done.
    Reached(Sender<bool>),
}

/// Writes one thing after the other, away from the window.
static WRITER: LazyLock<Sender<Job>> = LazyLock::new(|| {
    let (jobs, todo) = channel();
    thread::spawn(move || {
        for job in todo {
            match job {
                Job::Write(file, kept, done) => {
                    // Nobody may wait for it.
                    let _ = done.send(write(&file, &kept).is_ok());
                }
                Job::Remove(file) => {
                    let _ = fs::remove_file(file);
                }
                Job::Reached(done) => {
                    let _ = done.send(true);
                }
            }
        }
    });
    jobs
});

fn write(file: &Path, kept: &Kept) -> io::Result<()> {
    let new = file.with_extension("new");
    let mut out = File::create(&new)?;
    out.write_all(&serde_json::to_vec(kept)?)?;
    out.sync_all()?;
    fs::rename(new, file)
}

#[derive(Default)]
pub struct Keeper {
    /// As it was kept last.
    last: Kept,
    /// Since when the window is to be looked at again.
    since: Cell<Option<Instant>>,
    used: u64,
    frame: Option<Frame>,
    /// The tabs came back, but not yet to where they were scrolled.
    returned: bool,
    closed: bool,
}

impl State {
    /// Another window with the same files open, a little below this one.
    pub fn duplicate(&self) {
        let mut kept = self.as_kept();
        (kept.id, kept.used) = (0, now());
        (kept.drafts, kept.message, kept.note) = (Vec::new(), String::new(), None);
        let beside = kept.beside.iter_mut().map(|b| &mut b.tabs);
        for tabs in std::iter::once(&mut kept.tabs).chain(beside) {
            tabs.retain(|t| !is_untitled(&t.path));
        }
        if let Some(f) = &mut kept.frame {
            let by = (f.scale * 30.0) as i32;
            for (x, y) in [&mut f.position, &mut f.content_position] {
                (*x, *y) = (*x + by, *y + by);
            }
            (f.maximized, f.full_screen) = (false, false);
        }
        crate::open_as(kept.folder(), |_| Some(kept));
    }

    /// A small window with nothing but the open file `b`, at this point of the screen if given.
    pub fn window_of(&self, b: &Buffer, at: Option<(i32, i32)>) -> Kept {
        let frame = self.keeper.frame.map(|f| {
            let (mut dx, mut dy) = (f.scale as i32 * 30, f.scale as i32 * 30);
            if let Some((x, y)) = at {
                // The tab is a little right of the corner, below the title.
                dx = x - f.position.0 - (f.scale * 110.0) as i32;
                dy = y - f.position.1 - (f.scale * 58.0) as i32;
            }
            let most = |points: f64| (f.scale * points) as u32;
            Frame {
                position: (f.position.0 + dx, f.position.1 + dy),
                content_position: (f.content_position.0 + dx, f.content_position.1 + dy),
                content_size: (
                    f.content_size.0.min(most(1000.0)),
                    f.content_size.1.min(most(800.0)),
                ),
                maximized: false,
                full_screen: false,
                display: None,
                ..f
            }
        });
        let drafts = self.edits.drafts().filter(|(path, ..)| *path == b.path);
        Kept {
            root: self.edits.root.clone(),
            owner: Some(self.place.family()),
            used: now(),
            frame,
            sidebar: Some((self.sidebar.width(), false)),
            // It was moved here to stay.
            tabs: vec![Tab {
                preview: false,
                ..Tab::of(b)
            }],
            drafts: drafts.map(Draft::of).collect(),
            ..Kept::default()
        }
    }

    /// Sees to it that the window is kept as it is a little from now.
    pub fn keep_soon(&self) {
        if self.keeper.since.get().is_none()
            && OWN.get().is_some()
            && let Some(waker) = self.waker.clone()
        {
            self.keeper.since.set(Some(Instant::now()));
            thread::spawn(move || {
                thread::sleep(AFTER);
                waker();
            });
        }
    }

    /// Scrolls the open file to where it was, as soon as that is possible.
    pub fn scroll_back(&mut self) {
        self.keeper.returned = true;
    }

    pub fn moved(&mut self, p: WindowPlacement) {
        if p.minimized {
            return;
        }
        self.keeper.frame = Some(Frame {
            position: p.position,
            content_position: p.content_position,
            content_size: p.content_size,
            scale: p.scale,
            maximized: p.maximized,
            full_screen: p.full_screen,
            display: p.display,
        });
        self.keep_soon();
    }

    /// Notes that this window is the one in use.
    pub fn used(&mut self) {
        self.keeper.used = now();
        self.keep_soon();
    }

    /// Keeps the window if it is time to.
    pub fn poll_keeper(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.keeper.returned) {
            self.buffers.restore_scroll(tx);
        }
        if self
            .keeper
            .since
            .get()
            .is_some_and(|t| t.elapsed() >= AFTER)
        {
            self.keeper.since.set(None);
            // It is tried again when something else happens.
            let _ = self.keep(false);
        }
    }

    /// Keeps the window as it is now. Says whether that is certain, if `wait`ed for.
    pub fn keep(&mut self, wait: bool) -> bool {
        let Some(file) = own(&self.key).filter(|_| !self.keeper.closed) else {
            return false;
        };
        let kept = self.as_kept();
        if kept == self.keeper.last && !wait {
            return true;
        }
        let (done, written) = channel();
        let sent = if kept.is_empty() {
            WRITER
                .send(Job::Remove(file))
                .and_then(|()| WRITER.send(Job::Reached(done)))
        } else {
            WRITER.send(Job::Write(file, Box::new(kept.clone()), done))
        };
        self.keeper.last = kept;
        sent.is_ok() && (!wait || written.recv() == Ok(true))
    }

    /// Forgets the window, which the user closed.
    pub fn keep_no_more(&mut self) {
        self.keeper.closed = true;
        if let Some(file) = own(&self.key) {
            let _ = WRITER.send(Job::Remove(file));
            // The app may end with its last window.
            let (done, wait) = channel();
            let _ = WRITER.send(Job::Reached(done));
            let _ = wait.recv();
        }
    }

    pub fn as_kept(&self) -> Kept {
        let (tabs, active) = tabs_of(&self.buffers);
        let beside = self.beside.as_ref().map(|p| {
            let (tabs, active) = tabs_of(p);
            Side {
                tabs,
                active,
                right: !self.right,
                share: self.share,
            }
        });
        Kept {
            root: self.edits.root.clone(),
            id: self.place.id,
            owner: self.place.owner,
            used: self.keeper.used,
            frame: self.keeper.frame,
            screen: match self.screen {
                Screen::Files => "files",
                Screen::Search => "search",
                Screen::Changes => "changes",
            }
            .to_owned(),
            sidebar: Some((self.sidebar.width(), self.sidebar.is_open())),
            unified: self.diff.mode() == DiffMode::Unified,
            pages: self.pages.on,
            blame: self.blame.on,
            outline: self.outline,
            message: self.source.typed().to_owned(),
            note: self.review.writing(),
            active,
            tabs,
            beside: beside.filter(|b| !b.tabs.is_empty()),
            drafts: self.edits.drafts().map(Draft::of).collect(),
            aside: self.aside.clone(),
        }
    }

    /// Makes the window as it was, on the folder that is open.
    pub fn bring_back(&mut self, mut kept: Kept) {
        if !kept.root.as_os_str().is_empty() && !self.edits.has_folder() {
            // The folder is gone: what was in it goes by its whole path.
            let whole = |path: &mut String| {
                *path = kept.root.join(&*path).to_string_lossy().into_owned();
            };
            let beside = kept.beside.iter_mut().flat_map(|b| &mut b.tabs);
            let tabs = kept.tabs.iter_mut().chain(beside);
            tabs.for_each(|t| whole(&mut t.path));
            kept.drafts.iter_mut().for_each(|d| whole(&mut d.path));
            self.error = None;
            self.loading = false;
            self.start_page.focus();
        }
        self.aside = kept.aside;
        self.place.owner = kept.owner;
        if kept.id != 0 {
            self.place.id = kept.id;
        }
        self.keeper.used = kept.used;
        self.keeper.frame = kept.frame;
        self.screen = match kept.screen.as_str() {
            "search" => Screen::Search,
            "changes" => Screen::Changes,
            _ => Screen::Files,
        };
        if let Some((width, open)) = kept.sidebar {
            self.sidebar.set_width(width);
            self.sidebar.set_open(open);
        }
        if kept.unified {
            self.diff.set_mode(DiffMode::Unified);
        }
        self.pages.on = kept.pages;
        self.blame.on = kept.blame;
        self.outline = kept.outline;
        self.source.message = rune::TextEdit::new(kept.message);
        self.review.go_on(kept.note);
        for d in &kept.drafts {
            let real = !is_untitled(&d.path);
            let disk = real.then(|| repo::read(&self.edits.root.join(&d.path)).ok());
            // What the file was, not is: saving asks if something else has changed it since.
            self.edits.opened(&d.path, &d.disk);
            if disk.flatten().is_none_or(|(now, _)| now != d.text) {
                self.edits.changed(&d.path, d.text.clone());
            }
            let beside = kept.beside.iter().flat_map(|b| &b.tabs);
            if !kept.tabs.iter().chain(beside).any(|t| t.path == d.path) && !self.edits.has_folder()
            {
                kept.tabs.push(Tab {
                    path: d.path.clone(),
                    ..Tab::default()
                });
            }
        }
        (self.buffers.open, self.buffers.active) = self.open_again(kept.tabs, kept.active);
        if let Some(side) = kept.beside {
            let (open, active) = self.open_again(side.tabs, side.active);
            self.beside = Some(Buffers {
                id: next_id(),
                open,
                active,
                ..Buffers::default()
            });
            self.right = !side.right;
            self.share = side.share;
            self.settle();
        }
        self.buffers.focus();
        // The diff is to show the unsaved text too.
        self.stale = true;
        self.keeper.returned = true;
    }

    /// The files as they were, of those still there, and which one shows.
    fn open_again(&mut self, tabs: Vec<Tab>, active: usize) -> (Vec<Buffer>, usize) {
        let current = tabs.get(active).map(|t| t.path.clone());
        let open: Vec<_> = tabs.into_iter().filter_map(|t| self.again(t)).collect();
        let active = open.iter().position(|b| Some(&b.path) == current.as_ref());
        (open, active.unwrap_or(0))
    }

    fn again(&mut self, tab: Tab) -> Option<Buffer> {
        if let Some(view) = View::from_key(&tab.path) {
            let mut b = Buffer::of_diff(view);
            b.preview = tab.preview;
            b.scroll.set(tab.scroll[1]);
            b.placed = true;
            return self.edits.git.then_some(b);
        }
        let mut locked = None;
        if !self.edits.is_unsaved(&tab.path) {
            let (disk, why) = crate::buffers::read(&self.edits.root, &tab.path).ok()?;
            self.edits.opened(&tab.path, &disk);
            locked = why;
        }
        let text = self.edits.text(&tab.path)?;
        let mut b = Buffer::new(&tab.path, text, locked, tab.preview);
        if tab.source {
            b.shown = As::Source;
        }
        b.edit.set_caret(floor(&b.edit.text, tab.caret));
        b.scroll.set(tab.scroll[1]);
        b.live_scroll.set(tab.page_scroll);
        Some(b)
    }
}

impl Kept {
    /// This window on the worktree at `root`: with the tabs and texts that were `there`, or for the
    /// first time with the same files as here.
    pub fn for_worktree(&self, root: &Path, there: Option<Kept>) -> Kept {
        let there = there.unwrap_or_else(|| {
            // Other changes were made there, and a file by its whole path is still that one.
            let same = |t: &&Tab| View::from_key(&t.path).is_none_or(|v| v.file.is_none());
            let tabs = |all: &[Tab]| all.iter().filter(same).cloned().collect::<Vec<_>>();
            let active = |all: &[Tab], at: usize| all.iter().take(at).filter(same).count();
            Kept {
                active: active(&self.tabs, self.active),
                tabs: tabs(&self.tabs),
                beside: self.beside.as_ref().map(|b| Side {
                    active: active(&b.tabs, b.active),
                    tabs: tabs(&b.tabs),
                    ..b.clone()
                }),
                ..Kept::default()
            }
        });
        Kept {
            root: root.to_owned(),
            // Small windows with files from here stay with those.
            id: 0,
            owner: None,
            message: there.message,
            note: there.note,
            tabs: there.tabs,
            active: there.active,
            beside: there.beside,
            drafts: Vec::new(),
            aside: Vec::new(),
            ..self.clone()
        }
    }
}

/// The tabs of `p` that are worth keeping, and which one shows.
fn tabs_of(p: &Buffers) -> (Vec<Tab>, usize) {
    let empty = |b: &&Buffer| is_untitled(&b.path) && b.edit.text.is_empty();
    // What a commit changed would have to be read again.
    let past = |b: &&Buffer| b.diff.as_ref().is_some_and(|v| v.commit.is_some());
    let tabs = p.open.iter().filter(|b| !empty(b) && !past(b));
    let tabs: Vec<_> = tabs.map(Tab::of).collect();
    let current = p.current().map(|b| &b.path);
    let active = tabs.iter().position(|t| Some(&t.path) == current);
    (tabs, active.unwrap_or(0))
}

impl Tab {
    fn of(b: &Buffer) -> Tab {
        Tab {
            path: b.path.clone(),
            source: b.shown == As::Source,
            preview: b.preview,
            caret: b.edit.focus,
            scroll: [0.0, b.scroll.get()],
            page_scroll: b.live_scroll.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_over_windows_of_runs_that_ended() {
        let all = std::env::temp_dir().join(format!("beak-kept-{}", std::process::id()));
        let _ = fs::remove_dir_all(&all);
        let kept = |root: &str, used| Kept {
            root: root.into(),
            used,
            ..Kept::default()
        };
        let (first, lock, found) = begin_in(&all).unwrap();
        assert!(found.is_empty());
        write(&first.join("main.json"), &kept("/b", 2)).unwrap();
        write(&first.join("window-1.json"), &kept("/a", 1)).unwrap();
        fs::write(first.join("window-2.json"), "of a later version").unwrap();

        // While that run goes on, its windows are its own.
        let (_, second, found) = begin_in(&all).unwrap();
        assert!(found.is_empty());
        drop((lock, second));

        // A test that starts a program meanwhile may hold on to the lock for a moment.
        let found = loop {
            let (_, _, found) = begin_in(&all).unwrap();
            if !found.is_empty() {
                break found;
            }
            thread::sleep(Duration::from_millis(5));
        };
        let roots: Vec<_> = found
            .iter()
            .map(|f| f.kept.root.to_str().unwrap())
            .collect();
        assert_eq!(roots, ["/a", "/b"]);
        found.into_iter().for_each(Found::forget);
        assert!(first.join("window-2.json").exists());
        fs::remove_dir_all(all).unwrap();
    }

    #[test]
    fn reads_what_an_earlier_version_kept() {
        let kept: Kept = serde_json::from_str(r#"{"root":"/a","tabs":[{"path":"b"}]}"#).unwrap();
        assert_eq!(kept.tabs[0].path, "b");
        assert!(!kept.is_empty() && kept.placement().is_none());
    }
}
