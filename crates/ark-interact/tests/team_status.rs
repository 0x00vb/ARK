//! What a program is told about its own tasks: the answer stays short however many it ever sent.

use std::sync::Arc;

use ark_interact::team;
use ark_orchestrate::{AgentSpec, Orchestrator};
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Provider, Usage};
use ark_sdk::prelude::*;
use serde_json::json;

#[tokio::test]
async fn status_lists_open_and_recent_tasks_and_an_old_one_is_still_read() {
    let dir = tempfile::tempdir().unwrap();
    let model = Arc::new(
        MockProvider::new("m", vec![]).with_fallback(|_| Completion {
            content: "done".into(),
            tool_calls: vec![],
            usage: Usage::measured(10, 1),
        }),
    );
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.find_or_create_project("team", "a test").unwrap();
    let orch = Orchestrator::builder(&ark, &project)
        .configure_models(move |m| m.provider("m", model as Arc<dyn Provider>))
        .build()
        .unwrap();
    for name in ["worker", "idle"] {
        orch.spawn(AgentSpec::new(name).model("m")).await.unwrap();
    }
    orch.suspend("idle").unwrap();
    let send =
        |agent: &str, text: String| team::send(&orch, "p", agent, &text, vec![], "").unwrap();

    let open = send("idle", "later".into());
    let mut finished = Vec::new();
    for n in 0..300 {
        let id = send("worker", format!("job {n}"));
        orch.wait(&id).await.unwrap();
        finished.push(id);
    }

    let status = team::status(&orch, "p").unwrap();
    let listed: Vec<&str> = status["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["task"].as_str().unwrap())
        .collect();
    assert_eq!(listed.len(), 11, "{} tasks listed", listed.len());
    assert!(listed.contains(&open.as_str()), "{listed:?}");
    assert_eq!(
        status["older_tasks"],
        json!({ "count": 290, "read": "get_result reads any one by its id" })
    );

    let old = team::result(&orch, "p", &finished[0], 0).await.unwrap();
    assert_eq!(
        (old["state"].as_str(), old["result"].as_str()),
        (Some("done"), Some("done"))
    );
}
