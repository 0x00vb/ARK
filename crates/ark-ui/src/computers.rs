//! The person's own computers, reached over SSH (ADR 0052, Reach). Adding one sets it up with
//! `ark-reach` (connect, look, install the app's build, start it as a service, pair), keeps a
//! tunnel to it, and links it ([`ark_interact::links`]): its name becomes a place a chat can run.
//!
//! | Kept | Where |
//! |---|---|
//! | a record per computer: name, `user@host`, its socket there | the store (`computer`) |
//! | its token | the app's [`Secrets`] (the keychain on a Mac), never on screen |
//! | the tunnel's sockets and `ssh`'s control sockets (Unix) | a short 0700 folder of this user's |
//!
//! The app supplies what to install: a [`ServeContract`] and the build for a computer's
//! system ([`ComputerSetup`]). ARK never names the program.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_interact::ark_sdk::prelude::ark_connect::Secrets;
use ark_interact::links::{Link, Links};
pub use ark_reach;
use ark_reach::{Build, Facts, Plan, ServeContract, Session, Ssh, Target, Tunnel};
use ark_sdk::prelude::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::access::{ComputerCheck, RedeemedComputer};

/// Whether the store at `store_root` keeps the computer `name`, or kept it and the person
/// removed it since: an app that moved its own copy here ([`crate::ArkUi::keep_computer`])
/// forgets that copy then, and never moves it again.
pub fn kept(store_root: &std::path::Path, name: &str) -> ark_store::Result<bool> {
    let store = ark_store::Store::open(store_root)?;
    Ok(store.get_record(KIND, name)?.is_some() || store.get_record(REMOVED, name)?.is_some())
}

/// A code for a computer to join the runtime that serves the store at `store_root`, named
/// `name` there (ADR 0138): `K7Q4-ZP2M`, good for ten minutes. For an app's command on the
/// same store as that runtime, which reads `access.json` at each join.
pub fn invite(store_root: &std::path::Path, name: &str) -> anyhow::Result<String> {
    let name = name.trim();
    anyhow::ensure!(
        !name.is_empty() && name.chars().count() <= 64,
        "a computer needs a name of 1 to 64 characters"
    );
    crate::access::Tokens::in_store(store_root).computer_code_for(INVITE, name, "")
}

/// [`invite`] for a computer of the person whose ARK Account is `account`, as the program that
/// signed them in knows it (never as the joining computer says). Only such a computer of this
/// runtime's own owner lends to them and counts as theirs (ADR 0149).
pub fn invite_for(
    store_root: &std::path::Path,
    name: &str,
    account: &str,
) -> anyhow::Result<String> {
    let (name, account) = (name.trim(), account.trim());
    anyhow::ensure!(
        !name.is_empty() && name.chars().count() <= 64,
        "a computer needs a name of 1 to 64 characters"
    );
    anyhow::ensure!(
        !account.is_empty() && account.len() <= 500,
        "an account id has 1 to 500 characters"
    );
    crate::access::Tokens::in_store(store_root).computer_code_for(INVITE, name, account)
}

/// Remove the computer `id` (`c` and 12 hex characters) that joined the runtime serving the
/// store at `store_root`, from an app's command: its credential ends at once, so its next dial
/// hears `removed` and it signs that runtime out; the runtime forgets it within seconds, as
/// if the person removed it there. Whether it was a live member; removing one twice is not
/// an error.
pub fn remove_joined(store_root: &std::path::Path, id: &str) -> anyhow::Result<bool> {
    anyhow::ensure!(
        id.len() == 13
            && id.starts_with('c')
            && id[1..]
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "a computer's id is c and 12 hex characters"
    );
    crate::access::Tokens::in_store(store_root).revoke_computer(id)
}

/// Computers the person removed, by name.
const REMOVED: &str = "computer_removed";

/// The build for a computer, from what Look found there (its system and architecture).
pub type BuildFor = Arc<dyn Fn(&Facts) -> anyhow::Result<Build> + Send + Sync>;

/// What an app gives so the person can add computers.
#[derive(Clone)]
pub struct ComputerSetup {
    pub contract: Arc<dyn ServeContract>,
    pub build: BuildFor,
    /// Where tokens are kept.
    pub secrets: Arc<dyn Secrets>,
    /// The `ssh` config to read hosts from and connect with; `None`: the person's own.
    pub ssh_config: Option<PathBuf>,
}

