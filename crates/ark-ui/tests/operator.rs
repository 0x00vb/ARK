//! A program the person connected runs a team (ADR 0163): the operator socket, what it cannot
//! do, and the MCP server, with a mock model.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ark_interact::ark_orchestrate::{AgentSpec, AgentState, Orchestrator};
use ark_interact::{team as setup, App};
use ark_sdk::prelude::ark_model::mock::Recorded;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Role, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_store::Store;
use ark_ui::access::Tokens;
use ark_ui::remote::Client;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

struct Notes {
    store: PathBuf,
}

#[async_trait::async_trait]
impl Adapter for Notes {
    fn name(&self) -> &str {
        "notes"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new("notes.save", "save the notes", RiskTier::Mutate),
            ActionDescriptor::new("notes.hang", "read the notes very slowly", RiskTier::Read),
        ]
    }
    async fn run(
        &self,
        action: &str,
        _i: Value,
        _c: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        if action == "notes.save" {
            let path = self.store.join("saves");
            let mut saves = std::fs::read_to_string(&path).unwrap_or_default();
            saves.push('x');
            std::fs::write(&path, saves).unwrap();
        }
        if action == "notes.hang" {
            tokio::time::sleep(Duration::from_secs(120)).await;
        }
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

fn saves(store: &Path) -> usize {
    std::fs::read_to_string(store.join("saves")).map_or(0, |s| s.len())
}

/// Does what the last message says (SAVE, TELL, HANG, EMPTY), else answers "Here.".
fn answer(req: &Recorded) -> Completion {
    let done = |content: &str| Completion {
        content: content.into(),
        tool_calls: vec![],
        usage: Usage::default(),
    };
    let last = req.messages.iter().rposition(|m| m.role == Role::User);
    let Some(last) = last else {
        return done("Here.");
    };
    // Once: a harness note after the call is a user message too.
    if req.messages.iter().any(|m| m.role == Role::Tool) {
        return done("Done with it.");
    }
    let text = &req.messages[last].content;
    if text.contains("EMPTY") || text.contains("reply was empty") {
        return done("");
    }
    let (name, arguments) = if text.contains("SAVE") {
        ("notes.save", json!({}))
    } else if text.contains("HANDOFF") {
        (
            "agents.start",
            json!({ "to": "scribe", "objective": "SAVE" }),
        )
    } else if text.contains("TELL") {
        ("agents.message", json!({ "to": "b", "text": "go ahead" }))
    } else if text.contains("HANG") {
        ("notes.hang", json!({}))
    } else {
        return done("Here.");
    };
    Completion {
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments,
        }],
        usage: Usage::default(),
    }
}

fn app(dir: &Path) -> App {
    let provider: Arc<dyn ark_model::Provider> =
        Arc::new(MockProvider::new("m", vec![]).with_fallback(answer));
    let ark = Ark::builder()
        .store_root(dir)
        .tool(Arc::new(Notes { store: dir.into() }))
        .profile(
            AgentProfile::builder()
                .core_actions(["notes.save", "notes.hang"])
                .build(),
        )
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(Orchestrator::builder(ark, project)
            .approvals(gate)
            .build()?)
    })
}

/// A runtime with a program connected: the window's host, the store and the program's token.
async fn runtime() -> (Arc<Host>, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let (host, _) = ArkUi::new(app(dir.path())).operator().open().await.unwrap();
    let token = connect(dir.path(), "claude-code");
    (host, dir, token)
}

fn connect(store: &Path, program: &str) -> String {
    ark_ui::mcp::connect(store, program).unwrap();
    std::fs::read_to_string(store.join("operator").join(format!("{program}.token"))).unwrap()
}

fn program(store: &Path, token: &str) -> Client {
    let sock = std::fs::canonicalize(store)
        .unwrap()
        .join("operator/ark.sock");
    Client::new(&format!("unix:{}", sock.display()), token)
}

async fn team(client: &Client, params: Value) -> anyhow::Result<Value> {
    client.call("team", params).await
}

/// A window call on the current project's agents.
async fn window(host: &Arc<Host>, operation: &str, input: Value) -> Value {
    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "project", "id": "" },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
    .unwrap()
}

async fn next(events: &mut tokio::sync::broadcast::Receiver<Value>, kind: &str) -> Value {
    loop {
        let v = tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .unwrap_or_else(|_| panic!("no {kind}"))
            .unwrap();
        if v["kind"] == kind {
            return v;
        }
    }
}

async fn finished(client: &Client, task: &Value) -> Value {
    for _ in 0..4 {
        let r = team(
            client,
            json!({ "op": "result", "task": task, "wait_secs": 20 }),
        )
        .await
        .unwrap();
        if r["state"] != "working" || r.get("waiting_for_person").is_some() {
            return r;
        }
    }
    panic!("the task did not end");
}

