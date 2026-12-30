//! A browser of ARK's own, for a computer that has none (ADR 0177).
//!
//! When no Chrome, Edge or Brave is installed, ARK fetches the Chrome for Testing build pinned
//! in [`pins`], on first need, and runs that. One [`Getter`] per process owns the fetch; what
//! it is doing is a [`GetState`] that moves only through [`GetState::apply`], and the Browser
//! pane and agents read it ([`Unready`]).
//!
//! On disk, under the getter's folder (0700):
//!
//! | Path | Holds |
//! |---|---|
//! | `<version>-<platform>/` | a complete copy. It exists only once every file is in place |
//! | `<version>-<platform>/in-use` | held shared by every process that may start Chrome from the copy, for its life. Cleaning takes it exclusive and skips the copy when it cannot |
//! | `.get-<id>/lock` | held by the process that fetches; touched while bytes or entries move |
//! | `.get-<id>/archive.zip` | the download so far, resumed with a range request |
//! | `.get-<id>/unpack/` | the archive after the hash matched; renamed to the copy when it ran |
//!
//! The sha256 pinned in `pins.rs`, reviewed with the commit that changed it, is the trust
//! anchor. Nothing is unpacked before the whole archive matched it.

mod pins;

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use futures::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub use pins::{PINNED_ON, PINS};

/// Where Google serves the archives.
const GOOGLE: &str = "https://storage.googleapis.com/chrome-for-testing-public";
/// What an archive may unpack to. Chrome has a few thousand entries and about 0.5 GB.
#[derive(Clone, Copy)]
struct Limits {
    entries: usize,
    bytes: u64,
}

const LIMITS: Limits = Limits {
    entries: 50_000,
    bytes: 2 << 30,
};
/// A link's target is a path, never a file.
const MAX_LINK: u64 = 4096;
/// Failures of a corrupt archive in a row before the retries slow down.
const QUICK_RETRIES: u32 = 3;

/// The systems Chrome for Testing is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacArm64,
    MacX64,
    Linux64,
    Win64,
}

impl Platform {
    /// This computer's, or `None` where there is no build (Linux or Windows on ARM).
    pub fn current() -> Option<Platform> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(Platform::MacArm64),
            ("macos", "x86_64") => Some(Platform::MacX64),
            ("linux", "x86_64") => Some(Platform::Linux64),
            ("windows", "x86_64") => Some(Platform::Win64),
            _ => None,
        }
    }

    /// The name in the download address.
    pub fn name(self) -> &'static str {
        match self {
            Platform::MacArm64 => "mac-arm64",
            Platform::MacX64 => "mac-x64",
            Platform::Linux64 => "linux64",
            Platform::Win64 => "win64",
        }
    }
}

/// One archive, as measured by `scripts/browser-pins.mjs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    pub platform: Platform,
    pub version: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    /// The program, as a path inside the archive.
    pub exe: &'static str,
}

impl Pin {
    fn folder(&self) -> String {
        format!("{}-{}", self.version, self.platform.name())
    }

    fn url(&self, base: &str) -> String {
        let p = self.platform.name();
        format!("{base}/{}/{p}/chrome-{p}.zip", self.version)
    }
}

/// Where the archives come from.
#[derive(Clone, Debug, Default)]
pub enum Source {
    /// Google, the pins of this build.
    #[default]
    Pinned,
    /// Archives under `base` with these pins (tests, a mirror). The hash is still checked.
    Given { base: String, pins: Vec<Pin> },
    /// Never fetch (`ARK_BROWSER_GET=off`).
    Off,
}

impl Source {
    /// The base address and pin for this computer, if there is one.
    fn pin(&self) -> Option<(String, Pin)> {
        let platform = Platform::current()?;
        match self {
            Source::Pinned => PINS
                .iter()
                .find(|p| p.platform == platform)
                .map(|p| (GOOGLE.to_string(), *p)),
            Source::Given { base, pins } => pins
                .iter()
                .find(|p| p.platform == platform)
                .map(|p| (base.clone(), *p)),
            Source::Off => None,
        }
    }

    fn https_only(&self) -> bool {
        matches!(self, Source::Pinned)
    }
}

/// What only the person can fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    /// No build for this computer, fetching is off, or the system lacks what Chrome needs.
    Install,
    /// The disk is full.
    NoSpace,
}

/// Why an attempt ended. The cause goes to the log where it is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GetError {
    /// The link failed or the server answered wrongly. Retried.
    Network,
    /// The archive is not the pinned one. Deleted, retried.
    Hash,
    /// The archive would not unpack. Deleted, retried.
    Unpack,
    /// Another disk error. Retried.
    Disk,
    NoSpace,
    Install,
}

/// What the getter is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GetState {
    #[default]
    Idle,
    Fetching {
        done: u64,
        total: u64,
        stalled: bool,
        stuck: bool,
    },
    Checking,
    Unpacking,
    Ready(PathBuf),
    /// An attempt failed and the next one waits.
    Waiting {
        stuck: bool,
    },
    Failed(Unavailable),
}

/// What happens to the getter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GetEvent {
    /// An attempt begins, for an archive of this many bytes.
    Start(u64),
    /// This many bytes are on disk.
    Bytes(u64),
    /// No byte came for a while.
    Stalled,
    /// No byte came for the stuck bound.
    Stuck,
    Fetched,
    Checked,
    /// A good copy is in place, at this program.
    Unpacked(PathBuf),
    Error(GetError),
    /// Nobody asked lately: wait for the next need.
    Rest,
    /// Ask again from the start.
    Again,
}

