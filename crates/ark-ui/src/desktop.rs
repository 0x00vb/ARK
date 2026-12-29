//! The native window (Tauri). The consumer's binary supplies its `tauri::Context` (window
//! size, title bar, icons); ark-ui adds the page, its IPC commands and the event channel.
//!
//! - `ark_call(method, params)` forwards to [`Host::call`].
//! - `ark_subscribe(channel)` streams host events to the window.
//! - `ark_pick_folder(title)` asks with the system's folder picker (`ark.pickFolder`).
//! - `ark_open_link(url)` opens an http(s) link in the person's browser: the window opens no
//!   windows of its own.
//!
//! The page is served through the app's own asset origin, so Tauri treats it as a local page.
//! Files in the consumer's `frontendDist` stay reachable as a fallback.
//!
//! The window can open a runtime elsewhere in place of its own page
//! ([`visit`](crate::remote::visit), ADR 0029). That page talks to its runtime over HTTP; the
//! commands above answer only the app's own page, and the event channel stops when the window
//! leaves it. The page elsewhere comes back by loading [`OWN_PAGE`], which the window catches.
//!
//! The Browser panel shows its page in a webview of its own placed over the panel
//! (`ark_browser_*`, ADR 0044), so pages that refuse to be framed still show. That view is a
//! page elsewhere: it gets no IPC and never loads the app's own page.
//!
//! A question that waits while the window is not in front shows a system notification. With
//! [`ArkUi::keep_running`](crate::ArkUi::keep_running), closing the window hides it: the app
//! stays in the menu bar (the tray elsewhere) with Open and Quit, and the Dock icon opens it.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent};
use tauri::{
    Emitter as _, LogicalPosition, LogicalSize, Manager, PhysicalPosition, PhysicalSize, RunEvent,
    WebviewUrl, WindowEvent, Wry,
};
use tauri_plugin_notification::NotificationExt;

use crate::assets::Assets;
use crate::host::Host;

struct UiAssets {
    ark: Arc<Assets>,
    fallback: Box<dyn tauri::Assets<Wry>>,
}

impl tauri::Assets<Wry> for UiAssets {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        match self.ark.get(key.as_ref()) {
            Some((b, _)) => Some(b),
            None => self.fallback.get(key),
        }
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        let ours: Vec<(Cow<'_, str>, Cow<'_, [u8]>)> = self
            .ark
            .paths()
            .into_iter()
            .filter_map(|p| {
                let (b, _) = self.ark.get(&p)?;
                Some((Cow::Owned(format!("/{p}")), b))
            })
            .collect();
        Box::new(ours.into_iter().chain(self.fallback.iter()))
    }
    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

pub(crate) struct State(pub(crate) Arc<Host>);

/// The window (and its own page's webview).
const MAIN: &str = "main";
/// The Browser panel's webview, added to the window over the panel.
const BROWSER: &str = "ark-browser";
const COMPUTER_TARGET: &str = "ark-computer-target";
const COMPUTER_CONTROL: &str = "ark-computer-control";
/// The Browser's cookies and storage, apart from the app's own page (macOS 14 and later; before,
/// the system's default store).
const BROWSER_STORE: [u8; 16] = *b"ark-browser-view";

/// Changes each time the window's page loads again: a Browser view being created for the page
/// before is closed as soon as it exists.
static PAGE_LOADS: AtomicU64 = AtomicU64::new(0);
/// When the Browser last sent a download to the person's browser (ms since the epoch): at most
/// one every few seconds, so a page cannot open tab after tab.
static LAST_DOWNLOAD: AtomicU64 = AtomicU64::new(0);
static REDUCE_COMPUTER_MOTION: AtomicBool = AtomicBool::new(false);

/// Where the Browser panel's events go: the page that last showed it.
#[derive(Default)]
struct BrowserEvents(Mutex<std::collections::HashMap<String, tauri::ipc::Channel<Value>>>);

/// The running app, once its window exists.
pub(crate) static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
/// The address of the window's own page, from the first time it is seen there.
static HOME: OnceLock<tauri::Url> = OnceLock::new();
/// Changes each time the window leaves its own page: event channels opened before stop.
pub(crate) static VISITS: AtomicU64 = AtomicU64::new(0);
/// What a page elsewhere loads to bring the window back to its own page (`ark.openLocal()`).
/// Never fetched: `.invalid` does not resolve, and the window catches it first.
pub(crate) const OWN_PAGE: &str = "https://ark-local.invalid/";
/// A page at any runtime uses this navigation to ask its native shell to restore the full
/// presentation. It is caught before loading and does not expose native IPC to remote pages.
pub const OPEN_FULL_PAGE: &str = "https://ark-window.invalid/open";

