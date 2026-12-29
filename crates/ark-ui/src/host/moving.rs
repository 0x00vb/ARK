//! Moving an agent to another computer the person picked, and back (ADR 0114). This computer
//! makes every call of a move, on itself or over the link: `take` while the computer that has
//! the agent holds it, one write that says it lives on the other one, then `start`. It arrives
//! asleep, so before `start` only the first computer may run it and after it only the second.

use super::*;
use crate::resource::ResourceOperationKind;
use ark_interact::ark_orchestrate::{
    AgentState, Away, Carry, MoveRefusal, Orchestrator, Reply, Stay,
};
use ark_interact::held::HeldChat;
use ark_interact::links::State;
use placed::{Older, Placed, PLACED};
use serde::{Deserialize, Serialize};

/// A move not ended, keyed by `{project}:{agent}`.
const MOVE: &str = "agent_move";
/// A call still to make after a move ended or was given up.
const OWED: &str = "agent_owed";
/// How long one call of a move waits for an answer.
const CALL: std::time::Duration = std::time::Duration::from_secs(8);
/// The pauses between tries of a move that waits, growing from the first to the second.
pub(super) const RETRY: (std::time::Duration, std::time::Duration) = (
    std::time::Duration::from_secs(2),
    std::time::Duration::from_secs(60),
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Way {
    /// From this computer to `place`.
    Out,
    /// From `place` to this computer.
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// The computer that has it holds it and the other has not saved all of it yet, as far
    /// as this one knows. Cancel wakes it where it is.
    Taking,
    /// It lives on the destination and may not run there yet.
    Starting,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Move {
    id: String,
    project: String,
    agent: String,
    place: String,
    /// The computer's identity, which outlasts the name of its link.
    #[serde(default)]
    runtime: String,
    /// The chat held on `place` the calls go through.
    session: String,
    way: Way,
    step: Step,
    since_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Owed {
    project: String,
    agent: String,
    /// The computer to ask; none is this one.
    at: Option<At>,
    call: Carry,
    /// The person chose to run it here while that computer may run it too.
    may_run: bool,
    /// It answered that its copy had moved on: said once, then dropped.
    moved_on: bool,
}

/// The computer an owed call goes to. Its identity outlasts the name of its link.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct At {
    place: String,
    runtime: String,
    session: String,
}

/// What the person asks of `agent_move`.
#[derive(Debug, Deserialize)]
struct Ask {
    agent: String,
    project: String,
    /// A link's name, or none for this computer.
    #[serde(default)]
    place: Option<String>,
    #[serde(default)]
    cancel: bool,
    #[serde(default)]
    use_here: bool,
}

/// Where one call of a move goes.
#[derive(Clone, Copy)]
enum Side<'a> {
    Here,
    There(&'a HeldChat),
}

/// A call of a move that did not do what it asks.
enum Failed {
    /// It was answered: nothing changed there.
    Refused(anyhow::Error),
    /// No answer: it may or may not have been done.
    Lost(anyhow::Error),
}

impl From<Failed> for anyhow::Error {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Refused(e) | Failed::Lost(e) => e,
        }
    }
}

fn key(project: &str, agent: &str) -> String {
    format!("{project}:{agent}")
}

fn owed_key(call: &Carry) -> Option<String> {
    let (id, what) = match call {
        Carry::Release { id, .. } => (id, "release"),
        Carry::Stop { id, .. } => (id, "stop"),
        _ => return None,
    };
    Some(format!("{id}:{what}"))
}

impl Host {
    fn moves<T: serde::de::DeserializeOwned>(&self, kind: &str) -> Vec<T> {
        self.engine
            .store
            .list_records(kind, None)
            .unwrap_or_else(|error| {
                tracing::error!(%error, "could not read the moves of agents");
                Vec::new()
            })
            .into_iter()
            .filter_map(|v| match serde_json::from_value(v) {
                Ok(row) => Some(row),
                Err(error) => {
                    tracing::warn!(%error, "skipped a record of a move that does not read");
                    None
                }
            })
            .collect()
    }

    fn move_of(&self, project: &str, agent: &str) -> anyhow::Result<Option<Move>> {
        Ok(self
            .engine
            .store
            .get_record(MOVE, &key(project, agent))?
            .map(serde_json::from_value)
            .transpose()?)
    }

