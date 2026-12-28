//! This runtime's agents reach the person's agents on other computers (ADR 0140): on a
//! computer linked over SSH or by address, straight through the link; on a team, through the
//! runtime this computer joined ([`crate::dial::HubOthers`]).

use super::*;
use crate::resource::{ResourceKind, ResourceOperationKind};
use ark_interact::ark_orchestrate::others::{Handoff, OtherAgent, OtherAgents};
use ark_interact::ark_orchestrate::{AgentState, TaskState};

/// Work an agent here handed to an agent on a linked computer: `<project>:<stand-in task>`.
const LINK_HANDOFF: &str = "link_handoff";
/// How often a hand-off's work there is read.
const WATCH: std::time::Duration = std::time::Duration::from_secs(3);
/// Reads in a row a computer that answers may refuse before the hand-off ends (a minute).
const REFUSALS: u32 = 20;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct LinkHanded {
    project: String,
    stand_in: String,
    to_place: String,
    to_session: String,
    to_agent: String,
    request: String,
    objective: String,
    context: String,
    /// The sending turn's mode, sent with the work. An older record has none: Manual.
    #[serde(default)]
    mode: ExecutionMode,
    /// Empty until the computer took the work.
    remote_task: String,
    done: bool,
}

/// What work a stand-in stands for gave when it ended, as the answer to end the stand-in with:
/// `None` while the work goes on. One home for the hand-off to a linked computer and to another
/// project of this one.
pub(super) fn handoff_answer(
    state: TaskState,
    result: Option<&str>,
    error: Option<&str>,
) -> Option<Result<String, String>> {
    match state {
        TaskState::Done => Some(Ok(result.unwrap_or("").to_string())),
        TaskState::Failed => Some(Err(error.unwrap_or("it failed").to_string())),
        TaskState::Cancelled => Some(Err("it was stopped before it finished".to_string())),
        _ => None,
    }
}

impl Host {
    /// Whether `task` is a turn handed on from another computer. A turn open across the update
    /// was marked when its project opened (`TaskSpec::handed`).
    fn handed(&self, project: &str, task: &str) -> bool {
        self.siblings
            .project_orchestrator(&ProjectId(project.to_string()))
            .ok()
            .and_then(|o| o.task(task))
            .is_some_and(|t| t.handed.is_some())
    }
}

/// The person's agents on their other computers, as one list for this runtime's orchestrators.
pub(crate) struct Others {
    host: std::sync::Weak<Host>,
    hub: std::sync::RwLock<Option<Arc<crate::dial::HubOthers>>>,
}

impl Others {
    pub(crate) fn set_hub(&self, hub: crate::dial::HubOthers) {
        *self.hub.write().unwrap() = Some(Arc::new(hub));
    }

