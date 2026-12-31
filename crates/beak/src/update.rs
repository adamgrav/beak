//! Looks for a new version of Beak on GitHub, and puts it in the place of this one.
//!
//! It only looks when asked to, or once a day if that is turned on, and downloads and restarts only
//! when told to. A new version has to be signed with the key in `update.pub`, and the app in it by
//! the same developer as this one and checked by Apple.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::{fs, panic, thread};

use rune::{Cursor, El, QuitReason, Tx, Waker, row, text};
use rune_kit::Kit;
use rune_update::apply::parse_macos_apply_argv;
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::{CheckCtx, Feed, FeedOutcome, GitHubReleasesFeed};
use rune_update::hooks::DefaultHooks;
use rune_update::machine::Target;
use rune_update::macos::{self, MacPlatform, MacUpdateConfig, receipt};
use rune_update::model::{DeliveryMode, PayloadFormat, UpdateError};
use rune_update::platform::Platform;
use rune_update::store::FileUpdateStore;
use rune_update::transport::{Transport, UreqTransport};
use rune_update::trust::{MacCertificate, MacTeamPolicy};

use crate::start::state_dir;
use crate::theme::{MODIFIED, SEPARATOR, hex};
use crate::{State, commands, kept, terminal, windows};

pub const RELEASES: &str = "https://github.com/adamgrav/beak/releases";
const ID: &str = "io.github.adamgrav.Beak";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TARGET: &str = "darwin-aarch64";
const LARGEST: u64 = 512 * 1024 * 1024;
const DAY: u64 = 24 * 60 * 60 * 1000;

const BUILT_HERE: &str = "This copy was built by hand, so it can\u{2019}t update itself";
const NO_PLACE: &str = "Move Beak to the Applications folder to update it";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    /// There is nothing newer.
    Current,
    Available,
    /// How much of it is there, in percent.
    Loading(u64),
    Ready,
    /// Programs that run in terminals would end.
    Busy(Vec<terminal::Job>),
    /// All windows are asked whether they can close.
    Restarting,
    /// The new version has to be installed by hand, for this reason.
    ByHand(&'static str),
    Failed(String),
    /// This is the new version, started by the one before.
    Updated,
}

enum Event {
    Is(Phase),
    Found(String, Arc<MacPlatform>),
    /// Whether every window can close.
    Decided(bool, Vec<terminal::Job>),
}

#[derive(Default)]
struct Updates {
    phase: Phase,
    version: String,
    app: Option<Arc<MacPlatform>>,
    events: Option<Receiver<Event>>,
    /// Nobody asked for the check that runs, so nobody wants to hear that it failed.
    quiet: bool,
    /// Goes up with every change, for each window to know whether it shows the last one.
    changes: u64,
}

// Windows are all drawn on one thread.
thread_local! {
    static UPDATES: RefCell<Updates> = RefCell::default();
}

fn set(phase: Phase) {
    UPDATES.with_borrow_mut(|u| {
        u.phase = phase;
        u.changes += 1;
    });
    windows::wake_all();
}

/// Forgets what needs no answer once it was seen.
pub fn settle() {
    match now() {
        Phase::Busy(_) => set(Phase::Ready),
        Phase::Current | Phase::Updated | Phase::ByHand(_) | Phase::Failed(_) => set(Phase::Idle),
        _ => {}
    }
}

#[cfg(test)]
pub fn pretend(phase: Phase) {
    set(phase);
}

/// What there is to say.
pub fn now() -> Phase {
    UPDATES.with_borrow(|u| u.phase.clone())
}

/// Tells the windows from another thread.
struct Teller {
    events: Sender<Event>,
    waker: Waker,
}

impl Teller {
    fn tell(&self, event: Event) {
        let _ = self.events.send(event);
        (self.waker)();
    }
}

fn teller(waker: Waker) -> Teller {
    let (events, receiver) = channel();
    UPDATES.with_borrow_mut(|u| u.events = Some(receiver));
    Teller { events, waker }
}

/// Does `work` on a thread of its own. What it returns is what is said in the end.
fn run(waker: Waker, work: impl FnOnce(&Teller) -> Result<Event, String> + Send + 'static) {
    let teller = teller(waker);
    thread::spawn(move || {
        let done = panic::catch_unwind(panic::AssertUnwindSafe(|| work(&teller)));
        let done = done.unwrap_or_else(|_| Err("Something went wrong in Beak.".to_owned()));
        teller.tell(done.unwrap_or_else(|e| Event::Is(Phase::Failed(plain(&e)))));
    });
}

