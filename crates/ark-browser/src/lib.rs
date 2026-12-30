//! # ark-browser
//!
//! The Browser capability: agents open pages, read them, click and type, in the Chromium-family
//! browser the person already has (Chrome, Edge, Brave), driven over the DevTools protocol
//! ([`cdp`]). On a computer with none, ARK fetches a Chrome for Testing of its own on first
//! need ([`get`], ADR 0177). Why native and not an MCP server: ADR 0015.
//!
//! | Browser | What | Shared how |
//! |---|---|---|
//! | Fresh (default) | one headless browser; each agent gets its own context: no cookies, no history, nothing shared between agents | many agents at once |
//! | Signed in (`signed_in: true`) | a visible browser on ARK's own profile, where the person signs in to sites once | one agent at a time: the others wait until it has been idle for [`IDLE`] |
//! | Account (`account: "ig:name"`) | a visible browser on a profile of that account alone, signed in by the person once (ADR 0155) | one agent at a time, held until its task ends; paced, capped, and stopped at a sign-in, checkpoint, captcha or block ([`accounts`], [`challenge`]) |
//!
//! Each agent (or conversation) gets its own [`Browser`] adapter from [`BrowserService::for_owner`];
//! its pages stay open between its turns. Opening and reading pages only observes; clicking and
//! typing change things, so they go through the approval gate. Addresses on this machine or a
//! private network are refused, as `web.fetch` refuses them, except a page on this computer
//! that a process of the agent's project serves itself ([`LocalPages`], ADR 0046), in the
//! fresh browser. A page an action lands on (a link, a redirect, back) is checked too.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ark_core::{ActionDescriptor, RiskTier};
use ark_runtime::per_agent::Caller;
use ark_tools::{ActionOutput, Adapter, AdapterError, Result, RunCtx};
use async_trait::async_trait;
use serde_json::{json, Value};

pub mod accounts;
pub mod cdp;
pub mod challenge;
pub mod get;
mod sign_in;
mod typed;
pub mod upload;

pub use sign_in::{Login, Logins, NoPassword, Password};

use accounts::{AccountId, Effect, Env, Locks, Pacing, Registry};
use cdp::Chrome;
use get::{Getter, Look, Source, Unready};

pub const OPEN: &str = "browser.open";
pub const READ: &str = "browser.read";
pub const CLICK: &str = "browser.click";
pub const TYPE: &str = "browser.type";
pub const BACK: &str = "browser.back";
pub const SCREENSHOT: &str = "browser.screenshot";
pub const UPLOAD: &str = "browser.upload";
pub const WAIT: &str = "browser.wait";
pub const SIGN_IN: &str = "browser.sign_in";
pub const ACTIONS: [&str; 6] = [OPEN, READ, CLICK, TYPE, BACK, UPLOAD];
/// What an error starts with when only the person can go on (a sign-in, a checkpoint, a captcha).
pub const NEEDS_PERSON: &str = "needs the person";
/// The longest a `browser.wait` lasts.
const WAIT_MAX: u64 = 900;

/// How long the signed-in browser stays with an agent after its last use, while another waits.
pub const IDLE: Duration = Duration::from_secs(60);
/// How long an agent waits for ARK's own browser to be fetched.
const GET_WAIT: Duration = Duration::from_secs(600);
/// How often a waiting agent looks again.
const GET_POLL: Duration = Duration::from_millis(250);
/// How long an agent waits for the signed-in browser before giving up.
const LEASE_WAIT: Duration = Duration::from_secs(600);
const SNAPSHOT_JS: &str = include_str!("snapshot.js");
const SECRET_FIELD_JS: &str = include_str!("secret_field.js");
const PAGE_TEXT: usize = 50_000;
const ELEMENT_TEXT: usize = 80;
const SIGN_IN_GAP: Duration = Duration::from_secs(60);
/// Every string of a page a picture could draw.
const DRAWN_JS: &str = "[location.href, document.title, document.body?.innerText || '', ...[...document.querySelectorAll('input, textarea')].map((el) => el.value), ...[...document.querySelectorAll('*')].flatMap((el) => [...el.attributes].map((a) => a.value))]";

/// `script` with the one test of a password field put where it asks for it.
fn with_secret_field(script: &str) -> String {
    script.replace("__SECRET_FIELD__", SECRET_FIELD_JS.trim_end())
}

fn clip_to(value: &mut Value, max: usize) {
    if let Value::String(s) = value {
        if let Some((end, _)) = s.char_indices().nth(max) {
            s.truncate(end);
        }
    }
}

/// Whether a node of the DOM, or one under it, has a shadow root a page made.
fn has_shadow_root(node: &Value) -> bool {
    let list = |key: &str| node[key].as_array().into_iter().flatten();
    list("shadowRoots").any(|root| root["shadowRootType"] != json!("user-agent"))
        || list("children").any(has_shadow_root)
        || node.get("contentDocument").is_some_and(has_shadow_root)
}

/// Long strings of a page are cut only after [`typed::Typed`] looked at them whole.
fn clip_page(out: &mut Value) {
    if let Some(text) = out.get_mut("text") {
        clip_to(text, PAGE_TEXT);
    }
    let elements = out.get_mut("elements").and_then(Value::as_array_mut);
    for e in elements.into_iter().flatten() {
        for key in ["name", "value"] {
            if let Some(v) = e.get_mut(key) {
                clip_to(v, ELEMENT_TEXT);
            }
        }
    }
}
const CARD_TEXT: usize = 800;
const CARD_ELEMENTS: usize = 40;
/// A rendered frame crosses runtime links as base64 JSON. Bound it so a malicious or broken
/// Chromium cannot make one snapshot consume arbitrary memory.
const MAX_SURFACE_FRAME: usize = 4 * 1024 * 1024;

fn surface_image(data: &str) -> std::result::Result<String, String> {
    if data.len() > MAX_SURFACE_FRAME {
        return Err("the browser frame is too large to transfer".into());
    }
    Ok(data.to_string())
}

/// One page an agent drives.
#[derive(Clone)]
struct Page {
    chrome: Arc<Chrome>,
    session: String,
    target: String,
    context: Option<String>,
    account: Option<AccountId>,
}

impl Page {
    /// Close the tab, or the whole context of a page that has one of its own.
    async fn close(&self) -> std::result::Result<(), String> {
        let (method, params) = match &self.context {
            Some(context) => (
                "Target.disposeBrowserContext",
                json!({ "browserContextId": context }),
            ),
            None => ("Target.closeTarget", json!({ "targetId": self.target })),
        };
        self.chrome.call(None, method, params).await?;
        Ok(())
    }
}

/// Which browser a page belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
enum Kind {
    #[default]
    Fresh,
    Signed,
    Account(AccountId),
}

impl Kind {
    /// A browser with the person's own sign-ins: public pages only, one agent at a time.
    fn is_signed(&self) -> bool {
        !matches!(self, Kind::Fresh)
    }
}

#[derive(Default)]
struct OwnerPages {
    fresh: Option<Page>,
    signed: Option<Page>,
    accounts: HashMap<AccountId, Page>,
    /// The browser its last `open` chose.
    on: Kind,
}

impl OwnerPages {
    fn page(&self, kind: &Kind) -> Option<Page> {
        match kind {
            Kind::Fresh => self.fresh.clone(),
            Kind::Signed => self.signed.clone(),
            Kind::Account(id) => self.accounts.get(id).cloned(),
        }
    }

    fn set(&mut self, kind: &Kind, page: Page) {
        match kind {
            Kind::Fresh => self.fresh = Some(page),
            Kind::Signed => self.signed = Some(page),
            Kind::Account(id) => {
                self.accounts.insert(id.clone(), page);
            }
        }
    }

    /// Forget the page of `session`: the next call makes a new one.
    fn forget(&mut self, session: &str) {
        let is = |page: &mut Page| page.session == session;
        self.fresh.take_if(is);
        self.signed.take_if(is);
        self.accounts.retain(|_, page| page.session != session);
    }

    fn all(self) -> Vec<Page> {
        self.fresh
            .into_iter()
            .chain(self.signed)
            .chain(self.accounts.into_values())
            .collect()
    }
}

/// An account stopped on something only the person can deal with, or rested after a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attention {
    pub account: String,
    pub owner: String,
    pub reason: String,
    /// A sign-in, checkpoint or captcha: the person must act. A block rests by itself.
    pub needs_person: bool,
    pub at_ms: u64,
}

#[derive(Default)]
struct State {
    fresh: Option<Arc<Chrome>>,
    signed: Option<Arc<Chrome>>,
    /// One browser process per active account.
    accounts: HashMap<AccountId, Arc<Chrome>>,
    /// The account locks each owner holds, with the task that keeps them fresh.
    held: HashMap<(String, AccountId), tokio::task::JoinHandle<()>>,
    owners: HashMap<String, OwnerPages>,
    /// Person surfaces whose Chromium process ended. They stay ended until an explicit open;
    /// a poll or input must never silently replace the lost page with a blank context.
    ended_surfaces: HashSet<String>,
    /// Who holds the signed-in browser, and when they last used it.
    lease: Option<(String, Instant)>,
}

/// The ports on this computer that the project in `workspace` serves itself, now: pages there
/// the agent's browser may open (ADR 0046). Called off the async threads.
pub type LocalPages = Arc<dyn Fn(&Path) -> Vec<u16> + Send + Sync>;

/// Refresh an account lock every `every`; when it cannot be refreshed, mark it lost and stop.
async fn keep_fresh(
    locks: Arc<Locks>,
    lost: Arc<std::sync::Mutex<HashSet<(String, AccountId)>>>,
    id: AccountId,
    owner: String,
    every: Duration,
) {
    loop {
        tokio::time::sleep(every).await;
        if let Err(error) = locks.beat(&id, &owner) {
            tracing::warn!(account = %id, %owner, %error, "an account lock was lost");
            lost.lock().unwrap().insert((owner, id));
            return;
        }
    }
}

