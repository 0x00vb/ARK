//! A computer lends its Claude Code, Codex and OpenCode sign-ins to the runtime it joined, and a runtime
//! uses what the computers that joined it lend (ADR 0149).
//!
//! ```text
//! runtime (HubLender) ── POST /lend/v1/complete over the dial, hub token ──► computer (lend_begin)
//!   Lender::complete                                                          lent::run: the CLI,
//!   ◄── text/event-stream: {"text"}.. then {"done"} or {"error"} ───────────  tools off, empty folder
//! ```
//!
//! | Rule | Why |
//! |---|---|
//! | The route exists for a hub token on a stream of the dial, nothing else | An owner token is refused (403), the LAN, a phone and a member find nothing (404) |
//! | Only Claude Code, Codex, OpenCode and their accounts; never a key, an endpoint or a local model | `lent::lendable_provider` |
//! | One call at a time per call, 2 at once, [`LEND_DAILY`] a day (counted when a call starts), 10 minutes each, 8 MiB, 4 pictures | A compromised runtime can spend the person's plan, so it is bounded |
//! | Only a model the computer offers, with an effort it lists | A runtime cannot pick another model of the plan |
//! | A switch (`lend_sign_ins`, on by default) | The person's call |
//! | The runtime runs every tool; the computer runs none | The CLI has its tools off and an empty folder |

use ark_interact::ark_sdk::prelude::ark_runtime::per_agent;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use ark_interact::links::{Links, State};
use ark_sdk::prelude::ark_model::lent::{self, code, Call, Event, Lender, Offer};
use ark_sdk::prelude::ark_model::{Completion, ProviderError, TextSink};
use async_trait::async_trait;

use super::*;
use crate::computers::Computers;
use ark_os::time::now_ms;

/// The most calls a computer lends in a day (UTC), counted when each starts.
pub(crate) const LEND_DAILY: u64 = 300;
/// The most calls a computer lends at once.
const AT_ONCE: usize = 2;
/// The longest one call runs.
const PER_CALL: Duration = Duration::from_secs(600);
/// How long what a computer offers is kept.
const OFFERS_FOR: Duration = Duration::from_secs(60);
/// How long a runtime keeps what a computer offered.
const OFFERS_KEPT: Duration = Duration::from_secs(15);
/// How long a runtime waits for a computer to say what it lends.
const OFFERS_CALL: Duration = Duration::from_secs(4);
/// How long a runtime waits for a lending computer to say anything (it pings every 15 s).
const SILENCE: Duration = Duration::from_secs(45);
/// The words of the daily limit.
const ENOUGH: &str = "Lent enough for today";

const KIND: &str = "lend";
const SETTING: &str = "setting";
const COUNT: &str = "count";

/// What a computer keeps of lending.
pub(crate) struct Lending {
    slots: Arc<tokio::sync::Semaphore>,
    active: AtomicUsize,
    count: Mutex<()>,
    offers: tokio::sync::Mutex<Option<(Instant, Vec<Offer>)>>,
}

impl Default for Lending {
    fn default() -> Self {
        Lending {
            slots: Arc::new(tokio::sync::Semaphore::new(AT_ONCE)),
            active: AtomicUsize::new(0),
            count: Mutex::new(()),
            offers: tokio::sync::Mutex::new(None),
        }
    }
}

impl Lending {
    /// Whether a call is lent now.
    pub(crate) fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed) > 0
    }
}

fn day() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0)
}

/// The switch from what the store said: no record is on, a store that cannot be read is off.
fn switch<E: std::fmt::Display>(stored: Result<Option<Value>, E>, unset: bool) -> bool {
    match stored {
        Ok(record) => record.and_then(|v| v["on"].as_bool()).unwrap_or(unset),
        Err(error) => {
            tracing::warn!(%error, "could not read the lending switch, so nothing is lent");
            false
        }
    }
}

/// The calls the count record holds for today.
fn today_of(count: &Value) -> u64 {
    if count["day"].as_u64() == Some(day()) {
        count["n"].as_u64().unwrap_or(0)
    } else {
        0
    }
}

