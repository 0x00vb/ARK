//! `ark.log` says when the runtime opened and closed, and why. Alone in its file: the logger
//! is the process's.

use std::sync::Arc;
use std::time::Duration;

use ark_interact::App;
use ark_sdk::prelude::ark_model::MockProvider;
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Closing};

#[tokio::test(flavor = "multi_thread")]
async fn closing_for_an_update_leaves_an_opened_and_a_closed_line() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("m", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let (host, _) = ArkUi::new(App::new("Test").ark(ark)).open().await.unwrap();
    host.closing(Closing::Update);
    assert!(host.stop(Duration::from_secs(5)).await);

    let log = std::fs::read_to_string(dir.path().join("ark.log")).unwrap();
    let lines: Vec<_> = log
        .lines()
        .filter(|l| l.contains("ark_lifecycle"))
        .collect();
    let version = format!("version={}", env!("CARGO_PKG_VERSION"));
    assert_eq!(lines.len(), 2, "{log}");
    assert!(
        lines[0].contains("runtime opened") && lines[0].contains(&version),
        "{log}"
    );
    assert!(
        lines[1].contains("runtime closed") && lines[1].contains(&version),
        "{log}"
    );
    assert!(lines[1].contains("reason=update"), "{log}");
}
