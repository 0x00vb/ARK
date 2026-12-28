//! The person's agents as one list, for the agent they ask on their own turn (ADR 0175): this
//! computer's agents in every project, and those placed on other computers as this one last
//! knew them. Read from the store and the links' memory, so a call costs no round trip.

use super::agent_conversations::{general, ClientAgent};
use super::placed::placed_read;
use super::*;
use ark_interact::ark_orchestrate::agent_change::AgentChange;
use ark_interact::ark_orchestrate::persons_agents::{
    AgentsError, Applied, Ask, Asker, Change, ChatMode, Fixed, PersonAgent, PersonsAgents,
    Resolved, Want, AGENTS_LISTED,
};
use ark_interact::ark_orchestrate::{group, AgentRecord, AgentState};
use ark_interact::labels::{acts_word, mode_word};
use ark_interact::links::State;
use ark_sdk::prelude::ark_core::{ApprovalItem, ItemChange};
use ark_sdk::prelude::ark_runtime::session::{Session, SessionRecord};
use std::collections::HashMap;

/// Chats of one agent the list names: the most recent ones.
const CHATS: usize = 10;

pub(crate) struct Persons {
    host: std::sync::Weak<Host>,
}

#[async_trait::async_trait]
impl PersonsAgents for Persons {
    async fn list(&self) -> Result<Vec<PersonAgent>, AgentsError> {
        let Some(host) = self.host.upgrade() else {
            tracing::warn!("the list of the person's agents was asked while the app closes");
            return Err(AgentsError::Unavailable);
        };
        host.persons_agents().map_err(|error| {
            tracing::warn!(%error, "could not read the person's agents");
            AgentsError::Unavailable
        })
    }

    async fn resolve_permissions(&self, by: &Asker, asks: &[Ask]) -> Result<Resolved, AgentsError> {
        self.host()?.resolve_permissions(by, asks)
    }

    async fn apply_permissions(
        &self,
        by: &Asker,
        changes: Vec<Change>,
    ) -> Result<Applied, AgentsError> {
        self.host()?.apply_permissions(by, changes).await
    }

    fn title_of(&self, project: &str, agent: &str) -> String {
        match self.host.upgrade() {
            Some(host) => host.title_of(project, agent),
            None => agent.to_string(),
        }
    }
}

impl Persons {
    fn host(&self) -> Result<Arc<Host>, AgentsError> {
        self.host.upgrade().ok_or_else(|| {
            tracing::warn!("the person's agents were asked while the app closes");
            AgentsError::Unavailable
        })
    }
}

impl Host {
    /// Every orchestrator of this runtime, also ones opened later, gives its agents the list of
    /// the person's agents.
    pub(crate) fn share_persons_agents(self: &Arc<Self>) {
        let persons = Persons {
            host: Arc::downgrade(self),
        };
        self.orchs.set_persons_agents(Arc::new(persons));
    }

