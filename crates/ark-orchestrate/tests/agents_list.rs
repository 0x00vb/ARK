//! An agent the person asks on their own turn lists the person's agents in every project
//! (`agents.list`, ADR 0175). It is offered only on that turn, and loaded when the model asks.
//! Scripted models only.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_core::ExecutionMode;
use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::persons_agents::{
    AgentsError, Applied, Ask, Asker, Change, ChatMode, Lowering, Made, Named, NewAgent,
    PersonAgent, PersonsAgents, Resolved, Started,
};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::{json, Value};

struct Seen {
    id: String,
    replies: Mutex<VecDeque<Completion>>,
    /// Per request: the system prompt, the messages, the tools offered.
    requests: Mutex<Vec<(String, String, Vec<ToolDef>)>>,
}

impl Seen {
    fn new(id: &str, replies: Vec<Completion>) -> Arc<Self> {
        Arc::new(Seen {
            id: id.into(),
            replies: Mutex::new(replies.into()),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn push(&self, more: Vec<Completion>) {
        self.replies.lock().unwrap().extend(more);
    }

    fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    /// The system prompt and messages of request `n`, which hold the capability index.
    fn said_in(&self, n: usize) -> String {
        let r = self.requests.lock().unwrap();
        format!("{}\n{}", r[n].0, r[n].1)
    }

    /// Whether the capability index of request `n` names `name`.
    fn indexed(&self, n: usize, name: &str) -> bool {
        self.said_in(n).contains(name)
    }

    /// Whether request `n` carries the schema of `name`, so the model can call it.
    fn callable(&self, n: usize, name: &str) -> bool {
        self.requests.lock().unwrap()[n]
            .2
            .iter()
            .any(|t| t.name == name)
    }

    /// The first request made for `agent`'s task.
    fn first_for(&self, agent: &str) -> usize {
        let mark = format!("You are the agent \"{agent}\"");
        (0..self.count())
            .find(|n| self.said_in(*n).contains(&mark))
            .unwrap_or_else(|| panic!("no request for {agent}"))
    }
}

#[async_trait::async_trait]
impl Provider for Seen {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let said = messages
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.requests
            .lock()
            .unwrap()
            .push((system.to_string(), said, tools.to_vec()));
        Ok(self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| answer("done")))
    }

    fn describe(&self) -> String {
        self.id.clone()
    }
}

fn answer(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::measured(10, 5),
    }
}

fn call(name: &str, args: Value) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c0".into(),
            name: name.into(),
            arguments: args,
        }],
        usage: Usage::measured(10, 5),
    }
}

fn said(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.person = true;
    t
}

/// The person's agents as the app reports them, and how many times it was asked.
struct Roster {
    result: Result<Vec<PersonAgent>, AgentsError>,
    asked: AtomicUsize,
}

