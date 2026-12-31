//! A server on another computer opens here as localhost (ADR 0164): two runtimes in one
//! process, linked through a relay the test can cut.

#![cfg(unix)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ark_interact::links::{Link, State};
use ark_interact::App;
use ark_sdk::prelude::ark_model::MockProvider;
use ark_sdk::prelude::ark_proc;
use ark_sdk::prelude::*;
use ark_ui::access::Tokens;
use ark_ui::remote::Client;
use ark_ui::{Access, ArkUi, Host};
use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

struct Runtime {
    host: Arc<Host>,
    addr: String,
    port: u16,
    processes: ark_proc::Processes,
    dir: tempfile::TempDir,
}

async fn runtime() -> Runtime {
    let dir = tempfile::tempdir().unwrap();
    let processes = ark_proc::Processes::open(dir.path().join("processes")).unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(MockProvider::new("m", vec![])))
        .processes_with(processes.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let (host, served) = ArkUi::new(App::new("Test").ark(ark))
        .access(Access::Tokens(Tokens::in_store(dir.path())))
        .serve_background("127.0.0.1:0")
        .await
        .unwrap();
    Runtime {
        host,
        addr: format!("127.0.0.1:{}", served.port),
        port: served.port,
        processes,
        dir,
    }
}

/// The network between the two: cut, every connection ends and new ones are refused.
struct Relay {
    url: String,
    cut: Arc<AtomicBool>,
}

async fn relay(to: String) -> Relay {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let cut = Arc::new(AtomicBool::new(false));
    let is_cut = cut.clone();
    tokio::spawn(async move {
        loop {
            let (mut from, _) = listener.accept().await.unwrap();
            let (to, cut) = (to.clone(), is_cut.clone());
            tokio::spawn(async move {
                if cut.load(Ordering::SeqCst) {
                    return;
                }
                let mut there = TcpStream::connect(to).await.unwrap();
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut from, &mut there) => {}
                    _ = async {
                        while !cut.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    } => {}
                }
            });
        }
    });
    Relay { url, cut }
}

/// A dev server: a page, and a WebSocket that echoes.
async fn dev_server() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let mut open = tokio::task::JoinSet::new();
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            open.spawn(async move {
                let mut head = [0u8; 1024];
                let n = s.peek(&mut head).await.unwrap_or(0);
                if String::from_utf8_lossy(&head[..n]).contains("Upgrade: websocket") {
                    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                    while let Some(Ok(m)) = ws.next().await {
                        if m.is_text() {
                            ws.send(m).await.unwrap();
                        }
                    }
                } else if n > 0 {
                    let _ = s.read(&mut head).await;
                    let _ = s
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
                        .await;
                }
            });
        }
    });
    (port, task)
}

