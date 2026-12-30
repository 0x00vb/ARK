//! What waits for the person, in every project of a runtime: one list for both front-ends
//! (ADR 0043). It is a view over records ARK already keeps, for any kind of work:
//!
//! - a question a task keeps (ADR 0036). A chat's own question lives with its turn: the
//!   terminal asks it inline, a window shows it in that chat or in the tray;
//! - work the person started that failed (from a chat, a schedule, the board, a command);
//! - a result posted into a chat (ADR 0025), because nobody was there when it finished.
//!
//! The only thing stored here is a mark per item: seen or cleared, when, and later by whom. A
//! question is never marked; it leaves the list when it is answered.
//!
//! [`list`] is what is unread. [`try_done`] is what was done, read or not, with what each work
//! said and wrote (ADR 0183): a window's Now.

use std::collections::{HashMap, HashSet};

use ark_orchestrate::{Origin, TaskRecord, TaskState};
use ark_sdk::prelude::{ApprovalRequest, Engine, ProjectId};
use serde::Serialize;
use serde_json::json;

use crate::approval::{approval_choices, approval_title, Choice};
use crate::fmt::clip;
use crate::labels::Labels;
use crate::report::{Cell, Report, Row, Table, Tone};
use ark_os::text::cut;
use ark_os::time::now_ms;
use ark_sdk::prelude::ark_runtime::scrub_text as scrub;

/// How long a failure or a result stays in the list unless it is cleared or opened.
pub const KEPT_MS: u64 = 7 * 24 * 3600 * 1000;

/// Record kind of an item's mark: id = the item's id, scope = its project. `seen: true` is one
/// the person read; without it the item was cleared, as every mark before ADR 0183.
const MARK: &str = "attention_cleared";

/// Characters of an answer that travel with an item; opening it reads all of it.
const SAID: usize = 500;
/// Files named with an item.
const FILES: usize = 40;
/// Finished chat turns listed beside what was reported.
const TURNS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// It waits for an answer.
    Question,
    /// Work the person started did not finish.
    Failed,
    /// Work finished while nobody was in its chat.
    Finished,
}

/// One thing that waits for the person.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
pub struct Item {
    /// The runtime it waits on, when it is not this one: a link's name (`crate::links`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// The question's id for a question (a client answers it by this id); else
    /// `failed/<task>/<finished>` or `finished/<task>/<finished>`, so the same task failing
    /// again after a retry is a new item.
    pub id: String,
    pub kind: Kind,
    pub project: String,
    /// The chat a result was posted into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The agent whose work it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// That agent as the person knows it (its title), for a notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    /// What: the action asked about, or the work's objective.
    pub title: String,
    /// Where: the project, then the chat or the agent.
    pub place: String,
    /// The item as one sentence, as the terminal prints it.
    pub line: String,
    pub at_ms: u64,
    /// A question's answers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// What the work left, only in [`try_done`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<Done>,
}

/// What finished work left, read from its task.
#[derive(Clone, Debug, Default, Serialize, serde::Deserialize)]
pub struct Done {
    /// The start of its answer, or why it did not finish.
    pub said: String,
    /// The files it wrote, in its agent's folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// How many more it wrote.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_files: usize,
    /// The agent's chat it ran in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    pub ran_ms: u64,
    /// The person read it, or was in its chat.
    pub seen: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Item {
    pub fn is_question(&self) -> bool {
        self.kind == Kind::Question
    }

    /// It waits for the person: not something they read, or watched end.
    pub fn is_unread(&self) -> bool {
        !self.done.as_ref().is_some_and(|d| d.seen)
    }

    fn tone(&self) -> Tone {
        match self.kind {
            Kind::Question => Tone::Warning,
            Kind::Failed => Tone::Error,
            Kind::Finished => Tone::Normal,
        }
    }
}

/// Names of projects and chats, read once per list.
struct Names<'a> {
    engine: &'a Engine,
    projects: HashMap<String, Option<String>>,
    chats: HashMap<String, String>,
}

