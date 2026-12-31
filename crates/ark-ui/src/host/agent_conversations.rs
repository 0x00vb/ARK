use super::*;
use ark_interact::ark_orchestrate::{
    agent_threads, agent_threads_with, latest_thread_preview, persons_own, project_tasks,
    AgentRecord, AgentState, AgentThread, OrchError, Origin, PartState, TaskRecord, TaskSpec,
    TaskState,
};
use ark_interact::state_view;
use ark_sdk::prelude::ark_runtime::session::SessionRecord;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

pub(crate) struct ClientAgent {
    pub project: Project,
    pub agent: AgentRecord,
}

impl ClientAgent {
    pub fn id(&self) -> String {
        format!("agent:{}:{}", self.project.id, self.agent.name)
    }
}

#[derive(Debug)]
pub(crate) struct AgentUnavailable;

impl std::fmt::Display for AgentUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("that agent conversation is unavailable")
    }
}
impl std::error::Error for AgentUnavailable {}

/// A project id or an agent name as the client routes carry it.
pub(crate) fn valid_segment(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The conversation `id` names within `entry`: `None` for the default one.
pub(crate) fn thread_of_chat<'a>(entry: &ClientAgent, id: &'a str) -> Option<&'a str> {
    (!id.starts_with("agent:") && entry.agent.session.as_deref() != Some(id)).then_some(id)
}

/// Of a project's `tasks`, those of `entry`'s default chat, or of its `thread`, oldest first.
pub(crate) fn chat_tasks<T: Borrow<TaskRecord>>(
    entry: &ClientAgent,
    thread: Option<&str>,
    tasks: impl IntoIterator<Item = T>,
) -> anyhow::Result<Vec<T>> {
    let mut chat = Vec::new();
    for item in tasks {
        let task: &TaskRecord = item.borrow();
        anyhow::ensure!(
            task.project == entry.project.id.as_str(),
            "task belongs to another project"
        );
        let in_conversation = match thread {
            Some(thread) => task.thread.as_deref() == Some(thread),
            None => task
                .thread
                .as_ref()
                .is_none_or(|t| entry.agent.session.as_ref() == Some(t)),
        };
        if task.owner == entry.agent.name && task.conversation.is_none() && in_conversation {
            chat.push(item);
        }
    }
    chat.sort_by(|a, b| {
        let (a, b): (&TaskRecord, &TaskRecord) = (a.borrow(), b.borrow());
        (a.created_ms, &a.id).cmp(&(b.created_ms, &b.id))
    });
    Ok(chat)
}

fn address(id: &str) -> anyhow::Result<Option<(&str, &str)>> {
    let Some(value) = id.strip_prefix("agent:") else {
        return Ok(None);
    };
    let Some((project, name)) = value.split_once(':') else {
        return Err(AgentUnavailable.into());
    };
    if !valid_segment(project, 128) || !valid_segment(name, 64) {
        return Err(AgentUnavailable.into());
    }
    Ok(Some((project, name)))
}

impl Host {
    pub(crate) fn agent_conversations_enabled(&self) -> bool {
        self.orchs.supports_agents()
    }

    /// Every project's id and name, folders inside one left out.
    pub(crate) fn client_projects(&self) -> anyhow::Result<Vec<(String, String)>> {
        let projects = self.engine.store.list_projects()?.into_iter();
        Ok(projects
            .filter(|p| p.parent.is_none())
            .map(|p| (p.id.as_str().to_string(), p.name))
            .collect())
    }

    pub(crate) fn client_agents(&self) -> anyhow::Result<Vec<ClientAgent>> {
        let mut agents = Vec::new();
        for project in self
            .engine
            .store
            .list_projects()?
            .into_iter()
            .filter(|p| p.parent.is_none())
        {
            for value in self
                .engine
                .store
                .list_records("orch_agent", Some(project.id.as_str()))?
            {
                // One damaged record must not hide every other agent.
                match self.checked_agent(&project, value) {
                    Ok(agent) => agents.push(ClientAgent {
                        project: project.clone(),
                        agent,
                    }),
                    Err(error) => {
                        tracing::warn!(project = %project.id, %error, "skipping an agent record")
                    }
                }
            }
        }
        Ok(agents)
    }