/// What went wrong, for someone who doesn't know how releases are made.
fn plain(error: &str) -> String {
    let says = |what: &str| error.to_lowercase().contains(what);
    if says("checksum") || says("signature") || says("gatekeeper") {
        return "What GitHub sent is not a release signed by Beak\u{2019}s developer, so it was not \
                used."
            .to_owned();
    }
    error.to_owned()
}

/// Where new versions come from, and what is asked of them.
struct Origin {
    transport: Arc<dyn Transport>,
    key: [u8; 32],
    /// Whether Apple has to have checked the app.
    notarized: bool,
}

fn origin() -> Origin {
    #[cfg(feature = "tooling")]
    if let Some(folder) = std::env::var_os("BEAK_FEED").map(PathBuf::from) {
        let key = fs::read_to_string(folder.join("update.pub")).unwrap_or_default();
        return Origin {
            transport: Arc::new(testing::Folder(folder)),
            key: parse_key(&key).unwrap_or_default(),
            notarized: false,
        };
    }
    Origin {
        transport: Arc::new(UreqTransport::new()),
        key: parse_key(include_str!("../update.pub")).expect("a key of 32 bytes"),
        notarized: true,
    }
}

fn parse_key(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.trim();
    let digits = hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    let byte = |i: usize| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok();
    let bytes: Option<Vec<u8>> = (0..32).map(byte).collect();
    bytes.filter(|_| digits)?.try_into().ok()
}

fn developer() -> MacTeamPolicy {
    MacTeamPolicy::WithCertificate {
        teams: vec!["RB42W3E6T3".to_owned()],
        certificate: MacCertificate::DeveloperId,
    }
}

/// The releases on GitHub.
struct Releases;

impl Feed for Releases {
    fn id(&self) -> &'static str {
        "beak-releases"
    }

    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        let found = GitHubReleasesFeed::latest_download("adamgrav", "beak").check(ctx)?;
        if let FeedOutcome::Available(new) = &found {
            // The signature says nothing about where the archive is.
            let version = &new.offer.version;
            let url = format!("{RELEASES}/download/v{version}/Beak-{version}.zip");
            let expected = new.app == "beak"
                && new.artifact == "desktop"
                && new.channel == "stable"
                && new.target_key == TARGET
                && new.offer.sequence.is_some_and(|n| n > 0)
                && new.offer.delivery == DeliveryMode::InAppRestart
                && new.fallback.is_none()
                && version.split('.').count() == 3
                && version.split('.').all(|n| n.parse::<u32>().is_ok())
                && new.offer.payload.as_ref().is_some_and(|p| {
                    p.url == url
                        && p.format == PayloadFormat::Zip
                        && p.deltas.is_empty()
                        && (1..=LARGEST).contains(&p.size)
                });
            if !expected {
                return Err(UpdateError::verification("this is not a release of Beak"));
            }
        }
        Ok(found)
    }
}

/// The app that `exe` is in, as `version`, with its updates kept in `dir`.
fn platform(exe: &Path, version: &str, dir: &Path, origin: Origin) -> Option<MacPlatform> {
    let mut config = UpdaterConfig::new("Beak", version);
    config.bundle_id = ID.to_owned();
    config.prewarm = false;
    config.auto_check = false;
    config.updates_dir = Some(dir.to_owned());
    config.trust.ed25519_public_keys = vec![origin.key];
    config.trust.enforce_monotonic_sequence = true;
    config.trust.mac_team = developer();
    let mac = MacUpdateConfig {
        preferred_targets: vec![TARGET.to_owned()],
        require_gatekeeper: Some(origin.notarized),
        ..MacUpdateConfig::default()
    };
    let engine = Arc::new(UpdateEngine::new(
        config.clone(),
        Arc::new(Releases),
        origin.transport,
        Arc::new(FileUpdateStore::new(dir.join("state.json"))),
    ));
    MacPlatform::with_engine(exe, config, mac, engine, Arc::new(DefaultHooks))
}

