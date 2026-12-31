//! While the app closes to restart itself, nothing new starts: a chat send, a queued message,
//! a phone's change. What was refused is kept, and after the restart it runs. The gate is the
//! process's, so the tests of this file take turns.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_interact::ark_orchestrate::{Orchestrator, TaskSpec, TaskState};
use ark_interact::App;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Usage};
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::{Access, ArkUi, Host};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::Receiver;

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn app(dir: &Path, chunk_delay_ms: u64, seen: Option<Arc<Mutex<Option<Orchestrator>>>>) -> App {
    let provider: Arc<dyn ark_model::Provider> = Arc::new(
        MockProvider::new("m", vec![])
            .with_chunk_delay(Duration::from_millis(chunk_delay_ms))
            .with_fallback(|_| Completion {
                content: "A long, careful answer. ".repeat(40),
                tool_calls: vec![],
                usage: Usage::default(),
            }),
    );
    let ark = Ark::builder()
        .store_root(dir)
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    App::new("Test")
        .ark(ark)
        .orchestrate(move |ark, project, gate| {
            let orch = Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?;
            if let Some(seen) = &seen {
                *seen.lock().unwrap() = Some(orch.clone());
            }
            Ok(orch)
        })
}

async fn host(dir: &Path, chunk_delay_ms: u64) -> Arc<Host> {
    ArkUi::new(app(dir, chunk_delay_ms, None))
        .open()
        .await
        .unwrap()
        .0
}

async fn turn_finished(events: &mut Receiver<Value>) -> Value {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(30), events.recv())
            .await
            .expect("the turn never ended")
            .unwrap();
        if event["kind"] == "turn_finished" {
            return event;
        }
    }
}

async fn until(mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("it did not settle");
}

