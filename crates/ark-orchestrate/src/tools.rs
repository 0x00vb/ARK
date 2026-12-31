//! The tools an agent uses to work with other agents. Built for one agent and one task, so
//! every call knows who is asking and from which task:
//!
//! - `agents.delegate(to, objective, context, artifacts, wait)`: create a task for a
//!   permitted agent. With `wait` (the default) the call returns the result; several
//!   delegations in one reply run in parallel.
//! - `agents.wait(tasks)`: wait for tasks delegated with `wait: false`.
//! - `agents.message(to, text)`: a short note to a permitted agent, delivered into its running
//!   task or kept for its next one.
//!
//! The person's own conversation gets [`ChatTools`] instead: create an agent, hand any agent a
//! task, wait for tasks, have an agent run a task at set times. So the person asks in words and
//! the chat decides what becomes a task. With [`BoardTools`] it also reads and plans the
//! project's board (`board.list`, `board.add`, `board.update`, `board.write`); a task handed off with `item`
//! moves that item (see [`crate::board`]).
//!
//! The calls are ordinary actions: each becomes an invocation in the delegating agent's
//! store and an evidence card in its context, so a delegation is traced like any tool call
//! and its result is cited like any evidence.

use std::sync::{Arc, Weak};

use ark_core::{ActionDescriptor, RiskTier};
use ark_runtime::Distiller;
use ark_tools::{ActionOutput, Adapter, AdapterError, RunCtx};
use serde_json::{json, Value};

use crate::board::{self, WorkChange, WorkItem, WorkState};
use crate::group::{self, Candidate, Request};
use crate::orchestrator::{valid_name, Inner};
use crate::persons_agents::{
    AgentsError, Ask, Asker, Change, Fixed, Lowering, Named, NewAgent, PersonsAgents, Want,
    AGENTS_LISTED,
};
use crate::record::{AgentState, TaskRecord};
use crate::spec::{AgentSpec, StartedBy, TaskSpec};
use crate::Orchestrator;

pub const DELEGATE: &str = "agents.delegate";
pub const WAIT: &str = "agents.wait";
pub const MESSAGE: &str = "agents.message";
pub const CREATE: &str = "agents.create";
/// Set the person's rules for "ARK chooses".
pub const PREFER: &str = "agents.prefer";
pub const ROLE_SET: &str = "role.set";
pub const GROUPS_SET: &str = "groups.set";
pub const WORK_LATER: &str = "work.later";
pub const START: &str = "agents.start";
pub const OPEN_CHAT: &str = "agents.open_chat";
pub const AGENTS_LIST: &str = "agents.list";
pub const AGENTS_USAGE: &str = "agents.usage";
pub const AGENTS_PERMISSIONS: &str = "agents.permissions";
pub const AGENTS_MOVE: &str = "agents.move";
pub const SCHEDULE: &str = "agents.schedule";
pub const UNSCHEDULE: &str = "agents.unschedule";
pub const BOARD_LIST: &str = "board.list";
pub const BOARD_ADD: &str = "board.add";
pub const BOARD_UPDATE: &str = "board.update";
pub const BOARD_WRITE: &str = "board.write";
/// How much of a board's page the list of boards shows; the board named in full shows it all.
const PAGE_LISTED: usize = 600;

/// Who the person's conversation is on the board.
pub const CHAT: &str = "chat";

/// Open items `board.list` returns at most; each board's Done shows the latest few.
pub const BOARD_LISTED: usize = 40;
const DONE_LISTED: usize = 5;

/// Characters of a delegated task's result in the delegator's evidence card. The full result
/// stays in the invocation (`get_evidence`).
pub const RESULT_CHARS: usize = 2400;

/// `role.set`: the agent's standing instructions, as its person gives them in chat. Registered
/// only for a task the person typed (ADR 0116). It never touches `AgentSpec::role`.
pub(crate) struct RoleTools {
    pub orch: Weak<Inner>,
    pub agent: String,
    pub task: String,
}

#[async_trait::async_trait]
impl Adapter for RoleTools {
    fn name(&self) -> &str {
        "role"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            ROLE_SET,
            "Set your standing instructions, kept for every later message: who you are or how you must always work, as the person just stated it. Pass the full text (merge any earlier text you keep); empty text clears it. Use it only when the person's own message says who you are or how you always work, never for a one-off request, and call it before any other tool. Then answer in one short line that you will.",
            // It changes only this agent's own instructions, from the person's own words (the
            // first call of the turn), so it never asks: the owner chose no card (ADR 0116).
            RiskTier::Observe,
        )
        .volatile()
        .ends_with_short_reply()
        .with_input_schema(json!({
            "type": "object",
            "required": ["instructions"],
            "properties": {
                "instructions": { "type": "string", "maxLength": crate::spec::STANDING_MAX_CHARS }
            }
        }))]
    }

    async fn run(
        &self,
        action: &str,
        input: Value,
        _ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        // `text` is read as the instructions too: a live model's first try (ADR 0136).
        let text = input
            .get("instructions")
            .or_else(|| input.get("text"))
            .and_then(Value::as_str)
            .ok_or_else(|| AdapterError::bad_input(action, "instructions is text"))?;
        if text.trim().chars().count() > crate::spec::STANDING_MAX_CHARS {
            return Err(AdapterError::bad_input(
                action,
                format!(
                    "instructions: at most {} characters",
                    crate::spec::STANDING_MAX_CHARS
                ),
            ));
        }
        let orch = self
            .orch
            .upgrade()
            .ok_or_else(|| AdapterError::Tool("the orchestrator is gone".into()))?;
        if orch.read_before(&self.task, ROLE_SET) {
            return Err(AdapterError::Tool(
                "Set your role only from the person's own message, before reading anything else."
                    .into(),
            ));
        }
        let stored = orch
            .set_standing(&self.agent, text)
            .map_err(|e| AdapterError::Tool(e.to_string()))?;
        let said = if stored.is_empty() {
            "Standing instructions cleared from the person's next message.".to_string()
        } else {
            format!(
                "Standing instructions kept from the person's next message (this turn keeps its prompt): {}",
                crate::brief::clip(&stored, 300)
            )
        };
        Ok(ActionOutput::json(json!({ "result": said })))
    }
}

/// `groups.set`: a group of agents with shared rules, as its person asks for it in chat.
/// Registered only for a task the person typed (ADR 0117), like `role.set`.
pub(crate) struct GroupTools {
    pub orch: Weak<Inner>,
    pub agent: String,
    pub task: String,
}

impl GroupTools {
    fn request(input: &Value) -> Result<Request, String> {
        let text = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let name = text(input, "name");
        if name.is_empty() || name.chars().count() > group::NAME_CHARS {
            return Err(format!("name: 1 to {} characters", group::NAME_CHARS));
        }
        let rules: Option<Vec<String>> = match input.get("rules") {
            None => None,
            Some(v) => Some(
                v.as_array()
                    .ok_or("rules is a list of texts")?
                    .iter()
                    .map(|r| r.as_str().map(|r| r.trim().to_string()))
                    .collect::<Option<_>>()
                    .ok_or("rules is a list of texts")?,
            ),
        };
        if rules.as_ref().is_some_and(|rules| {
            rules.len() > group::MAX_RULES
                || rules
                    .iter()
                    .any(|r| r.is_empty() || r.chars().count() > group::RULE_CHARS)
        }) {
            return Err(format!(
                "rules: at most {} rules of 1 to {} characters",
                group::MAX_RULES,
                group::RULE_CHARS
            ));
        }
        let listed = input
            .get("members")
            .and_then(Value::as_array)
            .ok_or("members is a list")?;
        if !(1..=8).contains(&listed.len()) {
            return Err("members: 1 to 8 agents".into());
        }
        let mut members: Vec<Candidate> = Vec::new();
        for m in listed {
            let name = text(m, "name").to_lowercase().replace(' ', "-");
            if name.contains('/') {
                return Err(format!("`{name}`: only agents of this folder can join"));
            }
            if !valid_name(&name) {
                return Err(format!("`{name}` is not a valid agent name"));
            }
            if members.iter().any(|c| c.name == name) {
                return Err(format!("`{name}` is listed twice"));
            }
            let role = text(m, "role");
            let personality = text(m, "personality");
            if role.chars().count() > 500
                || personality.chars().count() > crate::spec::STANDING_MAX_CHARS
            {
                return Err(format!(
                    "role: at most 500 characters; personality: at most {}",
                    crate::spec::STANDING_MAX_CHARS
                ));
            }
            members.push(Candidate {
                name,
                role,
                personality,
                selection: crate::execution::ExecutionSelection::parse(m)
                    .map_err(|e| e.to_string())?,
            });
        }
        Ok(Request {
            name,
            rules,
            members,
        })
    }
}

#[async_trait::async_trait]
impl Adapter for GroupTools {
    fn name(&self) -> &str {
        "groups"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            GROUPS_SET,
            "Make or update a group of agents with rules they all follow, as the person just asked: a team they want (an editor and a researcher, say). The same group name updates that group: pass the full list of rules to change them (omit to keep them); listed members are added, others stay. New names become agents with their own role and personality; names of existing agents join and keep theirs. Members may message each other. Use it only when the person's own message asks for a group or team, never for a one-off request, and call it before any other tool. Then say in one line who is in it.",
            RiskTier::Observe,
        )
        .volatile()
        .ends_with_short_reply()
        .with_input_schema(json!({
            "type": "object",
            "required": ["name", "members"],
            "properties": {
                "name": { "type": "string", "maxLength": group::NAME_CHARS },
                "rules": {
                    "type": "array",
                    "maxItems": group::MAX_RULES,
                    "items": { "type": "string", "maxLength": group::RULE_CHARS },
                    "description": "the full list of what every member always follows, from the person's words; replaces the current list"
                },
                "members": {
                    "type": "array", "minItems": 1, "maxItems": 8,
                    "items": {
                        "type": "object", "required": ["name"],
                        "properties": {
                            "name": { "type": "string", "description": "short lowercase name" },
                            "role": { "type": "string", "maxLength": 500, "description": "one line; required for a new agent" },
                            "personality": { "type": "string", "maxLength": crate::spec::STANDING_MAX_CHARS, "description": "who it is and how it works, in the person's words; new agents only" },
                            "model": { "type": "string", "description": "provider:model; omitted inherits this turn; new agents only" }
                        }
                    }
                }
            }
        }))]
    }

    async fn run(
        &self,
        action: &str,
        input: Value,
        _ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let request = Self::request(&input).map_err(|e| AdapterError::bad_input(action, e))?;
        let orch = self
            .orch
            .upgrade()
            .ok_or_else(|| AdapterError::Tool("the orchestrator is gone".into()))?;
        if orch.read_before(&self.task, GROUPS_SET) {
            return Err(AdapterError::Tool(
                "Make a group only from the person's own message, before reading anything else."
                    .into(),
            ));
        }
        let outcome = orch
            .set_group(&self.agent, &self.task, request)
            .await
            .map_err(|e| AdapterError::Tool(e.to_string()))?;
        Ok(ActionOutput::json(
            serde_json::to_value(outcome).map_err(|e| AdapterError::Tool(e.to_string()))?,
        ))
    }
}

/// The `title` a hand-off may give its card.
fn title_property() -> Value {
    json!({ "type": "string", "description": "up to 80 characters: what is done when it is done, in the person's language" })
}

/// `work.later`: hand the turn's own work to the background and answer later in the same chat
/// (ADR 0118). Registered only for a chat turn: the person's or a group chat's.
pub(crate) struct LaterTools {
    pub orch: Weak<Inner>,
    pub agent: String,
    pub task: String,
}

#[async_trait::async_trait]
impl Adapter for LaterTools {
    fn name(&self) -> &str {
        "work"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            WORK_LATER,
            "Hand your own work to the background when answering needs more than a few quick steps (research, a long read, a build). Write a self-contained brief: the work does not see this chat. It runs as you, and its answer arrives in this chat by itself as your next message. Call it once, then reply to the person in one short line that you will look into it, and stop. Never use it for a question you can answer now.",
            RiskTier::Observe,
        )
        .volatile()
        .ends_with_short_reply()
        .with_input_schema(json!({
            "type": "object",
            "required": ["brief"],
            "properties": {
                "brief": { "type": "string", "maxLength": 8000, "description": "what to find out or do, with everything it needs" },
                "title": title_property()
            }
        }))]
    }

    async fn run(
        &self,
        action: &str,
        input: Value,
        _ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let brief = input
            .get("brief")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if brief.is_empty() || brief.chars().count() > 8000 {
            return Err(AdapterError::bad_input(
                action,
                "brief: 1 to 8000 characters",
            ));
        }
        let orch = self
            .orch
            .upgrade()
            .ok_or_else(|| AdapterError::Tool("the orchestrator is gone".into()))?;
        let already = orch
            .work_later(
                &self.agent,
                &self.task,
                brief,
                input.get("title").and_then(Value::as_str).unwrap_or(""),
            )
            .await
            .map_err(|e| AdapterError::Tool(e.to_string()))?;
        Ok(ActionOutput::json(json!({
            "started": true,
            "already": already,
            "note": "Its answer will arrive in this chat as your next message. Tell the person in one short line that you will look into it, and stop."
        })))
    }
}

fn prefer_action() -> ActionDescriptor {
    let models = json!({ "type": "array", "items": { "type": "string" } });
    ActionDescriptor::new(
        PREFER,
        "keep the person's rule for which models \"ARK chooses\" uses; only when they ask",
        RiskTier::Mutate,
    )
    // The rules can let ARK pay per use, so no Auto or earlier yes changes them.
    .person_only()
    .with_input_schema(json!({
        "type": "object",
        "properties": {
            "plan": models, "build": models, "review": models, "simple": models,
            "never": models,
            "paid": { "type": "array", "items": { "type": "string" }, "description": "providers it may pay per use" },
            "undo": { "type": "boolean", "description": "put back the rules before the last change" }
        },
        "additionalProperties": false
    }))
}

