//! The workspace host: one [`Interaction`] behind a small request/event protocol. Transports
//! (the desktop window, the local browser server, tests) call [`Host::call`] and subscribe to
//! [`Host::subscribe`]; none of them holds agent logic.
//!
//! A turn runs in its own task and holds its conversation's interaction for its duration.
//! Requests that only read the store (projects, chats, transcripts, working state, artifacts,
//! invocations, stored traces) are served from the shared engine while it runs; the rest answer
//! from a snapshot taken after the last change, or say the agent is busy.
//!
//! Several conversations can be live at once (ADR 0017). Windows show one, the current one;
//! moving to another chat while a turn runs leaves that turn working in the background, and
//! coming back finds it. Each turn's events, and each question it asks, carry its `session`, so a
//! window shows the current chat's and lists the others as working (`working`).

struct ActionRequestFence {
    token: Arc<CancelToken>,
    drained: bool,
}

impl Drop for ActionRequestFence {
    fn drop(&mut self) {
        if self.drained {
            return;
        }
        self.token.cancel();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let token = self.token.clone();
            runtime.spawn(async move {
                if let Err(error) = token.wait_for_commit().await {
                    tracing::error!(%error, "Could not drain an interrupted action request");
                }
            });
        }
    }
}

pub(crate) mod agent_conversations;
mod client_creation;
mod client_ops;
pub(crate) use client_ops::{ClientUploadError, CLIENT_UPLOAD_BYTES, CLIENT_UPLOAD_PART_BYTES};
mod client_work;
mod learn;

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::io::{Read, Seek, SeekFrom, Write};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::resource::{
    ResourceAuthority, ResourceKind, ResourceLocation, ResourceOperation, ResourceOperationKind,
    ResourceRef, ResourceSubscribers,
};
use agent_conversations::MessageInput;
use ark_interact::activity::describe;
use ark_interact::ark_orchestrate::{AgentSpec, Orchestrator, TaskSpec};
use ark_interact::inspect::{
    ArtifactSummary, ContextSource, ContextView, KeptOut, StateView, UsageView,
};
use ark_interact::interaction::load_trace;
use ark_interact::orchestration::{event_line, Control, ControlOutcome};
use ark_interact::trace::interpret;
use ark_interact::{
    AgentChat, AgentCommand, AgentCommandCall, Effect, Interaction, Labels, PendingApproval, Reply,
    Report, TurnControl,
};
use ark_sdk::prelude::ark_connect::vault::{self, Fields, SecretValue, Vault, VaultError};
use ark_sdk::prelude::ark_core::{ExecutionMode, Focus, SessionId};
use ark_sdk::prelude::ark_runtime::per_agent::{serving, serving_peer, SignInHeld, SIGN_IN_GRANT};
use ark_sdk::prelude::ark_runtime::{
    instructions, learn::Signal, Expect, Restored, STATE_DIGEST_ITEMS,
};
use ark_sdk::prelude::*;
use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, mpsc, oneshot};

/// How long a stop waits for the task to end before it answers that it is stopping.
const CANCEL_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

mod copying;
mod documents;
mod groups;
mod held;
mod hub;
mod lend;
mod lower;
mod moving;
mod persons;
pub(crate) mod placed;
mod plugins;
mod quiet;
pub use quiet::Blocker;
mod reach;
mod sections;
mod send;
mod team;
mod turn;
mod write_order;

const DICTATION_CHUNK: usize = 256 * 1024;
const DICTATION_MAX: usize = 8 * 60 * 16_000 * 2;
/// A live preview reads at least half a second and at most thirty seconds of audio. Speech
/// older than the last twelve seconds is settled once its stretch ends three seconds back.
const PREVIEW_MIN_SAMPLES: usize = 8_000;
const PREVIEW_MAX_SAMPLES: usize = 30 * 16_000;
const SETTLE_AFTER_MS: u64 = 12_000;
const SETTLE_KEEP_MS: u64 = 3_000;

struct DictationUpload {
    owner: String,
    file: tempfile::NamedTempFile,
    next: u64,
    bytes: usize,
    chunks: HashMap<u64, (usize, [u8; 32])>,
    touched: std::time::Instant,
    /// Samples at the start of the recording whose words a preview has already settled.
    settled: usize,
    settled_text: String,
    shown: String,
    previewing: bool,
}

/// Clears a recording's `previewing` mark when the call ends, including when it is dropped
/// because the client left or the link timed out.
struct Previewing<'a> {
    uploads: &'a Mutex<HashMap<String, DictationUpload>>,
    id: String,
}

impl Drop for Previewing<'_> {
    fn drop(&mut self) {
        if let Some(upload) = self.uploads.lock().unwrap().get_mut(&self.id) {
            upload.previewing = false;
        }
    }
}

fn join_words(first: &str, second: &str) -> String {
    let (first, second) = (first.trim(), second.trim());
    match (first.is_empty(), second.is_empty()) {
        (true, _) => second.to_string(),
        (_, true) => first.to_string(),
        _ => format!("{first} {second}"),
    }
}

/// The recording from sample `from` on. The file stays positioned for the next chunk.
fn read_recording(upload: &mut DictationUpload, from: usize) -> anyhow::Result<Vec<i16>> {
    upload.file.flush()?;
    upload.file.seek(SeekFrom::Start(from as u64 * 2))?;
    let mut bytes = vec![0u8; (upload.bytes - upload.bytes % 2).saturating_sub(from * 2)];
    upload.file.read_exact(&mut bytes)?;
    upload.file.seek(SeekFrom::End(0))?;
    Ok(bytes
        .chunks_exact(2)
        .map(|sample| i16::from_le_bytes([sample[0], sample[1]]))
        .collect())
}

fn begin_dictation_upload(
    uploads: &mut HashMap<String, DictationUpload>,
    owner: String,
) -> anyhow::Result<String> {
    if uploads.values().any(|upload| upload.owner == owner) {
        anyhow::bail!("this client already has a dictation upload");
    }
    let id = uuid::Uuid::new_v4().to_string();
    uploads.insert(
        id.clone(),
        DictationUpload {
            owner,
            file: tempfile::NamedTempFile::new()?,
            next: 0,
            bytes: 0,
            chunks: HashMap::new(),
            touched: std::time::Instant::now(),
            settled: 0,
            settled_text: String::new(),
            shown: String::new(),
            previewing: false,
        },
    );
    Ok(id)
}

fn write_dictation_chunk(
    upload: &mut DictationUpload,
    owner: &str,
    index: u64,
    data: &[u8],
) -> anyhow::Result<u64> {
    if upload.owner != owner {
        anyhow::bail!("dictation belongs to another client");
    }
    if data.is_empty() || data.len() > DICTATION_CHUNK {
        anyhow::bail!("dictation chunk is empty or too large");
    }
    let digest: [u8; 32] = Sha256::digest(data).into();
    if index < upload.next {
        return match upload.chunks.get(&index) {
            Some((len, hash)) if *len == data.len() && *hash == digest => Ok(upload.next),
            _ => anyhow::bail!("dictation chunk conflicts with its earlier copy"),
        };
    }
    if index != upload.next {
        anyhow::bail!("dictation chunks must arrive in order");
    }
    if upload.bytes + data.len() > DICTATION_MAX {
        anyhow::bail!("dictation is longer than eight minutes");
    }
    upload.file.write_all(data)?;
    upload.bytes += data.len();
    upload.chunks.insert(index, (data.len(), digest));
    upload.next += 1;
    upload.touched = std::time::Instant::now();
    Ok(upload.next)
}

fn orch_text(project: &str, task: &str, agent: &str, text: &str) -> Value {
    json!({ "kind": "orch_text", "project": project, "task": task, "agent": agent, "text": text })
}

