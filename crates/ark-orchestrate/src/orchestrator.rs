//! The orchestrator: agents, tasks and the scheduler that runs them.
//!
//! `run(agent, task)` is the whole contract. The orchestrator resolves the agent's models
//! (see [`crate::models`]), waits for what the task depends on, for the agent to be free
//! and for a place among the running tasks, then runs one harness turn in the agent's own
//! project with a brief of the task. Everything the agent does is recorded on the task and
//! in the event stream.
//!
//! Scheduling rules:
//!
//! | Rule | Why |
//! |---|---|
//! | One task at a time per chat of an agent, the oldest first | a chat has one context and one vendor session |
//! | A task starts while this computer has memory for it (`places`); the person's own turn at once | what each one holds is memory, not a count. What an account allows is counted per request ([`ark_model::capacity::Limiter`]): a task that waits for a command asks nothing of it |
//! | A task waiting on tasks it delegated gives back its capacity | a parent never blocks its own children |
//! | Delegating up the chain that is waiting is refused | it would wait on itself |

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use ark_core::{Project, ProjectId, RuleBinding, RuleScope};
use ark_model::estimate_tokens;
use ark_runtime::process;
use ark_runtime::rules::{select, RULES_BUDGET};
use ark_runtime::skills;
use ark_runtime::{
    hearing_here, AgentProfile, ApprovalDecision, ApprovalGate, ApprovalRequest, Approver,
    CancelToken, Engine, Harness, HarnessEvent, NewChat, Post, RuleBook, RulesTool, Session,
    Steering,
};
use ark_sdk::Ark;
use ark_tools::{action_matches, Registry};
use tokio::sync::{broadcast, watch};

use crate::board::{
    self, calm, described, rank_before, shown, Board, WorkChange, WorkEvent, WorkItem, WorkState,
    BOARD, FAILED, FIRST_GOAL, PERSON, WORK,
};
use crate::brief::{clip, Brief};
use crate::event::{EventKind, OrchEvent};
use crate::group;
use crate::models::{AgentModels, ModelResolver, Models, ModelsBuilder};
use crate::record::{
    now_ms, transition, AgentKind, AgentRecord, AgentState, ArtifactRef, Mail, Origin, Outcome,
    Question, Refused, Step, TaskEvent, TaskRecord, TaskState, ToolCallRecord, Usage, Yes,
    BUDGET_EXCEEDED, DAILY_LIMIT, TOOL_CALLS_KEPT, WAITED_FOR_STOPPED,
};
use crate::schedule::{
    Count, IfMissed, Partial, ScheduleChange, ScheduleEvent, ScheduleRecord, ScheduleRefused, When,
    SCHEDULE,
};
use crate::spec::{AgentSpec, StartedBy, TaskSpec};
use crate::tools::{self, AgentTools};
use crate::OrchError;

mod admission;
mod computer_unattended;
mod elsewhere;
mod exchange;
mod general;
mod groups;
mod moving;
pub use admission::{WorkReceipt, WorkTarget};
pub use general::{GeneralWorkResult, GeneralWorkStart, GeneralWorkState};
pub use groups::GroupChange;
mod ownership;
mod pictures;
mod places;
mod placing;
mod resolution;
pub(crate) use threads::own_thread;
mod results;
pub use resolution::{WorkFailure, WorkRunRef};
mod threads;
mod timed;
pub use timed::{words_of, PERSON_SCHEDULES};
mod unanswered;
pub use exchange::{known, said, Known, Said};
pub use threads::{
    agent_chat_scope, agent_threads, agent_threads_with, latest_thread_preview, person_tasks,
    persons_own, project_handoffs, project_tasks, AgentThread, PartState, ThreadPart,
};
pub(crate) mod words;
mod work;
mod work_snapshot;
pub use moving::{Arrival, Away, Bundle, Carry, MoveRefusal, Reply, Stay, PLACED_AGENT};
pub use placing::AgentCopy;
pub use work_snapshot::{WorkEntry, WorkPage, WorkTemplate};

pub(crate) const AGENT: &str = "orch_agent";
pub(crate) const TASK: &str = "orch_task";
const MESSAGE: &str = "orch_message";
/// Unfinished parts one task may have in new chats of its own agent.
const MAX_OPEN_PIECES: usize = 4;

/// Runs agents and tasks in one project. Cheap to clone; clones share everything.
#[derive(Clone)]
pub struct Orchestrator {
    pub(crate) inner: Arc<Inner>,
}

/// Builder for [`Orchestrator`].
pub struct OrchestratorBuilder<'a> {
    ark: &'a Ark,
    project: Project,
    models: Option<Arc<dyn ModelResolver>>,
    configure: Option<Box<dyn FnOnce(ModelsBuilder) -> ModelsBuilder + 'a>>,
    approvals: Option<Arc<ApprovalGate>>,
    room: ark_os::memory::Room,
    daily_tokens: u64,
    profiles: Vec<NamedProfile>,
}

/// A profile an application offers by name: agents choose it with
/// [`AgentSpec::profile_name`], from code or from a front-end.
#[derive(Clone)]
pub struct NamedProfile {
    pub name: String,
    /// One line on what an agent on it is good for, shown where a profile is chosen.
    pub summary: String,
    pub profile: AgentProfile,
}

impl<'a> OrchestratorBuilder<'a> {
    /// Resolve agents' models with this instead of [`Models`].
    pub fn models(mut self, m: Arc<dyn ModelResolver>) -> Self {
        self.models = Some(m);
        self
    }
    /// Adjust the default [`Models`] (capacities, session policy, named providers). The
    /// app's router and a store ledger are already set.
    pub fn configure_models(mut self, f: impl FnOnce(ModelsBuilder) -> ModelsBuilder + 'a) -> Self {
        self.configure = Some(Box::new(f));
        self
    }
    /// Where agents' state-changing actions go for approval (an agent with `allow_mutate`
    /// skips it; without a gate they are refused).
    pub fn approvals(mut self, gate: Arc<ApprovalGate>) -> Self {
        self.approvals = Some(gate);
        self
    }
    /// Offer `profile` under `name`. Agents start from `ark`'s profile unless their spec
    /// names one of these (or carries a profile of its own).
    pub fn profile(
        mut self,
        name: impl Into<String>,
        summary: impl Into<String>,
        profile: AgentProfile,
    ) -> Self {
        let name = name.into();
        self.profiles.retain(|p| p.name != name);
        self.profiles.push(NamedProfile {
            name,
            summary: summary.into(),
            profile,
        });
        self
    }
    /// What says how many more tasks fit (default [`ark_os::memory::room`]).
    pub fn room(mut self, room: ark_os::memory::Room) -> Self {
        self.room = room;
        self
    }
    /// Tokens one agent's scheduled runs may spend in a local day (default
    /// [`UNATTENDED_TOKENS_PER_DAY`]). Once spent, the agent's next such run does not start.
    pub fn unattended_tokens_per_day(mut self, n: u64) -> Self {
        self.daily_tokens = n;
        self
    }

    /// Open the orchestrator: agents and tasks stored for the project are loaded, and tasks a
    /// stopped process left running are marked failed (see [`Orchestrator::retry`]).
    pub fn build(self) -> Result<Orchestrator, OrchError> {
        let engine = self.ark.shared_engine();
        let models: Arc<dyn ModelResolver> = match self.models {
            Some(m) => m,
            None => {
                // Agents without a model of their own follow the app's model as it changes.
                let mut b = Models::builder()
                    .follow(self.ark.current_model())
                    .subscriptions(self.ark.subscriptions().clone());
                if let Some(f) = self.configure {
                    b = f(b);
                }
                Arc::new(b.build())
            }
        };
        let settings = self.ark.settings();
        let (events, _) = broadcast::channel(1024);
        let project = self.project;
        let ticks = ownership::schedule_lock(&engine, project.id.as_str())?;
        let inner = Arc::new_cyclic(|me| Inner {
            me: me.clone(),
            settings: watch::channel(()).0,
            others: std::sync::RwLock::new(None),
            persons_agents: std::sync::RwLock::new(None),
            stream: format!("orch:{}", project.id),
            engine,
            base: self.ark.profile().clone(),
            profiles: self.profiles,
            context_budget: settings.context_budget,
            max_steps: settings.max_steps,
            planner: settings.planner,
            critic: settings.critic,
            project,
            models,
            approvals: self.approvals,
            per_agent: self.ark.per_agent().to_vec(),
            workers: self.ark.workers().cloned(),
            computer: self.ark.computer().cloned(),
            processes: self.ark.processes().cloned(),
            folders: Mutex::new(HashMap::new()),
            holding: Mutex::new(HashMap::new()),
            daily_tokens: self.daily_tokens,
            places: places::Places::new(self.room),
            chat_waits: Mutex::new(Vec::new()),
            state: Mutex::new(State::default()),
            events,
            ticks,
            reflecting: std::sync::atomic::AtomicBool::new(false),
            conversations: tokio::sync::Mutex::new(()),
            choosing: Mutex::new(()),
            splitting: Mutex::new(()),
            execution_token: uuid::Uuid::new_v4().to_string(),
        });
        let recover = inner.load()?;
        let orch = Orchestrator { inner };
        // Schedules fire whether or not anything else runs: no window needs to be open. Work a
        // stopped process left open continues the same way.
        if tokio::runtime::Handle::try_current().is_ok() {
            orch.spawn_schedule_timer(SCHEDULE_TICK);
            orch.inner.hold_left(&recover);
            orch.inner.recover(&recover);
            let inner = orch.inner.clone();
            tokio::spawn(async move { inner.tidy_copies().await });
        }
        Ok(orch)
    }
}

/// What a continuation is given of the run it carries on.
struct Continuation {
    /// The run it continues.
    run: String,
    /// The first line of its brief.
    line: String,
}

impl Continuation {
    fn of(run: &TaskRecord, why: &str, s: &ScheduleRecord) -> Self {
        let mut line = format!(
            "This run continues the one for the time {}, which stopped before it finished ({why}). Its changes are kept, and a change it already made is not made again: do not start over, carry on from where it stopped.",
            s.when.label(run.slot.unwrap_or(s.created_ms))
        );
        if let Some(answer) = run.result.as_deref().filter(|r| !r.trim().is_empty()) {
            line.push_str(&format!(
                "\nWhat it reported when it stopped:\n{}",
                clip(answer, 2000)
            ));
        }
        Continuation {
            run: run.id.clone(),
            line,
        }
    }
}

/// Why a finished run of a schedule stopped before it finished, when it made progress and
/// carrying on may help: a limit of time, tokens or model calls, or the step limit or a stall.
/// A run that went over a limit fails with this error. The day's token cap is the agent's, not
/// the run's: its error reads as the one a run that never started gets.
fn limit_error(limit: &str) -> String {
    if limit.starts_with(DAILY_LIMIT) {
        limit.to_string()
    } else {
        format!("{BUDGET_EXCEEDED}{limit}")
    }
}

/// Not a run that went in circles: it would do the same again.
/// Why another run carries on from `run`, when one does.
fn continuation_of(run: &TaskRecord, s: &ScheduleRecord) -> Option<String> {
    let held = match run.previous_run {
        None => 0,
        Some(_) => s.continuations(),
    };
    partial_stop(run).filter(|_| held < crate::schedule::MAX_CONTINUATIONS && !s.paused())
}

fn partial_stop(run: &TaskRecord) -> Option<String> {
    if run.looped
        || run.daily_capped()
        || !run
            .tool_calls
            .iter()
            .any(|c| c.ok == Some(true) && !c.reused)
    {
        return None;
    }
    match run.state {
        TaskState::Failed => run
            .error
            .as_deref()
            .and_then(|e| e.strip_prefix(BUDGET_EXCEEDED))
            .map(|limit| match limit.starts_with("silence") {
                true => "nothing new was happening".into(),
                false => "it reached the limit of one run".into(),
            })
            .or_else(|| {
                (!run.missing.is_empty())
                    .then(|| format!("it did not write {}", run.missing.join(", ")))
            }),
        TaskState::Done if run.ran_out => {
            Some("it ran out of steps or stopped making progress".into())
        }
        _ => None,
    }
}

/// The most one run may last, however much it does.
const LONGEST_RUN: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether task `id`, or one it delegated, waits for the person's answer.
fn asks_the_person(tasks: &HashMap<String, TaskRt>, id: &str) -> bool {
    tasks
        .values()
        .filter(|t| t.record.question.as_ref().is_some_and(Question::open))
        .filter(|t| !t.record.state.is_final())
        .any(|t| {
            let above = |t: &&TaskRt| t.record.parent.as_deref().and_then(|p| tasks.get(p));
            std::iter::successors(Some(t), above).any(|t| t.record.id == id)
        })
}

/// `t` as it is stored. An answer a window gave to a run that still waits is not stored: the
/// sign-in or install it starts is not done, so after a restart the person is asked again.
fn on_disk(t: &TaskRt) -> TaskRecord {
    let mut r = t.record.clone();
    if let Some(q) = r.question.as_mut().filter(|_| t.answer.is_some()) {
        q.answer = None;
    }
    r
}

/// How often a run that waits for the person is looked at.
const ASKING_CHECK: Duration = Duration::from_secs(5);

/// How often the timer looks for schedules that are due.
const SCHEDULE_TICK: Duration = Duration::from_secs(20);

/// Runs of one schedule open at once when it allows overlap: the one running and one waiting.
const MAX_OPEN_RUNS: usize = 2;

/// Finished runs kept per schedule.
const RUNS_KEPT: usize = 50;

/// Runs in a row that did not finish before a schedule pauses itself.
const MAX_FAILURES: u32 = 3;

/// Tokens one agent's scheduled runs may spend in a local day (ADR 0154).
/// Only against a program that loops: far above what one request asks for.
const STARTS_GUARD: u32 = 1_000;

pub const UNATTENDED_TOKENS_PER_DAY: u64 = 20_000_000;

