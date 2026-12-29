//! What a computer does when an agent moves to or from it (ADR 0114). The computer that has
//! the agent holds it, seals it once it lives elsewhere and then forgets it. The computer it
//! goes to keeps what arrived asleep, as one record, until it is told to start it.

use super::*;
use ark_core::{ExecutionMode, Note, ProjectMemory};
use ark_runtime::session::{CarryPolicy, SessionRecord};
use ark_store::Belongings;
use serde::{Deserialize, Serialize};

/// An agent that moves or moved away, keyed by its own project: see [`Away`].
const AWAY: &str = "agent_away";
/// What arrived here, by the id of its move: see [`Arrival`].
const ARRIVAL: &str = "agent_arrival";

/// What one move carries at most: it travels in one call over the link.
const CARRIED_MAX: usize = 8 * 1024 * 1024;
/// The schedules a folder keeps after a move, as many as a window may make.
const CARRIED_SCHEDULES: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stay {
    /// On its way: cancelling wakes it here.
    Held,
    /// It lives on the other computer now.
    Sealed,
}

/// Why nothing of an agent starts here. An agent with no such record is awake.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Away {
    pub id: String,
    pub agent: String,
    /// The orchestrator's project.
    pub project: String,
    /// The other computer, as the person here reads it.
    pub to: String,
    pub stay: Stay,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
enum Arrival {
    Asleep {
        bundle: Box<Bundle>,
    },
    Awake {
        agent: String,
    },
    /// Cancelled or dropped: nothing of this move is accepted any more.
    Never,
}

/// The whole agent as the computer that has it keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bundle {
    pub spec: AgentSpec,
    pub moves: Vec<String>,
    /// The strictest mode of the chats it works in: its own and the ones its schedules post to.
    pub mode: Option<ExecutionMode>,
    pub schedules: Vec<ScheduleRecord>,
    /// Every memory, the forgotten and superseded ones too.
    pub memories: Vec<ProjectMemory>,
    pub notes: Vec<Note>,
    pub inbox: Vec<Mail>,
}

/// Why an agent is not moved, or is left alone while it is.
#[derive(Debug, thiserror::Error)]
pub enum MoveRefusal {
    #[error("`{0}` is working: wait for it to finish or stop it, then move it")]
    Working(String),
    #[error("`{0}` is waiting for your answer: answer it, then move it")]
    Asking(String),
    #[error("the schedule \"{schedule}\" of `{agent}` has {has} of its own, which a move does not carry: delete that schedule, then move it")]
    Tied {
        agent: String,
        schedule: String,
        has: &'static str,
    },
    #[error("`{agent}` is being moved to {to}: cancel the move or use it here first")]
    Moving { agent: String, to: String },
    #[error("there is another agent named `{0}` there: delete that one first, or keep this one where it is")]
    Another(String),
    #[error("`{0}` has more memory, notes or schedules than one move can carry, so it stays where it is")]
    TooLarge(String),
    #[error("there is no room for `{0}` there: delete some schedules or memory there first")]
    Full(String),
    #[error("that move was cancelled")]
    Cancelled,
}

/// One call of a move. The computer the person uses makes each of them, on itself or over a
/// link, and each answers the same when made again.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum Carry {
    /// Of either: that it answers, and with a name, that an agent of it can arrive.
    Ready { agent: Option<String> },
    /// Of the computer that has the agent: stop it and say all it is.
    Hold {
        id: String,
        agent: String,
        to: String,
    },
    /// Of the computer that has it: it lives on the other one now.
    Seal { id: String, agent: String },
    /// Of the computer that has it: it works here again.
    Release { id: String, agent: String },
    /// Of the computer it goes to: save all of it, asleep.
    Take { id: String, bundle: Box<Bundle> },
    /// Of the computer it goes to: wake it.
    Start { id: String },
    /// The agent runs elsewhere now: delete a copy held or sealed for this move, drop one
    /// asleep, and pause the schedules of one that ran.
    Stop { id: String, agent: String },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Held {
        bundle: Box<Bundle>,
    },
    Started {
        agent: Box<AgentRecord>,
    },
    /// The copy went on to another computer: nothing was passed on.
    MovedOn,
    /// Nothing changed.
    Refused {
        why: String,
    },
}