    /// Every live agent here and every one placed elsewhere, most recently changed first.
    fn persons_agents(&self) -> anyhow::Result<Vec<PersonAgent>> {
        let groups: HashMap<String, String> = self
            .engine
            .store
            .list_records(group::RECORD, Some(group::SCOPE))?
            .into_iter()
            .filter_map(|v| match serde_json::from_value::<group::Group>(v) {
                Ok(group) => Some(group),
                Err(error) => {
                    tracing::warn!(%error, "skipped a group record that does not read");
                    None
                }
            })
            .map(|g| (g.id, g.name))
            .collect();
        let group_names = |agent: &AgentRecord| -> Vec<String> {
            agent
                .spec
                .groups
                .iter()
                .filter_map(|id| groups.get(id).cloned())
                .collect()
        };
        // The local agents' records stay with their rows until the first ones are given chats.
        let mut rows: Vec<(u64, PersonAgent, Option<AgentRecord>)> = Vec::new();
        for entry in self.client_agents()? {
            let agent = &entry.agent;
            if agent.state == AgentState::Terminated || !agent.is_colleague() {
                continue;
            }
            let own_folder = self
                .engine
                .store
                .get_project(&ProjectId(agent.scope.clone()))?
                .and_then(|p| p.workspace);
            rows.push((
                agent.updated_ms,
                PersonAgent {
                    name: agent.spec.shown().to_string(),
                    id: (agent.spec.shown() != agent.name).then(|| agent.name.clone()),
                    project: entry.project.name.clone(),
                    folder: own_folder.or_else(|| entry.project.workspace.clone()),
                    model: agent.spec.model.clone(),
                    chats: Vec::new(),
                    acts_alone: agent.spec.allow_mutate,
                    groups: group_names(agent),
                    computer: Host::here_name().to_string(),
                    away: false,
                },
                Some(agent.clone()),
            ));
        }
        for placed in self.placed_all() {
            let agent = &placed.record;
            if agent.state == AgentState::Terminated || !agent.is_colleague() {
                continue;
            }
            let Some(project) = self
                .engine
                .store
                .get_project(&ProjectId(placed.project.clone()))?
            else {
                continue;
            };
            rows.push((
                agent.updated_ms,
                PersonAgent {
                    name: agent.spec.shown().to_string(),
                    id: (agent.spec.shown() != agent.name).then(|| agent.name.clone()),
                    project: project.name,
                    folder: placed.folder.clone(),
                    model: agent.spec.model.clone(),
                    chats: self
                        .remembered_chats(&placed)
                        .into_iter()
                        .map(|chat| ChatMode { chat, mode: None })
                        .collect(),
                    acts_alone: agent.spec.allow_mutate,
                    groups: group_names(agent),
                    away: self.links.state(&placed.place) != Some(State::Ok),
                    computer: placed.place,
                },
                None,
            ));
        }
        rows.sort_by_key(|(updated, _, _)| std::cmp::Reverse(*updated));
        for (_, listed, local) in rows.iter_mut().take(AGENTS_LISTED) {
            if let Some(agent) = local {
                listed.chats = self.chat_modes(agent)?;
            }
        }
        Ok(rows.into_iter().map(|(_, agent, _)| agent).collect())
    }

    /// The agent's chats here, the most recent ones.
    fn chats_of(&self, agent: &AgentRecord) -> anyhow::Result<Vec<SessionRecord>> {
        let default = agent.session.as_deref();
        let mut chats: Vec<_> = Session::list(&self.engine, Some(&ProjectId(agent.scope.clone())))?
            .into_iter()
            .filter(|s| general(s) && (s.turn_count > 0 || default == Some(s.id.as_str())))
            .collect();
        chats.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        chats.truncate(CHATS);
        Ok(chats)
    }

    /// The agent's chats here, the most recent ones, with the mode each runs in.
    fn chat_modes(&self, agent: &AgentRecord) -> anyhow::Result<Vec<ChatMode>> {
        Ok(self
            .chats_of(agent)?
            .into_iter()
            .map(|s| ChatMode {
                mode: Some(s.mode()),
                chat: chat_title(&s),
            })
            .collect())
    }
}

/// How a chat is named to the person and to the model.
fn chat_title(chat: &SessionRecord) -> String {
    if chat.title.is_empty() {
        "New chat".to_string()
    } else {
        chat.title.clone()
    }
}

fn unavailable(error: impl std::fmt::Display) -> AgentsError {
    tracing::warn!(%error, "could not change the person's agents");
    AgentsError::Unavailable
}

