//! The workspace over HTTP. It serves the same page as the desktop window, answers
//! `POST /rpc` with [`Host::call`], streams events on `GET /events` (server-sent events), and
//! answers `GET /health` (no token: `{ok, version}`, for supervisors and proxies).
//!
//! Every other request except the page's static files needs a token ([`Access`]). With the
//! one-time token (local use) the `Host` header must also name the loopback address, so
//! another local process or a web page cannot drive the agent. With saved tokens (a runtime
//! other machines connect to, ADR 0016) any `Host` is accepted: a reverse proxy in front
//! terminates TLS and passes its own name.
//!
//! A browser can also come in through a one-time link (ADR 0040): the page posts the code to
//! `POST /session` and gets a session in an HttpOnly cookie, so no secret stays in the address,
//! the history or the page. A request carried by that cookie must come from this page (its
//! `Origin`) unless it only reads. `GET /session` says whether the browser is in and where one
//! that is not should go ([`ArkUi::entry`](crate::ArkUi::entry)); `DELETE /session` ends it.
//! Every answer carries a Content-Security-Policy that lets the page run only its own scripts.
//!
//! The address is `host:port` for TCP, or `unix:/path/to.sock` for a Unix socket (ADR 0052): a
//! runtime on a person's server that their laptop reaches through an SSH tunnel. The socket is
//! mode 0600 in a folder only its owner changes, so other users of that computer cannot reach
//! it. It serves with saved tokens only.

use std::sync::Arc;

use ark_account::pairing::PairingAssertionVerifier;
use ark_interact::links::CLIENT_RESULT_BYTES;
use ark_sdk::prelude::ark_runtime::per_agent::started_by_owner;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::access::{CredentialScope, Tokens};
use crate::assets::Assets;
use crate::host::Host;
use ark_os::time::now_ms;

/// Who may call the server.
#[derive(Clone, Debug, Default)]
pub enum Access {
    /// A token made at start and printed in the URL; only requests addressed to the loopback
    /// host are answered. For a browser on the same machine.
    #[default]
    OneTime,
    /// The saved tokens ([`Tokens`]); any address and `Host`. For a runtime other machines
    /// connect to, behind a TLS proxy or on a private network.
    Tokens(Tokens),
}

impl Check {
    /// A saved token or session may be a phone or another computer. A signed-in page opened at
    /// this computer's own address is the person here.
    fn away(&self, req: &Request, port: u16, session: bool) -> bool {
        matches!(self, Check::Tokens(_)) && !(session && page_here(req, port))
    }
}

fn loopback_host(host: &str, port: u16) -> bool {
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// A browser names both addresses itself; a proxy in front names another one, or says for whom
/// it forwards.
fn page_here(req: &Request, port: u16) -> bool {
    let local = |host: Option<&str>| host.is_some_and(|h| loopback_host(h, port));
    local(req.header("host"))
        && local(req.header("origin").and_then(|o| o.strip_prefix("http://")))
        && req.header("x-forwarded-for").is_none()
        && req.header("forwarded").is_none()
}

/// Account binding for one registered runtime route.
#[derive(Clone)]
pub struct AccountPairing {
    route_id: String,
    owner_subject: String,
    verifier: Arc<dyn PairingAssertionVerifier>,
}

impl AccountPairing {
    pub fn new(
        route_id: impl Into<String>,
        owner_subject: impl Into<String>,
        verifier: Arc<dyn PairingAssertionVerifier>,
    ) -> anyhow::Result<Self> {
        let route_id = route_id.into();
        let owner_subject = owner_subject.into();
        if route_id.trim().is_empty() || route_id.len() > 200 {
            anyhow::bail!("account pairing needs the registered runtime route id");
        }
        if owner_subject.trim().is_empty() || owner_subject.len() > 500 {
            anyhow::bail!("account pairing needs the registered route owner's subject");
        }
        Ok(Self {
            route_id,
            owner_subject,
            verifier,
        })
    }
}

/// A network surface for separately released clients. It attaches to an existing [`Host`] and
/// never opens another runtime.
#[derive(Clone)]
pub struct ClientListener {
    tokens: Tokens,
    route_id: Option<String>,
    account_pairing: Option<AccountPairing>,
}

impl ClientListener {
    pub fn new(tokens: Tokens) -> Self {
        Self {
            tokens,
            route_id: None,
            account_pairing: None,
        }
    }

    pub fn route_id(mut self, route_id: impl Into<String>) -> anyhow::Result<Self> {
        let route_id = route_id.into();
        if route_id.trim().is_empty() || route_id.len() > 200 {
            anyhow::bail!("a client listener route id cannot be empty");
        }
        self.route_id = Some(route_id);
        Ok(self)
    }

    pub fn account_pairing(mut self, pairing: AccountPairing) -> Self {
        self.route_id = Some(pairing.route_id.clone());
        self.account_pairing = Some(pairing);
        self
    }

    /// Listen on a loopback TCP address or Unix socket. Put it behind an HTTPS terminator such as
    /// Tailscale Serve. Direct cleartext network exposure is refused.
    pub async fn serve(self, host: Arc<Host>, addr: &str) -> anyhow::Result<ClientServer> {
        if !addr.starts_with("unix:")
            && !addr
                .parse::<std::net::SocketAddr>()
                .is_ok_and(|address| address.ip().is_loopback())
        {
            anyhow::bail!("a client listener must bind to loopback or a Unix socket behind HTTPS");
        }
        let (served, task) = serve_with(
            host,
            addr,
            ServeConfig {
                assets: None,
                access: Access::Tokens(self.tokens),
                entry: None,
                surface: ListenerSurface::ClientOnly,
                account_pairing: self.account_pairing,
                route_id: self.route_id,
            },
        )
        .await?;
        Ok(ClientServer { served, task })
    }
}

/// A running external-client listener. Dropping it stops accepting connections.
pub struct ClientServer {
    served: Served,
    task: tokio::task::JoinHandle<()>,
}

impl std::ops::Deref for ClientServer {
    type Target = Served;

    fn deref(&self) -> &Self::Target {
        &self.served
    }
}

impl Drop for ClientServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A running server.
pub struct Served {
    /// The page's address: with the one-time token in it, or bare with saved tokens.
    /// `unix:/path/to.sock` on a Unix socket.
    pub url: String,
    /// The one-time token; empty with saved tokens.
    pub token: String,
    /// The TCP port; 0 on a Unix socket.
    pub port: u16,
}

/// Headers on every answer. The page runs only scripts it serves (no inline script, nothing
/// from elsewhere), is never framed, and sends no referrer. Styles stay inline-able (the page
/// and its libraries set them); frames may show any web page (the workbench's browser).
/// `ipc:` is the desktop window's own channel when it shows a runtime elsewhere.
const PAGE_HEADERS: &str = "Content-Security-Policy: default-src 'self'; script-src 'self'; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; media-src 'self' data: blob:; \
font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; \
frame-src 'self' blob: data: https: http:; worker-src 'self' blob:; object-src 'none'; \
base-uri 'none'; form-action 'self'; frame-ancestors 'none'\r\n\
Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n";

// Only explicitly registered trusted consumer HTML permits this same origin to frame it.
// This replaces the complete policy, never intersects it with a second CSP header.
const FRAME_ASSET_HEADERS: &str =
    "Content-Security-Policy: default-src 'self'; script-src 'self'; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; media-src 'self' data: blob:; \
font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; \
frame-src 'self' blob: data: https: http:; worker-src 'self' blob:; object-src 'none'; \
base-uri 'none'; form-action 'self'; frame-ancestors 'self'\r\n\
Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n";

// An explicit trusted worker entry, never a page-wide permission or JavaScript eval grant.
// `worker-src 'self'`, not 'none': WebKit refuses a module worker's own static imports under
// 'none' (seen with ARK Desktop's IFC worker). Consumers stub `Worker` inside the worker.
const WASM_WORKER_HEADERS: &str = "Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'none'; worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n";

/// What an HTML file of the person's is drawn in (`web/preview.html`, ADR 0182): its own inline
/// scripts and styles, an origin of its own, and no way out. The page carries the same policy as
/// `<meta>` for the native window, which has no headers; a test holds the two together.
const PREVIEW_HEADERS: &str = "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'; frame-src 'none'; worker-src 'none'; form-action 'none'; base-uri 'none'; sandbox allow-scripts; frame-ancestors 'self'\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n";

/// How long a typed device code is good for, and how long the session it becomes lasts: a
/// phone stays signed in for a season; revoking its name ends it (ADR 0047).
const PAIR_VALID_SECS: u64 = 10 * 60;
const PAIRED_SESSION_DAYS: u64 = 90;

/// How long a client may take to send a request's head and body.
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a client may take to send a request's head: a connection that says nothing gives
/// its place back soon.
const HEAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a request waits for a working place before it is answered 503 with Retry-After.
/// A page loads about 55 modules at once through a proxy, one connection each.
const WORK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const OPEN_CONNECTIONS: usize = 128;
const CLIENT_WORKING: usize = 32;
const FULL_WORKING: usize = 16;
const STREAMS: usize = 32;
/// Connections turned away at once that are still being answered; past this they are dropped.
const REFUSALS: usize = 64;
const CLIENT_BODY_BYTES: usize = 1024 * 1024;
/// One upload call: a part of `crate::host::CLIENT_UPLOAD_PART_BYTES` in base64, and its JSON.
const CLIENT_UPLOAD_BODY_BYTES: usize = 7 * 1024 * 1024;
const CLIENT_PAIR_BODY_BYTES: usize = 16 * 1024;
static CLIENT_RESULT_DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

enum Check {
    OneTime(String),
    Tokens(Tokens),
}

/// What a listener serves at once. `open`: connections it holds, waiting ones included (a
/// stream or a carried dial gives its place back); one more is refused at once. `working`:
/// requests whose body it reads or that it answers; one more waits up to [`WORK_WAIT`].
/// `streams`: event streams, which last as long as their page and so never hold a working place.
struct Limits {
    open: Arc<tokio::sync::Semaphore>,
    working: Arc<tokio::sync::Semaphore>,
    streams: Arc<tokio::sync::Semaphore>,
    refusals: Arc<tokio::sync::Semaphore>,
}

/// The places one connection holds; they go back when it ends. `kept`: its open place, or
/// its stream place once it became a stream.
struct Places {
    kept: Vec<tokio::sync::OwnedSemaphorePermit>,
    working: Option<tokio::sync::OwnedSemaphorePermit>,
    streams: Arc<tokio::sync::Semaphore>,
}

impl Places {
    /// The request became a stream: it gives its places back and takes a stream's. False when
    /// every stream place is taken.
    fn stream(&mut self) -> bool {
        match Arc::clone(&self.streams).try_acquire_owned() {
            Ok(stream) => {
                self.working.take();
                self.kept = vec![stream];
                true
            }
            Err(_) => false,
        }
    }

    /// The request waits on another computer: its working place goes to the next request.
    fn waiting(&mut self) {
        self.working.take();
    }

    /// It holds no place: a computer's dial carried for hours (ADR 0138), or a refusal.
    fn release(&mut self) {
        self.working.take();
        self.kept.clear();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListenerSurface {
    Full,
    ClientOnly,
}

struct ServeConfig {
    assets: Option<Arc<Assets>>,
    access: Access,
    entry: Option<String>,
    surface: ListenerSurface,
    account_pairing: Option<AccountPairing>,
    route_id: Option<String>,
}

#[derive(Clone)]
struct RequestContext {
    host: Arc<Host>,
    assets: Option<Arc<Assets>>,
    check: Arc<Check>,
    port: u16,
    entry: Arc<Option<String>>,
    surface: ListenerSurface,
    account_pairing: Arc<Option<AccountPairing>>,
    route_id: Arc<Option<String>>,
    provider_authorization: Option<Arc<ark_model::authorization::ClaudeAuthorization>>,
    provider_listener_id: Option<String>,
    limits: Arc<Limits>,
    /// Where a computer's dial hands the streams the computer opens: with the computer's id.
    members: tokio::sync::mpsc::Sender<(String, tokio::io::DuplexStream)>,
    /// Set on a connection that is a stream a computer opened in its dial: the computer's id.
    /// It is served as a member of this runtime and nothing else (`member_request`).
    member: Option<String>,
    /// Set on a connection that is a stream the runtime this computer joined opened in its
    /// dial.
    dialed: bool,
}

struct ProviderAuthorizationGuard {
    authorization: Arc<ark_model::authorization::ClaudeAuthorization>,
    listener_id: String,
}

impl Drop for ProviderAuthorizationGuard {
    fn drop(&mut self) {
        self.authorization.cancel_listener(&self.listener_id);
    }
}

async fn resume_mutations(host: Arc<Host>) {
    let mut again = tokio::time::interval(std::time::Duration::from_millis(250));
    loop {
        again.tick().await;
        let _ = host.resume_client_mutations().await;
    }
}

pub(crate) async fn serve(
    host: Arc<Host>,
    assets: Arc<Assets>,
    addr: &str,
    access: Access,
    entry: Option<String>,
    account_pairing: Option<AccountPairing>,
) -> anyhow::Result<(Served, tokio::task::JoinHandle<()>)> {
    if account_pairing.is_some() && !matches!(&access, Access::Tokens(_)) {
        anyhow::bail!("account pairing needs saved access tokens");
    }
    let route_id = account_pairing
        .as_ref()
        .map(|pairing| pairing.route_id.clone());
    serve_with(
        host,
        addr,
        ServeConfig {
            assets: Some(assets),
            access,
            entry,
            surface: ListenerSurface::Full,
            account_pairing,
            route_id,
        },
    )
    .await
}

async fn serve_with(
    host: Arc<Host>,
    addr: &str,
    config: ServeConfig,
) -> anyhow::Result<(Served, tokio::task::JoinHandle<()>)> {
    let ServeConfig {
        assets,
        access,
        entry,
        surface,
        account_pairing,
        route_id,
    } = config;
    let listener = Listener::bind(addr, &access).await?;
    let port = listener.port();
    let (served, check) = match access {
        Access::OneTime => {
            let token = uuid::Uuid::new_v4().simple().to_string();
            let served = Served {
                url: format!("http://127.0.0.1:{port}/?token={token}"),
                token: token.clone(),
                port,
            };
            (served, Check::OneTime(token))
        }
        Access::Tokens(tokens) => {
            let served = Served {
                url: listener.url(),
                token: String::new(),
                port,
            };
            // A device that asked for notifications lasts as long as what added it.
            host.notifier.use_tokens(tokens.clone());
            if surface == ListenerSurface::Full {
                // Computers may dial in, and this runtime dials the one it joined (ADR 0138).
                if let Some(c) = host.computers_handle() {
                    c.use_tokens(tokens.clone());
                    if let Some(pairing) = &account_pairing {
                        c.owned_by(&pairing.owner_subject);
                    }
                    host.resume_handoffs();
                    host.watch_removed_computers();
                }
                // Its agents reach the person's agents on other computers (ADR 0140).
                if let Some(store) = tokens.path().parent() {
                    host.use_others(store);
                }
            }
            (served, Check::Tokens(tokens))
        }
    };
    host.resume_client_mutations().await?;
    let check = Arc::new(check);
    let entry = Arc::new(entry);
    let account_pairing = Arc::new(account_pairing);
    let route_id = Arc::new(route_id);
    let account_hub = account_pairing.is_some().then(|| host.account_hub_guard());
    let provider_authorization = account_pairing
        .is_some()
        .then(|| Arc::new(ark_model::authorization::global_claude_authorization()));
    let provider_listener_id = provider_authorization
        .as_ref()
        .map(|_| uuid::Uuid::new_v4().to_string());
    let limits = Arc::new(Limits {
        open: Arc::new(tokio::sync::Semaphore::new(OPEN_CONNECTIONS)),
        working: Arc::new(tokio::sync::Semaphore::new(match surface {
            ListenerSurface::ClientOnly => CLIENT_WORKING,
            ListenerSurface::Full => FULL_WORKING,
        })),
        streams: Arc::new(tokio::sync::Semaphore::new(STREAMS)),
        refusals: Arc::new(tokio::sync::Semaphore::new(REFUSALS)),
    });
    let (members_tx, mut members) = tokio::sync::mpsc::channel(16);
    let request_context = RequestContext {
        limits: limits.clone(),
        host: host.clone(),
        assets,
        check: check.clone(),
        port,
        entry,
        surface,
        account_pairing,
        route_id,
        provider_authorization: provider_authorization.clone(),
        provider_listener_id: provider_listener_id.clone(),
        members: members_tx,
        member: None,
        dialed: false,
    };
    // Streams of the runtime this one joined arrive as connections (ADR 0138).
    let (dialed_tx, mut dialed) = tokio::sync::mpsc::channel::<tokio::io::DuplexStream>(16);
    let member = match (check.as_ref(), surface) {
        (Check::Tokens(tokens), ListenerSurface::Full) => tokens.path().parent().map(|store| {
            tokio::spawn(crate::dial::member(
                store.to_path_buf(),
                host.dial_secrets(),
                dialed_tx,
                host.clone(),
                host.links().waking(),
            ))
        }),
        _ => None,
    };
    let task = tokio::spawn(async move {
        struct Member(Option<tokio::task::JoinHandle<()>>);
        impl Drop for Member {
            fn drop(&mut self) {
                if let Some(t) = self.0.take() {
                    t.abort();
                }
            }
        }
        let _member = Member(member);
        let _account_hub = account_hub;
        let _provider_authorization_guard = provider_authorization
            .as_ref()
            .zip(provider_listener_id.as_ref())
            .map(|(authorization, listener_id)| ProviderAuthorizationGuard {
                authorization: Arc::clone(authorization),
                listener_id: listener_id.clone(),
            });
        let mut revoked = tokio::time::interval(std::time::Duration::from_millis(250));
        let mut connections = tokio::task::JoinSet::new();
        // Beside the listener: a change that takes long must not keep anyone else at the door.
        connections.spawn(resume_mutations(host));
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok(sock) = accepted else {
                        // Out of file descriptors or similar: pause instead of spinning.
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        continue;
                    };
                    let permit = match Arc::clone(&limits.open).try_acquire_owned() {
                        Ok(permit) => permit,
                        Err(_) => {
                            let refusal = Arc::clone(&limits.refusals).try_acquire_owned();
                            if let (ListenerSurface::Full, Ok(refusal)) = (surface, refusal) {
                                let mut sock = sock;
                                connections.spawn(async move {
                                    let _refusal = refusal;
                                    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), busy(&mut sock)).await;
                                });
                            }
                            continue;
                        }
                    };
                    let request_context = request_context.clone();
                    connections.spawn(async move {
                        let _ = handle(sock, request_context, permit).await;
                    });
                }
                Some(sock) = dialed.recv() => {
                    let Ok(permit) = Arc::clone(&limits.open).try_acquire_owned() else {
                        continue;
                    };
                    let mut request_context = request_context.clone();
                    request_context.dialed = true;
                    connections.spawn(async move {
                        let _ = handle(sock, request_context, permit).await;
                    });
                }
                Some((computer, sock)) = members.recv() => {
                    // A stream a joined computer opened in its dial: served as that member.
                    let Ok(permit) = Arc::clone(&limits.open).try_acquire_owned() else {
                        continue;
                    };
                    let mut request_context = request_context.clone();
                    request_context.member = Some(computer);
                    connections.spawn(async move {
                        let _ = handle(sock, request_context, permit).await;
                    });
                }
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
                _ = revoked.tick() => {
                    if let (Some(authorization), Check::Tokens(tokens)) =
                        (provider_authorization.as_ref(), check.as_ref())
                    {
                        if let Some(listener_id) = provider_listener_id.as_deref() {
                            authorization.cancel_if_owner_revoked(listener_id, |owner| {
                                tokens.has_external_client_id(owner)
                            });
                        }
                    }
                }
            }
        }
    });
    Ok((served, task))
}

