//! A chain of models: a call goes to the first model that is not resting, and a model whose
//! call fails rests for [`REST`] while the next one answers (ADR 0158). A model whose account
//! is at its usage limit is skipped, by every chain, until the limit resets.
//!
//! A chain is written in a model spec with `>`: `opencode-go:deepseek-v4-pro>claude:sonnet`.
//! `ARK_MODEL_FALLBACK` (comma-separated specs) is added to the end of every chain.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ark_os::time::now_ms;
use async_trait::async_trait;

use crate::usage::{limit, limited_until};
use crate::{
    Completion, GeneratedImage, Message, Provider, ProviderError, Result, TextSink, ToolDef, WebHit,
};

/// How long a model whose call failed is skipped before it is asked again.
pub const REST: Duration = Duration::from_secs(300);

/// The reset time of a limit that need not be waited for: another model is ready.
pub const AT_ONCE: u64 = u64::MAX;

/// The separator between the models of a chain in a spec.
pub const SEPARATOR: char = '>';

/// The variable whose comma-separated specs end every chain.
pub const ENV: &str = "ARK_MODEL_FALLBACK";

/// A chain of models asked in order.
pub struct Fallback {
    links: Vec<Arc<dyn Provider>>,
    /// When each link may be asked again. Shared by the chain's conversations: a model that is
    /// down is down for all of them.
    resting_until: Arc<Mutex<Vec<Option<Instant>>>>,
    /// The link that answered last in this conversation: what the chain describes itself as.
    current: Mutex<usize>,
    /// Whether the link that answered last is asked first, until [`Provider::start_over`].
    stays: bool,
}

impl Fallback {
    /// A chain of `links`, asked in order. At least one link.
    pub fn new(links: Vec<Arc<dyn Provider>>) -> Self {
        let n = links.len();
        Fallback {
            links,
            resting_until: Arc::new(Mutex::new(vec![None; n])),
            current: Mutex::new(0),
            stays: false,
        }
    }

    /// A chain that stays with the model it moved to, so one piece of work is not passed
    /// back and forth; [`Provider::start_over`] begins the next at the first model again.
    pub fn staying(mut self) -> Self {
        self.stays = true;
        self
    }

    /// The account link `i` draws on: the first word of `claude sonnet`.
    fn account(&self, i: usize) -> String {
        let described = self.links[i].describe();
        let account = described.split([' ', ':']).next().unwrap_or_default();
        account.to_string()
    }

    /// The links to ask now, in order: those not resting, then the resting ones (a chain
    /// whose every model rests still tries them all).
    fn order(&self) -> Vec<usize> {
        let now = Instant::now();
        let resting_until = self.resting_until.lock().unwrap();
        let (mut ready, resting): (Vec<usize>, Vec<usize>) = (0..self.links.len()).partition(|i| {
            resting_until[*i].is_none_or(|t| t <= now) && limited_until(&self.account(*i)).is_none()
        });
        if self.stays {
            let current = *self.current.lock().unwrap();
            ready.sort_by_key(|i| *i != current);
        }
        ready.into_iter().chain(resting).collect()
    }

    fn answered(&self, i: usize) {
        self.resting_until.lock().unwrap()[i] = None;
        *self.current.lock().unwrap() = i;
    }

    /// A limit is kept for the account, so every chain skips it: until its reset, or for
    /// [`REST`] when it names none still to come. Any other failure rests this link alone.
    fn failed(&self, i: usize, e: &ProviderError) {
        match e {
            ProviderError::UsageLimit { resets_at_ms, .. } => {
                let now = now_ms();
                let rested = now + REST.as_millis() as u64;
                let until = resets_at_ms.filter(|at| *at > now).unwrap_or(rested);
                limit(&self.account(i), until)
            }
            _ => self.resting_until.lock().unwrap()[i] = Some(Instant::now() + REST),
        }
    }

    /// A limit reached after text was shown ends this try. With another model ready, the
    /// next try need not wait for the reset.
    fn unless_another_is_ready(&self, i: usize, mut e: ProviderError) -> ProviderError {
        if let ProviderError::UsageLimit { resets_at_ms, .. } = &mut e {
            let now = Instant::now();
            let resting_until = self.resting_until.lock().unwrap();
            let other = (0..self.links.len()).any(|j| {
                j != i
                    && resting_until[j].is_none_or(|t| t <= now)
                    && limited_until(&self.account(j)).is_none()
                    && self.account(j) != self.account(i)
            });
            if other {
                *resets_at_ms = Some(AT_ONCE);
            }
        }
        e
    }

