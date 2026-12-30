//! The Browser capability against the Chromium-family browser on this machine and a small site
//! on loopback. Skipped when no such browser is installed.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use ark_browser::accounts::{Clock, FakeClock, SplitMix};
use ark_browser::{
    distill, BrowserService, CLICK, NEEDS_PERSON, OPEN, READ, SCREENSHOT, TYPE, UPLOAD, WAIT,
};
use ark_tools::{Adapter, BlobResolver, RunCtx};
use serde_json::{json, Value};

/// The page a person's surface shows now.
async fn shot(surface: &ark_browser::Surface) -> ark_browser::SurfaceSnapshot {
    match surface.snapshot(640, 480).await.unwrap() {
        ark_browser::Seen::Frame(frame) => frame,
        ark_browser::Seen::Unready(why) => panic!("no page yet: {why:?}"),
    }
}

struct NoBlobs;
impl BlobResolver for NoBlobs {
    fn path(&self, _: &ark_core::ArtifactId) -> Option<std::path::PathBuf> {
        None
    }
    fn read(&self, id: &ark_core::ArtifactId) -> ark_tools::Result<Vec<u8>> {
        Err(ark_tools::AdapterError::ArtifactNotFound(id.to_string()))
    }
}

const SITE_CONNECTIONS: usize = 16;
const SITE_HEADER_BYTES: usize = 8192;
const SITE_REQUEST_LIMIT: Duration = Duration::from_secs(5);

struct Site {
    url: String,
    addr: SocketAddr,
    first_accepted: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    connection_errors: Arc<[std::sync::atomic::AtomicUsize; 2]>,
}

impl Drop for Site {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            // A closed receiver is reported by joining its failed server thread below.
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            if let Err(error) = thread.join() {
                if !std::thread::panicking() {
                    std::panic::resume_unwind(error);
                }
            }
        }
        let expired = self.connection_errors[0].load(std::sync::atomic::Ordering::Relaxed);
        let disconnected = self.connection_errors[1].load(std::sync::atomic::Ordering::Relaxed);
        if expired != 0 || disconnected != 0 {
            eprintln!("fixture connections: {expired} expired, {disconnected} disconnected");
        }
    }
}

/// A site: a form that greets, sets a cookie, and a page that shows the cookies it got.
fn site() -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let (stop, mut stopped) = tokio::sync::oneshot::channel();
    let first_accepted = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let accepted = first_accepted.clone();
    let connection_errors: Arc<[std::sync::atomic::AtomicUsize; 2]> =
        Arc::new(std::array::from_fn(|_| {
            std::sync::atomic::AtomicUsize::new(0)
        }));
    let errors = connection_errors.clone();
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let mut requests = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut stopped => break,
                    completed = requests.join_next(), if !requests.is_empty() => {
                        completed.unwrap().unwrap();
                    }
                    connection = listener.accept(), if requests.len() < SITE_CONNECTIONS => {
                        let (stream, _) = connection.unwrap();
                        *accepted.0.lock().unwrap() = true;
                        accepted.1.notify_all();
                        let errors = errors.clone();
                        requests.spawn(async move {
                            match tokio::time::timeout(SITE_REQUEST_LIMIT, serve_site(stream)).await {
                                Ok(Ok(())) => (),
                                Err(_) => { errors[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                                Ok(Err(error)) if matches!(error.kind(),
                                    std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset) => {
                                    errors[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                }
                                Ok(Err(error)) => panic!("fixture request failed: {error}"),
                            }
                        });
                    }
                }
            }
            requests.abort_all();
            while let Some(completed) = requests.join_next().await {
                if let Err(error) = completed {
                    assert!(error.is_cancelled(), "fixture request panicked: {error}");
                }
            }
        });
    });
    Site {
        url: format!("http://{addr}"),
        addr,
        first_accepted,
        stop: Some(stop),
        thread: Some(thread),
        connection_errors,
    }
}

