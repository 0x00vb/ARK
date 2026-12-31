//! A computer that dials out to the runtime it joined (ADR 0138), two runtimes in one process:
//! the hub serves with saved tokens and offers Computers; the computer serves with its own
//! tokens, joins with a code, and dials. The hub then reaches it as a link.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_connect::{ConnectError, FileSecrets, MemorySecrets, Secrets};
use ark_sdk::prelude::ark_model::{self, MockProvider};
use ark_sdk::prelude::*;
use ark_ui::access::{ComputerCheck, CredentialScope, Tokens};
use ark_ui::computers::ComputerSetup;
use ark_ui::remote::Client;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};

/// The mock, except that a turn told to fail does.
struct Fails(MockProvider);

#[async_trait::async_trait]
impl ark_model::Provider for Fails {
    async fn complete(
        &self,
        system: &str,
        messages: &[ark_model::Message],
        tools: &[ark_model::ToolDef],
    ) -> ark_model::Result<ark_model::Completion> {
        if messages
            .iter()
            .any(|m| m.content.contains("Fail this turn."))
        {
            return Err(ark_model::ProviderError::Api {
                provider: "test".into(),
                detail: "the model failed".into(),
            });
        }
        self.0.complete(system, messages, tools).await
    }

    fn describe(&self) -> String {
        self.0.describe()
    }

    fn model_id(&self) -> String {
        self.0.model_id()
    }
}

fn app(dir: &Path) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(Fails(
            MockProvider::new("m", vec![]).with_fallback(|req| {
                let look = req.messages.iter().all(|m| m.tool_call_id.is_none())
                    && req
                        .messages
                        .iter()
                        .any(|m| m.content.contains("Look around."));
                let (content, tool_calls) = match look {
                    true => (
                        "Looking first.",
                        vec![ark_sdk::prelude::ark_model::ToolCall {
                            id: "c".into(),
                            name: "search_evidence".into(),
                            arguments: json!({ "query": "logs" }),
                        }],
                    ),
                    false => ("Answered on the laptop.", vec![]),
                };
                ark_sdk::prelude::ark_model::Completion {
                    content: content.into(),
                    tool_calls,
                    usage: ark_sdk::prelude::ark_model::Usage::default(),
                }
            }),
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
    hub_keeping(dir, setup().secrets).await
}

/// A hub that keeps its secrets in `secrets`.
async fn hub_keeping(dir: &Path, secrets: Arc<dyn Secrets>) -> Hub {
    let tokens = Tokens::in_store(dir);
    let owner = tokens.create("owner").unwrap();
    let (host, served) = ArkUi::new(app(dir))
        .computers(ComputerSetup { secrets, ..setup() })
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

/// The secrets a computer's serving process reads its dial credential from: the store's file
/// (an app without connections keeps them there).
fn secrets(store: &Path) -> FileSecrets {
    FileSecrets::in_store(store).unwrap()
}

async fn join(
    store: &Path,
    url: &str,
    code: &str,
    name: &str,
) -> anyhow::Result<ark_ui::dial::Membership> {
    ark_ui::dial::join(store, &secrets(store), url, code, name).await
}

fn membership(store: &Path) -> Option<ark_ui::dial::Membership> {
    ark_ui::dial::membership(store, &secrets(store))
}

fn leave(store: &Path) -> anyhow::Result<bool> {
    ark_ui::dial::leave(store, &secrets(store))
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
    let m = join(b.path(), &hub.url, &code, "macbook").await.unwrap();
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
    let m = join(b.path(), &hub.url, &code, "macbook").await.unwrap();
    let http = ark_os::http::builder()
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
    join(dirs[1].path(), &hub.url, &code, "one").await.unwrap();
    let again = join(dirs[2].path(), &hub.url, &code, "two").await;
    assert!(again.is_err(), "a used code does not work twice");
    assert!(
        Tokens::in_store(dirs[2].path()).list().unwrap().is_empty(),
        "a failed join leaves no token behind"
    );
    let open = invite(&hub).await;
    for _ in 0..5 {
        let _ = join(dirs[2].path(), &hub.url, "ZZZZ-ZZZZ", "two").await;
    }
    assert!(
        join(dirs[2].path(), &hub.url, &open, "two").await.is_err(),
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
    let m = join(dirs[1].path(), &hub.url, &code, "laptop")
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
    let kept = membership(dirs[1].path()).unwrap();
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
    let m = join(dirs[2].path(), &hub.url, &code, "vps").await.unwrap();
    hub.owner
        .call("computer_remove", json!({ "name": "vps" }))
        .await
        .unwrap();
    assert!(!membership(dirs[2].path()).unwrap().removed);
    let _vps = computer(dirs[2].path()).await;
    let store = dirs[2].path().to_path_buf();
    assert!(
        until(30, async || membership(&store).is_some_and(|m| m.removed)).await,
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

/// A computer that joined refuses a message carrying a mode: this runtime checks the mode the
/// page showed, and sends the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_page_sends_to_a_chat_on_a_joined_computer_with_its_mode() {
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
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
    // The hub holds the chat that anchors the computer's project.
    let mut anchor = Value::Null;
    assert!(
        until(30, async || {
            let rows = hub.owner.call("agents", json!({ "all": true })).await;
            anchor = rows
                .ok()
                .and_then(|rows| {
                    rows.as_array()?
                        .iter()
                        .find(|r| r["name"] == "scout")
                        .map(|r| r["location"]["session"].clone())
                })
                .unwrap_or_default();
            anchor.is_string()
        })
        .await
    );
    let shown = hub
        .owner
        .call("open_session", json!({ "id": anchor }))
        .await
        .unwrap();
    assert_eq!(shown["place"]["name"], "macbook", "{shown}");
    let mode = shown["execution_mode"].clone();
    let revision = shown["execution_mode_revision"]
        .as_u64()
        .unwrap_or_else(|| panic!("the chat's mode shows: {shown}"));
    let send = async |revision: u64| {
        hub.owner
            .call(
                "send",
                json!({ "text": "hi", "execution_mode": mode, "execution_mode_revision": revision }),
            )
            .await
    };
    let refused = send(revision + 1).await.unwrap_err().to_string();
    assert!(refused.contains("execution mode changed"), "{refused}");
    send(revision).await.unwrap();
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
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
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
    let http = ark_os::http::client();
    let get = |path: String| {
        let (http, phone, url) = (http.clone(), phone.clone(), hub.url.clone());
        async move {
            let res = http
                .get(format!("{url}{path}"))
                .bearer_auth(&phone)
                .send()
                .await
                .unwrap();
            let status = res.status();
            let body = res.text().await.unwrap();
            assert!(status.is_success(), "{path}: {status} {body}");
            serde_json::from_str::<Value>(&body).unwrap()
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
    assert_eq!(read["canContinue"], false, "{read}");

    // What it says between its actions there reads through the hub.
    let input = json!({ "body": "Look around.", "attachmentIds": [] });
    let looking = json!({
        "epoch": hello["mutationEpoch"], "counter": "2", "operation": "chat.send", "target": id,
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    });
    let sent = http
        .post(format!("{}/client/v1/mutations", hub.url))
        .bearer_auth(&phone)
        .json(&looking)
        .send();
    let sent: Value = sent.await.unwrap().json().await.unwrap();
    assert_eq!(sent["status"], "completed", "{sent}");
    let said = until(30, async || {
        read = get(format!("/client/v1/chats/{id}")).await;
        read["turns"].as_array().into_iter().flatten().any(|turn| {
            turn["parts"][0]["said"] == "Looking first." && turn["parts"][0]["stepCount"] == 1
        })
    })
    .await;
    assert!(said, "{read}");
    // A turn that fails there can go on, and the hub says what that computer says.
    let input = json!({ "body": "Fail this turn.", "attachmentIds": [] });
    let failing = json!({
        "epoch": hello["mutationEpoch"], "counter": "3", "operation": "chat.send", "target": id,
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    });
    let sent = http
        .post(format!("{}/client/v1/mutations", hub.url))
        .bearer_auth(&phone)
        .json(&failing)
        .send();
    let sent: Value = sent.await.unwrap().json().await.unwrap();
    assert_eq!(sent["status"], "completed", "{sent}");
    let goes_on = until(30, async || {
        read = get(format!("/client/v1/chats/{id}")).await;
        read["canContinue"] == true
    })
    .await;
    assert!(goes_on, "{read}");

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

/// What a phone paired with the runtime at `url`, whose store is `store`, reads at `path`.
async fn phone_get(store: &Path, url: &str, path: &str) -> Value {
    let phone = Tokens::in_store(store)
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    ark_os::http::client()
        .get(format!("{url}{path}"))
        .bearer_auth(&phone)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// A phone paired with a computer and with its team reads the same `location` for one agent
/// from both, and every computer that joined, one with no agents and no answer included.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_matches_a_computers_agent_with_the_teams_and_lists_joined_computers() {
    let (a, b, c) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let hub = hub(a.path()).await;
    let (laptop, laptop_url) = computer_at(b.path()).await;
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "scout", "title": "Scout" } }),
    )
    .await;
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "lead", "delegates_to": ["scout"] } }),
    )
    .await;
    let code = invite(&hub).await;
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
    let code = invite(&hub).await;
    join(c.path(), &hub.url, &code, "studio").await.unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("macbook")
            == Some(ark_interact::links::State::Ok))
        .await
    );
    let scout = |answer: &Value| {
        answer["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "scout")
            .cloned()
    };

    let mut team = Value::Null;
    assert!(
        until(30, async || {
            team = phone_get(a.path(), &hub.url, "/client/v1/agents").await;
            scout(&team).is_some_and(|row| row["location"].is_object())
        })
        .await,
        "{team}"
    );
    let direct = phone_get(b.path(), &laptop_url, "/client/v1/agents").await;
    let (own, placed) = (scout(&direct).unwrap(), scout(&team).unwrap());
    let there = laptop.call("hello", json!({})).await.unwrap()["runtime"].clone();
    assert_eq!(
        own["location"],
        json!({ "runtime": there, "project": own["project"] }),
        "{direct}"
    );
    for field in ["runtime", "project"] {
        assert_eq!(placed["location"][field], own["location"][field], "{team}");
    }

    // Its agents' links come with them, under the project this runtime lists them in.
    for (answer, row) in [(&direct, &own), (&team, &placed)] {
        assert_eq!(
            answer["links"],
            json!([{ "project": row["project"], "from": "lead", "to": "scout",
                "may": true, "flow": "none" }]),
            "{answer}"
        );
    }

    let listed = phone_get(a.path(), &hub.url, "/client/v1/computers").await;
    let joined: Vec<(&str, bool)> = listed["joined"]
        .as_array()
        .unwrap_or_else(|| panic!("the joined computers are listed: {listed}"))
        .iter()
        .map(|c| (c["name"].as_str().unwrap(), c["state"] == "ok"))
        .collect();
    assert_eq!(joined, [("macbook", true), ("studio", false)], "{listed}");
    assert_eq!(placed["online"], true);
    assert_eq!(
        listed["computers"].as_array().unwrap().len(),
        1,
        "a new chat still runs only here: {listed}"
    );
}

/// The phone's tasks are the page's: a linked computer's are listed once and changed there, and
/// one that stops answering holds nothing up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_phone_lists_and_changes_a_linked_computers_tasks() {
    use sha2::{Digest, Sha256};
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let code = invite(&hub).await;
    // The laptop has a thread of its own, so it can stop answering while it stays linked.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (wake, woken) = std::sync::mpsc::channel::<()>();
    let (dir, url) = (b.path().to_path_buf(), hub.url.clone());
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let laptop = computer(&dir).await;
            let spec = json!({ "spec": { "name": "scout", "title": "Scout" } });
            project_call(&laptop, "spawn_agent", spec).await;
            join(&dir, &url, &code, "macbook").await.unwrap();
            let _ = stopped.await;
            let _ = woken.recv();
        });
    });
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("macbook")
            == Some(ark_interact::links::State::Ok))
        .await
    );
    let mut project = String::new();
    assert!(
        until(30, async || {
            let rows = hub.owner.call("agents", json!({ "all": true })).await;
            let rows = rows.unwrap();
            let mut rows = rows.as_array().unwrap().iter();
            let scout = rows.find(|r| r["name"] == "scout");
            project = scout
                .and_then(|r| r["project"].as_str())
                .unwrap_or_default()
                .into();
            !project.is_empty()
        })
        .await
    );
    let add = async |place: &str, title: &str| {
        let input = json!({ "title": title });
        let call = json!({ "project": project, "place": place, "op": "add", "input": input });
        let item = hub.owner.call("folder_board", call).await.unwrap();
        item["id"].as_str().unwrap().to_string()
    };
    let bank = add("macbook", "Call the bank").await;
    let logs = add("macbook", "Read the logs").await;

    let phone = Tokens::in_store(a.path())
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    let http = ark_os::http::client();
    let get = async |path: &str| {
        let res = http
            .get(format!("{}{path}", hub.url))
            .bearer_auth(&phone)
            .send()
            .await
            .unwrap();
        assert!(res.status().is_success(), "{path}: {}", res.status());
        res.json::<Value>().await.unwrap()
    };
    let tasks = async || {
        let list = get("/client/v1/tasks").await;
        list["items"].as_array().unwrap().clone()
    };
    let row = |rows: &[Value], id: &str| {
        let found: Vec<_> = rows.iter().filter(|r| r["id"] == id).collect();
        assert_eq!(found.len(), 1, "listed once: {rows:?}");
        found[0].clone()
    };
    let listed = tasks().await;
    assert_eq!(row(&listed, &bank)["projectId"], project.as_str());
    row(&listed, &logs);

    let epoch = get("/client/v1/hello").await["mutationEpoch"].clone();
    let change = async |counter: &str, target: &str, input: Value| {
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap()));
        let mutation = json!({
            "epoch": epoch, "counter": counter, "operation": "task.change", "target": target,
            "inputDigest": digest, "input": input,
        });
        let res = http
            .post(format!("{}/client/v1/mutations", hub.url))
            .bearer_auth(&phone)
            .json(&mutation)
            .send()
            .await
            .unwrap();
        res.json::<Value>().await.unwrap()
    };
    let done = change("1", &bank, json!({ "state": "done" })).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(row(&tasks().await, &bank)["status"], "done");
    let given = change("2", &logs, json!({ "agent": "scout" })).await;
    assert_eq!(given["status"], "completed", "{given}");
    assert_eq!(row(&tasks().await, &logs)["owner"], "scout");

    let here = hub.owner.call("projects", json!({})).await.unwrap();
    let here = here
        .as_array()
        .unwrap()
        .iter()
        .find_map(|p| p["id"].as_str().filter(|id| *id != project))
        .expect("the hub has a project of its own")
        .to_string();
    let call = json!({ "project": here, "op": "add", "input": { "title": "Water the plants" } });
    let local = hub.owner.call("folder_board", call).await.unwrap();
    let local = local["id"].as_str().unwrap();
    stop.send(()).unwrap();
    let asked = std::time::Instant::now();
    let listed = tasks().await;
    assert!(
        asked.elapsed() < Duration::from_secs(10),
        "{:?}",
        asked.elapsed()
    );
    row(&listed, local);
    assert!(
        listed.iter().all(|r| r["id"] != logs.as_str()),
        "{listed:?}"
    );
    wake.send(()).unwrap();
}