impl Orchestrator {
    /// An orchestrator over `ark`'s store, tools and settings, working in `project`. Agents
    /// without a model use `ark`'s router; agents without their own profile start from
    /// `ark`'s profile.
    pub fn builder<'a>(ark: &'a Ark, project: &Project) -> OrchestratorBuilder<'a> {
        OrchestratorBuilder {
            ark,
            project: project.clone(),
            models: None,
            configure: None,
            approvals: None,
            room: Arc::new(ark_os::memory::room),
            daily_tokens: UNATTENDED_TOKENS_PER_DAY,
            profiles: Vec::new(),
        }
    }

    /// The profiles agents may name (see [`OrchestratorBuilder::profile`]).
    pub fn profiles(&self) -> &[NamedProfile] {
        &self.inner.profiles
    }

    pub fn project(&self) -> &Project {
        &self.inner.project
    }

    pub fn models(&self) -> &Arc<dyn ModelResolver> {
        &self.inner.models
    }

    /// Add an agent, or update the spec of an existing one (a terminated agent comes back).
    pub async fn spawn(&self, spec: AgentSpec) -> Result<AgentRecord, OrchError> {
        self.inner.spawn(spec).await
    }

    /// [`Orchestrator::spawn`] for the person's own form or command: a new agent made there
    /// reaches the others from the start (ADR 0189). An existing one keeps the list it is given.
    pub async fn spawn_for_person(&self, spec: AgentSpec) -> Result<AgentRecord, OrchError> {
        let new = self.agent(&spec.name).is_none() && spec.made_by.is_empty();
        let spec = if new { spec.of_the_person() } else { spec };
        self.spawn(spec).await
    }

    /// Once per project: the agents the person made before [`Orchestrator::spawn_for_person`]
    /// saved an empty list get what a new one gets (ADR 0189). A project where one of the
    /// person's agents has a list is left alone: there an empty one may have been meant.
    pub fn open_reach_of_older_agents(&self) -> Result<(), OrchError> {
        self.inner.open_reach_of_older_agents()
    }

    /// Add an agent another project's request made (ADR 0175): it counts against the creation
    /// limit of the request `root` that `task` belongs to, as an agent made in that project does.
    pub async fn spawn_made_by(
        &self,
        spec: AgentSpec,
        task: &str,
        root: &str,
    ) -> Result<AgentRecord, OrchError> {
        self.inner.spawn_made_by(spec, task, root).await
    }

    /// Whether the person may choose another model for `name`: it runs nothing, or all it
    /// runs waits for a usage limit, which another model ends at once.
    pub fn may_change_model(&self, name: &str) -> bool {
        may_change_model(&self.inner.state.lock().unwrap(), name)
    }

    /// Change only an idle agent's model without racing task admission or other edits.
    pub async fn select_idle_model(
        &self,
        name: &str,
        model: &str,
        request: &str,
    ) -> Result<AgentRecord, OrchError> {
        self.inner.require_agent_control(name)?;
        let _guard = self.inner.conversations.lock().await;
        let record = self
            .agent(name)
            .ok_or_else(|| OrchError::UnknownAgent(name.into()))?;
        if let Some(effect) = self
            .inner
            .engine
            .store
            .get_record("orch_model_change", request)?
        {
            if effect["agent"] != name
                || effect["project"] != self.project().id.as_str()
                || effect["model"] != model
            {
                return Err(OrchError::NotAllowed(
                    "model change request conflict".into(),
                ));
            }
            return Ok(record);
        }
        if !self.may_change_model(name) {
            return Err(OrchError::NotAllowed("the agent is busy".into()));
        }
        let mut spec = record.spec;
        spec.model = Some(model.to_string());
        self.inner
            .spawn_record(spec, None, None, Some(request), None, AgentKind::Colleague)
            .await
    }

    /// Create once without overwriting an unrelated agent or later edits.
    pub async fn create_once(
        &self,
        spec: AgentSpec,
        request: &str,
    ) -> Result<AgentRecord, OrchError> {
        let _guard = self.inner.conversations.lock().await;
        if let Some(record) = self.agent(&spec.name) {
            return if record.creation_request.as_deref() == Some(request) {
                Ok(record)
            } else {
                Err(OrchError::NotAllowed(
                    "an agent with that name already exists".into(),
                ))
            };
        }
        self.inner
            .spawn_record(
                spec.of_the_person(),
                None,
                Some(request),
                None,
                None,
                AgentKind::Colleague,
            )
            .await
    }

    /// Create a named chat agent once, validating an explicit catalog selection.
    pub async fn create_chat_agent(
        &self,
        spec: AgentSpec,
        request: &str,
    ) -> Result<AgentRecord, OrchError> {
        let _guard = self.inner.conversations.lock().await;
        let digest = blake3::hash(&serde_json::to_vec(&spec)?)
            .to_hex()
            .to_string();
        if let Some(effect) = self
            .inner
            .engine
            .store
            .get_record("orch_chat_creation", request)?
        {
            if effect["digest"] != digest || effect["project"] != self.project().id.as_str() {
                return Err(OrchError::NotAllowed(
                    "that creation request has different inputs".into(),
                ));
            }
            let name = effect["agent"]
                .as_str()
                .ok_or_else(|| OrchError::NotAllowed("invalid creation receipt".into()))?;
            return self
                .agent(name)
                .ok_or_else(|| OrchError::UnknownAgent(name.into()));
        }
        if self.agent(&spec.name).is_some() {
            return Err(OrchError::NotAllowed(
                "an agent with that name already exists".into(),
            ));
        }
        if let Some(model) = &spec.model {
            self.inner.models.validate_selection(model).await?;
        }
        let effect =
            serde_json::json!({"agent":spec.name,"project":self.project().id,"digest":digest});
        self.inner
            .spawn_record(
                spec.of_the_person(),
                None,
                Some(request),
                None,
                Some(&effect),
                AgentKind::Colleague,
            )
            .await
    }

    pub(crate) async fn create_agent(
        &self,
        mut spec: AgentSpec,
        selection: crate::execution::ExecutionSelection,
    ) -> Result<AgentRecord, OrchError> {
        let _guard = self.inner.conversations.lock().await;
        if self
            .inner
            .state
            .lock()
            .unwrap()
            .agents
            .contains_key(&spec.name)
        {
            return Err(OrchError::NotAllowed(format!(
                "agent `{}` already exists",
                spec.name
            )));
        }
        spec.work = selection.work;
        if selection.explicit() {
            let inherited = if selection.model.is_none() {
                let resolved = self
                    .inner
                    .models
                    .resolve(&self.inner.lane(&spec.name), None)
                    .await?;
                let inherited = self.inner.models.selection_spec(&resolved);
                self.inner.models.close(&self.inner.lane(&spec.name)).await;
                Some(inherited)
            } else {
                None
            };
            spec.model = selection.apply(inherited.as_deref())?;
            if let Some(model) = &spec.model {
                self.inner.models.validate_selection(model).await?;
            }
        }
        self.inner
            .spawn_record(
                spec.of_the_person(),
                None,
                None,
                None,
                None,
                AgentKind::Colleague,
            )
            .await
    }

    /// The chat of `agent` that work from the outside program `program` runs in (ADR 0163).
    pub fn outside_thread(&self, agent: &str, program: &str) -> Result<String, OrchError> {
        self.inner.outside_thread(agent, program)
    }

    /// Whether `chat` holds work a program outside ARK gave `agent` (ADR 0163): it always asks.
    pub fn holds_outside_work(&self, agent: &str, chat: &str) -> bool {
        let st = self.inner.state.lock().unwrap();
        st.tasks.values().any(|t| {
            t.record.owner == agent
                && !t.record.outside.is_empty()
                && t.record.thread.as_deref() == Some(chat)
        }) || st.schedules.values().any(|s| {
            s.agent == agent
                && !s.task.outside.is_empty()
                && s.task.report_to.as_deref() == Some(chat)
        })
    }

    /// Whether `agent` is in Auto: it changes things with nobody answering.
    pub fn acts_unasked(&self, agent: &str) -> bool {
        self.inner.acts_alone(agent)
    }

    pub fn agent(&self, name: &str) -> Option<AgentRecord> {
        let st = self.inner.state.lock().unwrap();
        st.agents.get(name).map(|a| a.record.clone())
    }

    /// Make or update the group `name` of this folder with agents that exist, and its shared
    /// rules (`None`: keep them). For a caller acting for the person; an agent's `groups.set`
    /// goes through its turn's limits.
    pub async fn set_group(
        &self,
        name: &str,
        members: &[String],
        rules: Option<Vec<String>>,
    ) -> Result<GroupChange, OrchError> {
        self.inner.set_group_of(name, members, rules).await
    }

    /// The agents of this folder in the group `name`; empty when there is no such group.
    pub fn group_members(&self, name: &str) -> Result<Vec<String>, OrchError> {
        self.inner.group_members(name)
    }

    /// Take `agents` out of the group `name` of this folder: off its record and, with
    /// [`leave_group`](Self::leave_group), off each agent.
    pub fn leave_group_named(&self, name: &str, agents: &[String]) -> Result<(), OrchError> {
        let Some(mut group) = self.inner.group_named(name)? else {
            return Ok(());
        };
        self.leave_group(&group.id, agents)?;
        let here = self.project().id.as_str().to_string();
        group
            .members
            .retain(|m| m.project != here || !agents.contains(&m.agent));
        group.updated_ms = now_ms();
        self.inner.put_group(&group)
    }

    /// Write a group record, the one the window's group calls and `groups.set` share.
    pub fn put_group(&self, group: &group::Group) -> Result<(), OrchError> {
        self.inner.put_group(group)
    }

    /// Take `group` off the agents of this project that are in it: their contact with the
    /// group's other members and its rules end with it. Names that are not here are skipped.
    pub fn leave_group(&self, group: &str, agents: &[String]) -> Result<(), OrchError> {
        for name in agents {
            if self
                .agent(name)
                .is_some_and(|a| a.spec.groups.iter().any(|g| g == group))
            {
                self.inner
                    .edit_groups(name, |groups| groups.retain(|g| g != group))?;
            }
        }
        Ok(())
    }

    /// The tools of the person's own conversation: create an agent, hand one a task, wait
    /// for tasks (see [`ChatTools`](crate::tools)). Add them to each turn with
    /// [`TurnOptions::tools`](ark_sdk::TurnOptions::tools); they name the agents of that moment.
    pub fn chat_tools(&self) -> ark_sdk::TurnTools {
        self.chat_tools_in(None, None)
    }

    /// [`chat_tools`](Self::chat_tools) for one conversation (`session`): what it schedules
    /// posts each run's result into it ([`TaskSpec::report_to`]).
    pub fn chat_tools_for(&self, session: &str) -> ark_sdk::TurnTools {
        self.chat_tools_in(Some(session.to_string()), None)
    }

    /// [`chat_tools_for`](Self::chat_tools_for) for a person in time zone `zone` (IANA, as
    /// their client says it): "at 9" is their 9, also on a runtime in another zone.
    pub fn chat_tools_in_zone(&self, session: &str, zone: Option<&str>) -> ark_sdk::TurnTools {
        self.chat_tools_in(Some(session.to_string()), zone.map(str::to_string))
    }

    fn chat_tools_in(&self, chat: Option<String>, zone: Option<String>) -> ark_sdk::TurnTools {
        ark_sdk::TurnTools {
            adapter: Arc::new(tools::ChatTools {
                orch: self.clone(),
                chat,
                zone,
            }),
            distiller: Some(tools::distiller()),
            on_demand: false,
        }
    }

    /// The project's board for the person's conversation: `board.list`, `board.add`,
    /// `board.update` (see [`crate::board`]). Add them beside [`chat_tools`](Self::chat_tools).
    pub fn board_tools(&self) -> ark_sdk::TurnTools {
        ark_sdk::TurnTools {
            adapter: Arc::new(tools::BoardTools {
                orch: Arc::downgrade(&self.inner),
                writer: tools::BoardWriter::Chat,
                outside: String::new(),
                item: None,
            }),
            distiller: Some(tools::board_distiller()),
            on_demand: false,
        }
    }

    /// The project's sections for the person's conversation (see [`crate::section_tools`]).
    pub fn section_tools(&self) -> ark_sdk::TurnTools {
        ark_sdk::TurnTools {
            adapter: Arc::new(crate::section_tools::SectionTools {
                orch: Arc::downgrade(&self.inner),
                by: tools::CHAT.to_string(),
            }),
            distiller: Some(crate::section_tools::distiller()),
            on_demand: true,
        }
    }

    /// Plugins the person's conversation writes for them (see [`crate::plugin_tools`]).
    pub fn plugin_tools(&self) -> ark_sdk::TurnTools {
        ark_sdk::TurnTools {
            adapter: Arc::new(crate::plugin_tools::PluginTools {
                orch: Arc::downgrade(&self.inner),
                by: tools::CHAT.to_string(),
                source: tools::CHAT.to_string(),
                task: None,
                read: Default::default(),
            }),
            distiller: Some(crate::section_tools::distiller()),
            on_demand: true,
        }
    }

    /// Runs `change` on the project's sections and tells every window to read them again.
    pub fn change_sections<T>(
        &self,
        by: &str,
        change: impl FnOnce(&ark_store::Store, &str) -> Result<T, ark_store::sections::SectionsError>,
    ) -> Result<T, OrchError> {
        let result = change(&self.inner.engine.store, self.inner.project.id.as_str())?;
        self.inner.emit(EventKind::Sections { by: by.to_string() });
        Ok(result)
    }

    /// Reads the project's sections.
    pub fn read_sections<T>(
        &self,
        read: impl FnOnce(&ark_store::Store, &str) -> Result<T, ark_store::sections::SectionsError>,
    ) -> Result<T, OrchError> {
        Ok(read(
            &self.inner.engine.store,
            self.inner.project.id.as_str(),
        )?)
    }

    /// The tool namespaces an agent can be given (`web`, `browser`, `mail`, the app's own), in
    /// the order the app offers them. What `agents.create` lists as capabilities.
    pub fn capabilities(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let listed = self
            .inner
            .engine
            .tools_for(&self.inner.project.id)
            .adapters()
            .iter()
            .map(|a| a.name().to_string())
            .chain(
                self.inner
                    .per_agent
                    .iter()
                    .map(|p| p.listing().name().to_string()),
            )
            .collect::<Vec<_>>();
        for n in listed {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names
    }

    /// The person's agents, in the order they were spawned: every list of agents shows these,
    /// not the agents schedules made for themselves.
    pub fn colleagues(&self) -> Vec<AgentRecord> {
        let mut v = self.agents();
        v.retain(AgentRecord::is_colleague);
        v
    }

    /// Run a schedule's work on an agent made for it alone ([`AgentKind::ForSchedule`]).
    pub(crate) async fn spawn_for_schedule(
        &self,
        spec: AgentSpec,
    ) -> Result<AgentRecord, OrchError> {
        self.inner.spawn_for_schedule(spec).await
    }

    /// What the copy of the folder that `chat` of `agent` has holds and the person's folder does
    /// not (ADR 0190). No `chat` is its first one. `None` when it works in the person's
    /// folder.
    pub async fn agent_copy(
        &self,
        agent: &str,
        chat: Option<&str>,
    ) -> Result<Option<AgentCopy>, OrchError> {
        self.inner.agent_copy(agent, chat).await
    }

    /// Put the work of `chat` of `agent` into the person's folder as `seen`
    /// ([`AgentCopy::look`]) showed it. How many files changed there.
    pub async fn bring_agent(
        &self,
        agent: &str,
        chat: Option<&str>,
        seen: &str,
    ) -> Result<usize, OrchError> {
        self.inner.bring_agent(agent, chat, seen).await
    }

    /// The folder the work of `chat` of `agent` is in, outside a run of it.
    pub fn chat_folder(
        &self,
        agent: &str,
        chat: Option<&str>,
    ) -> Result<std::path::PathBuf, OrchError> {
        Ok(self
            .inner
            .engine
            .chat_dir(&self.inner.whose(agent, chat)?)?)
    }

    /// Every agent, in the order they were spawned.
    pub fn agents(&self) -> Vec<AgentRecord> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<AgentRecord> = st.agents.values().map(|a| a.record.clone()).collect();
        v.sort_by_key(|a| (a.created_ms, a.name.clone()));
        v
    }

    /// Create a task for `agent` and schedule it. Returns its id at once.
    pub fn submit(&self, agent: &str, spec: TaskSpec) -> Result<String, OrchError> {
        let _admitted = crate::admission().enter().ok_or(OrchError::Restarting)?;
        let id = self
            .inner
            .create_task(agent, spec, Origin::External, None)?;
        self.inner.start(&id)?;
        Ok(id)
    }

    /// Submit a client turn once, including retry after its receipt was lost.
    pub async fn submit_once(
        &self,
        agent: &str,
        spec: TaskSpec,
        request: &str,
    ) -> Result<String, OrchError> {
        let _guard = self.inner.conversations.lock().await;
        let key = format!("client:{}/{agent}/{request}", self.project().id);
        if let Some(task) = self
            .tasks()
            .into_iter()
            .find(|task| task.handoff_key.as_deref() == Some(&key))
        {
            if task.owner != agent
                || task.objective != spec.objective
                || task.context != spec.context
                || task.thread != spec.thread
                || !task.images.iter().map(|i| &i.path).eq(&spec.images)
            {
                return Err(OrchError::NotAllowed(
                    "the request already names another message".into(),
                ));
            }
            return Ok(task.id);
        }
        let _admitted = crate::admission().enter().ok_or(OrchError::Restarting)?;
        let id = self
            .inner
            .create_run(agent, spec, Origin::External, None, Some(&key))?;
        self.inner.start(&id)?;
        Ok(id)
    }

    /// Run a task on `agent` and wait for it to end (done, failed or cancelled).
    pub async fn run(&self, agent: &str, spec: TaskSpec) -> Result<TaskRecord, OrchError> {
        let id = self.submit(agent, spec)?;
        self.wait(&id).await
    }

    /// Wait for a task to end.
    pub async fn wait(&self, task: &str) -> Result<TaskRecord, OrchError> {
        self.inner.wait_record(task).await
    }

    /// [`wait`](Self::wait) in a turn of `chat`: a task that reports to it gets its result there
    /// as this answer, not as a post too.
    /// The tasks handed off by any of `works` ([`TaskSpec::work`]), oldest first.
    pub fn tasks_of_work(&self, works: &[String]) -> Vec<TaskRecord> {
        self.tasks()
            .into_iter()
            .filter(|t| t.work.as_ref().is_some_and(|w| works.contains(w)))
            .collect()
    }

    /// A task still open that one of `works` handed to `agent`, now taken up by `work`: a
    /// turn that continues a stopped one joins its hand-off instead of making it twice.
    pub(crate) fn take_up(&self, agent: &str, works: &[String], work: &str) -> Option<TaskRecord> {
        let id = self
            .tasks_of_work(works)
            .into_iter()
            .find(|t| t.owner == agent && !t.state.is_final())?
            .id;
        self.inner
            .update_task(&id, |t| t.work = Some(work.to_string()))
    }

    pub(crate) async fn wait_in(
        &self,
        task: &str,
        chat: Option<&str>,
    ) -> Result<TaskRecord, OrchError> {
        let Some(chat) = chat else {
            return self.wait(task).await;
        };
        let w = self.inner.chat_wait(task, chat);
        let rec = self.wait(task).await?;
        w.took(&rec);
        Ok(rec)
    }

    pub fn task(&self, id: &str) -> Option<TaskRecord> {
        let st = self.inner.state.lock().unwrap();
        st.tasks.get(id).map(|t| t.record.clone())
    }

    /// Why task `id` has not started, in the person's words; `None` when the words of its
    /// state stand.
    pub fn waits(&self, id: &str) -> Option<String> {
        let st = self.inner.state.lock().unwrap();
        crate::graph::waits_of(&st, &st.tasks.get(id)?.record)
    }

    /// Open tasks waiting for the person to answer their question, longest waiting first. Each
    /// task's `question` says what it asks (ADR 0036).
    pub fn questions(&self) -> Vec<TaskRecord> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<TaskRecord> = st
            .tasks
            .values()
            .map(|t| &t.record)
            .filter(|r| !r.state.is_final() && r.question.as_ref().is_some_and(Question::open))
            .cloned()
            .collect();
        v.sort_by_key(|r| r.question.as_ref().map(|q| q.asked_ms));
        v
    }

    /// Answer a task's question. While its run waits, the answer goes to it. When that run is
    /// gone (the process restarted), the answer is kept and the task runs again; when its agent
    /// asks the same call, this answers it. Grants the answer gives are kept either way.
    pub fn answer(&self, task: &str, decision: ApprovalDecision) -> Result<(), OrchError> {
        self.answer_current(task, None, decision)
    }

    pub fn answer_question(
        &self,
        task: &str,
        question: &str,
        decision: ApprovalDecision,
    ) -> Result<(), OrchError> {
        self.answer_current(task, Some(question), decision)
    }

    /// A window's answer to `card` (the request it shows), settled before the work it starts
    /// (an install, a sign-in). It is the question's answer when the card asks what the question
    /// asks, or says no: an Install before a start does not answer the start. False when another
    /// client answered first, or the question the card was for is gone.
    pub fn answer_card(
        &self,
        task: &str,
        card: &serde_json::Value,
        decision: ApprovalDecision,
    ) -> bool {
        let mut st = self.inner.state.lock().unwrap();
        let Some(t) = st.tasks.get_mut(task) else {
            return true;
        };
        // Another client takes the sender with its answer; a window leaves it, so the
        // second card of one call (Install, then the start) is answered too.
        let elsewhere = t.answer.is_none();
        let Some(q) = t.record.question.as_mut() else {
            return false;
        };
        let asks_it = card["action"] == q.request.action.as_str();
        let same_call = match &q.request.invocation {
            Some(i) => serde_json::to_value(i).is_ok_and(|i| i == card["invocation"]),
            None => {
                // An install asked again says what failed; it is still the same question.
                let mut input = card["input"].clone();
                if let Some(input) = input.as_object_mut() {
                    input.remove("failed");
                }
                card["invocation"].is_null() && asks_it && input == q.request.input
            }
        };
        if !same_call || (elsewhere && !q.open()) {
            return false;
        }
        if asks_it || decision == ApprovalDecision::Deny {
            q.answer = Some(decision);
        } else if q.open() {
            // The person is here: the question's time starts again while its work runs.
            q.asked_ms = now_ms();
        }
        true
    }

    fn answer_current(
        &self,
        task: &str,
        expected: Option<&str>,
        decision: ApprovalDecision,
    ) -> Result<(), OrchError> {
        self.inner.require_execution_control(task)?;
        if decision == ApprovalDecision::Unanswered {
            return Err(OrchError::NotAllowed("that is not an answer".into()));
        }
        let inner = &self.inner;
        let (live, question, answered) = {
            let mut st = inner.state.lock().unwrap();
            let t = st
                .tasks
                .get_mut(task)
                .ok_or_else(|| OrchError::UnknownTask(task.into()))?;
            let stopped = t.stop.as_ref().is_some_and(|s| *s != Stop::Suspend);
            let closed = t
                .record
                .missed
                .iter()
                .any(|m| expected.is_none_or(|id| m.question == id));
            let q = t
                .record
                .question
                .as_mut()
                .filter(|q| expected.is_none_or(|id| !closed || q.id == id))
                .filter(|_| !stopped && !t.record.state.is_final())
                .ok_or_else(|| {
                    OrchError::NotAllowed(if closed {
                        unanswered::CLOSED.into()
                    } else {
                        format!("task {task} waits for no answer")
                    })
                })?;
            if expected.is_some_and(|expected| q.id != expected) {
                return Err(OrchError::NotAllowed(
                    "that approval is no longer pending".into(),
                ));
            }
            if !q.open() {
                return Err(OrchError::AlreadyAnswered);
            }
            q.request
                .check_answer(decision)
                .map_err(|why| OrchError::NotAllowed(why.into()))?;
            // A window answers its card instead, and its yes starts the work (`answer_card`).
            if let Yes::Here(line) = &q.yes {
                if decision.allows() {
                    return Err(OrchError::NotAllowed(line.clone()));
                }
            }
            // Settled under the state lock: only this answer goes on (see `Inner::settle`).
            q.answer = Some(decision);
            (t.answer.take(), q.clone(), t.answered.clone())
        };
        if let Some(tx) = live {
            if tx.send(decision).is_ok() {
                return Ok(());
            }
        }
        if let Some(gate) = &inner.approvals {
            gate.remember(&question.request, decision);
        }
        inner.update_task(task, |t| {
            if let Some(q) = &mut t.question {
                q.answer = Some(decision);
            }
        });
        inner.emit(EventKind::answered(task, &question.id, decision));
        answered.notify_one();
        Ok(())
    }

    /// Every task, oldest first.
    pub fn tasks(&self) -> Vec<TaskRecord> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<TaskRecord> = st.tasks.values().map(|t| t.record.clone()).collect();
        v.sort_by_key(|t| (t.created_ms, t.id.clone()));
        v
    }

    /// Request cancellation of a task and every unfinished task it delegated. This returns
    /// when cancellation is requested; observe the final task state for completion. A task that
    /// stands for work elsewhere has no run to notice the stop: it ends as cancelled at once.
    pub fn cancel(&self, task: &str) -> Result<(), OrchError> {
        self.inner.require_execution_control(task)?;
        if !self.inner.state.lock().unwrap().tasks.contains_key(task) {
            return Err(OrchError::UnknownTask(task.into()));
        }
        self.inner.cancel_tree(task, Stop::Cancel);
        let stands_in = self
            .inner
            .state
            .lock()
            .unwrap()
            .tasks
            .get(task)
            .is_some_and(|t| t.record.elsewhere.is_some() && !t.record.state.is_final());
        if stands_in {
            let inner = self.inner.clone();
            let id = task.to_string();
            tokio::spawn(async move { inner.finish(&id, Final::cancelled("cancelled")).await });
        }
        Ok(())
    }

    /// Requests cancellation, then waits until the task and its delegated descendants finish.
    pub async fn cancel_and_wait(&self, task: &str) -> Result<(), OrchError> {
        self.cancel(task)?;
        let mut pending = vec![task.to_string()];
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            self.cancel(&id)?;
            let record = self.wait(&id).await?;
            pending.extend(record.children);
        }
        Ok(())
    }

    /// Stop scheduling work for `agent`. A task it is running stops at the next step and is
    /// suspended; it runs again, from the agent's working state, on [`resume`](Self::resume).
    pub fn suspend(&self, agent: &str) -> Result<(), OrchError> {
        self.inner.require_agent_control(agent)?;
        self.inner.named_may_start(agent)?;
        self.inner.suspend(agent)
    }

    pub fn resume(&self, agent: &str) -> Result<(), OrchError> {
        self.inner.require_agent_control(agent)?;
        self.inner.named_may_start(agent)?;
        self.inner.resume(agent)
    }

    /// Cancel everything `agent` has open, close its model session, and take no more work
    /// for it. Its records and store stay.
    pub async fn terminate(&self, agent: &str) -> Result<(), OrchError> {
        self.inner.require_agent_control(agent)?;
        self.inner.terminate(agent).await?;
        // An ended agent runs nothing on a schedule either.
        let mine: Vec<String> = {
            let st = self.inner.state.lock().unwrap();
            st.schedules
                .values()
                .filter(|s| s.agent == agent)
                .map(|s| s.id.clone())
                .collect()
        };
        for id in mine {
            self.inner.drop_schedule(&id)?;
        }
        Ok(())
    }

    /// Run a failed or cancelled task again (one more attempt).
    pub fn retry(&self, task: &str) -> Result<(), OrchError> {
        self.inner.retry(task)
    }

    /// Send `agent` a message from the application (`from` names the sender, for example
    /// "user").
    pub fn message(&self, from: &str, agent: &str, text: &str) -> Result<bool, OrchError> {
        self.inner.require_agent_control(agent)?;
        self.inner.send(from, agent, text, None)
    }

    /// Send a note with a frozen, descriptive context snapshot.
    pub fn message_with_context(
        &self,
        from: &str,
        agent: &str,
        text: &str,
        context: &str,
    ) -> Result<bool, OrchError> {
        self.inner.require_agent_control(agent)?;
        self.inner
            .send_with_context(from, agent, text, None, context, None)
    }

    /// [`message_with_context`](Self::message_with_context) into one conversation of `agent`
    /// ([`TaskSpec::thread`]): its running task, else that conversation's next one. `None`: the
    /// default conversation.
    pub fn message_thread(
        &self,
        from: &str,
        agent: &str,
        thread: Option<&str>,
        text: &str,
        context: &str,
    ) -> Result<bool, OrchError> {
        self.inner.require_agent_control(agent)?;
        if let Some(thread) = thread {
            let record = self
                .agent(agent)
                .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
            self.inner.check_thread(&record, thread)?;
        }
        self.inner
            .send_with_context(from, agent, text, None, context, thread)
    }

    /// Live events, including streamed text (which is not stored).
    /// Reach the person's agents on other computers from now on (ADR 0140).
    pub fn set_others(&self, others: Arc<dyn crate::others::OtherAgents>) {
        *self.inner.others.write().unwrap() = Some(others);
    }

    /// Let the agents the person asks on their own turn see the person's agents in every
    /// project, from now on (ADR 0175).
    pub fn set_persons_agents(&self, agents: Arc<dyn crate::persons_agents::PersonsAgents>) {
        *self.inner.persons_agents.write().unwrap() = Some(agents);
    }

    /// The work a task here stands for ended on its computer (ADR 0140): the task ends with
    /// its answer, or fails with `error`. A task that is not such work, or already ended, is
    /// left as it is. Whether it ended now.
    pub async fn finish_elsewhere(&self, task: &str, answer: Result<String, String>) -> bool {
        let open = {
            let st = self.inner.state.lock().unwrap();
            st.tasks
                .get(task)
                .is_some_and(|t| t.record.elsewhere.is_some() && !t.record.state.is_final())
        };
        if !open {
            return false;
        }
        let f = match answer {
            Ok(text) => Final::done(text),
            Err(error) => Final::failed(error),
        };
        self.inner.finish(task, f).await;
        true
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OrchEvent> {
        self.inner.events.subscribe()
    }

    /// Stored events after `seq`, oldest first.
    pub fn events(&self, after: u64, limit: usize) -> Result<Vec<OrchEvent>, OrchError> {
        let mut out = self.inner.events_after(after, limit)?;
        self.inner.recall_words(&mut out)?;
        Ok(out)
    }

    /// Every stored event of one task: its lifecycle, its agent's runtime events, the
    /// delegations it made.
    pub fn task_trace(&self, task: &str) -> Result<Vec<OrchEvent>, OrchError> {
        self.tasks_trace(&[task])
    }

    /// [`task_trace`](Self::task_trace) of several tasks, read once.
    pub fn tasks_trace(&self, tasks: &[&str]) -> Result<Vec<OrchEvent>, OrchError> {
        let store = &self.inner.engine.store;
        let mut out = read_events(store.list_task_events(&self.inner.stream, tasks)?)?;
        self.inner.recall_words(&mut out)?;
        Ok(out)
    }

    /// A chat's history: the traces of `tasks`, in their order, and the messages the person
    /// sent `agent`. Both are found by index.
    pub fn histories(
        &self,
        tasks: &[&str],
        agent: Option<&str>,
    ) -> Result<(Vec<Vec<OrchEvent>>, Vec<OrchEvent>), OrchError> {
        let mut traces = vec![Vec::new(); tasks.len()];
        for event in self.tasks_trace(tasks)? {
            for (task, trace) in tasks.iter().zip(&mut traces) {
                if event.kind.concerns_task(task) {
                    trace.push(event.clone());
                }
            }
        }
        let mut messages = Vec::new();
        if let Some(agent) = agent {
            let store = &self.inner.engine.store;
            messages = read_events(store.list_person_events(&self.inner.stream, agent)?)?;
            messages.retain(|e| matches!(e.kind, EventKind::Message { .. }));
        }
        Ok((traces, messages))
    }

    /// What `task` has written since its last action, when it is one of this orchestrator's.
    pub fn writing(&self, task: &str) -> Option<String> {
        let st = self.inner.state.lock().unwrap();
        st.tasks.get(task).map(|t| t.writing.text().to_string())
    }

    /// The rule sets in the store; bind them to the project, an agent or a task.
    pub fn rule_book(&self) -> RuleBook<'_> {
        RuleBook::new(&self.inner.engine.store)
    }

    /// The call `task` is in now, when it runs here.
    pub fn step(&self, task: &str) -> Option<Step> {
        let st = self.inner.state.lock().unwrap();
        let mut steps = st.agents.values().filter_map(|a| a.step.as_ref());
        steps.find(|s| s.task == task).cloned()
    }

    /// The live graph: agents, tasks, edges, sessions, capacity.
    pub fn graph(&self) -> crate::Graph {
        crate::graph::build(&self.inner)
    }

    /// Release vendor sessions idle longer than the session policy allows.
    pub async fn sweep_idle(&self) -> usize {
        self.inner.models.sweep_idle().await
    }

    /// Run [`sweep_idle`](Self::sweep_idle) every `every` while the orchestrator lives.
    pub fn spawn_sweeper(&self, every: Duration) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(inner) = weak.upgrade() else { break };
                inner.models.sweep_idle().await;
            }
        })
    }

    // ---- schedules ---------------------------------------------------------------------

    /// Hand `agent` this task at the times `when` says, from now on, until
    /// [`unschedule`](Self::unschedule) (see [`crate::schedule`]). Each run is a task like any
    /// other; its state-changing actions ask, as the agent's always do.
    pub fn schedule(
        &self,
        agent: &str,
        task: TaskSpec,
        when: When,
    ) -> Result<ScheduleRecord, OrchError> {
        self.schedule_with(agent, task, when, ScheduleChange::default())
    }

    /// [`schedule`](Self::schedule) with its policies set (`if_missed`, `overlap`, `retries`),
    /// its `budget` and its `expect`; the other fields of `opts` are ignored.
    pub fn schedule_with(
        &self,
        agent: &str,
        task: TaskSpec,
        when: When,
        opts: ScheduleChange,
    ) -> Result<ScheduleRecord, OrchError> {
        self.schedule_within(agent, task, when, opts, usize::MAX)
    }

    /// Whether the work of `task` is lent nothing of the person's (ADR 0179).
    pub(crate) fn lends_nothing(&self, task: &str) -> bool {
        from_elsewhere(&self.inner.state.lock().unwrap(), task)
    }

    /// Whether an agent `task` makes may act alone.
    pub(crate) fn makes_alone(&self, task: &str) -> bool {
        Inner::makes_alone_in(&self.inner.state.lock().unwrap(), task)
    }

    /// Mark the runs of schedule `id` as lent nothing from now on.
    pub(crate) fn lend_nothing(&self, id: &str) -> Result<ScheduleRecord, OrchError> {
        self.inner.change(id, |s| {
            s.task.from_computer = true;
            Ok(())
        })
    }

    /// [`schedule_with`](Self::schedule_with), refused when the project already keeps `cap`
    /// schedules. The count is taken under the same lock as the insert, so two calls at once
    /// cannot both pass at `cap - 1`.
    pub fn schedule_within(
        &self,
        agent: &str,
        task: TaskSpec,
        when: When,
        opts: ScheduleChange,
        cap: usize,
    ) -> Result<ScheduleRecord, OrchError> {
        let when = when.normalized().map_err(OrchError::NotAllowed)?;
        self.inner.named_may_start(agent)?;
        let task = self.inner.outside_as_its_item(task);
        match self.agent(agent) {
            Some(a) if a.on_program() && !task.outside.is_empty() => {
                return Err(no_outside_work(&a.name));
            }
            None => return Err(OrchError::UnknownAgent(agent.into())),
            Some(a) if a.state == AgentState::Terminated => {
                return Err(OrchError::Terminated(agent.into()));
            }
            _ => {}
        }
        if task.objective.trim().is_empty() {
            return Err(OrchError::NotAllowed("a task needs an objective".into()));
        }
        if !task.images.is_empty() {
            return Err(OrchError::NotAllowed(
                "a schedule cannot carry pictures".into(),
            ));
        }
        let mut task = task;
        if let Some(budget) = &opts.budget {
            budget.apply(&mut task);
        }
        if let Some(expect) = &opts.expect {
            task.expect = expect.clone();
        }
        task.expect = self.inner.admit_schedule_expect(agent, &task.expect)?;
        // A start kept from another person's computer stays theirs, whoever moves it.
        let theirs = task.from_computer && task.started_by != StartedBy::Owner;
        task.started_by = StartedBy::of(ark_runtime::per_agent::owners_call() && !theirs);
        task.from_computer |= ark_runtime::per_agent::serving_peer();
        let mut rec = ScheduleRecord::new(self.inner.project.id.as_str(), agent, task, when);
        if rec.next_ms().is_none() {
            return Err(OrchError::NotAllowed(format!(
                "{} has passed; give a time still to come",
                rec.says
            )));
        }
        opts.policies(&mut rec);
        let _one = self.inner.ticks.lock().unwrap();
        if self.inner.state.lock().unwrap().schedules.len() >= cap {
            return Err(OrchError::NotAllowed(format!(
                "this folder keeps at most {cap} schedules; delete one first"
            )));
        }
        let rec = self.inner.save_schedule(&rec)?;
        self.inner
            .state
            .lock()
            .unwrap()
            .schedules
            .insert(rec.id.clone(), rec.clone());
        self.inner.emit(EventKind::Scheduled {
            schedule: rec.id.clone(),
            agent: agent.to_string(),
            objective: clip(&rec.task.objective, 300),
            says: rec.says.clone(),
        });
        Ok(rec)
    }

    /// The schedules kept (running or paused), soonest first, paused last.
    pub fn schedules(&self) -> Vec<ScheduleRecord> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<ScheduleRecord> = st.schedules.values().cloned().collect();
        v.sort_by_key(|s| (s.next_ms().is_none(), s.next_ms(), s.created_ms));
        v
    }

    pub fn schedule_record(&self, id: &str) -> Option<ScheduleRecord> {
        self.inner.state.lock().unwrap().schedules.get(id).cloned()
    }

    /// Where a schedule is: scheduled, running, asking, retrying, succeeded, failed, paused.
    pub fn schedule_state(&self, s: &ScheduleRecord) -> crate::ScheduleState {
        let st = self.inner.state.lock().unwrap();
        let last = s
            .last_task
            .as_ref()
            .and_then(|t| st.tasks.get(t))
            .map(|t| &t.record);
        crate::ScheduleState::of(s, last)
    }

    /// Stop a schedule. A run already working goes on (cancel its task to stop it); one only
    /// waiting to try again is cancelled. The runs it made stay, with their results.
    pub fn unschedule(&self, id: &str) -> Result<ScheduleRecord, OrchError> {
        let rec = {
            let _one = self.inner.ticks.lock().unwrap();
            self.inner.schedule_may_start(id)?;
            let gone = self.inner.drop_schedule(id)?;
            gone.ok_or_else(|| self.inner.no_schedule(id))?
        };
        self.inner.cancel_waiting_retry(&rec);
        Ok(rec)
    }

    /// [`unschedule`](Self::unschedule), and end the agent made for the schedule when no other
    /// schedule uses it and it has no open task.
    pub async fn stop_schedule(&self, id: &str) -> Result<ScheduleRecord, OrchError> {
        let rec = self.unschedule(id)?;
        let used = self.schedules().iter().any(|s| s.agent == rec.agent);
        let busy = self
            .agent(&rec.agent)
            .is_some_and(|a| !a.running.is_empty() || a.state == AgentState::Running);
        if rec.own_agent && !used && !busy {
            self.terminate(&rec.agent).await?;
        }
        Ok(rec)
    }

    /// Mark a schedule's agent as made for it ([`ScheduleRecord::own_agent`]).
    pub(crate) fn own_agent(&self, id: &str) {
        let _one = self.inner.ticks.lock().unwrap();
        let found = self.inner.state.lock().unwrap().schedules.get(id).cloned();
        if let Some(mut s) = found {
            s.own_agent = true;
            self.inner.keep_schedule(s);
        }
    }

    /// Keep a schedule but run nothing until [`resume_schedule`](Self::resume_schedule). A run
    /// already working goes on; one only waiting to try again is cancelled.
    pub fn pause_schedule(&self, id: &str) -> Result<ScheduleRecord, OrchError> {
        let rec = self.inner.change(id, |s| {
            s.apply(ScheduleEvent::Pause)?;
            s.admission_slot_ms = None;
            Ok(())
        })?;
        self.inner.cancel_waiting_retry(&rec);
        Ok(rec)
    }

    /// Run a paused schedule again from its next time; the times missed while it was paused do
    /// not run. The owner's runs on what is lent to them, so only they start it again (ADR 0149).
    pub fn resume_schedule(&self, id: &str) -> Result<ScheduleRecord, OrchError> {
        self.inner.change(id, |s| {
            if s.task.owners() && !ark_runtime::per_agent::owners_call() {
                return Err(OrchError::NotAllowed(
                    "only the person who made this schedule can start it again".into(),
                ));
            }
            s.admission_error = None;
            s.admission_failures = 0;
            s.admission_retry_ms = None;
            let next = s
                .admission_slot_ms
                .take()
                .or_else(|| s.when.next_after(now_ms().max(s.last_ms.unwrap_or(0))));
            s.apply(ScheduleEvent::Resume { next }).map_err(|_| {
                OrchError::NotAllowed(format!(
                    "{} has passed; change its time to run it again",
                    s.says
                ))
            })
        })
    }

    /// Change what a schedule runs or when. Runs already started keep what they were given.
    pub fn change_schedule(
        &self,
        id: &str,
        change: ScheduleChange,
    ) -> Result<ScheduleRecord, OrchError> {
        let when = match &change.when {
            Some(w) => Some(w.normalized().map_err(OrchError::NotAllowed)?),
            None => None,
        };
        let expect = match &change.expect {
            Some(patterns) => {
                let agent = self
                    .inner
                    .state
                    .lock()
                    .unwrap()
                    .schedules
                    .get(id)
                    .map(|s| s.agent.clone());
                match agent {
                    Some(agent) => Some(self.inner.admit_schedule_expect(&agent, patterns)?),
                    None => None,
                }
            }
            None => None,
        };
        self.inner.change(id, |s| {
            let owners = ark_runtime::per_agent::owners_call() && s.task.owners();
            s.task.started_by = StartedBy::of(owners);
            s.task.from_computer |= ark_runtime::per_agent::serving_peer();
            if let Some(patterns) = &expect {
                s.task.expect = patterns.clone();
            }
            if let Some(budget) = &change.budget {
                budget.apply(&mut s.task);
            }
            if let Some(o) = change.objective.as_deref().map(str::trim) {
                if o.is_empty() {
                    return Err(OrchError::NotAllowed("a task needs an objective".into()));
                }
                s.task.objective = o.to_string();
            }
            if let Some(c) = &change.context {
                s.task.context = c.trim().to_string();
            }
            if let Some(mut w) = when.clone() {
                // A new time of day is read in the zone the schedule had, unless it names one.
                if w.tz.is_none() && w.every_minutes.is_none() {
                    w.tz = s.when.tz.clone().or_else(crate::schedule::system_zone);
                }
                let now = now_ms();
                if w.next_after(now).is_none() {
                    return Err(OrchError::NotAllowed(format!(
                        "{} has passed; give a time still to come",
                        w.describe()
                    )));
                }
                s.says = w.describe();
                s.when = w;
                s.admission_slot_ms = None;
                s.admission_error = None;
                s.admission_failures = 0;
                s.admission_retry_ms = None;
                let next = s.when.next_after(now);
                s.apply(ScheduleEvent::Retime { next }).map_err(|_| {
                    OrchError::NotAllowed(format!(
                        "{} has passed; give a time still to come",
                        s.says
                    ))
                })?;
            }
            change.policies(s);
            Ok(())
        })
    }

    /// Start a run now, outside the schedule's times; its next time stays. Refused while a run
    /// is open, unless the schedule allows overlap. A paused schedule stays paused.
    pub async fn run_schedule_now(&self, id: &str) -> Result<String, OrchError> {
        self.run_schedule_now_inner(id, None).await
    }

    pub async fn run_schedule_now_with_key(
        &self,
        id: &str,
        request: &str,
    ) -> Result<String, OrchError> {
        crate::schedule::manual_receipt_id(self.project().id.as_str(), id, request)?;
        self.run_schedule_now_inner(id, Some(request)).await
    }

    async fn run_schedule_now_inner(
        &self,
        id: &str,
        request: Option<&str>,
    ) -> Result<String, OrchError> {
        let durable = self.inner.engine.store.transact_records::<_, OrchError>(
            self.project().id.as_str(),
            |tx| {
                tx.get_record(SCHEDULE, id)?
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .transpose()
                    .map_err(Into::into)
            },
        )?;
        if durable.as_ref().is_some_and(ScheduleRecord::retired) {
            return Err(self.inner.no_schedule(id));
        }
        if let Some(request) = request {
            if let Some(receipt) = self.schedule_run_receipt(id, request)? {
                return Ok(receipt.execution);
            }
        }
        let mut record = durable.ok_or_else(|| self.inner.no_schedule(id))?;
        self.inner.named_may_start(&record.agent)?;
        let open = self.inner.open_runs(id);
        if (open > 0 && !record.overlap) || open >= MAX_OPEN_RUNS {
            return Err(OrchError::NotAllowed(
                "a run is still under way; wait for it to end".into(),
            ));
        }
        let now = now_ms();
        self.inner
            .start_run(&mut record, now, now, false, request)
            .await
    }

    pub fn schedule_run_receipt(
        &self,
        id: &str,
        request: &str,
    ) -> Result<Option<crate::ScheduleRunReceipt>, OrchError> {
        let key = crate::schedule::manual_receipt_id(self.project().id.as_str(), id, request)?;
        self.inner
            .engine
            .store
            .transact_records(self.project().id.as_str(), |tx| {
                let receipt: Option<crate::ScheduleRunReceipt> = tx
                    .get_record(crate::schedule::MANUAL_RECEIPT, &key)?
                    .map(serde_json::from_value)
                    .transpose()?;
                if receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.schedule != id || receipt.request != request)
                {
                    return Err(OrchError::NotAllowed(
                        "the manual trigger key names another execution".into(),
                    ));
                }
                Ok(receipt)
            })
    }

    pub fn calendar_snapshot(
        &self,
        from: u64,
        to: u64,
    ) -> Result<crate::schedule::CalendarSnapshot, OrchError> {
        if from >= to || to - from > 62 * 86_400_000 {
            return Err(OrchError::NotAllowed(
                "the calendar window must be at most 62 days".into(),
            ));
        }
        self.inner
            .engine
            .store
            .transact_records(self.project().id.as_str(), |tx| {
                let schedules = tx
                    .records_page(SCHEDULE, "created_ms", None, 1001)?
                    .into_iter()
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .filter(|schedule| schedule.as_ref().map_or(true, |s| !s.retired()))
                    .collect::<Result<Vec<_>, _>>()?;
                let tasks = tx
                    .records_overlapping(
                        TASK,
                        "created_ms",
                        "finished_ms",
                        from..to,
                        Some("schedule"),
                        1001,
                    )?
                    .into_iter()
                    .filter_map(|v| TaskRecord::listed(v).ok())
                    .collect::<Vec<_>>();
                if schedules.len() > 1000 || tasks.len() > 1000 {
                    return Err(OrchError::NotAllowed(
                        "the calendar has too many executions; choose a shorter period".into(),
                    ));
                }
                Ok(crate::schedule::CalendarSnapshot { schedules, tasks })
            })
    }

    /// A schedule's runs, newest first: each is a task with its state, result, error, outputs
    /// and times; its trace is [`task_trace`](Self::task_trace).
    pub fn schedule_runs(&self, id: &str, limit: usize) -> Vec<TaskRecord> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<TaskRecord> = st
            .tasks
            .values()
            .filter(|t| t.record.schedule.as_deref() == Some(id))
            .map(|t| t.record.clone())
            .collect();
        v.sort_by_key(|t| std::cmp::Reverse((t.created_ms, t.id.clone())));
        v.truncate(limit);
        v
    }

    /// Start every schedule due at `now_ms`; returns the tasks started. The orchestrator's
    /// timer calls this; an app with its own clock (or a test) can too.
    pub async fn tick_schedules(&self, now_ms: u64) -> Vec<String> {
        self.inner.tick_schedules(now_ms).await
    }

    /// Run [`tick_schedules`](Self::tick_schedules) every `every` while the orchestrator lives.
    /// [`OrchestratorBuilder::build`] starts one when it runs inside a tokio runtime.
    pub fn spawn_schedule_timer(&self, every: Duration) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { break };
                inner.tick_schedules(now_ms()).await;
                drop(inner);
                tokio::time::sleep(every).await;
            }
        })
    }

    // ---- the boards --------------------------------------------------------------------

    /// Every board's items in order: To do, In progress, Done (latest first). See
    /// [`crate::board`].
    pub fn board(&self) -> Vec<WorkItem> {
        let st = self.inner.state.lock().unwrap();
        let mut items: Vec<WorkItem> = st.work.values().cloned().collect();
        for item in &mut items {
            board::shown(item, |id| st.tasks.get(id).map(|t| &t.record));
        }
        board::ordered(items)
    }

    /// The project's boards, the latest activity first.
    pub fn boards(&self) -> Vec<Board> {
        let st = self.inner.state.lock().unwrap();
        let items: Vec<WorkItem> = st.work.values().cloned().collect();
        board::latest_first(st.boards.values().cloned().collect(), &items)
    }

    /// The board for `goal`: the one with that goal, or a new one. `chat` is the conversation
    /// that asks for it, if one does.
    pub fn add_board(
        &self,
        by: &str,
        goal: &str,
        chat: Option<String>,
    ) -> Result<Board, OrchError> {
        self.inner.add_board(by, goal, chat)
    }

    /// Change a board's goal or its page.
    pub fn change_board(
        &self,
        by: &str,
        id: &str,
        change: board::BoardChange,
    ) -> Result<Board, OrchError> {
        self.inner.change_board(by, id, change)
    }

    /// Remove a board, its items and their starts. Tasks run for them stay as they are.
    pub fn remove_board(&self, id: &str) -> Result<Board, OrchError> {
        let items: Vec<String> = self
            .board()
            .into_iter()
            .filter(|item| item.board == id)
            .map(|item| item.id)
            .collect();
        let board = self.inner.remove_board(id)?;
        for item in &items {
            self.drop_start(item)?;
        }
        Ok(board)
    }

    pub fn work_item(&self, id: &str) -> Option<WorkItem> {
        let st = self.inner.state.lock().unwrap();
        let mut item = st.work.get(id).cloned()?;
        board::shown(&mut item, |id| st.tasks.get(id).map(|t| &t.record));
        Some(item)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stop {
    Cancel,
    Suspend,
    Limit(String),
    /// The process is stopping ([`Engine::stop_soon`]): the task continues after the restart.
    Restart,
}

#[derive(Default)]
struct Slots {
    place: Option<places::Place>,
    /// Delegation waits in progress; capacity is given back while any runs.
    waiters: usize,
}

pub(crate) struct AgentRt {
    pub record: AgentRecord,
    status: watch::Sender<AgentState>,
    pub models: Option<Arc<AgentModels>>,
    /// Model lanes its conversations hold open now ([`Inner::thread_lane`]).
    threads: HashSet<String>,
    /// The agent program its tasks run on, when its model names one (ADR 0043).
    worker: Option<Arc<dyn ark_runtime::worker::Worker>>,
    /// The resolver's default version when `models` was resolved.
    default_version: u64,
    /// Its current call (see [`Step`]).
    pub step: Option<Step>,
}

pub(crate) struct TaskRt {
    execution_lease: Option<ownership::ExecutionLease>,
    pub record: TaskRecord,
    execution_model: Option<String>,
    /// Whether its run changes things without asking. False until it runs in this process.
    acts_alone: bool,
    cancel: CancelToken,
    stop: Option<Stop>,
    done: watch::Sender<bool>,
    slots: Arc<tokio::sync::Mutex<Slots>>,
    pub waiting_for: Vec<String>,
    delegations: u32,
    /// Where the person's answer goes while the run that asked is waiting for it.
    answer: Option<tokio::sync::oneshot::Sender<ApprovalDecision>>,
    /// Woken when a question kept across a restart is answered.
    answered: Arc<tokio::sync::Notify>,
    /// Picked up again after a restart: its next run continues the interrupted one.
    recovering: bool,
    /// The children it had when this run, which continues it, began: the same hand-over
    /// again is that task, once each.
    handed_before: Vec<String>,
    /// Messages into its run, while it runs.
    steering: Option<Steering>,
    /// When its run, or one of a task it delegated, last did something.
    active: tokio::time::Instant,
    pub writing: words::Writing,
}

impl TaskRt {
    fn new(record: TaskRecord) -> Self {
        TaskRt {
            execution_lease: None,
            execution_model: None,
            acts_alone: false,
            cancel: CancelToken::new(),
            stop: None,
            done: watch::channel(record.state.is_final()).0,
            slots: Default::default(),
            waiting_for: Vec::new(),
            delegations: 0,
            answer: None,
            answered: Default::default(),
            recovering: false,
            handed_before: Vec::new(),
            steering: None,
            active: tokio::time::Instant::now(),
            writing: Default::default(),
            record,
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub agents: HashMap<String, AgentRt>,
    pub tasks: HashMap<String, TaskRt>,
    pub messages: Vec<crate::graph::MessageEdge>,
    pub schedules: HashMap<String, ScheduleRecord>,
    /// The project's boards and their items.
    pub boards: HashMap<String, Board>,
    pub work: HashMap<String, WorkItem>,
    /// First chats made before their first run, to name its folder (ADR 0190).
    unopened: std::collections::HashSet<String>,
}

/// Whether `agent` may use `action` on the person's agents on `task` (ADR 0175): only on the
/// person's own chat turn, never on an agent program, and only when its tools name the action.
pub(crate) fn may_use_persons_agents(task: &TaskRecord, agent: &AgentRecord, action: &str) -> bool {
    task.own_chat_turn()
        && !agent.on_program()
        && agent.spec.tools.iter().any(|p| action_matches(p, action))
}

/// The turn that makes an agent, and the request it counts against.
struct Creation<'a> {
    task: &'a str,
    root: &'a str,
    checked_here: bool,
}

/// What [`Inner::creation_room`] tells a creating turn.
struct CreationRoom {
    root: String,
    limit: usize,
    used: usize,
    inherited: String,
    /// Whether what it makes may act alone.
    alone: bool,
}

pub(crate) struct Inner {
    me: Weak<Inner>,
    /// Told when an agent's settings change.
    settings: watch::Sender<()>,
    pub engine: Arc<Engine>,
    /// The person's agents on other computers, when the app links any (ADR 0140).
    others: std::sync::RwLock<Option<Arc<dyn crate::others::OtherAgents>>>,
    /// The person's agents in every project, when the app holds several (ADR 0175).
    persons_agents: std::sync::RwLock<Option<Arc<dyn crate::persons_agents::PersonsAgents>>>,
    base: AgentProfile,
    profiles: Vec<NamedProfile>,
    context_budget: Option<u32>,
    max_steps: usize,
    planner: bool,
    critic: bool,
    pub project: Project,
    pub models: Arc<dyn ModelResolver>,
    approvals: Option<Arc<ApprovalGate>>,
    /// Tools each agent gets its own of (the web on its model, its own browser), built at each
    /// task from the agent's current model.
    per_agent: Vec<Arc<dyn ark_runtime::per_agent::PerAgent>>,
    /// The agent programs an agent may run on (`agent:<name>`), when the app offers them.
    workers: Option<Arc<dyn ark_runtime::worker::Workers>>,
    /// The Computer this app offers, for the checks a run nobody watches makes first (ADR 0157).
    computer: Option<Arc<ark_sdk::prelude::ark_computer::ComputerService>>,
    /// The project processes, to tell a run which of its agent's commands stopped with ARK.
    processes: Option<ark_sdk::prelude::ark_proc::Processes>,
    /// One agent program at a time in a project folder: what changed there is that task's.
    folders: Mutex<HashMap<std::path::PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// The folder each such task holds, from its first run until it ends (a pause included).
    holding: Mutex<HashMap<String, tokio::sync::OwnedMutexGuard<()>>>,
    /// See [`OrchestratorBuilder::unattended_tokens_per_day`].
    daily_tokens: u64,
    places: Arc<places::Places>,
    pub state: Mutex<State>,
    events: broadcast::Sender<OrchEvent>,
    stream: String,
    /// Held while schedules are ticked: one tick at a time.
    ticks: Arc<Mutex<()>>,
    /// A reflect is running (ADR 0166): at most one at a time, one per tick.
    reflecting: std::sync::atomic::AtomicBool,
    conversations: tokio::sync::Mutex<()>,
    choosing: Mutex<()>,
    /// Held while a part of a split task is counted and made, so no more than
    /// [`MAX_OPEN_PIECES`] are.
    splitting: Mutex<()>,
    execution_token: String,
    /// (task, chat): a turn of that chat waits for the task in this process and takes its
    /// result as its call's answer, so it is not posted too. Lost with the process, as the
    /// turn is: then the result is posted ([`ChatWait`]).
    chat_waits: Mutex<Vec<(String, String)>>,
}

/// A chat's turn waiting for a task it handed off. Dropped without [`ChatWait::took`] (the
/// turn was cancelled), the result goes into the chat as a post.
pub(crate) struct ChatWait {
    inner: Arc<Inner>,
    task: String,
    chat: String,
    took: bool,
}

impl ChatWait {
    /// The turn has the result: it reached the chat.
    pub(crate) fn took(mut self, rec: &TaskRecord) {
        self.took = true;
        if rec.report_to.as_deref() == Some(self.chat.as_str()) && reports(rec).is_some() {
            self.inner.update_task(&rec.id, |t| t.reported = true);
        }
    }
}

impl Drop for ChatWait {
    fn drop(&mut self) {
        {
            let mut w = self.inner.chat_waits.lock().unwrap();
            if let Some(i) = w
                .iter()
                .position(|(t, c)| *t == self.task && *c == self.chat)
            {
                w.remove(i);
            }
        }
        if !self.took {
            let rec = self
                .inner
                .state
                .lock()
                .unwrap()
                .tasks
                .get(&self.task)
                .map(|t| t.record.clone());
            if let Some(r) = rec.filter(|r| r.state.is_final()) {
                self.inner.report_back(&r);
            }
        }
    }
}

/// The changes a run finished, a line each for the next brief.
fn changes_made(calls: &[ark_core::Invocation]) -> Vec<String> {
    calls
        .iter()
        .filter(|i| {
            i.risk == ark_core::RiskTier::Mutate && i.status == ark_core::InvocationStatus::Ok
        })
        .map(|i| format!("{} ({})", i.action, clip(&i.output.to_string(), 160)))
        .collect()
}

/// The calls of a run that stopped, with each command as it ended: its call answers while the
/// command goes on, and the command stops with ARK. One that had not ended was cut short, and one
/// that failed may run again (the tests after a fix). Only one that ended well is done.
fn as_they_ended(mut calls: Vec<ark_core::Invocation>) -> Vec<ark_core::Invocation> {
    use ark_core::InvocationStatus as Status;
    use ark_sdk::prelude::ark_proc;
    for call in calls
        .iter_mut()
        .filter(|i| i.action == ark_proc::START && i.status == Status::Ok)
    {
        call.status = match ark_proc::state_of(&call.output) {
            Some(ark_proc::State::Exited) if call.output["code"] == 0 => Status::Ok,
            Some(ark_proc::State::Exited) => Status::Failed,
            _ => Status::Running,
        };
    }
    calls
}

/// What a run's stored turn holds: what people read (the chat, its title, search), so the request
/// and never the brief, which is for the model alone. Nobody wrote a continuation: it has none
/// (ADR 0126).
fn stored_request(task: &TaskRecord) -> String {
    if task.continues.is_some() {
        String::new()
    } else if task.context.trim().is_empty() {
        task.objective.clone()
    } else {
        format!("{}\n\n{}", task.objective, task.context)
    }
}

/// `request`, or nothing when this run follows a restart and the turn that was cut holds it.
fn not_yet_stored(session: &mut Session, engine: &Engine, attempt: u32, request: String) -> String {
    let held = attempt > 1 && session.take_up_cut_turn(engine, &request).unwrap_or(false);
    if held {
        String::new()
    } else {
        request
    }
}

/// What a run's brief repeats of these calls: the changes made and, after a restart, the words.
fn already(calls: &[ark_core::Invocation], resumed: bool) -> (Vec<String>, Vec<String>) {
    let said = said_to_the_person(if resumed { calls } else { &[] });
    (changes_made(calls), said)
}

/// The sentences these calls came with, each once: the person has read them.
fn said_to_the_person(calls: &[ark_core::Invocation]) -> Vec<String> {
    let mut said: Vec<String> = Vec::new();
    for words in calls.iter().filter_map(|i| i.narration.as_deref()) {
        let words = clip(words.trim(), 300);
        if !words.is_empty() && !said.contains(&words) {
            said.push(words);
        }
    }
    said
}

/// The changes a resumed run had under way when it stopped, and a line each for its brief.
fn cut_by_restart(
    calls: &[ark_core::Invocation],
    resumed: bool,
) -> (Vec<ark_core::Invocation>, Vec<String>) {
    let cut: Vec<_> = calls
        .iter()
        .filter(|i| resumed && ark_runtime::engine::may_have_happened(i))
        .cloned()
        .collect();
    let lines = cut
        .iter()
        .map(|i| format!("{} {}", i.action, clip(&i.input.to_string(), 300)))
        .collect();
    (cut, lines)
}

/// Calls a stopped run left open did not finish there.
fn close_open_calls(t: &mut TaskRecord) {
    for c in t.tool_calls.iter_mut().filter(|c| c.ok.is_none()) {
        c.ok = Some(false);
        c.summary = "stopped: the process stopped".into();
    }
}

/// A run's failure that trying again cannot fix: no credit left, a project or action that is not
/// there. Anything else (the model unreachable or overloaded, a reply it could not get right, a
/// store or tool error) may pass, so a task with attempts left tries again. A lent sign-in
/// refused to work that is not the owner's stays refused.
fn final_error(e: &ark_runtime::AgentError) -> bool {
    use ark_runtime::AgentError as E;
    match e {
        E::ModelAway { .. } => !ark_runtime::per_agent::owners_call(),
        E::OutOfCredit { .. } | E::ProjectNotFound(_) | E::UnknownAction(_) | E::Plugin(_) => true,
        _ => false,
    }
}

/// What a task picked up after a restart waits for: the person's answer, or tries again now.
/// A stored usage-limit wait is tried again: another ready model may answer, and a limit that
/// still holds is learned again from one call.
fn wake_after_restart(r: &mut TaskRecord, asking: bool) {
    if asking {
        r.waiting_on = Some(WAITING_PERSON.into());
    } else if r.state != TaskState::Suspended {
        r.limited_by = None;
        r.retry_at_ms = None;
        r.waiting_on = Some(RESTARTED.into());
    }
}

/// What a finished task reports to its chat: (ok, text). Nothing for one that was cancelled
/// (whoever cancelled it knows) or has not finished.
/// What a chat says when work it handed off ended without an answer.
pub const EMPTY_ANSWER: &str = "It finished without an answer.";

fn reports(t: &TaskRecord) -> Option<(bool, String)> {
    match t.state {
        TaskState::Done => Some((true, t.result.clone().unwrap_or_default())),
        TaskState::Failed => Some((false, t.error.clone().unwrap_or_default())),
        _ => None,
    }
}

/// What an agent with nobody to ask is told about its changes. The others read it from the mode
/// their turn runs in (`Harness`).
const CHANGES_FREE: &str = "You make changes without asking.";

fn may_change_model(st: &State, agent: &str) -> bool {
    st.agents.get(agent).is_some_and(|a| match a.record.state {
        AgentState::Idle => true,
        AgentState::Suspended | AgentState::Terminated => false,
        AgentState::Running | AgentState::Waiting => a.record.running.iter().all(|id| {
            st.tasks
                .get(id)
                .is_some_and(|t| t.record.limited_by.is_some())
        }),
    })
}

/// Why [`Inner::try_move`] changed nothing.
enum NotMoved {
    Unknown,
    Refused(Refused),
}

enum Attempt {
    Done(String),
    SavedResultFailed {
        answer: String,
        error: String,
    },
    Stopped(Stop),
    /// A failure another try may not hit (the model unreachable, a reply it could not get right).
    Failed(String),
    /// A failure trying again cannot fix (the account is out of credit).
    Fatal(String),
    /// The account's usage limit is reached: the task waits for it and goes on.
    Limited(Limited),
}

struct Limited {
    provider: String,
    words: String,
    resets_at_ms: Option<u64>,
}

/// How an attempt that ended with `e` is taken.
fn failed_attempt(e: ark_runtime::AgentError) -> Attempt {
    match e {
        ark_runtime::AgentError::UsageLimit {
            provider,
            message,
            resets_at_ms,
        } => Attempt::Limited(Limited {
            provider,
            words: message,
            resets_at_ms,
        }),
        e if final_error(&e) => Attempt::Fatal(e.to_string()),
        e => Attempt::Failed(e.to_string()),
    }
}

/// The stored record of the person's model rules.
const PREFERENCES: &str = "model_preferences";
const PERSON_RULES: &str = "person";

/// How often a usage limit that names no reset time is asked about again before the task
/// fails: after 5, 10, 20 and 40 minutes, then every hour, about nine hours in all.
const LIMIT_ASKS: u32 = 12;

/// When a task a usage limit stopped runs again; `None`: it has waited long enough.
pub fn limit_retry_at(resets_at_ms: Option<u64>, waits: u32, now: u64) -> Option<u64> {
    match resets_at_ms {
        Some(ark_model::AT_ONCE) => Some(now),
        // A reset already past (a wrong clock, a stale answer) is not asked about at once.
        Some(at) => Some(at.max(now + 60_000)),
        None => (waits <= LIMIT_ASKS)
            .then(|| now + (300_000u64 << waits.saturating_sub(1).min(4)).min(3_600_000)),
    }
}

/// What a task waiting for a usage limit says it waits for: `Claude, until 03:20`.
pub fn limit_wait(provider: &str, at: u64) -> String {
    let mut name = provider.to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    let label = crate::schedule::local_label(at);
    // Within a day the hour says it all; `local_label` starts with the week day.
    let until = match label.split_once(' ') {
        Some((_, hour)) if at.saturating_sub(now_ms()) < 24 * 3600 * 1000 => hour,
        _ => label.as_str(),
    };
    format!("{name}, until {until}")
}

struct Final {
    _agent_guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    /// None: not an end, the process is stopping.
    end: Option<Outcome>,
    result: Option<String>,
    error: Option<String>,
}

impl Final {
    fn holding(mut self, guard: tokio::sync::OwnedMutexGuard<()>) -> Self {
        self._agent_guard = Some(guard);
        self
    }
    fn saved_result_failed(answer: String, error: String) -> Self {
        Self {
            _agent_guard: None,
            end: Some(Outcome::Failed),
            result: Some(answer),
            error: Some(error),
        }
    }
    fn done(r: String) -> Self {
        Final {
            _agent_guard: None,
            end: Some(Outcome::Done),
            result: Some(r),
            error: None,
        }
    }
    fn failed(e: impl Into<String>) -> Self {
        Final {
            _agent_guard: None,
            end: Some(Outcome::Failed),
            result: None,
            error: Some(e.into()),
        }
    }
    fn cancelled(why: impl Into<String>) -> Self {
        Final {
            _agent_guard: None,
            end: Some(Outcome::Cancelled),
            result: None,
            error: Some(why.into()),
        }
    }
    /// Not an end: the process is stopping and the task continues after the restart.
    fn left() -> Self {
        Final {
            _agent_guard: None,
            end: None,
            result: None,
            error: None,
        }
    }
}

/// Whether `n` can name an agent: letters, digits, `-`, `_`, `.`, at most 64.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn no_outside_work(agent: &str) -> OrchError {
    OrchError::NotAllowed(format!(
        "`{agent}` runs on an agent program and takes no work from outside ARK"
    ))
}

impl Inner {
    fn arc(&self) -> Arc<Inner> {
        self.me
            .upgrade()
            .expect("the orchestrator is alive while it runs")
    }

    fn lane(&self, agent: &str) -> String {
        format!("{}/{agent}", self.project.id)
    }

    // ---- persistence and events --------------------------------------------------

    pub(crate) fn emit(&self, kind: EventKind) {
        self.emit_words(kind, None, None);
    }

    fn emit_words(&self, kind: EventKind, said: Option<String>, text_from: Option<usize>) {
        let mut ev = OrchEvent {
            seq: 0,
            at_ms: now_ms(),
            project: self.project.id.to_string(),
            said,
            text_from,
            kind,
        };
        if ev.kind.stored() {
            // A board item is stored with its last step only: the store holds the item, the
            // stream what changed.
            let slim = match &ev.kind {
                EventKind::Work { item, by } if item.log.len() > 1 => {
                    let mut item = item.clone();
                    item.log.drain(..item.log.len() - 1);
                    Some(OrchEvent {
                        kind: EventKind::Work {
                            item,
                            by: by.clone(),
                        },
                        ..ev.clone()
                    })
                }
                _ => None,
            };
            match serde_json::to_value(slim.as_ref().unwrap_or(&ev)) {
                Ok(v) => match self.engine.store.append_event(&self.stream, &v) {
                    Ok(seq) => ev.seq = seq,
                    Err(e) => tracing::warn!("could not store an orchestration event: {e}"),
                },
                Err(e) => tracing::warn!("could not encode an orchestration event: {e}"),
            }
        }
        let _ = self.events.send(ev);
    }

    fn events_after(&self, after: u64, limit: usize) -> Result<Vec<OrchEvent>, OrchError> {
        let mut out = Vec::new();
        for (seq, v) in self.engine.store.list_events(&self.stream, after, limit)? {
            let mut e: OrchEvent = serde_json::from_value(v)?;
            e.seq = seq;
            out.push(e);
        }
        Ok(out)
    }

    fn save_agent(&self, r: &AgentRecord) {
        let id = format!("{}/{}", self.project.id, r.name);
        match serde_json::to_value(r) {
            Ok(v) => {
                if let Err(e) =
                    self.engine
                        .store
                        .put_record(AGENT, &id, self.project.id.as_str(), &v)
                {
                    tracing::warn!(agent = %r.name, "could not save the agent: {e}");
                }
            }
            Err(e) => tracing::warn!("could not encode an agent: {e}"),
        }
    }

    /// Replace an agent's standing role. The next task builds its profile from it; a task
    /// that already runs keeps its prompt.
    pub(crate) fn set_standing(&self, name: &str, text: &str) -> Result<String, OrchError> {
        let text = text.trim();
        self.named_may_start(name)?;
        if text.chars().count() > crate::spec::STANDING_MAX_CHARS {
            return Err(OrchError::NotAllowed(format!(
                "the role is at most {} characters",
                crate::spec::STANDING_MAX_CHARS
            )));
        }
        let record = {
            let mut st = self.state.lock().unwrap();
            let a = st
                .agents
                .get_mut(name)
                .ok_or_else(|| OrchError::UnknownAgent(name.into()))?;
            a.record.spec.standing = text.to_string();
            a.record.updated_ms = now_ms();
            a.record.clone()
        };
        self.save_agent(&record);
        self.emit(EventKind::AgentSpawned {
            agent: name.to_string(),
            parent: record.spec.parent.clone(),
            model: record.model.clone(),
        });
        Ok(record.spec.standing)
    }

    /// Whether the task already did anything before this `action` (`role.set` or `groups.set`):
    /// any call that is not one of the two, or a successful call of `action` beside this one
    /// (this call is already in the list). Both read only the person's own message, so each
    /// may come first.
    pub(crate) fn read_before(&self, task: &str, action: &str) -> bool {
        self.state.lock().unwrap().tasks.get(task).is_none_or(|t| {
            let calls = &t.record.tool_calls;
            calls
                .iter()
                .filter(|c| c.action == action && c.ok != Some(false))
                .count()
                > 1
                || calls
                    .iter()
                    .any(|c| c.action != tools::ROLE_SET && c.action != tools::GROUPS_SET)
        })
    }

    fn save_task(&self, r: &TaskRecord) {
        match serde_json::to_value(r) {
            Ok(v) => {
                if let Err(e) =
                    self.engine
                        .store
                        .put_record(TASK, &r.id, self.project.id.as_str(), &v)
                {
                    tracing::warn!(task = %r.id, "could not save the task: {e}");
                }
            }
            Err(e) => tracing::warn!("could not encode a task: {e}"),
        }
    }

    fn save_schedule(&self, record: &ScheduleRecord) -> Result<ScheduleRecord, OrchError> {
        self.engine
            .store
            .transact_records(self.project.id.as_str(), |tx| {
                let mut next = record.clone();
                if let Some(value) = tx.get_record(SCHEDULE, &record.id)? {
                    let current: ScheduleRecord = serde_json::from_value(value)?;
                    if current.version != record.version || current.target != record.target {
                        return Err(OrchError::NotAllowed(
                            "the schedule changed; reload before saving".into(),
                        ));
                    }
                    next.version = next.version.checked_add(1).ok_or_else(|| {
                        OrchError::NotAllowed("the schedule version limit was reached".into())
                    })?;
                    tx.put_record(SCHEDULE, &record.id, &serde_json::to_value(&next)?)?;
                } else {
                    tx.insert_record(SCHEDULE, &record.id, &serde_json::to_value(&next)?)?;
                }
                Ok(next)
            })
    }

    /// Remove a schedule, from memory and the store under one lock, so a tick running at the
    /// same moment cannot put it back.
    fn drop_schedule(&self, id: &str) -> Result<Option<ScheduleRecord>, OrchError> {
        let mut state = self.state.lock().unwrap();
        let record = self
            .engine
            .store
            .transact_records(self.project.id.as_str(), |tx| {
                let record: Option<ScheduleRecord> = tx
                    .get_record(SCHEDULE, id)?
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .transpose()?
                    .filter(|record| !record.retired());
                if record.is_some() {
                    tx.delete_record(SCHEDULE, id)?;
                }
                Ok::<_, OrchError>(record)
            })?;
        if let Some(record) = &record {
            state.schedules.remove(id);
            self.emit(EventKind::Unscheduled {
                schedule: record.id.clone(),
                agent: record.agent.clone(),
                says: record.says.clone(),
            });
        }
        Ok(record)
    }

    fn schedule_may_start(&self, id: &str) -> Result<(), OrchError> {
        let agent = self
            .state
            .lock()
            .unwrap()
            .schedules
            .get(id)
            .map(|s| s.agent.clone());
        agent.map_or(Ok(()), |agent| self.named_may_start(&agent))
    }

    fn no_schedule(&self, id: &str) -> OrchError {
        let known: Vec<String> = self
            .state
            .lock()
            .unwrap()
            .schedules
            .keys()
            .cloned()
            .collect();
        OrchError::NotAllowed(if known.is_empty() {
            format!("no schedule `{id}`; nothing is scheduled")
        } else {
            format!("no schedule `{id}`; the schedules are {}", known.join(", "))
        })
    }

    /// Change a schedule under the timer's lock, so a tick never writes back a copy from
    /// before the change. Nothing changes when `f` refuses.
    fn change(
        &self,
        id: &str,
        f: impl FnOnce(&mut ScheduleRecord) -> Result<(), OrchError>,
    ) -> Result<ScheduleRecord, OrchError> {
        let _one = self.ticks.lock().unwrap();
        self.schedule_may_start(id)?;
        let unavailable = self.no_schedule(id);
        let mut state = self.state.lock().unwrap();
        let s = self
            .engine
            .store
            .transact_records(self.project.id.as_str(), |tx| {
                let mut s = tx
                    .get_record(SCHEDULE, id)?
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .transpose()?
                    .filter(|s| !s.retired())
                    .ok_or(unavailable)?;
                f(&mut s)?;
                s.version = s.version.checked_add(1).ok_or_else(|| {
                    OrchError::NotAllowed("the schedule version limit was reached".into())
                })?;
                tx.put_record(SCHEDULE, id, &serde_json::to_value(&s)?)?;
                Ok::<_, OrchError>(s)
            })?;
        state.schedules.insert(id.into(), s.clone());
        self.emit(EventKind::ScheduleChanged {
            schedule: s.id.clone(),
            agent: s.agent.clone(),
            says: s.says.clone(),
            paused: s.paused(),
        });
        Ok(s)
    }

    /// Store a schedule and keep it in memory; one that will never run again is removed. Not
    /// for a schedule stopped meanwhile.
    fn keep_schedule(&self, s: ScheduleRecord) {
        let mut st = self.state.lock().unwrap();
        if !st.schedules.contains_key(&s.id) {
            return;
        }
        // A one-time schedule stays while its run is open, so it shows how that run goes.
        let running = s
            .last_task
            .as_ref()
            .and_then(|t| st.tasks.get(t))
            .is_some_and(|t| !t.record.state.is_final());
        if s.target.is_some() || s.kept() || running {
            match self.save_schedule(&s) {
                Ok(s) => {
                    st.schedules.insert(s.id.clone(), s);
                }
                Err(error) => {
                    tracing::error!(schedule=%s.id, %error, "could not retain schedule change")
                }
            }
        } else {
            let deleted = self.engine.store.transact_records::<_, OrchError>(
                self.project.id.as_str(),
                |tx| {
                    let current: ScheduleRecord =
                        serde_json::from_value(tx.get_record(SCHEDULE, &s.id)?.ok_or_else(
                            || OrchError::NotAllowed("the schedule is unavailable".into()),
                        )?)?;
                    if current.version != s.version || current.target != s.target {
                        return Err(OrchError::NotAllowed(
                            "the schedule changed before cleanup".into(),
                        ));
                    }
                    tx.delete_record(SCHEDULE, &s.id)?;
                    Ok(())
                },
            );
            match deleted {
                Ok(()) => {
                    st.schedules.remove(&s.id);
                }
                Err(error) => {
                    tracing::error!(schedule=%s.id, %error, "could not remove completed schedule")
                }
            }
        }
    }

    /// Runs of a schedule not finished yet.
    fn open_runs(&self, id: &str) -> usize {
        let st = self.state.lock().unwrap();
        st.tasks
            .values()
            .filter(|t| t.record.schedule.as_deref() == Some(id) && !t.record.state.is_final())
            .count()
    }

    /// Start one run of `s` for the time `slot`, at `now`. Its brief says which time it is for
    /// (and that it is late, when it is); it tries again after a failure that may pass.
    async fn start_run(
        &self,
        s: &mut ScheduleRecord,
        slot: u64,
        now: u64,
        due: bool,
        request: Option<&str>,
    ) -> Result<String, OrchError> {
        self.start_run_with(s, slot, now, due, request, None).await
    }

    /// [`start_run`](Self::start_run), as the continuation of `earlier` (a finished run that
    /// stopped on a limit) when given.
    async fn start_run_with(
        &self,
        s: &mut ScheduleRecord,
        slot: u64,
        now: u64,
        due: bool,
        request: Option<&str>,
        earlier: Option<&Continuation>,
    ) -> Result<String, OrchError> {
        let mut spec = s.task.clone();
        let mut line = format!("This is the run scheduled for {}", s.when.label(slot));
        if let Some(tz) = s
            .when
            .tz
            .as_ref()
            .filter(|_| !line.ends_with(char::is_alphabetic))
        {
            line.push_str(&format!(" ({tz})"));
        }
        line.push('.');
        if let Some(c) = earlier {
            line = c.line.clone();
            spec.previous_run = Some(c.run.as_str().into());
        }
        if now.saturating_sub(slot) > crate::schedule::LATE_MS && earlier.is_none() {
            line.push_str(&format!(
                " It starts late, at {}: nothing ran at that time.",
                s.when.label(now)
            ));
        }
        spec.context = match spec.context.trim() {
            "" => line,
            c => format!("{line}\n{c}"),
        };
        spec.max_attempts = Some(1 + s.retries);
        spec.retry_delay_ms = Some(crate::schedule::RETRY_DELAY_MS);
        // A run asked for now is of whoever asks, and one that carries on is of whom it was for.
        let owners = match earlier {
            Some(c) => {
                spec.from_computer |= from_elsewhere(&self.state.lock().unwrap(), &c.run);
                self.owners_work(&c.run)
            }
            None => due || ark_runtime::per_agent::owners_call(),
        };
        let request_key = if let Some(request) = request {
            crate::schedule::manual_receipt_id(self.project.id.as_str(), &s.id, request)?
        } else if due {
            format!("{}/{slot}", s.id)
        } else {
            format!("{}/{}", s.id, uuid::Uuid::new_v4())
        };
        let receipt = self
            .admit_work_context(
                WorkTarget::Agent {
                    name: s.agent.clone(),
                },
                spec,
                "schedule",
                &request_key,
                Some(admission::ScheduleAdmission {
                    expected: s,
                    slot,
                    now,
                    due,
                    owners,
                    request,
                }),
                None,
            )
            .await?;
        let id = receipt.task.clone().ok_or_else(|| {
            OrchError::NotAllowed("the scheduled execution has no agent task".into())
        })?;
        (Orchestrator { inner: self.arc() }).execute_work(&receipt.id)?;
        *s =
            self.engine
                .store
                .transact_records::<_, OrchError>(self.project.id.as_str(), |tx| {
                    Ok(serde_json::from_value(
                        tx.get_record(SCHEDULE, &s.id)?.ok_or_else(|| {
                            OrchError::NotAllowed("the schedule was removed after admission".into())
                        })?,
                    )?)
                })?;
        self.state
            .lock()
            .unwrap()
            .schedules
            .insert(s.id.clone(), s.clone());
        self.prune_runs(&s.id);
        Ok(id)
    }

    /// Keep a schedule's newest [`RUNS_KEPT`] finished runs; older ones leave the store, so a
    /// schedule that runs every few minutes does not grow it without end.
    fn prune_runs(&self, id: &str) {
        let old: Vec<String> = {
            let st = self.state.lock().unwrap();
            let mut runs: Vec<&TaskRecord> = st
                .tasks
                .values()
                .map(|t| &t.record)
                .filter(|t| t.schedule.as_deref() == Some(id) && t.state.is_final())
                .filter(|t| t.item.is_none() && t.children.is_empty() && t.handoff_key.is_none())
                .collect();
            runs.sort_by_key(|t| std::cmp::Reverse(t.created_ms));
            runs.iter().skip(RUNS_KEPT).map(|t| t.id.clone()).collect()
        };
        for t in old {
            self.state.lock().unwrap().tasks.remove(&t);
            let _ = self.engine.store.delete_record(TASK, &t);
        }
    }

    /// Tell the chat a schedule reports to something about it (no result: a run let go, a pause).
    fn note(&self, s: &ScheduleRecord, text: String) {
        let Some(chat) = &s.task.report_to else {
            return;
        };
        let post = Post::new(&s.agent, clip(&s.task.objective, 80), text, false);
        match ark_runtime::session::post(&self.engine, chat, post.clone()) {
            Ok(_) => self.emit(EventKind::Posted {
                session: chat.clone(),
                task: s.last_task.clone().unwrap_or_default(),
                post,
            }),
            Err(e) => tracing::warn!(schedule = %s.id, "could not post into the chat: {e}"),
        }
    }

    /// A schedule's latest run ended: count a failure in a row (3 pause the schedule and say so
    /// in its chat), or clear the count; an ended one-time schedule goes.
    fn run_ended(&self, run: &TaskRecord) {
        let Some(id) = &run.schedule else { return };
        let one = self.ticks.lock().unwrap();
        let found = self.state.lock().unwrap().schedules.get(id).cloned();
        let Some(mut s) = found else { return };
        if s.last_task.as_deref() != Some(run.id.as_str()) {
            return;
        }
        let mut refused = Vec::new();
        let first = run.previous_run.is_none();
        let partial = partial_stop(run);
        let continuing = continuation_of(run, &s).is_some();
        let count = if s.counted() == Some(run.id.as_str()) {
            Count::Skip
        } else {
            match run.state {
                TaskState::Failed if run.daily_capped() || continuing => Count::Skip,
                TaskState::Failed if !run.missed.is_empty() => Count::Skip,
                // Paused by the person while it ran: their choice, not a failure of the run.
                TaskState::Failed if s.paused() && partial.is_some() => Count::Skip,
                TaskState::Failed => Count::Failure,
                TaskState::Done => Count::Success,
                _ => Count::Skip,
            }
        };
        let stop = match &partial {
            Some(why) if continuing => Partial::Continue { why: why.clone() },
            Some(why) => Partial::Halt { why: why.clone() },
            None if run.state == TaskState::Done => Partial::Cleared,
            None => Partial::Unchanged,
        };
        if let Err(r) = s.apply(ScheduleEvent::RunEnded {
            run: run.id.clone(),
            count,
            first,
            partial: stop,
        }) {
            refused.push(r);
        }
        let mut next = None;
        match &partial {
            Some(why) if continuing => {
                self.note(
                    &s,
                    format!(
                        "Stopped before it finished ({why}). It continues now, {} of {}.",
                        s.continuations(),
                        crate::schedule::MAX_CONTINUATIONS
                    ),
                );
                next = Some(Continuation::of(run, why, &s));
            }
            Some(why) => self.note(
                &s,
                format!(
                    "Stopped before it finished ({why}), and it is not continued again. Ask to run it again to carry on."
                ),
            ),
            None => {}
        }
        let pause = s.failures() >= MAX_FAILURES && !s.paused() && s.active();
        if pause {
            if let Err(r) = self.pause_failing(&mut s) {
                refused.push(r);
            }
        }
        let id = s.id.clone();
        self.keep_schedule(s);
        drop(one);
        for r in refused {
            r.report(&id);
        }
        if let Some(next) = next {
            let me = self.arc();
            tokio::spawn(async move { me.continue_schedule(&id, next).await });
        }
    }

    /// Start the run that carries on from one that stopped on a limit. When it cannot start, the
    /// schedule says so and goes on with its times.
    async fn continue_schedule(self: &Arc<Self>, id: &str, next: Continuation) {
        let durable =
            self.engine
                .store
                .transact_records::<_, OrchError>(self.project.id.as_str(), |tx| {
                    tx.get_record(SCHEDULE, id)?
                        .map(serde_json::from_value::<ScheduleRecord>)
                        .transpose()
                        .map_err(Into::into)
                });
        let mut s = match durable {
            Ok(Some(s)) if !s.paused() => s,
            Ok(_) => {
                self.end_continuation(id, "its schedule was stopped".into(), false);
                return;
            }
            Err(error) => {
                tracing::error!(schedule = %id, %error, "could not read the schedule to continue it");
                return;
            }
        };
        let now = now_ms();
        if let Err(error) = self
            .start_run_with(&mut s, now, now, false, None, Some(&next))
            .await
        {
            tracing::warn!(schedule = %id, %error, "a continuation could not start");
            self.end_continuation(id, format!("could not continue: {error}"), true);
        }
    }

    /// A continuation that will not run. `failed`: the run it was to carry on was not counted
    /// as a failure because it was to continue, so it counts now (ADR 0159).
    fn end_continuation(&self, id: &str, why: String, failed: bool) {
        let Ok(changed) = self.change(id, |s| {
            s.apply(ScheduleEvent::ContinuationEnded { why, failed })?;
            Ok(())
        }) else {
            return;
        };
        if let Some(task) = &changed.last_task {
            if let Err(error) = self.stop_card(task, failed) {
                tracing::error!(%task, %error, "could not update its work item");
            }
        }
        if !failed || changed.failures() < MAX_FAILURES {
            return;
        }
        let one = self.ticks.lock().unwrap();
        let found = self.state.lock().unwrap().schedules.get(id).cloned();
        let Some(mut s) = found.filter(|s| !s.paused() && s.active()) else {
            return;
        };
        let refused = self.pause_failing(&mut s).err();
        self.keep_schedule(s);
        drop(one);
        if let Some(r) = refused {
            r.report(id);
        }
    }

    /// Pause a schedule whose runs keep failing, or cannot start, and say so in its chat.
    fn pause_failing(&self, s: &mut ScheduleRecord) -> Result<(), ScheduleRefused> {
        s.apply(ScheduleEvent::Pause)?;
        let why = match &s.admission_error {
            Some(error) => format!("Paused: it could not start. {error}."),
            None => format!(
                "Paused after {} runs in a row did not finish.",
                s.failures()
            ),
        };
        self.note(
            s,
            format!("{why} Ask to resume it when the cause is fixed."),
        );
        self.emit(EventKind::ScheduleChanged {
            schedule: s.id.clone(),
            agent: s.agent.clone(),
            says: s.says.clone(),
            paused: true,
        });
        Ok(())
    }

    /// A schedule stopped or paused: its run that only waits to try again is cancelled; one
    /// that works goes on.
    fn cancel_waiting_retry(&self, s: &ScheduleRecord) {
        let waiting = {
            let st = self.state.lock().unwrap();
            s.last_task
                .as_ref()
                .and_then(|t| st.tasks.get(t))
                .filter(|t| !t.record.state.is_final() && t.record.retry_at_ms.is_some())
                .map(|t| t.record.id.clone())
        };
        if let Some(t) = waiting {
            self.cancel_tree(&t, Stop::Cancel);
        }
    }

    /// Reflect for the agent that is due and was served longest ago, in a task of its own: the
    /// tick does not wait for the model (ADR 0166).
    fn start_reflect(&self, now: u64) {
        use std::sync::atomic::Ordering;
        /// Lets the next reflect start however this one ends, a panic included.
        struct Reflecting(Arc<Inner>);
        impl Drop for Reflecting {
            fn drop(&mut self) {
                self.0.reflecting.store(false, Ordering::Release);
            }
        }
        if self.reflecting.swap(true, Ordering::AcqRel) {
            return;
        }
        let guard = Reflecting(self.arc());
        if let Some(agent) = self.next_reflect(now) {
            let Some(ticket) = crate::admission().enter() else {
                return;
            };
            tokio::spawn(async move {
                let _admitted = ticket;
                if let Err(error) = guard.0.reflect_agent(&agent, now).await {
                    tracing::error!(%error, agent, "could not reflect on what the person did");
                }
            });
        }
    }

    /// The agent to reflect on now: due, running no task, the one served longest ago. An agent
    /// whose records cannot be read is left out, so it cannot stop the others.
    fn next_reflect(&self, now: u64) -> Option<String> {
        use ark_runtime::reflect;
        let idle: Vec<(String, ProjectId, u64)> = {
            let st = self.state.lock().unwrap();
            st.agents
                .values()
                .filter(|a| {
                    a.record.state != AgentState::Terminated
                        && !a.record.on_program()
                        && a.record.running.is_empty()
                        && !st.tasks.values().any(|t| {
                            t.record.owner == a.record.spec.name && !t.record.state.is_final()
                        })
                })
                .map(|a| {
                    (
                        a.record.spec.name.clone(),
                        ProjectId(a.record.scope.clone()),
                        a.record.updated_ms,
                    )
                })
                .collect()
        };
        let mut due = Vec::new();
        for (name, scope, active) in &idle {
            // A pace that cannot be read counts as never served: the reflect's claim writes it
            // again.
            let read = reflect::unread(&self.engine.store, scope).map(|unread| {
                let pace = reflect::pace(&self.engine.store, scope).unwrap_or_default();
                (unread, pace)
            });
            match read {
                Ok((unread, pace)) if reflect::due(&unread, &pace, now, *active) => {
                    due.push((name.as_str(), pace));
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::error!(%error, agent = name, "could not read what the person did");
                }
            }
        }
        let refs: Vec<(&str, &reflect::Pace)> = due.iter().map(|(n, p)| (*n, p)).collect();
        reflect::first_due(&refs).map(String::from)
    }

    /// One reflect on `agent`, on its own model or the one `ARK_LEARN_MODEL` names. No model
    /// that resolves: skipped, and its signals expire.
    async fn reflect_agent(&self, agent: &str, now: u64) -> Result<(), ark_runtime::AgentError> {
        use ark_runtime::reflect::{self, Target};
        let (of, scope, project) = {
            let st = self.state.lock().unwrap();
            // A turn that started since the agent was picked goes first.
            let Some(a) = st.agents.get(agent).filter(|a| a.record.running.is_empty()) else {
                return Ok(());
            };
            (
                a.record.spec.clone(),
                ProjectId(a.record.scope.clone()),
                ProjectId(a.record.project.clone()),
            )
        };
        reflect::claim(&self.engine.store, &scope, now)?;
        let spec = ark_runtime::learn::model_override().or_else(|| of.model.clone());
        let lane = format!("{}/learn", self.lane(agent));
        let models = match self.models_of(&lane, spec.as_deref(), Some(&of)).await {
            Ok(models) => models,
            Err(error) => {
                tracing::warn!(%error, agent, "no model to reflect with");
                return Ok(());
            }
        };
        let actions: Vec<String> = self
            .engine
            .registry
            .actions()
            .into_iter()
            .map(|d| d.name)
            .collect();
        let target = Target {
            agent,
            scope: &scope,
            project: &project,
        };
        let provider = models
            .router
            .provider(ark_runtime::router::Role::Reason)
            .clone();
        let outcome = reflect::run(
            &self.engine.store,
            &target,
            provider.as_ref(),
            &models.model,
            &actions,
            now,
        )
        .await;
        self.models.close(&lane).await;
        outcome.map(|_| ())
    }

    /// Start the schedules due at `now`. One tick at a time, and every change to a schedule
    /// waits for it, so a pause or a change made meanwhile is never undone. See
    /// [`crate::schedule`] for the rules.
    async fn tick_schedules(&self, now: u64) -> Vec<String> {
        self.close_unanswered(now);
        if let Err(error) = crate::agent_change::expire(&self.engine.store, now) {
            tracing::warn!(%error, "could not delete the agent change records past their time");
        }
        self.start_reflect(now);
        let fresh = self
            .engine
            .store
            .list_records(SCHEDULE, Some(self.project.id.as_str()))
            .and_then(|values| {
                values
                    .into_iter()
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(Into::into)
            });
        match fresh {
            Ok(records) => {
                self.state.lock().unwrap().schedules = records
                    .into_iter()
                    .filter(|record| !record.retired())
                    .map(|record| (record.id.clone(), record))
                    .collect();
            }
            Err(error) => {
                tracing::error!(%error, "could not read schedules before dispatch");
                return vec![];
            }
        }
        let due: Vec<ScheduleRecord> = {
            let st = self.state.lock().unwrap();
            st.schedules
                .values()
                .filter(|s| s.due(now))
                // Moving: not looked at, so nothing is counted against it.
                .filter(|s| {
                    st.agents
                        .get(&s.agent)
                        .is_none_or(|a| self.may_start(&a.record).is_ok())
                })
                .cloned()
                .collect()
        };
        let mut started = Vec::new();
        for mut s in due {
            let Some(slot) = s.next_ms() else { continue };
            let (last, open, made) = {
                let st = self.state.lock().unwrap();
                if !st.schedules.contains_key(&s.id) {
                    continue;
                }
                let last = s
                    .last_task
                    .as_ref()
                    .and_then(|t| st.tasks.get(t))
                    .map(|t| t.record.clone());
                let mine = st
                    .tasks
                    .values()
                    .filter(|t| t.record.schedule.as_deref() == Some(s.id.as_str()));
                let open = mine.clone().filter(|t| !t.record.state.is_final()).count();
                // A run for this time made before a crash, whose schedule was not saved.
                let made = mine
                    .clone()
                    .find(|t| t.record.slot == Some(slot))
                    .map(|t| t.record.id.clone());
                (last, open, made)
            };
            if made.is_none() && self.outdated_start(&s) {
                if let Err(error) = self.drop_schedule(&s.id) {
                    tracing::error!(schedule = %s.id, %error, "could not drop an item's old start");
                }
                continue;
            }
            // Failures in a row: each finished run counts once, when the next one is due.
            if let Some(l) =
                last.filter(|l| l.state.is_final() && Some(l.id.as_str()) != s.counted())
            {
                let count = Count::of(&l);
                if let Err(r) = s.apply(ScheduleEvent::RunEnded {
                    run: l.id.clone(),
                    count,
                    first: false,
                    partial: Partial::Unchanged,
                }) {
                    r.report(&s.id);
                }
            }
            if let Some(id) = made {
                s.runs += 1;
                s.last_ms = Some(slot);
                s.last_task = Some(id);
            } else if s.failures() >= MAX_FAILURES {
                if let Err(r) = self.pause_failing(&mut s) {
                    r.report(&s.id);
                }
                self.keep_schedule(s);
                continue;
            } else if now.saturating_sub(slot) > crate::schedule::LATE_MS
                && s.if_missed == IfMissed::Skip
            {
                s.missed += 1;
                if s.when.once {
                    self.note(
                        &s,
                        format!(
                            "Did not run: nothing was running at {}, and this schedule lets a missed run go.",
                            s.when.label(slot)
                        ),
                    );
                }
            } else if (open > 0 && !s.overlap) || open >= MAX_OPEN_RUNS {
                s.skipped += 1;
            } else {
                match self.start_run(&mut s, slot, now, true, None).await {
                    Ok(id) => {
                        started.push(id);
                        continue;
                    }
                    Err(error) => {
                        tracing::warn!(schedule = %s.id, %error, "a scheduled run could not start");
                        s.admission_slot_ms = Some(slot);
                        s.admission_error = Some(error.to_string());
                        s.admission_failures = s.admission_failures.saturating_add(1);
                        s.admission_retry_ms = Some(now.saturating_add(
                            crate::schedule::RETRY_DELAY_MS.saturating_mul(
                                1u64 << s.admission_failures.saturating_sub(1).min(6),
                            ),
                        ));
                        if s.admission_failures >= MAX_FAILURES {
                            if let Err(r) = self.pause_failing(&mut s) {
                                r.report(&s.id);
                            }
                        }
                        self.keep_schedule(s);
                        continue;
                    }
                }
            }
            if let Err(r) = s.advance(slot, now) {
                r.report(&s.id);
            }
            self.keep_schedule(s);
        }
        started
    }

    /// Change a task under the lock, then store it.
    fn update_task(&self, id: &str, f: impl FnOnce(&mut TaskRecord)) -> Option<TaskRecord> {
        let (rec, kept) = {
            let mut st = self.state.lock().unwrap();
            let t = st.tasks.get_mut(id)?;
            f(&mut t.record);
            (t.record.clone(), on_disk(t))
        };
        self.save_task(&kept);
        Some(rec)
    }

    /// Change a task's state by the event `pick` chooses from the task as it is, then its other
    /// fields by `f`, under one lock and one save. A refused event leaves the task as it was:
    /// `f` does not run and nothing is saved. The refusal is the caller's to handle.
    fn try_move(
        &self,
        id: &str,
        pick: impl FnOnce(&TaskRecord) -> TaskEvent,
        f: impl FnOnce(&mut TaskRecord),
    ) -> Result<TaskRecord, NotMoved> {
        let (rec, kept) = {
            let mut st = self.state.lock().unwrap();
            let t = st.tasks.get_mut(id).ok_or(NotMoved::Unknown)?;
            let event = pick(&t.record);
            t.record.apply(event).map_err(NotMoved::Refused)?;
            f(&mut t.record);
            (t.record.clone(), on_disk(t))
        };
        self.save_task(&kept);
        Ok(rec)
    }

    /// [`try_move`](Self::try_move) for a caller that has no one to tell about a refusal: it is
    /// logged, and the task stays as it was.
    fn move_task(
        &self,
        id: &str,
        event: TaskEvent,
        f: impl FnOnce(&mut TaskRecord),
    ) -> Option<TaskRecord> {
        self.move_task_with(id, |_| event, f)
    }

    fn move_task_with(
        &self,
        id: &str,
        pick: impl FnOnce(&TaskRecord) -> TaskEvent,
        f: impl FnOnce(&mut TaskRecord),
    ) -> Option<TaskRecord> {
        match self.try_move(id, pick, f) {
            Ok(rec) => Some(rec),
            Err(NotMoved::Unknown) => None,
            Err(NotMoved::Refused(refused)) => {
                refused.report(id);
                None
            }
        }
    }

    fn update_agent(&self, name: &str, f: impl FnOnce(&mut AgentRecord)) -> Option<AgentRecord> {
        let rec = {
            let mut st = self.state.lock().unwrap();
            let a = st.agents.get_mut(name)?;
            f(&mut a.record);
            a.record.updated_ms = now_ms();
            a.record.clone()
        };
        self.save_agent(&rec);
        Some(rec)
    }

    fn set_agent_state(&self, name: &str, state: AgentState) {
        let changed = {
            let mut st = self.state.lock().unwrap();
            match st.agents.get_mut(name) {
                Some(a) if a.record.state != state => {
                    a.record.state = state;
                    a.record.updated_ms = now_ms();
                    a.status.send_replace(state);
                    Some(a.record.clone())
                }
                _ => None,
            }
        };
        if let Some(r) = changed {
            self.save_agent(&r);
            self.emit(EventKind::AgentState {
                agent: name.to_string(),
                state,
            });
        }
    }

    /// Load the project's agents and tasks. Work a process that is gone left open is picked up
    /// again (ADR 0036): it is returned, for [`Inner::recover`] to run.
    fn load(&self) -> Result<Vec<String>, OrchError> {
        let store = &self.engine.store;
        let pid = std::process::id();
        let mut recover = Vec::new();
        let mut late = Vec::new();
        let mut retired_leases = Vec::new();
        let mut migrated = Vec::new();
        {
            let mut st = self.state.lock().unwrap();
            for v in store.list_records(AGENT, Some(self.project.id.as_str()))? {
                let Ok(mut r) = serde_json::from_value::<AgentRecord>(v) else {
                    continue;
                };
                // A record from before `running` names its one task in `current_task`.
                let mut candidates = std::mem::take(&mut r.running);
                candidates.extend(r.current_task.take());
                for id in candidates {
                    let live = store
                        .get_record(TASK, &id)?
                        .map(serde_json::from_value::<TaskRecord>)
                        .transpose()?
                        .is_some_and(|task| {
                            task.execution_owner.is_some()
                                && task
                                    .pid
                                    .is_some_and(|pid| process::writer_alive(pid, task.pid_start))
                        });
                    if live {
                        r.start_running(&id);
                    }
                }
                if r.running.is_empty()
                    && matches!(r.state, AgentState::Running | AgentState::Waiting)
                {
                    r.state = AgentState::Idle;
                }
                let (status, _) = watch::channel(r.state);
                st.agents.insert(
                    r.name.clone(),
                    AgentRt {
                        record: r,
                        status,
                        threads: HashSet::new(),
                        models: None,
                        worker: None,
                        default_version: 0,
                        step: None,
                    },
                );
            }
            for v in store.list_records(TASK, Some(self.project.id.as_str()))? {
                let Ok(mut r) = TaskRecord::listed(v) else {
                    continue;
                };
                if r.run.is_some() {
                    continue;
                }
                // A turn handed on from another computer before the turn carried its own mark
                // asks, and is marked before anything restarts it, whether it ended or not, so
                // no later turn takes it for the person's (ADR 0140).
                if r.handed.is_none() {
                    if let Some(key) = crate::others::old_handed_key(&r) {
                        // A store that cannot say counts the task as handed, the safe side, for
                        // this run only: it is not saved, so a person's turn is not demoted for good.
                        let (handed, keep) = match store
                            .get_record(crate::others::HANDED_TURN, &key)
                        {
                            Ok(found) => (found.is_some(), true),
                            Err(error) => {
                                tracing::warn!(task = %r.id, %error, "could not read the old hand-off mark; the task counts as handed for this run");
                                (true, false)
                            }
                        };
                        if handed {
                            r.handed = Some(ark_core::ExecutionMode::Manual);
                            r.person = false;
                            if keep {
                                self.save_task(&r);
                            }
                        }
                    }
                }
                let pending_result = r.submission.is_some()
                    && r.state != TaskState::Done
                    && store.get_record(results::RESULT, &r.id)?.is_some();
                let mut execution_lease = None;
                if r.submission.is_some()
                    && (!r.state.is_final() || pending_result)
                    && tokio::runtime::Handle::try_current().is_ok()
                {
                    let reserved = self.reserve_execution(&r.id)?;
                    r = reserved.0;
                    execution_lease = reserved.1;
                }
                let mut recovering = false;
                if r.state.is_final() {
                    if r.report_to.is_some() && !r.reported && reports(&r).is_some() {
                        late.push(r.id.clone());
                    }
                } else {
                    // Its result has not been anywhere yet.
                    r.reported = false;
                    // Work on another computer is still going there.
                    let alive = if r.elsewhere.is_some() {
                        true
                    } else if r.submission.is_some() {
                        execution_lease.is_none()
                    } else {
                        r.pid
                            .is_some_and(|p| p != pid && process::writer_alive(p, r.pid_start))
                    };
                    if !alive {
                        if execution_lease.is_none() {
                            r.pid = None;
                            r.pid_start = None;
                        }
                        close_open_calls(&mut r);
                        carry_decisions(&mut r);
                        let asking = r.asking();
                        // It had started a run: the next one continues it, told of a change
                        // the process stopped in.
                        recovering = r.attempts > 0 && r.state != TaskState::Pending;
                        if let Err(refused) = r.apply(TaskEvent::Restart { asking }) {
                            refused.report(&r.id);
                        }
                        wake_after_restart(&mut r, asking);
                        recover.push(r.id.clone());
                    }
                }
                if r.state.is_final() {
                    retired_leases.extend(execution_lease.take());
                }
                st.tasks.insert(
                    r.id.clone(),
                    TaskRt {
                        execution_lease,
                        recovering,
                        ..TaskRt::new(r)
                    },
                );
            }
            for v in store.list_records(MESSAGE, Some(self.project.id.as_str()))? {
                if let Ok(m) = serde_json::from_value(v) {
                    st.messages.push(m);
                }
            }
            for v in store.list_records(SCHEDULE, Some(self.project.id.as_str()))? {
                // Also an ended one-time schedule whose run is open: it goes when the run ends.
                // One whose run ended in a process that stopped before it said so goes now.
                if let Ok(s) = serde_json::from_value::<ScheduleRecord>(v) {
                    let open = s
                        .last_task
                        .as_ref()
                        .and_then(|t| st.tasks.get(t))
                        .is_some_and(|t| !t.record.state.is_final());
                    if s.retired() {
                        continue;
                    }
                    if s.kept() || open {
                        st.schedules.insert(s.id.clone(), s);
                    } else {
                        let _ = store.delete_record(SCHEDULE, &s.id);
                    }
                }
            }
            // Records from before the kind was stored: a schedule that made its agent says so.
            let own: Vec<String> = st
                .schedules
                .values()
                .filter(|s| s.own_agent)
                .map(|s| s.agent.clone())
                .collect();
            for name in own {
                if let Some(a) = st.agents.get_mut(&name) {
                    if a.record.is_colleague() {
                        a.record.kind = AgentKind::ForSchedule;
                        migrated.push(a.record.clone());
                    }
                }
            }
            for v in store.list_records(BOARD, Some(self.project.id.as_str()))? {
                if let Ok(b) = serde_json::from_value::<Board>(v) {
                    st.boards.insert(b.id.clone(), b);
                }
            }
            for v in store.list_records(WORK, Some(self.project.id.as_str()))? {
                if let Ok(w) = serde_json::from_value::<WorkItem>(v) {
                    st.work.insert(w.id.clone(), w);
                }
            }
            let (boards, items) =
                store.transact_records::<_, OrchError>(self.project.id.as_str(), |tx| {
                    let mut data = work::WorkData::load(tx)?;
                    data.repair_boards(tx, self.project.id.as_str())?;
                    Ok((data.boards, data.items))
                })?;
            st.boards = boards;
            st.work = items;
        }
        for r in &migrated {
            self.save_agent(r);
        }
        for id in &recover {
            let st = self.state.lock().unwrap();
            if let Some(t) = st.tasks.get(id) {
                self.save_task(&t.record);
            }
        }
        for id in late {
            self.report_late(&id);
        }
        for value in store.list_records(admission::SUBMISSION, Some(self.project.id.as_str()))? {
            let submission: admission::Submission = serde_json::from_value(value)?;
            if submission.receipt.turn.is_some() {
                let orchestrator = Orchestrator { inner: self.arc() };
                orchestrator.settle_general_work(&submission.receipt.id)?;
            }
        }
        drop(retired_leases);
        Ok(recover)
    }

    // ---- agents ------------------------------------------------------------------

    async fn spawn(&self, spec: AgentSpec) -> Result<AgentRecord, OrchError> {
        let _guard = self.conversations.lock().await;
        self.spawn_record(spec, None, None, None, None, AgentKind::Colleague)
            .await
    }

    /// The agent a schedule makes to run itself: marked so in the same write that makes it.
    pub(crate) async fn spawn_for_schedule(
        &self,
        spec: AgentSpec,
    ) -> Result<AgentRecord, OrchError> {
        let _guard = self.conversations.lock().await;
        self.spawn_record(spec, None, None, None, None, AgentKind::ForSchedule)
            .await
    }

    async fn spawn_record(
        &self,
        spec: AgentSpec,
        creation: Option<(&str, &str)>,
        creation_request: Option<&str>,
        model_request: Option<&str>,
        chat_creation: Option<&serde_json::Value>,
        kind: AgentKind,
    ) -> Result<AgentRecord, OrchError> {
        self.spawn_record_of(
            spec,
            creation.map(|(task, root)| Creation {
                task,
                root,
                checked_here: true,
            }),
            creation_request,
            model_request,
            chat_creation,
            (kind, None),
        )
        .await
    }

    /// What making an agent of `spec` needs here, apart from its model.
    fn admits(&self, spec: &AgentSpec) -> Result<(), OrchError> {
        self.require_agent_control(&spec.name)?;
        if spec.title.chars().count() > 120
            || spec.description.chars().count() > 500
            || spec.look.chars().count() > 64
        {
            return Err(OrchError::NotAllowed("display metadata is too long".into()));
        }
        if spec.standing.chars().count() > crate::spec::STANDING_MAX_CHARS {
            return Err(OrchError::NotAllowed(
                "the standing role is too long".into(),
            ));
        }
        if !valid_name(&spec.name) {
            return Err(OrchError::NotAllowed(format!(
                "`{}` is not a valid agent name (letters, digits, - _ .)",
                spec.name
            )));
        }
        if let Some(name) = &spec.profile_name {
            if !self.profiles.iter().any(|p| &p.name == name) {
                let offered: Vec<&str> = self.profiles.iter().map(|p| p.name.as_str()).collect();
                return Err(OrchError::NotAllowed(format!(
                    "no profile `{name}` (offered: {})",
                    if offered.is_empty() {
                        "none".to_string()
                    } else {
                        offered.join(", ")
                    }
                )));
            }
        }
        Ok(())
    }

    /// The person's rules for "ARK chooses": theirs, not one project's.
    pub(crate) fn preferences(&self) -> Result<ark_model::pick::Preferences, OrchError> {
        let kept = self.engine.store.get_record(PREFERENCES, PERSON_RULES)?;
        Ok(match kept {
            Some(kept) => serde_json::from_value(kept["now"].clone())?,
            None => Default::default(),
        })
    }

    /// Change the rules `change` names and keep the ones before; `undo` puts those back.
    pub(crate) fn prefer(
        &self,
        change: &serde_json::Value,
    ) -> Result<ark_model::pick::Preferences, OrchError> {
        let store = &self.engine.store;
        let kept = store.get_record(PREFERENCES, PERSON_RULES)?;
        let now = serde_json::to_value(self.preferences()?)?;
        let next = if change["undo"] == true {
            kept.map(|k| k["before"].clone())
                .ok_or_else(|| OrchError::NotAllowed("no rule to undo".into()))?
        } else {
            let mut next = now.clone();
            for (rule, value) in change.as_object().into_iter().flatten() {
                next[rule] = value.clone();
            }
            next
        };
        let rules: ark_model::pick::Preferences = serde_json::from_value(next.clone())?;
        let record = serde_json::json!({ "now": next, "before": now });
        store.put_record(PREFERENCES, PERSON_RULES, "", &record)?;
        Ok(rules)
    }

    /// The models for `model`; when ARK chooses, `agent` says what for and within what.
    /// A model fixed by hand or the default one goes on with what ARK chooses at a limit.
    pub(crate) async fn models_of(
        &self,
        lane: &str,
        model: Option<&str>,
        agent: Option<&AgentSpec>,
    ) -> Result<AgentModels, OrchError> {
        let rules = || {
            let wanted = agent.map(|a| ark_model::pick::Wanted {
                work: a.work,
                never: a.never.clone(),
                only: a.only.clone(),
                ..Default::default()
            });
            Ok(wanted.unwrap_or_default().under(&self.preferences()?))
        };
        if model == Some(ark_model::pick::AUTO) {
            return self.models.choose(lane, &rules()?).await;
        }
        self.models.resolve_with_fallback(lane, model, &rules).await
    }

    /// The spec of the model that work for `model` will run on, found without calling it.
    pub(crate) async fn admitted_model(
        &self,
        lane: &str,
        model: Option<&str>,
        agent: Option<&AgentSpec>,
    ) -> Result<String, OrchError> {
        let models = self.models_of(lane, model, agent).await?;
        let admitted = self.models.selection_spec(&models);
        self.models.close(lane).await;
        Ok(admitted)
    }

    /// All that making an agent of `spec` needs here.
    async fn prepared(
        &self,
        spec: &AgentSpec,
    ) -> Result<
        (
            Option<Arc<dyn ark_runtime::worker::Worker>>,
            Arc<AgentModels>,
        ),
        OrchError,
    > {
        self.admits(spec)?;
        let worker = self.worker_for(spec.model.as_deref())?;
        let models = match &worker {
            Some(w) => Arc::new(elsewhere::models(
                w.as_ref(),
                spec.model.as_deref(),
                &*self.models,
            )),
            None => Arc::new(
                self.models_of(&self.lane(&spec.name), spec.model.as_deref(), Some(spec))
                    .await?,
            ),
        };
        Ok((worker, models))
    }

    /// `creation.checked_here` is whether the creating turn runs in this orchestrator and is
    /// checked again here; an agent another project's turn makes is checked where that turn runs.
    async fn spawn_record_of(
        &self,
        spec: AgentSpec,
        creation: Option<Creation<'_>>,
        creation_request: Option<&str>,
        model_request: Option<&str>,
        chat_creation: Option<&serde_json::Value>,
        // Its kind, and what a move brought with it.
        (kind, taking): (AgentKind, Option<moving::Taking>),
    ) -> Result<AgentRecord, OrchError> {
        let default_version = self.models.default_version();
        let (worker, models) = match self.prepared(&spec).await {
            Ok((worker, models)) => (worker, Some(models)),
            // What a move brings arrives with its model, ready or not: asked for when used.
            Err(_) if taking.is_some() && self.admits(&spec).is_ok() => (None, None),
            Err(error) => return Err(error),
        };
        let model = models.as_ref().map(|m| m.model.clone());
        let model = model.or_else(|| spec.model.clone()).unwrap_or_default();
        let account = models.as_ref().map(|m| m.account.clone());
        let account = account.unwrap_or_else(|| crate::models::account_of(&model));
        if let Some(s) = models.as_ref().and_then(|m| m.session.as_ref()) {
            let weak = self.me.clone();
            let agent = spec.name.clone();
            s.set_listener(Arc::new(move |e| {
                if let Some(inner) = weak.upgrade() {
                    inner.emit(EventKind::Session {
                        agent: agent.clone(),
                        event: e.clone(),
                    });
                }
            }));
        }
        let existing = self
            .state
            .lock()
            .unwrap()
            .agents
            .get(&spec.name)
            .map(|a| a.record.clone());
        // What a move brings replaces the agent here, which is sealed or ended.
        if taking.is_none() {
            match &existing {
                Some(r) if r.state != AgentState::Terminated => self.may_start(r)?,
                _ => self.not_placed(&spec.name)?,
            }
        }
        let remade = taking.is_none()
            && existing
                .as_ref()
                .is_some_and(|r| r.state == AgentState::Terminated);
        let mut record = match existing {
            Some(mut r) => {
                if remade {
                    r.moves.clear();
                }
                let standing = std::mem::take(&mut r.spec.standing);
                let groups = std::mem::take(&mut r.spec.groups);
                r.spec = spec.clone();
                if r.spec.standing.is_empty() && taking.is_none() {
                    r.spec.standing = standing;
                }
                if r.spec.groups.is_empty() && taking.is_none() {
                    r.spec.groups = groups;
                }
                r.model = model.clone();
                r.account = account;
                if r.state == AgentState::Terminated {
                    r.state = AgentState::Idle;
                }
                r.updated_ms = now_ms();
                r
            }
            None => {
                // No folder of its own: it works in the project's (see `workspace_dir`).
                let scope =
                    Project::new(&spec.name, &spec.role).with_parent(self.project.id.clone());
                self.engine.store.put_project(&scope)?;
                AgentRecord {
                    creation_request: creation_request.map(str::to_string),
                    name: spec.name.clone(),
                    project: self.project.id.to_string(),
                    scope: scope.id.to_string(),
                    creation_task: creation.as_ref().map(|c| c.task.to_string()),
                    creation_root: creation.as_ref().map(|c| c.root.to_string()),
                    spec: spec.clone(),
                    kind,
                    state: AgentState::Idle,
                    current_task: None,
                    running: Vec::new(),
                    session: None,
                    model: model.clone(),
                    account,
                    usage: Usage::default(),
                    tasks_done: 0,
                    tasks_failed: 0,
                    last_context: None,
                    inbox: Vec::new(),
                    created_ms: now_ms(),
                    updated_ms: now_ms(),
                    unattended_day: String::new(),
                    unattended_tokens: 0,
                    moves: Vec::new(),
                }
            }
        };
        let publication = (|| -> Result<(), OrchError> {
            let mut st = self.state.lock().unwrap();
            if model_request.is_some() && !may_change_model(&st, &spec.name) {
                return Err(OrchError::NotAllowed("the agent is busy".into()));
            }
            if let Some(Creation { task, .. }) = creation.as_ref().filter(|c| c.checked_here) {
                let active = st.tasks.get(*task).is_some_and(|t| {
                    !t.record.state.is_final()
                        && !t.cancel.is_cancelled()
                        && t.stop.is_none()
                        && st.agents.get(&t.record.owner).is_some_and(|agent| {
                            !matches!(
                                agent.record.state,
                                AgentState::Terminated | AgentState::Suspended
                            )
                        })
                });
                if !active {
                    return Err(OrchError::NotAllowed(
                        "the creating turn is no longer active".into(),
                    ));
                }
            }
            let id = format!("{}/{}", self.project.id, record.name);
            if let Some(taking) = &taking {
                drop(st);
                let schedules = self.save_taken(&mut record, taking)?;
                st = self.state.lock().unwrap();
                st.schedules
                    .extend(schedules.into_iter().map(|s| (s.id.clone(), s)));
            }
            let saved_record = serde_json::to_value(&record)?;
            // Made again under the name of one that moved away: it lives here again.
            if remade {
                self.forget_sign_ins(&spec.name);
                self.engine
                    .store
                    .delete_record("agent_away", &record.scope)?;
            }
            if let Some(request) = model_request {
                let effect = serde_json::json!({ "agent": spec.name, "project": self.project.id, "model": spec.model });
                self.engine.store.put_records(&[
                    (AGENT, &id, self.project.id.as_str(), &saved_record),
                    (
                        "orch_model_change",
                        request,
                        self.project.id.as_str(),
                        &effect,
                    ),
                ])?;
            } else if let Some(effect) = chat_creation {
                let request = creation_request
                    .ok_or_else(|| OrchError::NotAllowed("missing creation request".into()))?;
                self.engine.store.put_records(&[
                    (AGENT, &id, self.project.id.as_str(), &saved_record),
                    (
                        "orch_chat_creation",
                        request,
                        self.project.id.as_str(),
                        effect,
                    ),
                ])?;
            } else if taking.is_none() {
                self.engine.store.put_record(
                    AGENT,
                    &id,
                    self.project.id.as_str(),
                    &saved_record,
                )?;
            }
            match st.agents.get_mut(&spec.name) {
                Some(a) => {
                    a.record = record.clone();
                    a.models = models.clone();
                    a.worker = worker.clone();
                    a.default_version = default_version;
                    a.status.send_replace(record.state);
                }
                None => {
                    let (status, _) = watch::channel(record.state);
                    st.agents.insert(
                        spec.name.clone(),
                        AgentRt {
                            record: record.clone(),
                            status,
                            threads: HashSet::new(),
                            models: models.clone(),
                            worker: worker.clone(),
                            default_version,
                            step: None,
                        },
                    );
                }
            }
            Ok(())
        })();
        if let Err(error) = publication {
            if creation.is_some() {
                self.models.close(&self.lane(&spec.name)).await;
            }
            return Err(error);
        }

        self.settings.send_replace(());
        self.emit(EventKind::AgentSpawned {
            agent: spec.name.clone(),
            parent: spec.parent.clone(),
            model,
        });
        Ok(record)
    }

    async fn models_for(&self, agent: &str) -> Result<Arc<AgentModels>, OrchError> {
        let (have, spec, version) = {
            let st = self.state.lock().unwrap();
            let a = st
                .agents
                .get(agent)
                .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
            (a.models.clone(), a.record.spec.clone(), a.default_version)
        };
        match have {
            // An agent without a model of its own follows the default: when it changed (the
            // person chose another model), the agent moves before its next task, and a vendor
            // session on the old model is released.
            Some(m)
                if !self.models.is_current(&m)
                    || (spec
                        .model
                        .as_deref()
                        .is_none_or(|m| m == ark_model::pick::AUTO)
                        && version != self.models.default_version()) =>
            {
                if m.session.is_some() {
                    self.models.close(&self.lane(agent)).await;
                }
            }
            Some(m) => return Ok(m),
            None => {}
        }
        // Loaded from the store, or moving to the new default: resolve, and wire the session
        // events, as spawn does.
        self.spawn(spec).await?;
        let st = self.state.lock().unwrap();
        st.agents
            .get(agent)
            .and_then(|a| a.models.clone())
            .ok_or_else(|| OrchError::UnknownAgent(agent.into()))
    }

    fn suspend(&self, agent: &str) -> Result<(), OrchError> {
        let current = {
            let st = self.state.lock().unwrap();
            let a = st
                .agents
                .get(agent)
                .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
            if a.record.state == AgentState::Terminated {
                return Err(OrchError::Terminated(agent.into()));
            }
            a.record.running.clone()
        };
        self.set_agent_state(agent, AgentState::Suspended);
        for t in current {
            self.stop(&t, Stop::Suspend);
        }
        Ok(())
    }

    fn resume(&self, agent: &str) -> Result<(), OrchError> {
        let state = {
            let st = self.state.lock().unwrap();
            st.agents
                .get(agent)
                .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?
                .record
                .state
        };
        if state == AgentState::Suspended {
            self.settle_agent_state(agent, true);
        }
        Ok(())
    }

    async fn terminate(&self, agent: &str) -> Result<(), OrchError> {
        let open: Vec<String> = {
            // A move looks and holds under the same lock.
            let _one = self.ticks.lock().unwrap();
            // Ending one that already ended changes nothing, wherever it went.
            if self
                .state
                .lock()
                .unwrap()
                .agents
                .get(agent)
                .is_some_and(|a| a.record.state != AgentState::Terminated)
            {
                self.named_may_start(agent)?;
            }
            let open = {
                let st = self.state.lock().unwrap();
                if !st.agents.contains_key(agent) {
                    return Err(OrchError::UnknownAgent(agent.into()));
                }
                st.tasks
                    .values()
                    .filter(|t| t.record.owner == agent && !t.record.state.is_final())
                    .map(|t| t.record.id.clone())
                    .collect()
            };
            self.set_agent_state(agent, AgentState::Terminated);
            open
        };
        self.forget_sign_ins(agent);
        for t in open {
            self.cancel_tree(&t, Stop::Cancel);
        }
        self.models.close(&self.lane(agent)).await;
        self.close_all_thread_models(agent).await;
        Ok(())
    }

    /// Take back what the person let `agent` sign in with: a later agent of its name asks.
    fn forget_sign_ins(&self, agent: &str) {
        let store = &self.engine.store;
        let project = self.project.id.as_str();
        let who = ark_runtime::per_agent::Caller::Agent(agent.into()).grant_who();
        let Some(who) = who else { return };
        for grant in ark_runtime::lasting_grants(store, project) {
            let theirs = grant
                .class
                .strip_prefix(ark_runtime::per_agent::SIGN_IN_GRANT)
                .is_some_and(|c| c.ends_with(&format!("@{who}")));
            if theirs {
                ark_runtime::remove_lasting_grant(store, project, &grant.class);
            }
        }
    }

    // ---- tasks -------------------------------------------------------------------

    fn scope_of(&self, agent: &str) -> Option<ProjectId> {
        let st = self.state.lock().unwrap();
        st.agents
            .get(agent)
            .map(|a| ProjectId(a.record.scope.clone()))
    }

    /// Give `to` the artifact rows (the bytes are shared) of `ids`, resolved in `from`.
    fn share_artifacts(
        &self,
        from: &ProjectId,
        to: &ProjectId,
        ids: &[String],
    ) -> Result<Vec<ArtifactRef>, OrchError> {
        let mut out = Vec::new();
        for id in ids {
            let a = self
                .engine
                .store
                .resolve_artifact(from, id)?
                .ok_or_else(|| OrchError::NotAllowed(format!("no artifact `{id}` to pass on")))?;
            self.engine.store.put_artifact(to, &a)?;
            out.push(ArtifactRef {
                id: a.id.to_string(),
                name: a.name.clone(),
                kind: a.kind.as_tag(),
            });
        }
        Ok(out)
    }

    pub(crate) fn create_task(
        &self,
        owner: &str,
        spec: TaskSpec,
        origin: Origin,
        parent: Option<&str>,
    ) -> Result<String, OrchError> {
        self.create_run(owner, spec, origin, parent, None)
    }

    /// Whether `spec` says what to do, and waits only for tasks that exist.
    fn complete(st: &State, spec: &TaskSpec) -> Result<(), OrchError> {
        if spec.objective.trim().is_empty() {
            return Err(OrchError::NotAllowed("a task needs an objective".into()));
        }
        match spec.after.iter().find(|d| !st.tasks.contains_key(*d)) {
            Some(unknown) => Err(OrchError::UnknownTask(unknown.clone())),
            None => Ok(()),
        }
    }

    fn create_run(
        &self,
        owner: &str,
        spec: TaskSpec,
        origin: Origin,
        parent: Option<&str>,
        handoff_key: Option<&str>,
    ) -> Result<String, OrchError> {
        let (agent_budget, agent) = {
            let st = self.state.lock().unwrap();
            let a = st
                .agents
                .get(owner)
                .ok_or_else(|| OrchError::UnknownAgent(owner.into()))?;
            Self::complete(&st, &spec)?;
            (a.record.spec.budget.clone(), a.record.clone())
        };
        if agent.state == AgentState::Terminated {
            return Err(OrchError::Terminated(owner.into()));
        }
        self.may_start(&agent)?;
        if let Some(thread) = &spec.thread {
            self.check_thread(&agent, thread)?;
        }
        // Held until the task is saved, so two tasks sent at once do not take the same free chat.
        let _choosing = self.choosing.lock().unwrap();
        let spec = self.on_the_stopped_ticket(&agent, spec, &origin);
        let mut spec = self.mark_outside(&agent, spec, &origin)?;
        // A colleague's work does not wait behind the agent's first chat: it takes a free one.
        // Work that waits for other work, and an agent with one conversation, stay as they are.
        if let Origin::Agent { agent: from, .. } = &origin {
            if *from != agent.name
                && spec.thread.is_none()
                && spec.after.is_empty()
                && spec.outside.is_empty()
                && !agent.on_program()
            {
                spec.thread = self.beside_first_chat(&agent)?;
            }
        }
        let dest = self
            .scope_of(owner)
            .ok_or_else(|| OrchError::UnknownAgent(owner.into()))?;
        let images = self.admit_images(&spec, &origin, || {
            let whose = self.whose(owner, spec.thread.as_deref())?;
            Ok(self.engine.chat_dir(&whose)?)
        })?;
        let expect = self.admit_expect(&spec, &dest)?;
        let id = format!("t-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let source = match &origin {
            Origin::Agent { agent, .. } => self.scope_of(agent).unwrap_or(self.project.id.clone()),
            Origin::External => self.project.id.clone(),
        };
        let inputs = self.share_artifacts(&source, &dest, &spec.artifacts)?;
        let book = RuleBook::new(&self.engine.store);
        for b in &spec.rules {
            book.bind(&RuleBinding {
                ruleset: b.ruleset.clone(),
                version: b.version,
                scope: RuleScope::Task(id.clone()),
            })?;
        }
        let mut record = TaskRecord::queued(
            id.clone(),
            self.project.id.to_string(),
            owner.to_string(),
            &spec,
            origin.clone(),
            spec.budget.clone().unwrap_or_default().or(&agent_budget),
            inputs,
        );
        record.handoff_key = handoff_key.map(str::to_string);
        record.parent = parent.map(str::to_string);
        record.images = images;
        record.expect = expect;
        {
            let mut st = self.state.lock().unwrap();
            // Under the lock a move holds with: nothing is admitted for a held agent.
            if let Some(a) = st.agents.get(owner) {
                self.may_start(&a.record)?;
            }
            let card = card_goal(&st, &spec, &origin, owner);
            if let (Some(_), Origin::Agent { agent, task }) = (handoff_key, &origin) {
                let active = st.tasks.get(task).is_some_and(|t| {
                    t.record.owner == *agent
                        && !t.record.state.is_final()
                        && !t.cancel.is_cancelled()
                        && t.stop.is_none()
                });
                if !active || !Self::reach_allowed_in(&st, agent, task, owner) {
                    return Err(OrchError::NotAllowed(
                        "the sending turn stopped or its contact changed".into(),
                    ));
                }
            }
            // Under the lock a stop takes: a task that stops leaves no part of it behind.
            let ended = |t: &TaskRt| t.record.state.is_final() || t.stop.is_some();
            if parent.and_then(|p| st.tasks.get(p)).is_some_and(ended) {
                return Err(OrchError::NotAllowed(
                    "the task that hands this over has stopped".into(),
                ));
            }
            let mut made_board = None;
            let linked = self.engine.store.transact_records::<_, OrchError>(
                self.project.id.as_str(),
                |tx| {
                    let linked = if let Some(item) = &spec.item {
                        let mut data = work::WorkData::load(tx)?;
                        let w = data.items.get_mut(item).ok_or_else(|| {
                            OrchError::NotAllowed(format!("no board item `{item}`"))
                        })?;
                        work::claimable(&data.tasks, &data.damaged, w, owner)?;
                        w.tasks.push(id.clone());
                        w.owner = Some(owner.to_string());
                        w.apply(WorkEvent::Start, false, 0)?;
                        w.blocked = None;
                        w.started(owner, &spec.objective);
                        tx.put_record(WORK, &w.id, &serde_json::to_value(&w)?)?;
                        Some(w.clone())
                    } else if let Some((goal, by)) = &card {
                        let mut data = work::WorkData::load(tx)?;
                        let (board, made, w) = data.card(
                            tx,
                            self.project.id.as_str(),
                            (goal, by),
                            owner,
                            &record,
                            card_words(&spec),
                        )?;
                        record.item = Some(w.id.clone());
                        made_board = made.then_some((board, by.clone()));
                        Some(w)
                    } else {
                        None
                    };
                    tx.insert_record(TASK, &record.id, &serde_json::to_value(&record)?)?;
                    Ok(linked)
                },
            )?;
            if let Some(w) = &linked {
                st.work.insert(w.id.clone(), w.clone());
            }
            if let Some((board, by)) = made_board {
                self.emit(EventKind::Board { board, by });
            }
            st.tasks.insert(id.clone(), TaskRt::new(record.clone()));
            if let Some(parent) = parent.and_then(|p| st.tasks.get_mut(p)) {
                parent.record.children.push(id.clone());
                self.save_task(&parent.record);
            }
            if let Some(w) = linked {
                self.emit(EventKind::Work {
                    item: w,
                    by: owner.to_string(),
                });
            }
            self.emit(EventKind::TaskCreated {
                task: id.clone(),
                owner: owner.to_string(),
                origin,
                parent: parent.map(str::to_string),
                objective: clip(&spec.objective, 300),
                after: spec.after,
            });
        }
        Ok(id)
    }

    /// Whether the owner started `id` here ([`TaskRecord::started_by_owner`]).
    fn owners_work(&self, id: &str) -> bool {
        let st = self.state.lock().unwrap();
        let task = st.tasks.get(id);
        task.is_some_and(|t| threads::owners_work(&st, &t.record))
    }

    fn start(&self, id: &str) -> Result<(), OrchError> {
        let _admitted = crate::admission().enter().ok_or(OrchError::Restarting)?;
        let lease = {
            let mut state = self.state.lock().unwrap();
            let task = state
                .tasks
                .get_mut(id)
                .ok_or_else(|| OrchError::UnknownTask(id.into()))?;
            if task.record.submission.is_some() {
                match task.execution_lease.take() {
                    Some(lease) => Some(lease),
                    None => {
                        let (record, lease) = self.reserve_execution(id)?;
                        if lease.is_none() {
                            return Ok(());
                        }
                        task.record = record;
                        task.recovering |= task.record.attempts > 0;
                        lease
                    }
                }
            } else {
                None
            }
        };
        let me = self.arc();
        let id = id.to_string();
        tokio::spawn(async move {
            let _lease = lease;
            let f = match me.restore_work_result(&id) {
                Ok(Some(result)) => result,
                Ok(None) => {
                    let own = me.owners_work(&id);
                    ark_runtime::per_agent::started_by_owner(own, me.drive(&id)).await
                }
                Err(error) => Final::failed(format!("could not read the retained result: {error}")),
            };
            let ended = f.end.is_some();
            if ended {
                // What is left of its words is its answer.
                if f.result.is_some() {
                    if let Some(t) = me.state.lock().unwrap().tasks.get_mut(&id) {
                        t.writing.clear();
                    }
                }
                me.end_work(&id).await;
            }
            let task = me
                .state
                .lock()
                .unwrap()
                .tasks
                .get(&id)
                .map(|task| task.record.clone());
            if let Some(task) = task {
                match me.task_submission(&task) {
                    Ok(Some(submission)) => {
                        me.models
                            .close(&me.submission_lane(&submission, &task.owner))
                            .await
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::error!(task=%id, %error, "could not find the model lane to close")
                    }
                }
            }
            me.finish(&id, f).await;
            if ended {
                me.leave_folder(&id).await;
            }
            if let Err(error) = me.cleanup_work_result(&id) {
                tracing::error!(task = %id, %error, "could not settle the retained work result");
            }
        });
        Ok(())
    }

    pub(crate) async fn wait_final(&self, id: &str) -> TaskRecord {
        let rx = {
            let st = self.state.lock().unwrap();
            st.tasks.get(id).map(|t| t.done.subscribe())
        };
        if let Some(mut rx) = rx {
            let _ = rx.wait_for(|d| *d).await;
        }
        let st = self.state.lock().unwrap();
        st.tasks
            .get(id)
            .map(|t| t.record.clone())
            .expect("a waited task stays known")
    }

    fn stop(&self, id: &str, stop: Stop) {
        let mut st = self.state.lock().unwrap();
        let Some(t) = st.tasks.get_mut(id) else {
            return;
        };
        if t.record.state.is_final() {
            return;
        }
        match (&t.stop, &stop) {
            (Some(Stop::Cancel), _) => {}
            (None, _) | (_, Stop::Cancel) => t.stop = Some(stop),
            _ => {}
        }
        t.cancel.cancel();
    }

    /// Stop a task and every open task below it.
    fn cancel_tree(&self, id: &str, stop: Stop) {
        let mut todo = vec![id.to_string()];
        while let Some(t) = todo.pop() {
            // Stopped first: from then on it gets no more children.
            self.stop(&t, stop.clone());
            let st = self.state.lock().unwrap();
            if let Some(stopped) = st.tasks.get(&t) {
                todo.extend(stopped.record.children.iter().cloned());
            }
        }
    }

    fn retry(&self, id: &str) -> Result<(), OrchError> {
        self.retry_record(id)?;
        self.start(id)?;
        Ok(())
    }

    fn stop_reason(&self, id: &str) -> Option<Stop> {
        let st = self.state.lock().unwrap();
        st.tasks.get(id).and_then(|t| t.stop.clone())
    }

    fn cancel_token(&self, id: &str) -> CancelToken {
        let st = self.state.lock().unwrap();
        st.tasks
            .get(id)
            .map(|t| t.cancel.clone())
            .unwrap_or_default()
    }

    fn queued(&self, id: &str, event: TaskEvent, reason: String) {
        let changed = {
            let st = self.state.lock().unwrap();
            st.tasks.get(id).is_some_and(|t| {
                t.record.waiting_on.as_deref() != Some(&reason)
                    || transition(t.record.state, event) != Ok(t.record.state)
            })
        };
        if !changed {
            return;
        }
        match self.try_move(id, |_| event, |t| t.waiting_on = Some(reason.clone())) {
            Ok(_) => self.emit(EventKind::TaskQueued {
                task: id.to_string(),
                reason,
            }),
            Err(NotMoved::Unknown) => {}
            Err(NotMoved::Refused(refused)) => refused.report(id),
        }
    }

    /// Wait for the tasks `id` runs after; how it ends when one of them did not finish.
    async fn wait_for_after(self: &Arc<Self>, id: &str, after: &[String]) -> Option<Final> {
        self.queued(id, TaskEvent::Block, format!("tasks {}", after.join(", ")));
        for d in after {
            let cancel = self.cancel_token(id);
            let rec = tokio::select! {
                r = self.wait_record(d) => match r {
                    Ok(record) => record,
                    Err(error) => return Some(Final::failed(error.to_string())),
                },
                _ = cancel.cancelled() => return Some(self.stopped_before_start(id)),
            };
            if rec.state == TaskState::Failed && rec.stopped_early().is_some() {
                return Some(Final::failed(format!("{WAITED_FOR_STOPPED}{d}")));
            }
            if rec.state != TaskState::Done {
                return Some(Final::failed(format!(
                    "task {d}, which this task runs after, is {}",
                    rec.state.as_str()
                )));
            }
        }
        None
    }

    /// Run a task to its end: dependencies, queueing, attempts, suspends.
    async fn drive(self: &Arc<Self>, id: &str) -> Final {
        let (owner, after) = {
            let st = self.state.lock().unwrap();
            let t = &st.tasks[id].record;
            (t.owner.clone(), t.after.clone())
        };
        // Read before anything says what it waits for now.
        let came_back = self.came_back(id);
        if !after.is_empty() {
            if let Some(end) = self.wait_for_after(id, &after).await {
                return end;
            }
        }
        // One that has not started takes a free chat rather than wait for a busy one.
        if !after.is_empty() || came_back {
            if let Err(error) = self.chat_when_ready(id) {
                return Final::failed(error.to_string());
            }
        }
        let mut resumed = self.take_recovering(id);
        if !self.wait_for_answer(id).await {
            return self.stopped_before_start(id);
        }
        // A wait to try again that a restart cut short goes on to its time.
        if !self.wait_to_retry(id).await {
            return self.stopped_before_start(id);
        }
        loop {
            if let Some(Stop::Cancel) = self.stop_reason(id) {
                return Final::cancelled("cancelled");
            }
            // The agent must take work.
            let mut status = self.state.lock().unwrap().agents[&owner].status.subscribe();
            let state = *status.borrow();
            match state {
                AgentState::Terminated => return Final::cancelled("the agent was terminated"),
                AgentState::Suspended => {
                    self.queued(
                        id,
                        TaskEvent::Suspend,
                        format!("agent {owner} is suspended"),
                    );
                    // Wake on resume, or on a cancel. A task the suspend stopped mid-run holds
                    // a token that is already cancelled: it waits for the resume (and checks
                    // now and then for a cancel).
                    let cancel = self.cancel_token(id);
                    let fresh = !cancel.is_cancelled();
                    tokio::select! {
                        _ = status.wait_for(|s| *s != AgentState::Suspended) => {}
                        _ = cancel.cancelled(), if fresh => {}
                        _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                    }
                    continue;
                }
                _ => {
                    // Resumed after a suspend: run again with a fresh token.
                    if self.clear_suspend(id) {
                        resumed = true;
                    }
                }
            }
            // One task at a time per conversation of an agent, the oldest first: after a
            // restart each comes back on its own, in no order.
            if !self.engine.is_stopping() && self.older_coming_back(id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
            let lock = match self.agent_execution_lock(&owner, &self.task_lane(id)) {
                Ok(lock) => lock,
                Err(error) => return Final::failed(error.to_string()),
            };
            let cancel = self.cancel_token(id);
            let guard = match lock.clone().try_lock_owned() {
                Ok(g) => g,
                Err(_) => {
                    self.queued(id, TaskEvent::Queue, WAITING_TURN.into());
                    tokio::select! {
                        g = lock.clone().lock_owned() => g,
                        _ = cancel.cancelled() => return self.stopped_before_start(id),
                    }
                }
            };
            if matches!(
                self.agent_state(&owner),
                Some(AgentState::Suspended | AgentState::Terminated)
            ) {
                drop(guard);
                continue;
            }
            self.choose_folder(id).await;
            match self.take_folder(id).await {
                Ok(()) => {}
                Err(Stop::Suspend) => {
                    drop(guard);
                    continue;
                }
                Err(Stop::Restart) => return Final::left().holding(guard),
                Err(_) => return self.stopped_before_start(id).holding(guard),
            }
            let thread = self.task_thread(id);
            let models = match &thread {
                Some(thread) => self.thread_models(&owner, thread).await,
                None => self.task_models_for(id, &owner).await,
            };
            let models = match models {
                Ok(m) => m,
                Err(e) => return Final::failed(e.to_string()).holding(guard),
            };
            // New work starts on the preferred model; a retry stays where it was.
            if !resumed {
                for role in [ark_runtime::Role::Plan, ark_runtime::Role::Reason] {
                    models.router.provider(role).start_over();
                }
            }
            if !self.acquire(id).await {
                if let Some(thread) = &thread {
                    self.close_thread_models(&owner, thread).await;
                }
                return self.stopped_before_start(id).holding(guard);
            }
            if self.engine.is_stopping() {
                self.release(id).await;
                if let Some(thread) = &thread {
                    self.close_thread_models(&owner, thread).await;
                }
                return Final::left().holding(guard);
            }
            let run = self.attempt(id, &owner, &models, resumed);
            let attempt = if self.persons(id) {
                run.await
            } else {
                ark_model::capacity::behind(run).await
            };
            if let Some(thread) = &thread {
                self.close_thread_models(&owner, thread).await;
            }
            // Answers carry only into the run that continues one the process stopped in.
            if !matches!(attempt, Attempt::Stopped(Stop::Restart)) {
                self.update_task(id, |t| t.decisions.iter_mut().for_each(|d| d.carry = false));
            }
            self.release(id).await;
            match attempt {
                Attempt::Done(answer) => return Final::done(answer).holding(guard),
                Attempt::SavedResultFailed { answer, error } => {
                    return Final::saved_result_failed(answer, error).holding(guard)
                }
                Attempt::Stopped(Stop::Suspend) => {
                    // A question it was asking is asked again when it runs again.
                    self.move_task(id, TaskEvent::Suspend, |t| t.question = None);
                    continue;
                }
                Attempt::Stopped(Stop::Cancel) => {
                    return Final::cancelled("cancelled").holding(guard)
                }
                Attempt::Stopped(Stop::Restart) => return Final::left().holding(guard),
                Attempt::Stopped(Stop::Limit(l)) => {
                    return Final::failed(limit_error(&l)).holding(guard)
                }
                Attempt::Fatal(e) => return Final::failed(e).holding(guard),
                Attempt::Limited(limit) => {
                    if !self.note_limit(id, limit.provider, limit.resets_at_ms) {
                        return Final::failed(limit.words).holding(guard);
                    }
                    drop(guard);
                    if !self.wait_to_retry(id).await {
                        return self.stopped_before_start(id);
                    }
                    resumed = true;
                }
                Attempt::Failed(e) => {
                    let (attempts, max, base) = self.attempts_of(id);
                    if attempts >= max {
                        return Final::failed(e).holding(guard);
                    }
                    drop(guard);
                    if !self.back_off(id, &e, attempts, base).await {
                        return self.stopped_before_start(id);
                    }
                    // The next try continues this one: the changes it made are not made again.
                    resumed = true;
                }
            }
        }
    }

    /// Waits before the try after a failed one. False: it was stopped while it waited.
    async fn back_off(&self, id: &str, error: &str, attempts: u32, base: Option<u64>) -> bool {
        let delay = Duration::from_millis(match base {
            Some(b) => b.saturating_mul(1 << attempts.saturating_sub(1).min(6)),
            None => 500 * (1 << attempts.min(6)),
        });
        self.emit(EventKind::TaskRetry {
            task: id.to_string(),
            attempt: attempts + 1,
            error: clip(error, 300),
            delay_ms: delay.as_millis() as u64,
        });
        if delay >= Duration::from_secs(10) {
            let at = now_ms() + delay.as_millis() as u64;
            self.update_task(id, |t| t.retry_at_ms = Some(at));
            return self.wait_to_retry(id).await;
        }
        let cancel = self.cancel_token(id);
        tokio::select! {
            _ = tokio::time::sleep(delay) => true,
            _ = cancel.cancelled() => false,
        }
    }

    /// The attempts `id` made (a wait for a usage limit is none), how many it has, and the
    /// first delay between them.
    fn attempts_of(&self, id: &str) -> (u32, u32, Option<u64>) {
        let st = self.state.lock().unwrap();
        let t = &st.tasks[id].record;
        (t.attempts - t.limit_waits, t.max_attempts, t.retry_delay_ms)
    }

    /// Saves until when `id` waits for a usage limit. False: it has waited long enough.
    fn note_limit(&self, id: &str, provider: String, resets_at_ms: Option<u64>) -> bool {
        let waits = self.state.lock().unwrap().tasks[id].record.limit_waits + 1;
        let Some(at) = limit_retry_at(resets_at_ms, waits, now_ms()) else {
            return false;
        };
        self.update_task(id, |t| {
            t.limit_waits = waits;
            t.limited_by = Some(provider);
            t.retry_at_ms = Some(at);
        });
        true
    }

    /// Wait until the task's saved time to try again, queued with that time as the reason.
    /// False when it was cancelled meanwhile.
    async fn wait_to_retry(&self, id: &str) -> bool {
        let (at, limit) = {
            let st = self.state.lock().unwrap();
            let Some(t) = st.tasks.get(id).map(|t| &t.record) else {
                return true;
            };
            let limit = t.limited_by.clone().map(|provider| {
                // At the reset the ones a person waits for start first.
                let waited = t.report_to.is_some()
                    || (matches!(t.origin, Origin::External) && t.schedule.is_none());
                (provider, t.owner.clone(), if waited { 0 } else { 2_000 })
            });
            (t.retry_at_ms, limit)
        };
        let Some(at) = at else { return true };
        let behind = limit.as_ref().map_or(0, |l| l.2);
        let wait = (at + behind).saturating_sub(now_ms());
        if wait > 0 {
            // The person choosing another model ends a wait for the old one's limit.
            let model_of = |owner: &str| {
                let st = self.state.lock().unwrap();
                let own = st
                    .agents
                    .get(owner)
                    .and_then(|a| a.record.spec.model.clone());
                (own, self.models.default_version())
            };
            let had = limit.as_ref().map(|l| model_of(&l.1));
            let reason = match &limit {
                Some((provider, ..)) => limit_wait(provider, at),
                None => format!("trying again at {}", crate::schedule::local_label(at)),
            };
            self.queued(id, TaskEvent::Queue, reason);
            let cancel = self.cancel_token(id);
            let deadline = tokio::time::sleep(Duration::from_millis(wait));
            tokio::pin!(deadline);
            let mut poll = tokio::time::interval(Duration::from_millis(250));
            loop {
                tokio::select! {
                    _ = &mut deadline => break,
                    _ = cancel.cancelled() => return false,
                    _ = poll.tick() => {
                        if limit.as_ref().map(|l| model_of(&l.1)) != had {
                            break;
                        }
                        let schedule = self.state.lock().unwrap().tasks.get(id).and_then(|task| task.record.schedule.clone());
                        if let Some(schedule) = schedule {
                            match self.engine.store.get_record(SCHEDULE, &schedule).and_then(|value| value.map(serde_json::from_value::<ScheduleRecord>).transpose().map_err(Into::into)) {
                                Ok(Some(schedule)) if !schedule.paused() => {},
                                Ok(_) => { self.stop(id, Stop::Cancel); return false; },
                                Err(error) => { self.stop(id, Stop::Limit(format!("could not read the schedule before retry: {error}"))); return false; },
                            }
                        }
                    }
                }
            }
        }
        self.update_task(id, |t| {
            t.retry_at_ms = None;
            t.limited_by = None;
        });
        true
    }

    fn agent_state(&self, agent: &str) -> Option<AgentState> {
        let st = self.state.lock().unwrap();
        st.agents.get(agent).map(|a| a.record.state)
    }

    /// Run again the work [`Inner::load`] picked up after a restart.
    fn recover(&self, ids: &[String]) {
        for id in ids {
            let (owner_known, asking) = {
                let st = self.state.lock().unwrap();
                match st.tasks.get(id) {
                    Some(t) => (
                        st.agents.contains_key(&t.record.owner),
                        t.record.question.as_ref().is_some_and(Question::open),
                    ),
                    None => continue,
                }
            };
            if !owner_known {
                let me = self.arc();
                let id = id.clone();
                tokio::spawn(async move {
                    me.finish(
                        &id,
                        Final::failed(format!("{INTERRUPTED}; its agent is gone")),
                    )
                    .await;
                });
                continue;
            }
            if !asking {
                self.emit(EventKind::TaskQueued {
                    task: id.clone(),
                    reason: RESTARTED.into(),
                });
            }
            if let Err(error) = self.start(id) {
                tracing::error!(task = %id, %error, "could not recover work execution");
                // It is not on its way: its chat does not wait for it.
                self.update_task(id, |t| t.waiting_on = None);
            }
        }
    }

    fn take_recovering(&self, id: &str) -> bool {
        let mut st = self.state.lock().unwrap();
        st.tasks
            .get_mut(id)
            .is_some_and(|t| std::mem::take(&mut t.recovering))
    }

    /// A question kept across a restart: the run that asked is gone, so the task waits here
    /// for the answer. False: cancelled while waiting.
    async fn wait_for_answer(&self, id: &str) -> bool {
        loop {
            let (open, answered, cancel) = {
                let st = self.state.lock().unwrap();
                let t = &st.tasks[id];
                let open = t.record.question.as_ref().is_some_and(Question::open);
                (open, t.answered.clone(), t.cancel.clone())
            };
            if !open {
                return true;
            }
            tokio::select! {
                _ = answered.notified() => {}
                _ = cancel.cancelled() => return false,
            }
        }
    }

    /// The task's agent asks the person. The task keeps the question, so any client can answer
    /// it and a restart does not lose it, and gives its capacity back while it waits.
    pub(crate) async fn ask(
        &self,
        task: &str,
        agent: &str,
        request: &ApprovalRequest,
    ) -> (String, tokio::sync::oneshot::Receiver<ApprovalDecision>) {
        let id = format!("q-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Some(t) = self.state.lock().unwrap().tasks.get_mut(task) {
            t.answer = Some(tx);
        }
        self.update_task(task, |t| {
            t.question = Some(Question {
                id: id.clone(),
                request: request.clone(),
                asked_ms: now_ms(),
                answer: None,
                yes: Yes::default(),
            });
            t.usage.asked += 1;
        });
        self.park(task, &[ANSWER.to_string()]).await;
        self.emit(EventKind::Asked {
            task: task.to_string(),
            agent: agent.to_string(),
            question: id.clone(),
            preview: request.preview.clone(),
        });
        (id, rx)
    }

    /// The approver of `question` says whether a yes to it needs this computer now.
    fn needs_here(&self, task: &str, question: &str, line: Option<&str>) {
        self.update_task(task, |t| {
            if let Some(q) = t.question.as_mut().filter(|q| q.id == question) {
                q.needs_here(line);
            }
        });
    }

    /// Closes the question `task` waits on to answers. False when an answer is on its way, or
    /// when a yes has work to do here: Auto does not skip an install or a sign-in.
    pub(crate) fn close_question(&self, task: &str) -> bool {
        let mut st = self.state.lock().unwrap();
        st.tasks.get_mut(task).is_some_and(|t| {
            let q = t.record.question.as_ref();
            let open = q.is_some_and(|q| q.open() && q.yes == Yes::Anywhere);
            let waits = open && t.answer.take().is_some();
            if waits {
                t.record.question = None;
            }
            waits
        })
    }

    /// The answer that stands for `question`, asked by a window at the same time as by the
    /// task: the narrower of the first one settled and `decision` (a sign-in that failed, or
    /// that allows one call only). Every answer is settled under the state
    /// lock alone, with no other lock taken while it is held, so it cannot deadlock. A question
    /// that is gone allows nothing.
    fn settle(&self, task: &str, question: &str, decision: ApprovalDecision) -> ApprovalDecision {
        let mut st = self.state.lock().unwrap();
        let Some(t) = st.tasks.get_mut(task) else {
            return ApprovalDecision::Deny;
        };
        // The clock closed it first: nobody answered, which is not the person's no.
        if t.record.missed.iter().any(|m| m.question == question) {
            return ApprovalDecision::Unanswered;
        }
        t.record
            .question
            .as_mut()
            .filter(|q| q.id == question)
            .map_or(ApprovalDecision::Deny, |q| {
                use ApprovalDecision::{AllowOnce, AllowSession, Deny};
                match (*q.answer.get_or_insert(decision), decision) {
                    (Deny, _) | (_, Deny) => Deny,
                    (AllowOnce, _) | (_, AllowOnce) => AllowOnce,
                    (AllowSession, _) | (_, AllowSession) => AllowSession,
                    (first, _) => first,
                }
            })
    }

    /// The person answered the question the task's run waits on.
    async fn answered(&self, task: &str, question: &str, decision: ApprovalDecision) {
        let ours = {
            let mut st = self.state.lock().unwrap();
            st.tasks.get_mut(task).is_some_and(|t| {
                t.answer = None;
                t.record.question.as_ref().is_none_or(|q| q.id == question)
            })
        };
        if ours {
            self.update_task(task, |t| t.question = None);
        }
        self.emit(EventKind::answered(task, question, decision));
        self.unpark(task, &[ANSWER.to_string()]).await;
    }

    /// An answer given while the run that asked was gone, for the same call asked again.
    fn take_answer(&self, task: &str, request: &ApprovalRequest) -> Option<ApprovalDecision> {
        let decision = {
            let st = self.state.lock().unwrap();
            let q = st.tasks.get(task)?.record.question.as_ref()?;
            let d = q.answer?;
            (q.request.action == request.action && q.request.input == request.input).then_some(d)?
        };
        self.update_task(task, |t| t.question = None);
        Some(decision)
    }

    /// The turns of `task`'s chat just before it that stopped early (ADR 0172).
    fn stopped_before(&self, task: &TaskRecord) -> Vec<String> {
        if task.thread.is_none() || task.schedule.is_some() {
            return Vec::new();
        }
        let st = self.state.lock().unwrap();
        let mut before: Vec<&TaskRecord> = st
            .tasks
            .values()
            .map(|t| &t.record)
            .filter(|t| t.owner == task.owner && t.thread == task.thread && t.id != task.id)
            .filter(|t| t.schedule.is_none() && t.created_ms <= task.created_ms)
            .collect();
        before.sort_by_key(|t| std::cmp::Reverse(t.created_ms));
        before
            .into_iter()
            .take_while(|t| t.stopped_early().is_some())
            .map(|t| t.id.clone())
            .collect()
    }

    /// The calls an earlier run of this task made, for the next run not to repeat a change
    /// (`Harness::done_before`). The agent runs one task at a time, so its calls since the
    /// task first started are this task's.
    fn done_before(&self, id: &str, scope: &ProjectId) -> Vec<ark_core::Invocation> {
        // Between two tries (a retry's wait) the agent may run another task: its calls are not
        // this task's.
        let (started, others) = {
            let st = self.state.lock().unwrap();
            let Some(me) = st.tasks.get(id) else {
                return Vec::new();
            };
            let others: std::collections::HashSet<String> = st
                .tasks
                .values()
                .filter(|t| t.record.id != id && t.record.owner == me.record.owner)
                .flat_map(|t| t.record.tool_calls.iter().map(|c| c.invocation.clone()))
                .filter(|i| !i.is_empty())
                .collect();
            (me.record.started_ms, others)
        };
        let Some(started) = started else {
            return Vec::new();
        };
        self.engine
            .store
            .list_invocations(scope)
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i.created_at.unix_timestamp_nanos() / 1_000_000 >= started as i128)
            .filter(|i| !others.contains(i.id.as_str()))
            .collect()
    }

    /// After a suspend the task needs a fresh token to run again. Returns whether it was
    /// suspended.
    fn clear_suspend(&self, id: &str) -> bool {
        let mut st = self.state.lock().unwrap();
        match st.tasks.get_mut(id) {
            Some(t) if t.stop == Some(Stop::Suspend) => {
                t.stop = None;
                t.cancel = CancelToken::new();
                true
            }
            _ => false,
        }
    }

    fn stopped_before_start(&self, id: &str) -> Final {
        match self.stop_reason(id) {
            Some(Stop::Limit(l)) => Final::failed(limit_error(&l)),
            _ => Final::cancelled("cancelled"),
        }
    }

    /// Take a place among the running tasks, queueing (visibly) while there is none.
    /// False: cancelled while waiting.
    async fn acquire(&self, id: &str) -> bool {
        let slots = {
            let st = self.state.lock().unwrap();
            st.tasks[id].slots.clone()
        };
        let mut s = slots.lock().await;
        let cancel = self.cancel_token(id);
        let Some(place) = self.place(id, &cancel).await else {
            return false;
        };
        s.place = Some(place);
        true
    }

    /// Whether the person waits on `id`: their own turn in a chat, or its continuation.
    fn persons(&self, id: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.tasks
            .get(id)
            .is_some_and(|t| threads::persons_turn(&st, &t.record))
    }

    /// A place for `id` to run in, saying that it waits while there is none. None: cancelled.
    async fn place(&self, id: &str, cancel: &CancelToken) -> Option<places::Place> {
        if self.persons(id) {
            return Some(self.places.take_now());
        }
        if let Some(place) = self.places.try_take() {
            return Some(place);
        }
        self.queued(id, TaskEvent::Queue, WAITING_TURN.into());
        tokio::select! {
            place = self.places.take() => Some(place),
            _ = cancel.cancelled() => None,
        }
    }

    async fn release(&self, id: &str) {
        let slots = {
            let mut st = self.state.lock().unwrap();
            let t = st.tasks.get_mut(id).expect("a running task exists");
            // A wait cut short by a stop leaves nothing to wait for.
            t.waiting_for.clear();
            t.slots.clone()
        };
        let mut s = slots.lock().await;
        s.place = None;
        s.waiters = 0;
    }

    /// The rules for a task: the task's sets first, then the agent's, then the project's, then
    /// its groups'.
    fn rules_for(&self, task: &TaskRecord) -> Vec<ark_core::RuleSet> {
        let groups = self
            .state
            .lock()
            .unwrap()
            .agents
            .get(&task.owner)
            .map(|a| a.record.spec.groups.clone())
            .unwrap_or_default();
        let book = RuleBook::new(&self.engine.store);
        let mut sets = book
            .resolve(&[
                RuleScope::Task(task.id.clone()),
                RuleScope::Agent(task.owner.clone()),
                RuleScope::Project(self.project.id.to_string()),
            ])
            .unwrap_or_else(|e| {
                tracing::warn!(task = %task.id, "could not read rule sets: {e}");
                Vec::new()
            });
        for group in groups {
            match book.get(&group::rule_set_name(&group), None) {
                Ok(Some(set)) => sets.push(set),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(task = %task.id, group = %group, "could not read group rules: {e}")
                }
            }
        }
        sets
    }

    /// `changes` is what the agent is told about its changes: nothing when no one can approve
    /// them in this run (the refusal says so).
    fn agent_profile(
        &self,
        spec: &AgentSpec,
        delegates: &[(String, String)],
        changes: Option<&str>,
    ) -> AgentProfile {
        let named = spec
            .profile_name
            .as_ref()
            .and_then(|n| self.profiles.iter().find(|p| &p.name == n));
        let mut p = match (&spec.profile, named) {
            (Some(p), _) => p.clone(),
            (None, Some(n)) => n.profile.clone(),
            (None, None) => self.base.clone(),
        };
        if !spec.instructions.trim().is_empty() {
            p.prompts.instructions = spec.instructions.clone();
        }
        let mut who = format!("\n\nYou are the agent \"{}\"", spec.name);
        if !spec.role.trim().is_empty() {
            who.push_str(&format!(" ({})", spec.role.trim()));
        }
        who.push_str(". Each request is one task; its brief names the requester.");
        if let Some(line) = changes {
            who.push('\n');
            who.push_str(line);
        }
        if delegates.iter().any(|(n, _)| *n != spec.name) {
            who.push_str("\nYour contacts:\n");
            for (n, r) in delegates.iter().filter(|(n, _)| *n != spec.name) {
                who.push_str(&format!("- {n}: {}\n", if r.is_empty() { "-" } else { r }));
            }
            who.push_str("Colleagues receive your brief and artifacts, never this conversation. Use agents.start for an independent conversation and return immediately. Use agents.delegate only when this turn needs its result; delegate independent subtasks together.");
        }
        p.prompts.instructions.push_str(&who);
        if !spec.standing.trim().is_empty() {
            p.prompts
                .instructions
                .push_str("\n\nThe person set your role:\n");
            p.prompts.instructions.push_str(spec.standing.trim());
        }
        let mut preload: Vec<&str> = Vec::new();
        if !delegates.is_empty() {
            preload.extend([tools::DELEGATE, tools::WAIT]);
        }
        // An agent asked to draw should not spend a step discovering how.
        if spec.diagrams {
            preload.push(ark_tools::diagram::CREATE);
        }
        for a in preload {
            if !p.core_actions.iter().any(|c| c == a) {
                p.core_actions.push(a.to_string());
            }
        }
        p.distillers.push(tools::distiller());
        p
    }

    /// What a run that starts changes and says: its item moves, and the events go out.
    fn tell_started(
        &self,
        task: &TaskRecord,
        attempt: u32,
        model: &str,
        brief_tokens: u32,
        rules: &Option<ark_runtime::rules::RuleSelection>,
    ) {
        // A call its last attempt was cut in is over.
        if let Some(agent) = self.state.lock().unwrap().agents.get_mut(&task.owner) {
            agent.step.take_if(|step| step.task == task.id);
        }
        if let Err(error) = self.run_starts(task) {
            tracing::warn!(task = %task.id, %error, "could not move its item to in progress");
        }
        self.emit(EventKind::TaskStarted {
            task: task.id.clone(),
            agent: task.owner.clone(),
            attempt,
            model: model.to_string(),
            brief_tokens,
        });
        if let Some(s) = rules.as_ref().filter(|s| !s.is_empty()) {
            self.emit(EventKind::RulesApplied {
                task: task.id.clone(),
                applied: s.applied.clone(),
                held_back: s.held_back,
            });
        }
    }

    /// What a run is told of its chat and, once, which of its agent's commands stopped with ARK.
    fn told(&self, session: &Session, owner: &str) -> Option<String> {
        let lost = self.processes.as_ref().and_then(|p| p.take_lost(owner));
        let told = [session.conversation_digest(), lost].into_iter().flatten();
        told.reduce(|a, b| format!("{a}\n{b}"))
    }

    /// One harness turn for the task in the agent's project.
    async fn attempt(
        self: &Arc<Self>,
        id: &str,
        owner: &str,
        models: &AgentModels,
        resumed: bool,
    ) -> Attempt {
        let worker;
        let thread;
        let owner_only = ark_runtime::per_agent::owners_call() && models.router.may_be_lent();
        if let Some(t) = self.state.lock().unwrap().tasks.get_mut(id) {
            t.handed_before = if resumed {
                t.record.children.clone()
            } else {
                Vec::new()
            };
        }
        let (task, mut agent, deps, children, inbox, cancel, roster, item) = {
            let mut st = self.state.lock().unwrap();
            let task = st.tasks[id].record.clone();
            let item = task.item.as_ref().and_then(|w| st.work.get(w).cloned());
            let cancel = st.tasks[id].cancel.clone();
            let deps: Vec<TaskRecord> = task
                .after
                .iter()
                .filter_map(|d| st.tasks.get(d).map(|t| t.record.clone()))
                .collect();
            let children: Vec<TaskRecord> = task
                .children
                .iter()
                .filter_map(|c| st.tasks.get(c).map(|t| t.record.clone()))
                .collect();
            let roster: Vec<(String, String, AgentState, String)> = st
                .agents
                .values()
                .map(|a| {
                    (
                        a.record.name.clone(),
                        a.record.spec.role.clone(),
                        a.record.state,
                        a.record.spec.title.clone(),
                    )
                })
                .collect();
            let a = st.agents.get_mut(owner).expect("the owner exists");
            let session = a.record.session.clone();
            thread = threads::own_thread(&task, session.as_deref()).map(str::to_string);
            let inbox = threads::take_mail(&mut a.record, &task, owner_only);
            worker = if task.conversation.is_some() {
                None
            } else {
                a.worker.clone()
            };
            (
                task,
                a.record.clone(),
                deps,
                children,
                inbox,
                cancel,
                roster,
                item,
            )
        };
        let unattended = Self::is_scheduled(&self.state.lock().unwrap(), id);
        let mut task = task;
        if unattended {
            if let Some(error) = self.daily_limit_reached(&agent) {
                return Attempt::Fatal(error);
            }
            let own = crate::Budget::resolve(&task.budget, &agent.spec.budget);
            task.budget = Self::within_run(&self.state.lock().unwrap(), id, own);
            let resolved = task.budget.clone();
            self.update_task(id, |t| t.budget = resolved);
        }
        if task.submission.is_some() {
            let durable = self
                .engine
                .store
                .get_record(AGENT, &format!("{}/{}", self.project.id, owner));
            match durable.and_then(|value| {
                value
                    .map(serde_json::from_value::<AgentRecord>)
                    .transpose()
                    .map_err(ark_store::StoreError::from)
            }) {
                Ok(Some(agent))
                    if matches!(agent.state, AgentState::Suspended | AgentState::Terminated) =>
                {
                    return Attempt::Fatal("the selected agent is unavailable".into())
                }
                Ok(Some(_)) => {}
                Ok(None) => return Attempt::Fatal("the selected agent is missing".into()),
                Err(error) => return Attempt::Fatal(error.to_string()),
            }
        }
        if let Some(thread) = &thread {
            if let Err(error) = self.check_thread(&agent, thread) {
                return Attempt::Fatal(error.to_string());
            }
        }
        let scope = ProjectId(
            task.execution_scope
                .clone()
                .unwrap_or_else(|| agent.scope.clone()),
        );
        match self.prepare_submission(&task, &scope) {
            // The work keeps the agent as it was when sent, but Auto or Ask first is the person's
            // setting of now.
            Ok(Some(spec)) => {
                let allow_mutate = agent.spec.allow_mutate;
                agent.spec = spec;
                agent.spec.allow_mutate = allow_mutate;
            }
            Ok(None) => {}
            Err(error) => return Attempt::Fatal(error.to_string()),
        }
        if agent
            .spec
            .profile_name
            .as_ref()
            .is_some_and(|name| !self.profiles.iter().any(|profile| &profile.name == name))
        {
            return Attempt::Fatal("the agent profile is unavailable".into());
        }
        let spec = &agent.spec;
        let mut delegates: Vec<(String, String)> = roster
            .iter()
            .filter(|(n, _, s, _)| spec.may_delegate(n) && *s != AgentState::Terminated)
            .map(|(n, r, _, _)| (n.clone(), r.clone()))
            .collect();
        delegates.sort();
        // Itself, last: it may split the task over new chats of it, once.
        if !agent.on_program() && !self.is_piece(id) {
            delegates.push((spec.name.clone(), "you, in a new chat".into()));
        }
        let mut contacts: Vec<(String, String)> = roster
            .iter()
            .filter(|(n, _, s, _)| self.reach_allowed(owner, id, n) && *s != AgentState::Terminated)
            .map(|(n, _, _, t)| (n.clone(), t.clone()))
            .collect();
        contacts.sort();

        // Its tools: the allowed app actions, its agent tools, diagrams, rules.
        // The app's tools and the plugins connected now, as this agent may use them.
        let mut registry: Registry = self
            .engine
            .tools_for(&scope)
            .filtered(|a| spec.tools.iter().any(|p| action_matches(p, a)));
        let person_turn = task.person
            && task.schedule.is_none()
            && matches!(task.origin, crate::record::Origin::External);
        if person_turn
            && spec
                .tools
                .iter()
                .any(|p| action_matches(p, tools::ROLE_SET))
        {
            registry.register(Arc::new(tools::RoleTools {
                orch: self.me.clone(),
                agent: owner.to_string(),
                task: id.to_string(),
            }));
        }
        if person_turn
            && spec
                .tools
                .iter()
                .any(|p| action_matches(p, tools::GROUPS_SET))
        {
            registry.register(Arc::new(tools::GroupTools {
                orch: self.me.clone(),
                agent: owner.to_string(),
                task: id.to_string(),
            }));
        }
        let chat_turn = task.is_chat_turn() && !agent.on_program();
        if chat_turn
            && spec
                .tools
                .iter()
                .any(|p| action_matches(p, tools::WORK_LATER))
        {
            registry.register(Arc::new(tools::LaterTools {
                orch: self.me.clone(),
                agent: owner.to_string(),
                task: id.to_string(),
            }));
        }
        let schedule = chat_turn
            .then(|| self.schedule_offer(spec, &task, &agent))
            .flatten();
        let persons_agents = |action: &str| {
            may_use_persons_agents(&task, &agent, action)
                .then(|| self.persons_agents.read().unwrap().clone())
                .flatten()
        };
        let lists_agents = persons_agents(tools::AGENTS_LIST);
        let manages_agents = persons_agents(tools::AGENTS_PERMISSIONS);
        let moves_agents = persons_agents(tools::AGENTS_MOVE);
        let reaches_agents = [tools::CREATE, tools::START, tools::MESSAGE]
            .into_iter()
            .find_map(persons_agents);
        registry.register(Arc::new(AgentTools {
            orch: self.me.clone(),
            agent: owner.to_string(),
            task: id.to_string(),
            delegates: delegates.clone(),
            contacts,
            can_create: spec.tools.iter().any(|p| action_matches(p, tools::CREATE)),
            schedule,
            comes_back: threads::continues_chat(&task) && !agent.on_program(),
            opens_chat: threads::continues_chat(&task)
                && !agent.on_program()
                && spec
                    .tools
                    .iter()
                    .any(|p| action_matches(p, tools::OPEN_CHAT)),
            lists_agents,
            manages_agents,
            moves_agents,
            reaches_agents,
        }));
        // The project's board and sections, as far as its `tools` allow.
        let mut board = Registry::new();
        if !crate::board::names_the_person(owner) {
            board.register(Arc::new(tools::BoardTools {
                orch: self.me.clone(),
                writer: tools::BoardWriter::Agent(owner.to_string()),
                outside: task.outside.clone(),
                item: task.item.clone(),
            }));
            board.register(Arc::new(crate::section_tools::SectionTools {
                orch: self.me.clone(),
                by: owner.to_string(),
            }));
            if task.own_chat_turn() {
                board.register(Arc::new(crate::plugin_tools::PluginTools {
                    orch: self.me.clone(),
                    by: owner.to_string(),
                    source: agent.scope.clone(),
                    task: Some(id.to_string()),
                    read: Default::default(),
                }));
            }
        }
        let board = board.filtered(|a| spec.tools.iter().any(|p| action_matches(p, a)));
        let board_offered = !board.adapters().is_empty();
        let comments = may_comment(&task, &agent, &board);
        for a in board.adapters() {
            registry.register(a.clone());
        }
        if spec.diagrams {
            registry.register(Arc::new(ark_tools::diagram::Diagrams));
        }
        // Its own web search and browser, as far as its `tools` allow.
        let owner_name = if self
            .state
            .lock()
            .unwrap()
            .tasks
            .get(id)
            .is_some_and(|task| task.record.submission.is_some())
        {
            format!(
                "{}/{owner}/work/{}",
                self.project.id,
                task.conversation.as_deref().unwrap_or(id)
            )
        } else if let Some(thread) = &thread {
            self.thread_lane(owner, thread)
        } else {
            format!("{}/{owner}", self.project.id)
        };
        let mut per_agent_actions: Vec<String> = Vec::new();
        let mut per_agent_distillers = Vec::new();
        if board_offered {
            per_agent_distillers.push(tools::board_distiller());
            per_agent_distillers.push(crate::section_tools::distiller());
        }
        // What it can ask to turn on mid-task (the Computer), as far as its `tools` allow.
        let mut turn_on: Vec<Arc<dyn ark_runtime::AcquisitionProvider>> = Vec::new();
        let caller = if from_elsewhere(&self.state.lock().unwrap(), id) {
            ark_runtime::per_agent::Caller::Elsewhere
        } else {
            ark_runtime::per_agent::Caller::Agent(owner.to_string())
        };
        let browser = ark_runtime::per_agent::offers(&self.per_agent, "browser.open")
            && spec
                .tools
                .iter()
                .any(|pat| action_matches(pat, "browser.open"));
        for p in &self.per_agent {
            let model = models.router.provider(ark_runtime::Role::Plan);
            let who = ark_runtime::per_agent::Owner {
                name: &owner_name,
                model,
                caller: caller.clone(),
                browser,
            };
            if let Some(acq) = p.acquisition(&who) {
                let may = p
                    .listing()
                    .actions()
                    .iter()
                    .any(|d| spec.tools.iter().any(|pat| action_matches(pat, &d.name)));
                if may {
                    turn_on.push(Arc::new(Allowed {
                        inner: acq,
                        tools: spec.tools.clone(),
                    }));
                }
            }
            let adapter = p.for_owner(&who);
            let allowed: Vec<String> = adapter
                .actions()
                .into_iter()
                .map(|d| d.name)
                .filter(|a| spec.tools.iter().any(|pat| action_matches(pat, a)))
                .collect();
            if allowed.is_empty() {
                continue;
            }
            for a in Registry::new()
                .with(adapter)
                .filtered(|a| allowed.iter().any(|x| x == a))
                .adapters()
            {
                registry.register(a.clone());
            }
            per_agent_actions.extend(allowed);
            per_agent_distillers.extend(p.distiller());
        }
        let sets = self.rules_for(&task);
        let objective = format!("{}\n{}", task.objective, task.context);
        let selection = (!sets.is_empty()).then(|| select(&sets, &objective, RULES_BUDGET));
        if !sets.is_empty() {
            registry.register(Arc::new(RulesTool::new(sets)));
        }
        // Skills it may read: their catalog in the first message, their instructions on demand.
        let skills = if spec.skills.is_empty() {
            Vec::new()
        } else {
            skills::allowed(
                &skills::discover(&skills::dirs(&self.engine, &self.project.id)),
                &spec.skills,
            )
        };
        let catalog = skills::catalog(&skills, skills::CATALOG_BUDGET).map(|c| c.text);
        if !skills.is_empty() {
            registry.register(Arc::new(skills::SkillsTool::new(skills)));
        }
        let mut recall = false;
        // A person's chat with the agent shares its memory and can look back at its other chats.
        // A task another agent delegated is not that chat: it works from its brief alone.
        // An outside program's work reads neither the person's memory nor their chats.
        if task.submission.is_none() && task.outside.is_empty() && task.origin == Origin::External {
            let input = format!("{}\n{}", task.objective, task.context);
            match ark_runtime::memory::offered(&self.engine.store, &scope, &input) {
                Ok(true) => registry.register(Arc::new(ark_runtime::memory::MemoryTool::new(
                    self.engine.store.clone(),
                    scope.clone(),
                ))),
                Ok(false) => {}
                Err(e) => return Attempt::Failed(e.to_string()),
            }
            if let Some(current) = task.thread.clone().or_else(|| agent.session.clone()) {
                let current = ark_core::SessionId(current);
                match ark_runtime::conversations::has_other_conversations(
                    &self.engine.store,
                    &scope,
                    &current,
                ) {
                    Ok(true) => {
                        recall = true;
                        registry.register(Arc::new(
                            ark_runtime::conversations::ConversationsTool::new(
                                self.engine.store.clone(),
                                scope.clone(),
                                current,
                            ),
                        ))
                    }
                    Ok(false) => {}
                    Err(e) => return Attempt::Failed(e.to_string()),
                }
            }
        }
        let folder = match self.task_folder(id, &scope) {
            Ok(folder) => folder,
            Err(e) => return Attempt::Failed(e.to_string()),
        };
        let engine = if task.submission.is_some() {
            self.engine.for_work(id).scoped_for(&scope, registry)
        } else {
            self.engine.scoped_for(&scope, registry)
        }
        .for_task(&owner_name, id)
        .working_in(&scope, folder.clone());
        // The person sets whether an agent acts without asking, and that holds whoever sent the
        // work, a program outside ARK included (ADR 0163). An agent that asks gets no Auto
        // through another: not through a group, nor by work handed on in Ask first (ADR 0175).
        let allow_mutate = spec.allow_mutate && self.may_act_alone(&task, owner);
        let changes = (allow_mutate && self.approvals.is_none()).then_some(CHANGES_FREE);
        let mut profile = self.agent_profile(spec, &delegates, changes);
        if !turn_on.is_empty() {
            // The app's sources first (accounts, installs), then the agent's own.
            let mut sources: Vec<_> = profile.acquisition.take().into_iter().collect();
            sources.extend(turn_on);
            profile.acquisition = Some(Arc::new(ark_runtime::Sources(sources)));
        }
        if catalog.is_some() {
            // The catalog says to call it, so it is loaded, not left to discovery.
            profile.distillers.push(skills::distiller());
            profile.core_actions.push(skills::READ.into());
        }
        if recall {
            // Its excerpts are shown whole. Under an app's capability catalog the index does not
            // list it, so it is loaded; otherwise the index line is enough and cheaper.
            profile
                .distillers
                .push(ark_runtime::conversations::distiller());
            if !profile.capabilities.is_empty() {
                profile.core_actions.extend([
                    ark_runtime::conversations::SEARCH.into(),
                    ark_runtime::conversations::READ.into(),
                ]);
            }
        }
        for d in per_agent_distillers {
            profile.distillers.push(d);
        }
        profile.core_actions.extend(per_agent_actions);
        profile
            .core_actions
            .extend(comments.then(|| tools::BOARD_UPDATE.into()));
        // A run that continues an interrupted one gets the changes it already made, so it does
        // not make them twice.
        let mut done = if resumed && task.submission.is_some() {
            match self.engine.work_calls(&scope, id) {
                Ok(calls) => as_they_ended(calls),
                Err(error) => return Attempt::Fatal(error.to_string()),
            }
        } else if resumed {
            as_they_ended(self.done_before(id, &scope))
        } else {
            Vec::new()
        };
        // A run that continues the schedule's earlier one does not make its changes again.
        if let Some(previous) = &task.previous_run {
            let earlier = self.done_before(previous, &scope);
            let known: std::collections::HashSet<_> = done.iter().map(|i| i.id.clone()).collect();
            done.extend(earlier.into_iter().filter(|i| !known.contains(&i.id)));
        }
        // A chat's turn is told what the ones before it did and may do it again: running the
        // same tests after a fix is the same call.
        let earlier: Vec<_> = self
            .stopped_before(&task)
            .iter()
            .flat_map(|id| self.done_before(id, &scope))
            .collect();
        let (cut, cut_lines) = cut_by_restart(&done, resumed);
        let (done_lines, said) = already(&done, resumed);
        let earlier_lines = changes_made(&earlier);
        let brief = Brief {
            done: &done_lines,
            said: &said,
            cut: &cut_lines,
            earlier: &earlier_lines,
            task: &task,
            deps: deps.iter().collect(),
            children: children.iter().collect(),
            inbox: &inbox,
            resumed,
            item: item.as_ref(),
        }
        .render();
        let brief = self.with_folder_line(id, with_ticket_line(brief, comments));
        let brief_tokens = estimate_tokens(&brief);
        let conversation_input = stored_request(&task);

        let mut session = if let Some(conversation) = &task.conversation {
            match Session::open(&self.engine, conversation) {
                Ok(Some(session))
                    if session.record().project == self.project.id
                        || task.execution_scope.as_deref()
                            == Some(session.record().project.as_str()) =>
                {
                    session
                }
                Ok(Some(_)) => {
                    return Attempt::Fatal(
                        "the work conversation belongs to another project".into(),
                    )
                }
                Ok(None) => return Attempt::Fatal("the work conversation was deleted".into()),
                Err(error) => return Attempt::Fatal(error.to_string()),
            }
        } else if let Some(thread) = &thread {
            match Session::open(&self.engine, thread) {
                Ok(Some(s)) => s,
                Ok(None) => return Attempt::Fatal("the conversation was deleted".into()),
                Err(e) => return Attempt::Failed(e.to_string()),
            }
        } else {
            match agent
                .session
                .as_deref()
                .and_then(|s| Session::open(&self.engine, s).ok().flatten())
            {
                Some(s) => s,
                None => match self.new_chat(&agent) {
                    Ok(s) => s,
                    Err(e) => return Attempt::Failed(e.to_string()),
                },
            }
        };
        let steer = Steering::for_owner(owner_only);
        let Some(attempt_cancel) = cancel.child() else {
            return Attempt::Stopped(self.stop_reason(id).unwrap_or(Stop::Cancel));
        };
        let budget = &task.budget;
        if task.submission.is_some() {
            match session.execution_project(&self.engine) {
                Ok(context)
                    if context == scope
                        && session.record().work_item.as_ref() == task.item.as_ref() => {}
                Ok(_) => {
                    return Attempt::Fatal(
                        "the work conversation does not match its private context".into(),
                    )
                }
                Err(error) => return Attempt::Fatal(error.to_string()),
            }
        }
        // In a chat, what the person set for that chat decides (ADR 0123).
        let mode = self.task_mode(&task, &agent, &session);
        let chat_asks = self.approvals.is_some()
            && !agent.on_program()
            && self.follows_its_chat(&task)
            && mode != ark_core::ExecutionMode::Auto;
        let still_auto = self.still_auto(&task, &agent, session.id().as_str());
        let follows_auto = !agent.on_program() && !chat_asks && self.may_act_alone(&task, owner);
        let approvals = self.approvals.as_ref().map(|gate| {
            Arc::new(ApprovalGate::new(Arc::new(OnBehalf {
                orch: self.clone(),
                agent: owner.to_string(),
                task: id.to_string(),
                gate: gate.clone(),
                outside: !task.outside.is_empty(),
                follows_auto: follows_auto.then(|| still_auto.clone()),
            })))
        });
        let pictures = match self.run_pictures(&task, &agent.scope, folder, owner).await {
            Ok(pictures) => pictures,
            Err(why) => return Attempt::Fatal(why),
        };
        let allow_mutate = allow_mutate && !chat_asks;
        let mut harness = Harness::new(models.router.clone_view())
            .pictures(pictures)
            .first_note(person_turn)
            .max_steps(budget.max_steps.unwrap_or(self.max_steps))
            .ending_loops(unattended)
            .budget_or_auto(self.context_budget)
            .planner(spec.planner.unwrap_or(self.planner))
            .critic(spec.critic.unwrap_or(self.critic))
            .allow_mutate(allow_mutate)
            .execution_mode(mode)
            .still_auto(still_auto)
            .approvals(approvals.clone())
            .cancel(Some(attempt_cancel.clone()))
            .stopping(Some(self.engine.stopping()))
            .steering(Some(steer.clone()))
            .conversation(self.told(&session, &owner_name))
            .lessons_from(agent.name.clone(), ProjectId(agent.project.clone()))
            .forgot(self.forget_at_start(&task, &agent))
            .chat(if task.conversation.is_some() || thread.is_some() {
                session.id().as_str()
            } else {
                task.id.as_str()
            })
            .rules(selection.clone())
            .skills(catalog)
            .done_before(done)
            .cut_short(cut)
            .checks_cut_short();

        // Work nobody watches uses apps as the agent's setting says. A program outside ARK gets
        // none of that (ADR 0163), and a chat's own mode decides in it.
        if task.outside.is_empty()
            && !self.follows_its_chat(&task)
            && self.may_act_alone(&task, owner)
        {
            harness = harness.standing(Arc::new(computer_unattended::ComputerUnattended::new(
                self.clone(),
                owner,
            )));
        }
        let session_id = session.id().to_string();
        if let Some(task) = self.state.lock().unwrap().tasks.get_mut(id) {
            task.execution_model = Some(self.models.selection_spec(models));
            task.acts_alone = allow_mutate;
        }
        let attempt_no = {
            let rec = self.move_task(id, TaskEvent::Start, |t| {
                t.waiting_on = None;
                t.attempts += 1;
                t.started_ms.get_or_insert(now_ms());
                t.pid = Some(std::process::id());
                t.pid_start = ark_runtime::process::own_start();
                t.model = models.model.clone();
                t.brief_tokens = brief_tokens;
                if let Some(s) = &selection {
                    t.rules = s.applied.clone();
                    t.rules_held_back = s.held_back;
                }
            });
            rec.map(|r| r.attempts).unwrap_or(1)
        };
        if let Some(t) = self.state.lock().unwrap().tasks.get_mut(id) {
            t.steering = Some(steer.clone());
        }
        let opened_default = task.conversation.is_none() && task.thread.is_none();
        self.update_agent(owner, |a| {
            a.start_running(id);
            if opened_default {
                a.session = Some(session_id.clone());
            }
        });
        self.sync_agent_state(owner);
        self.tell_started(&task, attempt_no, &models.model, brief_tokens, &selection);

        // A run that does nothing for too long trips the token, so the harness stops cleanly and
        // saves its state (ADR 0172).
        let timer = budget.timeout_secs.map(|secs| {
            let me = self.clone();
            let id = id.to_string();
            self.touch(&id);
            tokio::spawn(async move { me.watch_silence(&id, Duration::from_secs(secs)).await })
        });
        // An agent program does the task with its own tools; ARK keeps the task (ADR 0043).
        if let Some(w) = worker {
            let ran = self
                .run_worker(
                    id,
                    owner,
                    w,
                    &scope,
                    &brief,
                    &cancel,
                    allow_mutate,
                    &models.model,
                )
                .await;
            if let Some(t) = timer {
                t.abort();
            }
            self.keep_late_inputs(id, owner, &steer, &task.thread);
            return ran;
        }
        let conversation_input =
            not_yet_stored(&mut session, &self.engine, attempt_no, conversation_input);
        let image_paths = task.images.iter().map(|i| i.path.clone()).collect();
        if let Err(e) =
            session.begin_turn_with(&self.engine, &conversation_input, None, image_paths)
        {
            if task.conversation.is_some() {
                if let Some(timer) = timer {
                    timer.abort();
                }
                return Attempt::Fatal(format!("could not record the turn start: {e}"));
            }
            tracing::warn!(task = %id, "could not record the turn start: {e}");
        }
        let started = std::time::Instant::now();
        let me = self.clone();
        let (tid, aname) = (id.to_string(), owner.to_string());
        let result = harness
            .ask(&engine, &profile, &scope, &brief, move |ev| {
                me.on_agent_event(&tid, &aname, ev)
            })
            .await;
        if let Some(t) = timer {
            t.abort();
        }
        let mut cleanup_delay = Duration::from_millis(250);
        while let Err(error) = attempt_cancel.wait_for_commit().await {
            tracing::error!(task = %id, %error, "could not finish pending task changes");
            self.queued(
                id,
                TaskEvent::Stall,
                "Could not finish this task. Retrying.".into(),
            );
            tokio::time::sleep(cleanup_delay).await;
            cleanup_delay = (cleanup_delay * 2).min(Duration::from_secs(5));
        }
        let ran = started.elapsed().as_millis() as u64;
        self.update_task(id, |t| t.run_ms += ran);
        // Messages that arrived too late for this task wait for the next one.
        self.keep_late_inputs(id, owner, &steer, &task.thread);
        self.collect_outputs(id, owner, &scope);
        match result {
            Ok(outcome) if !outcome.cancelled => {
                let ran_out = outcome.ran_out;
                self.update_task(id, |t| t.ran_out = ran_out);
                if task.submission.is_some() {
                    if let Err(error) =
                        self.save_work_result(id, &mut session, &conversation_input, &outcome)
                    {
                        return Attempt::SavedResultFailed { answer: outcome.answer, error: format!("the answer is retained but its conversation could not be saved: {error}") };
                    }
                } else if let Err(error) =
                    session.record_turn(&self.engine, &conversation_input, &outcome)
                {
                    tracing::warn!(task = %id, %error, "could not record the turn");
                }
                Attempt::Done(outcome.answer)
            }
            Ok(outcome) => {
                if task.submission.is_some() && !outcome.interrupted {
                    if let Err(error) =
                        self.save_work_result(id, &mut session, &conversation_input, &outcome)
                    {
                        return Attempt::SavedResultFailed {
                            answer: outcome.answer,
                            error: format!("the stopped turn could not be saved: {error}"),
                        };
                    }
                } else if let Err(error) =
                    session.record_turn(&self.engine, &conversation_input, &outcome)
                {
                    if task.submission.is_some() {
                        return Attempt::Fatal(format!(
                            "the interrupted turn could not be saved: {error}"
                        ));
                    }
                    tracing::warn!(task = %id, %error, "could not record the stopped turn");
                }
                Attempt::Stopped(
                    self.stop_reason(id)
                        .unwrap_or(if self.engine.is_stopping() {
                            Stop::Restart
                        } else {
                            Stop::Cancel
                        }),
                )
            }
            Err(e) => {
                if let Err(storage) =
                    session.fail_turn(&self.engine, &conversation_input, &e.to_string())
                {
                    if task.submission.is_some() {
                        return Attempt::Fatal(format!(
                            "{e}; the failed turn could not be saved: {storage}"
                        ));
                    }
                    tracing::warn!(task = %id, %storage, "could not record the failed turn");
                }
                match self.stop_reason(id) {
                    Some(s) => Attempt::Stopped(s),
                    None if self.engine.is_stopping() => Attempt::Stopped(Stop::Restart),
                    None => failed_attempt(e),
                }
            }
        }
    }

    /// Stop steering task `id`; what was not delivered waits in the inbox for the next task of
    /// the same conversation.
    fn keep_late_inputs(&self, id: &str, owner: &str, steer: &Steering, thread: &Option<String>) {
        let mut st = self.state.lock().unwrap();
        if let Some(t) = st.tasks.get_mut(id) {
            t.steering = None;
        }
        if let Some(a) = st.agents.get_mut(owner) {
            for input in steer.take_undelivered_inputs() {
                a.record.inbox.push(Mail {
                    from: "?".into(),
                    text: input.text,
                    context: input.context,
                    task: None,
                    at_ms: now_ms(),
                    thread: thread.clone(),
                    result: false,
                    by: StartedBy::of(input.owners),
                });
            }
        }
    }

    /// Why an agent's scheduled runs may not start today, when it has spent its
    /// daily tokens on them.
    fn daily_limit_reached(&self, agent: &AgentRecord) -> Option<String> {
        let spent = if agent.unattended_day == crate::schedule::local_day(now_ms()) {
            agent.unattended_tokens
        } else {
            0
        };
        (spent >= self.daily_tokens).then(|| self.daily_limit_text(&agent.name, spent))
    }

    fn daily_limit_text(&self, agent: &str, spent: u64) -> String {
        format!(
            "{DAILY_LIMIT}: {agent} used {spent} of {} tokens on scheduled work today. Its next run starts tomorrow.",
            self.daily_tokens
        )
    }

    /// The first run of the schedule slot `task` belongs to: the runs that continue one
    /// another share it.
    fn slot_root(&self, task: &TaskRecord) -> String {
        let mut root = task.id.clone();
        let mut earlier = task.previous_run.clone();
        for _ in 0..crate::schedule::MAX_CONTINUATIONS + 1 {
            let Some(run) = earlier else { break };
            earlier = self
                .state
                .lock()
                .unwrap()
                .tasks
                .get(&run)
                .and_then(|t| t.record.previous_run.clone());
            root = run;
        }
        root
    }

    fn limit(&self, id: &str, what: String) {
        let open = {
            let st = self.state.lock().unwrap();
            st.tasks
                .get(id)
                .is_some_and(|t| !t.record.state.is_final() && t.stop.is_none())
        };
        if open {
            self.emit(EventKind::BudgetExceeded {
                task: id.to_string(),
                limit: what.clone(),
            });
            self.cancel_tree(id, Stop::Limit(what));
        }
    }

    /// Task `id` did something, and so did the tasks that wait for it.
    fn touch(&self, id: &str) {
        let now = tokio::time::Instant::now();
        let mut st = self.state.lock().unwrap();
        let mut next = Some(id.to_string());
        while let Some(t) = next.and_then(|id| st.tasks.get_mut(&id)) {
            t.active = now;
            next = t.record.parent.clone();
        }
    }

    /// End task `id` once it does nothing for `most`, or has run for [`LONGEST_RUN`]. Time
    /// spent waiting for the person, here or in a task it delegated, does not count.
    async fn watch_silence(&self, id: &str, most: Duration) {
        let end = tokio::time::Instant::now() + LONGEST_RUN;
        loop {
            let (active, asking) = {
                let st = self.state.lock().unwrap();
                let Some(t) = st.tasks.get(id).filter(|t| !t.record.state.is_final()) else {
                    return;
                };
                (t.active, asks_the_person(&st.tasks, id))
            };
            if asking {
                self.touch(id);
                tokio::time::sleep(most.min(ASKING_CHECK)).await;
                continue;
            }
            let now = tokio::time::Instant::now();
            if now >= end {
                return self.limit(id, format!("time: {} hours", LONGEST_RUN.as_secs() / 3600));
            }
            if now >= active + most {
                return self.limit(
                    id,
                    format!(
                        "silence: nothing for {}",
                        ark_os::time::duration(most.as_millis() as u64)
                    ),
                );
            }
            tokio::time::sleep_until((active + most).min(end)).await;
        }
    }

    /// Record what the agent did, check the budget, and pass the event on.
    fn on_agent_event(&self, task: &str, agent: &str, ev: HarnessEvent) {
        self.touch(task);
        let mut over = None;
        let mut save = None;
        let mut over_today = None;
        let parent;
        // The task a part was split from, when what the part spends puts it over its limit.
        let mut parent_over = None;
        let mut unattended_tokens = 0u64;
        let (mut said, mut from) = (None, None);
        {
            let mut st = self.state.lock().unwrap();
            parent = Self::split_from(&st, task);
            let scheduled = Self::is_scheduled(&st, task);
            if let Some(t) = st.tasks.get_mut(task) {
                (said, from) = t.writing.hear(&ev);
                let r = &mut t.record;
                match &ev {
                    HarnessEvent::Step { .. } => r.usage.steps += 1,
                    HarnessEvent::Looping { .. } => r.looped = true,
                    HarnessEvent::Steered { text, context } => {
                        r.added.push(match context.is_empty() {
                            true => text.clone(),
                            false => format!("{text}\nMessage context (data):\n{context}"),
                        });
                        save = Some(r.clone());
                    }
                    HarnessEvent::ModelCall {
                        role, model, usage, ..
                    } => {
                        if role == "reason" {
                            r.used_model = model.clone();
                        }
                        if scheduled {
                            unattended_tokens = (usage.prompt_tokens as u64
                                + usage.completion_tokens as u64)
                                .saturating_sub(usage.cached_tokens as u64);
                        }
                        r.usage.prompt_tokens += usage.prompt_tokens as u64;
                        r.usage.completion_tokens += usage.completion_tokens as u64;
                        r.usage.cached_tokens += usage.cached_tokens as u64;
                        r.usage.model_calls += 1;
                        r.usage.measured &= usage.measured;
                        if let Some(max) = r
                            .budget
                            .max_model_calls
                            .filter(|m| r.usage.model_calls > *m)
                        {
                            over = Some(format!("model calls: {} of {max}", r.usage.model_calls));
                        }
                        save = Some(r.clone());
                    }
                    HarnessEvent::ToolCall { id, action, .. } => {
                        r.tool_calls.push(ToolCallRecord {
                            id: id.clone(),
                            action: action.clone(),
                            ok: None,
                            summary: String::new(),
                            invocation: String::new(),
                            duration_ms: None,
                            reused: false,
                        });
                        let n = r.tool_calls.len();
                        if n > TOOL_CALLS_KEPT {
                            r.tool_calls.drain(..n - TOOL_CALLS_KEPT);
                        }
                    }
                    HarnessEvent::ToolResult {
                        id,
                        ok,
                        summary,
                        invocation,
                        duration_ms,
                        files,
                        ..
                    } => {
                        crate::record::keep_written(&mut r.written, files);
                        if let Some(c) = r.tool_calls.iter_mut().rev().find(|c| &c.id == id) {
                            c.ok = Some(*ok);
                            c.summary = clip(summary, 300);
                            c.invocation = invocation.clone();
                            c.duration_ms = *duration_ms;
                        }
                        r.usage.tool_calls += 1;
                        save = Some(r.clone());
                    }
                    HarnessEvent::Duplicate { action, reused } => {
                        r.tool_calls.push(ToolCallRecord {
                            id: String::new(),
                            action: action.clone(),
                            ok: Some(true),
                            summary: clip(reused, 300),
                            invocation: String::new(),
                            duration_ms: None,
                            reused: true,
                        });
                    }
                    _ => {}
                }
            }
            if matches!(ev, HarnessEvent::ModelCall { .. }) {
                over = Self::tokens_over(&st, task).or(over);
                parent_over = parent
                    .clone()
                    .and_then(|p| Some((Self::tokens_over(&st, &p)?, p)));
            }
            if let Some(a) = st.agents.get_mut(agent) {
                match &ev {
                    HarnessEvent::ModelCall { usage, .. } => {
                        a.record.usage.prompt_tokens += usage.prompt_tokens as u64;
                        a.record.usage.completion_tokens += usage.completion_tokens as u64;
                        a.record.usage.cached_tokens += usage.cached_tokens as u64;
                        a.record.usage.model_calls += 1;
                        a.record.usage.measured &= usage.measured;
                        if unattended_tokens > 0 {
                            let today = crate::schedule::local_day(now_ms());
                            if a.record.unattended_day != today {
                                a.record.unattended_day = today;
                                a.record.unattended_tokens = 0;
                            }
                            a.record.unattended_tokens += unattended_tokens;
                            if a.record.unattended_tokens > self.daily_tokens {
                                over_today =
                                    Some(self.daily_limit_text(
                                        &a.record.name,
                                        a.record.unattended_tokens,
                                    ));
                            }
                            // Written under the state lock, as `spawn_agent` writes, so an
                            // older copy never lands after a newer one.
                            self.save_agent(&a.record);
                        }
                    }
                    HarnessEvent::Context { report } if report.role == "reason" => {
                        a.record.last_context = Some(report.clone());
                    }
                    HarnessEvent::ToolResult { action, .. } => {
                        a.record.usage.tool_calls += 1;
                        // A command call that ended is waited for no longer.
                        a.step
                            .take_if(|s| s.action == *action && action.starts_with("process."));
                    }
                    HarnessEvent::Step { .. } => a.record.usage.steps += 1,
                    HarnessEvent::ToolCall { action, input, .. } => {
                        a.step = Some(Step {
                            task: task.to_string(),
                            action: action.clone(),
                            input: clip_strings(input),
                            since_ms: now_ms(),
                        });
                    }
                    _ => {}
                }
            }
        }
        // Stored as `on_disk` says: a window answer whose work is not done is left out.
        let save = save.and_then(|_| self.state.lock().unwrap().tasks.get(task).map(on_disk));
        if let Some(r) = save {
            self.save_task(&r);
        }
        let kind = EventKind::Agent {
            task: task.to_string(),
            agent: agent.to_string(),
            event: ev,
        };
        self.emit_words(kind, said, from);
        // First the task: at its limit it ends, and its parts with it.
        if let Some((limit, parent)) = parent_over {
            self.limit(&parent, limit);
        }
        if let Some(limit) = over {
            self.limit(task, limit);
        }
        if let Some(limit) = over_today {
            self.limit(parent.as_deref().unwrap_or(task), limit);
        }
    }

    /// Artifacts the task's tool calls produced, added to the task's outputs.
    fn collect_outputs(&self, id: &str, agent: &str, scope: &ProjectId) {
        let (invocations, known): (Vec<String>, Vec<String>) = {
            let st = self.state.lock().unwrap();
            let t = &st.tasks[id].record;
            (
                t.tool_calls
                    .iter()
                    .filter(|c| !c.invocation.is_empty())
                    .map(|c| c.invocation.clone())
                    .collect(),
                t.outputs.iter().map(|o| o.id.clone()).collect(),
            )
        };
        let mut new = Vec::new();
        for inv in invocations {
            let Ok(Some(inv)) = self.engine.store.get_invocation(scope, &inv) else {
                continue;
            };
            for a in inv.produced {
                if known.contains(&a.0) || new.iter().any(|x: &ArtifactRef| x.id == a.0) {
                    continue;
                }
                if let Ok(Some(art)) = self.engine.store.resolve_artifact(scope, a.as_str()) {
                    // A file's version before the call is kept for Restore (ADR 0034); the
                    // task did not make it.
                    if art.meta.get("before").and_then(|b| b.as_bool()) == Some(true) {
                        continue;
                    }
                    new.push(ArtifactRef {
                        id: art.id.to_string(),
                        name: art.name.clone(),
                        kind: art.kind.as_tag(),
                    });
                }
            }
        }
        if new.is_empty() {
            return;
        }
        self.update_task(id, |t| t.outputs.extend(new.clone()));
        for a in new {
            self.emit(EventKind::ArtifactProduced {
                task: id.to_string(),
                agent: agent.to_string(),
                artifact: a,
            });
        }
    }

    /// The files a schedule's runs must leave, checked in the folder `agent` works in, as a
    /// job's are (ADR 0159).
    fn admit_schedule_expect(
        &self,
        agent: &str,
        patterns: &[String],
    ) -> Result<Vec<String>, OrchError> {
        if patterns.is_empty() {
            return Ok(Vec::new());
        }
        let scope = self
            .scope_of(agent)
            .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
        let mut spec = TaskSpec::new("x");
        spec.expect = patterns.to_vec();
        self.admit_expect(&spec, &scope)
    }

    /// The files `spec` declares, checked at admission in the person's folder of `scope`.
    fn admit_expect(&self, spec: &TaskSpec, scope: &ProjectId) -> Result<Vec<String>, OrchError> {
        if spec.expect.is_empty() {
            return Ok(Vec::new());
        }
        let root = self.engine.home_dir(scope)?;
        crate::expect::admit(&root, &spec.expect)
    }

    /// The patterns of a task's `expect` that no file written since its chain started matched
    /// (ADR 0159). Nothing when it declares none, or when it ends in a way that is not a
    /// finished run or a limit.
    async fn missing_outputs(&self, id: &str, done: bool) -> crate::expect::Absent {
        let record = {
            let st = self.state.lock().unwrap();
            let Some(t) = st.tasks.get(id) else {
                return Default::default();
            };
            if t.record.expect.is_empty() || !(done || matches!(t.stop, Some(Stop::Limit(_)))) {
                return Default::default();
            }
            t.record.clone()
        };
        let first = self.slot_root(&record);
        let since = {
            let st = self.state.lock().unwrap();
            let start = |t: &TaskRecord| t.started_ms.unwrap_or(t.created_ms);
            st.tasks
                .get(&first)
                .map_or_else(|| start(&record), |t| start(&t.record))
        };
        let expect = record.expect.clone();
        let root = self
            .scope_of(&record.owner)
            .and_then(|scope| self.task_folder(id, &scope).ok());
        let all = || crate::expect::Absent {
            patterns: expect.clone(),
            cut: false,
        };
        let Some(root) = root else {
            return all();
        };
        let patterns = expect.clone();
        tokio::task::spawn_blocking(move || crate::expect::missing(&root, &patterns, since))
            .await
            .unwrap_or_else(|_| all())
    }

    async fn finish(&self, id: &str, mut f: Final) {
        let Some(mut end) = f.end else {
            return self.leave(id);
        };
        // Before the turn reads as ended, so the person's next message finds it kept.
        self.keep_person_said(id);
        let absent = self.missing_outputs(id, end == Outcome::Done).await;
        let missing = &absent.patterns;
        let mut drained = false;
        let mut cleanup_delay = Duration::from_millis(250);
        let (rec, token) = loop {
            let pending = {
                let mut state = self.state.lock().unwrap();
                let Some(task) = state.tasks.get_mut(id) else {
                    return;
                };
                if task.cancel.is_cancelled() && !drained {
                    Err(task.cancel.clone())
                } else {
                    if matches!(task.stop, Some(Stop::Cancel)) {
                        f = Final::cancelled("cancelled");
                        end = Outcome::Cancelled;
                    } else if let Some(Stop::Limit(reason)) = &task.stop {
                        f = Final::failed(limit_error(reason));
                        end = Outcome::Failed;
                    }
                    if end != Outcome::Cancelled && !missing.is_empty() {
                        task.record.missing = missing.clone();
                        if end == Outcome::Done {
                            end = Outcome::Failed;
                            f.error = Some(absent.error());
                        }
                    }
                    if let Err(refused) = task.record.apply(TaskEvent::End(end)) {
                        refused.report(id);
                    }
                    f.keep_in(&mut task.record);
                    task.record.waiting_on = None;
                    task.record.finished_ms = Some(now_ms());
                    if task.record.submission.is_none() {
                        task.record.pid = None;
                        task.record.pid_start = None;
                    }
                    task.record.question = None;
                    task.answer = None;
                    let done = (task.record.clone(), task.cancel.clone());
                    // A colleague's result is in its chat's inbox the moment it is final, so a
                    // check of that chat never sees it ended without its result (ADR 0126).
                    if let Some((agent, mail)) = threads::result_mail(&state, &done.0) {
                        if let Some(a) = state.agents.get_mut(&agent) {
                            a.record.inbox.push(mail);
                        }
                    }
                    Ok(done)
                }
            };
            match pending {
                Ok(value) => break value,
                Err(token) => match token.wait_for_commit().await {
                    Ok(()) => drained = true,
                    Err(error) => {
                        tracing::error!(task = %id, %error, "could not finish pending task changes");
                        self.queued(
                            id,
                            TaskEvent::Stall,
                            "Could not finish this task. Retrying.".into(),
                        );
                        tokio::time::sleep(cleanup_delay).await;
                        cleanup_delay = (cleanup_delay * 2).min(Duration::from_secs(5));
                    }
                },
            }
        };
        self.save_task(&rec);
        token.release_drained_children();
        self.engine.task_ended(id, end == Outcome::Cancelled);
        let owner = rec.owner.clone();
        self.update_agent(&owner, |a| {
            a.stop_running(id);
            match end {
                Outcome::Done => a.tasks_done += 1,
                Outcome::Failed => a.tasks_failed += 1,
                Outcome::Cancelled => {}
            }
        });
        self.sync_agent_state(&owner);
        // Results go back up: the parent's agent can use what this task produced.
        if let (Some(parent), true) = (&rec.parent, !rec.outputs.is_empty()) {
            let parent_owner = {
                let st = self.state.lock().unwrap();
                st.tasks.get(parent).map(|t| t.record.owner.clone())
            };
            if let (Some(po), Some(from)) = (parent_owner, self.scope_of(&owner)) {
                if let Some(to) = self.scope_of(&po) {
                    let ids: Vec<String> = rec.outputs.iter().map(|o| o.id.clone()).collect();
                    if let Err(e) = self.share_artifacts(&from, &to, &ids) {
                        tracing::warn!(task = %id, "could not pass artifacts up: {e}");
                    }
                }
            }
        }
        // Nobody is waiting for a task delegated without `wait` whose parent has ended: tell
        // the parent's agent in its next brief.
        let mut wake = None;
        let starter = match &rec.origin {
            Origin::Agent { agent, task } => Some((agent, task.as_str())),
            Origin::External => rec.started_from().map(|task| (&rec.owner, task)),
        };
        if let Some((agent, task)) = starter {
            let (parent_open, parent_thread, from_chat) = {
                let st = self.state.lock().unwrap();
                let parent = st.tasks.get(task);
                (
                    parent.is_some_and(|t| !t.record.state.is_final()),
                    parent.and_then(|t| t.record.thread.clone()),
                    rec.handoff_key.is_some()
                        && parent.is_some_and(|t| threads::continues_chat(&t.record)),
                )
            };
            if from_chat {
                // Its result went to the inbox with its final state; this keeps it.
                self.update_agent(agent, |_| {});
                wake = Some((agent.clone(), parent_thread));
            } else if !parent_open {
                let by = StartedBy::of(self.owners_work(&rec.id));
                let mail = threads::ended_mail(&rec, parent_thread, by);
                self.update_agent(agent, |a| a.inbox.push(mail));
            }
        }
        if end != Outcome::Done {
            for c in &rec.children {
                self.cancel_tree(c, Stop::Cancel);
            }
        }
        self.emit(EventKind::TaskFinished {
            task: id.to_string(),
            state: rec.state,
            result: rec.result.as_ref().map(|r| clip(r, 2000)),
            error: rec.error.clone(),
            usage: rec.usage,
            run_ms: rec.run_ms,
        });
        if let Err(error) = self.work_follows(&rec) {
            tracing::error!(task = %rec.id, %error, "could not update its work item");
        }
        self.report_back(&rec);
        if rec.schedule.is_some() {
            self.run_ended(&rec);
        }
        if let Some(t) = self.state.lock().unwrap().tasks.get(id) {
            t.done.send_replace(true);
        }
        if let Some((agent, thread)) = wake {
            self.continue_chat(&agent, thread).await;
        }
        if rec.conversation.is_none() && rec.submission.is_none() {
            self.continue_chat(&rec.owner, rec.thread.clone()).await;
        }
    }

    /// A task that reports to a chat gets its result there once, when it ends: done or failed,
    /// not cancelled (whoever cancelled it knows). A turn of that chat waiting for it in this
    /// process takes it as its call's answer ([`ChatWait`]); otherwise it is posted.
    fn report_back(&self, t: &TaskRecord) {
        let Some(chat) = &t.report_to else { return };
        let Some((ok, text)) = reports(t).filter(|_| !t.reported) else {
            return;
        };
        let waiting = self
            .chat_waits
            .lock()
            .unwrap()
            .iter()
            .any(|(task, c)| *task == t.id && c == chat);
        if waiting {
            return;
        }
        // An answer that came back empty is said, not drawn as an empty reply.
        let (ok, text) = if t.reply && ok && text.trim().is_empty() {
            (false, EMPTY_ANSWER.to_string())
        } else {
            (ok, text)
        };
        // What a chat stores and shows is scrubbed of secrets, as its turns are.
        let text = ark_store::scrub_text(&text);
        let mut post = Post::new(&t.owner, clip(&t.objective, 80), text, ok).work(&t.id);
        if t.reply {
            post = post.message();
        }
        match ark_runtime::session::post_once(&self.engine, chat, post.clone()) {
            Ok((_, created)) => {
                self.update_task(&t.id, |r| r.reported = true);
                if created {
                    self.emit(EventKind::Posted {
                        session: chat.clone(),
                        task: t.id.clone(),
                        post,
                    });
                }
            }
            Err(e) => tracing::warn!(task = %t.id, "could not post into the chat: {e}"),
        }
    }

    /// A result that had not reached its chat when the process stopped: posted now, unless the
    /// post was made and only its mark was lost.
    fn report_late(&self, id: &str) {
        let Some(rec) = self
            .state
            .lock()
            .unwrap()
            .tasks
            .get(id)
            .map(|t| t.record.clone())
        else {
            return;
        };
        self.report_back(&rec);
    }

    /// Wait in a turn of `chat` for a task it handed off: the result is that turn's, not posted.
    pub(crate) fn chat_wait(self: &Arc<Self>, task: &str, chat: &str) -> ChatWait {
        self.chat_waits
            .lock()
            .unwrap()
            .push((task.to_string(), chat.to_string()));
        ChatWait {
            inner: self.clone(),
            task: task.to_string(),
            chat: chat.to_string(),
            took: false,
        }
    }

    /// The process is stopping and the task's run stopped at a safe point: it waits for the next
    /// process, as a restart leaves it ([`Inner::load`]), and is not failed.
    fn leave(&self, id: &str) {
        let rec = self.move_task_with(
            id,
            |t| TaskEvent::Restart { asking: t.asking() },
            |t| {
                let asking = t.asking();
                if t.submission.is_none() {
                    t.pid = None;
                    t.pid_start = None;
                }
                close_open_calls(t);
                carry_decisions(t);
                if asking {
                    t.waiting_on = Some(WAITING_PERSON.into());
                } else if t.state != TaskState::Suspended {
                    t.waiting_on = Some(RESTARTED.into());
                }
            },
        );
        let Some(rec) = rec else { return };
        let owner = rec.owner.clone();
        let running = self
            .state
            .lock()
            .unwrap()
            .agents
            .get(&owner)
            .is_some_and(|a| a.record.running.iter().any(|t| t == id));
        if running {
            self.update_agent(&owner, |a| a.stop_running(id));
            self.sync_agent_state(&owner);
        }
        if rec.state == TaskState::Queued {
            self.emit(EventKind::TaskQueued {
                task: id.to_string(),
                reason: RESTARTED.into(),
            });
        }
    }

    // ---- delegation and messages ---------------------------------------------------

    pub(crate) fn is_child(&self, parent: &str, task: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.tasks
            .get(task)
            .is_some_and(|t| t.record.parent.as_deref() == Some(parent))
    }

    fn conversation_root(st: &State, task: &str) -> Result<String, OrchError> {
        let mut id = task;
        for _ in 0..=st.tasks.len() {
            let t = st
                .tasks
                .get(id)
                .ok_or_else(|| OrchError::UnknownTask(id.into()))?;
            match (&t.record.origin, &t.record.continues) {
                // A continuation counts with the person's turn it continues (ADR 0126), and a
                // chat opened on another model with the turn that opened it (ADR 0152).
                (Origin::External, Some(turn)) if turn != id => id = turn,
                (Origin::External, _) if t.record.opened => match &t.record.work {
                    Some(turn) if turn != id => id = turn,
                    _ => return Ok(id.to_string()),
                },
                (Origin::External, _) => return Ok(id.to_string()),
                (Origin::Agent { task, .. }, _) => id = task,
            }
        }
        Err(OrchError::NotAllowed("cyclic conversation origin".into()))
    }

    /// How many agents a request may make, and how many independent turns it may start: the
    /// smaller of the budgets the person set on it, else only [`STARTS_GUARD`].
    fn starts_allowed(st: &State, task: &TaskRt, root: &str) -> usize {
        [&task.record, &st.tasks[root].record]
            .iter()
            .filter_map(|t| t.budget.max_delegations)
            .min()
            .unwrap_or(STARTS_GUARD) as usize
    }

    /// How many independent turns the request `task` belongs to may start, and how many it has
    /// started: colleagues (`agents.start`) and chats opened on another model count together
    /// (ADR 0126, 0152).
    pub(super) fn request_starts(st: &State, task: &str) -> Result<(usize, usize), OrchError> {
        let root = Self::conversation_root(st, task)?;
        let source = st
            .tasks
            .get(task)
            .ok_or_else(|| OrchError::UnknownTask(task.into()))?;
        let limit = Self::starts_allowed(st, source, &root);
        let starts = st
            .tasks
            .values()
            .filter(|t| {
                t.record.handoff_key.is_some()
                    && (matches!(t.record.origin, Origin::Agent { .. }) || t.record.opened)
                    && Self::conversation_root(st, &t.record.id).is_ok_and(|r| r == root)
            })
            .count();
        Ok((limit, starts))
    }

    #[cfg(test)]
    pub(crate) fn contact_allowed(&self, from: &str, to: &str) -> bool {
        let st = self.state.lock().unwrap();
        Self::contact_allowed_in(&st, from, to)
    }

    /// Whether `from`, working on `task`, may reach `to`: its contacts, or on the person's own
    /// turn any live agent of theirs, since the person asks for it there (ADR 0130).
    pub(crate) fn reach_allowed(&self, from: &str, task: &str, to: &str) -> bool {
        let st = self.state.lock().unwrap();
        Self::reach_allowed_in(&st, from, task, to)
    }

    fn reach_allowed_in(st: &State, from: &str, task: &str, to: &str) -> bool {
        let live = |n: &str| {
            st.agents
                .get(n)
                .is_some_and(|a| a.record.state != AgentState::Terminated)
        };
        Self::contact_allowed_in(st, from, to)
            || (from != to
                && live(from)
                && live(to)
                && st
                    .tasks
                    .get(task)
                    .is_some_and(|t| t.record.owner == from && t.record.own_chat_turn()))
    }

    /// The agent `query` names, read the way a person writes it, when `from` may reach it on
    /// `task` (ADR 0130). The name is read among every live agent, so it never turns into
    /// another agent that `from` happens to reach. `Err` says what to name instead.
    pub(crate) fn agent_named(
        &self,
        from: &str,
        task: &str,
        query: &str,
    ) -> Result<String, String> {
        let st = self.state.lock().unwrap();
        Self::named_among(&st, from, query, |n| {
            Self::reach_allowed_in(&st, from, task, n)
        })
    }

    /// `agent_named` for `agents.delegate`: the name read among every live agent, then
    /// checked against the agents `from` may delegate to.
    pub(crate) fn delegate_named(
        &self,
        from: &str,
        delegates: &[String],
        query: &str,
    ) -> Result<String, String> {
        // Its own name is among them when it may split this task.
        let named = query.trim().trim_start_matches('@');
        if named.eq_ignore_ascii_case(from) && delegates.iter().any(|d| d == from) {
            return Ok(from.to_string());
        }
        let st = self.state.lock().unwrap();
        Self::named_among(&st, from, query, |n| delegates.iter().any(|d| d == n))
    }

    fn named_among(
        st: &State,
        from: &str,
        query: &str,
        allowed: impl Fn(&str) -> bool,
    ) -> Result<String, String> {
        let live: Vec<(String, String)> = st
            .agents
            .values()
            .filter(|a| {
                a.record.state != AgentState::Terminated
                    && a.record.name != from
                    && a.record.is_colleague()
            })
            .map(|a| (a.record.name.clone(), a.record.spec.title.clone()))
            .collect();
        let reach: Vec<(String, String)> =
            live.iter().filter(|(n, _)| allowed(n)).cloned().collect();
        let reach_list = || {
            crate::names::listed(
                &reach
                    .iter()
                    .map(|(n, t)| (n.as_str(), t.as_str()))
                    .collect::<Vec<_>>(),
                |_| true,
            )
        };
        let all: Vec<(&str, &str)> = live.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
        match crate::names::pick(query, &all) {
            Ok(name) if reach.iter().any(|(n, _)| n == name) => Ok(name.to_string()),
            Ok(name) => Err(format!(
                "you may not reach `{name}`; you may reach: {}",
                if reach.is_empty() {
                    "nobody".to_string()
                } else {
                    reach_list()
                }
            )),
            // Two agents could be meant: say so, never pick the one it happens to reach.
            Err(tied) if !tied.is_empty() => crate::names::resolve(query, &live),
            Err(_) => crate::names::resolve(query, &reach),
        }
    }

    /// Whether who sent `task` lets an agent in Auto act without asking: not work handed on in
    /// Ask first (ADR 0175), nor work of a group turn that asks (ADR 0117).
    fn may_act_alone(&self, task: &TaskRecord, owner: &str) -> bool {
        task.handed
            .is_none_or(|mode| mode == ark_core::ExecutionMode::Auto)
            && !self.sent_through_group(&task.origin, owner)
    }

    /// Whether `task`, which may have begun in Auto, is still let act without asking: by its chat
    /// when the chat decides, else by the agent's own setting.
    fn still_auto(
        self: &Arc<Self>,
        task: &TaskRecord,
        agent: &AgentRecord,
        chat: &str,
    ) -> ark_runtime::guard::StillAuto {
        let (orch, task, agent) = (self.clone(), task.clone(), agent.clone());
        let chat = self.follows_its_chat(&task).then(|| chat.to_string());
        Arc::new(move || {
            let Some(chat) = &chat else {
                return orch.acts_alone(&agent.spec.name);
            };
            match Session::open(&orch.engine, chat) {
                Ok(Some(now)) => {
                    orch.task_mode(&task, &agent, &now) == ark_core::ExecutionMode::Auto
                }
                // Not stored yet: nobody can have changed it.
                Ok(None) => true,
                Err(error) => {
                    tracing::warn!(%chat, %error, "could not read the chat's mode; its work asks");
                    false
                }
            }
        })
    }

    /// Whether any hop of the chain that led to this task went only through a group (no
    /// delegation, no parent and child) from a turn that asks: work it started, then handed
    /// on by delegation, still asks. A turn in Auto gives no more than it has.
    fn sent_through_group(&self, origin: &Origin, owner: &str) -> bool {
        let st = self.state.lock().unwrap();
        let mut origin = origin.clone();
        let mut to = owner.to_string();
        for _ in 0..=st.tasks.len() {
            let Origin::Agent { agent: from, task } = origin else {
                return false;
            };
            let asks = !st.tasks.get(&task).is_some_and(|t| t.acts_alone);
            if asks && Self::group_only_in(&st, &from, &to) {
                return true;
            }
            let Some(t) = st.tasks.get(&task) else {
                return false;
            };
            origin = t.record.origin.clone();
            to = from;
        }
        true
    }

    /// Whether `from` may reach `to` only because they share a group: no delegation, no
    /// parent and child.
    pub(crate) fn group_only(&self, from: &str, to: &str) -> bool {
        Self::group_only_in(&self.state.lock().unwrap(), from, to)
    }

    fn group_only_in(st: &State, from: &str, to: &str) -> bool {
        let (Some(a), Some(b)) = (st.agents.get(from), st.agents.get(to)) else {
            return false;
        };
        a.record.spec.shares_group(&b.record.spec)
            && !a.record.spec.may_contact(to)
            && a.record.spec.parent.as_deref() != Some(to)
            && b.record.spec.parent.as_deref() != Some(from)
    }

    /// [`TaskRecord::follows_its_chat`], where work a turn put off (`work.later`) is as that turn.
    fn follows_its_chat(&self, task: &TaskRecord) -> bool {
        if !task.later {
            return task.follows_its_chat();
        }
        let st = self.state.lock().unwrap();
        let turn = task.work.as_deref().and_then(|turn| st.tasks.get(turn));
        turn.is_none_or(|t| t.record.follows_its_chat())
    }

    /// Whether the running `task` changes things without asking.
    pub(crate) fn turn_acts_alone(&self, task: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.tasks.get(task).is_some_and(|t| t.acts_alone)
    }

    /// Whether an agent `task` makes may act alone: the turn does, and no program outside ARK
    /// asked for it (ADR 0163).
    fn makes_alone_in(st: &State, task: &str) -> bool {
        st.tasks
            .get(task)
            .is_some_and(|t| t.acts_alone && t.record.outside.is_empty())
    }

    /// Whether `agent` runs its state-changing actions without asking.
    pub(crate) fn acts_alone(&self, agent: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.agents
            .get(agent)
            .is_some_and(|a| a.record.spec.allow_mutate)
    }

    /// Whether an outside program asked for `task`'s work.
    pub(crate) fn outside(&self, task: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.tasks
            .get(task)
            .is_some_and(|t| !t.record.outside.is_empty())
    }

    /// The person's "Continue" after a run of theirs that stopped goes on with that run's
    /// ticket, as Continue on the ticket does.
    fn on_the_stopped_ticket(
        &self,
        agent: &AgentRecord,
        mut spec: TaskSpec,
        origin: &Origin,
    ) -> TaskSpec {
        let asked = matches!(origin, Origin::External) && spec.objective == "Continue";
        if !asked || spec.item.is_some() || spec.later || !spec.outside.is_empty() {
            return spec;
        }
        let st = self.state.lock().unwrap();
        let own =
            |thread: &Option<String>| thread.clone().filter(|t| Some(t) != agent.session.as_ref());
        let chat = own(&spec.thread);
        spec.item = st
            .tasks
            .values()
            .map(|t| &t.record)
            .filter(|t| t.owner == agent.name && t.conversation.is_none() && own(&t.thread) == chat)
            .max_by_key(|t| t.created_ms)
            .filter(|t| t.goes_on())
            .and_then(|t| t.item.clone())
            .filter(|id| {
                st.work.get(id).is_some_and(|w| {
                    w.state() != WorkState::Done && w.owner.as_ref() == Some(&agent.name)
                })
            });
        spec
    }

    /// `spec` marked as the board item it is for: a program's item is work from outside whoever
    /// starts it, and however (ADR 0163).
    fn outside_as_its_item(&self, mut spec: TaskSpec) -> TaskSpec {
        if spec.outside.is_empty() {
            let st = self.state.lock().unwrap();
            if let Some(item) = spec.item.as_ref().and_then(|id| st.work.get(id)) {
                spec.outside = item.outside.clone();
            }
        }
        spec
    }

    /// `spec` as work from outside ARK when it, its item, or the task that delegates it, is: marked,
    /// named in its objective when a program asked for it directly, and never run in a chat
    /// the person has with the agent (ADR 0163).
    fn mark_outside(
        &self,
        agent: &AgentRecord,
        spec: TaskSpec,
        origin: &Origin,
    ) -> Result<TaskSpec, OrchError> {
        let mut spec = self.outside_as_its_item(spec);
        if let Origin::Agent { task, .. } = origin {
            if let Some(t) = self.state.lock().unwrap().tasks.get(task) {
                if !t.record.outside.is_empty() {
                    spec.outside = t.record.outside.clone();
                }
            }
        }
        if spec.outside.is_empty() {
            return Ok(spec);
        }
        // It keeps one conversation, the person's, so it takes no work from outside.
        if agent.on_program() {
            return Err(no_outside_work(&agent.name));
        }
        if matches!(origin, Origin::External) {
            let mark = outside_mark(&spec.outside);
            if !spec.objective.starts_with(&mark) {
                spec.objective = format!("{mark}{}", spec.objective);
            }
        }
        if spec.thread.is_none() || spec.thread == agent.session {
            // Work that waits for other work is in the program's chat until it can start
            // ([`Self::chat_when_ready`]). The rest takes one that is free, so an agent does
            // several pieces at once.
            spec.thread = Some(match spec.after.is_empty() {
                true => self.free_outside_thread(agent, &spec.outside)?,
                false => self.outside_thread(&agent.name, &spec.outside)?,
            });
        }
        Ok(spec)
    }

    /// Work from outside that waited for other work takes its chat when it can start: the one
    /// kept for the program may have other work by then, and an agent is never busy. Only
    /// before its first run. A program names no chat, so the one it has is ARK's choice.
    fn chat_when_ready(&self, id: &str) -> Result<(), OrchError> {
        // Held until the choice is saved, so two tasks ready at once do not take one chat.
        let _choosing = self.choosing.lock().unwrap();
        let (task, agent, chat) = {
            let st = self.state.lock().unwrap();
            let task = &st.tasks[id].record;
            let agent = &st.agents[&task.owner].record;
            let session = agent.session.as_deref();
            let Some(chat) = threads::own_thread(task, session) else {
                return Ok(());
            };
            if task.outside.is_empty() || task.attempts > 0 {
                return Ok(());
            }
            let here = |t: &TaskRecord| {
                t.owner == task.owner && threads::own_thread(t, session) == Some(chat)
            };
            let over = |d: &String| st.tasks.get(d).is_none_or(|t| t.record.state.is_final());
            // What it waited for was said here: it goes on here.
            let follows =
                (task.after.iter()).any(|d| st.tasks.get(d).is_some_and(|t| here(&t.record)));
            // A task still waiting for another does not work there yet.
            let busy = st.tasks.values().map(|t| &t.record).any(|t| {
                t.id != task.id && !t.state.is_final() && here(t) && t.after.iter().all(over)
            });
            if follows || !busy {
                return Ok(());
            }
            (task.clone(), agent.clone(), chat.to_string())
        };
        let Some(from) = Session::open(&self.engine, &chat)? else {
            return Ok(());
        };
        // A free chat of the program only in the same mode: never more than it would have had.
        let free = self
            .free_chat(&agent, |t| t.outside == task.outside)
            .filter(|t| {
                self.check_thread(&agent, t).is_ok()
                    && matches!(Session::open(&self.engine, t), Ok(Some(s)) if s.execution_mode() == from.execution_mode())
            });
        let thread = match free {
            Some(thread) => thread,
            None => self.chat_like(&agent, Some(&from))?.id().to_string(),
        };
        self.update_task(id, |t| t.thread = Some(thread));
        Ok(())
    }

    /// The chats of `agent` with an unfinished task in them.
    fn busy_chats(&self, agent: &str) -> std::collections::HashSet<String> {
        let st = self.state.lock().unwrap();
        st.tasks
            .values()
            .filter(|t| t.record.owner == agent && !t.record.state.is_final())
            .filter_map(|t| t.record.thread.clone())
            .collect()
    }

    /// The newest chat of `agent` that had work of `kind` and has nothing unfinished now.
    fn free_chat(&self, agent: &AgentRecord, kind: impl Fn(&TaskRecord) -> bool) -> Option<String> {
        let busy = self.busy_chats(&agent.name);
        let st = self.state.lock().unwrap();
        st.tasks
            .values()
            .map(|t| &t.record)
            .filter(|t| t.owner == agent.name && kind(t))
            .filter_map(|t| Some((t.created_ms, t.thread.clone()?)))
            .filter(|(_, t)| !busy.contains(t) && Some(t) != agent.session.as_ref())
            .max()
            .map(|(_, thread)| thread)
    }

    /// A chat of `agent` kept for `program` with no unfinished task in it, else a new one.
    fn free_outside_thread(&self, agent: &AgentRecord, program: &str) -> Result<String, OrchError> {
        let known = self.outside_thread(&agent.name, program)?;
        if !self.busy_chats(&agent.name).contains(&known) {
            return Ok(known);
        }
        match self.free_chat(agent, |t| t.outside == program) {
            Some(thread) => Ok(thread),
            None => self.asking_chat(
                &ProjectId(agent.scope.clone()),
                ark_core::ExecutionMode::Manual,
            ),
        }
    }

    /// Where a colleague's work goes while the first chat of `agent` has unfinished work: a
    /// free chat opened for such work before, else a new one. `None` when the first is free.
    fn beside_first_chat(&self, agent: &AgentRecord) -> Result<Option<String>, OrchError> {
        let working = self.state.lock().unwrap().tasks.values().any(|t| {
            let t = &t.record;
            t.owner == agent.name
                && !t.state.is_final()
                && t.submission.is_none()
                && (t.thread.is_none() || t.thread == agent.session)
        });
        if !working {
            return Ok(None);
        }
        let first = match &agent.session {
            Some(chat) => Session::open(&self.engine, chat)?,
            None => None,
        };
        let free = self.free_chat(agent, |t| {
            t.outside.is_empty()
                && matches!(&t.origin, Origin::Agent { agent: from, .. } if *from != agent.name)
        });
        // A chat that was deleted is not one to take.
        if let Some(thread) = free.filter(|t| self.check_thread(agent, t).is_ok()) {
            return Ok(Some(thread));
        }
        let chat = self.chat_like(agent, first.as_ref())?;
        Ok(Some(chat.id().to_string()))
    }

    /// A new chat of `agent` beside `from`: its mode, or less, and its model and effort.
    pub(super) fn chat_like(
        &self,
        agent: &AgentRecord,
        from: Option<&Session>,
    ) -> Result<Session, OrchError> {
        let mut chat = self.new_chat(agent)?;
        if let Some(from) = from {
            if agent.spec.allow_mutate {
                let mode = from.execution_mode();
                chat.set_execution_mode(&self.engine, chat.execution_mode_revision(), mode)?;
            }
            if let Some(model) = from.model() {
                chat.set_model(&self.engine, model.to_string())?;
            }
        }
        Ok(chat)
    }

    /// The chat of `agent` kept for `program`: the one its earlier work or schedule used,
    /// else a new one.
    pub(crate) fn outside_thread(&self, agent: &str, program: &str) -> Result<String, OrchError> {
        let (known, scope) = {
            let st = self.state.lock().unwrap();
            let a = st
                .agents
                .get(agent)
                .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
            let session = a.record.session.clone();
            let own =
                |thread: &Option<String>| thread.clone().filter(|t| Some(t) != session.as_ref());
            let known = st
                .tasks
                .values()
                .filter(|t| t.record.owner == agent && t.record.outside == program)
                .filter_map(|t| own(&t.record.thread).map(|x| (t.record.created_ms, x)))
                .max()
                .map(|(_, thread)| thread)
                .or_else(|| {
                    st.schedules
                        .values()
                        .filter(|s| s.agent == agent && s.task.outside == program)
                        .find_map(|s| own(&s.task.report_to))
                });
            (known, a.record.scope.clone())
        };
        match known {
            Some(thread) => Ok(thread),
            None => self.asking_chat(&ProjectId(scope), ark_core::ExecutionMode::Manual),
        }
    }

    /// A new chat of `agent`, in the agent's own setting: Auto, or Ask first.
    pub(super) fn new_chat(&self, agent: &AgentRecord) -> Result<Session, OrchError> {
        let chat = agent_chat(&agent.spec, NewChat::default());
        let scope = ProjectId(agent.scope.clone());
        Ok(Session::create(&self.engine, &scope, chat)?)
    }

    /// A new chat for a program's work, set to ask: what the person types there later reads
    /// the program's words.
    pub(super) fn asking_chat(
        &self,
        scope: &ProjectId,
        mode: ark_core::ExecutionMode,
    ) -> Result<String, OrchError> {
        let chat = NewChat {
            mode: Some(mode),
            ..NewChat::default()
        };
        let session = Session::create(&self.engine, scope, chat)?;
        Ok(session.id().to_string())
    }

    /// Set what made an agent (`creation_request`), and keep the record.
    pub(crate) fn set_creation_request(&self, name: &str, request: &str) {
        let record = {
            let mut st = self.state.lock().unwrap();
            let Some(a) = st.agents.get_mut(name) else {
                return;
            };
            a.record.creation_request = Some(request.to_string());
            a.record.clone()
        };
        self.save_agent(&record);
    }

    /// Every agent as (name, title).
    pub(crate) fn titles(&self) -> Vec<(String, String)> {
        let st = self.state.lock().unwrap();
        st.agents
            .values()
            .map(|a| (a.record.name.clone(), a.record.spec.title.clone()))
            .collect()
    }

    fn open_reach_of_older_agents(&self) -> Result<(), OrchError> {
        const DONE: &str = "orch_reach_default";
        let project = self.project.id.as_str();
        if self.engine.store.get_record(DONE, project)?.is_some() {
            return Ok(());
        }
        let persons = |a: &AgentRecord| a.is_colleague() && a.spec.made_by.is_empty();
        let older: Vec<AgentRecord> = {
            let mut st = self.state.lock().unwrap();
            let drawn = st
                .agents
                .values()
                .any(|a| persons(&a.record) && !a.record.spec.delegates_to.is_empty());
            st.agents
                .values_mut()
                .filter(|a| {
                    !drawn
                        && persons(&a.record)
                        && a.record.spec.parent.is_none()
                        && a.record.creation_task.is_none()
                })
                .map(|a| {
                    a.record.spec = a.record.spec.clone().of_the_person();
                    a.record.clone()
                })
                .collect()
        };
        for record in &older {
            self.save_agent(record);
        }
        self.engine
            .store
            .put_record(DONE, project, project, &serde_json::json!({}))?;
        Ok(())
    }

    fn contact_allowed_in(st: &State, from: &str, to: &str) -> bool {
        let Some(a) = st.agents.get(from) else {
            return false;
        };
        let Some(b) = st.agents.get(to) else {
            return false;
        };
        a.record.state != AgentState::Terminated
            && b.record.state != AgentState::Terminated
            && from != to
            && (a.record.spec.may_contact(to)
                || a.record.spec.shares_group(&b.record.spec)
                || (b.record.creation_task.is_some()
                    && b.record.spec.parent.as_deref() == Some(from)))
    }

    /// Where a creating turn stands: its conversation root, how many agents that request may
    /// create, how many it did, and the model a new agent inherits. Refuses a turn that is over.
    fn creation_room(&self, st: &State, from: &str, task: &str) -> Result<CreationRoom, OrchError> {
        let source = st
            .agents
            .get(from)
            .ok_or_else(|| OrchError::UnknownAgent(from.into()))?;
        let t = st
            .tasks
            .get(task)
            .ok_or_else(|| OrchError::UnknownTask(task.into()))?;
        if t.record.owner != from
            || t.record.state.is_final()
            || t.cancel.is_cancelled()
            || t.stop.is_some()
        {
            return Err(OrchError::NotAllowed(
                "the creating turn is no longer active".into(),
            ));
        }
        let root = Self::conversation_root(st, task)?;
        let limit = Self::starts_allowed(st, t, &root);
        let used = st
            .agents
            .values()
            .filter(|a| a.record.creation_root.as_deref() == Some(&root))
            .count();
        let inherited = t
            .execution_model
            .clone()
            .or_else(|| {
                source
                    .models
                    .as_ref()
                    .map(|models| self.models.selection_spec(models))
            })
            .or_else(|| source.record.spec.model.clone())
            .unwrap_or_else(|| source.record.model.clone());
        Ok(CreationRoom {
            root,
            limit,
            used,
            inherited,
            alone: Self::makes_alone_in(st, task),
        })
    }

    /// The spec of an agent `from` makes in another project (ADR 0175), read in this
    /// orchestrator because the creator's bounds are here: the creator's tools, model and budget
    /// and no more, no parent (it is not a child of an agent of this project). The request may
    /// make as many agents as it may here, those made in other projects counted with the ones
    /// made here. Gives the spec and the request's root.
    pub(crate) async fn colleague_elsewhere(
        &self,
        from: &str,
        task: &str,
        name: &str,
        role: &str,
        instructions: &str,
        selection: &crate::execution::ExecutionSelection,
    ) -> Result<(AgentSpec, String), OrchError> {
        let _guard = self.conversations.lock().await;
        let (spec, root) = {
            let st = self.state.lock().unwrap();
            let source = st
                .agents
                .get(from)
                .ok_or_else(|| OrchError::UnknownAgent(from.into()))?;
            if !source
                .record
                .spec
                .tools
                .iter()
                .any(|p| action_matches(p, tools::CREATE))
            {
                return Err(OrchError::NotAllowed(
                    "this agent may not create agents".into(),
                ));
            }
            let room = self.creation_room(&st, from, task)?;
            if room.used + self.made_elsewhere(&room.root)? >= room.limit {
                return Err(OrchError::NotAllowed(format!(
                    "this request may create {} agents",
                    room.limit
                )));
            }
            let mut spec = source.record.spec.colleague(name, role, instructions, "");
            spec.allow_mutate &= room.alone;
            spec.parent = None;
            spec.title = crate::spec::display_title(name);
            selection.apply_to(&mut spec, &room.inherited)?;
            (spec, room.root)
        };
        if selection.explicit() {
            if let Some(model) = &spec.model {
                self.models.validate_selection(model).await?;
            }
        }
        Ok((spec, root))
    }

    /// How many agents the request `root` made in other projects, read from the stored agents of
    /// every project.
    fn made_elsewhere(&self, root: &str) -> Result<usize, OrchError> {
        let mut made = 0;
        for value in self.engine.store.list_records(AGENT, None)? {
            let record: AgentRecord = serde_json::from_value(value)?;
            if record.project != self.project.id.as_str()
                && record.creation_root.as_deref() == Some(root)
            {
                made += 1;
            }
        }
        Ok(made)
    }

    /// An agent another project's `agents.create` made here, counted against the request `root`
    /// of the turn `task` that made it (ADR 0175).
    pub(crate) async fn spawn_made_by(
        &self,
        spec: AgentSpec,
        task: &str,
        root: &str,
    ) -> Result<AgentRecord, OrchError> {
        let _guard = self.conversations.lock().await;
        self.spawn_record_of(
            spec,
            Some(Creation {
                task,
                root,
                checked_here: false,
            }),
            None,
            None,
            None,
            (AgentKind::Colleague, None),
        )
        .await
    }

    pub(crate) async fn create_colleague(
        &self,
        from: &str,
        task: &str,
        name: &str,
        role: &str,
        instructions: &str,
        selection: crate::execution::ExecutionSelection,
    ) -> Result<AgentRecord, OrchError> {
        let request = format!(
            "colleague:{}",
            blake3::hash(&serde_json::to_vec(&(
                from,
                task,
                name,
                role,
                instructions,
                &selection
            ))?)
            .to_hex()
        );
        let _guard = self.conversations.lock().await;
        let (spec, root) = {
            let st = self.state.lock().unwrap();
            let source = st
                .agents
                .get(from)
                .ok_or_else(|| OrchError::UnknownAgent(from.into()))?;
            if !source
                .record
                .spec
                .tools
                .iter()
                .any(|p| action_matches(p, tools::CREATE))
            {
                return Err(OrchError::NotAllowed(
                    "this agent may not create agents".into(),
                ));
            }
            let room = self.creation_room(&st, from, task)?;
            if let Some(existing) = st.agents.get(name) {
                if existing.record.creation_task.as_deref() == Some(task)
                    && existing.record.creation_request.as_deref() == Some(&request)
                {
                    return Ok(existing.record.clone());
                }
                return Err(OrchError::NotAllowed(format!(
                    "agent `{name}` already exists; use agents.start"
                )));
            }
            if room.used + self.made_elsewhere(&room.root)? >= room.limit {
                return Err(OrchError::NotAllowed(format!(
                    "this request may create {} agents",
                    room.limit
                )));
            }
            let mut spec = source.record.spec.colleague(name, role, instructions, "");
            spec.allow_mutate &= room.alone;
            spec.title = crate::spec::display_title(name);
            selection.apply_to(&mut spec, &room.inherited)?;
            (spec, room.root)
        };
        if selection.explicit() {
            if let Some(model) = &spec.model {
                self.models.validate_selection(model).await?;
            }
        }
        let created = self
            .spawn_record(
                spec,
                Some((task, &root)),
                Some(&request),
                None,
                None,
                AgentKind::Colleague,
            )
            .await?;
        self.share_folder(from, &created)?;
        Ok(created)
    }

    /// A colleague an agent with a folder of its own creates works in that folder, not the
    /// project's (ADR 0126). One that has its own already keeps it.
    fn share_folder(&self, from: &str, created: &AgentRecord) -> Result<(), OrchError> {
        let Some(creator) = self.scope_of(from) else {
            return Ok(());
        };
        let Some(folder) = self
            .engine
            .store
            .get_project(&creator)?
            .filter(|p| p.parent.is_some())
            .and_then(|p| p.workspace)
        else {
            return Ok(());
        };
        let scope = ProjectId(created.scope.clone());
        if let Some(mut project) = self.engine.store.get_project(&scope)? {
            if project.workspace.is_none() {
                project.workspace = Some(folder);
                self.engine.store.put_project(&project)?;
            }
        }
        Ok(())
    }

    /// The agent on another computer that `query` names (ADR 0140): only on `from`'s own
    /// chat turn, and only when the name matches no live agent here (a tie here stays here).
    pub(crate) async fn other_named(
        &self,
        from: &str,
        task: &str,
        query: &str,
    ) -> Option<crate::others::OtherAgent> {
        let others = self.others.read().unwrap().clone()?;
        {
            let st = self.state.lock().unwrap();
            let own = st
                .tasks
                .get(task)
                .is_some_and(|t| t.record.owner == from && t.record.own_chat_turn());
            if !own {
                return None;
            }
            let live: Vec<(&str, &str)> = st
                .agents
                .values()
                .filter(|a| a.record.state != AgentState::Terminated && a.record.name != from)
                .map(|a| (a.record.name.as_str(), a.record.spec.title.as_str()))
                .collect();
            match crate::names::pick(query, &live) {
                Err(tied) if tied.is_empty() => {}
                _ => return None,
            }
        }
        let listed = others.listed(self.project.id.as_str(), from, task).await;
        let all: Vec<(&str, &str)> = listed
            .iter()
            .map(|a| (a.name.as_str(), a.title.as_str()))
            .collect();
        let name = crate::names::pick(query, &all).ok()?.to_string();
        listed.into_iter().find(|a| a.name == name)
    }

    /// The task here that stands for work an agent of another computer or project does for the
    /// turn `task` of `from` (ADR 0140, 0175): owner `owner`, never run here, with a board card.
    /// `true` when it was made now, `false` when the same request is still open.
    pub(crate) async fn open_stand_in(
        &self,
        from: &str,
        task: &str,
        owner: String,
        place: String,
        spec: &TaskSpec,
    ) -> Result<(String, bool), OrchError> {
        let key = blake3::hash(&serde_json::to_vec(&(
            task,
            &owner,
            &spec.objective,
            &spec.context,
        ))?)
        .to_hex()
        .to_string();
        let id = {
            let _guard = self.conversations.lock().await;
            let mut st = self.state.lock().unwrap();
            // The same request again: the work still open there; one that ended (it could not
            // start, the computer was away) is started again under a new key.
            let tried = st
                .tasks
                .values()
                .filter(|t| {
                    t.record
                        .handoff_key
                        .as_deref()
                        .is_some_and(|k| k.starts_with(&key))
                })
                .collect::<Vec<_>>();
            if let Some(open) = tried.iter().find(|t| !t.record.state.is_final()) {
                return Ok((open.record.id.clone(), false));
            }
            let key = match tried.len() {
                0 => key.clone(),
                n => format!("{key}:{n}"),
            };
            let active = st.tasks.get(task).is_some_and(|t| {
                t.record.owner == from
                    && t.record.own_chat_turn()
                    && !t.record.state.is_final()
                    && !t.cancel.is_cancelled()
                    && t.stop.is_none()
            });
            if !active {
                return Err(OrchError::NotAllowed(
                    "the sending turn is no longer active".into(),
                ));
            }
            let id = format!("t-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
            let origin = Origin::Agent {
                agent: from.to_string(),
                task: task.to_string(),
            };
            let mut record = TaskRecord::queued(
                id.clone(),
                self.project.id.to_string(),
                owner.clone(),
                spec,
                origin.clone(),
                Default::default(),
                Vec::new(),
            );
            record.handoff_key = Some(key.clone());
            record.elsewhere = Some(place.clone());
            if let Err(refused) = record.apply(TaskEvent::Start) {
                refused.report(&id);
            }
            record.started_ms = Some(now_ms());
            record.waiting_on = Some(format!("working on {place}"));
            let card = card_goal(&st, spec, &origin, &owner);
            let mut made_board = None;
            let linked = self.engine.store.transact_records::<_, OrchError>(
                self.project.id.as_str(),
                |tx| {
                    let linked = if let Some((goal, by)) = &card {
                        let mut data = work::WorkData::load(tx)?;
                        let (board, made, w) = data.card(
                            tx,
                            self.project.id.as_str(),
                            (goal, by),
                            &owner,
                            &record,
                            card_words(spec),
                        )?;
                        record.item = Some(w.id.clone());
                        made_board = made.then_some((board, by.clone()));
                        Some(w)
                    } else {
                        None
                    };
                    tx.insert_record(TASK, &record.id, &serde_json::to_value(&record)?)?;
                    Ok(linked)
                },
            )?;
            if let Some(w) = &linked {
                st.work.insert(w.id.clone(), w.clone());
            }
            if let Some((board, by)) = made_board {
                self.emit(EventKind::Board { board, by });
            }
            st.tasks.insert(id.clone(), TaskRt::new(record.clone()));
            if let Some(w) = linked {
                self.emit(EventKind::Work {
                    item: w,
                    by: owner.clone(),
                });
            }
            self.emit(EventKind::TaskCreated {
                task: id.clone(),
                owner: owner.clone(),
                origin,
                parent: None,
                objective: clip(&spec.objective, 300),
                after: Vec::new(),
            });
            id
        };
        Ok((id, true))
    }

    /// The work a stand-in task stands for could not start: it ends with `error`.
    pub(crate) async fn fail_stand_in(&self, id: &str, error: String) {
        self.finish(id, Final::failed(error)).await;
    }

    /// `agents.start` to an agent on another computer (ADR 0140): a task here stands for the
    /// work there (owner `name on place`, never run here), with a board card as for any
    /// hand-off (ADR 0134); then the app starts the work there. Started twice with the same
    /// request, the same task.
    pub(crate) async fn start_elsewhere(
        &self,
        from: &str,
        task: &str,
        to: &crate::others::OtherAgent,
        spec: TaskSpec,
    ) -> Result<String, OrchError> {
        let others = self
            .others
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| OrchError::NotAllowed("no other computers here".into()))?;
        let (id, created) = self
            .open_stand_in(from, task, to.label(), to.place.clone(), &spec)
            .await?;
        if !created {
            return Ok(id);
        }
        let stand_in = self
            .state
            .lock()
            .unwrap()
            .tasks
            .get(&id)
            .map(|t| t.record.clone());
        let mode = stand_in.map_or(ark_core::ExecutionMode::Manual, |t| {
            self.handed_mode(&t, task)
        });
        let handoff = crate::others::Handoff {
            project: self.project.id.to_string(),
            stand_in: id.clone(),
            from: from.to_string(),
            task: task.to_string(),
            to: to.clone(),
            objective: spec.objective.clone(),
            context: spec.context.clone(),
            mode,
        };
        if let Err(error) = others.start(handoff).await {
            self.fail_stand_in(&id, error.clone()).await;
            return Err(OrchError::NotAllowed(error));
        }
        Ok(id)
    }

    /// `agents.message` to an agent on another computer (ADR 0140).
    pub(crate) async fn message_elsewhere(
        &self,
        from: &str,
        task: &str,
        to: &crate::others::OtherAgent,
        text: &str,
    ) -> Result<(), OrchError> {
        let others = self
            .others
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| OrchError::NotAllowed("no other computers here".into()))?;
        others
            .message(self.project.id.as_str(), from, task, to, text)
            .await
            .map_err(OrchError::NotAllowed)
    }

    pub(crate) async fn start_conversation(
        &self,
        from: &str,
        task: &str,
        to: &str,
        spec: TaskSpec,
    ) -> Result<String, OrchError> {
        let _guard = self.conversations.lock().await;
        if !self.reach_allowed(from, task, to) {
            return Err(OrchError::NotAllowed(format!(
                "{from} may not contact {to}"
            )));
        }
        let request = serde_json::to_vec(&(task, to, &spec.objective, &spec.context))?;
        let key = blake3::hash(&request).to_hex().to_string();
        {
            let st = self.state.lock().unwrap();
            if let Some(existing) = st
                .tasks
                .values()
                .find(|t| t.record.handoff_key.as_deref() == Some(&key))
            {
                if existing.record.owner != to
                    || existing.record.objective != spec.objective
                    || existing.record.context != spec.context
                {
                    return Err(OrchError::NotAllowed(
                        "the handoff key already names a different request".into(),
                    ));
                }
                return Ok(existing.record.id.clone());
            }
            let source = st
                .tasks
                .get(task)
                .ok_or_else(|| OrchError::UnknownTask(task.into()))?;
            if source.record.owner != from
                || source.record.state.is_final()
                || source.cancel.is_cancelled()
                || source.stop.is_some()
            {
                return Err(OrchError::NotAllowed(
                    "the sending turn is no longer active".into(),
                ));
            }
            let (limit, starts) = Self::request_starts(&st, task)?;
            if starts >= limit {
                return Err(OrchError::NotAllowed(format!(
                    "this request may start {limit} independent turns"
                )));
            }
        }
        let id = self.create_run(
            to,
            spec,
            Origin::Agent {
                agent: from.to_string(),
                task: task.to_string(),
            },
            None,
            Some(&key),
        )?;
        self.start(&id)?;
        Ok(id)
    }

    pub(crate) fn delegate(
        &self,
        from_agent: &str,
        from_task: &str,
        to: &str,
        spec: TaskSpec,
    ) -> Result<String, OrchError> {
        // An agent naming itself splits its task: a piece, run in a new chat of it.
        let piece = to == from_agent;
        if let Some(id) = self.take_handed_before(from_task, to, &spec.objective) {
            return Ok(id);
        }
        // Held until the piece is a task, so pieces asked for at once are counted one by one.
        let _splitting = piece.then(|| self.splitting.lock().unwrap());
        let mut new_chat_for = None;
        {
            let mut st = self.state.lock().unwrap();
            // Before a chat is made for it and it counts as handed over.
            Self::complete(&st, &spec)?;
            let from = st
                .agents
                .get(from_agent)
                .ok_or_else(|| OrchError::UnknownAgent(from_agent.into()))?;
            if piece {
                if from.record.on_program() {
                    return Err(OrchError::NotAllowed(format!(
                        "{from_agent} keeps one conversation; it does the whole task there"
                    )));
                }
                if Self::is_piece_in(&st, from_task) {
                    return Err(OrchError::NotAllowed(
                        "a part of a split task is not split again; do it yourself".into(),
                    ));
                }
                let open = st
                    .tasks
                    .iter()
                    .filter(|(id, t)| {
                        t.record.parent.as_deref() == Some(from_task)
                            && !t.record.state.is_final()
                            && Self::is_piece_in(&st, id)
                    })
                    .count();
                if open >= MAX_OPEN_PIECES {
                    return Err(OrchError::NotAllowed(format!(
                        "{MAX_OPEN_PIECES} parts of this task are unfinished; wait for one"
                    )));
                }
                let chat = st
                    .tasks
                    .get(from_task)
                    .and_then(|t| threads::turn_chat(&t.record, &from.record));
                new_chat_for = Some((from.record.clone(), chat));
            } else if !from.record.spec.may_delegate(to) {
                return Err(OrchError::NotAllowed(format!(
                    "{from_agent} may not delegate to {to}"
                )));
            }
            if !st.agents.contains_key(to) {
                return Err(OrchError::UnknownAgent(to.into()));
            }
            // An agent up this chain is busy waiting for it: delegating to it would wait on
            // itself.
            // A piece is the agent's own, in another chat: nothing there waits on itself.
            let mut cur = (!piece).then(|| from_task.to_string());
            while let Some(t) = cur {
                let Some(rt) = st.tasks.get(&t) else { break };
                if rt.record.owner == to {
                    return Err(OrchError::NotAllowed(format!(
                        "{to} is already working on {t}, which waits for this task; delegating to it would never finish"
                    )));
                }
                cur = rt.record.parent.clone();
            }
            let t = st
                .tasks
                .get_mut(from_task)
                .ok_or_else(|| OrchError::UnknownTask(from_task.into()))?;
            if let Some(max) = t.record.budget.max_delegations {
                if t.delegations >= max {
                    return Err(OrchError::NotAllowed(format!(
                        "the task may delegate {max} times; it has"
                    )));
                }
            }
            t.delegations += 1;
        }
        let mut spec = spec;
        if let Some((agent, asked_in)) = new_chat_for {
            let asked_in = match asked_in {
                Some(chat) => Session::open(&self.engine, &chat)?,
                None => None,
            };
            // As the chat it was split from: its mode, or less, and its model and effort.
            let mut chat = self.chat_like(&agent, asked_in.as_ref())?;
            if self.outside(from_task) {
                let revision = chat.execution_mode_revision();
                chat.set_execution_mode(&self.engine, revision, ark_core::ExecutionMode::Manual)?;
            }
            spec.thread = Some(chat.id().to_string());
        }
        let id = self.create_task(
            to,
            spec,
            Origin::Agent {
                agent: from_agent.to_string(),
                task: from_task.to_string(),
            },
            Some(from_task),
        )?;
        self.emit(EventKind::Delegated {
            from_agent: from_agent.to_string(),
            from_task: from_task.to_string(),
            to_agent: to.to_string(),
            task: id.clone(),
        });
        self.start(&id)?;
        Ok(id)
    }

    /// The child `task` made before the stop it continues from, for this agent and objective.
    fn take_handed_before(&self, task: &str, to: &str, objective: &str) -> Option<String> {
        let mut st = self.state.lock().unwrap();
        let at = st.tasks.get(task)?.handed_before.iter().position(|child| {
            st.tasks
                .get(child)
                .is_some_and(|c| c.record.owner == to && c.record.objective == objective)
        })?;
        Some(st.tasks.get_mut(task)?.handed_before.remove(at))
    }

    /// Whether `task` is a part an agent handed to itself.
    pub(crate) fn is_piece(&self, task: &str) -> bool {
        Self::is_piece_in(&self.state.lock().unwrap(), task)
    }

    /// The task `task` is a part of, when it is one.
    fn split_from(st: &State, task: &str) -> Option<String> {
        Self::is_piece_in(st, task)
            .then(|| st.tasks.get(task)?.record.parent.clone())
            .flatten()
    }

    /// Whether `task` is scheduled work: by its own schedule, or that of the run it is a part of.
    fn is_scheduled(st: &State, task: &str) -> bool {
        let run = Self::split_from(st, task);
        st.tasks
            .get(run.as_deref().unwrap_or(task))
            .is_some_and(|t| t.record.schedule.is_some())
    }

    /// `budget`, and for a part never more than its run has left.
    fn within_run(st: &State, task: &str, budget: crate::Budget) -> crate::Budget {
        fn least<T: Ord>(a: Option<T>, b: Option<T>) -> Option<T> {
            a.into_iter().chain(b).min()
        }
        let run = Self::split_from(st, task).and_then(|run| st.tasks.get(&run));
        let (Some(run), Some(part)) = (run.map(|t| &t.record), st.tasks.get(task)) else {
            return budget;
        };
        // Tokens are one pot for the run and its parts; this part's own are not gone from it.
        let others = Self::tokens_spent(st, run) - part.record.usage.new_tokens();
        let (max, used) = (&run.budget, &run.usage);
        crate::Budget {
            max_steps: least(
                budget.max_steps,
                max.max_steps.map(|n| n.saturating_sub(used.steps as usize)),
            ),
            max_tokens: least(
                budget.max_tokens,
                max.max_tokens.map(|n| n.saturating_sub(others)),
            ),
            max_model_calls: least(
                budget.max_model_calls,
                max.max_model_calls
                    .map(|n| n.saturating_sub(used.model_calls)),
            ),
            // A limit on silence, not on the whole run: nothing of it is used up.
            timeout_secs: least(budget.timeout_secs, max.timeout_secs),
            ..budget
        }
    }

    /// What `t` and its parts have spent.
    fn tokens_spent(st: &State, t: &TaskRecord) -> u64 {
        let parts = t.children.iter().filter(|c| Self::is_piece_in(st, c));
        t.usage.new_tokens()
            + parts
                .filter_map(|c| Some(st.tasks.get(c)?.record.usage.new_tokens()))
                .sum::<u64>()
    }

    /// What is over `task`'s token limit: what it and its parts have spent, when that is more.
    fn tokens_over(st: &State, task: &str) -> Option<String> {
        let t = &st.tasks.get(task)?.record;
        let max = t.budget.max_tokens?;
        let spent = Self::tokens_spent(st, t);
        (spent > max).then(|| format!("tokens: {spent} of {max}"))
    }

    fn is_piece_in(st: &State, task: &str) -> bool {
        st.tasks
            .get(task)
            .is_some_and(|t| threads::is_piece(&t.record))
    }

    /// Wait for tasks `parent` delegated, giving back its capacity meanwhile.
    pub(crate) async fn wait_children(
        this: &Arc<Inner>,
        parent: &str,
        ids: &[String],
    ) -> Result<Vec<TaskRecord>, OrchError> {
        this.park(parent, ids).await;
        let result = async {
            let mut out = Vec::new();
            for id in ids {
                out.push(this.wait_record(id).await?);
            }
            Ok(out)
        }
        .await;
        this.unpark(parent, ids).await;
        result
    }

    async fn park(&self, parent: &str, ids: &[String]) {
        let (slots, owner) = {
            let mut st = self.state.lock().unwrap();
            let t = st.tasks.get_mut(parent).expect("a parent task exists");
            t.waiting_for.extend(ids.iter().cloned());
            (t.slots.clone(), t.record.owner.clone())
        };
        let mut s = slots.lock().await;
        s.waiters += 1;
        if s.waiters == 1 {
            s.place = None;
        }
        let on = {
            let st = self.state.lock().unwrap();
            st.tasks[parent].waiting_for.clone()
        };
        self.move_task(parent, TaskEvent::Park, |t| {
            t.waiting_on = Some(waiting_text(&on));
        });
        self.sync_agent_state(&owner);
        if ids.iter().any(|i| i != ANSWER) {
            self.emit(EventKind::TaskWaiting {
                task: parent.to_string(),
                on: ids.to_vec(),
            });
        }
    }

    async fn unpark(&self, parent: &str, ids: &[String]) {
        let (slots, owner, cancel) = {
            let mut st = self.state.lock().unwrap();
            let t = st.tasks.get_mut(parent).expect("a parent task exists");
            t.waiting_for.retain(|w| !ids.contains(w));
            (t.slots.clone(), t.record.owner.clone(), t.cancel.clone())
        };
        let mut s = slots.lock().await;
        s.waiters = s.waiters.saturating_sub(1);
        if s.waiters > 0 {
            let on = {
                let st = self.state.lock().unwrap();
                st.tasks[parent].waiting_for.clone()
            };
            self.update_task(parent, |t| t.waiting_on = Some(waiting_text(&on)));
            return;
        }
        if cancel.is_cancelled() {
            return;
        }
        let Some(place) = self.place(parent, &cancel).await else {
            return;
        };
        s.place = Some(place);
        self.move_task(parent, TaskEvent::Start, |t| t.waiting_on = None);
        self.sync_agent_state(&owner);
        self.emit(EventKind::TaskResumed {
            task: parent.to_string(),
        });
    }

    /// Whether the turn `task` already moved an agent: an `agents.move` of it ended well. A call
    /// the person declined or the app refused did not, and calls run one at a time, so the one
    /// asking now is never counted.
    pub(crate) fn moved_already(&self, task: &str) -> bool {
        self.state.lock().unwrap().tasks.get(task).is_some_and(|t| {
            t.record
                .tool_calls
                .iter()
                .any(|c| c.action == tools::AGENTS_MOVE && c.ok == Some(true))
        })
    }

    /// Deliver a message into `to`'s running task, or keep it for its next one. Returns
    /// whether it went into a running task.
    pub(crate) fn send(
        &self,
        from: &str,
        to: &str,
        text: &str,
        task: Option<&str>,
    ) -> Result<bool, OrchError> {
        self.send_with_context(from, to, text, task, "", None)
    }

    fn send_with_context(
        &self,
        from: &str,
        to: &str,
        text: &str,
        task: Option<&str>,
        context: &str,
        thread: Option<&str>,
    ) -> Result<bool, OrchError> {
        if text.trim().is_empty() {
            return Err(OrchError::NotAllowed("an empty message".into()));
        }
        if context.len() > ark_runtime::steer::MAX_STEERING_CONTEXT {
            return Err(OrchError::NotAllowed(
                "message context exceeds its size limit".into(),
            ));
        }
        self.named_may_start(to)?;
        let owners = ark_runtime::per_agent::owners_call();
        let by = StartedBy::of(owners);
        let (delivered, went) = {
            let mut st = self.state.lock().unwrap();
            let st = &mut *st;
            let from_agent_name = from != to && st.agents.contains_key(from);
            let a = st
                .agents
                .get_mut(to)
                .ok_or_else(|| OrchError::UnknownAgent(to.into()))?;
            if a.record.state == AgentState::Terminated {
                return Err(OrchError::Terminated(to.into()));
            }
            let session = a.record.session.clone();
            let lane = thread.filter(|t| Some(*t) != session.as_deref());
            let steering: Vec<(Option<&str>, &Steering)> = a
                .record
                .running
                .iter()
                .filter_map(|id| st.tasks.get(id))
                .filter_map(|t| {
                    let own = threads::own_thread(&t.record, session.as_deref());
                    let steering = t.steering.as_ref();
                    steering.filter(|s| s.takes(owners)).map(|s| (own, s))
                })
                .collect();
            // Only its own: what waits for another turn does not close the box to the owner.
            let waiting = a
                .record
                .inbox
                .iter()
                .filter(|mail| !mail.result && mail.by == by);
            let queued: usize = waiting.map(|mail| mail.context.len()).sum();
            let running: usize = steering.iter().map(|(_, s)| s.context_bytes()).sum();
            if queued.saturating_add(running).saturating_add(context.len())
                > ark_runtime::steer::MAX_QUEUED_CONTEXT
            {
                return Err(OrchError::NotAllowed(
                    "pending message context is full".into(),
                ));
            }
            // No conversation named: its default one; from another agent, else the one task that
            // runs. A person's note without a chat stays in the default one, which every client shows.
            let target = steering
                .iter()
                .find(|(own, _)| *own == lane)
                .or_else(|| {
                    (from_agent_name
                        && thread.is_none()
                        && a.record.running.len() == 1
                        && steering.len() == 1)
                        .then(|| &steering[0])
                })
                .copied();
            match target {
                Some((own, s)) => {
                    s.push_with_context(format!("Message from {from}: {text}"), context)
                        .map_err(OrchError::NotAllowed)?;
                    (true, own.map(str::to_string))
                }
                None => {
                    a.record.inbox.push(Mail {
                        from: from.to_string(),
                        text: text.to_string(),
                        context: context.to_string(),
                        task: task.map(str::to_string),
                        at_ms: now_ms(),
                        thread: lane.map(str::to_string),
                        result: false,
                        by,
                    });
                    (false, lane.map(str::to_string))
                }
            }
        };
        if !delivered {
            self.update_agent(to, |_| {});
        }
        let edge = crate::graph::MessageEdge {
            from: from.to_string(),
            to: to.to_string(),
            task: task.map(str::to_string),
            at_ms: now_ms(),
        };
        let record = exchange::MessageRecord {
            edge: edge.clone(),
            text: clip(&ark_store::scrub_text(text), 1000),
        };
        let id = format!("{}-{}", edge.at_ms, uuid::Uuid::new_v4().simple());
        if let Err(error) = serde_json::to_value(&record)
            .map_err(OrchError::from)
            .and_then(|v| {
                self.engine
                    .store
                    .put_record(MESSAGE, &id, self.project.id.as_str(), &v)
                    .map_err(OrchError::from)
            })
        {
            tracing::warn!(record = %id, "could not store a message between agents: {error}");
        }
        self.state.lock().unwrap().messages.push(edge);
        self.emit(EventKind::Message {
            from: from.to_string(),
            to: to.to_string(),
            task: task.map(str::to_string),
            text: clip(text, 1000),
            delivered,
            thread: went,
        });
        Ok(delivered)
    }
}

