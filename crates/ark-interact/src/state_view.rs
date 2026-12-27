//! One projection of "what state is this in, in words". A task, an agent, a schedule, a piece
//! of general work, an automation run and a work item each map to a [`StateWords`]; every
//! front-end and every report reads the word, the tone and the two flags from here and keeps no
//! table of its own.

use ark_orchestrate::automation::RunPhase;
use ark_orchestrate::{AgentState, GeneralWorkState, ScheduleState, TaskState, WorkState};
use serde::Serialize;

use crate::report::Tone;
use crate::work::State;

/// What a state reads as. `word` is the person's word for it, `tone` how it is drawn,
/// `needs_you` that the person has to act, `ended` that nothing more will happen to it.
/// `working` says it is being worked on now. `live` is for the runtime's own checks and is not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StateWords {
    pub word: &'static str,
    pub tone: Tone,
    pub needs_you: bool,
    pub ended: bool,
    pub working: bool,
    #[serde(skip)]
    pub live: bool,
}

const fn view(word: &'static str, tone: Tone) -> StateWords {
    StateWords {
        word,
        tone,
        needs_you: false,
        ended: false,
        working: false,
        live: true,
    }
}

impl StateWords {
    const fn ends(mut self) -> Self {
        self.ended = true;
        self.live = false;
        self
    }

    const fn asks(mut self) -> Self {
        self.needs_you = true;
        self
    }

    const fn works(mut self) -> Self {
        self.working = true;
        self
    }

    const fn held(mut self) -> Self {
        self.live = false;
        self
    }
}

pub fn task(state: TaskState) -> StateWords {
    match state {
        TaskState::Pending | TaskState::Queued => view("Waiting to start", Tone::Warning),
        TaskState::Running => view("Working", Tone::Accent).works(),
        TaskState::Waiting => view("Waiting", Tone::Warning),
        TaskState::Suspended => view("Paused", Tone::Warning).held(),
        TaskState::Done => view("Done", Tone::Success).ends(),
        TaskState::Failed => view("Could not finish", Tone::Error).ends(),
        TaskState::Cancelled => view("Stopped", Tone::Muted).ends(),
    }
}

pub fn agent(state: AgentState) -> StateWords {
    match state {
        AgentState::Idle => view("idle", Tone::Normal),
        AgentState::Running => view("running", Tone::Accent).works(),
        AgentState::Waiting => view("waiting", Tone::Warning),
        AgentState::Suspended => view("suspended", Tone::Warning).held(),
        AgentState::Terminated => view("terminated", Tone::Muted).ends(),
    }
}

pub fn schedule(state: ScheduleState) -> StateWords {
    match state {
        ScheduleState::Scheduled => view("scheduled", Tone::Normal),
        ScheduleState::Running => view("running now", Tone::Accent).works(),
        ScheduleState::Asking => view("waits for you", Tone::Warning).asks(),
        ScheduleState::Retrying => view("trying again", Tone::Warning),
        ScheduleState::Succeeded => view("ran", Tone::Success),
        ScheduleState::Failed => view("did not finish", Tone::Error),
        ScheduleState::Paused => view("paused", Tone::Muted).held(),
    }
}

pub fn general(state: GeneralWorkState) -> StateWords {
    match state {
        GeneralWorkState::Pending => view("Waiting to start", Tone::Warning),
        GeneralWorkState::Starting => view("Starting", Tone::Accent).works(),
        GeneralWorkState::Running => view("Working", Tone::Accent).works(),
        GeneralWorkState::Completed => view("Completed", Tone::Success).ends(),
        GeneralWorkState::Failed => view("Could not finish", Tone::Error).ends(),
        GeneralWorkState::Cancelled => view("Cancelled", Tone::Muted).ends(),
        GeneralWorkState::Interrupted => view("Interrupted", Tone::Warning).ends(),
        GeneralWorkState::Deleted => view("Deleted", Tone::Error).ends(),
    }
}

pub fn work(state: State) -> StateWords {
    match state {
        State::Attention => view("Needs your attention", Tone::Warning).asks(),
        State::InProgress => view("In progress", Tone::Accent).works(),
        State::Waiting => view("Waiting", Tone::Warning),
        State::Completed => view("Completed", Tone::Success).ends(),
        State::Resolved => view("Resolved", Tone::Success).ends(),
        State::Failed => view("Could not finish", Tone::Error).ends(),
        State::Cancelled => view("Cancelled", Tone::Muted).ends(),
        State::Interrupted => view("Interrupted", Tone::Warning).ends(),
    }
}