/// The browsers of one ARK process. Cheap to share; browsers start on first use.
pub struct BrowserService {
    /// ARK's own browser, fetched when this computer has none installed (ADR 0177).
    getter: Arc<Getter>,
    /// How long an agent waits for it before being told to try again.
    get_wait: Duration,
    /// The one place an installed browser is looked for, instead of `ARK_BROWSER_BIN` and
    /// where installers put one (tests: what is installed does not depend on the computer).
    installed_at: Option<PathBuf>,
    /// Where profiles live: `fresh` (wiped at each start) and `signed-in` (kept).
    root: PathBuf,
    private: bool,
    signed_headless: bool,
    idle: Duration,
    local_pages: OnceLock<LocalPages>,
    logins: OnceLock<Arc<dyn Logins>>,
    typed: typed::Typed,
    /// The documents (page session, loader) a password was typed into.
    filled: std::sync::Mutex<HashSet<(String, String)>>,
    /// The least time between two tries of one kept login.
    sign_in_gap: Duration,
    #[cfg(any(test, feature = "test-hooks"))]
    chrome_args: Vec<String>,
    env: Env,
    registry: Registry,
    locks: Arc<Locks>,
    lock_wait: Duration,
    attention: tokio::sync::watch::Sender<Option<Attention>>,
    /// Account locks an owner lost while it held them (taken over or removed).
    lost: Arc<std::sync::Mutex<HashSet<(String, AccountId)>>>,
    state: tokio::sync::Mutex<State>,
}

impl BrowserService {
    /// Browsers with their profiles under `root` (an app's store root `browser` folder).
    pub fn new(root: impl Into<PathBuf>) -> Arc<Self> {
        let root = root.into();
        upload::sweep(&root, upload::STALE_COPY);
        let env = Env::system();
        let source = if std::env::var("ARK_BROWSER_GET").is_ok_and(|v| v == "off") {
            Source::Off
        } else {
            Source::Pinned
        };
        Arc::new(BrowserService {
            getter: Getter::new(
                root.join("chrome"),
                source,
                get::Bounds::default(),
                std::process::id(),
            ),
            get_wait: GET_WAIT,
            installed_at: None,
            private: false,
            signed_headless: std::env::var_os("ARK_BROWSER_HEADLESS").is_some(),
            idle: IDLE,
            local_pages: OnceLock::new(),
            logins: OnceLock::new(),
            typed: typed::Typed::default(),
            filled: Default::default(),
            sign_in_gap: SIGN_IN_GAP,
            #[cfg(any(test, feature = "test-hooks"))]
            chrome_args: Vec::new(),
            registry: Registry::new(&root),
            locks: Arc::new(Locks::new(&root, env.clone())),
            env,
            lock_wait: LEASE_WAIT,
            attention: tokio::sync::watch::channel(None).0,
            lost: Arc::default(),
            state: tokio::sync::Mutex::new(State::default()),
            root,
        })
    }