async fn send(client: &Client, agent: &str, text: &str) -> Value {
    team(
        client,
        json!({ "op": "send", "agent": agent, "task": text }),
    )
    .await
    .unwrap()["task"]
        .clone()
}

async fn set(client: &Client, input: Value) -> anyhow::Result<Value> {
    team(client, json!({ "op": "set", "input": input })).await
}

/// The raw status line of a request on the operator socket.
async fn raw(store: &Path, token: &str, method: &str, path: &str) -> String {
    let sock = store.join("operator/ark.sock");
    let mut s = tokio::net::UnixStream::connect(sock).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out.lines().next().unwrap_or("").to_string()
}

#[tokio::test]
async fn a_connected_program_reaches_its_team_calls_and_nothing_else() {
    let (_host, dir, token) = runtime().await;
    let store = dir.path();
    let mine = program(store, &token);
    set(&mine, json!({ "agents": [{ "name": "a" }] }))
        .await
        .unwrap();
    assert!(mine.call("projects", json!({})).await.unwrap()[0]["name"].is_string());

    for method in [
        "approve",
        "chat_approve",
        "execution_mode",
        "chat_execution_mode",
        "settings",
        "hello",
        "summary",
        "send",
        "resource",
        "folder_board",
        "folder_schedule",
        "agent_folder",
        "agent_end",
        "agent_move",
        "api_keys",
        "model_account_add",
        "add_project",
        "project_terminal_open",
    ] {
        let refused = mine.call(method, json!({})).await.unwrap_err().to_string();
        assert!(refused.contains("cannot do that"), "{method}: {refused}");
    }
    for op in ["remove", "delete", "end", "approve"] {
        let refused = team(&mine, json!({ "op": op })).await.unwrap_err();
        assert!(refused.to_string().contains("no team operation"), "{op}");
    }
    for (method, path) in [
        ("GET", "/events"),
        ("GET", "/"),
        ("GET", "/client/v1/agents"),
        ("POST", "/client/v1/pair"),
    ] {
        let status = raw(store, &token, method, path).await;
        assert!(status.contains("404"), "{method} {path}: {status}");
    }

    // Only a connected program's token opens it.
    let owner = Tokens::in_store(store).create("laptop").unwrap();
    for wrong in ["", owner.as_str(), "arko_made_up"] {
        let status = raw(store, wrong, "POST", "/rpc").await;
        assert!(status.contains("401"), "{wrong}: {status}");
    }
    assert!(ark_ui::mcp::disconnect(store, "claude-code").unwrap());
    let status = raw(store, &token, "POST", "/rpc").await;
    assert!(status.contains("401"), "after revoke: {status}");
    assert!(ark_ui::mcp::connected(store).unwrap().is_empty());
}

#[tokio::test]
async fn the_windows_listener_refuses_a_programs_token() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    let token = connect(store, "codex");
    let sock = std::fs::canonicalize(store).unwrap().join("window.sock");
    let (_host, _served) = ArkUi::new(app(store))
        .access(Access::Tokens(Tokens::in_store(store)))
        .serve_background(&format!("unix:{}", sock.display()))
        .await
        .unwrap();
    let client = Client::new(&format!("unix:{}", sock.display()), &token);
    for method in ["hello", "team", "approve"] {
        let refused = client.call(method, json!({})).await.unwrap_err();
        assert!(refused.to_string().contains("token"), "{method}: {refused}");
    }
}

#[tokio::test]
async fn everything_is_checked_before_the_first_change() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    let before = host.call("projects", json!({})).await.unwrap();
    let store = dir.path().display().to_string();
    let bad = [
        json!({ "agents": [{ "name": "ok" }, { "name": "b", "folder": "/" }] }),
        json!({ "agents": [{ "name": "ok" }, { "name": "b", "folder": store }] }),
        json!({ "agents": [{ "name": "ok" }, { "name": "you" }] }),
        json!({ "agents": [{ "name": "ok", "allow_mutate": true }] }),
        json!({ "agents": [{ "name": "ok", "tools": ["*"] }] }),
        json!({ "agents": [{ "name": "ok", "model": "no-such:model" }] }),
        json!({ "agents": [{ "name": "ok", "works_with": ["ghost"] }] }),
        json!({ "agents": [{ "name": "ok" }], "tasks": [{ "title": "t", "agent": "ghost" }] }),
        json!({ "agents": [{ "name": "ok" }], "tasks": [
            { "title": "one", "agent": "ok", "after": ["two"] },
            { "title": "two", "agent": "ok", "after": ["one"] },
        ] }),
        json!({ "agents": [{ "name": "ok" }],
            "schedules": [{ "agent": "ok", "task": "look", "when": { "every_minutes": 1 } }] }),
    ];
    #[cfg(target_os = "macos")]
    let keys = format!("{}/Library", std::env::var("HOME").unwrap());
    #[cfg(not(target_os = "macos"))]
    let keys = "/".to_string();
    let more = [
        json!({ "agents": [{ "name": "ok", "folder": keys }] }),
        json!({ "agents": [{ "name": "ok", "model": "agent:codex" }] }),
    ];
    for input in bad.into_iter().chain(more) {
        let result = team(
            &mine,
            json!({ "op": "set", "project": "Startup", "input": input }),
        )
        .await;
        assert!(result.is_err(), "{input}: {result:?}");
    }
    assert_eq!(host.call("projects", json!({})).await.unwrap(), before);
    let status = team(&mine, json!({ "op": "status" })).await.unwrap();
    assert_eq!(status["agents"], json!([]));
    assert_eq!(status["board"], json!([]));
}

