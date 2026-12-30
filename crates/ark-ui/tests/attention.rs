//! What waits for the person (ADR 0043 step 1): one list in every project, the same in the
//! window (`attention`) and the terminal (`/waiting`). Questions come from live agents; failures
//! and results are records written as the orchestrator writes them.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};

struct Notes {
    saves: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Adapter for Notes {
    fn name(&self) -> &str {
        "notes"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "notes.save",
            "save the notes",
            RiskTier::Mutate,
        )]
    }
    async fn run(&self, _: &str, _: Value, _: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

/// An agent asked to file the notes calls `notes.save`, then says "Saved."; a chat says "Hello.".
fn model() -> Arc<MockProvider> {
    Arc::new(MockProvider::new("m", vec![]).with_fallback(|req| {
        let saving = req
            .messages
            .iter()
            .any(|m| m.content.contains("file the notes"));
        let called = req.messages.iter().any(|m| m.tool_call_id.is_some());
        let (content, tool_calls) = match (saving, called) {
            (true, false) => (
                String::new(),
                vec![ToolCall {
                    id: "c".into(),
                    name: "notes.save".into(),
                    arguments: json!({}),
                }],
            ),
            (true, true) => ("Saved.".to_string(), vec![]),
            (false, _) if req.messages.iter().any(|m| m.content.contains("say a key")) => {
                ("The key is sk-ant-api03-abcdefghij".to_string(), vec![])
            }
            (false, _)
                if req
                    .messages
                    .iter()
                    .any(|m| m.content.contains("say nothing")) =>
            {
                ("  ".to_string(), vec![])
            }
            (false, _) => ("Hello.".to_string(), vec![]),
        };
        Completion {
            content,
            tool_calls,
            usage: Usage::default(),
        }
    }))
}

async fn open(dir: &std::path::Path, saves: Arc<AtomicUsize>) -> Arc<Host> {
    open_on(dir, saves, model()).await
}

async fn open_on(
    dir: &std::path::Path,
    saves: Arc<AtomicUsize>,
    provider: Arc<dyn ark_model::Provider>,
) -> Arc<Host> {
    let ark = Ark::builder()
        .store_root(dir)
        .tool(Arc::new(Notes { saves }))
        .profile(AgentProfile::builder().core_actions(["notes.save"]).build())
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
    ArkUi::new(app).open().await.unwrap().0
}

async fn project_call(host: &Arc<Host>, operation: &str, input: Value) -> anyhow::Result<Value> {
    let location = host.call("summary", json!({})).await?["location"].clone();
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "project", "id": "" },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
}