/// What a `start` saves together with the agent's record.
pub(super) struct Taking {
    id: String,
    bundle: Box<Bundle>,
}

fn strictest(a: ExecutionMode, b: ExecutionMode) -> ExecutionMode {
    use ExecutionMode::{Auto, Manual, Plan};
    match (a, b) {
        (Plan, _) | (_, Plan) => Plan,
        (Manual, _) | (_, Manual) => Manual,
        (Auto, Auto) => Auto,
    }
}

/// The limits a move has, checked by both computers.
fn admit(agent: &str, bundle: &Bundle) -> Result<(), OrchError> {
    for s in &bundle.schedules {
        let task = &s.task;
        let budget = task.budget.clone().unwrap_or_default();
        let has = if !task.artifacts.is_empty() || !task.expect.is_empty() {
            "files"
        } else if !task.after.is_empty() {
            "tasks to wait for"
        } else if !task.rules.is_empty() {
            "rules"
        } else if budget.max_tokens.is_some() {
            "a token limit"
        } else if budget.timeout_secs.is_some() {
            "a time limit"
        } else if budget != crate::Budget::default() {
            "a step limit"
        } else if task.item.is_some() || task.work.is_some() {
            "a board item"
        } else {
            continue;
        };
        return Err(MoveRefusal::Tied {
            agent: agent.into(),
            schedule: task.objective.chars().take(60).collect(),
            has,
        }
        .into());
    }
    if bundle.schedules.len() > CARRIED_SCHEDULES || serde_json::to_vec(bundle)?.len() > CARRIED_MAX
    {
        return Err(MoveRefusal::TooLarge(agent.into()).into());
    }
    Ok(())
}

impl Inner {
    fn away(&self, scope: &str) -> Result<Option<Away>, OrchError> {
        Ok(self
            .engine
            .store
            .get_record(AWAY, scope)?
            .map(serde_json::from_value)
            .transpose()?)
    }

    /// The one place that says whether anything of an agent may start, or change, here.
    pub(super) fn may_start(&self, agent: &AgentRecord) -> Result<(), OrchError> {
        match self.away(&agent.scope)? {
            None => Ok(()),
            Some(away) => Err(MoveRefusal::Moving {
                agent: away.agent,
                to: away.to,
            }
            .into()),
        }
    }

    pub(super) fn named_may_start(&self, name: &str) -> Result<(), OrchError> {
        let record = self.record_of(name);
        record.map_or(Ok(()), |record| self.may_start(&record))
    }

    fn record_of(&self, name: &str) -> Option<AgentRecord> {
        self.state
            .lock()
            .unwrap()
            .agents
            .get(name)
            .map(|a| a.record.clone())
    }

    fn arrival(&self, id: &str) -> Result<Option<Arrival>, OrchError> {
        Ok(self
            .engine
            .store
            .get_record(ARRIVAL, id)?
            .map(serde_json::from_value)
            .transpose()?)
    }

    fn put_arrival(&self, id: &str, arrival: &Arrival) -> Result<(), OrchError> {
        self.engine.store.put_record(
            ARRIVAL,
            id,
            self.project.id.as_str(),
            &serde_json::to_value(arrival)?,
        )?;
        Ok(())
    }