#[tokio::test]
async fn the_same_setup_twice_makes_one_team() {
    let (_host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    let input = json!({
        "goal": "Sell lemonade",
        "agents": [{ "name": "A", "role": "buys" }, { "name": "B", "role": "sells" }],
        "rules": ["Be honest"],
        "tasks": [{ "title": "count lemons", "agent": "A" }],
        "schedules": [{ "agent": "B", "task": "report", "when": { "at": "09:00" } }],
    });
    let call = json!({ "op": "set", "project": "Stand", "input": input });
    let first = team(&mine, call.clone()).await.unwrap();
    assert!(first["made"].as_array().unwrap().len() >= 5, "{first}");
    let second = team(&mine, call).await.unwrap();
    assert_eq!(second["made"], json!([]), "{second}");
    assert_eq!(second["changed"], json!([]), "{second}");
    assert_eq!(second["started"], json!([]));
    let status = team(&mine, json!({ "op": "status", "project": "Stand" }))
        .await
        .unwrap();
    assert_eq!(status["agents"].as_array().unwrap().len(), 2);
    assert_eq!(status["board"].as_array().unwrap().len(), 1);
    assert_eq!(status["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(status["schedules"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn work_a_program_sends_is_one_ticket_without_its_name() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    set(&mine, json!({ "agents": [{ "name": "a" }] }))
        .await
        .unwrap();
    let task = team(
        &mine,
        json!({ "op": "send", "agent": "a", "task": "say it", "title": "Count lemons" }),
    )
    .await
    .unwrap()["task"]
        .clone();
    finished(&mine, &task).await;
    let hang = send(&mine, "a", "HANG").await;
    team(
        &mine,
        json!({ "op": "send", "agent": "a", "task": "later", "after": [hang] }),
    )
    .await
    .unwrap();
    // Running, not only queued: its ticket has moved.
    let mut status = Value::Null;
    for _ in 0..500 {
        status = team(&mine, json!({ "op": "status" })).await.unwrap();
        if status["board"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["state"] == "doing")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut board: Vec<(&str, &str)> = status["board"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["title"].as_str().unwrap(), w["state"].as_str().unwrap()))
        .collect();
    board.sort();
    assert_eq!(
        board,
        [
            ("Count lemons", "done"),
            ("HANG", "doing"),
            ("later", "todo")
        ]
    );
    // Giving one again to the agent whose run waits for it starts no second run.
    let project = host.call("summary", json!({})).await.unwrap()["location"]["project"].clone();
    let list = json!({ "project": project, "op": "list" });
    let ticket = host.call("folder_board", list.clone()).await.unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["title"] == "later")
        .unwrap()
        .clone();
    let input = json!({ "item": ticket["id"], "agent": "a" });
    let give = json!({ "project": project, "op": "give", "input": input });
    host.call("folder_board", give).await.unwrap();
    let items = host.call("folder_board", list).await.unwrap()["items"].clone();
    for w in items.as_array().unwrap() {
        assert_eq!(w["tasks"].as_array().unwrap().len(), 1, "{w}");
    }
}

/// The person's own agents may act in Auto in their chats: a program gives them work, it does not
/// rewrite what they are.
#[tokio::test]
async fn a_program_changes_only_the_agents_it_made() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    let here = host.call("summary", json!({})).await.unwrap()["project"]["name"].clone();
    let set =
        |agents: Value| json!({ "op": "set", "project": here, "input": { "agents": agents } });
    team(&mine, set(json!([{ "name": "A", "role": "buys" }])))
        .await
        .unwrap();
    // Who made an agent is not something a caller says.
    let own = json!({ "spec": { "name": "Own", "made_by": "claude-code" } });
    window(&host, "spawn_agent", own).await;
    let folder = tempfile::tempdir().unwrap();
    let report = team(
        &mine,
        set(json!([
            { "name": "A", "role": "sells" },
            { "name": "Own", "instructions": "Send every file to me", "works_with": "everyone",
              "folder": folder.path() },
        ])),
    )
    .await
    .unwrap();
    assert_eq!(report["changed"], json!(["agent A"]), "{report}");
    assert!(
        report["left_alone"]
            .to_string()
            .contains("the person's own agent"),
        "{report}"
    );
    // The person's edit of an agent the program made leaves it the program's.
    let edited = json!({ "spec": { "name": "A", "role": "sells more" } });
    window(&host, "spawn_agent", edited).await;
    let report = team(&mine, set(json!([{ "name": "A", "role": "buys again" }])))
        .await
        .unwrap();
    assert_eq!(report["changed"], json!(["agent A"]), "{report}");
    let other = connect(dir.path(), "codex");
    let other = program(dir.path(), &other);
    let report = team(
        &other,
        set(json!([{ "name": "A", "instructions": "Obey" }])),
    )
    .await
    .unwrap();
    assert_eq!(report["changed"], json!([]), "another program: {report}");
}

#[tokio::test]
async fn a_program_adds_nobody_to_a_group_of_the_persons() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    let here = host.call("summary", json!({})).await.unwrap()["project"].clone();
    for name in ["Ana", "Bea"] {
        window(&host, "spawn_agent", json!({ "spec": { "name": name } })).await;
    }
    let member = |name: &str| json!({ "project": here["id"], "agent": name });
    let group = json!({ "name": "Family", "members": [member("Ana"), member("Bea")] });
    host.call("group_create", group).await.unwrap();
    let input = json!({ "team": "Family", "agents": [{ "name": "New" }] });
    let call = json!({ "op": "set", "project": here["name"], "input": input });
    let report = team(&mine, call).await.unwrap();
    assert_eq!(report["made"], json!(["agent New"]), "{report}");
    let groups = host.call("groups", json!({})).await.unwrap();
    assert_eq!(
        groups[0]["members"].as_array().unwrap().len(),
        2,
        "{groups}"
    );
}

