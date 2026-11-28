//! The model a runtime starts on when nothing named one (ADR 0142). The person's last pick is
//! kept in the store, so every client of this runtime starts on it after a restart. With no
//! pick, the runtime takes the first model a connected provider can run
//! ([`ark_model::default_model`]); with nothing connected it stays on [`ark_model::NoModel`]
//! and clients ask for a model.

use ark_sdk::prelude::*;

const KIND: &str = "model_default";
const ID: &str = "default";

/// The model the person chose last on this runtime (`provider:model`).
pub fn saved(engine: &Engine) -> Option<String> {
    let record = engine.store.get_record(KIND, ID).ok().flatten()?;
    record["spec"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

/// Keep `spec` as the model this runtime starts on.
pub(crate) fn save(engine: &Engine, spec: &str) -> anyhow::Result<()> {
    engine
        .store
        .put_record(KIND, ID, "", &serde_json::json!({ "spec": spec }))?;
    Ok(())
}
