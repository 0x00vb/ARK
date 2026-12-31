//! The turns of an agent's chat as a client reads them: what it said between its actions, the
//! steps under each in the window's words, and the words it is writing. Everything is read from
//! what the window reads (`OrchEvent::said`, `describe`, the task's `writing`); nothing is kept.

use std::collections::HashMap;

use ark_interact::activity::{describe, ActivityKind};
use ark_interact::ark_orchestrate::{EventKind, OrchEvent, TaskRecord, TaskState};
use ark_interact::orchestration::event_line;
use ark_interact::Labels;
use ark_protocol::{ConversationTurn, LiveWords, TurnPart};
use ark_store::scrub_text;

use super::agent_conversations::ClientAgent;
use super::Host;

/// Step labels one part keeps (its last ones) and one read carries (the newest ones). What was
/// said is never cut, and `step_count` counts every step.
const LABELS_PER_PART: usize = 5;
const LABELS_PER_READ: usize = 200;

impl Host {
    /// The turns among the last 50 of `tasks` (one chat's, oldest first) that said or did
    /// something.
    pub(crate) fn client_turns(
        &self,
        entry: &ClientAgent,
        tasks: &[TaskRecord],
    ) -> anyhow::Result<Vec<ConversationTurn>> {
        let orchestrator = self.siblings.project_orchestrator(&entry.project.id)?;
        let shown = &tasks[tasks.len().saturating_sub(50)..];
        let ids: Vec<&str> = shown.iter().map(|task| task.id.as_str()).collect();
        let trace = orchestrator.tasks_trace(&ids)?;
        let mut turns = Vec::new();
        // The message a turn with none of its own (a continuation) follows.
        let mut before = None;
        for task in shown {
            let input = task
                .continues
                .is_none()
                .then(|| format!("{}-input", task.id));
            let after = input.clone().or_else(|| before.clone());
            let ended = task.state.is_final() || task.state == TaskState::Suspended;
            before = if ended {
                Some(format!("{}-answer", task.id))
            } else {
                input.or(before)
            };
            let events = trace.iter().filter(|e| e.kind.concerns_task(&task.id));
            let parts = parts(&self.labels, events);
            let writing = (!ended)
                .then(|| orchestrator.writing(&task.id))
                .flatten()
                .filter(|words| !words.trim().is_empty())
                .map(|words| scrub_text(&words));
            if parts.is_empty() && writing.is_none() {
                continue;
            }
            turns.push(ConversationTurn {
                id: task.id.clone(),
                after,
                parts,
                writing,
                running: !ended,
            });
        }
        cap(&mut turns);
        Ok(turns)
    }

    /// All `agent` has written so far in `task`, for the chat a client has it open in.
    pub(crate) fn client_live_words(
        &self,
        project: &str,
        agent: &str,
        task: &str,
    ) -> Option<LiveWords> {
        let entry = self
            .client_agent(&format!("agent:{project}:{agent}"))
            .ok()??;
        let orchestrator = self.siblings.project_orchestrator(&entry.project.id).ok()?;
        let record = orchestrator.task(task)?;
        if record.conversation.is_some() {
            return None;
        }
        let chat = match &record.thread {
            Some(thread) if entry.agent.session.as_ref() != Some(thread) => thread.clone(),
            _ => entry.id(),
        };
        Some(LiveWords {
            chat,
            turn: task.to_string(),
            text: scrub_text(&orchestrator.writing(task)?),
        })
    }
}

/// Keep the newest labels of a whole read.
fn cap(turns: &mut [ConversationTurn]) {
    let mut left = LABELS_PER_READ;
    for part in turns
        .iter_mut()
        .rev()
        .flat_map(|t| t.parts.iter_mut().rev())
    {
        part.steps.drain(..part.steps.len().saturating_sub(left));
        left -= part.steps.len();
    }
}

fn parts<'a>(labels: &Labels, events: impl Iterator<Item = &'a OrchEvent>) -> Vec<TurnPart> {
    let empty = |said| TurnPart {
        said,
        steps: Vec::new(),
        step_count: 0,
    };
    let mut parts: Vec<TurnPart> = Vec::new();
    for event in events {
        if let Some(said) = &event.said {
            parts.push(empty(Some(scrub_text(said))));
        }
        let Some(label) = step(labels, &event.kind) else {
            continue;
        };
        if parts.is_empty() {
            parts.push(empty(None));
        }
        let part = parts.last_mut().expect("just pushed");
        part.step_count += 1;
        part.steps.push(scrub_text(&label));
        if part.steps.len() > LABELS_PER_PART {
            part.steps.remove(0);
        }
    }
    parts
}

/// The window's line for an event that it draws as a step of a turn.
fn step(labels: &Labels, kind: &EventKind) -> Option<String> {
    use ActivityKind as K;
    match kind {
        EventKind::Agent { event, .. } => {
            let activity = describe(labels, &HashMap::new(), event)?;
            matches!(
                activity.kind,
                K::Tool
                    | K::Retrieval
                    | K::Reuse
                    | K::Capability
                    | K::Present
                    | K::Plan
                    | K::State
                    | K::Note
                    | K::Steered
                    | K::Warning
                    | K::Stopped
            )
            .then_some(activity.label)
        }
        EventKind::TaskCreated { .. }
        | EventKind::TaskQueued { .. }
        | EventKind::TaskStarted { .. }
        | EventKind::TaskWaiting { .. }
        | EventKind::TaskResumed { .. }
        | EventKind::TaskFinished { .. }
        | EventKind::Message { .. }
        | EventKind::Asked { .. }
        | EventKind::Answered { .. } => None,
        kind => event_line(kind).map(|(line, _)| line.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_chat_keeps_every_word_and_count_and_the_newest_labels() {
        let part = TurnPart {
            said: Some("Still going.".into()),
            steps: vec!["Read a file".into(); LABELS_PER_PART],
            step_count: 40,
        };
        let mut turns: Vec<_> = (0..50)
            .map(|n| ConversationTurn {
                id: n.to_string(),
                after: None,
                parts: vec![part.clone(), part.clone()],
                writing: None,
                running: false,
            })
            .collect();
        cap(&mut turns);
        let parts = || turns.iter().flat_map(|t| &t.parts);
        assert_eq!(
            parts().map(|p| p.steps.len()).sum::<usize>(),
            LABELS_PER_READ
        );
        assert!(parts().all(|p| p.said.is_some() && p.step_count == 40));
        assert!(turns[0].parts[0].steps.is_empty());
        assert_eq!(turns[49].parts[1].steps.len(), LABELS_PER_PART);
    }
}