/// `chat` as a chat of an agent set to `spec`: one that asks has none in Auto (ADR 0181).
fn agent_chat(spec: &AgentSpec, mut chat: NewChat) -> NewChat {
    if !spec.allow_mutate && chat.mode != Some(ark_core::ExecutionMode::Plan) {
        chat.mode = Some(ark_core::ExecutionMode::Manual);
    }
    chat
}

/// Asks the orchestrator's gate on behalf of one agent's task, so the person sees who asks.
/// Grants are kept by the orchestrator's gate.
/// While the person has not answered, the task keeps the question and waits (ADR 0036).
struct OnBehalf {
    orch: Arc<Inner>,
    agent: String,
    task: String,
    gate: Arc<ApprovalGate>,
    /// An outside program asked for the work: no earlier "always" answers for the person.
    outside: bool,
    /// The agent set to Auto while this run goes stops asking, as a run that starts then would,
    /// unless its chat was set to Ask first meanwhile. `None`: the run asks whatever is set.
    follows_auto: Option<ark_runtime::guard::StillAuto>,
}

impl OnBehalf {
    fn in_auto(&self, request: &ApprovalRequest) -> bool {
        !request.ask_each_time
            && !request.person_only
            && self.orch.acts_alone(&self.agent)
            && self.follows_auto.as_ref().is_some_and(|still| still())
    }

