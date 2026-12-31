//! "ARK chooses" (ADR 0187): which models an agent whose model is [`AUTO`] runs on, from its
//! kind of work, its limits and what is ready. The answer is an ordinary chain (ADR 0158).

use serde::{Deserialize, Serialize};

use crate::catalog::{default_model, Backend, BackendKind};
use crate::{fallback, ready_chat_models};

/// The stored model of an agent whose model ARK chooses.
pub const AUTO: &str = "auto";

/// Never picked by ARK itself; a person can still pick it by hand.
const NEVER_BY_ITSELF: &str = "fable";

/// What an agent does, when whoever made it said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Work {
    Plan,
    Build,
    Simple,
    /// Tests a system for weak points, which some models refuse to do.
    Audit,
}

/// What the pick goes by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub work: Option<Work>,
    /// Words no picked model's spec may hold (`fable`, `gpt`).
    pub never: Vec<String>,
    /// The providers allowed. Empty: any.
    pub only: Vec<String>,
}

impl Wanted {
    fn allows(&self, spec: &str) -> bool {
        let spec = spec.to_ascii_lowercase();
        let provider = spec.split(':').next().unwrap_or_default();
        !spec.contains(NEVER_BY_ITSELF)
            && !self
                .never
                .iter()
                .any(|word| !word.is_empty() && spec.contains(&word.to_ascii_lowercase()))
            && (self.only.is_empty() || self.only.iter().any(|p| p.eq_ignore_ascii_case(provider)))
    }
}

/// The chain to run on, first model first; empty when nothing ready is allowed. `also` ends
/// it (`ARK_MODEL_FALLBACK`), held to the same limits as the rest. Only a subscription or a
/// local model is used: never pay-per-use, a second account or a lent sign-in.
pub fn pick(wanted: &Wanted, backends: &[Backend], also: &[String]) -> Vec<String> {
    let mut usable: Vec<Backend> = backends
        .iter()
        .filter(|b| {
            matches!(b.kind, BackendKind::Subscription | BackendKind::Local)
                && b.ready
                && !b.provider.contains('~')
        })
        .cloned()
        .collect();
    for b in &mut usable {
        let provider = b.provider.clone();
        let allowed = |model: &str| wanted.allows(&format!("{provider}:{model}"));
        b.models.retain(|m| allowed(m));
        b.model_options.retain(|o| allowed(&o.id));
    }
    // The plan's table 4. A kind whose model is not ready goes on to the next allowed one.
    let preferred = wanted.work.map(|work| match work {
        Work::Plan => "claude:opus",
        Work::Build => "claude:sonnet",
        // Served by the Go plan, through the OpenCode program: the direct API is pay-per-use.
        Work::Simple | Work::Audit => "opencode-go/deepseek-v4.1-flash",
    });
    let preferred = preferred.and_then(|p| {
        let ready = ready_chat_models(&usable).into_iter();
        ready.map(|r| r.id).find(|id| id.ends_with(p))
    });
    let extra = also.iter().filter(|spec| {
        let provider = spec.split(':').next().unwrap_or_default();
        usable.iter().any(|b| b.provider == provider) && wanted.allows(spec)
    });
    let mut chain: Vec<String> = Vec::new();
    for spec in preferred
        .into_iter()
        .chain(default_model(&usable))
        .chain(extra.cloned())
    {
        if !chain.contains(&spec) {
            chain.push(spec);
        }
    }
    // Then one model of every other ready provider, so a limit at one is not a wait.
    // Subscriptions before local models.
    usable.sort_by_key(|b| b.kind == BackendKind::Local);
    for b in &usable {
        let held = |spec: &String| spec.split(':').next() == Some(b.provider.as_str());
        if !chain.iter().any(held) {
            chain.extend(default_model(std::slice::from_ref(b)));
        }
    }
    chain
}

/// [`pick`] with this process's [`fallback::ENV`].
pub fn chain(wanted: &Wanted, backends: &[Backend]) -> Vec<String> {
    pick(wanted, backends, &fallback::split("").1)
}
