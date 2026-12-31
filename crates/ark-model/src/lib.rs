//! # ark-model
//!
//! Bring-your-own-model. A single narrow interface — chat completion with tool-calling —
//! that the runtime talks to, so a local Ollama model and a hosted API are
//! interchangeable. Providers are kept generic: the runtime never knows which one
//! answered.
//!
//! Auth: local models (no auth), API keys, and subscriptions through the vendor's official
//! CLI ([`cli`]: Claude Code, Codex and OpenCode sign their own requests). ARK never reads a CLI's
//! credentials or scrapes a web session. [`catalog`] lists what is usable on this machine.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub mod accounts;
mod anthropic;
pub mod authorization;
pub mod capacity;
mod catalog;
pub mod cli;
mod codex_app;
pub mod endpoints;
pub mod fallback;
pub mod keys;
pub mod lent;
mod live;
pub mod mock;
mod ollama;
mod openai;
mod opencode_go;
pub mod pick;
mod ready;
mod reply;
pub mod resilience;
pub mod session;
mod stream;
pub mod usage;

/// Tests that put the runtime's credentials in this process's environment take the lock, so two
/// never change it at once.
#[cfg(all(test, unix))]
pub(crate) mod test_env {
    use std::sync::{Mutex, MutexGuard};

    static ENV: Mutex<()> = Mutex::new(());

    /// Prints what a child sees of `ARK_SECRETS_KEY`, a held endpoint key and a variable that
    /// is not a credential.
    pub const SHOW: &str = "printf '%s|%s|%s' \"${ARK_SECRETS_KEY-gone}\" \"${T_HELD_API_KEY-gone}\" \"${ARK_TEST_OWN-gone}\"";

    pub fn lock() -> MutexGuard<'static, ()> {
        ENV.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn credentials_in_this_process() {
        // A valid key: other tests may read it from the environment.
        std::env::set_var(
            "ARK_SECRETS_KEY",
            "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=",
        );
        std::env::set_var("T_HELD_API_KEY", "held");
        std::env::set_var("ARK_TEST_OWN", "mine");
        ark_os::process::hold_credential("T_HELD_API_KEY");
    }
}

pub use anthropic::Anthropic;
pub use capacity::{Capacity, CapacitySnapshot, Limited, Limiter};
pub use catalog::{
    catalog, catalog_of, default_model, is_chat_model, Backend, BackendKind, ModelOption, PROVIDERS,
};
pub use cli::{Cli, CliModel, CliStatus};
pub use endpoints::{is_provider, Endpoint};
pub use fallback::{Fallback, AT_ONCE};
pub use mock::MockProvider;
pub use ollama::Ollama;
pub use openai::OpenAi;
pub use opencode_go::OpenCodeGo;
pub use ready::{
    match_ready, more_specific_named, ready_chat_models, words as name_words, ReadyMatch,
    ReadyModel,
};
pub use resilience::{HttpConfig, RetryPolicy};
pub use session::{
    ManagedSession, SessionBackend, SessionEvent, SessionEventKind, SessionPolicy, SessionSnapshot,
    SessionState, SubscriptionRuntime,
};
pub use usage::{plan_brand, runs_out, subscription_usage, SubscriptionUsage, UsageWindow};

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// The connection failed, timed out or broke.
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    /// The provider refused the request for a reason a retry does not change.
    #[error("{provider} error: {detail}")]
    Api { provider: String, detail: String },
    /// A non-success HTTP status.
    #[error("{provider} returned {status}: {detail}")]
    Status {
        provider: String,
        status: u16,
        detail: String,
        /// The server's `retry-after`, when it sent one.
        retry_after: Option<std::time::Duration>,
    },
    /// The account behind the key has no credit left (HTTP 402). `detail` is the provider's own
    /// message ("Your balance is used up. Add credit to continue."). Sending again does not
    /// help until the person adds credit or picks another model.
    #[error("{detail}")]
    OutOfCredit { provider: String, detail: String },
    /// A subscription's usage limit is reached. It passes when its window resets, in hours:
    /// sending again now does not help, so the work waits. `words` is what the person reads.
    #[error("{words}")]
    UsageLimit {
        provider: String,
        words: String,
        /// When the window resets (Unix milliseconds), when the provider said.
        resets_at_ms: Option<u64>,
    },
    /// The provider removed the model (HTTP 410). Sending again fails the same way.
    #[error("{model} was retired by {provider}. Pick another model.")]
    Retired { provider: String, model: String },
    /// The provider reported a temporary failure inside a successful response (an
    /// `overloaded_error` event mid-stream).
    #[error("{provider} is overloaded: {detail}")]
    Overloaded { provider: String, detail: String },
    /// The reply could not be used as sent: a tool call whose arguments are not valid JSON
    /// (usually cut off). Running the tool with guessed arguments would be wrong.
    #[error("{provider} sent a malformed reply: {detail}")]
    Malformed { provider: String, detail: String },
    /// The vendor refused the form of the request (Codex refusing a typed reply schema), and
    /// the next request takes another form. Not the model's output: retried as sent again,
    /// never shown to the model as its mistake (ADR 0050).
    #[error("{provider} refused the request: {detail}")]
    Refused { provider: String, detail: String },
    /// A model a joined computer lends could not be used ([`lent`]). `words` is what the person
    /// reads. `choose`: no computer lends it, so another model must be chosen; otherwise
    /// sending again may work.
    #[error("{words}")]
    Away { words: String, choose: bool },
    #[error("missing credential: {0}")]
    MissingCredential(String),
    /// Nothing was chosen and nothing connected was found ([`NoModel`]).
    #[error("Choose a model.")]
    NoModel,
    #[error("serde: {0}")]
    Serde(#[from] serde_json::Error),
}

