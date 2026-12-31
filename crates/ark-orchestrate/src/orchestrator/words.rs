//! What an agent says while it works: gathered from its streamed text, kept on the event of the
//! action it came before ([`OrchEvent::said`]), and for older events read from the calls' records.

use std::collections::HashMap;

use ark_core::ProjectId;
use ark_runtime::HarnessEvent;

use super::Inner;
use crate::event::{EventKind, OrchEvent};
use crate::OrchError;

/// The words of a running task that no action has ended yet.
#[derive(Default)]
pub(crate) struct Writing(String);

impl Writing {
    pub fn text(&self) -> &str {
        &self.0
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Follow the run: what it had said when `ev` is an action, and where `ev` starts in the
    /// words when it is text.
    pub fn hear(&mut self, ev: &HarnessEvent) -> (Option<String>, Option<usize>) {
        match ev {
            HarnessEvent::TextDelta { text } => {
                let from = self.0.encode_utf16().count();
                self.0.push_str(text);
                return (None, Some(from));
            }
            HarnessEvent::TextWithdrawn { text } => {
                let end = self.0.trim_end();
                if let Some(kept) = end.strip_suffix(text.trim_end()) {
                    self.0.truncate(kept.len());
                }
            }
            HarnessEvent::Classified { .. } | HarnessEvent::Answer { .. } => self.clear(),
            ev if EventKind::ends_words(ev) => {
                let said = std::mem::take(&mut self.0);
                let said = said.trim();
                return ((!said.is_empty()).then(|| said.to_string()), None);
            }
            _ => {}
        }
        (None, None)
    }
}

impl Inner {
    /// Give events stored before they carried `said` the words kept on their calls' records:
    /// each step's, on its first call.
    pub(super) fn recall_words(&self, events: &mut [OrchEvent]) -> Result<(), OrchError> {
        #[derive(Default)]
        struct StepWords {
            call: Option<usize>,
            known: bool,
        }
        let mut steps: HashMap<&str, StepWords> = HashMap::new();
        let mut wanted: HashMap<&str, Vec<(usize, &str)>> = HashMap::new();
        for (i, e) in events.iter().enumerate() {
            let EventKind::Agent { task, event, .. } = &e.kind else {
                continue;
            };
            let step = steps.entry(task).or_default();
            step.known |= e.said.is_some();
            match event {
                HarnessEvent::Step { .. } => *step = StepWords::default(),
                HarnessEvent::ToolCall { .. } => {
                    step.call.get_or_insert(i);
                }
                HarnessEvent::ToolResult { invocation, .. } if !step.known => {
                    if let Some(call) = step.call {
                        step.known = true;
                        wanted
                            .entry(task)
                            .or_default()
                            .push((call, invocation.as_str()));
                    }
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        for (task, calls) in wanted {
            let ids: Vec<&str> = calls.iter().map(|(_, id)| *id).collect();
            let mut words = self
                .engine
                .store
                .invocation_narrations(&self.calls_scope(task), &ids)?;
            found.extend(
                calls
                    .iter()
                    .filter_map(|(call, id)| Some((*call, words.remove(*id)?))),
            );
        }
        for (call, said) in found {
            events[call].said = Some(said);
        }
        Ok(())
    }

    /// The project a task's calls are recorded in.
    fn calls_scope(&self, task: &str) -> ProjectId {
        let record = self.state.lock().unwrap().tasks.get(task).map(|t| {
            let r = &t.record;
            (r.execution_scope.clone(), r.owner.clone())
        });
        record
            .and_then(|(scope, owner)| scope.map(ProjectId).or_else(|| self.scope_of(&owner)))
            .unwrap_or_else(|| self.project.id.clone())
    }
}
