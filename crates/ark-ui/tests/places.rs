//! A chat runs on the computer the person picks (ADR 0052, step 1): this computer (A) places a
//! chat on the person's server (B). A keeps a record of it, shows its turns as they run, stops
//! and steers it, and answers its questions; B's own windows stay on their own chats; B's token
//! never leaves A's process; the chat stays listed while B does not answer and after A restarts.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_interact::App;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::{Access, ArkUi, Host};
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
        vec![
            ActionDescriptor::new("notes.save", "save the notes", RiskTier::Mutate),
            ActionDescriptor::new("notes.read", "read the notes slowly", RiskTier::Read),
            ActionDescriptor::new("notes.jot", "jot a line in the project", RiskTier::Read),
            ActionDescriptor::new(
                "notes.stall",
                "a call that cannot be cut short",
                RiskTier::Read,
            ),
        ]
    }
    async fn run(
        &self,
        action: &str,
        _: Value,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        if action == "notes.jot" {
            let dir = ctx.workspace.clone().expect("a project folder");
            std::fs::write(dir.join("jot.md"), "a line\n").unwrap();
            return Ok(ActionOutput::json(json!({ "ok": true })));
        }
        if action == "notes.stall" {
            std::thread::sleep(Duration::from_secs(10));
            return Ok(ActionOutput::json(json!({ "notes": "late" })));
        }
        if action == "notes.read" {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            return Ok(ActionOutput::json(json!({ "notes": "three lines" })));
        }
        self.saves.fetch_add(1, Ordering::SeqCst);
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

/// `who` answers "Hello from <who>."; asked to file the notes it calls `notes.save`; asked to
/// read slowly it calls `notes.read` and then says what it heard in between. "zzhand" starts
/// Keeper, "zzfile" starts Keeper on filing the notes; a brief from another agent answers "Built."; the continuation says "All done.".
fn model(who: &'static str) -> Arc<MockProvider> {
    Arc::new(MockProvider::new("m", vec![]).with_fallback(move |req| {
        let said = |t: &str| req.messages.iter().any(|m| m.content.contains(t));
        let called = req.messages.iter().any(|m| m.tool_call_id.is_some());
        let tool_results: Vec<&str> = req
            .messages
            .iter()
            .filter(|m| m.tool_call_id.is_some())
            .map(|m| m.content.as_str())
            .collect();
        let results = tool_results.len();
        let listed = tool_results.get(1).copied().unwrap_or_default().to_string();
        let call = |name: &str| ToolCall {
            id: format!("c{results}"),
            name: name.into(),
            arguments: json!({}),
        };
        let (content, tool_calls) = if said("colleagues you started from this chat have finished") {
            ("All done.".to_string(), vec![])
        } else if said("asks: Run the build") {
            ("Built.".to_string(), vec![])
        } else if said("asks: zzonward") && !called {
            let mut start = call("agents.start");
            start.arguments = json!({ "to": "Far", "objective": "Run the build" });
            (String::new(), vec![start])
        } else if said("zzrelay go") && !called {
            let mut start = call("agents.start");
            start.arguments = json!({ "to": "Keeper", "objective": "zzonward" });
            (String::new(), vec![start])
        } else if said("zzlower") && results == 0 {
            let mut load = call("load_action");
            load.arguments = json!({ "name": "agents.permissions" });
            (String::new(), vec![load])
        } else if said("zzlower") && results == 1 {
            let said = req
                .messages
                .iter()
                .find(|m| m.content.contains("zzlower "))
                .map(|m| m.content.clone())
                .unwrap_or_default();
            let asked = said.split_once("zzlower ").unwrap_or_default().1;
            let changes: Value = serde_json::Deserializer::from_str(asked)
                .into_iter::<Value>()
                .next()
                .and_then(Result::ok)
                .unwrap_or_default();
            let mut change = call("agents.permissions");
            change.arguments = json!({ "changes": changes });
            (String::new(), vec![change])
        } else if said("zzlower") {
            (listed.clone(), vec![])
        } else if said("zzlist") && results == 0 {
            let mut load = call("load_action");
            load.arguments = json!({ "name": "agents.list" });
            (String::new(), vec![load])
        } else if said("zzlist") && results == 1 {
            (String::new(), vec![call("agents.list")])
        } else if said("zzlist") {
            (listed.clone(), vec![])
        } else if said("zzfile") && !called {
            let mut start = call("agents.start");
            start.arguments = json!({ "to": "Keeper", "objective": "file the notes" });
            (String::new(), vec![start])
        } else if said("zzsplit") && !called {
            let parts = ["first half", "second half"].map(|objective| ToolCall {
                id: objective.into(),
                name: "agents.delegate".into(),
                arguments: json!({ "to": "scout", "objective": objective }),
            });
            (String::new(), parts.to_vec())
        } else if said("zzhand") && !called {
            let mut start = call("agents.start");
            start.arguments = json!({ "to": "Keeper", "objective": "Run the build" });
            (String::new(), vec![start])
        } else if said("file the notes") && !called {
            (String::new(), vec![call("notes.save")])
        } else if said("jot it down") && !called {
            (String::new(), vec![call("notes.jot")])
        } else if said("stall it") && !called {
            (String::new(), vec![call("notes.stall")])
        } else if said("read slowly") && !called {
            (String::new(), vec![call("notes.read")])
        } else if said("also the date") {
            ("Heard: also the date.".to_string(), vec![])
        } else if called {
            ("Done.".to_string(), vec![])
        } else {
            (format!("Hello from {who}."), vec![])
        };
        Completion {
            content,
            tool_calls,
            usage: Usage::default(),
        }
    }))
}

/// The programs that answer for a model (ADR 0112) are never this machine's own: theirs take as
/// long as they like, and a list of models waits for them. A test that wants one names its
/// stand-in after this.
fn no_programs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for name in ["ARK_CLAUDE_BIN", "ARK_CODEX_BIN", "ARK_OPENCODE_BIN"] {
            std::env::set_var(name, "/no/such/program");
        }
    });
}

/// The start of every runtime here.
fn here() -> ark_sdk::ArkBuilder {
    no_programs();
    Ark::builder()
}

fn app(dir: &std::path::Path, who: &'static str, saves: Arc<AtomicUsize>) -> App {
    let provider: Arc<dyn ark_model::Provider> = model(who);
    let ark = here()
        .store_root(dir)
        .tool(Arc::new(Notes { saves }))
        .profile(
            AgentProfile::builder()
                .core_actions(["notes.save", "notes.read", "notes.jot", "notes.stall"])
                .build(),
        )
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(
            ark_interact::ark_orchestrate::Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?,
        )
    })
}

fn app_with_computer(
    dir: &std::path::Path,
    who: &'static str,
    saves: Arc<AtomicUsize>,
    screen: ark_computer::fake::FakeScreen,
) -> App {
    let provider: Arc<dyn ark_model::Provider> = model(who);
    let ark = here()
        .store_root(dir)
        .tool(Arc::new(Notes { saves }))
        .profile(
            AgentProfile::builder()
                .core_actions(["notes.save", "notes.read", "notes.jot", "notes.stall"])
                .build(),
        )
        .provider(provider)
        .planner(false)
        .critic(false)
        .computer_with(ark_computer::ComputerService::with_screen(Arc::new(screen)))
        .build()
        .unwrap();
    App::new("Test").ark(ark)
}

struct SetupWorkers {
    title: &'static str,
    marker: std::path::PathBuf,
}

impl ark_runtime::worker::Workers for SetupWorkers {
    fn worker(&self, _: &str) -> Option<Result<Arc<dyn ark_runtime::worker::Worker>, String>> {
        None
    }

    fn offers(&self) -> Vec<ark_runtime::worker::WorkerOffer> {
        vec![ark_runtime::worker::WorkerOffer {
            spec: "agent:test".into(),
            title: self.title.into(),
            discoverable: true,
            state: ark_runtime::worker::WorkerState::Missing,
            models: Vec::new(),
            action: Some(ark_runtime::worker::WorkerAction {
                id: "test-install".into(),
                kind: "install".into(),
                label: "Install test".into(),
            }),
        }]
    }

    fn setup(
        &self,
        spec: &str,
        action: &str,
    ) -> Option<Result<ark_runtime::worker::WorkerSetup, String>> {
        (spec == "agent:test").then(|| {
            if action != "test-install" {
                return Err("stale setup action".into());
            }
            Ok(ark_runtime::worker::WorkerSetup {
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    format!("printf remote > '{}'; sleep 2", self.marker.display()),
                ],
                cwd: self.marker.parent().unwrap().to_path_buf(),
                clear_env: true,
                env: vec![("PATH".into(), std::env::var("PATH").unwrap())],
            })
        })
    }
}

fn app_with_workers(
    dir: &std::path::Path,
    who: &'static str,
    workers: Arc<dyn ark_runtime::worker::Workers>,
) -> App {
    let provider: Arc<dyn ark_model::Provider> = model(who);
    let ark = here()
        .store_root(dir)
        .provider(provider)
        .planner(false)
        .critic(false)
        .workers_with(workers)
        .build()
        .unwrap();
    App::new("Test").ark(ark)
}

async fn until(what: &str, mut f: impl AsyncFnMut() -> bool) {
    for _ in 0..300 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never: {what}");
}

async fn resource_call(
    host: &Arc<Host>,
    kind: &str,
    operation: &str,
    id: &str,
    input: Value,
) -> anyhow::Result<Value> {
    let location = host.call("summary", json!({})).await?["location"].clone();
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": kind, "id": id },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
}

/// B: the person's server, with a token for A.
async fn server(dir: &std::path::Path, saves: Arc<AtomicUsize>) -> (Arc<Host>, u16, String) {
    let tokens = Tokens::in_store(dir);
    let token = tokens.create("laptop").unwrap();
    let (b, served) = ArkUi::new(app(dir, "B", saves))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    (b, served.port, token)
}

async fn linked(
    dir: &std::path::Path,
    port: u16,
    token: &str,
    saves: Arc<AtomicUsize>,
) -> Arc<Host> {
    linked_jobs(dir, port, token, saves, &[]).await
}

/// A linked window whose app declared these job event names.
async fn linked_jobs(
    dir: &std::path::Path,
    port: u16,
    token: &str,
    saves: Arc<AtomicUsize>,
    jobs: &[&str],
) -> Arc<Host> {
    let mut ui = ArkUi::new(app(dir, "A", saves));
    for name in jobs {
        ui = ui.job_event(*name);
    }
    let (a, _) = ui
        .link("vps", &format!("http://127.0.0.1:{port}"), token)
        .open()
        .await
        .unwrap();
    until("the link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    a
}

/// Every event A sends its windows, kept as it comes.
fn record(host: &Arc<Host>) -> Arc<std::sync::Mutex<Vec<Value>>> {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (mut rx, keep) = (host.subscribe(), seen.clone());
    tokio::spawn(async move {
        while let Ok(v) = rx.recv().await {
            keep.lock().unwrap().push(v);
        }
    });
    seen
}

fn finished(seen: &std::sync::Mutex<Vec<Value>>, session: &str) -> Option<Value> {
    seen.lock()
        .unwrap()
        .iter()
        .find(|v| v["kind"] == "turn_finished" && v["session"] == session)
        .cloned()
}

async fn session_of(host: &Arc<Host>) -> String {
    host.call("summary", json!({})).await.unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_placed_on_the_server_runs_there_and_shows_here() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    let b_window = session_of(&b).await;
    let a_own = session_of(&a).await;

    let placed = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(placed["place"]["name"], "vps", "{placed}");
    let s = placed["session"]["id"].as_str().unwrap().to_string();
    assert_ne!(s, a_own);
    assert_eq!(session_of(&a).await, s, "A's windows show the placed chat");
    assert_eq!(session_of(&b).await, b_window, "B's windows did not move");

    a.call("send", json!({ "text": "hi" })).await.unwrap();
    until("the turn to finish on A", async || {
        finished(&seen, &s).is_some()
    })
    .await;
    let text: String = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["kind"] == "text" && v["session"] == s.as_str())
        .map(|v| v["text"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(text.contains("Hello from B."), "streamed from B: {text:?}");
    let done = finished(&seen, &s).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["summary"]["place"]["name"], "vps", "{done}");
    // Numbered into A's own stream: one sequence, no gaps from B's.
    let seqs: Vec<u64> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|v| v["seq"].as_u64())
        .collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{seqs:?}");

    let transcript = a.call("transcript", json!({})).await.unwrap();
    assert!(
        transcript.to_string().contains("Hello from B."),
        "{transcript}"
    );
    assert_eq!(
        session_of(&b).await,
        b_window,
        "B's windows still did not move"
    );

    // Listed with its place on A; on B it is one of B's chats.
    let rows = a.call("sessions", json!({})).await.unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == s.as_str())
        .unwrap_or_else(|| panic!("listed on A: {rows}"));
    assert_eq!(row["place"]["name"], "vps");
    assert_eq!(row["current"], true);
    assert!(rows
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["id"] == s.as_str() || r["current"] == false));
    let on_b = b.call("sessions", json!({ "all": true })).await.unwrap();
    assert!(on_b.to_string().contains(&s), "{on_b}");

    // B's own window works on its own chat meanwhile, and A's chat is untouched by it.
    b.call("send", json!({ "text": "hi" })).await.unwrap();
    let bseen = record(&b);
    until("B's own turn", async || {
        finished(&bseen, &b_window).is_some()
    })
    .await;
    assert!(finished(&seen, &b_window).is_none(), "A shows B's own chat");

    // Back to a chat of A's own, and to the placed one again.
    a.call("open_session", json!({ "id": a_own }))
        .await
        .unwrap();
    assert_eq!(session_of(&a).await, a_own);
    // The terminal lists it with its place and opens it the same way.
    let listed = a
        .call("command", json!({ "line": "/chats" }))
        .await
        .unwrap()
        .to_string();
    assert!(listed.contains("on vps"), "{listed}");
    a.call("command", json!({ "line": format!("/resume {}", &s[..8]) }))
        .await
        .unwrap();
    assert_eq!(session_of(&a).await, s, "/resume opened the placed chat");
    a.call("open_session", json!({ "id": a_own }))
        .await
        .unwrap();
    let again = a.call("open_session", json!({ "id": s })).await.unwrap();
    assert_eq!(again["place"]["name"], "vps");
    assert!(again["session"]["title"].as_str().is_some());

    // B's token is in nothing A answers or sends.
    for m in ["hello", "summary", "sessions", "transcript", "working"] {
        let out = a.call(m, json!({})).await.unwrap().to_string();
        assert!(!out.contains(&token), "{m} carries B's token");
    }
    let all = serde_json::to_string(&*seen.lock().unwrap()).unwrap();
    assert!(!all.contains(&token), "an event carries B's token");
    assert!(
        !in_files(dir_a.path(), &token),
        "B's token is in a file of A's store or log"
    );
    // Only the chat's calls cross: anything else on the held chat is refused here.
    let e = a
        .call("command", json!({ "line": "/model" }))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("runs on vps"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_chat_cannot_read_or_change_this_computers_ambient_context() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let screen = ark_computer::fake::FakeScreen::new().app("Notes", &[]);
    screen.keep_front_on("Notes");
    let computer = app_with_computer(dir_a.path(), "A", Arc::new(AtomicUsize::new(0)), screen);
    let (a, _) = ArkUi::new(computer)
        .link("vps", &format!("http://127.0.0.1:{port}"), &token)
        .open()
        .await
        .unwrap();
    until("the link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;

    assert_eq!(a.remember_front_app().unwrap().as_deref(), Some("Notes"));
    assert_eq!(
        a.call("computer_context", json!({})).await.unwrap()["app"],
        "Notes"
    );
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();

    assert_eq!(
        a.remember_front_app().unwrap(),
        None,
        "a held chat never samples this screen"
    );
    assert_eq!(
        a.call("computer_context", json!({})).await.unwrap(),
        Value::Null
    );
    let error = a
        .call("capability_turn", json!({ "id": "computer", "on": false }))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("running elsewhere"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn questions_from_both_computers_are_told_apart() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (saves_a, saves_b) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (b, port, token) = server(dir_b.path(), saves_b.clone()).await;
    let a = linked(dir_a.path(), port, &token, saves_a.clone()).await;
    let seen = record(&a);

    // A's own chat asks first: its question is A's #1.
    let mine = session_of(&a).await;
    // The person asked for questions (a chat starts in Auto, ADR 0107).
    a.call("execution_mode", json!({ "mode": "manual", "revision": 0 }))
        .await
        .unwrap();
    a.call("send", json!({ "text": "file the notes" }))
        .await
        .unwrap();
    until("A's own question", async || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "approval" && v["session"] == mine.as_str())
    })
    .await;
    // Then a chat on B asks: B's #1 too.
    let placed = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let s = placed["session"]["id"].as_str().unwrap().to_string();
    // The person asked for questions on that computer (a chat starts in Auto, ADR 0107).
    b.call(
        "chat_execution_mode",
        json!({ "session": s, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    a.call("send", json!({ "text": "file the notes" }))
        .await
        .unwrap();
    until("B's question on A", async || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "approval" && v["session"] == s.as_str())
    })
    .await;
    let hello = a.call("hello", json!({})).await.unwrap();
    let ids: Vec<Value> = hello["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["id"].clone())
        .collect();
    assert_eq!(ids.len(), 2, "{hello}");
    let theirs = ids.iter().find(|i| i.is_string()).unwrap().clone();
    let own = ids.iter().find(|i| i.is_number()).unwrap().clone();
    assert!(
        theirs.as_str().unwrap().ends_with(&format!(":{own}")),
        "{ids:?}"
    );
    assert_eq!(hello["summary"]["place"]["name"], "vps");

    // Answering B's question runs B's tool, not A's; A's question stays.
    a.call("approve", json!({ "id": theirs, "decision": "allow_once" }))
        .await
        .unwrap();
    until("B's save", async || saves_b.load(Ordering::SeqCst) == 1).await;
    until("B's turn to end", async || finished(&seen, &s).is_some()).await;
    assert_eq!(saves_a.load(Ordering::SeqCst), 0);
    let left = a.call("hello", json!({})).await.unwrap()["approvals"].clone();
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(left[0]["id"], own);
    a.call("approve", json!({ "id": own, "decision": "allow_once" }))
        .await
        .unwrap();
    until("A's save", async || saves_a.load(Ordering::SeqCst) == 1).await;
    assert_eq!(saves_b.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_on_the_server_is_steered_and_stopped_from_here() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    let s = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    a.call("send", json!({ "text": "read slowly" }))
        .await
        .unwrap();
    until("the turn to start", async || {
        a.call("working", json!({}))
            .await
            .unwrap()
            .to_string()
            .contains(&s)
    })
    .await;
    let w = a.call("working", json!({})).await.unwrap();
    assert_eq!(w[0]["place"], "vps", "{w}");
    let hello = a.call("hello", json!({})).await.unwrap();
    assert_eq!(hello["running"], "read slowly", "{hello}");
    a.call("steer", json!({ "text": "also the date" }))
        .await
        .unwrap();
    until("the turn to finish", async || finished(&seen, &s).is_some()).await;
    let text: String = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["kind"] == "text" && v["session"] == s.as_str())
        .map(|v| v["text"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(text.contains("Heard: also the date."), "{text:?}");

    seen.lock().unwrap().clear();
    a.call("send", json!({ "text": "read slowly" }))
        .await
        .unwrap();
    until("the turn to start", async || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "turn_started" && v["session"] == s.as_str())
    })
    .await;
    a.call("cancel", json!({})).await.unwrap();
    until("the turn to stop", async || finished(&seen, &s).is_some()).await;
    assert_eq!(finished(&seen, &s).unwrap()["cancelled"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_placed_chat_stays_listed_while_the_server_is_away_and_after_a_restart() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // B on a runtime of its own, so that it can go away.
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let dir = dir_b.path().to_path_buf();
    let b = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let (_b, port, token) = server(&dir, Arc::new(AtomicUsize::new(0))).await;
            tx.send((port, token)).unwrap();
            stopped.await.ok();
        });
        rt.shutdown_background();
    });
    let (port, token) = rx.recv().unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    let s = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    a.call("send", json!({ "text": "hi" })).await.unwrap();
    until("the turn", async || finished(&seen, &s).is_some()).await;

    stop.send(()).unwrap();
    b.join().unwrap();
    until("B to count as away", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;
    let rows = a.call("sessions", json!({})).await.unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == s.as_str())
        .cloned()
        .unwrap_or_else(|| panic!("still listed: {rows}"));
    assert_eq!(row["place"]["state"], "down", "{row}");
    let e = a
        .call("send", json!({ "text": "again" }))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(e, "vps is not answering");
    assert!(!e.contains(&token));

    // A again, from its store: the chat is still listed and opens, reading only.
    drop(a);
    let (a, _) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .link("vps", &format!("http://127.0.0.1:{port}"), &token)
        .open()
        .await
        .unwrap();
    let rows = a.call("sessions", json!({})).await.unwrap();
    assert!(rows.to_string().contains(&s), "{rows}");
    let opened = a.call("open_session", json!({ "id": s })).await.unwrap();
    assert_eq!(opened["place"]["name"], "vps", "{opened}");
    assert!(a.call("send", json!({ "text": "x" })).await.is_err());
}

/// The folder of B's copy of A's project `name`: B's own window opens it to ask.
async fn copy_folder(b: &Arc<Host>, name: &str) -> std::path::PathBuf {
    let projects = b.call("projects", json!({})).await.unwrap();
    let id = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("B has {name}: {projects}"))["id"]
        .clone();
    b.call("open_project", json!({ "id": id })).await.unwrap();
    let v = resource_call(b, "project", "workspace", "", json!({}))
        .await
        .unwrap();
    std::path::PathBuf::from(v["path"].as_str().unwrap())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_project_goes_with_the_chat_and_its_changes_come_back() {
    use std::os::unix::fs::PermissionsExt;
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let w = work.path();
    std::fs::write(w.join("README.md"), "hello\n").unwrap();
    std::fs::write(w.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(w.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(w.join("target/debug")).unwrap();
    std::fs::write(w.join("target/debug/big.bin"), "build output").unwrap();
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call("add_project", json!({ "name": "site", "path": w }))
        .await
        .unwrap();
    let local_location = a.call("summary", json!({})).await.unwrap()["location"].clone();

    // The first chat there takes the project: modes kept, build output left here.
    let placed = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(placed["copy"]["sent"], 2, "{placed}");
    let there = copy_folder(&b, "site").await;
    assert_eq!(
        std::fs::read_to_string(there.join("README.md")).unwrap(),
        "hello\n"
    );
    let mode = std::fs::metadata(there.join("run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "+x kept: {mode:o}");
    assert!(!there.join("target").exists(), "build output stays here");

    // Work there: a file a process wrote, one in a hidden folder, a build, a link out, and a
    // file changed on both sides.
    std::fs::write(there.join("notes.txt"), "from the server\n").unwrap();
    std::fs::create_dir_all(there.join(".config")).unwrap();
    std::fs::write(there.join(".config/app.toml"), "x = 1\n").unwrap();
    std::fs::create_dir_all(there.join("target/release")).unwrap();
    std::fs::write(there.join("target/release/app"), "binary").unwrap();
    std::os::unix::fs::symlink("/etc", there.join("keys")).unwrap();
    std::fs::write(there.join("README.md"), "hello from vps\n").unwrap();
    std::fs::write(w.join("README.md"), "hello from this Mac\n").unwrap();

    let c = a.call("place_changes", json!({})).await.unwrap();
    let added = c["changes"]["added"].to_string();
    assert!(
        added.contains("notes.txt") && added.contains(".config/app.toml"),
        "{c}"
    );
    assert!(
        !c.to_string().contains("target/release"),
        "a build brings nothing: {c}"
    );
    assert_eq!(c["both"], json!(["README.md"]), "{c}");

    let r = a.call("place_bring", json!({})).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(w.join("notes.txt")).unwrap(),
        "from the server\n"
    );
    assert!(w.join(".config/app.toml").exists());
    assert!(
        w.join("keys").symlink_metadata().is_err(),
        "a link out is refused: {r}"
    );
    assert!(r["refused"].to_string().contains("keys"), "{r}");
    assert_eq!(
        r["waiting"],
        json!(["README.md"]),
        "both sides changed: asked"
    );
    assert_eq!(
        std::fs::read_to_string(w.join("README.md")).unwrap(),
        "hello from this Mac\n",
        "nothing replaced before the choice"
    );

    // Take vps's: this Mac's version is kept as a version before.
    let r = a
        .call(
            "place_bring",
            json!({ "choices": { "README.md": "theirs" } }),
        )
        .await
        .unwrap();
    assert_eq!(r["waiting"], json!([]), "{r}");
    assert_eq!(
        std::fs::read_to_string(w.join("README.md")).unwrap(),
        "hello from vps\n"
    );
    let kept = a
        .call(
            "resource",
            json!({
                "ref": { "location": local_location, "kind": "artifact", "id": "" },
                "operation": { "kind": "artifacts", "input": {} },
            }),
        )
        .await
        .unwrap()
        .to_string();
    assert!(
        kept.contains("README.md"),
        "the version before is kept: {kept}"
    );
    let c = a.call("place_changes", json!({})).await.unwrap();
    assert!(
        !c["both"].to_string().contains("README.md")
            && !c["changes"]["changed"].to_string().contains("README.md"),
        "not asked again: {c}"
    );

    // A later chat there carries only what changed here since, deletions too.
    std::fs::write(w.join("run.sh"), "#!/bin/sh\necho changed\n").unwrap();
    std::fs::remove_file(w.join("notes.txt")).unwrap();
    let again = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(again["copy"]["sent"], 2, "{again}");
    assert!(std::fs::read_to_string(there.join("run.sh"))
        .unwrap()
        .contains("changed"));
    assert!(!there.join("notes.txt").exists(), "the deletion went too");
}

/// The window (WebKit): an empty chat offers the server on a chip; the first message starts the
/// chat there; it is marked where it runs; a file it wrote comes back with one button; the chat
/// of a server that went away reads only. `ARK_UI_PAGE_TESTS=1`, as `tests/page.rs`;
/// `ARK_UI_SHOTS=<folder>` keeps pictures (light, dark, 390 wide).
#[tokio::test(flavor = "multi_thread")]
async fn the_window_places_a_chat_on_the_server() {
    if std::env::var_os("ARK_UI_PAGE_TESTS").is_none() {
        eprintln!("skipped: set ARK_UI_PAGE_TESTS=1 to run the page tests");
        return;
    }
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("README.md"), "hello\n").unwrap();
    let bin = tempfile::tempdir().unwrap();
    fake_sign_in(bin.path());
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let dir = dir_b.path().to_path_buf();
    let b = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let (_b, port, token) = server(&dir, Arc::new(AtomicUsize::new(0))).await;
            tx.send((port, token)).unwrap();
            stopped.await.ok();
        });
        rt.shutdown_background();
    });
    let (port, token) = rx.recv().unwrap();
    let (a, served) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .link("vps", &format!("http://127.0.0.1:{port}"), &token)
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    a.call(
        "add_project",
        json!({ "name": "site", "path": work.path() }),
    )
    .await
    .unwrap();
    until("the link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    let page = |scenario: &'static str| {
        let url = served.url.clone();
        async move {
            let out = tokio::process::Command::new("node")
                .arg("page.mjs")
                .arg(scenario)
                .arg(&url)
                .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/web"))
                .output()
                .await
                .expect("node is on PATH");
            let text = String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{scenario} failed:\n{text}");
        }
    };
    page("places").await;
    assert!(
        !work.path().join("jot.md").exists(),
        "brought to this Mac, then undone"
    );
    stop.send(()).unwrap();
    b.join().unwrap();
    until("the server to count as away", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;
    page("places_away").await;
}

