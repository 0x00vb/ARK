//! A computer that dials out to the runtime it joined (ADR 0138), two runtimes in one process:
//! the hub serves with saved tokens and offers Computers; the computer serves with its own
//! tokens, joins with a code, and dials. The hub then reaches it as a link.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_connect::MemorySecrets;
use ark_sdk::prelude::ark_model::MockProvider;
use ark_sdk::prelude::*;
use ark_ui::access::{CredentialScope, Tokens};
use ark_ui::computers::ComputerSetup;
use ark_ui::remote::Client;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};

fn app(dir: &Path) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(MockProvider::new("m", vec![]).with_fallback(
            |_| ark_sdk::prelude::ark_model::Completion {
                content: "Answered on the laptop.".into(),
                tool_calls: vec![],
                usage: ark_sdk::prelude::ark_model::Usage::default(),
            },
        )))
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

struct Contract;

impl ark_reach::ServeContract for Contract {
    fn name(&self) -> &str {
        "test-app"
    }
    fn serve_args(&self, socket: &str) -> Vec<String> {
        vec![
            "--serve".into(),
            format!("unix:{socket}"),
            "--tokens".into(),
        ]
    }
    fn token_args(&self, token: &str) -> Vec<String> {
        vec!["token".into(), "create".into(), token.into()]
    }
    fn revoke_args(&self, token: &str) -> Vec<String> {
        vec!["token".into(), "revoke".into(), token.into()]
    }
    fn version_args(&self) -> Vec<String> {
        vec!["--version".into()]
    }
}

fn setup() -> ComputerSetup {
    ComputerSetup {
        contract: Arc::new(Contract),
        build: Arc::new(|_| anyhow::bail!("no builds in this test")),
        secrets: Arc::new(MemorySecrets::default()),
        ssh_config: None,
    }
}

struct Hub {
    host: Arc<Host>,
    url: String,
    owner: Client,
}

async fn hub(dir: &Path) -> Hub {
    let tokens = Tokens::in_store(dir);
    let owner = tokens.create("owner").unwrap();
    let (host, served) = ArkUi::new(app(dir))
        .computers(setup())
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", served.port);
    Hub {
        host,
        owner: Client::new(&url, &owner),
        url,
    }
}

async fn computer(dir: &Path) -> Arc<Host> {
    computer_at(dir).await.0
}

/// A computer and the address it serves at.
async fn computer_at(dir: &Path) -> (Arc<Host>, String) {
    let (host, served) = ArkUi::new(app(dir))
        .access(Access::Tokens(Tokens::in_store(dir)))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    (host, format!("http://127.0.0.1:{}", served.port))
}

/// The token the hub keeps for the computer it calls `name`.
fn hub_token(hub: &Hub, name: &str) -> String {
    hub.host.links().page(name).unwrap().1
}

async fn invite(hub: &Hub) -> String {
    let v = hub.owner.call("computer_invite", json!({})).await.unwrap();
    v["code"].as_str().unwrap().to_string()
}

async fn computers(hub: &Hub) -> Vec<Value> {
    let v = hub.owner.call("computers", json!({})).await.unwrap();
    v["computers"].as_array().cloned().unwrap_or_default()
}

