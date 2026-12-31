//! What a hub token opens on the computer that gave it (ADR 0138, amended 2026-11-30).
//!
//! A computer that joins a runtime gives it a hub token ([`crate::access::Tokens::create_hub`]),
//! never an owner token. With it the runtime follows the computer, holds chats there, sends
//! the person's messages to its agents, hands work on, and answers what this computer asked.
//! It cannot change settings, saved permissions, tools, sign-ins, keys or tokens. It may set an
//! agent's permission (ADR 0181, "Another computer of the person"). On a chat this computer
//! anchors for the hub it does the person's work as they do here (ADR 0170).
//!
//! | Rule | Why |
//! |---|---|
//! | Only the calls in [`CALLS`] | Everything else an owner token opens is refused before it runs |
//! | A message cannot carry an execution mode | A turn the hub sends runs under this computer's own rules |
//! | Answers only by this computer's own ids, never on to a computer this one reaches | Only what this computer raised crosses |
//! | `chat_resource`: chat authority, the operations that [`crosses`] | No screen capture, grant, skill or extension |
//! | Files, Terminal, Browser, results and changes: only on a chat this computer anchors for the hub (`Host::hub_allows`) | The person's own chats are never a door |
//! | `SubmitTask` only as a person's chat turn (`request_id`, objective, context, thread, images) | A task spec cannot carry anything else |

use serde_json::Value;

use ark_interact::Choice;
use ark_sdk::prelude::ApprovalDecision;

use crate::resource::{ResourceOperation, ResourceOperationKind, ResourceRef};

