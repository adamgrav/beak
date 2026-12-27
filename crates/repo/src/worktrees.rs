//! The folders that one repository is checked out in.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::{Glance, glance, output};

/// A folder that a repository is checked out in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The branch, or none on no branch.
    pub branch: Option<String>,
    /// Whether it is the one that was asked about.
    pub current: bool,
}

/// The worktrees of the repository at `root` that are still there, the main one first.
pub fn worktrees(root: &Path) -> io::Result<Vec<Worktree>> {
    let out = output(root, &["worktree", "list", "--porcelain"])?;
    let here = root.canonicalize()?;
    let out = String::from_utf8_lossy(&out);
    let all = out.split("\n\n").filter_map(|about| {
        let mut lines = about.trim_start().lines();
        let path = Path::new(lines.next()?.strip_prefix("worktree ")?);
        // Git goes on listing one whose folder was deleted.
        let path = path.canonicalize().ok().filter(|p| p.is_dir())?;
        let (mut branch, mut bare) = (None, false);
        for line in lines {
            bare |= line == "bare";
            if let Some(name) = line.strip_prefix("branch refs/heads/") {
                branch = Some(name.to_owned());
            }
        }
        (!bare).then(|| Worktree {
            current: path == here,
            path,
            branch,
        })
    });
    Ok(all.collect())
}

/// How each of `folders` is, a few looked at at a time. What can't be read is left out.
pub fn glances(folders: &[PathBuf]) -> Vec<(PathBuf, Glance)> {
    let next = Mutex::new(folders.iter());
    let found = Mutex::new(Vec::new());
    let work = || {
        loop {
            let Some(path) = next.lock().expect("no panic").next() else {
                return;
            };
            if let Ok(seen) = glance(path) {
                found.lock().expect("no panic").push((path.clone(), seen));
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..folders.len().min(4) {
            scope.spawn(work);
        }
    });
    found.into_inner().expect("no panic")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::git::branches;
    use crate::tests::run as git;

    #[test]
    fn lists_those_that_are_there() {
        let base = std::env::temp_dir().join(format!("repo-worktrees-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("main")).unwrap();
        let base = base.canonicalize().unwrap();
        let [main, linked, loose, gone] =
            ["main", "linked one", "loose", "gone"].map(|n| base.join(n));
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["config", "user.name", "t"]);
        git(&main, &["config", "user.email", "t@example.com"]);
        git(&main, &["config", "commit.gpgsign", "false"]);
        fs::write(main.join("a"), "a\n").unwrap();
        git(&main, &["add", "a"]);
        git(&main, &["commit", "-qm", "start"]);
        let add = |args: &[&str], path: &Path| {
            let args = [&["worktree", "add", "-q"], args, &[path.to_str().unwrap()]];
            git(&main, &args.concat());
        };
        add(&["-b", "ai/linked"], &linked);
        add(&["--detach"], &loose);
        add(&["-b", "gone"], &gone);
        fs::remove_dir_all(&gone).unwrap();
        fs::write(linked.join("a"), "b\n").unwrap();
        fs::write(linked.join("new"), "").unwrap();

        let of = |path: &Path, branch: Option<&str>, current| Worktree {
            path: path.to_owned(),
            branch: branch.map(str::to_owned),
            current,
        };
        let mut all = worktrees(&linked).unwrap();
        assert_eq!(all.remove(0), of(&main, Some("main"), false));
        all.sort_by(|a, b| a.path.cmp(&b.path));
        let linked_ones = [
            of(&linked, Some("ai/linked"), true),
            of(&loose, None, false),
        ];
        assert_eq!(all, linked_ones);

        let mut seen = glances(&[main.clone(), linked.clone(), gone]);
        seen.sort_by(|a, b| a.0.cmp(&b.0));
        let seen: Vec<_> = seen.iter().map(|(p, g)| (p.as_path(), g.changes)).collect();
        assert_eq!(seen, [(linked.as_path(), 2), (main.as_path(), 0)]);

        // A branch says which other folder has it.
        let mut places: Vec<_> = branches(&main).unwrap().into_iter().collect();
        places.sort_by(|a, b| a.name.cmp(&b.name));
        let places: Vec<_> = places.into_iter().map(|b| (b.name, b.worktree)).collect();
        let expected = [
            ("ai/linked".to_owned(), Some(linked)),
            ("gone".to_owned(), None),
            ("main".to_owned(), None),
        ];
        assert_eq!(places, expected);
        fs::remove_dir_all(&base).unwrap();
    }
}