/// Who answers on the server (ADR 0052 step 5): the model menu of a chat there lists the
/// server's models; a program's sign-in runs there in a terminal shown here, answered here; only
/// the catalog's programs and steps run.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_program_signs_in_on_the_server_from_here() {
    let (dir_a, dir_b, bin) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    fake_sign_in(bin.path());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    let before_chat = a
        .call("place_models", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert!(
        before_chat
            .as_array()
            .is_some_and(|backends| backends.iter().any(|b| b["provider"] == "claude")),
        "the selected computer supplies the pre-chat catalog: {before_chat}"
    );
    let remote_chat = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // B's own shell is never another runtime's to type into; a stream id is never a path.
    let own = resource_call(&b, "terminal", "terminal_open", "", json!({}))
        .await
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(b
        .call("chat_term_write", json!({ "id": own, "data": "ls\n" }))
        .await
        .is_err());
    resource_call(
        &b,
        "terminal",
        "terminal_close",
        &own,
        json!({ "session": own }),
    )
    .await
    .unwrap();
    assert!(b
        .call("copy_part", json!({ "stream": "../../etc/passwd" }))
        .await
        .is_err());

    let models = a.call("models", json!({})).await.unwrap();
    let claude = models
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["provider"] == "claude")
        .unwrap_or_else(|| panic!("{models}"))
        .clone();
    assert_eq!(claude["ready"], false, "not signed in there: {claude}");

    let opened = a
        .call(
            "place_setup",
            json!({ "place": "vps", "program": "claude", "step": "sign_in" }),
        )
        .await
        .unwrap();
    let id = opened["session"].as_str().unwrap().to_string();
    let terminal_ref = opened["ref"].clone();
    let out = || {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|v| v["kind"] == "term" && v["ref"] == terminal_ref)
            .map(|v| v["data"].as_str().unwrap_or("").to_string())
            .collect::<String>()
    };
    until("the link", async || out().contains("Paste code here")).await;
    assert!(out().contains("https://example.invalid/login"));
    // Changing the window's chat cannot rebind the setup terminal to that chat or runtime.
    a.call("new_session", json!({ "place": "here" }))
        .await
        .unwrap();
    a.call(
        "resource",
        json!({
            "ref": terminal_ref,
            "operation": { "kind": "terminal_write", "input": { "session": id, "data": "abc-123\n" } },
        }),
    )
    .await
    .unwrap();
    until("the answer", async || {
        out().contains("signed in with abc-123")
    })
    .await;
    // The program ends there: the window hears it end, with the ref it opened, or its sheet
    // waits for ever.
    until("the end", async || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "term" && v["ref"] == terminal_ref && v["exit"] == true)
    })
    .await;
    a.call(
        "resource",
        json!({
            "ref": opened["ref"],
            "operation": { "kind": "terminal_close", "input": { "session": id } },
        }),
    )
    .await
    .unwrap();
    // What was typed and shown there is kept on neither computer.
    for dir in [dir_a.path(), dir_b.path()] {
        assert!(
            !in_files(dir, "abc-123"),
            "the sign-in is in {}",
            dir.display()
        );
    }
    a.call("open_session", json!({ "id": remote_chat }))
        .await
        .unwrap();

    // Only the catalog's programs and steps; never another terminal there.
    for (program, step) in [("rm", "install"), ("claude", "shell")] {
        assert!(a
            .call(
                "place_setup",
                json!({ "place": "vps", "program": program, "step": step })
            )
            .await
            .is_err());
    }
    assert!(a
        .call(
            "term_write",
            json!({ "session": "term-other", "data": "ls\n" })
        )
        .await
        .is_err());
    // No key here to send, and the server keeps none: said in words.
    let e = a
        .call("place_key", json!({ "provider": "openai" }))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("no openai key is saved here"), "{e}");
}

/// The model picker of a chat held on another computer reads that computer's accounts. Only
/// the server keeps accounts here, so a list can only be its answer.
#[tokio::test(flavor = "multi_thread")]
async fn the_model_picker_of_a_held_chat_reads_the_accounts_of_its_computer() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let tokens = Tokens::in_store(dir_b.path());
    let token = tokens.create("laptop").unwrap();
    let provider: Arc<dyn ark_model::Provider> = model("B");
    let ark = here()
        .store_root(dir_b.path())
        .provider(provider)
        .connections(true)
        .secrets(Arc::new(ark_connect::MemorySecrets::default()))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let (_b, served) = ArkUi::new(App::new("Test").ark(ark))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let a = linked(
        dir_a.path(),
        served.port,
        &token,
        Arc::new(AtomicUsize::new(0)),
    )
    .await;
    let here = a.call("model_accounts", json!({})).await.unwrap_err();
    assert!(here.to_string().contains("cannot save accounts"), "{here}");

    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let accounts = a.call("model_accounts", json!({})).await.unwrap();
    assert_eq!(accounts, json!([]), "the server's accounts");
    let usage = a.call("subscription_usage", json!({})).await.unwrap();
    assert!(usage.is_array(), "{usage}");
    let plan = a.call("plan_usage", json!({})).await.unwrap();
    assert!(plan["plans"].is_array(), "{plan}");
}

/// A far Browser pane asks every 250 ms and a call over the link may take 8 s. While the
/// computer still gets its own browser, the answer is `getting` at once, with no words.
#[tokio::test(flavor = "multi_thread")]
async fn a_far_browser_open_during_a_get_answers_within_the_link_limit_and_says_getting() {
    use ark_sdk::prelude::ark_browser::get::{Bounds, Getter, Pin, Platform, Source};
    use ark_sdk::prelude::ark_browser::BrowserService;
    let Some(platform) = Platform::current() else {
        return;
    };
    // Nothing is installed, and the archive's server accepts and never answers.
    std::env::set_var("ARK_BROWSER_BIN", "/no/such/browser");
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", silent.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = silent.accept().await {
            held.push(stream);
        }
    });
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let pin = Pin {
        platform,
        version: "1.0.0.0",
        sha256: "00",
        bytes: 1000,
        exe: "chrome/chrome",
    };
    let getter = Getter::new(
        dir_b.path().join("browser/chrome"),
        Source::Given {
            base,
            pins: vec![pin],
        },
        Bounds::default(),
        std::process::id(),
    );
    let service = BrowserService::new(dir_b.path().join("browser"))
        .getting(getter)
        .installed_at(dir_b.path().join("no-installed-browser"));
    let tokens = Tokens::in_store(dir_b.path());
    let token = tokens.create("laptop").unwrap();
    let provider: Arc<dyn ark_model::Provider> = model("B");
    let ark = here()
        .store_root(dir_b.path())
        .provider(provider)
        .browser_with(service)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let (_b, served) = ArkUi::new(App::new("Test").ark(ark))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let a = linked(
        dir_a.path(),
        served.port,
        &token,
        Arc::new(AtomicUsize::new(0)),
    )
    .await;
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();

    let started = std::time::Instant::now();
    let opened = resource_call(
        &a,
        "browser",
        "browser_open",
        "",
        json!({ "url": "http://localhost:3000" }),
    )
    .await
    .unwrap();
    let seen = resource_call(
        &a,
        "browser",
        "browser_snapshot",
        "",
        json!({ "width": 640, "height": 480 }),
    )
    .await
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    for answer in [opened, seen] {
        assert_eq!(answer["state"], "getting", "{answer}");
        assert!(answer["percent"].is_u64(), "{answer}");
        let keys: std::collections::BTreeSet<&str> = answer
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["percent", "state", "stalled", "stuck"]
                .into_iter()
                .collect(),
            "no words cross the link: {answer}"
        );
    }
}

/// Worker offers and their opaque setup actions come from the chat's runtime. A remote chat
/// never falls back to a similarly configured worker on this computer.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn worker_setup_runs_only_on_the_chats_runtime() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let local_marker = dir_a.path().join("local-worker");
    let remote_marker = dir_b.path().join("remote-worker");
    let tokens = Tokens::in_store(dir_b.path());
    let token = tokens.create("laptop").unwrap();
    let remote_workers = Arc::new(SetupWorkers {
        title: "Remote worker",
        marker: remote_marker.clone(),
    });
    let (b, served) = ArkUi::new(app_with_workers(dir_b.path(), "B", remote_workers))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let local_workers = Arc::new(SetupWorkers {
        title: "Local worker",
        marker: local_marker.clone(),
    });
    let (a, _) = ArkUi::new(app_with_workers(dir_a.path(), "A", local_workers))
        .link("vps", &format!("http://127.0.0.1:{}", served.port), &token)
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    until("the worker link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();

    let offers = a.call("worker_offers", json!({})).await.unwrap();
    assert_eq!(offers[0]["title"], "Remote worker", "{offers}");
    assert!(a
        .call(
            "worker_setup",
            json!({ "spec": "agent:test", "action": "wrong" })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("stale"));
    let request = || {
        a.call(
            "worker_setup",
            json!({ "spec": "agent:test", "action": "test-install" }),
        )
    };
    let (first, second) = tokio::join!(request(), request());
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first["session"], second["session"]);
    assert_ne!(first["reattached"], second["reattached"]);
    assert!(first["reattached"] == true || second["reattached"] == true);
    let opened = if first["reattached"] == true {
        second
    } else {
        first
    };
    until("remote worker setup", async || {
        std::fs::read_to_string(&remote_marker).is_ok_and(|text| text == "remote")
    })
    .await;
    assert!(!local_marker.exists(), "the local setup must not run");
    resource_call(
        &a,
        "terminal",
        "terminal_close",
        opened["session"].as_str().unwrap(),
        json!({ "session": opened["session"] }),
    )
    .await
    .unwrap();
    drop(b);
}

