//! What an application declares: agents ([`AgentSpec`]) and the work it hands them
//! ([`TaskSpec`]), each with an optional [`Budget`].

use ark_core::RuleBinding;
use ark_runtime::AgentProfile;
use serde::{Deserialize, Serialize};

/// The longest [`AgentSpec::standing`], in characters.
pub const STANDING_MAX_CHARS: usize = 4000;

/// How an agent another agent created is shown: its name as a person writes it (`lucia` is
/// "Lucia", `spanish-writer` is "Spanish Writer").
pub(crate) fn display_title(name: &str) -> String {
    name.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A logical agent: its identity, instructions, tools, permissions and model. Each agent
/// gets its own context (a child project of the orchestrator's project) and its own model
/// session.
#[derive(Clone, Serialize, Deserialize)]
pub struct AgentSpec {
    /// Unique within the orchestrator: how other agents and the graph name it.
    pub name: String,
    /// Display metadata. Does not change routing or the agent profile.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// How the app draws it (an avatar key the app chose). Display metadata, opaque to ARK.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub look: String,
    /// One line on what it does, shown to agents that may delegate to it.
    #[serde(default)]
    pub role: String,
    /// Its persona and method. Empty: the orchestrator's base profile instructions.
    #[serde(default)]
    pub instructions: String,
    /// What the person told this agent to be or always do, kept as its own block after the
    /// base instructions. At most [`STANDING_MAX_CHARS`] characters.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub standing: String,
    /// `provider:model` (`claude:sonnet`, `codex`, `ollama:qwen3:4b`). `None`: the
    /// orchestrator's default model.
    #[serde(default)]
    pub model: Option<String>,
    /// What it does, for a model ARK chooses (`model` is `auto`, ADR 0187).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<ark_model::pick::Work>,
    /// Limits on that choice: words no picked model may hold, and the only providers allowed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only: Vec<String>,
    /// Patterns of the application's actions it may use (`fs.read`, `fs.*`, `*`). Empty:
    /// none.
    #[serde(default = "all_tools")]
    pub tools: Vec<String>,
    /// Agents it may delegate to and message (`*`: any). Its parent may always be messaged.
    #[serde(default)]
    pub delegates_to: Vec<String>,
    /// Run state-changing actions without asking. Off: they go to the orchestrator's
    /// approval gate, or are refused when there is none.
    #[serde(default)]
    pub allow_mutate: bool,
    /// The agent this one belongs to, for a hierarchy. Topology only; permissions are
    /// `delegates_to`.
    #[serde(default)]
    pub parent: Option<String>,
    /// The budget of its tasks when the task sets none.
    #[serde(default)]
    pub budget: Budget,
    /// Offer the diagram tool (`diagram.create`, `diagram.read`).
    #[serde(default)]
    pub diagrams: bool,
    /// The groups it belongs to (ids, [`crate::group`]). Members of one group may message and
    /// start each other, never delegate, and follow the group's rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// The skills it may read (`*`: all, else names; empty: none). Their catalog rides in each
    /// task's first message; their instructions load with `skills.read`
    /// ([`ark_runtime::skills`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Override the orchestrator's planner and critic settings for this agent.
    #[serde(default)]
    pub planner: Option<bool>,
    #[serde(default)]
    pub critic: Option<bool>,
    /// A profile the application registered with
    /// [`OrchestratorBuilder::profile`](crate::OrchestratorBuilder::profile), by name. Unlike
    /// `profile` it is stored, so a front-end can choose it and it survives a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    /// The program outside ARK that made it (ADR 0163), empty for the person's own agents. A
    /// program changes only agents it made.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub made_by: String,
    /// A full profile (capabilities, distillers, knowledge) instead of the orchestrator's
    /// base profile. `instructions` still replaces its persona when set. Not persisted.
    #[serde(skip)]
    pub profile: Option<AgentProfile>,
}

impl std::fmt::Debug for AgentSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentSpec")
            .field("name", &self.name)
            .field("role", &self.role)
            .field("model", &self.model)
            .field("tools", &self.tools)
            .field("delegates_to", &self.delegates_to)
            .field("parent", &self.parent)
            .field("profile_name", &self.profile_name)
            .field("skills", &self.skills)
            .finish_non_exhaustive()
    }
}

