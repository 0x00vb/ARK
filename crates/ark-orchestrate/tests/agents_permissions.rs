//! An agent the person asks on their own turn changes the person's other agents, after the
//! person allows it on one card (`agents.permissions`, ADR 0175). It is offered only on that
//! turn, never runs on another, and runs with what the person was shown. Scripted models only.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ark_core::{ApprovalItem, ExecutionMode, ItemChange};
use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::persons_agents::{
    AgentsError, Applied, Ask, Asker, Change, Fixed, Lowering, Made, Named, NewAgent, PersonAgent,
    PersonsAgents, Resolved, Started,
};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::{json, Value};

struct Seen {
    replies: Mutex<VecDeque<Completion>>,
    /// Per request: the system prompt and the messages.
    requests: Mutex<Vec<String>>,
}

impl Seen {
    fn new(replies: Vec<Completion>) -> Arc<Self> {
        Arc::new(Seen {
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

    fn said_in(&self, n: usize) -> String {
        self.requests.lock().unwrap()[n].clone()
    }

    fn indexed(&self, n: usize, name: &str) -> bool {
        self.said_in(n).contains(name)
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
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let said = messages
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.requests
            .lock()
            .unwrap()
            .push(format!("{system}\n{said}"));
        Ok(self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| answer("done")))
    }

    fn describe(&self) -> String {
        "m".into()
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

fn change() -> Change {
    Change {
        agent: "redagro-cmo".into(),
        project: "p-redagro".into(),
        what: Fixed::ChatMode {
            chat: "General".into(),
            chat_id: "s-1".into(),
            from: ExecutionMode::Manual,
            to: ExecutionMode::Auto,
        },
    }
}

fn row() -> ApprovalItem {
    ApprovalItem {
        agent: "redagro-cmo".into(),
        title: "Redagro CMO".into(),
        look: String::new(),
        place: None,
        chats: vec![ItemChange {
            title: "General".into(),
            before: "Ask first".into(),
            after: "Auto".into(),
        }],
        more: 0,
        note: None,
    }
}

/// The app's side: what it reads for a call, what it applies, and how often it was asked.
struct Desk {
    resolve: Result<Resolved, AgentsError>,
    left: Vec<AgentsError>,
    resolved: AtomicUsize,
    applied: Mutex<Vec<(Asker, Vec<Change>)>>,
    sent_far: Mutex<Vec<Lowering>>,
}

impl Desk {
    fn new(resolve: Result<Resolved, AgentsError>) -> Arc<Self> {
        Arc::new(Desk {
            resolve,
            left: Vec::new(),
            resolved: AtomicUsize::new(0),
            applied: Mutex::new(Vec::new()),
            sent_far: Mutex::new(Vec::new()),
        })
    }

    fn reads(&self) -> usize {
        self.resolved.load(Ordering::SeqCst)
    }

    fn applies(&self) -> usize {
        self.applied.lock().unwrap().len()
    }
}

fn shown() -> Result<Resolved, AgentsError> {
    Ok(Resolved {
        changes: vec![change()],
        far: Vec::new(),
        items: vec![row()],
    })
}

#[async_trait::async_trait]
impl PersonsAgents for Desk {
    async fn list(&self) -> Result<Vec<PersonAgent>, AgentsError> {
        Ok(Vec::new())
    }

    async fn resolve_permissions(&self, _: &Asker, _: &[Ask]) -> Result<Resolved, AgentsError> {
        self.resolved.fetch_add(1, Ordering::SeqCst);
        self.resolve.clone()
    }

    async fn apply_permissions(
        &self,
        by: &Asker,
        changes: Vec<Change>,
        far: Vec<Lowering>,
    ) -> Result<Applied, AgentsError> {
        self.applied
            .lock()
            .unwrap()
            .push((by.clone(), changes.clone()));
        self.sent_far.lock().unwrap().extend(far.clone());
        Ok(Applied {
            record: (!changes.is_empty()).then(|| "ac-1".into()),
            far,
            changed: changes
                .into_iter()
                .filter(|c| {
                    !self.left.iter().any(
                        |e| matches!(e, AgentsError::ChangedSince { agent } if *agent == c.agent),
                    )
                })
                .collect(),
            left: self.left.clone(),
        })
    }

    fn title_of(&self, _project: &str, agent: &str) -> String {
        match agent {
            "redagro-cmo" => "Redagro CMO".into(),
            other => other.into(),
        }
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

/// Records each question and answers with `decision`.
struct Person {
    asked: Mutex<Vec<ApprovalRequest>>,
    decision: ApprovalDecision,
}

#[async_trait::async_trait]
impl Approver for Person {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        self.asked.lock().unwrap().push(request.clone());
        self.decision
    }
}

fn setup(
    model: Arc<Seen>,
    desk: Arc<Desk>,
    decision: ApprovalDecision,
) -> (tempfile::TempDir, Ark, Orchestrator, Arc<Person>) {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let person = Arc::new(Person {
        asked: Mutex::new(Vec::new()),
        decision,
    });
    let o = Orchestrator::builder(&ark, &project)
        .approvals(Arc::new(ApprovalGate::new(person.clone())))
        .configure_models(move |b| b.provider("m", model as Arc<dyn Provider>))
        .build()
        .unwrap();
    o.set_persons_agents(desk);
    (dir, ark, o, person)
}

async fn alfred(o: &Orchestrator) {
    o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
}

fn asks() -> Value {
    json!({ "changes": [{
        "agent": "redagro-cmo", "project": "redagro", "setting": "chat_mode",
        "chat": "General", "to": "auto"
    }] })
}

fn loads_then_changes() -> Vec<Completion> {
    vec![
        call("load_action", json!({ "name": "agents.permissions" })),
        call("agents.permissions", asks()),
        answer("done"),
    ]
}

fn output_of(ark: &Ark, o: &Orchestrator, task: &str) -> (Option<bool>, Value) {
    let call = o
        .task(task)
        .unwrap()
        .tool_calls
        .into_iter()
        .rfind(|c| c.action == "agents.permissions")
        .expect("the model called agents.permissions");
    let store = &ark.engine().store;
    let invocation = store
        .list_projects()
        .unwrap()
        .iter()
        .find_map(|p| store.get_invocation(&p.id, &call.invocation).unwrap())
        .expect("the invocation is stored");
    (call.ok, invocation.output)
}

#[tokio::test]
async fn the_person_is_asked_on_one_card_and_what_runs_is_what_they_were_shown() {
    let m = Seen::new(loads_then_changes());
    let desk = Desk::new(shown());
    let (_dir, ark, o, person) = setup(m.clone(), desk.clone(), ApprovalDecision::AllowOnce);
    alfred(&o).await;
    // The chat of a new agent starts in Auto: the card still asks.
    let t = o
        .run("alfred", said("put the redagro bots in auto"))
        .await
        .unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);

    let asked = person.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "one card for the whole call");
    let card = &asked[0];
    assert_eq!(card.action, "agents.permissions");
    assert!(card.ask_each_time, "no Always: nothing remembers this");
    assert_eq!(card.items, vec![row()]);
    assert_eq!(
        card.input,
        json!({ "changes": [change()], "far": [] }),
        "the card holds the call with the values read for it, not the model's words"
    );

    let applied = desk.applied.lock().unwrap().clone();
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0].0.agent, "alfred");
    assert_eq!(applied[0].1, vec![change()]);
    let (ok, output) = output_of(&ark, &o, &t.id);
    assert_eq!(ok, Some(true));
    assert_eq!(output["change"], "ac-1");
    assert_eq!(
        output["agents"],
        json!(["Redagro CMO"]),
        "the model gets the title the person gave, as the sidebar shows it"
    );
}

fn lowering() -> Lowering {
    Lowering {
        agent: "redagro-ceo".into(),
        title: "Redagro CEO".into(),
        project: "p-redagro".into(),
        place: "macbook".into(),
        chats: vec!["General".into()],
        not_changed: Vec::new(),
    }
}

#[tokio::test]
async fn an_agent_on_another_computer_goes_to_ask_first_on_the_same_card_and_has_no_undo() {
    let m = Seen::new(loads_then_changes());
    let desk = Desk::new(Ok(Resolved {
        changes: Vec::new(),
        far: vec![lowering()],
        items: vec![row()],
    }));
    let (_dir, ark, o, person) = setup(m, desk.clone(), ApprovalDecision::AllowOnce);
    alfred(&o).await;
    let t = o
        .run("alfred", said("put the redagro bots in ask first"))
        .await
        .unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);
    let asked = person.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].input,
        json!({ "changes": [], "far": [lowering()] }),
        "the card holds what is sent, as it was shown"
    );
    assert_eq!(desk.sent_far.lock().unwrap().clone(), vec![lowering()]);
    let (ok, output) = output_of(&ark, &o, &t.id);
    assert_eq!(ok, Some(true));
    assert_eq!(output["change"], Value::Null, "nothing here to put back");
    assert_eq!(output["agents"], json!([]));
    assert_eq!(
        output["far"],
        json!([{ "agent": "Redagro CEO", "place": "macbook", "chats": ["General"], "not_changed": [] }])
    );
}

