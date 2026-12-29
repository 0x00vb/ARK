//! A sign-in with a kept login through agents (ADR 0179): who is asked, what a yes covers,
//! and who is lent nothing. Skipped when no Chromium-family browser is installed.

#[path = "../../ark-browser/tests/support/site.rs"]
#[allow(dead_code)]
mod site;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_connect::vault::{Fields, Kind, SecretValue, Vault};
use ark_connect::MemorySecrets;
use ark_model::{Completion, MockProvider, Provider, ToolCall, Usage};
use ark_orchestrate::{AgentSpec, Orchestrator, TaskSpec, TaskState, When};
use ark_sdk::prelude::ark_browser::BrowserService;
use ark_sdk::prelude::ark_runtime::{ApprovalDecision, ApprovalGate, ApprovalRequest, Approver};
use ark_sdk::Ark;
use serde_json::json;
use site::{Site, HOST, PASSWORD, USER};

/// The person: what they were asked, and their answer. No answer: nobody is there.
struct Person {
    asked: Mutex<Vec<ApprovalRequest>>,
    answer: Option<ApprovalDecision>,
}

#[async_trait::async_trait]
impl Approver for Person {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        self.asked.lock().unwrap().push(request.clone());
        match self.answer {
            Some(answer) => answer,
            None => std::future::pending().await,
        }
    }
}

/// Opens the login page, signs in, and answers with what it was told.
fn model() -> Arc<MockProvider> {
    Arc::new(MockProvider::new("m", vec![]).with_fallback(|req| {
        let results: Vec<&str> = req
            .messages
            .iter()
            .filter(|m| m.tool_call_id.is_some())
            .map(|m| m.content.as_str())
            .collect();
        let call = |name: &str, arguments| {
            vec![ToolCall {
                id: format!("c{}", results.len()),
                name: name.into(),
                arguments,
            }]
        };
        let (content, tool_calls) = match results.len() {
            0 => (
                String::new(),
                call(
                    "browser.open",
                    json!({ "url": format!("https://{HOST}/login") }),
                ),
            ),
            1 => (String::new(), call("browser.sign_in", json!({}))),
            _ => (results[1].to_string(), vec![]),
        };
        Completion {
            content,
            tool_calls,
            usage: Usage::default(),
        }
    }))
}

struct World {
    _dir: tempfile::TempDir,
    site: Site,
    orch: Orchestrator,
    person: Arc<Person>,
    vault: Vault,
    item: String,
}

async fn world(answer: Option<ApprovalDecision>) -> Option<World> {
    if ark_sdk::prelude::ark_browser::cdp::find_browser().is_none() {
        eprintln!("skipped: no Chromium-family browser here");
        return None;
    }
    let site = site::site().await;
    let dir = tempfile::tempdir().unwrap();
    let browser = BrowserService::new(dir.path().join("browser"))
        .allow_private(true)
        .chrome_args(site.chrome_args());
    let secrets = Arc::new(MemorySecrets::default());
    let model = model();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(model.clone() as Arc<dyn Provider>)
        .connections(true)
        .secrets(secrets.clone())
        .browser_with(browser)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let vault = Vault::new(ark.engine().store.clone(), secrets);
    let fields = Fields {
        kind: Kind::Login,
        site: HOST.into(),
        name: "Shop".into(),
        user: USER.into(),
        note: String::new(),
    };
    let value = SecretValue::new(PASSWORD.into()).unwrap();
    let item = vault.save(fields, value, false).unwrap().id;
    let project = ark.create_project("p", "").unwrap();
    let person = Arc::new(Person {
        asked: Mutex::default(),
        answer,
    });
    let gate = Arc::new(ApprovalGate::new(person.clone()));
    gate.keep_in(ark.engine().store.clone(), project.id.as_str());
    let orch = Orchestrator::builder(&ark, &project)
        .configure_models(move |m| m.provider("m", model as Arc<dyn Provider>))
        .approvals(gate)
        .build()
        .unwrap();
    for name in ["a", "helper"] {
        orch.spawn(AgentSpec::new(name).model("m").tools(["browser.*"]))
            .await
            .unwrap();
    }
    Some(World {
        _dir: dir,
        site,
        orch,
        person,
        vault,
        item,
    })
}

async fn run(w: &World, agent: &str, spec: TaskSpec) -> String {
    let done = w.orch.run(agent, spec).await.unwrap();
    done.result.unwrap_or_else(|| panic!("{:?}", done.error))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_is_for_one_agent_one_login_until_it_is_taken_back() {
    let Some(w) = world(Some(ApprovalDecision::AllowAlways)).await else {
        return;
    };
    let asked = || w.person.asked.lock().unwrap().len();
    let out = run(&w, "a", TaskSpec::new("sign in")).await;
    assert!(out.contains("signed in"), "{out}");
    let first = w.person.asked.lock().unwrap()[0].clone();
    assert_eq!(first.agent.as_deref(), Some("a"));
    assert_eq!(first.class, format!("vault-sign-in:{}@agent:a", w.item));
    assert_eq!(
        (&first.input["site"], &first.input["name"]),
        (&json!(HOST), &json!("Shop"))
    );
    run(&w, "a", TaskSpec::new("again")).await;
    assert_eq!(asked(), 1, "the lasting yes covers it");
    // Another agent, as a helper is, asks for itself.
    run(&w, "helper", TaskSpec::new("sign in")).await;
    assert_eq!(asked(), 2);
    let allowed = w.vault.allowed(&w.item).unwrap();
    let mut who: Vec<&str> = allowed.iter().map(|a| a.who.as_str()).collect();
    who.sort();
    assert_eq!(who, ["agent:a", "agent:helper"]);
    w.vault.revoke(&w.item, &allowed[0].project, "agent:a");
    run(&w, "a", TaskSpec::new("after")).await;
    assert_eq!(asked(), 3);
    assert_eq!(w.site.given_to(HOST), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_run_with_nobody_there_waits_as_needs_you() {
    let Some(w) = world(None).await else { return };
    let schedule = w
        .orch
        .schedule("a", TaskSpec::new("sign in"), When::every_minutes(10))
        .unwrap();
    let started = w.orch.tick_schedules(schedule.next_ms().unwrap()).await;
    for _ in 0..600 {
        if !w.orch.questions().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let waiting = w.orch.questions();
    assert_eq!(waiting.len(), 1);
    assert_eq!(
        (&waiting[0].id, waiting[0].state),
        (&started[0], TaskState::Waiting)
    );
    assert_eq!(w.site.given_to(HOST), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn work_from_another_computer_is_neither_asked_about_nor_signed_in() {
    let Some(w) = world(Some(ApprovalDecision::AllowAlways)).await else {
        return;
    };
    let mut spec = TaskSpec::new("sign in");
    spec.from_computer = true;
    let out = run(&w, "a", spec).await;
    assert!(out.contains("another computer"), "{out}");
    assert!(w.person.asked.lock().unwrap().is_empty());
    assert_eq!(w.site.given_to(HOST), 0);
}
