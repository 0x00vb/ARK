//! Terminal writes sent without waiting for each other's answers may arrive out of order:
//! each waits here for its turn, so the shell reads keys as typed, each once.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;

/// How long a write waits for the ones before it.
const WAIT: Duration = Duration::from_secs(5);

/// The next sequence number (from 1) of each stream of writes.
#[derive(Default)]
pub(super) struct WriteOrder(Mutex<HashMap<String, watch::Sender<u64>>>);

/// The window's name for its stream of writes, when it orders them: it does not wait then.
pub(super) fn stream(input: &Value) -> Option<&str> {
    input["stream"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 64)
}

impl WriteOrder {
    fn next(&self, key: &str) -> watch::Sender<u64> {
        let mut all = self.0.lock().unwrap();
        all.entry(key.to_string())
            .or_insert_with(|| watch::Sender::new(1))
            .clone()
    }

    /// Wait until every write of `key` before `sequence` went through.
    pub(super) async fn turn(&self, key: &str, sequence: u64) -> anyhow::Result<()> {
        let mut next = self.next(key).subscribe();
        let waited = tokio::time::timeout(WAIT, next.wait_for(|n| *n >= sequence)).await;
        anyhow::ensure!(
            matches!(waited, Ok(Ok(_))),
            "an earlier Terminal write did not arrive"
        );
        Ok(())
    }

    /// Run `write` as number `sequence` of `key`, once.
    pub(super) fn once(
        &self,
        key: &str,
        sequence: u64,
        write: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let mut done = Err(anyhow::anyhow!(
            "that Terminal write is duplicate or out of order"
        ));
        self.next(key).send_if_modified(|next| {
            if *next != sequence {
                return false;
            }
            done = write();
            if done.is_ok() {
                *next += 1;
            }
            done.is_ok()
        });
        done
    }

    /// `key`'s writes up to `sequence` were taken.
    pub(super) fn passed(&self, key: &str, sequence: u64) {
        self.next(key).send_if_modified(|next| {
            let ahead = sequence + 1 > *next;
            *next = (*next).max(sequence + 1);
            ahead
        });
    }

    /// Drop the streams whose key starts with `prefix` (their terminal closed).
    pub(super) fn forget(&self, prefix: &str) {
        self.0
            .lock()
            .unwrap()
            .retain(|key, _| !key.starts_with(prefix));
    }
}
