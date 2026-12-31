//! The ARK that serves the page reads the recording, wherever the chat is held.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_interact::App;
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::transcription::{State, Status, TranscriptionProvider};
use ark_ui::{Access, ArkUi};
use base64::Engine as _;
use serde_json::{json, Value};

struct Speech {
    name: &'static str,
    calls: AtomicUsize,
    delay: Duration,
}

#[async_trait::async_trait]
impl TranscriptionProvider for Speech {
    fn state(&self) -> State {
        State::new(Status::Ready)
    }
    async fn prepare(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn transcribe(&self, pcm: Vec<i16>, _: Option<String>) -> anyhow::Result<String> {
        assert_eq!(pcm, vec![123; 1600]);
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.delay).await;
        Ok(self.name.into())
    }
}

fn app(dir: &std::path::Path) -> App {
    App::new("Speech test").ark(
        Ark::builder()
            .store_root(dir)
            .provider(Arc::new(ark_model::MockProvider::new("m", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap(),
    )
}

async fn rpc(url: &str, token: &str, method: &str, params: Value) -> Value {
    ark_os::http::client()
        .post(format!("{url}/rpc"))
        .bearer_auth(token)
        .json(&json!({ "method": method, "params": params }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_is_read_here_whatever_computer_holds_the_chat() {
    let a_dir = tempfile::tempdir().unwrap();
    let b_dir = tempfile::tempdir().unwrap();
    let tokens_b = Tokens::in_store(b_dir.path());
    let link_token = tokens_b.create("origin").unwrap();
    let remote = Arc::new(Speech {
        name: "remote speech",
        calls: AtomicUsize::new(0),
        delay: Duration::ZERO,
    });
    let (_, b_server) = ArkUi::new(app(b_dir.path()))
        .transcription_provider(remote.clone())
        .access(Access::Tokens(tokens_b))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let tokens_a = Tokens::in_store(a_dir.path());
    let token = tokens_a.create("laptop").unwrap();
    let other = tokens_a.create("other device").unwrap();
    let local = Arc::new(Speech {
        name: "local speech",
        calls: AtomicUsize::new(0),
        delay: Duration::ZERO,
    });
    let (a, a_server) = ArkUi::new(app(a_dir.path()))
        .transcription_provider(local.clone())
        .link(
            "vps",
            &format!("http://127.0.0.1:{}", b_server.port),
            &link_token,
        )
        .access(Access::Tokens(tokens_a))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}", a_server.port);
    // The link answers a moment after the server starts.
    let mut placed = a.call("new_session", json!({"place":"vps"})).await;
    for _ in 0..100 {
        if placed.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        placed = a.call("new_session", json!({"place":"vps"})).await;
    }
    placed.expect("a chat held on the other computer");
    let data = base64::engine::general_purpose::STANDARD.encode(
        vec![123i16; 1600]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<u8>>(),
    );
    // The chat's computer answering, then gone.
    for server in [Some(b_server), None] {
        let status = rpc(&url, &token, "dictation_status", json!({})).await;
        assert_eq!(status["result"]["status"], "ready", "{status}");
        let begin = rpc(&url, &token, "dictation_begin", json!({})).await;
        let id = begin["result"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("no upload here: {begin}"));
        let stolen = rpc(
            &url,
            &other,
            "dictation_cancel",
            json!({"id":id,"_dictation_owner":"forged"}),
        )
        .await;
        assert_eq!(stolen["ok"], false, "ownership is transport-authenticated");
        let chunk = rpc(
            &url,
            &token,
            "dictation_chunk",
            json!({"id":id,"index":0,"data":data}),
        )
        .await;
        assert_eq!(chunk["ok"], true, "{chunk}");
        let finished = rpc(&url, &token, "dictation_finish", json!({"id":id})).await;
        assert_eq!(finished["result"]["text"], "local speech", "{finished}");
        drop(server);
    }
    assert_eq!(remote.calls.load(Ordering::SeqCst), 0, "no audio left");

    // ARK 0.90 and older send a chat's recording to the computer that holds it, with these.
    let status = rpc(&url, &token, "dictation_status", json!({"place":""})).await;
    let runtime = status["result"]["runtime"].clone();
    let begin = rpc(
        &url,
        &token,
        "dictation_begin",
        json!({"place":"","runtime":runtime}),
    )
    .await;
    assert_eq!(begin["result"]["runtime"], runtime, "{begin}");
}
