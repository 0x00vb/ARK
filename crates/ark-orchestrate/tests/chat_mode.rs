//! A named agent's chat turn follows the chat's execution mode (ADR 0123). Scripted models only.
//!
//! Every action here is a fake that records that it ran; the approver records what it was asked
//! and refuses, so a card shows as an entry in `asked` and the action as missing from `ran`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_core::ExecutionMode;
use ark_model::{Completion, Message, Provider, Role, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_runtime::session::Session;
use ark_sdk::prelude::*;
use serde_json::{json, Value};
use tokio::sync::Notify;

const BRIEF: &str = "Read the filings and report the numbers";
const REPLAY: [&str; 3] = ["process.start", "files.write", "files.edit"];

/// What the request's own message says to do. "zzreplay" runs the owner's sequence, "zzask"
/// runs a plain change, one that asks every time and one only the person may run, "zzhand"
/// hands "zzrun" work off with `work.later`, "zzrun" is that work (it starts a process),
/// "zzdelegate" and "zzkick" send "zzreplay" work to the helper, "zzblock" waits.
struct Model {
    block: Notify,
    hold_turn: bool,
    seen: Mutex<Vec<String>>,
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

fn answer(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::measured(10, 5),
    }
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        self.seen.lock().unwrap().push(format!(
            "{system}\n{}",
            messages.last().map_or("", |m| &m.content)
        ));
        let ask = messages.iter().rposition(|m| {
            m.role == Role::User && m.tool_name.is_none() && m.content.contains("zz")
        });
        let Some(ask) = ask else {
            return Ok(answer("done"));
        };
        let said = messages[ask].content.as_str();
        let results = messages.iter().filter(|m| m.tool_name.is_some()).count();
        let step = |plan: &[(&str, Value)]| match plan.get(results) {
            Some((name, args)) => call(name, args.clone()),
            None => answer("finished"),
        };
        // A continuation after started work (ADR 0126) quotes the helper's brief: it answers.
        if said.contains("colleagues you started from this chat have finished") {
            return Ok(answer("combined"));
        }
        if said.contains("zzhand") {
            let brief = json!({ "brief": format!("{BRIEF} zzrun") });
            if results == 1 && self.hold_turn {
                self.block.notified().await;
            }
            return Ok(step(&[("work.later", brief)]));
        }
        if said.contains("zzrun") {
            return Ok(step(&[("process.start", json!({}))]));
        }
        if said.contains("zzblock") {
            self.block.notified().await;
            return Ok(answer("unblocked"));
        }
        if said.contains("zzdelegate") {
            let delegate = json!({ "to": "helper", "objective": "zzreplay delegated" });
            return Ok(step(&[("agents.delegate", delegate)]));
        }
        if said.contains("zzkickscreen") {
            let start = json!({ "to": "helper", "objective": "zzscreen started" });
            return Ok(step(&[("agents.start", start)]));
        }
        if said.contains("zzscreen") {
            return Ok(step(&[
                ("screen.look", json!({})),
                ("screen.click", json!({})),
            ]));
        }
        if said.contains("zzkick") {
            let start = json!({ "to": "helper", "objective": "zzreplay started" });
            return Ok(step(&[("agents.start", start)]));
        }
        if said.contains("zzask") {
            return Ok(step(&[
                ("process.start", json!({})),
                ("computer.look", json!({})),
                ("pay.send", json!({})),
            ]));
        }
        if said.contains("zzvault") {
            return Ok(step(&[
                ("process.start", json!({})),
                ("vault.use", json!({})),
            ]));
        }
        if said.contains("zzreplay") {
            return Ok(step(&[
                ("process.start", json!({})),
                ("files.write", json!({})),
                ("files.edit", json!({})),
            ]));
        }
        Ok(answer("pong"))
    }

    fn describe(&self) -> String {
        "m".into()
    }
}

struct Fake {
    name: &'static str,
    actions: Vec<ActionDescriptor>,
    ran: Arc<Mutex<Vec<String>>>,
    owners: Arc<Mutex<Vec<Option<String>>>>,
    after: After,
}

/// What the person does while the first action of a run is under way.
type After = Arc<Mutex<Option<futures::future::BoxFuture<'static, ()>>>>;

#[async_trait::async_trait]
impl Adapter for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        self.actions.clone()
    }
    async fn run(
        &self,
        action: &str,
        _: Value,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        self.ran.lock().unwrap().push(action.to_string());
        self.owners.lock().unwrap().push(ctx.owner.clone());
        let after = self.after.lock().unwrap().take();
        if let Some(act) = after {
            act.await;
        }
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

fn change(name: &str) -> ActionDescriptor {
    ActionDescriptor::new(name, "change", RiskTier::Mutate)
}

/// Records each question and answers no, or never answers when `wait`.
struct Refuse(Arc<Mutex<Vec<String>>>, bool);

#[async_trait::async_trait]
impl Approver for Refuse {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        self.0.lock().unwrap().push(request.action.clone());
        if self.1 {
            std::future::pending::<()>().await;
        }
        ApprovalDecision::Deny
    }
}

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
    m: Arc<Model>,
    ran: Arc<Mutex<Vec<String>>>,
    /// Who made each call in `ran`.
    owners: Arc<Mutex<Vec<Option<String>>>>,
    asked: Arc<Mutex<Vec<String>>>,
    after: After,
}