/// A connection, over TCP or a Unix socket.
trait Conn: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Conn for T {}

/// Where the server listens. The accept task owns it: a socket file goes when the task does.
enum Listener {
    /// Listed as ARK's own, so nothing forwards to it (ADR 0164).
    Tcp(TcpListener, #[allow(dead_code)] ark_os::ports::Held),
    #[cfg(unix)]
    Unix(tokio::net::UnixListener, SocketFile),
}

impl Listener {
    async fn bind(addr: &str, access: &Access) -> anyhow::Result<Listener> {
        let Some(path) = addr.strip_prefix("unix:") else {
            let listener = TcpListener::bind(addr).await?;
            let held = ark_os::ports::hold(listener.local_addr()?.port());
            return Ok(Listener::Tcp(listener, held));
        };
        if matches!(access, Access::OneTime) {
            anyhow::bail!("a Unix socket serves with saved access tokens only");
        }
        #[cfg(unix)]
        {
            let (listener, file) = bind_socket(std::path::Path::new(path)).await?;
            Ok(Listener::Unix(listener, file))
        }
        #[cfg(not(unix))]
        {
            anyhow::bail!("{path}: this system has no Unix sockets; serve on host:port")
        }
    }

    fn port(&self) -> u16 {
        match self {
            Listener::Tcp(l, _) => l.local_addr().map(|a| a.port()).unwrap_or(0),
            #[cfg(unix)]
            Listener::Unix(..) => 0,
        }
    }

    fn url(&self) -> String {
        match self {
            Listener::Tcp(l, _) => match l.local_addr() {
                Ok(a) => format!("http://{a}/"),
                Err(_) => String::new(),
            },
            #[cfg(unix)]
            Listener::Unix(_, file) => format!("unix:{}", file.0.display()),
        }
    }

    async fn accept(&self) -> std::io::Result<Box<dyn Conn>> {
        match self {
            Listener::Tcp(l, _) => Ok(Box::new(l.accept().await?.0)),
            #[cfg(unix)]
            Listener::Unix(l, _) => Ok(Box::new(l.accept().await?.0)),
        }
    }
}

pub(crate) mod operator;

/// The socket file of a server on a Unix socket, removed when the server stops.
#[cfg(unix)]
struct SocketFile(std::path::PathBuf);

#[cfg(unix)]
impl Drop for SocketFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Listen on the Unix socket at `path`: mode 0600, in a folder only this user changes (made
/// 0700 when missing). A socket left by a process that is gone is replaced; one that answers
/// means a server is already there, and this one does not start.
#[cfg(unix)]
async fn bind_socket(
    path: &std::path::Path,
) -> anyhow::Result<(tokio::net::UnixListener, SocketFile)> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    if !path.is_absolute() {
        anyhow::bail!("{}: a Unix socket needs an absolute path", path.display());
    }
    let folder = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("{}: no folder", path.display()))?;
    ark_os::fs::private_dir(folder)?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_socket() {
            anyhow::bail!("{}: a file that is not a socket is there", path.display());
        }
        match tokio::net::UnixStream::connect(path).await {
            Ok(_) => anyhow::bail!("{}: already serving", path.display()),
            // Nobody listens: a process that stopped without removing it.
            Err(_) => std::fs::remove_file(path)?,
        }
    }
    let listener = tokio::net::UnixListener::bind(path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let file = SocketFile(path.to_path_buf());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok((listener, file))
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    /// A native client's credential. Native protocol routes accept only an Authorization header,
    /// never a URL token, browser cookie or compatibility header (ADR 0058).
    fn bearer_token(&self) -> &str {
        self.header("authorization")
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or("")
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    fn cookie(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .flat_map(|(_, v)| v.split(';'))
            .find_map(|kv| {
                let (k, v) = kv.trim().split_once('=')?;
                (k == name).then_some(v)
            })
    }
    /// The request comes from a page at this address: its `Origin` names this `Host`, or,
    /// without an `Origin`, the browser says it is same-origin.
    fn same_origin(&self) -> bool {
        match (self.header("origin"), self.header("host")) {
            (Some(o), Some(h)) => o.split_once("://").is_some_and(|(_, rest)| rest == h),
            _ => self.header("sec-fetch-site") == Some("same-origin"),
        }
    }
    fn loopback(&self) -> bool {
        let host = self.header("host").unwrap_or("");
        let name = host.rsplit_once(':').map_or(host, |(n, _)| n);
        matches!(name, "127.0.0.1" | "localhost" | "[::1]")
    }
    fn query(&self, key: &str) -> Option<&str> {
        self.query.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == key).then_some(v)
        })
    }
}

#[derive(Debug)]
enum RequestReadError {
    BodyTooLarge,
    HeaderTooLarge,
    HeadTimeout,
    Busy,
}
impl std::fmt::Display for RequestReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BodyTooLarge => "body too large",
            Self::HeaderTooLarge => "header too large",
            Self::HeadTimeout => "request head timeout",
            Self::Busy => "connection limit reached",
        })
    }
}
impl std::error::Error for RequestReadError {}

/// A request and the working place reading it took.
type ReadRequest = (Request, tokio::sync::OwnedSemaphorePermit);

async fn read_request<S: AsyncRead + Unpin>(
    sock: &mut S,
    surface: ListenerSurface,
    working: &Arc<tokio::sync::Semaphore>,
) -> anyhow::Result<ReadRequest> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head = tokio::time::timeout(HEAD_TIMEOUT, async {
        loop {
            let n = sock.read(&mut chunk).await?;
            if n == 0 {
                anyhow::bail!("closed");
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok(i);
            }
            if buf.len() > 64 * 1024 {
                return Err(RequestReadError::HeaderTooLarge.into());
            }
        }
    })
    .await;
    let head_end = head.map_err(|_| RequestReadError::HeadTimeout)??;
    // The body is read with a working place: it may be large, and it is work.
    let working = tokio::time::timeout(WORK_WAIT, Arc::clone(working).acquire_owned())
        .await
        .map_err(|_| RequestReadError::Busy)??;
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("/").to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let body_limit = match (surface, path.as_str()) {
        (ListenerSurface::ClientOnly, "/client/v1/pair")
        | (ListenerSurface::ClientOnly, "/client/v1/account-pair") => CLIENT_PAIR_BODY_BYTES,
        (ListenerSurface::ClientOnly, "/client/v1/uploads") => CLIENT_UPLOAD_BODY_BYTES,
        (ListenerSurface::ClientOnly, _) => CLIENT_BODY_BYTES,
        (ListenerSurface::Full, ark_interact::links::LEND_PATH) => {
            ark_sdk::prelude::ark_model::lent::MAX_BODY
        }
        (ListenerSurface::Full, _) => 32 * 1024 * 1024,
    };
    if len > body_limit {
        return Err(RequestReadError::BodyTooLarge.into());
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = sock.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Ok((
        Request {
            method,
            path,
            query,
            headers,
            body,
        },
        working,
    ))
}

/// The answer when this listener has no place for a request now.
async fn busy<S: AsyncRead + AsyncWrite + Unpin>(sock: &mut S) -> anyhow::Result<()> {
    refuse(
        sock,
        "503 Service Unavailable",
        "Retry-After: 1\r\n",
        b"connection limit reached",
    )
    .await
}

/// Answer a request that is not read, then read and drop what the client still sends for a
/// moment: closing on unread bytes resets the connection, and a reset can reach the client
/// before the answer.
async fn refuse<S: AsyncRead + AsyncWrite + Unpin>(
    sock: &mut S,
    status: &str,
    extra: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    respond_with(sock, status, "text/plain", extra, body).await?;
    sock.shutdown().await?;
    let mut unread = vec![0u8; 8192];
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        let mut total = 0;
        while total < 1024 * 1024 {
            match sock.read(&mut unread).await {
                Ok(0) | Err(_) => break,
                Ok(n) => total += n,
            }
        }
    })
    .await;
    Ok(())
}

async fn respond<S: AsyncWrite + Unpin>(
    sock: &mut S,
    status: &str,
    mime: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    respond_with(sock, status, mime, "", body).await
}

/// [`respond`] with more header lines (each ending in `\r\n`).
async fn respond_with<S: AsyncWrite + Unpin>(
    sock: &mut S,
    status: &str,
    mime: &str,
    extra: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    respond_with_policy(sock, status, mime, extra, body, PAGE_HEADERS).await
}

