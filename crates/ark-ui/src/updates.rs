//! Signed updates for a packaged native app.
//!
//! The consumer enables `ark-ui/desktop-updater` and supplies Tauri's updater endpoint and
//! public key. On macOS and Linux, ARK checks, downloads and installs in the background. By
//! default it never restarts the app: work keeps running, and the installed version opens after
//! the person next quits ARK. With the person's switch on ("update automatically") it also
//! checks every six hours and restarts once, when nothing works and the person is away
//! ([`crate::host::Blocker`]). It waits for that; it never stops anything. Windows stays
//! disabled because Tauri must exit to launch its installer.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use std::fs::OpenOptions;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::watch;

/// What a consumer can show. Errors leave the running version untouched.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Idle {
        current: String,
    },
    Checking {
        current: String,
    },
    Current {
        current: String,
    },
    Downloading {
        current: String,
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Installing {
        current: String,
        version: String,
    },
    Ready {
        current: String,
        version: String,
        /// The person's switch: ARK restarts on its own when nothing works.
        auto: bool,
        /// After a day of waiting: what keeps the restart waiting.
        #[serde(skip_serializing_if = "Option::is_none")]
        waiting_on: Option<Waiting>,
    },
    Failed {
        current: String,
        kind: Failure,
    },
}

/// What a day of waiting is blamed on: a program an agent started or one running in a Terminal,
/// or something the person has open in a window, which may be hidden.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Waiting {
    Program { name: String },
    Open,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Check,
    Download,
    Verification,
    Install,
}

impl Default for Status {
    fn default() -> Self {
        Self::Idle {
            current: String::new(),
        }
    }
}

static STATUS: LazyLock<Mutex<Status>> = LazyLock::new(|| Mutex::new(Status::default()));
static LISTENER: LazyLock<Mutex<Option<tauri::ipc::Channel<serde_json::Value>>>> =
    LazyLock::new(|| Mutex::new(None));
static ACTIVE: AtomicBool = AtomicBool::new(false);
static AUTO: AtomicBool = AtomicBool::new(false);
/// The owner of the six-hour loop. A new `start` replaces it, which ends the loop before.
static RECHECK: LazyLock<Mutex<Option<watch::Sender<()>>>> = LazyLock::new(|| Mutex::new(None));

/// How often an app left open looks for a new version, with the switch on.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// How often the restart looks for quiet.
const WATCH_EVERY: Duration = Duration::from_secs(15);
/// Quiet must hold this long before the app restarts.
const QUIET_FOR: Duration = Duration::from_secs(120);
/// After this long Ready, the notice names what keeps it waiting.
const NAME_AFTER: Duration = Duration::from_secs(24 * 3600);

/// What is stored of the person's choice, in the app's config folder, apart from the ARK store:
/// it is about the app bundle.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    auto: bool,
}

fn settings_path(app: &AppHandle) -> anyhow::Result<std::path::PathBuf> {
    Ok(app.path().app_config_dir()?.join("updates.json"))
}

/// The stored switch. Missing: off. Unreadable: off, with a warning.
fn load(app: &AppHandle) -> bool {
    load_at(settings_path(app))
}

fn load_at(path: anyhow::Result<std::path::PathBuf>) -> bool {
    let read = path.and_then(|path| match std::fs::read(&path) {
        Ok(bytes) => Ok(serde_json::from_slice::<Settings>(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(error.into()),
    });
    match read {
        Ok(settings) => settings.auto,
        Err(error) => {
            tracing::warn!(%error, "the automatic update setting could not be read; it is off");
            false
        }
    }
}

/// Whether the person turned automatic updates on.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) fn auto() -> bool {
    AUTO.load(Ordering::Acquire)
}

/// Keep the person's choice. A failed write changes nothing.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) fn set_auto(app: &AppHandle, on: bool) -> anyhow::Result<()> {
    set_auto_file(&settings_path(app)?, on)?;
    AUTO.store(on, Ordering::Release);
    if let Status::Ready {
        current, version, ..
    } = status()
    {
        set(Status::Ready {
            current,
            version,
            auto: on,
            waiting_on: None,
        });
    }
    Ok(())
}

/// The six-hour check runs only when no update is on its way or waiting: a Ready update is
/// never downloaded again.
fn checks_again(status: &Status) -> bool {
    matches!(
        status,
        Status::Idle { .. } | Status::Current { .. } | Status::Failed { .. }
    )
}

