//! While the app closes to restart itself, no chat turn starts: the page keeps the text as the
//! draft. The gate is the process's, so this file holds the one test that closes it.

use std::sync::Arc;

use ark_interact::App;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, Usage};
use ark_sdk::prelude::*;
use ark_ui::ArkUi;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_the_app_closes_is_refused_and_a_later_one_starts() {
    let dir = tempfile::tempdir().unwrap();
    let provider: Arc<dyn ark_model::Provider> = Arc::new(
        MockProvider::new("m", vec![]).with_fallback(|_| Completion {
            content: "Hello.".into(),
            tool_calls: vec![],
            usage: Usage::default(),
        }),
    );
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let host = ArkUi::new(App::new("Test").ark(ark))
        .open()
        .await
        .unwrap()
        .0;
    let mut events = host.subscribe();

    let restarted = host.restart_when_quiet(|| {
        let sent = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(host.call("send", json!({ "text": "hi" })))
        });
        let error = sent.expect_err("a send was admitted while the app closed");
        assert!(
            format!("{error:#}").contains("ARK is restarting"),
            "{error:#}"
        );
    });
    assert_eq!(restarted, Ok(()));

    host.call("send", json!({ "text": "hi" })).await.unwrap();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(10), events.recv())
            .await
            .expect("the turn never ended")
            .unwrap();
        if event["kind"] == "turn_finished" {
            assert_eq!(event["ok"], true);
            return;
        }
    }
}
