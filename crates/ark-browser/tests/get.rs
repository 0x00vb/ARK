//! ARK's own browser, fetched from a local server that serves a small archive built in the
//! test. Nothing here reaches the internet; the live fetch is `tests/get_live.rs`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ark_browser::get::{
    Bounds, GetState, Getter, Look, Pin, Platform, Source, Unavailable, Unready,
};
use ark_browser::{Browser, BrowserService, Seen, OPEN};
use ark_tools::{Adapter, BlobResolver, RunCtx};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The whole archive, or the part a range asks for.
    Whole,
    /// The whole archive in pieces, one every few milliseconds.
    Slow,
    /// Half the archive, then nothing.
    HalfThenHang,
    /// The request is read and never answered.
    Silent,
}

struct Server {
    base: String,
    gets: Arc<AtomicUsize>,
    ranges: Arc<Mutex<Vec<String>>>,
    mode: Arc<Mutex<Mode>>,
}

impl Server {
    fn set(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }
}

async fn serve(body: Vec<u8>) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = Server {
        base: format!("http://{}", listener.local_addr().unwrap()),
        gets: Arc::default(),
        ranges: Arc::default(),
        mode: Arc::new(Mutex::new(Mode::Whole)),
    };
    let (gets, ranges, mode) = (
        server.gets.clone(),
        server.ranges.clone(),
        server.mode.clone(),
    );
    let body = Arc::new(body);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let (gets, ranges, mode, body) =
                (gets.clone(), ranges.clone(), mode.clone(), body.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buffer = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buffer[..n]),
                    }
                }
                gets.fetch_add(1, Ordering::SeqCst);
                let text = String::from_utf8_lossy(&head).to_lowercase();
                let from = text
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| r.trim_end_matches('-').parse::<usize>().ok());
                if let Some(from) = from {
                    ranges.lock().unwrap().push(format!("bytes={from}-"));
                }
                let mode = *mode.lock().unwrap();
                if mode == Mode::Silent {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                    return;
                }
                let start = from.unwrap_or(0).min(body.len());
                let rest = &body[start..];
                let header = match from {
                    Some(_) => format!(
                        "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\ncontent-range: bytes {start}-{}/{}\r\nconnection: close\r\n\r\n",
                        rest.len(),
                        body.len() - 1,
                        body.len()
                    ),
                    None => format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        rest.len()
                    ),
                };
                if stream.write_all(header.as_bytes()).await.is_err() {
                    return;
                }
                match mode {
                    Mode::HalfThenHang => {
                        let _ = stream.write_all(&rest[..body.len() / 2]).await;
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                    }
                    Mode::Slow => {
                        for piece in rest.chunks(64 * 1024) {
                            if stream.write_all(piece).await.is_err() {
                                return;
                            }
                            tokio::time::sleep(Duration::from_millis(25)).await;
                        }
                    }
                    _ => {
                        let _ = stream.write_all(rest).await;
                    }
                }
            });
        }
    });
    server
}

/// What the fixture "browser" does: it answers `--version`, writes a marker when it runs,
/// and for a launch writes the DevTools port file the real one writes (nothing listens).
fn program(marker: &Path) -> String {
    format!(
        "#!/bin/sh\ntouch '{}'\ncase \"$1\" in\n  --version) echo 'Fixture Chrome 1' ;;\n  --user-data-dir=*) d=${{1#--user-data-dir=}}; printf '1\\n/devtools/browser/x\\n' > \"$d/DevToolsActivePort\"; exec sleep 30 ;;\nesac\n",
        marker.display()
    )
}

fn archive(marker: &Path, size: usize) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer
        .start_file("chrome-test/chrome", options.unix_permissions(0o755))
        .unwrap();
    writer.write_all(program(marker).as_bytes()).unwrap();
    writer
        .start_file("chrome-test/data.bin", options.unix_permissions(0o644))
        .unwrap();
    let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
    writer.write_all(&data).unwrap();
    writer.finish().unwrap().into_inner()
}

