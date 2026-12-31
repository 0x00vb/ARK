//! No fixed number of tasks: 100 at once on a scripted model, bounded by memory alone.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_model::{Completion, Message, Provider, ToolDef};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use tokio::sync::Semaphore;

const TASKS: usize = 100;

/// Answers at once; a "held" job when it is let go, a "long" one never.
struct Model {
    go: Arc<Semaphore>,
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        _system: &str,
        messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        if messages.iter().any(|m| m.content.contains("long")) {
            std::future::pending::<()>().await;
        }
        if messages.iter().any(|m| m.content.contains("held")) {
            self.go.acquire().await.unwrap().forget();
        }
        Ok(Completion {
            content: "done".into(),
            ..Default::default()
        })
    }
    fn model_id(&self) -> String {
        "m".into()
    }
    fn describe(&self) -> String {
        "scripted".into()
    }
}

struct World {
    _dir: tempfile::TempDir,
    o: Orchestrator,
    room: Arc<AtomicI64>,
    /// One "held" job ends for each permit.
    go: Arc<Semaphore>,
}

/// 100 agents and the person's own, on a computer with room for `room` more.
async fn world(room: i64) -> World {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let room = Arc::new(AtomicI64::new(room));
    let now = room.clone();
    let go = Arc::new(Semaphore::new(0));
    let model = Arc::new(Model { go: go.clone() });
    let o = Orchestrator::builder(&ark, &project)
        .room(Arc::new(move || now.load(Ordering::SeqCst)))
        .configure_models(move |b| b.provider("m", model.clone() as Arc<dyn Provider>))
        .build()
        .unwrap();
    for i in 0..TASKS {
        o.spawn(AgentSpec::new(format!("a{i}")).model("m"))
            .await
            .unwrap();
    }
    o.spawn(AgentSpec::new("mine").model("m")).await.unwrap();
    World {
        _dir: dir,
        o,
        room,
        go,
    }
}

fn submit(w: &World, objective: &str) -> Vec<String> {
    (0..TASKS)
        .map(|i| {
            w.o.submit(&format!("a{i}"), TaskSpec::new(objective))
                .unwrap()
        })
        .collect()
}

fn count(w: &World, ids: &[String], state: TaskState) -> usize {
    ids.iter()
        .filter(|id| w.o.task(id).unwrap().state == state)
        .count()
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..2000 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hundred_tasks_wait_for_memory_all_run_with_it_and_stop_ends_them() {
    let w = world(0).await;
    let ids = submit(&w, "long job");
    // A task is queued a moment before it has found no place and says so.
    until("one to run and the rest to say they wait", || {
        let waiting = ids.iter().filter(|id| {
            let t = w.o.task(id).unwrap();
            t.state == TaskState::Queued && t.waiting_on.as_deref() == Some(WAITING_TURN)
        });
        waiting.count() == TASKS - 1 && count(&w, &ids, TaskState::Running) == 1
    })
    .await;
    w.room.store(10_000, Ordering::SeqCst);
    until("all to run", || {
        count(&w, &ids, TaskState::Running) == TASKS
    })
    .await;
    for id in &ids {
        w.o.cancel(id).unwrap();
    }
    until("all to end", || {
        count(&w, &ids, TaskState::Cancelled) == TASKS
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_persons_message_is_answered_while_a_hundred_tasks_run() {
    let w = world(10_000).await;
    let ids = submit(&w, "held job");
    let account = || w.o.graph().accounts.remove(0);
    let in_line = || account().waiting;
    until("every request to be sent or in line", || {
        account().in_flight + in_line() == TASKS
    })
    .await;
    let agents = in_line();
    // No memory left: the person's turn starts all the same.
    w.room.store(0, Ordering::SeqCst);
    let mut said = TaskSpec::new("hello");
    said.person = true;
    let said = w.o.submit("mine", said).unwrap();
    until("the person's request to be in line", || {
        in_line() == agents + 1
    })
    .await;
    // One agent's request may stand before it, never the rest of them.
    w.go.add_permits(2);
    until("the person to be answered", || {
        w.o.task(&said).unwrap().state == TaskState::Done
    })
    .await;
    w.go.add_permits(TASKS);
    for id in &ids {
        assert_eq!(w.o.wait(id).await.unwrap().state, TaskState::Done);
    }
}
