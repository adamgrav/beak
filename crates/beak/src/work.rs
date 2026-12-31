//! Reads the repository and runs Git away from the window, one thing at a time, and again
//! whenever something changes on disk.
use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use repo::git::Commit;
use repo::merge::Doing;
use repo::{Change, Compare, Listing, Paths, SaveError, Snapshot, Status, Stop};
use rune::Waker;
use rune_fs_watch::{RecursiveMode, Watcher};
use rune_kit::diff::{DiffOptions, FileDiff};

use crate::entries;
use crate::replace::{self, Replace, Replaced, Rewrite};
use crate::source;

/// How many commits the graph shows.
const COMMITS: usize = 500;
/// How long nothing must happen on disk before the files are read again.
const QUIET: Duration = Duration::from_millis(80);
/// And how long to wait for that.
const PATIENCE: Duration = Duration::from_millis(500);

/// Something Git is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Only conflicts with no approved markers need a second check.
    Stage {
        paths: Vec<String>,
        check: Vec<String>,
    },
    Unstage(Vec<repo::ChangeStamp>),
    Discard {
        /// As they were shown.
        tracked: Vec<Change>,
        untracked: Vec<repo::ChangeStamp>,
        /// The text of these that was not saved when it was asked whether to discard them.
        unsaved: Vec<(String, String)>,
    },
    /// Stages `to` as the text of a file, if `from` still is.
    Index {
        path: String,
        from: String,
        to: String,
        /// This takes back what was staged.
        staged: bool,
    },
    /// Writes a file, if it still holds `from`.
    Rewrite {
        path: String,
        from: String,
        to: String,
    },
    /// Moves files or folders to the Trash.
    Trash(Vec<String>),
    /// Copies files or folders from anywhere into this folder.
    Copy(Vec<PathBuf>, String),
    /// Moves on to what was fetched.
    FastForward,
    /// Checks out this branch, which may only be on this remote.
    Switch(String, Option<String>),
    /// Makes a branch and checks it out.
    Branch(String),
    /// Settles the conflict in a file with our version of all of it, or else theirs.
    Take(repo::ChangeStamp, bool),
    /// Finishes what Git is in the middle of.
    Continue(Doing),
    /// Goes back to how it was before that.
    Abort(Doing, Vec<repo::ChangeStamp>),
    /// Stages the files first, if any.
    Commit(String, Vec<String>),
    /// Gives the last commit this message, and what is staged as well, if it still is this one.
    Amend(String, String),
    Replace(Replace),
    /// Writes files back as they were.
    Restore(Vec<Rewrite>),
}

impl Op {
    /// What it is called while it is done, and whether it is up to Git, which can be stopped.
    pub fn doing(&self) -> (&'static str, bool) {
        match self {
            Op::Stage { .. } | Op::Index { staged: false, .. } => ("Staging\u{2026}", true),
            Op::Unstage(_) | Op::Index { staged: true, .. } => ("Unstaging\u{2026}", true),
            Op::Discard { .. } => ("Discarding\u{2026}", true),
            Op::Commit(..) | Op::Amend(..) => ("Committing\u{2026}", true),
            Op::Switch(..) | Op::Branch(_) => ("Switching branches\u{2026}", true),
            Op::FastForward => ("Pulling\u{2026}", true),
            Op::Take(..) => ("Resolving\u{2026}", true),
            Op::Continue(_) => ("Continuing\u{2026}", true),
            Op::Abort(..) => ("Aborting\u{2026}", true),
            Op::Rewrite { .. } => ("Discarding\u{2026}", false),
            Op::Trash(_) => ("Moving to the Trash\u{2026}", false),
            Op::Copy(..) => ("Copying\u{2026}", false),
            Op::Replace(_) => ("Replacing\u{2026}", false),
            Op::Restore(_) => ("Undoing\u{2026}", false),
        }
    }