impl Host {
    /// Read the asked changes against the agents now (ADR 0175): the changes that can apply,
    /// each with the value it has now, and the rows the person is asked about.
    fn resolve_permissions(&self, by: &Asker, asks: &[Ask]) -> Result<Resolved, AgentsError> {
        let local = self.client_agents().map_err(unavailable)?;
        let placed = self.placed_all();
        let mut changes = Vec::new();
        let mut items: Vec<ApprovalItem> = Vec::new();
        let mut elsewhere: Option<String> = None;
        let mut rows_of: HashMap<(String, String), usize> = HashMap::new();
        for ask in asks {
            // The live agents of the asked project, here and on other computers, that go by the
            // asked name or title. Two agents is SameName: neither is guessed.
            let live: Vec<&ClientAgent> = local
                .iter()
                .filter(|e| {
                    e.project.name == ask.project
                        && e.agent.state != AgentState::Terminated
                        && e.agent.is_colleague()
                })
                .collect();
            let mut live_far = Vec::new();
            for p in &placed {
                if p.record.state != AgentState::Terminated
                    && p.record.is_colleague()
                    && self
                        .engine
                        .store
                        .get_project(&ProjectId(p.project.clone()))
                        .map_err(unavailable)?
                        .is_some_and(|project| project.name == ask.project)
                {
                    live_far.push(p);
                }
            }
            let named = |name: &str, title: &str| name == ask.agent || title == ask.agent;
            let here: Vec<&ClientAgent> = live
                .into_iter()
                .filter(|e| named(&e.agent.name, e.agent.spec.shown()))
                .collect();
            let far: Vec<_> = live_far
                .into_iter()
                .filter(|p| named(&p.record.name, p.record.spec.shown()))
                .collect();
            let entry = match (here.as_slice(), far.as_slice()) {
                ([entry], []) => {
                    if entry.project.id.as_str() == by.project && entry.agent.name == by.agent {
                        return Err(AgentsError::Itself);
                    }
                    *entry
                }
                ([], [placed]) => {
                    let place = placed.place.clone();
                    elsewhere.get_or_insert_with(|| place.clone());
                    let row = ApprovalItem {
                        agent: placed.record.name.clone(),
                        title: placed.record.spec.shown().to_string(),
                        look: placed.record.spec.look.clone(),
                        place: Some(place.clone()),
                        chats: Vec::new(),
                        more: 0,
                        note: Some(format!("Ask from a chat on {place}")),
                    };
                    items.push(row);
                    continue;
                }
                ([], []) => return Err(AgentsError::NoSuchAgent),
                _ => return Err(AgentsError::SameName),
            };
            let (change, line) = self.read_change(entry, &ask.want)?;
            let Some(change) = change else { continue };
            // One row per agent, though two may share a title.
            let key = (
                entry.project.id.as_str().to_string(),
                entry.agent.name.clone(),
            );
            let at = *rows_of.entry(key).or_insert_with(|| {
                items.push(ApprovalItem {
                    agent: entry.agent.name.clone(),
                    title: entry.agent.spec.shown().to_string(),
                    look: entry.agent.spec.look.clone(),
                    place: None,
                    chats: Vec::new(),
                    more: 0,
                    note: None,
                });
                items.len() - 1
            });
            let row = &mut items[at];
            row.chats.push(line);
            changes.push(change);
        }
        if changes.is_empty() {
            return Err(match elsewhere {
                Some(place) => AgentsError::Refused { place },
                None => AgentsError::Unchanged,
            });
        }
        Ok(Resolved { changes, items })
    }

