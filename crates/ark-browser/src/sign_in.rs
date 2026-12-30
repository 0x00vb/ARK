//! `browser.sign_in` (ADR 0179): the host types a kept login into the open page. The model names
//! at most which login; it gives no value and gets none back.
//!
//! Before anything is typed the address of the top page, as the browser itself reports it, is
//! https on exactly the login's host, and the value is set on the marked field by a script that
//! asks again. That script runs in a world of its own, where the page's scripts cannot change
//! what it reads. While the form is filled and sent, the browser holds every request until the
//! host has looked at it: nothing with a body, and no address with the password, goes anywhere
//! but that host.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ark_runtime::per_agent::{SignInHeld, SignInStop, SIGN_IN_GRANT};
use ark_tools::{ActionOutput, AdapterError, Prepared, Result};
use serde_json::{json, Value};

use crate::accounts::{AccountId, Effect};
use crate::cdp::Chrome;
use crate::typed::Typed;
use crate::{
    challenge, tool, with_secret_field, Browser, BrowserService, Kind, Page, NEEDS_PERSON, SIGN_IN,
};

/// How long a sent form may take to show how it went.
const ANSWER_WAIT: Duration = Duration::from_secs(8);
/// The most requests of one sign-in, judged and waiting. A page that makes more is closed: the
/// judge would not keep up.
const MOST_HELD: usize = 2000;
const PAUSED: &str = "Fetch.requestPaused";
const ATTACHED: &str = "Target.attachedToTarget";

/// A login the person keeps: everything but its password.
#[derive(Clone, Debug)]
pub struct Login {
    pub id: String,
    pub name: String,
    pub user: String,
    /// Not to be tried until the person acts.
    pub held: bool,
}

/// A password on its way into a form. No `Debug`, `Display` or `Serialize`.
pub struct Password(String);

impl Password {
    pub fn new(value: String) -> Self {
        Password(value)
    }
}

/// Where kept logins come from. Each answer is for one exact host.
pub trait Logins: Send + Sync {
    fn kept(&self, host: &str) -> std::result::Result<Vec<Login>, String>;
    /// The password of `id` for one try, refused for any other host than its own, within
    /// `gap` of the last try, and while the item is held. The item is held from then until
    /// [`Logins::ended`] says it signed in.
    fn password(
        &self,
        id: &str,
        host: &str,
        gap: Duration,
    ) -> std::result::Result<Password, NoPassword>;
    /// What the try of `id` ended on. `None`: signed in, and it is not held.
    fn ended(&self, id: &str, stop: Option<SignInStop>) -> std::result::Result<(), String>;
}

/// Why no password came for a try.
#[derive(Debug)]
pub enum NoPassword {
    Held(SignInHeld),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    SignedIn,
    Stopped(SignInStop),
}

impl Outcome {
    fn words(self) -> &'static str {
        match self {
            Outcome::SignedIn => "signed in",
            Outcome::Stopped(SignInStop::Wrong) => "wrong user or password",
            Outcome::Stopped(SignInStop::Code) => "needs you: code",
            Outcome::Stopped(SignInStop::Captcha) => "needs you: captcha",
            Outcome::Stopped(SignInStop::Checkpoint) => "needs you: checkpoint",
            Outcome::Stopped(SignInStop::Refused) => "needs you: the site refused",
            Outcome::Stopped(SignInStop::Form) => {
                "needs you: no sign-in form ARK can check on this page"
            }
            Outcome::Stopped(SignInStop::Unfinished) => "needs you: the sign-in did not finish",
        }
    }
}

/// What the model hears of a login that was not tried.
fn held(held: SignInHeld) -> Value {
    match held {
        SignInHeld::Stopped(stop) => json!({
            "result": Outcome::Stopped(stop).words(),
            "note": "not tried again: the person clears it in Settings, Vault",
        }),
        SignInHeld::TooSoon { secs } => json!({
            "result": format!("not tried: this login was just used, wait {secs} s"),
        }),
    }
}