impl GetState {
    /// The one transition. An event that means nothing in a state leaves it as it is.
    pub fn apply(self, event: GetEvent) -> GetState {
        use GetEvent as E;
        use GetState as S;
        match (self, event) {
            (S::Ready(_) | S::Failed(_), E::Again) => S::Idle,
            (ready @ S::Ready(_), _) => ready,
            (_, E::Unpacked(path)) => S::Ready(path),
            (failed @ S::Failed(_), _) => failed,
            (S::Idle, E::Start(total)) => S::Fetching {
                done: 0,
                total,
                stalled: false,
                stuck: false,
            },
            (S::Waiting { stuck }, E::Start(total)) => S::Fetching {
                done: 0,
                total,
                stalled: false,
                stuck,
            },
            (S::Waiting { .. }, E::Rest) => S::Idle,
            (S::Waiting { .. }, E::Stuck) => S::Waiting { stuck: true },
            (
                S::Fetching {
                    done,
                    total,
                    stalled,
                    ..
                },
                E::Stuck,
            ) => S::Fetching {
                done,
                total,
                stalled,
                stuck: true,
            },
            (S::Fetching { total, .. }, E::Bytes(done)) => S::Fetching {
                done: done.min(total),
                total,
                stalled: false,
                stuck: false,
            },
            (
                S::Fetching {
                    done, total, stuck, ..
                },
                E::Stalled,
            ) => S::Fetching {
                done,
                total,
                stalled: true,
                stuck,
            },
            (S::Fetching { .. }, E::Fetched) => S::Checking,
            (S::Checking, E::Checked) => S::Unpacking,
            (_, E::Error(GetError::NoSpace)) => S::Failed(Unavailable::NoSpace),
            (_, E::Error(GetError::Install)) => S::Failed(Unavailable::Install),
            (state, E::Error(_)) => S::Waiting {
                stuck: matches!(
                    state,
                    S::Waiting { stuck: true } | S::Fetching { stuck: true, .. }
                ),
            },
            (state, _) => state,
        }
    }

    /// What a window or an agent is told while there is no browser to run yet.
    fn unready(&self) -> Option<Unready> {
        match self {
            GetState::Ready(_) => None,
            GetState::Idle => Some(Unready::getting(None, false, false)),
            GetState::Fetching {
                done,
                total,
                stalled,
                stuck,
            } => Some(Unready::getting(
                Some(percent(*done, *total)),
                *stalled,
                *stuck,
            )),
            GetState::Checking | GetState::Unpacking => {
                Some(Unready::getting(Some(100), false, false))
            }
            GetState::Waiting { stuck } => Some(Unready::getting(None, true, *stuck)),
            GetState::Failed(why) => Some(Unready::Unavailable { why: *why }),
        }
    }
}

fn percent(done: u64, total: u64) -> u8 {
    (done.saturating_mul(100) / total.max(1)).min(99) as u8
}

/// Why there is no browser to run yet. This is what crosses to a window: no text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Unready {
    Getting {
        /// `None` until the size of what arrives is known, and while retrying.
        percent: Option<u8>,
        /// Nothing arrives now.
        stalled: bool,
        /// Nothing has arrived for a long time: the person may install a browser.
        stuck: bool,
    },
    Unavailable {
        why: Unavailable,
    },
}

impl Unready {
    fn getting(percent: Option<u8>, stalled: bool, stuck: bool) -> Unready {
        Unready::Getting {
            percent,
            stalled,
            stuck,
        }
    }

    /// For an agent or a log; never shown in a window.
    pub fn words(&self) -> String {
        match self {
            Unready::Getting { percent: Some(p), .. } => format!(
                "The browser is still being set up on this computer ({p}%). Try again in a few minutes."
            ),
            Unready::Getting { .. } => "The browser is still being set up on this computer. Try again in a few minutes.".into(),
            Unready::Unavailable { why: Unavailable::Install } => "There is no Chrome, Edge or Brave on this computer, and ARK cannot set up a browser of its own here. Ask the person to install one.".into(),
            Unready::Unavailable { why: Unavailable::NoSpace } => "There is not enough free disk space on this computer to set up the browser. Ask the person to free up 1 GB.".into(),
        }
    }
}

/// A browser to run, or why not yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    Ready(PathBuf),
    Unready(Unready),
}

/// Every wait and cap of a fetch. The defaults are the product; tests shorten them.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub connect: Duration,
    /// From sending the request to its headers.
    pub headers: Duration,
    /// No byte for this long ends the attempt.
    pub body_idle: Duration,
    /// No byte for this long makes the bar dim.
    pub stall: Duration,
    /// The lock is touched this often while bytes or entries move.
    pub beat: Duration,
    /// Another process fetches only while its lock was touched this lately.
    pub fresh: Duration,
    pub unpack: Duration,
    pub version: Duration,
    /// No byte for this long: the pane says what the person can do.
    pub stuck: Duration,
    /// Someone asked this lately: retry. Nobody did: rest until the next need.
    pub asked: Duration,
    /// How often another process's fetch is looked at.
    pub poll: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// The slowest retry of an archive that is wrong.
    pub integrity_max: Duration,
}

impl Default for Bounds {
    fn default() -> Self {
        let s = Duration::from_secs;
        Bounds {
            connect: s(15),
            headers: s(30),
            body_idle: s(60),
            stall: s(5),
            beat: s(10),
            fresh: s(30),
            unpack: s(300),
            version: s(20),
            stuck: s(600),
            asked: s(10),
            poll: Duration::from_millis(500),
            backoff_min: s(2),
            backoff_max: s(60),
            integrity_max: s(3600),
        }
    }
}

/// How long to wait after the `streak`th failure in a row of this kind.
fn backoff(error: GetError, streak: u32, bounds: &Bounds) -> Duration {
    let (free, cap) = match error {
        GetError::Hash | GetError::Unpack => (QUICK_RETRIES, bounds.integrity_max),
        _ => (0, bounds.backoff_max),
    };
    let Some(steps) = streak.checked_sub(free + 1) else {
        return Duration::ZERO;
    };
    bounds
        .backoff_min
        .saturating_mul(2u32.saturating_pow(steps.min(31)))
        .min(cap)
}

