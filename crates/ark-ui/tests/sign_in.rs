//! A sign-in with a kept login through the window's host (ADR 0179): the question, its answers,
//! the item's record of them, and a search of everything kept, logged, sent and asked of the
//! model for the password. Skipped when no Chromium-family browser is installed.

#[path = "../../ark-browser/tests/support/site.rs"]
#[allow(dead_code)]
mod site;

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_connect::MemorySecrets;
use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::ark_browser::BrowserService;
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};
use site::{HOST, PASSWORD, USER};

/// What every spelling of the password starts with.
const MARKER: &str = "zz-Marker";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Each turn opens the login page, signs in and repeats what it was told.
fn model() -> Arc<MockProvider> {
    let step = AtomicUsize::new(0);
    Arc::new(MockProvider::new("m", vec![]).with_fallback(move |req| {
        // A call with no tools (a title) is not a step of the turn.
        let n = match req.tools.is_empty() {
            true => 2,
            false => step.fetch_add(1, Ordering::SeqCst),
        };
        let call = |name: &str, arguments| {
            vec![ToolCall {
                id: format!("c{n}"),
                name: name.into(),
                arguments,
            }]
        };
        let code = req
            .messages
            .iter()
            .any(|m| m.content.contains("with a code"));
        let steals = req
            .messages
            .iter()
            .any(|m| m.content.contains("that steals"));
        let path = match (code, steals) {
            (true, _) => "code",
            (false, true) => "unheard",
            (false, false) => "login",
        };
        let (content, tool_calls) = match n % 3 {
            0 => (
                String::new(),
                call(
                    "browser.open",
                    json!({ "url": format!("https://{HOST}/{path}") }),
                ),
            ),
            1 => (String::new(), call("browser.sign_in", json!({}))),
            _ => {
                let told = req.messages.iter().rev().find(|m| m.tool_call_id.is_some());
                let told = told.map_or("", |m| m.content.as_str());
                (format!("Told: {told}"), vec![])
            }
        };
        Completion {
            content,
            tool_calls,
            usage: Usage::default(),
        }
    }))
}

type Seen = Arc<Mutex<Vec<Value>>>;

fn record(host: &Arc<Host>) -> Seen {
    let seen = Seen::default();
    let mut rx = host.subscribe();
    let into = seen.clone();
    tokio::spawn(async move {
        while let Ok(v) = rx.recv().await {
            into.lock().unwrap().push(v);
        }
    });
    seen
}

async fn until(seen: &Seen, kind: &str, nth: usize) -> Value {
    for _ in 0..3000 {
        let found = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["kind"] == kind)
            .nth(nth)
            .cloned();
        if let Some(v) = found {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no `{kind}` event: {:?}", seen.lock().unwrap());
}

fn count(seen: &Seen, kind: &str) -> usize {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|v| v["kind"] == kind)
        .count()
}

fn files_with(dir: &Path, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_with(&path, text));
        } else if std::fs::read(&path)
            .unwrap()
            .windows(text.len())
            .any(|w| w == text.as_bytes())
        {
            found.push(path.display().to_string());
        }
    }
    found
}

async fn say(host: &Arc<Host>) {
    host.call("send", json!({ "text": "sign me in" }))
        .await
        .unwrap();
}

/// A window over `dir` that keeps the login of the test site.
async fn window(dir: &Path, site: &site::Site) -> Window {
    assert!(
        ark_sdk::prelude::ark_browser::cdp::find_browser().is_some(),
        "these tests need a Chromium-family browser (ARK_BROWSER_BIN names one)"
    );
    let browser = BrowserService::new(dir.join("browser"))
        .allow_private(true)
        .sign_in_gap(Duration::ZERO)
        .chrome_args(site.chrome_args());
    let model = model();
    let ark = Ark::builder()
        .store_root(dir.join("store"))
        .provider(model.clone())
        .connections(true)
        .secrets(Arc::new(MemorySecrets::default()))
        .browser_with(browser)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let app = App::new("Vault")
        .ark(ark)
        .orchestrate(|ark, project, gate| {
            Ok(Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?)
        });
    let tokens = Tokens::in_store(dir);
    let hub = Hub {
        token: tokens.create_hub("team").unwrap(),
        url: String::new(),
    };
    let (host, served) = ArkUi::new(app)
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let saved =
        json!({ "kind": "login", "site": HOST, "name": "Shop", "user": USER, "value": PASSWORD });
    let item = host.call("vault_save", saved).await.unwrap();
    let hub = Hub {
        url: format!("http://127.0.0.1:{}/rpc", served.port),
        ..hub
    };
    Window {
        host,
        model,
        id: item["id"].clone(),
        hub,
    }
}

