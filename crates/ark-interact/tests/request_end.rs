//! A person's request that went to colleagues is one item in the attention list, on its last
//! answer, in its chat; colleagues' own results are not listed (ADR 0134). Scripted models.

use std::sync::Arc;
use std::time::Duration;

use ark_interact::{attention, Labels};
use ark_orchestrate::*;
use ark_sdk::prelude::ark_model::{self, Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_sdk::Ark;
use serde_json::json;

struct Model;

fn reply(text: &str, calls: Vec<ToolCall>) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: calls,
        usage: Usage::measured(10, 5),
    }
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let text = format!(
            "{system}\n{}",
            messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
        if text.contains("started by lead") {
            return Ok(reply("part done", vec![]));
        }
        if text.contains("colleagues you started from this chat have finished") {
            return Ok(reply("All parts are combined.", vec![]));
        }
        if messages
            .iter()
            .any(|m| m.tool_name.as_deref() == Some("agents.start"))
        {
            return Ok(reply("When they report back, I will combine them.", vec![]));
        }
        if text.contains("zzsplit") {
            let call = |n: usize, to: &str| ToolCall {
                id: format!("c{n}"),
                name: "agents.start".into(),
                arguments: json!({ "to": to, "objective": format!("Part {n} of the plan") }),
            };
            return Ok(reply("", vec![call(1, "h1"), call(2, "h2")]));
        }
        Ok(reply("hello", vec![]))
    }

    fn describe(&self) -> String {
        "m".into()
    }
}

#[tokio::test]
async fn a_request_that_went_to_colleagues_is_one_item_on_its_last_answer_and_seen_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .configure_models(|b| b.provider("m", Arc::new(Model) as Arc<dyn Provider>))
        .build()
        .unwrap();
    for name in ["lead", "h1", "h2"] {
        o.spawn(AgentSpec::new(name).model("m")).await.unwrap();
    }
    let mut hello = TaskSpec::new("hello there");
    hello.person = true;
    o.run("lead", hello).await.unwrap();
    let engine = ark.engine();
    assert!(
        attention::list(engine, &Labels::default()).is_empty(),
        "no colleagues, no item"
    );

    let mut ask = TaskSpec::new("zzsplit Plan the garden");
    ask.person = true;
    o.run("lead", ask).await.unwrap();
    for _ in 0..500 {
        let tasks = o.tasks();
        if tasks
            .iter()
            .any(|t| t.continues.is_some() && t.state.is_final())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let items = attention::list(engine, &Labels::default());
    assert_eq!(items.len(), 1, "{items:?}");
    let item = &items[0];
    assert_eq!(item.kind, attention::Kind::Finished);
    assert_eq!(item.line, "All parts are combined.");
    assert_eq!(item.title, "zzsplit Plan the garden");
    let chat = item.chat.clone().expect("the chat it ended in");
    assert_eq!(Some(chat.clone()), o.agent("lead").unwrap().session);
    assert_eq!(attention::seen_chat(engine, &chat), 1);
    assert!(attention::list(engine, &Labels::default()).is_empty());
}