    fn checked_agent(
        &self,
        project: &ark_core::Project,
        value: serde_json::Value,
    ) -> anyhow::Result<AgentRecord> {
        let agent: AgentRecord = serde_json::from_value(value)?;
        anyhow::ensure!(
            agent.project == project.id.as_str(),
            "agent belongs to another project"
        );
        let scope = self
            .engine
            .store
            .get_project(&ProjectId(agent.scope.clone()))?
            .ok_or_else(|| anyhow::anyhow!("agent context no longer exists"))?;
        anyhow::ensure!(
            scope.parent.as_ref() == Some(&project.id),
            "agent context belongs to another project"
        );
        Ok(agent)
    }

    pub(crate) fn client_agent(&self, id: &str) -> anyhow::Result<Option<ClientAgent>> {
        let requested = address(id)?;
        let session_scope = if requested.is_none() {
            self.engine
                .store
                .get_session(id)?
                .and_then(|s| s["project"].as_str().map(str::to_string))
        } else {
            None
        };
        for entry in self.client_agents()? {
            let matched = match requested {
                Some((project, name)) => {
                    entry.project.id.as_str() == project && entry.agent.name == name
                }
                None => {
                    entry.agent.session.as_deref() == Some(id)
                        || session_scope.as_deref() == Some(&entry.agent.scope)
                }
            };
            if matched {
                return Ok(Some(entry));
            }
        }
        if requested.is_some() {
            return Err(AgentUnavailable.into());
        }
        Ok(None)
    }

    pub(crate) async fn client_agent_model(
        &self,
        entry: &ClientAgent,
    ) -> ark_protocol::ConversationModel {
        let providers = client_model_providers(ark_model::catalog().await);
        let spec = entry
            .agent
            .spec
            .model
            .as_deref()
            .unwrap_or(&entry.agent.model);
        let selection = selection_for_canonical(&providers, spec);
        let display = selection
            .as_ref()
            .and_then(|s| selection_display(&providers, s))
            .unwrap_or_else(|| entry.agent.model.clone());
        ark_protocol::ConversationModel {
            selection,
            display,
            can_select: self
                .siblings
                .project_orchestrator(&entry.project.id)
                .is_ok_and(|o| o.may_change_model(&entry.agent.name)),
        }
    }

    pub(crate) async fn apply_client_agent_model(
        &self,
        entry: &ClientAgent,
        selection: &ark_protocol::ModelSelection,
        request: &str,
    ) -> Result<(&'static str, &'static str), ClientMutationError> {
        let providers = client_model_providers(ark_model::catalog().await);
        let Some(spec) = canonical_selection(&providers, selection) else {
            return Ok(("refused", "That model is no longer available"));
        };
        let orchestrator = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(ClientMutationError::Store)?;
        match orchestrator
            .select_idle_model(&entry.agent.name, &spec, request)
            .await
        {
            Ok(_) => {
                self.emit(json!({ "kind": "sessions", "session": entry.id() }));
                Ok(("completed", "Model changed"))
            }
            Err(OrchError::NotAllowed(reason)) if reason == "the agent is busy" => {
                Ok(("refused", "Wait for this agent to finish"))
            }
            Err(OrchError::UnknownAgent(_)) => {
                Ok(("no_longer_applicable", "That agent is no longer available"))
            }
            Err(error) => Err(ClientMutationError::Store(error.into())),
        }
    }

    pub(crate) fn client_agent_schedules(
        &self,
        entry: &ClientAgent,
    ) -> anyhow::Result<Vec<ark_protocol::AgentScheduleSummary>> {
        let orchestrator = self.siblings.project_orchestrator(&entry.project.id)?;
        Ok(ark_interact::orchestration::schedules(&orchestrator, None)
            .into_iter()
            .filter(|s| s.agent == entry.agent.name)
            .map(|s| ark_protocol::AgentScheduleSummary {
                id: s.id,
                title: s.objective,
                when: s.says,
                next: s.next,
                state: s.status,
            })
            .collect())
    }