    fn current(&self) -> &Arc<dyn Provider> {
        &self.links[*self.current.lock().unwrap()]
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
                Err(e) if !moves_on(&e) => return Err(e),
                Err(e) if streamed => {
                    self.failed(i, &e);
                    return Err(self.unless_another_is_ready(i, e));
                }
                Err(e) => {
                    tracing::warn!(model = %self.links[i].describe(), error = %e, "model failed; asking the next in its chain");
                    self.failed(i, &e);
                    errors.push((i, e));
                }
            }
        }
        // One model at its usage limit is enough to wait for: the chain works again when
        // the first of them resets.
        let first_reset = errors
            .iter()
            .enumerate()
            .filter_map(|(at, (_, e))| match e {
                ProviderError::UsageLimit { resets_at_ms, .. } => {
                    Some((resets_at_ms.unwrap_or(u64::MAX), at))
                }
                _ => None,
            })
            .min();
        if let Some((_, at)) = first_reset {
            return Err(errors.remove(at).1);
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

/// Whether a failed call goes on to the next model. Not when no model was chosen, not for the
/// failures the harness sends again to the same model (a malformed reply, a refused form), and
/// not for a request the server found wrong (400, 413, 422): the next model would get the same.
/// Never after a safety block: asking another model would be going round it (ADR 0187).
fn moves_on(e: &ProviderError) -> bool {
    !safety_block(e)
        && !matches!(
            e,
            ProviderError::NoModel
                | ProviderError::Malformed { .. }
                | ProviderError::Refused { .. }
                | ProviderError::Status {
                    status: 400 | 413 | 422,
                    ..
                }
        )
}

/// Whether the provider refused for what was asked, as far as its words say.
fn safety_block(e: &ProviderError) -> bool {
    let (ProviderError::Api { detail, .. } | ProviderError::Status { detail, .. }) = e else {
        return false;
    };
    let detail = detail.to_ascii_lowercase().replace('_', " ");
    ["content filter", "content policy", "usage policy", "safety"]
        .iter()
        .any(|words| detail.contains(words))
}

/// `spec` without the chain after its first model, and the specs of the chain: the rest of
/// `spec` split at [`SEPARATOR`], then [`ENV`]'s.
pub fn split(spec: &str) -> (String, Vec<String>) {
    let mut parts = spec.split(SEPARATOR).map(str::trim);
    let first = parts.next().unwrap_or("").to_string();
    let mut rest: Vec<String> = parts
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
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
                resting_until: self.resting_until.clone(),
                current: Mutex::new(*self.current.lock().unwrap()),
                stays: self.stays,
            }) as Arc<dyn Provider>
        }))
    }

    fn start_over(&self) {
        *self.current.lock().unwrap() = 0;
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
                streamed.fetch_or(!t.is_empty(), std::sync::atomic::Ordering::Relaxed);
                on_text(t);
            };
            let r = l.complete_streaming(system, messages, tools, &sink).await;
            (r, streamed.load(std::sync::atomic::Ordering::Relaxed))
        })
        .await
    }

    async fn web_search(&self, query: &str, limit: usize) -> Option<Result<Vec<WebHit>>> {
        let mut last = None;
        for i in self.order() {
            match self.links[i].web_search(query, limit).await {
                Some(Ok(hits)) => return Some(Ok(hits)),
                Some(Err(e)) => last = Some(Err(e)),
                None => {}
            }
        }
        last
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

    fn may_be_lent(&self) -> bool {
        self.links.iter().any(|l| l.may_be_lent())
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
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// At its usage limit until `resets`, then answering. Counts the calls it got.
    struct Until {
        name: &'static str,
        resets: u64,
        /// Whether its refusal names no reset time.
        silent: bool,
        calls: AtomicUsize,
    }

    fn until(name: &'static str, resets_in_ms: u64) -> Arc<Until> {
        Arc::new(Until {
            name,
            resets: now_ms() + resets_in_ms,
            silent: false,
            calls: AtomicUsize::new(0),
        })
    }

    #[async_trait]
    impl Provider for Until {
        fn describe(&self) -> String {
            self.name.into()
        }
        async fn complete(&self, _s: &str, _m: &[Message], _t: &[ToolDef]) -> Result<Completion> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if now_ms() < self.resets {
                let resets = (!self.silent).then_some(self.resets);
                return Err(limited(self.name, resets));
            }
            Ok(Completion {
                content: format!("from {}", self.name),
                usage: Usage::default(),
                ..Default::default()
            })
        }
        async fn complete_streaming(
            &self,
            s: &str,
            m: &[Message],
            t: &[ToolDef],
            on_text: TextSink<'_>,
        ) -> Result<Completion> {
            on_text("half");
            self.complete(s, m, t).await
        }
    }

    async fn says(chain: &Fallback) -> String {
        let c = chain.complete("", &[Message::user("hi")], &[]).await;
        c.unwrap().content
    }

    #[tokio::test]
    async fn a_limited_account_is_skipped_by_every_chain_until_it_resets() {
        let first = until("acct-a sonnet", 400);
        let second = until("acct-b gpt", 0);
        let one = Fallback::new(vec![first.clone(), second.clone()]);
        assert_eq!(says(&one).await, "from acct-b gpt");
        // Another chain, another model of the same account: it is not asked.
        let opus = until("acct-a opus", 400);
        let other = Fallback::new(vec![opus.clone(), second.clone()]);
        assert_eq!(says(&other).await, "from acct-b gpt");
        assert_eq!(opus.calls.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
        // At the reset, not five minutes later, the preferred one is first again.
        assert_eq!(says(&one).await, "from acct-a sonnet");
    }

    #[tokio::test]
    async fn a_limit_with_no_reset_time_costs_one_refused_call_each_rest() {
        let first = Arc::new(Until {
            name: "acct-g sonnet",
            resets: now_ms() + 3_600_000,
            silent: true,
            calls: AtomicUsize::new(0),
        });
        let second = until("acct-h gpt", 0);
        // Every try of a task builds its chain anew.
        let chain = || Fallback::new(vec![first.clone(), second.clone()]);
        for _ in 0..3 {
            assert_eq!(says(&chain()).await, "from acct-h gpt");
        }
        assert_eq!(first.calls.load(Ordering::SeqCst), 1);
        limit("acct-g", 0); // the rest is over
        assert_eq!(says(&chain()).await, "from acct-h gpt");
        assert_eq!(first.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_staying_chain_keeps_the_model_it_moved_to_until_the_next_work() {
        let chain =
            Fallback::new(vec![until("acct-e sonnet", 300), until("acct-f gpt", 0)]).staying();
        assert_eq!(says(&chain).await, "from acct-f gpt");
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(says(&chain).await, "from acct-f gpt");
        chain.start_over();
        assert_eq!(says(&chain).await, "from acct-e sonnet");
    }

    #[tokio::test]
    async fn a_limit_after_text_was_shown_is_tried_again_at_once_when_another_model_is_ready() {
        let chain = Fallback::new(vec![
            until("acct-c sonnet", 3_600_000),
            until("acct-d gpt", 0),
        ]);
        let e = chain
            .complete_streaming("", &[Message::user("hi")], &[], &|_| {})
            .await;
        let Err(ProviderError::UsageLimit { resets_at_ms, .. }) = e else {
            panic!("{e:?}")
        };
        assert_eq!(resets_at_ms, Some(AT_ONCE), "it waits for the reset");
    }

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

    fn limited(provider: &str, resets_at_ms: Option<u64>) -> ProviderError {
        ProviderError::UsageLimit {
            provider: provider.into(),
            words: format!("{provider} limit"),
            resets_at_ms,
        }
    }

    #[tokio::test]
    async fn a_usage_limit_goes_to_the_next_model_and_waits_for_the_first_reset() {
        let claude = || limited("claude", Some(9_000));
        let backup = Arc::new(Answering("codex:gpt", Default::default()));
        let chain = Fallback::new(vec![
            Arc::new(Failing("claude:sonnet", claude)),
            backup.clone(),
        ]);
        let c = chain.complete("", &[Message::user("hi")], &[]).await;
        assert_eq!(c.unwrap().content, "from codex:gpt");

        let chain = Fallback::new(vec![
            Arc::new(Failing("claude:sonnet", claude)),
            Arc::new(Failing("opencode", no_reply)),
            Arc::new(Failing("codex:gpt", || limited("codex", Some(5_000)))),
        ]);
        let e = chain.complete("", &[Message::user("hi")], &[]).await;
        assert!(
            matches!(&e, Err(ProviderError::UsageLimit { provider, .. }) if provider == "codex"),
            "{e:?}"
        );
    }

    #[tokio::test]
    async fn a_failed_model_hands_the_call_to_the_next_and_rests() {
        let backup = Arc::new(Answering("claude:sonnet", Default::default()));
        let chain = Fallback::new(vec![
            Arc::new(Failing("opencode-go:deepseek-v4-pro", no_reply)),
            backup.clone(),
        ]);
        let c = chain
            .complete("", &[Message::user("hi")], &[])
            .await
            .unwrap();
        assert_eq!(c.content, "from claude:sonnet");
        assert_eq!(chain.describe(), "claude:sonnet");
        assert_eq!(chain.order(), vec![1, 0]);
        chain
            .complete("", &[Message::user("again")], &[])
            .await
            .unwrap();
        assert_eq!(backup.1.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    /// Starts a reply, sends no text, and fails.
    struct Starting;

    #[async_trait]
    impl Provider for Starting {
        fn describe(&self) -> String {
            "starting".into()
        }
        async fn complete(&self, _s: &str, _m: &[Message], _t: &[ToolDef]) -> Result<Completion> {
            Err(no_reply())
        }
        async fn complete_streaming(
            &self,
            _s: &str,
            _m: &[Message],
            _t: &[ToolDef],
            on_text: TextSink<'_>,
        ) -> Result<Completion> {
            on_text("");
            Err(no_reply())
        }
    }

    #[tokio::test]
    async fn a_reply_that_only_started_still_goes_to_the_next_model() {
        let backup = Arc::new(Answering("b", Default::default()));
        let chain = Fallback::new(vec![Arc::new(Starting), backup]);
        let c = chain
            .complete_streaming("", &[Message::user("hi")], &[], &|_| {})
            .await
            .unwrap();
        assert_eq!(c.content, "from b");
    }

    #[tokio::test]
    async fn a_safety_block_is_not_taken_to_another_model() {
        let blocks: [fn() -> ProviderError; 2] = [
            || ProviderError::Status {
                provider: "a".into(),
                status: 403,
                detail: "blocked by content_policy".into(),
                retry_after: None,
            },
            || ProviderError::Api {
                provider: "a".into(),
                detail: "This request violates our Usage Policy.".into(),
            },
        ];
        for block in blocks {
            let second = Arc::new(Answering("b", Default::default()));
            let chain = Fallback::new(vec![Arc::new(Failing("a", block)), second.clone()]);
            assert!(chain
                .complete("", &[Message::user("hi")], &[])
                .await
                .is_err());
            assert_eq!(second.1.load(std::sync::atomic::Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn a_model_that_answers_keeps_the_call() {
        let first = Arc::new(Answering("a", Default::default()));
        let second = Arc::new(Answering("b", Default::default()));
        let chain = Fallback::new(vec![first.clone(), second.clone()]);
        chain
            .complete("", &[Message::user("hi")], &[])
            .await
            .unwrap();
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

    #[tokio::test]
    async fn conversations_share_rests_but_each_says_its_own_model() {
        struct Bound(&'static str, bool);
        #[async_trait]
        impl Provider for Bound {
            fn describe(&self) -> String {
                self.0.into()
            }
            fn for_conversation(&self, _c: &str) -> Result<Option<Arc<dyn Provider>>> {
                Ok(Some(Arc::new(Bound(self.0, self.1))))
            }
            async fn complete(
                &self,
                _s: &str,
                _m: &[Message],
                _t: &[ToolDef],
            ) -> Result<Completion> {
                if self.1 {
                    Ok(Completion::default())
                } else {
                    Err(no_reply())
                }
            }
        }
        let chain = Fallback::new(vec![
            Arc::new(Bound("a", false)),
            Arc::new(Bound("b", true)),
        ]);
        let one = chain.for_conversation("one").unwrap().unwrap();
        let two = chain.for_conversation("two").unwrap().unwrap();
        one.complete("", &[], &[]).await.unwrap();
        assert_eq!(one.describe(), "b");
        assert_eq!(two.describe(), "a", "another chat keeps its own last model");
        assert_eq!(chain.order(), vec![1, 0], "the rest is shared");
    }

    #[tokio::test]
    async fn every_model_resting_still_tries_them_all_and_a_bad_request_stays() {
        let chain = Fallback::new(vec![
            Arc::new(Failing("a", no_reply)),
            Arc::new(Answering("b", Default::default())),
        ]);
        chain.failed(0, &no_reply());
        chain.failed(1, &no_reply());
        assert_eq!(chain.order(), vec![0, 1]);
        assert_eq!(
            chain.complete("", &[], &[]).await.unwrap().content,
            "from b"
        );
        let chain = Fallback::new(vec![
            Arc::new(Failing("a", || ProviderError::Status {
                provider: "a".into(),
                status: 400,
                detail: "bad".into(),
                retry_after: None,
            })),
            Arc::new(Answering("b", Default::default())),
        ]);
        assert!(chain.complete("", &[], &[]).await.is_err());
        assert_eq!(
            chain.order(),
            vec![0, 1],
            "a bad request does not rest the model"
        );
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
