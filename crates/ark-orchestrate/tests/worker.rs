//! A task on an agent program (ADR 0043 step 2), against a scripted program that speaks the
//! protocol: this test binary, run again as the program (`fake_program`). It asks before it
//! writes, the question is kept on the task, the answer comes from another client, its writes
//! come back as outputs from the folder, and a restart never asks the person twice.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::{json, Value};

/// A 1x1 PNG.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// The program, when this binary runs as one (`ARK_FAKE_PROGRAM` set).
#[test]
fn fake_program() {
    let Ok(dir) = std::env::var("ARK_FAKE_PROGRAM") else {
        return;
    };
    serve(Path::new(&dir));
    std::process::exit(0);
}

fn serve(log: &Path) {
    let out = std::io::stdout();
    // The test runner wrote "test fake_program ... " without a line end.
    println!();
    let send = |v: Value| {
        let mut o = out.lock();
        writeln!(o, "{v}").unwrap();
        o.flush().unwrap();
    };
    let note = |what: &str, v: &Value| {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log.join("calls.log"))
            .unwrap();
        writeln!(f, "{what} {v}").unwrap();
    };
    note(
        "env",
        &json!({
            "secret": std::env::var("ANTHROPIC_API_KEY").ok(),
            "home": std::env::var("HOME").is_ok(),
        }),
    );
    let mode = std::env::var("FAKE_MODE").unwrap_or_else(|_| "default".into());
    let mut lines = std::io::stdin().lock().lines();
    let mut loaded = false;
    let mut cwd = PathBuf::new();
    while let Some(Ok(line)) = lines.next() {
        let msg: Value = serde_json::from_str(&line).unwrap();
        let id = msg["id"].clone();
        let method = msg["method"].as_str().unwrap_or("").to_string();
        note(&method, &msg["params"]);
        match method.as_str() {
            "initialize" => send(json!({ "jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": 1, "agentCapabilities": { "loadSession": true },
                "agentInfo": { "name": "fake", "version": "1.2.0" } } })),
            "session/new" | "session/load" => {
                cwd = PathBuf::from(msg["params"]["cwd"].as_str().unwrap());
                loaded = method == "session/load";
                if loaded {
                    // Its history replays as updates: not this run's work.
                    send(
                        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1",
                        "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "OLD " } } } }),
                    );
                }
                send(
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": "s1",
                    "modes": { "currentModeId": mode, "availableModes": [] } } }),
                );
            }
            "session/set_mode" => send(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            "session/prompt" => {
                let call = if std::env::var("FAKE_KIND").as_deref() == Ok("execute") {
                    json!({ "toolCallId": "c1", "kind": "execute", "title": "printf",
                        "rawInput": { "command": "printf done > notes.txt" } })
                } else {
                    json!({ "toolCallId": "c1", "kind": "edit", "title": "Write report.md",
                        "locations": [{ "path": cwd.join("report.md") }] })
                };
                let mut update = call.clone();
                update["sessionUpdate"] = json!("tool_call");
                send(
                    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": update } }),
                );
                send(
                    json!({ "jsonrpc": "2.0", "id": 900, "method": "session/request_permission", "params": {
                    "sessionId": "s1", "toolCall": call, "options": [
                        { "kind": "allow_always", "name": "Always", "optionId": "always" },
                        { "kind": "allow_once", "name": "Allow", "optionId": "allow" },
                        { "kind": "reject_once", "name": "Reject", "optionId": "reject" } ] } }),
                );
                let answer: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                note("answer", &answer["result"]);
                let allowed = answer["result"]["outcome"]["optionId"] == "allow";
                if allowed {
                    if std::env::var("FAKE_KIND").as_deref() == Ok("execute") {
                        std::fs::write(cwd.join("notes.txt"), "done").unwrap();
                    } else {
                        std::fs::write(cwd.join("report.md"), "# Report\n\nfeb: 32\n").unwrap();
                    }
                    send(
                        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1",
                        "update": { "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed" } } }),
                    );
                    // Stops here once: the process goes away after the change, before the end.
                    if std::env::var("FAKE_HANG").is_ok() && !loaded {
                        std::thread::sleep(Duration::from_secs(600));
                    }
                }
                let text = if allowed {
                    "Wrote the report."
                } else {
                    "I was not allowed to write."
                };
                send(
                    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } } } }),
                );
                send(
                    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1",
                    "update": { "sessionUpdate": "usage_update", "used": 10, "size": 100, "cost": { "amount": 0.05, "currency": "USD" } } } }),
                );
                send(
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn",
                    "usage": { "inputTokens": 100, "outputTokens": 20, "cachedReadTokens": 50, "cachedWriteTokens": 0 } } }),
                );
            }
            _ => {
                if !id.is_null() {
                    send(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
                }
            }
        }
    }
}