    /// The Work page as the person reads it: a task that only waits to start says why.
    pub(crate) fn work_page(
        &self,
        o: &ark_interact::ark_orchestrate::Orchestrator,
        page: ark_interact::ark_orchestrate::WorkPage,
        questions: &[ark_interact::work::ConversationQuestion],
    ) -> ark_interact::work::Page {
        let mut page = ark_interact::work::project(page, &self.labels, questions);
        page.say_waits(|id| o.waits(id));
        page
    }

    /// [`ark_interact::ark_orchestrate::Orchestrator::waits`] for a task of any project here.
    pub(crate) fn waits_of(&self, task: &TaskRecord) -> Option<String> {
        self.siblings
            .project_orchestrator(&ProjectId(task.project.clone()))
            .ok()?
            .waits(&task.id)
    }

    pub(crate) fn client_agent_tasks(
        &self,
        entry: &ClientAgent,
        thread: Option<&str>,
    ) -> anyhow::Result<Vec<TaskRecord>> {
        let tasks = project_tasks(&self.engine, entry.project.id.as_str())?;
        chat_tasks(entry, thread, tasks)
    }

    pub(crate) async fn apply_client_conversation_start(
        self: &Arc<Self>,
        record_id: &str,
        device: &str,
        request: &ark_protocol::MutationRequest,
        record: &mut Value,
    ) -> Result<(&'static str, &'static str, Option<String>), ClientMutationError> {
        if let Some(id) = record["effect"]["conversation"].as_str() {
            return Ok(("completed", "Started", Some(id.to_string())));
        }
        let project = request.input["project"].as_str().unwrap_or_default();
        let name = request.input["agent"].as_str().unwrap_or_default();
        if let Some((placed, chat)) = self.client_mirror(project, name) {
            return match self.client_mirror_start(&placed, &chat).await {
                Ok(id) => {
                    record["effect"] = json!({ "conversation": id });
                    Ok(("completed", "Started", Some(id)))
                }
                Err(error) => {
                    tracing::info!(%error, place = %chat.place, "a conversation did not start on its computer");
                    Ok((
                        "no_longer_applicable",
                        "Its computer is not answering",
                        None,
                    ))
                }
            };
        }
        let Some(entry) = self
            .client_agents()
            .map_err(ClientMutationError::Store)?
            .into_iter()
            .find(|e| e.project.id.as_str() == project && e.agent.name == name)
        else {
            return Ok((
                "no_longer_applicable",
                "That agent is no longer available",
                None,
            ));
        };
        let orchestrator = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(ClientMutationError::Store)?;
        match orchestrator.start_thread(name) {
            Ok(id) => {
                record["effect"] = json!({ "conversation": id });
                self.engine
                    .store
                    .put_record("client_mutation", record_id, device, record)
                    .map_err(|error| ClientMutationError::Store(error.into()))?;
                Ok(("completed", "Started", Some(id)))
            }
            Err(OrchError::Terminated(_) | OrchError::UnknownAgent(_)) => Ok((
                "no_longer_applicable",
                "That agent is no longer available",
                None,
            )),
            Err(OrchError::NotAllowed(_)) => {
                Ok(("refused", "That agent keeps one conversation", None))
            }
            Err(error) => Err(ClientMutationError::Store(error.into())),
        }
    }

    /// The conversations of the agent `project`/`name`, or `None` when there is no such agent.
    pub(crate) fn client_agent_conversations(
        &self,
        project: &str,
        name: &str,
    ) -> anyhow::Result<Option<Vec<AgentThread>>> {
        let known = self.client_agents()?.into_iter().any(|e| {
            e.project.id.as_str() == project
                && e.agent.name == name
                && e.agent.state != AgentState::Terminated
        });
        if !known {
            return Ok(None);
        }
        Ok(Some(agent_threads(&self.engine, project, name)?))
    }

