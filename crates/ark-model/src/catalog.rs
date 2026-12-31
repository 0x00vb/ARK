//! What models this machine can use right now: signed-in subscriptions, local Ollama models,
//! APIs with a key, and the named endpoints an app registered ([`crate::endpoints`]).
//! Front-ends build their model picker from it.

use crate::cli::{self, Cli};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The built-in provider names a model spec may start with (`claude:sonnet`, `ollama qwen3:4b`).
/// Named endpoints add theirs ([`crate::endpoints::is_provider`]).
pub const PROVIDERS: &[&str] = &[
    "ollama",
    "openai",
    "anthropic",
    "claude",
    "codex",
    "opencode",
    "opencode-go",
    "lent",
    "mock",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    Subscription,
    Local,
    Api,
    /// A named OpenAI-compatible endpoint ([`crate::endpoints`]).
    Endpoint,
    /// A subscription a joined computer lends ([`crate::lent`]).
    Lent,
}

/// A model the provider advertised, with the effort choices it accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    /// The identifier used in a model spec.
    pub id: String,
    /// A short name for a picker.
    pub label: String,
    /// Supported effort values, in the provider's preferred order.
    pub efforts: Vec<String>,
    /// The effort used when a spec does not name one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// A model to chat with, not an embedding model ([`is_chat_model`]). Pickers offer only
    /// these (ADR 0144). The catalog sets it.
    pub chat: bool,
}

/// One way to reach models.
#[derive(Clone, Debug, Serialize)]
pub struct Backend {
    /// The provider name in a model spec.
    pub provider: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    pub kind: BackendKind,
    /// Configured and selectable. This does not prove current inference entitlement.
    pub ready: bool,
    /// How it is connected, or why it is not.
    pub detail: String,
    /// A command that makes it ready (sign in, install), when it is not.
    pub fix: Option<String>,
    /// Models to offer. Others can still be typed as a spec.
    pub models: Vec<String>,
    /// Rich picker data when the provider exposes it. `models` remains for old clients.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub model_options: Vec<ModelOption>,
    /// A subscription's program not ready: the step it needs, `install` or `sign_in`, which a
    /// window can run on the computer it lists (ADR 0052).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<&'static str>,
    /// The models here that are billed by the use, for a picker to say so.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub per_use: Vec<String>,
}

impl Backend {
    /// Whether a use of `model` costs nothing beyond what the person already has: a plan ARK
    /// knows is signed in, or a model on this computer. All else, unknown too, is per use.
    pub fn covered(&self, model: &str) -> bool {
        let how = self.detail.as_str();
        match crate::accounts::provider(&self.provider) {
            "claude" => matches!(how, "claude.ai" | "oauth_token"),
            "codex" => how == "ChatGPT",
            // OpenCode serves the Go plan and, beside it, providers it bills by the use.
            "opencode" => model.starts_with("opencode-go/"),
            "opencode-go" => true,
            _ => self.kind == BackendKind::Local,
        }
    }
}

fn bare(model: &str) -> &str {
    model.strip_suffix(":latest").unwrap_or(model)
}

static RETIRED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Remember, for the rest of the process, that a provider answered 410 for this model.
pub(crate) fn retire(provider: &str, model: &str) {
    let mut set = RETIRED.lock().unwrap_or_else(|e| e.into_inner());
    if !set
        .iter()
        .any(|(p, m)| p == provider && bare(m) == bare(model))
    {
        set.push((provider.to_string(), model.to_string()));
    }
}

fn without_retired(backends: &mut [Backend]) {
    let set = RETIRED.lock().unwrap_or_else(|e| e.into_inner());
    if set.is_empty() {
        return;
    }
    for b in backends {
        let gone = |m: &str| {
            set.iter()
                .any(|(p, r)| *p == b.provider && bare(r) == bare(m))
        };
        let kept: Vec<String> = b.models.iter().filter(|m| !gone(m)).cloned().collect();
        b.models = kept;
        let kept: Vec<_> = b
            .model_options
            .iter()
            .filter(|o| !gone(&o.id))
            .cloned()
            .collect();
        b.model_options = kept;
    }
}

/// Whether a model is one to chat with, not an embedding model. Pickers offer only these, and
/// a runtime picks its default only among them.
pub fn is_chat_model(id: &str) -> bool {
    !id.to_ascii_lowercase().contains("embed")
}

