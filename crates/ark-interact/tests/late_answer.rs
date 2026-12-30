//! Install is a step this computer takes on a yes. A yes from elsewhere takes no step, so it
//! must not let the start go on.
#![cfg(unix)]

use std::sync::Arc;

use ark_interact::installs::Installer;
use ark_interact::ChannelApprover;
use ark_orchestrate::{AgentSpec, Orchestrator, TaskSpec};
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Provider, ToolCall, Usage};
use ark_sdk::prelude::ark_proc::{Installs, Processes, Shell};
use ark_sdk::prelude::ark_runtime::ApprovalGate;
use ark_sdk::prelude::*;
use serde_json::json;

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
