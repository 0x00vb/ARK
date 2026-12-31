//! Whose work a run is (ADR 0149): each model call is the owner's or somebody else's, as the
//! work was started. A scripted model that may be lent writes down which; no network is needed.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Fallback, Message, Provider, ProviderError, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::ark_runtime::per_agent::{owners_call, serving, started_by_owner};
use ark_sdk::prelude::*;
use serde_json::json;
use tokio::sync::Semaphore;

/// A model on a lent sign-in: it writes down whose each call was and what it read.
struct Lent {
    replies: Mutex<VecDeque<Completion>>,
    calls: Mutex<Vec<(bool, String)>>,
    /// A call answers once it takes a permit.
    gate: Semaphore,
}

impl Lent {
    fn new() -> Arc<Self> {
        Arc::new(Lent {
            replies: Default::default(),
            calls: Default::default(),
            gate: Semaphore::new(0),
        })
    }
    fn open(&self) {
        self.gate.add_permits(1000);
    }
    fn calls(&self) -> Vec<(bool, String)> {
        self.calls.lock().unwrap().clone()
    }
    fn read(&self, words: &str) -> Vec<bool> {
        let with = |(_, text): &(bool, String)| text.contains(words);
        let calls = self.calls();
        calls.iter().filter(|c| with(c)).map(|c| c.0).collect()
    }
}

#[async_trait::async_trait]
impl Provider for Lent {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let text: Vec<&str> = messages.iter().map(|m| m.content.as_str()).collect();
        self.calls
            .lock()
            .unwrap()
            .push((owners_call(), text.join("\n")));
        self.gate.acquire().await.unwrap().forget();
        let next = self.replies.lock().unwrap().pop_front();
        Ok(next.unwrap_or_else(|| Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::measured(100, 20),
        }))
    }
    fn may_be_lent(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "lent claude:sonnet".into()
    }
}

/// A model of this computer that is down, so its chain goes on to the lent one.
struct Down;

#[async_trait::async_trait]
impl Provider for Down {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        Err(ProviderError::Api {
            provider: "down".into(),
            detail: "the model went away".into(),
        })
    }
    fn describe(&self) -> String {
        "down one".into()
    }
}

struct Doc;

#[async_trait::async_trait]
impl Adapter for Doc {
    fn name(&self) -> &str {
        "doc"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new("doc.save", "save", RiskTier::Mutate)]
    }
    async fn run(
        &self,
        _: &str,
        _: serde_json::Value,
        _: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        Ok(ActionOutput::json(json!({ "saved": true })))
    }
}

struct App {
    _dir: tempfile::TempDir,
    ark: Ark,
    project: Project,
    model: Arc<dyn Provider>,
}

impl App {
    fn new(model: Arc<dyn Provider>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ark = Ark::builder()
            .store_root(dir.path())
            .tool(Arc::new(Doc))
            .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("p", "").unwrap();
        App {
            _dir: dir,
            ark,
            project,
            model,
        }
    }
    /// What a new process builds over the store.
    fn orch(&self) -> Orchestrator {
        let model = self.model.clone();
        Orchestrator::builder(&self.ark, &self.project)
            .configure_models(move |b| b.provider("m", model))
            .build()
            .unwrap()
    }
    async fn with_agent(&self) -> Orchestrator {
        let o = self.orch();
        let agent = AgentSpec::new("w").model("m").tools(["doc.*"]);
        o.spawn(agent.allow_mutate(true)).await.unwrap();
        o
    }
}

/// What the owner's window does.
async fn owner<T>(call: impl std::future::Future<Output = T>) -> T {
    started_by_owner(true, call).await
}

/// What a teammate's joined computer does.
async fn teammate<T>(call: impl std::future::Future<Output = T>) -> T {
    started_by_owner(false, serving(true, call)).await
}

async fn until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..400 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never: {what}");
}

fn hourly() -> When {
    When::every_minutes(60)
}

#[tokio::test]
async fn a_teammate_running_the_owners_schedule_runs_it_as_themself() {
    let m = Lent::new();
    m.open();
    let app = App::new(m.clone());
    let o = app.with_agent().await;
    let s = owner(async { o.schedule("w", TaskSpec::new("report"), hourly()) })
        .await
        .unwrap();

    let run = teammate(o.run_schedule_now(&s.id)).await.unwrap();
    o.wait(&run).await.unwrap();
    assert_eq!(m.read("report"), [false]);

    let run = owner(o.run_schedule_now(&s.id)).await.unwrap();
    o.wait(&run).await.unwrap();
    assert_eq!(m.read("report"), [false, true]);

    // Its own time is still the owner's.
    let due = o.schedules()[0].next_ms().unwrap();
    let run = o.tick_schedules(due).await;
    o.wait(&run[0]).await.unwrap();
    assert_eq!(m.read("report"), [false, true, true]);
}