impl ProviderError {
    /// Whether the same request may succeed if sent again: network failures and timeouts,
    /// rate limits and server errors (408, 425, 429, 5xx), overload, and a malformed reply (a
    /// new generation may be well formed). A bad request, missing credentials or a refusal
    /// are not.
    pub fn is_transient(&self) -> bool {
        match self {
            ProviderError::Http(e) => {
                e.is_timeout() || e.is_connect() || e.is_request() || e.is_body()
            }
            ProviderError::Status { status, .. } => {
                matches!(status, 408 | 425 | 429) || (500..=599).contains(status)
            }
            ProviderError::Overloaded { .. }
            | ProviderError::Malformed { .. }
            | ProviderError::Refused { .. } => true,
            ProviderError::Api { .. }
            | ProviderError::OutOfCredit { .. }
            | ProviderError::UsageLimit { .. }
            | ProviderError::Retired { .. }
            | ProviderError::Away { .. }
            | ProviderError::MissingCredential(_)
            | ProviderError::NoModel
            | ProviderError::Serde(_) => false,
        }
    }

    /// Whether the model could not be reached at all: no connection, or no answer in time.
    /// It is worth waiting for (a network coming back), unlike an answer that refused.
    ///
    /// Not a server on this machine, and not a refused connection: nothing listens there (a
    /// local model that is not running), and waiting does not start it.
    pub fn is_unreachable(&self) -> bool {
        let ProviderError::Http(e) = self else {
            return false;
        };
        if !(e.is_connect() || e.is_timeout()) {
            return false;
        }
        let local = e.url().and_then(|u| u.host_str()).is_some_and(|h| {
            h == "localhost"
                || h.parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        let mut source: Option<&dyn std::error::Error> = std::error::Error::source(e);
        let mut refused = false;
        while let Some(s) = source {
            if let Some(io) = s.downcast_ref::<std::io::Error>() {
                refused |= io.kind() == std::io::ErrorKind::ConnectionRefused;
            }
            source = s.source();
        }
        !local && !refused
    }

    /// Whether the account behind the key is out of credit ([`ProviderError::OutOfCredit`]).
    pub fn is_out_of_credit(&self) -> bool {
        matches!(self, ProviderError::OutOfCredit { .. })
    }

    /// How long the server asked to wait, if it did.
    pub fn retry_after(&self) -> Option<std::time::Duration> {
        match self {
            ProviderError::Status { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, ProviderError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// A request from the model to run one tool.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// One message in the conversation. Carries tool calls (assistant) or a tool result
/// (tool), so the transcript round-trips across providers.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    /// Images that go with the text (a tool result's picture of a window), for a provider that
    /// reads them ([`Provider::reads_pictures`]). In memory only: never serialized.
    #[serde(skip)]
    pub pictures: Vec<Picture>,
    /// Why it must be remembered once its round is dropped. In memory only: never sent.
    #[serde(skip)]
    pub keep: Keep,
}

/// What the runtime knows of a message that has to outlive its round.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keep {
    #[default]
    Nothing,
    /// The result of a call that changes something.
    Change,
    /// A call that did not run: refused, denied or not answered.
    NotRun,
    /// What the person added while the task ran.
    Added,
}

/// An image a model sees.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// `image/png`, `image/jpeg`.
    pub media_type: String,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

impl Picture {
    pub fn base64(&self) -> String {
        base64(&self.bytes)
    }
    /// `data:image/png;base64,…`
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.base64())
    }
}

/// What one picture costs in a request, in tokens: about what the vendors charge for an image
/// of about 1280 pixels on its longer side.
pub const PICTURE_TOKENS: u32 = 1600;

/// Standard base64, padded.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self::text(Role::User, content)
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::text(Role::Assistant, content)
    }
    fn text(role: Role, content: impl Into<String>) -> Self {
        Message {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            pictures: Vec::new(),
            keep: Keep::Nothing,
        }
    }
    /// An assistant turn that requested tool calls.
    pub fn assistant_tool_calls(calls: Vec<ToolCall>) -> Self {
        Message {
            role: Role::Assistant,
            content: String::new(),
            tool_calls: calls,
            tool_call_id: None,
            tool_name: None,
            pictures: Vec::new(),
            keep: Keep::Nothing,
        }
    }
    /// The same message, marked as one to remember.
    pub fn kept(mut self, keep: Keep) -> Self {
        self.keep = keep;
        self
    }
    /// A tool result to feed back to the model.
    pub fn tool_result(call: &ToolCall, content: impl Into<String>) -> Self {
        Message {
            role: Role::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call.id.clone()),
            tool_name: Some(call.name.clone()),
            pictures: Vec::new(),
            keep: Keep::Nothing,
        }
    }
    /// The same message with images ([`Message::pictures`]).
    pub fn with_pictures(mut self, pictures: Vec<Picture>) -> Self {
        self.pictures = pictures;
        self
    }
}

