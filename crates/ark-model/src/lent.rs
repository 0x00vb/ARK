//! A model a joined computer lends (ADR 0149). A runtime with no model of its own (a hosted one)
//! can use the Claude Code, Codex or OpenCode sign-in of a computer that joined it. One `complete` call
//! goes to that computer, runs there in a CLI with its tools off, and comes back as text and
//! tool calls: the runtime runs every tool, and no credential leaves the computer.
//!
//! The spec is `lent:<provider>:<model>` (`lent:claude:sonnet`, `lent:claude~<id>:opus@high`).
//! An app that reaches such computers registers a [`Lender`] with [`register`], as an app
//! registers an [`Endpoint`](crate::Endpoint). This module never names who lends.
//!
//! ```text
//! runtime: LentModel ── Lender::complete(Call) ──► computer: [`run`] in a CLI, tools off
//!                    ◄── Event::Text ... Event::Done / Event::Error ──
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, Weak};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cli::{self, Cli, CliModel};
use crate::{
    Backend, BackendKind, Completion, Message, ModelOption, Picture, Provider, ProviderError,
    Result, TextSink, ToolCall, ToolDef, Usage,
};

/// The provider name in a model spec.
pub const PROVIDER: &str = "lent";
/// The version of [`Call`].
pub const VERSION: u32 = 1;
/// The most a request body is, in bytes.
pub const MAX_BODY: usize = 8 * 1024 * 1024;
/// The most pictures a request carries.
pub const MAX_PICTURES: usize = 4;

/// What a computer answers in an [`Event::Error`]: a code a runtime words for the person.
pub mod code {
    /// The computer did not answer, or stopped.
    pub const AWAY: &str = "away";
    /// Too many calls at once, or the day's share is used.
    pub const BUSY: &str = "busy";
    /// Lending is off, or the provider is not one that is lent.
    pub const NOT_LENT: &str = "not_lent";
    /// The program is missing or signed out there.
    pub const SIGNED_OUT: &str = "signed_out";
    /// The request is larger than a computer takes.
    pub const TOO_LARGE: &str = "too_large";
    /// The call ran and failed; `words` says why.
    pub const FAILED: &str = "failed";
}

/// What a computer offers to lend: one of its sign-ins, with the models it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// `claude`, `codex`, `opencode`, or an account of one (`claude~<id>`).
    pub provider: String,
    pub label: String,
    pub models: Vec<ModelOption>,
    /// Signed in and usable now.
    pub ready: bool,
}

/// A picture on the wire.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WirePicture {
    pub media_type: String,
    pub data: String,
}

/// A message on the wire: the message and its pictures.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WireMessage {
    #[serde(flatten)]
    pub message: Message,
    #[serde(default)]
    pub pictures: Vec<WirePicture>,
}

/// One call to lend: what a runtime asks a computer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Call {
    pub v: u32,
    pub provider: String,
    pub model: String,
    /// The chat it is for: a runtime keeps a chat on the computer that served it.
    pub conversation: String,
    pub system: String,
    pub messages: Vec<WireMessage>,
    pub tools: Vec<ToolDef>,
    #[serde(default)]
    pub search: bool,
}

