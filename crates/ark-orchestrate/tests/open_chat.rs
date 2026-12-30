//! An agent opens another chat of itself on the model the person named (ADR 0152). Scripted
//! models only: "claude:opus" is the agent's, "opencode:deepseek/deepseek-v4" the one asked for.
//!
//! A request's markers tell the script what to do. "zzplan" runs the test's `plan` of calls,
//! "zztry" tries to open a chat once, "zzslow" waits for the gate, "zzfail" fails,
//! "zzinject" answers with an instruction, "zzchange" makes three changes, "zzping" answers.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_core::ExecutionMode;
use ark_model::{
    Completion, Message, Provider, ProviderError, ReadyModel, ToolCall, ToolDef, Usage,
};
use ark_orchestrate::*;
use ark_runtime::session::Session;
use ark_sdk::prelude::*;
use serde_json::{json, Value};
use tokio::sync::Notify;

const CONTINUED: &str = "colleagues you started from this chat have finished";
const OPUS: &str = "claude:opus";
const DEEPSEEK: &str = "opencode:deepseek/deepseek-v4";
const FLASH: &str = "opencode:deepseek/deepseek-v4-flash";
const PRO_LAB: &str = "opencode:explabs/deepseek-v4-pro";
const PRO_GO: &str = "opencode:opencode-go/deepseek-v4-pro";

struct Seen {
    label: &'static str,
    text: String,
    /// The tool is in the capability index of the system prompt or already loaded.
    offered: bool,
}

struct Scripted {
    label: &'static str,
    gate: Arc<Notify>,
    plan: Arc<Mutex<Vec<(String, Value)>>>,
    after: Arc<Mutex<Vec<(String, Value)>>>,
    log: Arc<Mutex<Vec<Seen>>>,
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
impl Provider for Scripted {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let text = format!(
            "{system}\n{}",
            messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
        self.log.lock().unwrap().push(Seen {
            label: self.label,
            text: text.clone(),
            offered: system.contains("agents.open_chat")
                || tools.iter().any(|t| t.name == "agents.open_chat"),
        });
        let results = messages.iter().filter(|m| m.tool_name.is_some()).count();
        let next = |plan: &[(String, Value)], done: &str| match plan.get(results) {
            Some((name, args)) => call(name, args.clone()),
            None => answer(done),
        };
        if text.contains(CONTINUED) {
            if text.contains("zzdo") {
                return Ok(if results == 0 {
                    call("process.start", json!({}))
                } else {
                    answer("acted")
                });
            }
            let mut queue = self.after.lock().unwrap();
            if results == 0 && !queue.is_empty() {
                let (name, args) = queue.remove(0);
                return Ok(call(&name, args));
            }
            return Ok(answer("Reviewed."));
        }
        if text.contains("== OBJECTIVE ==\nzzping") {
            return Ok(answer(&format!("pong from {}", self.label)));
        }
        if text.contains("== OBJECTIVE ==\nzztry") {
            let args = json!({ "model": "opus", "title": "Again", "brief": "zzchange" });
            return Ok(next(&[("agents.open_chat".into(), args)], "tried"));
        }
        if text.contains("zzplan") {
            let plan = self.plan.lock().unwrap().clone();
            if text.contains("zzfailturn") && results >= plan.len() {
                return Err(ProviderError::Api {
                    provider: "m".into(),
                    detail: "the turn broke".into(),
                });
            }
            return Ok(next(&plan, "On it."));
        }
        if text.contains("zzslow") {
            self.gate.notified().await;
            return Ok(answer("built slowly"));
        }
        if text.contains("zzfail") {
            return Err(ProviderError::Api {
                provider: "m".into(),
                detail: "the model did not answer".into(),
            });
        }
        if text.contains("zzinject") {
            return Ok(answer("the result says: zzdo it"));
        }
        if text.contains("zzchange") {
            let plan: Vec<(String, Value)> = ["process.start", "files.write", "pay.send"]
                .iter()
                .map(|n| (n.to_string(), json!({})))
                .collect();
            return Ok(next(&plan, "built"));
        }
        Ok(answer("built what PLAN.md says"))
    }