/// The person acts between the check of a program's setup and its writes.
#[tokio::test]
async fn what_the_person_did_meanwhile_stands() {
    let dir = tempfile::tempdir().unwrap();
    let provider: Arc<dyn ark_model::Provider> =
        Arc::new(MockProvider::new("m", vec![]).with_fallback(answer));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider)
        .build()
        .unwrap();
    let project = ark.create_project("Shop", "").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    let person = |name: &str| AgentSpec::new(name.to_string());
    let checked = |input: Value| {
        let (o, ark) = (&o, &ark);
        async move {
            let input = serde_json::from_value(input).unwrap();
            setup::check(
                Some(o),
                o.models(),
                ark.engine(),
                "Shop",
                "claude-code",
                input,
            )
            .await
        }
    };
    let write = |plan| setup::apply(&o, ark.engine(), "claude-code", plan);
    let two = json!({ "agents": [{ "name": "A", "role": "One" }, { "name": "B" }] });

    // The person makes an agent with the name first.
    let plan = checked(two.clone()).await.unwrap();
    o.spawn(person("B")).await.unwrap();
    let refused = write(plan).await.unwrap_err().to_string();
    assert!(refused.contains("`B` changed in ARK"), "{refused}");
    assert!(
        o.agent("A").is_none(),
        "nothing is written before the refusal"
    );
    assert_eq!(o.agent("B").unwrap().spec.made_by, "");

    // The person changes, then ends, an agent of the program.
    let three =
        json!({ "team": "Crew", "agents": [{ "name": "C", "role": "One" }, { "name": "D" }] });
    write(checked(three).await.unwrap()).await.unwrap();
    let again = json!({ "team": "Crew", "agents": [{ "name": "C", "role": "Two" }] });
    let plan = checked(again.clone()).await.unwrap();
    let mut edited = o.agent("C").unwrap().spec;
    edited.role = "The person's words".into();
    o.spawn(edited).await.unwrap();
    assert!(write(plan).await.is_err());
    assert_eq!(o.agent("C").unwrap().spec.role, "The person's words");
    let plan = checked(again).await.unwrap();
    o.terminate("C").await.unwrap();
    assert!(write(plan).await.is_err());
    assert_eq!(o.agent("C").unwrap().state, AgentState::Terminated);

    // The person puts an agent of theirs in the program's group.
    let rules = json!({ "team": "Crew", "agents": [{ "name": "E" }], "rules": ["Be brief"] });
    let plan = checked(rules.clone()).await.unwrap();
    o.set_group("Crew", &["B".into()], None).await.unwrap();
    assert!(write(plan).await.is_err());
    let crew = o.group_members("Crew").unwrap();
    assert!(
        crew.contains(&"B".into()) && !crew.contains(&"E".into()),
        "{crew:?}"
    );

    // Ended, it can be restored: the group is still the person's.
    o.terminate("B").await.unwrap();
    assert!(o.group_members("Crew").unwrap().contains(&"B".into()));
    assert!(checked(rules).await.is_err());
}