pub(crate) struct AgentTools {
    pub orch: Weak<Inner>,
    pub agent: String,
    pub task: String,
    /// Agents it may delegate to: (name, role).
    pub delegates: Vec<(String, String)>,
    /// Agents it may message or start: (name, title).
    pub contacts: Vec<(String, String)>,
    pub can_create: bool,
    /// On a chat turn: the schedule tools it may have, and whether the chat is in Auto
    /// (ADR 0120).
    pub schedule: Option<ScheduleOffer>,
    /// Colleagues it starts continue its chat when they finish (ADR 0126).
    pub comes_back: bool,
    /// It may open a chat of its own on another model, whose result comes back here
    /// (ADR 0152).
    pub opens_chat: bool,
    /// On the person's own chat turn: the person's agents in every project (ADR 0175).
    pub lists_agents: Option<Arc<dyn PersonsAgents>>,
    /// On the person's own chat turn: change the person's agents, asking the person (ADR 0175).
    pub manages_agents: Option<Arc<dyn PersonsAgents>>,
    /// On the person's own chat turn: move one of the person's agents to another folder, asking
    /// the person (ADR 0175).
    pub moves_agents: Option<Arc<dyn PersonsAgents>>,
    /// On the person's own chat turn: create, start and message agents of other projects, by
    /// `agent in project` (ADR 0175).
    pub reaches_agents: Option<Arc<dyn PersonsAgents>>,
}

/// The changes a model asked `agents.permissions` for. A folder is moved with `agents.move`.
fn asked_changes(input: &Value) -> std::result::Result<Vec<Ask>, String> {
    let asks: Vec<Ask> = serde_json::from_value(input["changes"].clone())
        .map_err(|e| format!("invalid input for `{AGENTS_PERMISSIONS}`: {e}"))?;
    if asks.is_empty() || asks.len() > ark_core::ITEMS_MAX {
        return Err(format!(
            "invalid input for `{AGENTS_PERMISSIONS}`: name 1 to {} changes",
            ark_core::ITEMS_MAX
        ));
    }
    if asks.iter().any(|a| matches!(a.want, Want::Folder { .. })) {
        return Err(format!(
            "invalid input for `{AGENTS_PERMISSIONS}`: a folder is changed with `{AGENTS_MOVE}`"
        ));
    }
    Ok(asks)
}

/// The move a model asked `agents.move` for: the agent, its project and the folder's full path.
fn asked_move(input: &Value) -> std::result::Result<Ask, String> {
    let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let (agent, project, folder) = (text("agent"), text("project"), text("folder"));
    if agent.is_empty() || project.is_empty() || folder.is_empty() {
        return Err(format!(
            "invalid input for `{AGENTS_MOVE}`: name the agent, its project and the folder's full path"
        ));
    }
    Ok(Ask {
        agent: agent.to_string(),
        project: project.to_string(),
        want: Want::Folder {
            to: folder.to_string(),
        },
    })
}

/// Whether every change of a call is of the kind the action makes: a folder for `agents.move`,
/// anything else for `agents.permissions`.
fn changes_fit(action: &str, changes: &[Change]) -> bool {
    changes
        .iter()
        .all(|c| matches!(c.what, Fixed::Folder { .. }) == (action == AGENTS_MOVE))
}

/// The schedule tools a chat turn of a named agent has.
#[derive(Clone, Copy)]
pub(crate) struct ScheduleOffer {
    pub schedule: bool,
    pub unschedule: bool,
    pub auto: bool,
}

impl AgentTools {
    fn not_handed(&self, to: &str, objective: &str, why: impl std::fmt::Display) -> AdapterError {
        let agents = self.orch.upgrade().map(|orch| orch.titles());
        not_handed(&called(to, agents.unwrap_or_default()), objective, why)
    }

    /// `agents.start`. Every failure here is before the work is handed over.
    async fn start(&self, orch: &Arc<Inner>, input: &Value) -> ark_tools::Result<ActionOutput> {
        let action = START;
        let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
        if s("objective").is_empty()
            || s("objective").chars().count() > 8000
            || s("context").chars().count() > 16000
        {
            return Err(AdapterError::bad_input(
                action,
                "objective: 1 to 8000 characters; context: at most 16000 characters",
            ));
        }
        let reach = reach_of(orch, s("to"));
        let (to_name, only_here) = match &reach {
            Reach::Elsewhere(_) => (s("to").to_string(), false),
            Reach::Here(name) => (name.clone(), true),
            Reach::Plain(name) => (name.clone(), false),
        };
        let named = match reach {
            Reach::Elsewhere(named) => Some(named),
            Reach::Here(_) | Reach::Plain(_) => None,
        };
        if let (Some(seam), Some(named)) = (self.reaches_agents.as_ref(), named) {
            let error = |e: AgentsError| AdapterError::Tool(e.to_string());
            if !orch.may_use_persons_agents(&self.task, &self.agent, START) {
                return Err(error(AgentsError::NotPersonTurn));
            }
            let request = blake3::hash(
                &serde_json::to_vec(&(
                    &self.task,
                    &named.agent,
                    &named.project,
                    s("objective"),
                    s("context"),
                ))
                .map_err(|e| AdapterError::Tool(e.to_string()))?,
            )
            .to_hex();
            let label = format!("{} in {}", named.agent, named.project);
            let (stand_in, created) = orch
                .open_stand_in(
                    &self.agent,
                    &self.task,
                    label.clone(),
                    named.project.clone(),
                    &TaskSpec::new(s("objective"))
                        .context(s("context"))
                        .title(s("title")),
                )
                .await
                .map_err(|e| AdapterError::Tool(e.to_string()))?;
            if created {
                if let Err(refused) = seam
                    .start_in(
                        &self.asker(orch),
                        &named,
                        s("objective"),
                        s("context"),
                        &format!("start:{request}"),
                        &stand_in,
                    )
                    .await
                {
                    orch.fail_stand_in(&stand_in, refused.to_string()).await;
                    return Err(error(refused));
                }
            }
            return Ok(ActionOutput::json(json!({
                "task": stand_in, "agent": label, "independent": true,
                "comes_back": self.comes_back,
            })));
        }
        let to = match orch.agent_named(&self.agent, &self.task, &to_name) {
            Ok(to) => to,
            // A name that matches no agent here may be one on another computer.
            // A name placed in this project is not looked for anywhere else.
            Err(words) if only_here => return Err(AdapterError::bad_input(action, words)),
            Err(words) => match orch.other_named(&self.agent, &self.task, &to_name).await {
                Some(other) => {
                    let id = orch
                        .start_elsewhere(
                            &self.agent,
                            &self.task,
                            &other,
                            TaskSpec::new(s("objective"))
                                .context(s("context"))
                                .title(s("title")),
                        )
                        .await
                        .map_err(|e| AdapterError::Tool(e.to_string()))?;
                    return Ok(ActionOutput::json(json!({
                        "task": id, "agent": other.label(), "independent": true,
                        "comes_back": self.comes_back,
                    })));
                }
                None => {
                    let hint = self.elsewhere_hint(orch, action, &to_name).await;
                    return Err(AdapterError::bad_input(action, hint.unwrap_or(words)));
                }
            },
        };
        let id = orch
            .start_conversation(
                &self.agent,
                &self.task,
                &to,
                TaskSpec::new(s("objective"))
                    .context(s("context"))
                    .title(s("title")),
            )
            .await
            .map_err(|e| AdapterError::Tool(e.to_string()))?;
        Ok(ActionOutput::json(
            json!({ "task": id, "agent": to, "independent": true, "comes_back": self.comes_back }),
        ))
    }

    /// Who asks, for the seam.
    fn asker(&self, orch: &Inner) -> Asker {
        Asker {
            project: orch.project.id.as_str().to_string(),
            agent: self.agent.clone(),
            chat: orch.chat_of_turn(&self.task),
        }
    }

    /// The words for a bare `name` that matched no agent here, when it is an agent of one of the
    /// person's other projects: the one form that reaches it, which asks first (ADR 0175). `None`
    /// when this turn may not reach them, or no agent of another project goes by `name`.
    async fn elsewhere_hint(&self, orch: &Inner, action: &str, name: &str) -> Option<String> {
        let seam = self.reaches_agents.as_ref()?;
        if !orch.may_use_persons_agents(&self.task, &self.agent, action) {
            return None;
        }
        let agents = match seam.list().await {
            Ok(agents) => agents,
            Err(error) => {
                tracing::warn!(%error, "could not look for a bare name among the person's agents");
                return None;
            }
        };
        let others: Vec<_> = agents
            .iter()
            .filter(|a| !orch.is_own_project(&a.project))
            .collect();
        let key =
            |a: &crate::persons_agents::PersonAgent| a.id.clone().unwrap_or_else(|| a.name.clone());
        let keys: Vec<(String, &str)> = others.iter().map(|a| (key(a), a.name.as_str())).collect();
        let pairs: Vec<(&str, &str)> = keys.iter().map(|(k, n)| (k.as_str(), *n)).collect();
        let picked: Vec<&str> = match crate::names::pick(name, &pairs) {
            Ok(one) => vec![one],
            Err(tied) => tied,
        };
        let matched: Vec<_> = others
            .iter()
            .filter(|a| picked.contains(&key(a).as_str()))
            .collect();
        match matched.as_slice() {
            [] => None,
            [one] => Some(format!(
                "`{name}` is in {}: write to: \"{} in {}\"",
                one.project, one.name, one.project
            )),
            many => {
                let each: Vec<String> = many
                    .iter()
                    .map(|a| format!("\"{} in {}\"", a.name, a.project))
                    .collect();
                Some(format!(
                    "`{name}` is in several projects: write to one of {}",
                    each.join(", ")
                ))
            }
        }
    }

    /// What `to` may also be when the person's agents of other projects are reached.
    fn across_note(&self) -> &'static str {
        if self.reaches_agents.is_some() {
            "; an agent of another project as `name in project`, the project as agents.list gives it (work there asks first)"
        } else {
            ""
        }
    }

    fn contact_list(&self) -> String {
        let pairs: Vec<(&str, &str)> = self
            .contacts
            .iter()
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        crate::names::listed(&pairs, |_| true)
    }

    /// Run `f` with the schedule tools of this turn's chat, if it has them.
    fn scheduling<T>(&self, f: impl FnOnce(&Scheduling<'_>, ScheduleOffer) -> T) -> Option<T> {
        let offer = self.schedule?;
        let orch = Orchestrator {
            inner: self.orch.upgrade()?,
        };
        let chat = orch.inner.chat_of_turn(&self.task);
        let view = Scheduling {
            orch: &orch,
            chat: chat.as_deref(),
            zone: None,
            by: Some(&self.agent),
            auto: offer.auto,
            turn: Some(&self.task),
        };
        Some(f(&view, offer))
    }
}