fn world(hold: bool) -> World {
    world_with(hold, false)
}

fn world_with(hold: bool, wait: bool) -> World {
    let ran = Arc::new(Mutex::new(Vec::new()));
    let owners = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let after = After::default();
    let m = Arc::new(Model {
        block: Notify::new(),
        hold_turn: hold,
        seen: Mutex::new(Vec::new()),
    });
    let dir = tempfile::tempdir().unwrap();
    let fakes = [
        ("process", vec![change("process.start")]),
        ("files", vec![change("files.write"), change("files.edit")]),
        (
            "computer",
            vec![
                change("computer.look").ask_each_time(),
                change("computer.click")
                    .grant_per("computer", &[])
                    .ask_once_a_turn(),
            ],
        ),
        (
            "screen",
            vec![
                change("screen.look")
                    .grant_per("screen", &[])
                    .ask_once_a_turn(),
                change("screen.click")
                    .grant_per("screen", &[])
                    .ask_once_a_turn(),
            ],
        ),
        ("pay", vec![change("pay.send").person_only()]),
        ("vault", vec![change("vault.use").asks_first()]),
    ];
    let mut builder = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false);
    for (name, actions) in fakes {
        builder = builder.tool(Arc::new(Fake {
            name,
            actions,
            ran: ran.clone(),
            owners: owners.clone(),
            after: after.clone(),
        }));
    }
    let ark = builder.build().unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let mm = m.clone();
    let o = Orchestrator::builder(&ark, &project)
        .room(std::sync::Arc::new(move || if hold { 0 } else { 8 }))
        .approvals(Arc::new(ApprovalGate::new(Arc::new(Refuse(
            asked.clone(),
            wait,
        )))))
        .configure_models(move |b| b.provider("m", mm as Arc<dyn Provider>))
        .build()
        .unwrap();
    World {
        _dir: dir,
        ark,
        o,
        m,
        ran,
        owners,
        asked,
        after,
    }
}

impl World {
    async fn agent(&self, name: &str, spec: impl FnOnce(AgentSpec) -> AgentSpec) {
        self.o
            .spawn(spec(AgentSpec::new(name).model("m")))
            .await
            .unwrap();
    }

    /// A new conversation of `agent` in `mode` (the person chose it unless it is Auto).
    fn chat(&self, agent: &str, mode: ExecutionMode) -> String {
        let id = self.o.start_thread(agent).unwrap();
        self.set_mode(&id, mode);
        id
    }

    fn set_mode(&self, chat: &str, mode: ExecutionMode) {
        let mut s = Session::open(self.ark.engine(), chat).unwrap().unwrap();
        s.set_execution_mode(self.ark.engine(), s.execution_mode_revision(), mode)
            .unwrap();
    }

