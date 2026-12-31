//! The orchestrator's state, as stored: one [`AgentRecord`] per agent and one [`TaskRecord`]
//! per task. The scheduler works from these records, and the graph is read from them, so a
//! view never keeps state of its own.

use ark_core::RuleRef;
use ark_runtime::{ApprovalDecision, ApprovalRequest, ContextReport};
use serde::{Deserialize, Serialize};

use crate::spec::{AgentSpec, Budget, StartedBy, TaskSpec};

/// How a run that hit the agent's daily token cap begins its error. It is not a failure of
/// the schedule, and it is not continued.
pub(crate) const WAITED_FOR_STOPPED: &str = "the task it runs after stopped early: ";
pub(crate) const BUDGET_EXCEEDED: &str = "budget exceeded: ";
pub(crate) const DAILY_LIMIT: &str = "Daily token limit reached";

pub use ark_os::time::now_ms;

/// What an agent is for. Stored on the agent when it is made, so every list reads it from the
/// agent itself (ADR 0120, amended 2026-11-28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    /// One of the person's agents: listed, messaged, given work.
    #[default]
    Colleague,
    /// Made by a schedule to run it (`agents.schedule` without `to`). It runs the schedule's
    /// work and is in no list of agents.
    ForSchedule,
}

impl AgentKind {
    pub fn is_colleague(&self) -> bool {
        *self == AgentKind::Colleague
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// No task running.
    Idle,
    /// Running a task.
    Running,
    /// Its task is waiting on tasks it delegated.
    Waiting,
    /// Takes no new work until resumed; a task it was running is suspended too.
    Suspended,
    /// Gone: takes no work, its model session is closed.
    Terminated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    /// Waiting for the tasks it runs after.
    Pending,
    /// Ready, waiting for its agent or for provider capacity (`waiting_on` says which).
    Queued,
    Running,
    /// Its agent is waiting on tasks it delegated.
    Waiting,
    /// Stopped by a suspend; runs again on resume.
    Suspended,
    Done,
    Failed,
    Cancelled,
}

impl TaskState {
    pub fn is_final(self) -> bool {
        matches!(
            self,
            TaskState::Done | TaskState::Failed | TaskState::Cancelled
        )
    }
    /// The state a new task starts in.
    pub(crate) fn initial(has_after: bool) -> Self {
        if has_after {
            TaskState::Pending
        } else {
            TaskState::Queued
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Pending => "pending",
            TaskState::Queued => "queued",
            TaskState::Running => "running",
            TaskState::Waiting => "waiting",
            TaskState::Suspended => "suspended",
            TaskState::Done => "done",
            TaskState::Failed => "failed",
            TaskState::Cancelled => "cancelled",
        }
    }
}

/// How a task ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done,
    Failed,
    Cancelled,
}

impl Outcome {
    pub(crate) fn state(self) -> TaskState {
        match self {
            Outcome::Done => TaskState::Done,
            Outcome::Failed => TaskState::Failed,
            Outcome::Cancelled => TaskState::Cancelled,
        }
    }
}

/// What happens to a task. [`transition`] says which state each leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaskEvent {
    /// Waits for the tasks it runs after.
    Block,
    /// Ready, waiting for its agent or for provider capacity.
    Queue,
    /// Its agent was suspended.
    Suspend,
    /// A run began or went on.
    Start,
    /// Its run waits on tasks it delegated, or on an answer.
    Park,
    /// Its end could not be stored yet: it waits and tries again.
    Stall,
    /// The process restarted: it waits for an answer, stays suspended or is queued again.
    Restart {
        asking: bool,
    },
    End(Outcome),
    /// A result was kept for a task that did not end as done: it runs again from there.
    Reopen,
    /// The person runs a failed or cancelled task again.
    Retry,
}

/// A change no row of [`transition`] allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a task that is {} cannot take {event:?}", .from.as_str())]
pub(crate) struct Refused {
    pub(crate) from: TaskState,
    pub(crate) event: TaskEvent,
}

impl Refused {
    /// A refusal at a call site that has no one to tell: log it and keep the state.
    pub(crate) fn report(&self, task: &str) {
        tracing::error!(task, state = self.from.as_str(), event = ?self.event, "task change refused");
        debug_assert!(false, "task {task}: {self}");
    }
}

/// The one place that says how a task changes state. A final state takes nothing but a
/// person's retry, a kept result reopening it, and an end.
pub(crate) fn transition(state: TaskState, event: TaskEvent) -> Result<TaskState, Refused> {
    use TaskEvent as E;
    use TaskState as S;
    let next = match (state, event) {
        // An end overwrites a final state: a stop the store recorded, then the run's own end.
        (_, E::End(outcome)) => Some(outcome.state()),
        (S::Failed | S::Cancelled, E::Reopen | E::Retry) => Some(S::Queued),
        (state, _) if state.is_final() => None,
        (_, E::Block) => Some(S::Pending),
        (_, E::Queue) => Some(S::Queued),
        (_, E::Suspend) => Some(S::Suspended),
        (_, E::Start) => Some(S::Running),
        (S::Running | S::Waiting, E::Park) => Some(S::Waiting),
        (_, E::Stall) => Some(S::Waiting),
        (_, E::Restart { asking: true }) => Some(S::Waiting),
        (S::Suspended, E::Restart { asking: false }) => Some(S::Suspended),
        (_, E::Restart { asking: false }) => Some(S::Queued),
        _ => None,
    };
    next.ok_or(Refused { from: state, event })
}

/// Why a task ended (ADR 0159): one word a client does not have to work out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Completed,
    /// Ended on its step limit or a stall before the agent answered on its own.
    RanOut,
    /// Ended for going in circles.
    Looped,
    /// A limit of time, tokens or model calls.
    Budget,
    Cancelled,
    Failed,
    /// A file it was to leave is missing ([`TaskRecord::missing`]).
    Incomplete,
}

impl End {
    pub fn as_str(self) -> &'static str {
        match self {
            End::Completed => "completed",
            End::RanOut => "ran_out",
            End::Looped => "looped",
            End::Budget => "budget",
            End::Cancelled => "cancelled",
            End::Failed => "failed",
            End::Incomplete => "incomplete",
        }
    }
}

