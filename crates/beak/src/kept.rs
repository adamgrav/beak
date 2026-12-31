//! What is kept of each window while it is open, unsaved text included, so that quitting or a
//! crash loses nothing: the next start brings the windows back.
//!
//! Every run of the app keeps its windows in a folder of its own, which it holds locked. A folder
//! that nobody holds is of a run that ended, and the next one takes its windows over.
use std::cell::Cell;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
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

mod journal;
pub(crate) use journal::{remove as remove_json, write as write_json};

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

impl Frame {
    // The distance between two saved positions can exceed i32 even
    // when both endpoints fit. Clamp only the final pixel coordinates.
    fn moved(self, dx: i64, dy: i64) -> Self {
        let shift = |v: i32, by: i64| {
            (i64::from(v) + by).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        };
        let point = |(x, y)| (shift(x, dx), shift(y, dy));
        Self {
            position: point(self.position),
            content_position: point(self.content_position),
            maximized: false,
            full_screen: false,
            ..self
        }
    }

    fn of_tab(self, at: Option<(i32, i32)>) -> Self {
        let by = i64::from(self.scale as i32) * 30;
        let (dx, dy) = if let Some((x, y)) = at {
            // The tab is a little right of the corner, below the title.
            (
                i64::from(x) - i64::from(self.position.0) - i64::from((self.scale * 110.0) as i32),
                i64::from(y) - i64::from(self.position.1) - i64::from((self.scale * 58.0) as i32),
            )
        } else {
            (by, by)
        };
        let most = |points: f64| (self.scale * points) as u32;
        Self {
            content_size: (
                self.content_size.0.min(most(1000.0)),
                self.content_size.1.min(most(800.0)),
            ),
            display: None,
            ..self.moved(dx, dy)
        }
    }
}