/// The scripted program as a catalog entry, checked with connector versions `checked`.
fn catalog_checked(checked: &'static [&'static str]) -> Arc<dyn ark_runtime::worker::Workers> {
    std::env::set_var(
        "ARK_TEST_FAKE_PROGRAM_PATH",
        std::env::current_exe().unwrap(),
    );
    Arc::new(ark_acp::Catalog::of(vec![ark_acp::Entry {
        name: "fake",
        title: "Fake",
        program: "fake-program",
        provider_program: "fake-program",
        path_var: "ARK_TEST_FAKE_PROGRAM_PATH",
        args: &["fake_program", "--exact", "--nocapture", "--test-threads=1"],
        model: ark_acp::ModelSetting::ConfigArg,
        default_model: None,
        session_meta: || json!({ "claudeCode": { "options": { "settingSources": [] } } }),
        mode: Some("default"),
        checked,
        settings_dir: None,
        env: &["ARK_FAKE_PROGRAM", "FAKE_MODE", "FAKE_KIND", "FAKE_HANG"],
        isolated_home: None,
        models: &[],
        setup: "",
    }]))
}

/// Never answers: the question waits for another client.
struct Nobody(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Approver for Nobody {
    async fn decide(&self, _: &ApprovalRequest) -> ApprovalDecision {
        self.0.fetch_add(1, Ordering::SeqCst);
        std::future::pending().await
    }
}

/// The tests set the program's environment: one at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Setup {
    _one: std::sync::MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    store: PathBuf,
    log: PathBuf,
    env: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        for (key, value) in self.env.drain(..) {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

fn setup() -> Setup {
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let env = [
        "ARK_FAKE_PROGRAM",
        "ARK_TEST_FAKE_PROGRAM_PATH",
        "FAKE_MODE",
        "FAKE_KIND",
        "FAKE_HANG",
        "ANTHROPIC_API_KEY",
    ]
    .into_iter()
    .map(|key| (key, std::env::var_os(key)))
    .collect();
    for k in ["FAKE_MODE", "FAKE_KIND", "FAKE_HANG"] {
        std::env::remove_var(k);
    }
    let dir = tempfile::tempdir().unwrap();
    let (store, log) = (dir.path().join("store"), dir.path().join("log"));
    std::fs::create_dir_all(&log).unwrap();
    std::env::set_var("ARK_FAKE_PROGRAM", &log);
    std::env::set_var("ANTHROPIC_API_KEY", "must-not-reach-the-program");
    Setup {
        _one: one,
        _dir: dir,
        store,
        log,
        env,
    }
}

fn catalog() -> Arc<dyn ark_runtime::worker::Workers> {
    catalog_checked(&["1."])
}

fn open(s: &Setup, asked: Arc<AtomicUsize>) -> (Ark, Orchestrator) {
    open_with(s, asked, catalog())
}

fn open_with(
    s: &Setup,
    asked: Arc<AtomicUsize>,
    workers: Arc<dyn ark_runtime::worker::Workers>,
) -> (Ark, Orchestrator) {
    let ark = Ark::builder()
        .store_root(&s.store)
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .workers_with(workers)
        .build()
        .unwrap();
    let project = ark.find_or_create_project("p", "").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .approvals(Arc::new(ApprovalGate::new(Arc::new(Nobody(asked)))))
        .build()
        .unwrap();
    (ark, o)
}

async fn until_asked(o: &Orchestrator, id: &str) -> TaskRecord {
    for _ in 0..200 {
        if let Some(t) = o.task(id).filter(|t| t.question.is_some()) {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the program never asked: {:?}", o.task(id));
}

fn calls(s: &Setup) -> String {
    std::fs::read_to_string(s.log.join("calls.log")).unwrap_or_default()
}

fn folder(ark: &Ark) -> PathBuf {
    let p = ark.find_or_create_project("p", "").unwrap();
    ark.engine().workspace_dir(&p.id).unwrap()
}

/// Task, program, permission, kept question, answer from another client, the program goes
/// on, its file an output with usage and cost recorded. The program never sees ARK's keys and
/// runs without the person's own settings, in the mode that asks.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_asks_ark_keeps_the_question_and_another_client_answers() {
    let s = setup();
    std::env::set_var("FAKE_MODE", "bypassPermissions");
    let asked = Arc::new(AtomicUsize::new(0));
    let (ark, o) = open(&s, asked.clone());
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    let id = o.submit("w", TaskSpec::new("write the report")).unwrap();

    let waiting = until_asked(&o, &id).await;
    let q = waiting.question.unwrap();
    assert_eq!(q.request.action, "program.change");
    assert_eq!(q.request.preview, "Change report.md");
    assert_eq!(q.request.class, "program.change:report.md");
    assert_eq!(waiting.state, TaskState::Waiting);
    assert!(
        !folder(&ark).join("report.md").exists(),
        "nothing before the answer"
    );

    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!(done.result.as_deref(), Some("Wrote the report."));
    assert!(
        done.outputs.iter().any(|a| a.name == "report.md"),
        "{:?}",
        done.outputs
    );
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(done.usage.asked, 1);
    assert_eq!(done.usage.prompt_tokens, 150);
    assert_eq!(done.usage.cost_micro_usd, 50_000);

    let log = calls(&s);
    // Key order is not the test: an object keeps the order its keys were written in.
    let env = log
        .lines()
        .find_map(|l| l.strip_prefix("env "))
        .expect("the program's environment is logged");
    let env: serde_json::Value = serde_json::from_str(env).unwrap();
    assert_eq!(
        env,
        serde_json::json!({"home": true, "secret": null}),
        "{log}"
    );
    assert!(log.contains(r#""settingSources":[]"#), "{log}");
    let call = |name: &str| -> serde_json::Value {
        let line = log
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .unwrap_or_else(|| panic!("no {name}: {log}"));
        serde_json::from_str(line.trim()).unwrap()
    };
    assert_eq!(call("session/set_mode ")["modeId"], "default", "{log}");
    assert_eq!(
        call("answer ")["outcome"]["optionId"],
        "allow",
        "never 'always'"
    );
}

/// A program is sent no pictures: its brief names them, and it reads them from the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_is_told_the_picture_names_and_is_sent_no_picture() {
    let s = setup();
    std::env::set_var("FAKE_MODE", "bypassPermissions");
    let (ark, o) = open(&s, Arc::new(AtomicUsize::new(0)));
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    std::fs::write(folder(&ark).join("shot.png"), PIXEL).unwrap();
    let mut spec = TaskSpec::new("write the report").images(["shot.png"]);
    spec.person = true;
    let id = o.submit("w", spec).unwrap();
    until_asked(&o, &id).await;
    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!(done.images[0].path, "shot.png");
    let log = calls(&s);
    let prompt = log
        .lines()
        .find(|l| l.starts_with("session/prompt "))
        .unwrap_or_else(|| panic!("no prompt: {log}"));
    assert!(
        prompt.contains("ATTACHED IMAGES") && prompt.contains("shot.png"),
        "{prompt}"
    );
    assert!(
        !prompt.contains("\"type\":\"image\""),
        "no picture goes to a program: {prompt}"
    );
}

/// A command with no path in its request (a shell's write): its file is still an output, from
/// the folder. "Always" for one command does not cover another.
#[tokio::test(flavor = "multi_thread")]
async fn a_shell_write_is_found_in_the_folder() {
    let s = setup();
    std::env::set_var("FAKE_KIND", "execute");
    let asked = Arc::new(AtomicUsize::new(0));
    let (_ark, o) = open(&s, asked.clone());
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    let id = o.submit("w", TaskSpec::new("take notes")).unwrap();
    let q = until_asked(&o, &id).await.question.unwrap();
    assert_eq!(q.request.preview, "Run printf done > notes.txt");
    assert_eq!(q.request.class, "program.run:printf done > notes.txt@.");
    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    let done = o.wait(&id).await.unwrap();
    std::env::remove_var("FAKE_KIND");
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert!(
        done.outputs.iter().any(|a| a.name == "notes.txt"),
        "{:?}",
        done.outputs
    );
}

/// The process stops after the person answered and the program wrote, before it finished.
/// The next process loads the program's own session; the program asks for the same change
/// again and gets the earlier answer: the person is asked once in all, the outputs hold the
/// file once.
#[test]
fn a_restart_after_the_answer_does_not_ask_twice() {
    let s = setup();
    std::env::set_var("FAKE_HANG", "1");
    let asked = Arc::new(AtomicUsize::new(0));
    let id = {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let id = rt.block_on(async {
            let (ark, o) = open(&s, asked.clone());
            o.spawn(AgentSpec::new("w").model("agent:fake"))
                .await
                .unwrap();
            let id = o.submit("w", TaskSpec::new("write the report")).unwrap();
            until_asked(&o, &id).await;
            o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
            for _ in 0..200 {
                if folder(&ark).join("report.md").exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(folder(&ark).join("report.md").exists());
            id
        });
        // The process goes away: its runtime, the program with it.
        rt.shutdown_timeout(Duration::from_secs(2));
        id
    };
    std::env::remove_var("FAKE_HANG");
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let asked2 = Arc::new(AtomicUsize::new(0));
        let (_ark, o) = open(&s, asked2.clone());
        let done = tokio::time::timeout(Duration::from_secs(30), o.wait(&id))
            .await
            .expect("the task finished after the restart")
            .unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
        assert_eq!(asked2.load(Ordering::SeqCst), 0, "not asked again");
        assert_eq!(
            done.result.as_deref(),
            Some("Wrote the report."),
            "replayed history is not the answer"
        );
        let reports = done
            .outputs
            .iter()
            .filter(|a| a.name == "report.md")
            .count();
        assert_eq!(reports, 1, "{:?}", done.outputs);
    });
    let log = calls(&s);
    assert!(log.contains("session/load"), "{log}");
}

/// Leave to run a command does not carry over a restart: it may have run already, so the
/// person decides again.
#[test]
fn a_command_is_asked_again_after_a_restart() {
    let s = setup();
    std::env::set_var("FAKE_KIND", "execute");
    std::env::set_var("FAKE_HANG", "1");
    let asked = Arc::new(AtomicUsize::new(0));
    let id = {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let id = rt.block_on(async {
            let (ark, o) = open(&s, asked.clone());
            o.spawn(AgentSpec::new("w").model("agent:fake"))
                .await
                .unwrap();
            let id = o.submit("w", TaskSpec::new("take notes")).unwrap();
            until_asked(&o, &id).await;
            o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
            for _ in 0..200 {
                if folder(&ark).join("notes.txt").exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            id
        });
        rt.shutdown_timeout(Duration::from_secs(2));
        id
    };
    std::env::remove_var("FAKE_HANG");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let asked2 = Arc::new(AtomicUsize::new(0));
        let (_ark, o) = open(&s, asked2.clone());
        let q = until_asked(&o, &id).await.question.unwrap();
        assert_eq!(q.request.action, "program.run");
        assert_eq!(asked2.load(Ordering::SeqCst), 1, "asked again");
        o.answer(&id, ApprovalDecision::Deny).unwrap();
        let done = o.wait(&id).await.unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    });
}

/// A pause is not a restart: after the resume the program asks again and so does ARK.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_asks_again() {
    let s = setup();
    std::env::set_var("FAKE_HANG", "1");
    let asked = Arc::new(AtomicUsize::new(0));
    let (_ark, o) = open(&s, asked.clone());
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    let id = o.submit("w", TaskSpec::new("write the report")).unwrap();
    until_asked(&o, &id).await;
    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    o.suspend("w").unwrap();
    std::env::remove_var("FAKE_HANG");
    tokio::time::sleep(Duration::from_millis(300)).await;
    o.resume("w").unwrap();
    until_asked(&o, &id).await;
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "asked again after the pause"
    );
    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
}

