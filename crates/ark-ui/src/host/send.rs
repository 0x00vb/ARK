//! One send to a chat, for every client (ADR 0143): the window's `send`, its `chat_send` alias,
//! and the phone's `chat.send`. A message to an idle chat starts a turn. A message to a chat
//! whose turn is running, or that has messages waiting, waits in that chat's queue, kept in the
//! store, and starts a later turn in order, also after a restart. A message that then cannot
//! start is kept in the chat as a failed turn: never dropped without a word.
//!
//! The queue is read and written only while `Host::switching` is held. A turn clears its
//! running mark under that lock too, so "is it running?" and "put it in the queue" are one step
//! for a sender, and "take the oldest and start it" is one step for the turn's end.

use std::sync::Arc;

use serde_json::{json, Value};

use super::{Conv, Host};
use ark_interact::ark_orchestrate::OrchError;
use ark_interact::ark_sdk::prelude::ark_core::ExecutionMode;
use ark_interact::ark_sdk::prelude::ark_runtime::per_agent::{
    owners_call, serving, serving_peer, started_by_owner,
};

const QUEUE: &str = "chat_queue";
/// The turn does not start in a mode other than the one the client showed.
pub(super) const MODE_CHANGED: &str = "the execution mode changed; review it and send again";

/// What a client sends to a chat.
pub(crate) struct Message {
    pub text: String,
    /// Questions this turn's actions raise can be answered (a one-shot client says no).
    pub ask: bool,
    /// The chat's model, applied before the turn when not empty.
    pub model: String,
    /// The mode and its revision the client showed; the turn does not start when they changed.
    pub mode: Option<(ExecutionMode, u64)>,
    /// Pictures: project files read when the turn starts.
    pub images: Value,
    /// A client's own id for this message: a retry of it is queued once.
    pub request: Option<String>,
    /// False: a client that follows its turn live (the terminal) is refused while the chat is
    /// busy, as before, instead of queued.
    pub queue: bool,
}

impl Message {
    pub(crate) fn from_params(params: &Value) -> anyhow::Result<Message> {
        let mode = match params.get("execution_mode") {
            Some(mode) => Some((
                serde_json::from_value(mode.clone())?,
                params["execution_mode_revision"].as_u64().unwrap_or(0),
            )),
            None => None,
        };
        Ok(Message {
            text: params["text"].as_str().unwrap_or_default().to_string(),
            ask: params["ask"].as_bool().unwrap_or(true),
            model: params["model"].as_str().unwrap_or_default().to_string(),
            mode,
            images: params["images"].clone(),
            request: None,
            queue: params["queue"].as_bool().unwrap_or(true),
        })
    }

    /// What `chat_send` on another computer takes: every field, so one added to the message
    /// cannot be left behind.
    pub(super) fn params(&self, session: &str) -> Value {
        // `request` is a phone's receipt for a chat of this runtime; `chat_send` reads none.
        let Message {
            text,
            ask,
            model,
            mode,
            images,
            request: _,
            queue,
        } = self;
        let mut params = json!({
            "session": session, "text": text, "ask": ask, "model": model, "queue": queue,
        });
        if let Some((mode, revision)) = mode {
            params["execution_mode"] = json!(mode);
            params["execution_mode_revision"] = json!(revision);
        }
        if self.has_images() {
            params["images"] = images.clone();
        }
        params
    }

    fn has_images(&self) -> bool {
        self.images.as_array().is_some_and(|a| !a.is_empty())
    }

    fn item(&self) -> Value {
        json!({
            "text": self.text,
            "ask": self.ask,
            "model": self.model,
            "mode": self.mode.map(|(mode, _)| mode),
            "revision": self.mode.map(|(_, revision)| revision),
            "request": self.request,
            "peer": serving_peer(),
            "owners": owners_call(),
        })
    }

    fn of_item(item: &Value) -> Message {
        let mode = serde_json::from_value::<ExecutionMode>(item["mode"].clone())
            .ok()
            .map(|mode| (mode, item["revision"].as_u64().unwrap_or(0)));
        Message {
            text: item["text"].as_str().unwrap_or_default().to_string(),
            ask: item["ask"].as_bool().unwrap_or(true),
            model: item["model"].as_str().unwrap_or_default().to_string(),
            mode,
            images: Value::Null,
            request: item["request"].as_str().map(str::to_string),
            queue: true,
        }
    }
}

/// What became of a message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    Started,
    /// A turn was running or others waited: it starts a later turn, in order.
    Queued,
    /// Queued behind a wait for a usage limit, with the line that says so.
    Held(String),
}

impl Sent {
    pub(crate) fn answer(&self) -> Value {
        match self {
            Sent::Started => json!({ "started": true }),
            Sent::Queued => json!({ "queued": true }),
            Sent::Held(line) => json!({ "queued": true, "waiting": line }),
        }
    }
}