    fn move_keep(&self, m: &Move) -> anyhow::Result<()> {
        self.engine.store.put_record(
            MOVE,
            &key(&m.project, &m.agent),
            &m.project,
            &serde_json::to_value(m)?,
        )?;
        Ok(())
    }

    /// Refused while a move of `agent` has not ended.
    pub(super) fn not_moving(&self, project: &str, agent: &str) -> anyhow::Result<()> {
        match self.move_of(project, agent)? {
            Some(m) => Err(MoveRefusal::Moving {
                agent: m.agent,
                to: match m.way {
                    Way::Out => m.place,
                    Way::Back => "this computer".into(),
                },
            }
            .into()),
            None => Ok(()),
        }
    }

    /// One at a time for each agent: two windows, or a window and a retry.
    async fn move_lock(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = self
            .moving
            .lock()
            .unwrap()
            .entry(key.to_string())
            .or_default()
            .clone();
        lock.lock_owned().await
    }

    fn moving_to(&self, m: &Move) -> At {
        At {
            place: m.place.clone(),
            runtime: m.runtime.clone(),
            session: m.session.clone(),
        }
    }

    /// The chat the calls of a move go through. A computer removed and added again under
    /// another name is found by its identity.
    async fn move_chat(self: &Arc<Self>, project: &Project, at: &At) -> anyhow::Result<HeldChat> {
        if let Some(chat) = ark_interact::held::list(&self.engine, None)
            .into_iter()
            .find(|c| c.session == at.session && self.links.state(&c.place).is_some())
        {
            return Ok(chat);
        }
        let place = self.links.name_of(&at.runtime);
        self.place_anchor(place.as_deref().unwrap_or(&at.place), project)
            .await
    }

    fn at(chat: &HeldChat) -> At {
        At {
            place: chat.place.clone(),
            runtime: chat.runtime.clone(),
            session: chat.session.clone(),
        }
    }

    async fn carry(&self, o: &Orchestrator, side: Side<'_>, call: Carry) -> Result<Reply, Failed> {
        let (reply, on) = match side {
            Side::Here => (o.carry(call).await, None),
            Side::There(chat) => {
                let place = chat.place.clone();
                let lost = |e: anyhow::Error| Failed::Lost(e.context(place.to_string()));
                if self.links.state(&chat.place) != Some(State::Ok) {
                    return Err(Failed::Lost(anyhow::anyhow!("{place} is not answering")));
                }
                let input = serde_json::to_value(&call).map_err(|e| Failed::Refused(e.into()))?;
                let asked = self.place_op(chat, ResourceOperationKind::AgentCarry, input);
                let answer = match tokio::time::timeout(CALL, asked).await {
                    Ok(Ok(answer)) => answer,
                    Ok(Err(e)) if e.is::<Older>() => return Err(Failed::Refused(e)),
                    Ok(Err(e)) => return Err(lost(e)),
                    Err(_) => {
                        return Err(Failed::Lost(anyhow::anyhow!(
                            "{place} did not answer in time"
                        )))
                    }
                };
                let reply = serde_json::from_value(answer).map_err(|e| lost(e.into()))?;
                (reply, Some(place))
            }
        };
        match reply {
            Reply::Refused { why } => Err(Failed::Refused(match on {
                Some(place) => anyhow::anyhow!("On {place}: {why}"),
                None => anyhow::anyhow!(why),
            })),
            reply => Ok(reply),
        }
    }

