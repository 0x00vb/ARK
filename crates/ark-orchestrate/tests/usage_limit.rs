//! A provider's usage limit is a wait, not a failure. A made-up provider says it is at its
//! limit; tokio's paused clock stands for the hours until the reset.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_model::{Completion, Message, Provider, ProviderError, ToolDef, Usage};
use ark_orchestrate::*;
use ark_os::time::now_ms;
use ark_sdk::prelude::*;
use serde_json::json;

/// At its usage limit for the first `left` calls, then answering.
struct Limited {
    left: AtomicUsize,
    calls: AtomicUsize,
    resets_at_ms: Option<u64>,
}

impl Limited {
    fn new(times: usize, resets_at_ms: Option<u64>) -> Arc<Self> {
        Arc::new(Limited {
            left: AtomicUsize::new(times),
            calls: AtomicUsize::new(0),
            resets_at_ms,
        })
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl Provider for Limited {
    async fn complete(
        &self,
        _system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let limited = self
            .left
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        if limited.is_ok() {
            return Err(ProviderError::UsageLimit {
                provider: "claude".into(),
                words: "You've hit your 5-hour limit".into(),
                resets_at_ms: self.resets_at_ms,
            });
        }
        Ok(Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::measured(100, 20),
        })
    }
    fn describe(&self) -> String {
        "limited".into()
    }
}

/// One model of a chain: its account's name, and whether it shows words before it answers
/// or refuses.
struct Model(&'static str, bool, Arc<Limited>);

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        self.2.complete(system, messages, tools).await
    }
    async fn complete_streaming(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: ark_model::TextSink<'_>,
    ) -> ark_model::Result<Completion> {
        if self.1 {
            on_text("half");
        }
        self.2.complete(system, messages, tools).await
    }
    fn describe(&self) -> String {
        self.0.into()
    }
}

fn in_an_hour() -> Option<u64> {
    Some(now_ms() + 3_600_000)
}

struct Fixture {
    _dir: tempfile::TempDir,
    ark: Ark,
    project: Project,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("p", "").unwrap();
        Fixture {
            _dir: dir,
            ark,
            project,
        }
    }

    fn orch(&self, claude: &Arc<Limited>, other: &Arc<Limited>) -> Orchestrator {
        let (claude, other) = (claude.clone(), other.clone());
        Orchestrator::builder(&self.ark, &self.project)
            .configure_models(move |b| {
                b.provider("claude", claude as Arc<dyn Provider>)
                    .provider("other", other as Arc<dyn Provider>)
            })
            .build()
            .unwrap()
    }
}

impl Fixture {
    /// An orchestrator whose model `chain` is one chain that stays where it moved.
    fn chain(&self, first: Model, second: Model) -> Orchestrator {
        let links: Vec<Arc<dyn Provider>> = vec![Arc::new(first), Arc::new(second)];
        let chain: Arc<dyn Provider> = Arc::new(ark_model::Fallback::new(links).staying());
        Orchestrator::builder(&self.ark, &self.project)
            .configure_models(move |b| b.provider("chain", chain.clone()))
            .build()
            .unwrap()
    }
}