/// Wait until `check` holds, for up to `secs` seconds.
async fn until(secs: u64, mut check: impl AsyncFnMut() -> bool) -> bool {
    for _ in 0..secs * 4 {
        if check().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_dials_out_and_the_hub_calls_it() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let laptop = computer(b.path()).await;
    let v = hub.owner.call("computers", json!({})).await.unwrap();
    assert_eq!(
        v["can_invite"], true,
        "a runtime serving with tokens takes dial-outs"
    );

    let code = invite(&hub).await;
    let m = ark_ui::dial::join(b.path(), &hub.url, &code, "macbook")
        .await
        .unwrap();
    assert!(!m.credential.is_empty() && !m.removed);
    let listed = computers(&hub).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["name"], "macbook");
    assert_eq!(listed[0]["dial"], true);

    // The computer's own serving process picks the membership up and dials.
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("macbook")
            == Some(ark_interact::links::State::Ok))
        .await,
        "the hub reaches the computer through its dial: {:?}",
        links.shown()
    );
    // What answered is the computer's own runtime.
    let hello = laptop.call("hello", json!({})).await.unwrap();
    let there = hello["runtime"].as_str().unwrap().to_string();
    assert!(
        until(10, async || links.runtime_id("macbook").as_deref()
            == Some(there.as_str()))
        .await,
        "the link's hello came from the computer"
    );
    // The token the computer gave the hub is not in any answer the hub gives.
    let shown =
        serde_json::to_string(&hub.owner.call("computers", json!({})).await.unwrap()).unwrap();
    assert!(!shown.contains(&m.credential));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_credential_reaches_only_the_dial() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let code = invite(&hub).await;
    let m = ark_ui::dial::join(b.path(), &hub.url, &code, "macbook")
        .await
        .unwrap();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let routes: &[(&str, &str, Value)] = &[
        ("POST", "/rpc", json!({ "method": "hello", "params": {} })),
        (
            "POST",
            "/rpc",
            json!({ "method": "computers", "params": {} }),
        ),
        ("GET", "/events", Value::Null),
        ("GET", "/waiting", Value::Null),
        ("GET", "/client/v1/hello", Value::Null),
        ("GET", "/client/v1/agents", Value::Null),
        ("GET", "/client/v1/chats", Value::Null),
        ("GET", "/client/v1/home", Value::Null),
        ("GET", "/client/v1/projects", Value::Null),
        ("GET", "/client/v1/computers", Value::Null),
        ("GET", "/client/v1/events", Value::Null),
        ("GET", "/client/v1/session", Value::Null),
        ("POST", "/client/v1/mutations", json!({})),
        ("POST", "/client/v1/push", json!({})),
    ];
    for (method, path, body) in routes {
        let req = match *method {
            "GET" => http.get(format!("{}{path}", hub.url)),
            _ => http.post(format!("{}{path}", hub.url)).json(body),
        };
        let res = req.bearer_auth(&m.credential).send().await.unwrap();
        let status = res.status().as_u16();
        assert!(
            matches!(status, 401 | 403 | 404 | 405),
            "{method} {path} answered {status} to a computer credential"
        );
    }
    // The sign-in page's question is open to anyone; it says the credential signs nothing in.
    let v: Value = http
        .get(format!("{}/session", hub.url))
        .bearer_auth(&m.credential)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["signed_in"], false);
    // Over the dial route without the WebSocket upgrade: refused, not served.
    let res = http
        .get(format!("{}{}", hub.url, ark_ui::dial::PATH))
        .bearer_auth(&m.credential)
        .header("ark-dial", ark_ui::dial::VERSION)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    // An owner token is not a computer credential either.
    let res = http
        .get(format!("{}{}", hub.url, ark_ui::dial::PATH))
        .bearer_auth("ark_not-a-computer")
        .header("ark-dial", ark_ui::dial::VERSION)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_works_once_and_wrong_codes_end_open_ones() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let hub = hub(dirs[0].path()).await;
    let code = invite(&hub).await;
    ark_ui::dial::join(dirs[1].path(), &hub.url, &code, "one")
        .await
        .unwrap();
    let again = ark_ui::dial::join(dirs[2].path(), &hub.url, &code, "two").await;
    assert!(again.is_err(), "a used code does not work twice");
    assert!(
        Tokens::in_store(dirs[2].path()).list().unwrap().is_empty(),
        "a failed join leaves no token behind"
    );
    let open = invite(&hub).await;
    for _ in 0..5 {
        let _ = ark_ui::dial::join(dirs[2].path(), &hub.url, "ZZZZ-ZZZZ", "two").await;
    }
    assert!(
        ark_ui::dial::join(dirs[2].path(), &hub.url, &open, "two")
            .await
            .is_err(),
        "five wrong codes end every open code"
    );
    assert_eq!(computers(&hub).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_computer_revokes_the_hubs_token_there() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let hub = hub(dirs[0].path()).await;

    // Online: the hub signs itself out there before it forgets the computer.
    let _laptop = computer(dirs[1].path()).await;
    let code = invite(&hub).await;
    let m = ark_ui::dial::join(dirs[1].path(), &hub.url, &code, "laptop")
        .await
        .unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("laptop")
            == Some(ark_interact::links::State::Ok))
        .await
    );
    hub.owner
        .call("computer_remove", json!({ "name": "laptop" }))
        .await
        .unwrap();
    let kept = ark_ui::dial::membership(dirs[1].path()).unwrap();
    assert!(kept.removed, "the computer knows it was removed");
    assert!(
        !Tokens::in_store(dirs[1].path())
            .list()
            .unwrap()
            .iter()
            .any(|t| t.name == m.token_name),
        "the hub's token there is revoked"
    );
    assert!(links.state("laptop").is_none());

    // Offline: removed while it did not answer, it signs the hub out at its next dial.
    let code = invite(&hub).await;
    let m = ark_ui::dial::join(dirs[2].path(), &hub.url, &code, "vps")
        .await
        .unwrap();
    hub.owner
        .call("computer_remove", json!({ "name": "vps" }))
        .await
        .unwrap();
    assert!(!ark_ui::dial::membership(dirs[2].path()).unwrap().removed);
    let _vps = computer(dirs[2].path()).await;
    let store = dirs[2].path().to_path_buf();
    assert!(
        until(30, async || ark_ui::dial::membership(&store)
            .is_some_and(|m| m.removed))
        .await,
        "the computer learns at its dial that it was removed"
    );
    assert!(!Tokens::in_store(dirs[2].path())
        .list()
        .unwrap()
        .iter()
        .any(|t| t.name == m.token_name));
}