fn updates_dir() -> Option<PathBuf> {
    Some(state_dir()?.join("Updates"))
}

fn check() -> Result<Event, String> {
    let by_hand = |why| Ok(Event::Is(Phase::ByHand(why)));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = updates_dir().ok_or("There is no place to keep updates in.")?;
    let origin = origin();
    let notarized = origin.notarized;
    // Without asking anyone, if it could not be replaced anyway.
    let app = macos::bundle_root_from_exe(&exe);
    if !app.is_some_and(|app| macos::verify_bundle(&app, ID, &developer(), notarized).is_ok()) {
        return by_hand(BUILT_HERE);
    }
    let Some(app) = platform(&exe, VERSION, &dir, origin) else {
        return by_hand(BUILT_HERE);
    };
    match app.check()? {
        Some(Target::Restart(version)) => Ok(Event::Found(version, Arc::new(app))),
        Some(_) => by_hand(NO_PLACE),
        None => Ok(Event::Is(Phase::Current)),
    }
}

/// Replaces the app if this was started for that, by the version before. Does not return then.
pub fn replace_if_asked() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|a| a != "--apply-update") {
        return;
    }
    // Anyone could start it like this, so it is told nothing that it doesn't know itself.
    let notarized = origin().notarized;
    let known = || {
        let a = parse_macos_apply_argv(&args)?;
        let dir = updates_dir()?;
        let staged = receipt::read_staged_receipt(&dir)?;
        let ready = staged.ready_dir(&dir)?;
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let as_known = a.updates == dir
            && a.wait != 0
            && a.relaunch
            && a.exe_rel == Path::new("Contents/MacOS/beak")
            && a.version == VERSION
            && staged.version == VERSION
            && a.sha256 == staged.sha256
            && a.ready_dir == ready
            && ready.parent()? == receipt::resolve_stage_root(&a.dest, &dir, "beak")
            && a.staged == ready.join("unpacked/Beak.app")
            && exe == a.staged.join(&a.exe_rel).canonicalize().ok()?
            && !a.dest.starts_with(&ready)
            && a.dest.canonicalize().ok()? == a.dest;
        let signed = |app: &Path| macos::verify_bundle(app, ID, &developer(), notarized).is_ok();
        (as_known && signed(&a.dest) && signed(&a.staged)).then_some(a)
    };
    let Some(mut a) = known() else {
        std::process::exit(2);
    };
    a.rest.clear();
    std::process::exit(macos::run_supervisor(&a, &Default::default(), None));
}

/// Names the version that was put in place of this one, until that has started.
fn updated_file() -> Option<PathBuf> {
    Some(state_dir()?.join("updated"))
}

/// Says when it last looked by itself. It is there only if that is turned on.
fn daily_file() -> Option<PathBuf> {
    Some(state_dir()?.join("daily-check"))
}

fn last_daily() -> Option<u64> {
    let text = fs::read_to_string(daily_file()?).ok()?;
    Some(text.trim().parse().unwrap_or(0))
}

pub fn is_daily() -> bool {
    last_daily().is_some()
}

fn note_daily(at: u64) -> std::io::Result<()> {
    let Some(file) = daily_file() else {
        return Ok(());
    };
    file.parent().map_or(Ok(()), fs::create_dir_all)?;
    fs::write(file, at.to_string())
}

/// Whether a day went by since `last`. A clock that was set back does not stop it for long.
fn is_due(last: u64, now: u64) -> bool {
    now.abs_diff(last) >= DAY
}

impl State {
    pub fn show_updates(&mut self) {
        if matches!(
            now(),
            Phase::Idle | Phase::Current | Phase::Updated | Phase::ByHand(_) | Phase::Failed(_)
        ) {
            self.check_for_update(false);
        }
        UPDATES.with_borrow_mut(|u| u.quiet = false);
        self.pill.open = true;
    }

    fn check_for_update(&mut self, quiet: bool) {
        let Some(waker) = self.waker.clone() else {
            return;
        };
        UPDATES.with_borrow_mut(|u| {
            u.quiet = quiet;
            u.app = None;
        });
        set(Phase::Checking);
        run(waker, |_| check());
    }

