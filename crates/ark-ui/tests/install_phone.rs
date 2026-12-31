//! A yes to Install from a phone installs on this computer, and the phone is told how it ended.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_connect::{Catalog, Connections, MemorySecrets};
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Provider, ToolCall, Usage};
use ark_sdk::prelude::ark_proc::{Processes, Shell};
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::remote::Client;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// An install's end is announced to the whole process (one computer): the tests take turns.
static ONE_COMPUTER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A computer with a `brew` and no `bun`, served to a phone with its own credential.
async fn computer(dir: &Path, brew: &str) -> (Arc<Host>, Client, u16) {
    let start = json!({ "command": "bun run dev" });
    computer_asking(dir, brew, "process.start", start).await
}

/// The same computer, with an agent that calls `tool` with `input`.
async fn computer_asking(
    dir: &Path,
    brew: &str,
    tool: &'static str,
    input: Value,
) -> (Arc<Host>, Client, u16) {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = format!("#!/bin/sh\nB='{}'\n{brew}\n", bin.display());
    std::fs::write(bin.join("brew"), script).unwrap();
    let run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(bin.join("brew"), run).unwrap();
    let shell = Shell::fixed("/bin/sh", vec![("PATH".into(), bin.into())]);
    let processes = Processes::with_shell(dir.join("processes"), shell).unwrap();
    let mut catalog = Catalog::builtin();
    for p in &mut catalog.providers {
        p.oauth.client_id = "test".into();
        p.oauth.client_id_env = None;
    }
    let conns = Connections::open(dir, catalog, Arc::new(MemorySecrets::default()));
    let model: Arc<dyn Provider> =
        Arc::new(MockProvider::new("m", vec![]).with_fallback(move |req| {
            let ran = req.messages.iter().any(|m| m.tool_call_id.is_some());
            let call = ToolCall {
                id: "c0".into(),
                name: tool.into(),
                arguments: input.clone(),
            };
            Completion {
                content: if ran { "done".into() } else { String::new() },
                tool_calls: if ran { vec![] } else { vec![call] },
                usage: Usage::default(),
            }
        }));
    let ark = Ark::builder()
        .store_root(dir)
        .processes_with(processes)
        .connections_with(conns.clone())
        .profile(
            AgentProfile::builder()
                .core_actions(["process.start"])
                .build(),
        )
        .provider(model)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let app = App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(Orchestrator::builder(ark, project)
            .approvals(gate)
            .build()?)
    });
    let tokens = Tokens::in_store(dir);
    let token = tokens.create("phone").unwrap();
    let (host, served) = ArkUi::new(app)
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    host.call("switch_project", json!({ "name": "site" }))
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", served.port);
    (host, Client::new(&url, &token), served.port)
}

async fn project_call(host: &Arc<Host>, operation: &str, input: Value) -> Value {
    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    let params = json!({
        "ref": { "location": location, "kind": "project", "id": "" },
        "operation": { "kind": operation, "input": input },
    });
    host.call("resource", params).await.unwrap()
}

/// A chat of a new agent that asks before every change.
async fn chat(host: &Arc<Host>) -> String {
    let tools = ["process.*", "acquire_capability"];
    let spec = json!({ "spec": { "name": "dev", "tools": tools } });
    project_call(host, "spawn_agent", spec).await;
    let input = json!({ "agent": "dev" });
    let started = project_call(host, "agent_conversation_start", input).await;
    let chat = started["conversation"].as_str().unwrap().to_string();
    let mode = json!({ "session": chat, "mode": "manual", "revision": 0 });
    host.call("chat_execution_mode", mode).await.unwrap();
    chat
}