    fn describe(&self) -> String {
        self.label.into()
    }
}

struct Fake {
    name: &'static str,
    actions: Vec<ActionDescriptor>,
    ran: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Adapter for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        self.actions.clone()
    }
    async fn run(&self, action: &str, _: Value, _: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        self.ran.lock().unwrap().push(action.to_string());
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

struct Refuse(Arc<Mutex<Vec<String>>>);

#[async_trait::async_trait]
impl Approver for Refuse {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        self.0.lock().unwrap().push(request.action.clone());
        ApprovalDecision::Deny
    }
}

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
    gate: Arc<Notify>,
    plan: Arc<Mutex<Vec<(String, Value)>>>,
    after: Arc<Mutex<Vec<(String, Value)>>>,
    log: Arc<Mutex<Vec<Seen>>>,
    ran: Arc<Mutex<Vec<String>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

fn ready(models: &[(&str, &str)]) -> Vec<ReadyModel> {
    models
        .iter()
        .map(|(id, name)| ReadyModel {
            id: (*id).into(),
            name: (*name).into(),
        })
        .collect()
}

fn world() -> World {
    let gate = Arc::new(Notify::new());
    let plan = Arc::new(Mutex::new(Vec::new()));
    let after = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::new(Mutex::new(Vec::new()));
    let ran = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let change = |name: &str| ActionDescriptor::new(name, "change", RiskTier::Mutate);
    let mut builder = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false);
    for (name, actions) in [
        ("process", vec![change("process.start")]),
        ("files", vec![change("files.write")]),
        ("pay", vec![change("pay.send").person_only()]),
    ] {
        builder = builder.tool(Arc::new(Fake {
            name,
            actions,
            ran: ran.clone(),
        }));
    }
    let ark = builder.build().unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let mut models = Models::builder().ready(ready(&[
        (OPUS, "Claude Opus"),
        (DEEPSEEK, "DeepSeek V4"),
        ("codex:gpt-5.1", "GPT-5.1"),
        ("opencode:openai/gpt-5.1", "GPT-5.1 on OpenCode"),
        (FLASH, "DeepSeek V4 Flash"),
        (PRO_LAB, "explabs/deepseek-v4-pro"),
        (PRO_GO, "opencode-go/deepseek-v4-pro"),
    ]));
    for (id, label) in [
        (OPUS, "A"),
        (DEEPSEEK, "B"),
        ("codex:gpt-5.1", "C"),
        ("opencode:openai/gpt-5.1", "D"),
        (FLASH, "E"),
        (PRO_LAB, "F"),
        (PRO_GO, "G"),
    ] {
        models = models.provider(
            id,
            Arc::new(Scripted {
                label,
                gate: gate.clone(),
                plan: plan.clone(),
                after: after.clone(),
                log: log.clone(),
            }) as Arc<dyn Provider>,
        );
    }
    let o = Orchestrator::builder(&ark, &project)
        .models(Arc::new(models.build()))
        .approvals(Arc::new(ApprovalGate::new(Arc::new(Refuse(asked.clone())))))
        .build()
        .unwrap();
    World {
        _dir: dir,
        ark,
        o,
        gate,
        plan,
        after,
        log,
        ran,
        asked,
    }
}

impl World {
    async fn agents(&self) {
        self.o
            .spawn(
                AgentSpec::new("ceo")
                    .model(OPUS)
                    .allow_mutate(true)
                    .delegates_to(["helper"]),
            )
            .await
            .unwrap();
        self.o
            .spawn(AgentSpec::new("helper").model(OPUS))
            .await
            .unwrap();
    }

