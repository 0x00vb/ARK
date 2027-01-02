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
    /// Checks what another did.
    Review,
}

/// The person's rules for "ARK chooses", as ARK keeps them: for each kind of work the models
/// in order, words no pick may hold, and the providers it may pay per use.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub plan: Vec<String>,
    pub build: Vec<String>,
    pub review: Vec<String>,
    pub simple: Vec<String>,
    pub never: Vec<String>,
    pub paid: Vec<String>,
}

/// What the pick goes by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub work: Option<Work>,
    /// Words no picked model's spec may hold (`fable`, `gpt`).
    pub never: Vec<String>,
    /// The providers allowed. Empty: any.
    pub only: Vec<String>,
    /// The person's models for this work, first first.
    pub prefer: Vec<String>,
    /// The providers that may be paid per use.
    pub paid: Vec<String>,
    /// The person's simple models: what every other kind of work goes on with at a limit.
    pub spare: Vec<String>,
}

impl Wanted {
    /// This, under the person's rules.
    pub fn under(mut self, rules: &Preferences) -> Self {
        self.prefer = match self.work {
            Some(Work::Plan) => rules.plan.clone(),
            Some(Work::Build) => rules.build.clone(),
            Some(Work::Review) => rules.review.clone(),
            Some(Work::Simple | Work::Audit) => rules.simple.clone(),
            None => Vec::new(),
        };
        self.never.extend(rules.never.iter().cloned());
        self.paid = rules.paid.clone();
        self.spare = rules.simple.clone();
        self
    }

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
/// it (`ARK_MODEL_FALLBACK`), held to the same limits as the rest. Only a covered model
/// is used ([`Backend::covered`]), and one billed per use where the person allowed it: never a
/// second account or a lent sign-in.
pub fn pick(wanted: &Wanted, backends: &[Backend], also: &[String]) -> Vec<String> {
    let mut usable: Vec<Backend> = backends
        .iter()
        .filter(|b| b.ready && b.kind != BackendKind::Lent && !b.provider.contains('~'))
        .cloned()
        .collect();
    // Covered, or billed per use and the person said so.
    let takes = |backend: &Backend, model: &str| {
        let spec = format!("{}:{model}", backend.provider);
        wanted.allows(&spec)
            && (backend.covered(model)
                || wanted
                    .paid
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&backend.provider))
                || wanted.prefer.contains(&spec)
                || wanted.spare.contains(&spec))
    };
    for b in &mut usable {
        let as_listed = b.clone();
        b.models.retain(|m| takes(&as_listed, m));
        b.model_options.retain(|o| takes(&as_listed, &o.id));
    }
    usable.retain(|b| !b.models.is_empty() || !b.model_options.is_empty());
    // A model that is not ready goes on to the next one.
    let ready = |names: &[String]| -> Vec<String> {
        let ids: Vec<String> = ready_chat_models(&usable)
            .into_iter()
            .map(|r| r.id)
            .collect();
        names.iter().filter(|n| ids.contains(n)).cloned().collect()
    };
    let (preferred, spare) = (ready(&wanted.prefer), ready(&wanted.spare));
    let extra = also.iter().filter(|spec| {
        let (provider, model) = spec.split_once(':').unwrap_or((spec, ""));
        usable
            .iter()
            .any(|b| b.provider == provider && takes(b, model))
    });
    let mut chain: Vec<String> = Vec::new();
    for spec in preferred
        .into_iter()
        .chain(default_model(&usable))
        .chain(extra.cloned())
        .chain(spare)
    {
        if !chain.contains(&spec) {
            chain.push(spec);
        }
    }
    // Then one model of every other ready provider, so a limit at one is not a wait.
    // Subscriptions before local models.
    usable.sort_by_key(|b| match b.kind {
        BackendKind::Subscription => 0,
        BackendKind::Local => 1,
        _ => 2,
    });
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

/// The chain for an agent whose model is fixed or the default: `chosen` first, then what
/// "ARK chooses" would go on with at a limit under the person's rules. The model the person
/// picked stays first even when the rules would not choose it.
pub fn with_chosen(
    chosen: &str,
    wanted: &Wanted,
    backends: &[Backend],
    also: &[String],
) -> Vec<String> {
    let mut chain = vec![chosen.to_string()];
    for spec in pick(wanted, backends, also) {
        if !chain.contains(&spec) {
            chain.push(spec);
        }
    }
    chain
}