#[derive(Clone, Copy)]
struct NormalFrame {
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

struct AmbientWindow {
    enabled: bool,
    compact: AtomicBool,
    normal: Mutex<Option<NormalFrame>>,
    minimum: Option<LogicalSize<f64>>,
}

impl AmbientWindow {
    fn new(enabled: bool, minimum: Option<LogicalSize<f64>>) -> Self {
        Self {
            enabled,
            compact: AtomicBool::new(false),
            normal: Mutex::new(None),
            minimum,
        }
    }
}

fn ambient_script(compact: bool) -> String {
    format!(
        "document.querySelector('.app')?.setAttribute('data-ambient','{}');window.dispatchEvent(new CustomEvent('ark:ambient',{{detail:{{active:{compact}}}}}));",
        if compact { "true" } else { "false" }
    )
}

fn apply_ambient_page(app: &tauri::AppHandle) {
    let compact = app.state::<AmbientWindow>().compact.load(Ordering::SeqCst);
    if let Some(webview) = main_webview(app) {
        let _ = webview.eval(ambient_script(compact));
    }
}

fn remember_ambient_context(app: &tauri::AppHandle) -> Result<(), String> {
    let Some(webview) = main_webview(app) else {
        return Ok(());
    };
    if !webview.url().is_ok_and(|url| own_page(&url)) {
        return Ok(());
    }
    let Some(state) = app.try_state::<State>() else {
        return Ok(());
    };
    state.0.remember_front_app().map(|_| ())
}

fn finish_ambient_presentation<T, E>(
    sample: Option<Result<(), String>>,
    show_and_focus: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    if let Some(Err(error)) = sample {
        tracing::warn!(%error, "ARK could not read the foreground app for compact chat");
    }
    show_and_focus()
}

fn atomic_window_transition<E>(
    apply: impl FnOnce() -> Result<(), E>,
    rollback: impl FnOnce(),
    commit: impl FnOnce(),
) -> Result<(), E> {
    match apply() {
        Ok(()) => {
            commit();
            Ok(())
        }
        Err(error) => {
            rollback();
            Err(error)
        }
    }
}

fn present(app: &tauri::AppHandle, compact: bool) -> tauri::Result<()> {
    let state = app.state::<AmbientWindow>();
    if compact && !state.enabled {
        return Ok(());
    }
    let Some(window) = main_window(app) else {
        return Ok(());
    };
    let ambient_sample = if compact {
        // Sample before this window takes focus. The Host refuses while the chat is held on
        // another runtime, and a remote page has no access to the local Host.
        Some(remember_ambient_context(app))
    } else {
        None
    };
    if compact == state.compact.load(Ordering::SeqCst) {
        return finish_ambient_presentation(ambient_sample, || {
            let _ = window.unminimize();
            window.show()?;
            window.set_focus()?;
            Ok(())
        });
    }
    if compact {
        let frame = NormalFrame {
            position: window.outer_position()?,
            size: window.outer_size()?,
        };
        *state.normal.lock().unwrap() = Some(frame);
        atomic_window_transition(
            || {
                window.set_min_size(Some(LogicalSize::new(360.0, 480.0)))?;
                window.set_size(LogicalSize::new(420.0, 640.0))?;
                if let Some(monitor) = window.current_monitor()? {
                    let scale = monitor.scale_factor();
                    let size = window.outer_size()?;
                    let right = monitor.position().x + monitor.size().width as i32;
                    let x = right - size.width as i32 - (24.0 * scale) as i32;
                    let y = monitor.position().y + (36.0 * scale) as i32;
                    window.set_position(PhysicalPosition::new(x, y))?;
                }
                Ok::<(), tauri::Error>(())
            },
            || {
                let _ = window.set_min_size(state.minimum);
                let _ = window.set_size(frame.size);
                let _ = window.set_position(frame.position);
                *state.normal.lock().unwrap() = None;
            },
            || {},
        )?;
    } else {
        let compact_frame = NormalFrame {
            position: window.outer_position()?,
            size: window.outer_size()?,
        };
        let frame = *state.normal.lock().unwrap();
        atomic_window_transition(
            || {
                window.set_min_size(state.minimum)?;
                if let Some(frame) = frame {
                    window.set_size(frame.size)?;
                    window.set_position(frame.position)?;
                }
                Ok::<(), tauri::Error>(())
            },
            || {
                let _ = window.set_min_size(Some(LogicalSize::new(360.0, 480.0)));
                let _ = window.set_size(compact_frame.size);
                let _ = window.set_position(compact_frame.position);
            },
            || *state.normal.lock().unwrap() = None,
        )?;
    }
    state.compact.store(compact, Ordering::SeqCst);
    apply_ambient_page(app);
    finish_ambient_presentation(ambient_sample, || {
        let _ = window.unminimize();
        window.show()?;
        window.set_focus()?;
        Ok(())
    })
}

/// The app's own page: its asset origin (`tauri:` on macOS and Linux, `http://tauri.localhost`
/// on Windows). Anything else the window shows is a page elsewhere and gets no IPC.
fn own_page(url: &tauri::Url) -> bool {
    url.scheme() == "tauri" || (url.scheme() == "http" && url.host_str() == Some("tauri.localhost"))
}

fn on_own_page(webview: &tauri::Webview) -> bool {
    match webview.url() {
        Ok(u) if own_page(&u) => {
            let _ = HOME.set(u);
            true
        }
        _ => false,
    }
}

fn from_own_page(webview: &tauri::Webview) -> Result<(), String> {
    if on_own_page(webview) {
        Ok(())
    } else {
        Err("only the app's own page can use the window".into())
    }
}

/// The window, found by label: once the Browser's webview is added, the window has two webviews
/// and is no longer a `WebviewWindow`.
pub(crate) fn main_window(app: &tauri::AppHandle) -> Option<tauri::Window> {
    app.get_window(MAIN)
}

/// The window's own page (or the runtime elsewhere it visits).
pub(crate) fn main_webview(app: &tauri::AppHandle) -> Option<tauri::Webview> {
    app.get_webview(MAIN)
}

/// Whether the Browser's webview may load `url`: anything but the app's own page and the
/// schemes that reach the app (its assets, IPC, files). Frames inside a page ask too, so
/// `about:`, `data:` and `blob:` frames stay allowed.
fn browser_may_open(url: &tauri::Url) -> bool {
    const APP_HOSTS: [&str; 5] = [
        "tauri.localhost",
        "ipc.localhost",
        "asset.localhost",
        "ark-local.invalid",
        "ark-window.invalid",
    ];
    if url.as_str() == OWN_PAGE || own_page(url) {
        return false;
    }
    if matches!(url.scheme(), "tauri" | "asset" | "ipc" | "file") {
        return false;
    }
    !url.host_str().is_some_and(|h| APP_HOSTS.contains(&h))
}

/// The addresses of `url` when it names this computer: `localhost` and its subdomains (RFC
/// 6761, never asked of DNS), loopback and the unspecified address. `None` for anything else.
fn this_computer(url: &tauri::Url) -> Option<Vec<std::net::SocketAddr>> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    let port = url.port_or_known_default()?;
    let host = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    let ips: Vec<IpAddr> = if host == "localhost" || host.ends_with(".localhost") {
        vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
    } else {
        match host.parse::<IpAddr>() {
            Ok(ip) if ip.is_loopback() || ip.is_unspecified() => vec![ip],
            _ => return None,
        }
    };
    Some(
        ips.into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect(),
    )
}

/// Whether anything answers at `url`, as far as can be told without loading it. A failed load
/// shows nothing in the view and is not reported, so the panel asks first. On this computer:
/// whether the port takes a connection (nothing is sent). Elsewhere: whether the name is known;
/// nothing is connected, so a proxy never matters. A check that takes too long counts as
/// reached, and the view tries.
async fn reach(url: &tauri::Url) -> bool {
    use tokio::time::{timeout, Duration};
    let wait = Duration::from_secs(2);
    if !matches!(url.scheme(), "http" | "https") {
        return true;
    }
    if let Some(addrs) = this_computer(url) {
        for a in addrs {
            match timeout(wait, tokio::net::TcpStream::connect(a)).await {
                Ok(Ok(_)) | Err(_) => return true,
                Ok(Err(_)) => {}
            }
        }
        return false;
    }
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return true;
    };
    if host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    match timeout(wait, tokio::net::lookup_host((host, port))).await {
        Ok(Ok(mut found)) => found.next().is_some(),
        Ok(Err(_)) => false,
        Err(_) => true,
    }
}

/// The window back on its own page.
pub(crate) fn go_home(webview: &tauri::Webview) {
    if let Some(home) = HOME.get() {
        let _ = webview.navigate(home.clone());
    }
}

/// Catches [`OWN_PAGE`]: from a page elsewhere, the window goes back to its own page. Loaded
/// on the own page (a frame in it), it is only refused.
fn window_plugin() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::<Wry>::new("ark-window")
        .on_navigation(|webview, url| {
            if webview.label() == BROWSER {
                return browser_may_open(url);
            }
            if url.as_str() == OPEN_FULL_PAGE {
                if webview.label() == MAIN {
                    let app = webview.app_handle().clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(error) = present(&app, false) {
                            tracing::warn!(%error, "the full ARK window could not be restored");
                        }
                    });
                }
                return false;
            }
            if url.as_str() != OWN_PAGE {
                return true;
            }
            if webview.label() == MAIN && !on_own_page(webview) {
                let webview = webview.clone();
                // Not from inside the navigation callback.
                tauri::async_runtime::spawn(async move { go_home(&webview) });
            }
            false
        })
        .build()
}

#[tauri::command]
async fn ark_call(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    state: tauri::State<'_, State>,
    method: String,
    mut params: Value,
) -> Result<Value, String> {
    from_own_page(&webview)?;
    if method == "quit" {
        app.exit(0);
        return Ok(Value::Null);
    }
    if method.starts_with("dictation_") && params.is_object() {
        params["_dictation_owner"] = serde_json::json!(format!("window:{}", webview.label()));
    }
    state
        .0
        .call(&method, params)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn ark_subscribe(
    webview: tauri::Webview,
    state: tauri::State<'_, State>,
    channel: tauri::ipc::Channel<Value>,
) -> Result<(), String> {
    from_own_page(&webview)?;
    let mut rx = state.0.subscribe();
    let visit = VISITS.load(Ordering::SeqCst);
    tauri::async_runtime::spawn(async move {
        loop {
            let next = rx.recv().await;
            // The window left this page: this runtime's events are not sent to the next one.
            if VISITS.load(Ordering::SeqCst) != visit {
                break;
            }
            match next {
                Ok(v) => {
                    if channel.send(v).is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = channel.send(serde_json::json!({ "kind": "resync" }));
                }
                Err(_) => break,
            }
        }
    });
    Ok(())
}

/// A web link opens in the person's browser: the window opens no new windows of its own.
#[tauri::command]
async fn ark_open_link(webview: tauri::Webview, url: String) -> Result<(), String> {
    from_own_page(&webview)?;
    let parsed = url::Url::parse(&url).map_err(|error| error.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "only web links open outside ARK, not `{}`",
            parsed.scheme()
        ));
    }
    tokio::task::spawn_blocking(move || ark_os::open::open(parsed.as_str()))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

/// The system's folder picker. `None` when the person dismisses it, or asked from a page
/// elsewhere.
#[tauri::command]
async fn ark_pick_folder(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    title: Option<String>,
) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    from_own_page(&webview).ok()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file();
    if let Some(t) = title {
        dialog = dialog.set_title(t);
    }
    dialog.pick_folder(move |p| {
        let _ = tx.send(p);
    });
    let path = rx.await.ok().flatten()?.into_path().ok()?;
    Some(path.display().to_string())
}

fn browser_label(owner: &str) -> String {
    if owner == MAIN {
        BROWSER.to_string()
    } else {
        format!("{BROWSER}-{owner}")
    }
}