/// An attempt that ended: the kind to act on and the cause to log.
struct Failure {
    kind: GetError,
    cause: String,
}

impl Failure {
    fn new(kind: GetError, cause: impl std::fmt::Display) -> Failure {
        Failure {
            kind,
            cause: cause.to_string(),
        }
    }

    fn io(context: &str, error: std::io::Error) -> Failure {
        let kind = if error.kind() == std::io::ErrorKind::StorageFull {
            GetError::NoSpace
        } else {
            GetError::Disk
        };
        Failure::new(kind, format!("{context}: {error}"))
    }
}

/// The lock of a fetch folder, held while the process fetches into it.
struct Held(ark_os::lock::Locked);

impl Held {
    fn take(folder: &Path) -> Result<Held, Failure> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(folder.join("lock"))
            .map_err(|e| Failure::io("the lock file", e))?;
        file.try_lock().map_err(|e| {
            Failure::new(GetError::Disk, format!("the fetch folder is in use: {e}"))
        })?;
        Ok(Held(ark_os::lock::Locked(file)))
    }

    fn beat(&self) {
        if let Err(error) = self.0.set_modified(SystemTime::now()) {
            tracing::debug!(%error, "the fetch lock could not be touched");
        }
    }
}

/// What another process's fetch folder says.
enum Probe {
    /// Nothing to go by: left alone.
    Unknown,
    /// A process holds the lock. `fresh` when it touched the lock lately.
    Busy { fresh: bool },
    /// Nobody holds it. This is the lock, taken.
    Free(std::fs::File),
}

fn probe(folder: &Path, fresh: Duration) -> Probe {
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(folder.join("lock"))
    else {
        return Probe::Unknown;
    };
    match file.try_lock() {
        Ok(()) => Probe::Free(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            let touched = file.metadata().and_then(|m| m.modified());
            Probe::Busy {
                fresh: touched.is_ok_and(|t| t.elapsed().is_ok_and(|age| age < fresh)),
            }
        }
        Err(std::fs::TryLockError::Error(_)) => Probe::Unknown,
    }
}

/// The fetch folders in `root` that are not `own`.
fn others(root: &Path, own: &str) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with(".get-") && name != own
        })
        .map(|e| e.path())
        .collect()
}

/// A complete copy's program, or `None`.
fn installed(target: &Path, pin: &Pin) -> Option<PathBuf> {
    Some(target.join(pin.exe)).filter(|p| p.is_file())
}

/// `1.2.3` as numbers, for putting versions in order.
fn version_key(version: &str) -> Vec<u32> {
    version
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// Complete copies of this platform that are not `current`, newest first.
fn older_copies(root: &Path, pin: &Pin) -> Vec<(String, PathBuf)> {
    let suffix = format!("-{}", pin.platform.name());
    let current = pin.folder();
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let version = name.strip_suffix(&suffix)?.to_string();
            (name != current && version.chars().all(|c| c.is_ascii_digit() || c == '.'))
                .then(|| (version, e.path()))
        })
        .collect();
    found.sort_by_key(|(version, _)| std::cmp::Reverse(version_key(version)));
    found
}

/// One process's fetch of the browser.
pub struct Getter {
    source: Source,
    root: PathBuf,
    bounds: Bounds,
    /// The name of this process's fetch folder. The process id, except in tests.
    id: u32,
    state: tokio::sync::watch::Sender<GetState>,
    asked: Mutex<Option<Instant>>,
    /// The shared locks on the copies this process may start Chrome from, kept for its life.
    uses: Mutex<Vec<(PathBuf, std::fs::File)>>,
}

/// The task of one fetch: its two failure streaks and when a byte last arrived.
struct Run {
    pin: Pin,
    base: String,
    progress: Instant,
    network: u32,
    integrity: u32,
}

impl Getter {
    /// A getter whose copies and partial downloads live under `root`. Old copies and the
    /// folders of fetches that ended are removed once the current copy is in place.
    pub fn new(root: impl Into<PathBuf>, source: Source, bounds: Bounds, id: u32) -> Arc<Getter> {
        let getter = Arc::new(Getter {
            source,
            root: root.into(),
            bounds,
            id,
            state: tokio::sync::watch::channel(GetState::Idle).0,
            asked: Mutex::new(None),
            uses: Mutex::new(Vec::new()),
        });
        if let Some((_, pin)) = getter.source.pin() {
            let current = getter.root.join(pin.folder());
            if getter.installed_held(&current, &pin).is_some() {
                clean(&getter.root, &pin, id, getter.bounds.fresh);
            }
        }
        getter
    }

    /// A complete copy's program, with a shared lock on the copy kept until this process ends,
    /// so no other process cleans it away while this one may start Chrome from it.
    fn installed_held(&self, copy: &Path, pin: &Pin) -> Option<PathBuf> {
        let exe = installed(copy, pin)?;
        let mut uses = self.uses.lock().unwrap();
        if !uses.iter().any(|(held, _)| held == copy) {
            match open_in_use(copy)
                .and_then(|file| file.try_lock_shared().map(|()| file).map_err(Into::into))
            {
                Ok(file) => uses.push((copy.to_path_buf(), file)),
                Err(error) => {
                    tracing::debug!(%error, copy = %copy.display(), "a copy was not marked in use");
                }
            }
        }
        Some(exe)
    }

    pub fn state(&self) -> GetState {
        self.state.borrow().clone()
    }

    fn send(&self, event: GetEvent) {
        self.state
            .send_modify(|state| *state = std::mem::take(state).apply(event));
    }