#[test]
fn an_agent_left_on_another_computer_is_told_in_kinds_a_card_reads() {
    for (error, kind) in [
        (
            AgentsError::NoAnswer {
                agent: "Redagro CEO".into(),
                place: "macbook".into(),
            },
            "no_answer",
        ),
        (
            AgentsError::ClockOff {
                agent: "Redagro CEO".into(),
                place: "macbook".into(),
            },
            "clock",
        ),
        (
            AgentsError::NotThere {
                agent: "Redagro CEO".into(),
                place: "macbook".into(),
            },
            "not_changed",
        ),
        (
            AgentsError::NotKnown {
                agent: "Redagro CEO".into(),
                place: "macbook".into(),
            },
            "unknown",
        ),
    ] {
        let left = error.left_json();
        assert_eq!(left["kind"], kind);
        assert_eq!(left["agent"], "Redagro CEO");
        assert_eq!(left["place"], "macbook");
    }
}

#[tokio::test]
async fn not_now_changes_nothing() {
    let m = Seen::new(loads_then_changes());
    let desk = Desk::new(shown());
    let (_dir, _ark, o, person) = setup(m, desk.clone(), ApprovalDecision::Deny);
    alfred(&o).await;
    let t = o
        .run("alfred", said("put the redagro bots in auto"))
        .await
        .unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);
    assert_eq!(person.asked.lock().unwrap().len(), 1);
    assert_eq!(desk.applies(), 0);
    let call = o
        .task(&t.id)
        .unwrap()
        .tool_calls
        .into_iter()
        .rfind(|c| c.action == "agents.permissions")
        .expect("the model called agents.permissions");
    assert_ne!(call.ok, Some(true), "a refused call did not run");
}