/// What a person reads for the error of a run that one of its limits ended (ADR 0172): why it
/// stopped, without the limit's name. `None` for any other error.
pub fn stopped_words(error: &str) -> Option<&'static str> {
    if error.starts_with(DAILY_LIMIT) {
        return Some("It has done its work for today. It goes on tomorrow.");
    }
    if error.starts_with(WAITED_FOR_STOPPED) {
        return Some("The work it was waiting for stopped early, so it did not start.");
    }
    let limit = error.strip_prefix(BUDGET_EXCEEDED)?;
    Some(if limit.starts_with("silence") {
        "Nothing new was happening, so it stopped here."
    } else {
        "It stopped here before it was done."
    })
}

/// Who created a task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Origin {
    /// The application (or a person through it).
    External,
    /// An agent, from inside one of its tasks.
    Agent { agent: String, task: String },
}

/// Token and call counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub model_calls: u32,
    pub tool_calls: u32,
    pub steps: u32,
    /// False once any call's usage was estimated.
    #[serde(default = "yes")]
    pub measured: bool,
    /// What the work cost as its agent reported it, in millionths of a US dollar (an agent
    /// program that reports cost; ARK's own agent's cost comes from its model calls).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_micro_usd: u64,
    /// How many times the person was asked.
    #[serde(default, skip_serializing_if = "is_zero32")]
    pub asked: u32,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_zero32(n: &u32) -> bool {
    *n == 0
}

/// Nothing counted yet, so nothing estimated: `measured` only turns false when a call's usage
/// was estimated. (A derived default started false and no task ever read as measured.)
impl Default for Usage {
    fn default() -> Self {
        Usage {
            prompt_tokens: 0,
            completion_tokens: 0,
            cached_tokens: 0,
            model_calls: 0,
            tool_calls: 0,
            steps: 0,
            measured: true,
            cost_micro_usd: 0,
            asked: 0,
        }
    }
}

impl Usage {
    pub fn tokens(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }
    /// What a token limit counts: each step sends the whole conversation again, so the part the
    /// provider kept from the step before is not new work.
    pub fn new_tokens(&self) -> u64 {
        self.tokens().saturating_sub(self.cached_tokens)
    }
    pub fn add(&mut self, o: &Usage) {
        self.prompt_tokens += o.prompt_tokens;
        self.completion_tokens += o.completion_tokens;
        self.cached_tokens += o.cached_tokens;
        self.model_calls += o.model_calls;
        self.tool_calls += o.tool_calls;
        self.steps += o.steps;
        self.measured &= o.measured;
        self.cost_micro_usd += o.cost_micro_usd;
        self.asked += o.asked;
    }
}

/// One tool call of a task, kept on the task for inspection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub id: String,
    pub action: String,
    /// `None` while it runs.
    pub ok: Option<bool>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub invocation: String,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    /// Reused an earlier result instead of running.
    #[serde(default)]
    pub reused: bool,
}

/// The call an agent is making, or made last, in the task it runs now (ADR 0036). Kept by the
/// orchestrator from the run's events, so every client shows the same "doing now".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub task: String,
    pub action: String,
    /// The input as the model gave it, long strings clipped.
    pub input: serde_json::Value,
    pub since_ms: u64,
}

/// A question a task waits for the person to answer. It is kept on the task, so any client
/// answers it and a restart does not lose it (ADR 0036).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub request: ApprovalRequest,
    pub asked_ms: u64,
    /// An answer given after the run that asked had stopped (a restart). The task runs again,
    /// and this answers the same call when it asks again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<ApprovalDecision>,
    #[serde(default, skip_serializing_if = "Yes::anywhere")]
    pub yes: Yes,
}

/// Where a yes to a question can come from. Changed only by [`Question::needs_here`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Yes {
    #[default]
    Anywhere,
    /// A yes starts work on this computer that has not finished. Elsewhere it is refused with
    /// this line, and after a restart the call is asked again.
    Here(String),
}

impl Yes {
    fn anywhere(&self) -> bool {
        *self == Yes::Anywhere
    }
}

/// A call that did not run because nobody answered its question.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Missed {
    /// The question that closed; empty when the call was refused without asking.
    pub question: String,
    /// The call's digest ([`Decision::key_of`]).
    pub call: String,
    pub request: ApprovalRequest,
    pub closed_ms: u64,
}

/// An answer the person gave in a task. When the process stops under the task, the run that
/// continues it takes the answer for the same call instead of asking again (`carry`); a pause, a
/// retry or a new run asks again.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    /// A digest of the call: its action and input (the input can hold a file's content).
    pub key: String,
    pub decision: ApprovalDecision,
    /// The run (`TaskRecord::attempts`) it was given in.
    pub attempt: u32,
    /// The process stopped in that run: the next run continues it.
    #[serde(default)]
    pub carry: bool,
}

impl Decision {
    /// The digest of a call, as `key` holds it.
    pub fn key_of(action: &str, input: &serde_json::Value) -> String {
        let mut h = blake3::Hasher::new();
        h.update(action.as_bytes());
        h.update(b"\n");
        h.update(input.to_string().as_bytes());
        h.finalize().to_hex()[..32].to_string()
    }
}

impl Question {
    /// Still waiting for the person.
    pub fn open(&self) -> bool {
        self.answer.is_none()
    }

    pub(crate) fn needs_here(&mut self, line: Option<&str>) {
        self.yes = line.map_or(Yes::Anywhere, |line| Yes::Here(line.into()));
    }
}

/// Tool calls kept per task; older ones stay in the event log.
pub const TOOL_CALLS_KEPT: usize = 50;