#[tokio::test]
async fn what_carries_on_from_a_teammates_run_is_not_the_owners() {
    let m = Lent::new();
    m.open();
    let app = App::new(m.clone());
    let o = app.with_agent().await;
    let mut task = TaskSpec::new("report");
    task.expect = vec!["report.md".into()];
    let s = owner(async { o.schedule("w", task, hourly()) })
        .await
        .unwrap();
    m.replies.lock().unwrap().push_back(Completion {
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c0".into(),
            name: "doc.save".into(),
            arguments: json!({}),
        }],
        usage: Usage::measured(100, 20),
    });
    teammate(o.run_schedule_now(&s.id)).await.unwrap();
    until("the run carries on", || {
        !m.read("This run continues").is_empty()
    })
    .await;
    assert!(m.calls().iter().all(|(owners, _)| !owners));
}

#[tokio::test]
async fn only_the_owner_starts_their_paused_schedule_again() {
    let app = App::new(Lent::new());
    let o = app.with_agent().await;
    let s = owner(async { o.schedule("w", TaskSpec::new("report"), hourly()) })
        .await
        .unwrap();
    teammate(async { o.pause_schedule(&s.id) }).await.unwrap();
    let refused = teammate(async { o.resume_schedule(&s.id) }).await;
    assert!(refused.unwrap_err().to_string().contains("only the person"));
    assert!(
        o.resume_schedule(&s.id).is_err(),
        "nobody said who is asking"
    );
    assert!(o.schedules()[0].paused());
    owner(async { o.resume_schedule(&s.id) }).await.unwrap();

    let theirs = teammate(async { o.schedule("w", TaskSpec::new("theirs"), hourly()) })
        .await
        .unwrap();
    teammate(async { o.pause_schedule(&theirs.id) })
        .await
        .unwrap();
    teammate(async { o.resume_schedule(&theirs.id) })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_schedule_kept_before_it_said_whose_it_is_goes_on() {
    let m = Lent::new();
    m.open();
    let app = App::new(m.clone());
    let (mine, moved, theirs) = {
        let o = app.with_agent().await;
        let set = |words: &str| o.schedule("w", TaskSpec::new(words), hourly()).unwrap();
        let mine = set("mine");
        let moved = set("moved");
        let theirs = serving(true, async { set("theirs") }).await;
        (mine, moved, theirs)
    };
    let store = &app.ark.shared_engine().store;
    let project = app.project.id.as_str();
    for id in [&mine.id, &moved.id, &theirs.id] {
        let mut kept = store.get_record("orch_schedule", id).unwrap().unwrap();
        let task = kept["task"].as_object_mut().unwrap();
        assert!(task.remove("started_by").is_some());
        store
            .put_record("orch_schedule", id, project, &kept)
            .unwrap();
    }

    let o = app.orch();
    let later = ScheduleChange {
        when: Some(When::every_minutes(90)),
        ..Default::default()
    };
    // The owner changes it from their other computer: it is still theirs.
    let changed = async { o.change_schedule(&moved.id, later) };
    started_by_owner(true, serving(true, changed))
        .await
        .unwrap();
    let due = o.schedules().iter().filter_map(|s| s.next_ms()).max();
    let runs = o.tick_schedules(due.unwrap()).await;
    assert_eq!(runs.len(), 3);
    for run in &runs {
        o.wait(run).await.unwrap();
    }
    assert_eq!(m.read("mine"), [true]);
    assert_eq!(m.read("moved"), [true]);
    assert_eq!(m.read("theirs"), [false], "another computer had asked");
}

/// A teammate's words neither join the owner's running turn nor wait in the brief of the next
/// one, when it may be lent a sign-in, also as the second model of a chain.
async fn words_of_others_wait(chain: impl Fn(Arc<Lent>) -> Arc<dyn Provider>) {
    let m = Lent::new();
    let app = App::new(chain(m.clone()));
    let o = app.with_agent().await;
    let o = &o;
    let ask = |words: &'static str| async move { o.submit("w", TaskSpec::new(words)).unwrap() };

    let first = owner(ask("first")).await;
    until("the first turn asks its model", || m.calls().len() == 1).await;
    let joined = teammate(async { o.message("tomas", "w", "THEIR WORDS") }).await;
    assert!(!joined.unwrap(), "they do not join it");
    let joined = owner(async { o.message("user", "w", "OWNER WORDS") }).await;
    assert!(joined.unwrap(), "the owner's do");
    m.open();
    o.wait(&first).await.unwrap();

    let second = owner(ask("second")).await;
    o.wait(&second).await.unwrap();
    assert!(m.read("OWNER WORDS").contains(&true));
    assert!(m.read("THEIR WORDS").is_empty());
    assert_eq!(o.agent("w").unwrap().inbox.len(), 1, "they are kept");

    let third = teammate(ask("third")).await;
    o.wait(&third).await.unwrap();
    assert_eq!(m.read("THEIR WORDS"), [false]);
    assert!(o.agent("w").unwrap().inbox.is_empty());
}

#[tokio::test]
async fn a_teammates_words_stay_out_of_the_owners_lent_runs() {
    words_of_others_wait(|m| m).await;
}

#[tokio::test]
async fn a_teammates_words_stay_out_when_the_lent_model_is_the_second_of_a_chain() {
    words_of_others_wait(|m| Arc::new(Fallback::new(vec![Arc::new(Down), m]))).await;
}

#[tokio::test]
async fn work_run_again_is_of_whoever_asks() {
    let m = Lent::new();
    let app = App::new(m.clone());
    let o = app.with_agent().await;
    let task = owner(async { o.submit("w", TaskSpec::new("report")).unwrap() }).await;
    until("it asks its model", || m.calls().len() == 1).await;
    o.cancel(&task).unwrap();
    o.wait(&task).await.unwrap();
    m.open();
    teammate(async { o.retry(&task) }).await.unwrap();
    o.wait(&task).await.unwrap();
    assert_eq!(m.read("report"), [true, false]);
}

#[tokio::test]
async fn work_nobody_said_who_started_is_not_the_owners() {
    let m = Lent::new();
    m.open();
    let app = App::new(m.clone());
    let o = app.with_agent().await;
    let mut chat = TaskSpec::new("hello");
    chat.person = true;
    let task = o.submit("w", chat).unwrap();
    o.wait(&task).await.unwrap();
    assert_eq!(m.read("hello"), [false]);
}

fn starts(agent: &str, objective: &str) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c0".into(),
            name: "agents.start".into(),
            arguments: json!({ "to": agent, "objective": objective }),
        }],
        usage: Usage::measured(10, 5),
    }
}

