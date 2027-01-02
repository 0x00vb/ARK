//! What ARK chooses (ADR 0187).

use ark_model::pick::{chain, pick, Preferences, Wanted, Work};
use ark_model::{Backend, BackendKind};

fn backend(provider: &str, kind: BackendKind, ready: bool, models: &[&str]) -> Backend {
    Backend {
        provider: provider.into(),
        label: provider.into(),
        identity: None,
        kind,
        ready,
        // How each program says a plan is signed in.
        detail: match provider.split('~').next().unwrap_or_default() {
            "claude" => "claude.ai".into(),
            "codex" => "ChatGPT".into(),
            _ => String::new(),
        },
        fix: None,
        models: models.iter().map(|m| m.to_string()).collect(),
        model_options: vec![],
        step: None,
        per_use: vec![],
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
        ..Default::default()
    }
    .under(&owners())
}

/// The owner's rules, as ARK keeps them.
fn owners() -> Preferences {
    let one = |spec: &str| vec![spec.to_string()];
    Preferences {
        plan: one("claude:opus"),
        build: one("claude:sonnet"),
        review: one("claude:haiku"),
        simple: one("opencode:opencode-go/deepseek-v4.1-flash"),
        ..Default::default()
    }
}

#[test]
fn each_kind_of_work_has_its_chain() {
    use Work::*;
    // Preferred, then the usual one, then the simple one, then one of every other provider.
    const DEEP: &str = "opencode:opencode-go/deepseek-v4.1-flash";
    const SONNET: &[&str] = &["claude:sonnet", DEEP, "codex:gpt-5", "ollama:qwen3:4b"];
    const SIMPLE: &[&str] = &[DEEP, "claude:sonnet", "codex:gpt-5", "ollama:qwen3:4b"];
    const PLAN: &[&str] = &[
        "claude:opus",
        "claude:sonnet",
        DEEP,
        "codex:gpt-5",
        "ollama:qwen3:4b",
    ];
    const NO_DEEP: &[&str] = &[
        "claude:sonnet",
        "codex:gpt-5",
        "opencode:opencode-go/glm-5.3",
        "ollama:qwen3:4b",
    ];
    for (work, never, only, expected) in [
        (Some(Plan), &[][..], &[][..], PLAN),
        (Some(Build), &[], &[], SONNET),
        // Haiku is not listed by this Claude: the work goes on to the usual model.
        (Some(Review), &[], &[], SONNET),
        (Some(Simple), &[], &[], SIMPLE),
        (Some(Audit), &[], &[], SIMPLE),
        (Some(Audit), &["deepseek"], &[], NO_DEEP),
        (None, &[], &[], SONNET),
        (Some(Plan), &["opus"], &[], SONNET),
        (
            Some(Plan),
            &["claude"],
            &[],
            &["codex:gpt-5", DEEP, "ollama:qwen3:4b"],
        ),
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
fn with_no_rules_no_model_is_named_by_ark() {
    let plain = Wanted {
        work: Some(Work::Plan),
        ..Default::default()
    }
    .under(&Preferences::default());
    assert_eq!(pick(&plain, &connected(), &[])[0], "claude:sonnet");
}

#[test]
fn pay_per_use_is_picked_only_where_the_person_allowed_it() {
    let mut keyed = backend("claude", BackendKind::Subscription, true, &["sonnet"]);
    keyed.detail = "api_key".into();
    let billed = [
        keyed,
        backend(
            "opencode",
            BackendKind::Subscription,
            true,
            &["openai/gpt-5"],
        ),
        backend("anthropic", BackendKind::Api, true, &["claude-opus-5"]),
        backend("router", BackendKind::Endpoint, true, &["gpt-5"]),
        backend("lent", BackendKind::Lent, true, &["claude:sonnet"]),
    ];
    // With no model named in preferences: only the allowance speaks.
    let mut who = Wanted {
        work: Some(Work::Build),
        ..Default::default()
    };
    assert!(pick(&who, &billed, &[]).is_empty());
    who.paid = vec!["anthropic".into()];
    assert_eq!(pick(&who, &billed, &[]), ["anthropic:claude-opus-5"]);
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

#[test]
fn an_opencode_provider_with_a_key_or_unknown_is_never_taken() {
    use BackendKind::Subscription;
    let models = ["opencode-go/glm-5.3", "openai/gpt-5", "default"];
    let found = [backend("opencode", Subscription, true, &models)];
    let also = ["opencode:openai/gpt-5", "opencode:someone/new"].map(String::from);
    assert_eq!(
        pick(&Wanted::default(), &found, &also),
        ["opencode:opencode-go/glm-5.3"]
    );
}

#[test]
fn a_sign_in_ark_does_not_know_as_a_plan_is_never_taken() {
    use BackendKind::Subscription;
    for (provider, detail) in [
        ("claude", "signed in"),
        ("claude", "api_key"),
        ("codex", "an API key - sk-***"),
        ("codex", "signed in"),
    ] {
        let mut b = backend(provider, Subscription, true, &["sonnet"]);
        b.detail = detail.into();
        assert!(
            pick(&Wanted::default(), &[b], &[]).is_empty(),
            "{provider} {detail}"
        );
    }
}

#[test]
fn the_opencode_go_plan_is_taken_however_it_is_reached() {
    let found = [backend("opencode-go", BackendKind::Api, true, &["glm-5.3"])];
    assert_eq!(
        pick(&Wanted::default(), &found, &[]),
        ["opencode-go:glm-5.3"]
    );
}

#[test]
fn a_per_use_model_the_person_put_in_their_preferences_is_taken() {
    let rules = Preferences {
        build: vec!["anthropic:claude-opus-5".into()],
        ..Default::default()
    };
    let who = Wanted {
        work: Some(Work::Build),
        ..Default::default()
    }
    .under(&rules);
    let found = [backend(
        "anthropic",
        BackendKind::Api,
        true,
        &["claude-opus-5", "claude-haiku"],
    )];
    assert_eq!(pick(&who, &found, &[]), ["anthropic:claude-opus-5"]);
}

#[test]
fn a_fixed_model_keeps_first_and_then_ark_chooses_goes_on_at_a_limit() {
    use ark_model::pick::with_chosen;
    const DEEP: &str = "opencode:opencode-go/deepseek-v4.1-flash";
    let build = wanted(Some(Work::Build), &[], &[]);
    assert_eq!(
        with_chosen("claude:sonnet", &build, &connected(), &[]),
        ["claude:sonnet", DEEP, "codex:gpt-5", "ollama:qwen3:4b"]
    );
    // The model the person fixed stays first, then the rules for its kind of work, then
    // the simple model, the default and one model of every other ready provider.
    let simple = wanted(Some(Work::Simple), &[], &[]);
    assert_eq!(
        with_chosen("claude:opus", &simple, &connected(), &[]),
        [
            "claude:opus",
            DEEP,
            "claude:sonnet",
            "codex:gpt-5",
            "ollama:qwen3:4b"
        ]
    );
    // A rule that says never this provider still leaves the fixed model first, and keeps
    // the tail free of it.
    let never = wanted(Some(Work::Build), &["claude"], &[]);
    assert_eq!(
        with_chosen("claude:sonnet", &never, &connected(), &[]),
        ["claude:sonnet", "codex:gpt-5", DEEP, "ollama:qwen3:4b"]
    );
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
            "opencode:opencode-go/deepseek-v4.1-flash"
        ]
    );
    assert_eq!(
        chain(&wanted(build, &["gpt"], &[]), &connected()),
        [
            "claude:sonnet",
            "ollama:qwen3:4b",
            "opencode:opencode-go/deepseek-v4.1-flash"
        ]
    );
    assert_eq!(
        chain(&wanted(build, &[], &["codex"]), &connected()),
        ["codex:gpt-5"]
    );
}
