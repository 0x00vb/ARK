//! Moving an agent to another computer the person picked, and back (ADR 0114). This computer
//! makes every call of a move, on itself or over the link: `take` while the computer that has
//! the agent holds it, one write that says it lives on the other one, then `start`. It arrives
//! asleep, so before `start` only the first computer may run it and after it only the second.

use super::*;
use crate::resource::ResourceOperationKind;
use ark_interact::ark_orchestrate::{
    AgentSpec, AgentState, Arrival, Away, Carry, MoveRefusal, Orchestrator, Reply, Stay,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Move {
    id: String,
    project: String,
    agent: String,
    /// The other computer.
    #[serde(flatten)]
    at: At,
    way: Way,
    step: Step,
    since_ms: u64,
    /// Why the destination refused to start it, as long as it does.
    refused: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Owed {
    project: String,
    agent: String,
    /// The computer to ask; none is this one.
    at: Option<At>,
    call: Carry,
    /// The person chose to run it here while that computer may run it too, and has not
    /// dismissed the line that says so.
    may_run: bool,
}

/// The computer an owed call goes to. Its identity outlasts the name of its link.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    #[serde(default)]
    dismiss: bool,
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

/// What another computer calls this one.
fn computer_name() -> String {
    let said = std::process::Command::new("hostname").output().ok();
    let name = said.map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .replace(".local", "")
    });
    let name = name.filter(|name| !name.is_empty());
    name.unwrap_or_else(|| "another computer".into())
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
                    Way::Out => m.at.place,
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

    /// The chat the calls of a move go through. A computer removed and added again under
    /// another name is found by its identity.
    async fn move_chat(self: &Arc<Self>, project: &Project, at: &At) -> anyhow::Result<HeldChat> {
        let place = self.links.name_of(&at.runtime);
        let place = place.unwrap_or_else(|| at.place.clone());
        // Another computer may have taken the name: it is never asked, nor sent the project.
        let other = self
            .links
            .runtime_id(&place)
            .is_some_and(|r| r != at.runtime);
        anyhow::ensure!(!other, "{place} is not answering");
        if let Some(chat) = ark_interact::held::list(&self.engine, None)
            .into_iter()
            .find(|c| c.session == at.session && c.place == place && c.runtime == at.runtime)
        {
            return Ok(chat);
        }
        self.place_anchor(&place, project).await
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
        let done = self.asked_move(params).await;
        // What waits now is tried again, and every window lists again. Only from here: a try
        // that wakes the retries itself never waits between them.
        self.move_waits.notify_one();
        self.emit(json!({ "kind": "attention", "linked": true }));
        done
    }

    async fn asked_move(self: &Arc<Self>, params: &Value) -> anyhow::Result<Value> {
        let ask: Ask = serde_json::from_value(params.clone())?;
        let project = self.top_project(&ask.project)?;
        let agent = ask.agent.as_str();
        let id = project.id.as_str();
        let _one = self.move_lock(&key(id, agent)).await;
        self.pay(&key(id, agent)).await;
        if ask.dismiss {
            self.dismiss(&key(id, agent))?;
            return Ok(json!({ "agent": agent }));
        }
        let moving = self.move_of(id, agent)?;
        if ask.cancel || ask.use_here {
            self.way_out(&project, agent, moving, ask.use_here).await?;
            return Ok(json!({ "agent": agent }));
        }
        let to = ask.place.as_deref().filter(|p| !p.is_empty());
        let placed = self
            .placed_get(id, agent)
            .filter(|p| p.record.state != AgentState::Terminated);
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
            let target = (m.way == Way::Out).then_some(m.at.place.as_str());
            if to != target {
                self.not_moving(id, agent)?;
            }
            let place = m.at.place.clone();
            if !self.drive(m).await? {
                return Ok(waiting(&place));
            }
        } else {
            match (placed, to) {
                (Some(at), Some(to)) if at.place == to => {}
                (Some(at), Some(to)) => anyhow::bail!(
                    "`{agent}` is on {}: bring it here first, then move it to {to}",
                    at.place
                ),
                (Some(at), None) => {
                    if !self.begin(&project, agent, Way::Back, &at.place).await? {
                        return Ok(waiting(&at.place));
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

    /// Start a move, after every refusal that changes nothing.
    async fn begin(
        self: &Arc<Self>,
        project: &Project,
        agent: &str,
        way: Way,
        place: &str,
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(
            self.links.state(place) == Some(State::Ok),
            "{place} is not answering"
        );
        // Asked before the project is copied there.
        if self.links.rehello(place).await?["agent_move"] != true {
            return Err(Older(place.into()).into());
        }
        // A `stop` it has not heard would pause the agent after it arrived again.
        let unheard = self.moves::<Owed>(OWED).into_iter().any(|o| {
            let there = o.at.and_then(|at| self.links.name_of(&at.runtime));
            o.project == project.id.as_str() && o.agent == agent && there.as_deref() == Some(place)
        });
        anyhow::ensure!(
            !unheard,
            "{place} has not heard of the last move of `{agent}` yet: try again when it has"
        );
        let chat = self.place_anchor(place, project).await?;
        let m = Move {
            id: uuid::Uuid::new_v4().simple().to_string(),
            project: project.id.as_str().into(),
            agent: agent.into(),
            at: At {
                place: place.into(),
                runtime: chat.runtime.clone(),
                session: chat.session.clone(),
            },
            way,
            step: Step::Taking,
            since_ms: ark_os::time::now_ms(),
            refused: None,
        };
        self.move_keep(&m)?;
        self.drive(m).await
    }

    /// Go on with a move from where its record says. `false` when it waits for the other
    /// computer. An error before the seal gives the move up; after it, the record stays.
    async fn drive(self: &Arc<Self>, mut m: Move) -> anyhow::Result<bool> {
        let before = self.move_of(&m.project, &m.agent)?;
        let done = self.drive_on(&mut m).await;
        if self.move_of(&m.project, &m.agent)? != before {
            self.emit(json!({ "kind": "attention", "linked": true }));
        }
        done
    }

    async fn drive_on(self: &Arc<Self>, m: &mut Move) -> anyhow::Result<bool> {
        let project = self.top_project(&m.project)?;
        let o = self.siblings.project_orchestrator(&project.id)?;
        let chat = self.move_chat(&project, &m.at.clone()).await?;
        let (holder, dest) = match m.way {
            Way::Out => (Side::Here, Side::There(&chat)),
            Way::Back => (Side::There(&chat), Side::Here),
        };
        let (id, agent) = (m.id.clone(), m.agent.clone());
        if m.step == Step::Taking {
            // What each of the two calls the other, and its runtime.
            let here = || {
                (
                    computer_name(),
                    ark_interact::held::runtime_id(&self.engine),
                )
            };
            let there = || (m.at.place.clone(), m.at.runtime.clone());
            let ((to, held_for), (from, taken_from)) = match m.way {
                Way::Out => (there(), here()),
                Way::Back => (here(), there()),
            };
            let hold = Carry::Hold {
                id: id.clone(),
                agent: agent.clone(),
                to,
                runtime: held_for,
            };
            let bundle = match self.carry(&o, holder, hold).await {
                Ok(Reply::Held { bundle }) => bundle,
                Ok(_) => anyhow::bail!("{} did not say what `{agent}` is", m.at.place),
                Err(Failed::Lost(_)) => return Ok(false),
                Err(Failed::Refused(e)) => return self.give_up(m, e).await,
            };
            let take = Carry::Take {
                id: id.clone(),
                from,
                runtime: taken_from,
                home: m.way == Way::Back,
                bundle,
            };
            match self.carry(&o, dest, take).await {
                Ok(_) => {}
                Err(Failed::Lost(_)) => return Ok(false),
                Err(Failed::Refused(e)) => return self.give_up(m, e).await,
            }
            m.step = Step::Starting;
            match m.way {
                // One write: it lives there, and the copy here is sealed.
                Way::Out => {
                    let record = self.local_agent(&project, &agent).await?;
                    let placed = serde_json::to_value(Placed {
                        project: m.project.clone(),
                        place: m.at.place.clone(),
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
                Err(Failed::Refused(e)) => return self.give_up(m, e).await,
            }
        }
        let asked = self.carry(&o, dest, Carry::Start { id: id.clone() }).await;
        // It cannot run here and never did: it goes on where it was.
        let asked = match asked {
            Err(Failed::Refused(e)) if m.way == Way::Back => return self.give_up(m, e).await,
            asked => asked,
        };
        let refused = match &asked {
            Err(Failed::Refused(e)) => Some(e.to_string()),
            _ => None,
        };
        if refused != m.refused {
            m.refused = refused;
            self.move_keep(m)?;
        }
        let started = match asked {
            Ok(Reply::Started { agent }) => *agent,
            Ok(_) => anyhow::bail!("{} did not start `{agent}`", m.at.place),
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
        let holder = back.then(|| m.at.clone());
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
    async fn cancel(self: &Arc<Self>, m: &Move) -> anyhow::Result<()> {
        let release = Carry::Release {
            id: m.id.clone(),
            agent: m.agent.clone(),
        };
        let stop = Carry::Stop {
            id: m.id.clone(),
            agent: m.agent.clone(),
        };
        let there = Some(m.at.clone());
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

    async fn give_up(self: &Arc<Self>, m: &Move, why: anyhow::Error) -> anyhow::Result<bool> {
        self.cancel(m).await?;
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
            let arrived = self.asleep().into_iter().find_map(|(a, ..)| {
                (a.project == project.id.as_str() && a.agent == agent).then_some(a.id)
            });
            let call = match (arrived, o.away(agent)) {
                (Some(id), _) if use_here => Carry::Start { id },
                (_, Some(Away { id, stay, .. })) => {
                    anyhow::ensure!(
                        use_here == (stay == Stay::Sealed),
                        "that move changed: look again"
                    );
                    Carry::Release {
                        id,
                        agent: agent.into(),
                    }
                }
                _ => return Ok(()),
            };
            self.carry(&o, Side::Here, call).await?;
            return Ok(());
        };
        anyhow::ensure!(
            use_here == (m.step == Step::Starting),
            "that move changed: look again"
        );
        // No call here needs a chat there: its computer may be gone, or removed.
        if !use_here {
            self.cancel(&m).await?;
        } else {
            let (id, agent) = (m.id.clone(), m.agent.clone());
            let stop = (
                Some(m.at.clone()),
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
        Ok(())
    }

    /// Make the calls owed for one agent. The caller holds its lock.
    async fn pay(self: &Arc<Self>, agent_key: &str) {
        let owed: Vec<Owed> = self.moves(OWED);
        for owed in owed
            .into_iter()
            .filter(|o| key(&o.project, &o.agent) == agent_key)
        {
            if let Err(error) = self.pay_one(owed).await {
                tracing::debug!(%error, "a call of a move still waits");
            }
        }
    }

    async fn pay_one(self: &Arc<Self>, owed: Owed) -> anyhow::Result<()> {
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
        self.carry(&o, side, owed.call.clone()).await?;
        if let Some(id) = owed_key(&owed.call) {
            self.engine.store.delete_record(OWED, &id)?;
            self.emit(json!({ "kind": "attention", "linked": true }));
        }
        Ok(())
    }

    /// The person read that another computer may run it too. The call that stops it there
    /// stays owed.
    fn dismiss(&self, agent_key: &str) -> anyhow::Result<()> {
        for mut owed in self.moves::<Owed>(OWED) {
            let mine = owed.may_run && key(&owed.project, &owed.agent) == agent_key;
            if let Some(id) = owed_key(&owed.call).filter(|_| mine) {
                owed.may_run = false;
                let row = serde_json::to_value(&owed)?;
                self.engine
                    .store
                    .put_record(OWED, &id, &owed.project, &row)?;
            }
        }
        Ok(())
    }

    /// Go on with every move and owed call. Whether any still waits.
    pub(super) async fn resume_moves(self: &Arc<Self>) -> bool {
        let moves: Vec<Move> = self.moves(MOVE);
        let owed: Vec<Owed> = self.moves(OWED);
        let agents: std::collections::BTreeSet<String> = moves
            .iter()
            .map(|m| key(&m.project, &m.agent))
            .chain(owed.iter().map(|o| key(&o.project, &o.agent)))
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
        !self.moves::<Move>(MOVE).is_empty() || !self.moves::<Owed>(OWED).is_empty()
    }

    /// What arrived here and still sleeps.
    fn asleep(&self) -> Vec<(Away, AgentSpec, u64)> {
        let arrivals = self.moves::<Arrival>("agent_arrival").into_iter();
        let asleep = arrivals.filter_map(|a| match a {
            Arrival::Asleep {
                bundle,
                away,
                since_ms,
            } => Some((away, bundle.spec, since_ms)),
            _ => None,
        });
        asleep.collect()
    }

    /// What the agents listing says of moves: a row that waits carries `move` with its one
    /// action, and `also_on` a computer that may run it too. What arrived asleep is listed as
    /// waiting for the computer it came from.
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
        // As the person named it, when this computer has a link to it.
        let named = |a: &Away| {
            let name = self.links.name_of(&a.runtime);
            name.unwrap_or_else(|| a.to.clone())
        };
        for row in list.iter_mut() {
            if let Some(m) = moves.iter().find(|m| is(row, &m.project, &m.agent)) {
                row["move"] = json!({
                    "on": m.at.place,
                    "action": if m.step == Step::Taking { "cancel" } else { "use_here" },
                    "since_ms": m.since_ms,
                    "why": m.refused,
                });
            } else if let Some(a) = away
                .iter()
                .find(|a| row["place"].is_null() && is(row, &a.project, &a.agent))
            {
                row["move"] = json!({
                    "on": named(a),
                    "action": if a.stay == Stay::Held { "cancel" } else { "use_here" },
                    "since_ms": 0,
                });
            }
            // Not of a computer the person removed.
            if let Some(at) = owed
                .iter()
                .filter(|o| o.may_run && is(row, &o.project, &o.agent))
                .filter_map(|o| o.at.as_ref())
                .find(|at| {
                    self.links.state(&at.place).is_some()
                        || self.links.name_of(&at.runtime).is_some()
                })
            {
                row["also_on"] = json!(at.place);
            }
        }
        for (a, spec, since_ms) in self.asleep() {
            if moves
                .iter()
                .any(|m| m.project == a.project && m.agent == a.agent)
            {
                continue;
            }
            let here = |row: &Value| row["place"].is_null() && is(row, &a.project, &a.agent);
            if !list.iter().any(here) {
                let project = self.top_project(&a.project).map(|p| p.name).ok();
                list.push(
                    json!({ "project": a.project, "project_name": project, "name": a.agent,
                    "title": spec.title, "look": spec.look, "state": AgentState::Idle,
                    "updated_ms": since_ms, "asleep": true }),
                );
            }
            for row in list.iter_mut().filter(|row| here(row)) {
                row["move"] =
                    json!({ "on": named(&a), "action": "use_here", "since_ms": since_ms });
            }
        }
    }
}

// ---- "Keep agents on: <computer>" ----

/// The one stored choice, and the agents already sent there.
const HOME: &str = "home_computer";
const HOMED: &str = "home_done";

/// Why an agent stays on this computer whatever was chosen.
#[derive(Clone, Copy)]
enum Stays {
    Screen,
    OwnFolder,
}

impl Stays {
    fn words(self) -> &'static str {
        match self {
            Self::Screen => "Uses this computer's screen",
            Self::OwnFolder => "Has its own folder",
        }
    }
}

/// A new agent is left alone this long: whoever made it is still giving it its schedule.
const SETTLE_MS: u64 = 3_000;

#[derive(serde::Serialize, serde::Deserialize)]
struct Home {
    place: String,
    since_ms: u64,
}

/// The record that says an agent was sent: a later one of the same name is another agent.
fn homed_key(project: &str, agent: &str, created_ms: u64) -> String {
    format!("{project}:{agent}:{created_ms}")
}

fn clock_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as u64)
}

/// Sends the agents made here to the chosen computer, when it answers and they are idle.
pub(super) async fn keep_home(
    host: std::sync::Weak<Host>,
    mut rx: tokio::sync::broadcast::Receiver<()>,
    waits: std::sync::Arc<tokio::sync::Notify>,
) {
    use tokio::sync::broadcast::error::RecvError;
    let mut pause = RETRY.0;
    loop {
        let Some(live) = host.upgrade() else { return };
        let again = live.send_home().await;
        drop(live);
        tokio::select! {
            changed = rx.recv() => match changed {
                Ok(()) | Err(RecvError::Lagged(_)) => pause = RETRY.0,
                Err(RecvError::Closed) => return,
            },
            () = waits.notified() => pause = RETRY.0,
            () = tokio::time::sleep(pause), if again => pause = (pause * 2).min(RETRY.1),
        }
    }
}

impl Host {
    pub(super) fn home_computer(&self) -> Option<String> {
        self.moves::<Home>(HOME).pop().map(|h| h.place)
    }

    /// The person chose where agents are kept; no `place` is this computer. It holds for
    /// what is made from now on, and with `all` for the agents made before too.
    pub(super) fn set_home_computer(
        &self,
        place: Option<&str>,
        all: bool,
    ) -> anyhow::Result<Value> {
        let place = place.filter(|p| !p.is_empty());
        match place {
            None => {
                self.engine.store.delete_record(HOME, HOME)?;
                self.home_refused.lock().unwrap().clear();
            }
            Some(place) if !all && self.home_computer().as_deref() == Some(place) => {}
            Some(place) => {
                anyhow::ensure!(
                    self.links.state(place).is_some(),
                    "no computer called {place}"
                );
                let home = Home {
                    place: place.into(),
                    since_ms: if all { 0 } else { clock_ms() },
                };
                let row = serde_json::to_value(&home)?;
                self.engine.store.put_record(HOME, HOME, "", &row)?;
                self.home_refused.lock().unwrap().clear();
            }
        }
        self.home_waits.notify_one();
        Ok(json!({ "home": place, "here": self.home_here(), "stays": self.home_stays() }))
    }

    /// Whether the choice may send this agent, whenever it was made.
    fn may_go(&self, found: &super::agent_conversations::ClientAgent) -> bool {
        self.still_here(found) && self.why_stays(found).is_none()
    }

    /// Whether the choice still has something to say about this agent: not one that ended,
    /// is away, or was sent once (an agent the person brings back stays).
    fn still_here(&self, found: &super::agent_conversations::ClientAgent) -> bool {
        let (id, agent) = (found.project.id.as_str(), &found.agent);
        let once = homed_key(id, &agent.name, agent.created_ms);
        agent.state != AgentState::Terminated
            && self.placed_get(id, &agent.name).is_none()
            && matches!(self.engine.store.get_record(HOMED, &once), Ok(None))
    }

    /// What ties an agent to this computer.
    fn why_stays(&self, found: &super::agent_conversations::ClientAgent) -> Option<Stays> {
        let agent = &found.agent;
        // This computer's screen and signed-in browser do not move.
        let tied = agent
            .spec
            .tools
            .iter()
            .any(|t| t.starts_with("computer") || t.starts_with("browser"));
        // Its own folder does not travel (ADR 0114): it would arrive without its files.
        let own_folder = !matches!(
            self.engine.store.get_project(&ProjectId(agent.scope.clone())),
            Ok(Some(scope)) if scope.workspace.is_none()
        );
        if tied {
            Some(Stays::Screen)
        } else if own_folder {
            Some(Stays::OwnFolder)
        } else {
            None
        }
    }

    /// The agents the choice does not send, and why. One that only waits to be idle is not
    /// among them.
    pub(super) fn home_stays(&self) -> Vec<Value> {
        if self.home_computer().is_none() {
            return Vec::new();
        }
        let refused = self.home_refused.lock().unwrap().clone();
        let agents = self.client_agents().unwrap_or_default();
        let why = |found: &super::agent_conversations::ClientAgent| {
            let (id, agent) = (found.project.id.as_str(), &found.agent);
            let why = match self.why_stays(found) {
                Some(stays) => stays.words().to_string(),
                None => refused
                    .get(&homed_key(id, &agent.name, agent.created_ms))?
                    .clone(),
            };
            Some(json!({ "project": id, "agent": &agent.name,
                "title": &agent.spec.title, "why": why }))
        };
        agents
            .iter()
            .filter(|found| self.still_here(found))
            .filter_map(why)
            .collect()
    }

    /// How many agents made before the choice could still go.
    pub(super) fn home_here(&self) -> usize {
        let Some(home) = self.moves::<Home>(HOME).pop() else {
            return 0;
        };
        let agents = self.client_agents().unwrap_or_default();
        agents
            .iter()
            .filter(|a| a.agent.created_ms <= home.since_ms && self.may_go(a))
            .count()
    }

    /// One round. `true` while an agent is not settled or works, so another round is due
    /// without a new signal. A refused one waits for a signal: each try reads the whole project.
    async fn send_home(self: &Arc<Self>) -> bool {
        let Some(home) = self.moves::<Home>(HOME).pop() else {
            return false;
        };
        // It does not answer: the agent works here, held by nothing, until the link changes.
        if self.links.state(&home.place) != Some(State::Ok) {
            return false;
        }
        // From the store: no orchestrator is opened to find that nothing is to go.
        let Ok(agents) = self.client_agents() else {
            return true;
        };
        let mut again = false;
        for found in agents {
            if found.agent.created_ms <= home.since_ms || !self.may_go(&found) {
                continue;
            }
            let (id, agent) = (found.project.id.as_str(), &found.agent);
            let once = homed_key(id, &agent.name, agent.created_ms);
            if agent.created_ms + SETTLE_MS > clock_ms() || !agent.running.is_empty() {
                again = true;
                continue;
            }
            let ask = json!({ "project": id, "agent": &agent.name, "place": &home.place });
            let said = self.agent_move(&ask).await;
            // Begun, even if it waits: the move goes on by itself from here.
            let begun = said.is_ok() || matches!(self.move_of(id, &agent.name), Ok(Some(_)));
            if begun {
                let row = json!({ "at": clock_ms() });
                if let Err(error) = self.engine.store.put_record(HOMED, &once, id, &row) {
                    tracing::warn!(%error, "could not note a move home");
                }
            }
            let mut refused = self.home_refused.lock().unwrap();
            refused.remove(&once);
            if let Err(error) = said {
                tracing::debug!(%error, agent = %agent.name, "not moved yet");
                // Kept to say why it is still here, unless the choice changed meanwhile.
                if !begun && self.home_computer().as_deref() == Some(home.place.as_str()) {
                    refused.insert(once, error.to_string());
                }
            }
        }
        again
    }
}
