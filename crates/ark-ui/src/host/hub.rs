//! The agents of every computer that joined this runtime (ADR 0139).
//!
//! A computer that dialed in (ADR 0138) answers `hub_agents`: its live agents per project, and
//! one chat of its own per project that anchors operations on them. This runtime keeps a
//! mirror of each: a held chat on that anchor and a placed-agent record (ADR 0114) marked
//! `mirror`. The agent's home stays its computer; nothing is spawned or ended here and no file
//! is copied either way. The page and the phone then reach it like any placed agent.
//!
//! The phone (`client/v1`) reads a mirrored agent's conversations and messages from its
//! computer's own `client/v1` answers (`Links::client_read`, a fixed list of reads), and
//! writes through resource operations on the anchor, so the phone's receipt stays here.

use super::placed::{placed_delete, placed_lock, placed_read, placed_write, Placed};
use super::*;
use crate::resource::{
    ResourceAuthority, ResourceKind, ResourceLocation, ResourceOperationKind, ResourceRef,
};
use ark_interact::ark_orchestrate::{AgentRecord, AgentState};
use ark_interact::held::HeldChat;
use ark_interact::links::State;

/// The chat of a project here that anchors the runtime this one joined: by project id.
const HUB_ANCHOR: &str = "hub_anchor";
/// How long a listing waits for a computer before showing what it remembers.
const READ: std::time::Duration = std::time::Duration::from_secs(3);

impl Host {
    /// Whether the runtime this computer joined may make `method` with `params` here, with the
    /// hub token this computer gave it (ADR 0138, amended): the calls of `hub_scope`, and an
    /// answer only to a question this computer asked. Errors are the words the hub shows.
    pub(crate) fn hub_allows(&self, method: &str, params: &Value) -> Result<(), String> {
        crate::hub_scope::allowed(method, params)?;
        // A question that a chat this computer holds on another computer asks is answered
        // there, by whoever holds that chat: never on through here.
        if method == "approve" {
            if let Some(id) = params["id"].as_str() {
                if self
                    .held_questions()
                    .iter()
                    .any(|q| q["id"].as_str() == Some(id))
                {
                    return Err("That question is another computer's to answer".into());
                }
            }
        }
        Ok(())
    }

