//! The Vault through the window's host (ADR 0179): the value goes to the secret store and is
//! nowhere else. A marker value is looked for in the store's files, the log, every event and
//! answer, the traces and what the mock model received.

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_connect::{MemorySecrets, Secrets};
use ark_interact::App;
use ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};

const FIRST: &str = "zz-marker-first-9f3a";
const SECOND: &str = "zz-marker-second-77c1";
const MARKERS: [&str; 2] = [FIRST, SECOND];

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

/// A model that asks for `site` once, then repeats what the tool answered.
fn asks(site: &'static str) -> Arc<MockProvider> {
    Arc::new(MockProvider::new("m", vec![]).with_fallback(move |req| {
        let answered = req.messages.iter().rev().find(|m| m.tool_call_id.is_some());
        let (content, tool_calls) = match answered {
            Some(m) => (format!("The Vault says: {}", m.content), vec![]),
            None => (
                String::new(),
                vec![ToolCall {
                    id: "c".into(),
                    name: "vault.ask".into(),
                    arguments: json!({ "site": site, "kind": "login", "why": "to post" }),
                }],
            ),
        };
        Completion {
            content,
            tool_calls,
            usage: Usage::default(),
        }
    }))
}

async fn open(dir: &Path, model: Arc<MockProvider>, secrets: Arc<MemorySecrets>) -> Arc<Host> {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(model)
        .connections(true)
        .secrets(secrets)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    ArkUi::new(App::new("Vault").ark(ark))
        .open()
        .await
        .unwrap()
        .0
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
    for _ in 0..1000 {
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

/// Every file under `dir` that holds `text`.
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

fn marked(text: &str) -> bool {
    MARKERS.iter().any(|m| text.contains(m))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_given_on_the_card_is_only_in_the_secret_store() {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .try_init()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let model = asks("https://Example.com/login");
    let host = open(dir.path(), model.clone(), secrets.clone()).await;
    let seen = record(&host);
    let mut answers = Vec::new();

    // A new chat is Auto (ADR 0107): the question comes all the same.
    host.call("send", json!({ "text": "sign me in" }))
        .await
        .unwrap();
    let ask = until(&seen, "approval", 0).await;
    assert_eq!(ask["request"]["action"], "vault.ask");
    assert_eq!(ask["request"]["input"]["site"], "example.com");
    answers.push(host.call("hello", json!({})).await.unwrap());
    // The page cannot choose another site for the question.
    let item = host
        .call(
            "vault_save",
            json!({ "ask": ask["id"], "site": "evil.com", "kind": "token", "user": "ana", "value": FIRST }),
        )
        .await
        .unwrap();
    assert_eq!(item["site"], "example.com");
    assert_eq!(item["kind"], "login");
    let id = item["id"].as_str().unwrap().to_string();
    assert_eq!(secrets.get(&id).unwrap().as_deref(), Some(FIRST));
    host.call(
        "approve",
        json!({ "id": ask["id"], "decision": "allow_once" }),
    )
    .await
    .unwrap();
    let done = until(&seen, "turn_finished", 0).await;
    assert!(
        done.to_string().contains("saved: example.com"),
        "the model hears the name: {done}"
    );
    answers.push(item);

    for (method, params) in [
        ("vault_list", json!({})),
        ("vault_replace", json!({ "id": id, "value": SECOND })),
        (
            "vault_save",
            json!({ "id": id, "kind": "login", "site": "example.com", "name": "Example", "user": "ana", "note": "" }),
        ),
    ] {
        answers.push(host.call(method, params).await.unwrap());
    }
    assert_eq!(secrets.get(&id).unwrap().as_deref(), Some(SECOND));
    // Refusals do not echo what the request held.
    for (method, params) in [
        (
            "vault_save",
            json!({ "kind": "login", "site": "http://example.com", "value": FIRST }),
        ),
        (
            "vault_save",
            json!({ "kind": FIRST, "site": "example.com", "value": FIRST }),
        ),
        ("vault_save", json!({ "ask": 999, "value": FIRST })),
        (
            "vault_replace",
            json!({ "id": "vault:none", "value": FIRST }),
        ),
    ] {
        let why = host.call(method, params).await.unwrap_err();
        assert!(!marked(&format!("{why:#}")), "{method}: {why:#}");
    }

    let gone = host
        .call("vault_delete", json!({ "id": id }))
        .await
        .unwrap();
    assert_eq!(secrets.get(&id).unwrap(), None, "the value goes at once");
    let back = host
        .call("vault_restore", json!({ "item": gone }))
        .await
        .unwrap();
    assert_eq!(back["needs_value"], true);
    assert_eq!(back["name"], "Example");
    assert_eq!(secrets.get(&id).unwrap(), None);
    answers.extend([gone, back]);

    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    for (method, params) in [
        ("hello", json!({})),
        ("attention", json!({})),
        ("summary", json!({})),
        (
            "resource",
            json!({ "ref": { "location": location, "kind": "project", "id": "" }, "operation": { "kind": "state", "input": {} } }),
        ),
    ] {
        answers.push(host.call(method, params).await.unwrap());
    }

    let requests: Vec<String> = model.recorded().iter().map(|r| format!("{r:?}")).collect();
    assert!(requests.iter().any(|r| r.contains("saved: example.com")));
    assert!(!requests.iter().any(|r| marked(r)), "the model saw it");
    for a in &answers {
        assert!(!marked(&a.to_string()), "an answer holds it: {a}");
    }
    for e in seen.lock().unwrap().iter() {
        assert!(!marked(&e.to_string()), "an event holds it: {e}");
    }
    let log = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(!log.is_empty() && !marked(&log), "the log holds it");
    // The store was read: what is not secret is found there.
    assert!(!files_with(dir.path(), "example.com").is_empty());
    for marker in MARKERS {
        assert_eq!(files_with(dir.path(), marker), Vec::<String>::new());
    }
}

async fn answer_without_saving(decision: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), asks("example.com"), Arc::default()).await;
    let seen = record(&host);
    host.call("send", json!({ "text": "sign me in" }))
        .await
        .unwrap();
    let ask = until(&seen, "approval", 0).await;
    host.call("approve", json!({ "id": ask["id"], "decision": decision }))
        .await
        .unwrap();
    until(&seen, "turn_finished", 0).await.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_or_an_answer_with_nothing_saved_is_not_given() {
    for decision in ["deny", "allow_once"] {
        let done = answer_without_saving(decision).await;
        assert!(
            done.contains("The Vault says: ") && done.contains("the person did not give it"),
            "{decision}: {done}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_site_is_refused_without_asking_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), asks("http://example.com"), Arc::default()).await;
    let seen = record(&host);
    host.call("send", json!({ "text": "sign me in" }))
        .await
        .unwrap();
    let done = until(&seen, "turn_finished", 0).await.to_string();
    assert!(done.contains("only https"), "{done}");
    assert!(!seen.lock().unwrap().iter().any(|v| v["kind"] == "approval"));
}
