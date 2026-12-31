//! The project's boards: the work the project needs, who has each piece and how far it is. One
//! [`Board`] per goal ("Launch the site", "Chapter 3"), kept across chats, agent runs, restarts
//! and team changes. The person and the agents change the same [`WorkItem`]s; a front-end draws
//! them (columns, a list, a report).
//!
//! An item is an outcome ("Draft chapter 3"), not a run. A task is one agent's run toward it:
//! handing an item to an agent creates a task linked to it, and the orchestrator keeps the item
//! up to date from its tasks, so agents spend no calls on bookkeeping.
//!
//! | Rule | Why |
//! |---|---|
//! | A task linked to an item moves it to `doing` with that agent as owner | the board shows who works on what without the agent saying so |
//! | An item an agent works on (an open task) cannot be handed to another agent | two agents never do the same work |
//! | A linked task that fails marks the item blocked, in calm words ([`calm`]) | the failure is seen where the work is tracked; its reason stays on the task |
//! | The last open linked task finishing moves the item to `done` | done means done; the planner may move it back |
//! | A worker's brief carries its item: title, note, the last steps | an agent continues work another agent or session left |
//! | The log keeps the last [`LOG_KEPT`] steps of activity | history is a summary, not a transcript |
//! | Comments are kept apart, the last [`COMMENTS_KEPT`] | activity never pushes out what was said |

use serde::{Deserialize, Serialize};

use crate::brief::clip;
use crate::record::{now_ms, stopped_words, TaskRecord};

/// The record kind items are stored under, per project.
pub(crate) const WORK: &str = "orch_work";

/// The record kind boards are stored under, per project.
pub(crate) const BOARD: &str = "orch_board";

/// The goal of the board items made before boards had goals join.
pub const FIRST_GOAL: &str = "Board";

/// The owner that stands for the person.
pub const PERSON: &str = "user";

/// Whether a name stands for the person (or their conversation) on the board, so an agent with
/// that name cannot act as an agent there.
pub fn names_the_person(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        PERSON | "you" | "person" | "chat"
    )
}

/// The owners an agent may give an item from its own board actions: nobody, itself, the person.
/// Another agent gets work through a delegation or a start, which links a task to the item.
pub(crate) fn agent_owner(agent: &str, owner: Option<&str>) -> Result<(), crate::OrchError> {
    match owner.map(str::trim) {
        None | Some("") => Ok(()),
        Some(o) if o == agent || matches!(o, PERSON | "you" | "person") => Ok(()),
        Some(o) => Err(crate::OrchError::NotAllowed(format!(
            "an item's owner can be you or user, not `{o}`; to give work to another agent, delegate or start it"
        ))),
    }
}

/// Steps of activity kept in an item's log.
pub const LOG_KEPT: usize = 30;

/// Comments kept in an item's log, beside its activity.
pub const COMMENTS_KEPT: usize = 50;

/// The longest comment, in characters.
pub const COMMENT: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkState {
    #[default]
    Todo,
    Doing,
    Done,
}

/// What happens to an item's column. [`transition`] says where each leaves it. A run that
/// waits for the person, a restart, or an agent that takes or leaves the item moves nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkEvent {
    /// A run of it began or goes on: started, handed on, run again.
    Start,
    /// A run ended well.
    Finish,
    /// A run was cancelled. `done`: the item was made for that run alone.
    Cancel { done: bool },
    /// A run made for this item alone failed or stopped early.
    Close,
    /// The person, their chat or an agent moved it.
    Move(WorkState),
}

/// A move while a run works on the item.
#[derive(Debug, thiserror::Error)]
#[error("a run is working on this item")]
pub(crate) struct Refused;

impl From<Refused> for crate::OrchError {
    fn from(refused: Refused) -> Self {
        Self::InProgress(refused.to_string())
    }
}

/// The one place that says how an item changes column. `working`: another run of it works.
pub(crate) fn transition(
    state: WorkState,
    event: WorkEvent,
    working: bool,
) -> Result<WorkState, Refused> {
    use WorkEvent as E;
    use WorkState as S;
    Ok(match (state, event) {
        (_, E::Start) => S::Doing,
        (state, E::Move(to)) if to == state => state,
        (_, E::Move(_)) if working => return Err(Refused),
        (_, E::Move(to)) => to,
        (state, _) if working => state,
        (S::Done, _) | (_, E::Finish | E::Close | E::Cancel { done: true }) => S::Done,
        (_, E::Cancel { .. }) => S::Todo,
    })
}

/// What a task is to the person, the one word every screen shows: [`WorkState`] is what the
/// board keeps, and this reads its runs too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Todo,
    Doing,
    /// It waits for the person.
    Ask,
    /// Its run ended without finishing it, and nothing works on it now.
    Stopped,
    Done,
}

impl WorkItem {
    /// `runs` are the records of its tasks; one that is gone is left out.
    pub fn status<'a>(&self, runs: impl Iterator<Item = &'a TaskRecord>) -> TaskStatus {
        if self.state == WorkState::Done {
            return TaskStatus::Done;
        }
        let runs: Vec<_> = runs.collect();
        let mut live = runs.iter().filter(|run| !run.state.is_final()).peekable();
        let none_live = live.peek().is_none();
        let asks = live.any(|run| run.question.as_ref().is_some_and(|q| q.answer.is_none()));
        let blocked = self.blocked.as_ref().is_some_and(|why| !why.is_empty());
        if asks || self.needs_person() {
            TaskStatus::Ask
        } else if self.state == WorkState::Todo {
            TaskStatus::Todo
        } else if blocked && !runs.is_empty() && none_live {
            TaskStatus::Stopped
        } else {
            TaskStatus::Doing
        }
    }
}

