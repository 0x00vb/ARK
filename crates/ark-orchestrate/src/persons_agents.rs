//! The person's agents across their projects and computers, for the agent they ask on their own
//! chat turn (ADR 0175). An app that holds several projects gives a [`PersonsAgents`]; without
//! one, no agent is offered `agents.list`.
//!
//! The orchestrator checks that it is the person's own turn before every call, so a seam is not
//! reached by work that only looks like it.

use ark_core::ExecutionMode;
use async_trait::async_trait;
use serde::Serialize;

/// One chat of an agent and the mode it runs in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatMode {
    pub chat: String,
    /// `None` for a chat on another computer: its mode is not kept here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ExecutionMode>,
}

/// One of the person's agents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersonAgent {
    pub name: String,
    /// The top project it belongs to.
    pub project: String,
    /// The folder it works in, when it has one of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// `None` when it uses the model of whoever starts it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub chats: Vec<ChatMode>,
    /// Whether it may change things on its own, outside a chat the person is in.
    pub acts_alone: bool,
    pub groups: Vec<String>,
    /// What the person calls the computer that holds it.
    pub computer: String,
    /// Its computer does not answer now; what is listed is what was last known.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub away: bool,
}

/// Why a call on the person's agents did not happen. A card reads the kind, never the text. The
/// model is told a fixed line: what went wrong is kept in the logs, not shown to it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AgentsError {
    #[error("only the person's own message can ask for this")]
    NotPersonTurn,
    #[error("the list of agents is not available now")]
    Unavailable,
}

/// Agents `agents.list` gives at once; the answer says how many more there are.
pub const AGENTS_LISTED: usize = 50;

/// Reaches the person's agents in every top project.
#[async_trait]
pub trait PersonsAgents: Send + Sync {
    /// Every live agent of the person, in every project, on this computer and on the ones
    /// linked to it. From what the app keeps: no call to another computer. Most recently
    /// changed first. Of this computer's agents only the first [`AGENTS_LISTED`] have their
    /// chats read from the store; an agent elsewhere carries the chat titles kept in memory.
    async fn list(&self) -> Result<Vec<PersonAgent>, AgentsError>;
}