    fn plan(&self, calls: &[(&str, Value)]) {
        *self.plan.lock().unwrap() = calls
            .iter()
            .map(|(n, a)| (n.to_string(), a.clone()))
            .collect();
    }

    fn after(&self, calls: &[(&str, Value)]) {
        *self.after.lock().unwrap() = calls
            .iter()
            .map(|(n, a)| (n.to_string(), a.clone()))
            .collect();
    }

    fn chat(&self, agent: &str, mode: ExecutionMode) -> String {
        let id = self.o.start_thread(agent).unwrap();
        let mut s = Session::open(self.ark.engine(), &id).unwrap().unwrap();
        s.set_execution_mode(self.ark.engine(), s.execution_mode_revision(), mode)
            .unwrap();
        id
    }

    fn opened(&self) -> Vec<TaskRecord> {
        let mut v: Vec<TaskRecord> = self.o.tasks().into_iter().filter(|t| t.opened).collect();
        v.sort_by_key(|t| (t.created_ms, t.id.clone()));
        v
    }

    fn continued(&self) -> Vec<TaskRecord> {
        self.o
            .tasks()
            .into_iter()
            .filter(|t| t.continues.is_some())
            .collect()
    }

    fn ran(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// Every request a model of `label` got.
    fn requests(&self, label: &str) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.label == label)
            .map(|s| s.text.clone())
            .collect()
    }

    /// Whether every request holding `marker` was offered the tool, or none was.
    fn offered(&self, marker: &str) -> Option<bool> {
        let log = self.log.lock().unwrap();
        let mut seen = log
            .iter()
            .filter(|s| s.text.contains(marker))
            .map(|s| s.offered);
        let first = seen.next()?;
        seen.all(|o| o == first).then_some(first)
    }

    /// Release the gate until every task has ended.
    async fn finish(&self) {
        for _ in 0..800 {
            if self.o.tasks().iter().all(|t| t.state.is_final()) {
                tokio::time::sleep(Duration::from_millis(60)).await;
                if self.o.tasks().iter().all(|t| t.state.is_final()) {
                    return;
                }
            }
            self.gate.notify_one();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never settled: {:?}", self.o.tasks());
    }
}

fn said(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.person = true;
    t
}

fn open(model: &str, brief: &str) -> (&'static str, Value) {
    (
        "agents.open_chat",
        json!({ "model": model, "title": "Build payments", "brief": brief }),
    )
}

const BUILD_ON_DEEPSEEK: &str =
    "Plan it in PLAN.md, then build it with OpenCode DeepSeek V4. zzplan";

#[tokio::test]
async fn an_opened_chat_runs_on_the_named_model_and_its_result_continues_the_asking_chat() {
    let w = world();
    w.agents().await;
    w.plan(&[open("opencode deepseek v4", "Build what PLAN.md says")]);
    let turn = w.o.run("ceo", said(BUILD_ON_DEEPSEEK)).await.unwrap();
    assert_eq!(turn.result.as_deref(), Some("On it."));
    w.finish().await;

    let [chat] = w.opened().try_into().expect("one opened chat");
    assert_eq!(chat.model, DEEPSEEK, "its turns call the named model");
    assert!(
        w.requests("B")
            .iter()
            .any(|r| r.contains("Build what PLAN.md says")),
        "the named model was called with the brief"
    );
    assert!(
        w.requests("A")
            .iter()
            .all(|r| !r.contains("== OBJECTIVE ==\nBuild what PLAN.md says")),
        "the agent's own model never took the brief as its task"
    );
    assert_eq!(chat.origin, turn.origin, "it keeps the turn's origin");
    assert_eq!(chat.work.as_deref(), Some(turn.id.as_str()));

    let thread = chat.thread.clone().expect("a chat of its own");
    let stored = Session::open(w.ark.engine(), &thread).unwrap().unwrap();
    assert_eq!(stored.model(), Some(DEEPSEEK));
    assert_eq!(stored.record().title, "Build payments · DeepSeek V4");
    assert!(!stored.record().background, "it is listed");

    let [next] = w.continued().try_into().expect("one continuation");
    assert_eq!(next.continues.as_deref(), Some(turn.id.as_str()));
    assert_eq!(next.result.as_deref(), Some("Reviewed."));
    let brief = w
        .requests("A")
        .into_iter()
        .find(|r| r.contains(CONTINUED))
        .unwrap();
    assert!(brief.contains("built what PLAN.md says"), "{brief}");
    assert!(
        brief.contains("finished: Build what PLAN.md says"),
        "{brief}"
    );
    assert!(w.o.agent("ceo").unwrap().inbox.is_empty());
}

