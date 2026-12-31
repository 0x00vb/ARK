//! The client mutations that manage what the page already manages: rename, stop, delete an
//! agent, control a schedule, and files sent with a message. Each one calls the function the
//! page calls; nothing here keeps state of its own.

use ark_interact::{AgentChat, AgentCommand, AgentCommandCall, Reply};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

use ark_interact::ark_orchestrate::{AgentState, Due, OrchError, TaskState};
use ark_interact::state_view;
use ark_sdk::prelude::ark_files;

use super::agent_conversations::{thread_of_chat, AgentUnavailable, ClientAgent};
use super::*;

/// The most one upload part holds, decoded, and the most one upload holds.
pub(crate) const CLIENT_UPLOAD_PART_BYTES: u64 = 5 * 1024 * 1024;
pub(crate) const CLIENT_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;

pub(crate) enum ClientUploadError {
    TooLarge,
    Refused(anyhow::Error),
}

/// What a message with files sends.
pub(super) struct Attached {
    pub body: String,
    pub images: Vec<String>,
}

type Outcome = Result<(&'static str, &'static str), ClientMutationError>;

const SAME: (&str, &str) = ("no_longer_applicable", "It was already like that");

/// One project's board on one computer (`place` empty: this one), as `folder_board` lists it.
pub(crate) struct ClientBoard {
    pub project: String,
    pub project_name: String,
    pub place: String,
    pub view: Value,
}

/// One task as its board lists it, and where that board is (`place` empty: this computer).
pub(crate) struct ClientTask {
    pub project: String,
    pub project_name: String,
    pub place: String,
    pub item: Value,
}

/// The one thing a `task.change` asks: `{state: "done"|"open"}`, `{agent}` or `{due}`.
enum TaskAsk<'a> {
    Done,
    Open,
    Give(&'a str),
    /// A day or a time on one; empty clears it.
    Due(&'a str),
}

fn task_ask(input: &Value) -> Option<TaskAsk<'_>> {
    if let Some(due) = input.get("due") {
        let due = due.as_str()?;
        let read = due.is_empty() || Due::parse(due).is_some();
        return (read && input.as_object()?.len() == 1).then_some(TaskAsk::Due(due));
    }
    match (input["state"].as_str(), input["agent"].as_str()) {
        (Some("done"), None) => Some(TaskAsk::Done),
        (Some("open"), None) => Some(TaskAsk::Open),
        (None, Some(agent)) if !agent.is_empty() => Some(TaskAsk::Give(agent)),
        _ => None,
    }
}

/// What a `task.create` adds: `{title, due?}`.
fn new_task(input: &Value) -> Option<Value> {
    let fields = input.as_object()?;
    let mut task = json!({ "title": title_of(input)? });
    if let Some(due) = fields.get("due") {
        task["due"] = json!(due.as_str().filter(|due| Due::parse(due).is_some())?);
    }
    (fields.len() == task.as_object()?.len()).then_some(task)
}

const GONE: (&str, &str) = ("no_longer_applicable", "Nothing changed");
const AWAY: (&str, &str) = ("no_longer_applicable", "Its computer is not answering");

pub(super) fn is_client_op(operation: &str) -> bool {
    matches!(
        operation,
        "chat.rename"
            | "chat.stop"
            | "agent.rename"
            | "agent.delete"
            | "agent.restore"
            | "schedule.pause"
            | "schedule.resume"
            | "schedule.run"
            | "schedule.delete"
            | "agent.command"
            | "task.change"
    )
}

pub(super) fn valid_send(input: &Value) -> bool {
    input["body"].as_str().is_some_and(|body| {
        !body.trim().is_empty() || input["uploadId"].as_str().is_some_and(valid_upload_id)
    }) && (input["uploadId"].is_null() || input["uploadId"].as_str().is_some_and(valid_upload_id))
}

fn valid_upload_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The upload folder of one device's `id`: another device's same id is another folder.
fn device_upload(device: &str, id: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(format!("{device}\0{id}")));
    format!("c-{}", &digest[..40])
}

