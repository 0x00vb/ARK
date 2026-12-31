//! Tools each agent gets its own instance of: a web search on the agent's own model, a browser
//! context of its own. The conversation and every orchestrated agent ask the same
//! [`PerAgent`] sources for theirs when a turn or task starts, so a new capability of this
//! kind is one implementation, not wiring in each front-end and in the orchestrator.

use std::sync::Arc;

use ark_model::Provider;
use ark_tools::Adapter;

use crate::acquire::AcquisitionProvider;
use crate::distill::Distiller;

/// Who asked for the work a turn's tools do: what the person lets one of them use (a kept
/// login) is not let to another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Caller {
    /// The person's chat with ARK.
    Chat,
    /// An agent of this computer.
    Agent(String),
    /// Work an agent on another computer, or an outside program, asked for. Also who a tool
    /// acts for until it is told: a forgotten caller is lent nothing.
    #[default]
    Elsewhere,
}

impl Caller {
    /// Who a turn of a plain chat acts for.
    pub fn chat() -> Self {
        match serving_peer() {
            true => Caller::Elsewhere,
            false => Caller::Chat,
        }
    }

    /// Its name in a grant. `None`: nothing of the person's is lent to it.
    pub fn grant_who(&self) -> Option<String> {
        match self {
            Caller::Chat => Some("chat".into()),
            Caller::Agent(name) => Some(format!("agent:{name}")),
            Caller::Elsewhere => None,
        }
    }
}

/// The approval group of a sign-in with a kept login.
pub const SIGN_IN_GRANT: &str = "vault-sign-in";

/// The approval class [`ark_core::GrantKey`] makes of `item`, `site` and `who`.
pub fn sign_in_class(item: &str, site: &str, who: &str) -> String {
    format!("{SIGN_IN_GRANT}:{item}@{site}@{who}")
}

/// What a sign-in with a kept login ended on: it is not tried again until the person says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInStop {
    Wrong,
    Code,
    Captcha,
    Checkpoint,
    Refused,
    /// No form ARK can check and send.
    Form,
    /// It ended in an error, was stopped, or is still going.
    Unfinished,
}

/// Why a kept login is not tried now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInHeld {
    Stopped(SignInStop),
    TooSoon { secs: u64 },
}

tokio::task_local! {
    static PEER: bool;
    static OWNERS: bool;
}

/// Run `call` as one another computer's hub or team made (`peer`), not the person's own client:
/// what it starts is lent nothing (ADR 0179). The mark does not cross a `tokio::spawn`.
pub async fn serving<F: std::future::Future>(peer: bool, call: F) -> F::Output {
    PEER.scope(peer, call).await
}

/// Whether the running call is another computer's ([`serving`]).
pub fn serving_peer() -> bool {
    PEER.try_with(|peer| *peer).unwrap_or(false)
}

/// Run `call` as work the owner of this ARK started (`own`), or work they did not: only the
/// first may use a sign-in another computer lends. The mark does not cross a `tokio::spawn`.
pub async fn started_by_owner<F: std::future::Future>(own: bool, call: F) -> F::Output {
    OWNERS.scope(own, call).await
}

/// What [`started_by_owner`] said of the running call, if anything did.
pub fn owner_scope() -> Option<bool> {
    OWNERS.try_with(|own| *own).ok()
}

/// Whether the running call is the owner's: what was said of it, and else whether it is not
/// another computer's (the owner's own window or phone).
pub fn owners_call() -> bool {
    owner_scope().unwrap_or(!serving_peer())
}

/// Whether the running work may use a lent sign-in. Unknown is no.
pub fn may_borrow() -> bool {
    owner_scope().unwrap_or(false)
}

/// Whether lent models are listed for the running call: never to work that could not use one.
pub fn offered_lent() -> bool {
    owners_call()
}

/// Who a turn's tools act for.
pub struct Owner<'a> {
    /// Stable for the conversation (`session:<id>`) or the agent (`<project>/<agent>`), so an
    /// agent finds its own state (its browser pages) again in its next task.
    pub name: &'a str,
    /// The model it reasons with.
    pub model: &'a Arc<dyn Provider>,
    pub caller: Caller,
    /// It can open pages (`browser.open`), for another tool to say so.
    pub browser: bool,
}

/// [`PerAgent::release`] at work.
pub type Releasing<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>;

/// Whether one of `sources` offers `action`.
pub fn offers(sources: &[std::sync::Arc<dyn PerAgent>], action: &str) -> bool {
    sources
        .iter()
        .any(|p| p.listing().actions().iter().any(|a| a.name == action))
}

/// A source of tools made for one owner.
pub trait PerAgent: Send + Sync {
    /// The tools as a list shows them, for no owner in particular.
    fn listing(&self) -> Arc<dyn Adapter>;
    /// The tools of one owner.
    fn for_owner(&self, owner: &Owner) -> Arc<dyn Adapter>;
    /// Writes the evidence cards of their results.
    fn distiller(&self) -> Option<Distiller> {
        None
    }
    /// What one owner can ask to turn on mid-turn, when the source is off until the person
    /// allows it (the Computer, ADR 0045). Its tools are the owner's own, so the source is made
    /// per owner. Default: none.
    fn acquisition(&self, _owner: &Owner) -> Option<Arc<dyn AcquisitionProvider>> {
        None
    }
    /// Free what the source holds for `owner` (its pages), when that owner is done for good.
    /// Default: nothing held.
    fn release<'a>(&'a self, _owner: &'a str) -> Releasing<'a> {
        Box::pin(async {})
    }
}
