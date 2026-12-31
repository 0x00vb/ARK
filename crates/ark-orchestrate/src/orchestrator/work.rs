use super::*;
use crate::board::{BoardChange, Due, BODY_MAX};
use ark_store::RecordTransaction;

const SETTLED: &str = "orch_work_settled";

pub(super) struct WorkData {
    pub boards: HashMap<String, Board>,
    pub items: HashMap<String, WorkItem>,
    pub tasks: HashMap<String, TaskRecord>,
    /// Ids of task records that do not read. Such a run may still be going ([`claimable`]).
    pub damaged: std::collections::HashSet<String>,
    agents: HashMap<String, AgentRecord>,
}

impl WorkData {
    pub fn load(tx: &RecordTransaction<'_>) -> Result<Self, OrchError> {
        let boards = tx
            .list_records(BOARD)?
            .into_iter()
            .map(|value| serde_json::from_value::<Board>(value).map(|b| (b.id.clone(), b)))
            .collect::<Result<_, _>>()?;
        let mut items: HashMap<String, WorkItem> = tx
            .list_records(WORK)?
            .into_iter()
            .map(|value| serde_json::from_value::<WorkItem>(value).map(|w| (w.id.clone(), w)))
            .collect::<Result<_, _>>()?;
        // Skipping is safe here: no task record is written back from what was not read, and
        // a skipped run still holds its item (`claimable`).
        let (mut tasks, mut damaged) = (HashMap::new(), std::collections::HashSet::new());
        for value in tx.list_records(TASK)? {
            match TaskRecord::listed(value) {
                Ok(t) => drop(tasks.insert(t.id.clone(), t)),
                Err(id) => drop(damaged.insert(id)),
            }
        }
        let agents: HashMap<String, AgentRecord> = tx
            .list_records(AGENT)?
            .into_iter()
            .map(|value| serde_json::from_value::<AgentRecord>(value).map(|a| (a.name.clone(), a)))
            .collect::<Result<_, _>>()?;
        // An item kept before `outside` was: only a program adds one under a name of its own.
        for item in items.values_mut().filter(|w| w.outside.is_empty()) {
            let by = item.by.as_str();
            if !by.is_empty() && !crate::board::names_the_person(by) && !agents.contains_key(by) {
                item.outside = item.by.clone();
            }
        }
        Ok(Self {
            boards,
            items,
            tasks,
            damaged,
            agents,
        })
    }

    pub fn repair_boards(
        &mut self,
        tx: &RecordTransaction<'_>,
        project: &str,
    ) -> Result<(), OrchError> {
        if self
            .items
            .values()
            .all(|item| self.boards.contains_key(&item.board))
        {
            return Ok(());
        }
        let first = self.ensure_board(tx, project, PERSON, FIRST_GOAL, None)?;
        for item in self
            .items
            .values_mut()
            .filter(|item| !self.boards.contains_key(&item.board))
        {
            item.board = first.id.clone();
            tx.put_record(WORK, &item.id, &serde_json::to_value(&item)?)?;
        }
        Ok(())
    }

    pub(super) fn ensure_board(
        &mut self,
        tx: &RecordTransaction<'_>,
        project: &str,
        by: &str,
        goal: &str,
        chat: Option<String>,
    ) -> Result<Board, OrchError> {
        if let Some(board) = self.boards.values().find(|board| board.is_goal(goal)) {
            return Ok(board.clone());
        }
        let board = Board::new(project, by, goal.trim(), chat);
        tx.insert_record(BOARD, &board.id, &serde_json::to_value(&board)?)?;
        self.boards.insert(board.id.clone(), board.clone());
        Ok(board)
    }

