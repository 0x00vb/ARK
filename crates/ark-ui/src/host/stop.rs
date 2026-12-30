//! Stopping a task or a chat's turn: one function each, for every way to ask.

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::ark_sdk::prelude::ark_runtime::learn::Signal;
use ark_interact::orchestration::Control;
use ark_interact::state_view;

use super::{Conv, Host, CANCEL_WAIT};

impl Host {
    /// Ask `orchestrator` to stop `task`. The stop is requested at once; a turn that cannot be
    /// cut short (a model call that has to finish) ends later, and the caller must not wait for
    /// it: `None` says it is still stopping.
    pub(super) async fn stop_task(
        &self,
        orchestrator: &Orchestrator,
        task: &str,
    ) -> Option<anyhow::Result<()>> {
        let live = orchestrator
            .task(task)
            .is_some_and(|t| state_view::task(t.state).live);
        let cancel = Control::Cancel {
            task: task.to_string(),
        };
        let done = tokio::time::timeout(CANCEL_WAIT, self.control_on(orchestrator, cancel)).await;
        if live && done.as_ref().map_or(true, Result::is_ok) {
            let task = task.to_string();
            self.learn_in_task(&task, Signal::Stopped { task: task.clone() });
        }
        done.ok().map(|done| done.map(drop))
    }
}

/// Stop the turn `conv` runs and wait for what it already committed. False: none runs.
pub(super) async fn stop_turn(conv: &Conv) -> std::io::Result<bool> {
    let token = conv
        .running
        .lock()
        .unwrap()
        .as_ref()
        .map(|r| r.ctl.cancel.clone());
    let Some(token) = token else {
        return Ok(false);
    };
    token.cancel_and_wait().await?;
    Ok(true)
}
