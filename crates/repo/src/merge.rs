//! What Git stopped in the middle of, usually because of conflicts.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::git::{command, finish_with, run};

/// What waits to be finished or called off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Doing {
    /// What Git calls it.
    fn command(self) -> &'static str {
        match self {
            Doing::Merge => "merge",
            Doing::Rebase => "rebase",
            Doing::CherryPick => "cherry-pick",
            Doing::Revert => "revert",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Doing::Merge => "Merge",
            Doing::Rebase => "Rebase",
            Doing::CherryPick => "Cherry-Pick",
            Doing::Revert => "Revert",
        }
    }
}

/// Git's own folder for the working tree at `root`.
fn git_dir(root: &Path) -> Option<PathBuf> {
    let dir = root.join(".git");
    if dir.is_dir() {
        return Some(dir);
    }
    // A linked worktree or a submodule has a file that says where it is.
    let said = fs::read_to_string(dir).ok()?;
    Some(root.join(said.strip_prefix("gitdir: ")?.trim_end()))
}

/// What Git is in the middle of in the repository at `root`.
pub fn doing(root: &Path) -> Option<Doing> {
    let dir = git_dir(root)?;
    let has = |name: &str| dir.join(name).exists();
    // While it applies commits, a rebase has marks of the others too. Applying patches that came by
    // mail looks like one, but is not.
    if has("rebase-merge") || has("rebase-apply/rebasing") {
        Some(Doing::Rebase)
    } else if has("MERGE_HEAD") {
        Some(Doing::Merge)
    } else if has("CHERRY_PICK_HEAD") {
        Some(Doing::CherryPick)
    } else if has("REVERT_HEAD") {
        Some(Doing::Revert)
    } else {
        None
    }
}

/// The versions that Git has of the file at `path` while it is in conflict: 1 is what both came
/// from, 2 is ours and 3 is theirs.
fn versions(root: &Path, path: &str) -> io::Result<Vec<u8>> {
    let mut list = command(root, &["ls-files", "-u", "-z", "--", path]);
    let listed = finish_with(&mut list, b"")?;
    let listed = String::from_utf8_lossy(&listed).into_owned();
    let entries = listed.split('\0').filter_map(|e| e.split_once('\t'));
    let own = entries.filter(|(_, name)| *name == path);
    Ok(own.filter_map(|(about, _)| about.bytes().last()).collect())
}

/// Settles the conflict in the file at `path` with one side's version of all of it, or without the
/// file if that side has none.
pub fn take(root: &Path, expected: &crate::ChangeStamp, ours: bool) -> io::Result<()> {
    crate::check_paths(root, std::slice::from_ref(expected))?;
    let path = &expected.path;
    let versions = versions(root, path)?;
    if versions.is_empty() {
        return Err(crate::changed_meanwhile());
    }
    let (stage, side) = if ours {
        (b'2', "--ours")
    } else {
        (b'3', "--theirs")
    };
    if versions.contains(&stage) {
        run(root, &["checkout", "-q", side, "--", path], b"")?;
        run(root, &["add", "-A", "--", path], b"")
    } else {
        run(root, &["rm", "-q", "-f", "--", path], b"")
    }
}

/// Finishes it, with the message that Git has for the commit. A rebase may stop at conflicts again.
pub fn go_on(root: &Path, doing: Doing) -> io::Result<()> {
    let mut go = command(root, &[doing.command(), "--continue"]);
    // It would open one for the message.
    go.env("GIT_EDITOR", "true");
    let Err(e) = finish_with(&mut go, b"") else {
        return Ok(());
    };
    let left = finish_with(&mut command(root, &["ls-files", "-u"]), b"");
    if left.is_ok_and(|left| !left.is_empty()) {
        Ok(())
    } else {
        Err(e)
    }
}