/// Look again every `every` while `stop`'s sender lives, with the switch on and nothing on its
/// way or waiting.
async fn recheck<F, Fut>(
    mut stop: watch::Receiver<()>,
    every: Duration,
    auto: impl Fn() -> bool,
    status: impl Fn() -> Status,
    mut check: F,
) where
    F: FnMut() -> Fut,
    Fut: Future<Output = ()>,
{
    loop {
        tokio::select! {
            ended = stop.changed() => if ended.is_err() { return },
            () = tokio::time::sleep(every) => {}
        }
        if auto() && checks_again(&status()) {
            check().await;
        }
    }
}

fn set_auto_file(path: &std::path::Path, on: bool) -> anyhow::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, serde_json::to_vec(&Settings { auto: on })?)?;
    Ok(())
}

/// What the watcher does with a ready update.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Restart,
}

/// Restart only with the switch on, an update ready, and quiet for [`QUIET_FOR`] in a row.
fn decide(auto: bool, ready: bool, quiet_since: Option<Instant>, now: Instant) -> Step {
    match quiet_since {
        Some(since) if auto && ready && now.saturating_duration_since(since) >= QUIET_FOR => {
            Step::Restart
        }
        _ => Step::Wait,
    }
}

/// The last known update state. It is process-local and contains no credentials.
pub(crate) fn status() -> Status {
    STATUS.lock().unwrap().clone()
}

/// A native restart is available only after a verified update replaced the installed bundle.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) fn restart_ready() -> bool {
    matches!(status(), Status::Ready { .. })
}

fn set(status: Status) {
    *STATUS.lock().unwrap() = status.clone();
    if let Ok(value) = serde_json::to_value(status) {
        if let Some(channel) = LISTENER.lock().unwrap().as_ref() {
            let _ = channel.send(value);
        }
    }
}

/// Replace the page-load listener and immediately send the current state.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) fn listen(channel: tauri::ipc::Channel<serde_json::Value>) {
    let value = serde_json::to_value(status()).unwrap_or_default();
    let _ = channel.send(value);
    *LISTENER.lock().unwrap() = Some(channel);
}

fn current(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

#[cfg_attr(debug_assertions, allow(dead_code))]
fn busy() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

struct Operation;

impl Operation {
    fn claim() -> Option<Self> {
        ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

/// Start the quiet launch check. A short delay keeps it off the first-paint path.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) fn start(app: AppHandle) {
    set(Status::Idle {
        current: current(&app),
    });
    AUTO.store(load(&app), Ordering::Release);
    let checker = app.clone();
    let (owner, stop) = watch::channel(());
    *RECHECK.lock().unwrap() = Some(owner);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(8)).await;
        if matches!(status(), Status::Idle { .. }) {
            check_and_install(checker.clone()).await;
        }
        recheck(stop, CHECK_EVERY, auto, status, move || {
            check_and_install(checker.clone())
        })
        .await;
    });
    tauri::async_runtime::spawn(watch(app));
}

/// With the switch on and an update ready, restart once the app has been quiet for
/// [`QUIET_FOR`]. Nothing is stopped: a blocker only makes the watcher wait.
#[cfg_attr(debug_assertions, allow(dead_code))]
async fn watch(app: AppHandle) {
    let mut quiet_since: Option<Instant> = None;
    let mut ready_since: Option<Instant> = None;
    loop {
        tokio::time::sleep(WATCH_EVERY).await;
        let ready = restart_ready();
        if !auto() || !ready {
            quiet_since = None;
            ready_since = None;
            continue;
        }
        let now = Instant::now();
        let ready_for = now.saturating_duration_since(*ready_since.get_or_insert(now));
        let host = app.state::<crate::desktop::State>().0.clone();
        let blocker = host.blocker();
        quiet_since = match (&blocker, quiet_since) {
            (None, None) => Some(now),
            (None, kept) => kept,
            (Some(_), _) => None,
        };
        name_the_wait(ready_for, &blocker);
        if decide(auto(), ready, quiet_since, now) == Step::Restart {
            let restarter = app.clone();
            if let Err(blocker) = host.restart_when_quiet(|| {
                host.closing(crate::Closing::Update);
                restarter.restart()
            }) {
                tracing::debug!(?blocker, "the update restart waits");
                quiet_since = None;
            }
        }
    }
}