impl<'a> Names<'a> {
    fn new(engine: &'a Engine) -> Self {
        Names {
            engine,
            projects: HashMap::new(),
            chats: HashMap::new(),
        }
    }

    /// The project's name; none when the project is gone.
    fn project(&mut self, id: &str) -> Option<String> {
        let engine = self.engine;
        self.projects
            .entry(id.to_string())
            .or_insert_with(|| {
                engine
                    .store
                    .get_project(&ProjectId(id.to_string()))
                    .ok()
                    .flatten()
                    .map(|p| p.name)
            })
            .clone()
    }

    fn chat(&mut self, id: &str) -> String {
        let engine = self.engine;
        self.chats
            .entry(id.to_string())
            .or_insert_with(|| {
                engine
                    .store
                    .get_session(id)
                    .ok()
                    .flatten()
                    .and_then(|s| s["title"].as_str().map(str::to_string))
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| "Untitled".into())
            })
            .clone()
    }

    fn place(&mut self, project: &str, chat: Option<&str>, agent: Option<&str>) -> Option<String> {
        let p = self.project(project)?;
        Some(match (chat, agent) {
            (Some(c), _) => format!("{p} · {}", clip(&self.chat(c), 40)),
            (None, Some(a)) => format!("{p} · {a}"),
            (None, None) => p,
        })
    }
}

/// `agent` of `project` by the name the person sees.
fn shown_agent(engine: &Engine, project: &str, agent: &str) -> String {
    let record = engine
        .store
        .get_record("orch_agent", &format!("{project}/{agent}"))
        .and_then(|v| {
            v.map(serde_json::from_value::<ark_orchestrate::AgentRecord>)
                .transpose()
                .map_err(Into::into)
        });
    match record {
        Ok(r) => r.map_or_else(|| agent.to_string(), |r| r.spec.shown().to_string()),
        Err(error) => {
            tracing::warn!(agent, %error, "an agent's title could not be read");
            agent.to_string()
        }
    }
}

/// A notification's title when an agent is behind it: the agent, and what happened.
pub fn headline(kind: Kind, who: &str) -> String {
    match kind {
        Kind::Question => format!("{who} is waiting for you"),
        Kind::Failed => format!("{who} did not finish"),
        Kind::Finished => format!("{who} finished"),
    }
}

/// What waits here and on the linked runtimes (ADR 0043 step 4): this runtime's list and each
/// link's as last read, questions first, then the newest first. Never waits on the network.
pub fn everywhere(engine: &Engine, labels: &Labels, links: &crate::links::Links) -> Vec<Item> {
    let mut items = list(engine, labels);
    items.extend(links.items());
    sort(&mut items);
    items
}

/// Links that had items and stopped answering: their items stay listed, as last read, and
/// cannot be answered until the link answers again.
pub fn away(links: &crate::links::Links) -> Vec<String> {
    links
        .shown()
        .into_iter()
        .filter(|l| l.state == crate::links::State::Down && l.had_items)
        .map(|l| l.name)
        .collect()
}

/// What a client says about links that are not well, beside the list: one that refused this
/// computer or is too old, and with `away`, one that had items and stopped answering (a
/// window shows that on the items themselves). Nothing while all is well.
pub fn link_notes(links: &crate::links::Links, away: bool) -> Vec<String> {
    use crate::links::State;
    links
        .shown()
        .into_iter()
        .filter_map(|l| match l.state {
            State::Refused => Some(format!("{} signed this computer out: pair again.", l.name)),
            State::Down if away && l.had_items => Some(format!(
                "{} is not answering; its items may be out of date.",
                l.name
            )),
            State::TooOld => Some(format!(
                "{} runs an older version: what waits there is not shown here.",
                l.name
            )),
            _ => None,
        })
        .collect()
}

/// Everything that waits for the person now: questions first, then the newest first.
pub fn list(engine: &Engine, labels: &Labels) -> Vec<Item> {
    list_at(engine, labels, now_ms())
}

pub fn try_list(engine: &Engine, labels: &Labels) -> anyhow::Result<Vec<Item>> {
    try_list_at(engine, labels, now_ms(), false)
}