    /// The clock and random numbers pacing and account locks use (tests run in no time).
    pub fn with_env(self: Arc<Self>, env: Env) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.locks = Arc::new(Locks::new(&s.root, env.clone()));
        s.env = env;
        Arc::new(s)
    }

    /// How long an agent waits for an account another holds (tests).
    pub fn account_wait(self: Arc<Self>, wait: Duration) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.lock_wait = wait;
        Arc::new(s)
    }

    /// The accounts and their policies, for a window that lists them and lets the person
    /// clear a pause.
    pub fn accounts(&self) -> &Registry {
        &self.registry
    }

    /// The person has dealt with what paused `account` (signed in, passed the check).
    pub async fn clear_pause(&self, account: &str) -> std::result::Result<(), String> {
        let id = AccountId::parse(account)?;
        self.registry
            .edit(&id, |a| {
                a.cooldown = None;
                Ok(())
            })
            .await
    }

    /// The last account that stopped on something that needs the person. A window or a push
    /// reads it; each change is a new stop.
    pub fn attention(&self) -> tokio::sync::watch::Receiver<Option<Attention>> {
        self.attention.subscribe()
    }

    /// Allow pages on this machine and private networks (tests, an intranet app).
    pub fn allow_private(self: Arc<Self>, yes: bool) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.private = yes;
        Arc::new(s)
    }

    /// The least time between two tries of one kept login (tests).
    pub fn sign_in_gap(self: Arc<Self>, gap: Duration) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.sign_in_gap = gap;
        Arc::new(s)
    }

    /// Run the signed-in browser without a window too (tests).
    pub fn signed_in_headless(self: Arc<Self>, yes: bool) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.signed_headless = yes;
        Arc::new(s)
    }

    /// How long the signed-in browser stays with an idle agent while another waits (tests).
    pub fn lease_idle(self: Arc<Self>, idle: Duration) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.idle = idle;
        Arc::new(s)
    }

    /// Let agents open the pages their project's own processes serve on this computer. The
    /// first call wins: `false` when already set (an app that set its own keeps it; a service
    /// shared by two runtimes serves the first one's processes only).
    pub fn serve_local_pages(&self, pages: LocalPages) -> bool {
        self.local_pages.set(pages).is_ok()
    }

    /// The person's kept logins, for `browser.sign_in` (ADR 0179). The first call wins.
    pub fn keep_logins(&self, logins: Arc<dyn Logins>) -> bool {
        self.logins.set(logins).is_ok()
    }

    /// Extra arguments the browser starts with: a test site's name and certificate. Not in a
    /// release build.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn chrome_args(self: Arc<Self>, args: Vec<String>) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.chrome_args = args;
        Arc::new(s)
    }

    /// Where ARK's own browser comes from, and its bounds (tests, a mirror).
    pub fn getting(self: Arc<Self>, getter: Arc<Getter>) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.getter = getter;
        Arc::new(s)
    }

    /// How long an agent waits for ARK's own browser to be fetched (tests).
    pub fn get_wait(self: Arc<Self>, wait: Duration) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.get_wait = wait;
        Arc::new(s)
    }

    /// Look for an installed browser only at `path`, read again at each look (tests).
    pub fn installed_at(self: Arc<Self>, path: impl Into<PathBuf>) -> Arc<Self> {
        let mut s = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("set before sharing"));
        s.installed_at = Some(path.into());
        Arc::new(s)
    }

    /// The installed browser, read now.
    fn installed(&self) -> Option<PathBuf> {
        match &self.installed_at {
            Some(path) => path.is_file().then(|| path.clone()),
            None => cdp::find_browser(),
        }
    }

    /// A browser on this computer now: an installed one, else ARK's own when it is in place.
    /// Nothing is fetched.
    pub fn browser(&self) -> Option<PathBuf> {
        self.installed().or_else(|| self.getter.installed())
    }

    /// A browser to run, or why not yet. The first need starts the fetch of ARK's own;
    /// `restart` asks again after a failure the person may have fixed.
    fn look(&self, restart: bool) -> Look {
        match self.installed() {
            Some(path) => Look::Ready(path),
            None => self.getter.look(restart),
        }
    }

    /// Why there is no browser to run yet, or `None` when there is one (or one runs).
    async fn unready(&self, restart: bool) -> Option<Unready> {
        if self
            .state
            .lock()
            .await
            .fresh
            .as_ref()
            .is_some_and(|c| c.alive())
        {
            return None;
        }
        match self.look(restart) {
            Look::Ready(_) => None,
            Look::Unready(why) => Some(why),
        }
    }

    /// Wait for a browser, up to `get_wait`.
    async fn until_ready(&self) -> Waited {
        let until = Instant::now() + self.get_wait;
        loop {
            match self.look(false) {
                Look::Ready(_) => return Waited::Ready,
                Look::Unready(why @ Unready::Unavailable { .. }) => return Waited::Unready(why),
                Look::Unready(why) => {
                    if Instant::now() >= until {
                        return Waited::Unready(why);
                    }
                }
            }
            tokio::time::sleep(GET_POLL).await;
        }
    }

    /// The tools of one agent (or conversation), named `owner`.
    pub fn for_owner(self: &Arc<Self>, owner: &str) -> Browser {
        Browser {
            svc: self.clone(),
            owner: owner.to_string(),
            caller: Caller::default(),
        }
    }

    /// A person's rendered Browser surface. It uses a fresh context owned by the chat and is
    /// separate from every agent browser.
    pub fn surface(self: &Arc<Self>, session: &str) -> Surface {
        Surface {
            svc: self.clone(),
            owner: format!("person:{session}"),
        }
    }

    /// Who uses the signed-in browser now, if anyone.
    pub async fn signed_in_user(&self) -> Option<String> {
        self.state
            .lock()
            .await
            .lease
            .as_ref()
            .map(|(o, _)| o.clone())
    }

    #[cfg(test)]
    async fn crash_fresh_for_test(&self) {
        if let Some(chrome) = self.state.lock().await.fresh.clone() {
            chrome.crash_for_test();
        }
    }

    async fn chrome(&self, kind: &Kind) -> std::result::Result<Arc<Chrome>, String> {
        let bin = match self.look(false) {
            Look::Ready(path) => path,
            Look::Unready(why) => return Err(why.words()),
        };
        let mut st = self.state.lock().await;
        let running = match kind {
            Kind::Fresh => st.fresh.clone(),
            Kind::Signed => st.signed.clone(),
            Kind::Account(id) => st.accounts.get(id).cloned(),
        };
        if let Some(c) = running.filter(|c| c.alive()) {
            return Ok(c);
        }
        let profile = match kind {
            Kind::Fresh => fresh_profile(&self.root).await,
            Kind::Signed => self.root.join("signed-in"),
            Kind::Account(id) => {
                let accounts = self.root.join("accounts");
                accounts::private_dir(&accounts)?;
                let profile = accounts.join(id.file_name());
                accounts::private_dir(&profile)?;
                profile
            }
        };
        let headless = !kind.is_signed() || self.signed_headless;
        #[cfg(any(test, feature = "test-hooks"))]
        let args = self.chrome_args.clone();
        #[cfg(not(any(test, feature = "test-hooks")))]
        let args: Vec<String> = Vec::new();
        let c = Arc::new(Chrome::launch_with(&bin, &profile, headless, &args).await?);
        c.call(
            None,
            "Target.setDiscoverTargets",
            json!({ "discover": true }),
        )
        .await?;
        match kind {
            Kind::Fresh => st.fresh = Some(c.clone()),
            Kind::Signed => st.signed = Some(c.clone()),
            Kind::Account(id) => {
                st.accounts.insert(id.clone(), c.clone());
            }
        }
        // Pages of a browser that stopped are gone. Person surfaces remain visibly ended until
        // the person explicitly opens an address again.
        let ended: Vec<String> = st
            .owners
            .iter()
            .filter(|(owner, pages)| {
                owner.starts_with("person:") && *kind == Kind::Fresh && pages.fresh.is_some()
            })
            .map(|(owner, _)| owner.clone())
            .collect();
        st.ended_surfaces.extend(ended);
        for pages in st.owners.values_mut() {
            match kind {
                Kind::Fresh => pages.fresh = None,
                Kind::Signed => pages.signed = None,
                Kind::Account(id) => {
                    pages.accounts.remove(id);
                }
            }
        }
        Ok(c)
    }

    /// Wait until `owner` holds the signed-in browser.
    async fn lease(&self, owner: &str) -> std::result::Result<(), String> {
        let until = Instant::now() + LEASE_WAIT;
        loop {
            {
                let mut st = self.state.lock().await;
                let free = match &st.lease {
                    None => true,
                    Some((o, last)) => o == owner || last.elapsed() >= self.idle,
                };
                if free {
                    st.lease = Some((owner.to_string(), Instant::now()));
                    return Ok(());
                }
                if Instant::now() >= until {
                    let holder = st
                        .lease
                        .as_ref()
                        .map(|(o, _)| o.clone())
                        .unwrap_or_default();
                    return Err(format!(
                        "the signed-in browser stayed in use by {holder}; try again later or use a fresh browser"
                    ));
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Let `owner` use `account`: its policy allows it, no pause is on it, and no other owner
    /// holds it. The hold lasts until the owner's task ends ([`BrowserService::release`]),
    /// however long it waits between actions.
    async fn hold(&self, owner: &str, id: &AccountId) -> std::result::Result<(), String> {
        let now = self.env.clock.now_ms();
        let account = self.registry.edit(id, |a| Ok(a.clone())).await?;
        if let Some(why) = account.refuses(id, owner, now) {
            return Err(why);
        }
        let key = (owner.to_string(), id.clone());
        if self.lost.lock().unwrap().contains(&key) {
            return Err(format!(
                "the hold on {id} was lost while this task ran: another run may have used the account. Nothing more is done on it in this task"
            ));
        }
        self.locks.take(id, owner, self.lock_wait).await?;
        let mut st = self.state.lock().await;
        if st.held.get(&key).is_some_and(|task| !task.is_finished()) {
            return Ok(());
        }
        st.held.insert(
            key,
            tokio::spawn(keep_fresh(
                self.locks.clone(),
                self.lost.clone(),
                id.clone(),
                owner.to_string(),
                accounts::HEARTBEAT,
            )),
        );
        Ok(())
    }

    /// Give back the lock of `account` that `owner` holds.
    async fn unhold(&self, owner: &str, id: &AccountId) {
        if let Some(task) = self
            .state
            .lock()
            .await
            .held
            .remove(&(owner.to_string(), id.clone()))
        {
            task.abort();
        }
        self.lost
            .lock()
            .unwrap()
            .remove(&(owner.to_string(), id.clone()));
        self.locks.release(id, owner);
    }

    /// Whether `owner` holds `account` through this service.
    async fn holds(&self, owner: &str, id: &AccountId) -> bool {
        self.state
            .lock()
            .await
            .held
            .contains_key(&(owner.to_string(), id.clone()))
    }

    /// Close `page` of `owner`, with whatever it holds.
    pub(crate) async fn drop_page(&self, owner: &str, page: &Page) {
        if let Some(pages) = self.state.lock().await.owners.get_mut(owner) {
            pages.forget(&page.session);
        }
        if let Err(error) = page.close().await {
            tracing::warn!(%error, "a page that could not be held did not close");
        }
    }

    /// The page `owner` drives in browser `kind`: its fresh one, or (holding the lease or the
    /// account) its signed-in one.
    async fn page(&self, owner: &str, kind: &Kind) -> std::result::Result<Page, String> {
        match kind {
            Kind::Fresh => {}
            Kind::Signed => self.lease(owner).await?,
            Kind::Account(id) => self.hold(owner, id).await?,
        }
        let chrome = self.chrome(kind).await?;
        // Lookup, creation and publication must be one operation for a page owner.
        let mut st = self.state.lock().await;
        if let Some(p) = st.owners.get(owner).and_then(|p| p.page(kind)) {
            return Ok(p);
        }
        // A context of its own in the fresh browser; a tab in the signed-in ones.
        let mut target = json!({ "url": "about:blank" });
        let mut context = None;
        if *kind == Kind::Fresh {
            let ctx = chrome
                .call(None, "Target.createBrowserContext", json!({}))
                .await?;
            context = ctx["browserContextId"].as_str().map(str::to_string);
            target["browserContextId"] = ctx["browserContextId"].clone();
        }
        let made = chrome.call(None, "Target.createTarget", target).await?;
        let target_id = made["targetId"]
            .as_str()
            .ok_or("the browser gave no target id")?
            .to_string();
        let attached = chrome
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("the browser gave no page session")?
            .to_string();
        chrome
            .call(Some(&session), "Page.enable", json!({}))
            .await?;
        let account = match kind {
            Kind::Account(id) => {
                chrome
                    .call(Some(&session), "Network.enable", json!({}))
                    .await?;
                Some(id.clone())
            }
            _ => None,
        };
        let page = Page {
            chrome,
            session,
            target: target_id,
            context,
            account,
        };
        st.owners
            .entry(owner.to_string())
            .or_default()
            .set(kind, page.clone());
        Ok(page)
    }

    async fn kind_of(&self, owner: &str) -> Kind {
        self.state
            .lock()
            .await
            .owners
            .get(owner)
            .map(|p| p.on.clone())
            .unwrap_or_default()
    }

    async fn current(&self, owner: &str) -> std::result::Result<Page, String> {
        let kind = self.kind_of(owner).await;
        self.page(owner, &kind).await
    }

    /// Mark the signed-in browser as just used by `owner`, when it holds it.
    async fn touch(&self, owner: &str) {
        let mut st = self.state.lock().await;
        if let Some((o, last)) = st.lease.as_mut() {
            if o == owner {
                *last = Instant::now();
            }
        }
    }

    async fn choose(&self, owner: &str, kind: Kind) {
        let mut st = self.state.lock().await;
        st.owners.entry(owner.to_string()).or_default().on = kind;
    }

    /// Close `owner`'s pages and give back the signed-in browser and the accounts it holds. Its
    /// next call opens new pages.
    pub async fn release(&self, owner: &str) -> std::result::Result<(), String> {
        let (pages, held) = {
            let mut st = self.state.lock().await;
            st.ended_surfaces.remove(owner);
            if st.lease.as_ref().is_some_and(|(o, _)| o == owner) {
                st.lease = None;
            }
            let keys: Vec<(String, AccountId)> = st
                .held
                .keys()
                .filter(|(o, _)| o == owner)
                .cloned()
                .collect();
            for key in &keys {
                if let Some(task) = st.held.remove(key) {
                    task.abort();
                }
            }
            (st.owners.remove(owner), keys)
        };
        for (_, id) in &held {
            self.lost
                .lock()
                .unwrap()
                .remove(&(owner.to_string(), id.clone()));
            self.locks.release(id, owner);
        }
        let Some(pages) = pages else { return Ok(()) };
        for page in pages.all() {
            page.close().await?;
        }
        Ok(())
    }
}

/// Whether a browser could be asked yet.
enum Waited {
    Ready,
    Unready(Unready),
}

/// What a person's Browser pane is shown: the page, or why there is none yet. Both answer
/// as one object; only a pane that is not ready carries a `state`.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(untagged)]
pub enum Seen {
    Frame(SurfaceSnapshot),
    Unready(Unready),
}

/// A rendered frame and its accessible state.
#[derive(Clone, Debug, serde::Serialize)]
pub struct SurfaceSnapshot {
    pub image: String,
    pub media_type: &'static str,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub width: u32,
    pub height: u32,
}

/// The person's page in Chromium on this runtime.
#[derive(Clone)]
pub struct Surface {
    svc: Arc<BrowserService>,
    owner: String,
}

impl Surface {
    async fn page(&self, reopen: bool) -> std::result::Result<Page, String> {
        if !reopen
            && self
                .svc
                .state
                .lock()
                .await
                .ended_surfaces
                .contains(&self.owner)
        {
            return Err("the browser page ended; open its address again".into());
        }
        let page = self.svc.page(&self.owner, &Kind::Fresh).await?;
        let mut state = self.svc.state.lock().await;
        if reopen {
            state.ended_surfaces.remove(&self.owner);
        } else if state.ended_surfaces.contains(&self.owner) {
            return Err("the browser page ended; open its address again".into());
        }
        Ok(page)
    }

    /// A popup replaces the tracked page. The old target closes, so no untracked page remains.
    async fn adopt_popup(&self, page: Page) -> std::result::Result<Page, String> {
        let Some(context) = page.context.as_deref() else {
            return Ok(page);
        };
        let Some(target) = page.chrome.take_popup(context, &page.target) else {
            return Ok(page);
        };
        let attached = page
            .chrome
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("the popup gave no page session")?
            .to_string();
        page.chrome
            .call(Some(&session), "Page.enable", json!({}))
            .await?;
        let _ = page
            .chrome
            .call(
                None,
                "Target.closeTarget",
                json!({ "targetId": page.target }),
            )
            .await;
        let replacement = Page {
            chrome: page.chrome,
            session,
            target,
            context: page.context,
            account: None,
        };
        self.svc
            .state
            .lock()
            .await
            .owners
            .entry(self.owner.clone())
            .or_default()
            .fresh = Some(replacement.clone());
        Ok(replacement)
    }

    /// Open `url`. `Some` says why the browser is not ready: nothing was opened, and the
    /// caller keeps the address for when it is.
    pub async fn open(&self, url: &str) -> std::result::Result<Option<Unready>, String> {
        let url = reqwest::Url::parse(url)
            .map_err(|_| "the Browser needs an http or https address".to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("the Browser opens http and https pages".into());
        }
        if let Some(why) = self.svc.unready(true).await {
            return Ok(Some(why));
        }
        let page = self.page(true).await?;
        page.navigate(url.as_str()).await?;
        Ok(None)
    }

    pub async fn resize(
        &self,
        width: u32,
        height: u32,
        scale: f64,
    ) -> std::result::Result<(), String> {
        let page = self.page(false).await?;
        page.chrome
            .call(
                Some(&page.session),
                "Emulation.setDeviceMetricsOverride",
                json!({
                    "width": width.clamp(320, 1920),
                    "height": height.clamp(240, 1200),
                    "deviceScaleFactor": scale.clamp(1.0, 2.0),
                    "mobile": false,
                }),
            )
            .await?;
        Ok(())
    }

    pub async fn snapshot(&self, width: u32, height: u32) -> std::result::Result<Seen, String> {
        if let Some(why) = self.svc.unready(false).await {
            return Ok(Seen::Unready(why));
        }
        let page = self.adopt_popup(self.page(false).await?).await?;
        let state = page
            .eval("({url: location.href, title: document.title, loading: document.readyState !== 'complete'})")
            .await?;
        let shot = page
            .chrome
            .call(
                Some(&page.session),
                "Page.captureScreenshot",
                json!({ "format": "jpeg", "quality": 72, "fromSurface": true, "captureBeyondViewport": false }),
            )
            .await?;
        let image = surface_image(shot["data"].as_str().unwrap_or(""))?;
        Ok(Seen::Frame(SurfaceSnapshot {
            image,
            media_type: "image/jpeg",
            url: state["url"].as_str().unwrap_or("").to_string(),
            title: state["title"].as_str().unwrap_or("").to_string(),
            loading: state["loading"].as_bool().unwrap_or(false),
            width: width.clamp(320, 1920),
            height: height.clamp(240, 1200),
        }))
    }

    pub async fn pointer(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        button: &str,
        clicks: u8,
    ) -> std::result::Result<(), String> {
        if !matches!(kind, "mouseMoved" | "mousePressed" | "mouseReleased") {
            return Err("unknown pointer event".into());
        }
        let page = self.page(false).await?;
        page.chrome
            .call(
                Some(&page.session),
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": button, "clickCount": clicks.clamp(1, 3) }),
            )
            .await?;
        Ok(())
    }

    pub async fn wheel(&self, x: f64, y: f64, dx: f64, dy: f64) -> std::result::Result<(), String> {
        let page = self.page(false).await?;
        page.chrome
            .call(
                Some(&page.session),
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy }),
            )
            .await?;
        Ok(())
    }

    pub async fn key(
        &self,
        kind: &str,
        key: &str,
        code: &str,
        modifiers: u8,
    ) -> std::result::Result<(), String> {
        if !matches!(kind, "keyDown" | "keyUp" | "rawKeyDown") {
            return Err("unknown key event".into());
        }
        let page = self.page(false).await?;
        let virtual_key = match key {
            "Backspace" => 8,
            "Tab" => 9,
            "Enter" => 13,
            "Escape" => 27,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            "Delete" => 46,
            _ => 0,
        };
        let text = if kind == "keyDown" {
            match key {
                "Enter" => "\r",
                "Tab" => "\t",
                _ => "",
            }
        } else {
            ""
        };
        page.chrome
            .call(
                Some(&page.session),
                "Input.dispatchKeyEvent",
                json!({
                    "type": kind,
                    "key": key,
                    "code": code,
                    "modifiers": modifiers,
                    "windowsVirtualKeyCode": virtual_key,
                    "nativeVirtualKeyCode": virtual_key,
                    "text": text,
                    "unmodifiedText": text,
                }),
            )
            .await?;
        Ok(())
    }

    pub async fn text(&self, text: &str) -> std::result::Result<(), String> {
        let page = self.page(false).await?;
        page.chrome
            .call(
                Some(&page.session),
                "Input.insertText",
                json!({ "text": text }),
            )
            .await?;
        Ok(())
    }

    async fn page_command(&self, method: &str) -> std::result::Result<(), String> {
        let page = self.page(false).await?;
        page.chrome
            .call(Some(&page.session), method, json!({}))
            .await?;
        Ok(())
    }

    pub async fn back(&self) -> std::result::Result<(), String> {
        let page = self.page(false).await?;
        page.eval("history.back()").await.map(|_| ())
    }

    /// Reload the page. `Some` says why the browser is not ready: this asks again.
    pub async fn reload(&self) -> std::result::Result<Option<Unready>, String> {
        if let Some(why) = self.svc.unready(true).await {
            return Ok(Some(why));
        }
        self.page_command("Page.reload").await?;
        Ok(None)
    }

    pub async fn stop(&self) -> std::result::Result<(), String> {
        self.page_command("Page.stopLoading").await
    }

    pub async fn close(&self) -> std::result::Result<(), String> {
        let page = {
            let mut state = self.svc.state.lock().await;
            state.ended_surfaces.remove(&self.owner);
            state.owners.remove(&self.owner).and_then(|p| p.fresh)
        };
        let Some(page) = page else { return Ok(()) };
        if let Some(context) = page.context {
            page.chrome
                .call(
                    None,
                    "Target.disposeBrowserContext",
                    json!({ "browserContextId": context }),
                )
                .await?;
        } else {
            page.chrome
                .call(
                    None,
                    "Target.closeTarget",
                    json!({ "targetId": page.target }),
                )
                .await?;
        }
        Ok(())
    }
}

impl Page {
    async fn eval(&self, expr: &str) -> std::result::Result<Value, String> {
        let r = self
            .chrome
            .call(
                Some(&self.session),
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
            )
            .await?;
        if let Some(e) = r.get("exceptionDetails") {
            return Err(format!(
                "the page refused: {}",
                e["exception"]["description"]
                    .as_str()
                    .or(e["text"].as_str())
                    .unwrap_or("error")
            ));
        }
        Ok(r["result"]["value"].clone())
    }

    /// Wait for the page to finish loading (at most 15 s), then a moment for scripts.
    async fn settle(&self) {
        let until = Instant::now() + Duration::from_secs(15);
        tokio::time::sleep(Duration::from_millis(150)).await;
        while Instant::now() < until {
            if self
                .eval("document.readyState")
                .await
                .ok()
                .as_ref()
                .and_then(Value::as_str)
                == Some("complete")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    async fn snapshot(&self) -> std::result::Result<Value, String> {
        let mut v = self.eval(&with_secret_field(SNAPSHOT_JS)).await?;
        let lines = v["text"].as_str().map(|t| t.lines().count()).unwrap_or(0);
        v["lines"] = json!(lines);
        Ok(v)
    }

    async fn navigate(&self, url: &str) -> std::result::Result<(), String> {
        let r = self
            .chrome
            .call(Some(&self.session), "Page.navigate", json!({ "url": url }))
            .await?;
        if let Some(e) = r["errorText"].as_str() {
            return Err(format!("could not open {url}: {e}"));
        }
        self.settle().await;
        Ok(())
    }

    /// The middle of element `r`, scrolled into view. `None`: no such element on the page.
    async fn spot(&self, r: u64) -> std::result::Result<Option<(f64, f64)>, String> {
        let v = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector('[data-ark-ref=\"{r}\"]'); if (!el) return null; el.scrollIntoView({{block: 'center', inline: 'center'}}); const b = el.getBoundingClientRect(); return [b.left + b.width / 2, b.top + b.height / 2]; }})()"
            ))
            .await?;
        Ok(v.as_array()
            .and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))))
    }

    /// The file input numbered `r`, with what it accepts.
    async fn input_target(&self, r: u64) -> Result<Target> {
        let expr = format!("document.querySelector('[data-ark-ref=\"{r}\"]')");
        let object = self.object(&expr).await.map_err(tool)?.ok_or_else(|| {
            tool(format!(
                "no element [{r}] on this page; browser.read lists them"
            ))
        })?;
        let facts = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector('[data-ark-ref=\"{r}\"]'); return {{ accept: el.getAttribute('accept') || '', multiple: !!el.multiple }}; }})()"
            ))
            .await
            .map_err(tool)?;
        Ok(Target::Input {
            object,
            accept: facts["accept"].as_str().unwrap_or("").to_string(),
            multiple: facts["multiple"].as_bool().unwrap_or(false),
        })
    }

    /// The `accept` value of the DOM node `backend`.
    async fn node_accept(&self, backend: i64) -> std::result::Result<String, String> {
        let node = self
            .chrome
            .call(
                Some(&self.session),
                "DOM.describeNode",
                json!({ "backendNodeId": backend }),
            )
            .await?;
        let attributes = node["node"]["attributes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(attributes
            .chunks(2)
            .find(|pair| pair[0].as_str() == Some("accept"))
            .and_then(|pair| pair.get(1)?.as_str().map(str::to_string))
            .unwrap_or_default())
    }

    /// Whether element `r` is a file input.
    async fn is_file_input(&self, r: u64) -> std::result::Result<bool, String> {
        let v = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector('[data-ark-ref=\"{r}\"]'); return !!el && el.tagName === 'INPUT' && (el.getAttribute('type') || '').toLowerCase() === 'file'; }})()"
            ))
            .await?;
        Ok(v == json!(true))
    }

    async fn is_password_field(&self, r: u64) -> std::result::Result<bool, String> {
        let v = self
            .eval(&with_secret_field(&format!(
                "__SECRET_FIELD__(document.querySelector('[data-ark-ref=\"{r}\"]'))"
            )))
            .await?;
        Ok(v == json!(true))
    }

    /// A page object by expression, as a remote object id: what `DOM.setFileInputFiles` takes.
    async fn object(&self, expr: &str) -> std::result::Result<Option<String>, String> {
        let r = self
            .chrome
            .call(
                Some(&self.session),
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": false }),
            )
            .await?;
        Ok(r["result"]["objectId"].as_str().map(str::to_string))
    }

    /// Press element `r` as a person would: a click on it, or, when it has no box on the page
    /// (a hidden input), a click made with a user gesture, which opens a file chooser.
    async fn press(&self, r: u64) -> std::result::Result<bool, String> {
        let v = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector('[data-ark-ref=\"{r}\"]'); if (!el) return null; el.scrollIntoView({{block: 'center', inline: 'center'}}); const b = el.getBoundingClientRect(); return b.width < 1 || b.height < 1 ? 'hidden' : [b.left + b.width / 2, b.top + b.height / 2]; }})()"
            ))
            .await?;
        match v {
            Value::Null => Ok(false),
            Value::String(_) => {
                self.chrome
                    .call(
                        Some(&self.session),
                        "Runtime.evaluate",
                        json!({
                            "expression": format!("document.querySelector('[data-ark-ref=\"{r}\"]').click()"),
                            "userGesture": true,
                        }),
                    )
                    .await?;
                Ok(true)
            }
            other => {
                let x = other[0].as_f64().unwrap_or(0.0);
                let y = other[1].as_f64().unwrap_or(0.0);
                self.click(x, y).await?;
                Ok(true)
            }
        }
    }

    async fn click(&self, x: f64, y: f64) -> std::result::Result<(), String> {
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            self.chrome
                .call(
                    Some(&self.session),
                    "Input.dispatchMouseEvent",
                    json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }),
                )
                .await?;
        }
        Ok(())
    }

    async fn key_enter(&self) -> std::result::Result<(), String> {
        for kind in ["keyDown", "keyUp"] {
            let mut ev = json!({ "type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 });
            if kind == "keyDown" {
                ev["text"] = json!("\r");
            }
            self.chrome
                .call(Some(&self.session), "Input.dispatchKeyEvent", ev)
                .await?;
        }
        Ok(())
    }
}

/// One agent's browser tools ([`BrowserService::for_owner`]).
#[derive(Clone)]
pub struct Browser {
    svc: Arc<BrowserService>,
    owner: String,
    caller: Caller,
}

/// How long a pressed button may take to open a file chooser.
const CHOOSER_WAIT: Duration = Duration::from_secs(10);
/// The file inputs of the page, hidden ones too, each with a number.
const FILE_INPUTS_JS: &str = r#"(() => {
  window.__arkNext = window.__arkNext || 1;
  return [...document.querySelectorAll('input[type=file]')].filter((el) => !el.disabled).map((el) => {
    let ref = el.getAttribute('data-ark-ref');
    if (!ref) { ref = String(window.__arkNext++); el.setAttribute('data-ark-ref', ref); }
    const label = (el.labels && el.labels[0] && el.labels[0].innerText) || el.getAttribute('aria-label') || el.getAttribute('name') || '';
    return { ref: Number(ref), name: label.replace(/\s+/g, ' ').trim(), accept: el.getAttribute('accept') || '', multiple: !!el.multiple };
  });
})()"#;