    pub(crate) async fn apply_client_agent_send(
        self: &Arc<Self>,
        record_id: &str,
        device: &str,
        request: &ark_protocol::MutationRequest,
        record: &mut Value,
        entry: ClientAgent,
    ) -> Result<(&'static str, &'static str), ClientMutationError> {
        let orchestrator = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(ClientMutationError::Store)?;
        if entry.agent.state == AgentState::Terminated {
            return Ok(("no_longer_applicable", "Nothing changed"));
        }
        let mut body = request.input["body"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let thread = thread_of_chat(&entry, &request.target);
        let running = match thread {
            Some(thread) => {
                agent_threads(&self.engine, entry.project.id.as_str(), &entry.agent.name)
                    .map_err(|error| ClientMutationError::Store(error.into()))?
                    .into_iter()
                    .any(|row| row.id == thread && row.running.is_some())
            }
            None => false,
        };
        let mut images = Vec::new();
        if let Some(upload) = request.input["uploadId"].as_str() {
            if running {
                return Ok(("refused", "Send files when this reply finishes"));
            }
            let scope = ProjectId(entry.agent.scope.clone());
            let root = orchestrator
                .chat_folder(&entry.agent.name, thread)
                .map_err(|error| ClientMutationError::Store(error.into()))?;
            match self.client_attach(device, upload, &scope, root, &body) {
                Ok(attached) => (body, images) = (attached.body, attached.images),
                Err(refused) => return Ok(("refused", refused)),
            }
        }
        let mut spec = TaskSpec::new(body.as_str()).images(images);
        spec.person = true;
        if let Some(thread) = thread {
            if running {
                return match orchestrator.message_thread(
                    "user",
                    &entry.agent.name,
                    Some(thread),
                    &body,
                    "",
                ) {
                    Ok(_) => {
                        record["effect"] = json!({ "steered": thread, "conversation": entry.id() });
                        self.engine
                            .store
                            .put_record("client_mutation", record_id, device, record)
                            .map_err(|error| ClientMutationError::Store(error.into()))?;
                        Ok(("completed", "Sent"))
                    }
                    Err(OrchError::Terminated(_) | OrchError::UnknownAgent(_)) => {
                        Ok(("no_longer_applicable", "Nothing changed"))
                    }
                    Err(OrchError::NotAllowed(_)) => {
                        Ok(("refused", "That conversation cannot be written to"))
                    }
                    Err(error) => Err(ClientMutationError::Store(error.into())),
                };
            }
            spec = spec.thread(thread);
        }
        let task = match orchestrator
            .submit_once(&entry.agent.name, spec, record_id)
            .await
        {
            Ok(task) => task,
            Err(OrchError::Terminated(_) | OrchError::UnknownAgent(_)) => {
                return Ok(("no_longer_applicable", "Nothing changed"))
            }
            Err(OrchError::NotAllowed(_)) if thread.is_some() => {
                return Ok(("refused", "That conversation cannot be written to"))
            }
            Err(error) => return Err(ClientMutationError::Store(error.into())),
        };
        record["effect"] = json!({ "task": task, "conversation": entry.id() });
        self.engine
            .store
            .put_record("client_mutation", record_id, device, record)
            .map_err(|error| ClientMutationError::Store(error.into()))?;
        Ok(("completed", "Sent"))
    }

    pub(crate) fn client_results(
        &self,
        id: &str,
    ) -> Result<Vec<ark_protocol::ResultSummary>, ClientResultError> {
        let Some(entry) = self.client_agent(id).map_err(ClientResultError::Store)? else {
            return self.client_session_results(id);
        };
        let mut summaries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let tasks = self
            .client_agent_tasks(&entry, thread_of_chat(&entry, id))
            .map_err(ClientResultError::Store)?;
        for task in tasks.iter().rev() {
            for output in &task.outputs {
                if summaries.len() >= CLIENT_RESULT_COUNT {
                    return Ok(summaries);
                }
                if !seen.insert(&output.id) {
                    continue;
                }
                let Some(artifact) = self
                    .engine
                    .store
                    .get_artifact(
                        &ProjectId(entry.agent.scope.clone()),
                        &ArtifactId(output.id.clone()),
                    )
                    .map_err(|error| ClientResultError::Store(error.into()))?
                else {
                    continue;
                };
                if artifact.meta["before"] == true
                    || !matches!(artifact.provenance, Provenance::Produced { .. })
                {
                    continue;
                }
                summaries.push(ark_protocol::ResultSummary {
                    id: artifact.id.as_str().to_string(),
                    title: artifact.name,
                    project: entry.project.name.clone(),
                    created_at: artifact
                        .created_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .map_err(|error| ClientResultError::Store(error.into()))?,
                    kind: artifact.kind.as_tag(),
                    byte_count: Some(artifact.size),
                    preview_text: None,
                    download_path: Some(format!(
                        "/client/v1/chats/{}/results/{}",
                        entry.id(),
                        artifact.id
                    )),
                });
            }
        }
        Ok(summaries)
    }

    pub(crate) fn client_result_file(
        &self,
        id: &str,
        result: &str,
        max_bytes: u64,
    ) -> Result<ClientResultFile, ClientResultError> {
        let Some(entry) = self.client_agent(id).map_err(ClientResultError::Store)? else {
            return self.client_session_result_file(id, result, max_bytes);
        };
        if !self
            .client_results(&entry.id())?
            .iter()
            .any(|artifact| artifact.id == result)
        {
            return Err(ClientResultError::ResultMissing);
        }
        self.client_artifact_file(
            &ProjectId(entry.agent.scope),
            &ArtifactId(result.to_string()),
            max_bytes,
        )
    }
}

/// The input of `message_agent`: the person's words for an agent's work in progress.
#[derive(serde::Deserialize)]
pub(crate) struct MessageInput {
    pub(crate) agent: String,
    pub(crate) text: String,
    pub(crate) thread: Option<String>,
    pub(crate) context: Option<String>,
    /// The window's id of this send, reused when the person sends it again. It tells a
    /// repeat apart on the computer the message crosses to.
    pub(crate) request_id: Option<String>,
}

/// Why a message is refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MessageRefusal {
    #[error("that is not a message: {0}")]
    Shape(#[from] serde_json::Error),
    #[error("a message needs an agent")]
    Agent,
    #[error("a message needs text")]
    Text,
    #[error("a conversation is named by its id")]
    Thread,
    #[error("message context exceeds its size limit")]
    Context,
    #[error("a bounded message request is required")]
    Request,
}

impl MessageInput {
    pub(crate) fn parse(input: &Value) -> Result<Self, MessageRefusal> {
        let message: Self = serde::Deserialize::deserialize(input)?;
        let id = |id: &Option<String>| {
            id.as_ref()
                .is_none_or(|id| !id.is_empty() && id.len() <= 128)
        };
        if message.agent.is_empty() {
            Err(MessageRefusal::Agent)
        } else if message.text.trim().is_empty() {
            Err(MessageRefusal::Text)
        } else if !id(&message.thread) {
            Err(MessageRefusal::Thread)
        } else if message
            .context
            .as_ref()
            .is_some_and(|c| c.len() > ark_runtime::steer::MAX_STEERING_CONTEXT)
        {
            Err(MessageRefusal::Context)
        } else if !id(&message.request_id) {
            Err(MessageRefusal::Request)
        } else {
            Ok(message)
        }
    }