    fn run(&self, root: &Path) -> Result<(), String> {
        let done = match self {
            Op::Stage { paths, check } => {
                for path in check {
                    if let Ok((text, _)) = repo::read(&root.join(path))
                        && crate::conflicts::has_markers(&text)
                    {
                        return Err(format!(
                            "{path} has conflict markers again. Check the file before staging it."
                        ));
                    }
                }
                repo::git::stage(root, paths)
            }
            Op::Unstage(shown) => repo::git::unstage(root, shown),
            Op::Discard {
                tracked, untracked, ..
            } => repo::git::discard(root, tracked, untracked),
            Op::Commit(message, paths) => {
                repo::git::stage(root, paths).and_then(|()| repo::git::commit(root, message))
            }
            Op::Amend(message, id) => repo::git::amend(root, id, message),
            Op::Index { path, from, to, .. } => repo::git::write_index(root, path, from, to),
            Op::Rewrite { path, from, to } => match repo::save(&root.join(path), Some(from), to) {
                Ok(()) => Ok(()),
                Err(SaveError::Io(e)) => Err(e),
                Err(SaveError::Changed) => Err(repo::changed_meanwhile()),
            },
            Op::Switch(name, remote) => repo::git::switch(root, name, remote.as_deref()),
            Op::Branch(name) => repo::git::create_branch(root, name),
            Op::Take(expected, ours) => repo::merge::take(root, expected, *ours),
            Op::Continue(doing) => repo::merge::go_on(root, *doing),
            Op::Abort(doing, expected) => repo::snapshot(root, Compare::Stages).and_then(|fresh| {
                repo::require_known(expected)?;
                if fresh.doing != Some(*doing) || fresh.stamps() != *expected {
                    return Err(std::io::Error::other("The repository has changed since Beak last checked. Review the changes and try again."));
                }
                repo::merge::abort(root, *doing)
            }),
            Op::Trash(paths) => repo::git::trash(root, paths),
            Op::Copy(from, folder) => return entries::copy_all(root, from, folder),
            Op::FastForward => repo::git::fast_forward(root),
            Op::Restore(files) => return replace::restore(root, files),
            // Has more to say than whether it worked.
            Op::Replace(_) => Ok(()),
        };
        done.map_err(|e| e.to_string())
    }
}

/// What talks to a remote. It may take long, so it doesn't hold up the rest.
#[derive(Clone, Debug, PartialEq)]
pub enum Sync {
    Fetch,
    /// Only the first half: moving on to what was fetched changes files, and waits its turn.
    Pull,
    Push,
    /// To this remote, for the first time.
    Publish(String),
}

/// The repository as it is now.
pub struct Fresh {
    pub snapshot: Snapshot,
    /// One for each change.
    pub diffs: Vec<FileDiff>,
    pub listing: Listing,
    pub log: Vec<Commit>,
}

pub enum Answer {
    Fresh(Fresh),
    /// Only what is in files that Git ignores changed, or in folders that it does.
    Touched,
    Failed(String),
    Done(Op, Result<(), String>),
    Synced(Sync, Result<(), String>),
    Replaced(Replaced, Result<(), String>),
}

enum Ask {
    Read,
    Touched(Vec<PathBuf>),
    Run(Op),
}

pub struct Worker {
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
    outbox: Sender<Answer>,
    root: PathBuf,
    waker: Waker,
    /// For what it does, and for what talks to a remote meanwhile.
    stop: Stop,
    stop_sync: Stop,
    /// Stops watching when dropped.
    watcher: Option<Watcher>,
    /// Works when it is told to, in place of a thread.
    #[cfg(test)]
    held: Option<Desk>,
}

#[cfg(test)]
impl Worker {
    pub fn hold(root: PathBuf) -> Worker {
        let (asks, inbox) = channel();
        let (outbox, answers) = channel();
        let git_dirs = repo::git::dirs(&root).unwrap();
        Worker {
            asks,
            answers,
            outbox,
            root: root.clone(),
            waker: std::sync::Arc::new(|| {}),
            stop: Stop::default(),
            stop_sync: Stop::default(),
            watcher: None,
            held: Some(Desk {
                root,
                git: true,
                git_dirs,
                inbox,
                stop: Stop::default(),
                ignored: RefCell::default(),
            }),
        }
    }

    /// Does what was asked for first, and returns it. Reads everything again in any case.
    pub fn deliver(&self) -> Option<Op> {
        let desk = self.held.as_ref().expect("it is held");
        let op = match desk.inbox.try_recv() {
            Ok(Ask::Run(op)) => Some(op),
            _ => None,
        };
        let done = op.clone().map(|op| desk.run(op));
        for answer in std::iter::once(desk.read()).chain(done) {
            self.outbox.send(answer).unwrap();
        }
        op
    }
}