/// The owner and a teammate ask in one chat, and both of their helpers end while a later turn
/// there is at work, so both results wait together. Each result continues the turn of the person who asked, and only that.
async fn results_go_back_to_who_asked(teammate_first: bool) {
    let (m, helpers) = (Lent::new(), Lent::new());
    // The two calls of each of the first two turns; the third turn waits.
    m.gate.add_permits(4);
    let app = App::new(m.clone());
    let models: (Arc<dyn Provider>, Arc<dyn Provider>) = (m.clone(), helpers.clone());
    let o = &Orchestrator::builder(&app.ark, &app.project)
        .configure_models(move |b| b.provider("m", models.0).provider("h", models.1))
        .build()
        .unwrap();
    let chief = AgentSpec::new("chief").model("m");
    o.spawn(chief.delegates_to(["mine", "theirs"]))
        .await
        .unwrap();
    for helper in ["mine", "theirs"] {
        o.spawn(AgentSpec::new(helper).model("h")).await.unwrap();
    }
    let mut people = [("mine", true), ("theirs", false)];
    if teammate_first {
        people.reverse();
    }
    for (name, owners) in people {
        let words = format!("part of {name}");
        m.replies.lock().unwrap().push_back(starts(name, &words));
        let mut chat = TaskSpec::new(format!("ask {name}"));
        chat.person = true;
        let turn = serving(!owners, o.run("chief", chat));
        started_by_owner(owners, turn).await.unwrap();
    }
    let mut chat = TaskSpec::new("one more");
    chat.person = true;
    let last = started_by_owner(!teammate_first, async { o.submit("chief", chat) });
    let last = last.await.unwrap();
    until("it is at work", || m.calls().len() == 5).await;
    helpers.open();
    let ended = || o.tasks().iter().filter(|t| t.state.is_final()).count();
    until("both helpers end", || ended() == 4).await;
    assert_eq!(o.agent("chief").unwrap().inbox.len(), 2);
    m.open();
    o.wait(&last).await.unwrap();
    let continued = || -> Vec<TaskRecord> {
        let tasks = o.tasks().into_iter();
        tasks.filter(|t| t.continues.is_some()).collect()
    };
    until("both go on", || {
        continued().len() == 2 && continued().iter().all(|t| t.state.is_final())
    })
    .await;
    assert_eq!(m.read("finished: part of mine"), [true]);
    assert_eq!(m.read("finished: part of theirs"), [false]);
    assert!(o.agent("chief").unwrap().inbox.is_empty());
}

#[tokio::test]
async fn results_in_a_shared_chat_go_back_to_who_asked_when_the_teammate_wrote_last() {
    results_go_back_to_who_asked(false).await;
}

#[tokio::test]
async fn results_in_a_shared_chat_go_back_to_who_asked_when_the_owner_wrote_last() {
    results_go_back_to_who_asked(true).await;
}
