//! Other runtimes whose waiting items this one shows too (ADR 0043 step 4): a person's own
//! server beside this computer. Each link is followed here and its list kept in memory; nothing
//! is copied into this runtime's store, and each item is answered on its own runtime.
//!
//! ```text
//! app ── set([My machine: url, token]) ─► Links ── follow: B's `attention`, and on each of its
//!                                                   `attention` events, B's list again
//! window, /waiting ── everywhere() ──► this runtime's list + each link's (named, kept)
//! answer, clear, open ──────────────► that runtime: only these, never any other call
//! ```
//!
//! Who may set links: the app, in Rust (`ArkUi::link`, `Links::set`). A link's token stays in
//! this process: it is never in an answer, an event or a log. A client of this runtime reaches
//! a linked one only through the four calls below, as this runtime's owner.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch};

use crate::attention::Item;
use crate::remote::{Client, Download, Failure, ProtocolError};
use ark_sdk::prelude::ApprovalDecision;

/// A runtime elsewhere: what a person calls it, where it is, and the token this runtime uses
/// there.
#[derive(Clone)]
pub struct Link {
    pub name: String,
    pub url: String,
    token: String,
}

impl Link {
    pub fn new(name: impl Into<String>, url: impl Into<String>, token: impl Into<String>) -> Link {
        Link {
            name: name.into(),
            url: url.into(),
            token: token.into(),
        }
    }
}

impl std::fmt::Debug for Link {
    /// Never the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link")
            .field("name", &self.name)
            .field("url", &self.url)
            .finish()
    }
}

/// How a link is, as a client shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Not read yet.
    Starting,
    Ok,
    /// Not answering (down, asleep, the network).
    Down,
    /// It refused this runtime's token: pair again.
    Refused,
    /// It answers, but has no list to give (an older version).
    TooOld,
}

/// What an error from a link says about it, when it says the link is not well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trouble {
    /// It refused this runtime's token.
    Refused,
    /// It has no such method.
    TooOld,
    /// No answer.
    Down,
}

impl State {
    /// The word clients read for it (`ComputerSummary.state`): the same as its serde name.
    pub fn word(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Ok => "ok",
            State::Down => "down",
            State::Refused => "refused",
            State::TooOld => "too_old",
        }
    }
}

/// What happens to a link, as the follower or a call on it learns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    /// A read or a call got an answer: the link is there.
    Answered,
    /// A read or a stream failed in a way that says how the link is.
    Failed(Trouble),
    /// The event stream ended on its own, with nothing said about why.
    StreamEnded,
}

/// The one place that says how a link's state moves. Total: any event ends in a state, whatever
/// the link was before. Only [`Followed::apply`] writes the state with it.
fn transition(from: State, event: Event) -> State {
    match (from, event) {
        (_, Event::Answered) => State::Ok,
        (_, Event::Failed(Trouble::Refused)) => State::Refused,
        (_, Event::Failed(Trouble::TooOld)) => State::TooOld,
        (_, Event::Failed(Trouble::Down) | Event::StreamEnded) => State::Down,
    }
}

/// A link as a client sees it: its name, its state, and whether it had items when it last
/// answered (a link that had some and stopped answering says so).
#[derive(Clone, Debug, Serialize)]
pub struct Shown {
    pub name: String,
    pub state: State,
    pub had_items: bool,
    /// Whether this runtime advertises project-scoped Terminal routes (ADR 0060).
    pub project_terminal: bool,
    /// The kinds of resource it opens for this runtime (`file`, `terminal`, `browser`), as its
    /// `hello` says. Empty from an older version.
    pub opens: Vec<String>,
    /// It carries a port there to here (ADR 0164).
    pub ports: bool,
}

struct Followed {
    link: Link,
    client: Client,
    state: Mutex<State>,
    /// Its store id, from its `hello` (ADR 0052); `None` until read, or from an older version.
    runtime: Mutex<Option<String>>,
    project_terminal: Mutex<bool>,
    opens: Mutex<Vec<String>>,
    ports: Mutex<bool>,
    /// It applies a lowering of its agents' chats (ADR 0175), as its `hello` says.
    agent_change: Mutex<bool>,
    items: Mutex<Vec<Item>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Followed {
    /// The one writer of `state`: see [`transition`]. Whether the state changed; the caller tells
    /// the clients after the lock is dropped.
    fn apply(&self, event: Event) -> bool {
        let mut state = self.state.lock().unwrap();
        let to = transition(*state, event);
        std::mem::replace(&mut *state, to) != to
    }
}

/// Says that waits between tries are over: the person is back at the window, the network
/// changed, or this computer slept (ADR 0052, Wake).
#[derive(Default)]
struct Waker {
    woken: watch::Sender<u64>,
    last: Mutex<Option<Instant>>,
}

/// Wakes closer together than this are one.
const WAKE_APART: Duration = Duration::from_secs(3);

impl Waker {
    fn wake(&self) -> bool {
        let mut last = self.last.lock().unwrap();
        if last.is_some_and(|at| at.elapsed() < WAKE_APART) {
            return false;
        }
        *last = Some(Instant::now());
        self.woken.send_modify(|n| *n += 1);
        true
    }
}

/// The wall clock beside the monotonic one, which stands still while the computer sleeps.
struct Clock(SystemTime, Instant);

impl Clock {
    fn now() -> Clock {
        Clock(SystemTime::now(), Instant::now())
    }