#[async_trait::async_trait]
impl Adapter for AgentTools {
    fn name(&self) -> &str {
        "agents"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        let mut v = Vec::new();
        if self.can_create {
            let mut schema = json!({
                "type": "object", "required": ["name", "role"],
                "properties": {
                    "name": { "type": "string", "description": "short lowercase name" },
                    "role": { "type": "string" },
                    "model": { "type": "string", "description": "provider:model (account allowed), or auto if the person wants ARK to choose; omitted inherits this turn" },
                    "reasoning": { "type": "string", "description": "supported effort; omitted inherits unless model changes" },
                    "work": { "type": "string", "enum": ["plan", "build", "review", "simple", "audit"], "description": "what it mostly does (audit: tests a system for weak points); used when model is auto" },
                    "instructions": { "type": "string", "description": "role instructions only; no conversation transcript" }
                }
            });
            if self.reaches_agents.is_some() {
                schema["properties"]["project"] = json!({ "type": "string", "description": "make it in another of the person's projects, as agents.list names it" });
                schema["properties"]["folder"] = json!({ "type": "string", "description": "the full path of the folder it works in" });
            }
            v.push(ActionDescriptor::new(
                CREATE,
                "create a persistent colleague with inherited permissions; use agents.start for its first brief",
                RiskTier::Observe,
            ).volatile().with_input_schema(schema));
            v.push(prefer_action());
        }
        if self.can_create || !self.contacts.is_empty() {
            let start = ActionDescriptor::new(
            START,
            "start an independent conversation with a colleague",
            RiskTier::Observe,
        ).volatile().with_input_schema(json!({
            "type": "object", "required": ["to", "objective"],
            "properties": {
                "to": { "type": "string", "description": format!("the agent's name: {}; also agents you created{}", self.contact_list(), self.across_note()) },
                "objective": { "type": "string", "maxLength": 8000, "description": if self.comes_back { "self-contained brief; returns immediately; when every colleague you started has finished, their results come back to this chat and you continue" } else { "self-contained brief; returns immediately, no waiting or automatic reply" } },
                "title": title_property(),
                "context": { "type": "string", "maxLength": 16000, "description": "necessary information only; the recipient does not see your transcript" }
            }
        }));
            // Results come back to the chat: a one-line "when they report back" closes the turn
            // (ADR 0126).
            v.push(if self.comes_back {
                start.ends_with_short_reply()
            } else {
                start
            });
        }
        if !self.delegates.is_empty() {
            let names: Vec<&str> = self.delegates.iter().map(|(n, _)| n.as_str()).collect();
            let mut what = "hand a self-contained task to another agent and get its result; independent tasks can be delegated in one reply and run in parallel".to_string();
            let mut to = json!({ "type": "string", "enum": names });
            if names.contains(&self.agent.as_str()) {
                what.push_str(". Split only if two or more parts need nothing from each other, each takes many steps, and no two change the same file. Otherwise do it yourself. Send all parts in one reply; each brief stands alone.");
                to["description"] = json!("Your own name: runs in a new chat of you, in parallel.");
            }
            v.push(
                ActionDescriptor::new(
                    DELEGATE,
                    what,
                    RiskTier::Observe,
                )
                .volatile()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["to", "objective"],
                    "properties": {
                        "to": to,
                        "objective": { "type": "string", "description": "what the agent must achieve" },
                        "title": title_property(),
                        "context": { "type": "string", "description": "only what it needs to know; it does not see your conversation" },
                        "artifacts": { "type": "array", "items": { "type": "string" }, "description": "art:<id> of artifacts it may use" },
                        "wait": { "type": "boolean", "description": "wait for the result (default true); false returns the task id at once" }
                    }
                })),
            );
            v.push(
                ActionDescriptor::new(
                    WAIT,
                    "wait for delegated tasks and get their results",
                    RiskTier::Observe,
                )
                .volatile()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["tasks"],
                    "properties": { "tasks": { "type": "array", "items": { "type": "string" } } }
                })),
            );
        }
        if self.can_create || !self.contacts.is_empty() {
            v.push(
                ActionDescriptor::new(
                    MESSAGE,
                    "send a short note to another agent; to give it work, or to reach one on another computer, use agents.start",
                    RiskTier::Observe,
                )
                .volatile()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["to", "text"],
                    "properties": {
                        "to": { "type": "string", "description": format!("the agent's name: {}{}{}", self.contact_list(), if self.can_create { "; also agents you created" } else { "" }, self.across_note()) },
                        "text": { "type": "string" }
                    }
                })),
            );
        }
        if self.opens_chat {
            v.push(
                ActionDescriptor::new(
                    OPEN_CHAT,
                    "Open a new chat of yourself on another AI, for part of the work. Use it only when the person asked for another model or AI for part of the work, and only the one they named. Pass `model` in the words the person wrote. The brief is self-contained and names files in the folder (for example PLAN.md) instead of pasting them. The chat works on its own and its result comes back to this chat, where you continue. Then reply to the person in one short line and stop. Never use it for a quick question or when no AI was named.",
                    RiskTier::Observe,
                )
                .volatile()
                .ends_with_short_reply()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["model", "title", "brief"],
                    "properties": {
                        "model": { "type": "string", "maxLength": 100, "description": "the AI the person named, in their words" },
                        "title": { "type": "string", "maxLength": 60, "description": "the job in a few words" },
                        "brief": { "type": "string", "maxLength": 8000, "description": "what to do, with everything it needs" }
                    }
                })),
            );
        }
        if self.lists_agents.is_some() {
            v.push(
                ActionDescriptor::new(
                    AGENTS_LIST,
                    "list every agent the person has, in every project and on every computer: its name as the person knows it, its project, folder, model, its chats with their mode (Plan, Ask first or Auto; none when the chat is on another computer), `acts_alone` only on an agent in Auto, its groups, its computer and whether that computer is away; at most 50, most recent first, and `more` says how many were left out. Use these names and words when you tell the person",
                    RiskTier::Observe,
                )
                .volatile(),
            );
            v.push(
                ActionDescriptor::new(
                    AGENTS_USAGE,
                    "how much of each AI plan (Claude, Codex) the person has used on this computer: each window's percent used, when it resets and, in `runs_out`, when it ends if that is before the reset (Unix seconds); and the share of ARK's use by agent (none: chats that ran no task), model and local day. Use outside ARK or on their other computers counts in the percentage, not in the shares",
                    RiskTier::Observe,
                )
                .volatile(),
            );
        }
        if self.manages_agents.is_some() {
            v.push(
                ActionDescriptor::new(
                    AGENTS_PERMISSIONS,
                    "change what the person's agents may do, after the person allows it on one card: an agent's permission, Ask first or Auto (`acts_alone`), holds for its chats, its scheduled work and work from other agents. Only when the person limits it (\"only in this chat\") ask for that chat's mode (`chat_mode`: Plan, Ask first or Auto). Name each agent by the name or id and each project as agents.list gave them, and each chat by its title. Never the agent you are. Of an agent on another computer only a chat from Auto to Ask first can be changed from here; the person asks for any other change there in a chat on that computer. A change applies only if the agent was left as listed",
                    RiskTier::Mutate,
                )
                .person_only()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["changes"],
                    "properties": { "changes": {
                        "type": "array", "minItems": 1, "maxItems": 50,
                        "items": {
                            "type": "object",
                            "required": ["agent", "project", "setting"],
                            "properties": {
                                "agent": { "type": "string" },
                                "project": { "type": "string" },
                                "setting": { "type": "string", "enum": ["chat_mode", "acts_alone"] },
                                "chat": { "type": "string", "description": "the chat's title; for chat_mode" },
                                "to": {
                                    "type": "string",
                                    "enum": ["plan", "manual", "auto"],
                                    "description": "chat_mode: plan, manual (Ask first) or auto. acts_alone: auto or manual (Ask first)"
                                }
                            }
                        }
                    } }
                })),
            );
        }
        if self.moves_agents.is_some() {
            v.push(
                ActionDescriptor::new(
                    AGENTS_MOVE,
                    "move one of the person's agents to another folder on this computer, after the person allows it on one card. Name the agent and its project as agents.list gave them and the folder's full path: a folder that exists, or a new one whose parent exists (the person's yes makes it), with no hidden part (a name starting with a dot) in its path. Once in a turn. Never the agent you are, and not an agent on another computer",
                    RiskTier::Mutate,
                )
                .person_only()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["agent", "project", "folder"],
                    "properties": {
                        "agent": { "type": "string" },
                        "project": { "type": "string" },
                        "folder": { "type": "string", "description": "the full path of the folder it works in from now on" }
                    }
                })),
            );
        }
        v.extend(
            self.scheduling(|view, offer| view.actions(offer.schedule, offer.unschedule))
                .unwrap_or_default(),
        );
        v
    }

    async fn prepare(
        &self,
        action: &str,
        input: Value,
    ) -> std::result::Result<Option<ark_tools::Prepared>, String> {
        let seam = match action {
            AGENTS_PERMISSIONS => self.manages_agents.as_ref(),
            AGENTS_MOVE => self.moves_agents.as_ref(),
            _ => return Ok(None),
        }
        .ok_or_else(|| AdapterError::UnknownAction(action.to_string()).to_string())?;
        let orch = self
            .orch
            .upgrade()
            .ok_or_else(|| AgentsError::Unavailable.to_string())?;
        if !orch.may_use_persons_agents(&self.task, &self.agent, action) {
            return Err(AgentsError::NotPersonTurn.to_string());
        }
        let asks = if action == AGENTS_MOVE {
            if orch.moved_already(&self.task) {
                return Err(AgentsError::OncePerTurn.to_string());
            }
            vec![asked_move(&input)?]
        } else {
            asked_changes(&input)?
        };
        let resolved = seam
            .resolve_permissions(&self.asker(&orch), &asks)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Some(ark_tools::Prepared {
            input: json!({ "changes": resolved.changes, "far": resolved.far }),
            items: resolved.items,
        }))
    }

    async fn run(
        &self,
        action: &str,
        input: Value,
        _ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let orch = self
            .orch
            .upgrade()
            .ok_or_else(|| AdapterError::Tool("the orchestrator is gone".into()))?;
        let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
        match action {
            PREFER if self.can_create => {
                let rules = orch
                    .prefer(&input)
                    .map_err(|e| AdapterError::Tool(e.to_string()))?;
                Ok(ActionOutput::json(json!({ "rules": rules })))
            }
            SCHEDULE | UNSCHEDULE => {
                let offer = self.schedule.filter(|o| {
                    if action == SCHEDULE {
                        o.schedule
                    } else {
                        o.unschedule
                    }
                });
                if offer.is_none() {
                    return Err(AdapterError::UnknownAction(action.to_string()));
                }
                let orch = Orchestrator { inner: orch };
                let chat = orch.inner.chat_of_turn(&self.task);
                Scheduling {
                    orch: &orch,
                    chat: chat.as_deref(),
                    zone: None,
                    by: Some(&self.agent),
                    auto: offer.is_some_and(|o| o.auto),
                    turn: Some(&self.task),
                }
                .run(action, input)
                .await
            }
            CREATE => {
                let name = s("name").to_lowercase().replace(' ', "-");
                if name.len() > 64
                    || s("role").is_empty()
                    || s("role").chars().count() > 500
                    || s("instructions").chars().count() > 16000
                {
                    return Err(AdapterError::bad_input(action, "name: at most 64 bytes; role: 1 to 500 characters; instructions: at most 16000 characters"));
                }
                let selection = crate::execution::ExecutionSelection::parse(&input)
                    .map_err(|e| AdapterError::bad_input(action, e.to_string()))?;
                let elsewhere = input.get("project").is_some() || input.get("folder").is_some();
                if elsewhere && self.reaches_agents.is_none() {
                    return Err(AdapterError::Tool(AgentsError::NotPersonTurn.to_string()));
                }
                if let (Some(seam), true) = (self.reaches_agents.as_ref(), elsewhere) {
                    let error = |e: AgentsError| AdapterError::Tool(e.to_string());
                    if !orch.may_use_persons_agents(&self.task, &self.agent, CREATE) {
                        return Err(error(AgentsError::NotPersonTurn));
                    }
                    let project = match s("project") {
                        "" => orch.project.name.clone(),
                        named => named.to_string(),
                    };
                    let (spec, root) = orch
                        .colleague_elsewhere(
                            &self.agent,
                            &self.task,
                            &name,
                            s("role"),
                            s("instructions"),
                            &selection,
                        )
                        .await
                        .map_err(|e| AdapterError::Tool(e.to_string()))?;
                    let made = seam
                        .create_in(NewAgent {
                            project,
                            folder: Some(s("folder"))
                                .filter(|f| !f.is_empty())
                                .map(str::to_string),
                            spec,
                            task: self.task.clone(),
                            root,
                        })
                        .await
                        .map_err(error)?;
                    return Ok(ActionOutput::json(json!({
                        "agent": made.agent,
                        "project": made.project,
                        "folder": made.folder,
                        "note": "Give it work with agents.start.",
                    })));
                }
                let a = orch
                    .create_colleague(
                        &self.agent,
                        &self.task,
                        &name,
                        s("role"),
                        s("instructions"),
                        selection,
                    )
                    .await
                    .map_err(|e| AdapterError::Tool(e.to_string()))?;
                Ok(ActionOutput::json(
                    json!({ "agent": a.name, "role": a.spec.role, "state": a.state }),
                ))
            }
            AGENTS_LIST => {
                let seam = self
                    .lists_agents
                    .as_ref()
                    .ok_or_else(|| AdapterError::UnknownAction(action.to_string()))?;
                let error = |e: AgentsError| AdapterError::Tool(e.to_string());
                if !orch.is_own_turn_of(&self.task, &self.agent) {
                    return Err(error(AgentsError::NotPersonTurn));
                }
                let mut agents = seam.list().await.map_err(error)?;
                let more = agents.len().saturating_sub(AGENTS_LISTED);
                agents.truncate(AGENTS_LISTED);
                Ok(ActionOutput::json(if more == 0 {
                    json!({ "agents": agents })
                } else {
                    json!({ "agents": agents, "more": more })
                }))
            }
            AGENTS_USAGE => {
                if self.lists_agents.is_none() {
                    return Err(AdapterError::UnknownAction(action.to_string()));
                }
                if !orch.is_own_turn_of(&self.task, &self.agent) {
                    return Err(AdapterError::Tool(AgentsError::NotPersonTurn.to_string()));
                }
                let report = crate::plan_usage::current(&orch.engine.store)
                    .map_err(|e| AdapterError::Tool(e.to_string()))?;
                Ok(ActionOutput::json(json!(report)))
            }
            AGENTS_PERMISSIONS | AGENTS_MOVE => {
                let seam = if action == AGENTS_MOVE {
                    self.moves_agents.as_ref()
                } else {
                    self.manages_agents.as_ref()
                }
                .ok_or_else(|| AdapterError::UnknownAction(action.to_string()))?;
                let error = |e: AgentsError| AdapterError::Tool(e.to_string());
                if !orch.may_use_persons_agents(&self.task, &self.agent, action) {
                    return Err(error(AgentsError::NotPersonTurn));
                }
                if action == AGENTS_MOVE && orch.moved_already(&self.task) {
                    return Err(error(AgentsError::OncePerTurn));
                }
                let changes: Vec<Change> = serde_json::from_value(input["changes"].clone())
                    .map_err(|_| AdapterError::bad_input(action, "the person was not asked"))?;
                let far: Vec<Lowering> = match input.get("far") {
                    Some(far) => serde_json::from_value(far.clone())
                        .map_err(|_| AdapterError::bad_input(action, "the person was not asked"))?,
                    None => Vec::new(),
                };
                if (changes.is_empty() && far.is_empty())
                    || !changes_fit(action, &changes)
                    || (action == AGENTS_MOVE && !far.is_empty())
                {
                    return Err(AdapterError::bad_input(action, "no change was named"));
                }
                let by = self.asker(&orch);
                let applied = seam
                    .apply_permissions(&by, changes, far)
                    .await
                    .map_err(error)?;
                let mut agents: Vec<String> = applied
                    .changed
                    .iter()
                    .map(|c| seam.title_of(&c.project, &c.agent))
                    .collect();
                agents.dedup();
                let far: Vec<Value> = applied
                    .far
                    .iter()
                    .map(|l| {
                        json!({ "agent": l.title, "place": l.place, "chats": l.chats, "not_changed": l.not_changed })
                    })
                    .collect();
                let left: Vec<Value> = applied.left.iter().map(AgentsError::left_json).collect();
                Ok(ActionOutput::json(json!({
                    "change": applied.record,
                    "agents": agents,
                    "far": far,
                    "left": left,
                })))
            }
            OPEN_CHAT => {
                if !self.opens_chat {
                    return Err(AdapterError::UnknownAction(action.to_string()));
                }
                if s("model").is_empty()
                    || s("model").chars().count() > 100
                    || s("title").is_empty()
                    || s("title").chars().count() > 60
                    || s("brief").is_empty()
                    || s("brief").chars().count() > 8000
                {
                    return Err(AdapterError::bad_input(
                        action,
                        "model: 1 to 100 characters; title: 1 to 60; brief: 1 to 8000",
                    ));
                }
                let (model, already) = orch
                    .open_chat(&self.agent, &self.task, s("model"), s("title"), s("brief"))
                    .await
                    .map_err(|e| AdapterError::Tool(e.to_string()))?;
                Ok(ActionOutput::json(json!({
                    "opened": true,
                    "already": already,
                    "model": model.name,
                    "note": "Its result will come back to this chat and you continue then. Tell the person in one short line, and stop."
                })))
            }
            START => self
                .start(&orch, &input)
                .await
                .map_err(|error| self.not_handed(s("to"), s("objective"), error)),
            DELEGATE => {
                let delegates: Vec<String> =
                    self.delegates.iter().map(|(n, _)| n.clone()).collect();
                let refused =
                    |why: &dyn std::fmt::Display| self.not_handed(s("to"), s("objective"), why);
                let to = orch
                    .delegate_named(&self.agent, &delegates, s("to"))
                    .map_err(|e| refused(&e))?;
                let to = to.as_str();
                let artifacts: Vec<String> = input
                    .get("artifacts")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|x| x.trim_start_matches("art:").to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let spec = TaskSpec::new(s("objective"))
                    .context(s("context"))
                    .title(s("title"))
                    .artifacts(artifacts);
                if spec.objective.is_empty() {
                    return Err(refused(&"an objective is required"));
                }
                let wait = input.get("wait").and_then(Value::as_bool).unwrap_or(true);
                let id = orch
                    .delegate(&self.agent, &self.task, to, spec)
                    .map_err(|e| refused(&e))?;
                if !wait {
                    return Ok(ActionOutput::json(
                        json!({ "task": id, "agent": to, "state": "queued" }),
                    ));
                }
                let done = Inner::wait_children(&orch, &self.task, std::slice::from_ref(&id))
                    .await
                    .map_err(|error| AdapterError::Tool(error.to_string()))?;
                Ok(ActionOutput::json(result_json(&done[0])))
            }
            WAIT => {
                let ids: Vec<String> = input
                    .get("tasks")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let mine: Vec<String> = ids
                    .into_iter()
                    .filter(|id| orch.is_child(&self.task, id))
                    .collect();
                if mine.is_empty() {
                    return Err(AdapterError::bad_input(
                        action,
                        "name tasks you delegated from this task",
                    ));
                }
                let done = Inner::wait_children(&orch, &self.task, &mine)
                    .await
                    .map_err(|error| AdapterError::Tool(error.to_string()))?;
                Ok(ActionOutput::json(json!({
                    "tasks": done.iter().map(result_json).collect::<Vec<_>>()
                })))
            }
            MESSAGE => {
                // Words would steer work that does not ask (ADR 0163): new work asks.
                if orch.outside(&self.task) {
                    return Err(AdapterError::bad_input(
                        action,
                        "this work was asked for from outside ARK and sends no messages; use agents.start to ask an agent for work",
                    ));
                }
                let reach = reach_of(&orch, s("to"));
                let (to_name, only_here) = match &reach {
                    Reach::Elsewhere(_) => (s("to").to_string(), false),
                    Reach::Here(name) => (name.clone(), true),
                    Reach::Plain(name) => (name.clone(), false),
                };
                let named = match reach {
                    Reach::Elsewhere(named) => Some(named),
                    Reach::Here(_) | Reach::Plain(_) => None,
                };
                if let (Some(seam), Some(named)) = (self.reaches_agents.as_ref(), named) {
                    let error = |e: AgentsError| AdapterError::Tool(e.to_string());
                    if !orch.may_use_persons_agents(&self.task, &self.agent, MESSAGE) {
                        return Err(error(AgentsError::NotPersonTurn));
                    }
                    let delivered = seam
                        .message_in(&self.asker(&orch), &named, s("text"))
                        .await
                        .map_err(error)?;
                    return Ok(ActionOutput::json(json!({
                        "to": format!("{} in {}", named.agent, named.project),
                        "delivered": if delivered {
                            "into its running task"
                        } else {
                            "kept unread: it reads it only when given work; for it to act now, call agents.start"
                        },
                    })));
                }
                let to = match orch.agent_named(&self.agent, &self.task, &to_name) {
                    Ok(to) => to,
                    // A name placed in this project is not looked for anywhere else.
                    Err(words) if only_here => return Err(AdapterError::bad_input(action, words)),
                    Err(words) => match orch.other_named(&self.agent, &self.task, &to_name).await {
                        Some(other) => {
                            orch.message_elsewhere(&self.agent, &self.task, &other, s("text"))
                                .await
                                .map_err(|e| AdapterError::Tool(e.to_string()))?;
                            return Ok(ActionOutput::json(json!({
                                "to": other.label(),
                                "delivered": format!("sent to {}", other.place),
                            })));
                        }
                        None => {
                            let hint = self.elsewhere_hint(&orch, action, &to_name).await;
                            return Err(AdapterError::bad_input(action, hint.unwrap_or(words)));
                        }
                    },
                };
                let to = to.as_str();
                // Text from a group member that asks would steer a task that does not: work for
                // such an agent goes through `agents.start`, which asks.
                if orch.group_only(&self.agent, to)
                    && orch.acts_alone(to)
                    && !orch.turn_acts_alone(&self.task)
                {
                    return Err(AdapterError::bad_input(
                        action,
                        format!("`{to}` is in Auto for work from other agents; use agents.start to ask it for work"),
                    ));
                }
                // On the person's own turn, a message to an agent with nothing open waits unread
                // while the person waits for the work: the result says how to start it (ADR 0137).
                let idle = orch.idle_on_persons_turn(&self.task, to);
                let delivered = orch
                    .send(&self.agent, to, s("text"), Some(&self.task))
                    .map_err(|e| AdapterError::Tool(e.to_string()))?;
                let kept = if delivered {
                    "into its running task".to_string()
                } else if idle {
                    format!("kept unread: {to} is not working now and reads it only when given work; for it to do this now, call agents.start (it reads this message there)")
                } else {
                    "kept for its next task".to_string()
                };
                Ok(ActionOutput::json(json!({ "to": to, "delivered": kept })))
            }
            other => Err(AdapterError::UnknownAction(other.to_string())),
        }
    }
}