impl WorkState {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkState::Todo => "todo",
            WorkState::Doing => "doing",
            WorkState::Done => "done",
        }
    }
    /// The column's name.
    pub fn label(self) -> &'static str {
        match self {
            WorkState::Todo => "To do",
            WorkState::Doing => "In progress",
            WorkState::Done => "Done",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().replace(['-', '_'], " ").as_str() {
            "todo" | "to do" => Some(WorkState::Todo),
            "doing" | "in progress" | "progress" => Some(WorkState::Doing),
            "done" => Some(WorkState::Done),
            _ => None,
        }
    }
    pub const ALL: [WorkState; 3] = [WorkState::Todo, WorkState::Doing, WorkState::Done];
}

/// One step in an item's history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkStep {
    pub at_ms: u64,
    /// An agent's name, [`PERSON`], or `chat` for the person's conversation.
    pub by: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "StepKind::is_activity")]
    pub kind: StepKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// What happened to the item.
    #[default]
    Activity,
    /// What someone says about the work.
    Comment,
}

impl StepKind {
    fn is_activity(&self) -> bool {
        *self == StepKind::Activity
    }

    fn kept(self) -> usize {
        match self {
            StepKind::Activity => LOG_KEPT,
            StepKind::Comment => COMMENTS_KEPT,
        }
    }
}

/// The work toward one goal. Its items carry its id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// `b-` and eight hex digits.
    pub id: String,
    pub project: String,
    pub goal: String,
    /// Who made it: an agent, [`PERSON`], or `chat`.
    #[serde(default)]
    pub by: String,
    /// The chat whose conversation made it, so that chat's window shows it.
    #[serde(default)]
    pub chat: Option<String>,
    pub created_ms: u64,
    /// Its page: what is known and decided about the goal, as Markdown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// The folder the person keeps its page in; empty for none. A folder is only this name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

/// When an item is due. Kept as text that starts with the local day and time, so that a reader
/// that knows only days still finds the day in its first ten characters.
#[derive(Clone, Debug, PartialEq)]
pub enum Due {
    /// `2026-12-28`
    Day(jiff::civil::Date),
    /// `2026-12-28T15:00:00+01:00[Europe/Madrid]`; the offset may be left out when it is given.
    At(jiff::Zoned),
}

impl Due {
    pub fn parse(text: &str) -> Option<Due> {
        let due = match text.parse().map(Due::Day) {
            Ok(day) if text.len() == 10 => day,
            _ => Due::At(text.parse().ok()?),
        };
        (1970..=9998).contains(&due.day().year()).then_some(due)
    }

    pub fn day(&self) -> jiff::civil::Date {
        match self {
            Due::Day(day) => *day,
            Due::At(at) => at.date(),
        }
    }

    /// Its day is still to come here.
    pub fn ahead(&self) -> bool {
        self.day() > jiff::Zoned::now().date()
    }

    /// For a day alone, the first hour an agent starts work given it (`startOn` on the page).
    pub fn start(&self) -> Option<String> {
        let Due::Day(day) = self else { return None };
        let zone = jiff::tz::TimeZone::system();
        let at = day.at(9, 0, 0, 0).to_zoned(zone).ok()?;
        Some(at.to_string())
    }
}

impl std::fmt::Display for Due {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Due::Day(day) => day.fmt(f),
            Due::At(at) => at.fmt(f),
        }
    }
}

/// The longest title of an item or goal made from words, in characters.
pub const TITLE: usize = 80;

/// The longest description of an item, in characters.
pub const NOTE: usize = 8_000;

/// The line of work that failed: the reason stays on the task and in its chat.
pub(crate) const FAILED: &str = "It did not finish.";

/// What a person reads on an item for the error that ended its work: never a task's id, a
/// limit's name or a time (ADR 0172).
pub(crate) fn calm(error: &str) -> &'static str {
    stopped_words(error).unwrap_or(FAILED)
}

/// The one way words become an item's title and description. Words that fit on one line of
/// [`TITLE`] characters are the title. Longer words give a title of their first line, sentence
/// or whole words, and all of them go into the description, before the `note` given. Nothing
/// is cut from the description: see [`described`] and [`fitting`].
pub fn titled(words: &str, note: &str) -> (String, String) {
    let words = words.trim();
    if words.chars().count() <= TITLE && !words.contains('\n') {
        return (words.to_string(), note.trim().to_string());
    }
    let note = match note.trim() {
        "" => words.to_string(),
        note if note.starts_with(words) => note.to_string(),
        note => format!("{words}\n\n{note}"),
    };
    (short(words), note)
}

/// [`titled`] for words the person or an agent writes: a description over [`NOTE`] is refused.
pub(crate) fn described(words: &str, note: &str) -> Result<(String, String), crate::OrchError> {
    let (title, note) = titled(words, note);
    if note.chars().count() > NOTE {
        return Err(crate::OrchError::DescriptionTooLong { limit: NOTE });
    }
    Ok((title, note))
}

/// A description made from a brief: up to its last whole line that fits [`NOTE`]. The task
/// holds all of it.
pub(crate) fn fitting(words: &str) -> String {
    let Some((end, _)) = words.char_indices().nth(NOTE) else {
        return words.to_string();
    };
    let head = &words[..end];
    let at = match words[end..].starts_with('\n') {
        true => end,
        false => head.rfind('\n').or_else(|| head.rfind(' ')).unwrap_or(end),
    };
    words[..at].trim_end().to_string()
}