fn browser_event_for(app: &tauri::AppHandle, owner: &str, ev: Value) {
    if let Some(ch) = app.state::<BrowserEvents>().0.lock().unwrap().get(owner) {
        let _ = ch.send(ev);
    }
}

/// The Browser's webview: its loads go to the page; a new window opens in the same view; a
/// download is not saved (the person's browser opens its address instead, at most one every
/// few seconds).
fn browser_builder(
    app: &tauri::AppHandle,
    owner: String,
    url: tauri::Url,
) -> tauri::webview::WebviewBuilder<Wry> {
    let (loads, opens) = (app.clone(), app.clone());
    let label = browser_label(&owner);
    let load_owner = owner.clone();
    let open_label = label.clone();
    tauri::webview::WebviewBuilder::new(label, WebviewUrl::External(url))
        .data_store_identifier(BROWSER_STORE)
        // Clear for its whole life: the panel paints what shows through, its own colour until a
        // page arrives, then white (a page without a background of its own expects white).
        .background_color(tauri::webview::Color(0, 0, 0, 0))
        .on_page_load(move |_, p| {
            let loading = matches!(p.event(), PageLoadEvent::Started);
            browser_event_for(
                &loads,
                &load_owner,
                serde_json::json!({ "url": p.url().as_str(), "loading": loading }),
            );
        })
        .on_new_window(move |url, _| {
            if browser_may_open(&url) {
                let app = opens.clone();
                let label = open_label.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(w) = app.get_webview(&label) {
                        let _ = w.navigate(url);
                    }
                });
            }
            NewWindowResponse::Deny
        })
        .on_download(|_, ev| {
            if let DownloadEvent::Requested { url, .. } = ev {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64);
                let last = LAST_DOWNLOAD.load(Ordering::SeqCst);
                if matches!(url.scheme(), "http" | "https")
                    && now.saturating_sub(last) > 3000
                    && LAST_DOWNLOAD
                        .compare_exchange(last, now, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    ark_interact::capabilities::open_in_browser(url.as_str());
                }
            }
            false
        })
}

/// Show the Browser panel's page at the panel's place (logical pixels in the window), creating
/// the view the first time. `url` loads an address.
/// Creating a view brings the app to the front on macOS, so it waits while the window is not
/// in front: `{ shown: false }`, and the page asks again.
#[tauri::command]
async fn ark_browser_show(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    url: Option<String>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<Value, String> {
    from_own_page(&webview)?;
    let target = match url.as_deref().map(str::parse::<tauri::Url>) {
        None => None,
        Some(Ok(u)) if browser_may_open(&u) => Some(u),
        Some(_) => return Err("the Browser does not open that address".into()),
    };
    let position = LogicalPosition::new(x.max(0.0), y.max(0.0));
    let size = LogicalSize::new(width.max(1.0), height.max(1.0));
    let err = |e: tauri::Error| e.to_string();
    let owner = webview.label().to_string();
    let label = browser_label(&owner);
    if let Some(view) = app.get_webview(&label) {
        view.set_position(position).map_err(err)?;
        view.set_size(size).map_err(err)?;
        view.show().map_err(err)?;
        if let Some(u) = target {
            view.navigate(u).map_err(err)?;
        }
        return Ok(serde_json::json!({ "shown": true }));
    }
    let window = webview.window();
    let Some(u) = target else {
        return Ok(serde_json::json!({ "shown": false }));
    };
    if !window.is_focused().unwrap_or(false) {
        return Ok(serde_json::json!({ "shown": false }));
    }
    let loads = PAGE_LOADS.load(Ordering::SeqCst);
    let view = window
        .add_child(browser_builder(&app, owner, u), position, size)
        .map_err(err)?;
    // The page that asked loaded again (or left) while the view was made: nobody will place it.
    if PAGE_LOADS.load(Ordering::SeqCst) != loads {
        let _ = view.close();
        return Ok(serde_json::json!({ "shown": false }));
    }
    Ok(serde_json::json!({ "shown": true }))
}

/// Whether anything answers at `url` (`{ reached }`), asked before the panel loads an address.
#[tauri::command]
async fn ark_browser_reach(webview: tauri::Webview, url: String) -> Result<Value, String> {
    from_own_page(&webview)?;
    let reached = match url.parse::<tauri::Url>() {
        Ok(u) => reach(&u).await,
        Err(_) => true,
    };
    Ok(serde_json::json!({ "reached": reached }))
}

/// Where the Browser's loads (`{url, loading}`) go: the page that asks.
#[tauri::command]
fn ark_browser_events(
    webview: tauri::Webview,
    events: tauri::State<'_, BrowserEvents>,
    channel: tauri::ipc::Channel<Value>,
) -> Result<(), String> {
    from_own_page(&webview)?;
    events
        .0
        .lock()
        .unwrap()
        .insert(webview.label().to_string(), channel);
    Ok(())
}

/// `hide` keeps the page, `close` ends it, `back`, `forward` and `reload` act on it.
#[tauri::command]
fn ark_browser(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    action: String,
) -> Result<(), String> {
    from_own_page(&webview)?;
    let label = browser_label(webview.label());
    let Some(view) = app.get_webview(&label) else {
        return Ok(());
    };
    let done = match action.as_str() {
        "hide" => view.hide(),
        "close" => view.close(),
        "back" => view.eval("history.back()"),
        "forward" => view.eval("history.forward()"),
        "reload" => view.reload(),
        _ => return Err(format!("unknown Browser action {action}")),
    };
    done.map_err(|e| e.to_string())
}

/// The packaged app's signed-update state. `None` in development and in apps that did not opt
/// in. Windows reports an explicit unavailable state because its installer must close the app.
/// This is native-window state, not a runtime protocol method.
#[tauri::command]
fn ark_update_status(webview: tauri::Webview) -> Result<Option<serde_json::Value>, String> {
    from_own_page(&webview)?;
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        not(target_os = "windows")
    ))]
    return serde_json::to_value(crate::updates::status())
        .map(Some)
        .map_err(|e| e.to_string());
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        target_os = "windows"
    ))]
    return Ok(Some(serde_json::json!({
        "state": "unavailable",
        "reason": "platform"
    })));
    #[cfg(any(not(feature = "desktop-updater"), debug_assertions))]
    Ok(None)
}

/// Ask the embedded, HTTPS-only endpoint now. The page cannot supply a URL, headers, version or
/// downgrade policy.
#[tauri::command]
async fn ark_update_check(webview: tauri::Webview) -> Result<Option<serde_json::Value>, String> {
    from_own_page(&webview)?;
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        not(target_os = "windows")
    ))]
    return crate::updates::check_now()
        .await
        .and_then(|v| serde_json::to_value(v).map_err(Into::into))
        .map(Some)
        .map_err(|e| format!("{e:#}"));
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        target_os = "windows"
    ))]
    return Ok(Some(serde_json::json!({
        "state": "unavailable",
        "reason": "platform"
    })));
    #[cfg(any(not(feature = "desktop-updater"), debug_assertions))]
    Ok(None)
}

/// Stop active work at a safe point, then let Tauri relaunch the verified installed bundle.
/// The command is accepted only from ARK's own page and only after an update is ready.
#[tauri::command]
async fn ark_update_restart(
    webview: tauri::Webview,
    _state: tauri::State<'_, State>,
) -> Result<(), String> {
    from_own_page(&webview)?;
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        not(target_os = "windows")
    ))]
    {
        if !crate::updates::restart_ready() {
            return Err("no native update is ready".into());
        }
        let app = webview.app_handle().clone();
        let settled = _state
            .0
            .stop(ark_sdk::prelude::ark_runtime::cancel::stop_grace())
            .await;
        if !settled {
            tracing::warn!("native update restart reached the stop deadline");
        }
        app.restart();
    }
    #[cfg(any(
        not(feature = "desktop-updater"),
        debug_assertions,
        target_os = "windows"
    ))]
    Err("native restart is unavailable".into())
}

