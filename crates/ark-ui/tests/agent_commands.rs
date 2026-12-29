//! The commands of an agent's chat (`agent_command`): compact and skills run on the chat's
//! computer, their reply is drawn and nothing of them reaches the model or the chat.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};

/// A tool that holds its turn open until the test lets go.
struct Hold(Arc<tokio::sync::Notify>);

#[async_trait::async_trait]
impl Adapter for Hold {
    fn name(&self) -> &str {
        "hold"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new("hold.on", "wait", RiskTier::Read)]
    }
    async fn run(&self, _: &str, _: Value, _: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        self.0.notified().await;
        Ok(ActionOutput::json(json!({})))
    }
}

struct Fixture {
    host: Arc<Host>,
    release: Arc<tokio::sync::Notify>,
    asked: Arc<Mutex<Vec<String>>>,
    _dir: tempfile::TempDir,
}

async fn open(skill: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    if skill {
        let tidy = store.join("skills").join("tidy");
        std::fs::create_dir_all(&tidy).unwrap();
        std::fs::write(
            tidy.join("SKILL.md"),
            "---\nname: tidy\ndescription: Puts files in order.\n---\nSort them.\n",
        )
        .unwrap();
    }
    let release = Arc::new(tokio::sync::Notify::new());
    let asked: Arc<Mutex<Vec<String>>> = Default::default();
    let seen = asked.clone();
    let model: Arc<dyn ark_model::Provider> =
        Arc::new(MockProvider::new("m", vec![]).with_fallback(move |req| {
            let called = req.messages.iter().any(|m| m.tool_call_id.is_some());
            let hold = req
                .messages
                .last()
                .is_some_and(|m| m.content.contains("hold on"));
            seen.lock()
                .unwrap()
                .extend(req.messages.iter().map(|m| m.content.clone()));
            Completion {
                content: if hold && !called {
                    ""
                } else {
                    "Done. All of it is in order."
                }
                .into(),
                tool_calls: if hold && !called {
                    vec![ToolCall {
                        id: "c".into(),
                        name: "hold.on".into(),
                        arguments: json!({}),
                    }]
                } else {
                    vec![]
                },
                usage: Usage::default(),
            }
        }));
    let ark = Ark::builder()
        .store_root(&store)
        .tool(Arc::new(Hold(release.clone())))
        .profile(AgentProfile::builder().core_actions(["hold.on"]).build())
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
    Fixture {
        host: ArkUi::new(app).open().await.unwrap().0,
        release,
        asked,
        _dir: dir,
    }
}

async fn call(host: &Arc<Host>, operation: &str, input: Value) -> anyhow::Result<Value> {
    let location = host.call("summary", json!({})).await?["location"].clone();
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "project", "id": "" },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
}

async fn agent(host: &Arc<Host>, spec: Value) -> String {
    let name = spec["name"].as_str().unwrap().to_string();
    call(host, "spawn_agent", json!({ "spec": spec }))
        .await
        .unwrap();
    call(host, "agent_conversation_start", json!({ "agent": name }))
        .await
        .unwrap()["conversation"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn send(host: &Arc<Host>, agent: &str, chat: &str, words: &str) -> String {
    call(
        host,
        "submit_task",
        json!({ "agent": agent, "request_id": words, "task": { "objective": words, "thread": chat } }),
    )
    .await
    .unwrap()["task"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn finished(host: &Arc<Host>, task: &str) {
    for _ in 0..500 {
        let read = call(host, "task", json!({ "task": task })).await.unwrap();
        if read["task"]["state"] == "done" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the task did not finish");
}

/// Waits until a list of the agent's chats says `chat` is at work.
async fn working(host: &Arc<Host>, agent: &str, chat: &str) {
    for _ in 0..500 {
        let chats = call(host, "agent_conversations", json!({ "agent": agent }))
            .await
            .unwrap();
        if chats
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == chat && c["running"].is_string())
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the chat never showed as working");
}

async fn command(
    host: &Arc<Host>,
    agent: &str,
    chat: Value,
    command: &str,
) -> anyhow::Result<String> {
    let reply = call(
        host,
        "agent_command",
        json!({ "agent": agent, "chat": chat, "command": command }),
    )
    .await?;
    Ok(reply["report"].to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn compact_shortens_that_agent_chat_and_refuses_while_it_works() {
    let f = open(false).await;
    let host = &f.host;
    let chat = agent(host, json!({ "name": "scout" })).await;
    let id = json!({ "id": chat });
    for words in ["first thing", "second thing", "third thing"] {
        finished(host, &send(host, "scout", &chat, words).await).await;
    }
    let report = command(host, "scout", id.clone(), "compact").await.unwrap();
    assert!(report.contains("compacted"), "{report}");
    assert!(report.contains("2 turns folded"), "{report}");
    let read = host
        .call("chat_read", json!({ "session": chat }))
        .await
        .unwrap();
    assert_eq!(read["transcript"].as_array().unwrap().len(), 3);

    let held = send(host, "scout", &chat, "hold on").await;
    working(host, "scout", &chat).await;
    let refused = command(host, "scout", id.clone(), "compact")
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("at work"), "{refused}");
    f.release.notify_one();
    finished(host, &held).await;
    command(host, "scout", id, "compact").await.unwrap();
    assert!(
        !f.asked
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.contains("/compact")),
        "the command reached the model"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn compact_takes_only_a_chat_of_that_agent() {
    let f = open(false).await;
    let host = &f.host;
    agent(host, json!({ "name": "scout" })).await;
    let other = agent(host, json!({ "name": "clerk" })).await;
    let refused = command(host, "scout", json!({ "id": other }), "compact")
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("not a chat of this agent"), "{refused}");
    for chat in ["new", "first"] {
        let report = command(host, "scout", json!(chat), "compact")
            .await
            .unwrap();
        assert!(report.contains("This chat is empty"), "{chat}: {report}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn skills_are_the_ones_the_agent_was_given() {
    let f = open(true).await;
    let host = &f.host;
    agent(host, json!({ "name": "scout", "skills": ["tidy"] })).await;
    agent(host, json!({ "name": "clerk" })).await;
    let report = command(host, "scout", json!("new"), "skills")
        .await
        .unwrap();
    assert!(report.contains("Puts files in order."), "{report}");
    let report = command(host, "clerk", json!("new"), "skills")
        .await
        .unwrap();
    assert!(report.contains("No skills yet."), "{report}");
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_lists_both_kinds_of_commands() {
    let f = open(false).await;
    let hello = f.host.call("hello", json!({})).await.unwrap();
    let names: Vec<&str> = hello["agent_commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["new", "resume", "model", "compact", "skills", "stop"]
    );
    // The main chat's commands that also work while it is held on another computer.
    let mut held: Vec<&str> = hello["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["remote"] == true)
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    held.sort_unstable();
    assert_eq!(
        held,
        ["help", "new", "project", "resume", "sessions", "waiting"]
    );
}