    fn ran(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn reset(&self) {
        self.ran.lock().unwrap().clear();
        self.asked.lock().unwrap().clear();
    }
}

fn said(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.person = true;
    t
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn the_owners_sequence_in_an_auto_chat_asks_nothing() {
    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    // The agent's own chat nobody chose a mode for (no thread named, no record yet).
    w.o.run("ceo", said("zzreplay")).await.unwrap();
    assert_eq!(w.ran(), strs(&REPLAY));
    assert_eq!(w.asked(), Vec::<String>::new());
    // A chat of its own, left in Auto.
    w.reset();
    let chat = w.chat("ceo", ExecutionMode::Auto);
    w.o.run("ceo", said("zzreplay").thread(&chat))
        .await
        .unwrap();
    assert_eq!(w.ran(), strs(&REPLAY));
    assert_eq!(w.asked(), Vec::<String>::new());
}

/// The limit of running commands is per chat, so each call says whose it is.
#[tokio::test]
async fn a_call_names_the_chat_it_is_made_in_and_the_same_one_next_time() {
    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    w.agent("cto", |s| s.allow_mutate(true)).await;
    let (one, two) = (
        w.chat("ceo", ExecutionMode::Auto),
        w.chat("ceo", ExecutionMode::Auto),
    );
    for spec in [
        said("zzrun").thread(&one),
        said("zzrun").thread(&two),
        said("zzrun again").thread(&one),
    ] {
        w.o.run("ceo", spec).await.unwrap();
    }
    w.o.run("cto", said("zzrun")).await.unwrap();
    let owners = w.owners.lock().unwrap().clone();
    assert_eq!(owners.len(), 4);
    assert!(owners.iter().all(Option::is_some), "{owners:?}");
    assert_eq!(owners[0], owners[2]);
    let different: std::collections::HashSet<_> = owners.iter().collect();
    assert_eq!(different.len(), 3, "{owners:?}");
}

#[tokio::test]
async fn manual_asks_before_every_change_and_plan_offers_none() {
    // The chat decides, also for an agent in Auto.
    for alone in [false, true] {
        let w = world(false);
        w.agent("ceo", |s| s.allow_mutate(alone)).await;
        let chat = w.chat("ceo", ExecutionMode::Manual);
        w.o.run("ceo", said("zzreplay").thread(&chat))
            .await
            .unwrap();
        assert_eq!(w.ran(), Vec::<String>::new(), "alone={alone}");
        assert_eq!(w.asked(), strs(&REPLAY), "alone={alone}");
        w.reset();
        let chat = w.chat("ceo", ExecutionMode::Plan);
        w.o.run("ceo", said("zzreplay").thread(&chat))
            .await
            .unwrap();
        assert_eq!(w.ran(), Vec::<String>::new(), "alone={alone}");
        assert_eq!(w.asked(), Vec::<String>::new(), "alone={alone}");
    }
}

#[tokio::test]
async fn auto_still_asks_what_asks_every_time_and_what_only_the_person_may_run() {
    for alone in [false, true] {
        let w = world(false);
        w.agent("ceo", |s| s.allow_mutate(alone)).await;
        let chat = w.chat("ceo", ExecutionMode::Auto);
        w.o.run("ceo", said("zzask").thread(&chat)).await.unwrap();
        assert_eq!(w.ran(), strs(&["process.start"]), "alone={alone}");
        assert_eq!(
            w.asked(),
            strs(&["computer.look", "pay.send"]),
            "alone={alone}"
        );
    }
}

/// A program's work follows the person's Auto, and no further (ADR 0163).
#[tokio::test]
async fn a_programs_work_on_an_agent_in_auto_asks_what_asks_every_time() {
    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    let mut spec = TaskSpec::new("zzask");
    spec.outside = "a-program".into();
    w.o.run("ceo", spec).await.unwrap();
    assert_eq!(w.ran(), strs(&["process.start"]));
    assert_eq!(w.asked(), strs(&["computer.look", "pay.send"]));
}

#[tokio::test]
async fn in_auto_the_request_is_the_permission_and_no_mode_says_changes_ask_first() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    for mode in [
        ExecutionMode::Auto,
        ExecutionMode::Manual,
        ExecutionMode::Plan,
    ] {
        let chat = w.chat("ceo", mode);
        w.o.run("ceo", said("zzping").thread(&chat)).await.unwrap();
    }
    let seen = w.m.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    for (n, text) in seen.iter().enumerate() {
        assert!(
            !text.contains("Some changes ask for approval first"),
            "mode {n}"
        );
        assert_eq!(
            text.contains("The request is your permission"),
            n == 0,
            "mode {n}"
        );
        assert!(
            !text.contains("You make changes without asking"),
            "mode {n}"
        );
    }
}

#[tokio::test]
async fn the_persons_turn_and_what_it_hands_on_follow_the_chat_a_group_turn_asks() {
    let w = world(false);
    w.agent("ceo", |s| s.delegates_to(["helper"])).await;
    w.agent("helper", |s| s.allow_mutate(true)).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    // A turn the group driver makes for a member, and an `@Name` hand-on is one too.
    let mut group = TaskSpec::new("zzreplay").thread(&chat);
    group.group_turn = true;
    w.o.run("ceo", group).await.unwrap();
    assert_eq!(w.ran(), Vec::<String>::new(), "group turn");
    assert_eq!(w.asked(), strs(&REPLAY), "group turn");
    // The person's own turn in the same chat runs free.
    w.reset();
    w.o.run("ceo", said("zzreplay").thread(&chat))
        .await
        .unwrap();
    assert_eq!(w.ran(), strs(&REPLAY));
    // Work another agent hands on, by delegation and by `agents.start`, asks as the agent that
    // does it is set, whatever the chat it came from (ADR 0181).
    for (marker, mode, alone) in [
        ("zzdelegate", ExecutionMode::Auto, true),
        ("zzkick", ExecutionMode::Auto, true),
        ("zzdelegate", ExecutionMode::Manual, true),
        ("zzkick", ExecutionMode::Manual, true),
        ("zzdelegate", ExecutionMode::Auto, false),
        ("zzkick", ExecutionMode::Auto, false),
        ("zzdelegate", ExecutionMode::Manual, false),
        ("zzkick", ExecutionMode::Manual, false),
    ] {
        w.agent("helper", |s| s.allow_mutate(alone)).await;
        w.reset();
        let before = w.o.tasks().len();
        let chat = w.chat("ceo", mode);
        w.o.run("ceo", said(marker).thread(&chat)).await.unwrap();
        until("helper ran", || {
            let tasks = w.o.tasks();
            tasks.len() >= before + 2 && tasks.iter().all(|t| t.state.is_final())
        })
        .await;
        let (ran, asked) = match alone {
            true => (strs(&REPLAY), vec![]),
            false => (vec![], strs(&REPLAY)),
        };
        assert_eq!(w.ran(), ran, "{marker} {mode:?} {alone}");
        assert_eq!(w.asked(), asked, "{marker} {mode:?} {alone}");
        w.reset();
        w.o.run("helper", TaskSpec::new("zzping")).await.unwrap();
    }
}

/// Work an agent on another computer handed on is a chat turn, not the person's own: it runs in
/// the stricter of the sending turn's mode and its chat's (ADR 0140).
#[tokio::test]
async fn work_handed_on_from_another_computer_runs_in_the_stricter_of_its_mode_and_its_chats() {
    for (sent, chat_mode, free) in [
        (ExecutionMode::Auto, ExecutionMode::Auto, true),
        (ExecutionMode::Manual, ExecutionMode::Auto, false),
        (ExecutionMode::Auto, ExecutionMode::Manual, false),
        (ExecutionMode::Manual, ExecutionMode::Manual, false),
    ] {
        let w = world(false);
        w.agent("ceo", |s| s).await;
        let chat = w.chat("ceo", chat_mode);
        let mut turn = TaskSpec::new("zzreplay").thread(&chat);
        turn.handed = Some(sent);
        w.o.run("ceo", turn).await.unwrap();
        let (ran, asked) = if free {
            (strs(&REPLAY), vec![])
        } else {
            (vec![], strs(&REPLAY))
        };
        assert_eq!(w.ran(), ran, "sent in {sent:?} to a {chat_mode:?} chat");
        assert_eq!(w.asked(), asked, "sent in {sent:?} to a {chat_mode:?} chat");
    }
}

/// The person sets Ask first while a run in Auto goes: its next change asks, whether the agent
/// or, in a chat, only that chat was set (ADR 0181).
#[tokio::test]
async fn a_run_in_auto_set_to_ask_first_asks_from_its_next_change() {
    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    let o = w.o.clone();
    *w.after.lock().unwrap() = Some(Box::pin(async move {
        let spec = o.agent("ceo").unwrap().spec.allow_mutate(false);
        o.spawn(spec).await.unwrap();
    }));
    w.o.run("ceo", TaskSpec::new("zzreplay")).await.unwrap();
    assert_eq!(w.ran(), strs(&REPLAY[..1]), "the agent");
    assert_eq!(w.asked(), strs(&REPLAY[1..]), "the agent");

    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    let (engine, id) = (w.ark.engine().clone(), chat.clone());
    *w.after.lock().unwrap() = Some(Box::pin(async move {
        let mut s = Session::open(&engine, &id).unwrap().unwrap();
        s.set_execution_mode(&engine, s.execution_mode_revision(), ExecutionMode::Manual)
            .unwrap();
    }));
    w.o.run("ceo", said("zzreplay").thread(&chat))
        .await
        .unwrap();
    assert_eq!(w.ran(), strs(&REPLAY[..1]), "its chat");
    assert_eq!(w.asked(), strs(&REPLAY[1..]), "its chat");
    let after = Session::open(w.ark.engine(), &chat).unwrap().unwrap();
    assert_eq!(after.execution_mode(), ExecutionMode::Manual, "it stays");
}

/// Work handed on in Ask first asks of an agent that acts alone too (ADR 0175): started in
/// another project, it is not run on the agent's own say-so.
#[tokio::test]
async fn work_handed_on_in_ask_first_asks_of_an_agent_that_acts_alone_and_in_auto_it_does_not() {
    for (sent, free) in [(ExecutionMode::Manual, false), (ExecutionMode::Auto, true)] {
        let w = world(false);
        w.agent("ceo", |s| s.allow_mutate(true)).await;
        let chat = w.chat("ceo", ExecutionMode::Auto);
        let mut turn = TaskSpec::new("zzreplay").thread(&chat);
        turn.handed = Some(sent);
        w.o.run("ceo", turn).await.unwrap();
        if free {
            assert_eq!(w.ran(), strs(&REPLAY), "sent in {sent:?}");
            assert_eq!(w.asked(), Vec::<String>::new(), "sent in {sent:?}");
        } else {
            assert_eq!(w.ran(), Vec::<String>::new(), "sent in {sent:?}");
            assert!(!w.asked().is_empty(), "sent in {sent:?}");
        }
    }
}

impl World {
    /// A turn of `ceo` a stopped process left running, as an older version stored it, with the
    /// `handed_turn` record that version kept for it.
    fn stored_hand_off(&self, id: &str, chat: &str, extra: Value) -> Orchestrator {
        let project = self.ark.find_or_create_project("team", "a test").unwrap();
        let pid = project.id.as_str();
        let mut task = json!({
            "id": id, "project": pid, "owner": "ceo", "objective": "zzreplay", "context": "",
            "origin": {"by": "external"}, "state": "running", "attempts": 1, "created_ms": 1,
            "started_ms": 1, "max_attempts": 1, "budget": Budget::default(),
            "usage": ark_orchestrate::Usage::default(), "model": "m",
            "person": true, "thread": chat,
            "handoff_key": format!("client:{pid}/ceo/chat-turn:{id}"),
        });
        for (key, value) in extra.as_object().unwrap() {
            task[key] = value.clone();
        }
        let store = &self.ark.engine().store;
        store.put_record("orch_task", id, pid, &task).unwrap();
        store
            .put_record(
                "handed_turn",
                &format!("{pid}:chat-turn:{id}"),
                pid,
                &json!({}),
            )
            .unwrap();
        // The process starts again: a second orchestrator reads the project's store.
        let m = self.m.clone();
        Orchestrator::builder(&self.ark, &project)
            .approvals(Arc::new(ApprovalGate::new(Arc::new(Refuse(
                self.asked.clone(),
                false,
            )))))
            .configure_models(move |b| b.provider("m", m as Arc<dyn Provider>))
            .build()
            .unwrap()
    }
}

/// A hand-off a stopped process left running, stored before the mark was a field, is marked as
/// the project opens, before anything restarts it: its first run after the restart asks in an
/// Auto chat, and it is not the person's turn (ADR 0140).
#[tokio::test]
async fn a_hand_off_open_across_the_update_is_marked_before_it_restarts_and_asks() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    let o = w.stored_hand_off("t-old", &chat, json!({}));
    let marked = o.task("t-old").unwrap();
    assert_eq!(marked.handed, Some(ExecutionMode::Manual));
    assert!(!marked.person);
    let stored = w
        .ark
        .engine()
        .store
        .get_record("orch_task", "t-old")
        .unwrap()
        .unwrap();
    assert_eq!(stored["handed"], "manual", "kept, not only in memory");
    o.wait("t-old").await.unwrap();
    assert_eq!(w.ran(), Vec::<String>::new());
    assert_eq!(w.asked(), strs(&REPLAY));
}

