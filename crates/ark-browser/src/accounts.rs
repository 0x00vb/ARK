//! Accounts the browser is signed in to, one actor each (ADR 0155).
//!
//! | Part | What |
//! |---|---|
//! | [`AccountId`] | a safe name such as `ig:redagro.ar`; each has its own profile folder |
//! | [`Registry`] | `<root>/accounts.json`: per account its policy (who may use it, daily caps, gaps, hours) and its state (counts, last action, cooldown). No credentials |
//! | [`Locks`] | `<root>/locks/<id>.lock`: one owner at a time, kept until its task ends, never released by idle time |
//! | [`Env`] | the clock and the random numbers, replaceable so tests run instantly |
//!
//! The first sign-in is always the person's, in the visible window. ARK never types a password.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// A lock with no heartbeat for this long belongs to a process that is gone.
pub const STALE: Duration = Duration::from_secs(5 * 60);
/// How often a held lock is refreshed.
pub const HEARTBEAT: Duration = Duration::from_secs(60);
const DAY_SECS: i64 = 86_400;
const WEEK_MS: u64 = 7 * 86_400_000;
const BLOCK_COOLDOWN_MS: u64 = 24 * 3_600_000;
const REPEAT_BLOCK_COOLDOWN_MS: u64 = 72 * 3_600_000;
const OWNER_SYSTEM: &str = "ark";

/// Time and chance, so a test can run a pacing wait of minutes in no time.
#[async_trait]
pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// Seconds east of UTC at `unix_secs`, on this computer.
    fn utc_offset_secs(&self, unix_secs: i64) -> i64;
    async fn sleep(&self, d: Duration);
}

pub trait Rng: Send + Sync {
    /// A number in `lo..=hi`.
    fn between(&self, lo: u64, hi: u64) -> u64;
}

pub struct SystemClock;

#[async_trait]
impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
    fn utc_offset_secs(&self, unix_secs: i64) -> i64 {
        ark_os::time::local_offset(unix_secs)
    }
    async fn sleep(&self, d: Duration) {
        tokio::time::sleep(d).await;
    }
}

/// A small generator (splitmix64). Seeded from a random id unless a test gives a seed.
pub struct SplitMix(AtomicU64);

impl SplitMix {
    pub fn seeded(seed: u64) -> Self {
        SplitMix(AtomicU64::new(seed))
    }
    pub fn random() -> Self {
        let id = uuid::Uuid::new_v4().as_u128();
        Self::seeded((id >> 64) as u64 ^ id as u64)
    }
    fn next(&self) -> u64 {
        let mut z = self
            .0
            .fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed)
            .wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl Rng for SplitMix {
    fn between(&self, lo: u64, hi: u64) -> u64 {
        if hi <= lo {
            return lo;
        }
        lo + self.next() % (hi - lo + 1)
    }
}

#[derive(Clone)]
pub struct Env {
    pub clock: Arc<dyn Clock>,
    pub rng: Arc<dyn Rng>,
}

impl Env {
    pub fn system() -> Self {
        Env {
            clock: Arc::new(SystemClock),
            rng: Arc::new(SplitMix::random()),
        }
    }

    fn local_secs(&self, now_ms: u64) -> i64 {
        let secs = (now_ms / 1000) as i64;
        secs + self.clock.utc_offset_secs(secs)
    }

    /// The local day (days since the epoch) and the minute of that day.
    pub fn local_day_and_minute(&self, now_ms: u64) -> (i64, u32) {
        let local = self.local_secs(now_ms);
        (
            local.div_euclid(DAY_SECS),
            (local.rem_euclid(DAY_SECS) / 60) as u32,
        )
    }
}

/// A safe account name: `ig:redagro.ar`, `wa:+549111111111`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AccountId(String);

impl AccountId {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let id = raw.trim();
        let ok = !id.is_empty()
            && id.len() <= 64
            && !id.starts_with('.')
            && !id.contains("..")
            && id.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '+' | '@')
            });
        if !ok {
            return Err(format!(
                "`{raw}` is not an account name: use letters, digits and . _ - : + @ (at most 64), such as ig:redagro.ar"
            ));
        }
        Ok(AccountId(id.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name as a file name: anything outside letters, digits, `.`, `_` and `-` is `%XX`.
    pub fn file_name(&self) -> String {
        let mut out = String::new();
        for c in self.0.chars() {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                out.push(c);
            } else {
                out.push_str(&format!("%{:02X}", c as u32));
            }
        }
        out
    }
}

impl std::fmt::Display for AccountId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Daily {
    pub actions: u32,
    pub sends: u32,
}

impl Default for Daily {
    fn default() -> Self {
        Daily {
            actions: 30,
            sends: 6,
        }
    }
}