    pub fn set_daily(&mut self, on: bool) {
        let done = if on {
            note_daily(kept::now())
        } else {
            daily_file().map_or(Ok(()), fs::remove_file)
        };
        if let Err(e) = done {
            self.notice("Couldn\u{2019}t keep this setting", e.to_string());
        }
        // For the tick in the menu of every window.
        set(now());
    }

    /// Looks for a new version if it is time to.
    pub fn check_daily(&mut self) {
        let idle = matches!(now(), Phase::Idle | Phase::Current | Phase::Failed(_));
        if idle && !self.pill.open && last_daily().is_some_and(|last| is_due(last, kept::now())) {
            // Noted first: if it fails, tomorrow is soon enough.
            if note_daily(kept::now()).is_ok() {
                self.check_for_update(true);
            }
        }
    }

    pub fn load_update(&mut self) {
        let app = UPDATES.with_borrow(|u| u.app.clone());
        let (Some(app), Some(waker)) = (app, self.waker.clone()) else {
            return;
        };
        set(Phase::Loading(0));
        run(waker, move |teller| {
            let last = std::cell::Cell::new(0);
            app.stage(&|step, done, all| {
                let percent = done.saturating_mul(100).checked_div(all).unwrap_or(0);
                if step.downloads() && last.replace(percent) != percent {
                    teller.tell(Event::Is(Phase::Loading(percent)));
                }
            })?;
            Ok(Event::Is(Phase::Ready))
        });
    }

    /// Restarts with the new version, unless something is running that would end. That is said first.
    pub fn restart_updated(&mut self) {
        if now() != Phase::Ready {
            return;
        }
        self.pill.open = true;
        self.restart_anyway();
    }

    pub fn restart_anyway(&mut self) {
        let shown = match now() {
            Phase::Ready => Vec::new(),
            Phase::Busy(jobs) => jobs,
            _ => return,
        };
        let running = terminal::running();
        if running.iter().any(|j| !shown.contains(j)) {
            set(Phase::Busy(running));
            return;
        }
        let (Some(waker), Some(handle)) = (self.waker.clone(), self.handle.get()) else {
            set(Phase::Failed("Quit Beak and open it again.".to_owned()));
            return;
        };
        set(Phase::Restarting);
        terminal::agree(&running);
        let teller = teller(waker);
        // Any window may still ask about something, and be told not to go on.
        handle.request_quit_then(QuitReason::Update, move |yes| {
            teller.tell(Event::Decided(yes, running));
        });
    }

    /// Takes in what became of an update. Says whether this window shows something else now.
    pub fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        loop {
            let event = UPDATES.with_borrow_mut(|u| match u.events.as_ref()?.try_recv() {
                Ok(event) => Some(event),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    u.events = None;
                    None
                }
            });
            let Some(event) = event else {
                break;
            };
            match event {
                Event::Is(phase) => {
                    let quiet = UPDATES.with_borrow(|u| u.quiet);
                    let news = !matches!(phase, Phase::Failed(_) | Phase::ByHand(_));
                    set(if quiet && !news { Phase::Idle } else { phase });
                }
                Event::Found(version, app) => {
                    UPDATES.with_borrow_mut(|u| {
                        u.version = version;
                        u.app = Some(app);
                    });
                    set(Phase::Available);
                }
                Event::Decided(false, _) => set(Phase::Ready),
                Event::Decided(true, shown) => self.finish_restart(&shown, terminal::running(), tx),
            }
        }
        let changes = UPDATES.with_borrow(|u| u.changes);
        let news = std::mem::replace(&mut self.updates_seen, changes) != changes;
        if news {
            self.update_menu();
        }
        news
    }

    fn update_menu(&mut self) {
        let shows = commands::menu_shows();
        if self.menu_shows != shows
            && let Some(handle) = self.handle.get()
            && handle.set_menu(commands::menu_items()).is_ok()
        {
            self.menu_shows = shows;
        }
    }

    fn finish_restart(
        &mut self,
        shown: &[terminal::Job],
        running: Vec<terminal::Job>,
        tx: &mut Tx,
    ) {
        if running.iter().any(|j| !shown.contains(j)) {
            // A file or Git operation delayed us. Withdraw approval before
            // asking about another job, so a later Quit asks in its own right.
            tx.cancel_quit();
            set(Phase::Busy(running));
            self.pill.open = true;
        } else {
            self.replace_app(tx);
        }
    }

    /// Hands over to the new version, which waits until this one is gone.
    fn replace_app(&mut self, tx: &mut Tx) {
        let app = UPDATES.with_borrow(|u| u.app.clone());
        match app.map_or(Err("It is gone.".to_owned()), |app| app.install()) {
            Ok(()) => {
                let version = UPDATES.with_borrow(|u| u.version.clone());
                // Without this, the new version only says nothing.
                let _ = updated_file().map(|file| fs::write(file, version));
                tx.quit();
            }
            Err(e) => {
                tx.cancel_quit();
                set(Phase::Failed(e));
                self.pill.open = true;
            }
        }
    }

    /// Says so if this is the first start of a new version.
    pub fn tell_updated(&mut self) {
        let Some(file) = updated_file() else {
            return;
        };
        let version = fs::read_to_string(&file);
        let _ = fs::remove_file(file);
        if version.is_ok_and(|v| v == VERSION) {
            set(Phase::Updated);
            self.pill.open = true;
        }
    }

    /// Says so if the last update failed after the app was gone.
    pub fn tell_failed_update(&mut self) {
        let failed = updates_dir().and_then(|dir| receipt::take_apply_failure(&dir));
        if let Some(why) = failed {
            self.notice(
                "Beak couldn\u{2019}t be updated",
                format!("This is still version {VERSION}.\n{why}"),
            );
        }
    }
}

