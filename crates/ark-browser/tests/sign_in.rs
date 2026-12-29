//! `browser.sign_in` (ADR 0179) against the Chromium-family browser on this machine and a local
//! https site. Skipped when no such browser is installed.

#[path = "support/site.rs"]
mod site;

use std::path::Path;
use std::sync::{Arc, Mutex};

use ark_browser::accounts::AccountId;
use ark_browser::{
    Browser, BrowserService, Login, Logins, Password, OPEN, READ, SCREENSHOT, SIGN_IN, TYPE,
};
use ark_runtime::per_agent::Caller;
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

/// The one login of [`HOST`]; `changed` is when its password was given.
struct Kept {
    password: Mutex<String>,
    changed: Mutex<u64>,
    taken: Mutex<usize>,
}

impl Logins for Kept {
    fn kept(&self, host: &str) -> Result<Vec<Login>, String> {
        Ok((host == HOST)
            .then(|| Login {
                id: "vault:shop".into(),
                name: "Shop".into(),
                user: USER.into(),
                changed_ms: *self.changed.lock().unwrap(),
            })
            .into_iter()
            .collect())
    }
    fn password(&self, _: &str, host: &str) -> Result<Password, String> {
        if host != HOST {
            return Err("another site".into());
        }
        *self.taken.lock().unwrap() += 1;
        Ok(Password::new(self.password.lock().unwrap().clone()))
    }
}

struct World {
    site: Site,
    kept: Arc<Kept>,
    root: tempfile::TempDir,
    service: Arc<BrowserService>,
}

async fn world() -> Option<World> {
    if ark_browser::cdp::find_browser().is_none() {
        eprintln!("skipped: no Chromium-family browser here");
        return None;
    }
    let site = site::site().await;
    let root = tempfile::tempdir().unwrap();
    let service = BrowserService::new(root.path())
        .allow_private(true)
        .signed_in_headless(true)
        .chrome_args(site.chrome_args());
    let kept = Arc::new(Kept {
        password: Mutex::new(PASSWORD.into()),
        changed: Mutex::new(1),
        taken: Mutex::default(),
    });
    service.keep_logins(kept.clone());
    Some(World {
        site,
        kept,
        root,
        service,
    })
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
    for path in ["/elsewhere", "/button-elsewhere", "/moves", "/moves-late"] {
        let why = signs_in(&browser, path).await.unwrap_err();
        assert!(why.contains("the page changed"), "{path}: {why}");
        assert_eq!(w.site.given_to("evil.test"), 0, "{path}");
        assert_eq!(w.site.given_to(HOST), 0, "{path}");
        clean(&call(&browser, READ, json!({})).await.unwrap());
    }
}

#[tokio::test]
async fn a_form_in_a_frame_a_code_and_a_wrong_password_each_say_what_happened() {
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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

    let out = signs_in(&browser, "/code").await.unwrap();
    assert_eq!(out["result"], "needs you: code", "{out}");

    *w.kept.password.lock().unwrap() = "not-it".into();
    let out = signs_in(&browser, "/login").await.unwrap();
    assert_eq!(out["result"], "wrong user or password", "{out}");
    // Not tried again until the person gives a new one.
    let taken = *w.kept.taken.lock().unwrap();
    let out = signs_in(&browser, "/login").await.unwrap();
    assert_eq!(out["result"], "wrong user or password", "{out}");
    assert_eq!(*w.kept.taken.lock().unwrap(), taken);
    *w.kept.password.lock().unwrap() = PASSWORD.into();
    *w.kept.changed.lock().unwrap() = 2;
    let out = signs_in(&browser, "/login").await.unwrap();
    assert_eq!(out["result"], "signed in", "{out}");
}

#[tokio::test]
async fn an_account_that_is_asked_for_a_code_waits_for_the_person() {
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
    let Some(w) = world().await else { return };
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
    let Some(w) = world().await else { return };
    let browser = w.service.for_owner("t");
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
