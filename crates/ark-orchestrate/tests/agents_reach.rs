//! An agent the person asks on their own turn moves the person's agents, makes agents in other
//! projects and starts work and leaves notes there (`agents.move`, and `agents.create`,
//! `agents.start`, `agents.message` widened to other projects, ADR 0175). Every path is offered
//! only on that turn and checked again when it runs. Scripted models only.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ark_core::{ApprovalItem, ExecutionMode, ItemChange};
use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::persons_agents::{
    AgentsError, Applied, Ask, Asker, Change, Fixed, Lowering, Made, Named, NewAgent, PersonAgent,
    PersonsAgents, Resolved, Started, Want,
};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::{json, Value};

struct Seen {
    replies: Mutex<VecDeque<Completion>>,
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

fn moved() -> Change {
    Change {
        agent: "redagro-cmo".into(),
        project: "p-redagro".into(),
        what: Fixed::Folder {
            from: None,
            to: Some("/work/redagro".into()),
            new: false,
        },
    }
}

fn row() -> ApprovalItem {
    ApprovalItem {
        agent: "redagro-cmo".into(),
        title: String::new(),
        look: String::new(),
        place: None,
        chats: vec![ItemChange {
            title: "Folder".into(),
            before: "/work/home".into(),
            after: "/work/redagro".into(),
        }],
        more: 0,
        note: None,
    }
}

/// One `start_in` the app was asked.
#[derive(Clone)]
struct StartCall {
    to: Named,
    objective: String,
    context: String,
    request: String,
    stand_in: String,
}

/// The app's side: what it was asked and what it did.
#[derive(Default)]
struct Desk {
    read: Mutex<Vec<Vec<Ask>>>,
    applied: Mutex<Vec<Vec<Change>>>,
    created: Mutex<Vec<NewAgent>>,
    started: Mutex<Vec<StartCall>>,
    messaged: Mutex<Vec<(Named, String)>>,
    refusing: Mutex<Option<AgentsError>>,
    /// What `list` gives: the person's agents.
    listed: Mutex<Vec<PersonAgent>>,
    /// Where `create_in` really makes the agent, when a test needs it counted.
    makes_in: Mutex<Option<Orchestrator>>,
    reads: AtomicUsize,
}

impl Desk {
    fn new() -> Arc<Self> {
        Arc::new(Desk::default())
    }

    fn untouched(&self) -> bool {
        self.reads.load(Ordering::SeqCst) == 0
            && self.applied.lock().unwrap().is_empty()
            && self.created.lock().unwrap().is_empty()
            && self.started.lock().unwrap().is_empty()
            && self.messaged.lock().unwrap().is_empty()
    }

    fn refuse(&self) -> Result<(), AgentsError> {
        self.refusing.lock().unwrap().clone().map_or(Ok(()), Err)
    }
}

#[async_trait::async_trait]
impl PersonsAgents for Desk {
    async fn list(&self) -> Result<Vec<PersonAgent>, AgentsError> {
        Ok(self.listed.lock().unwrap().clone())
    }

    async fn resolve_permissions(&self, _: &Asker, asks: &[Ask]) -> Result<Resolved, AgentsError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.read.lock().unwrap().push(asks.to_vec());
        self.refuse()?;
        Ok(Resolved {
            changes: vec![moved()],
            far: Vec::new(),
            items: vec![row()],
        })
    }

    async fn apply_permissions(
        &self,
        _: &Asker,
        changes: Vec<Change>,
        _: Vec<Lowering>,
    ) -> Result<Applied, AgentsError> {
        self.applied.lock().unwrap().push(changes.clone());
        Ok(Applied {
            record: Some("ac-1".into()),
            changed: changes,
            far: Vec::new(),
            left: Vec::new(),
        })
    }

    async fn create_in(&self, new: NewAgent) -> Result<Made, AgentsError> {
        self.refuse()?;
        let made = Made {
            agent: new.spec.name.clone(),
            project: new.project.clone(),
            folder: new.folder.clone(),
        };
        let there = self.makes_in.lock().unwrap().clone();
        if let Some(o) = there {
            o.spawn_made_by(new.spec.clone(), &new.task, &new.root)
                .await
                .unwrap();
        }
        self.created.lock().unwrap().push(new);
        Ok(made)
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
        self.refuse()?;
        self.started.lock().unwrap().push(StartCall {
            to: to.clone(),
            objective: objective.into(),
            context: context.into(),
            request: request.into(),
            stand_in: stand_in.into(),
        });
        assert_eq!(by.agent, "alfred");
        Ok(Started {
            agent: to.agent.clone(),
            project: to.project.clone(),
        })
    }

