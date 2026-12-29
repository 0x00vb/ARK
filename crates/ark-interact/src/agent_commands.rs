//! The commands of a chat with an agent. The main chat's commands run on the window's own
//! conversation ([`crate::Command`]); these are the few that mean something for an agent's. The
//! page lists them and keeps no table of its own.

use serde::{Deserialize, Serialize};

/// A command of an agent's chat that runs on the computer the chat is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentCommand {
    Compact,
    Skills,
}

/// Which of an agent's chats a command is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentChat {
    /// Its first one.
    First,
    /// One that has no message yet.
    New,
    Id(String),
}

/// What `agent_command` takes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentCommandCall {
    pub agent: String,
    pub chat: AgentChat,
    pub command: AgentCommand,
}

/// One row of the `/` list in an agent's chat.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct AgentChatCommand {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub summary: &'static str,
    /// What the chat's computer runs; `None`: the page's own control of this name does it.
    pub run: Option<AgentCommand>,
    /// Also for an agent that runs on another agent program.
    pub program: bool,
}

const fn command(
    name: &'static str,
    aliases: &'static [&'static str],
    summary: &'static str,
    run: Option<AgentCommand>,
    program: bool,
) -> AgentChatCommand {
    AgentChatCommand {
        name,
        aliases,
        summary,
        run,
        program,
    }
}

pub const AGENT_CHAT_COMMANDS: &[AgentChatCommand] = &[
    command("new", &["clear"], "Start a new chat", None, false),
    command("resume", &["history"], "Open an earlier chat", None, false),
    command("model", &[], "Change the model", None, true),
    command(
        "compact",
        &[],
        "Shorten what this chat remembers",
        Some(AgentCommand::Compact),
        false,
    ),
    command(
        "skills",
        &[],
        "See its skills",
        Some(AgentCommand::Skills),
        false,
    ),
    command("stop", &[], "Stop the work in this chat", None, true),
];