async fn respond_with_policy<S: AsyncWrite + Unpin>(
    sock: &mut S,
    status: &str,
    mime: &str,
    extra: &str,
    body: &[u8],
    policy: &str,
) -> anyhow::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{policy}{extra}Connection: close\r\n\r\n",
        body.len()
    );
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(body).await?;
    Ok(())
}

impl Request {
    /// The token the client sent: `Authorization: Bearer`, `X-Ark-Token`, or `?token=` (an
    /// `EventSource` cannot set headers).
    fn token(&self) -> &str {
        self.header("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .or_else(|| self.header("x-ark-token"))
            .or_else(|| self.query("token"))
            .unwrap_or("")
    }
}

/// The session cookie of a browser at this address. On a loopback address (cookies do not
/// keep ports apart) its name has the port; elsewhere the `__Host-` prefix pins it to this
/// host, over HTTPS only.
struct Cookie {
    name: String,
    secure: bool,
}

impl Cookie {
    fn of(req: &Request, port: u16) -> Cookie {
        if req.loopback() {
            Cookie {
                name: format!("ark-session-{port}"),
                secure: false,
            }
        } else {
            Cookie {
                name: "__Host-ark-session".into(),
                secure: true,
            }
        }
    }
    fn set(&self, value: &str, max_age_s: u64) -> String {
        format!(
            "Set-Cookie: {}={value}; Path=/; Max-Age={max_age_s}; HttpOnly; SameSite=Strict{}\r\n",
            self.name,
            if self.secure { "; Secure" } else { "" }
        )
    }
}

async fn handle<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    context: RequestContext,
    open: tokio::sync::OwnedSemaphorePermit,
) -> anyhow::Result<()> {
    let RequestContext {
        host,
        assets,
        check,
        port,
        entry,
        surface,
        account_pairing,
        route_id,
        provider_authorization,
        provider_listener_id,
        limits,
        members,
        member,
        dialed,
    } = context;
    let check = check.as_ref();
    let entry = entry.as_ref();
    let account_pairing = account_pairing.as_ref();
    let route_id = route_id.as_ref();
    let (req, working) = match tokio::time::timeout(
        READ_TIMEOUT,
        read_request(&mut sock, surface, &limits.working),
    )
    .await
    {
        Ok(Ok(request)) => request,
        Ok(Err(error)) => {
            if matches!(
                error.downcast_ref::<RequestReadError>(),
                Some(RequestReadError::Busy)
            ) {
                return busy(&mut sock).await;
            }
            if matches!(
                error.downcast_ref::<RequestReadError>(),
                Some(RequestReadError::HeadTimeout)
            ) {
                return refuse(&mut sock, "408 Request Timeout", "", b"request timeout").await;
            }
            let status = match error.downcast_ref::<RequestReadError>() {
                Some(RequestReadError::BodyTooLarge) => "413 Payload Too Large",
                Some(RequestReadError::HeaderTooLarge) => "431 Request Header Fields Too Large",
                _ => "400 Bad Request",
            };
            return respond(&mut sock, status, "text/plain", status.as_bytes()).await;
        }
        Err(_) => {
            return respond(
                &mut sock,
                "408 Request Timeout",
                "text/plain",
                b"request timeout",
            )
            .await
        }
    };
    let places = Places {
        kept: vec![open],
        working: Some(working),
        streams: Arc::clone(&limits.streams),
    };
    // A stream a joined computer opened in its dial is a member's, whatever it sends: the
    // owner routes below are never reached by it.
    if let Some(computer) = member {
        let Check::Tokens(tokens) = check else {
            return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
        };
        return member_request(sock, req, &host, tokens, &computer, places).await;
    }
    let token_authed = match check {
        Check::OneTime(token) => {
            let host_ok = req.header("host").is_some_and(|h| loopback_host(h, port));
            if !host_ok {
                return respond(
                    &mut sock,
                    "421 Misdirected Request",
                    "text/plain",
                    b"wrong host",
                )
                .await;
            }
            req.token() == token
        }
        Check::Tokens(tokens) => tokens
            .check_scope(req.token(), CredentialScope::Owner)
            .is_some(),
    };
    // Without a token, a browser's session cookie (saved tokens only).
    let cookie = Cookie::of(&req, port);
    let session = match check {
        Check::Tokens(tokens) if req.token().is_empty() => req
            .cookie(&cookie.name)
            .filter(|t| tokens.check_scope(t, CredentialScope::Owner).is_some())
            .map(str::to_string),
        _ => None,
    };
    let client_credential = req.bearer_token();
    // The runtime this computer joined, with the hub token it was given (ADR 0138, amended):
    // the calls `Host::hub_allows` lets through, the events, and the reads of `client/v1` a
    // hub makes for its own clients. Nothing else: `authed` stays false for it.
    let hub_authed = surface == ListenerSurface::Full
        && matches!(check, Check::Tokens(tokens) if tokens.check_hub(client_credential).is_some());
    let hub_read =
        hub_authed && req.method == "GET" && ark_interact::links::client_read_allowed(&req.path);
    let client_authed = hub_read
        || matches!(check, Check::Tokens(tokens) if match surface {
            ListenerSurface::Full => tokens.check(client_credential).is_some(),
            ListenerSurface::ClientOnly => tokens
                .check_scope(client_credential, CredentialScope::ExternalClient)
                .is_some(),
        });
    let external_client_authed = matches!(check, Check::Tokens(tokens) if tokens
        .check_scope(client_credential, CredentialScope::ExternalClient)
        .is_some());
    let native_push_authed = external_client_authed
        && (surface == ListenerSurface::ClientOnly || account_pairing.is_some());
    let authed = token_authed || session.is_some();
    if surface == ListenerSurface::ClientOnly && !client_listener_path(&req.path) {
        return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
    }
    if req.path.starts_with("/client/v1/") && !client_authed && !client_credential.is_empty() {
        host.forget_client_terminal_routes(&client_device_id(client_credential));
    }
    // A cookie rides along with whatever this browser sends here: a change must come from
    // this page.
    let changes = req.method != "GET" && req.method != "HEAD";
    if changes && (session.is_some() || req.path == "/session") && !req.same_origin() {
        return respond(&mut sock, "403 Forbidden", "text/plain", b"origin").await;
    }
    // The owner's window, or a device they signed in: said here once for every route.
    let owners = authed || (client_authed && !hub_read);
    let caller = Caller {
        away: check.away(&req, port, session.is_some()),
        session,
        client_credential,
        cookie,
        authed,
        hub_authed,
        hub_read,
        client_authed,
        external_client_authed,
        native_push_authed,
    };
    let serving = Serving {
        host: &host,
        assets: &assets,
        check,
        entry,
        surface,
        account_pairing,
        route_id,
        provider_authorization,
        provider_listener_id,
        members: &members,
        dialed,
    };
    let answer = Box::pin(route(sock, &req, caller, serving, places));
    started_by_owner(owners, answer).await
}

/// Who a request is from, as [`handle`] found.
struct Caller<'a> {
    /// The person may be at another device than this computer ([`Check::away`]).
    away: bool,
    session: Option<String>,
    client_credential: &'a str,
    cookie: Cookie,
    authed: bool,
    hub_authed: bool,
    /// One of the few reads a hub makes for its own clients.
    hub_read: bool,
    client_authed: bool,
    external_client_authed: bool,
    native_push_authed: bool,
}

/// What a request is served with: the parts of its [`RequestContext`].
struct Serving<'a> {
    host: &'a Arc<Host>,
    assets: &'a Option<Arc<Assets>>,
    check: &'a Check,
    entry: &'a Option<String>,
    surface: ListenerSurface,
    account_pairing: &'a Option<AccountPairing>,
    route_id: &'a Option<String>,
    provider_authorization: Option<Arc<ark_model::authorization::ClaudeAuthorization>>,
    provider_listener_id: Option<String>,
    members: &'a tokio::sync::mpsc::Sender<(String, tokio::io::DuplexStream)>,
    dialed: bool,
}

/// `POST` [`crate::dial::JOIN_PATH`]: a computer trades its code for its place here.
async fn computer_joins<S: AsyncRead + AsyncWrite + Unpin>(
    sock: &mut S,
    host: &Arc<Host>,
    tokens: &Tokens,
    computers: &crate::computers::Computers,
    body: &[u8],
) -> anyhow::Result<()> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let said = |key: &str| body[key].as_str().unwrap_or("");
    let (status, answer) = if !crate::access::is_hub_token(said("token")) {
        // Only a hub token: never an owner's power here. A computer older than hub tokens
        // sends an owner token; its code stays unused.
        let words = json!({ "error": "Update ARK on this computer" });
        ("400 Bad Request", words)
    } else if let Some(new) = tokens.redeem_computer_named(said("code"))? {
        let asked = match new.name.as_str() {
            "" => said("name"),
            named => named,
        };
        let (id, name) = match computers.joined(&new, said("was"), asked, said("token")) {
            Ok(kept) => kept,
            Err(e) => {
                let _ = tokens.revoke_computer(&new.id);
                return Err(e);
            }
        };
        host.emit(json!({ "kind": "computer_joined", "name": name }));
        let answer = json!({ "computer": id, "credential": new.credential, "name": name });
        ("200 OK", answer)
    } else {
        let words = json!({ "error": "That code did not work. Make a new one there: Settings › Computers." });
        ("401 Unauthorized", words)
    };
    respond(
        sock,
        status,
        "application/json",
        answer.to_string().as_bytes(),
    )
    .await
}