pub fn try_everywhere(
    engine: &Engine,
    labels: &Labels,
    links: &crate::links::Links,
) -> anyhow::Result<Vec<Item>> {
    let mut items = try_list(engine, labels)?;
    items.extend(links.items());
    sort(&mut items);
    Ok(items)
}

/// What waits and what was done here: [`try_list`], what the person read and did not clear, and
/// the turns that ended in agents' chats. Each finished one has its [`Done`].
pub fn try_done(engine: &Engine, labels: &Labels) -> anyhow::Result<Vec<Item>> {
    try_list_at(engine, labels, now_ms(), true)
}

/// [`try_done`] here and on the linked runtimes.
pub fn try_done_everywhere(
    engine: &Engine,
    labels: &Labels,
    links: &crate::links::Links,
) -> anyhow::Result<Vec<Item>> {
    let mut items = try_done(engine, labels)?;
    items.extend(links.done());
    sort(&mut items);
    Ok(items)
}

/// Questions first, then the newest first.
fn sort(items: &mut [Item]) {
    items.sort_by(|a, b| {
        b.is_question()
            .cmp(&a.is_question())
            .then(b.at_ms.cmp(&a.at_ms))
    });
}

fn list_at(engine: &Engine, labels: &Labels, now: u64) -> Vec<Item> {
    match try_list_at(engine, labels, now, false) {
        Ok(items) => items,
        Err(error) => {
            tracing::error!(%error, "could not read pending work");
            vec![Item {
                id: "attention-unavailable".into(),
                runtime: None,
                kind: Kind::Failed,
                project: String::new(),
                chat: None,
                task: None,
                agent: None,
                who: None,
                title: "Could not load pending work".into(),
                place: "This computer".into(),
                line: error.to_string(),
                at_ms: now,
                choices: vec![],
                done: None,
            }]
        }
    }
}

