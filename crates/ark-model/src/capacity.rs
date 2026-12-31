//! Provider capacity. A subscription allows a few requests at a time and limits how fast they
//! come; an API key has rate limits too. A [`Limiter`] holds one account's limits and makes
//! callers wait their turn instead of sending requests the provider will refuse. [`Limited`]
//! puts any [`Provider`] behind one.
//!
//! Waiting is first come, first served: a call that cannot start yet is queued, and the
//! queue length is visible in [`CapacitySnapshot`] so a front-end can show backpressure.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{Completion, Message, Provider, Result, TextSink, ToolDef, WebHit};

/// What one account allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capacity {
    /// Requests in flight at once.
    pub max_concurrent: usize,
    /// Up to how many that goes while the provider answers, and it comes down when the
    /// provider refuses. `None`: it stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<usize>,
    /// Minimum time between the starts of two requests, in milliseconds (0: none).
    #[serde(default)]
    pub min_interval_ms: u64,
}

tokio::task_local! {
    static BEHIND: ();
}

/// Runs `work`, which no person waits on, behind the person's own: of all such requests only
/// one at a time stands in an account's line, so a person's is at most one place from its front.
pub async fn behind<F: std::future::Future>(work: F) -> F::Output {
    BEHIND.scope((), work).await
}

impl Capacity {
    pub fn concurrent(n: usize) -> Self {
        Capacity {
            max_concurrent: n.max(1),
            most: None,
            min_interval_ms: 0,
        }
    }
    pub fn with_min_interval(mut self, ms: u64) -> Self {
        self.min_interval_ms = ms;
        self
    }

    /// The default for a provider name. A subscription starts at 8 requests at a time and goes
    /// as high as it answers; local and API providers go no higher than 4, so an API key is
    /// never spent faster by itself. `ARK_<NAME>_CONCURRENCY` (for example
    /// `ARK_CLAUDE_CONCURRENCY=3`) sets a number that stays.
    pub fn for_provider(name: &str) -> Self {
        let name = crate::accounts::provider(name);
        let var = format!("ARK_{}_CONCURRENCY", name.to_ascii_uppercase());
        if let Some(n) = std::env::var(var).ok().and_then(|v| v.parse().ok()) {
            return Capacity::concurrent(n);
        }
        let (start, most) = match name {
            "claude" | "codex" | "opencode" => (8, usize::MAX),
            _ => (4, 4),
        };
        Capacity {
            most: Some(most),
            ..Capacity::concurrent(start)
        }
    }
}

/// A limiter's state right now, for display.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacitySnapshot {
    /// The account this limiter guards (`claude`, `ollama`, ...).
    pub account: String,
    pub max_concurrent: usize,
    pub in_flight: usize,
    /// Calls waiting for a slot.
    pub waiting: usize,
    /// Requests started since the limiter was made.
    pub started: u64,
    /// Milliseconds left in a cool-down the provider asked for (0 when none).
    #[serde(default)]
    pub cooling_ms: u64,
    /// The subscription's usage limits, as its CLI last reported them
    /// ([`crate::usage`]). `None` for other accounts, or before the first report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<crate::usage::SubscriptionUsage>,
}

/// One account's limits, shared by every caller of that account.
pub struct Limiter {
    account: String,
    capacity: Capacity,
    slots: Arc<Semaphore>,
    allowed: Arc<Mutex<Allowed>>,
    /// Where requests made [`behind`] wait before they join the line for a slot.
    behind: tokio::sync::Mutex<()>,
    waiting: AtomicUsize,
    started: AtomicU64,
    /// When the last request started, for `min_interval_ms`.
    last_start: tokio::sync::Mutex<Option<Instant>>,
    /// Requests may not start before this instant (a provider's rate limit).
    cool_until: Mutex<Option<Instant>>,
}

/// How many requests an account takes at once, as of now.
struct Allowed {
    limit: usize,
    /// Answers since `limit` last changed.
    answered: usize,
    /// Slots in use that go away when they free: `limit` came down under them.
    owed: usize,
}

