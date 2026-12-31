//! What the viewers ask Git to do, and the history it keeps.
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Blobs, Change, Link, Status, change, env, git, output, output_of};

/// Runs Git with `input`, and fails with what it says if it fails.
pub(crate) fn run(root: &Path, args: &[&str], input: &[u8]) -> io::Result<()> {
    finish(&mut command(root, args), input)
}

pub(crate) fn command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        // A path is that path, whatever characters are in it.
        .arg("--literal-pathspecs")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    env::apply(&mut command);
    command
}

fn finish(command: &mut Command, input: &[u8]) -> io::Result<()> {
    finish_with(command, input).map(drop)
}

/// Runs `command` with `input`, and returns what it writes.
pub(crate) fn finish_with(command: &mut Command, input: &[u8]) -> io::Result<Vec<u8>> {
    let (out, written) = crate::run::run(command, input)?;
    if out.status.success() {
        return written.map(|()| out.stdout);
    }
    // Hooks may report on either.
    let said = [out.stderr, out.stdout].concat();
    let said = String::from_utf8_lossy(&said).trim().to_owned();
    Err(io::Error::other(if said.is_empty() {
        format!("Git failed with {}", out.status)
    } else {
        said
    }))
}

fn run_on(root: &Path, args: &[&str], paths: &[String]) -> io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let from = ["--pathspec-from-file=-", "--pathspec-file-nul"];
    run(root, &[args, &from].concat(), paths.join("\0").as_bytes())
}

pub fn stage(root: &Path, paths: &[String]) -> io::Result<()> {
    run_on(root, &["add", "-A"], paths)
}

/// Unstage only the versions that were shown. A later addition to the
/// index may be the only copy of that text.
pub fn unstage(root: &Path, shown: &[crate::ChangeStamp]) -> io::Result<()> {
    if shown.iter().any(|c| !c.staged) {
        return Err(crate::changed_meanwhile());
    }
    crate::check_paths(root, shown)?;
    let paths: Vec<_> = shown
        .iter()
        .flat_map(|c| [Some(&c.path), c.before.as_ref()])
        .flatten()
        .cloned()
        .collect();
    run_on(root, &["reset", "-q"], &paths)
}

/// Stages `to` as the text of the file at `path`, whose staged text must still be `from`.
pub fn write_index(root: &Path, path: &str, from: &str, to: &str) -> io::Result<()> {
    let listed = finish_with(
        &mut command(root, &["ls-files", "-s", "-z", "--", path]),
        b"",
    )?;
    let listed = String::from_utf8_lossy(&listed);
    // Its mode, id and stage, which is 0 without a conflict.
    let mut fields = listed.split([' ', '\t']);
    let (mode, id, stage) = (fields.next(), fields.next(), fields.next());
    let (Some(mode), Some(id), Some("0")) = (mode, id, stage) else {
        return Err(crate::changed_meanwhile());
    };
    if finish_with(&mut command(root, &["cat-file", "blob", id]), b"")? != from.as_bytes() {
        return Err(crate::changed_meanwhile());
    }
    let args = ["hash-object", "-w", "--stdin", "--path", path];
    let new = finish_with(&mut command(root, &args), to.as_bytes())?;
    let new = String::from_utf8_lossy(&new);
    let info = format!("{mode},{},{path}", new.trim());
    run(root, &["update-index", "--cacheinfo", &info], b"")
}

/// Has the index call the file or folder at `old` what the disk does now, `new`, with all that is
/// staged and not staged kept. Where case makes no difference, Git doesn't see that by itself.
pub fn recase(root: &Path, old: &str, new: &str) -> io::Result<()> {
    let args = ["ls-files", "-s", "-z", "--", old];
    let listed = finish_with(&mut command(root, &args), b"")?;
    let (mut gone, mut there) = (Vec::new(), Vec::new());
    for entry in listed.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let Some(at) = entry.iter().position(|b| *b == b'\t') else {
            continue;
        };
        // A mode, id and stage, and the path.
        let (what, path) = (&entry[..at], &entry[at + 1..]);
        let Some(rest) = path.strip_prefix(old.as_bytes()) else {
            continue;
        };
        let id = what.split(|b| *b == b' ').nth(1).unwrap_or_default();
        gone.extend([b"0 ", &*vec![b'0'; id.len()], b"\t", path, b"\0"].concat());
        there.extend([what, b"\t", new.as_bytes(), rest, b"\0"].concat());
    }
    if gone.is_empty() {
        return Ok(());
    }
    // The old names first, or they would be taken for the new ones.
    gone.append(&mut there);
    run(root, &["update-index", "-z", "--index-info"], &gone)
}