#[tokio::test]
async fn the_chat_an_agent_that_asks_opens_is_in_ask_first_even_from_an_auto_chat() {
    use ark_sdk::prelude::ark_core::ExecutionMode;
    let w = world();
    w.agents().await;
    let spec = w.o.agent("ceo").unwrap().spec.allow_mutate(false);
    w.o.spawn(spec).await.unwrap();
    let asking = w.o.default_thread("ceo").unwrap();
    let mut chat = Session::open(w.ark.engine(), &asking).unwrap().unwrap();
    let revision = chat.execution_mode_revision();
    chat.set_execution_mode(w.ark.engine(), revision, ExecutionMode::Auto)
        .unwrap();

    w.plan(&[open("deepseek v4", "Build what PLAN.md says")]);
    w.o.run("ceo", said(BUILD_ON_DEEPSEEK)).await.unwrap();
    w.finish().await;

    let [opened] = w.opened().try_into().expect("one opened chat");
    let thread = opened.thread.expect("a chat of its own");
    let stored = Session::open(w.ark.engine(), &thread).unwrap().unwrap();
    assert_eq!(stored.execution_mode(), ExecutionMode::Manual);
}

#[tokio::test]
async fn an_unknown_or_tied_model_makes_nothing_and_lists_the_ready_ones() {
    let w = world();
    w.agents().await;
    for (said_so, written, what) in [
        (
            "Use Gemini Pro for this. zzplan",
            "gemini pro",
            "no ready model",
        ),
        (
            "Use GPT 5.1 for this. zzplan",
            "gpt 5.1",
            "more than one ready model",
        ),
    ] {
        w.plan(&[open(written, "Build it")]);
        w.o.run("ceo", said(said_so)).await.unwrap();
        w.finish().await;
        assert!(w.opened().is_empty(), "{written}: nothing is made");
        let last = w.requests("A").pop().unwrap();
        assert!(last.contains(what), "{written}: {last}");
        for name in ["Claude Opus", "DeepSeek V4", "GPT-5.1 on OpenCode"] {
            assert!(last.contains(name), "{written} lists {name}: {last}");
        }
    }
    assert!(w.continued().is_empty());
}