/// `all`: also what was read, and the ends of the person's own turns, with their [`Done`].
fn try_list_at(engine: &Engine, labels: &Labels, now: u64, all: bool) -> anyhow::Result<Vec<Item>> {
    // Only tasks that can make an item are read in full: an open question, a finish in the
    // window, or a schedule's runs (its latest run decides). Work finished before the window is
    // not even read from the store.
    // Open colleagues and continuations too (only those): whether a request has ended
    // depends on work still going.
    let since = now.saturating_sub(KEPT_MS);
    let tasks = ark_orchestrate::try_recent_tasks_where(&engine.store, since, |v| {
        !v["question"].is_null()
            || !v["schedule"].is_null()
            || (v["finished_ms"].is_null()
                && (v["origin"]["by"] == "agent" || !v["continues"].is_null()))
            || v["finished_ms"]
                .as_u64()
                .is_some_and(|f| now.saturating_sub(f) <= KEPT_MS)
    })?;
    let marks = marks(engine, now);
    let mut turns = 0;
    let mut names = Names::new(engine);
    let mut items = Vec::new();

    for t in tasks.iter().filter(|task| task.run.is_none()) {
        let Some(q) = t.question.as_ref().filter(|q| q.open()) else {
            continue;
        };
        let Some(place) = names.place(&t.project, None, Some(&t.owner)) else {
            continue;
        };
        let mut item = question(
            labels,
            q.id.clone(),
            &q.request,
            t.project.clone(),
            None,
            Some(t.id.clone()),
            place,
            q.asked_ms,
        );
        item.who = item
            .agent
            .as_deref()
            .map(|a| shown_agent(engine, &t.project, a));
        items.push(item);
    }

    // A schedule's failure stays only while it is that schedule's latest run.
    let mut latest: HashMap<&str, u64> = HashMap::new();
    for t in &tasks {
        if let (Some(s), Some(f), true) = (&t.schedule, t.finished_ms, t.state.is_final()) {
            let e = latest.entry(s.as_str()).or_insert(0);
            *e = (*e).max(f);
        }
    }
    // A failure in one of an agent's chats is settled once a later task of the same agent
    // finishes in that chat: the person tried again and it worked.
    let mut settled: HashMap<(&str, &str, &str), u64> = HashMap::new();
    for t in &tasks {
        if let (TaskState::Done, Some(thread), Some(f)) =
            (t.state, t.thread.as_deref(), t.finished_ms)
        {
            let e = settled
                .entry((t.project.as_str(), t.owner.as_str(), thread))
                .or_insert(0);
            *e = (*e).max(f);
        }
    }
    let mut posted = Posted::new(engine);
    let mut finished: Vec<_> = tasks.iter().filter(|task| task.run.is_none()).collect();
    finished.sort_by_key(|t| std::cmp::Reverse(t.finished_ms));
    for t in finished {
        let Some(finished) = t.finished_ms.filter(|f| now.saturating_sub(*f) <= KEPT_MS) else {
            continue;
        };
        // The end of a request the person typed that went to colleagues (ADR 0135).
        let ended = t.report_to.is_none() && t.ends_request(&tasks);
        // The person's own turn in a chat, or a schedule's run: its chat shows it, nothing
        // reported it.
        let own = all
            && t.report_to.is_none()
            && !ended
            && person_started(t)
            && !t.group_turn
            && t.handed.is_none()
            && t.elsewhere.is_none();
        let kind = match t.state {
            TaskState::Failed if person_started(t) && t.stopped_early().is_some() => Kind::Finished,
            TaskState::Failed if person_started(t) => Kind::Failed,
            TaskState::Done if t.report_to.is_some() || ended || own => Kind::Finished,
            _ => continue,
        };
        if let Some(s) = &t.schedule {
            if latest.get(s.as_str()) != Some(&finished) {
                continue;
            }
        }
        if let (TaskState::Failed, Some(thread)) = (t.state, t.thread.as_deref()) {
            let later = settled.get(&(t.project.as_str(), t.owner.as_str(), thread));
            if later.is_some_and(|done| *done > finished) {
                continue;
            }
        }
        // A result a waiting chat turn took was seen there, not posted.
        if let Some(chat) = &t.report_to {
            if !posted.has(chat, &t.id) {
                continue;
            }
        }
        let id = format!(
            "{}/{}/{finished}",
            if kind == Kind::Failed {
                "failed"
            } else {
                "finished"
            },
            t.id
        );
        let seen = match marks.get(&id) {
            Some(Mark::Cleared) => continue,
            Some(Mark::Seen) if !all => continue,
            Some(Mark::Seen) => true,
            None => own && t.state == TaskState::Done,
        };
        if own && t.state == TaskState::Done {
            turns += 1;
            if turns > TURNS {
                continue;
            }
        }
        let chat = if ended {
            ark_orchestrate::stored_turn_chat(&engine.store, t)
        } else {
            t.report_to.clone()
        };
        let Some(place) = names.place(&t.project, chat.as_deref(), Some(&t.owner)) else {
            continue;
        };
        // A continuation's own objective is the runtime's brief: the title is the person's.
        let title = match &t.continues {
            Some(turn) => tasks
                .iter()
                .find(|x| &x.id == turn)
                .map(|x| clip(&x.objective, 80))
                .unwrap_or_else(|| "Your request".into()),
            None => clip(&t.objective, 80),
        };
        let said = match kind {
            Kind::Failed => cut(&scrub(t.error.as_deref().unwrap_or("did not finish")), SAID),
            _ if t.state == TaskState::Failed => t.stopped_early().unwrap_or_default().to_string(),
            _ => match t.result.as_deref().map(str::trim) {
                Some(r) if !r.is_empty() => cut(&scrub(r), SAID),
                _ => ark_orchestrate::EMPTY_ANSWER.to_string(),
            },
        };
        let line = match kind {
            Kind::Failed if !t.reply => format!("Did not finish: {title}"),
            // The agent's own message: the notice says what it said, as the chat shows it.
            _ if t.state == TaskState::Failed || t.reply || ended => clip(&said, SAID),
            _ => format!("Done: {title}"),
        };
        let done = all.then(|| {
            let inside = |f: &&String| {
                std::path::Path::new(f.as_str())
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            };
            let mut files: Vec<String> = t.written.iter().filter(inside).cloned().collect();
            let more_files = files.len().saturating_sub(FILES);
            files.truncate(FILES);
            Done {
                said,
                files,
                more_files,
                chat: ark_orchestrate::stored_turn_chat(&engine.store, t),
                ran_ms: t.run_ms,
                seen,
            }
        });
        items.push(Item {
            runtime: None,
            id,
            kind,
            project: t.project.clone(),
            chat,
            task: Some(t.id.clone()),
            agent: Some(t.owner.clone()),
            who: Some(shown_agent(engine, &t.project, &t.owner)),
            title,
            place,
            line,
            at_ms: finished,
            choices: Vec::new(),
            done,
        });
    }
    sort(&mut items);
    Ok(items)
}

