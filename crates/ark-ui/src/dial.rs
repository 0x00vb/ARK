//! A computer that dials out to another runtime (ADR 0138). A computer behind NAT cannot be
//! reached, so it opens one WebSocket to the runtime it joined and that runtime's calls to it
//! travel inside: each connection the runtime makes to `unix:<dir>/<id>.sock` is one stream,
//! and on the computer each stream is a connection into its own server, checked with its own
//! tokens. Nothing above the socket changes: links, held chats, placed agents and copies are
//! the same as over SSH (ADR 0052).
//!
//! ```text
//! computer ── wss GET /hub/v1/dial (its credential) ──► runtime
//!   each OPEN: a connection into its server ◄── frames ◄── each connection on <id>.sock
//! ```
//!
//! Frames are binary WebSocket messages, `[kind u8][stream u32 BE][payload]`: OPEN, DATA (at
//! most 64 KiB), CLOSE, CREDIT (u32 bytes). Only the runtime opens streams. Each stream has
//! 256 KiB of credit each way: a sender waits at zero, the receiver gives credit back as it
//! writes, so the reader never waits on one stream and a slow stream cannot stall the others.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::access::Tokens;

/// The dial's protocol version, in the `ark-dial` header.
pub const VERSION: &str = "1";
/// Where a computer dials.
pub const PATH: &str = "/hub/v1/dial";
/// Where a computer trades its code.
pub const JOIN_PATH: &str = "/hub/v1/join";
/// Where a computer's agent reaches the person's agents on other computers (ADR 0140).
pub const REACH_PATH: &str = "/hub/v1/reach";

const OPEN: u8 = 1;
const DATA: u8 = 2;
const CLOSE: u8 = 3;
const CREDIT: u8 = 4;
/// The most a DATA frame carries.
pub(crate) const MAX_DATA: usize = 64 * 1024;
/// What each side may send on a stream before the other gives credit back.
const WINDOW: u32 = 256 * 1024;
/// A ping this often keeps proxies from closing a quiet connection.
const PING: Duration = Duration::from_secs(15);
/// Silence this long ends the connection (the `Links` rule).
const IDLE: Duration = Duration::from_secs(40);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    Open(u32),
    Data(u32, Vec<u8>),
    Close(u32),
    Credit(u32, u32),
}

impl Frame {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let (kind, id, payload): (u8, u32, &[u8]) = match self {
            Frame::Open(id) => (OPEN, *id, &[]),
            Frame::Data(id, data) => (DATA, *id, data),
            Frame::Close(id) => (CLOSE, *id, &[]),
            Frame::Credit(id, _) => (CREDIT, *id, &[]),
        };
        let mut out = Vec::with_capacity(5 + payload.len().max(4));
        out.push(kind);
        out.extend_from_slice(&id.to_be_bytes());
        match self {
            Frame::Credit(_, n) => out.extend_from_slice(&n.to_be_bytes()),
            _ => out.extend_from_slice(payload),
        }
        out
    }

    /// None for anything this version does not send: the connection ends on it.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Frame> {
        let (&kind, rest) = bytes.split_first()?;
        let id = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?);
        let payload = &rest[4..];
        match kind {
            OPEN if payload.is_empty() => Some(Frame::Open(id)),
            DATA if !payload.is_empty() && payload.len() <= MAX_DATA => {
                Some(Frame::Data(id, payload.to_vec()))
            }
            CLOSE if payload.is_empty() => Some(Frame::Close(id)),
            CREDIT if payload.len() == 4 => Some(Frame::Credit(
                id,
                u32::from_be_bytes(payload.try_into().ok()?),
            )),
            _ => None,
        }
    }
}

/// What one side may still send on a stream.
#[derive(Default)]
struct Credit {
    left: Mutex<u64>,
    more: Notify,
}

impl Credit {
    fn new() -> Arc<Credit> {
        Arc::new(Credit {
            left: Mutex::new(WINDOW as u64),
            more: Notify::new(),
        })
    }

    /// Wait for some credit and take up to `want` of it.
    async fn take(&self, want: usize) -> usize {
        loop {
            let notified = self.more.notified();
            {
                let mut left = self.left.lock().unwrap();
                if *left > 0 {
                    let n = (*left).min(want as u64) as usize;
                    *left -= n as u64;
                    return n;
                }
            }
            notified.await;
        }
    }