fn short(words: &str) -> String {
    let line = words
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = |text: &str| text.trim_end_matches(['.', ':', ',', ';', ' ']).to_string();
    let Some((limit, next)) = line.char_indices().nth(TITLE) else {
        return end(&line);
    };
    let sentence = line[..limit + next.len_utf8()]
        .match_indices([' '])
        .find(|(at, _)| {
            line[..*at].ends_with(['.', '!', '?'])
                && !line[at + 1..].starts_with(char::is_lowercase)
        });
    if let Some((at, _)) = sentence {
        return end(&line[..at]);
    }
    let head = &line[..limit + next.len_utf8()];
    let at = [", ", ": ", "; "]
        .iter()
        .filter_map(|mark| head.rfind(mark))
        .max()
        .filter(|at| line[..*at].chars().count() >= TITLE / 2)
        .or_else(|| head.rfind(' '))
        .unwrap_or(limit);
    end(&line[..at])
}

/// An item as it is read. Records saved before titles were whole and lines were calm hold a
/// hand-off's title cut with "…", a failure's own words and task ids: the title is made again
/// from the brief of its task, the rest is said calmly. Nothing of this is stored.
pub(crate) fn shown<'a>(item: &mut WorkItem, task: impl Fn(&str) -> Option<&'a TaskRecord>) {
    let tasks: Vec<&TaskRecord> = item.tasks.iter().filter_map(|id| task(id)).collect();
    if let Some(stem) = item.title.strip_suffix('…').filter(|_| item.handed) {
        let brief = tasks
            .iter()
            .map(|t| ark_runtime::scrub_text(t.objective.trim()))
            .find(|objective| objective.starts_with(stem));
        if let Some(brief) = brief {
            let (title, note) = titled(&brief, "");
            item.title = title;
            if item.note.is_empty() {
                item.note = fitting(&note);
            }
        }
    }
    let is_task = |id: &str| {
        id.strip_prefix("t-")
            .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|c| c.is_ascii_hexdigit()))
    };
    let stored = |text: &str| match text.split_once(" failed: ") {
        Some((id, error)) if is_task(id) => Some(calm(error)),
        _ => stopped_words(text).or_else(|| {
            tasks
                .iter()
                .any(|t| t.error.as_deref() == Some(text))
                .then_some(FAILED)
        }),
    };
    if let Some(words) = item.blocked.as_deref().and_then(stored) {
        item.blocked = Some(words.to_string());
    }
    for step in item.log.iter_mut().filter(|step| step.kind.is_activity()) {
        let text = step.text.strip_prefix("blocked: ").unwrap_or(&step.text);
        if let Some(words) = stored(text) {
            step.text = words.to_string();
        }
        for id in &item.tasks {
            step.text = step.text.replace(id.as_str(), "it");
        }
    }
}

/// The longest page of a board, in bytes.
pub const BODY_MAX: usize = 64 * 1024;

/// A change to a board; `None` leaves a field as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BoardChange {
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// The page `body` was written from: when it is no longer the board's, nothing is changed.
    #[serde(default)]
    pub was: Option<String>,
    /// Empty takes it out of its folder.
    #[serde(default)]
    pub folder: Option<String>,
}

impl BoardChange {
    pub fn goal(goal: impl Into<String>) -> Self {
        BoardChange {
            goal: Some(goal.into()),
            ..Default::default()
        }
    }
}

