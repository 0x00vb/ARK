//! The lines cut from a finished command's result can be read with the read the result itself
//! suggests (`get_evidence`), while the command is kept. Driven by the mock provider.

#![cfg(unix)]

use std::sync::Arc;

use ark_model::{Completion, MockProvider, Provider, Role, ToolCall, Usage};
use ark_proc::{ProcessTool, Processes, Shell};
use ark_runtime::{
    AgentProfile, ApprovalDecision, ApprovalGate, ApprovalRequest, Approver, Engine, Harness,
    ModelRouter,
};
use ark_tools::{Adapter, Registry};
use serde_json::json;

struct Yes;

#[async_trait::async_trait]
impl Approver for Yes {
    async fn decide(&self, _r: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::AllowOnce
    }
}

fn call(name: &str, arguments: serde_json::Value) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: name.into(),
            name: name.into(),
            arguments,
        }],
        usage: Usage::measured(100, 5),
    }
}

#[tokio::test]
async fn the_cut_lines_of_a_finished_command_are_read_with_get_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let shell = Shell::fixed("/bin/sh", std::env::vars_os().collect());
    let processes = Processes::with_shell(dir.path().join("processes"), shell).unwrap();
    let tool = Arc::new(ProcessTool(processes));
    let registry = Registry::new().with(tool.clone());
    let engine = Engine::open_with(dir.path(), registry).unwrap();
    let project = engine.create_project("t", "").unwrap().id;

    // The command, then what its result suggests for the first line it left out.
    let model = Arc::new(
        MockProvider::new(
            "m",
            vec![call("process.start", json!({ "command": "seq 1 3000" }))],
        )
        .with_fallback(|r| {
            let last = r
                .messages
                .iter()
                .rev()
                .find(|m| m.role == Role::Tool)
                .unwrap();
            let cut = last.content.starts_with("[inv:");
            let Some((_, cut)) = last.content.split_once("not shown (lines ").filter(|_| cut)
            else {
                return Completion {
                    content: "done".into(),
                    tool_calls: vec![],
                    usage: Usage::measured(100, 5),
                };
            };
            let first: usize = cut.split(' ').next().unwrap().parse().unwrap();
            let inv = last.content.split_once("[inv:").unwrap().1;
            let inv = inv.split(']').next().unwrap();
            call(
                "get_evidence",
                json!({ "invocation": inv, "path": "output", "offset": first - 1, "limit": 3 }),
            )
        }),
    );
    let provider: Arc<dyn Provider> = model.clone();
    let mut profile = AgentProfile::builder()
        .core_actions(["process.start"])
        .build();
    profile.distillers.push(ark_proc::distill());
    Harness::new(ModelRouter::single(provider))
        .planner(false)
        .critic(false)
        .approvals(Some(Arc::new(ApprovalGate::new(Arc::new(Yes)))))
        .ask(&engine, &profile, &project, "count", |_| {})
        .await
        .unwrap();

    let calls = model.calls.lock().unwrap();
    let results: Vec<&str> = calls
        .last()
        .unwrap()
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(|m| m.content.as_str())
        .collect();
    let [started, read] = results[..] else {
        panic!("expected the command and the read: {results:?}");
    };
    let cut = started.split_once("not shown (lines ").unwrap().1;
    let first: usize = cut.split(' ').next().unwrap().parse().unwrap();
    // `seq` prints its own line numbers.
    let read: Vec<&str> = read.lines().skip(1).collect();
    let asked: Vec<String> = (first..first + 3)
        .map(|n| format!("[{}] {n}", n - 1))
        .collect();
    assert_eq!(read, asked);

    // A command that is no longer kept (here: another runtime's records) says so where it was cut.
    let stored =
        json!({ "id": "p1", "pid": 0, "output": "1\n[2 lines not shown (lines 2 to 3)]\n4\n" });
    let gone = tool.whole_output("process.start", &stored).unwrap();
    assert_eq!(
        gone["output"],
        "1\n[2 lines not shown (lines 2 to 3); no longer kept: run the command again so that it prints only them]\n4\n"
    );
}