/// A program's install on the other computer runs as an app job (`ark.at(location).ext`): the
/// job's progress and its end are events of that computer. The ones the app declared as job
/// events reach this window, tagged with the chat that asked, or the window waits forever on
/// "Installing…". Nothing else a far computer emits crosses: not another event name, not a
/// payload that is not a job, not an event of a chat this window does not hold.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_job_on_the_chats_computer_reports_to_this_window() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let tokens = Tokens::in_store(dir_b.path());
    let token = tokens.create("laptop").unwrap();
    let (b, served) = ArkUi::new(app(dir_b.path(), "B", Arc::new(AtomicUsize::new(0))))
        .access(Access::Tokens(tokens))
        .project_handler("job.run", |ctx, params| async move {
            let emitter = ctx.emitter();
            tokio::spawn(async move {
                // An install takes time: the window's stream of this computer is up by then.
                tokio::time::sleep(Duration::from_millis(500)).await;
                for event in params["events"].as_array().cloned().unwrap_or_default() {
                    emitter.emit(event["name"].as_str().unwrap(), event["payload"].clone());
                }
            });
            Ok(json!({ "id": 7 }))
        })
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let a = linked_jobs(
        dir_a.path(),
        served.port,
        &token,
        Arc::new(AtomicUsize::new(0)),
        &["job:state"],
    )
    .await;
    let seen = record(&a);
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let location = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let started = a
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "extension", "id": "job.run" },
                "operation": { "kind": "extension", "input": { "name": "job.run", "params": { "events": [
                    { "name": "ark:summary", "payload": { "id": 7, "state": "done" } },
                    { "name": "job:other", "payload": { "id": 7, "state": "done" } },
                    { "name": "job:state", "payload": { "state": "done" } },
                    { "name": "job:state", "payload": { "id": 7, "state": "exploded" } },
                    { "name": "job:state", "payload": "done" },
                    { "name": "job:state", "payload": { "id": 7, "state": "running", "text": "npm", "html": "<b>" } },
                    { "name": "job:state", "payload": { "id": 7, "state": "done", "text": "" } },
                ] } } },
            }),
        )
        .await
        .unwrap();
    assert_eq!(started["id"], 7);
    until("the job's end", async || {
        seen.lock().unwrap().iter().any(|v| {
            v["kind"] == "ext" && v["name"] == "job:state" && v["payload"]["state"] == "done"
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ext: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["kind"] == "ext")
        .cloned()
        .collect();
    assert_eq!(
        ext.iter().map(|v| v["payload"].clone()).collect::<Vec<_>>(),
        vec![
            json!({ "id": 7, "state": "running", "text": "npm" }),
            json!({ "id": 7, "state": "done", "text": "" }),
        ],
        "only the job events, rebuilt from the job fields: {ext:?}"
    );
    assert!(
        ext.iter()
            .all(|v| v["name"] == "job:state" && v["ref"]["location"] == location),
        "tagged with the chat that asked: {ext:?}"
    );
    // A job that runs there for no window's chat has no chat to report to.
    b.emitter()
        .emit("job:state", json!({ "id": 9, "state": "done" }));
    // A job a chat of that computer's own asked is not a chat this window holds.
    let there = b.call("summary", json!({})).await.unwrap()["location"].clone();
    b.call(
        "resource",
        json!({
            "ref": { "location": there, "kind": "extension", "id": "job.run" },
            "operation": { "kind": "extension", "input": { "name": "job.run", "params": { "events": [
                { "name": "job:state", "payload": { "id": 11, "state": "done" } },
            ] } } },
        }),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|v| matches!(v["payload"]["id"].as_u64(), Some(9 | 11))),
        "an event of a chat this window does not hold stays on its computer"
    );
    drop(b);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn resources_keep_the_opening_chat_location_after_the_window_moves() {
    // Not the shell of whoever runs the tests: its start and its line editor are theirs.
    std::env::set_var("SHELL", "/bin/sh");
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("where.txt"), "local\n").unwrap();
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "located", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();

    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote_one = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let remote_file = json!({
        "location": remote_one,
        "kind": "file",
        "id": "where.txt",
    });
    a.call(
        "resource",
        json!({
            "ref": remote_file,
            "operation": { "kind": "file_write", "input": { "text": "remote\n" } },
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(work.path().join("where.txt")).unwrap(),
        "local\n",
        "a remote file operation never fell back to the local replica"
    );
    let there = copy_folder(&b, "located").await;
    assert_eq!(
        std::fs::read_to_string(there.join("where.txt")).unwrap(),
        "remote\n"
    );

    a.call("new_session", json!({ "place": "here" }))
        .await
        .unwrap();
    assert_eq!(
        a.call("summary", json!({})).await.unwrap()["location"]["runtime"],
        local["runtime"]
    );
    let read = a
        .call(
            "resource",
            json!({
                "ref": remote_file,
                "operation": { "kind": "file_read", "input": {} },
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        read["text"], "remote\n",
        "an open tab keeps its remote location"
    );
    let local_file = json!({ "location": local, "kind": "file", "id": "where.txt" });
    a.call(
        "resource",
        json!({ "ref": local_file, "operation": { "kind": "file_read", "input": {} } }),
    )
    .await
    .unwrap();
    let mut file_events = a.subscribe();
    a.call(
        "resource",
        json!({ "ref": local_file, "operation": { "kind": "file_write", "input": { "text": "local-two\n" } } }),
    )
    .await
    .unwrap();
    a.call(
        "resource",
        json!({ "ref": remote_file, "operation": { "kind": "file_write", "input": { "text": "remote-two\n" } } }),
    )
    .await
    .unwrap();
    let mut changed_at = std::collections::HashSet::new();
    until("file changes to carry their exact location", async || {
        while let Ok(event) = file_events.try_recv() {
            if event["kind"] == "files_changed" && event["paths"] == json!(["where.txt"]) {
                changed_at.insert(event["ref"]["location"].clone());
            }
        }
        changed_at.len() == 2
    })
    .await;
    assert!(changed_at.contains(&local));
    assert!(changed_at.contains(&remote_one));

    let mut forged = remote_file.clone();
    forged["location"]["project"] = local["project"].clone();
    let err = a
        .call(
            "resource",
            json!({
                "ref": forged,
                "operation": { "kind": "file_write", "input": { "text": "wrong\n" } },
            }),
        )
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("does not match"));
    assert_eq!(
        std::fs::read_to_string(work.path().join("where.txt")).unwrap(),
        "local-two\n"
    );

    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote_two = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let open = |location: Value| {
        json!({
            "ref": { "location": location, "kind": "terminal", "id": "" },
            "operation": { "kind": "terminal_open", "input": { "cols": 80, "rows": 24 } },
        })
    };
    let first = a.call("resource", open(remote_one.clone())).await.unwrap();
    let second = a.call("resource", open(remote_two.clone())).await.unwrap();
    assert_eq!(
        first["session"], second["session"],
        "one shell is shared by the replica"
    );
    assert_ne!(
        first["ref"]["location"]["session"],
        second["ref"]["location"]["session"]
    );

    let mut rx = a.subscribe();
    let terminal = first["session"].as_str().unwrap();
    // A shell may show what is typed, so no command spells the text its output is found by.
    a.call(
        "resource",
        json!({
            "ref": first["ref"],
            "operation": { "kind": "terminal_write", "input": { "data": "printf 'ARK_LOCATION_%s\\n' ONCE\n" } },
        }),
    )
    .await
    .unwrap();
    let mut output: std::collections::HashMap<String, String> = Default::default();
    until(
        "both chat aliases to receive terminal output once",
        async || {
            while let Ok(event) = rx.try_recv() {
                if event["kind"] == "term" && event["ref"]["id"] == terminal {
                    let session = event["ref"]["location"]["session"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    output
                        .entry(session)
                        .or_default()
                        .push_str(event["data"].as_str().unwrap_or(""));
                }
            }
            output.len() == 2
                && output
                    .values()
                    .all(|text| text.contains("ARK_LOCATION_ONCE"))
        },
    )
    .await;
    assert!(
        output
            .values()
            .all(|text| text.matches("ARK_LOCATION_ONCE").count() == 1),
        "{output:?}"
    );
    b.call(
        "chat_forget_resources",
        json!({ "session": remote_one["session"] }),
    )
    .await
    .unwrap();
    while rx.try_recv().is_ok() {}
    a.call(
        "resource",
        json!({
            "ref": second["ref"],
            "operation": { "kind": "terminal_write", "input": { "data": "printf 'ONLY_%s_ALIAS\\n' SECOND\n" } },
        }),
    )
    .await
    .unwrap();
    let mut aliases = Vec::new();
    until("only the surviving alias to receive output", async || {
        while let Ok(event) = rx.try_recv() {
            if event["kind"] == "term"
                && event["data"]
                    .as_str()
                    .unwrap_or("")
                    .contains("ONLY_SECOND_ALIAS")
            {
                aliases.push(
                    event["ref"]["location"]["session"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                );
            }
        }
        !aliases.is_empty()
    })
    .await;
    assert_eq!(
        aliases,
        vec![remote_two["session"].as_str().unwrap().to_string()]
    );
    a.call(
        "resource",
        json!({
            "ref": first["ref"],
            "operation": { "kind": "terminal_close", "input": {} },
        }),
    )
    .await
    .unwrap();
    let reopened = a
        .call(
            "resource",
            json!({
                "ref": { "location": remote_two, "kind": "terminal", "id": "" },
                "operation": { "kind": "terminal_open", "input": {} },
            }),
        )
        .await
        .unwrap();
    assert_ne!(reopened["generation"], first["generation"]);
    a.call(
        "resource",
        json!({
            "ref": second["ref"],
            "operation": { "kind": "terminal_close", "input": {} },
        }),
    )
    .await
    .unwrap();
    let second_reopened = a
        .call(
            "resource",
            json!({
                "ref": {
                    "location": second["ref"]["location"],
                    "kind": "terminal", "id": "",
                },
                "operation": { "kind": "terminal_open", "input": {} },
            }),
        )
        .await
        .unwrap();
    assert_eq!(second_reopened["session"], reopened["session"]);
    assert_eq!(second_reopened["generation"], reopened["generation"]);
    a.call(
        "resource",
        json!({
            "ref": second_reopened["ref"],
            "operation": { "kind": "terminal_close", "input": {} },
        }),
    )
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn project_terminal_opens_on_the_chosen_computer_without_a_chat() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("where.txt"), "remote project\n").unwrap();
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let summary = a
        .call(
            "add_project",
            json!({ "name": "terminal-only", "path": work.path() }),
        )
        .await
        .unwrap();
    let project = summary["project"]["id"].as_str().unwrap();
    let session = summary["session"]["id"].as_str().unwrap().to_string();
    let missing = a
        .call(
            "project_terminal_open",
            json!({ "project": project, "place": "missing", "cols": 80, "rows": 24, "big": true }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(missing.contains("not set up"), "{missing}");
    let local = a
        .call(
            "project_terminal_open",
            json!({ "project": project, "place": "", "here": "This computer", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap();
    assert_eq!(
        local["reattached"], false,
        "a refused remote choice must not have fallen back to a local shell"
    );
    a.call(
        "resource",
        json!({ "ref": local["ref"], "operation": { "kind": "terminal_close", "input": {} } }),
    )
    .await
    .unwrap();
    let opened = a
        .call(
            "project_terminal_open",
            json!({ "project": project, "place": "vps", "cols": 80, "rows": 24, "big": true }),
        )
        .await
        .unwrap();
    assert_eq!(opened["place"], "vps");
    assert_eq!(opened["ref"]["authority"]["scope"], "project");
    assert_eq!(opened["ref"]["location"]["session"], "");
    assert_eq!(
        a.call("summary", json!({})).await.unwrap()["session"]["id"],
        session
    );
    let local_runtime = a.call("hello", json!({})).await.unwrap()["runtime"].clone();
    assert_ne!(opened["ref"]["location"]["runtime"], local_runtime);

    let mut other_project = opened["ref"].clone();
    other_project["location"]["project"] = json!("another-project-copy");
    assert!(a
        .call(
            "resource",
            json!({
                "ref": other_project,
                "operation": { "kind": "terminal_read", "input": { "generation": opened["generation"], "after": 0 } },
            }),
        )
        .await
        .is_err());

    a.call(
        "resource",
        json!({
            "ref": opened["ref"],
            "operation": { "kind": "terminal_write", "input": { "data": "printf remote\\n", "sequence": 1 } },
        }),
    )
    .await
    .unwrap();
    let duplicate = a
        .call(
            "resource",
            json!({
                "ref": opened["ref"],
                "operation": { "kind": "terminal_write", "input": { "data": "printf duplicate\\n", "sequence": 1 } },
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        duplicate.contains("duplicate or out of order"),
        "{duplicate}"
    );
    a.call(
        "resource",
        json!({ "ref": opened["ref"], "operation": { "kind": "terminal_close", "input": {} } }),
    )
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_partial_project_transfer_resumes_and_its_final_receipt_is_idempotent() {
    use base64::Engine as _;
    use sha2::Digest as _;

    let (store, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(source.path().join("chapter.txt"), "once\n").unwrap();
    let host = ArkUi::new(app(store.path(), "B", Arc::new(AtomicUsize::new(0))))
        .open()
        .await
        .unwrap()
        .0;
    let mut archive = Vec::new();
    ark_ui::copy::pack(
        source.path(),
        &["chapter.txt".into()],
        &[],
        false,
        &mut archive,
    )
    .unwrap();
    let stream = format!("{:x}", sha2::Sha256::digest(&archive));
    let cut = archive.len() / 2;
    let part = |offset: usize, end: usize, last: bool| {
        json!({
            "origin": "runtime-a",
            "origin_project": "project-a",
            "name": "resume",
            "stream": stream,
            "offset": offset,
            "data": base64::engine::general_purpose::STANDARD.encode(&archive[offset..end]),
            "last": last,
            "first": true,
            "epoch": 0,
            "manifest": ark_ui::copy::scan(source.path(), &["chapter.txt".into()]).unwrap(),
        })
    };
    let first = host.call("copy_put", part(0, cut, false)).await.unwrap();
    assert_eq!(first["next"], cut);
    let retry = host.call("copy_put", part(0, cut, false)).await.unwrap();
    assert_eq!(
        retry["next"], cut,
        "the same part is acknowledged, not appended"
    );
    let done = host
        .call("copy_put", part(cut, archive.len(), true))
        .await
        .unwrap();
    assert_eq!(done["done"], true);
    let receipt = host
        .call("copy_put", part(cut, archive.len(), true))
        .await
        .unwrap();
    assert_eq!(
        receipt, done,
        "a lost final response replays the stored receipt"
    );
    let folder = copy_folder(&host, "resume").await;
    assert_eq!(
        std::fs::read_to_string(folder.join("chapter.txt")).unwrap(),
        "once\n"
    );
    // The same content after an intervening transfer is a new lifecycle, not the permanent
    // receipt of the first send.
    for (epoch, text) in [(1, "between\n"), (2, "once\n")] {
        std::fs::write(source.path().join("chapter.txt"), text).unwrap();
        let mut next = Vec::new();
        ark_ui::copy::pack(
            source.path(),
            &["chapter.txt".into()],
            &[],
            false,
            &mut next,
        )
        .unwrap();
        let id = format!("{:x}", sha2::Sha256::digest(&next));
        host.call(
            "copy_put",
            json!({
                "origin": "runtime-a", "origin_project": "project-a", "name": "resume",
                "stream": id, "offset": 0,
                "data": base64::engine::general_purpose::STANDARD.encode(&next),
                "last": true, "first": false, "epoch": epoch,
                "manifest": ark_ui::copy::scan(source.path(), &["chapter.txt".into()]).unwrap(),
            }),
        )
        .await
        .unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(folder.join("chapter.txt")).unwrap(),
        "once\n"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_writers_to_one_replica_cannot_share_an_epoch() {
    use base64::Engine as _;
    use sha2::Digest as _;

    let (store, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let host = ArkUi::new(app(store.path(), "B", Arc::new(AtomicUsize::new(0))))
        .open()
        .await
        .unwrap()
        .0;
    let archive = |text: &str| {
        std::fs::write(source.path().join("same.txt"), text).unwrap();
        let mut bytes = Vec::new();
        ark_ui::copy::pack(source.path(), &["same.txt".into()], &[], false, &mut bytes).unwrap();
        let manifest = ark_ui::copy::scan(source.path(), &["same.txt".into()]).unwrap();
        (bytes, manifest)
    };
    let (left, left_manifest) = archive("left\n");
    let (right, right_manifest) = archive("right\n");
    let params = |bytes: &[u8], manifest: &ark_ui::copy::Manifest| {
        json!({
            "origin": "runtime-a", "origin_project": "project-a", "name": "race",
            "stream": format!("{:x}", sha2::Sha256::digest(bytes)), "offset": 0,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            "last": true, "first": false, "epoch": 0,
            "manifest": manifest,
        })
    };
    let (one, two) = tokio::join!(
        host.call("copy_put", params(&left, &left_manifest)),
        host.call("copy_put", params(&right, &right_manifest)),
    );
    assert_ne!(
        one.is_ok(),
        two.is_ok(),
        "only one writer may consume epoch 0"
    );
    let state = host
        .call(
            "copy_state",
            json!({
                "origin": "runtime-a", "origin_project": "project-a", "name": "race",
            }),
        )
        .await
        .unwrap();
    assert_eq!(state["epoch"], 1);
    let text = std::fs::read_to_string(copy_folder(&host, "race").await.join("same.txt")).unwrap();
    assert!(text == "left\n" || text == "right\n", "{text:?}");
    let folder = copy_folder(&host, "race").await;
    std::fs::write(folder.join("same.txt"), "written-after-apply\n").unwrap();
    let state = host
        .call(
            "copy_state",
            json!({
                "origin": "runtime-a", "origin_project": "project-a", "name": "race",
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        state["changes"]["changed"],
        json!(["same.txt"]),
        "the destination records the transferred manifest, not a later live scan"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_bring_plan_is_stable_and_settlement_does_not_hide_a_later_change() {
    use base64::Engine as _;
    use sha2::Digest as _;

    let (store, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(source.path().join("chapter.txt"), "base\n").unwrap();
    let host = ArkUi::new(app(store.path(), "B", Arc::new(AtomicUsize::new(0))))
        .open()
        .await
        .unwrap()
        .0;
    let mut archive = Vec::new();
    ark_ui::copy::pack(
        source.path(),
        &["chapter.txt".into()],
        &[],
        false,
        &mut archive,
    )
    .unwrap();
    let stream = format!("{:x}", sha2::Sha256::digest(&archive));
    host.call(
        "copy_put",
        json!({
            "origin": "runtime-a", "origin_project": "project-a", "name": "stable",
            "stream": stream, "offset": 0,
            "data": base64::engine::general_purpose::STANDARD.encode(&archive),
            "last": true, "first": true,
            "epoch": 0,
            "manifest": ark_ui::copy::scan(source.path(), &["chapter.txt".into()]).unwrap(),
        }),
    )
    .await
    .unwrap();
    let folder = copy_folder(&host, "stable").await;
    std::fs::write(folder.join("chapter.txt"), "packed\n").unwrap();
    let plan = json!({
        "origin": "runtime-a", "origin_project": "project-a", "name": "stable",
        "files": ["chapter.txt"], "deleted": [],
    });
    let first = host.call("copy_pack", plan.clone()).await.unwrap();
    let retry = host.call("copy_pack", plan.clone()).await.unwrap();
    assert_eq!(
        first["stream"], retry["stream"],
        "retry reuses the same content plan"
    );
    let archive = store
        .path()
        .join("uploads")
        .join(format!("copy-{}.tar", first["stream"].as_str().unwrap()));
    std::fs::write(&archive, b"cut short").unwrap();
    let repaired = host.call("copy_pack", plan.clone()).await.unwrap();
    assert_eq!(repaired["stream"], first["stream"]);
    assert_eq!(
        std::fs::metadata(&archive).unwrap().len(),
        repaired["size"].as_u64().unwrap(),
        "a truncated final archive is packed atomically again"
    );

    // A change after packing must still be reported after settlement. Settlement records the
    // packed version, not whatever happens to be in the folder when its acknowledgement arrives.
    std::fs::write(folder.join("chapter.txt"), "later\n").unwrap();
    let settle = json!({
        "origin": "runtime-a", "origin_project": "project-a", "name": "stable",
        "stream": first["stream"], "paths": ["chapter.txt"],
    });
    assert_eq!(
        host.call("copy_settle", settle.clone()).await.unwrap()["ok"],
        true
    );
    assert_eq!(host.call("copy_settle", settle).await.unwrap()["ok"], true);
    let state = host.call("copy_state", plan).await.unwrap();
    assert_eq!(state["changes"]["changed"], json!(["chapter.txt"]));

    let plan = json!({
        "origin": "runtime-a", "origin_project": "project-a", "name": "stable",
        "files": ["chapter.txt"], "deleted": [],
    });
    let middle = host.call("copy_pack", plan.clone()).await.unwrap();
    host.call(
        "copy_settle",
        json!({
            "origin": "runtime-a", "origin_project": "project-a", "name": "stable",
            "stream": middle["stream"], "paths": ["chapter.txt"],
        }),
    )
    .await
    .unwrap();
    std::fs::write(folder.join("chapter.txt"), "packed\n").unwrap();
    let again = host.call("copy_pack", plan.clone()).await.unwrap();
    assert_ne!(
        again["stream"], first["stream"],
        "an identical plan after an intervening settlement has a new lifecycle"
    );
    host.call(
        "copy_settle",
        json!({
            "origin": "runtime-a", "origin_project": "project-a", "name": "stable",
            "stream": again["stream"], "paths": ["chapter.txt"],
        }),
    )
    .await
    .unwrap();
    let final_state = host.call("copy_state", plan).await.unwrap();
    assert_eq!(final_state["changes"]["changed"], json!([]));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_bring_resumes_after_apply_before_its_local_manifest_advanced() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "resume-bring", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let folder = copy_folder(&b, "resume-bring").await;
    std::fs::write(folder.join("chapter.txt"), "remote\n").unwrap();
    let packed = b
        .call(
            "copy_pack",
            json!({
                "origin": local["runtime"], "origin_project": local["project"],
                "name": "resume-bring", "files": ["chapter.txt"], "deleted": [],
            }),
        )
        .await
        .unwrap();
    let stream = packed["stream"].as_str().unwrap();

    // This is the durable cut point: bytes are already applied and the receipt is stored, but
    // the process stopped before advancing this side's manifest or settling the sender.
    std::fs::write(work.path().join("chapter.txt"), "remote\n").unwrap();
    let key = format!(
        "{}:{}",
        local["project"].as_str().unwrap(),
        remote["runtime"].as_str().unwrap()
    );
    let store = ark_store::Store::open(dir_a.path()).unwrap();
    store
        .put_record(
            "copy_bring_pending",
            &key,
            &key,
            &json!({
                "stream": stream,
                "epoch": packed["epoch"],
                "manifest": packed["manifest"],
                "deleted": packed["deleted"],
            }),
        )
        .unwrap();
    store
        .put_record(
            "copy_receipt",
            &format!("{key}:bring:{stream}"),
            &key,
            &json!({ "written": ["chapter.txt"], "deleted": [], "refused": [] }),
        )
        .unwrap();

    let resumed = a
        .call("place_bring", json!({ "choices": {} }))
        .await
        .unwrap();
    assert_eq!(resumed["written"], json!(["chapter.txt"]));
    let remote_state = b
        .call(
            "copy_state",
            json!({
                "origin": local["runtime"], "origin_project": local["project"],
                "name": "resume-bring",
            }),
        )
        .await
        .unwrap();
    assert_eq!(remote_state["changes"]["changed"], json!([]));

    // If this side changed again after the bytes were applied, resuming must not bless that
    // different content as the remote version. The interrupted plan is abandoned and the next
    // Bring reports an ordinary two-sided conflict.
    std::fs::write(folder.join("chapter.txt"), "remote-again\n").unwrap();
    let packed = b
        .call(
            "copy_pack",
            json!({
                "origin": local["runtime"], "origin_project": local["project"],
                "name": "resume-bring", "files": ["chapter.txt"], "deleted": [],
            }),
        )
        .await
        .unwrap();
    let stream = packed["stream"].as_str().unwrap();
    std::fs::write(work.path().join("chapter.txt"), "remote-again\n").unwrap();
    store
        .put_record(
            "copy_bring_pending",
            &key,
            &key,
            &json!({
                "stream": stream, "epoch": packed["epoch"],
                "manifest": packed["manifest"], "deleted": packed["deleted"],
            }),
        )
        .unwrap();
    store
        .put_record(
            "copy_receipt",
            &format!("{key}:bring:{stream}"),
            &key,
            &json!({ "written": ["chapter.txt"], "deleted": [], "refused": [] }),
        )
        .unwrap();
    std::fs::write(work.path().join("chapter.txt"), "local-later\n").unwrap();
    let error = a
        .call("place_bring", json!({ "choices": {} }))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("changed here after"), "{error}");
    let conflict = a
        .call("place_bring", json!({ "choices": {} }))
        .await
        .unwrap();
    assert_eq!(conflict["waiting"], json!(["chapter.txt"]), "{conflict}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_offline_settlement_keeps_the_bring_plan_and_receipt() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let remote_store = dir_b.path().to_path_buf();
    let server_thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let (host, port, token) = server(&remote_store, Arc::new(AtomicUsize::new(0))).await;
            ready_tx.send((host, port, token)).unwrap();
            stopped.await.ok();
        });
        runtime.shutdown_background();
    });
    let (b, port, token) = ready_rx.recv().unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "offline-settle", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let folder = copy_folder(&b, "offline-settle").await;
    std::fs::write(folder.join("chapter.txt"), "remote\n").unwrap();
    let packed = b
        .call(
            "copy_pack",
            json!({
                "origin": local["runtime"], "origin_project": local["project"],
                "name": "offline-settle", "files": ["chapter.txt"], "deleted": [],
            }),
        )
        .await
        .unwrap();
    let stream = packed["stream"].as_str().unwrap();
    std::fs::write(work.path().join("chapter.txt"), "remote\n").unwrap();
    let key = format!(
        "{}:{}",
        local["project"].as_str().unwrap(),
        remote["runtime"].as_str().unwrap()
    );
    let receipt = format!("{key}:bring:{stream}");
    let store = ark_store::Store::open(dir_a.path()).unwrap();
    store
        .put_record(
            "copy_bring_pending",
            &key,
            &key,
            &json!({
                "stream": stream, "epoch": packed["epoch"],
                "manifest": packed["manifest"], "deleted": packed["deleted"],
            }),
        )
        .unwrap();
    store
        .put_record(
            "copy_receipt",
            &receipt,
            &key,
            &json!({ "written": ["chapter.txt"], "deleted": [], "refused": [] }),
        )
        .unwrap();

    stop.send(()).unwrap();
    server_thread.join().unwrap();
    until("the settlement runtime to be offline", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;
    assert!(a
        .call("place_bring", json!({ "choices": {} }))
        .await
        .is_err());
    assert!(store
        .get_record("copy_bring_pending", &key)
        .unwrap()
        .is_some());
    assert!(store
        .get_record("copy_receipt", &receipt)
        .unwrap()
        .is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bring_cut_before_its_receipt_asks_nothing() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "cut-bring", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let folder = copy_folder(&b, "cut-bring").await;
    std::fs::write(folder.join("chapter.txt"), "remote\n").unwrap();
    let packed = b
        .call(
            "copy_pack",
            json!({
                "origin": local["runtime"], "origin_project": local["project"],
                "name": "cut-bring", "files": ["chapter.txt"], "deleted": [],
            }),
        )
        .await
        .unwrap();
    // The file is applied here and the process stopped before the receipt.
    std::fs::write(work.path().join("chapter.txt"), "remote\n").unwrap();
    let key = format!(
        "{}:{}",
        local["project"].as_str().unwrap(),
        remote["runtime"].as_str().unwrap()
    );
    ark_store::Store::open(dir_a.path())
        .unwrap()
        .put_record(
            "copy_bring_pending",
            &key,
            &key,
            &json!({
                "stream": packed["stream"], "epoch": packed["epoch"],
                "manifest": packed["manifest"], "deleted": packed["deleted"],
            }),
        )
        .unwrap();
    let resumed = a
        .call("place_bring", json!({ "choices": {} }))
        .await
        .unwrap();
    assert_eq!(resumed["waiting"], json!([]), "{resumed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_undo_puts_back_what_a_bring_changed_deleted_and_added() {
    let work = tempfile::tempdir().unwrap();
    let names = ["run.sh", "gone.txt", "edited.txt", "unapplied.txt"];
    for name in names {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    #[cfg(unix)]
    let runs = {
        use std::os::unix::fs::PermissionsExt;
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(work.path().join("run.sh"), runs.clone()).unwrap();
        runs
    };
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    for name in ["run.sh", "edited.txt", "unapplied.txt"] {
        std::fs::write(folder.join(name), "there\n").unwrap();
    }
    std::fs::remove_file(folder.join("gone.txt")).unwrap();
    std::fs::create_dir(folder.join("new")).unwrap();
    std::fs::write(folder.join("new/added.txt"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 5, "{summary}");

    std::fs::write(work.path().join("edited.txt"), "saved since\n").unwrap();
    // As a bring that stopped before this file leaves it: recorded, not applied.
    std::fs::write(work.path().join("unapplied.txt"), "base\n").unwrap();
    let undone = a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(undone["left"], 1, "{undone}");
    let read = |name: &str| std::fs::read_to_string(work.path().join(name)).unwrap();
    for name in ["run.sh", "gone.txt", "unapplied.txt"] {
        assert_eq!(read(name), "base\n", "{name}");
    }
    assert_eq!(read("edited.txt"), "saved since\n");
    assert!(!work.path().join("new").exists());
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(work.path().join("run.sh"))
                .unwrap()
                .permissions()
        ) & 0o777,
        std::os::unix::fs::PermissionsExt::mode(&runs)
    );
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 0, "{summary}");
    assert!(a.call("place_undo", json!({})).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_put_keeps_what_changed_there_after_the_comparison() {
    use base64::Engine as _;
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    std::fs::write(work.path().join("gone.txt"), "base\n").unwrap();
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "keep-there", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let folder = copy_folder(&b, "keep-there").await;
    let origin = json!({
        "origin": local["runtime"], "origin_project": local["project"], "name": "keep-there",
    });
    let mut look = origin.clone();
    look["plan"] = json!(true);
    let state = b.call("copy_state", look).await.unwrap();
    for name in ["chapter.txt", "gone.txt"] {
        std::fs::write(folder.join(name), "saved there\n").unwrap();
    }
    std::fs::write(work.path().join("chapter.txt"), "sent\n").unwrap();
    let files = ["chapter.txt".to_string()];
    let mut tar = Vec::new();
    ark_ui::copy::pack(work.path(), &files, &["gone.txt".into()], false, &mut tar).unwrap();
    let mut put = origin;
    put["stream"] = json!("after-the-look");
    put["data"] = json!(base64::engine::general_purpose::STANDARD.encode(tar));
    put["offset"] = json!(0);
    put["last"] = json!(true);
    put["first"] = json!(false);
    put["epoch"] = state["epoch"].clone();
    put["manifest"] = json!(ark_ui::copy::scan(work.path(), &files).unwrap());
    let answer = b.call("copy_put", put).await.unwrap();
    for name in ["chapter.txt", "gone.txt"] {
        let there = std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(there, "saved there\n", "{answer}");
    }
    assert_eq!(answer["applied"]["refused"].as_array().unwrap().len(), 2);
}

/// `work` as a project here, sent to the server with a first chat there.
async fn sent_there(
    work: &std::path::Path,
) -> (
    [tempfile::TempDir; 2],
    Arc<Host>,
    Arc<Host>,
    std::path::PathBuf,
) {
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let (b, port, token) = server(dirs[1].path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dirs[0].path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call("add_project", json!({ "name": "two-sides", "path": work }))
        .await
        .unwrap();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let folder = copy_folder(&b, "two-sides").await;
    (dirs, a, b, folder)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_git_ignores_only_there_is_asked_about() {
    let work = tempfile::tempdir().unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(work.path())
        .status()
        .unwrap();
    assert!(init.success());
    std::fs::write(work.path().join("base.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::create_dir_all(folder.join(".git/info")).unwrap();
    std::fs::write(folder.join(".git/info/exclude"), "local.txt\n").unwrap();
    std::fs::write(folder.join("local.txt"), "there\n").unwrap();
    std::fs::write(work.path().join("local.txt"), "here\n").unwrap();
    let next = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(next["copy"]["kept_back"], json!(["local.txt"]), "{next}");
    let c = a.call("place_changes", json!({})).await.unwrap();
    assert_eq!(c["both"], json!(["local.txt"]), "{c}");
    let r = a
        .call("place_bring", json!({ "choices": { "local.txt": "mine" } }))
        .await
        .unwrap();
    let there = std::fs::read_to_string(folder.join("local.txt")).unwrap();
    assert_eq!(there, "here\n", "{r}");
}

/// Key files stay, and the answer names them, ignored by git or not: never what they hold.
#[tokio::test(flavor = "multi_thread")]
async fn the_key_files_that_stayed_are_named() {
    let work = tempfile::tempdir().unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(work.path())
        .status()
        .unwrap();
    assert!(init.success());
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    std::fs::write(work.path().join(".gitignore"), ".env\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    let next = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(next["copy"]["keys_stayed"], json!([]), "{next}");

    std::fs::create_dir(work.path().join("deploy")).unwrap();
    for name in [".env", "deploy/.env.local"] {
        std::fs::write(work.path().join(name), "TOKEN=not-to-be-said\n").unwrap();
    }
    // With nothing else to send, and with something.
    for text in ["base\n", "next\n"] {
        std::fs::write(work.path().join("chapter.txt"), text).unwrap();
        let next = a
            .call("new_session", json!({ "place": "vps" }))
            .await
            .unwrap();
        let named = json!([".env", "deploy/.env.local"]);
        assert_eq!(next["copy"]["keys_stayed"], named, "{next}");
        assert!(!next.to_string().contains("not-to-be-said"), "{next}");
        assert!(!folder.join(".env").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_refused_there_is_not_recorded_and_the_terminal_opens() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::create_dir(folder.join("new.txt")).unwrap();
    std::fs::write(work.path().join("new.txt"), "here\n").unwrap();
    for _ in 0..2 {
        let next = a
            .call("new_session", json!({ "place": "vps" }))
            .await
            .unwrap();
        assert_eq!(next["copy"]["refused"][0][0], "new.txt", "{next}");
    }
    let project = a.call("summary", json!({})).await.unwrap()["project"]["id"].clone();
    let opened = a
        .call(
            "project_terminal_open",
            json!({ "project": project, "place": "vps", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap();
    assert_eq!(opened["refused"][0][0], "new.txt", "{opened}");

    // Keep this computer's version where a folder is in the way: not brought, and said.
    std::fs::remove_file(folder.join("chapter.txt")).unwrap();
    std::fs::create_dir(folder.join("chapter.txt")).unwrap();
    std::fs::write(work.path().join("chapter.txt"), "mine\n").unwrap();
    let r = a
        .call(
            "place_bring",
            json!({ "choices": { "chapter.txt": "mine" } }),
        )
        .await
        .unwrap();
    assert_eq!(r["kept_mine"], json!([]), "{r}");
    assert_eq!(r["refused"][0][0], "chapter.txt", "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_from_an_earlier_epoch_is_ignored() {
    use base64::Engine as _;
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    let (dirs, a, b, folder) = sent_there(work.path()).await;
    a.call("new_session", json!({ "place": "here" }))
        .await
        .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let origin = json!({
        "origin": local["runtime"], "origin_project": local["project"], "name": "two-sides",
    });
    let mut look = origin.clone();
    look["plan"] = json!(true);
    let epoch = b.call("copy_state", look).await.unwrap()["epoch"]
        .as_u64()
        .unwrap()
        + 1;
    let key = format!(
        "{}:{}",
        local["runtime"].as_str().unwrap(),
        local["project"].as_str().unwrap()
    );
    ark_store::Store::open(dirs[1].path())
        .unwrap()
        .put_record("copy_epoch", &key, &key, &json!({ "epoch": epoch }))
        .unwrap();
    std::fs::write(folder.join("chapter.txt"), "saved there\n").unwrap();
    std::fs::write(work.path().join("chapter.txt"), "sent\n").unwrap();
    let files = ["chapter.txt".to_string()];
    let mut tar = Vec::new();
    ark_ui::copy::pack(work.path(), &files, &[], false, &mut tar).unwrap();
    let mut put = origin;
    put["stream"] = json!("a-later-epoch");
    put["data"] = json!(base64::engine::general_purpose::STANDARD.encode(tar));
    put["offset"] = json!(0);
    put["last"] = json!(true);
    put["first"] = json!(false);
    put["epoch"] = json!(epoch);
    put["manifest"] = json!(ark_ui::copy::scan(work.path(), &files).unwrap());
    let answer = b.call("copy_put", put).await.unwrap();
    assert_eq!(
        answer["applied"]["written"],
        json!(["chapter.txt"]),
        "{answer}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_deleted_on_both_sides_is_settled_by_a_send_and_by_a_bring() {
    let work = tempfile::tempdir().unwrap();
    for name in ["sent.txt", "brought.txt", "stays.txt"] {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    for (name, call) in [("sent.txt", "new_session"), ("brought.txt", "place_bring")] {
        std::fs::remove_file(folder.join(name)).unwrap();
        std::fs::remove_file(work.path().join(name)).unwrap();
        let r = a.call(call, json!({ "place": "vps" })).await.unwrap();
        let c = a.call("place_changes", json!({})).await.unwrap();
        assert_eq!(c["count"], 0, "after {call}: {r} {c}");
        assert!(
            r["copy"]["kept_back"].as_array().is_none_or(Vec::is_empty),
            "{r}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_contents_on_both_sides_ask_nothing() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("chapter.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("chapter.txt"), "same\n").unwrap();
    std::fs::write(work.path().join("chapter.txt"), "same\n").unwrap();
    let c = a.call("place_changes", json!({})).await.unwrap();
    assert_eq!(c["both"], json!([]), "{c}");
    for text in ["same\n", "next\n"] {
        std::fs::write(work.path().join("chapter.txt"), text).unwrap();
        let next = a
            .call("new_session", json!({ "place": "vps" }))
            .await
            .unwrap();
        assert_eq!(next["copy"]["kept_back"], json!([]), "{next}");
        let there = std::fs::read_to_string(folder.join("chapter.txt")).unwrap();
        assert_eq!(there, text);
    }
}

/// A stand-in for Claude Code's own sign-in in `dir`, used by the server: a link, then the code
/// pasted back.
#[cfg(unix)]
fn fake_sign_in(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let fake = dir.join("claude");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = auth ] && [ \"$2\" = login ]; then\n  echo 'visit https://example.invalid/login'\n  printf 'Paste code here > '\n  read code\n  echo \"signed in with $code\"\nelse\n  echo '{\"loggedIn\": false}'\nfi\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    no_programs();
    std::env::set_var("ARK_CLAUDE_BIN", &fake);
}

/// The app's program on a computer, for the window's Settings › Computers test: never installed.
struct NoProgram;

impl ark_ui::ark_reach::ServeContract for NoProgram {
    fn name(&self) -> &str {
        "test"
    }
    fn serve_args(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn token_args(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn revoke_args(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn version_args(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Settings › Computers (WebKit): the hosts of the `ssh` config, a setup that cannot connect says
/// which step and offers Try again; an address asks for a code instead.
#[tokio::test(flavor = "multi_thread")]
async fn the_window_adds_a_computer() {
    if std::env::var_os("ARK_UI_PAGE_TESTS").is_none() {
        eprintln!("skipped: set ARK_UI_PAGE_TESTS=1 to run the page tests");
        return;
    }
    let (dir_a, ssh) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let cfg = ssh.path().join("config");
    std::fs::write(
        &cfg,
        "Host closed-box\n  HostName 127.0.0.1\n  Port 9\n  User nobody\n  ConnectTimeout 2\n",
    )
    .unwrap();
    let (_a, served) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .computers(ark_ui::computers::ComputerSetup {
            contract: Arc::new(NoProgram),
            build: Arc::new(|_| anyhow::bail!("no build")),
            secrets: Arc::new(ark_sdk::prelude::ark_connect::MemorySecrets::default()),
            ssh_config: Some(cfg),
        })
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let out = tokio::process::Command::new("node")
        .arg("page.mjs")
        .arg("computers")
        .arg(&served.url)
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/web"))
        .output()
        .await
        .expect("node is on PATH");
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "computers failed:\n{text}");
}

/// Whether any file under `dir` holds `needle` (a store, a log).
fn in_files(dir: &std::path::Path, needle: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            in_files(&p, needle)
        } else {
            std::fs::read(&p)
                .map(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes()))
                .unwrap_or(false)
        }
    })
}

/// A chat started while work runs in the copy there: nothing is sent into the copy under that
/// work, and the answer says so (the next chat sends).
#[tokio::test(flavor = "multi_thread")]
async fn a_send_waits_for_work_in_the_copy() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("README.md"), "hello\n").unwrap();
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    a.call(
        "add_project",
        json!({ "name": "site", "path": work.path() }),
    )
    .await
    .unwrap();
    let first = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let s = first["session"]["id"].as_str().unwrap().to_string();
    a.call("send", json!({ "text": "read slowly" }))
        .await
        .unwrap();
    until("the turn to start", async || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "turn_started" && v["session"] == s.as_str())
    })
    .await;
    std::fs::write(work.path().join("README.md"), "changed here\n").unwrap();
    let second = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(second["copy"]["busy"], true, "{second}");
    until("the first turn", async || finished(&seen, &s).is_some()).await;
    a.call("open_session", json!({ "id": s })).await.unwrap();
    let third = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(third["copy"]["sent"], 1, "{third}");
}

/// A message to a chat held on the server goes there whole: its pictures, the mode the page
/// showed, and whether it may wait. What cannot go refuses the message, and nothing is sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_held_chat_keeps_its_pictures_mode_and_queue() {
    use base64::Engine as _;
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    // A 1x1 PNG: it goes to the server with the project's copy.
    let pixel = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
        .unwrap();
    std::fs::write(work.path().join("shot.png"), pixel).unwrap();
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    a.call(
        "add_project",
        json!({ "name": "site", "path": work.path() }),
    )
    .await
    .unwrap();
    let placed = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let s = placed["session"]["id"].as_str().unwrap().to_string();
    let mode = placed["execution_mode"].clone();
    let revision = placed["execution_mode_revision"].as_u64().unwrap();

    // A mode the chat there is not in.
    let refused = a
        .call(
            "send",
            json!({ "text": "not this one", "execution_mode": mode, "execution_mode_revision": revision + 1 }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("execution mode changed"), "{refused}");
    // A picture the server does not have.
    let refused = a
        .call(
            "send",
            json!({ "text": "nor this one", "images": ["gone.png"] }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("gone.png"), "{refused}");

    a.call(
        "send",
        json!({
            "text": "read slowly", "images": ["shot.png"],
            "execution_mode": mode, "execution_mode_revision": revision,
        }),
    )
    .await
    .unwrap();
    until("the turn to start", async || {
        a.call("working", json!({}))
            .await
            .unwrap()
            .to_string()
            .contains(&s)
    })
    .await;
    let refused = a
        .call("send", json!({ "text": "do not wait", "queue": false }))
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("already working"), "{refused}");
    let refused = a
        .call(
            "send",
            json!({ "text": "not without it", "images": ["shot.png"] }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("send the pictures"), "{refused}");
    until("the turn to finish", async || finished(&seen, &s).is_some()).await;

    let transcript = a.call("transcript", json!({})).await.unwrap().to_string();
    assert!(transcript.contains("shot.png"), "{transcript}");
    for text in [
        "not this one",
        "nor this one",
        "do not wait",
        "not without it",
    ] {
        assert!(!transcript.contains(text), "{text} was sent: {transcript}");
    }
}

/// A chat keeps the model chosen for it after a turn, whatever model the server's own window
/// uses: the computer opens the chat again with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_chat_keeps_its_model_after_a_turn() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    let placed = a
        .call(
            "new_session",
            json!({ "place": "vps", "model": "ollama:chosen-model" }),
        )
        .await
        .unwrap();
    let s = placed["session"]["id"].as_str().unwrap().to_string();
    assert!(
        placed["model"].to_string().contains("chosen-model"),
        "{placed}"
    );
    // The model is not there: the turn fails, and ends.
    a.call("send", json!({ "text": "hi" })).await.unwrap();
    until("the turn", async || finished(&seen, &s).is_some()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = a.call("summary", json!({})).await.unwrap();
    assert!(
        after["model"].to_string().contains("chosen-model"),
        "{after}"
    );
}

/// Removing a computer while its chat is on screen and asks: the chat leaves the screen and its
/// question the tray, and nothing typed goes into another chat.
#[tokio::test(flavor = "multi_thread")]
async fn removing_a_computer_takes_its_chat_and_questions_away() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (a, _) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .computers(ark_ui::computers::ComputerSetup {
            contract: Arc::new(NoProgram),
            build: Arc::new(|_| anyhow::bail!("no build")),
            secrets: Arc::new(ark_sdk::prelude::ark_connect::MemorySecrets::default()),
            ssh_config: None,
        })
        .keep_computer("vps", &format!("http://127.0.0.1:{port}"), &token)
        .open()
        .await
        .unwrap();
    until("the link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    let seen = record(&a);
    let s = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // The person asked for questions on that computer (a chat starts in Auto, ADR 0107).
    b.call(
        "chat_execution_mode",
        json!({ "session": s, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    a.call("send", json!({ "text": "file the notes" }))
        .await
        .unwrap();
    until("the question", async || {
        !a.call("hello", json!({})).await.unwrap()["approvals"]
            .as_array()
            .unwrap()
            .is_empty()
    })
    .await;
    a.call("computer_remove", json!({ "name": "vps" }))
        .await
        .unwrap();
    let hello = a.call("hello", json!({})).await.unwrap();
    assert_eq!(hello["approvals"], json!([]), "{hello}");
    assert!(hello["summary"]["place"].is_null(), "{hello}");
    assert_ne!(hello["summary"]["session"]["id"], s.as_str());
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .any(|v| v["kind"] == "approval_closed"));
    assert!(a.links().state("vps").is_none());
    // An app that moved it here does not move it again.
    assert!(ark_ui::computers::kept(dir_a.path(), "vps").unwrap());
    let rows = a.call("sessions", json!({ "all": true })).await.unwrap();
    assert!(!rows.to_string().contains(&s), "{rows}");
}

#[test]
fn computer_kept_reports_a_store_held_by_another_process() {
    use std::io::BufRead;
    use std::process::{Command, Stdio};

    const CHILD: &str = "ARK_KEPT_LOCK_TEST_CHILD";
    if let Ok(root) = std::env::var(CHILD) {
        let _store = ark_store::Store::open(root).unwrap();
        println!("READY");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    {
        let store = ark_store::Store::open(dir.path()).unwrap();
        store
            .put_record("computer", "kept", "", &json!({}))
            .unwrap();
        store
            .put_record("computer_removed", "removed", "", &json!({}))
            .unwrap();
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "computer_kept_reports_a_store_held_by_another_process",
            "--nocapture",
        ])
        .env(CHILD, dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("READY") {
        line.clear();
        assert!(out.read_line(&mut line).unwrap() > 0);
    }
    for name in ["kept", "removed"] {
        assert!(matches!(
            ark_ui::computers::kept(dir.path(), name),
            Err(ark_store::StoreError::Busy { .. })
        ));
    }
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    for name in ["kept", "removed"] {
        assert!(ark_ui::computers::kept(dir.path(), name).unwrap());
    }
}

fn row_of(all: &Value, name: &str) -> Option<Value> {
    all.as_array()?.iter().find(|a| a["name"] == name).cloned()
}

async fn project_of(host: &Arc<Host>) -> String {
    host.call("summary", json!({})).await.unwrap()["project"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The sidebar's own calls answer here while the window shows a chat held on the server:
/// groups, agents' exchanges and contacts name this runtime's projects. Found live: with an
/// agent of the MacBook on screen the page's `groups` and `exchange_lines` failed every 2 s.
#[tokio::test(flavor = "multi_thread")]
async fn the_sidebars_own_calls_answer_here_while_a_held_chat_is_shown() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let here = project_of(&a).await;
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();

    for (method, params) in [
        ("groups", json!({})),
        (
            "exchange_lines",
            json!({ "project": here, "agent": "scout", "session": "" }),
        ),
        (
            "agent_contacts",
            json!({ "project": here, "agent": "scout" }),
        ),
    ] {
        let v = a.call(method, params).await;
        assert!(v.is_ok(), "{method}: {:?}", v.err());
    }
    // This computer answers for its own folder: it has no `scout`, the server is not asked.
    let said = a
        .call("agent_chats", json!({ "project": here, "agent": "scout" }))
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(said.contains("no agent named `scout`"), "{said}");
    // The Computer banner's Stop stays refused: the screen in use may be the shown chat's.
    let stop = a
        .call("computer_stop", json!({}))
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(stop.contains("is not routed"), "{stop}");
}

/// The Chats menu and Search ask `agent_chats` for any agent. One that lives on the linked
/// computer (moved there, or made there) lists its chats from there, whichever chat the window
/// shows. Found live: the title's Recent chats menu said "Could not load" for such an agent.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_of_an_agent_on_the_linked_computer_are_listed_from_there() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    // Listings within two seconds show what was read before.
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let scout = row_of(&all, "scout").unwrap();
    let keeper = row_of(&all, "keeper").unwrap_or_else(|| panic!("listed: {all}"));
    assert_eq!(scout["mirror"], false, "{scout}");
    assert_eq!(keeper["mirror"], true, "{keeper}");

    // Each agent answers a first message on the linked computer, as a chat of its own.
    for (row, name) in [(&scout, "scout"), (&keeper, "keeper")] {
        a.call("open_session", json!({"id": row["session"]}))
            .await
            .unwrap();
        let sent = resource_call(
            &a,
            "project",
            "submit_task",
            "",
            json!({"agent":name,"task":{"objective":"hi"}}),
        )
        .await
        .unwrap();
        let task = sent["task"].as_str().unwrap().to_string();
        until("the task to finish on B", async || {
            resource_call(&a, "project", "task", "", json!({"task": task}))
                .await
                .map(|d| d["task"]["state"] == "done")
                .unwrap_or(false)
        })
        .await;
    }

    // While the agent's own chat is shown, and while a chat of this computer is.
    for shown in ["its own chat", "a chat here"] {
        for (name, row) in [("scout", &scout), ("keeper", &keeper)] {
            if shown == "its own chat" {
                a.call("open_session", json!({"id": row["session"]}))
                    .await
                    .unwrap();
            } else {
                a.call("new_session", json!({})).await.unwrap();
            }
            let chats = a
                .call(
                    "agent_chats",
                    json!({"project": row["project"], "agent": name}),
                )
                .await
                .unwrap_or_else(|e| panic!("{name} while {shown} is shown: {e}"));
            // The rows are the ones its own computer lists, in its own folder.
            let there = b
                .call(
                    "agent_chats",
                    json!({"project": row["location"]["project"], "agent": name}),
                )
                .await
                .unwrap();
            assert!(
                there.as_array().is_some_and(|rows| !rows.is_empty()),
                "{name} has chats on B: {there}"
            );
            assert_eq!(chats, there, "{name} while {shown} is shown");
        }
    }
    // An agent that is nowhere still says so.
    let said = a
        .call(
            "agent_chats",
            json!({"project": project, "agent": "nobody"}),
        )
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(said.contains("no agent named `nobody`"), "{said}");
}

/// Opening a moved agent's chat waits on a server that does not answer. A window that goes
/// back to a folder here meanwhile stays there: the late open does not pull it to the server.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_open_of_an_away_chat_does_not_take_the_window_back() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (port, token, stop, thread) = away_server(dir_b.path());
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Scout"}}),
    )
    .await
    .unwrap();
    let moved = a
        .call(
            "agent_move",
            json!({"agent":"scout","project":project,"place":"vps"}),
        )
        .await
        .unwrap();
    let session = moved["session"].as_str().unwrap().to_string();
    stop.send(()).unwrap();
    thread.join().unwrap();
    until("B to count as away", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;

    let seen = record(&a);
    let opening = {
        let (a, session) = (a.clone(), session.clone());
        tokio::spawn(async move { a.call("open_session", json!({ "id": session })).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    let early = seen
        .lock()
        .unwrap()
        .iter()
        .any(|v| v["kind"] == "summary" && v["summary"]["location"]["session"] == session);
    assert!(
        early,
        "a chat whose computer is away is shown at once, not after the waits"
    );
    a.call("open_project", json!({ "id": project }))
        .await
        .unwrap();
    let home = seen.lock().unwrap().len();
    let _ = opening.await.unwrap();
    let late: Vec<Value> = seen.lock().unwrap()[home..]
        .iter()
        .filter(|v| v["kind"] == "summary" && v["summary"]["location"]["session"] == session)
        .cloned()
        .collect();
    assert!(late.is_empty(), "the window was taken back: {late:?}");
    let now = a.call("summary", json!({})).await.unwrap();
    assert_ne!(now["location"]["session"], session, "{now}");
}

/// B on a runtime of its own, so that it can go away: (its port, its token, stop).
fn away_server(
    dir: &std::path::Path,
) -> (
    u16,
    String,
    tokio::sync::oneshot::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let dir = dir.to_path_buf();
    let thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let (_b, port, token) = server(&dir, Arc::new(AtomicUsize::new(0))).await;
            tx.send((port, token)).unwrap();
            stopped.await.ok();
        });
        rt.shutdown_background();
    });
    let (port, token) = rx.recv().unwrap();
    (port, token, stop, thread)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_moved_to_the_server_runs_there_and_comes_back() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Scout","look":"pebble-pink","role":"scouts"}}),
    )
    .await
    .unwrap();

    let moved = json!({"agent":"scout","project":project,"place":"vps"});
    a.call("agent_move", moved.clone()).await.unwrap();
    // Asking again changes nothing.
    a.call("agent_move", moved).await.unwrap();

    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let rows: Vec<_> = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == "scout")
        .collect();
    assert_eq!(rows.len(), 1, "listed once: {all}");
    let row = rows[0];
    assert_eq!(row["place"], "vps", "{row}");
    assert_eq!(row["title"], "Scout");
    assert_eq!(row["look"], "pebble-pink");
    assert_eq!(row["project"], project.as_str());
    assert!(
        row["location"]["runtime"].as_str().unwrap().len() > 8,
        "{row}"
    );
    assert!(row_of(
        &b.call("agents", json!({"all":true})).await.unwrap(),
        "scout"
    )
    .is_some());

    // Opened from the row, the agent takes a message and answers from there.
    a.call("open_session", json!({"id": row["session"]}))
        .await
        .unwrap();
    let sent = resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"hi"}}),
    )
    .await
    .unwrap();
    let task = sent["task"].as_str().unwrap().to_string();
    until("the task to finish on B", async || {
        resource_call(&a, "project", "task", "", json!({"task": task}))
            .await
            .map(|d| d["task"]["state"] == "done")
            .unwrap_or(false)
    })
    .await;
    let detail = resource_call(&a, "project", "task", "", json!({"task": task}))
        .await
        .unwrap();
    assert!(
        detail.to_string().contains("Hello from B."),
        "B's model answered: {detail}"
    );

    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":null}),
    )
    .await
    .unwrap();
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let row = row_of(&all, "scout").expect("back here");
    assert!(row["place"].is_null(), "{row}");
    assert_eq!(row["title"], "Scout");
    assert!(
        row_of(
            &b.call("agents", json!({"all":true})).await.unwrap(),
            "scout"
        )
        .is_none(),
        "it ended on B"
    );
}

/// An agent here lists the agents of the person's linked computer from what this computer
/// knows, with that computer's name (ADR 0175): "zzlist" loads `agents.list`, calls it and
/// answers with what it gave.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_here_lists_the_agents_made_on_the_linked_computer_with_its_name() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"lead"}}),
    )
    .await
    .unwrap();
    until("Keeper is listed here", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "keeper",
        )
        .is_some()
    })
    .await;
    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"lead","task":{"objective":"zzlist"}}),
    )
    .await
    .unwrap();
    let mut answer = String::new();
    for _ in 0..60 {
        let graph = resource_call(&a, "project", "graph", "", json!({}))
            .await
            .unwrap();
        answer = graph["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["owner"] == "lead")
            .find_map(|t| t["result"].as_str().map(str::to_string))
            .unwrap_or_default();
        if !answer.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for expected in ["lead", "keeper", "vps"] {
        assert!(answer.contains(expected), "{expected}: {answer}");
    }
    assert!(!answer.contains("away"), "the computer answers: {answer}");
}

/// An agent here hands work to an agent made on the linked computer (ADR 0140 amendment): on
/// the person's own turn its name reaches it there, the work runs there once, and the chat here
/// goes on with its answer. It said "there are no other agents you can reach" before.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_here_hands_work_to_an_agent_on_the_linked_computer() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"lead"}}),
    )
    .await
    .unwrap();
    until("Keeper is listed here", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "keeper",
        )
        .is_some()
    })
    .await;

    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"lead","task":{"objective":"zzhand build the app"}}),
    )
    .await
    .unwrap();
    let mut graph = Value::Null;
    for _ in 0..60 {
        graph = resource_call(&a, "project", "graph", "", json!({}))
            .await
            .unwrap();
        if graph.to_string().contains("All done.") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let tasks = graph["tasks"].as_array().cloned().unwrap_or_default();
    let stand_in = tasks
        .iter()
        .find(|t| {
            t["owner"]
                .as_str()
                .is_some_and(|o| o.starts_with("keeper on"))
        })
        .unwrap_or_else(|| panic!("a task here stands for the work there: {graph}"));
    assert_eq!(stand_in["result"], "Built.", "{stand_in}");
    assert!(
        graph.to_string().contains("All done."),
        "the chat goes on: {graph}"
    );
    // The work ran there once.
    let b_graph = resource_call(&b, "project", "graph", "", json!({}))
        .await
        .unwrap();
    let runs = b_graph["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["owner"] == "keeper")
        .count();
    assert_eq!(runs, 1, "{b_graph}");
}

/// The task `id` as its project keeps it, in full.
async fn task_record(host: &Arc<Host>, id: &str) -> Value {
    resource_call(host, "project", "task", "", json!({ "task": id }))
        .await
        .unwrap()["task"]
        .clone()
}

/// The task of `owner` in `host`'s project graph, once it has one.
async fn task_of(host: &Arc<Host>, owner: &str) -> Value {
    let mut graph = Value::Null;
    for _ in 0..100 {
        graph = resource_call(host, "project", "graph", "", json!({}))
            .await
            .unwrap();
        if let Some(t) = graph["tasks"]
            .as_array()
            .and_then(|all| all.iter().find(|t| t["owner"] == owner))
        {
            return t.clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no task of {owner}: {graph}");
}

/// Work handed on from another computer is not the person's turn there (ADR 0140): the hand-off
/// says `handed` and the sending turn's `mode`, and the turn runs in the stricter of that and
/// its chat's, which starts in Auto. A sender that names no mode asks. The person's own message
/// is still their own turn and runs in the chat's mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_handed_turn_is_not_the_persons_own_turn_and_follows_the_stricter_mode() {
    let dir = tempfile::tempdir().unwrap();
    let saves = Arc::new(AtomicUsize::new(0));
    let (b, _, _) = server(dir.path(), saves.clone()).await;
    // One chat does one turn at a time, and one that asks waits: a second agent for the last case.
    for name in ["keeper", "keeper2"] {
        resource_call(
            &b,
            "project",
            "spawn_agent",
            "",
            json!({"spec":{"name":name,"allow_mutate":true}}),
        )
        .await
        .unwrap();
    }
    let send = async |agent: &str, request: &str, extra: Value| {
        let mut input = json!({
            "agent": agent, "request_id": request,
            "task": { "objective": "file the notes" },
        });
        for (key, value) in extra.as_object().unwrap() {
            input[key] = value.clone();
        }
        let sent = resource_call(&b, "project", "submit_task", "", input)
            .await
            .unwrap();
        sent["task"].as_str().unwrap().to_string()
    };
    let asking = async |id: &str| {
        for _ in 0..100 {
            let t = task_record(&b, id).await;
            if !t["question"].is_null() {
                return true;
            }
            if t["state"] == "done" {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("task {id} neither asked nor ended");
    };

    // The person's own message: their turn, the chat's mode (Auto), no question.
    let own = send("keeper", "own", json!({})).await;
    assert!(!asking(&own).await, "the person's turn runs in Auto");
    let record = task_record(&b, &own).await;
    assert_eq!(record["person"], true, "{record}");
    assert!(record["handed"].is_null(), "{record}");
    assert_eq!(saves.load(Ordering::SeqCst), 1);

    // Handed on in Auto, to a chat in Auto: it runs without asking, and is not the person's.
    let auto = send("keeper", "auto", json!({ "handed": true, "mode": "auto" })).await;
    assert!(!asking(&auto).await, "Auto into Auto runs");
    let record = task_record(&b, &auto).await;
    assert!(
        record["person"].is_null(),
        "not the person's turn: {record}"
    );
    assert_eq!(record["handed"], "auto", "{record}");
    assert_eq!(saves.load(Ordering::SeqCst), 2);

    // Handed on from a chat that asks: it asks here too, though this chat is in Auto.
    let manual = send(
        "keeper",
        "manual",
        json!({ "handed": true, "mode": "manual" }),
    )
    .await;
    assert!(asking(&manual).await, "Manual into Auto asks");
    let record = task_record(&b, &manual).await;
    assert!(record["person"].is_null(), "{record}");
    assert_eq!(record["handed"], "manual", "{record}");

    // A sender that names no mode (one older than this) asks.
    let unnamed = send("keeper2", "unnamed", json!({ "handed": true })).await;
    assert!(asking(&unnamed).await, "no mode asks");
    assert_eq!(task_record(&b, &unnamed).await["handed"], "manual");
    assert_eq!(
        saves.load(Ordering::SeqCst),
        2,
        "neither asking turn changed anything"
    );
}

/// An agent in an Auto chat hands work to an agent in an Auto chat on the linked computer: it
/// runs there without asking, it is a handed turn and not the person's, and the answer returns
/// to the sending chat (ADR 0140).
#[tokio::test(flavor = "multi_thread")]
async fn a_hand_off_between_auto_chats_runs_without_asking() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let saves_b = Arc::new(AtomicUsize::new(0));
    let (b, port, token) = server(dir_b.path(), saves_b.clone()).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper","allow_mutate":true}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"lead","allow_mutate":true}}),
    )
    .await
    .unwrap();
    until("Keeper is listed here", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "keeper",
        )
        .is_some()
    })
    .await;
    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"lead","task":{"objective":"zzfile go"}}),
    )
    .await
    .unwrap();
    let mut graph = Value::Null;
    for _ in 0..60 {
        graph = resource_call(&a, "project", "graph", "", json!({}))
            .await
            .unwrap();
        if graph.to_string().contains("All done.") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(
        graph.to_string().contains("All done."),
        "the answer came back to the sending chat: {graph}"
    );
    assert_eq!(saves_b.load(Ordering::SeqCst), 1, "it ran there, unasked");
    let keeper = task_of(&b, "keeper").await;
    let record = task_record(&b, keeper["task"].as_str().unwrap()).await;
    assert!(
        record["person"].is_null(),
        "not the person's turn: {record}"
    );
    assert_eq!(record["handed"], "auto", "{record}");
    assert!(record["question"].is_null(), "{record}");
}

/// The same hand-off from a chat that asks before it changes anything asks on the other
/// computer too, in a chat there that starts in Auto.
#[tokio::test(flavor = "multi_thread")]
async fn a_hand_off_from_a_chat_that_asks_asks_on_the_other_computer() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let saves_b = Arc::new(AtomicUsize::new(0));
    let (b, port, token) = server(dir_b.path(), saves_b.clone()).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"lead"}}),
    )
    .await
    .unwrap();
    until("Keeper is listed here", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "keeper",
        )
        .is_some()
    })
    .await;
    let started = resource_call(
        &a,
        "project",
        "agent_conversation_start",
        "",
        json!({"agent":"lead"}),
    )
    .await
    .unwrap();
    let chat = started["conversation"].as_str().unwrap().to_string();
    a.call(
        "chat_execution_mode",
        json!({ "session": chat, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"lead","task":{"objective":"zzfile go","thread":chat}}),
    )
    .await
    .unwrap();
    let mut keeper = Value::Null;
    for _ in 0..100 {
        keeper = task_of(&b, "keeper").await;
        if !keeper["question"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!keeper["question"].is_null(), "it asks on B: {keeper}");
    assert_eq!(saves_b.load(Ordering::SeqCst), 0, "nothing changed yet");
    let record = task_record(&b, keeper["task"].as_str().unwrap()).await;
    assert_eq!(record["handed"], "manual", "{record}");
}

/// Work handed on from another computer reaches no further (ADR 0140): B's agent, asked by A's,
/// cannot hand it to an agent on C, a computer B is linked to. Its own turn there could.
#[tokio::test(flavor = "multi_thread")]
async fn work_handed_on_from_another_computer_reaches_no_further() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let (c, c_port, c_token) = server(dirs[2].path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &c,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"far","title":"Far"}}),
    )
    .await
    .unwrap();
    let tokens = Tokens::in_store(dirs[1].path());
    let b_token = tokens.create("laptop").unwrap();
    let (b, served) = ArkUi::new(app(dirs[1].path(), "B", Arc::new(AtomicUsize::new(0))))
        .link("c", &format!("http://127.0.0.1:{c_port}"), &c_token)
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper"}}),
    )
    .await
    .unwrap();
    until("Far is listed on B", async || {
        row_of(&b.call("agents", json!({"all":true})).await.unwrap(), "far").is_some()
    })
    .await;
    let a = linked(
        dirs[0].path(),
        served.port,
        &b_token,
        Arc::new(AtomicUsize::new(0)),
    )
    .await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"lead"}}),
    )
    .await
    .unwrap();
    until("Keeper is listed on A", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "keeper",
        )
        .is_some()
    })
    .await;

    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"lead","task":{"objective":"zzrelay go"}}),
    )
    .await
    .unwrap();
    let mut b_graph = Value::Null;
    for _ in 0..60 {
        b_graph = resource_call(&b, "project", "graph", "", json!({}))
            .await
            .unwrap();
        let ended = b_graph["tasks"].as_array().unwrap().iter().any(|t| {
            t["owner"] == "keeper" && matches!(t["state"].as_str(), Some("done" | "failed"))
        });
        if ended {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let keeper = b_graph["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["owner"] == "keeper")
        .unwrap_or_else(|| panic!("Keeper ran on B: {b_graph}"))
        .clone();
    let call = &keeper["tool_calls"][0];
    assert_eq!(call["action"], "agents.start", "{keeper}");
    assert_eq!(call["ok"], false, "{keeper}");
    assert!(
        !b_graph.to_string().contains("far on c"),
        "no task on B stands for work on C: {b_graph}"
    );
    let c_graph = resource_call(&c, "project", "graph", "", json!({}))
        .await
        .unwrap();
    let far_runs = c_graph["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["owner"] == "far")
        .count();
    assert_eq!(far_runs, 0, "{c_graph}");
}

/// An agent made on the server is listed here with its computer and answers from there. One
/// moved there from here is listed once.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_made_on_the_server_is_listed_here_and_answers_from_there() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper","look":"pebble-pink"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    // An agent made on B in B's copy of A's project, next to the one A moved there.
    let moved = row_of(
        &a.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    b.call(
        "resource",
        json!({
            "ref": { "location": moved["location"], "kind": "project", "id": "" },
            "operation": { "kind": "spawn_agent", "input": {"spec":{"name":"helper"}} },
        }),
    )
    .await
    .unwrap();
    // Listings within two seconds show what was read before.
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;

    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let helper = row_of(&all, "helper").unwrap_or_else(|| panic!("listed: {all}"));
    assert_eq!(helper["place"], "vps", "{helper}");
    assert_eq!(helper["mirror"], true, "{helper}");
    let keeper = row_of(&all, "keeper").unwrap_or_else(|| panic!("B's agent is listed: {all}"));
    assert_eq!(keeper["place"], "vps", "{keeper}");
    assert_eq!(keeper["mirror"], true, "{keeper}");
    assert_eq!(keeper["title"], "Keeper");
    assert_eq!(keeper["look"], "pebble-pink");
    assert!(
        keeper["location"]["runtime"].as_str().unwrap().len() > 8,
        "{keeper}"
    );
    let scouts = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == "scout")
        .count();
    assert_eq!(scouts, 1, "the moved agent is listed once: {all}");
    assert_eq!(
        row_of(&all, "scout").unwrap()["mirror"],
        false,
        "it stays a placed agent: {all}"
    );

    a.call("open_session", json!({"id": keeper["session"]}))
        .await
        .unwrap();
    let sent = resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"keeper","task":{"objective":"hi"}}),
    )
    .await
    .unwrap();
    let task = sent["task"].as_str().unwrap().to_string();
    until("the task to finish on B", async || {
        resource_call(&a, "project", "task", "", json!({"task": task}))
            .await
            .map(|d| d["task"]["state"] == "done")
            .unwrap_or(false)
    })
    .await;
    let detail = resource_call(&a, "project", "task", "", json!({"task": task}))
        .await
        .unwrap();
    assert!(
        detail.to_string().contains("Hello from B."),
        "B's model answered: {detail}"
    );
}

