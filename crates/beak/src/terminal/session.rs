//! A shell and the screen it draws on, by way of Alacritty's terminal.
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Config;
use alacritty_terminal::tty::{self, Shell};
use rune::Waker;
use rustix::process::{Pid, getpgid, getsid};
use rustix::termios::tcgetpgrp;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

impl Size {
    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.lines as u16,
            num_cols: self.columns as u16,
            cell_width: 8,
            cell_height: 17,
        }
    }
}

/// Hears from the thread that reads what the shell writes.
#[derive(Clone)]
pub struct Listener {
    events: Sender<Event>,
    drawn: Arc<AtomicBool>,
    waker: Waker,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if matches!(event, Event::Wakeup) {
            // Said for every bit of output: once until it is drawn is enough.
            if self.drawn.swap(false, Relaxed) {
                (self.waker)();
            }
        } else {
            let _ = self.events.send(event);
            (self.waker)();
        }
    }
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Listener>>>,
    /// What the program calls itself.
    pub title: String,
    /// Where it was started.
    pub folder: Option<PathBuf>,
    /// It rang the bell when nobody was looking.
    pub rang: bool,
    pub size: Size,
    input: EventLoopSender,
    events: Receiver<Event>,
    drawn: Arc<AtomicBool>,
    pub shell: u32,
}

// Windows are all on one thread.
thread_local! {
    /// The shells that run, in all windows.
    static SHELLS: RefCell<Vec<Running>> = const { RefCell::new(Vec::new()) };
}

/// The exact foreground job named in a close, quit or restart question.
/// A later command can have the same title and run in the same shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Job {
    shell: u32,
    group: i32,
    name: String,
}

#[cfg(test)]
impl Job {
    pub fn example(name: &str) -> Self {
        Self {
            shell: 0,
            group: 0,
            name: name.into(),
        }
    }
}

pub fn names(jobs: &[Job]) -> Vec<String> {
    jobs.iter().map(|j| j.name.clone()).collect()
}

struct Running {
    shell: u32,
    /// A duplicate scoped to the session, independent of the I/O thread.
    master: std::fs::File,
    /// When the user agreed to end what runs in it.
    agreed: Option<(Job, Instant)>,
}

/// How long that holds: windows close and the app quits one after the other, but may also stay.
const HOLDS: Duration = Duration::from_secs(20);

/// Keep the answer through the other windows' questions. Use the jobs
/// that were shown, even if a different one has started since.
pub fn agree(jobs: &[Job]) {
    SHELLS.with_borrow_mut(|all| {
        for s in all {
            if let Some(job) = jobs.iter().find(|job| job.shell == s.shell) {
                s.agreed = Some((job.clone(), Instant::now()));
            }
        }
    });
}

impl Running {
    /// Alacritty starts a new session led by the shell. A job can receive
    /// notes only while its leader still owns this terminal.
    fn foreground(&self, ending: bool) -> Option<Job> {
        let front = tcgetpgrp(&self.master).ok()?;
        let shell = Pid::from_raw(self.shell.try_into().ok()?)?;
        if front == shell || front.as_raw_pid() <= 1 {
            return None;
        }
        let name = (getsid(Some(front)) == Ok(shell) && getpgid(Some(front)) == Ok(front))
            .then(|| name_of(front))
            .flatten();
        if tcgetpgrp(&self.master) != Ok(front) {
            return None;
        }
        // A foreground pipeline may still be running after its leader
        // exits. Ask before closing, without offering it as a recipient.
        let name = name.or_else(|| ending.then(|| "a program".to_owned()))?;
        Some(Job {
            shell: self.shell,
            group: front.as_raw_pid(),
            name,
        })
    }
}

#[cfg(target_os = "macos")]
fn name_of(pid: Pid) -> Option<String> {
    let mut name = [0u8; 128];
    // SAFETY: proc_name writes at most the supplied length and borrows
    // this live buffer only for the duration of the call.
    let len = unsafe {
        libc::proc_name(
            pid.as_raw_pid(),
            name.as_mut_ptr().cast(),
            name.len() as u32,
        )
    };
    let bytes = name.get(..usize::try_from(len).ok()?)?;
    let name = String::from_utf8_lossy(bytes);
    let name = name.trim_end_matches('\0').trim_start_matches('-');
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(not(target_os = "macos"))]
fn name_of(pid: Pid) -> Option<String> {
    let name = Command::new("/bin/ps")
        .args(["-p", &pid.as_raw_pid().to_string(), "-o", "comm="])
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&name.stdout);
    let name = name.trim().rsplit('/').next()?.trim_start_matches('-');
    (!name.is_empty()).then(|| name.to_owned())
}