/// The first of what the phone reads with `method` at `list` that `wanted` takes.
async fn seen(phone: &Client, method: &str, list: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let read = phone.call(method, json!({})).await.unwrap();
        if let Some(found) = read[list]
            .as_array()
            .and_then(|l| l.iter().find(|v| wanted(v)))
        {
            return found.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never on the phone: {method}");
}

async fn yes(phone: &Client, id: &Value) -> Result<Value, String> {
    let answer = json!({ "id": id, "decision": "allow_once" });
    phone
        .call("approve", answer)
        .await
        .map_err(|e| e.to_string())
}

fn question(item: &Value) -> bool {
    item["kind"] == "question"
}

async fn task_waiting_on_install(host: &Arc<Host>, phone: &Client) -> Value {
    let chat = chat(host).await;
    let task = json!({ "agent": "dev", "task": { "objective": "run it", "thread": chat } });
    project_call(host, "submit_task", task).await;
    let install = seen(phone, "attention_all", "items", |i| {
        question(i) && i["id"].as_str().is_some_and(|id| id.ends_with(":install"))
    })
    .await;
    assert!(
        install["title"].as_str().unwrap().contains("Bun"),
        "{install}"
    );
    install
}

async fn outcome(phone: &Client, started: &Value) -> Value {
    let watch = json!({ "watch": started["watch"] });
    phone.call("install_outcome", watch).await.unwrap()
}

#[tokio::test]
async fn a_yes_from_the_phone_installs_once_and_the_start_is_asked_next() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let brew = "echo x >> \"$B/runs\"\n/bin/sleep 1\nprintf '#!/bin/sh\\n' > \"$B/bun\"\n/bin/chmod +x \"$B/bun\"";
    let (host, phone, _) = computer(dir.path(), brew).await;
    let install = task_waiting_on_install(&host, &phone).await;

    let started = yes(&phone, &install["id"]).await.unwrap();
    assert!(started["installing"]
        .as_str()
        .unwrap()
        .starts_with("Installing Bun on "));
    let again = yes(&phone, &install["id"]).await.unwrap_err();
    assert!(again.contains("no longer pending"), "{again}");

    let ended = outcome(&phone, &started).await;
    assert_eq!(ended["ok"], true, "{ended}");
    let runs = std::fs::read_to_string(dir.path().join("bin/runs")).unwrap();
    assert_eq!(runs.lines().count(), 1);
    seen(&phone, "attention_all", "items", |i| {
        question(i) && !i["id"].as_str().is_some_and(|id| id.ends_with(":install"))
    })
    .await;
}

#[tokio::test]
async fn a_failed_install_says_why_and_nothing_starts() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (host, phone, _) = computer(dir.path(), "echo no space left; exit 1").await;
    let install = task_waiting_on_install(&host, &phone).await;

    let started = yes(&phone, &install["id"]).await.unwrap();
    let ended = outcome(&phone, &started).await;
    assert_eq!(ended["ok"], false, "{ended}");
    let why = ended["said"].as_str().unwrap();
    assert!(why.contains("no space left"), "{why}");
}

#[tokio::test]
async fn a_chats_own_card_answered_from_the_phone_says_how_it_ended() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (host, phone, _) = computer(dir.path(), "exit 1").await;
    let chat = chat(&host).await;
    let send = json!({ "session": chat, "text": "run it" });
    host.call("chat_send", send).await.unwrap();
    let card = seen(&phone, "hello", "approvals", |_| true).await;

    let started = yes(&phone, &card["id"]).await.unwrap();
    assert!(started["installing"].is_string(), "{card} {started}");
    assert_eq!(outcome(&phone, &started).await["ok"], false);
}

/// One request of the paired iPhone app: the JSON it gets back.
async fn app_asks(port: u16, token: &str, method: &str, path: &str, body: &str) -> Value {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: runtime.example\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{out}");
    serde_json::from_str(body).unwrap()
}

/// The paired app says yes to the first thing that waits: the receipt it gets.
async fn app_says_yes(dir: &Path, port: u16) -> Value {
    let paired = Tokens::in_store(dir)
        .issue_external_client("phone", "iPhone", "iphone", Duration::from_secs(3600))
        .unwrap();
    let token = paired.token.as_str();
    let hello = app_asks(port, token, "GET", "/client/v1/hello", "").await;
    let home = app_asks(port, token, "GET", "/client/v1/home", "").await;
    let input = json!({ "choiceId": "allow_once" });
    let mutation = json!({
        "epoch": hello["mutationEpoch"], "counter": hello["nextMutationCounter"],
        "operation": "attention.answer", "target": home["attention"][0]["id"],
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    });
    let path = "/client/v1/mutations";
    app_asks(port, token, "POST", path, &mutation.to_string()).await
}

#[tokio::test]
async fn the_iphone_app_says_yes_and_reads_that_it_installs() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let brew = "printf '#!/bin/sh\\n' > \"$B/bun\"\n/bin/chmod +x \"$B/bun\"";
    let (host, phone, port) = computer(dir.path(), brew).await;
    task_waiting_on_install(&host, &phone).await;
    let receipt = app_says_yes(dir.path(), port).await;
    assert_eq!(receipt["status"], "completed", "{receipt}");
    let shown = receipt["display"].as_str().unwrap();
    assert!(shown.starts_with("Installing Bun on "), "{receipt}");
}

