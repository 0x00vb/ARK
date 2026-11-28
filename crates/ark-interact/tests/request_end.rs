//! A person's request that went to colleagues is one item in the attention list, on its last
//! answer, in its chat; colleagues' own results are not listed (ADR 0135). Scripted models.

use std::sync::Arc;
use std::time::Duration;

use ark_interact::{attention, Labels};
use ark_orchestrate::*;
use ark_sdk::prelude::ark_model::{self, Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_sdk::prelude::ProjectId;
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
        if text.contains("zzdel")
            && !messages
                .iter()
                .any(|m| m.tool_name.as_deref() == Some("agents.delegate"))
        {
            return Ok(reply(
                "",
                vec![ToolCall {
                    id: "d1".into(),
                    name: "agents.delegate".into(),
                    arguments: json!({ "to": "h1", "objective": "Part one of the plan" }),
                }],
            ));
        }
        if text.contains("zzdel") {
            return Ok(reply("Delegated part is in.", vec![]));
        }
        if text.contains("delegated by lead") {
            return Ok(reply("part done", vec![]));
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

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
}

async fn world() -> World {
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
    o.spawn(AgentSpec::new("lead").model("m").delegates_to(["h1"]))
        .await
        .unwrap();
    for name in ["h1", "h2"] {
        o.spawn(AgentSpec::new(name).model("m")).await.unwrap();
    }
    World { _dir: dir, ark, o }
}

async fn settled(o: &Orchestrator) {
    for _ in 0..500 {
        if o.tasks().iter().all(|t| t.state.is_final()) {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if o.tasks().iter().all(|t| t.state.is_final()) {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never settled");
}

fn said(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.person = true;
    t
}

#[tokio::test]
async fn a_request_that_went_to_colleagues_is_one_item_on_its_last_answer_and_seen_clears_it() {
    let w = world().await;
    w.o.run("lead", said("hello there")).await.unwrap();
    let engine = w.ark.engine();
    assert!(
        attention::list(engine, &Labels::default()).is_empty(),
        "no colleagues, no item"
    );
    w.o.run("lead", said("zzsplit Plan the garden"))
        .await
        .unwrap();
    settled(&w.o).await;
    let items = attention::list(engine, &Labels::default());
    assert_eq!(items.len(), 1, "{items:?}");
    let item = &items[0];
    assert_eq!(item.kind, attention::Kind::Finished);
    assert_eq!(item.line, "All parts are combined.");
    assert_eq!(item.title, "zzsplit Plan the garden");
    let chat = item.chat.clone().expect("the chat it ended in");
    assert_eq!(Some(chat.clone()), w.o.agent("lead").unwrap().session);
    assert_eq!(attention::seen_chat(engine, &chat), 1);
    assert!(attention::list(engine, &Labels::default()).is_empty());
}

#[tokio::test]
async fn a_turn_that_delegated_and_waited_is_one_item() {
    let w = world().await;
    w.o.run("lead", said("zzdel Plan the garden"))
        .await
        .unwrap();
    settled(&w.o).await;
    let items = attention::list(w.ark.engine(), &Labels::default());
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].line, "Delegated part is in.");
}

#[tokio::test]
async fn the_end_of_a_request_is_the_same_item_after_a_restart_so_it_is_told_once() {
    let w = world().await;
    w.o.run("lead", said("zzsplit Plan the garden"))
        .await
        .unwrap();
    settled(&w.o).await;
    let engine = w.ark.engine();
    let before = attention::list(engine, &Labels::default());
    assert_eq!(before.len(), 1);
    // A notice went out for it (the host marks it, with no window open: ADR 0047).
    attention::mark_notified(engine, &before[0].id).unwrap();
    drop(w.o);
    let project = engine
        .store
        .get_project(&ProjectId(before[0].project.clone()))
        .unwrap()
        .unwrap();
    let again = Orchestrator::builder(&w.ark, &project)
        .configure_models(|b| b.provider("m", Arc::new(Model) as Arc<dyn Provider>))
        .build()
        .unwrap();
    settled(&again).await;
    let after = attention::list(engine, &Labels::default());
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, before[0].id);
    assert!(attention::notified(engine).contains(&after[0].id));
}