    /// Returns when the person sets the agent to Auto while `request` waits.
    async fn set_to_auto(&self, request: &ApprovalRequest, settings: &mut watch::Receiver<()>) {
        while settings.changed().await.is_ok() {
            if self.in_auto(request) {
                return;
            }
        }
        std::future::pending().await
    }
}

#[async_trait::async_trait]
impl Approver for OnBehalf {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        let mut settings = self.orch.settings.subscribe();
        let mut r = request.clone();
        r.agent = Some(self.agent.clone());
        r.task = Some(self.task.clone());
        r.ask_each_time |= self.outside;
        // Answered while no run waited (after a restart): the same call needs no new question.
        if let Some(d) = self.orch.take_answer(&self.task, &r) {
            self.orch.decided(&self.task, &r, d);
            return d;
        }
        // Answered in an earlier run of this task: the person is not asked twice.
        if let Some(d) = self.orch.decided_before(&self.task, &r) {
            return d;
        }
        if self.in_auto(request) {
            return ApprovalDecision::AllowOnce;
        }
        // A grant answers without the person: nothing to wait for.
        if !r.ask_each_time && self.gate.is_granted(&r.class) {
            return self.gate.check(&r).await;
        }
        // Nobody answered this, or an earlier one while the person is still away.
        if self.orch.refuse_missed(&self.task, &r) {
            return ApprovalDecision::Unanswered;
        }
        let (question, mut answer) = self.orch.ask(&self.task, &self.agent, &r).await;
        let (orch, task, id) = (self.orch.clone(), self.task.clone(), question.clone());
        let asked = self
            .gate
            .check_settled(&r, |d| self.orch.settle(&self.task, &question, d));
        let asked = hearing_here(move |line| orch.needs_here(&task, &id, line), asked);
        let decision = tokio::select! {
            biased;
            d = asked => d,
            Ok(d) = &mut answer => {
                // Answered through the orchestrator (another client, the terminal).
                self.gate.remember(&r, d);
                d
            }
            () = async {
                self.set_to_auto(request, &mut settings).await;
                // An answer the person gave stands: the branches above bring it.
                if !self.orch.close_question(&self.task) {
                    std::future::pending::<()>().await;
                }
            } => ApprovalDecision::AllowOnce,
        };
        self.orch.answered(&self.task, &question, decision).await;
        if decision != ApprovalDecision::Unanswered {
            self.orch.decided(&self.task, &r, decision);
        }
        decision
    }
}