/// Whether `offers` has `provider` with `model`: an id it lists, with an effort it lists for
/// that model when the call names one (`opus@high`).
fn offers_model(offers: &[Offer], provider: &str, model: &str) -> bool {
    let Some(offer) = offers.iter().find(|o| o.provider == provider) else {
        return false;
    };
    if offer.models.iter().any(|m| m.id == model) {
        return true;
    }
    let Some((id, effort)) = model.rsplit_once('@') else {
        return false;
    };
    offer
        .models
        .iter()
        .any(|m| m.id == id && m.efforts.iter().any(|e| e == effort))
}

fn refuse(code: &str, words: &str) -> Event {
    Event::Error {
        code: code.into(),
        words: words.into(),
    }
}

impl Host {
    /// Whether this computer lends its sign-ins (`lend_sign_ins`). Until the person says, only
    /// to ARK Cloud, whose runtime is their own account's: another runtime's admin may be
    /// someone else.
    pub(crate) fn lend_on(&self) -> bool {
        let cloud =
            crate::dial::joined(&self.store_root()).is_some_and(|m| crate::dial::ark_cloud(&m.url));
        switch(self.engine.store.get_record(KIND, SETTING), cloud)
    }

    /// The switch, how many replies were lent today and when the last was: the answer of the
    /// `lend_sign_ins` call.
    pub(crate) fn lend_status(&self) -> Value {
        let count = self.count_record().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read what was lent today");
            Value::Null
        });
        json!({
            "on": self.lend_on(),
            "today": today_of(&count),
            "last_ms": count["last_ms"],
        })
    }

    fn count_record(&self) -> anyhow::Result<Value> {
        Ok(self
            .engine
            .store
            .get_record(KIND, COUNT)?
            .unwrap_or_default())
    }

    pub(crate) fn lend_set(&self, on: bool) -> anyhow::Result<Value> {
        self.engine
            .store
            .put_record(KIND, SETTING, "", &json!({ "on": on }))?;
        Ok(self.lend_status())
    }

    /// Count a call that is starting, or refuse it when the day's calls are lent. The check and
    /// the count are one step, so two calls at once never pass the limit; a count that cannot be
    /// kept refuses the call, because the limit could not hold.
    fn lend_reserve(&self) -> Result<(), Event> {
        let _one = self
            .lending
            .count
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let counted = self.count_record().map_err(|error| {
            tracing::warn!(%error, "could not read what was lent today");
            refuse(code::FAILED, "This computer could not count the call.")
        })?;
        let today = today_of(&counted);
        if today >= LEND_DAILY {
            return Err(refuse(code::BUSY, ENOUGH));
        }
        self.engine
            .store
            .put_record(
                KIND,
                COUNT,
                "",
                &json!({ "day": day(), "n": today + 1, "last_ms": now_ms() }),
            )
            .map_err(|error| {
                tracing::warn!(%error, "could not count a lent call");
                refuse(code::FAILED, "This computer could not count the call.")
            })
    }

    /// The `lend_offers` and `lend_sign_ins` calls, kept out of `Host::call` to keep its frame small.
    pub(crate) async fn lend_call(&self, method: &str, params: &Value) -> anyhow::Result<Value> {
        match (method, params["on"].as_bool()) {
            ("lend_offers", _) => Ok(Box::pin(self.lend_offers()).await),
            (_, Some(on)) => self.lend_set(on),
            _ => Ok(self.lend_status()),
        }
    }

    /// What this computer lends, for the runtime it joined: nothing while the switch is off.
    pub(crate) async fn lend_offers(&self) -> Value {
        if !self.lend_on() {
            return json!([]);
        }
        json!(self.offered().await)
    }

    /// What this computer could lend, kept for [`OFFERS_FOR`].
    async fn offered(&self) -> Vec<Offer> {
        let mut kept = self.lending.offers.lock().await;
        if let Some((at, offers)) = kept.as_ref() {
            if at.elapsed() < OFFERS_FOR {
                return offers.clone();
            }
        }
        let offers = lent::lendable().await;
        *kept = Some((Instant::now(), offers.clone()));
        offers
    }

    /// Check a request to lend and take its place, or say why not.
    pub(crate) async fn lend_begin(self: &Arc<Self>, body: &[u8]) -> Result<LendRun, Event> {
        let call: Call = serde_json::from_slice(body)
            .ok()
            .filter(|c: &Call| c.v == lent::VERSION)
            .ok_or_else(|| refuse(code::FAILED, "The request was not understood."))?;
        if !self.lend_on() || !lent::lendable_provider(&call.provider) {
            return Err(refuse(
                code::NOT_LENT,
                "This computer does not lend its sign-ins.",
            ));
        }
        if !offers_model(&self.offered().await, &call.provider, &call.model) {
            return Err(refuse(
                code::NOT_LENT,
                "This computer does not lend that model.",
            ));
        }
        if call.pictures() > lent::MAX_PICTURES {
            return Err(refuse(code::TOO_LARGE, "Too many pictures."));
        }
        let admitted = ark_interact::ark_orchestrate::admission()
            .enter()
            .ok_or_else(|| refuse(code::BUSY, "ARK is restarting."))?;
        let permit = Arc::clone(&self.lending.slots)
            .try_acquire_owned()
            .map_err(|_| refuse(code::BUSY, "This computer is busy with other replies."))?;
        self.lend_reserve()?;
        self.lending
            .active
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.emit_busy();
        Ok(LendRun {
            call,
            host: self.clone(),
            _permit: permit,
            _admitted: admitted,
        })
    }
}