/// Hours in which the account may be used, local time, `HH:MM`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub from: String,
    pub to: String,
}

impl Window {
    fn minutes(text: &str) -> Result<u32, String> {
        let (h, m) = text
            .split_once(':')
            .ok_or_else(|| format!("`{text}` is not a time like 08:30"))?;
        let (h, m): (u32, u32) = (
            h.parse().map_err(|_| format!("`{text}` is not a time"))?,
            m.parse().map_err(|_| format!("`{text}` is not a time"))?,
        );
        if h > 23 || m > 59 {
            return Err(format!("`{text}` is not a time like 08:30"));
        }
        Ok(h * 60 + m)
    }

    /// Whether `minute` of the local day is inside. A window that ends before it starts
    /// runs through midnight.
    pub fn contains(&self, minute: u32) -> Result<bool, String> {
        let (from, to) = (Self::minutes(&self.from)?, Self::minutes(&self.to)?);
        Ok(if from <= to {
            minute >= from && minute < to
        } else {
            minute >= from || minute < to
        })
    }
}

/// Why an account is not used, and until when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cooldown {
    pub reason: String,
    pub since_ms: u64,
    /// `None`: until the person clears it.
    pub until_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub actions: u32,
    pub sends: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// Agents that may use it. Empty: any.
    pub agents: Vec<String>,
    /// Who drives it. Anything but `ark` and ARK refuses to use it.
    pub owner_system: String,
    pub daily: Daily,
    pub min_gap_secs: u64,
    pub max_gap_secs: u64,
    pub window: Option<Window>,
    pub cooldown: Option<Cooldown>,
    /// The local day `counts` belong to.
    pub day: i64,
    pub counts: Counts,
    pub last_action_ms: Option<u64>,
    /// The gap drawn for the next mutating action, kept until it runs.
    pub next_gap_ms: Option<u64>,
    /// When blocks (403, 429) began, the last week of them.
    pub blocks_ms: Vec<u64>,
}

impl Default for Account {
    fn default() -> Self {
        Account {
            agents: Vec::new(),
            owner_system: OWNER_SYSTEM.into(),
            daily: Daily::default(),
            min_gap_secs: 240,
            max_gap_secs: 900,
            window: None,
            cooldown: None,
            day: 0,
            counts: Counts::default(),
            last_action_ms: None,
            next_gap_ms: None,
            blocks_ms: Vec::new(),
        }
    }
}

/// What a mutating action counts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// A click or an upload.
    Action,
    /// Typing that submits.
    Send,
}

/// What the registry says about one action before it runs.
#[derive(Debug, PartialEq, Eq)]
pub enum Pacing {
    /// Go now.
    Go,
    /// Wait this long, then ask again.
    Wait(Duration),
    Refused(String),
}

impl Account {
    /// Why `owner` may not use the account, or `None`.
    pub fn refuses(&self, id: &AccountId, owner: &str, now_ms: u64) -> Option<String> {
        if self.owner_system != OWNER_SYSTEM {
            return Some(format!(
                "{id} is driven by {}, not by ARK: ARK does not use it",
                self.owner_system
            ));
        }
        if !self.agents.is_empty()
            && !self
                .agents
                .iter()
                .any(|a| owner.split('/').any(|part| part == a))
        {
            return Some(format!("{owner} may not use {id}"));
        }
        if let Some(c) = &self.cooldown {
            match c.until_ms {
                None => {
                    return Some(format!(
                        "{id} is paused: {}. The person clears it once it is dealt with",
                        c.reason
                    ))
                }
                Some(until) if until > now_ms => {
                    return Some(format!(
                        "{id} is paused for {} more hours: {}",
                        (until - now_ms).div_ceil(3_600_000),
                        c.reason
                    ))
                }
                Some(_) => {}
            }
        }
        None
    }

    fn roll_day(&mut self, day: i64) {
        if self.day != day {
            self.day = day;
            self.counts = Counts::default();
        }
    }

    /// Whether a mutating action may run now, and the wait before it when not.
    pub fn pace(&mut self, env: &Env, effect: Effect, now_ms: u64) -> Result<Pacing, String> {
        let (day, minute) = env.local_day_and_minute(now_ms);
        self.roll_day(day);
        if let Some(w) = &self.window {
            if !w.contains(minute)? {
                return Ok(Pacing::Refused(format!(
                    "outside the hours for this account ({} to {})",
                    w.from, w.to
                )));
            }
        }
        if self.counts.actions >= self.daily.actions {
            return Ok(Pacing::Refused(format!(
                "daily limit reached ({}/{})",
                self.counts.actions, self.daily.actions
            )));
        }
        if effect == Effect::Send && self.counts.sends >= self.daily.sends {
            return Ok(Pacing::Refused(format!(
                "daily limit reached ({}/{} sends)",
                self.counts.sends, self.daily.sends
            )));
        }
        let wait = self.gap_remaining(env, now_ms);
        Ok(if wait.is_zero() {
            Pacing::Go
        } else {
            Pacing::Wait(wait)
        })
    }