/// The model a runtime with no choice starts on (ADR 0142): the first ready backend the person
/// connected, in the order subscription, local, API key, a sign-in a joined computer lends
/// (ADR 0149), and its first chat model. Never a named endpoint an app registered, nor a second
/// account (also a lent one): those are chosen, not defaulted to.
/// `None`: nothing is connected, and the person is asked.
pub fn default_model(backends: &[Backend]) -> Option<String> {
    [
        BackendKind::Subscription,
        BackendKind::Local,
        BackendKind::Api,
        BackendKind::Lent,
    ]
    .iter()
    .find_map(|kind| {
        backends
            .iter()
            .filter(|b| b.kind == *kind && b.ready && !b.provider.contains('~'))
            .find_map(|b| {
                let first = b
                    .model_options
                    .iter()
                    .map(|o| o.id.as_str())
                    .chain(b.models.iter().map(String::as_str))
                    .find(|m| {
                        is_chat_model(m) && !(*kind == BackendKind::Lent && m.contains('~'))
                    })?;
                Some(format!("{}:{first}", b.provider))
            })
    })
}

/// Check every backend. Runs the checks at once; a slow or missing one costs at most a few
/// seconds and never fails the listing.
pub async fn catalog() -> Vec<Backend> {
    let (mut out, lent) = tokio::join!(own(None), crate::lent::backends());
    for b in &mut out {
        let per_use = b
            .models
            .iter()
            .chain(b.model_options.iter().map(|o| &o.id))
            .filter(|model| !b.covered(model));
        b.per_use = per_use.cloned().collect();
        b.per_use.sort();
        b.per_use.dedup();
    }
    // A lent sign-in is the lender's: nothing is said of who pays.
    out.extend(lent);
    out
}

/// The part of [`catalog`] that one provider (or one of its accounts) offers. Only that one is
/// asked, so checking a model does not wait for every program on this computer.
pub async fn catalog_of(provider: &str) -> Vec<Backend> {
    if provider == crate::lent::PROVIDER {
        return crate::lent::backends().await;
    }
    own(Some(provider)).await
}

/// What this machine itself offers: the part of the catalog that needs no joined computer.
pub(crate) async fn own(only: Option<&str>) -> Vec<Backend> {
    // An account is asked through the program or service it is of.
    let of = only.map(|only| {
        let accounts = crate::accounts::list().unwrap_or_default();
        let account = accounts.into_iter().find(|a| a.id == only);
        account.map_or_else(|| only.to_string(), |a| a.provider)
    });
    let wanted = |provider: &str| of.as_deref().is_none_or(|of| of == provider);
    let status = |cli: Cli| {
        let ask = wanted(cli.name());
        async move {
            if ask {
                return cli::status(cli).await;
            }
            cli::CliStatus {
                cli,
                installed: false,
                signed_in: false,
                detail: String::new(),
                identity: None,
            }
        }
    };
    let mut named = crate::endpoints::endpoints();
    named.retain(|e| wanted(&e.name));
    let (claude, codex, codex_models, opencode, ollama, named) = tokio::join!(
        status(Cli::Claude),
        status(Cli::Codex),
        async {
            match wanted("codex") {
                true => cli::codex_models().await,
                false => None,
            }
        },
        async {
            let status = status(Cli::Opencode).await;
            let models = if status.signed_in {
                cli::opencode_models().await
            } else {
                None
            };
            (status, models)
        },
        async {
            match wanted("ollama") {
                true => ollama_models().await,
                false => Err(String::new()),
            }
        },
        futures::future::join_all(named.iter().map(crate::endpoints::backend))
    );
    let mut out = vec![
        subscription(claude, None),
        subscription(codex, codex_models),
        subscription(opencode.0, opencode.1),
    ];
    out.push(match ollama {
        Ok(models) => Backend {
            provider: "ollama".into(),
            label: "Ollama".into(),
            identity: None,
            kind: BackendKind::Local,
            ready: !models.is_empty(),
            detail: if models.is_empty() {
                "running, no models pulled".into()
            } else {
                "running".into()
            },
            fix: models
                .is_empty()
                .then(|| "ollama pull qwen3:4b-instruct".into()),
            models,
            model_options: vec![],
            step: None,
            per_use: vec![],
        },
        Err(detail) => Backend {
            provider: "ollama".into(),
            label: "Ollama".into(),
            identity: None,
            kind: BackendKind::Local,
            ready: false,
            detail,
            fix: Some("ollama serve".into()),
            models: vec![],
            model_options: vec![],
            step: None,
            per_use: vec![],
        },
    });
    for (provider, label, key, model) in [
        (
            "anthropic",
            "Anthropic API",
            "ANTHROPIC_API_KEY",
            "claude-sonnet-5-5",
        ),
        ("openai", "OpenAI API", "OPENAI_API_KEY", "gpt-5"),
    ] {
        let ready = crate::keys::has_api_key(key);
        out.push(Backend {
            provider: provider.into(),
            label: label.into(),
            identity: None,
            kind: BackendKind::Api,
            ready,
            detail: if ready {
                "key set".into()
            } else {
                "no key".into()
            },
            fix: None,
            models: vec![model.into()],
            model_options: vec![],
            step: None,
            per_use: vec![],
        });
    }
    if wanted(crate::opencode_go::NAME) {
        out.push(crate::opencode_go::backend().await);
    }
    out.extend(named);
    match crate::accounts::list() {
        Ok(accounts) => {
            let asked = accounts
                .into_iter()
                .filter(|a| only.is_none_or(|only| a.id == only));
            let extra = futures::stream::iter(asked.map(|account| {
                let base = out.iter().find(|b| b.provider == account.provider).cloned();
                async move {
                    let mut backend = base?;
                    if let Some(cli) = Cli::of(&account.provider) {
                        let status = cli::status_for(cli, Some(&account)).await;
                        let models = if cli == Cli::Codex && status.signed_in {
                            cli::codex_models_for(Some(&account)).await
                        } else {
                            None
                        };
                        backend = subscription(status, models);
                    }
                    if Cli::of(&account.provider).is_none() {
                        backend.ready = account.state == crate::accounts::AccountState::Active;
                        backend.detail = "key saved".into();
                        backend.step = None;
                        backend.fix = None;
                    }
                    if let Some(mut endpoint) = crate::endpoints::endpoint(&account.provider) {
                        match account.key() {
                            Ok(key) => {
                                endpoint.key = Some(key);
                                endpoint.name = format!("{}:{}", account.id, account.revision);
                                backend = crate::endpoints::backend(&endpoint).await;
                            }
                            Err(error) => {
                                backend.ready = false;
                                backend.detail = error.to_string();
                            }
                        }
                    }
                    backend.provider = account.id.clone();
                    backend.label = account.name.clone();
                    if account.state != crate::accounts::AccountState::Active {
                        backend.ready = false;
                        backend.detail =
                            if account.state == crate::accounts::AccountState::Removing {
                                "Removing account"
                            } else {
                                "Reconnect required"
                            }
                            .into();
                    }
                    Some(backend)
                }
            }));
            use futures::StreamExt;
            out.extend(
                extra
                    .buffer_unordered(4)
                    .filter_map(|b| async move { b })
                    .collect::<Vec<_>>()
                    .await,
            );
        }
        Err(error) => tracing::warn!(error = %error, "model accounts could not be listed"),
    }
    out.retain(|b| only.is_none_or(|only| b.provider == only));
    without_retired(&mut out);
    for b in &mut out {
        with_options(b);
    }
    out
}

