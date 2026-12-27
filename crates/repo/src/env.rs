//! The environment that Git runs in. The Finder and the Dock start apps with hardly any, where
//! hooks and credential helpers would not find their programs, so that of a login shell is used.
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::ffi::OsStringExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

use crate::run::Place;

const MARK: &[u8] = b"--environment--";
/// A shell may wait for something that never comes.
const PATIENCE: Duration = Duration::from_secs(5);

static SHELL: OnceLock<String> = OnceLock::new();
static VARS: LazyLock<Vec<(OsString, OsString)>> =
    LazyLock::new(|| SHELL.get().and_then(|s| ask(s)).unwrap_or_default());

/// Has Git run in the environment of `shell` from now on. Asking for that takes a moment, which
/// only the first Git command to need it waits for.
pub fn adopt(shell: String) {
    if SHELL.set(shell).is_ok() {
        std::thread::spawn(|| LazyLock::force(&VARS));
    }
}

pub(crate) fn apply(command: &mut Command) -> &mut Command {
    let vars = if Place::here().hasty {
        LazyLock::get(&VARS)
    } else {
        Some(&*VARS)
    };
    let vars = vars.into_iter().flatten();
    command.envs(vars.map(|(name, value)| (name, value)))
}

/// Does `f`, which a window waits for, without first waiting to be told of the environment. If
/// that fails, it may be for want of it, so that `f` is done again with it.
pub fn hastily<T>(f: impl Fn() -> io::Result<T>) -> io::Result<T> {
    if SHELL.get().is_none() || LazyLock::get(&VARS).is_some() {
        return f();
    }
    let mut place = Place::here();
    place.hasty = true;
    place.with(&f).or_else(|_| f())
}

fn ask(shell: &str) -> Option<Vec<(OsString, OsString)>> {
    let mark = String::from_utf8_lossy(MARK);
    // Interactive, as many set their path only then.
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c"])
        .arg(format!("echo; echo {mark}; /usr/bin/env -0"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, said) = channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = sender.send(out);
    });
    let out = said.recv_timeout(PATIENCE);
    let _ = child.kill();
    let _ = child.wait();
    parse(&out.ok()?)
}

/// What follows the mark: the shell's own settings may print something first.
fn parse(out: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let at = out.windows(MARK.len()).position(|w| w == MARK)?;
    let vars = out[at + MARK.len()..].strip_prefix(b"\n")?;
    // These say how that shell ran, not what the user set.
    let own = |name: &[u8]| matches!(name, b"PWD" | b"OLDPWD" | b"SHLVL" | b"TERM" | b"_");
    let vars = vars.split(|b| *b == 0).filter_map(|var| {
        let at = var.iter().position(|b| *b == b'=')?;
        let (name, value) = (&var[..at], &var[at + 1..]);
        let text = |b: &[u8]| OsString::from_vec(b.to_vec());
        (!name.is_empty() && !own(name)).then(|| (text(name), text(value)))
    });
    Some(vars.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_shell_sets() {
        let out = b"Welcome!\n\n--environment--\nA=1\0PWD=/x\0B=two\nlines=3\0\0";
        let vars = parse(out).unwrap();
        let want = [("A", "1"), ("B", "two\nlines=3")];
        assert_eq!(vars, want.map(|(a, b)| (a.into(), b.into())));
        assert_eq!(parse(b"nothing"), None);
        let vars = ask("/bin/sh").unwrap();
        assert!(vars.iter().any(|(name, _)| name == "PATH"));
        assert_eq!(ask("/no/such/shell"), None);
    }
}
