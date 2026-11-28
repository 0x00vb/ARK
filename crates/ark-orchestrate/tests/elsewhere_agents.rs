//! An agent hands work to an agent on another computer (ADR 0140): a task here stands for it,
//! owns a card, keeps the person's turn from ending, and ends with the answer from there; the
//! chat continues and the request ends once. Scripted model and a scripted other computer.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::others::{Handoff, OtherAgent, OtherAgents};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::json;

const CONTINUED: &str = "colleagues you started from this chat have finished";

struct Model;

fn reply(text: &str, calls: Vec<(&str, serde_json::Value)>) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: calls
            .into_iter()
            .enumerate()
            .map(|(n, (name, arguments))| ToolCall {
                id: format!("c{n}"),
                name: name.into(),
                arguments,
            })
            .collect(),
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
        let called = |name: &str| {
            messages
                .iter()
                .any(|m| m.tool_name.as_deref() == Some(name))
        };
        if text.contains(CONTINUED) {
            return Ok(reply("The build is green.", vec![]));
        }
        let starts = messages
            .iter()
            .filter(|m| m.tool_name.as_deref() == Some("agents.start"))
            .count();
        if text.contains("zztwice") && starts == 1 {
            return Ok(reply(
                "",
                vec![(
                    "agents.start",
                    json!({ "to": "Builder", "objective": "Run the build" }),
                )],
            ));
        }
        if text.contains("zzremote") && !called("agents.start") {
            return Ok(reply(
                "",
                vec![(
                    "agents.start",
                    json!({ "to": "Builder", "objective": "Run the build" }),
                )],
            ));
        }
        if text.contains("zzscheduled") && !called("agents.start") {
            return Ok(reply(
                "",
                vec![(
                    "agents.start",
                    json!({ "to": "builder", "objective": "Run it" }),
                )],
            ));
        }
        if called("agents.start") {
            return Ok(reply("Started it on the laptop.", vec![]));
        }
        Ok(reply("ok", vec![]))
    }

    fn describe(&self) -> String {
        "m".into()
    }
}

#[derive(Default)]
struct Laptop {
    started: Mutex<Vec<Handoff>>,
    /// The next starts that fail, as an away computer would.
    away: Mutex<usize>,
}

#[async_trait::async_trait]
impl OtherAgents for Laptop {
    async fn listed(&self, _: &str, _: &str, _: &str) -> Vec<OtherAgent> {
        vec![OtherAgent {
            name: "builder".into(),
            title: "Builder".into(),
            place: "laptop".into(),
        }]
    }
    async fn start(&self, handoff: Handoff) -> Result<(), String> {
        self.started.lock().unwrap().push(handoff);
        let mut away = self.away.lock().unwrap();
        if *away > 0 {
            *away -= 1;
            return Err("laptop is not answering".into());
        }
        Ok(())
    }
    async fn message(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &OtherAgent,
        _: &str,
    ) -> Result<(), String> {
        Ok(())
    }
}

async fn world() -> (tempfile::TempDir, Orchestrator, Arc<Laptop>) {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .configure_models(|b| b.provider("m", Arc::new(Model) as Arc<dyn Provider>))
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("lead").model("m")).await.unwrap();
    let laptop = Arc::new(Laptop::default());
    o.set_others(laptop.clone());
    (dir, o, laptop)
}

fn said(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.person = true;
    t
}

async fn until(o: &Orchestrator, check: impl Fn(&[TaskRecord]) -> bool) {
    for _ in 0..500 {
        if check(&o.tasks()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {:?}", o.tasks());
}

#[tokio::test]
async fn an_agent_hands_work_to_an_agent_on_another_computer() {
    let (_dir, o, laptop) = world().await;
    let turn = o
        .run("lead", said("zzremote check the build"))
        .await
        .unwrap();
    let started = laptop.started.lock().unwrap().clone();
    assert_eq!(started.len(), 1, "the other computer was asked once");
    let h = &started[0];
    assert_eq!(
        (h.from.as_str(), h.task.as_str()),
        ("lead", turn.id.as_str())
    );
    assert_eq!(h.to.name, "builder");
    assert_eq!(h.objective, "Run the build");
    let stand_in = o.tasks().into_iter().find(|t| t.id == h.stand_in).unwrap();
    assert_eq!(stand_in.owner, "builder on laptop");
    assert_eq!(stand_in.elsewhere.as_deref(), Some("laptop"));
    assert!(
        !stand_in.state.is_final(),
        "it waits for the other computer"
    );
    let card = o
        .board()
        .into_iter()
        .find(|c| Some(&c.id) == stand_in.item.as_ref());
    assert_eq!(
        card.expect("a card").owner.as_deref(),
        Some("builder on laptop")
    );
    let tasks = o.tasks();
    assert_eq!(
        tasks.iter().filter(|t| t.ends_request(&tasks)).count(),
        0,
        "not ended yet"
    );

    assert!(
        o.finish_elsewhere(&h.stand_in, Ok("Built, 0 failures.".into()))
            .await
    );
    assert!(
        !o.finish_elsewhere(&h.stand_in, Ok("again".into())).await,
        "ends once"
    );
    until(&o, |tasks| tasks.iter().any(|t| t.ends_request(tasks))).await;
    let tasks = o.tasks();
    let ends: Vec<&TaskRecord> = tasks.iter().filter(|t| t.ends_request(&tasks)).collect();
    assert_eq!(ends.len(), 1, "{tasks:?}");
    assert_eq!(ends[0].continues.as_deref(), Some(turn.id.as_str()));
    assert_eq!(ends[0].result.as_deref(), Some("The build is green."));
}

#[tokio::test]
async fn only_the_persons_own_turn_reaches_another_computer() {
    let (_dir, o, laptop) = world().await;
    // Work the person did not type (here: started by the app, not a chat turn) stays here.
    o.run("lead", TaskSpec::new("zzscheduled run it"))
        .await
        .unwrap();
    assert!(laptop.started.lock().unwrap().is_empty());
    // A name that matches an agent here stays here.
    o.spawn(AgentSpec::new("builder").model("m")).await.unwrap();
    o.run("lead", said("zzremote check the build"))
        .await
        .unwrap();
    assert!(
        laptop.started.lock().unwrap().is_empty(),
        "the local builder is meant"
    );
}

#[tokio::test]
async fn a_hand_off_that_could_not_start_is_started_again() {
    let (_dir, o, laptop) = world().await;
    *laptop.away.lock().unwrap() = 1;
    // "zzremote" asks twice in one turn: the second call starts it after the first failed.
    o.run("lead", said("zzremote zztwice check the build"))
        .await
        .unwrap();
    let started = laptop.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2, "asked again after it could not start");
    assert_ne!(started[0].stand_in, started[1].stand_in, "a new task");
    let tasks = o.tasks();
    let first = tasks.iter().find(|t| t.id == started[0].stand_in).unwrap();
    let second = tasks.iter().find(|t| t.id == started[1].stand_in).unwrap();
    assert_eq!(first.state, TaskState::Failed);
    assert!(!second.state.is_final(), "the second waits for the laptop");
}
