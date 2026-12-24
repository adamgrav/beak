//! What the viewers ask Git to do, and the history it keeps.
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Blobs, Change, Link, Status, change, env, git, output};

/// Runs Git with `input`, and fails with what it says if it fails.
fn run(root: &Path, args: &[&str], input: &[u8]) -> io::Result<()> {
    finish(&mut command(root, args), input)
}

fn command(root: &Path, args: &[&str]) -> Command {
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
fn finish_with(command: &mut Command, input: &[u8]) -> io::Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output()?;
    let written = writer.join().expect("writer thread");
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

pub fn unstage(root: &Path, paths: &[String]) -> io::Result<()> {
    run_on(root, &["reset", "-q"], paths)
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

/// Puts back what is staged, or else committed, in place of `tracked` files, and moves
/// `untracked` ones to the Trash.
pub fn discard(root: &Path, tracked: &[String], untracked: &[String]) -> io::Result<()> {
    run_on(root, &["restore", "--worktree"], tracked)?;
    trash(root, untracked)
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
    /// When its last commit was made, in Unix seconds.
    pub time: i64,
}

/// The branches here and those only on a remote, the one with the latest commit first.
pub fn branches(root: &Path) -> io::Result<Vec<Branch>> {
    let args = [
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)%00%(HEAD)%00%(committerdate:unix)",
        "refs/heads",
        "refs/remotes",
    ];
    let out = output(root, &args)?;
    let out = String::from_utf8_lossy(&out);
    let mut all = Vec::new();
    for line in out.lines() {
        let mut fields = line.split('\0');
        let (Some(name), Some(head), Some(time)) = (fields.next(), fields.next(), fields.next())
        else {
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
            time: time.parse().unwrap_or_default(),
        });
    }
    let here = all.iter().filter(|b| b.remote.is_none());
    let here: std::collections::HashSet<_> = here.map(|b| b.name.clone()).collect();
    all.retain(|b| b.remote.is_none() || b.name != "HEAD" && !here.contains(&b.name));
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
    let mut args = vec![
        "log",
        "--topo-order",
        "-z",
        "--decorate=full",
        "--no-show-signature",
        "--format=%H%x1f%P%x1f%D%x1f%an%x1f%at%x1f%s",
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
    let mut fields = out.split(|b| *b == 0).map(|f| {
        String::from_utf8_lossy(f)
            .trim_start_matches('\n')
            .to_owned()
    });
    let mut entries = Vec::new();
    while let Some(kind) = fields.next().filter(|k| !k.is_empty()) {
        let Some(mut path) = fields.next() else { break };
        let mut old_path = None;
        let status = match kind.as_bytes()[0] {
            b'A' => Status::Added,
            b'D' => Status::Deleted,
            b'R' => {
                old_path = Some(path);
                path = fields.next().unwrap_or_default();
                Status::Renamed
            }
            _ => Status::Modified,
        };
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
    let mut child = git(root)
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = paths.join("\0").into_bytes();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output()?;
    // Git may refuse a path and stop reading; it has not ignored them all then.
    let _ = writer.join().expect("writer thread");
    let ignored = out.stdout.iter().filter(|b| **b == 0).count();
    Ok(ignored == paths.len())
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
        unstage(&dir, &paths(&["a [1]"])).unwrap();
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
        discard(&dir, &paths(&["a [1]"]), &[]).unwrap();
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
        discard(&dir, &paths(&["a [1]"]), &[]).unwrap();
        assert_eq!(fs::read_to_string(dir.join("a [1]")).unwrap(), "two\n");
        commit(&dir, "Second").unwrap();

        git_run(&dir, &["mv", "a [1]", "b"]);
        let moved = &shown(&dir)[0];
        assert_eq!((&*moved.0, moved.1, moved.2), ("b", true, Status::Renamed));
        unstage(&dir, &paths(&["a [1]", "b"])).unwrap();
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