/// S5: a file an agent on a joined computer made opens on the phone through the hub, by the id
/// the phone has for that chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_downloads_a_result_of_a_mirrored_agent() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let laptop = computer(b.path()).await;
    let scout = project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "scout", "title": "Scout" } }),
    )
    .await;
    let code = invite(&hub).await;
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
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
    let http = ark_os::http::client();
    let get = |path: String| {
        let (http, phone, url) = (http.clone(), phone.clone(), hub.url.clone());
        async move {
            http.get(format!("{url}{path}"))
                .bearer_auth(&phone)
                .send()
                .await
                .unwrap()
        }
    };
    let agents: Value = get("/client/v1/agents".into()).await.json().await.unwrap();
    let project = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "scout")
        .expect("the phone lists the computer's agent")["project"]
        .as_str()
        .unwrap()
        .to_string();
    let id = format!("agent:{project}:scout");

    let store = ark_store::Store::open(b.path()).unwrap();
    let output = store.put_blob(b"agent output").unwrap();
    let private = store.put_blob(b"private input").unwrap();
    let produced = |blob: &ArtifactId, name: &str| {
        Artifact::new(
            blob.clone(),
            ArtifactKind::Text,
            name,
            12,
            Provenance::Produced {
                invocation: ark_sdk::prelude::ark_core::InvocationId::new(),
            },
        )
    };
    let scope = ProjectId(scout["scope"].as_str().unwrap().into());
    store
        .put_artifact(&scope, &produced(&output, "report.txt"))
        .unwrap();
    store
        .put_artifact(
            &scope,
            &Artifact::new(
                private.clone(),
                ArtifactKind::Text,
                "input.txt",
                13,
                Provenance::Captured {
                    origin: "private".into(),
                    locator: "private-input".into(),
                },
            ),
        )
        .unwrap();
    let hello: Value = get("/client/v1/hello".into()).await.json().await.unwrap();
    let input = json!({ "body": "Make a report.", "attachmentIds": [] });
    use sha2::{Digest, Sha256};
    let sent: Value = http
        .post(format!("{}/client/v1/mutations", hub.url))
        .bearer_auth(&phone)
        .json(&json!({
            "epoch": hello["mutationEpoch"], "counter": "1", "operation": "chat.send", "target": id,
            "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
            "input": input,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sent["status"], "completed", "{sent}");
    assert!(
        until(30, async || {
            let read: Value = get(format!("/client/v1/chats/{id}"))
                .await
                .json()
                .await
                .unwrap();
            read["messages"]
                .as_array()
                .is_some_and(|m| m.iter().any(|m| m["body"] == "Answered on the laptop."))
        })
        .await,
        "the turn finished on the computer"
    );
    let mut task = Value::Null;
    assert!(
        until(30, async || {
            task = store
                .list_records("orch_task", None)
                .unwrap()
                .into_iter()
                .find(|t| t["objective"] == "Make a report.")
                .unwrap_or(Value::Null);
            !task.is_null()
        })
        .await,
        "the task runs on the computer"
    );
    task["outputs"] = json!([
        { "id": output.as_str(), "name": "report.txt", "kind": "text" },
        { "id": private.as_str(), "name": "input.txt", "kind": "text" },
    ]);
    store
        .put_record(
            "orch_task",
            task["id"].as_str().unwrap(),
            task["project"].as_str().unwrap(),
            &task,
        )
        .unwrap();

    let file = get(format!("/client/v1/chats/{id}/results/{output}")).await;
    assert_eq!(file.status().as_u16(), 200);
    let disposition = file.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(disposition.contains("report.txt"), "{disposition}");
    assert_eq!(file.bytes().await.unwrap().as_ref(), b"agent output");
    let hidden = get(format!("/client/v1/chats/{id}/results/{private}")).await;
    assert!(
        !hidden.status().is_success(),
        "a captured input is not a result"
    );
    assert!(!hidden.text().await.unwrap().contains("private input"));
    let unknown = get(format!("/client/v1/chats/{id}/results/nothing")).await;
    assert!(!unknown.status().is_success());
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
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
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
    let http = ark_os::http::client();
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
    // The computer gives the changes of the person's chat with its agent to nobody else, and
    // its refusal reaches the phone as it said it.
    let changes = http
        .get(format!("{}/client/v1/chats/{id}/changes", hub.url))
        .bearer_auth(&phone)
        .send()
        .await
        .unwrap();
    let status = changes.status().as_u16();
    let body: Value = changes.json().await.unwrap();
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["code"], "chat_missing", "{body}");
    assert!(body.get("turns").is_none(), "{body}");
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
        json!({ "spec": { "name": "lead", "title": "Lead", "allow_mutate": true } }),
    )
    .await;
    project_call(
        &desk,
        "spawn_agent",
        json!({ "spec": { "name": "builder", "title": "Builder", "allow_mutate": true } }),
    )
    .await;
    for (dir, name) in [(dirs[1].path(), "laptop"), (dirs[2].path(), "desk")] {
        let code = invite(&hub).await;
        join(dir, &hub.url, &code, name).await.unwrap();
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
    let http = ark_os::http::client();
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
    // On the desk it is a handed turn in the lead's mode (the chat starts in Auto), and not the
    // person's own turn (ADR 0140).
    let graph = project_call(&desk, "graph", json!({})).await;
    let built = graph["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["owner"] == "builder")
        .unwrap_or_else(|| panic!("the builder ran on the desk: {graph}"));
    let detail = project_call(&desk, "task", json!({ "task": built["task"] })).await;
    let record = &detail["task"];
    assert!(
        record["person"].is_null(),
        "not the person's turn: {record}"
    );
    assert_eq!(record["handed"], "auto", "{record}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reach_needs_a_running_turn_the_hub_started_there() {
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let hub = hub(dirs[0].path()).await;
    let code = invite(&hub).await;
    let m = join(dirs[1].path(), &hub.url, &code, "laptop")
        .await
        .unwrap();
    let http = ark_os::http::client();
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
    let http = ark_os::http::client();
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
    let m = join(b.path(), &hub.url, &code, "macbook").await.unwrap();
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
    join(b.path(), &hub.url, &code, "laptop").await.unwrap();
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
    let location = laptop.call("new_session", json!({})).await.unwrap()["location"].clone();
    let session = location["session"].as_str().unwrap().to_string();
    as_hub
        .call("chat_read", json!({ "session": session }))
        .await
        .unwrap();
    let mut heard = as_hub.events().await.unwrap();

    // Changes carry file text: only of a chat this computer made for the hub.
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "scout", "title": "Scout" } }),
    )
    .await;
    let listed = as_hub
        .call("hub_agents", json!({ "origin": "elsewhere" }))
        .await
        .unwrap();
    let anchor = listed[0]["session"].as_str().unwrap().to_string();
    let project = listed[0]["project"].as_str().unwrap().to_string();
    let http = ark_os::http::client();
    for (chat, refused) in [
        (session.clone(), true),
        (format!("agent:{project}:scout"), true),
        (anchor, false),
    ] {
        let body = http
            .get(format!("{url}/client/v1/chats/{chat}/changes"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(
            body.contains("read on its computer"),
            refused,
            "{chat}: {body}"
        );
    }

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
    let http = ark_os::http::builder()
        .timeout(Duration::from_secs(30))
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
    assert!(leave(b.path()).unwrap());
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
    let m = join(b.path(), &hub.url, &code, "whatever").await.unwrap();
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
        until(30, async || membership(&store).is_some_and(|m| m.removed)).await,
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

// ---------------------------------------------------------------------------------------------
// The team in a joined computer's window (ADR 0147).

use std::sync::atomic::{AtomicUsize, Ordering};

struct Notes {
    saves: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl ark_sdk::prelude::Adapter for Notes {
    fn name(&self) -> &str {
        "notes"
    }
    fn actions(&self) -> Vec<ark_sdk::prelude::ActionDescriptor> {
        vec![ark_sdk::prelude::ActionDescriptor::new(
            "notes.save",
            "save the notes",
            ark_sdk::prelude::RiskTier::Mutate,
        )]
    }
    async fn run(
        &self,
        _: &str,
        _: Value,
        _: &ark_sdk::prelude::RunCtx<'_>,
    ) -> ark_tools::Result<ark_sdk::prelude::ActionOutput> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        Ok(ark_sdk::prelude::ActionOutput::json(json!({ "ok": true })))
    }
}

/// What a runtime of the team did: model calls (one per turn here) and saved notes.
#[derive(Clone, Default)]
struct Did {
    runs: Arc<AtomicUsize>,
    saves: Arc<AtomicUsize>,
}

/// A runtime whose agent says "Done there." to anything, and calls `notes.save` (which asks
/// the person in a chat set to ask) for "file the notes".
fn team_runtime(dir: &Path, did: &Did) -> App {
    use ark_sdk::prelude::ark_model::{Completion, ToolCall, Usage};
    let runs = did.runs.clone();
    let model = MockProvider::new("m", vec![]).with_fallback(move |req| {
        runs.fetch_add(1, Ordering::SeqCst);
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
                    arguments: json!({ "query": "logs" }),
                }],
            ),
            (true, true) => ("Saved.".to_string(), vec![]),
            _ => ("Done there.".to_string(), vec![]),
        };
        Completion {
            content,
            tool_calls,
            usage: Usage::default(),
        }
    });
    let ark = Ark::builder()
        .store_root(dir)
        .tool(Arc::new(Notes {
            saves: did.saves.clone(),
        }))
        .profile(
            ark_sdk::prelude::AgentProfile::builder()
                .core_actions(["notes.save"])
                .build(),
        )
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

async fn serve_team(dir: &Path, did: &Did, computers: bool) -> (Arc<Host>, String) {
    let tokens = Tokens::in_store(dir);
    let owner = tokens.create("owner").unwrap();
    let mut ui = ArkUi::new(team_runtime(dir, did)).access(Access::Tokens(tokens));
    if computers {
        ui = ui.computers(setup());
    }
    let (host, served) = ui.serve_background("127.0.0.1:0").await.unwrap();
    let _ = owner;
    (host, format!("http://127.0.0.1:{}", served.port))
}

async fn spawn(host: &Arc<Host>, name: &str) {
    project_call(
        host,
        "spawn_agent",
        json!({ "spec": { "name": name, "title": name, "tools": ["notes.*"] } }),
    )
    .await;
}

/// The agents a window lists, with where they live.
async fn rows(host: &Arc<Host>) -> Vec<Value> {
    host.call("agents", json!({ "all": true }))
        .await
        .unwrap()
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn named<'a>(rows: &'a [Value], name: &str) -> Vec<&'a Value> {
    rows.iter().filter(|r| r["name"] == name).collect()
}

/// A person's message to an agent a window lists, as that window sends it to the runtime the
/// agent's chat is held on (what `mirror_op` sends).
fn send_to(row: &Value, request: &str, task: Value) -> Value {
    json!({
        "session": row["location"]["session"],
        "ref": { "location": row["location"], "kind": "project", "id": "" },
        "operation": { "kind": "submit_task", "input": {
            "agent": row["name"], "request_id": request, "task": task,
        } },
    })
}

struct Team {
    hub: Hub,
    cloud: Did,
    b: Arc<Host>,
    b_did: Did,
    a: Arc<Host>,
    a_dir: std::path::PathBuf,
    /// The hub as a place on A: the host of its address.
    place: String,
    _dirs: Vec<tempfile::TempDir>,
}

/// A hub with a cloud agent, a computer B with "scout", and a computer A with "mine", both
/// joined. A started before it joined.
async fn team() -> Team {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let cloud = Did::default();
    let tokens = Tokens::in_store(dirs[0].path());
    let owner = tokens.create("owner").unwrap();
    let (host, served) = ArkUi::new(team_runtime(dirs[0].path(), &cloud))
        .computers(setup())
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", served.port);
    let hub = Hub {
        host,
        owner: Client::new(&url, &owner),
        url,
    };
    spawn(&hub.host, "cloud").await;
    let b_did = Did::default();
    let (b, _) = serve_team(dirs[1].path(), &b_did, false).await;
    spawn(&b, "scout").await;
    let (a, _) = serve_team(dirs[2].path(), &Did::default(), false).await;
    spawn(&a, "mine").await;
    for (dir, name) in [(dirs[1].path(), "mac-b"), (dirs[2].path(), "mac-a")] {
        let code = invite(&hub).await;
        join(dir, &hub.url, &code, name).await.unwrap();
    }
    let links = hub.host.links();
    assert!(
        until(30, async || ["mac-a", "mac-b"].iter().all(|n| links
            .state(n)
            == Some(ark_interact::links::State::Ok)))
        .await,
        "both computers dial in"
    );
    let a_dir = dirs[2].path().to_path_buf();
    Team {
        hub,
        cloud,
        b,
        b_did,
        a,
        a_dir,
        place: "127.0.0.1".into(),
        _dirs: dirs,
    }
}