fn pin_of(bytes: &[u8]) -> Pin {
    let hash: &'static str = Box::leak(format!("{:x}", Sha256::digest(bytes)).into_boxed_str());
    Pin {
        platform: Platform::current().expect("a platform with a pin"),
        version: "1.0.0.0",
        sha256: hash,
        bytes: bytes.len() as u64,
        exe: "chrome-test/chrome",
    }
}

fn bounds() -> Bounds {
    let ms = Duration::from_millis;
    Bounds {
        connect: ms(5000),
        headers: ms(2000),
        body_idle: ms(2000),
        stall: ms(150),
        beat: ms(40),
        fresh: ms(4000),
        unpack: Duration::from_secs(30),
        version: Duration::from_secs(10),
        stuck: Duration::from_secs(3600),
        asked: Duration::from_secs(30),
        poll: ms(20),
        backoff_min: ms(20),
        backoff_max: ms(100),
        integrity_max: ms(200),
    }
}

fn source(server: &Server, pin: Pin) -> Source {
    Source::Given {
        base: server.base.clone(),
        pins: vec![pin],
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    server: Server,
    pin: Pin,
    marker: PathBuf,
    size: usize,
}

impl Fixture {
    async fn new(size: usize) -> Option<Fixture> {
        Platform::current()?;
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let bytes = archive(&marker, size);
        let pin = pin_of(&bytes);
        Some(Fixture {
            server: serve(bytes).await,
            dir,
            pin,
            marker,
            size,
        })
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("chrome")
    }

    fn getter(&self, id: u32, bounds: Bounds) -> Arc<Getter> {
        Getter::new(self.root(), source(&self.server, self.pin), bounds, id)
    }

    fn copy(&self) -> PathBuf {
        self.root()
            .join(format!("1.0.0.0-{}", self.pin.platform.name()))
    }

    fn fetch_folders(&self) -> Vec<String> {
        std::fs::read_dir(self.root())
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with(".get-"))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Ask the way the Browser pane does, until there is a browser.
async fn ready(getter: &Arc<Getter>) -> PathBuf {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        if let Look::Ready(path) = getter.look(false) {
            return path;
        }
        assert!(
            Instant::now() < until,
            "no browser in time: {:?}",
            getter.state()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_fixture_archive_is_fetched_checked_and_renamed_into_place() {
    let Some(f) = Fixture::new(400_000).await else {
        return;
    };
    let getter = f.getter(1, bounds());
    assert!(getter.installed().is_none());
    let path = ready(&getter).await;
    assert_eq!(path, f.copy().join("chrome-test/chrome"));
    assert!(path.is_file());
    let size = std::fs::metadata(f.copy().join("chrome-test/data.bin"))
        .unwrap()
        .len();
    assert_eq!(size as usize, f.size);
    assert!(f.marker.exists(), "the program was run once, for --version");
    until("the fetch folder is gone", || f.fetch_folders().is_empty()).await;
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 1);
    assert_eq!(getter.installed(), Some(path.clone()));
    // The next process finds it and fetches nothing.
    let next = f.getter(2, bounds());
    assert_eq!(next.look(false), Look::Ready(path));
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_wrong_hash_never_unpacks_or_runs_anything() {
    let Some(mut f) = Fixture::new(100_000).await else {
        return;
    };
    f.pin.sha256 = "0".repeat(64).leak();
    let getter = f.getter(1, bounds());
    let _ = getter.look(false);
    // The first answer is whole and wrong. The retry then waits for an answer that never
    // comes, so no archive of a later attempt is on disk when it is looked at.
    until("the first request", || {
        f.server.gets.load(Ordering::SeqCst) >= 1
    })
    .await;
    f.server.set(Mode::Silent);
    until("the retry", || {
        let _ = getter.look(false);
        f.server.gets.load(Ordering::SeqCst) >= 2
    })
    .await;
    assert!(!f.copy().exists(), "nothing was put in place");
    assert!(!f.marker.exists(), "nothing was run");
    assert!(
        !f.root().join(".get-1/unpack").exists(),
        "nothing was unpacked"
    );
    assert!(
        !f.root().join(".get-1/archive.zip").exists(),
        "the archive was deleted"
    );
}

#[tokio::test]
async fn a_half_download_never_counts_and_resumes_with_range() {
    let Some(f) = Fixture::new(400_000).await else {
        return;
    };
    f.server.set(Mode::HalfThenHang);
    let getter = f.getter(1, bounds());
    let _ = getter.look(false);
    until("the half arrived and the attempt let go", || {
        let _ = getter.look(false);
        matches!(getter.state(), GetState::Waiting { .. })
    })
    .await;
    assert!(!f.copy().exists(), "half an archive is never a copy");
    let half = std::fs::metadata(f.root().join(".get-1/archive.zip"))
        .unwrap()
        .len();
    assert!(half > 0);
    f.server.set(Mode::Whole);
    let path = ready(&getter).await;
    assert!(path.is_file());
    let ranges = f.server.ranges.lock().unwrap().clone();
    assert_eq!(ranges, [format!("bytes={half}-")]);
}

#[tokio::test]
async fn two_first_uses_share_one_download() {
    let Some(f) = Fixture::new(1_000_000).await else {
        return;
    };
    f.server.set(Mode::Slow);
    let getter = f.getter(1, bounds());
    let askers: Vec<_> = (0..6)
        .map(|_| {
            let getter = getter.clone();
            tokio::spawn(async move { ready(&getter).await })
        })
        .collect();
    for asker in askers {
        asker.await.unwrap();
    }
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn two_processes_share_one_download() {
    let Some(f) = Fixture::new(1_000_000).await else {
        return;
    };
    f.server.set(Mode::Slow);
    let (one, two) = (f.getter(1, bounds()), f.getter(2, bounds()));
    let (a, b) = tokio::join!(ready(&one), async {
        until("the first process began", || {
            f.server.gets.load(Ordering::SeqCst) == 1
        })
        .await;
        ready(&two).await
    });
    assert_eq!(a, b);
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_dead_processes_partial_download_is_taken_over() {
    let Some(f) = Fixture::new(400_000).await else {
        return;
    };
    let bytes = archive(&f.marker, f.size);
    let dead = f.root().join(".get-99");
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::write(dead.join("lock"), "").unwrap();
    std::fs::write(dead.join("archive.zip"), &bytes[..bytes.len() / 3]).unwrap();
    let getter = f.getter(1, bounds());
    ready(&getter).await;
    let ranges = f.server.ranges.lock().unwrap().clone();
    assert_eq!(ranges, [format!("bytes={}-", bytes.len() / 3)]);
    assert!(!dead.exists(), "the dead process's folder is gone");
}

#[tokio::test]
async fn a_holder_whose_server_stops_sending_lets_go_and_another_process_resumes() {
    let Some(f) = Fixture::new(400_000).await else {
        return;
    };
    f.server.set(Mode::HalfThenHang);
    let quiet = Bounds {
        asked: Duration::from_millis(30),
        ..bounds()
    };
    let one = f.getter(1, quiet);
    let _ = one.look(false);
    until("the holder let go", || {
        matches!(one.state(), GetState::Idle)
    })
    .await;
    let half = std::fs::metadata(f.root().join(".get-1/archive.zip"))
        .unwrap()
        .len();
    f.server.set(Mode::Whole);
    let two = f.getter(2, bounds());
    ready(&two).await;
    let ranges = f.server.ranges.lock().unwrap().clone();
    assert_eq!(ranges, [format!("bytes={half}-")]);
    until("the fetch folder is gone", || f.fetch_folders().is_empty()).await;
}

#[tokio::test]
async fn a_holder_that_never_answers_headers_lets_go_within_its_bound() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    f.server.set(Mode::Silent);
    let getter = f.getter(1, bounds());
    let _ = getter.look(false);
    until("the attempt ended", || {
        let _ = getter.look(false);
        matches!(getter.state(), GetState::Waiting { .. })
    })
    .await;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(f.root().join(".get-1/lock"))
        .unwrap();
    // Free between attempts, or taken again by the next one: it is never held while stuck.
    until("the lock is free", || lock.try_lock().is_ok()).await;
}

#[tokio::test]
async fn a_frozen_holder_does_not_stop_another_process_from_getting_its_own_copy() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let frozen = f.root().join(".get-77");
    std::fs::create_dir_all(&frozen).unwrap();
    let lock = std::fs::File::create(frozen.join("lock")).unwrap();
    lock.try_lock().unwrap();
    lock.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let getter = f.getter(1, bounds());
    ready(&getter).await;
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 1);
    assert!(frozen.exists(), "a folder whose lock is held is left alone");
}

#[tokio::test]
async fn a_holder_that_keeps_touching_its_lock_is_waited_for() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let busy = f.root().join(".get-77");
    std::fs::create_dir_all(&busy).unwrap();
    let lock = std::fs::File::create(busy.join("lock")).unwrap();
    lock.try_lock().unwrap();
    let getter = f.getter(1, bounds());
    let _ = getter.look(false);
    for _ in 0..15 {
        lock.set_modified(std::time::SystemTime::now()).unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert_eq!(
        f.server.gets.load(Ordering::SeqCst),
        0,
        "it waits while the other works"
    );
    drop(lock);
    ready(&getter).await;
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn no_build_or_off_is_unavailable_install_and_never_fetches() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let install = Look::Unready(Unready::Unavailable {
        why: Unavailable::Install,
    });
    let off = Getter::new(f.root(), Source::Off, bounds(), 1);
    assert_eq!(off.look(false), install);
    assert_eq!(off.look(true), install);
    let no_build = Source::Given {
        base: f.server.base.clone(),
        pins: Vec::new(),
    };
    let none = Getter::new(f.root(), no_build, bounds(), 2);
    assert_eq!(none.look(false), install);
    assert_eq!(f.server.gets.load(Ordering::SeqCst), 0);
    assert!(f.fetch_folders().is_empty());
}

#[tokio::test]
async fn a_program_that_will_not_run_says_install_and_is_not_kept() {
    let Some(mut f) = Fixture::new(100_000).await else {
        return;
    };
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file(
            "chrome-test/chrome",
            zip::write::SimpleFileOptions::default().unix_permissions(0o755),
        )
        .unwrap();
    writer
        .write_all(
            b"#!/bin/sh\necho 'error while loading shared libraries: libnss3.so' >&2\nexit 127\n",
        )
        .unwrap();
    let broken = writer.finish().unwrap().into_inner();
    f.pin = pin_of(&broken);
    let server = serve(broken).await;
    let getter = Getter::new(f.root(), source(&server, f.pin), bounds(), 1);
    let _ = getter.look(false);
    until("the person is told", || {
        let _ = getter.look(false);
        getter.state() == GetState::Failed(Unavailable::Install)
    })
    .await;
    assert!(!f.copy().exists());
    assert_eq!(
        server.gets.load(Ordering::SeqCst),
        1,
        "no retry for what a retry cannot fix"
    );
}

#[tokio::test]
async fn a_fetch_that_keeps_failing_says_what_the_person_can_do_after_the_stuck_bound() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    f.server.set(Mode::Silent);
    let quick = Bounds {
        stuck: Duration::from_millis(2000),
        ..bounds()
    };
    let getter = f.getter(1, quick);
    let _ = getter.look(false);
    let mut seen = Vec::new();
    until("stuck", || {
        let Look::Unready(why) = getter.look(false) else {
            panic!("a browser")
        };
        seen.push(why);
        matches!(why, Unready::Getting { stuck: true, .. })
    })
    .await;
    assert!(
        seen.iter()
            .any(|w| matches!(w, Unready::Getting { stuck: false, .. })),
        "not stuck at first"
    );
    f.server.set(Mode::Whole);
    ready(&getter).await;
}

#[tokio::test]
async fn nobody_asking_ends_the_retries_until_the_next_need() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    f.server.set(Mode::Silent);
    let quiet = Bounds {
        asked: Duration::from_millis(30),
        ..bounds()
    };
    let getter = f.getter(1, quiet);
    let _ = getter.look(false);
    until("it rests", || getter.state() == GetState::Idle).await;
    let gets = f.server.gets.load(Ordering::SeqCst);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(60)).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    assert_eq!(
        f.server.gets.load(Ordering::SeqCst),
        gets,
        "no retry nobody waits for"
    );
    f.server.set(Mode::Whole);
    ready(&getter).await;
}