    /// The session, the mode, the memory, the notes, the schedules and the arrival, saved
    /// with `record` in one transaction. Nothing here is deleted: both sets of notes stay.
    pub(super) fn save_taken(
        &self,
        record: &mut AgentRecord,
        taking: &Taking,
    ) -> Result<Vec<ScheduleRecord>, OrchError> {
        let store = &self.engine.store;
        let bundle = &taking.bundle;
        let scope = ProjectId(record.scope.clone());
        let kept = match &record.session {
            Some(id) => store
                .get_session(id)?
                .map(serde_json::from_value::<SessionRecord>)
                .transpose()?,
            None => None,
        };
        let mut session = kept.unwrap_or_else(|| {
            SessionRecord::empty(
                ark_core::SessionId::new(),
                scope.clone(),
                CarryPolicy::default(),
                None,
            )
        });
        let chat = session.id.to_string();
        record.session = Some(chat.clone());
        if let Some(mode) = bundle.mode {
            let mode = strictest(session.mode(), mode);
            if session.mode() != mode {
                session.execution_mode = mode;
                session.execution_mode_revision += 1;
            }
        }
        record.moves = bundle.moves.clone();
        record.moves.push(taking.id.clone());
        record.inbox = bundle.inbox.clone();
        let schedules: Vec<ScheduleRecord> = bundle
            .schedules
            .iter()
            .cloned()
            .map(|mut s| {
                s.project = self.project.id.as_str().to_string();
                s.agent = record.name.clone();
                s.last_task = None;
                s.forget_counted();
                s.task.thread = s.task.thread.map(|_| chat.clone());
                s.task.report_to = s.task.report_to.map(|_| chat.clone());
                s
            })
            .collect();
        let project = self.project.id.as_str();
        let agent_id = format!("{project}/{}", record.name);
        let arrived = Arrival::Awake {
            agent: record.name.clone(),
        };
        let mut put = vec![
            (AGENT, agent_id, serde_json::to_value(&*record)?),
            (ARRIVAL, taking.id.clone(), serde_json::to_value(arrived)?),
        ];
        for s in &schedules {
            put.push((SCHEDULE, s.id.clone(), serde_json::to_value(s)?));
        }
        let put: Vec<_> = put
            .iter()
            .map(|(kind, id, value)| (*kind, id.as_str(), project, value))
            .collect();
        store.move_agent(
            &scope,
            &put,
            &[(AWAY, scope.as_str())],
            Belongings::Arrive {
                session: (&chat, &serde_json::to_value(&session)?),
                memories: &bundle.memories,
                notes: &bundle.notes,
            },
        )?;
        Ok(schedules)
    }
}

impl Orchestrator {
    /// The move `agent` is held or sealed by here.
    pub fn away(&self, agent: &str) -> Option<Away> {
        let record = self.agent(agent)?;
        self.inner.away(&record.scope).unwrap_or_else(|error| {
            tracing::error!(%error, agent, "could not read whether an agent is being moved");
            None
        })
    }

    /// End the agent here and keep its schedules for the one that arrives under its name.
    pub async fn set_aside(&self, agent: &str) -> Result<(), OrchError> {
        if self
            .agent(agent)
            .is_none_or(|a| a.state == AgentState::Terminated)
        {
            return Ok(());
        }
        self.inner.terminate(agent).await
    }

    /// Make one call of a move on this computer.
    pub async fn carry(&self, call: Carry) -> Reply {
        let done = match call {
            Carry::Ready { agent } => agent
                .map_or(Ok(()), |a| self.ready(&a))
                .map(|()| Reply::Done),
            Carry::Hold { id, agent, to } => {
                self.hold(&id, &agent, &to).map(|bundle| Reply::Held {
                    bundle: Box::new(bundle),
                })
            }
            Carry::Seal { id, agent } => self.seal(&id, &agent, &[]).map(|()| Reply::Done),
            Carry::Release { id, agent } => self.release(&id, &agent).map(|()| Reply::Done),
            Carry::Take { id, bundle } => self.take(&id, bundle).await.map(|()| Reply::Done),
            Carry::Start { id } => self.start(id).await.map(|agent| Reply::Started {
                agent: Box::new(agent),
            }),
            Carry::Stop { id, agent } => self.stop_copy(&id, &agent).await,
        };
        done.unwrap_or_else(|e| Reply::Refused { why: e.to_string() })
    }

