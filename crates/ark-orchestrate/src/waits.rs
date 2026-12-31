//! Why a task that has not started waits, in the person's words. The one place that decides
//! them; every front-end shows what comes from here. Nothing is stored: it reads `waiting_on`
//! and `after`.

use crate::orchestrator::{own_thread, WAITING_TURN};
use crate::record::{TaskRecord, TaskState};

/// How much of a task's title the line quotes.
const TITLE_CHARS: usize = 60;

/// `None`: the words of its state stand (a question for the person, a paused agent, a retry,
/// a restart). `agent` gives an agent's default conversation and the name the person knows.
pub(crate) fn words<'a>(
    task: &TaskRecord,
    all: impl Iterator<Item = &'a TaskRecord> + Clone,
    agent: impl Fn(&str) -> (Option<String>, String),
) -> Option<String> {
    let not_started = match task.state {
        TaskState::Pending | TaskState::Queued => true,
        TaskState::Waiting => task.started_ms.is_none(),
        _ => false,
    };
    let on = task.waiting_on.as_deref()?;
    // A usage limit ends by itself, at the time it names.
    if task.limited_by.is_some() && !task.state.is_final() {
        return Some(format!("Waiting for {on}"));
    }
    if !not_started || task.question.is_some() || (on != WAITING_TURN && !on.starts_with("tasks "))
    {
        return None;
    }
    let mut first = task.after.iter().find_map(|id| {
        all.clone()
            .find(|other| &other.id == id && !other.state.is_final())
    });
    if first.is_none() {
        if on != WAITING_TURN {
            return None;
        }
        // Its turn: behind the task its agent works on in the same conversation, else
        // until this computer has memory for one more.
        let (session, _) = agent(&task.owner);
        let lane = own_thread(task, session.as_deref());
        first = all.clone().find(|other| {
            other.id != task.id
                && other.owner == task.owner
                && matches!(other.state, TaskState::Running | TaskState::Waiting)
                && other.started_ms.is_some()
                && own_thread(other, session.as_deref()) == lane
        });
    }
    let Some(first) = first else {
        return Some("Starts when a place is free".into());
    };
    let line = first.objective.trim().lines().next().unwrap_or_default();
    let title = match line.char_indices().nth(TITLE_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_string(),
    };
    Some(match first.owner == task.owner {
        true => format!("Next, after \"{title}\""),
        false => format!("After {}: \"{title}\"", agent(&first.owner).1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::STORED;

    fn task(id: &str, owner: &str, state: TaskState, on: Option<&str>) -> TaskRecord {
        let mut task: TaskRecord = serde_json::from_str(STORED).unwrap();
        task.id = id.into();
        task.owner = owner.into();
        task.objective = format!("Do {id}\nand more");
        task.state = state;
        task.waiting_on = on.map(str::to_string);
        task.started_ms = (state == TaskState::Running).then_some(1);
        task
    }

    fn said(of: &TaskRecord, all: &[TaskRecord]) -> Option<String> {
        words(of, all.iter(), |name| (None, name.to_uppercase()))
    }

    #[test]
    fn a_task_that_waits_says_why() {
        let turn = Some(WAITING_TURN);
        let next = task("t-2", "ceo", TaskState::Queued, turn);
        let running = task("t-1", "ceo", TaskState::Running, None);
        assert_eq!(
            said(&next, &[running.clone(), next.clone()]).as_deref(),
            Some("Next, after \"Do t-1\"")
        );

        // Another agent at work holds nothing of this one: only a place does.
        let other = task("t-3", "cto", TaskState::Running, None);
        assert_eq!(
            said(&next, &[other.clone(), next.clone()]).as_deref(),
            Some("Starts when a place is free")
        );

        let mut after = task("t-4", "ceo", TaskState::Waiting, Some("tasks t-3"));
        after.after = vec!["t-3".into()];
        assert_eq!(
            said(&after, &[other, after.clone()]).as_deref(),
            Some("After CTO: \"Do t-3\"")
        );
        after.after = vec!["t-1".into()];
        assert_eq!(
            said(&after, &[running, after.clone()]).as_deref(),
            Some("Next, after \"Do t-1\"")
        );

        // What it ran after is done: nothing to name.
        let done = task("t-1", "ceo", TaskState::Done, None);
        assert_eq!(said(&after, &[done, after.clone()]), None);
    }

    #[test]
    fn a_usage_limit_says_until_when_and_only_while_the_task_waits() {
        for (state, line) in [
            (TaskState::Queued, Some("Waiting for Claude, until 03:20")),
            (TaskState::Done, None),
        ] {
            let mut limited = task("t-1", "ceo", state, Some("Claude, until 03:20"));
            limited.limited_by = Some("claude".into());
            limited.started_ms = Some(1);
            assert_eq!(said(&limited, &[limited.clone()]).as_deref(), line);
        }
    }

    #[test]
    fn the_other_waits_keep_their_words() {
        for (state, on) in [
            (TaskState::Queued, "your answer"),
            (TaskState::Queued, "continues after a restart"),
            (TaskState::Suspended, "agent ceo is suspended"),
            (TaskState::Running, WAITING_TURN),
        ] {
            let waiting = task("t-1", "ceo", state, Some(on));
            assert_eq!(said(&waiting, std::slice::from_ref(&waiting)), None, "{on}");
        }
    }
}