struct NoBlobs;
impl BlobResolver for NoBlobs {
    fn path(&self, _: &ark_core::ArtifactId) -> Option<PathBuf> {
        None
    }
    fn read(&self, id: &ark_core::ArtifactId) -> ark_tools::Result<Vec<u8>> {
        Err(ark_tools::AdapterError::ArtifactNotFound(id.to_string()))
    }
}

/// The service reads `ARK_BROWSER_BIN` and `ARK_BROWSER_GET`: tests that set them take turns.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// No installed browser, wherever this runs: the override names a file that is not there.
fn no_installed_browser() {
    std::env::set_var("ARK_BROWSER_BIN", "/no/such/browser");
    std::env::remove_var("ARK_BROWSER_GET");
}

fn service(f: &Fixture, getter: Arc<Getter>) -> Arc<BrowserService> {
    BrowserService::new(f.dir.path().join("service"))
        .allow_private(true)
        .getting(getter)
}

fn unready(seen: Seen) -> Unready {
    match seen {
        Seen::Unready(why) => why,
        Seen::Frame(_) => panic!("a page was shown"),
    }
}

#[tokio::test]
async fn an_installed_browser_wins_and_one_installed_later_is_found_at_next_start() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let _env = ENV.lock().await;
    no_installed_browser();
    f.server.set(Mode::Silent);
    let svc = service(&f, f.getter(1, bounds()));
    assert!(svc.browser().is_none());
    let surface = svc.surface("chat");
    let first = unready(surface.snapshot(640, 480).await.unwrap());
    assert!(matches!(first, Unready::Getting { .. }), "{first:?}");
    until("the fetch began", || {
        f.server.gets.load(Ordering::SeqCst) == 1
    })
    .await;
    // A browser is installed while ARK is still getting its own: the next look uses it.
    let installed = f.dir.path().join("installed-browser");
    std::fs::write(&installed, program(&f.dir.path().join("installed-ran"))).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::env::set_var("ARK_BROWSER_BIN", &installed);
    assert_eq!(svc.browser(), Some(installed));
    let next = surface.snapshot(640, 480).await;
    assert!(
        !matches!(next, Ok(Seen::Unready(_))),
        "the installed browser was not used"
    );
    assert!(
        f.dir.path().join("installed-ran").exists(),
        "it was started"
    );
    assert_eq!(
        f.server.gets.load(Ordering::SeqCst),
        1,
        "and nothing more was fetched"
    );
}