    /// `agent_move {agent, project, place | cancel | use_here}`. Asking for where the agent
    /// already is changes nothing. Answers `{waiting}` when the move goes on by itself.
    pub(super) async fn agent_move(self: &Arc<Self>, params: &Value) -> anyhow::Result<Value> {
        let ask: Ask = serde_json::from_value(params.clone())?;
        let project = self.top_project(&ask.project)?;
        let agent = ask.agent.as_str();
        let id = project.id.as_str();
        let _one = self.move_lock(&key(id, agent)).await;
        self.pay(&key(id, agent)).await;
        let moving = self.move_of(id, agent)?;
        if ask.cancel || ask.use_here {
            self.way_out(&project, agent, moving, ask.use_here).await?;
            return Ok(json!({ "agent": agent }));
        }
        let to = ask.place.as_deref().filter(|p| !p.is_empty());
        let placed = self.placed_get(id, agent);
        if let Some(at) = placed.as_ref().filter(|p| p.mirror) {
            anyhow::ensure!(
                to == Some(at.place.as_str()),
                "`{agent}` lives on {}: move it there",
                at.place
            );
            return Ok(json!({ "agent": agent, "place": to, "session": at.session }));
        }
        let waiting = |place: &str| json!({ "agent": agent, "place": to, "waiting": place });
        if let Some(m) = moving {
            let target = (m.way == Way::Out).then_some(m.place.as_str());
            if to != target {
                self.not_moving(id, agent)?;
            }
            let place = m.place.clone();
            if !self.drive(m).await? {
                return Ok(waiting(&place));
            }
        } else {
            match (placed, to) {
                (Some(at), Some(to)) if at.place == to => {
                    self.settle_away(&project, agent).await?;
                }
                (Some(at), to) => {
                    // Asked before anything is brought back, so that a refusal changes nothing.
                    if let Some(next) = to {
                        self.answers(&project, next).await?;
                    }
                    let place = at.place.clone();
                    if !self.begin(&project, agent, Way::Back, &place).await? {
                        return Ok(waiting(&place));
                    }
                    if let Some(next) = to {
                        if !self.begin(&project, agent, Way::Out, next).await? {
                            return Ok(waiting(next));
                        }
                    }
                }
                (None, Some(to)) => {
                    if !self.begin(&project, agent, Way::Out, to).await? {
                        return Ok(waiting(to));
                    }
                }
                (None, None) => {}
            }
        }
        let session = self.placed_get(id, agent).map(|p| p.session);
        Ok(json!({ "agent": agent, "place": to, "session": session }))
    }

    /// The chat held on `place` once the computer there answered that it moves agents.
    async fn answers(self: &Arc<Self>, project: &Project, place: &str) -> anyhow::Result<HeldChat> {
        anyhow::ensure!(
            self.links.state(place) == Some(State::Ok),
            "{place} is not answering"
        );
        let chat = self.place_anchor(place, project).await?;
        let o = self.siblings.project_orchestrator(&project.id)?;
        self.carry(&o, Side::There(&chat), Carry::Ready { agent: None })
            .await?;
        Ok(chat)
    }

    /// Start a move, after every refusal that changes nothing.
    async fn begin(
        self: &Arc<Self>,
        project: &Project,
        agent: &str,
        way: Way,
        place: &str,
    ) -> anyhow::Result<bool> {
        let o = self.siblings.project_orchestrator(&project.id)?;
        let chat = self.answers(project, place).await?;
        let ready = Carry::Ready {
            agent: Some(agent.into()),
        };
        match way {
            Way::Out => {
                let local = self.local_agent(project, agent).await?;
                anyhow::ensure!(
                    local.state != AgentState::Terminated,
                    "no agent `{agent}` in `{}`",
                    project.id
                );
                self.carry(&o, Side::There(&chat), ready).await?;
            }
            Way::Back => {
                // ARK 0.76.2 and earlier could stop with the agent on both computers: the
                // one here is set aside, as that move would have done.
                if o.away(agent).is_none() {
                    o.set_aside(agent).await?;
                }
                self.carry(&o, Side::Here, ready).await?;
            }
        }
        let m = Move {
            id: uuid::Uuid::new_v4().simple().to_string(),
            project: project.id.as_str().into(),
            agent: agent.into(),
            place: place.into(),
            runtime: chat.runtime.clone(),
            session: chat.session.clone(),
            way,
            step: Step::Taking,
            since_ms: ark_os::time::now_ms(),
        };
        self.move_keep(&m)?;
        self.drive(m).await
    }

    /// Go on with a move from where its record says. `false` when it waits for the other
    /// computer. An error before the seal gives the move up; after it, the record stays.
    async fn drive(self: &Arc<Self>, mut m: Move) -> anyhow::Result<bool> {
        let done = self.drive_on(&mut m).await;
        if !matches!(done, Ok(true)) {
            self.move_waits.notify_one();
        }
        self.emit(json!({ "kind": "attention", "linked": true }));
        done
    }