/// A call this computer lends. It counts as work while it lives, and ends the CLI with it.
pub(crate) struct LendRun {
    call: Call,
    host: Arc<Host>,
    _permit: tokio::sync::OwnedSemaphorePermit,
    _admitted: ark_interact::ark_orchestrate::Ticket<'static>,
}

impl Drop for LendRun {
    fn drop(&mut self) {
        self.host
            .lending
            .active
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        self.host.emit_busy();
    }
}

/// An empty folder made for one call, removed after it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Scratch> {
        let dir = std::env::temp_dir().join(format!("ark-lend-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!(%error, "could not remove a lent call's folder");
        }
    }
}

impl LendRun {
    /// Run the call and send what it says as events, the last one `done` or `error`.
    pub(crate) async fn go(self, events: mpsc::UnboundedSender<Event>) {
        let last = self.finish(&events).await;
        let _ = events.send(last);
    }

    async fn finish(&self, events: &mpsc::UnboundedSender<Event>) -> Event {
        let scratch = match Scratch::new() {
            Ok(s) => s,
            Err(error) => {
                tracing::warn!(%error, "could not make a folder for a lent call");
                return refuse(code::FAILED, "This computer could not start the call.");
            }
        };
        let sink = |text: &str| {
            let _ = events.send(Event::Text(text.to_string()));
        };
        let ran =
            tokio::time::timeout(PER_CALL, lent::run(&self.call, scratch.0.clone(), &sink)).await;
        match ran {
            Ok(Ok(completion)) => Event::Done(completion),
            Ok(Err(error)) if !lent::signed_in(&self.call.provider).await => {
                tracing::info!(%error, "a lent call failed, signed out");
                refuse(code::SIGNED_OUT, "This computer is signed out.")
            }
            // The asker may be someone else: what the CLI said stays in this computer's log.
            Ok(Err(error)) => {
                tracing::warn!(%error, "a lent call failed");
                let said = match error {
                    ProviderError::UsageLimit { .. } => {
                        "The lending computer's plan reached its usage limit. Try again later."
                    }
                    _ => "The lending computer could not finish the reply. Its log says why.",
                };
                refuse(code::FAILED, said)
            }
            Err(_) => refuse(code::AWAY, "The reply took too long."),
        }
    }
}

/// What a runtime keeps of the computers that lend to it.
pub(crate) struct HubLender {
    links: Arc<Links>,
    computers: Arc<Computers>,
    offers: Mutex<HashMap<String, (Instant, Vec<Offer>)>>,
    /// The computer that served each chat's last lent call.
    served: Mutex<HashMap<String, String>>,
}

/// Chats a runtime remembers a lender for.
const SERVED_MOST: usize = 1000;

/// How an attempt on one computer ended without a reply.
struct Failed {
    computer: String,
    code: String,
    words: String,
    /// Some of the reply had been shown.
    shown: bool,
}

impl HubLender {
    pub(crate) fn new(links: Arc<Links>, computers: Arc<Computers>) -> Arc<HubLender> {
        Arc::new(HubLender {
            links,
            computers,
            offers: Mutex::new(HashMap::new()),
            served: Mutex::new(HashMap::new()),
        })
    }

    /// The computers that answer now, the one that dialed last first.
    fn answering(&self) -> Vec<String> {
        self.computers
            .dialed_recent()
            .into_iter()
            // Only the owner's own computers lend to them: another person's never serves.
            .filter(|name| self.computers.owners(name))
            .filter(|name| self.links.state(name) == Some(State::Ok))
            .collect()
    }