fn title_of(input: &Value) -> Option<&str> {
    input["title"].as_str().filter(|title| {
        !title.is_empty()
            && *title == title.trim()
            && title.chars().count() <= 120
            && !title.chars().any(char::is_control)
    })
}

fn command_of(input: &Value) -> Option<AgentCommand> {
    serde_json::from_value(input["command"].clone()).ok()
}

impl Host {
    pub(super) fn valid_client_op(&self, operation: &str, input: &Value) -> bool {
        match operation {
            "chat.rename" => title_of(input).is_some(),
            "chat.stop" => true,
            "task.change" => task_ask(input).is_some(),
            "task.create" => new_task(input).is_some(),
            "agent.command" => self.agent_conversations_enabled() && command_of(input).is_some(),
            "agent.rename" => self.agent_conversations_enabled() && title_of(input).is_some(),
            "agent.delete" | "agent.restore" => self.agent_conversations_enabled(),
            "schedule.pause" | "schedule.resume" | "schedule.run" | "schedule.delete" => {
                self.agent_conversations_enabled()
                    && input["schedule"].as_str().is_some_and(|v| !v.is_empty())
            }
            _ => false,
        }
    }

    pub(super) async fn apply_client_op(
        self: &Arc<Self>,
        request: &ark_protocol::MutationRequest,
    ) -> Outcome {
        let target = request.target.as_str();
        match request.operation.as_str() {
            "chat.rename" => self.client_rename_chat(target, &request.input).await,
            "chat.stop" => self.client_stop(target).await,
            "agent.rename" => self.client_rename_agent(target, &request.input).await,
            "agent.delete" => self.client_end_agent(target, "agent_end").await,
            "agent.restore" => self.client_end_agent(target, "agent_restore").await,
            "task.change" => self.client_change_task(target, &request.input).await,
            operation => {
                let op = operation.trim_start_matches("schedule.");
                self.client_schedule(target, op, &request.input).await
            }
        }
    }

    /// The agent a chat id names, `None` for a plain chat, an error for an agent that is gone.
    fn client_target_agent(
        &self,
        id: &str,
    ) -> Result<Result<Option<ClientAgent>, ()>, ClientMutationError> {
        match self.client_agent(id) {
            Ok(agent) => Ok(Ok(agent)),
            Err(error) if error.is::<AgentUnavailable>() => Ok(Err(())),
            Err(error) => Err(ClientMutationError::Store(error)),
        }
    }

    /// Every task the Tasks page lists, each once: each project's board here, and the one on each
    /// linked computer its agents are placed on. All are asked at once, and one that does not
    /// answer in the page's time is left out.
    /// Each project's board as the page lists it, one per computer that keeps part of it.
    pub(crate) async fn client_boards(self: &Arc<Self>) -> anyhow::Result<Vec<ClientBoard>> {
        let placed: BTreeSet<(String, String)> = self
            .placed_all()
            .into_iter()
            .filter(|p| p.record.state != AgentState::Terminated)
            .map(|p| (p.project, p.place))
            .collect();
        let projects = self.client_projects()?;
        let boards = projects.iter().flat_map(|(project, name)| {
            let linked = placed.iter().filter(move |(of, _)| of == project);
            std::iter::once("")
                .chain(linked.map(|(_, place)| place.as_str()))
                .map(move |place| async move {
                    let call = json!({ "project": project, "op": "list", "place": place });
                    Some(ClientBoard {
                        view: self.call("folder_board", call).await.ok()?,
                        project: project.clone(),
                        project_name: name.clone(),
                        place: place.to_string(),
                    })
                })
        });
        Ok(futures::future::join_all(boards)
            .await
            .into_iter()
            .flatten()
            .collect())
    }

    pub(crate) async fn client_tasks(self: &Arc<Self>) -> anyhow::Result<Vec<ClientTask>> {
        let mut seen = HashSet::new();
        let mut tasks = Vec::new();
        for board in self.client_boards().await? {
            for item in board.view["items"].as_array().into_iter().flatten() {
                if seen.insert(item["id"].to_string()) {
                    tasks.push(ClientTask {
                        project: board.project.clone(),
                        project_name: board.project_name.clone(),
                        place: board.place.clone(),
                        item: item.clone(),
                    });
                }
            }
        }
        Ok(tasks)
    }