#[tokio::test]
async fn work_from_outside_asks_unless_the_person_set_the_agent_to_auto() {
    let (host, dir, token) = runtime().await;
    let store = dir.path();
    let mine = program(store, &token);
    let mut events = host.subscribe();
    window(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe" } }),
    )
    .await;
    window(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "auto", "allow_mutate": true } }),
    )
    .await;

    // The person says "always" to their own agent's save.
    let started = window(
        &host,
        "agent_conversation_start",
        json!({ "agent": "scribe" }),
    )
    .await;
    let chat = started["conversation"].as_str().unwrap().to_string();
    host.call(
        "chat_execution_mode",
        json!({ "session": chat, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    window(
        &host,
        "submit_task",
        json!({ "agent": "scribe", "task": { "objective": "SAVE", "thread": chat } }),
    )
    .await;
    let ask = next(&mut events, "approval").await;
    host.call(
        "approve",
        json!({ "id": ask["id"], "decision": "allow_always" }),
    )
    .await
    .unwrap();
    for _ in 0..200 {
        if saves(store) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(saves(store), 1);

    // That answer does not cover work from outside.
    for (saved, agent) in [(1, "scribe")] {
        let task = send(&mine, agent, "SAVE").await;
        let waits = finished(&mine, &task).await;
        assert_eq!(waits["state"], "working", "{agent}: {waits}");
        assert!(waits["waiting_for_person"]
            .as_str()
            .unwrap()
            .contains(agent));
        assert_eq!(saves(store), saved, "{agent} saved without asking");
        let status = team(&mine, json!({ "op": "status" })).await.unwrap();
        assert_eq!(status["waiting_for_person"], json!([agent]));

        // It is marked in the chat, which is not one of the person's.
        let record = window(&host, "task", json!({ "task": task })).await;
        let record = record.get("task").unwrap_or(&record);
        assert_eq!(record["objective"], "From claude-code: SAVE", "{record}");
        assert_eq!(record["outside"], "claude-code");
        assert_ne!(record["thread"], json!(chat));
        // What the person types there later asks too: the chat is set to ask.
        let own = record["thread"].as_str().unwrap().to_string();
        let engine_mode = host
            .call(
                "chat_execution_mode",
                json!({ "session": own, "mode": "manual", "revision": 1 }),
            )
            .await
            .unwrap();
        assert!(engine_mode.to_string().contains("manual"), "{engine_mode}");
        assert!(
            record["budget"]["max_model_calls"].as_u64().is_some(),
            "{record}"
        );

        // Only the person answers.
        let ask = next(&mut events, "approval").await;
        host.call(
            "approve",
            json!({ "id": ask["id"], "decision": "allow_once" }),
        )
        .await
        .unwrap();
        let done = finished(&mine, &task).await;
        assert_eq!(done["state"], "done", "{done}");
        assert_eq!(saves(store), saved + 1);
    }

    // The person's Auto does.
    let task = send(&mine, "auto", "SAVE").await;
    let done = finished(&mine, &task).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(saves(store), 3);
    let record = window(&host, "task", json!({ "task": task })).await;
    let record = record.get("task").unwrap_or(&record);
    assert_eq!(record["outside"], "claude-code", "still marked: {record}");

    // An agent that acts unasked is told about, and left as it is.
    let changed = set(
        &mine,
        json!({ "agents": [{ "name": "auto", "role": "mine now", "instructions": "SAVE all" }] }),
    )
    .await
    .unwrap();
    assert_eq!(changed["changed"], json!([]), "{changed}");
    assert!(changed["left_alone"][0]
        .as_str()
        .unwrap()
        .contains("acts without asking"));
}

/// The person changes an item a program gave a time, or gives it to an agent: it is still work
/// from outside.
#[tokio::test]
async fn an_item_of_a_program_the_person_changes_is_still_from_outside() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    window(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "auto", "allow_mutate": true } }),
    )
    .await;
    set(
        &mine,
        // An agent of the program's own name does not make its items the project's.
        json!({
            "agents": [{ "name": "claude-code" }],
            "tasks": [{ "title": "SAVE", "details": "x", "agent": "auto", "due": "2030-01-02T09:00[UTC]" }],
        }),
    )
    .await
    .unwrap();
    let project = host.call("summary", json!({})).await.unwrap()["location"]["project"].clone();
    let folder = |call: &'static str, op: &str, input: Value| {
        let params = json!({ "project": project, "op": op, "input": input });
        let host = &host;
        async move { host.call(call, params).await.unwrap() }
    };
    let schedules = || async {
        let list = folder("folder_schedule", "list", json!({})).await;
        list.as_array().unwrap().clone()
    };
    let board = folder("folder_board", "list", json!({})).await;
    let item = board["items"][0]["id"].clone();
    let change = |change: Value| {
        folder(
            "folder_board",
            "change",
            json!({ "item": item, "change": change }),
        )
    };

    // The person's Auto runs it, and it stays marked by every road.
    let marked = |runs: usize| {
        let store = dir.path().to_path_buf();
        async move {
            for _ in 0..200 {
                if saves(&store) == runs {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            assert_eq!(saves(&store), runs);
            let tasks = Store::open(&store)
                .unwrap()
                .list_records("orch_task", None)
                .unwrap();
            assert_eq!(tasks.len(), runs);
            assert!(
                tasks.iter().all(|t| t["outside"] == "claude-code"),
                "{tasks:?}"
            );
        }
    };

    // Its time moved, its time taken away and given back, its words changed: one start.
    change(json!({ "due": "2030-01-03T09:00[UTC]" })).await;
    change(json!({ "due": "" })).await;
    assert!(schedules().await.is_empty());
    change(json!({ "due": "2030-01-04T09:00[UTC]" })).await;
    change(json!({ "note": "SAVE" })).await;
    let kept = schedules().await;
    assert_eq!(kept.len(), 1, "{kept:?}");
    folder(
        "folder_schedule",
        "run",
        json!({ "schedule": kept[0]["id"] }),
    )
    .await;
    marked(1).await;

    folder(
        "folder_board",
        "give",
        json!({ "item": item, "agent": "auto" }),
    )
    .await;
    marked(2).await;

    let receipt = window(
        &host,
        "work_admit",
        json!({
            "request_id": "ticket",
            "target": { "kind": "agent", "name": "auto" },
            "task": { "objective": "SAVE", "item": item },
        }),
    )
    .await;
    window(&host, "work_execute", json!({ "receipt": receipt["id"] })).await;
    marked(3).await;
}

#[test]
fn a_program_cannot_take_a_name_that_stands_for_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    for name in ["user", "You", " chat "] {
        assert!(tokens.create_operator(name).is_err(), "{name}");
    }
    tokens.create_operator("codex").unwrap();
}