/// An artifact a task produced or was given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_request: Option<String>,
    pub name: String,
    /// The orchestrator's project.
    pub project: String,
    /// The agent's own project: its working state, evidence and conversation.
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_root: Option<String>,
    pub spec: AgentSpec,
    /// What it is for. Older records are colleagues; a schedule's own agent is marked when the
    /// project loads.
    #[serde(default, skip_serializing_if = "AgentKind::is_colleague")]
    pub kind: AgentKind,
    pub state: AgentState,
    /// The first of `running`, written for older readers. Read only to migrate a record.
    #[serde(default)]
    pub current_task: Option<String>,
    /// The tasks it runs now, at most one per conversation. The only record of what runs.
    #[serde(default)]
    pub running: Vec<String>,
    /// Its ARK conversation session (carry-over between its tasks).
    #[serde(default)]
    pub session: Option<String>,
    /// The model it runs on, as resolved (`claude:sonnet`).
    #[serde(default)]
    pub model: String,
    /// The account whose capacity it draws on.
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub usage: Usage,
    #[serde(default)]
    pub tasks_done: u32,
    #[serde(default)]
    pub tasks_failed: u32,
    /// The last request it assembled, by source.
    #[serde(default)]
    pub last_context: Option<ContextReport>,
    /// Messages not yet delivered (it had no running task); they go in its next brief.
    #[serde(default)]
    pub inbox: Vec<Mail>,
    pub created_ms: u64,
    #[serde(default)]
    pub updated_ms: u64,
    /// The local day (`YYYY-MM-DD`) `unattended_tokens` counts, and the tokens its scheduled
    /// runs spent that day (ADR 0154).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unattended_day: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unattended_tokens: u64,
    /// The moves this agent went through, oldest first (ADR 0114).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<String>,
}

impl AgentRecord {
    /// One of the person's agents, not one a schedule made for itself.
    pub fn is_colleague(&self) -> bool {
        self.kind.is_colleague()
    }

    /// The model it runs on: the one chosen for it, else the one it follows. A chosen one names its
    /// provider (`ollama:tiny:1b`); `model` may hold only the provider's own name for it.
    pub fn runs_on(&self) -> &str {
        self.spec.model.as_deref().unwrap_or(&self.model)
    }

    /// It runs on an agent program (`agent:<name>`), which holds one conversation.
    pub fn on_program(&self) -> bool {
        self.spec
            .model
            .as_deref()
            .and_then(ark_runtime::worker::parse_spec)
            .is_some()
    }

    /// `task` runs now.
    pub(crate) fn start_running(&mut self, task: &str) {
        if !self.running.iter().any(|t| t == task) {
            self.running.push(task.to_string());
        }
        self.current_task = self.running.first().cloned();
    }

    /// `task` no longer runs.
    pub(crate) fn stop_running(&mut self, task: &str) {
        self.running.retain(|t| t != task);
        self.current_task = self.running.first().cloned();
    }
}

/// A message between agents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mail {
    pub from: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub context: String,
    #[serde(default)]
    pub task: Option<String>,
    pub at_ms: u64,
    /// The conversation it is for ([`TaskRecord::thread`]); `None`: the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// The result of a colleague a person's chat turn started (ADR 0126): it continues that
    /// chat when no turn of it reads it first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub result: bool,
    /// Who sent it: another person's waits for a turn that is not on a sign-in lent to the
    /// owner (ADR 0149). An agent sends as the person its work is for.
    #[serde(default, skip_serializing_if = "StartedBy::is_unsaid")]
    pub by: StartedBy,
}

impl Mail {
    /// Whether a turn of the owner (`owners`) or of somebody else takes it; `owner_only`: the
    /// turn may run on a sign-in lent to the owner. A result goes back to the person whose work
    /// it is, also in a chat others write in; one kept before that was written goes to the next.
    pub(crate) fn enters(&self, owners: bool, owner_only: bool) -> bool {
        match (self.result, self.by) {
            (_, StartedBy::Unsaid) => true,
            (true, by) => by == StartedBy::of(owners),
            (false, by) => !owner_only || by == StartedBy::Owner,
        }
    }
}