    /// Whether the computer slept since the last look.
    fn slept(&mut self) -> bool {
        let before = std::mem::replace(self, Clock::now());
        let wall = self.0.duration_since(before.0).unwrap_or_default();
        jumped(wall, self.1.duration_since(before.1))
    }
}

fn jumped(wall: Duration, awake: Duration) -> bool {
    wall > awake + Duration::from_secs(20)
}

/// The links of one app, shared by its conversations.
pub struct Links {
    followed: Mutex<HashMap<String, Arc<Followed>>>,
    changed: broadcast::Sender<()>,
    /// A linked runtime's chats changed: `(link name, {kind: "sessions", session})`.
    news: broadcast::Sender<(String, Value)>,
    waker: Arc<Waker>,
}

impl Default for Links {
    fn default() -> Self {
        Links {
            followed: Mutex::new(HashMap::new()),
            changed: broadcast::channel(16).0,
            news: broadcast::channel(256).0,
            waker: Default::default(),
        }
    }
}

impl Drop for Links {
    /// The followers end with the app.
    fn drop(&mut self) {
        for f in self.followed.lock().unwrap().values() {
            if let Some(t) = f.task.lock().unwrap().take() {
                t.abort();
            }
        }
    }
}

/// The calls a runtime makes on a computer that joined it about that joining (ADR 0138):
/// signing itself out there when the person removes the computer.
pub const HUB_CALLS: &[&str] = &[
    "hub_leave",
    "hub_agents",
    // What the person tells every agent (ADR 0171).
    "instructions_share",
    "hub_reached_done",
    // What the computer lends (ADR 0149).
    "lend_offers",
];

/// Where a joined computer answers a lent model call (ADR 0149).
pub const LEND_PATH: &str = "/lend/v1/complete";

/// Whether `path` is one of the reads a runtime makes on a joined computer's `client/v1` for
/// a client of its own (ADR 0139): an agent's conversations, one chat, what it changed, or a result of one chat.
/// Nothing else.
pub fn client_read_allowed(path: &str) -> bool {
    let seg = |s: &str| {
        !s.is_empty()
            && s.len() <= 200
            && !s.starts_with('.')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    };
    if let Some(rest) = path.strip_prefix("/client/v1/chats/") {
        return match rest.split_once("/results/") {
            Some((chat, result)) => seg(chat) && seg(result),
            None => seg(rest.strip_suffix("/changes").unwrap_or(rest)),
        };
    }
    if let Some(rest) = path.strip_prefix("/client/v1/agents/") {
        let parts: Vec<&str> = rest.split('/').collect();
        return parts.len() == 3 && seg(parts[0]) && seg(parts[1]) && parts[2] == "conversations";
    }
    false
}

/// How long a link's stream may be silent (it pings every 15 s) before it counts as gone.
const IDLE: Duration = Duration::from_secs(40);
/// How often a silent stream's loop looks at the clock.
const TICK: Duration = Duration::from_secs(5);
/// How long the first read after a wake may take.
const WOKEN_CALL: Duration = Duration::from_secs(3);
/// How long one call to a link may take.
const CALL: Duration = Duration::from_secs(8);
/// How long a result file may take to come from a link.
const RESULT_CALL: Duration = Duration::from_secs(60);
/// The longest result file a client opens, here and through a runtime that holds it.
pub const CLIENT_RESULT_BYTES: u64 = 50 * 1024 * 1024;
/// How long one call on a project's copy may take (a folder read, a part over a slow link).
const COPY: Duration = Duration::from_secs(180);
/// First dictation may download its model before transcribing up to eight minutes of audio.
const DICTATION: Duration = Duration::from_secs(15 * 60);

impl Links {
    /// From now on, these links (replacing the ones before). Each is followed in the
    /// background; call within a tokio runtime.
    pub fn set(self: &Arc<Self>, links: Vec<Link>) {
        // A link without a token could only be refused.
        let links: Vec<Link> = links.into_iter().filter(|l| !l.token.is_empty()).collect();
        let mut followed = self.followed.lock().unwrap();
        // Gone or changed: stop following.
        followed.retain(|name, f| {
            let keep = links
                .iter()
                .any(|l| l.name == *name && l.url == f.link.url && l.token == f.link.token);
            if !keep {
                if let Some(t) = f.task.lock().unwrap().take() {
                    t.abort();
                }
            }
            keep
        });
        for l in links {
            if followed.contains_key(&l.name) {
                continue;
            }
            let f = Arc::new(Followed {
                client: Client::new(&l.url, &l.token),
                link: l.clone(),
                state: Mutex::new(State::Starting),
                runtime: Mutex::new(None),
                project_terminal: Mutex::new(false),
                opens: Mutex::new(Vec::new()),
                ports: Mutex::new(false),
                agent_change: Mutex::new(false),
                items: Mutex::new(Vec::new()),
                task: Mutex::new(None),
            });
            let task = tokio::spawn(follow(
                f.clone(),
                self.changed.clone(),
                self.news.clone(),
                self.waker.clone(),
            ));
            *f.task.lock().unwrap() = Some(task);
            followed.insert(l.name.clone(), f);
        }
        let _ = self.changed.send(());
    }

    /// Add or replace one link (a computer just set up), keeping the others.
    pub fn add(self: &Arc<Self>, link: Link) {
        let mut all: Vec<Link> = self
            .followed
            .lock()
            .unwrap()
            .values()
            .filter(|f| f.link.name != link.name)
            .map(|f| f.link.clone())
            .collect();
        all.push(link);
        self.set(all);
    }

    /// Stop following the link `name` (a computer removed).
    pub fn remove(self: &Arc<Self>, name: &str) {
        let all: Vec<Link> = self
            .followed
            .lock()
            .unwrap()
            .values()
            .filter(|f| f.link.name != name)
            .map(|f| f.link.clone())
            .collect();
        self.set(all);
    }

    /// A linked runtime's chat changed (its own `sessions` events, not ones it relays): the
    /// link's name and `{kind: "sessions", session}` with the chat's id there.
    pub fn subscribe_news(&self) -> broadcast::Receiver<(String, Value)> {
        self.news.subscribe()
    }

    /// Try every link again now and see that the streams still answer. `false` when that was
    /// just asked. Nothing runs between wakes.
    pub fn wake(&self) -> bool {
        self.waker.wake()
    }

    /// Changes on each wake, for whoever else waits on a computer.
    pub fn waking(&self) -> watch::Receiver<u64> {
        self.waker.woken.subscribe()
    }

    /// Something changed on a link (its list, its state).
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn is_empty(&self) -> bool {
        self.followed.lock().unwrap().is_empty()
    }