/// Whose a waiting message is: another computer's, and the owner's. One that does not say is
/// another computer's; one kept before it said whether it is the owner's (`owners`) is theirs
/// when this computer's own window or a paired device sent it.
fn sender(item: &Value) -> (bool, bool) {
    let peer = item["peer"] != json!(false);
    (peer, item["owners"].as_bool().unwrap_or(!peer))
}

impl Host {
    /// Send `m` to the chat `conv` (module docs). The caller holds `self.switching`. Boxed: it
    /// is awaited inside the host's large call future.
    pub(super) fn send_message(
        self: &Arc<Self>,
        conv: Arc<Conv>,
        m: Message,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<Sent>> + Send + '_>>
    {
        Box::pin(self.send_message_inner(conv, m))
    }

    async fn send_message_inner(
        self: &Arc<Self>,
        conv: Arc<Conv>,
        m: Message,
    ) -> anyhow::Result<Sent> {
        anyhow::ensure!(!m.text.trim().is_empty(), "nothing to send");
        let session = conv.session();
        if conv.is_running() || !self.queue_items(&session)?.is_empty() {
            anyhow::ensure!(m.queue, "the agent is already working");
            self.queue_message(&session, &m)?;
            // Messages waited for a turn that has ended: the oldest starts now.
            if !conv.is_running() {
                // Another model chosen with the message ends a wait for a usage limit.
                if !m.model.is_empty() && self.limit_line(&session).is_some() {
                    let mut ix = conv.ix.lock().await;
                    ix.switch_model(&m.model)?;
                    conv.note(&ix);
                }
                self.drain_locked(&session).await;
            }
            // Held by a usage limit, it says so, as the turn before it does.
            return Ok(match self.limit_line(&session) {
                Some(line) => Sent::Held(line),
                None => Sent::Queued,
            });
        }
        self.start_message(conv, m).await?;
        Ok(Sent::Started)
    }

    /// Start a turn with `m` on the idle chat `conv`.
    async fn start_message(self: &Arc<Self>, conv: Arc<Conv>, m: Message) -> anyhow::Result<()> {
        if !m.model.is_empty() {
            let mut ix = conv.ix.lock().await;
            ix.switch_model(&m.model)?;
            conv.note(&ix);
        }
        if let Some((expected, revision)) = m.mode {
            let summary = conv.ix.lock().await.summary();
            anyhow::ensure!(
                summary.execution_mode == expected && summary.execution_mode_revision == revision,
                MODE_CHANGED
            );
        }
        let attachments = self
            .attachments(&conv, &json!({ "images": m.images }))
            .await?;
        self.start_turn_with(conv, m.text, m.ask, attachments)
    }

    fn queue_items(&self, session: &str) -> anyhow::Result<Vec<Value>> {
        Ok(self
            .engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| Ok(tx.get_record(QUEUE, session)?))?
            .and_then(|v| v["items"].as_array().cloned())
            .unwrap_or_default())
    }