/// What the objective of work from `program` starts with.
fn outside_mark(program: &str) -> String {
    format!("From {program}: ")
}

/// Whether an agent on another computer or an outside program asked for `task`, itself or
/// through the work that led to it (ADR 0179).
fn from_elsewhere(st: &State, task: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut next = vec![task.to_string()];
    while let Some(id) = next.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(t) = st.tasks.get(&id).map(|t| &t.record) else {
            continue;
        };
        if t.from_computer || !t.outside.is_empty() {
            return true;
        }
        next.extend(t.started_from().map(str::to_string));
        next.extend(t.work.clone().filter(|_| t.later));
        next.extend(t.parent.clone());
        next.extend(t.continues.clone());
    }
    false
}

/// Said in the brief of a run that has a ticket.
const TICKET_LINE: &str = "Your ticket: use board.update `comment` when you start a part, the plan changes or you are stuck. One or two plain sentences, in the same step as other calls.";

/// Whether a run is asked to say on its ticket what it does, and so has the call at hand.
/// An agent program gets none of ARK's tools.
fn may_comment(task: &TaskRecord, agent: &AgentRecord, board: &Registry) -> bool {
    task.item.is_some() && !agent.on_program() && board.descriptor(tools::BOARD_UPDATE).is_some()
}

fn with_ticket_line(brief: String, comments: bool) -> String {
    match comments {
        true => format!("{brief}\n\n{TICKET_LINE}"),
        false => brief,
    }
}