/// Update state changes for the own page. A page elsewhere in the window cannot subscribe.
#[tauri::command]
fn ark_update_events(
    webview: tauri::Webview,
    channel: tauri::ipc::Channel<serde_json::Value>,
) -> Result<(), String> {
    from_own_page(&webview)?;
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        not(target_os = "windows")
    ))]
    crate::updates::listen(channel);
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        target_os = "windows"
    ))]
    let _ = channel.send(serde_json::json!({
        "state": "unavailable",
        "reason": "platform"
    }));
    #[cfg(any(not(feature = "desktop-updater"), debug_assertions))]
    let _ = channel;
    Ok(())
}

/// The person's switch for restarting on its own to finish an update. `None` where the app
/// cannot restart itself (development, Windows, an app that did not opt in): the page shows no
/// switch.
#[tauri::command]
fn ark_update_auto(webview: tauri::Webview) -> Result<Option<bool>, String> {
    from_own_page(&webview)?;
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        not(target_os = "windows")
    ))]
    return Ok(Some(crate::updates::auto()));
    #[cfg(any(
        not(feature = "desktop-updater"),
        debug_assertions,
        target_os = "windows"
    ))]
    Ok(None)
}

#[tauri::command]
fn ark_update_set_auto(webview: tauri::Webview, on: bool) -> Result<(), String> {
    from_own_page(&webview)?;
    #[cfg(all(
        feature = "desktop-updater",
        not(debug_assertions),
        not(target_os = "windows")
    ))]
    return crate::updates::set_auto(webview.app_handle(), on).map_err(|e| format!("{e:#}"));
    #[cfg(any(
        not(feature = "desktop-updater"),
        debug_assertions,
        target_os = "windows"
    ))]
    {
        let _ = on;
        Err("native restart is unavailable".into())
    }
}

/// A window saw the person's key, click or scroll: a restart waits two minutes after it.
#[tauri::command]
fn ark_update_input(webview: tauri::Webview, state: tauri::State<'_, State>) -> Result<(), String> {
    from_own_page(&webview)?;
    state.0.person_input();
    Ok(())
}

/// Something in this window is open that a restart would lose (`on`), or is done with it.
#[tauri::command]
fn ark_update_hold(
    webview: tauri::Webview,
    state: tauri::State<'_, State>,
    on: bool,
) -> Result<(), String> {
    from_own_page(&webview)?;
    state.0.hold(webview.label(), on);
    Ok(())
}

#[tauri::command]
fn ark_page_update_status(webview: tauri::Webview) -> Result<Option<serde_json::Value>, String> {
    from_own_page(&webview)?;
    #[cfg(feature = "desktop-updater")]
    return crate::page_updates::status()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| error.to_string());
    #[cfg(not(feature = "desktop-updater"))]
    Ok(None)
}

#[tauri::command]
async fn ark_page_update_check(
    webview: tauri::Webview,
) -> Result<Option<serde_json::Value>, String> {
    from_own_page(&webview)?;
    #[cfg(feature = "desktop-updater")]
    return crate::page_updates::check_now()
        .await
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| error.to_string());
    #[cfg(not(feature = "desktop-updater"))]
    Ok(None)
}

#[tauri::command]
fn ark_page_update_apply(webview: tauri::Webview) -> Result<Option<serde_json::Value>, String> {
    from_own_page(&webview)?;
    #[cfg(feature = "desktop-updater")]
    return crate::page_updates::apply(webview.app_handle().clone())
        .and_then(|status| {
            status
                .map(serde_json::to_value)
                .transpose()
                .map_err(Into::into)
        })
        .map_err(|error| error.to_string());
    #[cfg(not(feature = "desktop-updater"))]
    Ok(None)
}

#[tauri::command]
fn ark_page_update_ready(
    webview: tauri::Webview,
    revision: String,
) -> Result<Option<serde_json::Value>, String> {
    from_own_page(&webview)?;
    #[cfg(feature = "desktop-updater")]
    return crate::page_updates::ready(&revision)
        .and_then(|status| {
            status
                .map(serde_json::to_value)
                .transpose()
                .map_err(Into::into)
        })
        .map_err(|error| error.to_string());
    #[cfg(not(feature = "desktop-updater"))]
    {
        let _ = revision;
        Ok(None)
    }
}

#[tauri::command]
fn ark_page_update_events(
    webview: tauri::Webview,
    channel: tauri::ipc::Channel<serde_json::Value>,
) -> Result<(), String> {
    from_own_page(&webview)?;
    #[cfg(feature = "desktop-updater")]
    crate::page_updates::listen(channel);
    #[cfg(not(feature = "desktop-updater"))]
    let _ = channel;
    Ok(())
}

/// How the app's main window lives, set by the app through `ArkUi`.
#[derive(Clone, Copy)]
pub(crate) struct WindowBehavior {
    pub keep_running: bool,
    pub start_hidden: bool,
    pub ambient_window: bool,
}

