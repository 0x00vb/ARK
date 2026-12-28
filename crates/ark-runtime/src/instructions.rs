//! What the person tells every agent of this runtime (ADR 0171): one text, added to each
//! agent's own instructions. It changes only when the person changes it, so the system prompt
//! stays the same across turns and a provider's prefix cache keeps serving it.

use crate::AgentError;
use ark_store::Store;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, PoisonError};

const KIND: &str = "every_agent_instructions";
const ID: &str = "person";
/// Held from the read of what is kept to the write that depends on it.
static WRITING: Mutex<()> = Mutex::new(());

/// The most characters the text may have, as for one agent's standing instructions.
pub const MAX_CHARS: usize = 4000;

/// The text and when the person wrote it, so the person's computers agree on the newest one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instructions {
    pub text: String,
    #[serde(default)]
    pub at_ms: i64,
}

pub fn read(store: &Store) -> ark_store::Result<Instructions> {
    Ok(store
        .get_record(KIND, ID)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}

fn write(store: &Store, new: &Instructions) -> Result<(), AgentError> {
    if new.text.chars().count() > MAX_CHARS {
        return Err(AgentError::NotAllowed(format!(
            "Keep it under {MAX_CHARS} characters"
        )));
    }
    store.put_record(KIND, ID, "", &serde_json::json!(new))?;
    Ok(())
}

/// Keep what the person wrote here at `now_ms`. Always newer than what was kept, also when
/// another computer's clock runs ahead.
pub fn set(store: &Store, text: &str, now_ms: i64) -> Result<Instructions, AgentError> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = read(store)?;
    let new = Instructions {
        text: text.trim().to_string(),
        at_ms: now_ms.max(kept.at_ms + 1),
    };
    write(store, &new)?;
    Ok(new)
}

/// Take what another of the person's computers keeps when it is newer. Returns what is kept
/// here after it.
pub fn take_newer(store: &Store, theirs: Instructions) -> Result<Instructions, AgentError> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = read(store)?;
    if theirs.at_ms <= kept.at_ms {
        return Ok(kept);
    }
    write(store, &theirs)?;
    Ok(theirs)
}

/// `own`, an agent's instructions, with the person's words for every agent after them.
pub(crate) fn with_everyones(store: &Store, own: &str) -> ark_store::Result<String> {
    let text = read(store)?.text;
    if text.is_empty() {
        return Ok(own.to_string());
    }
    Ok(format!(
        "{own}\n\nWhat the person tells all their agents (where your own role above says otherwise, your role wins):\n{text}"
    ))
}
