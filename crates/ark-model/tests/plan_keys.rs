//! A key in the environment would take over a plan's sign-in and bill per use.
#![cfg(unix)]

use ark_model::{Cli, CliModel, Message, Provider};
use std::os::unix::fs::PermissionsExt;

/// A stand-in for Claude Code that notes whether a call was given the key.
fn program(dir: &std::path::Path, signed_in: bool) -> std::path::PathBuf {
    let seen = dir.join("seen");
    let without_key = if signed_in {
        r#"{"loggedIn":true,"authMethod":"claude.ai"}"#
    } else {
        r#"{"loggedIn":false}"#
    };
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = auth ]; then\n  if [ -n \"$ANTHROPIC_API_KEY\" ]; then echo '{{\"loggedIn\":true,\"authMethod\":\"api_key\"}}'; else echo '{without_key}'; fi\n  exit 0\nfi\necho \"key=${{ANTHROPIC_API_KEY:-none}}\" > '{}'\nexit 1\n",
        seen.display()
    );
    let path = dir.join("claude");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn codex_is_not_given_its_key_where_chatgpt_is_signed_in() {
    std::env::set_var("CODEX_API_KEY", "not-a-key");
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = app-server ] && exit 1\nif [ \"$1\" = login ]; then echo 'Logged in using ChatGPT' >&2; exit 0; fi\necho \"key=${{CODEX_API_KEY:-none}}\" > '{}'\nexit 1\n",
        seen.display()
    );
    let path = dir.path().join("codex");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let model = CliModel::new(Cli::Codex, "gpt-5").with_program(path);
    let _ = model.complete("", &[Message::user("hi")], &[]).await;
    assert_eq!(std::fs::read_to_string(seen).unwrap().trim(), "key=none");
}

#[tokio::test]
async fn the_key_is_not_passed_where_a_subscription_is_signed_in() {
    std::env::set_var("ANTHROPIC_API_KEY", "not-a-key");
    for (signed_in, expected) in [(true, "key=none"), (false, "key=not-a-key")] {
        let dir = tempfile::tempdir().unwrap();
        let model =
            CliModel::new(Cli::Claude, "sonnet").with_program(program(dir.path(), signed_in));
        let _ = model.complete("", &[Message::user("hi")], &[]).await;
        let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
        assert_eq!(seen.trim(), expected, "signed in: {signed_in}");
    }
}
