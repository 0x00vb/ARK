//! What a person's standing grant says about a call before it asks.
use ark_core::{ActionDescriptor, Invocation};
use std::sync::Arc;

/// What a person's standing grant says about one call that asks once a turn (ADR 0157).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The grant covers the call: it runs without a question and the invocation records the id.
    Allow { grant: String },
    /// Ask as without a grant. With a reason, the question says it: something on the screen
    /// needs the person.
    Ask(Option<String>),
    /// The call never runs in this work.
    Refuse(String),
}

/// Whether the person still lets a run that began without asking go on so. Read at every change.
pub type StillAuto = Arc<dyn Fn() -> bool + Send + Sync>;

/// A person's lasting, bounded permission for actions that otherwise ask once a turn. It speaks
/// only for actions flagged `once_a_turn`; every other call is decided as without it.
pub trait StandingGrant: Send + Sync {
    /// Decide one call. An `Allow` of a counted action (a send) counts it.
    fn decide(
        &self,
        action: &str,
        input: &serde_json::Value,
        descriptor: &ActionDescriptor,
    ) -> Standing;
    /// A call this grant covered or asked about has finished.
    fn observed(&self, invocation: &Invocation);
}
