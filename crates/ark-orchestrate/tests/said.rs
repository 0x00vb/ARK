//! What an agent says between its calls is kept with them: a reader that comes later (another
//! window, a reload, a restart) finds the words a live one saw, once, before the calls they came
//! with. Work stored before the events carried them reads the same, from its calls' records.

use std::sync::Arc;
use std::time::Duration;

use ark_model::{Completion, MockProvider, Provider, ToolCall, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use ark_tools::{ActionOutput, Adapter, RunCtx};
use serde_json::{json, Value};
use tokio::sync::Semaphore;

const PLAN: &str = "I will read the café notes first 📓.";
const FOUND: &str = "Found the cause. Building again.";
const ANSWER: &str = "The build is green.";

/// Its action `look.slow` ends when the test lets it.
struct Look(Arc<Semaphore>);

#[async_trait::async_trait]
impl Adapter for Look {
    fn name(&self) -> &str {
        "look"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        ["look.at", "look.slow"]
            .map(|name| ActionDescriptor::new(name, "look at something", RiskTier::Observe))
            .into()
    }
    async fn run(&self, action: &str, _: Value, _: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        if action == "look.slow" {
            self.0.acquire().await.unwrap().forget();
        }
        Ok(ActionOutput::json(json!({ "ok": action })))
    }
}

fn step(content: &str, calls: &[(&str, &str)]) -> Completion {
    Completion {
        content: content.into(),
        tool_calls: calls
            .iter()
            .map(|(id, name)| ToolCall {
                id: id.to_string(),
                name: name.to_string(),
                arguments: json!({ "what": id }),
            })
            .collect(),
        usage: Usage::default(),
    }
}

/// Each call of the task with what was said before it, then whatever else carries words.
fn told(events: &[OrchEvent]) -> Vec<(String, Option<String>)> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Agent {
                event: HarnessEvent::ToolCall { id, .. },
                ..
            } => Some((id.clone(), e.said.clone())),
            _ => e.said.clone().map(|said| ("not a call".into(), Some(said))),
        })
        .collect()
}

fn open(ark: &Ark, project: &Project, script: Vec<Completion>) -> Orchestrator {
    let model = Arc::new(MockProvider::new("m", script)) as Arc<dyn Provider>;
    Orchestrator::builder(ark, project)
        .configure_models(move |b| b.provider("m", model))
        .build()
        .unwrap()
}

#[tokio::test]
async fn what_an_agent_says_between_calls_is_read_later_as_it_was_live() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("unused", vec![])))
        .tool(Arc::new(Look(gate.clone())))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("p", "").unwrap();
    let o = open(
        &ark,
        &project,
        vec![
            step(PLAN, &[("a", "look.at"), ("b", "look.at")]),
            step("", &[("c", "look.at")]),
            step(FOUND, &[("d", "look.slow")]),
            // Asked once more, as an answer after words beside calls is (ADR 0122).
            step(ANSWER, &[]),
            step(ANSWER, &[]),
        ],
    );
    let mut live = o.subscribe();
    o.spawn(AgentSpec::new("w").model("m").tools(["look.*"]))
        .await
        .unwrap();
    let task = o.submit("w", TaskSpec::new("fix the build")).unwrap();

    let expected = vec![
        ("a".to_string(), Some(PLAN.to_string())),
        ("b".to_string(), None),
        ("c".to_string(), None),
        ("d".to_string(), Some(FOUND.to_string())),
    ];
    // A window opened while the last call still runs.
    for _ in 0..500 {
        if told(&o.task_trace(&task).unwrap()).len() == expected.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(told(&o.task_trace(&task).unwrap()), expected);
    assert_eq!(o.graph().tasks[0].writing, "", "said, not being written");
    gate.add_permits(1);
    let done = o.wait(&task).await.unwrap();
    assert_eq!(done.result.as_deref(), Some(ANSWER));
    assert_eq!(o.graph().tasks[0].writing, "", "the answer is the result");

    let (mut heard, mut writing, mut answer) = (Vec::new(), String::new(), String::new());
    while let Ok(e) = live.try_recv() {
        if let EventKind::Agent {
            event: HarnessEvent::TextDelta { text },
            ..
        } = &e.kind
        {
            let before: Vec<u16> = writing.encode_utf16().take(e.text_from.unwrap()).collect();
            assert_eq!(before.len(), e.text_from.unwrap(), "nothing was missed");
            writing = String::from_utf16(&before).unwrap() + text;
            answer.clone_from(&writing);
        }
        if e.said.is_some() {
            assert_eq!(e.said.as_deref(), Some(writing.trim()));
            writing.clear();
        }
        heard.push(e);
    }
    assert_eq!(told(&heard), expected);
    assert_eq!(answer, ANSWER);
    assert_eq!(told(&o.task_trace(&task).unwrap()), expected);
    assert_eq!(told(&o.events(0, 1000).unwrap()), expected);

    // Stored by a runtime that did not keep them on the events, and read after a restart.
    drop(o);
    let db = rusqlite::Connection::open(dir.path().join("meta.db")).unwrap();
    let changed = db
        .execute(
            "UPDATE events SET json=json_remove(json, '$.said') WHERE json_extract(json, '$.said') IS NOT NULL",
            [],
        )
        .unwrap();
    assert_eq!(changed, 2);
    let o = open(&ark, &project, vec![]);
    assert_eq!(told(&o.task_trace(&task).unwrap()), expected);
    assert_eq!(told(&o.events(0, 1000).unwrap()), expected);
}
