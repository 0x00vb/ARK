//! Install and Connect are steps this computer takes on a yes. A yes from elsewhere takes no
//! step, so it must not let the call go on, also after a restart.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ark_interact::capabilities::Connector;
use ark_interact::installs::Installer;
use ark_interact::{ChannelApprover, PendingApproval};
use ark_orchestrate::{AgentSpec, Orchestrator, TaskSpec};
use ark_sdk::prelude::ark_connect::{Catalog, Connections, MemorySecrets};
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Provider, ToolCall, Usage};
use ark_sdk::prelude::ark_proc::{Installs, Processes, Shell};
use ark_sdk::prelude::ark_runtime::ApprovalGate;
use ark_sdk::prelude::*;
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

#[tokio::test]
async fn a_yes_from_elsewhere_does_not_run_a_start_without_its_install() {
    // A computer with `brew` and no `bun`.
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let brew = bin.join("brew");
    std::fs::write(&brew, "#!/bin/sh\n").unwrap();
    let run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&brew, run).unwrap();
    let shell = Shell::fixed("/bin/sh", vec![("PATH".into(), bin.into())]);
    let procs = Processes::with_shell(dir.path().join("processes"), shell).unwrap();
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(|req| {
        let ran = req.messages.iter().any(|m| m.tool_call_id.is_some());
        let call = ToolCall {
            id: "c0".into(),
            name: "process.start".into(),
            arguments: json!({ "command": "bun run dev" }),
        };
        Completion {
            content: if ran { "done".into() } else { String::new() },
            tool_calls: if ran { vec![] } else { vec![call] },
            usage: Usage::measured(10, 1),
        }
    }));
    let ark = Ark::builder()
        .store_root(dir.path())
        .processes_with(procs.clone())
        .build()
        .unwrap();
    let project = ark.find_or_create_project("team", "a test").unwrap();
    let (window, mut cards) = ChannelApprover::channel();
    let installs = Installs::new(procs);
    let gate = ApprovalGate::new(Arc::new(Installer::new(Arc::new(window), installs)));
    let orch = Orchestrator::builder(&ark, &project)
        .configure_models(move |m| m.provider("m", model as Arc<dyn Provider>))
        .approvals(Arc::new(gate))
        .build()
        .unwrap();
    let agent = AgentSpec::new("w").model("m").tools(["process.*"]);
    orch.spawn(agent).await.unwrap();
    let id = orch.submit("w", TaskSpec::new("run it")).unwrap();
    let install = cards.recv().await.unwrap();
    assert_eq!(install.request.action, "acquire_capability");

    let said = orch.answer(&id, ApprovalDecision::AllowOnce);
    assert!(said.is_err(), "a yes that installs nothing was taken");
    orch.answer(&id, ApprovalDecision::Deny).unwrap();
    orch.wait(&id).await.unwrap();
}

/// An app on `dir` whose agent asks to connect Mail, and the window its cards reach. The
/// sign-in page is never opened, so a sign-in stays under way.
fn mail_app(dir: &Path) -> (Orchestrator, UnboundedReceiver<PendingApproval>) {
    let mut catalog = Catalog::builtin();
    for p in &mut catalog.providers {
        p.oauth.client_id = "test".into();
        p.oauth.client_id_env = None;
    }
    let conns = Connections::open(dir, catalog, Arc::new(MemorySecrets::default()));
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(|req| {
        let ran = req.messages.iter().any(|m| m.tool_call_id.is_some());
        let call = ToolCall {
            id: "c0".into(),
            name: "acquire_capability".into(),
            arguments: json!({ "need": "mail" }),
        };
        Completion {
            content: if ran { "done".into() } else { String::new() },
            tool_calls: if ran { vec![] } else { vec![call] },
            usage: Usage::measured(10, 1),
        }
    }));
    let ark = Ark::builder()
        .store_root(dir)
        .provider(model.clone())
        .connections_with(conns.clone())
        .build()
        .unwrap();
    let project = ark.find_or_create_project("team", "a test").unwrap();
    let (window, cards) = ChannelApprover::channel();
    let connector = Connector::new(Arc::new(window), conns).opener(Arc::new(|_| true));
    let orch = Orchestrator::builder(&ark, &project)
        .configure_models(move |m| m.provider("m", model as Arc<dyn Provider>))
        .approvals(Arc::new(ApprovalGate::new(Arc::new(connector))))
        .build()
        .unwrap();
    (orch, cards)
}

async fn submit(orch: &Orchestrator) -> String {
    let agent = AgentSpec::new("w").model("m").tools(["acquire_capability"]);
    orch.spawn(agent).await.unwrap();
    orch.submit("w", TaskSpec::new("mail it")).unwrap()
}