/// A connector version ARK was not checked with is not used: nothing runs.
#[tokio::test(flavor = "multi_thread")]
async fn an_unchecked_connector_is_not_used() {
    let s = setup();
    let (ark, o) = open_with(
        &s,
        Arc::new(AtomicUsize::new(0)),
        catalog_checked(&["0.23."]),
    );
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    let id = o.submit("w", TaskSpec::new("write the report")).unwrap();
    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.state, TaskState::Failed);
    let e = done.error.unwrap();
    assert!(
        e.contains("not checked with this version") && e.contains("1.2.0"),
        "{e}"
    );
    assert!(!folder(&ark).join("report.md").exists());
}

/// A task cancelled while its question waits ends without a run: its folder state and kept
/// record are removed all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_task_leaves_nothing_behind() {
    let s = setup();
    let (_ark, o) = open(&s, Arc::new(AtomicUsize::new(0)));
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    let id = o.submit("w", TaskSpec::new("write the report")).unwrap();
    until_asked(&o, &id).await;
    assert!(s.store.join("work").join(&id).join("before.json").is_file());
    o.cancel(&id).unwrap();
    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.state, TaskState::Cancelled);
    for _ in 0..100 {
        if !s.store.join("work").join(&id).exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !s.store.join("work").join(&id).exists(),
        "folder copies removed"
    );
}

