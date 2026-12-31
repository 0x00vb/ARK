//! The person's own chat at a provider's usage limit: it goes on by itself at the reset.
//!
//! What it goes on with is first in the chat's queue (`send`), so it survives a restart and
//! what the person writes meanwhile waits behind it. The record here says until when the queue
//! holds. Read and written only while `Host::switching` is held.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{json, Value};

use super::{stop_turn, Conv, Host};
use ark_interact::ark_orchestrate::{limit_retry_at, limit_wait};
use ark_interact::ark_sdk::prelude::{ark_model, ark_runtime, ArkError};
use ark_interact::inspect::TranscriptTurn;

const LIMIT: &str = "chat_limit";

/// The provider and reset time of a turn a usage limit ended.
pub(super) fn limited(error: &ArkError) -> Option<(String, Option<u64>)> {
    match error {
        ArkError::Runtime(ark_runtime::AgentError::UsageLimit {
            provider,
            resets_at_ms,
            ..
        })
        | ArkError::Provider(ark_model::ProviderError::UsageLimit {
            provider,
            resets_at_ms,
            ..
        }) => Some((provider.clone(), *resets_at_ms)),
        _ => None,
    }
}

fn model_of(conv: &Conv) -> Value {
    conv.about.lock().unwrap().summary["model"].clone()
}

impl Host {
    fn limit_record(&self, session: &str) -> Option<Value> {
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| Ok(tx.get_record(LIMIT, session)?))
            .unwrap_or_else(|error| {
                tracing::warn!(%session, %error, "could not read the chat's wait");
                None
            })
    }

    fn keep_limit(&self, session: &str, record: Option<&Value>) -> anyhow::Result<()> {
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                match record {
                    Some(record) => tx.put_record(LIMIT, session, record)?,
                    None => {
                        tx.delete_record(LIMIT, session)?;
                    }
                }
                Ok(())
            })
    }

    /// `Waiting for Claude, until 03:20`, while `session` waits.
    pub(super) fn limit_line(&self, session: &str) -> Option<String> {
        let record = self.limit_record(session)?;
        let until = record["until"].as_u64().filter(|at| *at > 0)?;
        let provider = record["provider"].as_str()?;
        Some(format!("Waiting for {}", limit_wait(provider, until)))
    }

    /// Whether the queue of `session` holds. The reset time passing, or another model chosen
    /// for the chat, ends the hold.
    pub(super) fn limit_holds(&self, session: &str) -> bool {
        let Some(record) = self.limit_record(session) else {
            return false;
        };
        let until = record["until"].as_u64().unwrap_or(0);
        if until == 0 {
            return false;
        }
        let same = self
            .conv_of(session)
            .is_none_or(|conv| model_of(&conv) == record["model"]);
        if same && ark_os::time::now_ms() < until {
            return true;
        }
        self.release_limit(session);
        false
    }

    /// The wait is over. The record stays until a turn ends, to count the waits.
    fn release_limit(&self, session: &str) {
        let Some(mut record) = self.limit_record(session) else {
            return;
        };
        record["until"] = json!(0);
        if let Err(error) = self.keep_limit(session, Some(&record)) {
            tracing::warn!(%session, %error, "could not end the chat's wait");
        }
    }

    /// A turn of `conv` ended. At a usage limit, what goes on with it waits first in the
    /// queue and the line to show is returned. `stored`: the chat kept the turn.
    pub(super) fn limit_turn_ended(
        self: &Arc<Self>,
        conv: &Conv,
        input: &str,
        ask: bool,
        stored: bool,
        limit: Option<(String, Option<u64>)>,
    ) -> Option<String> {
        let session = conv.session();
        let before = self.limit_record(&session);
        let next = limit.and_then(|(provider, resets_at_ms)| {
            let waits = before
                .as_ref()
                .and_then(|r| r["waits"].as_u64())
                .unwrap_or(0)
                + 1;
            let waits = u32::try_from(waits).unwrap_or(u32::MAX);
            let until = limit_retry_at(resets_at_ms, waits, ark_os::time::now_ms())?;
            Some(json!({
                "session": session, "provider": provider, "until": until, "waits": waits,
                "model": model_of(conv),
            }))
        });
        let Some(record) = next else {
            if before.is_some() {
                if let Err(error) = self.keep_limit(&session, None) {
                    tracing::warn!(%session, %error, "could not end the chat's wait");
                }
            }
            return None;
        };
        // A kept turn is continued as the window's Continue does; else it is sent again.
        let text = if stored { "Continue" } else { input };
        if let Err(error) = self
            .queue_first(&session, text, ask)
            .and_then(|()| self.keep_limit(&session, Some(&record)))
        {
            tracing::warn!(%session, %error, "could not keep the chat's wait");
            return None;
        }
        self.watch_limit(session.clone());
        self.limit_line(&session)
    }

    /// Start the queue of `session` once its wait ends.
    pub(super) fn watch_limit(self: &Arc<Self>, session: String) {
        let host = self.clone();
        let watch: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(async move {
            // Also by the runtime's clock; the computer's sleeping stops that one, not the date.
            let left = host
                .limit_record(&session)
                .and_then(|r| r["until"].as_u64())
                .unwrap_or(0)
                .saturating_sub(ark_os::time::now_ms());
            let over = tokio::time::Instant::now() + std::time::Duration::from_millis(left);
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                {
                    let _quiet = host.switching.lock().await;
                    let waits = host
                        .limit_record(&session)
                        .is_some_and(|r| r["until"].as_u64() > Some(0));
                    // Stopped, or already going on.
                    if !waits {
                        return;
                    }
                    if tokio::time::Instant::now() >= over {
                        host.release_limit(&session);
                    }
                    if host.limit_holds(&session) {
                        continue;
                    }
                }
                host.start_queued(&session).await;
                return;
            }
        });
        tokio::spawn(watch);
    }

    /// Stop: the running turn, or the wait for a limit. False: there was neither.
    pub(super) async fn stop_turn_or_wait(
        self: &Arc<Self>,
        conv: &Arc<Conv>,
    ) -> anyhow::Result<bool> {
        Ok(stop_turn(conv).await? || self.stop_limit_wait(&conv.session()).await?)
    }

    /// The chat as a window reads it. A turn that goes on by itself at the reset is a wait,
    /// not an error.
    pub(super) fn chat_transcript(
        &self,
        session: &str,
        before: Option<u32>,
        limit: usize,
    ) -> anyhow::Result<Vec<TranscriptTurn>> {
        let mut turns = ark_interact::interaction::transcript(
            &self.engine,
            &self.labels,
            session,
            before,
            limit,
        )?;
        if before.is_none() {
            if let (Some(line), Some(turn)) = (self.limit_line(session), turns.last_mut()) {
                turn.unfinished = Some(line);
                turn.interrupted = true;
                turn.waiting = true;
                turn.resume = false;
            }
        }
        Ok(turns)
    }

    /// Stop, on a chat that waits: it goes on with nothing. False: it did not wait.
    pub(super) async fn stop_limit_wait(self: &Arc<Self>, session: &str) -> anyhow::Result<bool> {
        {
            let _quiet = self.switching.lock().await;
            if self.limit_line(session).is_none() {
                return Ok(false);
            }
            self.keep_limit(session, None)?;
            self.drop_continuation(session)?;
        }
        self.emit(json!({ "kind": "sessions", "session": session }));
        self.start_queued(session).await;
        Ok(true)
    }
}