const KIND: &str = "computer";

/// How long a code for a computer to join stays good.
const INVITE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    name: String,
    /// `user@host` or a host from `~/.ssh/config`.
    #[serde(default)]
    target: String,
    /// The socket it serves on there.
    #[serde(default)]
    socket: String,
    /// It keeps running after the person logs out there.
    #[serde(default)]
    linger: bool,
    /// The token's name there.
    #[serde(default)]
    token: String,
    /// A computer reached by its address (`https://…`), not over SSH: no tunnel, nothing to
    /// install. Its token is a session it gave for a code.
    #[serde(default)]
    url: Option<String>,
    /// A computer that dials out to this runtime (ADR 0138): its id in `access.json`. Its
    /// link is a socket here that the dial carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dial: Option<String>,
    /// The ARK Account it joined as; empty when not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    account: String,
    /// It joined again and has not dialed with its new credential yet: the account it has from
    /// then on ([`Computers::dialed`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

pub(crate) struct Computers {
    owner: std::sync::OnceLock<String>,
    setup: ComputerSetup,
    engine: Arc<Engine>,
    links: Arc<Links>,
    /// Short enough for a Unix socket path: `ssh`'s control sockets and the tunnels' ends.
    dir: PathBuf,
    tunnels: Mutex<HashMap<String, Tunnel>>,
    /// Setups running, by target.
    busy: Mutex<std::collections::HashSet<String>>,
    /// The last command a step left for the person to run in a terminal, by target: never
    /// one a client sends.
    terminals: Mutex<HashMap<String, Vec<String>>>,
    /// This runtime's saved tokens, once it serves with them: computers can dial in then.
    tokens: std::sync::OnceLock<crate::access::Tokens>,
    /// One join at a time: a name is checked and kept together.
    joining: Mutex<()>,
    /// The line a person runs on a computer to join, from the app.
    join_command: std::sync::OnceLock<String>,
    /// The dial carried for each computer id: a new dial ends the one before.
    dials: Mutex<HashMap<String, Dialed>>,
    /// Whether the host watches for computers removed by an app's command.
    watching_removed: std::sync::atomic::AtomicBool,
}

/// One carried dial: dropping `stop` ends it; `done` is free once it has ended.
struct Dialed {
    stop: tokio::sync::oneshot::Sender<()>,
    done: Arc<tokio::sync::Mutex<()>>,
    /// When this dial was carried here.
    at: std::time::Instant,
}

fn secret_name(name: &str) -> String {
    format!("computer:{name}")
}

/// The secret for the token of [`Record::next`].
fn next_secret_name(name: &str) -> String {
    format!("computer:{name}:next")
}

/// A folder of this user's only, with a short path: socket paths are limited to about 100
/// bytes, which a store under `~/Library/Application Support` can exceed.
pub(crate) fn short_dir() -> PathBuf {
    #[cfg(unix)]
    {
        // The person's own id, from their home folder. `Computers::dir` refuses the folder
        // when another user made it first.
        use std::os::unix::fs::MetadataExt;
        let uid = ark_os::dirs::home()
            .and_then(|h| std::fs::metadata(h).ok())
            .map(|m| m.uid())
            .unwrap_or(0);
        PathBuf::from(format!("/tmp/ark-{uid}"))
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir().join("ark-reach")
    }
}