    /// Every link's items as last read, named: their `runtime` is the link's name, their place
    /// starts with it. Never waits on the network.
    pub fn items(&self) -> Vec<Item> {
        let mut items = self.done();
        items.retain(Item::is_unread);
        for item in &mut items {
            item.done = None;
        }
        items
    }

    /// [`items`](Self::items) and what was read or done there. A runtime from before ADR 0183
    /// sends only what is unread.
    pub fn done(&self) -> Vec<Item> {
        let followed = self.followed.lock().unwrap();
        let mut names: Vec<&String> = followed.keys().collect();
        names.sort();
        names
            .into_iter()
            .flat_map(|n| followed[n].items.lock().unwrap().clone())
            .collect()
    }

    /// Every link's state.
    pub fn shown(&self) -> Vec<Shown> {
        let followed = self.followed.lock().unwrap();
        let mut out: Vec<Shown> = followed
            .values()
            .map(|f| Shown {
                name: f.link.name.clone(),
                state: *f.state.lock().unwrap(),
                had_items: f.items.lock().unwrap().iter().any(Item::is_unread),
                project_terminal: *f.project_terminal.lock().unwrap(),
                opens: f.opens.lock().unwrap().clone(),
                ports: *f.ports.lock().unwrap(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Whether the linked runtime `name` carries ports (its `hello` said so).
    pub fn ports(&self, name: &str) -> bool {
        self.get(name).is_ok_and(|f| *f.ports.lock().unwrap())
    }

    /// Whether the linked runtime `name` applies a lowering of its agents' chats (its `hello`
    /// said so, at the last read).
    pub fn agent_change(&self, name: &str) -> bool {
        self.get(name)
            .is_ok_and(|f| *f.agent_change.lock().unwrap())
    }

    /// Read the `hello` of the linked runtime `name` again, and keep of it only whether it
    /// applies a lowering of its agents' chats: a computer updated while linked says so without
    /// the link starting over.
    pub async fn rehello(&self, name: &str) -> anyhow::Result<Value> {
        let f = self.get(name)?;
        let v = tokio::time::timeout(CALL, f.client.hello())
            .await
            .map_err(|_| TimedOut)??;
        *f.agent_change.lock().unwrap() = v["agent_change"] == true;
        Ok(v)
    }

    /// The client of the link `name`, for its port route. The token stays inside it.
    pub fn port_client(&self, name: &str) -> Option<Client> {
        self.get(name).ok().map(|f| f.client.clone())
    }

    fn get(&self, runtime: &str) -> anyhow::Result<Arc<Followed>> {
        self.followed
            .lock()
            .unwrap()
            .get(runtime)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("{runtime} is not linked here"))
    }

    /// Answer a question waiting on `runtime` (its kept question `id`).
    /// What it answers there: `installing` and `watch` when the yes started an install.
    pub async fn answer(
        &self,
        runtime: &str,
        id: &str,
        d: ApprovalDecision,
    ) -> anyhow::Result<Value> {
        let f = self.get(runtime)?;
        call(&f, "approve", json!({ "id": id, "decision": d })).await
    }

    /// How an install a yes started on `runtime` ended (`install_outcome` there).
    pub async fn install_outcome(&self, runtime: &str, watch: &Value) -> anyhow::Result<Value> {
        let f = self.get(runtime)?;
        call(&f, "install_outcome", json!({ "watch": watch })).await
    }

    /// Clear a result or a failure on `runtime`.
    pub async fn clear(&self, runtime: &str, id: &str) -> anyhow::Result<()> {
        let f = self.get(runtime)?;
        call(&f, "attention_clear", json!({ "id": id })).await?;
        Ok(())
    }

    /// Put back what was cleared on `runtime`.
    pub async fn restore(&self, runtime: &str, id: &str) -> anyhow::Result<()> {
        let f = self.get(runtime)?;
        call(&f, "attention_restore", json!({ "id": id })).await?;
        Ok(())
    }

    /// Open an item on `runtime`: it is read there when it is a result or a failure, and its
    /// text comes back (`attention_open` there).
    pub async fn open(&self, runtime: &str, id: &str) -> anyhow::Result<Value> {
        let f = self.get(runtime)?;
        call(&f, "attention_open", json!({ "id": id })).await
    }

    /// Whether `runtime` is linked here, and how it is.
    pub fn state(&self, runtime: &str) -> Option<State> {
        let f = self.get(runtime).ok()?;
        let s = *f.state.lock().unwrap();
        Some(s)
    }

    /// The store id of the linked runtime `name`, once it answered.
    pub fn runtime_id(&self, name: &str) -> Option<String> {
        self.get(name).ok()?.runtime.lock().unwrap().clone()
    }

    /// The name of the link whose runtime has store id `id`.
    pub fn name_of(&self, id: &str) -> Option<String> {
        self.followed
            .lock()
            .unwrap()
            .values()
            .find(|f| f.runtime.lock().unwrap().as_deref() == Some(id))
            .map(|f| f.link.name.clone())
    }

    /// One call on a chat `runtime` holds for this one (ADR 0052): only the calls of
    /// [`CHAT_CALLS`](crate::held::CHAT_CALLS), which name their chat and never move that
    /// runtime's own window.
    pub async fn chat(&self, runtime: &str, method: &str, params: Value) -> anyhow::Result<Value> {
        anyhow::ensure!(
            crate::held::CHAT_CALLS.contains(&method),
            "`{method}` does not cross to another computer"
        );
        let f = self.get(runtime)?;
        // A copy reads or writes a folder there: it may take longer than a call.
        let limit = match method {
            "dictation_preview" | "dictation_finish" => DICTATION,
            name if name.starts_with("copy_") => COPY,
            _ => CALL,
        };
        let v = call_within(&f, method, params, limit).await?;
        // A call that answered: it is there, whatever the follower last saw.
        if f.apply(Event::Answered) {
            let _ = self.changed.send(());
        }
        Ok(v)
    }

    /// One call on a computer that joined this runtime (ADR 0138), about that joining
    /// itself: only the calls of [`HUB_CALLS`].
    pub async fn hub(&self, runtime: &str, method: &str, params: Value) -> anyhow::Result<Value> {
        anyhow::ensure!(
            HUB_CALLS.contains(&method),
            "`{method}` does not cross to another computer"
        );
        let f = self.get(runtime)?;
        call(&f, method, params).await
    }

    /// One lent model call on a computer that joined this runtime (ADR 0149): the events it
    /// answers as they come (`{"text"}`, then `{"done"}` or `{"error"}`, `{"alive"}` for its
    /// pings). Dropping the receiver ends the call there. Errors are in words, without its
    /// address or token.
    pub async fn lend(
        &self,
        runtime: &str,
        call: &ark_sdk::prelude::ark_model::lent::Call,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<Value>> {
        let f = self.get(runtime)?;
        let body = serde_json::to_value(call)?;
        match tokio::time::timeout(CALL, f.client.post_events(LEND_PATH, &body)).await {
            Ok(Ok(rx)) => Ok(rx),
            Ok(Err(e)) => Err(anyhow::anyhow!(plain(&e, &f.link))),
            Err(_) => anyhow::bail!("{runtime} is not answering"),
        }
    }

    /// One read of a joined computer's `client/v1` for a client of this runtime: only the
    /// paths [`client_read_allowed`] lets through. Errors in words, without its address or
    /// token.
    pub async fn client_read(&self, runtime: &str, path: &str) -> anyhow::Result<Value> {
        anyhow::ensure!(
            client_read_allowed(path),
            "`{path}` is not read from another computer"
        );
        let f = self.get(runtime)?;
        match tokio::time::timeout(CALL, f.client.client_read(path)).await {
            Ok(Ok(v)) => Ok(v),
            // Its own "not here" keeps its code, for a caller that answers with it.
            Ok(Err(e))
                if e.downcast_ref::<ProtocolError>()
                    .is_some_and(|said| !said.is_transport() && said.status == 404) =>
            {
                Err(e)
            }
            Ok(Err(e)) => Err(anyhow::anyhow!(plain(&e, &f.link))),
            Err(_) => anyhow::bail!("{runtime} is not answering"),
        }
    }

    /// One result file of a joined computer's `client/v1` for a client of this runtime: only
    /// the paths [`client_read_allowed`] lets through, at most [`CLIENT_RESULT_BYTES`] long.
    pub async fn client_read_bytes(&self, runtime: &str, path: &str) -> anyhow::Result<Download> {
        anyhow::ensure!(
            client_read_allowed(path),
            "`{path}` is not read from another computer"
        );
        let f = self.get(runtime)?;
        match tokio::time::timeout(
            RESULT_CALL,
            f.client.client_read_bytes(path, CLIENT_RESULT_BYTES),
        )
        .await
        {
            Ok(Ok(file)) => Ok(file),
            Ok(Err(e)) => Err(anyhow::anyhow!(plain(&e, &f.link))),
            Err(_) => anyhow::bail!("{runtime} is not answering"),
        }
    }

    /// Every event `runtime` sends from now on (with `{"kind": "alive"}` for its pings), for
    /// the chats it holds for this one. Errors are in words, without its address or token.
    pub async fn chat_events(
        &self,
        runtime: &str,
    ) -> anyhow::Result<tokio::sync::mpsc::UnboundedReceiver<Value>> {
        let f = self.get(runtime)?;
        match tokio::time::timeout(CALL, f.client.events_alive()).await {
            Ok(Ok(rx)) => Ok(rx),
            Ok(Err(e)) => Err(anyhow::anyhow!(plain(&e, &f.link))),
            Err(_) => anyhow::bail!("{runtime} is not answering"),
        }
    }

    /// The words for an error that came from reaching `runtime`, without its address or token.
    pub fn words(&self, runtime: &str, e: &anyhow::Error) -> String {
        match self.get(runtime) {
            Ok(f) => plain(e, &f.link),
            Err(_) => format!("{runtime} is not linked here"),
        }
    }

    /// Where `runtime` is and the token for it, for a window to show its page. Rust only.
    pub fn page(&self, runtime: &str) -> Option<(String, String)> {
        let f = self.get(runtime).ok()?;
        Some((f.link.url.clone(), f.link.token.clone()))
    }
}

async fn call(f: &Followed, method: &str, params: Value) -> anyhow::Result<Value> {
    call_within(f, method, params, CALL).await
}

async fn call_within(
    f: &Followed,
    method: &str,
    params: Value,
    limit: Duration,
) -> anyhow::Result<Value> {
    let name = &f.link.name;
    match tokio::time::timeout(limit, f.client.call(method, params)).await {
        Ok(Ok(v)) => Ok(v),
        // In words, without the address or the token.
        Ok(Err(e)) => match classify(&e) {
            None => Err(anyhow::anyhow!(
                "{name}: {}",
                strip(&format!("{e:#}"), &f.link)
            )),
            Some(_) => Err(anyhow::anyhow!(plain(&e, &f.link))),
        },
        Err(_) => anyhow::bail!("{name} is not answering"),
    }
}

/// An error's words without the link's address or token.
fn strip(s: &str, l: &Link) -> String {
    s.replace(&l.token, "…")
        .replace(&l.url, &l.name)
        .replace(l.url.trim_end_matches('/'), &l.name)
}

/// The words for an error from `runtime`, without its address or token.
pub fn plain(e: &anyhow::Error, l: &Link) -> String {
    match classify(e) {
        Some(Trouble::Refused) => format!("{} signed this computer out: pair again", l.name),
        Some(Trouble::TooOld) => {
            format!("{} runs an older version that cannot do this", l.name)
        }
        Some(Trouble::Down) => format!("{} is not answering", l.name),
        None => strip(&format!("{e:#}"), l),
    }
}

/// What a failed read says about a link: an answer it should not give counts as not
/// answering.
fn trouble(e: &anyhow::Error) -> Trouble {
    classify(e).unwrap_or(Trouble::Down)
}

/// A read that took longer than it may.
#[derive(Debug)]
struct TimedOut;

impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("timed out")
    }
}

impl std::error::Error for TimedOut {}

/// What an error from a link says about it, from the kind of error the client or this module
/// made. Anything else is an answer (the runtime is there and said no): `None`. A kind is found
/// through any context an error was given on its way here.
fn classify(e: &anyhow::Error) -> Option<Trouble> {
    if let Some(failure) = e.downcast_ref::<Failure>() {
        return match failure {
            Failure::TokenRefused { .. } => Some(Trouble::Refused),
            Failure::UnknownMethod(_) => Some(Trouble::TooOld),
            Failure::Unreachable { .. } | Failure::Status { .. } | Failure::StreamClosed { .. } => {
                Some(Trouble::Down)
            }
            Failure::FromInside(_) => None,
            _ => Some(Trouble::Down),
        };
    }
    let transport = e
        .downcast_ref::<ProtocolError>()
        .is_some_and(ProtocolError::is_transport);
    (transport || e.is::<TimedOut>()).then_some(Trouble::Down)
}

/// Keep `f`'s list: read it, then read it again on each of its `attention` events; when the
/// stream goes, back off and start over.
async fn follow(
    f: Arc<Followed>,
    changed: broadcast::Sender<()>,
    news: broadcast::Sender<(String, Value)>,
    waker: Arc<Waker>,
) {
    let set = |event: Event| {
        if f.apply(event) {
            let _ = changed.send(());
        }
    };
    // Tell clients only when the list differs: two runtimes that link each other would
    // otherwise read each other for ever.
    let (f_ref, changed_ref) = (&f, &changed);
    let read = |limit| async move {
        let (f, changed) = (f_ref, changed_ref);
        let v = tokio::time::timeout(limit, f.client.call("attention", json!({ "done": true })))
            .await
            .map_err(|_| TimedOut)??;
        // One by one: an item a newer runtime words differently is left out, not the list.
        let items: Vec<Item> = v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| serde_json::from_value::<Item>(v.clone()).ok())
            .map(|mut it| {
                it.runtime = Some(f.link.name.clone());
                it.place = format!("{} · {}", f.link.name, it.place);
                it
            })
            .collect();
        let differs = {
            let mut kept = f.items.lock().unwrap();
            let differs = serde_json::to_value(&*kept).ok() != serde_json::to_value(&items).ok();
            *kept = items;
            differs
        };
        if differs {
            let _ = changed.send(());
        }
        anyhow::Ok(())
    };
    let mut tries = 0;
    let mut woken = waker.woken.subscribe();
    // Whether a wake started this try.
    let mut now = false;
    loop {
        let limit = if std::mem::take(&mut now) {
            WOKEN_CALL
        } else {
            CALL
        };
        if let Err(e) = read(limit).await {
            set(Event::Failed(trouble(&e)));
            now = nap(&mut tries, &mut woken).await;
            continue;
        }
        if f.runtime.lock().unwrap().is_none() {
            if let Ok(Ok(v)) = tokio::time::timeout(CALL, f.client.hello()).await {
                if let Some(id) = v["runtime"].as_str() {
                    *f.runtime.lock().unwrap() = Some(id.to_string());
                }
                *f.project_terminal.lock().unwrap() = v["project_terminal"] == true;
                *f.ports.lock().unwrap() = v["ports"] == true;
                *f.agent_change.lock().unwrap() = v["agent_change"] == true;
                *f.opens.lock().unwrap() = v["opens"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| o.as_str().map(str::to_string))
                    .collect();
            }
        }
        set(Event::Answered);
        let mut rx = match f.client.events_alive().await {
            Ok(rx) => rx,
            Err(e) => {
                set(Event::Failed(trouble(&e)));
                now = nap(&mut tries, &mut woken).await;
                continue;
            }
        };
        let mut heard = false;
        let mut due = tokio::time::Instant::now() + IDLE;
        let mut clock = Clock::now();
        let ended = loop {
            let next = tokio::select! {
                next = rx.recv() => next,
                _ = tokio::time::sleep_until(due) => break None,
                _ = tokio::time::sleep(TICK) => {
                    if clock.slept() {
                        waker.wake();
                    }
                    continue;
                }
                // A stream from before the wake may be dead without saying so: a new one.
                Ok(()) = woken.changed() => {
                    now = true;
                    break None;
                }
            };
            due = tokio::time::Instant::now() + IDLE;
            match next {
                // What a linked runtime emits because of its own links is not news here.
                Some(ev) if ev["kind"] == "attention" && ev["linked"] != true => {
                    heard = true;
                    if let Err(e) = read(CALL).await {
                        break Some(e);
                    }
                }
                Some(ev) if ev["kind"] == "sessions" && ev["linked"] != true => {
                    heard = true;
                    let _ = news.send((
                        f.link.name.clone(),
                        json!({ "kind": "sessions", "session": ev["session"] }),
                    ));
                }
                Some(_) => heard = true,
                // The stream ended: start over.
                None => break None,
            }
        };
        if now {
            tries = 0;
            continue;
        }
        set(match &ended {
            Some(e) => Event::Failed(trouble(e)),
            None => Event::StreamEnded,
        });
        // A stream that ended before a word is no better than no stream: back off.
        if heard {
            tries = 0;
        } else {
            now = nap(&mut tries, &mut woken).await;
        }
    }
}

/// How long to wait after `tries` failed tries: a computer that restarts or changes network is
/// back within a minute and is seen within two seconds; one that stays away is asked less.
fn wait_after(tries: u32) -> Duration {
    Duration::from_secs(match tries {
        0 => 1,
        1..=30 => 2,
        31 => 4,
        32 => 8,
        _ => 15,
    })
}

/// Wait before the next try, longer each time. A wake ends the wait and starts over: `true`.
async fn nap(tries: &mut u32, woken: &mut watch::Receiver<u64>) -> bool {
    let wait = wait_after(*tries);
    *tries = tries.saturating_add(1);
    tokio::select! {
        _ = tokio::time::sleep(wait) => false,
        Ok(()) = woken.changed() => {
            *tries = 0;
            true
        }
    }
}

#[cfg(test)]
mod wake {
    use super::{jumped, wait_after, Waker};
    use std::time::Duration;