/// A call on the window's project of `host`.
async fn project_call(host: &Arc<Host>, operation: &str, input: Value) -> Value {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hub_lists_a_computers_agents_and_sends_through_client_v1() {
    use sha2::{Digest, Sha256};
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let laptop = computer(b.path()).await;
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "scout", "title": "Scout" } }),
    )
    .await;
    let code = invite(&hub).await;
    ark_ui::dial::join(b.path(), &hub.url, &code, "macbook")
        .await
        .unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("macbook")
            == Some(ark_interact::links::State::Ok))
        .await
    );

    // The page's sidebar: the computer's agent, where it lives, answering.
    let rows = hub
        .owner
        .call("agents", json!({ "all": true }))
        .await
        .unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "scout")
        .cloned()
        .unwrap_or_else(|| panic!("the computer's agent is listed: {rows}"));
    assert_eq!(row["place"], "macbook");
    assert_eq!(row["online"], true);
    assert!(
        row["location"]["session"].is_string(),
        "it has an anchor: {row}"
    );

    // The phone: the same agent, its conversations, a message that runs on the computer.
    let phone = Tokens::in_store(a.path())
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    let http = reqwest::Client::new();
    let get = |path: String| {
        let (http, phone, url) = (http.clone(), phone.clone(), hub.url.clone());
        async move {
            let res = http
                .get(format!("{url}{path}"))
                .bearer_auth(&phone)
                .send()
                .await
                .unwrap();
            assert!(res.status().is_success(), "{path}: {}", res.status());
            res.json::<Value>().await.unwrap()
        }
    };
    let agents = get("/client/v1/agents".into()).await;
    let row = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "scout")
        .cloned()
        .expect("the phone lists the computer's agent");
    assert_eq!(row["place"], "macbook");
    let project = row["project"].as_str().unwrap().to_string();
    let conversations = get(format!("/client/v1/agents/{project}/scout/conversations")).await;
    assert!(conversations["conversations"].is_array(), "{conversations}");
    // A new agent's own chat is named by the agent, as the phone names it.
    let id = format!("agent:{project}:scout");

    let hello = get("/client/v1/hello".into()).await;
    let input = json!({ "body": "Look at the logs.", "attachmentIds": [] });
    let mutation = json!({
        "epoch": hello["mutationEpoch"], "counter": "1", "operation": "chat.send", "target": id,
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    });
    let send = || {
        http.post(format!("{}/client/v1/mutations", hub.url))
            .bearer_auth(&phone)
            .json(&mutation)
            .send()
    };
    let first: Value = send().await.unwrap().json().await.unwrap();
    let retry: Value = send().await.unwrap().json().await.unwrap();
    assert_eq!(first["status"], "completed", "{first}");
    assert_eq!(first, retry, "a retry gets the same receipt");

    // The turn ran on the computer, once, and its answer reads through the hub.
    let mut read = Value::Null;
    let answered = until(30, async || {
        read = get(format!("/client/v1/chats/{id}")).await;
        read["messages"]
            .as_array()
            .is_some_and(|m| m.iter().any(|m| m["body"] == "Answered on the laptop."))
    })
    .await;
    assert!(answered, "the answer comes back: {read}");
    let people = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["body"] == "Look at the logs.")
        .count();
    assert_eq!(people, 1, "the message ran once: {read}");
    let there = laptop.call("agents", json!({ "all": true })).await.unwrap();
    assert!(
        there
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "scout" && r["place"].is_null()),
        "the agent's home is still the computer"
    );
}

