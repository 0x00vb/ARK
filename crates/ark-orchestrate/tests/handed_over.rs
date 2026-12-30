//! A task that continues after a stop does not hand the same work over again (ADR 0186): the
//! child it made before the stop is the answer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Message, MockProvider, Provider, Role, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::json;

const LEAD: &str = "lead the work";

/// The lead hands over `plan`, as (agent, objective), and answers with what came back. Every
/// other objective is a child's. While `stopping`, the lead never ends its turn and the
/// children in `held` never answer.
struct Model {
    plan: Vec<(&'static str, &'static str)>,
    held: Vec<&'static str>,
    stopping: AtomicBool,
    /// Each request's objective, brief and tool results.
    seen: Mutex<Vec<(String, String, String)>>,
}

impl Model {
    fn requests(&self, objective: &str) -> Vec<(String, String)> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|s| s.0 == objective)
            .map(|s| (s.1.clone(), s.2.clone()))
            .collect()
    }
}

fn say(content: String) -> Completion {
    Completion {
        content,
        tool_calls: vec![],
        usage: Usage::default(),
    }
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        _system: &str,
        messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let brief = messages
            .iter()
            .find(|m| m.content.contains("== OBJECTIVE ==\n"))
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let results: Vec<&str> = messages
            .iter()
            .filter(|m| matches!(m.role, Role::Tool))
            .map(|m| m.content.as_str())
            .collect();
        let after = results.join("\n");
        let objective = brief
            .split("== OBJECTIVE ==\n")
            .nth(1)
            .and_then(|rest| rest.lines().next())
            .unwrap_or_default()
            .to_string();
        self.seen
            .lock()
            .unwrap()
            .push((objective.clone(), brief, after.clone()));
        let stopping = self.stopping.load(Ordering::SeqCst);
        if objective != LEAD {
            if stopping && self.held.contains(&objective.as_str()) {
                std::future::pending::<()>().await;
            }
            return Ok(say(format!("result of {objective}")));
        }
        if !results.is_empty() {
            if stopping {
                std::future::pending::<()>().await;
            }
            return Ok(say(after));
        }
        // Before the stop, several hand-overs are not waited for, so that all are made.
        let wait = !stopping || self.plan.len() == 1;
        Ok(Completion {
            content: String::new(),
            tool_calls: self
                .plan
                .iter()
                .enumerate()
                .map(|(i, (to, objective))| ToolCall {
                    id: format!("c{i}"),
                    name: "agents.delegate".into(),
                    arguments: json!({ "to": to, "objective": objective, "wait": wait }),
                })
                .collect(),
            usage: Usage::default(),
        })
    }
    fn describe(&self) -> String {
        "handed-over".into()
    }
}

fn model(
    plan: &[(&'static str, &'static str)],
    held: &[&'static str],
    stopping: bool,
) -> Arc<Model> {
    Arc::new(Model {
        plan: plan.to_vec(),
        held: held.to_vec(),
        stopping: AtomicBool::new(stopping),
        seen: Mutex::default(),
    })
}

fn open(ark: &Ark, project: &Project, model: &Arc<Model>) -> Orchestrator {
    let model = model.clone();
    Orchestrator::builder(ark, project)
        .configure_models(move |b| b.provider("m", model as Arc<dyn Provider>))
        .build()
        .unwrap()
}

async fn spawn(o: &Orchestrator) {
    o.spawn(AgentSpec::new("w").model("m").delegates_to(["v"]))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("v").model("m")).await.unwrap();
}

fn ark() -> (tempfile::TempDir, Ark, Project) {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("p", "").unwrap();
    (dir, ark, project)
}

async fn until(what: impl Fn() -> bool) {
    for _ in 0..1000 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never got there");
}

/// Hand over `plan`, stop the process once the children in `held` are under way and the others
/// have ended, start again, and check that nothing was handed over twice.
fn stop_and_go_on(plan: &[(&'static str, &'static str)], held: &[&'static str]) {
    let (_dir, ark, project) = ark();
    let first = model(plan, held, true);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let ids: Vec<String> = runtime.block_on(async {
        let o = open(&ark, &project, &first);
        spawn(&o).await;
        let lead = o.submit("w", TaskSpec::new(LEAD)).unwrap();
        until(|| {
            let tasks = o.tasks();
            tasks.len() == plan.len() + 1
                && plan.iter().all(|(_, objective)| {
                    if held.contains(objective) {
                        !first.requests(objective).is_empty()
                    } else {
                        tasks
                            .iter()
                            .any(|t| t.objective == *objective && t.state == TaskState::Done)
                    }
                })
                // Parked on its one child, or in its next turn.
                && (plan.len() == 1 || first.requests(LEAD).len() == 2)
        })
        .await;
        let mut ids = vec![lead.clone()];
        ids.extend(
            o.tasks()
                .iter()
                .map(|t| t.id.clone())
                .filter(|id| *id != lead),
        );
        ids
    });
    // The process is gone: nothing of it runs, and its records name a process that is not there.
    runtime.shutdown_background();
    std::thread::sleep(Duration::from_millis(200));
    let store = &ark.engine().store;
    for id in &ids {
        let mut record = store.get_record("orch_task", id).unwrap().unwrap();
        if record["state"] != "done" {
            record["pid"] = json!(999_999);
            store
                .put_record("orch_task", id, project.id.as_str(), &record)
                .unwrap();
        }
    }

    let second = model(plan, &[], false);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let o = open(&ark, &project, &second);
        let done = o.wait(&ids[0]).await.unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
        assert_eq!(o.tasks().len(), ids.len(), "no new child: {:?}", o.tasks());
        let result = done.result.unwrap_or_default();
        for (_, objective) in plan {
            assert!(
                result.contains(&format!("result of {objective}")),
                "{result}"
            );
            let runs = second.requests(objective).len();
            assert_eq!(runs, usize::from(held.contains(objective)), "{objective}");
        }
        let brief = &second.requests(LEAD)[0].0;
        for (agent, objective) in plan {
            assert!(
                brief.lines().any(|l| l.contains("handed off to")
                    && l.contains(agent)
                    && l.contains(objective)),
                "{brief}"
            );
        }
        assert!(brief.contains("agents.wait"), "{brief}");
    });
}

#[test]
fn a_part_handed_over_before_a_stop_is_not_handed_over_again() {
    stop_and_go_on(&[("w", "count the stock")], &["count the stock"]);
}

#[test]
fn work_given_to_a_colleague_before_a_stop_is_not_given_again() {
    stop_and_go_on(&[("v", "count the stock")], &["count the stock"]);
}

#[test]
fn two_parts_handed_over_before_a_stop_each_run_once() {
    stop_and_go_on(
        &[("w", "count the stock"), ("w", "write the notes")],
        &["count the stock", "write the notes"],
    );
}

#[test]
fn a_part_that_ended_before_a_stop_is_not_run_again() {
    stop_and_go_on(
        &[("w", "count the stock"), ("w", "write the notes")],
        &["write the notes"],
    );
}

#[tokio::test]
async fn the_same_hand_over_asked_twice_in_one_run_is_two() {
    let (_dir, ark, project) = ark();
    let plan = [("w", "count the stock"), ("w", "count the stock")];
    let m = model(&plan, &[], false);
    let o = open(&ark, &project, &m);
    spawn(&o).await;
    let done = o.run("w", TaskSpec::new(LEAD)).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!(
        done.children.len(),
        2,
        "{:?} {:?}",
        done.result,
        done.tool_calls
    );
    assert_eq!(m.requests("count the stock").len(), 2);
    assert!(!m.requests(LEAD)[0].0.contains("handed off to"));
}
