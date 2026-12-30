//! A start that needs an install shows two cards on one call (ADR 0041). Only the start's card
//! answers the start's question.
#![cfg(unix)]

use std::sync::Arc;

use ark_interact::installs::Installer;
use ark_interact::{ChannelApprover, PendingApproval};
use ark_orchestrate::{AgentSpec, Orchestrator, TaskSpec};
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Provider, ToolCall, Usage};
use ark_sdk::prelude::ark_proc::{Installs, Processes, Shell};
use ark_sdk::prelude::ark_runtime::ApprovalGate;
use ark_sdk::prelude::*;
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    project: Project,
    procs: Processes,
    model: Arc<MockProvider>,
}

/// A computer with `brew` and no `bun`; `brew install` puts a `bun` beside it.
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let brew = bin.join("brew");
    let script = format!(
        "#!/bin/sh\nprintf '#!/bin/sh\\n' > '{0}/bun'\n/bin/chmod +x '{0}/bun'\n",
        bin.display()
    );
    std::fs::write(&brew, script).unwrap();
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
    World {
        _dir: dir,
        ark,
        project,
        procs,
        model,
    }
}

fn open(w: &World) -> (Orchestrator, UnboundedReceiver<PendingApproval>) {
    let (window, cards) = ChannelApprover::channel();
    let installs = Installs::new(w.procs.clone());
    let gate = ApprovalGate::new(Arc::new(Installer::new(Arc::new(window), installs)));
    let model = w.model.clone() as Arc<dyn Provider>;
    let orch = Orchestrator::builder(&w.ark, &w.project)
        .configure_models(move |m| m.provider("m", model))
        .approvals(Arc::new(gate))
        .build()
        .unwrap();
    (orch, cards)
}

fn agent() -> AgentSpec {
    AgentSpec::new("w").model("m").tools(["process.*"])
}

/// How many times the start ran; the install is a process too.
fn starts(w: &World) -> usize {
    let all = w.procs.list();
    all.iter().filter(|p| p.command == "bun run dev").count()
}

/// The window's Install, as the host does it; then the start's card, still unanswered.
async fn installed(
    orch: &Orchestrator,
    cards: &mut UnboundedReceiver<PendingApproval>,
) -> (String, PendingApproval) {
    orch.spawn(agent()).await.unwrap();
    let id = orch.submit("w", TaskSpec::new("run it")).unwrap();
    let install = cards.recv().await.unwrap();
    assert_eq!(install.request.action, "acquire_capability");
    let card = serde_json::to_value(&install.request).unwrap();
    assert!(orch.answer_card(&id, &card, ApprovalDecision::AllowOnce));
    install.answer(ApprovalDecision::AllowOnce);
    let start = cards.recv().await.unwrap();
    assert_eq!(start.request.action, "process.start");
    let waiting = orch.questions();
    assert_eq!(waiting.len(), 1, "Install is not the answer to the start");
    assert_eq!(waiting[0].id, id);
    (id, start)
}

#[tokio::test]
async fn after_install_a_phone_can_still_refuse_the_start() {
    let w = world();
    let (orch, mut cards) = open(&w);
    let (id, _start) = installed(&orch, &mut cards).await;
    orch.answer(&id, ApprovalDecision::Deny).unwrap();
    orch.wait(&id).await.unwrap();
    assert_eq!(starts(&w), 0);
}

#[tokio::test]
async fn after_install_auto_still_releases_the_start() {
    let w = world();
    let (orch, mut cards) = open(&w);
    let (id, _start) = installed(&orch, &mut cards).await;
    orch.spawn(agent().allow_mutate(true)).await.unwrap();
    orch.wait(&id).await.unwrap();
    assert_eq!(starts(&w), 1);
}

#[tokio::test]
async fn after_install_a_restart_asks_the_start_again() {
    let w = world();
    let (orch, mut cards) = open(&w);
    let (id, _start) = installed(&orch, &mut cards).await;
    let (again, _cards) = open(&w);
    let waiting = again.questions();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, id);
    assert_eq!(starts(&w), 0);
}