    #[test]
    fn a_computer_that_comes_back_within_a_minute_is_asked_every_two_seconds() {
        let minute: Vec<_> = (0..30).map(wait_after).collect();
        assert!(minute.iter().all(|w| *w <= Duration::from_secs(2)));
        assert!(minute.iter().sum::<Duration>() >= Duration::from_secs(59));
        assert_eq!(wait_after(u32::MAX), Duration::from_secs(15));
    }

    #[test]
    fn a_clock_that_ran_ahead_of_the_awake_one_is_a_sleep() {
        let s = Duration::from_secs;
        assert!(!jumped(s(5), s(5)));
        assert!(!jumped(s(20), s(5)));
        assert!(jumped(s(600), s(5)));
    }

    #[test]
    fn wakes_close_together_are_one() {
        let waker = Waker::default();
        assert!(waker.wake());
        assert!(!waker.wake());
        assert_eq!(*waker.woken.borrow(), 1);
    }
}

#[cfg(test)]
mod hub_reads {
    use super::client_read_allowed;

    #[tokio::test]
    async fn a_joined_computer_gets_only_the_hub_calls() {
        let links = std::sync::Arc::new(super::Links::default());
        for method in ["rpc", "chat_send", "terminal_open", "computers", "agents"] {
            let refused = links.hub("laptop", method, serde_json::json!({})).await;
            let words = refused.unwrap_err().to_string();
            assert!(words.contains("does not cross"), "{method}: {words}");
        }
        let unknown = links.client_read("laptop", "/client/v1/session").await;
        assert!(unknown.unwrap_err().to_string().contains("is not read"));
    }