    /// An agent of the name `agent` can arrive: none is live here, or it is one sealed away.
    fn ready(&self, agent: &str) -> Result<(), OrchError> {
        let Some(record) = self
            .agent(agent)
            .filter(|a| a.state != AgentState::Terminated)
        else {
            return Ok(());
        };
        match self.inner.away(&record.scope)? {
            Some(away) if away.stay == Stay::Sealed => Ok(()),
            _ => Err(MoveRefusal::Another(agent.into()).into()),
        }
    }

    fn hold(&self, id: &str, agent: &str, to: &str) -> Result<Bundle, OrchError> {
        let inner = &self.inner;
        let _one = inner.ticks.lock().unwrap();
        let record = self
            .agent(agent)
            .filter(|a| a.state != AgentState::Terminated)
            .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
        // Held under the lock a new task is admitted with: none starts after the look.
        let new = {
            let st = inner.state.lock().unwrap();
            match inner.away(&record.scope)? {
                Some(away) if away.id == id => false,
                Some(away) => {
                    return Err(MoveRefusal::Moving {
                        agent: away.agent,
                        to: away.to,
                    }
                    .into())
                }
                None => {
                    idle(&st, &record)?;
                    let away = Away {
                        id: id.into(),
                        agent: agent.into(),
                        project: inner.project.id.as_str().into(),
                        to: to.into(),
                        stay: Stay::Held,
                    };
                    inner.engine.store.put_record(
                        AWAY,
                        &record.scope,
                        inner.project.id.as_str(),
                        &serde_json::to_value(away)?,
                    )?;
                    true
                }
            }
        };
        let bundle = self.bundle(&record).and_then(|b| {
            admit(agent, &b)?;
            Ok(b)
        });
        if bundle.is_err() && new {
            inner.engine.store.delete_record(AWAY, &record.scope)?;
        }
        bundle
    }

    fn bundle(&self, record: &AgentRecord) -> Result<Bundle, OrchError> {
        let store = &self.inner.engine.store;
        let mut schedules: Vec<ScheduleRecord> = self
            .schedules()
            .into_iter()
            .filter(|s| s.agent == record.name && s.kept())
            .collect();
        let chats = record.session.iter().chain(
            schedules
                .iter()
                .filter_map(|s| s.task.thread.as_ref().or(s.task.report_to.as_ref())),
        );
        let mut mode = None;
        for chat in chats {
            let Some(value) = store.get_session(chat)? else {
                continue;
            };
            let found = serde_json::from_value::<SessionRecord>(value)?.mode();
            mode = Some(mode.map_or(found, |m| strictest(m, found)));
        }
        for s in &mut schedules {
            // The last run is counted here: the other computer does not have its task.
            let last = s.last_task.as_ref().and_then(|t| self.task(t));
            if let Some(l) = last.filter(|l| Some(l.id.as_str()) != s.counted()) {
                let count = if l.state == TaskState::Failed {
                    Count::Failure
                } else {
                    Count::Success
                };
                s.apply(ScheduleEvent::RunEnded {
                    run: l.id,
                    count,
                    first: false,
                    partial: Partial::Unchanged,
                })?;
            }
        }
        let scope = ProjectId(record.scope.clone());
        Ok(Bundle {
            spec: record.spec.clone(),
            moves: record.moves.clone(),
            mode,
            schedules,
            memories: store.all_memories(&scope)?,
            notes: store.list_notes(&scope)?,
            inbox: record.inbox.clone(),
        })
    }

    /// It lives on the other computer: written together with `also`.
    pub fn seal(
        &self,
        id: &str,
        agent: &str,
        also: &[(&str, &str, &str, &serde_json::Value)],
    ) -> Result<(), OrchError> {
        let _one = self.inner.ticks.lock().unwrap();
        let found = match self.agent(agent) {
            Some(record) => self
                .inner
                .away(&record.scope)?
                .filter(|a| a.id == id)
                .map(|a| (record.scope, a)),
            None => None,
        };
        let Some((scope, mut away)) = found else {
            return Err(MoveRefusal::Cancelled.into());
        };
        away.stay = Stay::Sealed;
        let away = serde_json::to_value(away)?;
        let mut records = vec![(AWAY, scope.as_str(), self.inner.project.id.as_str(), &away)];
        records.extend_from_slice(also);
        self.inner.engine.store.put_records(&records)?;
        Ok(())
    }