    /// One asked change of a local agent, with the value it has now. `None` when it already
    /// has the value asked for.
    fn read_change(
        &self,
        entry: &ClientAgent,
        want: &Want,
    ) -> Result<(Option<Change>, ItemChange), AgentsError> {
        let agent = &entry.agent;
        let (fixed, line) = match want {
            Want::ChatMode { chat, to } => {
                let mut named: Vec<SessionRecord> = self
                    .chats_of(agent)
                    .map_err(unavailable)?
                    .into_iter()
                    .filter(|s| chat_title(s) == *chat)
                    .collect();
                let (Some(found), true) = (named.pop(), named.is_empty()) else {
                    return Err(AgentsError::NoSuchAgent);
                };
                let from = found.mode();
                (
                    (from != *to).then(|| Fixed::ChatMode {
                        chat: chat.clone(),
                        chat_id: found.id.as_str().to_string(),
                        from,
                        to: *to,
                    }),
                    ItemChange {
                        title: chat.clone(),
                        before: mode_word(from).to_string(),
                        after: mode_word(*to).to_string(),
                    },
                )
            }
            Want::ActsAlone { to } => {
                let from = agent.spec.allow_mutate;
                let to = to.alone();
                (
                    (from != to).then_some(Fixed::ActsAlone { from, to }),
                    ItemChange {
                        title: String::new(),
                        before: acts_word(from).to_string(),
                        after: acts_word(to).to_string(),
                    },
                )
            }
        };
        let change = fixed.map(|what| Change {
            agent: agent.name.clone(),
            project: entry.project.id.as_str().to_string(),
            what,
        });
        Ok((change, line))
    }

    /// Apply each change that is still as the person was shown it, and keep one record of
    /// what changed for Undo. A row for the asking agent refuses the whole call before the
    /// first write. One failing later leaves the others as they are. A record that cannot be
    /// kept leaves the changes made and gives no Undo.
    async fn apply_permissions(
        self: &Arc<Self>,
        by: &Asker,
        changes: Vec<Change>,
    ) -> Result<Applied, AgentsError> {
        if changes
            .iter()
            .any(|c| c.project == by.project && c.agent == by.agent)
        {
            return Err(AgentsError::Itself);
        }
        // The record is kept before the first write, so a change is never made that cannot be
        // put back.
        let mut kept = AgentChange::new(by.clone(), changes.clone());
        kept.keep(&self.engine.store).map_err(|error| {
            tracing::warn!(%error, "could not keep the record of a change; nothing was changed");
            AgentsError::Unavailable
        })?;
        let mut changed = Vec::new();
        let mut left = Vec::new();
        for change in changes {
            match self.set_change(&change).await {
                Ok(()) => changed.push(change),
                Err(error) => left.push(error),
            }
        }
        let record = if changed.is_empty() {
            if let Err(error) = kept.forget(&self.engine.store) {
                tracing::warn!(%error, "could not delete the record of a change that changed nothing");
            }
            None
        } else if changed.len() == kept.changes.len() {
            Some(kept.id)
        } else {
            // Undo must not touch a value this call left: cut the record to what it changed, or
            // give no Undo when that cannot be written.
            kept.changes = changed.clone();
            match kept.keep(&self.engine.store) {
                Ok(()) => Some(kept.id),
                Err(error) => {
                    tracing::warn!(%error, "could not cut the record of a change; it has no Undo");
                    if let Err(error) = kept.forget(&self.engine.store) {
                        tracing::warn!(%error, "could not delete the record of a change");
                    }
                    None
                }
            }
        };
        Ok(Applied {
            record,
            changed,
            left,
        })
    }

    /// Set one value, only while it is still `from`.
    async fn set_change(self: &Arc<Self>, change: &Change) -> Result<(), AgentsError> {
        match &change.what {
            Fixed::ChatMode {
                chat_id, from, to, ..
            } => {
                let Some(value) = self
                    .engine
                    .store
                    .get_session(chat_id)
                    .map_err(unavailable)?
                else {
                    return Err(self.gone(change));
                };
                let record: SessionRecord = serde_json::from_value(value).map_err(unavailable)?;
                if record.mode() != *from {
                    return Err(AgentsError::ChangedSince {
                        agent: self.title_of(&change.project, &change.agent),
                    });
                }
                let conv = self
                    .chat_conv(chat_id, "", false)
                    .await
                    .map_err(unavailable)?;
                let mut ix = conv.ix.lock().await;
                ix.set_execution_mode(record.execution_mode_revision, *to)
                    .map_err(unavailable)?;
                conv.note(&ix);
                Ok(())
            }
            Fixed::ActsAlone { from, to } => {
                let orchestrator = self
                    .siblings
                    .project_orchestrator(&ProjectId(change.project.clone()))
                    .map_err(unavailable)?;
                let Some(agent) = orchestrator
                    .agent(&change.agent)
                    .filter(|a| a.state != AgentState::Terminated)
                else {
                    return Err(self.gone(change));
                };
                if agent.spec.allow_mutate != *from {
                    return Err(AgentsError::ChangedSince {
                        agent: agent.spec.shown().to_string(),
                    });
                }
                let mut spec = agent.spec;
                spec.allow_mutate = *to;
                self.control_on(&orchestrator, Control::Spawn(Box::new(spec)))
                    .await
                    .map_err(unavailable)?;
                Ok(())
            }
        }
    }