/// An ended hand-off with only the old record is marked too, so no later turn takes it for the
/// person's latest turn in the chat.
#[tokio::test]
async fn an_ended_hand_off_with_only_the_old_record_is_marked_too() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    let o = w.stored_hand_off(
        "t-done",
        &chat,
        json!({ "state": "done", "finished_ms": 2, "result": "ok" }),
    );
    let t = o.task("t-done").unwrap();
    assert_eq!(t.state, TaskState::Done);
    assert_eq!((t.handed, t.person), (Some(ExecutionMode::Manual), false));
    let stored = w
        .ark
        .engine()
        .store
        .get_record("orch_task", "t-done")
        .unwrap()
        .unwrap();
    assert_eq!(stored["handed"], "manual");
    assert_eq!(w.asked(), Vec::<String>::new(), "nothing ran again");
    assert_eq!(w.ran(), Vec::<String>::new());
}

/// A task that already has its mark keeps it at every start.
#[tokio::test]
async fn opening_a_project_again_keeps_the_mark_a_hand_off_already_has() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    let o = w.stored_hand_off(
        "t-auto",
        &chat,
        json!({ "person": false, "handed": "auto" }),
    );
    assert_eq!(o.task("t-auto").unwrap().handed, Some(ExecutionMode::Auto));
    o.wait("t-auto").await.unwrap();
    assert_eq!(w.ran(), strs(&REPLAY));
    assert_eq!(w.asked(), Vec::<String>::new());
    let project = w.ark.find_or_create_project("team", "a test").unwrap();
    let again = Orchestrator::builder(&w.ark, &project).build().unwrap();
    let t = again.task("t-auto").unwrap();
    assert_eq!((t.handed, t.person), (Some(ExecutionMode::Auto), false));
}