#[tokio::test]
async fn an_agent_call_waits_for_the_get_within_its_bound() {
    let Some(f) = Fixture::new(1_000_000).await else {
        return;
    };
    let _env = ENV.lock().await;
    no_installed_browser();
    f.server.set(Mode::Slow);
    let ctx = RunCtx::new(&NoBlobs);
    let open = json!({ "url": "http://127.0.0.1:1/" });

    // Past its bound the agent gets a result, not an error, and the fetch goes on.
    let svc = service(&f, f.getter(1, bounds())).get_wait(Duration::from_millis(100));
    let agent: Browser = svc.for_owner("agent");
    let told = agent
        .run(OPEN, open.clone(), &ctx)
        .await
        .expect("a result, not an error")
        .output;
    assert_eq!(told["status"], "preparing");
    assert!(
        told["message"]
            .as_str()
            .unwrap()
            .contains("Try again in a few minutes"),
        "{told}"
    );
    until("the fetch went on", || svc.browser().is_some()).await;

    // Within its bound it waits for the fetch and then goes on to use the browser.
    let other = Fixture::new(1_000_000).await.unwrap();
    other.server.set(Mode::Slow);
    let svc = service(&other, other.getter(1, bounds())).get_wait(Duration::from_secs(20));
    let started = Instant::now();
    let error = svc
        .for_owner("agent")
        .run(OPEN, open, &ctx)
        .await
        .err()
        .expect("the fixture is no real browser");
    assert!(
        started.elapsed() > Duration::from_millis(300),
        "it waited for the fetch"
    );
    assert!(!error.to_string().contains("set up"), "{error}");
    assert!(other.marker.exists(), "the fetched browser was started");
}

