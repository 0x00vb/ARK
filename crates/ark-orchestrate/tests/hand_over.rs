//! An agent the person makes reaches the others from the start (ADR 0189), and nobody else's
//! reach changes. Driven by scripted models.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::json;

/// Scripted replies, and every request's text.
struct Script {
    replies: Mutex<VecDeque<Completion>>,
    seen: Mutex<Vec<String>>,
}

impl Script {
    fn new(replies: Vec<Completion>) -> Arc<Self> {
        Arc::new(Script {
            replies: Mutex::new(replies.into()),
            seen: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait::async_trait]
impl Provider for Script {
    async fn complete(
        &self,
        _system: &str,
        messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let text: Vec<&str> = messages.iter().map(|m| m.content.as_str()).collect();
        self.seen.lock().unwrap().push(text.join("\n"));
        let next = self.replies.lock().unwrap().pop_front();
        Ok(next.unwrap_or_else(|| answer("(no more script)")))
    }
    fn describe(&self) -> String {
        "script".into()
    }
}

fn answer(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::measured(100, 20),
    }
}

fn delegate(names: &[&str]) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: names
            .iter()
            .enumerate()
            .map(|(i, to)| ToolCall {
                id: format!("c{i}"),
                name: "agents.delegate".into(),
                arguments: json!({ "to": to, "objective": format!("piece for {to}") }),
            })
            .collect(),
        usage: Usage::measured(100, 20),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    ark: Ark,
    project: Project,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    Fixture {
        _dir: dir,
        ark,
        project,
    }
}

fn orch(f: &Fixture, models: Vec<(&'static str, Arc<Script>)>) -> Orchestrator {
    Orchestrator::builder(&f.ark, &f.project)
        .configure_models(move |mut b| {
            for (name, p) in models {
                b = b.provider(name, p as Arc<dyn Provider>);
            }
            b
        })
        .build()
        .unwrap()
}

/// What a New agent form sends: every tool, and no list of colleagues.
fn formed(name: &str, model: &str) -> AgentSpec {
    serde_json::from_value(json!({
        "name": name, "role": "", "tools": ["*"], "allow_mutate": true,
        "delegates_to": [], "model": model,
    }))
    .unwrap()
}

fn delegates_of(o: &Orchestrator, name: &str) -> Vec<String> {
    o.agent(name).unwrap().spec.delegates_to
}

#[tokio::test]
async fn a_lead_gets_both_answers_from_agents_made_the_way_the_app_makes_them() {
    let f = fixture();
    let lead = Script::new(vec![
        delegate(&["coder", "tester"]),
        answer("Both pieces are back."),
    ]);
    let coder = Script::new(vec![answer("RESULT-CODER")]);
    let tester = Script::new(vec![answer("RESULT-TESTER")]);
    let o = orch(&f, vec![("l", lead.clone()), ("c", coder), ("t", tester)]);
    // The window, the phone, and the form of a client that spawns (Desktop, terminal).
    o.create_chat_agent(formed("lead", "l"), "window-1")
        .await
        .unwrap();
    o.create_once(formed("coder", "c"), "phone-1")
        .await
        .unwrap();
    o.spawn_for_person(formed("tester", "t")).await.unwrap();

    let id = o.submit("lead", TaskSpec::new("lead the team")).unwrap();
    let done = o.wait(&id).await.unwrap();

    assert_eq!(done.state, TaskState::Done);
    let last = lead.seen.lock().unwrap().last().cloned().unwrap();
    assert!(last.contains("RESULT-CODER"), "{last}");
    assert!(last.contains("RESULT-TESTER"), "{last}");
}

#[tokio::test]
async fn a_refused_hand_off_tells_the_model_it_was_not_done() {
    let f = fixture();
    let lead = Script::new(vec![delegate(&["tester"]), answer("done")]);
    let o = orch(&f, vec![("l", lead.clone())]);
    o.spawn(AgentSpec::new("lead").model("l")).await.unwrap();
    o.spawn(AgentSpec::new("coder").model("l")).await.unwrap();
    let mut tester = AgentSpec::new("tester").model("l");
    tester.title = "Tester".into();
    o.spawn(tester).await.unwrap();
    // It has one contact, so it has the tool.
    let mut spec = o.agent("lead").unwrap().spec;
    spec.delegates_to = vec!["coder".into()];
    o.spawn(spec).await.unwrap();

    let id = o.submit("lead", TaskSpec::new("lead the team")).unwrap();
    o.wait(&id).await.unwrap();

    let last = lead.seen.lock().unwrap().last().cloned().unwrap();
    assert!(
        last.contains("Tester did not get the work: piece for tester"),
        "{last}"
    );
    assert!(last.contains("Do not say it was done"), "{last}");
}

#[tokio::test]
async fn only_the_persons_new_agents_reach_everyone_and_a_written_list_stays() {
    let f = fixture();
    let o = orch(&f, vec![]);
    // A library app's own spawn, an outside program's agent, a list somebody wrote.
    o.spawn(AgentSpec::new("library")).await.unwrap();
    let mut outside = AgentSpec::new("bot");
    outside.made_by = "a program".into();
    o.spawn_for_person(outside).await.unwrap();
    o.spawn_for_person(AgentSpec::new("limited").delegates_to(["library"]))
        .await
        .unwrap();
    assert!(delegates_of(&o, "library").is_empty());
    assert!(delegates_of(&o, "bot").is_empty());
    assert_eq!(delegates_of(&o, "limited"), ["library"]);

    // A list the person emptied afterwards is meant: saving it again keeps it empty.
    let made = o.spawn_for_person(AgentSpec::new("new")).await.unwrap();
    assert_eq!(made.spec.delegates_to, ["*"]);
    let mut spec = made.spec;
    spec.delegates_to.clear();
    o.spawn_for_person(spec).await.unwrap();
    assert!(delegates_of(&o, "new").is_empty());
}

#[tokio::test]
async fn older_agents_with_an_empty_list_are_opened_once() {
    let f = fixture();
    let o = orch(&f, vec![]);
    for name in ["lead", "tester"] {
        o.spawn(AgentSpec::new(name)).await.unwrap();
    }
    let mut outside = AgentSpec::new("bot");
    outside.made_by = "a program".into();
    o.spawn(outside).await.unwrap();
    o.spawn(AgentSpec::new("helper").parent("lead"))
        .await
        .unwrap();

    o.open_reach_of_older_agents().unwrap();
    assert_eq!(delegates_of(&o, "lead"), ["*"]);
    assert_eq!(delegates_of(&o, "tester"), ["*"]);
    assert!(delegates_of(&o, "bot").is_empty());
    assert!(delegates_of(&o, "helper").is_empty());

    // Once: what is emptied or made empty after it stays.
    let mut spec = o.agent("lead").unwrap().spec;
    spec.delegates_to.clear();
    o.spawn(spec).await.unwrap();
    o.open_reach_of_older_agents().unwrap();
    assert!(delegates_of(&o, "lead").is_empty());
    drop(o);
    // It is stored.
    let again = orch(&f, vec![]);
    again.open_reach_of_older_agents().unwrap();
    assert!(delegates_of(&again, "lead").is_empty());
    assert_eq!(delegates_of(&again, "tester"), ["*"]);
}

#[tokio::test]
async fn a_project_where_somebody_wrote_a_list_is_left_as_it_is() {
    let f = fixture();
    let o = orch(&f, vec![]);
    o.spawn(AgentSpec::new("lead").delegates_to(["tester"]))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("tester")).await.unwrap();
    o.open_reach_of_older_agents().unwrap();
    assert!(delegates_of(&o, "tester").is_empty());
}
