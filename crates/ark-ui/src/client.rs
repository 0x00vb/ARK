//! Adapter from ARK's shared interaction meanings to external client protocol v1.

use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{json, Value};
use std::cmp::Reverse;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::host::agent_conversations::{
    chat_tasks, task_display, task_sender, thread_of_chat, ClientAgent,
};
use crate::host::{ClientBoard, Host};
use crate::resource::{ResourceOperation, ResourceOperationKind};
use ark_interact::ark_orchestrate::plan_usage::PlanUsage;
use ark_interact::ark_orchestrate::{
    agent_threads, agent_threads_with, persons_own, project_tasks, stored_turn_chat, AgentState,
    AgentThread, OrchError, Origin, TaskRecord, TaskState,
};
use ark_protocol::{PlanUsagePlan, PlanUsageShare, PlanUsageSnapshot, PlanUsageWindow};
use ark_sdk::prelude::ark_core::ProjectId;

/// What one request has read of the tasks: each project's once, for all its agents. It ends with
/// the request, so it is never stale.
#[derive(Default)]
struct Read {
    projects: Projects,
    /// Each agent's chats, by the agent's id.
    chats: HashMap<String, Vec<AgentThread>>,
}

type Projects = HashMap<String, ProjectTasks>;

struct ProjectTasks {
    all: Vec<TaskRecord>,
    /// [`persons_own`] of them: what an agent's chats are listed from.
    persons: Vec<TaskRecord>,
}

fn tasks_of<'a>(
    host: &Host,
    projects: &'a mut Projects,
    project: &str,
) -> Result<&'a ProjectTasks, OrchError> {
    Ok(match projects.entry(project.to_string()) {
        Entry::Occupied(read) => read.into_mut(),
        Entry::Vacant(unread) => {
            let all = project_tasks(host.engine_for_client(), project)?;
            let persons = persons_own(project, all.clone());
            unread.insert(ProjectTasks { all, persons })
        }
    })
}

fn threads_of(
    host: &Host,
    projects: &mut Projects,
    entry: &ClientAgent,
) -> Result<Vec<AgentThread>, OrchError> {
    let tasks = tasks_of(host, projects, entry.project.id.as_str())?;
    agent_threads_with(host.engine_for_client(), &entry.agent, &tasks.persons)
}

/// The plan report as the phone reads it.
pub(crate) fn plan_usage_snapshot(report: PlanUsage) -> PlanUsageSnapshot {
    let plans = report.plans.into_iter().map(|plan| PlanUsagePlan {
        account: plan.account,
        name: plan.name,
        reported_ms: plan.reported_ms,
        windows: plan
            .windows
            .into_iter()
            .map(|w| PlanUsageWindow {
                bucket: w.window.bucket,
                minutes: w.window.minutes,
                used_percent: w.window.used_percent,
                resets_at: w.window.resets_at,
                runs_out: w.runs_out,
            })
            .collect(),
        uses: plan
            .uses
            .into_iter()
            .map(|u| PlanUsageShare {
                agent: u.agent,
                model: u.model,
                day: u.day,
                share: u.share,
            })
            .collect(),
    });
    PlanUsageSnapshot {
        today: report.today,
        plans: plans.collect(),
    }
}

pub(crate) async fn home(host: &Arc<Host>) -> anyhow::Result<Value> {
    let hello = host.call("hello", json!({})).await?;
    let attention = host.call("attention_all", json!({})).await?;
    let agents = host.client_agents()?;
    let mut read = Read::default();
    let sessions = all_chats(host, &agents, &mut read.projects).await?;
    let working = host.call("working", json!({})).await?;

    let mut needs = Vec::new();
    let mut recent = Vec::new();
    for item in attention["items"].as_array().into_iter().flatten() {
        match item["kind"].as_str().unwrap_or("") {
            "question" => {
                let mut row = attention_item(item);
                if let Some(chat) = question_chat(host, &agents, &mut read, item)? {
                    row["chatId"] = json!(chat);
                }
                needs.push(row);
            }
            "finished" | "failed" => recent.push(result_item(item)),
            _ => {}
        }
    }

    let mut active = working
        .as_array()
        .into_iter()
        .flatten()
        .map(working_item)
        .collect::<Vec<_>>();
    for entry in agents.iter().filter(|entry| entry.agent.is_colleague()) {
        let tasks = tasks_of(host, &mut read.projects, entry.project.id.as_str())?;
        for task in chat_tasks(entry, None, &tasks.all)?
            .into_iter()
            .filter(|task| !task.state.is_final() && task.state != TaskState::Suspended)
        {
            // The phone has no field to tick from, so its step says the minutes so far.
            let step = host.waiting_of(&task.id).map(|w| {
                let words = w["words"].as_str().unwrap_or_default();
                let Some(since) = w["since_ms"].as_i64() else {
                    return words.to_string();
                };
                let min = (OffsetDateTime::now_utc().unix_timestamp() - since / 1000) / 60;
                format!("{words}, {} min", min.max(0))
            });
            active.push(
                json!({ "id": task.id, "title": task.objective, "step": step.or_else(|| host.waits_of(task)).as_deref().unwrap_or(task_display(task)),
                "teammate": entry.agent.name, "computer": "This computer", "elapsedSeconds": 0,
                "phase": "working", "chatId": entry.id() }),
            );
        }
    }
    Ok(json!({
        "sequence": decimal(hello["seq"].as_u64().unwrap_or(0)),
        "attention": needs,
        "working": active,
        "recent": recent,
        "mostRecentChat": sessions.first(),
    }))
}

/// At most this many tasks go to the phone.
const TASKS: usize = 200;

/// Every project's tasks, as the page lists them (`client_tasks`): open ones first, in the
/// board's order, then done ones, latest first.
pub(crate) async fn tasks(host: &Arc<Host>) -> anyhow::Result<Value> {
    let (mut open, mut done) = (Vec::new(), Vec::new());
    for task in host.client_tasks().await? {
        let row = task_row(&task.project, &task.project_name, &task.item);
        if task.item["state"] == "done" {
            done.push(row);
        } else {
            open.push(row);
        }
    }
    done.sort_by_key(|row| Reverse(row["updatedMs"].as_u64()));
    open.extend(done);
    open.truncate(TASKS);
    Ok(json!({ "items": open }))
}