/// A phone following an agent on a joined computer hears when its chat changes, as for a local
/// agent (ADR 0139): a numbered event that names the phone's id for that chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_hears_when_a_joined_computers_agent_works() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let laptop = computer(b.path()).await;
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "scout", "title": "Scout" } }),
    )
    .await;
    let code = invite(&hub).await;
    ark_ui::dial::join(b.path(), &hub.url, &code, "macbook")
        .await
        .unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("macbook")
            == Some(ark_interact::links::State::Ok))
        .await
    );
    let phone = Tokens::in_store(a.path())
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    let http = reqwest::Client::new();
    let agents: Value = http
        .get(format!("{}/client/v1/agents", hub.url))
        .bearer_auth(&phone)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let row = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "scout")
        .cloned()
        .expect("the phone lists the computer's agent");
    let id = format!("agent:{}:scout", row["project"].as_str().unwrap());
    let mut events = http
        .get(format!("{}/client/v1/events", hub.url))
        .bearer_auth(&phone)
        .send()
        .await
        .unwrap();
    // The agent works on its own computer, not through the hub.
    project_call(
        &laptop,
        "submit_task",
        json!({ "agent": "scout", "task": { "objective": "Look at the logs." } }),
    )
    .await;
    let want = format!("\"chat:{id}\"");
    let mut seen = String::new();
    let heard = tokio::time::timeout(Duration::from_secs(30), async {
        while let Ok(Some(chunk)) = events.chunk().await {
            seen.push_str(&String::from_utf8_lossy(&chunk));
            if seen.contains(&want) {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(heard, "no event for {id}: {seen}");
}

/// "zzhand" starts `builder` (on another computer); a brief from another computer answers
/// "Built."; the continuation answers "All done."; else "ok".
fn team_app(dir: &Path) -> App {
    use ark_sdk::prelude::ark_model::{Completion, ToolCall, Usage};
    let model = MockProvider::new("m", vec![]).with_fallback(|req| {
        let text: String = req
            .messages
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let called = req
            .messages
            .iter()
            .any(|m| m.tool_name.as_deref() == Some("agents.start"));
        let say = |s: &str| Completion {
            content: s.into(),
            tool_calls: vec![],
            usage: Usage::default(),
        };
        if text.contains("colleagues you started from this chat have finished") {
            return say("All done.");
        }
        if text.contains("asks: Run the build") {
            return say("Built.");
        }
        if text.contains("zzhand") && !called {
            return Completion {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: "c0".into(),
                    name: "agents.start".into(),
                    arguments: json!({ "to": "Builder", "objective": "Run the build" }),
                }],
                usage: Usage::default(),
            };
        }
        if called {
            return say("Started it on the desk.");
        }
        say("ok")
    });
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(model))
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

async fn team_computer(dir: &Path) -> Arc<Host> {
    let (host, _) = ArkUi::new(team_app(dir))
        .access(Access::Tokens(Tokens::in_store(dir)))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    host
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_handoff_across_computers_ends_with_one_notice() {
    use sha2::{Digest, Sha256};
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let hub = hub(dirs[0].path()).await;
    let laptop = team_computer(dirs[1].path()).await;
    let desk = team_computer(dirs[2].path()).await;
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "lead", "title": "Lead" } }),
    )
    .await;
    project_call(
        &desk,
        "spawn_agent",
        json!({ "spec": { "name": "builder", "title": "Builder" } }),
    )
    .await;
    for (dir, name) in [(dirs[1].path(), "laptop"), (dirs[2].path(), "desk")] {
        let code = invite(&hub).await;
        ark_ui::dial::join(dir, &hub.url, &code, name)
            .await
            .unwrap();
    }
    let links = hub.host.links();
    assert!(
        until(30, async || ["laptop", "desk"].iter().all(|n| links
            .state(n)
            == Some(ark_interact::links::State::Ok)))
        .await
    );
    // A turn the laptop's own window started does not reach other computers: shown below by
    // the hand-off happening only for the turn sent through the hub.
    let phone = Tokens::in_store(dirs[0].path())
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    let http = reqwest::Client::new();
    let get = |path: String| {
        let (http, phone, url) = (http.clone(), phone.clone(), hub.url.clone());
        async move {
            http.get(format!("{url}{path}"))
                .bearer_auth(&phone)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let agents = get("/client/v1/agents".into()).await;
    let lead = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "lead")
        .cloned()
        .unwrap_or_else(|| panic!("{agents}"));
    let id = format!("agent:{}:lead", lead["project"].as_str().unwrap());
    let hello = get("/client/v1/hello".into()).await;
    let input = json!({ "body": "zzhand build the app", "attachmentIds": [] });
    let mutation = json!({
        "epoch": hello["mutationEpoch"], "counter": "1", "operation": "chat.send", "target": id,
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    });
    let sent: Value = http
        .post(format!("{}/client/v1/mutations", hub.url))
        .bearer_auth(&phone)
        .json(&mutation)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sent["status"], "completed", "{sent}");

    // The builder on the desk did the work; the lead's chat on the laptop went on with it.
    let mut read = Value::Null;
    let finished = until(60, async || {
        read = get(format!("/client/v1/chats/{id}")).await;
        read["messages"]
            .as_array()
            .is_some_and(|m| m.iter().any(|m| m["body"] == "All done."))
    })
    .await;
    assert!(
        finished,
        "the lead's chat continues with the answer: {read}"
    );
    let desk_rows = desk.call("agents", json!({ "all": true })).await.unwrap();
    assert!(desk_rows.to_string().contains("builder"));
    let built = desk
        .call("attention", json!({}))
        .await
        .map(|v| v.to_string())
        .unwrap_or_default();
    let _ = built;

    // The person is told once: one finished item for the request, through the hub.
    let mut items = Value::Null;
    let told = until(30, async || {
        items = hub.owner.call("attention_all", json!({})).await.unwrap();
        items["items"].as_array().is_some_and(|i| {
            i.iter()
                .any(|i| i["runtime"] == "laptop" && i["kind"] == "finished")
        })
    })
    .await;
    assert!(
        told,
        "a finished item from the laptop reaches the hub: {items}"
    );
    let finished: Vec<&Value> = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "finished")
        .collect();
    assert_eq!(finished.len(), 1, "told once: {items}");
    // The work the hub handed to the desk is not a turn the person started there: it cannot
    // reach other computers in turn.
    let store = ark_store::Store::open(dirs[0].path()).unwrap();
    let turns = store.list_records("hub_turn", None).unwrap();
    assert!(turns.iter().all(|t| t["place"] == "laptop"), "{turns:?}");
    assert_eq!(turns.len(), 1, "only the phone's message: {turns:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reach_needs_a_running_turn_the_hub_started_there() {
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let hub = hub(dirs[0].path()).await;
    let code = invite(&hub).await;
    let m = ark_ui::dial::join(dirs[1].path(), &hub.url, &code, "laptop")
        .await
        .unwrap();
    let http = reqwest::Client::new();
    for body in [
        json!({ "op": "list", "task": "t-notmine", "project": "p" }),
        json!({ "op": "start", "task": "", "project": "p", "to": "builder", "place": "desk" }),
    ] {
        let res = http
            .post(format!("{}{}", hub.url, ark_ui::dial::REACH_PATH))
            .bearer_auth(&m.credential)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 403, "{body}");
        let v: Value = res.json().await.unwrap();
        assert!(
            v["error"]
                .as_str()
                .unwrap()
                .contains("only a request the person sent"),
            "{v}"
        );
    }
    // An owner token is not a computer credential.
    let res = http
        .post(format!("{}{}", hub.url, ark_ui::dial::REACH_PATH))
        .bearer_auth("ark_nope")
        .json(&json!({ "op": "list" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_refuses_a_join_that_offers_anything_but_a_hub_token() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let code = invite(&hub).await;
    let http = reqwest::Client::new();
    // An owner token, as a computer older than hub tokens sends, and shapes that only look
    // like a hub token.
    let owner = Tokens::in_store(b.path()).create("hub old").unwrap();
    let upper = format!("arkh_{}", "A".repeat(64));
    for token in [owner.as_str(), "", "arkh_0123", upper.as_str()] {
        let res = http
            .post(format!("{}{}", hub.url, ark_ui::dial::JOIN_PATH))
            .json(&json!({ "code": code, "name": "old", "token": token }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 400, "{token}");
        let v: Value = res.json().await.unwrap();
        assert_eq!(v["error"], "Update ARK on this computer");
    }
    assert!(computers(&hub).await.is_empty());

    // The code is still unused: a computer that offers a hub token joins with it.
    let m = ark_ui::dial::join(b.path(), &hub.url, &code, "macbook")
        .await
        .unwrap();
    let there = Tokens::in_store(b.path());
    let given = there.list().unwrap();
    let given = given.iter().find(|t| t.name == m.token_name).unwrap();
    assert_eq!(given.scope, CredentialScope::Hub);
    let kept = hub_token(&hub, "macbook");
    assert!(ark_ui::access::is_hub_token(&kept));
    assert!(there.check_hub(&kept).is_some());
    assert!(
        there.check(&kept).is_none(),
        "not an owner token or a session"
    );
    assert!(there.check_scope(&kept, CredentialScope::Owner).is_none());
    assert!(there
        .check_scope(&kept, CredentialScope::ExternalClient)
        .is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_token_opens_the_hubs_calls_and_nothing_an_owner_has() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let (laptop, url) = computer_at(b.path()).await;
    let code = invite(&hub).await;
    ark_ui::dial::join(b.path(), &hub.url, &code, "laptop")
        .await
        .unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("laptop")
            == Some(ark_interact::links::State::Ok))
        .await,
        "the hub follows the computer with its hub token: {:?}",
        links.shown()
    );
    let token = hub_token(&hub, "laptop");
    let as_hub = Client::new(&url, &token);

    // The hub's own calls.
    assert!(as_hub.hello().await.unwrap()["runtime"].is_string());
    as_hub.call("attention", json!({})).await.unwrap();
    as_hub
        .call("hub_agents", json!({ "origin": "elsewhere" }))
        .await
        .unwrap();
    let location = laptop.call("summary", json!({})).await.unwrap()["location"].clone();
    let session = location["session"].as_str().unwrap().to_string();
    as_hub
        .call("chat_read", json!({ "session": session }))
        .await
        .unwrap();
    let mut heard = as_hub.events().await.unwrap();

    // Answers cross by this computer's own ids: each call reaches its questions.
    for (method, params) in [
        ("approve", json!({ "id": 99, "decision": "allow_once" })),
        (
            "chat_approve",
            json!({ "session": session, "id": 99, "decision": "allow_once" }),
        ),
    ] {
        let e = as_hub.call(method, params).await.unwrap_err().to_string();
        assert!(e.contains("no longer pending"), "{method}: {e}");
    }
    // Once or no: a lasting answer would widen this computer's rules.
    for decision in ["allow_always", "allow_session"] {
        for (method, params) in [
            ("approve", json!({ "id": 99, "decision": decision })),
            (
                "chat_approve",
                json!({ "session": session, "id": 99, "decision": decision }),
            ),
        ] {
            let e = as_hub.call(method, params).await.unwrap_err().to_string();
            assert!(e.contains("once or not at all"), "{method} {decision}: {e}");
        }
    }

    // A Terminal the person opens here: its bytes go to this computer's own window, never to
    // the hub.
    let owner = Client::new(&url, &Tokens::in_store(b.path()).create("owner").unwrap());
    let mut mine = owner.events().await.unwrap();
    laptop
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "terminal", "id": "" },
                "operation": { "kind": "terminal_open", "input": {} },
            }),
        )
        .await
        .unwrap();
    let saw_term = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = mine.recv().await {
            if ev["kind"] == "term" {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(saw_term, "the owner's stream carries the Terminal");
    tokio::time::sleep(Duration::from_millis(500)).await;
    while let Ok(ev) = heard.try_recv() {
        assert_ne!(ev["kind"], "term", "the hub heard a Terminal: {ev}");
        assert_ne!(ev["kind"], "ext");
    }

    // What an owner token opens is refused before it runs.
    let terminal = json!({
        "session": session,
        "ref": {
            "location": location,
            "kind": "terminal",
            "id": "",
        },
        "operation": { "kind": "terminal_open", "input": {} },
    });
    for (method, params) in [
        (
            "chat_execution_mode",
            json!({ "session": session, "mode": "auto" }),
        ),
        (
            "chat_send",
            json!({ "session": session, "text": "hi", "execution_mode": "auto" }),
        ),
        (
            "attention_answer",
            json!({ "runtime": "desk", "id": "q", "decision": "allow_once" }),
        ),
        ("attention_go", json!({ "runtime": "desk", "id": "q" })),
        ("chat_key", json!({ "session": session })),
        ("chat_setup", json!({ "session": session })),
        (
            "chat_new",
            json!({ "origin": "elsewhere", "origin_project": "p1", "name": "Site" }),
        ),
        ("copy_put", json!({})),
        ("computer_invite", json!({})),
        ("command", json!({ "line": "/grants" })),
        ("send", json!({ "text": "hi" })),
        ("chat_resource", terminal.clone()),
        ("resource", terminal),
    ] {
        let e = as_hub.call(method, params).await.unwrap_err().to_string();
        assert!(
            e.contains("not open to the runtime this computer joined")
                || e.contains("cannot change its permissions"),
            "{method}: {e}"
        );
    }
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    for (method, path) in [
        ("GET", "/client/v1/hello"),
        ("GET", "/client/v1/chats"),
        ("GET", "/client/v1/agents"),
        ("GET", "/waiting"),
        ("POST", "/client/v1/mutations"),
        ("POST", "/client/v1/push"),
    ] {
        let req = match method {
            "GET" => http.get(format!("{url}{path}")),
            _ => http.post(format!("{url}{path}")).json(&json!({})),
        };
        let status = req.bearer_auth(&token).send().await.unwrap().status();
        assert!(
            matches!(status.as_u16(), 401 | 403 | 404 | 405),
            "{method} {path} answered {status} to a hub token"
        );
    }
    // The reads a hub makes for its own clients.
    let res = http
        .get(format!("{url}/client/v1/chats/{session}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200, "a chat read");
    assert!(res.text().await.unwrap().contains(&session));
    let v: Value = http
        .get(format!("{url}/session"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["signed_in"], false, "a hub token signs no page in");
    // The contract at this address answers whatever bearer comes with it (a proxy in front
    // routes by the bearer).
    for bearer in [token.as_str(), "arks_unknown"] {
        let res = http
            .get(format!("{url}/client/bootstrap"))
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 200);
    }

    // Leaving ends the hub token.
    assert!(ark_ui::dial::leave(b.path()).unwrap());
    assert!(as_hub.hello().await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_apps_command_invites_and_removes_a_computer_on_the_hubs_store() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let _laptop = computer(b.path()).await;
    let code = ark_ui::computers::invite(a.path(), "Ana MacBook").unwrap();
    assert!(
        code.len() == 9
            && code.as_bytes()[4] == b'-'
            && code
                .bytes()
                .enumerate()
                .all(|(i, c)| i == 4 || c.is_ascii_uppercase() || c.is_ascii_digit()),
        "{code}"
    );
    // The name the code was made for, whatever the computer calls itself.
    let m = ark_ui::dial::join(b.path(), &hub.url, &code, "whatever")
        .await
        .unwrap();
    let listed = computers(&hub).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["name"], "Ana MacBook");
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("Ana MacBook")
            == Some(ark_interact::links::State::Ok))
        .await
    );

    assert!(ark_ui::computers::remove_joined(a.path(), &m.computer).unwrap());
    assert!(
        until(30, async || computers(&hub).await.is_empty()).await,
        "the serving runtime forgets it"
    );
    let store = b.path().to_path_buf();
    assert!(
        until(30, async || ark_ui::dial::membership(&store)
            .is_some_and(|m| m.removed))
        .await,
        "the computer signs the hub out"
    );
    assert!(!Tokens::in_store(b.path())
        .list()
        .unwrap()
        .iter()
        .any(|t| t.name == m.token_name));
    assert!(
        !ark_ui::computers::remove_joined(a.path(), &m.computer).unwrap(),
        "twice is not an error"
    );
    assert!(ark_ui::computers::remove_joined(a.path(), "nope").is_err());
    assert!(ark_ui::computers::invite(a.path(), " ").is_err());
}