    async fn message_in(&self, _: &Asker, to: &Named, text: &str) -> Result<bool, AgentsError> {
        self.refuse()?;
        self.messaged
            .lock()
            .unwrap()
            .push((to.clone(), text.into()));
        Ok(false)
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

fn setup(model: Arc<Seen>, desk: Arc<Desk>) -> (tempfile::TempDir, Ark, Orchestrator, Arc<Person>) {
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
        decision: ApprovalDecision::AllowOnce,
    });
    let o = Orchestrator::builder(&ark, &project)
        .approvals(Arc::new(ApprovalGate::new(person.clone())))
        .configure_models(move |b| b.provider("m", model as Arc<dyn Provider>))
        .build()
        .unwrap();
    o.set_persons_agents(desk);
    (dir, ark, o, person)
}

/// Alfred acts alone, and so does what he makes.
async fn alfred(o: &Orchestrator) {
    o.spawn(AgentSpec::new("alfred").model("m").allow_mutate(true))
        .await
        .unwrap();
}

fn move_args(folder: &str) -> Value {
    json!({ "agent": "redagro-cmo", "project": "redagro", "folder": folder })
}

fn create_args() -> Value {
    json!({
        "name": "ops-bot", "role": "keeps the books",
        "project": "redagro", "folder": "/work/redagro/ops"
    })
}

fn person_agent(name: &str, project: &str) -> PersonAgent {
    PersonAgent {
        name: name.into(),
        id: None,
        project: project.into(),
        folder: None,
        model: None,
        chats: Vec::new(),
        acts_alone: false,
        groups: Vec::new(),
        computer: "this computer".into(),
        away: false,
    }
}

fn start_args() -> Value {
    json!({ "to": "redagro-cmo in redagro", "objective": "report", "context": "weekly" })
}

fn message_args() -> Value {
    json!({ "to": "redagro-cmo in redagro", "text": "the report is due" })
}

fn output_of(ark: &Ark, o: &Orchestrator, task: &str, action: &str) -> (Option<bool>, Value) {
    let call = o
        .task(task)
        .unwrap()
        .tool_calls
        .into_iter()
        .rfind(|c| c.action == action)
        .unwrap_or_else(|| panic!("the model called {action}"));
    let store = &ark.engine().store;
    let invocation = store
        .list_projects()
        .unwrap()
        .iter()
        .find_map(|p| store.get_invocation(&p.id, &call.invocation).unwrap())
        .expect("the invocation is stored");
    (call.ok, invocation.output)
}

fn loads(action: &str) -> Completion {
    call("load_action", json!({ "name": action }))
}

#[tokio::test]
async fn the_person_is_asked_on_one_card_to_move_an_agent_and_what_runs_is_what_they_were_shown() {
    let m = Seen::new(vec![
        loads("agents.move"),
        call("agents.move", move_args("/work/redagro")),
        answer("done"),
    ]);
    let desk = Desk::new();
    let (_dir, ark, o, person) = setup(m, desk.clone());
    alfred(&o).await;
    // Alfred acts alone and his chat is in Auto: the card still asks.
    let t = o
        .run("alfred", said("move the cmo to the redagro folder"))
        .await
        .unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);

    let asked = person.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "one card for the move");
    assert_eq!(asked[0].action, "agents.move");
    assert!(asked[0].ask_each_time, "no Always: nothing remembers this");
    assert_eq!(asked[0].items, vec![row()]);
    assert_eq!(asked[0].input, json!({ "changes": [moved()], "far": [] }));

    assert_eq!(
        desk.read.lock().unwrap().clone(),
        vec![vec![Ask {
            agent: "redagro-cmo".into(),
            project: "redagro".into(),
            want: Want::Folder {
                to: "/work/redagro".into()
            },
        }]],
        "the app read the move the model named"
    );
    assert_eq!(desk.applied.lock().unwrap().clone(), vec![vec![moved()]]);
    let (ok, output) = output_of(&ark, &o, &t.id, "agents.move");
    assert_eq!(ok, Some(true));
    assert_eq!(output["change"], "ac-1");
    assert_eq!(output["agents"], json!(["redagro-cmo"]));
}

