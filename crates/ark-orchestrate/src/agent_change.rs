//! The record of one `agents.permissions` call, kept so the person can put it back (ADR 0175).
//! It lives in the store of the computer that holds the agents, for [`KEPT_MS`], and goes on the
//! orchestrator's tick.

use ark_store::Store;
use serde::{Deserialize, Serialize};

use crate::persons_agents::{Asker, Change};

/// The store scope of these records.
pub const SCOPE: &str = "#agent_changes";
/// The store kind of these records.
pub const RECORD: &str = "agent_change";
/// How long Undo stays possible: 30 days.
pub const KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// What one call changed, and who asked for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentChange {
    pub id: String,
    pub at_ms: u64,
    pub by: Asker,
    /// What the call changes, each with the value before and after. Kept before the first
    /// write, then cut to what was changed.
    pub changes: Vec<Change>,
}

impl AgentChange {
    pub fn new(by: Asker, changes: Vec<Change>) -> Self {
        AgentChange {
            id: format!("ac-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
            at_ms: ark_os::time::now_ms(),
            by,
            changes,
        }
    }

    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.at_ms) > KEPT_MS
    }

    pub fn keep(&self, store: &Store) -> ark_store::Result<()> {
        store.put_record(RECORD, &self.id, SCOPE, &serde_json::to_value(self)?)
    }

    /// Delete this record.
    pub fn forget(&self, store: &Store) -> ark_store::Result<()> {
        store.delete_record(RECORD, &self.id).map(|_| ())
    }

    /// The record `id`, unless it is past its time.
    pub fn read(store: &Store, id: &str, now_ms: u64) -> ark_store::Result<Option<AgentChange>> {
        let Some(value) = store.get_record(RECORD, id)? else {
            return Ok(None);
        };
        let change: AgentChange = serde_json::from_value(value)?;
        Ok((!change.expired(now_ms)).then_some(change))
    }
}

/// Delete the records past their time. How many went.
pub fn expire(store: &Store, now_ms: u64) -> ark_store::Result<usize> {
    let mut gone = 0;
    for value in store.list_records(RECORD, Some(SCOPE))? {
        let change: AgentChange = match serde_json::from_value(value) {
            Ok(change) => change,
            Err(error) => {
                tracing::warn!(%error, "an agent change record does not read");
                continue;
            }
        };
        if change.expired(now_ms) && store.delete_record(RECORD, &change.id)? {
            gone += 1;
        }
    }
    Ok(gone)
}