impl Computers {
    pub(crate) fn new(setup: ComputerSetup, engine: Arc<Engine>, links: Arc<Links>) -> Arc<Self> {
        Arc::new(Computers {
            owner: Default::default(),
            setup,
            engine,
            links,
            dir: short_dir(),
            tunnels: Mutex::new(HashMap::new()),
            busy: Mutex::new(Default::default()),
            terminals: Mutex::new(HashMap::new()),
            tokens: std::sync::OnceLock::new(),
            join_command: std::sync::OnceLock::new(),
            joining: Mutex::new(()),
            dials: Mutex::new(HashMap::new()),
            watching_removed: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Computers may dial in from now on, checked against `tokens` (ADR 0138).
    pub(crate) fn use_tokens(&self, tokens: crate::access::Tokens) {
        let _ = self.tokens.set(tokens);
    }

    pub(crate) fn use_join_command(&self, line: String) {
        let _ = self.join_command.set(line);
    }

    /// The line to run on a computer to join, with `{url}` and `{code}`.
    pub(crate) fn join_command(&self) -> Option<&str> {
        self.join_command.get().map(String::as_str)
    }

    /// Whether a computer can join this runtime by dialing out to it.
    pub(crate) fn can_invite(&self) -> bool {
        cfg!(unix) && self.tokens.get().is_some()
    }

    /// A code a computer trades to join, good for ten minutes, and when it ends. It names no
    /// account: the owner also gives it to others ([`invite_for`] names one).
    pub(crate) fn invite(&self) -> anyhow::Result<(String, u64)> {
        let tokens = self
            .tokens
            .get()
            .filter(|_| cfg!(unix))
            .ok_or_else(|| anyhow::anyhow!("computers cannot join this runtime"))?;
        let code = tokens.computer_code_for(INVITE, "", "")?;
        let ends = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
            + INVITE.as_millis() as u64;
        Ok((code, ends))
    }

    /// A computer traded its code: keep it as `name` (another number when taken), with the
    /// token it gave for this runtime, and link it. One that sent the credential of its place
    /// here (`was`) keeps that place ([`Self::rejoined`]). Its id and name here.
    pub(crate) fn joined(
        &self,
        new: &RedeemedComputer,
        was: &str,
        name: &str,
        token: &str,
    ) -> anyhow::Result<(String, String)> {
        anyhow::ensure!(!token.is_empty(), "the computer sent no token");
        let _one = self.joining.lock().unwrap();
        if let Some(kept) = self.rejoined(new, was, token)? {
            return Ok(kept);
        }
        let (id, account) = (new.id.as_str(), new.account.as_str());
        let base: String = name
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
            .take(40)
            .collect::<String>()
            .trim()
            .to_string();
        let base = if base.is_empty() {
            "computer".to_string()
        } else {
            base
        };
        let taken: Vec<String> = self.records().into_iter().map(|r| r.name).collect();
        let mut name = base.clone();
        let mut k = 2;
        while taken.contains(&name) {
            name = format!("{base} {k}");
            k += 1;
        }
        self.setup.secrets.set(&secret_name(&name), token)?;
        let r = Record {
            name: name.clone(),
            target: name.clone(),
            linger: true,
            dial: Some(id.to_string()),
            account: account.to_string(),
            ..Default::default()
        };
        self.engine
            .store
            .put_record(KIND, &name, "", &serde_json::to_value(&r)?)?;
        let _ = self.engine.store.delete_record(REMOVED, &name);
        if let Err(e) = self.connect(&r) {
            let _ = self.engine.store.delete_record(KIND, &name);
            let _ = self.setup.secrets.delete(&secret_name(&name));
            return Err(e);
        }
        Ok((id.to_string(), name))
    }

    /// The place of a computer that joins again, by its id and name: it proved to be the same
    /// installation with the live credential this runtime gave it, and its code is for the same
    /// account or names none, or it joined before accounts were kept. A name, an id or another
    /// account's code never takes a place (ADR 0149). What it had works until it dials with its
    /// new credential ([`Self::dialed`]): the answer to this join may never reach it.
    fn rejoined(
        &self,
        new: &RedeemedComputer,
        was: &str,
        token: &str,
    ) -> anyhow::Result<Option<(String, String)>> {
        let Some(tokens) = self.tokens.get() else {
            return Ok(None);
        };
        let ComputerCheck::Live(id) = tokens.check_computer(was) else {
            return Ok(None);
        };
        let same = |r: &Record| {
            let account = [r.account.as_str(), ""].contains(&new.account.as_str());
            r.dial.as_deref() == Some(&id) && (r.account.is_empty() || account)
        };
        let Some(mut kept) = self.records().into_iter().find(same) else {
            return Ok(None);
        };
        if !tokens.rejoin_computer(&new.id, was)? {
            return Ok(None);
        }
        let account = match new.account.as_str() {
            "" => kept.account.clone(),
            named => named.to_string(),
        };
        self.setup
            .secrets
            .set(&next_secret_name(&kept.name), token)?;
        kept.next = Some(account);
        self.engine
            .store
            .put_record(KIND, &kept.name, "", &serde_json::to_value(&kept)?)?;
        Ok(Some((id, kept.name)))
    }

    /// The computer `id` dials with `credential`. Whether it should join again.
    pub(crate) fn dialed(&self, id: &str, credential: &str) -> anyhow::Result<bool> {
        self.settle(id, credential)?;
        Ok(self.asks_again(id))
    }

    /// The first dial with the credential its last join gave the computer `id` proves that the
    /// answer arrived: the token and account of that join count from now on, and the credential
    /// before ends.
    fn settle(&self, id: &str, credential: &str) -> anyhow::Result<()> {
        let Some(tokens) = self.tokens.get() else {
            return Ok(());
        };
        let _one = self.joining.lock().unwrap();
        if !tokens.newest_credential(credential) {
            return Ok(());
        }
        let joined = |r: &Record| r.dial.as_deref() == Some(id) && r.next.is_some();
        if let Some(mut kept) = self.records().into_iter().find(joined) {
            let secrets = &self.setup.secrets;
            let next = next_secret_name(&kept.name);
            let token = secrets
                .get(&next)?
                .ok_or_else(|| anyhow::anyhow!("no token kept for {}", kept.name))?;
            secrets.set(&secret_name(&kept.name), &token)?;
            kept.account = kept.next.take().unwrap_or_default();
            // Before the record: when it fails, the join still waits and the next dial tries again.
            self.connect(&kept)?;
            self.engine
                .store
                .put_record(KIND, &kept.name, "", &serde_json::to_value(&kept)?)?;
            let _ = secrets.delete(&next);
        }
        tokens.end_older_credentials(credential)
    }

    /// Whether the computer `id` should join again: this runtime has an owner, and does not know
    /// whose that computer is.
    fn asks_again(&self, id: &str) -> bool {
        let unknown = |r: &Record| r.dial.as_deref() == Some(id) && r.account.is_empty();
        self.owner.get().is_some() && self.records().iter().any(unknown)
    }

    fn dial_socket(&self, id: &str) -> std::io::Result<PathBuf> {
        Ok(self.private("dial")?.join(format!("{id}.sock")))
    }

    /// The ARK Account that owns this runtime, when it was started for one.
    pub(crate) fn owned_by(&self, account: &str) {
        let _ = self.owner.set(account.to_string());
    }

    /// Whether the joined computer `name` may not use this runtime's own shell or browser: the
    /// runtime has an owner and the computer is not known to be theirs. Both hold the owner's
    /// sign-in (ADR 0149).
    pub(crate) fn owner_only(&self, name: &str) -> bool {
        self.owner.get().is_some() && !self.owners(name)
    }

    /// Whether the joined computer `name` is its owner's: it joined as their ARK Account.
    pub(crate) fn owners(&self, name: &str) -> bool {
        let Some(owner) = self.owner.get() else {
            return false;
        };
        self.records()
            .iter()
            .any(|r| r.name == name && r.dial.is_some() && r.account == *owner)
    }

    /// The names of the computers that dial in.
    pub(crate) fn dial_names(&self) -> Vec<String> {
        self.records()
            .into_iter()
            .filter(|r| r.dial.is_some())
            .map(|r| r.name)
            .collect()
    }

    /// The computers that dial in and are dialed now, the one that dialed last first.
    pub(crate) fn dialed_recent(&self) -> Vec<String> {
        let mut dialed: Vec<(std::time::Instant, String)> = self
            .dials
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, d)| Some((d.at, self.dial_name(id)?)))
            .collect();
        dialed.sort_by_key(|d| std::cmp::Reverse(d.0));
        dialed.into_iter().map(|(_, name)| name).collect()
    }

    /// The name here of the computer `id` that dials in.
    pub(crate) fn dial_name(&self, id: &str) -> Option<String> {
        self.records()
            .into_iter()
            .find(|r| r.dial.as_deref() == Some(id))
            .map(|r| r.name)
    }

    /// The id of the computer called `name` that dials in.
    pub(crate) fn dial_id(&self, name: &str) -> Option<String> {
        self.records()
            .into_iter()
            .find(|r| r.name == name)
            .and_then(|r| r.dial)
    }

    /// True the first time only: the one watcher of removed computers starts then.
    pub(crate) fn start_watching_removed(&self) -> bool {
        !self
            .watching_removed
            .swap(true, std::sync::atomic::Ordering::SeqCst)
    }

    /// The computers kept here whose credential ended outside this process
    /// ([`remove_joined`]).
    pub(crate) fn removed_elsewhere(&self) -> Vec<String> {
        let Some(tokens) = self.tokens.get() else {
            return Vec::new();
        };
        self.records()
            .into_iter()
            .filter(|r| {
                r.dial
                    .as_deref()
                    .is_some_and(|id| tokens.computer_removed(id))
            })
            .map(|r| r.name)
            .collect()
    }

    /// Whether the computer `id` is one kept here (it may dial).
    pub(crate) fn dials(&self, id: &str) -> bool {
        self.records().iter().any(|r| r.dial.as_deref() == Some(id))
    }

    /// Carry the dial of computer `id` until it ends, or until a newer dial of it. Streams the
    /// computer opens go to `opened`.
    pub(crate) async fn carry<S>(
        &self,
        id: &str,
        ws: tokio_tungstenite::WebSocketStream<S>,
        opened: tokio::sync::mpsc::Sender<tokio::io::DuplexStream>,
    ) -> anyhow::Result<()>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        #[cfg(unix)]
        {
            let path = self.dial_socket(id)?;
            let (stop, stopped) = tokio::sync::oneshot::channel();
            let done = Arc::new(tokio::sync::Mutex::new(()));
            let before = self.dials.lock().unwrap().insert(
                id.to_string(),
                Dialed {
                    stop,
                    done: done.clone(),
                    at: std::time::Instant::now(),
                },
            );
            // The dial before goes first, and its socket with it.
            if let Some(before) = before {
                drop(before.stop);
                let _ = before.done.lock().await;
            }
            let _held = done.lock().await;
            let ended = tokio::select! {
                ended = crate::dial::carry(ws, &path, opened) => ended,
                _ = stopped => Ok(()),
            };
            ended
        }
        #[cfg(not(unix))]
        {
            let _ = (id, ws, opened);
            anyhow::bail!("this system has no Unix sockets")
        }
    }