pub(crate) fn run(
    host: Arc<Host>,
    assets: Arc<Assets>,
    mut context: tauri::Context<Wry>,
    behavior: WindowBehavior,
    overlay_accent: Option<String>,
    agent_picture: Option<crate::AgentPicture>,
    #[cfg(feature = "desktop-updater")] page_update_config: Option<crate::page_updates::Config>,
    #[cfg(not(feature = "desktop-updater"))] page_update_config: Option<()>,
) -> std::process::ExitCode {
    let WindowBehavior {
        keep_running,
        start_hidden,
        ambient_window,
    } = behavior;
    #[cfg(all(feature = "desktop-updater", target_os = "macos"))]
    if let Some(config) = page_update_config.as_ref() {
        assets.use_release(crate::page_updates::active(config));
    }
    #[cfg(not(all(feature = "desktop-updater", target_os = "macos")))]
    let _ = &page_update_config;
    // WebKit keeps local app modules across updates. A versioned base path makes every relative
    // stylesheet, script and module URL new for this ARK release, while local storage stays put.
    let configured_minimum = context
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == MAIN)
        .and_then(|window| match (window.min_width, window.min_height) {
            (Some(width), Some(height)) => Some(LogicalSize::new(width, height)),
            _ => None,
        });
    if let Some(window) = context
        .config_mut()
        .app
        .windows
        .iter_mut()
        .find(|window| window.label == MAIN)
    {
        window.url = WebviewUrl::App(assets.versioned("index.html").into());
        hide_if_asked(window, start_hidden);
    }
    context.config_mut().app.with_global_tauri = true;
    let name = context
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "ARK".into());
    let fallback = context.set_assets(Box::new(EmptyAssets));
    context.set_assets(Box::new(UiAssets {
        ark: assets.clone(),
        fallback,
    }));
    let events = host.subscribe();
    let faces = assets.clone();
    let computer_events = host.uses_computer().then(|| host.subscribe());
    let builder = tauri::Builder::default()
        // A second launch brings this window forward instead of starting a second runtime on
        // the same store.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if present(app, false).is_err() {
                show(app);
            }
        }));
    #[cfg(feature = "desktop-updater")]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    #[cfg(target_os = "macos")]
    let builder = builder.menu(app_menu);
    let built = builder
        .manage(State(host))
        .manage(BrowserEvents::default())
        .manage(AmbientWindow::new(ambient_window, configured_minimum))
        .plugin(tauri_plugin_dialog::init())
        .plugin(crate::desktop_notification::init())
        .plugin(window_plugin())
        .invoke_handler(tauri::generate_handler![
            ark_call,
            ark_subscribe,
            ark_pick_folder,
            ark_open_link,
            ark_browser_show,
            ark_browser_events,
            ark_browser_reach,
            ark_browser,
            ark_update_status,
            ark_update_check,
            ark_update_restart,
            ark_update_events,
            ark_update_auto,
            ark_update_set_auto,
            ark_update_input,
            ark_update_hold,
            ark_page_update_status,
            ark_page_update_check,
            ark_page_update_apply,
            ark_page_update_ready,
            ark_page_update_events,
            ark_computer_stop,
            ark_computer_check,
            ark_computer_motion
        ])
        // The window's page loads again (a reload, a visit to a runtime elsewhere, the way
        // back): the Browser's view belonged to the page before.
        .on_page_load(|webview, p| {
            if own_page(p.url())
                && !matches!(webview.label(), COMPUTER_TARGET | COMPUTER_CONTROL)
                && !webview.label().starts_with(BROWSER)
                && matches!(p.event(), PageLoadEvent::Started)
            {
                PAGE_LOADS.fetch_add(1, Ordering::SeqCst);
                webview
                    .app_handle()
                    .state::<State>()
                    .0
                    .window_gone(webview.label());
                if let Some(view) = webview
                    .app_handle()
                    .get_webview(&browser_label(webview.label()))
                {
                    let _ = view.close();
                }
            }
            if webview.label() == MAIN && matches!(p.event(), PageLoadEvent::Finished) {
                apply_ambient_page(webview.app_handle());
            }
        })
        .on_menu_event(|app, ev| menu_key_to_page(app, ev.id().as_ref()))
        .on_window_event(move |w, ev| {
            if matches!(ev, WindowEvent::Destroyed) {
                w.state::<State>().0.window_gone(w.label());
            }
            if let WindowEvent::CloseRequested { api, .. } = ev {
                if keep_running && w.label() == MAIN {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
        })
        .setup(move |app| {
            let _ = APP.set(app.handle().clone());
            #[cfg(all(feature = "desktop-updater", target_os = "macos"))]
            if let Some(config) = page_update_config.clone() {
                crate::page_updates::start(app.handle().clone(), assets.clone(), config);
            }
            if let Some(v) = main_webview(app.handle()) {
                if let Some(url) = v.url().ok().filter(own_page) {
                    let _ = HOME.set(url);
                }
            }
            if let Some(w) = main_window(app.handle()) {
                fit_to_screen(&w);
                if shows_at_setup(start_hidden) {
                    let _ = w.show();
                }
            }
            if keep_running {
                tray(app, &name, ambient_window, app.state::<State>().0.uses_computer())?;
            }
            if let Some(events) = computer_events {
                if let Err(error) = start_computer_overlay(
                    app,
                    events,
                    overlay_accent.as_deref().unwrap_or("#335eb7"),
                ) {
                    tracing::warn!(%error, "Computer overlay is unavailable; the main window controls remain available");
                }
            }
            #[cfg(all(
                feature = "desktop-updater",
                not(debug_assertions),
                not(target_os = "windows")
            ))]
            crate::updates::start(app.handle().clone());
            notify_questions(app.handle().clone(), events, name.clone(), move |agent, look| {
                let path = agent_picture?(agent, look)?;
                Some(faces.get(&format!("ext/{path}"))?.0.into_owned())
            });
            Ok(())
        })
        .build(context);
    let app = match built {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    app.run(|app, ev| {
        // Quitting: agents' work under way reaches a safe point and continues next time the app
        // opens, instead of being cut in the middle of a change (ADR 0038).
        if let RunEvent::Exit = ev {
            let host = app.state::<State>().0.clone();
            tauri::async_runtime::block_on(
                host.stop(ark_sdk::prelude::ark_runtime::cancel::stop_grace()),
            );
            return;
        }
        // The Dock icon (or opening the app again) brings back a hidden window.
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = ev {
            if let Err(error) = present(app, false) {
                tracing::warn!(%error, "ARK could not restore its full window");
                show(app);
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = app;
    });
    std::process::ExitCode::SUCCESS
}

/// ARK's keys as items of the window's menu, so they reach the page while the Browser panel's
/// own view has the keyboard (ADR 0044): the item, its label, its accelerator, the key the page
/// acts on. Esc is not one: a menu key without a modifier would take it from every page.
const MENU_KEYS: [(&str, &str, &str, &str); 2] = [
    ("ark-key-n", "New Chat", "CmdOrCtrl+N", "n"),
    ("ark-key-k", "Commands…", "CmdOrCtrl+K", "k"),
];

fn menu_key(id: &str) -> Option<&'static str> {
    MENU_KEYS
        .iter()
        .find(|(item, ..)| *item == id)
        .map(|(.., key)| *key)
}

/// macOS's usual menu (the app, Edit, View, Window), with ARK's keys at the top of File.
#[cfg(target_os = "macos")]
fn app_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<Wry>> {
    use tauri::menu::{MenuItemKind, PredefinedMenuItem};
    let menu = Menu::default(app)?;
    let file = menu.items()?.into_iter().find_map(|item| match item {
        MenuItemKind::Submenu(s) if s.text().is_ok_and(|t| t == "File") => Some(s),
        _ => None,
    });
    if let Some(file) = file {
        for (at, (id, label, keys, _)) in MENU_KEYS.iter().enumerate() {
            file.insert(&MenuItem::with_id(app, *id, *label, true, Some(*keys))?, at)?;
        }
        file.insert(&PredefinedMenuItem::separator(app)?, MENU_KEYS.len())?;
    }
    Ok(menu)
}

/// A menu key goes to the page of the window in front, which takes the keyboard back from the
/// Browser's view first.
fn menu_key_to_page(app: &tauri::AppHandle, id: &str) {
    let Some(key) = menu_key(id) else {
        return;
    };
    let Some(window) = app
        .windows()
        .into_values()
        .find(|w| w.is_focused().unwrap_or(false))
    else {
        return;
    };
    let Some(page) = app.get_webview(window.label()) else {
        return;
    };
    let _ = page.set_focus();
    let _ = page.eval(format!(
        "dispatchEvent(new CustomEvent('ark:menu-key', {{ detail: '{key}' }}))"
    ));
}

#[tauri::command]
async fn ark_computer_stop(
    webview: tauri::Webview,
    state: tauri::State<'_, State>,
) -> Result<Value, String> {
    if !matches!(webview.label(), COMPUTER_CONTROL | MAIN) {
        return Err("only ARK's Computer controls can stop it".into());
    }
    Ok(serde_json::json!({ "stopped": state.0.computer_stop() }))
}

#[tauri::command]
async fn ark_computer_check(
    webview: tauri::Webview,
    state: tauri::State<'_, State>,
) -> Result<Value, String> {
    if !matches!(webview.label(), COMPUTER_CONTROL | MAIN) {
        return Err("only ARK's Computer controls can check it".into());
    }
    state.0.computer_check().await
}

#[tauri::command]
fn ark_computer_motion(webview: tauri::Webview, reduce: bool) -> Result<(), String> {
    if !matches!(webview.label(), COMPUTER_TARGET | COMPUTER_CONTROL) {
        return Err("only ARK's Computer overlay can set its motion preference".into());
    }
    REDUCE_COMPUTER_MOTION.store(reduce, Ordering::SeqCst);
    Ok(())
}

fn start_computer_overlay(
    app: &tauri::App,
    mut events: tokio::sync::broadcast::Receiver<Value>,
    accent: &str,
) -> tauri::Result<()> {
    let target = tauri::WebviewWindowBuilder::new(
        app,
        COMPUTER_TARGET,
        WebviewUrl::App("computer-overlay.html?kind=target".into()),
    )
    .inner_size(52.0, 52.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .skip_taskbar(true)
    .resizable(false)
    .shadow(false)
    .focused(false)
    .visible(false)
    .build()?;
    target.set_ignore_cursor_events(true)?;
    let _control = tauri::WebviewWindowBuilder::new(
        app,
        COMPUTER_CONTROL,
        WebviewUrl::App("computer-overlay.html?kind=control".into()),
    )
    .inner_size(300.0, 44.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .skip_taskbar(true)
    .resizable(false)
    .shadow(false)
    .focused(false)
    .visible(false)
    .build()?;
    let accent = accent.to_string();
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let mut newest = 0;
        let mut last_target: Option<(f64, f64)> = None;
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            if event["kind"] != "computer_action" {
                continue;
            }
            let Some(activity) = event.get("activity") else {
                continue;
            };
            let sequence = activity["sequence"].as_u64().unwrap_or(0);
            if !new_computer_activity(sequence, newest) {
                continue;
            }
            newest = sequence;
            let phase = activity["phase"].as_str().unwrap_or("idle");
            let line = event["line"].as_str().unwrap_or("");
            let payload = serde_json::json!({
                "sequence": sequence, "phase": phase, "line": line, "accent": accent
            });
            if let Some(window) = handle.get_webview_window(COMPUTER_TARGET) {
                let _ = window.emit("computer-overlay", &payload);
            }
            if let Some(window) = handle.get_webview_window(COMPUTER_CONTROL) {
                let _ = window.emit("computer-overlay", &payload);
            }
            let target_frame = activity.get("target").filter(|v| v.is_object());
            if let Some(frame) = target_frame {
                let x = frame["x"].as_f64().unwrap_or(0.0);
                let y = frame["y"].as_f64().unwrap_or(0.0);
                let w = frame["w"].as_f64().unwrap_or(0.0);
                let h = frame["h"].as_f64().unwrap_or(0.0);
                let center = (x + w / 2.0, y + h / 2.0);
                if let Some(window) = handle.get_webview_window(COMPUTER_TARGET) {
                    let _ = window.show();
                    if let Some(from) = last_target {
                        if !REDUCE_COMPUTER_MOTION.load(Ordering::SeqCst) {
                            for step in 1..=7 {
                                let t = step as f64 / 7.0;
                                let eased = 1.0 - (1.0 - t).powi(3);
                                let px = from.0 + (center.0 - from.0) * eased - 26.0;
                                let py = from.1 + (center.1 - from.1) * eased - 26.0;
                                let _ = window.set_position(LogicalPosition::new(px, py));
                                tokio::time::sleep(std::time::Duration::from_millis(16)).await;
                            }
                        } else {
                            let _ = window.set_position(LogicalPosition::new(
                                center.0 - 26.0,
                                center.1 - 26.0,
                            ));
                        }
                    } else {
                        let _ = window
                            .set_position(LogicalPosition::new(center.0 - 26.0, center.1 - 26.0));
                    }
                }
                last_target = Some(center);
                if let Some(window) = handle.get_webview_window(COMPUTER_CONTROL) {
                    let (px, py) = overlay_control_position(&handle, x + w / 2.0, y, 300.0, 44.0);
                    let _ = window.set_position(LogicalPosition::new(px, py));
                }
            } else if let Some(window) = handle.get_webview_window(COMPUTER_TARGET) {
                let _ = window.hide();
                last_target = None;
            }
            if computer_overlay_hidden(phase) {
                if let Some(window) = handle.get_webview_window(COMPUTER_TARGET) {
                    let _ = window.hide();
                }
                if let Some(window) = handle.get_webview_window(COMPUTER_CONTROL) {
                    let _ = window.hide();
                }
                last_target = None;
            } else if let Some(window) = handle.get_webview_window(COMPUTER_CONTROL) {
                let _ = window.show();
            }
        }
    });
    Ok(())
}

