use super::*;
use crate::automation::{self, Definition, Run, RunOrigin};

impl Orchestrator {
    pub fn calendar_snapshot(
        &self,
        from: u64,
        to: u64,
    ) -> Result<crate::schedule::CalendarSnapshot, OrchError> {
        if from >= to || to - from > 62 * 86_400_000 {
            return Err(OrchError::NotAllowed(
                "the calendar window must be at most 62 days".into(),
            ));
        }
        self.inner
            .engine
            .store
            .transact_records(self.project().id.as_str(), |tx| {
                let schedules = tx
                    .records_page(SCHEDULE, "created_ms", None, 1001)?
                    .into_iter()
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .collect::<Result<Vec<_>, _>>()?;
                let tasks = tx
                    .records_overlapping(
                        TASK,
                        "created_ms",
                        "finished_ms",
                        from..to,
                        Some("schedule"),
                        1001,
                    )?
                    .into_iter()
                    .map(serde_json::from_value::<TaskRecord>)
                    .collect::<Result<Vec<_>, _>>()?;
                let mut runs = tx
                    .records_overlapping(
                        automation::RUN,
                        "created_ms",
                        "updated_ms",
                        from..to,
                        None,
                        1001,
                    )?
                    .into_iter()
                    .map(serde_json::from_value::<Run>)
                    .collect::<Result<Vec<_>, _>>()?;
                for value in tx.records_states_after(
                    automation::RUN,
                    "phase",
                    &["pending", "running", "waiting_approval"],
                    None,
                    1001,
                )? {
                    let run: Run = serde_json::from_value(value)?;
                    if run.created_ms < to && !runs.iter().any(|candidate| candidate.id == run.id) {
                        runs.push(run);
                    }
                }
                if schedules.len() > 1000 || tasks.len() + runs.len() > 1000 {
                    return Err(OrchError::NotAllowed(
                        "the calendar has too many executions; choose a shorter period".into(),
                    ));
                }
                Ok(crate::schedule::CalendarSnapshot {
                    schedules,
                    tasks,
                    runs,
                })
            })
    }
}

pub(super) fn settle(
    tx: &ark_store::RecordTransaction<'_>,
    run: &Run,
) -> Result<Option<ScheduleRecord>, OrchError> {
    let id = match &run.origin {
        RunOrigin::Schedule { schedule, .. } | RunOrigin::ScheduleManual { schedule, .. } => {
            schedule
        }
        _ => return Ok(None),
    };
    let Some(value) = tx.get_record(SCHEDULE, id)? else {
        return Ok(None);
    };
    let mut schedule: ScheduleRecord = serde_json::from_value(value)?;
    if schedule.target.as_deref() != Some(&run.automation)
        || schedule.last_task.as_deref() != Some(&run.id)
        || schedule.counted() == Some(run.id.as_str())
    {
        return Ok(None);
    }
    let count = match run.phase {
        automation::RunPhase::Failed => Count::Failure,
        automation::RunPhase::Completed => Count::Success,
        _ => Count::Skip,
    };
    schedule.apply(ScheduleEvent::RunEnded {
        run: run.id.clone(),
        count,
        first: false,
        partial: Partial::Unchanged,
    })?;
    if schedule.failures() >= MAX_FAILURES && !schedule.paused() {
        schedule.apply(ScheduleEvent::Pause)?;
        let mut head: Definition = serde_json::from_value(
            tx.get_record(automation::DEFINITION, &run.automation)?
                .ok_or_else(|| OrchError::NotAllowed("the automation is unavailable".into()))?,
        )?;
        head.enabled = false;
        head.updated_ms = now_ms();
        tx.put_record(
            automation::DEFINITION,
            &head.id,
            &serde_json::to_value(&head)?,
        )?;
    }
    schedule.version = schedule
        .version
        .checked_add(1)
        .ok_or_else(|| OrchError::NotAllowed("the schedule version limit was reached".into()))?;
    tx.put_record(SCHEDULE, id, &serde_json::to_value(&schedule)?)?;
    Ok(Some(schedule))
}