/// Where an upload's files go.
enum Target {
    /// A file input, by its remote object.
    Input {
        object: String,
        accept: String,
        multiple: bool,
    },
    /// An element that opens a chooser when pressed.
    Trigger(u64),
}

/// Refuse the files an input cannot take, before the page is touched.
fn refuse_files(files: &[upload::Checked], accept: &str, multiple: bool) -> Result<()> {
    if files.len() > 1 && !multiple {
        return Err(tool(format!(
            "this file input takes one file; {} were given",
            files.len()
        )));
    }
    match files.iter().find(|f| !upload::accepted(accept, f)) {
        Some(f) => Err(tool(format!(
            "{} is not accepted by this input (it takes {accept})",
            f.name
        ))),
        None => Ok(()),
    }
}

async fn stage(root: &Path, files: &[upload::Checked]) -> Result<upload::Staged> {
    let (root, files) = (root.to_path_buf(), files.to_vec());
    tokio::task::spawn_blocking(move || upload::stage(&root, &files))
        .await
        .map_err(|e| tool(format!("the upload stopped: {e}")))?
        .map_err(tool)
}

fn tool(e: String) -> AdapterError {
    AdapterError::Tool(e)
}

fn element_ref(action: &str, input: &Value) -> Result<u64> {
    input["ref"]
        .as_u64()
        .or_else(|| {
            input["ref"]
                .as_str()
                .and_then(|s| s.trim_start_matches('[').trim_end_matches(']').parse().ok())
        })
        .ok_or_else(|| {
            AdapterError::bad_input(
                action,
                "`ref` is the number of an element in the page's list",
            )
        })
}

