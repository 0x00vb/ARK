//! A chain of models: a call goes to the first model that is not resting, and a model whose
//! call fails rests for [`REST`] while the next one answers (ADR 0158).
//!
//! A chain is written in a model spec with `>`: `opencode-go:deepseek-v4-pro>claude:sonnet`.
//! `ARK_MODEL_FALLBACK` (comma-separated specs) is added to the end of every chain.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::{
    Completion, GeneratedImage, Message, Provider, ProviderError, Result, TextSink, ToolDef,
    WebHit,
};

/// How long a model whose call failed is skipped before it is asked again.
pub const REST: Duration = Duration::from_secs(300);

/// The separator between the models of a chain in a spec.
pub const SEPARATOR: char = '>';

/// The variable whose comma-separated specs end every chain.
pub const ENV: &str = "ARK_MODEL_FALLBACK";

/// A chain of models asked in order.
pub struct Fallback {
    links: Vec<Arc<dyn Provider>>,
    state: Arc<Mutex<State>>,
}

struct State {
    resting_until: Vec<Option<Instant>>,
    /// The link that answered last: what the chain describes itself as.
    current: usize,
}

impl Fallback {
    /// A chain of `links`, asked in order. At least one link.
    pub fn new(links: Vec<Arc<dyn Provider>>) -> Self {
        let n = links.len();
        Fallback {
            links,
            state: Arc::new(Mutex::new(State {
                resting_until: vec![None; n],
                current: 0,
            })),
        }
    }

    /// The links to ask now, in order: those not resting, then the resting ones (a chain
    /// whose every model rests still tries them all).
    fn order(&self) -> Vec<usize> {
        let now = Instant::now();
        let st = self.state.lock().unwrap();
        let (ready, resting): (Vec<usize>, Vec<usize>) = (0..self.links.len())
            .partition(|i| st.resting_until[*i].is_none_or(|t| t <= now));
        ready.into_iter().chain(resting).collect()
    }

    fn answered(&self, i: usize) {
        let mut st = self.state.lock().unwrap();
        st.resting_until[i] = None;
        st.current = i;
    }

    fn failed(&self, i: usize) {
        self.state.lock().unwrap().resting_until[i] = Some(Instant::now() + REST);
    }

    fn current(&self) -> &Arc<dyn Provider> {
        &self.links[self.state.lock().unwrap().current]
    }

    async fn ask<'a, F, Fut>(&'a self, call: F) -> Result<Completion>
    where
        F: Fn(&'a Arc<dyn Provider>) -> Fut,
        Fut: std::future::Future<Output = (Result<Completion>, bool)>,
    {
        let mut errors = Vec::new();
        for i in self.order() {
            let (result, streamed) = call(&self.links[i]).await;
            match result {
                Ok(c) => {
                    self.answered(i);
                    return Ok(c);
                }
                Err(e) if !moves_on(&e) || streamed => return Err(e),
                Err(e) => {
                    tracing::warn!(model = %self.links[i].describe(), error = %e, "model failed; asking the next in its chain");
                    self.failed(i);
                    errors.push((i, e));
                }
            }
        }
        match errors.len() {
            1 => Err(errors.remove(0).1),
            _ => Err(ProviderError::Api {
                provider: "models".into(),
                detail: errors
                    .iter()
                    .map(|(i, e)| format!("{}: {e}", self.links[*i].describe()))
                    .collect::<Vec<_>>()
                    .join("; "),
            }),
        }
    }
}

/// Whether a failed call goes on to the next model. Not when no model was chosen, and not for
/// the failures the harness sends again to the same model (a malformed reply, a refused form).
fn moves_on(e: &ProviderError) -> bool {
    !matches!(
        e,
        ProviderError::NoModel | ProviderError::Malformed { .. } | ProviderError::Refused { .. }
    )
}

/// `spec` without the chain after its first model, and the specs of the chain: the rest of
/// `spec` split at [`SEPARATOR`], then [`ENV`]'s.
pub fn split(spec: &str) -> (String, Vec<String>) {
    let mut parts = spec.split(SEPARATOR).map(str::trim);
    let first = parts.next().unwrap_or("").to_string();
    let mut rest: Vec<String> = parts.filter(|p| !p.is_empty()).map(str::to_string).collect();
    if let Ok(env) = std::env::var(ENV) {
        for s in env.split([',', SEPARATOR]).map(str::trim) {
            if !s.is_empty() && s != first && !rest.iter().any(|r| r == s) {
                rest.push(s.to_string());
            }
        }
    }
    (first, rest)
}

#[async_trait]
impl Provider for Fallback {
    fn host_controls_tools(&self) -> bool {
        self.links.iter().all(|l| l.host_controls_tools())
    }

    fn for_conversation(&self, conversation: &str) -> Result<Option<Arc<dyn Provider>>> {
        let mut bound = Vec::with_capacity(self.links.len());
        let mut any = false;
        for l in &self.links {
            match l.for_conversation(conversation)? {
                Some(b) => {
                    any = true;
                    bound.push(b);
                }
                None => bound.push(l.clone()),
            }
        }
        Ok(any.then(|| {
            Arc::new(Fallback {
                links: bound,
                state: self.state.clone(),
            }) as Arc<dyn Provider>
        }))
    }

    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Result<Completion> {
        self.ask(|l| async move { (l.complete(system, messages, tools).await, false) })
            .await
    }