/// The work state an automation run stands for. `resolved`: every failure it left was dealt with.
pub fn run_state(phase: RunPhase, resolved: bool) -> State {
    match phase {
        RunPhase::Pending => State::Waiting,
        RunPhase::Running => State::InProgress,
        RunPhase::WaitingApproval => State::Attention,
        RunPhase::Completed => State::Completed,
        RunPhase::Failed if resolved => State::Resolved,
        RunPhase::Failed => State::Failed,
        RunPhase::Interrupted => State::Interrupted,
        RunPhase::Cancelled => State::Cancelled,
    }
}

pub fn run(phase: RunPhase) -> StateWords {
    work(run_state(phase, false))
}

/// A board item: done, or waiting for the person (blocked and theirs), or neither.
pub fn board_item(state: WorkState, needs_person: bool) -> StateWords {
    match state {
        WorkState::Done => view("Done", Tone::Success).ends(),
        _ if needs_person => view("Needs your attention", Tone::Warning).asks(),
        WorkState::Doing => view("In progress", Tone::Accent).works(),
        WorkState::Todo => view("To do", Tone::Normal),
    }
}

/// The calendar's word for a state: `completed`, `failed`, `cancelled`, `needs_you`,
/// `running` or `planned`.
pub fn calendar(view: StateWords) -> &'static str {
    if view.needs_you {
        "needs_you"
    } else if view.ended {
        match view.tone {
            Tone::Success => "completed",
            Tone::Error => "failed",
            _ => "cancelled",
        }
    } else if view.working {
        "running"
    } else {
        "planned"
    }
}

/// The calendar shows a task held by others (waiting on helpers, paused) as needing the person.
pub fn task_calendar(state: TaskState) -> &'static str {
    match state {
        TaskState::Waiting | TaskState::Suspended => "needs_you",
        _ => calendar(task(state)),
    }
}

/// The calendar shows an interrupted run as needing the person.
pub fn run_calendar(phase: RunPhase) -> &'static str {
    match phase {
        RunPhase::Interrupted => "needs_you",
        _ => calendar(run(phase)),
    }
}

