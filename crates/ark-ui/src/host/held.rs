//! Chats this runtime shows whose place is another computer (ADR 0052). The person's current
//! chat may be one of them: then the calls a window makes on its chat go to that computer
//! through the link, named by session (`chat_*`), and that computer's events for it come back
//! here, numbered into this runtime's own stream. A question from there gets the id
//! `<runtime id>:<id>`, so it never meets one of this runtime's.
//!
//! ```text
//! window ── send, steer, cancel, approve, model, transcript, trace, context ──► Host
//!   Host ── held chat shown? ── Links::chat(place, chat_*) ──► the computer's runtime
//!   the computer's events ── relay (one per place): its held chats only, ids rewritten ──► Feed
//! ```
//!
//! Each held chat has a record here (`ark_interact::held`), so it stays listed after a restart
//! and while its computer does not answer; then it reads only.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ark_interact::held::{self, HeldChat};
use ark_interact::links::State;
use serde_json::{json, Value};

use super::agent_conversations::MessageInput;
use super::Host;

/// What this runtime knows of a held chat while it runs: kept in memory only.
#[derive(Default)]
pub(super) struct HeldLive {
    /// The input of its running turn.
    running: Option<String>,
    /// What its computer last said `summary` is for it.
    summary: Value,
    /// Its running turn's events so far, as its computer sent them when it was read.
    live: Vec<Value>,
    /// Its open questions, by the id windows see (`<runtime>:<id>`).
    questions: Vec<Value>,
    /// How many files differ on its computer from what this computer has (after its last turn).
    pub(super) changes: usize,
}

/// A chat made on another computer, or the question its project's copy needs answered first.
pub(super) enum Made {
    Ask(Value),
    Chat(Box<MadeChat>),
}

pub(super) struct MadeChat {
    pub(super) chat: HeldChat,
    pub(super) sent: Value,
}

/// How long a place's events may be silent (it pings every 15 s) before the stream counts as gone.
const IDLE: Duration = Duration::from_secs(40);
/// A stream that lives pings within this.
const PING_DUE: Duration = Duration::from_secs(16);

/// How long a held chat with a copy here waits for its computer before showing the copy.
const COPY_GRACE: Duration = Duration::from_millis(250);

impl Host {
    /// The held chat windows show now, if any.
    pub(super) fn shown_held(&self) -> Option<HeldChat> {
        let id = self.held.lock().unwrap().clone()?;
        held::get(&self.engine, &id)
    }

    /// The held chat `session`, when it is one.
    pub(super) fn held_chat(&self, session: &str) -> Option<HeldChat> {
        held::get(&self.engine, session)
    }

    /// The held chat a resource goes through. A file opened from a chat of an agent on that
    /// computer names the agent's chat there (ADR 0124), which this runtime does not hold: the
    /// held chat of the same project there carries it, and the computer checks the agent chat.
    fn held_resource_chat(&self, r: &crate::resource::ResourceRef) -> Option<HeldChat> {
        if let Some(chat) = self.held_chat(&r.location.session) {
            return Some(chat);
        }
        if r.kind != crate::resource::ResourceKind::File {
            return None;
        }
        ark_interact::held::list(&self.engine, None)
            .into_iter()
            .find(|c| c.runtime == r.location.runtime && c.remote_project == r.location.project)
    }

    /// The held chat a request is about: the one it names (`session` or `id`), else the one
    /// windows show.
    fn held_for(&self, params: &Value, key: &str) -> Option<HeldChat> {
        match params[key].as_str().filter(|s| !s.is_empty()) {
            Some(s) => self.held_chat(s),
            None => self.shown_held(),
        }
    }

    /// `{name, state}` of a held chat's place, as windows show it.
    fn place(&self, chat: &HeldChat) -> Value {
        let state = self.links.state(&chat.place);
        json!({
            "name": chat.place,
            "state": state.map(|s| json!(s)).unwrap_or(json!("gone")),
            "ports": self.links.ports(&chat.place),
        })
    }

    /// Words for a held chat that cannot take a call now; `None` when it can.
    pub(super) fn unreachable(&self, chat: &HeldChat) -> Option<String> {
        match self.links.state(&chat.place) {
            Some(State::Ok) => None,
            Some(State::Refused) => Some(format!(
                "{} signed this computer out: set it up again",
                chat.place
            )),
            Some(State::TooOld) => Some(format!(
                "{} runs an older version that cannot hold chats",
                chat.place
            )),
            Some(_) => Some(format!("{} is not answering", chat.place)),
            None => Some(format!("{} is not set up here", chat.place)),
        }
    }

    /// One call on a held chat's computer.
    pub(super) async fn on_place(
        &self,
        chat: &HeldChat,
        method: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        if let Some(why) = self.unreachable(chat) {
            anyhow::bail!(why);
        }
        // The chat's model goes with every call: the computer opens a chat again on its own
        // current model otherwise.
        let mut params = params;
        if !chat.spec.is_empty() && params.get("model").is_none() {
            params["model"] = json!(chat.spec);
        }
        // A person's message to a computer's own agent (ADR 0140): kept, so that turn may
        // reach the person's agents on other computers.
        let sends = chat.mirror
            && method == "chat_resource"
            && params["operation"]["kind"] == "submit_task"
            && params["operation"]["input"]["request_id"].is_string();
        let v = self.links.chat(&chat.place, method, params).await?;
        if sends {
            if let Some(task) = v["task"].as_str() {
                self.remember_turn(&chat.place, task);
            }
        }
        Ok(v)
    }

    /// A message to a held chat goes to `chat_send` there. Its pictures are files of the
    /// project there (the composer adds them with `upload_add`, a first message's go with the
    /// copy): that computer reads them, and refuses the whole message when it cannot.
    async fn held_send(self: &Arc<Self>, chat: &HeldChat, params: &Value) -> anyhow::Result<Value> {
        let mut m = super::send::Message::from_params(params)?;
        anyhow::ensure!(!m.text.trim().is_empty(), "nothing to send");
        m.model.clone_from(&chat.spec);
        // A computer that joined this one refuses a mode (`hub_scope`): it is checked here.
        if self.joined_places().contains(&chat.place) {
            if let Some((mode, revision)) = m.mode.take() {
                let live = self.held_live.lock().unwrap();
                let there = live.get(&chat.session).map(|l| &l.summary);
                anyhow::ensure!(
                    there.is_some_and(|v| v["execution_mode"] == json!(mode)
                        && v["execution_mode_revision"] == revision),
                    super::send::MODE_CHANGED
                );
            }
        }
        self.ensure_relay(&chat.place).await;
        self.on_place(chat, "chat_send", m.params(&chat.session))
            .await
    }

