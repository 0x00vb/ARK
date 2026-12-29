//! Agents that run on another computer the person picked (ADR 0114).
//!
//! An agent has one home. Moving it spawns its spec on the target computer, keeps a record of
//! where it went, and ends it here (its old chats stay readable here). Operations on it then
//! cross the link as resource operations of a chat held there: the chat only anchors the
//! project replica, so no new route exists.

use super::held::Made;
use super::*;
use crate::resource::{
    ResourceAuthority, ResourceKind, ResourceLocation, ResourceOperationKind, ResourceRef,
};
use ark_interact::ark_orchestrate::{AgentRecord, AgentState};
use ark_interact::held::HeldChat;
use ark_interact::links::State;
use ark_sdk::prelude::ark_runtime::worker::WorkerState;

const PLACED: &str = "placed_agent";

/// A placed agent that was deleted, kept so that Undo can bring it back on its computer.
const ENDED: &str = "placed_agent_ended";

/// How long a deleted placed agent can still be brought back. The window's Undo lasts seconds;
/// the record is gone after a day.
const ENDED_KEPT_MS: u64 = 24 * 60 * 60 * 1000;

/// How long a sidebar read waits for a computer's answer before showing what is remembered. It
/// is one bound for everything a listing asks of that computer, not one per question.
const READ: std::time::Duration = std::time::Duration::from_secs(3);
/// How long a change on another computer may take: past it nobody knows whether it was made.
const CHANGE: std::time::Duration = std::time::Duration::from_secs(15);

/// How long what a listing read from a computer is reused, so that the sidebar, Schedules and
/// Search asking at once cost the computer one round of questions.
const SHARED: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a listing waits for a computer it already remembers before it answers from memory.
/// The read goes on, and windows are told when it brought something new.
const GRACE: std::time::Duration = std::time::Duration::from_millis(150);

/// An agent's chats as its computer last listed them.
const PLACED_CHATS: &str = "placed_chats";

/// A read of another computer in progress.
pub(super) struct Refresh {
    /// Closes when the read ends. Holds why it failed.
    done: tokio::sync::watch::Receiver<Option<String>>,
    /// A listing answered before it ended.
    missed: bool,
}

/// What a computer said about a placed agent's work: whether a chat asks, and the chats at work.
pub(super) type Work = (bool, Vec<Value>);

/// An agent of this runtime's project that runs on another computer.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Placed {
    pub project: String,
    pub place: String,
    /// The chat held on that computer that names its replica of the project.
    pub session: String,
    /// The agent as that computer last said it was.
    pub record: AgentRecord,
    /// The agent's folder on that computer, as it last said.
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub own_folder: bool,
    /// An agent whose home is a computer that joined this runtime (ADR 0139): kept from what
    /// that computer says, never spawned or ended here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// Its last answer, as its computer said.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
}

impl Placed {
    fn key(project: &str, agent: &str) -> String {
        format!("{project}:{agent}")
    }
}

impl Host {
    fn placed_get(&self, project: &str, agent: &str) -> Option<Placed> {
        placed_read(&self.engine.store, project, agent)
    }

    /// Give an agent that runs on another computer a new title, there and in the kept record.
    pub(super) async fn placed_retitle(&self, placed: &Placed, title: &str) -> anyhow::Result<()> {
        let chat = self
            .held_chat(&placed.session)
            .ok_or_else(|| anyhow::anyhow!("{} no longer holds this agent", placed.place))?;
        let mut spec = placed.record.spec.clone();
        spec.title = title.to_string();
        let record = self
            .place_op(
                &chat,
                ResourceOperationKind::SpawnAgent,
                json!({ "spec": spec }),
            )
            .await?;
        self.placed_keep(&Placed {
            record: serde_json::from_value(record)?,
            ..placed.clone()
        })
    }

    fn placed_keep(&self, placed: &Placed) -> anyhow::Result<()> {
        self.placed_reads_drop(&Placed::key(&placed.project, &placed.record.name));
        let _held = placed_lock();
        placed_write(&self.engine.store, placed)
    }

    fn placed_forget(&self, project: &str, agent: &str) -> anyhow::Result<()> {
        self.placed_reads_drop(&Placed::key(project, agent));
        placed_delete(&self.engine.store, project, agent)
    }

    fn placed_reads_drop(&self, key: &str) {
        self.placed_reads.lock().unwrap().remove(key);
    }

    /// A local agent was deleted: Undo now means that agent, not an older one of the same name
    /// that was deleted on another computer.
    pub(super) fn placed_ended_clear(&self, project: &str, agent: &str) {
        if let Err(error) = ended_delete(&self.engine.store, project, agent) {
            tracing::warn!(%error, "could not drop the kept record of a deleted agent");
        }
    }