/// A project of another computer keeps its own name, folder and computer here (ADR 0161), apart
/// from one of this computer with the same name; no agent is made in it here; it stays as last
/// known while its computer does not answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_of_another_computer_keeps_its_folder_and_takes_no_agent_here() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let site = dir_b.path().join("work/site");
    std::fs::create_dir_all(&site).unwrap();
    for name in ["keeper", "drafter"] {
        resource_call(
            &b,
            "project",
            "spawn_agent",
            "",
            json!({"spec":{"name":name}}),
        )
        .await
        .unwrap();
    }
    b.call(
        "agent_folder",
        json!({"agent":"drafter","project":project_of(&b).await,"path":site}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let there = b.call("agents", json!({"all":true})).await.unwrap();
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let (keeper, drafter) = (
        row_of(&all, "keeper").unwrap(),
        row_of(&all, "drafter").unwrap(),
    );
    let theirs = row_of(&there, "keeper").unwrap();
    assert_eq!(keeper["home"]["place"], "vps", "{keeper}");
    assert_eq!(keeper["home"]["name"], theirs["project_name"], "{keeper}");
    assert_eq!(keeper["home"]["folder"], theirs["folder"], "{keeper}");
    assert_eq!(keeper["folder"], theirs["folder"], "{keeper}");
    assert_eq!(
        drafter["folder"],
        row_of(&there, "drafter").unwrap()["folder"]
    );
    assert_eq!(drafter["own_folder"], true, "{drafter}");
    assert_eq!(
        drafter["home"], keeper["home"],
        "one project, two folders to work in"
    );
    let mirror = keeper["project"].as_str().unwrap().to_string();
    let projects = a.call("projects", json!({})).await.unwrap();
    let kept = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(mirror))
        .unwrap();
    assert!(
        kept["workspace"].is_null(),
        "a path of B is never a folder here: {kept}"
    );
    let refused = a
        .call(
            "resource",
            json!({
                "ref": { "location": { "runtime": a.call("hello", json!({})).await.unwrap()["runtime"], "project": mirror, "session": "" }, "kind": "project", "id": "" },
                "operation": { "kind": "spawn_agent", "input": {"spec":{"name":"stray"}} },
            }),
        )
        .await;
    assert!(refused.is_err(), "no local agent in it: {refused:?}");
    a.links().remove("vps");
    let away = a.call("agents", json!({"all":true})).await.unwrap();
    if let Some(row) = row_of(&away, "keeper") {
        assert_eq!(
            row["home"], keeper["home"],
            "as last known while away: {row}"
        );
    }
}