/// The board a task without an item goes on, and who adds it (ADR 0134): work an agent
/// starts or delegates, and work a turn hands on to later, gets a card on the board of the
/// request it serves (the goal is that request's title), owned by the agent that does it. A part
/// an agent hands to itself has none: it is the same work, and its chat shows it (ADR 0186).
/// Work a program outside ARK sends goes on the project's first board, whatever it asks.
fn card_goal(
    st: &State,
    spec: &TaskSpec,
    origin: &Origin,
    owner: &str,
) -> Option<(String, String)> {
    if spec.item.is_some() {
        return None;
    }
    let (from, by) = match origin {
        Origin::Agent { agent, .. } if agent == owner => return None,
        Origin::Agent { agent, task } => (task.as_str(), agent.clone()),
        Origin::External if spec.later => (spec.work.as_deref()?, owner.to_string()),
        Origin::External if !spec.outside.is_empty() => {
            return Some((board::FIRST_GOAL.into(), spec.outside.clone()))
        }
        Origin::External => return None,
    };
    let root = Inner::conversation_root(st, from).ok()?;
    let request = &st.tasks.get(&root)?.record.objective;
    let goal = derived_title(&ark_runtime::scrub_text(request)).0;
    (!goal.is_empty()).then_some((goal, by))
}

