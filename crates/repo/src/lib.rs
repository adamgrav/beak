//! Reads what changed in a Git working tree, for both viewers, and saves edited files.
pub mod compare;
pub mod env;
pub mod git;
pub mod merge;
mod run;
pub mod search;
pub mod worktrees;

pub use run::{STOPPED, Stop};

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use run::Place;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    /// A merge left it for the user to settle.
    Conflicted,
}

impl Status {
    /// Whether the file is only there before or after, which is a change even if it is empty.
    pub(crate) fn is_there_or_gone(self) -> bool {
        !matches!(self, Status::Modified | Status::Conflicted)
    }

    /// Whether there is a file before and after, so that a part of the change makes sense alone.
    pub fn is_edit(self) -> bool {
        matches!(self, Status::Modified | Status::Renamed)
    }
}

/// What changes are measured between.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    /// The last commit and the working tree.
    Head,
    /// The last commit and what is staged, then that and the working tree.
    Stages,
}

/// One changed file, with its text before and after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub old_path: Option<String>,
    pub status: Status,
    /// `new` is what is staged, not what is in the working tree.
    pub staged: bool,
    pub old: String,
    pub new: String,
    /// Either side is not UTF-8 text, so `old` and `new` are empty.
    pub binary: bool,
    /// The files before and after, if they are pictures.
    pub pictures: [Option<Arc<[u8]>>; 2],
    /// Why the file must not be edited, when saving it as text would lose something.
    pub locked: Option<&'static str>,
    /// A number that is another one for other contents, or 0 if what it holds is not known.
    pub print: u64,
    /// Whether we and they still have the file, if it is in conflict.
    pub sides: Option<[bool; 2]>,
}

const NOT_TEXT: &str = "it is not UTF-8 text";

/// Identity of a change at the time of a question, without a second copy
/// of the diff. The print covers both sides, including binary data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangeStamp {
    pub path: String,
    staged: bool,
    status: Status,
    before: Option<String>,
    sides: Option<[bool; 2]>,
    print: u64,
    locked: Option<&'static str>,
}

impl Change {
    pub fn stamp(&self) -> ChangeStamp {
        ChangeStamp {
            path: self.path.clone(),
            before: self.old_path.clone(),
            staged: self.staged,
            status: self.status,
            sides: self.sides,
            print: self.print,
            locked: self.locked,
        }
    }

    /// The same, for a file of which the text after the change can't be shown.
    fn unread(self, why: &'static str) -> Change {
        Change {
            binary: true,
            locked: Some(why),
            print: 0,
            old: String::new(),
            new: String::new(),
            ..self
        }
    }

    /// Whether it was read and found not to be text, not just left unread.
    pub fn is_not_text(&self) -> bool {
        self.locked == Some(NOT_TEXT)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub root: PathBuf,
    /// Whether `root` is a Git repository, or else any folder.
    pub git: bool,
    pub name: String,
    pub branch: String,
    pub link: Link,
    /// What Git waits for someone to finish.
    pub doing: Option<merge::Doing>,
    pub changes: Vec<Change>,
}

impl Snapshot {
    /// Abort may undo changes outside the files that still have markers.
    pub fn stamps(&self) -> Vec<ChangeStamp> {
        let mut stamps: Vec<_> = self.changes.iter().map(Change::stamp).collect();
        // Window snapshots follow the tree, worker snapshots follow Git.
        stamps.sort_by(|a, b| (!a.staged, &a.path).cmp(&(!b.staged, &b.path)));
        stamps
    }
}

/// Where the branch that is checked out goes when it is pushed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// Nowhere: there is no remote, no branch or no commit.
    #[default]
    None,
    /// It follows no other branch yet, but could be published to this remote.
    Remote(String),
    Upstream {
        name: String,
        /// How many commits only this side has.
        ahead: usize,
        /// How many only the other side had when it was last fetched.
        behind: usize,
        /// The branch that this one follows is not there.
        gone: bool,
    },
}

/// The folder to open: the first argument, or the working directory. None if the app was started
/// from the Finder, which gives neither.
pub fn dir_from_args() -> Option<PathBuf> {
    let first = std::env::args_os().nth(1).map(PathBuf::from);
    if let Some(dir) = first.filter(|a| !a.to_string_lossy().starts_with('-')) {
        return Some(dir);
    }
    std::env::current_dir()
        .ok()
        .filter(|dir| dir != Path::new("/"))
}

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    // Reading must never take the index lock from a Git command the user is running.
    c.arg("--no-optional-locks").arg("-C").arg(root);
    // There may be another Git than the one that the user has set up.
    env::apply(&mut c);
    c
}

fn output(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    output_of(git(root).args(args))
}

fn output_of(command: &mut Command) -> io::Result<Vec<u8>> {
    let (out, _) = run::run(command, b"")?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ))
    }
}

/// The folder at the top of the repository containing `dir`, if it is in one.
fn top(dir: &Path) -> io::Result<Option<PathBuf>> {
    let mut ask = git(dir);
    ask.env("LC_ALL", "C")
        .args(["rev-parse", "--show-toplevel"]);
    let (out, _) = run::run(&mut ask, b"")?;
    if out.status.success() {
        let top = String::from_utf8_lossy(&out.stdout);
        return Ok(Some(PathBuf::from(top.trim_end_matches('\n'))));
    }
    let error = String::from_utf8_lossy(&out.stderr);
    if error.contains("not a git repository") {
        Ok(None)
    } else {
        Err(io::Error::other(error.trim().to_owned()))
    }
}

/// The repository containing `dir`, or `dir` itself outside of any, and whether it is one.
pub fn open(dir: &Path) -> io::Result<(PathBuf, bool)> {
    Ok(match top(dir)? {
        Some(root) => (root, true),
        None => (fs::canonicalize(dir)?, false),
    })
}