/// A tool the model may call. `parameters` is a JSON Schema object.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// Token usage for one completion. The runtime treats tokens as a managed budget, so
/// every call reports what it cost. Providers fill this from the API's own accounting when
/// available; otherwise the runtime falls back to [`estimate_tokens`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// The whole prompt, cached part included.
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    /// True when the numbers came from the provider, false when estimated.
    pub measured: bool,
    /// The part of `prompt_tokens` the provider served from its prompt cache (0 when it
    /// reports nothing).
    #[serde(default)]
    pub cached_tokens: u32,
    /// The part of `prompt_tokens` written to the prompt cache on this call. Anthropic bills
    /// it above the normal input price; providers that cache for free report 0.
    #[serde(default)]
    pub cache_write_tokens: u32,
    /// How long the thread is after this call, where the fields above add up several requests
    /// ([`Usage::context`]); 0 when they are one request's.
    #[serde(default)]
    pub context_tokens: u32,
}

impl Usage {
    /// The size of the context after the call: what decides when a thread is too long.
    pub fn context(&self) -> u32 {
        match self.context_tokens {
            0 => self.total(),
            n => n,
        }
    }
    pub fn total(&self) -> u32 {
        self.prompt_tokens + self.completion_tokens
    }
    pub fn measured(prompt: u32, completion: u32) -> Self {
        Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            measured: true,
            cached_tokens: 0,
            cache_write_tokens: 0,
            context_tokens: 0,
        }
    }
    pub fn with_cached(mut self, cached: u32) -> Self {
        self.cached_tokens = cached;
        self
    }
    pub fn with_cache_write(mut self, written: u32) -> Self {
        self.cache_write_tokens = written;
        self
    }
    /// Prompt tokens neither read from nor written to a cache.
    pub fn uncached(&self) -> u32 {
        self.prompt_tokens
            .saturating_sub(self.cached_tokens)
            .saturating_sub(self.cache_write_tokens)
    }
}

/// A rough token estimate for text, used when a provider does not report usage.
/// ~4 characters per token is the usual English approximation; good enough for budgeting,
/// never used for billing.
pub fn estimate_tokens(text: &str) -> u32 {
    ((text.chars().count() as f32) / 4.0).ceil() as u32
}

/// The model's reply: free text and/or tool calls, plus what it cost.
#[derive(Clone, Debug, Default)]
pub struct Completion {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Usage,
}

/// One image returned by a provider's native image-generation API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedImage {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// One web search result from a provider's own search ([`Provider::web_search`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WebHit {
    pub title: String,
    pub url: String,
    /// A sentence about the page. Empty when the search gave none.
    #[serde(default)]
    pub snippet: String,
}