/// Answer one request whose caller is known.
async fn route<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    req: &Request,
    caller: Caller<'_>,
    serving: Serving<'_>,
    mut places: Places,
) -> anyhow::Result<()> {
    let Caller {
        away,
        session,
        client_credential,
        cookie,
        authed,
        hub_authed,
        hub_read,
        client_authed,
        external_client_authed,
        native_push_authed,
    } = caller;
    let Serving {
        host,
        assets,
        check,
        entry,
        surface,
        account_pairing,
        route_id,
        provider_authorization,
        provider_listener_id,
        members,
        dialed,
    } = serving;
    match (req.method.as_str(), req.path.as_str()) {
        // A computer joins with a code and dials out here (ADR 0138). Its credential opens
        // these two routes and nothing else: no other check reads computer credentials.
        ("POST", crate::dial::JOIN_PATH) if surface == ListenerSurface::Full => {
            let (Check::Tokens(tokens), Some(computers)) = (check, host.computers_handle()) else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            if !computers.can_invite() {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            }
            computer_joins(&mut sock, host, tokens, &computers, &req.body).await
        }
        ("POST", crate::dial::REACH_PATH) if surface == ListenerSurface::Full => {
            let (Check::Tokens(tokens), Some(computers)) = (check, host.computers_handle()) else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            let place = match tokens.check_computer(req.bearer_token()) {
                crate::access::ComputerCheck::Live(id) => computers.dial_name(&id),
                _ => None,
            };
            let Some(place) = place else {
                return respond(
                    &mut sock,
                    "401 Unauthorized",
                    "application/json",
                    br#"{"error":"unknown"}"#,
                )
                .await;
            };
            let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
            places.waiting();
            match host.hub_reach(&place, &body).await {
                Ok(v) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        v.to_string().as_bytes(),
                    )
                    .await
                }
                Err(words) => {
                    let v = json!({ "error": words });
                    respond(
                        &mut sock,
                        "403 Forbidden",
                        "application/json",
                        v.to_string().as_bytes(),
                    )
                    .await
                }
            }
        }
        ("GET", crate::dial::PATH) if surface == ListenerSurface::Full => {
            let (Check::Tokens(tokens), Some(computers)) = (check, host.computers_handle()) else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            if !matches!(
                req.header("ark-dial"),
                Some(crate::dial::VERSION | crate::dial::PROTOCOL)
            ) {
                return respond(
                    &mut sock,
                    "426 Upgrade Required",
                    "application/json",
                    br#"{"error":"version"}"#,
                )
                .await;
            }
            let id = match tokens.check_computer(req.bearer_token()) {
                crate::access::ComputerCheck::Live(id) if computers.dials(&id) => id,
                crate::access::ComputerCheck::Removed => {
                    return respond(
                        &mut sock,
                        "401 Unauthorized",
                        "application/json",
                        br#"{"error":"removed"}"#,
                    )
                    .await;
                }
                _ => {
                    return respond(
                        &mut sock,
                        "401 Unauthorized",
                        "application/json",
                        br#"{"error":"unknown"}"#,
                    )
                    .await;
                }
            };
            let Some(key) = req.header("sec-websocket-key").filter(|_| {
                req.header("upgrade")
                    .is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
            }) else {
                return respond(&mut sock, "400 Bad Request", "text/plain", b"websocket").await;
            };
            let again = computers.dialed(&id, req.bearer_token())?;
            sock.write_all(crate::dial::upgrade_answer(key, again).as_bytes())
                .await?;
            let ws = crate::dial::server(sock).await;
            places.release();
            // What the computer opens in its dial is handed to this listener, tagged with its id.
            let (opened, mut from_computer) = tokio::sync::mpsc::channel(8);
            let forward = {
                let (members, id) = (members.clone(), id.clone());
                tokio::spawn(async move {
                    while let Some(stream) = from_computer.recv().await {
                        if members.send((id.clone(), stream)).await.is_err() {
                            break;
                        }
                    }
                })
            };
            let carried = computers.carry(&id, ws, opened).await;
            forward.abort();
            if let Err(e) = carried {
                tracing::info!("dial of {id}: {e:#}");
            }
            Ok(())
        }
        // A model call the runtime this computer joined asks it to lend (ADR 0149): a hub token on
        // a stream of the dial, nothing else.
        ("POST", ark_interact::links::LEND_PATH) if surface == ListenerSurface::Full => {
            if authed {
                return respond(&mut sock, "403 Forbidden", "text/plain", b"forbidden").await;
            }
            if !(hub_authed && dialed) {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            }
            if !places.stream() {
                places.waiting();
                return busy(&mut sock).await;
            }
            lend_stream(sock, host, &req.body).await
        }
        // A port of this computer for the runtime that links it (ADR 0164): an owner or hub
        // token in the header. Never a cookie, a query token, a client or a computer.
        ("GET", path)
            if surface == ListenerSurface::Full && path.starts_with(crate::ports::PATH) =>
        {
            let Check::Tokens(tokens) = check else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            let bearer = req.bearer_token().to_string();
            if !hub_authed
                && tokens
                    .check_scope(&bearer, CredentialScope::Owner)
                    .is_none()
            {
                return respond(&mut sock, "401 Unauthorized", "text/plain", b"token").await;
            }
            let Some(port) = path[crate::ports::PATH.len()..]
                .parse::<u16>()
                .ok()
                .filter(|_| req.query.is_empty())
            else {
                return respond(
                    &mut sock,
                    "400 Bad Request",
                    "application/json",
                    br#"{"error":"only a port of this computer"}"#,
                )
                .await;
            };
            if let Some(why) = crate::ports::refusal(port) {
                let body = json!({ "error": why }).to_string();
                return respond(
                    &mut sock,
                    "403 Forbidden",
                    "application/json",
                    body.as_bytes(),
                )
                .await;
            }
            let upgrade = req
                .header("upgrade")
                .is_some_and(|u| u.eq_ignore_ascii_case("ark-port"));
            let ark = if upgrade {
                None
            } else {
                host.process_serves(port).await
            };
            places.release();
            let tokens = tokens.clone();
            let still = move || {
                tokens.check_hub(&bearer).is_some()
                    || tokens
                        .check_scope(&bearer, CredentialScope::Owner)
                        .is_some()
            };
            crate::ports::serve(sock, port, upgrade, still, ark).await
        }
        ("GET", "/client/bootstrap") => {
            let body =
                serde_json::to_vec(&ark_protocol::Bootstrap::current(env!("CARGO_PKG_VERSION")))?;
            respond(&mut sock, "200 OK", "application/json", &body).await
        }
        ("POST", "/client/v1/pair") => {
            let Check::Tokens(tokens) = check else {
                return client_error(
                    &mut sock,
                    "pairing_unavailable",
                    "This computer is not available for device pairing.",
                    "404 Not Found",
                )
                .await;
            };
            let request: ark_protocol::PairRequest = match serde_json::from_slice(&req.body) {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "Check the pairing address and code.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            let Some(paired) = tokens.redeem_as_scope(
                &request.code,
                &request.device_name,
                CredentialScope::ExternalClient,
            )?
            else {
                return client_error(
                    &mut sock,
                    "pairing_code",
                    "That pairing code is no longer valid. Make a new one in ARK.",
                    "401 Unauthorized",
                )
                .await;
            };
            let body = client_pair_response(&paired)?;
            respond(&mut sock, "200 OK", "application/json", &body).await
        }
        ("POST", "/client/v1/account-pair") => {
            let (Check::Tokens(tokens), Some(pairing)) = (check, account_pairing.as_ref()) else {
                return client_error(
                    &mut sock,
                    "account_pairing_unavailable",
                    "This computer is not available for account pairing.",
                    "404 Not Found",
                )
                .await;
            };
            let request: ark_protocol::AccountPairRequest = match serde_json::from_slice(&req.body)
            {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "Try connecting this computer again.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            if request.route_id.trim().is_empty()
                || request.route_id.len() > 200
                || request.device_name.trim().is_empty()
                || request.device_name.chars().count() > 80
                || request.installation_id.trim().is_empty()
                || request.installation_id.len() > 200
            {
                return client_error(
                    &mut sock,
                    "invalid_request",
                    "Try connecting this computer again.",
                    "400 Bad Request",
                )
                .await;
            }
            if request.route_id != pairing.route_id {
                return client_error(
                    &mut sock,
                    "account_pairing_refused",
                    "This account cannot connect to this computer.",
                    "401 Unauthorized",
                )
                .await;
            }
            let verified = match pairing
                .verifier
                .verify(client_credential, &pairing.route_id, &pairing.owner_subject)
                .await
            {
                Ok(verified) if verified.subject == pairing.owner_subject => verified,
                _ => {
                    return client_error(
                        &mut sock,
                        "account_pairing_refused",
                        "This account cannot connect to this computer.",
                        "401 Unauthorized",
                    )
                    .await
                }
            };
            let paired = tokens.issue_external_client_for_assertion(
                "ARK Account",
                &request.device_name,
                &request.installation_id,
                std::time::Duration::from_secs(PAIRED_SESSION_DAYS * 24 * 3600),
                &verified.assertion_id,
                verified.expires_at,
            );
            let Some(paired) = (match paired {
                Ok(paired) => paired,
                Err(error) => {
                    tracing::warn!("account pairing credential was not issued: {error:#}");
                    None
                }
            }) else {
                return client_error(
                    &mut sock,
                    "account_pairing_refused",
                    "This account cannot connect to this computer.",
                    "401 Unauthorized",
                )
                .await;
            };
            debug_assert_eq!(paired.scope, CredentialScope::ExternalClient);
            let body = client_pair_response(&paired)?;
            respond(&mut sock, "200 OK", "application/json", &body).await
        }
        ("GET", "/client/v1/hello") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let device_id = client_device_id(client_credential);
            let epoch = client_mutation_epoch(client_credential);
            let counter = host.client_mutation_counter(&device_id, &epoch)?;
            let hello = ark_protocol::Hello {
                protocol_major: ark_protocol::CURRENT_MAJOR,
                protocol_minor: ark_protocol::CURRENT_MINOR,
                minimum_client_minor: 0,
                capabilities: vec![
                    "home",
                    "chats",
                    "approvals",
                    "results",
                    "results.download",
                    "chat.send",
                    "chat.create",
                    "chat.create.idempotent",
                    "project.terminal",
                    "project.create",
                    "chat.rename",
                    "chat.stop",
                    "chat.attachments",
                    "usage.read",
                ]
                .into_iter()
                .map(str::to_string)
                .chain(route_id.as_ref().map(|_| "models.select".to_string()))
                .chain(account_pairing.as_ref().map(|_| "account.pair".to_string()))
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.conversations".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.threads".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.create".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.profile".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.rename".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.delete".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "schedules.control".to_string()),
                )
                .chain(
                    host.agent_conversations_enabled()
                        .then(|| "agents.commands".to_string()),
                )
                .chain(client_authed.then(|| "attention.done".to_string()))
                .chain(client_authed.then(|| "tasks.list".to_string()))
                .chain(client_authed.then(later_capabilities).into_iter().flatten())
                .chain(client_authed.then(|| "tasks.change".to_string()))
                .chain(
                    (native_push_authed && host.notifier.native.enabled(route_id.as_deref()))
                        .then(|| "push.native".to_string()),
                )
                .chain(
                    provider_authorization
                        .as_ref()
                        .map(|_| "connections.authorize".to_string()),
                )
                .collect(),
                limits: ark_protocol::Limits {
                    page_size: 50,
                    event_bytes: 65_536,
                    upload_part_bytes: crate::host::CLIENT_UPLOAD_PART_BYTES,
                    upload_bytes: crate::host::CLIENT_UPLOAD_BYTES,
                    terminal_write_bytes: ark_protocol::TERMINAL_WRITE_BYTES,
                    terminal_replay_bytes: ark_protocol::TERMINAL_REPLAY_BYTES,
                },
                mutation_epoch: epoch,
                next_mutation_counter: ark_protocol::DecimalString::new(
                    counter.saturating_add(1).to_string(),
                )
                .expect("u64 is decimal"),
                route_id: route_id.clone(),
            };
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                &serde_json::to_vec(&hello)?,
            )
            .await
        }
        ("GET", "/client/v1/connections") => {
            if !external_client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let (Some(authorization), Some(route_id)) =
                (provider_authorization.as_ref(), route_id.as_ref())
            else {
                return client_error(
                    &mut sock,
                    "connection_unavailable",
                    "Account connections are not available here.",
                    "503 Service Unavailable",
                )
                .await;
            };
            let (claude, codex) = tokio::join!(
                authorization.connection_for(ark_model::cli::Cli::Claude),
                authorization.connection_for(ark_model::cli::Cli::Codex),
            );
            let snapshot = ark_protocol::ProviderConnectionsSnapshot {
                route_id: route_id.clone(),
                connections: vec![
                    provider_connection(ark_model::cli::Cli::Claude, claude),
                    provider_connection(ark_model::cli::Cli::Codex, codex),
                ],
            };
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                &serde_json::to_vec(&snapshot)?,
            )
            .await
        }
        ("POST", path) if provider_authorization_begin_path(path).is_some() => {
            if !external_client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let Some(authorization) = provider_authorization.as_ref() else {
                return client_error(
                    &mut sock,
                    "connection_unavailable",
                    "Account connections are not available here.",
                    "503 Service Unavailable",
                )
                .await;
            };
            let Some(provider) = provider_cli(provider_authorization_begin_path(path)) else {
                return client_error(
                    &mut sock,
                    "connection_missing",
                    "That account connection is not available.",
                    "404 Not Found",
                )
                .await;
            };
            let request: ark_protocol::ProviderAuthorizationBeginRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(request) => request,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_request",
                            "Check the sign-in request and try again.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            if route_id.as_deref() != Some(request.route_id.as_str()) {
                return client_error(
                    &mut sock,
                    "route_changed",
                    "This computer connection changed. Reopen it and try again.",
                    "409 Conflict",
                )
                .await;
            }
            let owner = client_device_id(client_credential);
            let Some(listener_id) = provider_listener_id.as_deref() else {
                return client_error(
                    &mut sock,
                    "connection_unavailable",
                    "Account connections are not available here.",
                    "503 Service Unavailable",
                )
                .await;
            };
            match authorization
                .begin_for(
                    provider,
                    &request.route_id,
                    &owner,
                    listener_id,
                    &request.request_id,
                )
                .await
            {
                Ok(attempt) => provider_attempt_response(&mut sock, &attempt).await,
                Err(error) => provider_authorization_error(&mut sock, error).await,
            }
        }
        ("GET", path) if provider_authorization_attempt_path(path).is_some() => {
            if !external_client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let (Some(authorization), Some(route_id), Some(listener_id)) = (
                provider_authorization.as_ref(),
                route_id.as_deref(),
                provider_listener_id.as_deref(),
            ) else {
                return client_error(
                    &mut sock,
                    "authorization_missing",
                    "This sign-in is no longer available.",
                    "404 Not Found",
                )
                .await;
            };
            let owner = client_device_id(client_credential);
            match authorization.attempt(
                route_id,
                &owner,
                listener_id,
                provider_authorization_attempt_path(path).expect("matched attempt path"),
            ) {
                Ok(attempt) => provider_attempt_response(&mut sock, &attempt).await,
                Err(error) => provider_authorization_error(&mut sock, error).await,
            }
        }
        ("POST", path) if provider_authorization_code_path(path).is_some() => {
            if !external_client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let (Some(authorization), Some(route_id), Some(listener_id)) = (
                provider_authorization.as_ref(),
                route_id.as_deref(),
                provider_listener_id.as_deref(),
            ) else {
                return client_error(
                    &mut sock,
                    "authorization_missing",
                    "This sign-in is no longer available.",
                    "404 Not Found",
                )
                .await;
            };
            let request: ark_protocol::ProviderAuthorizationCodeRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(request) => request,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_authorization_code",
                            "Check the sign-in code and try again.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            let owner = client_device_id(client_credential);
            match authorization.submit(
                route_id,
                &owner,
                listener_id,
                provider_authorization_code_path(path).expect("matched code path"),
                &request.code,
            ) {
                Ok(attempt) => provider_attempt_response(&mut sock, &attempt).await,
                Err(error) => provider_authorization_error(&mut sock, error).await,
            }
        }
        ("DELETE", path) if provider_authorization_attempt_path(path).is_some() => {
            if !external_client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let (Some(authorization), Some(route_id), Some(listener_id)) = (
                provider_authorization.as_ref(),
                route_id.as_deref(),
                provider_listener_id.as_deref(),
            ) else {
                return client_error(
                    &mut sock,
                    "authorization_missing",
                    "This sign-in is no longer available.",
                    "404 Not Found",
                )
                .await;
            };
            let owner = client_device_id(client_credential);
            match authorization
                .cancel(
                    route_id,
                    &owner,
                    listener_id,
                    provider_authorization_attempt_path(path).expect("matched attempt path"),
                )
                .await
            {
                Ok(attempt) => provider_attempt_response(&mut sock, &attempt).await,
                Err(error) => provider_authorization_error(&mut sock, error).await,
            }
        }
        ("DELETE", path) if provider_connection_path(path).is_some() => {
            if !external_client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let Some(authorization) = provider_authorization.as_ref() else {
                return client_error(
                    &mut sock,
                    "connection_unavailable",
                    "Account connections are not available here.",
                    "503 Service Unavailable",
                )
                .await;
            };
            let Some(provider) = provider_cli(provider_connection_path(path)) else {
                return client_error(
                    &mut sock,
                    "connection_missing",
                    "That account connection is not available.",
                    "404 Not Found",
                )
                .await;
            };
            match authorization.disconnect_for(provider).await {
                Ok(state) => {
                    let body = provider_connection(provider, state);
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )
                    .await
                }
                Err(ark_model::authorization::AuthorizationError::Failed) => {
                    client_error(
                        &mut sock,
                        "disconnect_failed",
                        "That account could not be disconnected. Try again.",
                        "502 Bad Gateway",
                    )
                    .await
                }
                Err(error) => provider_authorization_error(&mut sock, error).await,
            }
        }
        ("GET", "/client/v1/home") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let body = crate::client::home(host).await?;
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        ("GET", path) if is_client_read(path) => {
            client_read(&mut sock, host, client_authed, hub_read, path).await
        }
        ("GET", "/client/v1/chats") => {
            if !client_authed {
                return signed_out(&mut sock).await;
            }
            let body = crate::client::chats(host).await?;
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        ("GET", "/client/v1/agents") => {
            if !client_authed {
                return signed_out(&mut sock).await;
            }
            // With the agents of computers that joined this runtime (ADR 0139).
            // The window's chats at work (`live`, `waiting`) are not part of the phone's AgentRow.
            let mut agents = host.client_agent_rows().await?;
            for row in agents.as_array_mut().into_iter().flatten() {
                if let Some(row) = row.as_object_mut() {
                    row.retain(|field, _| field != "live" && field != "waiting");
                    let program = row.get("program").and_then(|v| v.as_bool()) == Some(true);
                    row.insert("commands".into(), client_commands(program));
                }
            }
            let body = json!({ "agents": agents, "links": host.client_agent_links(&agents)? });
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        ("GET", "/client/v1/usage") => {
            if !client_authed {
                return signed_out(&mut sock).await;
            }
            let body = serde_json::to_vec(&host.client_plan_usage()?)?;
            respond(&mut sock, "200 OK", "application/json", &body).await
        }
        ("GET", path) if client_agent_conversations_path(path).is_some() => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let Some((project, name)) = client_agent_conversations_path(path) else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            if let Some((placed, chat)) = host.client_mirror(&project, &name) {
                return match host.client_mirror_conversations(&placed, &chat).await {
                    Ok(conversations) => {
                        let body = json!({ "conversations": conversations });
                        respond(
                            &mut sock,
                            "200 OK",
                            "application/json",
                            body.to_string().as_bytes(),
                        )
                        .await
                    }
                    Err(error) => {
                        client_error(
                            &mut sock,
                            "computer_unavailable",
                            &error.to_string(),
                            "503 Service Unavailable",
                        )
                        .await
                    }
                };
            }
            match host.client_agent_conversations(&project, &name)? {
                Some(conversations) => {
                    let body = json!({ "conversations": conversations });
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        body.to_string().as_bytes(),
                    )
                    .await
                }
                None => {
                    client_error(
                        &mut sock,
                        "agent_missing",
                        "That agent is no longer available.",
                        "404 Not Found",
                    )
                    .await
                }
            }
        }
        ("GET", "/client/v1/projects") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let body = crate::client::projects(host).await?;
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                &serde_json::to_vec(&body)?,
            )
            .await
        }
        ("GET", "/client/v1/models") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let Some(route_id) = route_id.as_deref() else {
                return client_error(
                    &mut sock,
                    "models_unavailable",
                    "Models are not available on this connection.",
                    "503 Service Unavailable",
                )
                .await;
            };
            let body = host.client_models(route_id).await?;
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                &serde_json::to_vec(&body)?,
            )
            .await
        }
        ("GET", "/client/v1/computers") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let body = crate::client::computers(host).await?;
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                &serde_json::to_vec(&body)?,
            )
            .await
        }
        ("POST", "/client/v1/terminals/open") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let request: ark_protocol::TerminalOpenRequest = match serde_json::from_slice(&req.body)
            {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "Check the Terminal details and try again.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            let owner = client_device_id(client_credential);
            match crate::client::terminal_open(host, &owner, &request).await {
                Ok(body) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "terminal_unavailable",
                        "This Terminal is not available. Check the project and computer.",
                        "409 Conflict",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/terminals/read") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let request: ark_protocol::TerminalReadRequest = match serde_json::from_slice(&req.body)
            {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "Check the Terminal details and try again.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            let owner = client_device_id(client_credential);
            match crate::client::terminal_read(host, &owner, &request).await {
                Ok(body) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "terminal_stale",
                        "This Terminal changed. Reopen it.",
                        "409 Conflict",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/terminals/write") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let request: ark_protocol::TerminalWriteRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(value) => value,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_request",
                            "Check the Terminal input and try again.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            let owner = client_device_id(client_credential);
            match crate::client::terminal_write(host, &owner, &request).await {
                Ok(body) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "terminal_write_refused",
                        "This Terminal did not accept that input. Reopen it before typing again.",
                        "409 Conflict",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/terminals/resize") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let request: ark_protocol::TerminalResizeRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(value) => value,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_request",
                            "Check the Terminal size and try again.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            let owner = client_device_id(client_credential);
            match crate::client::terminal_resize(host, &owner, &request).await {
                Ok(body) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "terminal_stale",
                        "This Terminal changed. Reopen it.",
                        "409 Conflict",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/terminals/end") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let request: ark_protocol::TerminalEndRequest = match serde_json::from_slice(&req.body)
            {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "Check the Terminal details and try again.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            let owner = client_device_id(client_credential);
            match crate::client::terminal_end(host, &owner, &request).await {
                Ok(body) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&body)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "terminal_stale",
                        "This Terminal already ended.",
                        "409 Conflict",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/chats") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let input: ark_protocol::NewChatRequest = match serde_json::from_slice(&req.body) {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "Choose a project and try again.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            if input.project.is_empty()
                || input.request_id.as_ref().is_some_and(|request_id| {
                    request_id.is_empty() || request_id.len() > 128 || !request_id.is_ascii()
                })
            {
                return client_error(
                    &mut sock,
                    "invalid_request",
                    "Choose a project and try again.",
                    "400 Bad Request",
                )
                .await;
            }
            let device = client_device_id(client_credential);
            let request_id = input
                .request_id
                .as_deref()
                .map(str::to_owned)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            match crate::client::create_chat(
                host,
                &device,
                &input.project,
                &request_id,
                input.model.as_ref(),
            )
            .await
            {
                Ok(body) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        body.to_string().as_bytes(),
                    )
                    .await
                }
                Err(crate::host::ClientChatCreateError::RequestConflict) => {
                    client_error(
                        &mut sock,
                        "request_conflict",
                        "Keep the original choices or start a new chat.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientChatCreateError::ModelUnavailable) => {
                    client_error(
                        &mut sock,
                        "model_unavailable",
                        "That model is no longer available here. Choose another one.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientChatCreateError::Store(error)) => Err(error),
            }
        }
        ("GET", path) if client_result_path(path).is_some() => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let (chat, result) = client_result_path(path).expect("guarded result path");
            if let Some((placed, held)) = host.client_mirror_chat(chat) {
                let Ok(_download) = CLIENT_RESULT_DOWNLOADS.try_acquire() else {
                    return client_error(
                        &mut sock,
                        "result_busy",
                        "Another result is opening. Try again.",
                        "429 Too Many Requests",
                    )
                    .await;
                };
                return match host
                    .client_mirror_result(&placed, &held, chat, result)
                    .await
                {
                    Ok(file) => {
                        let name = safe_download_name(&file.name);
                        let headers =
                            format!("Content-Disposition: attachment; filename=\"{name}\"\r\n");
                        respond_with(
                            &mut sock,
                            "200 OK",
                            client_result_mime("", &name),
                            &headers,
                            &file.bytes,
                        )
                        .await
                    }
                    Err(error) => {
                        client_error(
                            &mut sock,
                            "computer_unavailable",
                            &error.to_string(),
                            "503 Service Unavailable",
                        )
                        .await
                    }
                };
            }
            let Ok(_download) = CLIENT_RESULT_DOWNLOADS.try_acquire() else {
                return client_error(
                    &mut sock,
                    "result_busy",
                    "Another result is opening. Try again.",
                    "429 Too Many Requests",
                )
                .await;
            };
            let host = Arc::clone(host);
            let chat = chat.to_string();
            let result = result.to_string();
            let file = tokio::task::spawn_blocking(move || {
                host.client_result_file(&chat, &result, CLIENT_RESULT_BYTES)
            })
            .await?;
            match file {
                Ok(file) => {
                    let name = safe_download_name(&file.name);
                    let headers =
                        format!("Content-Disposition: attachment; filename=\"{name}\"\r\n");
                    respond_with(
                        &mut sock,
                        "200 OK",
                        client_result_mime(&file.kind, &name),
                        &headers,
                        &file.bytes,
                    )
                    .await
                }
                Err(crate::host::ClientResultError::ChatMissing)
                | Err(crate::host::ClientResultError::ResultMissing) => {
                    client_error(
                        &mut sock,
                        "result_missing",
                        "That result is no longer available.",
                        "404 Not Found",
                    )
                    .await
                }
                Err(crate::host::ClientResultError::TooLarge) => {
                    client_error(
                        &mut sock,
                        "result_too_large",
                        "This result is too large to open on this device.",
                        "413 Content Too Large",
                    )
                    .await
                }
                Err(crate::host::ClientResultError::Store(error)) => {
                    tracing::error!("could not read client result: {error:#}");
                    client_error(
                        &mut sock,
                        "result_unavailable",
                        "That result could not be opened. Try again.",
                        "500 Internal Server Error",
                    )
                    .await
                }
            }
        }
        ("GET", path) if path.starts_with("/client/v1/chats/") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let id = path.trim_start_matches("/client/v1/chats/");
            if let Some((placed, chat)) = host.client_mirror_chat(id) {
                return match host.client_mirror_conversation(&placed, &chat, id).await {
                    Ok(body) => {
                        respond(
                            &mut sock,
                            "200 OK",
                            "application/json",
                            body.to_string().as_bytes(),
                        )
                        .await
                    }
                    Err(error) => {
                        client_error(
                            &mut sock,
                            "computer_unavailable",
                            &error.to_string(),
                            "503 Service Unavailable",
                        )
                        .await
                    }
                };
            }
            respond_client_chat(&mut sock, host, id).await
        }
        ("POST", "/client/v1/mutations") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let input: ark_protocol::MutationRequest = match serde_json::from_slice(&req.body) {
                Ok(value) => value,
                Err(_) => {
                    return client_error(
                        &mut sock,
                        "invalid_request",
                        "That change could not be read. Update this device and try again.",
                        "400 Bad Request",
                    )
                    .await
                }
            };
            if input.epoch != client_mutation_epoch(client_credential) {
                return client_error(
                    &mut sock,
                    "mutation_epoch",
                    "This connection changed. Refresh before trying again.",
                    "409 Conflict",
                )
                .await;
            }
            let encoded_input = serde_json::to_vec(&input.input)?;
            let digest = format!("{:x}", Sha256::digest(encoded_input));
            if input.input_digest != digest {
                return client_error(
                    &mut sock,
                    "input_digest",
                    "That change was not accepted. Refresh and try again.",
                    "400 Bad Request",
                )
                .await;
            }
            let device_id = client_device_id(client_credential);
            match host.apply_client_mutation(&device_id, &input).await {
                Ok(receipt) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&receipt)?,
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::CounterConflict) => {
                    client_error(
                        &mut sock,
                        "counter_conflict",
                        "This change conflicts with an earlier one. Refresh before trying again.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::CounterGap) => {
                    client_error(
                        &mut sock,
                        "counter_gap",
                        "A previous change is still settling. Refresh before trying again.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::AlreadyApplied) => {
                    client_error(
                        &mut sock,
                        "already_applied",
                        "That change was already accepted. Refreshing will show its result.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::Unsupported) => {
                    client_error(
                        &mut sock,
                        "unsupported_operation",
                        "Update this device before using that action.",
                        "400 Bad Request",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::ModelUnavailable) => {
                    client_error(
                        &mut sock,
                        "model_unavailable",
                        "That model is no longer available here. Choose another one.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::ChatBusy) => {
                    client_error(
                        &mut sock,
                        "chat_busy",
                        "Wait for this reply to finish before changing the model.",
                        "409 Conflict",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::Restarting) => {
                    client_error_retry(
                        &mut sock,
                        "mutation_unavailable",
                        "Could not confirm this change. Retry the same request.",
                        "503 Service Unavailable",
                        Some(5),
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::InvalidCounter) => {
                    client_error(
                        &mut sock,
                        "invalid_counter",
                        "Pair this device again before sending more changes.",
                        "400 Bad Request",
                    )
                    .await
                }
                Err(crate::host::ClientMutationError::Store(error)) => {
                    tracing::error!(%error, "could not retain the client change");
                    client_error(
                        &mut sock,
                        "mutation_unavailable",
                        "Could not confirm this change. Retry the same request.",
                        "503 Service Unavailable",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/uploads") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let Ok(input) = serde_json::from_slice::<ark_protocol::UploadRequest>(&req.body) else {
                return client_error(
                    &mut sock,
                    "invalid_request",
                    "Those files could not be read. Update this device and try again.",
                    "400 Bad Request",
                )
                .await;
            };
            match host.client_upload(&client_device_id(client_credential), input) {
                Ok(written) => {
                    let body = serde_json::to_vec(&ark_protocol::UploadResponse { written })?;
                    respond(&mut sock, "200 OK", "application/json", &body).await
                }
                Err(crate::host::ClientUploadError::TooLarge) => {
                    client_error(
                        &mut sock,
                        "upload_too_large",
                        "Those files are too large. Send fewer or smaller ones.",
                        "413 Payload Too Large",
                    )
                    .await
                }
                Err(crate::host::ClientUploadError::Refused(error)) => {
                    tracing::info!(%error, "a client's file part was refused");
                    client_error(
                        &mut sock,
                        "upload_refused",
                        "That file could not be added. Attach it again.",
                        "400 Bad Request",
                    )
                    .await
                }
            }
        }
        ("PUT", "/client/v1/push") => {
            if !native_push_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected.",
                    "401 Unauthorized",
                )
                .await;
            }
            let input: ark_protocol::NativePushRegistrationRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(input) => input,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_push",
                            "Could not enable notifications.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            let result = host.notifier.native.register(
                &client_device_id(client_credential),
                route_id.as_deref().unwrap_or(""),
                input,
            );
            match result {
                Ok(result) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&result)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "invalid_push",
                        "Could not enable notifications.",
                        "400 Bad Request",
                    )
                    .await
                }
            }
        }
        ("DELETE", "/client/v1/push") => {
            if !native_push_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected.",
                    "401 Unauthorized",
                )
                .await;
            }
            let input: ark_protocol::NativePushRemoveRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(input) => input,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_push",
                            "Could not remove notifications.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            match host
                .notifier
                .native
                .remove(&client_device_id(client_credential), &input.registration_id)
            {
                Ok(()) => respond(&mut sock, "204 No Content", "application/json", b"").await,
                Err(_) => {
                    client_error(
                        &mut sock,
                        "invalid_push",
                        "Could not remove notifications.",
                        "400 Bad Request",
                    )
                    .await
                }
            }
        }
        ("POST", "/client/v1/push/presence") => {
            if !native_push_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected.",
                    "401 Unauthorized",
                )
                .await;
            }
            let input: ark_protocol::NativePushPresenceRequest =
                match serde_json::from_slice(&req.body) {
                    Ok(input) => input,
                    Err(_) => {
                        return client_error(
                            &mut sock,
                            "invalid_push",
                            "Could not update notification state.",
                            "400 Bad Request",
                        )
                        .await
                    }
                };
            match host
                .notifier
                .native
                .present(&client_device_id(client_credential), &input)
            {
                Ok(()) => respond(&mut sock, "204 No Content", "application/json", b"").await,
                Err(_) => {
                    client_error(
                        &mut sock,
                        "invalid_push",
                        "Could not update notification state.",
                        "400 Bad Request",
                    )
                    .await
                }
            }
        }
        ("GET", path) if path.starts_with("/client/v1/push/resolve/") => {
            if !native_push_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected.",
                    "401 Unauthorized",
                )
                .await;
            }
            let id = path.trim_start_matches("/client/v1/push/resolve/");
            match host.native_push_resolution(&client_device_id(client_credential), id) {
                Ok(result) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &serde_json::to_vec(&result)?,
                    )
                    .await
                }
                Err(_) => {
                    client_error(
                        &mut sock,
                        "invalid_push",
                        "This notification is no longer available.",
                        "400 Bad Request",
                    )
                    .await
                }
            }
        }
        ("DELETE", "/client/v1/session") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected.",
                    "401 Unauthorized",
                )
                .await;
            }
            let Check::Tokens(tokens) = check else {
                return client_error(
                    &mut sock,
                    "sign_out_unavailable",
                    "This connection cannot be removed here.",
                    "400 Bad Request",
                )
                .await;
            };
            host.forget_client_terminal_routes(&client_device_id(client_credential));
            tokens.end(client_credential)?;
            respond(&mut sock, "204 No Content", "application/json", b"").await
        }
        ("GET", "/client/v1/events") => {
            if !client_authed {
                return client_error(
                    &mut sock,
                    "signed_out",
                    "This device is no longer connected. Pair it again.",
                    "401 Unauthorized",
                )
                .await;
            }
            let after = req
                .query("after")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let credential = match check {
                Check::Tokens(tokens) => (tokens.clone(), client_credential.to_string()),
                Check::OneTime(_) => unreachable!("native clients require saved tokens"),
            };
            let owner = client_device_id(client_credential);
            if !places.stream() {
                places.waiting();
                return busy(&mut sock).await;
            }
            let words = req.query("words") == Some("1");
            stream_client_events(sock, host, owner, credential, after, words).await
        }
        ("GET", "/session") => {
            // `pairing`: a device without a link signs in here with a code (ADR 0047).
            let pairing = matches!(check, Check::Tokens(_));
            // The app's accent, as its manifest says it: the sign-in page looks like the app.
            let accent = host.manifest("")["theme_color"].clone();
            let body = json!({ "signed_in": authed, "entry": entry, "pairing": pairing, "accent": accent });
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        ("POST", "/session") => {
            let Check::Tokens(tokens) = check else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let code = v["code"].as_str().unwrap_or("");
            // A device that types a code says what it is (`Phone Safari`).
            match tokens.redeem_as(code, v["name"].as_str().unwrap_or(""))? {
                Some(s) => {
                    let left = s.expires_ms.saturating_sub(now_ms()) / 1000;
                    let body = json!({ "ok": true, "expires_ms": s.expires_ms });
                    respond_with(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        &cookie.set(&s.token, left),
                        body.to_string().as_bytes(),
                    )
                    .await
                }
                None => {
                    let body = json!({ "ok": false, "error": "link", "entry": entry });
                    respond(
                        &mut sock,
                        "401 Unauthorized",
                        "application/json",
                        body.to_string().as_bytes(),
                    )
                    .await
                }
            }
        }
        // A code for another device, from a signed-in one: typed on a phone's Home Screen app,
        // which cannot open a link (ADR 0047).
        ("POST", "/pair") => {
            let (Check::Tokens(tokens), true) = (check, authed) else {
                return respond(&mut sock, "401 Unauthorized", "text/plain", b"token").await;
            };
            // The new device is named under the one asking and never outlives it: revoking
            // this device signs that one out too (ADR 0040, 0047).
            let credential = session.clone().unwrap_or_else(|| req.token().to_string());
            let Some(me) = tokens.info(&credential) else {
                return respond(&mut sock, "401 Unauthorized", "text/plain", b"token").await;
            };
            let valid = std::time::Duration::from_secs(PAIR_VALID_SECS);
            let lasts = std::time::Duration::from_secs(PAIRED_SESSION_DAYS * 24 * 3600);
            let request: Value = match serde_json::from_slice(&req.body) {
                Ok(request) => request,
                Err(_) => {
                    return respond(
                        &mut sock,
                        "400 Bad Request",
                        "application/json",
                        br#"{"error":"request"}"#,
                    )
                    .await
                }
            };
            let code = match request["scope"].as_str() {
                None | Some("owner") => tokens.pair_code(&me.name, valid, lasts, me.expires_ms)?,
                Some("external_client") => {
                    tokens.external_client_pair_code(&me.name, valid, lasts, me.expires_ms)?
                }
                Some(_) => {
                    return respond(
                        &mut sock,
                        "400 Bad Request",
                        "application/json",
                        br#"{"error":"scope"}"#,
                    )
                    .await
                }
            };
            let body = json!({ "code": code, "expires_ms": now_ms() + PAIR_VALID_SECS * 1000 });
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        ("DELETE", "/session") => {
            if let (Check::Tokens(tokens), Some(t)) = (check, &session) {
                tokens.end(t)?;
            }
            let body = json!({ "ok": true, "entry": entry });
            respond_with(
                &mut sock,
                "200 OK",
                "application/json",
                &cookie.set("", 0),
                body.to_string().as_bytes(),
            )
            .await
        }
        ("GET", "/health") => {
            let body = json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") });
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        ("POST", "/rpc") => {
            if !authed && !hub_authed {
                return respond(&mut sock, "401 Unauthorized", "text/plain", b"token").await;
            }
            let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let method = v["method"].as_str().unwrap_or("").to_string();
            let mut params = v.get("params").cloned().unwrap_or(json!({}));
            if !authed {
                // Its hello does not set this computer's time zone.
                if let Some(p) = params.as_object_mut() {
                    p.remove("tz");
                }
                if let Err(words) = host.hub_allows(&method, &params) {
                    let out = json!({ "ok": false, "error": words });
                    return respond(
                        &mut sock,
                        "200 OK",
                        "application/json",
                        out.to_string().as_bytes(),
                    )
                    .await;
                }
            }
            // A device for notifications is tied to the token or session that added it, and
            // names the address its page has (ADR 0047). Never taken from the page.
            if method == "push_add" && params.is_object() {
                let by = match check {
                    Check::Tokens(tokens) => session
                        .as_deref()
                        .or(Some(req.token()))
                        .and_then(|t| tokens.check(t)),
                    Check::OneTime(_) => Some("local".to_string()),
                };
                params["_by"] = json!(by.unwrap_or_default());
                params["_origin"] = json!(req.header("origin").unwrap_or(""));
            }
            if method.starts_with("dictation_") && params.is_object() {
                let credential = session.as_deref().unwrap_or_else(|| req.token());
                params["_dictation_owner"] =
                    json!(format!("web:{:x}", Sha256::digest(credential.as_bytes())));
            }
            // Only the app's own window goes to another runtime's page; a browser here would
            // move that window instead of itself (it shows the item's words).
            // Listening here is for this computer's own window: the app's, or the page its
            // one-time token opened. A saved token or session may be a phone or another runtime.
            let elsewhere = method == "port_open" && matches!(check, Check::Tokens(_));
            let out = match if method == "attention_go" {
                Err(anyhow::anyhow!(
                    "only this computer's window opens another runtime's page"
                ))
            } else if elsewhere {
                Err(anyhow::anyhow!(
                    "only this computer's window opens a port here"
                ))
            } else if authed {
                crate::host::from_away(away, host.call(&method, params)).await
            } else {
                host.hub_call(&method, params).await
            } {
                Ok(r) => json!({ "ok": true, "result": r }),
                Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
            };
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                out.to_string().as_bytes(),
            )
            .await
        }
        ("GET", "/events") => {
            if !authed && !hub_authed {
                return respond(&mut sock, "401 Unauthorized", "text/plain", b"token").await;
            }
            // A stream outlives the check that opened it: with saved tokens it checks again at
            // each ping and, at most once a second, before an event, and ends once the token or
            // session it came with is revoked or over.
            let credential = match check {
                Check::Tokens(tokens) => Some((
                    tokens.clone(),
                    session.clone().unwrap_or_else(|| req.token().to_string()),
                )),
                Check::OneTime(_) => None,
            };
            let still = |last: &mut std::time::Instant| -> bool {
                *last = std::time::Instant::now();
                credential
                    .as_ref()
                    .is_none_or(|(t, c)| t.check(c).is_some() || t.check_hub(c).is_some())
            };
            let mut checked = std::time::Instant::now();
            if !places.stream() {
                places.waiting();
                return busy(&mut sock).await;
            }
            let mut rx = host.subscribe();
            sock.write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n{PAGE_HEADERS}Connection: keep-alive\r\n\r\n: ready\n\n")
                    .as_bytes(),
            )
            .await?;
            let (mut peer, mut output) = tokio::io::split(sock);
            let mut unexpected = [0u8; 1];
            let mut ping = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                tokio::select! {
                    closed = peer.read(&mut unexpected) => { closed?; return Ok(()); }
                    ev = rx.recv() => {
                        if checked.elapsed() >= std::time::Duration::from_secs(1) && !still(&mut checked) {
                            return Ok(());
                        }
                        match ev {
                            // A hub hears no app's own events, and the Terminals, processes and
                            // files of the chats this computer anchors for it only.
                            Ok(v) if !authed && !host.hub_hears(&v) => {}
                            Ok(v) => output.write_all(format!("data: {v}\n\n").as_bytes()).await?,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                output.write_all(b"data: {\"kind\":\"resync\"}\n\n").await?
                            }
                            Err(_) => return Ok(()),
                        }
                    }
                    _ = ping.tick() => {
                        if !still(&mut checked) {
                            return Ok(());
                        }
                        output.write_all(b": ping\n\n").await?
                    }
                }
            }
        }
        // What a phone's Home Screen needs to add the page as an app; public, like the page.
        ("GET", "/manifest.webmanifest") => {
            let Some(assets) = assets.as_ref() else {
                return respond(&mut sock, "404 Not Found", "text/plain", b"not found").await;
            };
            let body = host.manifest(assets.title()).to_string();
            respond(
                &mut sock,
                "200 OK",
                "application/manifest+json",
                body.as_bytes(),
            )
            .await
        }
        ("GET", path) => match assets.as_ref().and_then(|assets| assets.get(path)) {
            Some((body, mime))
                if assets
                    .as_ref()
                    .is_some_and(|assets| assets.is_wasm_worker(path)) =>
            {
                respond_with_policy(&mut sock, "200 OK", mime, "", &body, WASM_WORKER_HEADERS).await
            }
            Some((body, mime))
                if assets
                    .as_ref()
                    .is_some_and(|assets| assets.is_frame_asset(path)) =>
            {
                respond_with_policy(&mut sock, "200 OK", mime, "", &body, FRAME_ASSET_HEADERS).await
            }
            Some((body, mime))
                if assets
                    .as_ref()
                    .is_some_and(|assets| assets.is_preview(path)) =>
            {
                respond_with_policy(&mut sock, "200 OK", mime, "", &body, PREVIEW_HEADERS).await
            }
            Some((body, mime)) => respond(&mut sock, "200 OK", mime, &body).await,
            None => respond(&mut sock, "404 Not Found", "text/plain", b"not found").await,
        },
        _ => respond(&mut sock, "405 Method Not Allowed", "text/plain", b"").await,
    }
}