    fn hub(&self) -> Option<Arc<crate::dial::HubOthers>> {
        self.hub.read().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl OtherAgents for Others {
    async fn listed(&self, project: &str, from: &str, task: &str) -> Vec<OtherAgent> {
        let Some(host) = self.host.upgrade() else {
            return Vec::new();
        };
        if host.handed(project, task) {
            return Vec::new();
        }
        let mut all = host.linked_agents();
        if let Some(hub) = self.hub() {
            for a in hub.listed(project, from, task).await {
                if !all.iter().any(|b| b.name == a.name && b.place == a.place) {
                    all.push(a);
                }
            }
        }
        all
    }

    async fn start(&self, h: Handoff) -> Result<(), String> {
        let host = self.host.upgrade().ok_or("this app is closing")?;
        if host.handed(&h.project, &h.task) {
            return Err("work handed on from another computer reaches no further".into());
        }
        if host
            .linked_agents()
            .iter()
            .any(|a| a.place == h.to.place && a.name == h.to.name)
        {
            return host.link_start(h).await;
        }
        match self.hub() {
            Some(hub) => hub.start(h).await,
            None => Err(format!(
                "there is no agent `{}` on {}",
                h.to.name, h.to.place
            )),
        }
    }

    async fn message(
        &self,
        _: &str,
        _: &str,
        _: &str,
        to: &OtherAgent,
        _: &str,
    ) -> Result<(), String> {
        Err(format!(
            "{} is on {}: to give it work, call agents.start",
            to.name, to.place
        ))
    }
}

impl Host {
    /// The one [`Others`] of this runtime, set on its orchestrators the first time.
    pub(crate) fn others(self: &Arc<Self>) -> Arc<Others> {
        self.others
            .get_or_init(|| {
                let others = Arc::new(Others {
                    host: Arc::downgrade(self),
                    hub: Default::default(),
                });
                self.orchs.set_others(others.clone());
                others
            })
            .clone()
    }

    /// End the stand-in `stand_in` of `project` with `answer`. `false` when that project could not
    /// be opened.
    pub(super) async fn end_stand_in(
        &self,
        project: &str,
        stand_in: &str,
        answer: Result<String, String>,
    ) -> bool {
        match self
            .siblings
            .project_orchestrator(&ProjectId(project.to_string()))
        {
            Ok(o) => {
                o.finish_elsewhere(stand_in, answer).await;
                true
            }
            Err(error) => {
                tracing::warn!(%error, stand_in, "could not open the project of a hand-off to end it");
                false
            }
        }
    }

    /// The agents of computers linked over SSH or by address: placed or made there, alive, with
    /// a chat held here. Not the team's (they go through the runtime this computer joined), nor
    /// those of computers that joined this runtime (they reach through it).
    fn linked_agents(&self) -> Vec<OtherAgent> {
        let team = self.team_place.lock().unwrap().clone();
        let joined = self
            .computers_handle()
            .map(|c| c.dial_names())
            .unwrap_or_default();
        self.placed_all()
            .into_iter()
            .filter(|p| p.record.state != AgentState::Terminated)
            .filter(|p| team.as_deref() != Some(p.place.as_str()) && !joined.contains(&p.place))
            .filter(|p| self.held_chat(&p.session).is_some())
            .map(|p| OtherAgent {
                name: p.record.name,
                title: p.record.spec.title,
                place: p.place,
            })
            .collect()
    }

    /// Start the work on the linked computer, once per stand-in, and follow it there. The
    /// record is kept before the work is sent, with a request id from the hand-off's own key,
    /// so a send cut short is sent again by the watch as the same request and runs there once.
    async fn link_start(self: &Arc<Self>, h: Handoff) -> Result<(), String> {
        let key = format!("{}:{}", h.project, h.stand_in);
        if let Ok(Some(_)) = self.engine.store.get_record(LINK_HANDOFF, &key) {
            return Ok(());
        }
        let target = self
            .placed_all()
            .into_iter()
            .find(|p| p.place == h.to.place && p.record.name == h.to.name)
            .ok_or_else(|| format!("there is no agent `{}` on {}", h.to.name, h.to.place))?;
        let request = self
            .siblings
            .project_orchestrator(&ProjectId(h.project.clone()))
            .ok()
            .and_then(|o| o.task(&h.stand_in))
            .and_then(|t| t.handoff_key)
            .unwrap_or_else(|| key.clone());
        let mut handed = LinkHanded {
            project: h.project,
            stand_in: h.stand_in,
            to_place: target.place,
            to_session: target.session,
            to_agent: target.record.name,
            request: format!("{:x}", sha2::Sha256::digest(request.as_bytes())),
            objective: format!("{} asks: {}", h.from, h.objective),
            context: h.context,
            mode: h.mode,
            remote_task: String::new(),
            done: false,
        };
        if self.held_chat(&handed.to_session).is_none() {
            return Err(format!("{} is not kept here", handed.to_place));
        }
        self.keep_link_handoff(&key, &handed)
            .map_err(|e| format!("{e:#}"))?;
        // A send that failed may still have reached the computer: the watch sends the same
        // request again until it is taken, or ends the hand-off after a minute of refusals.
        match self.link_send(&handed).await {
            Ok(remote) => {
                handed.remote_task = remote;
                if let Err(e) = self.keep_link_handoff(&key, &handed) {
                    tracing::warn!("hand-off {key}: {e:#}");
                }
            }
            Err(e) => tracing::info!("hand-off {key}: sent again later: {e}"),
        }
        self.watch_link_handoff(key, handed);
        Ok(())
    }

    /// Submit the work on its computer as a turn handed on, in the sending turn's mode, so it
    /// reaches no further and is not the person's own turn there (ADR 0140). The task's id
    /// there.
    async fn link_send(&self, h: &LinkHanded) -> Result<String, String> {
        let chat = self
            .held_chat(&h.to_session)
            .ok_or_else(|| format!("{} is not kept here", h.to_place))?;
        let mut task = json!({ "objective": h.objective });
        if !h.context.is_empty() {
            task["context"] = json!(h.context);
        }
        let v = self
            .mirror_resource(
                &chat,
                ResourceKind::Project,
                "",
                ResourceOperationKind::SubmitTask,
                json!({
                    "agent": h.to_agent, "request_id": h.request, "task": task, "handed": true,
                    "mode": h.mode,
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
        v["task"]
            .as_str()
            .or_else(|| v["task"]["id"].as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("{} did not start it", h.to_place))
    }

    fn keep_link_handoff(&self, key: &str, h: &LinkHanded) -> anyhow::Result<()> {
        self.engine
            .store
            .put_record(LINK_HANDOFF, key, &h.project, &serde_json::to_value(h)?)?;
        Ok(())
    }

    /// Read the work there every few seconds until it ends, then end the stand-in here with its
    /// answer. A computer that is away is waited for; one that answers but keeps refusing the
    /// read ends the hand-off with its error.
    fn watch_link_handoff(self: &Arc<Self>, key: String, mut handed: LinkHanded) {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut refused = 0;
            let answer = loop {
                tokio::time::sleep(WATCH).await;
                let Some(host) = me.upgrade() else { return };
                let o = match host
                    .siblings
                    .project_orchestrator(&ProjectId(handed.project.clone()))
                {
                    Ok(o) => o,
                    Err(e) => {
                        tracing::warn!("hand-off {key}: {e:#}");
                        host.link_handoff_done(&key, &handed);
                        return;
                    }
                };
                // Stopped here: nobody waits for the answer.
                if !o
                    .task(&handed.stand_in)
                    .is_some_and(|t| !t.state.is_final())
                {
                    host.link_handoff_done(&key, &handed);
                    return;
                }
                let Some(chat) = host.held_chat(&handed.to_session) else {
                    break Err(format!("{} was removed", handed.to_place));
                };
                if host.unreachable(&chat).is_some() {
                    continue;
                }
                // Cut short before the computer took it: the same request again.
                if handed.remote_task.is_empty() {
                    match host.link_send(&handed).await {
                        Ok(remote) => {
                            handed.remote_task = remote;
                            if let Err(e) = host.keep_link_handoff(&key, &handed) {
                                tracing::warn!("hand-off {key}: {e:#}");
                            }
                        }
                        Err(e) => {
                            refused += 1;
                            if refused >= REFUSALS {
                                break Err(e);
                            }
                        }
                    }
                    continue;
                }
                let read = host
                    .mirror_resource(
                        &chat,
                        ResourceKind::Project,
                        "",
                        ResourceOperationKind::Task,
                        json!({ "task": handed.remote_task }),
                    )
                    .await;
                let v = match read {
                    Ok(v) => {
                        refused = 0;
                        v
                    }
                    Err(e) => {
                        refused += 1;
                        if refused >= REFUSALS {
                            break Err(format!("{}: {e}", handed.to_place));
                        }
                        continue;
                    }
                };
                let t = &v["task"];
                if let Some(answer) = serde_json::from_value::<TaskState>(t["state"].clone())
                    .ok()
                    .and_then(|state| {
                        handoff_answer(state, t["result"].as_str(), t["error"].as_str())
                    })
                {
                    break answer;
                }
            };
            let Some(host) = me.upgrade() else { return };
            host.end_stand_in(&handed.project, &handed.stand_in, answer)
                .await;
            host.link_handoff_done(&key, &handed);
        });
    }

    fn link_handoff_done(&self, key: &str, handed: &LinkHanded) {
        let mut done = handed.clone();
        done.done = true;
        if let Err(e) = self.keep_link_handoff(key, &done) {
            tracing::warn!("hand-off {key}: {e:#}");
        }
    }

    /// Follow again the hand-offs to linked computers a stopped process left open.
    pub(crate) fn resume_link_handoffs(self: &Arc<Self>) {
        let open: Vec<LinkHanded> = self
            .engine
            .store
            .list_records(LINK_HANDOFF, None)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value::<LinkHanded>(v).ok())
            .filter(|h| !h.done)
            .collect();
        for h in open {
            self.watch_link_handoff(format!("{}:{}", h.project, h.stand_in), h);
        }
    }
}