    fn give(&self, n: u32) {
        let mut left = self.left.lock().unwrap();
        *left = (*left + n as u64).min(WINDOW as u64);
        drop(left);
        self.more.notify_waiters();
    }
}

struct End {
    to_local: mpsc::UnboundedSender<Vec<u8>>,
    /// Bytes received and not yet written to this end: never more than the window.
    queued: Arc<std::sync::atomic::AtomicU64>,
    credit: Arc<Credit>,
    reader: tokio::task::JoinHandle<()>,
}

/// The streams of one connection.
struct Mux {
    out: mpsc::UnboundedSender<Frame>,
    streams: Mutex<HashMap<u32, End>>,
}

impl Mux {
    /// Carry `conn` as stream `id`: what it writes goes out as DATA within credit, and DATA
    /// for `id` is written to it.
    fn attach<C>(self: &Arc<Self>, id: u32, conn: C)
    where
        C: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (mut read, mut write) = tokio::io::split(conn);
        let (to_local, mut from_peer) = mpsc::unbounded_channel::<Vec<u8>>();
        let credit = Credit::new();
        let queued = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let out = self.out.clone();
        let writer = {
            let out = out.clone();
            let queued = queued.clone();
            async move {
                while let Some(data) = from_peer.recv().await {
                    if write.write_all(&data).await.is_err() {
                        break;
                    }
                    queued.fetch_sub(data.len() as u64, Ordering::Relaxed);
                    let _ = out.send(Frame::Credit(id, data.len() as u32));
                }
                let _ = write.shutdown().await;
            }
        };
        tokio::spawn(writer);
        let reader = {
            let credit = credit.clone();
            let me = Arc::downgrade(self);
            async move {
                let mut buf = vec![0u8; 16 * 1024];
                loop {
                    let room = credit.take(buf.len()).await;
                    match read.read(&mut buf[..room]).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            // What was taken and not used goes back.
                            credit.give((room - n) as u32);
                            if out.send(Frame::Data(id, buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
                let _ = out.send(Frame::Close(id));
                if let Some(me) = me.upgrade() {
                    me.streams.lock().unwrap().remove(&id);
                }
            }
        };
        let reader = tokio::spawn(reader);
        self.streams.lock().unwrap().insert(
            id,
            End {
                to_local,
                queued,
                credit,
                reader,
            },
        );
    }

    /// A frame from the other side. False: it broke the protocol.
    fn take(&self, frame: Frame) -> bool {
        match frame {
            Frame::Data(id, data) => {
                if let Some(end) = self.streams.lock().unwrap().get(&id) {
                    // More than the credit it was given: the other side broke the protocol.
                    let after = end.queued.fetch_add(data.len() as u64, Ordering::Relaxed)
                        + data.len() as u64;
                    if after > WINDOW as u64 {
                        return false;
                    }
                    let _ = end.to_local.send(data);
                }
                true
            }
            Frame::Credit(id, n) => {
                if let Some(end) = self.streams.lock().unwrap().get(&id) {
                    end.credit.give(n);
                }
                true
            }
            Frame::Close(id) => {
                if let Some(end) = self.streams.lock().unwrap().remove(&id) {
                    end.reader.abort();
                }
                true
            }
            Frame::Open(_) => false,
        }
    }
}

impl Drop for Mux {
    fn drop(&mut self) {
        for (_, end) in self.streams.lock().unwrap().drain() {
            end.reader.abort();
        }
    }
}

/// Run one connection until it ends. `incoming`: the runtime side, whose connections become
/// streams it opens. `accept`: the computer side, where each stream the runtime opens goes.
async fn run<S>(
    ws: WebSocketStream<S>,
    mut incoming: Option<&mut (dyn Accept + Send)>,
    accept: Option<mpsc::Sender<tokio::io::DuplexStream>>,
) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = ws.split();
    let (out, mut frames) = mpsc::unbounded_channel::<Frame>();
    let mux = Arc::new(Mux {
        out,
        streams: Mutex::new(HashMap::new()),
    });
    let next = AtomicU32::new(1);
    let mut ping = tokio::time::interval(PING);
    ping.tick().await;
    let idle = tokio::time::sleep(IDLE);
    tokio::pin!(idle);
    loop {
        tokio::select! {
            frame = frames.recv() => {
                let Some(frame) = frame else { return Ok(()) };
                sink.send(Message::binary(frame.encode())).await?;
            }
            msg = stream.next() => {
                idle.as_mut().reset(tokio::time::Instant::now() + IDLE);
                match msg {
                    None => return Ok(()),
                    Some(Err(e)) => return Err(e.into()),
                    Some(Ok(Message::Binary(bytes))) => {
                        let Some(frame) = Frame::decode(&bytes) else {
                            anyhow::bail!("a frame this version does not know");
                        };
                        match (frame, accept.as_ref()) {
                            (Frame::Open(id), Some(accept)) => {
                                let (here, there) = tokio::io::duplex(WINDOW as usize);
                                mux.attach(id, here);
                                if accept.send(there).await.is_err() {
                                    return Ok(());
                                }
                            }
                            (frame, _) => {
                                if !mux.take(frame) {
                                    anyhow::bail!("the other side broke the protocol");
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) => return Ok(()),
                    // Pings are answered by the library; any message counts as alive.
                    Some(Ok(_)) => {}
                }
            }
            conn = accept_next(&mut incoming) => {
                let id = next.fetch_add(1, Ordering::Relaxed);
                let _ = mux.out.send(Frame::Open(id));
                mux.attach(id, conn?);
            }
            _ = ping.tick() => {
                sink.send(Message::Ping(Vec::new().into())).await?;
            }
            _ = &mut idle => anyhow::bail!("the other side went silent"),
        }
    }
}

/// Connections the runtime side carries as streams.
pub(crate) trait Accept {
    fn accept(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<BoxConn>> + Send + '_>>;
}

pub(crate) trait Conn: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Conn for T {}
pub(crate) type BoxConn = Box<dyn Conn>;

async fn accept_next(incoming: &mut Option<&mut (dyn Accept + Send)>) -> std::io::Result<BoxConn> {
    match incoming {
        Some(a) => a.accept().await,
        None => std::future::pending().await,
    }
}

#[cfg(unix)]
impl Accept for tokio::net::UnixListener {
    fn accept(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<BoxConn>> + Send + '_>>
    {
        Box::pin(async move {
            let (s, _) = tokio::net::UnixListener::accept(self).await?;
            Ok(Box::new(s) as BoxConn)
        })
    }
}

/// The runtime side of a computer's dial: serve `ws` on the socket `path` until either ends.
/// The socket is made 0600 in a folder the caller checked; it goes when this returns.
#[cfg(unix)]
pub(crate) async fn carry<S>(ws: WebSocketStream<S>, path: &Path) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(path);
    let mut listener = tokio::net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    struct Gone<'a>(&'a Path);
    impl Drop for Gone<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
    let _gone = Gone(path);
    run(ws, Some(&mut listener), None).await
}

/// The answer to a WebSocket upgrade with `key` (its `Sec-WebSocket-Key`).
pub(crate) fn upgrade_answer(key: &str) -> String {
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    )
}

/// `sock` after the 101 answer, as the server end of a WebSocket.
pub(crate) async fn server<S>(sock: S) -> WebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    WebSocketStream::from_raw_socket(
        sock,
        tokio_tungstenite::tungstenite::protocol::Role::Server,
        Some(limits()),
    )
    .await
}

fn limits() -> tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
    tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_DATA + 16))
        .max_frame_size(Some(MAX_DATA + 16))
}