    pub(super) fn placed_all(&self) -> Vec<Placed> {
        self.engine
            .store
            .list_records(PLACED, None)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| match serde_json::from_value(v) {
                Ok(placed) => Some(placed),
                Err(error) => {
                    tracing::warn!(%error, "skipped a placed agent record that does not read");
                    None
                }
            })
            .collect()
    }

    /// The titles of a placed agent's chats as its computer last listed them (none until it did).
    pub(super) fn remembered_chats(&self, placed: &Placed) -> Vec<String> {
        let key = Placed::key(&placed.project, &placed.record.name);
        let rows = match self.engine.store.get_record(PLACED_CHATS, &key) {
            Ok(Some(rows)) => rows,
            Ok(None) => return Vec::new(),
            Err(error) => {
                tracing::warn!(%error, "could not read a placed agent's remembered chats");
                return Vec::new();
            }
        };
        match serde_json::from_value::<Vec<ark_interact::ark_orchestrate::AgentThread>>(rows) {
            Ok(rows) => rows.into_iter().map(|t| t.title).collect(),
            Err(error) => {
                tracing::warn!(%error, "a placed agent's remembered chats do not read");
                Vec::new()
            }
        }
    }

    /// One operation on the project replica a held chat names.
    pub(super) async fn place_op(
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
        .map_err(|e| older(&chat.place, e))
    }

    /// An agent's folder on the computer that holds it: `change` as in `agent_folder_of`.
    async fn place_folder(
        &self,
        chat: &HeldChat,
        agent: &str,
        change: Option<Option<&str>>,
    ) -> anyhow::Result<(String, bool)> {
        let mut input = json!({ "agent": agent });
        if let Some(path) = change {
            input["path"] = json!(path);
        }
        let v = self
            .place_op(chat, ResourceOperationKind::AgentFolder, input)
            .await?;
        let folder = v["folder"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("{} did not say the folder", chat.place))?;
        Ok((
            folder.to_string(),
            v["own_folder"].as_bool().unwrap_or(false),
        ))
    }

    /// `agent_folder` for an agent that runs on another computer: the folder is there. `None`
    /// when the agent runs here.
    pub(super) async fn placed_folder(
        &self,
        project: &str,
        agent: &str,
        path: Option<&str>,
    ) -> anyhow::Result<Option<Value>> {
        let Some(placed) = self.placed_get(project, agent) else {
            return Ok(None);
        };
        let chat = self
            .held_chat(&placed.session)
            .ok_or_else(|| anyhow::anyhow!("{} no longer holds `{agent}`", placed.place))?;
        let (folder, own) = self.place_folder(&chat, agent, Some(path)).await?;
        self.placed_remember(&placed, None, Some((folder.clone(), own)))?;
        Ok(Some(json!({ "folder": folder, "own_folder": own })))
    }

    /// Start `read` under `key` unless a read under it is in flight. `read` says whether it
    /// changed anything; if so and a listing had already answered, windows list again.
    fn read_behind(
        self: &Arc<Self>,
        key: &str,
        read: impl std::future::Future<Output = Result<bool, String>> + Send + 'static,
    ) -> tokio::sync::watch::Receiver<Option<String>> {
        let mut reading = self.reading.lock().unwrap();
        if let Some(running) = reading.get(key).filter(|r| r.done.has_changed().is_ok()) {
            return running.done.clone();
        }
        let (tx, done) = tokio::sync::watch::channel(None);
        reading.insert(
            key.to_string(),
            Refresh {
                done: done.clone(),
                missed: false,
            },
        );
        let (host, key) = (self.clone(), key.to_string());
        tokio::spawn(async move {
            let read = read.await;
            let missed = host
                .reading
                .lock()
                .unwrap()
                .remove(&key)
                .is_some_and(|r| r.missed);
            match read {
                Ok(true) if missed => host.emit(json!({ "kind": "attention", "linked": true })),
                Ok(_) => {}
                Err(why) => {
                    tx.send_replace(Some(why));
                }
            }
        });
        done
    }

    /// Wait at most `limit` for a read: why it failed (`None` when it did not) once it ended,
    /// or `None` outside when it is still going.
    async fn refreshed_within(
        &self,
        key: &str,
        mut done: tokio::sync::watch::Receiver<Option<String>>,
        limit: std::time::Duration,
    ) -> Option<Option<String>> {
        // Closed, not changed: the sender drops when the read ends.
        let ended = async { while done.changed().await.is_ok() {} };
        if tokio::time::timeout(limit, ended).await.is_err() {
            if let Some(running) = self.reading.lock().unwrap().get_mut(key) {
                running.missed = true;
            }
            return None;
        }
        let why = done.borrow().clone();
        Some(why)
    }

    /// `agent_chats` for an agent that runs on another computer (moved there, or made there):
    /// its chats are on that computer, listed through the chat held there. `None` when the
    /// agent runs here.
    pub(super) async fn placed_chats(
        self: &Arc<Self>,
        project: &str,
        agent: &str,
    ) -> anyhow::Result<Option<Value>> {
        let Some(placed) = self.placed_get(project, agent) else {
            return Ok(None);
        };
        let chat = self
            .held_chat(&placed.session)
            .ok_or_else(|| anyhow::anyhow!("{} no longer holds `{agent}`", placed.place))?;
        let id = Placed::key(project, agent);
        let remembered = || {
            self.engine
                .store
                .get_record(PLACED_CHATS, &id)
                .ok()
                .flatten()
        };
        let before = remembered();
        if before.is_some() && self.links.state(&placed.place) != Some(State::Ok) {
            return Ok(before);
        }
        let key = format!("chats:{}:{id}", placed.place);
        let limit = if before.is_some() { GRACE } else { READ };
        let (host, id_kept, agent) = (self.clone(), id.clone(), agent.to_string());
        let done = self.read_behind(&key, async move {
            let rows = host
                .place_op(
                    &chat,
                    ResourceOperationKind::AgentConversations,
                    json!({ "agent": agent }),
                )
                .await
                .map_err(|e| format!("{e:#}"))?;
            let store = &host.engine.store;
            let changed =
                store.get_record(PLACED_CHATS, &id_kept).ok().flatten() != Some(rows.clone());
            if changed {
                store
                    .put_record(PLACED_CHATS, &id_kept, &chat.place, &rows)
                    .map_err(|e| format!("{e:#}"))?;
            }
            Ok(changed)
        });
        let ended = self.refreshed_within(&key, done, limit).await;
        match (remembered(), ended) {
            (Some(rows), _) => Ok(Some(rows)),
            (None, Some(Some(why))) => anyhow::bail!(why),
            (None, _) => anyhow::bail!("{} did not answer in time", placed.place),
        }
    }

    /// Whether the computer offers the model an agent runs with. When it does not answer in
    /// time the model stays: the move is not the place to guess.
    async fn place_offers(&self, chat: &HeldChat, model: Option<&str>) -> bool {
        let Some(spec) = model.filter(|m| !m.is_empty()) else {
            return true;
        };
        let call = if spec.starts_with("agent:") {
            "chat_worker_offers"
        } else {
            "chat_models"
        };
        let Ok(Ok(list)) = tokio::time::timeout(READ, self.on_place(chat, call, json!({}))).await
        else {
            return true;
        };
        spec_offered(spec, &list)
    }

    async fn place_agents(&self, chat: &HeldChat) -> anyhow::Result<Vec<AgentRecord>> {
        let v = self
            .place_op(chat, ResourceOperationKind::Agents, json!({}))
            .await?;
        Ok(serde_json::from_value(v)?)
    }

    /// The chat held on `place` that names `project`'s replica there: one that exists, else a
    /// new one. A project too large to send without asking stops the move.
    async fn place_anchor(
        self: &Arc<Self>,
        place: &str,
        project: &Project,
    ) -> anyhow::Result<HeldChat> {
        if let Some(chat) = ark_interact::held::list(&self.engine, Some(project.id.as_str()))
            .into_iter()
            .find(|c| c.place == place && !c.runtime.is_empty() && !c.remote_project.is_empty())
        {
            return Ok(chat);
        }
        match self.held_make(place, project, "", false).await? {
            Made::Chat(made) => Ok(made.chat),
            Made::Ask(_) => anyhow::bail!(
                "this project is large: start a chat on {place} first to send it there"
            ),
        }
    }

    pub(super) fn top_project(&self, project: &str) -> anyhow::Result<Project> {
        self.engine
            .store
            .get_project(&ProjectId(project.to_string()))?
            .filter(|p| p.parent.is_none())
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))
    }

    /// `agents {all}`: this runtime's agents, then those it placed on other computers. A
    /// computer that does not answer shows its agents as last remembered.
    pub(crate) async fn all_agents_placed(self: &Arc<Self>) -> anyhow::Result<Value> {
        // The agents of computers that joined this runtime (ADR 0139) and those placed on each
        // computer, as remembered once each had a moment to say what changed.
        self.refresh_places().await;
        let mut rows = self.all_agents()?;
        let list = rows.as_array_mut().expect("a list");
        let mirrors = ark_interact::held::mirrors(&self.engine);
        for placed in self.placed_all() {
            let work = self.remembered_work(&placed);
            let Some(project) = self
                .engine
                .store
                .get_project(&ProjectId(placed.project.clone()))
                .ok()
                .flatten()
            else {
                continue;
            };
            let agent = &placed.record;
            if agent.state == AgentState::Terminated {
                continue;
            }
            let runtime = self.links.runtime_id(&placed.place).unwrap_or_default();
            let chat = self.held_chat(&placed.session);
            let home = self.project_home(&project, &placed.place, &mirrors);
            list.push(json!({
                "project": project.id,
                "project_name": home["name"],
                // The project it belongs to, wherever it runs (ADR 0161).
                "home": home,
                "name": agent.name,
                "title": agent.spec.title,
                "look": agent.spec.look,
                "role": agent.spec.role,
                "state": agent.state,
                "asking": work.as_ref().is_some_and(|w| w.0),
                "running": agent.running,
                "updated_ms": agent.updated_ms,
                "preview": placed.preview,
                "program": agent.on_program(),
                "model": agent.spec.model,
                "description": agent.spec.description,
                "folder": placed.folder,
                "own_folder": placed.own_folder,
                // Its chats at work, as its computer says: none when it was not asked or did not
                // answer, so the sidebar shows no more than "Working".
                "live": work.map(|w| w.1),
                "place": placed.place,
                // Its computer answers: an agent of one that does not is shown dimmed.
                "online": self.links.state(&placed.place) == Some(State::Ok),
                "mirror": placed.mirror,
                "session": placed.session,
                "location": chat.map(|c| ResourceLocation {
                    runtime: if c.runtime.is_empty() { runtime } else { c.runtime },
                    project: c.remote_project,
                    session: c.session,
                }),
            }));
        }
        list.sort_by_key(|row| std::cmp::Reverse(row["updated_ms"].as_u64().unwrap_or(0)));
        Ok(rows)
    }

    /// Read every computer again, all at once. One already remembered is waited for only a
    /// moment; one never read, within one bound for everything asked of it. What a computer
    /// said is reused for a moment, so that the sidebar, Schedules and Search asking together
    /// cost it one round, and there is one read of a computer in flight.
    pub(super) async fn refresh_places(self: &Arc<Self>) {
        let reads = {
            // A listing that comes now finds the reads this one starts.
            let _planning = self.planning.lock().await;
            let targets = self.adoption_targets().await;
            let placed = self.placed_all();
            let mut places: std::collections::BTreeSet<String> = targets
                .iter()
                .map(|(p, _)| p.clone())
                .chain(placed.iter().map(|p| p.place.clone()))
                .collect();
            places.extend(
                self.reading
                    .lock()
                    .unwrap()
                    .keys()
                    .filter_map(|k| k.strip_prefix("agents:").map(str::to_string)),
            );
            let mut reads = Vec::new();
            for place in places {
                let runtime = targets
                    .iter()
                    .find(|(p, _)| *p == place)
                    .map(|(_, r)| r.clone());
                let due = runtime.is_some()
                    || (self.links.state(&place) == Some(State::Ok)
                        && placed
                            .iter()
                            .any(|p| p.place == place && !self.read_lately(p)));
                let known = self.read_places.lock().unwrap().contains(&place)
                    || placed.iter().any(|p| p.place == place);
                let key = format!("agents:{place}");
                let done = if due {
                    let host = self.clone();
                    Some(self.read_behind(&key, async move {
                        Ok(host.refresh_place(&place, runtime.as_deref()).await)
                    }))
                } else {
                    self.reading
                        .lock()
                        .unwrap()
                        .get(&key)
                        .map(|r| r.done.clone())
                };
                if let Some(done) = done {
                    reads.push((key, done, if known { GRACE } else { READ }));
                }
            }
            reads
        };
        futures::future::join_all(reads.into_iter().map(|(key, done, limit)| async move {
            self.refreshed_within(&key, done, limit).await
        }))
        .await;
    }

    /// Read one computer and keep what it said. Whether that changed what a listing shows.
    async fn refresh_place(&self, place: &str, runtime: Option<&str>) -> bool {
        let before = self.place_shows(place);
        let deadline = tokio::time::Instant::now() + READ;
        if let Some(runtime) = runtime {
            self.adopt_from(place, runtime, deadline).await;
        }
        self.placed_reads_of(place, deadline).await;
        self.read_places.lock().unwrap().insert(place.to_string());
        before != self.place_shows(place)
    }

    /// What a listing shows of one computer.
    fn place_shows(&self, place: &str) -> Value {
        let mut agents: Vec<(Placed, Option<Work>)> = self
            .placed_all()
            .into_iter()
            .filter(|p| p.place == place)
            .map(|p| {
                let work = self.remembered_work(&p);
                (p, work)
            })
            .collect();
        agents.sort_by_key(|(p, _)| Placed::key(&p.project, &p.record.name));
        json!({ "agents": agents, "projects": ark_interact::held::mirrors(&self.engine) })
    }

    /// A placed agent's work as last heard: nothing at work when it does not run.
    fn remembered_work(&self, p: &Placed) -> Option<Work> {
        let idle = || p.record.running.is_empty().then(|| (false, Vec::new()));
        if self.links.state(&p.place) != Some(State::Ok) {
            return idle();
        }
        let key = Placed::key(&p.project, &p.record.name);
        match self.placed_reads.lock().unwrap().get(&key) {
            Some((_, work)) => work.clone(),
            None => idle(),
        }
    }

    fn read_lately(&self, p: &Placed) -> bool {
        let key = Placed::key(&p.project, &p.record.name);
        self.placed_reads
            .lock()
            .unwrap()
            .get(&key)
            .is_some_and(|(at, _)| at.elapsed() < SHARED)
    }

    /// Ask one computer about the agents placed on it that were not read a moment ago.
    async fn placed_reads_of(&self, place: &str, deadline: tokio::time::Instant) {
        let mut asked: std::collections::BTreeMap<String, Vec<Placed>> = Default::default();
        for p in self.placed_all() {
            if p.place == place && !self.read_lately(&p) {
                asked.entry(p.session.clone()).or_default().push(p);
            }
        }
        let read = futures::future::join_all(
            asked
                .into_values()
                .map(|group| self.placed_read(group, deadline)),
        )
        .await;
        for (placed, work, online) in read.into_iter().flatten() {
            if online {
                self.placed_reads.lock().unwrap().insert(
                    Placed::key(&placed.project, &placed.record.name),
                    (std::time::Instant::now(), work),
                );
            }
        }
    }

    /// The agents of one chat's replica on one computer, read together: its agent list once,
    /// then each agent's folder and work, all before the computer's deadline. `online` is
    /// whether the computer was asked.
    async fn placed_read(
        &self,
        group: Vec<Placed>,
        deadline: tokio::time::Instant,
    ) -> Vec<(Placed, Option<Work>, bool)> {
        let idle = |p: &Placed| (p.record.running.is_empty()).then(|| (false, Vec::new()));
        let chat = group.first().and_then(|p| self.held_chat(&p.session));
        let Some(chat) = chat.filter(|c| self.links.state(&c.place) == Some(State::Ok)) else {
            return group
                .into_iter()
                .map(|p| {
                    let work = idle(&p);
                    (p, work, false)
                })
                .collect();
        };
        let agents = if group.iter().all(|p| p.mirror) {
            None
        } else {
            match tokio::time::timeout_at(deadline, self.place_agents(&chat)).await {
                Ok(Ok(agents)) => Some(agents),
                _ => None,
            }
        };
        let agents = &agents;
        let chat = &chat;
        futures::future::join_all(group.into_iter().map(|p| async move {
            // A mirror was just read from its computer.
            let p = if p.mirror {
                p
            } else {
                self.placed_fresh(p, chat, agents.as_deref(), deadline)
                    .await?
            };
            let work = match idle(&p) {
                Some(work) => Some(work),
                None => self.place_work(chat, &p.record.name, deadline).await,
            };
            Some((p, work, true))
        }))
        .await
        .into_iter()
        .flatten()
        .collect()
    }

    /// `placed` as its computer says it is now; as remembered when it does not answer. `None`
    /// when the agent is no longer placed here (ended or moved back while this ran).
    async fn placed_fresh(
        &self,
        placed: Placed,
        chat: &HeldChat,
        agents: Option<&[AgentRecord]>,
        deadline: tokio::time::Instant,
    ) -> Option<Placed> {
        let name = placed.record.name.clone();
        let record = agents.and_then(|agents| agents.iter().find(|a| a.name == name).cloned());
        let folder = match tokio::time::timeout_at(deadline, self.place_folder(chat, &name, None))
            .await
        {
            Ok(Ok(folder)) => Some(folder),
            Ok(Err(error)) => {
                tracing::warn!(%error, place = %placed.place, "could not read a placed agent's folder");
                None
            }
            Err(_) => {
                tracing::warn!(place = %placed.place, "a placed agent's folder was not answered in time");
                None
            }
        };
        if record.is_none() && folder.is_none() {
            return Some(placed);
        }
        match remember_in(&self.engine.store, &placed, record, folder) {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(%error, place = %placed.place, "could not keep a refreshed placed agent");
                Some(placed)
            }
        }
    }

    /// Keep what a computer said about `seen` (its record, its folder), on the record as it is
    /// now: an agent ended or moved while the computer answered is not brought back. The
    /// stored record, or `None` when it is gone.
    fn placed_remember(
        &self,
        seen: &Placed,
        record: Option<AgentRecord>,
        folder: Option<(String, bool)>,
    ) -> anyhow::Result<Option<Placed>> {
        self.placed_reads_drop(&Placed::key(&seen.project, &seen.record.name));
        remember_in(&self.engine.store, seen, record, folder)
    }

    /// `agent_move {agent, project, place}`: `place` is a link's name, or null for this
    /// computer. Asking for where the agent already is changes nothing.
    pub(super) async fn agent_move(self: &Arc<Self>, params: &Value) -> anyhow::Result<Value> {
        let agent = params["agent"].as_str().unwrap_or("").to_string();
        let project = self.top_project(params["project"].as_str().unwrap_or(""))?;
        let to = params["place"].as_str().filter(|p| !p.is_empty());
        let from = self.placed_get(project.id.as_str(), &agent);
        if let Some(at) = from.as_ref().filter(|p| p.mirror) {
            anyhow::ensure!(
                to == Some(at.place.as_str()),
                "`{agent}` lives on {}: move it there",
                at.place
            );
            return Ok(json!({ "agent": agent, "place": to, "session": at.session }));
        }
        let mut session = None;
        match (from, to) {
            (Some(at), Some(to)) if at.place == to => {
                self.settle_away(&project, &agent).await?;
                session = Some(at.session);
            }
            (Some(at), Some(to)) => {
                self.bring_back(&project, at).await?;
                session = Some(self.send_away(&project, &agent, to).await?);
            }
            (Some(at), None) => self.bring_back(&project, at).await?,
            (None, Some(to)) => session = Some(self.send_away(&project, &agent, to).await?),
            (None, None) => {}
        }
        Ok(json!({ "agent": agent, "place": to, "session": session }))
    }

    async fn local_agent(&self, project: &Project, agent: &str) -> anyhow::Result<AgentRecord> {
        self.siblings
            .project_orchestrator(&project.id)?
            .agents()
            .into_iter()
            .find(|a| a.name == agent)
            .ok_or_else(|| anyhow::anyhow!("no agent `{agent}` in `{}`", project.id))
    }

    /// End the agent here once a computer holds it (also finishes a move that stopped there).
    async fn settle_away(&self, project: &Project, agent: &str) -> anyhow::Result<()> {
        let o = self.siblings.project_orchestrator(&project.id)?;
        if self.local_agent(project, agent).await?.state != AgentState::Terminated {
            self.control_on(
                &o,
                Control::Terminate {
                    agent: agent.to_string(),
                },
            )
            .await?;
        }
        Ok(())
    }

    async fn send_away(
        self: &Arc<Self>,
        project: &Project,
        agent: &str,
        place: &str,
    ) -> anyhow::Result<String> {
        let local = self.local_agent(project, agent).await?;
        anyhow::ensure!(
            local.state != AgentState::Terminated,
            "no agent `{agent}` in `{}`",
            project.id
        );
        let chat = self.place_anchor(place, project).await?;
        let mut there = self.place_agents(&chat).await?;
        if !there
            .iter()
            .any(|a| a.name == agent && a.state != AgentState::Terminated)
        {
            let mut spec = local.spec.clone();
            if !self.place_offers(&chat, spec.model.as_deref()).await {
                spec.model = None;
            }
            let spawned = self
                .place_op(
                    &chat,
                    ResourceOperationKind::SpawnAgent,
                    json!({ "spec": spec }),
                )
                .await?;
            there = vec![serde_json::from_value(spawned)?];
        }
        let record = there
            .into_iter()
            .find(|a| a.name == agent)
            .ok_or_else(|| anyhow::anyhow!("{place} did not start `{agent}`"))?;
        let folder = match self.place_folder(&chat, agent, None).await {
            Ok(folder) => Some(folder),
            Err(error) => {
                tracing::warn!(%error, %place, "could not read a moved agent's folder");
                None
            }
        };
        self.placed_keep(&Placed {
            project: project.id.as_str().to_string(),
            place: place.to_string(),
            session: chat.session.clone(),
            record,
            own_folder: folder.as_ref().is_some_and(|f| f.1),
            folder: folder.map(|f| f.0),
            mirror: false,
            preview: String::new(),
        })?;
        self.settle_away(project, agent).await?;
        Ok(chat.session)
    }

    async fn bring_back(&self, project: &Project, placed: Placed) -> anyhow::Result<()> {
        let agent = placed.record.name.clone();
        let chat = self
            .held_chat(&placed.session)
            .ok_or_else(|| anyhow::anyhow!("{} no longer holds `{agent}`", placed.place))?;
        let there = self
            .place_agents(&chat)
            .await?
            .into_iter()
            .find(|a| a.name == agent && a.state != AgentState::Terminated);
        let spec = there
            .as_ref()
            .map_or(placed.record.spec.clone(), |a| a.spec.clone());
        let o = self.siblings.project_orchestrator(&project.id)?;
        let here = self.local_agent(project, &agent).await;
        if here.map_or(true, |a| a.state == AgentState::Terminated) {
            self.control_on(&o, Control::Spawn(Box::new(spec))).await?;
        }
        if there.is_some() {
            self.place_op(
                &chat,
                ResourceOperationKind::TerminateAgent,
                json!({ "agent": agent }),
            )
            .await?;
        }
        self.placed_forget(project.id.as_str(), &agent)?;
        Ok(())
    }

    /// Delete an agent that runs on another computer: it ends there and is forgotten here.
    pub(super) async fn placed_end(&self, project: &str, agent: &str) -> anyhow::Result<bool> {
        let Some(placed) = self.placed_get(project, agent) else {
            return Ok(false);
        };
        let chat = self
            .held_chat(&placed.session)
            .ok_or_else(|| anyhow::anyhow!("{} no longer holds `{agent}`", placed.place))?;
        let ended = self.place_op(
            &chat,
            ResourceOperationKind::TerminateAgent,
            json!({ "agent": agent }),
        );
        tokio::time::timeout(CHANGE, ended)
            .await
            .map_err(|_| anyhow::anyhow!("{} did not answer in time", placed.place))??;
        ended_keep(&self.engine.store, &placed)?;
        self.placed_forget(project, agent)?;
        Ok(true)
    }

    /// Undo of a delete for an agent that ran on another computer: it starts there again as it
    /// was and is placed here as before. `false` when no such agent was deleted. An agent of
    /// that name already running there (a first Undo that stopped half way) is taken as it is,
    /// and one started here is ended again when it cannot be placed: never two.
    pub(super) async fn placed_restore(&self, project: &str, agent: &str) -> anyhow::Result<bool> {
        if self.placed_get(project, agent).is_some() {
            return Ok(true);
        }
        let Some(ended) = ended_read(&self.engine.store, project, agent) else {
            return Ok(false);
        };
        let chat = self
            .held_chat(&ended.session)
            .ok_or_else(|| anyhow::anyhow!("{} no longer holds `{agent}`", ended.place))?;
        let running = match tokio::time::timeout(READ, self.place_agents(&chat)).await {
            Ok(there) => there?
                .into_iter()
                .find(|a| a.name == agent && a.state != AgentState::Terminated),
            Err(_) => anyhow::bail!("{} did not answer in time", ended.place),
        };
        let started = running.is_none();
        let record = match running {
            Some(record) => record,
            None => {
                let spawned = self
                    .place_op(
                        &chat,
                        ResourceOperationKind::SpawnAgent,
                        json!({ "spec": ended.record.spec }),
                    )
                    .await?;
                match serde_json::from_value(spawned) {
                    Ok(record) => record,
                    Err(error) => {
                        self.unstart(&chat, agent).await;
                        return Err(error.into());
                    }
                }
            }
        };
        let kept = self.placed_keep(&Placed { record, ..ended });
        if let Err(error) = kept {
            if started {
                self.unstart(&chat, agent).await;
            }
            return Err(error);
        }
        ended_delete(&self.engine.store, project, agent)?;
        Ok(true)
    }

    /// End an agent just started on a computer for an Undo that could not finish.
    async fn unstart(&self, chat: &HeldChat, agent: &str) {
        let ended = self
            .place_op(
                chat,
                ResourceOperationKind::TerminateAgent,
                json!({ "agent": agent }),
            )
            .await;
        if let Err(error) = ended {
            tracing::warn!(%error, place = %chat.place, "could not end an agent an Undo started");
        }
    }

    /// What an agent on another computer is doing now, from the chats it lists: whether one
    /// asks the person, and the chats at work or waiting, waiting first. `None` when its
    /// computer did not answer in time.
    async fn place_work(
        &self,
        chat: &HeldChat,
        agent: &str,
        deadline: tokio::time::Instant,
    ) -> Option<Work> {
        let asked = self.place_op(
            chat,
            ResourceOperationKind::AgentConversations,
            json!({ "agent": agent }),
        );
        let rows = tokio::time::timeout_at(deadline, asked).await.ok()?.ok()?;
        let mut live: Vec<Value> = rows
            .as_array()?
            .iter()
            .filter(|t| t["asking"] == true || !t["running"].is_null())
            .map(|t| {
                json!({
                    "id": t["id"],
                    "title": t["title"],
                    "asking": t["asking"] == true,
                    "default": t["default"] == true,
                })
            })
            .collect();
        live.sort_by_key(|t| t["asking"] != true);
        Some((live.iter().any(|t| t["asking"] == true), live))
    }

    /// The chat held on `place` for the agents `project` placed there.
    fn place_chat_of(&self, project: &str, place: &str) -> anyhow::Result<(HeldChat, Vec<String>)> {
        let here: Vec<Placed> = self
            .placed_all()
            .into_iter()
            .filter(|p| {
                p.project == project && p.place == place && p.record.state != AgentState::Terminated
            })
            .collect();
        let first = here
            .first()
            .ok_or_else(|| anyhow::anyhow!("no agent of this folder runs on {place}"))?;
        let chat = self
            .held_chat(&first.session)
            .ok_or_else(|| anyhow::anyhow!("{place} no longer holds this folder"))?;
        Ok((chat, here.iter().map(|p| p.record.name.clone()).collect()))
    }

    /// The boards of a project's copy on `place`, as last changed there: all of them when the
    /// project is that computer's own, else only what its placed agents own.
    /// `op` and `input` are `folder_board`'s; the board is changed there.
    pub(super) async fn placed_board(
        &self,
        project: &str,
        place: &str,
        op: &str,
        input: Value,
    ) -> anyhow::Result<Value> {
        use ResourceOperationKind as O;
        let (chat, names) = self.place_chat_of(project, place)?;
        let change = match op {
            "list" => None,
            "add" => Some(O::BoardAdd),
            "change" => Some(O::BoardChange),
            "give" => Some(O::BoardGive),
            "remove" => Some(O::BoardRemove),
            "board_add" => Some(O::BoardNew),
            "board_change" => Some(O::BoardRename),
            "board_remove" => Some(O::BoardDelete),
            other => anyhow::bail!("there is no board operation `{other}`"),
        };
        if let Some(kind) = change {
            self.placed_work_is_ours(project, place, &chat, &names, kind, &input)
                .await?;
            return match tokio::time::timeout(CHANGE, self.place_op(&chat, kind, input)).await {
                Ok(answer) => answer,
                Err(_) => anyhow::bail!("{place} did not answer in time"),
            };
        }
        self.placed_board_view(project, place, &chat, &names).await
    }

    /// The sections of a project's copy on `place`, read and changed there. A write that got no
    /// answer can be sent again: its key makes it one.
    pub(super) async fn placed_sections(
        &self,
        project: &str,
        place: &str,
        op: &str,
        input: Value,
    ) -> anyhow::Result<Value> {
        let (chat, _) = self.place_chat_of(project, place)?;
        let asked = json!({ "op": op, "input": input });
        let limit = if op == "list" { READ } else { CHANGE };
        let answer = self.place_op(&chat, ResourceOperationKind::Sections, asked);
        match tokio::time::timeout(limit, answer).await {
            Ok(answer) => answer,
            Err(_) => anyhow::bail!("{place} did not answer in time"),
        }
    }

    /// The documents of a project's copy on `place`.
    pub(super) async fn placed_documents(
        &self,
        project: &str,
        place: &str,
        search: &str,
    ) -> anyhow::Result<Value> {
        let (chat, _) = self.place_chat_of(project, place)?;
        let asked = json!({ "search": search });
        let answer = self.place_op(&chat, ResourceOperationKind::Documents, asked);
        match tokio::time::timeout(READ, answer).await {
            Ok(answer) => answer,
            Err(_) => anyhow::bail!("{place} did not answer in time"),
        }
    }

    /// Refuses a change of an item, a board or an owner the person does not see here.
    async fn placed_work_is_ours(
        &self,
        project: &str,
        place: &str,
        chat: &HeldChat,
        names: &[String],
        kind: ResourceOperationKind,
        input: &Value,
    ) -> anyhow::Result<()> {
        if ark_interact::held::is_mirror(&self.engine, project) {
            return Ok(());
        }
        let owner = input["owner"]
            .as_str()
            .or(input["change"]["owner"].as_str());
        if let Some(owner) = owner.filter(|o| *o != ark_interact::ark_orchestrate::board::PERSON) {
            anyhow::ensure!(
                names.iter().any(|n| n == owner),
                "{owner} does not work on {place}"
            );
        }
        let (item, board) = (&input["item"], &input["board"]);
        if item.is_null() && board.is_null() {
            return Ok(());
        }
        let asked = self.place_op(chat, ResourceOperationKind::Board, json!({}));
        let Ok(view) = tokio::time::timeout(READ, asked).await else {
            anyhow::bail!("{place} did not answer in time");
        };
        let view = view?;
        let items = view["items"].as_array().map_or(&[][..], Vec::as_slice);
        let ours = |i: &Value| names.iter().any(|n| i["owner"] == n.as_str());
        let item_ok = item.is_null() || items.iter().any(|i| i["id"] == *item && ours(i));
        // A new board has no items yet: it is refused only for holding others'.
        let mut on_board = items.iter().filter(|i| i["board"] == *board).peekable();
        let board_ok = board.is_null() || on_board.peek().is_none() || on_board.clone().any(ours);
        anyhow::ensure!(item_ok && board_ok, "that is no longer on {place}");
        // Removing a board removes its items.
        anyhow::ensure!(
            kind != ResourceOperationKind::BoardDelete || on_board.all(ours),
            "Other agents have tasks there too"
        );
        Ok(())
    }

    async fn placed_board_view(
        &self,
        project: &str,
        place: &str,
        chat: &HeldChat,
        names: &[String],
    ) -> anyhow::Result<Value> {
        let asked = self.place_op(chat, ResourceOperationKind::Board, json!({}));
        let Ok(view) = tokio::time::timeout(READ, asked).await else {
            anyhow::bail!("{place} did not answer in time");
        };
        let mut view = view?;
        if !ark_interact::held::is_mirror(&self.engine, project) {
            if let Some(items) = view["items"].as_array_mut() {
                items.retain(|item| names.iter().any(|n| item["owner"] == n.as_str()));
            }
            let used: Vec<Value> = view["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| item["board"].clone())
                .collect();
            if let Some(boards) = view["boards"].as_array_mut() {
                boards.retain(|board| used.contains(&board["id"]));
            }
        }
        Ok(view)
    }

    /// `folder_schedule` for the agents of a folder that run on `place`: read and changed
    /// through the chat held there. The schedules are that computer's; only the folder's
    /// agents placed there are listed.
    pub(super) async fn placed_schedule(
        &self,
        project: &str,
        place: &str,
        op: &str,
        input: &Value,
    ) -> anyhow::Result<Value> {
        let (chat, names) = self.place_chat_of(project, place)?;
        let kind = match op {
            "list" | "calendar" => ResourceOperationKind::Schedules,
            "pause" => ResourceOperationKind::SchedulePause,
            "resume" => ResourceOperationKind::ScheduleResume,
            "run" => ResourceOperationKind::ScheduleRun,
            "delete" => ResourceOperationKind::Unschedule,
            "set" => ResourceOperationKind::ScheduleSet,
            other => anyhow::bail!("there is no schedule operation `{other}`"),
        };
        let asked = async {
            // The computer's schedules of the whole folder: only those of the agents placed
            // there are shown, and only those are acted on.
            let rows = self
                .place_op(&chat, ResourceOperationKind::Schedules, json!({}))
                .await?;
            let mine = rows
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| names.iter().any(|n| s["agent"] == n.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            if op == "calendar" {
                let mut calendar = self
                    .place_op(&chat, kind, json!({ "calendar": input }))
                    .await?;
                // A computer older than `agent` in an event names only the schedule it is of.
                if let Some(events) = calendar["events"].as_array_mut() {
                    events.retain(|e| {
                        names.iter().any(|n| e["agent"] == n.as_str())
                            || mine.iter().any(|s| s["id"] == e["source_record"])
                    });
                }
                return Ok(calendar);
            }
            if op == "list" {
                return Ok(Value::Array(
                    mine.into_iter()
                        .map(|mut s| {
                            s["place"] = json!(place);
                            s
                        })
                        .collect(),
                ));
            }
            let id = &input["schedule"];
            if op == "set" && id.as_str().unwrap_or_default().is_empty() {
                anyhow::ensure!(
                    names.iter().any(|n| input["agent"] == n.as_str()),
                    "that agent does not run on {place}"
                );
                return self.place_op(&chat, kind, input.clone()).await;
            }
            anyhow::ensure!(
                !id.is_null() && mine.iter().any(|s| s["id"] == *id),
                "that schedule is not one of the agents on {place}"
            );
            let input = if op == "set" {
                input.clone()
            } else {
                json!({ "schedule": id })
            };
            self.place_op(&chat, kind, input).await
        };
        let limit = if matches!(op, "list" | "calendar") {
            READ
        } else {
            CHANGE
        };
        match tokio::time::timeout(limit, asked).await {
            Ok(answer) => answer,
            Err(_) => anyhow::bail!("{place} did not answer in time"),
        }
    }
}

/// Every write to and delete of a placed record holds this, so that a refresh's read, check
/// and write cannot interleave with an agent being ended.
static PLACED_WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The lock guards no data, so a panic while it was held leaves nothing half written to recover.
pub(super) fn placed_lock() -> std::sync::MutexGuard<'static, ()> {
    PLACED_WRITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn placed_read(store: &ark_store::Store, project: &str, agent: &str) -> Option<Placed> {
    store
        .get_record(PLACED, &Placed::key(project, agent))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
}

/// Callers hold [`placed_lock`].
pub(super) fn placed_write(store: &ark_store::Store, placed: &Placed) -> anyhow::Result<()> {
    store.put_record(
        PLACED,
        &Placed::key(&placed.project, &placed.record.name),
        &placed.project,
        &serde_json::to_value(placed)?,
    )?;
    Ok(())
}

/// A deleted placed agent as kept for Undo.
#[derive(serde::Serialize, serde::Deserialize)]
struct Ended {
    ended_ms: u64,
    #[serde(flatten)]
    placed: Placed,
}

fn now_ms() -> u64 {
    u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

/// Keep `placed` for Undo and drop the records that are past their time.
fn ended_keep(store: &ark_store::Store, placed: &Placed) -> anyhow::Result<()> {
    store.put_record(
        ENDED,
        &Placed::key(&placed.project, &placed.record.name),
        &placed.project,
        &serde_json::to_value(Ended {
            ended_ms: now_ms(),
            placed: placed.clone(),
        })?,
    )?;
    for old in store.list_records(ENDED, None).unwrap_or_default() {
        if let Ok(old) = serde_json::from_value::<Ended>(old) {
            if ended_expired(&old) {
                ended_delete(store, &old.placed.project, &old.placed.record.name)?;
            }
        }
    }
    Ok(())
}

fn ended_expired(ended: &Ended) -> bool {
    now_ms().saturating_sub(ended.ended_ms) > ENDED_KEPT_MS
}

/// The kept record of a deleted placed agent; one past its time is removed and not returned.
fn ended_read(store: &ark_store::Store, project: &str, agent: &str) -> Option<Placed> {
    let ended: Ended = store
        .get_record(ENDED, &Placed::key(project, agent))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())?;
    if ended_expired(&ended) {
        let _ = ended_delete(store, project, agent);
        return None;
    }
    Some(ended.placed)
}

fn ended_delete(store: &ark_store::Store, project: &str, agent: &str) -> anyhow::Result<()> {
    store.delete_record(ENDED, &Placed::key(project, agent))?;
    Ok(())
}

pub(super) fn placed_delete(
    store: &ark_store::Store,
    project: &str,
    agent: &str,
) -> anyhow::Result<()> {
    let _held = placed_lock();
    store.delete_record(PLACED_CHATS, &Placed::key(project, agent))?;
    store.delete_record(PLACED, &Placed::key(project, agent))?;
    Ok(())
}

fn remember_in(
    store: &ark_store::Store,
    seen: &Placed,
    record: Option<AgentRecord>,
    folder: Option<(String, bool)>,
) -> anyhow::Result<Option<Placed>> {
    let _held = placed_lock();
    let now = placed_read(store, &seen.project, &seen.record.name);
    let Some(next) = refreshed(now, seen, record, folder) else {
        return Ok(None);
    };
    placed_write(store, &next)?;
    Ok(Some(next))
}

/// `now` (the record as it is stored) with what the computer said, or `None` when the agent
/// is no longer placed where `seen` says: ended, moved back or moved elsewhere meanwhile.
fn refreshed(
    now: Option<Placed>,
    seen: &Placed,
    record: Option<AgentRecord>,
    folder: Option<(String, bool)>,
) -> Option<Placed> {
    let mut next = now.filter(|n| n.place == seen.place && n.session == seen.session)?;
    if let Some(record) = record {
        next.record = record;
    }
    if let Some((path, own)) = folder {
        next.folder = Some(path);
        next.own_folder = own;
    }
    Some(next)
}

/// A computer on an older version does not know an operation, or does not take it from another
/// computer: say the one thing that helps.
fn older(place: &str, error: anyhow::Error) -> anyhow::Error {
    let words = error.to_string();
    // The last: a field with several files, which it reads as one path (ADR 0174).
    if words.contains("unknown variant")
        || words.contains("invalid type: sequence, expected a string")
        || words.starts_with("That operation is not open to")
    {
        anyhow::anyhow!("Update ARK on {place} to do this from here")
    } else {
        error
    }
}

/// Whether `list`, a computer's answer to `chat_models` (for `provider:model`) or
/// `chat_worker_offers` (for `agent:` programs), offers `spec`. A model's effort (`@medium`)
/// is not part of the name.
fn spec_offered(spec: &str, list: &Value) -> bool {
    let Some(rows) = list.as_array() else {
        return true;
    };
    if spec.starts_with("agent:") {
        return rows.iter().any(|offer| {
            serde_json::from_value::<WorkerState>(offer["state"].clone())
                .is_ok_and(|state| state == WorkerState::Ready)
                && (offer["spec"] == spec
                    || offer["models"]
                        .as_array()
                        .is_some_and(|m| m.iter().any(|m| m["spec"] == spec)))
        });
    }
    let spec = spec.split('@').next().unwrap_or(spec);
    let (provider, model) = spec.split_once(':').unwrap_or((spec, ""));
    rows.iter().any(|backend| {
        backend["provider"] == provider
            && backend["ready"] == true
            && (model.is_empty()
                || backend["models"].as_array().is_some_and(|models| {
                    models
                        .iter()
                        .filter_map(|m| m.as_str())
                        .any(|m| m == model || m.strip_suffix(":latest") == Some(model))
                }))
    })
}

#[cfg(test)]
mod tests {
    use super::{older, refreshed, spec_offered, Placed};
    use ark_interact::ark_orchestrate::{AgentRecord, AgentSpec, AgentState};
    use serde_json::json;

    fn placed(place: &str, session: &str) -> Placed {
        let record: AgentRecord = serde_json::from_value(json!({
            "name": "scout", "project": "p", "scope": "p", "created_ms": 0, "spec": AgentSpec::new("scout"),
            "state": AgentState::Idle,
        }))
        .unwrap();
        Placed {
            project: "p".into(),
            place: place.into(),
            session: session.into(),
            record,
            folder: None,
            own_folder: false,
            mirror: false,
            preview: String::new(),
        }
    }

    #[test]
    fn a_refresh_never_brings_back_an_agent_that_left_meanwhile() {
        let seen = placed("vps", "s1");
        assert!(refreshed(None, &seen, None, Some(("/a".into(), true))).is_none());
        assert!(refreshed(Some(placed("vps", "s2")), &seen, None, None).is_none());
        assert!(refreshed(Some(placed("mac", "s1")), &seen, None, None).is_none());
        let kept = refreshed(
            Some(placed("vps", "s1")),
            &seen,
            None,
            Some(("/a".into(), true)),
        )
        .unwrap();
        assert_eq!(kept.folder.as_deref(), Some("/a"));
        assert!(kept.own_folder);
    }

    #[test]
    fn an_old_computer_is_told_to_update_for_several_files() {
        // What an ARK whose file field held one path says of a row with two.
        #[derive(Debug, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Before {
            #[allow(dead_code)]
            File(String),
        }
        let list = json!({ "file": ["a.jpg", "b.jpg"] });
        let real = serde_json::from_value::<Before>(list).unwrap_err();
        assert_eq!(
            older("vps", anyhow::Error::new(real)).to_string(),
            "Update ARK on vps to do this from here"
        );
    }

    #[test]
    fn an_old_computer_is_told_to_update_for_folders() {
        // What a computer without the operation says: its own decoding of the operation.
        let real = serde_json::from_value::<crate::resource::ResourceOperation>(
            json!({ "kind": "agent_folder_from_the_future", "input": {} }),
        )
        .unwrap_err();
        let old = anyhow::Error::new(real);
        assert!(old.to_string().contains("unknown variant"), "{old}");
        assert_eq!(
            older("vps", old).to_string(),
            "Update ARK on vps to do this from here"
        );
        let other = anyhow::anyhow!("vps is not answering");
        assert_eq!(older("vps", other).to_string(), "vps is not answering");
        // A version that kept the operation closed, and a chat a current one does not open.
        let closed =
            anyhow::anyhow!("That operation is not open to the runtime this computer joined");
        assert_eq!(
            older("vps", closed).to_string(),
            "Update ARK on vps to do this from here"
        );
        let chat = "That resource is not open to the runtime this computer joined";
        assert_eq!(older("vps", anyhow::anyhow!(chat)).to_string(), chat);
    }

    #[test]
    fn a_refresh_after_an_end_stores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = ark_store::Store::open(dir.path()).unwrap();
        let seen = placed("vps", "s1");
        super::placed_write(&store, &seen).unwrap();
        let kept = super::remember_in(&store, &seen, None, Some(("/a".into(), true)))
            .unwrap()
            .expect("still placed");
        assert_eq!(kept.folder.as_deref(), Some("/a"));

        super::placed_delete(&store, "p", "scout").unwrap();
        let gone = super::remember_in(&store, &seen, None, Some(("/b".into(), true))).unwrap();
        assert!(gone.is_none());
        assert!(
            super::placed_read(&store, "p", "scout").is_none(),
            "not re-inserted"
        );
    }

    #[test]
    fn a_worker_is_offered_only_when_its_state_is_ready() {
        let offers = json!([
            {"spec":"agent:codex","state":"ready","models":[]},
            {"spec":"agent:claude","state":"signed_out","models":[]},
            {"spec":"agent:gemini","state":"ready","models":[{"spec":"agent:gemini:pro"}]},
        ]);
        assert!(spec_offered("agent:codex", &offers));
        assert!(!spec_offered("agent:claude", &offers));
        assert!(spec_offered("agent:gemini:pro", &offers));
    }

    #[test]
    fn a_model_is_offered_only_when_its_backend_is_ready_and_lists_it() {
        let models = json!([
            {"provider":"codex","ready":true,"models":["gpt-6-luna"]},
            {"provider":"ollama","ready":true,"models":["qwen3:4b-instruct:latest"]},
            {"provider":"claude","ready":false,"models":["sonnet"]},
        ]);
        assert!(spec_offered("codex:gpt-6-luna@medium", &models));
        assert!(spec_offered("codex", &models));
        assert!(spec_offered("ollama:qwen3:4b-instruct", &models));
        assert!(!spec_offered("codex:gpt-9", &models));
        assert!(!spec_offered("claude:sonnet", &models));
        assert!(!spec_offered("openai:gpt-5", &models));
        assert!(spec_offered("codex:anything", &json!({"not": "a list"})));
    }

    #[test]
    fn a_program_is_offered_when_ready() {
        let offers = json!([
            {"spec":"agent:test","state":"ready","models":[{"spec":"agent:test:big"}]},
            {"spec":"agent:other","state":"missing","models":[]},
        ]);
        assert!(spec_offered("agent:test", &offers));
        assert!(spec_offered("agent:test:big", &offers));
        assert!(!spec_offered("agent:other", &offers));
    }
}
