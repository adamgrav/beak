//! Running Git in a way that can be stopped: a hook or a prompt for a key may wait for ever.
use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};

/// How long Git has to put its files in order when it is stopped.
const GRACE: Duration = Duration::from_secs(2);
/// How often a program that is done talking is asked whether it ended.
const PAUSE: Duration = Duration::from_millis(2);
/// How often a program that is not is asked, once it was stopped.
const LOOK: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Running {
    /// Nothing else is to be started.
    stopped: bool,
    /// Each leads a group of its own, with what it started.
    groups: Vec<u32>,
}

/// Stops what runs under its [`watch`](Stop::watch).
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<Running>>);

impl Stop {
    fn lock(&self) -> MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f`, of which [`stop`](Stop::stop) stops every program until it is done. Having been
    /// stopped before means nothing.
    pub fn watch<T>(&self, f: impl FnOnce() -> T) -> T {
        self.lock().stopped = false;
        let mut place = Place::here();
        place.stop = Some(self.clone());
        place.with(f)
    }

    /// Stops what runs now and what would come after it. Those that don't go are killed.
    pub fn stop(&self) {
        let mut running = self.lock();
        running.stopped = true;
        if running.groups.is_empty() {
            return;
        }
        signal(&running.groups, Signal::TERM);
        let asked = running.groups.clone();
        drop(running);
        let all = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(GRACE);
            let running = all.lock();
            // Only those that still run: the others' numbers may be of something else by now.
            let left = asked.into_iter().filter(|g| running.groups.contains(g));
            signal(&left.collect::<Vec<_>>(), Signal::KILL);
        });
    }

    fn is_stopped(&self) -> bool {
        self.lock().stopped
    }
}

fn signal(groups: &[u32], signal: Signal) {
    for group in groups {
        if let Some(pid) = i32::try_from(*group).ok().and_then(Pid::from_raw) {
            let _ = kill_process_group(pid, signal);
        }
    }
}

/// What is said of a program that was stopped.
pub const STOPPED: &str = "It was stopped.";

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, STOPPED)
}

/// How the programs that this thread starts are run.
#[derive(Clone, Default)]
pub(crate) struct Place {
    stop: Option<Stop>,
    /// They don't wait to be told of the user's environment.
    pub hasty: bool,
}

thread_local! {
    static PLACE: RefCell<Place> = RefCell::default();
}

impl Place {
    /// That of this thread, to hand on to others that it starts.
    pub fn here() -> Place {
        PLACE.with_borrow(Place::clone)
    }

    pub fn with<T>(self, f: impl FnOnce() -> T) -> T {
        struct Back(Place);
        impl Drop for Back {
            fn drop(&mut self) {
                PLACE.set(std::mem::take(&mut self.0));
            }
        }
        let _back = Back(PLACE.replace(self));
        f()
    }
}

/// Runs `command` with `input`, and returns what it said, and whether it took all of the input.
pub(crate) fn run(command: &mut Command, input: &[u8]) -> io::Result<(Output, io::Result<()>)> {
    let stop = Place::here().stop.unwrap_or_default();
    command
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = {
        // It can't be stopped before it is known.
        let mut running = stop.lock();
        if running.stopped {
            return Err(stopped());
        }
        let child = command.spawn()?;
        running.groups.push(child.id());
        child
    };
    let writer = child.stdin.take().map(|mut stdin| {
        let input = input.to_vec();
        std::thread::spawn(move || stdin.write_all(&input))
    });
    let (sender, said) = channel();
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as _),
        child.stderr.take().map(|p| Box::new(p) as _),
    ];
    for (i, pipe) in pipes.into_iter().enumerate() {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let read = pipe.map_or(Ok(0), |mut p| p.read_to_end(&mut text));
            let _ = sender.send((i, read.map(|_| text)));
        });
    }
    let mut out = [Vec::new(), Vec::new()];
    let mut left = out.len();
    while left > 0 {
        match said.recv_timeout(LOOK) {
            Ok((i, text)) => {
                out[i] = text?;
                left -= 1;
            }
            // Something that it started and that left its group may hold on to the pipes.
            Err(RecvTimeoutError::Timeout) if stop.is_stopped() => {
                if ended(&mut child, &stop)?.is_some() {
                    return Err(stopped());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = loop {
        if let Some(status) = ended(&mut child, &stop)? {
            break status;
        }
        std::thread::sleep(PAUSE);
    };
    if stop.is_stopped() && !status.success() {
        return Err(stopped());
    }
    let written = writer.map_or(Ok(()), |w| w.join().expect("writer thread"));
    let [stdout, stderr] = out;
    let out = Output {
        status,
        stdout,
        stderr,
    };
    Ok((out, written))
}

/// How `child` ended, if it did. Its number is free for another program from then on, so that
/// it is forgotten at the same time.
fn ended(child: &mut Child, stop: &Stop) -> io::Result<Option<std::process::ExitStatus>> {
    let mut running = stop.lock();
    let status = child.try_wait()?;
    if status.is_some() {
        running.groups.retain(|g| *g != child.id());
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn sh(script: &str) -> Command {
        let mut sh = Command::new("/bin/sh");
        sh.args(["-c", script]);
        sh
    }

    #[test]
    fn says_what_a_program_said() {
        let (out, written) = run(&mut sh("cat; echo no >&2; exit 3"), b"yes").unwrap();
        assert_eq!((&*out.stdout, &*out.stderr), (&b"yes"[..], &b"no\n"[..]));
        assert_eq!(out.status.code(), Some(3));
        assert!(written.is_ok());
        let much = vec![b'x'; 1 << 20];
        assert_eq!(run(&mut sh("cat"), &much).unwrap().0.stdout, much);
        assert!(run(&mut Command::new("/no/such/program"), b"").is_err());
    }

    /// Stops `script` once it runs, and returns how long that took.
    fn stops(script: &str) -> Duration {
        let stop = Stop::default();
        let watched = stop.clone();
        let script = script.to_owned();
        let runs = std::thread::spawn(move || {
            watched.watch(|| {
                let first = run(&mut sh(&script), b"").map(drop);
                // Nothing comes after it either.
                (first, run(&mut sh("true"), b"").map(drop))
            })
        });
        while stop.lock().groups.is_empty() {
            std::thread::sleep(PAUSE);
        }
        std::thread::sleep(LOOK);
        let start = Instant::now();
        stop.stop();
        let (first, second) = runs.join().unwrap();
        for done in [first, second] {
            assert_eq!(done.unwrap_err().kind(), io::ErrorKind::Interrupted);
        }
        assert!(stop.lock().groups.is_empty());
        // It is of use again.
        assert!(stop.watch(|| run(&mut sh("true"), b"")).is_ok());
        start.elapsed()
    }

    #[test]
    fn stops_a_program_and_what_it_started() {
        assert!(stops("sleep 60 & sleep 60; wait") < GRACE);
        assert!(stops("sleep 60") < GRACE);
        // One that doesn't listen.
        let long = stops("trap '' TERM; while :; do sleep 1; done");
        assert!(long >= GRACE && long < 5 * GRACE, "{long:?}");
    }
}