// ---------------------------------------------------------------------------------------------
// The computer's side.

/// What a computer keeps of the runtime it joined: `<store>/hub.json`, mode 0600.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Membership {
    /// The runtime's address, `https://…`.
    pub url: String,
    /// This computer's id there.
    pub computer: String,
    /// This computer's credential there: it opens only the dial.
    pub credential: String,
    /// The name of the hub token this computer gave that runtime, in its own `access.json`.
    pub token_name: String,
    /// That runtime removed this computer: its token here is revoked, nothing dials.
    #[serde(default)]
    pub removed: bool,
}

impl std::fmt::Display for Membership {
    /// Never the credential.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} as {}", self.url, self.computer)
    }
}

const FILE: &str = "hub.json";

fn file_in(store: &Path) -> PathBuf {
    store.join(FILE)
}

/// The runtime this computer joined, if any.
pub fn membership(store: &Path) -> Option<Membership> {
    let bytes = std::fs::read(file_in(store)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn keep(store: &Path, m: &Membership) -> anyhow::Result<()> {
    let path = file_in(store);
    let tmp = path.with_extension("json.tmp");
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(m)?)?;
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// The address checked: `https://`, or `http://` on this computer (tests and a local runtime).
pub fn checked_url(url: &str) -> anyhow::Result<reqwest::Url> {
    let url = url.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| anyhow::anyhow!("Type the whole address, starting with https://"))?;
    let local = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    anyhow::ensure!(
        parsed.scheme() == "https" || (local && parsed.scheme() == "http"),
        "The address must start with https://"
    );
    anyhow::ensure!(parsed.host_str().is_some(), "That address has no host");
    Ok(parsed)
}

/// Join the runtime at `url` with a `code` made there, as `name`: make a hub token for it here
/// ([`Tokens::create_hub`]: only the calls a hub makes, never an owner's), trade the code for
/// this computer's credential, and keep both. A computer that joined
/// another runtime leaves it first. The serving process starts dialing within 10 s.
pub async fn join(store: &Path, url: &str, code: &str, name: &str) -> anyhow::Result<Membership> {
    let parsed = checked_url(url)?;
    let url = parsed.as_str().trim_end_matches('/').to_string();
    let host = parsed.host_str().unwrap_or("").to_string();
    let tokens = Tokens::in_store(store);
    if let Some(old) = membership(store) {
        let _ = tokens.revoke(&old.token_name);
    }
    let token_name = format!("hub {host}");
    let _ = tokens.revoke(&token_name);
    let token = tokens.create_hub(&token_name)?;
    let answer = async {
        let res = reqwest::Client::new()
            .post(format!("{url}{JOIN_PATH}"))
            .json(&serde_json::json!({ "code": code.trim(), "name": name, "token": token }))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("{url} is not answering"))?;
        let status = res.status();
        let v: serde_json::Value = res.json().await.unwrap_or_default();
        if !status.is_success() {
            anyhow::bail!(
                "{}",
                v["error"].as_str().unwrap_or(
                    "That code did not work. Make a new one there: Settings › Computers."
                )
            );
        }
        match (v["computer"].as_str(), v["credential"].as_str()) {
            (Some(c), Some(k)) if !c.is_empty() && !k.is_empty() => {
                Ok((c.to_string(), k.to_string()))
            }
            _ => anyhow::bail!("{url} did not answer as ARK does"),
        }
    }
    .await;
    let (computer, credential) = match answer {
        Ok(v) => v,
        Err(e) => {
            let _ = tokens.revoke(&token_name);
            return Err(e);
        }
    };
    let m = Membership {
        url,
        computer,
        credential,
        token_name,
        removed: false,
    };
    keep(store, &m)?;
    Ok(m)
}