pub fn name(root: &Path) -> String {
    let name = root.file_name().unwrap_or(root.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Every change in the repository containing `dir`, staged ones first, then sorted by path. A
/// folder outside of any has none.
pub fn snapshot(dir: &Path, compare: Compare) -> io::Result<Snapshot> {
    snapshot_if(dir, compare, |_| true)
}

/// The same read as a refresh, limited to entries a queued operation might replace.
fn snapshot_if(
    dir: &Path,
    compare: Compare,
    include: impl Fn(&Entry) -> bool,
) -> io::Result<Snapshot> {
    let (root, git) = open(dir)?;
    if !git {
        return Ok(Snapshot {
            name: name(&root),
            root,
            git: false,
            branch: String::new(),
            link: Link::None,
            doing: None,
            changes: Vec::new(),
        });
    }
    let Head {
        branch,
        link,
        mut entries,
        ..
    } = status(&root)?;

    entries.retain(include);
    let sides_of: BTreeMap<String, [bool; 2]> = entries
        .iter()
        .filter_map(|e| e.sides.map(|sides| (e.path.clone(), sides)))
        .collect();
    struct Side {
        status: Status,
        staged: bool,
        old_path: Option<String>,
        old: Option<String>,
        index: Option<String>,
    }
    let mut sides = Vec::new();
    for e in entries {
        let path = e.path.as_str();
        let old_path = e.old_path.as_deref().unwrap_or(path);
        let has_old = |s| !matches!(s, Status::Added | Status::Untracked);
        let mut add = |status, staged, from: &str, renamed: bool| {
            let old_path = if renamed { old_path } else { path };
            let side = Side {
                status,
                staged,
                old_path: renamed.then(|| old_path.to_owned()),
                old: has_old(status).then(|| format!("{from}:{old_path}")),
                index: (staged && status != Status::Deleted).then(|| format!(":{path}")),
            };
            sides.push((e.path.clone(), side));
        };
        let renamed = |s| s == Status::Renamed;
        match compare {
            Compare::Head => {
                if let Some(status) = e.status {
                    add(status, false, "HEAD", renamed(status));
                }
            }
            Compare::Stages => {
                if let Some(status) = e.staged {
                    add(status, true, "HEAD", renamed(status));
                }
                match e.unstaged {
                    Some(Status::Conflicted) => add(Status::Conflicted, false, "HEAD", false),
                    Some(status) => add(status, false, "", renamed(status)),
                    None => {}
                }
            }
        }
    }
    let on_disk = |(path, side): &(String, Side)| {
        let there = !side.staged && side.status != Status::Deleted;
        there.then(|| worktree(&root.join(path)))
    };
    let news: Vec<_> = sides.iter().map(on_disk).collect();
    let shows = |new: &Option<Result<_, _>>| !matches!(new, Some(Err(_)));
    let mut wanted = Vec::new();
    let mut places = Vec::with_capacity(sides.len());
    for ((_, side), new) in sides.iter().zip(&news) {
        if !shows(new) {
            places.push((None, None));
            continue;
        }
        let old = side.old.as_deref().map(|name| {
            wanted.push(name);
            wanted.len() - 1
        });
        let index = side.index.as_deref().map(|name| {
            wanted.push(name);
            wanted.len() - 1
        });
        places.push((old, index));
    }
    let (out, ranges) = read_blobs(&root, &wanted)?;
    drop(wanted);
    let blob = |at: Option<usize>| match at.and_then(|at| ranges[at]) {
        Some((from, to)) => out[from..to].to_vec(),
        None => Vec::new(),
    };

    let mut changes = Vec::with_capacity(sides.len());
    for ((entry, new), (old_at, index_at)) in sides.into_iter().zip(news).zip(places) {
        let (path, side) = entry;
        let old = blob(old_at);
        let is_staged = side.staged;
        let change = |new| change(path, side.old_path, side.status, old, new);
        changes.push(match new {
            _ if is_staged => Change {
                staged: true,
                locked: Some("it is staged"),
                ..change(blob(index_at))
            },
            None => Change {
                locked: Some("it is not a regular file"),
                ..change(Vec::new())
            },
            Some(Ok(Contents::Regular(text))) => change(text),
            Some(Ok(Contents::Other(text))) => Change {
                locked: Some("it is not a regular file"),
                ..change(text)
            },
            Some(Err(why)) => change(Vec::new()).unread(why),
        });
    }
    if !sides_of.is_empty() {
        for c in &mut changes {
            c.sides = sides_of.get(&c.path).copied();
        }
    }
    changes.sort_by(|a, b| (!a.staged, &a.path).cmp(&(!b.staged, &b.path)));
    Ok(Snapshot {
        git: true,
        branch,
        link,
        doing: merge::doing(&root),
        name: name(&root),
        root,
        changes,
    })
}

/// Whether the name at `path` is that of a picture that isn't text.
pub fn is_picture(path: &str) -> bool {
    let extension = path.rsplit_once('.').map_or("", |(_, e)| e);
    let known = ["png", "jpg", "jpeg", "gif", "webp"];
    known.iter().any(|k| extension.eq_ignore_ascii_case(k))
}

fn change(
    path: String,
    old_path: Option<String>,
    status: Status,
    old: Vec<u8>,
    new: Vec<u8>,
) -> Change {
    let print = print(&[path.as_bytes(), &old, &new]);
    let shows = is_picture(&path);
    let picture = |b: &[u8]| (shows && !b.is_empty()).then(|| Arc::from(b));
    let pictures = [picture(&old), picture(&new)];
    let (old, new, binary) = match (text(old), text(new)) {
        (Some(o), Some(n)) => (o, n, false),
        _ => (String::new(), String::new(), true),
    };
    let locked = if binary {
        Some(NOT_TEXT)
    } else if !uniform_breaks(&new) {
        Some("it mixes different line endings")
    } else {
        None
    };
    Change {
        path,
        old_path,
        status,
        staged: false,
        old,
        new,
        binary,
        pictures,
        locked,
        print,
        sides: None,
    }
}

/// The same number from one version to the next for the same `parts`, but never 0.
fn print(parts: &[&[u8]]) -> u64 {
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for part in parts {
        // What ends one part and starts the next is not to be mixed up.
        for byte in part.len().to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(PRIME);
        }
        for &byte in *part {
            hash = (hash ^ u64::from(byte)).wrapping_mul(PRIME);
        }
    }
    hash.max(1)
}

fn status(root: &Path) -> io::Result<Head> {
    let args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=all",
    ];
    let mut head = parse(&output(root, &args)?);
    if head.link == Link::None && head.can_publish {
        let remotes = String::from_utf8_lossy(&output(root, &["remote"])?).into_owned();
        let origin = remotes.lines().find(|r| *r == "origin");
        let remote = origin.or(remotes.lines().next());
        head.link = remote.map_or(Link::None, |r| Link::Remote(r.to_owned()));
    }
    Ok(head)
}

/// How a folder is, in short.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glance {
    /// The branch, or none outside a repository or on no branch.
    pub branch: Option<String>,
    /// How many files are not as committed.
    pub changes: usize,
    /// How many commits were not pushed.
    pub ahead: usize,
}