    /// What is left of the gap since the last action, drawing the gap once when none is kept.
    pub fn gap_remaining(&mut self, env: &Env, now_ms: u64) -> Duration {
        let Some(last) = self.last_action_ms else {
            return Duration::ZERO;
        };
        let gap = match self.next_gap_ms {
            Some(g) => g,
            None => {
                let lo = self.min_gap_secs.min(self.max_gap_secs) * 1000;
                let hi = self.max_gap_secs.max(self.min_gap_secs) * 1000;
                let g = env.rng.between(lo, hi);
                self.next_gap_ms = Some(g);
                g
            }
        };
        Duration::from_millis(last.saturating_add(gap).saturating_sub(now_ms))
    }

    /// Count an action that is about to run.
    pub fn record(&mut self, env: &Env, effect: Effect, now_ms: u64) {
        let (day, _) = env.local_day_and_minute(now_ms);
        self.roll_day(day);
        self.counts.actions += 1;
        if effect == Effect::Send {
            self.counts.sends += 1;
        }
        self.last_action_ms = Some(now_ms);
        self.next_gap_ms = None;
    }

    /// Pause the account after a challenge. A block (403, 429) lasts a day, three days when
    /// another came within a week; anything else lasts until the person clears it.
    pub fn pause(&mut self, reason: &str, block: bool, now_ms: u64) {
        self.blocks_ms
            .retain(|t| now_ms.saturating_sub(*t) < WEEK_MS);
        let until_ms = block.then(|| {
            let repeat = !self.blocks_ms.is_empty();
            now_ms
                + if repeat {
                    REPEAT_BLOCK_COOLDOWN_MS
                } else {
                    BLOCK_COOLDOWN_MS
                }
        });
        if block {
            self.blocks_ms.push(now_ms);
        }
        self.cooldown = Some(Cooldown {
            reason: reason.to_string(),
            since_ms: now_ms,
            until_ms,
        });
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Document {
    #[serde(default)]
    accounts: std::collections::BTreeMap<String, Account>,
}

/// `accounts.json`: read and written whole, one writer at a time in this process.
pub struct Registry {
    path: PathBuf,
    guard: tokio::sync::Mutex<()>,
}

impl Registry {
    pub fn new(root: &Path) -> Self {
        Registry {
            path: root.join("accounts.json"),
            guard: tokio::sync::Mutex::new(()),
        }
    }

    fn read(&self) -> Result<Document, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{} is not valid: {e}", self.path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Document::default()),
            Err(e) => Err(format!("cannot read {}: {e}", self.path.display())),
        }
    }

    fn write(&self, doc: &Document) -> Result<(), String> {
        let text = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = self
            .path
            .with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
        write_private(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("cannot write {}: {e}", self.path.display())
        })
    }

    /// Change one account (created with the defaults when new) and keep the result. `change`
    /// answers what the caller needs; an `Err` from it leaves the file as it was.
    pub async fn edit<T>(
        &self,
        id: &AccountId,
        change: impl FnOnce(&mut Account) -> Result<T, String>,
    ) -> Result<T, String> {
        let _held = self.guard.lock().await;
        let mut doc = self.read()?;
        let existed = doc.accounts.contains_key(id.as_str());
        let entry = doc.accounts.entry(id.as_str().to_string()).or_default();
        let mut work = entry.clone();
        let out = change(&mut work);
        if out.is_ok() && (!existed || work != *entry) {
            *entry = work;
            self.write(&doc)?;
        }
        out
    }

    /// The account as stored (the defaults when it is new, which are not written).
    pub async fn get(&self, id: &AccountId) -> Result<Account, String> {
        let _held = self.guard.lock().await;
        Ok(self
            .read()?
            .accounts
            .remove(id.as_str())
            .unwrap_or_default())
    }

    pub async fn list(&self) -> Result<Vec<(String, Account)>, String> {
        let _held = self.guard.lock().await;
        Ok(self.read()?.accounts.into_iter().collect())
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let mut file = open
        .open(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Create `path` with all of `bytes` at once: written to a private
/// file beside it first, then linked, so a reader never sees a lock half written.
/// `false` when it exists.
fn create_whole(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".new-{}", uuid::Uuid::new_v4().simple()));
    write_private(&tmp, bytes)?;
    let linked = std::fs::hard_link(&tmp, path);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(format!("cannot write {}: {e}", path.display())),
    }
}