impl Kept {
    /// Whether there is nothing to bring back.
    fn is_empty(&self) -> bool {
        (self.root.as_os_str().is_empty() || self.is_small())
            && self.tabs.is_empty()
            && self.beside.as_ref().is_none_or(|s| s.tabs.is_empty())
            && self.drafts.is_empty()
            && self.aside.is_empty()
            && self.message.is_empty()
            && self.note.is_none()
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
        let f = self
            .frame
            .filter(|f| f.content_size.0 > 0 && f.content_size.1 > 0)?;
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

/// A folder for this run, which no other has.
fn fresh_dir(all: &Path) -> io::Result<PathBuf> {
    let base = format!("{}-{}", now(), std::process::id());
    for n in 0..64 {
        let dir = all.join(if n == 0 {
            base.clone()
        } else {
            format!("{base}-{n}")
        });
        match fs::create_dir(&dir) {
            Ok(()) => {
                private(&dir)?;
                return Ok(dir);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

fn begin_in(all: &Path) -> io::Result<(PathBuf, File, Vec<Found>)> {
    private(all)?;
    // One at a time, so that nobody takes a folder for abandoned while it is made or taken over.
    let turn = lock_file(all)?;
    turn.lock()?;
    let dirs = fs::read_dir(all)?;
    let dir = fresh_dir(all)?;
    let lock = lock_file(&dir)?;
    lock.lock()?;
    let mut found = Vec::new();
    for entry in dirs.flatten() {
        let old = entry.path();
        if old == dir || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(held) = lock_file(&old) else { continue };
        if held.try_lock().is_err() {
            continue;
        }
        if journal::recover(&old).is_err() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&old) else {
            continue;
        };
        let mut clear = true;
        for entry in entries {
            let Ok(entry) = entry else {
                clear = false;
                continue;
            };
            if entry.file_name() == "lock" {
                continue;
            }
            let file = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_file())
                || file.extension().is_none_or(|e| e != "json")
            {
                clear = false;
                continue;
            }
            let Some(kept) = fs::read_to_string(&file)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
            else {
                // A later version may still want it.
                clear = false;
                continue;
            };
            // The new folder is locked. No other launch can take the same window,
            // even if we haven't yet assigned its final window number.
            let to = dir.join(format!("taken-{}.json", found.len()));
            if fs::rename(&file, &to).is_ok() {
                found.push(Found { kept, file: to });
            } else {
                clear = false;
            }
        }
        if clear {
            let _ = fs::remove_file(old.join("lock"));
            let _ = fs::remove_dir(old);
        }
    }
    found.sort_by_key(|f| f.kept.used);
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
        fn useful(k: &Kept) -> bool {
            let there = |p: &Path| !p.as_os_str().is_empty() && p.exists();
            let beside = k.beside.iter().flat_map(|b| &b.tabs);
            !k.drafts.is_empty()
                || k.note.is_some()
                || !k.message.is_empty()
                || there(&k.root)
                || k.tabs
                    .iter()
                    .chain(beside)
                    .any(|t| !t.path.is_empty() && there(&k.root.join(&t.path)))
                || k.aside.iter().any(useful)
        }
        useful(&self.kept)
    }

    pub fn forget(self) {
        let _ = fs::remove_file(self.file);
    }
}

/// Puts the small windows after the ones that they belong to. Without that one, they are no longer
/// small.
pub fn sort(found: &mut [Found]) {
    let full = |f: &&Found| !f.kept.is_small();
    let full: Vec<_> = found
        .iter()
        .filter(full)
        .map(|f| (f.kept.id, f.kept.root.clone()))
        .collect();
    for f in &mut *found {
        f.kept.owner = f
            .kept
            .owner
            .filter(|id| *id != 0 && full.iter().any(|(i, root)| i == id && *root == f.kept.root));
    }
    found.sort_by_key(|f| f.kept.is_small());
}

type Timers = Mutex<Vec<(String, Box<Kept>)>>;

enum Job {
    Timers(Arc<Timers>),
    Wait(String, Box<Kept>, Sender<bool>),
    Together([(String, Box<Kept>); 2]),
}

/// Timer saves share a slot per window until the writer takes the batch.
/// The sender holds no snapshots of its own. Never wait for IO under a lock.
struct Writer {
    send: Sender<Job>,
    pending: Mutex<Weak<Timers>>,
}

impl Writer {
    fn new(send: Sender<Job>) -> Self {
        Self {
            send,
            pending: Mutex::default(),
        }
    }

    fn timer(&self, key: String, window: Box<Kept>) -> bool {
        let mut pending = self.pending.lock().unwrap();
        if let Some(batch) = pending.upgrade() {
            let mut items = batch.lock().unwrap();
            if !items.is_empty() {
                if let Some((_, old)) = items.iter_mut().find(|(k, _)| k == &key) {
                    *old = window;
                } else {
                    items.push((key, window));
                }
                return true;
            }
        }
        let batch = Arc::new(Mutex::new(vec![(key, window)]));
        *pending = Arc::downgrade(&batch);
        self.send.send(Job::Timers(batch)).is_ok()
    }

    /// The next timer must follow this move, explicit save or close.
    fn ordered(&self, job: Job) -> bool {
        let mut pending = self.pending.lock().unwrap();
        *pending = Weak::new();
        self.send.send(job).is_ok()
    }
}

/// One writer per run. It owns the last successful snapshots, so failed
/// background saves can be retried without copying the drafts on the UI thread.
static WRITER: LazyLock<Writer> = LazyLock::new(|| {
    let (jobs, todo) = channel();
    thread::spawn(move || {
        let Some((dir, _)) = OWN.get() else { return };
        let mut journal = journal::Journal::new(dir.clone());
        for job in todo {
            match job {
                Job::Timers(batch) => {
                    let saves = std::mem::take(&mut *batch.lock().unwrap());
                    for (key, window) in saves {
                        let _ = journal.put(key, window, false);
                    }
                }
                Job::Wait(key, window, done) => {
                    let _ = done.send(journal.put(key, window, true).is_ok());
                }
                Job::Together(changes) => {
                    let _ = journal.together(changes);
                }
            }
        }
    });
    Writer::new(jobs)
});

pub fn enabled() -> bool {
    OWN.get().is_some()
}

fn store(key: &str, window: Kept, wait: bool) -> bool {
    if OWN.get().is_none() {
        return false;
    }
    if wait {
        let (done, written) = channel();
        WRITER.ordered(Job::Wait(key.to_owned(), Box::new(window), done))
            && written.recv() == Ok(true)
    } else {
        WRITER.timer(key.to_owned(), Box::new(window))
    }
}

#[derive(Default)]
pub struct Keeper {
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
        let mut kept = self.kept_layout();
        (kept.id, kept.used) = (0, now());
        let beside = kept.beside.iter_mut().map(|b| &mut b.tabs);
        for tabs in std::iter::once(&mut kept.tabs).chain(beside) {
            tabs.retain(|t| !is_untitled(&t.path));
        }
        if let Some(f) = &mut kept.frame {
            let by = i64::from((f.scale * 30.0) as i32);
            *f = f.moved(by, by);
        }
        crate::open_as(kept.folder(), |_| Some(kept));
    }

    /// A small window with nothing but the open file `b`, at this point of the screen if given.
    pub fn window_of(&self, b: &Buffer, at: Option<(i32, i32)>) -> Kept {
        let frame = self.keeper.frame.map(|f| f.of_tab(at));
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
            for pane in self.panes() {
                pane.restore_scroll(tx);
            }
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
        if self.keeper.closed || OWN.get().is_none() {
            return false;
        }
        store(&self.key, self.as_kept(), wait)
    }

    pub fn keep_with(&self, other: String, window: Kept) {
        if OWN.get().is_some() && self.key != other {
            let _ = WRITER.ordered(Job::Together([
                (self.key.clone(), Box::new(self.as_kept())),
                (other, Box::new(window)),
            ]));
        }
    }

    pub fn keep_no_more(&mut self) {
        if !std::mem::replace(&mut self.keeper.closed, true) {
            let _ = store(&self.key, Kept::default(), true);
        }
    }

    pub fn as_kept(&self) -> Kept {
        Kept {
            message: self.source.typed().to_owned(),
            note: self.review.writing(),
            drafts: self.edits.drafts().map(Draft::of).collect(),
            ..self.kept_layout()
        }
    }

    /// The layout shared with a duplicate, without copying its drafts.
    fn kept_layout(&self) -> Kept {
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
            message: String::new(),
            note: None,
            active,
            tabs,
            beside: beside.filter(|b| !b.tabs.is_empty()),
            drafts: Vec::new(),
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
        self.keeper.frame = kept
            .frame
            .filter(|f| f.content_size.0 > 0 && f.content_size.1 > 0);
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
            if !kept.tabs.iter().chain(beside).any(|t| t.path == d.path) && self.edits.git {
                self.edits.wait_for_diff(&d.path);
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
        // A working-copy tab can hold its draft while the first scan is
        // pending. A removed repository or a missing tab cannot.
        self.adopt_lost();
        self.keep_dirty_previews();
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
            b.scroll_x.set(tab.scroll[0]);
            b.scroll.set(tab.scroll[1]);
            b.live_scroll.set(tab.page_scroll);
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
        let mut b = Buffer::from_edit(&tab.path, text, locked, tab.preview, &self.edits);
        if tab.source {
            b.shown = As::Source;
        }
        b.edit.set_caret(floor(&b.edit.text, tab.caret));
        b.scroll_x.set(tab.scroll[0]);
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
            scroll: [b.scroll_x.get(), b.scroll.get()],
            page_scroll: b.live_scroll.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::journal::write;
    use super::*;

    #[test]
    fn stalled_saves_keep_one_timer_per_window_until_a_move_wait_or_close() {
        let (tx, rx) = channel();
        let writer = Writer::new(tx);
        let snap = |used| {
            Box::new(Kept {
                used,
                ..Kept::default()
            })
        };
        let versions = |job| {
            let Job::Timers(batch) = job else {
                panic!("expected timer batch")
            };
            let items = std::mem::take(&mut *batch.lock().unwrap());
            items
                .into_iter()
                .map(|(k, v)| (k, v.used))
                .collect::<Vec<_>>()
        };
        for version in 1..=500 {
            assert!(writer.timer("main".into(), snap(version)));
            assert!(writer.timer("other".into(), snap(3)));
        }
        assert!(writer.ordered(Job::Together([
            ("main".into(), snap(501)),
            ("other".into(), snap(4))
        ])));
        for version in 502..=1000 {
            assert!(writer.timer("main".into(), snap(version)));
        }
        let (done, _) = channel();
        assert!(writer.ordered(Job::Wait("main".into(), snap(1001), done.clone())));
        assert!(writer.timer("main".into(), snap(1002)));
        assert!(writer.ordered(Job::Wait("main".into(), Box::default(), done)));
        assert_eq!(
            versions(rx.try_recv().unwrap()),
            [("main".to_owned(), 500), ("other".to_owned(), 3)]
        );
        assert!(matches!(rx.try_recv(), Ok(Job::Together(_))));
        assert_eq!(
            versions(rx.try_recv().unwrap()),
            [("main".to_owned(), 1000)]
        );
        assert!(matches!(rx.try_recv(), Ok(Job::Wait(_, w, _)) if w.used == 1001));
        assert_eq!(
            versions(rx.try_recv().unwrap()),
            [("main".to_owned(), 1002)]
        );
        assert!(matches!(rx.try_recv(), Ok(Job::Wait(_, w, _)) if w.is_empty()));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_timer_after_the_writer_takes_a_batch_starts_a_new_one() {
        let (tx, rx) = channel();
        let writer = Writer::new(tx);
        assert!(writer.timer("main".into(), Box::default()));
        let Job::Timers(first) = rx.try_recv().unwrap() else {
            panic!("no first timer")
        };
        // The writer is still handling IO for the first batch.
        let _held = std::mem::take(&mut *first.lock().unwrap());
        assert!(writer.timer("main".into(), Box::default()));
        assert!(matches!(rx.try_recv(), Ok(Job::Timers(_))));
        drop(rx);
        assert!(!writer.timer("main".into(), Box::default()));
    }

    #[test]
    fn a_restored_owner_must_still_show_the_same_folder() {
        let found = |id, root: &str, owner| Found {
            file: PathBuf::new(),
            kept: Kept {
                id,
                root: root.into(),
                owner,
                ..Kept::default()
            },
        };
        let mut all = [
            found(2, "here", Some(1)),
            found(3, "there", Some(1)),
            found(1, "here", None),
            found(4, "here", Some(0)),
        ];
        sort(&mut all);
        assert_eq!(all.iter().filter(|f| f.kept.is_small()).count(), 1);
        assert_eq!(all.last().unwrap().kept.id, 2);
    }

    #[test]
    fn useful_when_only_another_pane_or_worktree_survives() {
        let mut f = Found {
            kept: Kept::default(),
            file: PathBuf::new(),
        };
        assert!(!f.is_useful() && f.kept.is_empty());
        let present = std::env::current_exe().unwrap();
        let other = Tab {
            path: present.to_string_lossy().into_owned(),
            ..Tab::default()
        };
        f.kept.beside = Some(Side {
            tabs: vec![other],
            ..Side::default()
        });
        assert!(f.is_useful() && !f.kept.is_empty());
        f.kept.beside = None;
        f.kept.note = Some(Writing::default());
        assert!(f.is_useful() && !f.kept.is_empty());
        f.kept.note = None;
        f.kept.message = "unfinished".into();
        assert!(f.is_useful() && !f.kept.is_empty());
        f.kept.message.clear();
        let draft = Draft::of(("only", "base", "unsaved"));
        f.kept.aside = vec![Kept {
            drafts: vec![draft],
            ..Kept::default()
        }];
        assert!(f.is_useful() && !f.kept.is_empty());
        f.kept.root = present.join("gone");
        assert!(f.is_useful());
        f.kept.aside.clear();
        assert!(!f.is_useful());
        f.kept.owner = Some(42);
        assert!(f.kept.is_empty());
    }

    #[test]
    fn keeps_how_far_a_file_is_scrolled_on_both_axes() {
        let file = Buffer::new("one", "long", None, false);
        file.scroll_x.set(157.0);
        file.scroll.set(55.0);
        assert_eq!(Tab::of(&file).scroll, [157.0, 55.0]);
    }

    #[test]
    fn restores_diff_scroll_and_page_offset() {
        let root = fs::canonicalize(fresh_dir(&std::env::temp_dir()).unwrap()).unwrap();
        fs::write(root.join("a.txt"), "one\n").unwrap();
        let mut s = State::load("keep-diff-scroll".into(), Some(&root));
        s.loading = false;
        s.edits.git = true;
        let kept = Kept {
            root: root.clone(),
            tabs: vec![Tab {
                path: "\0changes/a.txt".into(),
                scroll: [3.5, 44.25],
                page_scroll: 17.5,
                ..Tab::default()
            }],
            ..Kept::default()
        };
        s.bring_back(kept);
        let b = s.buffers.current().unwrap();
        assert_eq!(b.path, "\0changes/a.txt");
        assert_eq!((b.scroll_x.get(), b.scroll.get()), (3.5, 44.25));
        assert_eq!(b.live_scroll.get(), 17.5);
        assert!(b.placed);
        let again = s.as_kept();
        assert_eq!(again.tabs.len(), 1);
        assert_eq!(again.tabs[0].scroll, [3.5, 44.25]);
        assert_eq!(again.tabs[0].page_scroll, 17.5);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restores_scroll_of_both_sides_of_a_split() {
        let root = fs::canonicalize(fresh_dir(&std::env::temp_dir()).unwrap()).unwrap();
        let wide = "x".repeat(400);
        for name in ["left.txt", "right.txt"] {
            let text: String = (0..150).map(|i| format!("{name} {i} {wide}\n")).collect();
            fs::write(root.join(name), text).unwrap();
        }
        let kept = Kept {
            root: root.clone(),
            tabs: vec![Tab {
                path: "left.txt".into(),
                source: true,
                scroll: [61.0, 301.0],
                ..Tab::default()
            }],
            active: 0,
            beside: Some(Side {
                tabs: vec![Tab {
                    path: "right.txt".into(),
                    source: true,
                    scroll: [43.0, 207.0],
                    ..Tab::default()
                }],
                active: 0,
                right: true,
                share: 0.5,
            }),
            ..Kept::default()
        };
        fn pane(rt: &rune::Runtime<State>, id: u32) -> [f32; 2] {
            let key = format!("editor-{id}/");
            let all = rt.elements();
            let e = all
                .iter()
                .find(|e| !e.exiting && e.path.ends_with("/code-pane") && e.path.contains(&key))
                .unwrap_or_else(|| panic!("no code pane for {id}"));
            [e.rect[0], e.rect[1]]
        }
        let key = format!("split-{}", root.file_name().unwrap().to_string_lossy());
        crate::windows::closed(&key);
        let mut rt = crate::simulate::start(crate::app(key, Some(root.clone()), Some(kept)));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let active = rt.state.buffers.current().unwrap().id;
        let beside = rt.state.beside.as_ref().unwrap().current().unwrap().id;
        let (active_saved, beside_saved) = (pane(&rt, active), pane(&rt, beside));
        rt.update(|s, tx| {
            for p in s.panes() {
                if let Some(b) = p.current() {
                    b.scroll.set(0.0);
                    b.scroll_x.set(0.0);
                }
            }
            for p in s.panes() {
                p.restore_scroll(tx);
            }
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let (active_zero, beside_zero) = (pane(&rt, active), pane(&rt, beside));
        let near = |from: f32, to: f32, want: f32, name: &str| {
            assert!(
                (to - from - want).abs() < 0.5,
                "{name}: {from} -> {to}, want {want}"
            );
        };
        near(active_saved[0], active_zero[0], 61.0, "active x");
        near(active_saved[1], active_zero[1], 301.0, "active y");
        near(beside_saved[0], beside_zero[0], 43.0, "beside x");
        near(beside_saved[1], beside_zero[1], 207.0, "beside y");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saved_positions_do_not_overflow_on_duplicate_or_detach() {
        let f = Frame {
            position: (i32::MIN, i32::MAX),
            content_position: (i32::MIN, i32::MAX),
            content_size: (800, 600),
            scale: 2.0,
            ..Frame::default()
        };
        assert_eq!(f.moved(60, 60).position, (i32::MIN + 60, i32::MAX));
        let tab = f.of_tab(Some((0, 0)));
        assert_eq!(tab.position, (-220, -116));
        assert_eq!(tab.content_position, tab.position);
        assert_eq!(
            f.of_tab(Some((i32::MIN, i32::MAX))).position,
            (i32::MIN, i32::MAX - 116)
        );
    }

    #[test]
    fn ignores_an_incomplete_fullscreen_frame() {
        let k = Kept {
            frame: Some(Frame {
                content_size: (800, 0),
                full_screen: true,
                ..Frame::default()
            }),
            ..Kept::default()
        };
        assert!(k.placement().is_none());
    }

    #[test]
    fn takes_over_windows_of_runs_that_ended() {
        let all = fresh_dir(&std::env::temp_dir()).unwrap();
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

    #[test]
    fn takes_windows_over_once_before_they_are_claimed() {
        let all = fresh_dir(&std::env::temp_dir()).unwrap();
        let kept = Kept {
            root: "/a".into(),
            ..Kept::default()
        };
        let (old, lock, found) = begin_in(&all).unwrap();
        assert!(found.is_empty());
        write(&old.join("main.json"), &kept).unwrap();
        // Another test may fork while we hold the lock.
        lock.unlock().unwrap();
        drop(lock);

        // The window moves to the run that took it over, before it is claimed.
        let (first, first_lock, found) = begin_in(&all).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].file.starts_with(&first));
        assert!(found[0].file.is_file());
        assert!(!old.join("main.json").exists());

        // Another start meanwhile does not take the same window too.
        let (_, second_lock, found) = begin_in(&all).unwrap();
        assert!(found.is_empty());
        first_lock.unlock().unwrap();
        second_lock.unlock().unwrap();
        drop((first_lock, second_lock));

        // Without a claim, the next run still finds it once.
        let (_, _, found) = begin_in(&all).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kept, kept);
        found.into_iter().for_each(Found::forget);
        fs::remove_dir_all(all).unwrap();
    }
}