    async fn drive_on(self: &Arc<Self>, m: &mut Move) -> anyhow::Result<bool> {
        let project = self.top_project(&m.project)?;
        let o = self.siblings.project_orchestrator(&project.id)?;
        let chat = self.move_chat(&project, &self.moving_to(m)).await?;
        let (holder, dest) = match m.way {
            Way::Out => (Side::Here, Side::There(&chat)),
            Way::Back => (Side::There(&chat), Side::Here),
        };
        let (id, agent) = (m.id.clone(), m.agent.clone());
        if m.step == Step::Taking {
            let hold = Carry::Hold {
                id: id.clone(),
                agent: agent.clone(),
                to: match m.way {
                    Way::Out => m.place.clone(),
                    Way::Back => "another computer".into(),
                },
            };
            let mut bundle = match self.carry(&o, holder, hold).await {
                Ok(Reply::Held { bundle }) => bundle,
                Ok(_) => anyhow::bail!("{} did not say what `{agent}` is", m.place),
                Err(Failed::Lost(_)) => return Ok(false),
                Err(Failed::Refused(e)) => return self.give_up(m, &chat, e).await,
            };
            if m.way == Way::Out && !self.place_offers(&chat, bundle.spec.model.as_deref()).await {
                bundle.spec.model = None;
            }
            let take = Carry::Take {
                id: id.clone(),
                bundle,
            };
            match self.carry(&o, dest, take).await {
                Ok(_) => {}
                Err(Failed::Lost(_)) => return Ok(false),
                Err(Failed::Refused(e)) => return self.give_up(m, &chat, e).await,
            }
            m.step = Step::Starting;
            match m.way {
                // One write: it lives there, and the copy here is sealed.
                Way::Out => {
                    let record = self.local_agent(&project, &agent).await?;
                    let placed = serde_json::to_value(Placed {
                        project: m.project.clone(),
                        place: m.place.clone(),
                        session: chat.session.clone(),
                        record,
                        folder: None,
                        own_folder: false,
                        mirror: false,
                        preview: String::new(),
                    })?;
                    let (at, moved) = (key(&m.project, &agent), serde_json::to_value(&*m)?);
                    o.seal(
                        &id,
                        &agent,
                        &[
                            (PLACED, &at, &m.project, &placed),
                            (MOVE, &at, &m.project, &moved),
                        ],
                    )?;
                }
                Way::Back => self.move_keep(m)?,
            }
        }
        if m.way == Way::Back {
            let seal = Carry::Seal {
                id: id.clone(),
                agent: agent.clone(),
            };
            match self.carry(&o, holder, seal).await {
                Ok(_) => {}
                Err(Failed::Lost(_)) => return Ok(false),
                // Cancelled on that computer: it runs there, and nothing arrived here.
                Err(Failed::Refused(e)) => return self.give_up(m, &chat, e).await,
            }
        }
        let started = match self.carry(&o, dest, Carry::Start { id: id.clone() }).await {
            Ok(Reply::Started { agent }) => *agent,
            Ok(_) => anyhow::bail!("{} did not start `{agent}`", m.place),
            Err(Failed::Lost(_)) => return Ok(false),
            Err(Failed::Refused(e)) => return Err(e),
        };
        let back = m.way == Way::Back;
        if !back {
            if let Some(mut placed) = self.placed_get(&m.project, &agent) {
                placed.record = started;
                match self.place_folder(&chat, &agent, None).await {
                    Ok((folder, own)) => {
                        placed.folder = Some(folder);
                        placed.own_folder = own;
                    }
                    Err(error) => tracing::warn!(%error, "could not read a moved agent's folder"),
                }
                self.placed_keep(&placed)?;
            }
        }
        // Started with everything: only deleting the sealed copy is left. A `stop` also
        // pauses it if it was let go there meanwhile.
        let holder = back.then(|| Self::at(&chat));
        let stop = Carry::Stop {
            id: id.clone(),
            agent: agent.clone(),
        };
        self.end_move(m, vec![(holder, stop, false)], back)?;
        self.pay(&key(&m.project, &agent)).await;
        Ok(true)
    }

