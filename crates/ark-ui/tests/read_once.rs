//! The phone's home and chat list read a project's tasks once, whatever the number of agents.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_core::Project;
use ark_sdk::prelude::ark_model::MockProvider;
use ark_sdk::prelude::*;
use ark_store::Store;
use ark_ui::access::Tokens;
use ark_ui::{Access, ArkUi};
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

fn app(dir: &std::path::Path) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(MockProvider::new("m", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(Orchestrator::builder(ark, project)
            .approvals(gate)
            .build()?)
    })
}

/// Three agents, each with a finished and a waiting task in a chat of its own, and one task
/// record that does not read: each read of the project's tasks warns about it once.
fn made_work(store: &Store) {
    let top = Project::new("bench", "");
    store.put_project(&top).unwrap();
    let id = top.id.as_str();
    let task = |name: &str, task: serde_json::Value| {
        store.put_record("orch_task", name, id, &task).unwrap();
    };
    for a in ["a", "b", "c"] {
        let mut scope = Project::new(a, "");
        scope.parent = Some(top.id.clone());
        store.put_project(&scope).unwrap();
        for chat in ["main", "other"] {
            let session = format!("{a}-{chat}");
            let at = "2026-01-01T00:00:00Z";
            let record = json!({ "id": session, "project": scope.id, "title": "a chat",
                "created_at": at, "updated_at": at, "turn_count": 1 });
            store.put_session(&session, &scope.id, &record).unwrap();
        }
        let agent = json!({ "name": a, "project": id, "scope": scope.id,
            "spec": { "name": a, "role": "r" }, "state": "idle", "created_ms": 1,
            "session": format!("{a}-main") });
        store
            .put_record("orch_agent", &format!("{id}/{a}"), id, &agent)
            .unwrap();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
        for (state, ended) in [("done", Some(now)), ("waiting", None)] {
            let name = format!("{a}-{state}");
            let question = ended.is_none().then(|| {
                json!({ "id": name, "asked_ms": 1,
                "request": { "action": "a", "summary": "May I?", "risk": "observe",
                    "input": {}, "class": "c", "preview": "p" } })
            });
            task(
                &name,
                json!({ "id": name, "project": id, "owner": a, "objective": "Report",
                "result": "Done.", "origin": { "by": "external" }, "state": state,
                "thread": format!("{a}-other"), "question": question, "created_ms": 1,
                "started_ms": 1, "finished_ms": ended }),
            );
        }
    }
    task(
        "bad",
        json!({ "id": "bad", "project": id, "owner": "a", "objective": "x",
        "origin": { "by": "external" }, "state": "done" }),
    );
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn get(port: u16, token: &str, path: &str) -> String {
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: runtime.example\r\nAuthorization: Bearer {token}\r\n\r\n"
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    socket.read_to_string(&mut out).await.unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    out
}

#[tokio::test]
async fn a_phone_request_reads_the_tasks_once_for_every_agent() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .finish();
    let _logged = tracing::subscriber::set_default(subscriber);
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    made_work(&Store::open(dir.path()).unwrap());
    let mut reads = Vec::new();
    for path in ["/client/v1/home", "/client/v1/chats", "/client/v1/done"] {
        get(served.port, &phone.token, path).await;
        log.0.lock().unwrap().clear();
        let out = get(served.port, &phone.token, path).await;
        // Every agent's own chat is named, so each one's chats were looked at.
        for chat in ["a-other", "b-other", "c-other"] {
            assert!(out.contains(chat), "{path} {chat}: {out}");
        }
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        reads.push((path, text.matches("skipped a task record").count()));
    }
    assert!(reads.iter().all(|(_, count)| *count == 1), "{reads:?}");
}