/// The work a handed turn hands off with `work.later` posts once into that chat and runs in the
/// sending turn's mode as far as the chat allows: free only when both are Auto.
#[tokio::test]
async fn the_work_a_handed_turn_hands_off_keeps_the_handed_mode() {
    for (sent, free) in [(ExecutionMode::Auto, true), (ExecutionMode::Manual, false)] {
        let w = world(true);
        w.agent("ceo", |s| s).await;
        let chat = w.chat("ceo", ExecutionMode::Auto);
        let mut turn = TaskSpec::new("zzhand").thread(&chat);
        turn.handed = Some(sent);
        hand_off_of(&w, turn, || ()).await;
        let later: Vec<_> = w.o.tasks().into_iter().filter(|t| t.reply).collect();
        assert_eq!(later.len(), 1, "posted once, sent in {sent:?}");
        assert_eq!(later[0].report_to.as_deref(), Some(chat.as_str()));
        let (ran, asked) = if free {
            (strs(&["process.start"]), vec![])
        } else {
            (vec![], strs(&["process.start"]))
        };
        assert_eq!(w.ran(), ran, "sent in {sent:?}");
        assert_eq!(w.asked(), asked, "sent in {sent:?}");
    }
}

/// ADR 0163: a program outside ARK gets no Auto, in an Auto chat and in what its work starts.
#[tokio::test]
async fn work_a_program_outside_asked_for_asks_and_so_does_what_it_starts() {
    let w = world(false);
    w.agent("ceo", |s| s.delegates_to(["helper"])).await;
    w.agent("helper", |s| s).await;
    for marker in ["zzreplay", "zzdelegate", "zzkick"] {
        w.reset();
        let chat = w.chat("ceo", ExecutionMode::Auto);
        let before = w.o.tasks().len();
        let mut t = said(marker).thread(&chat);
        t.outside = "claude-code".into();
        w.o.run("ceo", t).await.unwrap();
        let expected = before + if marker == "zzreplay" { 1 } else { 2 };
        until("all ran", || {
            w.o.tasks().len() >= expected && w.o.tasks().iter().all(|t| t.state.is_final())
        })
        .await;
        assert_eq!(w.ran(), Vec::<String>::new(), "{marker}");
        assert_eq!(w.asked(), strs(&REPLAY), "{marker}");
    }
}

