//! `browser.sign_in` (ADR 0179): the host types a kept login into the open page. The model names
//! at most which login; it gives no value and gets none back.
//!
//! Before anything is typed the address of the top page, as the browser itself reports it, is
//! https on exactly the login's host. The same is asked again, with where the form would post, in
//! the same script turn that sends it. The checks and the focus run in a world of their own,
//! where the page's scripts cannot change what they read.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ark_runtime::per_agent::SIGN_IN_GRANT;
use ark_tools::{ActionOutput, AdapterError, Prepared, Result};
use serde_json::{json, Value};

use crate::accounts::{AccountId, Effect};
use crate::{challenge, tool, with_secret_field, Browser, Kind, Page, NEEDS_PERSON, SIGN_IN};

/// How long a sent form may take to show how it went.
const ANSWER_WAIT: Duration = Duration::from_secs(8);

/// A login the person keeps: everything but its password.
#[derive(Clone, Debug)]
pub struct Login {
    pub id: String,
    pub name: String,
    pub user: String,
    /// When the person last gave its password.
    pub changed_ms: u64,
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
    /// The password of `id`, refused for any other host than its own.
    fn password(&self, id: &str, host: &str) -> std::result::Result<Password, String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    Code,
    Captcha,
    Checkpoint,
    Blocked,
    /// No form ARK can check and send.
    Form,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    SignedIn,
    Wrong,
    Needs(Need),
}

impl Outcome {
    fn words(self) -> &'static str {
        match self {
            Outcome::SignedIn => "signed in",
            Outcome::Wrong => "wrong user or password",
            Outcome::Needs(Need::Code) => "needs you: code",
            Outcome::Needs(Need::Captcha) => "needs you: captcha",
            Outcome::Needs(Need::Checkpoint) => "needs you: checkpoint",
            Outcome::Needs(Need::Blocked) => "needs you: the site refused",
            Outcome::Needs(Need::Form) => "needs you: no sign-in form ARK can check on this page",
        }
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

/// Check where the form goes and send it, in one turn of the page's scripts.
const SEND_JS: &str = r#"((site) => {
  const fields = [...document.querySelectorAll('[data-ark-step]')];
  const field = fields.find((el) => el.getAttribute('data-ark-step') === 'password') || fields[0];
  if (location.protocol !== 'https:' || location.hostname !== site || location.port) return 'changed';
  if (!field) return 'changed';
  const form = field.form;
  if (!form) return 'form';
  if (fields.some((el) => el.form !== form)) return 'changed';
  const button = [...form.elements].find((el) => (el.tagName === 'BUTTON' && (el.getAttribute('type') || 'submit').toLowerCase() === 'submit') || (el.tagName === 'INPUT' && ['submit', 'image'].includes((el.getAttribute('type') || '').toLowerCase()))) || null;
  const attr = (name) => (button && button.getAttribute('form' + name)) ?? form.getAttribute(name);
  const goes = () => {
    const to = attr('action');
    const url = new URL(to || location.href, to ? document.baseURI : location.href);
    return url.protocol === 'https:' && url.hostname === site && !url.port;
  };
  const posts = () => (attr('method') || 'get').toLowerCase() === 'post';
  if (!goes()) return 'changed';
  if (!HTMLFormElement.prototype.checkValidity.call(form)) return 'form';
  let stopped = false;
  // A form that would put its fields in the address is left to the page's own script.
  if (!posts()) window.addEventListener('submit', (e) => e.preventDefault(), { capture: true, once: true });
  // After the page's own handlers: one of them may have moved the form.
  window.addEventListener('submit', (e) => { if (!goes()) { e.preventDefault(); stopped = true; } }, { once: true });
  HTMLFormElement.prototype.requestSubmit.call(form, button);
  return stopped ? 'changed' : 'sent';
})"#;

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

    /// Type `value` into the field marked `step`, and see that it holds exactly that.
    async fn fill(&self, step: &str, value: &str) -> std::result::Result<(), String> {
        let field = format!("document.querySelector('[data-ark-step=\"{step}\"]')");
        let focused = self
            .apart(&format!(
                "(() => {{ const el = {field}; if (!el) return false; el.scrollIntoView({{block: 'center'}}); el.focus(); el.select(); return document.activeElement === el; }})()"
            ))
            .await?;
        if focused != json!(true) {
            return Err(CHANGED.into());
        }
        self.chrome
            .call(
                Some(&self.session),
                "Input.insertText",
                json!({ "text": value }),
            )
            .await?;
        let holds = self.apart(&format!("{field}?.value")).await?;
        if holds.as_str() != Some(value) {
            return Err(CHANGED.into());
        }
        Ok(())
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
        let version = (login.id.clone(), login.changed_ms);
        if self.svc.refused.lock().unwrap().contains(&version) {
            return Ok(ActionOutput::json(json!({
                "result": Outcome::Wrong.words(),
                "note": "not tried again: the site refused this password. The person replaces it in Settings, Vault",
            })));
        }
        self.pace(&page, Effect::Action).await?;
        let password = self.logins().map_err(tool)?.password(&login.id, &host);
        let password = password.map_err(tool)?;
        self.svc.typed.note(&password.0);
        let outcome = self.send_login(&page, &host, &login, &password).await;
        page.wipe(&password.0).await;
        let outcome = outcome.map_err(tool)?;
        if outcome == Outcome::Wrong {
            self.svc.refused.lock().unwrap().insert(version);
        }
        let mut result = outcome.words().to_string();
        if let Outcome::Needs(need) = outcome {
            if page.account.is_some() && need != Need::Form {
                let signal = challenge::Signal {
                    kind: match need {
                        Need::Captcha => challenge::Kind::Captcha,
                        Need::Blocked => challenge::Kind::Blocked,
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
                    1 if has_user => Outcome::Wrong,
                    _ => Outcome::Needs(Need::Form),
                });
            }
            if has_user && !login.user.is_empty() {
                page.fill("user", &login.user).await?;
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
                page.apart("document.querySelector('[data-ark-step=\"password\"]')?.setAttribute('data-ark-filled', '')")
                    .await?;
                page.fill("password", &password.0).await?;
            }
            let before = page.top().await?.loader;
            let send = format!("{SEND_JS}({})", Value::from(host));
            match page.apart(&send).await?.as_str() {
                Some("sent") => {}
                Some("form") => return Ok(Outcome::Needs(Need::Form)),
                _ => return Err(CHANGED.into()),
            }
            let outcome = self.answer(page, &before, has_password).await?;
            match outcome {
                Some(outcome) => return Ok(outcome),
                None => continue,
            }
        }
        Ok(Outcome::Needs(Need::Form))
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
            Some(challenge::Kind::Blocked) => Some(Need::Blocked),
            _ if seen["code"] == json!(true) => Some(Need::Code),
            Some(challenge::Kind::Captcha) => Some(Need::Captcha),
            Some(challenge::Kind::Checkpoint) => Some(Need::Checkpoint),
            _ => None,
        };
        Ok(match need {
            Some(need) => Some(Outcome::Needs(need)),
            None if !sent_password => None,
            None if password => Some(Outcome::Wrong),
            None => Some(Outcome::SignedIn),
        })
    }
}

/// The class of the yes: this login, for this agent.
pub(crate) const GRANT: (&str, [&str; 2]) = (SIGN_IN_GRANT, ["item", "who"]);