/// A computer served with no window hands the app its host, and dials a team joined while it
/// runs, without a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_served_computer_hands_out_its_host_and_dials_a_team_joined_later() {
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let tokens = Tokens::in_store(dirs[0].path());
    let owner = tokens.create("owner").unwrap();
    let (host, served) = ArkUi::new(team_runtime(dirs[0].path(), &Did::default()))
        .computers(setup())
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", served.port);
    let hub = Hub {
        host,
        owner: Client::new(&url, &owner),
        url,
    };
    let (opened, host) = tokio::sync::oneshot::channel();
    let serving = ArkUi::new(team_runtime(dirs[1].path(), &Did::default())).serve_with_host(
        "127.0.0.1:0",
        move |host| {
            let _ = opened.send(host);
            Ok(())
        },
    );
    let checked = async {
        let host = host.await.unwrap();
        spawn(&host, "scout").await;
        let code = invite(&hub).await;
        join(dirs[1].path(), &hub.url, &code, "mac-b")
            .await
            .unwrap();
        let links = hub.host.links();
        until(30, async || {
            links.state("mac-b") == Some(ark_interact::links::State::Ok)
        })
        .await
    };
    tokio::select! {
        ended = serving => panic!("serving ended: {ended:?}"),
        dialed = checked => assert!(dialed, "the served computer dials in"),
    }
}

/// A1, A2: after joining, with no restart, the window lists the cloud agent and the other
/// computer's agent in their places, and its own agent once.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_joined_computer_lists_the_team_without_a_restart_and_its_own_agents_once() {
    let t = team().await;
    let mut listed = Vec::new();
    let seen = until(40, async || {
        listed = rows(&t.a).await;
        !named(&listed, "cloud").is_empty() && !named(&listed, "scout").is_empty()
    })
    .await;
    assert!(seen, "the team shows in the window: {listed:#?}");
    for name in ["cloud", "scout"] {
        let row = named(&listed, name)[0];
        assert_eq!(row["place"], t.place.as_str(), "{name}: {row}");
        assert_eq!(row["mirror"], true, "{name}");
        assert_eq!(row["online"], true, "{name}");
        assert!(
            row["location"]["session"].is_string(),
            "{name} has an anchor"
        );
    }
    // The hub mirrors A's own agent too; it must not come back to A as the team's.
    assert!(
        until(20, async || !named(&rows(&t.hub.host).await, "mine")
            .is_empty())
        .await,
        "the hub mirrors the computer's agent"
    );
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let listed = rows(&t.a).await;
    let mine = named(&listed, "mine");
    assert_eq!(mine.len(), 1, "{listed:#?}");
    assert!(mine[0]["place"].is_null(), "it lives here: {}", mine[0]);
}

/// A3: a message to the other computer's agent through the hub, and to the cloud agent, runs
/// once each, though the same request arrives twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_send_through_the_hub_runs_once_on_the_other_computer_and_in_the_cloud() {
    let t = team().await;
    let mut listed = Vec::new();
    assert!(
        until(40, async || {
            listed = rows(&t.a).await;
            !named(&listed, "cloud").is_empty() && !named(&listed, "scout").is_empty()
        })
        .await
    );
    let task = json!({ "objective": "Look at the logs." });
    for (name, did) in [("scout", &t.b_did), ("cloud", &t.cloud)] {
        let row = named(&listed, name)[0];
        let payload = send_to(row, "same-request", task.clone());
        let first =
            t.a.links()
                .chat(&t.place, "chat_resource", payload.clone())
                .await
                .unwrap();
        let again =
            t.a.links()
                .chat(&t.place, "chat_resource", payload)
                .await
                .unwrap();
        assert!(first["task"].is_string(), "{name}: {first}");
        assert_eq!(first, again, "{name}: a repeat gets the first answer");
        assert!(
            until(20, async || did.runs.load(Ordering::SeqCst) >= 1).await,
            "{name} answered"
        );
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(did.runs.load(Ordering::SeqCst), 1, "{name} ran once");
    }
}

/// A raw request to the socket where this computer's streams to the hub are made.
async fn on_stream(a_dir: &Path, request: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let m = membership(a_dir).unwrap();
    let uid = std::fs::metadata(std::env::var("HOME").unwrap())
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap_or(0);
    let path = format!("/tmp/ark-{uid}/hub/{}.sock", m.computer);
    let mut s = tokio::net::UnixStream::connect(&path).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn post(path: &str, body: &Value) -> String {
    let body = body.to_string();
    format!(
        "POST {path} HTTP/1.1\r\nHost: hub\r\nContent-Type: application/json\r\nAuthorization: Bearer anything\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A5 through the real stream: whatever the computer sends, the hub serves it as a member.
/// Owner calls, a Terminal, files, settings and every other route are refused, even with an
/// owner's token in the request.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_stream_a_computer_opens_is_a_member_of_the_hub_and_nothing_more() {
    let t = team().await;
    let owner_token = t.hub.owner.clone();
    drop(owner_token);
    assert!(
        until(40, async || !named(&rows(&t.a).await, "cloud").is_empty()).await,
        "the stream works"
    );
    for (class, call, params) in [
        ("settings", "settings", json!({})),
        (
            "settings",
            "set_settings",
            json!({ "key": "x", "value": 1 }),
        ),
        ("tools", "capabilities", json!({})),
        ("tokens", "token_create", json!({ "name": "x" })),
        ("tokens", "computer_invite", json!({})),
        ("sign-ins", "chat_key", json!({})),
        ("agent delete", "agent_end", json!({ "agent": "cloud" })),
        ("a command", "command", json!({ "line": "/waiting" })),
        ("ports", "port_open", json!({ "port": 3000 })),
    ] {
        let said = on_stream(
            &t.a_dir,
            &post("/rpc", &json!({ "method": call, "params": params })),
        )
        .await;
        assert!(
            said.contains("\"ok\":false") && said.contains("not open to a computer"),
            "{class} {call}: {said}"
        );
    }
    // The screen and what the runtime trusts, through a resource call.
    let rows = rows(&t.a).await;
    let cloud = named(&rows, "cloud")[0];
    for (kind, op, input) in [
        ("picture", "computer_picture", json!({})),
        ("project", "grants", json!({})),
        ("project", "skill_package_install", json!({})),
    ] {
        let params = json!({
            "session": cloud["location"]["session"],
            "ref": { "location": cloud["location"], "kind": kind, "id": "" },
            "operation": { "kind": op, "input": input },
        });
        let said = on_stream(
            &t.a_dir,
            &post(
                "/rpc",
                &json!({ "method": "chat_resource", "params": params }),
            ),
        )
        .await;
        assert!(
            said.contains("\"ok\":false") && said.contains("not open"),
            "{kind} {op}: {said}"
        );
    }
    // No other route exists on a stream: not the page, not the client protocol, not a token.
    for request in [
        "GET /client/v1/notes HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer x\r\n\r\n".into(),
        "GET /client/v1/tasks HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer x\r\n\r\n".into(),
        format!(
            "GET /client/v1/chats/{}/changes HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer x\r\n\r\n",
            cloud["location"]["session"].as_str().unwrap()
        ),
        "GET / HTTP/1.1\r\nHost: hub\r\nConnection: close\r\n\r\n".to_string(),
        "GET /client/v1/agents HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer x\r\nConnection: close\r\n\r\n".to_string(),
        post("/client/v1/pair", &json!({})),
        post("/hub/v1/join", &json!({})),
        "GET /ports/v1/3000 HTTP/1.1\r\nHost: hub\r\nUpgrade: ark-port\r\nAuthorization: Bearer x\r\nConnection: close\r\n\r\n".to_string(),
    ] {
        let said = on_stream(&t.a_dir, &request).await;
        assert!(said.starts_with("HTTP/1.1 404"), "{request}: {said}");
    }
}

/// A6: once the computer left, or was removed, the team is gone from its window and its
/// streams are not served.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn after_leave_or_remove_the_team_is_gone_and_streams_are_refused() {
    let t = team().await;
    assert!(
        until(40, async || !named(&rows(&t.a).await, "cloud").is_empty()).await,
        "the team shows"
    );
    // The hub removes the computer: its credential ends at once.
    t.hub
        .owner
        .call(
            "computer_remove",
            json!({ "name": "mac-a", "delete_store": false, "here_only": false }),
        )
        .await
        .unwrap();
    assert!(
        until(40, async || named(&rows(&t.a).await, "cloud").is_empty()
            && named(&rows(&t.a).await, "scout").is_empty())
        .await,
        "the team leaves the window"
    );
    assert!(
        until(20, async || t.a.links().state(&t.place).is_none()).await,
        "the hub is no place any more"
    );
    assert!(membership(&t.a_dir).is_none_or(|m| m.removed));
}

/// A4: a computer answers a question the cloud agent or another computer raised, once; never a
/// question from a turn that same computer started.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_computer_answers_the_teams_questions_but_not_those_of_its_own_turns() {
    use ark_sdk::prelude::ApprovalDecision;
    let t = team().await;
    let mut listed = Vec::new();
    assert!(
        until(40, async || {
            listed = rows(&t.a).await;
            !named(&listed, "cloud").is_empty() && !named(&listed, "scout").is_empty()
        })
        .await
    );
    // Agents that ask before saving: a chat of each set to ask (ADR 0107).
    let asking = async |host: &Arc<Host>, agent: &str| -> String {
        let started =
            project_call(host, "agent_conversation_start", json!({ "agent": agent })).await;
        let chat = started["conversation"].as_str().unwrap().to_string();
        host.call(
            "chat_execution_mode",
            json!({ "session": chat, "mode": "manual", "revision": 0 }),
        )
        .await
        .unwrap();
        chat
    };
    let cloud_chat = asking(&t.hub.host, "cloud").await;
    let scout_chat = asking(&t.b, "scout").await;
    let questions = |host: &Arc<Host>| {
        let links = host.links();
        let place = t.place.clone();
        async move {
            let _ = &place;
            links
                .items()
                .into_iter()
                .filter(|i| i.is_question())
                .collect::<Vec<_>>()
        }
    };

    // 1. A turn this computer started in the cloud: its question is not this computer's.
    let own = send_to(
        named(&listed, "cloud")[0],
        "own-turn",
        json!({ "objective": "file the notes", "thread": cloud_chat }),
    );
    t.a.links()
        .chat(&t.place, "chat_resource", own)
        .await
        .unwrap();
    let mut asked = Vec::new();
    assert!(
        until(30, async || {
            asked = questions(&t.a).await;
            !asked.is_empty()
        })
        .await,
        "the question shows in the window"
    );
    let refused =
        t.a.links()
            .answer(&t.place, &asked[0].id, ApprovalDecision::AllowOnce)
            .await
            .unwrap_err();
    assert!(
        format!("{refused:#}").contains("started"),
        "a question from its own turn is refused: {refused:#}"
    );
    assert_eq!(t.hub_saves(), 0, "nothing was saved");

    // 2. The same turn through the hub to the other computer's agent.
    let through = send_to(
        named(&listed, "scout")[0],
        "own-turn-2",
        json!({ "objective": "file the notes", "thread": scout_chat }),
    );
    t.a.links()
        .chat(&t.place, "chat_resource", through)
        .await
        .unwrap();
    let mut via_hub = Vec::new();
    assert!(
        until(30, async || {
            via_hub = questions(&t.a).await;
            via_hub.iter().any(|q| q.id != asked[0].id)
        })
        .await,
        "the other computer's question shows too"
    );
    let theirs = via_hub.iter().find(|q| q.id != asked[0].id).unwrap();
    let refused =
        t.a.links()
            .answer(&t.place, &theirs.id, ApprovalDecision::AllowOnce)
            .await
            .unwrap_err();
    assert!(format!("{refused:#}").contains("started"), "{refused:#}");
    assert_eq!(t.b_did.saves.load(Ordering::SeqCst), 0);

    // 3. A question from a turn the person started on the hub itself: this computer answers.
    let person_chat = asking(&t.hub.host, "cloud").await;
    let person = project_call(
        &t.hub.host,
        "submit_task",
        json!({ "agent": "cloud", "task": { "objective": "file the notes", "thread": person_chat } }),
    )
    .await;
    assert!(person["task"].is_string(), "{person}");
    let mut fresh = Vec::new();
    assert!(
        until(30, async || {
            fresh = questions(&t.a).await;
            fresh
                .iter()
                .any(|q| q.id != asked[0].id && q.id != theirs.id)
        })
        .await
    );
    let q = fresh
        .iter()
        .find(|q| q.id != asked[0].id && q.id != theirs.id)
        .unwrap();
    let q_done = q.id.clone();
    t.a.links()
        .answer(&t.place, &q_done, ApprovalDecision::AllowOnce)
        .await
        .unwrap();
    assert!(
        until(20, async || t.hub_saves() == 1).await,
        "the step ran once after the computer allowed it"
    );

    // 4. A question of the agent this computer sent work to, though the other computer's own
    // person caused it: it may come from a subtask the hub cannot follow, so it is refused.
    let known = [asked[0].id.clone(), theirs.id.clone(), q_done.clone()];
    let fresh_question = async |host: &Arc<Host>, agent: &str| {
        let chat = asking(host, agent).await;
        project_call(
            host,
            "submit_task",
            json!({ "agent": agent, "task": { "objective": "file the notes", "thread": chat } }),
        )
        .await;
        let mut found = None;
        let shown = until(30, async || {
            found = questions(&t.a)
                .await
                .into_iter()
                .find(|q| !known.contains(&q.id) && q.agent.as_deref() == Some(agent));
            found.is_some()
        })
        .await;
        assert!(shown, "{agent}'s question shows");
        found.unwrap()
    };
    let scout_again = fresh_question(&t.b, "scout").await;
    let refused =
        t.a.links()
            .answer(&t.place, &scout_again.id, ApprovalDecision::AllowOnce)
            .await
            .unwrap_err();
    assert!(format!("{refused:#}").contains("started"), "{refused:#}");

    // 5. Another agent of that computer, never sent to from here: this computer answers, and
    // the step runs there once.
    spawn(&t.b, "other").await;
    let from_b = fresh_question(&t.b, "other").await;
    t.a.links()
        .answer(&t.place, &from_b.id, ApprovalDecision::AllowOnce)
        .await
        .unwrap();
    assert!(
        until(20, async || t.b_did.saves.load(Ordering::SeqCst) == 1).await,
        "it ran there, once"
    );
}

