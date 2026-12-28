//! While the process closes to restart itself, no task starts: not one the person submits, not a
//! schedule's run. The gate is the process's, so these tests take turns.

use std::sync::Arc;

use ark_model::{Completion, MockProvider, Provider, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct App {
    _dir: tempfile::TempDir,
    orch: Orchestrator,
}

async fn app() -> App {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("p", "").unwrap();
    let model = Arc::new(
        MockProvider::new("m", vec![]).with_fallback(|_| Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::default(),
        }),
    );
    let orch = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| b.provider("m", model as Arc<dyn Provider>))
        .build()
        .unwrap();
    orch.spawn(AgentSpec::new("w").model("m")).await.unwrap();
    App { _dir: dir, orch }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_is_refused_while_the_app_closes_and_starts_after() {
    let _turn = TURN.lock().await;
    let app = app().await;
    let closed = admission().restart_when(
        || true,
        || {
            let refused = app.orch.submit("w", TaskSpec::new("write the notes"));
            assert!(matches!(refused, Err(OrchError::Restarting)), "{refused:?}");
        },
    );
    assert!(closed);
    let done = app
        .orch
        .run("w", TaskSpec::new("write the notes"))
        .await
        .unwrap();
    assert_eq!(done.result.as_deref(), Some("done"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_does_not_run_while_the_app_closes() {
    let _turn = TURN.lock().await;
    let app = app().await;
    let schedule = app
        .orch
        .schedule(
            "w",
            TaskSpec::new("count the stock"),
            When::daily_at("02:00").in_zone("UTC"),
        )
        .unwrap();
    let due = schedule.next_ms().unwrap();
    admission().restart_when(
        || true,
        || {
            let started = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(app.orch.tick_schedules(due))
            });
            assert!(started.is_empty(), "{started:?}");
        },
    );
    let states: Vec<_> = app.orch.tasks().iter().map(|t| t.state).collect();
    assert!(
        states.iter().all(|s| *s == TaskState::Queued),
        "nothing ran; what was admitted waits for the next process: {states:?}"
    );
}
