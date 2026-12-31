//! # ark-orchestrate
//!
//! Several agents working together, as compositions of a few primitives. ARK provides the
//! mechanism; an application decides what its agents are (a reviewer and two writers, a
//! research team, a hierarchy of departments).
//!
//! | Primitive | What it is |
//! |---|---|
//! | [`AgentSpec`] | an agent's identity, instructions, tools, permissions and model |
//! | [`TaskSpec`] / [`TaskRecord`] | an objective, its state, owner, dependencies, artifacts and [`Budget`] |
//! | delegation | `agents.delegate`: an agent creates a task for an agent it may delegate to |
//! | the person's chat | [`Orchestrator::chat_tools`]: the conversation creates agents and hands them tasks; [`Orchestrator::board_tools`]: it plans on the board |
//! | messages | `agents.message`: a short note into another agent's running task or inbox |
//! | artifacts | passed explicitly with a task and handed back with its result |
//! | [`Orchestrator`] | lifecycle (spawn, run, suspend, resume, cancel, terminate) and a capacity-aware scheduler |
//! | [`ScheduleRecord`] / [`When`] | a task an agent runs on its own at set times (`every weekday at 09:00`) |
//! | [`WorkItem`] | the project's board: work the person and agents share; it follows the tasks run for it ([`board`]) |
//! | [`Graph`] / [`OrchEvent`] | the live state and the full trace, for any front-end |
//!
//! Each agent works in its own child project, so its working state, evidence and
//! conversation are its own, and on its own managed model session (one vendor session per
//! agent for a subscription, see [`ark_model::session`]). A delegated agent receives a brief:
//! the objective, the context its delegator chose to give, the artifacts named, and the
//! results of the tasks it runs after; never another agent's conversation.
//!
//! ```ignore
//! let orch = Orchestrator::builder(&ark, &project).build()?;
//! orch.spawn(AgentSpec::new("lead").delegates_to(["reader-a", "reader-b"]).model("claude:sonnet")).await?;
//! orch.spawn(AgentSpec::new("reader-a").role("reads one document").model("codex")).await?;
//! orch.spawn(AgentSpec::new("reader-b").role("reads one document").model("claude:haiku")).await?;
//! let done = orch.run("lead", TaskSpec::new("compare the two reports")).await?;
//! println!("{}", done.result.unwrap_or_default());
//! println!("{}", orch.graph().to_mermaid());
//! ```

pub mod agent_change;
pub mod board;
mod brief;
mod contacts;
mod cron;
mod event;
mod execution;
mod expect;
mod gate;
mod graph;
pub mod group;
pub mod models;
mod names;
mod orchestrator;
pub mod others;
mod participants;
pub mod persons_agents;
pub mod plan_usage;
mod plugin_tools;
mod record;
pub mod schedule;
mod section_tools;
mod spec;
mod tools;
mod waits;

pub use board::{
    names_the_person, BoardChange, Due, StepKind, WorkChange, WorkItem, WorkState, WorkStep,
};
pub use brief::Brief;
pub use contacts::{agent_contacts, mark_schedule_agents, AgentContact};
pub use event::{EventKind, OrchEvent};
pub use gate::{admission, Admission, Ticket};
pub use graph::{AgentNode, ContextUse, Edge, EdgeKind, Graph, MessageEdge, TaskNode};
pub use models::{AgentModels, ModelResolver, Models, ModelsBuilder, StoreLedger};
pub use orchestrator::{
    agent_chat_scope, agent_threads, agent_threads_with, known, latest_thread_preview,
    person_tasks, persons_own, project_handoffs, project_tasks, said, valid_name, AgentThread,
    GeneralWorkResult, GeneralWorkStart, GeneralWorkState, GroupChange, Known, NamedProfile,
    Orchestrator, OrchestratorBuilder, PartState, Said, ThreadPart, WorkEntry, WorkFailure,
    WorkPage, WorkReceipt, WorkRunRef, WorkTarget, WorkTemplate, EMPTY_ANSWER, INTERRUPTED,
    RESTARTED, UNATTENDED_TOKENS_PER_DAY, WAITING_PERSON, WAITING_TURN,
};
pub use orchestrator::{limit_retry_at, limit_wait};
pub use participants::chat_participants;
pub use record::{
    keep_written, stopped_words, AgentKind, AgentRecord, AgentState, ArtifactRef, End, Mail,
    Origin, Question, Step, TaskImage, TaskRecord, TaskState, ToolCallRecord, Usage, Yes,
};
pub use schedule::{
    all_tasks, projects_with_work, scheduled_projects, stored_turn_chat, tasks_where,
    try_projects_with_work, try_recent_tasks_where, try_scheduled_projects, try_tasks_where,
    IfMissed, ScheduleBudget, ScheduleChange, ScheduleRecord, ScheduleState, When,
    MAX_CONTINUATIONS,
};
pub use spec::{
    AgentSpec, Budget, StartedBy, TaskSpec, STANDING_MAX_CHARS, UNATTENDED_MINUTES,
    UNATTENDED_MODEL_CALLS, UNATTENDED_TOKENS,
};
pub use tools::{
    BOARD_ADD, BOARD_LIST, BOARD_UPDATE, BOARD_WRITE, CHAT, CREATE, DELEGATE, GROUPS_SET, MESSAGE,
    OPEN_CHAT, SCHEDULE, START, UNSCHEDULE, WAIT, WORK_LATER,
};

#[derive(Debug, thiserror::Error)]
pub enum OrchError {
    #[error("no agent named `{0}`")]
    UnknownAgent(String),
    #[error("no task `{0}`")]
    UnknownTask(String),
    #[error("agent `{0}` is terminated")]
    Terminated(String),
    #[error("{0}")]
    NotAllowed(String),
    /// A run works on the item: it changes hands or status when that ends.
    #[error("{0}")]
    InProgress(String),
    /// An earlier answer settled the question: this one changed nothing and kept no grant.
    #[error("Already answered")]
    AlreadyAnswered,
    /// An item's description was written longer than it holds; nothing was saved.
    #[error("a description holds at most {limit} characters; shorten it")]
    DescriptionTooLong { limit: usize },
    /// The process is closing to restart: nothing new starts.
    #[error("ARK is restarting")]
    Restarting,
    #[error(transparent)]
    Runtime(#[from] ark_runtime::AgentError),
    #[error(transparent)]
    Store(#[from] ark_store::StoreError),
    #[error(transparent)]
    Sections(#[from] ark_store::sections::SectionsError),
    #[error(transparent)]
    Plugins(#[from] ark_store::plugins::PluginsError),
    #[error(transparent)]
    Provider(#[from] ark_model::ProviderError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Move(#[from] MoveRefusal),
    #[error(transparent)]
    NotBrought(#[from] ark_runtime::own_copy::NotBrought),
}

pub use orchestrator::{words_of, AgentCopy, PERSON_SCHEDULES};
pub use orchestrator::{Arrival, Away, Bundle, Carry, MoveRefusal, Reply, Stay, PLACED_AGENT};
pub use plugin_tools::{PLUGINS_GUIDE, PLUGINS_OFFER};
pub use schedule::ScheduleRunReceipt;
pub use section_tools::{
    offered_link, SECTIONS_LIST, SECTIONS_OFFER, SECTIONS_READ, SECTIONS_WRITE,
};