fn all_tools() -> Vec<String> {
    vec!["*".into()]
}

impl AgentSpec {
    /// The name the person reads: the title they gave, else the name.
    pub fn shown(&self) -> &str {
        if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        }
    }

    pub fn new(name: impl Into<String>) -> Self {
        AgentSpec {
            name: name.into(),
            title: String::new(),
            description: String::new(),
            look: String::new(),
            role: String::new(),
            instructions: String::new(),
            standing: String::new(),
            model: None,
            work: None,
            never: Vec::new(),
            only: Vec::new(),
            tools: all_tools(),
            delegates_to: Vec::new(),
            allow_mutate: false,
            parent: None,
            budget: Budget::default(),
            diagrams: false,
            planner: None,
            critic: None,
            profile_name: None,
            made_by: String::new(),
            profile: None,
            skills: Vec::new(),
            groups: Vec::new(),
        }
    }
    pub fn role(mut self, r: impl Into<String>) -> Self {
        self.role = r.into();
        self
    }
    pub fn instructions(mut self, i: impl Into<String>) -> Self {
        self.instructions = i.into();
        self
    }
    pub fn standing(mut self, text: impl Into<String>) -> Self {
        self.standing = text.into();
        self
    }
    pub fn model(mut self, spec: impl Into<String>) -> Self {
        self.model = Some(spec.into());
        self
    }
    /// The application actions it may use (patterns, see [`ark_tools::action_matches`]).
    pub fn tools<S: Into<String>>(mut self, patterns: impl IntoIterator<Item = S>) -> Self {
        self.tools = patterns.into_iter().map(Into::into).collect();
        self
    }
    pub fn delegates_to<S: Into<String>>(mut self, agents: impl IntoIterator<Item = S>) -> Self {
        self.delegates_to = agents.into_iter().map(Into::into).collect();
        self
    }
    /// The skills it may read: names, or `*` for every skill of the project and the store.
    pub fn skills<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.skills = names.into_iter().map(Into::into).collect();
        self
    }
    pub fn allow_mutate(mut self, yes: bool) -> Self {
        self.allow_mutate = yes;
        self
    }
    pub fn parent(mut self, p: impl Into<String>) -> Self {
        self.parent = Some(p.into());
        self
    }
    pub fn budget(mut self, b: Budget) -> Self {
        self.budget = b;
        self
    }
    pub fn diagrams(mut self, yes: bool) -> Self {
        self.diagrams = yes;
        self
    }
    pub fn planner(mut self, yes: bool) -> Self {
        self.planner = Some(yes);
        self
    }
    pub fn critic(mut self, yes: bool) -> Self {
        self.critic = Some(yes);
        self
    }
    pub fn profile(mut self, p: AgentProfile) -> Self {
        self.profile = Some(p);
        self
    }
    /// Start from the profile the application registered under `name`.
    pub fn profile_named(mut self, name: impl Into<String>) -> Self {
        self.profile_name = Some(name.into());
        self
    }

    /// Whether it may delegate to or message `other`.
    pub fn may_contact(&self, other: &str) -> bool {
        other != self.name
            && (self.parent.as_deref() == Some(other)
                || self.delegates_to.iter().any(|d| d == "*" || d == other))
    }

    /// A new agent of the person's: with no list of its own it works with every agent of the
    /// project (ADR 0189). A list somebody wrote stays.
    pub(crate) fn of_the_person(mut self) -> Self {
        if self.delegates_to.is_empty() {
            self.delegates_to = vec!["*".into()];
        }
        self
    }

    /// The spec of an agent this one creates. It keeps what bounds its creator (model, tools,
    /// budget, profile, skills, whether it asks) and nothing that is the creator's own: display metadata,
    /// standing role, contacts and groups.
    pub(crate) fn colleague(
        &self,
        name: &str,
        role: &str,
        instructions: &str,
        standing: &str,
    ) -> AgentSpec {
        AgentSpec {
            name: name.to_string(),
            title: String::new(),
            description: String::new(),
            look: String::new(),
            role: role.to_string(),
            instructions: instructions.to_string(),
            standing: standing.to_string(),
            work: None,
            delegates_to: Vec::new(),
            groups: Vec::new(),
            parent: Some(self.name.clone()),
            ..self.clone()
        }
    }

    /// Whether `other` is in a group it is in.
    pub fn shares_group(&self, other: &AgentSpec) -> bool {
        self.groups.iter().any(|g| other.groups.contains(g))
    }

    /// Whether it may hand tasks to `other`.
    pub fn may_delegate(&self, other: &str) -> bool {
        other != self.name && self.delegates_to.iter().any(|d| d == "*" || d == other)
    }

    /// Whether it may delegate at all.
    pub fn delegates(&self) -> bool {
        !self.delegates_to.is_empty()
    }
}

