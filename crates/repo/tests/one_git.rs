//! There may be a Git in the user's environment, and another in that of the app.
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use repo::{Compare, git};

fn script(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn everything_runs_the_users_git() {
    let dir = std::env::temp_dir().join(format!("repo-one-git-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let root = dir.join("folder");
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    let init = Command::new("git")
        .arg("init")
        .arg("-q")
        .arg(&root)
        .status();
    assert!(init.unwrap().success());
    fs::write(root.join("a"), "a\n").unwrap();
    fs::write(root.join(".gitignore"), "out\n").unwrap();

    let path = std::env::var("PATH").unwrap();
    let log = dir.join("log");
    let logged = |which: &str| {
        let bin = dir.join(which);
        let log = log.display();
        script(
            &bin.join("git"),
            &format!("echo {which} \"$*\" >>'{log}'\nPATH='{path}' exec git \"$@\""),
        );
        format!("{}:{path}", bin.display())
    };
    let (theirs, ours) = (logged("theirs"), logged("ours"));
    // It is asked with `-l -i -c` and what to run.
    let shell = dir.join("shell");
    script(
        &shell,
        &format!("PATH='{theirs}' USER_NAME=t; export PATH USER_NAME; exec /bin/sh -c \"$4\""),
    );
    // SAFETY: This is the only test of its program, and nothing else runs yet.
    unsafe { std::env::set_var("PATH", ours) };

    // The one that is there will do for what a window waits for.
    repo::env::adopt(shell.display().to_string());
    assert!(repo::env::hastily(|| repo::open(&root)).unwrap().1);
    assert!(git::dirs(&root).is_ok());
    fs::write(&log, "").unwrap();

    assert!(repo::env::hastily(|| repo::open(&root)).unwrap().1);
    repo::list(&root, true).unwrap();
    repo::glance(&root).unwrap();
    git::stage(&root, &["a".to_owned()]).unwrap();
    let shown = repo::snapshot(&root, Compare::Stages).unwrap();
    assert_eq!(shown.changes.len(), 2);
    let staged = shown.changes.iter().find(|c| c.staged).unwrap();
    assert_eq!(staged.path, "a");
    git::unstage(&root, &[staged.stamp()]).unwrap();
    assert!(git::ignores_all(&root, &["out".to_owned()]).unwrap());
    git::branches(&root).unwrap();
    git::log(&root, 9).unwrap();
    let log = fs::read_to_string(&log).unwrap();
    assert!(log.lines().count() > 9, "{log}");
    assert!(log.lines().all(|l| l.starts_with("theirs ")), "{log}");
    fs::remove_dir_all(&dir).unwrap();
}