/// A slot in a [`Limiter`]. The slot frees when this is dropped.
pub struct Permit {
    permit: Option<OwnedSemaphorePermit>,
    allowed: Arc<Mutex<Allowed>>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut allowed = self.allowed.lock().unwrap();
        if allowed.owed > 0 {
            allowed.owed -= 1;
            if let Some(permit) = self.permit.take() {
                permit.forget();
            }
        }
    }
}

impl Limiter {
    pub fn new(account: impl Into<String>, capacity: Capacity) -> Self {
        Limiter {
            account: account.into(),
            slots: Arc::new(Semaphore::new(capacity.max_concurrent.max(1))),
            allowed: Arc::new(Mutex::new(Allowed {
                limit: capacity.max_concurrent.max(1),
                answered: 0,
                owed: 0,
            })),
            capacity,
            behind: tokio::sync::Mutex::new(()),
            waiting: AtomicUsize::new(0),
            started: AtomicU64::new(0),
            last_start: tokio::sync::Mutex::new(None),
            cool_until: Mutex::new(None),
        }
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    pub fn capacity(&self) -> Capacity {
        self.capacity
    }

    /// Wait for a slot, then for the minimum interval and any cool-down.
    pub async fn acquire(&self) -> Permit {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let line = match BEHIND.try_with(|_| ()) {
            Ok(()) => Some(self.behind.lock().await),
            Err(_) => None,
        };
        let permit = self
            .slots
            .clone()
            .acquire_owned()
            .await
            .expect("the limiter's semaphore is never closed");
        drop(line);
        {
            let mut last = self.last_start.lock().await;
            let cool = *self.cool_until.lock().unwrap();
            let now = Instant::now();
            let mut start = now;
            if let Some(prev) = *last {
                start = start.max(prev + Duration::from_millis(self.capacity.min_interval_ms));
            }
            if let Some(c) = cool {
                start = start.max(c);
            }
            if start > now {
                tokio::time::sleep(start - now).await;
            }
            *last = Some(Instant::now());
        }
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        self.started.fetch_add(1, Ordering::SeqCst);
        Permit {
            permit: Some(permit),
            allowed: self.allowed.clone(),
        }
    }

    /// Hold every request back for `wait` (the provider said it is rate limited).
    pub fn cool_down(&self, wait: Duration) {
        let until = Instant::now() + wait;
        let mut c = self.cool_until.lock().unwrap();
        if c.is_none_or(|t| t < until) {
            *c = Some(until);
        }
    }

    /// What a request came back with. An answer while others wait counts towards one more at
    /// once (one more for each full round of answers); a refusal for too many halves it and
    /// holds every request back.
    pub(crate) fn answered<T>(&self, result: &Result<T>) {
        let wait = result.as_ref().err().and_then(rate_limit_wait);
        if let Some(most) = self.capacity.most {
            let cooling = self
                .cool_until
                .lock()
                .unwrap()
                .is_some_and(|t| t > Instant::now());
            let mut allowed = self.allowed.lock().unwrap();
            if wait.is_some() {
                // Requests sent together are refused together: that counts once.
                if !cooling {
                    let fewer = (allowed.limit / 2).max(1);
                    let cut = allowed.limit - fewer;
                    allowed.owed += cut - self.slots.forget_permits(cut);
                    allowed.limit = fewer;
                    allowed.answered = 0;
                }
            } else if result.is_ok() && self.waiting.load(Ordering::SeqCst) > 0 {
                allowed.answered += 1;
                if allowed.answered >= allowed.limit && allowed.limit < most {
                    allowed.limit += 1;
                    allowed.answered = 0;
                    if allowed.owed > 0 {
                        allowed.owed -= 1;
                    } else {
                        self.slots.add_permits(1);
                    }
                }
            }
        }
        if let Some(wait) = wait {
            self.cool_down(wait);
        }
    }

    pub fn snapshot(&self) -> CapacitySnapshot {
        let (max, owed) = {
            let allowed = self.allowed.lock().unwrap();
            (allowed.limit, allowed.owed)
        };
        let cooling_ms = self
            .cool_until
            .lock()
            .unwrap()
            .and_then(|t| t.checked_duration_since(Instant::now()))
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        CapacitySnapshot {
            account: self.account.clone(),
            max_concurrent: max,
            in_flight: (max + owed).saturating_sub(self.slots.available_permits()),
            waiting: self.waiting.load(Ordering::SeqCst),
            started: self.started.load(Ordering::SeqCst),
            cooling_ms,
            usage: crate::usage::usage_of(&self.account),
        }
    }
}

/// When a failed call says the account is out of requests for now, how long to hold back.
fn rate_limit_wait(e: &crate::ProviderError) -> Option<Duration> {
    match e {
        crate::ProviderError::Status {
            status: 429,
            retry_after,
            ..
        } => Some(retry_after.unwrap_or(Duration::from_secs(10))),
        crate::ProviderError::Overloaded { .. } => Some(Duration::from_secs(5)),
        _ => None,
    }
}

/// A provider behind a [`Limiter`]: every call waits for a slot first.
pub struct Limited {
    inner: Arc<dyn Provider>,
    limiter: Arc<Limiter>,
}

impl Limited {
    pub fn new(inner: Arc<dyn Provider>, limiter: Arc<Limiter>) -> Self {
        Limited { inner, limiter }
    }
    pub fn limiter(&self) -> &Arc<Limiter> {
        &self.limiter
    }
}

#[async_trait]
impl Provider for Limited {
    fn connection_revision(&self) -> u64 {
        self.inner.connection_revision()
    }
    fn for_conversation(&self, conversation: &str) -> Result<Option<Arc<dyn Provider>>> {
        Ok(self.inner.for_conversation(conversation)?.map(|inner| {
            let bound: Arc<dyn Provider> = Arc::new(Self::new(inner, self.limiter.clone()));
            bound
        }))
    }
    fn generates_images(&self) -> bool {
        self.inner.generates_images()
    }
    async fn generate_image(&self, prompt: &str) -> Option<Result<crate::GeneratedImage>> {
        if !self.inner.generates_images() {
            return None;
        }
        let _slot = self.limiter.acquire().await;
        self.inner.generate_image(prompt).await
    }
    fn reads_pictures(&self) -> bool {
        self.inner.reads_pictures()
    }
    fn context_window(&self) -> Option<u32> {
        self.inner.context_window()
    }
    fn caches_system_prompt_whole(&self) -> bool {
        self.inner.caches_system_prompt_whole()
    }
    fn may_be_lent(&self) -> bool {
        self.inner.may_be_lent()
    }
    fn start_over(&self) {
        self.inner.start_over()
    }
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Result<Completion> {
        let _slot = self.limiter.acquire().await;
        let r = self.inner.complete(system, messages, tools).await;
        self.limiter.answered(&r);
        r
    }