async fn card(cards: &mut UnboundedReceiver<PendingApproval>) -> PendingApproval {
    let next = tokio::time::timeout(Duration::from_secs(20), cards.recv()).await;
    next.expect("no card was shown").unwrap()
}

/// A phone and another computer answer a question by its id.
#[tokio::test]
async fn a_phone_cannot_say_yes_to_a_sign_in_and_is_told_where_to() {
    let dir = tempfile::tempdir().unwrap();
    let (orch, mut cards) = mail_app(dir.path());
    let id = submit(&orch).await;
    let _card = card(&mut cards).await;
    let question = orch.questions()[0].question.clone().unwrap().id;

    let said = orch.answer_question(&id, &question, ApprovalDecision::AllowOnce);
    let line = said
        .expect_err("a yes with no sign-in was taken")
        .to_string();
    assert!(line.contains("press Connect in ARK on "), "{line}");
    orch.answer_question(&id, &question, ApprovalDecision::Deny)
        .unwrap();
    orch.wait(&id).await.unwrap();
}

#[test]
fn a_restart_during_a_sign_in_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    // Each runtime is one run of the app: dropping it stops everything it was doing.
    let app = || tokio::runtime::Runtime::new().unwrap();

    let first = app();
    let id = first.block_on(async {
        let (orch, mut cards) = mail_app(dir.path());
        let id = submit(&orch).await;
        let asked = card(&mut cards).await;
        let shown = serde_json::to_value(&asked.request).unwrap();
        assert!(orch.answer_card(&id, &shown, ApprovalDecision::AllowOnce));
        asked.answer(ApprovalDecision::AllowOnce);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!orch.task(&id).unwrap().state.is_final());
        id
    });
    drop(first);

    app().block_on(async {
        let (orch, mut cards) = mail_app(dir.path());
        let again = card(&mut cards).await;
        assert_eq!(again.request.preview, "Connect Mail");
        again.answer(ApprovalDecision::Deny);
        orch.wait(&id).await.unwrap();
    });
}

#[test]
fn a_restart_during_an_install_asks_again() {
    // A computer whose `brew` never gets to put a `bun` there.
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let brew = bin.join("brew");
    std::fs::write(&brew, "#!/bin/sh\n/bin/sleep 3\n").unwrap();
    let run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&brew, run).unwrap();
    // Each runtime is one run of the app: dropping it stops everything it was doing.
    let app = || tokio::runtime::Runtime::new().unwrap();
    let open = || {
        let shell = Shell::fixed("/bin/sh", vec![("PATH".into(), bin.clone().into())]);
        let procs = Processes::with_shell(dir.path().join("processes"), shell).unwrap();
        let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(|req| {
            let ran = req.messages.iter().any(|m| m.tool_call_id.is_some());
            let call = ToolCall {
                id: "c0".into(),
                name: "process.start".into(),
                arguments: json!({ "command": "bun run dev" }),
            };
            Completion {
                content: if ran { "done".into() } else { String::new() },
                tool_calls: if ran { vec![] } else { vec![call] },
                usage: Usage::measured(10, 1),
            }
        }));
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(model.clone())
            .processes_with(procs.clone())
            .build()
            .unwrap();
        let project = ark.find_or_create_project("team", "a test").unwrap();
        let (window, cards) = ChannelApprover::channel();
        let gate = Installer::new(Arc::new(window), Installs::new(procs));
        let orch = Orchestrator::builder(&ark, &project)
            .configure_models(move |m| m.provider("m", model as Arc<dyn Provider>))
            .approvals(Arc::new(ApprovalGate::new(Arc::new(gate))))
            .build()
            .unwrap();
        (orch, cards)
    };

    let first = app();
    let id = first.block_on(async {
        let (orch, mut cards) = open();
        let agent = AgentSpec::new("w").model("m").tools(["process.*"]);
        orch.spawn(agent).await.unwrap();
        let id = orch.submit("w", TaskSpec::new("run it")).unwrap();
        let asked = card(&mut cards).await;
        let shown = serde_json::to_value(&asked.request).unwrap();
        assert!(orch.answer_card(&id, &shown, ApprovalDecision::AllowOnce));
        asked.answer(ApprovalDecision::AllowOnce);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!orch.task(&id).unwrap().state.is_final());
        id
    });
    drop(first);

    app().block_on(async {
        let (orch, mut cards) = open();
        let again = card(&mut cards).await;
        assert_eq!(again.request.preview, "Install Bun");
        again.answer(ApprovalDecision::Deny);
        orch.wait(&id).await.unwrap();
    });
}