/// The signals the store in `dir` kept of what its person did (ADR 0166).
fn signals(dir: &Path) -> usize {
    ark_store::Store::open(dir)
        .unwrap()
        .list_records("learn_signal", None)
        .unwrap()
        .len()
}

/// ADR 0166: only the person's own window teaches an agent. A denial or a model change that a
/// joined computer makes on its hub, or the hub on a computer it holds, is served and records
/// nothing there; the person's own window, in the same place, does.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn what_another_computer_does_teaches_no_agent() {
    use ark_sdk::prelude::ApprovalDecision;
    let t = team().await;
    let (hub_dir, b_dir) = (t._dirs[0].path(), t._dirs[1].path());
    assert!(
        until(40, async || {
            let listed = rows(&t.a).await;
            !named(&listed, "cloud").is_empty() && !named(&listed, "scout").is_empty()
        })
        .await
    );
    let asking = async |host: &Arc<Host>, agent: &str| -> String {
        let started =
            project_call(host, "agent_conversation_start", json!({ "agent": agent })).await;
        let chat = started["conversation"].as_str().unwrap().to_string();
        host.call(
            "chat_execution_mode",
            json!({ "session": chat, "mode": "manual", "revision": 0 }),
        )
        .await
        .unwrap();
        chat
    };
    // The next question of `agent` that no earlier one of this test had, as `links` shows it.
    let known = std::sync::Mutex::new(Vec::<String>::new());
    let question = async |links: &ark_interact::links::Links, agent: &str| {
        let mut found = None;
        let shown = until(30, async || {
            found = links.items().into_iter().find(|i| {
                i.is_question()
                    && i.agent.as_deref() == Some(agent)
                    && !known.lock().unwrap().contains(&i.id)
            });
            found.is_some()
        })
        .await;
        assert!(shown, "{agent}'s question shows");
        let item = found.unwrap();
        known.lock().unwrap().push(item.id.clone());
        item
    };
    let ask = async |host: &Arc<Host>, agent: &str, chat: &str| {
        project_call(
            host,
            "submit_task",
            json!({ "agent": agent, "task": { "objective": "file the notes", "thread": chat } }),
        )
        .await;
    };
    let deny = |id: &str| json!({ "id": id, "decision": "deny" });

    // 1. A computer that joined this runtime denies a question of the hub's own agent.
    let cloud_chat = asking(&t.hub.host, "cloud").await;
    ask(&t.hub.host, "cloud", &cloud_chat).await;
    let asked = question(&t.a.links(), "cloud").await;
    t.a.links()
        .answer(&t.place, &asked.id, ApprovalDecision::Deny)
        .await
        .unwrap();
    assert_eq!(signals(hub_dir), 0, "a member's denial");
    // The person's own window, there, denying the next one.
    ask(&t.hub.host, "cloud", &cloud_chat).await;
    let own = question(&t.a.links(), "cloud").await;
    t.hub.host.call("approve", deny(&own.id)).await.unwrap();
    assert_eq!(signals(hub_dir), 1, "the hub's own window");

    // 2. The hub denies a question of an agent on a computer it holds, and changes the model of
    // its chat.
    let scout_chat = asking(&t.b, "scout").await;
    ask(&t.b, "scout", &scout_chat).await;
    let theirs = question(&t.hub.host.links(), "scout").await;
    t.hub
        .host
        .links()
        .answer("mac-b", &theirs.id, ApprovalDecision::Deny)
        .await
        .unwrap();
    assert_eq!(signals(b_dir), 0, "a hub's denial");
    ask(&t.b, "scout", &scout_chat).await;
    let mine = question(&t.hub.host.links(), "scout").await;
    t.b.call("approve", deny(&mine.id)).await.unwrap();
    assert_eq!(signals(b_dir), 1, "the computer's own window");

    let model = json!({ "session": scout_chat, "model": "", "spec": "ollama:other:1b" });
    t.hub
        .host
        .links()
        .chat("mac-b", "chat_model", model.clone())
        .await
        .unwrap();
    assert_eq!(signals(b_dir), 1, "a hub's model change");
    t.b.call("chat_model", model).await.unwrap();
    assert_eq!(signals(b_dir), 2, "the computer's own window");
}

/// The names of the places a window lists.
fn place_names(places: &Value) -> Vec<String> {
    places["places"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str().map(str::to_string))
        .collect()
}

/// A chat can start on the person's own computers, not on the team place or on a computer that
/// joined: neither takes `chat_new`.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_joined_computer_offers_no_place_on_its_team() {
    let t = team().await;
    let places = t.a.links();
    assert!(
        until(30, async || places.state(&t.place)
            == Some(ark_interact::links::State::Ok))
        .await,
        "the team place is linked"
    );
    let offered = place_names(&t.a.call("places", json!({})).await.unwrap());
    assert!(offered.is_empty(), "{offered:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_hub_offers_no_place_on_a_joined_computer() {
    let t = team().await;
    assert_eq!(
        t.hub.host.links().state("mac-a"),
        Some(ark_interact::links::State::Ok)
    );
    let offered = place_names(&t.hub.owner.call("places", json!({})).await.unwrap());
    assert!(offered.is_empty(), "{offered:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_joined_computers_question_offers_once_or_no() {
    use ark_sdk::prelude::ApprovalDecision::{AllowOnce, Deny};
    let t = team().await;
    let chat = project_call(
        &t.b,
        "agent_conversation_start",
        json!({ "agent": "scout" }),
    )
    .await;
    let chat = chat["conversation"].as_str().unwrap().to_string();
    t.b.call(
        "chat_execution_mode",
        json!({ "session": chat, "mode": "manual", "revision": 0 }),
    )
    .await
    .unwrap();
    project_call(
        &t.b,
        "submit_task",
        json!({ "agent": "scout", "task": { "objective": "file the notes", "thread": chat } }),
    )
    .await;
    let decisions = |items: Vec<ark_interact::attention::Item>| {
        items
            .into_iter()
            .filter(|i| i.is_question() && i.agent.as_deref() == Some("scout"))
            .map(|i| {
                i.choices
                    .into_iter()
                    .map(|c| c.decision)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let hub_links = t.hub.host.links();
    assert!(
        until(30, async || !decisions(hub_links.items()).is_empty()).await,
        "the question reaches the hub"
    );
    assert!(
        decisions(hub_links.items())[0].len() > 2,
        "the computer itself offers more than once or no"
    );

    let on_the_page = t.hub.owner.call("attention_all", json!({})).await.unwrap();
    let items: Vec<ark_interact::attention::Item> =
        serde_json::from_value(on_the_page["items"].clone()).unwrap();
    for choices in decisions(items) {
        assert_eq!(choices, vec![AllowOnce, Deny], "the hub page");
    }

    let a_links = t.a.links();
    assert!(
        until(30, async || !decisions(a_links.items()).is_empty()).await,
        "the question reaches the other computer"
    );
    let on_a = t.a.call("attention_all", json!({})).await.unwrap();
    let items: Vec<ark_interact::attention::Item> =
        serde_json::from_value(on_a["items"].clone()).unwrap();
    let seen = decisions(items);
    assert!(!seen.is_empty());
    for choices in seen {
        assert_eq!(
            choices,
            vec![AllowOnce, Deny],
            "the other computer's window"
        );
    }
}

impl Team {
    fn hub_saves(&self) -> usize {
        self.cloud.saves.load(Ordering::SeqCst)
    }
}

/// B2: the dial credential is in the app's secrets, not in `hub.json`; one an older version
/// left in the file moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_dial_credential_is_kept_in_secrets_and_leaves_hub_json() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let code = invite(&hub).await;
    let kept = MemorySecrets::default();
    let m = ark_ui::dial::join(b.path(), &kept, &hub.url, &code, "macbook")
        .await
        .unwrap();
    assert!(!m.credential.is_empty());
    let file = std::fs::read_to_string(b.path().join("hub.json")).unwrap();
    assert!(!file.contains(&m.credential), "hub.json: {file}");
    assert!(!file.contains("credential"), "hub.json: {file}");
    assert_eq!(
        ark_ui::dial::membership(b.path(), &kept)
            .unwrap()
            .credential,
        m.credential,
        "read from the secrets"
    );
    assert!(
        ark_ui::dial::membership(b.path(), &MemorySecrets::default())
            .unwrap()
            .credential
            .is_empty(),
        "without the secrets there is no credential"
    );

    // An older hub.json that holds the credential: the first read moves it.
    let old = tempfile::tempdir().unwrap();
    std::fs::write(
        old.path().join("hub.json"),
        json!({
            "url": hub.url, "computer": "c0123456789a", "credential": "old-credential",
            "token_name": "hub old",
        })
        .to_string(),
    )
    .unwrap();
    let moved = MemorySecrets::default();
    let read = ark_ui::dial::membership(old.path(), &moved).unwrap();
    assert_eq!(read.credential, "old-credential");
    let file = std::fs::read_to_string(old.path().join("hub.json")).unwrap();
    assert!(!file.contains("old-credential"), "{file}");
    assert_eq!(
        ark_ui::dial::membership(old.path(), &moved)
            .unwrap()
            .credential,
        "old-credential"
    );
    assert!(
        !a.path().join("secrets.key").exists() && !a.path().join("secrets.enc").exists(),
        "a runtime that joined nothing makes no secrets file"
    );
    assert!(ark_ui::dial::leave(b.path(), &kept).unwrap());
    assert!(
        ark_ui::dial::membership(b.path(), &kept).is_none(),
        "leaving forgets it"
    );
}

/// S6: a signed-in Mac whose account has no team still shows its own Computers list; one with
/// an account hub does not (the account lists them).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_page_hides_its_computers_only_when_the_account_lists_them() {
    use ark_account::pairing::{
        PairingAssertionVerifier, PairingVerificationError, VerifiedRuntimePairing,
    };
    use ark_ui::AccountPairing;
    struct Refuse;
    #[async_trait::async_trait]
    impl PairingAssertionVerifier for Refuse {
        async fn verify(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<VerifiedRuntimePairing, PairingVerificationError> {
            Err(PairingVerificationError::Assertion)
        }
    }
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let free = hub(a.path()).await;
    let v = free.owner.call("computers", json!({})).await.unwrap();
    assert_eq!(
        v["account_hub"], false,
        "a Mac without a team lists its own: {v}"
    );
    let tokens = Tokens::in_store(b.path());
    let owner = tokens.create("owner").unwrap();
    let pairing = AccountPairing::new("route-a", "owner", Arc::new(Refuse)).unwrap();
    let (_, served) = ArkUi::new(app(b.path()))
        .computers(setup())
        .access(Access::Tokens(tokens))
        .account_pairing(pairing)
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    let v = client.call("computers", json!({})).await.unwrap();
    assert_eq!(v["account_hub"], true, "{v}");
}

/// One computer holds at most four event streams, apart from the places of the page and the
/// phones, so it cannot starve them.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_computer_holds_four_event_streams_and_the_owner_still_gets_one() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let t = team().await;
    assert!(
        until(40, async || !named(&rows(&t.a).await, "cloud").is_empty()).await,
        "the stream works"
    );
    let m = membership(&t.a_dir).unwrap();
    let uid = std::fs::metadata(std::env::var("HOME").unwrap())
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap_or(0);
    let path = format!("/tmp/ark-{uid}/hub/{}.sock", m.computer);
    let events = "GET /events HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer x\r\n\r\n";
    let mut open = Vec::new();
    // The window's own follower may hold one already.
    let mut refused = None;
    for i in 0..8 {
        let mut s = tokio::net::UnixStream::connect(&path).await.unwrap();
        s.write_all(events.as_bytes()).await.unwrap();
        let mut head = [0u8; 12];
        s.read_exact(&mut head).await.unwrap();
        if String::from_utf8_lossy(&head).contains("503") {
            refused = Some(i);
            break;
        }
        open.push(s);
    }
    let refused = refused.expect("a fifth stream is refused");
    assert!(open.len() <= 4 && refused <= 4, "{} open", open.len());
    // The owner's own stream on the hub still opens.
    let owner = ark_os::http::client()
        .get(format!("{}/health", t.hub.url))
        .send()
        .await
        .unwrap();
    assert!(owner.status().is_success());
    let mut s = tokio::net::TcpStream::connect(t.hub.url.trim_start_matches("http://"))
        .await
        .unwrap();
    let token = hub_owner_token(&t);
    s.write_all(
        format!("GET /events HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer {token}\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut head = [0u8; 12];
    s.read_exact(&mut head).await.unwrap();
    assert!(String::from_utf8_lossy(&head).contains("200"), "{head:?}");
}

fn hub_owner_token(t: &Team) -> String {
    Tokens::in_store(t._dirs[0].path())
        .create("second owner")
        .unwrap()
}

/// Leaving the hub takes its mirrors out of the computer's window and its place away.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn leaving_the_hub_clears_its_mirrors_from_the_computer() {
    let t = team().await;
    assert!(
        until(40, async || {
            let listed = rows(&t.a).await;
            !named(&listed, "cloud").is_empty() && !named(&listed, "scout").is_empty()
        })
        .await,
        "the team shows"
    );
    assert!(leave(&t.a_dir).unwrap());
    assert!(
        until(40, async || {
            let listed = rows(&t.a).await;
            named(&listed, "cloud").is_empty()
                && named(&listed, "scout").is_empty()
                && t.a.links().state(&t.place).is_none()
        })
        .await,
        "the mirrors and the place go"
    );
    let listed = rows(&t.a).await;
    assert_eq!(named(&listed, "mine").len(), 1, "its own agent stays");
}

/// Repeats of one send that arrive together run once and get one answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn repeats_of_a_send_that_arrive_together_get_one_answer() {
    let t = team().await;
    let mut listed = Vec::new();
    assert!(
        until(40, async || {
            listed = rows(&t.a).await;
            !named(&listed, "scout").is_empty()
        })
        .await
    );
    let payload = send_to(
        named(&listed, "scout")[0],
        "together",
        json!({ "objective": "Look." }),
    );
    let links = t.a.links();
    let calls = (0..6).map(|_| links.chat(&t.place, "chat_resource", payload.clone()));
    let answers = futures::future::join_all(calls).await;
    let first = answers[0].as_ref().unwrap().clone();
    assert!(
        answers.iter().all(|a| a.as_ref().unwrap() == &first),
        "{answers:?}"
    );
    assert!(until(20, async || t.b_did.runs.load(Ordering::SeqCst) >= 1).await);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(t.b_did.runs.load(Ordering::SeqCst), 1);
}

// ---------------------------------------------------------------------------------------------
// Files, Terminal and Browser of an agent from any device (ADR 0138, amended 2026-12-03).

/// A joined computer with one agent, the hub token's client on it, and the chat that anchors
/// its project.
struct Anchored {
    hub: Hub,
    laptop: Arc<Host>,
    url: String,
    as_hub: Client,
    session: String,
    location: Value,
    _dirs: Vec<tempfile::TempDir>,
}

async fn anchored() -> Anchored {
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let hub = hub(dirs[0].path()).await;
    let (laptop, url) = computer_at(dirs[1].path()).await;
    project_call(
        &laptop,
        "spawn_agent",
        json!({ "spec": { "name": "scout", "title": "Scout" } }),
    )
    .await;
    let code = invite(&hub).await;
    join(dirs[1].path(), &hub.url, &code, "laptop")
        .await
        .unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state("laptop")
            == Some(ark_interact::links::State::Ok))
        .await,
        "the hub follows the computer: {:?}",
        links.shown()
    );
    let as_hub = Client::new(&url, &hub_token(&hub, "laptop"));
    let listed = as_hub
        .call("hub_agents", json!({ "origin": "elsewhere" }))
        .await
        .unwrap();
    let project = listed[0]["project"].as_str().unwrap().to_string();
    let session = listed[0]["session"].as_str().unwrap().to_string();
    let runtime = laptop.call("hello", json!({})).await.unwrap()["runtime"]
        .as_str()
        .unwrap()
        .to_string();
    Anchored {
        hub,
        laptop,
        url,
        as_hub,
        location: json!({ "runtime": runtime, "project": project, "session": session }),
        session,
        _dirs: dirs,
    }
}

