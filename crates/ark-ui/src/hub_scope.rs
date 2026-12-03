//! What a hub token opens on the computer that gave it (ADR 0138, amended 2026-11-30).
//!
//! A computer that joins a runtime gives it a hub token ([`crate::access::Tokens::create_hub`]),
//! never an owner token. With it the runtime follows the computer, holds chats there, sends
//! the person's messages to its agents, hands work on, and answers what this computer asked.
//! It cannot change settings, permissions, tools, sign-ins, keys or tokens, open a Terminal,
//! read or write files outside a turn, or make or end agents.
//!
//! | Rule | Why |
//! |---|---|
//! | Only the calls in [`CALLS`] | Everything else an owner token opens is refused before it runs |
//! | A message cannot carry an execution mode | A turn the hub sends runs under this computer's own rules |
//! | Answers only by this computer's own ids, never on to a computer this one reaches | Only what this computer raised crosses |
//! | `chat_resource`: chat authority, project kind, the operations in [`RESOURCE_OPS`] | No Terminal, file, browser, schedule, automation, grant, skill or agent create |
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
];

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
    if !reference.authority.is_chat() || reference.kind != ResourceKind::Project {
        return refused("That resource");
    }
    if !RESOURCE_OPS.contains(&operation.kind) {
        return refused("That operation");
    }
    match operation.kind {
        // Only a person's chat turn: the bounded form, which takes nothing but its words.
        ResourceOperationKind::SubmitTask if operation.input.get("request_id").is_none() => {
            refused("A task without a request id")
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
            "",
        ] {
            assert!(allowed(call, &json!({})).is_err(), "{call}");
        }
        for (kind, op, input) in [
            ("terminal", "terminal_open", json!({})),
            (
                "terminal",
                "terminal_write",
                json!({ "data": "rm -rf ~\n" }),
            ),
            ("file", "file_read", json!({ "path": "a" })),
            ("file", "file_write", json!({ "path": "a" })),
            ("browser", "browser_open", json!({})),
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
                "agent_folder",
                json!({ "agent": "a", "path": "/" }),
            ),
            ("terminal", "subscribe", json!({})),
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
