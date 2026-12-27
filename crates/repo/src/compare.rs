//! What the working tree has that another branch has not.
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use crate::git::{Branch, every_branch};
use crate::{Blobs, Change, Contents, Status, change, git, output, output_of, worktree};

pub struct Compared {
    /// The commit that both came from.
    pub since: String,
    pub changes: Vec<Change>,
}

impl Branch {
    /// Its name with the remote it is on.
    pub fn label(&self) -> String {
        match &self.remote {
            Some(remote) => format!("{remote}/{}", self.name),
            None => self.name.clone(),
        }
    }

    /// What it goes by when a tag has the same name.
    fn full(&self) -> String {
        let of = if self.remote.is_some() {
            "remotes"
        } else {
            "heads"
        };
        format!("refs/{of}/{}", self.label())
    }
}

/// The branches that work may have started from, those that it usually does first.
pub fn bases(root: &Path) -> io::Result<Vec<Branch>> {
    let mut all = every_branch(root)?;
    all.retain(|b| !b.current && (b.remote.is_none() || b.name != "HEAD"));
    all.sort_by_key(|b| !["main", "master", "trunk", "develop"].contains(&b.name.as_str()));
    Ok(all)
}

/// What changed since the working tree and `base` parted: in commits, staged or not, and new files.
pub fn compare(root: &Path, base: &Branch) -> io::Result<Compared> {
    let mut ask = git(root);
    ask.args(["merge-base", "HEAD", &base.full()]);
    let since = output_of(&mut ask).map_err(|e| {
        // It says nothing if there is none.
        let known = output(root, &["rev-parse", "-q", "--verify", &base.full()]).is_ok();
        let started = output(root, &["rev-parse", "-q", "--verify", "HEAD"]).is_ok();
        match (known, started) {
            (false, _) => {
                io::Error::other(format!("There is no branch {} any more.", base.label()))
            }
            (_, false) => io::Error::other("Nothing is committed yet."),
            _ if e.kind() == io::ErrorKind::Interrupted => e,
            _ => io::Error::other(format!(
                "This branch and {} have no commit in common.",
                base.label()
            )),
        }
    })?;
    let since = String::from_utf8_lossy(&since).trim().to_owned();
    let args = [
        "diff",
        "-z",
        "-M",
        "--name-status",
        "--no-ext-diff",
        "--ignore-submodules=all",
        &since,
        "--",
    ];
    let out = output(root, &args)?;
    let mut found = BTreeMap::new();
    for (path, old_path, status) in names(&out) {
        // While a merge has conflicts, those files are listed twice.
        let known = found.entry(path).or_insert((old_path, status));
        if status == Status::Conflicted {
            known.1 = Status::Conflicted;
        }
    }
    let new = output(root, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    let new = new.split(|b| *b == 0).filter(|p| !p.is_empty());
    for path in new.map(|p| String::from_utf8_lossy(p).into_owned()) {
        // A folder is a repository of its own.
        if path.ends_with('/') {
            continue;
        }
        // Git no longer has it, but it is there.
        let status = if found.contains_key(&path) {
            Status::Modified
        } else {
            Status::Untracked
        };
        found.insert(path, (None, status));
    }

    let has_old = |s| !matches!(s, Status::Added | Status::Untracked);
    let old = |(path, (old_path, status)): (&String, &(Option<String>, Status))| {
        let name = old_path.as_ref().unwrap_or(path);
        has_old(*status).then(|| format!("{since}:{name}"))
    };
    let blobs = Blobs::read(root, found.iter().filter_map(old).collect())?;
    let changes = found.iter().map(|(path, of)| {
        let before = blobs.get(old((path, of)));
        let make = |now| change(path.clone(), of.0.clone(), of.1, before, now);
        if of.1 == Status::Deleted {
            return make(Vec::new());
        }
        match worktree(&root.join(path)) {
            Ok(Contents::Regular(now) | Contents::Other(now)) => make(now),
            Err(why) => Change::unread(make(Vec::new()), why),
        }
    });
    let changes = changes.map(|c| Change {
        locked: c.locked.or(Some("it is compared with another branch")),
        ..c
    });
    // A conflict may have been settled the way it was before.
    let changes = changes.filter(|c| c.old != c.new || c.binary || c.status.is_there_or_gone());
    Ok(Compared {
        changes: changes.collect(),
        since,
    })
}

/// The path, the one before and the status of each file that `git diff -z --name-status` lists.
pub(crate) fn names(out: &[u8]) -> Vec<(String, Option<String>, Status)> {
    let mut fields = out.split(|b| *b == 0).map(|f| {
        String::from_utf8_lossy(f)
            .trim_start_matches('\n')
            .to_owned()
    });
    let mut all = Vec::new();
    while let Some(kind) = fields.next().filter(|k| !k.is_empty()) {
        let Some(mut path) = fields.next() else { break };
        let mut old_path = None;
        let status = match kind.as_bytes()[0] {
            b'A' => Status::Added,
            b'D' => Status::Deleted,
            b'U' => Status::Conflicted,
            b'R' => {
                old_path = Some(path);
                path = fields.next().unwrap_or_default();
                Status::Renamed
            }
            _ => Status::Modified,
        };
        all.push((path, old_path, status));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::run;
    use std::fs;

    #[test]
    fn shows_all_work_since_the_branches_parted() {
        let dir = std::env::temp_dir().join(format!("repo-compare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q", "-b", "main"]);
        let base = |name: &str, remote: Option<&str>| Branch {
            worktree: None,
            name: name.to_owned(),
            remote: remote.map(str::to_owned),
            current: false,
            time: 0,
        };
        let main = base("main", None);
        let fails = |b: &Branch| compare(&dir, b).err().unwrap().to_string();
        assert!(fails(&main).starts_with("There is no branch"));

        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        for name in [
            "same",
            "committed",
            "staged",
            "loose",
            "gone",
            "kept",
            "back",
        ] {
            write(name, &format!("{name}\n"));
        }
        write("old", "a long enough text to be known again\n");
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-qm", "start"]);
        run(&dir, &["switch", "-qc", "work"]);
        write("committed", "1\n");
        write("back", "1\n");
        run(&dir, &["mv", "old", "moved"]);
        run(&dir, &["commit", "-qam", "work"]);
        // What came to the other branch since is not our work.
        run(&dir, &["switch", "-q", "main"]);
        write("same", "theirs\n");
        run(&dir, &["commit", "-qam", "theirs"]);
        run(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
        run(&dir, &["tag", "work"]);
        run(&dir, &["switch", "-q", "work"]);
        write("staged", "2\n");
        run(&dir, &["add", "staged"]);
        write("loose", "3\n");
        write("back", "back\n");
        write("new", "4\n");
        fs::write(dir.join("bytes"), [0xff, 0]).unwrap();
        fs::remove_file(dir.join("gone")).unwrap();
        run(&dir, &["rm", "-q", "--cached", "kept"]);
        write("kept", "5\n");

        let labels = bases(&dir).unwrap();
        let labels: Vec<_> = labels.iter().map(Branch::label).collect();
        assert_eq!(labels, ["main", "origin/main"]);
        for b in [&main, &base("main", Some("origin"))] {
            let got = compare(&dir, b).unwrap();
            let got: Vec<_> = got
                .changes
                .iter()
                .map(|c| (&*c.path, c.status, &*c.old, &*c.new))
                .collect();
            use Status::*;
            let moved = "a long enough text to be known again\n";
            assert_eq!(
                got,
                [
                    ("bytes", Untracked, "", ""),
                    ("committed", Modified, "committed\n", "1\n"),
                    ("gone", Deleted, "gone\n", ""),
                    ("kept", Modified, "kept\n", "5\n"),
                    ("loose", Modified, "loose\n", "3\n"),
                    ("moved", Renamed, moved, moved),
                    ("new", Untracked, "", "4\n"),
                    ("staged", Modified, "staged\n", "2\n"),
                ]
            );
        }
        run(&dir, &["symbolic-ref", "HEAD", "refs/heads/alone"]);
        assert_eq!(fails(&main), "Nothing is committed yet.");
        run(&dir, &["commit", "-q", "--allow-empty", "-m", "alone"]);
        assert!(fails(&main).contains("no commit in common"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