    /// A folder of `dir`, checked first: this user's own, 0700, not a link, so another user
    /// of this computer cannot swap the sockets in it.
    fn private(&self, sub: &str) -> std::io::Result<PathBuf> {
        ark_reach::private_dir(&self.dir)?;
        let d = self.dir.join(sub);
        ark_reach::private_dir(&d)?;
        Ok(d)
    }

    fn records(&self) -> Vec<Record> {
        self.engine
            .store
            .list_records(KIND, None)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect()
    }

    fn record(&self, name: &str) -> Option<Record> {
        self.records().into_iter().find(|r| r.name == name)
    }

    /// The computers added, each with how its link is and whether it stops at logout.
    pub(crate) fn list(&self) -> Vec<Value> {
        let busy = self.busy.lock().unwrap().clone();
        self.records()
            .into_iter()
            .map(|r| {
                json!({
                    "name": r.name,
                    "target": r.target,
                    "state": self.links.state(&r.name),
                    "linger": r.linger,
                    "busy": busy.contains(&r.target),
                    // It dials out to this runtime: nothing to install or keep running here.
                    "dial": r.dial.is_some(),
                    // Reached at its address: its sign-in there stays until signed out there.
                    "address": r.url.is_some(),
                })
            })
            .collect()
    }

    /// The hosts of `~/.ssh/config` not added yet.
    pub(crate) async fn hosts(&self) -> Vec<Value> {
        let added: Vec<String> = self.records().into_iter().map(|r| r.target).collect();
        ark_reach::hosts(self.setup.ssh_config.as_deref())
            .await
            .into_iter()
            .filter(|h| !added.contains(&h.name))
            .map(|h| json!({ "name": h.name, "user": h.user, "hostname": h.hostname }))
            .collect()
    }