/// Answer a lent model call as `text/event-stream`: the events of [`LendRun`], pings while it
/// thinks. The runtime closing the stream ends the call, and its program with it.
async fn lend_stream<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    host: &Arc<Host>,
    body: &[u8],
) -> anyhow::Result<()> {
    use ark_sdk::prelude::ark_model::lent::Event;
    let run = match Box::pin(host.lend_begin(body)).await {
        Ok(run) => run,
        Err(refusal) => {
            return respond(
                &mut sock,
                "200 OK",
                "text/event-stream",
                format!(": ready\n\ndata: {}\n\n", refusal.to_json()).as_bytes(),
            )
            .await
        }
    };
    sock.write_all(
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n{PAGE_HEADERS}Connection: close\r\n\r\n: ready\n\n")
            .as_bytes(),
    )
    .await?;
    let (mut peer, mut output) = tokio::io::split(sock);
    let (events, mut heard) = tokio::sync::mpsc::unbounded_channel::<Event>();
    let mut call = Box::pin(run.go(events));
    let mut over = false;
    let mut unexpected = [0u8; 1];
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(15));
    loop {
        tokio::select! {
            closed = peer.read(&mut unexpected) => { closed?; return Ok(()); }
            _ = &mut call, if !over => { over = true; }
            event = heard.recv() => match event {
                Some(event) => output.write_all(format!("data: {}\n\n", event.to_json()).as_bytes()).await?,
                None => return Ok(()),
            },
            _ = ping.tick() => output.write_all(b": ping\n\n").await?,
        }
    }
}