#[allow(clippy::too_many_arguments)]
fn question(
    labels: &Labels,
    id: String,
    request: &ApprovalRequest,
    project: String,
    chat: Option<String>,
    task: Option<String>,
    place: String,
    at_ms: u64,
) -> Item {
    let title = labels.approval_line(request);
    Item {
        runtime: None,
        line: format!("{} {title}", approval_title(request)),
        id,
        kind: Kind::Question,
        project,
        chat,
        task,
        agent: request.agent.clone(),
        who: request.agent.clone(),
        title,
        place,
        at_ms,
        choices: approval_choices(request),
        done: None,
    }
}

/// Started by the person (a chat, a schedule, the board, a command), not delegated by an
/// agent: a delegated task's failure goes to the agent that delegated it.
fn person_started(t: &TaskRecord) -> bool {
    matches!(t.origin, Origin::External) && t.parent.is_none()
}

/// Which tasks each chat has a post about, read once per chat.
struct Posted<'a> {
    engine: &'a Engine,
    chats: HashMap<String, HashSet<String>>,
}

impl<'a> Posted<'a> {
    fn new(engine: &'a Engine) -> Self {
        Posted {
            engine,
            chats: HashMap::new(),
        }
    }

    fn has(&mut self, chat: &str, task: &str) -> bool {
        let engine = self.engine;
        self.chats
            .entry(chat.to_string())
            .or_insert_with(|| {
                let mut works = HashSet::new();
                let mut after = 0;
                loop {
                    let page =
                        ark_sdk::prelude::ark_runtime::session::posts(engine, chat, after, 500)
                            .unwrap_or_default();
                    works.extend(page.iter().filter_map(|(_, p)| p.work.clone()));
                    match page.last() {
                        Some((seq, _)) if page.len() == 500 => after = *seq,
                        _ => break,
                    }
                }
                works
            })
            .contains(task)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Seen,
    Cleared,
}

/// The items' marks. Those older than anything they could still hide are dropped.
fn marks(engine: &Engine, now: u64) -> HashMap<String, Mark> {
    let mut out = HashMap::new();
    for v in engine.store.list_records(MARK, None).unwrap_or_default() {
        let Some(id) = v["id"].as_str() else { continue };
        let at = v["at_ms"].as_u64().unwrap_or(0);
        if now.saturating_sub(at) > 2 * KEPT_MS {
            let _ = engine.store.delete_record(MARK, id);
        } else {
            let seen = v["seen"].as_bool() == Some(true);
            out.insert(
                id.to_string(),
                if seen { Mark::Seen } else { Mark::Cleared },
            );
        }
    }
    out
}

fn mark(engine: &Engine, id: &str, project: &str, mark: Mark) -> anyhow::Result<()> {
    // `by` names the person once a runtime has several (ADR 0043).
    let mut v = json!({ "id": id, "at_ms": now_ms(), "by": null });
    if mark == Mark::Seen {
        v["seen"] = json!(true);
    }
    engine.store.put_record(MARK, id, project, &v)?;
    Ok(())
}

/// The person read an item: it no longer waits, in every client and after a restart, and stays
/// in what was done. A question cannot be marked (it is answered).
pub fn see(engine: &Engine, item: &Item) -> anyhow::Result<()> {
    anyhow::ensure!(!item.is_question(), "a question leaves when it is answered");
    // One cleared meanwhile, from another client, stays cleared.
    if engine.store.get_record(MARK, &item.id)?.is_none() {
        mark(engine, &item.id, &item.project, Mark::Seen)?;
    }
    Ok(())
}

/// Clear an item: it leaves every list. The work stays where it was: its chat, Agents, the board.
pub fn clear(engine: &Engine, item: &Item) -> anyhow::Result<()> {
    anyhow::ensure!(!item.is_question(), "a question leaves when it is answered");
    mark(engine, &item.id, &item.project, Mark::Cleared)
}

/// Put back an item that was cleared, as read.
pub fn restore(engine: &Engine, id: &str) -> anyhow::Result<()> {
    let task = id
        .split('/')
        .nth(1)
        .and_then(|task| stored_task(engine, task))
        .filter(|_| engine.store.get_record(MARK, id).is_ok_and(|m| m.is_some()))
        .ok_or_else(|| anyhow::anyhow!("that is no longer here"))?;
    mark(engine, id, &task.project, Mark::Seen)
}

fn stored_task(engine: &Engine, id: &str) -> Option<TaskRecord> {
    let v = engine.store.get_record("orch_task", id).ok().flatten()?;
    serde_json::from_value(v).ok()
}

/// The person opened `chat`: what was posted there is seen. Returns how many items it was.
pub fn seen_chat(engine: &Engine, chat: &str) -> usize {
    let items = list(engine, &Labels::default());
    items
        .iter()
        .filter(|i| !i.is_question() && i.chat.as_deref() == Some(chat))
        .filter(|i| see(engine, i).is_ok())
        .count()
}

/// A turn in `chat` finished: work that failed there before no longer needs the person, who
/// went on with it. Returns how many items it was.
pub fn settle_chat(engine: &Engine, chat: &str) -> usize {
    let items = list(engine, &Labels::default());
    items
        .iter()
        .filter(|i| i.kind == Kind::Failed)
        .filter(|i| {
            let task = i.task.as_deref().and_then(|id| stored_task(engine, id));
            task.is_some_and(|t| t.thread.as_deref() == Some(chat))
        })
        .filter(|i| clear(engine, i).is_ok())
        .count()
}

/// The record kind of an item a notification went out for (ADR 0047): kept so a restart or a
/// second process does not send it again.
pub const NOTIFIED: &str = "attention_notified";

/// What a notification about an item says, the same on every device and in a native window's
/// own notification.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    /// The item: a tap opens it (`#item=<id>` on the page).
    pub id: String,
    /// Who and what happened; without an agent, where: the project, then the chat.
    pub title: String,
    /// What, as one sentence.
    pub body: String,
    /// Notices with one tag replace each other: a question has its own; a project's results and
    /// failures share one, so a schedule that posts every run does not stack them.
    pub tag: String,
    /// It waits for an answer: delivered first.
    pub urgent: bool,
    pub at_ms: u64,
}