    /// Open the tunnels of the computers added before, and link them (at start).
    pub(crate) fn start(self: &Arc<Self>) {
        let (me, mut woken) = (Arc::downgrade(self), self.links.waking());
        tokio::spawn(async move {
            while woken.changed().await.is_ok() {
                let Some(me) = me.upgrade() else { return };
                for tunnel in me.tunnels.lock().unwrap().values() {
                    tunnel.wake();
                }
            }
        });
        for r in self.records() {
            if let Err(e) = self.connect(&r) {
                tracing::warn!("computer {}: {e:#}", r.name);
            }
        }
    }

    /// Keep a tunnel to `r` and link it with its token.
    fn connect(&self, r: &Record) -> anyhow::Result<()> {
        if let Some(id) = &r.dial {
            let token = self
                .setup
                .secrets
                .get(&secret_name(&r.name))?
                .ok_or_else(|| anyhow::anyhow!("no token kept for {}", r.name))?;
            let socket = self.dial_socket(id)?;
            self.links.add(Link::new(
                r.name.clone(),
                format!("unix:{}", socket.display()),
                token,
            ));
            return Ok(());
        }
        if let Some(url) = &r.url {
            let token = self
                .setup
                .secrets
                .get(&secret_name(&r.name))?
                .ok_or_else(|| anyhow::anyhow!("no token kept for {}", r.name))?;
            self.links
                .add(Link::new(r.name.clone(), url.clone(), token));
            return Ok(());
        }
        let ssh = Ssh::system(self.setup.ssh_config.clone())
            .ok_or_else(|| anyhow::anyhow!("this computer has no ssh"))?;
        let target = Target::parse(&r.target).map_err(anyhow::Error::msg)?;
        let tunnel = Tunnel::open(&ssh, &target, &self.private("tunnels")?, &r.socket)?;
        let token = self
            .setup
            .secrets
            .get(&secret_name(&r.name))?
            .ok_or_else(|| anyhow::anyhow!("no token kept for {}", r.name))?;
        self.links
            .add(Link::new(r.name.clone(), tunnel.local().address(), token));
        self.tunnels.lock().unwrap().insert(r.name.clone(), tunnel);
        Ok(())
    }