    /// A browser of ARK's own that is in place, without fetching: this version's or an older.
    pub fn installed(&self) -> Option<PathBuf> {
        let (_, pin) = self.source.pin()?;
        self.installed_held(&self.root.join(pin.folder()), &pin)
            .or_else(|| self.older(&pin))
    }

    fn older(&self, pin: &Pin) -> Option<PathBuf> {
        older_copies(&self.root, pin)
            .into_iter()
            .find_map(|(_, path)| self.installed_held(&path, pin))
    }

    /// A browser to run now, or why not yet. The first need starts the fetch; `restart` also
    /// asks again after a failure the person may have fixed (an explicit open or reload).
    pub fn look(self: &Arc<Self>, restart: bool) -> Look {
        *self.asked.lock().unwrap() = Some(Instant::now());
        let Some((base, pin)) = self.source.pin() else {
            self.send(GetEvent::Error(GetError::Install));
            return self.view();
        };
        let target = self.root.join(pin.folder());
        if let GetState::Ready(path) = self.state() {
            if !path.is_file() {
                self.send(GetEvent::Again);
            }
        }
        if let Some(path) = self.installed_held(&target, &pin) {
            self.send(GetEvent::Unpacked(path));
            return self.view();
        }
        if restart {
            self.send(GetEvent::Again);
        }
        let mut started = false;
        self.state.send_if_modified(|state| {
            if *state != GetState::Idle {
                return false;
            }
            *state = std::mem::take(state).apply(GetEvent::Start(pin.bytes));
            started = true;
            true
        });
        if started {
            tokio::spawn(self.clone().run(Run {
                pin,
                base,
                progress: Instant::now(),
                network: 0,
                integrity: 0,
            }));
        }
        match self.older(&pin) {
            Some(path) => Look::Ready(path),
            None => self.view(),
        }
    }

    fn view(&self) -> Look {
        match &*self.state.borrow() {
            GetState::Ready(path) => Look::Ready(path.clone()),
            other => Look::Unready(
                other
                    .unready()
                    .unwrap_or(Unready::getting(None, false, false)),
            ),
        }
    }