/// The programs that shells wait for, in all windows.
pub fn running() -> Vec<Job> {
    SHELLS.with_borrow(|all| all.iter().filter_map(|s| s.foreground(true)).collect())
}

/// Those in `shells`, or in all, that the user has not agreed to end.
pub fn to_end(shells: Option<&[u32]>) -> Vec<Job> {
    SHELLS.with_borrow(|all| {
        all.iter()
            .filter(|s| shells.is_none_or(|of| of.contains(&s.shell)))
            .filter_map(|s| {
                let job = s.foreground(true)?;
                let allowed = s
                    .agreed
                    .as_ref()
                    .is_some_and(|(shown, at)| *shown == job && at.elapsed() < HOLDS);
                (!allowed).then_some(job)
            })
            .collect()
    })
}

/// Subshells, remote sessions and multiplexers can all have a shell
/// prompt in front with bracketed paste enabled.
fn may_be_prompt(name: &str) -> bool {
    matches!(
        name,
        "sh" | "bash"
            | "dash"
            | "zsh"
            | "ksh"
            | "mksh"
            | "ash"
            | "csh"
            | "tcsh"
            | "fish"
            | "nu"
            | "elvish"
            | "xonsh"
            | "yash"
            | "pwsh"
            | "rbash"
            | "rksh"
            | "ssh"
            | "mosh"
            | "mosh-client"
            | "tmux"
            | "screen"
            | "script"
    )
}

pub fn has_recipient(shell: u32) -> bool {
    SHELLS.with_borrow(|all| {
        all.iter()
            .find(|s| s.shell == shell)
            .and_then(|s| s.foreground(false))
            .is_some_and(|job| !may_be_prompt(&job.name))
    })
}

/// The user's shell. In a Nix development shell, `SHELL` is a bash made for running builds.
pub fn users_shell() -> String {
    let set = std::env::var("SHELL").ok();
    let set = set.filter(|_| std::env::var_os("IN_NIX_SHELL").is_none());
    let of_login = || {
        let record = format!("/Users/{}", std::env::var("USER").ok()?);
        let mut ask = Command::new("/usr/bin/dscl");
        let out = ask
            .args([".", "-read", &record, "UserShell"])
            .output()
            .ok()?;
        let out = String::from_utf8(out.stdout).ok()?;
        Some(out.strip_prefix("UserShell:")?.trim().to_owned())
    };
    set.or_else(of_login)
        .unwrap_or_else(|| "/bin/zsh".to_owned())
}