    #[test]
    fn a_runtime_reads_a_result_of_one_chat_and_nothing_beside_it() {
        for ok in [
            "/client/v1/chats/agent:p1:scout/results/9f2c-ab",
            "/client/v1/chats/0b6c-11ee/results/e3b0c4",
        ] {
            assert!(client_read_allowed(ok), "{ok}");
        }
        for refused in [
            "/client/v1/chats/a/results/",
            "/client/v1/chats//results/b",
            "/client/v1/chats/../results/b",
            "/client/v1/chats/a/results/..",
            "/client/v1/chats/a/results/../../session",
            "/client/v1/chats/a/results/b/c",
            "/client/v1/chats/a/results/b?x=1",
            "/client/v1/chats/a/results/b/results/c",
            "/client/v1/chats/a/result/b",
        ] {
            assert!(!client_read_allowed(refused), "{refused}");
        }
    }

    #[test]
    fn a_runtime_reads_only_an_agents_conversations_and_one_chat_of_a_computer() {
        for ok in [
            "/client/v1/chats/agent:p1:scout",
            "/client/v1/chats/0b6c-11ee",
            "/client/v1/agents/p1/scout/conversations",
        ] {
            assert!(client_read_allowed(ok), "{ok}");
        }
        for refused in [
            "/rpc",
            "/events",
            "/session",
            "/client/v1/session",
            "/client/v1/agents",
            "/client/v1/home",
            "/client/v1/tasks",
            "/client/v1/done",
            "/client/v1/notes",
            "/client/v1/notes/b-1",
            "/client/v1/notes/b-1/changes",
            "/client/v1/chats/../changes",
            "/client/v1/chats/a/b/changes",
            "/client/v1/events",
            "/client/v1/mutations",
            "/client/v1/terminals/open",
            "/client/v1/chats/../session",
            "/client/v1/chats/a/b",
            "/client/v1/chats/",
            "/client/v1/agents/p1/scout/conversations/x",
            "/client/v1/agents/p1/../conversations",
            "/client/v1/chats/a?x=1",
        ] {
            assert!(!client_read_allowed(refused), "{refused}");
        }
    }
}

#[cfg(test)]
mod classified {
    use super::{classify, plain, transition, trouble, Event, Link, State, TimedOut, Trouble};
    use crate::remote::Client;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A runtime on loopback that answers its first connection with `raw` and closes it.
    async fn answering(raw: String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut chunk = [0u8; 4096];
            let _ = s.read(&mut chunk).await;
            let _ = s.write_all(raw.as_bytes()).await;
        });
        url
    }