/// Where `to` points.
enum Reach {
    /// A name in another project of the person's.
    Elsewhere(Named),
    /// A name the words place in the asking agent's own project: only this project is asked.
    Here(String),
    /// A plain name: this project, then the person's other computers.
    Plain(String),
}

/// What `to` reaches.
fn reach_of(orch: &Inner, to: &str) -> Reach {
    match Named::splits(to)
        .into_iter()
        .find(|n| orch.is_own_project(&n.project))
    {
        Some(own) => Reach::Here(own.agent),
        None => match Named::parse(to) {
            Some(named) => Reach::Elsewhere(named),
            None => Reach::Plain(to.to_string()),
        },
    }
}

/// The tools of the person's conversation in an app that runs several agents. Built for one
/// turn, so the agents it names are the current ones.
pub(crate) struct ChatTools {
    pub orch: Orchestrator,
    /// The conversation (session id): what it schedules posts each run's result there.
    pub chat: Option<String>,
    /// The person's IANA time zone, when the client said it; else the machine's.
    pub zone: Option<String>,
}

/// Schedules the chat tools' descriptions list; the rest are counted.
const SCHEDULES_LISTED: usize = 10;

impl ChatTools {
    fn roster(&self) -> String {
        roster(&self.orch)
    }

    fn scheduling(&self) -> Scheduling<'_> {
        Scheduling {
            orch: &self.orch,
            chat: self.chat.as_deref(),
            zone: self.zone.as_deref(),
            by: None,
            auto: false,
            turn: None,
        }
    }

    fn live(&self, name: &str) -> bool {
        self.orch
            .agent(name)
            .is_some_and(|a| a.state != AgentState::Terminated)
    }
}

/// Schedules an agent keeps at most.
const AGENT_SCHEDULES: usize = SCHEDULES_LISTED;

/// The least time between two runs of a schedule an agent sets up from a chat.
const MIN_AGENT_GAP_MS: u64 = 3_600_000;

/// The schedule tools of one chat: the person's conversation (`by: None`) or a named agent's
/// own chat (`by: Some(agent)`, ADR 0120). One code path for both. An agent's runs answer in its
/// chat as its next message, it sees and changes only its own schedules, and its new schedules
/// run on itself or on an agent made for them.
pub(crate) struct Scheduling<'a> {
    pub orch: &'a Orchestrator,
    pub chat: Option<&'a str>,
    pub zone: Option<&'a str>,
    pub by: Option<&'a str>,
    /// An agent's chat in Auto: making a schedule asks nothing (the chat's own mode).
    pub auto: bool,
    /// The agent's turn that asks.
    pub turn: Option<&'a str>,
}

impl Scheduling<'_> {
    fn roster(&self) -> String {
        roster(self.orch)
    }

    fn live(&self, name: &str) -> bool {
        self.orch
            .agent(name)
            .is_some_and(|a| a.state != AgentState::Terminated)
    }

    /// Whether `s` is one the asker sees: for the person's conversation, all. For an agent, those
    /// it made for itself (`reply`) and those that run on an agent made for it. Not by the chat
    /// they report to: the person's own tools may report into the same chat, and what the
    /// person made is the person's to change.
    pub(crate) fn sees(&self, s: &crate::ScheduleRecord) -> bool {
        let Some(me) = self.by else { return true };
        (s.agent == me && s.task.reply)
            || (s.own_agent
                && self
                    .orch
                    .agent(&s.agent)
                    .is_some_and(|a| a.spec.parent.as_deref() == Some(me)))
    }

    fn visible(&self) -> Vec<crate::ScheduleRecord> {
        let mut all = self.orch.schedules();
        all.retain(|s| self.sees(s));
        all
    }

    /// The schedules kept now, for the schedule tools' descriptions: when, the next run, how
    /// the last one went.
    fn scheduled(&self) -> String {
        let all = self.visible();
        if all.is_empty() {
            return "Nothing is scheduled.".into();
        }
        let mut list: Vec<String> = all
            .iter()
            .take(SCHEDULES_LISTED)
            .map(|s| {
                let state = self.orch.schedule_state(s);
                let next = match s.next_label() {
                    Some(n) => format!(", next {n}"),
                    None => String::new(),
                };
                format!(
                    "{} ({}, {}{next}, {}): {}",
                    s.id,
                    s.agent,
                    s.says,
                    state.as_str(),
                    crate::brief::clip(&s.task.objective, 60)
                )
            })
            .collect();
        if all.len() > SCHEDULES_LISTED {
            list.push(format!("and {} more", all.len() - SCHEDULES_LISTED));
        }
        format!("Scheduled: {}.", list.join("; "))
    }

    /// The zone times are read in: the person's, else the machine's.
    fn zone(&self) -> Option<String> {
        self.zone
            .map(str::to_string)
            .or_else(crate::schedule::system_zone)
    }

    /// Today's date, so "tomorrow at 9" and "next Thursday" can be resolved. The date only: a
    /// description that changed every minute would spoil the prompt cache.
    fn now_line(&self) -> String {
        let zone = self
            .zone()
            .and_then(|z| jiff::tz::TimeZone::get(&z).ok())
            .unwrap_or_else(jiff::tz::TimeZone::system);
        let now = jiff::Timestamp::now().to_zoned(zone.clone());
        format!(
            "Today: {} ({}).",
            now.strftime("%a %Y-%m-%d"),
            zone.iana_name().unwrap_or("local time")
        )
    }

    /// A free agent name for a schedule's own agent, from its objective: `recount-stock`.
    fn name_for(&self, objective: &str) -> String {
        let words: Vec<String> = objective
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .take(3)
            .map(str::to_lowercase)
            .collect();
        let base = match words.join("-") {
            w if w.is_empty() => "scheduled".to_string(),
            w => w
                .chars()
                .take(24)
                .collect::<String>()
                .trim_end_matches('-')
                .to_string(),
        };
        let mut name = base.clone();
        let mut n = 2;
        while self.orch.agent(&name).is_some() {
            name = format!("{base}-{n}");
            n += 1;
        }
        name
    }

    /// Whether the asker may have `to` run a schedule: any live agent for the person; for an
    /// agent only itself. Another agent would act with its own authority (its `allow_mutate`)
    /// on a run nobody asked it for, and a run has no origin to carry a group's ask (0113).
    fn may_run_on(&self, to: &str) -> bool {
        match self.by {
            None => self.live(to),
            Some(me) => to == me && self.live(to),
        }
    }

    pub fn actions(&self, schedule: bool, unschedule: bool) -> Vec<ActionDescriptor> {
        let mut v = Vec::new();
        if schedule {
            // Standing work spends model time with nobody watching: the person agrees to it,
            // each time. No earlier "always" covers making or changing one: text the chat read
            // (a page, a mail) must never set up work that runs unattended. An agent's chat in
            // Auto is the owner's exception: it takes the chat's mode (ADR 0120).
            let d = ActionDescriptor::new(
                SCHEDULE,
                format!(
                    "do work on its own at set times (every weekday at 09:00, the 1st of each month, every 30 minutes) or once later (tomorrow at 9, in 2 hours). Each run is a new task{}. With `schedule`, change, resume or run now one of those listed under {UNSCHEDULE}. {}",
                    match (self.by, self.chat) {
                        (Some(_), _) => "; each run's answer arrives in this chat as your next message",
                        (None, Some(_)) => "; its result is posted in this chat",
                        _ => "",
                    },
                    self.now_line(),
                ),
                if self.auto {
                    RiskTier::Observe
                } else {
                    RiskTier::Mutate
                },
            )
            .volatile()
            .ends_with_short_reply()
            .with_input_schema(json!({
                "type": "object",
                "properties": {
                    "schedule": { "type": "string", "description": "id (s-…) of one to change; leave out for a new one" },
                    "to": { "type": "string", "description": "an agent; default: one of its own" },
                    "objective": { "type": "string", "description": "what each run does, complete: it does not see this chat (files, places, what to leave)" },
                    "context": { "type": "string" },
                    "at": { "type": "string", "description": "HH:MM" },
                    "days": { "type": "array", "items": { "type": "string" }, "description": "with at: mon..sun, weekdays, weekends" },
                    "date": { "type": "string", "description": "with at: YYYY-MM-DD, one run" },
                    "every_minutes": { "type": "integer", "description": "instead of at; 5 or more" },
                    "cron": { "type": "string", "description": "instead of at: minute hour day month weekday" },
                    "tz": { "type": "string", "description": "IANA zone, only if the person names another" },
                    "once": { "type": "boolean" },
                    "if_missed": { "type": "string", "enum": ["once", "skip"], "description": "a run missed while off: run once when back (default) or skip" },
                    "overlap": { "type": "boolean", "description": "run even while the last one is going" },
                    "budget": {
                        "type": "object",
                        "description": "limits of each run; leave out for the default (4,000,000 tokens), which is also the most",
                        "properties": {
                            "max_tokens": { "type": "integer" }
                        }
                    },
                    "resume": { "type": "boolean" },
                    "run_now": { "type": "boolean" }
                }
            }));
            v.push(if self.auto { d } else { d.ask_each_time() });
        }
        if unschedule {
            v.push(
                ActionDescriptor::new(
                    UNSCHEDULE,
                    format!("stop a scheduled task, or pause it to resume later. Runs already done keep their results. {}", self.scheduled()),
                    RiskTier::Observe,
                )
                .volatile()
                .ends_with_short_reply()
                .with_input_schema(json!({
                    "type": "object",
                    "required": ["schedule"],
                    "properties": {
                        "schedule": { "type": "string", "description": "its id, s-…" },
                        "pause": { "type": "boolean", "description": "keep it, run nothing until resumed (default false: stop it)" }
                    }
                })),
            );
        }
        v
    }

    /// The schedule `id`, if the asker may see it.
    fn find(&self, action: &str, id: &str) -> ark_tools::Result<()> {
        if self.visible().iter().any(|s| s.id == id) {
            Ok(())
        } else {
            Err(AdapterError::bad_input(
                action,
                format!("no schedule {id}. {}", self.scheduled()),
            ))
        }
    }

    pub async fn run(&self, action: &str, input: Value) -> ark_tools::Result<ActionOutput> {
        let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let fail = |e: crate::OrchError| AdapterError::Tool(e.to_string());
        match action {
            SCHEDULE => {
                let bad = |e: crate::OrchError| AdapterError::bad_input(action, e.to_string());
                let id = s("schedule");
                if !id.is_empty() && self.by.is_some() {
                    self.find(action, id)?;
                }
                // A new schedule's times are the person's; a change keeps the schedule's zone
                // unless it names one.
                let when = when_of(&input, if id.is_empty() { self.zone() } else { None });
                let flag = |k: &str| input.get(k).and_then(Value::as_bool);
                let mut opts = crate::ScheduleChange {
                    if_missed: match s("if_missed") {
                        "skip" => Some(crate::IfMissed::Skip),
                        "once" => Some(crate::IfMissed::Once),
                        _ => None,
                    },
                    overlap: flag("overlap"),
                    ..Default::default()
                };
                if !id.is_empty() {
                    opts.objective = Some(s("objective").to_string()).filter(|o| !o.is_empty());
                    opts.context = input
                        .get("context")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    opts.when = when;
                    let mut rec = self.orch.change_schedule(id, opts).map_err(|e| {
                        AdapterError::bad_input(action, format!("{e}. {}", self.scheduled()))
                    })?;
                    if self.turn.is_some_and(|t| self.orch.lends_nothing(t)) {
                        rec = self.orch.lend_nothing(id).map_err(bad)?;
                    }
                    if flag("resume") == Some(true) && rec.paused() {
                        rec = self.orch.resume_schedule(id).map_err(bad)?;
                    }
                    let mut v = schedule_json(&rec);
                    if flag("run_now") == Some(true) {
                        v["run"] = json!(self.orch.run_schedule_now(id).await.map_err(bad)?);
                    }
                    v["state"] = json!(self.orch.schedule_state(&rec).as_str());
                    return Ok(ActionOutput::json(v));
                }
                let Some(when) = when else {
                    return Err(AdapterError::bad_input(
                        action,
                        "say when: at (HH:MM, with days or a date), every_minutes, or cron",
                    ));
                };
                let objective = s("objective");
                if objective.is_empty() {
                    return Err(AdapterError::bad_input(action, "an objective is required"));
                }
                let mut to = s("to").to_string();
                if !to.is_empty() && !self.may_run_on(&to) {
                    return Err(AdapterError::bad_input(
                        action,
                        match self.by {
                            Some(me) => format!(
                                "you may schedule work for yourself (`{me}`), or leave `to` out for an agent of its own"
                            ),
                            None => format!("no agent named `{to}`. {}", self.roster()),
                        },
                    ));
                }
                if let Some(me) = self.by {
                    if self.chat.is_none() {
                        return Err(AdapterError::bad_input(action, "this turn has no chat"));
                    }
                    if self.visible().len() >= AGENT_SCHEDULES {
                        return Err(AdapterError::bad_input(
                            action,
                            format!(
                                "{me} keeps at most {AGENT_SCHEDULES} schedules; stop one first. {}",
                                self.scheduled()
                            ),
                        ));
                    }
                }
                // Checked before an agent is made for it.
                let checked = when
                    .normalized()
                    .map_err(|e| AdapterError::bad_input(action, e))?;
                if checked.next_after(crate::record::now_ms()).is_none() {
                    return Err(AdapterError::bad_input(
                        action,
                        format!(
                            "{} has passed; give a time still to come",
                            checked.describe()
                        ),
                    ));
                }
                if self.by.is_some() {
                    let first = checked.next_after(crate::record::now_ms());
                    let second = first.and_then(|f| checked.next_after(f));
                    if first
                        .zip(second)
                        .is_some_and(|(a, b)| b.saturating_sub(a) < MIN_AGENT_GAP_MS)
                    {
                        return Err(AdapterError::bad_input(
                            action,
                            "runs set from a chat are at most once an hour",
                        ));
                    }
                }
                if to.is_empty() {
                    // Its own agent: what it carries from run to run is this schedule's alone.
                    to = self.name_for(objective);
                    let role = format!(
                        "does a scheduled task: {}",
                        crate::brief::clip(objective, 80)
                    );
                    // An agent's own agent has no more tools than it has, and asks when it does.
                    let spec = match self.by.and_then(|me| self.orch.agent(me)) {
                        Some(me) => {
                            let mut spec = me.spec.colleague(&to, &role, "", "");
                            spec.allow_mutate &=
                                self.turn.is_some_and(|t| self.orch.makes_alone(t));
                            spec
                        }
                        None => AgentSpec::new(&to).role(role),
                    };
                    self.orch.spawn_for_schedule(spec).await.map_err(fail)?;
                }
                let mut task = TaskSpec::new(objective).context(s("context"));
                if let Some(chat) = self.chat {
                    task = task.report_to(chat);
                    // Each run answers as the agent's next message, not a result card.
                    task.reply = self.by.is_some();
                }
                let (budget, clamped) = budget_of(&input);
                task.budget = budget;
                // Its runs are lent no more than the turn that set it (ADR 0179).
                task.from_computer = self.turn.is_some_and(|t| self.orch.lends_nothing(t));
                task.started_by = StartedBy::caller();
                let own = s("to").is_empty();
                let mut rec = match self.orch.schedule_with(&to, task, when, opts) {
                    Ok(rec) => rec,
                    Err(e) => {
                        // The agent made for it ends with the refusal.
                        if own {
                            if let Err(error) = self.orch.terminate(&to).await {
                                tracing::warn!(agent = %to, %error, "could not end the agent made for a refused schedule");
                            }
                        }
                        return Err(bad(e));
                    }
                };
                if own {
                    self.orch.own_agent(&rec.id);
                    rec.own_agent = true;
                }
                let mut v = schedule_json(&rec);
                if clamped {
                    v["budget_note"] =
                        json!("the budget was cut to the most a run may have: 4,000,000 tokens");
                }
                Ok(ActionOutput::json(v))
            }
            UNSCHEDULE => {
                let id = s("schedule");
                if self.by.is_some() {
                    self.find(action, id)?;
                }
                let pause = input.get("pause").and_then(Value::as_bool) == Some(true);
                let done = if pause {
                    self.orch.pause_schedule(id)
                } else {
                    self.orch.stop_schedule(id).await
                };
                let rec = done.map_err(|e| {
                    AdapterError::bad_input(action, format!("{e}. {}", self.scheduled()))
                })?;
                let mut v = schedule_json(&rec);
                v[if pause { "paused" } else { "stopped" }] = json!(true);
                Ok(ActionOutput::json(v))
            }
            other => Err(AdapterError::UnknownAction(other.to_string())),
        }
    }
}