    /// `hub_agents {origin}` on a computer: its live agents per top project, with a chat of
    /// that project that anchors them. Projects that are copies of `origin`'s own are left
    /// out: `origin` placed those agents itself.
    pub(super) async fn hub_agents(self: &Arc<Self>, origin: &str) -> anyhow::Result<Value> {
        let copies = ark_interact::held::copies_of(&self.engine, origin);
        let rows = self.all_agents()?;
        let mut by_project: Vec<(Project, Vec<AgentRecord>)> = Vec::new();
        for entry in self.client_agents()? {
            if entry.agent.state == AgentState::Terminated
                || entry.project.parent.is_some()
                || copies.contains(entry.project.id.as_str())
            {
                continue;
            }
            match by_project
                .iter_mut()
                .find(|(p, _)| p.id == entry.project.id)
            {
                Some((_, agents)) => agents.push(entry.agent),
                None => by_project.push((entry.project, vec![entry.agent])),
            }
        }
        let mut out = Vec::new();
        for (project, agents) in by_project {
            let session = self.hub_anchor(&project)?;
            let previews: serde_json::Map<String, Value> = rows
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["project"] == json!(project.id))
                .map(|r| {
                    (
                        r["name"].as_str().unwrap_or("").to_string(),
                        r["preview"].clone(),
                    )
                })
                .collect();
            out.push(json!({
                "project": project.id,
                "project_name": project.name,
                "session": session,
                "agents": agents,
                "previews": previews,
            }));
        }
        Ok(json!(out))
    }

    /// The chat of `project` that anchors the runtime this one joined: the one made before,
    /// else a new one.
    fn hub_anchor(self: &Arc<Self>, project: &Project) -> anyhow::Result<String> {
        if let Some(v) = self
            .engine
            .store
            .get_record(HUB_ANCHOR, project.id.as_str())?
        {
            if let Some(session) = v["session"].as_str() {
                if self.engine.store.get_session(session)?.is_some() {
                    return Ok(session.to_string());
                }
            }
        }
        let conv = self.open_sibling(None, &project.id)?;
        let session = conv.session();
        self.engine.store.put_record(
            HUB_ANCHOR,
            project.id.as_str(),
            "",
            &json!({ "session": session }),
        )?;
        Ok(session)
    }

    /// Read what every joined computer that answers has, and keep its mirrors. A computer
    /// that does not answer in time keeps what was remembered.
    pub(super) async fn adopt_computers(self: &Arc<Self>) {
        let Some(computers) = self.computers_handle() else {
            return;
        };
        // Not again within two seconds: the page and phones list agents often. A listing that
        // comes meanwhile shows what is remembered; it never waits on a slow computer.
        {
            let mut last = self.adopted.lock().await;
            if last.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(2)) {
                return;
            }
            *last = Some(std::time::Instant::now());
        }
        let me = ark_interact::held::runtime_id(&self.engine);
        let places: Vec<String> = computers
            .dial_names()
            .into_iter()
            .filter(|p| self.links.state(p) == Some(State::Ok))
            .collect();
        let answers = futures::future::join_all(places.iter().map(|place| {
            tokio::time::timeout(
                READ,
                self.links.hub(place, "hub_agents", json!({ "origin": me })),
            )
        }))
        .await;
        for (place, answer) in places.iter().zip(answers) {
            let Ok(Ok(v)) = answer else {
                continue;
            };
            let Some(runtime) = self.links.runtime_id(place) else {
                continue;
            };
            if let Err(error) = self.adopt(place, &runtime, &v) {
                tracing::warn!(%error, %place, "could not keep a computer's agents");
            }
        }
    }

    fn adopt(&self, place: &str, runtime: &str, v: &Value) -> anyhow::Result<()> {
        let mut seen = std::collections::HashSet::new();
        for p in v.as_array().into_iter().flatten() {
            let (Some(remote), Some(session)) = (p["project"].as_str(), p["session"].as_str())
            else {
                continue;
            };
            let name = p["project_name"].as_str().unwrap_or("project");
            let project = ark_interact::held::mirror_project(&self.engine, runtime, remote, name)?;
            let kept = ark_interact::held::get(&self.engine, session);
            if kept.as_ref().is_none_or(|c| !c.mirror || c.place != place) {
                ark_interact::held::keep(
                    &self.engine,
                    &HeldChat {
                        session: session.to_string(),
                        place: place.to_string(),
                        runtime: runtime.to_string(),
                        project: project.id.as_str().to_string(),
                        remote_project: remote.to_string(),
                        title: name.to_string(),
                        mirror: true,
                        ..Default::default()
                    },
                )?;
            }
            let agents: Vec<AgentRecord> = serde_json::from_value(p["agents"].clone())?;
            for record in agents {
                let key = (project.id.as_str().to_string(), record.name.clone());
                if let Some(existing) = placed_read(&self.engine.store, &key.0, &key.1) {
                    if !existing.mirror {
                        continue;
                    }
                }
                let preview = p["previews"][&record.name]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                seen.insert(key);
                let _held = placed_lock();
                placed_write(
                    &self.engine.store,
                    &Placed {
                        project: project.id.as_str().to_string(),
                        place: place.to_string(),
                        session: session.to_string(),
                        record,
                        folder: None,
                        own_folder: false,
                        mirror: true,
                        preview,
                    },
                )?;
            }
        }
        for gone in self
            .placed_all()
            .into_iter()
            .filter(|p| p.mirror && p.place == place)
            .filter(|p| !seen.contains(&(p.project.clone(), p.record.name.clone())))
        {
            placed_delete(&self.engine.store, &gone.project, &gone.record.name)?;
        }
        Ok(())
    }

    /// Forget the mirrors of a computer removed here.
    pub(super) fn forget_mirrors(&self, place: &str) {
        for p in self
            .placed_all()
            .into_iter()
            .filter(|p| p.mirror && p.place == place)
        {
            let _ = placed_delete(&self.engine.store, &p.project, &p.record.name);
        }
    }

    // -----------------------------------------------------------------------------------------
    // The phone.

    /// The mirrored agent a client's agent route or chat id names, with its anchor: by this
    /// runtime's project and name, by the computer's default chat id (`agent:<project there>:
    /// <name>`), or by a conversation id this runtime listed.
    pub(crate) fn client_mirror(&self, project: &str, name: &str) -> Option<(Placed, HeldChat)> {
        let placed = placed_read(&self.engine.store, project, name)?;
        let chat = self.held_chat(&placed.session)?;
        Some((placed, chat))
    }

    pub(crate) fn client_mirror_chat(&self, id: &str) -> Option<(Placed, HeldChat)> {
        if let Some(rest) = id.strip_prefix("agent:") {
            let (project, name) = rest.split_once(':')?;
            // The agent's own chat, by this runtime's project or the one on its computer.
            return self.placed_all().into_iter().find_map(|p| {
                let chat = self.held_chat(&p.session)?;
                (p.mirror
                    && p.record.name == name
                    && (p.project == project || chat.remote_project == project))
                    .then_some((p, chat))
            });
        }
        let (project, name) = self.mirror_threads.lock().unwrap().get(id).cloned()?;
        self.client_mirror(&project, &name)
    }

    /// `GET /client/v1/agents/{project}/{name}/conversations` for a mirrored agent: its
    /// computer's answer, with each conversation remembered for the chat and send routes.
    pub(crate) async fn client_mirror_conversations(
        &self,
        placed: &Placed,
        chat: &HeldChat,
    ) -> anyhow::Result<Value> {
        let path = format!(
            "/client/v1/agents/{}/{}/conversations",
            chat.remote_project, placed.record.name
        );
        let v = self.links.client_read(&chat.place, &path).await?;
        let mut threads = self.mirror_threads.lock().unwrap();
        if threads.len() > 4096 {
            threads.clear();
        }
        for c in v["conversations"].as_array().into_iter().flatten() {
            if let Some(id) = c["id"].as_str() {
                threads.insert(
                    id.to_string(),
                    (placed.project.clone(), placed.record.name.clone()),
                );
            }
        }
        Ok(v["conversations"].clone())
    }

    /// `GET /client/v1/chats/{id}` for a mirrored agent's chat: its computer's answer.
    pub(crate) async fn client_mirror_conversation(
        &self,
        placed: &Placed,
        chat: &HeldChat,
        id: &str,
    ) -> anyhow::Result<Value> {
        // The agent's own chat has the computer's project in its id there.
        let there = match id.starts_with("agent:") {
            true => format!("agent:{}:{}", chat.remote_project, placed.record.name),
            false => id.to_string(),
        };
        let mut v = self
            .links
            .client_read(&chat.place, &format!("/client/v1/chats/{there}"))
            .await?;
        if v["chat"].is_object() {
            v["chat"]["id"] = json!(id);
        }
        Ok(v)
    }

    /// One operation on the computer's project through the anchor.
    pub(crate) async fn mirror_op(
        &self,
        chat: &HeldChat,
        kind: ResourceOperationKind,
        input: Value,
    ) -> anyhow::Result<Value> {
        let reference = ResourceRef {
            location: ResourceLocation {
                runtime: chat.runtime.clone(),
                project: chat.remote_project.clone(),
                session: chat.session.clone(),
            },
            kind: ResourceKind::Project,
            id: String::new(),
            authority: ResourceAuthority::Chat,
        };
        // Straight to the link, not through `on_place`: what this runtime submits itself (a
        // hand-off) is never kept as the person's turn.
        if let Some(why) = self.unreachable(chat) {
            anyhow::bail!(why);
        }
        self.links
            .chat(
                &chat.place,
                "chat_resource",
                json!({
                    "session": chat.session,
                    "ref": reference,
                    "operation": { "kind": kind, "input": input },
                }),
            )
            .await
    }

    /// The person's message from a client to a mirrored agent: a person's turn on its
    /// computer, once per `request` (a retry finds the same task there).
    pub(crate) async fn client_mirror_send(
        &self,
        placed: &Placed,
        chat: &HeldChat,
        thread: Option<&str>,
        body: &str,
        request: &str,
    ) -> anyhow::Result<Value> {
        let mut task = json!({ "objective": body });
        if let Some(thread) = thread {
            task["thread"] = json!(thread);
        }
        let v = self
            .mirror_op(
                chat,
                ResourceOperationKind::SubmitTask,
                // The mutation's id as a fixed-length digest, within the bound a request id has
                // there.
                json!({
                    "agent": placed.record.name,
                    "request_id": format!("{:x}", sha2::Sha256::digest(request.as_bytes())),
                    "task": task,
                }),
            )
            .await?;
        if let Some(task) = v["task"].as_str() {
            self.remember_turn(&chat.place, task);
        }
        Ok(v)
    }

    /// A new conversation with a mirrored agent, on its computer: its id there.
    pub(crate) async fn client_mirror_start(
        &self,
        placed: &Placed,
        chat: &HeldChat,
    ) -> anyhow::Result<String> {
        let v = self
            .mirror_op(
                chat,
                ResourceOperationKind::AgentConversationStart,
                json!({ "agent": placed.record.name }),
            )
            .await?;
        let id = v["conversation"]["id"]
            .as_str()
            .or_else(|| v["conversation"].as_str())
            .ok_or_else(|| anyhow::anyhow!("{} did not start the conversation", chat.place))?
            .to_string();
        self.mirror_threads.lock().unwrap().insert(
            id.clone(),
            (placed.project.clone(), placed.record.name.clone()),
        );
        Ok(id)
    }
}