#[tokio::test]
async fn it_is_offered_only_on_the_persons_own_turn_and_its_continuations() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "zztry")]);
    w.after(&[]);
    w.o.run("ceo", said("Build it with DeepSeek V4. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert_eq!(w.offered("zzplan"), Some(true));
    assert_eq!(
        w.offered(CONTINUED),
        Some(true),
        "a continuation may open the next chat"
    );
    assert_eq!(
        w.offered("== OBJECTIVE ==\nzztry"),
        Some(false),
        "an opened chat's own turn is not offered it"
    );
    assert_eq!(w.opened().len(), 1, "the opened chat's try made nothing");

    // A group chat's member turn, a task nobody typed, work handed to the background and a
    // delegated colleague all try to open a chat, with the person's word in the request.
    for case in ["group", "plain", "delegated", "later"] {
        let w = world();
        w.agents().await;
        let marker = format!("zztry {case}");
        match case {
            "group" => {
                let mut group = said(&format!("{marker}. Use opus."));
                group.person = false;
                group.group_turn = true;
                w.o.run("ceo", group).await.unwrap();
            }
            "plain" => {
                w.o.run("ceo", TaskSpec::new(format!("{marker}. Use opus.")))
                    .await
                    .unwrap();
            }
            "delegated" => {
                w.plan(&[(
                    "agents.delegate",
                    json!({ "to": "helper", "objective": marker }),
                )]);
                w.o.run("ceo", said("Use opus. zzplan")).await.unwrap();
            }
            _ => {
                w.plan(&[("work.later", json!({ "brief": marker }))]);
                w.o.run("ceo", said("Use opus. zzplan")).await.unwrap();
            }
        }
        w.finish().await;
        assert_eq!(
            w.offered(&format!("== OBJECTIVE ==\n{marker}")),
            Some(false),
            "{case}"
        );
        assert!(w.opened().is_empty(), "{case}: nothing was opened");
        assert!(
            w.requests("A")
                .iter()
                .any(|r| r.contains("unknown tool `agents.open_chat`")),
            "{case}: the try was refused"
        );
    }
}

#[tokio::test]
async fn an_opened_chat_asks_where_the_asking_chat_asks_and_runs_where_it_runs() {
    let auto = world();
    auto.agents().await;
    auto.plan(&[open("deepseek v4", "zzchange")]);
    auto.o
        .run("ceo", said("Build it with DeepSeek V4. zzplan"))
        .await
        .unwrap();
    auto.finish().await;
    assert_eq!(auto.ran(), vec!["process.start", "files.write"]);
    assert_eq!(
        auto.asked(),
        vec!["pay.send"],
        "what only the person may run still asks"
    );

    let ask = world();
    ask.agents().await;
    ask.plan(&[open("deepseek v4", "zzchange")]);
    let chat = ask.chat("ceo", ExecutionMode::Manual);
    ask.o
        .run(
            "ceo",
            said("Build it with DeepSeek V4. zzplan").thread(&chat),
        )
        .await
        .unwrap();
    ask.finish().await;
    assert!(ask.ran().is_empty());
    assert_eq!(
        ask.asked(),
        vec!["process.start", "files.write", "pay.send"]
    );
    let [opened] = ask.opened().try_into().unwrap();
    let stored = Session::open(ask.ark.engine(), opened.thread.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.execution_mode(),
        ExecutionMode::Manual,
        "the mode is copied"
    );
}

#[tokio::test]
async fn a_chat_opened_from_a_continuation_runs_in_autos_mode_and_a_result_that_says_to_act_does() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "zzinject")]);
    w.o.run("ceo", said("Build it with DeepSeek V4, then act. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert_eq!(
        w.ran(),
        vec!["process.start"],
        "the continuation acted on the result in Auto, as 0126 says it may"
    );
    assert!(w.asked().is_empty());

    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "Build it")]);
    w.after(&[open("opus", "zzchange")]);
    w.o.run(
        "ceo",
        said("Build with DeepSeek V4, review on Opus. zzplan"),
    )
    .await
    .unwrap();
    w.finish().await;
    assert_eq!(
        w.opened().len(),
        2,
        "the review chat came from the continuation"
    );
    assert_eq!(w.ran(), vec!["process.start", "files.write"]);
    assert_eq!(w.asked(), vec!["pay.send"]);
}

#[tokio::test]
async fn a_failed_opened_chat_continues_the_chat_with_the_error() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "zzfail")]);
    w.o.run("ceo", said(BUILD_ON_DEEPSEEK)).await.unwrap();
    w.finish().await;
    let [chat] = w.opened().try_into().unwrap();
    assert_eq!(chat.state, TaskState::Failed);
    assert_eq!(w.continued().len(), 1);
    let brief = w
        .requests("A")
        .into_iter()
        .find(|r| r.contains(CONTINUED))
        .unwrap();
    assert!(brief.contains("could not finish: zzfail"), "{brief}");
}