    /// End the agent and delete its schedules, memory and notes. What says where it went
    /// stays. Called holding the ticks lock, for an agent held or sealed.
    fn remove(&self, mut record: AgentRecord) -> Result<(), OrchError> {
        let inner = &self.inner;
        let Some(mut away) = inner.away(&record.scope)? else {
            return Ok(());
        };
        away.stay = Stay::Sealed;
        record.state = AgentState::Terminated;
        record.inbox.clear();
        record.updated_ms = now_ms();
        let mine: Vec<String> = self
            .schedules()
            .into_iter()
            .filter(|s| s.agent == record.name)
            .map(|s| s.id)
            .collect();
        let project = inner.project.id.as_str();
        let agent_id = format!("{project}/{}", record.name);
        let saved = serde_json::to_value(&record)?;
        let away = serde_json::to_value(away)?;
        let delete: Vec<_> = mine.iter().map(|id| (SCHEDULE, id.as_str())).collect();
        inner.engine.store.move_agent(
            &ProjectId(record.scope.clone()),
            &[
                (AGENT, &agent_id, project, &saved),
                (AWAY, &record.scope, project, &away),
            ],
            &delete,
            Belongings::Purge,
        )?;
        let mut st = inner.state.lock().unwrap();
        st.schedules.retain(|schedule, _| !mine.contains(schedule));
        let name = record.name.clone();
        if let Some(a) = st.agents.get_mut(&name) {
            a.status.send_replace(record.state);
            a.record = record;
        }
        Ok(())
    }

    /// The agent works here again. The move stays on its record, so that a later `stop` for it
    /// pauses this copy rather than dropping it.
    fn release(&self, id: &str, agent: &str) -> Result<(), OrchError> {
        let _one = self.inner.ticks.lock().unwrap();
        let Some(mut record) = self.agent(agent) else {
            return Ok(());
        };
        if record.state == AgentState::Terminated
            || self
                .inner
                .away(&record.scope)?
                .is_none_or(|away| away.id != id)
        {
            return Ok(());
        }
        record.moves.push(id.into());
        let project = self.inner.project.id.as_str();
        self.inner.engine.store.move_agent(
            &ProjectId(record.scope.clone()),
            &[(
                AGENT,
                &format!("{project}/{agent}"),
                project,
                &serde_json::to_value(&record)?,
            )],
            &[(AWAY, &record.scope)],
            Belongings::Keep,
        )?;
        if let Some(a) = self.inner.state.lock().unwrap().agents.get_mut(agent) {
            a.record = record;
        }
        Ok(())
    }

    async fn take(&self, id: &str, bundle: Box<Bundle>) -> Result<(), OrchError> {
        let _guard = self.inner.conversations.lock().await;
        match self.inner.arrival(id)? {
            Some(Arrival::Never) => return Err(MoveRefusal::Cancelled.into()),
            Some(_) => return Ok(()),
            None => {}
        }
        let name = &bundle.spec.name;
        self.ready(name)?;
        admit(name, &bundle)?;
        let others = self.schedules().iter().filter(|s| &s.agent != name).count();
        let memories = match self.agent(name) {
            Some(record) => self
                .inner
                .engine
                .store
                .all_memories(&ProjectId(record.scope))?
                .into_iter()
                .filter(|m| bundle.memories.iter().all(|b| b.id != m.id))
                .count(),
            None => 0,
        };
        if others + bundle.schedules.len() > CARRIED_SCHEDULES
            || memories + bundle.memories.len() > ark_store::MEMORY_MAX
        {
            return Err(MoveRefusal::Full(name.clone()).into());
        }
        self.inner.put_arrival(id, &Arrival::Asleep { bundle })
    }

