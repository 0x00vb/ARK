//! Where connected programs reach this runtime (ADR 0163): a Unix socket in the store, mode
//! 0600, that takes operator tokens and only the calls of [`crate::operator_scope`]. The
//! window's listeners never take those tokens, and this one takes no other. `endpoint.json`
//! beside it says where it is and which process serves it.
//!
//! Where there are no Unix sockets it is a port of the loopback address, with the same token.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};

use super::*;
use crate::access::Tokens;
use crate::host::Host;

/// Connections served at once.
const OPEN: usize = 32;

/// The folder of a store that holds the operator socket and what programs need to use it.
pub(crate) fn folder(store: &Path) -> PathBuf {
    store.join("operator")
}

/// Listen for the programs connected to the runtime on `store`, until the process ends.
/// Fails when another runtime already serves this store.
pub(crate) async fn start(host: Arc<Host>, store: &Path) -> anyhow::Result<()> {
    let folder = folder(store);
    ark_os::fs::private_dir(&folder)?;
    #[cfg(unix)]
    let (listener, addr) = {
        let path = ark_os::dirs::canonicalize(&folder)?.join("ark.sock");
        let (listener, file) = bind_socket(&path).await?;
        (
            Listener::Unix(listener, file),
            format!("unix:{}", path.display()),
        )
    };
    #[cfg(not(unix))]
    let (listener, addr) = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = format!("http://{}", listener.local_addr()?);
        let held = ark_os::ports::hold(listener.local_addr()?.port());
        (Listener::Tcp(listener, held), addr)
    };
    let endpoint = json!({ "addr": addr, "pid": std::process::id() });
    ark_os::fs::write_atomic(
        &folder.join("endpoint.json"),
        endpoint.to_string().as_bytes(),
    )?;
    let tokens = Tokens::in_store(store);
    let open = Arc::new(tokio::sync::Semaphore::new(OPEN));
    let working = Arc::new(tokio::sync::Semaphore::new(OPEN));
    tokio::spawn(async move {
        loop {
            let Ok((sock, peer)) = accept(&listener).await else {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                continue;
            };
            let Ok(permit) = Arc::clone(&open).try_acquire_owned() else {
                continue;
            };
            let (host, tokens, working) = (host.clone(), tokens.clone(), working.clone());
            tokio::spawn(async move {
                let _permit = permit;
                if let Err(error) = handle(sock, peer, host, tokens, working).await {
                    tracing::debug!(%error, "an operator connection failed");
                }
            });
        }
    });
    Ok(())
}

/// A connection and the process at its other end, where the system says.
async fn accept(listener: &Listener) -> std::io::Result<(Box<dyn Conn>, Option<u32>)> {
    #[cfg(unix)]
    if let Listener::Unix(l, _) = listener {
        let sock = l.accept().await?.0;
        let pid = sock.peer_cred()?.pid().and_then(|p| u32::try_from(p).ok());
        return Ok((Box::new(sock), Some(pid.unwrap_or(0))));
    }
    Ok((listener.accept().await?, None))
}

/// Whether the process `peer` runs under this one: something ARK started, which holds a token
/// only by reading it from the store.
fn from_inside(peer: Option<u32>) -> bool {
    peer.is_some_and(|pid| pid == 0 || crate::mcp::ancestors_of(pid).contains(&std::process::id()))
}

async fn handle<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    peer: Option<u32>,
    host: Arc<Host>,
    tokens: Tokens,
    working: Arc<tokio::sync::Semaphore>,
) -> anyhow::Result<()> {
    let read = read_request(&mut sock, ListenerSurface::ClientOnly, &host, &working);
    let Ok(Ok((req, working, _))) = tokio::time::timeout(READ_TIMEOUT, read).await else {
        return refuse(&mut sock, "400 Bad Request", "", b"bad request").await;
    };
    drop(working);
    let Some(program) = tokens.check_operator(req.bearer_token()) else {
        return respond(&mut sock, "401 Unauthorized", "text/plain", b"token").await;
    };
    if req.method != "POST" || req.path != "/rpc" {
        return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
    }
    let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let method = v["method"].as_str().unwrap_or("");
    let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
    let called = match from_inside(peer) {
        true => Err(anyhow::anyhow!(
            "ARK started this program, so it cannot drive ARK"
        )),
        false => Box::pin(host.operator_call(&program.name, method, &params)).await,
    };
    let out = match called {
        Ok(result) => json!({ "ok": true, "result": result }),
        Err(error) => json!({ "ok": false, "error": format!("{error:#}") }),
    };
    respond(
        &mut sock,
        "200 OK",
        "application/json",
        out.to_string().as_bytes(),
    )
    .await
}