impl Worker {
    /// Starts by reading the repository.
    pub fn start(root: PathBuf, git: bool, waker: Waker) -> Worker {
        let (asks, inbox) = channel();
        let (outbox, answers) = channel();
        let git_dirs = if git {
            repo::git::dirs(&root).unwrap_or_default()
        } else {
            Vec::new()
        };
        let watcher = watch(&root, &git_dirs, asks.clone());
        let stop = Stop::default();
        let desk = Desk {
            root: root.clone(),
            git,
            git_dirs,
            inbox,
            stop: stop.clone(),
            ignored: RefCell::default(),
        };
        let (to, wake) = (outbox.clone(), waker.clone());
        std::thread::spawn(move || {
            desk.work(|answer| {
                let open = to.send(answer).is_ok();
                wake();
                open
            });
        });
        let worker = Worker {
            asks,
            answers,
            outbox,
            root,
            waker,
            stop,
            stop_sync: Stop::default(),
            watcher,
            #[cfg(test)]
            held: None,
        };
        worker.read();
        worker
    }

    /// Reads everything again.
    pub fn read(&self) {
        let _ = self.asks.send(Ask::Read);
    }

    /// Reads everything again after a save, unless the watcher will see to it.
    pub fn saved(&self) {
        if self.watcher.is_none() {
            self.read();
        }
    }

    pub fn run(&self, op: Op) {
        let _ = self.asks.send(Ask::Run(op));
    }

    pub fn sync(&self, sync: Sync) {
        let (root, to, wake) = (self.root.clone(), self.outbox.clone(), self.waker.clone());
        let stop = self.stop_sync.clone();
        std::thread::spawn(move || {
            let done = stop.watch(|| match &sync {
                Sync::Fetch | Sync::Pull => repo::git::fetch(&root),
                Sync::Push => repo::git::push(&root),
                Sync::Publish(remote) => repo::git::publish(&root, remote),
            });
            let _ = to.send(Answer::Synced(sync, done.map_err(|e| e.to_string())));
            wake();
        });
    }

    pub fn answer(&self) -> Option<Answer> {
        self.answers.try_recv().ok()
    }

    /// Stops Git in what it does for the first thing that was asked for. That fails then.
    pub fn stop(&self) {
        self.stop.stop();
    }

    /// The same for what talks to a remote.
    pub fn stop_sync(&self) {
        self.stop_sync.stop();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Nobody waits for what it reads any more.
        self.stop();
        self.stop_sync();
    }
}

/// Without a watcher, the files are still read again on request.
fn watch(root: &Path, git_dirs: &[PathBuf], asks: Sender<Ask>) -> Option<Watcher> {
    let mut watcher = Watcher::new(move |event| {
        let paths = match event {
            Ok(event) if !event.need_rescan() => event.paths,
            // Something was missed.
            _ => Vec::new(),
        };
        let _ = asks.send(Ask::Touched(paths));
    })
    .ok()?;
    watcher.watch(root, RecursiveMode::Recursive).ok()?;
    for dir in git_dirs.iter().filter(|dir| !dir.starts_with(root)) {
        let _ = watcher.watch(dir, RecursiveMode::Recursive);
    }
    Some(watcher)
}

struct Desk {
    root: PathBuf,
    git: bool,
    git_dirs: Vec<PathBuf>,
    inbox: Receiver<Ask>,
    stop: Stop,
    /// What Git ignored when that was read last.
    ignored: RefCell<Paths>,
}