/// Tokens, model calls and minutes of silence an unattended run has by default.
pub const UNATTENDED_TOKENS: u64 = 4_000_000;
pub const UNATTENDED_MODEL_CALLS: u32 = 250;
pub const UNATTENDED_MINUTES: u64 = 90;

/// Limits on one task. Unset limits are not enforced.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// Reasoning steps (the harness forces an answer at the limit).
    #[serde(default)]
    pub max_steps: Option<usize>,
    /// New tokens across the task's model calls: prompt not read from the provider's cache,
    /// plus completion. Passing it stops the task and fails it.
    #[serde(default)]
    pub max_tokens: Option<u64>,
    #[serde(default)]
    pub max_model_calls: Option<u32>,
    /// The longest the run may do nothing, in seconds: no text, no model call, no action, and
    /// none in a task it delegated. A run that works is not ended by the clock (ADR 0172).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Tasks it may delegate.
    #[serde(default)]
    pub max_delegations: Option<u32>,
}

impl Budget {
    pub fn steps(mut self, n: usize) -> Self {
        self.max_steps = Some(n);
        self
    }
    pub fn tokens(mut self, n: u64) -> Self {
        self.max_tokens = Some(n);
        self
    }
    pub fn model_calls(mut self, n: u32) -> Self {
        self.max_model_calls = Some(n);
        self
    }
    pub fn timeout_secs(mut self, s: u64) -> Self {
        self.timeout_secs = Some(s);
        self
    }
    pub fn delegations(mut self, n: u32) -> Self {
        self.max_delegations = Some(n);
        self
    }
    /// What a scheduled run has where its task and agent set nothing (ADR 0154).
    /// The step limit is a ceiling; time, tokens and model calls are what bound the run.
    pub fn unattended() -> Budget {
        Budget {
            max_steps: Some(ark_runtime::DEFAULT_STEPS),
            max_tokens: Some(UNATTENDED_TOKENS),
            max_model_calls: Some(UNATTENDED_MODEL_CALLS),
            timeout_secs: Some(UNATTENDED_MINUTES * 60),
            max_delegations: None,
        }
    }

    /// The budget of an unattended run: the task's, else the agent's, else
    /// [`unattended`](Self::unattended), then cut to the ceilings whatever either one says.
    pub fn resolve(task: &Budget, agent: &Budget) -> Budget {
        task.or(agent).or(&Budget::unattended()).clamped()
    }

    /// `self` with steps, model calls, tokens and time cut to the most an unattended run may
    /// have.
    pub fn clamped(mut self) -> Budget {
        self.max_steps = self.max_steps.map(|n| n.min(ark_runtime::DEFAULT_STEPS));
        self.max_model_calls = self.max_model_calls.map(|n| n.min(UNATTENDED_MODEL_CALLS));
        self.max_tokens = self.max_tokens.map(|n| n.min(UNATTENDED_TOKENS));
        self.timeout_secs = self.timeout_secs.map(|n| n.min(UNATTENDED_MINUTES * 60));
        self
    }
    /// `self` where set, else `fallback`.
    pub fn or(&self, fallback: &Budget) -> Budget {
        Budget {
            max_steps: self.max_steps.or(fallback.max_steps),
            max_tokens: self.max_tokens.or(fallback.max_tokens),
            max_model_calls: self.max_model_calls.or(fallback.max_model_calls),
            timeout_secs: self.timeout_secs.or(fallback.timeout_secs),
            max_delegations: self.max_delegations.or(fallback.max_delegations),
        }
    }
}