// ---------------------------------------------------------------------------------------------
// Across computers (ADR 0140).

/// A person's turn this runtime started on a computer: `<place>:<task>`.
const HUB_TURN: &str = "hub_turn";
/// Work one computer's agent handed to another's: `<place>:<stand-in task>`.
const HUB_HANDOFF: &str = "hub_handoff";
/// How often a hand-off's work there is read.
const WATCH: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Handed {
    from_place: String,
    from_project: String,
    stand_in: String,
    to_place: String,
    to_session: String,
    remote_task: String,
    #[serde(default)]
    done: bool,
}

impl Host {
    /// Keep that the person started `task` on `place` through this runtime: only such a turn
    /// may reach the person's agents on other computers.
    pub(super) fn remember_turn(&self, place: &str, task: &str) {
        let key = format!("{place}:{task}");
        let _ = self.engine.store.put_record(
            HUB_TURN,
            &key,
            place,
            &json!({ "place": place, "task": task }),
        );
    }

    /// What the computer `place` asks for one of its agents' turns (`POST /hub/v1/reach`).
    /// The turn must be the person's, started here, and still running there.
    pub(crate) async fn hub_reach(
        self: &Arc<Self>,
        place: &str,
        body: &Value,
    ) -> Result<Value, String> {
        let s = |k: &str| body[k].as_str().unwrap_or("").to_string();
        let (task, project) = (s("task"), s("project"));
        let started_here = self
            .engine
            .store
            .get_record(HUB_TURN, &format!("{place}:{task}"))
            .ok()
            .flatten()
            .is_some();
        if task.is_empty() || !started_here {
            return Err(
                "only a request the person sent through this runtime reaches other computers"
                    .into(),
            );
        }
        let Some(chat) = ark_interact::held::list(&self.engine, None)
            .into_iter()
            .find(|c| c.mirror && c.place == place && c.remote_project == project)
        else {
            return Err("that project is not kept here".into());
        };
        let state = self
            .mirror_op(&chat, ResourceOperationKind::Task, json!({ "task": task }))
            .await
            .map_err(|e| e.to_string())?;
        if matches!(
            state["task"]["state"].as_str(),
            Some("done" | "failed" | "cancelled") | None
        ) {
            return Err("the request that asked for it has ended".into());
        }
        let elsewhere: Vec<Placed> = self
            .placed_all()
            .into_iter()
            .filter(|p| p.mirror && p.place != place && p.record.state != AgentState::Terminated)
            .collect();
        match s("op").as_str() {
            "list" => Ok(json!({
                "agents": elsewhere.iter().map(|p| json!({
                    "name": p.record.name, "title": p.record.spec.title, "place": p.place,
                })).collect::<Vec<_>>(),
            })),
            "start" => {
                let key = format!("{place}:{}", s("stand_in"));
                if let Ok(Some(v)) = self.engine.store.get_record(HUB_HANDOFF, &key) {
                    return Ok(json!({ "task": v["remote_task"] }));
                }
                let Some(target) = elsewhere
                    .iter()
                    .find(|p| p.place == s("place") && p.record.name == s("to"))
                else {
                    return Err(format!("there is no agent `{}` on {}", s("to"), s("place")));
                };
                let Some(target_chat) = self.held_chat(&target.session) else {
                    return Err(format!("{} is not kept here", s("place")));
                };
                let mut task_spec = json!({
                    "objective": format!("{} (on {place}) asks: {}", s("from"), s("objective")),
                });
                if !s("context").is_empty() {
                    task_spec["context"] = json!(s("context"));
                }
                let request = format!("{:x}", sha2::Sha256::digest(key.as_bytes()));
                let v = self
                    .mirror_op(
                        &target_chat,
                        ResourceOperationKind::SubmitTask,
                        json!({ "agent": target.record.name, "request_id": request, "task": task_spec }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let remote = v["task"]
                    .as_str()
                    .or_else(|| v["task"]["id"].as_str())
                    .ok_or("the other computer did not start it")?
                    .to_string();
                let handed = Handed {
                    from_place: place.to_string(),
                    from_project: project,
                    stand_in: s("stand_in"),
                    to_place: target.place.clone(),
                    to_session: target.session.clone(),
                    remote_task: remote.clone(),
                    done: false,
                };
                let _ = self.engine.store.put_record(
                    HUB_HANDOFF,
                    &key,
                    place,
                    &serde_json::to_value(&handed).unwrap_or_default(),
                );
                self.watch_handoff(key, handed);
                Ok(json!({ "task": remote }))
            }
            _ => Err("not something a computer asks".into()),
        }
    }

    /// Follow a hand-off's work on its computer until it ends, then give its answer to the
    /// computer that handed it on. Both may be away meanwhile: it waits for them.
    fn watch_handoff(self: &Arc<Self>, key: String, handed: Handed) {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let answer = loop {
                tokio::time::sleep(WATCH).await;
                let Some(host) = me.upgrade() else { return };
                let Some(chat) = host.held_chat(&handed.to_session) else {
                    break Err(format!("{} was removed", handed.to_place));
                };
                if !host
                    .computers_handle()
                    .is_some_and(|c| c.dial_names().contains(&handed.from_place))
                {
                    return;
                }
                let Ok(v) = host
                    .mirror_op(
                        &chat,
                        ResourceOperationKind::Task,
                        json!({ "task": handed.remote_task }),
                    )
                    .await
                else {
                    continue;
                };
                let t = &v["task"];
                match t["state"].as_str() {
                    Some("done") => break Ok(t["result"].as_str().unwrap_or("").to_string()),
                    Some("failed") => {
                        break Err(t["error"].as_str().unwrap_or("it failed").to_string())
                    }
                    Some("cancelled") => break Err("it was stopped before it finished".to_string()),
                    _ => {}
                }
            };
            let (ok, text) = match answer {
                Ok(text) => (true, text),
                Err(error) => (false, error),
            };
            loop {
                let Some(host) = me.upgrade() else { return };
                let joined = host
                    .computers_handle()
                    .is_some_and(|c| c.dial_names().contains(&handed.from_place));
                if !joined {
                    // The computer that handed it on was removed: nobody waits for it.
                    return;
                }
                let sent = host
                    .links
                    .hub(
                        &handed.from_place,
                        "hub_reached_done",
                        json!({ "project": handed.from_project, "task": handed.stand_in, "ok": ok, "answer": text }),
                    )
                    .await;
                if sent.is_ok() {
                    let mut done = handed.clone();
                    done.done = true;
                    let _ = host.engine.store.put_record(
                        HUB_HANDOFF,
                        &key,
                        &handed.from_place,
                        &serde_json::to_value(&done).unwrap_or_default(),
                    );
                    return;
                }
                drop(host);
                tokio::time::sleep(WATCH).await;
            }
        });
    }