impl Anchored {
    /// What the hub sends the computer for one operation on its anchor chat.
    fn params(&self, kind: &str, id: &str, operation: &str, input: Value) -> Value {
        json!({
            "session": self.session,
            "ref": { "location": self.location, "kind": kind, "id": id },
            "operation": { "kind": operation, "input": input },
        })
    }

    async fn resource(
        &self,
        kind: &str,
        id: &str,
        operation: &str,
        input: Value,
    ) -> anyhow::Result<Value> {
        self.as_hub
            .call("chat_resource", self.params(kind, id, operation, input))
            .await
    }

    /// The folder the agent's project works in on the computer.
    async fn root(&self) -> std::path::PathBuf {
        let listed = self
            .resource("file", "", "files", json!({ "path": "" }))
            .await
            .unwrap();
        std::path::PathBuf::from(listed["root"].as_str().unwrap())
    }
}

/// Read a Terminal until `wanted` shows in its output.
async fn terminal_shows(
    mut read: impl AsyncFnMut(u64) -> anyhow::Result<Value>,
    wanted: &str,
) -> String {
    let (mut seen, mut after) = (String::new(), 0);
    for _ in 0..80 {
        let v = read(after).await.unwrap();
        seen.push_str(v["data"].as_str().unwrap_or(""));
        after = v["cursor"].as_u64().unwrap_or(after);
        if seen.contains(wanted) {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("`{wanted}` never showed: {seen:?}");
}

/// D1: the page of the runtime a computer joined opens the agent's Files, Terminal and
/// Browser on that computer, through the hub's own page call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_opens_a_joined_computers_files_terminal_and_browser() {
    let a = anchored().await;
    let rows = a
        .hub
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
    let page = |kind: &str, id: &str, operation: &str, input: Value| {
        let owner = a.hub.owner.clone();
        let (kind, id, operation) = (kind.to_string(), id.to_string(), operation.to_string());
        let location = row["location"].clone();
        async move {
            owner
                .call(
                    "resource",
                    json!({
                        "ref": { "location": location, "kind": kind, "id": id },
                        "operation": { "kind": operation, "input": input },
                    }),
                )
                .await
        }
    };

    // Files: list, save, read back, and the computer has the change.
    let listed = page("file", "", "files", json!({ "path": "" }))
        .await
        .unwrap();
    let root = std::path::PathBuf::from(listed["root"].as_str().unwrap());
    page(
        "file",
        "notes.md",
        "file_write",
        json!({ "text": "from the page" }),
    )
    .await
    .unwrap();
    let read = page("file", "notes.md", "file_read", json!({}))
        .await
        .unwrap();
    assert_eq!(read["text"], "from the page", "{read}");
    assert_eq!(
        std::fs::read_to_string(root.join("notes.md")).unwrap(),
        "from the page"
    );

    // Terminal: a shell in the project folder on the computer.
    let opened = page(
        "terminal",
        "",
        "terminal_open",
        json!({ "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let id = opened["ref"]["id"].as_str().unwrap().to_string();
    let generation = opened["generation"].as_str().unwrap().to_string();
    page(
        "terminal",
        &id,
        "terminal_write",
        json!({ "data": "pwd\r" }),
    )
    .await
    .unwrap();
    let name = root.file_name().unwrap().to_string_lossy().to_string();
    terminal_shows(
        async |after| {
            page(
                "terminal",
                &id,
                "terminal_read",
                json!({ "generation": generation, "after": after }),
            )
            .await
        },
        &name,
    )
    .await;

    // Browser: the call reaches the computer, which answers for its own browser.
    let answer = page(
        "browser",
        "",
        "browser_open",
        json!({ "url": "http://localhost:1" }),
    )
    .await;
    if let Err(error) = answer {
        assert!(
            !error.to_string().contains("not open to"),
            "the hub's browser call was refused: {error}"
        );
    }
}

/// The computer's own rules still hold: a path outside the project folder is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_cannot_leave_the_project_folder() {
    let a = anchored().await;
    let root = a.root().await;
    let outside = root.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("link.txt")).unwrap();
    let mut paths = vec!["../outside.txt".to_string(), outside.display().to_string()];
    #[cfg(unix)]
    paths.push("link.txt".to_string());
    for path in paths {
        let read = a
            .resource("file", &path, "file_read", json!({}))
            .await
            .map(|v| v.to_string());
        assert!(
            read.as_ref().is_err() || !read.as_ref().unwrap().contains("secret"),
            "{path}: {read:?}"
        );
        let write = a
            .resource("file", &path, "file_write", json!({ "text": "changed" }))
            .await;
        assert!(write.is_err(), "{path}: {write:?}");
    }
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "secret");
}

/// ComputerPicture (the screen) stays refused, with chat authority on an anchor.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_cannot_capture_the_screen() {
    let a = anchored().await;
    for (kind, operation) in [("picture", "computer_picture"), ("extension", "extension")] {
        let error = a
            .resource(kind, "x", operation, json!({ "app": "Mail" }))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("not open to the runtime this computer joined"),
            "{kind} {operation}: {error}"
        );
    }
}

/// An agent's own chat is not an anchor: the changes made in it are not read through it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_cannot_read_the_changes_of_an_agents_own_chat() {
    let a = anchored().await;
    let started = project_call(
        &a.laptop,
        "agent_conversation_start",
        json!({ "agent": "scout" }),
    )
    .await;
    let mut location = a.location.clone();
    location["session"] = started["conversation"].clone();
    for (session, refusal) in [
        (
            &location["session"],
            "not open to the runtime this computer joined",
        ),
        (&a.location["session"], "belongs to another chat"),
    ] {
        let error = a
            .as_hub
            .call(
                "chat_resource",
                json!({
                    "session": session,
                    "ref": { "location": location, "kind": "artifact", "id": "0" },
                    "operation": { "kind": "artifact", "input": {} },
                }),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(refusal), "{error}");
    }
}