/// A piece of work for one agent: what to achieve and the minimum it needs to know.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TaskSpec {
    pub objective: String,
    /// The title of the card made for it ([`crate::board::TITLE`]); without one the card's
    /// title comes from the objective.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What the agent needs to know beyond the objective. The agent does not see the
    /// conversation of whoever created the task, only this.
    #[serde(default)]
    pub context: String,
    /// Artifacts (ids) the agent may use. They are added to its context.
    #[serde(default)]
    pub artifacts: Vec<String>,
    /// Tasks that must finish first. Their results are added to the brief.
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub budget: Option<Budget>,
    /// Attempts when the model or the runtime fails (not when the agent answers). Default 1.
    /// A failure no try can fix (out of credit) is not tried again.
    #[serde(default)]
    pub max_attempts: Option<u32>,
    /// The wait before the next attempt, doubling at each one. Default half a second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_delay_ms: Option<u64>,
    /// Rule sets bound to this task only.
    #[serde(default)]
    pub rules: Vec<RuleBinding>,
    /// The board item it works on (`w-…`): the item follows the task (see [`crate::board`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// A chat (session id) the result is posted into when the task ends: a scheduled run
    /// reports to the chat that asked for the schedule (`ark_runtime::session::Post`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_to: Option<String>,
    /// The work that handed it off (a chat's turn, `ark_tools::RunCtx::work`), so a later turn
    /// that continues that work finds it instead of handing it off again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    /// One of the agent's own conversations (a session in its scope) to run in. `None`: its
    /// default conversation. Conversations of one agent run at the same time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Its result is the agent's own next message in the chat it reports to, not a result card
    /// ([`ark_runtime::PostKind::Message`]). Set by `work.later` (ADR 0118).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply: bool,
    /// Made by `work.later` (ADR 0123). Never read from a client's task: it decides whether the
    /// work follows its chat's mode.
    #[serde(skip)]
    pub later: bool,
    /// Made by `agents.open_chat` (ADR 0152): the first turn of a chat the agent opened on
    /// another model. Never read from a client's task.
    #[serde(skip)]
    pub opened: bool,
    /// A group chat's driver submitted this as a member's turn (ADR 0113). With `person`, it is
    /// what makes a task a chat turn that may hand work off (`work.later`, ADR 0118).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub group_turn: bool,
    /// The person typed this in a chat with the agent. Set by the front-end's send path only;
    /// it decides whether the task is offered `role.set` (ADR 0116).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub person: bool,
    /// The mode of the sending turn, for work handed on from another computer (ADR 0140). Set
    /// only by the host, never read from a client's task. Such a turn is a chat turn that is
    /// not the person's own: it runs in the stricter of this mode and its chat's.
    #[serde(skip)]
    pub handed: Option<ark_core::ExecutionMode>,
    /// An agent on another computer handed it on. `handed` is also set for another project of
    /// this one, which the Vault serves and another computer's agent never does (ADR 0179).
    /// Set only by the host, and kept with a schedule: it can only take away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_computer: bool,
    /// Whose it is (ADR 0149), kept with a schedule. Set by the runtime from who is calling,
    /// never by a client.
    #[serde(default, skip_serializing_if = "StartedBy::is_unsaid")]
    pub started_by: StartedBy,
    /// Pictures the person attached (project files, at most 8, 3.5 MB each). Admitted only
    /// from the person's own message (ADR 0121): every other path refuses them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    /// The earlier run of a schedule this one continues (ADR 0154): the changes that run made
    /// are not made again. Set by the schedule, never by a client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_run: Option<Box<str>>,
    /// The program outside ARK that asked for this work (ADR 0163), by the name of its token;
    /// empty when the work started here. Such a task and everything it delegates asks before it
    /// changes anything unless the person set the agent to act without asking, whatever they
    /// allowed before, runs in a chat of its own, and sends no messages into other agents'
    /// running work.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub outside: String,
    /// Files the task must leave in the project folder (ADR 0159): relative paths or simple
    /// globs (`*`, `?`, `**`). A run that closes without one of them written since the task
    /// started fails and says which.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect: Vec<String>,
}