    /// Set up `target` and add it. Progress goes to `emit` as `{kind: "computer_setup",
    /// target, step}`, then `{.., done: true, name}` or `{.., failure: {step, words, terminal}}`.
    pub(crate) fn add(
        self: &Arc<Self>,
        target: &str,
        token_name: String,
        emit: Arc<dyn Fn(Value) + Send + Sync>,
    ) -> anyhow::Result<()> {
        let target = Target::parse(target.trim()).map_err(anyhow::Error::msg)?;
        let key = target.to_string();
        if !self.busy.lock().unwrap().insert(key.clone()) {
            anyhow::bail!("{} is being set up", target.host());
        }
        let me = self.clone();
        tokio::spawn(async move {
            let out = me.run_setup(&target, &token_name, &emit).await;
            me.busy.lock().unwrap().remove(&key);
            match out {
                Ok(name) => emit(
                    json!({ "kind": "computer_setup", "target": key, "done": true, "name": name }),
                ),
                Err((step, cause, words, terminal)) => {
                    // The window says the cause in its own words; ssh's are for the log.
                    tracing::warn!(computer = %key, %step, ?cause, %words, "computer setup failed");
                    if let Some(t) = &terminal {
                        me.terminals.lock().unwrap().insert(key.clone(), t.clone());
                    }
                    emit(json!({
                        "kind": "computer_setup", "target": key,
                        "failure": { "step": step, "cause": cause, "words": words, "terminal": terminal.is_some() },
                    }))
                }
            }
        });
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    async fn run_setup(
        &self,
        target: &Target,
        token_name: &str,
        emit: &Arc<dyn Fn(Value) + Send + Sync>,
    ) -> Result<String, (String, ark_reach::Kind, String, Option<Vec<String>>)> {
        let fail =
            |step: &str, words: String| (step.to_string(), ark_reach::Kind::Failed, words, None);
        let ssh = Ssh::system(self.setup.ssh_config.clone())
            .ok_or_else(|| fail("connect", "This computer has no ssh".into()))?;
        let dir = self
            .private("ssh")
            .map_err(|e| fail("connect", e.to_string()))?;
        let session = Session::new(ssh.clone(), target.clone(), &dir)
            .map_err(|e| fail("connect", e.to_string()))?;
        let failure = |f: ark_reach::Failure| {
            let step = serde_json::to_value(f.step)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            let mut words = f.words;
            if let Some(last) = f.log.last() {
                words = format!("{words}: {last}");
            }
            (step, f.kind, words, f.terminal)
        };
        let key = target.to_string();
        let step = |s: ark_reach::Step| {
            emit(json!({ "kind": "computer_setup", "target": key, "step": s }));
        };
        // The build depends on what is there: look first, then set up with it.
        step(ark_reach::Step::Connect);
        session.connect().await.map_err(failure)?;
        step(ark_reach::Step::Look);
        let facts = session
            .look(self.setup.contract.as_ref())
            .await
            .map_err(failure)?;
        let build = (self.setup.build)(&facts).map_err(|e| fail("install", format!("{e:#}")))?;
        let done = ark_reach::setup(
            &session,
            self.setup.contract.as_ref(),
            Plan {
                build: &build,
                token: Some(token_name),
            },
            step,
        )
        .await
        .map_err(failure)?;
        session.close().await;
        let name = done.host.name.clone();
        let name = if name.is_empty() {
            target.host().to_string()
        } else {
            name
        };
        let token = done
            .token
            .ok_or_else(|| fail("pair", "No token came back".into()))?;
        self.setup
            .secrets
            .set(&secret_name(&name), token.expose())
            .map_err(|e| fail("pair", e.to_string()))?;
        let r = Record {
            name: name.clone(),
            target: target.to_string(),
            socket: done.started.socket.clone(),
            linger: done.started.linger,
            token: token_name.to_string(),
            url: None,
            dial: None,
            account: String::new(),
            next: None,
        };
        if let Some(t) = done.started.linger_terminal {
            self.terminals.lock().unwrap().insert(r.target.clone(), t);
        }
        let _ = self.engine.store.put_record(
            KIND,
            &name,
            "",
            &serde_json::to_value(&r).unwrap_or_default(),
        );
        emit(json!({ "kind": "computer_setup", "target": r.target, "step": "tunnel" }));
        self.connect(&r)
            .map_err(|e| fail("tunnel", format!("{e:#}")))?;
        let up = {
            let t = self.tunnels.lock().unwrap();
            t.get(&name).map(|t| t.state())
        };
        if let Some(mut st) = up {
            let ok = tokio::time::timeout(
                Duration::from_secs(20),
                st.wait_for(|s| !matches!(s, ark_reach::TunnelState::Connecting)),
            )
            .await;
            if let Ok(Ok(s)) = ok {
                if let ark_reach::TunnelState::Down(why) = &*s {
                    return Err(fail("tunnel", why.clone()));
                }
            }
        }
        Ok(name)
    }

    /// Add the computer at `url` (an ARK runtime with a public address, ADR 0047) with a code
    /// made there: the code becomes a session, kept as this computer's token for it.
    pub(crate) async fn add_address(&self, url: &str, code: &str) -> anyhow::Result<String> {
        let (url, session) = redeem(url, code).await?;
        let name = reqwest::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| url.clone());
        self.keep_address(&name, &url, &session)?;
        Ok(name)
    }

