//! The runtime owns the model it starts on (ADR 0142): no guessed local model, the person's last
//! pick kept across a restart, and a connected provider's model when nothing was picked.

use ark_interact::{App, ChannelApprover, Interaction, Start};
use ark_model::Provider;
use ark_sdk::prelude::*;
use std::path::Path;
use std::sync::Arc;

fn open(root: &Path, provider: Option<Arc<dyn Provider>>) -> Interaction {
    let mut builder = Ark::builder().store_root(root);
    if let Some(p) = provider {
        builder = builder.provider(p);
    }
    let (approver, _) = ChannelApprover::channel();
    App::new("Defaults")
        .ark(builder.build().unwrap())
        .open(&Start::default(), Arc::new(approver))
        .unwrap()
        .interaction
}

fn backend(provider: &str, kind: ark_model::BackendKind, models: &[&str]) -> ark_model::Backend {
    ark_model::Backend {
        provider: provider.into(),
        label: provider.into(),
        identity: None,
        kind,
        ready: true,
        detail: String::new(),
        fix: None,
        models: models.iter().map(|m| m.to_string()).collect(),
        model_options: Vec::new(),
        step: None,
        per_use: vec![],
    }
}

/// These tests read "no model named"; a machine that names one in its environment is not that.
fn env_names_a_model() -> bool {
    std::env::var_os("ARK_PROVIDER").is_some()
}

#[test]
fn a_runtime_with_no_model_named_has_none_rather_than_a_guessed_local_one() {
    if env_names_a_model() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let ix = open(root.path(), None);
    assert_eq!(ix.summary().model, "", "not `ollama qwen3:4b-instruct`");
    assert!(!ix.selected_model_ready());
}

#[test]
fn the_persons_pick_is_kept_by_the_runtime_across_a_restart() {
    if env_names_a_model() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let mut ix = open(root.path(), None);
    ix.choose_model("ollama:tiny:1b").unwrap();
    // Opening or sending to a chat with its own model is not a choice: the pick stays.
    ix.switch_model("ollama:other:2b").unwrap();
    assert_eq!(
        ark_interact::default_model::saved(ix.ark().engine()).as_deref(),
        Some("ollama:tiny:1b")
    );
    drop(ix);
    let again = open(root.path(), None);
    assert_eq!(again.summary().model, "ollama tiny:1b");
    assert_eq!(
        ark_interact::default_model::saved(again.ark().engine()).as_deref(),
        Some("ollama:tiny:1b")
    );
    // A model the app gives wins over the saved pick.
    let app = open(
        root.path(),
        Some(Arc::new(ark_model::MockProvider::new("app-model", vec![]))),
    );
    assert_eq!(app.summary().model, "mock app-model");
}

#[test]
fn with_nothing_picked_the_runtime_takes_a_connected_providers_model() {
    if env_names_a_model() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let mut ix = open(root.path(), None);
    let backends = vec![backend(
        "ollama",
        ark_model::BackendKind::Local,
        &["nomic-embed-text", "tiny:1b"],
    )];
    assert_eq!(
        ix.settle_default_model(&backends).unwrap().as_deref(),
        Some("ollama:tiny:1b")
    );
    assert_eq!(ix.summary().model, "ollama tiny:1b");
    // Once there is a model, it is not replaced.
    let other = vec![backend("anthropic", ark_model::BackendKind::Api, &["x"])];
    assert_eq!(ix.settle_default_model(&other).unwrap(), None);
    drop(ix);
    assert_eq!(open(root.path(), None).summary().model, "ollama tiny:1b");
}
