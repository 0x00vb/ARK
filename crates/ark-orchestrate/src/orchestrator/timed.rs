//! A ticket's start: an item an agent owns starts at its time. Adding and changing items goes
//! through here, whoever does it, so each timed item has its one schedule.

use super::Orchestrator;
use crate::board::{Due, WorkChange, WorkItem, WorkState, PERSON};
use crate::schedule::{ScheduleRecord, When};
use crate::spec::{Budget, StartedBy, TaskSpec};
use crate::OrchError;

/// Schedules a project keeps that a person, their apps or their tickets make.
pub const PERSON_SCHEDULES: usize = 50;

/// What an agent is asked for a program's item: its title, and its details when they say more.
pub fn words_of(title: &str, details: &str) -> String {
    match details.is_empty() || details == title {
        true => title.to_string(),
        false => format!("{title}\n{details}"),
    }
}

/// What an item's start hands to the one that replaces it.
#[derive(Clone, Default)]
struct Kept {
    after: Vec<String>,
    from_computer: bool,
    started_by: StartedBy,
}

impl Orchestrator {
    /// A task for a program outside ARK (ADR 0163), within the limits of an unattended run.
    pub fn outside_task(&self, program: &str, agent: &str, objective: String) -> TaskSpec {
        let own = self.agent(agent).map(|a| a.spec.budget).unwrap_or_default();
        let mut task = TaskSpec::new(objective).budget(Budget::resolve(&Budget::default(), &own));
        task.outside = program.to_string();
        task
    }

    /// The task `agent` runs for `work`. A program's item goes with all its words and an
    /// unattended run's limits.
    pub fn work_task(&self, work: &WorkItem, agent: &str) -> TaskSpec {
        let task = match work.outside.as_str() {
            "" => TaskSpec::new(work.title.clone()),
            program => self.outside_task(program, agent, words_of(&work.title, &work.note)),
        };
        task.item(work.id.clone())
    }

    /// Add an item, at the end of its column unless `change.before` places it. `by` is who adds
    /// it: an agent, [`PERSON`], or `chat`. A timed one gets its start; when it cannot, no item
    /// is added.
    pub fn add_work(
        &self,
        by: &str,
        title: &str,
        change: WorkChange,
    ) -> Result<WorkItem, OrchError> {
        self.add_work_from("", by, title, change)
    }

    /// [`add_work`](Self::add_work) by a program outside ARK, or by an agent working for one:
    /// whatever is run for the item is work from outside (ADR 0163).
    pub fn add_work_from(
        &self,
        program: &str,
        by: &str,
        title: &str,
        change: WorkChange,
    ) -> Result<WorkItem, OrchError> {
        let work = self.inner.add_work(by, program, title, change, None)?;
        self.started(work)
    }

    /// The person's [`add_work`](Self::add_work), once per `request`: asked again, it answers
    /// the item it made.
    pub fn add_work_once(
        &self,
        title: &str,
        change: WorkChange,
        request: &str,
    ) -> Result<WorkItem, OrchError> {
        let work = self
            .inner
            .add_work(crate::board::PERSON, "", title, change, Some(request))?;
        self.started(work)
    }

    fn started(&self, work: WorkItem) -> Result<WorkItem, OrchError> {
        if let Err(error) = self.start_on_time(&work, Kept::default()) {
            self.inner.remove_work(&work.id)?;
            return Err(error);
        }
        Ok(work)
    }

    /// Change an item: its words, column, place, owner or what blocks it. An item an agent works
    /// on keeps that agent as owner until its task ends. Its start follows.
    pub fn change_work(
        &self,
        by: &str,
        id: &str,
        change: WorkChange,
    ) -> Result<WorkItem, OrchError> {
        self.with_start(by, id, || self.inner.change_work(by, id, change))
    }

    pub(crate) fn change_work_as_agent(
        &self,
        agent: &str,
        outside: &str,
        id: &str,
        change: WorkChange,
    ) -> Result<WorkItem, OrchError> {
        self.with_start(agent, id, || {
            self.inner.change_work_as_agent(agent, outside, id, change)
        })
    }

    /// Remove an item and its start. Tasks run for it stay as they are.
    pub fn remove_work(&self, id: &str) -> Result<WorkItem, OrchError> {
        let work = self.inner.remove_work(id)?;
        self.drop_start(id)?;
        Ok(work)
    }