/// One board item as a phone's task.
fn task_row(project: &str, project_name: &str, item: &Value) -> Value {
    // An older computer sends no status.
    let status = item.get("status").unwrap_or(&item["state"]);
    json!({
        "id": item["id"], "projectId": project, "project": project_name,
        "title": item["title"], "note": item["note"].as_str().unwrap_or_default(),
        "status": status, "owner": item["owner"], "blocked": item["blocked"],
        "due": item["due"], "updatedMs": item["updated_ms"],
    })
}

/// The board the page keeps loose tasks in: it is not a note.
pub(crate) const TASK_LIST: &str = "Tasks";

/// Every note as the Notes page has it, newest first: a board's page, its tasks and what the
/// person decided on them. A note named like a file that holds keys stays on its computer.
pub(crate) async fn notes(host: &Arc<Host>) -> anyhow::Result<Vec<Value>> {
    Ok(notes_of(&host.client_boards().await?))
}

/// The list's row of a note: without its page.
pub(crate) fn note_row(mut note: Value) -> Value {
    if let Some(fields) = note.as_object_mut() {
        for page in ["body", "note", "tasks", "decisions"] {
            fields.remove(page);
        }
    }
    note
}

fn notes_of(boards: &[ClientBoard]) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut notes = Vec::new();
    for part in boards {
        for board in part.view["boards"].as_array().into_iter().flatten() {
            let title = board["goal"].as_str().unwrap_or_default();
            if title == TASK_LIST
                || crate::copy::holds_keys(title)
                || !seen.insert(board["id"].to_string())
            {
                continue;
            }
            let (mut tasks, mut decisions) = (Vec::new(), Vec::new());
            let items = part.view["items"].as_array().into_iter().flatten();
            for item in items.filter(|item| item["board"] == board["id"]) {
                tasks.push(task_row(&part.project, &part.project_name, item));
                let runs = item["tasks"].as_array().into_iter().flatten();
                for run in runs.filter_map(|id| id.as_str()) {
                    let run = &part.view["tasks"][run];
                    let question = &run["question"];
                    if !question["answer"].is_null() {
                        decisions.push(json!({
                            "taskId": item["id"],
                            "title": question["title"].as_str()
                                .or(question["line"].as_str())
                                .unwrap_or(item["title"].as_str().unwrap_or_default()),
                            "answer": answered(question),
                            "teammate": run["owner"],
                        }));
                    }
                }
            }
            let done = tasks.iter().filter(|t| t["status"] == "done").count();
            let mut note = json!({
                "id": board["id"], "projectId": part.project, "project": part.project_name,
                "title": title, "folder": board["folder"].as_str().unwrap_or_default(),
                "done": done, "total": tasks.len(), "createdMs": board["created_ms"],
                "body": board["body"].as_str().unwrap_or_default(),
                "tasks": tasks, "decisions": decisions,
            });
            // A linked computer's page is not held to this one's limit on writing.
            if note["body"]
                .as_str()
                .is_some_and(|body| body.len() as u64 > VERSION_BYTES)
            {
                note["body"] = json!("");
                note["note"] = json!("Too large to show here.");
            }
            notes.push(note);
        }
    }
    notes.sort_by_key(|note| std::cmp::Reverse(note["createdMs"].as_u64()));
    notes
}