/// Puts back what is staged, or else committed, in place of `tracked` files, and moves
/// `untracked` ones to the Trash. Check both groups before modifying either.
pub fn discard(
    root: &Path,
    tracked: &[Change],
    untracked: &[crate::ChangeStamp],
) -> io::Result<()> {
    // Check both the working copies and the versions Git would restore.
    let selected: Vec<_> = tracked
        .iter()
        .map(Change::stamp)
        .chain(untracked.iter().cloned())
        .collect();
    crate::check_paths(root, &selected)?;
    for change in tracked {
        if !crate::is_still(root, change)? {
            return Err(io::Error::other(format!(
                "Something else has changed {} since it was shown.",
                change.path
            )));
        }
    }
    let paths: Vec<_> = tracked.iter().map(|c| c.path.clone()).collect();
    run_on(root, &["restore", "--worktree"], &paths)?;
    let files: Vec<_> = untracked.iter().map(|c| c.path.clone()).collect();
    trash(root, &files)
}

/// Moves files and folders to the Trash.
pub fn trash(root: &Path, paths: &[String]) -> io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut trash = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/trash")
    } else {
        let mut gio = Command::new("gio");
        gio.args(["trash", "--"]);
        gio
    };
    let out = trash
        .args(paths.iter().map(|p| root.join(p)))
        .stdin(Stdio::null())
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(io::Error::other(said))
    }
}

/// Runs something that talks to a remote, which may take long.
fn run_remote(root: &Path, args: &[&str]) -> io::Result<()> {
    let mut command = command(root, args);
    // There is nowhere to type a password or a yes: rather fail than wait for one unseen.
    if std::env::var_os("SSH_ASKPASS").is_none() {
        command
            .env("SSH_ASKPASS", "false")
            .env("SSH_ASKPASS_REQUIRE", "force");
    }
    finish(&mut command, b"")
}

pub fn fetch(root: &Path) -> io::Result<()> {
    run_remote(root, &["fetch", "-q"])
}

/// Pushes the branch to where it goes.
pub fn push(root: &Path) -> io::Result<()> {
    run_remote(root, &["push", "-q"])
}

/// Pushes the branch to one of its name on `remote`, and follows that from then on.
pub fn publish(root: &Path, remote: &str) -> io::Result<()> {
    run_remote(root, &["push", "-q", "--set-upstream", remote, "HEAD"])
}

/// Moves the branch on to the one it follows, as last fetched, if it has nothing of its own.
pub fn fast_forward(root: &Path) -> io::Result<()> {
    let head = crate::status(root)?;
    if let Link::Upstream {
        name,
        ahead: 1..,
        behind: 1..,
        ..
    } = head.link
    {
        return Err(io::Error::other(format!(
            "{} and {name} both have commits that the other lacks. In a terminal, \
             \u{201c}git pull --rebase\u{201d} puts yours after the others, and \
             \u{201c}git pull --no-rebase\u{201d} merges them.",
            head.branch
        )));
    }
    run(root, &["merge", "-q", "--ff-only", "@{upstream}"], b"")
}

/// Commits what is staged.
pub fn commit(root: &Path, message: &str) -> io::Result<()> {
    run(root, &["commit", "-q", "-F", "-"], message.as_bytes())
}

/// The last commit and its message, unless a remote has that commit already.
pub fn last_commit(root: &Path) -> io::Result<(String, String)> {
    let args = [
        "for-each-ref",
        "--contains=HEAD",
        "--count=1",
        "refs/remotes",
    ];
    if !output(root, &args)?.is_empty() {
        return Err(io::Error::other(
            "It is on a remote already, where others may have built on it.",
        ));
    }
    let out = output(
        root,
        &["log", "-1", "--no-show-signature", "--format=%H%n%B"],
    )?;
    let out = String::from_utf8_lossy(&out);
    let (id, message) = out.split_once('\n').unwrap_or((&out, ""));
    Ok((id.to_owned(), message.trim_end().to_owned()))
}

/// Replaces the last commit, which has to be `id`, with one that has this message and what is
/// staged as well.
pub fn amend(root: &Path, id: &str, message: &str) -> io::Result<()> {
    if last_commit(root)?.0 != id {
        return Err(io::Error::other("There is a newer commit by now."));
    }
    run(
        root,
        &["commit", "--amend", "-q", "-F", "-"],
        message.as_bytes(),
    )
}

/// A branch, here or as last fetched from a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// The remote that it is on, if there is none of its name here.
    pub remote: Option<String>,
    /// Whether it is checked out.
    pub current: bool,
    /// The other folder that it is checked out in, which keeps it from being checked out here.
    pub worktree: Option<PathBuf>,
    /// When its last commit was made, in Unix seconds.
    pub time: i64,
}

/// The branches here and those only on a remote, the one with the latest commit first.
pub fn branches(root: &Path) -> io::Result<Vec<Branch>> {
    let mut all = every_branch(root)?;
    let here = all.iter().filter(|b| b.remote.is_none());
    let here: std::collections::HashSet<_> = here.map(|b| b.name.clone()).collect();
    all.retain(|b| b.remote.is_none() || b.name != "HEAD" && !here.contains(&b.name));
    Ok(all)
}