impl Board {
    pub(crate) fn new(project: &str, by: &str, goal: &str, chat: Option<String>) -> Self {
        Board {
            id: format!("b-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            project: project.to_string(),
            goal: clip(goal.trim(), 120),
            by: by.to_string(),
            chat,
            created_ms: now_ms(),
            body: String::new(),
            folder: String::new(),
        }
    }

    /// The same goal, in other words only by case and spaces.
    pub fn is_goal(&self, goal: &str) -> bool {
        let words = |s: &str| {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        match self.goal.strip_suffix('…') {
            // A goal cut before titles were whole: the request it was cut from. A short one
            // was written like that.
            Some(stem) if stem.len() > 24 => words(goal).starts_with(&words(stem)),
            _ => words(&self.goal) == words(goal),
        }
    }
}

/// A piece of the project's work. See the module docs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkItem {
    /// `w-` and eight hex digits.
    pub id: String,
    pub project: String,
    /// Its [`Board`]'s id.
    #[serde(default)]
    pub board: String,
    pub title: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    state: WorkState,
    /// An agent's name, [`PERSON`], or nobody.
    #[serde(default)]
    pub owner: Option<String>,
    /// What it waits for, in words, while it cannot go on.
    #[serde(default)]
    pub blocked: Option<String>,
    /// When it is due: a day (`YYYY-MM-DD`) or a time on one, with its zone (see [`Due`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    /// Tasks run for it, oldest first.
    #[serde(default)]
    pub tasks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub archived_by: Vec<String>,
    /// Its place in its column (lower first).
    #[serde(default)]
    pub rank: f64,
    #[serde(default)]
    pub log: Vec<WorkStep>,
    /// Who added it.
    #[serde(default)]
    pub by: String,
    pub created_ms: u64,
    #[serde(default)]
    pub updated_ms: u64,
    #[serde(default)]
    done_ms: Option<u64>,
    /// Made from a hand-off's brief alone (ADR 0134), not by the person or a planner.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub handed: bool,
    /// The program outside ARK it comes from (ADR 0163). A task run for it is work from outside.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub outside: String,
}

impl WorkItem {
    pub(crate) fn new(project: &str, board: &str, by: &str, words: &str) -> Self {
        let now = now_ms();
        let (title, note) = titled(words, "");
        let note = fitting(&note);
        let mut w = WorkItem {
            id: format!("w-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            project: project.to_string(),
            board: board.to_string(),
            title,
            note,
            state: WorkState::Todo,
            owner: None,
            blocked: None,
            due: None,
            tasks: Vec::new(),
            conversation: None,
            archived_by: Vec::new(),
            rank: 0.0,
            log: Vec::new(),
            by: by.to_string(),
            created_ms: now,
            updated_ms: now,
            done_ms: None,
            handed: false,
            outside: String::new(),
        };
        w.step(by, "added it");
        w
    }

    /// Waiting for the person: theirs, and blocked or left for them in To do by an agent.
    pub fn needs_person(&self) -> bool {
        let blocked = self.blocked.as_ref().is_some_and(|why| !why.is_empty());
        let asked =
            self.state == WorkState::Todo && !self.by.is_empty() && !names_the_person(&self.by);
        self.state != WorkState::Done && self.owner.as_deref() == Some(PERSON) && (blocked || asked)
    }

    pub(crate) fn step(&mut self, by: &str, text: impl Into<String>) {
        self.push(StepKind::Activity, by, clip(&text.into(), 300));
    }

    /// Say `by` started it on `objective`: only what the item's title and description do not.
    pub(crate) fn started(&mut self, by: &str, objective: &str) {
        let words = objective.trim();
        // A shortened title was made from these very words.
        let rest = match self.title.strip_suffix('…') {
            Some(stem) if words.starts_with(stem) => "",
            _ => words
                .strip_prefix(self.title.as_str())
                .filter(|rest| rest.is_empty() || rest.starts_with(['.', ':', '\n']))
                .map_or(words, |rest| rest.trim_start_matches(['.', ':']).trim()),
        };
        let said = match rest.is_empty() || rest == self.note.trim() {
            true => "started it".to_string(),
            false => format!("started it: {}", clip(rest, 100)),
        };
        self.step(by, said);
    }

    /// The one way a comment is made: secrets scrubbed, at most [`COMMENT`] characters of
    /// whole words.
    pub(crate) fn comment(&mut self, by: &str, words: &str) -> Result<(), crate::OrchError> {
        let words = ark_runtime::scrub_text(words.trim());
        if words.is_empty() {
            return Err(crate::OrchError::NotAllowed("a comment needs words".into()));
        }
        let text = match words.char_indices().nth(COMMENT) {
            None => words.as_str(),
            Some((end, next)) => {
                let head = &words[..end];
                let at = match next.is_whitespace() {
                    true => end,
                    false => head.rfind(char::is_whitespace).unwrap_or(end),
                };
                words[..at].trim_end()
            }
        };
        self.push(StepKind::Comment, by, text.to_string());
        Ok(())
    }

    fn push(&mut self, kind: StepKind, by: &str, text: String) {
        self.log.push(WorkStep {
            at_ms: now_ms(),
            by: by.to_string(),
            text,
            kind,
        });
        if self.log.iter().filter(|step| step.kind == kind).count() > kind.kept() {
            if let Some(oldest) = self.log.iter().position(|step| step.kind == kind) {
                self.log.remove(oldest);
            }
        }
        self.updated_ms = now_ms();
    }

    pub fn state(&self) -> WorkState {
        self.state
    }

    pub fn done_ms(&self) -> Option<u64> {
        self.done_ms
    }

    /// The one place an item changes column ([`transition`]). `done_ms` is when it finished
    /// (`at_ms` as it enters Done), kept only in Done.
    pub(crate) fn apply(
        &mut self,
        event: WorkEvent,
        working: bool,
        at_ms: u64,
    ) -> Result<(), Refused> {
        let next = transition(self.state, event, working)?;
        if next != WorkState::Done {
            self.done_ms = None;
        } else if self.state != next {
            self.done_ms = Some(at_ms);
        }
        self.state = next;
        Ok(())
    }

    /// A run of it really starts: it is in progress and says so, once. Whether it changed.
    pub(crate) fn run_started(&mut self, run: &TaskRecord) -> Result<bool, Refused> {
        let said = self.log.iter().any(|step| {
            step.kind.is_activity()
                && step.by == run.owner
                && step.at_ms >= run.created_ms
                && step.text.starts_with("started it")
        });
        if said {
            return Ok(false);
        }
        self.apply(WorkEvent::Start, false, 0)?;
        self.blocked = None;
        self.step(&run.owner, "started it");
        Ok(true)
    }

    pub(crate) fn set_state(
        &mut self,
        by: &str,
        state: WorkState,
        working: bool,
    ) -> Result<(), Refused> {
        if self.state == state {
            return Ok(());
        }
        self.apply(WorkEvent::Move(state), working, now_ms())?;
        if state == WorkState::Done {
            self.blocked = None;
        }
        self.step(by, format!("moved it to {}", state.label()));
        Ok(())
    }

    pub(crate) fn set_owner(&mut self, by: &str, owner: Option<String>) {
        if self.owner == owner {
            return;
        }
        let text = match &owner {
            Some(o) if o == by => "took it".to_string(),
            Some(o) if o == PERSON => "gave it to the person".to_string(),
            Some(o) => format!("gave it to {o}"),
            None => "left it unassigned".to_string(),
        };
        self.owner = owner;
        self.step(by, text);
    }

    pub(crate) fn set_blocked(&mut self, by: &str, blocked: Option<String>) {
        let blocked = blocked.map(|b| clip(&b, 300)).filter(|b| !b.is_empty());
        if self.blocked == blocked {
            return;
        }
        let text = match &blocked {
            Some(b) => format!("blocked: {b}"),
            None => "unblocked".to_string(),
        };
        self.blocked = blocked;
        self.step(by, text);
    }

    /// One line for a list: `w-1a2b3c4d [doing, writer] Draft chapter 3 (blocked: …)`.
    pub fn line(&self) -> String {
        let mut s = format!("{} [{}", self.id, self.state.as_str());
        if let Some(o) = &self.owner {
            s.push_str(&format!(", {}", if o == PERSON { "the person" } else { o }));
        }
        s.push_str(&format!("] {}", self.title));
        if let Some(b) = &self.blocked {
            s.push_str(&format!(" (blocked: {})", clip(b, 120)));
        }
        s
    }
}

/// A change to an item; `None` leaves a field as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WorkChange {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub state: Option<WorkState>,
    /// An agent, [`PERSON`], or empty for nobody.
    #[serde(default)]
    pub owner: Option<String>,
    /// What it waits for; empty clears it.
    #[serde(default)]
    pub blocked: Option<String>,
    /// When it is due, as [`Due`] reads it; empty clears it.
    #[serde(default)]
    pub due: Option<String>,
    /// Put it before this item in its column; with `state` and no `before`, at the end.
    #[serde(default)]
    pub before: Option<String>,
    /// The board it goes on (an id); a new item without one goes on the latest board.
    #[serde(default)]
    pub board: Option<String>,
    /// Words about the work, kept in its log ([`StepKind::Comment`]).
    #[serde(default)]
    pub comment: Option<String>,
}

impl WorkChange {
    pub fn state(mut self, s: WorkState) -> Self {
        self.state = Some(s);
        self
    }
    pub fn owner(mut self, o: impl Into<String>) -> Self {
        self.owner = Some(o.into());
        self
    }
    pub fn blocked(mut self, b: impl Into<String>) -> Self {
        self.blocked = Some(b.into());
        self
    }
    pub fn due(mut self, day: impl Into<String>) -> Self {
        self.due = Some(day.into());
        self
    }
    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.note = Some(n.into());
        self
    }
    pub fn comment(mut self, words: impl Into<String>) -> Self {
        self.comment = Some(words.into());
        self
    }