    fn asked_lately(&self) -> bool {
        self.asked
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed() < self.bounds.asked)
    }

    async fn run(self: Arc<Self>, mut run: Run) {
        loop {
            let before = run.progress;
            let failure = match self.attempt(&mut run).await {
                Ok(path) => {
                    self.send(GetEvent::Unpacked(path));
                    return;
                }
                Err(failure) => failure,
            };
            tracing::warn!(kind = ?failure.kind, cause = %failure.cause, "getting the browser failed");
            self.send(GetEvent::Error(failure.kind));
            let streak = match failure.kind {
                GetError::NoSpace | GetError::Install => return,
                GetError::Hash | GetError::Unpack => {
                    run.integrity += 1;
                    run.integrity
                }
                GetError::Network | GetError::Disk => {
                    if run.progress > before {
                        run.network = 0;
                    }
                    run.network += 1;
                    run.network
                }
            };
            self.rest(backoff(failure.kind, streak, &self.bounds), run.progress)
                .await;
            if !self.asked_lately() {
                self.send(GetEvent::Rest);
                return;
            }
            self.send(GetEvent::Start(run.pin.bytes));
        }
    }

    /// Wait `wait`, saying when no byte has come for the stuck bound.
    async fn rest(&self, wait: Duration, progress: Instant) {
        let end = tokio::time::Instant::now() + wait;
        let stuck_at = tokio::time::Instant::from_std(progress + self.bounds.stuck);
        if stuck_at < end {
            tokio::time::sleep_until(stuck_at).await;
            self.send(GetEvent::Stuck);
        }
        tokio::time::sleep_until(end).await;
    }

    async fn attempt(&self, run: &mut Run) -> Result<PathBuf, Failure> {
        let pin = run.pin;
        let target = self.root.join(pin.folder());
        ark_os::fs::private_dir(&self.root).map_err(|e| Failure::io("the folder", e))?;
        self.wait_for_others(&target, &pin).await;
        if let Some(path) = self.installed_held(&target, &pin) {
            return Ok(path);
        }
        let name = format!(".get-{}", self.id);
        let folder = self.root.join(&name);
        ark_os::fs::private_dir(&folder).map_err(|e| Failure::io("the fetch folder", e))?;
        let held = Arc::new(Held::take(&folder)?);
        let archive = folder.join("archive.zip");
        for other in others(&self.root, &name) {
            adopt(&other, &archive, self.bounds.fresh);
        }
        self.fetch(run, &archive, &held).await?;
        let unpacked = folder.join("unpack");
        self.unpack(&pin, &archive, &unpacked, &held).await?;
        let there = target.clone();
        let exe = pin.exe;
        tokio::task::spawn_blocking(move || place(&unpacked, &there, exe))
            .await
            .map_err(|e| Failure::new(GetError::Disk, e))??;
        drop(held);
        if let Err(error) = std::fs::remove_dir_all(&folder) {
            tracing::debug!(%error, "the fetch folder was not removed");
        }
        self.installed_held(&target, &pin)
            .ok_or_else(|| Failure::new(GetError::Disk, "the copy is not where it was put"))
    }

    /// While another process fetches this copy and keeps touching its lock, wait for it.
    async fn wait_for_others(&self, target: &Path, pin: &Pin) {
        let own = format!(".get-{}", self.id);
        loop {
            if installed(target, pin).is_some() {
                return;
            }
            let busy = others(&self.root, &own)
                .iter()
                .any(|f| matches!(probe(f, self.bounds.fresh), Probe::Busy { fresh: true }));
            if !busy {
                return;
            }
            tokio::time::sleep(self.bounds.poll).await;
        }
    }

    /// The archive into `archive`, resuming what is there, until it is whole and matches.
    async fn fetch(&self, run: &mut Run, archive: &Path, held: &Arc<Held>) -> Result<(), Failure> {
        let pin = run.pin;
        let mut have = tokio::fs::metadata(archive)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if have > pin.bytes {
            remove(archive);
            have = 0;
        }
        let mut hash = Sha256::new();
        if have > 0 {
            hash_file(archive, &mut hash).await?;
        }
        if have < pin.bytes {
            have = self.download(run, archive, held, have, &mut hash).await?;
        }
        if have != pin.bytes {
            return Err(Failure::new(
                GetError::Network,
                format!("{have} of {} bytes arrived", pin.bytes),
            ));
        }
        self.send(GetEvent::Fetched);
        let digest = format!("{:x}", hash.finalize());
        if digest != pin.sha256 {
            remove(archive);
            return Err(Failure::new(
                GetError::Hash,
                format!("sha256 {digest}, pinned {}", pin.sha256),
            ));
        }
        self.send(GetEvent::Checked);
        Ok(())
    }

    /// Stream the rest of the archive. Returns the bytes on disk.
    async fn download(
        &self,
        run: &mut Run,
        archive: &Path,
        held: &Held,
        mut have: u64,
        hash: &mut Sha256,
    ) -> Result<u64, Failure> {
        let pin = run.pin;
        tracing::info!(
            version = pin.version,
            pinned_on = PINNED_ON,
            "getting the browser"
        );
        let network = |cause: String| Failure::new(GetError::Network, cause);
        let client = reqwest::Client::builder()
            .connect_timeout(self.bounds.connect)
            .redirect(reqwest::redirect::Policy::none())
            .https_only(self.source.https_only())
            .build()
            .map_err(|e| network(e.to_string()))?;
        let mut request = client.get(pin.url(&run.base));
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let response = tokio::time::timeout(self.bounds.headers, request.send())
            .await
            .map_err(|_| network("no answer in time".into()))?
            .map_err(|e| network(e.to_string()))?;
        let status = response.status();
        let length = response.content_length();
        let resumed = match status.as_u16() {
            200 if length == Some(pin.bytes) => false,
            206 if have > 0 && length == Some(pin.bytes - have) => true,
            416 => {
                remove(archive);
                return Err(network("the server refused the range".into()));
            }
            _ => {
                return Err(network(format!(
                    "the server answered {status} with length {length:?}"
                )))
            }
        };
        held.beat();
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(archive)
            .await
            .map_err(|e| Failure::io("the archive", e))?;
        if !resumed {
            have = 0;
            *hash = Sha256::new();
        }
        let mut stream = response.bytes_stream();
        let mut beat = Instant::now();
        loop {
            let chunk = match tokio::time::timeout(self.bounds.stall, stream.next()).await {
                Ok(chunk) => chunk,
                Err(_) => {
                    self.send(GetEvent::Stalled);
                    let rest = self.bounds.body_idle.saturating_sub(self.bounds.stall);
                    tokio::time::timeout(rest, stream.next())
                        .await
                        .map_err(|_| network("no byte arrived in time".into()))?
                }
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|e| network(e.to_string()))?;
            have += chunk.len() as u64;
            if have > pin.bytes {
                remove(archive);
                return Err(Failure::new(GetError::Hash, "more bytes than pinned"));
            }
            hash.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|e| Failure::io("the archive", e))?;
            run.progress = Instant::now();
            self.send(GetEvent::Bytes(have));
            if beat.elapsed() >= self.bounds.beat {
                held.beat();
                beat = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|e| Failure::io("the archive", e))?;
        Ok(have)
    }

    /// Unpack, then check that the program runs. Bounded.
    async fn unpack(
        &self,
        pin: &Pin,
        archive: &Path,
        dest: &Path,
        held: &Arc<Held>,
    ) -> Result<(), Failure> {
        let _ = std::fs::remove_dir_all(dest);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let work = {
            let (archive, dest, stop, held) = (
                archive.to_path_buf(),
                dest.to_path_buf(),
                stop.clone(),
                held.clone(),
            );
            let beat_every = self.bounds.beat;
            tokio::task::spawn_blocking(move || {
                let mut last = Instant::now();
                unpack(&archive, &dest, LIMITS, &stop, || {
                    if last.elapsed() >= beat_every {
                        held.beat();
                        last = Instant::now();
                    }
                })
            })
        };
        let done = match tokio::time::timeout(self.bounds.unpack, work).await {
            Ok(joined) => joined.map_err(|e| Failure::new(GetError::Unpack, e))?,
            Err(_) => {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                Err(Failure::new(GetError::Unpack, "unpacking took too long"))
            }
        };
        if let Err(failure) = done {
            remove(archive);
            return Err(failure);
        }
        runs(&dest.join(pin.exe), self.bounds.version).await
    }
}

fn remove(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::debug!(%error, path = %path.display(), "a file was not removed");
        }
    }
}

fn remove_folder(path: &Path) {
    if let Err(error) = std::fs::remove_dir_all(path) {
        tracing::debug!(%error, path = %path.display(), "a folder was not removed");
    }
}

fn open_in_use(copy: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(copy.join("in-use"))
}

/// Whether no process holds the copy: its `in-use` lock was taken exclusive, then let go.
fn unused(copy: &Path) -> bool {
    open_in_use(copy).is_ok_and(|file| file.try_lock().is_ok())
}

/// Remove old copies no process holds, and the folders of fetches nobody runs, beside the
/// copy in place.
fn clean(root: &Path, pin: &Pin, id: u32, fresh: Duration) {
    for (_, path) in older_copies(root, pin) {
        if unused(&path) {
            remove_folder(&path);
        }
    }
    for other in others(root, &format!(".get-{id}")) {
        if let Probe::Free(lock) = probe(&other, fresh) {
            drop(lock);
            remove_folder(&other);
        }
    }
}