/// Whose a piece of work or a message is, as the runtime knew when it was made (ADR 0149).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    /// Kept by a version that did not write it.
    #[default]
    Unsaid,
    /// The owner of this ARK, from any computer of theirs.
    Owner,
    /// Somebody else, or nobody the runtime knows.
    Other,
}

impl StartedBy {
    pub(crate) fn of(owners: bool) -> Self {
        match owners {
            true => StartedBy::Owner,
            false => StartedBy::Other,
        }
    }

    /// Whoever makes the running call.
    pub(crate) fn caller() -> Self {
        Self::of(ark_runtime::per_agent::owners_call())
    }

    pub(crate) fn is_unsaid(&self) -> bool {
        *self == StartedBy::Unsaid
    }
}

impl TaskSpec {
    /// Whether the schedule kept with this is the owner's. One from before the runtime wrote
    /// whose it is was made here, unless it says another computer asked for it.
    pub(crate) fn owners(&self) -> bool {
        match self.started_by {
            StartedBy::Owner => true,
            StartedBy::Other => false,
            StartedBy::Unsaid => !self.from_computer,
        }
    }

    pub fn new(objective: impl Into<String>) -> Self {
        TaskSpec {
            objective: objective.into(),
            ..Default::default()
        }
    }
    pub fn context(mut self, c: impl Into<String>) -> Self {
        self.context = c.into();
        self
    }
    /// An empty one is none.
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(title.trim().to_string()).filter(|t| !t.is_empty());
        self
    }
    pub fn artifacts<S: Into<String>>(mut self, ids: impl IntoIterator<Item = S>) -> Self {
        self.artifacts = ids.into_iter().map(Into::into).collect();
        self
    }
    pub fn after<S: Into<String>>(mut self, tasks: impl IntoIterator<Item = S>) -> Self {
        self.after = tasks.into_iter().map(Into::into).collect();
        self
    }
    pub fn budget(mut self, b: Budget) -> Self {
        self.budget = Some(b);
        self
    }
    pub fn attempts(mut self, n: u32) -> Self {
        self.max_attempts = Some(n.max(1));
        self
    }
    /// Wait `ms` before the second attempt, twice that before the third, and so on.
    pub fn retry_after(mut self, ms: u64) -> Self {
        self.retry_delay_ms = Some(ms);
        self
    }
    pub fn rules(mut self, r: RuleBinding) -> Self {
        self.rules.push(r);
        self
    }
    /// Work on a board item: it moves with this task.
    pub fn item(mut self, id: impl Into<String>) -> Self {
        self.item = Some(id.into());
        self
    }
    /// Handed off by `work` ([`TaskSpec::work`]).
    pub fn work(mut self, work: impl Into<String>) -> Self {
        self.work = Some(work.into());
        self
    }
    /// Post the result into the chat `session` when the task ends.
    pub fn report_to(mut self, session: impl Into<String>) -> Self {
        self.report_to = Some(session.into());
        self
    }
    /// Run in the agent's conversation `session` ([`TaskSpec::thread`]).
    pub fn thread(mut self, session: impl Into<String>) -> Self {
        self.thread = Some(session.into());
        self
    }
    /// The files the task must leave ([`TaskSpec::expect`]).
    pub fn expect<S: Into<String>>(mut self, paths: impl IntoIterator<Item = S>) -> Self {
        self.expect = paths.into_iter().map(Into::into).collect();
        self
    }
    /// The pictures the person attached ([`TaskSpec::images`]).
    pub fn images<S: Into<String>>(mut self, paths: impl IntoIterator<Item = S>) -> Self {
        self.images = paths.into_iter().map(Into::into).collect();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_from_before_look_reads_and_writes_without_it() {
        let old: AgentSpec = serde_json::from_str(r#"{"name":"writer","title":"Writer"}"#).unwrap();
        assert_eq!(old.look, "");
        assert!(serde_json::to_value(&old).unwrap().get("look").is_none());
        let mut new = old.clone();
        new.look = "arch-green".into();
        let back: AgentSpec = serde_json::from_value(serde_json::to_value(&new).unwrap()).unwrap();
        assert_eq!(back.look, "arch-green");
    }

    #[test]
    fn contacts_follow_permissions_and_parent() {
        let a = AgentSpec::new("lead").delegates_to(["w1"]);
        assert!(a.may_contact("w1"));
        assert!(!a.may_contact("w2"));
        assert!(!a.may_contact("lead"), "never itself");
        let w = AgentSpec::new("w1").parent("lead");
        assert!(w.may_contact("lead"));
        assert!(!w.delegates());
        assert!(AgentSpec::new("x")
            .delegates_to(["*"])
            .may_contact("anyone"));
    }

    #[test]
    fn budgets_fall_back_field_by_field() {
        let task = Budget::default().tokens(100);
        let agent = Budget::default().tokens(5).steps(3);
        let b = task.or(&agent);
        assert_eq!(b.max_tokens, Some(100));
        assert_eq!(b.max_steps, Some(3));
    }

    #[test]
    fn an_unattended_budget_fills_only_what_task_and_agent_leave_unset() {
        let task = Budget::default().tokens(1_000);
        let agent = Budget::default().tokens(5).steps(30).timeout_secs(60);
        let b = Budget::resolve(&task, &agent);
        assert_eq!(b.max_tokens, Some(1_000), "the task wins");
        assert_eq!(b.max_steps, Some(30), "then the agent");
        assert_eq!(b.timeout_secs, Some(60));
        assert_eq!(
            b.max_model_calls,
            Some(UNATTENDED_MODEL_CALLS),
            "then the defaults"
        );
        let all = Budget::resolve(&Budget::default(), &Budget::default());
        assert_eq!(all, Budget::unattended());
        assert_eq!(all.max_steps, Some(ark_runtime::DEFAULT_STEPS));
        assert_eq!(all.max_tokens, Some(4_000_000));
        assert_eq!(all.timeout_secs, Some(90 * 60));
    }

    #[test]
    fn an_agents_own_budget_cannot_lift_an_unattended_run_past_the_ceilings() {
        let agent = Budget::default()
            .steps(5_000)
            .tokens(90_000_000)
            .model_calls(10_000)
            .timeout_secs(48 * 3600);
        let b = Budget::resolve(&Budget::default(), &agent);
        assert_eq!(b.max_steps, Some(ark_runtime::DEFAULT_STEPS));
        assert_eq!(b.max_tokens, Some(UNATTENDED_TOKENS));
        assert_eq!(b.max_model_calls, Some(UNATTENDED_MODEL_CALLS));
        assert_eq!(b.timeout_secs, Some(UNATTENDED_MINUTES * 60));
        let b = Budget::resolve(&Budget::default().steps(7_000), &Budget::default());
        assert_eq!(b.max_steps, Some(ark_runtime::DEFAULT_STEPS));
    }

    #[test]
    fn a_requested_budget_is_cut_to_the_unattended_ceilings() {
        let cut = Budget::default()
            .tokens(9_000_000)
            .timeout_secs(10 * 3600)
            .clamped();
        assert_eq!(cut.max_tokens, Some(UNATTENDED_TOKENS));
        assert_eq!(cut.timeout_secs, Some(UNATTENDED_MINUTES * 60));
        let small = Budget::default().tokens(10).timeout_secs(60).clamped();
        assert_eq!((small.max_tokens, small.timeout_secs), (Some(10), Some(60)));
    }
}

#[cfg(test)]
mod model_choice_tests {
    use super::AgentSpec;

    #[test]
    fn a_spec_saved_before_work_and_limits_still_loads() {
        let mut old = serde_json::to_value(AgentSpec::new("w").model("auto")).unwrap();
        for added in ["work", "never", "only"] {
            assert!(
                old.as_object_mut().unwrap().remove(added).is_none(),
                "an unset {added} is not stored"
            );
        }
        let spec: AgentSpec = serde_json::from_value(old).unwrap();
        assert_eq!(spec.work, None);
        assert!(spec.never.is_empty() && spec.only.is_empty());
    }
}