/// What the page offers to fill, each field marked for the next step.
const FIND_JS: &str = r#"(() => {
  const secret = __SECRET_FIELD__;
  const shown = (el) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el); return r.width > 0 && r.height > 0 && s.visibility !== 'hidden' && s.display !== 'none' && s.opacity !== '0'; };
  document.querySelectorAll('[data-ark-step]').forEach((el) => el.removeAttribute('data-ark-step'));
  const inputs = [...document.querySelectorAll('input')].filter((el) => !el.disabled && !el.readOnly && shown(el));
  const passwords = inputs.filter(secret);
  if (passwords.length > 1) return { password: false, user: false };
  const password = passwords[0];
  const kind = (el) => (el.getAttribute('type') || 'text').toLowerCase();
  const texts = inputs.filter((el) => !secret(el) && ['text', 'email', 'tel'].includes(kind(el)) && (!password || el.form === password.form));
  const named = (el) => /username|email/.test(el.getAttribute('autocomplete') || '') || kind(el) === 'email' || /user|email|login|phone|identifier/i.test((el.getAttribute('name') || '') + ' ' + el.id);
  const user = texts.find(named) || (password ? texts.filter((el) => el.compareDocumentPosition(password) & 4).pop() : undefined);
  if (user) user.setAttribute('data-ark-step', 'user');
  if (password) password.setAttribute('data-ark-step', 'password');
  return { password: !!password, user: !!user };
})()"#;

/// Set a marked field, on the right host alone. The page hears it as typed.
const FILL_JS: &str = r#"((site, step, value) => {
  if (location.protocol !== 'https:' || location.hostname !== site || location.port) return false;
  const el = document.querySelector('[data-ark-step="' + step + '"]');
  if (!el) return false;
  if (step === 'password') el.setAttribute('data-ark-filled', '');
  el.focus();
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value);
  el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertReplacementText' }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  return el.value === value;
})"#;

/// Send the marked fields' form. Where it goes is judged on the request it makes.
const SEND_JS: &str = r#"(() => {
  const fields = [...document.querySelectorAll('[data-ark-step]')];
  const field = fields.find((el) => el.getAttribute('data-ark-step') === 'password') || fields[0];
  if (!field) return 'changed';
  const form = field.form;
  if (!form) return 'form';
  if (fields.some((el) => el.form !== form)) return 'changed';
  const button = [...form.elements].find((el) => (el.tagName === 'BUTTON' && (el.getAttribute('type') || 'submit').toLowerCase() === 'submit') || (el.tagName === 'INPUT' && ['submit', 'image'].includes((el.getAttribute('type') || '').toLowerCase()))) || null;
  if (!HTMLFormElement.prototype.checkValidity.call(form)) return 'form';
  // Use up a recent click, or the form could open a window of its own, whose requests nothing holds.
  window.open('about:blank')?.close();
  HTMLFormElement.prototype.requestSubmit.call(form, button);
  return 'sent';
})()"#;

/// What shows after a form was sent.
const AFTER_JS: &str = r#"(() => {
  const secret = __SECRET_FIELD__;
  const shown = (el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
  const inputs = [...document.querySelectorAll('input')].filter(shown);
  return {
    ready: document.readyState === 'complete',
    password: inputs.some(secret),
    code: inputs.some((el) => !secret(el) && (/one-time-code/.test(el.getAttribute('autocomplete') || '') || /otp|2fa|mfa|one.?time|verification.?code|^code$/i.test((el.getAttribute('name') || '') + ' ' + el.id))),
  };
})()"#;

/// Why no login is chosen for the open page.
enum NotChosen {
    /// The person keeps none for this host.
    NoLogin(String),
    Refused(String),
}

impl NotChosen {
    fn words(self) -> String {
        match self {
            NotChosen::NoLogin(host) => {
                format!("no login kept for {host}: vault.ask can ask the person for one")
            }
            NotChosen::Refused(why) => why,
        }
    }
}

impl From<String> for NotChosen {
    fn from(why: String) -> Self {
        NotChosen::Refused(why)
    }
}

const CHANGED: &str = "the page changed while signing in: nothing more was sent";
const UNJUDGED: &str = "the page could not be held while signing in: it was closed";
const ELSEWHERE: &str =
    "the page tried to send the sign-in to another address: the request was stopped";

struct TopPage {
    frame: String,
    loader: String,
    url: String,
}

