//! What a hub token opens on the computer that gave it (ADR 0138, amended 2026-11-30).
//!
//! A computer that joins a runtime gives it a hub token ([`crate::access::Tokens::create_hub`]),
//! never an owner token. With it the runtime follows the computer, holds chats there, sends
//! the person's messages to its agents, hands work on, and answers what this computer asked.
//! It cannot change settings, permissions, tools, sign-ins, keys or tokens, or make or end
//! agents. On a chat this computer anchors for the hub it opens the agent's Files, Terminal,
//! Browser and results, as the person does here (ADR 0138, amended 2026-12-03).
//!
//! | Rule | Why |
//! |---|---|
//! | Only the calls in [`CALLS`] | Everything else an owner token opens is refused before it runs |
//! | A message cannot carry an execution mode | A turn the hub sends runs under this computer's own rules |
//! | Answers only by this computer's own ids, never on to a computer this one reaches | Only what this computer raised crosses |
//! | `chat_resource`: chat authority, the operations [`opens`] lists for the resource kind | No screen capture, process stop, schedule change, automation, grant, skill or agent create |
//! | Files, Terminal, Browser, results: only on a chat this computer anchors for the hub (`Host::hub_allows`) | The person's own chats are never a door |
//! | `SubmitTask` only as a person's chat turn (`request_id`, objective, context, thread, images) | A task spec cannot carry anything else |

use serde_json::Value;

use ark_interact::Choice;
use ark_sdk::prelude::ApprovalDecision;

use crate::resource::{ResourceKind, ResourceOperation, ResourceOperationKind, ResourceRef};

/// The `/rpc` calls a hub token may make.
pub(crate) const CALLS: &[&str] = &[
    // Following this computer: its hello, what waits here.
    "hello",
    "attention",
    // Answers to what this computer asked, by its own ids, once or no.
    "approve",
    "attention_open",
    "attention_clear",
    // The joining itself (`links::HUB_CALLS`).
    "hub_leave",
    "hub_agents",
    "hub_reached_done",
    // What this computer lends of its sign-ins, and nothing else of them (ADR 0149).
    "lend_offers",
    // Chats the hub holds here (`held::CHAT_CALLS` without sign-ins, keys, installs, project
    // Terminals and copies).
    "chat_send",
    "chat_cancel",
    "chat_steer",
    "chat_read",
    "chat_approve",
    "chat_model",
    "chat_context",
    "chat_trace",
    "chat_rename",
    "chat_resource",
    "chat_models",
    "chat_worker_offers",
    // The person's own recording, transcribed here for a chat held here.
    "dictation_status",
    "dictation_begin",
    "dictation_chunk",
    "dictation_preview",
    "dictation_finish",
    "dictation_cancel",
];

/// The project operations a hub may run on a chat it holds here.
pub(crate) const RESOURCE_OPS: &[ResourceOperationKind] = &[
    ResourceOperationKind::Subscribe,
    ResourceOperationKind::Unsubscribe,
    ResourceOperationKind::State,
    ResourceOperationKind::Agents,
    ResourceOperationKind::AgentConversations,
    ResourceOperationKind::AgentConversationStart,
    ResourceOperationKind::AgentFolder,
    ResourceOperationKind::SubmitTask,
    ResourceOperationKind::Task,
    ResourceOperationKind::TaskTrace,
    ResourceOperationKind::CancelTask,
    ResourceOperationKind::Graph,
    ResourceOperationKind::OrchEvents,
    ResourceOperationKind::Board,
    // Read only: what is scheduled there and its runs. No operation that changes one is open.
    ResourceOperationKind::Schedules,
];