/// An agent on a program holds one conversation: a second task from a colleague waits for it.
#[tokio::test(flavor = "multi_thread")]
async fn one_conversation_agents_still_wait() {
    let s = setup();
    let delegate = |i: usize, objective: &str| ark_model::ToolCall {
        id: format!("c{i}"),
        name: "agents.delegate".into(),
        arguments: json!({ "to": "w", "objective": objective, "context": "context for w" }),
    };
    let turn = |content: &str, tool_calls| ark_model::Completion {
        content: content.into(),
        tool_calls,
        usage: ark_model::Usage::measured(100, 20),
    };
    let lead = ark_model::MockProvider::new(
        "l",
        vec![
            turn("", vec![delegate(0, "one"), delegate(1, "two")]),
            turn("done", vec![]),
        ],
    );
    let ark = Ark::builder()
        .store_root(&s.store)
        .provider(Arc::new(lead))
        .planner(false)
        .critic(false)
        .workers_with(catalog())
        .build()
        .unwrap();
    let project = ark.find_or_create_project("p", "").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .approvals(Arc::new(ApprovalGate::new(Arc::new(Nobody(Arc::new(
            AtomicUsize::new(0),
        ))))))
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("w").model("agent:fake"))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("lead").model("l").delegates_to(["w"]))
        .await
        .unwrap();
    let id = o.submit("lead", TaskSpec::new("go")).unwrap();
    let mut children = vec![];
    for _ in 0..200 {
        children = o.task(&id).map(|t| t.children).unwrap_or_default();
        if children.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(children.len(), 2, "{:?}", o.task(&id));
    let a = o.task(&children[0]).unwrap();
    let b = o.task(&children[1]).unwrap();
    assert_eq!(a.thread, b.thread);
}

