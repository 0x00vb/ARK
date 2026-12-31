//! A runtime other machines connect to (ADR 0016): saved access tokens, any `Host`, the
//! `remote::Client`, and work that runs with no client connected.

use std::sync::Arc;
use std::time::Duration;

use ark_account::pairing::{
    PairingAssertionVerifier, PairingVerificationError, RuntimePairingVerifier,
    VerifiedRuntimePairing,
};
use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_core::Invocation;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_ui::access::{CredentialScope, Tokens};
use ark_ui::remote::Client;
use ark_ui::{Access, AccountPairing, ArkUi, ClientListener};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

struct Notes;

struct TestAccountVerifier;

#[cfg(unix)]
static PROVIDER_ENVIRONMENT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(unix)]
struct EnvironmentVariable {
    name: &'static str,
    previous: Option<std::ffi::OsString>,
}

#[cfg(unix)]
impl EnvironmentVariable {
    fn set(name: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }
}

#[cfg(unix)]
impl Drop for EnvironmentVariable {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            std::env::set_var(self.name, previous);
        } else {
            std::env::remove_var(self.name);
        }
    }
}

#[async_trait::async_trait]
impl PairingAssertionVerifier for TestAccountVerifier {
    async fn verify(
        &self,
        assertion: &str,
        _route_id: &str,
        _owner_subject: &str,
    ) -> Result<VerifiedRuntimePairing, PairingVerificationError> {
        match assertion {
            "owner-jwt" => Ok(VerifiedRuntimePairing {
                subject: "account-owner".into(),
                assertion_id: "owner-assertion".into(),
                expires_at: u64::MAX,
            }),
            "other-jwt" => Ok(VerifiedRuntimePairing {
                subject: "another-account".into(),
                assertion_id: "other-assertion".into(),
                expires_at: u64::MAX,
            }),
            _ => Err(PairingVerificationError::Assertion),
        }
    }
}

#[tokio::test]
async fn agent_conversations_are_shared_by_headless_clients_and_retries() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let tablet = tokens
        .issue_external_client("Owner", "Tablet", "tablet", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut events = tokio::net::TcpStream::connect(("127.0.0.1", served.port))
        .await
        .unwrap();
    events.write_all(format!("GET /client/v1/events HTTP/1.1\r\nHost: runtime.example\r\nAuthorization: Bearer {}\r\n\r\n", phone.token).as_bytes()).await.unwrap();
    let rec = resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"researcher","role":"Acquisition research","tools":["notes.*"]}}),
    )
    .await
    .unwrap();
    let other_agent = resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"private","role":"Private work","tools":["notes.*"]}}),
    )
    .await
    .unwrap();
    let store = ark_store::Store::open(dir.path()).unwrap();
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: runtime.example\r\n{auth}\r\n");
    let response = raw(served.port, get("/client/v1/chats")).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let chats: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let agent = chats["chats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|chat| chat["agent"]["name"] == "researcher")
        .unwrap();
    assert_eq!(agent["agent"]["role"], "Acquisition research");
    let id = agent["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("agent:"));
    let streamed = tokio::time::timeout(Duration::from_secs(3), async {
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        while !String::from_utf8_lossy(&bytes).contains(&format!("chat:{id}")) {
            let count = events.read(&mut chunk).await.unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&chunk[..count]);
        }
        String::from_utf8(bytes).unwrap()
    })
    .await
    .unwrap();
    assert!(streamed.contains("chats"), "{streamed}");
    assert!(streamed.contains("openChat"), "{streamed}");

    let response = raw(served.port, get("/client/v1/hello")).await;
    let hello: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(hello["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("agents.conversations")));
    let input = json!({"body":"Read once from phone.","attachmentIds":[]});
    let mutation = json!({"epoch":hello["mutationEpoch"],"counter":"1","operation":"chat.send","target":id,"inputDigest":format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),"input":input}).to_string();
    let send = || {
        post(
            "/client/v1/mutations",
            "runtime.example",
            None,
            &auth,
            &mutation,
        )
    };
    let (first, retry) = tokio::join!(raw(served.port, send()), raw(served.port, send()));
    assert!(first.contains("completed"), "{first}");
    assert_eq!(first, retry);
    let mut conversation = Value::Null;
    for _ in 0..100 {
        let response = raw(served.port, get(&format!("/client/v1/chats/{id}"))).await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        conversation = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        if conversation["messages"].as_array().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(conversation["messages"][0]["author"], "You");
    assert_eq!(conversation["messages"][1]["body"], "Read.");
    let tasks = store.list_records("orch_task", None).unwrap();
    assert_eq!(
        tasks
            .iter()
            .filter(|task| task["objective"] == "Read once from phone.")
            .count(),
        1
    );
    // Simulate a crash after durable task publication but before the receipt effect save.
    let device = format!("{:x}", Sha256::digest(phone.token.as_bytes()));
    let record_id = format!("{device}:{}:1", hello["mutationEpoch"].as_str().unwrap());
    let mut record = store
        .get_record("client_mutation", &record_id)
        .unwrap()
        .unwrap();
    record["receipt"]["status"] = json!("accepted");
    record.as_object_mut().unwrap().remove("effect");
    store
        .put_record("client_mutation", &record_id, &device, &record)
        .unwrap();
    let (runtime, _) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let resumed = ClientListener::new(tokens)
        .serve(runtime, "127.0.0.1:0")
        .await
        .unwrap();
    let replay = raw(resumed.port, send()).await;
    assert!(replay.contains("completed"), "{replay}");
    assert_eq!(
        store
            .list_records("orch_task", None)
            .unwrap()
            .iter()
            .filter(|task| task["objective"] == "Read once from phone.")
            .count(),
        1
    );
    let mut missing: Value = serde_json::from_str(&mutation).unwrap();
    missing["counter"] = json!("2");
    missing["target"] = json!("agent:missing:deleted");
    let rejected = raw(
        resumed.port,
        post(
            "/client/v1/mutations",
            "runtime.example",
            None,
            &auth,
            &missing.to_string(),
        ),
    )
    .await;
    assert!(rejected.contains("no_longer_applicable"), "{rejected}");
    missing["counter"] = json!("3");
    missing["target"] = json!(id);
    let next = raw(
        resumed.port,
        post(
            "/client/v1/mutations",
            "runtime.example",
            None,
            &auth,
            &missing.to_string(),
        ),
    )
    .await;
    assert!(next.contains("completed"), "{next}");
    let other = raw(resumed.port, format!("GET /client/v1/chats/{id} HTTP/1.1\r\nHost: runtime.example\r\nAuthorization: Bearer {}\r\n\r\n", tablet.token)).await;
    assert!(other.contains("Read once from phone."), "{other}");
    let scope = ProjectId(rec["scope"].as_str().unwrap().into());
    let output = store.put_blob(b"agent output").unwrap();
    let captured = store.put_blob(b"private captured input").unwrap();
    let foreign = store.put_blob(b"another agent output").unwrap();
    let foreign_scope = ProjectId(other_agent["scope"].as_str().unwrap().into());
    store
        .put_artifact(
            &foreign_scope,
            &Artifact::new(
                foreign.clone(),
                ArtifactKind::Text,
                "private.txt",
                20,
                Provenance::Produced {
                    invocation: ark_sdk::prelude::ark_core::InvocationId::new(),
                },
            ),
        )
        .unwrap();
    store
        .put_artifact(
            &scope,
            &Artifact::new(
                output.clone(),
                ArtifactKind::Text,
                "report.txt",
                12,
                Provenance::Produced {
                    invocation: ark_sdk::prelude::ark_core::InvocationId::new(),
                },
            ),
        )
        .unwrap();
    store
        .put_artifact(
            &scope,
            &Artifact::new(
                captured.clone(),
                ArtifactKind::Text,
                "input.txt",
                22,
                Provenance::Captured {
                    origin: "private".into(),
                    locator: "private-input".into(),
                },
            ),
        )
        .unwrap();
    let mut completed = tasks
        .into_iter()
        .find(|task| task["objective"] == "Read once from phone.")
        .unwrap();
    let full_result = "Complete result. ".repeat(2000);
    completed["result"] = json!(full_result);
    completed["origin"] = json!({"by":"agent","agent":"chief","task":"source-task"});
    completed["outputs"] = json!([
        {"id":output.as_str(),"name":"report.txt","kind":"text"},
        {"id":captured.as_str(),"name":"input.txt","kind":"text"},
        {"id":foreign.as_str(),"name":"private.txt","kind":"text"}
    ]);
    store
        .put_record(
            "orch_task",
            completed["id"].as_str().unwrap(),
            completed["project"].as_str().unwrap(),
            &completed,
        )
        .unwrap();
    let response = raw(resumed.port, get(&format!("/client/v1/chats/{id}"))).await;
    let projection: Value =
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(projection["messages"][0]["author"], "chief");
    assert_eq!(projection["messages"][1]["body"], full_result);
    assert_eq!(projection["results"].as_array().unwrap().len(), 1);
    assert_eq!(projection["results"][0]["id"], output.as_str());
    let file = raw(
        resumed.port,
        get(&format!("/client/v1/chats/{id}/results/{output}")),
    )
    .await;
    assert!(file.starts_with("HTTP/1.1 200"), "{file}");
    assert!(file.ends_with("agent output"), "{file}");
    let private_file = raw(
        resumed.port,
        get(&format!("/client/v1/chats/{id}/results/{captured}")),
    )
    .await;
    assert!(private_file.starts_with("HTTP/1.1 404"), "{private_file}");
    let foreign_file = raw(
        resumed.port,
        get(&format!("/client/v1/chats/{id}/results/{foreign}")),
    )
    .await;
    assert!(foreign_file.starts_with("HTTP/1.1 404"), "{foreign_file}");
    let scope_sessions = store
        .list_sessions(Some(&ProjectId(rec["scope"].as_str().unwrap().into())))
        .unwrap();
    if let Some(session) = scope_sessions.first() {
        let raw_id = session["id"].as_str().unwrap();
        let alias = raw(resumed.port, get(&format!("/client/v1/chats/{raw_id}"))).await;
        let alias: Value = serde_json::from_str(alias.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(alias["chat"]["id"], raw_id);
        assert_eq!(alias["chat"]["agent"]["name"], "researcher");
        let mut aliased: Value = serde_json::from_str(&mutation).unwrap();
        aliased["counter"] = json!("4");
        aliased["target"] = json!(raw_id);
        let sent = raw(
            resumed.port,
            post(
                "/client/v1/mutations",
                "runtime.example",
                None,
                &auth,
                &aliased.to_string(),
            ),
        )
        .await;
        assert!(sent.contains("completed"), "{sent}");
        let receipt = store
            .get_record(
                "client_mutation",
                &format!("{device}:{}:4", hello["mutationEpoch"].as_str().unwrap()),
            )
            .unwrap()
            .unwrap();
        let task = store
            .get_record("orch_task", receipt["effect"]["task"].as_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(task["owner"], "researcher");
        assert_eq!(receipt["effect"]["conversation"], id);
        let file = raw(
            resumed.port,
            get(&format!("/client/v1/chats/{raw_id}/results/{output}")),
        )
        .await;
        assert!(file.ends_with("agent output"), "{file}");
    }
    close_listener(resumed).await;
}

#[tokio::test]
async fn wasm_compilation_is_scoped_to_an_exact_trusted_worker() {
    let dir = tempfile::tempdir().unwrap();
    let (_, served) = ArkUi::new(app(dir.path()))
        .wasm_worker_asset("reader.js", b"export {};".as_slice())
        .asset("plain.js", b"export {};".as_slice())
        .asset("reader.wasm", b"bytes".as_slice())
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    for (path, wasm) in [
        ("/".to_string(), false),
        ("/ext/reader.js".into(), true),
        (format!("/_ark/{}/ext/reader.js", ark_ui::VERSION), true),
        ("/ext/plain.js".into(), false),
        ("/ext/reader.js.js".into(), false),
        ("/ext/%72eader.js".into(), false),
        ("/ext/reader.wasm".into(), false),
    ] {
        let response = raw(
            served.port,
            format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
                served.port
            ),
        )
        .await;
        assert_eq!(
            response.contains("'wasm-unsafe-eval'"),
            wasm,
            "{path}: {response}"
        );
        assert!(!response.contains("'unsafe-eval'"));
        assert!(response.contains("frame-ancestors 'none'"));
        if wasm {
            assert!(response.contains("connect-src 'none'"));
            assert!(response.contains("text/javascript"));
        }
        if path.ends_with(".wasm") {
            assert!(response.contains("application/wasm"));
        }
        assert_eq!(response.matches("Content-Security-Policy:").count(), 1);
    }
}

#[tokio::test]
async fn an_html_file_is_drawn_where_it_reaches_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_, served) = ArkUi::new(app(dir.path()))
        .asset("preview.html", b"<p>another</p>".as_slice())
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let ask = async |path: String| {
        let host = format!("127.0.0.1:{}", served.port);
        raw(
            served.port,
            format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        )
        .await
    };
    for path in [
        "/preview.html".to_string(),
        format!("/_ark/{}/preview.html", ark_ui::VERSION),
    ] {
        let answer = ask(path).await;
        let policy = answer
            .lines()
            .find_map(|line| line.strip_prefix("Content-Security-Policy: "))
            .unwrap();
        let alone = "; sandbox allow-scripts; frame-ancestors 'self'";
        let shared = policy.strip_suffix(alone).expect(policy);
        assert!(shared.starts_with("default-src 'none'"), "{shared}");
        // The native window has only the page's own.
        assert!(answer.contains(&format!("content=\"{shared}\"")));
        assert_eq!(answer.matches("Content-Security-Policy: ").count(), 1);
    }
    for path in ["/", "/ext/preview.html"] {
        let answer = ask(path.into()).await;
        assert!(!answer.contains("script-src 'unsafe-inline'"), "{path}");
        assert!(answer.contains("frame-ancestors 'none'"), "{path}");
    }
}

#[tokio::test]
async fn only_registered_frame_assets_receive_the_same_origin_policy() {
    let dir = tempfile::tempdir().unwrap();
    let (_, served) = ArkUi::new(app(dir.path()))
        .frame_asset("viewer.html", b"<p>viewer</p>".as_slice())
        .asset("sibling.html", b"<p>sibling</p>".as_slice())
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    for (path, framed) in [
        ("/", false),
        ("/ext/viewer.html", true),
        ("/ext/sibling.html", false),
        ("/ext/viewer.html.js", false),
        ("/ext/%76iewer.html", false),
    ] {
        let response = raw(
            served.port,
            format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
                served.port
            ),
        )
        .await;
        assert!(
            response.contains(if framed {
                "frame-ancestors 'self'"
            } else {
                "frame-ancestors 'none'"
            }),
            "{path}: {response}"
        );
        assert_eq!(response.matches("Content-Security-Policy:").count(), 1);
        assert!(response.contains("X-Content-Type-Options: nosniff"));
        assert!(response.contains("Cache-Control: no-store"));
    }
}

#[async_trait::async_trait]
impl Adapter for Notes {
    fn name(&self) -> &str {
        "notes"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "notes.read",
            "read the notes",
            RiskTier::Read,
        )]
    }
    async fn run(
        &self,
        _action: &str,
        _i: Value,
        _c: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        Ok(ActionOutput::json(json!({ "text": "the locket" })))
    }
}

/// Leaves what a turn that edits files leaves: versions before and after.
struct Writer;

#[async_trait::async_trait]
impl Adapter for Writer {
    fn name(&self) -> &str {
        "writer"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "writer.write",
            "write",
            RiskTier::Read,
        )]
    }
    async fn run(
        &self,
        _action: &str,
        _i: Value,
        _c: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        use ark_sdk::prelude::ark_core::ArtifactKind::Text;
        use ark_sdk::prelude::ark_tools::ProducedArtifact as File;
        let wrote = |path: &str, text: &str| File::bytes(Text, path, text.into()).at(path);
        let was = |path: &str, text: &str| File::before(Text, path, text.into());
        let mut out = ActionOutput::json(json!({ "ok": true }));
        for file in [
            wrote("app.rs", "two\n"),
            was("app.rs", "one\n"),
            wrote("new.rs", "fresh\n"),
            was("gone.txt", "bye\n"),
            wrote(".env", "TOKEN=after"),
            was(".env", "TOKEN=before"),
            wrote("report.pdf", "made to open"),
            wrote("big.txt", &"x".repeat(600 * 1024)),
            was("big.txt", "small\n"),
        ] {
            out = out.with_artifact(file);
        }
        Ok(out)
    }
}

async fn close_listener(listener: ark_ui::ClientServer) {
    let port = listener.port;
    drop(listener);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => break,
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
                Err(error) => panic!("could not verify listener closure: {error}"),
                Ok(socket) => drop(socket),
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the temporary restart listener must close before another mutation");
}