    /// The message as a task of its own, for an agent on another computer: it has a request
    /// id, so it can cross (ADR 0170).
    pub(crate) fn into_task(self) -> Value {
        let mut task = serde_json::json!({ "objective": self.text });
        if let Some(thread) = self.thread {
            task["thread"] = thread.into();
        }
        if let Some(context) = self.context {
            task["context"] = context.into();
        }
        let request = self
            .request_id
            .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
        serde_json::json!({ "kind": "submit_task", "input": {
            "agent": self.agent, "request_id": request, "task": task,
        } })
    }
}

/// A session that is a person's own chat: not Work's.
pub(super) fn general(record: &SessionRecord) -> bool {
    record.work_item.is_none()
        && !record.execution_managed
        && record.execution_scope.is_none()
        && !record.background
}

impl Host {
    /// Every agent of every top-level project that has not ended, read from the store: no
    /// orchestrator is opened for them. Most recently changed first.
    pub(crate) fn all_agents(&self) -> anyhow::Result<Value> {
        let mut rows: Vec<(u64, Value)> = Vec::new();
        // The agents that ask the person something, per project: (project, agent).
        let mut asking_in: HashMap<String, HashSet<String>> = HashMap::new();
        let mut tasks_in: HashMap<String, Vec<TaskRecord>> = HashMap::new();
        for entry in self.client_agents()? {
            let agent = &entry.agent;
            if agent.state == AgentState::Terminated {
                continue;
            }
            let project = entry.project.id.as_str();
            // The agent a schedule made for itself is the schedule's, not a colleague.
            if !agent.is_colleague() {
                continue;
            }
            // The project's tasks, read once: who asks, and the person's own.
            if !tasks_in.contains_key(project) {
                let tasks = project_tasks(&self.engine, project)?;
                asking_in.insert(project.to_string(), asking_agents(&tasks));
                tasks_in.insert(project.to_string(), persons_own(project, tasks));
            }
            let asking = asking_in[project].contains(&agent.name);
            let preview = latest_thread_preview(&self.engine, agent, &tasks_in[project])?;
            // Its chats at work or waiting for the person, waiting first: read only for an agent
            // with work, so an idle store lists as fast as before.
            let mut live: Vec<AgentThread> = if agent.running.is_empty() && !asking {
                Vec::new()
            } else {
                agent_threads_with(&self.engine, agent, &tasks_in[project])?
                    .into_iter()
                    // A part has no row: its chat stands for it, and asks when it does.
                    .filter(|t| t.part_of.is_none())
                    .map(|mut t| {
                        t.asking |= t.parts.iter().any(|p| p.state == PartState::NeedsYou);
                        t
                    })
                    .filter(|t| {
                        t.running.is_some()
                            || t.asking
                            || t.parts.iter().any(|p| p.state == PartState::Working)
                    })
                    .collect()
            };
            live.sort_by_key(|t| !t.asking);
            let own_folder = self
                .engine
                .store
                .get_project(&ProjectId(agent.scope.clone()))?
                .and_then(|p| p.workspace);
            rows.push((
                agent.updated_ms,
                json!({
                    "project": entry.project.id,
                    "project_name": entry.project.name,
                    "name": agent.name,
                    "title": agent.spec.title,
                    "look": agent.spec.look,
                    "role": agent.spec.role,
                    "state": agent.state,
                    "asking": asking,
                    "running": agent.running,
                    "waiting": agent.running.iter().find_map(|t| self.waiting_of(t)),
                    "updated_ms": agent.updated_ms,
                    "preview": preview,
                    "program": agent.on_program(),
                    "model": agent.runs_on(),
                    "description": agent.spec.description,
                    "folder": own_folder.as_ref().or(entry.project.workspace.as_ref()),
                    "own_folder": own_folder.is_some(),
                    "live": live.iter().map(|t| json!({
                        "id": t.id,
                        "title": t.title,
                        "asking": t.asking,
                        "default": t.default,
                        "parts": t.parts,
                    })).collect::<Vec<_>>(),
                }),
            ));
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.0));
        Ok(Value::Array(rows.into_iter().map(|(_, row)| row).collect()))
    }