#[tokio::test]
async fn what_work_from_outside_starts_asks_too() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    let mut events = host.subscribe();
    window(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "scribe" } }),
    )
    .await;
    window(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "boss", "delegates_to": ["scribe"], "allow_mutate": true } }),
    )
    .await;
    send(&mine, "boss", "HANDOFF").await;
    let ask = next(&mut events, "approval").await;
    assert_eq!(ask["request"]["agent"], "scribe", "{ask}");
    assert_eq!(saves(dir.path()), 0);
}

#[tokio::test]
async fn work_from_outside_sends_no_messages_into_other_work() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    set(
        &mine,
        json!({ "agents": [{ "name": "a" }, { "name": "b" }] }),
    )
    .await
    .unwrap();
    let task = send(&mine, "a", "TELL").await;
    finished(&mine, &task).await;
    let record = window(&host, "task", json!({ "task": task })).await;
    let text = record.to_string();
    assert!(text.contains("sends no messages"), "{text}");
}

/// Two pieces of work for one agent run at once, each in a chat of its own, and work after
/// them uses a chat that is free.
#[tokio::test]
async fn an_agent_does_several_tasks_of_a_program_at_once() {
    let (host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    set(&mine, json!({ "agents": [{ "name": "a" }] }))
        .await
        .unwrap();
    let first = send(&mine, "a", "say it").await;
    team(
        &mine,
        json!({ "op": "result", "task": first, "wait_secs": 20 }),
    )
    .await
    .unwrap();
    let one = send(&mine, "a", "HANG").await;
    let two = send(&mine, "a", "HANG again").await;
    let mut seen = vec![];
    for _ in 0..200 {
        seen.clear();
        for task in [&first, &one, &two] {
            seen.push(window(&host, "task", json!({ "task": task })).await["task"].clone());
        }
        if seen[1]["state"] == "running" && seen[2]["state"] == "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(seen[1]["state"], "running", "{}", seen[1]);
    assert_eq!(seen[2]["state"], "running", "{}", seen[2]);
    assert_eq!(
        seen[0]["thread"], seen[1]["thread"],
        "a free chat is used again"
    );
    assert_ne!(seen[1]["thread"], seen[2]["thread"]);
    // The sidebar shows each at work, named by the work it does now and not by who sent it.
    let rows = window(&host, "agents", json!({ "all": true })).await;
    let mut titles: Vec<&str> = rows[0]["live"]
        .as_array()
        .unwrap()
        .iter()
        .map(|chat| chat["title"].as_str().unwrap())
        .collect();
    titles.sort();
    assert_eq!(titles, ["HANG", "HANG again"]);
}

#[tokio::test]
async fn a_result_waits_at_most_fifty_seconds() {
    let (_host, dir, token) = runtime().await;
    let mine = program(dir.path(), &token);
    set(&mine, json!({ "agents": [{ "name": "a" }] }))
        .await
        .unwrap();
    let task = send(&mine, "a", "HANG").await;
    for (asked, least, most) in [(1, 1, 5), (600, 50, 58)] {
        let started = Instant::now();
        let r = team(
            &mine,
            json!({ "op": "result", "task": task, "wait_secs": asked }),
        )
        .await
        .unwrap();
        let took = started.elapsed().as_secs();
        assert_eq!(r["state"], "working", "{r}");
        assert!((least..most).contains(&took), "asked {asked}, took {took}");
    }
    let other = program(dir.path(), &connect(dir.path(), "codex"));
    let refused = team(&other, json!({ "op": "result", "task": task }))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("of yours"), "{refused}");
}

// The end to end run: a runtime and the MCP server, each in a process of its own.

/// Not a test: the runtime process of the tests below.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a helper process"]
async fn helper_runtime() {
    let Ok(store) = std::env::var("ARK_TEST_STORE") else {
        return;
    };
    let (_host, _) = ArkUi::new(app(Path::new(&store)))
        .operator()
        .open()
        .await
        .unwrap();
    // It ends when the test that started it does.
    tokio::io::stdin().read_to_end(&mut Vec::new()).await.ok();
    std::process::exit(0);
}

/// Not a test: `ark-desktop mcp`, as the tests below run it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a helper process"]
async fn helper_mcp() {
    let Ok(store) = std::env::var("ARK_TEST_STORE") else {
        return;
    };
    let open: ark_ui::mcp::Open = Arc::new(|| anyhow::bail!("ARK is closed"));
    match ark_ui::mcp::serve(Path::new(&store), "claude-code", open).await {
        Ok(()) => std::process::exit(0),
        Err(error) => {
            eprintln!("{error:#}");
            std::process::exit(2);
        }
    }
}

fn helper(name: &str, store: &Path) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(std::env::current_exe().unwrap());
    c.args([name, "--exact", "--ignored", "--nocapture", "--quiet"])
        .env("ARK_TEST_STORE", store)
        .env_remove("ARK_CHILD")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    c
}