/// A conversation of `agent` the person set to ask before every change (a chat starts in Auto,
/// ADR 0107, and the person's own turn follows it, ADR 0123).
async fn asking_chat(host: &Arc<Host>, agent: &str) -> String {
    let started = project_call(host, "agent_conversation_start", json!({ "agent": agent }))
        .await
        .unwrap();
    let chat = started["conversation"].as_str().unwrap().to_string();
    host.call(
        "chat_execution_mode",
        json!({ "session": chat, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    chat
}

async fn wait_for(
    rx: &mut tokio::sync::broadcast::Receiver<Value>,
    what: &str,
    f: impl Fn(&Value) -> bool,
) -> Value {
    loop {
        let v = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .unwrap_or_else(|_| panic!("no {what}"))
            .unwrap();
        if std::env::var("SHOW").is_ok() {
            eprintln!("{v}");
        }
        if f(&v) {
            return v;
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

const DAY: u64 = 24 * 3600 * 1000;

/// A finished task's record, as the orchestrator stores it.
fn task(id: &str, project: &str, state: &str, finished_ms: u64, extra: Value) -> Value {
    let mut t = json!({
        "id": id, "project": project, "owner": "helper", "objective": format!("work {id}"),
        "origin": { "by": "external" }, "state": state, "created_ms": finished_ms - 1000,
        "started_ms": finished_ms - 900, "finished_ms": finished_ms,
        "error": format!("{id} broke"), "result": format!("{id} result"),
    });
    for (k, v) in extra.as_object().unwrap() {
        t[k] = v.clone();
    }
    t
}

fn put(dir: &std::path::Path, t: &Value) {
    let ark = Ark::builder().store_root(dir).build().unwrap();
    let id = t["id"].as_str().unwrap();
    ark.engine()
        .store
        .put_record("orch_task", id, t["project"].as_str().unwrap(), t)
        .unwrap();
}

fn post(dir: &std::path::Path, chat: &str, work: &str) {
    let ark = Ark::builder().store_root(dir).build().unwrap();
    let p = ark_runtime::Post::new("helper", format!("work {work}"), "text", true).work(work);
    ark_runtime::session::post(ark.engine(), chat, p).unwrap();
}

async fn list(host: &Arc<Host>) -> Vec<Value> {
    host.call("attention", json!({}))
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn ids(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

async fn command(host: &Arc<Host>, line: &str) -> String {
    host.call("command", json!({ "line": line }))
        .await
        .unwrap()
        .to_string()
}

/// A chat in project `name` with one turn; returns (project id, chat id).
async fn chat_in(host: &Arc<Host>, name: &str) -> (String, String) {
    host.call("switch_project", json!({ "name": name }))
        .await
        .unwrap();
    let mut rx = host.subscribe();
    host.call("send", json!({ "text": "hi" })).await.unwrap();
    wait_for(&mut rx, "the turn's end", |v| v["kind"] == "turn_finished").await;
    let s = host.call("summary", json!({})).await.unwrap();
    (
        s["project"]["id"].as_str().unwrap().to_string(),
        s["session"]["id"].as_str().unwrap().to_string(),
    )
}

/// What counts: a question in one project; in another, a failure and a result posted while
/// nobody was in the chat. What does not: a result a waiting turn took, a delegated task's
/// failure, a cancelled task, a failure older than a week, a schedule's failure its next run
/// fixed. The window and the terminal list the same items.
#[tokio::test]
async fn one_list_across_projects_in_both_front_ends() {
    let dir = tempfile::tempdir().unwrap();
    let saves = Arc::new(AtomicUsize::new(0));
    let host = open(dir.path(), saves.clone()).await;
    let (b, chat) = chat_in(&host, "books").await;
    let now = now_ms();
    for t in [
        task("fail1", &b, "failed", now - 60_000, json!({})),
        task(
            "done1",
            &b,
            "done",
            now - 30_000,
            json!({ "report_to": chat }),
        ),
        // Taken by the chat turn that waited for it: no post.
        task(
            "took1",
            &b,
            "done",
            now - 20_000,
            json!({ "report_to": chat }),
        ),
        task(
            "sub1",
            &b,
            "failed",
            now - 10_000,
            json!({ "origin": { "by": "agent", "agent": "lead", "task": "x" }, "parent": "x" }),
        ),
        task("cancel1", &b, "cancelled", now - 5_000, json!({})),
        task("old1", &b, "failed", now - 8 * DAY, json!({})),
        task(
            "sched1",
            &b,
            "failed",
            now - 9_000,
            json!({ "schedule": "s1" }),
        ),
        task(
            "sched2",
            &b,
            "done",
            now - 8_000,
            json!({ "schedule": "s1" }),
        ),
    ] {
        put(dir.path(), &t);
    }
    post(dir.path(), &chat, "done1");

    // A question in the first project.
    let (a, _) = chat_in(&host, "test").await;
    let mut rx = host.subscribe();
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    let chat = asking_chat(&host, "scribe").await;
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": { "objective": "file the notes", "thread": chat } }),
    )
    .await
    .unwrap();
    wait_for(&mut rx, "the question", |v| v["kind"] == "attention").await;

    let items = list(&host).await;
    assert_eq!(items.len(), 3, "{items:#?}");
    assert_eq!(items[0]["kind"], "question");
    assert_eq!(items[0]["project"], a.as_str());
    assert_eq!(
        ids(&items[1..]),
        vec![
            format!("finished/done1/{}", now - 30_000),
            format!("failed/fail1/{}", now - 60_000)
        ]
    );
    assert_eq!(items[1]["place"], "books · hi");
    assert_eq!(items[2]["place"], "books · helper");

    let waiting = command(&host, "/waiting").await;
    for it in &items {
        assert!(waiting.contains(it["line"].as_str().unwrap()), "{waiting}");
        assert!(waiting.contains(it["place"].as_str().unwrap()), "{waiting}");
    }
    assert_eq!(saves.load(Ordering::SeqCst), 0);
}

/// A failure in an agent's chat goes away once a later task of that agent finishes in the same
/// chat. A failure in another chat of the agent, or with no chat, stays.
#[tokio::test]
async fn a_failure_clears_when_the_same_chat_works_later() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (b, _) = chat_in(&host, "books").await;
    let now = now_ms();
    for t in [
        task(
            "bad-a",
            &b,
            "failed",
            now - 5_000,
            json!({ "thread": "chat-a" }),
        ),
        task(
            "bad-b",
            &b,
            "failed",
            now - 4_000,
            json!({ "thread": "chat-b" }),
        ),
        task(
            "ok-a",
            &b,
            "done",
            now - 1_000,
            json!({ "thread": "chat-a" }),
        ),
    ] {
        put(dir.path(), &t);
    }
    assert_eq!(
        ids(&list(&host).await),
        vec![format!("failed/bad-b/{}", now - 4_000)]
    );
}

/// The model of [`model`], refusing every call while `down`.
struct Breaks {
    down: Arc<AtomicBool>,
    model: Arc<MockProvider>,
}

#[async_trait::async_trait]
impl ark_model::Provider for Breaks {
    fn describe(&self) -> String {
        self.model.describe()
    }
    async fn complete(
        &self,
        system: &str,
        messages: &[ark_model::Message],
        tools: &[ark_model::ToolDef],
    ) -> ark_model::Result<Completion> {
        if self.down.load(Ordering::SeqCst) {
            return Err(ark_model::ProviderError::Api {
                provider: "mock".into(),
                detail: "it is down".into(),
            });
        }
        self.model.complete(system, messages, tools).await
    }
}

async fn turn(host: &Arc<Host>, chat: &str, text: &str) {
    let mut rx = host.subscribe();
    host.call("chat_send", json!({ "session": chat, "text": text }))
        .await
        .unwrap();
    wait_for(&mut rx, "the turn's end", |v| v["kind"] == "turn_finished").await;
}

/// Work that failed in an agent's chat, then Continue there: once that finishes, nothing needs the
/// person, in the list and in the count made from it.
#[tokio::test]
async fn a_failed_turn_leaves_the_list_once_continue_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let down = Arc::new(AtomicBool::new(false));
    let provider = Arc::new(Breaks {
        down: down.clone(),
        model: model(),
    });
    let host = open_on(dir.path(), Arc::new(AtomicUsize::new(0)), provider).await;
    chat_in(&host, "books").await;
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe" } }),
    )
    .await
    .unwrap();
    let chat = asking_chat(&host, "scribe").await;
    down.store(true, Ordering::SeqCst);
    let mut rx = host.subscribe();
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": { "objective": "close the week", "thread": chat } }),
    )
    .await
    .unwrap();
    wait_for(&mut rx, "the failure", |v| v["kind"] == "attention").await;
    let failed = list(&host).await;
    assert_eq!(failed.len(), 1, "{failed:#?}");
    assert_eq!(failed[0]["kind"], "failed", "{failed:#?}");
    down.store(false, Ordering::SeqCst);
    turn(&host, &chat, "Continue").await;
    let left = list(&host).await;
    assert!(left.iter().all(|i| i["kind"] != "failed"), "{left:#?}");
}

/// A question in a project that is not current, answered from the terminal by its number. The
/// window hears about it without reading anything: the card goes, the list changes.
#[tokio::test]
async fn the_terminal_answers_a_question_in_another_project() {
    let dir = tempfile::tempdir().unwrap();
    let saves = Arc::new(AtomicUsize::new(0));
    let host = open(dir.path(), saves.clone()).await;
    chat_in(&host, "books").await;
    let mut rx = host.subscribe();
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    let chat = asking_chat(&host, "scribe").await;
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": { "objective": "file the notes", "thread": chat } }),
    )
    .await
    .unwrap();
    let asked = wait_for(&mut rx, "the question", |v| v["kind"] == "approval").await;
    // It says where it comes from, for a window in another project ("Always in this project").
    assert_eq!(asked["project"]["name"], "books", "{asked}");
    assert_eq!(
        asked["face"]["name"], "scribe",
        "whose picture a notification shows"
    );
    chat_in(&host, "test").await;
    let hello = host.call("hello", json!({})).await.unwrap();
    assert_eq!(hello["approvals"][0]["project"]["name"], "books", "{hello}");
    let question = list(&host).await[0]["id"].as_str().unwrap().to_string();

    // A number answers only the list the person saw.
    assert!(command(&host, "/waiting 1 once")
        .await
        .contains("/waiting shows it"));
    command(&host, "/waiting").await;
    let opened = command(&host, "/waiting 1").await;
    assert!(opened.contains("/waiting 1 once"), "{opened}");
    let mut rx = host.subscribe();
    let answered = command(&host, "/waiting 1 once").await;
    assert!(answered.contains("Answered"), "{answered}");
    wait_for(&mut rx, "the card to go", |v| {
        v["kind"] == "approval_closed" && v["id"] == question.as_str()
    })
    .await;
    wait_for(&mut rx, "the list to change", |v| v["kind"] == "attention").await;
    for _ in 0..100 {
        if saves.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(saves.load(Ordering::SeqCst), 1, "the call ran once");
    assert!(list(&host).await.is_empty());
}

/// Clearing is kept across a restart; a retry that fails again is a new item. Numbers answer
/// the list the person saw, also when newer work arrives. Opening the chat a result was posted
/// into clears it.
#[test]
fn cleared_stays_cleared_and_opening_a_chat_clears_what_was_posted_there() {
    let dir = tempfile::tempdir().unwrap();
    let saves = Arc::new(AtomicUsize::new(0));
    let now = now_ms();
    let (b, chat) = {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let path = dir.path().to_path_buf();
        let s = saves.clone();
        rt.block_on(async move {
            let host = open(&path, s).await;
            let (b, chat) = chat_in(&host, "books").await;
            put(&path, &task("fail1", &b, "failed", now - 60_000, json!({})));
            command(&host, "/waiting").await;
            // Newer work would be number 1 now; 1 is still what the person saw.
            put(&path, &task("fail2", &b, "failed", now - 1_000, json!({})));
            let opened = command(&host, "/waiting 1").await;
            assert!(opened.contains("fail1 broke"), "{opened}");
            assert_eq!(
                ids(&list(&host).await),
                vec![format!("failed/fail2/{}", now - 1_000)]
            );
            host.call(
                "attention_clear",
                json!({ "id": format!("failed/fail2/{}", now - 1_000) }),
            )
            .await
            .unwrap();
            assert!(list(&host).await.is_empty());
            (b, chat)
        })
    };

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let host = open(dir.path(), saves.clone()).await;
        assert!(list(&host).await.is_empty(), "cleared stays cleared");
        // Retried and failed again: a new item.
        put(
            dir.path(),
            &task("fail1", &b, "failed", now - 500, json!({})),
        );
        assert_eq!(
            ids(&list(&host).await),
            vec![format!("failed/fail1/{}", now - 500)]
        );
        host.call(
            "attention_clear",
            json!({ "id": format!("failed/fail1/{}", now - 500) }),
        )
        .await
        .unwrap();

        // A result posted into a chat while the person is elsewhere waits, until they open it.
        put(
            dir.path(),
            &task("done1", &b, "done", now - 100, json!({ "report_to": chat })),
        );
        post(dir.path(), &chat, "done1");
        host.call("new_session", json!({})).await.unwrap();
        assert_eq!(list(&host).await.len(), 1);
        host.call("open_session", json!({ "id": chat }))
            .await
            .unwrap();
        assert!(list(&host).await.is_empty(), "opening the chat cleared it");
        // Entering a project opens its latest chat: what was posted there is seen too.
        put(
            dir.path(),
            &task("done2", &b, "done", now - 50, json!({ "report_to": chat })),
        );
        host.call("switch_project", json!({ "name": "elsewhere" }))
            .await
            .unwrap();
        post(dir.path(), &chat, "done2");
        assert_eq!(list(&host).await.len(), 1);
        host.call("open_project", json!({ "id": b })).await.unwrap();
        assert!(
            list(&host).await.is_empty(),
            "entering the project cleared it"
        );
        // A question cannot be cleared.
        assert!(host
            .call("attention_clear", json!({ "id": "q-none" }))
            .await
            .is_err());
    });
}

/// A result posted into the chat the host has open is not seen until a window says it shows
/// that chat: the host has a current chat also when no window is open (a closed tab).
#[tokio::test]
async fn a_post_waits_until_a_window_shows_its_chat() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (_, chat) = chat_in(&host, "books").await;
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    let mut rx = host.subscribe();
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": { "objective": "say hello", "report_to": chat } }),
    )
    .await
    .unwrap();
    wait_for(&mut rx, "the post", |v| v["kind"] == "post").await;
    wait_for(&mut rx, "the list to change", |v| v["kind"] == "attention").await;
    let items = list(&host).await;
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0]["kind"], "finished");
    assert_eq!(items[0]["chat"], chat.as_str());

    host.call("attention_seen", json!({ "session": chat }))
        .await
        .unwrap();
    assert!(list(&host).await.is_empty(), "the window showed it");
}