/// `ChatTools::roster`: the live agents and their roles.
fn roster(orch: &Orchestrator) -> String {
    let live: Vec<String> = orch
        .colleagues()
        .into_iter()
        .filter(|a| a.state != AgentState::Terminated)
        .map(|a| match a.spec.role.trim() {
            "" => a.name,
            r => format!("{} ({r})", a.name),
        })
        .collect();
    if live.is_empty() {
        "There are no agents yet; create one first.".into()
    } else {
        format!("Agents: {}.", live.join("; "))
    }
}

#[async_trait::async_trait]
impl Adapter for ChatTools {
    fn name(&self) -> &str {
        "agents"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        let mut v = vec![
            ActionDescriptor::new(
                DELEGATE,
                format!(
                    "hand a self-contained task to an agent and get its result. Do quick work yourself; hand off work that is long, can run in parallel, or fits an agent's role. {}",
                    self.roster()
                ),
                RiskTier::Observe,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object",
                "required": ["to", "objective"],
                "properties": {
                    "to": { "type": "string", "description": "the agent's name" },
                    "objective": { "type": "string", "description": "what the agent must achieve" },
                    "title": title_property(),
                    "context": { "type": "string", "description": "only what it needs to know; it does not see this conversation" },
                    "item": { "type": "string", "description": "the board item (w-…) this task works on; the item then follows the task" },
                    "wait": { "type": "boolean", "description": if self.chat.is_some() { "wait for the result (default true); false returns at once, the task runs on and its result is posted in this chat" } else { "wait for the result (default true); false returns at once and the task runs on" } }
                }
            })),
            ActionDescriptor::new(
                WAIT,
                "wait for tasks handed off with wait: false and get their results",
                RiskTier::Observe,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object",
                "required": ["tasks"],
                "properties": { "tasks": { "type": "array", "items": { "type": "string" } } }
            })),
            ActionDescriptor::new(
                CREATE,
                "create a persistent specialist with its own context; changes still need approval",
                RiskTier::Observe,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object",
                "required": ["name", "role"],
                "properties": {
                    "name": { "type": "string", "description": "short, lowercase, e.g. reviewer" },
                    "role": { "type": "string", "description": "one line on what it does" },
                    "instructions": { "type": "string", "description": "how it works, as a system prompt" },
                    "model": { "type": "string", "description": "provider:model (account allowed), or auto if the person wants ARK to choose; omitted uses default" },
                    "reasoning": { "type": "string", "description": "supported effort for the selected or default model" },
                    "work": { "type": "string", "enum": ["plan", "build", "review", "simple", "audit"], "description": "what it mostly does (audit: tests a system for weak points); used when model is auto" },
                    "contacts": { "type": "array", "items": { "type": "string" }, "description": "permitted names, including future agents; connect both directions for discussion" },
                    "skills": { "type": "array", "items": { "type": "string" }, "description": "allowed skill names from SKILLS" },
                    "capabilities": {
                        "type": "array", "items": { "type": "string" },
                        "description": format!("capabilities this role needs; omitted: all; choose: {}", self.orch.capabilities().join(", "))
                    }
                }
            })),
        ];
        v.push(prefer_action());
        v.extend(self.scheduling().actions(true, true));
        v
    }

    /// The work a stopped turn of this chat handed off, for the turn that continues it.
    fn continued(&self, works: &[String]) -> Vec<String> {
        self.orch
            .tasks_of_work(works)
            .into_iter()
            .map(|t| {
                crate::brief::handed_off(
                    &t,
                    160,
                    "still under way; its result is posted in this chat",
                )
            })
            .collect()
    }

    async fn run(
        &self,
        action: &str,
        input: Value,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let fail = |e: crate::OrchError| AdapterError::Tool(e.to_string());
        match action {
            DELEGATE => {
                let live: Vec<(String, String)> = self
                    .orch
                    .colleagues()
                    .into_iter()
                    .filter(|a| a.state != AgentState::Terminated)
                    .map(|a| (a.name, a.spec.title))
                    .collect();
                let refused = |why: &dyn std::fmt::Display| {
                    not_handed(&called(s("to"), live.clone()), s("objective"), why)
                };
                let to = crate::names::resolve(s("to"), &live).map_err(|e| refused(&e))?;
                let to = to.as_str();
                let mut spec = TaskSpec::new(s("objective"))
                    .context(s("context"))
                    .title(s("title"));
                if spec.objective.is_empty() {
                    return Err(refused(&"an objective is required"));
                }
                if !s("item").is_empty() {
                    spec = spec.item(s("item"));
                }
                // Its result comes back to this chat even when this turn is gone (a restart).
                if let Some(chat) = &self.chat {
                    spec = spec.report_to(chat);
                }
                // A turn that stopped handed work to this agent and it is still under way: the
                // turn continuing it takes that up, once, instead of handing it off twice. The
                // model sees what it was; a second hand-off to the agent in this turn is new.
                let taken = ctx.work.as_deref().and_then(|w| {
                    self.orch
                        .take_up(to, &ctx.continues, w)
                        .map(|t| (t.id, t.objective))
                });
                if let Some(w) = &ctx.work {
                    spec = spec.work(w);
                }
                let (id, joined) = match taken {
                    Some((id, objective)) => (id, Some(objective)),
                    None => (self.orch.submit(to, spec).map_err(|e| refused(&e))?, None),
                };
                // In other words than before, it may be other work: say what is under way, and
                // do not wait for it. The model hands off again if it wants something else.
                let wait = input.get("wait").and_then(Value::as_bool).unwrap_or(true)
                    && joined.as_deref().is_none_or(|o| o == s("objective"));
                let mark = |mut v: Value| {
                    if let Some(o) = &joined {
                        v["taken_up"] = json!(format!(
                            "this is the hand-off made before the interruption, still under way: {o}. Hand off again only for different work"
                        ));
                    }
                    v
                };
                if !wait {
                    let state = self.orch.task(&id).map(|t| t.state.as_str().to_string());
                    let mut v = json!({ "task": id, "agent": to, "state": state.unwrap_or_else(|| "queued".into()) });
                    if self.chat.is_some() {
                        v["result"] = json!("posted in this chat when it ends");
                    }
                    return Ok(ActionOutput::json(mark(v)));
                }
                let done = self
                    .orch
                    .wait_in(&id, self.chat.as_deref())
                    .await
                    .map_err(fail)?;
                Ok(ActionOutput::json(mark(result_json(&done))))
            }
            WAIT => {
                let ids: Vec<&str> = input
                    .get("tasks")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                if ids.is_empty() {
                    return Err(AdapterError::bad_input(
                        action,
                        "name the tasks to wait for",
                    ));
                }
                let mut done = Vec::new();
                for id in ids {
                    let rec = self
                        .orch
                        .wait_in(id, self.chat.as_deref())
                        .await
                        .map_err(fail)?;
                    done.push(result_json(&rec));
                }
                Ok(ActionOutput::json(json!({ "tasks": done })))
            }
            CREATE => {
                let name = s("name").to_lowercase().replace(' ', "-");
                if self.live(&name) {
                    return Err(AdapterError::bad_input(
                        action,
                        format!("`{name}` exists; hand it the task with {DELEGATE}"),
                    ));
                }
                let skills: Vec<String> = input
                    .get("skills")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let known = self.orch.capabilities();
                let mut tools: Vec<String> = Vec::new();
                for c in input
                    .get("capabilities")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let c = c.trim().trim_end_matches(".*").to_lowercase();
                    if !known.contains(&c) {
                        return Err(AdapterError::bad_input(
                            action,
                            format!("no capability `{c}`; one of: {}", known.join(", ")),
                        ));
                    }
                    tools.push(format!("{c}.*"));
                }
                let contacts = input
                    .get("contacts")
                    .map(|value| {
                        serde_json::from_value::<Vec<String>>(value.clone()).map_err(|_| {
                            AdapterError::bad_input(
                                action,
                                "contacts must be a list of agent names",
                            )
                        })
                    })
                    .transpose()?
                    .unwrap_or_default();
                if contacts
                    .iter()
                    .any(|name| !crate::orchestrator::valid_name(name))
                {
                    return Err(AdapterError::bad_input(
                        action,
                        "contacts must be valid agent names",
                    ));
                }
                let mut spec = AgentSpec::new(&name)
                    .role(s("role"))
                    .instructions(s("instructions"))
                    .skills(skills)
                    .delegates_to(contacts);
                spec.title = crate::spec::display_title(&name);
                if !tools.is_empty() {
                    spec = spec.tools(tools);
                }
                let a = self
                    .orch
                    .create_agent(
                        spec,
                        crate::execution::ExecutionSelection::parse(&input).map_err(fail)?,
                    )
                    .await
                    .map_err(fail)?;
                Ok(ActionOutput::json(
                    json!({ "agent": a.name, "role": a.spec.role, "tools": a.spec.tools }),
                ))
            }
            PREFER => {
                let rules = self.orch.inner.prefer(&input).map_err(fail)?;
                Ok(ActionOutput::json(json!({ "rules": rules })))
            }
            SCHEDULE | UNSCHEDULE => self.scheduling().run(action, input).await,
            other => Err(AdapterError::UnknownAction(other.to_string())),
        }
    }
}

