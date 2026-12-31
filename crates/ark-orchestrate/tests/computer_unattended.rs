//! ADR 0181: an agent in Auto uses the Computer in work nobody watches without asking, one in Ask
//! first asks, and what must have the person stops both. The screen is the fake one; the model is
//! a script.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_runtime::{ApprovalDecision, ApprovalGate, ApprovalRequest, Approver};
use ark_sdk::prelude::ark_computer::{fake::FakeScreen, ComputerService};
use ark_sdk::prelude::*;
use serde_json::{json, Value};

struct Script {
    replies: Mutex<VecDeque<Completion>>,
    results: Mutex<Vec<String>>,
    /// Runs once, when this many replies are left: the person acts while the run goes.
    during: Mutex<Option<(usize, Act)>>,
}

type Act = Box<dyn FnOnce() -> tokio::task::JoinHandle<()> + Send>;

fn calls(plan: Vec<(&str, Value)>) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: plan
            .into_iter()
            .enumerate()
            .map(|(i, (name, arguments))| ToolCall {
                id: format!("c{i}"),
                name: name.into(),
                arguments,
            })
            .collect(),
        usage: Usage::measured(10, 5),
    }
}

fn answer(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::measured(10, 5),
    }
}

#[async_trait::async_trait]
impl Provider for Script {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let left = self.replies.lock().unwrap().len();
        let act = self
            .during
            .lock()
            .unwrap()
            .take_if(|(at, _)| *at == left)
            .map(|(_, act)| act());
        if let Some(saved) = act {
            saved.await.unwrap();
        }
        if let Some(last) = messages.iter().rev().find(|m| m.tool_name.is_some()) {
            self.results.lock().unwrap().push(last.content.clone());
        }
        Ok(self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| answer("done")))
    }
    fn describe(&self) -> String {
        "script".into()
    }
}

struct Deny(Arc<Mutex<Vec<ApprovalRequest>>>);

#[async_trait::async_trait]
impl Approver for Deny {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        self.0.lock().unwrap().push(request.clone());
        ApprovalDecision::Deny
    }
}

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
    screen: FakeScreen,
    script: Arc<Script>,
    asked: Arc<Mutex<Vec<ApprovalRequest>>>,
}

fn world(screen: FakeScreen, plan: Vec<Completion>) -> World {
    let dir = tempfile::tempdir().unwrap();
    let svc = ComputerService::with_screen(Arc::new(screen.clone()));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .computer_with(svc)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let script = Arc::new(Script {
        replies: Mutex::new(plan.into()),
        results: Mutex::new(Vec::new()),
        during: Mutex::new(None),
    });
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (s, a) = (script.clone(), asked.clone());
    let o = Orchestrator::builder(&ark, &project)
        .approvals(Arc::new(ApprovalGate::new(Arc::new(Deny(a)))))
        .configure_models(move |b| b.provider("m", s as Arc<dyn Provider>))
        .build()
        .unwrap();
    World {
        _dir: dir,
        ark,
        o,
        screen,
        script,
        asked,
    }
}

impl World {
    async fn agent(&self, auto: bool) {
        self.o
            .spawn(
                AgentSpec::new("alfred")
                    .model("m")
                    .tools(["computer.*"])
                    .allow_mutate(auto),
            )
            .await
            .unwrap();
    }

    async fn scheduled_run(&self) -> TaskRecord {
        let s = self
            .o
            .schedule(
                "alfred",
                TaskSpec::new("write the note"),
                When::daily_at("02:00").in_zone("UTC"),
            )
            .unwrap();
        let id = self.o.run_schedule_now(&s.id).await.unwrap();
        tokio::time::timeout(Duration::from_secs(20), self.o.wait(&id))
            .await
            .expect("the run ends")
            .unwrap();
        self.o.task(&id).unwrap()
    }

    fn asked(&self) -> Vec<ApprovalRequest> {
        self.asked.lock().unwrap().clone()
    }