/// All that Git has, the same one here and on remotes, the one with the latest commit first.
pub(crate) fn every_branch(root: &Path) -> io::Result<Vec<Branch>> {
    let args = [
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)%00%(HEAD)%00%(committerdate:unix)%00%(worktreepath)",
        "refs/heads",
        "refs/remotes",
    ];
    let out = output(root, &args)?;
    let out = String::from_utf8_lossy(&out);
    let mut all = Vec::new();
    for line in out.lines() {
        let fields: Vec<&str> = line.splitn(4, '\0').collect();
        let [name, head, time, folder] = fields[..] else {
            continue;
        };
        let (name, remote) = if let Some(name) = name.strip_prefix("refs/heads/") {
            (name, None)
        } else if let Some((remote, name)) = name
            .strip_prefix("refs/remotes/")
            .and_then(|n| n.split_once('/'))
        {
            (name, Some(remote.to_owned()))
        } else {
            continue;
        };
        all.push(Branch {
            name: name.to_owned(),
            remote,
            current: head == "*",
            worktree: (head != "*" && !folder.is_empty())
                .then(|| PathBuf::from(folder))
                .filter(|folder| folder.is_dir()),
            time: time.parse().unwrap_or_default(),
        });
    }
    Ok(all)
}

/// Checks out the branch `name`. One that is only on `remote` is made here first, to follow that.
/// Changes that are not committed come along, unless they are in the way: then nothing happens.
pub fn switch(root: &Path, name: &str, remote: Option<&str>) -> io::Result<()> {
    let done = if let Some(remote) = remote {
        let from = format!("{remote}/{name}");
        run(root, &["switch", "-q", "-c", name, "--track", &from], b"")
    } else {
        run(root, &["switch", "-q", "--no-guess", name], b"")
    };
    done.map_err(|e| {
        let said = e.to_string();
        // Git lists the files that are in the way, each after a tab.
        let files: Vec<_> = said.lines().filter_map(|l| l.strip_prefix('\t')).collect();
        if files.is_empty() {
            return e;
        }
        let files = files.join("\n");
        io::Error::other(format!(
            "The other branch has different versions of files that you changed. Commit or discard \
             your changes to these first:\n{files}"
        ))
    })
}

/// Makes the branch `name` at the current commit, and checks it out.
pub fn create_branch(root: &Path, name: &str) -> io::Result<()> {
    run(root, &["switch", "-q", "-c", name], b"")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub refs: Vec<Ref>,
    pub author: String,
    /// Unix seconds.
    pub time: i64,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    /// The branch checked out, or `HEAD` itself when there is none.
    Head,
    Branch,
    Remote,
    Tag,
}

/// The last commits of the current branch and the one it follows, children before parents.
pub fn log(root: &Path, limit: usize) -> io::Result<Vec<Commit>> {
    let known = |rev: &str| output(root, &["rev-parse", "-q", "--verify", rev]).is_ok();
    // Before the first commit there is nothing to list.
    if !known("HEAD") {
        return Ok(Vec::new());
    }
    let count = format!("--max-count={limit}");
    let format = format!("--format={FORMAT}");
    let mut args = vec![
        "log",
        "--topo-order",
        "-z",
        "--decorate=full",
        "--no-show-signature",
        &format,
        &count,
        "HEAD",
    ];
    if known("@{upstream}") {
        args.push("@{upstream}");
    }
    args.push("--");
    let out = output(root, &args)?;
    let out = String::from_utf8_lossy(&out);
    Ok(out.split('\0').filter_map(parse_commit).collect())
}

/// How a commit is asked for, so that `parse_commit` can read it.
const FORMAT: &str = "%H%x1f%P%x1f%D%x1f%an%x1f%at%x1f%s";

/// The commit `id`.
pub fn find_commit(root: &Path, id: &str) -> io::Result<Commit> {
    let format = format!("--format={FORMAT}");
    let args = [
        "log",
        "-1",
        "--decorate=full",
        "--no-show-signature",
        &format,
        id,
        "--",
    ];
    let out = output(root, &args)?;
    let line = String::from_utf8_lossy(&out);
    parse_commit(line.trim_end_matches('\n')).ok_or_else(|| io::Error::other("no such commit"))
}

/// The last commits that changed the file at `path`, each with what it was called then.
pub fn file_log(root: &Path, path: &str, limit: usize) -> io::Result<Vec<(Commit, String)>> {
    if output(root, &["rev-parse", "-q", "--verify", "HEAD"]).is_err() {
        return Ok(Vec::new());
    }
    let count = format!("--max-count={limit}");
    let format = format!("--format=%x1e{FORMAT}%x1f");
    let args = [
        "log",
        "--follow",
        "-M",
        "-z",
        "--name-status",
        "--decorate=full",
        "--no-show-signature",
        "--no-ext-diff",
        &format,
        &count,
        "HEAD",
        "--",
        path,
    ];
    let out = output_of(&mut command(root, &args))?;
    let out = String::from_utf8_lossy(&out);
    let entry = |text: &str| {
        // After the subject comes what became of the file, then its names, the latest last.
        let (commit, names) = text.rsplit_once('\x1f')?;
        let names = names.trim_matches(['\0', '\n']);
        let name = names.rsplit('\0').next().filter(|n| !n.is_empty());
        Some((parse_commit(commit)?, name.unwrap_or(path).to_owned()))
    };
    Ok(out.split('\x1e').filter_map(entry).collect())
}

