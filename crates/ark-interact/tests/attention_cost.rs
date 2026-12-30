//! The waiting list reads only what waits and the last 7 days, on made-up stores. The cost as
//! history grows: `cargo test --release -p ark-interact --test attention_cost -- --ignored
//! --nocapture`.

use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ark_interact::{attention, Labels};
use ark_sdk::prelude::ark_model::MockProvider;
use ark_sdk::Ark;
use serde_json::{json, Value};

#[test]
fn old_history_changes_nothing_in_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("unused", vec![])))
        .build()
        .unwrap();
    let team = ark.create_project("team", "").unwrap().id.0;
    let other = ark.create_project("other", "").unwrap().id.0;
    let engine = ark.engine();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let ago = |hours: u64| now - hours * 3_600_000;
    let put = |id: &str, project: &str, state: &str, finished: Option<u64>, extra: Value| {
        let mut task = json!({
            "id": id, "project": project, "owner": "lead", "objective": id,
            "origin": { "by": "external" }, "state": state, "created_ms": ago(900),
        });
        if let Some(at) = finished {
            task["finished_ms"] = json!(at);
        }
        for (key, value) in extra.as_object().unwrap() {
            task[key] = value.clone();
        }
        engine
            .store
            .put_records(&[("orch_task", id, project, &task)])
            .unwrap();
    };
    let none = || json!({});
    let run = || json!({ "schedule": "daily" });
    put("failed", &team, "failed", Some(ago(1)), none());
    put("failed-old", &team, "failed", Some(ago(720)), none());
    put("cleared", &team, "failed", Some(ago(2)), none());
    put("done", &team, "done", Some(ago(3)), none());
    put("done-old", &team, "done", Some(ago(721)), none());
    put("queued", &team, "queued", None, none());
    put("run-old", &team, "failed", Some(ago(722)), run());
    put("run-earlier", &team, "failed", Some(ago(48)), run());
    put("run-latest", &team, "done", Some(ago(24)), run());
    put("elsewhere", &other, "failed", Some(ago(4)), none());
    let request = json!({
        "action": "files.write", "summary": "Write a file", "risk": "mutate",
        "input": {}, "class": "files.write", "preview": "files.write",
    });
    let question = json!({ "id": "q1", "request": request, "asked_ms": ago(800) });
    put(
        "asked",
        &team,
        "waiting",
        None,
        json!({ "question": question }),
    );

    let listed = |items: Vec<attention::Item>| -> Vec<String> {
        items.into_iter().filter_map(|i| i.task).collect()
    };
    let labels = Labels::default();
    let items = attention::try_list(engine, &labels).unwrap();
    let cleared = items.iter().find(|i| i.task.as_deref() == Some("cleared"));
    attention::clear(engine, cleared.unwrap()).unwrap();

    assert_eq!(
        listed(attention::try_list(engine, &labels).unwrap()),
        ["asked", "failed", "elsewhere"]
    );
    assert_eq!(
        listed(attention::try_done(engine, &labels).unwrap()),
        ["asked", "failed", "done", "elsewhere", "run-latest"]
    );
}

#[test]
#[ignore = "a measurement, not a check"]
fn cost() {
    for old in [300usize, 3_000, 10_000] {
        let dir = tempfile::tempdir().unwrap();
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(MockProvider::new("unused", vec![])))
            .build()
            .unwrap();
        let project = ark.create_project("team", "").unwrap().id.0;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let answer = "words of an answer ".repeat(100);
        let records: Vec<(String, Value)> = (0..old + 40)
            .map(|n| {
                let age_days = if n < old { 30 } else { 1 };
                let at = now - age_days * 86_400_000 - n as u64;
                let id = format!("t-{n:06}");
                let value = json!({
                    "id": id, "project": project, "owner": "lead",
                    "objective": "a part of the plan", "origin": { "by": "external" },
                    "state": if n % 10 == 0 { "failed" } else { "done" },
                    "result": answer, "created_ms": at, "finished_ms": at,
                });
                (id, value)
            })
            .collect();
        let rows: Vec<_> = records
            .iter()
            .map(|(id, v)| ("orch_task", id.as_str(), project.as_str(), v))
            .collect();
        let engine = ark.engine();
        engine.store.put_records(&rows).unwrap();

        let median = |run: &dyn Fn() -> usize| {
            let mut times = Vec::new();
            let mut count = 0;
            for _ in 0..20 {
                let start = Instant::now();
                count = run();
                times.push(start.elapsed());
            }
            times.sort();
            (times[10], count)
        };
        let read = median(&|| engine.store.list_records("orch_task", None).unwrap().len());
        let list = median(&|| {
            attention::try_list(engine, &Labels::default())
                .unwrap()
                .len()
        });
        let done = median(&|| {
            attention::try_done(engine, &Labels::default())
                .unwrap()
                .len()
        });
        let recent = median(&|| {
            let since = now - attention::KEPT_MS;
            engine.store.tasks_open_or_since(since).unwrap().len()
        });
        println!(
            "old={old} all={}/{:?} recent={}/{:?} list={:?}/{} done={:?}/{}",
            read.1, read.0, recent.1, recent.0, list.0, list.1, done.0, done.1
        );
    }
}