#[tokio::test]
async fn a_scheduled_run_asks_in_an_auto_chat() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    w.o.run("ceo", said("zzping").thread(&chat)).await.unwrap();
    let s =
        w.o.schedule(
            "ceo",
            TaskSpec::new("zzreplay").report_to(&chat),
            When::daily_at("02:00").in_zone("UTC"),
        )
        .unwrap();
    let id = w.o.run_schedule_now(&s.id).await.unwrap();
    w.o.wait(&id).await.unwrap();
    assert_eq!(w.ran(), Vec::<String>::new());
    assert_eq!(w.asked(), strs(&REPLAY));
}

#[tokio::test]
async fn a_thread_naming_another_agents_chat_is_refused() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    w.agent("other", |s| s).await;
    let theirs = w.chat("other", ExecutionMode::Auto);
    let refused = w.o.submit("ceo", said("zzreplay").thread(&theirs));
    assert!(refused.is_err());
    assert_eq!(w.ran(), Vec::<String>::new());
}

#[tokio::test]
async fn a_queued_task_reads_the_mode_when_it_starts() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Manual);
    let first = w.o.submit("ceo", said("zzblock").thread(&chat)).unwrap();
    let second = w.o.submit("ceo", said("zzreplay").thread(&chat)).unwrap();
    until("the first runs", || {
        w.o.task(&first)
            .is_some_and(|t| t.state == TaskState::Running)
    })
    .await;
    assert_eq!(w.o.task(&second).unwrap().state, TaskState::Queued);
    w.set_mode(&chat, ExecutionMode::Auto);
    w.block_notify();
    w.o.wait(&second).await.unwrap();
    assert_eq!(w.ran(), strs(&REPLAY));
    assert_eq!(w.asked(), Vec::<String>::new());
}

impl World {
    fn block_notify(&self) {
        self.m.block.notify_one();
    }
}

/// The turn hands work off and is held before it ends, so the work waits, queued, until `then`
/// has changed the chat. Only one task runs at a time. Returns once the work has ended.
async fn hand_off(w: &World, chat: &str, group: bool, then: impl FnOnce()) {
    let mut turn = said("zzhand").thread(chat);
    turn.group_turn = group;
    turn.person = !group;
    hand_off_of(w, turn, then).await
}

/// [`hand_off`] for a turn the caller made.
async fn hand_off_of(w: &World, turn: TaskSpec, then: impl FnOnce()) {
    let id = w.o.submit("ceo", turn).unwrap();
    until("the work is queued", || {
        w.o.tasks()
            .iter()
            .any(|t| t.reply && t.state == TaskState::Queued)
    })
    .await;
    then();
    w.m.block.notify_one();
    w.o.wait(&id).await.unwrap();
    until("the work ends", || {
        let t = w.o.tasks();
        t.iter().filter(|t| t.reply).all(|t| t.state.is_final())
    })
    .await;
}

#[tokio::test]
async fn the_work_a_turn_hands_off_reads_the_chats_mode_when_it_starts() {
    // Auto at the hand-off and when the work starts: no question.
    let w = world(true);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    hand_off(&w, &chat, false, || ()).await;
    assert_eq!(w.ran(), strs(&["process.start"]));
    assert_eq!(w.asked(), Vec::<String>::new());

    // Manual at the hand-off, Auto when the work starts: the person's latest choice counts.
    let w = world(true);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Manual);
    hand_off(&w, &chat, false, || w.set_mode(&chat, ExecutionMode::Auto)).await;
    assert_eq!(w.ran(), strs(&["process.start"]));
    assert_eq!(w.asked(), Vec::<String>::new());

    // Auto at the hand-off, Manual when the work starts.
    let w = world(true);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    hand_off(&w, &chat, false, || {
        w.set_mode(&chat, ExecutionMode::Manual)
    })
    .await;
    assert_eq!(w.ran(), Vec::<String>::new());
    assert_eq!(w.asked(), strs(&["process.start"]));
}

#[tokio::test]
async fn the_work_a_group_turn_hands_off_asks() {
    let w = world(true);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    hand_off(&w, &chat, true, || ()).await;
    assert_eq!(w.ran(), Vec::<String>::new());
    assert_eq!(w.asked(), strs(&["process.start"]));
}

