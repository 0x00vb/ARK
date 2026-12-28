//! Reflect on the orchestrator's tick (ADR 0166): who is due, who goes first, what stops it.
//! Scripted models only.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_core::ProjectId;
use ark_model::{Completion, Message, Provider, ToolDef, Usage};
use ark_orchestrate::*;
use ark_runtime::learn::{self, Signal};
use ark_runtime::reflect;
use ark_sdk::prelude::*;
use serde_json::{json, Value};
use tokio::sync::Notify;

/// Answers a reflect request with one lesson that cites its first signal; counts the requests.
struct Reflector {
    requests: Mutex<Vec<Value>>,
    reply: Mutex<Option<String>>,
}

impl Reflector {
    fn new() -> Arc<Self> {
        Arc::new(Reflector {
            requests: Mutex::new(Vec::new()),
            reply: Mutex::new(None),
        })
    }
    fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl Provider for Reflector {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        assert_eq!(system, reflect::SYSTEM);
        assert!(tools.is_empty(), "a reflect offers no tool");
        let input: Value = serde_json::from_str(&messages[0].content).unwrap();
        let first = input["signals"][0]["id"].as_str().unwrap().to_string();
        let n = self.calls();
        self.requests.lock().unwrap().push(input);
        let content = self.reply.lock().unwrap().clone().unwrap_or_else(|| {
            json!({"new": [{
                "scope": "agent", "topic": format!("dates {n}"), "when": "dates",
                "do": "Write dates as YYYY-MM-DD", "evidence": [first],
            }]})
            .to_string()
        });
        Ok(Completion {
            content,
            tool_calls: vec![],
            usage: Usage::measured(300, 60),
        })
    }
    fn describe(&self) -> String {
        "reflector".into()
    }
}

/// Holds an agent's task open until released.
struct Slow {
    entered: Notify,
    release: Notify,
    reflects: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl Provider for Slow {
    async fn complete(
        &self,
        system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        if system == reflect::SYSTEM {
            self.reflects
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(Completion {
                content: "{}".into(),
                tool_calls: vec![],
                usage: Usage::measured(10, 5),
            });
        }
        self.entered.notify_one();
        self.release.notified().await;
        Ok(Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::measured(10, 5),
        })
    }
    fn describe(&self) -> String {
        "slow".into()
    }
}

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
    model: Arc<Reflector>,
    slow: Arc<Slow>,
}

async fn world(agents: &[(&str, &str)]) -> World {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let model = Reflector::new();
    let slow = Arc::new(Slow {
        entered: Notify::new(),
        release: Notify::new(),
        reflects: std::sync::atomic::AtomicUsize::new(0),
    });
    let (m, s) = (model.clone(), slow.clone());
    let o = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| {
            b.provider("m", m as Arc<dyn Provider>)
                .provider("slow", s as Arc<dyn Provider>)
        })
        .build()
        .unwrap();
    for (name, spec) in agents {
        o.spawn(AgentSpec::new(*name).model(*spec)).await.unwrap();
    }
    World {
        _dir: dir,
        ark,
        o,
        model,
        slow,
    }
}

impl World {
    fn scope(&self, agent: &str) -> ProjectId {
        ProjectId(self.o.agent(agent).unwrap().scope)
    }

    fn signals(&self, agent: &str, n: usize) {
        for i in 0..n {
            learn::record(
                &self.ark.engine().store,
                &self.scope(agent),
                Signal::Stopped {
                    task: format!("{agent}-{i}"),
                },
            )
            .unwrap();
        }
    }

    fn said(&self, agent: &str, text: &str) {
        learn::record(
            &self.ark.engine().store,
            &self.scope(agent),
            Signal::Said {
                chat: "c".into(),
                turn: "t".into(),
                text: text.into(),
            },
        )
        .unwrap();
    }

    fn unread(&self, agent: &str) -> usize {
        reflect::unread(&self.ark.engine().store, &self.scope(agent))
            .unwrap()
            .len()
    }

    fn lessons(&self, agent: &str) -> usize {
        self.ark
            .engine()
            .store
            .project_memories(&self.scope(agent))
            .unwrap()
            .iter()
            .filter(|m| m.lesson.is_some())
            .count()
    }
}

async fn until(mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not happen");
}

async fn quiet() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

fn now() -> u64 {
    ark_os::time::now_ms()
}

#[tokio::test]
async fn twelve_signals_start_a_reflect_on_the_next_tick_and_it_writes_a_lesson() {
    let w = world(&[("scribe", "m")]).await;
    w.said("scribe", "Write dates as YYYY-MM-DD.");
    w.signals("scribe", 11);
    w.o.tick_schedules(now()).await;
    until(|| w.unread("scribe") == 0 && w.lessons("scribe") == 1).await;
    let requests = w.model.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["signals"].as_array().unwrap().len(), 12);
}