    /// A comment and nothing else: it takes no item for its writer.
    pub(crate) fn only_comments(&self) -> bool {
        self.comment.is_some()
            && self.title.is_none()
            && self.note.is_none()
            && self.state.is_none()
            && self.owner.is_none()
            && self.blocked.is_none()
            && self.due.is_none()
            && self.before.is_none()
            && self.board.is_none()
    }
    pub fn title(mut self, t: impl Into<String>) -> Self {
        self.title = Some(t.into());
        self
    }
    pub fn before(mut self, id: impl Into<String>) -> Self {
        self.before = Some(id.into());
        self
    }
    pub fn board(mut self, id: impl Into<String>) -> Self {
        self.board = Some(id.into());
        self
    }
}

/// Items in board order: by column, then by place (Done: the latest first).
pub fn ordered(mut items: Vec<WorkItem>) -> Vec<WorkItem> {
    let col = |s: WorkState| WorkState::ALL.iter().position(|x| *x == s).unwrap_or(0);
    items.sort_by(|a, b| {
        col(a.state).cmp(&col(b.state)).then_with(|| {
            if a.state == WorkState::Done {
                b.done_ms.cmp(&a.done_ms)
            } else {
                a.rank
                    .partial_cmp(&b.rank)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.created_ms.cmp(&b.created_ms))
            }
        })
    });
    items
}

/// The rank that puts an item before `before` in `column` (sorted, without the item), or at
/// its end.
pub(crate) fn rank_before(column: &[&WorkItem], before: Option<&str>) -> f64 {
    let at = before.and_then(|b| column.iter().position(|w| w.id == b));
    match at {
        None => column.last().map_or(0.0, |w| w.rank + 1.0),
        Some(0) => column[0].rank - 1.0,
        Some(i) => (column[i - 1].rank + column[i].rank) / 2.0,
    }
}

/// One board's items in a few words: `4 to do, 2 in progress, 3 done, 1 blocked`.
pub fn counts(items: &[&WorkItem]) -> String {
    let n = |s: WorkState| items.iter().filter(|w| w.state == s).count();
    let blocked = items
        .iter()
        .filter(|w| w.state != WorkState::Done && w.blocked.is_some())
        .count();
    let mut s = format!(
        "{} to do, {} in progress, {} done",
        n(WorkState::Todo),
        n(WorkState::Doing),
        n(WorkState::Done)
    );
    if blocked > 0 {
        s.push_str(&format!(", {blocked} blocked"));
    }
    s
}

/// Boards listed in [`summary`]; the rest are counted.
pub const SUMMARY_BOARDS: usize = 6;

/// The boards in a few words, for a tool's description, the latest first:
/// `Boards: "Launch the site" (2 to do, 1 in progress, 0 done); "Chapter 3" (0 to do, 0 in progress, 3 done).`
pub fn summary(boards: &[Board], items: &[WorkItem]) -> String {
    if boards.is_empty() {
        return "There are no boards yet.".into();
    }
    let mut parts: Vec<String> = boards
        .iter()
        .take(SUMMARY_BOARDS)
        .map(|b| {
            let on: Vec<&WorkItem> = items.iter().filter(|w| w.board == b.id).collect();
            format!("\"{}\" ({})", b.goal, counts(&on))
        })
        .collect();
    if boards.len() > SUMMARY_BOARDS {
        parts.push(format!("{} older", boards.len() - SUMMARY_BOARDS));
    }
    format!("Boards: {}.", parts.join("; "))
}

