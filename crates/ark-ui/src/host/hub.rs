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
use ark_interact::held::{HeldChat, MirrorProject};
use ark_interact::links::State;
use ark_protocol::AgentLink;

/// The chat of a project here that anchors the runtime this one joined: by project id.
const HUB_ANCHOR: &str = "hub_anchor";
/// The anchor already made for `project`, if it still stands.
pub(super) fn anchor_of(engine: &Engine, project: &ProjectId) -> anyhow::Result<Option<String>> {
    let record = engine.store.get_record(HUB_ANCHOR, project.as_str())?;
    let Some(session) = record.as_ref().and_then(|v| v["session"].as_str()) else {
        return Ok(None);
    };
    let stands = unsaid_project(session) == Some(project.as_str())
        || engine.store.get_session(session)?.is_some();
    Ok(stands.then(|| session.to_string()))
}
/// The longest folder path kept from a computer.
const PATH: usize = 1024;

/// A folder path a computer gave, or none when it is not one clean line: a path changed to be
/// shown would name another folder.
fn clean_path(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|p| !p.is_empty() && clean(p, PATH) == *p)
        .map(str::to_string)
}

/// `text` as a computer or the team gave it, safe to keep and show: control characters and
/// line breaks become spaces, and at most `max` letters stay.
fn clean(text: &str, max: usize) -> String {
    let one_line: String = text
        .chars()
        .map(|c| {
            let bidi = matches!(
                c,
                '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            );
            if c.is_control() || bidi {
                ' '
            } else {
                c
            }
        })
        .collect();
    let letters: Vec<char> = one_line.trim().chars().collect();
    match letters.len() > max {
        true => format!(
            "{}…",
            letters[..max - 1].iter().collect::<String>().trim_end()
        ),
        false => letters.into_iter().collect(),
    }
}

/// Whether `id`, as a computer gave it, can name a project or a chat here: letters, digits,
/// `-` and `_`, at most 64.
fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Host {
    /// Whether the runtime this computer joined may make `method` with `params` here, with the
    /// hub token this computer gave it (ADR 0138, amended): the calls of `hub_scope`, and an
    /// answer only to a question this computer asked. Errors are the words the hub shows.
    pub(crate) fn hub_allows(&self, method: &str, params: &Value) -> Result<(), String> {
        crate::hub_scope::allowed(method, params)?;
        if method == "chat_resource" {
            self.hub_resource_allowed(params)?;
        }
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

    /// The part of `chat_resource` that needs this runtime's state: it names the chat it is
    /// sent on, and an agent's Files, Terminal, Browser, results and changes open only on a chat this
    /// computer made to anchor its project for the runtime it joined (never the person's own
    /// chats).
    fn hub_resource_allowed(&self, params: &Value) -> Result<(), String> {
        let Ok(reference) = serde_json::from_value::<ResourceRef>(params["ref"].clone()) else {
            return Ok(());
        };
        let session = params["session"].as_str().unwrap_or("");
        if reference.location.session != session {
            return Err("That resource belongs to another chat".into());
        }
        let any_chat = reference.kind == ResourceKind::Project
            && serde_json::from_value(params["operation"]["kind"].clone())
                .is_ok_and(crate::hub_scope::on_any_chat);
        if !any_chat && !self.is_anchor(session) {
            return Err("That resource is not open to the runtime this computer joined".into());
        }
        Ok(())
    }

    /// Whether the runtime this computer joined hears `event` on its stream: no app's own
    /// events, no agent's text as it is written (the runtime reads the saved answer), and Terminal, process and file events only of a chat this computer anchors for
    /// it.
    pub(crate) fn hub_hears(&self, event: &Value) -> bool {
        match event["kind"].as_str() {
            Some("ext" | "orch_text") => false,
            Some("term" | "proc" | "files_changed") => event["ref"]["location"]["session"]
                .as_str()
                .is_some_and(|session| self.is_anchor(session)),
            _ => true,
        }
    }

    /// `call`, for the runtime this computer joined: what it opens here is kept to close when
    /// this computer leaves.
    pub(crate) async fn hub_call(
        self: &Arc<Self>,
        method: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        let asked = (method == "chat_resource").then(|| params.clone());
        let call = super::learn::as_peer(self.call(method, params));
        // The person is at the other computer, not at this one.
        let answer = Box::pin(super::install::from_away(true, call)).await?;
        if let Some(asked) = asked {
            self.note_hub_open(&asked, &answer);
        }
        Ok(answer)
    }

    /// Keep a Terminal or browser the hub opened (not a shell this computer already had), or
    /// forget one it closed.
    fn note_hub_open(&self, asked: &Value, answer: &Value) {
        let (Ok(reference), Ok(operation)) = (
            serde_json::from_value::<ResourceRef>(asked["ref"].clone()),
            serde_json::from_value::<crate::resource::ResourceOperation>(
                asked["operation"].clone(),
            ),
        ) else {
            return;
        };
        let session = reference.location.session;
        let mut opens = self.hub_opens.lock().unwrap();
        match operation.kind {
            ResourceOperationKind::TerminalOpen if answer["reattached"] != true => {
                if let Some(id) = answer["ref"]["id"].as_str() {
                    opens.insert((session, ResourceKind::Terminal, id.to_string()));
                }
            }
            ResourceOperationKind::TerminalClose => {
                opens.remove(&(session, ResourceKind::Terminal, reference.id));
            }
            ResourceOperationKind::BrowserOpen | ResourceOperationKind::BrowserNavigate => {
                opens.insert((session, ResourceKind::Browser, String::new()));
            }
            ResourceOperationKind::BrowserClose => {
                opens.remove(&(session, ResourceKind::Browser, String::new()));
            }
            _ => {}
        }
    }

    /// Close what the runtime this computer joined opened here: this computer left it.
    pub(super) fn close_hub_opens(&self) {
        let opened = std::mem::take(&mut *self.hub_opens.lock().unwrap());
        let mut browsers = Vec::new();
        for (session, kind, id) in opened {
            match kind {
                ResourceKind::Terminal => self.terminals.close(&id),
                _ => browsers.push(session),
            }
        }
        if let (Some(service), false) = (self.browser.clone(), browsers.is_empty()) {
            tokio::spawn(async move {
                for session in browsers {
                    if let Err(error) = service.surface(&session).close().await {
                        tracing::warn!(%error, "could not close a browser the hub opened");
                    }
                }
            });
        }
    }

    /// Forget what the runtime this computer joined asked to hear: a runtime that joins later
    /// hears only what it opens itself.
    fn drop_hub_subscriptions(&self) {
        let anchors = match self.engine.store.list_records(HUB_ANCHOR, None) {
            Ok(anchors) => anchors,
            Err(error) => {
                tracing::warn!(%error, "could not list the chats anchored for the hub");
                return;
            }
        };
        for session in anchors.iter().filter_map(|v| v["session"].as_str()) {
            self.resource_subscribers.remove_session(session);
        }
    }

    /// `hub_agents {origin, copies}` on a computer: its live agents per top project, with a
    /// chat of that project that anchors them. Projects that are copies of `origin`'s own are
    /// left out, as `origin` placed agents there itself; with `copies` they are listed with
    /// `copy_of` (the project on `origin`), so `origin` can leave out only the agents it
    /// placed. Projects that mirror another computer's agents are never listed: they would
    /// loop back to their home.
    pub(super) async fn hub_agents(
        self: &Arc<Self>,
        origin: &str,
        with_copies: bool,
    ) -> anyhow::Result<Value> {
        let copies = ark_interact::held::copies_of(&self.engine, origin);
        let rows = self.all_agents()?;
        let mut by_project: Vec<(Project, Vec<AgentRecord>)> = Vec::new();
        for entry in self.client_agents()? {
            if entry.agent.state == AgentState::Terminated
                || entry.project.parent.is_some()
                || (!with_copies && copies.contains_key(entry.project.id.as_str()))
                || ark_interact::held::is_mirror(&self.engine, entry.project.id.as_str())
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
            let mut previews = serde_json::Map::new();
            let mut folders = serde_json::Map::new();
            for r in rows.as_array().into_iter().flatten() {
                if r["project"] != json!(project.id) {
                    continue;
                }
                let name = r["name"].as_str().unwrap_or("").to_string();
                previews.insert(name.clone(), r["preview"].clone());
                if r["own_folder"] == true {
                    folders.insert(name, r["folder"].clone());
                }
            }
            out.push(json!({
                "project": project.id,
                "project_name": project.name,
                "folder": project.workspace,
                "session": session,
                "agents": agents,
                "previews": previews,
                "links": self.stored_links(project.id.as_str()).unwrap_or_default(),
                // Agents that work in a folder of their own; the others work in the project's.
                "folders": folders,
                "copy_of": copies.get(project.id.as_str()),
            }));
        }
        Ok(json!(out))
    }

    /// The chat of `project` that anchors the runtime this one joined: the one made before,
    /// else a new one. Nothing is stored for it until something is said there.
    fn hub_anchor(self: &Arc<Self>, project: &Project) -> anyhow::Result<String> {
        if let Some(session) = anchor_of(&self.engine, &project.id)? {
            return Ok(session);
        }
        // Never the chat the person's window stands on: the hub may act on its anchor.
        let session = Session::unsaid_anchor(&project.id).id().to_string();
        self.engine.store.put_record(
            HUB_ANCHOR,
            project.id.as_str(),
            "",
            &json!({ "session": session }),
        )?;
        Ok(session)
    }

    /// The computers to read now, each with its runtime: one per runtime, joined ones first,
    /// never this runtime itself, and none that was read in the last two seconds.
    pub(super) async fn adoption_targets(&self) -> Vec<(String, String)> {
        let mut places = self.joined_places();
        for link in self.links.shown() {
            if !places.contains(&link.name) {
                places.push(link.name);
            }
        }
        places.retain(|p| self.links.state(p) == Some(State::Ok));
        if places.is_empty() {
            return Vec::new();
        }
        // Not again within two seconds: the page and phones list agents often. A listing that
        // comes meanwhile shows what is remembered; it never waits on a slow computer. A
        // computer that came up since is read at once.
        {
            let mut last = self.adopted.lock().await;
            if last.as_ref().is_some_and(|(at, asked)| {
                at.elapsed() < std::time::Duration::from_secs(2)
                    && places.iter().all(|p| asked.contains(p))
            }) {
                return Vec::new();
            }
            *last = Some((std::time::Instant::now(), places.clone()));
        }
        let me = ark_interact::held::runtime_id(&self.engine);
        let mut runtimes = std::collections::HashSet::new();
        places
            .into_iter()
            .filter_map(|p| self.links.runtime_id(&p).map(|r| (p, r)))
            .filter(|(_, r)| *r != me && runtimes.insert(r.clone()))
            .collect()
    }

    /// Keep the mirrors of one computer, from what it says before `deadline`.
    pub(super) async fn adopt_from(
        &self,
        place: &str,
        runtime: &str,
        deadline: tokio::time::Instant,
    ) {
        let me = ark_interact::held::runtime_id(&self.engine);
        let changes = self.placed_changes.load(Ordering::SeqCst);
        let asked = self
            .links
            .hub(place, "hub_agents", json!({ "origin": me, "copies": true }));
        let (asked, _) = tokio::join!(
            tokio::time::timeout_at(deadline, asked),
            tokio::time::timeout_at(deadline, self.agree_on_instructions(place)),
        );
        let Ok(Ok(v)) = asked else {
            return;
        };
        if let Err(error) = self.adopt(place, runtime, &v, changes) {
            tracing::warn!(%error, %place, "could not keep a computer's agents");
        }
    }

    /// Leave this computer and `place` with the newest words for every agent. An older ARK
    /// does not know the call: it keeps its own.
    async fn agree_on_instructions(&self, place: &str) {
        let kept = instructions::read(&self.engine.store).map(|mine| json!(mine));
        let agreed = async {
            let theirs = self.links.hub(place, "instructions_share", kept?).await?;
            self.instructions_shared(theirs)
        };
        if let Err(error) = agreed.await {
            tracing::debug!(%error, %place, "a computer keeps its own words for every agent");
        }
    }

    /// Another computer of the person says what it keeps; the answer is what is newest.
    pub(super) fn instructions_shared(&self, theirs: Value) -> anyhow::Result<Value> {
        let theirs = serde_json::from_value(theirs)?;
        Ok(json!(instructions::take_newer(&self.engine.store, theirs)?))
    }

    /// Tell every computer that answers now. One that is away hears it when it is back.
    pub(super) fn share_instructions(self: &Arc<Self>) {
        let mut places = self.joined_places();
        places.extend(self.links.shown().into_iter().map(|l| l.name));
        places.sort();
        places.dedup();
        for place in places {
            if self.links.state(&place) != Some(State::Ok) {
                continue;
            }
            let host = self.clone();
            tokio::spawn(async move { host.agree_on_instructions(&place).await });
        }
    }

    fn adopt(&self, place: &str, runtime: &str, v: &Value, changes: u64) -> anyhow::Result<()> {
        let _held = placed_lock();
        // A Delete or an Undo made while the computer answered: the next read has it.
        if self.placed_changes.load(Ordering::SeqCst) != changes {
            return Ok(());
        }
        let mut seen = std::collections::HashSet::new();
        let mut links: Vec<AgentLink> = Vec::new();
        for p in v.as_array().into_iter().flatten().take(LISTED) {
            let (Some(remote), Some(session)) = (p["project"].as_str(), p["session"].as_str())
            else {
                continue;
            };
            if !is_id(remote) || !is_id(session) {
                continue;
            }
            // Words a computer or the team gives are shown, never trusted: short, one line.
            let name = clean(p["project_name"].as_str().unwrap_or("project"), 80);
            let name = name.as_str();
            let folder = clean_path(&p["folder"]);
            // An older computer does not say its agents' folders: what is known stays.
            let folders = p["folders"].as_object();
            let copy_of = p["copy_of"].as_str().filter(|id| is_id(id));
            let project = ark_interact::held::mirror_project(
                &self.engine,
                MirrorProject {
                    runtime: runtime.to_string(),
                    remote: remote.to_string(),
                    name: name.to_string(),
                    folder: folder.clone(),
                    copy_of: copy_of.map(str::to_string),
                    ..Default::default()
                },
            )?;
            let kept = ark_interact::held::get(&self.engine, session);
            // A chat of this runtime's own under that id stays as it is.
            if kept.as_ref().is_some_and(|c| !c.mirror) {
                continue;
            }
            if kept.as_ref().is_none_or(|c| c.place != place) {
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
            // An older computer says no links.
            let theirs: Vec<AgentLink> =
                serde_json::from_value(p["links"].clone()).unwrap_or_default();
            links.extend(theirs.into_iter().take(LISTED).map(|l| AgentLink {
                project: project.id.as_str().to_string(),
                ..l
            }));
            let mut agents: Vec<AgentRecord> = serde_json::from_value(p["agents"].clone())?;
            agents.truncate(LISTED);
            // A copy of a project here: the agents this runtime placed there are listed as
            // placed agents already.
            agents.retain(|a| {
                copy_of
                    .and_then(|here| placed_read(&self.engine.store, here, &a.name))
                    .is_none_or(|placed| placed.mirror || placed.place != place)
            });
            for mut record in agents {
                if record.name.is_empty() || clean(&record.name, 64) != record.name {
                    continue;
                }
                record.spec.title = clean(&record.spec.title, 80);
                record.spec.description = clean(&record.spec.description, 300);
                record.spec.look = clean(&record.spec.look, 64);
                record.spec.model = record.spec.model.as_deref().map(|m| clean(m, 200));
                let key = (project.id.as_str().to_string(), record.name.clone());
                let existing = placed_read(&self.engine.store, &key.0, &key.1);
                if existing.as_ref().is_some_and(|e| !e.mirror) {
                    continue;
                }
                let (at, own_folder) = match folders {
                    Some(own) => {
                        let own = own.get(&record.name).and_then(clean_path);
                        (own.clone().or_else(|| folder.clone()), own.is_some())
                    }
                    None => existing.map_or((None, false), |e| (e.folder, e.own_folder)),
                };
                let preview = clean(p["previews"][&record.name].as_str().unwrap_or(""), 200);
                seen.insert(key);
                placed_write(
                    &self.engine.store,
                    &Placed {
                        project: project.id.as_str().to_string(),
                        place: place.to_string(),
                        session: session.to_string(),
                        record,
                        folder: at,
                        own_folder,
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
        self.place_links
            .lock()
            .unwrap()
            .insert(place.to_string(), links);
        Ok(())
    }

    /// Forget the mirrors of a computer removed here.
    pub(super) fn forget_mirrors(&self, place: &str) {
        for p in self
            .placed_all()
            .into_iter()
            .filter(|p| p.mirror && p.place == place)
        {
            let _held = placed_lock();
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

    /// The project an agent listed under `project` here belongs to, wherever the agent runs:
    /// `{project, name, folder}` for a project of this runtime (also for an agent made in
    /// another computer's copy of it), with `place` for a project that lives on `place`.
    pub(super) fn project_home(
        &self,
        project: &Project,
        place: &str,
        mirrors: &[MirrorProject],
    ) -> Value {
        let own = |p: &Project| json!({ "project": p.id, "name": p.name, "folder": p.workspace });
        let Some(mirror) = mirrors.iter().find(|m| m.project == project.id.as_str()) else {
            return own(project);
        };
        let original = mirror
            .copy_of
            .as_ref()
            .and_then(|id| self.top_project(id).ok());
        if let Some(original) = original {
            return own(&original);
        }
        let name = match mirror.name.as_str() {
            "" => project.name.as_str(),
            name => name,
        };
        json!({ "project": project.id, "name": name, "folder": mirror.folder, "place": place })
    }

    /// The computer each mirror project belongs to, by this runtime's project id.
    pub(crate) fn mirror_places(&self) -> HashMap<String, String> {
        ark_interact::held::list(&self.engine, None)
            .into_iter()
            .filter(|c| c.mirror)
            .map(|c| (c.project, c.place))
            .collect()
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

    /// `GET /client/v1/chats/{id}/changes` for a mirrored agent's chat.
    pub(crate) async fn client_mirror_changes(
        &self,
        placed: &Placed,
        chat: &HeldChat,
        id: &str,
    ) -> anyhow::Result<Value> {
        let there = match id.starts_with("agent:") {
            true => format!("agent:{}:{}", chat.remote_project, placed.record.name),
            false => id.to_string(),
        };
        self.links
            .client_read(&chat.place, &format!("/client/v1/chats/{there}/changes"))
            .await
    }

    /// `GET /client/v1/chats/{id}/results/{result}` for a mirrored agent's chat: the file its
    /// computer sends.
    pub(crate) async fn client_mirror_result(
        &self,
        placed: &Placed,
        chat: &HeldChat,
        id: &str,
        result: &str,
    ) -> anyhow::Result<ark_interact::remote::Download> {
        let there = match id.starts_with("agent:") {
            true => format!("agent:{}:{}", chat.remote_project, placed.record.name),
            false => id.to_string(),
        };
        self.links
            .client_read_bytes(
                &chat.place,
                &format!("/client/v1/chats/{there}/results/{result}"),
            )
            .await
    }

    /// One operation on a resource of the computer's chat, through the anchor: the request's own
    /// kind and id, located at the chat's computer, project and session.
    pub(crate) async fn mirror_resource(
        &self,
        chat: &HeldChat,
        ref_kind: ResourceKind,
        ref_id: &str,
        kind: ResourceOperationKind,
        input: Value,
    ) -> anyhow::Result<Value> {
        let reference = ResourceRef {
            location: ResourceLocation {
                runtime: chat.runtime.clone(),
                project: chat.remote_project.clone(),
                session: chat.session.clone(),
            },
            kind: ref_kind,
            id: ref_id.to_string(),
            authority: ResourceAuthority::Chat,
        };
        // Straight to the link, not through `on_place`: what this runtime submits itself (a
        // hand-off) is never kept as the person's turn.
        if let Some(why) = self.unreachable(chat) {
            anyhow::bail!(why);
        }
        self.takes_model(chat, &input).await?;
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
            .mirror_resource(
                chat,
                ResourceKind::Project,
                "",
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
            .mirror_resource(
                chat,
                ResourceKind::Project,
                "",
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
            .mirror_resource(
                &chat,
                ResourceKind::Project,
                "",
                ResourceOperationKind::Task,
                json!({ "task": task }),
            )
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
                    .mirror_resource(
                        &target_chat,
                        ResourceKind::Project,
                        "",
                        ResourceOperationKind::SubmitTask,
                        json!({
                            "agent": target.record.name, "request_id": request, "task": task_spec,
                            "handed": true, "mode": s("mode"),
                        }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let remote = v["task"]
                    .as_str()
                    .or_else(|| v["task"]["id"].as_str())
                    .ok_or("the other computer did not start it")?
                    .to_string();
                // Work handed on from a turn a joined computer started stays that computer's:
                // it cannot answer the questions it raises.
                if let Some(member) = self.member_of_turn(&task) {
                    self.note_member_turn(&member, &remote, &target.place, &s("to"))
                        .map_err(|e| e.to_string())?;
                }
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
                    .mirror_resource(
                        &chat,
                        ResourceKind::Project,
                        "",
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
        let dial = c.dial_id(name);
        c.remove(name, delete_store, here_only).await?;
        if let Some(dial) = dial {
            self.member_opens.lock().unwrap().remove(&dial);
        }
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

// ---------------------------------------------------------------------------------------------
// The team in a joined computer's window (ADR 0147).

/// The place the runtime this computer joined was made as, kept so its mirrors go even when
/// this computer left while it was closed.
const TEAM_PLACE: &str = "team_place";
/// A person's turn a joined computer started through this runtime: `<task>`, with the computer.
const MEMBER_TURN: &str = "member_turn";
/// The most repeats of a send this runtime remembers answers to.
const MEMBER_SENT: usize = 2048;
/// How long a member's turn is remembered: a day.
const MEMBER_TURN_KEPT_MS: u64 = 24 * 3600 * 1000;
/// The most projects and agents per project kept from one listing.
const LISTED: usize = 200;
/// The most Terminals, files and processes kept as opened by one joined computer.
const MEMBER_OPENED: usize = 256;

impl crate::dial::Team for Host {
    fn up(&self, name: &str, socket: &std::path::Path) {
        // A new link follows from the start: a hub that came back is read at once.
        self.links.remove(name);
        self.links.add(ark_interact::links::Link::new(
            name,
            format!("unix:{}", socket.display()),
            "member",
        ));
        *self.team_place.lock().unwrap() = Some(name.to_string());
        let _ = self
            .engine
            .store
            .put_record(TEAM_PLACE, "current", "", &json!({ "name": name }));
        self.emit(json!({ "kind": "attention", "linked": true }));
    }

    fn gone(&self) {
        self.close_hub_opens();
        self.drop_hub_subscriptions();
        // The place this run made, or one a run before it left in the store.
        let kept = self
            .engine
            .store
            .get_record(TEAM_PLACE, "current")
            .ok()
            .flatten()
            .and_then(|v| v["name"].as_str().map(str::to_string));
        let name = self.team_place.lock().unwrap().take().or(kept);
        let Some(name) = name else {
            return;
        };
        let _ = self.engine.store.delete_record(TEAM_PLACE, "current");
        self.links.remove(&name);
        self.forget_mirrors(&name);
        self.emit(json!({ "kind": "attention", "linked": true }));
    }
}

impl Host {
    /// Where the app keeps secrets for the dial: the app's own store, else the store's file,
    /// opened the first time it is read (a runtime that joined nothing never makes its key).
    pub(crate) fn dial_secrets(&self) -> Arc<dyn ark_sdk::prelude::ark_connect::Secrets> {
        if let Some(connections) = &self.caps.connections {
            return connections.secret_store();
        }
        let mut kept = self.dial_secrets.lock().unwrap();
        kept.get_or_insert_with(|| {
            Arc::new(StoreSecrets {
                root: self.engine.store.root().to_path_buf(),
                file: std::sync::OnceLock::new(),
            })
        })
        .clone()
    }

    /// A call from the joined computer `computer`, served under member scope (the host's part
    /// of `member_scope`: the call was judged on its own already). The computer is known by
    /// the dial its stream came in, never by anything it sent.
    pub(crate) async fn member_call(
        self: &Arc<Self>,
        computer: &str,
        method: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        let owners = self
            .computers_handle()
            .and_then(|c| c.dial_name(computer).map(|name| c.owners(&name)))
            .unwrap_or(false);
        let call = super::learn::as_peer(self.member_call_scoped(computer, method, params));
        started_by_owner(owners, call).await
    }

    async fn member_call_scoped(
        self: &Arc<Self>,
        computer: &str,
        method: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        let place = self
            .computers_handle()
            .and_then(|c| c.dial_name(computer))
            .ok_or_else(|| anyhow::anyhow!("this computer is not kept here"))?;
        match method {
            "hello" => Ok(json!({
                "runtime": ark_interact::held::runtime_id(&self.engine),
                "project_terminal": false,
            })),
            "attention" => Ok(serde_json::to_value(self.member_items(&place)?)?),
            "hub_agents" => {
                let origin = params["origin"].as_str().unwrap_or("");
                let copies = params["copies"].as_bool() == Some(true);
                self.team_agents(&place, origin, copies).await
            }
            "instructions_share" => self.instructions_shared(params),
            "chat_resource" => self.member_resource(computer, &place, params).await,
            "approve" => self.member_approve(computer, &place, &params).await,
            _ => anyhow::bail!("`{method}` is not open to a computer that joined this runtime"),
        }
    }

    /// What waits for the person here and on the other joined computers: never the asking
    /// computer's own items (its window shows them already).
    fn member_items(&self, place: &str) -> anyhow::Result<Vec<ark_interact::attention::Item>> {
        let mut items = ark_interact::attention::try_list(&self.engine, &self.labels)?;
        let joined = self
            .computers_handle()
            .map(|c| c.dial_names())
            .unwrap_or_default();
        items.extend(self.links.items().into_iter().filter(|i| {
            i.runtime
                .as_ref()
                .is_some_and(|r| r != place && joined.contains(r))
        }));
        self.once_or_no_from_joined(&mut items);
        for i in &mut items {
            i.title = clean(&i.title, 200);
            i.line = clean(&i.line, 300);
            i.place = clean(&i.place, 200);
        }
        Ok(items)
    }

    /// The team as one joined computer sees it (`hub_agents` from a member): this runtime's own
    /// agents, then the agents of the other computers it mirrors. Never the asking computer's
    /// own mirrors (it would list its own agents twice), and never a mirror of a mirror.
    async fn team_agents(
        self: &Arc<Self>,
        place: &str,
        origin: &str,
        with_copies: bool,
    ) -> anyhow::Result<Value> {
        self.refresh_places().await;
        let mut out = self
            .hub_agents(origin, with_copies)
            .await?
            .as_array()
            .cloned()
            .unwrap_or_default();
        let rows = self.all_agents()?;
        let joined = self
            .computers_handle()
            .map(|c| c.dial_names())
            .unwrap_or_default();
        let mut projects: Vec<(String, Vec<AgentRecord>, String)> = Vec::new();
        for p in self
            .placed_all()
            .into_iter()
            .filter(|p| p.mirror && p.place != place && joined.contains(&p.place))
            .filter(|p| p.record.state != AgentState::Terminated)
        {
            match projects.iter_mut().find(|(id, _, _)| *id == p.project) {
                Some((_, agents, _)) => agents.push(p.record),
                None => projects.push((p.project.clone(), vec![p.record], p.session.clone())),
            }
        }
        for (project, agents, session) in projects {
            let Some(found) = self.engine.store.get_project(&ProjectId(project.clone()))? else {
                continue;
            };
            let previews: serde_json::Map<String, Value> = rows
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["project"] == json!(project))
                .map(|r| {
                    (
                        r["name"].as_str().unwrap_or("").to_string(),
                        r["preview"].clone(),
                    )
                })
                .collect();
            out.push(json!({
                "project": project,
                "project_name": found.name,
                "session": session,
                "agents": agents,
                "previews": previews,
                "links": self
                    .place_links
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(from, _)| *from != place && joined.contains(from))
                    .flat_map(|(_, links)| links)
                    .filter(|l| l.project == project)
                    .cloned()
                    .collect::<Vec<_>>(),
            }));
        }
        Ok(json!(out))
    }

    /// Whether `session` is a chat this runtime made to anchor its own project for a computer
    /// that joined (`hub_anchor`).
    pub(crate) fn is_anchor(&self, session: &str) -> bool {
        self.engine
            .store
            .list_records(HUB_ANCHOR, None)
            .unwrap_or_default()
            .iter()
            .any(|v| v["session"].as_str() == Some(session))
    }

    /// One operation on a mirrored or own agent's project, for a joined computer.
    async fn member_resource(
        self: &Arc<Self>,
        computer: &str,
        place: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        let session = params["session"].as_str().unwrap_or("").to_string();
        let reference: ResourceRef = serde_json::from_value(params["ref"].clone())?;
        // Before anything else, so it also holds for a chat of another computer.
        if matches!(
            reference.kind,
            ResourceKind::Terminal | ResourceKind::Browser
        ) {
            anyhow::ensure!(
                !self.computers_handle().is_some_and(|c| c.owner_only(place)),
                "On this runtime only its owner can use a terminal or the browser"
            );
        }
        anyhow::ensure!(
            reference.location.session == session,
            "the resource belongs to another chat"
        );
        let operation: crate::resource::ResourceOperation =
            serde_json::from_value(params["operation"].clone())?;
        let sends = operation.kind == ResourceOperationKind::SubmitTask;
        // A repeat of a send gets the answer the first one did: nothing runs twice, also when
        // two repeats arrive at once (the second waits for the first, on one lock per request).
        let repeat = operation.input["request_id"]
            .as_str()
            .filter(|_| sends)
            .map(|r| format!("{computer}:{session}:{r}"));
        let Some(key) = repeat else {
            return self
                .member_resource_once(computer, place, params, &session, operation, sends)
                .await;
        };
        let cell = {
            let mut sent = self.member_sent.lock().unwrap();
            if sent.len() >= MEMBER_SENT {
                sent.clear();
            }
            sent.entry(key).or_default().clone()
        };
        let mut answered = cell.lock().await;
        if let Some(v) = answered.as_ref() {
            return Ok(v.clone());
        }
        let v = self
            .member_resource_once(computer, place, params, &session, operation, sends)
            .await?;
        *answered = Some(v.clone());
        Ok(v)
    }

    async fn member_resource_once(
        self: &Arc<Self>,
        computer: &str,
        place: &str,
        params: Value,
        session: &str,
        operation: crate::resource::ResourceOperation,
        sends: bool,
    ) -> anyhow::Result<Value> {
        let reference: ResourceRef = serde_json::from_value(params["ref"].clone())?;
        let v = match self.held_chat(session) {
            // Another computer's agents: on to that computer, as this runtime's own request
            // under its hub scope (the same request id, which it keeps).
            Some(chat) => {
                anyhow::ensure!(chat.mirror, "that chat is not part of the team");
                anyhow::ensure!(
                    chat.place != place,
                    "this computer's own agents are listed on it"
                );
                // Terminal, file and process events of that computer come back on its stream.
                if reference.kind != ResourceKind::Project {
                    self.ensure_relay(&chat.place).await;
                }
                let v = self
                    .mirror_resource(
                        &chat,
                        reference.kind,
                        &reference.id,
                        operation.kind,
                        operation.input.clone(),
                    )
                    .await?;
                if let Some(task) = v["task"].as_str().filter(|_| sends) {
                    self.remember_turn(&chat.place, task);
                }
                v
            }
            None => {
                anyhow::ensure!(self.is_anchor(session), "that chat is not part of the team");
                Box::pin(self.call("chat_resource", params)).await?
            }
        };
        self.note_member_open(computer, session, &reference, operation.kind, &v);
        if sends {
            if let Some(task) = v["task"].as_str() {
                let there = self.held_chat(session).map(|c| c.place).unwrap_or_default();
                // Fails the call: without the record the self-answer check would be off.
                let agent = operation.input["agent"].as_str().unwrap_or("");
                self.note_member_turn(computer, task, &there, agent)?;
            }
        }
        Ok(v)
    }

    /// Keep what `computer` opened through this runtime, so it hears only that: the Terminal it
    /// opened (or reached again), and the files and processes of a chat it asked about.
    fn note_member_open(
        &self,
        computer: &str,
        session: &str,
        reference: &ResourceRef,
        operation: ResourceOperationKind,
        answer: &Value,
    ) {
        let key = match (reference.kind, operation) {
            (ResourceKind::Terminal, ResourceOperationKind::TerminalOpen) => answer["ref"]["id"]
                .as_str()
                .map(|id| (session.to_string(), ResourceKind::Terminal, id.to_string())),
            (ResourceKind::File | ResourceKind::Process, _) => {
                Some((session.to_string(), reference.kind, String::new()))
            }
            _ => None,
        };
        let mut opens = self.member_opens.lock().unwrap();
        if opens.len() >= MEMBER_SENT {
            opens.clear();
        }
        let kept = opens.entry(computer.to_string()).or_default();
        if operation == ResourceOperationKind::TerminalClose {
            kept.remove(&(
                session.to_string(),
                ResourceKind::Terminal,
                reference.id.clone(),
            ));
        } else if let Some(key) = key {
            if kept.len() >= MEMBER_OPENED {
                kept.clear();
            }
            kept.insert(key);
        }
    }

    /// What the joined computer `computer` hears of `event`: the team's events (`member_scope`),
    /// and Terminal, process and file events only of what it opened here.
    pub(crate) fn member_heard(&self, computer: &str, event: &Value) -> Option<Value> {
        let (kind, id) = match event["kind"].as_str() {
            Some("term") => (ResourceKind::Terminal, event["ref"]["id"].as_str()?),
            Some("proc") => (ResourceKind::Process, ""),
            Some("files_changed") => (ResourceKind::File, ""),
            _ => return crate::member_scope::heard(event),
        };
        let session = event["ref"]["location"]["session"].as_str()?;
        self.member_opens
            .lock()
            .unwrap()
            .get(computer)
            .is_some_and(|kept| kept.contains(&(session.to_string(), kind, id.to_string())))
            .then(|| event.clone())
    }

    /// Keep that `computer` started `task` through this runtime, on `agent` of `place` (empty:
    /// here). Records older than a day go.
    fn note_member_turn(
        &self,
        computer: &str,
        task: &str,
        place: &str,
        agent: &str,
    ) -> anyhow::Result<()> {
        let now = crate::notify::now_ms();
        for v in self
            .engine
            .store
            .list_records(MEMBER_TURN, None)
            .unwrap_or_default()
        {
            let old = now.saturating_sub(v["at_ms"].as_u64().unwrap_or(0)) > MEMBER_TURN_KEPT_MS;
            if let (true, Some(key)) = (old, v["task"].as_str()) {
                let _ = self.engine.store.delete_record(MEMBER_TURN, key);
            }
        }
        self.engine.store.put_record(
            MEMBER_TURN,
            task,
            computer,
            &json!({ "task": task, "computer": computer, "place": place, "agent": agent, "at_ms": now }),
        )?;
        Ok(())
    }

    /// The computer whose person's turn `task` is: it started it through this runtime, or the
    /// task is a subtask or continuation of one it started.
    fn member_of_turn(&self, task: &str) -> Option<String> {
        let mut at = task.to_string();
        for _ in 0..16 {
            if let Some(v) = self
                .engine
                .store
                .get_record(MEMBER_TURN, &at)
                .ok()
                .flatten()
            {
                return v["computer"].as_str().map(str::to_string);
            }
            let record = self
                .engine
                .store
                .get_record("orch_task", &at)
                .ok()
                .flatten()?;
            at = record["parent"]
                .as_str()
                .or_else(|| record["continues"].as_str())?
                .to_string();
        }
        None
    }

    /// Whether `computer` started a turn on `agent` of `place` within the last day: a
    /// question of that agent on another computer may come from a subtask this runtime cannot
    /// follow, so the computer does not answer it.
    fn member_on_agent(&self, computer: &str, place: &str, agent: &str) -> bool {
        let now = crate::notify::now_ms();
        self.engine
            .store
            .list_records(MEMBER_TURN, None)
            .unwrap_or_default()
            .iter()
            .any(|v| {
                v["computer"] == json!(computer)
                    && v["place"] == json!(place)
                    && v["agent"] == json!(agent)
                    && now.saturating_sub(v["at_ms"].as_u64().unwrap_or(0)) <= MEMBER_TURN_KEPT_MS
            })
    }

    /// A joined computer answers a question waiting for the person: here, or on another joined
    /// computer by this runtime's own hub scope. Not a question from work that same computer
    /// started: a computer must not approve its own agents' requests.
    async fn member_approve(
        self: &Arc<Self>,
        computer: &str,
        place: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let id = params["id"].as_str().unwrap_or("");
        let decision: ApprovalDecision = serde_json::from_value(params["decision"].clone())?;
        let item = ark_interact::attention::try_list(&self.engine, &self.labels)?
            .into_iter()
            .chain(self.links.items())
            .find(|i| i.id == id && i.is_question())
            .ok_or_else(|| anyhow::anyhow!("that is no longer waiting"))?;
        let own_work = item
            .task
            .as_deref()
            .is_some_and(|t| self.member_of_turn(t).as_deref() == Some(computer))
            || item.runtime.as_deref().is_some_and(|r| {
                item.agent
                    .as_deref()
                    .is_some_and(|a| self.member_on_agent(computer, r, a))
            });
        if own_work {
            anyhow::bail!(
                "That question comes from work this computer started: answer it on another device"
            );
        }
        match item.runtime.as_deref() {
            Some(runtime) if runtime == place => {
                anyhow::bail!("That question is this computer's own")
            }
            Some(runtime) => {
                let joined = self
                    .computers_handle()
                    .is_some_and(|c| c.dial_names().iter().any(|n| n == runtime));
                anyhow::ensure!(joined, "That question is not part of the team");
                self.links.answer(runtime, id, decision).await?;
                Ok(json!({}))
            }
            None => Box::pin(self.call("approve", json!({ "id": id, "decision": decision }))).await,
        }
    }
}

/// The store's secrets file, opened on first use.
struct StoreSecrets {
    root: std::path::PathBuf,
    file: std::sync::OnceLock<Result<ark_sdk::prelude::ark_connect::FileSecrets, String>>,
}

impl StoreSecrets {
    fn open(
        &self,
    ) -> Result<
        &ark_sdk::prelude::ark_connect::FileSecrets,
        ark_sdk::prelude::ark_connect::ConnectError,
    > {
        self.file
            .get_or_init(|| {
                ark_sdk::prelude::ark_connect::FileSecrets::in_store(&self.root)
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| ark_sdk::prelude::ark_connect::ConnectError::Secrets(e.clone()))
    }
}

impl ark_sdk::prelude::ark_connect::Secrets for StoreSecrets {
    fn get(
        &self,
        key: &str,
    ) -> Result<Option<String>, ark_sdk::prelude::ark_connect::ConnectError> {
        self.open()?.get(key)
    }
    fn set(
        &self,
        key: &str,
        value: &str,
    ) -> Result<(), ark_sdk::prelude::ark_connect::ConnectError> {
        self.open()?.set(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), ark_sdk::prelude::ark_connect::ConnectError> {
        self.open()?.delete(key)
    }
}

#[cfg(test)]
mod tests {
    use super::is_id;

    #[test]
    fn only_a_plain_id_from_a_computer_names_a_chat_here() {
        assert!(is_id("88f75582-9b1c-4a0e-8d55-2f0e6b8c1a3d"));
        assert!(is_id("hub_anchor-1"));
        for bad in ["", "../x", "a b", "a/b", "a\n", &"x".repeat(65)] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }
}
