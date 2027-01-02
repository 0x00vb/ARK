//! An agent on a fixed model, not "ARK chooses", also goes on with another ready model when
//! its provider reaches its usage limit. The catalog is this process's own: the programs are
//! stand-ins, so this file holds one test.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use ark_model::Provider;
use ark_orchestrate::*;
use ark_os::time::now_ms;
use ark_sdk::prelude::*;
use serde_json::json;

fn script(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn a_fixed_model_at_its_limit_goes_on_with_another_ready_provider() {
    let dir = tempfile::tempdir().unwrap();
    let claude = script(dir.path(), "claude", "exit 1");
    let opencode = script(
        dir.path(),
        "opencode",
        r#"case "$1" in
  --version) echo 2.1.2; exit 0 ;;
  auth) echo '[{"id":"opencode-go","name":"OpenCode Go","connections":[{"type":"credential","label":"main"}]}]'; exit 0 ;;
  models) echo "opencode-go/deepseek-v4.1-flash"; exit 0 ;;
esac
echo "You've hit your usage limit." >&2
exit 1"#,
    );
    let codex = script(
        dir.path(),
        "codex",
        r#"if [ "$1" = login ]; then echo "Logged in using ChatGPT" >&2; exit 0; fi
[ "$1" = app-server ] && exit 1
cat > /dev/null
echo '{"type":"item.completed","item":{"id":"i","type":"agent_message","text":"{\"action\":\"reply\",\"text\":\"from codex\",\"tool_calls\":[]}"}}'"#,
    );
    std::env::set_var("ARK_CLAUDE_BIN", &claude);
    std::env::set_var("ARK_OPENCODE_BIN", &opencode);
    std::env::set_var("ARK_CODEX_BIN", &codex);
    std::env::set_var("OLLAMA_HOST", "http://127.0.0.1:1");
    for var in [
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENCODE_GO_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "ARK_MODEL_FALLBACK",
        "ARK_PROVIDER",
    ] {
        std::env::remove_var(var);
    }

    let store = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(store.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])) as Arc<dyn Provider>)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("p", "").unwrap();
    {
        let o = Orchestrator::builder(&ark, &project).build().unwrap();
        o.spawn(AgentSpec::new("w").model("opencode:opencode-go/deepseek-v4.1-flash"))
            .await
            .unwrap();
        let id = o.submit("w", TaskSpec::new("work")).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let task = o.task(&id).unwrap();
            if task.state.is_final() {
                assert_eq!(task.state, TaskState::Done, "{:?}", task.error);
                assert!(
                    task.result
                        .as_deref()
                        .is_some_and(|r| r.contains("from codex")),
                    "{:?}",
                    task.result
                );
                break;
            }
            assert!(
                task.limited_by.is_none(),
                "the fixed model waited for its limit instead of switching: {:?}",
                task.waiting_on
            );
            assert!(
                tokio::time::Instant::now() < deadline,
                "the task did not finish: {:?} {:?}",
                task.state,
                task.waiting_on
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    // A wait for a limit stored before a restart tries again now, and switches too.
    let record = json!({
        "id": "t-dead0001", "project": project.id.to_string(), "owner": "w",
        "objective": "unfinished", "origin": { "by": "external" }, "state": "queued",
        "attempts": 1, "created_ms": 1, "started_ms": 1, "limited_by": "opencode",
        "limit_waits": 1, "retry_at_ms": now_ms() + 3_600_000
    });
    ark.engine()
        .store
        .put_record("orch_task", "t-dead0001", project.id.as_str(), &record)
        .unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    let done = tokio::time::timeout(Duration::from_secs(20), o.wait("t-dead0001"))
        .await
        .expect("it kept waiting for the stored reset")
        .unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert!(
        done.result
            .as_deref()
            .is_some_and(|r| r.contains("from codex")),
        "{:?}",
        done.result
    );
}