/// The notice for an item.
pub fn notice(item: &Item) -> Notice {
    Notice {
        id: item.id.clone(),
        title: match item.who.as_deref().or(item.agent.as_deref()) {
            Some(who) => headline(item.kind, who),
            None => item.place.clone(),
        },
        body: clip(&item.line, 140),
        tag: match item.kind {
            Kind::Question => format!("question/{}", item.id),
            _ => format!("work/{}", item.project),
        },
        urgent: item.is_question(),
        at_ms: item.at_ms,
    }
}

/// The ids notices went out for. Marks older than any item could be are dropped.
pub fn notified(engine: &Engine) -> HashSet<String> {
    let now = now_ms();
    let mut ids = HashSet::new();
    for v in engine
        .store
        .list_records(NOTIFIED, None)
        .unwrap_or_default()
    {
        let Some(id) = v["id"].as_str() else { continue };
        if now.saturating_sub(v["at_ms"].as_u64().unwrap_or(0)) > 2 * KEPT_MS {
            let _ = engine.store.delete_record(NOTIFIED, id);
        } else {
            ids.insert(id.to_string());
        }
    }
    ids
}

/// A notice went out for `id`.
pub fn mark_notified(engine: &Engine, id: &str) -> anyhow::Result<()> {
    engine
        .store
        .put_record(NOTIFIED, id, "", &json!({ "id": id, "at_ms": now_ms() }))?;
    Ok(())
}