/// An answer in the page's words (`answered` in `notes.js`).
fn answered(question: &Value) -> &str {
    let answer = &question["answer"];
    let decision = answer.as_str().or(answer["decision"].as_str());
    question["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|choice| choice["decision"].as_str() == decision)
        .and_then(|choice| choice["label"].as_str())
        .unwrap_or(if decision == Some("deny") {
            "No"
        } else {
            "Yes"
        })
}

#[cfg(test)]
mod note_tests {
    use super::*;

    #[test]
    fn a_note_counts_its_done_tasks_and_says_what_was_decided() {
        let view = json!({
            "boards": [
                { "id": "b-1", "goal": "Launch", "created_ms": 1 },
                { "id": "b-2", "goal": "Tasks", "created_ms": 2 },
            ],
            "items": [
                { "id": "w-1", "board": "b-1", "title": "Publish", "state": "done", "tasks": ["t-1"] },
                { "id": "w-2", "board": "b-1", "title": "Tell", "state": "todo" },
            ],
            "tasks": { "t-1": { "owner": "writer", "question": { "answer": "deny" } } },
        });
        let notes = notes_of(&[ClientBoard {
            project: "p-1".into(),
            project_name: "Website".into(),
            place: String::new(),
            view,
        }]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(
            (&notes[0]["done"], &notes[0]["total"]),
            (&json!(1), &json!(2))
        );
        assert_eq!(
            notes[0]["decisions"],
            json!([{ "taskId": "w-1", "title": "Publish", "answer": "No", "teammate": "writer" }])
        );
    }
}

/// At most this many items of finished work go to the phone.
const DONE: usize = 100;

/// What each agent did, as Desktop's list (ADR 0183), newest first. A linked computer too old to
/// say what its work left is left out.
pub(crate) async fn done(host: &Arc<Host>) -> anyhow::Result<Value> {
    let attention = host.call("attention_all", json!({ "done": true })).await?;
    let agents = host.client_agents()?;
    let mut items = attention["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["done"].is_object())
        .collect::<Vec<_>>();
    items.sort_by_key(|item| Reverse(item["at_ms"].as_u64()));
    let mut read = Read::default();
    let items = items
        .into_iter()
        .take(DONE)
        .map(|item| done_item(item, done_chat(host, &agents, &mut read, item)))
        .collect::<Vec<_>>();
    Ok(json!({ "items": items }))
}

/// The chat of a finished item. None for one on a linked computer.
fn done_chat(host: &Host, agents: &[ClientAgent], read: &mut Read, item: &Value) -> Option<String> {
    if !item["runtime"].is_null() {
        return None;
    }
    let (project, agent) = (item["project"].as_str()?, item["agent"].as_str()?);
    agent_chat(
        host,
        agents,
        read,
        project,
        agent,
        item["done"]["chat"].as_str(),
    )
}

/// The chat a question waits in: its task's. None for one on a linked computer, or of no task.
fn question_chat(
    host: &Host,
    agents: &[ClientAgent],
    read: &mut Read,
    item: &Value,
) -> anyhow::Result<Option<String>> {
    if !item["runtime"].is_null() {
        return Ok(None);
    }
    let store = &host.engine_for_client().store;
    let Some(id) = item["task"].as_str() else {
        return Ok(None);
    };
    let Some(record) = store.get_record("orch_task", id)? else {
        return Ok(None);
    };
    let task: TaskRecord = serde_json::from_value(record)?;
    let chat = stored_turn_chat(store, &task);
    Ok(agent_chat(
        host,
        agents,
        read,
        &task.project,
        &task.owner,
        chat.as_deref(),
    ))
}

/// An agent's chat as the phone opens it: the agent's own id for its default one, else the
/// thread's. None for one that is gone.
fn agent_chat(
    host: &Host,
    agents: &[ClientAgent],
    read: &mut Read,
    project: &str,
    agent: &str,
    chat: Option<&str>,
) -> Option<String> {
    let entry = agents
        .iter()
        .find(|entry| entry.project.id.as_str() == project && entry.agent.name == agent)?;
    if entry.agent.state == AgentState::Terminated || !entry.agent.is_colleague() {
        return None;
    }
    let Some(thread) = chat.and_then(|chat| thread_of_chat(entry, chat)) else {
        return Some(entry.id());
    };
    read.chats
        .entry(entry.id())
        .or_insert_with(|| threads_of(host, &mut read.projects, entry).unwrap_or_default())
        .iter()
        .any(|t| t.id == thread && !t.default)
        .then(|| thread.to_string())
}

fn done_item(item: &Value, chat: Option<String>) -> Value {
    let done = &item["done"];
    json!({
        "id": text_id(&item["id"]),
        "kind": item["kind"],
        "title": item["title"].as_str().unwrap_or("Result"),
        "agent": item["who"].as_str().or_else(|| item["agent"].as_str()),
        // `place` is the project's name, then the chat or the agent.
        "project": item["place"].as_str().and_then(|p| p.split(" · ").next()).unwrap_or("ARK"),
        "computer": item["runtime"].as_str().unwrap_or("This computer"),
        "said": done["said"].as_str().unwrap_or(""),
        "files": done["files"].as_array().cloned().unwrap_or_default(),
        "moreFiles": done["more_files"].as_u64().unwrap_or(0),
        "chatId": chat,
        "ranMs": done["ran_ms"].as_u64().unwrap_or(0),
        "endedMs": item["at_ms"].as_u64().unwrap_or(0),
        "seen": done["seen"].as_bool().unwrap_or(false),
    })
}

pub(crate) async fn chats(host: &Arc<Host>) -> anyhow::Result<Value> {
    let hello = host.call("hello", json!({})).await?;
    let agents = host.client_agents()?;
    let chats = all_chats(host, &agents, &mut Projects::new()).await?;
    Ok(json!({ "sequence": decimal(hello["seq"].as_u64().unwrap_or(0)), "chats": chats }))
}

async fn all_chats(
    host: &Arc<Host>,
    agents: &[ClientAgent],
    projects: &mut Projects,
) -> anyhow::Result<Vec<Value>> {
    let scopes: std::collections::HashSet<&str> = agents
        .iter()
        .map(|entry| entry.agent.scope.as_str())
        .collect();
    let sessions = host.call("sessions", json!({ "all": true })).await?;
    let mut internal = host.client_internal_execution_sessions()?;
    // The chat that only stands for another computer's project (ADR 0139) is no chat.
    internal.extend(host.client_mirror_sessions());
    let mut rows = sessions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            !row["project"]
                .as_str()
                .is_some_and(|project| scopes.contains(project))
                && !row["id"].as_str().is_some_and(|id| internal.contains(id))
                // With agents, a chat of none where nobody said anything is a leftover: an older
                // version stored one at every start.
                && (agents.is_empty() || row["turns"].as_u64() != Some(0) || row["working"] == true)
        })
        .map(chat_item)
        .collect::<Vec<_>>();
    // An agent a schedule made for itself is no chat of the person's; its own chats stay out
    // of the plain chats above too.
    let listed = |entry: &&ClientAgent| {
        entry.agent.state != AgentState::Terminated && entry.agent.is_colleague()
    };
    rows.extend(agents.iter().filter(listed).map(agent_item));
    for entry in agents.iter().filter(listed) {
        let threads = match threads_of(host, projects, entry) {
            Ok(threads) => threads,
            Err(error) => {
                tracing::warn!(project = %entry.project.id, agent = %entry.agent.name, %error, "skipping the chats of an agent");
                continue;
            }
        };
        for thread in threads.iter().filter(|thread| !thread.default) {
            match thread_item(entry, thread) {
                Ok(row) => rows.push(row),
                Err(error) => {
                    tracing::warn!(project = %entry.project.id, agent = %entry.agent.name, %error, "skipping a chat that has no readable time")
                }
            }
        }
    }
    newest_first(&mut rows, "updatedAt");
    Ok(rows)
}

/// Newest first by the RFC 3339 time under `key`, rows without one last. Compared as instants:
/// as text, a time with its last zeros cut sorts after a later one.
pub(crate) fn newest_first(rows: &mut [Value], key: &str) {
    rows.sort_by_cached_key(|row| {
        let at = row[key].as_str();
        Reverse(at.and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok()))
    });
}

fn agent_item(entry: &ClientAgent) -> Value {
    let title = if entry.agent.spec.title.is_empty() {
        &entry.agent.name
    } else {
        &entry.agent.spec.title
    };
    let preview = if entry.agent.spec.description.is_empty() {
        &entry.agent.spec.role
    } else {
        &entry.agent.spec.description
    };
    json!({ "id": entry.id(), "title": title, "project": entry.project.name,
        "computer": "This computer", "updatedAt": rfc3339(entry.agent.updated_ms.max(entry.agent.created_ms)),
        "preview": preview, "participants": [entry.agent.name], "unread": false,
        "agent": { "name": entry.agent.name, "role": entry.agent.spec.role } })
}

