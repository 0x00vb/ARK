//! The person's agents across their projects and computers, for the agent they ask on their own
//! chat turn (ADR 0175). An app that holds several projects gives a [`PersonsAgents`]; without
//! one, no agent is offered `agents.list`.
//!
//! The orchestrator checks that it is the person's own turn before every call, so a seam is not
//! reached by work that only looks like it.

use ark_core::{ApprovalItem, ExecutionMode};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// One chat of an agent and the mode it runs in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatMode {
    pub chat: String,
    /// `None` for a chat on another computer: its mode is not kept here. The model reads it in
    /// the app's words: Plan, Ask first, Auto.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "mode_in_words"
    )]
    pub mode: Option<ExecutionMode>,
}

fn mode_in_words<S: serde::Serializer>(
    mode: &Option<ExecutionMode>,
    out: S,
) -> Result<S::Ok, S::Error> {
    match mode {
        Some(mode) => out.serialize_str(mode.word()),
        None => out.serialize_none(),
    }
}

/// One of the person's agents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersonAgent {
    /// The title the person gave it, as the sidebar shows it; the name when it has none.
    pub name: String,
    /// Its own name, when that is not its title. A call names the agent by either; two agents of
    /// one project with one title are told apart only by this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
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
    /// A project, agent or chat the person has no live agent for.
    #[error("no agent, project or chat of the person has that name; read agents.list again")]
    NoSuchAgent,
    /// Two agents of one project go by the name or title asked for: neither is guessed.
    #[error(
        "two agents in that project go by that name; name the one you mean by its id or title from agents.list, or, when they share both, the person renames one"
    )]
    SameName,
    /// The asking agent: it never changes its own chats, whichever chat it is asked in.
    #[error("an agent cannot change its own chats or whether it acts alone. Another agent can, when the person asks it in that agent's chat")]
    Itself,
    /// The value was not the one the person was shown when the change applied.
    #[error("{agent} was changed since the person was asked, so it was left as it is")]
    ChangedSince { agent: String },
    /// An agent on another computer: its changes are asked there. Every row of the call was.
    #[error("those agents are on {place}: the person asks for this in a chat on {place}")]
    Refused { place: String },
    /// Every agent is already as asked.
    #[error("every agent is already as asked; nothing to change")]
    Unchanged,
    /// The agent was deleted after the person was asked.
    #[error("{agent} was deleted, so it was left as it is")]
    Ended { agent: String },
    /// The agent moved to another computer after the person was asked.
    #[error("{agent} is on {place} now, so it was left as it is")]
    MovedTo { agent: String, place: String },
}

impl AgentsError {
    /// An agent a call left as it was, for a front-end to word: the agent, why (`changed`,
    /// `ended` or `moved`) and where it is now. The model reads `why` too, never the kind alone.
    pub fn left_json(&self) -> serde_json::Value {
        use serde_json::json;
        match self {
            AgentsError::ChangedSince { agent } => {
                json!({ "agent": agent, "kind": "changed", "why": self.to_string() })
            }
            AgentsError::Ended { agent } => {
                json!({ "agent": agent, "kind": "ended", "why": self.to_string() })
            }
            AgentsError::MovedTo { agent, place } => {
                json!({ "agent": agent, "kind": "moved", "place": place, "why": self.to_string() })
            }
            other => json!({ "why": other.to_string() }),
        }
    }
}

/// Who asks: the agent, its top project and the chat the person typed in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asker {
    pub project: String,
    pub agent: String,
    pub chat: Option<String>,
}

/// One change as a model names it: the agent and what it should become, never what it is now.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Ask {
    pub agent: String,
    /// The project as `agents.list` gives it.
    pub project: String,
    #[serde(flatten)]
    pub want: Want,
}

/// What a model wants changed.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "setting", rename_all = "snake_case")]
pub enum Want {
    /// A chat of the agent, named as `agents.list` gives it.
    ChatMode {
        chat: String,
        to: ExecutionMode,
    },
    ActsAlone {
        to: Acts,
    },
}

/// Whether an agent may change things with nobody in its chat, as a model says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acts {
    Alone,
    Ask,
}

impl Acts {
    pub fn alone(self) -> bool {
        self == Acts::Alone
    }
}

/// One change as the person is shown it and as it applies: what it is now (`from`), and what
/// the person allows it to become (`to`). It applies only while the value is still `from`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub agent: String,
    /// The id of the agent's top project.
    pub project: String,
    #[serde(flatten)]
    pub what: Fixed,
}

impl Change {
    /// The change that puts the value back: `from` and `to` swapped.
    pub fn reversed(&self) -> Change {
        let what = match &self.what {
            Fixed::ChatMode {
                chat,
                chat_id,
                from,
                to,
            } => Fixed::ChatMode {
                chat: chat.clone(),
                chat_id: chat_id.clone(),
                from: *to,
                to: *from,
            },
            Fixed::ActsAlone { from, to } => Fixed::ActsAlone {
                from: *to,
                to: *from,
            },
        };
        Change {
            agent: self.agent.clone(),
            project: self.project.clone(),
            what,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "setting", rename_all = "snake_case")]
pub enum Fixed {
    ChatMode {
        chat: String,
        /// The chat's id, so a title that changes or repeats names no other chat.
        chat_id: String,
        from: ExecutionMode,
        to: ExecutionMode,
    },
    ActsAlone {
        from: bool,
        to: bool,
    },
}

/// A call read against the agents as they are now: the changes that can apply, and the rows the
/// person is asked about (a row for an agent on another computer says why it is not changed).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub changes: Vec<Change>,
    pub items: Vec<ApprovalItem>,
}

/// What a call changed, and the agents it left as they were.
#[derive(Clone, Debug)]
pub struct Applied {
    /// The kept record that Undo reads. `None` when nothing changed.
    pub record: Option<String>,
    pub changed: Vec<Change>,
    /// One [`AgentsError::ChangedSince`] per agent left as it was.
    pub left: Vec<AgentsError>,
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

    /// Read the asked changes against the agents now: every name must be one of the person's
    /// live agents on this or another computer, and none the asker's own. Changes to an agent on
    /// another computer are not sent: its row says where to ask. `Err(Refused)` when every row is
    /// one of those.
    async fn resolve_permissions(&self, by: &Asker, asks: &[Ask]) -> Result<Resolved, AgentsError>;

    /// Apply changes as [`Self::resolve_permissions`] gave them, each only while its value is
    /// still `from`, and keep one record of what changed for Undo.
    async fn apply_permissions(
        &self,
        by: &Asker,
        changes: Vec<Change>,
    ) -> Result<Applied, AgentsError>;

    /// The title the person gave an agent, for the words the model and the person read. The
    /// name when it has none or is gone.
    fn title_of(&self, _project: &str, agent: &str) -> String {
        agent.to_string()
    }
}