impl Call {
    pub fn new(
        provider: &str,
        model: &str,
        conversation: &str,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Call {
        Call {
            v: VERSION,
            provider: provider.into(),
            model: model.into(),
            conversation: conversation.into(),
            system: system.into(),
            messages: messages
                .iter()
                .map(|m| WireMessage {
                    message: m.clone(),
                    pictures: m
                        .pictures
                        .iter()
                        .map(|p| WirePicture {
                            media_type: p.media_type.clone(),
                            data: p.base64(),
                        })
                        .collect(),
                })
                .collect(),
            tools: tools.to_vec(),
            search: false,
        }
    }

    /// How many pictures the messages carry.
    pub fn pictures(&self) -> usize {
        self.messages.iter().map(|m| m.pictures.len()).sum()
    }

    /// The messages with their pictures decoded.
    pub fn messages(&self) -> Result<Vec<Message>> {
        use base64::Engine as _;
        self.messages
            .iter()
            .map(|w| {
                let mut message = w.message.clone();
                message.pictures = w
                    .pictures
                    .iter()
                    .map(|p| {
                        let bytes = base64::engine::general_purpose::STANDARD
                            .decode(&p.data)
                            .map_err(|_| ProviderError::Api {
                                provider: PROVIDER.into(),
                                detail: "a picture is not base64".into(),
                            })?;
                        Ok(Picture {
                            media_type: p.media_type.clone(),
                            bytes: Arc::new(bytes),
                        })
                    })
                    .collect::<Result<_>>()?;
                Ok(message)
            })
            .collect()
    }
}

#[derive(Serialize, Deserialize)]
struct WireDone {
    content: String,
    tool_calls: Vec<ToolCall>,
    usage: Usage,
}

/// One line of the answer to a [`Call`].
#[derive(Clone, Debug)]
pub enum Event {
    /// More of the reply.
    Text(String),
    /// The reply, whole.
    Done(Completion),
    Error {
        code: String,
        words: String,
    },
}

impl Event {
    pub fn to_json(&self) -> Value {
        match self {
            Event::Text(t) => json!({ "text": t }),
            Event::Done(c) => json!({ "done": WireDone {
                content: c.content.clone(),
                tool_calls: c.tool_calls.clone(),
                usage: c.usage,
            } }),
            Event::Error { code, words } => json!({ "error": { "code": code, "words": words } }),
        }
    }

    pub fn from_json(v: &Value) -> Option<Event> {
        if let Some(t) = v["text"].as_str() {
            return Some(Event::Text(t.to_string()));
        }
        if !v["done"].is_null() {
            let d: WireDone = serde_json::from_value(v["done"].clone()).ok()?;
            return Some(Event::Done(Completion {
                content: d.content,
                tool_calls: d.tool_calls,
                usage: d.usage,
            }));
        }
        let e = &v["error"];
        Some(Event::Error {
            code: e["code"].as_str()?.to_string(),
            words: e["words"].as_str().unwrap_or("").to_string(),
        })
    }
}

/// Who answers a [`Call`]: an app's way to reach the computers that lend.
#[async_trait]
pub trait Lender: Send + Sync {
    /// What the computers it reaches lend now, labelled for a picker, ready ones only.
    async fn offers(&self) -> Vec<Offer>;
    /// Run `call` on a computer. Text goes to `on_text` as it arrives. [`ProviderError::Away`]
    /// when no computer can, with the words for the person.
    async fn complete(&self, call: &Call, on_text: TextSink<'_>) -> Result<Completion>;
}

static LENDERS: RwLock<Vec<Weak<dyn Lender>>> = RwLock::new(Vec::new());

/// Use `lender` for `lent:` models while it lives. Registering it again changes nothing. A
/// lender that is dropped is forgotten.
pub fn register(lender: &Arc<dyn Lender>) {
    let mut all = LENDERS.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|w| w.strong_count() > 0);
    let weak = Arc::downgrade(lender);
    if !all.iter().any(|w| Weak::ptr_eq(w, &weak)) {
        all.push(weak);
    }
}

fn lenders() -> Vec<Arc<dyn Lender>> {
    LENDERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(Weak::upgrade)
        .collect()
}

/// Whether the model spec `spec` is one a computer lends.
pub fn is_lent(spec: &str) -> bool {
    crate::session::split_spec(spec).0 == PROVIDER
}

/// What the person calls a provider's models.
pub fn person_name(provider: &str) -> &'static str {
    match provider.split('~').next() {
        Some("claude") => "Claude",
        Some("codex") => "ChatGPT",
        Some("opencode") => "OpenCode",
        _ => "an AI",
    }
}

/// The words when no computer lends `provider`.
pub fn no_lender(provider: &str) -> String {
    format!(
        "No computer of yours is lending {} right now. Open ARK on your Mac, or choose an AI.",
        person_name(provider)
    )
}

/// Whether `provider` is one a computer may lend: Claude Code, Codex or OpenCode, or an account
/// of one.
pub fn lendable_provider(provider: &str) -> bool {
    match provider.split_once('~') {
        Some((base, id)) => Cli::of(base).is_some() && uuid::Uuid::parse_str(id).is_ok(),
        None => Cli::of(provider).is_some(),
    }
}

