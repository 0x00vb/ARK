//! The person's agents as one list, for the agent they ask on their own turn (ADR 0175): this
//! computer's agents in every project, and those placed on other computers as this one last
//! knew them. Read from the store and the links' memory, so a call costs no round trip.

use super::agent_conversations::{general, ClientAgent};
use super::placed::{placed_read, Placed};
use super::reach::handoff_answer;
use super::*;
use ark_interact::ark_orchestrate::agent_change::AgentChange;
use ark_interact::ark_orchestrate::persons_agents::{
    AgentsError, Applied, Ask, Asker, Change, ChatMode, Fixed, Lowering, Made, Named, NewAgent,
    PersonAgent, PersonsAgents, Resolved, Started, Want, AGENTS_LISTED,
};
use ark_interact::ark_orchestrate::{group, AgentRecord, AgentState};
use ark_interact::labels::{acts_word, mode_word, ACTS_ROW, CHATS_NAMED, CHATS_ROW, NEW_FOLDER};
use ark_interact::links::State;
use ark_sdk::prelude::ark_core::{ApprovalItem, ItemChange};
use ark_sdk::prelude::ark_runtime::session::{self, Post, Session, SessionRecord};
use std::collections::{HashMap, HashSet};

/// Work an agent started in another project of this computer: `<project>:<stand-in task>`.
const PROJECT_HANDOFF: &str = "project_handoff";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ProjectHanded {
    /// The asking project, and the task there that stands for the work.
    project: String,
    stand_in: String,
    to_project: String,
    to_agent: String,
    /// What the work needs to be sent again with the same request.
    request: String,
    objective: String,
    context: String,
    /// Empty until the work was taken.
    task: String,
    done: bool,
}

/// Chats of one agent the list names: the most recent ones.
const CHATS: usize = 10;