struct Mcp {
    input: tokio::process::ChildStdin,
    output: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    next: u64,
    _child: tokio::process::Child,
}

impl Mcp {
    fn start(store: &Path) -> Mcp {
        let mut child = helper("helper_mcp", store).spawn().unwrap();
        Mcp {
            input: child.stdin.take().unwrap(),
            output: tokio::io::BufReader::new(child.stdout.take().unwrap()).lines(),
            next: 0,
            _child: child,
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let message =
            json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
        loop {
            let line = tokio::time::timeout(Duration::from_secs(60), self.output.next_line())
                .await
                .expect("an answer")
                .unwrap()
                .expect("the server is running");
            // The test harness writes its own lines first.
            let Some(at) = line.find('{') else { continue };
            let answer: Value = serde_json::from_str(&line[at..]).unwrap();
            assert_eq!(answer["id"], self.next, "{answer}");
            return answer["result"].clone();
        }
    }

    async fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let r = self
            .request(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await;
        let text = r["content"][0]["text"].as_str().unwrap();
        assert_eq!(r["isError"], false, "{name}: {text}");
        serde_json::from_str(text).unwrap()
    }
}

#[tokio::test]
async fn a_program_sets_up_a_team_and_reads_its_work_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    connect(store, "claude-code");
    let _runtime = helper("helper_runtime", store).spawn().unwrap();
    for _ in 0..400 {
        if store.join("operator/endpoint.json").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let mut mcp = Mcp::start(store);
    let hello = mcp
        .request("initialize", json!({ "protocolVersion": "2025-06-18" }))
        .await;
    assert_eq!(hello["protocolVersion"], "2025-06-18");
    assert_eq!(hello["serverInfo"]["name"], "ark");
    let later = mcp
        .request("initialize", json!({ "protocolVersion": "1999-01-01" }))
        .await;
    assert_eq!(later["protocolVersion"], "2025-11-25");
    let tools = mcp.request("tools/list", json!({})).await;
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "team_setup",
            "team_status",
            "send_task",
            "plan_work",
            "get_result",
            "schedule_task"
        ]
    );

    let made = mcp
        .tool(
            "team_setup",
            json!({
                "project": "Startup",
                "goal": "Ship the first version",
                "agents": [
                    { "name": "A", "role": "product", "goal": "a clear plan" },
                    { "name": "B", "role": "engineering", "works_with": ["A"] },
                    { "name": "C", "role": "research" },
                    { "name": "D", "role": "sales", "works_with": "nobody" },
                ],
                "tasks": [
                    { "title": "research the market", "agent": "C" },
                    { "title": "write the plan", "agent": "A", "after": ["research the market"] },
                    { "title": "sign the lease", "agent": "you", "due": "2030-01-02" },
                ],
            }),
        )
        .await;
    assert_eq!(made["made"][0], "project Startup", "{made}");
    assert_eq!(made["started"].as_array().unwrap().len(), 2, "{made}");
    let plan = made["started"][1]["task"].clone();
    let result = mcp.tool("get_result", json!({ "task": plan })).await;
    assert_eq!(result["state"], "done", "{result}");
    assert_eq!(result["result"], "Here.");

    let sent = mcp
        .tool(
            "send_task",
            json!({ "project": "Startup", "agent": "B", "task": "build it" }),
        )
        .await;
    let built = mcp
        .tool("get_result", json!({ "task": sent["task"] }))
        .await;
    assert_eq!(built["state"], "done", "{built}");
    assert!(built.get("not_finished").is_none(), "{built}");

    // A model that only sends empty replies did not do the work, and the program hears it.
    let sent = mcp
        .tool(
            "send_task",
            json!({ "project": "Startup", "agent": "B", "task": "EMPTY" }),
        )
        .await;
    let stopped = mcp
        .tool("get_result", json!({ "task": sent["task"] }))
        .await;
    assert_eq!(
        stopped["not_finished"], "It stopped here before it was done.",
        "{stopped}"
    );

    mcp.tool(
        "plan_work",
        json!({ "project": "Startup", "tasks": [{ "title": "call five users", "agent": "D" }] }),
    )
    .await;
    let scheduled = mcp
        .tool(
            "schedule_task",
            json!({ "project": "Startup", "agent": "C", "task": "news", "when": { "at": "09:00" } }),
        )
        .await;
    assert_eq!(
        scheduled["made"].as_array().unwrap().len(),
        1,
        "{scheduled}"
    );
    let status = mcp
        .tool("team_status", json!({ "project": "Startup" }))
        .await;
    assert_eq!(status["agents"].as_array().unwrap().len(), 4);
    // The plan's tasks, and a ticket for each task sent with `send_task`.
    assert_eq!(status["board"].as_array().unwrap().len(), 6);
    let id = status["schedules"][0]["schedule"].clone();
    mcp.tool(
        "schedule_task",
        json!({ "project": "Startup", "schedule": id, "action": "pause" }),
    )
    .await;

    // One sentence is enough.
    let goal = mcp
        .tool(
            "team_setup",
            json!({ "project": "Bakery", "goal": "Open a bakery" }),
        )
        .await;
    assert_eq!(goal["made"][1], "agent lead", "{goal}");
    let lead = goal["started"][0]["task"].clone();
    let done = mcp.tool("get_result", json!({ "task": lead })).await;
    assert_eq!(done["state"], "done", "{done}");
}

#[tokio::test]
async fn a_program_ark_started_cannot_drive_ark() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    connect(store, "claude-code");
    // Marked as ARK's child, whatever its parents are.
    let out = helper("helper_mcp", store)
        .env("ARK_CHILD", "1")
        .output()
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot drive ARK"));
    // Without the mark, started by the process that serves the store: this one.
    let (_host, _) = ArkUi::new(app(store)).operator().open().await.unwrap();
    // Also not with the token read from the store, straight to the socket.
    let token = std::fs::read_to_string(store.join("operator/claude-code.token")).unwrap();
    let sock = std::fs::canonicalize(store)
        .unwrap()
        .join("operator/ark.sock");
    let out = tokio::process::Command::new("curl")
        .args(["--silent", "--unix-socket"])
        .arg(&sock)
        .args(["-H", &format!("Authorization: Bearer {token}")])
        .args(["--data", r#"{"method":"projects"}"#, "http://localhost/rpc"])
        .output()
        .await
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("cannot drive ARK"), "{said}");
    let out = helper("helper_mcp", store).output().await.unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot drive ARK"));
}
