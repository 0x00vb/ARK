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