#[tokio::test]
async fn a_call_the_app_refuses_is_never_asked_and_the_model_is_told_why() {
    for (refusal, said_to_model) in [
        (AgentsError::Itself, "cannot change its own chats"),
        (AgentsError::NoSuchAgent, "read agents.list again"),
        (
            AgentsError::Refused {
                place: "macbook".into(),
            },
            "in a chat on macbook",
        ),
    ] {
        let m = Seen::new(loads_then_changes());
        let desk = Desk::new(Err(refusal.clone()));
        let (_dir, _ark, o, person) = setup(m.clone(), desk.clone(), ApprovalDecision::AllowOnce);
        alfred(&o).await;
        let t = o.run("alfred", said("put yourself in auto")).await.unwrap();
        assert!(t.error.is_none(), "{:?}", t.error);
        assert_eq!(desk.reads(), 1, "{refusal:?}");
        assert!(
            person.asked.lock().unwrap().is_empty(),
            "no card: {refusal:?}"
        );
        assert_eq!(desk.applies(), 0, "{refusal:?}");
        let last = m.said_in(m.count() - 1);
        assert!(last.contains("refused:"), "{last}");
        assert!(last.contains(said_to_model), "{refusal:?}: {last}");
    }
}

#[test]
fn the_refusal_for_changing_itself_says_only_what_is_true() {
    let said = AgentsError::Itself.to_string();
    assert!(said.contains("cannot change its own chats"), "{said}");
    assert!(said.contains("Another agent can"), "{said}");
    assert!(!said.contains("from the app"), "{said}");
}

#[tokio::test]
async fn an_agent_left_as_it_was_is_named_in_what_the_model_gets() {
    let m = Seen::new(loads_then_changes());
    let mut desk = Desk::new(shown());
    Arc::get_mut(&mut desk).unwrap().left = vec![AgentsError::ChangedSince {
        agent: "redagro-cmo".into(),
    }];
    let (_dir, ark, o, _person) = setup(m, desk, ApprovalDecision::AllowOnce);
    alfred(&o).await;
    let t = o
        .run("alfred", said("put the redagro bots in auto"))
        .await
        .unwrap();
    let (_, output) = output_of(&ark, &o, &t.id);
    assert_eq!(output["agents"], json!([]));
    assert_eq!(output["left"][0]["agent"], "redagro-cmo");
    assert!(output["left"][0]["why"]
        .as_str()
        .unwrap()
        .contains("was changed since"));
}