    async fn offers_of(&self, computer: &str, fresh: bool) -> Vec<Offer> {
        if !fresh {
            if let Some((at, offers)) = self.offers.lock().unwrap().get(computer) {
                if at.elapsed() < OFFERS_KEPT {
                    return offers.clone();
                }
            }
        }
        let asked = tokio::time::timeout(
            OFFERS_CALL,
            self.links.hub(computer, "lend_offers", json!({})),
        )
        .await;
        let offers: Vec<Offer> = match asked {
            Ok(Ok(v)) => serde_json::from_value(v).unwrap_or_default(),
            _ => return Vec::new(),
        };
        self.offers
            .lock()
            .unwrap()
            .insert(computer.to_string(), (Instant::now(), offers.clone()));
        offers
    }

    /// The answering computers that lend `provider` now, in the order to try them.
    async fn lenders(&self, provider: &str, conversation: &str, fresh: bool) -> Vec<String> {
        let names = self.answering();
        let listed =
            futures::future::join_all(names.iter().map(|n| self.offers_of(n, fresh))).await;
        let mut lending: Vec<String> = names
            .into_iter()
            .zip(listed)
            .filter(|(_, offers)| offers.iter().any(|o| o.provider == provider && o.ready))
            .map(|(name, _)| name)
            .collect();
        let sticky = self.served.lock().unwrap().get(conversation).cloned();
        if let Some(i) = sticky.and_then(|s| lending.iter().position(|n| *n == s)) {
            let first = lending.remove(i);
            lending.insert(0, first);
        }
        lending
    }

    /// One call on `computer`: the reply, or how it failed.
    async fn attempt(
        &self,
        computer: &str,
        call: &Call,
        on_text: TextSink<'_>,
    ) -> Result<Completion, Failed> {
        let failed = |code: &str, words: String, shown: bool| Failed {
            computer: computer.to_string(),
            code: code.to_string(),
            words,
            shown,
        };
        let mut events = self
            .links
            .lend(computer, call)
            .await
            .map_err(|e| failed(code::AWAY, e.to_string(), false))?;
        let mut shown = false;
        loop {
            let next = tokio::time::timeout(SILENCE, events.recv()).await;
            let Ok(Some(value)) = next else {
                return Err(failed(code::AWAY, "stopped".into(), shown));
            };
            if value["alive"].as_bool() == Some(true) {
                continue;
            }
            match Event::from_json(&value) {
                Some(Event::Text(t)) => {
                    shown |= !t.is_empty();
                    on_text(&t);
                }
                Some(Event::Done(c)) => return Ok(c),
                Some(Event::Error { code, words }) => return Err(failed(&code, words, shown)),
                None => {}
            }
        }
    }

    fn remember(&self, conversation: &str, computer: &str) {
        let mut served = self.served.lock().unwrap();
        if served.len() >= SERVED_MOST {
            served.clear();
        }
        served.insert(conversation.to_string(), computer.to_string());
    }

    fn forget(&self, computer: &str) {
        self.offers.lock().unwrap().remove(computer);
    }

    /// The error the person reads for `failed`.
    fn words(&self, call: &Call, failed: &Failed) -> ProviderError {
        let name = &failed.computer;
        let program = match call.provider.split('~').next() {
            Some("codex") => "Codex",
            Some("opencode") => "OpenCode",
            _ => "Claude Code",
        };
        let away = |words: String, choose: bool| ProviderError::Away { words, choose };
        if failed.shown {
            return away(
                format!("{name} stopped answering during the reply. Send again."),
                false,
            );
        }
        match failed.code.as_str() {
            code::BUSY if failed.words == ENOUGH => {
                away(format!("{name} has lent enough for today."), false)
            }
            code::BUSY => away(
                format!("{name} is busy with other replies. Try again in a minute."),
                false,
            ),
            code::SIGNED_OUT => away(
                format!("{program} on {name} is signed out. Sign in there, or choose an AI."),
                true,
            ),
            code::TOO_LARGE => away(
                format!("That message is too large to send through {name}."),
                false,
            ),
            code::FAILED => away(failed.words.clone(), false),
            _ => away(lent::no_lender(&call.provider), true),
        }
    }
}

