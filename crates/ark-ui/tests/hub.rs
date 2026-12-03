//! A computer that dials out to the runtime it joined (ADR 0138), two runtimes in one process:
//! the hub serves with saved tokens and offers Computers; the computer serves with its own
//! tokens, joins with a code, and dials. The hub then reaches it as a link.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_connect::{FileSecrets, MemorySecrets};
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
    let http = reqwest::Client::new();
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
    let m = join(dirs[1].path(), &hub.url, &code, "laptop")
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
                    arguments: json!({}),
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
    // A Terminal or a file through a resource call.
    let rows = rows(&t.a).await;
    let cloud = named(&rows, "cloud")[0];
    for (kind, op, input) in [
        ("terminal", "terminal_open", json!({})),
        ("file", "file_read", json!({ "path": "a" })),
        ("project", "create_agent", json!({ "request_id": "x" })),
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
        "GET / HTTP/1.1\r\nHost: hub\r\nConnection: close\r\n\r\n".to_string(),
        "GET /client/v1/agents HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer x\r\nConnection: close\r\n\r\n".to_string(),
        post("/client/v1/pair", &json!({})),
        post("/hub/v1/join", &json!({})),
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

/// A chat can start on the person's own computers, not on the team place or on a computer that
/// joined: neither takes `chat_new`.
fn place_names(places: &Value) -> Vec<String> {
    places["places"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str().map(str::to_string))
        .collect()
}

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
    let owner = reqwest::Client::new()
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