#[tokio::test]
async fn a_task_made_to_look_like_the_work_of_a_turn_asks() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    let turn = w.o.run("ceo", said("zzping").thread(&chat)).await.unwrap();
    // Every field a client may set: the turn it names, its chat, a reply, its own thread.
    let mut forged = TaskSpec::new("zzreplay")
        .work(&turn.id)
        .report_to(&chat)
        .thread(&chat);
    forged.reply = true;
    w.o.run("ceo", forged).await.unwrap();
    assert_eq!(w.ran(), Vec::<String>::new());
    assert_eq!(w.asked(), strs(&REPLAY));
}

#[tokio::test]
async fn the_work_of_a_turn_in_another_agents_chat_does_not_take_its_mode() {
    let w = world(false);
    w.agent("ceo", |s| s).await;
    w.agent("other", |s| s).await;
    let mine = w.chat("ceo", ExecutionMode::Auto);
    let turn = w.o.run("ceo", said("zzping").thread(&mine)).await.unwrap();
    let theirs = w.chat("other", ExecutionMode::Auto);
    let mut forged = TaskSpec::new("zzreplay").work(&turn.id).report_to(&theirs);
    forged.reply = true;
    w.o.run("ceo", forged).await.unwrap();
    assert_eq!(w.ran(), Vec::<String>::new());
    assert_eq!(w.asked(), strs(&REPLAY));
}

#[tokio::test]
async fn a_scheduled_run_of_an_agent_that_acts_alone_asks_for_what_asks_every_time() {
    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    w.o.run("ceo", said("zzping").thread(&chat)).await.unwrap();
    let s =
        w.o.schedule(
            "ceo",
            TaskSpec::new("zzask").report_to(&chat),
            When::daily_at("02:00").in_zone("UTC"),
        )
        .unwrap();
    let id = w.o.run_schedule_now(&s.id).await.unwrap();
    w.o.wait(&id).await.unwrap();
    assert_eq!(w.ran(), strs(&["process.start"]));
    assert_eq!(w.asked(), strs(&["computer.look", "pay.send"]));
}

async fn waits_on(w: &World, id: &str, action: &str) {
    until(action, || {
        w.o.task(id)
            .and_then(|t| t.question)
            .is_some_and(|q| q.request.action == action)
    })
    .await;
}

#[tokio::test]
async fn an_agent_set_to_auto_stops_asking_in_the_run_under_way() {
    let w = world_with(false, true);
    w.agent("ceo", |s| s).await;
    let s =
        w.o.schedule(
            "ceo",
            TaskSpec::new("zzask"),
            When::daily_at("02:00").in_zone("UTC"),
        )
        .unwrap();
    let id = w.o.run_schedule_now(&s.id).await.unwrap();
    waits_on(&w, &id, "process.start").await;
    // Any other change of the agent answers nothing.
    w.agent("ceo", |s| s.role("lead")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.ran(), Vec::<String>::new());

    w.agent("ceo", |s| s.allow_mutate(true)).await;
    waits_on(&w, &id, "computer.look").await;
    assert_eq!(w.ran(), strs(&["process.start"]));
    assert_eq!(w.o.questions().len(), 1, "the first question is closed");
    // What asks every time still waits for the person.
    w.agent("ceo", |s| s.role("lead").allow_mutate(true)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.ran(), strs(&["process.start"]));
    w.o.cancel_and_wait(&id).await.unwrap();
}

#[tokio::test]
async fn what_only_the_person_allows_still_asks_after_the_agent_is_set_to_auto() {
    let w = world_with(false, true);
    w.agent("ceo", |s| s).await;
    let id = w.o.submit("ceo", TaskSpec::new("zzvault")).unwrap();
    waits_on(&w, &id, "process.start").await;
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    waits_on(&w, &id, "vault.use").await;
    w.agent("ceo", |s| s.role("lead").allow_mutate(true)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.ran(), strs(&["process.start"]));
    w.o.cancel_and_wait(&id).await.unwrap();
}

#[tokio::test]
async fn a_no_given_as_the_agent_is_set_to_auto_stands() {
    let w = world_with(false, true);
    w.agent("ceo", |s| s).await;
    let id = w.o.submit("ceo", TaskSpec::new("zzreplay")).unwrap();
    waits_on(&w, &id, "process.start").await;
    w.o.answer(&id, ApprovalDecision::Deny).unwrap();
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    w.o.wait(&id).await.unwrap();
    assert_eq!(w.ran(), strs(&["files.write", "files.edit"]));
}