fn new_computer_activity(sequence: u64, newest: u64) -> bool {
    sequence > newest
}

fn computer_overlay_hidden(phase: &str) -> bool {
    matches!(
        phase,
        "idle" | "stopped" | "failed" | "refused" | "confirmed"
    )
}

fn overlay_control_position(
    app: &tauri::AppHandle,
    target_x: f64,
    target_y: f64,
    width: f64,
    height: f64,
) -> (f64, f64) {
    let Some(monitor) = app.monitor_from_point(target_x, target_y).ok().flatten() else {
        return (target_x - width / 2.0, target_y - height - 12.0);
    };
    let scale = monitor.scale_factor();
    let position = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    let x = (target_x - width / 2.0).clamp(position.x + 8.0, position.x + size.width - width - 8.0);
    let above = target_y - height - 12.0;
    let y = if above >= position.y + 8.0 {
        above
    } else {
        target_y + 64.0
    };
    (
        x,
        y.clamp(position.y + 8.0, position.y + size.height - height - 8.0),
    )
}

/// A hidden start leaves the window as built; the Dock icon, the tray and `Reopen` show it.
fn shows_at_setup(start_hidden: bool) -> bool {
    !start_hidden
}

fn hide_if_asked(window: &mut tauri::utils::config::WindowConfig, start_hidden: bool) {
    if start_hidden {
        window.visible = false;
    }
}

fn show(app: &tauri::AppHandle) {
    if let Some(w) = main_window(app) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The menu-bar item: controls that remain reachable while another app is in front.
fn tray(app: &tauri::App, name: &str, ambient_window: bool, computer: bool) -> tauri::Result<()> {
    let local = app.try_state::<State>().is_some();
    let loading = vec![crate::subscription_menu::SubscriptionEntry {
        id: "loading".into(),
        label: "Subscriptions".into(),
        lines: vec!["Checking…".into()],
    }];
    let menu = tray_menu(
        app.handle(),
        name,
        ambient_window,
        computer,
        local.then_some(loading.as_slice()),
    )?;
    let refresh = Arc::new(tokio::sync::Notify::new());
    let notify = refresh.clone();
    let mut b = TrayIconBuilder::with_id("ark")
        .tooltip(name)
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_tray_icon_event(move |_, event| {
            if matches!(event, TrayIconEvent::Enter { .. } | TrayIconEvent::Click { .. }) { notify.notify_one(); }
        })
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "compact" => {
                if let Err(error) = present(app, true) {
                    tracing::warn!(%error, "ARK could not open compact chat");
                }
            }
            "open" => {
                if let Err(error) = present(app, false) {
                    tracing::warn!(%error, "ARK could not restore its full window");
                    show(app);
                }
            }
            "subscription-settings" => {
                if let Err(error) = present(app, false) { tracing::warn!(%error, "ARK could not show account settings"); }
                if let Some(view) = main_webview(app) {
                    if let Err(error) = view.eval("window.ark?.openSettings('models')") { tracing::warn!(%error, "ARK could not open model accounts"); }
                }
            }
            "computer-stop" => {
                app.state::<State>().0.computer_stop();
            }
            "computer-check" => {
                let host = app.state::<State>().0.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = host.computer_check().await {
                        tracing::warn!(%error, "Computer message check did not clear the safety block");
                    }
                });
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    if local {
        start_subscription_menu(
            app.handle().clone(),
            name.into(),
            ambient_window,
            computer,
            refresh,
        );
    }
    Ok(())
}

fn tray_menu(
    app: &tauri::AppHandle,
    name: &str,
    ambient_window: bool,
    computer: bool,
    usage: Option<&[crate::subscription_menu::SubscriptionEntry]>,
) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    if let Some(entries) = usage {
        if entries.is_empty() {
            menu.append(&MenuItem::new(
                app,
                "No subscriptions connected",
                false,
                None::<&str>,
            )?)?;
        }
        for entry in entries {
            menu.append(&MenuItem::with_id(
                app,
                format!("subscription-{}", entry.id),
                &entry.label,
                false,
                None::<&str>,
            )?)?;
            for line in &entry.lines {
                menu.append(&MenuItem::new(
                    app,
                    format!("    {line}"),
                    false,
                    None::<&str>,
                )?)?;
            }
        }
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&MenuItem::with_id(
            app,
            "subscription-settings",
            "Manage accounts…",
            true,
            None::<&str>,
        )?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    if ambient_window {
        menu.append(&MenuItem::with_id(
            app,
            "compact",
            "Compact chat",
            true,
            None::<&str>,
        )?)?;
    }
    menu.append(&MenuItem::with_id(
        app,
        "open",
        format!("Open {name}"),
        true,
        None::<&str>,
    )?)?;
    if computer {
        menu.append(&MenuItem::with_id(
            app,
            "computer-stop",
            "Stop Computer",
            true,
            None::<&str>,
        )?)?;
        menu.append(&MenuItem::with_id(
            app,
            "computer-check",
            "Check message again",
            true,
            None::<&str>,
        )?)?;
    }
    menu.append(&MenuItem::with_id(
        app,
        "quit",
        format!("Quit {name}"),
        true,
        None::<&str>,
    )?)?;
    Ok(menu)
}