/// One computer reached under two names is listed once; a link back to this runtime lists
/// nothing of its own again.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_under_two_names_or_this_runtime_itself_lists_its_agents_once() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let (a, _) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .link("vps", &url, &token)
        .link("vps-again", &url, &token)
        .open()
        .await
        .unwrap();
    until("both links to answer", async || {
        ["vps", "vps-again"]
            .iter()
            .all(|n| a.links().state(n) == Some(ark_interact::links::State::Ok))
    })
    .await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let keepers = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == "keeper")
        .count();
    assert_eq!(keepers, 1, "{all}");
    assert_eq!(
        row_of(&all, "keeper").unwrap()["place"],
        "vps",
        "one name, the first: {all}"
    );

    // A runtime whose link reaches itself.
    let dir_c = tempfile::tempdir().unwrap();
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port_c = free.local_addr().unwrap().port();
    drop(free);
    let tokens = Tokens::in_store(dir_c.path());
    let token_c = tokens.create("itself").unwrap();
    let (c, _) = ArkUi::new(app(dir_c.path(), "C", Arc::new(AtomicUsize::new(0))))
        .access(Access::Tokens(tokens))
        .link("me", &format!("http://127.0.0.1:{port_c}"), &token_c)
        .serve_background(&format!("127.0.0.1:{port_c}"))
        .await
        .unwrap();
    resource_call(
        &c,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"solo"}}),
    )
    .await
    .unwrap();
    until("the link to itself to answer", async || {
        c.links().state("me") == Some(ark_interact::links::State::Ok)
    })
    .await;
    let all = c.call("agents", json!({"all":true})).await.unwrap();
    let solos: Vec<_> = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == "solo")
        .collect();
    assert_eq!(solos.len(), 1, "{all}");
    assert!(solos[0]["place"].is_null(), "{all}");
}

/// A computer that answers within two seconds of the last listing is read at once: the pause
/// between reads holds only for computers already read.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_comes_up_right_after_a_listing_is_read_at_once() {
    let (dir_a, dir_b, dir_c) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (b, port_b, token_b) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let (c, port_c, token_c) = server(dir_c.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &c,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    let a = linked(
        dir_a.path(),
        port_b,
        &token_b,
        Arc::new(AtomicUsize::new(0)),
    )
    .await;
    until("vps to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    assert!(row_of(&all, "keeper").is_some(), "{all}");

    a.links().add(ark_interact::links::Link::new(
        "laptop",
        format!("http://127.0.0.1:{port_c}"),
        token_c,
    ));
    until("laptop to answer", async || {
        a.links().state("laptop") == Some(ark_interact::links::State::Ok)
            && a.links().runtime_id("laptop").is_some()
    })
    .await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    assert_eq!(
        row_of(&all, "scout").map(|r| r["place"].clone()),
        Some(json!("laptop")),
        "{all}"
    );
    assert!(row_of(&all, "keeper").is_some(), "{all}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_does_not_move_to_a_server_that_does_not_answer() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (port, token, stop, thread) = away_server(dir_b.path());
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    stop.send(()).unwrap();
    thread.join().unwrap();
    until("B to count as away", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;

    let e = a
        .call(
            "agent_move",
            json!({"agent":"scout","project":project,"place":"vps"}),
        )
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(e, "vps is not answering");
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let row = row_of(&all, "scout").expect("still here");
    assert!(row["place"].is_null(), "{row}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_agent_stays_listed_while_its_server_is_away() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (port, token, stop, thread) = away_server(dir_b.path());
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Scout"}}),
    )
    .await
    .unwrap();
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    stop.send(()).unwrap();
    thread.join().unwrap();
    until("B to count as away", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;

    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let row = row_of(&all, "scout").expect("listed from what A remembers");
    assert_eq!(row["place"], "vps", "{row}");
    assert_eq!(row["title"], "Scout");
    let e = a
        .call(
            "agent_move",
            json!({"agent":"scout","project":project,"place":null}),
        )
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(e, "vps is not answering");
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    assert_eq!(
        row_of(&all, "scout").unwrap()["place"],
        "vps",
        "nothing changed"
    );
}

/// Spawn `scout` here and move it to the server, with its chat shown.
async fn moved_scout(a: &Arc<Host>, spec: Value) -> (String, String) {
    let project = project_of(a).await;
    resource_call(a, "project", "spawn_agent", "", json!({ "spec": spec }))
        .await
        .unwrap();
    let moved = a
        .call(
            "agent_move",
            json!({"agent":"scout","project":project,"place":"vps"}),
        )
        .await
        .unwrap();
    let session = moved["session"].as_str().unwrap().to_string();
    a.call("open_session", json!({ "id": session }))
        .await
        .unwrap();
    (project, session)
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_moved_agents_turn_answers_before_the_turn_can_end() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    moved_scout(&a, json!({"name":"scout"})).await;
    let sent = resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"stall it"}}),
    )
    .await
    .unwrap();
    let task = sent["task"].as_str().unwrap().to_string();
    let state = async || {
        resource_call(&a, "project", "task", "", json!({"task": task}))
            .await
            .unwrap()["task"]["state"]
            .clone()
    };
    until("the turn to reach its call", async || {
        resource_call(&a, "project", "graph", "", json!({}))
            .await
            .unwrap()["tasks"]
            .to_string()
            .contains("notes.stall")
    })
    .await;

    let began = std::time::Instant::now();
    let stop = resource_call(&a, "project", "cancel_task", "", json!({"task": task}))
        .await
        .expect("the stop is answered, not timed out");
    assert!(
        began.elapsed() < Duration::from_secs(6),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(stop["stopping"], true, "{stop}");
    assert_eq!(state().await, "running", "the call is still going");
    until("the turn to end cancelled", async || {
        state().await == "cancelled"
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_agents_folder_is_a_folder_on_its_computer() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    let there = dir_b.path().join("notes");
    std::fs::create_dir(&there).unwrap();
    let there = std::fs::canonicalize(&there).unwrap();

    let e = a
        .call(
            "agent_folder",
            json!({"agent":"scout","project":project,"path":dir_b.path().join("missing")}),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("is not a folder"), "{e}");

    let set = a
        .call(
            "agent_folder",
            json!({"agent":"scout","project":project,"path":there}),
        )
        .await
        .unwrap();
    assert_eq!(set["folder"], json!(there), "{set}");
    let theirs = row_of(
        &b.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    assert_eq!(theirs["folder"], json!(there), "B holds it: {theirs}");
    assert_eq!(theirs["own_folder"], true);
    let mine = row_of(
        &a.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    assert_eq!(mine["place"], "vps");
    assert_eq!(
        mine["folder"],
        json!(there),
        "the row names B's folder: {mine}"
    );
    assert_eq!(mine["own_folder"], true);

    a.call(
        "agent_folder",
        json!({"agent":"scout","project":project,"path":null}),
    )
    .await
    .unwrap();
    let back = row_of(
        &a.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    assert_eq!(back["own_folder"], false, "{back}");
}

/// An Ollama that lists one model, so that a computer's model list does not depend on this Mac.
/// One for the whole binary, on its own thread: `OLLAMA_HOST` is the process's, and a listener of
/// one test's runtime would be gone under another test that reads it.
fn fake_ollama() {
    static UP: std::sync::Once = std::sync::Once::new();
    UP.call_once(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::env::set_var(
            "OLLAMA_HOST",
            format!("http://{}", listener.local_addr().unwrap()),
        );
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut socket in listener.incoming().flatten() {
                let _ = socket.read(&mut [0u8; 2048]);
                let body = r#"{"models":[{"name":"tiny:1b"}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes());
            }
        });
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_keeps_a_model_the_computer_offers() {
    fake_ollama();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    moved_scout(&a, json!({"name":"scout","model":"ollama:tiny:1b"})).await;
    let theirs = row_of(
        &b.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    assert_eq!(theirs["model"], "ollama:tiny:1b", "{theirs}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_folder_is_a_full_path_or_null() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let _a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&b).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    let folder = std::fs::canonicalize(dir_b.path()).unwrap();
    b.call(
        "agent_folder",
        json!({"agent":"scout","project":project,"path":folder}),
    )
    .await
    .unwrap();
    for path in [
        json!("notes"),
        json!("../x"),
        json!(5),
        json!(["/tmp"]),
        json!(true),
    ] {
        let legacy = b
            .call(
                "agent_folder",
                json!({"agent":"scout","project":project,"path":path}),
            )
            .await;
        let op = resource_call(
            &b,
            "project",
            "agent_folder",
            "",
            json!({"agent":"scout","path":path}),
        )
        .await;
        for e in [legacy, op] {
            let e = e.unwrap_err().to_string();
            assert!(
                e.contains("full path") || e.contains("is a path"),
                "{path}: {e}"
            );
        }
    }
    let row = row_of(
        &b.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    assert_eq!(
        row["own_folder"], true,
        "a refused path changed nothing: {row}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_folder_operation_stays_within_its_chats_project() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let _a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let first = project_of(&b).await;
    b.call("add_project", json!({"name":"Second project"}))
        .await
        .unwrap();
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"other"}}),
    )
    .await
    .unwrap();
    b.call("open_project", json!({"id": first})).await.unwrap();

    // A chat of the first project holds no authority over the second project's agent.
    let e = resource_call(&b, "project", "agent_folder", "", json!({"agent":"other"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("no agent `other`"), "{e}");

    // A reference to another project's location, or another kind of resource, is refused.
    let mut location = b.call("summary", json!({})).await.unwrap()["location"].clone();
    let call = |location: Value, kind: &str| {
        let b = b.clone();
        let kind = kind.to_string();
        async move {
            b.call(
                "resource",
                json!({
                    "ref": { "location": location, "kind": kind, "id": "" },
                    "operation": { "kind": "agent_folder", "input": { "agent": "scout" } },
                }),
            )
            .await
        }
    };
    let e = call(location.clone(), "terminal")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("is not valid"), "{e}");
    let e = call(location.clone(), "file")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("is not valid"), "{e}");
    location["runtime"] = json!("another-runtime");
    let e = call(location, "project").await.unwrap_err().to_string();
    assert!(e.contains("no linked chat owns that resource"), "{e}");
}

/// A stand-in for the network between two computers: it passes bytes, late or not at all.
#[derive(Clone, Default)]
struct Wire {
    /// Added to every run of bytes, each way, keeping their order.
    delay_ms: Arc<AtomicUsize>,
    /// Hold every byte: a computer takes a call and never answers it.
    frozen: Arc<std::sync::atomic::AtomicBool>,
    /// Refuse new connections and close the open ones: the computer is off.
    cut: tokio::sync::watch::Sender<bool>,
    /// Connections tried, refused ones too.
    tries: Arc<AtomicUsize>,
    /// A call with these words is taken and its answer kept back until `release`.
    holding: tokio::sync::watch::Sender<Option<&'static str>>,
    /// Answers kept back so far.
    held: Arc<AtomicUsize>,
}

impl Wire {
    async fn to(to: u16) -> (u16, Wire) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let wire = Wire::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let this = wire.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                this.tries.fetch_add(1, Ordering::SeqCst);
                if *this.cut.borrow() {
                    continue;
                }
                let Ok(server) = tokio::net::TcpStream::connect(("127.0.0.1", to)).await else {
                    continue;
                };
                let (client_read, client_write) = client.into_split();
                let (server_read, server_write) = server.into_split();
                let marked = Arc::new(std::sync::atomic::AtomicBool::new(false));
                for (back, mut from, mut into) in [
                    (false, client_read, server_write),
                    (true, server_read, client_write),
                ] {
                    let marked = marked.clone();
                    let marked_back = marked.clone();
                    let this_held = this.held.clone();
                    let asked = this.clone();
                    let mut released = this.holding.subscribe();
                    let frozen = this.frozen.clone();
                    let this = this.clone();
                    let mut cut = this.cut.subscribe();
                    let (tx, mut rx) =
                        tokio::sync::mpsc::unbounded_channel::<(tokio::time::Instant, Vec<u8>)>();
                    tokio::spawn(async move {
                        let pass = async {
                            let mut buf = vec![0u8; 16 * 1024];
                            while let Ok(n @ 1..) = from.read(&mut buf).await {
                                let late = this.delay_ms.load(Ordering::SeqCst) as u64;
                                let due = tokio::time::Instant::now() + Duration::from_millis(late);
                                if !back
                                    && asked.holding.borrow().is_some_and(|words| {
                                        String::from_utf8_lossy(&buf[..n]).contains(words)
                                    })
                                {
                                    marked.store(true, Ordering::SeqCst);
                                }
                                if tx.send((due, buf[..n].to_vec())).is_err() {
                                    break;
                                }
                            }
                        };
                        tokio::select! {
                            _ = pass => {}
                            _ = cut.wait_for(|cut| *cut) => {}
                        }
                    });
                    let marked = marked_back;
                    let counted = this_held;
                    tokio::spawn(async move {
                        while let Some((due, bytes)) = rx.recv().await {
                            tokio::time::sleep_until(due).await;
                            if back && marked.swap(false, Ordering::SeqCst) {
                                counted.fetch_add(1, Ordering::SeqCst);
                                let _ = released.wait_for(Option::is_none).await;
                            }
                            while frozen.load(Ordering::SeqCst) {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                            if into.write_all(&bytes).await.is_err() {
                                break;
                            }
                        }
                    });
                }
            }
        });
        (port, wire)
    }

    fn freeze(&self) {
        self.frozen.store(true, Ordering::SeqCst);
    }

    fn delay(&self, each_way: Duration) {
        self.delay_ms
            .store(each_way.as_millis() as usize, Ordering::SeqCst);
    }

    fn cut(&self, cut: bool) {
        self.cut.send_replace(cut);
    }

    /// Keep back the answer to a call with `words`.
    fn hold(&self, words: &'static str) {
        self.holding.send_replace(Some(words));
    }

    async fn answered(&self, before: usize) {
        until("the answer to be kept back", async || {
            self.held.load(Ordering::SeqCst) > before
        })
        .await;
    }

    fn release(&self) {
        self.holding.send_replace(None);
    }
}

fn said(error: anyhow::Result<Value>) -> String {
    error.err().map(|e| e.to_string()).unwrap_or_default()
}

/// The Chats menu asks the agent's computer. One that takes the call and never answers gives an
/// error within the sidebar's bound, not a menu that waits.
#[tokio::test(flavor = "multi_thread")]
async fn a_far_computer_that_does_not_answer_gives_an_error_within_the_bound() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    wire.freeze();
    let began = std::time::Instant::now();
    let error = said(
        a.call("agent_chats", json!({"project": project, "agent": "scout"}))
            .await,
    );
    assert!(error.contains("vps did not answer in time"), "{error}");
    assert!(
        began.elapsed() < Duration::from_secs(6),
        "{:?}",
        began.elapsed()
    );
}

/// A computer that answers with a refusal (its token no longer works there): the window gets an
/// error at once, never a menu that waits out the bound.
#[tokio::test(flavor = "multi_thread")]
async fn a_far_computer_that_refuses_gives_an_error_at_once() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    assert!(Tokens::in_store(dir_b.path()).revoke("laptop").unwrap());
    let began = std::time::Instant::now();
    let error = said(
        a.call("agent_chats", json!({"project": project, "agent": "scout"}))
            .await,
    );
    assert!(!error.is_empty(), "a refusal is an error");
    assert!(!error.contains("did not answer in time"), "{error}");
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
}

/// The record of a moved agent outlives its computer's link: nothing there is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_taken_away_no_longer_holds_its_agents_chats() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (a, _) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .computers(ark_ui::computers::ComputerSetup {
            contract: Arc::new(NoProgram),
            build: Arc::new(|_| anyhow::bail!("no build")),
            secrets: Arc::new(ark_sdk::prelude::ark_connect::MemorySecrets::default()),
            ssh_config: None,
        })
        .keep_computer("vps", &format!("http://127.0.0.1:{port}"), &token)
        .open()
        .await
        .unwrap();
    until("the link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    a.call("computer_remove", json!({ "name": "vps" }))
        .await
        .unwrap();
    let error = said(
        a.call("agent_chats", json!({"project": project, "agent": "scout"}))
            .await,
    );
    assert_eq!(error, "vps no longer holds `scout`");
}