    fn log(&self) -> Vec<String> {
        self.screen.log.lock().unwrap().clone()
    }
}

fn write_the_note() -> Vec<Completion> {
    vec![
        calls(vec![("computer.look", json!({ "app": "Notes" }))]),
        calls(vec![(
            "computer.type",
            json!({ "app": "Notes", "ref": 1, "name": "Body", "text": "hola" }),
        )]),
        answer("wrote it"),
    ]
}

fn notes() -> FakeScreen {
    FakeScreen::new().app("Notes", &[("text field", "Body")])
}

#[tokio::test]
async fn a_scheduled_run_of_an_agent_in_auto_drives_the_screen_unasked() {
    let w = world(notes(), write_the_note());
    w.agent(true).await;
    let run = w.scheduled_run().await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert!(w.asked().is_empty(), "{:?}", w.asked());
    assert!(w.log().iter().any(|l| l.contains("hola")), "{:?}", w.log());
    let store = &w.ark.engine().store;
    let by: Vec<_> = run
        .tool_calls
        .iter()
        .filter(|c| c.action.starts_with("computer."))
        .map(|c| {
            store
                .list_projects()
                .unwrap()
                .iter()
                .find_map(|p| store.get_invocation(&p.id, &c.invocation).unwrap())
                .expect("the invocation is stored")
                .granted_by
        })
        .collect();
    assert_eq!(by.len(), 2);
    assert!(
        by.iter()
            .all(|g| g.as_deref().is_some_and(|g| g == "alfred")),
        "{by:?}"
    );
}

#[tokio::test]
async fn an_agent_set_to_ask_first_while_its_run_goes_asks_from_the_next_call() {
    let w = world(notes(), write_the_note());
    w.agent(true).await;
    let o = w.o.clone();
    let act: Act = Box::new(move || {
        let spec = o.agent("alfred").unwrap().spec.allow_mutate(false);
        tokio::spawn(async move { drop(o.spawn(spec).await.unwrap()) })
    });
    *w.script.during.lock().unwrap() = Some((3, act));
    w.scheduled_run().await;
    let asked: Vec<String> = w.asked().iter().map(|r| r.action.clone()).collect();
    assert_eq!(asked.last().map(String::as_str), Some("computer.type"));
    assert!(w.log().iter().all(|l| !l.contains("hola")), "{:?}", w.log());
}

#[tokio::test]
async fn a_scheduled_run_of_an_agent_in_ask_first_asks() {
    let w = world(notes(), write_the_note());
    w.agent(false).await;
    let run = w.scheduled_run().await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    let asked: Vec<String> = w.asked().iter().map(|r| r.action.clone()).collect();
    assert_eq!(
        asked,
        ["computer.look", "computer.type"],
        "a no is never remembered"
    );
    assert!(w.log().is_empty(), "{:?}", w.log());
}

#[tokio::test]
async fn a_qr_on_screen_pauses_the_run_and_says_why() {
    let screen = FakeScreen::new().app(
        "WhatsApp",
        &[
            ("static text", "Scan the QR code to link your phone"),
            ("button", "Chats"),
        ],
    );
    let plan = vec![
        calls(vec![("computer.look", json!({ "app": "WhatsApp" }))]),
        calls(vec![(
            "computer.click",
            json!({ "app": "WhatsApp", "ref": 2, "name": "Chats" }),
        )]),
        answer("stopped"),
    ];
    let w = world(screen, plan);
    w.agent(true).await;
    w.scheduled_run().await;
    let asked = w.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].action, "computer.click");
    assert_eq!(asked[0].summary, "WhatsApp is asking to scan the QR code");
    assert!(
        w.log().iter().all(|l| !l.starts_with("press")),
        "{:?}",
        w.log()
    );
}

