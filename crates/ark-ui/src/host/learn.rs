//! What the person did, kept as signals for the agent to learn from (ADR 0166). Called only
//! where the person's own operation ends: never from a function an agent or a restore reaches.

use ark_interact::ark_sdk::prelude::ark_core::ProjectId;
use ark_interact::ark_sdk::prelude::ark_runtime::learn::{self, Signal};

use super::Host;

impl Host {
    /// Keep `signal` for the agent whose own project is `scope`.
    pub(super) fn learn_in(&self, scope: &str, signal: Signal) {
        if let Err(error) = learn::record(&self.engine.store, &ProjectId(scope.to_string()), signal)
        {
            tracing::warn!(scope, %error, "could not record what the person did");
        }
    }

    /// Keep `signal` for the agent that owns `task`.
    pub(super) fn learn_in_task(&self, task: &str, signal: Signal) {
        let scope = self.orchs.list().into_iter().find_map(|o| {
            let owner = o.task(task)?.owner;
            Some(o.agent(&owner)?.scope)
        });
        if let Some(scope) = scope {
            self.learn_in(&scope, signal);
        }
    }

    /// The task and approval class of the open question a task keeps with id `question`.
    pub(super) fn kept_question(&self, question: &str) -> Option<(String, String)> {
        self.orchs.list().iter().find_map(|o| {
            o.questions().into_iter().find_map(|t| {
                let q = t.question.as_ref().filter(|q| q.id == question)?;
                Some((t.id.clone(), q.request.class.clone()))
            })
        })
    }

    /// The person changed the model of `chat` to `to`: kept when the chat has a turn.
    pub(super) fn learn_model_change(&self, chat: &str, to: &str) {
        let Ok(Some(session)) = self.engine.store.get_session(chat) else {
            return;
        };
        if session["turn_count"].as_u64().unwrap_or(0) == 0 {
            return;
        }
        if let Some(project) = session["project"].as_str() {
            let signal = Signal::ModelChanged {
                chat: chat.to_string(),
                to: to.to_string(),
            };
            self.learn_in(project, signal);
        }
    }
}