impl Desk {
    /// Works until `answer` says that nobody listens, or nobody asks any more.
    fn work(&self, answer: impl Fn(Answer) -> bool) {
        // Reading takes longer in a large repository, and must not take up all of the time while
        // something writes to it.
        let mut rest_until = Instant::now();
        let mut next = self.inbox.recv().ok();
        while let Some(ask) = next.take() {
            let mut read = true;
            match ask {
                Ask::Read => {}
                Ask::Run(op) => {
                    let done = self.run(op);
                    // The new state first, so that no one sees the old one as the outcome.
                    if !answer(self.read()) || !answer(done) {
                        return;
                    }
                    read = false;
                }
                Ask::Touched(mut paths) => {
                    let patience = Instant::now() + PATIENCE;
                    let mut missed = paths.is_empty();
                    loop {
                        let quiet = (Instant::now() + QUIET).min(patience).max(rest_until);
                        let wait = quiet.saturating_duration_since(Instant::now());
                        match self.inbox.recv_timeout(wait) {
                            Ok(Ask::Touched(more)) => {
                                missed |= more.is_empty();
                                paths.extend(more);
                                if Instant::now() >= patience.max(rest_until) {
                                    break;
                                }
                            }
                            Ok(other) => {
                                next = Some(other);
                                break;
                            }
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    if !missed && !self.matters(paths) {
                        read = false;
                        if !answer(Answer::Touched) {
                            return;
                        }
                    }
                }
            }
            if read {
                let start = Instant::now();
                let fresh = self.read();
                let end = Instant::now();
                rest_until = end + ((end - start) * 4).min(Duration::from_secs(5));
                if !answer(fresh) {
                    return;
                }
            }
            if next.is_none() {
                next = self.inbox.recv().ok();
            }
        }
    }

    fn run(&self, op: Op) -> Answer {
        self.stop.watch(|| {
            if let Op::Replace(replace) = &op {
                let (replaced, result) = replace.run(&self.root);
                Answer::Replaced(replaced, result)
            } else {
                let result = op.run(&self.root);
                Answer::Done(op, result)
            }
        })
    }

    /// Whether a change of `paths` may change what the window shows.
    fn matters(&self, mut paths: Vec<PathBuf>) -> bool {
        paths.sort_unstable();
        paths.dedup();
        let mut files = Vec::new();
        for path in &paths {
            let inside = self.git_dirs.iter().find_map(|d| path.strip_prefix(d).ok());
            if let Some(inside) = inside {
                if state_of_git(inside) {
                    return true;
                }
            } else if let Ok(file) = path.strip_prefix(&self.root) {
                files.push(file.to_string_lossy().into_owned());
            }
        }
        files.retain(|f| f.rsplit('/').next() != Some(".DS_Store"));
        if files.is_empty() {
            return false;
        }
        if !self.git {
            return true;
        }
        // A build writes any number of files into one of these, without a change to the list.
        let known = self.ignored.borrow();
        let has = |all: &[String], path: &str| all.binary_search_by(|p| (**p).cmp(path)).is_ok();
        files.retain(|f| {
            let mut above = f.match_indices('/').map(|(i, _)| &f[..i]);
            !above.any(|folder| has(&known.folders, folder))
        });
        // The others are shown, so one that came or went does matter.
        let came_or_went = |f: &String| {
            let is_known = has(&known.files, f) || has(&known.folders, f);
            is_known != std::fs::symlink_metadata(self.root.join(f)).is_ok()
        };
        !files.is_empty()
            && (files.iter().any(came_or_went)
                || !repo::git::ignores_all(&self.root, &files).unwrap_or(false))
    }

    fn read(&self) -> Answer {
        match self.stop.watch(|| self.fresh()) {
            Ok(fresh) => Answer::Fresh(fresh),
            Err(e) => Answer::Failed(e.to_string()),
        }
    }

    fn fresh(&self) -> io::Result<Fresh> {
        let root = &self.root;
        let (listing, mut snapshot, log) = if self.git {
            // Keep the post-watch listing. Changes between window creation and watching
            // aren't covered by either the first listing or filesystem notifications.
            let stop = &self.stop;
            std::thread::scope(|scope| {
                let listing = scope.spawn(|| stop.watch(|| repo::list(root, true)));
                let log = scope.spawn(|| stop.watch(|| repo::git::log(root, COMMITS)));
                let snapshot = repo::snapshot(root, Compare::Stages);
                Ok::<_, io::Error>((
                    listing.join().expect("no panic")?,
                    snapshot?,
                    log.join().expect("no panic")?,
                ))
            })?
        } else {
            (
                repo::list(root, false)?,
                repo::snapshot(root, Compare::Stages)?,
                Vec::new(),
            )
        };
        self.ignored.replace(listing.ignored.clone());
        source::sort(&mut snapshot.changes);
        Ok(Fresh {
            diffs: diffs(&snapshot.changes),
            snapshot,
            listing,
            log,
        })
    }
}

/// Whether the file at `path` in Git's own folder says what is checked out, staged or committed.
fn state_of_git(path: &Path) -> bool {
    let name = path.to_string_lossy();
    if name.ends_with(".lock") {
        return false;
    }
    // Refs of a linked worktree, or of a submodule, are further down.
    name.split('/').any(|part| part == "refs")
        || matches!(
            name.rsplit('/').next(),
            Some(
                "HEAD" | "index" | "packed-refs" | "config" | "exclude"
                // What it is in the middle of.
                | "MERGE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD" | "rebase-merge" | "rebase-apply"
            )
        ) && !name.contains("logs/")
}

pub fn diff_options() -> DiffOptions {
    DiffOptions::new().context(4)
}

/// The diff of `c`, with `new` on its new side instead if given.
pub fn diff(c: &Change, new: Option<&str>) -> FileDiff {
    let is_new = matches!(c.status, Status::Added | Status::Untracked);
    let old_path = (!is_new).then(|| c.old_path.clone().unwrap_or_else(|| c.path.clone()));
    let new_path = (c.status != Status::Deleted).then(|| c.path.clone());
    let new = new.unwrap_or(&c.new);
    let mut f = FileDiff::between_with(old_path, new_path, &c.old, new, diff_options());
    f.binary = c.binary;
    f
}

/// The diffs of `changes`, worked out side by side.
pub fn diffs(changes: &[Change]) -> Vec<FileDiff> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let each = changes.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let parts: Vec<_> = changes
            .chunks(each)
            .map(|part| scope.spawn(|| part.iter().map(|c| diff(c, None)).collect::<Vec<_>>()))
            .collect();
        let parts = parts.into_iter();
        parts.flat_map(|p| p.join().expect("no panic")).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_which_of_gits_files_matter() {
        for yes in [
            "HEAD",
            "index",
            "refs/heads/main",
            "packed-refs",
            "worktrees/a/HEAD",
            "refs/remotes/origin/main",
            "MERGE_HEAD",
            "rebase-merge",
            "worktrees/a/CHERRY_PICK_HEAD",
        ] {
            assert!(state_of_git(Path::new(yes)), "{yes}");
        }
        for no in [
            "index.lock",
            "objects/ab/cdef",
            "logs/HEAD",
            "rebase-merge/done",
            "FETCH_HEAD",
            "COMMIT_EDITMSG",
        ] {
            assert!(!state_of_git(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn reads_again_when_a_file_changes() {
        let dir = std::env::temp_dir().join(format!("viewer-work-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let init = std::process::Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&dir)
            .status();
        assert!(init.unwrap().success());
        std::fs::write(dir.join(".gitignore"), "out\n").unwrap();
        let root = dir.canonicalize().unwrap();
        let (wake, woken) = channel();
        let worker = Worker::start(
            root,
            true,
            std::sync::Arc::new(move || {
                let _ = wake.send(());
            }),
        );
        // Until an answer that `done` accepts.
        let until = |done: &dyn Fn(&Answer) -> bool| {
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                let _ = woken.recv_timeout(Duration::from_millis(200));
                while let Some(answer) = worker.answer() {
                    if done(&answer) {
                        return true;
                    }
                }
            }
            false
        };
        let has = |path: &'static str, staged: bool| {
            move |a: &Answer| match a {
                Answer::Fresh(f) => {
                    let mut changes = f.snapshot.changes.iter();
                    f.listing.files.iter().any(|p| p == path)
                        && changes.any(|c| c.path == path && c.staged == staged)
                }
                _ => false,
            }
        };
        assert!(until(&has(".gitignore", false)));
        std::fs::write(dir.join("new"), "x\n").unwrap();
        assert!(until(&has("new", false)));
        std::fs::write(dir.join("out"), "x\n").unwrap();
        let ignored = |a: &Answer| match a {
            Answer::Fresh(f) => f.listing.ignored.files == ["out"],
            _ => false,
        };
        assert!(until(&ignored));
        std::fs::write(dir.join("out"), "y\n").unwrap();
        assert!(until(&|a| matches!(a, Answer::Touched)));
        worker.run(Op::Stage {
            paths: vec!["new".into()],
            check: vec![],
        });
        assert!(until(&has("new", true)));
        assert!(until(&|a| matches!(a, Answer::Done(_, Ok(())))));
        worker.run(Op::Commit(String::new(), Vec::new()));
        assert!(until(&|a| matches!(a, Answer::Done(_, Err(_)))));

        // A hook that never ends keeps nothing from going on once it is stopped.
        let hook = dir.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\ntouch .git/waits\nsleep 600\n").unwrap();
        let open = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&hook, open).unwrap();
        worker.run(Op::Commit("a".into(), Vec::new()));
        let end = Instant::now() + Duration::from_secs(20);
        while !dir.join(".git/waits").exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        worker.stop();
        assert!(until(&|a| match a {
            Answer::Done(Op::Commit(..), Err(e)) => e == repo::STOPPED,
            _ => false,
        }));
        assert!(!dir.join(".git/index.lock").exists());
        let shown = repo::snapshot(&dir, Compare::Stages)
            .unwrap()
            .changes
            .into_iter()
            .find(|c| c.staged && c.path == "new")
            .unwrap();
        worker.run(Op::Unstage(vec![shown.stamp()]));
        assert!(until(&|a| matches!(
            a,
            Answer::Done(Op::Unstage(_), Ok(()))
        )));
        drop(worker);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
