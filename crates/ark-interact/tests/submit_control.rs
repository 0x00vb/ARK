//! A task submitted through `control` is the person's own turn, whatever its spec says about
//! work handed on from another computer (ADR 0140): only the host marks that.

use ark_interact::orchestration::{control, Control, ControlOutcome};
use ark_orchestrate::*;
use ark_sdk::prelude::ark_core::ExecutionMode;
use ark_sdk::Ark;

#[tokio::test]
async fn a_submitted_task_cannot_keep_the_hand_on_mark() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Board", "test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    o.spawn(AgentSpec::new("writer")).await.unwrap();
    let mut task = TaskSpec::new("write it");
    task.handed = Some(ExecutionMode::Auto);
    let ControlOutcome::Submitted { task: id } = control(
        &o,
        Control::Submit {
            agent: "writer".into(),
            task: Box::new(task),
        },
    )
    .await
    .unwrap() else {
        panic!("not submitted")
    };
    let t = o.task(&id).unwrap();
    assert!(t.person, "{t:?}");
    assert_eq!(t.handed, None);
}

/// Moving a timed item keeps what it waits for.
#[tokio::test]
async fn a_moved_start_still_waits_for_the_work_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Board", "test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    o.spawn(AgentSpec::new("writer")).await.unwrap();
    let first = o.submit("writer", TaskSpec::new("research")).unwrap();
    let due = |day: &str| WorkChange {
        due: Some(format!("{day}T09:00[UTC]")),
        ..Default::default()
    };
    let item = o
        .add_work(
            "codex",
            "write",
            WorkChange {
                owner: Some("writer".into()),
                ..due("2030-01-02")
            },
        )
        .unwrap();
    let when = When {
        at: Some("09:00".into()),
        date: Some("2030-01-02".into()),
        tz: Some("UTC".into()),
        once: true,
        ..Default::default()
    };
    let task = TaskSpec::new("write")
        .item(&item.id)
        .after(vec![first.clone()]);
    o.schedule("writer", task, when).unwrap();
    control(
        &o,
        Control::ChangeWork {
            item: item.id,
            change: due("2030-01-03"),
        },
    )
    .await
    .unwrap();
    let starts = o.schedules();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].when.date.as_deref(), Some("2030-01-03"));
    assert_eq!(starts[0].task.after, [first]);
}