/// A stream a joined computer opened inside its dial (ADR 0147): bound to that computer's id
/// by the dial, never to a token it sends. Only `/rpc` under member scope and `/events`;
/// every other route is closed to it by construction. It ends when the computer is removed.
async fn member_request<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    req: Request,
    host: &Arc<Host>,
    tokens: &Tokens,
    computer: &str,
    mut places: Places,
) -> anyhow::Result<()> {
    if !tokens.computer_live(computer) {
        return respond(
            &mut sock,
            "401 Unauthorized",
            "application/json",
            br#"{"error":"removed"}"#,
        )
        .await;
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/rpc") => {
            let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let method = v["method"].as_str().unwrap_or("").to_string();
            let params = v.get("params").cloned().unwrap_or(json!({}));
            let out = match crate::member_scope::allowed(&method, &params) {
                Err(words) => json!({ "ok": false, "error": words }),
                Ok(()) => match Box::pin(host.member_call(computer, &method, params)).await {
                    Ok(r) => json!({ "ok": true, "result": r }),
                    Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
                },
            };
            respond(
                &mut sock,
                "200 OK",
                "application/json",
                out.to_string().as_bytes(),
            )
            .await
        }
        ("GET", "/events") => {
            // A member's event streams are few and apart from the owner's and the phones'.
            places.waiting();
            let Some(_slot) = host.member_event_slot(computer) else {
                return busy(&mut sock).await;
            };
            let mut rx = host.subscribe();
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: keep-alive\r\n\r\n: ready\n\n",
            )
            .await?;
            let (mut peer, mut output) = tokio::io::split(sock);
            let mut unexpected = [0u8; 1];
            let mut ping = tokio::time::interval(std::time::Duration::from_secs(15));
            let mut checked = std::time::Instant::now();
            loop {
                tokio::select! {
                    closed = peer.read(&mut unexpected) => { closed?; return Ok(()); }
                    ev = rx.recv() => {
                        if checked.elapsed() >= std::time::Duration::from_secs(1) {
                            checked = std::time::Instant::now();
                            if !tokens.computer_live(computer) {
                                return Ok(());
                            }
                        }
                        match ev {
                            Ok(v) => {
                                if let Some(v) = host.member_heard(computer, &v) {
                                    output.write_all(format!("data: {v}\n\n").as_bytes()).await?
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                output.write_all(b"data: {\"kind\":\"resync\"}\n\n").await?
                            }
                            Err(_) => return Ok(()),
                        }
                    }
                    _ = ping.tick() => {
                        if !tokens.computer_live(computer) {
                            return Ok(());
                        }
                        output.write_all(b": ping\n\n").await?
                    }
                }
            }
        }
        _ => respond(&mut sock, "404 Not Found", "text/plain", b"not found").await,
    }
}