#[tokio::test]
async fn a_move_is_asked_once_a_turn_and_a_second_is_refused_before_the_app_reads_it() {
    let m = Seen::new(vec![
        loads("agents.move"),
        call("agents.move", move_args("/work/redagro")),
        call("agents.move", move_args("/work/other")),
        answer("done"),
    ]);
    let desk = Desk::new();
    let (_dir, _ark, o, person) = setup(m.clone(), desk.clone());
    alfred(&o).await;
    let t = o
        .run("alfred", said("move the cmo, then somewhere else"))
        .await
        .unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);
    assert_eq!(person.asked.lock().unwrap().len(), 1);
    assert_eq!(
        desk.reads.load(Ordering::SeqCst),
        1,
        "the second was not read"
    );
    assert_eq!(desk.applied.lock().unwrap().len(), 1);
    let last = m.said_in(m.count() - 1);
    assert!(last.contains("moved once in a turn"), "{last}");
}

#[tokio::test]
async fn a_move_the_app_refuses_is_never_asked_and_the_model_is_told_why() {
    for (refusal, said_to_model) in [
        (AgentsError::Itself, "cannot change its own chats"),
        (AgentsError::Folder, "that folder cannot be used"),
        (
            AgentsError::Refused {
                place: "macbook".into(),
            },
            "in a chat on macbook",
        ),
    ] {
        let m = Seen::new(vec![
            loads("agents.move"),
            call("agents.move", move_args("/work/redagro")),
            answer("done"),
        ]);
        let desk = Desk::new();
        *desk.refusing.lock().unwrap() = Some(refusal.clone());
        let (_dir, _ark, o, person) = setup(m.clone(), desk.clone());
        alfred(&o).await;
        let t = o.run("alfred", said("move it")).await.unwrap();
        assert!(t.error.is_none(), "{:?}", t.error);
        assert!(
            person.asked.lock().unwrap().is_empty(),
            "no card: {refusal:?}"
        );
        assert!(desk.applied.lock().unwrap().is_empty(), "{refusal:?}");
        let last = m.said_in(m.count() - 1);
        assert!(last.contains("refused:"), "{last}");
        assert!(last.contains(said_to_model), "{refusal:?}: {last}");
    }
}

/// Each path of this slice, called on a turn that is not the person's own without loading it:
/// the app is never reached, nobody is asked, nothing is made.
async fn direct_calls_on(turn: impl FnOnce(&Orchestrator) -> TaskSpec) {
    let m = Seen::new(vec![
        call("agents.move", move_args("/work/redagro")),
        call("agents.create", create_args()),
        call("agents.start", start_args()),
        call("agents.message", message_args()),
        answer("done"),
    ]);
    let desk = Desk::new();
    let (_dir, _ark, o, person) = setup(m, desk.clone());
    alfred(&o).await;
    let spec = turn(&o);
    let t = o.run("alfred", spec).await.unwrap();
    assert!(o.task(&t.id).unwrap().state.is_final());
    assert!(desk.untouched());
    assert!(person.asked.lock().unwrap().is_empty());
    assert!(
        o.agent("ops-bot").is_none(),
        "no agent was made in its place"
    );
}

#[tokio::test]
async fn a_handed_turn_calling_them_directly_reaches_nothing() {
    direct_calls_on(|o| {
        let chat = o.start_thread("alfred").unwrap();
        let mut handed = TaskSpec::new("a hand-off").thread(&chat);
        handed.handed = Some(ExecutionMode::Auto);
        handed
    })
    .await;
}

#[tokio::test]
async fn a_group_turn_calling_them_directly_reaches_nothing() {
    direct_calls_on(|o| {
        let chat = o.start_thread("alfred").unwrap();
        let mut group = TaskSpec::new("a group chat brief").thread(&chat);
        group.group_turn = true;
        group
    })
    .await;
}

#[tokio::test]
async fn a_delegated_task_calling_them_directly_reaches_nothing() {
    let m = Seen::new(vec![
        call(
            "agents.delegate",
            json!({ "to": "worker", "objective": "look" }),
        ),
        call("agents.move", move_args("/work/redagro")),
        call("agents.create", create_args()),
        call("agents.start", start_args()),
        call("agents.message", message_args()),
        answer("worker done"),
        answer("lead done"),
    ]);
    let desk = Desk::new();
    let (_dir, _ark, o, person) = setup(m, desk.clone());
    o.spawn(AgentSpec::new("lead").model("m").delegates_to(["worker"]))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("worker").model("m").parent("lead"))
        .await
        .unwrap();
    o.run("lead", said("go")).await.unwrap();
    assert!(desk.untouched());
    assert!(person.asked.lock().unwrap().is_empty());
    assert!(o.agent("ops-bot").is_none());
}