#[tokio::test]
async fn one_signal_waits_until_the_agent_has_been_quiet_for_twenty_minutes() {
    let w = world(&[("scribe", "m")]).await;
    w.signals("scribe", 1);
    let t = now();
    w.o.tick_schedules(t).await;
    quiet().await;
    assert_eq!(w.model.calls(), 0, "one signal, not quiet yet");
    w.o.tick_schedules(t + reflect::IDLE_MS + 1_000).await;
    until(|| w.unread("scribe") == 0).await;
    assert_eq!(w.model.calls(), 1);
}

#[tokio::test]
async fn an_agent_with_a_running_task_is_never_reflected_on() {
    let w = world(&[("busy", "slow")]).await;
    w.signals("busy", 12);
    let task = w.o.submit("busy", TaskSpec::new("work")).unwrap();
    w.slow.entered.notified().await;
    w.o.tick_schedules(now() + reflect::IDLE_MS * 2).await;
    quiet().await;
    assert_eq!(w.unread("busy"), 12);
    assert_eq!(w.slow.reflects.load(std::sync::atomic::Ordering::SeqCst), 0);
    w.slow.release.notify_one();
    w.o.wait(&task).await.unwrap();
    w.o.tick_schedules(now() + reflect::IDLE_MS * 2).await;
    until(|| w.unread("busy") == 0).await;
    assert_eq!(w.slow.reflects.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_agent_is_reflected_on_once_in_four_hours() {
    let w = world(&[("scribe", "m")]).await;
    w.signals("scribe", 12);
    let t = now();
    w.o.tick_schedules(t).await;
    until(|| w.unread("scribe") == 0).await;
    w.signals("scribe", 12);
    w.o.tick_schedules(t + reflect::WINDOW_MS - 1).await;
    quiet().await;
    assert_eq!(w.model.calls(), 1, "inside the window");
    w.o.tick_schedules(t + reflect::WINDOW_MS).await;
    until(|| w.unread("scribe") == 0).await;
    assert_eq!(w.model.calls(), 2);
}

#[tokio::test]
async fn one_reflect_a_tick_and_the_agent_served_longest_ago_goes_first() {
    let w = world(&[("ann", "m"), ("bob", "m"), ("cy", "m")]).await;
    for agent in ["ann", "bob", "cy"] {
        w.signals(agent, 12);
    }
    let t = now();
    let read = |w: &World| -> Vec<&'static str> {
        ["ann", "bob", "cy"]
            .into_iter()
            .filter(|a| w.unread(a) == 0)
            .collect()
    };
    w.o.tick_schedules(t).await;
    until(|| read(&w).len() == 1).await;
    quiet().await;
    assert_eq!(
        read(&w),
        ["ann"],
        "one on the first tick, never served first"
    );
    w.o.tick_schedules(t + 1_000).await;
    until(|| read(&w).len() == 2).await;
    quiet().await;
    assert_eq!(read(&w), ["ann", "bob"]);
    w.o.tick_schedules(t + 2_000).await;
    until(|| read(&w).len() == 3).await;
    assert_eq!(w.model.calls(), 3);
    for agent in ["ann", "bob", "cy"] {
        w.signals(agent, 12);
    }
    let later = t + reflect::WINDOW_MS + 10_000;
    w.o.tick_schedules(later).await;
    until(|| read(&w).len() == 1).await;
    quiet().await;
    assert_eq!(read(&w), ["ann"], "ann waited longest");
}

/// Resolves every lane but a reflect's.
struct NoLearn(Arc<dyn ModelResolver>);

#[async_trait::async_trait]
impl ModelResolver for NoLearn {
    async fn resolve(&self, lane: &str, spec: Option<&str>) -> Result<AgentModels, OrchError> {
        if lane.ends_with("/learn") {
            return Err(OrchError::NotAllowed("no model is configured".into()));
        }
        self.0.resolve(lane, spec).await
    }
    async fn close(&self, lane: &str) {
        self.0.close(lane).await;
    }
}

#[tokio::test]
async fn an_agent_with_no_model_that_resolves_is_skipped_and_its_signals_stay() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let model = Reflector::new();
    let models = Models::builder()
        .provider("m", model.clone() as Arc<dyn Provider>)
        .build();
    let o = Orchestrator::builder(&ark, &project)
        .models(Arc::new(NoLearn(Arc::new(models))))
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("lost").model("m")).await.unwrap();
    let scope = ProjectId(o.agent("lost").unwrap().scope);
    for i in 0..12 {
        learn::record(
            &ark.engine().store,
            &scope,
            Signal::Stopped {
                task: format!("t{i}"),
            },
        )
        .unwrap();
    }
    o.tick_schedules(now()).await;
    quiet().await;
    assert_eq!(
        reflect::unread(&ark.engine().store, &scope).unwrap().len(),
        12
    );
    assert_eq!(model.calls(), 0);
}

