//! "ARK chooses" through the orchestrator (ADR 0187): the kind of work is set when a chat
//! makes the agent, and nothing pay-per-use is ever picked. The catalog is this process's own:
//! the programs are stand-ins, so this file holds one test.
#![cfg(unix)]

use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use ark_model::pick::Work;
use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::{json, Value};

/// The chat's own model: it answers from its script and keeps what it was told.
#[derive(Default)]
struct Chat {
    replies: Mutex<VecDeque<Completion>>,
    seen: Mutex<String>,
}

#[async_trait::async_trait]
impl Provider for Chat {
    async fn complete(
        &self,
        _system: &str,
        messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let mut seen = self.seen.lock().unwrap();
        for m in messages {
            seen.push_str(&m.content);
            seen.push('\n');
        }
        let next = self.replies.lock().unwrap().pop_front();
        Ok(next.unwrap_or_else(|| reply("done", vec![])))
    }
    fn describe(&self) -> String {
        "chat".into()
    }
}

fn reply(content: &str, creates: Vec<Value>) -> Completion {
    Completion {
        content: content.into(),
        tool_calls: creates
            .into_iter()
            .enumerate()
            .map(|(i, arguments)| ToolCall {
                id: format!("c{i}"),
                name: match arguments.get("name") {
                    Some(_) => "agents.create".into(),
                    None => "agents.prefer".into(),
                },
                arguments,
            })
            .collect(),
        usage: Usage::measured(100, 20),
    }
}

/// The person, saying yes.
struct Yes;

#[async_trait::async_trait]
impl Approver for Yes {
    async fn decide(&self, _: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::AllowOnce
    }
}

#[tokio::test]
async fn a_chat_makes_agents_whose_model_ark_chooses() {
    let dir = tempfile::tempdir().unwrap();
    for program in ["ARK_CLAUDE_BIN", "ARK_CODEX_BIN", "ARK_OPENCODE_BIN"] {
        std::env::set_var(program, "/usr/bin/false");
    }
    std::env::set_var("OLLAMA_HOST", "http://127.0.0.1:1");
    std::env::set_var("ANTHROPIC_API_KEY", "not-a-key");
    for unset in [
        "OPENAI_API_KEY",
        "OPENCODE_GO_API_KEY",
        "ARK_MODEL_FALLBACK",
    ] {
        std::env::remove_var(unset);
    }

    let chat = Arc::new(Chat::default());
    let ark = Ark::builder()
        .store_root(dir.path().join("store"))
        .provider(chat.clone() as Arc<dyn Provider>)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    let mut session = ark.start_session(&project.id).unwrap();
    let opts = || TurnOptions {
        tools: vec![o.chat_tools()],
        ..Default::default()
    };

    // Only a pay-per-use key is ready: a clear refusal, and no agent.
    chat.replies.lock().unwrap().push_back(reply(
        "",
        vec![json!({"name": "scout", "role": "looks", "model": "auto"})],
    ));
    ark.ask_session(&mut session, "make a scout", opts(), |_| {})
        .await
        .unwrap();
    assert!(o.agent("scout").is_none(), "made on a model nobody chose");
    let told = chat.seen.lock().unwrap().clone();
    assert!(told.contains("no connected model fits"), "{told}");

    // A subscription is connected: each kind gets its model.
    let claude = dir.path().join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\necho '{\"loggedIn\": true, \"authMethod\": \"claude.ai\"}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("ARK_CLAUDE_BIN", &claude);
    let auto = |name: &str, work: &str| json!({"name": name, "role": "works", "model": "auto", "work": work});
    // The person says which models they want, and ARK keeps it.
    chat.replies.lock().unwrap().push_back(reply(
        "",
        vec![json!({"plan": ["claude:opus"], "build": ["claude:sonnet"]})],
    ));
    let asked = TurnOptions {
        approvals: Some(Arc::new(ApprovalGate::new(Arc::new(Yes)))),
        ..opts()
    };
    ark.ask_session(&mut session, "plan on opus", asked, |_| {})
        .await
        .unwrap();
    chat.replies.lock().unwrap().push_back(reply(
        "",
        vec![auto("planner", "plan"), auto("builder", "build")],
    ));
    ark.ask_session(&mut session, "make a planner and a builder", opts(), |_| {})
        .await
        .unwrap();
    for (name, work, model) in [
        ("planner", Work::Plan, "claude:opus"),
        ("builder", Work::Build, "claude:sonnet"),
    ] {
        let agent = o.agent(name).expect(name);
        assert_eq!(agent.spec.model.as_deref(), Some("auto"), "{name}");
        assert_eq!(agent.spec.work, Some(work), "{name}");
        assert_eq!(agent.model, model, "{name}");
        let node = o
            .graph()
            .agents
            .into_iter()
            .find(|a| a.name == name)
            .unwrap();
        assert!(node.auto && node.model == model, "{name}: both are read");
    }

    // The person writes to an agent they just set to "ARK chooses": the run is on the model
    // picked for its kind, never on one called "auto". The stand-in cannot answer, so only
    // which model was asked for counts.
    o.select_idle_model("builder", "claude:opus", "fixed")
        .await
        .unwrap();
    o.select_idle_model("builder", "auto", "chooses")
        .await
        .unwrap();
    let task = o
        .submit_once("builder", TaskSpec::new("hello"), "message")
        .await
        .unwrap();
    let done = o.wait(&task).await.unwrap();
    assert_eq!(done.model, "claude:sonnet", "{:?}", done.error);
}