#[tokio::test]
async fn the_widened_paths_are_offered_only_on_the_persons_own_turn() {
    let m = Seen::new(vec![]);
    let (_dir, _ark, o, _person) = setup(m.clone(), Desk::new());
    alfred(&o).await;
    o.run("alfred", said("hi")).await.unwrap();
    assert!(
        m.said_in(0).contains("agents.move"),
        "the person's turn has it"
    );

    let chat = o.start_thread("alfred").unwrap();
    let mut handed = TaskSpec::new("a hand-off").thread(&chat);
    handed.handed = Some(ExecutionMode::Auto);
    let before = m.count();
    o.run("alfred", handed).await.unwrap();
    assert!(!m.said_in(before).contains("agents.move"), "a handed turn");

    let chat = o.start_thread("alfred").unwrap();
    let mut group = TaskSpec::new("a group chat brief").thread(&chat);
    group.group_turn = true;
    let before = m.count();
    o.run("alfred", group).await.unwrap();
    assert!(!m.said_in(before).contains("agents.move"), "a group turn");
}

#[tokio::test]
async fn an_agent_made_in_another_project_has_its_creators_bounds() {
    let m = Seen::new(vec![
        loads("agents.create"),
        call("agents.create", create_args()),
        answer("done"),
    ]);
    let desk = Desk::new();
    let (_dir, ark, o, _person) = setup(m, desk.clone());
    alfred(&o).await;
    let creator = o.agent("alfred").unwrap().spec;
    let t = o.run("alfred", said("make an ops bot")).await.unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);

    let created = desk.created.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].project, "redagro");
    assert_eq!(created[0].folder.as_deref(), Some("/work/redagro/ops"));
    let spec = &created[0].spec;
    assert_eq!(spec.name, "ops-bot");
    assert!(creator.allow_mutate, "the creator acts alone");
    assert!(spec.allow_mutate, "and so does what it makes");
    assert_eq!(
        spec.parent, None,
        "it is not a child of an agent of another project"
    );
    assert_eq!(spec.tools, creator.tools, "no wider tools than the creator");
    assert!(
        o.agent("ops-bot").is_none(),
        "the app makes it, in its project"
    );
    let (ok, output) = output_of(&ark, &o, &t.id, "agents.create");
    assert_eq!(ok, Some(true));
    assert_eq!(output["project"], "redagro");
    assert_eq!(output["folder"], "/work/redagro/ops");
}

#[tokio::test]
async fn work_and_notes_for_an_agent_of_another_project_name_it_with_in_and_go_through_the_app() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call("agents.start", start_args()),
        loads("agents.message"),
        call("agents.message", message_args()),
        answer("done"),
    ]);
    let desk = Desk::new();
    let (_dir, ark, o, _person) = setup(m, desk.clone());
    alfred(&o).await;
    let t = o.run("alfred", said("ask the cmo")).await.unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);

    let named = Named {
        agent: "redagro-cmo".into(),
        project: "redagro".into(),
    };
    let started = desk.started.lock().unwrap().clone();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].to, named);
    assert_eq!(
        (started[0].objective.as_str(), started[0].context.as_str()),
        ("report", "weekly")
    );
    assert!(
        started[0].request.starts_with("start:"),
        "a retry keeps its key"
    );
    assert_eq!(
        desk.messaged.lock().unwrap().clone(),
        vec![(named, "the report is due".to_string())]
    );
    let (ok, output) = output_of(&ark, &o, &t.id, "agents.start");
    assert_eq!(ok, Some(true));
    assert_eq!(
        output["task"],
        started[0].stand_in.as_str(),
        "the task here that stands for it"
    );
    assert_eq!(output["agent"], "redagro-cmo in redagro");
    assert_eq!(output["comes_back"], true);
}

#[tokio::test]
async fn the_same_start_asked_again_has_the_same_request_key() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call("agents.start", start_args()),
        call("agents.start", start_args()),
        answer("done"),
    ]);
    let desk = Desk::new();
    let (_dir, _ark, o, _person) = setup(m, desk.clone());
    alfred(&o).await;
    o.run("alfred", said("ask the cmo twice")).await.unwrap();
    let started = desk.started.lock().unwrap().clone();
    assert!(!started.is_empty());
    assert!(started.iter().all(|s| s.request == started[0].request));
}