/// A hub token cannot lower the chats of this computer's agents (ADR 0175): that crosses only
/// from the person's own link.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_cannot_lower_the_chats_of_this_computers_agents() {
    let a = anchored().await;
    let error = a
        .resource(
            "project",
            "",
            "lower_agents",
            json!({
                "id": "00000000000000000000000000000001",
                "by": { "agent": "lead", "chat": "General" },
                "issued_ms": 0,
                "items": [],
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("not open to the runtime this computer joined"),
        "{error}"
    );
}

/// What a move brings counts as the person's own (ADR 0114): the hub makes no call of one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_cannot_move_an_agent_to_or_from_this_computer() {
    let a = anchored().await;
    let error = a
        .resource(
            "project",
            "",
            "agent_carry",
            json!({ "call": "hold", "id": "one", "agent": "lead", "to": "hub" }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("not open to the runtime this computer joined"),
        "{error}"
    );
}

/// The hub subscribes to Terminal, process and file events of its anchor, then a Terminal of a
/// project the hub does not anchor prints: the hub hears none of it. What the hub opened on its
/// anchor reaches the hub.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computers_own_terminal_bytes_never_reach_the_hub() {
    let a = anchored().await;
    for kind in ["terminal", "process", "file"] {
        a.resource(kind, "", "subscribe", json!({})).await.unwrap();
    }
    let mut heard = a.as_hub.events().await.unwrap();
    a.laptop
        .call("add_project", json!({ "name": "Elsewhere" }))
        .await
        .unwrap();
    let own = a.laptop.call("summary", json!({})).await.unwrap()["location"].clone();
    assert_ne!(own["project"], a.location["project"], "another project");
    assert_ne!(own["session"], json!(a.session));
    let opened = a
        .laptop
        .call(
            "resource",
            json!({
                "ref": { "location": own, "kind": "terminal", "id": "" },
                "operation": { "kind": "terminal_open", "input": {} },
            }),
        )
        .await
        .unwrap();
    a.laptop
        .call(
            "resource",
            json!({
                "ref": { "location": own, "kind": "terminal", "id": opened["ref"]["id"] },
                "operation": { "kind": "terminal_write", "input": { "data": "echo not-for-the-hub\r" } },
            }),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    while let Ok(ev) = heard.try_recv() {
        assert!(
            !matches!(ev["kind"].as_str(), Some("term" | "proc" | "files_changed")),
            "the hub heard another project's event: {ev}"
        );
    }
    let opened = a
        .resource("terminal", "", "terminal_open", json!({}))
        .await
        .unwrap();
    let id = opened["ref"]["id"].as_str().unwrap().to_string();
    a.resource(
        "terminal",
        &id,
        "terminal_write",
        json!({ "data": "echo heard-by-the-hub\r" }),
    )
    .await
    .unwrap();
    let heard_it = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = heard.recv().await {
            if ev["kind"] == "term" && ev["ref"]["location"]["session"] == json!(a.session) {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(heard_it, "the hub hears the Terminal of its anchor");
}

/// A computer that joins again is the same one: the agents and chats the hub has there go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_that_joins_again_keeps_its_agents_and_chats() {
    let a = anchored().await;
    let store = a._dirs[1].path();
    let agents = json!({ "all": true });
    let before = a.hub.owner.call("agents", agents.clone()).await.unwrap();
    assert!(before.to_string().contains("scout"), "{before}");
    let id = membership(store).unwrap().computer;
    let code = invite(&a.hub).await;
    let again = join(store, &a.hub.url, &code, "laptop").await.unwrap();
    assert_eq!(again.computer, id);
    let names: Vec<_> = computers(&a.hub).await;
    assert_eq!(names.len(), 1, "{names:?}");
    assert_eq!(names[0]["name"], "laptop");
    tokio::time::sleep(Duration::from_secs(4)).await;
    let known = until(30, async || {
        let now = a.hub.owner.call("agents", agents.clone()).await.unwrap();
        now.to_string().contains("scout")
    });
    assert!(known.await, "its agent is still listed");
    let links = a.hub.host.links();
    let op = a.params("file", "", "files", json!({ "path": "" }));
    let reached = until(30, async || {
        links
            .chat("laptop", "chat_resource", op.clone())
            .await
            .is_ok()
    });
    assert!(reached.await, "the chat there answers the hub");
}

/// A join of the computer of `store` whose answer never reached it: what the hub answered, and the
/// `token` the computer sent.
async fn lost_join(hub: &Hub, store: &Path) -> Value {
    let token = Tokens::in_store(store).create_hub("hub lost").unwrap();
    let was = membership(store).unwrap().credential;
    let body = json!({ "code": invite(hub).await, "name": "laptop", "token": token, "was": was });
    let sent = reqwest::Client::new()
        .post(format!("{}{}", hub.url, ark_ui::dial::JOIN_PATH))
        .json(&body);
    let mut answer: Value = sent.send().await.unwrap().json().await.unwrap();
    answer["token"] = json!(token);
    Tokens::in_store(store).revoke("hub lost").unwrap();
    answer
}

/// The hub lists the agent of `a`'s computer once and reaches its chat.
async fn has_its_agents_and_chats(a: &Anchored) -> bool {
    let op = a.params("file", "", "files", json!({ "path": "" }));
    until(30, async || {
        let agents = a.hub.owner.call("agents", json!({ "all": true })).await;
        let links = a.hub.host.links();
        agents.unwrap().to_string().contains("scout")
            && computers(&a.hub).await.len() == 1
            && links
                .chat("laptop", "chat_resource", op.clone())
                .await
                .is_ok()
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_again_whose_answer_was_lost_leaves_the_place_and_the_next_one_takes_it() {
    let a = anchored().await;
    let (hub_dir, store) = (a._dirs[0].path(), a._dirs[1].path());
    let before = membership(store).unwrap();
    let check = |credential: &str| Tokens::in_store(hub_dir).check_computer(credential);
    let live = ComputerCheck::Live(before.computer.clone());

    let lost = lost_join(&a.hub, a._dirs[1].path()).await;
    assert_eq!(lost["computer"], json!(before.computer));
    let lost = lost["credential"].as_str().unwrap();
    assert_eq!(check(&before.credential), live, "the old one still works");
    assert!(has_its_agents_and_chats(&a).await, "with nothing done");

    let code = invite(&a.hub).await;
    let again = join(store, &a.hub.url, &code, "laptop").await.unwrap();
    assert_eq!(again.computer, before.computer);
    assert_eq!(
        check(lost),
        ComputerCheck::Unknown,
        "nobody has the lost one"
    );
    let ended = until(30, async || {
        check(&before.credential) == ComputerCheck::Unknown
    });
    assert!(ended.await, "the old one ends once the new one dialed");
    assert_eq!(check(&again.credential), live);
    assert!(has_its_agents_and_chats(&a).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_again_that_cannot_be_saved_leaves_the_place_the_computer_had() {
    let a = anchored().await;
    let store = a._dirs[1].path();
    let before = membership(store).unwrap();
    let blocked = store.join("hub.json.tmp");
    std::fs::create_dir(&blocked).unwrap();
    let code = invite(&a.hub).await;
    assert!(join(store, &a.hub.url, &code, "laptop").await.is_err());
    std::fs::remove_dir(&blocked).unwrap();
    assert_eq!(membership(store).unwrap(), before);
    assert!(has_its_agents_and_chats(&a).await);

    let code = invite(&a.hub).await;
    let again = join(store, &a.hub.url, &code, "laptop").await.unwrap();
    assert_eq!(again.computer, before.computer);
    assert!(has_its_agents_and_chats(&a).await);
}

/// Secrets where the token of the computer `laptop` cannot be read while `locked`.
#[derive(Default)]
struct Locks {
    kept: MemorySecrets,
    locked: std::sync::atomic::AtomicBool,
}

impl Secrets for Locks {
    fn get(&self, key: &str) -> Result<Option<String>, ConnectError> {
        if key == "computer:laptop" && self.locked.load(Ordering::SeqCst) {
            return Err(ConnectError::Secrets("locked".into()));
        }
        self.kept.get(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), ConnectError> {
        self.kept.set(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), ConnectError> {
        self.kept.delete(key)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_first_dial_that_fails_at_the_hub_is_done_by_the_next_one() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let secrets = Arc::new(Locks::default());
    let hub = hub_keeping(a.path(), secrets.clone()).await;
    let code = invite(&hub).await;
    let before = join(b.path(), &hub.url, &code, "laptop").await.unwrap();
    let new = lost_join(&hub, b.path()).await;
    let dial = async || {
        let request = reqwest::Client::new()
            .get(format!("{}{}", hub.url, ark_ui::dial::PATH))
            .header("ark-dial", "1")
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .bearer_auth(new["credential"].as_str().unwrap());
        request.send().await.is_ok_and(|r| r.status() == 101)
    };
    let old = || Tokens::in_store(a.path()).check_computer(&before.credential);
    secrets.locked.store(true, Ordering::SeqCst);
    assert!(!dial().await);
    assert_eq!(old(), ComputerCheck::Live(before.computer.clone()));

    secrets.locked.store(false, Ordering::SeqCst);
    assert!(dial().await);
    assert_eq!(hub_token(&hub, "laptop"), new["token"].as_str().unwrap());
    assert_eq!(old(), ComputerCheck::Unknown);
}

/// Two credentials are live between a join and its first dial: removing the computer ends both.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_removed_between_its_join_and_its_first_dial_has_no_way_back() {
    let a = anchored().await;
    let (hub_dir, store) = (a._dirs[0].path(), a._dirs[1].path());
    let before = membership(store).unwrap();
    let lost = lost_join(&a.hub, a._dirs[1].path()).await;
    let lost = lost["credential"].as_str().unwrap();
    assert!(ark_ui::computers::remove_joined(hub_dir, &before.computer).unwrap());
    for credential in [before.credential.as_str(), lost] {
        let said = Tokens::in_store(hub_dir).check_computer(credential);
        assert_eq!(said, ComputerCheck::Removed);
        let dial = reqwest::Client::new()
            .get(format!("{}{}", a.hub.url, ark_ui::dial::PATH))
            .header("ark-dial", "1")
            .bearer_auth(credential);
        let refused = dial.send().await.unwrap();
        assert_eq!(refused.status(), 401);
        assert!(refused.text().await.unwrap().contains("removed"));
        let _ = Tokens::in_store(store).revoke("hub back");
        let token = Tokens::in_store(store).create_hub("hub back").unwrap();
        let body = json!({ "code": invite(&a.hub).await, "name": "back", "token": token, "was": credential });
        let sent = reqwest::Client::new()
            .post(format!("{}{}", a.hub.url, ark_ui::dial::JOIN_PATH))
            .json(&body);
        let answer: Value = sent.send().await.unwrap().json().await.unwrap();
        assert_ne!(answer["computer"], json!(before.computer));
    }
}

/// Leave drops what the hub subscribed to: a computer that joins later (the same hub again)
/// hears nothing it did not open.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_leave_and_a_new_join_the_hub_hears_only_what_it_opens() {
    let a = anchored().await;
    for kind in ["terminal", "process", "file"] {
        a.resource(kind, "", "subscribe", json!({})).await.unwrap();
    }
    assert!(leave(a._dirs[1].path()).unwrap());
    assert!(
        until(30, async || a.hub.host.links().state("laptop")
            != Some(ark_interact::links::State::Ok))
        .await,
        "the computer left"
    );
    let code = invite(&a.hub).await;
    join(a._dirs[1].path(), &a.hub.url, &code, "laptop")
        .await
        .unwrap();
    assert!(
        until(30, async || a.hub.host.links().state("laptop 2")
            == Some(ark_interact::links::State::Ok))
        .await,
        "the computer joined again, named for the hub as laptop 2"
    );
    let again = Client::new(&a.url, &hub_token(&a.hub, "laptop 2"));
    let mut heard = again.events().await.unwrap();
    // The person works in the project the hub anchored; its terminal prints.
    let own = a.laptop.call("summary", json!({})).await.unwrap()["location"].clone();
    assert_eq!(
        own["project"], a.location["project"],
        "the anchored project"
    );
    let opened = a
        .laptop
        .call(
            "resource",
            json!({
                "ref": { "location": own, "kind": "terminal", "id": "" },
                "operation": { "kind": "terminal_open", "input": {} },
            }),
        )
        .await
        .unwrap();
    a.laptop
        .call(
            "resource",
            json!({
                "ref": { "location": own, "kind": "terminal", "id": opened["ref"]["id"] },
                "operation": { "kind": "terminal_write", "input": { "data": "echo after-leave\r" } },
            }),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    while let Ok(ev) = heard.try_recv() {
        assert!(
            !matches!(ev["kind"].as_str(), Some("term" | "proc" | "files_changed")),
            "the hub heard what it did not open: {ev}"
        );
    }
}

/// Files, Terminal, Browser and results open on the chats a computer anchors for the hub, and
/// on no other chat of the person's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_opens_resources_only_on_its_anchors() {
    let a = anchored().await;
    let own = a.laptop.call("summary", json!({})).await.unwrap()["location"].clone();
    let own_session = own["session"].as_str().unwrap().to_string();
    assert_ne!(own_session, a.session);
    for (kind, operation) in [
        ("terminal", "terminal_open"),
        ("file", "files"),
        ("browser", "browser_open"),
        ("artifact", "artifacts"),
    ] {
        let error = a
            .as_hub
            .call(
                "chat_resource",
                json!({
                    "session": own_session,
                    "ref": { "location": own, "kind": kind, "id": "" },
                    "operation": { "kind": operation, "input": {} },
                }),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("not open to the runtime this computer joined"),
            "{kind} {operation} on the person's own chat: {error}"
        );
    }
    // The reference must name the chat it is sent on.
    let mut elsewhere = a.params("file", "", "files", json!({ "path": "" }));
    elsewhere["session"] = json!(own_session);
    let error = a
        .as_hub
        .call("chat_resource", elsewhere)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("another chat"), "{error}");
    // The anchor itself opens.
    a.resource("file", "", "files", json!({ "path": "" }))
        .await
        .unwrap();
    // The operations on the project that a hub always had still work on any chat.
    a.as_hub
        .call(
            "chat_resource",
            json!({
                "session": own_session,
                "ref": { "location": own, "kind": "project", "id": "" },
                "operation": { "kind": "agents", "input": {} },
            }),
        )
        .await
        .unwrap();
}

/// After Leave the computer opens nothing for the runtime it left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_leave_files_are_refused() {
    let a = anchored().await;
    a.resource("file", "", "files", json!({ "path": "" }))
        .await
        .unwrap();
    let page = json!({
        "ref": { "location": a.location, "kind": "file", "id": "" },
        "operation": { "kind": "files", "input": { "path": "" } },
    });
    a.hub
        .owner
        .call("agents", json!({ "all": true }))
        .await
        .unwrap();
    a.hub.owner.call("resource", page.clone()).await.unwrap();
    assert!(leave(a._dirs[1].path()).unwrap());
    assert!(
        a.resource("file", "", "files", json!({ "path": "" }))
            .await
            .is_err(),
        "the hub token ended"
    );
    let opened = a.hub.owner.call("resource", page).await;
    assert!(
        opened.is_err(),
        "the page's next file open fails: {opened:?}"
    );
}

/// Leave closes the Terminals the hub opened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_leave_closes_hub_terminals_and_browsers() {
    let a = anchored().await;
    let opened = a
        .resource("terminal", "", "terminal_open", json!({}))
        .await
        .unwrap();
    assert_eq!(opened["reattached"], false, "{opened}");
    let id = opened["ref"]["id"].as_str().unwrap().to_string();
    let generation = opened["generation"].as_str().unwrap().to_string();
    let read = async || {
        a.laptop
            .call(
                "resource",
                json!({
                    "ref": { "location": a.location, "kind": "terminal", "id": id },
                    "operation": { "kind": "terminal_read", "input": { "generation": generation, "after": 0 } },
                }),
            )
            .await
    };
    read().await.unwrap();
    assert!(leave(a._dirs[1].path()).unwrap());
    assert!(
        until(20, async || read().await.is_err()).await,
        "the terminal the hub opened closes on Leave"
    );
}

/// A shell the person already had is not the hub's to close: Leave leaves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_leave_keeps_the_terminal_the_person_already_had() {
    let a = anchored().await;
    let own = a.laptop.call("summary", json!({})).await.unwrap()["location"].clone();
    let had = a
        .laptop
        .call(
            "resource",
            json!({
                "ref": { "location": own, "kind": "terminal", "id": "" },
                "operation": { "kind": "terminal_open", "input": {} },
            }),
        )
        .await
        .unwrap();
    let opened = a
        .resource("terminal", "", "terminal_open", json!({}))
        .await
        .unwrap();
    assert_eq!(opened["reattached"], true, "the project's shell is shared");
    assert_eq!(opened["ref"]["id"], had["ref"]["id"]);
    assert!(leave(a._dirs[1].path()).unwrap());
    tokio::time::sleep(Duration::from_secs(5)).await;
    a.laptop
        .call(
            "resource",
            json!({
                "ref": { "location": own, "kind": "terminal", "id": had["ref"]["id"] },
                "operation": { "kind": "terminal_read", "input": { "generation": had["generation"], "after": 0 } },
            }),
        )
        .await
        .unwrap();
}

/// What a Mac window sends the runtime it joined for an operation on an agent's chat.
fn member_params(row: &Value, kind: &str, id: &str, operation: &str, input: Value) -> Value {
    json!({
        "session": row["location"]["session"],
        "ref": { "location": row["location"], "kind": kind, "id": id },
        "operation": { "kind": operation, "input": input },
    })
}

/// A wait for the window of `t.a` to list the cloud agent, B's "scout" and nothing less.
async fn team_listed(t: &Team) -> Vec<Value> {
    let mut listed = Vec::new();
    assert!(
        until(40, async || {
            listed = rows(&t.a).await;
            !named(&listed, "cloud").is_empty() && !named(&listed, "scout").is_empty()
        })
        .await,
        "the team shows: {listed:#?}"
    );
    listed
}

/// D1 for a Mac window: Files of a cloud agent, and the Terminal of an agent of another
/// computer, as for its own agents.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_member_opens_a_cloud_agents_files_and_another_computers_terminal() {
    let t = team().await;
    let listed = team_listed(&t).await;
    let links = t.a.links();
    let call = |row: &Value, kind: &str, id: &str, operation: &str, input: Value| {
        let (links, place) = (links.clone(), t.place.clone());
        let params = member_params(row, kind, id, operation, input);
        async move { links.chat(&place, "chat_resource", params).await }
    };

    let cloud = named(&listed, "cloud")[0];
    call(
        cloud,
        "file",
        "team.md",
        "file_write",
        json!({ "text": "from a window" }),
    )
    .await
    .unwrap();
    let read = call(cloud, "file", "team.md", "file_read", json!({}))
        .await
        .unwrap();
    assert_eq!(read["text"], "from a window", "{read}");

    let scout = named(&listed, "scout")[0];
    let opened = call(scout, "terminal", "", "terminal_open", json!({}))
        .await
        .unwrap();
    let id = opened["ref"]["id"].as_str().unwrap().to_string();
    let generation = opened["generation"].as_str().unwrap().to_string();
    call(
        scout,
        "terminal",
        &id,
        "terminal_write",
        json!({ "data": "echo member-terminal-ok\r" }),
    )
    .await
    .unwrap();
    terminal_shows(
        async |after| {
            call(
                scout,
                "terminal",
                &id,
                "terminal_read",
                json!({ "generation": generation, "after": after }),
            )
            .await
        },
        "member-terminal-ok",
    )
    .await;

    let error = call(scout, "picture", "x", "computer_picture", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("not open"), "{error}");
}

/// ADR 0170: what the person does with an agent works the same from any window, wherever the
/// agent runs: the runtime they joined ("cloud") or another of their computers ("scout").
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_persons_work_on_the_team_is_done_from_any_window() {
    let t = team().await;
    let listed = team_listed(&t).await;
    for name in ["cloud", "scout"] {
        let row = named(&listed, name)[0];
        let project = row["project"].as_str().unwrap();
        let place = row["place"].as_str().unwrap();
        let folder = async |call: &str, op: &str, input: Value| {
            t.a.call(
                call,
                json!({ "project": project, "place": place, "op": op, "input": input }),
            )
            .await
            .unwrap_or_else(|e| panic!("{name} {call} {op}: {e}"))
        };

        // A task and a note: made, changed, removed.
        let item = folder(
            "folder_board",
            "add",
            json!({ "title": "Call the bank", "owner": name }),
        )
        .await;
        let item = item["id"].as_str().unwrap();
        folder(
            "folder_board",
            "change",
            json!({ "item": item, "change": { "title": "Call the bank today" } }),
        )
        .await;
        let board = folder("folder_board", "list", json!({})).await;
        assert!(
            board["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["title"] == "Call the bank today"),
            "{name}: {board}"
        );
        folder("folder_board", "remove", json!({ "item": item })).await;
        let page = folder("folder_board", "board_add", json!({ "goal": "Launch" })).await;
        let page = page["id"].as_str().unwrap();
        folder(
            "folder_board",
            "board_change",
            json!({ "board": page, "change": { "goal": "Launch plan", "folder": "Work" } }),
        )
        .await;
        folder("folder_board", "board_remove", json!({ "board": page })).await;

        // A section: offered, saved, written once, undone.
        let shape = json!({ "id": "new", "title": "Clients", "fields": [{ "id": "name", "label": "Name", "kind": "text" }] });
        let offered = folder(
            "folder_sections",
            "offer",
            json!({ "proposal": "new", "shape": shape }),
        )
        .await;
        let offer = json!({ "offer": offered["offer"]["id"] });
        let saved = folder("folder_sections", "save", offer).await;
        let section = saved["section"]["id"].as_str().unwrap();
        let write = json!({ "key": "k", "ops": [{ "op": "add", "section": section, "row": "k-0", "values": { "name": { "text": "Ana" } } }] });
        for _ in 0..2 {
            let wrote = folder("folder_sections", "write", write.clone()).await;
            assert_eq!(wrote, json!({}), "{name}");
        }
        let listed = folder("folder_sections", "list", json!({})).await;
        assert_eq!(listed["sections"][0]["rows"], 1, "{name}: {listed}");
        folder("folder_sections", "undo_write", json!({ "key": "k" })).await;
        let left = folder("folder_sections", "rows", json!({ "section": section })).await;
        assert_eq!(left["rows"], json!([]), "{name}");

        // A document there is found from here, and the chat it names opens it.
        let file = async |session: &Value, kind: &str, input: Value| {
            let mut location = row["location"].clone();
            location["session"] = session.clone();
            t.a.call(
                "resource",
                json!({ "ref": { "location": location, "kind": "file", "id": "Offer.md" },
                    "operation": { "kind": kind, "input": input } }),
            )
            .await
            .unwrap_or_else(|e| panic!("{name} {kind}: {e}"))
        };
        file(&listed["chat"], "file_write", json!({ "text": "# Offer" })).await;
        let found = json!({ "project": project, "place": place, "search": "offer" });
        let found = t.a.call("folder_documents", found).await.unwrap();
        assert_eq!(found["documents"][0]["path"], "Offer.md", "{name}: {found}");
        file(&found["documents"][0]["session"], "file_read", json!({})).await;

        // A schedule: made, changed, deleted.
        let made = folder(
            "folder_schedule",
            "set",
            json!({ "agent": name, "objective": "Read the mail", "when": { "every_minutes": 60 } }),
        )
        .await;
        let schedule = made["id"].as_str().unwrap();
        folder(
            "folder_schedule",
            "set",
            json!({ "schedule": schedule, "objective": "Read the mail and answer" }),
        )
        .await;
        let kept = folder("folder_schedule", "list", json!({})).await;
        assert_eq!(
            kept[0]["objective"], "Read the mail and answer",
            "{name}: {kept}"
        );
        folder("folder_schedule", "delete", json!({ "schedule": schedule })).await;

        // A new agent in that project, made there and listed here.
        let helper = format!("{name}-helper");
        t.a.call(
            "resource",
            json!({
                "session": row["location"]["session"],
                "ref": { "location": row["location"], "kind": "project", "id": "" },
                "operation": { "kind": "spawn_agent", "input": { "spec": { "name": helper, "role": "helps" } } },
            }),
        )
        .await
        .unwrap_or_else(|e| panic!("new agent beside {name}: {e}"));
        assert!(
            until(40, async || !named(&rows(&t.a).await, &helper).is_empty()).await,
            "{helper} is listed here"
        );

        // Delete, Undo: the call that said "not open to a computer that joined".
        let agent = json!({ "project": project, "agent": name });
        t.a.call("agent_end", agent.clone())
            .await
            .unwrap_or_else(|e| panic!("delete {name}: {e}"));
        assert!(
            until(40, async || named(&rows(&t.a).await, name).is_empty()).await,
            "{name} is gone here"
        );
        t.a.call("agent_restore", agent)
            .await
            .unwrap_or_else(|e| panic!("undo {name}: {e}"));
        assert!(
            until(40, async || !named(&rows(&t.a).await, name).is_empty()).await,
            "{name} is back here"
        );
    }
}

/// ADR 0147: the chat of an agent on another computer does from this window what a local one
/// does: it draws, lists its chats in Recent chats, takes a message, takes one more while the
/// agent works, and is stopped and resumed. On the joined runtime ("cloud") and on another
/// computer ("scout").
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_chat_of_a_team_agent_works_from_the_window_as_a_local_one() {
    let t = team().await;
    let listed = team_listed(&t).await;
    for name in ["cloud", "scout"] {
        let row = named(&listed, name)[0];
        let op = async |operation: &str, input: Value| {
            t.a.call(
                "resource",
                json!({
                    "ref": { "location": row["location"], "kind": "project", "id": "" },
                    "operation": { "kind": operation, "input": input },
                }),
            )
            .await
        };
        let done = async |operation: &str, input: Value| {
            op(operation, input)
                .await
                .unwrap_or_else(|e| panic!("{name} {operation}: {e}"))
        };
        done("graph", json!({})).await;
        done("schedules", json!({})).await;
        done("orch_events", json!({ "after": 0, "limit": 50 })).await;
        done("agent_conversations", json!({ "agent": name })).await;
        let thread = done("agent_conversation_start", json!({ "agent": name })).await
            ["conversation"]
            .clone();
        let sent = done(
            "submit_task",
            json!({ "agent": name, "request_id": "hi", "task": { "objective": "Hi", "thread": thread } }),
        )
        .await;
        done("task", json!({ "task": sent["task"] })).await;
        // A linked computer answers a chat's history in one call too.
        let history = done("task", json!({ "tasks": [sent["task"]], "agent": name })).await;
        assert_eq!(history["tasks"][0]["task"], sent["task"], "{history}");
        if let Err(e) = op("task_call", json!({ "task": sent["task"], "call": "none" })).await {
            assert!(!e.to_string().contains("not open"), "{name} task_call: {e}");
        }

        // The message box sends this while the agent works.
        let added = done(
            "message_agent",
            json!({ "agent": name, "text": "and the totals too", "thread": thread }),
        )
        .await;
        assert_eq!(added["delivered"], false, "{name}: {added}");
        assert!(
            until(30, async || done("graph", json!({}))
                .await
                .to_string()
                .contains("and the totals too"))
            .await,
            "{name}: the words are work of the agent"
        );

        let recent = json!({ "agent": name, "project": row["project"] });
        let mut chats = Value::Null;
        assert!(
            until(30, async || {
                chats =
                    t.a.call("agent_chats", recent.clone())
                        .await
                        .unwrap_or_else(|e| panic!("{name} agent_chats: {e}"));
                chats
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|c| c["id"] == thread))
            })
            .await,
            "{name}: the chat is in Recent chats: {chats}"
        );
        // The reply was lost and the person sends it again: the same id, the same one task.
        let again = json!({ "agent": name, "text": "send the report once", "request_id": "m1" });
        done("message_agent", again.clone()).await;
        done("message_agent", again).await;
        let tasks = async || {
            done("graph", json!({})).await["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|t| t.to_string().contains("send the report once"))
                .count()
        };
        assert!(until(30, async || tasks().await > 0).await, "{name}");
        assert_eq!(tasks().await, 1, "{name}: sent twice, run once");

        // What did not arrive is an error, never "saved".
        for (input, said) in [
            (
                json!({ "agent": "nobody", "text": "hello", "request_id": "m2" }),
                "nobody",
            ),
            (json!({ "agent": name }), "not a message"),
            (json!({ "agent": name, "text": " " }), "needs text"),
            (
                json!({ "agent": name, "text": "hi", "request_id": "" }),
                "request is required",
            ),
        ] {
            let error = op("message_agent", input).await.expect_err(said);
            assert!(error.to_string().contains(said), "{name}: {error}");
        }

        done("cancel_task", json!({ "task": sent["task"] })).await;
        done("resume_agent", json!({ "agent": name })).await;
    }

    // The window's own agent takes the same input.
    let own = project_call(
        &t.a,
        "message_agent",
        json!({ "agent": "mine", "text": "and here", "request_id": "m3" }),
    )
    .await;
    assert!(own["delivered"].is_boolean(), "{own}");
}

/// A member hears the output of the Terminals it opened, never those another computer opened.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_member_hears_only_its_own_terminals() {
    let t = team().await;
    let listed = team_listed(&t).await;
    let on_b = rows(&t.b).await;
    assert!(
        until(40, async || !named(&rows(&t.b).await, "mine").is_empty()).await,
        "B lists A's agent: {on_b:#?}"
    );
    let on_b = rows(&t.b).await;
    let cloud = named(&listed, "cloud")[0];
    let mine = named(&on_b, "mine")[0];

    // A's own Terminal, on the cloud agent.
    let opened =
        t.a.links()
            .chat(
                &t.place,
                "chat_resource",
                member_params(cloud, "terminal", "", "terminal_open", json!({})),
            )
            .await
            .unwrap();
    let own = opened["ref"]["id"].as_str().unwrap().to_string();
    // B's Terminal, on A's agent: another computer's shell on A's own project.
    let b_opened =
        t.b.links()
            .chat(
                &t.place,
                "chat_resource",
                member_params(mine, "terminal", "", "terminal_open", json!({})),
            )
            .await
            .unwrap();
    let theirs = b_opened["ref"]["id"].as_str().unwrap().to_string();
    assert_ne!(own, theirs);

    let mut heard = t.a.links().chat_events(&t.place).await.unwrap();
    let mut feed = t.hub.host.subscribe();
    for (links, row, id, text) in [
        (t.b.links(), mine, &theirs, "echo b-only\r"),
        (t.a.links(), cloud, &own, "echo a-own\r"),
    ] {
        links
            .chat(
                &t.place,
                "chat_resource",
                member_params(
                    row,
                    "terminal",
                    id,
                    "terminal_write",
                    json!({ "data": text }),
                ),
            )
            .await
            .unwrap();
    }
    let mut ids = std::collections::HashSet::new();
    let _ = tokio::time::timeout(Duration::from_secs(8), async {
        while let Some(ev) = heard.recv().await {
            if ev["kind"] == "term" {
                ids.insert(ev["ref"]["id"].as_str().unwrap_or("").to_string());
                if ids.contains(&own) {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    while let Ok(ev) = heard.try_recv() {
                        if ev["kind"] == "term" {
                            ids.insert(ev["ref"]["id"].as_str().unwrap_or("").to_string());
                        }
                    }
                    return;
                }
            }
        }
    })
    .await;
    // The hub's own feed carries B's Terminal too: the member filter keeps it from A.
    let mut on_hub = std::collections::HashSet::new();
    while let Ok(ev) = feed.try_recv() {
        if ev["kind"] == "term" {
            on_hub.insert(ev["ref"]["id"].as_str().unwrap_or("").to_string());
        }
    }
    assert!(
        on_hub.contains(&theirs),
        "the hub carries B's Terminal: {on_hub:?}"
    );
    assert!(ids.contains(&own), "A hears its own Terminal: {ids:?}");
    assert!(!ids.contains(&theirs), "A heard B's Terminal: {ids:?}");
}

/// C6: a phone opens a Terminal on a project that mirrors a joined computer's. It opens on that
/// computer, through the anchor: no copy of the folder here and no shell on the hub.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_terminal_on_a_mirror_project_opens_on_its_computer_without_a_copy() {
    let a = anchored().await;
    let root = a.root().await;
    let rows = a
        .hub
        .owner
        .call("agents", json!({ "all": true }))
        .await
        .unwrap();
    let project = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "scout")
        .expect("the hub lists the computer's agent")["project"]
        .as_str()
        .unwrap()
        .to_string();
    let phone = Tokens::in_store(a._dirs[0].path())
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    let http = ark_os::http::client();
    let post = |path: &str, body: Value| {
        let (http, phone, url) = (http.clone(), phone.clone(), a.hub.url.clone());
        let path = path.to_string();
        async move {
            http.post(format!("{url}{path}"))
                .bearer_auth(&phone)
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };

    let projects: Value = http
        .get(format!("{}/client/v1/projects", a.hub.url))
        .bearer_auth(&phone)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let listed = projects["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(project))
        .unwrap_or_else(|| panic!("the phone lists the mirror project: {projects}"));
    assert_eq!(listed["computer"], "laptop", "{listed}");

    let opened = post(
        "/client/v1/terminals/open",
        json!({
            "projectId": project, "computer": "laptop",
            "cols": 80, "rows": 24, "copyLargeProject": false,
        }),
    )
    .await;
    assert_eq!(opened.status().as_u16(), 200, "{:?}", opened.text().await);
    let opened: Value = opened.json().await.unwrap();
    assert_eq!(
        std::fs::canonicalize(opened["cwd"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&root).unwrap(),
        "the shell is in the computer's project folder: {opened}"
    );
    let (handle, generation) = (
        opened["handle"].as_str().unwrap(),
        opened["generation"].as_str().unwrap(),
    );
    let write = json!({
        "handle": handle, "generation": generation, "sequence": "1",
        "data": "echo phone-mirror-ok\r",
    });
    let written = post("/client/v1/terminals/write", write.clone()).await;
    assert_eq!(written.status().as_u16(), 200);
    let again = post("/client/v1/terminals/write", write).await;
    assert_eq!(again.status().as_u16(), 409, "a repeated write is refused");
    let mut after = opened["cursor"].as_str().unwrap().to_string();
    let mut seen = String::new();
    for _ in 0..80 {
        let read: Value = post(
            "/client/v1/terminals/read",
            json!({ "handle": handle, "generation": generation, "after": after }),
        )
        .await
        .json()
        .await
        .unwrap();
        seen.push_str(read["data"].as_str().unwrap_or(""));
        after = read["cursor"].as_str().unwrap().to_string();
        if seen.contains("phone-mirror-ok") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(seen.contains("phone-mirror-ok"), "{seen:?}");

    // Nothing was copied to the hub: the mirror project has no folder there.
    let held = a.hub.host.call("projects", json!({})).await.unwrap();
    let mirror = held
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(project))
        .unwrap();
    assert!(
        mirror["workspace"].as_str().is_none_or(str::is_empty),
        "the hub kept a folder for the mirror project: {mirror}"
    );
    let ended = post(
        "/client/v1/terminals/end",
        json!({ "handle": handle, "generation": generation }),
    )
    .await;
    assert_eq!(ended.status().as_u16(), 200);
}

/// ADR 0164: the hub's window opens a joined computer's port through the dial, with the hub
/// token. That token cannot ask the computer to listen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_joined_computers_port_opens_on_the_hub_through_its_dial() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    let (_laptop, laptop_url) = computer_at(b.path()).await;
    let code = invite(&hub).await;
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
    let links = hub.host.links();
    assert!(until(30, async || links.ports("macbook")).await);

    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = server.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                if s.read(&mut buf).await.unwrap_or(0) > 0 {
                    let _ = s.write_all(b"from the laptop").await;
                }
            });
        }
    });
    let v = hub
        .host
        .call(
            "port_open",
            json!({ "runtime": links.runtime_id("macbook").unwrap(), "port": port }),
        )
        .await
        .unwrap();
    let here = v["port"].as_u64().unwrap() as u16;
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", here))
        .await
        .unwrap();
    s.write_all(b"hi").await.unwrap();
    let mut said = String::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_string(&mut said))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(said, "from the laptop");

    let why = Client::new(&laptop_url, &hub_token(&hub, "macbook"))
        .call("port_open", json!({ "runtime": "x", "port": port }))
        .await
        .unwrap_err()
        .to_string();
    assert!(!why.is_empty() && !why.contains("not linked"), "{why}");
}