    async fn start(&self, id: String) -> Result<AgentRecord, OrchError> {
        let _guard = self.inner.conversations.lock().await;
        let bundle = match self.inner.arrival(&id)? {
            Some(Arrival::Asleep { bundle }) => bundle,
            Some(Arrival::Awake { agent }) => {
                return self
                    .agent(&agent)
                    .ok_or(OrchError::UnknownAgent(agent.clone()))
            }
            Some(Arrival::Never) | None => return Err(MoveRefusal::Cancelled.into()),
        };
        self.ready(&bundle.spec.name)?;
        let spec = bundle.spec.clone();
        self.inner
            .spawn_record_of(
                spec,
                None,
                None,
                None,
                None,
                Which {
                    kind: AgentKind::Colleague,
                    taking: Some(Taking { id, bundle }),
                },
            )
            .await
    }

    async fn stop_copy(&self, id: &str, agent: &str) -> Result<Reply, OrchError> {
        let _guard = self.inner.conversations.lock().await;
        if !matches!(self.inner.arrival(id)?, Some(Arrival::Awake { .. })) {
            self.inner.put_arrival(id, &Arrival::Never)?;
        }
        {
            let _one = self.inner.ticks.lock().unwrap();
            let Some(record) = self.agent(agent) else {
                return Ok(Reply::Done);
            };
            let live = record.state != AgentState::Terminated;
            let away = self.inner.away(&record.scope)?;
            let moved = record.moves.iter().any(|m| m == id);
            match away {
                Some(away) if away.id == id => {
                    if !live {
                        return Ok(Reply::Done);
                    }
                    self.remove(record)?;
                }
                Some(away) if moved && away.stay == Stay::Sealed => return Ok(Reply::MovedOn),
                // Being moved on right now: asked again once that ended.
                Some(_) if moved => {
                    self.inner.may_start(&record)?;
                    return Ok(Reply::Done);
                }
                None if moved && live => {
                    self.pause_all(agent)?;
                    return Ok(Reply::Done);
                }
                _ => return Ok(Reply::Done),
            }
        }
        let inner = &self.inner;
        inner.emit(EventKind::AgentState {
            agent: agent.to_string(),
            state: AgentState::Terminated,
        });
        inner.models.close(&inner.lane(agent)).await;
        inner.close_all_thread_models(agent).await;
        Ok(Reply::Done)
    }

    fn pause_all(&self, agent: &str) -> Result<(), OrchError> {
        let mut schedules: Vec<ScheduleRecord> = self
            .schedules()
            .into_iter()
            .filter(|s| s.agent == agent && !s.paused() && s.kept())
            .collect();
        for s in &mut schedules {
            s.apply(ScheduleEvent::Pause)?;
            s.admission_slot_ms = None;
        }
        let project = self.inner.project.id.as_str();
        let values = schedules
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        let records: Vec<_> = schedules
            .iter()
            .zip(&values)
            .map(|(s, v)| (SCHEDULE, s.id.as_str(), project, v))
            .collect();
        self.inner.engine.store.put_records(&records)?;
        self.inner
            .state
            .lock()
            .unwrap()
            .schedules
            .extend(schedules.into_iter().map(|s| (s.id.clone(), s)));
        Ok(())
    }
}

/// Refuse an agent that works or asks.
fn idle(st: &State, agent: &AgentRecord) -> Result<(), MoveRefusal> {
    let name = &agent.name;
    let mut open = st
        .tasks
        .values()
        .map(|t| &t.record)
        .filter(|t| &t.owner == name && !t.state.is_final())
        .peekable();
    if open
        .clone()
        .any(|t| t.question.as_ref().is_some_and(Question::open))
    {
        return Err(MoveRefusal::Asking(name.clone()));
    }
    let continuing = st
        .schedules
        .values()
        .any(|s| &s.agent == name && s.continuing());
    if open.peek().is_some() || !agent.running.is_empty() || continuing {
        return Err(MoveRefusal::Working(name.clone()));
    }
    Ok(())
}