#[tokio::test]
async fn an_agent_the_app_cannot_name_once_is_not_guessed_and_the_model_is_told() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call("agents.start", start_args()),
        answer("done"),
    ]);
    let desk = Desk::new();
    *desk.refusing.lock().unwrap() = Some(AgentsError::NoSuchAgent);
    let (_dir, _ark, o, _person) = setup(m.clone(), desk.clone());
    alfred(&o).await;
    o.run("alfred", said("ask the cmo")).await.unwrap();
    assert!(desk.started.lock().unwrap().is_empty());
    let last = m.said_in(m.count() - 1);
    assert!(last.contains("read agents.list again"), "{last}");
}

async fn until(o: &Orchestrator, check: impl Fn(&[TaskRecord]) -> bool) {
    for _ in 0..500 {
        if check(&o.tasks()) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("never happened: {:?}", o.tasks());
}

#[tokio::test]
async fn the_answer_of_work_started_in_another_project_comes_back_to_the_asking_chat_once() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call("agents.start", start_args()),
        answer("Asked the cmo."),
    ]);
    let desk = Desk::new();
    let (_dir, _ark, o, _person) = setup(m.clone(), desk.clone());
    alfred(&o).await;
    let turn = o.run("alfred", said("ask the cmo")).await.unwrap();
    assert!(turn.error.is_none(), "{:?}", turn.error);
    let stand_in = desk.started.lock().unwrap()[0].stand_in.clone();
    let record = o.task(&stand_in).expect("a task here stands for the work");
    assert_eq!(record.owner, "redagro-cmo in redagro");
    assert_eq!(record.elsewhere.as_deref(), Some("redagro"));
    assert!(!record.state.is_final(), "it waits for the other project");

    assert!(
        o.finish_elsewhere(&stand_in, Ok("The report is done.".into()))
            .await
    );
    assert!(!o.finish_elsewhere(&stand_in, Ok("again".into())).await);
    until(&o, |tasks| tasks.iter().any(|t| t.ends_request(tasks))).await;
    let tasks = o.tasks();
    let ends: Vec<&TaskRecord> = tasks.iter().filter(|t| t.ends_request(&tasks)).collect();
    assert_eq!(ends.len(), 1, "{tasks:?}");
    assert_eq!(ends[0].continues.as_deref(), Some(turn.id.as_str()));
    let carried = (0..m.count())
        .filter(|n| m.said_in(*n).contains("The report is done."))
        .count();
    assert!(carried >= 1, "the chat's next turn read the answer");
}

#[tokio::test]
async fn work_that_could_not_start_in_another_project_ends_its_stand_in_and_names_why() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call("agents.start", start_args()),
        answer("done"),
    ]);
    let desk = Desk::new();
    *desk.refusing.lock().unwrap() = Some(AgentsError::NoSuchAgent);
    let (_dir, _ark, o, _person) = setup(m, desk);
    alfred(&o).await;
    o.run("alfred", said("ask the cmo")).await.unwrap();
    let stand_ins: Vec<TaskRecord> = o
        .tasks()
        .into_iter()
        .filter(|t| t.elsewhere.is_some())
        .collect();
    assert_eq!(stand_ins.len(), 1);
    assert_eq!(stand_ins[0].state, TaskState::Failed);
}

#[test]
fn a_name_is_split_at_each_in_and_a_plain_name_is_not_split() {
    let splits = Named::splits("bot in Ops in Paris");
    assert_eq!(
        splits,
        vec![
            Named {
                agent: "bot".into(),
                project: "Ops in Paris".into()
            },
            Named {
                agent: "bot in Ops".into(),
                project: "Paris".into()
            }
        ]
    );
    assert_eq!(Named::parse("bot in Ops in Paris"), splits.last().cloned());
    assert_eq!(Named::parse("bot"), None);
    assert_eq!(Named::parse(" in Paris"), None);
}

#[tokio::test]
async fn a_request_with_no_budget_makes_as_many_agents_as_it_needs() {
    let mut replies = vec![loads("agents.create")];
    replies.extend((0..9).map(|i| {
        let name = format!("bot-{i}");
        call("agents.create", json!({ "name": name, "role": "helps" }))
    }));
    replies.push(answer("made"));
    let (_dir, _ark, o, _person) = setup(Seen::new(replies), Desk::new());
    o.spawn(AgentSpec::new("alfred").model("m")).await.unwrap();
    let turn = o.run("alfred", said("make nine bots")).await.unwrap();
    assert!(turn.error.is_none(), "{:?}", turn.error);
    assert!((0..9).all(|i| o.agent(&format!("bot-{i}")).is_some()));
}