impl Glance {
    fn parse(out: &str) -> Glance {
        let mut glance = Glance::default();
        for line in out.lines() {
            if let Some(branch) = line.strip_prefix("# branch.head ") {
                glance.branch = (branch != "(detached)").then(|| branch.to_owned());
            } else if let Some(counts) = line.strip_prefix("# branch.ab +") {
                let ahead = counts.split(' ').next();
                glance.ahead = ahead.and_then(|n| n.parse().ok()).unwrap_or_default();
            } else if !line.starts_with('#') {
                glance.changes += 1;
            }
        }
        glance
    }
}

/// Looks at `dir` without reading its changes.
pub fn glance(dir: &Path) -> io::Result<Glance> {
    if top(dir)?.is_none() {
        return Ok(Glance::default());
    }
    let args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "--untracked-files=all",
    ];
    let out = output(dir, &args)?;
    Ok(Glance::parse(&String::from_utf8_lossy(&out)))
}

fn text(bytes: Vec<u8>) -> Option<String> {
    if bytes.contains(&0) {
        None
    } else {
        String::from_utf8(bytes).ok()
    }
}

/// How many files of a folder outside Git are listed. Nothing says there which are of no
/// interest, and it may be a whole disk.
pub const FOLDER_LIMIT: usize = 20_000;

/// What there is on disk, by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<String>,
    /// At least those folders that hold none of the files, which don't tell of them.
    pub folders: Vec<String>,
    /// What Git ignores, with a folder of which it ignores everything standing for all in it.
    pub ignored: Paths,
}

/// Some files and folders, sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paths {
    pub files: Vec<String>,
    pub folders: Vec<String>,
}

impl Paths {
    pub fn sort(&mut self) {
        self.files.sort_unstable();
        self.folders.sort_unstable();
    }
}

/// Every file and folder on disk, sorted: tracked and untracked ones, and apart from them ignored
/// ones, in a Git repository, or all in another folder, up to [`FOLDER_LIMIT`] of each.
pub fn list(root: &Path, git: bool) -> io::Result<Listing> {
    if !git {
        return folder(root);
    }
    std::thread::scope(|scope| {
        let place = Place::here();
        let folders = place.clone();
        let folders = scope.spawn(|| folders.with(|| untracked_folders(root)));
        let ignored = scope.spawn(|| place.with(|| ignored(root)));
        let (files, gone) = files_and_gone(root)?;
        let ignored = ignored.join().expect("no panic")?;
        let mut folders = folders.join().expect("no panic")?;
        folders.extend(emptied_folders(root, &gone));
        folders.sort_unstable();
        folders.dedup();
        folders.truncate(FOLDER_LIMIT);
        Ok(Listing {
            files,
            folders,
            ignored,
        })
    })
}

/// Only the files of [`list`].
pub fn files(root: &Path, git: bool) -> io::Result<Vec<String>> {
    if !git {
        return Ok(folder(root)?.files);
    }
    Ok(files_and_gone(root)?.0)
}

/// The paths that `git ls-files` lists, each once and in order.
fn listed(root: &Path, args: &[&str]) -> io::Result<Vec<String>> {
    let out = output(root, &[&["ls-files", "-z"], args].concat())?;
    let mut paths: Vec<String> = out
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    // Git gives each kind in order, so there is mostly nothing to do.
    if paths
        .windows(2)
        .any(|pair| pair[0].as_str() >= pair[1].as_str())
    {
        paths.sort_unstable();
        paths.dedup();
    }
    Ok(paths)
}

/// The files on disk, and those that Git tracks but are no longer there.
fn files_and_gone(root: &Path) -> io::Result<(Vec<String>, Vec<String>)> {
    let gone = listed(root, &["--deleted"])?;
    let mut all = listed(root, &["--cached", "--others", "--exclude-standard"])?;
    if !gone.is_empty() {
        let mut next = 0;
        all.retain(|path| {
            while next < gone.len() && gone[next].as_str() < path.as_str() {
                next += 1;
            }
            next == gone.len() || gone[next].as_str() != path.as_str()
        });
    }
    Ok((all, gone))
}

/// The folders on disk that held the files in `gone`. Git takes them for tracked until that is
/// staged, so it doesn't list them even when nothing is left in them.
fn emptied_folders(root: &Path, gone: &[String]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut missing = BTreeSet::new();
    for path in gone {
        // From the outside in, as nothing in a link to a folder is part of the repository.
        for (end, _) in path.match_indices('/') {
            let folder = &path[..end];
            if found.contains(folder) {
                continue;
            }
            if missing.contains(folder) {
                break;
            }
            if !fs::symlink_metadata(root.join(folder)).is_ok_and(|m| m.is_dir()) {
                missing.insert(folder);
                break;
            }
            found.insert(folder.to_owned());
        }
    }
    found
}

/// The folders that hold nothing tracked, and are not ignored. Git knows only the outermost ones,
/// so those inside are looked up here.
fn untracked_folders(root: &Path) -> io::Result<Vec<String>> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--directory",
        "--exclude-standard",
    ];
    let out = output(root, &args)?;
    let mut level: Vec<String> = out
        .split(|b| *b == 0)
        .filter_map(|p| p.strip_suffix(b"/"))
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    let mut found = Vec::new();
    while !level.is_empty() && found.len() < FOLDER_LIMIT {
        let mut inside = Vec::new();
        let mut kept = Vec::with_capacity(level.len());
        for folder in std::mem::take(&mut level) {
            let path = root.join(&folder);
            // Git lists another repository in this one by itself, and says nothing of what
            // is in it.
            if path.join(".git").exists() {
                continue;
            }
            // It may be gone by now, or closed to us.
            let entries = fs::read_dir(&path).into_iter().flatten();
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    inside.push(format!("{folder}/{}", entry.file_name().to_string_lossy()));
                }
            }
            kept.push(folder);
        }
        found.append(&mut kept);
        if !inside.is_empty() {
            let ignored: BTreeSet<String> = git::ignored(root, &inside)?.into_iter().collect();
            inside.retain(|folder| !ignored.contains(folder));
        }
        level = inside;
    }
    found.truncate(FOLDER_LIMIT);
    found.sort_unstable();
    Ok(found)
}

/// What is in and under `root`, that nearest to it first when there is too much.
fn folder(root: &Path) -> io::Result<Listing> {
    let mut found = Vec::new();
    let mut seen = Vec::new();
    let mut folders = std::collections::VecDeque::from([String::new()]);
    while let Some(folder) = folders.pop_front() {
        let entries = match fs::read_dir(root.join(&folder)) {
            Ok(entries) => entries,
            // Some of what is further down may be closed to us.
            Err(_) if !folder.is_empty() => continue,
            Err(e) => return Err(e),
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if folder.is_empty() {
                name.clone()
            } else {
                format!("{folder}/{name}")
            };
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && name != ".git" => folders.push_back(path),
                Ok(kind) if !kind.is_dir() && name != ".DS_Store" => found.push(path),
                _ => {}
            }
        }
        if !folder.is_empty() {
            seen.push(folder);
        }
        if found.len() >= FOLDER_LIMIT || seen.len() >= FOLDER_LIMIT {
            break;
        }
    }
    found.truncate(FOLDER_LIMIT);
    found.sort_unstable();
    seen.sort_unstable();
    Ok(Listing {
        files: found,
        folders: seen,
        ignored: Paths::default(),
    })
}

