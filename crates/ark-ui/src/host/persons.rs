//! The person's agents as one list, for the agent they ask on their own turn (ADR 0175): this
//! computer's agents in every project, and those placed on other computers as this one last
//! knew them. Read from the store and the links' memory, so a call costs no round trip.

use super::agent_conversations::general;
use super::*;
use ark_interact::ark_orchestrate::persons_agents::{
    AgentsError, ChatMode, PersonAgent, PersonsAgents, AGENTS_LISTED,
};
use ark_interact::ark_orchestrate::{group, AgentRecord, AgentState};
use ark_interact::links::State;
use ark_sdk::prelude::ark_runtime::session::Session;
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
                    name: agent.name.clone(),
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
                    name: agent.name.clone(),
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

    /// The agent's chats here, the most recent ones, with the mode each runs in.
    fn chat_modes(&self, agent: &AgentRecord) -> anyhow::Result<Vec<ChatMode>> {
        let default = agent.session.as_deref();
        let mut chats: Vec<_> = Session::list(&self.engine, Some(&ProjectId(agent.scope.clone())))?
            .into_iter()
            .filter(|s| general(s) && (s.turn_count > 0 || default == Some(s.id.as_str())))
            .collect();
        chats.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        chats.truncate(CHATS);
        Ok(chats
            .into_iter()
            .map(|s| ChatMode {
                mode: Some(s.mode()),
                chat: if s.title.is_empty() {
                    "New chat".to_string()
                } else {
                    s.title
                },
            })
            .collect())
    }
}