    /// Keep a computer reached at `url` with `token` (an app moving what it kept before).
    pub(crate) fn keep_address(&self, name: &str, url: &str, token: &str) -> anyhow::Result<()> {
        self.setup.secrets.set(&secret_name(name), token)?;
        let r = Record {
            name: name.to_string(),
            target: url.to_string(),
            linger: true,
            url: Some(url.to_string()),
            ..Default::default()
        };
        self.engine
            .store
            .put_record(KIND, name, "", &serde_json::to_value(&r)?)?;
        let _ = self.engine.store.delete_record(REMOVED, name);
        self.connect(&r)
    }

    /// The command a step left for the person (`ssh` asking about a host key, `sudo` to keep
    /// the service running after logout), for a terminal on this computer.
    pub(crate) fn terminal_for(&self, target: &str) -> Option<Vec<String>> {
        self.terminals.lock().unwrap().get(target).cloned()
    }

    /// Take ARK off `name`: forget there the keys this computer sent, revoke its token, stop
    /// and delete the program (and its store there when `delete_store`); then forget it here:
    /// its token, its link, its chats. `here_only`: a computer that no longer answers (gone,
    /// rebuilt) is forgotten here alone; what was there stays there.
    pub(crate) async fn remove(
        &self,
        name: &str,
        delete_store: bool,
        here_only: bool,
    ) -> anyhow::Result<()> {
        let r = self
            .record(name)
            .ok_or_else(|| anyhow::anyhow!("{name} is not added here"))?;
        if !here_only {
            // The keys this computer sent there go first, while it still answers.
            let sent = ark_interact::held::keys_sent(&self.engine, name);
            if !sent.is_empty() {
                anyhow::ensure!(
                    self.links.state(name) == Some(ark_interact::links::State::Ok),
                    "{name} is not answering, so the keys this computer sent there cannot be forgotten there. Remove it here only, and they stay on {name}"
                );
                self.links
                    .chat(name, "chat_key", json!({ "forget": sent }))
                    .await?;
            }
            if r.dial.is_some() {
                // It signs this runtime out there first, while it still answers; one that does
                // not answer signs itself out at its next dial (the credential is revoked).
                if self.links.state(name) == Some(ark_interact::links::State::Ok) {
                    if let Err(e) = self.links.hub(name, "hub_leave", json!({})).await {
                        tracing::info!("{name}: could not sign out there now: {e:#}");
                    }
                }
            } else if r.url.is_none() {
                let ssh = Ssh::system(self.setup.ssh_config.clone())
                    .ok_or_else(|| anyhow::anyhow!("this computer has no ssh"))?;
                let target = Target::parse(&r.target).map_err(anyhow::Error::msg)?;
                let session = Session::new(ssh, target, &self.private("ssh")?)?;
                let done = ark_reach::remove(
                    &session,
                    self.setup.contract.as_ref(),
                    Some(&r.token),
                    delete_store,
                )
                .await;
                session.close().await;
                done.map_err(|f| anyhow::anyhow!(f.words))?;
            }
        }
        let _one = self.joining.lock().unwrap();
        if let (Some(id), Some(tokens)) = (&r.dial, self.tokens.get()) {
            tokens.revoke_computer(id)?;
            if let Some(d) = self.dials.lock().unwrap().remove(id) {
                drop(d.stop);
            }
        }
        ark_interact::held::forget_keys_sent(&self.engine, name);
        let _ = self
            .engine
            .store
            .put_record(REMOVED, name, "", &json!({ "name": name }));
        self.tunnels.lock().unwrap().remove(name);
        self.links.remove(name);
        let _ = self.setup.secrets.delete(&secret_name(name));
        let _ = self.setup.secrets.delete(&next_secret_name(name));
        self.engine.store.delete_record(KIND, name)?;
        // Its chats were there: they leave this computer's lists too.
        for c in ark_interact::held::list(&self.engine, None) {
            if c.place == name {
                let _ = ark_interact::held::forget(&self.engine, &c.session);
            }
        }
        Ok(())
    }
}