#[tokio::test]
async fn the_iphone_app_is_told_where_to_press_connect() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let need = json!({ "need": "mail" });
    let (host, phone, port) =
        computer_asking(dir.path(), "exit 1", "acquire_capability", need).await;
    let chat = chat(&host).await;
    let task = json!({ "agent": "dev", "task": { "objective": "mail it", "thread": chat } });
    project_call(&host, "submit_task", task).await;
    seen(&phone, "attention_all", "items", question).await;

    let receipt = app_says_yes(dir.path(), port).await;
    assert_eq!(receipt["status"], "refused", "{receipt}");
    let shown = receipt["display"].as_str().unwrap();
    assert!(shown.contains("press Connect in ARK on "), "{receipt}");
}

#[tokio::test]
async fn stop_during_an_install_says_it_ended_and_hides_nothing_after() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (host, phone, _) = computer(dir.path(), "/bin/sleep 30").await;
    let install = task_waiting_on_install(&host, &phone).await;

    let started = yes(&phone, &install["id"]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    project_call(&host, "cancel_task", json!({ "task": install["task"] })).await;

    let ended = tokio::time::timeout(Duration::from_secs(10), outcome(&phone, &started))
        .await
        .expect("the end was never sent");
    assert_eq!(ended["ok"], false, "{ended}");
    assert!(
        ended["said"].as_str().unwrap().contains("stopped"),
        "{ended}"
    );
}

#[tokio::test]
async fn a_failed_install_waits_on_the_phone_to_be_tried_again() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let brew = "if [ -f \"$B/tried\" ]; then printf '#!/bin/sh\\n' > \"$B/bun\"; /bin/chmod +x \"$B/bun\"; else echo x > \"$B/tried\"; echo no space left; exit 1; fi";
    let (host, phone, _) = computer(dir.path(), brew).await;
    let install = task_waiting_on_install(&host, &phone).await;

    let started = yes(&phone, &install["id"]).await.unwrap();
    assert_eq!(outcome(&phone, &started).await["ok"], false);
    let again = seen(&phone, "attention_all", "items", |i| {
        question(i)
            && i["title"]
                .as_str()
                .is_some_and(|t| t.contains("no space left"))
    })
    .await;
    assert!(
        again["id"].as_str().unwrap().ends_with(":install"),
        "{again}"
    );
    assert_eq!(again["choices"][0]["label"], "Try again", "{again}");

    let started = yes(&phone, &again["id"]).await.unwrap();
    assert_eq!(outcome(&phone, &started).await["ok"], true);
}

/// An agent's own request to install, after it failed: the card asked again, as the phone reads it.
async fn asked_again_after_a_failure(host: &Arc<Host>, phone: &Client) -> Value {
    let install = task_waiting_on_install(host, phone).await;
    let started = yes(phone, &install["id"]).await.unwrap();
    assert_eq!(outcome(phone, &started).await["ok"], false);
    seen(phone, "attention_all", "items", |i| {
        question(i)
            && i["title"]
                .as_str()
                .is_some_and(|t| t.contains("no space left"))
    })
    .await
}

#[tokio::test]
async fn an_agents_failed_install_can_be_tried_again() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let brew = "if [ -f \"$B/tried\" ]; then printf '#!/bin/sh\\n' > \"$B/bun\"; /bin/chmod +x \"$B/bun\"; else echo x > \"$B/tried\"; echo no space left; exit 1; fi";
    let need = json!({ "need": "bun" });
    let (host, phone, _) = computer_asking(dir.path(), brew, "acquire_capability", need).await;
    let again = asked_again_after_a_failure(&host, &phone).await;
    assert_eq!(again["choices"][0]["label"], "Try again", "{again}");

    let started = yes(&phone, &again["id"]).await.unwrap();
    assert_eq!(outcome(&phone, &started).await["ok"], true);
}

#[tokio::test]
async fn an_agents_failed_install_can_be_left() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let brew = "echo no space left; exit 1";
    let need = json!({ "need": "bun" });
    let (host, phone, _) = computer_asking(dir.path(), brew, "acquire_capability", need).await;
    let again = asked_again_after_a_failure(&host, &phone).await;

    let no = json!({ "id": again["id"], "decision": "deny" });
    phone.call("approve", no).await.unwrap();
    for _ in 0..200 {
        let read = phone.call("attention_all", json!({})).await.unwrap();
        if !read["items"].as_array().unwrap().iter().any(question) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the card stays");
}

#[tokio::test]
async fn the_computer_this_one_joined_can_ask_how_an_install_ended() {
    let _turn = ONE_COMPUTER.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (_host, _, port) = computer(dir.path(), "exit 1").await;
    let token = Tokens::in_store(dir.path()).create_hub("hub").unwrap();
    let hub = Client::new(&format!("http://127.0.0.1:{port}"), &token);
    let said = hub.call("install_outcome", json!({ "watch": 0 })).await;
    let said = said.unwrap_err().to_string();
    assert!(said.contains("nothing is installing"), "{said}");
}