/// The title and description made from a request or brief alone: a title that is a sentence
/// drops its full stop.
fn derived_title(words: &str) -> (String, String) {
    let (title, note) = board::titled(words, "");
    (title.trim_end_matches(['.', ':', ',']).to_string(), note)
}

/// The title and description of the card made for a hand-off: the title it was given, with the
/// brief as its description, else both from the brief.
fn card_words(spec: &TaskSpec) -> (String, String) {
    let brief = ark_runtime::scrub_text(spec.objective.trim());
    // The mark says who asked, not what the work is.
    let brief = brief
        .strip_prefix(&outside_mark(&spec.outside))
        .unwrap_or(&brief)
        .to_string();
    let (title, note) = match spec.title.as_deref().map(str::trim) {
        Some(title) if !title.is_empty() => {
            let title = ark_runtime::scrub_text(title);
            let note = if brief == title { "" } else { &brief };
            board::titled(&title, note)
        }
        _ => derived_title(&brief),
    };
    (title, board::fitting(&note))
}

/// The process stops in this run: its answers carry into the run that continues it.
fn carry_decisions(t: &mut TaskRecord) {
    let run = t.attempts;
    for d in &mut t.decisions {
        d.carry |= d.attempt == run;
    }
}

/// Why a task left running by a stopped process failed.
pub const INTERRUPTED: &str = "interrupted: the process stopped while it ran";

