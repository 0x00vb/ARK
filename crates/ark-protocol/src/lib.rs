//! The additive wire contract for separately released ARK clients.
//!
//! This crate contains data only. It has no transport, runtime, UI or consumer dependency.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const CURRENT_MAJOR: u16 = 1;
pub const CURRENT_MINOR: u16 = 19;
pub const TERMINAL_WRITE_BYTES: u64 = 16 * 1024;
pub const TERMINAL_REPLAY_BYTES: u64 = 256 * 1024;

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativePushRegistrationRequest {
    #[schemars(length(min = 36, max = 36))]
    pub registration_id: String,
    #[schemars(length(min = 1, max = 200))]
    pub runtime_route_id: String,
    #[schemars(length(min = 20, max = 40))]
    pub expires_at: String,
    #[schemars(length(min = 43, max = 43))]
    pub send_capability: String,
}

impl std::fmt::Debug for NativePushRegistrationRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativePushRegistrationRequest")
            .field("send_capability", &"[redacted]")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativePushRegistrationResponse {
    pub registration_id: String,
    pub runtime_route_id: String,
    pub expires_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativePushRemoveRequest {
    #[schemars(length(min = 36, max = 36))]
    pub registration_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativePushPresenceRequest {
    #[schemars(length(min = 36, max = 36))]
    pub registration_id: String,
    pub in_foreground: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativePushResolution {
    pub attention_id: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
}

macro_rules! wire {
    ($(#[$meta:meta])* $vis:vis struct $name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
        #[serde(rename_all = "camelCase")]
        $vis struct $name { $($(#[$field_meta])* pub $field: $ty),* }
    };
}

wire!(
    /// How much of each AI plan is used, `GET /client/v1/usage` (`usage.read`).
    pub struct PlanUsageSnapshot {
        /// Today on the computer, in days since 1970 of its local time.
        today: i64,
        plans: Vec<PlanUsagePlan>,
    }
);
wire!(
    pub struct PlanUsagePlan {
        account: String,
        name: String,
        /// Absent when the plan has not reported.
        #[serde(skip_serializing_if = "Option::is_none")]
        reported_ms: Option<u64>,
        windows: Vec<PlanUsageWindow>,
        uses: Vec<PlanUsageShare>,
    }
);
wire!(
    pub struct PlanUsageWindow {
        /// A window of one model or feature.
        #[serde(skip_serializing_if = "Option::is_none")]
        bucket: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        minutes: Option<u32>,
        used_percent: u32,
        /// Unix seconds.
        #[serde(skip_serializing_if = "Option::is_none")]
        resets_at: Option<u64>,
        /// Unix seconds, only when it is used up before it resets.
        #[serde(skip_serializing_if = "Option::is_none")]
        runs_out: Option<u64>,
    }
);
wire!(
    pub struct PlanUsageShare {
        /// Absent for chats that ran no task.
        #[serde(skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        model: String,
        day: i64,
        /// Percent of ARK's use of the plan.
        share: f64,
    }
);

wire!(
    pub struct Bootstrap {
        protocols: Vec<ProtocolVersion>,
        runtime_version: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        update_url: Option<String>,
    }
);

impl Bootstrap {
    pub fn current(runtime_version: impl Into<String>) -> Self {
        Self {
            protocols: vec![ProtocolVersion {
                major: CURRENT_MAJOR,
                latest_minor: CURRENT_MINOR,
            }],
            runtime_version: runtime_version.into(),
            update_url: Some("https://aiark.dev/download".into()),
        }
    }
}

wire!(
    pub struct ProtocolVersion {
        major: u16,
        latest_minor: u16,
    }
);
wire!(
    pub struct PairRequest {
        code: String,
        device_name: String,
        installation_nonce: String,
    }
);
wire!(
    pub struct AccountPairRequest {
        #[schemars(length(min = 1, max = 200))]
        route_id: String,
        #[schemars(length(min = 1, max = 80))]
        device_name: String,
        #[schemars(length(min = 1, max = 200))]
        installation_id: String,
    }
);
wire!(
    pub struct PairResponse {
        device_id: String,
        credential: String,
        expires_at: String,
        mutation_epoch: String,
        next_mutation_counter: DecimalString,
    }
);
wire!(
    pub struct Hello {
        protocol_major: u16,
        protocol_minor: u16,
        minimum_client_minor: u16,
        capabilities: Vec<String>,
        limits: Limits,
        mutation_epoch: String,
        next_mutation_counter: DecimalString,
        #[serde(skip_serializing_if = "Option::is_none")]
        route_id: Option<String>,
    }
);
wire!(
    pub struct Limits {
        page_size: u64,
        event_bytes: u64,
        upload_part_bytes: u64,
        upload_bytes: u64,
        terminal_write_bytes: u64,
        terminal_replay_bytes: u64,
    }
);

#[derive(
    Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
#[serde(transparent)]
#[schemars(transparent)]
pub struct DecimalString(String);

impl DecimalString {
    pub fn new(value: impl Into<String>) -> Result<Self, &'static str> {
        let value = value.into();
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("a decimal string contains only ASCII digits");
        }
        let normalized = value.trim_start_matches('0');
        Ok(Self(if normalized.is_empty() {
            "0".into()
        } else {
            normalized.into()
        }))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_u64(&self) -> Result<u64, std::num::ParseIntError> {
        self.0.parse()
    }
}

wire!(
    pub struct ErrorEnvelope {
        code: String,
        display: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        retry_after_seconds: Option<u64>,
    }
);
wire!(
    pub struct ProviderConnectionSummary {
        id: String,
        title: String,
        state: String,
        display: String,
    }
);
wire!(
    pub struct ProviderConnectionsSnapshot {
        route_id: String,
        connections: Vec<ProviderConnectionSummary>,
    }
);
wire!(
    pub struct ProviderAuthorizationBeginRequest {
        #[schemars(length(min = 1, max = 200))]
        route_id: String,
        #[schemars(length(min = 1, max = 128))]
        request_id: String,
    }
);
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthorizationCodeRequest {
    #[schemars(length(min = 1, max = 4096))]
    pub code: String,
}

impl std::fmt::Debug for ProviderAuthorizationCodeRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderAuthorizationCodeRequest")
            .field("code", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthorizationAttempt {
    pub id: String,
    pub connection_id: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    pub expires_at: String,
    pub display: String,
}

impl std::fmt::Debug for ProviderAuthorizationAttempt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderAuthorizationAttempt")
            .field("id", &self.id)
            .field("connection_id", &self.connection_id)
            .field("state", &self.state)
            .field(
                "authorization_url",
                &self.authorization_url.as_ref().map(|_| "[redacted]"),
            )
            .field("user_code", &self.user_code.as_ref().map(|_| "[redacted]"))
            .field("expires_at", &self.expires_at)
            .field("display", &self.display)
            .finish()
    }
}
wire!(
    pub struct ModelEffort {
        id: String,
        title: String,
    }
);
wire!(
    pub struct ModelSelection {
        spec: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        effort_id: Option<String>,
    }
);
wire!(
    pub struct ModelSummary {
        spec: String,
        title: String,
        efforts: Vec<ModelEffort>,
        #[serde(skip_serializing_if = "Option::is_none")]
        default_effort_id: Option<String>,
    }
);
wire!(
    pub struct ModelProvider {
        id: String,
        title: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        connection_id: Option<String>,
        models: Vec<ModelSummary>,
    }
);
wire!(
    pub struct ModelDefault {
        #[serde(skip_serializing_if = "Option::is_none")]
        selection: Option<ModelSelection>,
        display: String,
    }
);
wire!(
    pub struct ModelsSnapshot {
        route_id: String,
        default_model: ModelDefault,
        providers: Vec<ModelProvider>,
    }
);
wire!(
    pub struct ConversationModel {
        #[serde(skip_serializing_if = "Option::is_none")]
        selection: Option<ModelSelection>,
        display: String,
        can_select: bool,
    }
);
wire!(
    pub struct ChatModelInput {
        model: ModelSelection,
    }
);
wire!(
    pub struct AgentConversationStartInput {
        project: String,
        agent: String,
    }
);

// Protocol 1.12: the inputs of the mutations a client uses to manage chats, agents and
// schedules, and the files it stages for `chat.send`.
wire!(
    pub struct ChatSendInput {
        body: String,
        /// Files staged with `POST /client/v1/uploads`, sent with this message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upload_id: Option<String>,
    }
);
wire!(
    /// `chat.rename` and `agent.rename`.
    pub struct TitleInput {
        title: String,
    }
);
wire!(
    pub struct ScheduleControlInput {
        schedule: String,
    }
);
wire!(
    pub struct UploadPart {
        /// A file name, without folders.
        path: String,
        /// Base64.
        data: String,
        /// Where this part starts in the file.
        offset: u64,
    }
);
wire!(
    pub struct UploadRequest {
        upload_id: String,
        #[serde(default)]
        parts: Vec<UploadPart>,
        /// Remove what was staged.
        #[serde(default)]
        cancel: bool,
    }
);
wire!(
    pub struct UploadResponse {
        written: u64,
    }
);

/// One `/` command of an agent's chat (capability `agents.commands`).
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AgentCommandRow {
    pub name: String,
    pub summary: String,
    /// The chat's computer runs it (`agent.command`); false: the app's own control does.
    pub runs_there: bool,
}

/// One agent as `GET /client/v1/agents` lists it. Field names are the runtime's own, not camelCase.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AgentRow {
    pub project: String,
    pub project_name: String,
    pub name: String,
    pub title: String,
    /// How the app draws the agent (an avatar key such as `"arch-green"`); empty when none.
    /// Older runtimes leave it out.
    #[serde(default)]
    pub look: String,
    pub role: String,
    pub state: String,
    pub asking: bool,
    pub running: Vec<String>,
    pub updated_ms: u64,
    pub preview: Option<String>,
    pub program: bool,
    /// The `/` commands its chats take. Older runtimes leave it out.
    #[serde(default)]
    pub commands: Vec<AgentCommandRow>,
    /// Its model (`provider:model`); none: the runtime's default. Older runtimes leave it out.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub description: String,
    /// The folder it works in, and whether that folder is its own rather than its project's.
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub own_folder: bool,
    /// The computer it runs on when that is not this runtime (a link name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// With a `place`: whether that computer answers now (ADR 0139). Older runtimes leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online: Option<bool>,
    /// The chat there that reaches it, and that chat's location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AgentsList {
    pub agents: Vec<AgentRow>,
    /// Who works with whom, among `agents`. Older runtimes leave it out; empty: nobody does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<AgentLink>>,
}

/// `from` asks, `to` works. Both are agents of `project`.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AgentLink {
    pub project: String,
    pub from: String,
    pub to: String,
    /// `from` is allowed to hand work to `to`, by name (not as one that reaches every agent).
    pub may: bool,
    pub flow: AgentFlow,
}

/// `live`: work handed over is still going. `past`: a message, or a handover that ended.
#[derive(
    Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(rename_all = "lowercase")]
pub enum AgentFlow {
    None,
    Past,
    Live,
}

/// One conversation as `GET /client/v1/agents/{project}/{name}/conversations` lists it.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AgentConversation {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub turns: u32,
    pub running: Option<String>,
    pub asking: bool,
    pub default: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AgentConversations {
    pub conversations: Vec<AgentConversation>,
}

wire!(
    pub struct ApprovalChoice {
        id: String,
        label: String,
        system_image: Option<String>,
        destructive: bool,
    }
);
wire!(
    pub struct AttentionItem {
        id: String,
        kind: String,
        title: String,
        detail: String,
        teammate: String,
        project: String,
        computer: String,
        choices: Vec<ApprovalChoice>,
        /// On Home, the chat the question waits in, to open as any chat. Absent for one on a
        /// linked computer.
        #[serde(skip_serializing_if = "Option::is_none")]
        chat_id: Option<String>,
    }
);
wire!(
    pub struct DoneRow {
        id: String,
        /// `finished` or `failed`.
        kind: String,
        title: String,
        agent: Option<String>,
        project: String,
        computer: String,
        said: String,
        files: Vec<String>,
        more_files: u64,
        chat_id: Option<String>,
        ran_ms: u64,
        ended_ms: u64,
        seen: bool,
    }
);
wire!(
    pub struct DoneList {
        items: Vec<DoneRow>,
    }
);
wire!(
    pub struct TaskRow {
        id: String,
        project_id: String,
        project: String,
        title: String,
        note: String,
        /// `todo`, `doing`, `ask` (it waits for the person), `stopped` or `done`.
        status: String,
        owner: Option<String>,
        /// Why it cannot go on, in words for a person.
        blocked: Option<String>,
        due: Option<String>,
        updated_ms: u64,
    }
);
wire!(
    pub struct TaskList {
        items: Vec<TaskRow>,
    }
);
wire!(
    pub struct NoteRow {
        id: String,
        project_id: String,
        project: String,
        title: String,
        /// Empty for none.
        folder: String,
        done: u64,
        total: u64,
        created_ms: u64,
    }
);
wire!(
    pub struct NoteList {
        items: Vec<NoteRow>,
    }
);
wire!(
    pub struct NoteDecision {
        task_id: String,
        title: String,
        answer: String,
        teammate: Option<String>,
    }
);
wire!(
    pub struct NoteDetail {
        id: String,
        project_id: String,
        project: String,
        title: String,
        folder: String,
        done: u64,
        total: u64,
        created_ms: u64,
        /// Markdown.
        body: String,
        /// Why `body` is empty when the page has text.
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        tasks: Vec<TaskRow>,
        decisions: Vec<NoteDecision>,
    }
);
wire!(
    pub struct ChangedFile {
        path: String,
        /// `new`, `changed` or `removed`.
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        /// Why a version has no text.
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    }
);
wire!(
    pub struct ChangedTurn {
        index: u64,
        files: Vec<ChangedFile>,
    }
);
wire!(
    pub struct ChatChanges {
        turns: Vec<ChangedTurn>,
    }
);
wire!(
    pub struct WorkingItem {
        id: String,
        title: String,
        step: String,
        teammate: String,
        computer: String,
        elapsed_seconds: u64,
        phase: String,
        chat_id: String,
    }
);
wire!(
    pub struct ResultSummary {
        id: String,
        title: String,
        project: String,
        created_at: String,
        kind: String,
        byte_count: Option<u64>,
        preview_text: Option<String>,
        download_path: Option<String>,
    }
);
wire!(
    pub struct ProjectCreateInput {
        name: String,
    }
);
wire!(
    pub struct AgentCreateInput {
        name: String,
        role: String,
        /// The name the person typed, shown in place of `name`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The pet the app draws (`pebble-green`), at most 64 characters.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<String>,
    }
);
wire!(
    pub struct AgentScheduleSummary {
        id: String,
        title: String,
        when: String,
        next: Option<String>,
        state: String,
    }
);
wire!(
    pub struct ConversationAgent {
        name: String,
        role: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        schedules: Option<Vec<AgentScheduleSummary>>,
    }
);
wire!(
    pub struct ChatSummary {
        #[serde(skip_serializing_if = "Option::is_none")]
        agent: Option<ConversationAgent>,
        #[serde(skip_serializing_if = "Option::is_none")]
        participants: Option<Vec<String>>,
        id: String,
        title: String,
        project: String,
        computer: String,
        updated_at: String,
        preview: String,
        unread: bool,
    }
);
wire!(
    pub struct ChatMessage {
        id: String,
        role: String,
        author: String,
        body: String,
        created_at: String,
        delivery: Option<String>,
    }
);
wire!(
    /// What an agent said since its last action, and the actions that followed.
    pub struct TurnPart {
        #[serde(skip_serializing_if = "Option::is_none")]
        said: Option<String>,
        /// The last labels of the steps; `step_count` counts them all.
        steps: Vec<String>,
        step_count: u32,
    }
);
wire!(
    pub struct ConversationTurn {
        id: String,
        /// The message the turn is drawn after; absent: it comes first.
        #[serde(skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        parts: Vec<TurnPart>,
        /// The words no action has ended yet.
        #[serde(skip_serializing_if = "Option::is_none")]
        writing: Option<String>,
        running: bool,
    }
);
wire!(
    /// All the words a turn has written since its last action.
    pub struct LiveWords {
        chat: String,
        turn: String,
        text: String,
    }
);
wire!(
    pub struct ConversationSnapshot {
        chat: ChatSummary,
        messages: Vec<ChatMessage>,
        approvals: Vec<AttentionItem>,
        results: Vec<ResultSummary>,
        active_turn_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<ConversationModel>,
        /// The last turn stopped halfway and can go on: send "Continue", as the window does.
        #[serde(skip_serializing_if = "Option::is_none")]
        can_continue: Option<bool>,
        /// What each turn said and did. Absent from an older runtime.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        turns: Vec<ConversationTurn>,
    }
);
wire!(
    pub struct HomeSnapshot {
        sequence: DecimalString,
        attention: Vec<AttentionItem>,
        working: Vec<WorkingItem>,
        recent: Vec<ResultSummary>,
        most_recent_chat: Option<ChatSummary>,
    }
);
wire!(
    pub struct ChatsSnapshot {
        sequence: DecimalString,
        chats: Vec<ChatSummary>,
    }
);
wire!(
    pub struct NewChatRequest {
        project: String,
        request_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<ModelSelection>,
    }
);
wire!(
    pub struct MutationRequest {
        epoch: String,
        counter: DecimalString,
        operation: String,
        target: String,
        input_digest: String,
        input: serde_json::Value,
    }
);
wire!(
    pub struct MutationReceipt {
        #[serde(skip_serializing_if = "Option::is_none")]
        resource_id: Option<String>,
        id: String,
        status: String,
        accepted_at: String,
        display: String,
    }
);

wire!(
    pub struct ProjectSummary {
        id: String,
        name: String,
        computer: String,
        has_folder: bool,
    }
);
wire!(
    pub struct ProjectsSnapshot {
        sequence: DecimalString,
        projects: Vec<ProjectSummary>,
    }
);
wire!(
    pub struct ComputerSummary {
        name: String,
        state: String,
        project_terminal: bool,
        unavailable_reason: Option<String>,
    }
);
wire!(
    pub struct ComputersSnapshot {
        here: String,
        computers: Vec<ComputerSummary>,
        /// The computers that joined this runtime: they take no new chat from it, so they are
        /// not in `computers`. Older runtimes leave it out.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        joined: Vec<ComputerSummary>,
    }
);

wire!(
    pub struct TerminalOpenRequest {
        project_id: String,
        computer: Option<String>,
        #[schemars(range(min = 2, max = 1000))]
        cols: u16,
        #[schemars(range(min = 2, max = 1000))]
        rows: u16,
        copy_large_project: bool,
    }
);
wire!(
    pub struct TerminalOpenResponse {
        handle: String,
        generation: String,
        cwd: String,
        history: String,
        cursor: DecimalString,
        ended: bool,
        reattached: bool,
        project: ProjectSummary,
        computer: String,
    }
);
wire!(
    pub struct TerminalReadRequest {
        handle: String,
        generation: String,
        after: DecimalString,
    }
);
wire!(
    pub struct TerminalReadResponse {
        generation: String,
        data: String,
        base: DecimalString,
        cursor: DecimalString,
        gap: bool,
        ended: bool,
    }
);
wire!(
    pub struct TerminalWriteRequest {
        handle: String,
        generation: String,
        sequence: DecimalString,
        #[schemars(length(max = 16384))]
        data: String,
    }
);
wire!(
    pub struct TerminalResizeRequest {
        handle: String,
        generation: String,
        #[schemars(range(min = 2, max = 1000))]
        cols: u16,
        #[schemars(range(min = 2, max = 1000))]
        rows: u16,
    }
);
wire!(
    pub struct TerminalEndRequest {
        handle: String,
        generation: String,
    }
);
wire!(
    pub struct TerminalOperationResponse {
        accepted: bool,
    }
);
wire!(
    pub struct TerminalEvent {
        handle: String,
        generation: String,
        cursor: Option<DecimalString>,
        data: Option<String>,
        gap: bool,
        ended: bool,
    }
);
wire!(
    pub struct EventEnvelope {
        id: String,
        sequence: DecimalString,
        #[serde(rename = "type")]
        #[schemars(rename = "type")]
        event_type: String,
        affects: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        terminal: Option<TerminalEvent>,
        /// Only on a stream opened with `words=1`.
        #[serde(skip_serializing_if = "Option::is_none")]
        words: Option<LiveWords>,
    }
);

/// A schema root that names every type a separately released client may receive or send.
#[derive(JsonSchema)]
#[allow(dead_code)]
pub struct ProtocolSchema {
    native_push_registration_request: NativePushRegistrationRequest,
    native_push_registration_response: NativePushRegistrationResponse,
    native_push_remove_request: NativePushRemoveRequest,
    native_push_presence_request: NativePushPresenceRequest,
    native_push_resolution: NativePushResolution,
    bootstrap: Bootstrap,
    pair_request: PairRequest,
    account_pair_request: AccountPairRequest,
    pair_response: PairResponse,
    hello: Hello,
    error: ErrorEnvelope,
    provider_connections: ProviderConnectionsSnapshot,
    provider_authorization_begin: ProviderAuthorizationBeginRequest,
    provider_authorization_code: ProviderAuthorizationCodeRequest,
    provider_authorization_attempt: ProviderAuthorizationAttempt,
    project_create_input: ProjectCreateInput,
    agent_create_input: AgentCreateInput,
    models: ModelsSnapshot,
    model_provider: ModelProvider,
    model_summary: ModelSummary,
    model_effort: ModelEffort,
    model_selection: ModelSelection,
    model_default: ModelDefault,
    conversation_model: ConversationModel,
    chat_model_input: ChatModelInput,
    agent_conversation_start_input: AgentConversationStartInput,
    chat_send_input: ChatSendInput,
    title_input: TitleInput,
    schedule_control_input: ScheduleControlInput,
    upload_request: UploadRequest,
    upload_response: UploadResponse,
    agent_command_row: AgentCommandRow,
    agents_list: AgentsList,
    plan_usage: PlanUsageSnapshot,
    agent_conversations: AgentConversations,
    done: DoneList,
    tasks: TaskList,
    notes: NoteList,
    note: NoteDetail,
    changes: ChatChanges,
    home: HomeSnapshot,
    chats: ChatsSnapshot,
    conversation: ConversationSnapshot,
    new_chat: NewChatRequest,
    mutation_request: MutationRequest,
    mutation_receipt: MutationReceipt,
    projects: ProjectsSnapshot,
    computers: ComputersSnapshot,
    terminal_open_request: TerminalOpenRequest,
    terminal_open_response: TerminalOpenResponse,
    terminal_read_request: TerminalReadRequest,
    terminal_read_response: TerminalReadResponse,
    terminal_write_request: TerminalWriteRequest,
    terminal_resize_request: TerminalResizeRequest,
    terminal_end_request: TerminalEndRequest,
    terminal_operation_response: TerminalOperationResponse,
    event: EventEnvelope,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn participant_identity_is_additive_and_preserves_unknown() {
        let legacy = serde_json::json!({"id":"chat", "title":"Research", "project":"P", "computer":"Mac", "updatedAt":"now", "preview":"", "unread":false});
        let unknown: ChatSummary = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(unknown.participants, None);
        let mut group = legacy;
        group["participants"] = serde_json::json!(["Editor", "Writer"]);
        let known: ChatSummary = serde_json::from_value(group).unwrap();
        assert_eq!(
            known.participants,
            Some(vec!["Editor".into(), "Writer".into()])
        );
    }

    #[test]
    fn provider_authorization_debug_output_redacts_secrets() {
        let code = ProviderAuthorizationCodeRequest {
            code: "private-code".into(),
        };
        let attempt = ProviderAuthorizationAttempt {
            id: "attempt".into(),
            connection_id: "claude".into(),
            state: "waiting_for_code".into(),
            authorization_url: Some("https://claude.com/cai/oauth/authorize?state=private".into()),
            user_code: Some("PRIVATE-CODE".into()),
            expires_at: "2026-10-23T00:00:00Z".into(),
            display: "Continue".into(),
        };
        assert!(!format!("{code:?}").contains("private-code"));
        assert!(!format!("{attempt:?}").contains("state=private"));
        assert!(!format!("{attempt:?}").contains("PRIVATE-CODE"));
    }

    #[test]
    fn the_plan_usage_fixture_reads_and_writes_as_it_is() {
        let usage: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/usage.json")).unwrap();
        let decoded: PlanUsageSnapshot = serde_json::from_value(usage.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), usage);
    }

    #[test]
    fn schema_includes_route_models_and_optional_conversation_selection() {
        let schema = serde_json::to_value(schemars::schema_for!(ProtocolSchema)).unwrap();
        assert!(schema["$defs"]["ModelsSnapshot"].is_object());
        assert!(schema["$defs"]["ModelSelection"].is_object());
        assert!(schema["$defs"]["ConversationModel"].is_object());
        assert!(
            schema["$defs"]["ProviderAuthorizationAttempt"]["properties"]["userCode"].is_object()
        );
        let required = schema["$defs"]["ConversationSnapshot"]["required"]
            .as_array()
            .unwrap();
        assert!(!required.iter().any(|field| field == "model"));
    }

    #[test]
    fn bootstrap_fixture_is_stable() {
        let actual = serde_json::to_value(Bootstrap::current("0.18.3")).unwrap();
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/bootstrap.json")).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn agent_fixtures_decode_and_round_trip() {
        let agents: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/agents.json")).unwrap();
        let decoded: AgentsList = serde_json::from_value(agents.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), agents);
        let conversations: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/agent_conversations.json")).unwrap();
        let decoded: AgentConversations = serde_json::from_value(conversations.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), conversations);
    }

    #[test]
    fn tasks_fixture_decodes_and_round_trips() {
        let tasks: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/tasks.json")).unwrap();
        let decoded: TaskList = serde_json::from_value(tasks.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), tasks);
    }

    #[test]
    fn note_fixtures_decode_and_round_trip() {
        let list: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/notes.json")).unwrap();
        let decoded: NoteList = serde_json::from_value(list.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), list);
        let note: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/note.json")).unwrap();
        let decoded: NoteDetail = serde_json::from_value(note.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), note);
    }

    #[test]
    fn changes_fixture_decodes_and_round_trips() {
        let changes: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/changes.json")).unwrap();
        let decoded: ChatChanges = serde_json::from_value(changes.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), changes);
    }

    #[test]
    fn conversation_fixture_decodes_and_round_trips() {
        let chat: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/conversation.json")).unwrap();
        let decoded: ConversationSnapshot = serde_json::from_value(chat.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), chat);
    }

    #[test]
    fn a_question_reads_with_and_without_its_chat() {
        // What an older phone decodes, and what an older computer sends.
        #[derive(Deserialize)]
        struct Before {
            id: String,
        }
        let old = serde_json::json!({ "id": "q-1", "kind": "approval", "title": "t",
            "detail": "d", "teammate": "ARK", "project": "p", "computer": "c", "choices": [] });
        let item: AttentionItem = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(item.chat_id, None);
        assert_eq!(serde_json::to_value(&item).unwrap(), old);
        let mut new = old;
        new["chatId"] = "c-1".into();
        assert_eq!(serde_json::from_value::<Before>(new).unwrap().id, "q-1");
    }

    #[test]
    fn done_fixture_decodes_and_round_trips() {
        let done: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/done.json")).unwrap();
        let decoded: DoneList = serde_json::from_value(done.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), done);
    }

    #[test]
    fn terminal_fixtures_decode_and_keep_decimal_cursors() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/v1/terminal.json")).unwrap();
        serde_json::from_value::<TerminalOpenRequest>(fixture["openRequest"].clone()).unwrap();
        serde_json::from_value::<TerminalOpenResponse>(fixture["openResponse"].clone()).unwrap();
        serde_json::from_value::<TerminalReadRequest>(fixture["readRequest"].clone()).unwrap();
        serde_json::from_value::<TerminalReadResponse>(fixture["readResponse"].clone()).unwrap();
        serde_json::from_value::<TerminalWriteRequest>(fixture["writeRequest"].clone()).unwrap();
        serde_json::from_value::<TerminalResizeRequest>(fixture["resizeRequest"].clone()).unwrap();
        serde_json::from_value::<TerminalEndRequest>(fixture["endRequest"].clone()).unwrap();
        serde_json::from_value::<EventEnvelope>(fixture["event"].clone()).unwrap();
        serde_json::from_value::<ErrorEnvelope>(fixture["error"].clone()).unwrap();
        assert_eq!(fixture["bounds"]["writeBytes"], TERMINAL_WRITE_BYTES);
        assert_eq!(fixture["bounds"]["replayBytes"], TERMINAL_REPLAY_BYTES);
    }

    #[test]
    fn counters_do_not_become_json_numbers() {
        let counter = DecimalString::new("18446744073709551615").unwrap();
        assert_eq!(
            serde_json::to_string(&counter).unwrap(),
            "\"18446744073709551615\""
        );
    }
}