#[async_trait]
impl Lender for HubLender {
    async fn offers(&self) -> Vec<Offer> {
        if !per_agent::owners_call() {
            return Vec::new();
        }
        let names = self.answering();
        let listed =
            futures::future::join_all(names.iter().map(|n| self.offers_of(n, false))).await;
        names
            .into_iter()
            .zip(listed)
            .flat_map(|(name, offers)| {
                offers.into_iter().filter(|o| o.ready).map(move |o| Offer {
                    label: match o.provider.contains('~') {
                        true => format!("{} (from {name})", o.label),
                        false => format!("{} (from {name})", lent::person_name(&o.provider)),
                    },
                    ..o
                })
            })
            .collect()
    }

    async fn complete(
        &self,
        call: &Call,
        on_text: TextSink<'_>,
    ) -> Result<Completion, ProviderError> {
        // Asked again here, at the call: a model named by hand passes no list.
        if !per_agent::owners_call() {
            return Err(ProviderError::Away {
                words: format!(
                    "ARK cannot tell that you are the person who lends {}, so it was not used. \
                     Choose another AI. If this is a schedule you made before, make it again.",
                    lent::person_name(&call.provider)
                ),
                choose: true,
            });
        }
        let mut tried: Vec<String> = Vec::new();
        let mut last: Option<Failed> = None;
        for attempt in 0..2 {
            // What was kept may be old: nobody listed is asked again before giving up.
            let mut candidates = self
                .lenders(&call.provider, &call.conversation, attempt > 0)
                .await;
            if candidates.is_empty() && attempt == 0 {
                candidates = self.lenders(&call.provider, &call.conversation, true).await;
            }
            let Some(computer) = candidates.into_iter().find(|n| !tried.contains(n)) else {
                break;
            };
            tried.push(computer.clone());
            match self.attempt(&computer, call, on_text).await {
                Ok(completion) => {
                    self.remember(&call.conversation, &computer);
                    return Ok(completion);
                }
                Err(failed) => {
                    self.forget(&computer);
                    let again = !failed.shown
                        && matches!(
                            failed.code.as_str(),
                            code::AWAY | code::BUSY | code::NOT_LENT | code::SIGNED_OUT
                        );
                    last = Some(failed);
                    if !again {
                        break;
                    }
                }
            }
        }
        Err(match last {
            Some(failed) => self.words(call, &failed),
            None => ProviderError::Away {
                words: lent::no_lender(&call.provider),
                choose: true,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_sdk::prelude::ark_model::ModelOption;

    #[test]
    fn the_switch_is_on_for_ark_cloud_alone_until_the_person_says() {
        for unset in [true, false] {
            assert_eq!(switch::<String>(Ok(None), unset), unset, "no record");
            assert!(switch::<String>(Ok(Some(json!({ "on": true }))), unset));
            assert!(!switch::<String>(Ok(Some(json!({ "on": false }))), unset));
            assert!(
                !switch(Err("the store is locked"), unset),
                "a store that cannot be read lends nothing"
            );
        }
        for url in ["https://hub.aiark.dev", "https://aiark.dev"] {
            assert!(crate::dial::ark_cloud(url), "{url}");
        }
        for url in [
            "https://team.example.com",
            "https://evil-aiark.dev",
            "https://hub.aiark.dev.example.com",
            "http://hub.aiark.dev",
            "http://127.0.0.1:8421",
        ] {
            assert!(!crate::dial::ark_cloud(url), "{url}");
        }
    }

    fn offer(provider: &str, id: &str, efforts: &[&str]) -> Offer {
        Offer {
            provider: provider.into(),
            label: provider.into(),
            models: vec![ModelOption {
                id: id.into(),
                label: id.into(),
                efforts: efforts.iter().map(|e| e.to_string()).collect(),
                default_effort: None,
                chat: true,
            }],
            ready: true,
        }
    }

    #[test]
    fn only_an_offered_model_and_its_efforts_are_lent() {
        let offers = [offer("claude", "sonnet", &["low", "high"])];
        assert!(offers_model(&offers, "claude", "sonnet"));
        assert!(offers_model(&offers, "claude", "sonnet@high"));
        assert!(!offers_model(&offers, "claude", "sonnet@max"));
        assert!(!offers_model(&offers, "claude", "sonnet@"));
        assert!(!offers_model(&offers, "claude", "opus"));
        assert!(!offers_model(&offers, "claude", ""));
        assert!(!offers_model(&offers, "codex", "sonnet"));
    }
}
