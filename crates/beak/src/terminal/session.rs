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

struct Running {
    shell: u32,
    /// When the user agreed to end what runs in it.
    agreed: Option<Instant>,
}

/// How long that holds: windows close and the app quits one after the other, but may also stay.
const HOLDS: Duration = Duration::from_secs(20);

/// Notes that what runs in `shells` may end, or in all of them.
pub fn agree(shells: Option<&[u32]>) {
    SHELLS.with_borrow_mut(|all| {
        let meant = all.iter_mut();
        for s in meant.filter(|s| shells.is_none_or(|of| of.contains(&s.shell))) {
            s.agreed = Some(Instant::now());
        }
    });
}

/// The programs that shells wait for, in all windows.
pub fn running() -> Vec<String> {
    running_in(&SHELLS.with_borrow(|all| all.iter().map(|s| s.shell).collect::<Vec<_>>()))
}

/// Those in `shells`, or in all, that the user has not agreed to end.
pub fn to_end(shells: Option<&[u32]>) -> Vec<String> {
    let agreed = |s: &Running| s.agreed.is_some_and(|at| at.elapsed() < HOLDS);
    let left: Vec<u32> = SHELLS.with_borrow(|all| {
        let left = all.iter().filter(|s| !agreed(s)).map(|s| s.shell);
        left.filter(|s| shells.is_none_or(|of| of.contains(s)))
            .collect()
    });
    running_in(&left)
}

/// Those that one of `shells` waits for.
pub fn running_in(shells: &[u32]) -> Vec<String> {
    if shells.is_empty() {
        return Vec::new();
    }
    let mut ps = Command::new("/bin/ps");
    let out = ps.args(["-axo", "pid=,pgid=,tpgid=,comm="]).output();
    out.map_or_else(
        |_| Vec::new(),
        |out| in_front(&String::from_utf8_lossy(&out.stdout), shells),
    )
}

/// The names of the programs that have the terminals of `shells`, by what `ps` lists.
fn in_front(listed: &str, shells: &[u32]) -> Vec<String> {
    let all: Vec<(u32, i64, i64, &str)> = listed.lines().filter_map(parse_process).collect();
    let of = |shell: &u32| {
        let (.., group, front, _) = *all.iter().find(|p| p.0 == *shell)?;
        let found = all.iter().find(|p| i64::from(p.0) == front)?;
        let name = found.3.rsplit('/').next()?;
        (front != group).then(|| name.trim_start_matches('-').to_owned())
    };
    shells.iter().filter_map(of).collect()
}

fn parse_process(line: &str) -> Option<(u32, i64, i64, &str)> {
    let (pid, rest) = line.trim().split_once(' ')?;
    let (group, rest) = rest.trim_start().split_once(' ')?;
    let (front, name) = rest.trim_start().split_once(' ')?;
    let numbers = (pid.parse().ok()?, group.parse().ok()?, front.parse().ok()?);
    Some((numbers.0, numbers.1, numbers.2, name.trim()))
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
        assert!(until(|| running() == ["sleep"]));
        drop(s);
        assert_eq!(running(), Vec::<String>::new());
        assert!(until(|| !runs()));

        let s = start().unwrap();
        s.send(&b"exit\r"[..]);
        assert!(until(|| matches!(s.event(), Some(Event::Exit))));
    }
}
