//! While the process closes to restart itself, no task starts: not one the person submits, not a
//! schedule's run, not a reflect. The gate is the process's, so these tests take turns.

use std::sync::Arc;

use ark_core::ProjectId;
use ark_model::{Completion, Message, MockProvider, Provider, ToolDef, Usage};
use ark_orchestrate::*;
use ark_runtime::learn::{self, Signal};
use ark_runtime::reflect;
use ark_sdk::prelude::*;
use tokio::sync::Notify;

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct App {
    _dir: tempfile::TempDir,
    ark: Ark,
    orch: Orchestrator,
}

async fn app() -> App {
    let model = Arc::new(
        MockProvider::new("m", vec![]).with_fallback(|_| Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::default(),
        }),
    );
    app_on(model).await
}

async fn app_on(model: Arc<dyn Provider>) -> App {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("p", "").unwrap();
    let orch = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| b.provider("m", model))
        .build()
        .unwrap();
    orch.spawn(AgentSpec::new("w").model("m")).await.unwrap();
    App {
        _dir: dir,
        ark,
        orch,
    }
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
    assert!(
        app.orch.tasks().is_empty(),
        "a refused submit must leave no stored task: {:?}",
        app.orch.tasks()
    );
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

#[tokio::test(flavor = "multi_thread")]
async fn a_client_turn_is_refused_while_the_app_closes_and_leaves_no_task() {
    let _turn = TURN.lock().await;
    let app = app().await;
    admission().restart_when(
        || true,
        || {
            let refused = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(app.orch.submit_once(
                    "w",
                    TaskSpec::new("write the notes"),
                    "request-1",
                ))
            });
            assert!(matches!(refused, Err(OrchError::Restarting)), "{refused:?}");
        },
    );
    assert!(app.orch.tasks().is_empty(), "{:?}", app.orch.tasks());
}

/// Answers a reflect request once `release` is set, and counts them.
struct Reflector {
    entered: Notify,
    release: Notify,
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl Provider for Reflector {
    async fn complete(
        &self,
        system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        assert_eq!(system, reflect::SYSTEM);
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(Completion {
            content: "{}".into(),
            tool_calls: vec![],
            usage: Usage::default(),
        })
    }
    fn describe(&self) -> String {
        "reflector".into()
    }
}

async fn due_for_a_reflect() -> (App, Arc<Reflector>) {
    let model = Arc::new(Reflector {
        entered: Notify::new(),
        release: Notify::new(),
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let app = app_on(model.clone()).await;
    let scope = ProjectId(app.orch.agent("w").unwrap().scope);
    for i in 0..12 {
        learn::record(
            &app.ark.engine().store,
            &scope,
            Signal::Stopped {
                task: format!("t{i}"),
            },
        )
        .unwrap();
    }
    (app, model)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reflect_is_skipped_while_the_app_closes_and_runs_on_the_next_tick() {
    let _turn = TURN.lock().await;
    let (app, model) = due_for_a_reflect().await;
    let now = ark_os::time::now_ms();
    admission().restart_when(
        || true,
        || {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(app.orch.tick_schedules(now))
            });
        },
    );
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    app.orch.tick_schedules(now).await;
    model.entered.notified().await;
    model.release.notify_one();
    until_no_ticket().await;
}

async fn until_no_ticket() {
    for _ in 0..500 {
        if admission().entering() == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the reflect never ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_reflect_keeps_the_restart_waiting() {
    let _turn = TURN.lock().await;
    let (app, model) = due_for_a_reflect().await;
    app.orch.tick_schedules(ark_os::time::now_ms()).await;
    model.entered.notified().await;
    assert_eq!(admission().entering(), 1, "a reflect in course is counted");
    let restarted = admission().restart_when(|| true, || panic!("restarted during a reflect"));
    assert!(!restarted);
    model.release.notify_one();
    until_no_ticket().await;
}