/// A picture as it was when the task was admitted. The run reads the file again and fails when
/// it is another file (ADR 0121).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskImage {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub project: String,
    pub owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_key: Option<String>,
    /// The computer whose agent does this work (ADR 0140): this task only stands for it and
    /// never runs here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elsewhere: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission: Option<String>,
    /// Names the Automation run a task belonged to. Written by no code now; a stored task that
    /// has it is skipped when a project opens and left out of listings (ADR 0169).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The agent's own conversation it runs in ([`crate::TaskSpec::thread`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    pub objective: String,
    #[serde(default)]
    pub context: String,
    pub origin: Origin,
    /// The outside program the work comes from ([`crate::TaskSpec::outside`]), also on what it
    /// delegated.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub outside: String,
    /// The person typed it in a chat ([`crate::TaskSpec::person`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub person: bool,
    /// A group chat's driver submitted it ([`crate::TaskSpec::group_turn`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub group_turn: bool,
    /// Work handed on from another computer, with the sending turn's mode
    /// ([`crate::TaskSpec::handed`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed: Option<ark_core::ExecutionMode>,
    /// [`crate::TaskSpec::from_computer`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_computer: bool,
    /// [`crate::TaskSpec::started_by`].
    #[serde(default, skip_serializing_if = "StartedBy::is_unsaid")]
    pub started_by: StartedBy,
    /// The pictures the person attached, as admitted ([`crate::TaskSpec::images`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<TaskImage>,
    /// The task that delegated this one.
    #[serde(default)]
    pub parent: Option<String>,
    /// Tasks this one delegated, in order.
    #[serde(default)]
    pub children: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<ArtifactRef>,
    pub state: TaskState,
    /// Why it is not running: the tasks it waits for, the agent being busy, provider
    /// capacity, a suspend.
    #[serde(default)]
    pub waiting_on: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default = "one")]
    pub max_attempts: u32,
    #[serde(default)]
    pub budget: Budget,
    #[serde(default)]
    pub usage: Usage,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub outputs: Vec<ArtifactRef>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    /// Rules given to the agent for this task.
    #[serde(default)]
    pub rules: Vec<RuleRef>,
    #[serde(default)]
    pub rules_held_back: usize,
    /// What was added while it ran and reached the model: a run after a restart is told it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// Estimated tokens of the brief the agent received (its whole view of the task).
    #[serde(default)]
    pub brief_tokens: u32,
    /// The model the task ran on.
    #[serde(default)]
    pub model: String,
    pub created_ms: u64,
    #[serde(default)]
    pub started_ms: Option<u64>,
    #[serde(default)]
    pub finished_ms: Option<u64>,
    /// Time spent running (not queued or waiting), in milliseconds.
    #[serde(default)]
    pub run_ms: u64,
    /// The process running it, while it runs.
    #[serde(default)]
    pub pid: Option<u32>,
    /// When that process started, to tell it from a later one with the same pid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_start: Option<u64>,
    /// The schedule that started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// For a schedule's run: the time it is for (Unix ms). A run is never started twice for one
    /// time, also across a crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u64>,
    /// The wait before another try after a failure that may pass, doubling at each one
    /// ([`crate::TaskSpec::retry_after`]). `None`: half a second, doubling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_delay_ms: Option<u64>,
    /// When it tries again after a failure (Unix ms), while it waits; a restart waits too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at_ms: Option<u64>,
    /// The account whose usage limit it waits for, until `retry_at_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited_by: Option<String>,
    /// Its runs a usage limit ended. They are waits, not attempts.
    #[serde(default, skip_serializing_if = "no_waits")]
    pub limit_waits: u32,
    /// The board item it works on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// The chat its result is posted into when it ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_to: Option<String>,
    /// Its result is posted as the agent's own message ([`crate::TaskSpec::reply`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply: bool,
    /// Made by `work.later` ([`crate::TaskSpec::later`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub later: bool,
    /// The first turn of a chat the agent opened on another model (`agents.open_chat`, ADR 0152):
    /// its result continues the chat that asked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opened: bool,
    /// The person's own chat turn it continues after the colleagues started from that chat
    /// finished (ADR 0126). Set by the orchestrator only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continues: Option<String>,
    /// The work that handed it off ([`crate::TaskSpec::work`]); a turn that continues that
    /// work and takes it up writes its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    /// Its result reached the chat it reports to: as the answer to that chat's own wait for it,
    /// or as a post. Only a finished task's counts; a restart posts a result that did not
    /// (ADR 0038). A record saved before this field existed was reported when it finished.
    #[serde(default = "yes")]
    pub reported: bool,
    /// The question it waits for the person to answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    /// The answers given in this task, for its later runs ([`Decision`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<Decision>,
    /// The questions nobody answered in time: what did not run (ADR 0188).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<Missed>,
    /// The run ended on its step limit or a stall before the agent answered on its own: the
    /// work may not be done ([`ark_runtime::HarnessOutcome::ran_out`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ran_out: bool,
    /// The run was ended for going in circles (ADR 0154).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub looped: bool,
    /// The run of its schedule this one continues ([`TaskSpec::previous_run`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_run: Option<String>,
    /// The files it must leave ([`TaskSpec::expect`]), as admitted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect: Vec<String>,
    /// The patterns of `expect` no file written since the task started matched when it ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// The model that answered its last reasoning call (with a chain, ADR 0158, the one that
    /// answered), where [`model`](Self::model) is the one asked for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub used_model: String,
    /// Files its tool calls wrote (relative paths), without repeats, at most [`WRITTEN_KEPT`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub written: Vec<String>,
}

/// Paths [`TaskRecord::written`] keeps.
pub const WRITTEN_KEPT: usize = 200;

/// Add the `files` a tool call wrote to `written`: no repeats, at most [`WRITTEN_KEPT`]. One
/// rule for a task's record and for `-p --json` (ADR 0159).
pub fn keep_written(written: &mut Vec<String>, files: &[String]) {
    for file in files {
        if written.len() < WRITTEN_KEPT && !written.contains(file) {
            written.push(file.clone());
        }
    }
}

fn one() -> u32 {
    1
}

fn yes() -> bool {
    true
}

impl TaskRecord {
    /// A stored record as a list reads it: one that does not read is skipped with a warning, so
    /// it hides nothing else. `Err` is its id. A read of one task by id stays strict.
    pub(crate) fn listed(value: serde_json::Value) -> Result<Self, String> {
        Self::deserialize(&value).map_err(|error| {
            let id = value["id"].as_str().unwrap_or("?").to_string();
            tracing::warn!(task = %id, %error, "skipped a task record that does not read");
            id
        })
    }

    /// A turn of a chat with the agent: the person's own, a group chat's member turn, or work
    /// handed on from another computer. Not delegated or started by an agent, scheduled, Work,
    /// a board item's, or work already handed off by `work.later` (ADR 0118) or opened by
    /// `agents.open_chat` (ADR 0152).
    pub(crate) fn is_chat_turn(&self) -> bool {
        self.origin == Origin::External
            && (self.person || self.group_turn || self.handed.is_some())
            && self.run.is_none()
            && self.schedule.is_none()
            && self.conversation.is_none()
            && self.submission.is_none()
            && self.item.is_none()
            && !self.reply
            && !self.opened
    }

    /// The turn whose work this task is the result of: the turn that started it as a colleague
    /// (ADR 0126), or the turn that opened it as a chat (ADR 0152).
    pub(crate) fn started_from(&self) -> Option<&str> {
        match &self.origin {
            Origin::Agent { task, .. } => Some(task),
            Origin::External if self.opened => self.work.as_deref(),
            Origin::External => None,
        }
    }

    /// Whether the mode of the chat it runs in decides if it asks: the person's own turn there,
    /// one an agent on another computer handed over, or the continuation of either.
    pub(crate) fn follows_its_chat(&self) -> bool {
        self.outside.is_empty()
            && (self.own_chat_turn()
                || self.handed_turn()
                || (self.continues.is_some() && self.origin == Origin::External))
    }

    /// The person's own turn in a chat with the agent: a chat turn the person typed, not a group
    /// chat's member turn (ADR 0123).
    pub(crate) fn own_chat_turn(&self) -> bool {
        self.is_chat_turn() && self.person && !self.group_turn
    }