/// The project's boards: read them, add items, change them. The person's conversation changes
/// any item (`by: chat`); an agent changes only items it owns or nobody owns (`by: <agent>`).
pub(crate) struct BoardTools {
    pub orch: Weak<Inner>,
    pub writer: BoardWriter,
    /// The program this turn works for (ADR 0163), or empty.
    pub outside: String,
    /// The ticket of the run these calls are made in.
    pub item: Option<String>,
}

pub(crate) enum BoardWriter {
    Chat,
    Agent(String),
}

impl BoardTools {
    fn update_item(&self, orch: &Orchestrator, input: &Value) -> ark_tools::Result<ActionOutput> {
        let action = BOARD_UPDATE;
        let opt = |k: &str| {
            input
                .get(k)
                .and_then(Value::as_str)
                .map(|x| x.trim().to_string())
        };
        let id = opt("item")
            .filter(|id| !id.is_empty())
            .or_else(|| self.item.clone())
            .ok_or_else(|| AdapterError::bad_input(action, "name the `item`"))?;
        let state =
            match opt("state").filter(|x| !x.is_empty()) {
                Some(x) => Some(WorkState::parse(&x).ok_or_else(|| {
                    AdapterError::bad_input(action, "state is todo, doing or done")
                })?),
                None => None,
            };
        let change = WorkChange {
            title: opt("title").filter(|n| !n.is_empty()),
            note: opt("note"),
            state,
            owner: opt("owner"),
            blocked: opt("blocked"),
            due: opt("due"),
            before: None,
            board: None,
            comment: opt("comment").filter(|words| !words.is_empty()),
        };
        let w = match &self.writer {
            BoardWriter::Chat => orch.change_work(CHAT, &id, change),
            BoardWriter::Agent(me) => orch.change_work_as_agent(me, &self.outside, &id, change),
        }
        .map_err(|e| AdapterError::bad_input(action, e.to_string()))?;
        Ok(ActionOutput::json(json!({ "updated": item_json(&w) })))
    }

    fn orch(&self) -> Option<Orchestrator> {
        Some(Orchestrator {
            inner: self.orch.upgrade()?,
        })
    }
}

impl BoardWriter {
    fn by(&self) -> &str {
        match self {
            BoardWriter::Chat => CHAT,
            BoardWriter::Agent(name) => name,
        }
    }
}

#[async_trait::async_trait]
impl Adapter for BoardTools {
    fn name(&self) -> &str {
        "board"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        // An agent's descriptions are short and fixed: a live summary would change its cached
        // prompt at every board move, and common words would load them for unrelated work.
        let list = match self.writer {
            BoardWriter::Chat => ActionDescriptor::new(
                BOARD_LIST,
                format!(
                    "read the project's boards, one per goal: the work planned, in progress and done, kept across chats and sessions. Read them before planning or continuing project work. {}",
                    self.orch()
                        .map(|o| board::summary(&o.boards(), &o.board()))
                        .unwrap_or_default()
                ),
                RiskTier::Observe,
            )
            .volatile(),
            BoardWriter::Agent(_) => ActionDescriptor::new(
                BOARD_LIST,
                "read the project's boards: each goal's items, their state and owner",
                RiskTier::Observe,
            ),
        };
        vec![
            list.with_input_schema(json!({
                "type": "object",
                "properties": {
                    "board": { "type": "string", "description": "b-…: only this board, with its whole page" }
                }
            })),
            ActionDescriptor::new(
                BOARD_ADD,
                match self.writer {
                    BoardWriter::Chat => "add items to the board of one goal: pieces of work worth tracking (a deliverable, a step that takes a task), not every small action. A new goal makes a new board, which the person sees beside the chat. Hand an item to an agent with agents.delegate and its item id",
                    BoardWriter::Agent(_) => "add items to a goal's board; a new goal starts a board",
                },
                RiskTier::Observe,
            )
            .with_input_schema(json!({
                "type": "object",
                "required": ["board", "items"],
                "properties": {
                    "board": { "type": "string", "description": "the goal this work is for, in a few words: an existing board's goal or id (b-…), or a new goal" },
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["title"],
                            "properties": {
                                "title": { "type": "string", "description": "up to 80 characters: what is done when it is done, in the person's language" },
                                "note": { "type": "string", "description": "the description: where the detail goes" },
                                "due": { "type": "string", "description": "YYYY-MM-DD" },
                                "owner": { "type": "string", "description": match self.writer {
                                    BoardWriter::Chat => "an agent, or user for the person",
                                    BoardWriter::Agent(_) => "yourself, or user for the person",
                                } }
                            }
                        }
                    }
                }
            })),
            ActionDescriptor::new(
                BOARD_UPDATE,
                match self.writer {
                    BoardWriter::Chat => "change a board item: its state, what blocks it (with owner user when only the person can unblock it; empty clears it), owner, note or title",
                    BoardWriter::Agent(_) => "change a board item you own or nobody owns (then it is yours): state, blocked (owner user when only the person can unblock it), note, title, or comment on it. Owner: yourself, user, or empty to let it go",
                },
                RiskTier::Observe,
            )
            .with_input_schema(json!({
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "w-…; without it, your run's ticket" },
                    "comment": { "type": "string", "description": "what you are doing, for the person" },
                    "state": { "type": "string", "enum": ["todo", "doing", "done"] },
                    "blocked": { "type": "string" },
                    "due": { "type": "string", "description": "YYYY-MM-DD; empty clears it" },
                    "owner": { "type": "string" },
                    "note": { "type": "string", "description": "the description: where the detail goes" },
                    "title": { "type": "string", "description": "up to 80 characters" }
                }
            })),
            ActionDescriptor::new(
                BOARD_WRITE,
                "write on a board's page, the note the person reads beside its items: what is known and decided. `add` puts a paragraph at the end; `old` and `new` change exact words",
                RiskTier::Observe,
            )
            .with_input_schema(json!({
                "type": "object",
                "required": ["board"],
                "properties": {
                    "board": { "type": "string", "description": "b-…" },
                    "add": { "type": "string", "description": "Markdown" },
                    "old": { "type": "string" },
                    "new": { "type": "string" }
                }
            })),
        ]
    }

    async fn run(
        &self,
        action: &str,
        input: Value,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let opt = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map(|x| x.trim().to_string())
        };
        let bad = |e: crate::OrchError| AdapterError::bad_input(action, e.to_string());
        let Some(orch) = self.orch() else {
            return Err(AdapterError::bad_input(action, "the project is closing"));
        };
        match action {
            BOARD_LIST => {
                let all = orch.board();
                let mut boards = orch.boards();
                let one = opt(&input, "board").filter(|id| !id.is_empty());
                if let Some(id) = &one {
                    boards.retain(|b| b.id == *id);
                    if boards.is_empty() {
                        return Err(AdapterError::bad_input(action, format!("no board `{id}`")));
                    }
                }
                let page = |b: &board::Board| match &one {
                    Some(_) => b.body.clone(),
                    None => crate::brief::clip(&b.body, PAGE_LISTED),
                };
                let mut room = BOARD_LISTED;
                let listed: Vec<Value> = boards
                    .iter()
                    .take(board::SUMMARY_BOARDS)
                    .map(|b| {
                        let open: Vec<&WorkItem> = all
                            .iter()
                            .filter(|w| w.board == b.id && w.state() != WorkState::Done)
                            .collect();
                        let done: Vec<&WorkItem> = all
                            .iter()
                            .filter(|w| w.board == b.id && w.state() == WorkState::Done)
                            .collect();
                        let shown = open.len().min(room);
                        room -= shown;
                        json!({
                            "board": b.id,
                            "goal": b.goal,
                            "page": page(b),
                            "items": open.iter().take(shown).map(|w| item_json(w)).collect::<Vec<_>>(),
                            "more_open": open.len() - shown,
                            "done": done.iter().take(DONE_LISTED).map(|w| item_json(w)).collect::<Vec<_>>(),
                            "more_done": done.len().saturating_sub(DONE_LISTED),
                        })
                    })
                    .collect();
                Ok(ActionOutput::json(json!({
                    "summary": board::summary(&boards, &all),
                    "boards": listed,
                })))
            }
            BOARD_ADD => {
                let items = input
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if items.is_empty() {
                    return Err(AdapterError::bad_input(action, "name at least one item"));
                }
                // Every item is checked before a board or item is made, so a refusal leaves nothing.
                if items
                    .iter()
                    .any(|it| opt(it, "title").unwrap_or_default().is_empty())
                {
                    return Err(AdapterError::bad_input(action, "every item needs a title"));
                }
                for it in &items {
                    let title = opt(it, "title").unwrap_or_default();
                    crate::board::described(&title, &opt(it, "note").unwrap_or_default())
                        .map_err(bad)?;
                }
                if let BoardWriter::Agent(me) = &self.writer {
                    for it in &items {
                        crate::board::agent_owner(me, opt(it, "owner").as_deref()).map_err(bad)?;
                    }
                }
                let named = opt(&input, "board").unwrap_or_default();
                if named.is_empty() {
                    return Err(AdapterError::bad_input(
                        action,
                        "name the goal this work is for in `board`: an existing board's goal or id, or a new goal",
                    ));
                }
                let board = match orch.boards().into_iter().find(|b| b.id == named) {
                    Some(b) => b,
                    // An id that names no board is a mistake, not a goal.
                    None if is_board_id(&named) => {
                        return Err(AdapterError::bad_input(
                            action,
                            format!(
                                "no board `{named}`; {}",
                                board::summary(&orch.boards(), &orch.board())
                            ),
                        ))
                    }
                    None => orch
                        .add_board(self.writer.by(), &named, chat_of(ctx))
                        .map_err(bad)?,
                };
                let mut added = Vec::new();
                for it in &items {
                    let title = opt(it, "title").unwrap_or_default();
                    let change = WorkChange {
                        note: opt(it, "note").filter(|n| !n.is_empty()),
                        owner: opt(it, "owner").filter(|n| !n.is_empty()),
                        due: opt(it, "due").filter(|n| !n.is_empty()),
                        board: Some(board.id.clone()),
                        ..Default::default()
                    };
                    added.push(item_json(
                        &orch
                            .add_work_from(&self.outside, self.writer.by(), &title, change)
                            .map_err(bad)?,
                    ));
                }
                Ok(ActionOutput::json(
                    json!({ "board": board.id, "goal": board.goal, "added": added }),
                ))
            }
            BOARD_UPDATE => self.update_item(&orch, &input),
            BOARD_WRITE => {
                let id = opt(&input, "board").unwrap_or_default();
                let board = orch
                    .boards()
                    .into_iter()
                    .find(|b| b.id == id)
                    .ok_or_else(|| AdapterError::bad_input(action, format!("no board `{id}`")))?;
                let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
                let body = match (text("add").trim(), text("old")) {
                    ("", "") => {
                        return Err(AdapterError::bad_input(
                            action,
                            "say what to `add`, or the `old` words and the `new` ones",
                        ))
                    }
                    ("", old) if board.body.matches(old).count() == 1 => {
                        board.body.replacen(old, text("new"), 1)
                    }
                    ("", _) => {
                        return Err(AdapterError::bad_input(
                            action,
                            "`old` must be on the page exactly once; read it with board.list and its `board`",
                        ))
                    }
                    (add, _) if board.body.trim().is_empty() => add.to_string(),
                    (add, _) => format!("{}\n\n{add}", board.body.trim_end()),
                };
                let change = board::BoardChange {
                    body: Some(body),
                    was: Some(board.body),
                    ..Default::default()
                };
                let board = orch
                    .change_board(self.writer.by(), &id, change)
                    .map_err(bad)?;
                Ok(ActionOutput::json(
                    json!({ "board": board.id, "goal": board.goal, "page": board.body }),
                ))
            }
            other => Err(AdapterError::UnknownAction(other.to_string())),
        }
    }
}

/// The chat a turn's call is made in: its work is `session:<chat>/<turn>`.
fn chat_of(ctx: &RunCtx<'_>) -> Option<String> {
    let work = ctx.work.as_deref()?.strip_prefix("session:")?;
    let chat = work.rsplit_once('/').map_or(work, |(chat, _)| chat);
    (!chat.is_empty()).then(|| chat.to_string())
}