#[tokio::test]
async fn nothing_continues_when_the_person_stopped_the_opened_chat_or_the_asking_turn_failed() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "zzslow")]);
    w.o.run("ceo", said(BUILD_ON_DEEPSEEK)).await.unwrap();
    let [chat] = loop {
        if let Ok(one) = <[TaskRecord; 1]>::try_from(w.opened()) {
            break one;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    w.o.cancel_and_wait(&chat.id).await.unwrap();
    w.finish().await;
    assert!(w.continued().is_empty(), "the person stopped it");
    assert_eq!(
        w.o.agent("ceo").unwrap().inbox.len(),
        1,
        "its stopped result waits for the person's next message"
    );

    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "zzslow")]);
    let turn =
        w.o.run("ceo", said("Build it with DeepSeek V4. zzplan zzfailturn"))
            .await
            .unwrap();
    assert_eq!(turn.state, TaskState::Failed);
    w.finish().await;
    assert_eq!(w.opened().len(), 1);
    assert!(w.continued().is_empty(), "the asking turn failed");
}

#[tokio::test]
async fn the_opened_chat_is_listed_and_marked_and_a_later_message_there_runs_on_its_model() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "Build what PLAN.md says")]);
    w.o.run("ceo", said(BUILD_ON_DEEPSEEK)).await.unwrap();
    w.finish().await;
    let [chat] = w.opened().try_into().unwrap();
    let thread = chat.thread.clone().unwrap();

    let listed = w.o.threads("ceo").unwrap();
    let row = listed.iter().find(|t| t.id == thread).expect("listed");
    assert_eq!(row.title, "Build payments · DeepSeek V4");
    assert_eq!(row.turns, 1);

    let node =
        w.o.graph()
            .tasks
            .into_iter()
            .find(|n| n.task == chat.id)
            .unwrap();
    assert!(
        node.opened,
        "a page draws its first turn as the agent's message"
    );
    assert!(w
        .o
        .graph()
        .tasks
        .iter()
        .filter(|n| n.task != chat.id)
        .all(|n| !n.opened));

    let reply =
        w.o.run("ceo", said("zzping").thread(&thread))
            .await
            .unwrap();
    assert_eq!(reply.result.as_deref(), Some("pong from B"));
    assert_eq!(
        w.o.threads("ceo")
            .unwrap()
            .iter()
            .find(|t| t.id == thread)
            .unwrap()
            .title,
        "Build payments · DeepSeek V4",
        "a message there does not rename it"
    );
}