fn start_subscription_menu(
    app: tauri::AppHandle,
    name: String,
    ambient: bool,
    computer: bool,
    refresh: Arc<tokio::sync::Notify>,
) {
    tauri::async_runtime::spawn(async move {
        use ark_interact::ark_sdk::prelude::ark_model;
        let mut shown = None;
        let mut defaults = Vec::new();
        let mut requested = true;
        let mut refreshed = None::<std::time::Instant>;
        let mut failed_refreshes = Vec::new();
        let mut checked = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap_or_else(std::time::Instant::now);
        loop {
            if app.tray_by_id("ark").is_none() {
                break;
            }
            if checked.elapsed() >= std::time::Duration::from_secs(60) {
                let (claude, codex) = tokio::join!(
                    ark_model::cli::status(ark_model::Cli::Claude),
                    ark_model::cli::status(ark_model::Cli::Codex)
                );
                defaults = [("claude", claude), ("codex", codex)]
                    .into_iter()
                    .filter(|(_, status)| status.signed_in)
                    .map(|(id, status)| (id.to_string(), status.identity))
                    .collect();
                checked = std::time::Instant::now();
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let entries = match ark_model::accounts::list() {
                Ok(accounts) => {
                    if requested
                        && refreshed
                            .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(15))
                    {
                        failed_refreshes = refresh_tray_codex(
                            &accounts,
                            defaults.iter().any(|(id, _)| id == "codex"),
                        )
                        .await;
                        refreshed = Some(std::time::Instant::now());
                    }
                    let mut entries = crate::subscription_menu::entries(
                        &accounts,
                        &ark_model::subscription_usage(),
                        &defaults,
                        now,
                    );
                    for entry in &mut entries {
                        if failed_refreshes.contains(&entry.id)
                            && !entry.lines.iter().any(|line| line == "Usage unavailable")
                        {
                            entry.lines.push("Could not refresh usage".into());
                        }
                    }
                    entries
                }
                Err(error) => {
                    tracing::warn!(%error, "ARK could not read subscription accounts");
                    vec![crate::subscription_menu::SubscriptionEntry {
                        id: "unavailable".into(),
                        label: "Subscriptions".into(),
                        lines: vec!["Usage unavailable".into()],
                    }]
                }
            };
            if shown.as_ref() != Some(&entries) {
                let installed = entries.clone();
                let handle = app.clone();
                let title = name.clone();
                let (sent, received) = tokio::sync::oneshot::channel();
                match app.run_on_main_thread(move || {
                    let result = handle.tray_by_id("ark").is_some_and(|tray| {
                        match tray_menu(&handle, &title, ambient, computer, Some(&entries))
                            .and_then(|menu| tray.set_menu(Some(menu)))
                        {
                            Ok(()) => true,
                            Err(error) => {
                                tracing::warn!(%error, "ARK could not update subscription menu");
                                false
                            }
                        }
                    });
                    if sent.send(result).is_err() {
                        tracing::debug!("Subscription menu update receiver closed");
                    }
                }) {
                    Ok(()) => {
                        match tokio::time::timeout(std::time::Duration::from_secs(3), received)
                            .await
                        {
                            Ok(Ok(true)) => shown = Some(installed),
                            _ => tracing::warn!(
                                "Subscription menu update did not complete; will retry"
                            ),
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "ARK could not schedule subscription menu update")
                    }
                }
            }
            requested = tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(15)) => false,
                _ = refresh.notified() => true,
            };
        }
    });
}

async fn refresh_tray_codex(
    accounts: &[ark_interact::ark_sdk::prelude::ark_model::accounts::ModelAccount],
    default_signed_in: bool,
) -> Vec<String> {
    use ark_interact::ark_sdk::prelude::ark_model;
    let mut targets: Vec<_> = accounts
        .iter()
        .filter(|a| {
            a.provider == "codex"
                && a.state == ark_model::accounts::AccountState::Active
                && !a.removed
        })
        .cloned()
        .map(Some)
        .collect();
    if default_signed_in {
        targets.push(None);
    }
    let mut failed: Vec<_> = targets
        .iter()
        .map(|a| a.as_ref().map_or("codex", |a| a.id.as_str()).to_string())
        .collect();
    let permits = Arc::new(tokio::sync::Semaphore::new(4));
    let mut tasks = tokio::task::JoinSet::new();
    for account in targets {
        let permits = permits.clone();
        tasks.spawn(async move {
            let _permit = permits
                .acquire_owned()
                .await
                .expect("subscription semaphore stays open");
            let id = account
                .as_ref()
                .map_or("codex", |a| a.id.as_str())
                .to_string();
            let result = ark_model::cli::refresh_codex_usage(account.as_ref()).await;
            (id, result)
        });
    }
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    while !tasks.is_empty() {
        match tokio::time::timeout_at(deadline, tasks.join_next()).await {
            Ok(Some(Ok((id, Ok(()))))) => failed.retain(|failed| failed != &id),
            Ok(Some(Ok((id, Err(error))))) => {
                tracing::debug!(%id, %error, "Subscription usage refresh unavailable")
            }
            Ok(Some(Err(error))) => {
                tracing::warn!(%error, "Subscription usage refresh task failed")
            }
            _ => break,
        }
    }
    failed
}

/// A native shell for a page served by another ARK runtime. The page keeps HTTP authority and
/// receives no local runtime command handler. A compiled Tauri global can still be present;
/// it grants no native permission. Only the outside shell can change its presentation.
pub(crate) fn run_remote(
    target: tauri::Url,
    mut context: tauri::Context<Wry>,
    ambient_window: bool,
) -> std::process::ExitCode {
    let minimum = context.config().app.windows.first().and_then(|window| {
        match (window.min_width, window.min_height) {
            (Some(width), Some(height)) => Some(LogicalSize::new(width, height)),
            _ => None,
        }
    });
    let name = context
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "ARK".into());
    let config = context.config_mut();
    config.app.with_global_tauri = false;
    if let Some(window) = config.app.windows.first_mut() {
        window.url = WebviewUrl::External(target);
        window.title_bar_style = tauri::TitleBarStyle::Visible;
        window.hidden_title = false;
    }
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if present(app, false).is_err() {
                show(app);
            }
        }))
        .manage(AmbientWindow::new(ambient_window, minimum))
        .plugin(window_plugin())
        .on_page_load(|webview, event| {
            if webview.label() == MAIN && matches!(event.event(), PageLoadEvent::Finished) {
                apply_ambient_page(webview.app_handle());
            }
        })
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if ambient_window {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            if let Some(window) = main_window(app.handle()) {
                fit_to_screen(&window);
                let _ = window.show();
            }
            if ambient_window {
                tray(app, &name, true, false)?;
            }
            #[cfg(all(
                feature = "desktop-updater",
                not(debug_assertions),
                not(target_os = "windows")
            ))]
            crate::updates::start(app.handle().clone());
            Ok(())
        });
    #[cfg(feature = "desktop-updater")]
    let builder = builder
        .plugin(crate::desktop_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build());
    let built = builder.build(context);
    let app = match built {
        Ok(app) => app,
        Err(error) => {
            eprintln!("error: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    app.run(|app, event| {
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = event {
            if present(app, false).is_err() {
                show(app);
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (app, event);
    });
    std::process::ExitCode::SUCCESS
}

/// A question that waits while the window is not in front (hidden, minimized, or another app
/// in use) shows a system notification, once per question, with the picture of the agent that
/// asks (`picture`: from its name and look).
fn notify_questions(
    app: tauri::AppHandle,
    mut events: tokio::sync::broadcast::Receiver<Value>,
    name: String,
    picture: impl Fn(&str, &str) -> Option<Vec<u8>> + Send + 'static,
) {
    tauri::async_runtime::spawn(async move {
        let mut held = None;
        loop {
            let ev = match events.recv().await {
                Ok(v) => v,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            if ev["kind"] != "approval" {
                continue;
            }
            // In front and showing this runtime: a page elsewhere does not show its questions.
            let in_front = main_window(&app).is_some_and(|w| {
                w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false)
            }) && main_webview(&app)
                .is_some_and(|v| v.url().is_ok_and(|u| own_page(&u)));
            if in_front {
                continue;
            }
            let s = |k: &str| ev[k].as_str().unwrap_or("").trim().to_string();
            let body = [s("title"), s("line")]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let title = ark_interact::attention::headline(
                ark_interact::attention::Kind::Question,
                ev["who"].as_str().unwrap_or(&name),
            );
            let face = &ev["face"];
            let image = face["name"]
                .as_str()
                .and_then(|agent| picture(agent, face["look"].as_str().unwrap_or("")))
                .and_then(|bytes| match picture_file(&bytes) {
                    Ok(file) => Some(file),
                    Err(error) => {
                        tracing::warn!(%error, "a notification goes without the agent's picture");
                        None
                    }
                });
            show_notification(&app, title, body, image.as_ref().map(|f| f.path()));
            // The system reads the file after this returns: it stays until the next question.
            held = image.or(held);
        }
    });
}

fn picture_file(bytes: &[u8]) -> std::io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().suffix(".webp").tempfile()?;
    std::io::Write::write_all(&mut file, bytes)?;
    Ok(file)
}

/// macOS draws the app's icon in every notification and a picture beside the words, which the
/// notification plugin has no way to give.
fn show_notification(
    app: &tauri::AppHandle,
    title: String,
    body: String,
    image: Option<&std::path::Path>,
) {
    #[cfg(target_os = "macos")]
    if let Some(image) = image.and_then(|p| p.to_str()).map(str::to_string) {
        let id = app.config().identifier.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // An error says it is set already: the plugin showed one before.
            let _ = mac_notification_sys::set_application(if tauri::is_dev() {
                "com.apple.Terminal"
            } else {
                &id
            });
            if let Err(error) = mac_notification_sys::Notification::new()
                .title(&title)
                .message(&body)
                .content_image(&image)
                .send()
            {
                tracing::warn!(%error, "a notification was not shown");
            }
        });
        return;
    }
    let mut notification = app.notification().builder().title(title).body(body);
    if let Some(image) = image.and_then(|p| p.to_str()) {
        notification = notification.icon(image);
    }
    if let Err(error) = notification.show() {
        tracing::warn!(%error, "a notification was not shown");
    }
}