/// Leave the runtime this computer joined: its token here is revoked and nothing dials.
/// Whether it had joined one.
pub fn leave(store: &Path) -> anyhow::Result<bool> {
    let Some(m) = membership(store) else {
        return Ok(false);
    };
    Tokens::in_store(store).revoke(&m.token_name)?;
    std::fs::remove_file(file_in(store))?;
    Ok(true)
}

/// The runtime removed this computer: revoke its token here and stop dialing.
pub(crate) fn removed(store: &Path) -> anyhow::Result<()> {
    let Some(mut m) = membership(store) else {
        return Ok(());
    };
    Tokens::in_store(store).revoke(&m.token_name)?;
    m.removed = true;
    keep(store, &m)
}

/// Why a dial ended before it was carried.
#[derive(Debug)]
enum Refused {
    /// The runtime removed this computer.
    Removed,
    /// Anything else: try again later.
    Other(anyhow::Error),
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

async fn dial(m: &Membership) -> Result<WebSocketStream<Box<dyn Io>>, Refused> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let parsed = checked_url(&m.url).map_err(Refused::Other)?;
    let host = parsed.host_str().unwrap_or("").to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);
    let scheme = if parsed.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    let mut request = format!(
        "{scheme}://{}{PATH}",
        &m.url[m.url.find("://").unwrap() + 3..]
    )
    .into_client_request()
    .map_err(|e| Refused::Other(e.into()))?;
    let headers = request.headers_mut();
    headers.insert(
        "authorization",
        format!("Bearer {}", m.credential)
            .parse()
            .map_err(|_| Refused::Other(anyhow::anyhow!("a credential that is not text")))?,
    );
    headers.insert("ark-dial", VERSION.parse().expect("a header value"));
    let tcp = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::net::TcpStream::connect((host.as_str(), port)),
    )
    .await
    .map_err(|_| Refused::Other(anyhow::anyhow!("{} is not answering", m.url)))?
    .map_err(|_| Refused::Other(anyhow::anyhow!("{} is not answering", m.url)))?;
    let _ = tcp.set_nodelay(true);
    let io: Box<dyn Io> = if scheme == "wss" {
        let name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|e| Refused::Other(e.into()))?;
        let tls = tokio_rustls::TlsConnector::from(tls_config())
            .connect(name, tcp)
            .await
            .map_err(|e| Refused::Other(e.into()))?;
        Box::new(tls)
    } else {
        Box::new(tcp)
    };
    match tokio_tungstenite::client_async_with_config(request, io, Some(limits())).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => {
            let body = res
                .body()
                .as_ref()
                .map(|b| String::from_utf8_lossy(b).to_string())
                .unwrap_or_default();
            if res.status().as_u16() == 401 && body.contains("\"removed\"") {
                Err(Refused::Removed)
            } else {
                Err(Refused::Other(anyhow::anyhow!(
                    "{} answered {}",
                    m.url,
                    res.status()
                )))
            }
        }
        Err(e) => Err(Refused::Other(e.into())),
    }
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: std::sync::OnceLock<Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            Arc::new(
                rustls::ClientConfig::builder_with_provider(Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .with_safe_default_protocol_versions()
                .expect("TLS 1.2 and 1.3")
                .with_root_certificates(roots)
                .with_no_client_auth(),
            )
        })
        .clone()
}