fn client_listener_path(path: &str) -> bool {
    path == "/health" || path == "/client/bootstrap" || path.starts_with("/client/v1/")
}

fn client_pair_response(paired: &crate::access::Session) -> anyhow::Result<Vec<u8>> {
    let digest = Sha256::digest(paired.token.as_bytes());
    let expires_at =
        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(paired.expires_ms) * 1_000_000)?
            .format(&time::format_description::well_known::Rfc3339)?;
    Ok(serde_json::to_vec(&ark_protocol::PairResponse {
        device_id: format!("{:x}", digest),
        credential: paired.token.clone(),
        expires_at,
        mutation_epoch: client_mutation_epoch(&paired.token),
        next_mutation_counter: ark_protocol::DecimalString::new("1").expect("one"),
    })?)
}

/// Answers with the chat `id` of this computer, or says why it cannot.
async fn respond_client_chat<S: AsyncWrite + Unpin>(
    sock: &mut S,
    host: &Arc<Host>,
    id: &str,
) -> anyhow::Result<()> {
    match crate::client::conversation(host, id).await {
        Ok(body) => {
            let body = body.to_string();
            respond(sock, "200 OK", "application/json", body.as_bytes()).await
        }
        Err(error) if crate::client::is_missing(&error) => {
            client_error(
                sock,
                "chat_missing",
                "That chat is no longer available.",
                "404 Not Found",
            )
            .await
        }
        Err(error) => {
            tracing::error!("could not read client chat: {error:#}");
            client_error(
                sock,
                "chat_unavailable",
                "That chat could not be opened. Try again.",
                "500 Internal Server Error",
            )
            .await
        }
    }
}

/// The answer to a client whose pairing no longer holds.
async fn signed_out<S: AsyncWrite + Unpin>(sock: &mut S) -> anyhow::Result<()> {
    let display = "This device is no longer connected. Pair it again.";
    client_error(sock, "signed_out", display, "401 Unauthorized").await
}

async fn client_error<S: AsyncWrite + Unpin>(
    sock: &mut S,
    code: &str,
    display: &str,
    status: &str,
) -> anyhow::Result<()> {
    client_error_retry(sock, code, display, status, None).await
}

async fn client_error_retry<S: AsyncWrite + Unpin>(
    sock: &mut S,
    code: &str,
    display: &str,
    status: &str,
    retry_after_seconds: Option<u64>,
) -> anyhow::Result<()> {
    let body = ark_protocol::ErrorEnvelope {
        code: code.into(),
        display: display.into(),
        retry_after_seconds,
    };
    respond(
        sock,
        status,
        "application/json",
        &serde_json::to_vec(&body)?,
    )
    .await
}

fn client_mutation_epoch(credential: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"ark-native-mutation-epoch\0");
    digest.update(credential.as_bytes());
    format!("{:x}", digest.finalize())
}

fn client_device_id(credential: &str) -> String {
    format!("{:x}", Sha256::digest(credential.as_bytes()))
}

/// What a paired client can read and do beyond what every client can.
fn later_capabilities() -> [String; 4] {
    ["notes.read", "changes.read", "tasks.create", "tasks.due"].map(String::from)
}

/// Whether `path` is one of the lists and pages [`client_read`] answers.
fn is_client_read(path: &str) -> bool {
    matches!(
        path,
        "/client/v1/done" | "/client/v1/tasks" | "/client/v1/notes"
    ) || path.starts_with("/client/v1/notes/")
        || client_changes_path(path).is_some()
}

fn client_changes_path(path: &str) -> Option<&str> {
    path.strip_prefix("/client/v1/chats/")?
        .strip_suffix("/changes")
        .filter(|chat| !chat.contains('/'))
}

/// What a paired device reads of Desktop's lists: what was done, the tasks and the notes.
async fn client_read<S: AsyncWrite + Unpin>(
    sock: &mut S,
    host: &Arc<Host>,
    authed: bool,
    hub: bool,
    path: &str,
) -> anyhow::Result<()> {
    if !authed {
        return client_error(
            sock,
            "signed_out",
            "This device is no longer connected. Pair it again.",
            "401 Unauthorized",
        )
        .await;
    }
    if let Some(id) = client_changes_path(path) {
        // The runtime this computer joined reads the changes, which carry file text, only of
        // a chat this computer made for it (ADR 0138): never of the person's own.
        if hub && !host.is_anchor(id) {
            return client_error(
                sock,
                "chat_missing",
                "The changes of this chat are read on its computer.",
                "404 Not Found",
            )
            .await;
        }
        return client_changes(sock, host, id).await;
    }
    let body = match path {
        "/client/v1/done" => crate::client::done(host).await?,
        "/client/v1/tasks" => crate::client::tasks(host).await?,
        _ => {
            let mut notes = crate::client::notes(host).await?;
            match path.strip_prefix("/client/v1/notes/") {
                None => {
                    let rows: Vec<_> = notes.into_iter().map(crate::client::note_row).collect();
                    serde_json::json!({ "items": rows })
                }
                Some(id) => {
                    let Some(at) = notes.iter().position(|note| note["id"] == id) else {
                        return client_error(
                            sock,
                            "note_missing",
                            "That note is gone, or its computer is not answering.",
                            "404 Not Found",
                        )
                        .await;
                    };
                    notes.swap_remove(at)
                }
            }
        }
    };
    respond(
        sock,
        "200 OK",
        "application/json",
        body.to_string().as_bytes(),
    )
    .await
}

/// What a chat changed, read on the computer the chat runs on.
async fn client_changes<S: AsyncWrite + Unpin>(
    sock: &mut S,
    host: &Arc<Host>,
    id: &str,
) -> anyhow::Result<()> {
    let read = match host.client_mirror_chat(id) {
        Some((placed, chat)) => match host.client_mirror_changes(&placed, &chat, id).await {
            Ok(body) => Some(body),
            Err(error) => {
                // The computer's own refusal is its answer; anything else is the way there.
                let (code, status) =
                    match error.downcast_ref::<ark_interact::remote::ProtocolError>() {
                        Some(said) => (said.code.as_str(), "404 Not Found"),
                        None => ("computer_unavailable", "503 Service Unavailable"),
                    };
                return client_error(sock, code, &error.to_string(), status).await;
            }
        },
        None => crate::client::changes(host, id).await?,
    };
    let Some(body) = read else {
        return client_error(
            sock,
            "chat_missing",
            "That chat no longer exists.",
            "404 Not Found",
        )
        .await;
    };
    respond(
        sock,
        "200 OK",
        "application/json",
        body.to_string().as_bytes(),
    )
    .await
}

fn client_result_path(path: &str) -> Option<(&str, &str)> {
    let tail = path.strip_prefix("/client/v1/chats/")?;
    let (chat, result) = tail.split_once("/results/")?;
    (!chat.is_empty() && !result.is_empty() && !chat.contains('/') && !result.contains('/'))
        .then_some((chat, result))
}

/// `/client/v1/agents/{project}/{name}/conversations` with both segments percent-decoded and valid.
fn client_agent_conversations_path(path: &str) -> Option<(String, String)> {
    let tail = path
        .strip_prefix("/client/v1/agents/")?
        .strip_suffix("/conversations")?;
    let (project, name) = tail.split_once('/')?;
    let project = percent_decode(project)?;
    let name = percent_decode(name)?;
    (crate::host::agent_conversations::valid_segment(&project, 128)
        && crate::host::agent_conversations::valid_segment(&name, 64))
    .then_some((project, name))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = text.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn provider_authorization_begin_path(path: &str) -> Option<&str> {
    let provider = path
        .strip_prefix("/client/v1/connections/")?
        .strip_suffix("/authorizations")?;
    (!provider.is_empty() && !provider.contains('/')).then_some(provider)
}

fn provider_connection_path(path: &str) -> Option<&str> {
    let provider = path.strip_prefix("/client/v1/connections/")?;
    (!provider.is_empty() && !provider.contains('/')).then_some(provider)
}

fn provider_cli(provider: Option<&str>) -> Option<ark_model::cli::Cli> {
    match provider? {
        "claude" => Some(ark_model::cli::Cli::Claude),
        "codex" => Some(ark_model::cli::Cli::Codex),
        _ => None,
    }
}

fn provider_authorization_attempt_path(path: &str) -> Option<&str> {
    let attempt = path.strip_prefix("/client/v1/authorizations/")?;
    (!attempt.is_empty() && !attempt.contains('/')).then_some(attempt)
}

fn provider_authorization_code_path(path: &str) -> Option<&str> {
    let attempt = path
        .strip_prefix("/client/v1/authorizations/")?
        .strip_suffix("/code")?;
    (!attempt.is_empty() && !attempt.contains('/')).then_some(attempt)
}

fn provider_connection(
    provider: ark_model::cli::Cli,
    state: ark_model::authorization::ConnectionState,
) -> ark_protocol::ProviderConnectionSummary {
    use ark_model::authorization::ConnectionState;
    let title = provider.label();
    let (state, display) = match state {
        ConnectionState::Ready => ("ready", format!("{title} is connected.")),
        ConnectionState::NeedsAuthorization => ("needs_authorization", format!("Connect {title}.")),
        ConnectionState::Authorizing => ("authorizing", format!("{title} is being connected.")),
        ConnectionState::Unavailable => ("unavailable", format!("{title} is not available here.")),
    };
    ark_protocol::ProviderConnectionSummary {
        id: provider.name().into(),
        title: title.into(),
        state: state.into(),
        display,
    }
}

fn provider_attempt(
    attempt: &ark_model::authorization::AttemptView,
) -> anyhow::Result<ark_protocol::ProviderAuthorizationAttempt> {
    use ark_model::authorization::AttemptState;
    let state = match attempt.state {
        AttemptState::WaitingForCode => "waiting_for_code",
        AttemptState::WaitingForBrowser => "waiting_for_browser",
        AttemptState::Verifying => "verifying",
        AttemptState::Ready => "ready",
        AttemptState::Failed => "failed",
        AttemptState::Cancelled => "cancelled",
        AttemptState::Expired => "expired",
    };
    let expires_at =
        time::OffsetDateTime::from_unix_timestamp(i64::try_from(attempt.expires_unix_seconds)?)?
            .format(&time::format_description::well_known::Rfc3339)?;
    Ok(ark_protocol::ProviderAuthorizationAttempt {
        id: attempt.id.clone(),
        connection_id: attempt.connection_id.clone(),
        state: state.into(),
        authorization_url: attempt.authorization_url.clone(),
        user_code: attempt.user_code.clone(),
        expires_at,
        display: attempt.display.clone(),
    })
}

async fn provider_attempt_response<S: AsyncWrite + Unpin>(
    sock: &mut S,
    attempt: &ark_model::authorization::AttemptView,
) -> anyhow::Result<()> {
    respond(
        sock,
        "200 OK",
        "application/json",
        &serde_json::to_vec(&provider_attempt(attempt)?)?,
    )
    .await
}

async fn provider_authorization_error<S: AsyncWrite + Unpin>(
    sock: &mut S,
    error: ark_model::authorization::AuthorizationError,
) -> anyhow::Result<()> {
    use ark_model::authorization::AuthorizationError;
    let (code, display, status, retry) = match error {
        AuthorizationError::InvalidRequest => (
            "invalid_request",
            "Check the sign-in request and try again.",
            "400 Bad Request",
            None,
        ),
        AuthorizationError::InvalidCode => (
            "invalid_authorization_code",
            "Check the sign-in code and try again.",
            "400 Bad Request",
            None,
        ),
        AuthorizationError::Missing => (
            "authorization_missing",
            "This sign-in is no longer available.",
            "404 Not Found",
            None,
        ),
        AuthorizationError::InProgress => (
            "authorization_in_progress",
            "Claude is already being connected.",
            "409 Conflict",
            None,
        ),
        AuthorizationError::CodeUsed => (
            "authorization_code_used",
            "This sign-in code is already being checked.",
            "409 Conflict",
            None,
        ),
        AuthorizationError::AlreadyReady => (
            "connection_ready",
            "Claude is already connected.",
            "409 Conflict",
            None,
        ),
        AuthorizationError::Unavailable | AuthorizationError::CleanupFailed => (
            "connection_unavailable",
            "Claude is not available here.",
            "503 Service Unavailable",
            None,
        ),
        AuthorizationError::Capacity {
            retry_after_seconds,
        } => (
            "authorization_capacity",
            "Too many recent sign-ins. Try again shortly.",
            "429 Too Many Requests",
            Some(retry_after_seconds),
        ),
        AuthorizationError::Failed => (
            "authorization_failed",
            "Claude could not be connected. Try again.",
            "502 Bad Gateway",
            None,
        ),
    };
    client_error_retry(sock, code, display, status, retry).await
}

fn safe_download_name(name: &str) -> String {
    let safe = name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || " ._-".contains(*character))
        .take(120)
        .collect::<String>();
    let safe = safe.trim_matches([' ', '.']);
    if safe.is_empty() {
        "result".into()
    } else {
        safe.into()
    }
}

