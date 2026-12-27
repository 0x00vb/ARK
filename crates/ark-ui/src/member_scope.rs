//! What a computer that joined a runtime may ask of it (ADR 0147).
//!
//! A computer opens streams inside its dial (version 2, ADR 0138) to show the person's team in
//! its window. The runtime serves such a stream as that computer, bound to the dial's computer
//! id and never to anything the stream sends, and only with the `/rpc` calls the computer's
//! mirror of the team makes: the team listing (`hub_agents`), operations on a mirrored agent's
//! anchor chat (`chat_resource`), following (`hello`, `attention`) and the answer to a
//! question waiting for the person (`approve`). Everything else an owner or a hub has is
//! refused before it runs: settings, tools, sign-ins, tokens, making or ending agents.
//!
//! | Rule | Why |
//! |---|---|
//! | Only the calls in [`CALLS`] | A compromised computer is not an owner of the runtime |
//! | `chat_resource` is what a hub may run on a computer (`hub_scope::resource_allowed`): a person's chat turn, and an agent's Files, Terminal, Browser and results | No screen capture, schedule change, grant, skill or agent create |
//! | `approve` once or no, by a kept question's id | A lasting answer would widen a rule there |
//! | Events: only [`heard`], and Terminal, process and file events of what this computer opened (`Host::member_heard`) | The runtime's own window is not the computer's to watch |

use serde_json::Value;

/// The `/rpc` calls a member may make.
pub(crate) const CALLS: &[&str] = &[
    "hello",
    "attention",
    "hub_agents",
    "chat_resource",
    "approve",
];

/// Whether a member may make `method` with `params`, judged on the call alone. The host adds
/// what needs its state (`Host::member_call`). Errors are the words the computer shows.
pub(crate) fn allowed(method: &str, params: &Value) -> Result<(), String> {
    if !CALLS.contains(&method) {
        return Err(format!(
            "`{method}` is not open to a computer that joined this runtime"
        ));
    }
    match method {
        "chat_resource" => crate::hub_scope::resource_allowed(params).map_err(|why| {
            why.replace("the runtime this computer joined", "a computer that joined")
        }),
        "approve" => {
            if !matches!(params["decision"].as_str(), Some("allow_once" | "deny")) {
                return Err("A computer can allow a step once or not at all".into());
            }
            match params["id"].as_str() {
                Some(id) if !id.is_empty() => Ok(()),
                _ => Err("That question is answered where it is asked".into()),
            }
        }
        _ => Ok(()),
    }
}

