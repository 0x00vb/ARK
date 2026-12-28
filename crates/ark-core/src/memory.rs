//! Reviewed corrections scoped to one project. Memory is data, never approval authority.
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{InvocationId, NoteId, ProjectId, SessionId};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MemorySource {
    Person {
        session: SessionId,
    },
    Agent {
        invocation: InvocationId,
    },
    /// A lesson learned for `agent` from what the person did (ADR 0166).
    Learned {
        agent: String,
    },
}

/// Whose work a lesson guides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonScope {
    /// Every agent of the person.
    Person,
    /// Every agent of the project.
    Project,
    /// The one agent.
    Agent,
}

/// What a learned memory adds to a note: when it applies and what it rests on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lesson {
    pub scope: LessonScope,
    /// When it applies: a few words, or `always`.
    pub when: String,
    /// The signal ids it rests on.
    #[serde(default)]
    pub evidence: Vec<String>,
    /// Times the person did what it advises against.
    #[serde(default)]
    pub missed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MemoryState {
    Pending,
    Active,
    Rejected,
    Superseded { by: NoteId },
    Forgotten,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectMemory {
    pub id: NoteId,
    pub project: ProjectId,
    pub topic: String,
    pub body: String,
    pub source: MemorySource,
    pub state: MemoryState,
    #[serde(default)]
    pub replaces: Option<NoteId>,
    #[serde(default)]
    pub reviewed_by: Option<SessionId>,
    /// Set for a learned memory (ADR 0166).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson: Option<Lesson>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}