    async fn complete_streaming(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        on_text: TextSink<'_>,
    ) -> Result<Completion> {
        let _slot = self.limiter.acquire().await;
        let r = self
            .inner
            .complete_streaming(system, messages, tools, on_text)
            .await;
        self.limiter.answered(&r);
        r
    }

    /// A search draws on the account like a completion does.
    async fn web_search(&self, query: &str, limit: usize) -> Option<Result<Vec<WebHit>>> {
        let _slot = self.limiter.acquire().await;
        self.inner.web_search(query, limit).await
    }

    fn describe(&self) -> String {
        self.inner.describe()
    }

    fn model_id(&self) -> String {
        self.inner.model_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockProvider;

    #[tokio::test]
    async fn never_more_in_flight_than_allowed() {
        let limiter = Arc::new(Limiter::new("acct", Capacity::concurrent(2)));
        let peak = Arc::new(AtomicUsize::new(0));
        let now = Arc::new(AtomicUsize::new(0));
        let mut jobs = Vec::new();
        for _ in 0..6 {
            let (l, peak, now) = (limiter.clone(), peak.clone(), now.clone());
            jobs.push(tokio::spawn(async move {
                let _p = l.acquire().await;
                let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(n, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                now.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        let snap = limiter.snapshot();
        assert_eq!(snap.in_flight, 2);
        assert_eq!(snap.waiting, 4, "the rest queue");
        for j in jobs {
            j.await.unwrap();
        }
        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert_eq!(limiter.snapshot().started, 6);
        assert_eq!(limiter.snapshot().waiting, 0);
    }

    #[tokio::test]
    async fn a_persons_request_does_not_wait_behind_the_agents() {
        let limiter = Arc::new(Limiter::new("acct", Capacity::concurrent(1)));
        let order = Arc::new(Mutex::new(Vec::new()));
        let held = limiter.acquire().await;
        let mut jobs = Vec::new();
        for who in ["agent", "agent", "agent", "person"] {
            let (l, order) = (limiter.clone(), order.clone());
            let job = async move {
                let _p = l.acquire().await;
                order.lock().unwrap().push(who);
            };
            jobs.push(match who {
                "agent" => tokio::spawn(behind(job)),
                _ => tokio::spawn(job),
            });
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(held);
        for j in jobs {
            j.await.unwrap();
        }
        assert_eq!(
            *order.lock().unwrap(),
            ["agent", "person", "agent", "agent"]
        );
    }

    #[tokio::test]
    async fn min_interval_spaces_starts() {
        let limiter = Limiter::new("acct", Capacity::concurrent(4).with_min_interval(30));
        let t = Instant::now();
        for _ in 0..3 {
            let _p = limiter.acquire().await;
        }
        assert!(
            t.elapsed() >= Duration::from_millis(60),
            "{:?}",
            t.elapsed()
        );
    }

    #[tokio::test]
    async fn limited_provider_passes_calls_through() {
        let mock = Arc::new(MockProvider::new(
            "m",
            vec![Completion {
                content: "hi".into(),
                ..Default::default()
            }],
        ));
        let limiter = Arc::new(Limiter::new("m", Capacity::concurrent(1)));
        let p = Limited::new(mock.clone(), limiter.clone());
        let c = p.complete("", &[Message::user("q")], &[]).await.unwrap();
        assert_eq!(c.content, "hi");
        assert_eq!(p.model_id(), "m");
        assert_eq!(limiter.snapshot().started, 1);
    }

    #[tokio::test]
    async fn more_at_once_while_it_answers_and_fewer_when_it_refuses() {
        let limiter = |capacity| Arc::new(Limiter::new("a", capacity));
        let grows = limiter(Capacity {
            most: Some(usize::MAX),
            ..Capacity::concurrent(8)
        });
        let stays = limiter(Capacity::concurrent(8));
        let answer: Result<()> = Ok(());
        let refusal: Result<()> = Err(crate::ProviderError::Status {
            provider: "x".into(),
            status: 429,
            detail: String::new(),
            retry_after: Some(Duration::from_secs(60)),
        });
        for (l, up, down) in [(grows, 9, 4), (stays, 8, 8)] {
            let mut held = Vec::new();
            for _ in 0..8 {
                held.push(l.acquire().await);
            }
            let jobs: Vec<_> = (0..4)
                .map(|_| {
                    let l = l.clone();
                    tokio::spawn(async move {
                        let _slot = l.acquire().await;
                        std::future::pending::<()>().await
                    })
                })
                .collect();
            tokio::time::sleep(Duration::from_millis(5)).await;
            for _ in 0..8 {
                l.answered(&answer);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
            assert_eq!(l.snapshot().max_concurrent, up);
            assert_eq!(l.snapshot().in_flight, up);
            l.answered(&refusal);
            l.answered(&refusal);
            assert_eq!(l.snapshot().max_concurrent, down);
            drop(held);
            tokio::time::sleep(Duration::from_millis(5)).await;
            // Those that waited hold a slot and wait out the cool-down.
            assert!(l.snapshot().in_flight <= down);
            jobs.iter().for_each(|job| job.abort());
        }
        assert_eq!(Capacity::for_provider("claude").most, Some(usize::MAX));
        assert_eq!(Capacity::for_provider("ollama").most, Some(4));
    }

    #[test]
    fn rate_limits_cool_down() {
        let l = Limiter::new("a", Capacity::concurrent(1));
        l.cool_down(Duration::from_secs(5));
        assert!(l.snapshot().cooling_ms > 4000);
        let e = crate::ProviderError::Status {
            provider: "x".into(),
            status: 429,
            detail: String::new(),
            retry_after: Some(Duration::from_secs(3)),
        };
        assert_eq!(rate_limit_wait(&e), Some(Duration::from_secs(3)));
    }
}