    /// Whether a message waits in any chat's queue.
    pub(super) fn any_queued(&self) -> anyhow::Result<bool> {
        Ok(!self
            .engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| Ok(tx.list_records(QUEUE)?))?
            .is_empty())
    }

    /// Whether any message waits in `session`'s queue.
    pub(super) fn is_any_queued(&self, session: &str) -> anyhow::Result<bool> {
        Ok(!self.queue_items(session)?.is_empty())
    }

    /// Whether the message a client sent as `request` still waits in `session`'s queue.
    pub(super) fn is_queued(&self, session: &str, request: &str) -> anyhow::Result<bool> {
        Ok(self
            .queue_items(session)?
            .iter()
            .any(|item| item["request"] == request))
    }

    fn queue_message(&self, session: &str, m: &Message) -> anyhow::Result<()> {
        anyhow::ensure!(
            !m.has_images(),
            "the agent is already working; send the pictures when it is done"
        );
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                let mut items = tx
                    .get_record(QUEUE, session)?
                    .and_then(|v| v["items"].as_array().cloned())
                    .unwrap_or_default();
                // A client's retry of a message already waiting.
                if m.request.is_some()
                    && items.iter().any(|item| item["request"] == json!(m.request))
                {
                    return Ok(());
                }
                items.push(m.item());
                tx.put_record(
                    QUEUE,
                    session,
                    &json!({ "session": session, "items": items }),
                )?;
                Ok(())
            })?;
        self.emit(json!({ "kind": "sessions", "session": session }));
        Ok(())
    }

    /// What goes on with a turn a usage limit ended: before anything written meanwhile.
    pub(super) fn queue_first(&self, session: &str, text: &str, ask: bool) -> anyhow::Result<()> {
        let mut item = Message {
            text: text.to_string(),
            ask,
            model: String::new(),
            mode: None,
            images: Value::Null,
            request: None,
            queue: true,
        }
        .item();
        item["continuation"] = json!(true);
        self.edit_queue(session, |items| {
            items.retain(|i| i["continuation"] != json!(true));
            items.insert(0, item);
        })
    }

    pub(super) fn drop_continuation(&self, session: &str) -> anyhow::Result<()> {
        self.edit_queue(session, |items| {
            items.retain(|i| i["continuation"] != json!(true));
        })
    }

    fn edit_queue(&self, session: &str, edit: impl FnOnce(&mut Vec<Value>)) -> anyhow::Result<()> {
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                let mut items = tx
                    .get_record(QUEUE, session)?
                    .and_then(|v| v["items"].as_array().cloned())
                    .unwrap_or_default();
                edit(&mut items);
                if items.is_empty() {
                    tx.delete_record(QUEUE, session)?;
                } else {
                    tx.put_record(
                        QUEUE,
                        session,
                        &json!({ "session": session, "items": items }),
                    )?;
                }
                Ok(())
            })
    }

    /// The oldest waiting message of `session` has started or failed: it leaves the queue.
    fn drop_oldest(&self, session: &str) -> anyhow::Result<()> {
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                let mut items = tx
                    .get_record(QUEUE, session)?
                    .and_then(|v| v["items"].as_array().cloned())
                    .unwrap_or_default();
                if !items.is_empty() {
                    items.remove(0);
                }
                if items.is_empty() {
                    tx.delete_record(QUEUE, session)?;
                } else {
                    tx.put_record(
                        QUEUE,
                        session,
                        &json!({ "session": session, "items": items }),
                    )?;
                }
                Ok(())
            })
    }

    /// A turn of `session` ended: the oldest message waiting starts the next turn.
    pub(super) async fn start_queued(self: &Arc<Self>, session: &str) {
        let _quiet = self.switching.lock().await;
        self.drain_locked(session).await;
    }

    /// The oldest message of `session` starts a turn, with `switching` held. It leaves the
    /// queue only once its turn started (a crash in between runs it again rather than lose
    /// it), or once it failed, kept in the chat as a failed turn.
    async fn drain_locked(self: &Arc<Self>, session: &str) {
        if self.limit_holds(session) {
            return;
        }
        let oldest = match self.queue_items(session) {
            Ok(items) => items.into_iter().next(),
            Err(error) => {
                tracing::warn!(%session, %error, "could not read the chat's queue");
                return;
            }
        };
        let Some(item) = oldest else { return };
        let conv = match self.chat_conv(session, "", true).await {
            Ok(conv) => conv,
            Err(error) => {
                // The chat is gone: there is nowhere to send it or to show it.
                tracing::warn!(%session, %error, "a waiting message's chat is gone");
                if let Err(error) = self.drop_oldest(session) {
                    tracing::warn!(%session, %error, "could not update the chat's queue");
                }
                return;
            }
        };
        // Its end takes the next one.
        if conv.is_running() {
            return;
        }
        let m = Message::of_item(&item);
        let text = m.text.clone();
        let (peer, owners) = sender(&item);
        let start = serving(peer, self.start_message(conv.clone(), m));
        let started = started_by_owner(owners, start).await;
        if let Err(error) = &started {
            // The app is closing to restart: the message stays queued and starts after the
            // relaunch (`resume_chat_queues`).
            if matches!(
                error.downcast_ref::<OrchError>(),
                Some(OrchError::Restarting)
            ) {
                return;
            }
            let mut ix = conv.ix.lock().await;
            if let Err(error) = ix.record_unsent(&text, &error.to_string()) {
                tracing::warn!(%session, %error, "could not keep a message that did not start");
            }
            conv.note(&ix);
        }
        if let Err(error) = self.drop_oldest(session) {
            tracing::warn!(%session, %error, "could not update the chat's queue");
        }
        if started.is_err() {
            self.emit(json!({ "kind": "sessions", "session": session }));
            // The next one may start.
            Box::pin(self.drain_locked(session)).await;
        }
    }

    /// After a restart: every chat with messages waiting starts its next turn.
    pub(crate) async fn resume_chat_queues(self: &Arc<Self>) -> anyhow::Result<()> {
        let sessions: Vec<String> = self
            .engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| Ok(tx.list_records(QUEUE)?))?
            .into_iter()
            .filter_map(|v| v["session"].as_str().map(str::to_string))
            .collect();
        for session in sessions {
            if self.limit_line(&session).is_some() {
                self.watch_limit(session.clone());
            }
            self.start_queued(&session).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_kept_before_it_said_whose_it_is_is_the_owners_only_when_sent_here() {
        assert_eq!(sender(&json!({ "peer": false })), (false, true));
        assert_eq!(sender(&json!({ "peer": true })), (true, false));
        assert_eq!(sender(&json!({})), (true, false));
        assert_eq!(
            sender(&json!({ "peer": true, "owners": true })),
            (true, true)
        );
        assert_eq!(
            sender(&json!({ "peer": false, "owners": false })),
            (false, false)
        );
    }
}
