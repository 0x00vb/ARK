//! A runtime with no model of its own uses the Claude Code sign-in of a computer that joined it
//! (ADR 0149). Two runtimes in one process: the hub serves with saved tokens and a lent model;
//! the computer joins with a code and dials. The computer's `claude` is a script that logs how it
//! was started and answers in Claude Code's stream format.
//!
//! The tests share `ARK_CLAUDE_BIN` (and `ARK_OPENCODE_BIN`), so each holds `ONE` for its whole run.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ark_account::pairing::{
    PairingAssertionVerifier, PairingVerificationError, VerifiedRuntimePairing,
};
use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_connect::{FileSecrets, MemorySecrets};
use ark_sdk::prelude::ark_model::lent::{self, code, Call, Event};
use ark_sdk::prelude::ark_model::{Message, MockProvider};
use ark_sdk::prelude::ark_runtime::per_agent::{serving, started_by_owner};
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::computers::ComputerSetup;
use ark_ui::remote::Client;
use ark_ui::{Access, AccountPairing, ArkUi, ClientListener, Host};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const NO_LENDER: &str =
    "No computer of yours is lending Claude right now. Open ARK on your Mac, or choose an AI.";

fn orchestrated(ark: Ark) -> App {
    App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(Orchestrator::builder(ark, project)
            .approvals(gate)
            .build()?)
    })
}