#[tokio::test]
async fn a_chat_in_ask_first_and_work_sent_in_ask_first_still_ask_when_the_agent_is_set_to_auto() {
    for (chat_mode, handed) in [
        (ExecutionMode::Manual, None),
        (ExecutionMode::Auto, Some(ExecutionMode::Manual)),
    ] {
        let w = world_with(false, true);
        w.agent("ceo", |s| s).await;
        let chat = w.chat("ceo", chat_mode);
        let mut turn = said("zzreplay").thread(&chat);
        turn.person = handed.is_none();
        turn.handed = handed;
        let id = w.o.submit("ceo", turn).unwrap();
        waits_on(&w, &id, "process.start").await;
        w.agent("ceo", |s| s.allow_mutate(true)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(w.ran(), Vec::<String>::new(), "sent in {handed:?}");
        w.o.cancel_and_wait(&id).await.unwrap();
    }
}

#[tokio::test]
async fn work_that_waited_follows_the_setting_of_when_it_starts() {
    for auto in [true, false] {
        let w = world(true);
        w.agent("ceo", |s| s.allow_mutate(!auto)).await;
        w.agent("other", |s| s).await;
        let first = w.o.submit("other", said("zzblock")).unwrap();
        until("the first runs", || {
            w.o.task(&first).unwrap().state == TaskState::Running
        })
        .await;
        let s =
            w.o.schedule(
                "ceo",
                TaskSpec::new("zzreplay"),
                When::daily_at("02:00").in_zone("UTC"),
            )
            .unwrap();
        let id = w.o.run_schedule_now(&s.id).await.unwrap();
        w.agent("ceo", |s| s.allow_mutate(auto)).await;
        w.m.block.notify_one();
        w.o.wait(&id).await.unwrap();
        let (ran, asked) = if auto {
            (strs(&REPLAY), Vec::new())
        } else {
            (Vec::new(), strs(&REPLAY))
        };
        assert_eq!((w.ran(), w.asked()), (ran, asked), "auto: {auto}");
    }
}

#[tokio::test]
async fn an_unanswered_question_keeps_the_run_waiting_until_it_is_stopped() {
    let w = world_with(false, true);
    w.agent("ceo", |s| s.allow_mutate(true)).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    w.o.run("ceo", said("zzping").thread(&chat)).await.unwrap();
    let s =
        w.o.schedule(
            "ceo",
            TaskSpec::new("zzask")
                .report_to(&chat)
                .budget(ark_orchestrate::Budget::default().timeout_secs(1)),
            When::daily_at("02:00").in_zone("UTC"),
        )
        .unwrap();
    let id = w.o.run_schedule_now(&s.id).await.unwrap();
    until("it waits for the person", || {
        w.o.task(&id).is_some_and(|t| {
            t.state == TaskState::Waiting && t.waiting_on.as_deref() == Some(WAITING_PERSON)
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let waiting = w.o.task(&id).unwrap();
    assert_eq!(waiting.state, TaskState::Waiting, "no timeout ends it");
    let question = waiting.question.expect("its question stays");
    assert_eq!(question.request.action, "computer.look");
    assert!(w.o.questions().iter().any(|t| t.id == id));
    assert_eq!(w.ran(), strs(&["process.start"]));
    w.o.cancel_and_wait(&id).await.unwrap();
    assert_eq!(w.o.task(&id).unwrap().state, TaskState::Cancelled);
}

/// ADR 0128: what asks once a turn runs in the person's own Auto turn and in work it starts
/// (ADR 0107), and in a scheduled run as its agent's setting says (ADR 0181). A no is never
/// remembered, so each refused call asks.
#[tokio::test]
async fn the_screen_runs_unasked_in_auto_work_and_in_a_scheduled_run_of_an_agent_in_auto() {
    let w = world(false);
    w.agent("ceo", |s| s.allow_mutate(true).delegates_to(["helper"]))
        .await;
    w.agent("helper", |s| s.allow_mutate(true)).await;
    let chat = w.chat("ceo", ExecutionMode::Auto);
    w.o.run("ceo", said("zzscreen").thread(&chat))
        .await
        .unwrap();
    assert_eq!(w.ran(), strs(&["screen.look", "screen.click"]));
    assert_eq!(w.asked(), Vec::<String>::new());

    w.reset();
    let s =
        w.o.schedule(
            "ceo",
            TaskSpec::new("zzscreen").report_to(&chat),
            When::daily_at("02:00").in_zone("UTC"),
        )
        .unwrap();
    let id = w.o.run_schedule_now(&s.id).await.unwrap();
    w.o.wait(&id).await.unwrap();
    assert_eq!(w.ran(), strs(&["screen.look", "screen.click"]), "scheduled");
    assert_eq!(w.asked(), Vec::<String>::new(), "scheduled");

    // What it starts goes as the agent that does it is set, whatever the chat it came from.
    let both = vec!["screen.look", "screen.click"];
    for (mode, alone, ran, asked) in [
        (ExecutionMode::Auto, true, both.clone(), vec![]),
        (ExecutionMode::Manual, true, both.clone(), vec![]),
        (ExecutionMode::Auto, false, vec![], both),
    ] {
        w.agent("helper", |s| s.allow_mutate(alone)).await;
        w.reset();
        let before = w.o.tasks().len();
        let chat = w.chat("ceo", mode);
        w.o.run("ceo", said("zzkickscreen").thread(&chat))
            .await
            .unwrap();
        until("helper ran", || {
            w.o.tasks().len() >= before + 2 && w.o.tasks().iter().all(|t| t.state.is_final())
        })
        .await;
        assert_eq!(w.ran(), strs(&ran), "started from {mode:?}");
        assert_eq!(w.asked(), strs(&asked), "started from {mode:?}");
    }
}