impl Session {
    pub fn start(
        shell: &str,
        folder: Option<PathBuf>,
        size: Size,
        waker: Waker,
    ) -> io::Result<Session> {
        let (sender, events) = channel();
        let drawn = Arc::new(AtomicBool::new(true));
        let listener = Listener {
            events: sender,
            drawn: drawn.clone(),
            waker,
        };
        let mut env = HashMap::from(
            [
                ("SHELL", shell),
                ("TERM", "xterm-256color"),
                ("COLORTERM", "truecolor"),
                ("TERM_PROGRAM", env!("CARGO_PKG_NAME")),
                ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned())),
        );
        // The Finder starts apps without any, and programs would then write no more than ASCII.
        let said = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        if !["LC_ALL", "LC_CTYPE", "LANG"].into_iter().any(said) {
            env.insert("LC_CTYPE".to_owned(), "UTF-8".to_owned());
        }
        let options = tty::Options {
            shell: Some(Shell::new(shell.to_owned(), vec!["-l".to_owned()])),
            working_directory: folder.clone(),
            drain_on_exit: true,
            env,
        };
        let pty = tty::new(&options, size.window(), 0)?;
        let shell_id = pty.child().id();
        let master = pty.file().try_clone()?;
        let config = Config {
            // For programs that want to know Shift-Return from Return.
            kitty_keyboard: true,
            ..Config::default()
        };
        let term = Term::new(config, &size, listener.clone());
        let term = Arc::new(FairMutex::new(term));
        let thread = EventLoop::new(term.clone(), listener, pty, true, false)?;
        let input = thread.channel();
        thread.spawn();
        SHELLS.with_borrow_mut(|all| {
            all.push(Running {
                shell: shell_id,
                master,
                agreed: None,
            });
        });
        let name = shell.rsplit('/').next().unwrap_or(shell);
        Ok(Session {
            term,
            title: name.to_owned(),
            folder,
            rang: false,
            size,
            input,
            events,
            drawn,
            shell: shell_id,
        })
    }

    /// Sends `bytes` to the shell as they are.
    pub fn send(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.input.send(Msg::Input(bytes));
        }
    }

    /// Sends what the user typed, and shows where it goes.
    pub fn typed(&self, bytes: Vec<u8>) {
        let mut term = self.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
        drop(term);
        self.send(bytes);
    }

    pub fn resize(&mut self, size: Size) {
        if self.size != size {
            self.size = size;
            self.term.lock().resize(size);
            let _ = self.input.send(Msg::Resize(size.window()));
        }
    }

    pub fn window(&self) -> WindowSize {
        self.size.window()
    }

    /// Whether there is something new to draw.
    pub fn changed(&self) -> bool {
        !self.drawn.swap(true, Relaxed)
    }

    /// What is on the screen, line by line.
    #[cfg(test)]
    pub fn text(&self) -> String {
        let term = self.term.lock();
        let mut out = String::new();
        for cell in term.grid().display_iter() {
            if cell.point.column.0 == 0 && !out.is_empty() {
                out.push('\n');
            }
            out.push(cell.c);
        }
        out
    }

    pub fn event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The list is gone already when the app ends.
        let _ = SHELLS.try_with(|all| all.borrow_mut().retain(|s| s.shell != self.shell));
        // The thread hangs up on the shell as it ends.
        let _ = self.input.send(Msg::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &Session) -> String {
        s.text().replace('\n', "")
    }

    fn until(done: impl Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_terminal_inside_a_terminal_may_be_at_a_prompt() {
        for name in [
            "sh",
            "zsh",
            "fish",
            "ssh",
            "mosh-client",
            "tmux",
            "screen",
            "script",
        ] {
            assert!(may_be_prompt(name));
        }
        assert!(!may_be_prompt("cat"));
    }

    #[test]
    fn runs_a_shell_and_hangs_up_on_it() {
        let size = Size {
            columns: 60,
            lines: 10,
        };
        let folder = std::env::temp_dir().canonicalize().unwrap();
        let start = || Session::start("/bin/sh", Some(folder.clone()), size, Arc::new(|| {}));
        let mut s = start().unwrap();
        s.send(&b"echo pid=$$= $((40 + 2)) $TERM; pwd -P\r"[..]);
        assert!(until(|| text(&s).contains("= 42 xterm-256color")));
        let place = folder.to_string_lossy().into_owned();
        assert!(until(|| text(&s).replace(' ', "").contains(&place)));
        assert!(s.changed() && !s.changed());
        s.resize(Size {
            columns: 33,
            lines: 7,
        });
        s.send(&b"stty size\r"[..]);
        assert!(until(|| text(&s).contains("7 33")));
        let shown = text(&s);
        s.send(&b"clear; echo pid=$$=\r"[..]);
        assert!(until(|| text(&s) != shown && text(&s).contains("pid=")));
        let pid = || {
            let shown = text(&s);
            let found = shown.split("pid=").filter_map(|p| p.split_once('='));
            found.filter_map(|(pid, _)| pid.parse::<u32>().ok()).last()
        };
        assert!(until(|| pid().is_some()));
        let pid = pid().unwrap().to_string();
        let runs = || {
            let ps = Command::new("/bin/ps").args(["-p", &pid]).output();
            ps.unwrap().status.success()
        };
        assert!(runs());
        // The shell may still be taking the terminal back.
        assert!(until(|| running().is_empty()));
        s.send(&b"sleep 60\r"[..]);
        assert!(until(|| names(&running()) == ["sleep"]));
        assert!(has_recipient(s.shell));
        let other = start().unwrap();
        assert!(!has_recipient(other.shell));
        assert!(to_end(Some(&[other.shell])).is_empty());
        assert_eq!(names(&to_end(None)), ["sleep"]);
        let shown = to_end(Some(&[s.shell]));
        agree(&shown);
        assert!(to_end(None).is_empty());
        assert_eq!(names(&running()), ["sleep"]);
        other.send(&b"sleep 60\r"[..]);
        // The group exists for an instant before the shell execs sleep.
        assert!(until(|| names(&to_end(None)) == ["sleep"]));
        assert!(has_recipient(other.shell));
        other.send(&b"\x03"[..]);
        // A job that has exited stops receiving input before its shell
        // takes the terminal back. Closing still waits for that handoff.
        assert!(until(|| to_end(None).is_empty()));
        assert!(!has_recipient(other.shell));
        drop(other);
        // Cancelling the quit and starting a new job in this same tab
        // does not give permission to end the second job.
        s.send(&b"\x03"[..]);
        assert!(until(|| running().is_empty()));
        s.send(&b"sleep 60\r"[..]);
        assert!(until(|| names(&running()) == ["sleep"]));
        assert_eq!(to_end(None), running());
        agree(&shown);
        assert_eq!(names(&to_end(None)), ["sleep"]);
        drop(s);
        assert!(running().is_empty());
        assert!(until(|| !runs()));

        let s = start().unwrap();
        s.send(&b"exit\r"[..]);
        assert!(until(|| matches!(s.event(), Some(Event::Exit))));
    }
}