/// Delete and Undo on an agent that lives on the linked computer: Undo starts it there again as
/// it was, whether it was moved there or made there. It came back on this computer (moved) or
/// said "no agent" (made there) before.
#[tokio::test(flavor = "multi_thread")]
async fn undoing_a_delete_brings_an_agent_back_on_its_computer() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper","title":"Keeper","look":"pebble-pink"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Scout","look":"pebble-blue"}}),
    )
    .await
    .unwrap();
    let project = project_of(&a).await;
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    for name in ["scout", "keeper"] {
        let all = a.call("agents", json!({"all":true})).await.unwrap();
        let row = row_of(&all, name).unwrap_or_else(|| panic!("{name} listed: {all}"));
        let (here, there) = (row["project"].clone(), row["location"]["project"].clone());
        a.call("agent_end", json!({"project": here, "agent": name}))
            .await
            .unwrap();
        let all = a.call("agents", json!({"all":true})).await.unwrap();
        assert!(row_of(&all, name).is_none(), "{name} ended: {all}");
        assert!(
            row_of(&b.call("agents", json!({"all":true})).await.unwrap(), name).is_none(),
            "{name} ended on B"
        );

        a.call("agent_restore", json!({"project": here, "agent": name}))
            .await
            .unwrap_or_else(|e| panic!("{name} restored: {e}"));
        let all = a.call("agents", json!({"all":true})).await.unwrap();
        let back = row_of(&all, name).unwrap_or_else(|| panic!("{name} back: {all}"));
        assert_eq!(back["place"], "vps", "{back}");
        assert_eq!(back["mirror"], row["mirror"], "{back}");
        assert_eq!(back["title"], row["title"], "{back}");
        assert_eq!(back["look"], row["look"], "{back}");
        let on_b = b.call("agents", json!({"all":true})).await.unwrap();
        assert_eq!(
            row_of(&on_b, name).unwrap_or_else(|| panic!("{name} on B: {on_b}"))["project"],
            there
        );
        // Asking again changes nothing.
        a.call("agent_restore", json!({"project": here, "agent": name}))
            .await
            .unwrap();
    }
    // Nothing of the moved agent started on this computer.
    let here = resource_call(&a, "project", "agents", "", json!({}))
        .await
        .unwrap();
    assert!(
        here.as_array()
            .unwrap()
            .iter()
            .all(|a| a["name"] != "scout" || a["state"] == "terminated"),
        "{here}"
    );
}

/// A list of a computer's agents asked for before a Delete or an Undo can answer after it. What
/// it says is older than what the person did: a deleted agent stays deleted, a restored one stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_asked_for_before_a_delete_or_its_undo_changes_neither() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    moved_scout(&a, json!({"name":"scout"})).await;
    let list = async || a.call("agents", json!({"all":true})).await.unwrap();
    // The computer is asked again only after two seconds; the answer to that call is kept back.
    let ask_and_keep_back = async || {
        tokio::time::sleep(Duration::from_millis(2100)).await;
        let before = wire.held.load(Ordering::SeqCst);
        wire.hold("hub_agents");
        list().await;
        wire.answered(before).await;
    };
    let arrives = async || {
        wire.release();
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    for name in ["scout", "keeper"] {
        tokio::time::sleep(Duration::from_millis(2100)).await;
        let all = list().await;
        let row = row_of(&all, name).unwrap_or_else(|| panic!("{name} listed: {all}"));
        let agent = json!({"project": row["project"], "agent": name});

        ask_and_keep_back().await;
        a.call("agent_end", agent.clone()).await.unwrap();
        arrives().await;
        let all = list().await;
        assert!(row_of(&all, name).is_none(), "{name} stays deleted: {all}");

        ask_and_keep_back().await;
        a.call("agent_restore", agent.clone()).await.unwrap();
        arrives().await;
        let all = list().await;
        assert!(row_of(&all, name).is_some(), "{name} stays restored: {all}");
        let on_b = b.call("agents", json!({"all":true})).await.unwrap();
        assert!(row_of(&on_b, name).is_some(), "{name} runs on B: {on_b}");
    }
}

/// The Schedules view lists the schedules of an agent that lives on the linked computer, read
/// there, and pauses, resumes, runs and deletes them there. Changing the words or the time is
/// not offered: the far computer has no call for it. They were not listed at all before.
#[tokio::test(flavor = "multi_thread")]
async fn the_schedules_of_agents_on_the_linked_computer_are_listed_and_kept_there() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let project = project_of(&a).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    // A busy machine lists the other computer's agents later: waited for.
    let mut all = a.call("agents", json!({"all":true})).await.unwrap();
    for _ in 0..60 {
        if row_of(&all, "scout").is_some() && row_of(&all, "keeper").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        all = a.call("agents", json!({"all":true})).await.unwrap();
    }
    let there = row_of(&all, "scout").unwrap()["location"]["project"].clone();
    let keeper = row_of(&all, "keeper").unwrap();
    let weekdays = json!({ "at": "09:00", "days": ["weekdays"], "tz": "UTC" });
    let mut made = std::collections::HashMap::new();
    for (agent, project) in [
        ("scout", there.clone()),
        ("keeper", keeper["location"]["project"].clone()),
    ] {
        let set = b
            .call(
                "folder_schedule",
                json!({"project": project, "op": "set", "input": {"agent": agent, "objective": format!("{agent} reports"), "when": weekdays}}),
            )
            .await
            .unwrap();
        made.insert(agent, set["id"].as_str().unwrap().to_string());
    }
    // An agent of B that this computer does not list has no row here.
    let session = row_of(&all, "scout").unwrap()["session"].clone();
    a.call("open_session", json!({"id": session}))
        .await
        .unwrap();
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"loner"}}),
    )
    .await
    .unwrap();
    b.call(
        "folder_schedule",
        json!({"project": there, "op": "set", "input": {"agent": "loner", "objective": "loner reports", "when": weekdays}}),
    )
    .await
    .unwrap();

    let ask = |op: &'static str, project: Value, schedule: Option<String>| {
        let a = a.clone();
        async move {
            a.call(
                "folder_schedule",
                json!({"project": project, "place": "vps", "op": op, "input": {"schedule": schedule}}),
            )
            .await
        }
    };
    let here = row_of(
        &a.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap()["project"]
        .clone();
    let rows = ask("list", here.clone(), None).await.unwrap();
    let agents: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["agent"].as_str().unwrap())
        .collect();
    assert_eq!(agents, ["scout"], "{rows}");
    assert_eq!(rows[0]["place"], "vps");
    assert_eq!(rows[0]["objective"], "scout reports");
    // This computer's own list of the folder has none of them.
    let own = a
        .call(
            "folder_schedule",
            json!({"project": here, "op": "list", "input": {}}),
        )
        .await
        .unwrap();
    assert_eq!(own, json!([]));

    let id = made["scout"].clone();
    ask("pause", here.clone(), Some(id.clone())).await.unwrap();
    assert_eq!(
        ask("list", here.clone(), None).await.unwrap()[0]["paused"],
        true
    );
    ask("resume", here.clone(), Some(id.clone())).await.unwrap();
    assert_eq!(
        ask("list", here.clone(), None).await.unwrap()[0]["paused"],
        false
    );
    a.call(
        "folder_schedule",
        json!({"project": here, "place": "vps", "op": "set", "input": {"schedule": id, "objective": "other"}}),
    )
    .await
    .unwrap();
    assert_eq!(
        ask("list", here.clone(), None).await.unwrap()[0]["objective"],
        "other"
    );
    ask("delete", here.clone(), Some(id)).await.unwrap();
    assert_eq!(ask("list", here.clone(), None).await.unwrap(), json!([]));

    // Tasks: only what this computer lists is changed from here.
    let hers = b
        .call(
            "folder_board",
            json!({"project": there, "op": "add", "input": {"title": "Loner's", "owner": "loner"}}),
        )
        .await
        .unwrap();
    let theirs = b
        .call(
            "folder_board",
            json!({"project": there, "op": "board_add", "input": {"goal": "Loner's board"}}),
        )
        .await
        .unwrap();
    b.call(
        "folder_board",
        json!({"project": there, "op": "add", "input": {"title": "On it", "owner": "loner", "board": theirs["id"]}}),
    )
    .await
    .unwrap();
    let board = async |op: &str, input: Value| {
        a.call(
            "folder_board",
            json!({"project": here, "place": "vps", "op": op, "input": input}),
        )
        .await
    };
    let mine = board("add", json!({"title": "Scout's", "owner": "scout"}))
        .await
        .unwrap();
    board(
        "change",
        json!({"item": mine["id"], "change": {"title": "Scout's own"}}),
    )
    .await
    .unwrap();
    for (op, input) in [
        (
            "change",
            json!({"item": hers["id"], "change": {"title": "x"}}),
        ),
        ("remove", json!({"item": hers["id"]})),
        ("board_remove", json!({"board": "no-such-board"})),
        ("board_remove", json!({"board": theirs["id"]})),
        ("add", json!({"title": "x", "owner": "loner"})),
    ] {
        board(op, input.clone())
            .await
            .expect_err(&format!("{op} {input}"));
    }
    // Scout's task went on the latest board, beside loner's: it is renamed, never removed.
    board(
        "board_change",
        json!({"board": theirs["id"], "change": {"goal": "Shared"}}),
    )
    .await
    .unwrap();
    // A board made from here is changed from here while it is still empty.
    let new = board("board_add", json!({"goal": "New"})).await.unwrap();
    board(
        "board_change",
        json!({"board": new["id"], "change": {"goal": "Newer"}}),
    )
    .await
    .unwrap();
    board("board_remove", json!({"board": new["id"]}))
        .await
        .unwrap();
    let there_now = b
        .call(
            "folder_board",
            json!({"project": there, "op": "list", "input": {}}),
        )
        .await
        .unwrap();
    let titles: Vec<_> = there_now["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Loner's", "On it", "Scout's own"], "{there_now}");
    // A made-there agent's schedule is listed the same way, from its own folder.
    let theirs = ask("list", keeper["project"].clone(), None).await.unwrap();
    assert_eq!(theirs[0]["agent"], "keeper", "{theirs}");
    // B still has the one of the agent this computer does not list.
    let left = b
        .call(
            "folder_schedule",
            json!({"project": there, "op": "list", "input": {}}),
        )
        .await
        .unwrap();
    assert_eq!(left[0]["agent"], "loner", "{left}");
}

/// An agent on the linked computer shows what it does there: its chats at work (under its tile)
/// and a question for the person (the "Needs you" mark). Both were empty before: its row said
/// `asking: false` and carried no `live`.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_on_the_linked_computer_shows_its_work_and_its_question() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let _ = moved_scout(&a, json!({"name":"scout","tools":["notes.*"]})).await;
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let idle = row_of(
        &a.call("agents", json!({"all":true})).await.unwrap(),
        "scout",
    )
    .unwrap();
    assert_eq!(idle["live"], json!([]), "{idle}");
    assert_eq!(idle["asking"], false);

    // Work that outlasts a listing's reuse of what it read: one chat at work.
    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"stall it"}}),
    )
    .await
    .unwrap();
    let mut working = Value::Null;
    until("the row to show the chat at work", async || {
        let row = row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "scout",
        )
        .unwrap();
        let on = row["live"].as_array().is_some_and(|l| l.len() == 1);
        if on {
            working = row;
        }
        on
    })
    .await;
    assert_eq!(working["live"][0]["default"], true, "{working}");
    assert_eq!(working["live"][0]["asking"], false, "{working}");
    assert_eq!(working["asking"], false);

    // A task in a chat set to ask before it changes anything: the row says it needs the person.
    until("the slow work to end", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "scout",
        )
        .unwrap()["live"]
            == json!([])
    })
    .await;
    let started = resource_call(
        &a,
        "project",
        "agent_conversation_start",
        "",
        json!({"agent":"scout"}),
    )
    .await
    .unwrap();
    let chat = started["conversation"].as_str().unwrap().to_string();
    b.call(
        "chat_execution_mode",
        json!({ "session": chat, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"file the notes","thread":chat}}),
    )
    .await
    .unwrap();
    until("the row to say it needs the person", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "scout",
        )
        .unwrap()["asking"]
            == true
    })
    .await;
}

/// The Terminal of an agent on the linked computer opens in that agent's own folder there, as
/// an agent of this computer's does here. It opened the project's folder before.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_of_an_agent_on_the_linked_computer_opens_in_its_folder_there() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let summary = a
        .call(
            "add_project",
            json!({ "name": "terminal", "path": work.path() }),
        )
        .await
        .unwrap();
    let project = summary["project"]["id"].as_str().unwrap().to_string();
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    let own = std::fs::canonicalize(dir_b.path().join("scout-folder")).unwrap_or_else(|_| {
        std::fs::create_dir(dir_b.path().join("scout-folder")).unwrap();
        std::fs::canonicalize(dir_b.path().join("scout-folder")).unwrap()
    });
    a.call(
        "agent_folder",
        json!({"agent":"scout","project":project,"path":own}),
    )
    .await
    .unwrap();

    let shell_folder = |agent: &'static str| {
        let (a, project) = (a.clone(), project.clone());
        async move {
            let opened = a
                .call(
                    "project_terminal_open",
                    json!({ "project": project, "agent": agent, "place": "vps", "cols": 80, "rows": 24, "big": true }),
                )
                .await
                .unwrap();
            a.call(
                "resource",
                json!({ "ref": opened["ref"], "operation": { "kind": "terminal_write",
                        "input": { "data": "pwd -P\n", "sequence": 1 } } }),
            )
            .await
            .unwrap();
            let mut seen = String::new();
            until("the shell to print its folder", async || {
                let read = a
                    .call(
                        "resource",
                        json!({ "ref": opened["ref"], "operation": { "kind": "terminal_read",
                                "input": { "generation": opened["generation"], "after": 0 } } }),
                    )
                    .await
                    .unwrap();
                seen = read["data"].as_str().unwrap_or("").to_string();
                seen.rsplit("pwd -P")
                    .next()
                    .is_some_and(|after| after.contains('/'))
            })
            .await;
            a.call(
                "resource",
                json!({ "ref": opened["ref"], "operation": { "kind": "terminal_close", "input": {} } }),
            )
            .await
            .unwrap();
            seen
        }
    };
    let seen = shell_folder("scout").await;
    assert!(seen.contains(own.to_str().unwrap()), "{seen}");
    // Without the agent, the project's folder there, as before.
    let seen = shell_folder("").await;
    assert!(!seen.contains(own.to_str().unwrap()), "{seen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_in_a_chat_of_an_agent_on_the_linked_computer_opens_from_its_folder_there() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    std::fs::create_dir(dir_b.path().join("scout-folder")).unwrap();
    let own = std::fs::canonicalize(dir_b.path().join("scout-folder")).unwrap();
    std::fs::write(own.join("note.md"), "from its folder\n").unwrap();
    a.call(
        "agent_folder",
        json!({"agent":"scout","project":project,"path":own}),
    )
    .await
    .unwrap();

    // The window shows the held chat; the agent's chat is another id, kept on the computer.
    let started = resource_call(
        &a,
        "project",
        "agent_conversation_start",
        "",
        json!({"agent":"scout"}),
    )
    .await
    .unwrap();
    let mut location = a.call("summary", json!({})).await.unwrap()["location"].clone();
    location["session"] = started["conversation"].clone();
    let read = a
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "file", "id": "note.md" },
                "operation": { "kind": "file_read", "input": {} },
            }),
        )
        .await
        .unwrap_or_else(|e| panic!("the file opens: {e}"));
    assert_eq!(read["text"], "from its folder\n", "{read}");

    // A kept version of its changes goes the same way: the computer is the one that looks.
    let e = a
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "artifact", "id": "0" },
                "operation": { "kind": "artifact", "input": { "id": "0" } },
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        !e.contains("no linked chat") && !e.contains("does not match"),
        "{e}"
    );

    // Only files and their kept versions go through the project's held chat: a Terminal named by the agent chat does not.
    let e = a
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "terminal", "id": "" },
                "operation": { "kind": "terminal_open", "input": { "cols": 80, "rows": 24 } },
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("no linked chat owns that resource"), "{e}");

    // A project there that no held chat works in is not reached.
    let mut elsewhere = location.clone();
    elsewhere["project"] = json!("another-project");
    let e = a
        .call(
            "resource",
            json!({
                "ref": { "location": elsewhere, "kind": "file", "id": "note.md" },
                "operation": { "kind": "file_read", "input": {} },
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("no linked chat owns that resource"), "{e}");

    // A chat id the computer does not know is still refused there.
    location["session"] = json!("no-such-chat");
    let e = a
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "file", "id": "note.md" },
                "operation": { "kind": "file_read", "input": {} },
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("no chat"), "{e}");
}

/// The kept records of deleted placed agents, read from the store of the runtime in `dir`.
fn kept_ended(dir: &std::path::Path) -> Vec<Value> {
    ark_store::Store::open(dir)
        .unwrap()
        .list_records("placed_agent_ended", None)
        .unwrap()
}

async fn agent_titled(host: &Arc<Host>, name: &str) -> Option<(String, String)> {
    let here = resource_call(host, "project", "agents", "", json!({}))
        .await
        .unwrap();
    here.as_array()?
        .iter()
        .find(|a| a["name"] == name && a["state"] != "terminated")
        .map(|a| {
            (
                a["spec"]["title"].as_str().unwrap_or("").to_string(),
                a["state"].as_str().unwrap_or("").to_string(),
            )
        })
}

/// A scout moved to the computer and deleted, then a scout made and deleted here: Undo brings
/// back the one deleted last, here. The older delete's record sent it to the computer.
#[tokio::test(flavor = "multi_thread")]
async fn undo_brings_back_the_agent_deleted_last_not_an_older_one_of_the_same_name() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout","title":"Far scout"})).await;
    a.call("agent_end", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Near scout"}}),
    )
    .await
    .unwrap();
    a.call("agent_end", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();

    a.call(
        "agent_restore",
        json!({"project": project, "agent": "scout"}),
    )
    .await
    .unwrap();
    let near = agent_titled(&a, "scout").await;
    assert_eq!(near.map(|n| n.0), Some("Near scout".to_string()));
    let on_b = resource_call(&b, "project", "agents", "", json!({}))
        .await
        .unwrap();
    assert!(
        on_b.as_array()
            .unwrap()
            .iter()
            .all(|a| a["name"] != "scout" || a["state"] == "terminated"),
        "the far scout stays deleted: {on_b}"
    );
}

/// A kept record is removed once Undo used it, and one older than a day is removed when read.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_agents_record_is_removed_after_undo_and_after_a_day() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    a.call("agent_end", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();
    assert_eq!(kept_ended(dir_a.path()).len(), 1);
    a.call(
        "agent_restore",
        json!({"project": project, "agent": "scout"}),
    )
    .await
    .unwrap();
    assert_eq!(kept_ended(dir_a.path()), Vec::<Value>::new());

    a.call("agent_end", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();
    let store = ark_store::Store::open(dir_a.path()).unwrap();
    let mut old = kept_ended(dir_a.path()).remove(0);
    old["ended_ms"] = json!(1);
    store
        .put_record(
            "placed_agent_ended",
            &format!("{project}:scout"),
            &project,
            &old,
        )
        .unwrap();
    a.call(
        "agent_restore",
        json!({"project": project, "agent": "scout"}),
    )
    .await
    .unwrap();
    assert_eq!(kept_ended(dir_a.path()), Vec::<Value>::new());
    assert!(
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "scout"
        )
        .and_then(|r| r["place"].as_str().map(str::to_string))
        .is_none(),
        "an expired record does not send it back to the computer"
    );
}

/// An Undo that stopped after the computer started the agent is asked again: the agent there
/// is taken as it is, never started twice.
#[tokio::test(flavor = "multi_thread")]
async fn an_undo_that_is_asked_again_does_not_start_the_agent_twice() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout"})).await;
    a.call("agent_end", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Already there"}}),
    )
    .await
    .unwrap();

    a.call(
        "agent_restore",
        json!({"project": project, "agent": "scout"}),
    )
    .await
    .unwrap();
    let on_b = resource_call(&b, "project", "agents", "", json!({}))
        .await
        .unwrap();
    let live = on_b
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["name"] == "scout" && a["state"] != "terminated")
        .count();
    assert_eq!(live, 1, "{on_b}");
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    assert_eq!(row_of(&all, "scout").unwrap()["place"], "vps", "{all}");
    assert_eq!(kept_ended(dir_a.path()), Vec::<Value>::new());
}

/// A schedule id of an agent this computer did not place is not paused, run, resumed or deleted
/// through it, even when the id is right: it belongs to the far computer's other agent.
#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_of_an_agent_this_computer_did_not_place_is_refused() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, session) = moved_scout(&a, json!({"name":"scout"})).await;
    resource_call(
        &a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"loner"}}),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let there = row_of(&all, "scout").unwrap()["location"]["project"].clone();
    assert_eq!(row_of(&all, "scout").unwrap()["session"], session);
    let weekdays = json!({ "at": "09:00", "days": ["weekdays"], "tz": "UTC" });
    // B's own agent that this computer never placed or listed, in the same far folder.
    b.call(
        "folder_schedule",
        json!({"project": there, "op": "set", "input": {"agent": "scout", "objective": "mine", "when": weekdays}}),
    )
    .await
    .unwrap();
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"loner"}}),
    )
    .await
    .unwrap();
    let loner = b
        .call(
            "folder_schedule",
            json!({"project": there, "op": "set", "input": {"agent": "loner", "objective": "not yours", "when": weekdays}}),
        )
        .await
        .unwrap()["id"]
        .clone();
    for op in ["pause", "resume", "run", "delete"] {
        let refused = said(
            a.call(
                "folder_schedule",
                json!({"project": project, "place": "vps", "op": op, "input": {"schedule": loner}}),
            )
            .await,
        );
        assert_eq!(
            refused, "that schedule is not one of the agents on vps",
            "{op}"
        );
    }
    let left = b
        .call(
            "folder_schedule",
            json!({"project": there, "op": "list", "input": {}}),
        )
        .await
        .unwrap();
    let theirs = left
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == loner)
        .unwrap_or_else(|| panic!("the other agent's schedule is still there: {left}"));
    assert_eq!(theirs["paused"], false, "{theirs}");
}