async fn serve_site(mut stream: tokio::net::TcpStream) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = [0u8; SITE_HEADER_BYTES];
    let mut used = 0;
    while !buf[..used].windows(4).any(|bytes| bytes == b"\r\n\r\n") {
        if used == buf.len() {
            return stream.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
        }
        let read = stream.read(&mut buf[used..]).await?;
        if read == 0 {
            return Ok(());
        }
        used += read;
    }
    let req =
        match std::str::from_utf8(&buf[..used]) {
            Ok(req) => req,
            Err(_) => return stream
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await,
        };
    let path = req.split_whitespace().nth(1).unwrap_or("/");
    let cookie = req
        .lines()
        .find_map(|line| {
            line.strip_prefix("Cookie: ")
                .or_else(|| line.strip_prefix("cookie: "))
        })
        .unwrap_or("none");
    let mut status = "200 OK";
    let (extra, body) = if path.starts_with("/upload") {
        let multiple = if path.contains("multiple") {
            " multiple"
        } else {
            ""
        };
        (
            "",
            format!("<title>Upload</title><label for=f>Pick a photo</label><input id=f type=file accept=\"image/*\"{multiple} style=\"display:none\" onchange=\"document.getElementById('out').textContent = [...this.files].map(f => f.name + ':' + f.size).join(',')\"><p id=out>none</p>"),
        )
    } else if path.starts_with("/chooser") {
        let multiple = if path.starts_with("/chooser-one") {
            ""
        } else {
            " multiple"
        };
        (
            "",
            format!("<title>Chooser</title><button id=b style='width:160px;height:50px' onclick=\"document.getElementById('f').click()\">Add photos</button><input id=f type=file{multiple} style=\"display:none\" onchange=\"document.getElementById('out').textContent = [...this.files].map(f => f.name + ':' + f.size).join(',')\"><p id=out>none</p>"),
        )
    } else if path.starts_with("/two-inputs") {
        (
            "",
            "<title>Two</title><label for=a>Front</label><input id=a type=file style=display:none><label for=b>Back</label><input id=b type=file style=display:none>".to_string(),
        )
    } else if path.starts_with("/accounts/login") {
        (
            "",
            "<title>Login</title><form><input name=username><input type=password name=password><button>Log in</button></form>".to_string(),
        )
    } else if path.starts_with("/signup") {
        (
            "",
            "<title>Sign up</title><input aria-label=Email><input type=password aria-label=Secret><input aria-label=Pass autocomplete=\"current-password\"><input aria-label=Fresh autocomplete=\"off new-password\">".to_string(),
        )
    } else if path.starts_with("/challenge/") {
        (
            "",
            "<title>Check</title><div role=dialog><h2>Confirm it's you</h2><input id=code aria-label=Code></div>".to_string(),
        )
    } else if path.starts_with("/xhr") {
        (
            "",
            "<title>Feed</title><p>Feed</p><script>fetch('/api/blocked').then(r => document.title = 'got ' + r.status)</script>".to_string(),
        )
    } else if path.starts_with("/api/blocked") {
        status = "403 Forbidden";
        ("", "{}".to_string())
    } else if path.starts_with("/post") {
        (
            "",
            "<title>Post</title><p>Enter the code to win. Try again later. Action blocked? no.</p><button>Like</button>".to_string(),
        )
    } else if let Some(v) = path.strip_prefix("/cookie?v=") {
        (
            "Set-Cookie: acct=",
            format!("<title>Cookie</title><p>set {v}</p>"),
        )
    } else if path.starts_with("/popup") {
        (
            "",
            "<title>Opening</title><button style='width:180px;height:80px' onclick=\"window.open('/hello?name=Popup')\">Open popup</button>".to_string(),
        )
    } else if let Some(q) = path.strip_prefix("/hello?name=") {
        (
            "Set-Cookie: seen=yes\r\n",
            format!(
                "<title>Hello</title><h1>Hello, {}</h1><a href=\"/\">Home</a>",
                q.replace('+', " ")
            ),
        )
    } else if path.starts_with("/whoami") {
        ("", format!("<title>Who</title><p>cookies: {cookie}</p>"))
    } else {
        (
            "",
            "<title>Greeter</title><main><h1>Greeter</h1><form action=\"/hello\"><label for=n>Your name</label><input autofocus oninput=\"document.title=this.value\" id=n name=name style=\"position:fixed;left:10px;top:10px;width:180px;height:32px\"><button>Greet me</button></form><a href=\"/whoami\">Who am I</a></main>".to_string(),
        )
    };
    let extra = if extra == "Set-Cookie: acct=" {
        let value = path.strip_prefix("/cookie?v=").unwrap_or("");
        format!("Set-Cookie: acct={value}\r\n")
    } else {
        extra.to_string()
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(reply.as_bytes()).await
}