#[tokio::test]
async fn it_is_offered_only_on_the_persons_own_turn() {
    let m = Seen::new(vec![]);
    let desk = Desk::new(shown());
    let (_dir, _ark, o, _person) = setup(m.clone(), desk, ApprovalDecision::AllowOnce);
    alfred(&o).await;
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
    assert!(
        m.indexed(0, "agents.permissions"),
        "the person's own turn has it"
    );

    let chat = o.start_thread("alfred").unwrap();
    let mut handed = TaskSpec::new("a hand-off").thread(&chat);
    handed.handed = Some(ExecutionMode::Auto);
    let before = m.count();
    o.run("alfred", handed).await.unwrap();
    assert!(!m.indexed(before, "agents.permissions"), "a handed turn");

    let chat = o.start_thread("alfred").unwrap();
    let mut group = TaskSpec::new("a group chat brief").thread(&chat);
    group.group_turn = true;
    let before = m.count();
    o.run("alfred", group).await.unwrap();
    assert!(!m.indexed(before, "agents.permissions"), "a group turn");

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
    assert!(
        m.indexed(before, "agents.permissions"),
        "the delegator's own turn"
    );
    let worker = m.first_for("worker");
    assert!(!m.indexed(worker, "agents.permissions"), "a delegated task");
}

/// A turn that is not the person's own calls `agents.permissions` without loading it: the app is
/// never asked, nobody is asked, and nothing changes.
async fn direct_call_on(turn: impl FnOnce(&Orchestrator) -> TaskSpec) {
    let m = Seen::new(vec![call("agents.permissions", asks()), answer("done")]);
    let desk = Desk::new(shown());
    let (_dir, _ark, o, person) = setup(m.clone(), desk.clone(), ApprovalDecision::AllowOnce);
    alfred(&o).await;
    let spec = turn(&o);
    let t = o.run("alfred", spec).await.unwrap();
    assert!(o.task(&t.id).unwrap().state.is_final());
    assert_eq!(desk.reads(), 0);
    assert_eq!(desk.applies(), 0);
    assert!(person.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_handed_turn_calling_it_directly_changes_nothing() {
    direct_call_on(|o| {
        let chat = o.start_thread("alfred").unwrap();
        let mut handed = TaskSpec::new("a hand-off").thread(&chat);
        handed.handed = Some(ExecutionMode::Auto);
        handed
    })
    .await;
}

#[tokio::test]
async fn a_group_turn_calling_it_directly_changes_nothing() {
    direct_call_on(|o| {
        let chat = o.start_thread("alfred").unwrap();
        let mut group = TaskSpec::new("a group chat brief").thread(&chat);
        group.group_turn = true;
        group
    })
    .await;
}

#[tokio::test]
async fn a_delegated_task_calling_it_directly_changes_nothing() {
    let m = Seen::new(vec![
        call(
            "agents.delegate",
            json!({ "to": "worker", "objective": "look" }),
        ),
        call("agents.permissions", asks()),
        answer("worker done"),
        answer("lead done"),
    ]);
    let desk = Desk::new(shown());
    let (_dir, _ark, o, person) = setup(m, desk.clone(), ApprovalDecision::AllowOnce);
    o.spawn(AgentSpec::new("lead").model("m").delegates_to(["worker"]))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("worker").model("m").parent("lead"))
        .await
        .unwrap();
    o.run("lead", said("go")).await.unwrap();
    assert_eq!(desk.reads(), 0);
    assert_eq!(desk.applies(), 0);
    assert!(person.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_whose_tools_do_not_name_it_is_not_offered_it() {
    let m = Seen::new(vec![]);
    let desk = Desk::new(shown());
    let (_dir, _ark, o, _person) = setup(m.clone(), desk, ApprovalDecision::AllowOnce);
    o.spawn(AgentSpec::new("limited").model("m").tools(["agents.list"]))
        .await
        .unwrap();
    o.run("limited", said("hi")).await.unwrap();
    assert!(m.indexed(0, "agents.list"));
    assert!(!m.indexed(0, "agents.permissions"));
}

#[tokio::test]
async fn the_record_of_a_change_is_deleted_on_the_tick_after_thirty_days() {
    let m = Seen::new(vec![]);
    let (_dir, ark, o, _person) = setup(m, Desk::new(shown()), ApprovalDecision::AllowOnce);
    let by = Asker {
        project: "p-team".into(),
        agent: "alfred".into(),
        chat: None,
    };
    let kept = ark_orchestrate::agent_change::AgentChange::new(by, vec![change()]);
    kept.keep(&ark.engine().store).unwrap();
    let day = 24 * 60 * 60 * 1000;
    o.tick_schedules(kept.at_ms + 29 * day).await;
    assert!(
        ark_orchestrate::agent_change::AgentChange::read(&ark.engine().store, &kept.id, kept.at_ms)
            .unwrap()
            .is_some(),
        "kept for thirty days"
    );
    o.tick_schedules(kept.at_ms + 31 * day).await;
    assert!(ark
        .engine()
        .store
        .get_record("agent_change", &kept.id)
        .unwrap()
        .is_none());
}