/// A model reached through a computer that lends it.
#[derive(Clone)]
pub struct LentModel {
    provider: String,
    model: String,
    conversation: String,
}

impl LentModel {
    /// `claude:sonnet`, `claude~<id>:opus@high`: the part of a spec after `lent:`.
    pub fn new(spec: &str) -> Result<Self> {
        let (provider, model) = spec.split_once(':').unwrap_or((spec, ""));
        if !lendable_provider(provider) {
            return Err(ProviderError::Api {
                provider: PROVIDER.into(),
                detail: format!(
                    "say what is lent: {PROVIDER}:claude:<model>, {PROVIDER}:codex:<model> or {PROVIDER}:opencode:<model>"
                ),
            });
        }
        Ok(LentModel {
            provider: provider.into(),
            model: model.into(),
            conversation: String::new(),
        })
    }

    async fn run(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: TextSink<'_>,
    ) -> Result<Completion> {
        self.run_on(lenders(), system, messages, tools, on_text)
            .await
    }

    async fn run_on(
        &self,
        lenders: Vec<Arc<dyn Lender>>,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: TextSink<'_>,
    ) -> Result<Completion> {
        let call = Call::new(
            &self.provider,
            &self.model,
            &self.conversation,
            system,
            messages,
            tools,
        );
        let sent = AtomicBool::new(false);
        let sink = |t: &str| {
            // An empty piece shows nothing, so another computer may still take the call.
            if !t.is_empty() {
                sent.store(true, Ordering::Relaxed);
            }
            on_text(t)
        };
        let mut away = None;
        for lender in lenders {
            match lender.complete(&call, &sink).await {
                Err(ProviderError::Away {
                    words,
                    choose: true,
                }) if !sent.load(Ordering::Relaxed) => {
                    away.get_or_insert(words);
                }
                result => return result,
            }
        }
        Err(ProviderError::Away {
            words: away.unwrap_or_else(|| no_lender(&self.provider)),
            choose: true,
        })
    }
}

#[async_trait]
impl Provider for LentModel {
    fn for_conversation(&self, conversation: &str) -> Result<Option<Arc<dyn Provider>>> {
        Ok(Some(Arc::new(LentModel {
            conversation: conversation.into(),
            ..self.clone()
        })))
    }

    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Result<Completion> {
        self.run(system, messages, tools, &|_| {}).await
    }

    async fn complete_streaming(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: TextSink<'_>,
    ) -> Result<Completion> {
        self.run(system, messages, tools, on_text).await
    }

    /// What the lending computer's CLI reads: OpenCode here takes text only.
    fn reads_pictures(&self) -> bool {
        Cli::of(self.provider.split('~').next().unwrap_or("")) != Some(Cli::Opencode)
    }

    fn context_window(&self) -> Option<u32> {
        Cli::of(self.provider.split('~').next().unwrap_or("")).map(Cli::context_window)
    }

    fn caches_system_prompt_whole(&self) -> bool {
        self.provider.starts_with("claude")
    }

    fn describe(&self) -> String {
        format!("{PROVIDER} {}:{}", self.provider, self.model)
    }

    fn model_id(&self) -> String {
        format!("{PROVIDER}:{}:{}", self.provider, self.model)
    }
}

/// The lent models for a picker: for each provider the first lender offers, one backend named
/// as the lender labelled it.
pub(crate) async fn backends() -> Vec<Backend> {
    let mut out: Vec<Backend> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for lender in lenders() {
        for offer in lender.offers().await.into_iter().filter(|o| o.ready) {
            if seen.contains(&offer.provider) {
                continue;
            }
            seen.push(offer.provider.clone());
            let prefixed = |id: &str| format!("{}:{id}", offer.provider);
            let mut backend = Backend {
                provider: PROVIDER.into(),
                label: offer.label.clone(),
                identity: None,
                kind: BackendKind::Lent,
                ready: true,
                detail: String::new(),
                fix: None,
                models: offer.models.iter().map(|m| prefixed(&m.id)).collect(),
                model_options: offer
                    .models
                    .iter()
                    .map(|m| ModelOption {
                        id: prefixed(&m.id),
                        ..m.clone()
                    })
                    .collect(),
                step: None,
            };
            crate::catalog::with_options(&mut backend);
            out.push(backend);
        }
    }
    out
}