    /// The title the person gave an agent of a top project, else its name. An agent no longer
    /// here keeps the name.
    fn title_of(&self, project: &str, agent: &str) -> String {
        self.siblings
            .project_orchestrator(&ProjectId(project.to_string()))
            .ok()
            .and_then(|o| o.agent(agent))
            .map(|a| a.spec.shown().to_string())
            .unwrap_or_else(|| agent.to_string())
    }

    /// Why an agent is not here to change: it was deleted, or it moved to another computer.
    fn gone(&self, change: &Change) -> AgentsError {
        match placed_read(&self.engine.store, &change.project, &change.agent) {
            Some(placed) => AgentsError::MovedTo {
                agent: placed.record.spec.shown().to_string(),
                place: placed.place,
            },
            None => AgentsError::Ended {
                agent: self.title_of(&change.project, &change.agent),
            },
        }
    }

    /// The window's Undo (and Redo) of one kept call: each value goes back to what it was before
    /// the call, only while it is still what the call set. The others are left and named.
    pub(super) async fn agent_change_undo(
        self: &Arc<Self>,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let id = params["change"].as_str().unwrap_or_default();
        let kept = AgentChange::read(&self.engine.store, id, ark_os::time::now_ms())?
            .ok_or_else(|| anyhow::anyhow!("that change is no longer kept"))?;
        let redo = params["redo"].as_bool() == Some(true);
        let mut done = Vec::new();
        let mut left = Vec::new();
        for change in &kept.changes {
            let step = if redo {
                change.clone()
            } else {
                change.reversed()
            };
            match self.set_change(&step).await {
                Ok(()) => done.push(self.title_of(&change.project, &change.agent)),
                Err(error) => left.push(error.left_json()),
            }
        }
        done.dedup();
        Ok(json!({ "agents": done, "left": left }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::ark_orchestrate::persons_agents::Acts;
    use ark_interact::ark_orchestrate::Orchestrator;
    use ark_interact::App;
    use ark_sdk::prelude::ark_core::ExecutionMode;
    use ark_sdk::prelude::ark_model::MockProvider;
    use ark_sdk::prelude::Ark;

    async fn host(dir: &std::path::Path) -> Arc<Host> {
        let provider: Arc<dyn ark_sdk::prelude::ark_model::Provider> =
            Arc::new(MockProvider::new("m", vec![]));
        let ark = Ark::builder()
            .store_root(dir)
            .provider(provider)
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let app = App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
            Ok(Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?)
        });
        crate::ArkUi::new(app).open().await.unwrap().0
    }

    async fn project_call(host: &Arc<Host>, method: &str, input: Value) -> Value {
        let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
        host.call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": method, "input": input },
            }),
        )
        .await
        .unwrap()
    }

    /// A call that names the asking agent changes nothing, not even the rows before it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_with_a_row_for_the_asking_agent_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path()).await;
        project_call(&host, "spawn_agent", json!({"spec":{"name":"bot"}})).await;
        let started =
            project_call(&host, "agent_conversation_start", json!({ "agent": "bot" })).await;
        let chat = started["conversation"].as_str().unwrap().to_string();
        host.call(
            "chat_execution_mode",
            json!({ "session": chat, "mode": "manual", "revision": 0 }),
        )
        .await
        .unwrap();
        let by = Asker {
            project: "p".into(),
            agent: "alfred".into(),
            chat: None,
        };
        let valid = Change {
            agent: "bot".into(),
            project: "p2".into(),
            what: Fixed::ChatMode {
                chat: "General".into(),
                chat_id: chat.clone(),
                from: ExecutionMode::Manual,
                to: ExecutionMode::Auto,
            },
        };
        let itself = Change {
            agent: "alfred".into(),
            project: "p".into(),
            what: Fixed::ActsAlone {
                from: false,
                to: true,
            },
        };
        let result = host.apply_permissions(&by, vec![valid, itself]).await;
        assert_eq!(result.err(), Some(AgentsError::Itself));
        let stored: SessionRecord =
            serde_json::from_value(host.engine.store.get_session(&chat).unwrap().unwrap()).unwrap();
        assert_eq!(stored.mode(), ExecutionMode::Manual);
        assert!(host
            .engine
            .store
            .list_records(ark_interact::ark_orchestrate::agent_change::RECORD, None)
            .unwrap()
            .is_empty());
    }

    /// An agent goes by its name or its title; a word two agents go by is never guessed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_word_two_agents_go_by_is_refused_and_each_is_named_by_what_the_list_gives() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path()).await;
        for (name, title) in [
            ("bot-a", "Bot"),
            ("bot-b", "Bot"),
            ("helper", "Desk"),
            ("desk-2", "helper"),
        ] {
            project_call(
                &host,
                "spawn_agent",
                json!({"spec":{"name": name, "title": title}}),
            )
            .await;
        }
        let by = Asker {
            project: "p".into(),
            agent: "alfred".into(),
            chat: None,
        };
        let project = host
            .client_agents()
            .unwrap()
            .into_iter()
            .find(|e| e.agent.name == "bot-a")
            .unwrap()
            .project
            .name;
        let ask = |agent: &str| Ask {
            agent: agent.into(),
            project: project.clone(),
            want: Want::ActsAlone { to: Acts::Alone },
        };
        assert_eq!(
            host.resolve_permissions(&by, &[ask("Bot")]).err(),
            Some(AgentsError::SameName)
        );
        // The two are told apart by what agents.list gives them, never by guessing.
        let listed = host.persons_agents().unwrap();
        let ids: Vec<String> = listed
            .iter()
            .filter(|a| a.name == "Bot")
            .map(|a| a.id.clone().unwrap())
            .collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        let one = host.resolve_permissions(&by, &[ask(&ids[0])]).unwrap();
        assert_eq!(
            one.items
                .iter()
                .map(|i| i.agent.as_str())
                .collect::<Vec<_>>(),
            [ids[0].as_str()]
        );
        let one = host.resolve_permissions(&by, &[ask("bot-a")]).unwrap();
        assert_eq!(
            one.items
                .iter()
                .map(|i| i.agent.as_str())
                .collect::<Vec<_>>(),
            ["bot-a"]
        );
        // "helper" is one agent's name and the other's title: refused, not guessed.
        assert_eq!(
            host.resolve_permissions(&by, &[ask("helper")]).err(),
            Some(AgentsError::SameName)
        );
        for (asked, agent) in [("desk-2", "desk-2"), ("Desk", "helper")] {
            let one = host.resolve_permissions(&by, &[ask(asked)]).unwrap();
            assert_eq!(
                one.items
                    .iter()
                    .map(|i| i.agent.as_str())
                    .collect::<Vec<_>>(),
                [agent]
            );
        }
        assert_eq!(
            host.resolve_permissions(&by, &[ask("nobody")]).err(),
            Some(AgentsError::NoSuchAgent)
        );
    }
}