fn thread_item(entry: &ClientAgent, thread: &AgentThread) -> Result<Value, time::error::Format> {
    let mut item = agent_item(entry);
    item["id"] = json!(thread.id);
    item["title"] = json!(thread.title);
    item["updatedAt"] = json!(thread.updated_at.format(&Rfc3339)?);
    item["preview"] = json!(thread.title);
    Ok(item)
}

/// Whether a `chat_read` ends in a turn the window draws Continue for, with nothing running.
fn can_continue(read: &Value) -> bool {
    let last = read["transcript"].as_array().and_then(|turns| turns.last());
    read["running"].is_null() && last.is_some_and(|turn| turn["resume"] == true)
}

async fn agent_conversation(
    host: &Arc<Host>,
    entry: ClientAgent,
    thread: Option<&str>,
) -> anyhow::Result<Value> {
    let tasks = host.client_agent_tasks(&entry, thread)?;
    let schedules = host.client_agent_schedules(&entry)?;
    let model = host.client_agent_model(&entry).await;
    let messages = conversation_messages(&entry.agent.name, &tasks);
    let attention = host.call("attention_all", json!({})).await?;
    let task_ids: std::collections::HashSet<&str> =
        tasks.iter().map(|task| task.id.as_str()).collect();
    let approvals = attention["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["kind"] == "question"
                && item["runtime"].is_null()
                && item["project"] == entry.project.id.as_str()
                && item["agent"] == entry.agent.name
                && item["task"]
                    .as_str()
                    .is_some_and(|id| task_ids.contains(id))
        })
        .map(attention_item)
        .collect::<Vec<_>>();
    let mut chat = match thread {
        Some(id) => match agent_threads(
            host.engine_for_client(),
            entry.project.id.as_str(),
            &entry.agent.name,
        )?
        .iter()
        .find(|row| row.id == id)
        {
            Some(row) => thread_item(&entry, row)?,
            None => agent_item(&entry),
        },
        None => agent_item(&entry),
    };
    chat["agent"]["schedules"] = json!(schedules);
    let active = tasks.iter().find(|task| !task.state.is_final());
    // A task of the person's that stopped is not in the chat's own transcript.
    let stopped = active.is_none()
        && tasks
            .iter()
            .max_by_key(|task| task.created_ms)
            .is_some_and(|task| {
                task.goes_on() && task.schedule.is_none() && matches!(task.origin, Origin::External)
            });
    let goes_on = match thread.or(entry.agent.session.as_deref()) {
        Some(session) if active.is_none() => host
            .call("chat_read", json!({ "session": session, "limit": 1 }))
            .await
            .is_ok_and(|read| can_continue(&read)),
        _ => false,
    };
    // Words that cannot be read leave the chat readable without them.
    let turns = host.client_turns(&entry, &tasks).unwrap_or_else(|error| {
        tracing::warn!(%error, "could not read the turns of an agent's chat");
        Vec::new()
    });
    let mut body = json!({ "chat": chat, "model": model, "messages": messages, "approvals": approvals,
        "results": host.client_results(&entry.id()).map_err(|error| anyhow::anyhow!("could not read results: {error:?}"))?,
        "activeTurnId": active.map(|task| &task.id), "canContinue": stopped || goes_on });
    if !turns.is_empty() {
        body["turns"] = json!(turns);
    }
    Ok(body)
}

/// No chat or agent here has the id that was asked for.
#[derive(Debug)]
pub(crate) struct ChatMissing;

impl std::fmt::Display for ChatMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("that chat no longer exists")
    }
}

impl std::error::Error for ChatMissing {}

/// Whether `error` says the id names nothing, rather than that reading it failed.
pub(crate) fn is_missing(error: &anyhow::Error) -> bool {
    error.is::<ChatMissing>() || error.is::<crate::host::agent_conversations::AgentUnavailable>()
}

pub(crate) async fn conversation(host: &Arc<Host>, id: &str) -> anyhow::Result<Value> {
    if let Some(entry) = host.client_agent(id)? {
        let thread = thread_of_chat(&entry, id).map(str::to_string);
        let mut conversation = agent_conversation(host, entry, thread.as_deref()).await?;
        conversation["chat"]["id"] = json!(id);
        return Ok(conversation);
    }

    let sessions = host.call("sessions", json!({ "all": true })).await?;
    let chat = sessions
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"] == id)
        .map(chat_item)
        .ok_or(ChatMissing)?;
    let read = host
        .call("chat_read", json!({ "session": id, "limit": 50 }))
        .await?;
    let model = host
        .client_conversation_model(
            id,
            read["summary"]["model"]
                .as_str()
                .unwrap_or("Current model")
                .to_string(),
            read["running"].is_null(),
        )
        .await?;
    let at = chat["updatedAt"].as_str().unwrap_or("").to_string();
    let messages = turn_messages(id, &at, &read["transcript"]);
    let mut approvals = read["approvals"]
        .as_array()
        .into_iter()
        .flatten()
        .map(attention_item)
        .collect::<Vec<_>>();
    let shared = host.call("attention_all", json!({})).await?;
    for item in shared["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["kind"] == "question" && item["runtime"].is_null() && item["chat"] == id
        })
    {
        let projected = attention_item(item);
        if !approvals.iter().any(|prior| prior["id"] == projected["id"]) {
            approvals.push(projected);
        }
    }
    let results = host
        .client_results(id)
        .map_err(|error| anyhow::anyhow!("could not read results: {error:?}"))?;
    Ok(json!({
        "chat": chat,
        "messages": messages,
        "approvals": approvals,
        "results": results,
        "activeTurnId": read["running"].as_str().map(|_| "running"),
        "canContinue": can_continue(&read),
        "model": model,
    }))
}

/// The most of one version a client is sent, as much as the window reads to compare it.
const VERSION_BYTES: u64 = 512 * 1024;
/// The turns of a chat one answer looks at, newest first.
const CHANGED_TURNS: usize = 50;
/// The most text one answer of changes carries.
const CHANGES_BYTES: u64 = 4 * 1024 * 1024;
/// Made to open or send, though no viewer reads them: the window's list (turn-changes.js).
const PACKED: &[&str] = &[
    "ppt", "pptx", "key", "odp", "odt", "ods", "rtf", "epub", "zip", "gz", "tar", "7z", "mp4",
    "mov", "webm", "mp3", "wav", "m4a", "psd", "fig", "blend", "stl", "step", "dxf", "dwg",
];

