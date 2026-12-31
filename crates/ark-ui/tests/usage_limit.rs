//! The person's own chat at a provider's usage limit: a calm wait, then it goes on in the same
//! chat. A made-up provider says it is at its limit; tokio's paused clock stands for the hours.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ark_interact::App;
use ark_sdk::prelude::ark_model::{self, Completion, Message, ProviderError, ToolDef, Usage};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};
use tokio::sync::broadcast::Receiver;

/// At its usage limit for the first `left` calls, then answering.
struct Limited {
    left: AtomicUsize,
}

#[async_trait::async_trait]
impl ark_model::Provider for Limited {
    async fn complete(
        &self,
        _system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let limited = self
            .left
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        if limited.is_ok() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            return Err(ProviderError::UsageLimit {
                provider: "claude".into(),
                words: "You've hit your 5-hour limit".into(),
                resets_at_ms: Some(now.as_millis() as u64 + 3_600_000),
            });
        }
        Ok(Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::measured(100, 20),
        })
    }
    fn describe(&self) -> String {
        "limited".into()
    }
}

async fn open(dir: &std::path::Path, times: usize) -> Arc<Host> {
    let provider = Arc::new(Limited {
        left: AtomicUsize::new(times),
    });
    let ark = Ark::builder()
        .store_root(dir)
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    ArkUi::new(App::new("Test").ark(ark))
        .open()
        .await
        .unwrap()
        .0
}

async fn next(rx: &mut Receiver<Value>, kind: &str) -> Value {
    loop {
        let v = tokio::time::timeout(Duration::from_secs(3 * 3600), rx.recv())
            .await
            .unwrap_or_else(|_| panic!("no `{kind}` event"))
            .unwrap();
        if v["kind"] == kind {
            return v;
        }
    }
}

async fn chat(host: &Arc<Host>) -> Value {
    let session = host.call("summary", json!({})).await.unwrap()["session"]["id"].clone();
    host.call("chat_read", json!({ "session": session }))
        .await
        .unwrap()
}

/// Send "hello" to a chat whose model is at its limit; the end of that turn.
async fn limited(host: &Arc<Host>, rx: &mut Receiver<Value>) -> Value {
    host.call("send", json!({ "text": "hello" })).await.unwrap();
    next(rx, "turn_finished").await
}

#[tokio::test(start_paused = true)]
async fn a_chat_waits_calmly_and_goes_on_by_itself_with_what_was_written_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), 1).await;
    let mut rx = host.subscribe();
    let end = limited(&host, &mut rx).await;
    let line = end["waiting"].as_str().unwrap_or_default().to_string();
    assert!(line.starts_with("Waiting for Claude, until "), "{end}");
    assert_eq!(end["error"], Value::Null);
    assert_eq!(end["resume"], false);

    assert_eq!(
        host.call("send", json!({ "text": "and then this" }))
            .await
            .unwrap(),
        json!({ "queued": true, "waiting": line })
    );
    let read = chat(&host).await;
    assert_eq!(read["summary"]["waiting"], line);
    assert_eq!(read["transcript"][0]["unfinished"], line);
    assert_eq!(read["transcript"][0]["interrupted"], true);
    assert_ne!(read["transcript"][0]["resume"], true);

    assert_eq!(next(&mut rx, "turn_started").await["input"], "Continue");
    assert_eq!(next(&mut rx, "turn_finished").await["ok"], true);
    assert_eq!(
        next(&mut rx, "turn_started").await["input"],
        "and then this"
    );
    assert_eq!(next(&mut rx, "turn_finished").await["ok"], true);
    assert_eq!(chat(&host).await["summary"]["waiting"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn stop_ends_a_chats_wait() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), 1).await;
    let mut rx = host.subscribe();
    limited(&host, &mut rx).await;
    host.call("cancel", json!({})).await.unwrap();
    let read = chat(&host).await;
    assert_eq!(read["summary"]["waiting"], Value::Null);
    tokio::time::sleep(Duration::from_secs(2 * 3600)).await;
    assert_eq!(chat(&host).await["transcript"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn choosing_another_model_with_a_message_goes_on_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), 1).await;
    let mut rx = host.subscribe();
    limited(&host, &mut rx).await;
    host.call(
        "send",
        json!({ "text": "use this one", "model": "ollama:other" }),
    )
    .await
    .unwrap();
    // Long before the reset. What that model answers is not this test's matter.
    let started = tokio::time::timeout(Duration::from_secs(10), next(&mut rx, "turn_started"));
    assert_eq!(started.await.expect("it kept waiting")["input"], "Continue");
}

#[tokio::test]
async fn choosing_another_model_alone_goes_on_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(dir.path(), 1).await;
    let mut rx = host.subscribe();
    limited(&host, &mut rx).await;
    host.call("model", json!({ "spec": "ollama:other" }))
        .await
        .unwrap();
    let started = tokio::time::timeout(Duration::from_secs(10), next(&mut rx, "turn_started"));
    assert_eq!(started.await.expect("it kept waiting")["input"], "Continue");
}

#[test]
fn a_chats_wait_goes_on_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = |paused: bool| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(paused)
            .build()
            .unwrap()
    };
    // Closing the runtime ends the first app, with its chat still waiting.
    runtime(false).block_on(async {
        let host = open(dir.path(), 1).await;
        let mut rx = host.subscribe();
        limited(&host, &mut rx).await;
    });
    runtime(true).block_on(async {
        let host = open(dir.path(), 0).await;
        let mut rx = host.subscribe();
        assert_eq!(next(&mut rx, "turn_started").await["input"], "Continue");
        assert_eq!(next(&mut rx, "turn_finished").await["ok"], true);
    });
}

#[tokio::test]
async fn now_and_the_phone_say_what_an_agents_task_waits_for() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(Limited {
            left: AtomicUsize::new(99),
        }))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let app = App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(
            ark_interact::ark_orchestrate::Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?,
        )
    });
    let host: Arc<Host> = ArkUi::new(app).open().await.unwrap().0;
    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    for (kind, input) in [
        ("spawn_agent", json!({ "spec": { "name": "mia" } })),
        (
            "submit_task",
            json!({ "agent": "mia", "task": { "objective": "Sort the orders" } }),
        ),
    ] {
        let target = json!({ "location": location, "kind": "project", "id": "" });
        host.call(
            "resource",
            json!({ "ref": target, "operation": { "kind": kind, "input": input } }),
        )
        .await
        .unwrap();
    }
    let mut said = Value::Null;
    for _ in 0..200 {
        said = host.call("agents", json!({ "all": true })).await.unwrap();
        if !said[0]["waiting"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let words = said[0]["waiting"]["words"].as_str().unwrap_or_default();
    assert!(words.starts_with("Waiting for Claude, until "), "{said}");
    // No start time: the line counts no minutes.
    assert_eq!(said[0]["waiting"]["since_ms"], Value::Null);
}