/// What this computer would lend: its own Claude Code, Codex and OpenCode sign-ins and their accounts,
/// whether or not they are ready. Never a key, an endpoint or a local model.
pub async fn lendable() -> Vec<Offer> {
    crate::catalog::own(None)
        .await
        .into_iter()
        .filter(|b| b.kind == BackendKind::Subscription && lendable_provider(&b.provider))
        .map(|b| Offer {
            provider: b.provider,
            label: b.label,
            models: b.model_options,
            ready: b.ready,
        })
        .collect()
}

/// Whether the program behind `provider` is installed and signed in on this computer.
pub async fn signed_in(provider: &str) -> bool {
    let Some(cli) = Cli::of(provider.split('~').next().unwrap_or("")) else {
        return false;
    };
    let status = match provider.contains('~') {
        true => match crate::accounts::get(provider) {
            Ok(Some(account)) => cli::account_status(cli, &account).await,
            _ => return false,
        },
        false => cli::status(cli).await,
    };
    status.installed && status.signed_in
}

/// Run a lent call here: the CLI of `call.provider` with its tools off, in `dir` (an empty
/// folder the caller makes and removes). Text goes to `on_text`. A program started this way
/// ends with the future.
pub async fn run(call: &Call, dir: PathBuf, on_text: TextSink<'_>) -> Result<Completion> {
    if !lendable_provider(&call.provider) {
        return Err(ProviderError::Api {
            provider: PROVIDER.into(),
            detail: "that provider is not lent".into(),
        });
    }
    let (base, _) = call
        .provider
        .split_once('~')
        .unwrap_or((&call.provider, ""));
    let cli = Cli::of(base).ok_or_else(|| ProviderError::Api {
        provider: PROVIDER.into(),
        detail: "that provider is not lent".into(),
    })?;
    let model = match call.provider.contains('~') {
        true => {
            let account = crate::accounts::get(&call.provider)?.ok_or_else(|| {
                ProviderError::MissingCredential("that account is not on this computer".into())
            })?;
            CliModel::for_account(cli, call.model.clone(), account)?
        }
        false => CliModel::try_new(cli, call.model.clone())?,
    };
    let messages = call.messages()?;
    model
        .in_dir(dir)
        .complete_streaming(&call.system, &messages, &call.tools, on_text)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A computer that lends a scripted reply of Claude.
    struct Scripted {
        calls: Mutex<Vec<Call>>,
        reply: Completion,
    }

    #[async_trait]
    impl Lender for Scripted {
        async fn offers(&self) -> Vec<Offer> {
            Vec::new()
        }

        async fn complete(&self, call: &Call, on_text: TextSink<'_>) -> Result<Completion> {
            if call.provider != "claude" {
                return Err(ProviderError::Away {
                    words: "only Claude".into(),
                    choose: true,
                });
            }
            self.calls.lock().unwrap().push(call.clone());
            on_text("Hel");
            on_text("lo");
            Ok(self.reply.clone())
        }
    }

    #[tokio::test]
    async fn a_lent_model_streams_text_and_returns_tool_calls() {
        let scripted = Arc::new(Scripted {
            calls: Mutex::new(Vec::new()),
            reply: Completion {
                content: "Hello".into(),
                tool_calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "fs.read".into(),
                    arguments: json!({"path": "a"}),
                }],
                usage: Usage::measured(10, 2),
            },
        });
        let lender: Arc<dyn Lender> = scripted.clone();
        register(&lender);
        let model = LentModel::new("claude:sonnet").unwrap();
        let bound = model.for_conversation("chat-1").unwrap().unwrap();
        let seen = Mutex::new(String::new());
        let tools = [ToolDef {
            name: "fs.read".into(),
            description: "Read".into(),
            parameters: json!({"type": "object"}),
        }];
        let picture = Picture {
            media_type: "image/png".into(),
            bytes: Arc::new(vec![1, 2, 3]),
        };
        let done = bound
            .complete_streaming(
                "sys",
                &[Message::user("hi").with_pictures(vec![picture.clone()])],
                &tools,
                &|t| seen.lock().unwrap().push_str(t),
            )
            .await
            .unwrap();
        assert_eq!(seen.lock().unwrap().as_str(), "Hello");
        assert_eq!(done.content, "Hello");
        assert_eq!(done.tool_calls[0].name, "fs.read");
        assert_eq!(done.usage.total(), 12);
        let call = scripted.calls.lock().unwrap()[0].clone();
        assert_eq!(
            (
                call.provider.as_str(),
                call.model.as_str(),
                call.conversation.as_str()
            ),
            ("claude", "sonnet", "chat-1")
        );
        assert_eq!(call.tools.len(), 1);
        assert_eq!(call.messages().unwrap()[0].pictures, vec![picture]);
    }

    /// Starts a reply, sends no text, and cannot go on.
    struct Starting;

    #[async_trait]
    impl Lender for Starting {
        async fn offers(&self) -> Vec<Offer> {
            Vec::new()
        }

        async fn complete(&self, _call: &Call, on_text: TextSink<'_>) -> Result<Completion> {
            on_text("");
            Err(ProviderError::Away {
                words: "stopped".into(),
                choose: true,
            })
        }
    }

    #[tokio::test]
    async fn a_lent_reply_that_only_started_still_goes_to_the_next_computer() {
        let next = Arc::new(Scripted {
            calls: Mutex::new(Vec::new()),
            reply: Completion::default(),
        });
        let model = LentModel::new("claude:sonnet").unwrap();
        let lenders: Vec<Arc<dyn Lender>> = vec![Arc::new(Starting), next.clone()];
        model
            .run_on(lenders, "sys", &[Message::user("hi")], &[], &|_| {})
            .await
            .unwrap();
        assert_eq!(next.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn no_lender_says_away() {
        let model = LentModel::new("codex:default").unwrap();
        let err = model
            .run_on(Vec::new(), "sys", &[Message::user("hi")], &[], &|_| {})
            .await
            .unwrap_err();
        match err {
            ProviderError::Away { words, choose: true } => assert_eq!(
                words,
                "No computer of yours is lending ChatGPT right now. Open ARK on your Mac, or choose an AI."
            ),
            other => panic!("not away: {other}"),
        }
    }

    #[test]
    fn only_claude_codex_opencode_and_their_accounts_are_lent() {
        assert!(LentModel::new("claude:sonnet").is_ok());
        assert!(LentModel::new("codex:default@high").is_ok());
        assert!(LentModel::new("opencode:anthropic/claude-sonnet-4-5").is_ok());
        assert_eq!(person_name("opencode"), "OpenCode");
        assert!(LentModel::new("claude~f47ac10b-58cc-4372-a567-0e02b2c3d479:opus").is_ok());
        for spec in [
            "openai:gpt-5",
            "ollama:tiny",
            "claude~nope:x",
            "router:m",
            "",
        ] {
            assert!(LentModel::new(spec).is_err(), "{spec}");
        }
    }

    #[test]
    fn a_call_and_its_events_round_trip_with_pictures() {
        let picture = Picture {
            media_type: "image/png".into(),
            bytes: Arc::new(vec![9, 8, 7]),
        };
        let call = Call::new(
            "claude",
            "sonnet",
            "chat",
            "sys",
            &[Message::user("look").with_pictures(vec![picture.clone()])],
            &[],
        );
        let wire: Call = serde_json::from_value(serde_json::to_value(&call).unwrap()).unwrap();
        assert_eq!(wire.pictures(), 1);
        assert_eq!(wire.messages().unwrap()[0].pictures, vec![picture]);
        let done = Event::Done(Completion {
            content: "x".into(),
            tool_calls: vec![],
            usage: Usage::measured(1, 2),
        });
        for event in [
            Event::Text("a".into()),
            done,
            Event::Error {
                code: code::BUSY.into(),
                words: "later".into(),
            },
        ] {
            let again = Event::from_json(&event.to_json()).unwrap();
            assert_eq!(again.to_json(), event.to_json());
        }
    }
}