impl TopPage {
    /// Its host, when a password may be typed there at all.
    fn host(&self) -> Option<String> {
        let url = reqwest::Url::parse(&self.url).ok()?;
        (url.scheme() == "https" && url.port().is_none())
            .then(|| url.host_str().map(str::to_string))?
    }
}

impl Page {
    async fn top(&self) -> std::result::Result<TopPage, String> {
        let tree = self
            .chrome
            .call(Some(&self.session), "Page.getFrameTree", json!({}))
            .await?;
        let frame = &tree["frameTree"]["frame"];
        let text = |k: &str| frame[k].as_str().unwrap_or("").to_string();
        Ok(TopPage {
            frame: text("id"),
            loader: text("loaderId"),
            url: text("url"),
        })
    }

    pub(crate) async fn host(&self) -> Option<String> {
        self.top().await.ok()?.host()
    }

    /// Run `expression` on the top page in a world the page's scripts do not share.
    pub(crate) async fn apart(&self, expression: &str) -> std::result::Result<Value, String> {
        let top = self.top().await?;
        let world = self
            .chrome
            .call(
                Some(&self.session),
                "Page.createIsolatedWorld",
                json!({ "frameId": top.frame, "worldName": "ark" }),
            )
            .await?;
        let r = self
            .chrome
            .call(
                Some(&self.session),
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "contextId": world["executionContextId"],
                    "returnByValue": true,
                }),
            )
            .await?;
        match r.get("exceptionDetails") {
            Some(_) => Err("the page refused".into()),
            None => Ok(r["result"]["value"].clone()),
        }
    }

    /// Put `value` into the field marked `step` of a page of `site`.
    pub(crate) async fn fill(
        &self,
        site: &str,
        step: &str,
        value: &str,
    ) -> std::result::Result<(), String> {
        let args = json!([site, step, value]);
        let set = self.apart(&format!("{FILL_JS}(...{args})")).await?;
        if set != json!(true) {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    /// Hold every request of `session`, and hear of each frame that runs apart from it.
    async fn hold(&self, session: &str) -> std::result::Result<(), String> {
        self.chrome
            .call(
                Some(session),
                "Fetch.enable",
                json!({ "patterns": [{ "urlPattern": "*", "requestStage": "Request" }] }),
            )
            .await?;
        self.chrome
            .call(Some(session), "Target.setAutoAttach", attach(true))
            .await?;
        // A service worker would answer the page's own requests and send them on. The browser
        // passes one by only with `Network` on.
        self.chrome
            .call(Some(session), "Network.enable", json!({}))
            .await?;
        self.chrome
            .call(
                Some(session),
                "Network.setBypassServiceWorker",
                bypass(true),
            )
            .await?;
        Ok(())
    }

    /// Judge what waits on the page and on its frames, and hold the frames new to `held`.
    /// `Err`: something cannot be held or judged, and the page must be closed.
    async fn judge_waiting(
        &self,
        held: &mut Intercept,
        top: &str,
        site: &str,
        typed: &Typed,
        leaked: &AtomicBool,
    ) -> std::result::Result<(), String> {
        let mut at = 0;
        while at < held.sessions.len() {
            let session = held.sessions[at].clone();
            while let Ok(frame) = self
                .chrome
                .next_event(&session, ATTACHED, Duration::ZERO)
                .await
            {
                let Some(child) = frame["sessionId"].as_str() else {
                    continue;
                };
                // A dedicated worker takes no hold of its own: its requests are the page's, held
                // and judged with them. Anything else that cannot be held stays waiting, and
                // the page is closed.
                let worker = frame["targetInfo"]["type"] == "worker";
                if !worker {
                    self.hold(child).await.map_err(|error| {
                        tracing::debug!(%error, "a target of the page is not held");
                        UNJUDGED
                    })?;
                }
                let run = self
                    .chrome
                    .call(Some(child), "Runtime.runIfWaitingForDebugger", json!({}))
                    .await;
                if let Err(error) = run {
                    tracing::debug!(%error, "a target of the page was not started");
                }
                if !worker {
                    held.sessions.push(child.to_string());
                }
            }
            while let Ok(paused) = self
                .chrome
                .next_event(&session, PAUSED, Duration::ZERO)
                .await
            {
                held.judged += 1;
                if held.judged + self.chrome.waiting(&session, PAUSED) > MOST_HELD {
                    return Err(UNJUDGED.into());
                }
                self.judge(&session, &paused, top, site, typed, leaked)
                    .await;
            }
            at += 1;
        }
        Ok(())
    }

    /// Let a held request go, or stop it. Off `site` nothing goes that has a body or the
    /// password, and nothing the top page asks for itself but what it draws with. A redirect
    /// without a body may leave. `leaked` is set when what was stopped was the sign-in.
    async fn judge(
        &self,
        session: &str,
        paused: &Value,
        top: &str,
        site: &str,
        typed: &Typed,
        leaked: &AtomicBool,
    ) {
        let request = &paused["request"];
        let url = request["url"].as_str().unwrap_or("");
        let body = request["postData"].as_str().unwrap_or("");
        let kind = paused["resourceType"].as_str().unwrap_or("");
        let main = paused["frameId"] == json!(top);
        let bare = matches!(request["method"].as_str(), Some("GET" | "HEAD"))
            && request["hasPostData"] != json!(true)
            && body.is_empty();
        let drawn = matches!(kind, "Stylesheet" | "Image" | "Font" | "Script" | "Media");
        let on_site = reqwest::Url::parse(url).is_ok_and(|u| {
            u.scheme() == "https" && u.port().is_none() && u.host_str() == Some(site)
        });
        let redirected = paused["redirectedRequestId"].is_string();
        let named = typed.in_text(url);
        let pass = !named && (on_site || (bare && (redirected || !main || drawn)));
        if !pass && (named || typed.in_text(body) || (main && kind == "Document")) {
            leaked.store(true, Ordering::SeqCst);
        }
        let mut answer = json!({ "requestId": paused["requestId"] });
        let method = if pass {
            "Fetch.continueRequest"
        } else {
            // An aborted page load leaves the page where it is, with no address in its history.
            answer["errorReason"] = json!("Aborted");
            "Fetch.failRequest"
        };
        if let Err(error) = self.chrome.call(Some(session), method, answer).await {
            tracing::debug!(%error, "a held request was not answered");
        }
    }

    /// Run `work`, a sign-in on `site`, judging every request the page makes meanwhile. The
    /// browser is let go of after, also when the work fails. A page whose requests cannot all
    /// be judged, or whose sign-in is dropped, is closed with what it holds.
    async fn guarded<T>(
        &self,
        svc: &Arc<BrowserService>,
        owner: &str,
        site: &str,
        typed: &Typed,
        work: impl std::future::Future<Output = std::result::Result<T, String>>,
    ) -> std::result::Result<T, String> {
        let top = self.top().await?.frame;
        let mut held = Intercept {
            svc: svc.clone(),
            owner: owner.to_string(),
            page: self.clone(),
            sessions: vec![self.session.clone()],
            judged: 0,
            on: true,
        };
        self.hold(&self.session).await?;
        let leaked = AtomicBool::new(false);
        // A frame open before is heard of only now. It is held before `work` types: a form sent
        // to a frame nothing holds would go unjudged.
        if let Err(why) = self
            .judge_waiting(&mut held, &top, site, typed, &leaked)
            .await
        {
            held.close().await;
            return Err(why);
        }
        // Judging ends with a whole pass that began after `work` did: letting go lets through
        // what still waits, and a request taken up is always answered.
        let finished = AtomicBool::new(false);
        let work = async {
            let done = work.await;
            finished.store(true, Ordering::SeqCst);
            done
        };
        let judge = async {
            loop {
                let last = finished.load(Ordering::SeqCst);
                self.judge_waiting(&mut held, &top, site, typed, &leaked)
                    .await?;
                if last {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let judged = {
            tokio::pin!(judge);
            tokio::select! {
                done = work => judge.await.map(|()| done),
                Err(why) = &mut judge => Err(why),
            }
        };
        let done = match judged {
            Ok(done) => {
                held.off().await;
                done
            }
            Err(why) => {
                held.close().await;
                Err(why)
            }
        };
        match leaked.load(Ordering::SeqCst) {
            true => Err(ELSEWHERE.into()),
            false => done,
        }
    }

    /// Take out of the page whatever ARK typed into a password field, or that a script moved.
    async fn wipe(&self, value: &str) {
        let value = Value::from(value).to_string();
        let done = self
            .apart(&format!(
                "(() => {{ for (const el of document.querySelectorAll('input, textarea')) if (el.hasAttribute('data-ark-filled') || el.value === {value}) el.value = ''; }})()"
            ))
            .await;
        if let Err(error) = done {
            tracing::debug!(%error, "the filled field could not be cleared");
        }
    }
}

/// Request interception on a page and its frames, on until [`Intercept::off`]. Dropped while
/// on, the page is closed: disabling would send what nothing judged.
struct Intercept {
    svc: Arc<BrowserService>,
    owner: String,
    page: Page,
    /// The page's session first, then one for each target under it.
    sessions: Vec<String>,
    judged: usize,
    on: bool,
}

impl Intercept {
    async fn off(mut self) {
        let_go(&self.page.chrome, &self.sessions).await;
        self.on = false;
        // An account's page had it on before.
        if self.page.account.is_none() {
            let off = self
                .page
                .chrome
                .call(Some(&self.page.session), "Network.disable", json!({}))
                .await;
            if let Err(error) = off {
                tracing::debug!(%error, "the page still reports its responses");
            }
        }
    }

    async fn close(mut self) {
        self.on = false;
        self.svc.drop_page(&self.owner, &self.page).await;
        forget(&self.page.chrome, &self.sessions);
    }
}

impl Drop for Intercept {
    fn drop(&mut self) {
        if self.on {
            let (svc, owner, page) = (self.svc.clone(), self.owner.clone(), self.page.clone());
            tokio::spawn(async move { svc.drop_page(&owner, &page).await });
        }
    }
}

fn bypass(on: bool) -> Value {
    json!({ "bypass": on })
}

fn attach(on: bool) -> Value {
    json!({ "autoAttach": on, "waitForDebuggerOnStart": on, "flatten": true })
}

/// Drop what was not consumed of sessions nothing is held on any more.
fn forget(chrome: &Chrome, sessions: &[String]) {
    for session in sessions {
        chrome.forget_events(session, PAUSED);
        chrome.forget_events(session, ATTACHED);
    }
}

async fn let_go(chrome: &Chrome, sessions: &[String]) {
    // Frames first: the page's answer detaches them.
    for (at, session) in sessions.iter().enumerate().rev() {
        let off = chrome.call(Some(session), "Fetch.disable", json!({})).await;
        if let (0, Err(error)) = (at, off) {
            tracing::warn!(%error, "the browser still holds the page's requests");
        }
        let bypassed = chrome
            .call(
                Some(session),
                "Network.setBypassServiceWorker",
                bypass(false),
            )
            .await;
        if let Err(error) = bypassed {
            tracing::debug!(%error, "a target of the page still passes its service worker by");
        }
        let detach = chrome
            .call(Some(session), "Target.setAutoAttach", attach(false))
            .await;
        if let Err(error) = detach {
            tracing::debug!(%error, "a target of the page stays attached");
        }
    }
    forget(chrome, sessions);
}

impl Browser {
    fn logins(&self) -> std::result::Result<&Arc<dyn Logins>, String> {
        self.svc
            .logins
            .get()
            .ok_or_else(|| "no Vault here".to_string())
    }

    /// Who a yes is kept for. `Err` for work that nothing of the person's is lent to.
    fn who(&self) -> std::result::Result<String, String> {
        self.caller.grant_who().ok_or_else(|| {
            "an agent on another computer or an outside program cannot use the Vault".to_string()
        })
    }

    /// The page to sign in on, when one is open.
    async fn sign_in_page(&self, input: &Value) -> std::result::Result<Page, String> {
        let kind = match input["account"]
            .as_str()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(a) => Kind::Account(AccountId::parse(a)?),
            None => self.svc.kind_of(&self.owner).await,
        };
        let open = {
            let st = self.svc.state.lock().await;
            st.owners.get(&self.owner).and_then(|p| p.page(&kind))
        };
        if open.is_none() {
            return Err("open the site's sign-in page first (browser.open)".into());
        }
        self.svc.page(&self.owner, &kind).await
    }

    /// The open page's host and the login to use there.
    async fn chosen(
        &self,
        page: &Page,
        wanted: &str,
    ) -> std::result::Result<(String, Login), NotChosen> {
        let host = page
            .host()
            .await
            .ok_or_else(|| "a password is only typed on an https page".to_string())?;
        let mut kept = self.logins()?.kept(&host)?;
        if kept.is_empty() {
            return Err(NotChosen::NoLogin(host));
        }
        let wanted = wanted.trim();
        if !wanted.is_empty() {
            let is = |text: &str| text.eq_ignore_ascii_case(wanted);
            kept.retain(|l| l.id == wanted || is(&l.name) || is(&l.user));
        }
        match kept.len() {
            1 => Ok((host, kept.remove(0))),
            _ => {
                let all = self.logins()?.kept(&host)?;
                let all: Vec<String> = all
                    .iter()
                    .map(|l| format!("{} ({})", l.name, l.user))
                    .collect();
                Err(NotChosen::Refused(format!(
                    "say which `item`: {} are kept for {host}",
                    all.join(", ")
                )))
            }
        }
    }

    /// Before the person is asked: which login, on which site, for whom.
    pub(crate) async fn prepare_sign_in(
        &self,
        input: &Value,
    ) -> std::result::Result<Prepared, String> {
        let who = self.who()?;
        let page = self.sign_in_page(input).await?;
        let (host, login) = self
            .chosen(&page, input["item"].as_str().unwrap_or(""))
            .await
            .map_err(NotChosen::words)?;
        let mut prepared = json!({
            "item": login.id,
            "name": login.name,
            "user": login.user,
            "site": host,
            "who": who,
        });
        if let Some(account) = input["account"].as_str() {
            prepared["account"] = json!(account);
        }
        Ok(Prepared {
            input: prepared,
            items: Vec::new(),
        })
    }

    pub(crate) async fn sign_in(&self, input: &Value) -> Result<ActionOutput> {
        let who = self.who().map_err(tool)?;
        let page = self.sign_in_page(input).await.map_err(tool)?;
        let (host, login) = match self
            .chosen(&page, input["item"].as_str().unwrap_or(""))
            .await
        {
            Ok(chosen) => chosen,
            Err(why @ NotChosen::NoLogin(_)) => {
                return Ok(ActionOutput::json(json!({ "result": why.words() })))
            }
            Err(why) => return Err(tool(why.words())),
        };
        // What the person allowed is this login, on this site, for this agent.
        if input["item"] != json!(login.id)
            || input["site"] != json!(host)
            || input["who"] != json!(who)
        {
            return Err(AdapterError::bad_input(
                SIGN_IN,
                "the page is not the one that was allowed; call it again",
            ));
        }
        self.pace(&page, Effect::Action).await?;
        let logins = self.logins().map_err(tool)?;
        let password = match logins.password(&login.id, &host, self.svc.sign_in_gap) {
            Ok(password) => password,
            Err(NoPassword::Held(why)) => return Ok(ActionOutput::json(held(why))),
            Err(NoPassword::Failed(why)) => return Err(tool(why)),
        };
        self.svc.typed.note(&password.0);
        let typed = Typed::default();
        typed.note(&password.0);
        let outcome = page
            .guarded(&self.svc, &self.owner, &host, &typed, async {
                let outcome = self.send_login(&page, &host, &login, &password).await;
                // Before the requests are let go: no script reads the field after.
                page.wipe(&password.0).await;
                outcome
            })
            .await
            .map_err(tool)?;
        let stop = match outcome {
            Outcome::SignedIn => None,
            Outcome::Stopped(stop) => Some(stop),
        };
        logins.ended(&login.id, stop).map_err(tool)?;
        let mut result = outcome.words().to_string();
        if let Outcome::Stopped(stop) = outcome {
            if page.account.is_some() && !matches!(stop, SignInStop::Form | SignInStop::Wrong) {
                let signal = challenge::Signal {
                    kind: match stop {
                        SignInStop::Captcha => challenge::Kind::Captcha,
                        SignInStop::Refused => challenge::Kind::Blocked,
                        _ => challenge::Kind::Checkpoint,
                    },
                    reason: format!("signing in {result}"),
                };
                self.pause_account(&page, signal).await?;
                result = format!("{result} ({NEEDS_PERSON}: the account is paused)");
            }
        }
        if self.svc.kind_of(&self.owner).await.is_signed() {
            self.svc.touch(&self.owner).await;
        }
        let url = page.top().await.map_err(tool)?.url;
        Ok(ActionOutput::json(json!({ "result": result, "url": url })))
    }

    /// Fill and send, over one page or two (the user, then the password).
    async fn send_login(
        &self,
        page: &Page,
        host: &str,
        login: &Login,
        password: &Password,
    ) -> std::result::Result<Outcome, String> {
        for step in 0..2 {
            if page.host().await.as_deref() != Some(host) {
                return Err(format!(
                    "the page is not on {host} any more: the password was not typed"
                ));
            }
            let found = page.apart(&with_secret_field(FIND_JS)).await?;
            let has_password = found["password"] == json!(true);
            let has_user = found["user"] == json!(true);
            if !has_password && (!has_user || step > 0) {
                return Ok(match step {
                    // It asks for the user again: it did not take it.
                    1 if has_user => Outcome::Stopped(SignInStop::Wrong),
                    _ => Outcome::Stopped(SignInStop::Form),
                });
            }
            if has_user && !login.user.is_empty() {
                page.fill(host, "user", &login.user).await?;
            }
            if has_password {
                let top = page.top().await?;
                if top.host().as_deref() != Some(host) {
                    return Err(CHANGED.into());
                }
                self.svc
                    .filled
                    .lock()
                    .unwrap()
                    .insert((page.session.clone(), top.loader));
                page.fill(host, "password", &password.0).await?;
            }
            let before = page.top().await?.loader;
            match page.apart(SEND_JS).await?.as_str() {
                Some("sent") => {}
                Some("form") => return Ok(Outcome::Stopped(SignInStop::Form)),
                _ => return Err(CHANGED.into()),
            }
            let outcome = self.answer(page, &before, has_password).await?;
            match outcome {
                Some(outcome) => return Ok(outcome),
                None => continue,
            }
        }
        Ok(Outcome::Stopped(SignInStop::Form))
    }

    /// How a sent form went. `None`: the user was taken and the password is asked next.
    async fn answer(
        &self,
        page: &Page,
        before: &str,
        sent_password: bool,
    ) -> std::result::Result<Option<Outcome>, String> {
        let until = Instant::now() + ANSWER_WAIT;
        let after = with_secret_field(AFTER_JS);
        let seen = loop {
            page.settle().await;
            // A page on its way to the next has no world to run in yet.
            let seen = page.apart(&after).await.ok();
            let moved = page.top().await?.loader != before;
            let done = seen.as_ref().is_some_and(|s| {
                s["ready"] == json!(true)
                    && (moved
                        || s["code"] == json!(true)
                        || (s["password"] == json!(true)) != sent_password)
            });
            if done || Instant::now() >= until {
                break seen.ok_or("the page did not answer")?;
            }
        };
        let probe = page.eval(&with_secret_field(challenge::PROBE_JS)).await?;
        let notes = page.chrome.take_responses(&page.session);
        let signal = challenge::detect(&probe, &notes).map(|s| s.kind);
        let password = seen["password"] == json!(true);
        let need = match signal {
            Some(challenge::Kind::Blocked) => Some(SignInStop::Refused),
            _ if seen["code"] == json!(true) => Some(SignInStop::Code),
            Some(challenge::Kind::Captcha) => Some(SignInStop::Captcha),
            Some(challenge::Kind::Checkpoint) => Some(SignInStop::Checkpoint),
            _ => None,
        };
        Ok(match need {
            Some(need) => Some(Outcome::Stopped(need)),
            None if !sent_password => None,
            None if password => Some(Outcome::Stopped(SignInStop::Wrong)),
            None => Some(Outcome::SignedIn),
        })
    }
}

/// The class of the yes: this login, on this site, for this agent.
pub(crate) const GRANT: (&str, [&str; 3]) = (SIGN_IN_GRANT, ["item", "site", "who"]);