    /// Whether the owner of this ARK started this work, followed to its start (ADR 0149): their
    /// chat turn here, or what they made from a computer of theirs (a turn, a schedule, a group
    /// message), and the work that continues it or that its agents gave. Another person's, an
    /// outside program's and work whose start is not found are not. `task` looks up an earlier
    /// task by id.
    pub(crate) fn started_by_owner<'a>(
        &'a self,
        task: impl Fn(&str) -> Option<&'a TaskRecord>,
    ) -> bool {
        let mut at = self;
        // A chain is a few tasks long; a longer one is not followed.
        for _ in 0..32 {
            let elsewhere = at.from_computer || at.handed.is_some();
            if !at.outside.is_empty() || (elsewhere && at.started_by != StartedBy::Owner) {
                return false;
            }
            let before = at
                .started_from()
                .or(at.continues.as_deref())
                .or(at.work.as_deref().filter(|_| at.later));
            match before {
                Some(before) => match task(before) {
                    Some(before) => at = before,
                    None => return false,
                },
                None => {
                    return match at.started_by {
                        StartedBy::Owner => true,
                        StartedBy::Other => false,
                        StartedBy::Unsaid => at.own_chat_turn() || at.schedule.is_some(),
                    }
                }
            }
        }
        false
    }

    /// Somebody asks for this work again: it is that person's now, unless both are the owner.
    pub(crate) fn asked_again(&mut self) {
        self.from_computer |= ark_runtime::per_agent::serving_peer();
        if !ark_runtime::per_agent::owners_call() {
            self.started_by = StartedBy::Other;
        }
    }

    /// A chat turn that an agent on another computer handed on (ADR 0140): not the person's
    /// own, and run in the stricter of the sending turn's mode and its chat's.
    pub(crate) fn handed_turn(&self) -> bool {
        self.is_chat_turn() && self.handed.is_some()
    }

    /// Whether this finished task ends a request the person typed in an agent's chat that
    /// went to colleagues (ADR 0135): the last continuation of that turn, once it started no
    /// more colleagues, or the turn itself when it waited for the work it delegated and
    /// started none. `tasks` must hold the open tasks and every task that ended since the turn.
    pub fn ends_request(&self, tasks: &[TaskRecord]) -> bool {
        let turn = self.own_chat_turn() && !self.children.is_empty();
        if self.state != TaskState::Done || !(turn || self.continues.is_some()) {
            return false;
        }
        let started = |id: &str| {
            tasks
                .iter()
                .any(|t| t.parent.is_none() && t.started_from() == Some(id))
        };
        if started(&self.id) {
            return false;
        }
        if let (Origin::External, Some(turn)) = (&self.origin, &self.continues) {
            return !tasks.iter().any(|t| {
                t.continues.as_deref() == Some(turn.as_str())
                    && (t.created_ms, t.id.as_str()) > (self.created_ms, self.id.as_str())
            });
        }
        // A turn that a continuation carries on is not the end: the continuation is.
        if tasks
            .iter()
            .any(|t| t.continues.as_deref() == Some(self.id.as_str()))
        {
            return false;
        }
        let finished = self.finished_ms.unwrap_or(0);
        turn && self.children.iter().all(|c| {
            tasks
                .iter()
                .find(|t| &t.id == c)
                .is_some_and(|t| t.finished_ms.is_some_and(|f| f <= finished))
        })
    }

    pub(crate) fn apply(&mut self, event: TaskEvent) -> Result<(), Refused> {
        self.state = transition(self.state, event)?;
        if matches!(event, TaskEvent::Restart { .. }) {
            // Its install or sign-in did not finish: the next run asks again.
            self.question.take_if(|q| q.yes != Yes::Anywhere);
        }
        Ok(())
    }

    /// Whether it has a question the person has not answered.
    pub(crate) fn asking(&self) -> bool {
        self.question.as_ref().is_some_and(Question::open)
    }

    pub(crate) fn queued(
        id: String,
        project: String,
        owner: String,
        spec: &TaskSpec,
        origin: Origin,
        budget: Budget,
        inputs: Vec<ArtifactRef>,
    ) -> Self {
        Self {
            id,
            project,
            owner,
            handoff_key: None,
            elsewhere: None,
            submission: None,
            run: None,
            execution_scope: None,
            execution_owner: None,
            conversation: None,
            thread: spec.thread.clone(),
            objective: spec.objective.clone(),
            context: spec.context.clone(),
            origin,
            person: spec.person,
            outside: spec.outside.clone(),
            group_turn: spec.group_turn,
            handed: spec.handed,
            from_computer: spec.from_computer || ark_runtime::per_agent::serving_peer(),
            started_by: StartedBy::caller(),
            images: Vec::new(),
            parent: None,
            children: Vec::new(),
            after: spec.after.clone(),
            inputs,
            state: TaskState::initial(!spec.after.is_empty()),
            waiting_on: None,
            attempts: 0,
            max_attempts: spec.max_attempts.unwrap_or(1).max(1),
            budget,
            usage: Usage::default(),
            result: None,
            error: None,
            outputs: Vec::new(),
            tool_calls: Vec::new(),
            rules: Vec::new(),
            rules_held_back: 0,
            added: Vec::new(),
            brief_tokens: 0,
            model: String::new(),
            created_ms: now_ms(),
            started_ms: None,
            finished_ms: None,
            run_ms: 0,
            pid: None,
            pid_start: None,
            schedule: None,
            slot: None,
            retry_delay_ms: spec.retry_delay_ms,
            retry_at_ms: None,
            limited_by: None,
            limit_waits: 0,
            item: spec.item.clone(),
            report_to: spec.report_to.clone(),
            reply: spec.reply,
            later: spec.later,
            opened: spec.opened,
            continues: None,
            work: spec.work.clone(),
            reported: false,
            question: None,
            decisions: Vec::new(),
            missed: Vec::new(),
            ran_out: false,
            looped: false,
            previous_run: spec.previous_run.as_deref().map(str::to_string),
            expect: spec.expect.clone(),
            missing: Vec::new(),
            used_model: String::new(),
            written: Vec::new(),
        }
    }

    /// Whether it stopped for the agent's daily token cap.
    pub(crate) fn daily_capped(&self) -> bool {
        self.state == TaskState::Failed
            && self
                .error
                .as_deref()
                .is_some_and(|e| e.starts_with(DAILY_LIMIT))
    }

    /// Why a final task ended, in one word (ADR 0159); `None` while it is not final.
    pub fn end(&self) -> Option<End> {
        if !self.state.is_final() {
            return None;
        }
        let failed = self.state == TaskState::Failed;
        Some(if self.state == TaskState::Cancelled {
            End::Cancelled
        } else if self.daily_capped() {
            End::Failed
        } else if !self.missing.is_empty() {
            End::Incomplete
        } else if failed
            && self
                .error
                .as_deref()
                .is_some_and(|e| e.starts_with(BUDGET_EXCEEDED))
        {
            End::Budget
        } else if failed {
            End::Failed
        } else if self.looped {
            End::Looped
        } else if self.ran_out {
            End::RanOut
        } else {
            End::Completed
        })
    }

    /// Stopped before its work was done, by the person or by ARK: the person can continue it.
    pub fn goes_on(&self) -> bool {
        (self.state == TaskState::Cancelled && self.started_ms.is_some())
            || self.stopped_early().is_some()
    }

    /// Why a run stopped before its work was done, for the person: a limit ended it, or it went
    /// in circles. Not a failure: what it did is kept, and the next message in its chat goes on
    /// from there (ADR 0172). `None` for every other run.
    pub fn stopped_early(&self) -> Option<&'static str> {
        if self.state == TaskState::Failed {
            return self
                .error
                .as_deref()
                .filter(|_| self.missing.is_empty())
                .and_then(stopped_words);
        }
        match self.end()? {
            End::Looped => Some("It kept repeating the same step, so it stopped here."),
            End::RanOut => Some("It stopped here before it was done."),
            _ => None,
        }
    }

    /// Milliseconds from start to finish (or to now, while it runs).
    pub fn elapsed_ms(&self) -> u64 {
        match (self.started_ms, self.finished_ms) {
            (Some(s), Some(f)) => f.saturating_sub(s),
            (Some(s), None) => now_ms().saturating_sub(s),
            _ => 0,
        }
    }
}