struct Window {
    host: Arc<Host>,
    model: Arc<MockProvider>,
    id: Value,
    hub: Hub,
}

/// The runtime this computer joined, with the hub token it was given.
struct Hub {
    url: String,
    token: String,
}

impl Hub {
    async fn call(&self, method: &str, params: Value) -> Value {
        reqwest::Client::new()
            .post(&self.url)
            .bearer_auth(&self.token)
            .json(&json!({ "method": method, "params": params }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

/// The person's call on a resource of the shown chat's project.
async fn project(host: &Arc<Host>, kind: &str, input: Value) -> Value {
    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    let reference = json!({ "location": location, "kind": "project", "id": "" });
    let operation = json!({ "kind": kind, "input": input });
    host.call(
        "resource",
        json!({ "ref": reference, "operation": operation }),
    )
    .await
    .unwrap()
}

/// Wait until the model was told a turn is another computer's, `times` turns in all.
async fn refused(model: &MockProvider, times: usize) {
    let told = || {
        let turns: std::collections::HashSet<String> = model
            .recorded()
            .iter()
            .filter_map(|r| r.messages.iter().rev().find(|m| m.tool_call_id.is_some()))
            .filter(|m| m.content.contains("another computer"))
            .map(|m| format!("{:?}", m.tool_call_id))
            .collect();
        turns.len()
    };
    for _ in 0..3000 {
        if told() >= times {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("not refused: {:?}", model.recorded().last());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_joined_runtime_starts_is_lent_nothing() {
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    let w = window(dir.path(), &site).await;
    let seen = record(&w.host);
    let location = w.host.call("summary", json!({})).await.unwrap()["location"].clone();
    let session = location["session"].clone();

    let sent = w
        .hub
        .call(
            "chat_send",
            json!({ "session": session, "text": "sign in" }),
        )
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
    refused(&w.model, 1).await;
    until(&seen, "turn_finished", 0).await;

    project(
        &w.host,
        "spawn_agent",
        json!({ "spec": { "name": "a", "tools": ["browser.*"] } }),
    )
    .await;
    let resource = |kind: &str, input: Value| {
        json!({
            "session": session,
            "ref": { "location": location, "kind": "project", "id": "" },
            "operation": { "kind": kind, "input": input },
        })
    };
    let task = json!({ "agent": "a", "request_id": "r1", "task": { "objective": "sign in" } });
    let sent = w
        .hub
        .call("chat_resource", resource("submit_task", task))
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
    refused(&w.model, 2).await;

    assert_eq!(count(&seen, "approval"), 0);
    assert_eq!(site.given_to(HOST), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_joined_runtime_neither_answers_a_sign_in_nor_joins_its_turn() {
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    let w = window(dir.path(), &site).await;
    let seen = record(&w.host);
    let session = w.host.call("summary", json!({})).await.unwrap()["location"]["session"].clone();
    say(&w.host).await;
    let ask = until(&seen, "approval", 0).await;

    for (method, params) in [
        (
            "approve",
            json!({ "id": ask["id"], "decision": "allow_once" }),
        ),
        (
            "chat_approve",
            json!({ "session": session, "id": ask["id"], "decision": "allow_once" }),
        ),
    ] {
        let answered = w.hub.call(method, params).await;
        assert_eq!(answered["ok"], false, "{method}: {answered}");
        assert!(
            answered["error"].to_string().contains("on this computer"),
            "{answered}"
        );
    }
    let steered = w
        .hub
        .call(
            "chat_steer",
            json!({ "session": session, "text": "also this" }),
        )
        .await;
    assert_eq!(steered["ok"], false, "{steered}");
    assert_eq!(site.given_to(HOST), 0);

    // Its message waits its turn, and that turn is lent nothing.
    let queued = w
        .hub
        .call("chat_send", json!({ "session": session, "text": "again" }))
        .await;
    assert_eq!(queued["result"]["queued"], true, "{queued}");
    w.host
        .call(
            "approve",
            json!({ "id": ask["id"], "decision": "allow_once" }),
        )
        .await
        .unwrap();
    until(&seen, "turn_finished", 0).await;
    assert_eq!(site.given_to(HOST), 1);
    refused(&w.model, 1).await;
    assert_eq!(count(&seen, "approval"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_errors_is_not_tried_again_until_the_person_says() {
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    let w = window(dir.path(), &site).await;
    let seen = record(&w.host);
    let steal = || async {
        w.host
            .call("send", json!({ "text": "sign me in, the one that steals" }))
            .await
            .unwrap();
    };
    steal().await;
    let ask = until(&seen, "approval", 0).await;
    w.host
        .call(
            "approve",
            json!({ "id": ask["id"], "decision": "allow_always" }),
        )
        .await
        .unwrap();
    let done = until(&seen, "turn_finished", 0).await;
    assert!(done.to_string().contains("another address"), "{done}");
    let listed = w.host.call("vault_list", json!({})).await.unwrap();
    assert_eq!(listed["items"][0]["held"], "unfinished");

    steal().await;
    let done = until(&seen, "turn_finished", 1).await;
    assert!(done.to_string().contains("did not finish"), "{done}");
    w.host
        .call("vault_try_again", json!({ "id": w.id }))
        .await
        .unwrap();
    let listed = w.host.call("vault_list", json!({})).await.unwrap();
    assert_eq!(listed["items"][0]["held"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_stops_the_login_until_the_person_says_try_again() {
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    let Window { host, id, .. } = window(dir.path(), &site).await;
    let seen = record(&host);
    let ask_code = || async {
        host.call("send", json!({ "text": "sign me in with a code" }))
            .await
            .unwrap();
    };
    ask_code().await;
    let ask = until(&seen, "approval", 0).await;
    host.call(
        "approve",
        json!({ "id": ask["id"], "decision": "allow_always" }),
    )
    .await
    .unwrap();
    until(&seen, "turn_finished", 0).await;
    assert_eq!(site.given_to(HOST), 1);
    let listed = host.call("vault_list", json!({})).await.unwrap();
    assert_eq!(listed["items"][0]["held"], "code");

    ask_code().await;
    let done = until(&seen, "turn_finished", 1).await;
    assert!(done.to_string().contains("needs you: code"), "{done}");
    assert_eq!(site.given_to(HOST), 1, "no second code is asked for");

    host.call("vault_try_again", json!({ "id": id }))
        .await
        .unwrap();
    let listed = host.call("vault_list", json!({})).await.unwrap();
    assert_eq!(listed["items"][0]["held"], Value::Null);
    ask_code().await;
    until(&seen, "turn_finished", 2).await;
    assert_eq!(site.given_to(HOST), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_handed_on_by_another_computer_is_lent_nothing() {
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    let Window { host, model, .. } = window(dir.path(), &site).await;
    let seen = record(&host);
    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    let project = |kind: &'static str, input: Value| {
        let (host, location) = (host.clone(), location.clone());
        async move {
            let reference = json!({ "location": location, "kind": "project", "id": "" });
            let operation = json!({ "kind": kind, "input": input });
            host.call(
                "resource",
                json!({ "ref": reference, "operation": operation }),
            )
            .await
            .unwrap()
        }
    };
    project(
        "spawn_agent",
        json!({ "spec": { "name": "a", "tools": ["browser.*"] } }),
    )
    .await;
    project(
        "submit_task",
        json!({
            "agent": "a", "request_id": "r1", "task": { "objective": "sign in" },
            "handed": true, "mode": "auto",
        }),
    )
    .await;
    for _ in 0..3000 {
        let told = model.recorded().iter().any(|r| {
            r.messages
                .iter()
                .any(|m| m.content.contains("another computer"))
        });
        if told {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let requests = model.recorded();
    assert!(
        requests.iter().any(|r| r
            .messages
            .iter()
            .any(|m| m.content.contains("another computer"))),
        "{:?}",
        requests.last()
    );
    assert_eq!(count(&seen, "approval"), 0);
    assert_eq!(site.given_to(HOST), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_signs_in_after_a_yes_and_nothing_holds_the_password() {
    assert!(
        ark_sdk::prelude::ark_browser::cdp::find_browser().is_some(),
        "these tests need a Chromium-family browser (ARK_BROWSER_BIN names one)"
    );
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .try_init()
        .unwrap();
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    // The browser's profiles apart: Chrome's files come and go.
    let profiles = tempfile::tempdir().unwrap();
    let browser = BrowserService::new(profiles.path())
        .allow_private(true)
        .sign_in_gap(Duration::ZERO)
        .chrome_args(site.chrome_args());
    let model = model();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(model.clone())
        .connections(true)
        .secrets(Arc::new(MemorySecrets::default()))
        .browser_with(browser)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let (host, _served) = ArkUi::new(App::new("Vault").ark(ark))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let seen = record(&host);
    let saved =
        json!({ "kind": "login", "site": HOST, "name": "Shop", "user": USER, "value": PASSWORD });
    let item = host.call("vault_save", saved).await.unwrap();
    let id = item["id"].clone();
    let approve = |ask: Value, decision: &'static str| {
        let host = host.clone();
        async move {
            host.call("approve", json!({ "id": ask["id"], "decision": decision }))
                .await
                .unwrap();
        }
    };

    // A new chat is Auto: the first use asks all the same.
    say(&host).await;
    let ask = until(&seen, "approval", 0).await;
    assert_eq!(ask["request"]["action"], "browser.sign_in");
    assert_eq!(ask["title"], "ARK wants to:", "{ask}");
    assert_eq!(
        ask["line"],
        format!(
            "Sign in to {HOST} with the login Shop ({USER})\n  Agents can then act as you there, and on sites that use this sign-in, until it is signed out"
        )
    );
    let labels: Vec<&str> = ask["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Allow", "Not now", "Always for this agent"]);
    assert_eq!(site.given_to(HOST), 0, "nothing before the yes");
    approve(ask, "allow_always").await;
    let done = until(&seen, "turn_finished", 0).await;
    assert!(done.to_string().contains("signed in"), "{done}");
    assert_eq!(site.given_to(HOST), 1);

    say(&host).await;
    until(&seen, "turn_finished", 1).await;
    assert_eq!(count(&seen, "approval"), 1, "the lasting yes covers it");
    assert_eq!(site.given_to(HOST), 2);

    let listed = host.call("vault_list", json!({})).await.unwrap();
    let kept = &listed["items"][0];
    assert!(kept["used_ms"].as_u64().is_some(), "{kept}");
    let allowed = kept["allowed"][0].clone();
    assert_eq!(
        (&allowed["who"], &allowed["name"]),
        (&json!("chat"), &json!("ARK"))
    );
    let revoke = json!({ "id": id, "project": allowed["project"], "who": allowed["who"] });
    host.call("vault_revoke", revoke).await.unwrap();

    say(&host).await;
    let ask = until(&seen, "approval", 1).await;
    approve(ask, "deny").await;
    until(&seen, "turn_finished", 2).await;
    assert_eq!(site.given_to(HOST), 2, "a no types nothing");
    say(&host).await;
    until(&seen, "turn_finished", 3).await;
    assert_eq!(count(&seen, "approval"), 2, "not asked again at once");
    assert_eq!(site.given_to(HOST), 2);
    host.call("new_session", json!({})).await.unwrap();

    // Deleting the item takes its lasting yes with it.
    say(&host).await;
    let ask = until(&seen, "approval", 2).await;
    approve(ask, "allow_always").await;
    until(&seen, "turn_finished", 4).await;
    let gone = host
        .call("vault_delete", json!({ "id": id }))
        .await
        .unwrap();
    host.call("vault_restore", json!({ "item": gone }))
        .await
        .unwrap();
    let listed = host.call("vault_list", json!({})).await.unwrap();
    assert_eq!(listed["items"][0]["allowed"], json!([]));

    let mut answers = vec![listed, gone];
    for method in ["hello", "attention", "summary"] {
        answers.push(host.call(method, json!({})).await.unwrap());
    }
    let requests: Vec<String> = model.recorded().iter().map(|r| format!("{r:?}")).collect();
    assert!(requests.iter().any(|r| r.contains("signed in")));
    assert!(
        !requests.iter().any(|r| r.contains(MARKER)),
        "the model saw it"
    );
    for a in &answers {
        assert!(!a.to_string().contains(MARKER), "an answer holds it: {a}");
    }
    for e in seen.lock().unwrap().iter() {
        assert!(!e.to_string().contains(MARKER), "an event holds it: {e}");
    }
    let log = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(!log.is_empty() && !log.contains(MARKER), "the log holds it");
    assert!(!files_with(dir.path(), HOST).is_empty());
    assert_eq!(files_with(dir.path(), MARKER), Vec::<String>::new());
}