pub fn board_item_calendar(state: WorkState, needs_person: bool) -> &'static str {
    match board_item(state, needs_person).ended {
        true => "completed",
        false if needs_person => "needs_you",
        false => "planned",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TASKS: [(TaskState, &str, Tone, bool, bool, &str); 8] = [
        (
            TaskState::Pending,
            "Waiting to start",
            Tone::Warning,
            false,
            true,
            "planned",
        ),
        (
            TaskState::Queued,
            "Waiting to start",
            Tone::Warning,
            false,
            true,
            "planned",
        ),
        (
            TaskState::Running,
            "Working",
            Tone::Accent,
            false,
            true,
            "running",
        ),
        (
            TaskState::Waiting,
            "Waiting",
            Tone::Warning,
            false,
            true,
            "needs_you",
        ),
        (
            TaskState::Suspended,
            "Paused",
            Tone::Warning,
            false,
            false,
            "needs_you",
        ),
        (
            TaskState::Done,
            "Done",
            Tone::Success,
            true,
            false,
            "completed",
        ),
        (
            TaskState::Failed,
            "Could not finish",
            Tone::Error,
            true,
            false,
            "failed",
        ),
        (
            TaskState::Cancelled,
            "Stopped",
            Tone::Muted,
            true,
            false,
            "cancelled",
        ),
    ];

    #[test]
    fn every_task_state() {
        for (state, word, tone, ended, live, calendar) in TASKS {
            let v = task(state);
            assert_eq!(
                (v.word, v.tone, v.needs_you, v.ended, v.live),
                (word, tone, false, ended, live),
                "{state:?}"
            );
            assert_eq!(v.working, state == TaskState::Running, "{state:?}");
            assert_eq!(v.ended, state.is_final(), "{state:?}");
            assert_eq!(task_calendar(state), calendar, "{state:?}");
        }
    }

    #[test]
    fn every_agent_state() {
        let table = [
            (AgentState::Idle, "idle", Tone::Normal, false),
            (AgentState::Running, "running", Tone::Accent, false),
            (AgentState::Waiting, "waiting", Tone::Warning, false),
            (AgentState::Suspended, "suspended", Tone::Warning, false),
            (AgentState::Terminated, "terminated", Tone::Muted, true),
        ];
        for (state, word, tone, ended) in table {
            let v = agent(state);
            assert_eq!((v.word, v.tone, v.ended), (word, tone, ended), "{state:?}");
            assert!(!v.needs_you, "{state:?}");
        }
    }

    #[test]
    fn every_schedule_state() {
        let table = [
            (ScheduleState::Scheduled, "scheduled", Tone::Normal, false),
            (ScheduleState::Running, "running now", Tone::Accent, false),
            (ScheduleState::Asking, "waits for you", Tone::Warning, true),
            (
                ScheduleState::Retrying,
                "trying again",
                Tone::Warning,
                false,
            ),
            (ScheduleState::Succeeded, "ran", Tone::Success, false),
            (ScheduleState::Failed, "did not finish", Tone::Error, false),
            (ScheduleState::Paused, "paused", Tone::Muted, false),
        ];
        for (state, word, tone, needs_you) in table {
            let v = schedule(state);
            assert_eq!(
                (v.word, v.tone, v.needs_you, v.ended),
                (word, tone, needs_you, false),
                "{state:?}"
            );
        }
    }

    #[test]
    fn every_general_state() {
        let table = [
            (GeneralWorkState::Pending, "Waiting to start", false, false),
            (GeneralWorkState::Starting, "Starting", false, true),
            (GeneralWorkState::Running, "Working", false, true),
            (GeneralWorkState::Completed, "Completed", true, false),
            (GeneralWorkState::Failed, "Could not finish", true, false),
            (GeneralWorkState::Cancelled, "Cancelled", true, false),
            (GeneralWorkState::Interrupted, "Interrupted", true, false),
            (GeneralWorkState::Deleted, "Deleted", true, false),
        ];
        for (state, word, ended, working) in table {
            let v = general(state);
            assert_eq!(
                (v.word, v.ended, v.working, v.needs_you),
                (word, ended, working, false),
                "{state:?}"
            );
        }
    }

    #[test]
    fn every_work_state_and_run_phase() {
        let table = [
            (
                State::Attention,
                "Needs your attention",
                true,
                false,
                "needs_you",
            ),
            (State::InProgress, "In progress", false, false, "running"),
            (State::Waiting, "Waiting", false, false, "planned"),
            (State::Completed, "Completed", false, true, "completed"),
            (State::Resolved, "Resolved", false, true, "completed"),
            (State::Failed, "Could not finish", false, true, "failed"),
            (State::Cancelled, "Cancelled", false, true, "cancelled"),
            (State::Interrupted, "Interrupted", false, true, "cancelled"),
        ];
        for (state, word, needs_you, ended, calendar_word) in table {
            let v = work(state);
            assert_eq!(
                (v.word, v.needs_you, v.ended, calendar(v)),
                (word, needs_you, ended, calendar_word),
                "{state:?}"
            );
        }
        let phases = [
            (RunPhase::Pending, State::Waiting, "planned"),
            (RunPhase::Running, State::InProgress, "running"),
            (RunPhase::WaitingApproval, State::Attention, "needs_you"),
            (RunPhase::Completed, State::Completed, "completed"),
            (RunPhase::Failed, State::Failed, "failed"),
            (RunPhase::Interrupted, State::Interrupted, "needs_you"),
            (RunPhase::Cancelled, State::Cancelled, "cancelled"),
        ];
        for (phase, state, calendar_word) in phases {
            assert_eq!(run_state(phase, false), state, "{phase:?}");
            assert_eq!(run(phase), work(state), "{phase:?}");
            assert_eq!(run_calendar(phase), calendar_word, "{phase:?}");
            assert_eq!(
                run(phase).ended,
                phase.is_final() || phase == RunPhase::Interrupted
            );
        }
        assert_eq!(run_state(RunPhase::Failed, true), State::Resolved);
    }

    #[test]
    fn every_board_item() {
        for (state, person, word, calendar_word) in [
            (WorkState::Todo, false, "To do", "planned"),
            (WorkState::Doing, false, "In progress", "planned"),
            (WorkState::Done, false, "Done", "completed"),
            (WorkState::Todo, true, "Needs your attention", "needs_you"),
            (WorkState::Doing, true, "Needs your attention", "needs_you"),
            (WorkState::Done, true, "Done", "completed"),
        ] {
            assert_eq!(board_item(state, person).word, word, "{state:?} {person}");
            assert_eq!(
                board_item_calendar(state, person),
                calendar_word,
                "{state:?} {person}"
            );
        }
    }

    #[test]
    fn the_wire_carries_word_tone_and_the_flags() {
        assert_eq!(
            serde_json::to_value(task(TaskState::Running)).unwrap(),
            serde_json::json!({"word": "Working", "tone": "accent", "needs_you": false, "ended": false, "working": true})
        );
    }
}