/// Chats of an agent on another computer a card lists before "and n more".
const FAR_CHATS: usize = 20;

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
        self.host()?.resolve_permissions(by, asks).await
    }

    async fn apply_permissions(
        &self,
        by: &Asker,
        changes: Vec<Change>,
        far: Vec<Lowering>,
    ) -> Result<Applied, AgentsError> {
        self.host()?.apply_permissions(by, changes, far).await
    }

    fn title_of(&self, project: &str, agent: &str) -> String {
        match self.host.upgrade() {
            Some(host) => host.title_of(project, agent),
            None => agent.to_string(),
        }
    }

    async fn create_in(&self, new: NewAgent) -> Result<Made, AgentsError> {
        self.host()?.create_in(new).await
    }

    async fn start_in(
        &self,
        by: &Asker,
        to: &Named,
        objective: &str,
        context: &str,
        request: &str,
        stand_in: &str,
    ) -> Result<Started, AgentsError> {
        self.host()?
            .start_in(by, to, objective, context, request, stand_in)
            .await
    }

    async fn message_in(&self, by: &Asker, to: &Named, text: &str) -> Result<bool, AgentsError> {
        self.host()?.message_in(by, to, text)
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
pub(super) fn chat_title(chat: &SessionRecord) -> String {
    if chat.title.is_empty() {
        "New chat".to_string()
    } else {
        chat.title.clone()
    }
}

/// Several chats that change the same way are one line: their titles up to [`CHATS_NAMED`],
/// else "In its chats (n chats)". One chat keeps its title, and chats that change differently
/// keep theirs.
fn merge_chat_rows(item: &mut ApprovalItem) {
    let chats: Vec<&ItemChange> = item.chats.iter().filter(|c| c.title != ACTS_ROW).collect();
    let [first, rest @ ..] = chats.as_slice() else {
        return;
    };
    if rest.is_empty()
        || rest
            .iter()
            .any(|c| (&c.before, &c.after) != (&first.before, &first.after))
    {
        return;
    }
    let count = chats.len();
    let title = if count <= CHATS_NAMED {
        chats
            .iter()
            .map(|c| c.title.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        format!("{CHATS_ROW} ({count} chats)")
    };
    let merged = ItemChange {
        title,
        before: first.before.clone(),
        after: first.after.clone(),
    };
    item.chats.retain(|c| c.title == ACTS_ROW);
    item.chats.insert(0, merged);
}

fn unavailable(error: impl std::fmt::Display) -> AgentsError {
    tracing::warn!(%error, "could not change the person's agents");
    AgentsError::Unavailable
}

impl Host {
    /// Read the asked changes against the agents now (ADR 0175): the changes that can apply,
    /// each with the value it has now, and the rows the person is asked about.
    async fn resolve_permissions(&self, by: &Asker, asks: &[Ask]) -> Result<Resolved, AgentsError> {
        let local = self.client_agents().map_err(unavailable)?;
        let placed = self.placed_all();
        let mut changes = Vec::new();
        let mut lowerings: Vec<Lowering> = Vec::new();
        let mut items: Vec<ApprovalItem> = Vec::new();
        let mut elsewhere: Option<String> = None;
        let mut rows_of: HashMap<(String, String), usize> = HashMap::new();
        // The row and the lowering of each agent on another computer that goes to Ask first.
        let mut far_of: HashMap<(String, String), (usize, usize)> = HashMap::new();
        let mut rehelloed: HashSet<String> = HashSet::new();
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
                    let lowered = match &ask.want {
                        Want::ChatMode {
                            chat,
                            to: ExecutionMode::Manual,
                        } if !placed.mirror => Some(chat),
                        _ => None,
                    };
                    let note = match lowered {
                        None => Some(format!("Ask from a chat on {place}")),
                        Some(_) => self.cannot_lower(placed, &mut rehelloed).await,
                    };
                    let chat = match (lowered, note) {
                        (Some(chat), None) => chat,
                        (_, note) => {
                            let note = note.unwrap_or_default();
                            let unseen = !items.iter().any(|i| {
                                i.agent == placed.record.name
                                    && i.place.as_deref() == Some(place.as_str())
                                    && i.note.as_deref() == Some(note.as_str())
                            });
                            if unseen {
                                items.push(ApprovalItem {
                                    agent: placed.record.name.clone(),
                                    title: placed.record.spec.shown().to_string(),
                                    look: placed.record.spec.look.clone(),
                                    place: Some(place),
                                    chats: Vec::new(),
                                    more: 0,
                                    note: Some(note),
                                });
                            }
                            continue;
                        }
                    };
                    if !self.remembered_chats(placed).contains(chat) {
                        return Err(AgentsError::NoSuchAgent);
                    }
                    let key = (placed.project.clone(), placed.record.name.clone());
                    let (at, lowering) = *far_of.entry(key).or_insert_with(|| {
                        items.push(ApprovalItem {
                            agent: placed.record.name.clone(),
                            title: placed.record.spec.shown().to_string(),
                            look: placed.record.spec.look.clone(),
                            place: Some(place.clone()),
                            chats: Vec::new(),
                            more: 0,
                            note: None,
                        });
                        lowerings.push(Lowering {
                            agent: placed.record.name.clone(),
                            title: placed.record.spec.shown().to_string(),
                            project: placed.project.clone(),
                            place: place.clone(),
                            chats: Vec::new(),
                            not_changed: Vec::new(),
                        });
                        (items.len() - 1, lowerings.len() - 1)
                    });
                    if !lowerings[lowering].chats.contains(chat) {
                        lowerings[lowering].chats.push(chat.clone());
                        let row = &mut items[at];
                        if row.chats.len() < FAR_CHATS {
                            row.chats.push(ItemChange {
                                title: chat.clone(),
                                before: String::new(),
                                after: mode_word(ExecutionMode::Manual).to_string(),
                            });
                        } else {
                            row.more += 1;
                        }
                    }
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
            if matches!(change.what, Fixed::Folder { new: true, .. }) {
                row.note = Some(NEW_FOLDER.to_string());
            }
            changes.push(change);
        }
        for (change, line) in self.chats_with(&changes)? {
            let row = rows_of[&(change.project.clone(), change.agent.clone())];
            items[row].chats.push(line);
            changes.push(change);
        }
        rows_of
            .values()
            .for_each(|at| merge_chat_rows(&mut items[*at]));
        if changes.is_empty() && lowerings.is_empty() {
            return Err(match elsewhere {
                Some(place) => AgentsError::Refused { place },
                None => AgentsError::Unchanged,
            });
        }
        Ok(Resolved {
            changes,
            far: lowerings,
            items,
        })
    }

    /// Why a lowering cannot be sent to the computer that holds `placed` now, in the words the
    /// card shows: it is away, it needs an update (its `hello` is read again once per card, so
    /// a computer updated while linked is seen), or it has listed no chats yet.
    async fn cannot_lower(
        &self,
        placed: &Placed,
        rehelloed: &mut HashSet<String>,
    ) -> Option<String> {
        let place = &placed.place;
        if self.links.state(place) != Some(State::Ok) || self.held_chat(&placed.session).is_none() {
            return Some(format!("{place} is away"));
        }
        if !self.links.agent_change(place) && rehelloed.insert(place.clone()) {
            if let Err(error) = self.links.rehello(place).await {
                tracing::warn!(%error, %place, "could not read a computer's hello again");
                return Some(format!("{place} is away"));
            }
        }
        if !self.links.agent_change(place) {
            return Some(format!("{place} needs an update"));
        }
        self.remembered_chats(placed)
            .is_empty()
            .then(|| "Open it once to see its chats".to_string())
    }

    /// The chats that go with each agent whose permission changes (ADR 0181), as rows of the same
    /// card and record, so Undo puts each back. A chat the call names itself keeps what it asks.
    fn chats_with(&self, changes: &[Change]) -> Result<Vec<(Change, ItemChange)>, AgentsError> {
        let named: HashSet<&str> = changes
            .iter()
            .filter_map(|c| match &c.what {
                Fixed::ChatMode { chat_id, .. } => Some(chat_id.as_str()),
                _ => None,
            })
            .collect();
        let mut rows = Vec::new();
        for change in changes {
            let Fixed::ActsAlone { to, .. } = change.what else {
                continue;
            };
            let o = self
                .siblings
                .project_orchestrator(&ProjectId(change.project.clone()))
                .map_err(unavailable)?;
            let agent = o.agent(&change.agent).ok_or_else(|| self.gone(change))?;
            for (chat, to) in self.chats_apart(&o, &agent, to).map_err(unavailable)? {
                if named.contains(chat.id.as_str()) {
                    continue;
                }
                let title = chat_title(&chat);
                rows.push((
                    Change {
                        what: Fixed::ChatMode {
                            chat: title.clone(),
                            chat_id: chat.id.as_str().to_string(),
                            from: chat.mode(),
                            to,
                        },
                        ..change.clone()
                    },
                    ItemChange {
                        title,
                        before: mode_word(chat.mode()).to_string(),
                        after: mode_word(to).to_string(),
                    },
                ));
            }
        }
        Ok(rows)
    }

    /// The chats of `agent` that are not in its permission `auto`, each with the mode to put it
    /// in. A chat in Plan stays there, and one that holds a program's words goes on asking
    /// (ADR 0163).
    fn chats_apart(
        &self,
        o: &Orchestrator,
        agent: &AgentRecord,
        auto: bool,
    ) -> anyhow::Result<Vec<(SessionRecord, ExecutionMode)>> {
        let to = if auto {
            ExecutionMode::Auto
        } else {
            ExecutionMode::Manual
        };
        let chats = Session::list(&self.engine, Some(&ProjectId(agent.scope.clone())))?;
        Ok(chats
            .into_iter()
            .filter(|chat| {
                general(chat)
                    && chat.mode() != to
                    && chat.mode() != ExecutionMode::Plan
                    && !(auto && o.holds_outside_work(&agent.spec.name, chat.id.as_str()))
            })
            .map(|chat| (chat, to))
            .collect())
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
            Want::Folder { to } => {
                let scope = ProjectId(agent.scope.clone());
                let now = self
                    .engine
                    .workspace_dir(&scope)
                    .map_err(unavailable)?
                    .to_string_lossy()
                    .into_owned();
                let target = ark_interact::team::folder_or_new(&self.engine, to).map_err(|error| {
                    tracing::warn!(%error, "an agent was asked to move to a folder that cannot be used");
                    AgentsError::FolderStays {
                        agent: self.title_of(entry.project.id.as_str(), &agent.name),
                        now: now.clone(),
                    }
                })?;
                let new = target.new;
                let to = target.dir.to_string_lossy().into_owned();
                let own = self.own_folder(&scope)?;
                (
                    (own.as_deref() != Some(to.as_str())).then(|| Fixed::Folder {
                        from: own,
                        to: Some(to.clone()),
                        new,
                    }),
                    ItemChange {
                        title: "Folder".to_string(),
                        before: now,
                        after: to,
                    },
                )
            }
            Want::ActsAlone { to } => {
                let from = agent.spec.allow_mutate;
                let to = to.alone();
                (
                    (from != to).then_some(Fixed::ActsAlone { from, to }),
                    ItemChange {
                        title: ACTS_ROW.to_string(),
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
    /// kept leaves the changes made and gives no Undo. The agents on other computers are asked
    /// after, each computer once, and have no record: putting them back would be a raise.
    async fn apply_permissions(
        self: &Arc<Self>,
        by: &Asker,
        changes: Vec<Change>,
        far: Vec<Lowering>,
    ) -> Result<Applied, AgentsError> {
        let mut applied = if changes.is_empty() {
            Applied {
                record: None,
                changed: Vec::new(),
                far: Vec::new(),
                left: Vec::new(),
            }
        } else {
            self.apply_here(by, changes).await?
        };
        let sent = self.lower_there(by, &far).await;
        for result in sent {
            match result {
                Ok(done) => applied.far.push(done),
                Err(error) => applied.left.push(error),
            }
        }
        Ok(applied)
    }

    /// The changes to agents of this computer, with their one record for Undo.
    async fn apply_here(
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
            far: Vec::new(),
            left,
        })
    }

    /// Set one value, only while it is still `from`.
    async fn set_change(self: &Arc<Self>, change: &Change) -> Result<(), AgentsError> {
        match &change.what {
            Fixed::ChatMode {
                chat_id, from, to, ..
            } => {
                let Some(record) = self.chat_record(chat_id)? else {
                    return Err(self.gone(change));
                };
                if record.mode() != *from {
                    return Err(AgentsError::ChangedSince {
                        agent: self.title_of(&change.project, &change.agent),
                    });
                }
                self.set_chat_mode(chat_id, &record, *to).await
            }
            Fixed::Folder { from, to, new } => {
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
                if self.own_folder(&ProjectId(agent.scope))? != *from {
                    return Err(AgentsError::ChangedSince {
                        agent: change.agent.clone(),
                    });
                }
                if let (true, Some(path)) = (*new, to) {
                    self.make_new_folder(path)?;
                }
                self.agent_folder_of(&orchestrator, &change.agent, Some(to.as_deref()))
                    .map_err(unavailable)?;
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

    /// The folder the person allowed an agent to move into, made now: its parent still exists
    /// and the path still passes the rules, read again as it is now. A folder made since is
    /// used as it is.
    fn make_new_folder(&self, path: &str) -> Result<(), AgentsError> {
        let target = ark_interact::team::folder_or_new(&self.engine, path).map_err(|error| {
            tracing::warn!(%error, "a folder the person allowed can no longer be used");
            AgentsError::Folder
        })?;
        if target.new {
            std::fs::create_dir(&target.dir).map_err(unavailable)?;
            self.keep_made(path, &target)?;
        }
        Ok(())
    }

    /// A folder just made is kept only where the rules were read: a part of its path that became
    /// a link between the check and the make sends it elsewhere, so the empty folder made there
    /// is removed and the move refused.
    fn keep_made(
        &self,
        path: &str,
        target: &ark_interact::team::Target,
    ) -> Result<(), AgentsError> {
        match ark_interact::team::folder_or_new(&self.engine, path) {
            Ok(made) if !made.new && made.dir == target.dir => Ok(()),
            read => {
                if let Err(error) = &read {
                    tracing::warn!(%error, "a folder made for an agent is outside the rules");
                }
                if let Err(error) = std::fs::remove_dir(&target.dir) {
                    tracing::warn!(%error, "a folder made for an agent could not be removed");
                }
                Err(AgentsError::Folder)
            }
        }
    }

    /// The title the person gave an agent of a top project, else its name. An agent no longer
    /// here keeps the name.
    pub(super) fn title_of(&self, project: &str, agent: &str) -> String {
        self.siblings
            .project_orchestrator(&ProjectId(project.to_string()))
            .ok()
            .and_then(|o| o.agent(agent))
            .map(|a| a.spec.shown().to_string())
            .unwrap_or_else(|| agent.to_string())
    }

    /// The folder an agent's own context holds, `None` when it works in its project's.
    fn own_folder(&self, scope: &ProjectId) -> Result<Option<String>, AgentsError> {
        Ok(self
            .engine
            .store
            .get_project(scope)
            .map_err(unavailable)?
            .and_then(|p| p.workspace))
    }

    /// The chat as it is stored, `None` when it is gone.
    pub(super) fn chat_record(&self, chat_id: &str) -> Result<Option<SessionRecord>, AgentsError> {
        self.engine
            .store
            .get_session(chat_id)
            .map_err(unavailable)?
            .map(|value| serde_json::from_value(value).map_err(unavailable))
            .transpose()
    }

    /// Put every chat of `agent` in the agent's own setting, Auto or Ask first: the person set
    /// one permission for all of it (ADR 0181). One chat that fails does not keep the others.
    pub(super) async fn chats_follow(
        self: &Arc<Self>,
        o: &Orchestrator,
        agent: &AgentRecord,
    ) -> anyhow::Result<()> {
        let mut failed = Ok(());
        for (chat, to) in self.chats_apart(o, agent, agent.spec.allow_mutate)? {
            if let Err(error) = self.set_chat_mode(chat.id.as_str(), &chat, to).await {
                failed = Err(error.into());
            }
        }
        failed
    }

    /// Put a chat in `to`, as the chat is stored in `record`.
    pub(super) async fn set_chat_mode(
        self: &Arc<Self>,
        chat_id: &str,
        record: &SessionRecord,
        to: ExecutionMode,
    ) -> Result<(), AgentsError> {
        let conv = self
            .chat_conv(chat_id, "", false)
            .await
            .map_err(unavailable)?;
        let mut ix = conv.ix.lock().await;
        ix.set_execution_mode(record.execution_mode_revision, to)
            .map_err(unavailable)?;
        conv.note(&ix);
        Ok(())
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

    /// Whether the agent `change` names holds the value the change sets, now. A deleted agent
    /// holds nothing.
    fn holds(&self, change: &Change) -> Result<bool, AgentsError> {
        let Some(agent) = self
            .siblings
            .project_orchestrator(&ProjectId(change.project.clone()))
            .map_err(unavailable)?
            .agent(&change.agent)
            .filter(|a| a.state != AgentState::Terminated)
        else {
            return Ok(false);
        };
        Ok(match &change.what {
            Fixed::ChatMode { chat_id, to, .. } => {
                self.chat_record(chat_id)?.is_some_and(|r| r.mode() == *to)
            }
            Fixed::Folder { to, .. } => self.own_folder(&ProjectId(agent.scope))? == *to,
            Fixed::ActsAlone { to, .. } => agent.spec.allow_mutate == *to,
        })
    }

    /// Where one kept call stands, for its line after a reload: the agents that still hold what
    /// it set (`changed`, Undo applies) and the ones put back to what they were (`back`).
    pub(super) fn agent_change_state(&self, params: &Value) -> anyhow::Result<Value> {
        let id = params["change"].as_str().unwrap_or_default();
        let kept = AgentChange::read(&self.engine.store, id, ark_os::time::now_ms())?
            .ok_or_else(|| anyhow::anyhow!("that change is no longer kept"))?;
        let (mut changed, mut back) = (Vec::new(), Vec::new());
        for change in &kept.changes {
            let title = self.title_of(&change.project, &change.agent);
            // One agent that cannot be read is left out; the others still say where they stand.
            match (self.holds(change), self.holds(&change.reversed())) {
                (Ok(true), _) => changed.push(title),
                (Ok(false), Ok(true)) => back.push(title),
                (Ok(false), Ok(false)) => {}
                (Err(error), _) | (_, Err(error)) => {
                    tracing::warn!(%error, agent = %change.agent, "could not read where a kept change stands");
                }
            }
        }
        changed.dedup();
        back.dedup();
        Ok(json!({ "changed": changed, "back": back }))
    }

    /// Post into the asking chat where a moved agent works now, in the words a move uses: its
    /// next turn reads it.
    fn post_folder(self: &Arc<Self>, chat: &str, change: &Change) -> anyhow::Result<()> {
        let orchestrator = self
            .siblings
            .project_orchestrator(&ProjectId(change.project.clone()))?;
        let Some(agent) = orchestrator.agent(&change.agent) else {
            return Ok(());
        };
        let now = self.engine.workspace_dir(&ProjectId(agent.scope))?;
        let line = format!("{} works in {}", agent.spec.shown(), now.display());
        let post = Post::new(&change.agent, "Folder", line, true);
        session::post(&self.engine, chat, post.clone())?;
        self.emit(json!({ "kind": "post", "session": chat, "post": post }));
        self.chat_changed(chat);
        Ok(())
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
                Ok(()) => {
                    done.push(self.title_of(&change.project, &change.agent));
                    if let (Fixed::Folder { .. }, Some(chat)) = (&step.what, &kept.by.chat) {
                        // The folder is changed all the same when its line cannot be posted.
                        if let Err(error) = self.post_folder(chat, &step) {
                            tracing::warn!(%error, agent = %step.agent, "could not tell the chat where an agent works");
                        }
                    }
                }
                Err(error) => left.push(error.left_json()),
            }
        }
        done.dedup();
        Ok(json!({ "agents": done, "left": left }))
    }
}

impl Host {
    /// The one live agent of this computer that `to` names in its project, the names read as
    /// `agents.list` gives them, ignoring case. A name written with ` in ` in it is read at each
    /// ` in `; one split that fits is the agent, two are `NoSuchAgent`, never guessed. One that
    /// lives on another computer is asked there.
    fn agent_in(&self, to: &Named) -> Result<ClientAgent, AgentsError> {
        let mut found = None;
        let mut placed = None;
        for split in Named::splits(&format!("{} in {}", to.agent, to.project)) {
            match self.agent_named_exactly(&split) {
                Ok(one) => {
                    if found.replace(one).is_some() {
                        return Err(AgentsError::NoSuchAgent);
                    }
                }
                Err(AgentsError::Refused { place }) => {
                    placed.get_or_insert(place);
                }
                Err(AgentsError::NoSuchAgent) => {}
                Err(other) => return Err(other),
            }
        }
        match (found, placed) {
            (Some(one), _) => Ok(one),
            (None, Some(place)) => Err(AgentsError::Refused { place }),
            (None, None) => Err(AgentsError::NoSuchAgent),
        }
    }

    /// The live agent of this computer, outside any mirror of another computer's project, that
    /// `to` names exactly (case ignored).
    fn agent_named_exactly(&self, to: &Named) -> Result<ClientAgent, AgentsError> {
        let mut found: Vec<ClientAgent> = self
            .client_agents()
            .map_err(unavailable)?
            .into_iter()
            .filter(|e| {
                e.project.name.eq_ignore_ascii_case(&to.project)
                    && e.agent.name.eq_ignore_ascii_case(&to.agent)
                    && e.agent.state != AgentState::Terminated
                    && e.agent.is_colleague()
                    && !ark_interact::held::is_mirror(&self.engine, e.project.id.as_str())
            })
            .collect();
        match (found.pop(), found.is_empty()) {
            (Some(one), true) => Ok(one),
            (None, _) => Err(match self.placed_at(to)? {
                Some(place) => AgentsError::Refused { place },
                None => AgentsError::NoSuchAgent,
            }),
            _ => Err(AgentsError::NoSuchAgent),
        }
    }

    /// The computer that holds the agent `to` names, when it is not on this one.
    fn placed_at(&self, to: &Named) -> Result<Option<String>, AgentsError> {
        for placed in self.placed_all() {
            let record = &placed.record;
            if record.state != AgentState::Terminated
                && record.is_colleague()
                && record.name.eq_ignore_ascii_case(&to.agent)
                && self
                    .engine
                    .store
                    .get_project(&ProjectId(placed.project.clone()))
                    .map_err(unavailable)?
                    .is_some_and(|p| p.name.eq_ignore_ascii_case(&to.project))
            {
                return Ok(Some(placed.place));
            }
        }
        Ok(None)
    }

    /// The top project of this computer that `name` names, ignoring case. Two that fit, or one
    /// that is only a name for a project of another computer, are `NoSuchAgent`.
    fn project_named(&self, name: &str) -> Result<Project, AgentsError> {
        let mut found: Vec<Project> = self
            .engine
            .store
            .list_projects()
            .map_err(unavailable)?
            .into_iter()
            .filter(|p| {
                p.parent.is_none()
                    && p.name.eq_ignore_ascii_case(name)
                    && !ark_interact::held::is_mirror(&self.engine, p.id.as_str())
            })
            .collect();
        match (found.pop(), found.is_empty()) {
            (Some(one), true) => Ok(one),
            _ => Err(AgentsError::NoSuchAgent),
        }
    }

    /// Make `new.spec` in its project (ADR 0175): it asks when its maker does, its first chat
    /// too, in `new.folder` when one was named. Made as a whole or not at all.
    async fn create_in(self: &Arc<Self>, new: NewAgent) -> Result<Made, AgentsError> {
        let top = self.project_named(&new.project)?;
        let folder = new
            .folder
            .as_deref()
            .map(|path| {
                ark_interact::team::folder(&self.engine, path).map_err(|error| {
                    tracing::warn!(%error, "an agent was asked to be made in a folder that cannot be used");
                    AgentsError::Folder
                })
            })
            .transpose()?;
        let o = self
            .siblings
            .project_orchestrator(&top.id)
            .map_err(unavailable)?;
        if o.agent(&new.spec.name).is_some() {
            return Err(AgentsError::Exists {
                agent: new.spec.name,
            });
        }
        let mut spec = new.spec;
        spec.parent = None;
        let name = spec.name.clone();
        let asks = !spec.allow_mutate;
        self.ensure_made_here(&o).map_err(unavailable)?;
        o.spawn_made_by(spec, &new.task, &new.root)
            .await
            .map_err(unavailable)?;
        if let Err(error) = self.settle_new(&o, &name, asks, folder.as_deref()).await {
            if let Err(cleanup) = self
                .control_on(
                    &o,
                    Control::Terminate {
                        agent: name.clone(),
                    },
                )
                .await
            {
                tracing::warn!(error = %cleanup, agent = %name, "could not end an agent that could not be set up");
            }
            return Err(error);
        }
        Ok(Made {
            agent: name,
            project: top.name,
            folder: folder.map(|f| f.to_string_lossy().into_owned()),
        })
    }

    /// The first chat of a new agent that `asks` asks first, and it works in `folder` when given
    /// one.
    async fn settle_new(
        self: &Arc<Self>,
        o: &Orchestrator,
        name: &str,
        asks: bool,
        folder: Option<&std::path::Path>,
    ) -> Result<(), AgentsError> {
        if asks {
            let chat = o.default_thread(name).map_err(unavailable)?;
            let record = self.chat_record(&chat)?.ok_or(AgentsError::Unavailable)?;
            self.set_chat_mode(&chat, &record, ExecutionMode::Manual)
                .await?;
        }
        if let Some(dir) = folder {
            let path = dir.to_string_lossy();
            self.agent_folder_of(o, name, Some(Some(path.as_ref())))
                .map_err(unavailable)?;
        }
        Ok(())
    }

    /// Start work for an agent of another project (ADR 0175). It is work handed on in Ask first:
    /// not the person's turn, in the stricter of that and the agent's chat, and an agent that acts
    /// alone asks too. What the person's chat reads back is the stand-in's end (see
    /// [`watch_project_handoff`](Host::watch_project_handoff)).
    async fn start_in(
        self: &Arc<Self>,
        by: &Asker,
        to: &Named,
        objective: &str,
        context: &str,
        request: &str,
        stand_in: &str,
    ) -> Result<Started, AgentsError> {
        let entry = self.agent_in(to)?;
        if entry.project.id.as_str() == by.project && entry.agent.name == by.agent {
            return Err(AgentsError::Itself);
        }
        let mut handed = ProjectHanded {
            project: by.project.clone(),
            stand_in: stand_in.to_string(),
            to_project: entry.project.id.to_string(),
            to_agent: entry.agent.name.clone(),
            request: request.to_string(),
            objective: objective.to_string(),
            context: context.to_string(),
            task: String::new(),
            done: false,
        };
        self.keep_project_handoff(&handed).map_err(unavailable)?;
        match self.submit_handoff(&handed).await {
            Ok(task) => handed.task = task,
            Err(error) => {
                self.project_handoff_done(&handed);
                return Err(error);
            }
        }
        if let Err(error) = self.keep_project_handoff(&handed) {
            tracing::warn!(%error, stand_in = %handed.stand_in, "could not keep the task of work started in another project");
        }
        self.watch_project_handoff(handed);
        Ok(Started {
            agent: entry.agent.name,
            project: entry.project.name,
        })
    }

    /// Submit the work in its own project as a turn handed on in Ask first. The same request
    /// gives the same task, so a send repeated after a restart starts nothing twice.
    async fn submit_handoff(&self, h: &ProjectHanded) -> Result<String, AgentsError> {
        let o = self
            .siblings
            .project_orchestrator(&ProjectId(h.to_project.clone()))
            .map_err(unavailable)?;
        let chat = o.default_thread(&h.to_agent).map_err(unavailable)?;
        let mut spec = TaskSpec::new(&h.objective)
            .context(&h.context)
            .thread(&chat);
        spec.handed = Some(ExecutionMode::Manual);
        o.submit_once(&h.to_agent, spec, &h.request)
            .await
            .map_err(unavailable)
    }

    fn keep_project_handoff(&self, h: &ProjectHanded) -> anyhow::Result<()> {
        self.engine.store.put_record(
            PROJECT_HANDOFF,
            &format!("{}:{}", h.project, h.stand_in),
            &h.project,
            &serde_json::to_value(h)?,
        )?;
        Ok(())
    }

    fn project_handoff_done(&self, h: &ProjectHanded) {
        let done = ProjectHanded {
            done: true,
            ..h.clone()
        };
        if let Err(error) = self.keep_project_handoff(&done) {
            tracing::warn!(%error, stand_in = %h.stand_in, "could not keep that work in another project ended");
        }
    }

    /// End the stand-in of the asking project with the answer of the work in the other project,
    /// so the answer comes back to the asking chat as a colleague's does (ADR 0126). The stand-in
    /// is never left open: a project that cannot be opened, or work that cannot be sent, ends it
    /// with "<agent> did not finish". A stand-in stopped here stops the work there.
    fn watch_project_handoff(self: &Arc<Self>, mut handed: ProjectHanded) {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let Some(host) = me.upgrade() else { return };
            let ends = host.handoff_ends(&mut handed).await;
            let (from, to) = match ends {
                Ok(ends) => ends,
                Err(error) => {
                    tracing::warn!(%error, stand_in = %handed.stand_in, "could not follow work started in another project");
                    let said = format!(
                        "{} did not finish: it could not be followed",
                        handed.to_agent
                    );
                    if host
                        .end_stand_in(&handed.project, &handed.stand_in, Err(said))
                        .await
                    {
                        host.project_handoff_done(&handed);
                    }
                    return;
                }
            };
            drop(host);
            tokio::select! {
                record = to.wait(&handed.task) => {
                    let answer = match record {
                        Ok(t) => handoff_answer(t.state, t.result.as_deref(), t.error.as_deref())
                            .unwrap_or_else(|| Err("it did not finish".to_string())),
                        Err(error) => Err(error.to_string()),
                    };
                    from.finish_elsewhere(&handed.stand_in, answer).await;
                }
                Ok(_) = from.wait(&handed.stand_in) => {
                    if let Err(error) = to.cancel(&handed.task) {
                        tracing::warn!(%error, task = %handed.task, "could not stop work whose stand-in was stopped");
                    }
                }
            }
            if let Some(host) = me.upgrade() {
                host.project_handoff_done(&handed);
            }
        });
    }

    /// The orchestrators of the asking project and of the project that does the work. Work a
    /// stopped process left unsent is sent now.
    async fn handoff_ends(
        &self,
        h: &mut ProjectHanded,
    ) -> anyhow::Result<(Orchestrator, Orchestrator)> {
        let from = self
            .siblings
            .project_orchestrator(&ProjectId(h.project.clone()))?;
        let to = self
            .siblings
            .project_orchestrator(&ProjectId(h.to_project.clone()))?;
        if h.task.is_empty() {
            h.task = self.submit_handoff(h).await?;
            self.keep_project_handoff(h)?;
        }
        Ok((from, to))
    }

    /// Follow again the work started in another project that a stopped process left open.
    pub(crate) fn resume_project_handoffs(self: &Arc<Self>) {
        let kept = match self.engine.store.list_records(PROJECT_HANDOFF, None) {
            Ok(kept) => kept,
            Err(error) => {
                tracing::warn!(%error, "could not read the work started in another project");
                return;
            }
        };
        for value in kept {
            match serde_json::from_value::<ProjectHanded>(value) {
                Ok(h) if !h.done => self.watch_project_handoff(h),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "an unreadable record of work started in another project");
                }
            }
        }
    }

    /// Leave a note for an agent of another project. Not for one that acts alone: a note would
    /// steer work that does not ask.
    fn message_in(&self, by: &Asker, to: &Named, text: &str) -> Result<bool, AgentsError> {
        let entry = self.agent_in(to)?;
        if entry.project.id.as_str() == by.project && entry.agent.name == by.agent {
            return Err(AgentsError::Itself);
        }
        if entry.agent.spec.allow_mutate {
            return Err(AgentsError::ActsAlone {
                agent: entry.agent.name,
            });
        }
        let o = self
            .siblings
            .project_orchestrator(&entry.project.id)
            .map_err(unavailable)?;
        o.message(
            &format!("{} (another project)", by.agent),
            &entry.agent.name,
            text,
        )
        .map_err(unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::ark_orchestrate::persons_agents::Acts;
    use ark_interact::ark_orchestrate::Orchestrator;
    use ark_interact::App;
    use ark_sdk::prelude::ark_core::ExecutionMode;
    use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
    use ark_sdk::prelude::Ark;

    /// An action that changes something, so a turn that is not allowed to act alone asks first.
    struct Notes;

    #[async_trait::async_trait]
    impl ark_sdk::prelude::Adapter for Notes {
        fn name(&self) -> &str {
            "notes"
        }
        fn actions(&self) -> Vec<ark_sdk::prelude::ActionDescriptor> {
            vec![ark_sdk::prelude::ActionDescriptor::new(
                "notes.save",
                "save the notes",
                ark_sdk::prelude::RiskTier::Mutate,
            )]
        }
        async fn run(
            &self,
            _: &str,
            _: Value,
            _: &ark_sdk::prelude::RunCtx<'_>,
        ) -> ark_sdk::prelude::ark_tools::Result<ark_sdk::prelude::ActionOutput> {
            Ok(ark_sdk::prelude::ActionOutput::json(json!({ "ok": true })))
        }
    }

    async fn host(dir: &std::path::Path) -> Arc<Host> {
        host_with(dir, MockProvider::new("m", vec![])).await
    }

    async fn host_with(dir: &std::path::Path, model: MockProvider) -> Arc<Host> {
        let provider: Arc<dyn ark_sdk::prelude::ark_model::Provider> = Arc::new(model);
        let ark = Ark::builder()
            .store_root(dir)
            .tool(Arc::new(Notes))
            .profile(
                ark_sdk::prelude::AgentProfile::builder()
                    .core_actions(["notes.save"])
                    .build(),
            )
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
        let result = host
            .apply_permissions(&by, vec![valid, itself], Vec::new())
            .await;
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

    /// One permission (ADR 0181): the card of an agent's permission holds its chats too, so each
    /// is changed and put back with it. A chat in Plan stays, and one the call names is not doubled.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_change_of_an_agents_permission_brings_its_chats() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path()).await;
        project_call(&host, "spawn_agent", json!({"spec":{"name":"scout"}})).await;
        let entry = || {
            let mut agents = host.client_agents().unwrap().into_iter();
            agents.find(|e| e.agent.name == "scout").unwrap()
        };
        let mut chats = Vec::new();
        for mode in ["manual", "plan"] {
            let made = project_call(
                &host,
                "agent_conversation_start",
                json!({ "agent": "scout" }),
            )
            .await;
            let id = made["conversation"].as_str().unwrap().to_string();
            let stored: SessionRecord =
                serde_json::from_value(host.engine.store.get_session(&id).unwrap().unwrap())
                    .unwrap();
            let to = if mode == "plan" {
                ExecutionMode::Plan
            } else {
                ExecutionMode::Manual
            };
            if stored.mode() != to {
                host.set_chat_mode(&id, &stored, to).await.unwrap();
            }
            chats.push(id);
        }
        let by = Asker {
            project: "p".into(),
            agent: "alfred".into(),
            chat: None,
        };
        let resolved = host
            .resolve_permissions(
                &by,
                &[Ask {
                    agent: "scout".into(),
                    project: entry().project.name,
                    want: Want::ActsAlone { to: Acts::Auto },
                }],
            )
            .await
            .unwrap();
        let moved: Vec<&str> = resolved
            .changes
            .iter()
            .filter_map(|c| match &c.what {
                Fixed::ChatMode { chat_id, to, .. } => {
                    assert_eq!(*to, ExecutionMode::Auto);
                    Some(chat_id.as_str())
                }
                _ => None,
            })
            .collect();
        assert!(moved.contains(&chats[0].as_str()), "{moved:?}");
        assert!(!moved.contains(&chats[1].as_str()), "a chat in Plan stays");
        assert_eq!(resolved.items.len(), 1, "one card row for the agent");
        host.apply_permissions(&by, resolved.changes, resolved.far)
            .await
            .unwrap();
        assert!(entry().agent.spec.allow_mutate);
        for (chat, mode) in chats.iter().zip([ExecutionMode::Auto, ExecutionMode::Plan]) {
            let stored: SessionRecord =
                serde_json::from_value(host.engine.store.get_session(chat).unwrap().unwrap())
                    .unwrap();
            assert_eq!(stored.mode(), mode);
        }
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
            want: Want::ActsAlone { to: Acts::Auto },
        };
        assert_eq!(
            host.resolve_permissions(&by, &[ask("Bot")]).await.err(),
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
        let one = host
            .resolve_permissions(&by, &[ask(&ids[0])])
            .await
            .unwrap();
        assert_eq!(
            one.items
                .iter()
                .map(|i| i.agent.as_str())
                .collect::<Vec<_>>(),
            [ids[0].as_str()]
        );
        let one = host
            .resolve_permissions(&by, &[ask("bot-a")])
            .await
            .unwrap();
        assert_eq!(
            one.items
                .iter()
                .map(|i| i.agent.as_str())
                .collect::<Vec<_>>(),
            ["bot-a"]
        );
        // "helper" is one agent's name and the other's title: refused, not guessed.
        assert_eq!(
            host.resolve_permissions(&by, &[ask("helper")]).await.err(),
            Some(AgentsError::SameName)
        );
        for (asked, agent) in [("desk-2", "desk-2"), ("Desk", "helper")] {
            let one = host.resolve_permissions(&by, &[ask(asked)]).await.unwrap();
            assert_eq!(
                one.items
                    .iter()
                    .map(|i| i.agent.as_str())
                    .collect::<Vec<_>>(),
                [agent]
            );
        }
        assert_eq!(
            host.resolve_permissions(&by, &[ask("nobody")]).await.err(),
            Some(AgentsError::NoSuchAgent)
        );
    }

    use ark_interact::ark_orchestrate::{AgentSpec, TaskState};

    /// Alfred in `test`, `redagro-cmo` in `redagro`, back in `test`.
    async fn two_projects(dir: &std::path::Path) -> Arc<Host> {
        let host = host(dir).await;
        project_call(&host, "spawn_agent", json!({"spec":{"name":"alfred"}})).await;
        host.call("switch_project", json!({"name":"redagro"}))
            .await
            .unwrap();
        project_call(&host, "spawn_agent", json!({"spec":{"name":"redagro-cmo"}})).await;
        host.call("switch_project", json!({"name":"test"}))
            .await
            .unwrap();
        host
    }

    fn alfred() -> Asker {
        Asker {
            project: "p".into(),
            agent: "alfred".into(),
            chat: None,
        }
    }

    fn named(agent: &str, project: &str) -> Named {
        Named {
            agent: agent.into(),
            project: project.into(),
        }
    }

    async fn redagro(host: &Arc<Host>) -> Orchestrator {
        let project = host.project_named("redagro").unwrap();
        host.siblings.project_orchestrator(&project.id).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_made_in_another_project_asks_when_its_maker_does() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let area = tempfile::tempdir().unwrap();
        let work = area.path().join("ops");
        std::fs::create_dir_all(&work).unwrap();
        let new = |name: &str, project: &str, folder: Option<String>| NewAgent {
            project: project.into(),
            folder,
            spec: AgentSpec::new(name),
            task: "t-0".into(),
            root: "t-0".into(),
        };
        let made = host
            .create_in(new(
                "ops-bot",
                "REDAGRO",
                Some(work.to_string_lossy().into()),
            ))
            .await
            .unwrap();
        assert_eq!(
            (made.agent.as_str(), made.project.as_str()),
            ("ops-bot", "redagro")
        );
        let o = redagro(&host).await;
        let record = o.agent("ops-bot").expect("made in redagro");
        assert!(!record.spec.allow_mutate);
        assert_eq!(record.spec.parent, None);
        let chat = o.default_thread("ops-bot").unwrap();
        let stored: SessionRecord =
            serde_json::from_value(host.engine.store.get_session(&chat).unwrap().unwrap()).unwrap();
        assert_eq!(
            stored.mode(),
            ExecutionMode::Manual,
            "its first chat asks first"
        );
        let mut free = new("free-bot", "redagro", None);
        free.spec.allow_mutate = true;
        host.create_in(free).await.unwrap();
        assert!(o.agent("free-bot").unwrap().spec.allow_mutate);
        let chat = o.default_thread("free-bot").unwrap();
        let stored: SessionRecord =
            serde_json::from_value(host.engine.store.get_session(&chat).unwrap().unwrap()).unwrap();
        assert_eq!(stored.mode(), ExecutionMode::Auto);
        assert!(host.agent_in(&named("ops-bot", "redagro")).is_ok());
        assert_eq!(
            host.agent_in(&named("ops-bot", "test")).err(),
            Some(AgentsError::NoSuchAgent),
            "a name in another project does not resolve there"
        );

        assert_eq!(
            host.create_in(new("ops-bot", "redagro", None)).await.err(),
            Some(AgentsError::Exists {
                agent: "ops-bot".into()
            })
        );
        assert_eq!(
            host.create_in(new("x", "nowhere", None)).await.err(),
            Some(AgentsError::NoSuchAgent)
        );
        let home = dirs_home();
        assert_eq!(
            host.create_in(new("y", "redagro", Some(home))).await.err(),
            Some(AgentsError::Folder)
        );
        assert!(o.agent("y").is_none(), "a refused folder makes nothing");
    }

    fn dirs_home() -> String {
        std::env::var("HOME").expect("a home folder")
    }

    /// Asks `redagro-cmo in redagro` for a report when the person's message holds `zzstart`, and
    /// answers `ok` to anything else, and `got it` to the answer coming back. With `zzwait` the
    /// report asks to save the notes, which waits for the person.
    fn starts_work_in_redagro() -> MockProvider {
        MockProvider::new("m", vec![]).with_fallback(|req| {
            let said = req
                .messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let results = req
                .messages
                .iter()
                .filter(|m| m.tool_call_id.is_some())
                .count();
            let call = |name: &str, arguments: Value| Completion {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: format!("c{results}"),
                    name: name.into(),
                    arguments,
                }],
                usage: Usage::default(),
            };
            let say = |text: &str| Completion {
                content: text.into(),
                tool_calls: vec![],
                usage: Usage::default(),
            };
            if said.contains("colleagues you started from this chat have finished") {
                return say("got it");
            }
            let waits = said.contains("zzwait");
            if !said.contains("zzstart") {
                if waits && results == 0 {
                    return call("notes.save", json!({}));
                }
                return say("ok");
            }
            match results {
                0 => call("load_action", json!({ "name": "agents.start" })),
                1 => call(
                    "agents.start",
                    json!({
                        "to": "redagro-cmo in redagro",
                        "objective": if waits { "zzwait report" } else { "report" },
                    }),
                ),
                _ => say("asked"),
            }
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn work_started_in_another_project_is_handed_in_ask_first_and_its_answer_comes_back_once()
    {
        let dir = tempfile::tempdir().unwrap();
        let host = host_with(dir.path(), starts_work_in_redagro()).await;
        project_call(&host, "spawn_agent", json!({"spec":{"name":"alfred"}})).await;
        host.call("switch_project", json!({"name":"redagro"}))
            .await
            .unwrap();
        project_call(
            &host,
            "spawn_agent",
            json!({"spec":{"name":"redagro-cmo","allow_mutate":true}}),
        )
        .await;
        host.call("switch_project", json!({"name":"test"}))
            .await
            .unwrap();
        let here = host
            .siblings
            .project_orchestrator(&host.project_named("test").unwrap().id)
            .unwrap();
        project_call(
            &host,
            "submit_task",
            json!({"agent":"alfred","request_id":"s1","task":{"objective":"zzstart ask the cmo"}}),
        )
        .await;

        let mut ends = Vec::new();
        for _ in 0..500 {
            let tasks = here.tasks();
            ends = tasks
                .iter()
                .filter(|t| t.ends_request(&tasks))
                .cloned()
                .collect();
            if !ends.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(ends.len(), 1, "the chat continues once: {:?}", here.tasks());
        assert_eq!(ends[0].result.as_deref(), Some("got it"));
        let stand_in = here
            .tasks()
            .into_iter()
            .find(|t| t.elsewhere.is_some())
            .expect("a task here stands for the work");
        assert_eq!(stand_in.state, TaskState::Done);
        assert_eq!(
            stand_in.result.as_deref(),
            Some("ok"),
            "the other agent's answer"
        );

        let there = redagro(&host).await.tasks();
        let work = there
            .iter()
            .find(|t| t.objective == "report")
            .expect("the work ran in its own project");
        assert_eq!(work.handed, Some(ExecutionMode::Manual));
        assert!(!work.person, "not the person's turn there");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_cannot_start_work_for_or_leave_a_note_with_itself_or_one_that_acts_alone() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let itself = Asker {
            project: host.project_named("test").unwrap().id.to_string(),
            agent: "alfred".into(),
            chat: None,
        };
        let me = named("alfred", "test");
        assert_eq!(
            host.start_in(&itself, &me, "x", "", "r", "t-1").await.err(),
            Some(AgentsError::Itself)
        );
        assert_eq!(
            host.message_in(&itself, &me, "x").err(),
            Some(AgentsError::Itself)
        );

        let o = redagro(&host).await;
        o.spawn(AgentSpec::new("solo").allow_mutate(true))
            .await
            .unwrap();
        assert_eq!(
            host.message_in(&alfred(), &named("solo", "redagro"), "hi")
                .err(),
            Some(AgentsError::ActsAlone {
                agent: "solo".into()
            })
        );
        assert!(host
            .message_in(&alfred(), &named("redagro-cmo", "redagro"), "hi")
            .is_ok());
    }

    /// ADR 0175: a folder of the person's work under the home folder is accepted. What stays
    /// refused is private (a hidden part in the path, Library), missing, relative, or the home.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ordinary_folder_under_home_is_accepted_and_a_hidden_missing_or_home_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let home = std::path::PathBuf::from(dirs_home());
        let under = tempfile::Builder::new()
            .prefix("ark-folder-test-")
            .tempdir_in(&home)
            .unwrap();
        let ordinary = under.path().join("projects").join("ark-trial");
        let hidden = under.path().join(".attic").join("ark-trial");
        for made in [&ordinary, &hidden] {
            std::fs::create_dir_all(made).unwrap();
        }
        let resolve = |path: String| {
            let host = host.clone();
            async move {
                host.resolve_permissions(
                    &alfred(),
                    &[Ask {
                        agent: "redagro-cmo".into(),
                        project: "redagro".into(),
                        want: Want::Folder { to: path },
                    }],
                )
                .await
            }
        };

        let accepted = resolve(ordinary.to_string_lossy().into_owned())
            .await
            .unwrap();
        assert_eq!(
            accepted.items[0].chats[0].after,
            std::fs::canonicalize(&ordinary)
                .unwrap()
                .to_string_lossy()
                .as_ref()
        );
        for refused in [
            hidden.to_string_lossy().into_owned(),
            under
                .path()
                .join("missing")
                .join("new")
                .to_string_lossy()
                .into_owned(),
            "projects/ark-trial".to_string(),
            dirs_home(),
        ] {
            assert!(
                matches!(
                    resolve(refused.clone()).await.err(),
                    Some(AgentsError::FolderStays { .. })
                ),
                "{refused}"
            );
        }
        let words = AgentsError::Folder.to_string();
        assert!(
            words.contains("hidden part in its path") && words.contains("already exist"),
            "{words}"
        );
    }

    #[test]
    fn chats_that_change_the_same_way_are_one_row_and_acting_alone_is_its_own() {
        let line = |title: &str, before: &str, after: &str| ItemChange {
            title: title.into(),
            before: before.into(),
            after: after.into(),
        };
        let item = |chats: Vec<ItemChange>| ApprovalItem {
            agent: "a".into(),
            title: String::new(),
            look: String::new(),
            place: None,
            chats,
            more: 0,
            note: None,
        };
        let mut same = item(vec![
            line("General", "Ask first", "Auto"),
            line("Weekly", "Ask first", "Auto"),
            line(ACTS_ROW, "Ask first", "Auto"),
        ]);
        merge_chat_rows(&mut same);
        assert_eq!(
            same.chats,
            vec![
                line("General, Weekly", "Ask first", "Auto"),
                line(ACTS_ROW, "Ask first", "Auto")
            ],
            "up to three chats are named"
        );
        let mut many = item(
            ["A", "B", "C", "D"]
                .map(|t| line(t, "Ask first", "Auto"))
                .to_vec(),
        );
        merge_chat_rows(&mut many);
        assert_eq!(
            many.chats,
            vec![line(&format!("{CHATS_ROW} (4 chats)"), "Ask first", "Auto")]
        );
        let mut one = item(vec![line("General", "Ask first", "Auto")]);
        merge_chat_rows(&mut one);
        assert_eq!(one.chats, vec![line("General", "Ask first", "Auto")]);
        let mut differ = item(vec![
            line("General", "Ask first", "Auto"),
            line("Weekly", "Auto", "Plan"),
        ]);
        merge_chat_rows(&mut differ);
        assert_eq!(differ.chats.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_move_changes_the_agents_folder_after_one_read_and_goes_back_with_undo() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let area = tempfile::tempdir().unwrap();
        let to = area.path().join("moved");
        std::fs::create_dir_all(&to).unwrap();
        let to = std::fs::canonicalize(&to)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let scope = ProjectId(redagro(&host).await.agent("redagro-cmo").unwrap().scope);
        let ask = |path: &str| Ask {
            agent: "redagro-cmo".into(),
            project: "redagro".into(),
            want: Want::Folder { to: path.into() },
        };

        let first = host.engine.workspace_dir(&scope).unwrap();
        let first = first.to_string_lossy().into_owned();
        let stays = AgentsError::FolderStays {
            agent: "redagro-cmo".into(),
            now: first.clone(),
        };
        let refused = host
            .resolve_permissions(&alfred(), &[ask(&dirs_home())])
            .await;
        assert_eq!(refused.err(), Some(stays.clone()));

        let resolved = host
            .resolve_permissions(&alfred(), &[ask(&to)])
            .await
            .unwrap();
        assert_eq!(resolved.changes.len(), 1);
        assert_eq!(resolved.items[0].chats[0].title, "Folder");
        assert_eq!(resolved.items[0].chats[0].after, to);
        assert_eq!(
            host.own_folder(&scope).unwrap(),
            None,
            "reading changes nothing"
        );

        let applied = host
            .apply_permissions(&alfred(), resolved.changes, Vec::new())
            .await
            .unwrap();
        assert_eq!(applied.changed.len(), 1);
        assert_eq!(
            host.own_folder(&scope).unwrap().as_deref(),
            Some(to.as_str())
        );

        let undo = applied.changed[0].reversed();
        host.apply_permissions(&alfred(), vec![undo], Vec::new())
            .await
            .unwrap();
        assert_eq!(host.own_folder(&scope).unwrap(), None);
        let refused = host
            .resolve_permissions(&alfred(), &[ask(&dirs_home())])
            .await;
        assert_eq!(refused.err(), Some(stays.clone()), "after Undo");
        assert!(stays
            .to_string()
            .ends_with(&format!("redagro-cmo works in {first}")));
    }

    fn move_to(path: &str) -> Ask {
        Ask {
            agent: "redagro-cmo".into(),
            project: "redagro".into(),
            want: Want::Folder { to: path.into() },
        }
    }

    /// A folder that does not exist yet is marked on the card and made only when the person
    /// allows. Undo moves the agent back and leaves the folder.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_move_to_a_new_folder_makes_it_when_allowed_and_undo_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let area = tempfile::tempdir().unwrap();
        let fresh = std::fs::canonicalize(area.path()).unwrap().join("fresh");
        let to = fresh.to_string_lossy().into_owned();
        let scope = ProjectId(redagro(&host).await.agent("redagro-cmo").unwrap().scope);

        let resolved = host
            .resolve_permissions(&alfred(), &[move_to(&to)])
            .await
            .unwrap();
        assert_eq!(resolved.items[0].note.as_deref(), Some(NEW_FOLDER));
        assert_eq!(resolved.items[0].chats[0].after, to);
        assert!(
            !fresh.exists(),
            "reading makes nothing, so Not now makes nothing"
        );
        assert_eq!(host.own_folder(&scope).unwrap(), None);

        let applied = host
            .apply_permissions(&alfred(), resolved.changes, Vec::new())
            .await
            .unwrap();
        assert_eq!(applied.changed.len(), 1, "{:?}", applied.left);
        assert!(fresh.is_dir(), "Allow makes the folder");
        assert_eq!(
            host.own_folder(&scope).unwrap().as_deref(),
            Some(to.as_str())
        );

        let back = applied.changed[0].reversed();
        host.apply_permissions(&alfred(), vec![back], Vec::new())
            .await
            .unwrap();
        assert_eq!(host.own_folder(&scope).unwrap(), None);
        assert!(fresh.is_dir(), "Undo never deletes a folder");

        let again = host
            .resolve_permissions(&alfred(), &[move_to(&to)])
            .await
            .unwrap();
        assert_eq!(again.items[0].note, None, "it exists now: not a new folder");
    }

    /// Only the last part may be new, and the whole path passes the rules that an existing folder
    /// does: through a link too, and again when the person allows.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_folder_needs_a_parent_and_the_same_rules_as_one_that_exists() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let home = std::path::PathBuf::from(dirs_home());
        let under = tempfile::Builder::new()
            .prefix("ark-new-folder-test-")
            .tempdir_in(&home)
            .unwrap();
        let hidden = under.path().join(".attic");
        std::fs::create_dir(&hidden).unwrap();
        let link = under.path().join("link");
        std::os::unix::fs::symlink(&hidden, &link).unwrap();
        let dangling = under.path().join("dangling");
        std::os::unix::fs::symlink(under.path().join("nowhere"), &dangling).unwrap();
        let text = |p: std::path::PathBuf| p.to_string_lossy().into_owned();

        for refused in [
            under.path().join("missing").join("new"),
            link.join("new"),
            hidden.join("new"),
            under.path().join(".new"),
            dangling.clone(),
            under.path().join("a").join("..").join("new"),
        ] {
            let shown = text(refused.clone());
            assert!(
                matches!(
                    host.resolve_permissions(&alfred(), &[move_to(&shown)])
                        .await
                        .err(),
                    Some(AgentsError::FolderStays { .. })
                ),
                "{shown}"
            );
        }
        assert!(!hidden.join("new").exists());
        assert!(!under.path().join("missing").exists());

        let fresh = under.path().join("fresh");
        let resolved = host
            .resolve_permissions(&alfred(), &[move_to(&text(fresh.clone()))])
            .await
            .unwrap();
        // The parent becomes a link to a hidden folder before the person allows.
        let parent = under.path().join("parent");
        std::fs::create_dir(&parent).unwrap();
        let later = text(parent.join("later"));
        let resolved_later = host
            .resolve_permissions(&alfred(), &[move_to(&later)])
            .await
            .unwrap();
        std::fs::remove_dir(&parent).unwrap();
        std::os::unix::fs::symlink(&hidden, &parent).unwrap();
        let applied = host
            .apply_permissions(&alfred(), resolved_later.changes, Vec::new())
            .await
            .unwrap();
        assert!(applied.changed.is_empty());
        assert_eq!(applied.left, vec![AgentsError::Folder]);
        assert!(
            !hidden.join("later").exists(),
            "nothing was made in the hidden folder"
        );

        let applied = host
            .apply_permissions(&alfred(), resolved.changes, Vec::new())
            .await
            .unwrap();
        assert_eq!(applied.changed.len(), 1, "{:?}", applied.left);
        assert!(fresh.is_dir());
    }

    /// A new folder is inside the work root when the runtime has one, as an existing one is.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_folder_outside_the_work_root_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let root = tempfile::tempdir().unwrap();
        host.engine.set_work_root(root.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside = std::fs::canonicalize(outside.path()).unwrap().join("fresh");
        assert!(matches!(
            host.resolve_permissions(&alfred(), &[move_to(&outside.to_string_lossy())])
                .await
                .err(),
            Some(AgentsError::FolderStays { .. })
        ));
        let inside = std::fs::canonicalize(root.path()).unwrap().join("fresh");
        let resolved = host
            .resolve_permissions(&alfred(), &[move_to(&inside.to_string_lossy())])
            .await
            .unwrap();
        assert_eq!(resolved.items[0].note.as_deref(), Some(NEW_FOLDER));
        assert!(!outside.exists() && !inside.exists());
    }

    /// A folder made where a part of its path had become a link, after the rules were read, is
    /// removed and the move refused: to a hidden folder, and to another folder the rules allow.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_made_through_a_link_swapped_in_after_the_check_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let home = std::path::PathBuf::from(dirs_home());
        let under = tempfile::Builder::new()
            .prefix("ark-made-folder-test-")
            .tempdir_in(&home)
            .unwrap();
        let under_path = std::fs::canonicalize(under.path()).unwrap();
        let hidden = under_path.join(".attic");
        let other = under_path.join("other");
        for (name, elsewhere) in [("to-hidden", &hidden), ("to-other", &other)] {
            std::fs::create_dir(elsewhere).unwrap();
            let checked = under_path.join(name).join("later");
            let target = ark_interact::team::Target {
                dir: checked.clone(),
                new: true,
            };
            // The parent was a plain folder at the check; it is a link when the folder is made.
            std::os::unix::fs::symlink(elsewhere, under_path.join(name)).unwrap();
            std::fs::create_dir(&checked).unwrap();
            assert_eq!(
                host.keep_made(&checked.to_string_lossy(), &target),
                Err(AgentsError::Folder),
                "{name}"
            );
            assert!(
                !elsewhere.join("later").exists(),
                "{name}: the folder made there is gone"
            );
            std::fs::remove_dir(elsewhere).unwrap();
        }
    }

    /// The person's agents `alfred` (project `test`) and `redagro-cmo` (project `redagro`), the
    /// person asked alfred to start work that waits for the person's answer in `redagro`, and
    /// the stand-in of that work is open here.
    async fn waiting_work(dir: &std::path::Path) -> (Arc<Host>, Orchestrator, String) {
        let host = host_with(dir, starts_work_in_redagro()).await;
        project_call(&host, "spawn_agent", json!({"spec":{"name":"alfred"}})).await;
        host.call("switch_project", json!({"name":"redagro"}))
            .await
            .unwrap();
        project_call(
            &host,
            "spawn_agent",
            json!({"spec":{"name":"redagro-cmo","allow_mutate":true}}),
        )
        .await;
        host.call("switch_project", json!({"name":"test"}))
            .await
            .unwrap();
        let here = host
            .siblings
            .project_orchestrator(&host.project_named("test").unwrap().id)
            .unwrap();
        project_call(
            &host,
            "submit_task",
            json!({"agent":"alfred","request_id":"w1","task":{"objective":"zzstart zzwait ask the cmo"}}),
        )
        .await;
        let there = redagro(&host).await;
        for _ in 0..500 {
            let asking = there.tasks().iter().any(|t| {
                t.objective == "zzwait report"
                    && !t.state.is_final()
                    && t.question.as_ref().is_some()
            });
            if asking {
                let stand_in = here
                    .tasks()
                    .into_iter()
                    .find(|t| t.elsewhere.is_some())
                    .expect("a task here stands for the work");
                return (host, here, stand_in.id);
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the work never asked: {:?}", there.tasks());
    }

    async fn until(what: &str, seen: impl Fn() -> String, check: impl Fn() -> bool) {
        for _ in 0..500 {
            if check() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("never happened: {what}: {}", seen());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_the_stand_in_stops_the_work_in_the_other_project() {
        let dir = tempfile::tempdir().unwrap();
        let (host, here, stand_in) = waiting_work(dir.path()).await;
        here.cancel(&stand_in).unwrap();
        let there = redagro(&host).await;
        until(
            "the work there stopped",
            || format!("{:?} / {:?}", there.tasks(), here.tasks()),
            || {
                there
                    .tasks()
                    .iter()
                    .any(|t| t.objective == "zzwait report" && t.state == TaskState::Cancelled)
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_resume_with_no_task_kept_sends_the_same_request_and_finds_the_same_task() {
        let dir = tempfile::tempdir().unwrap();
        let (host, here, stand_in) = waiting_work(dir.path()).await;
        let there = redagro(&host).await;
        let sent = there
            .tasks()
            .into_iter()
            .find(|t| t.objective == "zzwait report")
            .unwrap();
        let key = sent.handoff_key.clone().unwrap();
        let request = key.rsplit('/').next().unwrap().to_string();
        let kept = ProjectHanded {
            project: host.project_named("test").unwrap().id.to_string(),
            stand_in: stand_in.clone(),
            to_project: host.project_named("redagro").unwrap().id.to_string(),
            to_agent: "redagro-cmo".into(),
            request,
            objective: "zzwait report".into(),
            context: String::new(),
            task: String::new(),
            done: false,
        };
        host.keep_project_handoff(&kept).unwrap();
        host.resume_project_handoffs();
        until(
            "the record names the task",
            || format!("{:?}", there.tasks()),
            || {
                host.engine
                    .store
                    .list_records(PROJECT_HANDOFF, None)
                    .unwrap()
                    .into_iter()
                    .filter_map(|v| serde_json::from_value::<ProjectHanded>(v).ok())
                    .any(|h| h.stand_in == stand_in && h.task == sent.id)
            },
        )
        .await;
        let made = there
            .tasks()
            .iter()
            .filter(|t| t.objective == "zzwait report")
            .count();
        assert_eq!(made, 1, "the same request made a second task");
        assert!(here.task(&stand_in).is_some_and(|t| !t.state.is_final()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn work_that_cannot_be_followed_ends_its_stand_in_and_names_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let (host, here, stand_in) = waiting_work(dir.path()).await;
        let project = host.project_named("test").unwrap().id.to_string();
        let lost = ProjectHanded {
            project,
            stand_in: stand_in.clone(),
            to_project: "no-such-project".into(),
            to_agent: "redagro-cmo".into(),
            request: "r".into(),
            objective: "zzwait report".into(),
            context: String::new(),
            task: "t-gone".into(),
            done: false,
        };
        host.keep_project_handoff(&lost).unwrap();
        host.resume_project_handoffs();
        until(
            "the stand-in ended",
            || format!("{:?}", here.tasks()),
            || {
                here.task(&stand_in)
                    .is_some_and(|t| t.state == TaskState::Failed)
            },
        )
        .await;
        let error = here.task(&stand_in).unwrap().error.unwrap_or_default();
        assert!(error.contains("redagro-cmo did not finish"), "{error}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_that_exists_only_in_a_mirror_project_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let host = two_projects(dir.path()).await;
        let far = ark_interact::held::mirror_project(
            &host.engine,
            ark_interact::held::MirrorProject {
                runtime: "far-runtime".into(),
                remote: "far-project".into(),
                name: "far".into(),
                ..Default::default()
            },
        )
        .unwrap();
        host.siblings
            .project_orchestrator(&far.id)
            .unwrap()
            .spawn(AgentSpec::new("ghost"))
            .await
            .unwrap();
        assert!(ark_interact::held::is_mirror(&host.engine, far.id.as_str()));
        assert_eq!(
            host.agent_in(&named("ghost", &far.name)).err(),
            Some(AgentsError::NoSuchAgent)
        );
        assert!(host.agent_in(&named("redagro-cmo", "redagro")).is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_named_with_in_is_found_at_the_split_that_fits() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path()).await;
        host.call("switch_project", json!({"name":"Ops in Paris"}))
            .await
            .unwrap();
        project_call(&host, "spawn_agent", json!({"spec":{"name":"bot"}})).await;
        let split = Named::parse("bot in Ops in Paris").unwrap();
        assert_eq!(
            (split.agent.as_str(), split.project.as_str()),
            ("bot in Ops", "Paris")
        );
        assert_eq!(host.agent_in(&split).unwrap().agent.name, "bot");
    }
}