/// A folder only the person's user reads.
pub fn private_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// What a lock file says. Another system can write the same file to hold an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockFile {
    pub owner: String,
    pub pid: u32,
    pub host: String,
    pub heartbeat_ms: u64,
    /// Who took it, to the process: two runs of one agent name in two processes differ here.
    #[serde(default)]
    pub token: String,
}

/// What a taker of a lock is told when it is held.
#[derive(Debug, PartialEq, Eq)]
pub enum Held {
    /// The lock is ours now.
    Yours,
    /// Someone else holds it, fresh.
    By(LockFile),
}

/// One lock file per account.
pub struct Locks {
    dir: PathBuf,
    env: Env,
    host: String,
    token: String,
}

impl Locks {
    pub fn new(root: &Path, env: Env) -> Self {
        Locks {
            dir: root.join("locks"),
            env,
            host: std::env::var("HOSTNAME")
                .or_else(|_| std::env::var("COMPUTERNAME"))
                .unwrap_or_else(|_| "this-computer".into()),
            token: format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()),
        }
    }

    fn path(&self, id: &AccountId) -> PathBuf {
        self.dir.join(format!("{}.lock", id.file_name()))
    }

    fn mine(&self, owner: &str) -> LockFile {
        LockFile {
            owner: owner.to_string(),
            pid: std::process::id(),
            host: self.host.clone(),
            heartbeat_ms: self.env.clock.now_ms(),
            token: self.token.clone(),
        }
    }

    fn is_mine(&self, lock: &LockFile, owner: &str) -> bool {
        lock.owner == owner && lock.token == self.token
    }

    fn read(path: &Path) -> Result<Option<LockFile>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| format!("{} is not a lock file: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    fn stale(&self, lock: &LockFile) -> bool {
        self.env.clock.now_ms().saturating_sub(lock.heartbeat_ms) >= STALE.as_millis() as u64
    }

    /// Take the lock for `owner` now, once. It is ours when free, ours already, or stale.
    pub fn try_take(&self, id: &AccountId, owner: &str) -> Result<Held, String> {
        private_dir(&self.dir)?;
        let path = self.path(id);
        for _ in 0..4 {
            let mine = self.mine(owner);
            let text = serde_json::to_string(&mine).map_err(|e| e.to_string())?;
            if create_whole(&path, text.as_bytes())? {
                return Ok(Held::Yours);
            }
            let Some(held) = Self::read(&path)? else {
                continue;
            };
            if self.is_mine(&held, owner) {
                self.beat(id, owner)?;
                return Ok(Held::Yours);
            }
            if !self.stale(&held) {
                return Ok(Held::By(held));
            }
            if let Some(verdict) = self.take_over(id, owner, &text)? {
                return Ok(verdict);
            }
        }
        Err(format!("could not take the lock of {id}"))
    }

    /// Replace a stale lock. Takers of one stale lock go one at a time (a file lock on a
    /// sibling file), so a live lock written by the first is never moved by the second.
    /// `None` when the lock changed under us: the caller looks again.
    fn take_over(&self, id: &AccountId, owner: &str, mine: &str) -> Result<Option<Held>, String> {
        let path = self.path(id);
        let _gate = self.gate(id)?;
        // Read again under the gate: only a lock still stale is moved, so no live lock leaves
        // its place and no other taker slips into the gap.
        match Self::read(&path) {
            Ok(None) => return Ok(None),
            Ok(Some(l)) if !self.stale(&l) => {
                return Ok(Some(if self.is_mine(&l, owner) {
                    Held::Yours
                } else {
                    Held::By(l)
                }))
            }
            _ => {}
        }
        let aside = self
            .dir
            .join(format!(".stale-{}", uuid::Uuid::new_v4().simple()));
        match std::fs::rename(&path, &aside) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot take over the lock of {id}: {e}")),
        }
        let moved = Self::read(&aside).ok().flatten();
        match moved {
            Some(m) if !self.stale(&m) => {
                // A live lock was moved: put it back unless a newer one took its place.
                let back = std::fs::hard_link(&aside, &path);
                let _ = std::fs::remove_file(&aside);
                match back {
                    Ok(()) if self.is_mine(&m, owner) => Ok(Some(Held::Yours)),
                    Ok(()) => Ok(Some(Held::By(m))),
                    Err(_) => Ok(None),
                }
            }
            _ => {
                let _ = std::fs::remove_file(&aside);
                match create_whole(&path, mine.as_bytes()) {
                    Ok(true) => Ok(Some(Held::Yours)),
                    _ => Ok(None),
                }
            }
        }
    }

    /// The account's takeover gate, held while a lock file is read and then replaced or
    /// removed, so a takeover, a refresh and a release never interleave.
    fn gate(&self, id: &AccountId) -> Result<std::fs::File, String> {
        let gate = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(format!("{}.takeover", id.file_name())))
            .map_err(|e| format!("cannot lock the account {id}: {e}"))?;
        gate.lock()
            .map_err(|e| format!("cannot lock the account {id}: {e}"))?;
        Ok(gate)
    }

    /// Refresh the lock `owner` holds. An error when it holds none (it was taken or removed).
    pub fn beat(&self, id: &AccountId, owner: &str) -> Result<(), String> {
        let path = self.path(id);
        let _gate = self.gate(id)?;
        match Self::read(&path)? {
            Some(l) if self.is_mine(&l, owner) => {
                let text = serde_json::to_string(&self.mine(owner)).map_err(|e| e.to_string())?;
                let tmp = self
                    .dir
                    .join(format!(".beat-{}", uuid::Uuid::new_v4().simple()));
                write_private(&tmp, text.as_bytes())?;
                std::fs::rename(&tmp, &path).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("cannot refresh the lock of {id}: {e}")
                })
            }
            Some(l) => Err(format!("the lock of {id} is held by {} now", l.owner)),
            None => Err(format!("the lock of {id} is gone")),
        }
    }

    /// Give the lock back, when `owner` holds it.
    pub fn release(&self, id: &AccountId, owner: &str) {
        let path = self.path(id);
        let Ok(_gate) = self.gate(id) else { return };
        if Self::read(&path)
            .ok()
            .flatten()
            .is_some_and(|l| self.is_mine(&l, owner))
        {
            let _ = std::fs::remove_file(&path);
        }
    }

    pub fn holder(&self, id: &AccountId) -> Result<Option<LockFile>, String> {
        Self::read(&self.path(id))
    }

    /// Wait up to `wait` for the lock, polling; the error names who holds it.
    pub async fn take(&self, id: &AccountId, owner: &str, wait: Duration) -> Result<(), String> {
        let until = self
            .env
            .clock
            .now_ms()
            .saturating_add(wait.as_millis() as u64);
        loop {
            match self.try_take(id, owner)? {
                Held::Yours => return Ok(()),
                Held::By(h) => {
                    if self.env.clock.now_ms() >= until {
                        return Err(format!(
                            "the account {id} is in use by {} (process {} on {}); try again later",
                            h.owner, h.pid, h.host
                        ));
                    }
                }
            }
            self.env.clock.sleep(Duration::from_millis(250)).await;
        }
    }
}