/// A file the window shows as something to open, not as a change to read.
fn deliverable(path: &str, new: bool) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name
        .split('.')
        .skip(1)
        .last()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ark_sdk::prelude::ark_files::kind_of(path).as_str() {
        "sheet" | "document" | "pdf" | "image" | "map" | "model" => true,
        "markdown" if new => true,
        _ => PACKED.contains(&extension.as_str()),
    }
}

/// What each turn of a chat changed in its project's files, from the same records the window's
/// changes view reads. `None` when there is no such chat.
pub(crate) async fn changes(host: &Arc<Host>, id: &str) -> anyhow::Result<Option<Value>> {
    let engine = host.engine_for_client();
    // Each turn's number, the id of its message in the conversation, and the calls it made.
    let mut turns_calls = Vec::new();
    if let Some(entry) = host.client_agent(id)? {
        // A teammate's turns are its tasks, as its conversation reads them.
        let tasks = host.client_agent_tasks(&entry, thread_of_chat(&entry, id))?;
        for (at, task) in tasks.into_iter().enumerate().rev().take(CHANGED_TURNS) {
            let ended = task.state.is_final() || task.state == TaskState::Suspended;
            let message = match ended || task.continues.is_some() {
                true => format!("{}-answer", task.id),
                false => format!("{}-input", task.id),
            };
            let project = ProjectId(task.execution_scope.unwrap_or(entry.agent.scope.clone()));
            let mut calls = Vec::new();
            for call in &task.tool_calls {
                calls.extend(engine.store.get_invocation(&project, &call.invocation)?);
            }
            turns_calls.push((at as u64, message, project, calls));
        }
    } else {
        let sessions = host.call("sessions", json!({ "all": true })).await?;
        let mut rows = sessions.as_array().into_iter().flatten();
        if !rows.any(|row| row["id"] == id) {
            return Ok(None);
        }
        if let Some(opened) = ark_sdk::prelude::ark_runtime::Session::open(engine, id)? {
            let project = opened.execution_project(engine)?;
            for index in (0..opened.turn_count()).rev().take(CHANGED_TURNS) {
                let calls = engine.work_calls(&project, &opened.work_of(index))?;
                let message = format!("{id}-{index}-teammate");
                turns_calls.push((u64::from(index), message, project.clone(), calls));
            }
        }
    }
    let mut left = CHANGES_BYTES;
    let mut turns = Vec::new();
    // Newest first, so the latest changes are the ones that keep their text.
    for (index, message, project, calls) in turns_calls {
        let (mut wrote, mut held) = (Vec::new(), Vec::new());
        let (mut before, mut after) = (HashMap::new(), HashMap::new());
        for call in calls {
            let (mut kept, mut written) = (Vec::new(), HashSet::new());
            for produced in &call.produced {
                let Some(artifact) = engine.store.get_artifact(&project, produced)? else {
                    continue;
                };
                let Some(path) = artifact.meta["path"].as_str().map(str::to_string) else {
                    continue;
                };
                if artifact.meta["before"] == true {
                    kept.push((path, artifact));
                } else {
                    if !wrote.contains(&path) {
                        wrote.push(path.clone());
                    }
                    written.insert(path.clone());
                    after.insert(path, artifact);
                }
            }
            for (path, artifact) in kept {
                // A version before with nothing written is a removal.
                if !written.contains(&path) {
                    after.remove(&path);
                }
                before.entry(path.clone()).or_insert_with(|| {
                    held.push(path);
                    artifact
                });
            }
        }
        held.retain(|path| !wrote.contains(path));
        let mut files = Vec::new();
        for path in wrote.into_iter().chain(held) {
            let (old, new) = (before.get(&path), after.get(&path));
            if crate::copy::names_keys(&path) || deliverable(&path, old.is_none()) {
                continue;
            }
            let status = match (old, new) {
                (None, _) => "new",
                (Some(_), None) => "removed",
                _ => "changed",
            };
            let mut file = json!({ "path": path, "status": status });
            for (side, artifact) in [("before", old), ("after", new)] {
                let Some(artifact) = artifact else { continue };
                let text = (artifact.size <= VERSION_BYTES.min(left))
                    .then(|| engine.store.read_blob(&artifact.id))
                    .transpose()?
                    .and_then(|bytes| String::from_utf8(bytes).ok());
                match text {
                    Some(text) => {
                        left -= artifact.size;
                        file[side] = json!(text);
                    }
                    None => file["note"] = json!("Too large or not text to compare."),
                }
            }
            files.push(file);
        }
        if !files.is_empty() {
            turns.push(json!({ "index": index, "messageId": message, "files": files }));
        }
    }
    turns.reverse();
    Ok(Some(json!({ "turns": turns })))
}

pub(crate) async fn create_chat(
    host: &Arc<Host>,
    device: &str,
    project: &str,
    request_id: &str,
    model: Option<&ark_protocol::ModelSelection>,
) -> Result<Value, crate::host::ClientChatCreateError> {
    let summary = host
        .create_client_chat(device, project, request_id, model)
        .await?;
    Ok(chat_item(&summary))
}

pub(crate) async fn projects(host: &Arc<Host>) -> anyhow::Result<ark_protocol::ProjectsSnapshot> {
    let hello = host.call("hello", json!({})).await?;
    let places = host.call("places", json!({})).await?;
    let here = places["here"]
        .as_str()
        .unwrap_or("This computer")
        .to_string();
    let rows = host.call("projects", json!({})).await?;
    // A project that mirrors a joined computer's lives there: its folder and Terminal are there.
    let mirrors = host.mirror_places();
    let projects = rows
        .as_array()
        .into_iter()
        .flatten()
        .map(|project| {
            let id = project["id"].as_str().unwrap_or("").to_string();
            let mirrored = mirrors.get(&id);
            ark_protocol::ProjectSummary {
                name: project["name"].as_str().unwrap_or("Project").to_string(),
                computer: mirrored.cloned().unwrap_or_else(|| here.clone()),
                has_folder: mirrored.is_some()
                    || project["workspace"]
                        .as_str()
                        .is_some_and(|path| !path.is_empty()),
                id,
            }
        })
        .collect();
    Ok(ark_protocol::ProjectsSnapshot {
        sequence: ark_protocol::DecimalString::new(hello["seq"].as_u64().unwrap_or(0).to_string())
            .expect("u64 is decimal"),
        projects,
    })
}