    /// The conversations of `agent` in the top-level `project`, read from the store.
    pub(crate) fn project_agent_conversations(
        &self,
        project: &str,
        agent: &str,
    ) -> anyhow::Result<Value> {
        let top = self
            .engine
            .store
            .get_project(&ProjectId(project.to_string()))?
            .filter(|p| p.parent.is_none())
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
        Ok(serde_json::to_value(agent_threads(
            &self.engine,
            top.id.as_str(),
            agent,
        )?)?)
    }

    /// The person's chats in every top-level project (no agent's, no Work's), newest first,
    /// as `sessions` lists them.
    pub(crate) fn general_sessions(&self) -> anyhow::Result<Value> {
        use ark_interact::interaction::project_sessions;
        let current = self.session_id();
        let working: Vec<String> = self
            .working()
            .iter()
            .filter_map(|w| w["session"].as_str().map(str::to_string))
            .collect();
        let mut rows = Vec::new();
        let mut models = HashMap::new();
        for project in self
            .engine
            .store
            .list_projects()?
            .into_iter()
            .filter(|p| p.parent.is_none())
        {
            let own: std::collections::HashSet<String> =
                Session::list(&self.engine, Some(&project.id))?
                    .into_iter()
                    .filter(general)
                    .map(|r| {
                        let id = r.id.as_str().to_string();
                        models.extend(r.model.map(|model| (id.clone(), model)));
                        id
                    })
                    .collect();
            rows.extend(
                project_sessions(&self.engine, project.id.as_str(), &current)?
                    .into_iter()
                    .filter(|row| own.contains(&row.id)),
            );
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.updated_at));
        let mut v = serde_json::to_value(rows)?;
        for row in v.as_array_mut().into_iter().flatten() {
            if let Some(model) = row["id"].as_str().and_then(|id| models.get(id)) {
                row["model"] = json!(model);
            }
            if row["id"]
                .as_str()
                .is_some_and(|id| working.iter().any(|w| w == id))
            {
                row["working"] = json!(true);
            }
        }
        Ok(v)
    }
}