/// Wait `total` in steps of at most [`HEARTBEAT`], calling `beat` after each, so a long wait
/// keeps its lock.
pub async fn wait_keeping(
    env: &Env,
    total: Duration,
    mut beat: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let mut left = total;
    while !left.is_zero() {
        let step = left.min(HEARTBEAT);
        env.clock.sleep(step).await;
        left -= step;
        beat()?;
    }
    Ok(())
}

/// A clock for tests: sleeping moves it forward at once.
pub struct FakeClock {
    now: Mutex<u64>,
    offset: i64,
}

impl FakeClock {
    pub fn at(now_ms: u64, utc_offset_secs: i64) -> Arc<Self> {
        Arc::new(FakeClock {
            now: Mutex::new(now_ms),
            offset: utc_offset_secs,
        })
    }
    pub fn advance(&self, d: Duration) {
        *self.now.lock().unwrap() += d.as_millis() as u64;
    }
}

#[async_trait]
impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        *self.now.lock().unwrap()
    }
    fn utc_offset_secs(&self, _: i64) -> i64 {
        self.offset
    }
    async fn sleep(&self, d: Duration) {
        self.advance(d);
        tokio::task::yield_now().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000_000;

    fn env(clock: Arc<FakeClock>) -> Env {
        Env {
            clock,
            rng: Arc::new(SplitMix::seeded(7)),
        }
    }

    fn id(s: &str) -> AccountId {
        AccountId::parse(s).unwrap()
    }

    #[test]
    fn an_account_name_is_a_safe_file_name() {
        for ok in ["ig:redagro.ar", "wa:+549111111111", "a-b_c@d"] {
            AccountId::parse(ok).unwrap();
        }
        for bad in [
            "",
            "..",
            "a/b",
            "a b",
            ".hidden",
            "a\\b",
            "x..y",
            &"a".repeat(65),
        ] {
            assert!(AccountId::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(id("ig:redagro.ar").file_name(), "ig%3Aredagro.ar");
        assert_ne!(id("ig:a").file_name(), id("ig-a").file_name());
    }

    #[test]
    fn two_owners_never_hold_one_account() {
        let dir = tempfile::tempdir().unwrap();
        let locks = Locks::new(dir.path(), env(FakeClock::at(T0, 0)));
        let a = id("ig:a");
        assert_eq!(locks.try_take(&a, "ceo").unwrap(), Held::Yours);
        assert_eq!(locks.try_take(&a, "ceo").unwrap(), Held::Yours);
        match locks.try_take(&a, "cmo").unwrap() {
            Held::By(h) => assert_eq!(h.owner, "ceo"),
            Held::Yours => panic!("a second owner took a held account"),
        }
        locks.release(&a, "cmo");
        assert!(
            locks.holder(&a).unwrap().is_some(),
            "only the holder releases"
        );
        locks.release(&a, "ceo");
        assert_eq!(locks.try_take(&a, "cmo").unwrap(), Held::Yours);
    }

    #[test]
    fn one_agent_name_in_two_processes_does_not_hold_an_account_twice() {
        let dir = tempfile::tempdir().unwrap();
        let clock = FakeClock::at(T0, 0);
        let first = Locks::new(dir.path(), env(clock.clone()));
        let second = Locks::new(dir.path(), env(clock.clone()));
        let a = id("ig:a");
        assert_eq!(first.try_take(&a, "ceo").unwrap(), Held::Yours);
        assert!(matches!(second.try_take(&a, "ceo").unwrap(), Held::By(h) if h.owner == "ceo"));
        second.release(&a, "ceo");
        assert!(
            second.beat(&a, "ceo").is_err(),
            "a taker with another token cannot refresh"
        );
        assert!(
            first.holder(&a).unwrap().is_some(),
            "only the holder releases"
        );
        first.beat(&a, "ceo").unwrap();
    }

    #[test]
    fn many_takers_of_one_stale_lock_leave_exactly_one_holder() {
        for round in 0..30 {
            let dir = tempfile::tempdir().unwrap();
            let clock = FakeClock::at(T0, 0);
            let a = id("ig:a");
            Locks::new(dir.path(), env(clock.clone()))
                .try_take(&a, "dead")
                .unwrap();
            clock.advance(STALE);
            let start = Arc::new(std::sync::Barrier::new(8));
            let takers: Vec<_> = (0..8)
                .map(|i| {
                    let (root, clock, a, start) = (
                        dir.path().to_path_buf(),
                        clock.clone(),
                        a.clone(),
                        start.clone(),
                    );
                    std::thread::spawn(move || {
                        let locks = Locks::new(&root, env(clock));
                        start.wait();
                        let owner = format!("agent{i}");
                        (owner.clone(), locks.try_take(&a, &owner))
                    })
                })
                .collect();
            let results: Vec<_> = takers.into_iter().map(|t| t.join().unwrap()).collect();
            let winners: Vec<_> = results
                .iter()
                .filter(|(_, r)| matches!(r, Ok(Held::Yours)))
                .collect();
            assert_eq!(winners.len(), 1, "round {round}: {results:?}");
            for (_, r) in &results {
                assert!(
                    matches!(r, Ok(Held::Yours) | Ok(Held::By(_))),
                    "round {round}: {results:?}"
                );
            }
            let probe = Locks::new(dir.path(), env(clock.clone()));
            assert_eq!(probe.holder(&a).unwrap().unwrap().owner, winners[0].0);
        }
    }

    #[tokio::test]
    async fn a_waiting_owner_fails_naming_the_holder() {
        let dir = tempfile::tempdir().unwrap();
        let clock = FakeClock::at(T0, 0);
        let locks = Locks::new(dir.path(), env(clock.clone()));
        let a = id("ig:a");
        locks.try_take(&a, "ceo").unwrap();
        let error = locks
            .take(&a, "cmo", Duration::from_secs(20))
            .await
            .unwrap_err();
        assert!(error.contains("in use by ceo"), "{error}");
    }

    #[tokio::test]
    async fn a_long_idle_keeps_the_lock_and_a_stale_lock_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let clock = FakeClock::at(T0, 0);
        let e = env(clock.clone());
        let locks = Locks::new(dir.path(), e.clone());
        let a = id("ig:a");
        locks.try_take(&a, "ceo").unwrap();
        // A pacing wait of 15 minutes, with a beat each minute: nobody can take it.
        wait_keeping(&e, Duration::from_secs(900), || locks.beat(&a, "ceo"))
            .await
            .unwrap();
        assert!(matches!(locks.try_take(&a, "cmo").unwrap(), Held::By(_)));
        // The holder dies: no beat for 5 minutes.
        clock.advance(STALE);
        assert_eq!(locks.try_take(&a, "cmo").unwrap(), Held::Yours);
        assert_eq!(locks.holder(&a).unwrap().unwrap().owner, "cmo");
        assert!(
            locks.beat(&a, "ceo").is_err(),
            "the old holder learns it lost the account"
        );
    }

    #[test]
    fn another_systems_lock_file_holds_the_account() {
        let dir = tempfile::tempdir().unwrap();
        let clock = FakeClock::at(T0, 0);
        let locks = Locks::new(dir.path(), env(clock.clone()));
        let a = id("wa:+549");
        std::fs::create_dir_all(dir.path().join("locks")).unwrap();
        std::fs::write(
            dir.path().join("locks/wa%3A%2B549.lock"),
            serde_json::to_string(&LockFile {
                owner: "grokbot".into(),
                pid: 1,
                host: "other".into(),
                heartbeat_ms: T0,
                token: String::new(),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(matches!(locks.try_take(&a, "ceo").unwrap(), Held::By(h) if h.owner == "grokbot"));
    }

    fn pacing_account() -> Account {
        Account {
            min_gap_secs: 240,
            max_gap_secs: 900,
            ..Account::default()
        }
    }

    #[test]
    fn the_gap_is_drawn_once_inside_its_range_and_kept_until_the_action_runs() {
        let e = env(FakeClock::at(T0, 0));
        let mut acct = pacing_account();
        assert_eq!(acct.pace(&e, Effect::Action, T0).unwrap(), Pacing::Go);
        acct.record(&e, Effect::Action, T0);
        let Pacing::Wait(first) = acct.pace(&e, Effect::Action, T0).unwrap() else {
            panic!("no wait after an action")
        };
        assert!(
            (240..=900).contains(&first.as_secs()),
            "{first:?} is outside 240 to 900 s"
        );
        let Pacing::Wait(again) = acct.pace(&e, Effect::Action, T0).unwrap() else {
            panic!()
        };
        assert_eq!(first, again, "the same gap, not a new draw");
        let ready = T0 + first.as_millis() as u64;
        assert_eq!(acct.pace(&e, Effect::Action, ready).unwrap(), Pacing::Go);
        acct.record(&e, Effect::Action, ready);
        assert_eq!(acct.next_gap_ms, None, "the next action draws its own");
    }

    #[test]
    fn the_same_seed_draws_the_same_gaps() {
        let gaps = |seed| {
            let e = Env {
                clock: FakeClock::at(T0, 0),
                rng: Arc::new(SplitMix::seeded(seed)),
            };
            (0..5)
                .map(|_| e.rng.between(240_000, 900_000))
                .collect::<Vec<_>>()
        };
        assert_eq!(gaps(3), gaps(3));
        assert_ne!(gaps(3), gaps(4));
        assert!(gaps(3).iter().all(|g| (240_000..=900_000).contains(g)));
    }

    #[test]
    fn the_daily_caps_refuse_and_a_new_local_day_starts_again() {
        // UTC-3, 21:00 local on day D is 00:00 UTC on day D+1.
        let offset = -3 * 3600;
        let evening = T0 - (T0 % 86_400_000) + 86_400_000 - 1000;
        let e = env(FakeClock::at(evening, offset));
        let mut acct = Account {
            daily: Daily {
                actions: 3,
                sends: 2,
            },
            min_gap_secs: 0,
            max_gap_secs: 0,
            ..Account::default()
        };
        for n in 0..3 {
            assert_eq!(
                acct.pace(&e, Effect::Action, evening).unwrap(),
                Pacing::Go,
                "{n}"
            );
            acct.record(&e, Effect::Action, evening);
        }
        assert_eq!(
            acct.pace(&e, Effect::Action, evening).unwrap(),
            Pacing::Refused("daily limit reached (3/3)".into())
        );
        // Midnight UTC is still the same local day.
        let after_utc_midnight = evening + 2000;
        assert!(matches!(
            acct.pace(&e, Effect::Action, after_utc_midnight).unwrap(),
            Pacing::Refused(_)
        ));
        // Midnight local: counted again from zero.
        let local_midnight = evening + 3 * 3_600_000 + 2000;
        assert_eq!(
            acct.pace(&e, Effect::Action, local_midnight).unwrap(),
            Pacing::Go
        );
        assert_eq!(acct.counts, Counts::default());
    }

    #[test]
    fn sends_have_their_own_cap() {
        let e = env(FakeClock::at(T0, 0));
        let mut acct = Account {
            daily: Daily {
                actions: 30,
                sends: 1,
            },
            min_gap_secs: 0,
            max_gap_secs: 0,
            ..Account::default()
        };
        acct.record(&e, Effect::Send, T0);
        assert_eq!(
            acct.pace(&e, Effect::Send, T0).unwrap(),
            Pacing::Refused("daily limit reached (1/1 sends)".into())
        );
        assert_eq!(acct.pace(&e, Effect::Action, T0).unwrap(), Pacing::Go);
    }

    #[test]
    fn the_hours_of_an_account_are_local_and_may_cross_midnight() {
        let day = Window {
            from: "08:30".into(),
            to: "20:30".into(),
        };
        assert!(day.contains(8 * 60 + 30).unwrap());
        assert!(!day.contains(20 * 60 + 30).unwrap());
        assert!(!day.contains(3 * 60).unwrap());
        let night = Window {
            from: "22:00".into(),
            to: "06:00".into(),
        };
        assert!(night.contains(23 * 60).unwrap() && night.contains(60).unwrap());
        assert!(!night.contains(12 * 60).unwrap());
        assert!(Window {
            from: "25:00".into(),
            to: "x".into()
        }
        .contains(0)
        .is_err());
        // 14:00 UTC is 11:00 in UTC-3: inside; at 02:00 UTC (23:00 before) it is outside.
        let e = env(FakeClock::at(T0, -3 * 3600));
        let at = |h: u64| T0 - (T0 % 86_400_000) + h * 3_600_000;
        let mut acct = Account {
            window: Some(day),
            ..Account::default()
        };
        assert_eq!(acct.pace(&e, Effect::Action, at(14)).unwrap(), Pacing::Go);
        assert!(matches!(
            acct.pace(&e, Effect::Action, at(2)).unwrap(),
            Pacing::Refused(m) if m.contains("outside the hours")
        ));
    }

    #[test]
    fn a_block_pauses_a_day_then_three_days_when_it_repeats_in_a_week() {
        let mut acct = Account::default();
        acct.pause("HTTP 429", true, T0);
        assert_eq!(
            acct.cooldown.as_ref().unwrap().until_ms,
            Some(T0 + 24 * 3_600_000)
        );
        let day_later = T0 + 25 * 3_600_000;
        acct.pause("HTTP 403", true, day_later);
        assert_eq!(
            acct.cooldown.as_ref().unwrap().until_ms,
            Some(day_later + 72 * 3_600_000)
        );
        // Eight days after the last, it is a first block again.
        let much_later = day_later + 8 * 86_400_000;
        acct.pause("HTTP 403", true, much_later);
        assert_eq!(
            acct.cooldown.as_ref().unwrap().until_ms,
            Some(much_later + 24 * 3_600_000)
        );
    }

    #[test]
    fn a_login_or_checkpoint_pause_lasts_until_the_person_clears_it() {
        let mut acct = Account::default();
        acct.pause("a checkpoint", false, T0);
        let a = id("ig:a");
        let year = T0 + 365 * 86_400_000;
        let why = acct.refuses(&a, "ceo", year).unwrap();
        assert!(
            why.contains("paused") && why.contains("checkpoint"),
            "{why}"
        );
        acct.cooldown = None;
        assert!(acct.refuses(&a, "ceo", year).is_none());
    }

    #[test]
    fn an_account_refuses_another_system_and_agents_off_its_list() {
        let a = id("ig:a");
        let mut acct = Account {
            owner_system: "grokbot".into(),
            ..Account::default()
        };
        assert!(acct.refuses(&a, "ceo", T0).unwrap().contains("grokbot"));
        acct.owner_system = "ark".into();
        acct.agents = vec!["redagro-cmo".into()];
        assert!(acct.refuses(&a, "redagro-ceo", T0).is_some());
        assert!(acct.refuses(&a, "project/redagro-cmo", T0).is_none());
        assert!(acct
            .refuses(&a, "project/redagro-cmo/thread/s-1", T0)
            .is_none());
    }

    #[tokio::test]
    async fn a_new_account_is_created_with_defaults_and_a_failed_change_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path());
        let a = id("ig:a");
        assert!(registry.list().await.unwrap().is_empty());
        registry.edit(&a, |_| Ok(())).await.unwrap();
        let stored = registry.get(&a).await.unwrap();
        assert_eq!(
            stored.daily,
            Daily {
                actions: 30,
                sends: 6
            }
        );
        assert_eq!((stored.min_gap_secs, stored.max_gap_secs), (240, 900));
        assert_eq!(stored.owner_system, "ark");
        let text = std::fs::read_to_string(dir.path().join("accounts.json")).unwrap();
        assert!(!text.to_lowercase().contains("password"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("accounts.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }
        std::fs::write(
            dir.path().join("accounts.json"),
            r#"{"accounts":{"ig:a":{"daily":{"actions":2,"sends":1},"agents":["x"]}}}"#,
        )
        .unwrap();
        let edited = registry.get(&a).await.unwrap();
        assert_eq!(edited.daily.actions, 2);
        assert_eq!(
            edited.min_gap_secs, 240,
            "a missing field takes its default"
        );
        std::fs::write(dir.path().join("accounts.json"), "not json").unwrap();
        assert!(registry.get(&a).await.unwrap_err().contains("not valid"));
    }
}