fn block_on<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(work))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_the_app_closes_is_refused_and_a_later_one_starts() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), 1).await;
    let mut events = host.subscribe();

    let restarted = host.restart_when_quiet(|| {
        let error = block_on(host.call("send", json!({ "text": "hi" })))
            .expect_err("a send was admitted while the app closed");
        assert!(
            format!("{error:#}").contains("ARK is restarting"),
            "{error:#}"
        );
    });
    assert_eq!(restarted, Ok(()));

    host.call("send", json!({ "text": "hi" })).await.unwrap();
    assert_eq!(turn_finished(&mut events).await["ok"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_refused_while_the_app_closes_stays_queued_and_runs_after_the_relaunch() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), 20).await;
    let mut events = host.subscribe();
    host.call("send", json!({ "text": "first" })).await.unwrap();
    let queued = host
        .call("send", json!({ "text": "second" }))
        .await
        .unwrap();
    assert_eq!(queued["queued"], true, "{queued}");

    let store = ark_store::Store::open(dir.path()).unwrap();
    // The first turn is still working, so the quiet check would refuse: close the gate the
    // way the restart does and let the turn end and try to start the queued message.
    let closed = ark_interact::ark_orchestrate::admission().restart_when(
        || true,
        || {
            block_on(async {
                turn_finished(&mut events).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            });
        },
    );
    assert!(closed, "the gate did not close");
    let waiting = store.list_records("chat_queue", None).unwrap();
    assert_eq!(waiting.len(), 1, "the refused message left the queue");
    assert_eq!(waiting[0]["items"].as_array().unwrap().len(), 1);
    assert_eq!(waiting[0]["items"][0]["text"], "second");

    let relaunched = self::host(dir.path(), 20).await;
    let mut events = relaunched.subscribe();
    assert_eq!(turn_finished(&mut events).await["ok"], true);
    assert!(store.list_records("chat_queue", None).unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_change_is_refused_with_the_answer_it_sends_again_on_and_goes_through_after() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_host, served) = ArkUi::new(app(dir.path(), 1, None))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let hello = raw(
        served.port,
        format!("GET /client/v1/hello HTTP/1.1\r\nHost: runtime.example\r\n{auth}\r\n"),
    )
    .await;
    let hello: Value = serde_json::from_str(hello.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let input = json!({ "body": "Read once from phone.", "attachmentIds": [] });
    let mutation = json!({
        "epoch": hello["mutationEpoch"],
        "counter": "1",
        "operation": "chat.send",
        "target": "agent:missing:chat",
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    })
    .to_string();
    let send = || {
        format!(
            "POST /client/v1/mutations HTTP/1.1\r\nHost: runtime.example\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{mutation}",
            mutation.len()
        )
    };

    let mut refused = String::new();
    ark_interact::ark_orchestrate::admission()
        .restart_when(|| true, || refused = block_on(raw(served.port, send())));
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
    assert!(
        refused.contains("\"code\":\"mutation_unavailable\""),
        "{refused}"
    );
    assert!(refused.contains("\"retryAfterSeconds\":5"), "{refused}");

    let again = raw(served.port, send()).await;
    assert!(
        again.starts_with("HTTP/1.1 200"),
        "the same request goes through: {again}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_after_the_restart_check_passed_ends_no_task_and_drops_no_queued_message() {
    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let seen = Arc::new(Mutex::new(None));
    let host = ArkUi::new(app(dir.path(), 1, Some(seen.clone())))
        .open()
        .await
        .unwrap()
        .0;
    let orch = seen.lock().unwrap().clone().unwrap();
    orch.spawn(ark_interact::ark_orchestrate::AgentSpec::new("scribe"))
        .await
        .unwrap();
    orch.suspend("scribe").unwrap();
    let waiting = orch
        .submit("scribe", TaskSpec::new("save the notes"))
        .unwrap();
    let states = |orch: &Orchestrator| -> Vec<(String, TaskState)> {
        orch.tasks().into_iter().map(|t| (t.id, t.state)).collect()
    };
    // The task settles as Suspended on its own; the snapshot is taken once it has.
    until(|| {
        states(&orch)
            .iter()
            .all(|(_, s)| *s == TaskState::Suspended)
    })
    .await;
    let before = states(&orch);
    assert_eq!(before.len(), 1);
    assert!(
        !before[0].1.is_final(),
        "the task waits for its agent: {before:?}"
    );

    let store = ark_store::Store::open(dir.path()).unwrap();
    store
        .put_record(
            "chat_queue",
            "s",
            "",
            &json!({ "session": "s", "items": [{ "text": "later" }] }),
        )
        .unwrap();
    // A waiting message blocks the check; the check is what lets the exit run, so take it out
    // for the call and put it back after, as the exit would find it.
    let queued = store.get_record("chat_queue", "s").unwrap().unwrap();
    store.delete_record("chat_queue", "s").unwrap();

    let mut settled = None;
    let restarted = host.restart_when_quiet(|| {
        store.put_record("chat_queue", "s", "", &queued).unwrap();
        settled = Some(block_on(host.stop(Duration::from_secs(5))));
    });
    assert_eq!(restarted, Ok(()));
    assert_eq!(settled, Some(true), "it did not settle");
    assert_eq!(states(&orch), before, "stop changed a task: {waiting}");
    assert_eq!(store.get_record("chat_queue", "s").unwrap(), Some(queued));
}

async fn raw(port: u16, request: String) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    socket.read_to_string(&mut out).await.unwrap();
    out
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn closing_does_not_wait_for_the_command_an_agent_waits_for() {
    use ark_sdk::prelude::ark_model::ToolCall;
    use ark_sdk::prelude::ark_proc::{Processes, Shell, State};

    let _turn = TURN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let shell = Shell::fixed("/bin/sh", vec![("PATH".into(), path)]);
    let processes = Processes::with_shell(dir.path().join("processes"), shell).unwrap();
    let call = Completion {
        content: "Running it.".into(),
        tool_calls: vec![ToolCall {
            id: "c".into(),
            name: "process.start".into(),
            arguments: json!({ "command": "sleep 60", "wait": 90 }),
        }],
        usage: Usage::default(),
    };
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("m", vec![call])))
        .processes_with(processes.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let seen: Arc<Mutex<Option<Orchestrator>>> = Arc::new(Mutex::new(None));
    let kept = seen.clone();
    let app = App::new("Test")
        .ark(ark)
        .orchestrate(move |ark, project, gate| {
            let orch = Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?;
            *kept.lock().unwrap() = Some(orch.clone());
            Ok(orch)
        });
    let host = ArkUi::new(app).open().await.unwrap().0;
    let orch = seen.lock().unwrap().clone().unwrap();
    let spec = serde_json::from_value(
        json!({ "name": "nora", "tools": ["process.*"], "allow_mutate": true }),
    )
    .unwrap();
    orch.spawn(spec).await.unwrap();
    orch.submit("nora", TaskSpec::new("run the inventory"))
        .unwrap();
    until(|| processes.list().iter().any(|p| p.state == State::Running)).await;

    let closed = std::time::Instant::now();
    assert!(host.stop(Duration::from_secs(25)).await, "a run was left");
    assert!(
        closed.elapsed() < Duration::from_secs(3),
        "{:?}",
        closed.elapsed()
    );
    assert!(processes.list().iter().all(|p| p.state == State::Stopped));
    let task = orch.tasks().remove(0);
    assert!(
        !task.state.is_final(),
        "it goes on after the restart: {:?}",
        task.state
    );

    // Opened again, it goes on in the same chat, and what cut it is then history.
    drop(host);
    drop(orch);
    seen.lock().unwrap().take();
    let done = Completion {
        content: "Done after all.".into(),
        tool_calls: vec![],
        usage: Usage::default(),
    };
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("m", vec![done])))
        .processes_with(processes.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let engine = ark.engine().clone();
    let again: Arc<Mutex<Option<Orchestrator>>> = Arc::new(Mutex::new(None));
    let kept = again.clone();
    let app = App::new("Test")
        .ark(ark)
        .orchestrate(move |ark, project, gate| {
            let orch = Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?;
            *kept.lock().unwrap() = Some(orch.clone());
            Ok(orch)
        });
    let _host = ArkUi::new(app).open().await.unwrap().0;
    let orch = again.lock().unwrap().clone().unwrap();
    until(|| orch.tasks()[0].state.is_final()).await;
    let session = orch.agent("nora").unwrap().session.unwrap();
    let labels = ark_interact::Labels::default();
    let turns =
        ark_interact::interaction::transcript(&engine, &labels, &session, None, 10).unwrap();
    let said: Vec<&str> = turns.iter().map(|t| t.input.as_str()).collect();
    assert_eq!(said, ["run the inventory", ""], "the message is there once");
    let cut = &turns[0];
    assert!(cut.unfinished.is_none() && !cut.interrupted && !cut.resume);
}