/// Boards with the latest activity first: an item changed, or the board made.
pub fn latest_first(mut boards: Vec<Board>, items: &[WorkItem]) -> Vec<Board> {
    let last = |b: &Board| {
        items
            .iter()
            .filter(|w| w.board == b.id)
            .map(|w| w.updated_ms)
            .max()
            .unwrap_or(0)
            .max(b.created_ms)
    };
    boards.sort_by(|a, b| last(b).cmp(&last(a)).then_with(|| b.id.cmp(&a.id)));
    boards
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, state: WorkState, rank: f64) -> WorkItem {
        let mut w = WorkItem::new("p", "b", PERSON, id);
        w.id = id.into();
        w.apply(WorkEvent::Move(state), false, 0).unwrap();
        w.rank = rank;
        w
    }

    #[test]
    fn every_column_change_is_a_row_of_the_table() {
        use WorkEvent::{Cancel, Close, Finish, Move, Start};
        use WorkState::{Doing as I, Done as D, Todo as T};
        let (keep, gone) = (Cancel { done: false }, Cancel { done: true });
        // Where each event leaves a To do, a Doing and a Done item; `None` is refused.
        let row = |event, working, want: [Option<WorkState>; 3]| {
            for (from, want) in WorkState::ALL.into_iter().zip(want) {
                let got = transition(from, event, working).ok();
                assert_eq!(got, want, "{from:?} {event:?} working={working}");
            }
        };
        for working in [false, true] {
            row(Start, working, [Some(I); 3]);
        }
        row(Finish, false, [Some(D); 3]);
        row(Close, false, [Some(D); 3]);
        row(keep, false, [Some(T), Some(T), Some(D)]);
        row(gone, false, [Some(D); 3]);
        for event in [Finish, Close, keep, gone] {
            row(event, true, [Some(T), Some(I), Some(D)]);
        }
        for to in WorkState::ALL {
            row(Move(to), false, [Some(to); 3]);
            let same = |from| (from == to).then_some(to);
            row(Move(to), true, [same(T), same(I), same(D)]);
        }
    }

    #[test]
    fn a_task_has_one_status_for_every_screen() {
        use TaskStatus::{Ask, Doing, Done, Stopped, Todo};
        use WorkState as W;
        let run = |state: &str, asks: bool| {
            let spec = crate::spec::TaskSpec::new("x");
            let (origin, budget) = (crate::record::Origin::External, Default::default());
            let new = TaskRecord::queued(
                "t".into(),
                "p".into(),
                "w".into(),
                &spec,
                origin,
                budget,
                vec![],
            );
            let mut stored = serde_json::to_value(new).unwrap();
            stored["state"] = state.into();
            if asks {
                stored["question"] = serde_json::json!({"id": "q", "asked_ms": 1, "request": {
                    "action": "a", "summary": "s", "risk": "observe", "input": {},
                    "class": "c", "preview": "p"}});
            }
            serde_json::from_value::<TaskRecord>(stored).unwrap()
        };
        let (live, over, asking) = (
            run("running", false),
            run("failed", false),
            run("waiting", true),
        );
        let ended_asking = run("cancelled", true);
        for (state, owner, blocked, runs, want) in [
            (W::Todo, "ann", None, vec![], Todo),
            (W::Todo, "ann", Some("why"), vec![&over], Todo),
            (W::Todo, PERSON, Some("why"), vec![], Ask),
            (W::Doing, "ann", None, vec![&live], Doing),
            (W::Doing, "ann", None, vec![&over], Doing),
            (W::Doing, "ann", Some("why"), vec![&over], Stopped),
            (W::Doing, "ann", Some("why"), vec![&over, &live], Doing),
            (W::Doing, "ann", Some("why"), vec![], Doing),
            (W::Doing, "ann", Some(""), vec![&over], Doing),
            (W::Doing, PERSON, Some("why"), vec![&over], Ask),
            (W::Doing, "ann", None, vec![&asking], Ask),
            (W::Doing, "ann", Some("why"), vec![&ended_asking], Stopped),
            (W::Done, PERSON, Some("why"), vec![&asking], Done),
        ] {
            let mut w = item("w-1", state, 1.0);
            w.owner = Some(owner.into());
            w.blocked = blocked.map(str::to_string);
            let got = w.status(runs.iter().copied());
            assert_eq!(got, want, "{state:?} {owner} {blocked:?} {}", runs.len());
        }
        // A question an agent left the person in To do waits for them; their own list does not.
        for (state, owner, by, want) in [
            (W::Todo, PERSON, "cto", Ask),
            (W::Todo, PERSON, PERSON, Todo),
            (W::Todo, PERSON, "chat", Todo),
            (W::Todo, PERSON, "", Todo),
            (W::Todo, "ann", "cto", Todo),
            (W::Doing, PERSON, "cto", Doing),
            (W::Done, PERSON, "cto", Done),
        ] {
            let mut w = item("w-1", state, 1.0);
            w.owner = Some(owner.into());
            w.by = by.into();
            let got = (w.status(std::iter::empty()), w.needs_person());
            assert_eq!(got, (want, want == Ask), "{state:?} {owner} by {by:?}");
        }
    }

    #[test]
    fn activity_never_pushes_a_comment_out() {
        let mut w = item("w-1", WorkState::Doing, 1.0);
        w.comment("ann", "Starting with the prices.").unwrap();
        for n in 0..100 {
            w.step("ann", format!("step {n}"));
        }
        let said = |w: &WorkItem| {
            w.log
                .iter()
                .filter(|s| s.kind == StepKind::Comment)
                .map(|s| s.text.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(said(&w), ["Starting with the prices."]);
        assert_eq!(w.log.len(), LOG_KEPT + 1);
        for n in 0..=COMMENTS_KEPT {
            w.comment("ann", &format!("note {n}")).unwrap();
        }
        assert_eq!(said(&w).len(), COMMENTS_KEPT);
        assert_eq!(said(&w)[0], "note 1");
        assert_eq!(w.log.len(), LOG_KEPT + COMMENTS_KEPT);
    }

    #[test]
    fn a_comment_is_whole_words_without_secrets() {
        let mut w = item("w-1", WorkState::Doing, 1.0);
        w.comment("ann", &"word ".repeat(200)).unwrap();
        let long = &w.log.last().unwrap().text;
        assert!(long.len() <= COMMENT && long.ends_with("word"), "{long}");
        let key = format!("sk-ant-api03-{}", "a1B2".repeat(20));
        w.comment("ann", &format!("The key is {key}")).unwrap();
        assert!(!w.log.last().unwrap().text.contains(&key));
        assert!(w.comment("ann", "  ").is_err());
    }

    #[test]
    fn a_step_saved_before_comments_reads_and_is_written_as_it_was() {
        let old = serde_json::json!({ "at_ms": 1, "by": "ann", "text": "added it" });
        let step: WorkStep = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(step.kind, StepKind::Activity);
        assert_eq!(serde_json::to_value(&step).unwrap(), old);
        let mut w = item("w-1", WorkState::Doing, 1.0);
        w.comment("ann", "Stuck on the login.").unwrap();
        let said = serde_json::to_value(w.log.last().unwrap()).unwrap();
        assert_eq!(said["kind"], "comment");
    }

    #[test]
    fn ranks_put_an_item_between_its_neighbours() {
        let a = item("a", WorkState::Todo, 0.0);
        let b = item("b", WorkState::Todo, 1.0);
        let col = vec![&a, &b];
        assert_eq!(rank_before(&col, None), 2.0);
        assert_eq!(rank_before(&col, Some("a")), -1.0);
        assert_eq!(rank_before(&col, Some("b")), 0.5);
        assert_eq!(rank_before(&[], Some("x")), 0.0);
    }

    #[test]
    fn the_board_is_ordered_by_column_then_place_and_done_latest_first() {
        let mut d1 = item("d1", WorkState::Todo, 0.0);
        d1.apply(WorkEvent::Move(WorkState::Done), false, 1)
            .unwrap();
        let mut d2 = item("d2", WorkState::Todo, 0.0);
        d2.apply(WorkEvent::Move(WorkState::Done), false, 2)
            .unwrap();
        let v = ordered(vec![
            d1,
            item("t2", WorkState::Todo, 2.0),
            item("g", WorkState::Doing, 0.0),
            d2,
            item("t1", WorkState::Todo, 1.0),
        ]);
        let ids: Vec<&str> = v.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["t1", "t2", "g", "d2", "d1"]);
    }

    #[test]
    fn changes_leave_a_short_history() {
        let mut w = WorkItem::new("p", "b", "chat", "Draft chapter 3");
        w.set_owner("chat", Some("writer".into()));
        w.set_state("writer", WorkState::Doing, false).unwrap();
        w.set_state("writer", WorkState::Doing, false).unwrap();
        w.set_blocked("writer", Some("needs the outline".into()));
        w.set_owner("writer", Some(PERSON.into()));
        assert!(w.needs_person());
        w.set_state(PERSON, WorkState::Done, false).unwrap();
        assert!(w.blocked.is_none() && w.done_ms().is_some() && !w.needs_person());
        let steps: Vec<&str> = w.log.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            steps,
            [
                "added it",
                "gave it to writer",
                "moved it to In progress",
                "blocked: needs the outline",
                "gave it to the person",
                "moved it to Done"
            ]
        );
        for _ in 0..LOG_KEPT {
            w.step(PERSON, "x");
        }
        assert_eq!(w.log.len(), LOG_KEPT);
        assert_eq!(WorkState::parse("In progress"), Some(WorkState::Doing));
        assert_eq!(WorkState::parse("to-do"), Some(WorkState::Todo));
    }

    #[test]
    fn the_summary_names_each_board_by_its_goal() {
        let site = Board::new("p", "chat", "Launch the site", None);
        let book = Board::new("p", "chat", "Chapter 3", None);
        let mut a = WorkItem::new("p", &site.id, "chat", "Write the copy");
        a.blocked = Some("needs the logo".into());
        let mut b = WorkItem::new("p", &book.id, "chat", "Draft it");
        b.apply(WorkEvent::Move(WorkState::Done), false, 1).unwrap();
        assert_eq!(
            summary(&[site.clone(), book], &[a, b]),
            "Boards: \"Launch the site\" (1 to do, 0 in progress, 0 done, 1 blocked); \"Chapter 3\" (0 to do, 0 in progress, 1 done)."
        );
        assert_eq!(summary(&[], &[]), "There are no boards yet.");
        assert!(site.is_goal("  launch   THE site "));
        assert!(!site.is_goal("Launch the app"));
    }

    const BRIEF: &str = "Ajustar y verificar en navegador local las landings de demanda, en el worktree existente repo-landings-demanda (rama ark/landings-demanda, commit fe1c1e40).\n1. En los rubros...";

    #[test]
    fn long_words_give_a_whole_title_and_go_into_the_description() {
        let (title, note) = titled(BRIEF, "");
        assert_eq!(
            title,
            "Ajustar y verificar en navegador local las landings de demanda"
        );
        assert_eq!(note, BRIEF);
        assert_eq!(titled(BRIEF, &note).1, BRIEF, "not written twice");
        assert_eq!(
            titled("Fix the login page. Then deploy.\nDetails.", "Ask Rosa.").1,
            "Fix the login page. Then deploy.\nDetails.\n\nAsk Rosa."
        );
        assert_eq!(
            titled("Fix the login page. Then deploy.\nDetails.", "").0,
            "Fix the login page. Then deploy"
        );
        let two = "Fix the sign in page of the shop e.g. the button that does nothing. Then write the report of it for Rosa";
        assert_eq!(
            titled(two, "").0,
            "Fix the sign in page of the shop e.g. the button that does nothing"
        );
        let words = "word ".repeat(40);
        assert_eq!(titled(&words, "").0, "word ".repeat(16).trim());
        assert_eq!(titled(&"A".repeat(200), "").0, "A".repeat(TITLE));
        let exact = "é".repeat(TITLE);
        assert_eq!(titled(&exact, ""), (exact.clone(), String::new()));
        assert_eq!(
            titled("Write it.", "why"),
            ("Write it.".into(), "why".into())
        );
        assert_eq!(WorkItem::new("p", "b", PERSON, BRIEF).note, BRIEF);
    }

    #[test]
    fn an_old_record_is_shown_with_a_whole_title_and_calm_words() {
        let mut task: TaskRecord = serde_json::from_str(crate::record::tests::STORED).unwrap();
        task.objective = BRIEF.into();
        let mut item = item("a", WorkState::Doing, 0.0);
        item.handed = true;
        item.title = "Ajustar y verificar en navegador local las landings de…".into();
        item.tasks = vec![task.id.clone()];
        item.blocked = Some("t-5d43c7dd failed: budget exceeded: time: 3600s".into());
        item.step("w", "t-5d43c7dd failed: budget exceeded: time: 3600s");
        shown(&mut item, |id| (id == task.id).then_some(&task));
        assert_eq!(
            item.title,
            "Ajustar y verificar en navegador local las landings de demanda"
        );
        assert_eq!(item.note, BRIEF);
        let calm = "It stopped here before it was done.";
        item.step("w", format!("{} was cancelled", task.id));
        item.step("w", format!("started {}: Draft", task.id));
        let mut again = item.clone();
        shown(&mut again, |id| (id == task.id).then_some(&task));
        let steps: Vec<&str> = again.log.iter().map(|step| step.text.as_str()).collect();
        assert!(
            steps.ends_with(&["it was cancelled", "started it: Draft"]),
            "{steps:?}"
        );
        item.log.truncate(item.log.len() - 2);
        assert_eq!(item.blocked.as_deref(), Some(calm));
        assert_eq!(item.log.last().unwrap().text, calm);
        for (stored, said) in [
            ("t-1 failed: the model is down", FAILED),
            ("budget exceeded: tokens: 4007240 of 4000000", calm),
            ("needs the logo", "needs the logo"),
            ("the upload failed: ask Rosa", "the upload failed: ask Rosa"),
            ("t-shirt failed: the print", "t-shirt failed: the print"),
        ] {
            item.blocked = Some(stored.into());
            shown(&mut item, |_| None);
            assert_eq!(item.blocked.as_deref(), Some(said));
        }
    }

    #[test]
    fn a_title_the_person_ended_in_an_ellipsis_stays() {
        let mut task: TaskRecord = serde_json::from_str(crate::record::tests::STORED).unwrap();
        task.objective = BRIEF.into();
        let mut item = item("a", WorkState::Todo, 0.0);
        item.title = "Ajustar y verificar…".into();
        item.tasks = vec![task.id.clone()];
        shown(&mut item, |id| (id == task.id).then_some(&task));
        assert_eq!(item.title, "Ajustar y verificar…");
    }

    #[test]
    fn a_description_from_a_brief_ends_at_a_whole_line() {
        let brief = format!("Do it\n{}", "one more line of it\n".repeat(500));
        let note = WorkItem::new("p", "b", PERSON, &brief).note;
        assert!(
            note.len() <= NOTE && note.ends_with("one more line of it"),
            "{}",
            note.len()
        );
        assert!(brief.starts_with(&format!("{note}\n")));
        assert_eq!(fitting(&"a".repeat(NOTE + 1)).len(), NOTE);
    }

    #[test]
    fn a_goal_cut_before_titles_were_whole_is_still_the_same_goal() {
        let old = Board::new(
            "p",
            "chat",
            "Ajustar y verificar en navegador local las landings de…",
            None,
        );
        assert!(old.is_goal("Ajustar y verificar en navegador local las landings de demanda"));
        assert!(!old.is_goal("Ajustar y verificar otra cosa"));
        assert!(!Board::new("p", "chat", "Ideas…", None).is_goal("Ideas for the shop"));
    }

    #[test]
    fn done_ms_is_kept_only_while_an_item_is_done() {
        let mut w = item("a", WorkState::Todo, 0.0);
        w.apply(WorkEvent::Move(WorkState::Done), false, 7).unwrap();
        assert_eq!((w.state(), w.done_ms()), (WorkState::Done, Some(7)));
        w.apply(WorkEvent::Move(WorkState::Doing), false, 9)
            .unwrap();
        assert_eq!((w.state(), w.done_ms()), (WorkState::Doing, None));
    }

    #[test]
    fn an_item_saved_before_private_columns_loads_and_saves_the_same_json() {
        for (state, done) in [("todo", None), ("doing", None), ("done", Some(7u64))] {
            let mut saved = serde_json::to_value(item("a", WorkState::Todo, 2.0)).unwrap();
            saved["state"] = serde_json::json!(state);
            saved["done_ms"] = serde_json::json!(done);
            let loaded: WorkItem = serde_json::from_value(saved.clone()).unwrap();
            assert_eq!(loaded.done_ms(), done);
            assert_eq!(serde_json::to_value(loaded).unwrap(), saved);
        }
    }
}
