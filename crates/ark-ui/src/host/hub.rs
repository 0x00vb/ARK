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
use sha2::Digest as _;

/// The chat of a project here that anchors the runtime this one joined: by project id.
const HUB_ANCHOR: &str = "hub_anchor";
/// How long a listing waits for a computer before showing what it remembers.
const READ: std::time::Duration = std::time::Duration::from_secs(3);

impl Host {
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
        self.on_place(
            chat,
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
        self.mirror_op(
            chat,
            ResourceOperationKind::SubmitTask,
            // The mutation's id, shortened to the bound a request id has there.
            json!({
                "agent": placed.record.name,
                "request_id": format!("{:x}", sha2::Sha256::digest(request.as_bytes())),
                "task": task,
            }),
        )
        .await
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