impl Browser {
    /// Whose work these tools do (who a kept login may be lent to).
    pub fn acting_for(mut self, caller: Caller) -> Self {
        self.caller = caller;
        self
    }

    /// What an action answers while the computer has no browser to use: still getting its own
    /// (a result, not an error: the agent asks again) or none to be had (a tool error).
    /// `None` when there is one.
    async fn not_ready(&self) -> Option<Result<ActionOutput>> {
        let Waited::Unready(why) = self.svc.until_ready().await else {
            return None;
        };
        Some(match why {
            Unready::Getting { .. } => Ok(ActionOutput::json(
                json!({ "status": "preparing", "message": why.words() }),
            )),
            Unready::Unavailable { .. } => Err(tool(why.words())),
        })
    }

    async fn open(&self, input: &Value, workspace: Option<&Path>) -> Result<ActionOutput> {
        let raw = input["url"].as_str().unwrap_or("").trim();
        // `localhost:3000` parses with `localhost` as its scheme: without `://`, an address on
        // this computer is http (as a dev server serves it), anything else https.
        let typed = reqwest::Url::parse(raw)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") || raw.contains("://"));
        let mut url = match typed {
            Some(u) => u,
            None => reqwest::Url::parse(&format!("http://{raw}"))
                .ok()
                .filter(this_computer)
                .or_else(|| reqwest::Url::parse(&format!("https://{raw}")).ok())
                .ok_or_else(|| {
                    AdapterError::bad_input(OPEN, format!("`{raw}` is not an address"))
                })?,
        };
        if !matches!(url.scheme(), "http" | "https") {
            return Err(AdapterError::bad_input(
                OPEN,
                "only http and https pages can be opened",
            ));
        }
        // A server listening on every address is reached here; browsers refuse 0.0.0.0.
        if matches!(url.host_str(), Some("0.0.0.0" | "[::]")) {
            let _ = url.set_host(Some("localhost"));
        }
        let account = match input["account"]
            .as_str()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(a) => Some(AccountId::parse(a).map_err(|e| AdapterError::bad_input(OPEN, e))?),
            None => None,
        };
        let kind = match &account {
            Some(id) => Kind::Account(id.clone()),
            None if input["signed_in"].as_bool().unwrap_or(false) => Kind::Signed,
            None => Kind::Fresh,
        };
        let signed = kind.is_signed();
        if !self.svc.private {
            if let Err(e) = ark_tools::web::check_public(&url).await {
                if !self.serves(&url, signed, workspace).await {
                    return Err(tool(self.refusal(&e, signed && this_computer(&url))));
                }
            }
        }
        if let Some(answer) = self.not_ready().await {
            return answer;
        }
        let page = self.svc.page(&self.owner, &kind).await.map_err(tool)?;
        self.svc.choose(&self.owner, kind).await;
        page.navigate(url.as_str()).await.map_err(tool)?;
        self.stop_on_challenge(&page).await?;
        self.done(&page, signed, workspace).await
    }

    /// After an action on an account: when the page needs the person (a sign-in, a checkpoint,
    /// a captcha) or the site refused (403, 429), the action fails, the account rests, the
    /// lock goes back and the person is told. ARK types into none of those pages.
    async fn stop_on_challenge(&self, page: &Page) -> Result<()> {
        if page.account.is_none() {
            return Ok(());
        }
        let probe = page
            .eval(&with_secret_field(challenge::PROBE_JS))
            .await
            .map_err(tool)?;
        let notes = page.chrome.take_responses(&page.session);
        let Some(signal) = challenge::detect(&probe, &notes) else {
            return Ok(());
        };
        // A sign-in page ARK keeps the login of is not yet the person's to deal with.
        if signal.kind == challenge::Kind::Login && self.keeps_login(page).await {
            return Ok(());
        }
        let block = signal.is_block();
        let reason = signal.reason.clone();
        let Some(id) = self.pause_account(page, signal).await? else {
            return Ok(());
        };
        Err(tool(if block {
            format!(
                "stopped on {id}: {reason}. The account rests (24 hours, 72 after a repeat within a week); nothing more is done on it until then"
            )
        } else {
            format!(
                "{NEEDS_PERSON}: {id} stopped: {reason}. Nothing was typed. The person deals with it in the browser window and clears the pause; ARK does not confirm or solve a captcha"
            )
        }))
    }

    async fn keeps_login(&self, page: &Page) -> bool {
        let (Some(logins), Some(host), true) = (
            self.svc.logins.get(),
            page.host().await,
            self.caller.grant_who().is_some(),
        ) else {
            return false;
        };
        logins
            .kept(&host)
            .is_ok_and(|all| all.iter().any(|l| !l.held))
    }

    /// Pause the account of `page` for `signal`, give its lock back and tell the person. The
    /// account paused; `None` for a page that is no account's.
    async fn pause_account(
        &self,
        page: &Page,
        signal: challenge::Signal,
    ) -> Result<Option<AccountId>> {
        let Some(id) = &page.account else {
            return Ok(None);
        };
        let now = self.svc.env.clock.now_ms();
        let block = signal.is_block();
        self.svc
            .registry
            .edit(id, |a| {
                a.pause(&signal.reason, block, now);
                Ok(())
            })
            .await
            .map_err(tool)?;
        self.svc.unhold(&self.owner, id).await;
        self.svc.attention.send_replace(Some(Attention {
            account: id.to_string(),
            owner: self.owner.clone(),
            reason: signal.reason,
            needs_person: !block,
            at_ms: now,
        }));
        Ok(Some(id.clone()))
    }

    /// Before a change on an account: wait out the gap since its last change (inside the
    /// runtime, the lock kept), refuse past the day's cap or outside its hours, and count it.
    async fn pace(&self, page: &Page, effect: Effect) -> Result<()> {
        let Some(id) = &page.account else {
            return Ok(());
        };
        let env = &self.svc.env;
        loop {
            let now = env.clock.now_ms();
            let verdict = self
                .svc
                .registry
                .edit(id, |a| a.pace(env, effect, now))
                .await
                .map_err(tool)?;
            match verdict {
                Pacing::Go => break,
                Pacing::Refused(why) => return Err(tool(format!("{id}: {why}"))),
                Pacing::Wait(wait) => {
                    accounts::wait_keeping(env, wait, || self.svc.locks.beat(id, &self.owner))
                        .await
                        .map_err(tool)?
                }
            }
        }
        let now = env.clock.now_ms();
        self.svc
            .registry
            .edit(id, |a| {
                a.record(env, effect, now);
                Ok(())
            })
            .await
            .map_err(tool)
    }

    /// `browser.wait`: the account's next gap, or the seconds given.
    async fn wait(&self, input: &Value) -> Result<ActionOutput> {
        let env = &self.svc.env;
        let id = match input["account"]
            .as_str()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(a) => Some(AccountId::parse(a).map_err(|e| AdapterError::bad_input(WAIT, e))?),
            None => match self.svc.kind_of(&self.owner).await {
                Kind::Account(id) => Some(id),
                _ => None,
            },
        };
        let wait = match (input["seconds"].as_f64(), &id) {
            (Some(s), _) => Duration::from_secs_f64(s.clamp(1.0, WAIT_MAX as f64)),
            (None, Some(id)) => {
                let now = env.clock.now_ms();
                self.svc
                    .registry
                    .edit(id, |a| Ok(a.gap_remaining(env, now)))
                    .await
                    .map_err(tool)?
                    .min(Duration::from_secs(WAIT_MAX))
            }
            (None, None) => {
                return Err(AdapterError::bad_input(
                    WAIT,
                    "give `seconds`, or an `account` to wait that account's next gap",
                ))
            }
        };
        let held = match &id {
            Some(id) => self.svc.holds(&self.owner, id).await.then_some(id),
            None => None,
        };
        accounts::wait_keeping(env, wait, || match held {
            Some(id) => self.svc.locks.beat(id, &self.owner),
            None => Ok(()),
        })
        .await
        .map_err(tool)?;
        Ok(ActionOutput::json(json!({
            "waited_secs": wait.as_secs(),
            "account": id.map(|i| i.to_string()),
        })))
    }

    /// Whether `url` is a page on this computer that a process of the project in `workspace`
    /// serves itself, in the fresh browser (the signed-in one keeps the person's cookies, which
    /// `localhost` shares across ports).
    async fn serves(&self, url: &reqwest::Url, signed: bool, workspace: Option<&Path>) -> bool {
        let (Some(pages), Some(ws), Some(port)) = (
            self.svc.local_pages.get().cloned(),
            workspace.map(Path::to_path_buf),
            url.port_or_known_default(),
        ) else {
            return false;
        };
        if signed || !this_computer(url) {
            return false;
        }
        tokio::task::spawn_blocking(move || pages(&ws).contains(&port))
            .await
            .unwrap_or(false)
    }

    /// Why the page an action landed on may not be read: an address on this computer or a
    /// private network, judged by its host alone (a name that resolves privately is not
    /// caught here), that the project does not serve.
    async fn landed(&self, href: &str, signed: bool, workspace: Option<&Path>) -> Option<String> {
        if self.svc.private {
            return None;
        }
        let url = reqwest::Url::parse(href.strip_prefix("blob:").unwrap_or(href)).ok()?;
        let why = private_by_host(&url)?;
        if self.serves(&url, signed, workspace).await {
            return None;
        }
        Some(self.refusal(&why, signed && this_computer(&url)))
    }

    /// What an agent is told when a page is refused: what this browser opens, and where any
    /// address can be shown to the person instead.
    fn refusal(&self, why: &str, signed_local: bool) -> String {
        if signed_local {
            return format!(
                "{why}. The signed-in browser opens public pages only; open this page without \
                 `signed_in`."
            );
        }
        let opens = if self.svc.local_pages.get().is_some() {
            "public pages, and pages on this computer that a process of this project serves \
             itself (`process.start`)"
        } else {
            "public pages only"
        };
        format!(
            "{why}. This browser opens {opens}. To show the person any address, show it in their \
             browser view instead (it opens any address)."
        )
    }

    async fn done(
        &self,
        page: &Page,
        signed: bool,
        workspace: Option<&Path>,
    ) -> Result<ActionOutput> {
        let mut snap = page.snapshot().await.map_err(tool)?;
        let href = snap["url"].as_str().unwrap_or("").to_string();
        if let Some(why) = self.landed(&href, signed, workspace).await {
            let _ = page.navigate("about:blank").await;
            return Err(tool(why));
        }
        if signed {
            self.svc.touch(&self.owner).await;
        }
        snap["signed_in"] = json!(signed);
        Ok(ActionOutput::json(snap))
    }

    async fn screenshot(&self, workspace: Option<&Path>) -> Result<ActionOutput> {
        use base64::Engine;
        let signed = self.svc.kind_of(&self.owner).await.is_signed();
        let page = self.svc.current(&self.owner).await.map_err(tool)?;
        self.no_password_drawn(&page).await?;
        let state = page
            .eval("({url: location.href, title: document.title})")
            .await
            .map_err(tool)?;
        let url = state["url"].as_str().unwrap_or("").to_string();
        if let Some(why) = self.landed(&url, signed, workspace).await {
            let _ = page.navigate("about:blank").await;
            return Err(tool(why));
        }
        let capture = || {
            page.chrome.call(
                Some(&page.session),
                "Page.captureScreenshot",
                json!({ "format": "jpeg", "quality": 72, "fromSurface": true, "captureBeyondViewport": false }),
            )
        };
        let shot = match capture().await {
            // Right after a page opens, Chrome is still putting it in place of the last one.
            Err(e) if e.contains("Not attached to an active page") => {
                page.settle().await;
                capture().await
            }
            taken => taken,
        }
        .map_err(tool)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(shot["data"].as_str().unwrap_or(""))
            .map_err(|e| tool(format!("the browser returned a bad picture: {e}")))?;
        // A script may have shown it while the picture was taken.
        self.no_password_drawn(&page).await?;
        Ok(
            ActionOutput::json(json!({ "url": url, "title": state["title"] }))
                .with_image("image/jpeg", bytes),
        )
    }

    /// A picture cannot be searched: none of a document a password was typed into, nor of a
    /// page whose strings hold one.
    async fn no_password_drawn(&self, page: &Page) -> Result<()> {
        if !self.svc.typed.any() {
            return Ok(());
        }
        let tree = page
            .chrome
            .call(Some(&page.session), "Page.getFrameTree", json!({}))
            .await
            .map_err(tool)?;
        let loader = tree["frameTree"]["frame"]["loaderId"]
            .as_str()
            .unwrap_or("");
        let typed_here = self
            .svc
            .filled
            .lock()
            .unwrap()
            .contains(&(page.session.clone(), loader.to_string()));
        let drawn = page.apart(DRAWN_JS).await.map_err(tool)?;
        if typed_here || self.svc.typed.in_value(&drawn) {
            return Err(tool(
                "no picture of this page: a kept password was typed into it. browser.read gives its text; a page opened after it can be pictured".into(),
            ));
        }
        // What a shadow root holds is drawn and not searched, closed ones too.
        let dom = page
            .chrome
            .call(
                Some(&page.session),
                "DOM.getDocument",
                json!({ "depth": -1, "pierce": true }),
            )
            .await
            .map_err(tool)?;
        if has_shadow_root(&dom["root"]) {
            return Err(tool(
                "no picture of this page: it hides parts of itself from the check for a kept password. browser.read gives its text".into(),
            ));
        }
        Ok(())
    }

    /// Everything a tool gives back, without any password ARK typed.
    fn without_passwords(&self, out: Result<ActionOutput>) -> Result<ActionOutput> {
        match out {
            Ok(mut out) => {
                self.svc.typed.hide(&mut out.output);
                clip_page(&mut out.output);
                Ok(out)
            }
            Err(e) if self.svc.typed.in_text(&e.to_string()) => Err(tool(typed::HIDDEN.into())),
            Err(e) => Err(e),
        }
    }

    /// `browser.upload`: files of the project into a page's file input, or the chooser a
    /// button opens. No dialog of the computer ever opens.
    async fn upload(&self, input: &Value, workspace: Option<&Path>) -> Result<ActionOutput> {
        let files: Vec<String> = input["files"]
            .as_array()
            .ok_or_else(|| {
                AdapterError::bad_input(UPLOAD, "`files` is a list of paths in the project")
            })?
            .iter()
            .map(|f| f.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(|| AdapterError::bad_input(UPLOAD, "`files` holds paths as text"))?;
        let via = input["via"].as_str().unwrap_or("auto");
        if !matches!(via, "auto" | "input" | "chooser") {
            return Err(AdapterError::bad_input(
                UPLOAD,
                "`via` is auto, input or chooser",
            ));
        }
        let checked = upload::validate(workspace, &files).map_err(tool)?;
        let signed = self.svc.kind_of(&self.owner).await.is_signed();
        let page = self.svc.current(&self.owner).await.map_err(tool)?;
        let target = self.file_target(&page, input, via).await?;
        self.pace(&page, Effect::Action).await?;
        let root = self.svc.root.clone();
        let (staged, used) = match target {
            Target::Input {
                object,
                accept,
                multiple,
            } => {
                refuse_files(&checked, &accept, multiple)?;
                let staged = stage(&root, &checked).await?;
                page.chrome
                    .call(
                        Some(&page.session),
                        "DOM.setFileInputFiles",
                        json!({ "files": staged.paths(), "objectId": object }),
                    )
                    .await
                    .map_err(tool)?;
                (staged, "input")
            }
            Target::Trigger(r) => (
                self.through_chooser(&page, r, &checked, &root).await?,
                "chooser",
            ),
        };
        page.settle().await;
        self.stop_on_challenge(&page).await?;
        let mut out = self.done(&page, signed, workspace).await?;
        out.output["upload"] = json!({
            "via": used,
            "files": staged.files.iter().map(|f| json!({
                "name": f.name, "bytes": f.bytes, "sha256": f.sha256,
            })).collect::<Vec<_>>(),
        });
        Ok(out)
    }

    /// Where the files go: the input `ref` is, the single file input of the page, or the
    /// element to press to open a chooser.
    async fn file_target(&self, page: &Page, input: &Value, via: &str) -> Result<Target> {
        if !input["ref"].is_null() {
            let r = element_ref(UPLOAD, input)?;
            let is_input = page.is_file_input(r).await.map_err(tool)?;
            if via == "input" && !is_input {
                return Err(tool(format!("[{r}] is not a file input")));
            }
            if is_input && via != "chooser" {
                return page.input_target(r).await;
            }
            return Ok(Target::Trigger(r));
        }
        if via == "chooser" {
            return Err(AdapterError::bad_input(
                UPLOAD,
                "`via: chooser` needs the `ref` of the element that opens the chooser",
            ));
        }
        let listed = page.eval(FILE_INPUTS_JS).await.map_err(tool)?;
        let inputs = listed.as_array().cloned().unwrap_or_default();
        match inputs.as_slice() {
            [one] => Ok(page
                .input_target(one["ref"].as_u64().unwrap_or(0))
                .await?),
            [] => Err(tool(
                "this page has no file input; press the element that opens the file chooser and give its `ref`".into(),
            )),
            many => Err(tool(format!(
                "this page has {} file inputs; give the `ref` of one: {}",
                many.len(),
                many.iter()
                    .map(|i| format!(
                        "[{}] \"{}\"{}",
                        i["ref"],
                        i["name"].as_str().unwrap_or(""),
                        if i["accept"].as_str().unwrap_or("").is_empty() {
                            String::new()
                        } else {
                            format!(" accepts {}", i["accept"].as_str().unwrap_or(""))
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// Press element `r`, take the file chooser it opens without showing it, and fill it.
    async fn through_chooser(
        &self,
        page: &Page,
        r: u64,
        files: &[upload::Checked],
        root: &Path,
    ) -> Result<upload::Staged> {
        let call = |method: &'static str, params: Value| {
            let chrome = page.chrome.clone();
            let session = page.session.clone();
            async move { chrome.call(Some(&session), method, params).await }
        };
        page.chrome
            .forget_events(&page.session, "Page.fileChooserOpened");
        call(
            "Page.setInterceptFileChooserDialog",
            json!({ "enabled": true }),
        )
        .await
        .map_err(tool)?;
        let opened = async {
            if !page.press(r).await? {
                return Err(format!("no element [{r}] on this page; browser.read lists them"));
            }
            page.chrome
                .next_event(&page.session, "Page.fileChooserOpened", CHOOSER_WAIT)
                .await
                .map_err(|_| {
                    format!("pressing [{r}] did not open a file chooser; it may not be the upload button")
                })
        }
        .await;
        let ended = call(
            "Page.setInterceptFileChooserDialog",
            json!({ "enabled": false }),
        )
        .await;
        let opened = opened.map_err(tool)?;
        ended.map_err(tool)?;
        let node = opened["backendNodeId"]
            .as_i64()
            .ok_or_else(|| tool("the file chooser named no input".into()))?;
        let multiple = opened["mode"].as_str() == Some("selectMultiple");
        let accept = page.node_accept(node).await.map_err(tool)?;
        refuse_files(files, &accept, multiple)?;
        let staged = stage(root, files).await?;
        call(
            "DOM.setFileInputFiles",
            json!({ "files": staged.paths(), "backendNodeId": node }),
        )
        .await
        .map_err(tool)?;
        Ok(staged)
    }

    async fn act(
        &self,
        action: &str,
        input: &Value,
        workspace: Option<&Path>,
    ) -> Result<ActionOutput> {
        let signed = self.svc.kind_of(&self.owner).await.is_signed();
        let page = self.svc.current(&self.owner).await.map_err(tool)?;
        match action {
            READ => {}
            BACK => {
                page.eval("history.back()").await.map_err(tool)?;
                page.settle().await;
            }
            CLICK => {
                let r = element_ref(action, input)?;
                if page.is_file_input(r).await.map_err(tool)? {
                    return Err(tool(format!(
                        "[{r}] is a file input: use browser.upload with `files`, not a click"
                    )));
                }
                self.pace(&page, Effect::Action).await?;
                let (x, y) = page.spot(r).await.map_err(tool)?.ok_or_else(|| {
                    tool(format!(
                        "no element [{r}] on this page; browser.read lists them"
                    ))
                })?;
                page.click(x, y).await.map_err(tool)?;
                page.settle().await;
                self.stop_on_challenge(&page).await?;
            }
            TYPE => {
                let r = element_ref(action, input)?;
                let text = input["text"].as_str().unwrap_or("");
                let submit = input["submit"].as_bool().unwrap_or(false);
                if page.is_password_field(r).await.map_err(tool)? {
                    let how = match self.svc.logins.get() {
                        Some(_) => "browser.sign_in fills one the person keeps in the Vault",
                        None => "The person signs in",
                    };
                    return Err(tool(format!(
                        "[{r}] is a password field: ARK does not type passwords you give. {how}"
                    )));
                }
                if submit {
                    self.pace(&page, Effect::Send).await?;
                }
                let found = page
                    .eval(&format!(
                        "(() => {{ const el = document.querySelector('[data-ark-ref=\"{r}\"]'); if (!el) return false; el.scrollIntoView({{block: 'center'}}); el.focus(); if (el.select) el.select(); else if (el.isContentEditable) document.execCommand('selectAll'); return true; }})()"
                    ))
                    .await
                    .map_err(tool)?;
                if found != json!(true) {
                    return Err(tool(format!(
                        "no element [{r}] on this page; browser.read lists them"
                    )));
                }
                page.chrome
                    .call(
                        Some(&page.session),
                        "Input.insertText",
                        json!({ "text": text }),
                    )
                    .await
                    .map_err(tool)?;
                if submit {
                    page.key_enter().await.map_err(tool)?;
                    page.settle().await;
                }
                self.stop_on_challenge(&page).await?;
            }
            other => return Err(AdapterError::UnknownAction(other.into())),
        }
        self.done(&page, signed, workspace).await
    }
}

#[async_trait]
impl Adapter for Browser {
    fn name(&self) -> &str {
        "browser"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        let el = |d: &str| json!({ "type": "integer", "description": d });
        let (group, fields) = sign_in::GRANT;
        let sign_in = self.svc.logins.get().map(|_| {
            ActionDescriptor::new(SIGN_IN, "sign in on the open page with a login the person keeps in ARK's Vault, for that exact site. ARK types it; you give no user or password and never see one. Open the sign-in page first", RiskTier::Mutate)
                .volatile()
                .asks_first()
                .grant_per(group, &fields)
                .with_input_schema(json!({
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "the browser account whose page to sign in; default: the page you are on" },
                        "item": { "type": "string", "description": "which login, by name or user, when the site has several" }
                    }
                }))
        });
        let mut all = vec![
            ActionDescriptor::new(
                OPEN,
                if self.svc.local_pages.get().is_some() {
                    "open a page in a browser and see its text and the elements you can act on, each with a number. Public pages, and pages on this computer that a process of this project serves (process.start)"
                } else {
                    "open a page in a browser and see its text and the elements you can act on, each with a number"
                },
                RiskTier::Observe,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object", "required": ["url"],
                "properties": {
                    "url": { "type": "string" },
                    "signed_in": { "type": "boolean", "description": "use the person's signed-in browser. Set it for what is in an account of theirs (their Gmail, Slack, WhatsApp), without asking which way to go; at its sign-in page, ask them to sign in there, then go on. Leave it out for any other page: a fresh browser, signed in nowhere" },
                    "account": { "type": "string", "description": "an account's name, such as ig:redagro.ar: its own signed-in browser, one agent at a time, paced; it stops and tells the person at a sign-in, a check or a block" }
                }
            })),
            ActionDescriptor::new(READ, "see the current page again", RiskTier::Observe).volatile(),
            ActionDescriptor::new(BACK, "go back one page", RiskTier::Observe).volatile(),
            ActionDescriptor::new(
                SCREENSHOT,
                "see the current page as a picture: what the ARK browser view draws now (the visible area only). What is on screen, including a signed-in page, goes to the model provider, like the page text does",
                RiskTier::Observe,
            )
            .volatile(),
            ActionDescriptor::new(CLICK, "click an element of the current page, by its number", RiskTier::Mutate)
                .volatile()
                .with_input_schema(json!({
                    "type": "object", "required": ["ref"],
                    "properties": { "ref": el("the element's number from the page's list") }
                })),
            ActionDescriptor::new(TYPE, "type into a field of the current page, by its number; submit presses Enter", RiskTier::Mutate)
                .volatile()
                .with_input_schema(json!({
                    "type": "object", "required": ["ref", "text"],
                    "properties": {
                        "ref": el("the field's number from the page's list"),
                        "text": { "type": "string", "description": "replaces what the field holds" },
                        "submit": { "type": "boolean" }
                    }
                })),
            ActionDescriptor::new(UPLOAD, "give files of the project (pictures, videos, PDFs) to the current page: into its file input, or into the chooser a button opens. A file role in the page's list is a file input", RiskTier::Mutate)
                .volatile()
                .with_input_schema(json!({
                    "type": "object", "required": ["files"],
                    "properties": {
                        "ref": el("the file input's number, or the button that opens the file chooser; omit when the page has one file input"),
                        "files": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 10, "description": "paths relative to the project folder" },
                        "via": { "type": "string", "enum": ["auto", "input", "chooser"], "description": "default auto" }
                    }
                })),
            ActionDescriptor::new(WAIT, "wait before the next action on an account: its next gap, or `seconds` (1 to 900). The runtime also waits by itself before a change. Not for a command: `process.list` with its id and `wait` answers when it ends", RiskTier::Observe)
                .volatile()
                .waits()
                .with_input_schema(json!({
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "default: the account this chat is on" },
                        "seconds": { "type": "number" }
                    }
                })),
        ];
        all.extend(sign_in);
        // One page: a picture taken while it was still opening never got an answer.
        all.into_iter().map(ActionDescriptor::in_turn).collect()
    }

    async fn prepare(
        &self,
        action: &str,
        input: Value,
    ) -> std::result::Result<Option<ark_tools::Prepared>, String> {
        if action != SIGN_IN {
            return Ok(None);
        }
        match self.prepare_sign_in(&input).await {
            Ok(prepared) => Ok(Some(prepared)),
            Err(why) if self.svc.typed.in_text(&why) => Err(typed::HIDDEN.into()),
            Err(why) => Err(why),
        }
    }

    async fn run(&self, action: &str, input: Value, ctx: &RunCtx<'_>) -> Result<ActionOutput> {
        let workspace = ctx.workspace.as_deref();
        if !matches!(action, WAIT | OPEN) {
            if let Some(answer) = self.not_ready().await {
                return answer;
            }
        }
        let out = match action {
            OPEN => self.open(&input, workspace).await,
            SCREENSHOT => self.screenshot(workspace).await,
            UPLOAD => self.upload(&input, workspace).await,
            WAIT => self.wait(&input).await,
            READ | BACK | CLICK | TYPE => self.act(action, &input, workspace).await,
            SIGN_IN => self.sign_in(&input).await,
            other => Err(AdapterError::UnknownAction(other.into())),
        };
        self.without_passwords(out)
    }
}