#[tokio::test]
async fn an_answer_posted_as_a_message_is_the_notice_and_the_window_gets_it_as_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (_, chat) = chat_in(&host, "books").await;
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    let mut rx = host.subscribe();
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": {
            "objective": "say hello", "report_to": chat, "reply": true } }),
    )
    .await
    .unwrap();
    let post = wait_for(&mut rx, "the post", |v| v["kind"] == "post").await;
    assert_eq!(post["post"]["kind"], "message");
    wait_for(&mut rx, "the list to change", |v| v["kind"] == "attention").await;
    let items = list(&host).await;
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(
        items[0]["line"], "Hello.",
        "the notice says what the agent said"
    );
}

/// What a message answer says in the notice, for each answer the agent gives.
async fn notice_for(objective: &str) -> (Value, String) {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (_, chat) = chat_in(&host, "books").await;
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    let mut rx = host.subscribe();
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": {
            "objective": objective, "report_to": chat, "reply": true } }),
    )
    .await
    .unwrap();
    let post = wait_for(&mut rx, "the post", |v| v["kind"] == "post").await;
    wait_for(&mut rx, "the list to change", |v| v["kind"] == "attention").await;
    let items = list(&host).await;
    assert_eq!(items.len(), 1, "{items:#?}");
    (
        post["post"].clone(),
        items[0]["line"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn the_notice_and_the_chat_hide_a_secret_and_an_empty_answer_reads_the_same_in_both() {
    let (post, line) = notice_for("say a key").await;
    assert_eq!(post["text"], "The key is [redacted]");
    assert_eq!(line, "The key is [redacted]");
    let (post, line) = notice_for("say nothing").await;
    assert_eq!(post["ok"], false);
    assert_eq!(post["text"], ark_interact::ark_orchestrate::EMPTY_ANSWER);
    assert_eq!(line, post["text"].as_str().unwrap());
}

async fn done(host: &Arc<Host>) -> Vec<Value> {
    let v = host.call("attention", json!({ "done": true })).await;
    v.unwrap().as_array().unwrap().clone()
}

/// What the work left stays in the list of what was done, read or not, until it is cleared; the
/// list of what waits holds only what is unread, and names nothing of it.
#[tokio::test]
async fn done_work_says_what_it_left_and_stays_until_it_is_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (b, chat) = chat_in(&host, "books").await;
    let now = now_ms();
    let secret = format!(
        "## Sent\n\nIt went out with key sk-ant-{}",
        "a1B2c3D4e5F6g7H8".repeat(4)
    );
    let wrote = json!([
        "report.md",
        "../../outside.txt",
        "/etc/hosts",
        "data/sales.csv"
    ]);
    put(
        dir.path(),
        &task(
            "posted",
            &b,
            "done",
            now - 100,
            json!({ "report_to": chat, "result": secret, "run_ms": 65_000, "written": wrote }),
        ),
    );
    post(dir.path(), &chat, "posted");
    // The person's own turn, a group chat's turn and work an agent gave another.
    put(
        dir.path(),
        &task(
            "turn",
            &b,
            "done",
            now - 200,
            json!({ "person": true, "thread": "t-1" }),
        ),
    );
    put(
        dir.path(),
        &task(
            "member",
            &b,
            "done",
            now - 300,
            json!({ "group_turn": true }),
        ),
    );
    put(
        dir.path(),
        &task(
            "given",
            &b,
            "done",
            now - 400,
            json!({ "origin": { "by": "agent", "agent": "lead", "task": "x" }, "parent": "x" }),
        ),
    );
    host.call("new_session", json!({})).await.unwrap();

    let unread = list(&host).await;
    let posted = format!("finished/posted/{}", now - 100);
    assert_eq!(ids(&unread), vec![posted.clone()]);
    assert!(unread[0].get("done").is_none(), "{:#?}", unread[0]);

    let all = done(&host).await;
    assert_eq!(
        ids(&all),
        vec![posted.clone(), format!("finished/turn/{}", now - 200)]
    );
    let left = &all[0]["done"];
    assert!(
        left["said"]
            .as_str()
            .unwrap()
            .starts_with("## Sent\n\nIt went"),
        "its lines are kept: {left}"
    );
    assert_eq!(left["files"], json!(["report.md", "data/sales.csv"]));
    assert_eq!(
        (left["ran_ms"].as_u64(), &left["seen"]),
        (Some(65_000), &json!(false))
    );
    assert!(
        !left["said"].as_str().unwrap().contains("a1B2c3D4"),
        "{left}"
    );
    // A turn the person typed is not news.
    assert_eq!(all[1]["done"]["said"], "turn result");
    assert_eq!(all[1]["done"]["chat"], "t-1");
    assert_eq!(all[1]["done"]["seen"], true);

    // Its whole answer hides the secret too, and reading it keeps it.
    let opened = host
        .call("attention_open", json!({ "id": posted }))
        .await
        .unwrap();
    assert!(
        !opened["text"].as_str().unwrap().contains("a1B2c3D4"),
        "{opened}"
    );
    assert!(list(&host).await.is_empty());
    let read = done(&host).await;
    assert_eq!(ids(&read), ids(&all));
    assert_eq!(read[0]["done"]["seen"], true);

    // Also after a restart.
    drop(host);
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let read = done(&host).await;
    assert_eq!(ids(&read), ids(&all));
    assert_eq!(read[0]["done"]["seen"], true);

    // Only Clear takes it out, in both lists; Undo puts it back as read.
    host.call("attention_clear", json!({ "id": posted }))
        .await
        .unwrap();
    assert_eq!(done(&host).await.len(), 1);
    host.call("attention_restore", json!({ "id": posted }))
        .await
        .unwrap();
    assert_eq!(ids(&done(&host).await), ids(&all));
    assert!(list(&host).await.is_empty(), "it does not wait again");
    assert!(host
        .call("attention_restore", json!({ "id": "finished/none/1" }))
        .await
        .is_err());
}

/// Going into a chat reads what was posted there; it does not bring back what was cleared, nor
/// a mark from before marks said "seen".
#[tokio::test]
async fn a_chat_opened_reads_its_results_and_a_cleared_one_stays_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (b, chat) = chat_in(&host, "books").await;
    let now = now_ms();
    for (id, ago) in [("one", 100), ("old", 200)] {
        put(
            dir.path(),
            &task(id, &b, "done", now - ago, json!({ "report_to": chat })),
        );
        post(dir.path(), &chat, id);
    }
    let old = format!("finished/old/{}", now - 200);
    Ark::builder()
        .store_root(dir.path())
        .build()
        .unwrap()
        .engine()
        .store
        .put_record(
            "attention_cleared",
            &old,
            &b,
            &json!({ "id": old, "at_ms": now, "by": null }),
        )
        .unwrap();
    host.call("new_session", json!({})).await.unwrap();
    assert_eq!(done(&host).await.len(), 1);
    host.call("attention_seen", json!({ "session": chat }))
        .await
        .unwrap();
    assert!(list(&host).await.is_empty());
    let read = done(&host).await;
    assert_eq!(ids(&read), vec![format!("finished/one/{}", now - 100)]);
    assert_eq!(read[0]["done"]["seen"], true);
}