    async fn complete_streaming(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: TextSink<'_>,
    ) -> Result<Completion> {
        self.ask(|l| async move {
            let streamed = std::sync::atomic::AtomicBool::new(false);
            let sink = |t: &str| {
                streamed.store(true, std::sync::atomic::Ordering::Relaxed);
                on_text(t);
            };
            let r = l.complete_streaming(system, messages, tools, &sink).await;
            (r, streamed.load(std::sync::atomic::Ordering::Relaxed))
        })
        .await
    }

    async fn web_search(&self, query: &str, limit: usize) -> Option<Result<Vec<WebHit>>> {
        for i in self.order() {
            if let Some(Ok(hits)) = self.links[i].web_search(query, limit).await {
                return Some(Ok(hits));
            }
        }
        None
    }

    fn generates_images(&self) -> bool {
        self.current().generates_images()
    }

    async fn generate_image(&self, prompt: &str) -> Option<Result<GeneratedImage>> {
        self.current().generate_image(prompt).await
    }

    fn reads_pictures(&self) -> bool {
        self.links.iter().all(|l| l.reads_pictures())
    }

    fn context_window(&self) -> Option<u32> {
        self.links.iter().filter_map(|l| l.context_window()).min()
    }

    fn caches_system_prompt_whole(&self) -> bool {
        self.current().caches_system_prompt_whole()
    }

    fn chosen(&self) -> bool {
        self.links.iter().any(|l| l.chosen())
    }

    fn describe(&self) -> String {
        self.current().describe()
    }

    fn model_id(&self) -> String {
        self.current().model_id()
    }

    fn connection_revision(&self) -> u64 {
        self.links.iter().map(|l| l.connection_revision()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockProvider, Usage};

    struct Failing(&'static str, fn() -> ProviderError);

    #[async_trait]
    impl Provider for Failing {
        fn describe(&self) -> String {
            self.0.into()
        }
        async fn complete(&self, _s: &str, _m: &[Message], _t: &[ToolDef]) -> Result<Completion> {
            Err((self.1)())
        }
    }

    struct Answering(&'static str, std::sync::atomic::AtomicUsize);

    #[async_trait]
    impl Provider for Answering {
        fn describe(&self) -> String {
            self.0.into()
        }
        async fn complete(&self, _s: &str, _m: &[Message], _t: &[ToolDef]) -> Result<Completion> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Completion {
                content: format!("from {}", self.0),
                usage: Usage::default(),
                ..Default::default()
            })
        }
    }

    fn no_reply() -> ProviderError {
        ProviderError::Api {
            provider: "opencode".into(),
            detail: "no reply".into(),
        }
    }

    #[tokio::test]
    async fn a_failed_model_hands_the_call_to_the_next_and_rests() {
        let backup = Arc::new(Answering("claude:sonnet", Default::default()));
        let chain = Fallback::new(vec![
            Arc::new(Failing("opencode-go:deepseek-v4-pro", no_reply)),
            backup.clone(),
        ]);
        let c = chain.complete("", &[Message::user("hi")], &[]).await.unwrap();
        assert_eq!(c.content, "from claude:sonnet");
        assert_eq!(chain.describe(), "claude:sonnet");
        // The failed model rests: the next call goes straight to the backup.
        assert_eq!(chain.order(), vec![1, 0]);
        chain.complete("", &[Message::user("again")], &[]).await.unwrap();
        assert_eq!(backup.1.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_model_that_answers_keeps_the_call() {
        let first = Arc::new(Answering("a", Default::default()));
        let second = Arc::new(Answering("b", Default::default()));
        let chain = Fallback::new(vec![first.clone(), second.clone()]);
        chain.complete("", &[Message::user("hi")], &[]).await.unwrap();
        assert_eq!(first.1.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(second.1.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_malformed_reply_stays_with_its_model_and_all_failing_says_each() {
        let chain = Fallback::new(vec![
            Arc::new(Failing("a", || ProviderError::Malformed {
                provider: "a".into(),
                detail: "cut".into(),
            })),
            Arc::new(MockProvider::new("mock", vec![])),
        ]);
        let e = chain.complete("", &[], &[]).await.unwrap_err();
        assert!(matches!(e, ProviderError::Malformed { .. }), "{e}");
        let chain = Fallback::new(vec![
            Arc::new(Failing("a", no_reply)),
            Arc::new(Failing("b", no_reply)),
        ]);
        let e = chain.complete("", &[], &[]).await.unwrap_err().to_string();
        assert!(e.contains("a: opencode error: no reply"), "{e}");
        assert!(e.contains("b: opencode error: no reply"), "{e}");
    }

    #[test]
    fn a_spec_splits_into_its_first_model_and_the_chain() {
        assert_eq!(
            split("opencode-go:deepseek-v4-pro > claude:sonnet>claude:opus"),
            (
                "opencode-go:deepseek-v4-pro".to_string(),
                vec!["claude:sonnet".to_string(), "claude:opus".to_string()]
            )
        );
    }
}