    /// Make the item's start wait for the tasks `after`; `None` takes its start away.
    pub fn start_after(&self, id: &str, after: Option<Vec<String>>) -> Result<(), OrchError> {
        match (after, self.stored_work(id)) {
            (Some(after), Some(work)) => self.start_on_time(
                &work,
                Kept {
                    after,
                    ..Kept::default()
                },
            ),
            _ => self.drop_start(id),
        }
    }

    fn stored_work(&self, id: &str) -> Option<WorkItem> {
        self.inner.state.lock().unwrap().work.get(id).cloned()
    }

    /// Run `apply`, then move the item's start with what it changed. A start that cannot be made
    /// takes the whole change back, not half of it.
    fn with_start(
        &self,
        by: &str,
        id: &str,
        apply: impl FnOnce() -> Result<WorkItem, OrchError>,
    ) -> Result<WorkItem, OrchError> {
        let before = self.stored_work(id);
        // Read before the item changes: a change of its time or owner drops it.
        let kept = self
            .start_of(id)
            .map(|s| Kept {
                after: s.task.after,
                from_computer: s.task.from_computer,
                started_by: s.task.started_by,
            })
            .unwrap_or_default();
        let work = apply()?;
        let Some(before) = before else {
            return Ok(work);
        };
        // A comment or a blocker leaves the start as it is.
        let same = before.title == work.title
            && before.note == work.note
            && before.owner == work.owner
            && before.due == work.due
            && before.state() == work.state();
        if same {
            return Ok(work);
        }
        let Err(error) = self.start_on_time(&work, kept.clone()) else {
            return Ok(work);
        };
        let back = WorkChange {
            state: (before.state() != work.state()).then(|| before.state()),
            title: Some(before.title),
            note: Some(before.note),
            owner: Some(before.owner.unwrap_or_default()),
            blocked: Some(before.blocked.unwrap_or_default()),
            due: Some(before.due.unwrap_or_default()),
            before: None,
            board: (before.board != work.board).then_some(before.board),
            comment: None,
        };
        let restored = self.inner.change_work(by, id, back)?;
        self.start_on_time(&restored, kept).map_err(|lost| {
            OrchError::NotAllowed(format!("{error}, and its earlier start was lost: {lost}"))
        })?;
        Err(error)
    }

    /// The start still ahead of an item.
    fn start_of(&self, item: &str) -> Option<ScheduleRecord> {
        self.schedules()
            .into_iter()
            .find(|s| s.task.item.as_deref() == Some(item) && s.next_ms().is_some())
    }

    /// One schedule per item, made, moved and removed with it. An item with only a day, or one
    /// that is the person's, starts nothing. Work under way keeps the run it has.
    fn start_on_time(&self, work: &WorkItem, kept: Kept) -> Result<(), OrchError> {
        if work.state() == WorkState::Doing {
            // The change dropped the start; a run that made it Doing is kept.
            return Ok(());
        }
        let at = match work.due.as_deref().and_then(Due::parse) {
            Some(Due::At(at)) if work.state() == WorkState::Todo && at > jiff::Zoned::now() => at,
            _ => return self.drop_start(&work.id),
        };
        let Some(agent) = work.owner.as_deref().filter(|owner| *owner != PERSON) else {
            return self.drop_start(&work.id);
        };
        let when = When {
            at: Some(at.strftime("%H:%M").to_string()),
            date: Some(at.date().to_string()),
            tz: at.time_zone().iana_name().map(str::to_string),
            once: true,
            ..Default::default()
        }
        .normalized()
        .map_err(OrchError::NotAllowed)?;
        let program = work.outside.as_str();
        let mut task = self.work_task(work, agent).after(kept.after);
        if self.start_of(&work.id).is_some_and(|s| {
            s.agent == agent
                && s.when == when
                && s.task.objective == task.objective
                && s.task.after == task.after
        }) {
            return Ok(());
        }
        self.drop_start(&work.id)?;
        task.from_computer = kept.from_computer;
        task.started_by = kept.started_by;
        task.report_to = Some(match program {
            "" => self.default_thread(agent)?,
            _ => self.outside_thread(agent, program)?,
        });
        task.reply = true;
        self.schedule_within(agent, task, when, Default::default(), PERSON_SCHEDULES)?;
        Ok(())
    }

    pub(super) fn drop_start(&self, item: &str) -> Result<(), OrchError> {
        for schedule in self.schedules() {
            if schedule.task.item.as_deref() == Some(item) {
                self.unschedule(&schedule.id)?;
            }
        }
        Ok(())
    }
}