    /// What `summary` answers for a held chat: this runtime's summary of its project, with the
    /// chat's own model, session and grants from its computer, and its place.
    pub(super) fn held_summary(&self, chat: &HeldChat) -> Value {
        let mut v = self.summary();
        let live = self.held_live.lock().unwrap();
        let l = live.get(&chat.session);
        let theirs = l.map(|l| l.summary.clone()).unwrap_or(Value::Null);
        if let Ok(Some(p)) = self
            .engine
            .store
            .get_project(&ark_sdk::prelude::ProjectId(chat.project.clone()))
        {
            v["project"] = json!({
                "id": p.id, "name": p.name, "target": p.target, "current": true,
                "workspace": p.workspace,
            });
        }
        let project_name = v["project"]["name"].clone();
        let mut session = match &theirs["session"] {
            Value::Object(_) => theirs["session"].clone(),
            _ => json!({
                "id": chat.session,
                "short": chat.session.chars().take(8).collect::<String>(),
                "title": chat.title,
                "created_at": chat.created_at.and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok()),
                "updated_at": chat.updated_at.and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok()),
                "turns": chat.turns,
                "tokens": 0,
                "current": true,
            }),
        };
        session["project"] = json!(chat.project);
        session["project_name"] = project_name;
        v["session"] = session;
        if let Some(m) = theirs["model"].as_str() {
            v["model"] = json!(m);
        } else if !chat.model.is_empty() {
            v["model"] = json!(chat.model);
        }
        // The page sends back the mode it shows: the chat's, not this window's.
        v["execution_mode"] = theirs["execution_mode"].clone();
        v["execution_mode_revision"] = theirs["execution_mode_revision"].clone();
        v["grants"] = theirs["grants"].clone();
        if v["grants"].is_null() {
            v["grants"] = json!([]);
        }
        v["running"] = json!(l.is_some_and(|l| l.running.is_some()));
        v["changes"] = json!(l.map(|l| l.changes).unwrap_or(0));
        v["brought"] = json!(self.brought_count(chat));
        v["place"] = self.place(chat);
        v["location"] = json!(crate::resource::ResourceLocation {
            runtime: chat.runtime.clone(),
            project: chat.remote_project.clone(),
            session: chat.session.clone(),
        });
        v
    }

    /// Tell windows the held chat they show changed.
    fn emit_held_summary(&self, chat: &HeldChat) {
        if self.held.lock().unwrap().as_deref() == Some(&chat.session) {
            self.emit(json!({ "kind": "summary", "summary": self.held_summary(chat) }));
        }
    }

    /// Windows leave a held chat for one of this runtime's. The chat this runtime shows
    /// underneath may have changed meanwhile: its views are read again.
    pub(super) async fn leave_held(&self) {
        if self.held.lock().unwrap().take().is_some() && !self.cur().is_running() {
            self.refresh().await;
        }
    }

    /// A new chat on the computer `place`, in the project windows show (`new_session` with a
    /// place). It becomes the chat windows show.
    pub(super) async fn held_new(
        self: &Arc<Self>,
        place: &str,
        model: &str,
        big: bool,
    ) -> anyhow::Result<Value> {
        let project = self.project()?;
        let made = match self.held_make(place, &project, model, big).await? {
            Made::Ask(ask) => return Ok(json!({ "ask": ask, "place": place })),
            Made::Chat(made) => *made,
        };
        *self.held.lock().unwrap() = Some(made.chat.session.clone());
        let mut summary = self.held_summary(&made.chat);
        // What the send did: files kept back because the computer changed them, or none sent
        // because work runs in the copy there.
        summary["copy"] = made.sent;
        self.emit(json!({ "kind": "summary", "summary": summary }));
        self.emit_working();
        Ok(summary)
    }

    /// A new chat of `project` held on `place`, after the project's copy went there.
    pub(super) async fn held_make(
        self: &Arc<Self>,
        place: &str,
        project: &ark_sdk::prelude::Project,
        model: &str,
        big: bool,
    ) -> anyhow::Result<Made> {
        let probe = HeldChat {
            place: place.to_string(),
            ..Default::default()
        };
        if let Some(why) = self.unreachable(&probe) {
            anyhow::bail!(why);
        }
        // Its store id names its chats' questions and its copy: a computer that does not say it
        // runs an older version.
        let runtime = self.links.runtime_id(place).ok_or_else(|| {
            anyhow::anyhow!("{place} runs an older version that cannot hold chats")
        })?;
        self.ensure_relay(place).await;
        // The project goes first, so the chat finds it there.
        let sent = self.copy_send(place, project, big).await?;
        if !sent["ask"].is_null() {
            return Ok(Made::Ask(sent["ask"].clone()));
        }
        let v = self
            .links
            .chat(
                place,
                "chat_new",
                json!({
                    "origin": held::runtime_id(&self.engine),
                    "origin_project": project.id,
                    "name": project.name,
                    "model": model,
                }),
            )
            .await?;
        let session = v["session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("{place} did not start the chat"))?
            .to_string();
        let now = time::OffsetDateTime::now_utc();
        let chat = HeldChat {
            session: session.clone(),
            place: place.to_string(),
            runtime,
            project: project.id.as_str().to_string(),
            remote_project: v["project"]["id"].as_str().unwrap_or_default().to_string(),
            title: String::new(),
            model: v["summary"]["model"].as_str().unwrap_or(model).to_string(),
            spec: model.to_string(),
            created_at: Some(now),
            updated_at: Some(now),
            turns: 0,
            mirror: false,
        };
        held::keep(&self.engine, &chat)?;
        self.held_live.lock().unwrap().insert(
            session,
            HeldLive {
                summary: v["summary"].clone(),
                ..Default::default()
            },
        );
        Ok(Made::Chat(Box::new(MadeChat { chat, sent })))
    }

    /// Show the held chat `chat`: what its computer has of it now, or its record when that
    /// computer does not answer (then it reads only).
    pub(super) async fn held_open(self: &Arc<Self>, chat: HeldChat) -> anyhow::Result<Value> {
        // Windows show the chat's project: move this runtime's own chat there first.
        if self.project().ok().map(|p| p.id.as_str().to_string()) != Some(chat.project.clone()) {
            self.leave_held().await;
            let id = chat.project.clone();
            let _ = self
                .switch(super::Target::Change, move |ix| {
                    ix.open_project(&id).map(|_| ())
                })
                .await;
        }
        *self.held.lock().unwrap() = Some(chat.session.clone());
        // A computer that is not answering, or is gone, is shown as that at once: the waits
        // below take seconds on it.
        if !matches!(
            self.links.state(&chat.place),
            Some(State::Ok | State::Starting)
        ) {
            self.emit_held_summary(&chat);
        }
        let copy = held::copy(&self.engine, &chat.session);
        if let Some(copy) = &copy {
            let mut live = self.held_live.lock().unwrap();
            let l = live.entry(chat.session.clone()).or_default();
            if l.summary.is_null() {
                l.summary = copy.summary.clone();
            }
        }
        let read = {
            let (host, chat) = (self.clone(), chat.clone());
            tokio::spawn(async move {
                host.ensure_relay(&chat.place).await;
                let _ = host.held_read(&chat).await;
            })
        };
        // With a copy here, a slow computer is not waited for and one that is away not at
        // all: windows are told when it says more.
        if copy.is_some() {
            let mut read = read;
            let grace = match self.links.state(&chat.place) {
                Some(State::Ok | State::Starting) => COPY_GRACE,
                _ => Duration::ZERO,
            };
            if tokio::time::timeout(grace, &mut read).await.is_err() {
                let (host, chat) = (self.clone(), chat.clone());
                tokio::spawn(async move {
                    let _ = read.await;
                    host.held_read_late(&chat);
                });
            }
        } else {
            let _ = read.await;
        }
        let summary = self.held_summary(&chat);
        // A computer that does not answer keeps this open waiting: windows that went to
        // another chat meanwhile stay there.
        if self.held.lock().unwrap().as_deref() == Some(&chat.session) {
            self.emit(json!({ "kind": "summary", "summary": summary }));
            self.emit_working();
        }
        Ok(summary)
    }

    /// A held chat's computer answered after its copy was shown.
    fn held_read_late(&self, chat: &HeldChat) {
        let running = self
            .held_live
            .lock()
            .unwrap()
            .get(&chat.session)
            .is_some_and(|l| l.running.is_some());
        // A turn at work there: windows read the chat again to show it.
        if running && self.held.lock().unwrap().as_deref() == Some(&chat.session) {
            self.emit(json!({ "kind": "resync" }));
        }
        self.emit_held_summary(chat);
        self.emit_working();
    }

    /// A held chat's last turns: from its computer, or the copy here when that computer is
    /// away or slow. A later answer that differs makes the shown chat read again.
    async fn held_transcript(self: &Arc<Self>, chat: &HeldChat) -> anyhow::Result<Value> {
        let Some(copy) = held::copy(&self.engine, &chat.session).filter(|c| !c.turns.is_empty())
        else {
            return self.held_turns(chat).await;
        };
        let copy = Value::Array(copy.turns);
        if self.links.state(&chat.place) != Some(State::Ok) {
            return Ok(copy);
        }
        let mut read = {
            let (host, chat) = (self.clone(), chat.clone());
            tokio::spawn(async move { host.held_turns(&chat).await })
        };
        match tokio::time::timeout(COPY_GRACE, &mut read).await {
            Ok(Ok(Ok(turns))) => Ok(turns),
            Ok(_) => Ok(copy),
            Err(_) => {
                let (host, session) = (self.clone(), chat.session.clone());
                let shown = copy.clone();
                tokio::spawn(async move {
                    if let Ok(Ok(turns)) = read.await {
                        host.held_turns_changed(&session, &shown, &turns);
                    }
                });
                Ok(copy)
            }
        }
    }

    /// Read a held chat's last turns from its computer and keep them here.
    async fn held_turns(&self, chat: &HeldChat) -> anyhow::Result<Value> {
        let v = self
            .on_place(
                chat,
                "chat_read",
                json!({ "session": chat.session, "limit": held::COPY_TURNS }),
            )
            .await?;
        self.keep_held_copy(chat, &v["summary"], v["transcript"].as_array());
        Ok(v["transcript"].clone())
    }

    fn keep_held_copy(&self, chat: &HeldChat, summary: &Value, turns: Option<&Vec<Value>>) {
        let kept = held::keep_copy(
            &self.engine,
            &chat.session,
            Some(summary),
            turns.map(Vec::as_slice),
        );
        if let Err(error) = kept {
            tracing::warn!(%error, place = %chat.place, "could not keep a copy of a held chat");
        }
    }

    /// The window shows `shown` of this chat and its computer has `turns`: read it again.
    fn held_turns_changed(&self, session: &str, shown: &Value, turns: &Value) {
        if shown != turns && self.held.lock().unwrap().as_deref() == Some(session) {
            self.emit(json!({ "kind": "resync" }));
        }
    }

    /// Read a held chat's state from its computer into memory (and its record's title).
    async fn held_read(&self, chat: &HeldChat) -> anyhow::Result<Value> {
        let v = self
            .on_place(
                chat,
                "chat_read",
                json!({ "session": chat.session, "limit": 0 }),
            )
            .await?;
        let runtime = self.runtime_of(chat);
        self.keep_held_copy(chat, &v["summary"], None);
        {
            let mut live = self.held_live.lock().unwrap();
            let l = live.entry(chat.session.clone()).or_default();
            l.summary = v["summary"].clone();
            l.running = v["running"].as_str().map(str::to_string);
            l.live = v["live"].as_array().cloned().unwrap_or_default();
            l.questions = v["approvals"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| self.held_question(chat, &runtime, q))
                .collect();
        }
        let title = v["summary"]["session"]["title"].as_str().unwrap_or("");
        let turns = v["summary"]["session"]["turns"].as_u64().unwrap_or(0) as u32;
        if title != chat.title || turns != chat.turns {
            let mut c = chat.clone();
            c.title = title.to_string();
            c.turns = turns;
            let _ = held::keep(&self.engine, &c);
        }
        Ok(v)
    }

    /// The prefix of a held chat's question ids: its computer's store id, else its place.
    fn runtime_of(&self, chat: &HeldChat) -> String {
        if !chat.runtime.is_empty() {
            return chat.runtime.clone();
        }
        self.links
            .runtime_id(&chat.place)
            .unwrap_or_else(|| chat.place.clone())
    }

    /// A question from a held chat's computer, as windows here see it.
    fn held_question(&self, chat: &HeldChat, runtime: &str, q: &Value) -> Value {
        let mut v = only(
            q,
            &[
                "id", "request", "line", "title", "choices", "chat", "asked_ms",
            ],
        );
        v["id"] = json!(format!("{runtime}:{}", id_text(&q["id"])));
        v["remote_id"] = q["id"].clone();
        v["session"] = json!(chat.session);
        v["place"] = json!(chat.place);
        if v["choices"].is_array() && self.joined_places().contains(&chat.place) {
            let mut choices: Vec<ark_interact::Choice> =
                serde_json::from_value(v["choices"].take()).unwrap_or_default();
            crate::hub_scope::once_or_no(&mut choices);
            v["choices"] = json!(choices);
        }
        if let Ok(Some(p)) = self
            .engine
            .store
            .get_project(&ark_sdk::prelude::ProjectId(chat.project.clone()))
        {
            v["project"] = json!({ "id": p.id, "name": p.name });
        }
        if v["asked_ms"].is_null() {
            v["asked_ms"] = json!(crate::notify::now_ms());
        }
        v
    }

    /// Every held chat's open questions (for `hello` and the person's devices).
    pub(super) fn held_questions(&self) -> Vec<Value> {
        self.held_live
            .lock()
            .unwrap()
            .values()
            .flat_map(|l| l.questions.clone())
            .collect()
    }

    /// Held chats running a turn, as `working` lists them.
    pub(super) fn held_working(&self) -> Vec<Value> {
        let running: Vec<(String, String)> = self
            .held_live
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(s, l)| Some((s.clone(), l.running.clone()?)))
            .collect();
        running
            .into_iter()
            .filter_map(|(s, input)| {
                let c = self.held_chat(&s)?;
                Some(json!({
                    "session": s, "title": c.title, "project": c.project, "input": input,
                    "place": c.place,
                }))
            })
            .collect()
    }

    /// Rows for `sessions`: held chats in the same shape as this runtime's, with their place.
    pub(super) fn held_rows(&self, project: Option<&str>) -> Vec<Value> {
        let shown = self.held.lock().unwrap().clone();
        let names: HashMap<String, String> = self
            .engine
            .store
            .list_projects()
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.id.as_str().to_string(), p.name))
            .collect();
        let live = self.held_live.lock().unwrap();
        held::list(&self.engine, project)
            .into_iter()
            .map(|c| {
                let fmt = |t: Option<time::OffsetDateTime>| {
                    t.and_then(|t| {
                        t.format(&time::format_description::well_known::Rfc3339)
                            .ok()
                    })
                };
                let mut row = json!({
                    "id": c.session,
                    "short": c.session.chars().take(8).collect::<String>(),
                    "title": c.title,
                    "project": c.project,
                    "project_name": names.get(&c.project).cloned().unwrap_or_default(),
                    "created_at": fmt(c.created_at),
                    "updated_at": fmt(c.updated_at),
                    "turns": c.turns,
                    "tokens": 0,
                    "current": shown.as_deref() == Some(&c.session),
                    "place": self.place(&c),
                    "participants": live.get(&c.session).and_then(|state| state.summary["session"]["participants"].as_array()),
                });
                if live.get(&c.session).is_some_and(|l| l.running.is_some()) {
                    row["working"] = json!(true);
                }
                row
            })
            .collect()
    }

    /// `place_bring`, as the window asked for it on `chat`.
    async fn bring_asked(
        self: &Arc<Self>,
        chat: &HeldChat,
        params: &Value,
    ) -> anyhow::Result<Value> {
        if let Some(why) = self.unreachable(chat) {
            anyhow::bail!(why);
        }
        let choices: HashMap<String, String> =
            serde_json::from_value(params["choices"].clone()).unwrap_or_default();
        let big = params["big"].as_bool().unwrap_or(false);
        let r = self.place_bring(chat, &choices, big).await;
        // Also when it failed: what it did bring can be undone.
        self.emit_held_summary(chat);
        r
    }

    /// The calls a window makes on its chat, when that chat is held elsewhere. `None`: not a
    /// held chat's call; the host answers it as usual.
    pub(super) async fn held_route(
        self: &Arc<Self>,
        method: &str,
        params: &Value,
    ) -> Option<anyhow::Result<Value>> {
        let s = |k: &str| params[k].as_str().unwrap_or("").to_string();
        match method {
            "dictation_status" | "dictation_begin" | "dictation_chunk" | "dictation_preview"
            | "dictation_finish" | "dictation_cancel" => {
                // Empty means here, even if a held chat is now shown. Never follow focus.
                let place = match params.get("place") {
                    Some(Value::String(place)) => place,
                    _ => return Some(Err(anyhow::anyhow!("dictation needs its chosen computer"))),
                };
                if let Some(expected) = params["runtime"].as_str() {
                    let actual = if place.is_empty() {
                        Some(ark_interact::held::runtime_id(&self.engine))
                    } else {
                        self.links.runtime_id(place)
                    };
                    if actual.as_deref() != Some(expected) {
                        return Some(Err(anyhow::anyhow!(
                            "the recording's computer changed; try again"
                        )));
                    }
                }
                if place.is_empty() {
                    return None;
                }
                let mut forwarded = params.clone();
                forwarded["place"] = json!("");
                Some(self.links.chat(place, method, forwarded).await)
            }
            "resource" => {
                let reference: crate::resource::ResourceRef =
                    match serde_json::from_value(params["ref"].clone()) {
                        Ok(r) => r,
                        Err(e) => return Some(Err(e.into())),
                    };
                let here = ark_interact::held::runtime_id(&self.engine);
                if reference.location.runtime == here {
                    return None;
                }
                if let crate::resource::ResourceAuthority::Project { route } = &reference.authority
                {
                    let route = route.clone();
                    let kept = {
                        let routes = self.project_resource_routes.lock().unwrap();
                        routes.get(&route).cloned()
                    };
                    let Some(kept) = kept else {
                        return Some(Err(anyhow::anyhow!("that project Terminal route ended")));
                    };
                    if kept.runtime != reference.location.runtime
                        || kept.local_project != reference.location.project
                        || kept.kind != reference.kind
                        || kept.terminal != reference.id
                    {
                        return Some(Err(anyhow::anyhow!(
                            "the project Terminal route does not match that resource"
                        )));
                    }
                    let Some(place) = kept.place.as_deref() else {
                        return Some(Err(anyhow::anyhow!(
                            "that project Terminal route is not remote"
                        )));
                    };
                    if self.links.state(place) != Some(State::Ok) {
                        return Some(Err(anyhow::anyhow!("{place} is not answering")));
                    }
                    let operation = serde_json::from_value::<crate::resource::ResourceOperation>(
                        params["operation"].clone(),
                    );
                    let closes = operation.as_ref().is_ok_and(|operation| {
                        operation.kind == crate::resource::ResourceOperationKind::TerminalClose
                    });
                    let answer = match (&kept.anchor, operation) {
                        (Some(_), Ok(operation)) => {
                            Box::pin(self.anchor_terminal_call(&route, &kept, operation)).await
                        }
                        (Some(_), Err(error)) => Err(error.into()),
                        (None, _) => {
                            self.links
                                .chat(
                                    place,
                                    "project_resource",
                                    json!({
                                        "origin": ark_interact::held::runtime_id(&self.engine),
                                        "origin_project": kept.source_project,
                                        "ref": reference,
                                        "operation": params["operation"],
                                    }),
                                )
                                .await
                        }
                    };
                    if closes && answer.is_ok() {
                        self.end_project_terminal_routes(
                            &kept.runtime,
                            &kept.local_project,
                            &kept.terminal,
                        );
                    }
                    return Some(answer);
                }
                let Some(chat) = self.held_resource_chat(&reference) else {
                    return Some(Err(anyhow::anyhow!("no linked chat owns that resource")));
                };
                if chat.runtime != reference.location.runtime
                    || chat.remote_project != reference.location.project
                {
                    return Some(Err(anyhow::anyhow!(
                        "the resource location does not match its chat"
                    )));
                }
                // Words for work in progress do not cross (ADR 0170): they go as a task of
                // their own, which the agent takes next.
                let message = params["operation"]["kind"] == "message_agent";
                let operation = if message {
                    match MessageInput::parse(&params["operation"]["input"]) {
                        Ok(input) => input.into_task(),
                        Err(refused) => return Some(Err(refused.into())),
                    }
                } else {
                    params["operation"].clone()
                };
                let answer = self
                    .on_place(
                        &chat,
                        "chat_resource",
                        json!({
                            "session": reference.location.session,
                            "ref": reference,
                            "operation": operation,
                        }),
                    )
                    .await;
                Some(if params["operation"]["kind"] == "agent_command" {
                    answer.map_err(|error| super::placed::older(&chat.place, error))
                } else if message {
                    answer.map(|_| json!({ "delivered": false }))
                } else {
                    answer
                })
            }
            "summary" => {
                let chat = self.shown_held()?;
                Some(Ok(self.held_summary(&chat)))
            }
            // Ambient context belongs to the runtime that owns the chat. A held SSH or Cloud
            // chat must never fall back to the foreground app on this computer.
            "computer_context" => self.shown_held().map(|_| Ok(Value::Null)),
            "send" => {
                let chat = self.shown_held()?;
                Some(self.held_send(&chat, params).await)
            }
            "steer" | "cancel" => {
                let chat = self.held_for(params, "session")?;
                let call = if method == "steer" {
                    "chat_steer"
                } else {
                    "chat_cancel"
                };
                Some(
                    self.on_place(
                        &chat,
                        call,
                        json!({ "session": chat.session, "text": s("text") }),
                    )
                    .await,
                )
            }
            "approve" => {
                let id = params["id"].as_str()?;
                let q = self
                    .held_questions()
                    .into_iter()
                    .find(|q| q["id"].as_str() == Some(id))?;
                let chat = self.held_chat(q["session"].as_str().unwrap_or(""))?;
                let r = self
                    .on_place(
                        &chat,
                        "chat_approve",
                        json!({ "session": chat.session, "id": q["remote_id"], "decision": params["decision"] }),
                    )
                    .await;
                if r.is_ok() {
                    self.close_held_question(&chat.session, id);
                }
                Some(r.map(|_| json!({})))
            }
            "model" => {
                let chat = self.shown_held()?;
                Some(
                    async {
                        let v = self
                            .on_place(
                                &chat,
                                "chat_model",
                                json!({ "session": chat.session, "spec": s("spec") }),
                            )
                            .await?;
                        let mut c = chat.clone();
                        c.model = v["model"].as_str().unwrap_or_default().to_string();
                        c.spec = s("spec");
                        held::keep(&self.engine, &c)?;
                        if let Some(l) = self.held_live.lock().unwrap().get_mut(&chat.session) {
                            l.summary = v;
                        }
                        let summary = self.held_summary(&c);
                        self.emit(json!({ "kind": "summary", "summary": summary }));
                        Ok(summary)
                    }
                    .await,
                )
            }
            "rename_session" => {
                let chat = self.held_for(params, "id")?;
                Some(
                    async {
                        let v = self
                            .on_place(
                                &chat,
                                "chat_rename",
                                json!({ "session": chat.session, "title": s("title") }),
                            )
                            .await?;
                        let mut c = chat.clone();
                        c.title = s("title");
                        held::keep(&self.engine, &c)?;
                        if let Some(l) = self.held_live.lock().unwrap().get_mut(&chat.session) {
                            l.summary = v;
                        }
                        self.emit_held_summary(&c);
                        self.chat_changed(&chat.session);
                        Ok(self.held_summary(&c))
                    }
                    .await,
                )
            }
            "transcript" => {
                let chat = self.held_for(params, "session")?;
                let limit = params["limit"].as_u64().unwrap_or(held::COPY_TURNS as u64);
                let before = params["before"].as_u64();
                // The last turns are what a copy here holds; anything else is asked there.
                if before.is_none() && limit == held::COPY_TURNS as u64 {
                    return Some(self.held_transcript(&chat).await);
                }
                let mut p = json!({ "session": chat.session, "limit": limit });
                if let Some(b) = before {
                    p["before"] = json!(b);
                }
                Some(
                    self.on_place(&chat, "chat_read", p)
                        .await
                        .map(|v| v["transcript"].clone()),
                )
            }
            "trace" | "call" => {
                let chat = self.shown_held()?;
                let mut p = json!({ "session": chat.session });
                if let Some(i) = params["index"].as_u64() {
                    p["index"] = json!(i);
                }
                let trace = self.on_place(&chat, "chat_trace", p).await;
                if method == "trace" {
                    return Some(trace);
                }
                Some(trace.and_then(|t| {
                    let k = params["n"].as_u64().unwrap_or(0) as usize;
                    let t: Option<ark_interact::Trace> = serde_json::from_value(t)?;
                    let t = t.ok_or_else(|| anyhow::anyhow!("no call #{k}"))?;
                    let call = t
                        .call(k)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("no call #{k}"))?;
                    let entries: Vec<_> = t
                        .entries
                        .into_iter()
                        .filter(|e| e.call == Some(k))
                        .collect();
                    // The call's stored invocation stays on its computer.
                    Ok(json!({ "call": call, "invocation": Value::Null, "entries": entries }))
                }))
            }
            "context" => {
                let chat = self.shown_held()?;
                Some(
                    self.on_place(&chat, "chat_context", json!({ "session": chat.session }))
                        .await,
                )
            }
            "command" => {
                let chat = self.shown_held()?;
                let word = s("line");
                let word = word.split_whitespace().next().unwrap_or("");
                match word {
                    // Moving to another chat or project leaves this one.
                    "/new" | "/resume" | "/project" => {
                        self.leave_held().await;
                        None
                    }
                    // Lists and help read this computer's records; this chat stays shown.
                    "/sessions" | "/chats" | "/help" | "/?" | "/waiting" => None,
                    _ => Some(Err(anyhow::anyhow!(
                        "this chat runs on {}; that command works in chats on this computer",
                        chat.place
                    ))),
                }
            }
            "new_session" => {
                let place = s("place");
                if place.is_empty() || place == "here" {
                    self.leave_held().await;
                    return None;
                }
                let big = params["big"].as_bool().unwrap_or(false);
                Some(self.held_new(&place, &s("model"), big).await)
            }
            "open_session" => match self.held_chat(&s("id")) {
                Some(chat) => Some(self.held_open(chat).await),
                None => {
                    self.leave_held().await;
                    None
                }
            },
            // The files that changed on a held chat's computer, and bringing them here.
            "place_changes" => {
                let chat = self.held_for(params, "session")?;
                Some(
                    async {
                        if let Some(why) = self.unreachable(&chat) {
                            anyhow::bail!(why);
                        }
                        self.place_changes(&chat, false).await
                    }
                    .await,
                )
            }
            "place_bring" => {
                let chat = self.held_for(params, "session")?;
                Some(self.bring_asked(&chat, params).await)
            }
            "place_undo" => {
                let chat = self.held_for(params, "session")?;
                let r = self.place_undo(&chat).await;
                self.emit_held_summary(&chat);
                Some(r)
            }
            // Who answers on the chat's computer: its models, a program's step there.
            "models" => {
                let chat = self.shown_held()?;
                Some(self.on_place(&chat, "chat_models", json!({})).await)
            }
            "model_accounts"
            | "model_account_key"
            | "model_account_add"
            | "model_account_rename"
            | "model_account_reconnect"
            | "model_account_remove"
            | "model_account_usage"
            | "subscription_usage" => {
                let chat = self.shown_held()?;
                Some(
                    self.on_place(&chat, &format!("chat_{method}"), params.clone())
                        .await,
                )
            }
            "place_models" => {
                let place = s("place");
                if place.is_empty() {
                    return Some(Err(anyhow::anyhow!("which computer?")));
                }
                Some(self.links.chat(&place, "chat_models", json!({})).await)
            }
            "worker_offers" => {
                let chat = self.shown_held()?;
                Some(self.on_place(&chat, "chat_worker_offers", json!({})).await)
            }
            "worker_setup" => {
                let chat = self.shown_held()?;
                Some(
                    async {
                        let mut p = params.clone();
                        p["session"] = json!(chat.session);
                        self.on_place(&chat, "chat_worker_setup", p).await
                    }
                    .await,
                )
            }
            "place_setup" => {
                let chat = self.shown_held()?;
                Some(
                    async {
                        let mut p = params.clone();
                        p["session"] = json!(chat.session);
                        self.on_place(&chat, "chat_setup", p).await
                    }
                    .await,
                )
            }
            // A key for the chat's computer: the one typed, or the one saved here, which goes
            // only when the person asks for it.
            "place_key" => {
                let chat = self.shown_held();
                let place = chat
                    .as_ref()
                    .map(|chat| chat.place.clone())
                    .unwrap_or_else(|| s("place"));
                if place.is_empty() {
                    return Some(Err(anyhow::anyhow!("which computer?")));
                }
                Some(
                    async {
                        let provider = s("provider");
                        let key = match s("key") {
                            k if !k.trim().is_empty() => k,
                            _ => self
                                .api_keys()
                                .and_then(|k| k.saved_key(&provider))
                                .ok_or_else(|| {
                                    anyhow::anyhow!("no {provider} key is saved here")
                                })?,
                        };
                        let v = self
                            .links
                            .chat(
                                &place,
                                "chat_key",
                                json!({ "provider": provider, "key": key }),
                            )
                            .await?;
                        let hash = {
                            use sha2::Digest;
                            format!("{:x}", sha2::Sha256::digest(key.trim().as_bytes()))
                        };
                        held::key_sent(&self.engine, &place, &provider, &hash);
                        Ok(v)
                    }
                    .await,
                )
            }
            "switch_project" | "open_project" | "add_project" => {
                self.leave_held().await;
                None
            }
            // The sidebar's agents and what moves or ends one are this runtime's, whichever
            // chat the window shows.
            "agents" if params["all"].as_bool() == Some(true) => None,
            "agent_move" | "agent_end" | "agent_restore" | "agent_folder" | "agent_change_undo"
            | "agent_change_state" => None,
            // Explicitly window-local or relationship-wide. This is the complete fallthrough
            // set while a held chat is shown; adding a host method requires classifying it.
            "hello"
            | "places"
            | "computers"
            | "home_computer"
            | "computer_hosts"
            | "computer_tailnet"
            | "computer_tailnet_on"
            | "computer_invite"
            | "port_open"
            | "hub_leave"
            | "hub_agents"
            | "instructions"
            | "instructions_set"
            | "instructions_share"
            | "hub_reached_done"
            | "computer_add"
            | "computer_remove"
            | "computer_terminal"
            | "working"
            | "projects"
            | "sessions"
            | "rename_project"
            | "project_folder"
            | "attention"
            | "attention_all"
            | "attention_answer"
            | "attention_go"
            | "attention_seen"
            | "push_key"
            | "push_add"
            | "push_remove"
            | "push_devices"
            | "push_here"
            | "devices_signed_in"
            | "device_sign_out"
            | "api_keys"
            | "api_key_save"
            | "api_key_forget"
            | "vault_list"
            | "vault_save"
            | "vault_replace"
            | "vault_delete"
            | "vault_restore"
            | "vault_revoke"
            | "capabilities"
            | "capability_connect"
            | "capability_turn"
            | "capability_disconnect"
            | "plugins"
            | "marketplace_plugins"
            | "marketplace_add"
            | "marketplace_remove"
            | "plugin_add"
            | "plugin_remove"
            | "plugin_restart"
            | "upload_project_parts"
            | "upload_project_finish"
            | "upload_project_cancel"
            | "ext" => None,
            // Calls that name their project, their item's runtime or their own place, or are
            // the whole runtime's: the sidebar's groups, agents' exchanges and contacts, the
            // Schedules view, attention items, this Mac's Computer settings, lending, a project
            // Terminal, a detached window's new chat. The Computer banner's Stop, Check again
            // and Review stay refused: the screen in use may be the shown chat's computer.
            "groups"
            | "group_create"
            | "group_update"
            | "group_delete"
            | "group_messages"
            | "group_send"
            | "exchange_lines"
            | "exchange_talk"
            | "agent_contacts"
            | "agent_chats"
            | "folder_schedule"
            | "folder_board"
            | "folder_sections"
            | "folder_documents"
            | "folder_plugins"
            | "plugin_call"
            | "calendar_events"
            | "attention_clear"
            | "attention_restore"
            | "attention_open"
            | "lend_offers"
            | "lend_sign_ins"
            | "frame_check"
            | "project_terminal_open"
            | "window_new_session" => None,
            other => self.shown_held().map(|chat| {
                Err(anyhow::anyhow!(
                    "`{other}` is not routed for resources on {}; nothing ran on this computer",
                    chat.place
                ))
            }),
        }
    }

    /// The computer `place` was removed: its chats leave the screen, their questions the
    /// tray, its terminals and its follower stop.
    pub(super) async fn forget_place(&self, place: &str, sessions: &[String]) {
        self.project_resource_routes
            .lock()
            .unwrap()
            .retain(|_, route| route.place.as_deref() != Some(place));
        // Remove aliases where the resources live before deleting our knowledge of the chats.
        // Failure is harmless: aliases are ephemeral and a disconnected runtime cannot emit to
        // this removed link, but an available runtime must not retain them.
        for session in sessions {
            let _ = self
                .links
                .chat(
                    place,
                    "chat_forget_resources",
                    json!({ "session": session }),
                )
                .await;
        }
        for session in sessions {
            self.resource_subscribers.remove_session(session);
        }
        let closed: Vec<String> = {
            let mut live = self.held_live.lock().unwrap();
            sessions
                .iter()
                .filter_map(|s| live.remove(s))
                .flat_map(|l| l.questions)
                .filter_map(|q| q["id"].as_str().map(str::to_string))
                .collect()
        };
        for id in closed {
            self.emit(json!({ "kind": "approval_closed", "id": id }));
        }
        if let Some((task, _)) = self.relays.lock().unwrap().remove(place) {
            task.abort();
        }
        let shown = self.held.lock().unwrap().clone();
        if shown.is_some_and(|s| sessions.contains(&s)) {
            self.leave_held().await;
            self.emit(json!({ "kind": "summary", "summary": self.summary() }));
        }
        self.emit_working();
    }

    fn close_held_question(&self, session: &str, id: &str) {
        let removed = {
            let mut live = self.held_live.lock().unwrap();
            live.get_mut(session).is_some_and(|l| {
                let n = l.questions.len();
                l.questions.retain(|q| q["id"].as_str() != Some(id));
                l.questions.len() != n
            })
        };
        if removed {
            self.emit(json!({ "kind": "approval_closed", "id": id }));
        }
    }

    /// Follow the events of every place that holds a chat for this runtime (at start).
    pub(super) fn start_relays(self: &Arc<Self>) {
        let mut places: Vec<String> = held::list(&self.engine, None)
            .into_iter()
            .map(|c| c.place)
            .collect();
        places.sort();
        places.dedup();
        for p in places {
            self.spawn_relay(&p);
        }
    }

    /// Follow `place`'s events, and wait a little for the stream to start so a turn sent next
    /// is not missed.
    pub(super) async fn ensure_relay(self: &Arc<Self>, place: &str) {
        let mut ready = self.spawn_relay(place);
        let _ = tokio::time::timeout(Duration::from_secs(5), ready.wait_for(|r| *r)).await;
    }

    fn spawn_relay(self: &Arc<Self>, place: &str) -> tokio::sync::watch::Receiver<bool> {
        let mut relays = self.relays.lock().unwrap();
        if let Some((task, ready)) = relays.get(place) {
            if !task.is_finished() {
                return ready.clone();
            }
        }
        let (tx, rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(relay(Arc::downgrade(self), place.to_string(), tx));
        relays.insert(place.to_string(), (task, rx.clone()));
        rx
    }

    /// One event from `place`: passed on when it is one of its held chats', and only a chat's
    /// kinds of event with their known fields: the computer is trusted with its chats, not with
    /// this computer's windows.
    fn held_event(self: &Arc<Self>, place: &str, ev: Value) {
        let kind = ev["kind"].as_str().unwrap_or("").to_string();
        let fields: &[&str] = match kind.as_str() {
            "text" => &["kind", "session", "text"],
            "event" => &["kind", "session", "event", "activity"],
            "turn_started" => &["kind", "session", "input"],
            "turn_finished" => &[
                "kind",
                "session",
                "ok",
                "cancelled",
                "error",
                "out_of_credit",
                "model_away",
                "answer",
                "steps",
                "footer",
                "index",
                "resume",
                "elapsed_ms",
                "undelivered",
            ],
            "approval" => &[
                "kind", "session", "id", "request", "line", "title", "choices", "chat",
            ],
            "approval_closed" => &["kind", "id"],
            "term" => &[
                "kind",
                "session",
                "ref",
                "generation",
                "cursor",
                "data",
                "exit",
            ],
            "proc" => &["kind", "session", "ref", "event", "here"],
            "files_changed" => &["kind", "session", "ref", "project", "paths"],
            // An app job on that computer (an install) reports to the window whose call
            // started it: only an event that names such a chat's resource passes.
            "ext" => &["kind", "session", "ref", "name", "payload"],
            "orch" => &[
                "kind", "session", "ref", "event", "line", "tone", "activity",
            ],
            _ => return,
        };
        let mut ev = only(&ev, fields);
        if kind == "approval_closed" {
            let found = self.held_live.lock().unwrap().iter().find_map(|(s, l)| {
                l.questions
                    .iter()
                    .find(|q| q["remote_id"] == ev["id"] && q["place"] == json!(place))
                    .map(|q| (s.clone(), q["id"].as_str().unwrap_or("").to_string()))
            });
            if let Some((session, local)) = found {
                self.close_held_question(&session, &local);
            }
            return;
        }
        let Some(session) = ev["session"].as_str().map(str::to_string) else {
            return;
        };
        // A project resource event already carries its validated, session-bound alias.
        if kind == "ext" && (ev.get("ref").is_none() || !self.job_event_of(&mut ev)) {
            return;
        }
        if matches!(
            kind.as_str(),
            "term" | "proc" | "orch" | "files_changed" | "ext"
        ) && ev.get("ref").is_some()
        {
            let Ok(reference) =
                serde_json::from_value::<crate::resource::ResourceRef>(ev["ref"].clone())
            else {
                return;
            };
            if let crate::resource::ResourceAuthority::Project { route } = &reference.authority {
                let valid = self
                    .project_resource_routes
                    .lock()
                    .unwrap()
                    .get(route)
                    .is_some_and(|kept| {
                        kept.place.as_deref() == Some(place)
                            && kept.runtime == reference.location.runtime
                            && kept.local_project == reference.location.project
                            && kept.kind == reference.kind
                            && kept.terminal == reference.id
                    });
                if valid {
                    self.emit(ev);
                }
                return;
            }
            let Some(chat) = self
                .held_chat(&reference.location.session)
                .filter(|c| c.place == place)
            else {
                return;
            };
            if reference.location.runtime == chat.runtime
                && reference.location.project == chat.remote_project
            {
                self.emit(ev);
            }
            return;
        }
        let Some(chat) = self.held_chat(&session).filter(|c| c.place == place) else {
            return;
        };
        match kind.as_str() {
            "approval" => {
                let runtime = self.runtime_of(&chat);
                let q = self.held_question(&chat, &runtime, &ev);
                // Already listed from a read of the chat while the stream started.
                if self.held_questions().iter().any(|x| x["id"] == q["id"]) {
                    return;
                }
                let mut out = q.clone();
                out["kind"] = json!("approval");
                self.held_live
                    .lock()
                    .unwrap()
                    .entry(session)
                    .or_default()
                    .questions
                    .push(q);
                self.notify_soon();
                self.emit(out);
            }
            "turn_started" => {
                {
                    let mut live = self.held_live.lock().unwrap();
                    let l = live.entry(session).or_default();
                    l.running = ev["input"].as_str().map(str::to_string);
                    l.live.clear();
                }
                self.forget_brought(&chat);
                self.emit(ev);
                self.emit_held_summary(&chat);
                self.emit_working();
            }
            "turn_finished" => {
                let open: Vec<String> = {
                    let mut live = self.held_live.lock().unwrap();
                    let l = live.entry(session.clone()).or_default();
                    l.running = None;
                    l.live.clear();
                    l.questions
                        .drain(..)
                        .filter_map(|q| q["id"].as_str().map(str::to_string))
                        .collect()
                };
                for id in open {
                    self.emit(json!({ "kind": "approval_closed", "id": id }));
                }
                let mut c = chat.clone();
                c.updated_at = Some(time::OffsetDateTime::now_utc());
                if ev["index"].is_number() {
                    c.turns = c.turns.max(ev["index"].as_u64().unwrap_or(0) as u32 + 1);
                }
                let _ = held::keep(&self.engine, &c);
                let shown = self.held.lock().unwrap().as_deref() == Some(&session);
                ev["summary"] = if shown {
                    self.held_summary(&c)
                } else {
                    Value::Null
                };
                self.emit(ev);
                self.emit_working();
                // Its title and model as its computer has them after the turn.
                let me = self.clone();
                tokio::spawn(async move {
                    if me.held_read(&c).await.is_err() {
                        return;
                    }
                    // The turn that ended stays readable here if the computer goes away.
                    if let Err(error) = me.held_turns(&c).await {
                        tracing::warn!(%error, place = %c.place, "could not read a held chat's turns");
                    }
                    // How many files differ there now: windows offer to bring them.
                    if let Ok(v) = me.place_changes(&c, false).await {
                        let n = v["count"].as_u64().unwrap_or(0) as usize;
                        if let Some(l) = me.held_live.lock().unwrap().get_mut(&c.session) {
                            l.changes = n;
                        }
                        me.emit(json!({
                            "kind": "place_changes", "session": c.session, "place": c.place,
                            "count": n,
                        }));
                    }
                    if let Some(c) = me.held_chat(&c.session) {
                        me.emit_held_summary(&c);
                    }
                });
            }
            _ => self.emit(ev),
        }
    }

    /// After `place`'s stream starts again: its held chats' state as it is now, since events
    /// may have been missed meanwhile.
    async fn held_resync(self: &Arc<Self>, place: &str) {
        let chats: Vec<HeldChat> = held::list(&self.engine, None)
            .into_iter()
            .filter(|c| c.place == place)
            .collect();
        let shown = self.held.lock().unwrap().clone();
        for c in chats {
            let known = self.held_live.lock().unwrap().contains_key(&c.session);
            if !known && shown.as_deref() != Some(&c.session) {
                continue;
            }
            let was = self
                .held_live
                .lock()
                .unwrap()
                .get(&c.session)
                .and_then(|l| l.running.clone());
            if self.held_read(&c).await.is_err() {
                continue;
            }
            if shown.as_deref() == Some(c.session.as_str()) {
                // What it did while the stream was gone, when the copy here was shown.
                let before = held::copy(&self.engine, &c.session).map(|k| Value::Array(k.turns));
                if let Ok(turns) = self.held_turns(&c).await {
                    if let Some(before) = before {
                        self.held_turns_changed(&c.session, &before, &turns);
                    }
                }
            }
            let now = self
                .held_live
                .lock()
                .unwrap()
                .get(&c.session)
                .and_then(|l| l.running.clone());
            // A turn that ended while the stream was gone: windows read the chat again.
            if was.is_some() && now.is_none() {
                let summary = if shown.as_deref() == Some(&c.session) {
                    self.held_summary(&c)
                } else {
                    Value::Null
                };
                self.emit(json!({
                    "kind": "turn_finished", "session": c.session, "ok": true,
                    "resync": true, "summary": summary,
                }));
            }
            self.emit_held_summary(&c);
        }
        self.emit_working();
    }

    /// `hello`'s view of the held chat windows show: `(summary, running, live)`.
    pub(super) fn held_hello(&self, chat: &HeldChat) -> (Value, Option<String>, Vec<Value>) {
        let (_, fed) = self.feed.position(&chat.session);
        let live = self.held_live.lock().unwrap();
        let l = live.get(&chat.session);
        let running = l.and_then(|l| l.running.clone());
        // Events this runtime passed on since the turn started, else those its computer had.
        let events = if fed.is_empty() {
            l.map(|l| l.live.clone()).unwrap_or_default()
        } else {
            fed
        };
        drop(live);
        (self.held_summary(chat), running, events)
    }
}

