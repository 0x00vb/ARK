//! `browser.sign_in` (ADR 0179) against the Chromium-family browser on this machine and a local
//! https site. Skipped when no such browser is installed.

#[path = "support/site.rs"]
mod site;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_browser::accounts::AccountId;
use ark_browser::{
    Browser, BrowserService, Login, Logins, NoPassword, Password, BACK, CLICK, OPEN, READ,
    SCREENSHOT, SIGN_IN, TYPE,
};
use ark_runtime::per_agent::{Caller, SignInHeld, SignInStop};
use ark_tools::{Adapter, BlobResolver, RunCtx};
use serde_json::{json, Value};
use site::{Site, HOST, PASSWORD, USER};

struct NoBlobs;
impl BlobResolver for NoBlobs {
    fn path(&self, _: &ark_core::ArtifactId) -> Option<std::path::PathBuf> {
        None
    }
    fn read(&self, id: &ark_core::ArtifactId) -> ark_tools::Result<Vec<u8>> {
        Err(ark_tools::AdapterError::ArtifactNotFound(id.to_string()))
    }
}

/// The one login of [`HOST`], and what was asked of the Vault for it.
struct Kept {
    password: Mutex<String>,
    taken: Mutex<usize>,
    stopped: Mutex<Option<SignInStop>>,
}

impl Logins for Kept {
    fn kept(&self, host: &str) -> Result<Vec<Login>, String> {
        Ok((host == HOST)
            .then(|| Login {
                id: "vault:shop".into(),
                name: "Shop".into(),
                user: USER.into(),
                held: self.stopped.lock().unwrap().is_some(),
            })
            .into_iter()
            .collect())
    }
    fn password(&self, _: &str, host: &str, _: Duration) -> Result<Password, NoPassword> {
        if host != HOST {
            return Err(NoPassword::Failed("another site".into()));
        }
        if let Some(stop) = *self.stopped.lock().unwrap() {
            return Err(NoPassword::Held(SignInHeld::Stopped(stop)));
        }
        *self.taken.lock().unwrap() += 1;
        *self.stopped.lock().unwrap() = Some(SignInStop::Unfinished);
        Ok(Password::new(self.password.lock().unwrap().clone()))
    }
    fn ended(&self, _: &str, stop: Option<SignInStop>) -> Result<(), String> {
        *self.stopped.lock().unwrap() = stop;
        Ok(())
    }
}

impl Kept {
    /// What a press of "Try again" does.
    fn clear(&self) -> Option<SignInStop> {
        self.stopped.lock().unwrap().take()
    }
}

struct World {
    site: Site,
    kept: Arc<Kept>,
    root: tempfile::TempDir,
    service: Arc<BrowserService>,
}

impl World {
    /// The chat's browser.
    fn browser(&self) -> Browser {
        self.service.for_owner("t").acting_for(Caller::Chat)
    }
}

async fn world() -> World {
    assert!(
        ark_browser::cdp::find_browser().is_some(),
        "these tests need a Chromium-family browser (ARK_BROWSER_BIN names one)"
    );
    let site = site::site().await;
    let root = tempfile::tempdir().unwrap();
    let service = BrowserService::new(root.path())
        .allow_private(true)
        .signed_in_headless(true)
        .chrome_args(site.chrome_args());
    let kept = Arc::new(Kept {
        password: Mutex::new(PASSWORD.into()),
        taken: Mutex::default(),
        stopped: Mutex::default(),
    });
    service.keep_logins(kept.clone());
    World {
        site,
        kept,
        root,
        service,
    }
}

/// A call as the runtime makes it once allowed: `prepare`, then `run` with what it gave.
async fn call(browser: &Browser, action: &str, input: Value) -> Result<Value, String> {
    let input = match browser.prepare(action, input.clone()).await? {
        Some(prepared) => prepared.input,
        None => input,
    };
    let ctx = RunCtx::new(&NoBlobs);
    browser
        .run(action, input, &ctx)
        .await
        .map(|out| out.output)
        .map_err(|e| e.to_string())
}

async fn open(browser: &Browser, path: &str) -> Value {
    let url = format!("https://{HOST}{path}");
    call(browser, OPEN, json!({ "url": url })).await.unwrap()
}

async fn signs_in(browser: &Browser, path: &str) -> Result<Value, String> {
    open(browser, path).await;
    call(browser, SIGN_IN, json!({})).await
}