/// Whether what is called `name` is of no interest to anyone.
fn is_noise(name: &str) -> bool {
    matches!(name, ".DS_Store" | ".git")
}

/// What Git ignores, but not what is in a folder that is ignored as a whole.
fn ignored(root: &Path) -> io::Result<Paths> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--directory",
        "--exclude-standard",
    ];
    let out = output(root, &args)?;
    let paths = out.split(|b| *b == 0).filter(|p| !p.is_empty());
    let mut paths: Vec<_> = paths
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    if paths
        .windows(2)
        .any(|pair| pair[0].as_str() >= pair[1].as_str())
    {
        paths.sort_unstable();
    }
    let mut found = Paths::default();
    let mut paths = paths.into_iter().peekable();
    while let Some(path) = paths.next() {
        if path.ends_with('/') {
            // Git also names a folder that merely holds nothing else, with what is in it.
            let named_with_contents = paths
                .peek()
                .is_some_and(|next| next.starts_with(path.as_str()));
            if !named_with_contents {
                found.folders.push(path[..path.len() - 1].to_owned());
            }
        } else if !is_noise(path.rsplit('/').next().unwrap_or(path.as_str())) {
            found.files.push(path);
        }
    }
    found.files.truncate(FOLDER_LIMIT);
    found.folders.truncate(FOLDER_LIMIT);
    found.sort();
    Ok(found)
}

/// What is right in `folder`, by its path in `root`.
pub fn look_in(root: &Path, folder: &str) -> io::Result<Paths> {
    let mut found = Paths::default();
    for entry in fs::read_dir(root.join(folder))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_noise(&name) {
            continue;
        }
        let path = format!("{folder}/{name}");
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            found.folders.push(path);
        } else {
            found.files.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// A file's text, and why it must not be edited, if so.
pub fn read(path: &Path) -> io::Result<(String, Option<&'static str>)> {
    let link = fs::symlink_metadata(path)?.is_symlink();
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("it is not a regular file"));
    }
    let text = text(fs::read(path)?).ok_or_else(|| io::Error::other(NOT_TEXT))?;
    let locked = if link {
        Some("it is a symbolic link")
    } else if !uniform_breaks(&text) {
        Some("it mixes different line endings")
    } else {
        None
    };
    Ok((text, locked))
}

/// Whether every line ends the same way. The editor writes one kind of line break, so saving a
/// file that mixes them would change lines nobody touched.
fn uniform_breaks(text: &str) -> bool {
    let bytes = text.as_bytes();
    if !text.contains('\r') {
        return true;
    }
    let mut lf = false;
    let mut crlf = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if bytes.get(i + 1) != Some(&b'\n') || lf {
                    return false;
                }
                crlf = true;
                i += 2;
            }
            b'\n' => {
                if crlf {
                    return false;
                }
                lf = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    true
}

/// Says that a file is not as it was when it was read.
pub fn changed_meanwhile() -> io::Error {
    io::Error::other("Something else has changed the file since it was shown.")
}

#[derive(Debug)]
pub enum SaveError {
    /// The file no longer holds the text it was loaded with, or is gone.
    Changed,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        SaveError::Io(e)
    }
}

/// An external program may have saved the same text without a corresponding
/// change listed by Git. Check the draft without following links.
pub fn already_saved(path: &Path, text: &str) -> bool {
    use rustix::fs::{Mode, OFlags, open};
    use std::io::Read;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let Ok(fd) = open(path, flags, Mode::empty()) else {
        return false;
    };
    let f = fs::File::from(fd);
    if !f
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() == text.len() as u64)
    {
        return false;
    }
    let mut bytes = Vec::new();
    f.take(text.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .is_ok()
        && bytes == text.as_bytes()
}

/// Finish writing beside the destination before exposing any of the new text.
/// Reserve our own name so that a left-over temporary file is never reused.
fn write_whole(
    path: &Path,
    existing: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let (temp, file) = loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_file_name(format!(".beak-{}-{n}.tmp", std::process::id()));
        if temp == path {
            continue;
        }
        match fs::File::create_new(&temp) {
            Ok(f) => break (temp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let finish = || {
        let mut f = if existing {
            // Keep permissions and other attributes. Reopen with those permissions.
            drop(file);
            fs::copy(path, &temp)?;
            fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&temp)?
        } else {
            file
        };
        write(&mut f)?;
        sync(&f)?;
        if existing {
            fs::rename(&temp, path)
        } else {
            // A file may have appeared while the new one was being written.
            Ok(renameat_with(
                CWD,
                &temp,
                CWD,
                path,
                RenameFlags::NOREPLACE,
            )?)
        }
    };
    finish().inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Replaces the contents of the regular file at `path` with `new`, whole or not at all.
///
/// With `expected`, fails with [`SaveError::Changed`] unless the file still holds that text.
/// Without it, a file that is gone is made again.
pub fn save(path: &Path, expected: Option<&str>, new: &str) -> Result<(), SaveError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return match expected {
                Some(_) => Err(SaveError::Changed),
                None => Ok(write_whole(path, false, |f| f.write_all(new.as_bytes()))?),
            };
        }
        Err(e) => return Err(e.into()),
    };
    // Renaming over a symlink would replace the link, and writing through it another file.
    if !meta.is_file() {
        return Err(io::Error::other("not a regular file").into());
    }
    if let Some(expected) = expected
        && fs::read(path)? != expected.as_bytes()
    {
        return Err(SaveError::Changed);
    }
    Ok(write_whole(path, true, |f| f.write_all(new.as_bytes()))?)
}

/// Has `file` written to the disk. On macOS the standard library asks the drive to empty its own
/// cache too, which network volumes refuse, so those are asked for a plain `fsync`.
fn sync(file: &fs::File) -> io::Result<()> {
    use rustix::io::Errno;
    file.sync_all().or_else(|e| match Errno::from_io_error(&e) {
        Some(Errno::NOTSUP | Errno::OPNOTSUPP | Errno::NOTTY | Errno::INVAL) => {
            Ok(rustix::fs::fsync(file)?)
        }
        _ => Err(e),
    })
}