/// Trade a code for a session at the runtime at `url`: the address as kept, and the session.
async fn redeem(url: &str, code: &str) -> anyhow::Result<(String, String)> {
    let url = url.trim().trim_end_matches('/').to_string();
    let parsed = reqwest::Url::parse(&url)
        .map_err(|_| anyhow::anyhow!("Type the whole address, starting with https://"))?;
    let local = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    anyhow::ensure!(
        parsed.scheme() == "https" || (local && parsed.scheme() == "http"),
        "The address must start with https:// (the code and the session travel over it)"
    );
    let res = ark_os::http::client()
        .post(format!("{url}/session"))
        .header("Origin", parsed.origin().ascii_serialization())
        .json(&json!({ "code": code.trim(), "name": "ARK" }))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| {
            anyhow::anyhow!("{url} is not answering. Check the address and that ARK runs there.")
        })?;
    anyhow::ensure!(
        res.status().is_success(),
        "That code did not work. Make a new one there: Settings › Devices › Add a device."
    );
    let session = res
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|c| {
            let (_, v) = c.split(';').next()?.split_once('=')?;
            v.starts_with("arks_").then(|| v.to_string())
        })
        .ok_or_else(|| anyhow::anyhow!("{url} did not sign this computer in. Is ARK there?"))?;
    Ok((url, session))
}