/// A listing asks a computer within one bound for all of it (3 s, not 3 s for the agents and 3 s
/// for their work), and another listing a moment later reuses what it read instead of asking
/// again, so Schedules, Search and the sidebar together cost one round.
#[tokio::test(flavor = "multi_thread")]
async fn a_listing_asks_a_computer_within_one_bound_and_shares_what_it_read() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let _ = moved_scout(&a, json!({"name":"scout","tools":["notes.*"]})).await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    resource_call(
        &a,
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"stall it"}}),
    )
    .await
    .unwrap();
    until("the row to show the chat at work", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "scout",
        )
        .unwrap()["live"]
            .as_array()
            .is_some_and(|l| l.len() == 1)
    })
    .await;

    // What a listing just read is reused: a computer that stops answering costs the next
    // listing nothing.
    a.call("agents", json!({"all":true})).await.unwrap();
    wire.freeze();
    let began = std::time::Instant::now();
    let again = a.call("agents", json!({"all":true})).await.unwrap();
    assert!(
        began.elapsed() < Duration::from_millis(800),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        row_of(&again, "scout").unwrap()["live"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    // Once that is stale, everything asked of the computer shares one bound.
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let began = std::time::Instant::now();
    let stale = a.call("agents", json!({"all":true})).await.unwrap();
    assert!(
        began.elapsed() < Duration::from_millis(4500),
        "{:?}",
        began.elapsed()
    );
    assert!(row_of(&stale, "scout").is_some(), "{stale}");
}

/// Listings never wait on a computer that was read before: a stalled one costs a moment, and
/// windows are told when what it says differs.
#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_computer_does_not_hold_up_a_listing() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, _) = moved_scout(&a, json!({"name":"scout","title":"Scout"})).await;
    let chats = a
        .call("agent_chats", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();
    a.call("agents", json!({"all":true})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;

    wire.delay(Duration::from_millis(400));
    let mine = project_of(&b).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap_or_else(|e| panic!("{mine}: {e}"));
    let seen = record(&a);
    let began = std::time::Instant::now();
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let listed = began.elapsed();
    assert!(row_of(&all, "scout").is_some(), "{all}");
    assert!(listed < Duration::from_millis(300), "{listed:?}");

    let began = std::time::Instant::now();
    let again = a
        .call("agent_chats", json!({"project": project, "agent": "scout"}))
        .await
        .unwrap();
    let chats_listed = began.elapsed();
    assert_eq!(again, chats);
    assert!(
        chats_listed < Duration::from_millis(300),
        "{chats_listed:?}"
    );
    println!("stalled computer: agents {listed:?}, agent_chats {chats_listed:?}");

    until("windows to be told of the new agent", async || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "attention" && v["linked"] == true)
            && row_of(
                &a.call("agents", json!({"all":true})).await.unwrap(),
                "keeper",
            )
            .is_some()
    })
    .await;

    // Off altogether: both listings still answer from memory.
    wire.cut(true);
    for call in ["agents", "agent_chats"] {
        let began = std::time::Instant::now();
        a.call(
            call,
            json!({"all":true, "project": project, "agent": "scout"}),
        )
        .await
        .unwrap();
        assert!(began.elapsed() < Duration::from_millis(300), "{call}");
    }
}

/// A held chat paints from this computer: with its computer off, or slow, its last turns are
/// there. Nothing can be sent from the copy.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_chat_shows_its_copy_while_the_computer_is_off() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let seen = record(&a);
    let s = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    a.call("send", json!({ "text": "hi" })).await.unwrap();
    until("the turn", async || finished(&seen, &s).is_some()).await;
    let there = a.call("transcript", json!({})).await.unwrap();
    assert_eq!(there.as_array().map(Vec::len), Some(1), "{there}");
    a.call("new_session", json!({})).await.unwrap();

    // Stalled: the computer takes calls and does not answer them.
    wire.freeze();
    let began = std::time::Instant::now();
    a.call("open_session", json!({ "id": s })).await.unwrap();
    let shown = a.call("transcript", json!({})).await.unwrap();
    let stalled = began.elapsed();
    assert_eq!(shown, there);
    assert!(stalled < Duration::from_millis(900), "{stalled:?}");

    // Off, and this computer restarted: the copy is on disk.
    wire.cut(true);
    drop(a);
    let (a, _) = ArkUi::new(app(dir_a.path(), "A", Arc::new(AtomicUsize::new(0))))
        .link("vps", &format!("http://127.0.0.1:{through}"), &token)
        .open()
        .await
        .unwrap();
    until("B to count as away", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Down)
    })
    .await;
    let began = std::time::Instant::now();
    a.call("open_session", json!({ "id": s })).await.unwrap();
    let shown = a.call("transcript", json!({})).await.unwrap();
    let off = began.elapsed();
    assert_eq!(shown, there);
    assert!(off < Duration::from_millis(300), "{off:?}");
    println!("held chat: stalled computer {stalled:?}, computer off after restart {off:?}");
    let refused = said(a.call("send", json!({ "text": "again" })).await);
    assert_eq!(refused, "vps is not answering");
}

/// Back at the window, or on another network: a computer that is up again is linked at once,
/// and one that stopped answering is noticed within seconds, not after the long silences.
#[tokio::test(flavor = "multi_thread")]
async fn a_wake_ends_the_waits_and_notices_a_dead_link() {
    use ark_interact::links::State;
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;

    // Off long enough for the wait between tries to grow (1, 2, 4 s: the next is 8 s away).
    wire.cut(true);
    until("B to count as away", async || {
        a.links().state("vps") == Some(State::Down)
    })
    .await;
    wire.tries.store(0, Ordering::SeqCst);
    until("three more tries", async || {
        wire.tries.load(Ordering::SeqCst) >= 3
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    wire.cut(false);
    let began = std::time::Instant::now();
    a.call("links_wake", json!({})).await.unwrap();
    until("B to be back", async || {
        a.links().state("vps") == Some(State::Ok)
    })
    .await;
    let back = began.elapsed();
    assert!(back < Duration::from_secs(1), "{back:?}");

    // Stops answering without closing anything: noticed soon after the next wake.
    tokio::time::sleep(Duration::from_millis(3100)).await;
    wire.freeze();
    let began = std::time::Instant::now();
    a.call("links_wake", json!({})).await.unwrap();
    until("the dead link to be noticed", async || {
        a.links().state("vps") != Some(State::Ok)
    })
    .await;
    let noticed = began.elapsed();
    assert!(noticed < Duration::from_secs(5), "{noticed:?}");
    println!("wake: linked again in {back:?}, dead link noticed in {noticed:?}");
}

/// Keys to a terminal on another computer do not wait for each other: the computer that holds
/// it puts them in order, once each, so typed keys arrive in about one round trip.
#[tokio::test(flavor = "multi_thread")]
async fn keys_to_a_far_terminal_arrive_in_about_one_round_trip() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let (through, wire) = Wire::to(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let summary = a
        .call(
            "add_project",
            json!({ "name": "typed", "path": work.path() }),
        )
        .await
        .unwrap();
    let project = summary["project"]["id"].as_str().unwrap();
    let opened = a
        .call(
            "project_terminal_open",
            json!({ "project": project, "place": "vps", "cols": 80, "rows": 24, "big": true }),
        )
        .await
        .unwrap();
    let write = |data: String, sequence: u64| {
        let (a, reference) = (a.clone(), opened["ref"].clone());
        async move {
            a.call(
                "resource",
                json!({ "ref": reference, "operation": { "kind": "terminal_write",
                        "input": { "data": data, "sequence": sequence, "stream": "s1" } } }),
            )
            .await
        }
    };
    let typed = write(
        "stty -echo; printf '\\nready\\n'; read line; echo \"got:$line\"\n".into(),
        1,
    )
    .await
    .unwrap();
    assert_eq!(typed["ordered"], true, "{typed}");
    let screen = || async {
        a.call(
            "resource",
            json!({ "ref": opened["ref"], "operation": { "kind": "terminal_read",
                    "input": { "generation": opened["generation"], "after": 0 } } }),
        )
        .await
        .unwrap()["data"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    until("the shell to wait for a line", async || {
        screen().await.contains("\nready")
    })
    .await;

    // 50 ms each way. The keys leave 5 ms apart, the last one first to show they are put back.
    wire.delay(Duration::from_millis(50));
    let keys = "abcdefg\n";
    let began = std::time::Instant::now();
    let sent: Vec<_> = keys
        .chars()
        .enumerate()
        .map(|(i, key)| {
            let write = write(key.to_string(), i as u64 + 2);
            let late = if i == 0 { 40 } else { 5 * i as u64 };
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(late)).await;
                write.await
            })
        })
        .collect();
    for one in sent {
        one.await.unwrap().unwrap();
    }
    let together = began.elapsed();
    assert!(together < Duration::from_millis(300), "{together:?}");

    let began = std::time::Instant::now();
    for (i, key) in keys.chars().enumerate() {
        write(key.to_string(), i as u64 + 10).await.unwrap();
    }
    let one_by_one = began.elapsed();
    assert!(one_by_one > Duration::from_millis(700), "{one_by_one:?}");
    println!(
        "8 keys at 100 ms round trip: {together:?} without waiting, {one_by_one:?} one by one"
    );

    wire.delay(Duration::ZERO);
    until("the line, in the order typed", async || {
        screen().await.contains("got:abcdefg")
    })
    .await;
    let again = write("x".into(), 3).await.unwrap_err().to_string();
    assert!(again.contains("duplicate or out of order"), "{again}");
}

#[tokio::test]
async fn what_the_person_tells_every_agent_is_the_same_on_each_of_their_computers() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    b.call("instructions_set", json!({ "text": "Be brief." }))
        .await
        .unwrap();
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let text = async |host: &Arc<Host>| {
        host.call("instructions", json!({})).await.unwrap()["text"].clone()
    };
    until("vps to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    // Listing the agents reads the computers.
    a.call("agents", json!({ "all": true })).await.unwrap();
    assert_eq!(text(&a).await, "Be brief.");

    a.call(
        "instructions_set",
        json!({ "text": "Think of the user first." }),
    )
    .await
    .unwrap();
    until("the other computer to hear it", async || {
        text(&b).await == "Think of the user first."
    })
    .await;
    // Taking it away crosses too.
    a.call("instructions_set", json!({ "text": "" }))
        .await
        .unwrap();
    until("the other computer to drop it", async || {
        text(&b).await == ""
    })
    .await;
}

/// What the store at `dir` holds of a chat's mode.
fn mode_in(dir: &std::path::Path, chat: &str) -> String {
    let store = ark_store::Store::open(dir).unwrap();
    store
        .get_session(chat)
        .unwrap()
        .expect("the chat is stored")["execution_mode"]
        .as_str()
        .unwrap()
        .to_string()
}

fn records_in(dir: &std::path::Path, kind: &str) -> usize {
    ark_store::Store::open(dir)
        .unwrap()
        .list_records(kind, None)
        .unwrap()
        .len()
}

/// The name of the project `id`, as the person's agents are listed with it.
fn project_name(dir: &std::path::Path, id: &str) -> String {
    ark_store::Store::open(dir)
        .unwrap()
        .get_project(&ark_sdk::prelude::ark_core::ProjectId(id.to_string()))
        .unwrap()
        .expect("the project is stored")
        .name
}

/// On `a`: `lead` (the one asked), `pal` and `scout`, which moves to the server (`vps`) and
/// answers a first message there, so it has one chat in Auto. The window goes back to a chat
/// here. Returns scout's project, the title of its chat and that chat's id on the server.
async fn scout_on_the_server(a: &Arc<Host>) -> (String, String, String) {
    let project = project_of(a).await;
    for name in ["lead", "pal", "scout"] {
        resource_call(
            a,
            "project",
            "spawn_agent",
            "",
            json!({ "spec": { "name": name } }),
        )
        .await
        .unwrap();
    }
    a.call(
        "agent_move",
        json!({"agent":"scout","project":project,"place":"vps"}),
    )
    .await
    .unwrap();
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let scout = row_of(&all, "scout").unwrap_or_else(|| panic!("listed: {all}"));
    a.call("open_session", json!({"id": scout["session"]}))
        .await
        .unwrap();
    let sent = resource_call(
        a,
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"hi"}}),
    )
    .await
    .unwrap();
    let task = sent["task"].as_str().unwrap().to_string();
    until("scout to answer on the server", async || {
        resource_call(a, "project", "task", "", json!({"task": task}))
            .await
            .map(|d| d["task"]["state"] == "done")
            .unwrap_or(false)
    })
    .await;
    a.call("new_session", json!({})).await.unwrap();
    let chats = a
        .call(
            "agent_chats",
            json!({"project": scout["project"], "agent": "scout"}),
        )
        .await
        .unwrap();
    let chat = chats[0].clone();
    (
        scout["project"].as_str().unwrap().to_string(),
        chat["title"].as_str().unwrap().to_string(),
        chat["id"].as_str().unwrap().to_string(),
    )
}

/// `lead` is asked on the person's own turn to make `changes`. The task.
async fn ask_lead(a: &Arc<Host>, changes: Value) -> String {
    let sent = resource_call(
        a,
        "project",
        "submit_task",
        "",
        json!({"agent":"lead","task":{"objective":format!("zzlower {changes}")}}),
    )
    .await
    .unwrap();
    sent["task"].as_str().unwrap().to_string()
}

/// What `lead` answered for `task`, once it ended: the result of its call.
async fn answered(a: &Arc<Host>, task: &str) -> String {
    until("lead to answer", async || {
        task_record(a, task).await["state"] == "done"
    })
    .await;
    task_record(a, task).await["result"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

async fn card(rx: &mut tokio::sync::broadcast::Receiver<Value>) -> Value {
    loop {
        let v = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .expect("no card")
            .unwrap();
        if v["kind"] == "approval" {
            return v;
        }
    }
}

fn lowering(project: &str, title: &str) -> Value {
    json!([{
        "agent": "scout", "project": project, "setting": "chat_mode",
        "chat": title, "to": "manual"
    }])
}

fn decide(card: &Value, decision: &str) -> Value {
    json!({ "id": card["id"], "decision": decision })
}

/// An agent on the person's own turn puts an agent that runs on the linked computer in Ask
/// first (ADR 0175): one card with its computer and chats, Allow sets them there, and no
/// record is kept for Undo, here or there (putting it back would be a raise).
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_here_puts_an_agent_on_the_linked_computer_in_ask_first() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, title, chat) = scout_on_the_server(&a).await;
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");
    let name = project_name(dir_a.path(), &project);

    let mut rx = a.subscribe();
    let task = ask_lead(&a, lowering(&name, &title)).await;
    let ask = card(&mut rx).await;
    assert_eq!(ask["line"], "Put scout in Ask first");
    assert_eq!(
        ask["request"]["items"],
        json!([{
            "agent": "scout", "title": "scout", "place": "vps",
            "chats": [{ "title": title, "before": "", "after": "Ask first" }]
        }]),
        "{ask}"
    );
    assert_eq!(
        mode_in(dir_b.path(), &chat),
        "auto",
        "nothing is sent before Allow"
    );

    a.call("approve", decide(&ask, "allow_once")).await.unwrap();
    let said = answered(&a, &task).await;
    assert_eq!(mode_in(dir_b.path(), &chat), "manual");
    assert!(
        said.contains("scout") && said.contains("vps"),
        "the answer names the agent and its computer: {said}"
    );
    assert!(
        said.contains(&format!("\"chats\":[\"{title}\"]")),
        "the answer names the chat that changed, by its title: {said}"
    );
    assert_eq!(records_in(dir_a.path(), "agent_change"), 0, "no Undo here");
    assert_eq!(records_in(dir_b.path(), "agent_change"), 0, "nor there");
    assert_eq!(
        records_in(dir_b.path(), "agent_change_seen"),
        1,
        "the id is kept there"
    );
}

/// A raise, and an agent of a computer that joined this runtime, stay rows that say where to
/// ask: no card, nothing sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_raise_on_the_linked_computer_is_refused_and_nothing_is_sent() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, title, chat) = scout_on_the_server(&a).await;
    let name = project_name(dir_a.path(), &project);

    let seen = record(&a);
    for to in ["auto", "plan"] {
        let task = ask_lead(
            &a,
            json!([{
                "agent": "scout", "project": name, "setting": "chat_mode",
                "chat": title, "to": to
            }]),
        )
        .await;
        let said = answered(&a, &task).await;
        assert!(said.contains("in a chat on vps"), "{to}: {said}");
    }
    assert!(
        seen.lock().unwrap().iter().all(|v| v["kind"] != "approval"),
        "no card"
    );
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");
    assert_eq!(records_in(dir_b.path(), "agent_change_seen"), 0);
}

/// A computer that is away is a dimmed row, "vps is away", and Allow changes the local rows.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_is_away_is_a_dimmed_row_and_the_local_rows_still_change() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (port, token, stop, thread) = away_server(dir_b.path());
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, title, chat) = scout_on_the_server(&a).await;
    let name = project_name(dir_a.path(), &project);
    stop.send(()).unwrap();
    thread.join().unwrap();
    until("the link to go down", async || {
        a.links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;

    let mut rx = a.subscribe();
    let mut changes = lowering(&name, &title);
    changes.as_array_mut().unwrap().push(json!({
        "agent": "pal", "project": name, "setting": "acts_alone", "to": "alone"
    }));
    let task = ask_lead(&a, changes).await;
    let ask = card(&mut rx).await;
    let items = ask["request"]["items"].as_array().unwrap();
    let scout = items.iter().find(|i| i["agent"] == "scout").unwrap();
    assert_eq!(scout["note"], "vps is away", "{ask}");
    assert_eq!(scout["chats"], json!([]));
    assert_eq!(
        ask["line"], "Put pal in Auto",
        "the dimmed row is not counted"
    );

    a.call("approve", decide(&ask, "allow_once")).await.unwrap();
    let said = answered(&a, &task).await;
    assert!(said.contains("pal"), "{said}");
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");
}

/// Bytes of a `hello` that an older computer would send: without the flags for lowering and
/// for ARK chooses.
async fn older_computer(port: u16, updated: Arc<std::sync::atomic::AtomicBool>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mine = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut from_a, _) = listener.accept().await.unwrap();
            let updated = updated.clone();
            tokio::spawn(async move {
                let mut to_b = tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .unwrap();
                let (mut a_in, mut a_out) = from_a.split();
                let (mut b_in, mut b_out) = to_b.split();
                let up = tokio::io::copy(&mut a_in, &mut b_out);
                let down = async {
                    let mut buf = vec![0u8; 16 * 1024];
                    loop {
                        let n = b_in.read(&mut buf).await?;
                        if n == 0 {
                            return std::io::Result::Ok(());
                        }
                        if !updated.load(Ordering::SeqCst) {
                            for flag in [&br#""agent_change":true"#[..], br#""model_auto":true"#] {
                                if let Some(at) =
                                    buf[..n].windows(flag.len()).position(|w| w == flag)
                                {
                                    let end = at + flag.len();
                                    buf[end - 4..end].copy_from_slice(b"null");
                                }
                            }
                        }
                        a_out.write_all(&buf[..n]).await?;
                    }
                };
                tokio::select! { _ = up => {}, _ = down => {} }
            });
        }
    });
    mine
}

/// A chat that cannot be read is answered as such, and the rest of the operation still goes
/// through: it is not an error of the whole call, which would burn the id and say nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_cannot_be_read_is_answered_and_the_rest_of_the_operation_goes_on() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (_, title, chat) = scout_on_the_server(&a).await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let location = row_of(&all, "scout").unwrap()["location"].clone();

    let store = ark_store::Store::open(dir_b.path()).unwrap();
    let mut record = store.get_session(&chat).unwrap().unwrap();
    let project =
        ark_sdk::prelude::ark_core::ProjectId(record["project"].as_str().unwrap().to_string());
    record["turn_count"] = json!("many");
    store.put_session(&chat, &project, &record).unwrap();

    let done = b
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": "lower_agents", "input": {
                    "id": "00000000000000000000000000000004",
                    "by": { "agent": "lead", "chat": "General" },
                    "issued_ms": ark_os::time::now_ms(),
                    "items": [
                        { "agent": "scout", "chats": [title] },
                        { "agent": "ghost", "chats": ["General"] },
                    ],
                } },
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        done["items"],
        json!([
            { "agent": "scout", "chats": [{ "title": title, "outcome": "unreadable" }] },
            { "agent": "ghost", "chats": [], "ended": true },
        ]),
        "{done}"
    );
    record["turn_count"] = json!(1);
    store.put_session(&chat, &project, &record).unwrap();
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");
}

/// A stand-in for the computer's address that drops the connection when a lowering comes
/// through, so the call fails while the link was up and the far side never heard it.
async fn drops_lowerings(port: u16) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mine = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut from_a, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut to_b = tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .unwrap();
                let (mut a_in, mut a_out) = from_a.split();
                let (mut b_in, mut b_out) = to_b.split();
                let up = async {
                    let mut buf = vec![0u8; 16 * 1024];
                    loop {
                        let n = a_in.read(&mut buf).await?;
                        let lowering = buf[..n].windows(12).any(|w| w == b"lower_agents");
                        if n == 0 || lowering {
                            return std::io::Result::Ok(());
                        }
                        b_out.write_all(&buf[..n]).await?;
                    }
                };
                let down = tokio::io::copy(&mut b_in, &mut a_out);
                tokio::select! { _ = up => {}, _ = down => {} }
            });
        }
    });
    mine
}

/// A call that fails while the link is up may still have reached the computer: the line says
/// the agent may not have changed, never that it was not changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_lowering_whose_call_fails_is_reported_as_not_known() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let through = drops_lowerings(port).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, title, chat) = scout_on_the_server(&a).await;
    let name = project_name(dir_a.path(), &project);

    let mut rx = a.subscribe();
    let task = ask_lead(&a, lowering(&name, &title)).await;
    let ask = card(&mut rx).await;
    a.call("approve", decide(&ask, "allow_once")).await.unwrap();
    let said = answered(&a, &task).await;
    assert!(
        said.contains("\"kind\":\"unknown\"") && said.contains("may not have changed"),
        "{said}"
    );
    assert!(!said.contains("not_changed"), "{said}");
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");
}

/// A computer on an older ARK is a dimmed row, "vps needs an update", and nothing is sent. After
/// it updates while still linked, the next card sends. A computer that joined this runtime is
/// a dimmed row too.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_on_an_older_version_is_a_dimmed_row_until_it_is_updated() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    resource_call(
        &b,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"keeper"}}),
    )
    .await
    .unwrap();
    let updated = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let through = older_computer(port, updated.clone()).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    let (project, title, chat) = scout_on_the_server(&a).await;
    let name = project_name(dir_a.path(), &project);
    until("keeper is listed here", async || {
        row_of(
            &a.call("agents", json!({"all":true})).await.unwrap(),
            "keeper",
        )
        .is_some()
    })
    .await;
    let keeper = row_of(
        &a.call("agents", json!({"all":true})).await.unwrap(),
        "keeper",
    )
    .unwrap();
    assert_eq!(keeper["mirror"], true);
    let keeper_project = project_name(dir_a.path(), keeper["project"].as_str().unwrap());

    let mut rx = a.subscribe();
    let mut changes = lowering(&name, &title);
    changes.as_array_mut().unwrap().extend([
        json!({ "agent": "pal", "project": name, "setting": "acts_alone", "to": "alone" }),
        json!({
            "agent": "keeper", "project": keeper_project, "setting": "chat_mode",
            "chat": "hi", "to": "manual"
        }),
    ]);
    let task = ask_lead(&a, changes).await;
    let ask = card(&mut rx).await;
    let items = ask["request"]["items"].as_array().unwrap();
    let note = |agent: &str| {
        items
            .iter()
            .find(|i| i["agent"] == agent)
            .map(|i| i["note"].clone())
    };
    assert_eq!(note("scout"), Some(json!("vps needs an update")), "{ask}");
    assert_eq!(
        note("keeper"),
        Some(json!("Ask from a chat on vps")),
        "an agent whose home joined this runtime is not sent"
    );
    a.call("approve", decide(&ask, "deny")).await.unwrap();
    answered(&a, &task).await;
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");

    updated.store(true, Ordering::SeqCst);
    let task = ask_lead(&a, lowering(&name, &title)).await;
    let ask = card(&mut rx).await;
    assert_eq!(ask["request"]["items"][0]["note"], Value::Null, "{ask}");
    a.call("approve", decide(&ask, "allow_once")).await.unwrap();
    answered(&a, &task).await;
    assert_eq!(mode_in(dir_b.path(), &chat), "manual");
}