pub(crate) async fn computers(host: &Arc<Host>) -> anyhow::Result<ark_protocol::ComputersSnapshot> {
    Ok(computers_of(
        Host::here_name(),
        &host.other_places(),
        &host.computers_that_joined(),
    ))
}

/// This computer, then each linked one with how it is. `state` is the word of the link's state.
fn computers_of(
    here: &str,
    linked: &[ark_interact::links::Shown],
    joined: &[ark_interact::links::Shown],
) -> ark_protocol::ComputersSnapshot {
    let mut computers = vec![ark_protocol::ComputerSummary {
        name: here.to_string(),
        state: ark_interact::links::State::Ok.word().into(),
        project_terminal: true,
        unavailable_reason: None,
    }];
    computers.extend(linked.iter().map(computer_summary));
    ark_protocol::ComputersSnapshot {
        here: here.to_string(),
        computers,
        joined: joined.iter().map(computer_summary).collect(),
    }
}

fn computer_summary(place: &ark_interact::links::Shown) -> ark_protocol::ComputerSummary {
    use ark_interact::links::State;
    ark_protocol::ComputerSummary {
        name: place.name.clone(),
        state: place.state.word().into(),
        project_terminal: place.project_terminal,
        unavailable_reason: match (place.state, place.project_terminal) {
            (State::Ok, true) => None,
            (State::Ok, false) => Some("Update ARK on this computer".into()),
            _ => Some("This computer is not answering".into()),
        },
    }
}

pub(crate) async fn terminal_open(
    host: &Arc<Host>,
    owner: &str,
    request: &ark_protocol::TerminalOpenRequest,
) -> anyhow::Result<ark_protocol::TerminalOpenResponse> {
    anyhow::ensure!(
        (2..=1000).contains(&request.cols),
        "Terminal width is out of range"
    );
    anyhow::ensure!(
        (2..=1000).contains(&request.rows),
        "Terminal height is out of range"
    );
    let value = host
        .call(
            "project_terminal_open",
            json!({
                "project": request.project_id,
                "place": request.computer.as_deref().unwrap_or(""),
                "cols": request.cols,
                "rows": request.rows,
                "big": request.copy_large_project,
                "_client_owner": owner,
            }),
        )
        .await?;
    let handle = value["ref"]["authority"]["route"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("confirm the project copy in ARK Desktop"))?
        .to_string();
    let computer = value["place"]
        .as_str()
        .unwrap_or("This computer")
        .to_string();
    Ok(ark_protocol::TerminalOpenResponse {
        handle,
        generation: required(&value, "generation")?,
        cwd: required(&value, "cwd")?,
        history: value["history"].as_str().unwrap_or("").to_string(),
        cursor: decimal_string(value["cursor"].as_u64().unwrap_or(0))?,
        ended: value["ended"].as_bool().unwrap_or(false),
        reattached: value["reattached"].as_bool().unwrap_or(false),
        project: ark_protocol::ProjectSummary {
            id: required(&value["project"], "id")?,
            name: required(&value["project"], "name")?,
            computer: computer.clone(),
            has_folder: true,
        },
        computer,
    })
}

pub(crate) async fn terminal_read(
    host: &Arc<Host>,
    owner: &str,
    request: &ark_protocol::TerminalReadRequest,
) -> anyhow::Result<ark_protocol::TerminalReadResponse> {
    let reference = host.client_terminal_ref(owner, &request.handle, &request.generation)?;
    let value = host
        .call(
            "resource",
            json!({
                "ref": reference,
                "operation": ResourceOperation {
                    kind: ResourceOperationKind::TerminalRead,
                    input: json!({ "generation": request.generation, "after": request.after.as_u64()? }),
                },
            }),
        )
        .await?;
    Ok(ark_protocol::TerminalReadResponse {
        generation: required(&value, "generation")?,
        data: value["data"].as_str().unwrap_or("").to_string(),
        base: decimal_string(value["base"].as_u64().unwrap_or(0))?,
        cursor: decimal_string(value["cursor"].as_u64().unwrap_or(0))?,
        gap: value["gap"].as_bool().unwrap_or(false),
        ended: value["ended"].as_bool().unwrap_or(false),
    })
}

pub(crate) async fn terminal_write(
    host: &Arc<Host>,
    owner: &str,
    request: &ark_protocol::TerminalWriteRequest,
) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
    anyhow::ensure!(
        request.data.len() <= ark_protocol::TERMINAL_WRITE_BYTES as usize,
        "Terminal input is too large"
    );
    terminal_operation(
        host,
        owner,
        &request.handle,
        &request.generation,
        ResourceOperationKind::TerminalWrite,
        json!({ "sequence": request.sequence.as_u64()?, "data": request.data }),
    )
    .await
}

pub(crate) async fn terminal_resize(
    host: &Arc<Host>,
    owner: &str,
    request: &ark_protocol::TerminalResizeRequest,
) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
    anyhow::ensure!(
        (2..=1000).contains(&request.cols),
        "Terminal width is out of range"
    );
    anyhow::ensure!(
        (2..=1000).contains(&request.rows),
        "Terminal height is out of range"
    );
    terminal_operation(
        host,
        owner,
        &request.handle,
        &request.generation,
        ResourceOperationKind::TerminalResize,
        json!({ "cols": request.cols, "rows": request.rows }),
    )
    .await
}

pub(crate) async fn terminal_end(
    host: &Arc<Host>,
    owner: &str,
    request: &ark_protocol::TerminalEndRequest,
) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
    terminal_operation(
        host,
        owner,
        &request.handle,
        &request.generation,
        ResourceOperationKind::TerminalClose,
        json!({}),
    )
    .await
}

