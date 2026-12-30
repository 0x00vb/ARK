//! A question nobody answers closes (ADR 0188). Closing is never a yes: nothing runs and
//! nothing is granted.

use super::threads::turn_chat;
use super::*;
use crate::record::{Decision, Missed};

/// How long a question waits for a person who writes nothing in its chat.
pub(super) const AFTER_MS: u64 = 10 * 60 * 1000;

/// What an answer to a question the clock closed is told.
pub(super) const CLOSED: &str = "This question closed. Nothing ran.";

/// The task that `task` was delegated from, at the top.
fn root<'a>(st: &'a State, task: &'a TaskRecord) -> &'a TaskRecord {
    let above = |t: &&'a TaskRecord| {
        let parent = t.parent.as_deref()?;
        st.tasks.get(parent).map(|p| &p.record)
    };
    std::iter::successors(Some(task), above)
        .last()
        .unwrap_or(task)
}

/// When the person last wrote in the chat `task` came from; 0 if never.
fn last_message(st: &State, task: &TaskRecord) -> u64 {
    let root = root(st, task);
    let Some(agent) = st.agents.get(&root.owner) else {
        return 0;
    };
    let chat = turn_chat(root, &agent.record);
    st.tasks
        .values()
        .map(|t| &t.record)
        .filter(|t| t.own_chat_turn() && t.owner == root.owner)
        .filter(|t| turn_chat(t, &agent.record) == chat)
        .map(|t| t.created_ms)
        .max()
        .unwrap_or(0)
}

/// When a question asked at `asked` closes. A schedule's run waits until the schedule's next
/// time; any other, [`AFTER_MS`] after it or after the person's later message in its chat.
fn closes_at(st: &State, task: &TaskRecord, asked: u64) -> u64 {
    let next = root(st, task)
        .schedule
        .as_ref()
        .and_then(|id| st.schedules.get(id))
        .and_then(|s| s.when.next_after(asked));
    next.unwrap_or_else(|| asked.max(last_message(st, task)) + AFTER_MS)
}

/// What did not run because nobody answered, for the person and whoever asked for the work. A
/// call allowed since is left out.
fn not_done(task: &TaskRecord) -> Option<String> {
    let allowed = |m: &&Missed| {
        let same = |d: &Decision| d.key == m.call && d.decision.allows();
        task.decisions.iter().any(same)
    };
    let lines: Vec<String> = task
        .missed
        .iter()
        .filter(|m| !allowed(m))
        .map(|m| match m.request.action.as_str() {
            // The draft stays: clearing it is an action nobody allowed.
            "computer.send" => format!(
                "- Not sent: {}. The draft may still be in the app.",
                m.request.preview
            ),
            _ => format!("- {}", m.request.preview),
        })
        .collect();
    let list = lines.join("\n");
    (!list.is_empty())
        .then(|| ark_store::scrub_text(&format!("Not done: nobody answered in time.\n{list}")))
}

impl Final {
    /// Keep how a run ended on its record, saying first what did not run.
    pub(super) fn keep_in(&self, task: &mut TaskRecord) {
        task.result = self.result.clone();
        task.error = self.error.clone();
        let cancelled = self.end == Some(Outcome::Cancelled);
        let Some(list) = not_done(task).filter(|_| !cancelled) else {
            return;
        };
        match (&mut task.result, &mut task.error) {
            (Some(result), _) => *result = format!("{list}\n\n{result}"),
            // After the error: its first words say what kind of stop it was.
            (None, Some(error)) => *error = format!("{error}\n\n{list}"),
            (None, None) => task.result = Some(list),
        }
    }
}

fn miss(task: &mut TaskRecord, question: &str, request: &ApprovalRequest, now: u64) {
    let call = Decision::key_of(&request.action, &request.input);
    task.missed.retain(|m| m.call != call);
    task.missed.push(Missed {
        question: question.to_string(),
        call,
        request: request.clone(),
        closed_ms: now,
    });
}

impl Inner {
    /// Close each open question whose time has passed at `now`.
    pub(super) fn close_unanswered(&self, now: u64) {
        let closed: Vec<_> = {
            let mut st = self.state.lock().unwrap();
            let due: Vec<String> =
                st.tasks
                    .values()
                    .filter(|t| !t.record.state.is_final() && t.stop.is_none())
                    .filter(|t| {
                        t.record.question.as_ref().is_some_and(|q| {
                            q.open() && now >= closes_at(&st, &t.record, q.asked_ms)
                        })
                    })
                    .map(|t| t.record.id.clone())
                    .collect();
            due.iter()
                .filter_map(|id| {
                    let t = st.tasks.get_mut(id)?;
                    let q = t.record.question.take()?;
                    miss(&mut t.record, &q.id, &q.request, now);
                    let live = t.answer.take();
                    Some((t.record.clone(), q.id, live, t.answered.clone()))
                })
                .collect()
        };
        for (record, question, live, answered) in closed {
            self.save_task(&record);
            let unanswered = ApprovalDecision::Unanswered;
            // A run that waits takes it from here; else (after a restart) it is only told.
            if !live.is_some_and(|tx| tx.send(unanswered).is_ok()) {
                self.emit(EventKind::answered(&record.id, &question, unanswered));
                answered.notify_one();
            }
        }
    }

    /// Whether `request` is refused without asking: nobody answered this very call, or an
    /// earlier one of the run, and the person has written nothing since. A capability and a
    /// change that was cut short are asked about each.
    pub(super) fn refuse_missed(&self, task: &str, request: &ApprovalRequest) -> bool {
        let call = Decision::key_of(&request.action, &request.input);
        let each = request.cut_short || request.action == "acquire_capability";
        {
            let st = self.state.lock().unwrap();
            let Some(t) = st.tasks.get(task) else {
                return false;
            };
            let since = last_message(&st, &t.record);
            let stands = t
                .record
                .missed
                .iter()
                .filter(|m| m.closed_ms >= since)
                .any(|m| m.call == call || !each);
            if !stands {
                return false;
            }
        }
        self.update_task(task, |t| {
            if !t.missed.iter().any(|m| m.call == call) {
                miss(t, "", request, now_ms());
            }
        });
        true
    }
}