/// A question id as text (`7` or `"q-1"`).
fn id_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Follow `place`'s events for its held chats, starting again with backoff when the stream
/// goes. Ends when the host does.
async fn relay(host: Weak<Host>, place: String, ready: tokio::sync::watch::Sender<bool>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let Some(h) = host.upgrade() else { return };
        let links = h.links();
        // Woken when the link changes (set, up again), not only by the clock.
        let mut changed = links.subscribe();
        let mut woken = links.waking();
        let up = links.state(&place) == Some(State::Ok);
        drop(h);
        let rx = if up {
            links.chat_events(&place).await.ok()
        } else {
            None
        };
        drop(links);
        if let Some(mut rx) = rx {
            let _ = ready.send(true);
            backoff = Duration::from_secs(1);
            if let Some(h) = host.upgrade() {
                h.held_resync(&place).await;
            }
            let mut heard = tokio::time::Instant::now();
            let mut due = heard + IDLE;
            loop {
                tokio::select! {
                    ev = rx.recv() => {
                        let Some(ev) = ev else { break };
                        heard = tokio::time::Instant::now();
                        due = heard + IDLE;
                        let Some(h) = host.upgrade() else { return };
                        h.held_event(&place, ev);
                    }
                    _ = tokio::time::sleep_until(due) => break,
                    // After a wake, a stream that lives says its next ping in time.
                    Ok(()) = woken.changed() => due = heard + PING_DUE,
                    r = changed.recv() => {
                        let Some(h) = host.upgrade() else { return };
                        let closed = matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed));
                        if closed || h.links().state(&place) != Some(State::Ok) {
                            break;
                        }
                    }
                }
            }
            let _ = ready.send(false);
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = changed.recv() => {}
            Ok(()) = woken.changed() => backoff = Duration::from_millis(500),
        }
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