/// A computer on a runtime of its own: dropping the sender shuts that runtime down, which ends
/// its server and dial, as a computer that sleeps.
fn awake(
    dir: &Path,
) -> (
    tokio::sync::oneshot::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let dir = dir.to_path_buf();
    let thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let _host = computer(&dir).await;
            stopped.await.ok();
        });
        rt.shutdown_background();
    });
    (stop, thread)
}

/// The sidebar's row of the agent `name`, if it is listed.
async fn agent_row(hub: &Hub, name: &str) -> Option<Value> {
    let rows = hub
        .owner
        .call("agents", json!({ "all": true }))
        .await
        .unwrap();
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .cloned()
}

/// This computer's chats and tasks, as ids.
async fn own_work(hub: &Hub) -> (Vec<String>, Vec<String>) {
    let ids = |v: &Value| {
        v.as_array()
            .into_iter()
            .flatten()
            .map(|r| r["id"].to_string())
            .collect::<Vec<_>>()
    };
    let sessions = hub.host.call("sessions", json!({})).await.unwrap();
    let location = hub.host.call("summary", json!({})).await.unwrap()["location"].clone();
    let board = hub
        .host
        .call(
            "folder_board",
            json!({ "project": location["project"], "op": "list", "input": {} }),
        )
        .await
        .unwrap();
    let tasks = board["tasks"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, t)| ids(t))
        .chain(ids(&board["items"]))
        .collect();
    (ids(&sessions), tasks)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computers_agent_rows_follow_its_link_and_go_when_it_is_removed() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let hub = hub(a.path()).await;
    // The agent is made first, on a runtime that ends with it: nothing of the computer may
    // stay up on this one.
    std::thread::scope(|s| {
        s.spawn(|| {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let laptop = computer(b.path()).await;
                let spec = json!({ "spec": { "name": "scout" } });
                project_call(&laptop, "spawn_agent", spec).await;
            })
        });
    });
    let (stop, thread) = awake(b.path());
    let code = invite(&hub).await;
    join(b.path(), &hub.url, &code, "macbook").await.unwrap();
    assert!(
        until(30, async || agent_row(&hub, "scout")
            .await
            .is_some_and(|r| r["online"] == true))
        .await,
        "the computer's agent is listed, answering"
    );

    // Work of this computer's own, which nothing below may take.
    project_call(
        &hub.host,
        "spawn_agent",
        json!({ "spec": { "name": "keeper" } }),
    )
    .await;
    hub.host
        .call("send", json!({ "text": "write the notes" }))
        .await
        .unwrap();
    let project = hub.host.call("summary", json!({})).await.unwrap()["location"]["project"].clone();
    let board = async |op: &str, input: Value| {
        hub.host
            .call(
                "folder_board",
                json!({ "project": project, "op": op, "input": input }),
            )
            .await
            .unwrap()
    };
    let list = board("board_add", json!({ "goal": "Tasks" })).await["id"].clone();
    board("add", json!({ "title": "Water the plants", "board": list })).await;
    let mut own = (Vec::new(), Vec::new());
    assert!(
        until(30, async || {
            own = own_work(&hub).await;
            !own.0.is_empty() && !own.1.is_empty()
        })
        .await,
        "a chat and a task are here: {own:?}"
    );

    drop(stop);
    thread.join().unwrap();
    let mut row = None;
    assert!(
        until(60, async || {
            row = agent_row(&hub, "scout").await;
            row.as_ref().is_some_and(|r| r["online"] == false)
        })
        .await,
        "the row stays and says it does not answer: {row:?}"
    );
    assert_eq!(row.unwrap()["place"], "macbook");

    let (stop, thread) = awake(b.path());
    assert!(
        until(60, async || agent_row(&hub, "scout")
            .await
            .is_some_and(|r| r["online"] == true))
        .await,
        "back, the row is live again"
    );

    hub.owner
        .call("computer_remove", json!({ "name": "macbook" }))
        .await
        .unwrap();
    assert_eq!(agent_row(&hub, "scout").await, None, "the row goes");
    assert!(agent_row(&hub, "keeper").await.is_some());
    assert_eq!(own_work(&hub).await, own, "nothing of this computer goes");
    drop(stop);
    thread.join().unwrap();
}