#[tokio::test]
async fn native_client_bootstraps_pairs_and_reads_typed_snapshots() {
    let (release_followup, followup) = tokio::sync::watch::channel(false);
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let other_work = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner Mac").unwrap();
    let (runtime, served) = ArkUi::new(app_with_provider(
        dir.path(),
        Arc::new(BusyTurnGate {
            inner: model(),
            release: followup.clone(),
        }),
    ))
    .access(Access::Tokens(tokens.clone()))
    .serve_background("127.0.0.1:0")
    .await
    .unwrap();
    let address = "runtime.example";

    let made = raw(
        served.port,
        post(
            "/pair",
            address,
            Some("https://runtime.example"),
            &format!("Authorization: Bearer {owner}\r\n"),
            r#"{"scope":"external_client"}"#,
        ),
    )
    .await;
    assert!(made.starts_with("HTTP/1.1 200"), "{made}");
    let made: Value = serde_json::from_str(made.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let code = made["code"].as_str().unwrap();

    let bootstrap = raw(
        served.port,
        format!("GET /client/bootstrap HTTP/1.1\r\nHost: {address}\r\n\r\n"),
    )
    .await;
    assert!(bootstrap.starts_with("HTTP/1.1 200"), "{bootstrap}");
    assert!(bootstrap.contains(r#""major":1"#));

    let body = json!({
        "code": code,
        "deviceName": "Valentino's iPhone",
        "installationNonce": "install-1",
    })
    .to_string();
    let paired = raw(
        served.port,
        post("/client/v1/pair", address, None, "", &body),
    )
    .await;
    assert!(paired.starts_with("HTTP/1.1 200"), "{paired}");
    let paired: Value = serde_json::from_str(paired.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let credential = paired["credential"].as_str().unwrap();
    let mutation_epoch = paired["mutationEpoch"].as_str().unwrap();
    assert!(credential.starts_with("arks_"));
    assert_eq!(paired["nextMutationCounter"], "1");
    assert_eq!(
        tokens.check(credential).as_deref(),
        Some("Owner Mac › Valentino's iPhone")
    );
    let auth = format!("Authorization: Bearer {credential}\r\n");

    for path in ["/client/v1/hello", "/client/v1/home", "/client/v1/chats"] {
        let response = raw(
            served.port,
            format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200"), "{path}: {response}");
        let value: Value =
            serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert!(value.is_object(), "{path}: {value}");
        match path {
            "/client/v1/hello" => {
                serde_json::from_value::<ark_protocol::Hello>(value.clone()).unwrap();
                assert_eq!(value["protocolMinor"], ark_protocol::CURRENT_MINOR);
                assert!(value["capabilities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|capability| capability == "chat.create.idempotent"));
                assert!(value["capabilities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|capability| capability == "results.download"));
                assert_eq!(value["mutationEpoch"], mutation_epoch);
                assert_eq!(value["nextMutationCounter"], "1");
            }
            "/client/v1/home" => {
                serde_json::from_value::<ark_protocol::HomeSnapshot>(value).unwrap();
            }
            "/client/v1/chats" => {
                serde_json::from_value::<ark_protocol::ChatsSnapshot>(value).unwrap();
            }
            _ => unreachable!(),
        }
    }

    let before_terminal = runtime
        .call(
            "add_project",
            json!({ "name": "Phone Terminal", "path": work.path() }),
        )
        .await
        .unwrap();
    let project = before_terminal["project"]["id"].as_str().unwrap();
    for path in ["/client/v1/projects", "/client/v1/computers"] {
        let response = raw(
            served.port,
            format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200"), "{path}: {response}");
        let body = response.split("\r\n\r\n").nth(1).unwrap();
        if path.ends_with("projects") {
            serde_json::from_str::<ark_protocol::ProjectsSnapshot>(body).unwrap();
        } else {
            serde_json::from_str::<ark_protocol::ComputersSnapshot>(body).unwrap();
        }
    }
    let opened = raw(
        served.port,
        post(
            "/client/v1/terminals/open",
            address,
            None,
            &auth,
            &json!({
                "projectId": project,
                "computer": null,
                "cols": 80,
                "rows": 24,
                "copyLargeProject": false,
            })
            .to_string(),
        ),
    )
    .await;
    assert!(opened.starts_with("HTTP/1.1 200"), "{opened}");
    let opened_body = opened.split("\r\n\r\n").nth(1).unwrap();
    serde_json::from_str::<ark_protocol::TerminalOpenResponse>(opened_body).unwrap();
    let opened: Value = serde_json::from_str(opened_body).unwrap();
    let handle = opened["handle"].as_str().unwrap();
    let generation = opened["generation"].as_str().unwrap();
    let write = json!({
        "handle": handle,
        "generation": generation,
        "sequence": "1",
        "data": "printf 'native-terminal-ok\\n'\r",
    })
    .to_string();
    let written = raw(
        served.port,
        post("/client/v1/terminals/write", address, None, &auth, &write),
    )
    .await;
    assert!(written.starts_with("HTTP/1.1 200"), "{written}");
    let duplicate = raw(
        served.port,
        post("/client/v1/terminals/write", address, None, &auth, &write),
    )
    .await;
    assert!(duplicate.starts_with("HTTP/1.1 409"), "{duplicate}");

    let mut cursor = opened["cursor"].as_str().unwrap().to_string();
    let mut output = String::new();
    for _ in 0..20 {
        let read = raw(
            served.port,
            post(
                "/client/v1/terminals/read",
                address,
                None,
                &auth,
                &json!({ "handle": handle, "generation": generation, "after": cursor }).to_string(),
            ),
        )
        .await;
        assert!(read.starts_with("HTTP/1.1 200"), "{read}");
        let read: Value = serde_json::from_str(read.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        output.push_str(read["data"].as_str().unwrap_or(""));
        cursor = read["cursor"].as_str().unwrap().to_string();
        if output.contains("native-terminal-ok") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(output.contains("native-terminal-ok"), "{output:?}");
    let after_terminal = runtime.call("summary", json!({})).await.unwrap();
    assert_eq!(
        after_terminal["session"]["id"], before_terminal["session"]["id"],
        "Terminal must not change the current chat"
    );

    let before = runtime.call("summary", json!({})).await.unwrap();

    for request in [
        format!("GET /client/v1/hello?token={credential} HTTP/1.1\r\nHost: {address}\r\n\r\n"),
        format!(
            "GET /client/v1/hello HTTP/1.1\r\nHost: {address}\r\nX-Ark-Token: {credential}\r\n\r\n"
        ),
    ] {
        let response = raw(served.port, request).await;
        assert!(response.starts_with("HTTP/1.1 401"), "{response}");
    }

    let create_body = json!({ "project": project, "requestId": "ios-create-1" }).to_string();
    let created = raw(
        served.port,
        post("/client/v1/chats", address, None, &auth, &create_body),
    )
    .await;
    assert!(created.starts_with("HTTP/1.1 200"), "{created}");
    let created: Value = serde_json::from_str(created.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let retried = raw(
        served.port,
        post("/client/v1/chats", address, None, &auth, &create_body),
    )
    .await;
    assert!(retried.starts_with("HTTP/1.1 200"), "{retried}");
    let retried: Value = serde_json::from_str(retried.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(retried["id"], created["id"]);

    let result_bytes = br#"{"recommended":"North Mill"}"#;
    let store = ark_store::Store::open(dir.path()).unwrap();
    let result_id = store.put_blob(result_bytes).unwrap();
    let before_id = store.put_blob(b"old private version").unwrap();
    let mut result_invocation = Invocation::new("files.write", RiskTier::Mutate, json!({}));
    result_invocation.work = Some(format!("session:{}/0", created["id"].as_str().unwrap()));
    result_invocation.produced = vec![result_id.clone(), before_id.clone()];
    let result = Artifact::new(
        result_id.clone(),
        ArtifactKind::Json,
        "supplier\"\r\nreport.json",
        result_bytes.len() as u64,
        Provenance::Produced {
            invocation: result_invocation.id.clone(),
        },
    );
    store
        .put_artifact(&ProjectId(project.to_string()), &result)
        .unwrap();
    let mut before_artifact = Artifact::new(
        before_id.clone(),
        ArtifactKind::Text,
        "supplier-old.json",
        19,
        Provenance::Produced {
            invocation: result_invocation.id.clone(),
        },
    );
    before_artifact.meta = json!({ "before": true, "path": "supplier.json" });
    store
        .put_artifact(&ProjectId(project.to_string()), &before_artifact)
        .unwrap();
    store
        .put_invocation(&ProjectId(project.to_string()), &result_invocation)
        .unwrap();
    let too_large_id = store.put_blob(b"large fixture").unwrap();
    let mut too_large_invocation = Invocation::new("files.write", RiskTier::Mutate, json!({}));
    too_large_invocation.work = Some(format!("session:{}/1", created["id"].as_str().unwrap()));
    too_large_invocation.produced = vec![too_large_id.clone()];
    let too_large = Artifact::new(
        too_large_id.clone(),
        ArtifactKind::Binary,
        "large.bin",
        50 * 1024 * 1024 + 1,
        Provenance::Produced {
            invocation: too_large_invocation.id.clone(),
        },
    );
    store
        .put_artifact(&ProjectId(project.to_string()), &too_large)
        .unwrap();
    store
        .put_invocation(&ProjectId(project.to_string()), &too_large_invocation)
        .unwrap();
    let input_id = store.put_blob(b"private input").unwrap();
    store
        .put_artifact(
            &ProjectId(project.to_string()),
            &Artifact::new(
                input_id.clone(),
                ArtifactKind::Text,
                "input.txt",
                13,
                Provenance::Captured {
                    origin: "test".into(),
                    locator: "input".into(),
                },
            ),
        )
        .unwrap();
    for index in 0..51 {
        let mut read = Invocation::new("files.read", RiskTier::Read, json!({ "index": index }));
        read.work = Some(format!(
            "session:{}/{}",
            created["id"].as_str().unwrap(),
            index + 2
        ));
        store
            .put_invocation(&ProjectId(project.to_string()), &read)
            .unwrap();
    }
    drop(store);

    let conversation = raw(
        served.port,
        format!(
            "GET /client/v1/chats/{} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n",
            created["id"].as_str().unwrap()
        ),
    )
    .await;
    let conversation: Value =
        serde_json::from_str(conversation.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let downloadable = conversation["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|result| result["id"] == result_id.as_str())
        .unwrap();
    assert!(conversation["results"]
        .as_array()
        .unwrap()
        .iter()
        .all(|result| result["id"] != input_id.as_str()));
    assert!(conversation["results"]
        .as_array()
        .unwrap()
        .iter()
        .all(|result| result["id"] != before_id.as_str()));
    assert_eq!(downloadable["byteCount"], result_bytes.len());
    let download_path = downloadable["downloadPath"].as_str().unwrap();
    let downloaded = raw(
        served.port,
        format!("GET {download_path} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
    )
    .await;
    assert!(downloaded.starts_with("HTTP/1.1 200"), "{downloaded}");
    assert!(downloaded.contains("Content-Type: application/json"));
    assert!(
        downloaded.contains("Content-Disposition: attachment; filename=\"supplierreport.json\"")
    );
    assert_eq!(
        downloaded.split("\r\n\r\n").nth(1).unwrap().as_bytes(),
        result_bytes
    );
    let oversized = raw(
        served.port,
        format!(
            "GET /client/v1/chats/{}/results/{} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n",
            created["id"].as_str().unwrap(),
            too_large_id.as_str()
        ),
    )
    .await;
    assert!(oversized.starts_with("HTTP/1.1 413"), "{oversized}");
    let signed_out = raw(
        served.port,
        format!("GET {download_path} HTTP/1.1\r\nHost: {address}\r\n\r\n"),
    )
    .await;
    assert!(signed_out.starts_with("HTTP/1.1 401"), "{signed_out}");

    let (restarted_runtime, _) = ArkUi::new(app_with_provider(
        dir.path(),
        Arc::new(BusyTurnGate {
            inner: model(),
            release: followup.clone(),
        }),
    ))
    .open()
    .await
    .unwrap();
    let restarted = ClientListener::new(tokens.clone())
        .serve(restarted_runtime, "127.0.0.1:0")
        .await
        .unwrap();
    let retried_after_restart = raw(
        restarted.port,
        post("/client/v1/chats", address, None, &auth, &create_body),
    )
    .await;
    assert!(
        retried_after_restart.starts_with("HTTP/1.1 200"),
        "{retried_after_restart}"
    );
    let retried_after_restart: Value =
        serde_json::from_str(retried_after_restart.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(retried_after_restart["id"], created["id"]);
    close_listener(restarted).await;
    let legacy = raw(
        served.port,
        post(
            "/client/v1/chats",
            address,
            None,
            &auth,
            &json!({ "project": project }).to_string(),
        ),
    )
    .await;
    assert!(legacy.starts_with("HTTP/1.1 200"), "{legacy}");
    let legacy: Value = serde_json::from_str(legacy.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let legacy_retry = raw(
        served.port,
        post(
            "/client/v1/chats",
            address,
            None,
            &auth,
            &json!({ "project": project }).to_string(),
        ),
    )
    .await;
    assert!(legacy_retry.starts_with("HTTP/1.1 200"), "{legacy_retry}");
    let legacy_retry: Value =
        serde_json::from_str(legacy_retry.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_ne!(legacy_retry["id"], legacy["id"]);
    let after = runtime.call("summary", json!({})).await.unwrap();
    assert_ne!(created["id"], before["session"]["id"]);
    assert_eq!(after["session"]["id"], before["session"]["id"]);
    let other = runtime
        .call(
            "add_project",
            json!({ "name": "Another Project", "path": other_work.path() }),
        )
        .await
        .unwrap();
    let conflict = raw(
        served.port,
        post(
            "/client/v1/chats",
            address,
            None,
            &auth,
            &json!({
                "project": other["project"]["id"],
                "requestId": "ios-create-1",
            })
            .to_string(),
        ),
    )
    .await;
    assert!(conflict.starts_with("HTTP/1.1 409"), "{conflict}");
    assert!(conflict.contains("request_conflict"), "{conflict}");
    let other_chat = raw(
        served.port,
        post(
            "/client/v1/chats",
            address,
            None,
            &auth,
            &json!({
                "project": other["project"]["id"],
                "requestId": "ios-create-other",
            })
            .to_string(),
        ),
    )
    .await;
    let other_chat: Value =
        serde_json::from_str(other_chat.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let cross_project = raw(
        served.port,
        format!(
            "GET /client/v1/chats/{}/results/{} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n",
            other_chat["id"].as_str().unwrap(),
            result_id.as_str()
        ),
    )
    .await;
    assert!(cross_project.starts_with("HTTP/1.1 404"), "{cross_project}");

    let mutation_input = json!({ "attachmentIds": [], "body": "Review the delivery dates." });
    let input_digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&mutation_input).unwrap())
    );
    let mutation = json!({
        "epoch": mutation_epoch,
        "counter": "2",
        "operation": "chat.send",
        "target": created["id"],
        "inputDigest": input_digest.clone(),
        "input": mutation_input.clone(),
    })
    .to_string();
    let unsupported = json!({
        "epoch": mutation_epoch,
        "counter": "1",
        "operation": "unknown.operation",
        "target": created["id"],
        "inputDigest": input_digest,
        "input": mutation_input,
    })
    .to_string();
    let refused = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &unsupported),
    )
    .await;
    assert!(refused.starts_with("HTTP/1.1 400"), "{refused}");
    let missing_input = json!({ "attachmentIds": [], "body": "No missing chat." });
    let missing_digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&missing_input).unwrap())
    );
    let missing = json!({
        "epoch": mutation_epoch,
        "counter": "1",
        "operation": "chat.send",
        "target": "missing-chat",
        "inputDigest": missing_digest,
        "input": missing_input,
    })
    .to_string();
    let missing = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &missing),
    )
    .await;
    assert!(missing.starts_with("HTTP/1.1 200"), "{missing}");
    assert!(missing.contains("no_longer_applicable"), "{missing}");
    let first = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &mutation),
    )
    .await;
    assert!(first.starts_with("HTTP/1.1 200"), "{first}");
    let first_receipt: Value =
        serde_json::from_str(first.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(first_receipt["status"], "completed");

    let replay = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &mutation),
    )
    .await;
    let replay_receipt: Value =
        serde_json::from_str(replay.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(replay_receipt["id"], first_receipt["id"]);

    runtime
        .call(
            "chat_send",
            json!({
                "session": created["id"],
                "text": "Hold this turn."
            }),
        )
        .await
        .unwrap();
    let pending_input = json!({ "attachmentIds": [], "body": "Follow up once." });
    let pending_digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&pending_input).unwrap())
    );
    let pending = json!({
        "epoch": mutation_epoch,
        "counter": "3",
        "operation": "chat.send",
        "target": created["id"],
        "inputDigest": pending_digest,
        "input": pending_input,
    })
    .to_string();
    let accepted = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &pending),
    )
    .await;
    assert!(accepted.starts_with("HTTP/1.1 200"), "{accepted}");
    // A send while a turn runs waits in the chat's queue and runs next (ADR 0143). It was
    // answered "accepted" and dropped.
    assert!(accepted.contains(r#""status":"accepted""#), "{accepted}");
    assert!(accepted.contains("Queued"), "{accepted}");

    let retried_while_running = raw(
        served.port,
        post("/client/v1/chats", address, None, &auth, &create_body),
    )
    .await;
    assert!(
        retried_while_running.starts_with("HTTP/1.1 200"),
        "{retried_while_running}"
    );
    let conversation = raw(
        served.port,
        format!(
            "GET /client/v1/chats/{} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {credential}\r\n\r\n",
            created["id"].as_str().unwrap()
        ),
    )
    .await;
    assert!(conversation.starts_with("HTTP/1.1 200"), "{conversation}");
    let conversation: Value =
        serde_json::from_str(conversation.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(conversation["activeTurnId"], "running");

    let gap_input = json!({ "attachmentIds": [], "body": "Skipped counter." });
    let gap_digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&gap_input).unwrap())
    );
    // Counter 3 is answered (queued), so 4 is next: 5 skips one.
    let gap = json!({
        "epoch": mutation_epoch,
        "counter": "5",
        "operation": "chat.send",
        "target": created["id"],
        "inputDigest": gap_digest,
        "input": gap_input,
    })
    .to_string();
    let gap = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &gap),
    )
    .await;
    assert!(gap.starts_with("HTTP/1.1 409"), "{gap}");
    assert!(gap.contains("counter_gap"), "{gap}");
    release_followup.send(true).unwrap();

    let store = ark_store::Store::open(dir.path()).unwrap();
    let followed = || {
        store
            .list_session_turns(created["id"].as_str().unwrap(), None)
            .unwrap()
            .iter()
            .filter(|turn| turn["input"] == "Follow up once.")
            .count()
    };
    for _ in 0..100 {
        if followed() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(followed(), 1, "the queued message ran as the next turn");
    let response = raw(
        served.port,
        post("/client/v1/mutations", address, None, &auth, &pending),
    )
    .await;
    let pending_receipt: Value =
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(pending_receipt["status"], "completed");
    assert_eq!(followed(), 1, "a retry does not queue it again");

    let device = format!("{:x}", Sha256::digest(credential.as_bytes()));
    let record_id = format!("{device}:{mutation_epoch}:3");
    let mut interrupted = store
        .get_record("client_mutation", &record_id)
        .unwrap()
        .unwrap();
    assert_eq!(interrupted["effect"]["queued"], true);
    interrupted["receipt"]["status"] = json!("accepted");
    interrupted["receipt"]["display"] = json!("Accepted");
    store
        .put_record("client_mutation", &record_id, &device, &interrupted)
        .unwrap();
    let (resumed_runtime, _) = ArkUi::new(app_with_provider(
        dir.path(),
        Arc::new(BusyTurnGate {
            inner: model(),
            release: followup.clone(),
        }),
    ))
    .open()
    .await
    .unwrap();
    let served_again = ClientListener::new(tokens.clone())
        .serve(resumed_runtime, "127.0.0.1:0")
        .await
        .unwrap();
    let resumed = store
        .get_record("client_mutation", &record_id)
        .unwrap()
        .unwrap();
    assert_eq!(resumed["receipt"]["status"], "completed");
    let turns = store
        .list_session_turns(created["id"].as_str().unwrap(), None)
        .unwrap();
    assert_eq!(
        turns
            .iter()
            .filter(|turn| turn["input"] == "Follow up once.")
            .count(),
        1,
        "restart after the durable turn began must not send it again"
    );
    close_listener(served_again).await;

    let mut events = tokio::net::TcpStream::connect(("127.0.0.1", served.port))
        .await
        .unwrap();
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    events
        .write_all(
            format!("GET /client/v1/events?after=0 HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let streamed = tokio::time::timeout(Duration::from_secs(2), async {
        let mut streamed = Vec::new();
        let mut chunk = [0; 4 * 1024];
        while !String::from_utf8_lossy(&streamed).contains(r#""type":"terminal""#) {
            let read = events.read(&mut chunk).await.unwrap();
            assert!(read > 0, "event stream closed before an event");
            streamed.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8(streamed).unwrap()
    })
    .await
    .unwrap();
    assert!(streamed.contains("text/event-stream"), "{streamed}");
    assert!(streamed.contains(r#""sequence":"#), "{streamed}");
    assert!(streamed.contains(r#""type":"terminal""#), "{streamed}");
    assert!(streamed.contains(handle), "{streamed}");
    assert!(
        streamed.contains(r#""affects":[]"#) || streamed.contains(r#""affects":["#),
        "{streamed}"
    );

    let mut future_events = tokio::net::TcpStream::connect(("127.0.0.1", served.port))
        .await
        .unwrap();
    future_events
        .write_all(
            format!(
                "GET /client/v1/events?after=18446744073709551615 HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let future = tokio::time::timeout(Duration::from_secs(2), async {
        let mut streamed = Vec::new();
        let mut chunk = [0; 4 * 1024];
        while !String::from_utf8_lossy(&streamed).contains(r#""type":"resync""#) {
            let read = future_events.read(&mut chunk).await.unwrap();
            assert!(read > 0, "event stream closed before resync");
            streamed.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8(streamed).unwrap()
    })
    .await
    .unwrap();
    assert!(future.contains(r#""type":"resync""#), "{future}");

    let ended = raw(
        served.port,
        post(
            "/client/v1/terminals/end",
            address,
            None,
            &auth,
            &json!({ "handle": handle, "generation": generation }).to_string(),
        ),
    )
    .await;
    assert!(ended.starts_with("HTTP/1.1 200"), "{ended}");

    let signed_out = raw(
        served.port,
        format!("DELETE /client/v1/session HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
    )
    .await;
    assert!(signed_out.starts_with("HTTP/1.1 204"), "{signed_out}");
    let revoked = raw(
        served.port,
        format!("GET /client/v1/hello HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
    )
    .await;
    assert!(revoked.starts_with("HTTP/1.1 401"), "{revoked}");
    let revoked_terminal = raw(
        served.port,
        post(
            "/client/v1/terminals/read",
            address,
            None,
            &auth,
            &json!({ "handle": handle, "generation": generation, "after": cursor }).to_string(),
        ),
    )
    .await;
    assert!(
        revoked_terminal.starts_with("HTTP/1.1 401"),
        "{revoked_terminal}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn route_models_create_and_change_are_typed_idempotent_and_durable() {
    let _environment = PROVIDER_ENVIRONMENT.lock().await;
    let _openai = EnvironmentVariable::set("OPENAI_API_KEY", "test-openai-key");
    let _anthropic = EnvironmentVariable::set("ANTHROPIC_API_KEY", "test-anthropic-key");
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let other_work = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let phone = tokens
        .issue_external_client(
            "ARK Account",
            "Phone",
            "models-installation",
            Duration::from_secs(3600),
        )
        .unwrap();
    let (runtime, _) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let served = ClientListener::new(tokens.clone())
        .route_id("route-models")
        .unwrap()
        .serve(runtime.clone(), "127.0.0.1:0")
        .await
        .unwrap();
    let address = format!("127.0.0.1:{}", served.port);
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let project = runtime
        .call(
            "add_project",
            json!({ "name": "Models", "path": work.path() }),
        )
        .await
        .unwrap()["project"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let other_project = runtime
        .call(
            "add_project",
            json!({ "name": "Other", "path": other_work.path() }),
        )
        .await
        .unwrap()["project"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let hello = raw(
        served.port,
        format!("GET /client/v1/hello HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
    )
    .await;
    assert!(hello.contains(r#""models.select""#), "{hello}");
    let hello: ark_protocol::Hello =
        serde_json::from_str(hello.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let models = raw(
        served.port,
        format!("GET /client/v1/models HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n"),
    )
    .await;
    assert!(models.starts_with("HTTP/1.1 200"), "{models}");
    let models: ark_protocol::ModelsSnapshot =
        serde_json::from_str(models.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(models.route_id, "route-models");
    assert!(models.default_model.selection.is_none());
    let spec = |provider: &str| {
        models
            .providers
            .iter()
            .find(|item| item.id == provider)
            .and_then(|item| item.models.first())
            .map(|item| item.spec.clone())
            .unwrap()
    };
    let openai = spec("openai");
    let anthropic = spec("anthropic");
    let store = ark_store::Store::open(dir.path()).unwrap();
    let before = store.list_sessions(None).unwrap().len();

    let invalid = json!({
        "project": project,
        "requestId": "invalid-model",
        "model": { "spec": "openai:not-in-catalog" },
    })
    .to_string();
    let invalid = raw(
        served.port,
        post("/client/v1/chats", &address, None, &auth, &invalid),
    )
    .await;
    assert!(invalid.starts_with("HTTP/1.1 409"), "{invalid}");
    assert_eq!(store.list_sessions(None).unwrap().len(), before);

    let create = json!({
        "project": project,
        "requestId": "model-create",
        "model": { "spec": openai },
    })
    .to_string();
    {
        use tokio::io::AsyncWriteExt;
        let mut dropped = tokio::net::TcpStream::connect(("127.0.0.1", served.port))
            .await
            .unwrap();
        dropped
            .write_all(post("/client/v1/chats", &address, None, &auth, &create).as_bytes())
            .await
            .unwrap();
        dropped.shutdown().await.unwrap();
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while store.list_sessions(None).unwrap().len() == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the chat is durable even when its response is dropped");
    assert_eq!(store.list_sessions(None).unwrap().len(), before + 1);

    drop(_openai);
    let (restarted_host, _) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let restarted = ClientListener::new(tokens.clone())
        .route_id("route-models")
        .unwrap()
        .serve(restarted_host, "127.0.0.1:0")
        .await
        .unwrap();
    let restarted_address = format!("127.0.0.1:{}", restarted.port);
    let after_restart = store.list_sessions(None).unwrap().len();
    let retried = raw(
        restarted.port,
        post("/client/v1/chats", &restarted_address, None, &auth, &create),
    )
    .await;
    assert!(retried.starts_with("HTTP/1.1 200"), "{retried}");
    let created: Value = serde_json::from_str(retried.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(store.list_sessions(None).unwrap().len(), after_restart);

    let unavailable = raw(
        restarted.port,
        format!(
            "GET /client/v1/chats/{} HTTP/1.1\r\nHost: {restarted_address}\r\n{auth}\r\n",
            created["id"].as_str().unwrap()
        ),
    )
    .await;
    let unavailable: ark_protocol::ConversationSnapshot =
        serde_json::from_str(unavailable.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let unavailable = unavailable.model.unwrap();
    assert!(unavailable.selection.is_none());
    assert_eq!(unavailable.display, "Selected model unavailable");

    let send_input = json!({ "body": "Do not silently change models" });
    let send = json!({
        "epoch": hello.mutation_epoch.clone(),
        "counter": "1",
        "operation": "chat.send",
        "target": created["id"],
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&send_input).unwrap())),
        "input": send_input,
    })
    .to_string();
    let send = raw(
        restarted.port,
        post(
            "/client/v1/mutations",
            &restarted_address,
            None,
            &auth,
            &send,
        ),
    )
    .await;
    assert!(send.starts_with("HTTP/1.1 409"), "{send}");
    assert!(send.contains("model_unavailable"), "{send}");

    for conflicting in [
        json!({
            "project": project,
            "requestId": "model-create",
            "model": { "spec": anthropic },
        }),
        json!({
            "project": other_project,
            "requestId": "model-create",
            "model": { "spec": openai },
        }),
    ] {
        let conflict = raw(
            served.port,
            post(
                "/client/v1/chats",
                &address,
                None,
                &auth,
                &conflicting.to_string(),
            ),
        )
        .await;
        assert!(conflict.starts_with("HTTP/1.1 409"), "{conflict}");
        assert!(conflict.contains("request_conflict"), "{conflict}");
    }
    assert_eq!(store.list_sessions(None).unwrap().len(), after_restart);

    let input = json!({ "model": { "spec": anthropic } });
    let mutation = json!({
        "epoch": hello.mutation_epoch,
        "counter": "1",
        "operation": "chat.model",
        "target": created["id"],
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
        "input": input,
    })
    .to_string();
    let changed = raw(
        restarted.port,
        post(
            "/client/v1/mutations",
            &restarted_address,
            None,
            &auth,
            &mutation,
        ),
    )
    .await;
    assert!(changed.starts_with("HTTP/1.1 200"), "{changed}");
    assert!(changed.contains(r#""status":"completed""#), "{changed}");
    let conversation = raw(
        restarted.port,
        format!(
            "GET /client/v1/chats/{} HTTP/1.1\r\nHost: {restarted_address}\r\n{auth}\r\n",
            created["id"].as_str().unwrap()
        ),
    )
    .await;
    let conversation: ark_protocol::ConversationSnapshot =
        serde_json::from_str(conversation.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        conversation.model.unwrap().selection.unwrap().spec,
        anthropic
    );

    let device = format!("{:x}", Sha256::digest(phone.token.as_bytes()));
    let mutation_id = format!("{device}:{}:1", hello.mutation_epoch);
    let mut accepted = store
        .get_record("client_mutation", &mutation_id)
        .unwrap()
        .expect("model mutation receipt");
    accepted["receipt"]["status"] = Value::String("accepted".into());
    accepted["receipt"]["display"] = Value::String("Accepted".into());
    store
        .put_record("client_mutation", &mutation_id, &device, &accepted)
        .unwrap();
    drop(_anthropic);

    let (recovered_host, _) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let recovered = ClientListener::new(tokens)
        .route_id("route-models")
        .unwrap()
        .serve(recovered_host, "127.0.0.1:0")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let record = store
                .get_record("client_mutation", &mutation_id)
                .unwrap()
                .expect("recovered model mutation");
            if record["receipt"]["status"] == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a durable model change reconciles its terminal receipt after restart");
    let recovered_address = format!("127.0.0.1:{}", recovered.port);
    let recovered_conversation = raw(
        recovered.port,
        format!(
            "GET /client/v1/chats/{} HTTP/1.1\r\nHost: {recovered_address}\r\n{auth}\r\n",
            created["id"].as_str().unwrap()
        ),
    )
    .await;
    let recovered_conversation: ark_protocol::ConversationSnapshot =
        serde_json::from_str(recovered_conversation.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let recovered_model = recovered_conversation.model.unwrap();
    assert!(recovered_model.selection.is_none());
    assert_eq!(recovered_model.display, "Selected model unavailable");
}

#[tokio::test]
async fn client_listener_shares_one_host_and_exposes_only_the_typed_surface() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("owner").unwrap();
    let phone = tokens
        .issue_external_client(
            "ARK Account",
            "Phone",
            "install-phone",
            Duration::from_secs(24 * 3600),
        )
        .unwrap();
    let (host, _assets) = ArkUi::new(app(dir.path())).open().await.unwrap();
    assert!(ClientListener::new(tokens.clone())
        .serve(host.clone(), "0.0.0.0:0")
        .await
        .is_err());
    let served = ClientListener::new(tokens.clone())
        .serve(host.clone(), "127.0.0.1:0")
        .await
        .unwrap();
    let address = format!("127.0.0.1:{}", served.port);

    let created = host.call("new_session", json!({})).await.unwrap();
    let created_id = created["session"]["id"].as_str().unwrap();
    let phone_auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let chats = raw(
        served.port,
        format!("GET /client/v1/chats HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n"),
    )
    .await;
    assert!(chats.starts_with("HTTP/1.1 200"), "{chats}");
    let chats: Value = serde_json::from_str(chats.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let chats = chats["chats"].as_array().unwrap();
    assert_eq!(chats.len(), 1, "the one made; opening the app is no chat");
    assert_eq!(chats[0]["id"], created_id);

    let owner_auth = format!("Authorization: Bearer {owner}\r\n");
    let owner_on_client_surface = raw(
        served.port,
        format!("GET /client/v1/chats HTTP/1.1\r\nHost: {address}\r\n{owner_auth}\r\n"),
    )
    .await;
    assert!(
        owner_on_client_surface.starts_with("HTTP/1.1 401"),
        "{owner_on_client_surface}"
    );
    for (method, path, auth, body) in [
        ("GET", "/", phone_auth.as_str(), ""),
        ("GET", "/manifest.webmanifest", phone_auth.as_str(), ""),
        ("GET", "/events", phone_auth.as_str(), ""),
        ("POST", "/rpc", phone_auth.as_str(), r#"{"method":"hello"}"#),
        ("POST", "/rpc", owner_auth.as_str(), r#"{"method":"hello"}"#),
        ("GET", "/ext/browser.html", phone_auth.as_str(), ""),
    ] {
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\n{auth}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let response = raw(served.port, request).await;
        assert!(response.starts_with("HTTP/1.1 404"), "{path}: {response}");
    }

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut events = tokio::net::TcpStream::connect(&address).await.unwrap();
    events
        .write_all(
            format!(
                "GET /client/v1/events?after=0 HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut ready = [0; 512];
    let count = tokio::time::timeout(Duration::from_secs(1), events.read(&mut ready))
        .await
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&ready[..count]).contains("200 OK"));
    drop(served);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if events.read(&mut ready).await.unwrap() == 0 {
                break;
            }
        }
    })
    .await
    .expect("dropping the listener closes active streams");
    assert!(
        tokio::net::TcpStream::connect(&address).await.is_err(),
        "dropping the server stops the listener"
    );
}

#[tokio::test]
async fn account_pairing_binds_the_verified_subject_and_issues_external_scope() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let (host, _assets) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let pairing = AccountPairing::new(
        "route-macbook",
        "account-owner",
        Arc::new(TestAccountVerifier),
    )
    .unwrap();
    let served = ClientListener::new(tokens.clone())
        .account_pairing(pairing)
        .serve(host, "127.0.0.1:0")
        .await
        .unwrap();
    let address = format!("127.0.0.1:{}", served.port);
    let body = json!({
        "routeId": "route-macbook",
        "deviceName": "Valentino's iPhone",
        "installationId": "install-1"
    })
    .to_string();

    let wrong_route = json!({
        "routeId": "route-someone-else",
        "deviceName": "Valentino's iPhone",
        "installationId": "install-1"
    })
    .to_string();
    let invalid_body = json!({
        "routeId": "route-macbook",
        "deviceName": "",
        "installationId": "install-1"
    })
    .to_string();
    let invalid = raw(
        served.port,
        post(
            "/client/v1/account-pair",
            &address,
            None,
            "Authorization: Bearer owner-jwt\r\n",
            &invalid_body,
        ),
    )
    .await;
    assert!(invalid.starts_with("HTTP/1.1 400"), "{invalid}");
    let invalid_error: ark_protocol::ErrorEnvelope =
        serde_json::from_str(invalid.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(invalid_error.code, "invalid_request");
    assert!(!invalid_error.display.is_empty());
    assert_eq!(invalid_error.retry_after_seconds, None);
    let refused_route = raw(
        served.port,
        post(
            "/client/v1/account-pair",
            &address,
            None,
            "Authorization: Bearer owner-jwt\r\n",
            &wrong_route,
        ),
    )
    .await;
    assert!(refused_route.starts_with("HTTP/1.1 401"), "{refused_route}");

    for assertion in ["invalid-jwt", "other-jwt"] {
        let auth = format!("Authorization: Bearer {assertion}\r\n");
        let response = raw(
            served.port,
            post("/client/v1/account-pair", &address, None, &auth, &body),
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 401"), "{response}");
    }

    let auth = "Authorization: Bearer owner-jwt\r\n";
    let response = raw(
        served.port,
        post("/client/v1/account-pair", &address, None, auth, &body),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let response: ark_protocol::PairResponse =
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(tokens
        .check_scope(&response.credential, CredentialScope::ExternalClient)
        .is_some());
    assert!(tokens
        .check_scope(&response.credential, CredentialScope::Owner)
        .is_none());
    assert_eq!(
        tokens
            .info(&response.credential)
            .unwrap()
            .installation_id
            .as_deref(),
        Some("install-1")
    );

    let replay = raw(
        served.port,
        post("/client/v1/account-pair", &address, None, auth, &body),
    )
    .await;
    assert!(replay.starts_with("HTTP/1.1 401"), "{replay}");

    let hello = raw(
        served.port,
        format!(
            "GET /client/v1/hello HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\n\r\n",
            response.credential
        ),
    )
    .await;
    assert!(hello.contains(r#""routeId":"route-macbook""#), "{hello}");
}

#[tokio::test]
async fn hosted_workspace_pairs_the_exact_route_without_granting_owner_access() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("owner").unwrap();
    let pairing = AccountPairing::new(
        "route-cloud-workspace",
        "account-owner",
        Arc::new(TestAccountVerifier),
    )
    .unwrap();
    let (_, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .account_pairing(pairing)
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let address = format!("127.0.0.1:{}", served.port);
    let body = json!({
        "routeId": "route-cloud-workspace",
        "deviceName": "Valentino's iPhone",
        "installationId": "install-cloud-1"
    })
    .to_string();
    let paired = raw(
        served.port,
        post(
            "/client/v1/account-pair",
            &address,
            None,
            "Authorization: Bearer owner-jwt\r\n",
            &body,
        ),
    )
    .await;
    assert!(paired.starts_with("HTTP/1.1 200"), "{paired}");
    let paired: ark_protocol::PairResponse =
        serde_json::from_str(paired.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(tokens
        .check_scope(&paired.credential, CredentialScope::ExternalClient)
        .is_some());
    assert!(tokens
        .check_scope(&paired.credential, CredentialScope::Owner)
        .is_none());

    let phone_auth = format!("Authorization: Bearer {}\r\n", paired.credential);
    let hello = raw(
        served.port,
        format!("GET /client/v1/hello HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n"),
    )
    .await;
    assert!(hello.starts_with("HTTP/1.1 200"), "{hello}");
    assert!(
        hello.contains(r#""routeId":"route-cloud-workspace""#),
        "{hello}"
    );
    assert!(hello.contains(r#""connections.authorize""#), "{hello}");
    let signed_out_connections = raw(
        served.port,
        format!("GET /client/v1/connections HTTP/1.1\r\nHost: {address}\r\n\r\n"),
    )
    .await;
    assert!(
        signed_out_connections.starts_with("HTTP/1.1 401"),
        "{signed_out_connections}"
    );
    let wrong_route = raw(
        served.port,
        post(
            "/client/v1/connections/claude/authorizations",
            &address,
            None,
            &phone_auth,
            r#"{"routeId":"another-route","requestId":"request-1"}"#,
        ),
    )
    .await;
    assert!(wrong_route.starts_with("HTTP/1.1 409"), "{wrong_route}");
    let wrong_route: ark_protocol::ErrorEnvelope =
        serde_json::from_str(wrong_route.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(wrong_route.code, "route_changed");

    let session = raw(
        served.port,
        format!("GET /session HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n"),
    )
    .await;
    assert!(session.contains(r#""signed_in":false"#), "{session}");
    let phone_rpc = raw(served.port, rpc(&address, &phone_auth, "hello")).await;
    assert!(phone_rpc.starts_with("HTTP/1.1 401"), "{phone_rpc}");
    let phone_events = raw(
        served.port,
        format!("GET /events HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n"),
    )
    .await;
    assert!(phone_events.starts_with("HTTP/1.1 401"), "{phone_events}");

    let owner_auth = format!("Authorization: Bearer {owner}\r\n");
    let owner_connections = raw(
        served.port,
        format!("GET /client/v1/connections HTTP/1.1\r\nHost: {address}\r\n{owner_auth}\r\n"),
    )
    .await;
    assert!(
        owner_connections.starts_with("HTTP/1.1 401"),
        "{owner_connections}"
    );
    let owner_rpc = raw(served.port, rpc(&address, &owner_auth, "hello")).await;
    assert!(owner_rpc.contains(r#""ok":true"#), "{owner_rpc}");
}

#[cfg(unix)]
#[tokio::test]
async fn native_provider_authorization_is_typed_owned_and_recoverable() {
    use std::os::unix::fs::PermissionsExt;

    struct ResetProviderEnvironment;
    impl Drop for ResetProviderEnvironment {
        fn drop(&mut self) {
            std::env::remove_var("ARK_CLAUDE_BIN");
        }
    }

    let _environment = PROVIDER_ENVIRONMENT.lock().await;
    let _reset = ResetProviderEnvironment;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("claude");
    let ready = dir.path().join("ready");
    let descendant = dir.path().join("descendant");
    let url = "https://claude.com/cai/oauth/authorize?client_id=client&code=true&code_challenge=challenge&code_challenge_method=S256&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback&response_type=code&scope=account%3Aread&state=state";
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncase \"$*\" in\n\
             'auth status') if [ -f '{}' ]; then echo '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\"}}'; else echo '{{\"loggedIn\":false}}'; exit 1; fi ;;\n\
             'auth login --claudeai') sleep 30 & echo $! > '{}'; echo '{}'; IFS= read -r code; [ \"$code\" = good ] && : > '{}' ;;\n\
             'auth logout') rm -f '{}' ;;\n\
             *) exit 2 ;; esac\n",
            ready.display(),
            descendant.display(),
            url,
            ready.display(),
            ready.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::env::set_var("ARK_CLAUDE_BIN", &script);

    let tokens = Tokens::in_store(dir.path());
    let phone = tokens
        .issue_external_client("ARK Account", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let tablet = tokens
        .issue_external_client("ARK Account", "Tablet", "tablet", Duration::from_secs(3600))
        .unwrap();
    let (host, _) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let pairing = AccountPairing::new(
        "route-cloud",
        "account-owner",
        Arc::new(TestAccountVerifier),
    )
    .unwrap();
    let served = ClientListener::new(tokens.clone())
        .account_pairing(pairing.clone())
        .serve(host.clone(), "127.0.0.1:0")
        .await
        .unwrap();
    let address = format!("127.0.0.1:{}", served.port);
    let phone_auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let tablet_auth = format!("Authorization: Bearer {}\r\n", tablet.token);

    let connections = raw(
        served.port,
        format!("GET /client/v1/connections HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n"),
    )
    .await;
    let connections: ark_protocol::ProviderConnectionsSnapshot =
        serde_json::from_str(connections.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(connections.route_id, "route-cloud");
    assert_eq!(connections.connections[0].state, "needs_authorization");

    let begun = raw(
        served.port,
        post(
            "/client/v1/connections/claude/authorizations",
            &address,
            None,
            &phone_auth,
            r#"{"routeId":"route-cloud","requestId":"request-1"}"#,
        ),
    )
    .await;
    assert!(begun.starts_with("HTTP/1.1 200"), "{begun}");
    let begun: ark_protocol::ProviderAuthorizationAttempt =
        serde_json::from_str(begun.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(begun.state, "waiting_for_code");
    assert_eq!(begun.authorization_url.as_deref(), Some(url));

    let elsewhere = raw(
        served.port,
        format!("GET /client/v1/connections HTTP/1.1\r\nHost: {address}\r\n{tablet_auth}\r\n"),
    )
    .await;
    assert!(
        elsewhere.contains(r#""state":"authorizing""#),
        "{elsewhere}"
    );
    assert!(!elsewhere.contains("authorizationUrl"), "{elsewhere}");
    let hidden = raw(
        served.port,
        format!(
            "GET /client/v1/authorizations/{} HTTP/1.1\r\nHost: {address}\r\n{tablet_auth}\r\n",
            begun.id
        ),
    )
    .await;
    assert!(hidden.starts_with("HTTP/1.1 404"), "{hidden}");

    let submitted = raw(
        served.port,
        post(
            &format!("/client/v1/authorizations/{}/code", begun.id),
            &address,
            None,
            &phone_auth,
            r#"{"code":"good"}"#,
        ),
    )
    .await;
    assert!(submitted.contains(r#""state":"verifying""#), "{submitted}");
    let final_attempt = loop {
        let response = raw(
            served.port,
            format!(
                "GET /client/v1/authorizations/{} HTTP/1.1\r\nHost: {address}\r\n{phone_auth}\r\n",
                begun.id
            ),
        )
        .await;
        let attempt: ark_protocol::ProviderAuthorizationAttempt =
            serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        if attempt.state == "ready" {
            break attempt;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(final_attempt.id, begun.id);
    let repeated_code = raw(
        served.port,
        post(
            &format!("/client/v1/authorizations/{}/code", begun.id),
            &address,
            None,
            &phone_auth,
            r#"{"code":"good"}"#,
        ),
    )
    .await;
    assert!(repeated_code.starts_with("HTTP/1.1 409"), "{repeated_code}");

    let disconnected = raw(
        served.port,
        format!(
            "DELETE /client/v1/connections/claude HTTP/1.1\r\nHost: {address}\r\n{phone_auth}Content-Length: 0\r\n\r\n"
        ),
    )
    .await;
    assert!(disconnected.starts_with("HTTP/1.1 200"), "{disconnected}");
    assert!(
        disconnected.contains(r#""state":"needs_authorization""#),
        "{disconnected}"
    );

    let draining = raw(
        served.port,
        post(
            "/client/v1/connections/claude/authorizations",
            &address,
            None,
            &phone_auth,
            r#"{"routeId":"route-cloud","requestId":"listener-drop"}"#,
        ),
    )
    .await;
    assert!(draining.starts_with("HTTP/1.1 200"), "{draining}");
    let draining: ark_protocol::ProviderAuthorizationAttempt =
        serde_json::from_str(draining.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let old_pid: u32 = std::fs::read_to_string(&descendant)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    drop(served);

    let restarted = ClientListener::new(tokens)
        .account_pairing(pairing)
        .serve(host, "127.0.0.1:0")
        .await
        .unwrap();
    let restarted_address = format!("127.0.0.1:{}", restarted.port);
    let replacement = loop {
        let response = raw(
            restarted.port,
            post(
                "/client/v1/connections/claude/authorizations",
                &restarted_address,
                None,
                &phone_auth,
                r#"{"routeId":"route-cloud","requestId":"listener-restart"}"#,
            ),
        )
        .await;
        if response.starts_with("HTTP/1.1 200") {
            break serde_json::from_str::<ark_protocol::ProviderAuthorizationAttempt>(
                response.split("\r\n\r\n").nth(1).unwrap(),
            )
            .unwrap();
        }
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_ne!(replacement.id, draining.id);
    assert!(!ark_os::process::alive(old_pid));
    let cancelled = raw(
        restarted.port,
        format!(
            "DELETE /client/v1/authorizations/{} HTTP/1.1\r\nHost: {restarted_address}\r\n{phone_auth}Content-Length: 0\r\n\r\n",
            replacement.id
        ),
    )
    .await;
    assert!(cancelled.starts_with("HTTP/1.1 200"), "{cancelled}");
    assert!(cancelled.contains(r#""state":"cancelled""#), "{cancelled}");
}

#[tokio::test]
async fn hosted_account_pairing_requires_saved_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let pairing = AccountPairing::new(
        "route-cloud-workspace",
        "account-owner",
        Arc::new(TestAccountVerifier),
    )
    .unwrap();
    let result = ArkUi::new(app(dir.path()))
        .account_pairing(pairing)
        .serve_background("127.0.0.1:0")
        .await;
    let error = match result {
        Ok(_) => panic!("one-time access must not host account pairing"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("saved access tokens"),
        "{error:#}"
    );
}

#[tokio::test]
async fn real_cloud_assertion_pairs_once_through_the_listener() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let random = SystemRandom::new();
    let document = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
    let signing_key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, document.as_ref(), &random)
            .unwrap();
    let public = signing_key.public_key().as_ref();
    let jwks = json!({
        "keys": [{
            "kty": "EC",
            "crv": "P-256",
            "kid": "integration-key",
            "alg": "ES256",
            "use": "sig",
            "x": URL_SAFE_NO_PAD.encode(&public[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&public[33..65])
        }]
    })
    .to_string();
    let keys = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let keys_address = keys.local_addr().unwrap();
    let keys_task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = keys.accept().await else {
                return;
            };
            let body = jwks.clone();
            tokio::spawn(async move {
                let mut request = [0; 2048];
                let _ = socket.read(&mut request).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    let issuer = format!("http://{keys_address}");
    let verifier = RuntimePairingVerifier::new(&issuer, format!("{issuer}/pairing-jwks")).unwrap();

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let header = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!({
            "alg": "ES256",
            "kid": "integration-key",
            "typ": "ark-runtime-pair+jwt"
        }))
        .unwrap(),
    );
    let claims = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!({
            "iss": issuer,
            "aud": "urn:ark:runtime:route-integration",
            "sub": "account-owner",
            "azp": "ark-ios",
            "scope": "runtime.pair",
            "route_id": "route-integration",
            "jti": "integration-jti",
            "iat": now,
            "exp": now + 60
        }))
        .unwrap(),
    );
    let signing_input = format!("{header}.{claims}");
    let signature = signing_key.sign(&random, signing_input.as_bytes()).unwrap();
    let assertion = format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(signature.as_ref())
    );

    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let (host, _assets) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let pairing =
        AccountPairing::new("route-integration", "account-owner", Arc::new(verifier)).unwrap();
    let served = ClientListener::new(tokens.clone())
        .account_pairing(pairing)
        .serve(host, "127.0.0.1:0")
        .await
        .unwrap();
    let address = format!("127.0.0.1:{}", served.port);
    let body = json!({
        "routeId": "route-integration",
        "deviceName": "Integration iPhone",
        "installationId": "integration-install"
    })
    .to_string();
    let auth = format!("Authorization: Bearer {assertion}\r\n");

    let paired = raw(
        served.port,
        post("/client/v1/account-pair", &address, None, &auth, &body),
    )
    .await;
    assert!(paired.starts_with("HTTP/1.1 200"), "{paired}");
    let paired: ark_protocol::PairResponse =
        serde_json::from_str(paired.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(tokens
        .check_scope(&paired.credential, CredentialScope::ExternalClient)
        .is_some());

    let replay = raw(
        served.port,
        post("/client/v1/account-pair", &address, None, &auth, &body),
    )
    .await;
    assert!(replay.starts_with("HTTP/1.1 401"), "{replay}");
    let replay: ark_protocol::ErrorEnvelope =
        serde_json::from_str(replay.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(replay.code, "account_pairing_refused");
    assert!(!replay.display.is_empty());
    assert_eq!(replay.retry_after_seconds, None);
    keys_task.abort();
}

/// Reads the notes once, then answers "Read.".
fn model() -> Arc<MockProvider> {
    Arc::new(
        MockProvider::new("m", vec![])
            .with_chunk_delay(Duration::from_millis(200))
            .with_fallback(|req| {
                let writes = req.messages.iter().any(|m| m.content.contains("zzwrite"));
                if req.messages.iter().any(|m| m.tool_call_id.is_some()) {
                    Completion {
                        content: "Read.".into(),
                        tool_calls: vec![],
                        usage: Usage::default(),
                    }
                } else {
                    Completion {
                        content: String::new(),
                        tool_calls: vec![ToolCall {
                            id: "c".into(),
                            name: if writes { "writer.write" } else { "notes.read" }.into(),
                            arguments: json!({}),
                        }],
                        usage: Usage::default(),
                    }
                }
            }),
    )
}

static RECOVERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct BusyTurnGate {
    inner: Arc<MockProvider>,
    release: tokio::sync::watch::Receiver<bool>,
}

#[async_trait::async_trait]
impl ark_model::Provider for BusyTurnGate {
    async fn complete(
        &self,
        system: &str,
        messages: &[ark_model::Message],
        tools: &[ark_model::ToolDef],
    ) -> ark_model::Result<Completion> {
        if messages
            .iter()
            .rev()
            .find(|message| message.role == ark_model::Role::User)
            .is_some_and(|message| message.content.contains("Hold this turn."))
        {
            let mut release = self.release.clone();
            tokio::time::timeout(
                Duration::from_secs(10),
                release.wait_for(|released| *released),
            )
            .await
            .map_err(|_| ark_model::ProviderError::Api {
                provider: "test gate".into(),
                detail: "busy turn was not released".into(),
            })?
            .expect("test retains the provider gate sender");
        }
        // The first message stays in the chat's working state: `RECOVERED` is what lets it go on.
        if !RECOVERED.load(std::sync::atomic::Ordering::SeqCst)
            && messages
                .iter()
                .any(|message| message.content.contains("Fail this turn."))
        {
            return Err(ark_model::ProviderError::Api {
                provider: "test gate".into(),
                detail: "the model failed".into(),
            });
        }
        self.inner.complete(system, messages, tools).await
    }

    fn describe(&self) -> String {
        self.inner.describe()
    }

    fn model_id(&self) -> String {
        self.inner.model_id()
    }
}

fn app(dir: &std::path::Path) -> App {
    app_with_provider(dir, model())
}

/// Calls `saver.save` once, then answers.
fn saving_model() -> Arc<MockProvider> {
    Arc::new(MockProvider::new("m", vec![]).with_fallback(|req| {
        if req.messages.iter().any(|m| m.tool_call_id.is_some()) {
            Completion {
                content: "Saved.".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            }
        } else {
            Completion {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: "c".into(),
                    name: "saver.save".into(),
                    arguments: json!({}),
                }],
                usage: Usage::default(),
            }
        }
    }))
}

struct Saver;

#[async_trait::async_trait]
impl Adapter for Saver {
    fn name(&self) -> &str {
        "saver"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "saver.save",
            "save the notes",
            RiskTier::Mutate,
        )]
    }
    async fn run(
        &self,
        _action: &str,
        _i: Value,
        _c: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

/// `app_with_provider`, with an action that changes something and so asks first.
fn app_asking(dir: &std::path::Path, provider: Arc<dyn ark_model::Provider>) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .tool(Arc::new(Notes))
        .tool(Arc::new(Saver))
        .profile(
            AgentProfile::builder()
                .core_actions(["notes.read", "saver.save"])
                .build(),
        )
        .provider(provider)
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

fn app_with_provider(dir: &std::path::Path, provider: Arc<dyn ark_model::Provider>) -> App {
    let ark = Ark::builder()
        .store_root(dir)
        .tool(Arc::new(Notes))
        .tool(Arc::new(Writer))
        .profile(
            AgentProfile::builder()
                .core_actions(["notes.read", "writer.write"])
                .build(),
        )
        .provider(provider)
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

async fn resource_call(
    client: &Client,
    kind: &str,
    operation: &str,
    id: &str,
    input: Value,
) -> anyhow::Result<Value> {
    let location = client.call("summary", json!({})).await?["location"].clone();
    client
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": kind, "id": id },
                "operation": { "kind": operation, "input": input },
            }),
        )
        .await
}

/// A raw HTTP request and the whole response.
async fn raw(port: u16, req: String) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

fn rpc(host: &str, auth: &str, method: &str) -> String {
    let body = json!({ "method": method, "params": {} }).to_string();
    format!(
        "POST /rpc HTTP/1.1\r\nHost: {host}\r\n{auth}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[tokio::test]
async fn saved_tokens_admit_any_host_and_revoke_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let laptop = tokens.create("laptop").unwrap();
    let phone = tokens.create("phone").unwrap();
    let (_host, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    assert!(served.token.is_empty() && !served.url.contains("token"));
    let port = served.port;

    // A proxy passes its own name: accepted, with a token.
    let host = "ark.example.com";
    let health = raw(
        port,
        format!("GET /health HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    )
    .await;
    assert!(health.starts_with("HTTP/1.1 200") && health.contains(r#""ok":true"#));
    let page = raw(port, format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n")).await;
    assert!(
        page.starts_with("HTTP/1.1 200"),
        "the page itself is public"
    );
    let none = raw(port, rpc(host, "", "hello")).await;
    assert!(none.starts_with("HTTP/1.1 401"));
    let wrong = raw(
        port,
        rpc(host, "Authorization: Bearer ark_wrong\r\n", "hello"),
    )
    .await;
    assert!(wrong.starts_with("HTTP/1.1 401"));
    let ok = raw(
        port,
        rpc(
            host,
            &format!("Authorization: Bearer {laptop}\r\n"),
            "hello",
        ),
    )
    .await;
    assert!(ok.contains(r#""ok":true"#), "{ok}");
    let events = raw(
        port,
        format!("GET /events?token=ark_wrong HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    )
    .await;
    assert!(events.starts_with("HTTP/1.1 401"));

    // Revoking one token shuts it out without a restart; the other still works.
    assert!(tokens.revoke("laptop").unwrap());
    let revoked = raw(
        port,
        rpc(host, &format!("x-ark-token: {laptop}\r\n"), "hello"),
    )
    .await;
    assert!(revoked.starts_with("HTTP/1.1 401"));
    let still = raw(
        port,
        rpc(host, &format!("x-ark-token: {phone}\r\n"), "hello"),
    )
    .await;
    assert!(still.contains(r#""ok":true"#));
}

/// A POST with a JSON body, from a page at `origin` (or none).
fn post(path: &str, host: &str, origin: Option<&str>, extra: &str, body: &str) -> String {
    let origin = origin
        .map(|o| format!("Origin: {o}\r\n"))
        .unwrap_or_default();
    format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\n{origin}{extra}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// The value a response sets for `name`, and the rest of that header line.
fn set_cookie<'a>(resp: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    resp.lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .and_then(|c| c.strip_prefix(name)?.strip_prefix('='))
        .and_then(|c| c.split_once(';'))
}

#[tokio::test]
async fn a_one_time_link_becomes_a_session_cookie_the_page_never_sees() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let hour = Duration::from_secs(3600);
    let (_host, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .entry("https://account.example.com/open")
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let port = served.port;
    let host = "ws-1.example.dev";
    let me = "https://ws-1.example.dev";

    // Out: the page learns where to go, and every answer carries the page's policy.
    let out = raw(
        port,
        format!("GET /session HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    )
    .await;
    assert!(out.contains(r#""signed_in":false"#), "{out}");
    assert!(out.contains(r#""entry":"https://account.example.com/open""#));
    let page = raw(port, format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n")).await;
    for h in [
        "Content-Security-Policy: default-src 'self'; script-src 'self';",
        "frame-ancestors 'none'",
        "Referrer-Policy: no-referrer",
        "X-Content-Type-Options: nosniff",
    ] {
        assert!(page.contains(h), "page lacks {h}");
    }

    // A link from another page is refused; from this page it becomes an HttpOnly cookie, once.
    let code = tokens
        .link("Chrome on Mac", Duration::from_secs(60), hour)
        .unwrap();
    let body = json!({ "code": code }).to_string();
    let elsewhere = raw(
        port,
        post("/session", host, Some("https://evil.example"), "", &body),
    )
    .await;
    assert!(elsewhere.starts_with("HTTP/1.1 403"), "{elsewhere}");
    let inside = raw(port, post("/session", host, Some(me), "", &body)).await;
    assert!(inside.starts_with("HTTP/1.1 200"), "{inside}");
    let (session, attrs) = set_cookie(&inside, "__Host-ark-session").expect("a cookie");
    assert!(session.starts_with("arks_"));
    for a in ["Path=/", "HttpOnly", "SameSite=Strict", "Secure"] {
        assert!(
            attrs.contains(a) || inside.contains(&format!("; {a}")),
            "cookie lacks {a}"
        );
    }
    assert!(
        !inside.split("\r\n\r\n").nth(1).unwrap().contains(session),
        "not in the body"
    );
    let again = raw(port, post("/session", host, Some(me), "", &body)).await;
    assert!(
        again.starts_with("HTTP/1.1 401") && again.contains(r#""entry""#),
        "once"
    );

    // The cookie reads and changes from this page; a change from another page is refused.
    let cookie = format!("Cookie: theme=dark; __Host-ark-session={session}\r\n");
    let rpc_body = json!({ "method": "hello", "params": {} }).to_string();
    let ok = raw(port, post("/rpc", host, Some(me), &cookie, &rpc_body)).await;
    assert!(ok.contains(r#""ok":true"#), "{ok}");
    let csrf = raw(
        port,
        post(
            "/rpc",
            host,
            Some("https://evil.example"),
            &cookie,
            &rpc_body,
        ),
    )
    .await;
    assert!(csrf.starts_with("HTTP/1.1 403"), "{csrf}");
    let blind = raw(port, post("/rpc", host, None, &cookie, &rpc_body)).await;
    assert!(
        blind.starts_with("HTTP/1.1 403"),
        "no Origin, no Sec-Fetch-Site: refused"
    );
    let same = raw(
        port,
        post(
            "/rpc",
            host,
            None,
            &format!("{cookie}Sec-Fetch-Site: same-origin\r\n"),
            &rpc_body,
        ),
    )
    .await;
    assert!(same.contains(r#""ok":true"#));
    let state = raw(
        port,
        format!("GET /session HTTP/1.1\r\nHost: {host}\r\n{cookie}\r\n"),
    )
    .await;
    assert!(state.contains(r#""signed_in":true"#));

    // Signing out ends this session only; revoking the name ends the rest.
    let other = tokens
        .redeem(
            &tokens
                .link("Chrome on Mac", Duration::from_secs(60), hour)
                .unwrap(),
        )
        .unwrap()
        .unwrap();
    let del = raw(port, format!("DELETE /session HTTP/1.1\r\nHost: {host}\r\nOrigin: {me}\r\n{cookie}Content-Length: 0\r\n\r\n")).await;
    assert!(del.starts_with("HTTP/1.1 200"));
    assert_eq!(
        set_cookie(&del, "__Host-ark-session").map(|c| c.0),
        Some("")
    );
    let after = raw(port, post("/rpc", host, Some(me), &cookie, &rpc_body)).await;
    assert!(after.starts_with("HTTP/1.1 401"));
    assert_eq!(tokens.check(&other.token).as_deref(), Some("Chrome on Mac"));
    tokens.revoke("Chrome on Mac").unwrap();
    let revoked = raw(
        port,
        post(
            "/rpc",
            host,
            Some(me),
            &format!("Cookie: __Host-ark-session={}\r\n", other.token),
            &rpc_body,
        ),
    )
    .await;
    assert!(revoked.starts_with("HTTP/1.1 401"));

    // On a loopback address the cookie is named for the port and works over plain HTTP.
    let local = format!("127.0.0.1:{port}");
    let code = tokens
        .link("Firefox", Duration::from_secs(60), hour)
        .unwrap();
    let body = json!({ "code": code }).to_string();
    let inside = raw(
        port,
        post(
            "/session",
            &local,
            Some(&format!("http://{local}")),
            "",
            &body,
        ),
    )
    .await;
    let (_, attrs) = set_cookie(&inside, &format!("ark-session-{port}")).expect("a port cookie");
    assert!(!attrs.contains("Secure") && !inside.contains("; Secure"));
}

#[tokio::test]
async fn the_one_time_token_still_answers_only_the_loopback_host() {
    let dir = tempfile::tempdir().unwrap();
    let (_host, served) = ArkUi::new(app(dir.path()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let auth = format!("x-ark-token: {}\r\n", served.token);
    let proxied = raw(served.port, rpc("ark.example.com", &auth, "hello")).await;
    assert!(proxied.starts_with("HTTP/1.1 421"));
}

#[tokio::test]
async fn a_client_runs_a_task_that_finishes_with_no_client_connected() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let token = tokens.create("script").unwrap();
    let (_host, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", served.port);

    let refused = Client::new(&url, "ark_wrong").hello().await.unwrap_err();
    assert!(format!("{refused}").contains("refused the access token"));

    let client = Client::new(&url, &token);
    let hello = client.hello().await.unwrap();
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"));
    resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({ "spec": { "name": "reader", "role": "reads the notes", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    let r = resource_call(
        &client,
        "project",
        "submit_task",
        "",
        json!({ "agent": "reader", "task": { "objective": "read the notes" } }),
    )
    .await
    .unwrap();
    let task = r["task"].as_str().unwrap().to_string();
    // Nobody listens to events: the task runs in the runtime on its own. A new client (a
    // window opened later) reads its result.
    drop(client);
    let later = Client::new(&url, &token);
    let mut state = Value::Null;
    for _ in 0..100 {
        let t = resource_call(&later, "project", "task", "", json!({ "task": task }))
            .await
            .unwrap();
        state = t["task"]["state"].clone();
        if state == "done" {
            assert_eq!(t["task"]["result"], "Read.");
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the task did not finish: {state}");
}

#[tokio::test]
async fn a_folder_sent_from_another_computer_becomes_a_project_there() {
    use ark_ui::remote::{send_folder, Folder};

    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let token = tokens.create("laptop").unwrap();
    let (_host, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &token);

    // The folder on this computer: nested files, one larger than a part, an empty one, and a
    // link, which is not sent.
    let local = tempfile::tempdir().unwrap();
    let l = local.path();
    std::fs::create_dir_all(l.join("chapters/draft")).unwrap();
    std::fs::write(l.join("notes.md"), "# Notes\n").unwrap();
    std::fs::write(l.join("chapters/draft/one.md"), "It was a dark night.").unwrap();
    let big: Vec<u8> = (0..2_500_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(l.join("chapters/cover.bin"), &big).unwrap();
    std::fs::write(l.join("empty.txt"), "").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", l.join("outside")).unwrap();
    let folder = Folder::read(l).unwrap();
    assert_eq!(folder.files(), 4);
    #[cfg(unix)]
    assert_eq!(folder.skipped(), 1);
    assert_eq!(folder.bytes(), 2_500_000 + 8 + 20);

    // Stopped halfway: no project, nothing left.
    let before = client.call("projects", json!({})).await.unwrap();
    let mut calls = 0;
    let stopped = send_folder(&client, &folder, "novel", |_| {
        calls += 1;
        calls < 2
    })
    .await;
    assert!(stopped.is_err());
    assert_eq!(client.call("projects", json!({})).await.unwrap(), before);
    let uploads = dir.path().join("uploads");
    assert_eq!(std::fs::read_dir(&uploads).unwrap().count(), 0);

    let mut last = Default::default();
    let p = send_folder(&client, &folder, "novel", |s| {
        last = s;
        true
    })
    .await
    .unwrap();
    assert_eq!(p["name"], "novel");
    assert_eq!((last.files, last.bytes), (4, folder.bytes()));
    let id = p["id"].as_str().unwrap();
    client
        .call("open_project", json!({ "id": id }))
        .await
        .unwrap();
    let read = resource_call(
        &client,
        "file",
        "file_read",
        "chapters/draft/one.md",
        json!({ "path": "chapters/draft/one.md" }),
    )
    .await
    .unwrap();
    assert_eq!(read["text"], "It was a dark night.");
    let root = resource_call(&client, "file", "files", "", json!({ "path": "" }))
        .await
        .unwrap();
    let names: Vec<&str> = root["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["chapters", "empty.txt", "notes.md"]);
    let folder_there = std::path::PathBuf::from(root["root"].as_str().unwrap());
    assert_eq!(
        std::fs::read(folder_there.join("chapters/cover.bin")).unwrap(),
        big
    );

    // The same name again is a second project.
    let again = send_folder(&client, &folder, "novel", |_| true)
        .await
        .unwrap();
    assert_eq!(again["name"], "novel 2");

    // A path out of the upload's folder is refused.
    let out = client
        .call(
            "upload_project_parts",
            json!({ "upload": "abcdef123456", "parts": [{ "path": "../../access.json", "data": "", "offset": 0 }] }),
        )
        .await
        .unwrap_err();
    assert!(format!("{out}").contains("outside"), "{out}");

    // An empty folder is a project too; a folder over a limit is not read to the end.
    let empty = tempfile::tempdir().unwrap();
    let e = send_folder(
        &client,
        &Folder::read(empty.path()).unwrap(),
        "blank",
        |_| true,
    )
    .await
    .unwrap();
    assert_eq!(e["name"], "blank");
    assert!(Folder::read_at_most(l, 3, u64::MAX).unwrap().is_none());
    assert!(Folder::read_at_most(l, 10, 1000).unwrap().is_none());
    assert_eq!(
        Folder::read_at_most(l, 4, u64::MAX)
            .unwrap()
            .unwrap()
            .files(),
        4
    );

    // Asking again for a finished upload's project (its answer was lost) answers the same.
    client
        .call(
            "upload_project_parts",
            json!({ "upload": "again12345", "parts": [] }),
        )
        .await
        .unwrap();
    let first = client
        .call(
            "upload_project_finish",
            json!({ "upload": "again12345", "name": "twice" }),
        )
        .await
        .unwrap();
    let second = client
        .call(
            "upload_project_finish",
            json!({ "upload": "again12345", "name": "twice" }),
        )
        .await
        .unwrap();
    assert_eq!(first, second);
}

#[tokio::test]
async fn a_revoked_session_stops_receiving_events_on_a_stream_it_already_had() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let script = tokens.create("script").unwrap();
    let (_host, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let port = served.port;
    let host = "ws-1.example.dev";
    let s = tokens
        .redeem(
            &tokens
                .link(
                    "Chrome on Mac",
                    Duration::from_secs(60),
                    Duration::from_secs(3600),
                )
                .unwrap(),
        )
        .unwrap()
        .unwrap();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream
        .write_all(
            format!(
                "GET /events HTTP/1.1\r\nHost: {host}\r\nCookie: __Host-ark-session={}\r\n\r\n",
                s.token
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));

    // Signed out elsewhere; then something happens in the runtime.
    tokens.revoke("Chrome on Mac").unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let client = Client::new(&format!("http://127.0.0.1:{port}"), &script);
    resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({ "spec": { "name": "reader", "role": "reads the notes", "tools": ["notes.*"] } }),
    )
    .await
    .unwrap();
    resource_call(
        &client,
        "project",
        "submit_task",
        "",
        json!({ "agent": "reader", "task": { "objective": "read the notes" } }),
    )
    .await
    .unwrap();
    let mut got = String::new();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let n = stream.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                return;
            }
            got.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    })
    .await;
    assert!(closed.is_ok(), "the stream stayed open after the revoke");
    assert!(
        !got.contains("data:"),
        "an event reached a revoked session: {got}"
    );
}

/// A device with no link (a phone's Home Screen app) signs in with a code a signed-in one made,
/// for 90 days; the manifest names the app; a device added for notifications is tied to the
/// session that added it, and ends with it (ADR 0047).
#[tokio::test]
async fn a_typed_code_signs_a_phone_in_and_its_notifications_end_with_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let laptop = tokens.create("laptop").unwrap();
    let (host_, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .accent("#b0418f")
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let port = served.port;
    let host = "ark.example.dev";
    let me = "https://ark.example.dev";

    // Signed out, the page learns a code signs in here, and how the app looks.
    let out = raw(
        port,
        format!("GET /session HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    )
    .await;
    assert!(
        out.contains(r#""pairing":true"#) && out.contains(r##""accent":"#b0418f""##),
        "{out}"
    );
    let manifest = raw(
        port,
        format!("GET /manifest.webmanifest HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    )
    .await;
    assert!(
        manifest.contains("Content-Type: application/manifest+json"),
        "{manifest}"
    );
    assert!(
        manifest.contains(r#""name":"Test""#) && manifest.contains(r#""display":"standalone""#)
    );
    let sw = raw(port, format!("GET /sw.js HTTP/1.1\r\nHost: {host}\r\n\r\n")).await;
    assert!(
        sw.starts_with("HTTP/1.1 200") && sw.contains("showNotification"),
        "the worker is public"
    );

    // Only a signed-in device makes a code.
    let none = raw(port, post("/pair", host, Some(me), "", "{}")).await;
    assert!(none.starts_with("HTTP/1.1 401"), "{none}");
    let auth = format!("Authorization: Bearer {laptop}\r\n");
    let made = raw(port, post("/pair", host, Some(me), &auth, "{}")).await;
    assert!(made.starts_with("HTTP/1.1 200"), "{made}");
    let made: Value = serde_json::from_str(made.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let code = made["code"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .replace('-', " ");

    // Typed on the phone: a session for 90 days, in a cookie.
    let body = json!({ "code": code, "name": "Phone Safari" }).to_string();
    let signed = raw(port, post("/session", host, Some(me), "", &body)).await;
    assert!(signed.starts_with("HTTP/1.1 200"), "{signed}");
    let (session, attrs) = set_cookie(&signed, "__Host-ark-session").expect("a cookie");
    let age: u64 = attrs
        .split("Max-Age=")
        .nth(1)
        .and_then(|a| a.split(';').next())
        .and_then(|a| a.trim().parse().ok())
        .unwrap_or_else(|| panic!("{attrs}"));
    assert!(age > 89 * 24 * 3600, "{age}");
    assert_eq!(
        tokens.check(session).as_deref(),
        Some("laptop › Phone Safari"),
        "named under who made the code"
    );

    // The phone asks for notifications: tied to its session, whatever the page says.
    let cookie = format!("Cookie: __Host-ark-session={session}\r\n");
    let add = json!({ "method": "push_add", "params": {
        "subscription": { "endpoint": "https://web.push.apple.com/abc", "keys": { "p256dh": "BCVx", "auth": "BTBZ" } },
        "name": "Phone Safari", "_by": "laptop" } })
    .to_string();
    let added = raw(port, post("/rpc", host, Some(me), &cookie, &add)).await;
    assert!(added.contains(r#""ok":true"#), "{added}");
    let listed = host_.call("push_devices", json!({})).await.unwrap();
    assert_eq!(listed[0]["name"], "Phone Safari");
    let record = ark_ui::push::Device::id("https://web.push.apple.com/abc");
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let d = ark
        .engine()
        .store
        .get_record(ark_ui::push::DEVICE, &record)
        .unwrap()
        .unwrap();
    assert_eq!(
        d["by"], "laptop › Phone Safari",
        "the server names who asked"
    );
    assert_eq!(d["origin"], me);

    // Settings › Devices lists it; Sign out ends its session and its notifications.
    let signed_in = host_.call("devices_signed_in", json!({})).await.unwrap();
    assert_eq!(signed_in[0]["device"], "Phone Safari");
    assert_eq!(signed_in[0]["notified"], true);
    host_
        .call(
            "device_sign_out",
            json!({ "name": "laptop › Phone Safari" }),
        )
        .await
        .unwrap();
    assert!(tokens.check(session).is_none());
    assert_eq!(
        host_.call("push_devices", json!({})).await.unwrap(),
        json!([])
    );

    // A device paired by another one goes when that one is revoked.
    let made = raw(port, post("/pair", host, Some(me), &auth, "{}")).await;
    let made: Value = serde_json::from_str(made.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let s = tokens
        .redeem_as(made["code"].as_str().unwrap(), "Tablet Chrome")
        .unwrap()
        .unwrap();
    assert!(tokens.revoke("laptop").unwrap());
    assert!(
        tokens.check(&s.token).is_none(),
        "signed out with what paired it"
    );
}

#[tokio::test]
async fn native_creation_is_route_qualified_idempotent_and_does_not_change_desktop_selection() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    let before = client.call("hello", json!({})).await.unwrap();
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let address = format!("127.0.0.1:{}", served.port);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n");
    let response = raw(served.port, get("/client/v1/hello")).await;
    let hello: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(hello["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("project.create")));
    let mutation = |counter: u64, operation: &str, target: &str, input: Value| {
        json!({
        "epoch": hello["mutationEpoch"], "counter": counter.to_string(), "operation": operation, "target": target,
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())), "input": input,
    }).to_string()
    };
    let first: u64 = hello["nextMutationCounter"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let create = mutation(first, "project.create", "", json!({"name":"Phone project"}));
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &create),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let receipt: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(receipt["status"], "completed");
    let project = receipt["resourceId"].as_str().unwrap();
    let replay = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &create),
    )
    .await;
    let replay: Value = serde_json::from_str(replay.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(receipt, replay);
    let create_agent = mutation(
        first + 1,
        "agent.create",
        project,
        json!({"name":"editor", "role":"Edits reports"}),
    );
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &create_agent),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let receipt: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(receipt["status"], "completed", "{receipt}");
    assert_eq!(receipt["resourceId"], format!("agent:{project}:editor"));
    let response = raw(
        served.port,
        get(&format!("/client/v1/chats/agent:{project}:editor")),
    )
    .await;
    let conversation: Value =
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(conversation["chat"]["agent"]["role"], "Edits reports");
    assert_eq!(conversation["chat"]["agent"]["schedules"], json!([]));
    let store = ark_store::Store::open(dir.path()).unwrap();
    assert!(store.list_records("orch_task", None).unwrap().is_empty());
    let agents = store.list_records("orch_agent", Some(project)).unwrap();
    assert_eq!(agents.len(), 1);
    assert!(!agents[0]["creation_request"].is_null());
    assert_eq!(agents[0]["spec"]["allow_mutate"], true);
    assert_eq!(agents[0]["spec"]["delegates_to"], json!(["*"]));
    let after = client.call("hello", json!({})).await.unwrap();
    assert!(!before["summary"]["project"]["id"].is_null());
    assert_eq!(before["summary"]["project"], after["summary"]["project"]);
    assert_eq!(
        before["summary"]["session"]["id"],
        after["summary"]["session"]["id"]
    );
    let conflict = mutation(
        first + 2,
        "agent.create",
        project,
        json!({"name":"editor", "role":"Different agent"}),
    );
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &conflict),
    )
    .await;
    assert!(response.contains("refused"), "{response}");
    assert_eq!(
        store.list_records("orch_agent", Some(project)).unwrap()[0]["spec"]["role"],
        "Edits reports"
    );
    // Simulate publication surviving a crash before the receipt was committed.
    let template = store
        .list_records("client_mutation", None)
        .unwrap()
        .remove(0);
    let device = template["device"].as_str().unwrap();
    let pending = mutation(
        first + 3,
        "chat.model",
        &format!("agent:{project}:editor"),
        json!({"model":{"spec":"retired:gone"}}),
    );
    let request: Value = serde_json::from_str(&pending).unwrap();
    let key = format!(
        "{device}:{}:{}",
        hello["mutationEpoch"].as_str().unwrap(),
        first + 3
    );
    let mut journal = request.clone();
    journal["device"] = json!(device);
    journal["receipt"] = json!({"id":"interrupted-model-change","acceptedAt":"2026-10-31T00:00:00Z","display":"Accepted","status":"accepted"});
    let effect = json!({"project":project,"agent":"editor","model":"retired:gone"});
    let mut published = store
        .list_records("orch_agent", Some(project))
        .unwrap()
        .remove(0);
    published["spec"]["model"] = json!("retired:gone");
    published["spec"]["role"] = json!("Newer Desktop edit");
    store
        .put_records(&[
            (
                "orch_agent",
                &format!("{project}/editor"),
                project,
                &published,
            ),
            ("orch_model_change", &key, project, &effect),
            ("client_mutation", &key, device, &journal),
            (
                "client_mutation_highwater",
                &format!("{device}:{}", hello["mutationEpoch"].as_str().unwrap()),
                device,
                &json!({"counter":(first + 3).to_string()}),
            ),
        ])
        .unwrap();
    let (restarted_host, _) = ArkUi::new(app(dir.path())).open().await.unwrap();
    let restarted = ClientListener::new(tokens)
        .serve(restarted_host, "127.0.0.1:0")
        .await
        .unwrap();
    let response = raw(
        restarted.port,
        post(
            "/client/v1/mutations",
            &format!("127.0.0.1:{}", restarted.port),
            None,
            &auth,
            &create_agent,
        ),
    )
    .await;
    let replay: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(replay, receipt);
    assert_eq!(
        store
            .list_records("orch_agent", Some(project))
            .unwrap()
            .len(),
        1
    );
    let response = raw(
        restarted.port,
        post(
            "/client/v1/mutations",
            &format!("127.0.0.1:{}", restarted.port),
            None,
            &auth,
            &pending,
        ),
    )
    .await;
    let model_replay: Value =
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(model_replay["status"], "completed", "{response}");
    let preserved = store
        .list_records("orch_agent", Some(project))
        .unwrap()
        .remove(0);
    assert_eq!(preserved["spec"]["role"], "Newer Desktop edit");
    assert_eq!(preserved["spec"]["model"], "retired:gone");
    let mut former_top_level = store
        .get_project(&ProjectId(project.into()))
        .unwrap()
        .unwrap();
    former_top_level.parent = Some(ProjectId("no-longer-top-level".into()));
    store.put_project(&former_top_level).unwrap();
    let response = raw(
        restarted.port,
        post(
            "/client/v1/mutations",
            &format!("127.0.0.1:{}", restarted.port),
            None,
            &auth,
            &create_agent,
        ),
    )
    .await;
    let replay: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(replay, receipt);
}

#[tokio::test]
async fn external_agent_summaries_keep_display_metadata_separate_from_identity() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    let created = resource_call(&client, "project", "create_agent", "", json!({
        "request_id":"composer-first", "spec":{"name":"chat-stable","title":"Launch review","description":"Reviews practical plans","tools":["notes.*"]}
    })).await.unwrap();
    resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"legacy","role":"Reads notes"}}),
    )
    .await
    .unwrap();
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: runtime.example\r\n{auth}\r\n");
    let parse = |response: String| -> Value {
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap()
    };
    let list = parse(raw(served.port, get("/client/v1/chats")).await);
    let rows = list["chats"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row["agent"]["name"] == "chat-stable")
        .unwrap();
    assert_eq!(row["title"], "Launch review");
    assert_eq!(row["preview"], "Reviews practical plans");
    assert_eq!(row["participants"], json!(["chat-stable"]));
    assert_eq!(row["agent"]["role"], "");
    let legacy = rows
        .iter()
        .find(|row| row["agent"]["name"] == "legacy")
        .unwrap();
    assert_eq!(legacy["title"], "legacy");
    assert_eq!(legacy["preview"], "Reads notes");
    let id = row["id"].as_str().unwrap().to_string();
    let snapshot = parse(raw(served.port, get(&format!("/client/v1/chats/{id}"))).await);
    assert_eq!(snapshot["chat"]["title"], "Launch review");
    let task = resource_call(
        &client,
        "project",
        "submit_task",
        "",
        json!({"agent":"chat-stable","task":{"objective":"Read the plan"}}),
    )
    .await
    .unwrap();
    let mut spec = created["spec"].clone();
    spec["title"] = json!("Launch reviewer");
    spec["description"] = json!("Updated description");
    let renamed = resource_call(&client, "project", "spawn_agent", "", json!({"spec":spec}))
        .await
        .unwrap();
    assert_eq!(renamed["scope"], created["scope"]);
    let snapshot = parse(raw(served.port, get(&format!("/client/v1/chats/{id}"))).await);
    assert_eq!(snapshot["chat"]["id"], id);
    assert_eq!(snapshot["chat"]["title"], "Launch reviewer");
    assert_eq!(snapshot["chat"]["preview"], "Updated description");
    assert_eq!(snapshot["chat"]["agent"]["name"], "chat-stable");
    let store = ark_store::Store::open(dir.path()).unwrap();
    let task_id = task["task"].as_str().unwrap();
    assert_eq!(
        store.get_record("orch_task", task_id).unwrap().unwrap()["owner"],
        "chat-stable"
    );
    let mut session = None;
    for _ in 0..100 {
        let agents = resource_call(&client, "project", "agents", "", json!({}))
            .await
            .unwrap();
        session = agents
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["name"] == "chat-stable")
            .unwrap()["session"]
            .as_str()
            .map(str::to_string);
        if session.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let session = session.expect("agent opened its conversation");
    let alias = parse(raw(served.port, get(&format!("/client/v1/chats/{session}"))).await);
    assert_eq!(alias["chat"]["id"], session);
    assert_eq!(alias["chat"]["title"], "Launch reviewer");
    assert_eq!(alias["chat"]["agent"]["name"], "chat-stable");
}

#[tokio::test]
async fn native_work_followups_keep_the_assigned_agent_and_retry_one_durable_effect() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let provider = Arc::new(MockProvider::new(
        "m",
        vec![
            Completion {
                content: "Initial result".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            },
            // The person's assigned work: a one-line first reply is sent back once (ADR 0127).
            Completion {
                content: "Initial result".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            },
            Completion {
                content: "Followup result".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            },
        ],
    ));
    let (_host, served) = ArkUi::new(app_with_provider(dir.path(), provider.clone()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let owner = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    resource_call(
        &owner,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"researcher","role":"Research","tools":["notes.read"]}}),
    )
    .await
    .unwrap();
    let admitted = resource_call(&owner, "project", "work_admit", "", json!({"request_id":"initial-agent-work","target":{"kind":"agent","name":"researcher"},"task":{"objective":"Initial agent work"}})).await.unwrap();
    resource_call(
        &owner,
        "project",
        "work_execute",
        "",
        json!({"receipt":admitted["id"]}),
    )
    .await
    .unwrap();
    let store = ark_store::Store::open(dir.path()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if store
                .get_record("orch_task", admitted["task"].as_str().unwrap())
                .unwrap()
                .unwrap()["state"]
                == "done"
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let client = ark_os::http::builder().no_proxy().build().unwrap();
    let base = format!("http://127.0.0.1:{}/client/v1", served.port);
    let hello: Value = client
        .get(format!("{base}/hello"))
        .bearer_auth(&phone.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let input = json!({"body":"Continue this assigned work","attachmentIds":[]});
    let mutation = json!({"epoch":hello["mutationEpoch"],"counter":"1","operation":"chat.send","target":admitted["conversation"],"inputDigest":format!("{:x}",Sha256::digest(serde_json::to_vec(&input).unwrap())),"input":input});
    let send = || {
        client
            .post(format!("{base}/mutations"))
            .bearer_auth(&phone.token)
            .json(&mutation)
            .send()
    };
    let (first, replay) = tokio::join!(send(), send());
    let first = first.unwrap();
    let status = first.status();
    let first = first.text().await.unwrap();
    assert_eq!(status, reqwest::StatusCode::OK, "{first}");
    let replay = replay.unwrap();
    assert_eq!(replay.status(), reqwest::StatusCode::OK);
    let replay = replay.text().await.unwrap();
    assert_eq!(first, replay);
    let mut tasks = Vec::new();
    for _ in 0..100 {
        tasks = store
            .list_records("orch_task", None)
            .unwrap()
            .into_iter()
            .filter(|task| task["item"] == admitted["work"])
            .collect();
        if tasks.len() == 2 && tasks.iter().all(|task| task["state"] == "done") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        tasks.len(),
        2,
        "the native followup must create one more task for the same work: {first}"
    );
    assert!(tasks.iter().all(|task| task["owner"] == "researcher"));
    assert!(tasks
        .iter()
        .all(|task| task["conversation"] == admitted["conversation"]));
    assert!(first.contains("completed"), "{first}");
    assert_eq!(provider.calls.lock().unwrap().len(), 3);
    resource_call(
        &owner,
        "project",
        "terminate_agent",
        "",
        json!({"agent":"researcher"}),
    )
    .await
    .unwrap();
    let device = format!("{:x}", Sha256::digest(phone.token.as_bytes()));
    let record_id = format!("{device}:{}:1", hello["mutationEpoch"].as_str().unwrap());
    let mut pending = store
        .get_record("client_mutation", &record_id)
        .unwrap()
        .unwrap();
    pending["receipt"]["status"] = json!("accepted");
    pending.as_object_mut().unwrap().remove("effect");
    store
        .put_record("client_mutation", &record_id, &device, &pending)
        .unwrap();
    let restarted_provider = Arc::new(MockProvider::new("m", vec![]));
    let (restarted, _) = ArkUi::new(app_with_provider(dir.path(), restarted_provider.clone()))
        .open()
        .await
        .unwrap();
    let listener = ClientListener::new(tokens)
        .serve(restarted, "127.0.0.1:0")
        .await
        .unwrap();
    let replay = client
        .post(format!(
            "http://127.0.0.1:{}/client/v1/mutations",
            listener.port
        ))
        .bearer_auth(&phone.token)
        .json(&mutation)
        .send()
        .await
        .unwrap();
    let status = replay.status();
    let replay = replay.text().await.unwrap();
    assert_eq!(status, reqwest::StatusCode::OK, "{replay}");
    assert!(replay.contains("completed"), "{replay}");
    assert_eq!(store.list_records("orch_task", None).unwrap().len(), 2);
    assert_eq!(restarted_provider.calls.lock().unwrap().len(), 0);
    let mut retired_reply = mutation.clone();
    retired_reply["counter"] = json!("2");
    let refused = client
        .post(format!(
            "http://127.0.0.1:{}/client/v1/mutations",
            listener.port
        ))
        .bearer_auth(&phone.token)
        .json(&retired_reply)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), reqwest::StatusCode::OK);
    let refused: Value = refused.json().await.unwrap();
    assert_eq!(refused["status"], "no_longer_applicable");
    assert_eq!(
        store
            .list_records("orch_work_submission", None)
            .unwrap()
            .len(),
        2
    );
    let conversation = admitted["conversation"].as_str().unwrap();
    let original_header = store.get_session(conversation).unwrap().unwrap();
    owner
        .call("switch_project", json!({"name":"Other work project"}))
        .await
        .unwrap();
    let foreign_work = resource_call(&owner, "project", "work_admit", "", json!({"request_id":"foreign-work","target":{"kind":"general","model":null},"task":{"objective":"Other project's pending work"}})).await.unwrap();
    assert_ne!(foreign_work["project"], admitted["project"]);
    let mut corrupted = original_header.clone();
    corrupted["work_item"] = foreign_work["work"].clone();
    store
        .put_session(
            conversation,
            &ProjectId(original_header["project"].as_str().unwrap().into()),
            &corrupted,
        )
        .unwrap();
    let mut foreign = mutation.clone();
    foreign["counter"] = json!("3");
    let refused = client
        .post(format!(
            "http://127.0.0.1:{}/client/v1/mutations",
            listener.port
        ))
        .bearer_auth(&phone.token)
        .json(&foreign)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        store
            .list_records("orch_work_submission", None)
            .unwrap()
            .len(),
        3
    );
    store
        .put_session(
            conversation,
            &ProjectId(original_header["project"].as_str().unwrap().into()),
            &original_header,
        )
        .unwrap();
}

#[tokio::test]
async fn native_general_work_followups_keep_the_same_conversation_and_admission() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let provider = Arc::new(MockProvider::new(
        "m",
        vec![
            Completion {
                content: "First".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            },
            Completion {
                content: "Second".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            },
        ],
    ));
    let (_host, served) = ArkUi::new(app_with_provider(dir.path(), provider.clone()))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let owner = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    let receipt = resource_call(&owner,"project","work_admit","",json!({"request_id":"initial-general-work","target":{"kind":"general","model":null},"task":{"objective":"Initial general work"}})).await.unwrap();
    let client = ark_os::http::builder().no_proxy().build().unwrap();
    let base = format!("http://127.0.0.1:{}/client/v1", served.port);
    let hello: Value = client
        .get(format!("{base}/hello"))
        .bearer_auth(&phone.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let invalid_input = json!({"body":"Read art:deadbeef","attachmentIds":[]});
    let invalid = json!({"epoch":hello["mutationEpoch"],"counter":"1","operation":"chat.send","target":receipt["conversation"],"inputDigest":format!("{:x}",Sha256::digest(serde_json::to_vec(&invalid_input).unwrap())),"input":invalid_input});
    let rejected = client
        .post(format!("{base}/mutations"))
        .bearer_auth(&phone.token)
        .json(&invalid)
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), reqwest::StatusCode::OK);
    let rejected: Value = rejected.json().await.unwrap();
    assert_eq!(rejected["status"], "no_longer_applicable", "{rejected}");
    let input = json!({"body":"Follow up general work","attachmentIds":[]});
    let mutation = json!({"epoch":hello["mutationEpoch"],"counter":"2","operation":"chat.send","target":receipt["conversation"],"inputDigest":format!("{:x}",Sha256::digest(serde_json::to_vec(&input).unwrap())),"input":input});
    let pending = client
        .post(format!("{base}/mutations"))
        .bearer_auth(&phone.token)
        .json(&mutation)
        .send()
        .await
        .unwrap();
    assert_eq!(pending.status(), reqwest::StatusCode::OK);
    let pending: Value = pending.json().await.unwrap();
    assert_eq!(pending["status"], "accepted", "{pending}");
    let store = ark_store::Store::open(dir.path()).unwrap();
    assert_eq!(
        store
            .list_records("orch_work_submission", None)
            .unwrap()
            .len(),
        1
    );
    assert!(provider.calls.lock().unwrap().is_empty());
    let replay: Value = client
        .post(format!("{base}/mutations"))
        .bearer_auth(&phone.token)
        .json(&mutation)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(replay, pending);
    resource_call(
        &owner,
        "project",
        "work_execute",
        "",
        json!({"receipt":receipt["id"]}),
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let view = resource_call(
                &owner,
                "project",
                "work_get",
                "",
                json!({"work":receipt["work"]}),
            )
            .await
            .unwrap();
            if view["item"]["state"] == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let response = client
        .post(format!("{base}/mutations"))
        .bearer_auth(&phone.token)
        .json(&mutation)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let response: Value = response.json().await.unwrap();
    assert_eq!(status, reqwest::StatusCode::OK, "{response}");
    assert_eq!(response["status"], "completed", "{response}");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let view = resource_call(
                &owner,
                "project",
                "work_get",
                "",
                json!({"work":receipt["work"]}),
            )
            .await
            .unwrap();
            if view["item"]["state"] == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let admissions = store.list_records("orch_work_submission", None).unwrap();
    assert_eq!(admissions.len(), 2);
    assert!(admissions
        .iter()
        .all(|entry| entry["receipt"]["conversation"] == receipt["conversation"]));
    assert!(admissions
        .iter()
        .all(|entry| entry["receipt"]["work"] == receipt["work"]));
    assert_eq!(provider.calls.lock().unwrap().len(), 2);
    assert!(store.list_records("orch_agent", None).unwrap().is_empty());
}

struct Phone {
    port: u16,
    auth: String,
    hello: Value,
    next: std::sync::atomic::AtomicU64,
}

impl Phone {
    async fn open(port: u16, token: &str) -> Phone {
        let auth = format!("Authorization: Bearer {token}\r\n");
        let response = raw(
            port,
            format!("GET /client/v1/hello HTTP/1.1\r\nHost: runtime.example\r\n{auth}\r\n"),
        )
        .await;
        let hello: Value =
            serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let next = hello["nextMutationCounter"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        Phone {
            port,
            auth,
            hello,
            next: std::sync::atomic::AtomicU64::new(next),
        }
    }

    async fn get(&self, path: &str) -> (String, Value) {
        let response = raw(
            self.port,
            format!(
                "GET {path} HTTP/1.1\r\nHost: runtime.example\r\n{}\r\n",
                self.auth
            ),
        )
        .await;
        let status = response.lines().next().unwrap().to_string();
        let body = response.split("\r\n\r\n").nth(1).unwrap();
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    fn mutation(&self, operation: &str, target: &str, input: Value) -> String {
        let counter = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.mutation_numbered(counter, operation, target, input)
    }

    fn mutation_numbered(
        &self,
        counter: u64,
        operation: &str,
        target: &str,
        input: Value,
    ) -> String {
        json!({
            "epoch": self.hello["mutationEpoch"], "counter": counter.to_string(),
            "operation": operation, "target": target,
            "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())),
            "input": input,
        })
        .to_string()
    }

    async fn send(&self, body: &str) -> Value {
        let response = raw(
            self.port,
            post(
                "/client/v1/mutations",
                "runtime.example",
                None,
                &self.auth,
                body,
            ),
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap()
    }
}

#[tokio::test]
async fn the_phone_lists_agents_and_their_chats_starts_one_and_sends_into_it() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone_token = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"researcher","role":"Acquisition research","tools":["notes.*"]}}),
    )
    .await
    .unwrap();
    resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"coder","role":"Writes code","tools":["notes.*"]}}),
    )
    .await
    .unwrap();
    let store = ark_store::Store::open(dir.path()).unwrap();
    for (key, mut record) in store
        .list_records("orch_agent", None)
        .unwrap()
        .into_iter()
        .filter(|record| record["name"] == "coder")
        .map(|record| {
            (
                format!("{}/coder", record["project"].as_str().unwrap()),
                record,
            )
        })
        .collect::<Vec<_>>()
    {
        record["spec"]["model"] = json!("agent:coder");
        let project = record["project"].as_str().unwrap().to_string();
        store
            .put_record("orch_agent", &key, &project, &record)
            .unwrap();
    }
    let (_restarted, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let phone = Phone::open(served.port, &phone_token.token).await;
    assert_eq!(phone.hello["protocolMinor"], 19);
    let capabilities = phone.hello["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("agents.threads")));
    assert!(capabilities.contains(&json!("agents.conversations")));
    assert!(capabilities.contains(&json!("usage.read")));
    let (status, usage) = phone.get("/client/v1/usage").await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(usage["plans"], json!([]), "{usage}");
    assert!(usage["today"].is_i64(), "{usage}");

    let (status, agents) = phone.get("/client/v1/agents").await;
    assert!(status.contains("200"), "{status}");
    let row = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "researcher")
        .unwrap();
    for key in [
        "project",
        "project_name",
        "name",
        "title",
        "role",
        "state",
        "asking",
        "running",
        "updated_ms",
        "preview",
        "program",
    ] {
        assert!(row.get(key).is_some(), "missing {key}: {row}");
    }
    assert_eq!(row["role"], "Acquisition research");
    assert_eq!(row["program"], false);
    let project = row["project"].as_str().unwrap().to_string();
    let default_id = format!("agent:{project}:researcher");

    let (status, listed) = phone
        .get(&format!(
            "/client/v1/agents/{project}/researcher/conversations"
        ))
        .await;
    assert!(status.contains("200"), "{status}");
    let rows = listed["conversations"].as_array().unwrap();
    assert!(rows.is_empty(), "{listed}");
    let (status, missing) = phone
        .get(&format!("/client/v1/agents/{project}/nobody/conversations"))
        .await;
    assert!(status.contains("404"), "{status}");
    assert_eq!(missing["code"], "agent_missing");
    let (status, _) = phone
        .get(&format!("/client/v1/agents/{project}/a%2Fb/conversations"))
        .await;
    assert!(status.contains("404"), "{status}");

    let start = phone.mutation_numbered(
        phone.next.load(std::sync::atomic::Ordering::SeqCst),
        "agent.conversation.start",
        "",
        json!({"project": project, "agent": "researcher"}),
    );
    phone.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let receipt = phone.send(&start).await;
    assert_eq!(receipt["status"], "completed", "{receipt}");
    let thread = receipt["resourceId"].as_str().unwrap().to_string();
    assert_ne!(thread, default_id);
    assert_eq!(phone.send(&start).await, receipt);
    assert_eq!(
        store
            .list_records("client_mutation", None)
            .unwrap()
            .iter()
            .filter(|record| record["operation"] == "agent.conversation.start")
            .count(),
        1
    );

    let refused = phone
        .send(&phone.mutation(
            "agent.conversation.start",
            "",
            json!({"project": project, "agent": "coder"}),
        ))
        .await;
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(refused["resourceId"].is_null());
    let thread_send = phone
        .send(&phone.mutation("chat.send", &thread, json!({"body":"x","attachmentIds":[]})))
        .await;
    assert_eq!(thread_send["status"], "completed", "{thread_send}");

    let sent = phone
        .send(&phone.mutation(
            "chat.send",
            &default_id,
            json!({"body":"Default question.","attachmentIds":[]}),
        ))
        .await;
    assert_eq!(sent["status"], "completed", "{sent}");

    let tasks = store.list_records("orch_task", None).unwrap();
    let in_thread = tasks.iter().find(|task| task["objective"] == "x").unwrap();
    assert_eq!(in_thread["thread"], thread);
    let default_task = tasks
        .iter()
        .find(|task| task["objective"] == "Default question.")
        .unwrap();
    assert!(default_task["thread"].is_null());

    let mut chat = Value::Null;
    for _ in 0..200 {
        let (_, value) = phone.get(&format!("/client/v1/chats/{thread}")).await;
        chat = value;
        if chat["messages"].as_array().is_some_and(|m| m.len() == 2) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let bodies: Vec<_> = chat["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["body"].clone())
        .collect();
    assert_eq!(bodies.len(), 2, "{chat}");
    assert_eq!(bodies[0], "x");
    assert_eq!(chat["chat"]["id"], thread);
    let mut default_chat = Value::Null;
    for _ in 0..200 {
        let (_, value) = phone.get(&format!("/client/v1/chats/{default_id}")).await;
        default_chat = value;
        if default_chat["messages"]
            .as_array()
            .is_some_and(|m| m.len() == 2)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let default_bodies: Vec<_> = default_chat["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["body"].clone())
        .collect();
    assert_eq!(default_bodies[0], "Default question.");
    assert!(!default_bodies.contains(&json!("x")));

    let mut listed_thread = Value::Null;
    for _ in 0..200 {
        let (_, chats) = phone.get("/client/v1/chats").await;
        if let Some(found) = chats["chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == thread)
        {
            listed_thread = found.clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        listed_thread["agent"]["name"], "researcher",
        "{listed_thread}"
    );
    let (_, listed) = phone
        .get(&format!(
            "/client/v1/agents/{project}/researcher/conversations"
        ))
        .await;
    let rows = listed["conversations"].as_array().unwrap();
    let row = rows.iter().find(|row| row["id"] == thread).unwrap();
    assert_eq!(row["default"], false);
    assert_eq!(row["turns"], 1);
    for key in ["id", "title", "updated_at", "turns", "running", "asking"] {
        assert!(row.get(key).is_some(), "missing {key}: {row}");
    }
    assert!(rows.iter().any(|row| row["default"] == true));
}

struct PhoneRuntime {
    _first: (Arc<ark_ui::Host>, ark_ui::Served),
    _host: Arc<ark_ui::Host>,
    served: ark_ui::Served,
    phone: Phone,
    store: ark_store::Store,
    release: tokio::sync::watch::Sender<bool>,
    _dir: tempfile::TempDir,
}

impl PhoneRuntime {
    /// A runtime with `agents` (name, on an agent program) and a paired phone.
    async fn open(agents: &[(&str, bool)]) -> PhoneRuntime {
        PhoneRuntime::open_with(agents, false).await
    }

    /// `open`, with agents whose turns ask before they save (`asking`) or only read.
    async fn open_with(agents: &[(&str, bool)], asking: bool) -> PhoneRuntime {
        let (release, gate) = tokio::sync::watch::channel(false);
        let dir = tempfile::tempdir().unwrap();
        let tokens = Tokens::in_store(dir.path());
        let owner = tokens.create("Owner").unwrap();
        let phone_token = tokens
            .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
            .unwrap();
        let provider = || -> Arc<dyn ark_model::Provider> {
            Arc::new(BusyTurnGate {
                inner: if asking { saving_model() } else { model() },
                release: gate.clone(),
            })
        };
        let app = |dir: &std::path::Path| {
            if asking {
                app_asking(dir, provider())
            } else {
                app_with_provider(dir, provider())
            }
        };
        let first = ArkUi::new(app(dir.path()))
            .access(Access::Tokens(tokens.clone()))
            .serve_background("127.0.0.1:0")
            .await
            .unwrap();
        let client = Client::new(&format!("http://127.0.0.1:{}", first.1.port), &owner);
        for (name, _) in agents {
            resource_call(
                &client,
                "project",
                "spawn_agent",
                "",
                json!({"spec":{"name":name,"role":"Does work","tools":["notes.*","saver.*","writer.*"]}}),
            )
            .await
            .unwrap();
        }
        let store = ark_store::Store::open(dir.path()).unwrap();
        for (name, _) in agents.iter().filter(|(_, program)| *program) {
            let mut record = store
                .list_records("orch_agent", None)
                .unwrap()
                .into_iter()
                .find(|record| record["name"] == *name)
                .unwrap();
            let project = record["project"].as_str().unwrap().to_string();
            record["spec"]["model"] = json!(format!("agent:{name}"));
            store
                .put_record(
                    "orch_agent",
                    &format!("{project}/{name}"),
                    &project,
                    &record,
                )
                .unwrap();
        }
        let (host, served) = ArkUi::new(app(dir.path()))
            .access(Access::Tokens(tokens))
            .serve_background("127.0.0.1:0")
            .await
            .unwrap();
        let phone = Phone::open(served.port, &phone_token.token).await;
        PhoneRuntime {
            _first: first,
            _host: host,
            served,
            phone,
            store,
            release,
            _dir: dir,
        }
    }

    async fn agent(&self, name: &str) -> (String, String) {
        let (_, agents) = self.phone.get("/client/v1/agents").await;
        let project = agents["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()["project"]
            .as_str()
            .unwrap()
            .to_string();
        let id = format!("agent:{project}:{name}");
        (project, id)
    }

    async fn start_thread(&self, project: &str, agent: &str) -> String {
        let receipt = self
            .phone
            .send(&self.phone.mutation(
                "agent.conversation.start",
                "",
                json!({"project": project, "agent": agent}),
            ))
            .await;
        assert_eq!(receipt["status"], "completed", "{receipt}");
        receipt["resourceId"].as_str().unwrap().to_string()
    }

    async fn chat_send(&self, target: &str, body: &str) -> Value {
        self.phone
            .send(&self.phone.mutation(
                "chat.send",
                target,
                json!({"body": body, "attachmentIds": []}),
            ))
            .await
    }
}

#[tokio::test]
async fn a_thread_send_steers_the_task_running_in_it() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    let thread = runtime.start_thread(&project, "researcher").await;
    let first = runtime.chat_send(&thread, "Hello.").await;
    assert_eq!(first["status"], "completed", "{first}");
    let path = format!("/client/v1/agents/{project}/researcher/conversations");
    let mut turned = false;
    for _ in 0..200 {
        let (_, listed) = runtime.phone.get(&path).await;
        turned = listed["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == thread && row["turns"] == 1);
        if turned {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(turned, "the first turn never finished");
    let held = runtime.chat_send(&thread, "Hold this turn.").await;
    assert_eq!(held["status"], "completed", "{held}");
    let mut running = Value::Null;
    for _ in 0..200 {
        let (_, listed) = runtime.phone.get(&path).await;
        running = listed["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == thread)
            .map_or(Value::Null, |row| row["running"].clone());
        if !running.is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!running.is_null(), "the held task never started running");
    let tasks_before = runtime.store.list_records("orch_task", None).unwrap().len();
    assert_eq!(tasks_before, 2);

    let steered = runtime.chat_send(&thread, "Change course.").await;
    assert_eq!(steered["status"], "completed", "{steered}");
    let effects: Vec<Value> = runtime
        .store
        .list_records("client_mutation", None)
        .unwrap()
        .into_iter()
        .filter(|record| {
            record["operation"] == "chat.send" && record["effect"]["steered"] == thread
        })
        .collect();
    assert_eq!(effects.len(), 1, "{effects:?}");
    assert!(effects[0]["effect"]["task"].is_null());
    assert_eq!(
        runtime.store.list_records("orch_task", None).unwrap().len(),
        tasks_before
    );
    runtime.release.send(true).unwrap();
}

#[tokio::test]
async fn a_thread_send_for_a_program_agent_is_refused() {
    let runtime = PhoneRuntime::open(&[("researcher", false), ("coder", true)]).await;
    let (project, _) = runtime.agent("researcher").await;
    let thread = runtime.start_thread(&project, "researcher").await;
    let (coder_project, coder_id) = runtime.agent("coder").await;
    let coder_scope = runtime
        .store
        .list_records("orch_agent", None)
        .unwrap()
        .into_iter()
        .find(|record| record["name"] == "coder")
        .unwrap()["scope"]
        .as_str()
        .unwrap()
        .to_string();
    let mut session = runtime.store.get_session(&thread).unwrap().unwrap();
    session["project"] = json!(coder_scope);
    runtime
        .store
        .put_session(
            "coder-other-chat",
            &ark_sdk::prelude::ark_core::ProjectId(coder_scope),
            &session,
        )
        .unwrap();
    assert_eq!(coder_id, format!("agent:{coder_project}:coder"));
    let refused = runtime.chat_send("coder-other-chat", "Work on this.").await;
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(runtime
        .store
        .list_records("orch_task", None)
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn one_damaged_agent_does_not_fail_the_chat_list() {
    let runtime = PhoneRuntime::open(&[("researcher", false), ("writer", false)]).await;
    let (project, _) = runtime.agent("writer").await;
    let thread = runtime.start_thread(&project, "writer").await;
    runtime.release.send(true).unwrap();
    let sent = runtime.chat_send(&thread, "Hello.").await;
    assert_eq!(sent["status"], "completed", "{sent}");
    let path = format!("/client/v1/agents/{project}/writer/conversations");
    let mut turned = false;
    for _ in 0..200 {
        let (_, listed) = runtime.phone.get(&path).await;
        turned = listed["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == thread && row["turns"] == 1);
        if turned {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(turned, "the turn never finished");
    let mut record = runtime
        .store
        .list_records("orch_agent", None)
        .unwrap()
        .into_iter()
        .find(|record| record["name"] == "researcher")
        .unwrap();
    record["running"] = json!(["damaged-task"]);
    runtime
        .store
        .put_record(
            "orch_agent",
            &format!("{project}/researcher"),
            &project,
            &record,
        )
        .unwrap();
    runtime
        .store
        .put_record("orch_task", "damaged-task", &project, &json!({"junk": 1}))
        .unwrap();
    let (status, chats) = runtime.phone.get("/client/v1/chats").await;
    assert!(status.contains("200"), "{status}");
    let found = chats["chats"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == thread)
        .count();
    assert_eq!(found, 1);
}

#[tokio::test]
async fn the_phone_and_the_window_are_told_the_same_links_between_agents() {
    let runtime = PhoneRuntime::open(&[("scout", false)]).await;
    let (project, _) = runtime.agent("scout").await;
    let location = runtime._host.call("summary", json!({})).await.unwrap()["location"].clone();
    let call = async |kind: &str, input: Value| {
        let at = json!({ "location": location, "kind": "project", "id": "" });
        let operation = json!({ "kind": kind, "input": input });
        let params = json!({ "ref": at, "operation": operation });
        runtime._host.call("resource", params).await.unwrap()
    };
    let spec = json!({"name": "chief", "delegates_to": ["scout"]});
    call("spawn_agent", json!({ "spec": spec })).await;

    let may = json!(
        {"project": project, "from": "chief", "to": "scout", "may": true, "flow": "none"}
    );
    let (_, agents) = runtime.phone.get("/client/v1/agents").await;
    assert_eq!(agents["links"], json!([may]), "{agents}");
    let graph = call("graph", json!({})).await;
    assert_eq!(graph["links"], json!([may]), "{graph}");

    // A message one of them once wrote, as the store keeps it.
    let message = json!({"from": "scout", "to": "chief", "task": null, "at_ms": 1});
    runtime
        .store
        .put_record("orch_message", "1-a", &project, &message)
        .unwrap();
    let wrote = json!(
        {"project": project, "from": "scout", "to": "chief", "may": false, "flow": "past"}
    );
    let (_, agents) = runtime.phone.get("/client/v1/agents").await;
    assert_eq!(agents["links"], json!([may, wrote]), "{agents}");
}

#[tokio::test]
async fn the_agent_routes_need_a_credential_and_match_the_protocol_fixtures() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    for path in [
        "/client/v1/agents".to_string(),
        format!("/client/v1/agents/{project}/researcher/conversations"),
    ] {
        let response = raw(
            runtime.served.port,
            format!("GET {path} HTTP/1.1\r\nHost: runtime.example\r\n\r\n"),
        )
        .await;
        assert!(response.starts_with("HTTP/1.1 401"), "{response}");
    }
    let thread = runtime.start_thread(&project, "researcher").await;
    let sent = runtime.chat_send(&thread, "Hello.").await;
    assert_eq!(sent["status"], "completed", "{sent}");
    runtime.release.send(true).unwrap();

    let (_, agents) = runtime.phone.get("/client/v1/agents").await;
    let typed: ark_protocol::AgentsList = serde_json::from_value(agents.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), agents);
    let fixture: Value =
        serde_json::from_str(include_str!("../../ark-protocol/fixtures/v1/agents.json")).unwrap();
    assert_eq!(keys(&agents["agents"][0]), keys(&fixture["agents"][0]));

    let path = format!("/client/v1/agents/{project}/researcher/conversations");
    let mut listed = Value::Null;
    for _ in 0..200 {
        let (_, value) = runtime.phone.get(&path).await;
        listed = value;
        if listed["conversations"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == thread))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let typed: ark_protocol::AgentConversations = serde_json::from_value(listed.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), listed);
    let fixture: Value = serde_json::from_str(include_str!(
        "../../ark-protocol/fixtures/v1/agent_conversations.json"
    ))
    .unwrap();
    assert_eq!(
        keys(&listed["conversations"][0]),
        keys(&fixture["conversations"][0])
    );

    let (_, chats) = runtime.phone.get("/client/v1/chats").await;
    let ids: Vec<&Value> = chats["chats"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == thread)
        .collect();
    assert_eq!(ids.len(), 1, "{chats}");
}

fn keys(value: &Value) -> Vec<&String> {
    value.as_object().unwrap().keys().collect()
}

#[tokio::test]
async fn a_deleted_agent_and_its_chats_leave_the_phone() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("Owner").unwrap();
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let client = Client::new(&format!("http://127.0.0.1:{}", served.port), &owner);
    resource_call(
        &client,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout","title":"Scout"}}),
    )
    .await
    .unwrap();
    resource_call(
        &client,
        "project",
        "agent_conversation_start",
        "",
        json!({"agent":"scout"}),
    )
    .await
    .unwrap();
    let project = client.call("summary", json!({})).await.unwrap()["location"]["project"]
        .as_str()
        .unwrap()
        .to_string();
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: runtime.example\r\n{auth}\r\n");
    let scouts = |body: &str| body.matches("\"scout\"").count();
    let body = |response: String| response.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    let chats = body(raw(served.port, get("/client/v1/chats")).await);
    assert!(
        scouts(&chats) >= 2,
        "the agent and its second chat: {chats}"
    );
    assert!(scouts(&body(raw(served.port, get("/client/v1/agents")).await)) >= 1);

    client
        .call("agent_end", json!({"agent":"scout","project":project}))
        .await
        .unwrap();
    for path in ["/client/v1/chats", "/client/v1/agents", "/client/v1/home"] {
        let listed = body(raw(served.port, get(path)).await);
        assert_eq!(scouts(&listed), 0, "{path} still lists it: {listed}");
    }
}

#[tokio::test]
async fn the_phone_names_a_new_agent_and_gives_it_a_pet() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let auth = format!("Authorization: Bearer {}\r\n", phone.token);
    let address = format!("127.0.0.1:{}", served.port);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n{auth}\r\n");
    let response = raw(served.port, get("/client/v1/hello")).await;
    let hello: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let mutation = |counter: u64, operation: &str, target: &str, input: Value| {
        json!({
        "epoch": hello["mutationEpoch"], "counter": counter.to_string(), "operation": operation, "target": target,
        "inputDigest": format!("{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap())), "input": input,
    }).to_string()
    };
    let first: u64 = hello["nextMutationCounter"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let create = mutation(first, "project.create", "", json!({"name":"Phone project"}));
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &create),
    )
    .await;
    let receipt: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let project = receipt["resourceId"].as_str().unwrap();
    let store = ark_store::Store::open(dir.path()).unwrap();
    // The phone names an agent the way the person typed it and gives it a pet.
    let named = mutation(
        first + 1,
        "agent.create",
        project,
        json!({"name":"sales-bot", "role":"", "title":"Sales Bot", "look":"pebble-green"}),
    );
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &named),
    )
    .await;
    assert!(response.contains("\"completed\""), "{response}");
    let made = store
        .list_records("orch_agent", Some(project))
        .unwrap()
        .into_iter()
        .find(|a| a["name"] == "sales-bot")
        .unwrap();
    assert_eq!(made["spec"]["title"], "Sales Bot");
    assert_eq!(made["spec"]["look"], "pebble-green");
    let too_long = mutation(
        first + 2,
        "agent.create",
        project,
        json!({"name":"other", "role":"", "look":"x".repeat(65)}),
    );
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &too_long),
    )
    .await;
    assert!(!response.contains("\"completed\""), "{response}");
    let extra = mutation(
        first + 3,
        "agent.create",
        project,
        json!({"name":"other", "role":"", "colour":"red"}),
    );
    let response = raw(
        served.port,
        post("/client/v1/mutations", &address, None, &auth, &extra),
    )
    .await;
    assert!(!response.contains("\"completed\""), "{response}");
}

/// A runtime behind a proxy whose events stream is open and whose saved-token check passes.
async fn proxied_runtime(dir: &std::path::Path) -> (u16, String, tokio::net::TcpStream) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let tokens = Tokens::in_store(dir);
    let script = tokens.create("script").unwrap();
    let (_host, served) = ArkUi::new(app(dir))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let auth = format!("Authorization: Bearer {script}\r\n");
    let mut events = tokio::net::TcpStream::connect(("127.0.0.1", served.port))
        .await
        .unwrap();
    events
        .write_all(
            format!("GET /events HTTP/1.1\r\nHost: ark.example.com\r\n{auth}\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut buf = vec![0u8; 1024];
    let n = events.read(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));
    (served.port, auth, events)
}

/// A page through a proxy loads about 55 modules at once, one connection each, while its
/// events stream stays open. More requests than the listener works on at once wait for a turn;
/// none is refused (card e4d8ca24: a refused module stopped the page).
#[tokio::test(flavor = "multi_thread")]
async fn a_burst_of_page_requests_waits_for_a_turn_while_the_events_stream_is_open() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::tempdir().unwrap();
    let (port, auth, _events) = proxied_runtime(dir.path()).await;
    let modules: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/web/js"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".js"))
        .take(54)
        .collect();
    assert!(modules.len() >= 40, "{modules:?}");
    let mut socks = Vec::new();
    for _ in 0..=modules.len() {
        socks.push(
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap(),
        );
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut requests = modules
        .iter()
        .map(|m| format!("GET /js/{m} HTTP/1.1\r\nHost: ark.example.com\r\n\r\n"))
        .collect::<Vec<_>>();
    requests.push(rpc("ark.example.com", &auth, "hello"));
    let mut answers = tokio::task::JoinSet::new();
    for (mut sock, request) in socks.into_iter().zip(requests) {
        answers.spawn(async move {
            sock.write_all(request.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = sock.read_to_end(&mut out).await;
            let head = String::from_utf8_lossy(&out[..out.len().min(60)]).into_owned();
            (request.lines().next().unwrap_or("").to_string(), head)
        });
    }
    let mut refused = Vec::new();
    while let Some(answer) = answers.join_next().await {
        let (request, head) = answer.unwrap();
        if !head.starts_with("HTTP/1.1 200") {
            refused.push(format!("{request}: {head}"));
        }
    }
    assert!(
        refused.is_empty(),
        "{} refused: {refused:#?}",
        refused.len()
    );
}

/// The wait is short and the line is not endless: requests that cannot get a turn in time,
/// and connections beyond the listener's room, get 503 with Retry-After.
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_beyond_the_wait_gets_503_with_retry_after() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::tempdir().unwrap();
    let (port, auth, _events) = proxied_runtime(dir.path()).await;
    // Uploads that never finish their body hold every working place.
    let mut slow = Vec::new();
    for _ in 0..64 {
        let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        sock.write_all(
            format!("POST /rpc HTTP/1.1\r\nHost: ark.example.com\r\n{auth}Content-Length: 100\r\n\r\n{{")
                .as_bytes(),
        )
        .await
        .unwrap();
        slow.push(sock);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let started = std::time::Instant::now();
    let mut late = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let _ = late
        .write_all(b"GET /js/app.js HTTP/1.1\r\nHost: ark.example.com\r\n\r\n")
        .await;
    let mut out = Vec::new();
    late.read_to_end(&mut out)
        .await
        .expect("the answer, not a reset");
    drop(late);
    let late = String::from_utf8_lossy(&out).into_owned();
    assert!(
        late.starts_with("HTTP/1.1 503"),
        "{}",
        &late[..late.len().min(200)]
    );
    assert!(late.contains("Retry-After: "), "{late}");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(4) && waited < Duration::from_secs(10),
        "{waited:?}"
    );

    // Whoever is turned away keeps a place for a moment after the answer, until it hangs up. They
    // leave first, or they would free the room while it is being filled.
    tokio::time::timeout(Duration::from_secs(20), async {
        while slow.len() > 16 {
            slow.retain(|sock| !matches!(sock.try_read(&mut [0u8; 16]), Ok(n) if n > 0));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("only the uploads with a working place are left");
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Connections that send nothing fill the room: the next one is answered at once.
    let mut idle = Vec::new();
    for _ in 0..120 {
        idle.push(
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap(),
        );
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let started = std::time::Instant::now();
    let mut next = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let _ = next
        .write_all(b"GET /js/app.js HTTP/1.1\r\nHost: ark.example.com\r\n\r\n")
        .await;
    let mut out = Vec::new();
    next.read_to_end(&mut out)
        .await
        .expect("the answer, not a reset");
    let turned_away = String::from_utf8_lossy(&out).into_owned();
    assert!(turned_away.starts_with("HTTP/1.1 503"), "{turned_away}");
    assert!(turned_away.contains("Retry-After: "), "{turned_away}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    drop(slow);
}

/// Event streams have their own places, so many open pages never stop a request; one stream
/// too many is answered 503. A connection that sends no request is let go.
#[tokio::test(flavor = "multi_thread")]
async fn event_streams_have_their_own_places_and_a_silent_connection_is_let_go() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::tempdir().unwrap();
    let (port, auth, first) = proxied_runtime(dir.path()).await;
    let silent_since = std::time::Instant::now();
    let mut silent = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    silent.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
    let mut streams = vec![first];
    for _ in 1..32 {
        let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        sock.write_all(
            format!("GET /events HTTP/1.1\r\nHost: ark.example.com\r\n{auth}\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut buf = vec![0u8; 1024];
        let n = sock.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));
        streams.push(sock);
    }
    let one_more = raw(
        port,
        format!("GET /events HTTP/1.1\r\nHost: ark.example.com\r\n{auth}\r\n"),
    )
    .await;
    assert!(one_more.starts_with("HTTP/1.1 503"), "{one_more}");
    assert!(one_more.contains("Retry-After: "), "{one_more}");
    let mut answers = tokio::task::JoinSet::new();
    for _ in 0..40 {
        answers.spawn(raw(
            port,
            "GET /js/app.js HTTP/1.1\r\nHost: ark.example.com\r\n\r\n".to_string(),
        ));
    }
    while let Some(answer) = answers.join_next().await {
        let answer = answer.unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 200"),
            "{}",
            &answer[..answer.len().min(200)]
        );
    }

    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), silent.read_to_end(&mut out)).await;
    let out = String::from_utf8_lossy(&out);
    assert!(out.starts_with("HTTP/1.1 408"), "{out}");
    let after = silent_since.elapsed();
    assert!(after < Duration::from_secs(15), "{after:?}");
    drop(streams);
}

impl PhoneRuntime {
    async fn run(&self, operation: &str, target: &str, input: Value) -> Value {
        self.phone
            .send(&self.phone.mutation(operation, target, input))
            .await
    }

    /// A plain chat of this runtime that has had one finished turn.
    async fn plain_chat(&self) -> String {
        let session = self._host.call("new_session", json!({})).await.unwrap()["session"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let sent = self.chat_send(&session, "Hello.").await;
        self.completed(&sent).await;
        self.idle(&session).await;
        session
    }

    /// The kept receipt of `sent` once its message ran. A phone is answered `accepted` when the
    /// turn is not stored within a second.
    async fn completed(&self, sent: &Value) -> Value {
        let mut last = sent.clone();
        for _ in 0..500 {
            if last["status"] != "accepted" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            let kept = self.store.list_records("client_mutation", None).unwrap();
            let mut receipts = kept.into_iter().map(|mut record| record["receipt"].take());
            last = receipts.find(|r| r["id"] == sent["id"]).unwrap();
        }
        assert_eq!(last["status"], "completed", "{last}");
        last
    }

    async fn idle(&self, session: &str) {
        for _ in 0..300 {
            let working = self._host.call("working", json!({})).await.unwrap();
            if !working
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["session"] == session)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the chat never became idle");
    }

    async fn upload(&self, auth: &str, body: Value) -> String {
        raw(
            self.served.port,
            post(
                "/client/v1/uploads",
                "runtime.example",
                None,
                auth,
                &body.to_string(),
            ),
        )
        .await
    }
}

#[tokio::test]
async fn the_phone_runs_a_command_in_an_agents_chat() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, agent) = runtime.agent("researcher").await;
    let skills = runtime
        .run("agent.command", &agent, json!({"command":"skills"}))
        .await;
    assert_eq!(skills["status"], "completed", "{skills}");
    assert!(!skills["display"].as_str().unwrap().is_empty(), "{skills}");
    let empty = runtime
        .run("agent.command", &agent, json!({"command":"compact"}))
        .await;
    assert_eq!(empty["display"], "This chat is empty.", "{empty}");

    let plain = runtime.plain_chat().await;
    let other = runtime
        .run("agent.command", &plain, json!({"command":"skills"}))
        .await;
    assert_eq!(other["status"], "refused", "{other}");
    let nobody = format!("agent:{project}:nobody");
    let gone = runtime
        .run("agent.command", &nobody, json!({"command":"skills"}))
        .await;
    assert_eq!(gone["status"], "no_longer_applicable", "{gone}");

    runtime.chat_send(&agent, "Hold this turn.").await;
    let compact = runtime
        .phone
        .mutation("agent.command", &agent, json!({"command":"compact"}));
    let busy = runtime.phone.send(&compact).await;
    assert_eq!(busy["status"], "refused", "{busy}");
    assert!(
        busy["display"].as_str().unwrap().contains("at work"),
        "{busy}"
    );
    runtime.run("chat.stop", &agent, json!({})).await;
    // The same mutation again is not run again: it answers what it answered.
    assert_eq!(runtime.phone.send(&compact).await, busy);
}

#[tokio::test]
async fn the_phone_opens_the_chat_of_a_question() {
    let _environment = PROVIDER_ENVIRONMENT.lock().await;
    let _openai = EnvironmentVariable::set("OPENAI_API_KEY", "test-openai-key");
    let runtime = PhoneRuntime::open_with(&[("researcher", false)], true).await;
    let (project, _) = runtime.agent("researcher").await;
    let thread = runtime.start_thread(&project, "researcher").await;
    runtime
        ._host
        .call(
            "chat_execution_mode",
            json!({ "session": thread, "mode": "manual", "revision": 0 }),
        )
        .await
        .unwrap();
    runtime.chat_send(&thread, "Hello.").await;
    let mut home = Value::Null;
    for _ in 0..300 {
        home = runtime.phone.get("/client/v1/home").await.1;
        if home["attention"][0]["id"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let typed: ark_protocol::HomeSnapshot = serde_json::from_value(home.clone()).unwrap();
    assert_eq!(json!(typed.attention), home["attention"]);
    assert_eq!(home["attention"][0]["chatId"], thread.as_str(), "{home}");
    let (status, chat) = runtime
        .phone
        .get(&format!("/client/v1/chats/{thread}"))
        .await;
    assert!(status.contains("200"), "{status} {chat}");
    assert_eq!(
        chat["approvals"][0]["id"], home["attention"][0]["id"],
        "{chat}"
    );
}

/// The phone's list of what was done, once it has something in it.
async fn done_items(runtime: &PhoneRuntime) -> Vec<Value> {
    for _ in 0..200 {
        let (_, done) = runtime.phone.get("/client/v1/done").await;
        let items = done["items"].as_array().cloned().unwrap_or_default();
        if !items.is_empty() {
            return items;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nothing was done");
}

/// Change the stored task behind an item of the list.
fn change_task(runtime: &PhoneRuntime, item: &Value, change: impl FnOnce(&mut Value)) {
    let id = item["id"].as_str().unwrap().split('/').nth(1).unwrap();
    let mut task = runtime.store.get_record("orch_task", id).unwrap().unwrap();
    change(&mut task);
    let project = task["project"].as_str().unwrap().to_string();
    runtime
        .store
        .put_record("orch_task", id, &project, &task)
        .unwrap();
}

#[tokio::test]
async fn the_phone_reads_what_an_agent_did() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let capabilities = runtime.phone.hello["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("attention.done")));
    let (_, agent) = runtime.agent("researcher").await;
    runtime.chat_send(&agent, "Read the notes.").await;
    let item = done_items(&runtime).await.remove(0);
    assert_eq!(item["kind"], "finished", "{item}");
    assert_eq!(item["said"], "Read.", "{item}");
    assert_eq!(item["chatId"], agent.as_str(), "{item}");
    assert_eq!(item["computer"], "This computer", "{item}");

    change_task(&runtime, &item, |task| {
        task["written"] = json!(["notes.md", "../outside.md"]);
    });
    let item = done_items(&runtime).await.remove(0);
    assert_eq!(item["files"], json!(["notes.md"]), "{item}");
    assert_eq!(item["moreFiles"], 0, "{item}");

    change_task(&runtime, &item, |task| {
        task["state"] = json!("failed");
        task["error"] = json!("the model did not answer");
    });
    let item = done_items(&runtime).await.remove(0);
    assert_eq!(item["kind"], "failed", "{item}");
    assert_eq!(item["said"], "the model did not answer", "{item}");

    let anonymous = raw(
        runtime.served.port,
        "GET /client/v1/done HTTP/1.1\r\nHost: runtime.example\r\nConnection: close\r\n\r\n"
            .to_string(),
    )
    .await;
    assert!(anonymous.starts_with("HTTP/1.1 401"), "{anonymous}");
}

async fn board(runtime: &PhoneRuntime, project: &str, op: &str, input: Value) -> Value {
    runtime
        ._host
        .call(
            "folder_board",
            json!({ "project": project, "op": op, "input": input }),
        )
        .await
        .unwrap()
}

async fn task_items(runtime: &PhoneRuntime) -> Vec<Value> {
    let (status, body) = runtime.phone.get("/client/v1/tasks").await;
    assert!(status.contains("200"), "{status} {body}");
    let typed: ark_protocol::TaskList = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(json!(typed), body);
    body["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn the_phone_reads_tasks_in_the_pages_words() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    let title = "Publish the new price list on the website and tell every shop about it";
    let note = "Every line of it matters. ".repeat(80).trim().to_string();
    board(
        &runtime,
        &project,
        "add",
        json!({ "title": title, "note": note }),
    )
    .await;
    let item = task_items(&runtime).await.remove(0);
    assert_eq!(item["title"], title, "{item}");
    assert_eq!(item["note"], note.as_str(), "{item}");
    assert_eq!(item["projectId"], project.as_str(), "{item}");

    let stopped = "t-0a1b2c3d failed: the task went over its budget of 90 seconds";
    let change = json!({ "item": item["id"], "change": { "blocked": stopped } });
    board(&runtime, &project, "change", change).await;
    let item = task_items(&runtime).await.remove(0);
    let line = item["blocked"].as_str().unwrap();
    for word in ["t-0a1b2c3d", "budget", "seconds"] {
        assert!(!line.contains(word), "{line}");
    }

    let (_, capabilities) = runtime.phone.get("/client/v1/hello").await;
    assert!(
        capabilities.to_string().contains("tasks.list"),
        "{capabilities}"
    );
    let anonymous = raw(
        runtime.served.port,
        "GET /client/v1/tasks HTTP/1.1\r\nHost: runtime.example\r\nConnection: close\r\n\r\n"
            .to_string(),
    )
    .await;
    assert!(anonymous.starts_with("HTTP/1.1 401"), "{anonymous}");
    // What a hub token may read is this list of paths; tasks are not on it.
    assert!(!ark_interact::links::client_read_allowed(
        "/client/v1/tasks"
    ));
}

#[tokio::test]
async fn the_phone_lists_notes_and_reads_one() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    let note = board(&runtime, &project, "board_add", json!({ "goal": "Launch" })).await;
    let id = note["id"].as_str().unwrap().to_string();
    let change = json!({ "board": id, "change": { "body": "Ship on Monday." } });
    board(&runtime, &project, "board_change", change).await;
    let add = json!({ "title": "Write the page", "board": id });
    board(&runtime, &project, "add", add).await;
    // A note named like a file that holds keys stays on its computer, as such a file does.
    let keys = board(&runtime, &project, "board_add", json!({ "goal": ".env" })).await;

    let (status, list) = runtime.phone.get("/client/v1/notes").await;
    assert!(status.contains("200"), "{status} {list}");
    let typed: ark_protocol::NoteList = serde_json::from_value(list.clone()).unwrap();
    assert_eq!(json!(typed), list);
    let rows = list["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{list}");
    assert_eq!(rows[0]["title"], "Launch");
    assert_eq!(
        (&rows[0]["done"], &rows[0]["total"]),
        (&json!(0), &json!(1))
    );

    let (status, one) = runtime.phone.get(&format!("/client/v1/notes/{id}")).await;
    assert!(status.contains("200"), "{status} {one}");
    let typed: ark_protocol::NoteDetail = serde_json::from_value(one.clone()).unwrap();
    assert_eq!(json!(typed), one);
    assert_eq!(one["body"], "Ship on Monday.");
    assert_eq!(one["tasks"][0]["title"], "Write the page");

    let hidden = keys["id"].as_str().unwrap();
    let (status, _) = runtime
        .phone
        .get(&format!("/client/v1/notes/{hidden}"))
        .await;
    assert!(status.contains("404"), "{status}");
    let (_, capabilities) = runtime.phone.get("/client/v1/hello").await;
    assert!(capabilities.to_string().contains("notes.read"));
    for path in [
        "/client/v1/notes".to_string(),
        format!("/client/v1/notes/{id}"),
    ] {
        let anonymous = raw(
            runtime.served.port,
            format!("GET {path} HTTP/1.1\r\nHost: runtime.example\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(anonymous.starts_with("HTTP/1.1 401"), "{anonymous}");
        assert!(!ark_interact::links::client_read_allowed(&path));
    }
}

#[tokio::test]
async fn the_phone_gets_200_tasks_with_the_open_ones_first() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    for n in 0..250 {
        board(
            &runtime,
            &project,
            "add",
            json!({ "title": format!("Task {n}") }),
        )
        .await;
        if n < 100 {
            let title = format!("Task {n}");
            let page = board(&runtime, &project, "list", json!({})).await;
            let items = page["items"].as_array().unwrap();
            let found = items.iter().find(|i| i["title"] == title.as_str());
            let id =
                &found.unwrap_or_else(|| panic!("{title} not among {}: {page}", items.len()))["id"];
            let change = json!({ "item": id, "change": { "state": "done" } });
            board(&runtime, &project, "change", change).await;
        }
    }
    let started = std::time::Instant::now();
    let items = task_items(&runtime).await;
    println!("tasks.list with 250 tasks: {:?}", started.elapsed());
    assert_eq!(items.len(), 200);
    assert!(items[..150].iter().all(|i| i["status"] != "done"));
    assert!(items[150..].iter().all(|i| i["status"] == "done"));
}

#[tokio::test]
async fn what_an_agent_did_opens_the_chat_it_was_done_in() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, agent) = runtime.agent("researcher").await;
    let thread = runtime.start_thread(&project, "researcher").await;
    runtime.chat_send(&thread, "Read the notes.").await;
    let item = done_items(&runtime).await.remove(0);
    assert_eq!(item["chatId"], thread.as_str(), "{item}");
    assert_ne!(thread, agent);
}

#[tokio::test]
async fn the_phone_lists_an_agents_commands() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let capabilities = runtime.phone.hello["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("agents.commands")));
    runtime.agent("researcher").await;
    let (_, agents) = runtime.phone.get("/client/v1/agents").await;
    let commands = agents["agents"][0]["commands"].as_array().unwrap();
    let runs_there: Vec<_> = commands
        .iter()
        .filter(|row| row["runs_there"] == true)
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(runs_there, ["compact", "skills"], "{agents}");
    assert!(commands.iter().any(|row| row["name"] == "stop"));
}

#[tokio::test]
async fn the_phone_renames_and_stops_plain_chats_and_refuses_what_it_cannot() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let capabilities = runtime.phone.hello["capabilities"].as_array().unwrap();
    for capability in [
        "chat.rename",
        "chat.stop",
        "chat.attachments",
        "agents.rename",
        "agents.delete",
        "schedules.control",
    ] {
        assert!(capabilities.contains(&json!(capability)), "{capability}");
    }
    let chat = runtime.plain_chat().await;

    let renamed = runtime
        .run("chat.rename", &chat, json!({"title":"Plans"}))
        .await;
    assert_eq!(renamed["status"], "completed", "{renamed}");
    assert_eq!(
        runtime.store.get_session(&chat).unwrap().unwrap()["title"],
        "Plans"
    );
    let missing = runtime
        .run("chat.rename", "no-such-chat", json!({"title":"Plans"}))
        .await;
    assert_eq!(missing["status"], "no_longer_applicable", "{missing}");
    let (_, agent) = runtime.agent("researcher").await;
    let owned = runtime
        .run("chat.rename", &agent, json!({"title":"Plans"}))
        .await;
    assert_eq!(owned["status"], "refused", "{owned}");
    let idle = runtime.run("chat.stop", &chat, json!({})).await;
    assert_eq!(idle["status"], "no_longer_applicable", "{idle}");
    assert!(runtime
        .store
        .list_records("learn_signal", None)
        .unwrap()
        .is_empty());

    runtime.chat_send(&chat, "Hold this turn.").await;
    let busy = runtime
        .run("chat.rename", &chat, json!({"title":"Later"}))
        .await;
    assert_eq!(busy["status"], "refused", "{busy}");
    let with_files = runtime
        .run(
            "chat.send",
            &chat,
            json!({"body":"x","uploadId":"upload-busy-1"}),
        )
        .await;
    assert_eq!(with_files["status"], "refused", "{with_files}");
    let stop = runtime.phone.mutation("chat.stop", &chat, json!({}));
    let stopped = runtime.phone.send(&stop).await;
    assert_eq!(stopped["status"], "completed", "{stopped}");
    assert_eq!(runtime.phone.send(&stop).await, stopped);
    runtime.release.send(true).unwrap();
    runtime.idle(&chat).await;
    assert!(
        runtime
            .store
            .list_records("learn_signal", None)
            .unwrap()
            .is_empty(),
        "a plain chat has no agent to learn"
    );

    // Another device's epoch is refused before anything runs.
    let mut foreign: Value = serde_json::from_str(&runtime.phone.mutation_numbered(
        99,
        "chat.rename",
        &chat,
        json!({"title":"Foreign"}),
    ))
    .unwrap();
    foreign["epoch"] = json!("another-device");
    let response = raw(
        runtime.served.port,
        post(
            "/client/v1/mutations",
            "runtime.example",
            None,
            &runtime.phone.auth,
            &foreign.to_string(),
        ),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 409"), "{response}");
    assert!(response.contains("mutation_epoch"), "{response}");
}

#[tokio::test]
async fn the_phone_stops_renames_deletes_and_restores_an_agent() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, id) = runtime.agent("researcher").await;
    let row = || async {
        let (_, agents) = runtime.phone.get("/client/v1/agents").await;
        agents["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "researcher")
            .cloned()
    };

    let held = runtime.chat_send(&id, "Hold this turn.").await;
    assert_eq!(held["status"], "completed", "{held}");
    let stopped = runtime.run("chat.stop", &id, json!({})).await;
    assert_eq!(stopped["status"], "completed", "{stopped}");
    runtime.release.send(true).unwrap();
    for _ in 0..200 {
        let tasks = runtime.store.list_records("orch_task", None).unwrap();
        if tasks.iter().all(|task| task["state"] == "cancelled") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let tasks = runtime.store.list_records("orch_task", None).unwrap();
    assert_eq!(tasks[0]["state"], "cancelled", "{tasks:?}");
    let kept = runtime.store.list_records("learn_signal", None).unwrap();
    assert_eq!(kept.len(), 1, "the phone's stop is one signal: {kept:?}");
    assert_eq!(kept[0]["signal"]["kind"], "stopped");
    assert_eq!(kept[0]["signal"]["task"], tasks[0]["id"]);

    let renamed = runtime
        .run("agent.rename", &id, json!({"title":"Scout"}))
        .await;
    assert_eq!(renamed["status"], "completed", "{renamed}");
    assert_eq!(row().await.unwrap()["title"], "Scout");
    let nobody = format!("agent:{project}:nobody");
    for operation in ["agent.rename", "agent.delete", "agent.restore", "chat.stop"] {
        let missing = runtime
            .run(operation, &nobody, json!({"title":"Scout"}))
            .await;
        assert_eq!(missing["status"], "no_longer_applicable", "{missing}");
    }

    let delete = runtime.phone.mutation("agent.delete", &id, json!({}));
    let deleted = runtime.phone.send(&delete).await;
    assert_eq!(deleted["status"], "completed", "{deleted}");
    assert_eq!(runtime.phone.send(&delete).await, deleted);
    assert!(row().await.is_none());
    let restored = runtime.run("agent.restore", &id, json!({})).await;
    assert_eq!(restored["status"], "completed", "{restored}");
    assert_eq!(row().await.unwrap()["title"], "Scout");
}

#[tokio::test]
async fn the_phone_controls_only_the_schedules_of_the_chat_it_names() {
    let runtime = PhoneRuntime::open(&[("researcher", false), ("coder", false)]).await;
    let (project, id) = runtime.agent("researcher").await;
    let (_, other) = runtime.agent("coder").await;
    let made = runtime
        ._host
        .call(
            "folder_schedule",
            json!({"project": project, "op": "set", "input": {
                "agent": "researcher", "objective": "Sum up", "when": {"every_minutes": 60, "tz": "UTC"}
            }}),
        )
        .await
        .unwrap();
    let schedule = made["id"].as_str().unwrap().to_string();
    let state = || async {
        runtime
            ._host
            .call("folder_schedule", json!({"project": project, "op": "list"}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == schedule.as_str())
            .map(|row| row["status"].clone())
    };
    let input = json!({"schedule": schedule});

    let active = state().await.unwrap();
    let foreign = runtime.run("schedule.delete", &other, input.clone()).await;
    assert_eq!(foreign["status"], "no_longer_applicable", "{foreign}");
    let unknown = runtime
        .run("schedule.pause", &id, json!({"schedule":"nope"}))
        .await;
    assert_eq!(unknown["status"], "no_longer_applicable", "{unknown}");
    assert_eq!(state().await.unwrap(), active);

    let paused = runtime.run("schedule.pause", &id, input.clone()).await;
    assert_eq!(paused["status"], "completed", "{paused}");
    assert_ne!(state().await.unwrap(), active);
    let resumed = runtime.run("schedule.resume", &id, input.clone()).await;
    assert_eq!(resumed["status"], "completed", "{resumed}");
    assert_eq!(state().await.unwrap(), active);
    let ran = runtime.run("schedule.run", &id, input.clone()).await;
    assert_eq!(ran["status"], "completed", "{ran}");
    assert!(!runtime
        .store
        .list_records("orch_task", None)
        .unwrap()
        .is_empty());
    let removed = runtime.run("schedule.delete", &id, input).await;
    assert_eq!(removed["status"], "completed", "{removed}");
    assert!(state().await.is_none());
    runtime.release.send(true).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_phone_adds_a_task_to_the_projects_list() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let capabilities = runtime.phone.hello["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("tasks.create")));
    let (project, _) = runtime.agent("researcher").await;

    let made = runtime
        .run(
            "task.create",
            &project,
            json!({"title":"Call the bank","due":"2999-01-01"}),
        )
        .await;
    assert_eq!(made["status"], "completed", "{made}");
    let second = runtime
        .run("task.create", &project, json!({"title":"Send the offer"}))
        .await;
    let items = task_items(&runtime).await;
    let row = |receipt: &Value| {
        let id = &receipt["resourceId"];
        items.iter().find(|row| &row["id"] == id).unwrap().clone()
    };
    assert_eq!(row(&made)["title"], "Call the bank");
    assert_eq!(row(&made)["due"], "2999-01-01");
    assert_eq!(row(&made)["status"], "todo");
    assert_eq!(row(&second)["projectId"], project.as_str());

    // Both are on the one list the page keeps loose tasks in.
    let call = json!({"project": project, "op": "list"});
    let view = runtime._host.call("folder_board", call).await.unwrap();
    let boards = view["boards"].as_array().unwrap();
    let lists = boards.iter().filter(|board| board["goal"] == "Tasks");
    assert_eq!(lists.count(), 1, "{view}");

    let gone = runtime
        .run("task.create", "no-such-project", json!({"title":"Lost"}))
        .await;
    assert_eq!(gone["status"], "no_longer_applicable", "{gone}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_phones_task_sent_again_without_its_receipt_is_added_once() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    let title = json!({"title":"Call the bank"});
    let body = runtime.phone.mutation("task.create", &project, title);
    let made = runtime.phone.send(&body).await;
    assert_eq!(made["status"], "completed", "{made}");

    // The computer stopped after adding it and before writing the receipt.
    let mut records = runtime.store.list_records("client_mutation", None).unwrap();
    records.retain(|record| record["operation"] == "task.create");
    let mut record = records.remove(0);
    let sent: Value = serde_json::from_str(&body).unwrap();
    let device = record["device"].as_str().unwrap().to_string();
    let id = format!(
        "{device}:{}:{}",
        sent["epoch"].as_str().unwrap(),
        sent["counter"].as_str().unwrap()
    );
    record["receipt"]["status"] = json!("accepted");
    runtime
        .store
        .put_record("client_mutation", &id, &device, &record)
        .unwrap();

    let again = runtime.phone.send(&body).await;
    assert_eq!(again["status"], "completed", "{again}");
    assert_eq!(again["resourceId"], made["resourceId"]);
    let items = task_items(&runtime).await;
    let added = items.iter().filter(|row| row["title"] == "Call the bank");
    assert_eq!(added.count(), 1, "{items:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_phone_changes_a_tasks_day_and_time() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let capabilities = runtime.phone.hello["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("tasks.due")));
    let (project, _) = runtime.agent("researcher").await;
    let made = runtime
        .run("task.create", &project, json!({"title":"Call the bank"}))
        .await;
    let id = made["resourceId"].as_str().unwrap().to_string();
    let due = |input: Value| {
        let (runtime, id) = (&runtime, id.clone());
        async move {
            let receipt = runtime.run("task.change", &id, input).await;
            let items = task_items(runtime).await;
            let row = items.iter().find(|row| row["id"] == id.as_str()).unwrap();
            (receipt["status"].clone(), row["due"].clone())
        }
    };

    let day = json!("2999-01-02");
    assert_eq!(
        due(json!({"due": day})).await,
        (json!("completed"), day.clone())
    );
    assert_eq!(
        due(json!({"due": day})).await,
        (json!("no_longer_applicable"), day)
    );
    let time = json!("2999-01-02T15:30:00+01:00[Europe/Madrid]");
    assert_eq!(
        due(json!({"due": time})).await,
        (json!("completed"), time.clone())
    );
    assert_eq!(
        due(json!({"due": ""})).await,
        (json!("completed"), Value::Null)
    );
    // What the window cannot read is refused at the door, and one change asks one thing.
    for wrong in [json!({"due":"soon"}), json!({"due":"","state":"done"})] {
        let body = runtime.phone.mutation("task.change", &id, wrong.clone());
        let request = post(
            "/client/v1/mutations",
            "runtime.example",
            None,
            &runtime.phone.auth,
            &body,
        );
        let response = raw(runtime.phone.port, request).await;
        assert!(!response.starts_with("HTTP/1.1 200"), "{wrong}: {response}");
    }
}

#[tokio::test]
async fn the_phone_changes_a_task_by_the_pages_rules() {
    let runtime = PhoneRuntime::open(&[("researcher", false), ("coder", false)]).await;
    let (project, chat) = runtime.agent("researcher").await;
    let other = runtime
        .run("project.create", "", json!({"name":"Other"}))
        .await;
    let other = other["resourceId"].as_str().unwrap().to_string();
    let made = runtime
        .run(
            "agent.create",
            &other,
            json!({"name":"editor","role":"Edits"}),
        )
        .await;
    assert_eq!(made["status"], "completed", "{made}");
    let board = |op: &'static str, input: Value| {
        let call = json!({"project": project, "op": op, "input": input});
        let host = &runtime._host;
        async move { host.call("folder_board", call).await.unwrap() }
    };
    let list = board("board_add", json!({"goal":"Tasks"})).await["id"].clone();
    let add = |title: &'static str, due: Value| {
        let mut input = json!({"title": title, "board": list});
        if !due.is_null() {
            input["due"] = due;
        }
        let made = board("add", input);
        async move { made.await["id"].as_str().unwrap().to_string() }
    };
    let row = |id: String| {
        let runtime = &runtime;
        async move {
            let items = task_items(runtime).await;
            items
                .into_iter()
                .find(|row| row["id"] == id.as_str())
                .unwrap()
        }
    };
    let change = |id: String, input: Value| {
        let runtime = &runtime;
        async move {
            let receipt = runtime.run("task.change", &id, input).await;
            let typed: ark_protocol::MutationReceipt =
                serde_json::from_value(receipt.clone()).unwrap();
            (typed.status, typed.display)
        }
    };
    let runs = || runtime.store.list_records("orch_task", None).unwrap();

    // The fixture's model waits on these words, so the run stays live.
    let task = add("Hold this turn.", Value::Null).await;
    assert_eq!(
        change(task.clone(), json!({"state":"done"})).await.0,
        "completed"
    );
    assert_eq!(row(task.clone()).await["status"], "done");
    assert_eq!(
        change(task.clone(), json!({"state":"open"})).await.0,
        "completed"
    );
    assert_eq!(row(task.clone()).await["status"], "todo");

    let wrong = change(task.clone(), json!({"agent":"editor"})).await;
    assert_eq!(wrong.0, "refused", "{wrong:?}");
    assert!(wrong.1.contains("another project"), "{wrong:?}");
    let gone = change("nope".into(), json!({"state":"done"})).await;
    assert_eq!(gone.0, "no_longer_applicable", "{gone:?}");
    assert!(runs().is_empty());

    let later = add("Later", json!("2999-01-01")).await;
    assert_eq!(
        change(later.clone(), json!({"agent":"coder"})).await.0,
        "completed"
    );
    assert_eq!(row(later).await["owner"], "coder");
    assert!(runs().is_empty(), "a later task starts later");

    let give = runtime
        .phone
        .mutation("task.change", &task, json!({"agent":"researcher"}));
    let given = runtime.phone.send(&give).await;
    assert_eq!(given["status"], "completed", "{given}");
    assert_eq!(runtime.phone.send(&give).await, given);
    assert_eq!(runs().len(), 1, "the same change twice is one run");
    assert_eq!(row(task.clone()).await["status"], "doing");
    let busy = change(task.clone(), json!({"state":"done"})).await;
    assert!(busy.1.contains("working on it"), "{busy:?}");

    runtime.run("chat.stop", &chat, json!({})).await;
    for _ in 0..200 {
        if row(task.clone()).await["status"] == "todo" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // A run that ended without finishing: under way, with a reason and nothing running.
    // Its day is still to come: Continue starts it now all the same.
    let unfinished =
        json!({"state": "doing", "blocked": "It did not finish.", "due": "2999-01-01"});
    board("change", json!({"item": task, "change": unfinished})).await;
    assert_eq!(row(task.clone()).await["status"], "stopped");
    assert_eq!(
        change(task.clone(), json!({"agent":"researcher"})).await.0,
        "completed"
    );
    assert_eq!(row(task.clone()).await["status"], "doing");
    assert_eq!(runs().len(), 2, "Continue starts a new run");

    // Open question 2: a running task is not handed over; the run goes on.
    let held = change(task.clone(), json!({"agent":"coder"})).await;
    assert_eq!(held.0, "refused", "{held:?}");
    assert!(held.1.contains("working on it"), "{held:?}");
    assert_eq!(row(task.clone()).await["owner"], "researcher");
    assert_eq!(runs().len(), 2);
    runtime.run("chat.stop", &chat, json!({})).await;
    for _ in 0..200 {
        if row(task.clone()).await["status"] == "todo" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        change(task.clone(), json!({"agent":"coder"})).await.0,
        "completed"
    );
    assert_eq!(row(task.clone()).await["owner"], "coder");

    let unsigned = runtime
        .phone
        .mutation("task.change", &task, json!({"state":"done"}));
    let response = raw(
        runtime.served.port,
        post(
            "/client/v1/mutations",
            "runtime.example",
            None,
            "",
            &unsigned,
        ),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 401"), "{response}");
    runtime.release.send(true).unwrap();
}

#[tokio::test]
async fn files_a_phone_stages_go_with_its_message_and_stay_its_own() {
    use base64::Engine as _;
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let chat = runtime.plain_chat().await;
    let auth = runtime.phone.auth.clone();
    let part = |path: &str, bytes: &[u8]| {
        json!({
            "path": path,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            "offset": 0,
        })
    };
    let png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .unwrap();
    let staged = json!({"uploadId":"phone-upload-1","parts":[part("a.png", &png), part("notes.txt", b"hello")]});
    let response = runtime.upload(&auth, staged.clone()).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(runtime
        .upload(&auth, staged)
        .await
        .starts_with("HTTP/1.1 200"));

    for (body, status) in [
        (
            json!({"uploadId":"phone-upload-2","parts":[part("../x", b"a")]}),
            "400",
        ),
        (
            json!({"uploadId":"phone-upload-2","parts":[{"path":"big","data":"AAAA","offset":60_000_000}]}),
            "413",
        ),
        (json!({"uploadId":"x"}), "400"),
    ] {
        let response = runtime.upload(&auth, body).await;
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status}")),
            "{response}"
        );
    }
    let signed_out = runtime
        .upload("", json!({"uploadId":"phone-upload-3"}))
        .await;
    assert!(signed_out.starts_with("HTTP/1.1 401"), "{signed_out}");

    // Another device cannot send what this one staged.
    let tokens = Tokens::in_store(runtime._dir.path());
    let tablet = tokens
        .issue_external_client("Owner", "Tablet", "tablet", Duration::from_secs(3600))
        .unwrap();
    let other = Phone::open(runtime.served.port, &tablet.token).await;
    let taken = other
        .send(&other.mutation(
            "chat.send",
            &chat,
            json!({"body":"Mine?","uploadId":"phone-upload-1"}),
        ))
        .await;
    assert_eq!(taken["status"], "refused", "{taken}");

    let send = runtime.phone.mutation(
        "chat.send",
        &chat,
        json!({"body":"Look at these.","uploadId":"phone-upload-1"}),
    );
    let sent = runtime.phone.send(&send).await;
    let sent = runtime.completed(&sent).await;
    assert_eq!(runtime.phone.send(&send).await, sent);
    runtime.idle(&chat).await;
    let turns = runtime.store.list_session_turns(&chat, None).unwrap();
    let turn = turns.last().unwrap();
    assert_eq!(
        turn["input"], "Look at these.\nAdded to the project: notes.txt",
        "{turn}"
    );
    assert!(turn.to_string().contains("a.png"), "{turn}");
    assert_eq!(turns.len(), 2);
}

/// ADR 0166: a paired phone is the person's own window. Its answer that refuses a question and
/// the model it picks for an agent's chat that has had a turn are each one signal; the model
/// picked for a plain chat is none, for it has no agent to learn.
#[tokio::test]
async fn the_phones_refusal_and_model_change_are_each_one_signal() {
    let _environment = PROVIDER_ENVIRONMENT.lock().await;
    let _openai = EnvironmentVariable::set("OPENAI_API_KEY", "test-openai-key");
    let runtime = PhoneRuntime::open_with(&[("researcher", false)], true).await;
    let (project, _) = runtime.agent("researcher").await;
    // This fixture keeps a second host on the store (the one that made the agents). It
    // applies an accepted mutation again at its own tick, so one change can be read twice:
    // count each signal once.
    let signals = |kind: &str| {
        let kept = runtime.store.list_records("learn_signal", None).unwrap();
        let mut seen: Vec<&Value> = Vec::new();
        for signal in kept
            .iter()
            .map(|r| &r["signal"])
            .filter(|s| s["kind"] == kind)
        {
            if !seen.contains(&signal) {
                seen.push(signal);
            }
        }
        seen.len()
    };

    // A chat of the agent that asks before it saves; the phone says no.
    let thread = runtime.start_thread(&project, "researcher").await;
    runtime
        ._host
        .call(
            "chat_execution_mode",
            json!({ "session": thread, "mode": "manual", "revision": 0 }),
        )
        .await
        .unwrap();
    let sent = runtime.chat_send(&thread, "Hello.").await;
    assert_eq!(sent["status"], "completed", "{sent}");
    let mut question = None;
    for _ in 0..300 {
        let (_, home) = runtime.phone.get("/client/v1/home").await;
        question = home["attention"][0]["id"].as_str().map(str::to_string);
        if question.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let question = question.expect("the agent asked");
    let denied = runtime
        .run("attention.answer", &question, json!({"choiceId":"deny"}))
        .await;
    assert_eq!(denied["status"], "completed", "{denied}");
    assert_eq!(signals("denied"), 1);
    let again = runtime
        .run("attention.answer", &question, json!({"choiceId":"deny"}))
        .await;
    assert_eq!(again["status"], "no_longer_applicable", "{again}");
    assert_eq!(signals("denied"), 1, "a repeat is not another refusal");

    // Its turn has ended; the phone changes the chat's model.
    for _ in 0..300 {
        let (_, listed) = runtime
            .phone
            .get(&format!(
                "/client/v1/agents/{project}/researcher/conversations"
            ))
            .await;
        if listed["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == thread && row["turns"] == 1)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let spec = ark_model::catalog()
        .await
        .into_iter()
        .find(|backend| backend.provider == "openai" && backend.ready)
        .and_then(|backend| {
            let chat = backend.model_options.iter().find(|m| m.chat);
            chat.map(|m| m.id.clone()).or_else(|| {
                backend
                    .models
                    .iter()
                    .find(|id| ark_model::is_chat_model(id))
                    .cloned()
            })
        })
        .map(|id| format!("openai:{id}"))
        .expect("a ready model");
    let model = json!({"model":{"spec":spec}});
    let changed = runtime.run("chat.model", &thread, model.clone()).await;
    assert_eq!(changed["status"], "completed", "{changed}");
    assert_eq!(signals("model_changed"), 1);

    let plain = runtime.plain_chat().await;
    let changed = runtime.run("chat.model", &plain, model).await;
    assert_eq!(changed["status"], "completed", "{changed}");
    assert_eq!(signals("model_changed"), 1, "a plain chat has no agent");
}

/// The chat once `body` was said in it and nothing runs.
async fn settled(phone: &Phone, chat: &str, body: &str) -> Value {
    for _ in 0..200 {
        let (_, read) = phone.get(&format!("/client/v1/chats/{chat}")).await;
        let said = read["messages"]
            .as_array()
            .is_some_and(|all| all.iter().any(|m| m["body"] == body));
        if said && read["activeTurnId"].is_null() {
            return read;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the turn did not end")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_is_told_a_turn_stopped_halfway_can_go_on() {
    use std::sync::atomic::Ordering::SeqCst;
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let phone = &runtime.phone;
    let (project, _) = runtime.agent("researcher").await;
    let plain = |request: &'static str| {
        let body = json!({"project": project, "requestId": request}).to_string();
        let create = post(
            "/client/v1/chats",
            "runtime.example",
            None,
            &phone.auth,
            &body,
        );
        let port = runtime.served.port;
        async move {
            let created = raw(port, create).await;
            let created: Value =
                serde_json::from_str(created.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            created["id"].as_str().unwrap().to_string()
        }
    };
    // ARK's own chat, then an agent's.
    let failing = [
        plain("fails").await,
        runtime.start_thread(&project, "researcher").await,
    ];
    for chat in failing {
        RECOVERED.store(false, SeqCst);
        runtime.chat_send(&chat, "Fail this turn.").await;
        let failed = settled(phone, &chat, "Fail this turn.").await;
        assert_eq!(failed["canContinue"], true, "{failed}");
        let (_, later) = phone.get(&format!("/client/v1/chats/{chat}")).await;
        assert_eq!(later["canContinue"], true, "{later}");

        RECOVERED.store(true, SeqCst);
        runtime.chat_send(&chat, "Go on.").await;
        let finished = settled(phone, &chat, "Go on.").await;
        assert_eq!(finished["canContinue"], false, "{finished}");
    }
    let stopping = [
        plain("stops").await,
        runtime.start_thread(&project, "researcher").await,
    ];
    for chat in stopping {
        runtime.chat_send(&chat, "Hold this turn.").await;
        let mut running = Value::Null;
        for _ in 0..200 {
            running = phone.get(&format!("/client/v1/chats/{chat}")).await.1;
            if !running["activeTurnId"].is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(running["canContinue"], false, "{running}");
        let stopped = phone
            .send(&phone.mutation("chat.stop", &chat, json!({})))
            .await;
        assert_eq!(stopped["status"], "completed", "{stopped}");
        let stopped = settled(phone, &chat, "Hold this turn.").await;
        assert_eq!(stopped["canContinue"], true, "{stopped}");
    }
}

#[tokio::test]
async fn an_id_nobody_knows_is_answered_and_never_drops_the_connection() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let phone = tokens
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let (_runtime, served) = ArkUi::new(app(dir.path()))
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let mut answers = Vec::new();
    for (method, path) in [
        ("GET", "chats/nope"),
        ("GET", "chats/unsaid-nope"),
        ("GET", "chats/agent:nope:nope"),
        ("GET", "chats/agent:broken"),
        ("GET", "chats/nope/results/nope"),
        ("GET", "agents/nope/nope/conversations"),
        ("GET", "authorizations/nope"),
        ("DELETE", "authorizations/nope"),
        ("POST", "authorizations/nope/code"),
        ("POST", "connections/nope/authorizations"),
        ("DELETE", "connections/nope"),
        ("GET", "push/resolve/nope"),
    ] {
        let request = format!(
            "{method} /client/v1/{path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Length: 0\r\n\r\n",
            served.port, phone.token
        );
        let response = raw(served.port, request).await;
        let status = response.split(' ').nth(1).unwrap_or("dropped").to_string();
        answers.push(format!("{method} {path} {status}"));
    }
    // 503: this runtime has no account connections at all, whatever the id.
    let answered = |answer: &String| !answer.ends_with("dropped") && !answer.ends_with(" 500");
    assert!(answers.iter().all(answered), "{answers:#?}");
    for answer in &answers[..4] {
        assert!(answer.ends_with(" 404"), "{answers:#?}");
    }
}

#[tokio::test]
async fn the_phone_reads_what_a_chat_changed() {
    let runtime = PhoneRuntime::open(&[("researcher", false)]).await;
    let (project, _) = runtime.agent("researcher").await;
    let thread = runtime.start_thread(&project, "researcher").await;
    let sent = runtime.chat_send(&thread, "zzwrite").await;
    assert_eq!(sent["status"], "completed", "{sent}");
    let path = format!("/client/v1/chats/{thread}/changes");
    let (mut status, mut read) = (String::new(), Value::Null);
    for _ in 0..200 {
        (status, read) = runtime.phone.get(&path).await;
        if read["turns"]
            .as_array()
            .is_some_and(|turns| !turns.is_empty())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(status.contains("200"), "{status} {read}");
    // Neither the file with keys nor the one made to be opened is a change to read.
    assert_eq!(
        read["turns"][0]["files"],
        json!([
            { "path": "app.rs", "status": "changed", "before": "one\n", "after": "two\n" },
            { "path": "new.rs", "status": "new", "after": "fresh\n" },
            // Over 512 KB: told, without its text.
            { "path": "big.txt", "status": "changed", "before": "small\n",
              "note": "Too large or not text to compare." },
            { "path": "gone.txt", "status": "removed", "before": "bye\n" },
        ]),
        "{read}"
    );
    assert!(!read.to_string().contains("TOKEN"), "{read}");
    let (_, capabilities) = runtime.phone.get("/client/v1/hello").await;
    assert!(capabilities.to_string().contains("changes.read"));
    let (status, _) = runtime.phone.get("/client/v1/chats/no-such/changes").await;
    assert!(status.contains("404"), "{status}");
    let anonymous = raw(
        runtime.served.port,
        format!("GET {path} HTTP/1.1\r\nHost: runtime.example\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert!(anonymous.starts_with("HTTP/1.1 401"), "{anonymous}");
    // A plain chat keeps its turns itself.
    let plain = runtime.plain_chat().await;
    let sent = runtime.chat_send(&plain, "zzwrite").await;
    assert_eq!(sent["status"], "completed", "{sent}");
    let changes = format!("/client/v1/chats/{plain}/changes");
    let mut read = Value::Null;
    for _ in 0..200 {
        (_, read) = runtime.phone.get(&changes).await;
        if read["turns"][0]["files"].is_array() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(read["turns"][0]["files"][0]["path"], "app.rs", "{read}");
    // A chat of an agent on a joined computer is read there.
    assert!(ark_interact::links::client_read_allowed(&path));
}