impl Host {
    /// Whether `ev` (an `ext` event of another computer) is a job event the app declared, in
    /// the job shape. Its payload is rebuilt from the job fields: nothing else crosses.
    fn job_event_of(&self, ev: &mut Value) -> bool {
        let named = ev["name"].as_str().is_some_and(|name| {
            self.job_events
                .get()
                .is_some_and(|names| names.contains(name))
        });
        let payload = &ev["payload"];
        let (Some(id), Some(state)) = (payload["id"].as_u64(), payload["state"].as_str()) else {
            return false;
        };
        if !named || !matches!(state, "running" | "done" | "failed") {
            return false;
        }
        let mut job = json!({ "id": id, "state": state });
        if let Some(text) = payload["text"].as_str() {
            job["text"] = json!(text.chars().take(2000).collect::<String>());
        }
        if let Some(percent) = payload["percent"].as_i64() {
            job["percent"] = json!(percent);
        }
        ev["payload"] = job;
        true
    }
}

/// `v` with only these fields.
fn only(v: &Value, fields: &[&str]) -> Value {
    let mut out = serde_json::Map::new();
    for f in fields {
        if let Some(x) = v.get(*f) {
            out.insert(f.to_string(), x.clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_fields_are_kept() {
        let v = json!({ "kind": "text", "text": "hi", "seq": 3, "html": "<b>" });
        assert_eq!(
            only(&v, &["kind", "text"]),
            json!({ "kind": "text", "text": "hi" })
        );
    }

    async fn window_holding_a_chat() -> (Arc<Host>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let ark = ark_sdk::prelude::Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(ark_model::MockProvider::new("m", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let (host, _) = crate::ArkUi::new(crate::App::new("Test").ark(ark))
            .job_event("job:state")
            .open()
            .await
            .unwrap();
        held::keep(
            &host.engine,
            &HeldChat {
                session: "chat_a".into(),
                place: "vps".into(),
                runtime: "R".into(),
                project: "mine".into(),
                remote_project: "P".into(),
                ..HeldChat::default()
            },
        )
        .unwrap();
        (host, dir)
    }

    fn job_from(session: &str, runtime: &str, project: &str, name: &str) -> Value {
        json!({
            "kind": "ext",
            "session": session,
            "name": name,
            "payload": { "id": 1, "state": "done" },
            "ref": {
                "location": { "runtime": runtime, "project": project, "session": session },
                "kind": "extension",
                "id": "job.run",
            },
        })
    }

    /// A far computer's job event reaches the window only for a chat held from that place, on
    /// that runtime and project, under a name the app declared.
    #[tokio::test]
    async fn a_far_job_event_needs_its_chat_runtime_project_and_declared_name() {
        let (host, _dir) = window_holding_a_chat().await;
        let mut seen = host.subscribe();
        let drain = |seen: &mut tokio::sync::broadcast::Receiver<Value>| {
            std::iter::from_fn(|| seen.try_recv().ok())
                .filter(|v| v["kind"] == "ext")
                .count()
        };
        for (place, ev) in [
            ("vps", job_from("chat_b", "R", "P", "job:state")),
            ("vps", job_from("chat_a", "R", "other", "job:state")),
            ("vps", job_from("chat_a", "elsewhere", "P", "job:state")),
            ("vps", job_from("chat_a", "R", "P", "ark:summary")),
            ("laptop", job_from("chat_a", "R", "P", "job:state")),
        ] {
            host.held_event(place, ev);
        }
        assert_eq!(drain(&mut seen), 0, "every one of them is dropped");
        host.held_event("vps", job_from("chat_a", "R", "P", "job:state"));
        assert_eq!(drain(&mut seen), 1);
    }
}