async fn terminal_operation(
    host: &Arc<Host>,
    owner: &str,
    handle: &str,
    generation: &str,
    kind: ResourceOperationKind,
    input: Value,
) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
    let reference = host.client_terminal_ref(owner, handle, generation)?;
    host.call(
        "resource",
        json!({ "ref": reference, "operation": ResourceOperation { kind, input } }),
    )
    .await?;
    Ok(ark_protocol::TerminalOperationResponse { accepted: true })
}

fn decimal_string(value: u64) -> anyhow::Result<ark_protocol::DecimalString> {
    ark_protocol::DecimalString::new(value.to_string()).map_err(anyhow::Error::msg)
}

fn required(value: &Value, field: &str) -> anyhow::Result<String> {
    value[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Terminal did not return {field}"))
}

fn attention_item(item: &Value) -> Value {
    let choices = item["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|choice| {
            let decision = choice["decision"].as_str().unwrap_or("deny");
            json!({
                "id": decision,
                "label": choice["label"].as_str().unwrap_or("Choose"),
                "systemImage": Value::Null,
                "destructive": decision == "deny",
            })
        })
        .collect::<Vec<_>>();
    json!({
        "id": text_id(&item["id"]),
        "kind": "approval",
        "title": item["title"].as_str().unwrap_or("ARK needs your answer"),
        "detail": item["line"].as_str().or_else(|| item["request"].as_str()).unwrap_or("Review this request."),
        "teammate": item["agent"].as_str().unwrap_or("ARK"),
        "project": item["place"].as_str().or_else(|| item["project"].as_str()).unwrap_or("ARK"),
        "computer": item["runtime"].as_str().unwrap_or("This computer"),
        "choices": choices,
    })
}

fn working_item(item: &Value) -> Value {
    let session = item["session"].as_str().unwrap_or("");
    json!({
        "id": format!("working-{session}"),
        "title": item["title"].as_str().filter(|s| !s.is_empty()).unwrap_or("Working"),
        "step": item["input"].as_str().unwrap_or("Working"),
        "teammate": "ARK",
        "computer": "This computer",
        "elapsedSeconds": 0,
        "phase": "working",
        "chatId": session,
    })
}

fn result_item(item: &Value) -> Value {
    json!({
        "id": text_id(&item["id"]),
        "title": item["title"].as_str().unwrap_or("Result"),
        "project": item["place"].as_str().unwrap_or("ARK"),
        "createdAt": rfc3339(item["at_ms"].as_u64().unwrap_or(0)),
        "kind": "text",
        "byteCount": Value::Null,
        "previewText": item["line"].as_str(),
        "downloadPath": Value::Null,
    })
}

fn chat_item(item: &Value) -> Value {
    let title = item["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("New chat");
    json!({
        "id": item["id"].as_str().or_else(|| item["session"]["id"].as_str()).unwrap_or(""),
        "title": title,
        "project": item["project_name"].as_str().or_else(|| item["project"]["name"].as_str()).unwrap_or("ARK"),
        "computer": "This computer",
        "updatedAt": item["updated_at"].as_str().unwrap_or("1970-01-01T00:00:00Z"),
        "preview": "",
        "participants": item["participants"].as_array(),
        "unread": false,
    })
}

fn decimal(value: u64) -> String {
    value.to_string()
}

fn text_id(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| value.to_string())
}

/// The last 50 tasks as messages: what each was asked and what it answered.
fn conversation_messages(agent: &str, tasks: &[TaskRecord]) -> Vec<Value> {
    let mut messages = Vec::new();
    for task in tasks.iter().skip(tasks.len().saturating_sub(50)) {
        let at = rfc3339(task.created_ms);
        // A continuation is the agent going on: nobody wrote it (ADR 0126). The brief of a chat
        // the agent opened on another model is the agent's own message (ADR 0152).
        if task.continues.is_none() {
            let role = if task.opened { "teammate" } else { "person" };
            messages.push(json!({ "id": format!("{}-input", task.id), "role": role, "author": task_sender(task),
                "body": task.objective, "createdAt": at, "delivery": "sent" }));
        }
        if task.state.is_final() || task.state == TaskState::Suspended {
            messages.push(json!({ "id": format!("{}-answer", task.id), "role": "teammate", "author": agent,
                "body": task_display(task), "createdAt": rfc3339(task.finished_ms.unwrap_or(task.created_ms)) }));
        }
    }
    messages
}

fn rfc3339(milliseconds: u64) -> String {
    let nanos = i128::from(milliseconds) * 1_000_000;
    OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .ok()
        .and_then(|time| time.format(&Rfc3339).ok())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
}