/// One account, two computers: with one off, the phone still reads the other through the hub,
/// and keeps the rows of the one that is off, marked as not answering.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_one_computer_off_the_phone_reads_the_other() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let [h, a, b] = &dirs;
    let hub = hub(h.path()).await;
    // The desk has a runtime of its own, so it can be turned off.
    let desk_power = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = a.path().to_path_buf();
    let desk = desk_power
        .spawn(async move { computer(&dir).await })
        .await
        .unwrap();
    let laptop = computer(b.path()).await;
    for (there, dir, name, agent) in [
        (&desk, a.path(), "desk", "writer"),
        (&laptop, b.path(), "laptop", "scout"),
    ] {
        let spec = json!({ "spec": { "name": agent, "title": agent } });
        project_call(there, "spawn_agent", spec).await;
        let code = invite(&hub).await;
        join(dir, &hub.url, &code, name).await.unwrap();
    }
    let links = hub.host.links();
    let ok = Some(ark_interact::links::State::Ok);
    assert!(
        until(30, async || links.state("desk") == ok
            && links.state("laptop") == ok)
        .await
    );

    let phone = Tokens::in_store(h.path())
        .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap()
        .token;
    let http = ark_os::http::client();
    let get = async |path: String| {
        let res = http
            .get(format!("{}{path}", hub.url))
            .bearer_auth(&phone)
            .send()
            .await
            .unwrap();
        let status = res.status().as_u16();
        let body = res.text().await.unwrap();
        (status, serde_json::from_str::<Value>(&body).unwrap())
    };
    let agent = async |name: &str| {
        let (_, v) = get("/client/v1/agents".into()).await;
        let mut rows = v["agents"].as_array().unwrap().iter();
        rows.find(|r| r["name"] == name).cloned()
    };
    assert!(
        until(30, async || agent("writer").await.is_some()
            && agent("scout").await.is_some())
        .await,
        "the phone lists the agents of both computers"
    );
    let writer = agent("writer").await.unwrap();

    desk_power.shutdown_background();
    drop(desk);
    assert!(until(60, async || links.state("desk") != ok).await);

    // The laptop: listed, its chats listed and opened.
    let scout = agent("scout").await.unwrap();
    assert_eq!(scout["online"], true, "{scout}");
    let project = scout["project"].as_str().unwrap();
    let (status, chats) = get(format!("/client/v1/agents/{project}/scout/conversations")).await;
    assert_eq!(status, 200, "{chats}");
    let (status, chat) = get(format!("/client/v1/chats/agent:{project}:scout")).await;
    assert_eq!(status, 200, "{chat}");

    // The desk: its row as last known, and an honest answer for what only it has.
    let off = agent("writer")
        .await
        .expect("the row of a computer that is off stays");
    assert_eq!(off["online"], false, "{off}");
    assert_eq!(off["place"], "desk");
    assert_eq!(off["title"], writer["title"]);
    let project = off["project"].as_str().unwrap();
    for path in [
        format!("/client/v1/agents/{project}/writer/conversations"),
        format!("/client/v1/chats/agent:{project}:writer"),
    ] {
        let (status, v) = get(path).await;
        assert_eq!(status, 503, "{v}");
        println!("off: {v}");
    }
    let (_, computers) = get("/client/v1/computers".into()).await;
    println!("computers: {computers}");
    let (_, chats) = get("/client/v1/chats".into()).await;
    let listed = chats["chats"].as_array().unwrap();
    // Only real chats: nothing that only stands for a computer's project (no time of its own).
    assert!(
        listed
            .iter()
            .all(|c| c["updatedAt"] != "1970-01-01T00:00:00Z"),
        "{chats}"
    );
}

/// The chats written in a runtime's store, empty ones included.
fn stored_chats(store: &Path) -> Vec<Value> {
    let ark = Ark::builder()
        .store_root(store)
        .provider(Arc::new(MockProvider::new("m", vec![])))
        .build()
        .unwrap();
    ark.engine().store.list_sessions(None).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_a_computer_and_opening_its_documents_store_no_chat() {
    let a = anchored().await;
    let store = a._dirs[1].path();
    let rows = a
        .hub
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
    let folder = json!({ "project": row["project"], "place": row["place"], "search": "" });
    let found = a.hub.owner.call("folder_documents", folder).await.unwrap();
    assert_eq!(found["documents"], json!([]), "{found}");
    let here = json!({ "project": a.location["project"], "search": "" });
    a.laptop.call("folder_documents", here).await.unwrap();
    assert_eq!(stored_chats(store), Vec::<Value>::new());
    // The anchor is still the runtime's own: the same one when asked again.
    let again = a
        .as_hub
        .call("hub_agents", json!({ "origin": "elsewhere" }))
        .await
        .unwrap();
    assert_eq!(again[0]["session"], a.session.as_str());
    let window = a.laptop.call("summary", json!({})).await.unwrap();
    assert_ne!(
        window["location"]["session"],
        a.session.as_str(),
        "never the chat the person's window stands on"
    );
}