    /// Who may take a task of `project`: an agent of that project, on the computer that keeps
    /// the task (`place`, empty for this one). `Some` says why not.
    fn client_cannot_take(
        &self,
        project: &str,
        place: &str,
        name: &str,
    ) -> Result<Option<&'static str>, ClientMutationError> {
        if !place.is_empty() {
            let there = self.placed_all().into_iter().any(|p| {
                p.project == project
                    && p.place == place
                    && p.record.name == name
                    && p.record.state != AgentState::Terminated
                    && p.record.is_colleague()
            });
            return Ok((!there)
                .then_some("That agent does not work where this task is. Choose another one."));
        }
        let agents = self.client_agents().map_err(ClientMutationError::Store)?;
        let mut named = agents
            .iter()
            .filter(|e| e.agent.name == name && e.agent.state != AgentState::Terminated)
            .filter(|e| e.agent.is_colleague())
            .peekable();
        if named.peek().is_none() {
            return Ok(Some("That agent is gone. Choose another one."));
        }
        Ok((!named.any(|e| e.project.id.as_str() == project))
            .then_some("That agent works in another project. Choose one of this project."))
    }

    /// `task.create`: a task on the project's own list, as the page adds one. It is kept on
    /// this computer.
    pub(super) async fn client_create_task(
        self: &Arc<Self>,
        project: &str,
        input: &Value,
        request: &str,
    ) -> Result<(&'static str, &'static str, Option<String>), ClientMutationError> {
        let mut task = new_task(input).ok_or(ClientMutationError::Unsupported)?;
        let projects = self.client_projects().map_err(ClientMutationError::Store)?;
        if !projects.iter().any(|(id, _)| id == project) {
            let gone = "That project is no longer available";
            return Ok(("no_longer_applicable", gone, None));
        }
        let board = |op: &str, input: Value| {
            let call = json!({ "project": project, "op": op, "input": input });
            self.call("folder_board", call)
        };
        let view = board("list", json!({}))
            .await
            .map_err(ClientMutationError::Store)?;
        let mut boards = view["boards"].as_array().into_iter().flatten();
        let list = match boards.find(|board| board["goal"] == crate::client::TASK_LIST) {
            Some(list) => list["id"].clone(),
            None => board("board_add", json!({ "goal": crate::client::TASK_LIST }))
                .await
                .map_err(ClientMutationError::Store)?["id"]
                .clone(),
        };
        task["board"] = list;
        // Once per mutation: one sent again because its receipt was not written adds nothing.
        let orchestrator = self
            .siblings
            .project_orchestrator(&ProjectId(project.to_string()))
            .map_err(ClientMutationError::Store)?;
        let title = task["title"].as_str().unwrap_or_default().to_string();
        let added = serde_json::from_value(task)
            .map_err(anyhow::Error::from)
            .and_then(|change| Ok(orchestrator.add_work_once(&title, change, request)?));
        match added {
            Ok(made) => Ok(("completed", "Task added", Some(made.id))),
            Err(error) => {
                tracing::info!(%error, "a client's task was not added");
                Ok(("refused", "That task could not be added", None))
            }
        }
    }

    /// `task.change`: the board's own change of one task, as the page makes it.
    async fn client_change_task(self: &Arc<Self>, target: &str, input: &Value) -> Outcome {
        let ask = task_ask(input).ok_or(ClientMutationError::Unsupported)?;
        let tasks = self
            .client_tasks()
            .await
            .map_err(ClientMutationError::Store)?;
        let Some(ClientTask {
            project,
            place,
            item,
            ..
        }) = tasks.into_iter().find(|task| task.item["id"] == target)
        else {
            return Ok((
                "no_longer_applicable",
                "That task is gone, or its computer is not answering.",
            ));
        };
        let done = item["state"] == "done";
        let state = |to: &str| {
            (
                "change",
                json!({ "item": target, "change": { "state": to } }),
            )
        };
        let (op, change) = match ask {
            TaskAsk::Done if done => return Ok(SAME),
            TaskAsk::Done => state("done"),
            TaskAsk::Open if !done => return Ok(SAME),
            TaskAsk::Open => state("todo"),
            TaskAsk::Due(due) => {
                if Due::parse(due) == item["due"].as_str().and_then(Due::parse) {
                    return Ok(SAME);
                }
                let change = json!({ "item": target, "change": { "due": due } });
                ("change", change)
            }
            TaskAsk::Give(agent) => {
                if let Some(why) = self.client_cannot_take(&project, &place, agent)? {
                    return Ok(("refused", why));
                }
                let live = matches!(item["status"].as_str(), Some("doing" | "ask"));
                if live && item["owner"] == agent {
                    return Ok(SAME);
                }
                // One to do on a later day changes hands and starts then, as on the page.
                let due = item["due"].as_str().and_then(Due::parse);
                match due.filter(|due| item["state"] == "todo" && due.ahead()) {
                    Some(due) => {
                        let mut change = json!({ "owner": agent });
                        if let Some(start) = due.start() {
                            change["due"] = json!(start);
                        }
                        ("change", json!({ "item": target, "change": change }))
                    }
                    None => ("give", json!({ "item": target, "agent": agent })),
                }
            }
        };
        let call = json!({ "project": project, "place": place, "op": op, "input": change });
        match self.call("folder_board", call).await {
            Ok(_) => Ok(("completed", "Saved")),
            Err(error) => {
                tracing::info!(%error, "a client's task change did not apply");
                let busy = matches!(error.downcast_ref(), Some(OrchError::InProgress(_)));
                Ok((
                    "refused",
                    if busy {
                        "An agent is working on it. Wait for it to finish, or stop it in its chat."
                    } else {
                        "That change did not apply. Refresh and try again."
                    },
                ))
            }
        }
    }

    async fn client_rename_chat(self: &Arc<Self>, target: &str, input: &Value) -> Outcome {
        const NAMED: (&str, &str) = ("refused", "This chat is named after its agent");
        if self.client_mirror_chat(target).is_some() {
            return Ok(NAMED);
        }
        match self.client_target_agent(target)? {
            Ok(Some(_)) => return Ok(NAMED),
            Ok(None) => {}
            Err(()) => return Ok(GONE),
        }
        let title = title_of(input).ok_or(ClientMutationError::Unsupported)?;
        let answer = if self.held_chat(target).is_some() {
            self.call("rename_session", json!({ "id": target, "title": title }))
                .await
        } else {
            if self
                .engine
                .store
                .get_session(target)
                .map_err(|error| ClientMutationError::Store(error.into()))?
                .is_none()
            {
                return Ok(GONE);
            }
            if self.conv_of(target).is_some_and(|conv| conv.is_running()) {
                return Ok(("refused", "Wait for this reply to finish"));
            }
            self.call("chat_rename", json!({ "session": target, "title": title }))
                .await
        };
        match answer {
            // Both renames above say that the chat changed.
            Ok(_) => Ok(("completed", "Renamed")),
            Err(error) => {
                tracing::info!(%error, "a client's rename did not apply");
                Ok(("refused", "That chat could not be renamed"))
            }
        }
    }

    async fn client_stop(self: &Arc<Self>, target: &str) -> Outcome {
        const IDLE: (&str, &str) = ("no_longer_applicable", "Nothing was running");
        const STOPPING: (&str, &str) = ("completed", "Stopping");
        const STOPPED: (&str, &str) = ("completed", "Stopped");
        if let Some((placed, chat)) = self.client_mirror_chat(target) {
            let thread = (!target.starts_with("agent:")).then_some(target);
            return match self.client_mirror_stop(&placed, &chat, thread).await {
                Ok(0) => Ok(IDLE),
                Ok(_) => Ok(STOPPED),
                Err(error) => {
                    tracing::info!(%error, place = %chat.place, "a stop did not reach its computer");
                    Ok(AWAY)
                }
            };
        }
        let entry = match self.client_target_agent(target)? {
            Ok(entry) => entry,
            Err(()) => return Ok(GONE),
        };
        let Some(entry) = entry else {
            let stop = if self.held_chat(target).is_some() {
                "cancel"
            } else if self.conv_of(target).is_some_and(|conv| conv.is_running()) {
                "chat_cancel"
            } else {
                return Ok(IDLE);
            };
            return match tokio::time::timeout(
                CANCEL_WAIT,
                self.call(stop, json!({ "session": target })),
            )
            .await
            {
                Ok(Ok(_)) => Ok(STOPPED),
                Ok(Err(error)) => {
                    tracing::info!(%error, "a client's stop did not apply");
                    Ok(IDLE)
                }
                Err(_) => Ok(STOPPING),
            };
        };
        let tasks = self
            .client_agent_tasks(&entry, thread_of_chat(&entry, target))
            .map_err(ClientMutationError::Store)?;
        let orchestrator = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(ClientMutationError::Store)?;
        let mut answer = IDLE;
        // Newest first: stopping the running task must not start the one queued behind it.
        let stops = tasks
            .iter()
            .rev()
            .filter(|task| state_view::task(task.state).live)
            .map(|task| self.stop_task(&orchestrator, &task.id));
        for stop in futures::future::join_all(stops).await {
            match stop {
                Some(Ok(())) if answer == IDLE => answer = STOPPED,
                Some(Ok(())) => {}
                Some(Err(error)) => tracing::info!(%error, "a task was not stopped"),
                None => answer = STOPPING,
            }
        }
        Ok(answer)
    }

    /// Stop the running work of one conversation of an agent on another computer.
    async fn client_mirror_stop(
        &self,
        placed: &placed::Placed,
        chat: &ark_interact::held::HeldChat,
        thread: Option<&str>,
    ) -> anyhow::Result<usize> {
        let graph = self
            .mirror_resource(
                chat,
                ResourceKind::Project,
                "",
                ResourceOperationKind::Graph,
                json!({}),
            )
            .await?;
        let mut stopped = 0;
        for task in graph["tasks"].as_array().into_iter().flatten().rev() {
            let state: Option<TaskState> = serde_json::from_value(task["state"].clone()).ok();
            let here = task["owner"] == placed.record.name.as_str()
                && match thread {
                    Some(thread) => task["thread"] == thread,
                    None => {
                        task["thread"].is_null()
                            || task["thread"].as_str() == placed.record.session.as_deref()
                    }
                };
            if here && state.is_some_and(|state| state_view::task(state).live) {
                self.mirror_resource(
                    chat,
                    ResourceKind::Project,
                    "",
                    ResourceOperationKind::CancelTask,
                    json!({ "task": task["task"] }),
                )
                .await?;
                stopped += 1;
            }
        }
        Ok(stopped)
    }

    /// `agent.command`: a `/` command the chat's computer runs; the text is its reply.
    pub(super) async fn client_agent_command(
        self: &Arc<Self>,
        target: &str,
        input: &Value,
    ) -> Result<(&'static str, String), ClientMutationError> {
        let command = command_of(input).ok_or(ClientMutationError::Unsupported)?;
        let gone = || (GONE.0, GONE.1.to_string());
        let chat_of = |thread: Option<&str>| {
            thread.map_or(AgentChat::First, |id| AgentChat::Id(id.to_string()))
        };
        let said = |reply: Reply| ("completed", reply.report.plain_text().trim().to_string());
        if let Some((placed, chat)) = self.client_mirror_chat(target) {
            if self.unreachable(&chat).is_some() {
                return Ok((AWAY.0, AWAY.1.to_string()));
            }
            let call = AgentCommandCall {
                agent: placed.record.name.clone(),
                chat: chat_of((!target.starts_with("agent:")).then_some(target)),
                command,
            };
            let call = serde_json::to_value(call).map_err(anyhow::Error::from);
            let call = call.map_err(ClientMutationError::Store)?;
            let reply = self
                .mirror_resource(
                    &chat,
                    ResourceKind::Project,
                    "",
                    ResourceOperationKind::AgentCommand,
                    call,
                )
                .await
                .and_then(|value| Ok(serde_json::from_value::<Reply>(value)?));
            return Ok(match reply {
                Ok(reply) => said(reply),
                Err(error) => ("refused", error.to_string()),
            });
        }
        let entry = match self.client_target_agent(target)? {
            Ok(Some(entry)) if entry.agent.state != AgentState::Terminated => entry,
            Ok(None)
                if self
                    .engine
                    .store
                    .get_session(target)
                    .ok()
                    .flatten()
                    .is_some() =>
            {
                return Ok(("refused", "This chat has no agent.".to_string()));
            }
            _ => return Ok(gone()),
        };
        let orchestrator = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(ClientMutationError::Store)?;
        let call = AgentCommandCall {
            agent: entry.agent.name.clone(),
            chat: chat_of(thread_of_chat(&entry, target)),
            command,
        };
        let reply = self
            .command_in_chat(&orchestrator, call)
            .await
            .map_err(ClientMutationError::Store)?;
        Ok(match reply {
            Ok(reply) => said(reply),
            Err(why) => ("refused", why.to_string()),
        })
    }

    async fn client_rename_agent(self: &Arc<Self>, target: &str, input: &Value) -> Outcome {
        let title = title_of(input).ok_or(ClientMutationError::Unsupported)?;
        if let Some((placed, chat)) = self.client_mirror_chat(target) {
            return match self.placed_retitle(&placed, title).await {
                Ok(()) => {
                    self.emit(json!({ "kind": "sessions", "session": target }));
                    Ok(("completed", "Renamed"))
                }
                Err(error) => {
                    tracing::info!(%error, place = %chat.place, "a rename did not reach its computer");
                    Ok(AWAY)
                }
            };
        }
        let Ok(Some(entry)) = self.client_target_agent(target)? else {
            return Ok(GONE);
        };
        if entry.agent.state == AgentState::Terminated {
            return Ok(GONE);
        }
        let orchestrator = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(ClientMutationError::Store)?;
        let mut spec = entry.agent.spec.clone();
        spec.title = title.to_string();
        self.control_on(&orchestrator, Control::Spawn(Box::new(spec)))
            .await
            .map_err(ClientMutationError::Store)?;
        self.emit(json!({ "kind": "sessions", "session": entry.id() }));
        Ok(("completed", "Renamed"))
    }

    /// `agent_end` or its undo, `agent_restore`: what the page's Delete and Undo call.
    async fn client_end_agent(self: &Arc<Self>, target: &str, method: &'static str) -> Outcome {
        let Some((project, name)) = target
            .strip_prefix("agent:")
            .and_then(|rest| rest.split_once(':'))
        else {
            return Ok(GONE);
        };
        let project = match self.client_mirror_chat(target) {
            Some((placed, _)) => placed.project,
            None => project.to_string(),
        };
        let done = if method == "agent_end" {
            "Deleted"
        } else {
            "Restored"
        };
        match self
            .call(method, json!({ "project": project, "agent": name }))
            .await
        {
            Ok(_) => {
                self.emit(json!({ "kind": "sessions", "session": target }));
                Ok(("completed", done))
            }
            Err(error)
                if error
                    .chain()
                    .any(|cause| cause.is::<ark_store::StoreError>()) =>
            {
                Err(ClientMutationError::Store(error))
            }
            Err(error) => {
                tracing::info!(%error, "an agent change was no longer applicable");
                Ok(GONE)
            }
        }
    }

    /// `target` is the agent's chat; the schedule must be one that chat lists.
    async fn client_schedule(self: &Arc<Self>, target: &str, op: &str, input: &Value) -> Outcome {
        const DONE: (&str, &str) = ("completed", "Done");
        let schedule = input["schedule"].as_str().unwrap_or_default();
        let params = if let Some((placed, _)) = self.client_mirror_chat(target) {
            json!({ "project": placed.project, "place": placed.place })
        } else {
            let Ok(Some(entry)) = self.client_target_agent(target)? else {
                return Ok(GONE);
            };
            let listed = self
                .client_agent_schedules(&entry)
                .map_err(ClientMutationError::Store)?;
            if !listed.iter().any(|row| row.id == schedule) {
                return Ok(("no_longer_applicable", "That schedule is gone"));
            }
            json!({ "project": entry.project.id.as_str() })
        };
        let mut params = params;
        params["op"] = json!(op);
        params["input"] = json!({ "schedule": schedule });
        match self.call("folder_schedule", params).await {
            Ok(_) => {
                self.emit(json!({ "kind": "sessions", "session": target }));
                Ok(DONE)
            }
            Err(error) => {
                tracing::info!(%error, "a schedule change did not apply");
                Ok(GONE)
            }
        }
    }

    /// Stage parts of the files a device will send with a message (`crate::upload`).
    pub(crate) fn client_upload(
        &self,
        device: &str,
        request: ark_protocol::UploadRequest,
    ) -> Result<u64, ClientUploadError> {
        let refused = |why: &str| ClientUploadError::Refused(anyhow::anyhow!("{why}"));
        if !valid_upload_id(&request.upload_id) {
            return Err(refused("an upload id is 8 to 64 letters, digits or `-`"));
        }
        let store = self.engine.store.root();
        let id = device_upload(device, &request.upload_id);
        if request.cancel {
            crate::upload::cancel(store, &id).map_err(ClientUploadError::Refused)?;
            return Ok(0);
        }
        let dir = store.join("uploads").join(&id);
        let mut sizes: HashMap<String, u64> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                Some((
                    entry.file_name().into_string().ok()?,
                    entry.metadata().ok()?.len(),
                ))
            })
            .collect();
        let mut call = 0u64;
        for part in &request.parts {
            let name = part.path.as_str();
            if name != name.trim() || name.starts_with('.') || name.contains(['/', '\\']) {
                return Err(refused("a file name has no folders"));
            }
            // Base64 is four characters for three bytes; padding only lowers the true size.
            let bytes = (part.data.len() as u64 / 4) * 3;
            call += bytes;
            let end = part.offset.saturating_add(bytes.saturating_sub(2));
            let size = sizes.entry(name.to_string()).or_default();
            *size = (*size).max(end);
        }
        if call > CLIENT_UPLOAD_PART_BYTES + 2 || sizes.values().sum::<u64>() > CLIENT_UPLOAD_BYTES
        {
            return Err(ClientUploadError::TooLarge);
        }
        let parts = serde_json::to_value(&request.parts)
            .map_err(|error| ClientUploadError::Refused(error.into()))?;
        let answer = crate::upload::put(store, &id, &parts).map_err(ClientUploadError::Refused)?;
        Ok(answer["written"].as_u64().unwrap_or(0))
    }

    /// Move a device's staged files into the project folder `root`, as a drop on the page's
    /// chat does: pictures the model can see go with the message, other files are named in it.
    pub(super) fn client_attach(
        &self,
        device: &str,
        upload: &str,
        project: &ProjectId,
        root: PathBuf,
        typed: &str,
    ) -> Result<Attached, &'static str> {
        let id = device_upload(device, upload);
        let answer = crate::upload::add(self.engine.store.root(), &id, &root).map_err(|error| {
            tracing::info!(%error, "a client's files were not added");
            "Those files are gone. Attach them again"
        })?;
        let added: Vec<String> = serde_json::from_value(answer["added"].clone())
            .map_err(|_| "Those files are gone. Attach them again")?;
        self.files_changed(project, &added);
        let mut images = Vec::new();
        let mut named = Vec::new();
        let mut total = 0;
        for path in added {
            let size = std::fs::metadata(root.join(&path)).map_or(0, |m| m.len() as usize);
            let picture = images.len() < ark_files::MAX_IMAGES
                && size <= ark_files::MAX_IMAGE_BYTES
                && total + size <= ark_files::MAX_IMAGES_BYTES
                && ark_files::images(&root, std::slice::from_ref(&path)).is_ok();
            if picture {
                total += size;
                images.push(path);
            } else {
                named.push(path);
            }
        }
        let mut body = typed.trim().to_string();
        if body.is_empty() {
            body = images.join(", ");
        }
        if !named.is_empty() {
            let line = format!("Added to the project: {}", named.join(", "));
            body = if body.is_empty() {
                line
            } else {
                format!("{body}\n{line}")
            };
        }
        Ok(Attached { body, images })
    }
}