/// `b-` and eight hex digits, as [`board::Board`] ids are made.
fn is_board_id(s: &str) -> bool {
    s.strip_prefix("b-")
        .is_some_and(|h| h.len() == 8 && h.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// A board's goal and id as the model reads them: `"Launch the site" (b-1a2b3c4d)`.
fn board_name(v: &Value) -> String {
    let g = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    format!("\"{}\" ({})", g("goal"), g("board"))
}

fn item_json(w: &WorkItem) -> Value {
    let mut v = json!({ "item": w.id, "title": w.title, "state": w.state().as_str() });
    if let Some(o) = &w.owner {
        v["owner"] = json!(o);
    }
    if let Some(b) = &w.blocked {
        v["blocked"] = json!(b);
    }
    if let Some(due) = &w.due {
        v["due"] = json!(due);
    }
    if !w.note.is_empty() {
        v["note"] = json!(crate::brief::clip(&w.note, 300));
    }
    v
}

/// One line per item in an evidence card: `w-1a2b3c4d [doing, writer] Title (blocked: …)`.
fn item_line(v: &Value) -> String {
    let g = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let mut s = format!("{} [{}", g("item"), g("state"));
    if !g("owner").is_empty() {
        s.push_str(&format!(", {}", g("owner")));
    }
    s.push_str(&format!("] {}", g("title")));
    if !g("blocked").is_empty() {
        s.push_str(&format!(" (blocked: {})", g("blocked")));
    }
    s
}

/// Evidence cards for `board.*` results: one line per item, the item ids as identifiers.
pub(crate) fn board_distiller() -> Distiller {
    Arc::new(|action: &str, out: &Value| {
        let lines = |key: &str| -> Vec<Value> {
            match out.get(key) {
                Some(Value::Array(a)) => a.clone(),
                Some(v @ Value::Object(_)) => vec![v.clone()],
                _ => Vec::new(),
            }
        };
        let ids = |items: &[Value]| -> Vec<String> {
            items
                .iter()
                .filter_map(|v| v.get("item").and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        match action {
            BOARD_LIST => {
                let mut s = out
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mut all = Vec::new();
                for b in lines("boards") {
                    let part = |key: &str| -> Vec<Value> {
                        b.get(key)
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    };
                    let (open, done) = (part("items"), part("done"));
                    s.push_str(&format!("\n\nBoard {}:", board_name(&b)));
                    if let Some(page) = b.get("page").and_then(Value::as_str) {
                        if !page.is_empty() {
                            s.push_str(&format!("\nPage:\n{page}\nItems:"));
                        }
                    }
                    for v in &open {
                        s.push_str(&format!("\n{}", item_line(v)));
                    }
                    if let Some(n) = b
                        .get("more_open")
                        .and_then(Value::as_u64)
                        .filter(|n| *n > 0)
                    {
                        s.push_str(&format!("\n({n} more open)"));
                    }
                    for v in &done {
                        s.push_str(&format!("\n{}", item_line(v)));
                    }
                    all.extend(b.get("board").and_then(Value::as_str).map(str::to_string));
                    all.extend(ids(&open));
                    all.extend(ids(&done));
                }
                Some((s, all))
            }
            BOARD_WRITE => Some((
                format!("wrote on the page of {}", board_name(out)),
                out.get("board")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .into_iter()
                    .collect(),
            )),
            BOARD_ADD => {
                let added = lines("added");
                let s = added.iter().map(item_line).collect::<Vec<_>>().join("\n");
                let n = match added.len() {
                    1 => "1 item".to_string(),
                    n => format!("{n} items"),
                };
                let mut all: Vec<String> = out
                    .get("board")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .into_iter()
                    .collect();
                all.extend(ids(&added));
                Some((
                    format!("added {n} to the board {}:\n{s}", board_name(out)),
                    all,
                ))
            }
            BOARD_UPDATE => {
                let v = lines("updated");
                Some((
                    format!(
                        "board item now: {}",
                        v.first().map(item_line).unwrap_or_default()
                    ),
                    ids(&v),
                ))
            }
            _ => None,
        }
    })
}

fn schedule_json(s: &crate::ScheduleRecord) -> Value {
    json!({
        "schedule": s.id,
        "agent": s.agent,
        "objective": s.task.objective,
        "when": s.says,
        "tz": s.when.tz,
        "next": s.next_label(),
        "paused": s.paused(),
    })
}

/// The `When` an `agents.schedule` input gives, if it gives one; times of day in `zone` unless
/// it names its own.
fn when_of(input: &Value, zone: Option<String>) -> Option<crate::When> {
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let w = crate::When {
        every_minutes: input
            .get("every_minutes")
            .and_then(Value::as_u64)
            .map(|m| m.min(u32::MAX as u64) as u32),
        at: s("at"),
        days: input
            .get("days")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        date: s("date"),
        cron: s("cron"),
        tz: s("tz").or(zone),
        once: input.get("once").and_then(Value::as_bool).unwrap_or(false),
    };
    (w.every_minutes.is_some() || w.at.is_some() || w.cron.is_some()).then_some(w)
}

/// The budget an `agents.schedule` call asks for, cut to what an unattended run may have, and
/// whether it was cut.
fn budget_of(input: &Value) -> (Option<crate::Budget>, bool) {
    let Some(b) = input.get("budget").filter(|b| b.is_object()) else {
        return (None, false);
    };
    let asked = crate::Budget {
        timeout_secs: b
            .get("max_minutes")
            .and_then(Value::as_u64)
            .filter(|m| *m > 0)
            .map(|m| m.saturating_mul(60)),
        max_tokens: b
            .get("max_tokens")
            .and_then(Value::as_u64)
            .filter(|t| *t > 0),
        ..crate::Budget::default()
    };
    let cut = asked.clone().clamped();
    let clamped = cut != asked;
    (Some(cut), clamped)
}

/// A hand-off that did not happen. The first line is the person's, shown in the chat; the rest
/// tells the model not to report the work as done.
fn not_handed(to: &str, objective: &str, why: impl std::fmt::Display) -> AdapterError {
    AdapterError::Tool(format!(
        "{to} did not get the work: {}\nNothing was started, so it is not done ({why}). Do not say it was done: tell the person it was not.",
        crate::brief::clip(objective.lines().next().unwrap_or(""), 80)
    ))
}

/// What the person calls the agent written as `to`, among `agents` as (name, title).
fn called(to: &str, agents: impl IntoIterator<Item = (String, String)>) -> String {
    let agents: Vec<(String, String)> = agents.into_iter().collect();
    match crate::names::resolve(to, &agents) {
        Ok(name) => agents
            .into_iter()
            .find(|(n, _)| *n == name)
            .map(|(n, title)| if title.is_empty() { n } else { title })
            .unwrap_or(name),
        Err(_) => crate::brief::clip(to, 40),
    }
}

fn result_json(t: &TaskRecord) -> Value {
    json!({
        "task": t.id,
        "agent": t.owner,
        "state": t.state.as_str(),
        "result": t.result,
        "error": t.error,
        "artifacts": t.outputs,
        "tokens": t.usage.tokens(),
    })
}

/// Evidence cards for `agents.*` results: the delegated result itself, clipped, with the
/// task and artifact ids as identifiers.
pub(crate) fn distiller() -> Distiller {
    Arc::new(|action: &str, out: &Value| {
        let one = |t: &Value, path: &str| -> (String, Vec<String>) {
            let g = |k: &str| t.get(k).and_then(Value::as_str).unwrap_or("");
            let mut ids = vec![g("task").to_string()];
            let mut line = format!("{} {} task {}", g("agent"), g("state"), g("task"));
            if !g("error").is_empty() {
                line.push_str(&format!(" (error: {})", g("error")));
            }
            if !g("taken_up").is_empty() {
                line.push_str(&format!(" ({})", g("taken_up")));
            }
            if !g("result").is_empty() {
                line.push_str(&format!(
                    ": {}",
                    crate::brief::clip(g("result"), RESULT_CHARS)
                ));
                let n = g("result").chars().count();
                if n > RESULT_CHARS {
                    // Say how to read the rest: a delegator that misses it works from half a result.
                    line.push_str(&format!(
                        "\n  (clipped: {RESULT_CHARS} of {n} characters; get_evidence on this invocation with path \"{path}\" reads all of it)"
                    ));
                }
            }
            for a in t
                .get("artifacts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = a.get("id").and_then(Value::as_str).unwrap_or("");
                let name = a.get("name").and_then(Value::as_str).unwrap_or("");
                line.push_str(&format!(
                    "\n  produced art:{} {name}",
                    crate::brief::short_id(id)
                ));
                ids.push(id.to_string());
            }
            (line, ids)
        };
        match action {
            DELEGATE => Some(one(out, "result")),
            START => Some((
                format!(
                    "started independent turn {} for {}; {}",
                    out.get("task").and_then(Value::as_str).unwrap_or(""),
                    out.get("agent").and_then(Value::as_str).unwrap_or(""),
                    if out.get("comes_back").and_then(Value::as_bool) == Some(true) {
                        "its result comes back to this chat when it finishes, do not wait"
                    } else {
                        "do not wait"
                    }
                ),
                Vec::new(),
            )),
            WAIT => {
                let mut lines = Vec::new();
                let mut ids = Vec::new();
                for (n, t) in out
                    .get("tasks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let (l, i) = one(t, &format!("tasks.{n}.result"));
                    lines.push(l);
                    ids.extend(i);
                }
                Some((lines.join("\n"), ids))
            }
            CREATE => Some((
                format!(
                    "created agent {}: {}",
                    out.get("agent").and_then(Value::as_str).unwrap_or(""),
                    out.get("role").and_then(Value::as_str).unwrap_or("")
                ),
                Vec::new(),
            )),
            SCHEDULE | UNSCHEDULE => {
                let g = |k: &str| out.get(k).and_then(Value::as_str).unwrap_or("");
                let yes = |k: &str| out.get(k).and_then(Value::as_bool) == Some(true);
                let verb = if yes("stopped") {
                    "stopped"
                } else if yes("paused") {
                    "paused"
                } else {
                    "scheduled"
                };
                let mut card = format!(
                    "{verb} {}: {} runs \"{}\" {}",
                    g("schedule"),
                    g("agent"),
                    crate::brief::clip(g("objective"), 120),
                    g("when")
                );
                if !g("next").is_empty() && verb == "scheduled" {
                    card.push_str(&format!(", next {}", g("next")));
                }
                if !g("run").is_empty() {
                    card.push_str(&format!("; started run {}", g("run")));
                }
                Some((card, vec![g("schedule").to_string()]))
            }
            MESSAGE => Some((
                format!(
                    "message to {} {}",
                    out.get("to").and_then(Value::as_str).unwrap_or(""),
                    out.get("delivered").and_then(Value::as_str).unwrap_or("")
                ),
                Vec::new(),
            )),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clipped_result_says_how_to_read_the_rest() {
        let d = distiller();
        let long = "x".repeat(RESULT_CHARS + 50);
        let (card, ids) = d(
            DELEGATE,
            &json!({ "task": "t-1", "agent": "w", "state": "done", "result": long }),
        )
        .unwrap();
        assert!(card.contains("path \"result\" reads all of it"), "{card}");
        assert_eq!(ids, vec!["t-1"]);
        let (card, _) = d(
            WAIT,
            &json!({ "tasks": [
                { "task": "t-1", "agent": "w", "state": "done", "result": "short" },
                { "task": "t-2", "agent": "w", "state": "done", "result": "y".repeat(RESULT_CHARS + 1) }
            ] }),
        )
        .unwrap();
        assert!(card.contains("path \"tasks.1.result\""), "{card}");
        assert!(!card.contains("tasks.0.result"));
    }

    #[test]
    fn a_schedules_budget_is_read_and_cut_to_the_unattended_ceilings() {
        assert_eq!(budget_of(&json!({ "objective": "x" })), (None, false));
        let (b, cut) =
            budget_of(&json!({ "budget": { "max_minutes": 30, "max_tokens": 500_000 } }));
        let b = b.unwrap();
        assert_eq!((b.timeout_secs, b.max_tokens), (Some(1_800), Some(500_000)));
        assert!(!cut);
        let (b, cut) =
            budget_of(&json!({ "budget": { "max_minutes": 600, "max_tokens": 90_000_000 } }));
        let b = b.unwrap();
        assert_eq!(
            (b.timeout_secs, b.max_tokens),
            (Some(5_400), Some(4_000_000))
        );
        assert!(cut);
        let (b, _) = budget_of(&json!({ "budget": { "max_minutes": 0 } }));
        assert_eq!(b.unwrap().timeout_secs, None, "zero is not a limit");
    }

    struct NoBlobs;

    impl ark_tools::BlobResolver for NoBlobs {
        fn path(&self, _: &ark_core::ArtifactId) -> Option<std::path::PathBuf> {
            None
        }
        fn read(&self, id: &ark_core::ArtifactId) -> ark_tools::Result<Vec<u8>> {
            Err(AdapterError::ArtifactNotFound(id.to_string()))
        }
    }

    struct Roster(std::sync::atomic::AtomicUsize);

    #[async_trait::async_trait]
    impl PersonsAgents for Roster {
        async fn list(&self) -> Result<Vec<crate::persons_agents::PersonAgent>, AgentsError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Vec::new())
        }

        async fn resolve_permissions(
            &self,
            _: &Asker,
            _: &[Ask],
        ) -> Result<crate::persons_agents::Resolved, AgentsError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(AgentsError::Unavailable)
        }

        async fn apply_permissions(
            &self,
            _: &Asker,
            _: Vec<Change>,
            _: Vec<crate::persons_agents::Lowering>,
        ) -> Result<crate::persons_agents::Applied, AgentsError> {
            Err(AgentsError::Unavailable)
        }

        async fn create_in(
            &self,
            _: crate::persons_agents::NewAgent,
        ) -> Result<crate::persons_agents::Made, AgentsError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(AgentsError::Unavailable)
        }

        async fn start_in(
            &self,
            _: &Asker,
            _: &crate::persons_agents::Named,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<crate::persons_agents::Started, AgentsError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(AgentsError::Unavailable)
        }

        async fn message_in(
            &self,
            _: &Asker,
            _: &crate::persons_agents::Named,
            _: &str,
        ) -> Result<bool, AgentsError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(AgentsError::Unavailable)
        }
    }

    async fn world() -> (tempfile::TempDir, Orchestrator) {
        let dir = tempfile::tempdir().unwrap();
        let ark = ark_sdk::Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("p", "").unwrap();
        let model = Arc::new(
            ark_model::MockProvider::new("m", vec![]).with_fallback(|_| ark_model::Completion {
                content: "ok".into(),
                tool_calls: vec![],
                usage: ark_model::Usage::default(),
            }),
        );
        let o = Orchestrator::builder(&ark, &project)
            .configure_models(move |b| b.provider("m", model as Arc<dyn ark_model::Provider>))
            .build()
            .unwrap();
        (dir, o)
    }

    /// A turn of `alfred`: the person's own, a hand-off from another computer, or a group's.
    async fn turn(o: &Orchestrator, kind: &str) -> TaskRecord {
        let chat = o.start_thread("alfred").unwrap();
        let mut spec = TaskSpec::new(kind).thread(&chat);
        match kind {
            "own" => spec.person = true,
            "handed" => spec.handed = Some(ark_core::ExecutionMode::Auto),
            _ => spec.group_turn = true,
        }
        o.run("alfred", spec).await.unwrap()
    }

    /// The refusal of a turn that is not the person's: `agents.start` also says that the work
    /// was not handed over.
    fn not_the_persons(action: &str, said: &str) -> bool {
        let why = AgentsError::NotPersonTurn.to_string();
        match action {
            START => said.contains(&why) && said.contains("did not get the work"),
            _ => said == why,
        }
    }

    #[tokio::test]
    async fn agents_list_runs_only_on_the_persons_own_turn() {
        let (_dir, o) = world().await;
        o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
        let roster = Arc::new(Roster(Default::default()));
        let on = |task: &TaskRecord| AgentTools {
            orch: Arc::downgrade(&o.inner),
            agent: "alfred".into(),
            task: task.id.clone(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: false,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: Some(roster.clone()),
            manages_agents: None,
            moves_agents: None,
            reaches_agents: None,
        };
        let ctx = || ark_tools::RunCtx::new(&NoBlobs);
        let own = turn(&o, "own").await;
        let given = on(&own).run(AGENTS_LIST, json!({}), &ctx()).await;
        assert!(given.is_ok(), "{:?}", given.err());
        for kind in ["handed", "group"] {
            let t = turn(&o, kind).await;
            let refused = on(&t).run(AGENTS_LIST, json!({}), &ctx()).await;
            match refused {
                Err(AdapterError::Tool(said)) => {
                    assert_eq!(said, AgentsError::NotPersonTurn.to_string(), "{kind}")
                }
                other => panic!("{kind}: {:?}", other.map(|o| o.output)),
            }
        }
        // Another agent's turn is not this agent's.
        let mut other = on(&own);
        other.agent = "someone".into();
        assert!(other.run(AGENTS_LIST, json!({}), &ctx()).await.is_err());
        assert_eq!(roster.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn agents_permissions_is_prepared_and_run_only_on_the_persons_own_turn() {
        let (_dir, o) = world().await;
        o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
        let roster = Arc::new(Roster(Default::default()));
        let on = |task: &TaskRecord| AgentTools {
            orch: Arc::downgrade(&o.inner),
            agent: "alfred".into(),
            task: task.id.clone(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: false,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: Some(roster.clone()),
            moves_agents: None,
            reaches_agents: None,
        };
        let ctx = || ark_tools::RunCtx::new(&NoBlobs);
        let asked = json!({ "changes": [{
            "agent": "bot", "project": "p", "setting": "acts_alone", "to": "alone"
        }] });
        let own = turn(&o, "own").await;
        let reached = on(&own).prepare(AGENTS_PERMISSIONS, asked.clone()).await;
        assert_eq!(
            reached.err(),
            Some(AgentsError::Unavailable.to_string()),
            "the seam was asked"
        );
        for kind in ["handed", "group"] {
            let t = turn(&o, kind).await;
            let refused = on(&t).prepare(AGENTS_PERMISSIONS, asked.clone()).await;
            assert_eq!(
                refused.err(),
                Some(AgentsError::NotPersonTurn.to_string()),
                "{kind}"
            );
            let change = json!({ "changes": [] });
            match on(&t).run(AGENTS_PERMISSIONS, change, &ctx()).await {
                Err(AdapterError::Tool(said)) => {
                    assert_eq!(said, AgentsError::NotPersonTurn.to_string(), "{kind}")
                }
                other => panic!("{kind}: {:?}", other.map(|o| o.output)),
            }
        }
    }

    #[test]
    fn a_note_says_before_the_call_that_it_does_not_reach_another_computer() {
        let tools = AgentTools {
            orch: std::sync::Weak::new(),
            agent: "alfred".into(),
            task: "t".into(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: true,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: None,
            moves_agents: None,
            reaches_agents: None,
        };
        let offered = tools.actions();
        let note = offered.iter().find(|a| a.name == MESSAGE).unwrap();
        assert!(
            note.summary.contains("another computer, use agents.start"),
            "{}",
            note.summary
        );
    }

    #[test]
    fn acting_alone_is_asked_in_the_words_of_the_card() {
        let roster = Arc::new(Roster(Default::default()));
        let tools = AgentTools {
            orch: std::sync::Weak::new(),
            agent: "alfred".into(),
            task: "t".into(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: false,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: Some(roster),
            moves_agents: None,
            reaches_agents: None,
        };
        let offered = tools.actions();
        let permissions = offered
            .iter()
            .find(|a| a.name == AGENTS_PERMISSIONS)
            .unwrap();
        let to = &permissions.input_schema["properties"]["changes"]["items"]["properties"]["to"];
        assert_eq!(to["enum"], json!(["plan", "manual", "auto"]), "{to}");
        for words in ["auto", "manual"] {
            let ask: Ask = serde_json::from_value(json!({
                "agent": "a", "project": "p", "setting": "acts_alone", "to": words
            }))
            .unwrap();
            assert!(matches!(ask.want, Want::ActsAlone { .. }), "{words}");
        }
        let old: Ask = serde_json::from_value(json!({
            "agent": "a", "project": "p", "setting": "acts_alone", "to": "alone"
        }))
        .unwrap();
        assert!(
            matches!(old.want, Want::ActsAlone { to } if to.alone()),
            "a call written with the old word still reads"
        );
    }

    #[tokio::test]
    async fn a_rule_for_the_models_is_kept_and_undone() {
        let (_dir, o) = world().await;
        o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
        let own = turn(&o, "own").await;
        let tools = AgentTools {
            orch: Arc::downgrade(&o.inner),
            agent: "alfred".into(),
            task: own.id.clone(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: true,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: None,
            moves_agents: None,
            reaches_agents: None,
        };
        let ctx = || ark_tools::RunCtx::new(&NoBlobs);
        for change in [
            json!({ "plan": ["claude:opus"] }),
            json!({ "build": ["claude:sonnet"] }),
        ] {
            tools.run(PREFER, change, &ctx()).await.unwrap();
        }
        let kept = o.inner.preferences().unwrap();
        assert_eq!(kept.plan, ["claude:opus"]);
        assert_eq!(kept.build, ["claude:sonnet"]);
        tools
            .run(PREFER, json!({ "undo": true }), &ctx())
            .await
            .unwrap();
        let kept = o.inner.preferences().unwrap();
        assert_eq!(kept.plan, ["claude:opus"]);
        assert!(kept.build.is_empty());
    }

    #[tokio::test]
    async fn the_widened_paths_reach_the_app_only_on_the_persons_own_turn_and_are_checked_again_when_run(
    ) {
        let (_dir, o) = world().await;
        o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
        let roster = Arc::new(Roster(Default::default()));
        let on = |task: &TaskRecord| AgentTools {
            orch: Arc::downgrade(&o.inner),
            agent: "alfred".into(),
            task: task.id.clone(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: true,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: Some(roster.clone()),
            moves_agents: Some(roster.clone()),
            reaches_agents: Some(roster.clone()),
        };
        let ctx = || ark_tools::RunCtx::new(&NoBlobs);
        let calls = [
            (
                AGENTS_MOVE,
                json!({ "agent": "bot", "project": "p", "folder": "/work" }),
            ),
            (CREATE, json!({ "name": "n", "role": "r", "project": "q" })),
            (START, json!({ "to": "bot in q", "objective": "o" })),
            (MESSAGE, json!({ "to": "bot in q", "text": "t" })),
        ];
        let own = turn(&o, "own").await;
        let baseline = roster.0.load(std::sync::atomic::Ordering::SeqCst);
        for (action, input) in &calls {
            let before = roster.0.load(std::sync::atomic::Ordering::SeqCst);
            let reached = match *action {
                AGENTS_MOVE => on(&own).prepare(action, input.clone()).await.err(),
                _ => match on(&own).run(action, input.clone(), &ctx()).await {
                    Err(AdapterError::Tool(said)) => Some(said),
                    _ => None,
                },
            };
            assert_ne!(
                reached,
                Some(AgentsError::NotPersonTurn.to_string()),
                "{action} on the person's turn"
            );
            // CREATE and START need a turn still open (a creation room, a stand-in task); this
            // turn has ended, so they stop before the app. `agents_reach.rs` counts them.
            let reaches = if [CREATE, START].contains(action) {
                0
            } else {
                1
            };
            assert_eq!(
                roster.0.load(std::sync::atomic::Ordering::SeqCst),
                before + reaches,
                "{action} reached the app {reaches} times"
            );
        }
        let reached = roster.0.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(reached, baseline + 2, "move and message reached the app");
        for kind in ["handed", "group"] {
            let t = turn(&o, kind).await;
            for (action, input) in &calls {
                match on(&t).run(action, input.clone(), &ctx()).await {
                    Err(AdapterError::Tool(said)) => {
                        assert!(not_the_persons(action, &said), "{kind} {action}: {said}")
                    }
                    other => panic!("{kind} {action}: {:?}", other.map(|o| o.output)),
                }
            }
            let refused = on(&t).prepare(AGENTS_MOVE, calls[0].1.clone()).await;
            assert_eq!(
                refused.err(),
                Some(AgentsError::NotPersonTurn.to_string()),
                "{kind} prepare"
            );
        }
        assert_eq!(
            roster.0.load(std::sync::atomic::Ordering::SeqCst),
            reached,
            "a turn that is not the person's reached the app"
        );
    }

    #[tokio::test]
    async fn a_name_in_the_asking_agents_own_project_takes_the_path_of_this_project() {
        let (_dir, o) = world().await;
        o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
        o.spawn(AgentSpec::new("bot").model("m")).await.unwrap();
        let roster = Arc::new(Roster(Default::default()));
        let far = Arc::new(Far(Default::default()));
        o.set_others(far.clone());
        let own = turn(&o, "own").await;
        let tools = AgentTools {
            orch: Arc::downgrade(&o.inner),
            agent: "alfred".into(),
            task: own.id.clone(),
            delegates: Vec::new(),
            contacts: vec![("bot".into(), String::new())],
            can_create: false,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: None,
            moves_agents: None,
            reaches_agents: Some(roster.clone()),
        };
        let ctx = ark_tools::RunCtx::new(&NoBlobs);
        let said = tools
            .run(MESSAGE, json!({ "to": "bot in P", "text": "hi" }), &ctx)
            .await
            .unwrap();
        assert_eq!(said.output["to"], "bot", "{:?}", said.output);
        assert_eq!(roster.0.load(std::sync::atomic::Ordering::SeqCst), 0);
        let refused = tools
            .run(MESSAGE, json!({ "to": "nobody in P", "text": "hi" }), &ctx)
            .await;
        assert!(
            matches!(refused, Err(AdapterError::BadInput { .. })),
            "{:?}",
            refused.as_ref().map(|o| &o.output)
        );
        let refused = tools
            .run(
                START,
                json!({ "to": "nobody in P", "objective": "o" }),
                &ctx,
            )
            .await;
        assert!(
            matches!(&refused, Err(AdapterError::Tool(said)) if said.contains("did not get the work")),
            "{:?}",
            refused.as_ref().map(|o| &o.output)
        );
        assert_eq!(roster.0.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(far.0.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// A computer that would take any name: it is asked only for names not placed in the
    /// asking agent's own project.
    struct Far(std::sync::atomic::AtomicUsize);

    #[async_trait::async_trait]
    impl crate::others::OtherAgents for Far {
        async fn listed(&self, _: &str, _: &str, _: &str) -> Vec<crate::others::OtherAgent> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![crate::others::OtherAgent {
                name: "nobody".into(),
                title: String::new(),
                place: "far".into(),
            }]
        }
        async fn start(&self, _: crate::others::Handoff) -> Result<(), String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        async fn message(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &crate::others::OtherAgent,
            _: &str,
        ) -> Result<(), String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_widened_paths_need_the_agents_tools_to_name_them_as_well_as_the_persons_turn() {
        let (_dir, o) = world().await;
        o.spawn(
            AgentSpec::new("alfred")
                .model("m")
                .tools(["agents.list", "board.*"]),
        )
        .await
        .unwrap();
        let roster = Arc::new(Roster(Default::default()));
        let on = |task: &TaskRecord| AgentTools {
            orch: Arc::downgrade(&o.inner),
            agent: "alfred".into(),
            task: task.id.clone(),
            delegates: Vec::new(),
            contacts: Vec::new(),
            can_create: true,
            schedule: None,
            comes_back: false,
            opens_chat: false,
            lists_agents: None,
            manages_agents: None,
            moves_agents: Some(roster.clone()),
            reaches_agents: Some(roster.clone()),
        };
        let own = turn(&o, "own").await;
        let ctx = || ark_tools::RunCtx::new(&NoBlobs);
        for (action, input) in [
            (
                AGENTS_MOVE,
                json!({ "changes": [{ "agent": "b", "project": "p", "setting": "folder", "to": "/w" }] }),
            ),
            (CREATE, json!({ "name": "n", "role": "r", "project": "q" })),
            (START, json!({ "to": "bot in q", "objective": "o" })),
            (MESSAGE, json!({ "to": "bot in q", "text": "t" })),
        ] {
            match on(&own).run(action, input, &ctx()).await {
                Err(AdapterError::Tool(said)) => {
                    assert!(not_the_persons(action, &said), "{action}: {said}")
                }
                other => panic!("{action}: {:?}", other.map(|o| o.output)),
            }
        }
    }

    #[tokio::test]
    async fn only_the_persons_own_turn_of_an_agent_the_tools_name_may_list_agents() {
        let (_dir, o) = world().await;
        let alfred = o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
        let limited = o
            .spawn(AgentSpec::new("limited").model("m").tools(["board.*"]))
            .await
            .unwrap();
        let mut program = alfred.clone();
        program.spec.model = Some("agent:claude".into());
        let own = turn(&o, "own").await;
        assert!(crate::orchestrator::may_use_persons_agents(
            &own,
            &alfred,
            AGENTS_LIST
        ));
        assert!(!crate::orchestrator::may_use_persons_agents(
            &own,
            &limited,
            AGENTS_LIST
        ));
        assert!(program.on_program(), "the model names an agent program");
        assert!(!crate::orchestrator::may_use_persons_agents(
            &own,
            &program,
            AGENTS_LIST
        ));
        for kind in ["handed", "group"] {
            let t = turn(&o, kind).await;
            assert!(
                !crate::orchestrator::may_use_persons_agents(&t, &alfred, AGENTS_LIST),
                "{kind}"
            );
        }
    }

    #[test]
    fn changing_the_model_rules_waits_for_the_person_also_in_auto() {
        let action = super::prefer_action();
        assert!(action.person_only && action.ask_each_time);
    }
}
