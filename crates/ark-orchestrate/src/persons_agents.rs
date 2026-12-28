//! The person's agents across their projects and computers, for the agent they ask on their own
//! chat turn (ADR 0175). An app that holds several projects gives a [`PersonsAgents`]; without
//! one, no agent is offered `agents.list`.
//!
//! The orchestrator checks that it is the person's own turn before every call, so a seam is not
//! reached by work that only looks like it.

use ark_core::{ApprovalItem, ExecutionMode};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::spec::AgentSpec;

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
    /// Whether it may change things on its own, outside a chat the person is in. Left out when
    /// it may not, so the model does not read it as the mode of a chat.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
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
    #[error("an agent cannot change its own chats or its scheduled work and work from other agents. Another agent can, when the person asks it in that agent's chat")]
    Itself,
    /// The value was not the one the person was shown when the change applied.
    #[error("{agent} was changed since the person was asked, so it was left as it is")]
    ChangedSince { agent: String },
    /// An agent on another computer that this call does not send to: its changes are asked
    /// there. Every row of the call was.
    #[error("those agents are on {place}: the person asks for this in a chat on {place}")]
    Refused { place: String },
    /// The computer that holds the agent did not answer the change after the person allowed it.
    #[error("{place} did not answer, so {agent} was left as it is")]
    NoAnswer { agent: String, place: String },
    /// The two computers' clocks differ by more than the change allows.
    #[error("the clock of {place} is off, so {agent} was left as it is")]
    ClockOff { agent: String, place: String },
    /// The computer that holds the agent answered that it did not change it.
    #[error("{place} did not change {agent}")]
    NotThere { agent: String, place: String },
    /// The call to the computer that holds the agent failed or its answer did not read: it may
    /// have applied the change.
    #[error("{place} did not answer, so {agent} may not have changed")]
    NotKnown { agent: String, place: String },
    /// Every agent is already as asked.
    #[error("every agent is already as asked; nothing to change")]
    Unchanged,
    /// The agent was deleted after the person was asked.
    #[error("{agent} was deleted, so it was left as it is")]
    Ended { agent: String },
    /// The agent moved to another computer after the person was asked.
    #[error("{agent} is on {place} now, so it was left as it is")]
    MovedTo { agent: String, place: String },
    /// The folder is not one an agent may work in: missing or not a full path, ARK's own data,
    /// the home folder or above it, private to the person (Library, or a hidden part in its
    /// path), or outside the work root. The words give every rule, so the model can tell which
    /// applies to the person.
    #[error("{FOLDER_RULES}")]
    Folder,
    /// A move to a folder that cannot be used, with the folder the agent works in, read when
    /// refused: the person may have undone an earlier move.
    #[error("{FOLDER_RULES}. {agent} works in {now}")]
    FolderStays { agent: String, now: String },
    /// A second move in one turn.
    #[error("agents are moved once in a turn; the person asks again for another move")]
    OncePerTurn,
    /// A name already used by an agent in that project.
    #[error("{agent} already exists in that project; use agents.start to give it work")]
    Exists { agent: String },
    /// A note to an agent that changes things without asking: new work asks, a note would not.
    #[error("{agent} is in Auto for work from other agents; use agents.start to ask it for work")]
    ActsAlone { agent: String },
}

const FOLDER_RULES: &str = "that folder cannot be used. It must already exist, given by its full path (a move may also name a new last folder whose parent exists). Refused: the home folder or one above it, ARK's own data, Library, any folder with a hidden part in its path (a name starting with a dot, such as .attic), and, where the work is kept in one folder, any folder outside it";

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
            AgentsError::NoAnswer { agent, place } => {
                json!({ "agent": agent, "kind": "no_answer", "place": place, "why": self.to_string() })
            }
            AgentsError::ClockOff { agent, place } => {
                json!({ "agent": agent, "kind": "clock", "place": place, "why": self.to_string() })
            }
            AgentsError::NotThere { agent, place } => {
                json!({ "agent": agent, "kind": "not_changed", "place": place, "why": self.to_string() })
            }
            AgentsError::NotKnown { agent, place } => {
                json!({ "agent": agent, "kind": "unknown", "place": place, "why": self.to_string() })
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
    /// The folder the agent works in, as a full path (`agents.move`).
    Folder {
        to: String,
    },
}

/// Whether an agent may change things with nobody in its chat, as a model says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acts {
    #[serde(alias = "alone")]
    Auto,
    #[serde(alias = "ask")]
    Manual,
}