const FILE_OPS: &[ResourceOperationKind] = &[
    ResourceOperationKind::Subscribe,
    ResourceOperationKind::Unsubscribe,
    ResourceOperationKind::Files,
    ResourceOperationKind::FileRead,
    ResourceOperationKind::FileWrite,
    ResourceOperationKind::FileEdit,
    ResourceOperationKind::FileMedia,
    ResourceOperationKind::FileSnapshotOpen,
    ResourceOperationKind::FileSnapshotStatus,
    ResourceOperationKind::FileSnapshotCancel,
    ResourceOperationKind::FileSnapshotChunk,
    ResourceOperationKind::FileSnapshotClose,
    ResourceOperationKind::FileProbe,
    ResourceOperationKind::FileVersion,
    ResourceOperationKind::FileRestore,
    ResourceOperationKind::UploadParts,
    ResourceOperationKind::UploadAdd,
    ResourceOperationKind::UploadCancel,
];

const TERMINAL_OPS: &[ResourceOperationKind] = &[
    ResourceOperationKind::Subscribe,
    ResourceOperationKind::Unsubscribe,
    ResourceOperationKind::TerminalOpen,
    ResourceOperationKind::TerminalRead,
    ResourceOperationKind::TerminalWrite,
    ResourceOperationKind::TerminalResize,
    ResourceOperationKind::TerminalClose,
];

/// What the agent's processes print, not stopping them.
const PROCESS_OPS: &[ResourceOperationKind] = &[
    ResourceOperationKind::Subscribe,
    ResourceOperationKind::Unsubscribe,
    ResourceOperationKind::Processes,
    ResourceOperationKind::ProcessOutput,
];

const BROWSER_OPS: &[ResourceOperationKind] = &[
    ResourceOperationKind::BrowserOpen,
    ResourceOperationKind::BrowserSnapshot,
    ResourceOperationKind::BrowserNavigate,
    ResourceOperationKind::BrowserResize,
    ResourceOperationKind::BrowserPointer,
    ResourceOperationKind::BrowserKey,
    ResourceOperationKind::BrowserText,
    ResourceOperationKind::BrowserWheel,
    ResourceOperationKind::BrowserBack,
    ResourceOperationKind::BrowserReload,
    ResourceOperationKind::BrowserStop,
    ResourceOperationKind::BrowserClose,
];

const ARTIFACT_OPS: &[ResourceOperationKind] = &[
    ResourceOperationKind::Artifacts,
    ResourceOperationKind::Artifact,
];

/// An agent's picture of a step, never a capture of the screen (`ComputerPicture`).
const PICTURE_OPS: &[ResourceOperationKind] = &[ResourceOperationKind::Picture];

/// The operations a hub may run on a resource of `kind` of a chat it holds here. An invocation
/// and an extension are not listed: they stay refused.
pub(crate) fn opens(kind: ResourceKind) -> &'static [ResourceOperationKind] {
    match kind {
        ResourceKind::Project => RESOURCE_OPS,
        ResourceKind::File => FILE_OPS,
        ResourceKind::Terminal => TERMINAL_OPS,
        ResourceKind::Process => PROCESS_OPS,
        ResourceKind::Browser => BROWSER_OPS,
        ResourceKind::Artifact => ARTIFACT_OPS,
        ResourceKind::Picture => PICTURE_OPS,
        ResourceKind::Invocation | ResourceKind::Extension => &[],
    }
}

/// Whether a hub token may make `method` with `params`, judged on the call alone. The host
/// adds what needs its state (`Host::hub_allows`). Errors are the words the hub shows.
pub(crate) fn allowed(method: &str, params: &Value) -> Result<(), String> {
    let refused = || {
        Err(format!(
            "`{method}` is not open to the runtime this computer joined"
        ))
    };
    if !CALLS.contains(&method) {
        return refused();
    }
    match method {
        "chat_send"
            if params.get("execution_mode").is_some()
                || params.get("execution_mode_revision").is_some() =>
        {
            Err("The runtime this computer joined cannot change its permissions".into())
        }
        // An item on a computer this one reaches is that computer's to answer.
        "attention_open" | "attention_clear"
            if params["runtime"].as_str().is_some_and(|r| !r.is_empty()) =>
        {
            refused()
        }
        // A recording for another computer would go on from here.
        m if m.starts_with("dictation_") && params["place"].as_str() != Some("") => refused(),
        // Once or no: a lasting answer would widen this computer's rules.
        "approve" | "chat_approve"
            if !matches!(params["decision"].as_str(), Some("allow_once" | "deny")) =>
        {
            Err("The runtime this computer joined can allow a step once or not at all".into())
        }
        "chat_resource" => resource_allowed(params),
        _ => Ok(()),
    }
}