#[tokio::test]
async fn a_quit_shortcut_is_refused_in_auto_and_never_reaches_the_screen() {
    let screen = FakeScreen::new().app("Notes", &[("button", "Save")]);
    let plan = vec![
        calls(vec![(
            "computer.keys",
            json!({ "app": "Notes", "keys": "cmd+q" }),
        )]),
        answer("done"),
    ];
    let w = world(screen, plan);
    w.agent(true).await;
    w.scheduled_run().await;
    assert!(w.asked().is_empty());
    assert!(
        w.log().iter().all(|l| !l.contains("cmd+q")),
        "{:?}",
        w.log()
    );
    let results = w.script.results.lock().unwrap().clone();
    assert!(results.iter().any(|r| r.contains("refused")), "{results:?}");
}

#[tokio::test]
async fn pictures_are_refused_when_screen_recording_is_off_and_the_rest_goes_on() {
    let screen = notes().without_screen_recording();
    let plan = vec![
        calls(vec![("computer.see", json!({ "app": "Notes" }))]),
        calls(vec![("computer.look", json!({ "app": "Notes" }))]),
        answer("done"),
    ];
    let w = world(screen, plan);
    w.agent(true).await;
    let run = w.scheduled_run().await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert!(w.asked().is_empty());
    let results = w.script.results.lock().unwrap().clone();
    assert!(
        results[0].contains("refused") && results[0].contains("pictures"),
        "{results:?}"
    );
    assert!(!results[1].contains("refused"), "{results:?}");
}

#[tokio::test]
async fn a_menu_item_that_deletes_is_refused_in_auto_however_its_path_is_written() {
    for path in ["Edit > Delete", "Edit›Delete", "Edit > Delete >"] {
        let plan = vec![
            calls(vec![(
                "computer.menu",
                json!({ "app": "Notes", "path": path }),
            )]),
            answer("done"),
        ];
        let w = world(notes(), plan);
        w.agent(true).await;
        w.scheduled_run().await;
        assert!(w.asked().is_empty(), "{path}: {:?}", w.asked());
        let results = w.script.results.lock().unwrap().clone();
        assert!(
            results.iter().any(|r| r.contains("refused")),
            "{path}: {results:?}"
        );
    }
}

#[tokio::test]
async fn a_click_on_a_place_with_no_name_asks_in_auto() {
    let plan = vec![
        calls(vec![("computer.see", json!({ "app": "Notes" }))]),
        calls(vec![(
            "computer.point",
            json!({ "app": "Notes", "x": 10, "y": 10 }),
        )]),
        answer("done"),
    ];
    let w = world(notes(), plan);
    w.agent(true).await;
    w.scheduled_run().await;
    let asked: Vec<String> = w.asked().iter().map(|r| r.action.clone()).collect();
    assert_eq!(asked, ["computer.point"]);
}

#[tokio::test]
async fn work_from_an_auto_chat_asks_once_the_agent_doing_it_is_set_to_ask_first() {
    let mut plan = vec![calls(vec![(
        "agents.delegate",
        json!({ "to": "alfred", "objective": "write the note" }),
    )])];
    plan.extend(write_the_note());
    plan.push(answer("done"));
    let w = world(notes(), plan);
    w.agent(true).await;
    w.o.spawn(
        AgentSpec::new("lead")
            .model("m")
            .allow_mutate(true)
            .delegates_to(["alfred"]),
    )
    .await
    .unwrap();
    let o = w.o.clone();
    let act: Act = Box::new(move || {
        let spec = o.agent("alfred").unwrap().spec.allow_mutate(false);
        tokio::spawn(async move { drop(o.spawn(spec).await.unwrap()) })
    });
    *w.script.during.lock().unwrap() = Some((4, act));
    let chat = w.o.start_thread("lead").unwrap();
    let mut said = TaskSpec::new("have the note written").thread(&chat);
    said.person = true;
    w.o.run("lead", said).await.unwrap();
    let asked: Vec<String> = w.asked().iter().map(|r| r.action.clone()).collect();
    assert_eq!(asked.last().map(String::as_str), Some("computer.type"));
    assert!(w.log().iter().all(|l| !l.contains("hola")), "{:?}", w.log());
}
