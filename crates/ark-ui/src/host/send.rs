//! One send to a chat, for every client (ADR 0143): the window's `send`, its `chat_send` alias,
//! and the phone's `chat.send`. A message to an idle chat starts a turn. A message to a chat
//! whose turn is running waits in that chat's queue, kept in the store, and starts the next
//! turn when this one ends, also after a restart. It is never dropped.

use std::sync::Arc;

use serde_json::{json, Value};

use super::{Conv, Host};
use ark_interact::ark_sdk::prelude::ark_core::ExecutionMode;

const QUEUE: &str = "chat_queue";

/// What a client sends to a chat.
pub(crate) struct Message {
    pub text: String,
    /// Questions this turn's actions raise can be answered (a one-shot client says no).
    pub ask: bool,
    /// The chat's model, applied before the turn when not empty.
    pub model: String,
    /// The mode and its revision the client showed; the send is refused when they changed.
    pub mode: Option<(ExecutionMode, u64)>,
    /// Pictures: project files read when the turn starts.
    pub images: Value,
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
        })
    }

    fn has_images(&self) -> bool {
        self.images.as_array().is_some_and(|a| !a.is_empty())
    }
}

/// What became of a message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    Started,
    /// A turn was running: it starts the next one.
    Queued,
}

impl Sent {
    pub(crate) fn answer(&self) -> Value {
        match self {
            Sent::Started => json!({ "started": true }),
            Sent::Queued => json!({ "queued": true }),
        }
    }
}

impl Host {
    /// Send `m` to the chat `conv` (module docs).
    pub(crate) async fn send_message(
        self: &Arc<Self>,
        conv: Arc<Conv>,
        m: Message,
    ) -> anyhow::Result<Sent> {
        anyhow::ensure!(!m.text.trim().is_empty(), "nothing to send");
        if conv.is_running() {
            return self.queue_message(&conv, &m);
        }
        if !m.model.is_empty() {
            let mut ix = conv.ix.lock().await;
            ix.switch_model(&m.model)?;
            conv.note(&ix);
        }
        if let Some((expected, revision)) = m.mode {
            let summary = conv.ix.lock().await.summary();
            anyhow::ensure!(
                summary.execution_mode == expected && summary.execution_mode_revision == revision,
                "the execution mode changed; review it and send again"
            );
        }
        let attachments = self
            .attachments(&conv, &json!({ "images": m.images }))
            .await?;
        match self.start_turn_with(conv.clone(), m.text.clone(), m.ask, attachments) {
            Ok(()) => Ok(Sent::Started),
            // Another client started a turn in between.
            Err(_) if conv.is_running() => self.queue_message(&conv, &m),
            Err(e) => Err(e),
        }
    }

    fn queue_message(&self, conv: &Conv, m: &Message) -> anyhow::Result<Sent> {
        anyhow::ensure!(
            !m.has_images(),
            "the agent is already working; send the pictures when it is done"
        );
        let session = conv.session();
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                let mut items = tx
                    .get_record(QUEUE, &session)?
                    .and_then(|v| v["items"].as_array().cloned())
                    .unwrap_or_default();
                items.push(json!({ "text": m.text, "ask": m.ask }));
                tx.put_record(
                    QUEUE,
                    &session,
                    &json!({ "session": session, "items": items }),
                )?;
                Ok(())
            })?;
        self.emit(json!({ "kind": "sessions", "session": session }));
        Ok(Sent::Queued)
    }

    /// The oldest message waiting for `session`, taken out of its queue.
    fn take_queued(&self, session: &str) -> anyhow::Result<Option<(String, bool)>> {
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                let Some(mut items) = tx
                    .get_record(QUEUE, session)?
                    .and_then(|v| v["items"].as_array().cloned())
                else {
                    return Ok(None);
                };
                if items.is_empty() {
                    tx.delete_record(QUEUE, session)?;
                    return Ok(None);
                }
                let first = items.remove(0);
                if items.is_empty() {
                    tx.delete_record(QUEUE, session)?;
                } else {
                    tx.put_record(
                        QUEUE,
                        session,
                        &json!({ "session": session, "items": items }),
                    )?;
                }
                Ok(Some((
                    first["text"].as_str().unwrap_or_default().to_string(),
                    first["ask"].as_bool().unwrap_or(true),
                )))
            })
    }

    fn put_back(&self, session: &str, text: &str, ask: bool) -> anyhow::Result<()> {
        self.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                let mut items = tx
                    .get_record(QUEUE, session)?
                    .and_then(|v| v["items"].as_array().cloned())
                    .unwrap_or_default();
                items.insert(0, json!({ "text": text, "ask": ask }));
                tx.put_record(
                    QUEUE,
                    session,
                    &json!({ "session": session, "items": items }),
                )?;
                Ok(())
            })
    }

    /// A turn of `session` ended: the next message waiting for it starts the next turn.
    pub(crate) async fn start_queued(self: &Arc<Self>, session: &str) {
        let next = match self.take_queued(session) {
            Ok(Some(next)) => next,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%session, %error, "could not read the chat's queue");
                return;
            }
        };
        let conv = match self.chat_conv(session, "", true).await {
            Ok(conv) => conv,
            Err(error) => {
                tracing::warn!(%session, %error, "a queued message's chat is gone");
                return;
            }
        };
        let (text, ask) = next;
        if self
            .start_turn_with(conv, text.clone(), ask, Default::default())
            .is_err()
        {
            // Someone started a turn first: this one waits for that one to end.
            if let Err(error) = self.put_back(session, &text, ask) {
                tracing::warn!(%session, %error, "could not keep a queued message");
            }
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
            self.start_queued(&session).await;
        }
        Ok(())
    }
}
