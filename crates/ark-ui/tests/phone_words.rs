//! A phone reads what an agent says while it works: its words between actions with the steps
//! under each, the words it is writing, and the same after a restart and from an older store.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_model::{self, Completion, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_tools::{ActionOutput, Adapter, RunCtx};
use ark_ui::access::Tokens;
use ark_ui::{Access, ArkUi};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

const PLAN: &str = "I will read the notes, with API_TOKEN=abcdef123456 set.";
const FOUND: &str = "Found the cause. Building again.";
const WRITING: &str = "The build is nearly green.";

struct Look;

#[async_trait::async_trait]
impl Adapter for Look {
    fn name(&self) -> &str {
        "look"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "look.at",
            "look at something",
            RiskTier::Observe,
        )]
    }
    async fn run(&self, _: &str, _: Value, _: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

/// Says `PLAN` and looks eight times, says `FOUND` and looks once, then writes `WRITING` and
/// waits for the test.
struct Script(Arc<Semaphore>);

#[async_trait::async_trait]
impl ark_model::Provider for Script {
    async fn complete(
        &self,
        system: &str,
        messages: &[ark_model::Message],
        tools: &[ark_model::ToolDef],
    ) -> ark_model::Result<Completion> {
        self.complete_streaming(system, messages, tools, &|_| {})
            .await
    }
    async fn complete_streaming(
        &self,
        _: &str,
        messages: &[ark_model::Message],
        _: &[ark_model::ToolDef],
        on_text: ark_model::TextSink<'_>,
    ) -> ark_model::Result<Completion> {
        let looked = messages.iter().filter(|m| m.tool_call_id.is_some()).count();
        let (said, calls) = match looked {
            0 => (PLAN, 0..8),
            8 => (FOUND, 8..9),
            _ => (WRITING, 0..0),
        };
        on_text(said);
        if calls.is_empty() {
            self.0.acquire().await.unwrap().forget();
        }
        Ok(Completion {
            content: said.into(),
            tool_calls: calls
                .map(|n| ToolCall {
                    id: format!("c{n}"),
                    name: "look.at".into(),
                    arguments: json!({ "what": n }),
                })
                .collect(),
            usage: Usage::default(),
        })
    }
    fn describe(&self) -> String {
        "m".into()
    }
}

fn app(dir: &Path, gate: Arc<Semaphore>) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(Script(gate)))
        .tool(Arc::new(Look))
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

struct Phone {
    url: String,
    token: String,
}