/// What a member hears of `event`: what a team's mirror follows, not the runtime's own window
/// (its chat, its approvals, its Terminals, the app's own events). A change of the items of
/// another joined computer is news to a member: it is the team's list (`linked` stays here).
pub(crate) fn heard(event: &Value) -> Option<Value> {
    match event["kind"].as_str() {
        Some("attention") => Some(serde_json::json!({ "kind": "attention" })),
        Some("sessions" | "orch" | "resync") => Some(event.clone()),
        _ => None,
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
    fn the_calls_a_teams_mirror_makes_are_open() {
        for call in ["hello", "attention", "hub_agents"] {
            assert!(allowed(call, &json!({})).is_ok(), "{call}");
        }
        for (op, input) in [
            (
                "submit_task",
                json!({ "agent": "a", "request_id": "x", "task": { "objective": "o" } }),
            ),
            ("agent_conversation_start", json!({ "agent": "a" })),
            ("task", json!({ "task": "t1" })),
            ("agents", json!({})),
        ] {
            assert!(
                allowed("chat_resource", &resource("project", op, input)).is_ok(),
                "{op}"
            );
        }
        for decision in ["allow_once", "deny"] {
            assert!(allowed("approve", &json!({ "id": "q1", "decision": decision })).is_ok());
        }
    }

    /// A5: a refusal for each class of call an owner has and a member does not.
    #[test]
    fn a_member_is_refused_what_only_an_owner_does() {
        for (class, call) in [
            ("settings", "settings"),
            ("settings", "set_settings"),
            ("tools", "capabilities"),
            ("tools", "chat_worker_setup"),
            ("tools", "command"),
            ("sign-ins", "chat_setup"),
            ("sign-ins", "chat_key"),
            ("tokens", "token_create"),
            ("tokens", "computer_invite"),
            ("tokens", "computer_remove"),
            ("agent create or delete", "agent_move"),
            ("agent create or delete", "agent_end"),
            ("schedules", "folder_schedule"),
            ("the Computer unattended", "computer_unattended_get"),
            ("the Computer unattended", "computer_unattended_set"),
            ("the Computer unattended", "computer_unattended_revoke"),
            ("files", "copy_put"),
            ("Terminal", "project_resource_open"),
            ("Terminal", "resource"),
            ("a message", "chat_send"),
            ("a lasting answer", "chat_approve"),
            ("an owner's answer", "attention_answer"),
            ("nothing", ""),
        ] {
            assert!(allowed(call, &json!({})).is_err(), "{class}: {call}");
        }
    }

    /// Guards the refusal that already holds: `folder_schedule` is not a call a member may make,
    /// so a schedule's limits (`budget`) and files (`expect`), ADR 0154, are not either. No
    /// resource sets a schedule: the project resource's `schedule` operation only reads one,
    /// and a hub's chat resource does not open it.
    #[test]
    fn a_schedule_call_is_refused_to_a_member_whatever_limits_or_files_it_carries() {
        let set = json!({ "project": "p", "op": "set", "input": {
            "schedule": "s1", "budget": { "max_minutes": 999 }, "expect": ["a.md"]
        } });
        assert!(allowed("folder_schedule", &set).is_err());
        assert!(allowed(
            "chat_resource",
            &resource("project", "schedule", set["input"].clone())
        )
        .is_err());
    }

    #[test]
    fn a_member_cannot_reach_a_screen_a_grant_or_an_agent_through_a_resource() {
        for (class, kind, op, input) in [
            ("the screen", "picture", "computer_picture", json!({})),
            ("a process", "process", "process_stop", json!({})),
            ("tools", "extension", "extension", json!({})),
            ("tools", "project", "grants", json!({})),
            ("tools", "project", "skill_package_install", json!({})),
            (
                "agent create",
                "project",
                "create_agent",
                json!({ "request_id": "x" }),
            ),
            ("agent create", "project", "spawn_agent", json!({})),
            ("agent delete", "project", "terminate_agent", json!({})),
            ("settings", "project", "workspace", json!({})),
            (
                "files",
                "project",
                "agent_folder",
                json!({ "agent": "a", "path": "/" }),
            ),
            (
                "an unbounded task",
                "project",
                "submit_task",
                json!({ "agent": "a", "task": { "objective": "o" } }),
            ),
            (
                "a job's files and limits without a request id",
                "project",
                "submit_task",
                json!({ "agent": "a", "task": {
                    "objective": "o", "expect": ["a.md"], "budget": { "max_tokens": 999_999_999 }
                } }),
            ),
            (
                "a job's files and limits on a chat turn",
                "project",
                "submit_task",
                json!({ "agent": "a", "request_id": "x", "task": {
                    "objective": "o", "expect": ["a.md"], "budget": { "max_tokens": 999_999_999 }
                } }),
            ),
        ] {
            assert!(
                allowed("chat_resource", &resource(kind, op, input)).is_err(),
                "{class}: {kind} {op}"
            );
        }
    }

    #[test]
    fn a_member_opens_the_files_terminal_and_browser_of_an_agent() {
        for (kind, op, input) in [
            ("terminal", "terminal_open", json!({})),
            ("terminal", "terminal_write", json!({ "data": "pwd\n" })),
            ("file", "file_read", json!({ "path": "a" })),
            ("file", "file_write", json!({ "path": "a" })),
            ("browser", "browser_open", json!({})),
        ] {
            assert!(
                allowed("chat_resource", &resource(kind, op, input)).is_ok(),
                "{kind} {op}"
            );
        }
    }

    #[test]
    fn an_answer_is_once_or_no_and_by_a_kept_questions_id() {
        for decision in ["allow_always", "allow_session", "allow", ""] {
            let p = json!({ "id": "q1", "decision": decision });
            assert!(allowed("approve", &p).is_err(), "{decision}");
        }
        assert!(allowed("approve", &json!({ "id": 3, "decision": "deny" })).is_err());
        assert!(allowed("approve", &json!({ "decision": "deny" })).is_err());
    }

    #[test]
    fn a_member_hears_the_teams_events_and_not_the_runtimes_window() {
        for kind in ["sessions", "orch", "resync"] {
            assert_eq!(
                heard(&json!({ "kind": kind })),
                Some(json!({ "kind": kind }))
            );
        }
        // Items of other joined computers changed: news to a member, not marked as linked.
        assert_eq!(
            heard(&json!({ "kind": "attention", "linked": true })),
            Some(json!({ "kind": "attention" }))
        );
        for kind in [
            "term",
            "ext",
            "text",
            "turn_started",
            "approval",
            "summary",
            "",
        ] {
            assert_eq!(heard(&json!({ "kind": kind })), None, "{kind}");
        }
    }
}