/// Take over the download of a process that is gone: its archive becomes ours when we have
/// none, and its folder goes. A folder whose lock is held is left alone.
fn adopt(folder: &Path, archive: &Path, fresh: Duration) {
    let Probe::Free(lock) = probe(folder, fresh) else {
        return;
    };
    let theirs = folder.join("archive.zip");
    if !archive.exists() && theirs.is_file() {
        if let Err(error) = std::fs::rename(&theirs, archive) {
            tracing::debug!(%error, "a partial download was not taken over");
        }
    }
    drop(lock);
    remove_folder(folder);
}

async fn hash_file(path: &Path, hash: &mut Sha256) -> Result<(), Failure> {
    let io = |e| Failure::io("the archive", e);
    let mut file = tokio::fs::File::open(path).await.map_err(io)?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer).await.map_err(io)?;
        if n == 0 {
            return Ok(());
        }
        hash.update(&buffer[..n]);
    }
}

fn unpack_failure(cause: impl std::fmt::Display) -> Failure {
    Failure::new(GetError::Unpack, cause)
}

/// Whether a link at `name` pointing to `target` stays inside the folder it is unpacked to.
fn link_stays_inside(name: &str, target: &str) -> bool {
    let mut depth = Path::new(name).parent().map_or(0, |p| {
        p.components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .count()
    });
    for part in Path::new(target).components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => match depth.checked_sub(1) {
                Some(up) => depth = up,
                None => return false,
            },
            _ => return false,
        }
    }
    true
}

#[cfg(unix)]
fn make_link(target: &str, path: &Path) -> Result<(), Failure> {
    std::os::unix::fs::symlink(target, path).map_err(|e| Failure::io("a link", e))
}

#[cfg(not(unix))]
fn make_link(_: &str, _: &Path) -> Result<(), Failure> {
    Err(unpack_failure("links are not unpacked on this system"))
}

/// Unpack `archive` into `dest`. Every name stays inside `dest`, a link only when its target
/// does too, setuid and setgid are dropped, and the count and total size are capped.
fn unpack(
    archive: &Path,
    dest: &Path,
    limits: Limits,
    stop: &std::sync::atomic::AtomicBool,
    mut beat: impl FnMut(),
) -> Result<(), Failure> {
    use std::io::Read;
    let file = std::fs::File::open(archive).map_err(|e| Failure::io("the archive", e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(unpack_failure)?;
    if zip.len() > limits.entries {
        return Err(unpack_failure(format!("{} entries", zip.len())));
    }
    std::fs::create_dir_all(dest).map_err(|e| Failure::io("the folder", e))?;
    let mut left = limits.bytes;
    for index in 0..zip.len() {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(unpack_failure("stopped"));
        }
        let mut entry = zip.by_index(index).map_err(unpack_failure)?;
        let name = entry.name().trim_end_matches('/').to_string();
        if name.is_empty() {
            continue;
        }
        let path = ark_files::inside(dest, &name).map_err(unpack_failure)?;
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| Failure::io("a folder", e))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Failure::io("a folder", e))?;
        }
        let mode = entry.unix_mode();
        if mode.is_some_and(|m| m & 0o170000 == 0o120000) {
            let mut target = String::new();
            entry
                .by_ref()
                .take(MAX_LINK)
                .read_to_string(&mut target)
                .map_err(unpack_failure)?;
            if !link_stays_inside(&name, &target) {
                return Err(unpack_failure(format!("{name} links outside")));
            }
            make_link(&target, &path)?;
            continue;
        }
        let mut out = std::fs::File::create(&path).map_err(|e| Failure::io("a file", e))?;
        let written = std::io::copy(&mut entry.by_ref().take(left + 1), &mut out)
            .map_err(|e| Failure::io("a file", e))?;
        if written > left {
            return Err(unpack_failure("more bytes than allowed"));
        }
        left -= written;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let permissions = std::fs::Permissions::from_mode(mode.unwrap_or(0o644) & 0o777);
            out.set_permissions(permissions)
                .map_err(|e| Failure::io("a file", e))?;
        }
        beat();
    }
    Ok(())
}