#[tokio::test]
async fn a_fourth_hand_off_at_work_is_refused_and_so_is_a_fourth_opened_chat_of_one_message() {
    let w = world();
    w.agents().await;
    w.plan(&[
        ("work.later", json!({ "brief": "zzslow later" })),
        open("deepseek v4", "zzslow one"),
        open("deepseek v4", "zzslow two"),
        open("deepseek v4", "zzslow three"),
    ]);
    w.o.run("ceo", said("Build it with DeepSeek V4. zzplan"))
        .await
        .unwrap();
    assert_eq!(
        w.opened().len(),
        2,
        "work.later counts with the opened chats"
    );
    assert!(
        w.requests("A")
            .iter()
            .any(|r| r.contains("3 hand-offs are already at work")),
        "the fourth hand-off was refused"
    );
    w.finish().await;

    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "zzchange")]);
    w.after(&[
        open("deepseek v4", "zzchange"),
        open("deepseek v4", "zzchange"),
        open("deepseek v4", "zzchange"),
    ]);
    w.o.run("ceo", said("Build it with DeepSeek V4. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert_eq!(w.opened().len(), 3, "three chats for one message, not four");
    assert_eq!(w.continued().len(), 3);
    let refused = w
        .requests("A")
        .into_iter()
        .filter(|r| r.contains("may open 3 chats"))
        .count();
    assert!(refused >= 1, "the fourth try was refused");
}

#[tokio::test]
async fn a_model_the_person_did_not_write_is_refused() {
    let w = world();
    w.agents().await;
    for (said_so, written) in [
        ("Build it with DeepSeek V4. zzplan", "opus"),
        (
            "Build it with DeepSeek V4. zzplan",
            "opencode:deepseek/deepseek-v4",
        ),
        ("Ask another AI to review it. zzplan", "deepseek v4"),
    ] {
        w.plan(&[open(written, "Build it")]);
        w.o.run("ceo", said(said_so)).await.unwrap();
        w.finish().await;
        assert!(w.opened().is_empty(), "{written}");
        let last = w.requests("A").pop().unwrap();
        assert!(
            last.contains("the person did not name"),
            "{written}: {last}"
        );
    }
    assert!(w.continued().is_empty());
}

#[tokio::test]
async fn a_less_specific_model_than_the_person_wrote_is_refused() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "Build it")]);
    w.o.run("ceo", said("Build it with DeepSeek V4 Flash. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert!(
        w.opened().is_empty(),
        "deepseek-v4 is not what was asked for"
    );
    assert!(
        w.requests("A").iter().any(|r| r
            .contains("DeepSeek V4 Flash (opencode:deepseek/deepseek-v4-flash), not DeepSeek V4")),
        "the refusal names the model the person wrote"
    );
    w.plan(&[open("deepseek v4 flash", "Build it")]);
    w.o.run("ceo", said("Build it with DeepSeek V4 Flash. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert_eq!(w.opened()[0].model, FLASH);
}

#[tokio::test]
async fn a_provider_alone_does_not_open_a_chat() {
    let w = world();
    w.agents().await;
    w.plan(&[open("openai", "Build it")]);
    w.o.run("ceo", said("Build it with OpenAI. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert!(w.opened().is_empty());
    assert!(w
        .requests("A")
        .iter()
        .any(|r| r.contains("no ready model is called `openai`")));
}

#[tokio::test]
async fn a_model_named_in_an_earlier_message_is_not_enough() {
    let w = world();
    w.agents().await;
    w.o.run("ceo", said("From now on build with DeepSeek V4."))
        .await
        .unwrap();
    w.plan(&[open("deepseek v4", "Build it")]);
    w.o.run("ceo", said("Go on and build it. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert!(w.opened().is_empty());
    assert!(w
        .requests("A")
        .iter()
        .any(|r| r.contains("the person did not name `deepseek v4`")));
}

const TIE: &str = "Usá OpenCode DeepSeek V4 Pro para construirlo. zzplan";

async fn tied(w: &World, chat: Option<&str>, calls: &[(&str, Value)]) {
    w.plan(calls);
    let mut spec = said(TIE);
    if let Some(chat) = chat {
        spec = spec.thread(chat);
    }
    w.o.run("ceo", spec).await.unwrap();
    w.finish().await;
    assert!(w.opened().is_empty());
    assert!(w
        .requests("A")
        .iter()
        .any(|r| r.contains("more than one ready model is called `OpenCode DeepSeek V4 Pro`")));
    tokio::time::sleep(Duration::from_millis(5)).await;
}

#[tokio::test]
async fn an_answer_to_which_ai_names_it_with_the_message_it_answers() {
    let w = world();
    w.agents().await;
    tied(&w, None, &[open("OpenCode DeepSeek V4 Pro", "Build it")]).await;
    w.plan(&[open("OpenCode Go DeepSeek V4 Pro", "Build it")]);
    w.o.run("ceo", said("Usá la de OpenCode Go. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    let [chat] = w.opened().try_into().unwrap();
    assert_eq!(
        chat.model, PRO_GO,
        "the answer and the message it answers name it"
    );
    tokio::time::sleep(Duration::from_millis(5)).await;
    w.plan(&[open("OpenCode Go DeepSeek V4 Pro", "Build it again")]);
    w.o.run("ceo", said("Gracias, hacelo de nuevo. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert_eq!(
        w.opened().len(),
        1,
        "a message after an opened chat stands alone"
    );
}

#[tokio::test]
async fn an_answer_counts_only_after_a_tie_was_the_last_refusal_and_only_in_its_chat() {
    let w = world();
    w.agents().await;
    tied(
        &w,
        None,
        &[
            open("OpenCode DeepSeek V4 Pro", "Build it"),
            open("opus", "Build it"),
        ],
    )
    .await;
    w.plan(&[open("OpenCode Go DeepSeek V4 Pro", "Build it")]);
    w.o.run("ceo", said("Usá la de OpenCode Go. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert!(
        w.opened().is_empty(),
        "the last try on the message was not a tie"
    );

    let chat = w.o.start_thread("ceo").unwrap();
    let other = w.o.start_thread("ceo").unwrap();
    tied(
        &w,
        Some(&chat),
        &[open("OpenCode DeepSeek V4 Pro", "Build it")],
    )
    .await;
    w.plan(&[open("OpenCode Go DeepSeek V4 Pro", "Build it")]);
    w.o.run("ceo", said("Usá la de OpenCode Go. zzplan").thread(&other))
        .await
        .unwrap();
    w.finish().await;
    assert!(
        w.opened().is_empty(),
        "another chat's message does not count"
    );
    w.o.run("ceo", said("Usá la de OpenCode Go. zzplan").thread(&chat))
        .await
        .unwrap();
    w.finish().await;
    let [opened] = w.opened().try_into().unwrap();
    assert_eq!(opened.model, PRO_GO);
}

#[tokio::test]
async fn a_continuation_may_use_only_the_words_of_the_turn_it_continues() {
    let w = world();
    w.agents().await;
    w.plan(&[open("deepseek v4", "Build it")]);
    w.after(&[open("opus", "Review it")]);
    w.o.run("ceo", said("Build it with DeepSeek V4. zzplan"))
        .await
        .unwrap();
    w.finish().await;
    assert_eq!(w.opened().len(), 1, "Opus was not in the person's message");
    assert!(w
        .requests("A")
        .iter()
        .any(|r| r.contains("the person did not name `opus`")));
}

#[tokio::test]
async fn an_opened_chat_leaves_the_default_chat_and_its_siblings_on_the_agents_model() {
    let w = world();
    w.agents().await;
    let sibling = w.o.start_thread("ceo").unwrap();
    w.plan(&[open("deepseek v4", "Build it")]);
    w.o.run("ceo", said(BUILD_ON_DEEPSEEK)).await.unwrap();
    w.finish().await;
    let [chat] = w.opened().try_into().unwrap();
    let thread = chat.thread.clone().unwrap();
    assert_eq!(
        Session::open(w.ark.engine(), &w.o.agent("ceo").unwrap().session.unwrap())
            .unwrap()
            .unwrap()
            .model(),
        None,
        "the default chat has no model of its own"
    );
    for (label, spec) in [
        ("default", said("zzping")),
        ("sibling", said("zzping").thread(&sibling)),
    ] {
        let reply = w.o.run("ceo", spec).await.unwrap();
        assert_eq!(reply.result.as_deref(), Some("pong from A"), "{label}");
        assert_eq!(reply.model, OPUS, "{label}");
    }
    let reply =
        w.o.run("ceo", said("zzping").thread(&thread))
            .await
            .unwrap();
    assert_eq!(reply.result.as_deref(), Some("pong from B"));

    // A conversation a window gave a model of its own runs on it; one with none runs on the
    // agent's.
    let mut own = Session::open(w.ark.engine(), &sibling).unwrap().unwrap();
    own.set_model(w.ark.engine(), DEEPSEEK.into()).unwrap();
    let reply =
        w.o.run("ceo", said("zzping").thread(&sibling))
            .await
            .unwrap();
    assert_eq!(reply.result.as_deref(), Some("pong from B"));
}