/// Every ready backend lists its models as options with the chat mark: those that only listed
/// ids get one option each, named without Ollama's `:latest`.
pub(crate) fn with_options(b: &mut Backend) {
    if b.model_options.is_empty() {
        b.model_options = b
            .models
            .iter()
            .map(|id| ModelOption {
                id: id.clone(),
                label: bare(id).to_string(),
                efforts: Vec::new(),
                default_effort: None,
                chat: true,
            })
            .collect();
    }
    for o in &mut b.model_options {
        o.chat = is_chat_model(&o.id);
    }
}

fn subscription(st: cli::CliStatus, advertised: Option<Vec<ModelOption>>) -> Backend {
    let cli = st.cli;
    let model_options = advertised.unwrap_or_else(|| {
        cli.suggested_models()
            .iter()
            .map(|model| ModelOption {
                id: (*model).into(),
                label: cli.model_label(model),
                // Codex efforts are model-specific. If live discovery failed, Default still
                // works but the picker must not advertise unverified effort choices.
                efforts: if cli == Cli::Codex {
                    vec![]
                } else {
                    cli.efforts().iter().map(|e| (*e).into()).collect()
                },
                default_effort: None,
                chat: true,
            })
            .collect()
    });
    Backend {
        provider: cli.name().into(),
        label: cli.label().into(),
        identity: st.identity,
        kind: BackendKind::Subscription,
        ready: st.installed && st.signed_in,
        detail: st.detail,
        fix: if !st.installed {
            Some(cli.install_hint().into())
        } else if !st.signed_in {
            Some(cli.login_command().into())
        } else {
            None
        },
        models: model_options.iter().map(|m| m.id.clone()).collect(),
        model_options,
        step: if !st.installed {
            Some("install")
        } else if !st.signed_in {
            Some("sign_in")
        } else {
            None
        },
        per_use: vec![],
    }
}

