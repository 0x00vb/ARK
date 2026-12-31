//! What ARK chooses (ADR 0187).

use ark_model::pick::{chain, pick, Wanted, Work};
use ark_model::{Backend, BackendKind};

fn backend(provider: &str, kind: BackendKind, ready: bool, models: &[&str]) -> Backend {
    Backend {
        provider: provider.into(),
        label: provider.into(),
        identity: None,
        kind,
        ready,
        detail: String::new(),
        fix: None,
        models: models.iter().map(|m| m.to_string()).collect(),
        model_options: vec![],
        step: None,
    }
}

fn connected() -> Vec<Backend> {
    use BackendKind::*;
    vec![
        backend("claude", Subscription, true, &["fable", "sonnet", "opus"]),
        backend("codex", Subscription, true, &["gpt-5"]),
        backend(
            "opencode",
            Subscription,
            true,
            &["opencode-go/glm-5.3", "opencode-go/deepseek-v4.1-flash"],
        ),
        backend("ollama", Local, true, &["qwen3:4b"]),
        backend("anthropic", Api, true, &["claude-opus-5"]),
        backend("claude~work", Subscription, true, &["opus"]),
    ]
}

fn wanted(work: Option<Work>, never: &[&str], only: &[&str]) -> Wanted {
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect();
    Wanted {
        work,
        never: words(never),
        only: words(only),
    }
}

#[test]
fn each_kind_of_work_has_its_chain() {
    use Work::*;
    // After the preferred models comes one of every other provider, local last.
    const SONNET: &[&str] = &[
        "claude:sonnet",
        "codex:gpt-5",
        "opencode:opencode-go/glm-5.3",
        "ollama:qwen3:4b",
    ];
    const SIMPLE: &[&str] = &[
        "opencode:opencode-go/deepseek-v4.1-flash",
        "claude:sonnet",
        "codex:gpt-5",
        "ollama:qwen3:4b",
    ];
    for (work, never, only, expected) in [
        (
            Some(Plan),
            &[][..],
            &[][..],
            &[
                "claude:opus",
                "claude:sonnet",
                "codex:gpt-5",
                "opencode:opencode-go/glm-5.3",
                "ollama:qwen3:4b",
            ][..],
        ),
        (Some(Build), &[], &[], SONNET),
        (Some(Simple), &[], &[], SIMPLE),
        (Some(Audit), &[], &[], SIMPLE),
        (Some(Audit), &["deepseek"], &[], SONNET),
        (None, &[], &[], SONNET),
        (Some(Plan), &["opus"], &[], SONNET),
        (Some(Plan), &["claude"], &[], &SONNET[1..]),
        (Some(Build), &[], &["ollama"], &["ollama:qwen3:4b"]),
        (Some(Plan), &[], &["anthropic"], &[]),
    ] {
        assert_eq!(
            pick(&wanted(work, never, only), &connected(), &[]),
            expected,
            "{work:?} never {never:?} only {only:?}"
        );
    }
}

#[test]
fn pay_per_use_fable_and_what_is_not_ready_are_never_picked() {
    let none = [
        backend("claude", BackendKind::Subscription, true, &["fable"]),
        backend("codex", BackendKind::Subscription, false, &["gpt-5"]),
        backend("anthropic", BackendKind::Api, true, &["claude-opus-5"]),
    ];
    assert!(pick(&wanted(Some(Work::Plan), &[], &[]), &none, &[]).is_empty());
}

// The only test here that sets the environment: this file is a process of its own.
#[test]
fn the_env_fallback_is_held_to_never_and_only() {
    std::env::set_var(
        "ARK_MODEL_FALLBACK",
        "claude:fable,anthropic:claude-opus-5,codex:gpt-5,ollama:qwen3:4b",
    );
    let build = Some(Work::Build);
    assert_eq!(
        chain(&wanted(build, &[], &[]), &connected()),
        [
            "claude:sonnet",
            "codex:gpt-5",
            "ollama:qwen3:4b",
            "opencode:opencode-go/glm-5.3"
        ]
    );
    assert_eq!(
        chain(&wanted(build, &["gpt"], &[]), &connected()),
        [
            "claude:sonnet",
            "ollama:qwen3:4b",
            "opencode:opencode-go/glm-5.3"
        ]
    );
    assert_eq!(
        chain(&wanted(build, &[], &["codex"]), &connected()),
        ["codex:gpt-5"]
    );
}