    fn http(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    async fn failed(url: &str) -> anyhow::Error {
        Client::new(url, "secret")
            .call("attention", json!({}))
            .await
            .unwrap_err()
    }

    fn link(url: &str) -> Link {
        Link::new("macbook", url, "secret")
    }

    #[tokio::test]
    async fn a_closed_port_is_down() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let e = failed(&url).await;
        assert_eq!(classify(&e), Some(Trouble::Down));
        assert_eq!(plain(&e, &link(&url)), "macbook is not answering");
    }

    #[tokio::test]
    async fn a_401_on_the_runtime_is_refused() {
        let url = answering(http("401 Unauthorized", "token")).await;
        let e = failed(&url).await;
        assert_eq!(classify(&e), Some(Trouble::Refused));
        assert_eq!(
            plain(&e, &link(&url)),
            "macbook signed this computer out: pair again"
        );
    }

    #[tokio::test]
    async fn a_401_on_the_client_surface_is_down_as_it_always_was() {
        let url = answering(http("401 Unauthorized", "token")).await;
        let e = Client::new(&url, "secret")
            .client_hello()
            .await
            .unwrap_err();
        assert_eq!(classify(&e), Some(Trouble::Down));
    }

    #[tokio::test]
    async fn a_503_is_down() {
        let url = answering(http("503 Service Unavailable", "no")).await;
        let e = failed(&url).await;
        assert_eq!(classify(&e), Some(Trouble::Down));
        assert_eq!(plain(&e, &link(&url)), "macbook is not answering");
    }

    #[tokio::test]
    async fn a_stream_that_closes_before_it_begins_is_down() {
        let url = answering(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                .into(),
        )
        .await;
        let e = Client::new(&url, "secret")
            .events_alive()
            .await
            .unwrap_err();
        assert_eq!(classify(&e), Some(Trouble::Down));
    }