/// Pass the orchestrator's events to every window as `{kind: "orch", event, line, tone,
/// activity}`: the line a task's timeline shows for it (none for events a timeline leaves
/// out), and for an agent's runtime event the activity the conversation would show for it
/// (none for bookkeeping such as steps and context reports). An agent's streamed text goes as
/// `{kind: "orch_text", project, task, agent, text}`, live only: it is not numbered or kept,
/// and a window that misses it reads the result from the graph.
async fn forward_orchestration(
    feed: Arc<Feed>,
    labels: Labels,
    mut rx: broadcast::Receiver<ark_interact::ark_orchestrate::OrchEvent>,
) {
    let names = HashMap::new();
    use ark_interact::ark_orchestrate::EventKind;
    loop {
        match rx.recv().await {
            Ok(ev) => {
                if let EventKind::Agent {
                    task,
                    agent,
                    event: HarnessEvent::TextDelta { text },
                } = &ev.kind
                {
                    feed.send_live(orch_text(&ev.project, task, agent, text));
                    continue;
                }
                // A result posted into a chat: shown there live, like its turns.
                if let EventKind::Posted { session, post, .. } = &ev.kind {
                    feed.send(json!({ "kind": "post", "session": session, "post": post }));
                }
                feed.send(orch_event(&labels, &names, ev));
            }
            Err(broadcast::error::RecvError::Lagged(n)) => {
                feed.send(json!({ "kind": "orch_lagged", "missed": n }));
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Tell every window when what waits for the person may have changed, in any project
/// (`{kind: "attention"}`; a window reads `attention` again). A result posted into the chat a
/// window shows is seen only when that window says so (`attention_seen`): a host has a current
/// chat also when no window is open.
async fn forward_attention(
    host: std::sync::Weak<Host>,
    mut rx: broadcast::Receiver<ark_interact::ark_orchestrate::OrchEvent>,
) {
    use ark_interact::ark_orchestrate::EventKind;
    loop {
        let ev = match rx.recv().await {
            Ok(ev) => ev,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                let Some(host) = host.upgrade() else { return };
                host.emit(json!({ "kind": "sessions" }));
                continue;
            }
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let Some(host) = host.upgrade() else { return };
        // Streamed text goes live only, as `orch_text`: as an `orch` event it would be numbered
        // and kept, and each chunk would read as a change. The project the window shows has it
        // from `forward_orchestration`; another one a chat beside it follows has it from here.
        if let EventKind::Agent {
            task,
            agent,
            event: HarnessEvent::TextDelta { text },
        } = &ev.kind
        {
            let shown = matches!(&*host.orch.lock().unwrap(),
                Some((o, _)) if o.project().id.as_str() == ev.project.as_str());
            if !shown
                && !host
                    .resource_subscribers
                    .aliases(ResourceKind::Project, &ev.project, "orch")
                    .is_empty()
            {
                host.feed
                    .send_live(orch_text(&ev.project, task, agent, text));
            }
            continue;
        }
        if matches!(
            ev.kind,
            EventKind::TaskCreated { .. }
                | EventKind::TaskQueued { .. }
                | EventKind::TaskStarted { .. }
                | EventKind::TaskWaiting { .. }
                | EventKind::TaskResumed { .. }
                | EventKind::TaskRetry { .. }
                | EventKind::TaskFinished { .. }
        ) {
            host.emit_busy();
        }
        for reference in
            host.resource_subscribers
                .aliases(ResourceKind::Project, &ev.project, "orch")
        {
            let mut out = orch_event(&host.labels, &HashMap::new(), ev.clone());
            out["session"] = json!(reference.location.session);
            out["ref"] = json!(reference);
            host.emit(out);
        }
        if let EventKind::TaskFinished { task, .. } = &ev.kind {
            let wrote = host.orchs.list().iter().find_map(|o| o.task(task));
            if let Some(chat) = wrote.and_then(|task| task.conversation) {
                tokio::spawn(host.clone().catch_up(chat));
            }
        }
        if matches!(
            ev.kind,
            EventKind::AgentSpawned { .. } | EventKind::TaskFinished { .. }
        ) {
            host.home_waits.notify_one();
        }
        let changed_agent = match &ev.kind {
            EventKind::AgentSpawned { agent, .. } | EventKind::AgentState { agent, .. } => {
                Some(agent.clone())
            }
            EventKind::TaskCreated { owner, .. } => Some(owner.clone()),
            EventKind::TaskFinished { task, .. } => host
                .orchs
                .list()
                .iter()
                .find_map(|o| o.task(task).map(|task| task.owner)),
            _ => None,
        };
        if let Some(agent) = changed_agent {
            host.emit(
                json!({ "kind": "sessions", "session": format!("agent:{}:{agent}", ev.project) }),
            );
        }
        if let EventKind::Group { group } = &ev.kind {
            host.emitter().emit("ark:group", json!({ "id": group }));
        }
        if let EventKind::Sections { .. } = &ev.kind {
            host.emitter()
                .emit("ark:sections", json!({ "project": ev.project }));
        }
        if let EventKind::Posted { session, post, .. } = &ev.kind {
            host.chat_changed(session);
            if post.kind == ark_sdk::prelude::ark_runtime::PostKind::Message {
                tokio::spawn(host.clone().group_posted(session.clone(), post.clone()));
            }
        }
        match &ev.kind {
            // A retry takes a failed task out of the list (`TaskQueued`).
            EventKind::Asked { .. }
            | EventKind::TaskFinished { .. }
            | EventKind::TaskQueued { .. } => {}
            // Answered from any client (the terminal's `/waiting` too): its card goes.
            EventKind::Answered { question, .. } => {
                host.emit(json!({ "kind": "approval_closed", "id": question }));
            }
            EventKind::Posted { .. } => {}
            _ => continue,
        }
        host.notify_soon();
        host.emit(json!({ "kind": "attention" }));
    }
}

/// A chat of a computer that joined this runtime changed (ADR 0139): a numbered `sessions`
/// event for that chat's id, which is the phone's id for the mirrored chat, so a phone
/// following it reads it again as it does a local one. `linked`: a runtime that follows this
/// one does not pass it on again.
async fn forward_computer_news(
    host: std::sync::Weak<Host>,
    mut rx: broadcast::Receiver<(String, Value)>,
) {
    loop {
        match rx.recv().await {
            Ok((place, ev)) => {
                let Some(host) = host.upgrade() else { return };
                if !host
                    .computers_handle()
                    .is_some_and(|c| c.dial_names().contains(&place))
                {
                    continue;
                }
                // An agent's own chat there (`agent:<project there>:<name>`) is known here by
                // its mirror's project, as the phone lists it; other chat ids are the same.
                let there = ev["session"].as_str().unwrap_or_default();
                let session = match host.client_mirror_chat(there) {
                    Some((p, _)) if there.starts_with("agent:") && p.place == place => {
                        format!("agent:{}:{}", p.project, p.record.name)
                    }
                    _ => there.to_string(),
                };
                host.emit(json!({ "kind": "sessions", "session": session, "linked": true }));
            }
            // Some were missed: every chat may have changed.
            Err(broadcast::error::RecvError::Lagged(_)) => {
                let Some(host) = host.upgrade() else { return };
                host.emit(json!({ "kind": "sessions", "linked": true }));
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Moves of agents not ended go on at start, when a link changes, and after growing pauses
/// while one waits.
async fn resume_moves(
    host: std::sync::Weak<Host>,
    mut rx: broadcast::Receiver<()>,
    waits: Arc<tokio::sync::Notify>,
) {
    let mut pause = moving::RETRY.0;
    loop {
        let Some(live) = host.upgrade() else { return };
        let again = live.resume_moves().await;
        drop(live);
        tokio::select! {
            changed = rx.recv() => match changed {
                Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => pause = moving::RETRY.0,
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = waits.notified() => pause = moving::RETRY.0,
            () = tokio::time::sleep(pause), if again => pause = (pause * 2).min(moving::RETRY.1),
        }
    }
}

/// Tell every window when a linked runtime's list or state changed (`{kind: "attention",
/// linked: true}`).
async fn forward_links(host: std::sync::Weak<Host>, mut rx: broadcast::Receiver<()>) {
    loop {
        match rx.recv().await {
            Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => {
                let Some(host) = host.upgrade() else { return };
                // `linked`: a runtime that follows this one does not read it again for this.
                host.emit(json!({ "kind": "attention", "linked": true }));
                let shown = host.links.shown();
                for chat in ark_interact::held::list(&host.engine, None) {
                    let link = shown.iter().find(|l| l.name == chat.place);
                    host.emit(json!({
                        "kind": "resource_connection",
                        "location": {
                            "runtime": chat.runtime,
                            "project": chat.remote_project,
                            "session": chat.session,
                        },
                        "online": link.is_some_and(|l| l.state == ark_interact::links::State::Ok),
                        // A computer that answers but has no `opens` is an older ARK: its files,
                        // Terminal and browser do not open for this runtime.
                        "update": link.is_some_and(|l| {
                            l.state == ark_interact::links::State::Ok && !l.opens.iter().any(|o| o == "file")
                        }),
                        "place": chat.place,
                    }));
                }
                let routes: Vec<ProjectResourceRoute> = {
                    let mut kept = host.project_resource_routes.lock().unwrap();
                    kept.retain(|_, route| {
                        let Some(place) = route.place.as_deref() else {
                            return true;
                        };
                        !matches!(
                            host.links.state(place),
                            None | Some(ark_interact::links::State::Refused)
                        )
                    });
                    kept.values()
                        .filter(|route| route.place.is_some())
                        .cloned()
                        .collect()
                };
                for route in routes {
                    let place = route.place.as_deref().unwrap_or("");
                    host.emit(json!({
                        "kind": "resource_connection",
                        "location": {
                            "runtime": route.runtime,
                            "project": route.local_project,
                            "session": "",
                        },
                        "online": host.links.state(place) == Some(ark_interact::links::State::Ok),
                        "place": place,
                    }));
                }
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Project Terminal routes are capabilities for one live PTY. A natural exit invalidates every
/// alias, including aliases opened by other windows or runtimes.
async fn forward_project_terminal_exits(
    host: std::sync::Weak<Host>,
    mut rx: broadcast::Receiver<Value>,
) {
    loop {
        let event = match rx.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        if event["kind"] != "term" || event["exit"] != true {
            continue;
        }
        let Ok(reference) = serde_json::from_value::<ResourceRef>(event["ref"].clone()) else {
            continue;
        };
        if !matches!(&reference.authority, ResourceAuthority::Project { .. }) {
            continue;
        }
        let Some(host) = host.upgrade() else { return };
        host.end_project_terminal_routes(
            &reference.location.runtime,
            &reference.location.project,
            &reference.id,
        );
    }
}

/// A project's boards, items, the tasks of those items and the agents that may own them.
fn board_view(o: &ark_interact::ark_orchestrate::Orchestrator) -> Value {
    let items = o.board();
    let tasks = items
        .iter()
        .flat_map(|work| work.tasks.iter())
        .filter_map(|id| o.task(id).map(|task| (id.clone(), task)))
        .collect();
    board_json(o.boards(), items, tasks, o.colleagues())
}

/// A board item as it is kept, and its `status`.
fn item_json(
    item: &ark_interact::ark_orchestrate::WorkItem,
    tasks: &[(String, ark_interact::ark_orchestrate::TaskRecord)],
) -> Value {
    let runs = tasks.iter().filter(|(id, _)| item.tasks.contains(id));
    let mut shown = json!(item);
    shown["status"] = json!(item.status(runs.map(|(_, run)| run)));
    shown
}

fn board_json(
    boards: Vec<ark_interact::ark_orchestrate::board::Board>,
    items: Vec<ark_interact::ark_orchestrate::WorkItem>,
    tasks: Vec<(String, ark_interact::ark_orchestrate::TaskRecord)>,
    agents: Vec<ark_interact::ark_orchestrate::AgentRecord>,
) -> Value {
    let items: Vec<Value> = items.iter().map(|item| item_json(item, &tasks)).collect();
    let tasks: serde_json::Map<String, Value> = tasks
        .into_iter()
        .map(|(id, task)| {
            let shown = json!({
                "owner": task.owner, "state": task.state,
                "view": ark_interact::state_view::task_run(&task),
                "objective": task.objective, "result": task.result,
                "error": task.stopped_early()
                    .or_else(|| task.error.as_deref().and_then(ark_interact::ark_orchestrate::stopped_words))
                    .map(str::to_string).or(task.error), "outputs": task.outputs,
                "finished_ms": task.finished_ms, "question": task.question,
            });
            (id, shown)
        })
        .collect();
    let agents: Vec<Value> = agents
        .into_iter()
        .filter(|a| a.state != ark_interact::ark_orchestrate::AgentState::Terminated)
        .map(|a| {
            json!({ "name": a.name, "title": a.spec.title, "look": a.spec.look, "role": a.spec.role, "state": a.state,
                "view": ark_interact::state_view::agent(a.state) })
        })
        .collect();
    json!({ "boards": boards, "items": items, "tasks": tasks, "agents": agents })
}

/// `{kind: "orch", event, line, tone, activity}` for one orchestration event (see
/// [`forward_orchestration`]).
fn orch_event(
    labels: &Labels,
    names: &HashMap<String, String>,
    ev: ark_interact::ark_orchestrate::OrchEvent,
) -> Value {
    use ark_interact::ark_orchestrate::EventKind;
    let (line, tone) = event_line(&ev.kind).unzip();
    let activity = match &ev.kind {
        EventKind::Agent { event, .. } => describe(labels, names, event),
        _ => None,
    };
    json!({ "kind": "orch", "event": ev, "line": line, "tone": tone, "activity": activity })
}

/// A consumer's project backend method. It is reachable only through a validated resource
/// reference and receives that reference's explicit project.
pub type ProjectHandler = Arc<
    dyn Fn(ProjectHandlerCtx, Value) -> Pin<Box<dyn Future<Output = anyhow::Result<Value>> + Send>>
        + Send
        + Sync,
>;

/// A consumer's window-local backend method. It can never receive or infer a project from a
/// remote chat.
pub type WindowHandler = Arc<
    dyn Fn(WindowHandlerCtx, Value) -> Pin<Box<dyn Future<Output = anyhow::Result<Value>> + Send>>
        + Send
        + Sync,
>;

/// A handler has one explicit routing class. There is no default.
#[derive(Clone)]
pub enum Handler {
    Project(ProjectHandler),
    Window(WindowHandler),
}

/// What a consumer handler can reach.
#[derive(Clone)]
pub struct ProjectHandlerCtx {
    pub engine: Arc<Engine>,
    pub project: Project,
    emitter: Emitter,
    links: Arc<ark_interact::links::Links>,
}

impl ProjectHandlerCtx {
    /// The app's links to other runtimes, to change when the person links or forgets one.
    pub fn links(&self) -> Arc<ark_interact::links::Links> {
        self.links.clone()
    }
    /// Send an event to the consumer's scripts (`ark.on(name, fn)`).
    pub fn emit(&self, name: &str, payload: Value) {
        self.emitter.emit(name, payload)
    }
    pub fn emitter(&self) -> Emitter {
        self.emitter.clone()
    }
}

/// What a window-local consumer handler can reach. It deliberately has no project.
#[derive(Clone)]
pub struct WindowHandlerCtx {
    pub engine: Arc<Engine>,
    emitter: Emitter,
    links: Arc<ark_interact::links::Links>,
}

impl WindowHandlerCtx {
    pub fn links(&self) -> Arc<ark_interact::links::Links> {
        self.links.clone()
    }
    pub fn emit(&self, name: &str, payload: Value) {
        self.emitter.emit(name, payload)
    }
    pub fn emitter(&self) -> Emitter {
        self.emitter.clone()
    }
}

/// Events kept for a window that reconnects in the middle of a turn. Beyond this the replay
/// is cut short (the page then shows the turn from where it rejoined).
const LIVE_EVENTS: usize = 20_000;
/// The most events `task` returns of one task's work (its `feed`).
const TASK_FEED: usize = 2_000;

/// The event stream every window reads. Each event gets the next sequence number, so a window
/// that reconnects can tell what it has already seen; the running turn's events are kept so a
/// window that joins late can rebuild it.
pub(crate) struct Feed {
    tx: broadcast::Sender<Value>,
    state: Mutex<FeedState>,
}

#[derive(Default)]
struct FeedState {
    seq: u64,
    recent: VecDeque<Value>,
    /// Each running turn's events since it started, by session.
    live: HashMap<String, Vec<Value>>,
}

impl Feed {
    pub(crate) fn new() -> Arc<Feed> {
        let (tx, _) = broadcast::channel(8192);
        Arc::new(Feed {
            tx,
            state: Mutex::new(FeedState::default()),
        })
    }

    /// Number the event and send it. The lock keeps numbering and sending in one order.
    pub(crate) fn send(&self, mut v: Value) {
        let mut st = self.state.lock().unwrap();
        st.seq += 1;
        v["seq"] = json!(st.seq);
        st.recent.push_back(v.clone());
        while st.recent.len() > 8_192 {
            st.recent.pop_front();
        }
        let kind = v["kind"].as_str().unwrap_or_default().to_string();
        // Only a turn's own events (they carry its session) rebuild it.
        if let Some(session) = v["session"].as_str().map(str::to_string) {
            if kind == "turn_started" {
                st.live.insert(session.clone(), Vec::new());
            }
            if let Some(live) = st.live.get_mut(&session) {
                if live.len() < LIVE_EVENTS {
                    live.push(v.clone());
                }
            }
            if kind == "turn_finished" {
                st.live.remove(&session);
            }
        }
        let _ = self.tx.send(v);
    }

    /// Send an event that is live only (streamed text): not numbered, not kept for a window
    /// that reconnects or joins late, so it cannot push kept events out of `recent`.
    pub(crate) fn send_live(&self, v: Value) {
        let _ = self.tx.send(v);
    }

    /// The last sequence number sent, and `session`'s running turn's events so far.
    pub(crate) fn position(&self, session: &str) -> (u64, Vec<Value>) {
        let st = self.state.lock().unwrap();
        (st.seq, st.live.get(session).cloned().unwrap_or_default())
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    /// Events after `after`, or `None` when the retained range has a gap.
    pub(crate) fn replay_after(&self, after: u64) -> Option<Vec<Value>> {
        let st = self.state.lock().unwrap();
        if after > st.seq {
            return None;
        }
        let oldest = st.recent.front().and_then(|event| event["seq"].as_u64());
        if oldest.is_some_and(|oldest| after.saturating_add(1) < oldest) {
            return None;
        }
        Some(
            st.recent
                .iter()
                .filter(|event| event["seq"].as_u64().is_some_and(|seq| seq > after))
                .cloned()
                .collect(),
        )
    }
}

/// Sends consumer events to every connected window.
#[derive(Clone)]
pub struct Emitter {
    feed: Arc<Feed>,
    /// The resource whose call started the work that emits: the window that asked hears the
    /// event even when this runtime is another computer's (`Host::held_event`).
    asked: Option<Box<ResourceRef>>,
}

impl Emitter {
    pub fn emit(&self, name: &str, payload: Value) {
        let mut event = json!({ "kind": "ext", "name": name, "payload": payload });
        if let Some(asked) = &self.asked {
            event["session"] = json!(asked.location.session);
            event["ref"] = json!(asked);
        }
        self.feed.send(event);
    }
}

/// What the front-end shows before any data arrives.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Welcome {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// (label, prompt) pairs shown as starting points.
    pub suggestions: Vec<(String, String)>,
}

/// The window's colours until the person chooses in Settings › Appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    /// Follow the operating system.
    #[default]
    System,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
            Theme::System => "system",
        }
    }
}

/// Presentation settings sent to the page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct UiInfo {
    pub accent: Option<String>,
    pub theme: Theme,
    pub logo: Option<String>,
    pub welcome: Welcome,
    pub scripts: Vec<String>,
    pub styles: Vec<String>,
}

struct Running {
    ctl: TurnControl,
    input: String,
    /// Where the turn is, so a crash after it said it ended says nothing more.
    state: Arc<turn::TurnCell>,
    /// Another computer started it: it is lent nothing.
    peer: bool,
}

/// One live conversation: its interaction, and the turn it runs.
struct Conv {
    ix: Arc<tokio::sync::Mutex<Interaction>>,
    running: Mutex<Option<Running>>,
    /// What this chat's next turn sees in the side pane. It never leaks to another chat.
    focus: Mutex<Option<Option<Focus>>>,
    /// What lists show for it, kept for while its interaction is busy.
    about: Mutex<About>,
}

#[derive(Clone, Default)]
struct About {
    session: String,
    title: String,
    project: String,
    /// Its project's orchestrator, to follow when it comes forward while busy.
    orch: Option<Orchestrator>,
    /// What `summary` answers for it.
    summary: Value,
}

impl Conv {
    fn new(ix: Interaction) -> Arc<Conv> {
        let about = About::of(&ix);
        Arc::new(Conv {
            ix: Arc::new(tokio::sync::Mutex::new(ix)),
            running: Mutex::new(None),
            focus: Mutex::new(None),
            about: Mutex::new(about),
        })
    }
    fn is_running(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }
    fn session(&self) -> String {
        self.about.lock().unwrap().session.clone()
    }
    fn note(&self, ix: &Interaction) {
        *self.about.lock().unwrap() = About::of(ix);
    }
    /// `{session, title, project, input}` while it works.
    fn working(&self) -> Option<Value> {
        let input = self.running.lock().unwrap().as_ref()?.input.clone();
        let a = self.about.lock().unwrap().clone();
        Some(
            json!({ "session": a.session, "title": a.title, "project": a.project, "input": input }),
        )
    }
}

impl About {
    fn of(ix: &Interaction) -> About {
        let rec = ix.session().record();
        About {
            session: ix.session().id().as_str().to_string(),
            title: rec.title.clone(),
            project: ix.project().id.as_str().to_string(),
            orch: ix.orchestrator().cloned(),
            summary: serde_json::to_value(ix.summary()).unwrap_or_default(),
        }
    }
}

/// Where a change of chat lands.
enum Target {
    /// A session by id: a live one is brought forward.
    Session(String),
    /// Wherever the change leaves the conversation (a new chat, another project).
    Change,
}

/// Cached views, refreshed whenever the interaction is free.
#[derive(Default)]
struct Snapshot {
    usage: Option<UsageView>,
    context: Option<ContextView>,
    kept_out: KeptOut,
    project: Option<Project>,
}

/// A resource opened through the hub or a joined computer: `(chat, kind, id)`.
type Opened = (String, ResourceKind, String);

/// An ephemeral capability for one project Terminal (ADR 0060).
#[derive(Clone, Debug)]
struct ProjectResourceRoute {
    source_project: String,
    local_project: String,
    runtime: String,
    place: Option<String>,
    kind: ResourceKind,
    terminal: String,
    origin: Option<String>,
    /// Paired-device digest for an external-client route. Window routes have no owner.
    owner: Option<String>,
    generation: String,
    next_write: u64,
    /// The chat on `place` that anchors a mirror project: its Terminal is opened and used
    /// through that chat, never as a copy.
    anchor: Option<String>,
}

/// Why the runtime closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    /// It restarts into an update.
    Update,
    /// The person quit (the window's app also gets this when the system quits it).
    Quit,
    /// The system asked the process to stop (SIGTERM).
    System,
}

pub struct Host {
    /// The closing line is written once, by whoever first knows why.
    closed: std::sync::Once,
    /// The conversation windows show.
    current: Mutex<Arc<Conv>>,
    /// Conversations still running a turn that windows no longer show. One ends when its turn
    /// does (its session is stored) unless it became current again.
    background: Mutex<Vec<Arc<Conv>>>,
    /// Terminals another runtime opened here for a program's install or sign-in (`chat_setup`):
    /// the only terminals it may type into.
    setup_terms: Mutex<HashMap<String, String>>,
    /// One live setup terminal per worker spec. A reload reconnects to it instead of starting
    /// another install or sign-in process.
    worker_setup_terms: Mutex<HashMap<String, String>>,
    /// What a listing last read from a computer about each agent placed there, and when
    /// (`placed.rs`): reused for a moment.
    placed_reads: Mutex<HashMap<String, (std::time::Instant, Option<placed::Work>)>>,
    write_order: write_order::WriteOrder,
    /// Reads of other computers in flight (`placed`), and the computers read since start.
    reading: Mutex<HashMap<String, placed::Refresh>>,
    read_places: Mutex<std::collections::HashSet<String>>,
    /// One listing at a time decides which computers to read; none waits for them under it.
    planning: tokio::sync::Mutex<()>,
    /// One at a time per agent for its moves.
    moving: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// A move was left waiting: it is tried again soon.
    move_waits: Arc<tokio::sync::Notify>,
    /// An agent was made or ended a task, or the choice of where to keep them changed.
    home_waits: Arc<tokio::sync::Notify>,
    /// Why the chosen computer did not take an agent, by the agent's key. Never stored.
    home_refused: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// One team change at a time (`team.rs`), so two calls never make the same thing twice.
    team_lock: tokio::sync::Mutex<()>,
    /// Chats currently allowed to operate each worker setup terminal. Several windows may
    /// reconnect to the same live process.
    worker_setup_owners: Mutex<HashMap<String, std::collections::HashSet<String>>>,
    /// Chats another runtime holds here and reaches by name (`chat_*`, ADR 0052), by session.
    /// None of them moves the windows; a window that opens one takes it from here.
    addressed: Mutex<HashMap<String, Arc<Conv>>>,
    /// Opens another live conversation of the app.
    siblings: ark_interact::Siblings,
    /// Group chats in flight (ADR 0113).
    groups: groups::GroupState,
    /// Held while the windows move to another chat and while a turn ends, so the two never
    /// interleave (a chat is never opened twice, nor left behind).
    switching: tokio::sync::Mutex<()>,
    /// External-client mutations are accepted in strict device order.
    client_mutations: tokio::sync::Mutex<()>,
    engine: Arc<Engine>,
    /// The names the conversation's skills are chosen by (`Ark::skill_names`).
    chat_skills: Vec<String>,
    /// What lists and connects capabilities while a turn holds the interaction.
    caps: ark_interact::capabilities::Parts,
    labels: Labels,
    feed: Arc<Feed>,
    approvals: Mutex<HashMap<u64, (Value, oneshot::Sender<ApprovalDecision>)>>,
    next_id: AtomicU64,
    snapshot: Mutex<Snapshot>,
    handlers: HashMap<String, Handler>,
    transcription: Option<Arc<dyn crate::transcription::TranscriptionProvider>>,
    dictations: Mutex<HashMap<String, DictationUpload>>,
    info: UiInfo,
    commands: Value,
    /// The current project's orchestrator, and the task forwarding its events.
    orch: Mutex<Option<(Orchestrator, tokio::task::JoinHandle<()>)>>,
    /// Every project's orchestrator: questions kept by tasks in any of them (ADR 0036).
    orchs: ark_interact::OrchestratorSet,
    /// One shell per project, for the Terminal panel.
    terminals: crate::terminal::Terminals,
    /// What the windows say about the person, for a restart that waits for quiet.
    presence: quiet::Presence,
    /// Session-bound pane aliases for shared terminal and process resources.
    resource_subscribers: Arc<ResourceSubscribers>,
    file_snapshots: Arc<crate::file_snapshots::Snapshots>,
    /// Server-issued project resource capabilities. They intentionally vanish on restart.
    project_resource_routes: Mutex<HashMap<String, ProjectResourceRoute>>,
    /// One reconciliation at a time per project replica. Chats share replicas, so epoch checks,
    /// filesystem apply and manifest advancement are one critical section.
    copy_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The Computer, when the app offers it.
    computer: Option<Arc<ark_sdk::prelude::ark_computer::ComputerService>>,
    /// The ports of other computers open on this one (ADR 0164).
    forwards: crate::ports::Forwards,
    /// Project processes, when the app offers them (ADR 0041).
    processes: Option<ark_sdk::prelude::ark_proc::Processes>,
    /// Chromium on this runtime, for a person's chat-owned rendered Browser.
    browser: Option<Arc<ark_sdk::prelude::ark_browser::BrowserService>>,
    /// Agent programs offered by this runtime. Catalog and setup never cross runtime bounds.
    workers: Option<Arc<dyn ark_sdk::prelude::ark_runtime::worker::Workers>>,
    /// Notifications to the person's devices (ADR 0047).
    pub(crate) notifier: Arc<crate::notify::Notifier>,
    /// The app's links to other runtimes, shared with its conversations.
    links: Arc<ark_interact::links::Links>,
    /// The chat windows show when it is held on another computer (its session); `None` when it
    /// is `current` (ADR 0052).
    held: Mutex<Option<String>>,
    /// The person's computers over SSH, when the app offers them (ADR 0052).
    computers: std::sync::OnceLock<Arc<crate::computers::Computers>>,
    /// Event names the app declared for its jobs: the only `ext` events a far computer's link
    /// may deliver to this window (`held_event`).
    job_events: std::sync::OnceLock<std::collections::HashSet<String>>,
    /// The app asked the runtime to pick a model when none is chosen (ADR 0142).
    pick_default: AtomicBool,
    /// Listeners serving with an account pairing: while any runs, the signed-in account lists
    /// this computer's computers and its team (ADR 0147).
    account_hubs: std::sync::atomic::AtomicUsize,
    /// The runtime this computer joined, as a place, while its dial lets this computer open
    /// streams there (ADR 0147).
    pub(crate) team_place: Mutex<Option<String>>,
    /// What `busy` said last, so `{kind: "busy", on}` goes out only when it changes.
    busy_on: Mutex<bool>,
    /// What this computer lends of its sign-ins to the runtime it joined (ADR 0149).
    lending: lend::Lending,
    /// What this runtime uses of the sign-ins the computers that joined it lend (ADR 0149).
    lender: std::sync::OnceLock<Arc<lend::HubLender>>,
    /// The person's agents on other computers, for this runtime's agents (ADR 0140).
    others: std::sync::OnceLock<Arc<reach::Others>>,
    /// Event streams each joined computer holds open now.
    member_events: Arc<Mutex<HashMap<String, usize>>>,
    /// What each joined computer opened through this runtime, as `(chat, kind, id)`: its
    /// Terminal, process and file events are its own to hear.
    member_opens: Mutex<HashMap<String, HashSet<Opened>>>,
    /// The Terminals and browsers the runtime this computer joined opened here: they close when
    /// this computer leaves.
    hub_opens: Mutex<HashSet<Opened>>,
    /// Answers to sends a joined computer made, by request, so a repeat runs nothing twice.
    pub(crate) member_sent: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<Value>>>>>,
    /// Secrets for the dial when the app keeps none of its own (the store's file).
    dial_secrets: Mutex<Option<Arc<dyn ark_sdk::prelude::ark_connect::Secrets>>>,
    /// Conversations of mirrored agents a client was shown: id -> (project here, agent).
    mirror_threads: Mutex<HashMap<String, (String, String)>>,
    /// When the agents of joined and reached computers were last read, and which places
    /// answered then (ADR 0139).
    adopted: tokio::sync::Mutex<Option<(std::time::Instant, Vec<String>)>>,
    /// What this runtime knows of held chats while they run.
    held_live: Mutex<HashMap<String, held::HeldLive>>,
    /// The plugins open in a window, by handle.
    plugins_open: Mutex<HashMap<String, plugins::Open>>,
    /// One follower of events per place that holds chats here, and whether it is following.
    #[allow(clippy::type_complexity)]
    relays: Mutex<
        HashMap<
            String,
            (
                tokio::task::JoinHandle<()>,
                tokio::sync::watch::Receiver<bool>,
            ),
        >,
    >,
}

#[derive(Debug)]
pub(crate) enum ClientMutationError {
    InvalidCounter,
    CounterConflict,
    CounterGap,
    AlreadyApplied,
    Unsupported,
    ModelUnavailable,
    ChatBusy,
    Restarting,
    Store(anyhow::Error),
}

#[derive(Debug)]
pub(crate) enum ClientChatCreateError {
    RequestConflict,
    ModelUnavailable,
    Store(anyhow::Error),
}

pub(crate) struct ClientResultFile {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) bytes: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum ClientResultError {
    ChatMissing,
    ResultMissing,
    TooLarge,
    Store(anyhow::Error),
}

const CLIENT_RESULT_COUNT: usize = 50;

impl From<anyhow::Error> for ClientResultError {
    fn from(error: anyhow::Error) -> Self {
        Self::Store(error)
    }
}

impl From<anyhow::Error> for ClientChatCreateError {
    fn from(error: anyhow::Error) -> Self {
        Self::Store(error)
    }
}

impl ClientChatCreateError {
    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::RequestConflict => {
                anyhow::anyhow!("that creation request belongs to another project")
            }
            Self::ModelUnavailable => anyhow::anyhow!("that model is unavailable"),
            Self::Store(error) => error,
        }
    }
}

pub(crate) struct PreparedModel {
    spec: String,
    router: ark_sdk::prelude::ark_runtime::ModelRouter,
}

fn client_model_providers(backends: Vec<ark_model::Backend>) -> Vec<ark_protocol::ModelProvider> {
    backends
        .into_iter()
        .filter(|backend| backend.ready && backend.provider != "mock")
        .filter_map(|backend| {
            let models: Vec<ark_protocol::ModelSummary> = if backend.model_options.is_empty() {
                backend
                    .models
                    .into_iter()
                    .filter(|id| ark_model::is_chat_model(id))
                    .map(|id| ark_protocol::ModelSummary {
                        spec: format!("{}:{id}", backend.provider),
                        title: id,
                        efforts: Vec::new(),
                        default_effort_id: None,
                    })
                    .collect()
            } else {
                backend
                    .model_options
                    .into_iter()
                    .filter(|model| model.chat)
                    .map(|model| ark_protocol::ModelSummary {
                        spec: format!("{}:{}", backend.provider, model.id),
                        title: model.label,
                        efforts: model
                            .efforts
                            .into_iter()
                            .map(|id| ark_protocol::ModelEffort {
                                title: id.clone(),
                                id,
                            })
                            .collect(),
                        default_effort_id: model.default_effort,
                    })
                    .collect()
            };
            (!models.is_empty()).then(|| ark_protocol::ModelProvider {
                connection_id: matches!(backend.provider.as_str(), "claude" | "codex")
                    .then(|| backend.provider.clone()),
                id: backend.provider,
                title: backend.label,
                models,
            })
        })
        .collect()
}

fn canonical_selection(
    providers: &[ark_protocol::ModelProvider],
    selection: &ark_protocol::ModelSelection,
) -> Option<String> {
    let model = providers
        .iter()
        .flat_map(|provider| &provider.models)
        .find(|model| model.spec == selection.spec)?;
    match selection.effort_id.as_deref() {
        Some(effort) if model.efforts.iter().any(|item| item.id == effort) => {
            Some(format!("{}@{effort}", model.spec))
        }
        Some(_) => None,
        None => Some(model.spec.clone()),
    }
}

fn requested_model_spec(selection: &ark_protocol::ModelSelection) -> String {
    match &selection.effort_id {
        Some(effort) => format!("{}@{effort}", selection.spec),
        None => selection.spec.clone(),
    }
}

fn selection_for_canonical(
    providers: &[ark_protocol::ModelProvider],
    canonical: &str,
) -> Option<ark_protocol::ModelSelection> {
    for provider in providers {
        for model in &provider.models {
            if canonical == model.spec {
                return Some(ark_protocol::ModelSelection {
                    spec: model.spec.clone(),
                    effort_id: None,
                });
            }
            if let Some(effort) = canonical.strip_prefix(&format!("{}@", model.spec)) {
                if model.efforts.iter().any(|item| item.id == effort) {
                    return Some(ark_protocol::ModelSelection {
                        spec: model.spec.clone(),
                        effort_id: Some(effort.to_string()),
                    });
                }
            }
        }
    }
    None
}

fn selection_display(
    providers: &[ark_protocol::ModelProvider],
    selection: &ark_protocol::ModelSelection,
) -> Option<String> {
    for provider in providers {
        let Some(model) = provider
            .models
            .iter()
            .find(|model| model.spec == selection.spec)
        else {
            continue;
        };
        let effort = match selection.effort_id.as_deref() {
            Some(id) => Some(
                model
                    .efforts
                    .iter()
                    .find(|effort| effort.id == id)?
                    .title
                    .as_str(),
            ),
            None => None,
        };
        return Some(match effort {
            Some(effort) => format!("{} · {} · {effort}", provider.title, model.title),
            None => format!("{} · {}", provider.title, model.title),
        });
    }
    None
}

impl From<anyhow::Error> for ClientMutationError {
    fn from(error: anyhow::Error) -> Self {
        Self::Store(error)
    }
}

/// What one resource operation works on, passed to the function that answers it.
struct ResourceCall {
    r: ResourceRef,
    kind: ResourceOperationKind,
    from_link: bool,
    project: Project,
    scope: ProjectId,
    workspace: std::path::PathBuf,
    input: Value,
}

/// A sign-in with a kept login is answered on this computer or by the person's own signed-in
/// client, never by another computer's hub or team (ADR 0179).
fn answered_here(class: Option<&str>) -> anyhow::Result<()> {
    anyhow::ensure!(
        !serving_peer() || !class.is_some_and(|c| c.starts_with(SIGN_IN_GRANT)),
        "a sign-in with a kept login is answered on this computer"
    );
    Ok(())
}

impl Host {
    fn dictation_owner(params: &Value) -> anyhow::Result<String> {
        let owner = params
            .get("_dictation_owner")
            .and_then(Value::as_str)
            .unwrap_or("");
        if owner.is_empty() {
            anyhow::bail!("dictation requires an authenticated client");
        }
        Ok(owner.to_string())
    }

    fn sweep_dictations(&self) {
        let limit = std::time::Duration::from_secs(10 * 60);
        self.dictations
            .lock()
            .unwrap()
            .retain(|_, upload| upload.touched.elapsed() < limit);
    }

    fn dictation_begin(&self, params: &Value) -> anyhow::Result<Value> {
        self.sweep_dictations();
        let owner = Self::dictation_owner(params)?;
        let Some(provider) = self.transcription.clone() else {
            anyhow::bail!("Dictation is not included in this app.");
        };
        let mut uploads = self.dictations.lock().unwrap();
        let id = begin_dictation_upload(&mut uploads, owner)?;
        drop(uploads);
        tokio::spawn(async move {
            let _ = provider.prepare().await;
        });
        Ok(
            json!({ "id": id, "runtime": ark_interact::held::runtime_id(&self.engine), "max_bytes": DICTATION_MAX, "chunk_bytes": DICTATION_CHUNK }),
        )
    }

    fn dictation_chunk(&self, params: &Value) -> anyhow::Result<Value> {
        let owner = Self::dictation_owner(params)?;
        let id = params.get("id").and_then(Value::as_str).unwrap_or("");
        let index = params
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX);
        let encoded = params.get("data").and_then(Value::as_str).unwrap_or("");
        let data = base64::engine::general_purpose::STANDARD.decode(encoded)?;
        let mut uploads = self.dictations.lock().unwrap();
        let upload = uploads
            .get_mut(id)
            .ok_or_else(|| anyhow::anyhow!("dictation expired"))?;
        let next = write_dictation_chunk(upload, &owner, index, &data)?;
        Ok(json!({ "next": next }))
    }

    fn dictation_cancel(&self, params: &Value) -> anyhow::Result<Value> {
        let owner = Self::dictation_owner(params)?;
        let id = params.get("id").and_then(Value::as_str).unwrap_or("");
        let mut uploads = self.dictations.lock().unwrap();
        if let Some(upload) = uploads.get(id) {
            if upload.owner != owner {
                anyhow::bail!("dictation belongs to another client");
            }
        }
        Ok(json!({ "cancelled": uploads.remove(id).is_some() }))
    }

    async fn dictation_finish(&self, params: &Value) -> anyhow::Result<Value> {
        let owner = Self::dictation_owner(params)?;
        let id = params.get("id").and_then(Value::as_str).unwrap_or("");
        let language = params
            .get("language")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut upload = self
            .dictations
            .lock()
            .unwrap()
            .remove(id)
            .ok_or_else(|| anyhow::anyhow!("dictation expired"))?;
        if upload.owner != owner {
            self.dictations
                .lock()
                .unwrap()
                .insert(id.to_string(), upload);
            anyhow::bail!("dictation belongs to another client");
        }
        if upload.bytes < 3_200 || upload.bytes % 2 != 0 {
            anyhow::bail!("the recording is empty or malformed");
        }
        let settled = upload.settled;
        let settled_text = std::mem::take(&mut upload.settled_text);
        let pcm = read_recording(&mut upload, settled)?;
        let provider = self
            .transcription
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Dictation is not included in this app."))?;
        provider.prepare().await?;
        let text = if settled == 0 {
            provider.transcribe(pcm, language).await?
        } else if pcm.is_empty() {
            String::new()
        } else {
            provider
                .segments(pcm, language)
                .await?
                .iter()
                .fold(String::new(), |all, segment| {
                    join_words(&all, &segment.text)
                })
        };
        Ok(json!({ "text": join_words(&settled_text, &text) }))
    }

    /// The words of the recording so far, while it goes on. Speech older than the last twelve
    /// seconds is settled and not read again, so each preview reads at most thirty seconds.
    /// A preview that cannot run now (another is under way, too little audio, the model not
    /// ready) answers the last text.
    async fn dictation_preview(&self, params: &Value) -> anyhow::Result<Value> {
        let owner = Self::dictation_owner(params)?;
        let id = params.get("id").and_then(Value::as_str).unwrap_or("");
        let language = params
            .get("language")
            .and_then(Value::as_str)
            .map(str::to_string);
        let provider = self
            .transcription
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Dictation is not included in this app."))?;
        let (pcm, window) = {
            let mut uploads = self.dictations.lock().unwrap();
            let upload = uploads
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("dictation expired"))?;
            if upload.owner != owner {
                anyhow::bail!("dictation belongs to another client");
            }
            upload.touched = std::time::Instant::now();
            let window = (upload.bytes / 2).saturating_sub(upload.settled);
            let ready = provider.state().status == crate::transcription::Status::Ready;
            if upload.previewing
                || !ready
                || !(PREVIEW_MIN_SAMPLES..=PREVIEW_MAX_SAMPLES).contains(&window)
            {
                return Ok(json!({ "text": upload.shown }));
            }
            upload.previewing = true;
            let settled = upload.settled;
            match read_recording(upload, settled) {
                Ok(pcm) => (pcm, window),
                Err(error) => {
                    upload.previewing = false;
                    return Err(error);
                }
            }
        };
        let _previewing = Previewing {
            uploads: &self.dictations,
            id: id.to_string(),
        };
        let segments = provider.segments(pcm, language).await?;
        let mut uploads = self.dictations.lock().unwrap();
        let Some(upload) = uploads.get_mut(id) else {
            return Ok(json!({ "text": "" }));
        };
        let window_ms = window as u64 * 1000 / 16_000;
        if window_ms >= SETTLE_AFTER_MS {
            let limit = window_ms - SETTLE_KEEP_MS;
            let count = segments
                .iter()
                .take_while(|segment| segment.end_ms <= limit)
                .count();
            // Speech that ended before the limit is settled. A window with no speech at all
            // (silence, music) moves forward as a whole, or it would outgrow what a preview reads.
            let settled_to = match segments[..count].last() {
                Some(last) => Some(last.end_ms),
                None if segments.is_empty() => Some(limit),
                None => None,
            };
            if let Some(end_ms) = settled_to {
                for segment in &segments[..count] {
                    upload.settled_text = join_words(&upload.settled_text, &segment.text);
                }
                upload.settled = (upload.settled + (end_ms * 16) as usize).min(upload.bytes / 2);
            }
            let tail = segments[count..]
                .iter()
                .fold(String::new(), |all, segment| {
                    join_words(&all, &segment.text)
                });
            upload.shown = join_words(&upload.settled_text, &tail);
        } else {
            let all = segments.iter().fold(String::new(), |all, segment| {
                join_words(&all, &segment.text)
            });
            upload.shown = join_words(&upload.settled_text, &all);
        }
        Ok(json!({ "text": upload.shown }))
    }

    /// Say in `ark.log` that the runtime closes, and why. Only the first call writes, so
    /// whoever knows better than [`stop`](Self::stop) calls it before.
    pub fn closing(&self, why: Closing) {
        let reason = match why {
            Closing::Update => "update",
            Closing::Quit => "quit",
            Closing::System => "system",
        };
        self.closed.call_once(|| {
            tracing::info!(target: "ark_lifecycle", version = %env!("CARGO_PKG_VERSION"), %reason, "runtime closed");
        });
    }

    /// The process is about to exit (SIGTERM, a deploy, the app quitting). Every run stops at its
    /// next safe point (`Engine::stop_soon`): a change under way finishes, nothing new starts.
    /// An agent's task is saved to continue in the next process; a chat's turn ends as
    /// cancelled. Waits up to `grace`; false when some run did not stop in time (its change, if
    /// any, then shows as cut short after the restart).
    pub async fn stop(&self, grace: std::time::Duration) -> bool {
        self.closing(Closing::Quit);
        self.engine.stop_soon();
        let settled = async {
            self.engine.runs_ended().await;
            // A run that stopped is saved as waiting for the next process just after.
            while self.orchs.list().iter().any(|o| {
                o.tasks()
                    .iter()
                    .any(|t| ark_interact::state_view::task(t.state).working)
            }) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let settled = tokio::time::timeout(grace, settled).await.is_ok();
        // Nothing an agent started outlives the runtime (ADR 0041).
        if let Some(p) = &self.processes {
            p.stop_all().await;
        }
        settled
    }

    /// Wrap an opened interaction. `approvals` is the receiving end of the channel approver
    /// the interaction was opened with. Must be called inside a tokio runtime.
    pub async fn new(
        mut ix: Interaction,
        approvals: mpsc::UnboundedReceiver<PendingApproval>,
        info: UiInfo,
        handlers: HashMap<String, Handler>,
        transcription: Option<Arc<dyn crate::transcription::TranscriptionProvider>>,
    ) -> Arc<Host> {
        // Agents schedules made for themselves, in stores from before the kind was kept: every
        // list reads the kind from the agent (ADR 0120 amendment).
        if let Err(error) =
            ark_interact::ark_orchestrate::mark_schedule_agents(&ix.ark().engine().store)
        {
            tracing::warn!(%error, "could not mark the agents schedules made");
        }
        // The workspace shows things beside the conversation; offer the model `present`.
        ix.set_presentation(true);
        ix.set_keys(
            [
                ("↩", "send"),
                ("⇧↩", "new line"),
                ("↩ while working", "send it into the running turn"),
                ("⌘↩ while working", "queue the message for after the turn"),
                ("esc", "stop the agent"),
                ("⌘K", "commands"),
                ("⌘N", "new session"),
                ("⌘B", "sidebar"),
                ("⌘\\", "side panel"),
            ]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        );
        // Uploads a client left more than a day ago (ADR 0030).
        crate::upload::sweep(ix.ark().shared_engine().store.root());
        let resource_subscribers = Arc::new(ResourceSubscribers::default());
        let host = Arc::new(Host {
            closed: std::sync::Once::new(),
            orch: Mutex::new(None),
            orchs: ix.orchestrators(),
            terminals: crate::terminal::Terminals::new(resource_subscribers.clone()),
            presence: Default::default(),
            resource_subscribers,
            file_snapshots: crate::file_snapshots::Snapshots::new(),
            project_resource_routes: Mutex::new(HashMap::new()),
            engine: ix.ark().shared_engine(),
            chat_skills: ix.ark().skill_names().to_vec(),
            caps: ark_interact::capabilities::Parts::of(ix.ark()),
            labels: ix.labels().clone(),
            commands: serde_json::to_value(ix.commands()).unwrap_or_default(),
            siblings: ix.siblings(),
            groups: Default::default(),
            computer: ix.ark().computer().cloned(),
            forwards: Default::default(),
            processes: ix.ark().processes().cloned(),
            browser: ix.ark().browser_service().cloned(),
            workers: ix.ark().workers().cloned(),
            notifier: Arc::new(crate::notify::Notifier::new(
                ix.ark().shared_engine(),
                ix.ark().connections().map(|c| c.secret_store()),
            )),
            links: ix.links().clone(),
            held: Mutex::new(None),
            held_live: Mutex::new(HashMap::new()),
            plugins_open: Mutex::new(HashMap::new()),
            relays: Mutex::new(HashMap::new()),
            current: Mutex::new(Conv::new(ix)),
            switching: tokio::sync::Mutex::new(()),
            client_mutations: tokio::sync::Mutex::new(()),
            background: Mutex::new(Vec::new()),
            addressed: Mutex::new(HashMap::new()),
            setup_terms: Mutex::new(Default::default()),
            worker_setup_terms: Mutex::new(Default::default()),
            placed_reads: Mutex::new(Default::default()),
            write_order: Default::default(),
            reading: Mutex::new(Default::default()),
            read_places: Mutex::new(Default::default()),
            planning: tokio::sync::Mutex::new(()),
            moving: Mutex::new(Default::default()),
            move_waits: Arc::default(),
            home_waits: Arc::default(),
            home_refused: Default::default(),
            worker_setup_owners: Mutex::new(Default::default()),
            copy_locks: Mutex::new(Default::default()),
            computers: Default::default(),
            job_events: Default::default(),
            pick_default: AtomicBool::new(false),
            team_lock: Default::default(),
            account_hubs: std::sync::atomic::AtomicUsize::new(0),
            team_place: Mutex::new(None),
            busy_on: Mutex::new(false),
            lending: lend::Lending::default(),
            lender: Default::default(),
            others: Default::default(),
            member_events: Arc::new(Mutex::new(HashMap::new())),
            member_opens: Mutex::new(HashMap::new()),
            hub_opens: Mutex::new(HashSet::new()),
            member_sent: Mutex::new(HashMap::new()),
            dial_secrets: Mutex::new(None),
            mirror_threads: Mutex::new(HashMap::new()),
            adopted: tokio::sync::Mutex::new(None),
            feed: Feed::new(),
            approvals: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            snapshot: Mutex::new(Snapshot::default()),
            handlers,
            transcription,
            dictations: Mutex::new(HashMap::new()),
            info,
        });
        host.refresh().await;
        let first = Arc::downgrade(&host.cur());
        tokio::spawn(forward_approvals(host.clone(), approvals, first));
        tokio::spawn(forward_attention(
            Arc::downgrade(&host),
            host.orchs.subscribe(),
        ));
        // What waited before this process started (kept questions, results) is looked at too.
        host.notify_soon();
        // A linked runtime's list changed: windows read it again.
        tokio::spawn(forward_links(Arc::downgrade(&host), host.links.subscribe()));
        tokio::spawn(resume_moves(
            Arc::downgrade(&host),
            host.links.subscribe(),
            host.move_waits.clone(),
        ));
        tokio::spawn(moving::keep_home(
            Arc::downgrade(&host),
            host.links.subscribe(),
            host.home_waits.clone(),
        ));
        // A joined computer's chat changed: phones following its agents read it again.
        tokio::spawn(forward_computer_news(
            Arc::downgrade(&host),
            host.links.subscribe_news(),
        ));
        tokio::spawn(forward_project_terminal_exits(
            Arc::downgrade(&host),
            host.feed.subscribe(),
        ));
        let weak = Arc::downgrade(&host);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                interval.tick().await;
                let Some(host) = weak.upgrade() else { break };
                host.sweep_dictations();
            }
        });
        // Chats held on other computers: their events, once their links are set.
        host.start_relays();
        if let Some(c) = &host.computer {
            tokio::spawn(forward_computer(Arc::downgrade(&host), c.watch()));
            tokio::spawn(forward_computer_activity(
                Arc::downgrade(&host),
                c.watch_activity(),
            ));
            tokio::spawn(forward_computer_hazard(
                Arc::downgrade(&host),
                c.watch_message_status(),
            ));
        }
        if let Some(p) = &host.processes {
            tokio::spawn(forward_processes(Arc::downgrade(&host), p.subscribe()));
        }
        host
    }

    /// Who uses the screen, as a window shows it: `{owner, who, session}`: `who` is the agent's
    /// name, or ARK for a chat (`session` says which); null when nobody does.
    fn computer_user(&self) -> Value {
        let Some(owner) = self.computer.as_ref().and_then(|c| c.holder()) else {
            return Value::Null;
        };
        match owner.strip_prefix("session:") {
            Some(id) => json!({ "owner": owner, "who": "ARK", "session": id }),
            None => {
                let who = owner.rsplit('/').next().unwrap_or(&owner).to_string();
                json!({ "owner": owner, "who": who, "session": null })
            }
        }
    }

    fn computer_hazard(&self) -> Value {
        match &self.computer {
            Some(computer) => match computer.message_status() {
                Ok(status) => json!(status),
                Err(error) => json!({"error":error}),
            },
            None => Value::Null,
        }
    }

    /// The conversation windows show.
    fn cur(&self) -> Arc<Conv> {
        self.current.lock().unwrap().clone()
    }

    /// Whether windows show `conv`: not while they show a chat held elsewhere.
    fn is_current(&self, conv: &Arc<Conv>) -> bool {
        self.held.lock().unwrap().is_none() && Arc::ptr_eq(&self.cur(), conv)
    }

    /// The live conversation of `session`: the current one or one working in the background.
    fn conv_of(&self, session: &str) -> Option<Arc<Conv>> {
        let cur = self.cur();
        if cur.session() == session {
            return Some(cur);
        }
        let bg = self
            .background
            .lock()
            .unwrap()
            .iter()
            .find(|c| c.session() == session)
            .cloned();
        bg.or_else(|| self.addressed.lock().unwrap().get(session).cloned())
    }

    /// The conversation a request names (`session`), else the current one.
    fn conv_for(&self, params: &Value) -> Arc<Conv> {
        params["session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .and_then(|s| self.conv_of(s))
            .unwrap_or_else(|| self.cur())
    }

    /// Every conversation running a turn now, the current one first.
    fn working(&self) -> Vec<Value> {
        let mut v = self.working_here();
        v.extend(self.held_working());
        v
    }

    /// The conversations running a turn on this computer.
    fn working_here(&self) -> Vec<Value> {
        let cur = self.cur();
        let mut v: Vec<Value> = cur.working().into_iter().collect();
        let bg: Vec<Arc<Conv>> = self.background.lock().unwrap().clone();
        v.extend(bg.iter().filter_map(|c| c.working()));
        // A chat held for another runtime that is also current or in the background is listed once.
        let shown = |c: &Arc<Conv>| Arc::ptr_eq(c, &cur) || bg.iter().any(|b| Arc::ptr_eq(b, c));
        let addressed: Vec<Arc<Conv>> = self.addressed.lock().unwrap().values().cloned().collect();
        v.extend(
            addressed
                .iter()
                .filter(|c| !shown(c))
                .filter_map(|c| c.working()),
        );
        v
    }

    /// Whether this computer works now: a chat runs a turn, an agent's task runs, or it lends
    /// a model call. An app keeps the computer awake while it does; `{kind: "busy", on}` says
    /// when it changes.
    pub fn busy(&self) -> bool {
        !self.working_here().is_empty()
            || self.lending.active()
            || self.orchs.list().iter().any(|o| {
                o.tasks()
                    .iter()
                    .any(|t| ark_interact::state_view::task(t.state).working)
            })
    }

    fn emit_busy(&self) {
        let mut last = self.busy_on.lock().unwrap();
        let on = self.busy();
        if std::mem::replace(&mut *last, on) != on {
            self.emit(json!({ "kind": "busy", "on": on }));
        }
    }

    /// Files of a project changed without a tool call (a restore, files added): open views and
    /// lists read them again.
    fn files_changed(&self, project: &ProjectId, paths: &[String]) {
        let references: HashMap<ResourceLocation, ResourceRef> = self
            .resource_subscribers
            .aliases(ResourceKind::File, project.as_str(), "*")
            .into_iter()
            .chain(paths.iter().flat_map(|path| {
                self.resource_subscribers
                    .aliases(ResourceKind::File, project.as_str(), path)
            }))
            .map(|reference| (reference.location.clone(), reference))
            .collect();
        for reference in references.into_values() {
            self.emit(json!({ "kind": "files_changed", "project": project.as_str(), "paths": paths, "session": reference.location.session, "ref": reference }));
        }
    }

    fn emit_working(&self) {
        self.emit(json!({ "kind": "working", "working": self.working() }));
        self.emit_busy();
    }

    /// A new live conversation (session `session`, or a new one in `project`), with its own
    /// approval questions.
    fn open_sibling(
        self: &Arc<Self>,
        session: Option<&str>,
        project: &ProjectId,
    ) -> anyhow::Result<Arc<Conv>> {
        let (approver, rx) = ark_interact::ChannelApprover::channel();
        let ix = self.siblings.open(session, project, Arc::new(approver))?;
        let conv = Conv::new(ix);
        tokio::spawn(forward_approvals(self.clone(), rx, Arc::downgrade(&conv)));
        Ok(conv)
    }

    fn open_new_sibling(
        self: &Arc<Self>,
        session: SessionId,
        project: &ProjectId,
    ) -> anyhow::Result<Arc<Conv>> {
        let (approver, rx) = ark_interact::ChannelApprover::channel();
        let ix = self
            .siblings
            .open_new(session, project, Arc::new(approver))?;
        let conv = Conv::new(ix);
        tokio::spawn(forward_approvals(self.clone(), rx, Arc::downgrade(&conv)));
        Ok(conv)
    }

    fn open_new_sibling_model(
        self: &Arc<Self>,
        session: SessionId,
        project: &ProjectId,
        prepared: PreparedModel,
    ) -> anyhow::Result<Arc<Conv>> {
        let (approver, rx) = ark_interact::ChannelApprover::channel();
        let ix = self.siblings.open_new_model(
            session,
            project,
            prepared.spec,
            prepared.router,
            Arc::new(approver),
        )?;
        let conv = Conv::new(ix);
        tokio::spawn(forward_approvals(self.clone(), rx, Arc::downgrade(&conv)));
        Ok(conv)
    }

    /// Every event from now on, each with a `seq` one higher than the last.
    /// Whether agents may use this machine's screen (the Computer).
    pub fn uses_computer(&self) -> bool {
        self.computer.is_some()
    }

    /// Take the screen back from Computer without going through the current page.
    /// Native overlays and the menu bar use this even while another app is in front.
    pub fn computer_stop(&self) -> Option<String> {
        self.computer
            .as_ref()
            .and_then(|computer| computer.take_back())
    }

    /// Remember the foreground app for Ambient Desktop only while this window shows a chat
    /// running here. A held SSH or Cloud chat never samples this computer.
    pub fn remember_front_app(&self) -> Result<Option<String>, String> {
        if self.shown_held().is_some() {
            return Ok(None);
        }
        match &self.computer {
            Some(computer) => computer.remember_front_app(),
            None => Ok(None),
        }
    }

    /// The runtime-owned Computer switch and volatile app-name projection.
    pub fn computer_context(&self) -> Option<ark_sdk::prelude::ark_computer::ComputerContext> {
        self.computer.as_ref().map(|computer| computer.context())
    }

    /// Re-read a message draft after the person has checked the app themselves.
    pub async fn computer_check(&self) -> Result<Value, String> {
        let computer = self
            .computer
            .as_ref()
            .ok_or_else(|| "this app does not use the computer".to_string())?;
        serde_json::to_value(computer.check_message_again().await?)
            .map_err(|error| error.to_string())
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.feed.subscribe()
    }

    pub(crate) fn client_event_replay(&self, after: u64) -> Option<Vec<Value>> {
        self.feed.replay_after(after)
    }

    pub(crate) fn client_terminal_ref(
        &self,
        owner: &str,
        handle: &str,
        generation: &str,
    ) -> anyhow::Result<ResourceRef> {
        let routes = self.project_resource_routes.lock().unwrap();
        let kept = routes
            .get(handle)
            .ok_or_else(|| anyhow::anyhow!("that project Terminal route ended"))?;
        anyhow::ensure!(
            kept.owner.as_deref() == Some(owner),
            "that project Terminal belongs to another device"
        );
        anyhow::ensure!(
            kept.generation == generation,
            "that project Terminal generation changed"
        );
        anyhow::ensure!(
            !kept.terminal.is_empty(),
            "that project Terminal did not open"
        );
        Ok(self.project_route_ref(handle, &kept.runtime, &kept.local_project, &kept.terminal))
    }

    pub(crate) fn client_owns_terminal(&self, owner: &str, handle: &str) -> bool {
        self.project_resource_routes
            .lock()
            .unwrap()
            .get(handle)
            .is_some_and(|route| route.owner.as_deref() == Some(owner))
    }

    pub(crate) fn forget_client_terminal_routes(&self, owner: &str) {
        let references = {
            let routes = self.project_resource_routes.lock().unwrap();
            routes
                .iter()
                .filter(|(_, route)| route.owner.as_deref() == Some(owner))
                .map(|(handle, route)| {
                    self.project_route_ref(
                        handle,
                        &route.runtime,
                        &route.local_project,
                        &route.terminal,
                    )
                })
                .collect::<Vec<_>>()
        };
        self.project_resource_routes
            .lock()
            .unwrap()
            .retain(|_, route| route.owner.as_deref() != Some(owner));
        for reference in references {
            self.resource_subscribers.unsubscribe(&reference);
        }
    }

    pub(crate) fn client_mutation_counter(&self, device: &str, epoch: &str) -> anyhow::Result<u64> {
        let id = format!("{device}:{epoch}");
        Ok(self
            .engine
            .store
            .get_record("client_mutation_highwater", &id)?
            .and_then(|value| value["counter"].as_str()?.parse().ok())
            .unwrap_or(0))
    }

    pub(crate) async fn apply_client_mutation(
        self: &Arc<Self>,
        device: &str,
        request: &ark_protocol::MutationRequest,
    ) -> Result<ark_protocol::MutationReceipt, ClientMutationError> {
        match request.operation.as_str() {
            "project.create" | "agent.create" if self.valid_client_creation(request) => {}
            "chat.send" if client_ops::valid_send(&request.input) => {}
            operation if self.valid_client_op(operation, &request.input) => {}
            "attention.answer" if request.input["choiceId"].as_str().is_some() => {}
            "agent.conversation.start"
                if self.agent_conversations_enabled()
                    && ["project", "agent"]
                        .iter()
                        .all(|key| request.input[key].as_str().is_some_and(|v| !v.is_empty())) => {}
            "chat.model"
                if serde_json::from_value::<ark_protocol::ChatModelInput>(
                    request.input.clone(),
                )
                .is_ok() => {}
            "project.create"
            | "agent.create"
            | "agent.conversation.start"
            | "chat.send"
            | "chat.model"
            | "attention.answer" => return Err(ClientMutationError::Unsupported),
            _ => return Err(ClientMutationError::Unsupported),
        }
        let _admitted = ark_interact::ark_orchestrate::admission()
            .enter()
            .ok_or(ClientMutationError::Restarting)?;
        let _serial = self.client_mutations.lock().await;
        let counter = request
            .counter
            .as_str()
            .parse::<u64>()
            .map_err(|_| ClientMutationError::InvalidCounter)?;
        let record_id = format!("{device}:{}:{counter}", request.epoch);

        let existing = self
            .engine
            .store
            .get_record("client_mutation", &record_id)
            .map_err(|error| ClientMutationError::Store(error.into()))?;
        let mut prepared_model = None;
        let mut record = if let Some(record) = existing {
            let same = record["operation"] == request.operation
                && record["target"] == request.target
                && record["inputDigest"] == request.input_digest;
            if !same {
                return Err(ClientMutationError::CounterConflict);
            }
            let receipt: ark_protocol::MutationReceipt =
                serde_json::from_value(record["receipt"].clone())
                    .map_err(|error| ClientMutationError::Store(error.into()))?;
            if receipt.status != "accepted" {
                return Ok(receipt);
            }
            record
        } else {
            if request.operation == "agent.create" {
                let project = self
                    .engine
                    .store
                    .get_project(&ProjectId(request.target.clone()))
                    .map_err(|e| ClientMutationError::Store(e.into()))?;
                if !self.agent_conversations_enabled()
                    || !project.is_some_and(|p| p.parent.is_none())
                {
                    return Err(ClientMutationError::Unsupported);
                }
            }
            if request.operation == "chat.send" {
                let regular_session = match self.client_agent(&request.target) {
                    Ok(Some(_)) => false,
                    Ok(None) => self
                        .engine
                        .store
                        .get_session(&request.target)
                        .map_err(|error| ClientMutationError::Store(error.into()))?
                        .is_some(),
                    Err(error) if error.is::<agent_conversations::AgentUnavailable>() => false,
                    Err(error) => return Err(ClientMutationError::Store(error)),
                };
                if regular_session
                    && !self
                        .client_has_work_binding(&request.target)
                        .map_err(ClientMutationError::Store)?
                {
                    let conv = self
                        .chat_conv(&request.target, "", true)
                        .await
                        .map_err(|_| ClientMutationError::ModelUnavailable)?;
                    if !conv.is_running() && !conv.ix.lock().await.selected_model_ready() {
                        return Err(ClientMutationError::ModelUnavailable);
                    }
                }
            }
            if request.operation == "chat.model" {
                let input: ark_protocol::ChatModelInput =
                    serde_json::from_value(request.input.clone())
                        .map_err(|_| ClientMutationError::Unsupported)?;
                if let Some(agent) = self
                    .client_agent(&request.target)
                    .map_err(ClientMutationError::Store)?
                {
                    if agent.agent.state != ark_interact::ark_orchestrate::AgentState::Idle {
                        return Err(ClientMutationError::ChatBusy);
                    }
                } else {
                    let conv = self
                        .chat_conv(&request.target, "", false)
                        .await
                        .map_err(|_| ClientMutationError::ModelUnavailable)?;
                    if conv.is_running() {
                        return Err(ClientMutationError::ChatBusy);
                    }
                }
                prepared_model = Some(
                    self.prepare_client_model(&input.model)
                        .await
                        .map_err(|_| ClientMutationError::ModelUnavailable)?,
                );
            }
            let highwater = self.client_mutation_counter(device, &request.epoch)?;
            if highwater > 0 {
                let pending_id = format!("{device}:{}:{highwater}", request.epoch);
                let pending = self
                    .engine
                    .store
                    .get_record("client_mutation", &pending_id)
                    .map_err(|error| ClientMutationError::Store(error.into()))?;
                if pending
                    .as_ref()
                    .and_then(|record| record["receipt"]["status"].as_str())
                    == Some("accepted")
                {
                    return Err(ClientMutationError::CounterGap);
                }
            }
            if counter <= highwater {
                return Err(ClientMutationError::AlreadyApplied);
            }
            if counter != highwater.saturating_add(1) {
                return Err(ClientMutationError::CounterGap);
            }

            let accepted_at = time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .map_err(|error| ClientMutationError::Store(error.into()))?;
            let receipt = ark_protocol::MutationReceipt {
                resource_id: None,
                id: uuid::Uuid::new_v4().to_string(),
                status: "accepted".into(),
                accepted_at,
                display: "Accepted".into(),
            };
            let record = json!({
                "device": device,
                "epoch": request.epoch,
                "counter": request.counter.as_str(),
                "operation": request.operation,
                "target": request.target,
                "inputDigest": request.input_digest,
                "input": request.input,
                "receipt": receipt,
            });
            let highwater = json!({ "counter": request.counter.as_str() });
            self.engine
                .store
                .put_records(&[
                    ("client_mutation", &record_id, device, &record),
                    (
                        "client_mutation_highwater",
                        &format!("{device}:{}", request.epoch),
                        device,
                        &highwater,
                    ),
                ])
                .map_err(|error| ClientMutationError::Store(error.into()))?;
            record
        };

        let mut resource_id = None;
        // What a command answered: a receipt says it instead of a fixed line.
        let mut said = None;
        let (status, display) = match request.operation.as_str() {
            "project.create" | "agent.create" => {
                let result = self.apply_client_creation(&record_id, request).await?;
                resource_id = result.2;
                (result.0, result.1)
            }
            "chat.send" => {
                self.apply_client_send(&record_id, device, request, &mut record)
                    .await?
            }
            "agent.conversation.start" => {
                let result = self
                    .apply_client_conversation_start(&record_id, device, request, &mut record)
                    .await?;
                resource_id = result.2;
                (result.0, result.1)
            }
            "agent.command" => {
                let (status, text) = self
                    .client_agent_command(&request.target, &request.input)
                    .await?;
                said = Some(text);
                (status, "")
            }
            operation if client_ops::is_client_op(operation) => {
                self.apply_client_op(request).await?
            }
            "attention.answer" => {
                let id = request
                    .target
                    .parse::<u64>()
                    .map(Value::from)
                    .unwrap_or_else(|_| Value::String(request.target.clone()));
                match self
                    .call(
                        "approve",
                        json!({ "id": id, "decision": request.input["choiceId"] }),
                    )
                    .await
                {
                    Ok(_) => ("completed", "Recorded"),
                    Err(error)
                        if error.chain().any(|cause| {
                            cause.is::<ark_store::StoreError>()
                                || cause.is::<serde_json::Error>()
                                || cause
                                    .downcast_ref::<ark_interact::ark_orchestrate::OrchError>()
                                    .is_some_and(|error| {
                                        matches!(
                                            error,
                                            ark_interact::ark_orchestrate::OrchError::Store(_)
                                                | ark_interact::ark_orchestrate::OrchError::Json(_)
                                        )
                                    })
                        }) =>
                    {
                        return Err(ClientMutationError::Store(error))
                    }
                    Err(error) => {
                        tracing::info!(%error, "approval answer was no longer applicable");
                        ("no_longer_applicable", "Nothing changed")
                    }
                }
            }
            "chat.model" => {
                let input: ark_protocol::ChatModelInput =
                    serde_json::from_value(request.input.clone())
                        .map_err(|_| ClientMutationError::Unsupported)?;
                if let Some(effect) = self
                    .engine
                    .store
                    .get_record("orch_model_change", &record_id)
                    .map_err(|e| ClientMutationError::Store(e.into()))?
                {
                    let expected_target = format!(
                        "agent:{}:{}",
                        effect["project"].as_str().unwrap_or_default(),
                        effect["agent"].as_str().unwrap_or_default()
                    );
                    if effect["model"] != requested_model_spec(&input.model)
                        || (request.target.starts_with("agent:")
                            && request.target != expected_target)
                    {
                        return Err(ClientMutationError::CounterConflict);
                    }
                    ("completed", "Model changed")
                } else if let Some(entry) = self
                    .client_agent(&request.target)
                    .map_err(ClientMutationError::Store)?
                {
                    let done = self
                        .apply_client_agent_model(&entry, &input.model, &record_id)
                        .await?;
                    // The chat the person changed it in: a thread names itself, the agent's own
                    // address means its default chat.
                    let chat = if request.target.starts_with("agent:") {
                        entry.agent.session.clone()
                    } else {
                        Some(request.target.clone())
                    };
                    if let (("completed", _), Some(chat)) = (done, chat) {
                        self.learn_model_change(&chat, &requested_model_spec(&input.model));
                    }
                    done
                } else {
                    let requested_model = requested_model_spec(&input.model);
                    let already_applied = self
                        .engine
                        .store
                        .get_session(&request.target)
                        .map_err(|error| ClientMutationError::Store(error.into()))?
                        .is_some_and(|session| {
                            session["model"].as_str() == Some(requested_model.as_str())
                        });
                    if already_applied {
                        ("completed", "Model changed")
                    } else {
                        if prepared_model.is_none() {
                            prepared_model = self.prepare_client_model(&input.model).await.ok();
                        }
                        match prepared_model {
                            None => ("refused", "That model is no longer available"),
                            Some(prepared) => {
                                let _quiet = self.switching.lock().await;
                                match self.chat_conv(&request.target, "", false).await {
                                    Err(_) => ("refused", "That chat is no longer available"),
                                    Ok(conv) if conv.is_running() => {
                                        ("refused", "Wait for this reply to finish")
                                    }
                                    Ok(conv) => {
                                        let mut ix = conv.ix.lock().await;
                                        match ix.select_model(prepared.spec, prepared.router) {
                                            Ok(_) => {
                                                conv.note(&ix);
                                                self.learn_model_change(
                                                    &request.target,
                                                    &requested_model,
                                                );
                                                ("completed", "Model changed")
                                            }
                                            Err(_) => {
                                                ("refused", "That model could not be changed")
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => unreachable!("operations were validated before acceptance"),
        };
        let mut receipt: ark_protocol::MutationReceipt =
            serde_json::from_value(record["receipt"].clone())
                .map_err(|error| ClientMutationError::Store(error.into()))?;
        receipt.resource_id = resource_id;
        receipt.status = status.into();
        receipt.display = said.unwrap_or_else(|| display.into());
        record["receipt"] = serde_json::to_value(&receipt)
            .map_err(|error| ClientMutationError::Store(error.into()))?;
        self.engine
            .store
            .put_record("client_mutation", &record_id, device, &record)
            .map_err(|error| ClientMutationError::Store(error.into()))?;
        Ok(receipt)
    }

    async fn apply_client_send(
        self: &Arc<Self>,
        record_id: &str,
        device: &str,
        request: &ark_protocol::MutationRequest,
        record: &mut Value,
    ) -> Result<(&'static str, &'static str), ClientMutationError> {
        let upload = request.input["uploadId"].as_str();
        if upload.is_some()
            && (self.client_mirror_chat(&request.target).is_some()
                || self
                    .client_has_work_binding(&request.target)
                    .map_err(ClientMutationError::Store)?)
        {
            return Ok(("refused", "Files cannot be added to this chat from here"));
        }
        if let Some(result) = self
            .apply_client_work_send(record_id, device, request, record)
            .await?
        {
            return Ok(result);
        }
        // An agent of a computer that joined this runtime (ADR 0139): a person's turn there,
        // once per mutation (a retry finds the same task).
        if let Some((placed, chat)) = self.client_mirror_chat(&request.target) {
            let body = request.input["body"].as_str().unwrap_or_default();
            let thread = (!request.target.starts_with("agent:")).then_some(request.target.as_str());
            return match self
                .client_mirror_send(&placed, &chat, thread, body, record_id)
                .await
            {
                Ok(_) => Ok(("completed", "Sent")),
                Err(error) => {
                    tracing::info!(%error, place = %chat.place, "a client's message did not reach its computer");
                    Ok(("no_longer_applicable", "Its computer is not answering"))
                }
            };
        }
        match self.client_agent(&request.target) {
            Ok(Some(agent)) => {
                return self
                    .apply_client_agent_send(record_id, device, request, record, agent)
                    .await
            }
            Ok(None) => {}
            Err(error) if error.is::<agent_conversations::AgentUnavailable>() => {
                return Ok(("no_longer_applicable", "Nothing changed"))
            }
            Err(error) => return Err(ClientMutationError::Store(error)),
        }
        // With files, the sent text and pictures are kept in the record: a retry sends the same.
        let mut body = record["effect"]["body"]
            .as_str()
            .or_else(|| request.input["body"].as_str())
            .unwrap_or_default()
            .to_string();
        let mut images = record["effect"]["images"].clone();
        if let Some(index) = record["effect"]["turnIndex"].as_u64() {
            let turns = self
                .engine
                .store
                .list_session_turns(&request.target, None)
                .map_err(|error| ClientMutationError::Store(error.into()))?;
            if turns.iter().any(|turn| {
                turn["index"].as_u64() == Some(index)
                    && turn["input"].as_str() == Some(body.as_str())
            }) {
                return Ok(("completed", "Sent"));
            }
        }

        // Queued before: waiting still, or it has started its turn (ADR 0143).
        if record["effect"]["queued"].as_bool() == Some(true) {
            return match self.is_queued(&request.target, record_id) {
                Ok(true) => Ok(("accepted", "Queued")),
                Ok(false) => Ok(("completed", "Sent")),
                Err(error) => Err(ClientMutationError::Store(error)),
            };
        }
        let _quiet = self.switching.lock().await;
        let Ok(conv) = self.chat_conv(&request.target, "", true).await else {
            return Ok(("no_longer_applicable", "Nothing changed"));
        };
        // A running turn takes it next (ADR 0143); it was answered "accepted" and dropped.
        if conv.is_running() || !self.queue_empty(&request.target) {
            if upload.is_some() {
                return Ok(("refused", "Send files when this reply finishes"));
            }
            return self
                .client_queue_send(record_id, device, conv, &body, record)
                .await;
        }
        if !conv.ix.lock().await.selected_model_ready() {
            return Err(ClientMutationError::ModelUnavailable);
        }
        let turn_index = self
            .engine
            .store
            .get_session(&request.target)
            .map_err(|error| ClientMutationError::Store(error.into()))?
            .and_then(|session| session["turn_count"].as_u64())
            .ok_or_else(|| ClientMutationError::Store(anyhow::anyhow!("chat has no turn count")))?;
        if let Some(expected) = record["effect"]["turnIndex"].as_u64() {
            if expected != turn_index {
                return Ok(("no_longer_applicable", "Nothing changed"));
            }
        } else {
            if let Some(upload) = upload {
                let (root, _) = conv
                    .ix
                    .lock()
                    .await
                    .workspace()
                    .map_err(ClientMutationError::Store)?;
                let project = conv.ix.lock().await.project().id.clone();
                let attached = match self.client_attach(device, upload, &project, root, &body) {
                    Ok(attached) => attached,
                    Err(refused) => return Ok(("refused", refused)),
                };
                body = attached.body;
                images = json!(attached.images);
                record["effect"] =
                    json!({ "turnIndex": turn_index, "body": body, "images": images });
            } else {
                record["effect"] = json!({ "turnIndex": turn_index });
            }
            self.engine
                .store
                .put_record("client_mutation", record_id, device, record)
                .map_err(|error| ClientMutationError::Store(error.into()))?;
        }
        let message = send::Message {
            text: body.clone(),
            ask: true,
            model: String::new(),
            mode: None,
            images,
            request: Some(record_id.to_string()),
            queue: true,
        };
        match self.send_message(conv.clone(), message).await {
            Ok(send::Sent::Started) => {}
            Ok(send::Sent::Queued) => {
                return self
                    .client_queue_send(record_id, device, conv, &body, record)
                    .await
            }
            Err(_) => return Ok(("no_longer_applicable", "Nothing changed")),
        }
        for _ in 0..100 {
            let turns = self
                .engine
                .store
                .list_session_turns(&request.target, Some(1))
                .map_err(|error| ClientMutationError::Store(error.into()))?;
            if turns.iter().any(|turn| {
                turn["index"].as_u64() == Some(turn_index)
                    && turn["input"].as_str() == Some(body.as_str())
            }) {
                return Ok(("completed", "Sent"));
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        Ok(("accepted", "Accepted"))
    }

    /// The phone's message waits for the chat's running turn. It is queued first, with the
    /// record id as its request id, then the receipt is marked queued: a crash in between
    /// finds no mark, and the retry or the restart queues it again, which the request id makes
    /// a no-op while it waits. The receipt reads "accepted" until the message started its turn.
    async fn client_queue_send(
        self: &Arc<Self>,
        record_id: &str,
        device: &str,
        conv: Arc<Conv>,
        body: &str,
        record: &mut Value,
    ) -> Result<(&'static str, &'static str), ClientMutationError> {
        let message = send::Message {
            text: body.to_string(),
            ask: true,
            model: String::new(),
            mode: None,
            images: Value::Null,
            request: Some(record_id.to_string()),
            queue: true,
        };
        let session = conv.session();
        if self.send_message(conv, message).await.is_err() {
            return Ok(("no_longer_applicable", "Nothing changed"));
        }
        record["effect"] = json!({ "queued": true });
        self.engine
            .store
            .put_record("client_mutation", record_id, device, record)
            .map_err(|error| ClientMutationError::Store(error.into()))?;
        match self.is_queued(&session, record_id) {
            Ok(true) => Ok(("accepted", "Queued")),
            Ok(false) => Ok(("completed", "Sent")),
            Err(error) => Err(ClientMutationError::Store(error)),
        }
    }

    fn queue_empty(&self, session: &str) -> bool {
        !matches!(self.is_any_queued(session), Ok(true))
    }

    pub(crate) async fn resume_client_mutations(self: &Arc<Self>) -> anyhow::Result<()> {
        for record in self.engine.store.list_records("client_mutation", None)? {
            if record["receipt"]["status"].as_str() != Some("accepted") {
                continue;
            }
            let Some(device) = record["device"].as_str() else {
                continue;
            };
            let request = ark_protocol::MutationRequest {
                epoch: record["epoch"].as_str().unwrap_or_default().to_string(),
                counter: ark_protocol::DecimalString::new(
                    record["counter"].as_str().unwrap_or_default(),
                )
                .map_err(anyhow::Error::msg)?,
                operation: record["operation"].as_str().unwrap_or_default().to_string(),
                target: record["target"].as_str().unwrap_or_default().to_string(),
                input_digest: record["inputDigest"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                input: record["input"].clone(),
            };
            let _ = self.apply_client_mutation(device, &request).await;
        }
        Ok(())
    }

    pub fn emitter(&self) -> Emitter {
        Emitter {
            feed: self.feed.clone(),
            asked: None,
        }
    }

    /// An emitter for work a call on `reference` starts: its events name that resource.
    fn emitter_for(&self, reference: &ResourceRef) -> Emitter {
        Emitter {
            asked: Some(Box::new(reference.clone())),
            ..self.emitter()
        }
    }

    /// Tells every window, the phone and a joined computer that what `sessions` answers about
    /// this chat changed. Call it after the change is stored.
    pub(crate) fn chat_changed(&self, session: &str) {
        self.emit(json!({ "kind": "sessions", "session": session }));
    }

    pub(crate) fn emit(&self, v: Value) {
        self.feed.send(v);
    }

    /// Whether the conversation windows show is running a turn.
    pub fn is_running(&self) -> bool {
        self.cur().is_running()
    }

    /// The window opened `chat` while an agent worked in it: what the agent wrote is shown now.
    async fn catch_up(self: Arc<Self>, chat: String) {
        let Some(conv) = self.conv_of(&chat) else {
            return;
        };
        let mut ix = conv.ix.lock().await;
        if ix.session().id().as_str() == chat
            && self.read_again(&conv, &mut ix)
            && self.is_current(&conv)
        {
            self.refresh_with(&ix).await;
            self.seen();
        }
    }

    /// Whether `conv` was behind what is stored; windows that show it read it again.
    fn read_again(&self, conv: &Arc<Conv>, ix: &mut Interaction) -> bool {
        match ix.catch_up() {
            Ok(false) => false,
            Ok(true) => {
                conv.note(ix);
                self.emit(json!({ "kind": "resync" }));
                true
            }
            Err(error) => {
                tracing::warn!(%error, "a chat was not read again");
                false
            }
        }
    }

    /// Rebuild the cached views from the current interaction (call while it is free).
    async fn refresh(&self) {
        let conv = self.cur();
        let ix = conv.ix.lock().await;
        self.refresh_with(&ix).await;
    }

    /// Call with the current conversation's interaction.
    async fn refresh_with(&self, ix: &Interaction) {
        self.cur().note(ix);
        if ix.take_marked() {
            self.emit(json!({ "kind": "attention" }));
        }
        self.follow_orchestrator(ix.orchestrator());
        let context = ix.context_view().await.ok();
        let kept_out = ix.kept_out().unwrap_or_default();
        let mut s = self.snapshot.lock().unwrap();
        s.usage = Some(ix.usage_view());
        s.context = context;
        s.kept_out = kept_out;
        s.project = Some(ix.project().clone());
    }

    /// The graph, each agent with `doing`: what it does now in words, as the terminal's
    /// `/agents` shows it (`ark_interact::orchestration::doing`).
    fn graph_with_doing(&self, g: &ark_interact::ark_orchestrate::Graph) -> anyhow::Result<Value> {
        let mut v = serde_json::to_value(g)?;
        if let Some(agents) = v["agents"].as_array_mut() {
            for (a, node) in agents.iter_mut().zip(&g.agents) {
                a["doing"] = json!(ark_interact::orchestration::doing(g, node, &self.labels));
            }
        }
        Ok(v)
    }

    /// What a phone's Home Screen shows for the app (`/manifest.webmanifest`): its name, its
    /// accent, its logo when it has one (ADR 0047).
    pub(crate) fn manifest(&self, name: &str) -> Value {
        let mut icons = Vec::new();
        if let Some(logo) = &self.info.logo {
            icons.push(json!({ "src": logo, "sizes": "any" }));
        }
        json!({
            "name": name,
            "short_name": name,
            "start_url": "/",
            "scope": "/",
            "display": "standalone",
            "theme_color": self.info.accent.clone().unwrap_or_else(|| "#ffffff".into()),
            "background_color": "#ffffff",
            "icons": icons,
        })
    }

    pub(crate) fn engine_for_client(&self) -> &Arc<Engine> {
        &self.engine
    }

    #[cfg(test)]
    pub(crate) fn engine_for_tests(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// Offer the person's own computers over SSH (`ArkUi::computers`): the ones added before are
    /// reached again.
    pub(crate) fn use_job_events(&self, names: Vec<String>) {
        let _ = self.job_events.set(names.into_iter().collect());
    }

    pub(crate) fn use_computers(
        self: &Arc<Self>,
        setup: crate::computers::ComputerSetup,
        keep: Vec<(String, String, String)>,
    ) {
        let c = crate::computers::Computers::new(setup, self.engine.clone(), self.links.clone());
        // What the app kept before (a server by address): a computer from now on.
        for (name, url, token) in keep {
            if let Err(e) = c.keep_address(&name, &url, &token) {
                tracing::warn!("computer {name}: {e:#}");
            }
        }
        c.start();
        let lender = lend::HubLender::new(self.links.clone(), c.clone());
        let lent: Arc<dyn ark_sdk::prelude::ark_model::lent::Lender> = lender.clone();
        ark_sdk::prelude::ark_model::lent::register(&lent);
        let _ = self.lender.set(lender);
        let _ = self.computers.set(c);
    }

    /// This runtime's agents reach the person's agents on other computers also through the
    /// runtime it joined, when it joined one (ADR 0140).
    pub(crate) fn use_others(self: &Arc<Self>, store: &std::path::Path) {
        self.others().set_hub(crate::dial::HubOthers {
            store: store.to_path_buf(),
            secrets: self.dial_secrets(),
        });
    }

    /// A place for one more event stream of the joined computer `computer`: at most
    /// [`MEMBER_EVENTS`], so one computer cannot take the places of the page and the phones.
    pub(crate) fn member_event_slot(&self, computer: &str) -> Option<MemberEventSlot> {
        let mut held = self.member_events.lock().unwrap();
        let n = held.entry(computer.to_string()).or_default();
        if *n >= MEMBER_EVENTS {
            return None;
        }
        *n += 1;
        Some(MemberEventSlot {
            held: self.member_events.clone(),
            computer: computer.to_string(),
        })
    }

    /// Note that a listener with an account pairing serves this host, until the guard drops.
    pub(crate) fn account_hub_guard(self: &Arc<Self>) -> AccountHubGuard {
        self.account_hubs
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        AccountHubGuard(self.clone())
    }

    /// Where this runtime keeps its store.
    #[cfg(feature = "desktop")]
    pub(crate) fn store_root(&self) -> std::path::PathBuf {
        self.engine.store.root().to_path_buf()
    }

    /// The person's computers, when the app offers them.
    pub(crate) fn computers_handle(&self) -> Option<Arc<crate::computers::Computers>> {
        self.computers.get().cloned()
    }

    /// The computers that joined this runtime and the runtime this one joined: they take no new
    /// chat here, and what they ask is answered once or not at all (`hub_scope`).
    pub(crate) fn joined_places(&self) -> Vec<String> {
        self.computers_handle()
            .map(|c| c.dial_names())
            .unwrap_or_default()
            .into_iter()
            .chain(self.team_place.lock().unwrap().clone())
            .collect()
    }

    /// What a person calls this computer (ADR 0052, places).
    pub(crate) fn here_name() -> &'static str {
        if cfg!(target_os = "macos") {
            "This Mac"
        } else {
            "This computer"
        }
    }

    /// The person's other computers as linked, each with how it is: where a new chat can run.
    pub(crate) fn other_places(&self) -> Vec<ark_interact::links::Shown> {
        let joined = self.joined_places();
        self.links()
            .shown()
            .into_iter()
            .filter(|l| !joined.contains(&l.name))
            .collect()
    }

    /// The questions of `joined_places` offer once or no.
    pub(crate) fn once_or_no_from_joined(&self, items: &mut [ark_interact::attention::Item]) {
        let joined = self.joined_places();
        for item in items
            .iter_mut()
            .filter(|i| i.runtime.as_ref().is_some_and(|r| joined.contains(r)))
        {
            crate::hub_scope::once_or_no(&mut item.choices);
        }
    }

    /// The other runtimes whose items this one shows too (ADR 0043 step 4). The app sets them
    /// (`Links::set`, `ArkUi::link`): the people who reach this runtime act on those as its owner.
    pub fn links(&self) -> Arc<ark_interact::links::Links> {
        self.links.clone()
    }

    /// What waits for the person now, as notices for their devices: the attention list (any
    /// project) and the questions chats ask while their turns wait (ADR 0047).
    fn notices(&self) -> Vec<ark_interact::attention::Notice> {
        let mut out: Vec<_> = ark_interact::attention::list(&self.engine, &self.labels)
            .iter()
            .map(ark_interact::attention::notice)
            .collect();
        let local: Vec<Value> = self
            .approvals
            .lock()
            .unwrap()
            .values()
            .map(|(shown, _)| shown.clone())
            .collect();
        // What waits on the computers that joined this runtime (ADR 0140): a request that
        // ended there, a question an agent there asks. A phone paired here is told, as for
        // this runtime's own. Computers linked over SSH or by address keep their own devices.
        let joined = self
            .computers_handle()
            .map(|c| c.dial_names())
            .unwrap_or_default();
        out.extend(
            self.links
                .items()
                .iter()
                .filter(|i| i.runtime.as_ref().is_some_and(|r| joined.contains(r)))
                .map(ark_interact::attention::notice),
        );
        for shown in local.iter().chain(self.held_questions().iter()) {
            // An agent's question is the list's (its task keeps it).
            if !shown["request"]["agent"].is_null() {
                continue;
            }
            let Some(session) = shown["session"].as_str() else {
                continue;
            };
            let chat = shown["chat"].as_str().unwrap_or("a chat");
            let at_ms = shown["asked_ms"].as_u64().unwrap_or(0);
            let words = format!(
                "{} {}",
                shown["title"].as_str().unwrap_or(""),
                shown["line"].as_str().unwrap_or("")
            );
            out.push(ark_interact::attention::Notice {
                id: format!("chat:{session}:{at_ms}"),
                title: ark_interact::fmt::clip(chat, 60),
                body: ark_interact::fmt::clip(words.trim(), 140),
                tag: format!("chat:{session}"),
                urgent: true,
                at_ms,
            });
        }
        out
    }

    /// Something may wait for the person: their devices hear of it once it has waited a while.
    pub(crate) fn notify_soon(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        self.notifier.soon(Arc::new(move || {
            me.upgrade().map(|h| h.notices()).unwrap_or_default()
        }));
    }

    /// Turns phone notifications on: this runtime posts content-free events to the relay at
    /// `origin` (an `https` host with no path) for phones registered under the account route
    /// `route_id`. Push is on only for the [`ClientListener`](crate::ClientListener) whose
    /// route id is `route_id` (`ClientListener::route_id` or `AccountPairing`); any other
    /// listener keeps it off. Calling it again replaces the relay and route, and registrations
    /// made for another route are dropped on the next look. Each registration lasts as long as
    /// the relay and the phone agreed (at most 90 days); there is no other setting.
    pub fn set_native_push_relay(&self, origin: &str, route_id: &str) -> anyhow::Result<()> {
        self.notifier.native.configure(origin, route_id)
    }

    /// Turns phone notifications off again, for example when the person signs out. Nothing is
    /// sent and no listener advertises `push.native` until the relay is set again.
    pub fn clear_native_push_relay(&self) {
        self.notifier.native.clear();
    }

    pub(crate) fn native_push_resolution(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<ark_protocol::NativePushResolution> {
        let found = self.notifier.native.resolve(owner, id)?;
        let mut response = ark_protocol::NativePushResolution {
            attention_id: id.into(),
            state: "resolved".into(),
            chat_id: None,
            item_id: None,
        };
        if let Some((notice, chat)) = found {
            if let Some(chat) = chat {
                if self.engine.store.get_session(&chat)?.is_some() {
                    response.chat_id = Some(chat);
                }
            }
            if self.notices().iter().any(|n| n.id == notice) {
                response.state = "current".into();
                response.item_id = Some(notice.clone());
                if response.chat_id.is_none() {
                    response.chat_id = ark_interact::attention::list(&self.engine, &self.labels)
                        .into_iter()
                        .find(|item| item.id == notice)
                        .and_then(|item| item.chat);
                }
            } else if response.chat_id.is_some() {
                response.state = "chat".into();
            }
        }
        Ok(response)
    }

    /// The project an agent's task works in (`{id, name}`), so its question can say where it
    /// comes from when the window shows another project.
    fn task_project(&self, task: Option<&str>) -> Value {
        let Some(task) = task else { return Value::Null };
        self.orchs
            .list()
            .into_iter()
            .find(|o| o.task(task).is_some())
            .map(|o| json!({ "id": o.project().id, "name": o.project().name }))
            .unwrap_or(Value::Null)
    }

    /// The headline of a question: an agent asks under the title the person gave it.
    fn approval_headline(&self, request: &ApprovalRequest) -> String {
        ark_interact::approval_title_as(request, self.asker(request).map(|a| a.shown).as_deref())
    }

    /// The agent behind a question. Only its name is known when no open project holds the task
    /// (a question kept from before a restart).
    fn asker(&self, request: &ApprovalRequest) -> Option<Asker> {
        let agent = request.agent.as_deref()?;
        let known = request.task.as_deref().and_then(|task| {
            self.orchs
                .list()
                .into_iter()
                .find(|o| o.task(task).is_some())
                .and_then(|o| o.agent(agent))
        });
        Some(Asker {
            name: agent.to_string(),
            shown: known.as_ref().map_or(agent, |a| a.spec.shown()).to_string(),
            look: known.map(|a| a.spec.look).unwrap_or_default(),
        })
    }

    /// Questions tasks keep whose run is not waiting live in this process (it restarted), in
    /// the shape `hello` lists questions. Their id is the question's.
    fn kept_questions(&self, live: &[Value]) -> Vec<Value> {
        let asked_live = |task: &str| live.iter().any(|q| q["request"]["task"] == json!(task));
        self.orchs
            .list()
            .iter()
            .flat_map(|o| {
                let p = o.project();
                let project = json!({ "id": p.id, "name": p.name });
                o.questions().into_iter().map(move |t| (t, project.clone()))
            })
            .filter(|(t, _)| !asked_live(&t.id))
            .filter_map(|(t, project)| {
                let q = t.question?;
                Some(json!({
                    "id": q.id,
                    "request": q.request,
                    "line": self.labels.approval_line(&q.request),
                    "title": self.approval_headline(&q.request),
                    "choices": ark_interact::approval_choices(&q.request),
                    "session": Value::Null,
                    "chat": Value::Null,
                    "project": project,
                }))
            })
            .collect()
    }

    /// Forward the events of the interaction's orchestrator (it changes with the project).
    fn follow_orchestrator(&self, current: Option<&Orchestrator>) {
        let mut orch = self.orch.lock().unwrap();
        let same = match (&*orch, current) {
            (Some((a, _)), Some(b)) => a.project().id == b.project().id,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some((_, task)) = orch.take() {
            task.abort();
        }
        if let Some(o) = current {
            let task = tokio::spawn(forward_orchestration(
                self.feed.clone(),
                self.labels.clone(),
                o.subscribe(),
            ));
            *orch = Some((o.clone(), task));
        }
    }

    async fn resource_orchestrator(
        self: &Arc<Self>,
        reference: &ResourceRef,
    ) -> anyhow::Result<Orchestrator> {
        let conv = self
            .chat_conv(&reference.location.session, "", true)
            .await?;
        let orchestrator = conv.about.lock().unwrap().orch.clone();
        orchestrator.ok_or_else(|| anyhow::anyhow!("this app runs a single agent"))
    }

    /// A command typed in an agent's chat: the reply to draw there. Nothing reaches the model
    /// and nothing is stored as a message.
    async fn agent_command(
        self: &Arc<Self>,
        r: &ResourceRef,
        input: Value,
    ) -> anyhow::Result<Value> {
        let call: AgentCommandCall = serde_json::from_value(input)?;
        let o = self.resource_orchestrator(r).await?;
        let reply = self
            .command_in_chat(&o, call)
            .await?
            .map_err(|why| anyhow::anyhow!(why))?;
        Ok(serde_json::to_value(reply)?)
    }

    /// Run one command in an agent's chat. The inner error is a refusal, in words for a person.
    async fn command_in_chat(
        self: &Arc<Self>,
        o: &Orchestrator,
        call: AgentCommandCall,
    ) -> anyhow::Result<Result<Reply, &'static str>> {
        let agent = o
            .agent(&call.agent)
            .ok_or_else(|| anyhow::anyhow!("there is no agent `{}` here", call.agent))?;
        let top = o.project().id.clone();
        let reply = match call.command {
            AgentCommand::Skills => Reply::report(ark_interact::skills::agent_report(
                &self.engine,
                &top,
                &agent.spec.skills,
            )),
            AgentCommand::Compact => {
                let chat = match call.chat {
                    AgentChat::First => agent.session.clone(),
                    AgentChat::New => None,
                    AgentChat::Id(id) => Some(id),
                };
                let Some(chat) = chat else {
                    return Ok(Ok(Reply::report(Report::new().note("This chat is empty."))));
                };
                let Some(scope) = ark_interact::ark_orchestrate::agent_chat_scope(
                    &self.engine,
                    top.as_str(),
                    &chat,
                )?
                .filter(|scope| scope.as_str() == agent.scope) else {
                    return Ok(Err("That is not a chat of this agent."));
                };
                // A turn saves the chat when it ends, over what compaction wrote.
                if o.threads(&call.agent)?
                    .iter()
                    .any(|t| t.id == chat && t.running.is_some())
                {
                    return Ok(Err("This chat is at work. Try again when it is done."));
                }
                // Read from the store now: a conversation kept open here may be behind it.
                let conv = self.open_sibling(Some(&chat), &scope)?;
                let mut ix = conv.ix.lock().await;
                ix.execute("/compact").await
            }
        };
        Ok(Ok(reply))
    }

    /// What a request asks of an agent's folder: a full path sets it, `null` goes back to the
    /// project's, and an absent `path` clears it only when `absent_clears` (the older call).
    pub(super) fn folder_change(
        path: Option<&Value>,
        absent_clears: bool,
    ) -> anyhow::Result<Option<Option<&str>>> {
        match path {
            None if absent_clears => Ok(Some(None)),
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(Value::String(p)) => {
                anyhow::ensure!(
                    std::path::Path::new(p).is_absolute(),
                    "give the folder's full path, starting with /"
                );
                Ok(Some(Some(p.as_str())))
            }
            Some(_) => anyhow::bail!("the folder is a path, or null for the project's"),
        }
    }

    /// An agent's folder on this computer. `change`: `Some(Some(path))` sets it, `Some(None)`
    /// goes back to the project's, `None` only reads it.
    pub(super) fn agent_folder_of(
        &self,
        o: &Orchestrator,
        agent: &str,
        change: Option<Option<&str>>,
    ) -> anyhow::Result<Value> {
        let record = o
            .agents()
            .into_iter()
            .find(|a| a.name == agent)
            .ok_or_else(|| anyhow::anyhow!("no agent `{agent}` in `{}`", o.project().id))?;
        let scope = ProjectId(record.scope);
        match change {
            Some(Some(path)) => {
                self.engine
                    .set_workspace(&scope, std::path::Path::new(path))?;
            }
            Some(None) => {
                let mut p = self
                    .engine
                    .store
                    .get_project(&scope)?
                    .ok_or_else(|| anyhow::anyhow!("`{agent}` has no context"))?;
                p.workspace = None;
                self.engine.store.put_project(&p)?;
            }
            None => {}
        }
        let own = self
            .engine
            .store
            .get_project(&scope)?
            .and_then(|p| p.workspace)
            .is_some();
        Ok(json!({ "folder": self.engine.workspace_dir(&scope)?, "own_folder": own }))
    }

    /// A project of another computer only names it here: its agents are made there (ADR 0161).
    fn ensure_made_here(&self, orchestrator: &Orchestrator) -> anyhow::Result<()> {
        anyhow::ensure!(
            !ark_interact::held::is_mirror(&self.engine, orchestrator.project().id.as_str()),
            "this project is on another computer: make the agent there"
        );
        Ok(())
    }

    async fn control_on(
        &self,
        orchestrator: &Orchestrator,
        control: Control,
    ) -> anyhow::Result<ControlOutcome> {
        if matches!(control, Control::Spawn(_)) {
            self.ensure_made_here(orchestrator)?;
        }
        ark_interact::orchestration::control(orchestrator, control).await
    }

    /// The app's saved API keys, when it keeps connections.
    async fn model_account_call(&self, method: &str, params: &Value) -> anyhow::Result<Value> {
        let s = |key: &str| params[key].as_str().unwrap_or_default().trim().to_string();
        match method {
            "model_accounts" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("This computer cannot save accounts."))?;
                Ok(serde_json::to_value(keys.accounts.list()?)?)
            }
            "model_account_add" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("This computer cannot save accounts."))?;
                Ok(serde_json::to_value(
                    keys.add_account(&s("provider"), &s("request"), &s("name"), &s("key"))
                        .await?,
                )?)
            }
            "model_account_key" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("This computer cannot save accounts."))?;
                let id = s("account");
                let account = keys.accounts.find(&id)?;
                anyhow::ensure!(
                    ark_interact::ark_sdk::prelude::ark_model::Cli::of(&account.provider).is_none(),
                    "Use Sign in for this account."
                );
                let key = s("key");
                keys.validate_account_key(&account.provider, &key).await?;
                keys.accounts.begin_reconnect(&id)?;
                ark_interact::ark_sdk::prelude::ark_model::usage::forget_account(&id);
                anyhow::ensure!(
                    ark_interact::ark_sdk::prelude::ark_model::accounts::active(&id) == 0,
                    "This account is finishing a request. Try again when it finishes."
                );
                Ok(serde_json::to_value(keys.accounts.replace_key(&id, &key)?)?)
            }
            "model_account_rename" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("This computer cannot save accounts."))?;
                Ok(serde_json::to_value(
                    keys.accounts.rename(&s("account"), &s("name"))?,
                )?)
            }
            "model_account_reconnect" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("This computer cannot save accounts."))?;
                let id = s("account");
                keys.accounts.begin_reconnect(&id)?;
                ark_interact::ark_sdk::prelude::ark_model::usage::forget_account(&id);
                anyhow::ensure!(
                    ark_interact::ark_sdk::prelude::ark_model::accounts::active(&id) == 0,
                    "This account is busy. Try again when its request finishes."
                );
                ark_interact::ark_sdk::prelude::ark_model::accounts::stop_processes(&id).await?;
                Ok(serde_json::to_value(keys.accounts.find(&id)?)?)
            }
            "model_account_remove" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("This computer cannot save accounts."))?;
                let id = s("account");
                let account = keys.accounts.begin_remove(&id)?;
                anyhow::ensure!(
                    ark_interact::ark_sdk::prelude::ark_model::accounts::active(&id) == 0,
                    "This account is finishing a request. Retry removal when it finishes."
                );
                ark_interact::ark_sdk::prelude::ark_model::accounts::stop_processes(&id).await?;
                account.logout().await?;
                keys.accounts.finish_remove(&id)?;
                ark_interact::ark_sdk::prelude::ark_model::usage::forget_account(&id);
                Ok(json!({}))
            }
            "model_account_usage" => {
                use ark_interact::ark_sdk::prelude::ark_model;
                let id = s("account");
                let account = if id.contains('~') {
                    Some(
                        ark_model::accounts::get(&id)?
                            .ok_or_else(|| anyhow::anyhow!("This account was removed."))?,
                    )
                } else {
                    None
                };
                anyhow::ensure!(
                    ark_model::accounts::provider(&id) == "codex",
                    "This provider reports usage while it works."
                );
                ark_model::cli::refresh_codex_usage(account.as_ref()).await?;
                Ok(serde_json::to_value(ark_model::usage::usage_of(&id))?)
            }
            _ => anyhow::bail!("Unknown account action"),
        }
    }

    async fn connected_calendar(&self, from: &str, to: &str) -> anyhow::Result<Value> {
        use ark_sdk::prelude::ark_connect::ConnectError;
        const READ: std::time::Duration = std::time::Duration::from_secs(15);
        let Some(connections) = self.caps.connections.as_ref() else {
            return Ok(json!({ "state": "unavailable", "events": [] }));
        };
        let read = connections.calendar_events(from, to);
        match tokio::time::timeout(READ, read).await {
            Ok(Ok(events)) => Ok(json!({ "state": "ready", "events": events })),
            Ok(Err(ConnectError::NotConnected(_))) => {
                let offered = connections
                    .catalog()
                    .capability_of("calendar.events")
                    .and_then(|cap| {
                        Some((
                            cap,
                            connections.catalog().provider(cap.provider.as_deref()?)?,
                        ))
                    })
                    .filter(|(_, provider)| provider.oauth.client_id().is_some());
                Ok(match offered {
                    Some((cap, provider)) => json!({
                        "state": "connect", "capability": cap.id, "provider": provider.label, "events": [],
                    }),
                    None => json!({ "state": "unavailable", "events": [] }),
                })
            }
            Ok(Err(e)) => Err(e.into()),
            Err(_) => anyhow::bail!("the calendar did not answer in time"),
        }
    }

    fn api_keys(&self) -> Option<ark_interact::ark_sdk::prelude::ark_connect::ApiKeys> {
        self.caps.connections.as_ref().map(|c| c.api_keys().clone())
    }

    fn project(&self) -> anyhow::Result<Project> {
        self.snapshot
            .lock()
            .unwrap()
            .project
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no project"))
    }

    fn session_id(&self) -> String {
        self.cur().session()
    }

    fn summary(&self) -> Value {
        let cur = self.cur();
        let mut v = cur.about.lock().unwrap().summary.clone();
        v["running"] = json!(cur.is_running());
        v["location"] = json!(self.location_of(&cur));
        v
    }

    fn location_of(&self, conv: &Arc<Conv>) -> ResourceLocation {
        let about = conv.about.lock().unwrap();
        ResourceLocation {
            runtime: ark_interact::held::runtime_id(&self.engine),
            project: about.project.clone(),
            session: about.session.clone(),
        }
    }

    /// Resolve a resource without changing the chat any window shows.
    fn resource_project(&self, r: &ResourceRef) -> anyhow::Result<Project> {
        let here = ark_interact::held::runtime_id(&self.engine);
        anyhow::ensure!(
            r.location.runtime == here,
            "that resource belongs to another runtime"
        );
        if let ResourceAuthority::Project { route } = &r.authority {
            anyhow::ensure!(
                r.kind == ResourceKind::Terminal,
                "that project route is not a Terminal"
            );
            anyhow::ensure!(
                r.location.session.is_empty(),
                "a project route cannot name a chat"
            );
            let routes = self.project_resource_routes.lock().unwrap();
            let kept = routes
                .get(route)
                .ok_or_else(|| anyhow::anyhow!("that project Terminal route ended"))?;
            anyhow::ensure!(
                kept.runtime == here,
                "that route belongs to another runtime"
            );
            anyhow::ensure!(
                kept.local_project == r.location.project,
                "that route belongs to another project"
            );
            anyhow::ensure!(
                kept.kind == r.kind,
                "that route belongs to another resource kind"
            );
            if !kept.terminal.is_empty() || !r.id.is_empty() {
                anyhow::ensure!(
                    kept.terminal == r.id,
                    "that route belongs to another Terminal"
                );
            }
            drop(routes);
            let project = r.location.project.clone();
            return self
                .engine
                .store
                .get_project(&ProjectId(project.clone()))?
                .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"));
        }
        anyhow::ensure!(
            !r.location.session.is_empty(),
            "the resource has no opening chat"
        );
        let project = if let Some(conv) = self.conv_of(&r.location.session) {
            conv.about.lock().unwrap().project.clone()
        } else {
            self.engine
                .store
                .get_session(&r.location.session)?
                .and_then(|v| v["project"].as_str().map(str::to_string))
                .ok_or_else(|| anyhow::anyhow!("there is no chat `{}` here", r.location.session))?
        };
        anyhow::ensure!(
            project == r.location.project
                || (r.kind == ResourceKind::File && self.agent_chat_scope(r)?.is_some()),
            "the resource's project does not match its chat"
        );
        self.engine
            .store
            .get_project(&ProjectId(r.location.project.clone()))?
            .ok_or_else(|| anyhow::anyhow!("there is no project `{}` here", r.location.project))
    }

    /// The scope of the agent whose chat `r` is opened from (ADR 0124), when the location
    /// names a chat of an agent of its own project. The page sends a chat, never a path.
    fn agent_chat_scope(&self, r: &ResourceRef) -> anyhow::Result<Option<ProjectId>> {
        if r.location.session.is_empty() {
            return Ok(None);
        }
        Ok(ark_interact::ark_orchestrate::agent_chat_scope(
            &self.engine,
            &r.location.project,
            &r.location.session,
        )?)
    }

    /// The project whose folder, files and file watchers `r` is about: the agent's own scope
    /// for a file resource opened from an agent's chat, else `project`.
    fn resource_scope(&self, r: &ResourceRef, project: &Project) -> anyhow::Result<ProjectId> {
        if r.kind != ResourceKind::File {
            return Ok(project.id.clone());
        }
        Ok(self
            .agent_chat_scope(r)?
            .unwrap_or_else(|| project.id.clone()))
    }

    fn resource_execution_project(&self, r: &ResourceRef) -> anyhow::Result<ProjectId> {
        let project = self.resource_project(r)?;
        if r.location.session.is_empty() {
            return Ok(project.id);
        }
        let session =
            ark_sdk::prelude::ark_runtime::Session::open(&self.engine, &r.location.session)?
                .ok_or_else(|| anyhow::anyhow!("the opening conversation is unavailable"))?;
        Ok(session.execution_project(&self.engine)?)
    }

    fn resource_path<'a>(&self, r: &'a ResourceRef, input: &'a Value) -> &'a str {
        if r.id.is_empty() {
            input["path"].as_str().unwrap_or("")
        } else {
            &r.id
        }
    }

    fn scoped_upload(&self, r: &ResourceRef, input: &Value) -> String {
        use sha2::Digest as _;

        let identity = format!(
            "{}-{}-{}",
            r.location.runtime,
            r.location.session,
            input["upload"].as_str().unwrap_or("")
        );
        format!("{:x}", sha2::Sha256::digest(identity.as_bytes()))
    }

    fn project_route_ref(
        &self,
        route: &str,
        runtime: &str,
        project: &str,
        terminal: &str,
    ) -> ResourceRef {
        ResourceRef {
            location: ResourceLocation {
                runtime: runtime.to_string(),
                project: project.to_string(),
                session: String::new(),
            },
            kind: ResourceKind::Terminal,
            id: terminal.to_string(),
            authority: ResourceAuthority::Project {
                route: route.to_string(),
            },
        }
    }

    fn end_project_terminal_routes(&self, runtime: &str, project: &str, terminal: &str) {
        let routed: Vec<(ResourceRef, Option<String>)> = self
            .project_resource_routes
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, kept)| {
                kept.runtime == runtime
                    && kept.local_project == project
                    && kept.kind == ResourceKind::Terminal
                    && kept.terminal == terminal
            })
            .map(|(route, kept)| {
                (
                    self.project_route_ref(
                        route,
                        &kept.runtime,
                        &kept.local_project,
                        &kept.terminal,
                    ),
                    kept.owner.clone(),
                )
            })
            .collect();
        let aliases = self
            .resource_subscribers
            .aliases(ResourceKind::Terminal, project, terminal);
        let mut references: HashMap<ResourceRef, Option<String>> = aliases
            .into_iter()
            .map(|reference| (reference, None))
            .collect();
        references.extend(routed);
        for (reference, owner) in references {
            self.feed.send(json!({
                "kind": "term",
                "session": reference.location.session,
                "ref": reference,
                "exit": true,
                "_client_owner": owner,
            }));
        }
        self.project_resource_routes
            .lock()
            .unwrap()
            .retain(|_, kept| {
                kept.runtime != runtime
                    || kept.local_project != project
                    || kept.kind != ResourceKind::Terminal
                    || kept.terminal != terminal
            });
        self.resource_subscribers
            .remove_resource(ResourceKind::Terminal, project, terminal);
    }

    /// The context of `agent`, a live agent of top project `project` on this runtime; `None` for
    /// no name, or a name this runtime does not run there (a placed or mirrored agent).
    fn local_agent_project(
        &self,
        project: &Project,
        agent: &str,
    ) -> anyhow::Result<Option<Project>> {
        if agent.is_empty() || project.parent.is_some() {
            return Ok(None);
        }
        let Some(record) = self
            .siblings
            .project_orchestrator(&project.id)?
            .agents()
            .into_iter()
            .find(|a| {
                a.name == agent && a.state != ark_interact::ark_orchestrate::AgentState::Terminated
            })
        else {
            return Ok(None);
        };
        Ok(self.engine.store.get_project(&ProjectId(record.scope))?)
    }

    /// Open a project's shell without opening or changing a chat (ADR 0060).
    async fn project_terminal_open(self: &Arc<Self>, params: &Value) -> anyhow::Result<Value> {
        let project_id = params["project"].as_str().unwrap_or("");
        let project = self
            .engine
            .store
            .get_project(&ProjectId(project_id.to_string()))?
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project_id}` here"))?;
        let place = params["place"].as_str().unwrap_or("");
        // An agent of this computer works here: its shell opens here, in its own folder when it
        // has one, also in a project that mirrors another computer's.
        let name = params["agent"].as_str().unwrap_or("");
        let agent = match place {
            "" => self.local_agent_project(&project, name)?,
            _ => None,
        };
        let here_agent = agent.is_some();
        let project = agent.filter(|p| p.workspace.is_some()).unwrap_or(project);
        // An agent of another computer: that computer opens the shell in the agent's own
        // folder. One that does not know the field opens the project's.
        let far_agent = if place.is_empty() { "" } else { name };
        // A project that mirrors a joined computer's has its folder there: the shell opens on
        // that computer through its anchor chat, never a copy here and never a shell on this
        // runtime.
        let anchor = ark_interact::held::list(&self.engine, None)
            .into_iter()
            .find(|c| c.mirror && c.project == project.id.as_str());
        anyhow::ensure!(
            !here_agent || anchor.is_none(),
            "choose a folder for {name} first"
        );
        if let Some(anchor) = anchor {
            anyhow::ensure!(
                place.is_empty() || place == anchor.place,
                "that project lives on {}",
                anchor.place
            );
            return Box::pin(self.mirror_terminal_open(&project, &anchor, params)).await;
        }
        // Where nobody can choose a folder (a work root), the project has its own.
        if self.engine.work_root().is_some() {
            self.engine.ensure_workspace(&project.id)?;
        } else {
            anyhow::ensure!(
                project.workspace.is_some(),
                "choose a folder for this project first"
            );
        }
        let route = uuid::Uuid::new_v4().simple().to_string();
        let here = ark_interact::held::runtime_id(&self.engine);
        let operation = ResourceOperation {
            kind: ResourceOperationKind::TerminalOpen,
            input: json!({
                "cols": params["cols"],
                "rows": params["rows"],
                "agent": far_agent,
            }),
        };

        if place.is_empty() {
            let reference = self.project_route_ref(&route, &here, project.id.as_str(), "");
            self.project_resource_routes.lock().unwrap().insert(
                route.clone(),
                ProjectResourceRoute {
                    source_project: project.id.as_str().to_string(),
                    local_project: project.id.as_str().to_string(),
                    runtime: here,
                    place: None,
                    kind: ResourceKind::Terminal,
                    terminal: String::new(),
                    origin: None,
                    owner: params["_client_owner"].as_str().map(str::to_string),
                    generation: String::new(),
                    next_write: 1,
                    anchor: None,
                },
            );
            return match self.resource_call(reference, operation, false).await {
                Ok(mut value) => {
                    if let Some(kept) = self.project_resource_routes.lock().unwrap().get_mut(&route)
                    {
                        kept.generation = value["generation"].as_str().unwrap_or("").to_string();
                    }
                    value["place"] = json!(params["here"].as_str().unwrap_or("This computer"));
                    value["project"] = json!({ "id": project.id, "name": project.name });
                    Ok(value)
                }
                Err(error) => {
                    self.project_resource_routes.lock().unwrap().remove(&route);
                    Err(error)
                }
            };
        }

        let shown = self
            .links
            .shown()
            .into_iter()
            .find(|candidate| candidate.name == place)
            .ok_or_else(|| anyhow::anyhow!("{place} is not set up here"))?;
        anyhow::ensure!(
            shown.state == ark_interact::links::State::Ok,
            "{place} is not answering"
        );
        anyhow::ensure!(shown.project_terminal, "update ARK on {place}");
        let runtime = self
            .links
            .runtime_id(place)
            .ok_or_else(|| anyhow::anyhow!("update ARK on {place}"))?;
        self.ensure_relay(place).await;
        let sent = self
            .copy_send(place, &project, params["big"].as_bool().unwrap_or(false))
            .await?;
        if !sent["ask"].is_null() || sent["busy"] == true {
            return Ok(sent);
        }
        let mut identity = self.origin(place, &project);
        let state = self
            .links
            .chat(place, "copy_state", identity.clone())
            .await?;
        let remote_project = state["project"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("{place} did not identify the project copy"))?;
        let reference = self.project_route_ref(&route, &runtime, remote_project, "");
        identity["ref"] = serde_json::to_value(&reference)?;
        identity["operation"] = serde_json::to_value(&operation)?;
        let mut value = self
            .links
            .chat(place, "project_resource_open", identity)
            .await?;
        let opened_ref: ResourceRef = serde_json::from_value(value["ref"].clone())?;
        anyhow::ensure!(
            opened_ref.location.runtime == runtime,
            "{place} returned another runtime"
        );
        anyhow::ensure!(
            opened_ref.location.project == remote_project,
            "{place} returned another project"
        );
        anyhow::ensure!(
            opened_ref.kind == ResourceKind::Terminal,
            "{place} returned another resource"
        );
        anyhow::ensure!(
            opened_ref.authority == reference.authority,
            "{place} returned another route"
        );
        self.project_resource_routes.lock().unwrap().insert(
            route.clone(),
            ProjectResourceRoute {
                source_project: project.id.as_str().to_string(),
                local_project: remote_project.to_string(),
                runtime,
                place: Some(place.to_string()),
                kind: ResourceKind::Terminal,
                terminal: opened_ref.id.clone(),
                origin: None,
                owner: params["_client_owner"].as_str().map(str::to_string),
                generation: value["generation"].as_str().unwrap_or("").to_string(),
                next_write: 1,
                anchor: None,
            },
        );
        value["place"] = json!(place);
        value["project"] = json!({ "id": project.id, "name": project.name });
        value["refused"] = sent["refused"].clone();
        Ok(value)
    }

    /// The project's shell on the computer its mirror project belongs to, through `anchor`.
    /// The route names the Terminal there; each later call goes to `anchor_terminal_call`.
    async fn mirror_terminal_open(
        self: &Arc<Self>,
        project: &Project,
        anchor: &ark_interact::held::HeldChat,
        params: &Value,
    ) -> anyhow::Result<Value> {
        self.ensure_relay(&anchor.place).await;
        let mut value = self
            .mirror_resource(
                anchor,
                ResourceKind::Terminal,
                "",
                ResourceOperationKind::TerminalOpen,
                json!({ "cols": params["cols"], "rows": params["rows"], "agent": params["agent"] }),
            )
            .await?;
        let terminal = value["ref"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| anyhow::anyhow!("{} did not open a Terminal", anchor.place))?
            .to_string();
        let route = uuid::Uuid::new_v4().simple().to_string();
        let generation = value["generation"].as_str().unwrap_or("").to_string();
        self.project_resource_routes.lock().unwrap().insert(
            route.clone(),
            ProjectResourceRoute {
                source_project: project.id.as_str().to_string(),
                local_project: anchor.remote_project.clone(),
                runtime: anchor.runtime.clone(),
                place: Some(anchor.place.clone()),
                kind: ResourceKind::Terminal,
                terminal: terminal.clone(),
                origin: None,
                owner: params["_client_owner"].as_str().map(str::to_string),
                generation,
                next_write: 1,
                anchor: Some(anchor.session.clone()),
            },
        );
        value["ref"] = serde_json::to_value(self.project_route_ref(
            &route,
            &anchor.runtime,
            &anchor.remote_project,
            &terminal,
        ))?;
        value["place"] = json!(anchor.place);
        value["project"] = json!({ "id": project.id, "name": project.name });
        Ok(value)
    }

    /// A call on a mirror project's Terminal route: on its anchor chat, with the route's order
    /// of writes kept here.
    async fn anchor_terminal_call(
        self: &Arc<Self>,
        route: &str,
        kept: &ProjectResourceRoute,
        operation: ResourceOperation,
    ) -> anyhow::Result<Value> {
        let session = kept
            .anchor
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("that project Terminal route has no anchor"))?;
        let chat = self
            .held_chat(session)
            .ok_or_else(|| anyhow::anyhow!("that project Terminal's computer is not kept here"))?;
        if operation.kind == ResourceOperationKind::TerminalWrite {
            let sequence = operation.input["sequence"]
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("a project Terminal write needs a sequence"))?;
            let order = format!("route:{route}");
            if write_order::stream(&operation.input).is_some() {
                self.write_order.turn(&order, sequence).await?;
            }
            let mut routes = self.project_resource_routes.lock().unwrap();
            let live = routes
                .get_mut(route)
                .ok_or_else(|| anyhow::anyhow!("that project Terminal route ended"))?;
            anyhow::ensure!(
                sequence == live.next_write,
                "that Terminal write is duplicate or out of order"
            );
            // Consume before I/O. A failed or uncertain write is never safe to retry.
            live.next_write = live.next_write.saturating_add(1);
            drop(routes);
            // The computer that holds the Terminal orders them again: the next goes now.
            self.write_order.passed(&order, sequence);
        }
        let reads = operation.kind == ResourceOperationKind::TerminalRead;
        let answer = self
            .mirror_resource(
                &chat,
                ResourceKind::Terminal,
                &kept.terminal,
                operation.kind,
                operation.input,
            )
            .await?;
        if reads && answer["ended"] == true {
            self.end_project_terminal_routes(&kept.runtime, &kept.local_project, &kept.terminal);
        }
        Ok(answer)
    }

    async fn resource_call(
        self: &Arc<Self>,
        r: ResourceRef,
        operation: ResourceOperation,
        from_link: bool,
    ) -> anyhow::Result<Value> {
        anyhow::ensure!(
            operation.kind.accepts(r.kind),
            "operation {:?} is not valid for {:?}",
            operation.kind,
            r.kind
        );
        let project = self.resource_project(&r)?;
        let scope = self.resource_scope(&r, &project)?;
        let workspace = self.engine.workspace_dir(&scope)?;
        use ResourceOperationKind as O;
        let call = ResourceCall {
            r,
            kind: operation.kind,
            from_link,
            project,
            scope,
            workspace,
            input: operation.input,
        };
        match operation.kind {
            O::WorkAdmit
            | O::WorkReceipt
            | O::WorkExecute
            | O::WorkList
            | O::WorkGet
            | O::WorkAnswer
            | O::WorkCancel
            | O::WorkArchive
            | O::WorkResolve
            | O::SubmitTask
            | O::CancelTask
            | O::RetryTask => Box::pin(self.resource_work(call)).await,
            O::Schedules
            | O::Schedule
            | O::ScheduleSet
            | O::Unschedule
            | O::SchedulePause
            | O::ScheduleResume
            | O::ScheduleRun
            | O::Board
            | O::BoardNew
            | O::BoardRename
            | O::BoardDelete
            | O::Sections
            | O::Documents
            | O::BoardAdd
            | O::BoardChange
            | O::BoardRemove
            | O::BoardGive
            | O::SuspendAgent
            | O::ResumeAgent
            | O::TerminateAgent
            | O::MessageAgent
            | O::Profiles
            | O::Grants
            | O::GrantRemove
            | O::SkillPackages
            | O::SkillPackageInstall
            | O::SkillPackageRemove
            | O::Skills
            | O::Models
            | O::Tools
            | O::Usage
            | O::Artifacts
            | O::Artifact
            | O::Invocation
            | O::Picture
            | O::ComputerPicture
            | O::RunAction
            | O::Focus
            | O::Extension
            | O::BrowserOpen
            | O::BrowserSnapshot
            | O::BrowserNavigate
            | O::BrowserResize
            | O::BrowserPointer
            | O::BrowserKey
            | O::BrowserText
            | O::BrowserWheel
            | O::BrowserBack
            | O::BrowserReload
            | O::BrowserStop
            | O::BrowserClose => Box::pin(self.resource_more(call)).await,
            _ => Box::pin(self.resource_basics(call)).await,
        }
    }

    /// Files, Terminals, processes, tasks and agents.
    async fn resource_basics(self: &Arc<Self>, call: ResourceCall) -> anyhow::Result<Value> {
        let ResourceCall {
            r,
            kind,
            from_link,
            project,
            scope,
            workspace,
            input,
        } = call;
        let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
        let n = |k: &str| input[k].as_u64();
        use ResourceOperationKind as O;
        match kind {
            O::Subscribe => {
                let id = if r.id.is_empty() {
                    "*".to_string()
                } else {
                    r.id.clone()
                };
                self.resource_subscribers
                    .subscribe(r.kind, scope.as_str(), &id, r);
                Ok(json!({}))
            }
            O::Unsubscribe => {
                self.resource_subscribers.unsubscribe(&r);
                if r.kind == ResourceKind::File {
                    self.file_snapshots.close_resource(&r);
                }
                Ok(json!({}))
            }
            O::TerminalOpen => {
                let size = |k: &str, d: u64| n(k).unwrap_or(d).clamp(2, 1000) as u16;
                // An agent with a folder of its own opens its shell there, as on this computer.
                let workspace = match self.local_agent_project(&project, &s("agent"))? {
                    Some(own) if own.workspace.is_some() => self.engine.workspace_dir(&own.id)?,
                    _ => workspace,
                };
                let opened = self.terminals.open(
                    &self.feed,
                    project.id.as_str(),
                    workspace,
                    size("cols", 80),
                    size("rows", 24),
                )?;
                let mut value = serde_json::to_value(&opened)?;
                let mut opened_ref = r.clone();
                opened_ref.id = opened.session;
                if let ResourceAuthority::Project { route } = &opened_ref.authority {
                    let mut routes = self.project_resource_routes.lock().unwrap();
                    let kept = routes
                        .get_mut(route)
                        .ok_or_else(|| anyhow::anyhow!("that project Terminal route ended"))?;
                    anyhow::ensure!(
                        kept.terminal.is_empty() || kept.terminal == opened_ref.id,
                        "that route belongs to another Terminal"
                    );
                    kept.terminal = opened_ref.id.clone();
                }
                self.terminals
                    .subscribe(project.id.as_str(), &opened_ref.id, opened_ref.clone());
                value["ref"] = serde_json::to_value(opened_ref)?;
                Ok(value)
            }
            O::TerminalRead => {
                if self.owns_setup_terminal(&r.id, &r.location.session) {
                    return Ok(serde_json::to_value(self.terminals.read_owned(
                        &r.id,
                        &s("generation"),
                        n("after").unwrap_or(0),
                    )?)?);
                }
                self.terminals
                    .subscribe(project.id.as_str(), &r.id, r.clone());
                let read = self.terminals.read_for(
                    project.id.as_str(),
                    &r.id,
                    &s("generation"),
                    n("after").unwrap_or(0),
                )?;
                let ended = read.ended;
                let value = serde_json::to_value(read)?;
                if ended && matches!(&r.authority, ResourceAuthority::Project { .. }) {
                    self.end_project_terminal_routes(
                        &r.location.runtime,
                        &r.location.project,
                        &r.id,
                    );
                }
                Ok(value)
            }
            O::TerminalWrite => {
                let stream = write_order::stream(&input);
                let mut order = None;
                if let ResourceAuthority::Project { route } = &r.authority {
                    let sequence = n("sequence").ok_or_else(|| {
                        anyhow::anyhow!("a project Terminal write needs a sequence")
                    })?;
                    let key = format!("route:{route}");
                    if stream.is_some() {
                        self.write_order.turn(&key, sequence).await?;
                    }
                    let mut routes = self.project_resource_routes.lock().unwrap();
                    let kept = routes
                        .get_mut(route)
                        .ok_or_else(|| anyhow::anyhow!("that project Terminal route ended"))?;
                    anyhow::ensure!(
                        sequence == kept.next_write,
                        "that Terminal write is duplicate or out of order"
                    );
                    // Consume before I/O. A failed or uncertain write is never safe to retry.
                    kept.next_write = kept.next_write.saturating_add(1);
                    order = Some((key, sequence));
                } else if let (Some(stream), Some(sequence)) = (stream, n("sequence")) {
                    let key = format!("term:{}:{stream}", r.id);
                    self.write_order.turn(&key, sequence).await?;
                    order = Some((key, sequence));
                }
                let write = || {
                    if self.owns_setup_terminal(&r.id, &r.location.session) {
                        self.terminals.write(&r.id, &s("data"))
                    } else {
                        self.terminals
                            .write_for(project.id.as_str(), &r.id, &s("data"))
                    }
                };
                match &order {
                    // A route already consumed its number: this wakes the next one.
                    Some((key, sequence)) if key.starts_with("route:") => {
                        let written = write();
                        self.write_order.passed(key, *sequence);
                        written?;
                    }
                    Some((key, sequence)) => self.write_order.once(key, *sequence, write)?,
                    None => write()?,
                }
                // Told so, a window stops waiting for each answer.
                Ok(match stream {
                    Some(_) if order.is_some() => json!({ "ordered": true }),
                    _ => Value::Null,
                })
            }
            O::TerminalResize => {
                let size = |k: &str| n(k).unwrap_or(24).clamp(2, 1000) as u16;
                if self.owns_setup_terminal(&r.id, &r.location.session) {
                    self.terminals.resize(&r.id, size("cols"), size("rows"))?;
                } else {
                    self.terminals.resize_for(
                        project.id.as_str(),
                        &r.id,
                        size("cols"),
                        size("rows"),
                    )?;
                }
                Ok(Value::Null)
            }
            O::TerminalClose => {
                self.write_order.forget(&format!("term:{}:", r.id));
                if self.owns_setup_terminal(&r.id, &r.location.session) {
                    self.terminals.close(&r.id);
                    self.setup_terms.lock().unwrap().remove(&r.id);
                    self.worker_setup_terms
                        .lock()
                        .unwrap()
                        .retain(|_, terminal| terminal != &r.id);
                    self.worker_setup_owners.lock().unwrap().remove(&r.id);
                } else {
                    self.terminals.close_for(project.id.as_str(), &r.id)?;
                }
                if matches!(&r.authority, ResourceAuthority::Project { .. }) {
                    self.end_project_terminal_routes(
                        &r.location.runtime,
                        &r.location.project,
                        &r.id,
                    );
                }
                Ok(Value::Null)
            }
            O::Processes => match &self.processes {
                Some(p) => {
                    self.resource_subscribers.subscribe(
                        ResourceKind::Process,
                        project.id.as_str(),
                        "*",
                        r,
                    );
                    Ok(json!(p.list_for(&workspace)))
                }
                None => anyhow::bail!("this app does not start processes"),
            },
            O::ProcessOutput => match self
                .processes
                .as_ref()
                .and_then(|p| p.raw_output_for(&workspace, &r.id))
            {
                Some(out) => Ok(json!({ "data": out })),
                None => anyhow::bail!("there is no process `{}` in this project", r.id),
            },
            O::ProcessStop => match &self.processes {
                Some(p) => match p.stop_for(&workspace, &r.id).await {
                    Some(info) => Ok(json!(info)),
                    None => anyhow::bail!("there is no process `{}` in this project", r.id),
                },
                None => anyhow::bail!("this app does not start processes"),
            },
            O::Files => {
                self.resource_subscribers.subscribe(
                    ResourceKind::File,
                    scope.as_str(),
                    "*",
                    r.clone(),
                );
                let (entries, more) =
                    crate::files::list(&workspace, self.resource_path(&r, &input))?;
                Ok(json!({ "root": workspace, "entries": entries, "more": more }))
            }
            O::FileRead => {
                self.resource_subscribers.subscribe(
                    ResourceKind::File,
                    scope.as_str(),
                    &r.id,
                    r.clone(),
                );
                let path = self.resource_path(&r, &input).to_string();
                crate::files::present(&workspace, &path)?;
                let source = input["source"].as_bool().unwrap_or(false);
                tokio::task::spawn_blocking(move || {
                    if source {
                        let mut page = ark_files::source(&workspace, &path)?.page();
                        if ark_files::view_only(&path).is_some() {
                            page["read_only"] = json!(true);
                        }
                        Ok(page)
                    } else {
                        crate::files::read(&workspace, &path)
                    }
                })
                .await?
            }
            O::FileWrite => {
                let base = Some(s("base")).filter(|b| !b.is_empty());
                let value = crate::files::write(
                    &workspace,
                    self.resource_path(&r, &input),
                    &s("text"),
                    base.as_deref(),
                )?;
                self.files_changed(&scope, std::slice::from_ref(&r.id));
                Ok(value)
            }
            O::FileEdit => {
                let base = Some(s("base")).filter(|b| !b.is_empty());
                let path = self.resource_path(&r, &input).to_string();
                let edits = input.get("edits").cloned().unwrap_or(Value::Null);
                let value = tokio::task::spawn_blocking(move || {
                    crate::files::edit(&workspace, &path, &edits, base.as_deref())
                })
                .await??;
                self.files_changed(&scope, std::slice::from_ref(&r.id));
                Ok(value)
            }
            O::FileMedia => crate::files::media(&workspace, self.resource_path(&r, &input)),
            O::FileSnapshotOpen => self.file_snapshots.begin(workspace, r),
            O::FileSnapshotStatus => {
                let snapshots = self.file_snapshots.clone();
                let request = s("request");
                tokio::task::spawn_blocking(move || snapshots.status(&r, &request)).await?
            }
            O::FileSnapshotCancel | O::FileSnapshotClose => {
                let id = s(if kind == O::FileSnapshotCancel {
                    "request"
                } else {
                    "snapshot"
                });
                self.file_snapshots.close(&r, &id)
            }
            O::FileSnapshotChunk => {
                let snapshots = self.file_snapshots.clone();
                let id = s("snapshot");
                let offset =
                    n("offset").ok_or_else(|| anyhow::anyhow!("a chunk needs an offset"))?;
                tokio::task::spawn_blocking(move || snapshots.chunk(&r, &id, offset)).await?
            }
            O::FileProbe => {
                let path = r.id;
                tokio::task::spawn_blocking(move || {
                    crate::files::present(&workspace, &path)?;
                    let (size, change) = ark_files::snapshot::probe(&workspace, &path)?;
                    Ok(json!({ "size": size, "change": change }))
                })
                .await?
            }
            O::FileVersion => crate::files::version(&workspace, self.resource_path(&r, &input)),
            O::FileRestore => {
                let id = ArtifactId(s("artifact"));
                // `check` only says whether this version is the one a restore put back.
                if input["check"] == true {
                    let last = self.engine.restored(&scope, &id)?;
                    return Ok(json!({
                        "restored": last.is_some(), "undo": last.and_then(|last| last.undo),
                    }));
                }
                let expect = match (input["force"] == true, input.get("expect")) {
                    (true, _) => Expect::Anything,
                    (false, Some(Value::String(version))) => {
                        Expect::Version(ArtifactId(version.clone()))
                    }
                    (false, Some(Value::Null)) => Expect::Gone,
                    _ => anyhow::bail!("Reload the window to restore files"),
                };
                let restored = self.engine.restore_file(&scope, &id, &expect)?;
                if let Restored::Done { path, .. } = &restored {
                    self.files_changed(&scope, std::slice::from_ref(path));
                    self.learn_in(scope.as_str(), Signal::Undone { path: path.clone() });
                }
                Ok(serde_json::to_value(restored)?)
            }
            O::UploadParts => {
                let store = self.engine.store.root().to_path_buf();
                let id = self.scoped_upload(&r, &input);
                let parts = input.get("parts").cloned().unwrap_or(Value::Null);
                tokio::task::spawn_blocking(move || crate::upload::put(&store, &id, &parts)).await?
            }
            O::UploadAdd => {
                let store = self.engine.store.root().to_path_buf();
                let id = self.scoped_upload(&r, &input);
                let dir = workspace.clone();
                let answer =
                    tokio::task::spawn_blocking(move || crate::upload::add(&store, &id, &dir))
                        .await??;
                let added: Vec<String> = serde_json::from_value(answer["added"].clone())?;
                self.files_changed(&scope, &added);
                Ok(answer)
            }
            O::UploadCancel => {
                let store = self.engine.store.root().to_path_buf();
                let id = self.scoped_upload(&r, &input);
                tokio::task::spawn_blocking(move || crate::upload::cancel(&store, &id)).await??;
                Ok(json!({}))
            }
            O::FileOpen => {
                anyhow::ensure!(
                    !from_link,
                    "files on that computer cannot open in a local app"
                );
                crate::files::open_in_app(&workspace, self.resource_path(&r, &input))?;
                Ok(Value::Null)
            }
            O::Workspace => {
                let path = s("path");
                if !path.trim().is_empty() {
                    let conv = self.chat_conv(&r.location.session, "", true).await?;
                    anyhow::ensure!(!conv.is_running(), "that chat is working");
                    let mut ix = conv.ix.lock().await;
                    ix.set_workspace(std::path::Path::new(path.trim()))?;
                    conv.note(&ix);
                }
                let refreshed = self
                    .engine
                    .store
                    .get_project(&project.id)?
                    .unwrap_or(project);
                let dir = self.engine.workspace_dir(&refreshed.id)?;
                Ok(json!({ "path": dir, "chosen": refreshed.workspace.is_some() }))
            }
            O::State => {
                let context = self.resource_execution_project(&r)?;
                let state = self
                    .engine
                    .store
                    .get_research_state(&context, &r.location.session)?
                    .unwrap_or_default();
                let artifacts = self.engine.store.list_artifacts(&context)?;
                Ok(serde_json::to_value(StateView::build(
                    state,
                    STATE_DIGEST_ITEMS,
                    &artifacts,
                ))?)
            }
            O::Graph => {
                let o = self.resource_orchestrator(&r).await?;
                self.resource_subscribers.subscribe(
                    ResourceKind::Project,
                    project.id.as_str(),
                    "orch",
                    r,
                );
                self.graph_with_doing(&o.graph())
            }
            O::TaskTrace => {
                let o = self.resource_orchestrator(&r).await?;
                Ok(serde_json::to_value(o.task_trace(&s("task"))?)?)
            }
            O::Task => {
                let o = self.resource_orchestrator(&r).await?;
                let id = s("task");
                let task = o
                    .task(&id)
                    .ok_or_else(|| anyhow::anyhow!("no task `{id}`"))?;
                let trace = o.task_trace(&id)?;
                let timeline: Vec<Value> = trace
                    .iter()
                    .filter_map(|event| {
                        let (line, tone) = event_line(&event.kind)?;
                        Some(json!({
                            "seq": event.seq, "at_ms": event.at_ms,
                            "agent": event.kind.agent(), "line": line,
                            "tone": tone, "event": event,
                        }))
                    })
                    .collect();
                // The task's events as windows get them live (`orch`), for an app that draws a
                // task the live stream has passed. Bookkeeping stays out; the last ones are kept.
                let names = HashMap::new();
                let mut feed: Vec<Value> = trace
                    .into_iter()
                    .map(|event| orch_event(&self.labels, &names, event))
                    .filter(|m| !m["line"].is_null() || !m["activity"].is_null())
                    .collect();
                feed.drain(..feed.len().saturating_sub(TASK_FEED));
                Ok(json!({ "task": task, "end": task.end(), "timeline": timeline, "feed": feed }))
            }
            O::TaskCall => {
                let o = self.resource_orchestrator(&r).await?;
                let id = s("task");
                let task = o
                    .task(&id)
                    .ok_or_else(|| anyhow::anyhow!("no task `{id}`"))?;
                let wanted = s("call");
                // The task's runtime events read as one turn, so a call reads as a chat's does.
                let mut record = ark_interact::TurnRecord {
                    input: task.objective.clone(),
                    live: !matches!(
                        task.state,
                        ark_interact::ark_orchestrate::TaskState::Done
                            | ark_interact::ark_orchestrate::TaskState::Failed
                            | ark_interact::ark_orchestrate::TaskState::Cancelled
                    ),
                    ..Default::default()
                };
                let trace = o.task_trace(&id)?;
                let start = trace.first().map(|e| e.at_ms).unwrap_or(0);
                for e in &trace {
                    if let ark_interact::ark_orchestrate::EventKind::Agent { event, .. } = &e.kind {
                        record.push(e.at_ms.saturating_sub(start), event);
                    }
                }
                let trace = interpret(&record);
                let call = trace
                    .calls
                    .iter()
                    .find(|c| c.id == wanted)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("no call `{wanted}` in task `{id}`"))?;
                let scope = task
                    .execution_scope
                    .as_ref()
                    .map(|scope| ProjectId(scope.clone()))
                    .or_else(|| o.agent(&task.owner).map(|agent| ProjectId(agent.scope)))
                    .unwrap_or_else(|| project.id.clone());
                let inv = match &call.invocation {
                    Some(inv) => self.engine.store.get_invocation(&scope, inv)?,
                    None => None,
                };
                let entries: Vec<_> = trace
                    .entries
                    .into_iter()
                    .filter(|e| e.call == Some(call.n))
                    .collect();
                Ok(json!({ "call": call, "invocation": inv, "entries": entries }))
            }
            O::OrchEvents => {
                let o = self.resource_orchestrator(&r).await?;
                let names = HashMap::new();
                let limit = n("limit").unwrap_or(200).min(2000) as usize;
                Ok(Value::Array(
                    o.events(n("after").unwrap_or(0), limit)?
                        .into_iter()
                        .map(|event| orch_event(&self.labels, &names, event))
                        .collect(),
                ))
            }
            O::Agents if input["all"].as_bool() == Some(true) => self.all_agents(),
            O::Agents => Ok(serde_json::to_value(
                self.resource_orchestrator(&r).await?.colleagues(),
            )?),
            O::AgentConversations if !s("project").is_empty() => {
                self.project_agent_conversations(&s("project"), &s("agent"))
            }
            O::AgentConversations => Ok(serde_json::to_value(
                self.resource_orchestrator(&r).await?.threads(&s("agent"))?,
            )?),
            O::AgentFolder => {
                let o = self.resource_orchestrator(&r).await?;
                let change = Self::folder_change(input.get("path"), false)?;
                self.agent_folder_of(&o, &s("agent"), change)
            }
            O::AgentCarry => {
                let o = self.resource_orchestrator(&r).await?;
                Ok(serde_json::to_value(
                    o.carry(serde_json::from_value(input)?).await,
                )?)
            }
            O::LowerAgents => {
                let o = self.resource_orchestrator(&r).await?;
                self.lower_agents(&o, &project, input).await
            }
            O::AgentCommand => self.agent_command(&r, input).await,
            O::AgentConversationStart => Ok(json!({
                "conversation": self.resource_orchestrator(&r).await?.start_thread(&s("agent"))?,
            })),
            O::CreateAgent => {
                let o = self.resource_orchestrator(&r).await?;
                self.ensure_made_here(&o)?;
                let request_id = s("request_id");
                anyhow::ensure!(
                    !request_id.is_empty() && request_id.len() <= 128,
                    "a creation request is required"
                );
                let mut spec: AgentSpec = serde_json::from_value(input["spec"].clone())?;
                spec.made_by = String::new();
                anyhow::ensure!(
                    spec.name.len() <= 64 && spec.role.chars().count() <= 500,
                    "name or role is too long"
                );
                let original = serde_json::to_vec(&(&r.location, request_id))?;
                let request = format!("chat-create:{:x}", Sha256::digest(original));
                Ok(serde_json::to_value(
                    o.create_chat_agent(spec, &request).await?,
                )?)
            }
            O::CallDetail => {
                let conv = self.chat_conv(&r.location.session, "", false).await?;
                let index = match input.get("index") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(
                        u32::try_from(
                            value
                                .as_u64()
                                .ok_or_else(|| anyhow::anyhow!("invalid turn index"))?,
                        )
                        .map_err(|_| anyhow::anyhow!("invalid turn index"))?,
                    ),
                };
                let k = usize::try_from(
                    input["n"]
                        .as_u64()
                        .ok_or_else(|| anyhow::anyhow!("invalid call index"))?,
                )
                .map_err(|_| anyhow::anyhow!("invalid call index"))?;
                let trace = self.trace_of(&conv, index).await?;
                let call = trace
                    .as_ref()
                    .and_then(|t| t.call(k).cloned())
                    .ok_or_else(|| anyhow::anyhow!("no call #{k}"))?;
                let invocation = match &call.invocation {
                    Some(id) => self.engine.store.get_invocation(&project.id, id)?,
                    None => None,
                };
                let entries: Vec<_> = trace
                    .map(|t| {
                        t.entries
                            .into_iter()
                            .filter(|entry| entry.call == Some(k))
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(json!({ "call": call, "invocation": invocation, "entries": entries }))
            }
            O::SpawnAgent => {
                let o = self.resource_orchestrator(&r).await?;
                let mut spec: AgentSpec = serde_json::from_value(input["spec"].clone())?;
                // Which program may change an agent is kept here, never taken from a caller.
                spec.made_by = o
                    .agent(&spec.name)
                    .map(|a| a.spec.made_by)
                    .unwrap_or_default();
                match self.control_on(&o, Control::Spawn(Box::new(spec))).await? {
                    ControlOutcome::Agent(agent) => {
                        if input["chats"].as_bool() == Some(true) {
                            self.chats_follow(&o, &agent).await?;
                        }
                        Ok(serde_json::to_value(*agent)?)
                    }
                    _ => Ok(json!({})),
                }
            }
            other => anyhow::bail!("operation {other:?} has no handler"),
        }
    }

    /// Work and tasks.
    async fn resource_work(self: &Arc<Self>, call: ResourceCall) -> anyhow::Result<Value> {
        let ResourceCall {
            r,
            kind,
            from_link: _,
            project,
            scope: _,
            workspace: _,
            input,
        } = call;
        let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
        let n = |k: &str| input[k].as_u64();
        use ResourceOperationKind as O;
        match kind {
            O::WorkAdmit => {
                let o = self.resource_orchestrator(&r).await?;
                let target = serde_json::from_value(input["target"].clone())?;
                let mut task: TaskSpec = serde_json::from_value(input["task"].clone())?;
                task.person = true;
                task.handed = None;
                let receipt = if let Some(receipt) = input["receipt"].as_str() {
                    o.admit_work_followup(target, task, "manual", &s("request_id"), receipt)
                        .await?
                } else {
                    o.admit_work(target, task, "manual", &s("request_id"))
                        .await?
                };
                Ok(serde_json::to_value(receipt)?)
            }
            O::WorkReceipt => {
                let o = self.resource_orchestrator(&r).await?;
                Ok(serde_json::to_value(
                    o.work_receipt("manual", &s("request_id"))?,
                )?)
            }
            O::WorkExecute => {
                use ark_interact::ark_orchestrate::GeneralWorkState;
                let o = self.resource_orchestrator(&r).await?;
                let receipt = o
                    .work_receipt_by_id(&s("receipt"))?
                    .ok_or_else(|| anyhow::anyhow!("the admitted work is unavailable"))?;
                if receipt.task.is_some() {
                    return Ok(serde_json::to_value(o.execute_work(&receipt.id)?)?);
                }
                if o.general_work_state(&receipt.id)? == GeneralWorkState::Pending {
                    let conv = self.chat_conv(&receipt.conversation, "", true).await?;
                    anyhow::ensure!(!conv.is_running(), "this conversation is already working");
                    let (paths, pictures) = o.general_work_pictures(&receipt.id).await?;
                    self.start_turn_with(
                        conv,
                        o.general_work_input(&receipt.id)?,
                        true,
                        ark_interact::Attachments { paths, pictures },
                    )?;
                }
                Ok(serde_json::to_value(receipt)?)
            }
            O::WorkList | O::WorkGet => {
                let o = self.resource_orchestrator(&r).await?;
                self.resource_subscribers.subscribe(
                    ResourceKind::Project,
                    project.id.as_str(),
                    "orch",
                    r.clone(),
                );
                let questions = self
                    .approvals
                    .lock()
                    .unwrap()
                    .iter()
                    .filter_map(|(id, (shown, _))| {
                        let request = serde_json::from_value(shown["request"].clone()).ok()?;
                        Some(ark_interact::work::ConversationQuestion {
                            id: *id,
                            session: shown["session"].as_str()?.to_string(),
                            request,
                        })
                    })
                    .collect::<Vec<_>>();
                let cursor = input["cursor"].as_str();
                let mut page = if kind == O::WorkGet {
                    o.work_detail(ark_interact::ark_orchestrate::board::PERSON, &s("work"))?
                } else {
                    o.work_page(
                        ark_interact::ark_orchestrate::board::PERSON,
                        input["archived"].as_bool().unwrap_or(false),
                        cursor,
                        n("limit").unwrap_or(50).min(100) as usize,
                    )?
                };
                let mut retained = if kind == O::WorkGet {
                    page.entries
                        .first()
                        .and_then(ark_interact::work::retained_answer)
                } else {
                    None
                };
                let mut conversations = Vec::new();
                let mut selected = None;
                if kind == O::WorkGet {
                    let entry = page
                        .entries
                        .first_mut()
                        .ok_or_else(|| anyhow::anyhow!("the work item is unavailable"))?;
                    let mut receipts = entry.receipts.iter().collect::<Vec<_>>();
                    receipts.sort_by_key(|receipt| (receipt.sequence, receipt.created_ms));
                    let mut unique = std::collections::BTreeMap::new();
                    for receipt in &receipts {
                        unique.insert(&receipt.conversation, *receipt);
                    }
                    let mut unique = unique.into_values().collect::<Vec<_>>();
                    unique.sort_by_key(|receipt| (receipt.sequence, receipt.created_ms));
                    conversations = unique.iter().map(|receipt| json!({"receipt":receipt.id,"conversation":receipt.conversation,"at_ms":receipt.created_ms})).collect();
                    selected = if let Some(id) = input["receipt"].as_str() {
                        Some(
                            (*receipts
                                .iter()
                                .find(|receipt| receipt.id == id)
                                .ok_or_else(|| {
                                    anyhow::anyhow!(
                                        "the selected execution belongs to another work item"
                                    )
                                })?)
                            .clone(),
                        )
                    } else {
                        unique.last().map(|receipt| (*receipt).clone())
                    };
                    if let Some(receipt) = selected.clone() {
                        selected = Some(entry.select_conversation(&receipt.id)?);
                        retained = if let Some(task) = &receipt.task {
                            entry
                                .tasks
                                .iter()
                                .find(|record| &record.id == task)
                                .and_then(|record| record.result.clone())
                        } else {
                            entry
                                .general
                                .iter()
                                .rev()
                                .find(|(other, _, _)| other.conversation == receipt.conversation)
                                .and_then(|(_, _, result)| {
                                    result.as_ref().and_then(|result| result.answer.clone())
                                })
                        };
                    }
                }
                let mut usage = Vec::new();
                if kind == O::WorkGet {
                    if let Some(entry) = page.entries.first() {
                        for task in &entry.tasks {
                            usage.push(json!({"id":task.id,"label":task.objective,"model":task.model,"usage":task.usage}));
                        }
                        let mut sessions = std::collections::BTreeSet::new();
                        for receipt in &entry.receipts {
                            if receipt.task.is_none() {
                                sessions.insert((
                                    receipt.conversation.clone(),
                                    entry.item.title.clone(),
                                ));
                            }
                        }
                        for (id, label) in sessions {
                            if let Some(record) = self.engine.store.get_session(&id)? {
                                if record["usage"]["model_calls"].as_u64().unwrap_or(0) > 0 {
                                    usage.push(json!({"id":id,"label":label,"model":record["model"],"usage":record["usage"]}));
                                }
                            }
                        }
                    }
                }
                let page = ark_interact::work::project(page, &self.labels, &questions);
                if kind == O::WorkGet {
                    let mut item = page
                        .items
                        .into_iter()
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("the work item is unavailable"))?;
                    if let Some(receipt) = &selected {
                        item.conversation = Some(receipt.conversation.clone());
                        item.conversation_missing = self
                            .engine
                            .store
                            .get_session(&receipt.conversation)?
                            .is_none();
                    }
                    let transcript = match &item.conversation {
                        Some(session) if !item.conversation_missing => {
                            ark_interact::interaction::transcript(
                                &self.engine,
                                &self.labels,
                                session,
                                n("before").map(|n| n as u32),
                                30,
                            )?
                        }
                        _ => vec![],
                    };
                    let template = if !item.conversation_missing && selected.is_some() {
                        Some(o.work_template(
                            &item.id,
                            selected.as_ref().map(|receipt| receipt.id.as_str()),
                        )?)
                    } else {
                        None
                    };
                    return Ok(
                        json!({"item":item,"transcript":transcript,"retained":retained,"conversations":conversations,"usage":usage,"template":template,"active_receipt":selected.map(|receipt| receipt.id)}),
                    );
                }
                Ok(serde_json::to_value(page)?)
            }
            O::WorkAnswer | O::WorkCancel => {
                let o = self.resource_orchestrator(&r).await?;
                let page =
                    o.work_detail(ark_interact::ark_orchestrate::board::PERSON, &s("work"))?;
                let mut entry = page
                    .entries
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("the work item is unavailable"))?;
                let selected = if let Some(receipt) = input["receipt"].as_str() {
                    Some(entry.select_conversation(receipt)?)
                } else {
                    None
                };
                if kind == O::WorkCancel {
                    let conversations: std::collections::HashSet<_> = entry
                        .receipts
                        .iter()
                        .map(|receipt| &receipt.conversation)
                        .collect();
                    anyhow::ensure!(conversations.len() <= 1, "choose the execution to stop");
                    let conversation = entry.item.conversation.as_deref();
                    for task in entry.tasks.iter().filter(|task| {
                        !task.state.is_final()
                            && (selected.is_none() || task.conversation.as_deref() == conversation)
                    }) {
                        o.cancel(&task.id)?;
                    }
                    if let Some(session) = conversation {
                        if let Some(conv) = self.conv_of(session) {
                            if let Some(running) = conv.running.lock().unwrap().as_ref() {
                                running.ctl.cancel.cancel();
                            }
                        }
                    }
                    for (receipt, _, _) in entry.general.iter().filter(|(receipt, _, _)| {
                        selected.is_none() || Some(receipt.conversation.as_str()) == conversation
                    }) {
                        o.cancel_unstarted_general_work(&receipt.id)?;
                    }
                    return Ok(json!({}));
                }
                let decision: ApprovalDecision = serde_json::from_value(input["decision"].clone())?;
                if let Some(question) = input["id"].as_str() {
                    let task = entry
                        .tasks
                        .iter()
                        .find(|task| {
                            task.question
                                .as_ref()
                                .is_some_and(|q| q.id == question && q.open())
                        })
                        .ok_or_else(|| {
                            self.emit(json!({ "kind": "approval_closed", "id": question }));
                            anyhow::anyhow!("that approval is no longer pending")
                        })?;
                    o.answer_question(&task.id, question, decision)
                        .inspect_err(|e| {
                            if matches!(
                                e,
                                ark_interact::ark_orchestrate::OrchError::AlreadyAnswered
                            ) {
                                self.emit(json!({ "kind": "approval_closed", "id": question }));
                            }
                        })?;
                } else {
                    let id = input["id"]
                        .as_u64()
                        .ok_or_else(|| anyhow::anyhow!("which approval?"))?;
                    let mut approvals = self.approvals.lock().unwrap();
                    let (shown, _) = approvals
                        .get(&id)
                        .ok_or_else(|| anyhow::anyhow!("that approval is no longer pending"))?;
                    anyhow::ensure!(
                        shown["session"].as_str() == entry.item.conversation.as_deref(),
                        "that approval belongs to another conversation"
                    );
                    let (shown, reply) = approvals
                        .remove(&id)
                        .ok_or_else(|| anyhow::anyhow!("that approval is no longer pending"))?;
                    drop(approvals);
                    self.send_answer(id, &shown, reply, decision)?;
                }
                self.emit(json!({"kind":"approval_closed","id":input["id"]}));
                Ok(json!({}))
            }
            O::WorkArchive => {
                let o = self.resource_orchestrator(&r).await?;
                o.archive_work(
                    ark_interact::ark_orchestrate::board::PERSON,
                    &s("work"),
                    input["archived"].as_bool().unwrap_or(true),
                )?;
                Ok(json!({}))
            }
            O::WorkResolve => {
                let o = self.resource_orchestrator(&r).await?;
                o.resolve_work_failure(
                    ark_interact::ark_orchestrate::board::PERSON,
                    &s("work"),
                    serde_json::from_value(input["run"].clone())?,
                    &s("digest"),
                    input["resolved"].as_bool().unwrap_or(true),
                )?;
                Ok(json!({}))
            }
            O::SubmitTask => {
                let o = self.resource_orchestrator(&r).await?;
                if let Some(request_id) = input.get("request_id") {
                    let request_id = request_id.as_str().unwrap_or_default();
                    anyhow::ensure!(
                        !request_id.is_empty() && request_id.len() <= 128,
                        "a bounded message request is required"
                    );
                    let task = input["task"]
                        .as_object()
                        .ok_or_else(|| anyhow::anyhow!("a chat turn needs an objective"))?;
                    anyhow::ensure!(
                        task.keys().all(|key| matches!(
                            key.as_str(),
                            "objective" | "context" | "thread" | "images"
                        )),
                        "idempotent chat turns accept only objective, context, thread and images"
                    );
                    let mut task: TaskSpec = serde_json::from_value(input["task"].clone())?;
                    // An agent on another computer handed it on (ADR 0140): not the person's
                    // turn, in the stricter of the sending turn's mode and its chat's, and it
                    // reaches no further. A sender that names no mode asks.
                    task.from_computer = input["handed"].as_bool() == Some(true);
                    if task.from_computer {
                        task.person = false;
                        task.group_turn = false;
                        task.handed = Some(match input["mode"].as_str() {
                            Some("auto") => ExecutionMode::Auto,
                            _ => ExecutionMode::Manual,
                        });
                    } else {
                        task.person = true;
                        task.handed = None;
                    }
                    anyhow::ensure!(
                        !task.objective.trim().is_empty(),
                        "a task needs an objective"
                    );
                    let original = serde_json::to_vec(&(&r.location, request_id, &task.thread))?;
                    let request = format!("chat-turn:{:x}", Sha256::digest(original));
                    return Ok(
                        json!({ "task": o.submit_once(&s("agent"), task, &request).await? }),
                    );
                }
                let mut task: TaskSpec = serde_json::from_value(input["task"].clone())?;
                // A job's limits stay inside what an unattended run may have (ADR 0154), and
                // only a schedule continues a run.
                let agent_budget = o
                    .agent(&s("agent"))
                    .map(|a| a.spec.budget)
                    .unwrap_or_default();
                task.budget = Some(ark_interact::ark_orchestrate::Budget::resolve(
                    &task.budget.unwrap_or_default(),
                    &agent_budget,
                ));
                task.previous_run = None;
                match self
                    .control_on(
                        &o,
                        Control::Submit {
                            agent: s("agent"),
                            task: Box::new(task),
                        },
                    )
                    .await?
                {
                    ControlOutcome::Submitted { task } => Ok(json!({ "task": task })),
                    _ => Ok(json!({})),
                }
            }
            O::CancelTask | O::RetryTask => {
                let o = self.resource_orchestrator(&r).await?;
                let control = if kind == O::CancelTask {
                    Control::Cancel { task: s("task") }
                } else {
                    Control::Retry { task: s("task") }
                };
                if kind == O::CancelTask {
                    let task = s("task");
                    let live = o
                        .task(&task)
                        .is_some_and(|t| ark_interact::state_view::task(t.state).live);
                    // The stop is requested at once; a turn that cannot be cut short (a model
                    // call that has to finish) ends later, and the caller must not wait for it.
                    let cancel = self.control_on(&o, control);
                    let done = tokio::time::timeout(CANCEL_WAIT, cancel).await;
                    if live && done.as_ref().map_or(true, Result::is_ok) {
                        self.learn_in_task(&task, Signal::Stopped { task: task.clone() });
                    }
                    return match done {
                        Ok(done) => done.map(|_| json!({})),
                        Err(_) => Ok(json!({ "stopping": true })),
                    };
                }
                self.control_on(&o, control).await?;
                Ok(json!({}))
            }
            _ => unreachable!(),
        }
    }

    /// Schedules, the board, agent controls, skills, pictures and the Browser.
    async fn resource_more(self: &Arc<Self>, call: ResourceCall) -> anyhow::Result<Value> {
        let ResourceCall {
            r,
            kind,
            from_link: _,
            project,
            scope: _,
            workspace: _,
            input,
        } = call;
        let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
        let n = |k: &str| input[k].as_u64();
        use ResourceOperationKind as O;
        match kind {
            O::Schedules => {
                let o = self.resource_orchestrator(&r).await?;
                self.resource_subscribers.subscribe(
                    ResourceKind::Project,
                    project.id.as_str(),
                    "orch",
                    r,
                );
                if let Some(calendar) = input.get("calendar") {
                    return ark_interact::orchestration::schedule_calendar_of(&o, calendar);
                }
                let chat = Some(s("session")).filter(|c| !c.is_empty());
                Ok(serde_json::to_value(
                    ark_interact::orchestration::schedules(&o, chat.as_deref()),
                )?)
            }
            O::Schedule => {
                let o = self.resource_orchestrator(&r).await?;
                let id = s("schedule");
                let rec = o
                    .schedule_record(&id)
                    .ok_or_else(|| anyhow::anyhow!("no schedule `{id}`"))?;
                let limit = n("limit").unwrap_or(20).min(50) as usize;
                Ok(json!({
                    "schedule": ark_interact::orchestration::schedule_view(&o, &rec),
                    "runs": ark_interact::orchestration::schedule_runs(&o, &id, limit),
                }))
            }
            O::ScheduleSet => {
                let o = self.resource_orchestrator(&r).await?;
                let set = serde_json::from_value(input)?;
                Ok(serde_json::to_value(
                    ark_interact::orchestration::set_schedule(&o, set)?,
                )?)
            }
            O::Unschedule | O::SchedulePause | O::ScheduleResume | O::ScheduleRun => {
                let o = self.resource_orchestrator(&r).await?;
                let schedule = s("schedule");
                if kind == O::ScheduleRun {
                    if let Some(request) = input["request"].as_str() {
                        let execution = o.run_schedule_now_with_key(&schedule, request).await?;
                        let receipt = o
                            .schedule_run_receipt(&schedule, request)?
                            .ok_or_else(|| anyhow::anyhow!("the execution receipt is missing"))?;
                        return Ok(json!({"task":execution,"receipt":receipt}));
                    }
                }
                let control = match kind {
                    O::Unschedule => Control::Unschedule { schedule },
                    O::SchedulePause => Control::PauseSchedule { schedule },
                    O::ScheduleResume => Control::ResumeSchedule { schedule },
                    O::ScheduleRun => Control::RunSchedule { schedule },
                    _ => unreachable!(),
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Submitted { task } => Ok(json!({ "task": task })),
                    _ => Ok(json!({})),
                }
            }
            O::Board => {
                let o = self.resource_orchestrator(&r).await?;
                self.resource_subscribers.subscribe(
                    ResourceKind::Project,
                    project.id.as_str(),
                    "orch",
                    r,
                );
                Ok(board_view(&o))
            }
            O::Sections => {
                let o = self.resource_orchestrator(&r).await?;
                self.resource_subscribers.subscribe(
                    ResourceKind::Project,
                    project.id.as_str(),
                    "orch",
                    r,
                );
                sections::on(&o, &self.engine, &s("op"), input["input"].clone())
            }
            O::Documents => {
                let o = self.resource_orchestrator(&r).await?;
                let designs = input["designs"] == true;
                documents::of(&o, &self.engine, &s("search"), designs).await
            }
            O::BoardNew | O::BoardRename | O::BoardDelete => {
                let o = self.resource_orchestrator(&r).await?;
                let control = match kind {
                    O::BoardNew => Control::AddBoard { goal: s("goal") },
                    O::BoardRename => Control::ChangeBoard {
                        board: s("board"),
                        change: match input.get("change") {
                            Some(change) => serde_json::from_value(change.clone())?,
                            None => ark_interact::ark_orchestrate::BoardChange::goal(s("goal")),
                        },
                    },
                    _ => Control::RemoveBoard { board: s("board") },
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Board(board) => Ok(serde_json::to_value(*board)?),
                    _ => Ok(json!({})),
                }
            }
            O::BoardAdd | O::BoardChange => {
                let o = self.resource_orchestrator(&r).await?;
                let control = if kind == O::BoardAdd {
                    Control::AddWork {
                        title: s("title"),
                        change: serde_json::from_value(input.clone())?,
                    }
                } else {
                    Control::ChangeWork {
                        item: s("item"),
                        change: serde_json::from_value(input["change"].clone())?,
                    }
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Work(work) => Ok(serde_json::to_value(*work)?),
                    _ => Ok(json!({})),
                }
            }
            O::BoardRemove | O::BoardGive => {
                let o = self.resource_orchestrator(&r).await?;
                let control = if kind == O::BoardRemove {
                    Control::RemoveWork { item: s("item") }
                } else {
                    Control::GiveWork {
                        item: s("item"),
                        agent: s("agent"),
                    }
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Submitted { task } => Ok(json!({ "task": task })),
                    _ => Ok(json!({})),
                }
            }
            O::SuspendAgent | O::ResumeAgent | O::TerminateAgent | O::MessageAgent => {
                let o = self.resource_orchestrator(&r).await?;
                let control = match kind {
                    O::SuspendAgent => Control::Suspend { agent: s("agent") },
                    O::ResumeAgent => Control::Resume { agent: s("agent") },
                    O::TerminateAgent => Control::Terminate { agent: s("agent") },
                    O::MessageAgent => {
                        let message = MessageInput::parse(&input)?;
                        match message.context {
                            None => Control::Message {
                                agent: message.agent,
                                text: message.text,
                                thread: message.thread,
                            },
                            Some(context) => Control::MessageWithContext {
                                agent: message.agent,
                                text: message.text,
                                context,
                                thread: message.thread,
                            },
                        }
                    }
                    _ => unreachable!(),
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Messaged { delivered, .. } => {
                        Ok(json!({ "delivered": delivered }))
                    }
                    _ => Ok(json!({})),
                }
            }
            O::Profiles => Ok(Value::Array(
                self.resource_orchestrator(&r)
                    .await?
                    .profiles()
                    .iter()
                    .map(|p| json!({ "name": p.name, "summary": p.summary }))
                    .collect(),
            )),
            O::Grants => Ok(serde_json::to_value(
                ark_sdk::prelude::ark_runtime::lasting_grants(
                    &self.engine.store,
                    project.id.as_str(),
                ),
            )?),
            O::GrantRemove => Ok(json!({
                "removed": ark_sdk::prelude::ark_runtime::remove_lasting_grant(
                    &self.engine.store, project.id.as_str(), &s("class"),
                )
            })),
            O::SkillPackages if input.get("source").is_some() => {
                let package =
                    ark_sdk::prelude::ark_runtime::skills::packages::preview(&s("source"))?;
                Ok(json!({"digest": package.digest()?, "package": package}))
            }
            O::SkillPackages if input.get("id").is_some() => Ok(serde_json::to_value(
                ark_sdk::prelude::ark_runtime::skills::packages::export(&self.engine, &s("id"))?,
            )?),
            O::SkillPackages => Ok(serde_json::to_value(ark_interact::skills::packages(
                &self.engine,
            )?)?),
            O::SkillPackageInstall if input.get("source").is_some() => {
                let engine = self.engine.clone();
                let project = project.id.clone();
                let source = s("source");
                let digest = s("digest");
                Ok(serde_json::to_value(
                    tokio::task::spawn_blocking(move || {
                        ark_sdk::prelude::ark_runtime::skills::packages::import(
                            &engine, &project, &source, &digest,
                        )
                    })
                    .await??,
                )?)
            }
            O::SkillPackageInstall => Ok(serde_json::to_value(
                ark_interact::skills::install_package(
                    self.engine.clone(),
                    project.id.clone(),
                    s("id"),
                    s("digest"),
                )
                .await?,
            )?),
            O::SkillPackageRemove => {
                ark_interact::skills::remove_package(self.engine.clone(), s("id")).await?;
                Ok(json!({}))
            }
            O::Skills => Ok(serde_json::to_value(ark_interact::skills::list_for(
                &self.engine,
                &project.id,
                &self.chat_skills,
            ))?),
            O::Models => Ok(serde_json::to_value(
                ark_interact::ark_sdk::prelude::ark_model::catalog().await,
            )?),
            O::Tools => {
                let mut actions =
                    ark_sdk::offered_tools_for(&self.engine, &project.id, &self.caps.per_agent)
                        .actions();
                actions.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(Value::Array(
                    actions
                        .iter()
                        .map(|d| {
                            json!({
                                "name": d.name, "summary": d.summary, "risk": d.risk, "input_schema": d.input_schema, "auto_eligible": d.auto_eligible, "person_only": d.person_only, "ask_each_time": d.ask_each_time,
                            })
                        })
                        .collect(),
                ))
            }
            O::Usage => {
                let conv = self.chat_conv(&r.location.session, "", true).await?;
                anyhow::ensure!(!conv.is_running(), "usage updates when this turn finishes");
                let usage = conv.ix.lock().await.usage_view();
                Ok(json!({ "usage": usage, "running": false }))
            }
            O::Artifacts => {
                let arts = self.engine.store.list_artifacts(&project.id)?;
                Ok(Value::Array(
                    arts.iter()
                        .map(|artifact| {
                            let summary = ArtifactSummary::from(artifact);
                            let mut value = serde_json::to_value(&summary)?;
                            let mut reference = r.clone();
                            reference.id = summary.id.clone();
                            value["ref"] = serde_json::to_value(reference)?;
                            anyhow::Ok(value)
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?,
                ))
            }
            O::Artifact => {
                let context = self.resource_execution_project(&r)?;
                let scope = if self
                    .engine
                    .store
                    .resolve_artifact(&context, r.id.trim_start_matches("art:"))?
                    .is_some()
                {
                    context
                } else {
                    project.id.clone()
                };
                let mut value = self.artifact_in(&scope, &r.id, &input)?;
                value["ref"] = serde_json::to_value(&r)?;
                if value["artifact"].is_object() {
                    value["artifact"]["ref"] = serde_json::to_value(&r)?;
                }
                Ok(value)
            }
            O::Invocation => {
                let id = r.id.trim_start_matches("inv:");
                let context = self.resource_execution_project(&r)?;
                Ok(serde_json::to_value(
                    self.engine.store.resolve_invocation(&context, id)?,
                )?)
            }
            O::Picture => {
                use base64::Engine as _;
                let id = r.id.trim_start_matches("inv:");
                let context = self.resource_execution_project(&r)?;
                anyhow::ensure!(
                    self.engine
                        .store
                        .resolve_invocation(&context, id)?
                        .is_some(),
                    "there is no invocation `{id}` in this project"
                );
                let picture = self
                    .engine
                    .picture(&r.id)
                    .ok_or_else(|| anyhow::anyhow!("that picture is no longer available"))?;
                Ok(json!({
                    "media_type": picture.media_type,
                    "data": base64::engine::general_purpose::STANDARD.encode(picture.bytes.as_slice()),
                }))
            }
            O::ComputerPicture => {
                use base64::Engine as _;
                let shot = self
                    .computer
                    .as_ref()
                    .and_then(|c| c.picture(&s("app")))
                    .ok_or_else(|| anyhow::anyhow!("no picture of {} yet", s("app")))?;
                Ok(json!({
                    "media_type": "image/png",
                    "data": base64::engine::general_purpose::STANDARD.encode(&shot.png),
                    "width": shot.width,
                    "height": shot.height,
                }))
            }
            O::RunAction => {
                let mut request = ActionRequestFence {
                    token: Arc::new(CancelToken::new()),
                    drained: false,
                };
                let result = self
                    .engine
                    .run_action_with_fence(
                        &project.id,
                        &s("action"),
                        input.get("input").cloned().unwrap_or(Value::Null),
                        input["approved"].as_bool().unwrap_or(false),
                        Some(request.token.clone()),
                    )
                    .await;
                let drained = request.token.wait_for_commit().await;
                request.drained = true;
                drained?;
                Ok(serde_json::to_value(result?)?)
            }
            O::Focus => {
                let conv = self.chat_conv(&r.location.session, "", true).await?;
                let value = input
                    .get("focus")
                    .ok_or_else(|| anyhow::anyhow!("focus is required"))?;
                let focus: Option<Focus> = serde_json::from_value(value.clone())?;
                if let Some(focus) = &focus {
                    crate::files::validate_focus(focus)?;
                }
                *conv.focus.lock().unwrap() = Some(focus);
                Ok(json!({}))
            }
            O::Extension => {
                let name = s("name");
                anyhow::ensure!(
                    r.id == name,
                    "the extension reference does not match `{name}`"
                );
                let handler = self
                    .handlers
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("no handler named `{name}`"))?;
                let Handler::Project(handler) = handler else {
                    anyhow::bail!("`{name}` is window-local")
                };
                handler(
                    ProjectHandlerCtx {
                        engine: self.engine.clone(),
                        project,
                        emitter: self.emitter_for(&r),
                        links: self.links(),
                    },
                    input.get("params").cloned().unwrap_or(Value::Null),
                )
                .await
            }
            browser_op @ (O::BrowserOpen
            | O::BrowserSnapshot
            | O::BrowserNavigate
            | O::BrowserResize
            | O::BrowserPointer
            | O::BrowserKey
            | O::BrowserText
            | O::BrowserWheel
            | O::BrowserBack
            | O::BrowserReload
            | O::BrowserStop
            | O::BrowserClose) => {
                use ark_sdk::prelude::ark_browser::get::{Unavailable, Unready};
                let Some(service) = self.browser.as_ref() else {
                    return match browser_op {
                        O::BrowserOpen | O::BrowserNavigate | O::BrowserSnapshot => {
                            Ok(serde_json::to_value(Unready::Unavailable {
                                why: Unavailable::Install,
                            })?)
                        }
                        _ => Err(anyhow::anyhow!(
                            "the Browser is not available on that computer"
                        )),
                    };
                };
                let surface = service.surface(&r.location.session);
                let not_ready = |why: Option<Unready>| match why {
                    Some(why) => serde_json::to_value(why).map_err(anyhow::Error::from),
                    None => Ok(json!({})),
                };
                match browser_op {
                    O::BrowserOpen | O::BrowserNavigate => {
                        not_ready(surface.open(&s("url")).await.map_err(anyhow::Error::msg)?)
                    }
                    O::BrowserSnapshot => Ok(serde_json::to_value(
                        surface
                            .snapshot(
                                n("width").unwrap_or(1280) as u32,
                                n("height").unwrap_or(900) as u32,
                            )
                            .await
                            .map_err(anyhow::Error::msg)?,
                    )?),
                    O::BrowserResize => {
                        surface
                            .resize(
                                n("width").unwrap_or(1280) as u32,
                                n("height").unwrap_or(900) as u32,
                                input["scale"].as_f64().unwrap_or(1.0),
                            )
                            .await
                            .map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserPointer => {
                        surface
                            .pointer(
                                &s("event"),
                                input["x"].as_f64().unwrap_or(0.0),
                                input["y"].as_f64().unwrap_or(0.0),
                                input["button"].as_str().unwrap_or("none"),
                                n("clicks").unwrap_or(1) as u8,
                            )
                            .await
                            .map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserKey => {
                        surface
                            .key(
                                &s("event"),
                                &s("key"),
                                &s("code"),
                                n("modifiers").unwrap_or(0) as u8,
                            )
                            .await
                            .map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserText => {
                        surface.text(&s("text")).await.map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserWheel => {
                        surface
                            .wheel(
                                input["x"].as_f64().unwrap_or(0.0),
                                input["y"].as_f64().unwrap_or(0.0),
                                input["dx"].as_f64().unwrap_or(0.0),
                                input["dy"].as_f64().unwrap_or(0.0),
                            )
                            .await
                            .map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserBack => {
                        surface.back().await.map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserReload => {
                        not_ready(surface.reload().await.map_err(anyhow::Error::msg)?)
                    }
                    O::BrowserStop => {
                        surface.stop().await.map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    O::BrowserClose => {
                        surface.close().await.map_err(anyhow::Error::msg)?;
                        Ok(json!({}))
                    }
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    /// Lock the current interaction for a request that changes it; refuse while a turn runs.
    async fn idle(&self) -> anyhow::Result<tokio::sync::OwnedMutexGuard<Interaction>> {
        let conv = self.cur();
        if conv.is_running() {
            anyhow::bail!("the agent is working; wait for the turn to finish or stop it");
        }
        Ok(conv.ix.clone().lock_owned().await)
    }

    fn worker_offers(&self) -> Vec<ark_sdk::prelude::ark_runtime::worker::WorkerOffer> {
        self.workers
            .as_ref()
            .map(|workers| workers.offers())
            .unwrap_or_default()
    }

    fn owns_setup_terminal(&self, terminal: &str, session: &str) -> bool {
        self.setup_terms
            .lock()
            .unwrap()
            .get(terminal)
            .is_some_and(|owner| owner == session)
            || self
                .worker_setup_owners
                .lock()
                .unwrap()
                .get(terminal)
                .is_some_and(|owners| owners.contains(session))
    }

    fn open_worker_setup(&self, session: &str, params: &Value) -> anyhow::Result<Value> {
        let text = |key: &str| params[key].as_str().unwrap_or("");
        let workers = self
            .workers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("this runtime offers no agent programs"))?;
        let setup = workers
            .setup(text("spec"), text("action"))
            .ok_or_else(|| anyhow::anyhow!("that agent program is not offered here"))?
            .map_err(anyhow::Error::msg)?;
        let size =
            |key: &str, default: u64| params[key].as_u64().unwrap_or(default).clamp(2, 1000) as u16;
        let record = self
            .engine
            .store
            .get_session(session)?
            .ok_or_else(|| anyhow::anyhow!("there is no chat `{session}` here"))?;
        let reference = ResourceRef {
            location: ResourceLocation {
                runtime: ark_interact::held::runtime_id(&self.engine),
                project: record["project"].as_str().unwrap_or_default().to_string(),
                session: session.to_string(),
            },
            kind: ResourceKind::Terminal,
            id: String::new(),
            authority: ResourceAuthority::Chat,
        };
        let spec = text("spec").to_string();
        // Hold this through process creation. Two clients asking at the same time must either
        // attach to the same terminal or see the one this call inserts.
        let mut worker_setups = self.worker_setup_terms.lock().unwrap();
        if let Some(existing) = worker_setups.get(&spec).cloned() {
            if let Some(opened) = self.terminals.opened(&existing) {
                if !opened.ended {
                    self.terminals.subscribe(
                        &reference.location.project,
                        &existing,
                        ResourceRef {
                            id: existing.clone(),
                            ..reference.clone()
                        },
                    );
                    self.worker_setup_owners
                        .lock()
                        .unwrap()
                        .entry(existing)
                        .or_default()
                        .insert(session.to_string());
                    let mut value = serde_json::to_value(&opened)?;
                    let mut attached = reference;
                    attached.id = opened.session;
                    value["ref"] = serde_json::to_value(attached)?;
                    return Ok(value);
                }
                self.terminals.close(&existing);
            }
            worker_setups.remove(&spec);
            self.worker_setup_owners.lock().unwrap().remove(&existing);
        }
        let opened = self.terminals.open_program(
            &self.feed,
            crate::terminal::Program {
                argv: &setup.argv,
                clear_env: setup.clear_env,
                env: &setup.env,
                cwd: setup.cwd,
                cols: size("cols", 80),
                rows: size("rows", 24),
                reference: reference.clone(),
            },
        )?;
        self.worker_setup_owners
            .lock()
            .unwrap()
            .entry(opened.session.clone())
            .or_default()
            .insert(session.to_string());
        worker_setups.insert(spec, opened.session.clone());
        let mut reference = reference;
        reference.id = opened.session.clone();
        let mut value = serde_json::to_value(opened)?;
        value["ref"] = serde_json::to_value(reference)?;
        Ok(value)
    }

    /// Whether a process ARK started here serves `port`; `None` when that cannot be told.
    pub(crate) async fn process_serves(&self, port: u16) -> Option<bool> {
        let processes = self.processes.clone();
        tokio::task::spawn_blocking(move || match processes {
            Some(p) => p.serves(port),
            None => Some(false),
        })
        .await
        .ok()
        .flatten()
    }

    /// Handle one request. Errors become `{ "error": … }` at the transport.
    pub async fn call(self: &Arc<Self>, method: &str, params: Value) -> anyhow::Result<Value> {
        // The person's chat may be held on another computer: its calls go there.
        if let Some(r) = self.held_route(method, &params).await {
            return r;
        }
        if let Some(value) = Box::pin(self.own_call(method, &params)).await? {
            return Ok(value);
        }
        match method {
            m if m.starts_with("chat_") => self.chat_call(m, &params).await,
            m if m.starts_with("copy_") => self.copy_call(m, &params).await,
            m if m.starts_with("project_resource") => self.chat_call(m, &params).await,
            other => anyhow::bail!("unknown method `{other}`"),
        }
    }

    fn vault(&self) -> Option<Vault> {
        let connections = self.caps.connections.as_ref()?;
        Some(Vault::new(
            self.engine.store.clone(),
            connections.secret_store(),
        ))
    }

    fn kept_vault(&self) -> anyhow::Result<Vault> {
        self.vault()
            .ok_or_else(|| anyhow::anyhow!("this app keeps no logins"))
    }

    /// Every item, with the agents that may always use it and the project each was allowed in.
    fn vault_items(&self, vault: &Vault) -> anyhow::Result<Vec<Value>> {
        let projects = self.engine.store.list_projects()?;
        vault
            .list()?
            .into_iter()
            .map(|item| {
                let allowed: Vec<Value> = vault
                    .allowed(&item.id)?
                    .into_iter()
                    .map(|a| {
                        let project = projects.iter().find(|p| p.id.as_str() == a.project);
                        json!({
                            "project": a.project,
                            "who": a.who,
                            "name": a.who.strip_prefix("agent:").unwrap_or("ARK"),
                            "in": project.map(|p| p.name.as_str()),
                        })
                    })
                    .collect();
                let mut shown = serde_json::to_value(&item)?;
                shown["allowed"] = json!(allowed);
                shown["held"] = json!(item.held().map(|held| match held {
                    SignInHeld::Stopped(stop) => json!(stop),
                    SignInHeld::TooSoon { .. } => Value::Null,
                }));
                Ok(shown)
            })
            .collect()
    }

    /// Keep an item: a new one, the one a `vault.ask` question wants, or (with `id` and no
    /// value) new words for one. A card sends the site and kind it shows, and they must be the
    /// question's: ids start again after a restart. Over an item that has a value the answer
    /// is `{replaces}` and nothing is written, until the person says `replace`.
    fn vault_save(&self, params: &Value) -> anyhow::Result<Value> {
        let vault = self.kept_vault()?;
        if !params["ask"].is_null() {
            let request = self.vault_question(&params["ask"])?;
            for shown in ["site", "kind"] {
                if params[shown] != request["input"][shown] {
                    anyhow::bail!("that question changed: open the chat again");
                }
            }
        }
        let fields = params;
        // Read by hand, so an error never echoes what the request held.
        let text = |k: &str| fields[k].as_str().unwrap_or("").to_string();
        let fields = Fields {
            kind: serde_json::from_value(fields["kind"].clone())
                .map_err(|_| anyhow::anyhow!("a login or a token"))?,
            site: text("site"),
            name: text("name"),
            user: text("user"),
            note: text("note"),
        };
        if let Some(id) = params["id"].as_str() {
            return Ok(json!(vault.edit(id, fields)?));
        }
        let replace = params["replace"].as_bool() == Some(true);
        match vault.save(fields, given_value(params)?, replace) {
            Ok(item) => Ok(json!(item)),
            Err(VaultError::Replaces(name)) => Ok(json!({ "replaces": name })),
            Err(e) => Err(e.into()),
        }
    }

    /// The request of the waiting `vault.ask` question `id`.
    fn vault_question(&self, id: &Value) -> anyhow::Result<Value> {
        let request = match id.as_u64() {
            Some(n) => self
                .approvals
                .lock()
                .unwrap()
                .get(&n)
                .map(|(shown, _)| shown["request"].clone()),
            None => self
                .kept_questions(&[])
                .into_iter()
                .find(|q| q["id"] == *id)
                .map(|q| q["request"].clone()),
        };
        request
            .filter(|r| r["action"] == json!(vault::ASK))
            .ok_or_else(|| anyhow::anyhow!("that question is not waiting on this computer"))
    }

    /// The calls this runtime answers itself, apart from `call` so that a chat call does not keep
    /// this large frame on the stack. `None`: not one of them.
    async fn own_call(
        self: &Arc<Self>,
        method: &str,
        params: &Value,
    ) -> anyhow::Result<Option<Value>> {
        let s = |k: &str| {
            params
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let n = |k: &str| params.get(k).and_then(|v| v.as_u64());
        let out = match method {
            "dictation_status" => {
                let mut state = match &self.transcription {
                    Some(provider) => serde_json::to_value(provider.state())?,
                    None => json!({ "status": "unavailable" }),
                };
                state["runtime"] = json!(ark_interact::held::runtime_id(&self.engine));
                Ok(state)
            }
            "dictation_begin" => self.dictation_begin(params),
            "dictation_chunk" => self.dictation_chunk(params),
            "dictation_cancel" => self.dictation_cancel(params),
            "dictation_preview" => self.dictation_preview(params).await,
            "dictation_finish" => self.dictation_finish(params).await,
            "hello" => {
                // The person's zone, as their browser says it: "at 9" is their 9 also when
                // this runtime runs elsewhere.
                if let Some(tz) = params.get("tz").and_then(Value::as_str) {
                    self.siblings.set_zone(Some(tz));
                }
                let cur = self.cur();
                let mut running = cur
                    .running
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|r| r.input.clone());
                // Everything up to `seq` is in this answer: stored turns through `summary`,
                // the running turn through `live`. A window ignores events at or below it.
                let (seq, mut live) = self.feed.position(&cur.session());
                // Read after `seq`: a question asked meanwhile is here and may also arrive as
                // an event (the window shows it once), never in neither.
                let mut pending: Vec<Value> = self
                    .approvals
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(id, (req, _))| json!({ "id": id, "request": req["request"], "line": req["line"], "title": req["title"], "choices": req["choices"], "session": req["session"], "chat": req["chat"], "project": req["project"] }))
                    .collect();
                pending.extend(self.kept_questions(&pending));
                pending.extend(self.held_questions());
                let mut summary = self.summary();
                if let Some(chat) = self.shown_held() {
                    (summary, running, live) = self.held_hello(&chat);
                }
                Ok(json!({
                    "summary": summary,
                    "ui": self.info,
                    "commands": self.commands,
                    "agent_commands": ark_interact::AGENT_CHAT_COMMANDS,
                    "running": running,
                    "live": live,
                    "seq": seq,
                    "approvals": pending,
                    "working": self.working(),
                    "computer": self.computer_user(),
                    "computer_hazard": self.computer_hazard(),
                    // How the window names a file before opening it: one list, ark-files'.
                    "file_kinds": ark_sdk::prelude::ark_files::extensions()
                        .into_iter()
                        .map(|(e, k)| (e.to_string(), json!(k.as_str())))
                        .collect::<serde_json::Map<_, _>>(),
                    // What each kind is called, for cards and tabs.
                    "kind_nouns": ark_sdk::prelude::ark_files::Kind::ALL
                        .iter()
                        .map(|k| (k.as_str().to_string(), json!(k.noun())))
                        .collect::<serde_json::Map<_, _>>(),
                    "version": env!("CARGO_PKG_VERSION"),
                    "project_terminal": true,
                    // `lower_agents` (ADR 0175): a computer without this key refuses it.
                    "agent_change": true,
                    "agent_move": true,
                    // `GET /ports/v1/<port>` carries a loopback port of this computer
                    // (ADR 0164).
                    "ports": true,
                    // What a runtime this computer joined may open here (`hub_scope`): it tells
                    // an older computer, which opens none of it, from this one.
                    "opens": ["file", "terminal", "browser"],
                    "file_snapshots": cfg!(unix),
                    // `submit_task` and `work_admit` take `task.images` (ADR 0121). A runtime
                    // without this key drops them without saying so.
                    "images": true,
                    // A file location may name an agent's chat, and the files are then in
                    // that agent's folder (ADR 0124). A runtime without this key refuses it.
                    "agent_chat_files": true,
                    // Settings, Vault: only where the app keeps secrets.
                    "vault": self.caps.connections.is_some(),
                    // This runtime's store id: another runtime knows it by this (ADR 0052).
                    "runtime": ark_interact::held::runtime_id(&self.engine),
                }))
            }
            // The person takes the screen back from the agent using it: its next action there
            // fails and it carries on without it.
            "computer_stop" => match &self.computer {
                Some(c) => Ok(json!({ "stopped": c.take_back() })),
                None => anyhow::bail!("this app does not use the computer"),
            },
            "computer_check" => match &self.computer {
                Some(c) => Ok(serde_json::to_value(
                    c.check_message_again().await.map_err(anyhow::Error::msg)?,
                )?),
                None => anyhow::bail!("this app does not use the computer"),
            },
            "computer_review" => match &self.computer {
                Some(c) => Ok(serde_json::to_value(
                    c.review_message_block().map_err(anyhow::Error::msg)?,
                )?),
                None => anyhow::bail!("this app does not use the computer"),
            },
            "computer_acknowledge" => match &self.computer {
                Some(c) => {
                    anyhow::ensure!(
                        params["accepted_unverified"].as_bool() == Some(true),
                        "review the message app before allowing new drafts"
                    );
                    let status = c
                        .acknowledge_message_block(&s("token"))
                        .map_err(anyhow::Error::msg)?;
                    Ok(
                        json!({"status":"acknowledged","verified":false,"retry_allowed":false,"app":status.app,"kind":status.kind}),
                    )
                }
                None => anyhow::bail!("this app does not use the computer"),
            },
            "computer_context" => Ok(serde_json::to_value(self.computer_context())?),
            // Where a new chat can run (ADR 0052): this computer, by its name, and the person's
            // other computers with how each is.
            "places" => {
                let places: Vec<Value> = self
                    .other_places()
                    .into_iter()
                    .map(|l| json!({ "name": l.name, "state": l.state, "project_terminal": l.project_terminal }))
                    .collect();
                Ok(
                    json!({ "here": Self::here_name(), "places": places, "can_add": self.computers.get().is_some() }),
                )
            }
            // Settings › Computers (ADR 0052): the person's computers, adding one over SSH, and
            // taking one away.
            // The person is back at a window, or its network changed (ADR 0052, Wake).
            "links_wake" => Ok(json!({ "woken": self.links.wake() })),
            "computers" => {
                let c = self.computers.get();
                Ok(json!({
                    "can_add": c.is_some(),
                    // A computer can join by dialing out here (ADR 0138).
                    "can_invite": c.is_some_and(|c| c.can_invite()),
                    "join_command": c.and_then(|c| c.join_command()),
                    // The account lists the computers and the team in its own place: this
                    // page does not list them a second time (ADR 0147).
                    "account_hub": self.account_hubs.load(std::sync::atomic::Ordering::SeqCst) > 0,
                    "computers": c.map(|c| c.list()).unwrap_or_default(),
                    // "Keep agents on": `null` is this computer.
                    "home": self.home_computer(),
                    "here": self.home_here(),
                    "stays": self.home_stays(),
                }))
            }
            "home_computer" => {
                self.set_home_computer(params["place"].as_str(), params["all"] == true)
            }
            // A code a computer trades to join this runtime, and when it ends (ADR 0138).
            "computer_invite" => {
                let c = self
                    .computers
                    .get()
                    .ok_or_else(|| anyhow::anyhow!("this app does not add computers"))?;
                let (code, ends_ms) = c.invite()?;
                Ok(json!({ "code": code, "ends_ms": ends_ms }))
            }
            // What this computer lends the runtime it joined, and the switch (ADR 0149).
            "lend_offers" | "lend_sign_ins" => self.lend_call(method, params).await,
            // The runtime this one joined removed it: sign that runtime out here (ADR 0138).
            "hub_leave" => {
                crate::dial::removed(self.engine.store.root(), self.dial_secrets().as_ref())?;
                Ok(json!({}))
            }
            // The runtime this one joined asks for its agents (ADR 0139).
            "hub_agents" => {
                self.hub_agents(&s("origin"), params["copies"].as_bool() == Some(true))
                    .await
            }
            // What the person tells every agent, on every computer of theirs (ADR 0171).
            "instructions" => Ok(json!({
                "text": instructions::read(&self.engine.store)?.text,
                "max": instructions::MAX_CHARS,
            })),
            "instructions_set" => {
                let text = params["text"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("which words?"))?;
                instructions::set(&self.engine.store, text, ark_os::time::now_ms() as i64)?;
                self.share_instructions();
                Ok(json!({}))
            }
            "instructions_share" => self.instructions_shared(params.clone()),
            // Work this computer's agent handed to another computer ended there (ADR 0140).
            "hub_reached_done" => self.hub_reached_done(params).await,
            // A server on another computer, opened here as localhost (ADR 0164).
            "port_open" => {
                let runtime = s("runtime");
                let place = self
                    .links
                    .name_of(&runtime)
                    .ok_or_else(|| anyhow::anyhow!("that computer is not linked here"))?;
                let port = n("port")
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|p| *p != 0)
                    .ok_or_else(|| anyhow::anyhow!("which port?"))?;
                anyhow::ensure!(
                    self.links.ports(&place),
                    "Update ARK on {place} to open its ports"
                );
                let client = self
                    .links
                    .port_client(&place)
                    .ok_or_else(|| anyhow::anyhow!("{place} is not linked here"))?;
                // Also refuses ARK's own ports there.
                let there = client.port_probe(port).await?;
                anyhow::ensure!(
                    there["listening"] == true,
                    "Nothing answers on port {port} of {place}"
                );
                anyhow::ensure!(
                    params["offered"] != true || there["ark"] != false,
                    "Port {port} of {place} is not a server ARK started. Type localhost:{port} in the Browser to open it"
                );
                let here = self.forwards.open(self.links.clone(), &place, port).await?;
                Ok(json!({ "port": here, "there": port }))
            }
            // The computers on this one's tailnet that are on, for Add a computer.
            "computer_tailnet" => match self.computers.get() {
                Some(_) => Ok(json!(ark_reach::tailnet::read().await)),
                None => Ok(json!(ark_reach::tailnet::Tailnet::On {
                    computers: Vec::new()
                })),
            },
            "computer_tailnet_on" => match self.computers.get() {
                Some(_) => match ark_reach::tailnet::turn_on().await {
                    Ok(()) => Ok(json!({})),
                    Err(why) => Err(anyhow::anyhow!(why)),
                },
                None => Err(anyhow::anyhow!("this app does not add computers")),
            },
            "computer_hosts" => match self.computers.get() {
                Some(c) => Ok(json!(c.hosts().await)),
                None => Ok(json!([])),
            },
            // A computer at an address, with a code made there.
            "computer_add" if s("target").starts_with("http") => {
                let c = self
                    .computers
                    .get()
                    .ok_or_else(|| anyhow::anyhow!("this app does not add computers"))?;
                let name = c.add_address(&s("target"), &s("code")).await?;
                self.emit(json!({ "kind": "computer_setup", "target": s("target"), "done": true, "name": name }));
                Ok(json!({ "name": name }))
            }
            "computer_add" => {
                let c = self
                    .computers
                    .get()
                    .ok_or_else(|| anyhow::anyhow!("this app does not add computers"))?;
                let token = format!("ark-{}", &ark_interact::held::runtime_id(&self.engine)[..8]);
                let me = Arc::downgrade(self);
                c.add(
                    &s("target"),
                    token,
                    Arc::new(move |v: Value| {
                        if let Some(h) = me.upgrade() {
                            h.emit(v);
                        }
                    }),
                )?;
                Ok(json!({ "started": true }))
            }
            "computer_remove" => {
                self.remove_computer(
                    &s("name"),
                    params["delete_store"].as_bool().unwrap_or(false),
                    params["here_only"].as_bool().unwrap_or(false),
                )
                .await?;
                Ok(json!({}))
            }
            // The command a setup step left for the person, in a terminal on this computer:
            // `ssh` asking about a host key, `sudo` to keep the service running after logout.
            "computer_terminal" => {
                let argv = self
                    .computers
                    .get()
                    .and_then(|c| c.terminal_for(&s("target")))
                    .ok_or_else(|| anyhow::anyhow!("nothing to answer for {}", s("target")))?;
                let home = ark_os::dirs::home().unwrap_or_else(std::env::temp_dir);
                let size = |k: &str, d: u64| n(k).unwrap_or(d).clamp(2, 1000) as u16;
                let reference = ResourceRef {
                    location: self.location_of(&self.cur()),
                    kind: ResourceKind::Terminal,
                    id: String::new(),
                    authority: ResourceAuthority::Chat,
                };
                let opened = self.terminals.open_program(
                    &self.feed,
                    crate::terminal::Program {
                        argv: &argv,
                        clear_env: false,
                        env: &[],
                        cwd: home,
                        cols: size("cols", 80),
                        rows: size("rows", 24),
                        reference: reference.clone(),
                    },
                )?;
                self.setup_terms
                    .lock()
                    .unwrap()
                    .insert(opened.session.clone(), reference.location.session.clone());
                let mut value = serde_json::to_value(&opened)?;
                let mut reference = reference;
                reference.id = opened.session;
                value["ref"] = serde_json::to_value(reference)?;
                Ok(value)
            }
            // Every chat running a turn now (`{session, title, project, input}`).
            "working" => Ok(Value::Array(self.working())),
            "summary" => Ok(self.summary()),
            // `ask: false`: nobody can answer this turn's questions (a one-shot client), so its
            // state-changing actions are refused, not asked.
            // One send for every client (ADR 0143). `session` names the chat (`chat_send` is the
            // same with `session` required); without it, the window's chat. A turn running there
            // takes the message next, never drops it.
            "send" | "chat_send" => {
                let session = s("session");
                let _quiet = self.switching.lock().await;
                let conv = if session.is_empty() {
                    anyhow::ensure!(method == "send", "which chat?");
                    self.cur()
                } else {
                    self.chat_conv(&session, &s("model"), true).await?
                };
                let sent = self
                    .send_message(conv, send::Message::from_params(params)?)
                    .await?;
                Ok(sent.answer())
            }
            // `session` names a chat working in the background; default the current one.
            "steer" => {
                let text = s("text");
                match self.conv_for(params).running.lock().unwrap().as_ref() {
                    Some(r) => {
                        r.ctl.steer.push(text);
                        Ok(json!({ "queued": true }))
                    }
                    None => anyhow::bail!("no turn is running"),
                }
            }
            "cancel" => {
                let token = self
                    .conv_for(params)
                    .running
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|r| r.ctl.cancel.clone());
                if let Some(token) = token {
                    token.cancel_and_wait().await?;
                }
                Ok(json!({}))
            }
            // What waits for the person in any project (ADR 0043): the same list as `/waiting`.
            // `done: true` adds what was done and read (ADR 0183).
            "attention" => {
                let (engine, labels) = (&self.engine, &self.labels);
                Ok(serde_json::to_value(if params["done"] == true {
                    ark_interact::attention::try_done(engine, labels)?
                } else {
                    ark_interact::attention::try_list(engine, labels)?
                })?)
            }
            // Notifications to this device (ADR 0047). `_by` and `_origin` come from the server:
            // the token or session that asked, and the address the page has.
            "push_key" => Ok(json!({ "key": self.notifier.public_key() })),
            "push_add" => {
                let added = self.notifier.add(
                    &params["subscription"],
                    &s("name"),
                    params["_by"].as_str().unwrap_or("local"),
                    &s("_origin"),
                    params["renew"].as_bool().unwrap_or(false),
                )?;
                // Removed from another device: it stays removed until turned on here.
                Ok(json!({ "ok": true, "removed": !added }))
            }
            // Devices signed in with a code, and signing one out (ADR 0047).
            "devices_signed_in" => Ok(self.notifier.signed_in()),
            "device_sign_out" => Ok(json!(self.notifier.sign_out(&s("name"))?)),
            "push_remove" => Ok(json!(match params["id"].as_str() {
                Some(id) => self.notifier.remove_id(id),
                None => self.notifier.remove(&s("endpoint")),
            })),
            "push_devices" => Ok(self.notifier.listed()),
            "push_here" => {
                self.notifier
                    .in_view(&s("endpoint"), params["visible"].as_bool().unwrap_or(false));
                Ok(json!({ "ok": true }))
            }
            // This runtime's items and the linked runtimes' (ADR 0043 step 4), with what is wrong
            // with a link, if anything. `attention` stays this runtime's own: a runtime that
            // links this one reads it, and its devices hear only of its own items and those of
            // the computers that joined it (ADR 0140).
            "attention_all" => {
                let links = self.links();
                let (engine, labels) = (&self.engine, &self.labels);
                let mut items = if params["done"] == true {
                    ark_interact::attention::try_done_everywhere(engine, labels, &links)?
                } else {
                    ark_interact::attention::try_everywhere(engine, labels, &links)?
                };
                self.once_or_no_from_joined(&mut items);
                Ok(json!({
                    "items": items,
                    "notes": ark_interact::attention::link_notes(&links, false),
                    "away": ark_interact::attention::away(&links),
                }))
            }
            // Answering a question on another runtime: there, by its kept question's id.
            "attention_answer" => {
                let decision: ApprovalDecision =
                    serde_json::from_value(params["decision"].clone())?;
                self.links()
                    .answer(&s("runtime"), &s("id"), decision)
                    .await?;
                Ok(json!({ "ok": true }))
            }
            // Opening an item where it is, in this window: that runtime's page, on the item. Only
            // a window can; a browser shows the item's words instead (`attention_open`).
            "attention_go" => {
                let (links, runtime) = (self.links(), s("runtime"));
                let (url, token) = links
                    .page(&runtime)
                    .ok_or_else(|| anyhow::anyhow!("{runtime} is not linked here"))?;
                crate::remote::visit_item(&url, &token, &s("id"))
                    .await
                    .map_err(|e| anyhow::anyhow!(links.words(&runtime, &e)))?;
                Ok(json!({}))
            }
            // A window shows this chat to the person: what was posted there is seen.
            "attention_seen" => {
                let n = ark_interact::attention::seen_chat(&self.engine, &s("session"));
                if n > 0 {
                    self.emit(json!({ "kind": "attention" }));
                }
                Ok(json!(n))
            }
            // Undo of a clear. Its own call, so a runtime from before ADR 0183 refuses it in
            // place of clearing again.
            "attention_restore" => {
                let (runtime, id) = (s("runtime"), s("id"));
                if runtime.is_empty() {
                    ark_interact::attention::restore(&self.engine, &id)?;
                    self.emit(json!({ "kind": "attention" }));
                } else {
                    self.links().restore(&runtime, &id).await?;
                }
                Ok(json!({}))
            }
            // Open or clear one item. Opening a result or a failure marks it read; the window
            // then shows its words or where it lives (its chat, or its agent's task).
            // On another runtime: there.
            "attention_open" | "attention_clear" if !s("runtime").is_empty() => {
                let links = self.links();
                if method == "attention_clear" {
                    links.clear(&s("runtime"), &s("id")).await?;
                    return Ok(Some(json!({})));
                }
                links.open(&s("runtime"), &s("id")).await
            }
            "attention_open" | "attention_clear" => {
                let id = s("id");
                let item = ark_interact::attention::try_done(&self.engine, &self.labels)?
                    .into_iter()
                    .find(|i| i.id == id)
                    .ok_or_else(|| anyhow::anyhow!("that is no longer waiting"))?;
                if method == "attention_clear" {
                    ark_interact::attention::clear(&self.engine, &item)?;
                    self.emit(json!({ "kind": "attention" }));
                } else if !item.is_question() && item.is_unread() {
                    ark_interact::attention::see(&self.engine, &item)?;
                    self.emit(json!({ "kind": "attention" }));
                }
                let text = ark_interact::attention::text(&self.engine, &item);
                let mut v = serde_json::to_value(item)?;
                v["text"] = json!(text);
                Ok(v)
            }
            "approve" => {
                let decision: ApprovalDecision =
                    serde_json::from_value(params["decision"].clone())?;
                // A question a task kept, whose run is gone (a restart): its id is a string.
                if let Some(question) = params["id"].as_str() {
                    let kept = self.kept_question(question);
                    answered_here(kept.as_ref().map(|(_, class)| class.as_str()))?;
                    let asked = kept.filter(|_| decision == ApprovalDecision::Deny);
                    self.orchs.answer(question, decision).inspect_err(|e| {
                        // Not found, or answered: the card is dead in every window.
                        if e.downcast_ref::<ark_interact::ark_orchestrate::OrchError>()
                            .is_none_or(|e| {
                                matches!(
                                    e,
                                    ark_interact::ark_orchestrate::OrchError::AlreadyAnswered
                                )
                            })
                        {
                            self.emit(json!({ "kind": "approval_closed", "id": question }));
                        }
                    })?;
                    if let Some((task, class)) = asked {
                        self.learn_in_task(
                            &task,
                            Signal::Denied {
                                task: task.clone(),
                                class,
                            },
                        );
                    }
                    self.emit(json!({ "kind": "approval_closed", "id": question }));
                    return Ok(Some(json!({})));
                }
                let id = n("id").unwrap_or(0);
                if let Some((shown, _)) = self.approvals.lock().unwrap().get(&id) {
                    answered_here(shown["request"]["class"].as_str())?;
                }
                let taken = self.approvals.lock().unwrap().remove(&id);
                match taken {
                    Some((shown, reply)) => {
                        self.send_answer(id, &shown, reply, decision)?;
                        if decision == ApprovalDecision::Deny {
                            let request = &shown["request"];
                            if let (Some(task), Some(class)) =
                                (request["task"].as_str(), request["class"].as_str())
                            {
                                let denied = Signal::Denied {
                                    task: task.to_string(),
                                    class: class.to_string(),
                                };
                                self.learn_in_task(task, denied);
                            }
                        }
                        self.emit(json!({ "kind": "approval_closed", "id": id }));
                        Ok(json!({}))
                    }
                    None => anyhow::bail!("that approval is no longer pending"),
                }
            }
            "command" => {
                let line = s("line");
                let mut ix = self.idle().await?;
                let reply = ix.execute(&line).await;
                self.refresh_with(&ix).await;
                drop(ix);
                if let Some(Effect::Submit(text)) = &reply.effect {
                    self.start_turn(text.clone(), true)?;
                }
                // `/resume` of a chat held on another computer: it opens there.
                if let Some(Effect::Open(id)) = &reply.effect {
                    if let Some(chat) = ark_interact::held::get(&self.engine, id) {
                        self.held_open(chat).await?;
                        return Ok(Some(serde_json::to_value(reply)?));
                    }
                }
                // A list read while a held chat is shown leaves it shown.
                if self.held.lock().unwrap().is_none() {
                    self.emit(json!({ "kind": "summary", "summary": self.summary() }));
                }
                Ok(serde_json::to_value(reply)?)
            }
            // Read from the store, so lists stay current while turns run. A chat running a turn
            // now says `working: true`.
            "agent_contacts" => {
                let project = s("project");
                anyhow::ensure!(
                    self.engine
                        .store
                        .get_project(&ProjectId(project.clone()))?
                        .is_some(),
                    "there is no project `{project}` here"
                );
                Ok(serde_json::to_value(
                    ark_interact::ark_orchestrate::agent_contacts(&self.engine.store, &project)?,
                )?)
            }
            // An agent's chats (Search, the Chats menu), whichever chat the window shows: a
            // resource call goes by the shown chat's computer, this one is answered here.
            // An agent that lives on another computer lists its chats from there.
            "agent_chats" => match self.placed_chats(&s("project"), &s("agent")).await? {
                Some(rows) => Ok(rows),
                None => self.project_agent_conversations(&s("project"), &s("agent")),
            },
            // What agents said to each other (ADR 0119), read from the store like the contacts:
            // a chat's lines, and the messages between two agents.
            "exchange_lines" | "exchange_talk" => {
                let project = s("project");
                anyhow::ensure!(
                    self.engine
                        .store
                        .get_project(&ProjectId(project.clone()))?
                        .is_some(),
                    "there is no project `{project}` here"
                );
                if method == "exchange_lines" {
                    let chat = Some(s("session")).filter(|c| !c.is_empty());
                    Ok(serde_json::to_value(ark_interact::exchanges::lines(
                        &self.engine,
                        &project,
                        &s("agent"),
                        chat.as_deref(),
                    )?)?)
                } else {
                    Ok(serde_json::to_value(ark_interact::exchanges::talk(
                        &self.engine,
                        &project,
                        &s("a"),
                        &s("b"),
                    )?)?)
                }
            }
            "agents" if params["all"].as_bool() == Some(true) => self.all_agents_placed().await,
            "agent_move" => self.agent_move(params).await,
            // Puts back what an agent changed on the person's turn (ADR 0175). Only the
            // person's window asks; no tool, hub or member reaches it.
            "agent_change_undo" => self.agent_change_undo(params).await,
            "agent_change_state" => self.agent_change_state(params),
            // An agent the sidebar lists, in its own folder whichever chat is shown: Delete
            // ends it (its chats stay), Undo brings it back as it was (ADR 0112).
            "groups" | "group_create" | "group_update" | "group_delete" | "group_messages"
            | "group_send" => self.group_call(method, params).await,
            "agent_end" | "agent_restore" => {
                let project = s("project");
                let agent = s("agent");
                let forget = params["forget"] == true;
                if method == "agent_end" && self.placed_end(&project, &agent, forget).await? {
                    return Ok(Some(json!({})));
                }
                if method == "agent_restore" && self.placed_restore(&project, &agent).await? {
                    return Ok(Some(json!({})));
                }
                let top = self
                    .engine
                    .store
                    .get_project(&ProjectId(project.clone()))?
                    .filter(|p| p.parent.is_none())
                    .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
                let o = self.siblings.project_orchestrator(&top.id)?;
                if method == "agent_end" {
                    self.control_on(
                        &o,
                        Control::Terminate {
                            agent: agent.clone(),
                        },
                    )
                    .await?;
                    self.placed_ended_clear(&project, &agent);
                } else {
                    let record = o
                        .agents()
                        .into_iter()
                        .find(|a| a.name == agent)
                        .ok_or_else(|| anyhow::anyhow!("no agent `{agent}` in `{project}`"))?;
                    self.control_on(&o, Control::Spawn(Box::new(record.spec)))
                        .await?;
                }
                Ok(json!({}))
            }
            // The schedules of one of this computer's top folders, from the window's Schedules
            // view, whichever chat is shown (ADR 0151). The hub and members never reach it.
            "folder_schedule" => {
                let project = s("project");
                // An agent that runs on another computer: its schedules are read and changed
                // there, through the chat held on it.
                if !s("place").is_empty() {
                    let input = params.get("input").cloned().unwrap_or_else(|| json!({}));
                    return Ok(Some(
                        self.placed_schedule(&project, &s("place"), &s("op"), &input)
                            .await?,
                    ));
                }
                let top = self
                    .engine
                    .store
                    .get_project(&ProjectId(project.clone()))?
                    .filter(|p| p.parent.is_none())
                    .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
                let o = self.siblings.project_orchestrator(&top.id)?;
                let input = params.get("input").cloned().unwrap_or_else(|| json!({}));
                let schedule = input["schedule"].as_str().unwrap_or_default().to_string();
                let control = match s("op").as_str() {
                    "list" => {
                        return Ok(Some(serde_json::to_value(
                            ark_interact::orchestration::schedules(&o, None),
                        )?));
                    }
                    "calendar" => {
                        return Ok(Some(ark_interact::orchestration::schedule_calendar_of(
                            &o, &input,
                        )?));
                    }
                    "set" => {
                        let set = serde_json::from_value(input)?;
                        return Ok(Some(serde_json::to_value(
                            ark_interact::orchestration::set_schedule(&o, set)?,
                        )?));
                    }
                    "pause" => Control::PauseSchedule { schedule },
                    "resume" => Control::ResumeSchedule { schedule },
                    "run" => Control::RunSchedule { schedule },
                    "delete" => Control::Unschedule { schedule },
                    other => anyhow::bail!("there is no schedule operation `{other}`"),
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Submitted { task } => Ok(json!({ "task": task })),
                    _ => Ok(json!({})),
                }
            }
            // A project's boards, their items and pages, read and changed from any view: the
            // window need not show that project.
            "folder_board" => {
                let project = s("project");
                let op = s("op");
                let input = params.get("input").cloned().unwrap_or_else(|| json!({}));
                if !s("place").is_empty() {
                    return Ok(Some(
                        self.placed_board(&project, &s("place"), &op, input).await?,
                    ));
                }
                let top = self
                    .engine
                    .store
                    .get_project(&ProjectId(project.clone()))?
                    .filter(|p| p.parent.is_none())
                    .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
                let o = self.siblings.project_orchestrator(&top.id)?;
                let text = |k: &str| input[k].as_str().unwrap_or_default().to_string();
                let control = match op.as_str() {
                    "list" => return Ok(Some(board_view(&o))),
                    "add" => Control::AddWork {
                        title: text("title"),
                        change: serde_json::from_value(input.clone())?,
                    },
                    "change" => Control::ChangeWork {
                        item: text("item"),
                        change: serde_json::from_value(input["change"].clone())?,
                    },
                    "give" => Control::GiveWork {
                        item: text("item"),
                        agent: text("agent"),
                    },
                    "remove" => Control::RemoveWork { item: text("item") },
                    "board_add" => Control::AddBoard { goal: text("goal") },
                    "board_change" => Control::ChangeBoard {
                        board: text("board"),
                        change: serde_json::from_value(input["change"].clone())?,
                    },
                    "board_remove" => Control::RemoveBoard {
                        board: text("board"),
                    },
                    other => anyhow::bail!("there is no board operation `{other}`"),
                };
                match self.control_on(&o, control).await? {
                    ControlOutcome::Work(work) => {
                        let runs = work.tasks.iter();
                        let runs: Vec<_> = runs
                            .filter_map(|id| o.task(id).map(|run| (id.clone(), run)))
                            .collect();
                        Ok(item_json(&work, &runs))
                    }
                    ControlOutcome::Board(board) => Ok(serde_json::to_value(*board)?),
                    _ => Ok(json!({})),
                }
            }
            "folder_sections" => self.folder_sections(&s("project"), params).await,
            "folder_plugins" => self.folder_plugins(&s("project"), params),
            "plugin_call" => self.plugin_call(&s("handle"), params),
            "folder_documents" => self.folder_documents(&s("project"), params).await,
            // The person's connected calendar for the Schedules calendar, read only. `connect`
            // is the one state only the person can end: no account, or a sign-in to make again.
            "calendar_events" => self.connected_calendar(&s("from"), &s("to")).await,
            // The folder one agent works in: a path of its own, or null for its project's.
            "agent_folder" => {
                let project = s("project");
                let agent = s("agent");
                let path = Self::folder_change(params.get("path"), true)?.flatten();
                if let Some(answer) = self.placed_folder(&project, &agent, path).await? {
                    return Ok(Some(answer));
                }
                let top = self
                    .engine
                    .store
                    .get_project(&ProjectId(project.clone()))?
                    .filter(|p| p.parent.is_none())
                    .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
                let o = self.siblings.project_orchestrator(&top.id)?;
                self.agent_folder_of(&o, &agent, Some(path))
            }
            "sessions" if params["general"].as_bool() == Some(true) => {
                Ok(serde_json::to_value(self.general_sessions()?)?)
            }
            "sessions" => {
                use ark_interact::interaction::{list_sessions, project_sessions};
                let current = self.session_id();
                // One project's (by id), the current project's, or every project's.
                let project = s("project");
                let list = if !project.is_empty() {
                    project_sessions(&self.engine, &project, &current)?
                } else {
                    let all = params.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
                    let here = self.project()?.id;
                    list_sessions(&self.engine, (!all).then_some(&here), &current)?
                };
                let working: Vec<String> = self
                    .working()
                    .iter()
                    .filter_map(|w| w["session"].as_str().map(str::to_string))
                    .collect();
                let mut v = serde_json::to_value(list)?;
                let held_shown = self.held.lock().unwrap().is_some();
                for row in v.as_array_mut().into_iter().flatten() {
                    if row["id"]
                        .as_str()
                        .is_some_and(|id| working.iter().any(|w| w == id))
                    {
                        row["working"] = json!(true);
                    }
                    if held_shown {
                        row["current"] = json!(false);
                    }
                }
                // Chats held on other computers, in the same list, newest first.
                let scope = if !project.is_empty() {
                    Some(project)
                } else if params.get("all").and_then(|v| v.as_bool()).unwrap_or(false) {
                    None
                } else {
                    Some(self.project()?.id.as_str().to_string())
                };
                let held = self.held_rows(scope.as_deref());
                if !held.is_empty() {
                    let rows = v.as_array_mut().expect("a list");
                    rows.extend(held);
                    rows.sort_by(|a, b| {
                        b["updated_at"]
                            .as_str()
                            .unwrap_or("")
                            .cmp(a["updated_at"].as_str().unwrap_or(""))
                    });
                }
                Ok(v)
            }
            "projects" => Ok(serde_json::to_value(
                ark_interact::interaction::list_projects(&self.engine, &self.project()?.id)?,
            )?),
            "models" => {
                let backends = Box::pin(ark_interact::ark_sdk::prelude::ark_model::catalog()).await;
                // A provider connected since the start: with no model yet, it gives one.
                if self.pick_default.load(Ordering::Relaxed) {
                    let conv = self.cur();
                    let mut ix = conv.ix.lock().await;
                    if !ix.ark().router().chosen() && ix.settle_default_model(&backends)?.is_some()
                    {
                        conv.note(&ix);
                        drop(ix);
                        self.emit(json!({ "kind": "summary", "summary": self.summary() }));
                    }
                }
                Ok(serde_json::to_value(backends)?)
            }
            "worker_offers" => Ok(serde_json::to_value(self.worker_offers())?),
            "worker_setup" => self.open_worker_setup(&self.session_id(), params),
            // Saved API keys (ark-connect): which providers have one, save one (checked with
            // the provider first), forget one. Without connections, keys come from the
            // environment only and these refuse.
            "model_accounts"
            | "model_account_key"
            | "model_account_add"
            | "model_account_rename"
            | "model_account_reconnect"
            | "model_account_remove"
            | "model_account_usage" => self.model_account_call(method, params).await,
            "api_keys" => {
                let keys = self.api_keys();
                Ok(json!({
                    "can_save": keys.is_some(),
                    "saved": keys.map(|k| k.saved()).unwrap_or_default(),
                }))
            }
            "api_key_save" => {
                let keys = self.api_keys().ok_or_else(|| {
                    anyhow::anyhow!(
                        "this app keeps no keys; set the provider's environment variable"
                    )
                })?;
                let provider = s("provider");
                keys.save(&provider, &s("key")).await?;
                let mut reply = json!({ "saved": keys.saved() });
                if provider == "opencode-go" {
                    reply["verified"] = json!(false);
                }
                Ok(reply)
            }
            "api_key_forget" => {
                let keys = self
                    .api_keys()
                    .ok_or_else(|| anyhow::anyhow!("this app keeps no keys"))?;
                keys.forget(&s("provider"))?;
                Ok(json!({ "saved": keys.saved() }))
            }
            // The Vault (ADR 0179). A value comes in on `vault_save` or `vault_replace` and
            // goes to the secret store; no call gives one back, and nothing is emitted.
            "vault_list" => match self.vault() {
                Some(vault) => Ok(json!({ "can_save": true, "items": self.vault_items(&vault)? })),
                None => Ok(json!({ "can_save": false, "items": [] })),
            },
            "vault_save" => self.vault_save(params),
            "vault_replace" => Ok(json!(self
                .kept_vault()?
                .replace(&s("id"), given_value(params)?)?)),
            "vault_delete" => Ok(json!(self.kept_vault()?.delete(&s("id"))?)),
            "vault_try_again" => Ok(json!(self.kept_vault()?.try_again(&s("id"))?)),
            "vault_revoke" => {
                self.kept_vault()?
                    .revoke(&s("id"), &s("project"), &s("who"))?;
                Ok(Value::Null)
            }
            "vault_restore" => Ok(json!(self
                .kept_vault()?
                .restore(serde_json::from_value(params["item"].clone())?)?)),
            // What the subscription CLIs last reported about their accounts' usage limits.
            "subscription_usage" => Ok(serde_json::to_value(
                ark_interact::ark_sdk::prelude::ark_model::subscription_usage(),
            )?),
            // Moving to another chat never waits for a turn: a running one goes on in the
            // background (see `switch`).
            // A detached native window creates an addressed chat without changing any window's
            // runtime-wide foreground. It immediately opens that chat through `chat_read`.
            "window_new_session" => {
                let project = s("project");
                let project = if project.is_empty() {
                    self.project()?.id.as_str().to_string()
                } else {
                    project
                };
                self.create_client_chat(
                    "desktop-window",
                    &project,
                    &uuid::Uuid::new_v4().to_string(),
                    None,
                )
                .await
                .map_err(ClientChatCreateError::into_anyhow)
            }
            "new_session" => {
                let project = s("project");
                self.switch(Target::Change, move |ix| {
                    if !project.is_empty() {
                        ix.open_project(&project)?;
                    }
                    ix.new_session()
                })
                .await
            }
            "open_session" => {
                let id = s("id");
                let target = self
                    .engine
                    .store
                    .resolve_session(&id)
                    .ok()
                    .flatten()
                    .and_then(|r| r["id"].as_str().map(str::to_string))
                    .unwrap_or_else(|| id.clone());
                let opened = self
                    .switch(Target::Session(target.clone()), move |ix| {
                        if ix.resume(&id)? {
                            Ok(())
                        } else {
                            anyhow::bail!("no session matches `{id}`")
                        }
                    })
                    .await?;
                self.seen();
                Ok(opened)
            }
            "rename_session" => {
                let (id, title) = (s("id"), s("title"));
                let current = id.is_empty() || self.session_id().starts_with(&id);
                if !current {
                    if let Some(c) = self.conv_of(&id) {
                        if c.is_running() {
                            anyhow::bail!("this chat is working; rename it when it finishes");
                        }
                    }
                }
                let named = if id.is_empty() {
                    self.session_id()
                } else {
                    id.clone()
                };
                let renamed = self
                    .change(move |ix| {
                        let target = (!id.is_empty()).then_some(id.as_str());
                        ix.rename_session(target, &title).map(|_| ())
                    })
                    .await;
                if renamed.is_ok() {
                    self.chat_changed(&named);
                    // A row says where it is by the chat's name.
                    self.emit(json!({ "kind": "attention" }));
                }
                renamed
            }
            "execution_mode" => {
                let mode = serde_json::from_value(params["mode"].clone())?;
                let revision = n("revision").unwrap_or(0);
                let conv = self.cur();
                let mut ix = conv.ix.lock().await;
                ix.set_execution_mode(revision, mode)?;
                conv.note(&ix);
                drop(ix);
                let summary = self.summary_of(&conv);
                self.emit(json!({ "kind": "summary", "summary": summary }));
                Ok(summary)
            }
            "switch_project" => {
                let name = s("name");
                self.switch(Target::Change, move |ix| {
                    ix.switch_project(&name).map(|_| ())
                })
                .await
                .inspect(|_| self.seen())
            }
            "open_project" => {
                let id = s("id");
                self.switch(Target::Change, move |ix| ix.open_project(&id).map(|_| ()))
                    .await
                    .inspect(|_| self.seen())
            }
            // A folder becomes a project (or opens the one it already is); a bare name is
            // a project with a scratch folder.
            "add_project" => {
                let (name, path) = (s("name"), s("path"));
                self.switch(Target::Change, move |ix| {
                    let dir =
                        (!path.trim().is_empty()).then(|| std::path::PathBuf::from(path.trim()));
                    ix.add_project(&name, dir.as_deref()).map(|_| ())
                })
                .await
            }
            "rename_project" => {
                let (id, name) = (s("id"), s("name"));
                self.change(move |ix| ix.rename_project(&id, &name).map(|_| ()))
                    .await
                    .inspect(|_| self.emit(json!({ "kind": "attention" })))
            }
            "project_folder" => {
                let (id, path) = (s("id"), s("path"));
                self.change(move |ix| {
                    ix.set_project_folder(&id, std::path::Path::new(path.trim()))
                        .map(|_| ())
                })
                .await
            }
            // The Browser panel in a plain browser: whether a page lets a frame show it.
            "frame_check" => Ok(crate::frame::check(&s("url")).await),
            "project_terminal_open" => self.project_terminal_open(params).await,
            "resource" => {
                let reference: ResourceRef = serde_json::from_value(params["ref"].clone())?;
                let operation: ResourceOperation =
                    serde_json::from_value(params["operation"].clone())?;
                // Boxed: inline it overflowed a 2 MiB test thread (`places.rs`).
                Box::pin(self.resource_call(reference, operation, false)).await
            }
            // A folder from another computer becomes a project here (see `upload`, ADR 0030):
            // its files in parts, then the project. Neither waits for a running turn.
            "upload_project_parts" => {
                let (store, id) = (self.engine.store.root().to_path_buf(), s("upload"));
                let parts = params.get("parts").cloned().unwrap_or(Value::Null);
                tokio::task::spawn_blocking(move || crate::upload::put(&store, &id, &parts)).await?
            }
            "upload_project_finish" => {
                let (engine, id, name) = (self.engine.clone(), s("upload"), s("name"));
                tokio::task::spawn_blocking(move || crate::upload::finish(&engine, &id, &name))
                    .await?
            }
            "upload_project_cancel" => {
                let (store, id) = (self.engine.store.root().to_path_buf(), s("upload"));
                tokio::task::spawn_blocking(move || crate::upload::cancel(&store, &id)).await??;
                Ok(json!({}))
            }
            "model" => {
                let spec = s("spec");
                let chat = self.session_id();
                let to = spec.clone();
                let changed = self
                    .change(move |ix| ix.choose_model(&spec).map(|_| ()))
                    .await?;
                self.learn_model_change(&chat, &to);
                Ok(changed)
            }
            // The current chat's stored turns (`session`: another chat's), while turns run too.
            "transcript" => {
                let before = n("before").map(|b| b as u32);
                let limit = n("limit").unwrap_or(30) as usize;
                let session = Some(s("session"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| self.session_id());
                Ok(serde_json::to_value(
                    ark_interact::interaction::transcript(
                        &self.engine,
                        &self.labels,
                        &session,
                        before,
                        limit,
                    )?,
                )?)
            }
            "trace" => Ok(serde_json::to_value(
                self.trace(n("index").map(|i| i as u32)).await?,
            )?),
            "call" => {
                let trace = self.trace(n("index").map(|i| i as u32)).await?;
                let k = n("n").unwrap_or(0) as usize;
                let call = trace
                    .as_ref()
                    .and_then(|t| t.call(k).cloned())
                    .ok_or_else(|| anyhow::anyhow!("no call #{k}"))?;
                let inv = match &call.invocation {
                    Some(id) => self.engine.store.get_invocation(&self.project()?.id, id)?,
                    None => None,
                };
                // How the call reads in the timeline, for the inspector.
                let entries: Vec<_> = trace
                    .map(|t| {
                        t.entries
                            .into_iter()
                            .filter(|e| e.call == Some(k))
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(json!({ "call": call, "invocation": inv, "entries": entries }))
            }
            "context" => Ok(serde_json::to_value(self.context().await?)?),
            // What ARK can use: one list with the terminal's `/connect`. Connecting answers the
            // sign-in page for the page to open; it finishes in the background.
            "capabilities" => {
                let project = ProjectId(self.cur().about.lock().unwrap().project.clone());
                Ok(serde_json::to_value(
                    ark_interact::capabilities::list_parts_for(&self.caps, Some(&project)),
                )?)
            }
            "capability_connect" => Ok(json!({
                "url": ark_interact::capabilities::connect(
                    self.caps.connections.as_ref(),
                    &s("id"),
                )
                .await?
            })),
            // A capability the app offers and the person turns on or off (the Computer).
            "capability_turn" => {
                if s("id").eq_ignore_ascii_case(ark_sdk::prelude::ark_computer::ID)
                    && self.shown_held().is_some()
                {
                    anyhow::bail!(
                        "Computer belongs to the chat's runtime; this chat is running elsewhere"
                    );
                }
                ark_interact::capabilities::turn(
                    self.caps.computer.as_ref(),
                    &s("id"),
                    params
                        .get("on")
                        .and_then(|v| v.as_bool())
                        .ok_or_else(|| anyhow::anyhow!("capability_turn needs `on`"))?,
                )?;
                Ok(json!({}))
            }
            "capability_disconnect" => Ok(serde_json::to_value(
                ark_interact::capabilities::disconnect(self.caps.connections.as_ref(), &s("id"))
                    .await?,
            )?),
            // MCP plugins: the engine's, worded and run off the async runtime by ark-interact,
            // as `/plugin` is. None waits for a running turn; a change applies from the next.
            // `plugins` is null when the app has none (it was not opened on a store root).
            "plugins" => {
                if !ark_interact::plugins::supported(&self.engine) {
                    return Ok(Some(Value::Null));
                }
                Ok(serde_json::to_value(ark_interact::plugins::list(
                    &self.engine,
                ))?)
            }
            // Marketplace installs are inert local records. Connecting an account is a distinct
            // managed-provider operation and will never be inferred from Add.
            "marketplace_plugins" => {
                if !ark_interact::plugins::supported(&self.engine) {
                    return Ok(Some(Value::Null));
                }
                Ok(serde_json::to_value(ark_interact::plugins::marketplace(
                    &self.engine,
                ))?)
            }
            "marketplace_add" => Ok(serde_json::to_value(
                ark_interact::plugins::add_marketplace(self.engine.clone(), s("id")).await?,
            )?),
            "marketplace_remove" => {
                ark_interact::plugins::remove_marketplace(self.engine.clone(), s("id")).await?;
                Ok(json!({}))
            }
            // `spec`: one plugin; `text`: what `/plugin add` takes (words or a JSON snippet).
            // Answers with the plugins added.
            "plugin_add" => {
                let added = match params.get("spec") {
                    Some(v) if v.is_object() => vec![
                        ark_interact::plugins::add(
                            self.engine.clone(),
                            serde_json::from_value(v.clone())?,
                        )
                        .await?,
                    ],
                    _ => ark_interact::plugins::add_text(self.engine.clone(), &s("text")).await?,
                };
                Ok(serde_json::to_value(added)?)
            }
            "plugin_remove" => {
                ark_interact::plugins::remove(self.engine.clone(), s("name")).await?;
                Ok(json!({}))
            }
            "plugin_restart" => Ok(serde_json::to_value(
                ark_interact::plugins::restart(self.engine.clone(), s("name")).await?,
            )?),
            "ext" => {
                let name = s("name");
                let h = self
                    .handlers
                    .get(&name)
                    .ok_or_else(|| anyhow::anyhow!("no handler named `{name}`"))?;
                let Handler::Window(h) = h else {
                    anyhow::bail!("`{name}` is a project resource and needs a resource reference")
                };
                let ctx = WindowHandlerCtx {
                    engine: self.engine.clone(),
                    emitter: self.emitter(),
                    links: self.links(),
                };
                h(ctx, params.get("params").cloned().unwrap_or(Value::Null)).await
            }
            _ => return Ok(None),
        };
        out.map(Some)
    }

    /// Apply a change to the interaction, refresh the caches, and tell every window.
    async fn change(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Interaction) -> anyhow::Result<()>,
    ) -> anyhow::Result<Value> {
        let mut ix = self.idle().await?;
        f(&mut ix)?;
        self.cur().note(&ix);
        self.refresh_with(&ix).await;
        drop(ix);
        let summary = self.summary();
        self.emit(json!({ "kind": "summary", "summary": summary }));
        Ok(summary)
    }

    /// With no model at all, take the first one a connected provider can run (ADR 0142), now and
    /// whenever the models are listed again.
    pub(crate) async fn settle_default_model(self: Arc<Self>) {
        self.pick_default.store(true, Ordering::Relaxed);
        if self.cur().ix.lock().await.ark().router().chosen() {
            return;
        }
        let backends = ark_model::catalog().await;
        if let Err(error) = self
            .change(move |ix| ix.settle_default_model(&backends).map(|_| ()))
            .await
        {
            tracing::warn!(%error, "could not choose a default model");
        }
    }

    /// The chat now shown has been seen: what was posted into it no longer waits. A chat that
    /// was live in the background is brought forward without `Interaction::resume`, and a
    /// project opens on its latest chat, so this runs after every move to another chat.
    fn seen(&self) {
        if ark_interact::attention::seen_chat(&self.engine, &self.session_id()) > 0 {
            self.emit(json!({ "kind": "attention" }));
        }
    }

    /// Move the windows to another chat. A chat running a turn stays live in the background and
    /// a new conversation takes its place; a chat already live (`target`, or wherever `f` lands)
    /// is brought forward as it is, so no session is ever open twice.
    async fn switch(
        self: &Arc<Self>,
        target: Target,
        f: impl FnOnce(&mut Interaction) -> anyhow::Result<()>,
    ) -> anyhow::Result<Value> {
        let _one = self.switching.lock().await;
        if let Target::Session(id) = &target {
            if self.cur().session() == *id {
                return Ok(self.summary());
            }
            if let Some(live) = self.take_background(id) {
                return self.bring_forward(live).await;
            }
        }
        let cur = self.cur();
        let before = cur.about.lock().unwrap().project.clone();
        let conv = if cur.is_running() {
            let project = self.project()?.id;
            let conv = match &target {
                // Straight into the chat asked for.
                Target::Session(id) => self.open_sibling(Some(id), &project)?,
                // Opened on the running chat's session only to move away from it at once, so
                // no empty chat is stored; it never writes there.
                Target::Change => {
                    let conv = self.open_sibling(Some(&cur.session()), &project)?;
                    f(&mut *conv.ix.lock().await)?;
                    conv
                }
            };
            conv.note(&*conv.ix.lock().await);
            if conv.session() == cur.session() {
                // The change did not move: the running chat stays where it is.
                return Ok(self.summary());
            }
            conv
        } else {
            let mut ix = cur.ix.lock().await;
            f(&mut ix)?;
            ix.follow_model();
            cur.note(&ix);
            drop(ix);
            if cur.about.lock().unwrap().project != before {
                // A report of what the person saw in the other project is not about this one.
                *cur.focus.lock().unwrap() = None;
            }
            cur.clone()
        };
        // The change landed on a chat that is live in the background: that one comes forward.
        if let Some(live) = self.take_background(&conv.session()) {
            if cur.is_running() {
                self.background.lock().unwrap().push(cur);
            }
            return self.bring_forward(live).await;
        }
        if !Arc::ptr_eq(&conv, &cur) {
            self.background.lock().unwrap().push(cur);
            *self.current.lock().unwrap() = conv.clone();
            // A conversation opened straight on a chat did not tell the app about its project.
            if matches!(target, Target::Session(_)) {
                self.announce_project(&before, &conv);
            }
        }
        self.refresh().await;
        let summary = self.summary();
        self.emit(json!({ "kind": "summary", "summary": summary }));
        self.emit_working();
        Ok(summary)
    }

    /// Tell the app (`App::on_project_change`) when the chat windows show is in another project.
    fn announce_project(&self, before: &str, now: &Arc<Conv>) {
        let project = now.about.lock().unwrap().project.clone();
        if project == before {
            return;
        }
        if let Ok(Some(p)) = self.engine.store.get_project(&ProjectId(project)) {
            self.siblings.project_changed(&p);
        }
    }

    fn take_background(&self, session: &str) -> Option<Arc<Conv>> {
        // A window that opens a chat another runtime holds here takes the same conversation.
        let held = self.addressed.lock().unwrap().remove(session);
        let mut bg = self.background.lock().unwrap();
        match bg.iter().position(|c| c.session() == session) {
            Some(i) => Some(bg.remove(i)),
            None => held,
        }
    }

    /// Make `live` the current chat; the current one stays live only while it runs.
    async fn bring_forward(self: &Arc<Self>, live: Arc<Conv>) -> anyhow::Result<Value> {
        let old = std::mem::replace(&mut *self.current.lock().unwrap(), live.clone());
        let before = old.about.lock().unwrap().project.clone();
        if old.is_running() {
            self.background.lock().unwrap().push(old);
        }
        self.announce_project(&before, &live);
        if !live.is_running() {
            live.ix.lock().await.follow_model();
            self.refresh().await;
        } else {
            // Its interaction is busy: its project's agents now, the rest once its turn ends.
            let orch = live.about.lock().unwrap().orch.clone();
            self.follow_orchestrator(orch.as_ref());
            let mut snap = self.snapshot.lock().unwrap();
            if let Ok(Some(p)) = self
                .engine
                .store
                .get_project(&ProjectId(live.about.lock().unwrap().project.clone()))
            {
                snap.project = Some(p);
            }
        }
        let summary = self.summary();
        self.emit(json!({ "kind": "summary", "summary": summary }));
        self.emit_working();
        Ok(summary)
    }

    async fn trace(&self, index: Option<u32>) -> anyhow::Result<Option<ark_interact::Trace>> {
        self.trace_of(&self.cur(), index).await
    }

    async fn trace_of(
        &self,
        conv: &Arc<Conv>,
        index: Option<u32>,
    ) -> anyhow::Result<Option<ark_interact::Trace>> {
        if let Some(i) = index {
            return Ok(load_trace(&self.engine, &conv.session(), i).map(|r| interpret(&r)));
        }
        if let Some(r) = conv.running.lock().unwrap().as_ref() {
            let rec = r.ctl.recorder.lock().unwrap().snapshot();
            return Ok(Some(interpret(&rec)));
        }
        let t = conv.ix.lock().await.trace(None);
        Ok(t)
    }

    /// A chat's context, for one that windows do not show (`chat_context`).
    async fn context_of(&self, conv: &Arc<Conv>) -> anyhow::Result<ContextView> {
        if let Some(r) = conv.running.lock().unwrap().as_ref() {
            let t = interpret(&r.ctl.recorder.lock().unwrap().snapshot());
            if let Some(report) = t.requests.last() {
                return Ok(ContextView::build(
                    report,
                    ContextSource::LastRequest,
                    None,
                    &KeptOut::default(),
                ));
            }
            anyhow::bail!("no context yet");
        }
        let ix = conv.ix.lock().await;
        ix.context_view().await
    }

    /// The live conversation of a chat another runtime reaches by name (`chat_*`): the one open
    /// here already, else opened beside the windows' without moving them.
    /// `model`: the chat's model as the other runtime keeps it, put back on a conversation
    /// opened again (one opened here takes this runtime's current model). `keep`: hold it open
    /// (a turn starts on it); else it is read and let go, and nothing here grows with the
    /// chats another runtime looks at.
    async fn chat_conv(
        self: &Arc<Self>,
        session: &str,
        model: &str,
        keep: bool,
    ) -> anyhow::Result<Arc<Conv>> {
        anyhow::ensure!(!session.is_empty(), "which chat?");
        if let Some(c) = self.conv_of(session) {
            return Ok(c);
        }
        let rec = self
            .engine
            .store
            .get_session(session)?
            .ok_or_else(|| anyhow::anyhow!("there is no chat `{session}` here"))?;
        let project = ProjectId(rec["project"].as_str().unwrap_or_default().to_string());
        let conv = self.open_sibling(Some(session), &project)?;
        if !model.is_empty() {
            let mut ix = conv.ix.lock().await;
            // A chat only read still opens when its model is gone here (on this computer's
            // own); a turn needs it.
            match ix.switch_model(model) {
                Ok(_) => conv.note(&ix),
                Err(e) if keep => return Err(e),
                Err(_) => {}
            }
        }
        if keep {
            self.addressed
                .lock()
                .unwrap()
                .insert(session.to_string(), conv.clone());
        }
        Ok(conv)
    }

    /// What `summary` answers for a chat that windows may not show.
    fn summary_of(&self, conv: &Arc<Conv>) -> Value {
        let mut v = conv.about.lock().unwrap().summary.clone();
        v["running"] = json!(conv.is_running());
        v["location"] = json!(self.location_of(conv));
        if let (Some(project), Some(session)) =
            (v["project"]["id"].as_str(), v["session"]["id"].as_str())
        {
            let chats = std::collections::BTreeSet::from([session.to_string()]);
            match ark_interact::ark_orchestrate::chat_participants(
                &self.engine.store,
                project,
                &chats,
            ) {
                Ok(participants) => {
                    v["session"]["participants"] =
                        json!(participants.get(session).cloned().unwrap_or_default())
                }
                Err(error) => {
                    tracing::warn!(%error, "could not read addressed chat participants");
                    v["session"]["participants"] = Value::Null;
                }
            }
        }
        v
    }

    /// Make a chat for an external client without changing the chat shown in any window.
    pub(crate) async fn client_models(
        &self,
        route_id: &str,
    ) -> anyhow::Result<ark_protocol::ModelsSnapshot> {
        let providers = client_model_providers(ark_model::catalog().await);
        let (display, default) = {
            let current = self.cur();
            let ix = current.ix.lock().await;
            let router = ix.ark().router();
            let fast = router.model_id(ark_sdk::prelude::ark_runtime::Role::Select);
            let strong = router.model_id(ark_sdk::prelude::ark_runtime::Role::Reason);
            let default = (fast == strong && router.chosen()).then(|| {
                let (provider, model) = ark_interact::interaction::model_spec(&strong, ix.ark());
                format!("{provider}:{model}")
            });
            (router.label(), default)
        };
        let selection = default
            .as_deref()
            .and_then(|spec| selection_for_canonical(&providers, spec));
        Ok(ark_protocol::ModelsSnapshot {
            route_id: route_id.to_string(),
            default_model: ark_protocol::ModelDefault { selection, display },
            providers,
        })
    }

    pub(crate) async fn client_conversation_model(
        &self,
        session: &str,
        display: String,
        can_select: bool,
    ) -> anyhow::Result<ark_protocol::ConversationModel> {
        let record = self
            .engine
            .store
            .get_session(session)?
            .ok_or_else(|| anyhow::anyhow!("that chat no longer exists"))?;
        let providers = client_model_providers(ark_model::catalog().await);
        let (selection, display) = match record["model"].as_str() {
            Some(spec) => match selection_for_canonical(&providers, spec) {
                Some(selection) => {
                    let display = selection_display(&providers, &selection)
                        .unwrap_or_else(|| "Selected model unavailable".to_string());
                    (Some(selection), display)
                }
                None => (None, "Selected model unavailable".to_string()),
            },
            None => (None, display),
        };
        Ok(ark_protocol::ConversationModel {
            selection,
            display,
            can_select,
        })
    }

    async fn prepare_client_model(
        &self,
        selection: &ark_protocol::ModelSelection,
    ) -> Result<PreparedModel, ClientChatCreateError> {
        let providers = client_model_providers(ark_model::catalog().await);
        let canonical = canonical_selection(&providers, selection)
            .ok_or(ClientChatCreateError::ModelUnavailable)?;
        let (provider, model) = canonical
            .split_once(':')
            .ok_or(ClientChatCreateError::ModelUnavailable)?;
        let selected = ark_model::build(provider, Some(model.to_string()))
            .map_err(|_| ClientChatCreateError::ModelUnavailable)?;
        Ok(PreparedModel {
            spec: canonical,
            router: ark_sdk::prelude::ark_runtime::ModelRouter::single(selected),
        })
    }

    pub(crate) async fn create_client_chat(
        self: &Arc<Self>,
        device: &str,
        project: &str,
        request_id: &str,
        selection: Option<&ark_protocol::ModelSelection>,
    ) -> Result<Value, ClientChatCreateError> {
        let _serial = self.client_mutations.lock().await;
        let digest = Sha256::digest(format!("{device}\0{request_id}").as_bytes());
        let session = format!("client-{digest:x}");
        let requested_model = selection.map(requested_model_spec);
        if let Some(conv) = self.conv_of(&session) {
            let record = self
                .engine
                .store
                .get_session(&session)
                .map_err(|error| ClientChatCreateError::Store(error.into()))?
                .ok_or_else(|| {
                    ClientChatCreateError::Store(anyhow::anyhow!("that chat no longer exists"))
                })?;
            if conv.about.lock().unwrap().project != project
                || record["model"].as_str() != requested_model.as_deref()
            {
                return Err(ClientChatCreateError::RequestConflict);
            }
            let session = conv.session();
            self.addressed.lock().unwrap().insert(session, conv.clone());
            return Ok(self.summary_of(&conv));
        }
        if let Some(record) = self
            .engine
            .store
            .get_session(&session)
            .map_err(|error| ClientChatCreateError::Store(error.into()))?
        {
            if record["project"].as_str() != Some(project)
                || record["model"].as_str() != requested_model.as_deref()
            {
                return Err(ClientChatCreateError::RequestConflict);
            }
            let project = ProjectId(project.to_string());
            let conv = self.open_sibling(Some(&session), &project)?;
            let session = conv.session();
            self.addressed.lock().unwrap().insert(session, conv.clone());
            return Ok(self.summary_of(&conv));
        }

        let prepared = match selection {
            Some(selection) => Some(self.prepare_client_model(selection).await?),
            None => None,
        };
        let project = self
            .engine
            .store
            .get_project(&ProjectId(project.to_string()))
            .map_err(|error| ClientChatCreateError::Store(error.into()))?
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
        let conv = if let Some(prepared) = prepared {
            self.open_new_sibling_model(SessionId(session.clone()), &project.id, prepared)?
        } else {
            self.open_new_sibling(SessionId(session.clone()), &project.id)?
        };
        let session = conv.session();
        self.addressed.lock().unwrap().insert(session, conv.clone());
        Ok(self.summary_of(&conv))
    }

    fn client_session_results(
        &self,
        session: &str,
    ) -> Result<Vec<ark_protocol::ResultSummary>, ClientResultError> {
        let record = self
            .engine
            .store
            .get_session(session)
            .map_err(|error| ClientResultError::Store(error.into()))?
            .ok_or(ClientResultError::ChatMissing)?;
        let project_id = record["project"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or(ClientResultError::ChatMissing)?;
        let project = ProjectId(project_id.to_string());
        let project_name = self
            .engine
            .store
            .get_project(&project)
            .map_err(|error| ClientResultError::Store(error.into()))?
            .map(|project| project.name)
            .unwrap_or_else(|| "ARK".to_string());
        let work_prefix = format!("session:{session}/");
        let invocations = self
            .engine
            .store
            .list_invocations_with_work_prefix(&project, &work_prefix, CLIENT_RESULT_COUNT)
            .map_err(|error| ClientResultError::Store(error.into()))?;
        let mut seen = std::collections::HashSet::new();
        let mut results = Vec::new();
        for invocation in invocations {
            for artifact_id in &invocation.produced {
                if results.len() == CLIENT_RESULT_COUNT {
                    return Ok(results);
                }
                if !seen.insert(artifact_id.as_str().to_string()) {
                    continue;
                }
                let Some(artifact) = self
                    .engine
                    .store
                    .get_artifact(&project, artifact_id)
                    .map_err(|error| ClientResultError::Store(error.into()))?
                    .filter(|artifact| {
                        artifact.meta["before"] != true
                            &&
                        matches!(
                            &artifact.provenance,
                            Provenance::Produced { invocation: source } if source == &invocation.id
                        )
                    })
                else {
                    continue;
                };
                results.push(ark_protocol::ResultSummary {
                    id: artifact.id.as_str().to_string(),
                    title: artifact.name,
                    project: project_name.clone(),
                    created_at: artifact
                        .created_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .map_err(|error| ClientResultError::Store(error.into()))?,
                    kind: artifact.kind.as_tag(),
                    byte_count: Some(artifact.size),
                    preview_text: None,
                    download_path: Some(format!(
                        "/client/v1/chats/{session}/results/{}",
                        artifact.id.as_str()
                    )),
                });
            }
        }
        Ok(results)
    }

    fn client_session_result_file(
        &self,
        session: &str,
        result: &str,
        max_bytes: u64,
    ) -> Result<ClientResultFile, ClientResultError> {
        let record = self
            .engine
            .store
            .get_session(session)
            .map_err(|error| ClientResultError::Store(error.into()))?
            .ok_or(ClientResultError::ChatMissing)?;
        let project_id = record["project"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or(ClientResultError::ChatMissing)?;
        if result.len() != 64 || !result.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ClientResultError::ResultMissing);
        }
        let requested = ArtifactId(result.to_string());
        let allowed = self
            .client_session_results(session)?
            .into_iter()
            .any(|summary| summary.id == result);
        if !allowed {
            return Err(ClientResultError::ResultMissing);
        }
        self.client_artifact_file(&ProjectId(project_id.to_string()), &requested, max_bytes)
    }

    fn client_artifact_file(
        &self,
        project: &ProjectId,
        requested: &ArtifactId,
        max_bytes: u64,
    ) -> Result<ClientResultFile, ClientResultError> {
        if requested.as_str().len() != 64
            || !requested
                .as_str()
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(ClientResultError::ResultMissing);
        }
        let artifact = self
            .engine
            .store
            .get_artifact(project, requested)
            .map_err(|error| ClientResultError::Store(error.into()))?
            .ok_or(ClientResultError::ResultMissing)?;
        if &artifact.id != requested || artifact.size > max_bytes {
            return Err(ClientResultError::TooLarge);
        }
        let path = self.engine.store.blob_path(&artifact.id);
        let file = std::fs::File::open(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ClientResultError::ResultMissing
            } else {
                ClientResultError::Store(error.into())
            }
        })?;
        let metadata = file
            .metadata()
            .map_err(|error| ClientResultError::Store(error.into()))?;
        if !metadata.is_file() || metadata.len() > max_bytes {
            return Err(ClientResultError::TooLarge);
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(max_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| ClientResultError::Store(error.into()))?;
        if bytes.len() as u64 > max_bytes {
            return Err(ClientResultError::TooLarge);
        }
        Ok(ClientResultFile {
            name: artifact.name,
            kind: artifact.kind.as_tag(),
            bytes,
        })
    }

    /// The questions a chat asks now (`hello`'s shape).
    fn questions_of(&self, session: &str) -> Vec<Value> {
        self.approvals
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, (q, _))| q["session"] == json!(session))
            .map(|(id, (q, _))| json!({ "id": id, "request": q["request"], "line": q["line"], "title": q["title"], "choices": q["choices"], "session": q["session"], "chat": q["chat"], "project": q["project"] }))
            .collect()
    }

    /// The calls another runtime makes on a chat it holds here (ADR 0052). Each names its chat;
    /// none moves this runtime's windows.
    async fn chat_call(self: &Arc<Self>, method: &str, params: &Value) -> anyhow::Result<Value> {
        let s = |k: &str| params[k].as_str().unwrap_or("").to_string();
        let session = s("session");
        match method {
            "project_resource_open" => {
                let reference: ResourceRef = serde_json::from_value(params["ref"].clone())?;
                let ResourceAuthority::Project { route } = &reference.authority else {
                    anyhow::bail!("a project resource needs project authority")
                };
                let route = route.clone();
                anyhow::ensure!(
                    reference.kind == ResourceKind::Terminal,
                    "only a Terminal may use project authority"
                );
                anyhow::ensure!(
                    reference.id.is_empty(),
                    "a new project route cannot name a Terminal"
                );
                anyhow::ensure!(
                    reference.location.session.is_empty(),
                    "a project route cannot name a chat"
                );
                let origin = s("origin");
                let source_project = s("origin_project");
                let project = ark_interact::held::origin_project(
                    &self.engine,
                    &origin,
                    &source_project,
                    &s("name"),
                )?;
                let here = ark_interact::held::runtime_id(&self.engine);
                anyhow::ensure!(
                    reference.location.runtime == here,
                    "that route names another runtime"
                );
                anyhow::ensure!(
                    reference.location.project == project.id.as_str(),
                    "that route names another project copy"
                );
                {
                    let mut routes = self.project_resource_routes.lock().unwrap();
                    anyhow::ensure!(
                        !routes.contains_key(&route),
                        "that project route already exists"
                    );
                    routes.insert(
                        route.clone(),
                        ProjectResourceRoute {
                            source_project,
                            local_project: project.id.as_str().to_string(),
                            runtime: here,
                            place: None,
                            kind: ResourceKind::Terminal,
                            terminal: String::new(),
                            origin: Some(origin),
                            owner: None,
                            generation: String::new(),
                            next_write: 1,
                            anchor: None,
                        },
                    );
                }
                let operation: ResourceOperation =
                    serde_json::from_value(params["operation"].clone())?;
                anyhow::ensure!(
                    operation.kind == ResourceOperationKind::TerminalOpen,
                    "a new project route must open a Terminal"
                );
                match self.resource_call(reference, operation, true).await {
                    Ok(value) => Ok(value),
                    Err(error) => {
                        self.project_resource_routes.lock().unwrap().remove(&route);
                        Err(error)
                    }
                }
            }
            "project_resource" => {
                let reference: ResourceRef = serde_json::from_value(params["ref"].clone())?;
                let ResourceAuthority::Project { route } = &reference.authority else {
                    anyhow::bail!("a project resource needs project authority")
                };
                let origin = s("origin");
                let source_project = s("origin_project");
                {
                    let routes = self.project_resource_routes.lock().unwrap();
                    let kept = routes
                        .get(route)
                        .ok_or_else(|| anyhow::anyhow!("that project Terminal route ended"))?;
                    anyhow::ensure!(
                        kept.origin.as_deref() == Some(origin.as_str()),
                        "that route belongs to another origin"
                    );
                    anyhow::ensure!(
                        kept.source_project == source_project,
                        "that route belongs to another source project"
                    );
                }
                let operation: ResourceOperation =
                    serde_json::from_value(params["operation"].clone())?;
                self.resource_call(reference, operation, true).await
            }
            "chat_resource" => {
                let reference: ResourceRef = serde_json::from_value(params["ref"].clone())?;
                anyhow::ensure!(
                    reference.location.session == session,
                    "the resource belongs to another chat"
                );
                let operation: ResourceOperation =
                    serde_json::from_value(params["operation"].clone())?;
                self.resource_call(reference, operation, true).await
            }
            "chat_forget_resources" => {
                self.resource_subscribers.remove_session(&session);
                let setup: Vec<String> = self
                    .setup_terms
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, owner)| *owner == &session)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in setup {
                    self.terminals.close(&id);
                    self.setup_terms.lock().unwrap().remove(&id);
                }
                self.worker_setup_owners
                    .lock()
                    .unwrap()
                    .retain(|_, owners| {
                        owners.remove(&session);
                        !owners.is_empty()
                    });
                if let Some(browser) = &self.browser {
                    let _ = browser.surface(&session).close().await;
                }
                Ok(json!({ "forgotten": true }))
            }
            "chat_new" => {
                let p = ark_interact::held::origin_project(
                    &self.engine,
                    &s("origin"),
                    &s("origin_project"),
                    &s("name"),
                )?;
                let conv = self.open_sibling(None, &p.id)?;
                {
                    let mut ix = conv.ix.lock().await;
                    let model = s("model");
                    if !model.is_empty() {
                        ix.switch_model(&model)?;
                    }
                    conv.note(&ix);
                }
                let session = conv.session();
                self.chat_changed(&session);
                self.addressed
                    .lock()
                    .unwrap()
                    .insert(session.clone(), conv.clone());
                Ok(json!({
                    "session": session,
                    "project": { "id": p.id, "name": p.name },
                    "summary": self.summary_of(&conv),
                }))
            }
            "chat_steer" | "chat_cancel" => {
                let conv = self
                    .conv_of(&session)
                    .ok_or_else(|| anyhow::anyhow!("no turn is running"))?;
                if method == "chat_steer" {
                    let running = conv.running.lock().unwrap();
                    let r = running
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("no turn is running"))?;
                    // Words of another computer never join a turn that may use the Vault.
                    anyhow::ensure!(
                        r.peer || !serving_peer(),
                        "that turn was started on this computer"
                    );
                    r.ctl.steer.push(s("text"));
                    Ok(json!({ "queued": true }))
                } else {
                    let token = conv
                        .running
                        .lock()
                        .unwrap()
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("no turn is running"))?
                        .ctl
                        .cancel
                        .clone();
                    token.cancel_and_wait().await?;
                    Ok(json!({}))
                }
            }
            // Everything a window needs to show the chat, up to `seq`: later events follow.
            "chat_read" => {
                let conv = self.chat_conv(&session, &s("model"), false).await?;
                let before = params["before"].as_u64().map(|b| b as u32);
                let limit = params["limit"].as_u64().unwrap_or(30) as usize;
                let transcript = ark_interact::interaction::transcript(
                    &self.engine,
                    &self.labels,
                    &session,
                    before,
                    limit,
                )?;
                let running = conv
                    .running
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|r| r.input.clone());
                let (seq, live) = self.feed.position(&session);
                Ok(json!({
                    "summary": self.summary_of(&conv),
                    "transcript": transcript,
                    "running": running,
                    "live": live,
                    "seq": seq,
                    "approvals": self.questions_of(&session),
                }))
            }
            "chat_approve" => {
                let decision: ApprovalDecision =
                    serde_json::from_value(params["decision"].clone())?;
                let id = params["id"].as_u64().unwrap_or(0);
                let reply = {
                    let mut approvals = self.approvals.lock().unwrap();
                    match approvals.get(&id) {
                        Some((q, _)) if q["session"] == json!(session) => {
                            answered_here(q["request"]["class"].as_str())?;
                            approvals.remove(&id)
                        }
                        _ => None,
                    }
                };
                let (shown, reply) =
                    reply.ok_or_else(|| anyhow::anyhow!("that approval is no longer pending"))?;
                self.send_answer(id, &shown, reply, decision)?;
                self.emit(json!({ "kind": "approval_closed", "id": id }));
                Ok(json!({}))
            }
            "chat_model" => {
                let conv = self.chat_conv(&session, &s("model"), false).await?;
                anyhow::ensure!(
                    !conv.is_running(),
                    "the agent is working; wait for the turn to finish or stop it"
                );
                let mut ix = conv.ix.lock().await;
                ix.choose_model(&s("spec"))?;
                conv.note(&ix);
                drop(ix);
                self.learn_model_change(&session, &s("spec"));
                Ok(self.summary_of(&conv))
            }
            "chat_execution_mode" => {
                let conv = self.chat_conv(&session, &s("model"), false).await?;
                let mode = serde_json::from_value(params["mode"].clone())?;
                let revision = params["revision"].as_u64().unwrap_or(0);
                let mut ix = conv.ix.lock().await;
                ix.set_execution_mode(revision, mode)?;
                conv.note(&ix);
                Ok(self.summary_of(&conv))
            }
            "chat_rename" => {
                let conv = self.chat_conv(&session, &s("model"), false).await?;
                anyhow::ensure!(
                    !conv.is_running(),
                    "this chat is working; rename it when it finishes"
                );
                let mut ix = conv.ix.lock().await;
                ix.rename_session(None, &s("title"))?;
                conv.note(&ix);
                drop(ix);
                self.chat_changed(&conv.session());
                self.emit(json!({ "kind": "attention" }));
                Ok(self.summary_of(&conv))
            }
            "chat_context" => {
                let conv = self.chat_conv(&session, &s("model"), false).await?;
                Ok(serde_json::to_value(self.context_of(&conv).await?)?)
            }
            // Who can answer here: the models this computer has, as `models` lists them.
            "chat_model_accounts"
            | "chat_model_account_key"
            | "chat_model_account_add"
            | "chat_model_account_rename"
            | "chat_model_account_reconnect"
            | "chat_model_account_remove"
            | "chat_model_account_usage" => {
                self.model_account_call(method.trim_start_matches("chat_"), params)
                    .await
            }
            "chat_subscription_usage" => Ok(serde_json::to_value(
                ark_interact::ark_sdk::prelude::ark_model::subscription_usage(),
            )?),
            "chat_models" => Ok(serde_json::to_value(
                ark_interact::ark_sdk::prelude::ark_model::catalog().await,
            )?),
            "chat_worker_offers" => Ok(serde_json::to_value(self.worker_offers())?),
            "chat_worker_setup" => self.open_worker_setup(&session, params),
            // A program's install or sign-in, in a terminal the other runtime shows and the person
            // answers. Only the steps the catalog names run, never a command sent from there.
            "chat_setup" => {
                use ark_interact::ark_sdk::prelude::ark_model::cli::Cli;
                let program = Cli::of(&s("program"))
                    .ok_or_else(|| anyhow::anyhow!("no program `{}` here", s("program")))?;
                let argv = setup_argv(program, &s("step"), |tool| {
                    ark_os::find::program(tool).is_some()
                })?;
                let home = ark_os::dirs::home().unwrap_or_else(std::env::temp_dir);
                let size = |k: &str, d: u64| params[k].as_u64().unwrap_or(d).clamp(2, 1000) as u16;
                let record = self
                    .engine
                    .store
                    .get_session(&session)?
                    .ok_or_else(|| anyhow::anyhow!("there is no chat `{session}` here"))?;
                let reference = ResourceRef {
                    location: ResourceLocation {
                        runtime: ark_interact::held::runtime_id(&self.engine),
                        project: record["project"].as_str().unwrap_or_default().to_string(),
                        session: session.clone(),
                    },
                    kind: ResourceKind::Terminal,
                    id: String::new(),
                    authority: ResourceAuthority::Chat,
                };
                let opened = self.terminals.open_program(
                    &self.feed,
                    crate::terminal::Program {
                        argv: &argv,
                        clear_env: false,
                        env: &[],
                        cwd: home,
                        cols: size("cols", 80),
                        rows: size("rows", 24),
                        reference: reference.clone(),
                    },
                );
                let opened = opened?;
                self.setup_terms
                    .lock()
                    .unwrap()
                    .insert(opened.session.clone(), session.clone());
                let mut reference = reference;
                reference.id = opened.session.clone();
                let mut value = serde_json::to_value(opened)?;
                value["ref"] = serde_json::to_value(reference)?;
                Ok(value)
            }
            // A key the person agreed to send from their other computer: saved here as
            // `api_key_save` saves one (checked with the provider first).
            "chat_key" => {
                // The person removed this computer from the other: the keys it sent go.
                // Each only while it is still the key that was sent: one saved here since stays.
                if let Some(sent) = params["forget"].as_object() {
                    let keys = self
                        .api_keys()
                        .ok_or_else(|| anyhow::anyhow!("this computer keeps no keys"))?;
                    for (provider, hash) in sent {
                        let same = keys.saved_key(provider).is_some_and(|k| {
                            use sha2::Digest;
                            Some(
                                format!("{:x}", sha2::Sha256::digest(k.trim().as_bytes())).as_str(),
                            ) == hash.as_str()
                        });
                        if same {
                            keys.forget(provider)?;
                        }
                    }
                    return Ok(json!({ "saved": keys.saved() }));
                }
                let keys = self.api_keys().ok_or_else(|| {
                    anyhow::anyhow!("this computer keeps no keys; set the provider's environment variable there")
                })?;
                let provider = s("provider");
                keys.save(&provider, &s("key")).await?;
                let mut reply = json!({ "saved": keys.saved() });
                if provider == "opencode-go" {
                    reply["verified"] = json!(false);
                }
                Ok(reply)
            }
            "chat_trace" => {
                let conv = self.chat_conv(&session, &s("model"), false).await?;
                let index = params["index"].as_u64().map(|i| i as u32);
                Ok(serde_json::to_value(self.trace_of(&conv, index).await?)?)
            }
            other => anyhow::bail!("unknown method `{other}`"),
        }
    }

    async fn context(&self) -> anyhow::Result<ContextView> {
        if let Some(r) = self.cur().running.lock().unwrap().as_ref() {
            // The running turn's latest request, with the store measurements from before it.
            let t = interpret(&r.ctl.recorder.lock().unwrap().snapshot());
            if let Some(report) = t.requests.last() {
                let k = self.snapshot.lock().unwrap().kept_out.clone();
                return Ok(ContextView::build(
                    report,
                    ContextSource::LastRequest,
                    None,
                    &k,
                ));
            }
        }
        if !self.is_running() {
            self.refresh().await;
        }
        self.snapshot
            .lock()
            .unwrap()
            .context
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no context yet"))
    }

    fn find_artifact_in(
        &self,
        pid: &ProjectId,
        id: &str,
    ) -> anyhow::Result<ark_sdk::prelude::Artifact> {
        let store = &self.engine.store;
        if let Some(a) = store.resolve_artifact(pid, id)? {
            return Ok(a);
        }
        if self.orchs.supports_agents()
            && store
                .get_project(pid)?
                .is_some_and(|project| project.parent.is_none())
        {
            for agent in self.siblings.project_orchestrator(pid)?.agents() {
                if let Some(artifact) = store.resolve_artifact(&ProjectId(agent.scope), id)? {
                    return Ok(artifact);
                }
            }
        }
        anyhow::bail!("artifact not found")
    }

    fn artifact_in(&self, pid: &ProjectId, id: &str, params: &Value) -> anyhow::Result<Value> {
        let art = self.find_artifact_in(pid, id)?;
        let bytes = self.engine.store.read_blob(&art.id)?;
        let offset = params.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let length = params
            .get("length")
            .and_then(|v| v.as_u64())
            .unwrap_or(256 * 1024) as usize;
        let start = offset.min(bytes.len());
        let end = (start + length.min(1024 * 1024)).min(bytes.len());
        let slice = &bytes[start..end];
        let text = std::str::from_utf8(slice).ok().map(str::to_string);
        let hex = if text.is_none() || params.get("hex").and_then(|v| v.as_bool()).unwrap_or(false)
        {
            Some(slice.iter().map(|b| format!("{b:02x}")).collect::<String>())
        } else {
            None
        };
        Ok(json!({
            "artifact": ArtifactSummary::from(&art),
            "offset": start,
            "length": slice.len(),
            "total": bytes.len(),
            "text": text,
            "hex": hex,
        }))
    }

    fn start_turn(self: &Arc<Self>, input: String, ask: bool) -> anyhow::Result<()> {
        self.start_turn_on(self.cur(), input, ask)
    }

    fn start_turn_on(
        self: &Arc<Self>,
        conv: Arc<Conv>,
        input: String,
        ask: bool,
    ) -> anyhow::Result<()> {
        self.start_turn_with(conv, input, ask, ark_interact::Attachments::default())
    }

    /// The images a message carries (`images`: project files). They are read now, so a file
    /// changed later does not change what the model was shown. Only PNG, JPEG, GIF and WebP,
    /// which every provider takes.
    async fn attachments(
        &self,
        conv: &Arc<Conv>,
        params: &Value,
    ) -> anyhow::Result<ark_interact::Attachments> {
        let paths: Vec<String> = params["images"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if paths.is_empty() {
            return Ok(ark_interact::Attachments::default());
        }
        anyhow::ensure!(!conv.is_running(), "the agent is already working");
        let (root, _) = conv.ix.lock().await.workspace()?;
        let list = paths.clone();
        // Off the async runtime: the files are read here, whole.
        let pictures = tokio::task::spawn_blocking(move || ark_files::images(&root, &list))
            .await??
            .into_iter()
            .map(|image| ark_model::Picture {
                media_type: image.media_type,
                bytes: Arc::new(image.bytes),
            })
            .collect();
        Ok(ark_interact::Attachments { paths, pictures })
    }

    fn start_turn_with(
        self: &Arc<Self>,
        conv: Arc<Conv>,
        input: String,
        ask: bool,
        attachments: ark_interact::Attachments,
    ) -> anyhow::Result<()> {
        let _admitted = ark_interact::ark_orchestrate::admission()
            .enter()
            .ok_or(ark_interact::ark_orchestrate::OrchError::Restarting)?;
        {
            let about = conv.about.lock().unwrap();
            if let Some(o) = &about.orch {
                o.validate_general_input(&about.session, &input)?;
            }
        }
        let ctl = TurnControl {
            ask,
            attachments,
            ..TurnControl::new()
        };
        let state = Arc::new(turn::TurnCell::new());
        {
            let mut running = conv.running.lock().unwrap();
            if running.is_some() {
                anyhow::bail!("the agent is already working");
            }
            *running = Some(Running {
                ctl: ctl.clone(),
                input: input.clone(),
                state: state.clone(),
                peer: serving_peer(),
            });
        }
        let host = self.clone();
        let peer = serving_peer();
        tokio::spawn(async move {
            let turn = tokio::spawn(serving(
                peer,
                host.clone()
                    .run_turn(conv.clone(), input, ctl.clone(), state.clone()),
            ));
            if let Err(e) = turn.await {
                host.turn_crashed(&conv, &ctl, &state, &e.to_string()).await;
            }
            host.start_queued(&conv.session()).await;
        });
        Ok(())
    }

    /// A turn whose task died before it said so: end it the way a turn ends, with an error.
    async fn turn_crashed(
        &self,
        conv: &Arc<Conv>,
        ctl: &TurnControl,
        state: &Arc<turn::TurnCell>,
        why: &str,
    ) {
        tracing::error!(error = why, "a chat turn crashed");
        let session = conv.session();
        // Free the chat, unless a new turn has already taken it.
        let slot = conv
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match turn::end(state, turn::TurnEvent::Crash, slot) {
            // It had said it ended: nothing more to say.
            Ok(turn::TurnState::Ended) => return,
            Ok(_) => {}
            Err(refused) => {
                refused.report(&session);
                return;
            }
        }
        if let Err(error) = ctl.cancel.wait_for_commit().await {
            tracing::error!(%error, "could not finish the crashed turn's pending changes");
        }
        if !self.is_current(conv) {
            self.release_background(conv);
        }
        self.close_turn_approvals(&session);
        self.emit(json!({
            "kind": "turn_finished",
            "session": session,
            "ok": false,
            "cancelled": false,
            "error": format!("The turn stopped unexpectedly: {why}"),
            "answer": "",
            "steps": 0,
            "undelivered": ctl.steer.take_undelivered(),
            "summary": Value::Null,
        }));
        self.emit_working();
    }

    /// A chat in the background, or held here for another runtime, ends with its turn; its
    /// session is stored and opens again when called.
    fn release_background(&self, conv: &Arc<Conv>) {
        self.background
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|c| !Arc::ptr_eq(c, conv));
        self.addressed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, c| !Arc::ptr_eq(c, conv));
    }

    /// A window's answer to a card just taken from the open ones, settled on its task before
    /// any work it starts. One that came second closes the card in every window.
    fn send_answer(
        &self,
        id: u64,
        shown: &Value,
        reply: tokio::sync::oneshot::Sender<ApprovalDecision>,
        decision: ApprovalDecision,
    ) -> anyhow::Result<()> {
        let request = &shown["request"];
        let first = request["task"].as_str().is_none_or(|task| {
            self.orchs
                .answer_card(task, &request["invocation"], decision)
        });
        if first && reply.send(decision).is_ok() {
            return Ok(());
        }
        self.emit(json!({ "kind": "approval_closed", "id": id }));
        if first {
            anyhow::bail!("that approval is no longer pending");
        }
        Err(ark_interact::ark_orchestrate::OrchError::AlreadyAnswered.into())
    }

    /// No question outlives its turn; close them before saying the turn ended. Questions from
    /// orchestrated agents belong to their tasks, not to this turn.
    fn close_turn_approvals(&self, session: &str) {
        let open: Vec<u64> = {
            let mut approvals = self
                .approvals
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ids: Vec<u64> = approvals
                .iter()
                .filter(|(_, (shown, _))| {
                    shown["request"]["agent"].is_null() && shown["session"] == json!(session)
                })
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                approvals.remove(id);
            }
            ids
        };
        for id in open {
            self.emit(json!({ "kind": "approval_closed", "id": id }));
        }
    }

    async fn run_turn(
        self: Arc<Self>,
        conv: Arc<Conv>,
        input: String,
        ctl: TurnControl,
        state: Arc<turn::TurnCell>,
    ) {
        let session = conv.session();
        self.emit(json!({ "kind": "turn_started", "input": input, "session": session }));
        self.emit_working();
        let mut ix = conv.ix.lock().await;
        self.read_again(&conv, &mut ix);
        if let Some(focus) = conv.focus.lock().unwrap().take() {
            ix.set_focus(focus);
        }
        let feed = self.feed.clone();
        let sid = session.clone();
        let end = ix
            .run_turn(&input, &ctl, |ev, a| {
                // Text arrives in small pieces; everything else carries its description.
                let v = match ev {
                    HarnessEvent::TextDelta { text } => {
                        json!({ "kind": "text", "text": text, "session": sid })
                    }
                    // `at`: when a step began, also for a window that reads the turn later.
                    _ => json!({ "kind": "event", "event": ev, "activity": a, "session": sid, "at": ark_os::time::now_ms() }),
                };
                feed.send(v);
            })
            .await;
        let (ok, cancelled, error, answer, steps) = match &end.result {
            Ok(o) => (true, o.cancelled, None, o.answer.clone(), o.steps),
            Err(ArkError::ResultNotStored { answer, .. }) => {
                (false, false, end.error_line(), answer.clone(), 0)
            }
            Err(_) => (false, false, end.error_line(), String::new(), 0),
        };
        conv.note(&ix);
        drop(ix);
        let mut retry_delay = std::time::Duration::from_millis(250);
        let mut notified = false;
        while let Err(error) = ctl.cancel.wait_for_commit().await {
            tracing::error!(%error, "could not finish the turn's pending changes");
            if !notified {
                self.emit(json!({ "kind": "turn_cleanup", "session": session, "message": "Could not finish this turn. Retrying." }));
                notified = true;
            }
            tokio::time::sleep(retry_delay).await;
            retry_delay = (retry_delay * 2).min(std::time::Duration::from_secs(5));
        }
        // Not while the windows move to another chat: this decides whether it stays live.
        let one = self.switching.lock().await;
        let current = self.is_current(&conv);
        if current {
            let ix = conv.ix.lock().await;
            self.refresh_with(&ix).await;
        }
        let released = turn::end(
            &state,
            turn::TurnEvent::Release,
            conv.running.lock().unwrap(),
        );
        if !current {
            self.release_background(&conv);
        }
        drop(one);
        if let Err(refused) = released {
            refused.report(&session);
        }
        self.close_turn_approvals(&session);
        if !cancelled {
            if self
                .notifier
                .native
                .completed(&session, end.index, ok)
                .is_err()
            {
                tracing::warn!("could not retain native completion notification");
            }
            self.notify_soon();
        }
        if ok && !cancelled && ark_interact::attention::settle_chat(&self.engine, &session) > 0 {
            self.emit(json!({ "kind": "attention" }));
        }
        let event = json!({
            "kind": "turn_finished",
            "session": session,
            "ok": ok,
            "cancelled": cancelled,
            "error": error,
            "out_of_credit": end.out_of_credit(),
            "model_away": end.model_away(),
            "answer": answer,
            "steps": steps,
            "footer": end.footer,
            "index": end.index,
            // It failed and is stored: the person can continue it (ADR 0048).
            "resume": error.is_some() && end.index.is_some(),
            "elapsed_ms": end.elapsed_ms,
            "undelivered": end.undelivered,
            "summary": current.then(|| self.summary()),
        });
        let announced = turn::end(
            &state,
            turn::TurnEvent::Announce,
            conv.running
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if let Err(refused) = announced {
            refused.report(&session);
        }
        self.emit(event);
        self.emit_working();
    }
}

/// Tell windows what project processes do (`{kind: "proc", event}`): started, output, ready
/// (with the page to open), ended.
async fn forward_processes(
    host: std::sync::Weak<Host>,
    mut rx: broadcast::Receiver<ark_sdk::prelude::ark_proc::Event>,
) {
    loop {
        match rx.recv().await {
            Ok(ev) => {
                let Some(h) = host.upgrade() else { break };
                let Some(id) = proc_id(&ev) else { continue };
                let root = proc_project(&ev).map(str::to_string).or_else(|| {
                    h.processes
                        .as_ref()
                        .and_then(|processes| processes.get(id))
                        .map(|process| process.project)
                });
                let Some(root) = root else { continue };
                let project = h.engine.store.list_projects().ok().and_then(|projects| {
                    projects.into_iter().find(|p| {
                        h.engine
                            .workspace_dir(&p.id)
                            .is_ok_and(|dir| dir == std::path::Path::new(&root))
                    })
                });
                let Some(project) = project else { continue };
                for mut reference in
                    h.resource_subscribers
                        .aliases(ResourceKind::Process, project.id.as_str(), id)
                {
                    reference.id = id.to_string();
                    h.emit(json!({
                        "kind": "proc",
                        "session": reference.location.session,
                        "ref": reference,
                        "event": ev,
                        "here": true,
                    }));
                }
            }
            // A window that missed output reads it again (`proc_output`).
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

fn proc_project(ev: &ark_sdk::prelude::ark_proc::Event) -> Option<&str> {
    use ark_sdk::prelude::ark_proc::Event;
    match ev {
        Event::Started { process } | Event::Changed { process, .. } => Some(&process.project),
        Event::Output { .. } => None,
    }
}

/// The value of a Vault request. The one place the host reads it, on its way to the secret store.
fn given_value(params: &Value) -> anyhow::Result<SecretValue> {
    Ok(SecretValue::new(
        params["value"].as_str().unwrap_or("").to_string(),
    )?)
}

fn proc_id(ev: &ark_sdk::prelude::ark_proc::Event) -> Option<&str> {
    use ark_sdk::prelude::ark_proc::Event;
    match ev {
        Event::Started { process } | Event::Changed { process, .. } => Some(&process.id),
        Event::Output { id, .. } => Some(id),
    }
}

/// Tell windows who uses the screen whenever that changes (`{kind: "computer", user}`).
async fn forward_computer(
    host: std::sync::Weak<Host>,
    mut rx: tokio::sync::watch::Receiver<Option<String>>,
) {
    while rx.changed().await.is_ok() {
        let Some(h) = host.upgrade() else { break };
        h.emit(json!({ "kind": "computer", "user": h.computer_user() }));
    }
}

async fn forward_computer_activity(
    host: std::sync::Weak<Host>,
    mut rx: tokio::sync::watch::Receiver<Option<ark_sdk::prelude::ark_computer::ComputerActivity>>,
) {
    while rx.changed().await.is_ok() {
        let Some(h) = host.upgrade() else { break };
        let activity = rx.borrow().clone();
        let line = activity
            .as_ref()
            .map(ark_interact::labels::computer_activity_line)
            .unwrap_or_default();
        h.emit(json!({ "kind": "computer_action", "activity": activity, "line": line }));
    }
}

async fn forward_computer_hazard(
    host: std::sync::Weak<Host>,
    mut rx: tokio::sync::watch::Receiver<Option<ark_sdk::prelude::ark_computer::HazardStatus>>,
) {
    while rx.changed().await.is_ok() {
        let Some(host) = host.upgrade() else { break };
        let hazard = rx.borrow().clone();
        host.emit(json!({"kind":"computer_hazard","hazard":hazard}));
    }
}

/// The agent that asks a question: its name, how the person knows it, and its look.
struct Asker {
    name: String,
    shown: String,
    look: String,
}

/// Move each approval question of one conversation to the windows, and each answer back. A
/// question says which chat asks (`session`, `chat`: its title), so a window shows another
/// chat's question apart from the one it shows.
async fn forward_approvals(
    host: Arc<Host>,
    mut rx: mpsc::UnboundedReceiver<PendingApproval>,
    conv: std::sync::Weak<Conv>,
) {
    while let Some(mut pending) = rx.recv().await {
        let id = host.next_id.fetch_add(1, Ordering::SeqCst);
        let line = host.labels.approval_line(&pending.request);
        let (reply, answer) = oneshot::channel();
        let title = host.approval_headline(&pending.request);
        let choices = ark_interact::approval_choices(&pending.request);
        // An orchestrated agent's question belongs to its task, not to a chat.
        let about = conv
            .upgrade()
            .filter(|_| pending.request.agent.is_none())
            .map(|c| c.about.lock().unwrap().clone());
        let (session, chat) = match &about {
            Some(a) => (json!(a.session), json!(a.title)),
            None => (Value::Null, Value::Null),
        };
        let project = host.task_project(pending.request.task.as_deref());
        // The agent that asks, as the person knows it: the window's notification names it.
        let asker = host.asker(&pending.request);
        let who = asker.as_ref().map(|a| a.shown.clone());
        let face = asker.map(|a| json!({ "name": a.name, "look": a.look }));
        let shown = json!({ "who": who, "request": pending.request, "line": line, "title": title, "choices": choices, "session": session, "chat": chat, "project": project, "asked_ms": crate::notify::now_ms() });
        host.approvals
            .lock()
            .unwrap()
            .insert(id, (shown.clone(), reply));
        host.notify_soon();
        host.emit(
            json!({ "kind": "approval", "id": id, "who": shown["who"], "face": face, "request": shown["request"], "line": line, "title": shown["title"], "choices": shown["choices"], "session": session, "chat": chat, "project": shown["project"] }),
        );
        let h = host.clone();
        tokio::spawn(async move {
            tokio::select! {
                d = answer => {
                    if let Ok(d) = d {
                        pending.answer(d);
                    }
                }
                _ = pending.closed() => {}
            }
            // The turn's end may have closed it already (see `run_turn`).
            if h.approvals.lock().unwrap().remove(&id).is_some() {
                h.emit(json!({ "kind": "approval_closed", "id": id }));
            }
        });
    }
}

#[cfg(test)]
mod model_list_tests {
    use super::*;

    /// The phone offers only models to chat with (ADR 0144), whichever form the backend lists.
    #[test]
    fn the_phone_is_offered_only_chat_models() {
        let backend = |options: bool| ark_model::Backend {
            provider: "ollama".into(),
            label: "Ollama".into(),
            identity: None,
            kind: ark_model::BackendKind::Local,
            ready: true,
            detail: String::new(),
            fix: None,
            models: vec!["tiny:1b".into(), "nomic-embed-text".into()],
            model_options: if options {
                ["tiny:1b", "nomic-embed-text"]
                    .iter()
                    .map(|id| ark_model::ModelOption {
                        id: id.to_string(),
                        label: id.to_string(),
                        efforts: Vec::new(),
                        default_effort: None,
                        chat: ark_model::is_chat_model(id),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            step: None,
        };
        for options in [true, false] {
            let listed = client_model_providers(vec![backend(options)]);
            let specs: Vec<&str> = listed[0].models.iter().map(|m| m.spec.as_str()).collect();
            assert_eq!(specs, vec!["ollama:tiny:1b"], "options: {options}");
        }
    }
}

/// The command of one setup step of a program, from the steps the catalog names. An install that
/// needs a tool this computer lacks stops here, with words, before a terminal opens.
fn setup_argv(
    program: ark_interact::ark_sdk::prelude::ark_model::cli::Cli,
    step: &str,
    has: impl Fn(&str) -> bool,
) -> anyhow::Result<Vec<String>> {
    match step {
        "install" => {
            if let Some(why) = program.install_blocker_where(has) {
                anyhow::bail!(why);
            }
            Ok(vec![
                "sh".into(),
                "-c".into(),
                program.install_line().into(),
            ])
        }
        "sign_in" => {
            let bin = program
                .locate()
                .ok_or_else(|| anyhow::anyhow!("{} is not installed here", program.label()))?;
            Ok(std::iter::once(bin.display().to_string())
                .chain(program.sign_in_args().iter().map(|a| a.to_string()))
                .collect())
        }
        other => anyhow::bail!("no step `{other}`"),
    }
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    use ark_interact::ark_sdk::prelude::ark_model::cli::Cli;

    #[test]
    fn an_install_without_its_tool_stops_with_words_and_opens_nothing() {
        let why = setup_argv(Cli::Opencode, "install", |_| false).unwrap_err();
        assert!(why.to_string().contains("Node.js"), "{why}");
        let why = setup_argv(Cli::Claude, "install", |_| false).unwrap_err();
        assert!(why.to_string().contains("curl"), "{why}");
        let argv = setup_argv(Cli::Opencode, "install", |tool| tool == "npm").unwrap();
        assert_eq!(argv[..2], ["sh", "-c"]);
        assert!(setup_argv(Cli::Opencode, "rm", |_| true).is_err());
    }
}

#[cfg(test)]
mod dictation_tests {
    use super::*;

    #[test]
    fn chunks_stop_at_exactly_eight_minutes_without_advancing_on_rejection() {
        let mut uploads = HashMap::new();
        let id = begin_dictation_upload(&mut uploads, "alice".into()).unwrap();
        let upload = uploads.get_mut(&id).unwrap();
        upload.bytes = 8 * 60 * 16_000 * 2 - 2;
        assert_eq!(
            write_dictation_chunk(upload, "alice", 0, &[0, 0]).unwrap(),
            1
        );
        assert_eq!(upload.bytes, 15_360_000);
        let file_len = upload.file.as_file().metadata().unwrap().len();
        assert!(write_dictation_chunk(upload, "alice", 1, &[0, 0]).is_err());
        assert_eq!(upload.bytes, 15_360_000);
        assert_eq!(upload.next, 1);
        assert_eq!(upload.chunks.len(), 1);
        assert_eq!(upload.file.as_file().metadata().unwrap().len(), file_len);
    }

    #[test]
    fn uploads_are_one_per_owner_and_expire() {
        let mut uploads = HashMap::new();
        let id = begin_dictation_upload(&mut uploads, "alice".into()).unwrap();
        assert!(begin_dictation_upload(&mut uploads, "alice".into()).is_err());
        begin_dictation_upload(&mut uploads, "bob".into()).unwrap();
        uploads.get_mut(&id).unwrap().touched =
            std::time::Instant::now() - std::time::Duration::from_secs(601);
        uploads.retain(|_, upload| upload.touched.elapsed() < std::time::Duration::from_secs(600));
        assert!(!uploads.contains_key(&id));
        assert_eq!(uploads.len(), 1);
    }

    #[test]
    fn chunks_enforce_owner_order_limits_and_idempotence() {
        let mut uploads = HashMap::new();
        let id = begin_dictation_upload(&mut uploads, "alice".into()).unwrap();
        let upload = uploads.get_mut(&id).unwrap();
        assert!(write_dictation_chunk(upload, "mallory", 0, b"one").is_err());
        assert!(write_dictation_chunk(upload, "alice", 1, b"one").is_err());
        assert_eq!(
            write_dictation_chunk(upload, "alice", 0, b"one").unwrap(),
            1
        );
        assert_eq!(
            write_dictation_chunk(upload, "alice", 0, b"one").unwrap(),
            1
        );
        assert!(write_dictation_chunk(upload, "alice", 0, b"two").is_err());
        assert!(write_dictation_chunk(upload, "alice", 1, &vec![0; DICTATION_CHUNK + 1]).is_err());
    }
}

/// Held while a listener with an account pairing serves a host ([`Host::account_hub_guard`]).
pub(crate) struct AccountHubGuard(Arc<Host>);

impl Drop for AccountHubGuard {
    fn drop(&mut self) {
        self.0
            .account_hubs
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The most event streams one joined computer holds open.
const MEMBER_EVENTS: usize = 4;

/// One of a joined computer's event streams ([`Host::member_event_slot`]).
pub(crate) struct MemberEventSlot {
    held: Arc<Mutex<HashMap<String, usize>>>,
    computer: String,
}

impl Drop for MemberEventSlot {
    fn drop(&mut self) {
        let mut held = self.held.lock().unwrap();
        if let Some(n) = held.get_mut(&self.computer) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                held.remove(&self.computer);
            }
        }
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;
    use ark_interact::ark_orchestrate::{AgentRecord, TaskRecord};

    fn task(state: &str) -> TaskRecord {
        serde_json::from_value(json!({
            "id": "t", "project": "p", "owner": "Mia", "objective": "Book it", "context": "",
            "origin": {"by": "external"}, "state": state, "created_ms": 1,
            "budget": ark_interact::ark_orchestrate::Budget::default(),
            "usage": ark_interact::ark_orchestrate::Usage::default(),
            "model": "m",
        }))
        .unwrap()
    }

    fn agent(state: &str) -> AgentRecord {
        serde_json::from_value(json!({
            "name": "Mia", "project": "p", "scope": "s", "state": state, "created_ms": 1,
            "spec": ark_interact::ark_orchestrate::AgentSpec::new("Mia"),
        }))
        .unwrap()
    }

    /// The page reads `view` and nothing else to tell a task that ended from one at work.
    #[test]
    fn a_board_row_carries_the_view_the_page_reads_and_not_the_runtimes_own_flag() {
        let shown = board_json(
            vec![],
            vec![],
            vec![("t".into(), task("done"))],
            vec![agent("running")],
        );
        let done = json!({"word": "Done", "tone": "success", "needs_you": false, "ended": true, "working": false});
        let running = json!({"word": "running", "tone": "accent", "needs_you": false, "ended": false, "working": true});
        assert_eq!(shown["tasks"]["t"]["view"], done);
        assert_eq!(shown["agents"][0]["view"], running);
        assert!(shown["tasks"]["t"]["view"].get("live").is_none());
        assert!(shown["agents"][0]["view"].get("live").is_none());
    }
}
