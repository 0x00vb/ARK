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
        "#!/bin/sh\nif [ \"$3\" = auth ]; then\n  if [ -n \"$ANTHROPIC_API_KEY\" ]; then echo '{{\"loggedIn\":true,\"authMethod\":\"api_key\"}}'; else echo '{without_key}'; fi\n  exit 0\nfi\necho \"key=${{ANTHROPIC_API_KEY:-none}}\" > '{}'\nexit 1\n",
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
    std::fs::write(&path, &script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let model = CliModel::new(Cli::Codex, "gpt-5").with_program(path.clone());
    let _ = model.complete("", &[Message::user("hi")], &[]).await;
    assert_eq!(std::fs::read_to_string(&seen).unwrap().trim(), "key=none");

    // A status that says nothing readable keeps the key out; "Not logged in" lets it in.
    // (Same test: the environment is the whole process's.)
    for (answer, expected) in [
        ("echo crashed >&2; exit 1", "key=none"),
        ("echo 'Not logged in' >&2; exit 1", "key=not-a-key"),
    ] {
        let now = script.replace("echo 'Logged in using ChatGPT' >&2; exit 0", answer);
        std::fs::write(&path, now).unwrap();
        let model = CliModel::new(Cli::Codex, "gpt-5").with_program(path.clone());
        let _ = model.complete("", &[Message::user("hi")], &[]).await;
        let got = std::fs::read_to_string(&seen).unwrap();
        assert_eq!(got.trim(), expected, "{answer}");
    }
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

    // A gateway's token reads like a plan's sign-in and is billed by the use: not a plan.
    // (Same test: the environment is the whole process's.)
    std::env::set_var("ANTHROPIC_AUTH_TOKEN", "not-a-token");
    let dir = tempfile::tempdir().unwrap();
    let path = program(dir.path(), true);
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, script.replace("claude.ai", "oauth_token")).unwrap();
    let model = CliModel::new(Cli::Claude, "sonnet").with_program(path);
    let _ = model.complete("", &[Message::user("hi")], &[]).await;
    let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
    assert_eq!(seen.trim(), "key=not-a-key", "a gateway token");
    std::env::remove_var("ANTHROPIC_AUTH_TOKEN");

    // A sign-in that cannot be checked in time does not let the key through.
    let dir = tempfile::tempdir().unwrap();
    let path = program(dir.path(), true);
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        script.replace("= auth ]; then", "= auth ]; then exec sleep 25"),
    )
    .unwrap();
    let model = CliModel::new(Cli::Claude, "sonnet").with_program(path);
    let _ = model.complete("", &[Message::user("hi")], &[]).await;
    let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
    assert_eq!(seen.trim(), "key=none", "an unchecked sign-in");

    // Anthropic's own address is no gateway, and a claude.ai sign-in keeps to its plan at any.
    for (url, method, expected) in [
        ("https://api.anthropic.com/", "claude.ai", "key=none"),
        ("https://API.anthropic.com:443/", "oauth_token", "key=none"),
        ("https://api.anthropic.com", "oauth_token", "key=none"),
        ("https://gateway.example", "claude.ai", "key=none"),
        ("https://gateway.example", "oauth_token", "key=not-a-key"),
    ] {
        std::env::set_var("ANTHROPIC_BASE_URL", url);
        let dir = tempfile::tempdir().unwrap();
        let path = program(dir.path(), true);
        let script = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, script.replace("claude.ai", method)).unwrap();
        let model = CliModel::new(Cli::Claude, "sonnet").with_program(path);
        let _ = model.complete("", &[Message::user("hi")], &[]).await;
        let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
        assert_eq!(seen.trim(), expected, "{url} {method}");
    }
    std::env::remove_var("ANTHROPIC_BASE_URL");

    // A status command that answers nothing readable does not let the key through.
    let dir = tempfile::tempdir().unwrap();
    let path = program(dir.path(), true);
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        script.replace("= auth ]; then", "= auth ]; then echo crashed; exit 1"),
    )
    .unwrap();
    let model = CliModel::new(Cli::Claude, "sonnet").with_program(path);
    let _ = model.complete("", &[Message::user("hi")], &[]).await;
    let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
    assert_eq!(seen.trim(), "key=none", "an unreadable answer");
}