/// A question from a computer that joined this runtime, or from the runtime this one joined, is
/// answered once or not at all (`allowed`): a lasting answer is not offered.
pub(crate) fn once_or_no(choices: &mut Vec<Choice>) {
    choices.retain(|c| {
        matches!(
            c.decision,
            ApprovalDecision::AllowOnce | ApprovalDecision::Deny
        )
    });
}

pub(crate) fn resource_allowed(params: &Value) -> Result<(), String> {
    let refused = |what: &str| {
        Err(format!(
            "{what} is not open to the runtime this computer joined"
        ))
    };
    let Ok(reference) = serde_json::from_value::<ResourceRef>(params["ref"].clone()) else {
        return refused("That resource");
    };
    let Ok(operation) = serde_json::from_value::<ResourceOperation>(params["operation"].clone())
    else {
        return refused("That operation");
    };
    if !reference.authority.is_chat() {
        return refused("That resource");
    }
    if !opens(reference.kind).contains(&operation.kind) {
        return refused("That operation");
    }
    match operation.kind {
        // Only a person's chat turn: the bounded form, which takes nothing but its words.
        ResourceOperationKind::SubmitTask if operation.input.get("request_id").is_none() => {
            refused("A task without a request id")
        }
        // The words of a chat turn only: no files to leave (`expect`), no limits (`budget`),
        // nothing a job sets (ADR 0159).
        ResourceOperationKind::SubmitTask
            if operation.input["task"].as_object().is_some_and(|task| {
                task.keys().any(|key| {
                    !matches!(key.as_str(), "objective" | "context" | "thread" | "images")
                })
            }) =>
        {
            refused("A task that sets more than its words")
        }
        // Reading an agent's folder; choosing another one is this computer's.
        ResourceOperationKind::AgentFolder if operation.input.get("path").is_some() => {
            refused("Changing an agent's folder")
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn resource(kind: &str, operation: &str, input: Value) -> Value {
        json!({
            "session": "s1",
            "ref": {
                "location": { "runtime": "r", "project": "p", "session": "s1" },
                "kind": kind,
                "id": "",
            },
            "operation": { "kind": operation, "input": input },
        })
    }

    /// Guards the refusal that already holds: `folder_schedule` is not a call a hub may make,
    /// so a schedule's limits (`budget`) and files (`expect`), ADR 0154, are not either. No
    /// resource sets a schedule: the project resource's `schedule` operation only reads one,
    /// and a hub's chat resource does not open it.
    #[test]
    fn a_schedule_call_is_refused_to_a_hub_whatever_limits_or_files_it_carries() {
        let set = json!({ "project": "p", "op": "set", "input": {
            "schedule": "s1", "budget": { "max_minutes": 999 }, "expect": ["a.md"]
        } });
        assert!(allowed("folder_schedule", &set).is_err());
        assert!(resource_allowed(&resource("project", "schedule", set["input"].clone())).is_err());
    }

    /// The team's Schedules view reads what is scheduled here; nothing that changes or starts
    /// a schedule is open.
    #[test]
    fn a_hub_reads_schedules_and_changes_none() {
        assert!(resource_allowed(&resource("project", "schedules", json!({}))).is_ok());
        for op in [
            "schedule_set",
            "schedule_pause",
            "schedule_resume",
            "schedule_run",
            "unschedule",
        ] {
            let input = json!({ "schedule": "s1" });
            assert!(
                resource_allowed(&resource("project", op, input)).is_err(),
                "{op}"
            );
        }
    }

    #[test]
    fn the_hubs_own_calls_are_open() {
        for call in ark_interact::links::HUB_CALLS {
            assert!(CALLS.contains(call), "{call}");
            assert!(allowed(call, &json!({})).is_ok(), "{call}");
        }
        for call in ["hello", "attention", "chat_read"] {
            assert!(allowed(call, &json!({ "session": "s1" })).is_ok(), "{call}");
        }
        assert!(allowed("approve", &json!({ "id": 3, "decision": "allow_once" })).is_ok());
        assert!(allowed("chat_approve", &json!({ "id": 3, "decision": "deny" })).is_ok());
        assert!(allowed(
            "chat_send",
            &json!({ "session": "s1", "text": "hi", "ask": true, "model": "" })
        )
        .is_ok());
        assert!(allowed("dictation_begin", &json!({ "place": "" })).is_ok());
        for (op, input) in [
            (
                "submit_task",
                json!({ "agent": "a", "request_id": "x", "task": { "objective": "o" } }),
            ),
            ("agent_conversation_start", json!({ "agent": "a" })),
            ("task", json!({ "task": "t1" })),
            ("agents", json!({})),
            ("agent_folder", json!({ "agent": "a" })),
        ] {
            assert!(
                allowed("chat_resource", &resource("project", op, input)).is_ok(),
                "{op}"
            );
        }
    }

    #[test]
    fn a_hub_opens_an_agents_files_terminal_browser_and_results() {
        for (kind, op, input) in [
            ("file", "files", json!({ "path": "" })),
            ("file", "file_read", json!({ "path": "a" })),
            ("file", "file_write", json!({ "path": "a", "text": "x" })),
            ("file", "file_restore", json!({ "artifact": "a1" })),
            (
                "file",
                "upload_parts",
                json!({ "upload": "u", "parts": [] }),
            ),
            ("file", "subscribe", json!({})),
            ("terminal", "terminal_open", json!({})),
            ("terminal", "terminal_read", json!({ "after": 0 })),
            ("terminal", "terminal_write", json!({ "data": "pwd\n" })),
            (
                "terminal",
                "terminal_resize",
                json!({ "cols": 80, "rows": 24 }),
            ),
            ("terminal", "terminal_close", json!({})),
            ("process", "processes", json!({})),
            ("process", "process_output", json!({})),
            (
                "browser",
                "browser_open",
                json!({ "url": "http://localhost" }),
            ),
            ("browser", "browser_snapshot", json!({})),
            (
                "browser",
                "browser_navigate",
                json!({ "url": "http://localhost" }),
            ),
            ("browser", "browser_close", json!({})),
            ("artifact", "artifacts", json!({})),
            ("artifact", "artifact", json!({})),
            ("picture", "picture", json!({})),
        ] {
            assert!(
                allowed("chat_resource", &resource(kind, op, input)).is_ok(),
                "{kind} {op}"
            );
        }
    }

    #[test]
    fn a_hub_cannot_capture_the_screen_stop_a_process_or_reach_an_extension() {
        for (kind, op) in [
            ("picture", "computer_picture"),
            ("process", "process_stop"),
            ("extension", "extension"),
            ("invocation", "invocation"),
            ("file", "file_open"),
            // A kind takes its own operations only.
            ("file", "terminal_open"),
            ("terminal", "file_read"),
            ("project", "terminal_open"),
        ] {
            assert!(
                allowed("chat_resource", &resource(kind, op, json!({}))).is_err(),
                "{kind} {op}"
            );
        }
        let mut file = resource("file", "file_read", json!({ "path": "a" }));
        file["ref"]["authority"] = json!({ "scope": "project", "route": "r" });
        assert!(
            allowed("chat_resource", &file).is_err(),
            "project authority"
        );
    }

    #[test]
    fn every_chat_call_it_makes_is_one_a_runtime_makes_on_a_chat_it_holds() {
        for call in CALLS
            .iter()
            .filter(|c| c.starts_with("chat_") || c.starts_with("dictation_"))
        {
            assert!(ark_interact::held::CHAT_CALLS.contains(call), "{call}");
        }
    }

    #[test]
    fn owner_calls_are_refused() {
        for call in [
            "settings",
            "set_settings",
            "chat_execution_mode",
            "execution_mode",
            "chat_setup",
            "chat_key",
            "chat_worker_setup",
            "chat_model_accounts",
            "chat_model_account_key",
            "chat_model_account_add",
            "chat_model_account_rename",
            "chat_model_account_reconnect",
            "chat_model_account_remove",
            "chat_model_account_usage",
            "chat_subscription_usage",
            "copy_put",
            "copy_pack",
            "copy_part",
            "copy_settle",
            "project_resource_open",
            "project_resource",
            "resource",
            "command",
            "send",
            "token_create",
            "computer_invite",
            "computer_remove",
            "attention_answer",
            "attention_go",
            "push_add",
            "agent_move",
            "agent_end",
            "folder_schedule",
            "computer_unattended_get",
            "computer_unattended_set",
            "computer_unattended_revoke",
            "",
        ] {
            assert!(allowed(call, &json!({})).is_err(), "{call}");
        }
        for (kind, op, input) in [
            ("project", "create_agent", json!({ "request_id": "x" })),
            ("project", "spawn_agent", json!({})),
            ("project", "terminate_agent", json!({})),
            ("project", "grants", json!({})),
            ("project", "grant_remove", json!({})),
            ("project", "skill_package_install", json!({})),
            ("project", "schedule", json!({})),
            ("project", "automation_save", json!({})),
            ("project", "workspace", json!({})),
            (
                "project",
                "submit_task",
                json!({ "agent": "a", "task": { "objective": "o" } }),
            ),
            (
                "project",
                "submit_task",
                json!({ "agent": "a", "task": {
                    "objective": "o", "expect": ["a.md"], "budget": { "max_tokens": 999_999_999 }
                } }),
            ),
            (
                "project",
                "submit_task",
                json!({ "agent": "a", "request_id": "x", "task": {
                    "objective": "o", "expect": ["a.md"], "budget": { "max_tokens": 999_999_999 }
                } }),
            ),
            (
                "project",
                "agent_folder",
                json!({ "agent": "a", "path": "/" }),
            ),
        ] {
            assert!(
                allowed("chat_resource", &resource(kind, op, input)).is_err(),
                "{kind} {op}"
            );
        }
        let mut project = resource("project", "task", json!({ "task": "t" }));
        project["ref"]["authority"] = json!({ "scope": "project", "route": "r" });
        assert!(
            allowed("chat_resource", &project).is_err(),
            "project authority"
        );
    }

    #[test]
    fn a_hub_turn_keeps_this_computers_rules_and_answers_only_its_own_questions() {
        let send = json!({ "session": "s1", "text": "hi", "execution_mode": "auto" });
        assert!(
            allowed("chat_send", &send).is_err(),
            "no mode with a message"
        );
        let send = json!({ "session": "s1", "text": "hi", "execution_mode_revision": 2 });
        assert!(allowed("chat_send", &send).is_err());
        for call in ["attention_open", "attention_clear"] {
            assert!(allowed(call, &json!({ "id": "q", "runtime": "desk" })).is_err());
            assert!(allowed(call, &json!({ "id": "q" })).is_ok());
        }
        for call in ["approve", "chat_approve"] {
            for decision in ["allow_always", "allow_session", "allow", ""] {
                let p = json!({ "id": 3, "session": "s1", "decision": decision });
                assert!(allowed(call, &p).is_err(), "{call} {decision}");
            }
        }
        assert!(
            allowed("chat_new", &json!({})).is_err(),
            "no new projects here"
        );
        assert!(allowed("dictation_begin", &json!({ "place": "desk" })).is_err());
        assert!(allowed("dictation_begin", &json!({})).is_err());
    }
}
