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
/// Signals past their age, and those past [`KEPT`], are deleted. Returns the new signal's id,
/// or `None` when it was dropped.
pub fn record(
    store: &Store,
    scope: &ProjectId,
    signal: Signal,
) -> Result<Option<String>, AgentError> {
    match &signal {
        Signal::Said { text, .. } if memory::secret_text(text) || scrub_text(text) != *text => {
            return Ok(None)
        }
        Signal::ModelChanged { to, .. } if to.len() > SPEC_MAX || scrub_text(to) != *to => {
            return Ok(None)
        }
        _ => {}
    }
    let now = stamp(ark_os::time::now_ms());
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
    prune(store, scope, now)?;
    Ok(Some(stored.id))
}

/// `now`, or one past the last signal's time when that is not older: signals recorded in one
/// millisecond keep their order.
fn stamp(now: u64) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let (Ok(prev) | Err(prev)) = LAST.fetch_update(Ordering::AcqRel, Ordering::Acquire, |last| {
        Some(now.max(last + 1))
    });
    now.max(prev + 1)
}

/// The signals of `scope`, oldest first.
/// A record that cannot be read is left out and logged: a signal is a hint, and one bad record
/// must not stop the agent's learning. It is not deleted: its key is not known here.
pub fn signals(store: &Store, scope: &ProjectId) -> Result<Vec<Stored>, AgentError> {
    let mut all = Vec::new();
    for value in store.list_records(KIND, Some(scope.as_str()))? {
        match serde_json::from_value::<Stored>(value) {
            Ok(stored) => all.push(stored),
            Err(error) => {
                tracing::warn!(%error, scope = scope.as_str(), "unreadable signal, left out");
            }
        }
    }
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

pub use ark_store::grants_power;

/// A model another than the agent's own to reflect with: `ARK_LEARN_MODEL`, a configured spec
/// such as a local `ollama:` one.
pub fn model_override() -> Option<String> {
    std::env::var("ARK_LEARN_MODEL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The `records` kind of a day's reflect spend; its id is the local date.
pub const DAY_KIND: &str = "learn_day";
/// The `records` kind of the daily cap the person set; its id is [`SETTINGS_ID`].
pub const SETTINGS_KIND: &str = "learn_settings";
const SETTINGS_ID: &str = "cap";
/// The scope of the records that belong to the runtime, not to an agent.
const RUNTIME: &str = "learn";
/// Tokens (input plus output) all reflects of a runtime may use in a local day.
pub const DAY_TOKENS: u64 = 100_000;
/// Days of spend kept.
const DAYS_KEPT: u64 = 30;

/// What reflect used on one local day.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Day {
    pub day: String,
    pub calls: u32,
    pub prompt: u64,
    pub completion: u64,
    /// The model of the latest call.
    #[serde(default)]
    pub model: String,
}

impl Day {
    pub fn tokens(&self) -> u64 {
        self.prompt + self.completion
    }
}

#[derive(Serialize, Deserialize)]
struct Settings {
    tokens: u64,
}

/// Local wall-clock time at `ms`.
fn local(ms: u64) -> time::OffsetDateTime {
    let secs = (ms / 1000) as i64;
    time::OffsetDateTime::from_unix_timestamp(secs + ark_os::time::local_offset(secs))
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

/// The local day of `ms` and the next with their weekdays, `Mon 2026-12-28, tomorrow: Tue
/// 2026-12-29`: a small model that is told only the date gets the weekday wrong.
pub(crate) fn local_today(ms: u64) -> String {
    let at = local(ms);
    let next = at + time::Duration::DAY;
    let day = |d: time::OffsetDateTime| format!("{:.3} {}", d.weekday().to_string(), d.date());
    format!("{}, tomorrow: {}", day(at), day(next))
}

/// The local date of `ms`, `YYYY-MM-DD`.
pub fn local_day(ms: u64) -> String {
    let at = local(ms);
    format!(
        "{:04}-{:02}-{:02}",
        at.year(),
        u8::from(at.month()),
        at.day()
    )
}

/// The daily cap: `ARK_LEARN_TOKENS`, else the person's setting, else [`DAY_TOKENS`]. 0 is off.
pub fn cap(store: &Store) -> Result<u64, AgentError> {
    cap_with(store, std::env::var("ARK_LEARN_TOKENS").ok().as_deref())
}

fn cap_with(store: &Store, env: Option<&str>) -> Result<u64, AgentError> {
    if let Some(value) = env {
        match value.trim().parse() {
            Ok(n) => return Ok(n),
            Err(error) => {
                tracing::warn!(%error, value, "ARK_LEARN_TOKENS is not a number; not used")
            }
        }
    }
    Ok(store
        .get_record(SETTINGS_KIND, SETTINGS_ID)?
        .map(serde_json::from_value::<Settings>)
        .transpose()?
        .map_or(DAY_TOKENS, |s| s.tokens))
}

/// Whether `ARK_LEARN_TOKENS` sets the cap, over the person's own setting.
pub fn cap_from_env() -> bool {
    std::env::var("ARK_LEARN_TOKENS").is_ok_and(|v| v.trim().parse::<u64>().is_ok())
}

/// Set the daily cap; 0 turns learning off.
pub fn set_cap(store: &Store, tokens: u64) -> Result<(), AgentError> {
    store.put_record(
        SETTINGS_KIND,
        SETTINGS_ID,
        RUNTIME,
        &serde_json::to_value(Settings { tokens })?,
    )?;
    Ok(())
}

/// What reflect used on the local day of `now`.
pub fn day(store: &Store, now: u64) -> Result<Day, AgentError> {
    let day = local_day(now);
    Ok(store
        .get_record(DAY_KIND, &day)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or(Day {
            day,
            ..Day::default()
        }))
}

/// Add one call to the day of `now`; days past [`DAYS_KEPT`] are deleted.
pub fn spend(
    store: &Store,
    now: u64,
    prompt: u64,
    completion: u64,
    model: &str,
) -> Result<(), AgentError> {
    let mut today = day(store, now)?;
    today.calls += 1;
    today.prompt += prompt;
    today.completion += completion;
    today.model = model.to_string();
    store.put_record(
        DAY_KIND,
        &today.day,
        RUNTIME,
        &serde_json::to_value(&today)?,
    )?;
    let oldest = local_day(now.saturating_sub(DAYS_KEPT * DAY_MS));
    for old in store.list_records(DAY_KIND, Some(RUNTIME))? {
        if let Some(d) = old
            .get("day")
            .and_then(|d| d.as_str())
            .filter(|d| *d < oldest.as_str())
        {
            store.delete_record(DAY_KIND, d)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_is_the_env_then_the_setting_then_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(cap_with(&store, None).unwrap(), DAY_TOKENS);
        set_cap(&store, 5_000).unwrap();
        assert_eq!(cap_with(&store, None).unwrap(), 5_000);
        assert_eq!(cap_with(&store, Some("not a number")).unwrap(), 5_000);
        assert_eq!(cap_with(&store, Some("0")).unwrap(), 0);
        assert_eq!(cap_with(&store, Some(" 700 ")).unwrap(), 700);
    }

    #[test]
    fn a_days_spend_adds_up_and_old_days_go() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let now = 1_800_000_000_000;
        spend(&store, now - 40 * DAY_MS, 10, 5, "m").unwrap();
        spend(&store, now, 100, 20, "a").unwrap();
        spend(&store, now, 50, 10, "b").unwrap();
        let today = day(&store, now).unwrap();
        assert_eq!(
            (today.calls, today.tokens(), today.model.as_str()),
            (2, 180, "b")
        );
        assert_eq!(day(&store, now - 40 * DAY_MS).unwrap().calls, 0);
        assert_eq!(
            store.list_records(DAY_KIND, Some(RUNTIME)).unwrap().len(),
            1
        );
    }
}
