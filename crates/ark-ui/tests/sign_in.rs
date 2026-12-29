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
use ark_interact::App;
use ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::ark_browser::BrowserService;
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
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
        let (content, tool_calls) = match n % 3 {
            0 => (
                String::new(),
                call(
                    "browser.open",
                    json!({ "url": format!("https://{HOST}/login") }),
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

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_signs_in_after_a_yes_and_nothing_holds_the_password() {
    if ark_sdk::prelude::ark_browser::cdp::find_browser().is_none() {
        eprintln!("skipped: no Chromium-family browser here");
        return;
    }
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
        format!("Sign in to {HOST} with the login Shop ({USER})")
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

    // Deleting the item takes its lasting yes with it.
    say(&host).await;
    let ask = until(&seen, "approval", 2).await;
    approve(ask, "allow_always").await;
    until(&seen, "turn_finished", 3).await;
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