    #[tokio::test]
    async fn a_method_the_runtime_lacks_is_too_old() {
        let body = json!({ "ok": false, "error": "unknown method `attention`" }).to_string();
        let url = answering(http("200 OK", &body)).await;
        let e = failed(&url).await;
        assert_eq!(classify(&e), Some(Trouble::TooOld));
        assert_eq!(
            plain(&e, &link(&url)),
            "macbook runs an older version that cannot do this"
        );
    }

    #[tokio::test]
    async fn an_answer_that_says_no_is_not_trouble() {
        let body = json!({ "ok": false, "error": "that is no longer waiting" }).to_string();
        let url = answering(http("200 OK", &body)).await;
        let e = failed(&url).await;
        assert_eq!(classify(&e), None);
        assert_eq!(plain(&e, &link(&url)), "that is no longer waiting");

        let body =
            json!({ "ok": false, "error": "ARK started this program, so it cannot drive ARK" })
                .to_string();
        let url = answering(http("200 OK", &body)).await;
        assert_eq!(classify(&failed(&url).await), None);
    }

    #[test]
    fn a_read_that_took_too_long_is_down() {
        let e = anyhow::Error::from(TimedOut);
        assert_eq!(classify(&e), Some(Trouble::Down));
        assert_eq!(e.to_string(), "timed out");
    }

    #[test]
    fn an_error_made_of_the_same_words_is_not_trouble() {
        for words in [
            "timed out",
            "cannot reach the ARK runtime at http://x: refused",
            "the ARK runtime at http://x refused the access token",
            "unknown method `x`",
        ] {
            assert_eq!(classify(&anyhow::anyhow!(words)), None, "{words}");
        }
    }

    /// A far runtime that read another one relays that client's words in its own error. The
    /// person sees the same words and row state as before the errors were typed.
    #[tokio::test]
    async fn words_a_runtime_relays_are_read_as_what_they_say() {
        for (said, trouble_is, row, shown) in [
            (
                "the ARK runtime at http://far:1 answered HTTP 503",
                Trouble::Down,
                State::Down,
                "macbook is not answering",
            ),
            (
                "the ARK runtime at http://far:1 answered HTTP 404",
                Trouble::Down,
                State::Down,
                "macbook is not answering",
            ),
            (
                "the ARK runtime at http://far:1 refused the access token",
                Trouble::Refused,
                State::Refused,
                "macbook signed this computer out: pair again",
            ),
            (
                "the ARK runtime at http://far:1 closed the event stream",
                Trouble::Down,
                State::Down,
                "macbook is not answering",
            ),
            (
                "cannot reach the ARK runtime at http://far:1: connection refused",
                Trouble::Down,
                State::Down,
                "macbook is not answering",
            ),
        ] {
            let body = json!({ "ok": false, "error": said }).to_string();
            let url = answering(http("200 OK", &body)).await;
            let e = failed(&url).await;
            assert_eq!(classify(&e), Some(trouble_is), "{said}");
            assert_eq!(
                transition(State::Ok, Event::Failed(trouble(&e))),
                row,
                "{said}"
            );
            assert_eq!(plain(&e, &link(&url)), shown, "{said}");
        }
    }

    #[tokio::test]
    async fn a_failure_is_found_through_the_context_it_was_given() {
        let url = answering(http("401 Unauthorized", "token")).await;
        let e = failed(&url).await.context("opening the page");
        assert_eq!(classify(&e), Some(Trouble::Refused));
    }
}

#[cfg(test)]
mod state_moves {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const STATES: [State; 5] = [
        State::Starting,
        State::Ok,
        State::Down,
        State::Refused,
        State::TooOld,
    ];

    #[test]
    fn every_event_ends_in_its_state_from_every_state() {
        let rows = [
            (Event::Answered, State::Ok),
            (Event::Failed(Trouble::Refused), State::Refused),
            (Event::Failed(Trouble::TooOld), State::TooOld),
            (Event::Failed(Trouble::Down), State::Down),
            (Event::StreamEnded, State::Down),
        ];
        for from in STATES {
            for (event, to) in rows {
                assert_eq!(transition(from, event), to, "{from:?} + {event:?}");
            }
        }
    }

    #[test]
    fn the_words_clients_read_are_frozen() {
        for (state, word) in STATES
            .into_iter()
            .zip(["starting", "ok", "down", "refused", "too_old"])
        {
            assert_eq!(state.word(), word);
            assert_eq!(serde_json::to_value(state).unwrap(), json!(word));
        }
    }

    fn followed() -> Followed {
        Followed {
            link: Link::new("macbook", "http://127.0.0.1:9", "secret"),
            client: Client::new("http://127.0.0.1:9", "secret"),
            state: Mutex::new(State::Starting),
            runtime: Mutex::new(None),
            project_terminal: Mutex::new(false),
            opens: Mutex::new(Vec::new()),
            ports: Mutex::new(false),
            agent_change: Mutex::new(false),
            items: Mutex::new(Vec::new()),
            task: Mutex::new(None),
        }
    }

    #[test]
    fn apply_says_whether_the_state_changed() {
        let f = followed();
        assert!(f.apply(Event::Answered));
        assert!(!f.apply(Event::Answered), "the same state is no change");
        assert!(f.apply(Event::Failed(Trouble::Down)));
        assert!(!f.apply(Event::StreamEnded), "down and down");
        assert!(f.apply(Event::Failed(Trouble::Refused)));
        assert_eq!(*f.state.lock().unwrap(), State::Refused);
    }