impl Roster {
    fn of(result: Result<Vec<PersonAgent>, AgentsError>) -> Arc<Self> {
        Arc::new(Roster {
            result,
            asked: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl PersonsAgents for Roster {
    async fn list(&self) -> Result<Vec<PersonAgent>, AgentsError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.result.clone()
    }

    async fn resolve_permissions(&self, _: &Asker, _: &[Ask]) -> Result<Resolved, AgentsError> {
        Err(AgentsError::Unavailable)
    }

    async fn apply_permissions(
        &self,
        _: &Asker,
        _: Vec<Change>,
        _: Vec<Lowering>,
    ) -> Result<Applied, AgentsError> {
        Err(AgentsError::Unavailable)
    }

    async fn create_in(&self, _: NewAgent) -> Result<Made, AgentsError> {
        Err(AgentsError::Unavailable)
    }

    async fn start_in(
        &self,
        _: &Asker,
        _: &Named,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<Started, AgentsError> {
        Err(AgentsError::Unavailable)
    }

    async fn message_in(&self, _: &Asker, _: &Named, _: &str) -> Result<bool, AgentsError> {
        Err(AgentsError::Unavailable)
    }
}

fn agent(name: &str, project: &str, computer: &str, mode: ExecutionMode) -> PersonAgent {
    PersonAgent {
        name: name.into(),
        id: None,
        project: project.into(),
        folder: None,
        model: Some("m".into()),
        chats: vec![ChatMode {
            chat: "Weekly plan".into(),
            mode: Some(mode),
        }],
        acts_alone: false,
        groups: Vec::new(),
        computer: computer.into(),
        away: false,
    }
}

fn everyone() -> Vec<PersonAgent> {
    let mut cmo = agent("redagro-cmo", "redagro", "macbook", ExecutionMode::Auto);
    cmo.folder = Some("/work/redagro/marketing".into());
    cmo.groups = vec!["Board".into()];
    cmo.acts_alone = true;
    vec![
        agent("alfred", "home", "this mac", ExecutionMode::Manual),
        cmo,
        agent("redagro-sales", "redagro", "macbook", ExecutionMode::Plan),
    ]
}

fn setup(model: Arc<Seen>) -> (tempfile::TempDir, Ark, Orchestrator) {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| b.provider("m", model as Arc<dyn Provider>))
        .build()
        .unwrap();
    (dir, ark, o)
}

async fn alfred(o: &Orchestrator) {
    o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
}

async fn settled(o: &Orchestrator, agent: &str) {
    for _ in 0..500 {
        let tasks: Vec<TaskRecord> = o.tasks().into_iter().filter(|t| t.owner == agent).collect();
        if !tasks.is_empty() && tasks.iter().all(|t| t.state.is_final()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{agent} did not finish");
}

fn last_call(o: &Orchestrator, task: &str) -> ToolCallRecord {
    o.task(task)
        .unwrap()
        .tool_calls
        .into_iter()
        .rfind(|c| ["agents.list", "agents.usage"].contains(&c.action.as_str()))
        .expect("the model called an agents read")
}

/// What the last `agents.list` call of `task` gave.
fn output_of(ark: &Ark, o: &Orchestrator, task: &str) -> Value {
    let call = last_call(o, task);
    let store = &ark.engine().store;
    store
        .list_projects()
        .unwrap()
        .iter()
        .find_map(|p| store.get_invocation(&p.id, &call.invocation).unwrap())
        .expect("the invocation is stored")
        .output
}

fn loads_then_lists() -> Vec<Completion> {
    vec![
        call("load_action", json!({ "name": "agents.list" })),
        call("agents.list", json!({})),
        answer("Alfred and two bots."),
    ]
}

#[tokio::test]
async fn the_persons_own_turn_reads_how_much_of_each_plan_is_used() {
    let m = Seen::new(
        "m",
        vec![
            call("load_action", json!({ "name": "agents.usage" })),
            call("agents.usage", json!({})),
            answer("Nothing used yet."),
        ],
    );
    let (_dir, ark, o) = setup(m.clone());
    o.set_persons_agents(Roster::of(Ok(everyone())));
    alfred(&o).await;
    let t = o
        .run("alfred", said("how much of my plan is used?"))
        .await
        .unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);

    assert!(m.indexed(0, "agents.usage"));
    assert_eq!(last_call(&o, &t.id).ok, Some(true));
    let output = output_of(&ark, &o, &t.id);
    assert!(output["today"].is_i64(), "{output}");
    assert!(output["plans"].is_array(), "{output}");
}

#[tokio::test]
async fn the_persons_own_turn_loads_agents_list_and_sees_every_project_and_computer() {
    let m = Seen::new("m", loads_then_lists());
    let (_dir, ark, o) = setup(m.clone());
    let roster = Roster::of(Ok(everyone()));
    o.set_persons_agents(roster.clone());
    alfred(&o).await;
    let t = o.run("alfred", said("who are my agents?")).await.unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);

    // Named in the index at first; its schema comes with load_action.
    assert!(m.indexed(0, "agents.list"));
    assert!(!m.callable(0, "agents.list"));
    assert!(m.callable(1, "agents.list"));

    assert_eq!(last_call(&o, &t.id).ok, Some(true));
    let output = output_of(&ark, &o, &t.id);
    let listed = output["agents"].as_array().expect("agents is a list");
    assert_eq!(listed.len(), 3);
    let cmo = listed
        .iter()
        .find(|a| a["name"] == "redagro-cmo")
        .expect("an agent of another project");
    assert_eq!(cmo["project"], "redagro");
    assert_eq!(cmo["computer"], "macbook");
    assert_eq!(cmo["chats"][0]["mode"], "Auto");
    assert_eq!(cmo["acts_alone"], true);
    assert_eq!(cmo["groups"][0], "Board");
    assert_eq!(cmo["folder"], "/work/redagro/marketing");
    let sales = listed
        .iter()
        .find(|a| a["name"] == "redagro-sales")
        .unwrap();
    assert_eq!(sales["chats"][0]["mode"], "Plan");
    let alfred = listed.iter().find(|a| a["name"] == "alfred").unwrap();
    assert_eq!(
        alfred["chats"][0]["mode"], "Ask first",
        "the model reads the app's words, never `manual`"
    );
    assert!(sales.get("folder").is_none(), "no folder is left out");
    assert!(
        alfred.get("acts_alone").is_none(),
        "an agent that asks outside its chats says nothing the model could read as its chats' mode"
    );

    assert_eq!(roster.asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn it_is_offered_only_on_the_persons_own_turn() {
    let m = Seen::new("m", vec![]);
    let (_dir, _ark, o) = setup(m.clone());
    o.set_persons_agents(Roster::of(Ok(everyone())));
    alfred(&o).await;
    // Both or neither.
    let offered = |n: usize| {
        let has = m.indexed(n, "agents.list");
        assert_eq!(m.indexed(n, "plugins.offer"), has, "{}", m.said_in(n));
        has
    };
    o.spawn(
        AgentSpec::new("lead")
            .model("m")
            .allow_mutate(true)
            .delegates_to(["worker"]),
    )
    .await
    .unwrap();
    o.spawn(AgentSpec::new("worker").model("m").parent("lead"))
        .await
        .unwrap();

    o.run("alfred", said("hi")).await.unwrap();
    assert!(offered(0), "the person's own turn has it");

    // Work another computer handed on is a chat turn, and not the person's own.
    let chat = o.start_thread("alfred").unwrap();
    let mut handed = TaskSpec::new("a hand-off").thread(&chat);
    handed.handed = Some(ExecutionMode::Auto);
    let before = m.count();
    o.run("alfred", handed).await.unwrap();
    assert!(!offered(before), "a handed turn");

    // A scheduled run of something the person said is not their turn either.
    let s = o
        .schedule(
            "alfred",
            said("a scheduled request"),
            When::every_minutes(10),
        )
        .unwrap();
    let before = m.count();
    let run = o.tick_schedules(s.next_ms().unwrap()).await.remove(0);
    settled(&o, "alfred").await;
    assert!(o.task(&run).unwrap().person, "the run carries the flag");
    assert!(!offered(before), "a scheduled run");

    // A delegated task is not the person's, though its delegator's turn is.
    m.push(vec![
        call(
            "agents.delegate",
            json!({ "to": "worker", "objective": "look" }),
        ),
        answer("worker done"),
        answer("lead done"),
    ]);
    let before = m.count();
    o.run("lead", said("go")).await.unwrap();
    assert!(offered(before), "the delegator's own turn");
    let worker = m.first_for("worker");
    assert!(worker > before);
    assert!(!offered(worker), "a delegated task");
}

#[tokio::test]
async fn an_agent_whose_tools_do_not_name_it_is_not_offered_it() {
    let m = Seen::new("m", vec![]);
    let (_dir, _ark, o) = setup(m.clone());
    o.set_persons_agents(Roster::of(Ok(everyone())));
    o.spawn(AgentSpec::new("limited").model("m").tools(["board.*"]))
        .await
        .unwrap();
    o.run("limited", said("hi")).await.unwrap();
    assert!(!m.indexed(0, "agents.list"));
}

#[tokio::test]
async fn without_the_app_filling_the_seam_nothing_is_offered() {
    let m = Seen::new("m", vec![]);
    let (_dir, _ark, o) = setup(m.clone());
    alfred(&o).await;
    o.run("alfred", said("hi")).await.unwrap();
    assert!(!m.indexed(0, "agents.list"));
}

#[tokio::test]
async fn a_refusal_of_the_seam_ends_the_call_and_not_the_turn() {
    let m = Seen::new("m", loads_then_lists());
    let (_dir, _ark, o) = setup(m.clone());
    o.set_persons_agents(Roster::of(Err(AgentsError::Unavailable)));
    alfred(&o).await;
    let t = o.run("alfred", said("who are my agents?")).await.unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);
    assert_eq!(last_call(&o, &t.id).ok, Some(false));
}

#[tokio::test]
async fn at_most_fifty_agents_come_at_once_and_the_rest_are_counted() {
    let many: Vec<PersonAgent> = (0..53)
        .map(|n| {
            let name = format!("bot-{n}");
            agent(&name, "redagro", "macbook", ExecutionMode::Manual)
        })
        .collect();
    let m = Seen::new("m", loads_then_lists());
    let (_dir, ark, o) = setup(m.clone());
    o.set_persons_agents(Roster::of(Ok(many)));
    alfred(&o).await;
    let t = o.run("alfred", said("who are my agents?")).await.unwrap();
    let output = output_of(&ark, &o, &t.id);
    let listed = output["agents"].as_array().unwrap();
    assert_eq!(listed.len(), 50);
    assert_eq!(listed[0]["name"], "bot-0", "the seam's order is kept");
    assert_eq!(output["more"], 3);
}

#[tokio::test]
async fn an_agent_on_another_computer_shows_no_mode_and_says_when_it_is_away() {
    let mut far = agent("keeper", "redagro", "macbook", ExecutionMode::Auto);
    far.chats[0].mode = None;
    far.away = true;
    let m = Seen::new("m", loads_then_lists());
    let (_dir, ark, o) = setup(m.clone());
    let near = agent("near", "home", "this mac", ExecutionMode::Plan);
    o.set_persons_agents(Roster::of(Ok(vec![far, near])));
    alfred(&o).await;
    let t = o.run("alfred", said("who are my agents?")).await.unwrap();
    let output = output_of(&ark, &o, &t.id);
    let listed = output["agents"].as_array().unwrap();
    assert_eq!(listed[0]["away"], true);
    assert!(listed[0]["chats"][0].get("mode").is_none());
    assert!(
        listed[1].get("away").is_none(),
        "an agent that answers has no flag"
    );
    assert!(output.get("more").is_none());
}

/// A turn that is not the person's own calls `agents.list` without loading it first: the model
/// is told there is no such action, and the app is never asked.
async fn direct_call_on(turn: impl FnOnce(&Orchestrator) -> TaskSpec) {
    let m = Seen::new("m", vec![call("agents.list", json!({})), answer("done")]);
    let (_dir, _ark, o) = setup(m.clone());
    let roster = Roster::of(Ok(everyone()));
    o.set_persons_agents(roster.clone());
    alfred(&o).await;
    let spec = turn(&o);
    let t = o.run("alfred", spec).await.unwrap();
    assert!(!m.indexed(0, "agents.list"), "it is not even named");
    assert!(o.task(&t.id).unwrap().state.is_final());
    let after = m.first_for("alfred") + 1;
    assert!(m.count() > after, "the model was told how its call went");
    assert!(
        !m.said_in(after).contains("redagro-cmo"),
        "and was not given the list"
    );
    assert_eq!(roster.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_handed_turn_calling_agents_list_directly_never_gets_the_list() {
    direct_call_on(|o| {
        let chat = o.start_thread("alfred").unwrap();
        let mut handed = TaskSpec::new("a hand-off").thread(&chat);
        handed.handed = Some(ExecutionMode::Auto);
        handed
    })
    .await;
}

#[tokio::test]
async fn a_group_turn_calling_agents_list_directly_never_gets_the_list() {
    direct_call_on(|o| {
        let chat = o.start_thread("alfred").unwrap();
        let mut group = TaskSpec::new("a group chat brief").thread(&chat);
        group.group_turn = true;
        group
    })
    .await;
}