/// An unread version has no content stamp. Two such versions can differ.
fn require_known<'a>(changes: impl IntoIterator<Item = &'a ChangeStamp>) -> io::Result<()> {
    if let Some(c) = changes.into_iter().find(|c| c.print == 0) {
        let why = c.locked.unwrap_or("the contents are unknown");
        return Err(io::Error::other(format!(
            "Beak cannot check {} for changes because {why}.",
            c.path
        )));
    }
    Ok(())
}

/// Re-read just the selected side, normalizing tree order to Git path order.
fn check_paths(root: &Path, expected: &[ChangeStamp]) -> io::Result<()> {
    if expected.is_empty() {
        return Ok(());
    }
    require_known(expected)?;
    let staged = expected[0].staged;
    let paths: BTreeSet<_> = expected
        .iter()
        .flat_map(|c| [Some(c.path.as_str()), c.before.as_deref()])
        .flatten()
        .collect();
    let fresh = snapshot_if(root, Compare::Stages, |e| {
        // Unstaging a rename resets both names. A replacement path can
        // itself be a directory of newly staged files.
        paths.contains(e.path.as_str())
            || (staged
                && e.path
                    .match_indices('/')
                    .any(|(i, _)| paths.contains(&e.path[..i])))
    })?;
    let mut ordered: Vec<_> = expected.iter().collect();
    ordered.sort_by_key(|c| &c.path);
    if fresh
        .changes
        .iter()
        .filter(|c| c.staged == staged)
        .map(Change::stamp)
        .ne(ordered.into_iter().cloned())
    {
        return Err(changed_meanwhile());
    }
    Ok(())
}

/// Whether the working tree holds what `change` says, as far as that is known.
fn is_still(root: &Path, change: &Change) -> io::Result<bool> {
    let path = root.join(&change.path);
    if change.status == Status::Deleted {
        return Ok(fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
    }
    if change.binary && change.pictures[1].is_none() {
        return Ok(true);
    }
    // An empty file and a file that has disappeared both read as zero bytes.
    let contents =
        worktree(&path).map_err(|why| io::Error::other(format!("{}: {why}", change.path)))?;
    let was_regular = change.locked != Some("it is not a regular file");
    if matches!(contents, Contents::Regular(_)) != was_regular {
        return Ok(false);
    }
    let (Contents::Regular(now) | Contents::Other(now)) = contents;
    Ok(match &change.pictures[1] {
        _ if !change.binary => now == change.new.as_bytes(),
        Some(picture) => now == **picture,
        None => true,
    })
}

/// How large a file may be for its changes to be shown. All of them are in memory.
const MOST: u64 = 50 << 20;

/// What is at a path, as Git would store it.
#[derive(Debug, PartialEq)]
enum Contents {
    Regular(Vec<u8>),
    /// Where a symbolic link goes, or nothing.
    Other(Vec<u8>),
}

/// What is at `path`, or why that can't be shown.
fn worktree(path: &Path) -> Result<Contents, &'static str> {
    let closed = "it can\u{2019}t be read";
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        // Deleted between `git status` and now.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Contents::Other(Vec::new())),
        Err(_) => return Err(closed),
    };
    if meta.is_symlink() {
        let target = fs::read_link(path).map_err(|_| closed)?;
        let target = target.to_string_lossy().into_owned();
        Ok(Contents::Other(target.into_bytes()))
    } else if meta.is_dir() {
        // Git may report a nested repository as one untracked directory.
        // Its contents cannot be verified from an empty byte string.
        Err("it is a folder")
    } else if !meta.is_file() {
        // To read from a pipe would wait for someone to write to it.
        Ok(Contents::Other(Vec::new()))
    } else if meta.len() > MOST {
        Err("it is too large to show")
    } else {
        fs::read(path).map(Contents::Regular).map_err(|_| closed)
    }
}

#[derive(Debug, PartialEq)]
struct Entry {
    path: String,
    old_path: Option<String>,
    /// From the last commit to the working tree, which may be the same.
    status: Option<Status>,
    /// From the last commit to what is staged.
    staged: Option<Status>,
    /// From what is staged to the working tree.
    unstaged: Option<Status>,
    /// Whether we and they still have it, if it is in conflict.
    sides: Option<[bool; 2]>,
}

struct Head {
    branch: String,
    link: Link,
    /// Whether there is a branch with a commit.
    can_publish: bool,
    entries: Vec<Entry>,
}

fn parse(out: &[u8]) -> Head {
    let mut branch = String::new();
    let mut link = Link::None;
    let mut can_publish = true;
    let mut entries = Vec::new();
    let mut fields = out.split(|b| *b == 0).map(String::from_utf8_lossy);
    while let Some(f) = fields.next() {
        if let Some(b) = f.strip_prefix("# branch.head ") {
            can_publish &= b != "(detached)";
            branch = b.to_owned();
            continue;
        }
        if f == "# branch.oid (initial)" {
            can_publish = false;
        } else if let Some(name) = f.strip_prefix("# branch.upstream ") {
            link = Link::Upstream {
                name: name.to_owned(),
                ahead: 0,
                behind: 0,
                gone: true,
            };
        } else if let Some(counts) = f.strip_prefix("# branch.ab ")
            && let Link::Upstream {
                ahead,
                behind,
                gone,
                ..
            } = &mut link
        {
            let mut counts = counts.split(' ').map(|n| n[1..].parse().unwrap_or(0));
            *ahead = counts.next().unwrap_or(0);
            *behind = counts.next().unwrap_or(0);
            *gone = false;
        }
        let (kind, rest) = f.split_once(' ').unwrap_or((&f, ""));
        // Fields before the path in porcelain v2: 7 for ordinary, 8 renamed, 9 unmerged.
        let path = |skip: usize| {
            rest.splitn(skip + 1, ' ')
                .nth(skip)
                .unwrap_or("")
                .to_owned()
        };
        let part = |at: usize| match rest.as_bytes().get(at) {
            Some(b'A') => Some(Status::Added),
            Some(b'D') => Some(Status::Deleted),
            Some(b'R') => Some(Status::Renamed),
            Some(b'.') | None => None,
            Some(_) => Some(Status::Modified),
        };
        let (staged, unstaged) = (part(0), part(1));
        entries.push(match kind {
            "1" => Entry {
                path: path(7),
                old_path: None,
                status: match (staged, unstaged) {
                    // Added, then deleted: there is nothing to compare.
                    (Some(Status::Added), Some(Status::Deleted)) => None,
                    (Some(Status::Added), _) | (None, Some(Status::Added)) => Some(Status::Added),
                    (Some(Status::Deleted), _) | (_, Some(Status::Deleted)) => {
                        Some(Status::Deleted)
                    }
                    _ => Some(Status::Modified),
                },
                staged,
                unstaged,
                sides: None,
            },
            "2" => Entry {
                path: path(8),
                old_path: Some(fields.next().unwrap_or_default().into_owned()),
                status: Some(Status::Renamed),
                staged,
                unstaged,
                sides: None,
            },
            "u" => Entry {
                path: path(9),
                old_path: None,
                status: Some(Status::Modified),
                staged: None,
                unstaged: Some(Status::Conflicted),
                // Of these, "AU" is one that only we have, and "UD" one that they deleted.
                sides: Some(match &rest[..2.min(rest.len())] {
                    "DD" => [false, false],
                    "AU" | "UD" => [true, false],
                    "UA" | "DU" => [false, true],
                    _ => [true, true],
                }),
            },
            "?" => Entry {
                path: rest.to_owned(),
                old_path: None,
                status: Some(Status::Untracked),
                staged: None,
                unstaged: Some(Status::Untracked),
                sides: None,
            },
            _ => continue,
        });
    }
    Head {
        branch,
        link,
        can_publish,
        entries,
    }
}