/// Which commit each line of a file is from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    /// The text as it was on disk.
    pub text: String,
    /// For each line, its place in `commits`, or none if it is not committed yet.
    pub lines: Vec<Option<usize>>,
    /// Without their parents and refs.
    pub commits: Vec<Commit>,
}

/// Finds which commit each line of the file at `path` is from.
pub fn blame(root: &Path, path: &str) -> io::Result<Blame> {
    let args = ["blame", "--porcelain", "--", path];
    let out = output_of(&mut command(root, &args))?;
    Ok(parse_blame(&String::from_utf8_lossy(&out)))
}

fn parse_blame(out: &str) -> Blame {
    let mut blame = Blame::default();
    let mut known = std::collections::HashMap::new();
    let mut now = None;
    for line in out.split_inclusive('\n') {
        // The text of the line itself, after which the next one begins.
        if let Some(text) = line.strip_prefix('\t') {
            blame.text.push_str(text);
            blame.lines.push(now.take());
            continue;
        }
        let line = line.trim_end_matches('\n');
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let commit = now.and_then(|i: usize| blame.commits.get_mut(i));
        match (key, commit) {
            ("author", Some(c)) => value.clone_into(&mut c.author),
            ("author-time", Some(c)) => c.time = value.parse().unwrap_or_default(),
            ("summary", Some(c)) => value.clone_into(&mut c.subject),
            (id, None) if id.len() >= 40 && !id.bytes().all(|b| b == b'0') => {
                now = Some(*known.entry(id.to_owned()).or_insert_with(|| {
                    blame.commits.push(Commit {
                        id: id.to_owned(),
                        parents: Vec::new(),
                        refs: Vec::new(),
                        author: String::new(),
                        time: 0,
                        subject: String::new(),
                    });
                    blame.commits.len() - 1
                }));
            }
            _ => {}
        }
    }
    blame
}

fn parse_commit(line: &str) -> Option<Commit> {
    let mut fields = line.trim_start_matches('\n').splitn(6, '\x1f');
    let mut next = || fields.next();
    Some(Commit {
        id: next()?.to_owned(),
        parents: next()?.split_whitespace().map(str::to_owned).collect(),
        refs: next()?.split(", ").filter_map(parse_ref).collect(),
        author: next()?.to_owned(),
        time: next()?.parse().ok()?,
        subject: next()?.to_owned(),
    })
}

fn parse_ref(text: &str) -> Option<Ref> {
    let named = |kind, name: &str| {
        let name = name.to_owned();
        Some(Ref { kind, name })
    };
    if let Some(name) = text.strip_prefix("HEAD -> refs/heads/") {
        named(RefKind::Head, name)
    } else if text == "HEAD" {
        named(RefKind::Head, text)
    } else if let Some(name) = text.strip_prefix("refs/heads/") {
        named(RefKind::Branch, name)
    } else if let Some(name) = text.strip_prefix("tag: refs/tags/") {
        named(RefKind::Tag, name)
    } else {
        // Where a remote's `HEAD` points says nothing that its branches don't.
        let name = text.strip_prefix("refs/remotes/")?;
        (!name.ends_with("/HEAD")).then(|| named(RefKind::Remote, name))?
    }
}

/// What a commit changed, compared with its first parent.
pub fn commit_changes(root: &Path, id: &str) -> io::Result<Vec<Change>> {
    let args = [
        "show",
        "-z",
        "-M",
        "--format=",
        "--name-status",
        "--no-show-signature",
        "--no-ext-diff",
        "--diff-merges=first-parent",
        id,
        "--",
    ];
    let out = output(root, &args)?;
    let mut entries = Vec::new();
    for (path, old_path, status) in crate::compare::names(&out) {
        let old = (status != Status::Added)
            .then(|| format!("{id}^1:{}", old_path.as_ref().unwrap_or(&path)));
        let new = (status != Status::Deleted).then(|| format!("{id}:{path}"));
        entries.push((path, old_path, status, old, new));
    }
    let wanted = entries.iter().flat_map(|e| [&e.3, &e.4]).flatten();
    let blobs = Blobs::read(root, wanted.cloned().collect())?;
    let changes = entries
        .into_iter()
        .map(|(path, old_path, status, old, new)| Change {
            locked: Some("it is part of a commit"),
            ..change(path, old_path, status, blobs.get(old), blobs.get(new))
        });
    Ok(changes.collect())
}

