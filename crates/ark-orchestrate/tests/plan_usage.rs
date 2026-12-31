//! The plan usage report, over events and traces shaped as ARK stores them.

use ark_core::Project;
use ark_model::{SubscriptionUsage, UsageWindow};
use ark_orchestrate::plan_usage::{plan_usage, PlanUsage};
use ark_orchestrate::AgentSpec;
use ark_store::Store;
use serde_json::{json, Value};

/// 2026-12-31T12:00:00Z.
const NOW: u64 = 1_798_718_400_000;
const HOUR: u64 = 3_600_000;

fn agent(store: &Store, project: &str, name: &str) -> String {
    let found = Project::new(project, "");
    store.put_project(&found).unwrap();
    let id = found.id.as_str().to_string();
    let record = json!({
        "name": name, "project": id, "scope": id, "state": "idle",
        "spec": AgentSpec::new(name), "created_ms": NOW,
    });
    store
        .put_record("orch_agent", &format!("{id}:{name}"), &id, &record)
        .unwrap();
    id
}

/// A task agent's call, with the usage as an old record has it: no `cache_write_tokens`.
fn task_call(store: &Store, project: &str, agent: &str, at_ms: u64, model: &str, tokens: [u32; 3]) {
    let [prompt, cached, completion] = tokens;
    let event = json!({
        "seq": 0, "at_ms": at_ms, "project": project, "type": "agent",
        "task": "t-1", "agent": agent,
        "event": call(model, prompt, cached, completion),
    });
    store
        .append_event(&format!("orch:{project}"), &event)
        .unwrap();
}

fn call(model: &str, prompt: u32, cached: u32, completion: u32) -> Value {
    json!({
        "type": "model_call", "role": "reason", "model": model, "elapsed_ms": 5,
        "usage": {
            "prompt_tokens": prompt, "cached_tokens": cached,
            "completion_tokens": completion, "measured": true,
        },
    })
}

fn chat_turn(store: &Store, at: &str, event: Value) {
    store
        .put_session_turn(
            "chat",
            0,
            &json!({"input": "go", "answer": "done", "at": at}),
        )
        .unwrap();
    let trace = json!({"input": "go", "elapsed_ms": 9, "events": [{"at_ms": 3, "event": event}]});
    store.put_turn_trace("chat", 0, &trace).unwrap();
}

fn claude_week() -> SubscriptionUsage {
    SubscriptionUsage {
        account: "claude".into(),
        plan: None,
        windows: vec![UsageWindow {
            bucket: None,
            minutes: Some(10080),
            used_percent: 84,
            resets_at: Some(NOW / 1000 + 4 * 86_400),
        }],
        limited: false,
        reported_ms: NOW - 1000,
    }
}

fn shares(report: &PlanUsage, account: &str) -> Vec<(Option<String>, String, f64)> {
    let plan = report.plans.iter().find(|p| p.account == account).unwrap();
    plan.uses
        .iter()
        .map(|u| (u.agent.clone(), u.model.clone(), u.share.round()))
        .collect()
}

#[test]
fn each_plan_shows_its_windows_and_who_in_ark_used_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let alpha = agent(&store, "Alpha", "eng");
    let beta = agent(&store, "Beta", "eng");
    let now = NOW - HOUR;
    task_call(
        &store,
        &alpha,
        "eng",
        now,
        "claude:sonnet@high",
        [600, 0, 200],
    );
    task_call(&store, &beta, "eng", now, "claude:sonnet", [100, 0, 0]);
    task_call(&store, &alpha, "eng", now, "codex:gpt", [50, 0, 0]);
    task_call(&store, &alpha, "eng", now, "anthropic:opus", [9_000, 0, 0]);
    task_call(
        &store,
        &alpha,
        "eng",
        NOW - 720 * HOUR,
        "claude:opus",
        [9_000, 0, 0],
    );
    // A chat that ran no task, its prompt served from the cache.
    chat_turn(
        &store,
        "2026-12-31T10:00:00.5Z",
        call("claude:sonnet", 1000, 1000, 0),
    );

    let report = plan_usage(&store, &[claude_week()], &[], NOW).unwrap();

    let accounts: Vec<_> = report
        .plans
        .iter()
        .map(|p| (&*p.account, &*p.name))
        .collect();
    assert_eq!(accounts, [("claude", "Claude"), ("codex", "Codex")]);
    let claude = &report.plans[0];
    assert_eq!(claude.reported_ms, Some(NOW - 1000));
    assert!(claude.windows[0].runs_out.is_some());
    let sonnet = |agent: Option<&str>, share| (agent.map(String::from), "sonnet".into(), share);
    assert_eq!(
        shares(&report, "claude"),
        [
            sonnet(None, 10.0),
            sonnet(Some("eng (Alpha)"), 80.0),
            sonnet(Some("eng (Beta)"), 10.0),
        ]
    );
    assert_eq!(claude.uses[0].day, report.today);
    // No report yet: the split still shows.
    assert_eq!(report.plans[1].windows, []);
    assert_eq!(report.plans[1].reported_ms, None);
    assert_eq!(
        shares(&report, "codex"),
        [(Some("eng (Alpha)".into()), "gpt".into(), 100.0)]
    );
}

/// The chat's trace keeps its own calls, the task's events keep the task's: neither twice.
#[test]
fn a_chat_turn_that_starts_a_task_is_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let project = agent(&store, "Alpha", "eng");
    chat_turn(
        &store,
        "2026-12-31T10:00:00Z",
        call("claude:sonnet", 100, 0, 0),
    );
    task_call(
        &store,
        &project,
        "eng",
        NOW - HOUR,
        "claude:sonnet",
        [300, 0, 0],
    );

    let report = plan_usage(&store, &[claude_week()], &[], NOW).unwrap();

    assert_eq!(
        shares(&report, "claude"),
        [
            (None, "sonnet".into(), 25.0),
            (Some("eng".into()), "sonnet".into(), 75.0),
        ]
    );
}

/// The bound of the plan: a report on 120,000 events. Run with `--ignored --nocapture`.
#[test]
#[ignore = "a timing, run by hand"]
fn time_on_120_000_events() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let project = agent(&store, "Alpha", "eng");
    for i in 0..120_000u64 {
        let at = NOW - i * 5_000;
        if i % 6 == 0 {
            task_call(
                &store,
                &project,
                "eng",
                at,
                "claude:sonnet",
                [1000, 900, 50],
            );
        } else {
            let other = json!({
                "seq": 0, "at_ms": at, "project": project, "type": "agent", "task": "t-1",
                "agent": "eng",
                "event": {"type": "tool_result", "output": "x".repeat(600)},
            });
            store
                .append_event(&format!("orch:{project}"), &other)
                .unwrap();
        }
    }
    let started = std::time::Instant::now();
    let report = plan_usage(&store, &[claude_week()], &[], NOW).unwrap();
    println!("report: {} ms", started.elapsed().as_millis());
    assert_eq!(report.plans.len(), 1);
}