/// Keep the window inside the screen it opens on: a size made for a large display is cut to the
/// screen's work area (a 1366×768 laptop at 125% has about 1090×580 to show) and centered.
fn fit_to_screen(w: &tauri::Window) {
    let (Ok(Some(monitor)), Ok(size)) = (w.current_monitor(), w.outer_size()) else {
        return;
    };
    let area = monitor.work_area().size;
    if size.width > area.width || size.height > area.height {
        let fitted =
            tauri::PhysicalSize::new(size.width.min(area.width), size.height.min(area.height));
        let _ = w.set_size(fitted);
        let _ = w.center();
    }
}

/// Placeholder while swapping the context's assets.
struct EmptyAssets;
impl tauri::Assets<Wry> for EmptyAssets {
    fn get(&self, _key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }
    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_start_leaves_the_window_hidden_at_setup() {
        assert!(shows_at_setup(false));
        assert!(!shows_at_setup(true));
        let mut window = tauri::utils::config::WindowConfig {
            visible: true,
            ..Default::default()
        };
        hide_if_asked(&mut window, false);
        assert!(window.visible);
        hide_if_asked(&mut window, true);
        assert!(!window.visible);
    }

    #[test]
    fn the_menu_gives_the_page_new_chat_and_commands_only() {
        assert_eq!(menu_key("ark-key-n"), Some("n"));
        assert_eq!(menu_key("ark-key-k"), Some("k"));
        assert_eq!(menu_key("quit"), None);
        assert_eq!(menu_key("computer-stop"), None);
        // A key without a modifier in the menu would take it from every page.
        assert!(MENU_KEYS
            .iter()
            .all(|(.., keys, _)| keys.starts_with("CmdOrCtrl+")));
    }

    #[test]
    fn only_the_apps_own_page_is_its_own() {
        let own = |u: &str| own_page(&u.parse().unwrap());
        assert!(own("tauri://localhost/index.html"));
        assert!(own("http://tauri.localhost/"));
        assert!(!own("https://tauri.localhost/"));
        assert!(!own("https://ark-ws-1.fly.dev/"));
        assert!(!own("http://127.0.0.1:8420/"));
        assert!(!own("http://tauri.localhost.example.com/"));
        assert!(!own(OWN_PAGE));
    }

    #[test]
    fn terminal_computer_activity_hides_the_overlay_but_attention_stays_visible() {
        for phase in ["idle", "stopped", "failed", "refused", "confirmed"] {
            assert!(computer_overlay_hidden(phase), "{phase}");
        }
        for phase in [
            "locating",
            "acting",
            "verifying",
            "draft_present",
            "submitted_unconfirmed",
        ] {
            assert!(!computer_overlay_hidden(phase), "{phase}");
        }
    }

    #[test]
    fn stale_computer_activity_cannot_restore_an_old_overlay() {
        assert!(new_computer_activity(8, 7));
        assert!(!new_computer_activity(7, 7));
        assert!(!new_computer_activity(6, 7));
    }

    #[test]
    fn the_browser_never_loads_the_apps_own_page() {
        let may = |u: &str| browser_may_open(&u.parse().unwrap());
        for refused in [
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/",
            "ipc://localhost/ark_call",
            "http://ipc.localhost/ark_call",
            "asset://localhost/x",
            "file:///etc/passwd",
            OWN_PAGE,
            OPEN_FULL_PAGE,
            "https://ark-local.invalid/elsewhere",
        ] {
            assert!(!may(refused), "{refused}");
        }
        for allowed in [
            "http://localhost:3000/",
            "http://app.localhost:5173/",
            "https://github.com/",
            "about:blank",
            "about:srcdoc",
            "data:text/html,hi",
            "blob:https://example.com/0b1c",
        ] {
            assert!(may(allowed), "{allowed}");
        }
    }

    #[test]
    fn ambient_page_state_is_only_a_presentation_signal() {
        let compact = ambient_script(true);
        assert!(compact.contains("data-ambient','true"));
        assert!(compact.contains("active:true"));
        assert!(!compact.contains("session"));
        assert!(!compact.contains("runtime"));

        let full = ambient_script(false);
        assert!(full.contains("data-ambient','false"));
        assert!(full.contains("active:false"));
    }

    #[test]
    fn ambient_sampling_precedes_focus_and_cannot_block_it() {
        use std::cell::RefCell;

        for sample in [Ok(()), Err("Accessibility is unavailable".to_string())] {
            let events = RefCell::new(vec!["sample"]);
            let result = finish_ambient_presentation::<_, &str>(Some(sample), || {
                events.borrow_mut().push("show");
                events.borrow_mut().push("focus");
                Ok(())
            });
            assert_eq!(result, Ok(()));
            assert_eq!(*events.borrow(), ["sample", "show", "focus"]);
        }
    }

    #[test]
    fn window_transition_commits_or_rolls_back_as_one_operation() {
        use std::cell::RefCell;

        let events = RefCell::new(Vec::new());
        let applied = atomic_window_transition::<&str>(
            || {
                events.borrow_mut().push("apply");
                Ok(())
            },
            || events.borrow_mut().push("rollback"),
            || events.borrow_mut().push("commit"),
        );
        assert_eq!(applied, Ok(()));
        assert_eq!(*events.borrow(), ["apply", "commit"]);

        events.borrow_mut().clear();
        let failed = atomic_window_transition(
            || {
                events.borrow_mut().push("apply");
                Err("window refused the size")
            },
            || events.borrow_mut().push("rollback"),
            || events.borrow_mut().push("commit"),
        );
        assert_eq!(failed, Err("window refused the size"));
        assert_eq!(*events.borrow(), ["apply", "rollback"]);
    }

    #[test]
    fn this_computer_is_localhost_and_loopback_only() {
        let here = |u: &str| this_computer(&u.parse().unwrap()).map(|a| a.len());
        assert_eq!(here("http://localhost:3000/"), Some(2));
        assert_eq!(here("http://app.localhost:3000/"), Some(2));
        assert_eq!(here("http://127.0.0.1:8080/"), Some(1));
        assert_eq!(here("http://[::1]:8080/"), Some(1));
        assert_eq!(here("http://0.0.0.0:8080/"), Some(1));
        assert_eq!(here("http://10.0.0.1/"), None);
        assert_eq!(here("https://example.com/"), None);
        assert_eq!(here("https://localhost.example.com/"), None);
    }

    /// A port nothing listens on is not reached; a listening one is, by name (`localhost` and
    /// its subdomains go to this computer without DNS) or by number.
    #[tokio::test]
    async fn the_browser_asks_this_computer_whether_its_port_answers() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let reached = |u: String| async move { reach(&u.parse().unwrap()).await };
        assert!(reached(format!("http://127.0.0.1:{port}/")).await);
        assert!(reached(format!("http://localhost:{port}/")).await);
        assert!(reached(format!("http://app.localhost:{port}/")).await);
        drop(listener);
        assert!(!reached(format!("http://localhost:{port}/")).await);
        assert!(!reached(format!("http://127.0.0.1:{port}/")).await);
        // Not the Browser's to judge: the view says what it refuses.
        assert!(reached("file:///etc/hosts".into()).await);
        assert!(reached("about:blank".into()).await);
    }
}