/// What the phone's chat shows of `transcript`: what the person wrote, what did not happen
/// (a hand-off the answer may claim), and the answer.
fn turn_messages(id: &str, at: &str, transcript: &Value) -> Vec<Value> {
    let mut messages = Vec::new();
    for turn in transcript.as_array().into_iter().flatten() {
        let index = turn["index"].as_u64().unwrap_or(messages.len() as u64);
        let input = turn["input"].as_str().unwrap_or("");
        if !input.is_empty() {
            messages.push(json!({
                "id": format!("{id}-{index}-person"),
                "role": "person",
                "author": "You",
                "body": input,
                "createdAt": at,
                "delivery": "sent",
            }));
        }
        // A hand-off that did not happen reads before the answer, which may say otherwise.
        let notices = turn["activity"].as_array().into_iter().flatten();
        for (n, notice) in notices.filter_map(|a| a["notice"].as_str()).enumerate() {
            messages.push(json!({
                "id": format!("{id}-{index}-notice-{n}"),
                "role": "teammate",
                "author": "ARK",
                "body": notice,
                "createdAt": at,
            }));
        }
        let answer = turn["answer"].as_str().unwrap_or("");
        if !answer.is_empty() {
            messages.push(json!({
                "id": format!("{id}-{index}-teammate"),
                "role": "teammate",
                "author": "ARK",
                "body": answer,
                "createdAt": at,
            }));
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same cases turn-changes.test.mjs asks the window: one answer to "is this a file to
    /// open, or a change to read".
    #[test]
    fn a_file_to_open_is_told_as_the_window_tells_it() {
        let shared: Value =
            serde_json::from_str(include_str!("../tests/web/deliverable.json")).unwrap();
        for (extension, kind) in shared["kinds"].as_object().unwrap() {
            let ours = ark_sdk::prelude::ark_files::kind_of(&format!("a.{extension}"));
            assert_eq!(ours.as_str(), kind.as_str().unwrap(), "{extension}");
        }
        for case in shared["cases"].as_array().unwrap() {
            let (path, new) = (case[0].as_str().unwrap(), case[1].as_bool().unwrap());
            assert_eq!(deliverable(path, new), case[2] == true, "{path} new={new}");
        }
    }

    #[test]
    fn a_page_too_long_to_send_says_so_and_has_no_text() {
        let board = |id: &str, long: u64| json!({ "id": id, "goal": "Launch", "created_ms": 1, "body": "x".repeat(long as usize) });
        let part = ClientBoard {
            project: "p-1".into(),
            project_name: "Website".into(),
            place: String::new(),
            view: json!({ "boards": [board("b-1", VERSION_BYTES), board("b-2", VERSION_BYTES + 1)] }),
        };
        let notes = notes_of(&[part]);
        assert_eq!(
            notes[0]["body"].as_str().unwrap().len() as u64,
            VERSION_BYTES
        );
        assert!(notes[0].get("note").is_none());
        assert_eq!(notes[1]["body"], "");
        assert_eq!(notes[1]["note"], "Too large to show here.");
        let typed: ark_protocol::NoteDetail = serde_json::from_value(notes[1].clone()).unwrap();
        assert_eq!(json!(typed), notes[1]);
    }

    #[test]
    fn chats_are_newest_first_when_a_time_has_its_last_zeros_cut() {
        let mut rows = [
            json!({ "updatedAt": "2026-12-31T12:00:00.12Z" }),
            json!({}),
            json!({ "updatedAt": "2026-12-31T12:00:00.120003Z" }),
        ];
        newest_first(&mut rows, "updatedAt");
        assert_eq!(
            rows.map(|row| row["updatedAt"].as_str().map(str::to_string)),
            [
                Some("2026-12-31T12:00:00.120003Z".into()),
                Some("2026-12-31T12:00:00.12Z".into()),
                None
            ]
        );
    }

    #[test]
    fn a_hand_off_that_did_not_happen_reads_before_the_answer() {
        let turns = json!([{ "index": 0, "input": "Lead", "answer": "All done.",
            "activity": [{ "label": "x" }, { "notice": "Tester did not get the work: run" }] }]);
        let shown = turn_messages("c", "now", &turns);
        let bodies: Vec<&str> = shown.iter().filter_map(|m| m["body"].as_str()).collect();
        assert_eq!(
            bodies,
            ["Lead", "Tester did not get the work: run", "All done."]
        );
    }

    fn task(extra: Value) -> TaskRecord {
        let mut base = json!({
            "id": "t-1", "project": "p", "owner": "lead", "objective": "Build it",
            "origin": { "by": "external" }, "state": "done", "result": "Built.",
            "created_ms": 1, "finished_ms": 2
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).expect("a task record")
    }

    fn shown(
        name: &str,
        state: ark_interact::links::State,
        project_terminal: bool,
    ) -> ark_interact::links::Shown {
        ark_interact::links::Shown {
            name: name.into(),
            state,
            had_items: true,
            project_terminal,
            opens: vec!["file".into()],
            ports: false,
        }
    }

    /// The bytes the computers route sent before link states were typed, state by state.
    #[test]
    fn the_computers_snapshot_keeps_its_words_for_each_link_state() {
        use ark_interact::links::State;
        let linked = [
            shown("a", State::Starting, false),
            shown("b", State::Ok, true),
            shown("c", State::Ok, false),
            shown("d", State::Down, true),
            shown("e", State::Refused, true),
            shown("f", State::TooOld, false),
        ];
        let snapshot = serde_json::to_string(&computers_of("This Mac", &linked, &[])).unwrap();
        let ours =
            r#"{"name":"This Mac","state":"ok","projectTerminal":true,"unavailableReason":null}"#;
        let down = r#""unavailableReason":"This computer is not answering""#;
        let rows = [
            format!(r#"{{"name":"a","state":"starting","projectTerminal":false,{down}}}"#),
            r#"{"name":"b","state":"ok","projectTerminal":true,"unavailableReason":null}"#.into(),
            r#"{"name":"c","state":"ok","projectTerminal":false,"unavailableReason":"Update ARK on this computer"}"#.into(),
            format!(r#"{{"name":"d","state":"down","projectTerminal":true,{down}}}"#),
            format!(r#"{{"name":"e","state":"refused","projectTerminal":true,{down}}}"#),
            format!(r#"{{"name":"f","state":"too_old","projectTerminal":false,{down}}}"#),
        ];
        assert_eq!(
            snapshot,
            format!(
                r#"{{"here":"This Mac","computers":[{ours},{}]}}"#,
                rows.join(",")
            )
        );
    }

    #[test]
    fn a_chat_the_agent_opened_starts_with_the_agents_message_not_the_persons() {
        let said = task(json!({}));
        let opened = task(json!({ "id": "t-2", "opened": true }));
        let continued = task(json!({ "id": "t-3", "continues": "t-1" }));
        let messages = conversation_messages("lead", &[said, opened, continued]);
        let input = |id: &str| messages.iter().find(|m| m["id"] == id).unwrap();
        assert_eq!(input("t-1-input")["role"], "person");
        assert_eq!(input("t-1-input")["author"], "You");
        assert_eq!(input("t-2-input")["role"], "teammate");
        assert_eq!(input("t-2-input")["author"], "lead");
        assert_eq!(input("t-2-input")["body"], "Build it");
        assert!(messages.iter().all(|m| m["id"] != "t-3-input"));
    }

    #[test]
    fn chat_mapping_never_exposes_runtime_words() {
        let row = json!({
            "id": "s1", "title": "Supplier review", "project_name": "Operations",
            "updated_at": "2026-10-10T10:00:00Z"
        });
        let mapped = chat_item(&row);
        assert_eq!(mapped["title"], "Supplier review");
        assert_eq!(mapped["project"], "Operations");
        assert!(mapped.get("session").is_none());
    }
}