impl Phone {
    async fn open(&self, path: &str) -> reqwest::Response {
        let response = ark_os::http::client()
            .get(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{path}: {response:?}");
        response
    }
    async fn get(&self, path: &str) -> Value {
        self.open(path).await.json().await.unwrap()
    }
    /// The chat once `ready`.
    async fn chat(&self, id: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let mut read = Value::Null;
        for _ in 0..600 {
            read = self.get(&format!("/client/v1/chats/{id}")).await;
            if ready(&read) {
                return read;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the chat never got there: {read}");
    }
}

/// A runtime on `dir` in its own tokio runtime, so that leaving `work` stops it whole.
fn run<T>(dir: &Path, work: impl AsyncFnOnce(Phone, Arc<ark_ui::Host>, Arc<Semaphore>) -> T) -> T {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let gate = Arc::new(Semaphore::new(0));
        let tokens = Tokens::in_store(dir);
        let token = tokens
            .issue_external_client("owner", "Phone", "phone", Duration::from_secs(3600))
            .unwrap()
            .token;
        let (host, served) = ArkUi::new(app(dir, gate.clone()))
            .access(Access::Tokens(tokens))
            .serve_background("127.0.0.1:0")
            .await
            .unwrap();
        let url = format!("http://127.0.0.1:{}", served.port);
        work(Phone { url, token }, host, gate).await
    })
}

/// Read the stream until `text` holds `wanted`.
async fn hear(stream: &mut reqwest::Response, text: &mut String, wanted: &str) {
    while !text.contains(wanted) {
        let chunk = tokio::time::timeout(Duration::from_secs(30), stream.chunk())
            .await
            .unwrap_or_else(|_| panic!("never heard {wanted}: {text}"))
            .unwrap()
            .expect("the stream ended");
        text.push_str(&String::from_utf8_lossy(&chunk));
    }
}

#[test]
fn a_phone_reads_what_an_agent_says_live_after_it_ends_and_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (id, parts) = run(dir.path(), async |phone, host, gate| {
        let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
        host.call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": "spawn_agent",
                    "input": { "spec": { "name": "w", "title": "W", "tools": ["look.*"] } } },
            }),
        )
        .await
        .unwrap();
        let agents = phone.get("/client/v1/agents").await;
        let row = agents["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "w")
            .unwrap();
        let id = format!("agent:{}:w", row["project"].as_str().unwrap());

        let mut asked = phone.open("/client/v1/events?words=1").await;
        let mut older = phone.open("/client/v1/events").await;
        let hello = phone.get("/client/v1/hello").await;
        let input = json!({ "body": "Fix the build.", "attachmentIds": [] });
        let sent: Value = ark_os::http::client()
            .post(format!("{}/client/v1/mutations", phone.url))
            .bearer_auth(&phone.token)
            .json(&json!({
                "epoch": hello["mutationEpoch"], "counter": "1", "operation": "chat.send",
                "target": id, "input": input,
                "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sent["status"], "completed", "{sent}");

        // While it writes: the words so far, on the stream that asked and in a read.
        let mut heard = String::new();
        hear(&mut asked, &mut heard, &format!("\"text\":\"{WRITING}\"")).await;
        assert!(heard.contains(&format!("\"chat\":\"{id}\"")), "{heard}");
        let read = phone
            .chat(&id, |c| c["turns"][0]["writing"] == WRITING)
            .await;
        let turn = &read["turns"][0];
        assert_eq!(turn["running"], true);
        assert_eq!(turn["after"], read["messages"][0]["id"]);
        let parts = turn["parts"].clone();
        assert_eq!(parts.as_array().unwrap().len(), 2, "{read}");
        let plan = parts[0]["said"].as_str().unwrap();
        assert!(plan.starts_with("I will read the notes"), "{plan}");
        assert!(!plan.contains("abcdef123456"), "{plan}");
        assert_eq!(parts[0]["stepCount"], 8, "{read}");
        assert_eq!(parts[0]["steps"].as_array().unwrap().len(), 5, "{read}");
        assert_eq!(parts[1]["said"], FOUND);
        assert_eq!(parts[1]["stepCount"], 1, "{read}");

        gate.add_permits(10);
        let read = phone.chat(&id, |c| c["activeTurnId"].is_null()).await;
        let turn = &read["turns"][0];
        assert_eq!(turn["parts"], parts, "kept after the turn ends");
        assert_eq!(turn["running"], false);
        assert!(turn.get("writing").is_none(), "{read}");

        // A stream that did not ask hears the changes and no words.
        let mut plain = String::new();
        while let Ok(Ok(Some(chunk))) =
            tokio::time::timeout(Duration::from_secs(1), older.chunk()).await
        {
            plain.push_str(&String::from_utf8_lossy(&chunk));
        }
        assert!(plain.contains("data:"), "{plain}");
        assert!(!plain.contains("\"words\""), "{plain}");
        (id, parts)
    });

    let read = async |phone: Phone, _, _| phone.get(&format!("/client/v1/chats/{id}")).await;
    let again = run(dir.path(), read);
    assert_eq!(again["turns"][0]["parts"], parts, "after a restart");

    // Stored by a runtime that did not keep the words on the events.
    let db = rusqlite::Connection::open(dir.path().join("meta.db")).unwrap();
    let changed = db
        .execute(
            "UPDATE events SET json=json_remove(json, '$.said') WHERE json_extract(json, '$.said') IS NOT NULL",
            [],
        )
        .unwrap();
    assert_eq!(changed, 2);
    let old = run(dir.path(), read);
    assert_eq!(old["turns"][0]["parts"], parts, "an older store");
}