#[tokio::test]
async fn a_fetch_turned_off_says_install_and_an_agent_is_told_so() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let _env = ENV.lock().await;
    no_installed_browser();
    std::env::set_var("ARK_BROWSER_GET", "off");
    let svc = BrowserService::new(f.dir.path().join("service")).allow_private(true);
    std::env::remove_var("ARK_BROWSER_GET");
    let why = unready(svc.surface("chat").snapshot(640, 480).await.unwrap());
    assert_eq!(
        why,
        Unready::Unavailable {
            why: Unavailable::Install
        }
    );
    let error = svc
        .for_owner("agent")
        .run(
            OPEN,
            json!({ "url": "http://127.0.0.1:1/" }),
            &RunCtx::new(&NoBlobs),
        )
        .await
        .err()
        .expect("an error the agent can pass on");
    assert!(error.to_string().contains("install"), "{error}");
}

/// An address that is not allowed says so at once, not after the wait for a browser.
#[tokio::test]
async fn an_address_that_is_refused_is_refused_before_the_wait_for_a_browser() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let _env = ENV.lock().await;
    no_installed_browser();
    std::env::set_var("ARK_BROWSER_GET", "off");
    let svc = BrowserService::new(f.dir.path().join("service"));
    std::env::remove_var("ARK_BROWSER_GET");
    let error = svc
        .for_owner("agent")
        .run(
            OPEN,
            json!({ "url": "http://127.0.0.1:1/" }),
            &RunCtx::new(&NoBlobs),
        )
        .await
        .err()
        .expect("a refusal")
        .to_string();
    assert!(error.contains("refused"), "{error}");
}

#[tokio::test]
async fn a_copy_another_process_may_run_is_kept_and_a_free_one_is_removed() {
    let Some(f) = Fixture::new(100_000).await else {
        return;
    };
    let old = f.getter(1, bounds());
    ready(&old).await;
    let old_copy = f.copy();
    let newer = Pin {
        version: "1.0.0.1",
        ..f.pin
    };
    let new = |id| Getter::new(f.root(), source(&f.server, newer), bounds(), id);
    let fetcher = new(2);
    let _ = fetcher.look(false);
    let newer_exe = f
        .root()
        .join(format!("1.0.0.1-{}", newer.platform.name()))
        .join(newer.exe);
    until("the newer copy is in place", || newer_exe.is_file()).await;

    let _kept = new(3);
    assert!(old_copy.is_dir(), "a copy a process holds is not removed");

    drop((old, fetcher));
    let _cleaned = new(4);
    assert!(!old_copy.exists(), "a copy nobody holds is removed");
}