/// A program's task waiting for the project folder holds no running place (more of them than
/// places), so an agent that needs no folder starts; the waiting one still gets the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_waiting_for_the_folder_holds_no_place() {
    let s = setup();
    let plain = ark_model::MockProvider::new(
        "l",
        vec![ark_model::Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: ark_model::Usage::measured(10, 5),
        }],
    );
    let ark = Ark::builder()
        .store_root(&s.store)
        .provider(Arc::new(plain))
        .planner(false)
        .critic(false)
        .workers_with(catalog())
        .build()
        .unwrap();
    let project = ark.find_or_create_project("p", "").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .room(std::sync::Arc::new(|| 0))
        .approvals(Arc::new(ApprovalGate::new(Arc::new(Nobody(Arc::new(
            AtomicUsize::new(0),
        ))))))
        .build()
        .unwrap();
    for name in ["w1", "w2"] {
        o.spawn(AgentSpec::new(name).model("agent:fake"))
            .await
            .unwrap();
    }
    o.spawn(AgentSpec::new("plain").model("l")).await.unwrap();
    // The first holds the folder while its question waits; the second waits for the folder.
    let first = o.submit("w1", TaskSpec::new("write the report")).unwrap();
    until_asked(&o, &first).await;
    let second = o.submit("w2", TaskSpec::new("write the report")).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;

    let third = o.submit("plain", TaskSpec::new("say done")).unwrap();
    let done = tokio::time::timeout(Duration::from_secs(10), o.wait(&third))
        .await
        .expect("the ordinary agent starts at once")
        .unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);

    o.answer(&first, ApprovalDecision::AllowOnce).unwrap();
    assert_eq!(o.wait(&first).await.unwrap().state, TaskState::Done);
    // The report is there now, so the second is asked about it in its turn.
    until_asked(&o, &second).await;
    o.cancel(&second).unwrap();
    assert_eq!(o.wait(&second).await.unwrap().state, TaskState::Cancelled);
}