/// How many times a window reads the list because of one call: once for each `attention`.
async fn reads(host: &Arc<Host>, method: &str, params: Value) -> usize {
    let mut rx = host.subscribe();
    host.call(method, params).await.unwrap();
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|v| v["kind"] == "attention")
        .count()
}

#[tokio::test]
async fn a_move_sends_attention_only_when_the_list_changed() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), Arc::new(AtomicUsize::new(0))).await;
    let (b, chat) = chat_in(&host, "books").await;
    let mut quiet = vec![chat.clone()];
    for _ in 0..4 {
        host.call("new_session", json!({})).await.unwrap();
        let mut rx = host.subscribe();
        host.call("send", json!({ "text": "hi" })).await.unwrap();
        wait_for(&mut rx, "the turn's end", |v| v["kind"] == "turn_finished").await;
        let s = host.call("summary", json!({})).await.unwrap();
        quiet.push(s["session"]["id"].as_str().unwrap().to_string());
    }
    let mut n = 0;
    for id in &quiet {
        n += reads(&host, "open_session", json!({ "id": id })).await;
    }
    assert_eq!(n, 0, "5 chats with nothing waiting");

    let result = |id: &str| {
        let report = json!({ "report_to": chat });
        put(dir.path(), &task(id, &b, "done", now_ms(), report));
        post(dir.path(), &chat, id);
    };
    result("one");
    let n = reads(&host, "open_session", json!({ "id": chat })).await;
    assert_eq!(n, 1, "a result was seen");

    host.call("new_session", json!({})).await.unwrap();
    result("two");
    let line = json!({ "line": format!("/resume {chat}") });
    assert_eq!(reads(&host, "command", line).await, 1, "a typed command");

    let (c, only) = chat_in(&host, "other").await;
    host.call("switch_project", json!({ "name": "books" }))
        .await
        .unwrap();
    let report = json!({ "report_to": only });
    put(dir.path(), &task("three", &c, "done", now_ms(), report));
    post(dir.path(), &only, "three");
    let n = reads(&host, "new_session", json!({ "project": c })).await;
    assert_eq!(n, 1, "the project's latest chat was opened on the way");

    let title = json!({ "id": chat, "title": "Ledger" });
    let n = reads(&host, "rename_session", title).await;
    assert_eq!(n, 1, "a row names its chat");
    let name = json!({ "id": b, "name": "accounts" });
    let n = reads(&host, "rename_project", name).await;
    assert_eq!(n, 1, "a row names its project");
}