/// What the notice names once the update has been Ready for [`NAME_AFTER`].
fn waiting(ready_for: Duration, blocker: &Option<crate::host::Blocker>) -> Option<Waiting> {
    if ready_for < NAME_AFTER {
        return None;
    }
    match blocker {
        Some(crate::host::Blocker::Program(name) | crate::host::Blocker::Terminal(name)) => {
            Some(Waiting::Program { name: name.clone() })
        }
        Some(crate::host::Blocker::Open) => Some(Waiting::Open),
        _ => None,
    }
}

/// Once Ready for a day, say what keeps the restart waiting; say nothing again when it stops.
fn name_the_wait(ready_for: Duration, blocker: &Option<crate::host::Blocker>) {
    let Status::Ready {
        current,
        version,
        auto,
        waiting_on,
    } = status()
    else {
        return;
    };
    let named = waiting(ready_for, blocker);
    if named != waiting_on {
        set(Status::Ready {
            current,
            version,
            auto,
            waiting_on: named,
        });
    }
}

/// Check now, for a consumer's Settings action. A launch check already in progress is reused.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) async fn check_now() -> anyhow::Result<Status> {
    if busy() {
        return Ok(status());
    }
    let app = crate::desktop::APP
        .get()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("the native window is not running"))?;
    check_and_install(app).await;
    Ok(status())
}

async fn check_and_install(app: AppHandle) {
    let Some(_operation) = Operation::claim() else {
        return;
    };
    let installed = current(&app);
    // A disk image looks like a normal app bundle, but macOS mounts it read-only. Tauri's
    // replacement happens after the download, so reject that location before touching an update.
    // The app keeps running and the person can copy it to Applications first.
    #[cfg(target_os = "macos")]
    if let Err(error) = replacement_location() {
        set(Status::Failed {
            current: installed,
            kind: Failure::Install,
        });
        tracing::warn!(%error, "native update needs a writable app location");
        return;
    }
    set(Status::Checking {
        current: installed.clone(),
    });
    let updater = match app.updater() {
        Ok(updater) => updater,
        Err(error) => {
            set(Status::Failed {
                current: installed,
                kind: Failure::Check,
            });
            tracing::warn!(%error, "native update check failed");
            return;
        }
    };
    let update = match updater.check().await {
        Ok(update) => update,
        Err(error) => {
            set(Status::Failed {
                current: installed,
                kind: Failure::Check,
            });
            tracing::warn!(%error, "native update check failed");
            return;
        }
    };
    let Some(update) = update else {
        set(Status::Current { current: installed });
        return;
    };
    // Tauri's Windows installer restarts by default. ARK never interrupts work. On every
    // platform the installed version is used only after the person next quits and opens it.
    let update = update.restart_after_install(false);

    let version = update.version.clone();
    set(Status::Downloading {
        current: installed.clone(),
        version: version.clone(),
        downloaded: 0,
        total: None,
    });
    let progress_current = installed.clone();
    let progress_version = version.clone();
    let install_current = installed.clone();
    let install_version = version.clone();
    let mut downloaded = 0u64;
    if let Err(error) = update
        .download_and_install(
            move |chunk, total| {
                downloaded = downloaded.saturating_add(chunk as u64);
                set(Status::Downloading {
                    current: progress_current.clone(),
                    version: progress_version.clone(),
                    downloaded,
                    total,
                });
            },
            move || {
                set(Status::Installing {
                    current: install_current,
                    version: install_version,
                });
            },
        )
        .await
    {
        let words = error.to_string().to_lowercase();
        let kind = if words.contains("signature") || words.contains("verif") {
            Failure::Verification
        } else if matches!(status(), Status::Installing { .. }) {
            Failure::Install
        } else {
            Failure::Download
        };
        set(Status::Failed {
            current: installed,
            kind,
        });
        tracing::error!(%error, "native update was not installed");
        return;
    }

    set(Status::Ready {
        current: installed,
        version: version.clone(),
        auto: auto(),
        waiting_on: None,
    });
    tracing::info!(%version, "native update is ready for restart");
    let body = if auto() {
        "ARK restarts to update when you're not using it."
    } else {
        "It will be used after you quit and open ARK."
    };
    let _ = app
        .notification()
        .builder()
        .title(format!("ARK {version} is ready"))
        .body(body)
        .show();
}