    /// Drop the move's record, and with `unplace` the record of where the agent is, in the
    /// same write as the calls still to make.
    fn end_move(
        &self,
        m: &Move,
        owed: Vec<(Option<At>, Carry, bool)>,
        unplace: bool,
    ) -> anyhow::Result<()> {
        let id = key(&m.project, &m.agent);
        self.placed_reads.lock().unwrap().remove(&id);
        self.engine
            .store
            .transact_records::<_, anyhow::Error>(&m.project, |tx| {
                for (at, call, may_run) in owed {
                    let Some(owed_at) = owed_key(&call) else {
                        continue;
                    };
                    let row = Owed {
                        project: m.project.clone(),
                        agent: m.agent.clone(),
                        at,
                        call,
                        may_run,
                        moved_on: false,
                    };
                    tx.put_record(OWED, &owed_at, &serde_json::to_value(row)?)?;
                }
                if unplace {
                    tx.delete_record(PLACED, &id)?;
                }
                tx.delete_record(MOVE, &id)?;
                Ok(())
            })
    }

    /// End a move that has not passed the seal: the holder's copy wakes, the sleeping one
    /// is dropped.
    async fn cancel(self: &Arc<Self>, m: &Move, chat: &HeldChat) -> anyhow::Result<()> {
        let release = Carry::Release {
            id: m.id.clone(),
            agent: m.agent.clone(),
        };
        let stop = Carry::Stop {
            id: m.id.clone(),
            agent: m.agent.clone(),
        };
        let there = Some(Self::at(chat));
        let (holder, dest) = match m.way {
            Way::Out => (None, there),
            Way::Back => (there, None),
        };
        self.end_move(
            m,
            vec![(holder, release, false), (dest, stop, false)],
            false,
        )?;
        self.pay(&key(&m.project, &m.agent)).await;
        Ok(())
    }

    async fn give_up(
        self: &Arc<Self>,
        m: &Move,
        chat: &HeldChat,
        why: anyhow::Error,
    ) -> anyhow::Result<bool> {
        self.cancel(m, chat).await?;
        Err(why)
    }

    /// The person's one way out of a move that waits: cancel before the seal, "use it here"
    /// after it. A computer that only holds or sealed the agent, with no record of the move,
    /// lets it go.
    async fn way_out(
        self: &Arc<Self>,
        project: &Project,
        agent: &str,
        moving: Option<Move>,
        use_here: bool,
    ) -> anyhow::Result<()> {
        let o = self.siblings.project_orchestrator(&project.id)?;
        let Some(m) = moving else {
            if let Some(Away { id, stay, .. }) = o.away(agent) {
                anyhow::ensure!(
                    use_here == (stay == Stay::Sealed),
                    "that move changed: look again"
                );
                let release = Carry::Release {
                    id,
                    agent: agent.into(),
                };
                self.carry(&o, Side::Here, release).await?;
                self.emit(json!({ "kind": "attention", "linked": true }));
            }
            return Ok(());
        };
        anyhow::ensure!(
            use_here == (m.step == Step::Starting),
            "that move changed: look again"
        );
        let chat = self.move_chat(project, &self.moving_to(&m)).await?;
        if !use_here {
            self.cancel(&m, &chat).await?;
        } else {
            let (id, agent) = (m.id.clone(), m.agent.clone());
            let stop = (
                Some(Self::at(&chat)),
                Carry::Stop {
                    id: id.clone(),
                    agent: agent.clone(),
                },
                true,
            );
            match m.way {
                Way::Out => {
                    let release = Carry::Release { id, agent };
                    self.end_move(&m, vec![(None, release, false), stop], true)?;
                }
                Way::Back => {
                    self.carry(&o, Side::Here, Carry::Start { id }).await?;
                    self.end_move(&m, vec![stop], true)?;
                }
            }
            self.pay(&key(&m.project, &m.agent)).await;
        }
        self.emit(json!({ "kind": "attention", "linked": true }));
        Ok(())
    }

    /// Make the calls owed for one agent. The caller holds its lock.
    async fn pay(self: &Arc<Self>, agent_key: &str) {
        let owed: Vec<Owed> = self.moves(OWED);
        for owed in owed
            .into_iter()
            .filter(|o| !o.moved_on && key(&o.project, &o.agent) == agent_key)
        {
            if let Err(error) = self.pay_one(owed).await {
                tracing::debug!(%error, "a call of a move still waits");
                self.move_waits.notify_one();
            }
        }
    }