#[tokio::test]
async fn a_new_task_goes_back_to_the_preferred_model_once_its_limit_is_over() {
    let f = Fixture::new();
    let first = Limited::new(1, Some(now_ms() + 1500));
    let second = Limited::new(0, None);
    let o = f.chain(
        Model("back-a sonnet", false, first.clone()),
        Model("back-b gpt", false, second.clone()),
    );
    o.spawn(AgentSpec::new("w").model("chain")).await.unwrap();
    let done = o.run("w", TaskSpec::new("work")).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!((first.calls(), second.calls()), (1, 1));
    tokio::time::sleep(Duration::from_millis(1700)).await;
    let done = o.run("w", TaskSpec::new("more")).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!((first.calls(), second.calls()), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn a_limit_after_words_were_shown_goes_on_at_once_with_another_model() {
    let f = Fixture::new();
    let first = Limited::new(usize::MAX, None);
    let second = Limited::new(0, None);
    let o = f.chain(
        Model("once-a sonnet", true, first.clone()),
        Model("once-b gpt", false, second.clone()),
    );
    o.spawn(AgentSpec::new("w").model("chain")).await.unwrap();
    let started = tokio::time::Instant::now();
    let done = o.run("w", TaskSpec::new("work")).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!((first.calls(), second.calls()), (1, 1));
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "it waited {took:?}");
}

/// The task once it waits for the limit.
async fn waiting(o: &Orchestrator, id: &str) -> TaskRecord {
    for _ in 0..2000 {
        let task = o.task(id).unwrap();
        assert!(!task.state.is_final(), "ended: {:?}", task.error);
        let says = task.waiting_on.as_deref().unwrap_or_default();
        if says.starts_with("Claude, until ") {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("it never waited: {:?}", o.task(id));
}

#[tokio::test(start_paused = true)]
async fn a_limited_task_waits_for_the_reset_and_goes_on_without_using_an_attempt() {
    let f = Fixture::new();
    let claude = Limited::new(2, in_an_hour());
    let o = f.orch(&claude, &claude);
    o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
    let id = o.submit("w", TaskSpec::new("work")).unwrap();
    let after = o
        .submit("w", TaskSpec::new("then").after([id.clone()]))
        .unwrap();

    let task = waiting(&o, &id).await;
    assert_eq!(task.state, TaskState::Queued);
    let says = task.waiting_on.unwrap();
    assert!(says.starts_with("Claude, until "), "{says}");
    // What waits for it waits too.
    assert!(!o.task(&after).unwrap().state.is_final());

    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!((done.max_attempts, done.limit_waits), (1, 2));
    assert!(done.limited_by.is_none() && done.retry_at_ms.is_none());
    assert_eq!(o.wait(&after).await.unwrap().state, TaskState::Done);
}

#[tokio::test(start_paused = true)]
async fn a_limit_with_no_reset_time_is_asked_about_less_and_less_and_not_for_ever() {
    let f = Fixture::new();
    let claude = Limited::new(usize::MAX, None);
    let o = f.orch(&claude, &claude);
    o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
    let started = tokio::time::Instant::now();
    let done = o.run("w", TaskSpec::new("work")).await.unwrap();
    assert_eq!(done.state, TaskState::Failed);
    assert_eq!(claude.calls(), 13);
    assert!(started.elapsed() > Duration::from_secs(8 * 3600));
}

#[tokio::test]
async fn stop_ends_the_wait() {
    let f = Fixture::new();
    let claude = Limited::new(1, in_an_hour());
    let o = f.orch(&claude, &claude);
    o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
    let id = o.submit("w", TaskSpec::new("work")).unwrap();
    waiting(&o, &id).await;
    o.cancel(&id).unwrap();
    assert_eq!(o.wait(&id).await.unwrap().state, TaskState::Cancelled);
    assert_eq!(claude.calls(), 1);
}

#[tokio::test]
async fn choosing_another_model_goes_on_at_once() {
    let f = Fixture::new();
    let claude = Limited::new(usize::MAX, in_an_hour());
    let other = Limited::new(0, None);
    let o = f.orch(&claude, &other);
    o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
    let id = o.submit("w", TaskSpec::new("work")).unwrap();
    waiting(&o, &id).await;
    o.select_idle_model("w", "other", "chosen").await.unwrap();
    let done = tokio::time::timeout(Duration::from_secs(10), o.wait(&id))
        .await
        .expect("it kept waiting")
        .unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!(other.calls(), 1);
}

#[tokio::test]
async fn a_stored_limit_wait_tries_again_at_once_after_a_restart() {
    let f = Fixture::new();
    let claude = Limited::new(0, None);
    {
        let o = f.orch(&claude, &claude);
        o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
    }
    let record = json!({
        "id": "t-dead0001", "project": f.project.id.to_string(), "owner": "w",
        "objective": "unfinished", "origin": { "by": "external" }, "state": "queued",
        "attempts": 1, "created_ms": 1, "started_ms": 1, "limited_by": "claude",
        "limit_waits": 1, "retry_at_ms": now_ms() + 3_600_000
    });
    f.ark
        .engine()
        .store
        .put_record("orch_task", "t-dead0001", f.project.id.as_str(), &record)
        .unwrap();
    let o = f.orch(&claude, &claude);
    // The stored wait would have held it an hour; after a restart it asks again now.
    let done = tokio::time::timeout(Duration::from_secs(10), o.wait("t-dead0001"))
        .await
        .expect("it kept waiting for the stored reset")
        .unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert_eq!(claude.calls(), 1);
}

#[tokio::test]
async fn work_given_during_the_wait_is_accepted_and_says_the_same() {
    let f = Fixture::new();
    let claude = Limited::new(usize::MAX, in_an_hour());
    let o = f.orch(&claude, &claude);
    o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
    let first = o.submit("w", TaskSpec::new("work")).unwrap();
    let said = waiting(&o, &first).await.waiting_on;
    let second = o.submit("w", TaskSpec::new("more")).unwrap();
    assert_eq!(waiting(&o, &second).await.waiting_on, said);
    o.cancel(&first).unwrap();
    o.cancel(&second).unwrap();
}

#[tokio::test]
async fn at_the_reset_what_a_person_waits_for_starts_first() {
    let f = Fixture::new();
    let claude = Limited::new(0, None);
    {
        let o = f.orch(&claude, &claude);
        o.spawn(AgentSpec::new("w").model("claude")).await.unwrap();
        o.spawn(AgentSpec::new("x").model("claude")).await.unwrap();
    }
    let at = now_ms() + 1500;
    for (id, owner, origin) in [
        (
            "t-back0001",
            "w",
            json!({ "by": "agent", "agent": "x", "task": "t-gone" }),
        ),
        ("t-mine0001", "x", json!({ "by": "external" })),
    ] {
        let record = json!({
            "id": id, "project": f.project.id.to_string(), "owner": owner,
            "objective": "unfinished", "origin": origin, "state": "queued",
            "attempts": 1, "created_ms": 1, "started_ms": 1, "limited_by": "claude",
            "limit_waits": 1, "retry_at_ms": at
        });
        f.ark
            .engine()
            .store
            .put_record("orch_task", id, f.project.id.as_str(), &record)
            .unwrap();
    }
    let o = f.orch(&claude, &claude);
    let mine = o.wait("t-mine0001").await.unwrap();
    assert_eq!(mine.state, TaskState::Done, "{:?}", mine.error);
    let back = o.wait("t-back0001").await.unwrap();
    assert_eq!(back.state, TaskState::Done, "{:?}", back.error);
    assert_eq!(claude.calls(), 2);
}
