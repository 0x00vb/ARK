//! The person's agents on their other computers (ADR 0140). An app that links computers gives
//! an [`OtherAgents`]; without one, names reach only this orchestrator's agents.
//!
//! On the person's own chat turn (ADR 0130) a name that matches no agent here is read among
//! the other computers' agents. `agents.start` then keeps a task here that stands for the work
//! there: it owns a board card, keeps the turn from ending, and ends when the app says the
//! work there ended ([`Orchestrator::finish_elsewhere`](crate::Orchestrator::finish_elsewhere)),
//! so the chat continues with the result and the person is told once (ADR 0126, 0135).

use async_trait::async_trait;

use crate::record::TaskRecord;

/// The record older versions kept for a request an agent on another computer handed on, before
/// the turn carried its own mark ([`crate::TaskSpec::handed`]). Only read, when a project opens.
pub(crate) const HANDED_TURN: &str = "handed_turn";

/// The key of that record for `task`: `<project>:<request>`. A request a client sent once has
/// the hand-off key `client:<project>/<agent>/<request>`.
pub(crate) fn old_handed_key(task: &TaskRecord) -> Option<String> {
    let (_, request) = task
        .handoff_key
        .as_deref()?
        .strip_prefix("client:")?
        .rsplit_once('/')?;
    Some(format!("{}:{request}", task.project))
}

/// One of the person's agents on another computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherAgent {
    pub name: String,
    pub title: String,
    /// What the person calls the computer it runs on.
    pub place: String,
}

impl OtherAgent {
    /// How the agent is named here: `name on place`.
    pub fn label(&self) -> String {
        format!("{} on {}", self.name, self.place)
    }
}

/// Work handed to an agent on another computer.
#[derive(Clone, Debug)]
pub struct Handoff {
    /// This orchestrator's project.
    pub project: String,
    /// The task here that stands for the work there.
    pub stand_in: String,
    /// The agent that hands it on, and the person's turn it hands it on from.
    pub from: String,
    pub task: String,
    pub to: OtherAgent,
    pub objective: String,
    pub context: String,
    /// The mode of the sending turn; the work there runs in the stricter of it and its chat's.
    pub mode: ark_core::ExecutionMode,
}

/// Reaches the person's agents on their other computers.
#[async_trait]
pub trait OtherAgents: Send + Sync {
    /// The agents `from` may reach on the person's turn `task`, on other computers.
    async fn listed(&self, project: &str, from: &str, task: &str) -> Vec<OtherAgent>;
    /// Start the work there. `Err` in words for the agent.
    async fn start(&self, handoff: Handoff) -> Result<(), String>;
    /// Leave a message for `to` there.
    async fn message(
        &self,
        project: &str,
        from: &str,
        task: &str,
        to: &OtherAgent,
        text: &str,
    ) -> Result<(), String>;
}