/// What a provider's search is asked for, and the shape its answer must have. Shared by the
/// providers that search through a model call (the CLIs).
pub(crate) fn search_prompt(query: &str, limit: usize) -> String {
    format!(
        "Search the web for: {query}\n\nReturn up to {limit} results from the search, each with \
         its title, url and one sentence from or about the page. Do not answer the question \
         yourself; only report what the search found."
    )
}

pub(crate) const SEARCH_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"properties":{"results":{"type":"array","items":{"type":"object","additionalProperties":false,"properties":{"title":{"type":"string"},"url":{"type":"string"},"snippet":{"type":"string"}},"required":["title","url","snippet"]}}},"required":["results"]}"#;

/// The hits of a reply shaped by [`SEARCH_SCHEMA`], at most `limit`, web links only.
pub(crate) fn hits_from(reply: &serde_json::Value, limit: usize) -> Vec<WebHit> {
    reply["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| serde_json::from_value::<WebHit>(r.clone()).ok())
        .filter(|h| h.url.starts_with("http://") || h.url.starts_with("https://"))
        .take(limit)
        .collect()
}

/// Receives incremental answer text while a streaming completion arrives. It is called from
/// inside the provider's future, so it must be cheap and must not block. An empty piece only
/// marks that the reply started, once: it is not text shown.
pub type TextSink<'a> = &'a (dyn Fn(&str) + Send + Sync);

/// A model backend. One required method; everything else is translation inside the impl.
#[async_trait]
pub trait Provider: Send + Sync {
    /// An immutable view bound to this conversation. `None` keeps this provider unchanged.
    /// Wrappers forward binding and preserve their shared accounting state.
    fn for_conversation(
        &self,
        _conversation: &str,
    ) -> Result<Option<std::sync::Arc<dyn Provider>>> {
        Ok(None)
    }
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Result<Completion>;
    /// Like [`complete`](Provider::complete), but delivers answer text to `on_text` as it is
    /// generated. The returned [`Completion`] is the same as a non-streaming call would give.
    /// The default emits the whole text once, so every provider is usable by a streaming
    /// front-end; providers with a native streaming API override it.
    async fn complete_streaming(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: TextSink<'_>,
    ) -> Result<Completion> {
        let c = self.complete(system, messages, tools).await?;
        if !c.content.is_empty() {
            on_text(&c.content);
        }
        Ok(c)
    }
    /// Search the web with the vendor's own search. `None`: this provider has none. The
    /// default has none; wrappers forward to what they wrap.
    async fn web_search(&self, _query: &str, _limit: usize) -> Option<Result<Vec<WebHit>>> {
        None
    }
    /// Whether this model can decide to call its provider's image generator.
    fn generates_images(&self) -> bool {
        false
    }
    /// Generate one image. `None` means this provider has no native image generator.
    async fn generate_image(&self, _prompt: &str) -> Option<Result<GeneratedImage>> {
        None
    }
    /// Whether this provider sends [`Message::pictures`] to a model that reads them. When it
    /// doesn't, pictures are left out and the text says so. The default doesn't; wrappers
    /// forward to what they wrap.
    fn reads_pictures(&self) -> bool {
        false
    }
    /// The input tokens one request to this model may have, when known. The harness sizes its
    /// request budget from it (ADR 0050). The default is unknown; wrappers forward to what
    /// they wrap.
    fn context_window(&self) -> Option<u32> {
        None
    }
    /// Whether the vendor caches the system prompt only as a whole, so any change in it
    /// writes all of it to the cache again. The harness then keeps a turn's own content out of
    /// the opening request. The default is no; wrappers forward to what they wrap.
    fn caches_system_prompt_whole(&self) -> bool {
        false
    }
    /// Whether a call may go to a sign-in another computer lends ([`lent`]). The default is no;
    /// wrappers forward to what they wrap.
    fn may_be_lent(&self) -> bool {
        false
    }
    /// Whether this is a model at all. [`NoModel`] is not: nothing was chosen and nothing is
    /// connected. Wrappers forward to what they wrap.
    fn chosen(&self) -> bool {
        true
    }
    /// A new piece of work begins: a chain that stayed with another model goes back to its
    /// first one.
    fn start_over(&self) {}
    /// Human description, e.g. "ollama qwen3:4b-instruct".
    fn describe(&self) -> String;
    /// The model identifier this provider targets (e.g. "qwen3:4b-instruct"). Used by
    /// metrics and the router; defaults to [`describe`](Provider::describe).
    fn model_id(&self) -> String {
        self.describe()
    }
    /// The account connection this provider was bound to. Zero for an unversioned provider.
    fn connection_revision(&self) -> u64 {
        0
    }
}

/// Build a provider from the environment:
/// - `ARK_PROVIDER` = ollama | openai | anthropic | claude | codex | opencode, or a named endpoint
///   ([`endpoints`]). Unset: [`NoModel`]; the runtime then starts on the person's saved choice
///   or on [`default_model`] (ADR 0142), never on a guessed local model.
/// - `ARK_MODEL` overrides the model
/// - API keys from `OPENAI_API_KEY` / `ANTHROPIC_API_KEY`, else a saved key ([`keys`])
pub fn from_env() -> Result<Box<dyn Provider>> {
    match std::env::var("ARK_PROVIDER") {
        Ok(which) => build_box(&which, std::env::var("ARK_MODEL").ok()),
        Err(_) => Ok(Box::new(NoModel)),
    }
}

/// No model: nothing was chosen and nothing connected was found. It describes itself as
/// nothing, so a front-end asks for a model, and a turn on it fails with "Choose a model."
pub struct NoModel;

#[async_trait]
impl Provider for NoModel {
    fn chosen(&self) -> bool {
        false
    }
    fn describe(&self) -> String {
        String::new()
    }
    async fn complete(
        &self,
        _system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> Result<Completion> {
        Err(ProviderError::NoModel)
    }
}

/// A provider for `which` and `model`; a `>` chain in the model (`deepseek-v4-pro>claude:sonnet`)
/// or [`fallback::ENV`] makes it a [`Fallback`] (ADR 0158). A model of the chain that cannot be
/// built is left out; with none built, the first one's error.
fn build_box(which: &str, model: Option<String>) -> Result<Box<dyn Provider>> {
    let (model, rest) = match model {
        Some(m) => {
            let (first, rest) = fallback::split(&m);
            (Some(first), rest)
        }
        None => (None, fallback::split("").1),
    };
    let first = build_one(which, model);
    if rest.is_empty() {
        return first;
    }
    let mut links: Vec<Box<dyn Provider>> = Vec::new();
    let mut error = None;
    match first {
        Ok(p) => links.push(p),
        Err(e) => {
            tracing::warn!(error = %e, "the first model of the chain was left out");
            error = Some(e);
        }
    }
    for spec in rest {
        let (p, m) = match spec.split_once(':') {
            Some((p, m)) => (p.to_string(), Some(m.to_string())),
            None => (spec.clone(), None),
        };
        match build_one(&p, m) {
            Ok(link) => links.push(link),
            Err(e) => {
                tracing::warn!(model = %spec, error = %e, "a model of the chain was left out")
            }
        }
    }
    match links.len() {
        0 => Err(error.unwrap_or(ProviderError::NoModel)),
        1 => Ok(links.remove(0)),
        _ => Ok(Box::new(Fallback::new(
            links.into_iter().map(std::sync::Arc::from).collect(),
        ))),
    }
}

/// One model of a chain already decided ([`pick`]): nothing is added to it.
pub fn build_link(spec: &str) -> Result<std::sync::Arc<dyn Provider>> {
    let (provider, model) = session::split_spec(spec);
    let model = (!model.is_empty()).then(|| model.to_string());
    Ok(std::sync::Arc::from(build_one(provider, model)?))
}

fn build_one(which: &str, model: Option<String>) -> Result<Box<dyn Provider>> {
    if which.contains('~') {
        let account = accounts::get(which)?.ok_or_else(|| {
            ProviderError::MissingCredential("Choose an account in Models.".into())
        })?;
        return accounts::build(account, model.unwrap_or_default());
    }
    match which {
        pick::AUTO => Err(ProviderError::Api {
            provider: "model".into(),
            detail: "\"ARK chooses\" works for an agent; choose a model here.".into(),
        }),
        "" => Err(ProviderError::Api {
            provider: "model".into(),
            detail: format!(
                "say which provider: <provider>:{}",
                model.as_deref().unwrap_or("<model>")
            ),
        }),
        "ollama" => Ok(Box::new(Ollama::new(
            model.unwrap_or_else(|| "qwen3:4b-instruct".into()),
        ))),
        "openai" => Ok(Box::new(OpenAi::from_env(
            model.unwrap_or_else(|| "gpt-4o-mini".into()),
        )?)),
        "anthropic" => Ok(Box::new(Anthropic::from_env(
            model.unwrap_or_else(|| "claude-sonnet-5-5".into()),
        )?)),
        "opencode-go" => Ok(Box::new(OpenCodeGo::new(model.ok_or_else(|| ProviderError::Api {
            provider: "opencode-go".into(),
            detail: "choose an OpenCode Go model".into(),
        })?)?)),
        "claude" => Ok(Box::new(CliModel::try_new(
            Cli::Claude,
            model.unwrap_or_default(),
        )?)),
        "codex" => Ok(Box::new(CliModel::try_new(
            Cli::Codex,
            model.unwrap_or_default(),
        )?)),
        "opencode" => Ok(Box::new(CliModel::try_new(
            Cli::Opencode,
            model.unwrap_or_default(),
        )?)),
        lent::PROVIDER => Ok(Box::new(lent::LentModel::new(&model.unwrap_or_default())?)),
        "mock" => {
            let path = std::env::var("ARK_MOCK_SCRIPT")
                .map_err(|_| ProviderError::MissingCredential("ARK_MOCK_SCRIPT".into()))?;
            Ok(Box::new(MockProvider::from_script_file(
                std::path::Path::new(&path),
            )?))
        }
        other => match endpoints::endpoint(other) {
            Some(e) => {
                let model = model.filter(|m| !m.trim().is_empty()).ok_or_else(|| {
                    ProviderError::Api {
                        provider: other.into(),
                        detail: format!("say which model: {other}:<model>"),
                    }
                })?;
                let key = e
                    .api_key()
                    .ok_or_else(|| ProviderError::MissingCredential(e.key_var()))?;
                Ok(Box::new(
                    OpenAi::new(e.base_url, model, key)
                        .named(other)
                        .with_context_window(e.context_window),
                ))
            }
            None => Err(ProviderError::Api {
                provider: other.into(),
                detail: "unknown provider (use ollama|openai|anthropic|claude|codex|opencode|mock, or a named endpoint)"
                    .into(),
            }),
        },
    }
}

/// Build a shared provider by name — the [`std::sync::Arc`] form the model router uses so
/// several roles can share one backend.
pub fn build(which: &str, model: Option<String>) -> Result<std::sync::Arc<dyn Provider>> {
    Ok(std::sync::Arc::from(build_box(which, model)?))
}

/// The environment default provider as a shared [`std::sync::Arc`].
pub fn from_env_arc() -> Result<std::sync::Arc<dyn Provider>> {
    Ok(std::sync::Arc::from(from_env()?))
}

/// Sanitize an action name (`fs.read`) into a tool name providers accept (`fs__read`);
/// `unmangle` reverses it. Some tool-calling APIs forbid `.` in tool names.
pub fn mangle_tool_name(action: &str) -> String {
    action.replace('.', "__")
}
pub fn unmangle_tool_name(tool: &str) -> String {
    tool.replace("__", ".")
}

#[cfg(test)]
mod picture_tests {
    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(super::base64(&[0xff, 0xfe, 0x00]), "//4A");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_name_mangling_roundtrips() {
        assert_eq!(mangle_tool_name("fs.read"), "fs__read");
        assert_eq!(unmangle_tool_name("fs__read"), "fs.read");
        assert_eq!(unmangle_tool_name(&mangle_tool_name("web.get")), "web.get");
    }

    #[test]
    fn tool_result_message_links_call() {
        let call = ToolCall {
            id: "call_1".into(),
            name: "fs.read".into(),
            arguments: serde_json::json!({}),
        };
        let m = Message::tool_result(&call, "{\"lines\":3}");
        assert!(matches!(m.role, Role::Tool));
        assert_eq!(m.tool_call_id.as_deref(), Some("call_1"));
        assert_eq!(m.tool_name.as_deref(), Some("fs.read"));
    }

    #[test]
    fn token_estimate_is_chars_over_four() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(Usage::measured(10, 3).total(), 13);
    }

    #[tokio::test]
    async fn mock_provider_records_and_replays() {
        use mock::MockProvider;
        let p = MockProvider::new(
            "test-model",
            vec![Completion {
                content: "hi".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            }],
        );
        let out = p.complete("sys", &[Message::user("q")], &[]).await.unwrap();
        assert_eq!(out.content, "hi");
        assert!(
            out.usage.measured,
            "mock fills usage when script leaves it default"
        );
        assert_eq!(p.call_count(), 1);
        assert_eq!(p.recorded()[0].system, "sys");
        assert_eq!(p.model_id(), "test-model");
    }

    #[test]
    fn unknown_provider_errors() {
        std::env::set_var("ARK_PROVIDER", "does-not-exist");
        assert!(from_env().is_err());
        std::env::remove_var("ARK_PROVIDER");
    }
}