impl Acts {
    pub fn alone(self) -> bool {
        self == Acts::Auto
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
            Fixed::Folder { from, to, .. } => Fixed::Folder {
                from: to.clone(),
                to: from.clone(),
                new: false,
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
    /// The agent's own folder; `None` is the one of its project. `new`: `to` does not exist yet
    /// and the person's yes makes it. Undo moves the agent back and leaves the folder.
    Folder {
        from: Option<String>,
        to: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new: bool,
    },
}

/// An agent on another computer whose chats the person lets go from Auto to Ask first there.
/// Only lowering crosses: a raise is asked by the computer that holds the agent. It is never
/// kept for Undo, because putting it back would be a raise.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lowering {
    pub agent: String,
    /// The title the person gave it, for the words the person reads.
    pub title: String,
    /// The id of the project here that holds the agent's record.
    pub project: String,
    /// The computer that holds it.
    pub place: String,
    /// The titles of its chats, as that computer last listed them. In an answer
    /// ([`Applied::far`]): the chats that went to Ask first.
    pub chats: Vec<String>,
    /// Only in an answer: the chats that the computer left as they were or could not change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_changed: Vec<String>,
}

/// A call read against the agents as they are now: the changes that can apply, and the rows the
/// person is asked about (a row for an agent on another computer says why it is not changed).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub changes: Vec<Change>,
    /// Agents on other computers that go to Ask first once the person allows.
    pub far: Vec<Lowering>,
    pub items: Vec<ApprovalItem>,
}

/// What a call changed, and the agents it left as they were.
#[derive(Clone, Debug)]
pub struct Applied {
    /// The kept record that Undo reads. `None` when nothing changed here.
    pub record: Option<String>,
    pub changed: Vec<Change>,
    /// The agents on other computers that went to Ask first, each with the chats that did and
    /// did not.
    pub far: Vec<Lowering>,
    /// One error per agent left as it was.
    pub left: Vec<AgentsError>,
}

/// An agent as a model names it in another project: `agent in project`, the project as
/// `agents.list` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub agent: String,
    pub project: String,
}

impl Named {
    /// `agent in project` as a model writes it, split at the last ` in `; `None` for a plain name.
    pub fn parse(text: &str) -> Option<Named> {
        Named::splits(text).pop()
    }

    /// Every way `agent in project` can be split at a ` in `, first split first: a project or an
    /// agent may itself be named with ` in `, and only the person's agents say which split is
    /// meant.
    pub fn splits(text: &str) -> Vec<Named> {
        text.match_indices(" in ")
            .filter_map(|(at, said)| {
                let (agent, project) = (text[..at].trim(), text[at + said.len()..].trim());
                (!agent.is_empty() && !project.is_empty()).then(|| Named {
                    agent: agent.to_string(),
                    project: project.to_string(),
                })
            })
            .collect()
    }
}

/// An agent a model asks to make in a project of the person's, with the folder it works in when
/// the model named one. Its spec is the creator's bounds and no more, never acting alone.
#[derive(Clone, Debug)]
pub struct NewAgent {
    pub project: String,
    pub folder: Option<String>,
    pub spec: AgentSpec,
    /// The turn that asked and the request it belongs to: the new agent counts against that
    /// request's creation limit, in whatever project it is made.
    pub task: String,
    pub root: String,
}

/// An agent `agents.create` made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Made {
    pub agent: String,
    pub project: String,
    pub folder: Option<String>,
}

/// Work `agents.start` began in another project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Started {
    pub agent: String,
    pub project: String,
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
    /// live agents on this or another computer, and none the asker's own. Of an agent on another
    /// computer only a chat from Auto to Ask first is sent, once the person allows (`far`); every
    /// other change there is a row that says where to ask. `Err(Refused)` when no row can be
    /// applied and one of them is such a row.
    async fn resolve_permissions(&self, by: &Asker, asks: &[Ask]) -> Result<Resolved, AgentsError>;

    /// Apply changes as [`Self::resolve_permissions`] gave them, each only while its value is
    /// still `from`, and keep one record of what changed here for Undo. `far` goes to the
    /// computers that hold those agents, with no Undo.
    async fn apply_permissions(
        &self,
        by: &Asker,
        changes: Vec<Change>,
        far: Vec<Lowering>,
    ) -> Result<Applied, AgentsError>;

    /// The title the person gave an agent, for the words the model and the person read. The
    /// name when it has none or is gone.
    fn title_of(&self, _project: &str, agent: &str) -> String {
        agent.to_string()
    }

    /// Make `new` in its project on this computer. The agent's first chat is in Ask first and it
    /// never acts alone; a folder that cannot be used (`Folder`) or a name taken (`Exists`)
    /// makes nothing. A project named twice is `NoSuchAgent`: never guessed.
    async fn create_in(&self, new: NewAgent) -> Result<Made, AgentsError>;

    /// Start `objective` for the agent `to` names, in its project on this computer. The work runs
    /// in the stricter of Ask first and the agent's chat, whatever the agent may do alone, and
    /// is not the person's turn. `request` is the same for the same call, so a retry starts
    /// nothing twice. A name or project that names two agents is `NoSuchAgent`. `stand_in` is the
    /// task of the asking project that stands for the work: the app ends it with the work's
    /// answer, so the answer comes back to the asking chat as a colleague's does.
    async fn start_in(
        &self,
        by: &Asker,
        to: &Named,
        objective: &str,
        context: &str,
        request: &str,
        stand_in: &str,
    ) -> Result<Started, AgentsError>;

    /// Leave a short note for the agent `to` names: `true` when it reached work running now,
    /// else it is kept for the agent's next task. `ActsAlone` for an agent that changes things
    /// without asking: its work is started with `start_in`.
    async fn message_in(&self, by: &Asker, to: &Named, text: &str) -> Result<bool, AgentsError>;
}