/// Where Git keeps the state of the repository at `root`: usually one folder inside it, but
/// others for a linked worktree or a submodule.
pub fn dirs(root: &Path) -> io::Result<Vec<PathBuf>> {
    let args = ["rev-parse", "--absolute-git-dir", "--git-common-dir"];
    let out = output(root, &args)?;
    let out = String::from_utf8_lossy(&out);
    let mut dirs: Vec<PathBuf> = out
        .lines()
        .filter_map(|dir| root.join(dir).canonicalize().ok())
        .collect();
    dirs.dedup();
    Ok(dirs)
}

/// Whether Git ignores all of `paths`, which are relative to `root`.
pub fn ignores_all(root: &Path, paths: &[String]) -> io::Result<bool> {
    Ok(ignored(root, paths)?.len() == paths.len())
}

/// Those of `paths` that Git ignores.
pub fn ignored(root: &Path, paths: &[String]) -> io::Result<Vec<String>> {
    let mut ask = git(root);
    ask.args(["check-ignore", "-z", "--stdin"]);
    // Git may refuse a path and stop reading; it has not ignored them all then.
    let (out, _) = crate::run::run(&mut ask, paths.join("\0").as_bytes())?;
    let ignored = out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
    Ok(ignored
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{Compare, snapshot, tests::run as git_run};

    fn shown(dir: &Path) -> Vec<(String, bool, Status, String, String)> {
        let changes = snapshot(dir, Compare::Stages).unwrap().changes;
        let changes = changes.into_iter();
        changes
            .map(|c| (c.path, c.staged, c.status, c.old, c.new))
            .collect()
    }

    fn row(
        p: &str,
        staged: bool,
        s: Status,
        o: &str,
        n: &str,
    ) -> (String, bool, Status, String, String) {
        (p.into(), staged, s, o.into(), n.into())
    }

    /// The changes of files that Git knows, without what is staged.
    fn unstaged(dir: &Path) -> Vec<Change> {
        let mut changes = crate::snapshot(dir, crate::Compare::Stages)
            .unwrap()
            .changes;
        changes.retain(|c| !c.staged && c.status != Status::Untracked);
        changes
    }

    fn staged(dir: &Path) -> Vec<crate::ChangeStamp> {
        snapshot(dir, Compare::Stages)
            .unwrap()
            .changes
            .iter()
            .filter(|c| c.staged)
            .map(Change::stamp)
            .collect()
    }

    #[test]
    fn a_later_index_version_is_not_reset_or_restored_over_the_working_copy() {
        let dir = std::env::temp_dir().join(format!("repo-later-index-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        git_run(&dir, &["init", "-q", "-b", "trunk"]);
        let file = dir.join("a");
        fs::write(&file, "first").unwrap();
        stage(&dir, &["a".into()]).unwrap();
        fs::write(&file, "working copy").unwrap();
        let shown = staged(&dir);
        let work = unstaged(&dir);
        fs::write(&file, "only in the index").unwrap();
        stage(&dir, &["a".into()]).unwrap();
        fs::write(&file, "working copy").unwrap();

        assert!(unstage(&dir, &shown).is_err());
        assert!(discard(&dir, &work, &[]).is_err());
        assert_eq!(output(&dir, &["show", ":a"]).unwrap(), b"only in the index");
        assert_eq!(fs::read_to_string(&file).unwrap(), "working copy");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_untracked_repository_is_not_an_empty_file() {
        let dir = std::env::temp_dir().join(format!("repo-nested-{}", std::process::id()));
        let nested = dir.join("nested");
        fs::create_dir_all(&nested).unwrap();
        for folder in [&dir, &nested] {
            git_run(folder, &["init", "-q", "-b", "trunk"]);
        }
        let file = nested.join("a");
        fs::write(&file, "first").unwrap();
        let shown = snapshot(&dir, Compare::Stages).unwrap().stamps();
        assert_eq!(shown.len(), 1);
        fs::write(&file, "later").unwrap();
        let result = crate::check_paths(&dir, &shown);
        fs::remove_dir_all(&dir).unwrap();
        assert!(result.unwrap_err().to_string().contains("folder"));
    }

    #[test]
    fn an_unread_change_cannot_authorize_discard() {
        let dir = std::env::temp_dir().join(format!("repo-unread-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        git_run(&dir, &["init", "-q", "-b", "trunk"]);
        let path = dir.join("large");
        let file = fs::File::create_new(&path).unwrap();
        file.set_len(crate::MOST + 1).unwrap();
        let shown = snapshot(&dir, Compare::Stages).unwrap().stamps();
        assert_eq!(shown.len(), 1);
        file.set_len(crate::MOST + 2).unwrap();
        let result = crate::check_paths(&dir, &shown);
        fs::remove_dir_all(&dir).unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn follows_a_change_of_case() {
        let dir = std::env::temp_dir().join(format!("repo-case-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        git_run(&dir, &["init", "-q"]);
        for name in ["a.txt", "sub/b.txt", "sub/c.txt", "subway"] {
            fs::write(dir.join(name), "one\n").unwrap();
        }
        git_run(&dir, &["add", "."]);
        git_run(&dir, &["commit", "-qm", "all"]);
        fs::write(dir.join("a.txt"), "two\n").unwrap();
        fs::write(dir.join("sub/new.txt"), "new\n").unwrap();
        for (old, new) in [("a.txt", "A.txt"), ("sub", "Sub"), ("sub/none", "sub/None")] {
            let _ = fs::rename(dir.join(old), dir.join(new));
            recase(&dir, old, new).unwrap();
        }
        let files = crate::files(&dir, true).unwrap();
        let expected = ["A.txt", "Sub/b.txt", "Sub/c.txt", "Sub/new.txt", "subway"];
        assert_eq!(files, expected);
        // What was not staged still isn't.
        let shown = shown(&dir);
        let modified = row("A.txt", false, Status::Modified, "one\n", "two\n");
        assert!(shown.contains(&modified), "{shown:?}");
        let staged = shown.iter().filter(|(_, staged, ..)| *staged);
        assert!(staged.clone().all(|(.., old, new)| old == new), "{shown:?}");
        assert_eq!(staged.count(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn follows_a_file_through_its_history() {
        let dir = std::env::temp_dir().join(format!("repo-history-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        git_run(&dir, &["init", "-q", "-b", "trunk"]);
        for (key, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            git_run(&dir, &["config", key, value]);
        }
        assert!(file_log(&dir, "a", 9).unwrap().is_empty());
        let save = |name: &str, text: &str, message: &str| {
            fs::write(dir.join(name), text).unwrap();
            git_run(&dir, &["add", "-A"]);
            git_run(&dir, &["commit", "-qm", message]);
        };
        save("a [1]", "one\ntwo\nthree\n", "First");
        save("other", "x\n", "Other");
        fs::remove_file(dir.join("a [1]")).unwrap();
        save("b \u{e9}", "one\ntwo\nthree\n", "Moved");
        save("b \u{e9}", "one\n2\nthree\n", "Second");

        let log = file_log(&dir, "b \u{e9}", 9).unwrap();
        let log: Vec<_> = log.iter().map(|(c, n)| (&*c.subject, &**n)).collect();
        let b = "b \u{e9}";
        assert_eq!(log, [("Second", b), ("Moved", b), ("First", "a [1]")]);

        fs::write(dir.join(b), "one\n2\nthree\nnew").unwrap();
        let blame = blame(&dir, b).unwrap();
        assert_eq!(blame.text.trim_end(), "one\n2\nthree\nnew");
        let from = blame
            .lines
            .iter()
            .map(|l| l.map(|i| &*blame.commits[i].subject));
        let from: Vec<_> = from.collect();
        assert_eq!(from, [Some("First"), Some("Second"), Some("First"), None]);
        let id = &blame.commits[0].id;
        assert_eq!(find_commit(&dir, id).unwrap().subject, "First");
        assert!(super::blame(&dir, "none").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tree_order_does_not_invalidate_discard_or_abort() {
        let dir = std::env::temp_dir().join(format!("repo-change-order-{}", std::process::id()));
        fs::create_dir_all(dir.join("src")).unwrap();
        git_run(&dir, &["init", "-q", "-b", "trunk"]);
        fs::write(dir.join("a.txt"), "a\n").unwrap();
        fs::write(dir.join("src/b.txt"), "b\n").unwrap();
        let mut before = snapshot(&dir, Compare::Stages).unwrap();
        let expected = before.stamps();
        assert_eq!(expected.len(), 2);
        before.changes.reverse();
        let shown: Vec<_> = before.changes.iter().map(Change::stamp).collect();
        crate::check_paths(&dir, &shown).unwrap();
        assert_eq!(before.stamps(), expected);
        fs::write(dir.join("src/b.txt"), "later\n").unwrap();
        assert!(crate::check_paths(&dir, &shown).is_err());
        assert_ne!(snapshot(&dir, Compare::Stages).unwrap().stamps(), expected);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stages_commits_and_discards() {
        let dir = std::env::temp_dir().join(format!("repo-git-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        git_run(&dir, &["init", "-q", "-b", "trunk"]);
        for (key, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            git_run(&dir, &["config", key, value]);
        }
        assert_eq!(log(&dir, 9).unwrap(), []);
        let paths = |p: &[&str]| p.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();

        // Before the first commit.
        write("a [1]", "one\n");
        write("a 1", "other\n");
        stage(&dir, &paths(&["a [1]"])).unwrap();
        let untracked = row("a 1", false, Status::Untracked, "", "other\n");
        let added = row("a [1]", true, Status::Added, "", "one\n");
        assert_eq!(shown(&dir), [added, untracked.clone()]);
        unstage(&dir, &staged(&dir)).unwrap();
        assert_eq!(shown(&dir).iter().filter(|c| c.1).count(), 0);
        stage(&dir, &paths(&["a [1]"])).unwrap();
        commit(&dir, "First\n\n# not a comment\n").unwrap();
        assert!(commit(&dir, "nothing").is_err());

        // A part of a change.
        write("a [1]", "0\none\n2\n");
        let part = |from, to| write_index(&dir, "a [1]", from, to);
        part("one\n", "one\n2\n").unwrap();
        assert!(part("one\n", "lost\n").is_err());
        assert!(write_index(&dir, "a 1", "other\n", "").is_err());
        assert_eq!(
            [&shown(&dir)[0], &shown(&dir)[2]],
            [
                &row("a [1]", true, Status::Modified, "one\n", "one\n2\n"),
                &row("a [1]", false, Status::Modified, "one\n2\n", "0\none\n2\n"),
            ]
        );
        part("one\n2\n", "one\n").unwrap();

        // Another branch, with a change that it doesn't mind.
        write("a [1]", "one!\n");
        create_branch(&dir, "side/way").unwrap();
        assert!(create_branch(&dir, "no way").is_err());
        stage(&dir, &paths(&["a [1]"])).unwrap();
        commit(&dir, "Aside").unwrap();
        write("a [1]", "in the way\n");
        let e = switch(&dir, "trunk", None).unwrap_err().to_string();
        assert!(e.ends_with("first:\na [1]"), "{e}");
        discard(&dir, &unstaged(&dir), &[]).unwrap();
        switch(&dir, "trunk", None).unwrap();
        let all = branches(&dir).unwrap();
        let mut all: Vec<_> = all.iter().map(|b| (&*b.name, b.current)).collect();
        all.sort_unstable();
        assert_eq!(all, [("side/way", false), ("trunk", true)]);

        // Staged, then changed again.
        write("a [1]", "two\n");
        stage(&dir, &paths(&["a [1]"])).unwrap();
        write("a [1]", "three\n");
        assert_eq!(
            shown(&dir),
            [
                row("a [1]", true, Status::Modified, "one\n", "two\n"),
                untracked,
                row("a [1]", false, Status::Modified, "two\n", "three\n"),
            ]
        );
        let before = unstaged(&dir);
        let expected: Vec<_> = snapshot(&dir, Compare::Stages)
            .unwrap()
            .changes
            .iter()
            .filter(|c| c.status == Status::Untracked)
            .map(Change::stamp)
            .collect();
        assert_eq!(expected.len(), 1);
        crate::check_paths(&dir, &expected).unwrap();
        write("a 1", "later\n");
        assert!(crate::check_paths(&dir, &expected).is_err());
        write("a 1", "other\n");
        stage(&dir, &paths(&["a 1"])).unwrap();
        assert!(crate::check_paths(&dir, &expected).is_err());
        unstage(
            &dir,
            &staged(&dir)
                .into_iter()
                .filter(|c| c.path == "a 1")
                .collect::<Vec<_>>(),
        )
        .unwrap();
        write("a [1]", "four\n");
        assert!(discard(&dir, &before, &[]).is_err());
        write("a [1]", "");
        let empty = unstaged(&dir);
        fs::remove_file(dir.join("a [1]")).unwrap();
        assert!(discard(&dir, &empty, &[]).is_err());
        assert!(!dir.join("a [1]").exists());
        write("a [1]", "\0one");
        let binary = unstaged(&dir);
        assert!(binary[0].binary);
        write("a [1]", "\0two");
        assert!(discard(&dir, &binary, &[]).is_err());
        assert_eq!(fs::read(dir.join("a [1]")).unwrap(), b"\0two");
        discard(&dir, &unstaged(&dir), &[]).unwrap();
        assert_eq!(fs::read_to_string(dir.join("a [1]")).unwrap(), "two\n");
        commit(&dir, "Second").unwrap();

        git_run(&dir, &["mv", "a [1]", "b"]);
        let moved = &shown(&dir)[0];
        assert_eq!((&*moved.0, moved.1, moved.2), ("b", true, Status::Renamed));
        unstage(&dir, &staged(&dir)).unwrap();
        assert!(shown(&dir).iter().all(|c| !c.1));
        stage(&dir, &paths(&["a [1]", "b"])).unwrap();
        commit(&dir, "Third").unwrap();
        git_run(&dir, &["tag", "v1"]);

        let log = log(&dir, 9).unwrap();
        let subjects: Vec<_> = log.iter().map(|c| &*c.subject).collect();
        assert_eq!(subjects, ["Third", "Second", "First"]);
        assert_eq!(log[0].parents, [log[1].id.clone()]);
        let refs: Vec<_> = log[0].refs.iter().map(|r| (r.kind, &*r.name)).collect();
        assert_eq!(refs, [(RefKind::Head, "trunk"), (RefKind::Tag, "v1")]);
        let of = |i: usize| commit_changes(&dir, &log[i].id).unwrap();
        assert_eq!(of(0)[0].old_path.as_deref(), Some("a [1]"));
        assert_eq!((&*of(1)[0].old, &*of(1)[0].new), ("one\n", "two\n"));
        assert_eq!((of(2)[0].status, &*of(2)[0].new), (Status::Added, "one\n"));

        write(".gitignore", "out\n");
        assert!(ignores_all(&dir, &paths(&["out", "out/a"])).unwrap());
        assert!(!ignores_all(&dir, &paths(&["out", "b"])).unwrap());
        assert_eq!(dirs(&dir).unwrap().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn publishes_pushes_and_pulls() {
        let top = std::env::temp_dir().join(format!("repo-remote-{}", std::process::id()));
        fs::create_dir_all(&top).unwrap();
        git_run(&top, &["init", "-q", "--bare", "-b", "trunk", "remote"]);
        let make = |name: &str| {
            git_run(&top, &["init", "-q", "-b", "trunk", name]);
            let dir = top.join(name);
            for (key, value) in [
                ("user.name", "t"),
                ("user.email", "t@example.com"),
                ("commit.gpgsign", "false"),
                ("core.hooksPath", "/dev/null"),
            ] {
                git_run(&dir, &["config", key, value]);
            }
            dir
        };
        let save = |dir: &Path, name: &str| {
            fs::write(dir.join(name), "text\n").unwrap();
            stage(dir, &[name.to_owned()]).unwrap();
            commit(dir, name).unwrap();
        };
        let link = |dir: &Path| snapshot(dir, Compare::Stages).unwrap().link;
        let apart = |ahead, behind| Link::Upstream {
            name: "origin/trunk".to_owned(),
            ahead,
            behind,
            gone: false,
        };

        let (one, two) = (make("one"), make("two"));
        git_run(&one, &["remote", "add", "origin", "../remote"]);
        assert_eq!(link(&one), Link::None);
        save(&one, "a");
        assert_eq!(link(&one), Link::Remote("origin".to_owned()));
        publish(&one, "origin").unwrap();
        assert_eq!(link(&one), apart(0, 0));
        assert!(last_commit(&one).is_err());
        save(&one, "b");
        assert_eq!(link(&one), apart(1, 0));
        let (id, message) = last_commit(&one).unwrap();
        assert_eq!(message, "b");
        fs::write(one.join("b"), "better\n").unwrap();
        amend(&one, &id, "B\n\nbody\n").unwrap();
        assert!(!snapshot(&one, Compare::Stages).unwrap().changes.is_empty());
        assert!(amend(&one, &id, "again").is_err());
        let (id, message) = last_commit(&one).unwrap();
        assert_eq!(message, "B\n\nbody");
        stage(&one, &["b".to_owned()]).unwrap();
        amend(&one, &id, &message).unwrap();
        assert!(snapshot(&one, Compare::Stages).unwrap().changes.is_empty());
        assert_eq!(link(&one), apart(1, 0));
        push(&one).unwrap();
        assert_eq!(link(&one), apart(0, 0));

        git_run(&two, &["remote", "add", "origin", "../remote"]);
        fetch(&two).unwrap();
        git_run(&two, &["reset", "-q", "--hard", "origin/trunk~1"]);
        git_run(&two, &["branch", "-q", "-u", "origin/trunk"]);
        assert_eq!(link(&two), apart(0, 1));
        fast_forward(&two).unwrap();
        assert!(two.join("b").exists());
        save(&two, "c");
        push(&two).unwrap();

        save(&one, "d");
        assert!(push(&one).is_err());
        fetch(&one).unwrap();
        assert_eq!(link(&one), apart(1, 1));
        let refused = fast_forward(&one).unwrap_err().to_string();
        assert!(refused.contains("trunk and origin/trunk both"), "{refused}");
        assert_eq!(link(&one), apart(1, 1));

        git_run(&one, &["checkout", "-q", "--detach"]);
        assert_eq!(link(&one), Link::None);
        fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn shows_both_sides_of_a_conflict() {
        let dir = std::env::temp_dir().join(format!("repo-conflict-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        git_run(&dir, &["init", "-q", "-b", "trunk"]);
        let save = |text: &str, args: &[&str]| {
            fs::write(dir.join("a"), text).unwrap();
            git_run(&dir, &["add", "a"]);
            git_run(&dir, args);
        };
        save("base\n", &["commit", "-qm", "base"]);
        git_run(&dir, &["checkout", "-qb", "side"]);
        save("side\n", &["commit", "-qm", "side"]);
        git_run(&dir, &["checkout", "-q", "trunk"]);
        save("trunk\n", &["commit", "-qm", "trunk"]);
        let merge = git(&dir).args(["merge", "-q", "side"]).output().unwrap();
        assert!(!merge.status.success());
        let got = shown(&dir);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].1, got[0].2), (false, Status::Conflicted));
        assert_eq!(got[0].3, "trunk\n");
        assert!(got[0].4.contains("<<<<<<<"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