/// Goes back to how things were before.
pub fn abort(root: &Path, doing: Doing, expected: &[crate::ChangeStamp]) -> io::Result<()> {
    let fresh = crate::snapshot(root, crate::Compare::Stages)?;
    if fresh.doing != Some(doing) || fresh.stamps() != expected {
        return Err(io::Error::other(
            "The repository has changed since Beak last checked. Review the changes and try again.",
        ));
    }
    // Merge abort refuses to overwrite an untracked file. Other operations
    // such as rebase can reset the whole tree, so keep checking every path there.
    crate::require_known(
        expected
            .iter()
            .filter(|c| doing != Doing::Merge || c.status != crate::Status::Untracked),
    )?;
    run(root, &[doing.command(), "--abort"], b"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::run as git;
    use crate::{Compare, Status, snapshot};
    use std::process::Command;

    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Repo {
            let dir = std::env::temp_dir().join(format!("repo-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let r = Repo(fs::canonicalize(dir).unwrap());
            r.git(&["init", "-q", "-b", "main"]);
            r.git(&["config", "user.name", "t"]);
            r.git(&["config", "user.email", "t@example.com"]);
            r.git(&["config", "commit.gpgsign", "false"]);
            r
        }

        fn git(&self, args: &[&str]) {
            git(&self.0, args);
        }

        /// Runs what stops at a conflict.
        fn stops(&self, args: &[&str]) {
            let mut git = Command::new("git");
            let out = git.arg("-C").arg(&self.0).args(args).output().unwrap();
            assert!(!out.status.success(), "git {args:?} went through");
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.0.join(name), text).unwrap();
        }

        fn commit(&self, name: &str, text: &str) {
            self.write(name, text);
            self.git(&["add", "-A"]);
            self.git(&["commit", "-qm", text.trim()]);
        }

        fn text(&self, name: &str) -> Option<String> {
            fs::read_to_string(self.0.join(name)).ok()
        }

        /// What it is in the middle of, and the files in conflict.
        fn state(&self) -> (Option<Doing>, Vec<String>) {
            let s = snapshot(&self.0, Compare::Stages).unwrap();
            let left = s.changes.iter();
            let left = left.filter(|c| c.status == Status::Conflicted);
            (s.doing, left.map(|c| c.path.clone()).collect())
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Two branches that wrote the same file.
    fn parted(name: &str) -> Repo {
        let r = Repo::new(name);
        r.commit("a", "start\n");
        r.git(&["switch", "-qc", "side"]);
        r.commit("a", "theirs\n");
        r.git(&["switch", "-q", "main"]);
        r.commit("a", "ours\n");
        r
    }

    #[test]
    fn merge_abort_leaves_an_unrelated_untracked_file_alone() {
        let r = parted("large-untracked");
        r.stops(&["merge", "side"]);
        let path = r.0.join("large");
        let file = fs::File::create_new(&path).unwrap();
        file.set_len(crate::MOST + 1).unwrap();
        let shown = snapshot(&r.0, Compare::Stages).unwrap().stamps();
        assert!(crate::require_known(&shown).is_err());
        abort(&r.0, Doing::Merge, &shown).unwrap();
        assert_eq!(r.text("a").as_deref(), Some("ours\n"));
        assert_eq!(fs::metadata(path).unwrap().len(), crate::MOST + 1);
    }

    #[test]
    fn abort_still_refuses_an_unreadable_conflict() {
        let r = parted("large-conflict");
        r.stops(&["merge", "side"]);
        let path = r.0.join("a");
        fs::File::create(&path)
            .unwrap()
            .set_len(crate::MOST + 1)
            .unwrap();
        let shown = snapshot(&r.0, Compare::Stages).unwrap().stamps();
        let error = abort(&r.0, Doing::Merge, &shown).unwrap_err();
        assert!(error.to_string().contains("too large"));
        assert_eq!(fs::metadata(path).unwrap().len(), crate::MOST + 1);
        assert_eq!(r.state().0, Some(Doing::Merge));
    }

    #[test]
    fn goes_on_and_back_whatever_it_is() {
        let r = parted("doing");
        assert_eq!(r.state(), (None, vec![]));
        for (doing, args) in [
            (Doing::Merge, &["merge", "side"][..]),
            (Doing::Rebase, &["rebase", "side"]),
            (Doing::CherryPick, &["cherry-pick", "side"]),
            (Doing::Revert, &["revert", "--no-edit", "side"]),
        ] {
            r.git(&["tag", "-f", "before"]);
            r.stops(args);
            assert_eq!(r.state(), (Some(doing), vec!["a".to_owned()]));
            // Not while something is left.
            assert!(go_on(&r.0, doing).is_ok());
            assert_eq!(r.state().1, ["a"]);
            let shown = snapshot(&r.0, Compare::Stages).unwrap().stamps();
            abort(&r.0, doing, &shown).unwrap();
            assert_eq!(r.state(), (None, vec![]));
            assert_eq!(r.text("a").unwrap(), "ours\n");

            r.stops(args);
            r.write("a", "both\n");
            crate::git::stage(&r.0, &["a".to_owned()]).unwrap();
            assert_eq!(r.state(), (Some(doing), vec![]));
            go_on(&r.0, doing).unwrap();
            assert_eq!(r.state(), (None, vec![]));
            assert_eq!(r.text("a").unwrap(), "both\n");
            r.git(&["reset", "-q", "--hard", "before"]);
        }
    }

    #[test]
    fn a_rebase_may_stop_again() {
        let r = parted("rebase");
        r.commit("a", "ours too\n");
        r.stops(&["rebase", "side"]);
        r.write("a", "one\n");
        r.git(&["add", "a"]);
        go_on(&r.0, Doing::Rebase).unwrap();
        assert_eq!(r.state(), (Some(Doing::Rebase), vec!["a".to_owned()]));
    }

    #[test]
    fn takes_one_side_of_a_whole_file() {
        for ours in [true, false] {
            let r = Repo::new(&format!("take-{ours}"));
            for name in ["bytes", "ours", "theirs"] {
                r.commit(name, "start\n");
            }
            r.git(&["switch", "-qc", "side"]);
            fs::write(r.0.join("bytes"), [0xff, 1]).unwrap();
            r.git(&["rm", "-q", "ours"]);
            r.commit("theirs", "theirs\n");
            r.git(&["switch", "-q", "main"]);
            fs::write(r.0.join("bytes"), [0xff, 2]).unwrap();
            r.git(&["rm", "-q", "theirs"]);
            r.commit("ours", "ours\n");
            r.stops(&["merge", "side"]);
            assert_eq!(r.state().1, ["bytes", "ours", "theirs"]);
            let s = snapshot(&r.0, Compare::Stages).unwrap();
            let sides: Vec<_> = s.changes.iter().map(|c| c.sides).collect();
            assert_eq!(
                sides,
                [[true, true], [true, false], [false, true]].map(Some)
            );

            for change in &s.changes {
                take(&r.0, &change.stamp(), ours).unwrap();
            }
            assert_eq!(r.state(), (Some(Doing::Merge), vec![]));
            let bytes = fs::read(r.0.join("bytes")).unwrap();
            assert_eq!(bytes, [0xff, if ours { 2 } else { 1 }]);
            assert_eq!(r.text("ours").is_some(), ours);
            assert_eq!(r.text("theirs").is_some(), !ours);
            // It is settled by now.
            assert!(take(&r.0, &s.changes[0].stamp(), ours).is_err());
        }
    }

    #[test]
    fn knows_it_in_a_linked_worktree() {
        let r = parted("linked");
        let other = r.0.with_extension("other");
        let _ = fs::remove_dir_all(&other);
        r.git(&["worktree", "add", "-q", other.to_str().unwrap(), "side"]);
        let linked = Repo(other);
        linked.stops(&["merge", "main"]);
        assert_eq!(linked.state().0, Some(Doing::Merge));
        assert_eq!(r.state().0, None);
    }
}