/// The contents of files in Git's store, by name: `HEAD:path`, or `:path` for what is staged.
struct Blobs {
    out: Vec<u8>,
    places: BTreeMap<String, (usize, usize)>,
}

impl Blobs {
    fn get(&self, name: Option<String>) -> Vec<u8> {
        let Some((from, to)) = name.and_then(|name| self.places.get(&name).copied()) else {
            return Vec::new();
        };
        self.out[from..to].to_vec()
    }

    /// Reads them all through one Git process. Those that don't exist read as empty.
    fn read(root: &Path, names: Vec<String>) -> io::Result<Blobs> {
        let wanted: Vec<&str> = names.iter().map(String::as_str).collect();
        let (out, ranges) = read_blobs(root, &wanted)?;
        drop(wanted);
        let mut places = BTreeMap::new();
        for (name, range) in names.into_iter().zip(ranges) {
            if let Some(range) = range {
                places.insert(name, range);
            }
        }
        Ok(Blobs { out, places })
    }
}

/// Reads the contents named by `names`, in order, as places in the returned output.
type BlobRanges = Vec<Option<(usize, usize)>>;

fn read_blobs(root: &Path, names: &[&str]) -> io::Result<(Vec<u8>, BlobRanges)> {
    if names.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut ask = git(root);
    ask.args(["cat-file", "--batch", "-z"]);
    let cap: usize = names.iter().map(|name| name.len() + 1).sum();
    let mut request = Vec::with_capacity(cap);
    for name in names {
        request.extend_from_slice(name.as_bytes());
        request.push(0);
    }
    let (said, written) = run::run(&mut ask, &request)?;
    written?;
    let out = said.stdout;

    let mut places = Vec::with_capacity(names.len());
    let mut rest = &out[..];
    let mut at = 0usize;
    for &name in names {
        // What is missing is answered by its name, which may hold a line break.
        if rest.starts_with(name.as_bytes()) && rest[name.len()..].starts_with(b" missing\n") {
            let step = name.len() + b" missing\n".len();
            rest = &rest[step..];
            at += step;
            places.push(None);
            continue;
        }
        let Some(end) = rest.iter().position(|b| *b == b'\n') else {
            break;
        };
        let header = &rest[..end];
        let body = &rest[end + 1..];
        let mut words = header.rsplit(|b| *b == b' ');
        let size = words
            .next()
            .and_then(|word| std::str::from_utf8(word).ok())
            .and_then(|word| word.parse::<usize>().ok());
        let Some(size) = size.filter(|size| *size < body.len()) else {
            return Err(io::Error::other(format!(
                "Git answered {}",
                String::from_utf8_lossy(header)
            )));
        };
        if words.next() == Some(&b"blob"[..]) {
            places.push(Some((at + end + 1, at + end + 1 + size)));
        } else {
            places.push(None);
        }
        rest = &body[size + 1..];
        at += end + 1 + size + 1;
    }
    places.resize(names.len(), None);
    Ok((out, places))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glances() {
        let out = "# branch.oid 1\n# branch.head a b\n# branch.upstream o/a\n# branch.ab +2 -1\n\
                   1 .M N... 1 1 1 a a x\n? new\n";
        let glance = Glance::parse(out);
        assert_eq!(glance.branch.as_deref(), Some("a b"));
        assert_eq!((glance.changes, glance.ahead), (2, 2));
        assert_eq!(
            Glance::parse("# branch.head (detached)\n"),
            Glance::default()
        );
    }

    pub(crate) fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success(), "git {args:?}");
    }

    #[test]
    fn reads_every_kind_of_change() {
        let dir = std::env::temp_dir().join(format!("repo-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub dir")).unwrap();
        run(&dir, &["init", "-q", "-b", "trunk"]);
        fs::write(dir.join("sub dir/ä file.txt"), "one\n").unwrap();
        fs::write(dir.join("gone.txt"), "bye\n").unwrap();
        fs::write(dir.join("before.txt"), "same contents, moved\n").unwrap();
        fs::write(dir.join("image.bin"), [0u8, 1]).unwrap();
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-qm", "first"]);
        fs::write(dir.join("sub dir/ä file.txt"), "two\n").unwrap();
        fs::remove_file(dir.join("gone.txt")).unwrap();
        run(&dir, &["mv", "before.txt", "after.txt"]);
        fs::write(dir.join("image.bin"), [0u8, 2]).unwrap();
        fs::write(dir.join("staged.txt"), "staged\n").unwrap();
        run(&dir, &["add", "staged.txt"]);
        fs::write(dir.join("new.txt"), "new\n").unwrap();

        let s = snapshot(&dir.join("sub dir"), Compare::Head).unwrap();
        assert!(s.git);
        let files = list(&s.root, true).unwrap().files;
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(s.branch, "trunk");
        assert_eq!(
            files,
            [
                "after.txt",
                "image.bin",
                "new.txt",
                "staged.txt",
                "sub dir/ä file.txt"
            ]
        );
        let got: Vec<_> = s
            .changes
            .iter()
            .map(|c| (&*c.path, c.status, &*c.old, &*c.new, c.binary))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "after.txt",
                    Status::Renamed,
                    "same contents, moved\n",
                    "same contents, moved\n",
                    false
                ),
                ("gone.txt", Status::Deleted, "bye\n", "", false),
                ("image.bin", Status::Modified, "", "", true),
                ("new.txt", Status::Untracked, "", "new\n", false),
                ("staged.txt", Status::Added, "", "staged\n", false),
                (
                    "sub dir/ä file.txt",
                    Status::Modified,
                    "one\n",
                    "two\n",
                    false
                ),
            ]
        );
    }

    #[test]
    fn a_failed_save_never_publishes_partial_text() {
        let dir = std::env::temp_dir().join(format!("repo-partial-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("buffer");
        for existing in [false, true] {
            if existing {
                fs::write(&file, "original").unwrap();
            }
            let result = write_whole(&file, existing, |f| {
                f.write_all(b"first bytes")?;
                Err(io::Error::other("write interrupted"))
            });
            assert!(result.is_err());
            assert_eq!(fs::read_dir(&dir).unwrap().count(), usize::from(existing));
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "original");
        fs::remove_file(&file).unwrap();
        let result = write_whole(&file, false, |f| {
            fs::write(&file, "arrived meanwhile")?;
            f.write_all(b"draft")
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&file).unwrap(), "arrived meanwhile");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saves_only_over_the_text_it_was_given() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("repo-save-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("run.sh");
        fs::write(&file, "one\r\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();

        save(&file, Some("one\r\n"), "two\r\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two\r\n");
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o755
        );

        let stale = save(&file, Some("one\r\n"), "three\n");
        assert!(matches!(stale, Err(SaveError::Changed)));
        assert_eq!(fs::read_to_string(&file).unwrap(), "two\r\n");
        save(&file, None, "three\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "three\n");

        let link = dir.join("link");
        std::os::unix::fs::symlink("run.sh", &link).unwrap();
        let locked = Some("it is a symbolic link");
        assert_eq!(read(&link).unwrap(), ("three\n".to_owned(), locked));
        assert_eq!(read(&file).unwrap(), ("three\n".to_owned(), None));
        assert!(read(&dir).is_err());
        assert!(matches!(save(&link, None, "four\n"), Err(SaveError::Io(_))));
        assert_eq!(fs::read_to_string(&file).unwrap(), "three\n");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());

        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(matches!(save(&file, None, "five\n"), Err(SaveError::Io(_))));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no temporary file");

        let gone = save(&dir.join("gone"), Some(""), "x");
        assert!(matches!(gone, Err(SaveError::Changed)));
        save(&dir.join("gone"), None, "x").unwrap();
        assert_eq!(fs::read_to_string(dir.join("gone")).unwrap(), "x");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_a_folder_outside_git() {
        let dir = std::env::temp_dir().join(format!("repo-folder-{}", std::process::id()));
        fs::create_dir_all(dir.join("b/c")).unwrap();
        fs::create_dir_all(dir.join("empty/too")).unwrap();
        for name in ["z", "b/c/d", "b/a", ".DS_Store"] {
            fs::write(dir.join(name), "x").unwrap();
        }
        let s = snapshot(&dir, Compare::Stages).unwrap();
        let Listing { files, folders, .. } = list(&s.root, s.git).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(!s.git && s.changes.is_empty());
        assert!(s.name.starts_with("repo-folder-"));
        assert_eq!(files, ["b/a", "b/c/d", "z"]);
        assert_eq!(folders, ["b", "b/c", "empty", "empty/too"]);
        assert!(snapshot(&dir, Compare::Stages).is_err());
    }

    #[test]
    fn lists_folders_without_files_in_git() {
        let dir = std::env::temp_dir().join(format!("repo-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for folder in [
            "tracked/empty",
            "new/empty/deep",
            "new/out/deep",
            "out/deep",
            "other",
        ] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        run(&dir, &["init", "-q"]);
        run(&dir.join("other"), &["init", "-q"]);
        fs::write(dir.join(".gitignore"), "out/\n").unwrap();
        fs::write(dir.join("tracked/file"), "x").unwrap();
        fs::write(dir.join("new/file"), "x").unwrap();
        run(&dir, &["add", "tracked"]);
        let listing = list(&dir, true).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            listing.folders,
            ["new", "new/empty", "new/empty/deep", "tracked/empty"]
        );
        assert_eq!(listing.ignored.folders, ["new/out", "out"]);
    }

    #[test]
    fn lists_what_git_ignores_apart() {
        let dir = std::env::temp_dir().join(format!("repo-ignored-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for folder in ["out/deep", "only/here", "tracked"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in [
            "out/a",
            "out/deep/b",
            "only/here/.env",
            "tracked/.env",
            "tracked/file",
            ".DS_Store",
        ] {
            fs::write(dir.join(file), "x").unwrap();
        }
        fs::write(dir.join(".gitignore"), "out/\n.env\n.DS_Store\n").unwrap();
        run(&dir, &["init", "-q"]);
        run(&dir, &["add", "."]);
        let listing = list(&dir, true).unwrap();
        let inside = look_in(&dir, "out").unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(listing.files, [".gitignore", "tracked/file"]);
        // `only` is not ignored itself.
        assert_eq!(listing.folders, ["only", "only/here"]);
        assert_eq!(listing.ignored.files, ["only/here/.env", "tracked/.env"]);
        assert_eq!(listing.ignored.folders, ["out"]);
        assert_eq!(
            (inside.files, inside.folders),
            (vec!["out/a".to_owned()], vec!["out/deep".to_owned()])
        );
    }

    #[test]
    fn lists_folders_whose_tracked_files_are_gone() {
        let dir = std::env::temp_dir().join(format!("repo-emptied-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for folder in ["docs", "a/b", "removed", "linked", "elsewhere"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
            fs::write(dir.join(folder).join("file"), "x").unwrap();
        }
        run(&dir, &["init", "-q"]);
        run(&dir, &["add", "."]);
        for folder in ["docs", "a/b"] {
            fs::remove_file(dir.join(folder).join("file")).unwrap();
        }
        fs::remove_dir_all(dir.join("removed")).unwrap();
        fs::remove_dir_all(dir.join("linked")).unwrap();
        fs::create_dir(dir.join("target")).unwrap();
        std::os::unix::fs::symlink("target", dir.join("linked")).unwrap();
        let before = list(&dir, true).unwrap();
        run(&dir, &["add", "-A"]);
        let staged = list(&dir, true).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before.folders, ["a", "a/b", "docs", "target"]);
        assert_eq!(staged.folders, before.folders);
    }

    #[test]
    fn finds_mixed_line_breaks() {
        for even in ["", "a", "a\nb", "a\n", "a\r\nb\r\n", "a\r\nb"] {
            assert!(uniform_breaks(even), "{even:?}");
        }
        for mixed in ["a\r\nb\n", "a\rb", "a\nb\r", "a\r\r\n"] {
            assert!(!uniform_breaks(mixed), "{mixed:?}");
        }
    }

    #[test]
    fn shows_the_rest_when_a_file_cannot_be_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("repo-closed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q"]);
        for name in ["closed", "fine", "pipe"] {
            fs::write(dir.join(name), "one\n").unwrap();
        }
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-qm", "all"]);
        for name in ["closed", "fine", "new"] {
            fs::write(dir.join(name), "two\n").unwrap();
        }
        // Takes no room on the disk.
        let large = fs::File::create(dir.join("large")).unwrap();
        large.set_len(MOST + 1).unwrap();
        fs::remove_file(dir.join("pipe")).unwrap();
        let pipe = Command::new("mkfifo").arg(dir.join("pipe")).status();
        assert!(pipe.unwrap().success());
        let close = |name: &str, mode| {
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        close("closed", 0);
        close("new", 0);
        let changes = snapshot(&dir, Compare::Stages).unwrap().changes;
        let of = |name: &str| changes.iter().find(|c| c.path == name).unwrap();
        for (name, why) in [
            ("closed", "it can\u{2019}t be read"),
            ("new", "it can\u{2019}t be read"),
            ("large", "it is too large to show"),
        ] {
            let c = of(name);
            assert_eq!((c.binary, c.locked), (true, Some(why)), "{name}");
            assert!(c.old.is_empty() && c.new.is_empty());
        }
        let fine = of("fine");
        assert_eq!((&*fine.old, &*fine.new), ("one\n", "two\n"));
        assert_eq!(fine.locked, None);
        assert!(changes.iter().all(|c| c.path != "pipe" || c.new.is_empty()));
        // One unread file prevents even a partial discard.
        assert!(git::discard(&dir, &[fine.clone(), of("closed").clone()], &[]).is_err());
        close("closed", 0o600);
        for name in ["fine", "closed"] {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "two\n");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshots_staged_unstaged_ignored_and_binary_files() {
        let dir = std::env::temp_dir().join(format!("repo-optimized-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q", "-b", "trunk"]);
        fs::write(dir.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(dir.join("both.txt"), "one\n").unwrap();
        fs::write(dir.join("before.txt"), "moved\n").unwrap();
        fs::write(dir.join("gone.txt"), "bye\n").unwrap();
        fs::write(dir.join("empty.txt"), "").unwrap();
        fs::write(dir.join("bin.dat"), [0u8, 1]).unwrap();
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-qm", "first"]);

        fs::write(dir.join("both.txt"), "two\n").unwrap();
        run(&dir, &["add", "both.txt"]);
        fs::write(dir.join("both.txt"), "three\n").unwrap();
        run(&dir, &["mv", "before.txt", "after.txt"]);
        fs::remove_file(dir.join("gone.txt")).unwrap();
        run(&dir, &["add", "-A", "gone.txt"]);
        fs::write(dir.join("bin.dat"), [0u8, 2]).unwrap();
        fs::write(dir.join("ignored.txt"), "ignored\n").unwrap();
        fs::write(dir.join("new.txt"), "").unwrap();

        let changes = snapshot(&dir, Compare::Stages).unwrap().changes;
        fs::remove_dir_all(&dir).unwrap();
        assert!(changes.iter().all(|c| c.path != "ignored.txt"));
        let of = |path: &str, staged: bool| {
            changes
                .iter()
                .find(|c| c.path == path && c.staged == staged)
                .unwrap()
        };
        let staged = of("both.txt", true);
        assert_eq!(
            (&*staged.old, &*staged.new, staged.status, staged.locked),
            ("one\n", "two\n", Status::Modified, Some("it is staged"))
        );
        let unstaged = of("both.txt", false);
        assert_eq!(
            (
                &*unstaged.old,
                &*unstaged.new,
                unstaged.status,
                unstaged.locked
            ),
            ("two\n", "three\n", Status::Modified, None)
        );
        let renamed = of("after.txt", true);
        assert_eq!(
            (
                &*renamed.old,
                &*renamed.new,
                renamed.status,
                renamed.old_path.as_deref(),
                renamed.locked
            ),
            (
                "moved\n",
                "moved\n",
                Status::Renamed,
                Some("before.txt"),
                Some("it is staged")
            )
        );
        let deleted = of("gone.txt", true);
        assert_eq!(
            (&*deleted.old, &*deleted.new, deleted.status, deleted.locked),
            ("bye\n", "", Status::Deleted, Some("it is staged"))
        );
        let binary = of("bin.dat", false);
        assert!(binary.binary);
        assert_eq!(binary.locked, Some(NOT_TEXT));
        assert!(binary.old.is_empty() && binary.new.is_empty());
        assert_ne!(binary.print, 0);
        let new = of("new.txt", false);
        assert_eq!(
            (&*new.old, &*new.new, new.status, new.binary, new.print != 0),
            ("", "", Status::Untracked, false, true)
        );
    }

    #[test]
    fn uniform_breaks_matches_reference() {
        fn reference(text: &str) -> bool {
            let count = |s: &str| text.matches(s).count();
            let crlf = count("\r\n");
            count("\r") == crlf && (crlf == 0 || count("\n") == crlf)
        }
        let mut cases = vec![String::new()];
        for _ in 0..4 {
            let mut next = Vec::new();
            for case in &cases {
                for ch in ["a", "\r", "\n"] {
                    next.push(format!("{case}{ch}"));
                }
            }
            cases.extend(next);
        }
        for case in &cases {
            assert_eq!(uniform_breaks(case), reference(case), "{case:?}");
        }
        for extra in ["ä\r\nβ\n", "a\r\nb\r\n", "a\rb", "\r", "\n", "\r\n"] {
            assert_eq!(uniform_breaks(extra), reference(extra), "{extra:?}");
        }
    }

    #[test]
    fn prints_one_number_for_whole_parts() {
        fn reference(parts: &[&[u8]]) -> u64 {
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            let mut add = |b: u8| hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            for part in parts {
                part.len().to_le_bytes().into_iter().for_each(&mut add);
                part.iter().copied().for_each(&mut add);
            }
            hash.max(1)
        }
        let check = |parts: &[&[u8]]| assert_eq!(print(parts), reference(parts));
        check(&[]);
        check(&[&b"a"[..], &b"bc"[..]]);
        check(&[&b"ab"[..], &b"c"[..]]);
        check(&[&b""[..], &b""[..], &b""[..]]);
        check(&[&b"\0\xff"[..], &b"text\r\n"[..]]);
        assert_ne!(
            print(&[&b"a"[..], &b"bc"[..]]),
            print(&[&b"ab"[..], &b"c"[..]])
        );
        assert_ne!(print(&[]), 0);
    }
}
