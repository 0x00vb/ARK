//! ADR 0157: an agent the person gave a bounded grant uses the Computer in a scheduled run
//! without asking, and asks as before outside it. The screen is the fake one; the model is a
//! script.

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
    /// Runs once, inside the first model call: the person acts while the run goes.
    during: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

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
        if let Some(during) = self.during.lock().unwrap().take() {
            during();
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
    async fn agent(&self) {
        self.o
            .spawn(
                AgentSpec::new("alfred")
                    .model("m")
                    .tools(["computer.*"])
                    .allow_mutate(true),
            )
            .await
            .unwrap();
    }

    fn grant(&self, apps: &[&str], change: impl FnOnce(&mut UnattendedComputerGrant)) {
        let mut grant: UnattendedComputerGrant = serde_json::from_value(json!({
            "agent": "alfred",
            "apps": apps,
            "expires_ms": now_ms() + 30 * 86_400_000u64,
        }))
        .unwrap();
        change(&mut grant);
        self.o.set_computer_unattended(grant).unwrap();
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

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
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
async fn a_scheduled_run_with_a_grant_drives_the_screen_unasked() {
    let w = world(notes(), write_the_note());
    w.agent().await;
    w.grant(&["Notes"], |_| {});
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
            .all(|g| g.as_deref().is_some_and(|g| g.starts_with("alfred@"))),
        "{by:?}"
    );
}

#[tokio::test]
async fn a_grant_given_while_the_run_goes_holds_the_same_send_cap() {
    let screen = FakeScreen::new().app("WhatsApp", &[("button", "Chats")]);
    let send = |text: &str| {
        calls(vec![(
            "computer.send",
            json!({ "app": "WhatsApp", "recipient": "Me", "text": text }),
        )])
    };
    let w = world(
        screen,
        vec![send("one"), send("two"), answer("sent one, not two")],
    );
    w.agent().await;
    let o = w.o.clone();
    *w.script.during.lock().unwrap() = Some(Box::new(move || {
        let grant: UnattendedComputerGrant = serde_json::from_value(json!({
            "agent": "alfred",
            "apps": ["WhatsApp"],
            "sends_per_run": 1,
            "expires_ms": now_ms() + 30 * 86_400_000u64,
        }))
        .unwrap();
        o.set_computer_unattended(grant).unwrap();
    }));
    let run = w.scheduled_run().await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert!(w.asked().is_empty(), "{:?}", w.asked());
    let results = w.script.results.lock().unwrap().clone();
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(!results[0].contains("refused"), "{results:?}");
    assert!(
        results
            .last()
            .is_some_and(|r| r.contains("refused") && r.contains("this run")),
        "{results:?}"
    );
}

#[tokio::test]
async fn a_scheduled_run_without_a_grant_still_asks_once() {
    let w = world(notes(), write_the_note());
    w.agent().await;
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
async fn a_grant_for_another_app_asks_as_without_one() {
    let w = world(notes(), write_the_note());
    w.agent().await;
    w.grant(&["Mail"], |_| {});
    w.scheduled_run().await;
    assert_eq!(w.asked().len(), 2);
    assert!(w.log().is_empty());
}

#[tokio::test]
async fn a_revoked_or_expired_grant_asks_again() {
    let w = world(notes(), write_the_note());
    w.agent().await;
    w.grant(&["Notes"], |_| {});
    assert!(w.o.revoke_computer_unattended("alfred").unwrap());
    assert!(!w.o.revoke_computer_unattended("alfred").unwrap());
    assert!(w.o.computer_unattended("alfred").unwrap().is_none());
    w.scheduled_run().await;
    assert_eq!(w.asked().len(), 2);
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
    w.agent().await;
    w.grant(&["WhatsApp"], |_| {});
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
async fn the_daily_send_cap_refuses_the_send_and_the_run_still_ends_done() {
    let screen = FakeScreen::new().app("WhatsApp", &[("button", "Chats")]);
    let send = |text: &str| {
        calls(vec![(
            "computer.send",
            json!({ "app": "WhatsApp", "recipient": "Me", "text": text }),
        )])
    };
    let w = world(
        screen,
        vec![send("one"), send("two"), answer("sent one, not two")],
    );
    w.agent().await;
    w.grant(&["WhatsApp"], |g| g.sends_per_day = 1);
    let run = w.scheduled_run().await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert!(w.asked().is_empty(), "{:?}", w.asked());
    let results = w.script.results.lock().unwrap().clone();
    assert!(
        results
            .last()
            .is_some_and(|r| r.contains("refused") && r.contains("today")),
        "{results:?}"
    );
}

#[tokio::test]
async fn a_quit_shortcut_is_refused_inside_the_grant_and_never_reaches_the_screen() {
    let screen = FakeScreen::new().app("Notes", &[("button", "Save")]);
    let plan = vec![
        calls(vec![(
            "computer.keys",
            json!({ "app": "Notes", "keys": "cmd+q" }),
        )]),
        answer("done"),
    ];
    let w = world(screen, plan);
    w.agent().await;
    w.grant(&["Notes"], |_| {});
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
    w.agent().await;
    w.grant(&["Notes"], |g| g.actions.push("see".into()));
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
async fn only_the_persons_methods_make_a_grant() {
    let w = world(notes(), vec![]);
    w.agent().await;
    let mut grant: UnattendedComputerGrant = serde_json::from_value(json!({
        "agent": "alfred", "apps": ["Notes"], "expires_ms": now_ms() + 100 * 86_400_000u64,
    }))
    .unwrap();
    assert!(
        w.o.set_computer_unattended(grant.clone()).is_err(),
        "more than 90 days"
    );
    grant.expires_ms = now_ms() + 7 * 86_400_000;
    grant.agent = "nobody".into();
    assert!(matches!(
        w.o.set_computer_unattended(grant),
        Err(OrchError::UnknownAgent(_))
    ));
    let offered = ark_sdk::offered_tools(w.ark.engine(), w.ark.per_agent());
    for name in offered.actions().iter().map(|d| d.name.clone()) {
        assert!(
            !name.contains("unattended") && !name.contains("grant"),
            "{name} could reach the grant"
        );
    }
}