/// This computer by its host alone: `localhost` (and its subdomains), loopback, unspecified.
fn this_computer(url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    let bare = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => bare == "localhost" || bare.ends_with(".localhost"),
    }
}

/// Why `url` is an address on this computer or a private network, judged by its host alone (no
/// DNS): private, loopback, link-local and shared addresses, `localhost`, names without a dot
/// and `.local`. `None` for anything else, and for what is not http or https (`about:`,
/// `data:`, an error page).
fn private_by_host(url: &reqwest::Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if let Some(why) = ark_tools::web::local_host(url) {
        return Some(why);
    }
    let host = url.host_str()?;
    // An address by number was judged above; only names go on.
    if host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    (!name.contains('.') || name.ends_with(".local"))
        .then(|| format!("refused: {name} is this machine or a private network"))
}

/// The evidence card of a page: where it is, its first elements, the start of its text.
pub fn distill(action: &str, out: &Value) -> Option<(String, Vec<String>)> {
    if !ACTIONS.contains(&action) {
        return None;
    }
    let s = |k: &str| out[k].as_str().unwrap_or("");
    let elements = out["elements"].as_array()?;
    let mut card = format!(
        "\"{}\" {}{} ({} lines, {} elements)",
        s("title"),
        s("url"),
        if out["signed_in"] == json!(true) {
            " · signed in"
        } else {
            ""
        },
        out["lines"].as_u64().unwrap_or(0),
        elements.len()
    );
    for e in elements.iter().take(CARD_ELEMENTS) {
        let mut line = format!(
            "\n[{}] {} \"{}\"",
            e["ref"],
            e["role"].as_str().unwrap_or(""),
            e["name"].as_str().unwrap_or("")
        );
        if let Some(v) = e["value"].as_str() {
            line.push_str(&format!(" = \"{v}\""));
        }
        if e["role"] == "file" {
            line.push_str(&format!(
                " (accepts {}{})",
                e["accept"]
                    .as_str()
                    .filter(|a| !a.is_empty())
                    .unwrap_or("anything"),
                if e["multiple"] == json!(true) {
                    ", several"
                } else {
                    ""
                }
            ));
        }
        if let Some(c) = e["checked"].as_bool() {
            line.push_str(if c { " (checked)" } else { " (not checked)" });
        }
        card.push_str(&line);
    }
    if elements.len() > CARD_ELEMENTS {
        card.push_str("\n(more elements: get_evidence on this result, path \"elements\")");
    }
    if let Some(files) = out["upload"]["files"].as_array() {
        card.push_str(&format!(
            "\nUploaded via {}:",
            out["upload"]["via"].as_str().unwrap_or("")
        ));
        for f in files {
            card.push_str(&format!(
                "\n  {} ({} bytes) sha256 {}",
                f["name"].as_str().unwrap_or(""),
                f["bytes"],
                f["sha256"].as_str().unwrap_or("")
            ));
        }
    }
    let text = s("text");
    let head: String = text.chars().take(CARD_TEXT).collect();
    if !head.is_empty() {
        card.push_str("\nText:\n");
        card.push_str(&head);
        if text.chars().count() > CARD_TEXT {
            card.push_str("\n(the rest: get_evidence on this result, path \"text\", with `match`)");
        }
    }
    Some((card, vec![s("url").to_string()]))
}