/// Confirm that the installed `.app` bundle can be replaced before the updater downloads a
/// package. A metadata-only check is not enough: a mounted disk image reports ordinary paths
/// while refusing writes.
#[cfg(target_os = "macos")]
fn replacement_location() -> std::io::Result<()> {
    replacement_location_for(&std::env::current_exe()?)
}

#[cfg(target_os = "macos")]
fn replacement_location_for(executable: &std::path::Path) -> std::io::Result<()> {
    let bundle = executable
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .ok_or_else(|| std::io::Error::other("the app bundle was not found"))?;
    let folder = bundle
        .parent()
        .ok_or_else(|| std::io::Error::other("the app bundle has no enclosing folder"))?;
    let probe = folder.join(format!(".ark-update-{}", std::process::id()));
    let _file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)?;
    drop(_file);
    std::fs::remove_file(probe)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn progress_is_busy_but_a_ready_update_is_not() {
        set(Status::Current {
            current: "1.0.0".into(),
        });
        assert!(!restart_ready());
        set(Status::Downloading {
            current: "1.0.0".into(),
            version: "1.1.0".into(),
            downloaded: 1,
            total: Some(2),
        });
        ACTIVE.store(true, Ordering::Release);
        assert!(busy());
        ACTIVE.store(false, Ordering::Release);
        set(Status::Ready {
            current: "1.0.0".into(),
            version: "1.1.0".into(),
            auto: false,
            waiting_on: None,
        });
        assert!(!busy());
        assert!(restart_ready());
    }

    #[test]
    fn it_restarts_only_with_the_switch_on_an_update_ready_and_two_quiet_minutes() {
        let start = Instant::now();
        let quiet = Some(start);
        let later = start + QUIET_FOR;
        assert_eq!(decide(true, true, quiet, later), Step::Restart);
        assert_eq!(decide(false, true, quiet, later), Step::Wait);
        assert_eq!(decide(true, false, quiet, later), Step::Wait);
        assert_eq!(decide(true, true, None, later), Step::Wait);
        assert_eq!(
            decide(true, true, quiet, later - Duration::from_secs(1)),
            Step::Wait
        );
    }

    #[test]
    fn the_choice_is_stored_as_one_bool() {
        let on: Settings = serde_json::from_str(r#"{"auto":true}"#).unwrap();
        assert!(on.auto);
        assert!(!serde_json::from_str::<Settings>("{}").unwrap().auto);
        assert_eq!(
            serde_json::to_string(&Settings { auto: true }).unwrap(),
            r#"{"auto":true}"#
        );
    }

    /// Log lines written while a test runs.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
        type Writer = Captured;
        fn make_writer(&'a self) -> Captured {
            self.clone()
        }
    }

    fn read_logged(path: std::path::PathBuf) -> (bool, String) {
        let log = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_ansi(false)
            .finish();
        let on = tracing::subscriber::with_default(subscriber, || load_at(Ok(path)));
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        (on, text)
    }

    #[test]
    fn a_missing_file_reads_as_off_quietly_and_a_corrupt_one_reads_as_off_with_a_warning() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("updates.json");
        assert_eq!(read_logged(path.clone()), (false, String::new()));
        std::fs::write(&path, br#"{"auto":true}"#).unwrap();
        assert_eq!(read_logged(path.clone()), (true, String::new()));
        std::fs::write(&path, b"{ not json").unwrap();
        let (on, log) = read_logged(path.clone());
        assert!(!on);
        assert!(
            log.contains("WARN") && log.contains("the automatic update setting could not be read"),
            "{log}"
        );
        set_auto_file(&path, true).unwrap();
        assert!(read_logged(path).0, "the next change rewrites it");
    }

    #[test]
    fn the_six_hour_check_runs_only_when_nothing_is_on_its_way_or_waiting() {
        let current = String::from("1.0.0");
        let version = String::from("1.1.0");
        let states = [
            (
                Status::Idle {
                    current: current.clone(),
                },
                true,
            ),
            (
                Status::Current {
                    current: current.clone(),
                },
                true,
            ),
            (
                Status::Failed {
                    current: current.clone(),
                    kind: Failure::Check,
                },
                true,
            ),
            (
                Status::Checking {
                    current: current.clone(),
                },
                false,
            ),
            (
                Status::Downloading {
                    current: current.clone(),
                    version: version.clone(),
                    downloaded: 1,
                    total: None,
                },
                false,
            ),
            (
                Status::Installing {
                    current: current.clone(),
                    version: version.clone(),
                },
                false,
            ),
            (
                Status::Ready {
                    current,
                    version,
                    auto: true,
                    waiting_on: None,
                },
                false,
            ),
        ];
        for (status, checks) in states {
            assert_eq!(checks_again(&status), checks, "{status:?}");
        }
    }

    #[test]
    fn a_day_of_waiting_names_a_program_or_what_is_open_and_nothing_else() {
        use crate::host::Blocker;
        let day = NAME_AFTER;
        let soon = NAME_AFTER - Duration::from_secs(1);
        let program = |name: &str| Waiting::Program { name: name.into() };
        assert_eq!(
            waiting(day, &Some(Blocker::Program("npm".into()))),
            Some(program("npm"))
        );
        assert_eq!(
            waiting(day, &Some(Blocker::Terminal("vim".into()))),
            Some(program("vim"))
        );
        assert_eq!(waiting(day, &Some(Blocker::Open)), Some(Waiting::Open));
        assert_eq!(waiting(soon, &Some(Blocker::Open)), None);
        assert_eq!(waiting(soon, &Some(Blocker::Program("npm".into()))), None);
        for other in [
            Blocker::Working,
            Blocker::Question,
            Blocker::Waiting,
            Blocker::Schedule,
            Blocker::Typing,
            Blocker::Starting,
        ] {
            assert_eq!(waiting(day, &Some(other)), None);
        }
        assert_eq!(waiting(day, &None), None);
        assert_eq!(
            serde_json::to_string(&Waiting::Open).unwrap(),
            r#"{"kind":"open"}"#
        );
        assert_eq!(
            serde_json::to_string(&program("npm")).unwrap(),
            r#"{"kind":"program","name":"npm"}"#
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_six_hour_loop_checks_when_nothing_is_on_its_way_and_ends_with_its_owner() {
        use std::sync::atomic::AtomicUsize;

        let current = String::from("1.0.0");
        let version = String::from("1.1.0");
        let status = Arc::new(Mutex::new(Status::Idle {
            current: current.clone(),
        }));
        let on = Arc::new(AtomicBool::new(true));
        let checks = Arc::new(AtomicUsize::new(0));
        let (owner, stop) = watch::channel(());
        let task = tokio::spawn(recheck(
            stop,
            CHECK_EVERY,
            {
                let on = on.clone();
                move || on.load(Ordering::Acquire)
            },
            {
                let status = status.clone();
                move || status.lock().unwrap().clone()
            },
            {
                let checks = checks.clone();
                move || {
                    let checks = checks.clone();
                    async move {
                        checks.fetch_add(1, Ordering::AcqRel);
                    }
                }
            },
        ));
        let tick = CHECK_EVERY + Duration::from_secs(1);
        let checked = || checks.load(Ordering::Acquire);

        tokio::time::sleep(tick).await;
        assert_eq!(checked(), 1, "Idle");
        *status.lock().unwrap() = Status::Current {
            current: current.clone(),
        };
        tokio::time::sleep(tick).await;
        assert_eq!(checked(), 2, "Current");
        *status.lock().unwrap() = Status::Failed {
            current: current.clone(),
            kind: Failure::Check,
        };
        tokio::time::sleep(tick).await;
        assert_eq!(checked(), 3, "Failed");

        for busy in [
            Status::Checking {
                current: current.clone(),
            },
            Status::Downloading {
                current: current.clone(),
                version: version.clone(),
                downloaded: 1,
                total: None,
            },
            Status::Installing {
                current: current.clone(),
                version: version.clone(),
            },
            Status::Ready {
                current: current.clone(),
                version: version.clone(),
                auto: true,
                waiting_on: None,
            },
        ] {
            *status.lock().unwrap() = busy.clone();
            tokio::time::sleep(tick).await;
            assert_eq!(checked(), 3, "{busy:?}");
        }

        *status.lock().unwrap() = Status::Current { current };
        on.store(false, Ordering::Release);
        tokio::time::sleep(tick).await;
        assert_eq!(checked(), 3, "the switch is off");

        drop(owner);
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("the loop ends when its owner is dropped")
            .unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_replacement_probe_needs_an_app_bundle() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("ark-desktop");
        let error = replacement_location_for(&executable).unwrap_err();
        assert!(error.to_string().contains("app bundle"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_replacement_probe_accepts_a_writable_bundle_folder() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("ARK.app/Contents/MacOS/ark-desktop");
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        replacement_location_for(&executable).unwrap();
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}