#[tokio::test]
async fn a_request_that_made_the_limit_in_another_project_cannot_make_one_more_here_in_a_later_turn(
) {
    let m = Seen::new(vec![
        loads("agents.start"),
        call("agents.start", start_args()),
        loads("agents.create"),
        call("agents.create", create_args()),
        answer("asked and made"),
    ]);
    let desk = Desk::new();
    let (_dir, ark, o, _person) = setup(m.clone(), desk.clone());
    let redagro = ark.create_project("redagro", "a test").unwrap();
    let there = Orchestrator::builder(&ark, &redagro)
        .configure_models(|b| b.provider("m", Seen::new(vec![]) as Arc<dyn Provider>))
        .build()
        .unwrap();
    *desk.makes_in.lock().unwrap() = Some(there.clone());
    o.spawn(
        AgentSpec::new("alfred")
            .model("m")
            .budget(Budget::default().delegations(1)),
    )
    .await
    .unwrap();
    let turn = o
        .run("alfred", said("ask the cmo and make a bot"))
        .await
        .unwrap();
    assert!(turn.error.is_none(), "{:?}", turn.error);
    assert!(there.agent("ops-bot").is_some(), "the first was made there");

    // The answer of the started work gives the request a later turn.
    m.push(vec![
        loads("agents.create"),
        call(
            "agents.create",
            json!({ "name": "ops-bot-2", "role": "keeps the books" }),
        ),
        answer("done"),
    ]);
    let stand_in = desk.started.lock().unwrap()[0].stand_in.clone();
    assert!(o.finish_elsewhere(&stand_in, Ok("done there".into())).await);
    until(&o, |tasks| tasks.iter().any(|t| t.ends_request(tasks))).await;
    assert!(
        o.agent("ops-bot-2").is_none(),
        "the later turn made another agent in the same request"
    );
    let last = m.said_in(m.count() - 1);
    assert!(last.contains("this request may create 1 agents"), "{last}");
}

/// Everything the model read by its last request, with the quotes of a JSON string unescaped.
fn read_last(m: &Seen) -> String {
    m.said_in(m.count() - 1).replace("\\\"", "\"")
}

/// Alone in its project, an agent calls start and message with the bare name of an agent of
/// another project: the error names the form that reaches it, and nothing is resolved without it.
#[tokio::test]
async fn a_bare_name_of_an_agent_in_another_project_is_answered_with_the_form_that_reaches_it() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call(
            "agents.start",
            json!({ "to": "redagro-cmo", "objective": "report", "context": "" }),
        ),
        loads("agents.message"),
        call(
            "agents.message",
            json!({ "to": "redagro-cmo", "text": "the report is due" }),
        ),
        answer("done"),
    ]);
    let desk = Desk::new();
    *desk.listed.lock().unwrap() = vec![person_agent("redagro-cmo", "redagro")];
    let (_dir, _ark, o, _person) = setup(m.clone(), desk.clone());
    alfred(&o).await;
    let t = o.run("alfred", said("ask the cmo")).await.unwrap();
    assert!(t.error.is_none(), "{:?}", t.error);
    let read = read_last(&m);
    let hint = r#"`redagro-cmo` is in redagro: write to: "redagro-cmo in redagro""#;
    assert_eq!(read.matches(hint).count(), 2, "start and message: {read}");
    assert!(desk.untouched(), "a bare name reaches nothing");
}

#[tokio::test]
async fn a_bare_name_that_is_in_several_projects_lists_each() {
    let m = Seen::new(vec![
        loads("agents.start"),
        call(
            "agents.start",
            json!({ "to": "bookkeeper", "objective": "report", "context": "" }),
        ),
        answer("done"),
    ]);
    let desk = Desk::new();
    *desk.listed.lock().unwrap() = vec![
        person_agent("bookkeeper", "redagro"),
        person_agent("bookkeeper", "censu"),
        person_agent("redagro-cmo", "redagro"),
    ];
    let (_dir, _ark, o, _person) = setup(m.clone(), desk.clone());
    alfred(&o).await;
    o.run("alfred", said("ask the bookkeeper")).await.unwrap();
    let said = read_last(&m);
    assert!(said.contains("bookkeeper in redagro"), "{said}");
    assert!(said.contains("bookkeeper in censu"), "{said}");
    assert!(!said.contains("redagro-cmo"), "{said}");
    assert!(desk.untouched());
}