async fn request(addr: &str, head: &str) -> String {
    let asked = async {
        let mut s = TcpStream::connect(addr).await.ok()?;
        s.write_all(format!("{head}\r\n\r\n").as_bytes())
            .await
            .ok()?;
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        Some(String::from_utf8_lossy(&out).into_owned())
    };
    tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

async fn page(port: u16) -> String {
    request(
        &format!("127.0.0.1:{port}"),
        "GET / HTTP/1.1\r\nHost: localhost",
    )
    .await
}

async fn until(secs: u64, mut check: impl AsyncFnMut() -> bool) -> bool {
    for _ in 0..secs * 10 {
        if check().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

struct Pair {
    near: Runtime,
    far: Runtime,
    relay: Relay,
    token: String,
    /// The far runtime's id, as the page names it.
    there: String,
}

async fn pair() -> Pair {
    let (near, far) = (runtime().await, runtime().await);
    let token = Tokens::in_store(far.dir.path()).create("near").unwrap();
    let relay = relay(far.addr.clone()).await;
    let links = near.host.links();
    links.set(vec![Link::new("box", &relay.url, &token)]);
    assert!(
        until(20, async || links.state("box") == Some(State::Ok)
            && links.runtime_id("box").is_some()
            && links.ports("box"))
        .await
    );
    let there = links.runtime_id("box").unwrap();
    Pair {
        near,
        far,
        relay,
        token,
        there,
    }
}

async fn open(p: &Pair, port: u16, offered: bool) -> Result<u16, String> {
    p.near
        .host
        .call(
            "port_open",
            json!({ "runtime": p.there, "port": port, "offered": offered }),
        )
        .await
        .map(|v| v["port"].as_u64().unwrap() as u16)
        .map_err(|e| e.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_and_a_websocket_come_through_and_survive_a_drop_of_the_link() {
    let p = pair().await;
    let (port, server) = dev_server().await;
    let here = open(&p, port, false).await.unwrap();
    // The number is taken (by the server itself, on this one machine), so another is used.
    assert_ne!(here, port);
    assert_eq!(open(&p, port, false).await.unwrap(), here, "asked again");
    assert!(page(here).await.ends_with("hello"));
    assert!(request(
        &format!("[::1]:{here}"),
        "GET / HTTP/1.1\r\nHost: localhost"
    )
    .await
    .ends_with("hello"));

    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{here}/hmr"))
        .await
        .unwrap();
    ws.send(Message::text("one")).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::text("one"));

    p.relay.cut.store(true, Ordering::SeqCst);
    assert!(until(10, async || !matches!(ws.next().await, Some(Ok(_)))).await);
    assert!(!page(here).await.ends_with("hello"));
    // Longer than the three probes that end a forward: no answer is not "gone".
    tokio::time::sleep(Duration::from_secs(11)).await;
    p.relay.cut.store(false, Ordering::SeqCst);
    assert!(until(20, async || page(here).await.ends_with("hello")).await);

    // Its server ends: so does the forward.
    server.abort();
    assert!(
        until(30, async || TcpStream::connect(("127.0.0.1", here))
            .await
            .is_err())
        .await,
        "the forward closed"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_the_computer_closes_its_ports() {
    let p = pair().await;
    let (port, _server) = dev_server().await;
    let here = open(&p, port, false).await.unwrap();
    p.near.host.links().remove("box");
    assert!(
        until(10, async || TcpStream::connect(("127.0.0.1", here))
            .await
            .is_err())
        .await
    );
    assert!(open(&p, port, false)
        .await
        .unwrap_err()
        .contains("not linked"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_server_ark_started_is_offered() {
    let p = pair().await;
    let (port, _server) = dev_server().await;
    let why = open(&p, port, true).await.unwrap_err();
    assert!(why.contains("not a server ARK started"), "{why}");

    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let start = ark_proc::Start {
        command: format!("exec python3 -m http.server {free} --bind 127.0.0.1"),
        folder: String::new(),
        port: Some(free),
        open: None,
        owner: None,
        by: Default::default(),
    };
    let info = p
        .far
        .processes
        .start(p.far.dir.path(), &start)
        .await
        .unwrap();
    assert!(until(30, async || p.far.processes.serves(free) == Some(true)).await);
    let here = open(&p, free, true).await.unwrap();
    assert!(page(here).await.starts_with("HTTP/1.0 200"));
    p.far.processes.stop_for(p.far.dir.path(), &info.id).await;
    assert!(
        until(30, async || TcpStream::connect(("127.0.0.1", here))
            .await
            .is_err())
        .await,
        "it closed with its process"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_route_and_the_window_refuse() {
    let p = pair().await;
    let (port, _server) = dev_server().await;
    let ask = async |path: &str, header: &str| {
        request(
            &p.far.addr,
            &format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: ark-port\r\n{header}"),
        )
        .await
    };
    let owner = format!("Authorization: Bearer {}", p.token);
    let path = format!("/ports/v1/{port}");

    // Who: no token, a token in the query or in a cookie, a phone's token.
    let phones = Tokens::in_store(p.far.dir.path());
    let code = phones
        .external_client_pair_code(
            "phone",
            Duration::from_secs(60),
            Duration::from_secs(3600),
            None,
        )
        .unwrap();
    let phone = phones
        .redeem_as_scope(&code, "", ark_ui::access::CredentialScope::ExternalClient)
        .unwrap()
        .unwrap()
        .token;
    for (class, path, header) in [
        ("nobody", path.clone(), String::new()),
        (
            "query token",
            format!("{path}?token={}", p.token),
            String::new(),
        ),
        (
            "cookie",
            path.clone(),
            format!("Cookie: ark_session_{}={}", p.far.port, p.token),
        ),
        (
            "phone",
            path.clone(),
            format!("Authorization: Bearer {phone}"),
        ),
    ] {
        let said = ask(&path, &header).await;
        assert!(said.starts_with("HTTP/1.1 401"), "{class}: {said}");
    }
    // Where: nothing but a port of that computer.
    for path in [
        format!("{path}?host=169.254.169.254"),
        "/ports/v1/169.254.169.254:80".into(),
        "/ports/v1/example.com:80".into(),
        "/ports/v1/99999".into(),
    ] {
        let said = ask(&path, &owner).await;
        assert!(said.starts_with("HTTP/1.1 400"), "{path}: {said}");
    }
    // ARK's own ports, and port 0.
    for own in [p.far.port, 0] {
        let said = ask(&format!("/ports/v1/{own}"), &owner).await;
        assert!(said.starts_with("HTTP/1.1 403"), "{own}: {said}");
    }
    let why = open(&p, p.far.port, false).await.unwrap_err();
    assert!(why.contains("ARK's own"), "{why}");

    // A saved token on /rpc is not this computer's window: a phone, a linked runtime.
    let near_owner = Tokens::in_store(p.near.dir.path()).create("phone").unwrap();
    let why = Client::new(&format!("http://{}", p.near.addr), &near_owner)
        .call("port_open", json!({ "runtime": p.there, "port": port }))
        .await
        .unwrap_err()
        .to_string();
    assert!(why.contains("this computer's window"), "{why}");

    // A removed token ends what it had open.
    let here = open(&p, port, false).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{here}/hmr"))
        .await
        .unwrap();
    Tokens::in_store(p.far.dir.path()).revoke("near").unwrap();
    assert!(until(10, async || !matches!(ws.next().await, Some(Ok(_)))).await);
}

/// A computer whose `hello` says nothing about ports keeps working; nothing is offered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_computer_has_no_ports() {
    let near = runtime().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let body = r#"{"ok":true,"result":{"runtime":"old","items":[]}}"#;
                let _ = s
                    .write_all(
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                            .as_bytes(),
                    )
                    .await;
            });
        }
    });
    let links = near.host.links();
    links.set(vec![Link::new("old", &url, "t")]);
    assert!(until(20, async || links.runtime_id("old").is_some()).await);
    assert!(!links.ports("old"));
    let why = near
        .host
        .call("port_open", json!({ "runtime": "old", "port": 3000 }))
        .await
        .unwrap_err()
        .to_string();
    assert!(why.contains("Update ARK on old"), "{why}");
}