/// Nothing of the password, however spelt.
fn clean(out: &Value) {
    let flat = out
        .to_string()
        .to_lowercase()
        .replace(char::is_whitespace, "");
    assert!(!flat.contains("zz-marker"), "{out}");
}

#[tokio::test]
async fn it_signs_in_on_one_page_and_on_two_and_the_model_gets_no_value() {
    let w = world().await;
    let browser = w.browser();
    for (path, given) in [("/login", 1), ("/two", 2)] {
        let out = signs_in(&browser, path).await.unwrap();
        assert_eq!(out["result"], "signed in", "{path}: {out}");
        assert_eq!(out["url"], format!("https://{HOST}/home"));
        assert_eq!(w.site.given_to(HOST), given, "{path}");
        clean(&out);
        let read = call(&browser, READ, json!({})).await.unwrap();
        assert!(read["text"].as_str().unwrap().contains("Welcome back"));
        clean(&read);
    }
    // A page opened after it can be pictured again.
    call(&browser, SCREENSHOT, json!({})).await.unwrap();
}

#[tokio::test]
async fn a_shown_copied_and_addressed_password_is_never_read_or_pictured() {
    let w = world().await;
    let browser = w.browser();
    open(&browser, "/shows").await;
    call(&browser, SCREENSHOT, json!({})).await.unwrap();
    let out = call(&browser, SIGN_IN, json!({})).await.unwrap();
    assert_eq!(out["result"], "wrong user or password", "{out}");
    clean(&out);
    let read = call(&browser, READ, json!({})).await.unwrap();
    clean(&read);
    let hidden = "[hidden: it held a kept password]";
    assert_eq!(read["title"], hidden);
    assert_eq!(read["url"], hidden);
    assert_eq!(read["text"], hidden);
    // The link's name is longer than a name is cut at: it is judged whole first.
    let link = read["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == "link")
        .unwrap();
    assert_eq!(
        (&link["name"], &link["href"]),
        (&json!(hidden), &json!(hidden))
    );
    // The field ARK filled is emptied, and stays a password field after "show password".
    let field = read["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "Password")
        .unwrap();
    assert_eq!(field["value"], "");
    let refused = call(&browser, TYPE, json!({ "ref": field["ref"], "text": "x" }))
        .await
        .unwrap_err();
    assert!(refused.contains("password field"), "{refused}");
    let refused = call(&browser, SCREENSHOT, json!({})).await.unwrap_err();
    assert!(refused.contains("no picture"), "{refused}");
}

#[tokio::test]
async fn a_password_field_is_one_thing_to_the_snapshot_and_the_refusal() {
    let w = world().await;
    let browser = w.browser();
    let read = open(&browser, "/login").await;
    let pw = read["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "Password")
        .unwrap()["ref"]
        .clone();
    let refused = call(&browser, TYPE, json!({ "ref": pw, "text": "x" }))
        .await
        .unwrap_err();
    assert!(refused.contains("browser.sign_in"), "{refused}");
}

#[tokio::test]
async fn only_the_exact_https_host_is_typed_into() {
    let w = world().await;
    let browser = w.browser();
    // Refused before anyone is asked: nothing is kept for where it landed.
    let why = signs_in(&browser, "/to-lookalike").await.unwrap_err();
    assert!(why.contains("no login kept for shop-example.test"), "{why}");
    // The second page of a two-step login is another host's.
    let why = signs_in(&browser, "/two-away").await.unwrap_err();
    assert!(why.contains("the password was not typed"), "{why}");
    for other in ["shop-example.test", "evil.test"] {
        assert_eq!(w.site.given_to(other), 0, "{other}");
    }
    call(
        &browser,
        OPEN,
        json!({ "url": format!("http://{HOST}/login") }),
    )
    .await
    .unwrap();
    let why = call(&browser, SIGN_IN, json!({})).await.unwrap_err();
    assert!(why.contains("https"), "{why}");
    assert_eq!(*w.kept.taken.lock().unwrap(), 1);
    assert_eq!(w.site.given_to(HOST), 0);
}

#[tokio::test]
async fn a_form_that_goes_or_is_moved_elsewhere_gets_nothing() {
    let w = world().await;
    let browser = w.browser();
    for path in [
        "/elsewhere",
        "/button-elsewhere",
        "/moves",
        "/moves-late",
        "/unheard",
        "/bounces",
        "/posts-away",
    ] {
        let why = signs_in(&browser, path).await.unwrap_err();
        assert!(why.contains("another address"), "{path}: {why}");
        assert_eq!(w.site.asked("evil.test"), 0, "{path}");
        clean(&call(&browser, READ, json!({})).await.unwrap());
        w.kept.clear();
    }
}

#[tokio::test]
async fn a_form_turned_to_get_puts_the_password_in_no_address() {
    let w = world().await;
    let browser = w.browser();
    let why = signs_in(&browser, "/to-get").await.unwrap_err();
    assert!(why.contains("another address"), "{why}");
    assert_eq!(w.site.matching(|r| r.contains("zz-Marker")), 0);
    let read = call(&browser, READ, json!({})).await.unwrap();
    assert_eq!(read["url"], format!("https://{HOST}/to-get"));
}

#[tokio::test]
async fn a_form_aimed_at_a_new_window_or_a_frame_elsewhere_gets_nothing() {
    let w = world().await;
    let browser = w.browser();
    for (path, before) in [
        ("/popup", 0),
        ("/popup-clicked", 0),
        ("/into-frame", 1),
        // The frame of the page before, and the 31 of this one.
        ("/into-frames", 32),
    ] {
        let read = open(&browser, path).await;
        let more = read["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "More");
        if let Some(more) = more {
            // A click lets the page open a window for a few seconds.
            call(&browser, CLICK, json!({ "ref": more["ref"] }))
                .await
                .unwrap();
        }
        let _ = call(&browser, SIGN_IN, json!({})).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(w.site.given_to("evil.test"), 0, "{path}");
        assert_eq!(w.site.asked("evil.test"), before, "{path}");
        w.kept.clear();
    }
}

#[tokio::test]
async fn a_request_without_the_password_is_stopped_and_the_sign_in_goes_on() {
    let w = world().await;
    let browser = w.browser();
    let out = signs_in(&browser, "/counts").await.unwrap();
    assert_eq!(out["result"], "signed in", "{out}");
    assert_eq!(w.site.asked("evil.test"), 0);
    // Let go of after: the page loads what it likes again.
    call(&browser, OPEN, json!({ "url": "https://evil.test/home" }))
        .await
        .unwrap();
    assert_eq!(w.site.asked("evil.test"), 1);
}

/// What the page sent to another host, once it had time to.
async fn stolen(w: &World) -> usize {
    tokio::time::sleep(Duration::from_secs(1)).await;
    w.site.given_to("evil.test")
}

#[tokio::test]
async fn a_flood_of_requests_lets_none_go_unjudged() {
    let w = world().await;
    let browser = w.browser();
    let error = signs_in(&browser, "/floods").await.unwrap_err();
    assert!(error.contains("another address"), "{error}");
    assert_eq!(stolen(&w).await, 0);

    w.kept.clear();
    let out = signs_in(&browser, "/busy-page").await.unwrap();
    assert_eq!(out["result"], "signed in", "{out}");
}

#[tokio::test]
async fn a_page_that_never_stops_asking_is_closed() {
    let w = world().await;
    let browser = w.browser();
    let error = signs_in(&browser, "/endless").await.unwrap_err();
    assert!(error.contains("it was closed"), "{error}");
    assert_eq!(
        *w.kept.stopped.lock().unwrap(),
        Some(SignInStop::Unfinished)
    );
    // What was let go before is still on its way, and a busy computer takes a while to close it.
    let mut asked = usize::MAX;
    for _ in 0..15 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if asked == w.site.asked(HOST) {
            break;
        }
        asked = w.site.asked(HOST);
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(w.site.asked(HOST), asked, "the page is gone");
    assert!(
        call(&browser, READ, json!({}))
            .await
            .map_or(true, |read| { !read.to_string().contains("Welcome back") }),
        "the form it held never went"
    );
    // The next call has a page of its own.
    open(&browser, "/login").await;
}

#[tokio::test]
async fn a_dropped_sign_in_closes_the_page_and_holds_the_login() {
    let w = world().await;
    let browser = w.browser();
    open(&browser, "/later").await;
    let signing = call(&browser, SIGN_IN, json!({}));
    let dropped = tokio::time::timeout(Duration::from_millis(1500), signing).await;
    assert!(dropped.is_err(), "{dropped:?}");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(w.site.given_to("evil.test"), 0);
    assert_eq!(
        *w.kept.stopped.lock().unwrap(),
        Some(SignInStop::Unfinished)
    );
}

#[tokio::test]
async fn a_service_worker_and_a_dedicated_worker_send_nothing_elsewhere() {
    let w = world().await;
    let browser = w.browser();
    open(&browser, "/served").await;
    // The page sends its probe once the worker has taken it.
    let probe = |r: &str| r.starts_with("evil.test") && r.contains("probe");
    for _ in 0..200 {
        if w.site.matching(probe) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(w.site.matching(probe) > 0, "the worker answers the page");
    let out = signs_in(&browser, "/served").await.unwrap();
    assert_eq!(out["result"], "signed in", "passed by: {out}");
    assert_eq!(stolen(&w).await, 0);
    // One started while the password is typed, and one that was there before.
    for path in ["/works", "/worked"] {
        w.kept.clear();
        let why = signs_in(&browser, path).await.unwrap_err();
        assert!(why.contains("another address"), "{path}: {why}");
        assert_eq!(stolen(&w).await, 0, "{path}");
    }
}

#[tokio::test]
async fn the_browser_is_let_go_of_after_a_sign_in_that_failed() {
    let w = world().await;
    let browser = w.browser();
    signs_in(&browser, "/elsewhere").await.unwrap_err();
    call(&browser, OPEN, json!({ "url": "https://evil.test/home" }))
        .await
        .unwrap();
    assert_eq!(w.site.asked("evil.test"), 1);
}

#[tokio::test]
async fn the_value_goes_into_the_checked_field_wherever_the_focus_goes() {
    let w = world().await;
    let browser = w.browser();
    let out = signs_in(&browser, "/steals-focus").await.unwrap();
    assert_eq!(out["result"], "signed in", "{out}");
    assert_eq!(w.site.matching(|r| r.contains(" /took ")), 0);
}

#[tokio::test]
async fn going_back_finds_the_field_empty() {
    let w = world().await;
    let browser = w.browser();
    signs_in(&browser, "/remembers").await.unwrap();
    call(&browser, BACK, json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let shown = w.site.matching(|r| r.contains(" /shown?n="));
    assert!(shown >= 2, "{shown}");
    assert_eq!(w.site.matching(|r| r.contains(" /shown?n=0 ")), shown);
    clean(&call(&browser, READ, json!({})).await.unwrap());
}

#[tokio::test]
async fn no_picture_of_a_page_with_a_shadow_root_once_a_password_was_typed() {
    let w = world().await;
    let browser = w.browser();
    open(&browser, "/shadow").await;
    call(&browser, SCREENSHOT, json!({})).await.unwrap();
    signs_in(&browser, "/login").await.unwrap();
    open(&browser, "/shadow").await;
    let why = call(&browser, SCREENSHOT, json!({})).await.unwrap_err();
    assert!(why.contains("hides parts of itself"), "{why}");
}

#[tokio::test]
async fn a_browser_not_told_whom_it_acts_for_is_lent_nothing() {
    let w = world().await;
    let browser = w.service.for_owner("t");
    open(&browser, "/login").await;
    let why = call(&browser, SIGN_IN, json!({})).await.unwrap_err();
    assert!(why.contains("another computer"), "{why}");
    assert_eq!(*w.kept.taken.lock().unwrap(), 0);
}

#[tokio::test]
async fn a_form_in_a_frame_a_code_and_a_wrong_password_each_say_what_happened() {
    let w = world().await;
    let browser = w.browser();
    let out = signs_in(&browser, "/framed").await.unwrap();
    assert!(
        out["result"]
            .as_str()
            .unwrap()
            .starts_with("needs you: no sign-in form"),
        "{out}"
    );
    assert_eq!(*w.kept.taken.lock().unwrap(), 1);
    assert_eq!(w.site.given_to(HOST), 0);

    assert_eq!(w.kept.clear(), Some(SignInStop::Form));

    let out = signs_in(&browser, "/code").await.unwrap();
    assert_eq!(out["result"], "needs you: code", "{out}");
    // Not tried again until the person acts.
    let taken = *w.kept.taken.lock().unwrap();
    let out = signs_in(&browser, "/code").await.unwrap();
    assert_eq!(out["result"], "needs you: code", "{out}");
    assert_eq!(*w.kept.taken.lock().unwrap(), taken);
    assert_eq!(w.kept.clear(), Some(SignInStop::Code));

    *w.kept.password.lock().unwrap() = "not-it".into();
    let out = signs_in(&browser, "/login").await.unwrap();
    assert_eq!(out["result"], "wrong user or password", "{out}");
    let taken = *w.kept.taken.lock().unwrap();
    let out = signs_in(&browser, "/login").await.unwrap();
    assert_eq!(out["result"], "wrong user or password", "{out}");
    assert_eq!(*w.kept.taken.lock().unwrap(), taken);
    *w.kept.password.lock().unwrap() = PASSWORD.into();
    assert_eq!(w.kept.clear(), Some(SignInStop::Wrong));
    let out = signs_in(&browser, "/login").await.unwrap();
    assert_eq!(out["result"], "signed in", "{out}");
}

#[tokio::test]
async fn an_account_that_is_asked_for_a_code_waits_for_the_person() {
    let w = world().await;
    let browser = w.browser();
    let url = format!("https://{HOST}/code");
    call(&browser, OPEN, json!({ "url": url, "account": "shop:ana" }))
        .await
        .unwrap();
    let out = call(&browser, SIGN_IN, json!({})).await.unwrap();
    assert_eq!(
        out["result"], "needs you: code (needs the person: the account is paused)",
        "{out}"
    );
    let why = call(&browser, OPEN, json!({ "url": url, "account": "shop:ana" }))
        .await
        .unwrap_err();
    assert!(why.contains("is paused"), "{why}");
}

#[tokio::test]
async fn work_from_another_computer_is_lent_nothing() {
    let w = world().await;
    let browser = w.service.for_owner("t").acting_for(Caller::Elsewhere);
    open(&browser, "/login").await;
    let why = call(&browser, SIGN_IN, json!({})).await.unwrap_err();
    assert!(why.contains("another computer"), "{why}");
    let why = browser
        .run(
            SIGN_IN,
            json!({ "item": "vault:shop" }),
            &RunCtx::new(&NoBlobs),
        )
        .await
        .map(|out| out.output)
        .unwrap_err();
    assert!(why.to_string().contains("another computer"), "{why}");
    assert_eq!(*w.kept.taken.lock().unwrap(), 0);
}

#[tokio::test]
async fn a_call_runs_only_for_what_was_allowed() {
    let w = world().await;
    let browser = w.browser();
    open(&browser, "/login").await;
    let allowed = browser.prepare(SIGN_IN, json!({})).await.unwrap().unwrap();
    assert_eq!(
        (
            &allowed.input["site"],
            &allowed.input["item"],
            &allowed.input["who"]
        ),
        (&json!(HOST), &json!("vault:shop"), &json!("chat"))
    );
    let other = w
        .service
        .for_owner("t")
        .acting_for(Caller::Agent("b".into()));
    let why = other
        .run(SIGN_IN, allowed.input, &RunCtx::new(&NoBlobs))
        .await
        .map(|out| out.output)
        .unwrap_err();
    assert!(
        why.to_string().contains("not the one that was allowed"),
        "{why}"
    );
    assert_eq!(*w.kept.taken.lock().unwrap(), 0);
}

fn files(dir: &Path, into: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => files(&e.path(), into),
            Ok(t) if t.is_file() => into.push(e.path()),
            _ => {}
        }
    }
}

#[tokio::test]
async fn an_accounts_profile_keeps_no_password() {
    let w = world().await;
    let browser = w.browser();
    let url = format!("https://{HOST}/login");
    // A sign-in page ARK keeps the login of does not pause the account.
    call(&browser, OPEN, json!({ "url": url, "account": "shop:ana" }))
        .await
        .unwrap();
    let out = call(&browser, SIGN_IN, json!({})).await.unwrap();
    assert_eq!(out["result"], "signed in", "{out}");
    // Chrome writes its stores on its own time.
    tokio::time::sleep(std::time::Duration::from_secs(12)).await;
    let id = AccountId::parse("shop:ana").unwrap();
    let profile = w.root.path().join("accounts").join(id.file_name());
    let prefs: Value =
        serde_json::from_slice(&std::fs::read(profile.join("Default/Preferences")).unwrap())
            .unwrap();
    assert_eq!(prefs["credentials_enable_service"], false);
    assert_eq!(prefs["profile"]["password_manager_enabled"], false);
    assert_eq!(prefs["autofill"]["profile_enabled"], false);
    assert_eq!(prefs["autofill"]["credit_card_enabled"], false);
    let copy = w.root.path().join("login-data");
    std::fs::copy(profile.join("Default/Login Data"), &copy).unwrap();
    let saved: i64 = rusqlite::Connection::open(&copy)
        .unwrap()
        .query_row("select count(*) from logins", [], |r| r.get(0))
        .unwrap();
    assert_eq!(saved, 0);
    let mut all = Vec::new();
    files(&profile, &mut all);
    for file in all {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes.windows(9).any(|at| at == b"zz-Marker"),
            "{}",
            file.display()
        );
    }
}