    /// A card for work an agent handed on without naming an item (ADR 0134): on the board of
    /// the request it serves, owned by the agent that does it. To do until its run starts.
    pub(super) fn card(
        &mut self,
        tx: &RecordTransaction<'_>,
        project: &str,
        (goal, by): (&str, &str),
        owner: &str,
        task: &TaskRecord,
        (title, note): (String, String),
    ) -> Result<(Board, bool, WorkItem), OrchError> {
        let made = !self.boards.values().any(|board| board.is_goal(goal));
        let board = self.ensure_board(tx, project, by, goal, None)?;
        let mut item = WorkItem::new(project, &board.id, by, &title);
        (item.title, item.note) = (title, note);
        item.handed = true;
        item.owner = Some(owner.to_string());
        item.outside = task.outside.clone();
        item.tasks.push(task.id.clone());
        // Work handed to another computer is under way already.
        if task.started_ms.is_some() {
            item.run_started(task)?;
        }
        item.rank = self.rank(&item, None);
        tx.insert_record(WORK, &item.id, &serde_json::to_value(&item)?)?;
        self.items.insert(item.id.clone(), item.clone());
        Ok((board, made, item))
    }

    fn rank(&self, item: &WorkItem, before: Option<&str>) -> f64 {
        let mut column: Vec<_> = self
            .items
            .values()
            .filter(|other| {
                other.board == item.board && other.state() == item.state() && other.id != item.id
            })
            .collect();
        column.sort_by(|a, b| {
            a.rank
                .partial_cmp(&b.rank)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        rank_before(&column, before)
    }

    fn apply(&self, item: &mut WorkItem, by: &str, change: WorkChange) -> Result<(), OrchError> {
        if change
            .title
            .as_ref()
            .is_some_and(|title| title.trim().is_empty())
        {
            return Err(OrchError::NotAllowed("an item needs a title".into()));
        }
        // A title or note sent back as it is shown is not a change of it.
        let mut seen = item.clone();
        shown(&mut seen, |id| self.tasks.get(id));
        let title = change.title.filter(|title| title.trim() != seen.title);
        let note = change.note.filter(|note| note.trim() != seen.note);
        if let Some(title) = title {
            (item.title, item.note) = described(&title, note.as_deref().unwrap_or(&seen.note))?;
        } else if let Some(note) = note {
            item.note = described("", &note)?.1;
        }
        if let Some(owner) = change.owner {
            let owner = match owner.trim() {
                "" => None,
                PERSON | "you" | "person" => Some(PERSON.to_string()),
                name => {
                    if !self
                        .agents
                        .get(name)
                        .is_some_and(|a| a.state != AgentState::Terminated)
                    {
                        return Err(OrchError::NotAllowed(format!("no agent named `{name}`")));
                    }
                    Some(name.to_string())
                }
            };
            if owner != item.owner {
                if let Some(task) = item
                    .tasks
                    .iter()
                    .rev()
                    .filter_map(|id| self.tasks.get(id))
                    .find(|task| !task.state.is_final())
                {
                    return Err(OrchError::InProgress(format!(
                        "{} is working on it ({}); cancel that task first",
                        task.owner, task.id
                    )));
                }
            }
            item.set_owner(by, owner);
        }
        if let Some(blocked) = change.blocked {
            item.set_blocked(by, Some(blocked));
        }
        if let Some(due) = change.due {
            let due = match due.trim() {
                "" => None,
                text => Some(
                    Due::parse(text)
                        .ok_or_else(|| {
                            OrchError::NotAllowed(format!("`{text}` is not a date (YYYY-MM-DD)"))
                        })?
                        .to_string(),
                ),
            };
            if due != item.due {
                item.step(
                    by,
                    due.as_ref()
                        .map_or("cleared the due date".into(), |due| format!("due {due}")),
                );
                item.due = due;
            }
        }
        if let Some(words) = change.comment {
            item.comment(by, &words)?;
        }
        Ok(())
    }
}

/// Whether any run of the item works: a task of an agent, or a turn of the person's own.
pub(super) fn working(
    tx: &RecordTransaction<'_>,
    tasks: &HashMap<String, TaskRecord>,
    item: &WorkItem,
) -> Result<bool, OrchError> {
    let mut runs = item.tasks.iter().filter_map(|id| tasks.get(id));
    if runs.any(|task| !task.state.is_final()) {
        return Ok(true);
    }
    for value in tx.list_records(admission::SUBMISSION)? {
        let submission: admission::Submission = serde_json::from_value(value)?;
        if submission.receipt.work == item.id
            && matches!(submission.target, WorkTarget::General { .. })
            && matches!(
                general::state(tx, &submission.receipt)?,
                GeneralWorkState::Pending | GeneralWorkState::Starting | GeneralWorkState::Running
            )
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn claimable(
    tasks: &HashMap<String, TaskRecord>,
    damaged: &std::collections::HashSet<String>,
    item: &WorkItem,
    owner: &str,
) -> Result<(), OrchError> {
    if let Some(id) = item.tasks.iter().find(|id| damaged.contains(*id)) {
        return Err(OrchError::InProgress(format!(
            "{} has a run whose saved record is damaged ({id}); pick another item",
            item.id
        )));
    }
    let mut runs = item.tasks.iter().rev().filter_map(|id| tasks.get(id));
    if let Some(task) = runs.find(|task| !task.state.is_final() && task.owner != owner) {
        return Err(OrchError::InProgress(format!(
            "{} is being worked on by {} ({}); wait for it or pick another item",
            item.id, task.owner, task.id
        )));
    }
    Ok(())
}

fn changed(item: &WorkItem, by: &str) -> EventKind {
    EventKind::Work {
        item: item.clone(),
        by: by.to_string(),
    }
}

impl Inner {
    pub(super) fn with_work<T>(
        &self,
        operation: impl FnOnce(
            &mut WorkData,
            &RecordTransaction<'_>,
        ) -> Result<(T, Vec<EventKind>), OrchError>,
    ) -> Result<T, OrchError> {
        let mut state = self.state.lock().unwrap();
        let (result, events, data) =
            self.engine
                .store
                .transact_records(self.project.id.as_str(), |tx| {
                    let mut data = WorkData::load(tx)?;
                    let (result, events) = operation(&mut data, tx)?;
                    Ok::<_, OrchError>((result, events, data))
                })?;
        state.work = data.items;
        state.boards = data.boards;
        for event in events {
            self.emit(event);
        }
        Ok(result)
    }

    pub(super) fn retry_record(&self, id: &str) -> Result<(), OrchError> {
        let mut state = self.state.lock().unwrap();
        if !state.tasks.contains_key(id) {
            return Err(OrchError::UnknownTask(id.into()));
        }
        let (record, data, event) =
            self.engine
                .store
                .transact_records(self.project.id.as_str(), |tx| {
                    let mut data = WorkData::load(tx)?;
                    let mut task = data
                        .tasks
                        .get(id)
                        .cloned()
                        .ok_or_else(|| OrchError::UnknownTask(id.into()))?;
            if task.submission.is_some() && task.result.is_some() {
                return Err(OrchError::NotAllowed("this task already has an answer; restore its saved result instead of repeating the work".into()));
            }
                    if task.execution_owner.is_some()
                        && task
                            .pid
                            .is_some_and(|pid| process::writer_alive(pid, task.pid_start))
                    {
                        return Err(OrchError::NotAllowed(
                            "the task is still finishing; try again when it has stopped".into(),
                        ));
                    }
                    if !matches!(task.state, TaskState::Failed | TaskState::Cancelled) {
                        return Err(OrchError::NotAllowed(format!(
                            "task {id} is {}; only a failed or cancelled task runs again",
                            task.state.as_str()
                        )));
                    }
                    let event = if let Some(item) =
                        task.item.as_ref().and_then(|id| data.items.get_mut(id))
                    {
                        claimable(&data.tasks, &data.damaged, item, &task.owner)?;
                        item.blocked = None;
                        item.apply(WorkEvent::Start, false, 0)?;
                        item.step(&task.owner, "running it again");
                        tx.put_record(WORK, &item.id, &serde_json::to_value(&item)?)?;
                        tx.delete_record(SETTLED, &format!("{}/{}", item.id, task.id))?;
                        Some(changed(item, &task.owner))
                    } else {
                        None
                    };
                    task.apply(TaskEvent::Retry)
                        .map_err(|refused| OrchError::NotAllowed(refused.to_string()))?;
                    task.asked_again();
                    task.error = None;
                    task.finished_ms = None;
                    task.started_ms = None;
                    task.reported = false;
                    task.max_attempts = task.attempts.saturating_add(1);
                    // The person asked for it again: what nobody answered is asked anew.
                    task.missed.clear();
                    tx.put_record(TASK, id, &serde_json::to_value(&task)?)?;
                    Ok::<_, OrchError>((task, data, event))
                })?;
        state.work = data.items;
        state.boards = data.boards;
        let task = state.tasks.get_mut(id).expect("checked task exists");
        task.record = record;
        task.stop = None;
        task.cancel = CancelToken::new();
        task.done.send_replace(false);
        if let Some(event) = event {
            self.emit(event);
        }
        self.emit(EventKind::TaskQueued {
            task: id.to_string(),
            reason: "retry".into(),
        });
        Ok(())
    }

    pub(super) fn work_follows(&self, task: &TaskRecord) -> Result<(), OrchError> {
        let Some(id) = &task.item else {
            return Ok(());
        };
        self.with_work(|data, tx| {
            let Some(task) = data.tasks.get(&task.id) else {
                return Ok(((), vec![]));
            };
            if !task.state.is_final() {
                return Ok(((), vec![]));
            }
            let Some(item) = data.items.get_mut(id) else {
                return Ok(((), vec![]));
            };
            let receipt_id = format!("{id}/{}", task.id);
            let receipt = serde_json::json!([
                task.state,
                task.result,
                task.error,
                task.finished_ms,
                task.outputs
            ]);
            if tx.get_record(SETTLED, &receipt_id)?.as_ref() == Some(&receipt) {
                return Ok(((), vec![]));
            }
            let working = working(tx, &data.tasks, item)?;
            // An item a schedule made for this run alone ends with the run, however it went: the
            // next run makes its own, and the schedule says how the last one ended.
            let schedule = match &task.schedule {
                Some(schedule) => tx
                    .get_record(SCHEDULE, schedule)?
                    .map(serde_json::from_value::<ScheduleRecord>)
                    .transpose()?,
                None => None,
            };
            let ends_with_run =
                !working && schedule.as_ref().is_some_and(|s| s.task.item.is_none());
            // A run that goes on by itself leaves its item in progress, with no line.
            let goes_on = schedule
                .as_ref()
                .is_some_and(|s| continuation_of(task, s).is_some());
            let stop = |item: &mut WorkItem, why: String| {
                item.step(&task.owner, why.clone());
                if ends_with_run {
                    item.apply(WorkEvent::Close, working, now_ms())?;
                    item.blocked = None;
                } else if item.state() != WorkState::Done {
                    item.blocked = (!goes_on).then_some(why);
                }
                Ok::<_, board::Refused>(())
            };
            match task.state {
                TaskState::Done if task.stopped_early().is_some() => {
                    stop(item, task.stopped_early().unwrap_or_default().to_string())?;
                }
                TaskState::Done => {
                    let said = clip(task.result.as_deref().unwrap_or(""), 200);
                    item.step(&task.owner, format!("finished it: {said}"));
                    item.apply(WorkEvent::Finish, working, now_ms())?;
                    if item.state() == WorkState::Done {
                        item.blocked = None;
                    }
                }
                TaskState::Failed => {
                    // One that could not start was still tried: it shows as stopped.
                    if task.started_ms.is_none() {
                        item.apply(WorkEvent::Start, false, 0)?;
                    }
                    let why = calm(task.error.as_deref().unwrap_or_default());
                    stop(item, task.stopped_early().unwrap_or(why).to_string())?;
                }
                TaskState::Cancelled => {
                    item.step(&task.owner, "it was cancelled");
                    // A card made for that hand-off ends with it (ADR 0134); a planned item
                    // goes back to do.
                    let done = item.handed || ends_with_run;
                    item.apply(WorkEvent::Cancel { done }, working, now_ms())?;
                }
                _ => return Ok(((), vec![])),
            }
            tx.put_record(WORK, id, &serde_json::to_value(&item)?)?;
            tx.put_record(SETTLED, &receipt_id, &receipt)?;
            Ok(((), vec![changed(item, &task.owner)]))
        })
    }

    /// The item of a run that starts now ([`WorkItem::run_started`]).
    pub(super) fn run_starts(&self, task: &TaskRecord) -> Result<(), OrchError> {
        let Some(id) = &task.item else {
            return Ok(());
        };
        self.with_work(|data, tx| {
            let Some(mut item) = data.items.get(id).cloned() else {
                return Ok(((), vec![]));
            };
            if !item.run_started(task)? {
                return Ok(((), vec![]));
            }
            item.rank = data.rank(&item, None);
            tx.put_record(WORK, id, &serde_json::to_value(&item)?)?;
            data.items.insert(id.clone(), item.clone());
            Ok(((), vec![changed(&item, &task.owner)]))
        })
    }

    /// The card of a run that was to go on and will not: what ended it, or that the next run
    /// `failed` to start.
    pub(super) fn stop_card(&self, task: &str, failed: bool) -> Result<(), OrchError> {
        self.with_work(|data, tx| {
            let open = |id: &String| data.tasks.get(id).is_some_and(|t| !t.state.is_final());
            let Some(item) = data.items.values_mut().find(|item| {
                item.state() == WorkState::Doing
                    && item.tasks.iter().any(|id| id == task)
                    && !item.tasks.iter().any(open)
            }) else {
                return Ok(((), vec![]));
            };
            let by = item.owner.clone().unwrap_or_else(|| PERSON.to_string());
            let limit = data.tasks.get(task).and_then(|t| t.stopped_early());
            let why = limit.filter(|_| !failed).unwrap_or(FAILED);
            item.set_blocked(&by, Some(why.to_string()));
            tx.put_record(WORK, &item.id, &serde_json::to_value(&item)?)?;
            let event = changed(item, &by);
            Ok(((), vec![event]))
        })
    }

    pub(super) fn archive_work(
        &self,
        user: &str,
        id: &str,
        archived: bool,
    ) -> Result<WorkItem, OrchError> {
        self.with_work(|data, tx| {
            let item = data
                .items
                .get_mut(id)
                .ok_or_else(|| OrchError::NotAllowed(format!("no board item `{id}`")))?;
            item.archived_by.retain(|who| who != user);
            if archived {
                item.archived_by.push(user.to_string());
            }
            tx.put_record(WORK, id, &serde_json::to_value(&item)?)?;
            Ok((item.clone(), vec![changed(item, user)]))
        })
    }

    /// `outside`: the program it comes from (ADR 0163), or empty.
    pub(crate) fn add_work(
        &self,
        by: &str,
        outside: &str,
        title: &str,
        mut change: WorkChange,
        request: Option<&str>,
    ) -> Result<WorkItem, OrchError> {
        if title.trim().is_empty() {
            return Err(OrchError::NotAllowed("an item needs a title".into()));
        }
        self.with_work(|data, tx| {
            let mut events = vec![];
            // The id a request's item gets, so the same request finds it.
            let once = request.map(|r| format!("w-{}", &blake3::hash(r.as_bytes()).to_hex()[..8]));
            if let Some(made) = once.as_ref().and_then(|id| data.items.get(id)) {
                return Ok((made.clone(), events));
            }
            let board = match change.board.take().filter(|id| !id.trim().is_empty()) {
                Some(id) => data
                    .boards
                    .get(id.trim())
                    .cloned()
                    .ok_or_else(|| OrchError::NotAllowed(format!("no board `{id}`")))?,
                None => match board::latest_first(
                    data.boards.values().cloned().collect(),
                    &data.items.values().cloned().collect::<Vec<_>>(),
                )
                .into_iter()
                .next()
                {
                    Some(board) => board,
                    None => {
                        let board =
                            data.ensure_board(tx, self.project.id.as_str(), by, FIRST_GOAL, None)?;
                        events.push(EventKind::Board {
                            board: board.clone(),
                            by: by.to_string(),
                        });
                        board
                    }
                },
            };
            let mut item = WorkItem::new(self.project.id.as_str(), &board.id, by, title.trim());
            item.outside = outside.to_string();
            if let Some(id) = once {
                item.id = id;
            }
            item.note.clear();
            change.title = Some(title.to_string());
            let column = change.state.take().unwrap_or(WorkState::Todo);
            item.apply(WorkEvent::Move(column), false, now_ms())?;
            item.rank = data.rank(&item, change.before.take().as_deref());
            data.apply(&mut item, by, change)?;
            tx.insert_record(WORK, &item.id, &serde_json::to_value(&item)?)?;
            data.items.insert(item.id.clone(), item.clone());
            events.push(changed(&item, by));
            Ok((item, events))
        })
    }

    pub(crate) fn change_work(
        &self,
        by: &str,
        id: &str,
        change: WorkChange,
    ) -> Result<WorkItem, OrchError> {
        self.change_work_by(by, id, change, None)
    }

    /// `change_work` by agent `by` from its own board actions: only an item it owns or nobody
    /// owns (which becomes its own), and only to itself or the person. Checked in the same
    /// transaction as the change, so two agents never both take one item.
    pub(crate) fn change_work_as_agent(
        &self,
        by: &str,
        outside: &str,
        id: &str,
        change: WorkChange,
    ) -> Result<WorkItem, OrchError> {
        self.change_work_by(by, id, change, Some(outside))
    }

    fn change_work_by(
        &self,
        by: &str,
        id: &str,
        mut change: WorkChange,
        agent: Option<&str>,
    ) -> Result<WorkItem, OrchError> {
        let timed = change.due.is_some();
        // A program's words in an item make it that program's (ADR 0163).
        let words = change.title.is_some() || change.note.is_some() || change.comment.is_some();
        let outside = agent.filter(|_| words);
        let agent = agent.is_some();
        // Sent before it is kept: words that did not go are not on the ticket, and go again.
        if let Some(words) = change.comment.as_deref().filter(|_| by == PERSON) {
            self.tell_run(id, words)?;
        }
        let item = self.with_work(|data, tx| {
            let mut item = data
                .items
                .get(id)
                .cloned()
                .ok_or_else(|| OrchError::NotAllowed(format!("no board item `{id}`")))?;
            if agent {
                if crate::board::names_the_person(by) {
                    return Err(OrchError::NotAllowed(format!(
                        "an agent named `{by}` cannot change the board: that name stands for the person"
                    )));
                }
                match item.owner.as_deref() {
                    Some(owner) if owner != by => {
                        let whose = if owner == PERSON { "the person" } else { owner };
                        return Err(OrchError::NotAllowed(format!(
                            "`{id}` is owned by {whose}; change only items you own or nobody owns"
                        )));
                    }
                    None if change.owner.is_none() && !change.only_comments() => {
                        change.owner = Some(by.to_string())
                    }
                    _ => {}
                }
                crate::board::agent_owner(by, change.owner.as_deref())?;
            }
            let to = change
                .board
                .take()
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty() && *id != item.board);
            if let Some(to) = &to {
                let board = data
                    .boards
                    .get(to)
                    .ok_or_else(|| OrchError::NotAllowed(format!("no board `{to}`")))?;
                item.board = to.clone();
                item.step(by, format!("moved it to the board \"{}\"", board.goal));
            }
            let moved = change.state.is_some() || change.before.is_some() || to.is_some();
            if let Some(state) = change.state.take() {
                let working = state != item.state() && working(tx, &data.tasks, &item)?;
                item.set_state(by, state, working).map_err(|_| {
                    OrchError::InProgress(if agent {
                        "its state follows the task working on it; change its note or what blocks it instead".into()
                    } else {
                        "wait for this execution to finish before changing its status".into()
                    })
                })?;
            }
            if moved {
                item.rank = data.rank(&item, change.before.as_deref());
            }
            change.before = None;
            data.apply(&mut item, by, change)?;
            if let Some(program) = outside.filter(|_| item.outside.is_empty()) {
                item.outside = program.to_string();
            }
            item.updated_ms = now_ms();
            tx.put_record(WORK, id, &serde_json::to_value(&item)?)?;
            data.items.insert(id.to_string(), item.clone());
            Ok((item.clone(), vec![changed(&item, by)]))
        })?;
        self.drop_old_starts(&item, timed)?;
        Ok(item)
    }

    /// The person's comment reaches the run at work on the item as a message in its chat. With
    /// none at work, the next run reads it on the item.
    fn tell_run(&self, item: &str, words: &str) -> Result<(), OrchError> {
        let run = {
            let st = self.state.lock().unwrap();
            let runs = st
                .work
                .get(item)
                .into_iter()
                .flat_map(|w| w.tasks.iter().rev());
            runs.filter_map(|id| st.tasks.get(id))
                .find(|t| t.steering.is_some())
                .map(|t| {
                    let owner = &t.record.owner;
                    let session = st
                        .agents
                        .get(owner)
                        .and_then(|a| a.record.session.as_deref());
                    let chat = super::threads::own_thread(&t.record, session);
                    (owner.clone(), chat.map(str::to_string))
                })
        };
        if let Some((owner, chat)) = run {
            self.send_with_context(PERSON, &owner, words, None, "", chat.as_deref())?;
        }
        Ok(())
    }

    /// Removes the item's start still ahead when it no longer holds: another state or owner,
    /// or, when the change set its time (`timed`), another time.
    fn drop_old_starts(&self, item: &WorkItem, timed: bool) -> Result<(), OrchError> {
        let at = match item.due.as_deref().and_then(crate::board::Due::parse) {
            Some(crate::board::Due::At(at)) => u64::try_from(at.timestamp().as_millisecond()).ok(),
            _ => None,
        };
        let old: Vec<String> = {
            let state = self.state.lock().unwrap();
            state
                .schedules
                .values()
                .filter(|s| s.task.item.as_deref() == Some(item.id.as_str()))
                .filter(|s| s.when.once && s.next_ms().is_some())
                .filter(|s| !starts(s, item) || (timed && s.next_ms() != at))
                .map(|s| s.id.clone())
                .collect()
        };
        for id in old {
            self.drop_schedule(&id)?;
        }
        Ok(())
    }

    /// Whether a one-time schedule is for a board item it may no longer start: the item is under
    /// way, done, gone, or someone else's.
    pub(super) fn outdated_start(&self, schedule: &ScheduleRecord) -> bool {
        let Some(id) = schedule.task.item.as_deref().filter(|_| schedule.when.once) else {
            return false;
        };
        let state = self.state.lock().unwrap();
        !state
            .work
            .get(id)
            .is_some_and(|item| starts(schedule, item))
    }

    pub(crate) fn remove_work(&self, id: &str) -> Result<WorkItem, OrchError> {
        self.with_work(|data, tx| {
            let item = data
                .items
                .remove(id)
                .ok_or_else(|| OrchError::NotAllowed(format!("no board item `{id}`")))?;
            tx.delete_record(WORK, id)?;
            let event = EventKind::WorkRemoved {
                item: item.id.clone(),
                title: item.title.clone(),
            };
            Ok((item, vec![event]))
        })
    }

    pub(crate) fn add_board(
        &self,
        by: &str,
        goal: &str,
        chat: Option<String>,
    ) -> Result<Board, OrchError> {
        if goal.trim().is_empty() {
            return Err(OrchError::NotAllowed("a board needs a goal".into()));
        }
        self.with_work(|data, tx| {
            if let Some(board) = data.boards.values().find(|board| board.is_goal(goal)) {
                return Ok((board.clone(), vec![]));
            }
            let board = data.ensure_board(tx, self.project.id.as_str(), by, goal, chat)?;
            Ok((
                board.clone(),
                vec![EventKind::Board {
                    board,
                    by: by.to_string(),
                }],
            ))
        })
    }

    pub(crate) fn change_board(
        &self,
        by: &str,
        id: &str,
        change: BoardChange,
    ) -> Result<Board, OrchError> {
        self.with_work(|data, tx| {
            let mut board = data
                .boards
                .get(id)
                .cloned()
                .ok_or_else(|| OrchError::NotAllowed(format!("no board `{id}`")))?;
            if let Some(goal) = &change.goal {
                if goal.trim().is_empty() {
                    return Err(OrchError::NotAllowed("a board needs a goal".into()));
                }
                if data
                    .boards
                    .values()
                    .any(|other| other.id != id && other.is_goal(goal))
                {
                    return Err(OrchError::NotAllowed(format!(
                        "another board has the goal \"{goal}\""
                    )));
                }
                board.goal = clip(goal.trim(), 120);
            }
            if let Some(body) = change.body {
                if change.was.is_some_and(|was| was != board.body) {
                    return Err(OrchError::NotAllowed(
                        "the page changed since it was read".into(),
                    ));
                }
                if body.len() > BODY_MAX {
                    return Err(OrchError::NotAllowed(format!(
                        "a page holds up to {} KB",
                        BODY_MAX / 1024
                    )));
                }
                board.body = body;
            }
            if let Some(folder) = &change.folder {
                board.folder = clip(folder.trim(), 60);
            }
            tx.put_record(BOARD, id, &serde_json::to_value(&board)?)?;
            data.boards.insert(id.to_string(), board.clone());
            Ok((
                board.clone(),
                vec![EventKind::Board {
                    board,
                    by: by.to_string(),
                }],
            ))
        })
    }

    pub(crate) fn remove_board(&self, id: &str) -> Result<Board, OrchError> {
        self.with_work(|data, tx| {
            let board = data
                .boards
                .remove(id)
                .ok_or_else(|| OrchError::NotAllowed(format!("no board `{id}`")))?;
            let ids: Vec<_> = data
                .items
                .values()
                .filter(|item| item.board == id)
                .map(|item| item.id.clone())
                .collect();
            let mut events = vec![];
            for id in ids {
                let item = data.items.remove(&id).expect("listed item exists");
                tx.delete_record(WORK, &id)?;
                events.push(EventKind::WorkRemoved {
                    item: id,
                    title: item.title,
                });
            }
            tx.delete_record(BOARD, id)?;
            events.push(EventKind::BoardRemoved {
                board: board.id.clone(),
                goal: board.goal.clone(),
            });
            Ok((board, events))
        })
    }
}

/// Whether the item is still for `schedule` to start: not begun, and nobody else's.
pub(super) fn starts(schedule: &ScheduleRecord, item: &WorkItem) -> bool {
    item.state() == WorkState::Todo
        && item
            .owner
            .as_deref()
            .is_none_or(|owner| owner == schedule.agent)
}
