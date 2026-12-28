//! What the person did, kept as signals for an agent to learn from (ADR 0166).
//!
//! A signal is written only where the person acts: a window's or a phone's operation, and the
//! sentence the person typed that ADR 0136 kept. Never inside a function an agent, a restore or
//! a settle also reaches.
use ark_core::ProjectId;
use ark_store::Store;
use serde::{Deserialize, Serialize};

use crate::{memory, scrub_text, AgentError};

/// The `records` kind of a signal; its scope is the agent's own project.
pub const KIND: &str = "learn_signal";
/// Signals kept per agent; the oldest go first.
pub const KEPT: usize = 200;
/// Days a signal is kept at most.
pub const KEPT_DAYS: u64 = 30;
/// Days a signal is kept once a reflect has read it.
pub const READ_DAYS: u64 = 14;

const DAY_MS: u64 = 86_400_000;

/// One thing the person did. Only `Said` carries text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Signal {
    /// A sentence the person typed in their chat with the agent that ADR 0136 kept.
    Said {
        chat: String,
        turn: String,
        text: String,
    },
    /// The person stopped a task.
    Stopped { task: String },
    /// The person changed the model of an agent's chat that has a turn; `to` is the model spec.
    ModelChanged { chat: String, to: String },
    /// The person refused an approval; `class` is its approval class.
    Denied { task: String, class: String },
    /// The person undid a change to a file; `path` is project-relative.
    Undone { path: String },
}

/// A signal as stored.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stored {
    /// The record's id: `list_records` returns only the json.
    pub id: String,
    pub signal: Signal,
    /// Unix milliseconds.
    pub at: u64,
    /// Unix milliseconds of the reflect that read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflected: Option<u64>,
}

/// Longest model spec a signal keeps.
const SPEC_MAX: usize = 200;

/// Keep `signal` in the memory of the agent whose own project is `scope`. Said text that holds
/// a secret word, or that `scrub_text` changes, is dropped, and so is a model spec that
/// `scrub_text` changes (a custom endpoint may name a key) or that is longer than [`SPEC_MAX`].
/// Signals past their age, and those past [`KEPT`], are deleted.
pub fn record(store: &Store, scope: &ProjectId, signal: Signal) -> Result<(), AgentError> {
    match &signal {
        Signal::Said { text, .. } if memory::secret_text(text) || scrub_text(text) != *text => {
            return Ok(())
        }
        Signal::ModelChanged { to, .. } if to.len() > SPEC_MAX || scrub_text(to) != *to => {
            return Ok(())
        }
        _ => {}
    }
    let now = ark_os::time::now_ms();
    let stored = Stored {
        id: uuid::Uuid::new_v4().simple().to_string(),
        signal,
        at: now,
        reflected: None,
    };
    store.put_record(
        KIND,
        &stored.id,
        scope.as_str(),
        &serde_json::to_value(&stored)?,
    )?;
    prune(store, scope, now)
}

/// The signals of `scope`, oldest first.
pub fn signals(store: &Store, scope: &ProjectId) -> Result<Vec<Stored>, AgentError> {
    let mut all = store
        .list_records(KIND, Some(scope.as_str()))?
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<Stored>, _>>()?;
    all.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    Ok(all)
}

fn prune(store: &Store, scope: &ProjectId, now: u64) -> Result<(), AgentError> {
    let all = signals(store, scope)?;
    let excess = all.len().saturating_sub(KEPT);
    for (n, s) in all.iter().enumerate() {
        let old = now.saturating_sub(s.at) > KEPT_DAYS * DAY_MS
            || s.reflected
                .is_some_and(|r| now.saturating_sub(r) > READ_DAYS * DAY_MS);
        if old || n < excess {
            store.delete_record(KIND, &s.id)?;
        }
    }
    Ok(())
}

/// Delete the signals `ids`: what a forgotten lesson rested on is not used again.
pub fn drop_signals(store: &Store, ids: &[String]) -> Result<(), AgentError> {
    for id in ids {
        store.delete_record(KIND, id)?;
    }
    Ok(())
}