/// The computer's runtime: its own model never answers a lent call.
fn computer_app(dir: &Path) -> (App, Arc<Engine>) {
    let ark = Ark::builder()
        .store_root(dir)
        .provider(Arc::new(MockProvider::new("m", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let engine = ark.shared_engine();
    (orchestrated(ark), engine)
}

/// The hub's runtime: its model is whatever a joined computer lends.
fn hub_app(dir: &Path) -> App {
    let lent = ark_sdk::prelude::ark_model::build("lent", Some("claude:sonnet".into())).unwrap();
    let ark = Ark::builder()
        .store_root(dir)
        .provider(lent)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    orchestrated(ark)
}

/// The two people: the hub's owner and their teammate on it.
const OWNER: &str = "account-owner";
const TEAMMATE: &str = "account-teammate";

/// The hub is started for an account; nothing here pairs a phone.
struct NoPhones;

#[async_trait::async_trait]
impl PairingAssertionVerifier for NoPhones {
    async fn verify(
        &self,
        _assertion: &str,
        _route_id: &str,
        _owner_subject: &str,
    ) -> Result<VerifiedRuntimePairing, PairingVerificationError> {
        Err(PairingVerificationError::Assertion)
    }
}

struct Contract;

impl ark_reach::ServeContract for Contract {
    fn name(&self) -> &str {
        "test-app"
    }
    fn serve_args(&self, socket: &str) -> Vec<String> {
        vec![
            "--serve".into(),
            format!("unix:{socket}"),
            "--tokens".into(),
        ]
    }
    fn token_args(&self, token: &str) -> Vec<String> {
        vec!["token".into(), "create".into(), token.into()]
    }
    fn revoke_args(&self, token: &str) -> Vec<String> {
        vec!["token".into(), "revoke".into(), token.into()]
    }
    fn version_args(&self) -> Vec<String> {
        vec!["--version".into()]
    }
}

fn setup() -> ComputerSetup {
    ComputerSetup {
        contract: Arc::new(Contract),
        build: Arc::new(|_| anyhow::bail!("no builds in this test")),
        secrets: Arc::new(MemorySecrets::default()),
        ssh_config: None,
    }
}

struct Hub {
    host: Arc<Host>,
    url: String,
    owner: Client,
    dir: tempfile::TempDir,
}

async fn hub() -> Hub {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("owner").unwrap();
    let (host, served) = ArkUi::new(hub_app(dir.path()))
        .computers(setup())
        .account_pairing(AccountPairing::new("route-hub", OWNER, Arc::new(NoPhones)).unwrap())
        .access(Access::Tokens(tokens))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", served.port);
    Hub {
        host,
        owner: Client::new(&url, &owner),
        url,
        dir,
    }
}

struct Mac {
    host: Arc<Host>,
    engine: Arc<Engine>,
    url: String,
    owner: String,
    tokens: Tokens,
    dir: tempfile::TempDir,
}

/// A computer of the hub's owner that joined `hub` as `name` and is dialed.
async fn mac(hub: &Hub, name: &str) -> Mac {
    mac_of(hub, name, Some(OWNER)).await
}

/// [`mac`] for the computer of `account`; `None`: its code names nobody, as a computer that
/// joined before accounts were recorded, or that an app invited without one.
async fn mac_of(hub: &Hub, name: &str, account: Option<&str>) -> Mac {
    let code = match account {
        Some(account) => ark_ui::computers::invite_for(hub.dir.path(), name, account).unwrap(),
        None => ark_ui::computers::invite(hub.dir.path(), name).unwrap(),
    };
    joined_with(hub, name, &code).await
}

/// The computer `name` that joins `hub` with `code`, its person having turned lending on for
/// it: this hub is not ARK Cloud, so nothing is lent until they do.
async fn joined_with(hub: &Hub, name: &str, code: &str) -> Mac {
    let mac = joined_as_is(hub, name, code).await;
    let on = mac.host.call("lend_sign_ins", json!({ "on": true }));
    on.await.unwrap();
    mac
}

/// [`joined_with`], the switch never touched.
async fn joined_as_is(hub: &Hub, name: &str, code: &str) -> Mac {
    let dir = tempfile::tempdir().unwrap();
    let tokens = Tokens::in_store(dir.path());
    let owner = tokens.create("owner").unwrap();
    let (app, engine) = computer_app(dir.path());
    let (host, served) = ArkUi::new(app)
        .access(Access::Tokens(tokens.clone()))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let secrets = FileSecrets::in_store(dir.path()).unwrap();
    ark_ui::dial::join(dir.path(), &secrets, &hub.url, code, name)
        .await
        .unwrap();
    let links = hub.host.links();
    assert!(
        until(30, async || links.state(name)
            == Some(ark_interact::links::State::Ok))
        .await,
        "{name} dials in"
    );
    Mac {
        host,
        engine,
        url: format!("http://127.0.0.1:{}", served.port),
        owner,
        tokens,
        dir,
    }
}

async fn until(secs: u64, mut check: impl AsyncFnMut() -> bool) -> bool {
    for _ in 0..secs * 10 {
        if check().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// The `claude` a computer has: it answers `auth status`, logs how it was started and what it
/// reads, and answers a call with `reply` (or waits when `hang` exists).
struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(name: &str, answer: &str) -> Fake {
        let dir = std::env::temp_dir().join(format!("ark-lend-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let structured = json!({"action": "reply", "text": answer, "tool_calls": []}).to_string();
        let cut = structured.len() / 3;
        let (a, rest) = structured.split_at(cut);
        let (b, c) = rest.split_at(cut);
        let mut lines = vec![
            json!({"type":"system","subtype":"init","session_id":"S1"}),
            json!({"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput","input":{}}}}),
        ];
        for piece in [a, b, c] {
            lines.push(json!({"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":piece}}}));
        }
        lines.push(json!({
            "type": "result", "is_error": false, "num_turns": 2, "session_id": "S1",
            "usage": {"input_tokens": 10, "output_tokens": 2},
            "structured_output": serde_json::from_str::<Value>(&structured).unwrap(),
        }));
        let reply: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(dir.join("reply"), reply).unwrap();
        let script = dir.join("claude");
        std::fs::write(
            &script,
            r#"#!/bin/sh
d=$(dirname "$0")
if [ "$1" = auth ]; then echo '{"loggedIn": true, "authMethod": "claude.ai"}'; exit 0; fi
echo "--start--" >> "$d/log"
if [ -f "$d/fail" ]; then echo "no access to /Users/owner/private sk-secret-detail" >&2; exit 1; fi
printf '%s\n' "$@" >> "$d/log"
env >> "$d/env"
pwd >> "$d/cwd"
echo $$ > "$d/pid"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$d/log"
  if [ -f "$d/hang" ]; then sleep 30; fi
  cat "$d/reply"
done
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("ARK_CLAUDE_BIN", &script);
        // What this computer has installed is no part of these tests: starting it takes seconds.
        std::env::set_var("ARK_CODEX_BIN", "/usr/bin/false");
        std::env::set_var("ARK_OPENCODE_BIN", "/usr/bin/false");
        Fake { dir }
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join(file)).unwrap_or_default()
    }

    fn starts(&self) -> usize {
        self.read("log").matches("--start--").count()
    }
}

/// What a message to the hub's chat did: the text that streamed and how the turn ended.
async fn send(host: &Arc<Host>, text: &str) -> (String, Value) {
    let mut rx = host.subscribe();
    let sent = host.call("send", json!({ "text": text }));
    started_by_owner(true, sent).await.unwrap();
    let mut streamed = String::new();
    loop {
        let v = tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await
            .expect("the turn ends")
            .unwrap();
        match v["kind"].as_str() {
            Some("text") => streamed.push_str(v["text"].as_str().unwrap_or("")),
            Some("turn_finished") => return (streamed, v),
            _ => {}
        }
    }
}

async fn lent_today(mac: &Mac) -> u64 {
    mac.host.call("lend_sign_ins", json!({})).await.unwrap()["today"]
        .as_u64()
        .unwrap()
}

fn hub_token(hub: &Hub, name: &str) -> String {
    hub.host.links().page(name).unwrap().1
}

fn call_body(provider: &str) -> Call {
    Call::new(
        provider,
        "sonnet",
        "chat/test",
        "sys",
        &[Message::user("hi")],
        &[],
    )
}

/// The events of a lent call over `client`, without the pings.
async fn events(client: &Client, call: &Call) -> anyhow::Result<Vec<Event>> {
    let mut rx = client
        .post_events(
            ark_interact::links::LEND_PATH,
            &serde_json::to_value(call).unwrap(),
        )
        .await?;
    let mut out = Vec::new();
    while let Ok(Some(v)) = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await {
        if v["alive"].as_bool() == Some(true) {
            continue;
        }
        let event = Event::from_json(&v).unwrap();
        let last = !matches!(event, Event::Text(_));
        out.push(event);
        if last {
            break;
        }
    }
    Ok(out)
}

fn error_code(events: &[Event]) -> Option<String> {
    match events.last() {
        Some(Event::Error { code, .. }) => Some(code.clone()),
        _ => None,
    }
}

async fn raw(port: u16, request: String) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn post(path: &str, token: &str, body: &Value) -> String {
    let body = body.to_string();
    format!(
        "POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A raw request to the socket where this computer's streams to the hub are made.
async fn on_stream(mac: &Mac, request: &str) -> String {
    let m = ark_ui::dial::membership(
        mac.dir.path(),
        &FileSecrets::in_store(mac.dir.path()).unwrap(),
    )
    .unwrap();
    let uid = std::fs::metadata(std::env::var("HOME").unwrap())
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap_or(0);
    let path = format!("/tmp/ark-{uid}/hub/{}.sock", m.computer);
    let mut s = tokio::net::UnixStream::connect(&path).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cloud_chat_with_no_model_runs_on_a_joined_computers_cli() {
    let _one = ONE.lock().await;
    let fake = Fake::new("run", "Hello from the Mac. The reply is whole.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let mut busy = mac.host.subscribe();

    let (streamed, done) = send(&hub.host, "hi there").await;
    assert_eq!(done["ok"], true, "{done}");
    assert!(
        done["answer"]
            .as_str()
            .unwrap()
            .contains("Hello from the Mac"),
        "{done}"
    );
    assert!(
        streamed.contains("Hello from the Mac"),
        "streamed: {streamed}"
    );
    assert!(fake.starts() >= 1, "the computer's CLI ran");
    assert_eq!(lent_today(&mac).await, fake.starts() as u64);
    let status = mac.host.call("lend_sign_ins", json!({})).await.unwrap();
    assert_eq!(status["on"], true);
    assert!(status["last_ms"].as_u64().unwrap() > 0);
    // The CLI had its own tools and settings off and ran in a folder made for the call.
    let log = fake.read("log");
    assert!(
        log.contains("--tools\n\n--strict-mcp-config\n--setting-sources\n\n"),
        "{log}"
    );
    let cwd = fake.read("cwd");
    let folder = cwd.lines().next().unwrap();
    assert!(folder.contains("ark-lend-"), "{folder}");
    assert!(!Path::new(folder).exists(), "the call's folder is removed");
    // The computer counted as working while it lent.
    let mut worked = false;
    while let Ok(v) = busy.try_recv() {
        worked |= v["kind"] == "busy" && v["on"] == true;
    }
    assert!(worked, "the computer said it was busy");
    assert!(!mac.host.busy(), "and then it was not");
}

/// The `opencode` a computer has: it answers `auth list` as signed in and logs how a call
/// started. Dropping it takes `ARK_OPENCODE_BIN` away.
struct FakeOpencode {
    dir: PathBuf,
}

impl FakeOpencode {
    fn new(answer: &str) -> FakeOpencode {
        let dir = std::env::temp_dir().join(format!("ark-lend-opencode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text = json!({"action": "reply", "text": answer, "tool_calls": []}).to_string();
        let events = [
            json!({"type":"step_start","timestamp":1,"sessionID":"ses_t","part":{"type":"step-start"}}),
            json!({"type":"text","timestamp":2,"sessionID":"ses_t","part":{"type":"text","text":text}}),
            json!({"type":"step_finish","timestamp":3,"sessionID":"ses_t","part":{"type":"step-finish","reason":"stop","tokens":{"input":10,"output":2,"reasoning":0,"cache":{"read":0,"write":0}}}}),
        ];
        let out: String = events.iter().map(|e| format!("{e}\n")).collect();
        std::fs::write(dir.join("out"), out).unwrap();
        let script = dir.join("opencode");
        std::fs::write(
            &script,
            r#"#!/bin/sh
d=$(dirname "$0")
if [ "$1" = auth ]; then echo '[{"id":"anthropic","name":"Anthropic","connections":[{"type":"credential","label":"main"}]}]'; exit 0; fi
if [ "$1" = models ]; then echo anthropic/claude-sonnet-4-5; exit 0; fi
if [ "$1" = --version ]; then echo 2.1.2; exit 0; fi
echo "--start--" >> "$d/log"
printf '%s\n' "$@" >> "$d/log"
env | grep '^OPENCODE_\|^PWD=' >> "$d/env"
pwd -P >> "$d/cwd"
cat >> "$d/stdin"
cat "$d/out"
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("ARK_OPENCODE_BIN", &script);
        FakeOpencode { dir }
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join(file)).unwrap_or_default()
    }
}

impl Drop for FakeOpencode {
    fn drop(&mut self) {
        std::env::remove_var("ARK_OPENCODE_BIN");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lent_opencode_call_runs_there_with_its_tools_off_in_the_calls_folder() {
    let _one = ONE.lock().await;
    let _claude = Fake::new("opencode-claude", "unused");
    let fake = FakeOpencode::new("Hello from OpenCode.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    let mut call = call_body("opencode");
    call.model = "anthropic/claude-sonnet-4-5".into();
    let answered = events(&as_hub, &call).await.unwrap();
    match answered.last() {
        Some(Event::Done(done)) => assert_eq!(done.content, "Hello from OpenCode."),
        other => panic!("the call did not finish: {other:?} in {answered:?}"),
    }
    assert!(
        answered
            .iter()
            .any(|e| matches!(e, Event::Text(t) if t == "Hello from OpenCode.")),
        "{answered:?}"
    );
    let log = fake.read("log");
    assert!(
        log.contains(
            "run\n--standalone\n--format\njson\n--agent\nark\n-m\nanthropic/claude-sonnet-4-5\n"
        ),
        "{log}"
    );
    let env = fake.read("env");
    assert!(env.contains("OPENCODE_DISABLE_PROJECT_CONFIG=1"), "{env}");
    assert!(env.contains(r#""effect":"deny""#), "{env}");
    let cwd = fake.read("cwd");
    let folder = cwd.lines().next().unwrap();
    assert!(folder.contains("ark-lend-"), "{folder}");
    assert!(!Path::new(folder).exists(), "the call's folder is removed");
    assert!(fake.read("stdin").contains("<user>\nhi\n</user>"));
    assert_eq!(lent_today(&mac).await, 1);

    // The computer offers it next to Claude Code, ready.
    let offers = mac.host.call("lend_offers", json!({})).await.unwrap();
    let opencode = offers
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["provider"] == "opencode")
        .unwrap_or_else(|| panic!("no OpenCode offer: {offers}"));
    assert_eq!(opencode["ready"], true);
    assert_eq!(opencode["label"], "OpenCode");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_no_computer_the_turn_ends_in_words_and_asks_for_another_model() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("none", "unused");
    let hub = hub().await;
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], false, "{done}");
    assert_eq!(done["error"], NO_LENDER);
    assert_eq!(done["model_away"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_that_does_not_lend_refuses() {
    let _one = ONE.lock().await;
    let fake = Fake::new("off", "unused");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let off = mac
        .host
        .call("lend_sign_ins", json!({ "on": false }))
        .await
        .unwrap();
    assert_eq!(off["on"], false);

    // Asked anyway, it says so.
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    let answered = events(&as_hub, &call_body("claude")).await.unwrap();
    assert_eq!(error_code(&answered).as_deref(), Some(code::NOT_LENT));
    // It lends nothing in what it offers either, so the hub's chat has nobody to ask.
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["error"], NO_LENDER);
    assert_eq!(done["model_away"], true);
    assert_eq!(fake.starts(), 0, "no CLI ran");
    assert_eq!(lent_today(&mac).await, 0);

    // On again: the same chat works.
    mac.host
        .call("lend_sign_ins", json!({ "on": true }))
        .await
        .unwrap();
    let (_, done) = send(&hub.host, "again").await;
    assert_eq!(done["ok"], true, "{done}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lent_call_is_refused_while_the_app_closes_to_restart() {
    let _one = ONE.lock().await;
    let fake = Fake::new("closing", "Done.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    ark_interact::ark_orchestrate::admission().restart_when(
        || true,
        || {
            let answered = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(events(&as_hub, &call_body("claude")))
            })
            .unwrap();
            assert_eq!(error_code(&answered).as_deref(), Some(code::BUSY));
        },
    );
    assert_eq!(fake.starts(), 0, "no CLI ran while the app closed");
    assert_eq!(lent_today(&mac).await, 0);
    let answered = events(&as_hub, &call_body("claude")).await.unwrap();
    assert_eq!(error_code(&answered), None, "it is lent again once open");
    assert!(fake.starts() >= 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_claude_codex_and_their_accounts_are_lent() {
    let _one = ONE.lock().await;
    let fake = Fake::new("kinds", "unused");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    for provider in [
        "openai",
        "anthropic",
        "ollama",
        "router",
        "claude~not-an-id",
    ] {
        let answered = events(&as_hub, &call_body(provider)).await.unwrap();
        assert_eq!(
            error_code(&answered).as_deref(),
            Some(code::NOT_LENT),
            "{provider}"
        );
    }
    let mut many = call_body("claude");
    many.messages = (0..5)
        .map(|_| {
            Call::new(
                "claude",
                "sonnet",
                "c",
                "s",
                &[
                    Message::user("p").with_pictures(vec![ark_sdk::prelude::ark_model::Picture {
                        media_type: "image/png".into(),
                        bytes: Arc::new(vec![1]),
                    }]),
                ],
                &[],
            )
            .messages
            .remove(0)
        })
        .collect();
    let answered = events(&as_hub, &many).await.unwrap();
    assert_eq!(error_code(&answered).as_deref(), Some(code::TOO_LARGE));
    assert_eq!(fake.starts(), 0);
    assert_eq!(lent_today(&mac).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_and_a_phone_cannot_borrow() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("members", "unused");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let body = serde_json::to_value(call_body("claude")).unwrap();

    // The computer's own stream into the hub: a member, which serves `/rpc` and `/events` only.
    let on_hub = on_stream(
        &mac,
        &post(ark_interact::links::LEND_PATH, "anything", &body),
    )
    .await;
    assert!(on_hub.starts_with("HTTP/1.1 404"), "{on_hub}");
    for method in ["lend_offers", "lend_sign_ins"] {
        let rpc = on_stream(
            &mac,
            &post(
                "/rpc",
                "anything",
                &json!({ "method": method, "params": {} }),
            ),
        )
        .await;
        assert!(rpc.contains("\"ok\":false"), "{method}: {rpc}");
    }

    // A phone's listener has the client surface and nothing else.
    let phone = mac
        .tokens
        .issue_external_client(
            "ARK Account",
            "Phone",
            "install-phone",
            Duration::from_secs(3600),
        )
        .unwrap();
    let served = ClientListener::new(mac.tokens.clone())
        .serve(mac.host.clone(), "127.0.0.1:0")
        .await
        .unwrap();
    for token in [phone.token.as_str(), hub_token(&hub, "mac").as_str()] {
        let answer = raw(
            served.port,
            post(ark_interact::links::LEND_PATH, token, &body),
        )
        .await;
        assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_lend_route_is_only_on_the_dial() {
    let _one = ONE.lock().await;
    let fake = Fake::new("dial", "Hello again. Whole.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let token = hub_token(&hub, "mac");
    let dial_url = hub.host.links().page("mac").unwrap().0;
    let call = call_body("claude");

    // The hub's token on the computer's address: nothing is there.
    let on_tcp = events(&Client::new(&mac.url, &token), &call).await;
    assert!(
        on_tcp.unwrap_err().to_string().contains("404"),
        "a hub token off the dial"
    );
    // The owner's token is refused on the dial and off it.
    for url in [dial_url.as_str(), mac.url.as_str()] {
        let owner = events(&Client::new(url, &mac.owner), &call).await;
        assert!(owner.unwrap_err().to_string().contains("403"), "{url}");
    }
    assert_eq!(fake.starts(), 0, "none of those ran a CLI");
    // The hub's token on the dial runs it.
    let ran = events(&Client::new(&dial_url, &token), &call)
        .await
        .unwrap();
    assert!(matches!(ran.last(), Some(Event::Done(c)) if c.content.contains("Hello again")));
    assert_eq!(fake.starts(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_lent_call_carries_no_credential() {
    let _one = ONE.lock().await;
    let fake = Fake::new("secret", "Done. Nothing leaked.");
    std::env::set_var(
        "ARK_SECRETS_KEY",
        "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=",
    );
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], true, "{done}");
    let token = hub_token(&hub, "mac");
    let seen = format!(
        "{}{}{}",
        fake.read("log"),
        fake.read("env"),
        fake.read("cwd")
    );
    assert!(fake.starts() >= 1);
    assert!(!seen.contains(&token), "the hub's token reached the CLI");
    assert!(
        !seen.contains(&mac.owner),
        "the owner's token reached the CLI"
    );
    assert!(
        !seen.contains("ARK_SECRETS_KEY"),
        "the secrets key reached the CLI"
    );
    assert!(
        !seen.contains("ARK_ACCOUNT"),
        "an account credential reached the CLI"
    );
    std::env::remove_var("ARK_SECRETS_KEY");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_conversation_stays_on_its_lender() {
    let _one = ONE.lock().await;
    let fake = Fake::new("sticky", "Answered. All of it.");
    let hub = hub().await;
    let first = mac(&hub, "first").await;
    let (_, done) = send(&hub.host, "one").await;
    assert_eq!(done["ok"], true, "{done}");
    let before = fake.starts() as u64;
    assert_eq!(lent_today(&first).await, before);
    // A computer that dialed later is the newest, but this chat stays where it was served.
    let second = mac(&hub, "second").await;
    let (_, done) = send(&hub.host, "two").await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(
        lent_today(&second).await,
        0,
        "the same chat stays on its lender"
    );
    assert!(lent_today(&first).await > before);
    // A new chat goes to the newest.
    hub.host.call("new_session", json!({})).await.unwrap();
    let (_, done) = send(&hub.host, "three").await;
    assert_eq!(done["ok"], true, "{done}");
    assert!(
        lent_today(&second).await >= 1,
        "a new chat goes to the newest"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lent_call_ends_when_the_hub_closes_it() {
    let _one = ONE.lock().await;
    let fake = Fake::new("cancel", "never");
    std::fs::write(fake.dir.join("hang"), "").unwrap();
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let rx = hub
        .host
        .links()
        .lend("mac", &call_body("claude"))
        .await
        .unwrap();
    assert!(
        until(20, async || !fake.read("pid").trim().is_empty()).await,
        "the CLI started"
    );
    let pid: i32 = fake.read("pid").trim().parse().unwrap();
    assert!(mac.host.busy(), "the computer is lending");
    drop(rx);
    let alive = |pid: i32| {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    assert!(
        until(8, async || !alive(pid)).await,
        "the CLI ended with the call, before any ping could tell"
    );
    assert!(
        until(8, async || !mac.host.busy()).await,
        "and the computer is free"
    );
    assert_eq!(
        lent_today(&mac).await,
        1,
        "a call counts when it starts, so a closed one is counted too"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_calls_at_once_never_pass_the_daily_cap() {
    let _one = ONE.lock().await;
    let fake = Fake::new("race", "never");
    std::fs::write(fake.dir.join("hang"), "").unwrap();
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 86_400;
    mac.engine
        .store
        .put_record(
            "lend",
            "count",
            "",
            &json!({ "day": today, "n": 299, "last_ms": 1 }),
        )
        .unwrap();
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    let call = call_body("claude");
    mac.host.call("lend_offers", json!({})).await.unwrap();
    let (one, two) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(4), events(&as_hub, &call)),
        tokio::time::timeout(Duration::from_secs(4), events(&as_hub, &call)),
    );
    let refused = [one, two]
        .into_iter()
        .filter_map(|answered| answered.ok())
        .map(|answered| error_code(&answered.unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(
        refused,
        vec![Some(code::BUSY.to_string())],
        "one call took the last place and the other was refused at once"
    );
    assert_eq!(lent_today(&mac).await, 300);
    assert_eq!(fake.starts(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_lends_only_the_models_the_computer_offers() {
    let _one = ONE.lock().await;
    let fake = Fake::new("models", "Hello. Whole.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    let offers = mac.host.call("lend_offers", json!({})).await.unwrap();
    let claude = offers
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["provider"] == "claude")
        .unwrap_or_else(|| panic!("no Claude offer: {offers}"));
    let offered = &claude["models"][0];
    let id = offered["id"].as_str().unwrap().to_string();
    for model in [
        "not-a-model".to_string(),
        String::new(),
        format!("{id}@not-an-effort"),
        format!("{id}@"),
    ] {
        let mut call = call_body("claude");
        call.model = model.clone();
        let answered = events(&as_hub, &call).await.unwrap();
        assert_eq!(
            error_code(&answered).as_deref(),
            Some(code::NOT_LENT),
            "`{model}`"
        );
    }
    assert_eq!(fake.starts(), 0, "none of those ran a CLI");
    assert_eq!(lent_today(&mac).await, 0);
    let mut models = vec![id.clone()];
    if let Some(effort) = offered["efforts"][0].as_str() {
        models.push(format!("{id}@{effort}"));
    }
    for model in models {
        let mut call = call_body("claude");
        call.model = model.clone();
        let answered = events(&as_hub, &call).await.unwrap();
        assert!(
            matches!(answered.last(), Some(Event::Done(_))),
            "`{model}`: {answered:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lending_stops_after_the_daily_cap() {
    let _one = ONE.lock().await;
    let fake = Fake::new("cap", "unused");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 86_400;
    mac.engine
        .store
        .put_record(
            "lend",
            "count",
            "",
            &json!({ "day": today, "n": 300, "last_ms": 1 }),
        )
        .unwrap();
    assert_eq!(lent_today(&mac).await, 300);
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    let answered = events(&as_hub, &call_body("claude")).await.unwrap();
    match answered.last() {
        Some(Event::Error { code, words }) => {
            assert_eq!(code, lent::code::BUSY);
            assert_eq!(words, "Lent enough for today");
        }
        other => panic!("not refused: {other:?}"),
    }
    assert_eq!(fake.starts(), 0);
    // A chat on the hub says so in words.
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["error"], "mac has lent enough for today.");
    // Yesterday's count is not today's.
    mac.engine
        .store
        .put_record(
            "lend",
            "count",
            "",
            &json!({ "day": today - 1, "n": 300, "last_ms": 1 }),
        )
        .unwrap();
    assert_eq!(lent_today(&mac).await, 0);
}

// Two people on one shared ARK (one AI sign-in): a lent sign-in answers only what this ARK
// knows its owner started, and only the owner's computers lend it.

const NOT_YOURS: &str = "cannot tell that you are";

/// An operation on the hub's own project.
async fn project_op(hub: &Hub, operation: &str, input: Value) -> Value {
    let location = hub.host.call("summary", json!({})).await.unwrap()["location"].clone();
    json!({
        "ref": { "location": location, "kind": "project", "id": "" },
        "operation": { "kind": operation, "input": input },
    })
}

/// [`project_op`], sent by the owner's window.
async fn owner_op(hub: &Hub, operation: &str, input: Value) -> Value {
    let op = project_op(hub, operation, input).await;
    let answer = hub.owner.call("resource", op).await;
    answer.unwrap_or_else(|e| panic!("{operation}: {e}"))
}

async fn cloud_agent(hub: &Hub) {
    owner_op(
        hub,
        "spawn_agent",
        json!({ "spec": { "name": "cloud", "title": "Cloud" } }),
    )
    .await;
}

/// The record of `task` on the hub once it has ended.
async fn ended(hub: &Hub, task: &Value) -> String {
    let mut last = String::new();
    let over = until(30, async || {
        last = owner_op(hub, "task", json!({ "task": task }))
            .await
            .to_string();
        last.contains(r#""state":"done""#) || last.contains(r#""state":"failed""#)
    })
    .await;
    assert!(over, "the task ends: {last}");
    last
}

/// Refused work ends at once, with one line, and is not tried again.
fn refused_at_once(record: &str) {
    assert!(record.contains(r#""state":"failed""#), "{record}");
    assert!(record.contains(NOT_YOURS), "{record}");
    let what_to_do = "If this is a schedule you made before, make it again.";
    assert!(record.contains(what_to_do), "{record}");
    assert!(record.contains(r#""attempts":1,"#), "{record}");
}

/// An operation the computer `mac` asks of the hub's project.
async fn op_from(mac: &Mac, operation: &str, input: Value) -> anyhow::Result<Value> {
    op_on(mac, "project", "", operation, input).await
}

/// [`op_from`] on one resource of the hub's agent.
async fn op_on(
    mac: &Mac,
    kind: &str,
    id: &str,
    operation: &str,
    input: Value,
) -> anyhow::Result<Value> {
    let mut row = Value::Null;
    let listed = until(40, async || {
        let rows = mac
            .host
            .call("agents", json!({ "all": true }))
            .await
            .unwrap();
        row = rows
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["name"] == "cloud"))
            .cloned()
            .unwrap_or_default();
        !row.is_null()
    })
    .await;
    assert!(listed, "the computer sees the cloud agent");
    let chat = json!({
        "session": row["location"]["session"],
        "ref": { "location": row["location"], "kind": kind, "id": id },
        "operation": { "kind": operation, "input": input },
    });
    let links = mac.host.links();
    links.chat("127.0.0.1", "chat_resource", chat).await
}

/// A task the computer `mac` gives the hub's agent.
async fn sent_from(mac: &Mac, id: &str) -> Value {
    let input = json!({ "agent": "cloud", "request_id": id, "task": { "objective": "hi" } });
    op_from(mac, "submit_task", input).await.unwrap()["task"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_teammate_is_offered_nothing_lent_and_its_request_is_refused() {
    let _one = ONE.lock().await;
    let fake = Fake::new("teammate", "Hello from the owner's Claude.");
    let hub = hub().await;
    cloud_agent(&hub).await;
    let owner = mac(&hub, "mac").await;
    let teammate = mac_of(&hub, "teammate", Some(TEAMMATE)).await;

    let lent = |models: Value| {
        models
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["provider"] == "lent")
    };
    let mine = hub.owner.call("models", json!({})).await.unwrap();
    assert!(lent(mine), "the owner is offered the lent sign-in");
    let theirs = serving(true, hub.host.call("models", json!({})))
        .await
        .unwrap();
    assert!(!lent(theirs), "another computer is offered nothing lent");

    refused_at_once(&ended(&hub, &sent_from(&teammate, "hi").await).await);
    assert_eq!(fake.starts(), 0, "the owner's CLI never ran");
    assert_eq!(lent_today(&owner).await, 0);

    // The owner's computer gives the same agent the same work: it runs.
    let record = ended(&hub, &sent_from(&owner, "mine").await).await;
    assert!(record.contains(r#""state":"done""#), "{record}");
    assert_eq!(lent_today(&owner).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_owners_schedule_runs_and_a_teammates_and_unknown_work_do_not() {
    let _one = ONE.lock().await;
    let fake = Fake::new("starters", "Hello from the owner's Claude.");
    let hub = hub().await;
    cloud_agent(&hub).await;
    let owner = mac(&hub, "mac").await;

    // Nobody said who this is for.
    let unknown = ark_sdk::prelude::ark_model::build("lent", Some("claude:sonnet".into())).unwrap();
    let refused = unknown
        .complete("", &[Message::user("hi")], &[])
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains(NOT_YOURS), "{refused}");

    let schedule =
        json!({ "agent": "cloud", "objective": "report", "when": { "every_minutes": 60 } });
    // Made by another person: refused, even when the owner runs it now.
    let op = project_op(&hub, "schedule_set", schedule.clone()).await;
    let theirs = serving(true, hub.host.call("resource", op)).await.unwrap();
    let run = owner_op(&hub, "schedule_run", json!({ "schedule": theirs["id"] })).await;
    refused_at_once(&ended(&hub, &run["task"]).await);
    assert_eq!(fake.starts(), 0, "no CLI ran for either");

    let mine = owner_op(&hub, "schedule_set", schedule).await;
    let run = owner_op(&hub, "schedule_run", json!({ "schedule": mine["id"] })).await;
    let record = ended(&hub, &run["task"]).await;
    assert!(record.contains(r#""state":"done""#), "{record}");
    assert_eq!(lent_today(&owner).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_group_answers_the_owner_from_their_sign_in_and_not_another_person() {
    let _one = ONE.lock().await;
    let fake = Fake::new("group", "Hello from the owner's Claude.");
    let hub = hub().await;
    cloud_agent(&hub).await;
    owner_op(
        &hub,
        "spawn_agent",
        json!({ "spec": { "name": "second", "title": "Second" } }),
    )
    .await;
    let owner = mac(&hub, "mac").await;
    let summary = hub.host.call("summary", json!({})).await.unwrap();
    let project = summary["location"]["project"].clone();
    let group = hub
        .host
        .call(
            "group_create",
            json!({ "name": "both", "members": [
                { "project": project, "agent": "cloud" },
                { "project": project, "agent": "second" },
            ] }),
        )
        .await
        .unwrap();
    let post = json!({ "id": group["id"], "text": "@cloud hi" });
    let messages = async || {
        hub.host
            .call("group_messages", json!({ "id": group["id"] }))
            .await
            .unwrap()
            .to_string()
    };

    serving(true, hub.host.call("group_send", post.clone()))
        .await
        .unwrap();
    assert!(
        until(30, async || messages().await.contains(NOT_YOURS)).await,
        "{}",
        messages().await
    );
    assert_eq!(fake.starts(), 0);

    hub.owner.call("group_send", post).await.unwrap();
    assert!(
        until(30, async || messages()
            .await
            .contains("Hello from the owner's Claude."))
        .await,
        "{}",
        messages().await
    );
    assert!(lent_today(&owner).await >= 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn only_the_owners_computers_lend_to_their_chats() {
    let _one = ONE.lock().await;
    let fake = Fake::new("lenders", "Hello from a Claude.");
    let hub = hub().await;
    let teammate = mac_of(&hub, "teammate", Some(TEAMMATE)).await;
    // It names itself as the owner's account; its code named nobody.
    let claims = mac_of(&hub, OWNER, None).await;

    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], false, "{done}");
    assert!(done.to_string().contains(NO_LENDER), "{done}");
    assert_eq!(fake.starts(), 0);
    assert_eq!(lent_today(&teammate).await, 0);
    assert_eq!(lent_today(&claims).await, 0);

    let owner = mac(&hub, "mac").await;
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(lent_today(&owner).await, 1);
    assert_eq!(lent_today(&teammate).await, 0);
    assert_eq!(lent_today(&claims).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_teammates_computer_does_not_run_or_resume_the_owners_schedule_on_their_plan() {
    let _one = ONE.lock().await;
    let fake = Fake::new("their-run", "Hello from the owner's Claude.");
    let hub = hub().await;
    cloud_agent(&hub).await;
    let owner = mac(&hub, "mac").await;
    let teammate = mac_of(&hub, "teammate", Some(TEAMMATE)).await;
    let schedule =
        json!({ "agent": "cloud", "objective": "report", "when": { "every_minutes": 60 } });
    let id = owner_op(&hub, "schedule_set", schedule).await["id"].clone();
    let this = json!({ "schedule": id });

    let run = op_from(&teammate, "schedule_run", this.clone())
        .await
        .unwrap();
    refused_at_once(&ended(&hub, &run["task"]).await);
    assert_eq!(fake.starts(), 0, "the owner's CLI never ran");

    owner_op(&hub, "schedule_pause", this.clone()).await;
    let resumed = op_from(&teammate, "schedule_resume", this.clone()).await;
    let refused = resumed.unwrap_err().to_string();
    assert!(refused.contains("only the person who made"), "{refused}");

    // From the owner's other computer both go.
    op_from(&owner, "schedule_resume", this.clone())
        .await
        .unwrap();
    let run = op_from(&owner, "schedule_run", this).await.unwrap();
    let record = ended(&hub, &run["task"]).await;
    assert!(record.contains(r#""state":"done""#), "{record}");
    assert_eq!(lent_today(&owner).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_ticket_the_owner_gives_an_agent_runs_on_their_sign_in() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("ticket", "Hello from the owner's Claude.");
    let hub = hub().await;
    cloud_agent(&hub).await;
    let owner = mac(&hub, "mac").await;
    let ticket = owner_op(&hub, "board_add", json!({ "title": "write it" })).await;
    let give = json!({ "item": ticket["id"], "agent": "cloud" });
    let given = owner_op(&hub, "board_give", give).await;
    let record = ended(&hub, &given["task"]).await;
    assert!(record.contains(r#""state":"done""#), "{record}");
    assert_eq!(lent_today(&owner).await, 1);
}

/// The owner gives the code of their window to a teammate too, so it names nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_computer_that_joined_with_the_windows_code_lends_nothing_and_is_nobodys() {
    let _one = ONE.lock().await;
    let fake = Fake::new("window-code", "Hello from the owner's Claude.");
    let hub = hub().await;
    cloud_agent(&hub).await;
    let shown = hub.owner.call("computer_invite", json!({})).await.unwrap();
    let teammate = joined_with(&hub, "teammate", shown["code"].as_str().unwrap()).await;
    let (_, done) = send(&hub.host, "hi").await;
    assert!(done.to_string().contains(NO_LENDER), "{done}");
    assert_eq!(lent_today(&teammate).await, 0);

    let owner = mac(&hub, "mac").await;
    let schedule =
        json!({ "agent": "cloud", "objective": "report", "when": { "every_minutes": 60 } });
    let id = owner_op(&hub, "schedule_set", schedule).await["id"].clone();
    let run = op_from(&teammate, "schedule_run", json!({ "schedule": id }))
        .await
        .unwrap();
    refused_at_once(&ended(&hub, &run["task"]).await);
    assert_eq!(fake.starts(), 0, "what it asks for is not the owner's");
    assert_eq!(lent_today(&owner).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_owners_computer_that_joins_again_with_the_windows_code_stays_theirs() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("window-again", "Hello from the owner's Claude.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let before = place_of(&mac);
    let shown = hub.owner.call("computer_invite", json!({})).await.unwrap();
    let secrets = FileSecrets::in_store(mac.dir.path()).unwrap();
    let code = shown["code"].as_str().unwrap();
    let after = ark_ui::dial::join(mac.dir.path(), &secrets, &hub.url, code, "mac")
        .await
        .unwrap();
    assert_eq!(after.computer, before.computer);
    assert!(until(30, async || live_id(&hub, &before.credential).is_none()).await);
    assert!(answers(&hub, "mac").await);
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(lent_today(&mac).await, 1);
}

fn place_of(mac: &Mac) -> ark_ui::dial::Membership {
    let secrets = FileSecrets::in_store(mac.dir.path()).unwrap();
    ark_ui::dial::membership(mac.dir.path(), &secrets).expect("it joined")
}

/// `mac` joins `hub` again as `name` with a code for `account`.
async fn rejoin(
    hub: &Hub,
    mac: &Mac,
    name: &str,
    account: &str,
) -> anyhow::Result<ark_ui::dial::Membership> {
    let secrets = FileSecrets::in_store(mac.dir.path()).unwrap();
    let code = ark_ui::computers::invite_for(hub.dir.path(), name, account).unwrap();
    ark_ui::dial::join(mac.dir.path(), &secrets, &hub.url, &code, name).await
}

async fn computer_names(hub: &Hub) -> Vec<String> {
    let v = hub.owner.call("computers", json!({})).await.unwrap();
    let rows = v["computers"].as_array().unwrap();
    let name = |c: &Value| c["name"].as_str().unwrap().to_string();
    rows.iter().map(name).collect()
}

/// The hub reaches the computer it calls `name` with the token it keeps, within 30 s.
async fn answers(hub: &Hub, name: &str) -> bool {
    until(30, async || {
        let links = hub.host.links();
        let (address, token) = links.page(name).unwrap();
        let asked = json!({ "origin": "elsewhere" });
        let call = Client::new(&address, &token)
            .call("hub_agents", asked)
            .await;
        call.is_ok() && links.state(name) == Some(ark_interact::links::State::Ok)
    })
    .await
}

fn live_id(hub: &Hub, credential: &str) -> Option<String> {
    match Tokens::in_store(hub.dir.path()).check_computer(credential) {
        ark_ui::access::ComputerCheck::Live(id) => Some(id),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_computer_from_before_accounts_is_asked_to_join_again_and_then_lends_in_its_place() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("again", "Hello from the owner's Claude.");
    let hub = hub().await;
    let mac = mac_of(&hub, "mac", None).await;
    let (_, done) = send(&hub.host, "hi").await;
    assert!(done.to_string().contains(NO_LENDER), "{done}");
    let asked = until(10, async || place_of(&mac).join_again).await;
    assert!(asked, "the hub asks it to join again");
    let before = place_of(&mac);

    let after = rejoin(&hub, &mac, "another name", OWNER).await.unwrap();
    assert_eq!(after.computer, before.computer, "its id");
    assert_eq!(computer_names(&hub).await, ["mac"], "its name, once");
    assert_eq!(live_id(&hub, &after.credential), Some(before.computer));
    let kept = mac.tokens.list().unwrap();
    assert!(kept.iter().all(|t| t.name != before.token_name));

    let ended = until(30, async || live_id(&hub, &before.credential).is_none()).await;
    assert!(ended, "the old one ends when the new one dials");
    assert!(answers(&hub, "mac").await);
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(lent_today(&mac).await, 1);
    let place = place_of(&mac);
    assert!(!place.join_again && !place.removed, "nothing more is asked");

    // And again, now with the account kept.
    let third = rejoin(&hub, &mac, "mac", OWNER).await.unwrap();
    assert_eq!(third.computer, after.computer);
    assert_eq!(computer_names(&hub).await, ["mac"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_teammate_never_takes_the_place_of_the_owners_computer() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("takeover", "Hello from the owner's Claude.");
    let hub = hub().await;
    let owner = mac(&hub, "mac").await;
    let place = place_of(&owner);
    let tries = [
        ("its name", String::new()),
        ("its id", place.computer.clone()),
        ("a made up credential", format!("arkc_{}", "a".repeat(43))),
        ("its credential", place.credential.clone()),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (i, (what, was)) in tries.into_iter().enumerate() {
        let token = Tokens::in_store(dir.path())
            .create_hub(&format!("hub {i}"))
            .unwrap();
        let code = ark_ui::computers::invite_for(hub.dir.path(), "mac", TEAMMATE).unwrap();
        let answer: Value = reqwest::Client::new()
            .post(format!("{}{}", hub.url, ark_ui::dial::JOIN_PATH))
            .json(&json!({ "code": code, "name": "mac", "token": token, "was": was }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(answer["computer"], json!(place.computer), "{what}");
        assert_eq!(answer["name"], json!(format!("mac {}", i + 2)), "{what}");
        assert_eq!(
            live_id(&hub, &place.credential).as_ref(),
            Some(&place.computer),
            "{what}"
        );
    }
    assert!(answers(&hub, "mac").await, "the owner's token is kept");
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(lent_today(&owner).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_join_that_fails_leaves_the_place_a_computer_had() {
    let _one = ONE.lock().await;
    let _fake = Fake::new("failed-join", "Hello from the owner's Claude.");
    let hub = hub().await;
    let mac = mac(&hub, "mac").await;
    let before = place_of(&mac);
    let secrets = FileSecrets::in_store(mac.dir.path()).unwrap();
    let wrong = ark_ui::dial::join(mac.dir.path(), &secrets, &hub.url, "AAAA-AAAA", "mac").await;
    assert!(wrong.is_err());
    assert_eq!(place_of(&mac), before);
    assert!(answers(&hub, "mac").await);
    let (_, done) = send(&hub.host, "hi").await;
    assert_eq!(done["ok"], true, "{done}");
}

/// A phone's message that waits behind a chat's work is taken up later, by nobody's call.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_message_from_the_owners_phone_that_waited_is_the_owners() {
    use sha2::{Digest, Sha256};
    let _one = ONE.lock().await;
    let _fake = Fake::new("phone-waits", "Hello from the owner's Claude.");
    let hub = hub().await;
    let owner = mac(&hub, "mac").await;
    let phone = Tokens::in_store(hub.dir.path())
        .issue_external_client("Owner", "Phone", "phone", Duration::from_secs(3600))
        .unwrap();
    let work = json!({
        "request_id": "general",
        "target": { "kind": "general", "model": null },
        "task": { "objective": "first" },
    });
    let receipt = owner_op(&hub, "work_admit", work).await;
    let client = reqwest::Client::new();
    let base = format!("{}/client/v1", hub.url);
    let hello = client
        .get(format!("{base}/hello"))
        .bearer_auth(&phone.token);
    let hello: Value = hello.send().await.unwrap().json().await.unwrap();
    let input = json!({ "body": "and then", "attachmentIds": [] });
    let digest = Sha256::digest(serde_json::to_vec(&input).unwrap());
    let change = json!({
        "epoch": hello["mutationEpoch"],
        "counter": "1",
        "operation": "chat.send",
        "target": receipt["conversation"],
        "inputDigest": format!("{digest:x}"),
        "input": input,
    });
    let sent = client.post(format!("{base}/mutations"));
    let sent = sent.bearer_auth(&phone.token).json(&change);
    let sent: Value = sent.send().await.unwrap().json().await.unwrap();
    assert_eq!(sent["status"], "accepted", "{sent}");
    assert_eq!(lent_today(&owner).await, 0);

    owner_op(&hub, "work_execute", json!({ "receipt": receipt["id"] })).await;
    assert!(
        until(30, async || lent_today(&owner).await == 2).await,
        "both ran on the owner's sign-in: {}",
        lent_today(&owner).await
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_teammates_computer_opens_no_terminal_or_browser_on_the_owners_runtime() {
    let _one = ONE.lock().await;
    let hub = hub().await;
    cloud_agent(&hub).await;
    let owner = mac(&hub, "mac").await;
    let teammate = mac_of(&hub, "ana", Some(TEAMMATE)).await;

    // The owner's own computer works as before.
    let opened = op_on(&owner, "terminal", "", "terminal_open", json!({}))
        .await
        .unwrap();
    let id = opened["ref"]["id"].as_str().unwrap().to_string();
    let generation = opened["generation"].clone();
    let write = json!({ "data": "true\r" });
    op_on(&owner, "terminal", &id, "terminal_write", write.clone())
        .await
        .unwrap();
    op_on(&owner, "browser", "", "browser_snapshot", json!({}))
        .await
        .unwrap();

    let read = json!({ "generation": generation, "after": 0 });
    for (kind, id, operation, input) in [
        ("terminal", "", "terminal_open", json!({})),
        ("terminal", id.as_str(), "terminal_write", write),
        ("terminal", id.as_str(), "terminal_read", read),
        ("terminal", id.as_str(), "terminal_close", json!({})),
        ("browser", "", "browser_snapshot", json!({})),
    ] {
        let answer = op_on(&teammate, kind, id, operation, input).await;
        let error = answer.expect_err(operation).to_string();
        assert!(error.contains("only its owner"), "{operation}: {error}");
    }
    // The rest of the team's work is still theirs to do.
    op_from(&teammate, "agents", json!({})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_runtime_that_is_not_ark_cloud_borrows_nothing_until_the_person_says_so() {
    let _one = ONE.lock().await;
    let fake = Fake::new("not-mine", "unused");
    let hub = hub().await;
    // A teammate's computer, on a self-hosted runtime whose admin asks it for a reply.
    let code = ark_ui::computers::invite_for(hub.dir.path(), "ana", TEAMMATE).unwrap();
    let ana = joined_as_is(&hub, "ana", &code).await;
    let as_hub = Client::new(
        &hub.host.links().page("ana").unwrap().0,
        &hub_token(&hub, "ana"),
    );
    let answered = events(&as_hub, &call_body("claude")).await.unwrap();
    assert_eq!(error_code(&answered).as_deref(), Some(code::NOT_LENT));
    assert_eq!(fake.starts(), 0, "no CLI ran");
    assert_eq!(lent_today(&ana).await, 0);
    let status = ana.host.call("lend_sign_ins", json!({})).await.unwrap();
    assert_eq!(status["on"], false, "{status}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_lent_call_tells_the_asker_nothing_of_the_computer() {
    let _one = ONE.lock().await;
    let fake = Fake::new("fails", "unused");
    let hub = hub().await;
    let _mac = mac(&hub, "mac").await;
    std::fs::write(fake.dir.join("fail"), "").unwrap();
    let as_hub = Client::new(
        &hub.host.links().page("mac").unwrap().0,
        &hub_token(&hub, "mac"),
    );
    let answered = events(&as_hub, &call_body("claude")).await.unwrap();
    assert_eq!(error_code(&answered).as_deref(), Some(code::FAILED));
    let said = format!("{answered:?}");
    assert!(!said.contains("sk-secret-detail"), "{said}");
    assert!(!said.contains("/Users/owner"), "{said}");
}