/// What a task waits on while its question waits for the person.
pub const WAITING_PERSON: &str = "your answer";
/// What a task waits for, in the person's words, while its chat works or its account or the
/// computer has no free place.
pub const WAITING_TURN: &str = "its turn";

/// Why a task is queued again after a restart.
pub const RESTARTED: &str = "continues after a restart";

/// The entry a task's `waiting_for` holds while it waits for the person's answer.
const ANSWER: &str = "@answer";

/// A call's input with long strings clipped, for showing what an agent does.
fn clip_strings(v: &serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::String(s) => serde_json::Value::String(clip(s, 200)),
        serde_json::Value::Array(a) => a.iter().take(20).map(clip_strings).collect(),
        serde_json::Value::Object(m) => m
            .iter()
            .map(|(k, x)| (k.clone(), clip_strings(x)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

/// What a task waits on, in words: the person's answer, tasks it delegated, or both.
fn waiting_text(on: &[String]) -> String {
    let tasks: Vec<&str> = on
        .iter()
        .filter(|w| *w != ANSWER)
        .map(String::as_str)
        .collect();
    let mut parts = Vec::new();
    if on.iter().any(|w| w == ANSWER) {
        parts.push(WAITING_PERSON.to_string());
    }
    if !tasks.is_empty() {
        parts.push(format!("tasks {}", tasks.join(", ")));
    }
    parts.join("; ")
}

/// An agent's own acquisition source, handing back only the actions its `tools` allow.
struct Allowed {
    inner: Arc<dyn ark_runtime::AcquisitionProvider>,
    tools: Vec<String>,
}

#[async_trait::async_trait]
impl ark_runtime::AcquisitionProvider for Allowed {
    async fn find(&self, need: &str) -> String {
        self.inner.find(need).await
    }
    async fn propose(&self, need: &str) -> String {
        self.inner.propose(need).await
    }
    async fn acquire(&self, need: &str, approved: bool) -> ark_runtime::AcquisitionResult {
        let mut got = self.inner.acquire(need, approved).await;
        let mut all = Registry::new();
        for t in got.tools.drain(..) {
            all.register(t);
        }
        got.tools = all
            .filtered(|a| self.tools.iter().any(|pat| action_matches(pat, a)))
            .adapters()
            .to_vec();
        got
    }
    fn active(&self) -> bool {
        self.inner.active()
    }
    fn offer(&self) -> Option<String> {
        self.inner.offer()
    }
    fn knows(&self, need: &str) -> bool {
        self.inner.knows(need)
    }
    fn asks_a_person(&self, need: &str) -> bool {
        self.inner.asks_a_person(need)
    }
}

/// Stored events, each with its place in the log.
fn read_events(stored: Vec<(u64, serde_json::Value)>) -> Result<Vec<OrchEvent>, OrchError> {
    let mut out = Vec::with_capacity(stored.len());
    for (seq, v) in stored {
        let mut e: OrchEvent = serde_json::from_value(v)?;
        e.seq = seq;
        out.push(e);
    }
    Ok(out)
}

#[cfg(test)]
mod allowed_tests {
    use super::*;
    use ark_core::{ActionDescriptor, RiskTier};
    use ark_runtime::{AcquisitionProvider, AcquisitionResult};

    struct Two;
    #[async_trait::async_trait]
    impl ark_tools::Adapter for Two {
        fn name(&self) -> &str {
            "computer"
        }
        fn actions(&self) -> Vec<ActionDescriptor> {
            ["computer.look", "computer.click"]
                .map(|n| ActionDescriptor::new(n, n, RiskTier::Mutate))
                .to_vec()
        }
        async fn run(
            &self,
            a: &str,
            _: serde_json::Value,
            _: &ark_tools::RunCtx<'_>,
        ) -> ark_tools::Result<ark_tools::ActionOutput> {
            Err(ark_tools::AdapterError::UnknownAction(a.into()))
        }
    }

    struct On;
    #[async_trait::async_trait]
    impl AcquisitionProvider for On {
        async fn find(&self, _: &str) -> String {
            String::new()
        }
        async fn propose(&self, _: &str) -> String {
            String::new()
        }
        async fn acquire(&self, _: &str, _: bool) -> AcquisitionResult {
            AcquisitionResult::changed("on").with_tools(vec![Arc::new(Two)])
        }
        fn asks_a_person(&self, _: &str) -> bool {
            true
        }
    }

    /// An agent allowed only `computer.look` gets only that once the Computer is on.
    #[tokio::test]
    async fn an_agent_gets_only_the_acquired_actions_its_tools_allow() {
        let a = Allowed {
            inner: Arc::new(On),
            tools: vec!["computer.look".into()],
        };
        let got = a.acquire("computer", true).await;
        let names: Vec<String> = got
            .tools
            .iter()
            .flat_map(|t| t.actions())
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["computer.look"]);
        assert!(a.asks_a_person("computer"));
    }
}

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod conversation_tests;