/// How a computer's dial is, for its own window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DialState {
    None,
    Connecting,
    Ok,
    Removed,
}

/// Keep this computer dialed to the runtime it joined, for as long as the server runs: the
/// membership is read again every 10 s, so `join` and `leave` from another process take
/// effect. Each stream the runtime opens goes to `accept`, a connection into this server.
pub(crate) async fn member(
    store: PathBuf,
    accept: mpsc::Sender<tokio::io::DuplexStream>,
    state: Arc<Mutex<DialState>>,
) {
    let set = |s: DialState| *state.lock().unwrap() = s;
    let mut backoff = Duration::from_secs(1);
    loop {
        let Some(m) = membership(&store).filter(|m| !m.removed) else {
            set(if membership(&store).is_some() {
                DialState::Removed
            } else {
                DialState::None
            });
            backoff = Duration::from_secs(1);
            tokio::time::sleep(Duration::from_secs(10)).await;
            continue;
        };
        set(DialState::Connecting);
        match dial(&m).await {
            Ok(ws) => {
                set(DialState::Ok);
                backoff = Duration::from_secs(1);
                // The membership may change while dialed: a new join or a leave ends this one.
                let watch = async {
                    loop {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        if membership(&store).as_ref() != Some(&m) {
                            return;
                        }
                    }
                };
                tokio::select! {
                    ended = run(ws, None, Some(accept.clone())) => {
                        if let Err(e) = ended {
                            tracing::info!("dial to {m}: {e:#}");
                        }
                    }
                    _ = watch => {}
                }
                set(DialState::Connecting);
            }
            Err(Refused::Removed) => {
                if let Err(e) = removed(&store) {
                    tracing::warn!("dial to {m}: removed there, but {e:#}");
                }
                continue;
            }
            Err(Refused::Other(e)) => tracing::info!("dial to {m}: {e:#}"),
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

/// The person's agents on their other computers, through the runtime this computer joined
/// (ADR 0140). Without a membership there are none.
pub(crate) struct HubOthers {
    pub(crate) store: PathBuf,
}

impl HubOthers {
    async fn reach(&self, body: serde_json::Value) -> Result<serde_json::Value, String> {
        let m = membership(&self.store)
            .filter(|m| !m.removed)
            .ok_or("this computer has not joined a runtime")?;
        let res = reqwest::Client::new()
            .post(format!("{}{REACH_PATH}", m.url))
            .bearer_auth(&m.credential)
            .json(&body)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| format!("{} is not answering", m.url))?;
        let ok = res.status().is_success();
        let v: serde_json::Value = res.json().await.unwrap_or_default();
        match ok {
            true => Ok(v),
            false => Err(v["error"]
                .as_str()
                .unwrap_or("the runtime this computer joined refused it")
                .to_string()),
        }
    }
}

#[async_trait::async_trait]
impl ark_interact::ark_orchestrate::others::OtherAgents for HubOthers {
    async fn listed(
        &self,
        project: &str,
        from: &str,
        task: &str,
    ) -> Vec<ark_interact::ark_orchestrate::others::OtherAgent> {
        if membership(&self.store).is_none_or(|m| m.removed) {
            return Vec::new();
        }
        let body =
            serde_json::json!({ "op": "list", "project": project, "from": from, "task": task });
        let Ok(v) = self.reach(body).await else {
            return Vec::new();
        };
        v["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some(ark_interact::ark_orchestrate::others::OtherAgent {
                    name: a["name"].as_str()?.to_string(),
                    title: a["title"].as_str().unwrap_or("").to_string(),
                    place: a["place"].as_str()?.to_string(),
                })
            })
            .collect()
    }

    async fn start(&self, h: ark_interact::ark_orchestrate::others::Handoff) -> Result<(), String> {
        self.reach(serde_json::json!({
            "op": "start", "project": h.project, "stand_in": h.stand_in, "from": h.from,
            "task": h.task, "to": h.to.name, "place": h.to.place,
            "objective": h.objective, "context": h.context,
        }))
        .await
        .map(|_| ())
    }

    async fn message(
        &self,
        _: &str,
        _: &str,
        _: &str,
        to: &ark_interact::ark_orchestrate::others::OtherAgent,
        _: &str,
    ) -> Result<(), String> {
        Err(format!(
            "{} is on {}: to give it work, call agents.start",
            to.name, to.place
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_unknown_ones_are_refused() {
        for f in [
            Frame::Open(7),
            Frame::Data(7, b"hello".to_vec()),
            Frame::Close(u32::MAX),
            Frame::Credit(3, 65536),
        ] {
            assert_eq!(Frame::decode(&f.encode()), Some(f));
        }
        assert_eq!(Frame::decode(&[9, 0, 0, 0, 1]), None, "an unknown kind");
        assert_eq!(Frame::decode(&[DATA, 0, 0, 0, 1]), None, "empty data");
        let mut big = vec![DATA, 0, 0, 0, 1];
        big.extend(vec![0u8; MAX_DATA + 1]);
        assert_eq!(Frame::decode(&big), None, "data over the limit");
        assert_eq!(Frame::decode(&[OPEN, 0, 0]), None, "a short header");
    }

    /// A pair of connected WebSockets in memory: (runtime side, computer side).
    async fn pair() -> (
        WebSocketStream<tokio::io::DuplexStream>,
        WebSocketStream<tokio::io::DuplexStream>,
    ) {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let (a, b) = tokio::io::duplex(1 << 20);
        let a = WebSocketStream::from_raw_socket(a, Role::Server, None);
        let b = WebSocketStream::from_raw_socket(b, Role::Client, None);
        tokio::join!(a, b)
    }

    struct Chan(mpsc::Receiver<BoxConn>);
    impl Accept for Chan {
        fn accept(
            &mut self,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = std::io::Result<BoxConn>> + Send + '_>,
        > {
            Box::pin(async move {
                self.0
                    .recv()
                    .await
                    .ok_or_else(|| std::io::Error::other("closed"))
            })
        }
    }

    #[tokio::test]
    async fn a_slow_stream_does_not_stall_the_others() {
        let (hub, computer) = pair().await;
        let (open_tx, open_rx) = mpsc::channel::<BoxConn>(4);
        let (acc_tx, mut acc_rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let mut chan = Chan(open_rx);
            let _ = run(hub, Some(&mut chan), None).await;
        });
        tokio::spawn(async move {
            let _ = run(computer, None, Some(acc_tx)).await;
        });
        // Stream 1: the runtime sends far more than the window and the computer never reads.
        let (mut slow_here, slow_there) = tokio::io::duplex(1024);
        open_tx.send(Box::new(slow_there)).await.unwrap();
        let _slow_end = acc_rx.recv().await.unwrap();
        tokio::spawn(async move {
            let junk = vec![7u8; 4 * WINDOW as usize];
            let _ = slow_here.write_all(&junk).await;
        });
        // Stream 2 still carries both ways.
        let (mut fast_here, fast_there) = tokio::io::duplex(1024);
        open_tx.send(Box::new(fast_there)).await.unwrap();
        let mut fast_end = acc_rx.recv().await.unwrap();
        let echoed = tokio::time::timeout(Duration::from_secs(5), async {
            fast_here.write_all(b"ping").await.unwrap();
            let mut got = [0u8; 4];
            fast_end.read_exact(&mut got).await.unwrap();
            fast_end.write_all(b"pong").await.unwrap();
            fast_here.read_exact(&mut got).await.unwrap();
            got
        })
        .await
        .expect("the second stream is not stalled by the first");
        assert_eq!(&echoed, b"pong");
    }

    #[tokio::test]
    async fn a_closed_stream_ends_at_both_sides() {
        let (hub, computer) = pair().await;
        let (open_tx, open_rx) = mpsc::channel::<BoxConn>(4);
        let (acc_tx, mut acc_rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let mut chan = Chan(open_rx);
            let _ = run(hub, Some(&mut chan), None).await;
        });
        tokio::spawn(async move {
            let _ = run(computer, None, Some(acc_tx)).await;
        });
        let (mut here, there) = tokio::io::duplex(1024);
        open_tx.send(Box::new(there)).await.unwrap();
        let mut end = acc_rx.recv().await.unwrap();
        end.write_all(b"bye").await.unwrap();
        drop(end);
        let mut all = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), here.read_to_end(&mut all))
            .await
            .expect("the runtime side sees the end")
            .unwrap();
        assert_eq!(all, b"bye");
    }

    #[tokio::test]
    async fn a_peer_that_sends_past_its_credit_is_cut_off() {
        let (hub, mut computer) = pair().await;
        let (open_tx, open_rx) = mpsc::channel::<BoxConn>(4);
        let ended = tokio::spawn(async move {
            let mut chan = Chan(open_rx);
            run(hub, Some(&mut chan), None).await
        });
        // The runtime's end of the stream is never read: nothing is written through, so no
        // credit comes back.
        let (_never_read, there) = tokio::io::duplex(1024);
        open_tx.send(Box::new(there)).await.unwrap();
        let Some(Ok(Message::Binary(open))) = computer.next().await else {
            panic!("an OPEN first");
        };
        let Some(Frame::Open(id)) = Frame::decode(&open) else {
            panic!("an OPEN first");
        };
        for _ in 0..(WINDOW as usize / MAX_DATA + 2) {
            let frame = Frame::Data(id, vec![1u8; MAX_DATA]).encode();
            if computer.send(Message::binary(frame)).await.is_err() {
                break;
            }
        }
        let result = tokio::time::timeout(Duration::from_secs(5), ended)
            .await
            .expect("the runtime ends the connection")
            .unwrap();
        assert!(result.is_err(), "past the window is a broken protocol");
    }

    #[tokio::test(start_paused = true)]
    async fn silence_ends_the_connection() {
        let (hub, _computer) = pair().await;
        // The computer side never reads or answers: no pong ever comes back.
        let ended = tokio::time::timeout(IDLE * 2, run(hub, None, None)).await;
        assert!(
            matches!(ended, Ok(Err(_))),
            "a silent peer ends the connection within the idle limit"
        );
    }
}
