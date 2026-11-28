//! The person's agents on their other computers (ADR 0140). An app that links computers gives
//! an [`OtherAgents`]; without one, names reach only this orchestrator's agents.
//!
//! On the person's own chat turn (ADR 0130) a name that matches no agent here is read among
//! the other computers' agents. `agents.start` then keeps a task here that stands for the work
//! there: it owns a board card, keeps the turn from ending, and ends when the app says the
//! work there ended ([`Orchestrator::finish_elsewhere`](crate::Orchestrator::finish_elsewhere)),
//! so the chat continues with the result and the person is told once (ADR 0126, 0135).

use async_trait::async_trait;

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