#[test]
fn an_idle_site_socket_does_not_block_another_request() {
    let server = site();
    let mut idle = TcpStream::connect(server.addr).unwrap();
    idle.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    idle.set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let accepted = server.first_accepted.0.lock().unwrap();
    let (accepted, timeout) = server
        .first_accepted
        .1
        .wait_timeout_while(accepted, Duration::from_secs(2), |accepted| !*accepted)
        .unwrap();
    assert!(
        *accepted && !timeout.timed_out(),
        "first idle socket was not accepted"
    );
    drop(accepted);

    let mut second = TcpStream::connect(server.addr).unwrap();
    second
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    second
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    second
        .write_all(b"GET /hello?name=Second HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    second.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
    assert!(response.contains("Hello, Second"), "{response}");

    idle.write_all(b"GET /hello?name=Idle HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    response.clear();
    idle.read_to_string(&mut response).unwrap();
    assert!(
        response.contains("Hello, Idle"),
        "the first socket stayed open: {response}"
    );
}

fn element(out: &Value, role: &str, name: &str) -> u64 {
    out["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == role && e["name"].as_str().unwrap_or("").contains(name))
        .unwrap_or_else(|| panic!("no {role} \"{name}\" in {out}"))["ref"]
        .as_u64()
        .unwrap()
}

#[tokio::test]
async fn agents_browse_apart_and_take_turns_on_the_signed_in_browser() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path())
        .allow_private(true)
        .signed_in_headless(true)
        .lease_idle(Duration::from_secs(1));
    if svc.browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Brave on this machine");
        return;
    }
    let server = site();
    let base = server.url.clone();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let bob = svc.for_owner("bob");

    // Open, see the elements, type and submit, follow the result.
    let page = alice
        .run(OPEN, json!({ "url": base }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    assert_eq!(page["title"], "Greeter");
    let field = element(&page, "textbox", "Your name");
    let (card, _) = distill(OPEN, &page).unwrap();
    assert!(card.starts_with("\"Greeter\" http://127.0.0.1:"), "{card}");
    assert!(
        card.contains(&format!("[{field}] textbox \"Your name\" = \"\"")),
        "{card}"
    );
    let done = alice
        .run(
            TYPE,
            json!({ "ref": field, "text": "Ada", "submit": true }),
            &ctx,
        )
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    assert!(
        done["text"].as_str().unwrap().contains("Hello, Ada"),
        "{done}"
    );
    let home = element(&done, "link", "Home");
    let back = alice
        .run(CLICK, json!({ "ref": home }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    assert_eq!(back["title"], "Greeter");
    let again = alice
        .run(READ, json!({}), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    assert_eq!(again["url"], back["url"]);
    assert!(alice.run(CLICK, json!({ "ref": 999 }), &ctx).await.is_err());

    // Each agent has its own cookies.
    let who = |o: Value| o["text"].as_str().unwrap_or("").to_string();
    let a = alice
        .run(OPEN, json!({ "url": format!("{base}/whoami") }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    let b = bob
        .run(OPEN, json!({ "url": format!("{base}/whoami") }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    assert!(who(a).contains("seen=yes"));
    assert!(
        who(b).contains("cookies: none"),
        "bob shares nothing with alice"
    );

    // The signed-in browser: one at a time; the other waits until the first is idle.
    alice
        .run(OPEN, json!({ "url": base, "signed_in": true }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap();
    assert_eq!(svc.signed_in_user().await.as_deref(), Some("alice"));
    let started = std::time::Instant::now();
    let b = bob
        .run(OPEN, json!({ "url": base, "signed_in": true }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap()
        .output;
    assert!(
        started.elapsed() >= Duration::from_millis(800),
        "bob waited for alice"
    );
    assert_eq!(b["signed_in"], true);
    assert_eq!(svc.signed_in_user().await.as_deref(), Some("bob"));
}

#[tokio::test]
async fn a_person_surface_has_its_own_context_frames_navigation_and_popups() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Brave on this machine");
        return;
    }
    let server = site();
    let base = server.url.clone();
    let first = svc.surface("chat-a");
    let second = svc.surface("chat-b");
    first.resize(640, 480, 1.0).await.unwrap();
    first.open(&base).await.unwrap();
    let frame = shot(&first).await;
    assert_eq!(frame.title, "Greeter");
    assert_eq!(frame.media_type, "image/jpeg");
    assert!(frame.image.len() > 100, "a rendered frame is returned");

    second.open(&format!("{base}/whoami")).await.unwrap();
    assert_eq!(shot(&second).await.title, "Who");
    assert_eq!(shot(&first).await.title, "Greeter");

    first
        .open(&format!("{base}/hello?name=Surface"))
        .await
        .unwrap();
    assert_eq!(shot(&first).await.title, "Hello");
    first.back().await.unwrap();
    for _ in 0..20 {
        if shot(&first).await.title == "Greeter" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(shot(&first).await.title, "Greeter");
    first.open(&base).await.unwrap();
    for _ in 0..20 {
        if !shot(&first).await.loading {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    first.text("Keys").await.unwrap();
    assert_eq!(shot(&first).await.title, "Keys");
    first.key("keyDown", "Enter", "Enter", 0).await.unwrap();
    first.key("keyUp", "Enter", "Enter", 0).await.unwrap();
    for _ in 0..20 {
        if shot(&first).await.title == "Hello" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(shot(&first).await.title, "Hello");

    first.open(&format!("{base}/popup")).await.unwrap();
    first
        .pointer("mousePressed", 60.0, 40.0, "left", 1)
        .await
        .unwrap();
    first
        .pointer("mouseReleased", 60.0, 40.0, "left", 1)
        .await
        .unwrap();
    let mut title = String::new();
    for _ in 0..40 {
        title = shot(&first).await.title;
        if title == "Hello" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(title, "Hello", "the newest popup replaces the tracked page");
    first.stop().await.unwrap();
    first.reload().await.unwrap();
    first.close().await.unwrap();
    second.close().await.unwrap();
}

#[tokio::test]
async fn this_machine_is_refused_unless_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path());
    let page = svc.for_owner("a");
    let e = page
        .run(
            OPEN,
            json!({ "url": "http://127.0.0.1:9/" }),
            &RunCtx::new(&NoBlobs),
        )
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("refused"), "{e}");
    let _ = Arc::strong_count(&svc);
}

/// A page server: `/` links to `other`, `/away` redirects there (302), anything else says `name`.
fn pages(name: &'static str, other: Arc<std::sync::Mutex<String>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let other = other.lock().unwrap().clone();
            let reply = if path == "/later" {
                let body = format!(
                    "<title>later</title><script>setTimeout(() => location = \"{other}\", 4000)</script>"
                );
                format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
            } else if path == "/away" {
                format!("HTTP/1.1 302 Found\r\nlocation: {other}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            } else {
                let body = format!(
                    "<title>{name}</title><h1>This is {name}</h1><a href=\"{other}\">Elsewhere</a>"
                );
                format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
            };
            let _ = s.write_all(reply.as_bytes());
        }
    });
    port
}

/// The pages a project's own processes serve open (ADR 0046); nothing else on this computer
/// does, also when a link, a redirect or Back leads there, nor in the signed-in browser.
#[tokio::test]
async fn a_project_opens_the_pages_its_processes_serve_and_nothing_else_here() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path().join("b"));
    if svc.browser().is_none() {
        eprintln!("skipped: no Chromium-family browser");
        return;
    }
    let to_theirs = Arc::new(std::sync::Mutex::new(String::new()));
    let ours = pages("ours", to_theirs.clone());
    let theirs = pages("theirs", Arc::new(std::sync::Mutex::new("/".into())));
    *to_theirs.lock().unwrap() = format!("http://127.0.0.1:{theirs}/");
    let project = dir.path().join("project");
    let p = project.clone();
    assert!(svc.serve_local_pages(Arc::new(move |ws| if ws == p {
        vec![ours]
    } else {
        vec![]
    })));
    assert!(
        !svc.serve_local_pages(Arc::new(|_| vec![])),
        "the first wins"
    );

    let agent = svc.for_owner("a");
    let in_project = RunCtx::new(&NoBlobs).with_workspace(project.clone());
    let elsewhere = RunCtx::new(&NoBlobs).with_workspace(dir.path().join("other"));
    let open = |url: String, ctx: &'static RunCtx<'static>| {
        let agent = agent.clone();
        async move { agent.run(OPEN, json!({ "url": url }), ctx).await }
    };
    let in_project: &'static RunCtx<'static> = Box::leak(Box::new(in_project));
    let elsewhere: &'static RunCtx<'static> = Box::leak(Box::new(elsewhere));

    let page = open(format!("http://localhost:{ours}/"), in_project)
        .await
        .unwrap();
    assert!(
        page.output["text"]
            .as_str()
            .unwrap()
            .contains("This is ours"),
        "{}",
        page.output
    );
    let page = open(format!("http://0.0.0.0:{ours}/"), in_project)
        .await
        .unwrap();
    assert!(page.output["text"]
        .as_str()
        .unwrap()
        .contains("This is ours"));
    for typed in [
        format!("http://127.0.0.1:{ours}/"),
        format!("localhost:{ours}"),
    ] {
        // The second as a person types it, without a scheme: http on this computer.
        let page = open(typed, in_project).await.unwrap();
        assert!(page.output["text"]
            .as_str()
            .unwrap()
            .contains("This is ours"));
    }

    let refused = |r: ark_tools::Result<ark_tools::ActionOutput>| {
        let e = r.err().expect("refused").to_string();
        assert!(e.contains("refused"), "{e}");
        e
    };
    let e = refused(open(format!("http://127.0.0.1:{theirs}/"), in_project).await);
    assert!(e.contains("process of this project serves itself"), "{e}");
    refused(open(format!("http://localhost:{ours}/"), elsewhere).await);
    let e = refused(
        agent
            .run(
                OPEN,
                json!({ "url": format!("http://localhost:{ours}/"), "signed_in": true }),
                in_project,
            )
            .await,
    );
    assert!(
        e.contains("signed-in browser opens public pages only"),
        "{e}"
    );

    // A redirect from our page to theirs: refused, and the page is left blank.
    refused(open(format!("http://localhost:{ours}/away"), in_project).await);
    let now = agent.run(READ, json!({}), in_project).await.unwrap();
    assert!(
        !now.output["text"].as_str().unwrap_or("").contains("theirs"),
        "{}",
        now.output
    );

    // A link to theirs, then Back into it from the blank page.
    let page = open(format!("http://localhost:{ours}/"), in_project)
        .await
        .unwrap();
    let link = element(&page.output, "link", "Elsewhere");
    refused(agent.run(CLICK, json!({ "ref": link }), in_project).await);
    refused(agent.run(ark_browser::BACK, json!({}), in_project).await);

    // A page that moves itself to theirs after it opened: a screenshot is refused with no
    // picture, and the page is left blank like after any other refusal.
    open(format!("http://localhost:{ours}/later"), in_project)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(6000)).await;
    let e = refused(agent.run(SCREENSHOT, json!({}), in_project).await);
    assert!(e.contains("process of this project serves itself"), "{e}");
    let now = agent.run(READ, json!({}), in_project).await.unwrap();
    assert!(
        !now.output["text"].as_str().unwrap_or("").contains("theirs"),
        "{}",
        now.output
    );
}

/// An agent told "read my Gmail" learns from the action itself which browser holds the person's
/// accounts, and who signs in.
#[test]
fn open_says_the_persons_accounts_are_in_the_signed_in_browser() {
    let dir = tempfile::tempdir().unwrap();
    let actions = BrowserService::new(dir.path()).for_owner("alice").actions();
    let open = actions.iter().find(|a| a.name == OPEN).unwrap();
    let says = open.input_schema["properties"]["signed_in"]["description"]
        .as_str()
        .unwrap();
    assert!(says.contains("what is in an account of theirs"), "{says}");
    assert!(says.contains("ask them to sign in there"), "{says}");
}

#[test]
fn screenshot_is_listed_as_an_observe_action() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path());
    let actions = svc.for_owner("alice").actions();
    let shot = actions.iter().find(|a| a.name == SCREENSHOT).unwrap();
    assert_eq!(shot.risk, ark_core::RiskTier::Observe);
    assert!(shot.summary.contains("model provider"));
}

#[tokio::test]
async fn a_screenshot_of_a_local_page_is_a_jpeg() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Brave on this machine");
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    alice
        .run(OPEN, json!({ "url": server.url.clone() }), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap();
    let out = alice
        .run(SCREENSHOT, json!({}), &ctx)
        .await
        .map_err(|e| e.to_string())
        .unwrap();
    assert_eq!(out.output["title"], "Greeter");
    assert_eq!(out.pictures.len(), 1);
    assert_eq!(out.pictures[0].media_type, "image/jpeg");
    assert!(out.pictures[0].bytes.starts_with(b"\xff\xd8\xff"));
}

const T0: u64 = 1_800_000_000_000;

async fn call(
    browser: &ark_browser::Browser,
    action: &str,
    input: Value,
    ctx: &RunCtx<'_>,
) -> Result<Value, String> {
    browser
        .run(action, input, ctx)
        .await
        .map(|o| o.output)
        .map_err(|e| e.to_string())
}

fn paced(root: &std::path::Path) -> (Arc<BrowserService>, Arc<FakeClock>) {
    let clock = FakeClock::at(T0, 0);
    let env = ark_browser::accounts::Env {
        clock: clock.clone(),
        rng: Arc::new(SplitMix::seeded(5)),
    };
    let svc = BrowserService::new(root)
        .allow_private(true)
        .signed_in_headless(true)
        .with_env(env)
        .account_wait(Duration::from_secs(2));
    (svc, clock)
}

fn lock_file(root: &std::path::Path, id: &str) -> std::path::PathBuf {
    root.join("locks").join(format!(
        "{}.lock",
        ark_browser::accounts::AccountId::parse(id)
            .unwrap()
            .file_name()
    ))
}

#[tokio::test]
async fn a_login_page_pauses_and_marks_the_account() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Brave on this machine");
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let seen = svc.attention();
    let error = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/accounts/login/", server.url), "account": "ig:redagro.ar" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(
        error.contains(NEEDS_PERSON) && error.contains("sign in"),
        "{error}"
    );
    let id = ark_browser::accounts::AccountId::parse("ig:redagro.ar").unwrap();
    let account = svc.accounts().get(&id).await.unwrap();
    let pause = account.cooldown.expect("the account is paused");
    assert_eq!(pause.until_ms, None, "until the person clears it");
    assert!(
        !lock_file(dir.path(), "ig:redagro.ar").exists(),
        "the lock is back"
    );
    let told = seen.borrow().clone().expect("the person is told");
    assert!(told.needs_person && told.account == "ig:redagro.ar");
    let again = call(
        &alice,
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:redagro.ar" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(
        again.contains("is paused"),
        "a later open fails at once: {again}"
    );
    svc.clear_pause("ig:redagro.ar").await.unwrap();
    let page = call(
        &alice,
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:redagro.ar" }),
        &ctx,
    )
    .await
    .unwrap();
    assert_eq!(page["title"], "Greeter");
}

#[tokio::test]
async fn a_403_starts_a_cooldown() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let error = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/xhr", server.url), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(error.contains("HTTP 403"), "{error}");
    let id = ark_browser::accounts::AccountId::parse("ig:a").unwrap();
    let pause = svc.accounts().get(&id).await.unwrap().cooldown.unwrap();
    assert_eq!(pause.until_ms, Some(T0 + 24 * 3_600_000));
    assert!(!lock_file(dir.path(), "ig:a").exists());
    let again = call(
        &alice,
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(again.contains("paused for 24 more hours"), "{again}");
}

#[tokio::test]
async fn a_checkpoint_stops_and_never_types() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let error = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/challenge/abc/", server.url), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(
        error.contains(NEEDS_PERSON) && error.contains("verify"),
        "{error}"
    );
    let typed = call(
        &alice,
        TYPE,
        json!({ "ref": 1, "text": "123456", "submit": true }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(typed.contains("is paused"), "{typed}");
    let id = ark_browser::accounts::AccountId::parse("ig:a").unwrap();
    assert_eq!(svc.accounts().get(&id).await.unwrap().counts.actions, 0);
}

#[tokio::test]
async fn a_password_field_is_never_typed_into() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let page = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/signup", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    for name in ["Secret", "Pass", "Fresh"] {
        let r = element(&page, "textbox", name);
        let error = call(&alice, TYPE, json!({ "ref": r, "text": "hunter2" }), &ctx)
            .await
            .unwrap_err();
        assert!(error.contains("does not type passwords"), "{name}: {error}");
    }
    let email = element(&page, "textbox", "Email");
    call(&alice, TYPE, json!({ "ref": email, "text": "a@b.c" }), &ctx)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_post_that_says_try_again_later_is_not_a_block() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let page = call(
        &svc.for_owner("alice"),
        OPEN,
        json!({ "url": format!("{}/post", server.url), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap();
    assert_eq!(page["title"], "Post");
}

#[tokio::test]
async fn two_agents_never_hold_one_account() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let (alice, bob) = (svc.for_owner("alice"), svc.for_owner("bob"));
    let open = json!({ "url": server.url.clone(), "account": "ig:a" });
    call(&alice, OPEN, open.clone(), &ctx).await.unwrap();
    let busy = call(&bob, OPEN, open.clone(), &ctx).await.unwrap_err();
    assert!(busy.contains("in use by alice"), "{busy}");
    let other = call(
        &bob,
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:b" }),
        &ctx,
    )
    .await;
    assert!(other.is_ok(), "another account is free: {other:?}");
    svc.release("alice").await.unwrap();
    call(&bob, OPEN, open, &ctx).await.unwrap();
}

#[tokio::test]
async fn an_account_refuses_an_agent_off_its_list_and_another_system() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    std::fs::write(
        dir.path().join("accounts.json"),
        r#"{"accounts":{"ig:a":{"agents":["cmo"]},"ig:b":{"owner_system":"grokbot"}}}"#,
    )
    .unwrap();
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let ceo = call(
        &svc.for_owner("proj/ceo"),
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(ceo.contains("may not use"), "{ceo}");
    let grok = call(
        &svc.for_owner("proj/cmo"),
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:b" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(grok.contains("grokbot"), "{grok}");
    let bad = call(
        &svc.for_owner("proj/cmo"),
        OPEN,
        json!({ "url": server.url.clone(), "account": "../x" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(bad.contains("not an account name"), "{bad}");
}

#[tokio::test]
async fn cookies_never_cross_accounts() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, _) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let a = svc.for_owner("alice");
    let b = svc.for_owner("bob");
    call(
        &a,
        OPEN,
        json!({ "url": format!("{}/cookie?v=alice", server.url), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap();
    let mine = call(
        &a,
        OPEN,
        json!({ "url": format!("{}/whoami", server.url), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap();
    assert!(
        mine["text"].as_str().unwrap().contains("acct=alice"),
        "{mine}"
    );
    let theirs = call(
        &b,
        OPEN,
        json!({ "url": format!("{}/whoami", server.url), "account": "ig:b" }),
        &ctx,
    )
    .await
    .unwrap();
    assert!(
        theirs["text"].as_str().unwrap().contains("cookies: none"),
        "{theirs}"
    );
    let profiles: Vec<String> = std::fs::read_dir(dir.path().join("accounts"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(profiles.contains(&"ig%3Aa".to_string()) && profiles.contains(&"ig%3Ab".to_string()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("accounts/ig%3Aa"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

#[tokio::test]
async fn a_pacing_wait_keeps_the_account() {
    let dir = tempfile::tempdir().unwrap();
    let (svc, clock) = paced(dir.path());
    if svc.browser().is_none() {
        return;
    }
    std::fs::write(
        dir.path().join("accounts.json"),
        r#"{"accounts":{"ig:a":{"min_gap_secs":300,"max_gap_secs":300,"daily":{"actions":3,"sends":6}}}}"#,
    )
    .unwrap();
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let page = call(
        &alice,
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap();
    let field = element(&page, "textbox", "Your name");
    let sent = call(
        &alice,
        TYPE,
        json!({ "ref": field, "text": "Ada", "submit": true }),
        &ctx,
    )
    .await
    .unwrap();
    let home = element(&sent, "link", "Home");
    let before = clock.now_ms();
    let back = call(&alice, CLICK, json!({ "ref": home }), &ctx)
        .await
        .unwrap();
    assert_eq!(back["title"], "Greeter");
    assert!(
        clock.now_ms() - before >= 300_000,
        "the click waited its gap inside the runtime"
    );
    let bob = call(
        &svc.for_owner("bob"),
        OPEN,
        json!({ "url": server.url.clone(), "account": "ig:a" }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(
        bob.contains("in use by alice"),
        "five quiet minutes did not free it: {bob}"
    );
    // browser.wait: the model asks for the next gap, or for seconds.
    let waited = call(&alice, WAIT, json!({}), &ctx).await.unwrap();
    let secs = waited["waited_secs"].as_u64().unwrap();
    assert!(
        (297..=300).contains(&secs),
        "the account's next gap, less bob's 2 s: {secs}"
    );
    assert_eq!(waited["account"], "ig:a");
    let waited = call(&alice, WAIT, json!({ "seconds": 5000 }), &ctx)
        .await
        .unwrap();
    assert_eq!(waited["waited_secs"], 900, "clamped");
    // Two actions counted; the third passes, the fourth is over the day's cap of 3.
    let field = element(&back, "textbox", "Your name");
    call(
        &alice,
        TYPE,
        json!({ "ref": field, "text": "B", "submit": true }),
        &ctx,
    )
    .await
    .unwrap();
    let id = ark_browser::accounts::AccountId::parse("ig:a").unwrap();
    assert_eq!(svc.accounts().get(&id).await.unwrap().counts.actions, 3);
    let over = call(&alice, CLICK, json!({ "ref": 1 }), &ctx)
        .await
        .unwrap_err();
    assert!(over.contains("daily limit reached (3/3)"), "{over}");
}

fn project_with(files: &[(&str, Vec<u8>)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    dir
}

fn png(extra: usize) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.resize(8 + extra, 7);
    bytes
}

fn staging_is_empty(root: &std::path::Path) -> bool {
    std::fs::read_dir(root.join("staging"))
        .map(|mut d| d.next().is_none())
        .unwrap_or(true)
}

async fn page_out(b: &ark_browser::Browser, ctx: &RunCtx<'_>) -> String {
    let page = call(b, READ, json!({}), ctx).await.unwrap();
    page["text"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_file_input_is_listed_with_role_file_even_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let server = site();
    let ctx = RunCtx::new(&NoBlobs);
    let alice = svc.for_owner("alice");
    let page = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/upload-multiple", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let file = page["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == "file")
        .unwrap_or_else(|| panic!("no file element in {page}"));
    assert_eq!(file["name"], "Pick a photo");
    assert_eq!(file["accept"], "image/*");
    assert_eq!(file["multiple"], true);
    let (card, _) = distill(OPEN, &page).unwrap();
    assert!(
        card.contains("file \"Pick a photo\" (accepts image/*, several)"),
        "{card}"
    );
    let click = call(&alice, CLICK, json!({ "ref": file["ref"] }), &ctx)
        .await
        .unwrap_err();
    assert!(click.contains("use browser.upload"), "{click}");
    // A hidden input with nothing to press is not listed.
    let page = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/chooser", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    assert!(page["elements"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["role"] != "file"));
}

#[tokio::test]
async fn uploads_a_file_through_a_hidden_input() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let project = project_with(&[("media/a.png", png(1000))]);
    let server = site();
    let ctx = RunCtx::new(&NoBlobs).with_workspace(project.path().to_path_buf());
    let alice = svc.for_owner("alice");
    call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/upload", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let done = call(&alice, UPLOAD, json!({ "files": ["media/a.png"] }), &ctx)
        .await
        .unwrap();
    assert!(
        done["text"].as_str().unwrap().contains("a.png:1008"),
        "{done}"
    );
    assert_eq!(done["upload"]["via"], "input");
    let file = &done["upload"]["files"][0];
    assert_eq!(
        (file["name"].as_str(), file["bytes"].as_u64()),
        (Some("a.png"), Some(1008))
    );
    assert_eq!(file["sha256"].as_str().unwrap().len(), 64);
    assert!(
        staging_is_empty(dir.path()),
        "the copy is removed after the action"
    );
    let (card, _) = distill(UPLOAD, &done).unwrap();
    assert!(
        card.contains("Uploaded via input") && card.contains("sha256"),
        "{card}"
    );
}

#[tokio::test]
async fn uploads_through_the_file_chooser_without_a_native_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let project = project_with(&[("a.png", png(10)), ("b.png", png(20))]);
    let server = site();
    let ctx = RunCtx::new(&NoBlobs).with_workspace(project.path().to_path_buf());
    let alice = svc.for_owner("alice");
    let page = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/chooser", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let button = element(&page, "button", "Add photos");
    let done = call(
        &alice,
        UPLOAD,
        json!({ "ref": button, "files": ["a.png", "b.png"] }),
        &ctx,
    )
    .await
    .unwrap();
    assert_eq!(done["upload"]["via"], "chooser");
    assert!(
        done["text"].as_str().unwrap().contains("a.png:18,b.png:28"),
        "{done}"
    );
    assert!(staging_is_empty(dir.path()));
    // A button that opens nothing says so.
    let none = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let greet = element(&none, "button", "Greet me");
    let error = call(
        &alice,
        UPLOAD,
        json!({ "ref": greet, "files": ["a.png"], "via": "chooser" }),
        &ctx,
    )
    .await;
    assert!(error.is_err());
}

#[tokio::test]
async fn refuses_a_path_outside_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let project = project_with(&[("a.png", png(10))]);
    let outside = project_with(&[("secret.png", png(10))]);
    let server = site();
    let ctx = RunCtx::new(&NoBlobs).with_workspace(project.path().to_path_buf());
    let alice = svc.for_owner("alice");
    call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/upload", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    for path in [
        "../secret.png".to_string(),
        outside
            .path()
            .join("secret.png")
            .to_string_lossy()
            .into_owned(),
    ] {
        let error = call(&alice, UPLOAD, json!({ "files": [path] }), &ctx)
            .await
            .unwrap_err();
        assert!(error.contains("outside the project folder"), "{error}");
    }
    assert!(
        page_out(&alice, &ctx).await.contains("none"),
        "the page was not touched"
    );
    let bare = RunCtx::new(&NoBlobs);
    let error = call(&alice, UPLOAD, json!({ "files": ["a.png"] }), &bare)
        .await
        .unwrap_err();
    assert!(error.contains("no project folder"), "{error}");
}

#[tokio::test]
async fn refuses_two_files_on_a_single_chooser() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let project = project_with(&[("a.png", png(10)), ("b.png", png(20))]);
    let server = site();
    let ctx = RunCtx::new(&NoBlobs).with_workspace(project.path().to_path_buf());
    let alice = svc.for_owner("alice");
    let page = call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/chooser-one", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let button = element(&page, "button", "Add photos");
    let error = call(
        &alice,
        UPLOAD,
        json!({ "ref": button, "files": ["a.png", "b.png"] }),
        &ctx,
    )
    .await
    .unwrap_err();
    assert!(error.contains("takes one file"), "{error}");
    assert!(
        page_out(&alice, &ctx).await.contains("none"),
        "nothing was set"
    );
    assert!(staging_is_empty(dir.path()), "nothing was copied");
    let one = call(
        &alice,
        UPLOAD,
        json!({ "ref": button, "files": ["a.png"] }),
        &ctx,
    )
    .await
    .unwrap();
    assert!(one["text"].as_str().unwrap().contains("a.png:18"), "{one}");
}

#[tokio::test]
async fn upload_without_a_ref_needs_exactly_one_input_and_respects_accept() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path()).allow_private(true);
    if svc.browser().is_none() {
        return;
    }
    let project = project_with(&[("a.png", png(10)), ("c.pdf", b"%PDF-1.7 hello".to_vec())]);
    let server = site();
    let ctx = RunCtx::new(&NoBlobs).with_workspace(project.path().to_path_buf());
    let alice = svc.for_owner("alice");
    call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/two-inputs", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let error = call(&alice, UPLOAD, json!({ "files": ["a.png"] }), &ctx)
        .await
        .unwrap_err();
    assert!(
        error.contains("2 file inputs") && error.contains("Front") && error.contains("Back"),
        "{error}"
    );
    call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/upload", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let error = call(&alice, UPLOAD, json!({ "files": ["c.pdf"] }), &ctx)
        .await
        .unwrap_err();
    assert!(error.contains("not accepted"), "{error}");
    call(&alice, UPLOAD, json!({ "files": ["a.png"] }), &ctx)
        .await
        .unwrap();
    call(
        &alice,
        OPEN,
        json!({ "url": format!("{}/post", server.url) }),
        &ctx,
    )
    .await
    .unwrap();
    let error = call(&alice, UPLOAD, json!({ "files": ["a.png"] }), &ctx)
        .await
        .unwrap_err();
    assert!(error.contains("no file input"), "{error}");
}

#[test]
fn upload_and_wait_are_listed_with_their_risk() {
    let dir = tempfile::tempdir().unwrap();
    let svc = BrowserService::new(dir.path());
    let actions = svc.for_owner("alice").actions();
    let by = |n: &str| actions.iter().find(|a| a.name == n).unwrap().risk;
    assert_eq!(by(UPLOAD), ark_core::RiskTier::Mutate);
    assert_eq!(by(WAIT), ark_core::RiskTier::Observe);
}
