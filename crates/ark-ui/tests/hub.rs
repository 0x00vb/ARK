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
use ark_ui::access::Tokens;
use ark_ui::computers::ComputerSetup;
use ark_ui::remote::Client;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};

fn app(dir: &Path) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(MockProvider::new("m", vec![])))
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
    let (host, _) = ArkUi::new(app(dir))
        .access(Access::Tokens(Tokens::in_store(dir)))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    host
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