    /// Remove the computer `name` (`computer_remove`): there, then here with its chats and
    /// mirrors.
    pub(crate) async fn remove_computer(
        &self,
        name: &str,
        delete_store: bool,
        here_only: bool,
    ) -> anyhow::Result<()> {
        let c = self
            .computers
            .get()
            .ok_or_else(|| anyhow::anyhow!("this app does not add computers"))?;
        let sessions: Vec<String> = ark_interact::held::list(&self.engine, None)
            .into_iter()
            .filter(|c| c.place == name)
            .map(|c| c.session)
            .collect();
        c.remove(name, delete_store, here_only).await?;
        self.forget_place(name, &sessions).await;
        self.forget_mirrors(name);
        self.emit(json!({ "kind": "attention", "linked": true }));
        Ok(())
    }

    /// Forget, every few seconds, a computer whose credential an app's command ended on this
    /// store (`computers::remove_joined`), as if the person removed it here: it is signed out
    /// there when it answers, else at its next dial. Ends with the host.
    /// Starts once per host, however many listeners it has.
    pub(crate) fn watch_removed_computers(self: &Arc<Self>) {
        if !self
            .computers
            .get()
            .is_some_and(|c| c.start_watching_removed())
        {
            return;
        }
        let host = Arc::downgrade(self);
        tokio::spawn(async move {
            // A computer that could not be removed is told of once, not every pass.
            let mut told = std::collections::HashSet::new();
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let Some(host) = host.upgrade() else { return };
                let Some(c) = host.computers.get().cloned() else {
                    return;
                };
                for name in c.removed_elsewhere() {
                    // Keys it was sent stay there when it does not answer to forget them.
                    let gone = match host.remove_computer(&name, false, false).await {
                        Ok(()) => Ok(()),
                        Err(_) => host.remove_computer(&name, false, true).await,
                    };
                    if let Err(e) = gone {
                        if told.insert(name.clone()) {
                            tracing::warn!("computer {name}: {e:#}");
                        }
                    }
                }
            }
        });
    }

    /// Follow again the hand-offs a stopped process left open.
    pub(crate) fn resume_handoffs(self: &Arc<Self>) {
        let open: Vec<(String, Handed)> = self
            .engine
            .store
            .list_records(HUB_HANDOFF, None)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value::<Handed>(v).ok())
            .filter(|h| !h.done)
            .map(|h| (format!("{}:{}", h.from_place, h.stand_in), h))
            .collect();
        for (key, h) in open {
            self.watch_handoff(key, h);
        }
    }

    /// `hub_reached_done` on a computer: the runtime it joined says work its agent handed on
    /// ended there.
    pub(super) async fn hub_reached_done(&self, params: &Value) -> anyhow::Result<Value> {
        let project = params["project"].as_str().unwrap_or("");
        let task = params["task"].as_str().unwrap_or("");
        let o = self
            .siblings
            .project_orchestrator(&ProjectId(project.to_string()))?;
        let text = params["answer"].as_str().unwrap_or("").to_string();
        let answer = match params["ok"].as_bool() {
            Some(true) => Ok(text),
            _ => Err(text),
        };
        let ended = o.finish_elsewhere(task, answer).await;
        Ok(json!({ "ended": ended }))
    }
}