fn client_result_mime<'a>(kind: &str, name: &'a str) -> &'a str {
    match name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
    {
        Some(extension) if extension == "json" => "application/json",
        Some(extension) if extension == "pdf" => "application/pdf",
        Some(extension) if extension == "png" => "image/png",
        Some(extension) if extension == "jpg" || extension == "jpeg" => "image/jpeg",
        Some(extension) if extension == "gif" => "image/gif",
        Some(extension) if extension == "webp" => "image/webp",
        Some(extension) if extension == "zip" => "application/zip",
        Some(extension) if extension == "csv" => "text/csv; charset=utf-8",
        Some(extension) if extension == "html" || extension == "htm" => "text/html; charset=utf-8",
        Some(extension) if extension == "md" || extension == "txt" => "text/plain; charset=utf-8",
        _ if matches!(kind, "text" | "source") => "text/plain; charset=utf-8",
        _ if kind == "json" => "application/json",
        _ => "application/octet-stream",
    }
}

fn client_event(
    host: &Host,
    owner: &str,
    value: &Value,
) -> anyhow::Result<Option<ark_protocol::EventEnvelope>> {
    // A live-only event (an agent's streamed text) is not numbered: not a change to read.
    let Some(sequence) = value["seq"].as_u64() else {
        return Ok(None);
    };
    let mut event_type = value["kind"].as_str().unwrap_or("changed").to_string();
    let mut affects = vec!["home".to_string()];
    let terminal = if event_type == "term" {
        let reference: crate::resource::ResourceRef =
            match serde_json::from_value(value["ref"].clone()) {
                Ok(reference) => reference,
                Err(_) => return Ok(None),
            };
        let crate::resource::ResourceAuthority::Project { route } = reference.authority else {
            return Ok(None);
        };
        let ended_owner = value["_client_owner"].as_str();
        if ended_owner != Some(owner) && !host.client_owns_terminal(owner, &route) {
            return Ok(None);
        }
        event_type = "terminal".into();
        affects.clear();
        affects.push(format!("terminal:{route}"));
        Some(ark_protocol::TerminalEvent {
            handle: route,
            generation: value["generation"].as_str().unwrap_or("").to_string(),
            cursor: value["cursor"].as_u64().map(|cursor| {
                ark_protocol::DecimalString::new(cursor.to_string()).expect("u64 is decimal")
            }),
            data: value["data"].as_str().map(str::to_string),
            gap: value["gap"].as_bool().unwrap_or(false),
            ended: value["exit"].as_bool().unwrap_or(false),
        })
    } else {
        None
    };
    if matches!(
        event_type.as_str(),
        "sessions" | "turn_started" | "turn_finished"
    ) {
        affects.push("chats".into());
        if event_type == "sessions"
            && (value["session"].is_null()
                || value["session"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("agent:")))
        {
            affects.push("openChat".into());
        }
    }
    if let Some(session) = value["session"].as_str() {
        affects.push(format!("chat:{session}"));
    }
    Ok(Some(ark_protocol::EventEnvelope {
        id: format!("event-{sequence}"),
        sequence: ark_protocol::DecimalString::new(sequence.to_string())
            .map_err(anyhow::Error::msg)?,
        event_type,
        affects,
        terminal,
        words: None,
    }))
}

/// A native client's event stream: what it missed since `after`, then each change until it leaves
/// or its credential ends. With `words`, also the words an agent is writing.
async fn stream_client_events<S: AsyncRead + AsyncWrite + Unpin>(
    mut sock: S,
    host: &Host,
    owner: String,
    credential: (Tokens, String),
    after: u64,
    words: bool,
) -> anyhow::Result<()> {
    let mut receiver = host.subscribe();
    sock.write_all(
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n{PAGE_HEADERS}Connection: keep-alive\r\n\r\n: ready\n\n")
            .as_bytes(),
    )
    .await?;
    match host.client_event_replay(after) {
        Some(events) => {
            for event in events {
                if credential.0.check(&credential.1).is_none() {
                    return Ok(());
                }
                write_client_event(&mut sock, host, &owner, &event).await?;
            }
        }
        None => {
            if credential.0.check(&credential.1).is_none() {
                return Ok(());
            }
            write_resync_event(&mut sock, after).await?
        }
    }
    let (mut peer, mut output) = tokio::io::split(sock);
    let mut unexpected = [0u8; 1];
    let mut credential_check = tokio::time::interval(std::time::Duration::from_millis(250));
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(15));
    // Asked with `words=1`: the turns that wrote since the last flush. A model streams
    // many pieces a second and a phone gets all the words each time, so they are
    // gathered and sent a few times a second.
    let mut writing = std::collections::HashMap::new();
    let mut flush = tokio::time::interval(WORDS_EVERY);
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut sequence = after;
    loop {
        tokio::select! {
            closed = peer.read(&mut unexpected) => { closed?; return Ok(()); }
            event = receiver.recv() => match event {
                Ok(event) => {
                    if credential.0.check(&credential.1).is_none() {
                        return Ok(());
                    }
                    sequence = event["seq"].as_u64().unwrap_or(sequence);
                    if words && event["kind"] == "orch_text" {
                        let of = |key: &str| event[key].as_str().unwrap_or("").to_string();
                        writing.insert(of("task"), (of("project"), of("agent")));
                    }
                    write_client_event(&mut output, host, &owner, &event).await?
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if credential.0.check(&credential.1).is_none() {
                        return Ok(());
                    }
                    write_resync_event(&mut output, after).await?
                }
                Err(_) => return Ok(()),
            },
            _ = credential_check.tick() => {
                if credential.0.check(&credential.1).is_none() {
                    return Ok(());
                }
            }
            _ = ping.tick() => {
                output.write_all(b": ping\n\n").await?;
            }
            _ = flush.tick(), if !writing.is_empty() => {
                if credential.0.check(&credential.1).is_none() {
                    return Ok(());
                }
                for (task, (project, agent)) in writing.drain() {
                    if let Some(words) = host.client_live_words(&project, &agent, &task) {
                        write_words_event(&mut output, sequence, words).await?;
                    }
                }
            }
        }
    }
}

async fn write_client_event<S: AsyncWrite + Unpin>(
    sock: &mut S,
    host: &Host,
    owner: &str,
    value: &Value,
) -> anyhow::Result<()> {
    let Some(event) = client_event(host, owner, value)? else {
        return Ok(());
    };
    let body = serde_json::to_string(&event)?;
    sock.write_all(format!("id: {}\ndata: {body}\n\n", event.id).as_bytes())
        .await?;
    Ok(())
}

/// How often a stream that asked for live words sends them.
const WORDS_EVERY: std::time::Duration = std::time::Duration::from_millis(300);

/// Live words are no change to read again: no `id:` line, and the last change's sequence.
async fn write_words_event<S: AsyncWrite + Unpin>(
    sock: &mut S,
    sequence: u64,
    words: ark_protocol::LiveWords,
) -> anyhow::Result<()> {
    let event = ark_protocol::EventEnvelope {
        id: format!("words-{}", words.turn),
        sequence: ark_protocol::DecimalString::new(sequence.to_string())
            .map_err(anyhow::Error::msg)?,
        event_type: "orch_text".into(),
        affects: Vec::new(),
        terminal: None,
        words: Some(words),
    };
    let body = serde_json::to_string(&event)?;
    sock.write_all(format!("data: {body}\n\n").as_bytes())
        .await?;
    Ok(())
}

async fn write_resync_event<S: AsyncWrite + Unpin>(sock: &mut S, after: u64) -> anyhow::Result<()> {
    let event = ark_protocol::EventEnvelope {
        id: format!("resync-{after}"),
        sequence: ark_protocol::DecimalString::new(after.to_string())
            .map_err(anyhow::Error::msg)?,
        event_type: "resync".into(),
        affects: vec!["home".into(), "chats".into(), "openChat".into()],
        terminal: None,
        words: None,
    };
    let body = serde_json::to_string(&event)?;
    sock.write_all(format!("id: {}\ndata: {body}\n\n", event.id).as_bytes())
        .await?;
    Ok(())
}

/// The `/` list of one agent's chats for a client; another program's agent takes only its own.
fn client_commands(program: bool) -> Value {
    ark_interact::AGENT_CHAT_COMMANDS
        .iter()
        .filter(|command| command.program || !program)
        .map(|command| {
            json!({
                "name": command.name,
                "summary": command.summary,
                "runs_there": command.run.is_some(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_here_is_one_the_browser_opened_at_this_computer() {
        let page = |host: &str, origin: &str, forwarded: bool| {
            let mut headers = vec![
                ("Host".to_string(), host.to_string()),
                ("Origin".to_string(), origin.to_string()),
            ];
            if forwarded {
                headers.push(("X-Forwarded-For".into(), "10.0.0.2".into()));
            }
            let req = Request {
                method: "POST".into(),
                path: "/rpc".into(),
                query: String::new(),
                headers,
                body: Vec::new(),
            };
            let dir = tempfile::tempdir().unwrap();
            let check = Check::Tokens(Tokens::in_store(dir.path()));
            // Without the session cookie a token is away wherever it comes from.
            assert!(check.away(&req, 80, false));
            !check.away(&req, 80, true)
        };
        assert!(page("127.0.0.1:80", "http://127.0.0.1:80", false));
        assert!(page("localhost:80", "http://localhost:80", false));
        assert!(!page("mac.example", "https://mac.example", false));
        assert!(!page("127.0.0.1:80", "https://mac.example", false));
        assert!(!page("127.0.0.1:80", "http://127.0.0.1:80", true));
    }

    /// A stream, a reach waiting on another computer and a carried dial each give back the
    /// places a short request needs.
    #[test]
    fn places_go_back_when_a_request_stops_being_short_work() {
        let (open, working, streams) = (
            Arc::new(tokio::sync::Semaphore::new(2)),
            Arc::new(tokio::sync::Semaphore::new(2)),
            Arc::new(tokio::sync::Semaphore::new(1)),
        );
        let place = || Places {
            kept: vec![Arc::clone(&open).try_acquire_owned().unwrap()],
            working: Some(Arc::clone(&working).try_acquire_owned().unwrap()),
            streams: Arc::clone(&streams),
        };
        let free = || {
            (
                open.available_permits(),
                working.available_permits(),
                streams.available_permits(),
            )
        };

        let mut reach = place();
        reach.waiting();
        assert_eq!(free(), (1, 2, 1), "a reach keeps only its open place");

        let mut stream = place();
        assert!(stream.stream());
        assert_eq!(free(), (1, 2, 0), "a stream holds only a stream place");
        let mut second = place();
        assert!(!second.stream(), "one stream too many");
        assert_eq!(
            free(),
            (0, 1, 0),
            "a refused stream still holds its places until it answers"
        );

        let mut dial = second;
        dial.release();
        drop(reach);
        assert_eq!(free(), (2, 2, 0), "a carried dial holds nothing");
        drop(stream);
        assert_eq!(free(), (2, 2, 1));
    }

    /// A native client reads changes by number: a live-only event (an agent's streamed text)
    /// is not one, and a numbered event still is.
    #[tokio::test]
    async fn a_live_only_event_is_not_a_client_event() {
        let dir = tempfile::tempdir().unwrap();
        let ark = ark_sdk::prelude::Ark::builder()
            .store_root(dir.path())
            .build()
            .unwrap();
        let (host, _) = crate::ArkUi::new(ark_interact::App::new("Test").ark(ark))
            .open()
            .await
            .unwrap();
        let live = json!({ "kind": "orch_text", "task": "t-1", "agent": "scribe", "text": "Sav" });
        assert!(client_event(&host, "owner", &live).unwrap().is_none());
        let kept = json!({ "kind": "orch", "seq": 7, "event": {} });
        let event = client_event(&host, "owner", &kept).unwrap().unwrap();
        assert_eq!(event.id, "event-7");
        assert_eq!(event.event_type, "orch");
    }

    /// A phone's change that takes long holds the changes after it, never the listener.
    #[tokio::test]
    async fn a_long_change_from_a_phone_keeps_nobody_at_the_door() {
        let dir = tempfile::tempdir().unwrap();
        let ark = ark_sdk::prelude::Ark::builder()
            .store_root(dir.path())
            .build()
            .unwrap();
        let (host, _) = crate::ArkUi::new(ark_interact::App::new("Test").ark(ark))
            .open()
            .await
            .unwrap();
        let (served, task) = serve_with(
            host.clone(),
            "127.0.0.1:0",
            ServeConfig {
                assets: None,
                access: Access::OneTime,
                entry: None,
                surface: ListenerSurface::ClientOnly,
                account_pairing: None,
                route_id: None,
            },
        )
        .await
        .unwrap();
        let pending = json!({
            "device": "owner", "epoch": "e", "counter": "1", "operation": "attention.answer",
            "target": "t", "inputDigest": "d", "input": { "choiceId": "once" },
            "receipt": { "status": "accepted" },
        });
        let long = host.long_client_mutation(&pending).await;
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let answer = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", served.port))
                .await
                .unwrap();
            sock.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .await
                .unwrap();
            let mut first = [0u8; 8];
            sock.read_exact(&mut first).await.unwrap();
            first
        })
        .await
        .expect("answered while the change goes on");
        assert_eq!(&answer, b"HTTP/1.1");
        drop(long);
        task.abort();
    }
}

#[cfg(test)]
mod client_commands_tests {
    #[test]
    fn an_agent_on_another_program_lists_only_its_own_commands() {
        let names = |program| {
            super::client_commands(program)
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(true), ["model", "stop"]);
        assert!(names(false).contains(&"compact".to_string()));
    }
}