/// Run the program once: a Linux without the libraries Chrome needs says so here, not at the
/// first page. Windows prints nothing for `--version`, so there it is not run.
#[cfg(unix)]
async fn runs(exe: &Path, bound: Duration) -> Result<(), Failure> {
    let mut command = ark_os::process::command(exe);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(bound, command.output())
        .await
        .map_err(|_| unpack_failure("the program did not answer --version in time"))?
        .map_err(|e| Failure::new(GetError::Install, format!("the program did not start: {e}")))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Failure::new(
        GetError::Install,
        format!(
            "--version failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    ))
}

#[cfg(not(unix))]
async fn runs(_: &Path, _: Duration) -> Result<(), Failure> {
    Ok(())
}

/// Put the unpacked folder where the copy goes, in one rename. When the copy is already there
/// (another process finished first, whatever the error says) ours is dropped. A rename
/// Windows refuses for a moment while a scanner holds a file is tried again.
fn place(unpacked: &Path, target: &Path, exe: &str) -> Result<(), Failure> {
    let mut last = None;
    for attempt in 0..5 {
        match std::fs::rename(unpacked, target) {
            Ok(()) => return Ok(()),
            Err(error) => {
                if target.join(exe).is_file() {
                    remove_folder(unpacked);
                    return Ok(());
                }
                last = Some(error);
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
    }
    Err(Failure::io(
        "putting the copy in place",
        last.expect("five failed attempts"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    use GetEvent as E;
    use GetState as S;

    fn fetching(done: u64, stalled: bool, stuck: bool) -> GetState {
        S::Fetching {
            done,
            total: 100,
            stalled,
            stuck,
        }
    }

    #[test]
    fn the_get_state_moves_only_through_apply() {
        let ready = S::Ready(PathBuf::from("/x/chrome"));
        let table: Vec<(GetState, GetEvent, GetState)> = vec![
            (S::Idle, E::Start(100), fetching(0, false, false)),
            (
                fetching(0, false, false),
                E::Bytes(40),
                fetching(40, false, false),
            ),
            (
                fetching(40, false, false),
                E::Bytes(900),
                fetching(100, false, false),
            ),
            (
                fetching(40, false, false),
                E::Stalled,
                fetching(40, true, false),
            ),
            (
                fetching(40, true, false),
                E::Bytes(50),
                fetching(50, false, false),
            ),
            (
                fetching(40, true, false),
                E::Stuck,
                fetching(40, true, true),
            ),
            (
                fetching(40, true, true),
                E::Bytes(41),
                fetching(41, false, false),
            ),
            (fetching(100, false, false), E::Fetched, S::Checking),
            (S::Checking, E::Checked, S::Unpacking),
            (S::Unpacking, E::Unpacked("/x/chrome".into()), ready.clone()),
            (S::Idle, E::Unpacked("/x/chrome".into()), ready.clone()),
            (
                fetching(40, false, false),
                E::Error(GetError::Network),
                S::Waiting { stuck: false },
            ),
            (
                fetching(40, false, true),
                E::Error(GetError::Network),
                S::Waiting { stuck: true },
            ),
            (
                S::Checking,
                E::Error(GetError::Hash),
                S::Waiting { stuck: false },
            ),
            (
                S::Unpacking,
                E::Error(GetError::Unpack),
                S::Waiting { stuck: false },
            ),
            (
                S::Unpacking,
                E::Error(GetError::NoSpace),
                S::Failed(Unavailable::NoSpace),
            ),
            (
                S::Idle,
                E::Error(GetError::Install),
                S::Failed(Unavailable::Install),
            ),
            (
                S::Waiting { stuck: false },
                E::Stuck,
                S::Waiting { stuck: true },
            ),
            (
                S::Waiting { stuck: true },
                E::Start(100),
                fetching(0, false, true),
            ),
            (S::Waiting { stuck: false }, E::Rest, S::Idle),
            (S::Failed(Unavailable::NoSpace), E::Again, S::Idle),
            (ready.clone(), E::Again, S::Idle),
            // An event that means nothing in a state changes nothing.
            (ready.clone(), E::Start(100), ready.clone()),
            (ready.clone(), E::Error(GetError::Network), ready.clone()),
            (
                S::Failed(Unavailable::Install),
                E::Start(100),
                S::Failed(Unavailable::Install),
            ),
            (
                S::Failed(Unavailable::Install),
                E::Error(GetError::Network),
                S::Failed(Unavailable::Install),
            ),
            (S::Idle, E::Bytes(5), S::Idle),
            (S::Idle, E::Rest, S::Idle),
            (S::Checking, E::Fetched, S::Checking),
            (
                S::Waiting { stuck: false },
                E::Again,
                S::Waiting { stuck: false },
            ),
        ];
        for (from, event, to) in table {
            assert_eq!(
                from.clone().apply(event.clone()),
                to,
                "{from:?} then {event:?}"
            );
        }
    }

    #[test]
    fn a_window_is_told_what_the_state_means_without_words() {
        assert_eq!(
            S::Idle.unready(),
            Some(Unready::getting(None, false, false))
        );
        assert_eq!(
            fetching(42, true, false).unready(),
            Some(Unready::getting(Some(42), true, false))
        );
        assert_eq!(
            S::Fetching {
                done: 100,
                total: 100,
                stalled: false,
                stuck: false
            }
            .unready(),
            Some(Unready::getting(Some(99), false, false))
        );
        assert_eq!(
            S::Unpacking.unready(),
            Some(Unready::getting(Some(100), false, false))
        );
        assert_eq!(
            S::Waiting { stuck: true }.unready(),
            Some(Unready::getting(None, true, true))
        );
        assert_eq!(S::Ready("/x".into()).unready(), None);
        assert_eq!(
            serde_json::to_value(S::Failed(Unavailable::NoSpace).unready()).unwrap(),
            serde_json::json!({ "state": "unavailable", "why": "no_space" })
        );
        assert_eq!(
            serde_json::to_value(Unready::getting(None, true, false)).unwrap(),
            serde_json::json!({ "state": "getting", "percent": null, "stalled": true, "stuck": false })
        );
    }

    #[test]
    fn retries_slow_down_and_a_wrong_archive_gets_three_quick_ones() {
        let b = Bounds::default();
        let secs = |n| Duration::from_secs(n);
        let network: Vec<Duration> = (1..=8).map(|n| backoff(GetError::Network, n, &b)).collect();
        assert_eq!(network, [2, 4, 8, 16, 32, 60, 60, 60].map(secs));
        let wrong: Vec<Duration> = (1..=6).map(|n| backoff(GetError::Hash, n, &b)).collect();
        assert_eq!(wrong, [0, 0, 0, 2, 4, 8].map(secs));
        assert_eq!(backoff(GetError::Unpack, 40, &b), b.integrity_max);
        assert_eq!(backoff(GetError::Disk, 40, &b), b.backoff_max);
    }

    #[test]
    fn a_full_disk_is_no_space_and_any_other_disk_error_is_retried() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(Failure::io("the archive", full).kind, GetError::NoSpace);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(Failure::io("the archive", denied).kind, GetError::Disk);
    }

    #[test]
    fn versions_are_ordered_by_number() {
        assert!(version_key("159.0.8154.112") > version_key("99.0.1.1"));
        assert!(version_key("159.0.8154.112") > version_key("159.0.8154.9"));
    }

    fn zip_of(build: impl FnOnce(&mut zip::ZipWriter<std::io::Cursor<Vec<u8>>>)) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        build(&mut writer);
        writer.finish().unwrap().into_inner()
    }

    fn file(
        writer: &mut zip::ZipWriter<std::io::Cursor<Vec<u8>>>,
        name: &str,
        mode: u32,
        body: &[u8],
    ) {
        let options = zip::write::SimpleFileOptions::default().unix_permissions(mode);
        writer.start_file(name, options).unwrap();
        writer.write_all(body).unwrap();
    }

    fn unpack_bytes(bytes: &[u8], limits: Limits) -> (tempfile::TempDir, Result<(), Failure>) {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        std::fs::write(&archive, bytes).unwrap();
        let result = unpack(
            &archive,
            &dir.path().join("out"),
            limits,
            &std::sync::atomic::AtomicBool::new(false),
            || {},
        );
        (dir, result)
    }

    #[test]
    fn an_entry_or_link_outside_the_folder_is_refused() {
        let link = zip::write::SimpleFileOptions::default().unix_permissions(0o777);
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("a parent path", zip_of(|w| file(w, "../evil", 0o644, b"x"))),
            (
                "a deep parent path",
                zip_of(|w| file(w, "a/../../evil", 0o644, b"x")),
            ),
            (
                "an absolute path",
                zip_of(|w| file(w, "/tmp/ark-evil", 0o644, b"x")),
            ),
            (
                "a link to a parent",
                zip_of(|w| w.add_symlink("l", "../../outside", link).unwrap()),
            ),
            (
                "a link to an absolute path",
                zip_of(|w| w.add_symlink("l", "/etc", link).unwrap()),
            ),
            (
                "a nested link that climbs out",
                zip_of(|w| w.add_symlink("a/b/l", "../../../x", link).unwrap()),
            ),
        ];
        for (what, bytes) in cases {
            let (dir, result) = unpack_bytes(&bytes, LIMITS);
            let failure = result
                .err()
                .unwrap_or_else(|| panic!("{what} was unpacked"));
            assert_eq!(failure.kind, GetError::Unpack, "{what}");
            let escaped = dir.path().join("evil");
            assert!(!escaped.exists(), "{what} wrote outside");
            assert!(!Path::new("/tmp/ark-evil").exists(), "{what} wrote outside");
        }
    }

    #[test]
    fn a_good_archive_unpacks_with_its_links_and_without_setuid() {
        let bytes = zip_of(|w| {
            file(w, "top/bin/chrome", 0o4755, b"#!/bin/sh\n");
            file(w, "top/data/x", 0o644, b"data");
            let options = zip::write::SimpleFileOptions::default().unix_permissions(0o777);
            w.add_symlink("top/Current", "data", options).unwrap();
            w.add_symlink("top/bin/up", "../data/x", options).unwrap();
        });
        let (dir, result) = unpack_bytes(&bytes, LIMITS);
        result.ok().expect("a good archive unpacks");
        let out = dir.path().join("out/top");
        assert_eq!(std::fs::read(out.join("Current/x")).unwrap(), b"data");
        assert_eq!(std::fs::read(out.join("bin/up")).unwrap(), b"data");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(out.join("bin/chrome"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o755, "setuid is dropped, the rest kept");
        }
    }

    #[test]
    fn too_many_entries_or_too_many_bytes_are_refused() {
        let bytes = zip_of(|w| {
            for n in 0..5 {
                file(w, &format!("f{n}"), 0o644, &[7u8; 100]);
            }
        });
        let few = Limits {
            entries: 4,
            bytes: 1 << 20,
        };
        let small = Limits {
            entries: 10,
            bytes: 499,
        };
        assert_eq!(
            unpack_bytes(&bytes, few).1.err().unwrap().kind,
            GetError::Unpack
        );
        assert_eq!(
            unpack_bytes(&bytes, small).1.err().unwrap().kind,
            GetError::Unpack
        );
        assert!(unpack_bytes(
            &bytes,
            Limits {
                entries: 5,
                bytes: 500
            }
        )
        .1
        .is_ok());
    }

    #[test]
    fn a_link_stays_inside_when_its_target_does() {
        assert!(link_stays_inside("a/l", "b"));
        assert!(link_stays_inside("a/b/l", "../c"));
        assert!(link_stays_inside("a/b/l", "../../c"));
        assert!(!link_stays_inside("a/b/l", "../../../c"));
        assert!(!link_stays_inside("l", ".."));
        assert!(!link_stays_inside("l", "/etc"));
    }

    #[test]
    fn two_finished_copies_end_with_one_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("1.0-linux64");
        let make = |name: &str, marker: &str| {
            let unpacked = dir.path().join(name);
            std::fs::create_dir_all(unpacked.join("top")).unwrap();
            std::fs::write(unpacked.join("top/chrome"), marker).unwrap();
            unpacked
        };
        let first = make("one", "first");
        let second = make("two", "second");
        place(&first, &target, "top/chrome").ok().unwrap();
        place(&second, &target, "top/chrome").ok().unwrap();
        assert_eq!(
            std::fs::read_to_string(target.join("top/chrome")).unwrap(),
            "first"
        );
        assert!(!second.exists(), "the loser removes its own copy");
    }

    #[test]
    fn a_copy_that_cannot_be_put_in_place_is_a_disk_failure() {
        let dir = tempfile::tempdir().unwrap();
        let unpacked = dir.path().join("one");
        std::fs::create_dir_all(unpacked.join("top")).unwrap();
        let target = dir.path().join("no-such-folder/1.0-linux64");
        let failure = place(&unpacked, &target, "top/chrome").err().unwrap();
        assert_eq!(failure.kind, GetError::Disk);
        assert!(
            unpacked.exists(),
            "the unpacked copy stays for the next try"
        );
    }
}