/// The computer that holds the agents applies an operation once, only within a minute of its
/// own clock, and only from Auto to Ask first.
#[tokio::test(flavor = "multi_thread")]
async fn the_computer_that_holds_the_agents_applies_an_operation_once_and_only_lowers() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let (_, title, chat) = scout_on_the_server(&a).await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let location = row_of(&all, "scout").unwrap()["location"].clone();
    let send_titles = |id: &str, issued_ms: u64, titles: Vec<String>| {
        let (b, location, id) = (b.clone(), location.clone(), id.to_string());
        async move {
            b.call(
                "resource",
                json!({
                    "ref": { "location": location, "kind": "project", "id": "" },
                    "operation": { "kind": "lower_agents", "input": {
                        "id": id,
                        "by": { "agent": "lead", "chat": "General" },
                        "issued_ms": issued_ms,
                        "items": [{ "agent": "scout", "chats": titles }],
                    } },
                }),
            )
            .await
        }
    };
    let send = |id: &str, issued_ms: u64| {
        let sent = send_titles(id, issued_ms, vec![title.clone()]);
        async move { sent.await.unwrap() }
    };
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let first = "0000000000000000000000000000000a";
    let put_back = |mode: &'static str| {
        let (b, chat) = (b.clone(), chat.clone());
        let revision = ark_store::Store::open(dir_b.path())
            .unwrap()
            .get_session(&chat)
            .unwrap()
            .unwrap()["execution_mode_revision"]
            .as_u64()
            .unwrap();
        async move {
            b.call(
                "chat_execution_mode",
                json!({ "session": chat, "mode": mode, "revision": revision }),
            )
            .await
            .unwrap();
        }
    };

    // A lowering of a chat in Auto.
    let done = send(first, now()).await;
    assert_eq!(
        done["items"][0]["chats"],
        json!([{ "title": title, "outcome": "lowered" }]),
        "{done}"
    );
    assert_eq!(mode_in(dir_b.path(), &chat), "manual");

    // The same operation again changes nothing, even after the chat is in Auto again.
    put_back("auto").await;
    assert_eq!(mode_in(dir_b.path(), &chat), "auto");
    assert_eq!(send(first, now()).await, json!({ "refused": "seen" }));
    assert_eq!(mode_in(dir_b.path(), &chat), "auto", "a repeat changed it");

    // The id is lowercase hex: the same id in capitals is malformed, not a new one.
    let shouted = send_titles(&first.to_uppercase(), now(), vec![title.clone()]).await;
    assert!(shouted.is_err(), "capitals passed as a new id");
    assert_eq!(mode_in(dir_b.path(), &chat), "auto", "capitals lowered it");

    // An operation made more than a minute ago, or ahead, changes nothing.
    for issued in [now() - 61_000, now() + 61_000] {
        let id = format!("{:032x}", issued);
        assert_eq!(send(&id, issued).await, json!({ "refused": "clock" }));
        assert_eq!(
            mode_in(dir_b.path(), &chat),
            "auto",
            "a late one changed it"
        );
    }

    // A chat in Plan or Ask first is left as it is.
    put_back("plan").await;
    let done = send("00000000000000000000000000000002", now()).await;
    assert_eq!(
        done["items"][0]["chats"],
        json!([{ "title": title, "outcome": "unchanged" }]),
        "{done}"
    );
    assert_eq!(mode_in(dir_b.path(), &chat), "plan");

    // Every named chat is answered, one the agent has not got too.
    put_back("auto").await;
    let done = send_titles(
        "00000000000000000000000000000003",
        now(),
        vec!["No such chat".into(), title.clone()],
    )
    .await
    .unwrap();
    assert_eq!(
        done["items"][0]["chats"],
        json!([
            { "title": "No such chat", "outcome": "unchanged" },
            { "title": title, "outcome": "lowered" },
        ]),
        "{done}"
    );
}

#[path = "places/moving.rs"]
mod moving;

/// The Vault is this computer's whichever chat the window shows (ADR 0179), and a question of
/// the other computer's chat takes no value here.
#[tokio::test(flavor = "multi_thread")]
async fn the_vault_stays_here_and_a_far_question_takes_no_value() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let ark = here()
        .store_root(dir_a.path())
        .provider(model("A"))
        .connections(true)
        .secrets(Arc::new(ark_connect::MemorySecrets::default()))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let (a, _) = ArkUi::new(App::new("Test").ark(ark))
        .link("vps", &format!("http://127.0.0.1:{port}"), &token)
        .open()
        .await
        .unwrap();
    until("the link to answer", async || {
        a.links().state("vps") == Some(ark_interact::links::State::Ok)
    })
    .await;
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();

    let list = a.call("vault_list", json!({})).await.unwrap();
    assert_eq!(list, json!({ "can_save": true, "items": [] }));
    let said = a
        .call(
            "vault_save",
            json!({ "ask": "far:1", "site": "example.com", "kind": "login", "value": "x" }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(said.contains("not waiting on this computer"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_parts_of_a_split_chat_on_the_linked_computer_are_read_from_there() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    let _ = moved_scout(&a, json!({"name":"scout"})).await;
    let task = json!({"agent":"scout","task":{"objective":"zzsplit"}});
    resource_call(&a, "project", "submit_task", "", task)
        .await
        .unwrap();
    // The page names the project as the chat's location does: by its id over there.
    let location = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let asked = json!({"project": location["project"], "agent": "scout"});
    until("the two parts to be listed from B", async || {
        resource_call(&a, "project", "agent_conversations", "", asked.clone())
            .await
            .is_ok_and(|rows| {
                rows.as_array()
                    .into_iter()
                    .flatten()
                    .any(|chat| chat["parts"].as_array().is_some_and(|p| p.len() == 2))
            })
    })
    .await;
}

/// Row 1: a path under what is a file here is refused alone; the rest is brought.
#[tokio::test(flavor = "multi_thread")]
async fn a_path_under_a_file_here_is_refused_alone() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("base.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(work.path().join("docs"), "here\n").unwrap();
    std::fs::create_dir(folder.join("docs")).unwrap();
    std::fs::write(folder.join("docs/a.md"), "there\n").unwrap();
    std::fs::write(folder.join("base.txt"), "there\n").unwrap();
    let r = a.call("place_bring", json!({})).await.unwrap();
    assert_eq!(r["written"], json!(["base.txt"]), "{r}");
    assert_eq!(r["refused"][0][0], "docs/a.md", "{r}");
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 1, "{summary}");
}

/// Row 2: what was saved between two brings is what Undo of the second goes back to.
#[tokio::test(flavor = "multi_thread")]
async fn undo_of_a_bring_going_on_keeps_what_was_saved_between() {
    let work = tempfile::tempdir().unwrap();
    let file = work.path().join("a.txt");
    std::fs::write(&file, "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("a.txt"), "first\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    std::fs::write(&file, "saved between\n").unwrap();
    std::fs::write(folder.join("a.txt"), "second\n").unwrap();
    a.call("place_bring", json!({ "choices": { "a.txt": "theirs" } }))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "second\n");
    a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "saved between\n");
}

/// Row 4: a damaged record stops no bring.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_undo_record_stops_no_bring() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    let (b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "damaged", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let project = local["project"].as_str().unwrap();
    let key = format!("{project}:{}", remote["runtime"].as_str().unwrap());
    ark_store::Store::open(dir_a.path())
        .unwrap()
        .put_record("copy_brought", &key, project, &json!({ "nope": 1 }))
        .unwrap();
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 0, "{summary}");
    assert!(a.call("place_undo", json!({})).await.is_err());
    let folder = copy_folder(&b, "damaged").await;
    std::fs::write(folder.join("a.txt"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 1, "{summary}");
}

/// Row 6: a refused file was not brought.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_file_is_not_counted_as_brought() {
    use std::os::unix::fs::PermissionsExt;
    let work = tempfile::tempdir().unwrap();
    let shut = work.path().join("shut");
    std::fs::create_dir(&shut).unwrap();
    for name in ["shut/gone.txt", "taken.txt"] {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::remove_file(folder.join("shut/gone.txt")).unwrap();
    std::fs::write(folder.join("taken.txt"), "there\n").unwrap();
    // Its version can be read and kept; removing it is refused.
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = a.call("place_bring", json!({})).await;
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = r.unwrap();
    assert_eq!(r["refused"][0][0], "shut/gone.txt", "{r}");
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 1, "{summary}");
}

/// S2: a file noted as not there before and gone after (deleted on both sides, the bring cut)
/// is nothing to undo, not a failure.
#[tokio::test(flavor = "multi_thread")]
async fn undo_of_a_file_gone_on_both_sides_is_done() {
    let (dir_a, dir_b, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let a = linked(dir_a.path(), port, &token, Arc::new(AtomicUsize::new(0))).await;
    a.call(
        "add_project",
        json!({ "name": "gone", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let remote = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let project = local["project"].as_str().unwrap();
    let key = format!("{project}:{}", remote["runtime"].as_str().unwrap());
    let gone = json!({ "files": [{ "path": "gone.txt", "before": null, "after": null }] });
    ark_store::Store::open(dir_a.path())
        .unwrap()
        .put_record("copy_brought", &key, project, &gone)
        .unwrap();
    let undone = a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(undone["left"], 0, "{undone}");
}

/// T1: a bring cut after two of four files, a retry that fails, a good one: Undo takes all four.
#[tokio::test(flavor = "multi_thread")]
async fn undo_of_a_cut_bring_takes_every_file_after_a_failed_retry() {
    let work = tempfile::tempdir().unwrap();
    let names = ["f1", "f2", "f3", "f4"];
    for name in names {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    let (dirs, a, _b, folder) = sent_there(work.path()).await;
    let projects = a.call("projects", json!({})).await.unwrap();
    let project = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "two-sides")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let location = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let key = format!("{project}:{}", location["runtime"].as_str().unwrap());
    let store = ark_store::Store::open(dirs[0].path()).unwrap();
    let get = |kind: &str| store.get_record(kind, &key).unwrap().unwrap();
    let sent = get("copy_manifest");
    for name in names {
        std::fs::write(folder.join(name), "there\n").unwrap();
    }
    a.call("place_bring", json!({})).await.unwrap();
    // As a stop after two files leaves it: all four noted, two applied.
    let mut manifest = get("copy_manifest");
    for name in &names[2..] {
        std::fs::write(work.path().join(name), "base\n").unwrap();
        manifest["entries"][*name] = sent["entries"][*name].clone();
    }
    let mut record = get("copy_brought");
    record["cut"] = json!(true);
    let put = |kind: &str, value: &serde_json::Value| {
        store.put_record(kind, &key, &key, value).unwrap();
    };
    put("copy_brought", &record);
    put("copy_manifest", &json!("unreadable"));
    a.call("place_bring", json!({})).await.unwrap_err();
    put("copy_manifest", &manifest);
    for name in &names[2..] {
        std::fs::write(folder.join(name), "there still\n").unwrap();
    }
    a.call("place_bring", json!({})).await.unwrap();
    for name in &names[2..] {
        let now = std::fs::read_to_string(work.path().join(name)).unwrap();
        assert_eq!(now, "there still\n", "{name}");
    }
    let undone = a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(undone["left"], 0, "{undone}");
    for name in names {
        let now = std::fs::read_to_string(work.path().join(name)).unwrap();
        assert_eq!(now, "base\n", "{name}");
    }
}

/// T1: a bring that failed in its download is not the one before going on.
#[tokio::test(flavor = "multi_thread")]
async fn undo_after_a_failed_download_takes_only_the_retry() {
    let work = tempfile::tempdir().unwrap();
    for name in ["f1", "f2"] {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    let (dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("f1"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    std::fs::write(folder.join("f2"), "there\n").unwrap();
    let uploads = dirs[0].path().join("uploads");
    let _ = std::fs::remove_dir_all(&uploads);
    std::fs::write(&uploads, "").unwrap();
    a.call("place_bring", json!({})).await.unwrap_err();
    std::fs::remove_file(&uploads).unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    a.call("place_undo", json!({})).await.unwrap();
    let read = |name: &str| std::fs::read_to_string(work.path().join(name)).unwrap();
    assert_eq!(
        (read("f1"), read("f2")),
        ("there\n".into(), "base\n".into())
    );
}

/// T2: a mode changed since the bring is a change too.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn undo_leaves_a_file_whose_mode_changed() {
    use std::os::unix::fs::PermissionsExt;
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("a.txt"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    let shut = std::fs::Permissions::from_mode(0o600);
    std::fs::set_permissions(work.path().join("a.txt"), shut).unwrap();
    let undone = a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(undone["left"], 1, "{undone}");
    let now = std::fs::read_to_string(work.path().join("a.txt")).unwrap();
    assert_eq!(now, "there\n");
}

/// S3: a bring that changes nothing leaves the Undo of the one before.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_bring_that_changes_nothing_keeps_the_undo_before_it() {
    use std::os::unix::fs::PermissionsExt;
    let work = tempfile::tempdir().unwrap();
    let shut = work.path().join("shut");
    std::fs::create_dir(&shut).unwrap();
    for name in ["shut/gone.txt", "a.txt"] {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("a.txt"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    std::fs::remove_file(folder.join("shut/gone.txt")).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = a.call("place_bring", json!({})).await;
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = r.unwrap();
    assert_eq!(r["refused"][0][0], "shut/gone.txt", "{r}");
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 1, "{summary}");
}

/// Row 8: a link pointed elsewhere or deleted goes back.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn undo_puts_links_back() {
    use std::os::unix::fs::symlink;
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "a\n").unwrap();
    std::fs::write(work.path().join("b.txt"), "b\n").unwrap();
    symlink("a.txt", work.path().join("moved")).unwrap();
    symlink("a.txt", work.path().join("deleted")).unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::remove_file(folder.join("moved")).unwrap();
    symlink("b.txt", folder.join("moved")).unwrap();
    std::fs::remove_file(folder.join("deleted")).unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 2, "{summary}");
    let undone = a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(undone["left"], 0, "{undone}");
    for name in ["moved", "deleted"] {
        let target = std::fs::read_link(work.path().join(name)).unwrap();
        assert_eq!(target, std::path::Path::new("a.txt"), "{name}");
    }
}

/// Row 9: nothing is restored through a link or onto a folder; both are left, and Undo ends.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn undo_leaves_what_has_a_link_or_a_folder_in_the_way() {
    let work = tempfile::tempdir().unwrap();
    std::fs::create_dir(work.path().join("sub")).unwrap();
    std::fs::write(work.path().join("sub/f.txt"), "base\n").unwrap();
    std::fs::write(work.path().join("gone.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::remove_file(folder.join("sub/f.txt")).unwrap();
    std::fs::remove_file(folder.join("gone.txt")).unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    std::fs::create_dir(work.path().join("other")).unwrap();
    std::fs::write(work.path().join("other/f.txt"), "other\n").unwrap();
    let _ = std::fs::remove_dir(work.path().join("sub"));
    std::os::unix::fs::symlink("other", work.path().join("sub")).unwrap();
    // Left without its own `f.txt` seen through the link, as the bring left it.
    std::fs::rename(
        work.path().join("other/f.txt"),
        work.path().join("other/kept"),
    )
    .unwrap();
    std::fs::create_dir(work.path().join("gone.txt")).unwrap();
    let undone = a.call("place_undo", json!({})).await.unwrap();
    assert_eq!(undone["left"], 2, "{undone}");
    assert!(!work.path().join("other/f.txt").exists());
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 0, "{summary}");
}

/// Row 3: a bring from one computer leaves the Undo of another's.
#[tokio::test(flavor = "multi_thread")]
async fn a_bring_from_another_computer_keeps_this_ones_undo() {
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    std::fs::write(work.path().join("b.txt"), "base\n").unwrap();
    let (vps, vps_port, vps_token) = server(dirs[1].path(), Arc::new(AtomicUsize::new(0))).await;
    let (nas, nas_port, nas_token) = server(dirs[2].path(), Arc::new(AtomicUsize::new(0))).await;
    let (a, _) = ArkUi::new(app(dirs[0].path(), "A", Arc::new(AtomicUsize::new(0))))
        .link("vps", &format!("http://127.0.0.1:{vps_port}"), &vps_token)
        .link("nas", &format!("http://127.0.0.1:{nas_port}"), &nas_token)
        .open()
        .await
        .unwrap();
    until("the links to answer", async || {
        ["vps", "nas"]
            .iter()
            .all(|n| a.links().state(n) == Some(ark_interact::links::State::Ok))
    })
    .await;
    a.call(
        "add_project",
        json!({ "name": "both", "path": work.path() }),
    )
    .await
    .unwrap();
    let local = a.call("summary", json!({})).await.unwrap()["location"].clone();
    let mut chats = Vec::new();
    for (place, host, file) in [("vps", &vps, "a.txt"), ("nas", &nas, "b.txt")] {
        a.call("new_session", json!({ "place": place }))
            .await
            .unwrap();
        chats.push(a.call("summary", json!({})).await.unwrap()["session"]["id"].clone());
        let folder = copy_folder(host, "both").await;
        std::fs::write(folder.join(file), "there\n").unwrap();
        a.call("place_bring", json!({})).await.unwrap();
        a.call(
            "add_project",
            json!({ "name": "both", "path": work.path() }),
        )
        .await
        .unwrap();
        assert_eq!(
            a.call("summary", json!({})).await.unwrap()["location"]["project"],
            local["project"]
        );
    }
    for chat in chats {
        a.call("open_session", json!({ "id": chat })).await.unwrap();
        a.call("place_undo", json!({})).await.unwrap();
    }
    for name in ["a.txt", "b.txt"] {
        let now = std::fs::read_to_string(work.path().join(name)).unwrap();
        assert_eq!(now, "base\n", "{name}");
    }
}

/// Row 5: a bring that fails leaves the Undo of the one before.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_bring_keeps_the_undo_before_it() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    let (dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("a.txt"), "first\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    std::fs::write(folder.join("a.txt"), "second\n").unwrap();
    // Nowhere here to put the download.
    let uploads = dirs[0].path().join("uploads");
    let _ = std::fs::remove_dir_all(&uploads);
    std::fs::write(&uploads, "").unwrap();
    a.call("place_bring", json!({})).await.unwrap_err();
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 1, "{summary}");
}

/// After an Undo the next send takes what was put back there, and asks nothing.
#[tokio::test(flavor = "multi_thread")]
async fn the_send_after_an_undo_carries_what_was_put_back() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    std::fs::write(work.path().join("gone.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("a.txt"), "there\n").unwrap();
    std::fs::write(folder.join("added.txt"), "there\n").unwrap();
    std::fs::remove_file(folder.join("gone.txt")).unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    a.call("place_undo", json!({})).await.unwrap();
    let next = a
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    assert_eq!(next["copy"]["kept_back"], json!([]), "{next}");
    for name in ["a.txt", "gone.txt"] {
        let there = std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(there, "base\n", "{name}");
    }
    assert!(!folder.join("added.txt").exists());
    let c = a.call("place_changes", json!({})).await.unwrap();
    assert_eq!(c["both"], json!([]), "{c}");
    assert_eq!(c["count"], 0, "{c}");
}

/// The work went on: the next message's turn takes the Undo away.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_turn_takes_the_undo_away() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    let (_dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("a.txt"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 1, "{summary}");
    a.call("send", json!({ "text": "go on" })).await.unwrap();
    until("the Undo to go", async || {
        a.call("summary", json!({})).await.unwrap()["brought"] == 0
    })
    .await;
    assert!(a.call("place_undo", json!({})).await.is_err());
}

/// U1: the other side refuses to settle a good apply: the retry, taking more, goes on from it.
#[tokio::test(flavor = "multi_thread")]
async fn undo_after_a_refused_settle_takes_what_both_brings_changed() {
    let work = tempfile::tempdir().unwrap();
    for name in ["f1", "f2"] {
        std::fs::write(work.path().join(name), "base\n").unwrap();
    }
    let (dirs, a, _b, folder) = sent_there(work.path()).await;
    std::fs::write(folder.join("f1"), "there\n").unwrap();
    let db = rusqlite::Connection::open(dirs[1].path().join("meta.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_settle BEFORE INSERT ON records \
         WHEN NEW.kind = 'copy_receipt' AND NEW.id LIKE '%:settle:%' \
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .unwrap();
    a.call("place_bring", json!({})).await.unwrap_err();
    db.execute_batch("DROP TRIGGER no_settle").unwrap();
    std::fs::write(folder.join("f2"), "there\n").unwrap();
    a.call("place_bring", json!({})).await.unwrap();
    let read = |name: &str| std::fs::read_to_string(work.path().join(name)).unwrap();
    assert_eq!(read("f2"), "there\n");
    a.call("place_undo", json!({})).await.unwrap();
    assert_eq!((read("f1"), read("f2")), ("base\n".into(), "base\n".into()));
}

/// T3: a turn that starts while a bring downloads: that bring leaves no Undo.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_during_the_download_keeps_the_undo_forgotten() {
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), "base\n").unwrap();
    let (b, port, token) = server(dirs[1].path(), Arc::new(AtomicUsize::new(0))).await;
    let proxy = moving::Proxy::start(port).await;
    let saves = Arc::new(AtomicUsize::new(0));
    let a = linked(dirs[0].path(), proxy.port, &token, saves).await;
    a.call(
        "add_project",
        json!({ "name": "held", "path": work.path() }),
    )
    .await
    .unwrap();
    a.call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    let folder = copy_folder(&b, "held").await;
    std::fs::write(folder.join("a.txt"), "there\n").unwrap();
    let go = Arc::new(tokio::sync::Notify::new());
    let held = go.clone();
    proxy.rule(move |body| match body.contains(r#""method":"copy_part""#) {
        true => moving::Fate::Hold(held.clone()),
        false => moving::Fate::Pass,
    });
    let seen = record(&a);
    let session = session_of(&a).await;
    let turn = async {
        until("the download to be asked", async || {
            proxy.met.load(Ordering::SeqCst) > 0
        })
        .await;
        a.call("send", json!({ "text": "go on" })).await.unwrap();
        until("the turn to end", async || {
            finished(&seen, &session).is_some()
        })
        .await;
        go.notify_one();
    };
    let (brought, ()) = tokio::join!(a.call("place_bring", json!({})), turn);
    brought.unwrap();
    let now = std::fs::read_to_string(work.path().join("a.txt")).unwrap();
    assert_eq!(now, "there\n");
    let summary = a.call("summary", json!({})).await.unwrap();
    assert_eq!(summary["brought"], 0, "{summary}");
    let refused = a.call("place_undo", json!({})).await.unwrap_err();
    assert!(refused.to_string().contains("nothing to undo"), "{refused}");
}

/// An agent on a computer whose ARK is older than ARK chooses is not sent `auto`, which that
/// computer refuses with its list of providers: the person is told to update it.
#[tokio::test(flavor = "multi_thread")]
async fn ark_chooses_for_an_agent_on_an_older_computer_says_to_update_it() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_b, port, token) = server(dir_b.path(), Arc::new(AtomicUsize::new(0))).await;
    let updated = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let through = older_computer(port, updated.clone()).await;
    let a = linked(dir_a.path(), through, &token, Arc::new(AtomicUsize::new(0))).await;
    scout_on_the_server(&a).await;
    let all = a.call("agents", json!({"all":true})).await.unwrap();
    let location = row_of(&all, "scout").unwrap()["location"].clone();
    let choose = || {
        a.call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": "spawn_agent", "input": {
                    "spec": { "name": "scout", "model": "auto" },
                } },
            }),
        )
    };
    let refused = choose()
        .await
        .expect_err("an older computer is not sent it");
    assert_eq!(
        refused.to_string(),
        "Update ARK on vps to do this from here"
    );
    updated.store(true, Ordering::SeqCst);
    if let Err(error) = choose().await {
        assert!(!error.to_string().contains("Update ARK"), "{error}");
    }
}