    enum Reply {
        Rpc(&'static str),
        Status(&'static str),
        /// The stream's first comment, then held open, or closed.
        Stream {
            hold: bool,
        },
    }

    /// A runtime on loopback: every connection is read as one request and answered by `reply`
    /// from its text. Counts the requests it got.
    async fn runtime(
        reply: impl Fn(&str) -> Reply + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (reply, asked) = (Arc::new(reply), Arc::new(AtomicUsize::new(0)));
        let counted = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (reply, counted) = (reply.clone(), counted.clone());
                tokio::spawn(async move {
                    let mut text = String::new();
                    let mut chunk = [0u8; 4096];
                    while !text.contains("\r\n\r\n") || !body_read(&text) {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => text.push_str(&String::from_utf8_lossy(&chunk[..n])),
                        }
                    }
                    counted.fetch_add(1, Ordering::SeqCst);
                    let answer = match reply(&text) {
                        Reply::Rpc(body) => json_answer("200 OK", body),
                        Reply::Status(line) => json_answer(line, "no"),
                        Reply::Stream { hold } => {
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n: ready\n\n";
                            let _ = s.write_all(head.as_bytes()).await;
                            if hold {
                                std::future::pending::<()>().await;
                            }
                            return;
                        }
                    };
                    let _ = s.write_all(answer.as_bytes()).await;
                });
            }
        });
        (url, asked)
    }

    fn body_read(text: &str) -> bool {
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|n| n.trim().parse::<usize>().unwrap_or(0))
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn json_answer(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn attention(text: &str) -> bool {
        text.contains(r#""method":"attention""#)
    }

    const OK: &str = r#"{"ok":true,"result":[]}"#;

    fn linked(url: &str) -> Arc<Links> {
        let links = Arc::new(Links::default());
        links.set(vec![Link::new("macbook", url, "secret")]);
        links
    }

    async fn becomes(links: &Links, want: State) -> bool {
        for _ in 0..500 {
            if links.state("macbook") == Some(want) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[tokio::test]
    async fn a_read_that_cannot_connect_is_down() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let links = linked(&url);
        assert!(becomes(&links, State::Down).await);
    }

    #[tokio::test]
    async fn a_read_that_is_refused_is_refused() {
        let (url, _) = runtime(|_| Reply::Status("401 Unauthorized")).await;
        let links = linked(&url);
        assert!(becomes(&links, State::Refused).await);
    }

    #[tokio::test]
    async fn a_runtime_without_the_list_is_too_old() {
        let (url, _) =
            runtime(|_| Reply::Rpc(r#"{"ok":false,"error":"unknown method `attention`"}"#)).await;
        let links = linked(&url);
        assert!(becomes(&links, State::TooOld).await);
    }

    #[tokio::test]
    async fn a_runtime_that_answers_is_ok_and_clients_hear_of_it_once() {
        let (url, _) = runtime(|text| {
            if text.starts_with("GET /events") {
                Reply::Stream { hold: true }
            } else {
                Reply::Rpc(OK)
            }
        })
        .await;
        let links = Arc::new(Links::default());
        let mut heard = links.subscribe();
        links.set(vec![Link::new("macbook", &url, "secret")]);
        assert!(becomes(&links, State::Ok).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        // `set` itself, then Starting to Ok; the same state again says nothing.
        let mut n = 0;
        while heard.try_recv().is_ok() {
            n += 1;
        }
        assert_eq!(n, 2);
    }

    /// What was read or watched there is in [`Links::done`] only: nothing that reads what waits
    /// (a notice, a count, a joined computer) sees it, nor what any of it said.
    #[tokio::test]
    async fn what_was_read_there_is_done_and_does_not_wait() {
        let (url, _) = runtime(|text| {
            if attention(text) {
                assert!(text.contains(r#""done":true"#), "{text}");
                let item = |id: &str, seen: bool| {
                    json!({ "id": id, "kind": "finished", "project": "p", "title": id,
                        "place": "Shop", "line": id, "at_ms": 1,
                        "done": { "said": "private", "ran_ms": 5, "seen": seen } })
                };
                let old = json!({ "id": "old", "kind": "finished", "project": "p",
                    "title": "old", "place": "Shop", "line": "old", "at_ms": 1 });
                let items = json!([item("new", false), item("read", true), old]);
                let body = json!({ "ok": true, "result": items }).to_string();
                Reply::Rpc(Box::leak(body.into_boxed_str()))
            } else if text.starts_with("GET /events") {
                Reply::Stream { hold: true }
            } else {
                Reply::Rpc(OK)
            }
        })
        .await;
        let links = linked(&url);
        assert!(becomes(&links, State::Ok).await);
        let ids = |items: Vec<Item>| items.into_iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids(links.done()), ["new", "read", "old"]);
        assert!(links.items().iter().all(|i| i.done.is_none()));
        assert_eq!(ids(links.items()), ["new", "old"]);
    }

    #[tokio::test]
    async fn a_stream_that_ends_on_its_own_is_down() {
        let (url, _) = runtime(|text| {
            if text.starts_with("GET /events") {
                Reply::Stream { hold: false }
            } else {
                Reply::Rpc(OK)
            }
        })
        .await;
        let links = linked(&url);
        assert!(becomes(&links, State::Down).await);
    }

    #[tokio::test]
    async fn a_stream_that_is_refused_after_the_list_was_read_is_refused() {
        let (url, _) = runtime(|text| {
            if text.starts_with("GET /events") {
                Reply::Status("401 Unauthorized")
            } else {
                Reply::Rpc(OK)
            }
        })
        .await;
        let links = linked(&url);
        assert!(becomes(&links, State::Refused).await);
    }

    #[tokio::test]
    async fn a_call_that_answers_brings_a_link_the_follower_calls_down_back() {
        let (url, _) = runtime(|text| {
            if attention(text) {
                Reply::Status("503 Service Unavailable")
            } else {
                Reply::Rpc(r#"{"ok":true,"result":{}}"#)
            }
        })
        .await;
        let links = linked(&url);
        assert!(becomes(&links, State::Down).await);
        let mut heard = links.subscribe();
        links.chat("macbook", "chat_read", json!({})).await.unwrap();
        assert_eq!(links.state("macbook"), Some(State::Ok));
        assert!(heard.try_recv().is_ok(), "clients hear of it");
    }

    #[tokio::test]
    async fn a_wake_changes_no_state_and_tells_no_one() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let links = linked(&url);
        assert!(becomes(&links, State::Down).await);
        let mut heard = links.subscribe();
        assert!(links.wake());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(links.state("macbook"), Some(State::Down));
        assert!(heard.try_recv().is_err(), "down again is no news");
    }
}