/// In the title bar while there is something to do, for whoever has not asked.
pub fn button(k: &Kit) -> Option<El> {
    let label = match now() {
        Phase::Available => "Update available".to_owned(),
        Phase::Loading(percent) => format!("Downloading {percent}%"),
        Phase::Ready | Phase::Busy(_) => "Restart to update".to_owned(),
        _ => return None,
    };
    let button = row()
        .key("update")
        .h(24.0)
        .px(8.0)
        .center()
        .shrink_by(0.0)
        .radius(5.0)
        .hover(hex(SEPARATOR))
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.clone())
        .on_press(|s: &mut State, _: &mut Tx| {
            if now() == Phase::Ready {
                s.restart_updated();
            } else {
                s.show_updates();
            }
        })
        .child(text(label).font(k.ty.ui).color(hex(MODIFIED)));
    Some(button)
}

#[cfg(any(test, feature = "tooling"))]
mod testing {
    use std::fs::File;
    use std::path::PathBuf;

    use rune_update::transport::{HttpRequest, HttpResponse, Transport, TransportError};

    /// Answers with the files of a folder in place of those of a release.
    pub struct Folder(pub PathBuf);

    impl Transport for Folder {
        fn get(&self, asked: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let name = asked.url.rsplit('/').next().unwrap_or_default();
            let found = File::open(self.0.join(name));
            let file: Box<dyn std::io::Read + Send> = match found {
                Ok(file) => Box::new(file),
                Err(_) => Box::new(std::io::empty()),
            };
            Ok(HttpResponse {
                status: if self.0.join(name).is_file() {
                    200
                } else {
                    404
                },
                headers: Vec::new(),
                body: file,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use rune_update::packaging::manifest::{
        Ed25519Keypair, ManifestBuildInput, TargetArtifactInput, build_and_sign_manifest,
        generate_keypair, sha256_reader,
    };

    use super::*;

    #[test]
    fn a_new_job_cancels_the_approved_update_quit() {
        let mut state = State::load("main".into(), None);
        let mut tx = Tx::default();
        set(Phase::Restarting);
        let shown = terminal::Job::example("cargo");
        let new_job = terminal::Job::example("git");
        state.finish_restart(&[shown], vec![new_job.clone()], &mut tx);
        assert_eq!(now(), Phase::Busy(vec![new_job]));
        assert!(state.pill.open);
        let mut cancel = Tx::default();
        cancel.cancel_quit();
        assert_eq!(
            tx.cold().unwrap().quit_consent,
            cancel.cold().unwrap().quit_consent
        );
    }

    /// A copy of the app of version 0.1.0, and a folder with a release.
    struct Setup {
        dir: PathBuf,
        key: [u8; 32],
    }

    impl Setup {
        fn new(name: &str, key: &Ed25519Keypair) -> Setup {
            let dir = std::env::temp_dir().join(format!("beak-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let app = dir.join("Beak.app/Contents");
            fs::create_dir_all(app.join("MacOS")).unwrap();
            fs::create_dir_all(dir.join("feed")).unwrap();
            let plist = include_str!("../bundle/Info.plist").replace("VERSION", "0.1.0");
            fs::write(app.join("Info.plist"), plist).unwrap();
            fs::write(app.join("MacOS/beak"), "old").unwrap();
            Setup {
                key: parse_key(&key.public_key_hex()).unwrap(),
                dir: dir.canonicalize().unwrap(),
            }
        }

        fn release(&self, key: &Ed25519Keypair, version: &str, sequence: u64) {
            let zip = b"not much of an app";
            let (size, checksum) = sha256_reader(&mut zip.as_slice()).unwrap();
            let input = ManifestBuildInput {
                app: "beak".into(),
                artifact: "desktop".into(),
                channel: "stable".into(),
                sequence,
                version: version.into(),
                rollout_percent: 100,
                required: false,
                notes: None,
                targets: vec![TargetArtifactInput {
                    target_key: TARGET.into(),
                    url: format!("{RELEASES}/download/v{version}/Beak-{version}.zip"),
                    size,
                    checksum,
                    patches: Vec::new(),
                }],
            };
            let feed = self.dir.join("feed");
            let manifest = build_and_sign_manifest(&input, Some(key.secret_key())).unwrap();
            fs::write(feed.join("latest.json"), manifest).unwrap();
            fs::write(feed.join(format!("Beak-{version}.zip")), zip).unwrap();
        }

        fn change(&self, from: &str, to: &str) {
            let file = self.dir.join("feed/latest.json");
            let text = fs::read_to_string(&file).unwrap();
            assert!(text.contains(from));
            fs::write(file, text.replace(from, to)).unwrap();
        }

        fn app(&self) -> MacPlatform {
            let exe = self.dir.join("Beak.app/Contents/MacOS/beak");
            let origin = Origin {
                transport: Arc::new(testing::Folder(self.dir.join("feed"))),
                key: self.key,
                notarized: false,
            };
            platform(&exe, "0.1.0", &self.dir.join("Updates"), origin).unwrap()
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn takes_only_newer_releases_signed_with_the_key() {
        let (key, other) = (generate_keypair().unwrap(), generate_keypair().unwrap());
        let s = Setup::new("releases", &key);
        s.release(&key, "0.1.0", 1);
        assert_eq!(s.app().check().unwrap(), None);
        s.release(&other, "0.2.0", 2);
        assert!(s.app().check().is_err());
        s.release(&key, "0.2.0", 2);
        s.change("0.2.0", "0.3.0");
        assert!(s.app().check().is_err());
        s.release(&key, "0.2.0", 2);
        s.change("github.com", "example.org");
        assert!(s.app().check().is_err());
        s.release(&key, "0.2.0", 2);
        let found = s.app().check().unwrap();
        assert_eq!(found, Some(Target::Restart("0.2.0".to_owned())));
        // Someone offers one that was replaced since.
        s.release(&key, "0.1.5", 1);
        assert!(s.app().check().is_err());
    }

    #[test]
    fn leaves_the_app_alone_when_the_download_is_wrong() {
        let key = generate_keypair().unwrap();
        let s = Setup::new("download", &key);
        s.release(&key, "0.2.0", 2);
        // The last one is what was signed, but there is no app in it.
        for zip in ["not much", "Not much of an app", "not much of an app"] {
            fs::write(s.dir.join("feed/Beak-0.2.0.zip"), zip).unwrap();
            let app = s.app();
            assert!(matches!(app.check().unwrap(), Some(Target::Restart(_))));
            assert!(app.stage(&|_, _, _| {}).is_err());
            assert!(app.install().is_err());
            let exe = s.dir.join("Beak.app/Contents/MacOS/beak");
            assert_eq!(fs::read_to_string(exe).unwrap(), "old");
        }
    }

    #[test]
    fn knows_its_key_and_when_a_day_is_over() {
        assert!(parse_key(include_str!("../update.pub")).is_some());
        assert!(parse_key("12").is_none());
        assert!(!is_due(DAY, DAY + 1));
        assert!(is_due(DAY, 2 * DAY) && is_due(9 * DAY, DAY));
    }
}
