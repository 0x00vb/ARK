//! The calls a connected program may make (ADR 0163): its team, and the project names. Its
//! token opens only the operator socket, and this list is checked there before anything runs.
//! Everything else the window can do (approvals, modes, grants, accounts, deletes) is not on
//! it.

/// Whether a connected program may make `method`.
pub(crate) fn allowed(method: &str) -> bool {
    matches!(method, "team" | "projects")
}