/// The list as the terminal prints it. `/waiting` numbers the rows.
pub fn report(items: &[Item]) -> Report {
    report_with(items, &[])
}

/// [`report`], with what is wrong with links (`link_notes`), one muted line each.
pub fn report_with(items: &[Item], notes: &[String]) -> Report {
    if items.is_empty() {
        let mut r = Report::new().note("Nothing is waiting for you.");
        for n in notes {
            r = r.note(n.clone());
        }
        return r;
    }
    let mut t = Table::plain(3).right(0);
    for (i, it) in items.iter().enumerate() {
        t.push(Row {
            cells: vec![
                Cell::new(format!("{}", i + 1), Tone::Muted),
                Cell::new(it.line.clone(), it.tone()),
                Cell::new(it.place.clone(), Tone::Muted),
            ],
            tone: Tone::Normal,
            command: Some(format!("/waiting {}", i + 1)),
        });
    }
    let mut r = Report::titled("Waiting for you").table(t);
    if items.iter().any(Item::is_question) {
        r = r.note("Answer a question: /waiting <n> once|session|always|deny");
    }
    r = r.note("Open one: /waiting <n>. Clear what is done or failed: /waiting clear");
    for n in notes {
        r = r.note(n.clone());
    }
    r
}

/// The terminal's line when what waits changes: `2 waiting for you · /waiting`.
pub fn nudge(n: usize) -> Option<String> {
    (n > 0).then(|| format!("{n} waiting for you · /waiting"))
}

/// One item opened: a question with its answers, or the work's result.
pub fn opened(engine: &Engine, item: &Item, n: usize) -> Report {
    let mut r = Report::titled(item.line.clone()).field("Where", item.place.clone());
    if item.is_question() {
        let answers: Vec<String> = item.choices.iter().map(|c| c.label.clone()).collect();
        return r.note(format!(
            "{}. Answer: /waiting {n} once|session|always|deny",
            answers.join(", ")
        ));
    }
    if let Some(t) = text(engine, item) {
        r = match item.kind {
            Kind::Failed => r.error(t),
            _ => r.text(t),
        };
    }
    if let Some(chat) = &item.chat {
        r = r.note(format!("Its chat: /resume {}", short(chat)));
    }
    r
}

/// What the work said: its result, or why it failed.
pub fn text(engine: &Engine, item: &Item) -> Option<String> {
    if item.task.is_none() {
        return Some(item.line.clone());
    }
    let t = stored_task(engine, item.task.as_deref()?)?;
    match item.kind {
        Kind::Failed => Some(t.error.unwrap_or_else(|| "It stopped.".into())),
        Kind::Finished => t.result,
        Kind::Question => None,
    }
    .map(|words| scrub(&words))
}

fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    #[test]
    fn a_notice_names_the_agent_behind_it_and_else_the_place() {
        let mut item = Item {
            runtime: None,
            id: "q".into(),
            kind: Kind::Question,
            project: "p".into(),
            chat: None,
            task: None,
            agent: Some("eng".into()),
            who: Some("Engineer".into()),
            title: "t".into(),
            place: "Shop · eng".into(),
            line: "Engineer wants to: run a command".into(),
            at_ms: 1,
            choices: vec![],
            done: None,
        };
        for (kind, title) in [
            (Kind::Question, "Engineer is waiting for you"),
            (Kind::Failed, "Engineer did not finish"),
            (Kind::Finished, "Engineer finished"),
        ] {
            item.kind = kind;
            assert_eq!(notice(&item).title, title);
        }
        (item.agent, item.who) = (None, None);
        assert_eq!(notice(&item).title, "Shop · eng");
    }
}