/// The agents with a task that waits for the person's answer.
fn asking_agents(tasks: &[TaskRecord]) -> HashSet<String> {
    tasks
        .iter()
        .filter(|t| !t.state.is_final() && t.question.as_ref().is_some_and(|q| q.open()))
        .map(|t| t.owner.clone())
        .collect()
}

pub(crate) fn task_sender(task: &TaskRecord) -> &str {
    match &task.origin {
        Origin::External if task.opened => &task.owner,
        Origin::External => "You",
        Origin::Agent { agent, .. } => agent,
    }
}

pub(crate) fn task_display(task: &TaskRecord) -> &str {
    let word = state_view::task_run(task).word;
    match task.state {
        TaskState::Done => task.result.as_deref().unwrap_or(word),
        TaskState::Failed => task
            .stopped_early()
            .or(task.error.as_deref())
            .unwrap_or(word),
        _ => word,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_refused_for_what_it_lacks_and_keeps_its_id_as_a_task() {
        let refused = |input: Value| MessageInput::parse(&input).err().map(|e| e.to_string());
        let long = "x".repeat(ark_runtime::steer::MAX_STEERING_CONTEXT + 1);
        for (input, says) in [
            (
                serde_json::json!({ "agent": "", "text": "hi" }),
                "a message needs an agent",
            ),
            (
                serde_json::json!({ "agent": "a", "text": " " }),
                "a message needs text",
            ),
            (
                serde_json::json!({ "agent": "a", "text": "hi", "thread": "" }),
                "a conversation is named by its id",
            ),
            (
                serde_json::json!({ "agent": "a", "text": "hi", "context": long }),
                "message context exceeds its size limit",
            ),
            (
                serde_json::json!({ "agent": "a", "text": "hi", "request_id": "" }),
                "a bounded message request is required",
            ),
        ] {
            assert_eq!(refused(input).as_deref(), Some(says));
        }
        assert!(refused(serde_json::json!({ "agent": "a" })).is_some());
        let input = serde_json::json!({ "agent": "a", "text": "hi", "request_id": "r1" });
        let task = MessageInput::parse(&input).unwrap().into_task();
        assert_eq!(task["input"]["request_id"], "r1");
        assert_eq!(task["input"]["task"]["objective"], "hi");
    }

    fn task(owner: &str, state: &str, answered: bool) -> TaskRecord {
        let mut question = json!({"id":"q", "asked_ms":1, "request":{"action":"a", "summary":"s",
            "risk":ark_sdk::prelude::RiskTier::Observe, "input":{}, "class":"c", "preview":"p"}});
        if answered {
            question["answer"] =
                json!(ark_sdk::prelude::ark_runtime::approval::ApprovalDecision::AllowOnce);
        }
        serde_json::from_value(json!({
            "id":owner, "project":"p", "owner":owner, "objective":"o", "context":"",
            "origin":{"by":"agent", "agent":"lead", "task":"t0"}, "state":state, "created_ms":1,
            "budget":ark_interact::ark_orchestrate::Budget::default(),
            "usage":ark_interact::ark_orchestrate::Usage::default(), "model":"m", "question":question,
        }))
        .unwrap()
    }

    /// One read of the tasks serves the rows: a question in another agent's task still counts.
    #[test]
    fn an_agent_asks_while_a_task_of_any_origin_waits_for_an_answer() {
        let tasks = [
            task("asks", "running", false),
            task("ended", "done", false),
            task("answered", "running", true),
        ];
        assert_eq!(asking_agents(&tasks), HashSet::from(["asks".to_string()]));
    }
}