/// The browser as a per-agent tool: each owner drives its own pages.
pub struct Browsers(pub Arc<BrowserService>);

impl ark_runtime::per_agent::PerAgent for Browsers {
    fn listing(&self) -> Arc<dyn Adapter> {
        Arc::new(self.0.for_owner(""))
    }
    fn for_owner(&self, owner: &ark_runtime::per_agent::Owner) -> Arc<dyn Adapter> {
        Arc::new(
            self.0
                .for_owner(owner.name)
                .acting_for(owner.caller.clone()),
        )
    }
    fn distiller(&self) -> Option<ark_runtime::Distiller> {
        Some(Arc::new(distill))
    }
    fn release<'a>(&'a self, owner: &'a str) -> ark_runtime::per_agent::Releasing<'a> {
        Box::pin(async move {
            if let Err(error) = self.0.release(owner).await {
                tracing::warn!(owner, %error, "an owner's browser pages did not close");
            }
        })
    }
}

/// A new, empty profile folder for a fresh browser, after removing the old ones. A new name
/// each time: on Windows a folder the last browser's helpers still hold cannot be emptied
/// yet, and a fresh browser must never start with cookies.
async fn fresh_profile(root: &std::path::Path) -> std::path::PathBuf {
    if let Ok(mut dir) = tokio::fs::read_dir(root).await {
        while let Ok(Some(e)) = dir.next_entry().await {
            if e.file_name().to_string_lossy().starts_with("fresh") {
                let _ = tokio::fs::remove_dir_all(e.path()).await;
            }
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    root.join(format!("fresh-{}-{nanos}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::{private_by_host, surface_image, this_computer, Browser, BrowserService, Kind};
    use ark_core::{Reuse, RiskTier};
    use ark_tools::Adapter;
    use std::time::Duration;

    /// Each action returns the page as it is after it ran, so the harness counts it as a look
    /// and does not ask the agent to check a click it already saw (ADR 0108).
    #[test]
    fn every_action_returns_the_page_it_left_so_it_counts_as_a_look() {
        let dir = tempfile::tempdir().unwrap();
        let browser = Browser {
            svc: BrowserService::new(dir.path()),
            owner: "p/w".into(),
            caller: Default::default(),
        };
        for d in browser.actions() {
            assert!(
                d.risk != RiskTier::Mutate || d.reuse == Reuse::Volatile,
                "{} changes the page and shows it: it must be volatile",
                d.name
            );
        }
    }

    fn url(u: &str) -> reqwest::Url {
        reqwest::Url::parse(u).unwrap()
    }

    #[tokio::test]
    async fn releasing_an_owner_forgets_its_pages_and_gives_back_the_signed_in_browser() {
        let dir = tempfile::tempdir().unwrap();
        let service = BrowserService::new(dir.path());
        {
            let mut st = service.state.lock().await;
            for owner in ["p/w/thread/s-1", "p/w"] {
                st.owners.entry(owner.to_string()).or_default().on = Kind::Signed;
            }
            st.lease = Some(("p/w/thread/s-1".into(), std::time::Instant::now()));
        }
        service.release("p/w/thread/s-1").await.unwrap();
        assert_eq!(service.signed_in_user().await, None);
        let st = service.state.lock().await;
        assert!(!st.owners.contains_key("p/w/thread/s-1"));
        assert!(
            st.owners.contains_key("p/w"),
            "another owner keeps its pages"
        );
    }

    #[tokio::test]
    async fn a_lost_account_lock_fails_the_next_action_on_it() {
        let dir = tempfile::tempdir().unwrap();
        let service = BrowserService::new(dir.path());
        let id = crate::AccountId::parse("ig:a").unwrap();
        service
            .locks
            .take(&id, "ceo", Duration::ZERO)
            .await
            .unwrap();
        let task = tokio::spawn(super::keep_fresh(
            service.locks.clone(),
            service.lost.clone(),
            id.clone(),
            "ceo".into(),
            Duration::from_millis(10),
        ));
        service.locks.release(&id, "ceo");
        task.await.unwrap();
        let error = service.hold("ceo", &id).await.unwrap_err();
        assert!(error.contains("was lost"), "{error}");
        service.unhold("ceo", &id).await;
        service.hold("ceo", &id).await.unwrap();
    }

    #[tokio::test]
    async fn a_value_is_set_only_on_a_page_of_its_host() {
        let dir = tempfile::tempdir().unwrap();
        let service = BrowserService::new(dir.path());
        assert!(service.browser().is_some(), "this test needs a browser");
        let page = service.page("t", &Kind::Fresh).await.unwrap();
        page.eval("document.body.innerHTML = '<input data-ark-step=\"password\">'")
            .await
            .unwrap();
        let refused = page.fill("shop.example.test", "password", "v").await;
        assert!(refused.unwrap_err().contains("the page changed"));
        let held = page.eval("document.querySelector('input').value").await;
        assert_eq!(held.unwrap(), serde_json::json!(""));
    }

    #[tokio::test]
    async fn simultaneous_first_requests_share_one_owned_page() {
        for signed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let service = BrowserService::new(dir.path()).signed_in_headless(true);
            if service.browser().is_none() {
                eprintln!("skipped: no installed Chromium-family browser");
                return;
            }
            let kind = if signed { Kind::Signed } else { Kind::Fresh };
            let (first, second) = tokio::join!(
                service.page("same-owner", &kind),
                service.page("same-owner", &kind),
            );
            let first = first.unwrap();
            let second = second.unwrap();
            if first.target != second.target {
                let retained = dir.keep();
                panic!("same owner received different tabs: {} and {}; signed={signed}; fixture retained at {}", first.target, second.target, retained.display());
            }
            let other = service.page("other-owner", &Kind::Fresh).await.unwrap();
            assert_ne!(
                first.target, other.target,
                "different owners keep separate pages"
            );
        }
    }

    #[test]
    fn an_address_is_private_by_its_host_alone() {
        for private in [
            "http://localhost:3000/",
            "http://localhost.:3000/",
            "http://app.localhost/",
            "http://127.0.0.1:8080/",
            "http://[::1]:8080/",
            "http://[::ffff:127.0.0.1]/",
            "http://10.0.0.1/",
            "http://192.168.1.5/",
            "http://printer.local/",
            "http://router/",
        ] {
            assert!(private_by_host(&url(private)).is_some(), "{private}");
        }
        for public in [
            "https://example.com/",
            "https://example.com./",
            "http://[2606:4700::1111]/",
            "http://1.1.1.1/",
            "about:blank",
            "chrome-error://chromewebdata/",
            "data:text/html,hi",
        ] {
            assert!(private_by_host(&url(public)).is_none(), "{public}");
        }
    }

    #[test]
    fn this_computer_is_localhost_loopback_and_unspecified() {
        for here in [
            "http://localhost:3000/",
            "http://localhost.:3000/",
            "http://foo.localhost/",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://0.0.0.0/",
        ] {
            assert!(this_computer(&url(here)), "{here}");
        }
        for not in [
            "http://192.168.1.5/",
            "http://printer.local/",
            "https://example.com/",
        ] {
            assert!(!this_computer(&url(not)), "{not}");
        }
    }

    #[test]
    fn rendered_frames_have_a_hard_transfer_limit() {
        assert!(surface_image(&"x".repeat(4 * 1024 * 1024)).is_ok());
        assert!(surface_image(&"x".repeat(4 * 1024 * 1024 + 1))
            .unwrap_err()
            .contains("too large"));
    }

    #[tokio::test]
    async fn a_crashed_person_page_stays_ended_until_an_explicit_open() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let svc = BrowserService::new(dir.path()).allow_private(true);
        if svc.browser().is_none() {
            return;
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten().take(3) {
                let mut request = [0; 1024];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 20\r\nconnection: close\r\n\r\n<title>Alive</title>",
                );
            }
        });
        let surface = svc.surface("chat");
        let url = format!("http://{address}/");
        surface.open(&url).await.unwrap();
        surface.snapshot(640, 480).await.unwrap();
        svc.crash_fresh_for_test().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let error = surface.snapshot(640, 480).await.unwrap_err();
        assert!(error.contains("ended"), "{error}");
        surface.open(&url).await.unwrap();
        let crate::Seen::Frame(frame) = surface.snapshot(640, 480).await.unwrap() else {
            panic!("the page is not shown");
        };
        assert_eq!(frame.title, "Alive");
    }
}
