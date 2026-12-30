//! Checking one provider's models asks only that provider: a move waits 8 s for the answer.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

#[tokio::test]
async fn one_providers_list_runs_no_other_program() {
    let dir = tempfile::tempdir().unwrap();
    let (claude, asked) = (dir.path().join("claude"), dir.path().join("asked"));
    std::fs::write(&claude, format!("#!/bin/sh\ntouch '{}'\n", asked.display())).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("ARK_CLAUDE_BIN", &claude);
    std::env::set_var("OLLAMA_HOST", "http://127.0.0.1:1");
    let got = ark_model::catalog_of("ollama").await;
    let providers: Vec<_> = got.iter().map(|b| b.provider.as_str()).collect();
    assert_eq!(providers, ["ollama"]);
    assert!(!asked.exists(), "claude was asked");
}
