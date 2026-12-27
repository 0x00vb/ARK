//! A server on another computer, opened here as `localhost` (ADR 0164).
//!
//! ```text
//! browser ── 127.0.0.1:N here ──► GET /ports/v1/N on the link ──► 127.0.0.1:N there
//! ```
//!
//! The route ([`serve`]) takes a port and nothing else, and dials only its own loopback. A
//! forward ([`Forwards`]) listens on loopback only.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_interact::links::{Links, State};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The path a runtime carries a port on: `/ports/v1/<port>`.
pub(crate) const PATH: &str = "/ports/v1/";
/// Connections carried at once, for all who ask.
static CARRIED: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(128);
/// How often a carried connection checks that its token still counts.
const CHECK: Duration = Duration::from_secs(2);
/// How often a forward asks whether its port still listens there.
const PROBE: Duration = Duration::from_secs(3);
/// Probes in a row that find nothing there end a forward.
const GONE: u32 = 3;

/// What this computer serves on loopback port `port`, never one of ARK's own.
async fn dial(port: u16) -> Option<TcpStream> {
    for ip in [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ] {
        let connect = TcpStream::connect(ip);
        if let Ok(Ok(s)) = tokio::time::timeout(Duration::from_secs(3), connect).await {
            return Some(s);
        }
    }
    None
}

/// Whether the far side of the route may dial `port`.
pub(crate) fn refusal(port: u16) -> Option<&'static str> {
    if port == 0 {
        Some("that is not a port")
    } else if ark_os::ports::ours(port) {
        Some("that port is ARK's own")
    } else {
        None
    }
}

/// Answer one request on the route. `upgrade`: it asked to become the connection. `still`:
/// whether the token it came with still counts. `ark`: whether a process ARK started serves
/// the port.
pub(crate) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    port: u16,
    upgrade: bool,
    still: impl Fn() -> bool,
    ark: Option<bool>,
) -> anyhow::Result<()> {
    let there = dial(port).await;
    if !upgrade {
        let body = serde_json::json!({ "listening": there.is_some(), "ark": ark }).to_string();
        return answer(&mut sock, "200 OK", &body).await;
    }
    let Some(mut there) = there else {
        let body = serde_json::json!({ "error": "nothing answers on that port" }).to_string();
        return answer(&mut sock, "502 Bad Gateway", &body).await;
    };
    let Ok(_place) = CARRIED.try_acquire() else {
        return answer(&mut sock, "503 Service Unavailable", r#"{"error":"busy"}"#).await;
    };
    sock.write_all(
        b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: ark-port\r\n\r\n",
    )
    .await?;
    let _ = there.set_nodelay(true);
    let carried = tokio::io::copy_bidirectional(&mut sock, &mut there);
    tokio::pin!(carried);
    let mut check = tokio::time::interval(CHECK);
    loop {
        tokio::select! {
            done = &mut carried => {
                done?;
                return Ok(());
            }
            _ = check.tick() => if !still() {
                return Ok(());
            }
        }
    }
}

async fn answer<S: AsyncWrite + Unpin>(
    sock: &mut S,
    status: &str,
    body: &str,
) -> anyhow::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(body.as_bytes()).await?;
    sock.shutdown().await?;
    Ok(())
}

/// The ports of other computers open here, by computer and port there. They end when this is
/// dropped.
#[derive(Default)]
pub(crate) struct Forwards {
    open: Mutex<HashMap<(String, u16), Forward>>,
}

struct Forward {
    here: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Forwards {
    /// Listen here for `port` of the linked computer `place`: on the same number when nothing
    /// here has it. Returns the port here.
    pub(crate) async fn open(
        &self,
        links: Arc<Links>,
        place: &str,
        port: u16,
    ) -> anyhow::Result<u16> {
        let key = (place.to_string(), port);
        let running = |open: &HashMap<(String, u16), Forward>| {
            open.get(&key)
                .filter(|f| !f.task.is_finished())
                .map(|f| f.here)
        };
        if let Some(here) = running(&self.open.lock().unwrap()) {
            return Ok(here);
        }
        let listeners = listen(port).await?;
        let mut open = self.open.lock().unwrap();
        // Asked twice at once: the first one stays.
        if let Some(here) = running(&open) {
            return Ok(here);
        }
        let here = listeners.0.local_addr()?.port();
        let task = tokio::spawn(keep(links, key.0.clone(), port, listeners));
        open.insert(key, Forward { here, task });
        Ok(here)
    }
}

type Loopback = (TcpListener, Option<TcpListener>);

/// Both loopback addresses, as `localhost` may be either. `port` when free, else one that is.
async fn listen(port: u16) -> anyhow::Result<Loopback> {
    // A server on every address does not stop a bind here, but the forward would hide it.
    let taken = ark_os::ports::ours(port) || dial(port).await.is_some();
    if !taken {
        if let Some(both) = bind(port).await {
            return Ok(both);
        }
    }
    for _ in 0..8 {
        if let Some(both) = bind(0).await {
            return Ok(both);
        }
    }
    anyhow::bail!("no port is free on this computer")
}

async fn bind(port: u16) -> Option<Loopback> {
    let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await.ok()?;
    let port = v4.local_addr().ok()?.port();
    match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
        Ok(v6) => Some((v4, Some(v6))),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => None,
        // No IPv6 here.
        Err(_) => Some((v4, None)),
    }
}

async fn accept(listener: Option<&TcpListener>) -> Option<TcpStream> {
    match listener {
        Some(l) => l.accept().await.ok().map(|(s, _)| s),
        None => std::future::pending().await,
    }
}

/// Carry connections until the port there is gone or the computer is.
async fn keep(links: Arc<Links>, place: String, port: u16, (v4, v6): Loopback) {
    let Ok(local) = v4.local_addr() else { return };
    let _ours = ark_os::ports::hold(local.port());
    let mut carried = tokio::task::JoinSet::new();
    let gone = watch(&links, &place, port);
    tokio::pin!(gone);
    loop {
        let here = tokio::select! {
            s = accept(Some(&v4)) => s,
            s = accept(v6.as_ref()) => s,
            _ = &mut gone => return,
            Some(_) = carried.join_next(), if !carried.is_empty() => continue,
        };
        let Some(mut here) = here else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        // The link as it is now: it comes back by itself after a sleep or a new network.
        let Some(client) = links.port_client(&place) else {
            return;
        };
        carried.spawn(async move {
            if let Ok(mut there) = client.port(port).await {
                let _ = here.set_nodelay(true);
                let _ = tokio::io::copy_bidirectional(&mut here, &mut there).await;
            }
        });
    }
}

/// Ends when nothing listens there any more, or the computer was removed or refuses us. A
/// computer that does not answer keeps its forward.
async fn watch(links: &Links, place: &str, port: u16) {
    let mut missed = 0;
    loop {
        tokio::time::sleep(PROBE).await;
        match links.state(place) {
            None | Some(State::Refused) => return,
            _ => {}
        }
        let Some(client) = links.port_client(place) else {
            return;
        };
        match client.port_probe(port).await {
            Ok(v) if v["listening"] == false => missed += 1,
            Ok(_) => missed = 0,
            Err(_) => {}
        }
        if missed >= GONE {
            return;
        }
    }
}