    async fn pay_one(self: &Arc<Self>, mut owed: Owed) -> anyhow::Result<()> {
        let o = self
            .siblings
            .project_orchestrator(&ProjectId(owed.project.clone()))?;
        let chat = match &owed.at {
            Some(at) => {
                let project = self.top_project(&owed.project)?;
                Some(self.move_chat(&project, at).await?)
            }
            None => None,
        };
        let side = chat.as_ref().map_or(Side::Here, Side::There);
        let reply = self.carry(&o, side, owed.call.clone()).await?;
        let Some(id) = owed_key(&owed.call) else {
            return Ok(());
        };
        if matches!(reply, Reply::MovedOn) && owed.may_run {
            owed.moved_on = true;
            self.engine.store.put_record(
                OWED,
                &id,
                &owed.project,
                &serde_json::to_value(&owed)?,
            )?;
        } else {
            self.engine.store.delete_record(OWED, &id)?;
        }
        self.emit(json!({ "kind": "attention", "linked": true }));
        Ok(())
    }

    /// Go on with every move and owed call. Whether any still waits.
    pub(super) async fn resume_moves(self: &Arc<Self>) -> bool {
        let moves: Vec<Move> = self.moves(MOVE);
        let owed: Vec<Owed> = self.moves(OWED);
        let agents: std::collections::BTreeSet<String> = moves
            .iter()
            .map(|m| key(&m.project, &m.agent))
            .chain(
                owed.iter()
                    .filter(|o| !o.moved_on)
                    .map(|o| key(&o.project, &o.agent)),
            )
            .collect();
        for agent_key in &agents {
            let _one = self.move_lock(agent_key).await;
            self.pay(agent_key).await;
            let Some((project, agent)) = agent_key.split_once(':') else {
                continue;
            };
            match self.move_of(project, agent) {
                Ok(Some(m)) => {
                    if let Err(error) = self.drive(m).await {
                        tracing::warn!(%error, agent, "a move did not go on");
                    }
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, agent, "could not read a move"),
            }
        }
        !self.moves::<Move>(MOVE).is_empty() || self.moves::<Owed>(OWED).iter().any(|o| !o.moved_on)
    }

    /// What the agents listing says of moves: a row that waits carries `move` with its one
    /// action, and `also_on` or `moved_on` a computer the person was told about.
    pub(super) fn show_moves(&self, list: &mut Vec<Value>) {
        let moves: Vec<Move> = self.moves(MOVE);
        let owed: Vec<Owed> = self.moves(OWED);
        let away: Vec<Away> = self.moves("agent_away");
        let is = |row: &Value, project: &str, agent: &str| {
            row["project"] == project && row["name"] == agent
        };
        // Sealed for a move out: it lives on the other computer, which its placed row shows.
        let placed: Vec<(Value, Value)> = list
            .iter()
            .filter(|row| !row["place"].is_null())
            .map(|row| (row["project"].clone(), row["name"].clone()))
            .collect();
        list.retain(|row| {
            !row["place"].is_null()
                || !placed.contains(&(row["project"].clone(), row["name"].clone()))
                || !away
                    .iter()
                    .any(|a| a.stay == Stay::Sealed && is(row, &a.project, &a.agent))
        });
        for row in list.iter_mut() {
            if let Some(m) = moves.iter().find(|m| is(row, &m.project, &m.agent)) {
                row["move"] = json!({
                    "on": m.place,
                    "action": if m.step == Step::Taking { "cancel" } else { "use_here" },
                    "since_ms": m.since_ms,
                });
            } else if let Some(a) = away
                .iter()
                .find(|a| row["place"].is_null() && is(row, &a.project, &a.agent))
            {
                row["move"] = json!({
                    "on": a.to,
                    "action": if a.stay == Stay::Held { "cancel" } else { "use_here" },
                    "since_ms": 0,
                });
            }
            let owed: Vec<&Owed> = owed
                .iter()
                .filter(|o| is(row, &o.project, &o.agent))
                .collect();
            for o in owed {
                let Some(at) = o.at.as_ref().filter(|_| o.may_run) else {
                    continue;
                };
                if !o.moved_on {
                    row["also_on"] = json!(at.place);
                } else if let Some(id) = owed_key(&o.call) {
                    row["moved_on"] = json!(at.place);
                    if let Err(error) = self.engine.store.delete_record(OWED, &id) {
                        tracing::warn!(%error, "could not drop what was said about a move");
                    }
                }
            }
        }
    }
}