fn no_waits(n: &u32) -> bool {
    *n == 0
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_run_that_stopped_early_says_why_without_the_name_of_its_limit() {
        for error in [
            "budget exceeded: time: 3600s",
            "budget exceeded: silence: nothing for 5400s",
            "budget exceeded: tokens: 4000120 of 4000000",
            "budget exceeded: model calls: 251 of 250",
            "Daily token limit reached: ceo used 20000001 of 20000000 tokens",
            "the task it runs after stopped early: t-00",
        ] {
            let words = stopped_words(error).unwrap().to_lowercase();
            for bad in ["budget", "exceeded", "error", "fail", "token", "00"] {
                assert!(!words.contains(bad), "{words}");
            }
        }
        assert_eq!(stopped_words("Provider unavailable"), None);
    }

    const EVENTS: [TaskEvent; 13] = [
        TaskEvent::Block,
        TaskEvent::Queue,
        TaskEvent::Suspend,
        TaskEvent::Start,
        TaskEvent::Park,
        TaskEvent::Stall,
        TaskEvent::Restart { asking: true },
        TaskEvent::Restart { asking: false },
        TaskEvent::End(Outcome::Done),
        TaskEvent::End(Outcome::Failed),
        TaskEvent::End(Outcome::Cancelled),
        TaskEvent::Reopen,
        TaskEvent::Retry,
    ];

    #[test]
    fn every_state_takes_every_event_as_the_table_says() {
        use TaskState::{Cancelled as C, Done as D, Failed as F};
        use TaskState::{Pending as P, Queued as Q, Running as R, Suspended as S, Waiting as W};
        let table: [(TaskState, [Option<TaskState>; 13]); 8] = [
            (
                P,
                [
                    Some(P),
                    Some(Q),
                    Some(S),
                    Some(R),
                    None,
                    Some(W),
                    Some(W),
                    Some(Q),
                    Some(D),
                    Some(F),
                    Some(C),
                    None,
                    None,
                ],
            ),
            (
                Q,
                [
                    Some(P),
                    Some(Q),
                    Some(S),
                    Some(R),
                    None,
                    Some(W),
                    Some(W),
                    Some(Q),
                    Some(D),
                    Some(F),
                    Some(C),
                    None,
                    None,
                ],
            ),
            (
                R,
                [
                    Some(P),
                    Some(Q),
                    Some(S),
                    Some(R),
                    Some(W),
                    Some(W),
                    Some(W),
                    Some(Q),
                    Some(D),
                    Some(F),
                    Some(C),
                    None,
                    None,
                ],
            ),
            (
                W,
                [
                    Some(P),
                    Some(Q),
                    Some(S),
                    Some(R),
                    Some(W),
                    Some(W),
                    Some(W),
                    Some(Q),
                    Some(D),
                    Some(F),
                    Some(C),
                    None,
                    None,
                ],
            ),
            (
                S,
                [
                    Some(P),
                    Some(Q),
                    Some(S),
                    Some(R),
                    None,
                    Some(W),
                    Some(W),
                    Some(S),
                    Some(D),
                    Some(F),
                    Some(C),
                    None,
                    None,
                ],
            ),
            (
                D,
                [
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(D),
                    Some(F),
                    Some(C),
                    None,
                    None,
                ],
            ),
            (
                F,
                [
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(D),
                    Some(F),
                    Some(C),
                    Some(Q),
                    Some(Q),
                ],
            ),
            (
                C,
                [
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(D),
                    Some(F),
                    Some(C),
                    Some(Q),
                    Some(Q),
                ],
            ),
        ];
        for (from, row) in table {
            for (event, want) in EVENTS.into_iter().zip(row) {
                let got = transition(from, event);
                match want {
                    Some(state) => assert_eq!(got, Ok(state), "{from:?} takes {event:?}"),
                    None => assert_eq!(
                        got,
                        Err(Refused { from, event }),
                        "{from:?} refuses {event:?}"
                    ),
                }
            }
        }
    }

    #[test]
    fn an_end_overwrites_a_final_state() {
        let mut task = person_turn();
        task.apply(TaskEvent::End(Outcome::Cancelled)).unwrap();
        task.apply(TaskEvent::End(Outcome::Done)).unwrap();
        assert_eq!(task.state, TaskState::Done);
    }

    #[test]
    fn a_refused_event_leaves_the_task_as_it_was() {
        let mut task = person_turn();
        task.apply(TaskEvent::End(Outcome::Done)).unwrap();
        let refused = task.apply(TaskEvent::Retry).unwrap_err();
        assert_eq!(refused.from, TaskState::Done);
        assert_eq!(task.state, TaskState::Done);
    }

    pub(crate) const STORED: &str = r#"{"id":"t-1","project":"p","owner":"w","objective":"x","context":"","origin":{"by":"external"},"parent":null,"children":[],"after":[],"inputs":[],"state":"queued","waiting_on":null,"attempts":0,"max_attempts":1,"budget":{"max_steps":null,"max_tokens":null,"max_model_calls":null,"timeout_secs":null,"max_delegations":null},"usage":{"prompt_tokens":0,"completion_tokens":0,"cached_tokens":0,"model_calls":0,"tool_calls":0,"steps":0,"measured":true},"result":null,"error":null,"outputs":[],"tool_calls":[],"rules":[],"rules_held_back":0,"brief_tokens":0,"model":"","created_ms":1,"started_ms":null,"finished_ms":null,"run_ms":0,"pid":null,"reported":false}"#;

    #[test]
    fn a_task_stored_in_each_state_loads_and_saves_back_unchanged() {
        for state in [
            TaskState::Pending,
            TaskState::Queued,
            TaskState::Running,
            TaskState::Waiting,
            TaskState::Suspended,
            TaskState::Done,
            TaskState::Failed,
            TaskState::Cancelled,
        ] {
            let stored: serde_json::Value = serde_json::from_str(&STORED.replace(
                "\"state\":\"queued\"",
                &format!("\"state\":\"{}\"", state.as_str()),
            ))
            .unwrap();
            let task: TaskRecord = serde_json::from_value(stored.clone()).unwrap();
            assert_eq!(task.state, state);
            assert_eq!(serde_json::to_value(&task).unwrap(), stored, "{state:?}");
        }
    }

    #[test]
    fn a_task_stored_before_pictures_loads_and_writes_without_them() {
        let spec = TaskSpec::new("x");
        let new = TaskRecord::queued(
            "t-1".into(),
            "p".into(),
            "w".into(),
            &spec,
            Origin::External,
            Budget::default(),
            vec![],
        );
        let mut stored = serde_json::to_value(&new).unwrap();
        assert!(stored.get("images").is_none());
        stored.as_object_mut().unwrap().remove("images");
        let old: TaskRecord = serde_json::from_value(stored).unwrap();
        assert!(old.images.is_empty());
        let mut with = new.clone();
        with.images = vec![TaskImage {
            path: "a.png".into(),
            sha256: "ab".into(),
            size: 2,
        }];
        let back: TaskRecord =
            serde_json::from_value(serde_json::to_value(&with).unwrap()).unwrap();
        assert_eq!(back.images, with.images);
    }

    /// The person's own turn, as a version before `started_by` kept it.
    fn person_turn() -> TaskRecord {
        let mut spec = TaskSpec::new("x");
        spec.person = true;
        let mut turn = TaskRecord::queued(
            "t-1".into(),
            "p".into(),
            "w".into(),
            &spec,
            Origin::External,
            Budget::default(),
            vec![],
        );
        turn.started_by = StartedBy::Unsaid;
        turn
    }

    #[test]
    fn only_the_persons_own_chat_turn_follows_the_chats_mode() {
        let own = person_turn();
        assert!(own.own_chat_turn());
        type Change = fn(&mut TaskRecord);
        let cases: [(&str, Change); 10] = [
            ("group turn", |t| t.group_turn = true),
            ("not the person", |t| t.person = false),
            ("a task of a removed Automation run", |t| {
                t.run = Some("r".into())
            }),
            ("schedule", |t| t.schedule = Some("s".into())),
            ("work conversation", |t| t.conversation = Some("c".into())),
            ("submission", |t| t.submission = Some("s".into())),
            ("board item", |t| t.item = Some("w-1".into())),
            ("work handed off", |t| t.reply = true),
            ("chat opened on another model", |t| t.opened = true),
            ("delegated or started", |t| {
                t.origin = Origin::Agent {
                    agent: "a".into(),
                    task: "t-0".into(),
                }
            }),
        ];
        for (what, change) in cases {
            let mut t = own.clone();
            change(&mut t);
            assert!(!t.own_chat_turn(), "{what}");
        }
    }

    #[test]
    fn only_what_the_owner_started_here_is_the_owners() {
        let own = person_turn();
        fn none<'a>(_: &str) -> Option<&'a TaskRecord> {
            None
        }
        assert!(own.started_by_owner(none));
        let mut next = own.clone();
        next.person = false;
        next.continues = Some("t-1".into());
        assert!(next.started_by_owner(|_| Some(&own)));
        assert!(!next.started_by_owner(none), "its start is unknown");
        type Change = fn(&mut TaskRecord);
        let cases: [(&str, Change); 4] = [
            ("another computer", |t| t.from_computer = true),
            ("nobody known", |t| t.started_by = StartedBy::Other),
            ("agent", |t| {
                t.origin = Origin::Agent {
                    agent: "a".into(),
                    task: "t-0".into(),
                }
            }),
            ("unknown", |t| t.person = false),
        ];
        for (what, change) in cases {
            let mut t = own.clone();
            change(&mut t);
            assert!(!t.started_by_owner(none), "{what}");
            assert!(!next.started_by_owner(|_| Some(&t)), "continues {what}");
        }
    }

    #[test]
    fn work_kept_before_it_said_whose_it_is_goes_on_when_it_was_made_here() {
        fn none<'a>(_: &str) -> Option<&'a TaskRecord> {
            None
        }
        let mut run = person_turn();
        run.person = false;
        run.schedule = Some("s".into());
        assert!(run.started_by_owner(none), "a run of a schedule made here");
        run.from_computer = true;
        assert!(!run.started_by_owner(none), "made from another computer");
        let mut ticket = person_turn();
        ticket.person = false;
        assert!(!ticket.started_by_owner(none));
    }

    #[test]
    fn what_the_owner_made_elsewhere_is_theirs_and_so_is_the_work_it_gives() {
        fn none<'a>(_: &str) -> Option<&'a TaskRecord> {
            None
        }
        let by_agent = |task: &mut TaskRecord| {
            task.person = false;
            task.origin = Origin::Agent {
                agent: "a".into(),
                task: "t-0".into(),
            };
        };
        type Change = fn(&mut TaskRecord);
        let cases: [(&str, Change); 3] = [
            ("second computer", |t| t.from_computer = true),
            ("schedule", |t| t.schedule = Some("s".into())),
            ("own chat", |_| {}),
        ];
        for (what, change) in cases {
            let mut mine = person_turn();
            change(&mut mine);
            mine.started_by = StartedBy::Owner;
            assert!(mine.started_by_owner(none), "{what}");
            let mut given = person_turn();
            by_agent(&mut given);
            assert!(given.started_by_owner(|_| Some(&mine)), "given by {what}");

            // The same of a teammate.
            let mut theirs = mine.clone();
            theirs.started_by = StartedBy::Other;
            assert!(!theirs.started_by_owner(none), "{what}");
            assert!(
                !given.started_by_owner(|_| Some(&theirs)),
                "given by {what}"
            );
        }
        let mut outside = person_turn();
        outside.started_by = StartedBy::Owner;
        outside.outside = "mcp".into();
        assert!(!outside.started_by_owner(none));
    }

    #[test]
    fn work_handed_on_from_another_computer_is_a_chat_turn_and_not_the_persons_own() {
        let mut handed = person_turn();
        handed.person = false;
        handed.handed = Some(ark_core::ExecutionMode::Manual);
        assert!(handed.is_chat_turn());
        assert!(handed.handed_turn());
        assert!(!handed.own_chat_turn());
        type Change = fn(&mut TaskRecord);
        let cases: [(&str, Change); 3] = [
            ("schedule", |t| t.schedule = Some("s".into())),
            ("work handed off", |t| t.reply = true),
            ("delegated or started", |t| {
                t.origin = Origin::Agent {
                    agent: "a".into(),
                    task: "t-0".into(),
                }
            }),
        ];
        for (what, change) in cases {
            let mut t = handed.clone();
            change(&mut t);
            assert!(!t.handed_turn(), "{what}");
        }
        let back: TaskRecord =
            serde_json::from_value(serde_json::to_value(&handed).unwrap()).unwrap();
        assert_eq!(back.handed, handed.handed);
        let spec: TaskSpec = serde_json::from_value(serde_json::json!({
            "objective": "x", "handed": "auto"
        }))
        .unwrap();
        assert!(spec.handed.is_none(), "a sent task never carries the mark");
    }

    #[test]
    fn a_task_stored_before_the_later_mark_loads_without_it() {
        let mut t = person_turn();
        assert!(!t.later);
        assert!(serde_json::to_value(&t).unwrap().get("later").is_none());
        t.later = true;
        let back: TaskRecord = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
        assert!(back.later);
        let spec: TaskSpec = serde_json::from_value(serde_json::json!({
            "objective": "x", "later": true
        }))
        .unwrap();
        assert!(!spec.later, "a sent task never carries the mark");
    }

    #[test]
    fn a_request_has_not_ended_while_a_chat_its_turn_opened_works() {
        let mut turn = person_turn();
        turn.id = "t-turn".into();
        turn.children = vec!["t-child".into()];
        turn.apply(TaskEvent::End(Outcome::Done)).unwrap();
        turn.finished_ms = Some(5);
        let mut child = person_turn();
        child.id = "t-child".into();
        child.person = false;
        child.finished_ms = Some(1);
        let mut chat = person_turn();
        chat.id = "t-chat".into();
        chat.person = false;
        chat.opened = true;
        chat.work = Some("t-turn".into());
        let both = [turn.clone(), child.clone(), chat];
        assert!(!turn.ends_request(&both), "the opened chat still works");
        assert!(turn.ends_request(&[turn.clone(), child]));
    }

    #[test]
    fn a_task_stored_before_the_opened_mark_loads_without_it() {
        let mut t = person_turn();
        assert!(!t.opened);
        assert!(serde_json::to_value(&t).unwrap().get("opened").is_none());
        t.opened = true;
        let back: TaskRecord = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
        assert!(back.opened);
        let spec: TaskSpec = serde_json::from_value(serde_json::json!({
            "objective": "x", "opened": true
        }))
        .unwrap();
        assert!(!spec.opened, "a sent task never carries the mark");
    }

    #[test]
    fn a_graph_node_stored_before_pictures_loads() {
        let node: crate::graph::TaskNode = serde_json::from_value(serde_json::json!({
            "id": "task:t-1", "task": "t-1", "owner": "w", "objective": "x",
            "origin": serde_json::to_value(Origin::External).unwrap(), "parent": null, "children": [], "after": [],
            "state": "done", "waiting_on": null, "waiting_for": [], "attempts": 1,
            "max_attempts": 1, "elapsed_ms": 0, "run_ms": 0,
            "usage": serde_json::to_value(Usage::default()).unwrap(), "budget": {}, "tool_calls": [], "inputs": [], "outputs": [],
            "rules": [], "rules_held_back": 0, "brief_tokens": 0, "model": "",
            "result": null, "error": null, "created_ms": 0, "started_ms": null,
            "finished_ms": null
        }))
        .unwrap();
        assert!(node.images.is_empty());
    }
}