/// The `/rpc` calls a hub token may make.
pub(crate) const CALLS: &[&str] = &[
    // Following this computer: its hello, what waits here.
    "hello",
    "attention",
    // Answers to what this computer asked, by its own ids, once or no.
    "approve",
    "install_outcome",
    "attention_open",
    "attention_clear",
    "attention_restore",
    // The joining itself (`links::HUB_CALLS`).
    "hub_leave",
    "hub_agents",
    "instructions_share",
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

/// Whether an operation runs for the person from any of their computers. Work crosses: agents,
/// tasks, notes, schedules, files, terminals, browsers. What stays on its own computer is what
/// it trusts and what it shows: permissions, skills and tools, sign-ins, the screen. The match
/// has no wildcard, so a new operation does not compile until someone decides (ADR 0170).
pub(crate) fn crosses(operation: ResourceOperationKind) -> bool {
    use ResourceOperationKind as O;
    match operation {
        O::Subscribe
        | O::Unsubscribe
        | O::TerminalOpen
        | O::TerminalRead
        | O::TerminalWrite
        | O::TerminalResize
        | O::TerminalClose
        | O::Processes
        | O::ProcessOutput
        | O::ProcessStop
        | O::Files
        | O::FileRead
        | O::FileWrite
        | O::FileEdit
        | O::FileMedia
        | O::FileSnapshotOpen
        | O::FileSnapshotStatus
        | O::FileSnapshotCancel
        | O::FileSnapshotChunk
        | O::FileSnapshotClose
        | O::FileProbe
        | O::FileVersion
        | O::FileRestore
        | O::UploadParts
        | O::UploadAdd
        | O::UploadCancel
        | O::State
        | O::CallDetail
        | O::Graph
        | O::TaskTrace
        | O::Task
        | O::TaskCall
        | O::OrchEvents
        | O::Agents
        | O::SpawnAgent
        | O::CreateAgent
        | O::SuspendAgent
        | O::ResumeAgent
        | O::TerminateAgent
        | O::AgentConversations
        | O::AgentConversationStart
        | O::AgentCommand
        | O::AgentFolder
        | O::SubmitTask
        | O::CancelTask
        | O::Schedules
        | O::Schedule
        | O::ScheduleSet
        | O::Unschedule
        | O::SchedulePause
        | O::ScheduleResume
        | O::ScheduleRun
        | O::Board
        | O::BoardAdd
        | O::BoardChange
        | O::BoardRemove
        | O::BoardGive
        | O::BoardNew
        | O::BoardRename
        | O::BoardDelete
        | O::Sections
        | O::Documents
        | O::Artifacts
        | O::Artifact
        | O::Picture
        | O::BrowserOpen
        | O::BrowserSnapshot
        | O::BrowserNavigate
        | O::BrowserResize
        | O::BrowserPointer
        | O::BrowserKey
        | O::BrowserText
        | O::BrowserWheel
        | O::BrowserBack
        | O::BrowserReload
        | O::BrowserStop
        | O::BrowserClose => true,
        // What a computer trusts, and what it shows.
        O::Grants
        | O::GrantRemove
        | O::Skills
        | O::SkillPackages
        | O::SkillPackageInstall
        | O::SkillPackageRemove
        | O::Tools
        | O::Models
        | O::Profiles
        | O::Usage
        | O::Extension
        | O::ComputerPicture
        // Opens a program, or acts, on the computer the window is on.
        | O::FileOpen
        | O::Workspace
        | O::RunAction
        | O::Focus
        | O::Invocation
        // Changes what an agent may do here: only the person's own link, never a hub's (ADR 0175).
        | O::LowerAgents
        | O::AgentCarry
        // Sends that carry no request id a repeat could be told by.
        | O::MessageAgent
        | O::RetryTask
        // Work items keep their owner's own receipts (ADR 0097).
        | O::WorkAdmit
        | O::WorkReceipt
        | O::WorkExecute
        | O::WorkList
        | O::WorkGet
        | O::WorkAnswer
        | O::WorkCancel
        | O::WorkArchive
        | O::WorkResolve => false,
    }
}

/// The project operations open on any chat a hub holds here. Every other one that [`crosses`]
/// needs a chat this computer anchors for the hub, as Files and the Terminal do.
pub(crate) fn on_any_chat(operation: ResourceOperationKind) -> bool {
    use ResourceOperationKind as O;
    matches!(
        operation,
        O::State
            | O::Agents
            | O::AgentConversations
            | O::AgentConversationStart
            | O::AgentCommand
            | O::SubmitTask
            | O::Task
            | O::TaskTrace
            | O::CancelTask
            | O::Graph
            | O::OrchEvents
            | O::Board
            | O::Schedules
    )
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
        "attention_open" | "attention_clear" | "attention_restore"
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
    if !operation.kind.accepts(reference.kind) || !crosses(operation.kind) {
        return refused("That operation");
    }
    match operation.kind {
        // Skills stay on their computer, in an agent's chat too.
        ResourceOperationKind::AgentCommand if operation.input["command"] != "compact" => {
            refused("The list of skills")
        }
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
        // Who, what and when; a schedule's limits and the files it must leave are set where it
        // runs (ADR 0154, 0159).
        ResourceOperationKind::ScheduleSet
            if ["budget", "expect"]
                .iter()
                .any(|key| operation.input.get(key).is_some()) =>
        {
            refused("A schedule that sets more than its words and time")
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

    /// The person's work on an agent, whichever of their computers it runs on (ADR 0170).
    #[test]
    fn a_schedule_from_another_computer_sets_no_limits_and_no_files() {
        let set = |extra: Value| {
            let mut input = json!({ "agent": "a", "objective": "report" });
            input
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            resource_allowed(&resource("project", "schedule_set", input))
        };
        assert!(set(json!({})).is_ok());
        assert!(set(json!({ "budget": { "max_minutes": 999 } })).is_err());
        assert!(set(json!({ "expect": ["a.md"] })).is_err());
    }

    #[test]
    fn work_crosses_and_what_a_computer_trusts_does_not() {
        for op in [
            "create_agent",
            "spawn_agent",
            "terminate_agent",
            "suspend_agent",
            "resume_agent",
            "schedule_set",
            "schedule_pause",
            "schedule_resume",
            "schedule_run",
            "unschedule",
            "board_add",
            "board_change",
            "board_give",
            "board_remove",
            "board_new",
            "board_rename",
            "board_delete",
        ] {
            assert!(
                resource_allowed(&resource("project", op, json!({}))).is_ok(),
                "{op}"
            );
        }
        let folder = json!({ "agent": "a", "path": "/tmp" });
        assert!(resource_allowed(&resource("project", "agent_folder", folder)).is_ok());
        assert!(resource_allowed(&resource("process", "process_stop", json!({}))).is_ok());
        for op in [
            "grants",
            "grant_remove",
            "skill_package_install",
            "skill_package_remove",
            "tools",
            "workspace",
            "run_action",
        ] {
            assert!(
                resource_allowed(&resource("project", op, json!({}))).is_err(),
                "{op}"
            );
        }
        // The window's own calls stay its own: another computer's work goes by its chat.
        assert!(allowed("folder_schedule", &json!({ "project": "p", "op": "set" })).is_err());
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
    fn a_hub_cannot_capture_the_screen_or_reach_an_extension() {
        for (kind, op) in [
            ("picture", "computer_picture"),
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
            "home_computer",
            "attention_answer",
            "attention_go",
            "push_add",
            "agent_move",
            "agent_end",
            "agent_change_undo",
            "agent_change_state",
            "folder_schedule",
            "folder_documents",
            "folder_plugins",
            "plugin_call",
            "",
        ] {
            assert!(allowed(call, &json!({})).is_err(), "{call}");
        }
        for (kind, op, input) in [
            ("project", "grants", json!({})),
            ("project", "grant_remove", json!({})),
            ("project", "skill_package_install", json!({})),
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
        for call in ["attention_open", "attention_clear", "attention_restore"] {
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

    #[test]
    fn an_agent_chats_compaction_is_open_and_its_skills_are_not() {
        let command = |name| {
            resource(
                "project",
                "agent_command",
                json!({ "agent": "a", "chat": "first", "command": name }),
            )
        };
        assert!(allowed("chat_resource", &command("compact")).is_ok());
        assert!(allowed("chat_resource", &command("skills")).is_err());
    }
}