async fn ollama_models() -> std::result::Result<Vec<String>, String> {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://localhost:11434".into());
    let client = ark_os::http::client();
    let resp = client
        .get(format!("{host}/api/tags"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .map_err(|_| "not running".to_string())?;
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut names: Vec<String> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str().map(str::to_string))
        .collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod default_tests {
    use super::*;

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
            model_options: Vec::new(),
            step: None,
            per_use: vec![],
        }
    }

    #[test]
    fn the_default_is_the_first_connected_provider_a_person_set_up() {
        let none: Vec<Backend> = Vec::new();
        assert_eq!(default_model(&none), None, "nothing connected: ask");
        let list = vec![
            backend("claude", BackendKind::Subscription, false, &["sonnet"]),
            backend("router", BackendKind::Endpoint, true, &["gpt-5"]),
            backend("anthropic", BackendKind::Api, true, &["claude-sonnet-5-5"]),
            backend(
                "ollama",
                BackendKind::Local,
                true,
                &["nomic-embed-text", "tiny:1b"],
            ),
        ];
        assert_eq!(
            default_model(&list).as_deref(),
            Some("ollama:tiny:1b"),
            "local before a paid key; never an app's endpoint; never an embedding model"
        );
        let mut signed_in = list.clone();
        signed_in[0].ready = true;
        signed_in.push(backend(
            "claude~work",
            BackendKind::Subscription,
            true,
            &["opus"],
        ));
        assert_eq!(default_model(&signed_in).as_deref(), Some("claude:sonnet"));
        let only_endpoint = vec![backend("router", BackendKind::Endpoint, true, &["gpt-5"])];
        assert_eq!(default_model(&only_endpoint), None);
    }

    #[test]
    fn a_sign_in_a_computer_lends_is_the_last_default_and_never_an_account() {
        let lent = |models: &[&str]| backend("lent", BackendKind::Lent, true, models);
        let api = backend("anthropic", BackendKind::Api, true, &["claude-sonnet-5-5"]);
        assert_eq!(
            default_model(&[lent(&["claude:sonnet"]), api]).as_deref(),
            Some("anthropic:claude-sonnet-5-5"),
            "what this runtime has comes first"
        );
        assert_eq!(
            default_model(&[lent(&["claude:sonnet", "claude:opus"])]).as_deref(),
            Some("lent:claude:sonnet")
        );
        assert_eq!(
            default_model(&[lent(&[
                "claude~f47ac10b-58cc-4372-a567-0e02b2c3d479:opus",
                "codex:default"
            ])])
            .as_deref(),
            Some("lent:codex:default"),
            "a lent account is chosen, not defaulted to"
        );
    }
}

#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn every_model_is_an_option_with_its_chat_mark() {
        let mut b = Backend {
            provider: "ollama".into(),
            label: "Ollama".into(),
            identity: None,
            kind: BackendKind::Local,
            ready: true,
            detail: String::new(),
            fix: None,
            models: vec!["qwen3:4b:latest".into(), "nomic-embed-text".into()],
            model_options: Vec::new(),
            step: None,
            per_use: vec![],
        };
        with_options(&mut b);
        let marks: Vec<(&str, &str, bool)> = b
            .model_options
            .iter()
            .map(|o| (o.id.as_str(), o.label.as_str(), o.chat))
            .collect();
        assert_eq!(
            marks,
            vec![
                ("qwen3:4b:latest", "qwen3:4b", true),
                ("nomic-embed-text", "nomic-embed-text", false)
            ]
        );
    }
}

#[cfg(test)]
mod opencode_tests {
    use super::*;

    fn status(installed: bool, signed_in: bool) -> cli::CliStatus {
        cli::CliStatus {
            cli: Cli::Opencode,
            installed,
            signed_in,
            detail: String::new(),
            identity: None,
        }
    }

    #[test]
    fn opencode_is_a_subscription_with_the_same_states_as_the_other_clis() {
        assert!(PROVIDERS.contains(&"opencode"));
        let missing = subscription(status(false, false), None);
        assert_eq!(missing.provider, "opencode");
        assert_eq!(missing.label, "OpenCode");
        assert_eq!(missing.kind, BackendKind::Subscription);
        assert!(!missing.ready);
        assert_eq!(missing.step, Some("install"));
        assert_eq!(missing.fix.as_deref(), Some("npm install -g @opencode/cli"));

        let out = subscription(status(true, false), None);
        assert!(!out.ready);
        assert_eq!(out.step, Some("sign_in"));
        assert_eq!(out.fix.as_deref(), Some("opencode auth login"));
        assert_eq!(
            out.models,
            ["default"],
            "signed out lists no OpenCode models"
        );

        let model = |id: &str| ModelOption {
            id: id.into(),
            label: id.into(),
            efforts: vec![],
            default_effort: None,
            chat: true,
        };
        let ready = subscription(
            status(true, true),
            Some(vec![model("default"), model("anthropic/claude-sonnet-4-5")]),
        );
        assert!(ready.ready);
        assert_eq!((ready.step, ready.fix), (None, None));
        assert_eq!(ready.models, ["default", "anthropic/claude-sonnet-4-5"]);
    }
}