#[tokio::test]
async fn a_reply_that_is_not_json_leaves_the_signals_and_a_second_one_reads_them() {
    let w = world(&[("scribe", "m")]).await;
    *w.model.reply.lock().unwrap() = Some("sorry, I cannot".into());
    w.signals("scribe", 12);
    let t = now();
    w.o.tick_schedules(t).await;
    until(|| w.model.calls() == 1).await;
    quiet().await;
    assert_eq!((w.unread("scribe"), w.lessons("scribe")), (12, 0));
    w.o.tick_schedules(t + reflect::WINDOW_MS).await;
    until(|| w.unread("scribe") == 0).await;
    assert_eq!((w.model.calls(), w.lessons("scribe")), (2, 0));
}

#[tokio::test]
async fn a_day_past_its_cap_makes_no_call() {
    let w = world(&[("ann", "m"), ("bob", "m")]).await;
    learn::set_cap(&w.ark.engine().store, 100).unwrap();
    w.signals("ann", 12);
    w.signals("bob", 12);
    let t = now();
    w.o.tick_schedules(t).await;
    until(|| w.unread("ann") == 0).await;
    let day = learn::day(&w.ark.engine().store, t).unwrap();
    assert_eq!((day.calls, day.tokens()), (1, 360));
    w.o.tick_schedules(t + 1_000).await;
    quiet().await;
    assert_eq!(w.model.calls(), 1, "the 100 tokens of the day are used");
    assert_eq!(w.unread("bob"), 12);
}

/// Resolves every lane but `agent`'s reflect.
struct NoLearnFor(&'static str, Arc<dyn ModelResolver>);

#[async_trait::async_trait]
impl ModelResolver for NoLearnFor {
    async fn resolve(&self, lane: &str, spec: Option<&str>) -> Result<AgentModels, OrchError> {
        if lane.ends_with("/learn") && lane.contains(self.0) {
            return Err(OrchError::NotAllowed("no model is configured".into()));
        }
        self.1.resolve(lane, spec).await
    }
    async fn close(&self, lane: &str) {
        self.1.close(lane).await;
    }
}

#[tokio::test]
async fn an_agent_whose_reflect_fails_waits_its_window_and_the_next_agent_goes() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let model = Reflector::new();
    let models = Models::builder()
        .provider("m", model.clone() as Arc<dyn Provider>)
        .build();
    let o = Orchestrator::builder(&ark, &project)
        .models(Arc::new(NoLearnFor("aaa", Arc::new(models))))
        .build()
        .unwrap();
    let store = &ark.engine().store;
    let mut scopes = Vec::new();
    for name in ["aaa", "bbb"] {
        o.spawn(AgentSpec::new(name).model("m")).await.unwrap();
        let scope = ProjectId(o.agent(name).unwrap().scope);
        for i in 0..12 {
            learn::record(
                store,
                &scope,
                Signal::Stopped {
                    task: format!("t{i}"),
                },
            )
            .unwrap();
        }
        scopes.push(scope);
    }
    let t = now();
    o.tick_schedules(t).await;
    quiet().await;
    assert_eq!(
        reflect::pace(store, &scopes[0]).unwrap().last_ms,
        t,
        "aaa took its window"
    );
    o.tick_schedules(t + 1_000).await;
    until(|| reflect::unread(store, &scopes[1]).unwrap().is_empty()).await;
    assert_eq!(model.calls(), 1, "bbb was reflected on");
    assert_eq!(reflect::unread(store, &scopes[0]).unwrap().len(), 12);
}

#[tokio::test]
async fn an_unreadable_pace_counts_as_never_served_and_is_written_again() {
    let w = world(&[("scribe", "m")]).await;
    let store = &w.ark.engine().store;
    let scope = ProjectId(w.o.agent("scribe").unwrap().scope);
    store
        .put_record(
            reflect::STATE_KIND,
            scope.as_str(),
            "learn",
            &json!("broken"),
        )
        .unwrap();
    w.signals("scribe", 12);
    let t = now();
    w.o.tick_schedules(t).await;
    until(|| w.unread("scribe") == 0).await;
    assert_eq!(reflect::pace(store, &scope).unwrap().last_ms, t);
}
