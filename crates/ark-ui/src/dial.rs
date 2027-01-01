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
//! most 64 KiB), CLOSE, CREDIT (u32 bytes). Each stream has 256 KiB of credit each way: a
//! sender waits at zero, the receiver gives credit back as it writes, so the reader never
//! waits on one stream and a slow stream cannot stall the others.
//!
//! Version 2 lets the computer open streams too (the runtime's ids are even, the computer's
//! odd). A computer always asks with `ark-dial: 1`; a runtime that speaks 2 says so in its 101
//! answer (`ark-dial: 2`), and only then does the computer open a stream. A version 1 runtime
//! or computer on the other end keeps today's behavior. The runtime serves a stream the
//! computer opens under the member scope of that dial's computer (`member_scope`), never as
//! an owner, and at most [`MEMBER_STREAMS`] at once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch, Notify};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use ark_interact::ark_sdk::prelude::ark_connect::Secrets;

use crate::access::Tokens;

/// What a computer sends in `ark-dial` (a version 1 runtime accepts only this).
pub const VERSION: &str = "1";
/// What a runtime that lets the computer open streams answers in `ark-dial` (ADR 0147).
pub const PROTOCOL: &str = "2";
/// The most streams a computer may have open at once inside its dial. The 33rd is closed.
pub const MEMBER_STREAMS: usize = 32;
/// Where a computer dials.
pub const PATH: &str = "/hub/v1/dial";
/// In the runtime's answer to a dial: [`AGAIN`] asks the computer to join again.
const JOIN_HEADER: &str = "ark-join";
const AGAIN: &str = "again";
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
/// How long the answer to the ping after a wake may take.
const PONG: Duration = Duration::from_secs(5);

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

/// Streams the peer opens: where each goes, how many may be open at once, and which ids the
/// peer may use (`Some(1)`: odd only). A stream past the limit is closed, not carried.
pub(crate) struct Serve {
    pub(crate) to: mpsc::Sender<tokio::io::DuplexStream>,
    pub(crate) most: usize,
    pub(crate) parity: Option<u32>,
}

/// What one side of a dial does with streams.
pub(crate) struct Ends<'a> {
    /// Connections this side carries to the peer, each as a stream it opens.
    pub(crate) carry: Option<&'a mut (dyn Accept + Send)>,
    /// The first id this side opens: ids go up by two, so the runtime's are even and the
    /// computer's odd.
    pub(crate) first: u32,
    pub(crate) serve: Option<Serve>,
    /// Changes when this computer woke: the other side is asked to answer soon.
    pub(crate) woken: Option<&'a mut watch::Receiver<u64>>,
}

/// Run one connection until it ends.
async fn run<S>(ws: WebSocketStream<S>, mut ends: Ends<'_>) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = ws.split();
    let (out, mut frames) = mpsc::unbounded_channel::<Frame>();
    let mux = Arc::new(Mux {
        out,
        streams: Mutex::new(HashMap::new()),
    });
    let next = AtomicU32::new(ends.first);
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
                        match (frame, ends.serve.as_ref()) {
                            (Frame::Open(id), Some(serve)) => {
                                if serve.parity.is_some_and(|p| id % 2 != p) {
                                    anyhow::bail!("the other side opened a stream with an id that is not its own");
                                }
                                let (used, theirs) = {
                                    let streams = mux.streams.lock().unwrap();
                                    let theirs = streams
                                        .keys()
                                        .filter(|k| serve.parity.is_none_or(|p| *k % 2 == p))
                                        .count();
                                    (streams.contains_key(&id), theirs)
                                };
                                if used {
                                    anyhow::bail!("the other side opened a stream twice");
                                }
                                if theirs >= serve.most {
                                    let _ = mux.out.send(Frame::Close(id));
                                    continue;
                                }
                                let (here, there) = tokio::io::duplex(WINDOW as usize);
                                mux.attach(id, here);
                                if serve.to.send(there).await.is_err() {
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
            conn = accept_next(&mut ends.carry) => {
                let id = next.fetch_add(2, Ordering::Relaxed);
                let _ = mux.out.send(Frame::Open(id));
                mux.attach(id, conn?);
            }
            _ = ping.tick() => {
                sink.send(Message::Ping(Vec::new().into())).await?;
            }
            _ = woke(&mut ends.woken) => {
                sink.send(Message::Ping(Vec::new().into())).await?;
                idle.as_mut().reset(tokio::time::Instant::now() + PONG);
            }
            _ = &mut idle => anyhow::bail!("the other side went silent"),
        }
    }
}

async fn woke(woken: &mut Option<&mut watch::Receiver<u64>>) {
    if let Some(w) = woken {
        if w.changed().await.is_ok() {
            return;
        }
    }
    std::future::pending().await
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
/// The socket is made 0600 in a folder the caller checked; it goes when this returns. Streams
/// the computer opens go to `opened`.
#[cfg(unix)]
pub(crate) async fn carry<S>(
    ws: WebSocketStream<S>,
    path: &Path,
    opened: mpsc::Sender<tokio::io::DuplexStream>,
) -> anyhow::Result<()>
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
    run(
        ws,
        Ends {
            carry: Some(&mut listener),
            first: 2,
            serve: Some(Serve {
                to: opened,
                most: MEMBER_STREAMS,
                parity: Some(1),
            }),
            woken: None,
        },
    )
    .await
}

/// The answer to a WebSocket upgrade with `key` (its `Sec-WebSocket-Key`): it says this
/// runtime lets the computer open streams, and with `again` that it should join again
/// ([`Membership::join_again`]).
pub(crate) fn upgrade_answer(key: &str, again: bool) -> String {
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    let again = match again {
        true => format!("{JOIN_HEADER}: {AGAIN}\r\n"),
        false => String::new(),
    };
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nark-dial: {PROTOCOL}\r\n{again}\r\n"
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

/// What a computer keeps of the runtime it joined: `<store>/hub.json`, mode 0600, and the
/// credential in the app's secrets (the Keychain on a Mac, `FileSecrets` on a server).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Membership {
    /// The runtime's address, `https://…`.
    pub url: String,
    /// This computer's id there.
    pub computer: String,
    /// This computer's credential there: it opens only the dial. Never written to `hub.json`
    /// (a local agent with a shell could read it there); [`membership`] reads it from the
    /// secrets, and an older `hub.json` that holds one is moved there on the first read.
    #[serde(default, skip_serializing)]
    pub credential: String,
    /// The name of the hub token this computer gave that runtime, in its own `access.json`.
    pub token_name: String,
    /// That runtime removed this computer: its token here is revoked, nothing dials.
    #[serde(default)]
    pub removed: bool,
    /// That runtime does not know whose this computer is (it joined before a code named an
    /// account, ADR 0149). An app where the person is signed in joins again with a code for
    /// them: this computer keeps its place there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub join_again: bool,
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

/// The secret's name for the credential of the computer `id`.
fn secret_name(id: &str) -> String {
    format!("dial:{id}")
}

/// The runtime this computer joined, if any, without its credential: enough to show it, to
/// leave it, or to know whether to dial.
pub fn joined(store: &Path) -> Option<Membership> {
    let bytes = std::fs::read(file_in(store)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The runtime this computer joined, if any, with its credential from `secrets`. A credential
/// an older version kept in `hub.json` moves into `secrets` now and leaves the file.
pub fn membership(store: &Path, secrets: &dyn Secrets) -> Option<Membership> {
    let mut m = joined(store)?;
    if m.credential.is_empty() {
        m.credential = secrets
            .get(&secret_name(&m.computer))
            .ok()
            .flatten()
            .unwrap_or_default();
    } else if secrets
        .set(&secret_name(&m.computer), &m.credential)
        .is_ok()
    {
        if let Err(e) = keep(store, &m) {
            tracing::warn!("hub.json still holds its credential: {e:#}");
        }
    }
    Some(m)
}

/// Whether two reads of `hub.json` are the same membership (the credential is not in it).
fn same_membership(a: &Membership, b: &Membership) -> bool {
    (&a.url, &a.computer, &a.token_name, a.removed)
        == (&b.url, &b.computer, &b.token_name, b.removed)
}

/// Keep whether the runtime of `m` asked this computer to join again, unless it joined another
/// way since.
fn note_join_again(store: &Path, m: &Membership, join_again: bool) {
    let Some(now) = joined(store).filter(|now| same_membership(now, m)) else {
        return;
    };
    if now.join_again != join_again {
        let now = Membership { join_again, ..now };
        if let Err(e) = keep(store, &now) {
            tracing::warn!("dial to {m}: {e:#}");
        }
    }
}

/// What the person calls the runtime this computer joined.
pub(crate) fn team_name(m: &Membership) -> String {
    let host = reqwest::Url::parse(&m.url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| m.url.clone());
    match ark_cloud(&m.url) {
        true => "ARK Cloud".to_string(),
        false => host,
    }
}

/// Whether `url` is ARK Cloud, whose runtimes each belong to one account.
pub(crate) fn ark_cloud(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str()
                .is_some_and(|h| h == "aiark.dev" || h.ends_with(".aiark.dev"))
    })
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
/// this computer's credential, and keep both: the credential in `secrets`, the rest in
/// `hub.json`. One that joined this runtime before shows the credential it has there, and keeps
/// its place when the code is for the same person; one that joined another runtime leaves it.
/// When the join fails, what it had joined stays. The serving process starts dialing within a
/// few seconds.
pub async fn join(
    store: &Path,
    secrets: &dyn Secrets,
    url: &str,
    code: &str,
    name: &str,
) -> anyhow::Result<Membership> {
    let parsed = checked_url(url)?;
    let url = parsed.as_str().trim_end_matches('/').to_string();
    let host = parsed.host_str().unwrap_or("").to_string();
    let tokens = Tokens::in_store(store);
    let before = membership(store, secrets);
    let was = before.as_ref().filter(|m| m.url == url);
    let was = was.map_or("", |m| m.credential.as_str());
    // The token of the place it has works until the new one is kept.
    let mut token_name = format!("hub {host}");
    if before.as_ref().is_some_and(|m| m.token_name == token_name) {
        token_name.push_str(" 2");
    }
    let _ = tokens.revoke(&token_name);
    let token = tokens.create_hub(&token_name)?;
    let answer = async {
        let res = ark_os::http::client()
            .post(format!("{url}{JOIN_PATH}"))
            .json(&serde_json::json!({ "code": code.trim(), "name": name, "token": token, "was": was }))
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
        join_again: false,
    };
    let secret = secret_name(&m.computer);
    let kept = secrets.set(&secret, &m.credential);
    if let Err(e) = kept.map_err(Into::into).and_then(|()| keep(store, &m)) {
        // The place it had goes on with the credential it had there.
        let _ = match before.filter(|old| old.computer == m.computer) {
            Some(old) => secrets.set(&secret, &old.credential),
            None => secrets.delete(&secret),
        };
        let _ = tokens.revoke(&m.token_name);
        return Err(e);
    }
    if let Some(old) = before {
        let _ = tokens.revoke(&old.token_name);
        if old.computer != m.computer {
            let _ = secrets.delete(&secret_name(&old.computer));
        }
    }
    Ok(m)
}

/// Leave the runtime this computer joined: its token here is revoked and nothing dials.
/// Whether it had joined one.
pub fn leave(store: &Path, secrets: &dyn Secrets) -> anyhow::Result<bool> {
    let Some(m) = joined(store) else {
        return Ok(false);
    };
    Tokens::in_store(store).revoke(&m.token_name)?;
    if let Err(e) = secrets.delete(&secret_name(&m.computer)) {
        tracing::warn!("the credential for {m} could not be deleted: {e:#}");
    }
    std::fs::remove_file(file_in(store))?;
    Ok(true)
}

/// The runtime removed this computer: revoke its token here and stop dialing.
pub(crate) fn removed(store: &Path, secrets: &dyn Secrets) -> anyhow::Result<()> {
    let Some(mut m) = joined(store) else {
        return Ok(());
    };
    Tokens::in_store(store).revoke(&m.token_name)?;
    if let Err(e) = secrets.delete(&secret_name(&m.computer)) {
        tracing::warn!("the credential for {m} could not be deleted: {e:#}");
    }
    m.credential.clear();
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

/// What the runtime's 101 answer says beside yes.
struct Said {
    /// This computer may open streams.
    opens: bool,
    /// [`Membership::join_again`].
    join_again: bool,
}

impl Said {
    fn of(res: &tokio_tungstenite::tungstenite::handshake::client::Response) -> Self {
        let is = |header: &str, value: &str| {
            let said = res.headers().get(header).and_then(|v| v.to_str().ok());
            said.is_some_and(|v| v.trim() == value)
        };
        Said {
            opens: is("ark-dial", PROTOCOL),
            join_again: is(JOIN_HEADER, AGAIN),
        }
    }
}

/// The dial, and what the runtime said with it.
async fn dial(m: &Membership) -> Result<(WebSocketStream<Box<dyn Io>>, Said), Refused> {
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
    if m.credential.is_empty() {
        return Err(Refused::Other(anyhow::anyhow!(
            "this computer's credential for {} is missing",
            m.url
        )));
    }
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
        Ok((ws, res)) => Ok((ws, Said::of(&res))),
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

/// The longest a computer waits before it dials again.
const REDIAL: Duration = Duration::from_secs(15);
/// The wait after a dial that did not work, `after` the one before: doubling, never more than
/// [`REDIAL`].
fn longer(after: Duration) -> Duration {
    (after * 2).min(REDIAL)
}

/// How often the membership is read again: a join or a leave from another process, or this
/// window's own sign-in, takes effect within this.
const WATCH_MEMBERSHIP: Duration = Duration::from_secs(2);

/// Run `start` once, as soon as this computer has joined a runtime: now if it has, else when a
/// join (this window's own sign-in, or a command) writes `hub.json`. `every` is how often it
/// looks. Ends after `start`.
pub(crate) async fn once_joined<F, Fut>(store: PathBuf, every: Duration, start: F)
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    while !joined(&store).is_some_and(|m| !m.removed) {
        tokio::time::sleep(every).await;
    }
    start().await;
}

/// What the window does with the runtime this computer joined (ADR 0147): its agents become a
/// place beside this computer's own.
pub(crate) trait Team: Send + Sync {
    /// The dial reached a runtime that lets this computer open streams: it answers at the Unix
    /// socket `socket`, called `name`.
    fn up(&self, name: &str, socket: &Path);
    /// This computer left that runtime or was removed from it: forget its agents here.
    fn gone(&self);
}

/// Where this computer's connections to the runtime it joined are listened for: a socket of
/// this user's, in a short path.
#[cfg(unix)]
fn hub_socket(m: &Membership) -> std::io::Result<PathBuf> {
    let dir = crate::computers::short_dir();
    ark_reach::private_dir(&dir)?;
    let dir = dir.join("hub");
    ark_reach::private_dir(&dir)?;
    Ok(dir.join(format!("{}.sock", m.computer)))
}

/// Listen at the socket for `m`: a connection to it is a stream this computer opens.
#[cfg(unix)]
fn hub_listener(m: &Membership) -> anyhow::Result<(tokio::net::UnixListener, PathBuf)> {
    use std::os::unix::fs::PermissionsExt;
    let path = hub_socket(m)?;
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok((listener, path))
}

/// Keep this computer dialed to the runtime it joined, for as long as the server runs: the
/// membership is read again every 2 s, so `join` and `leave` take effect without a restart.
/// Each stream the runtime opens goes to `accept`, a connection into this server. When the
/// runtime lets this computer open streams too, `team` is told where they are made.
pub(crate) async fn member(
    store: PathBuf,
    secrets: Arc<dyn Secrets>,
    accept: mpsc::Sender<tokio::io::DuplexStream>,
    team: Arc<dyn Team>,
    mut woken: watch::Receiver<u64>,
) {
    let mut backoff = Duration::from_secs(1);
    let mut in_team = false;
    // Whether this run dialed since the membership last ended: what the runtime opened here
    // closes when it ends, also when no team was made.
    let mut dialed = false;
    // Which membership the team place was made for, and whether stale mirrors were looked for.
    let mut up_for: Option<(String, String)> = None;
    let mut looked = false;
    loop {
        let Some(m) = membership(&store, secrets.as_ref()).filter(|m| !m.removed) else {
            // Left or removed: the team goes. Also on the first look, for mirrors an earlier run
            // left when it was left while this one was closed.
            if std::mem::take(&mut in_team)
                | std::mem::take(&mut dialed)
                | !std::mem::replace(&mut looked, true)
            {
                team.gone();
            }
            up_for = None;
            backoff = Duration::from_secs(1);
            tokio::time::sleep(WATCH_MEMBERSHIP).await;
            continue;
        };
        // A join to another runtime: the old one's team goes before the new one's comes.
        let this = (m.url.clone(), m.computer.clone());
        looked = true;
        if in_team && up_for.as_ref() != Some(&this) {
            team.gone();
            in_team = false;
            up_for = None;
        }
        match dial(&m).await {
            Ok((ws, said)) => {
                let opens = said.opens;
                note_join_again(&store, &m, said.join_again);
                dialed = true;
                backoff = Duration::from_secs(1);
                #[cfg(unix)]
                let mut listener = match opens {
                    true => match hub_listener(&m) {
                        Ok((listener, path)) => {
                            team.up(&team_name(&m), &path);
                            in_team = true;
                            up_for = Some(this.clone());
                            Some((listener, path))
                        }
                        Err(e) => {
                            tracing::warn!("dial to {m}: no socket for the team: {e:#}");
                            None
                        }
                    },
                    false => None,
                };
                #[cfg(not(unix))]
                let _ = opens;
                // The membership may change while dialed: a new join or a leave ends this one.
                let watch = async {
                    loop {
                        tokio::time::sleep(WATCH_MEMBERSHIP).await;
                        if !joined(&store).is_some_and(|j| same_membership(&j, &m)) {
                            return;
                        }
                    }
                };
                #[cfg(unix)]
                let carry = listener
                    .as_mut()
                    .map(|(l, _)| l as &mut (dyn Accept + Send));
                #[cfg(not(unix))]
                let carry = None;
                let ends = Ends {
                    carry,
                    first: 1,
                    serve: Some(Serve {
                        to: accept.clone(),
                        most: usize::MAX,
                        parity: None,
                    }),
                    woken: Some(&mut woken),
                };
                tokio::select! {
                    ended = run(ws, ends) => {
                        if let Err(e) = ended {
                            tracing::info!("dial to {m}: {e:#}");
                        }
                    }
                    _ = watch => {}
                }
                #[cfg(unix)]
                if let Some((_, path)) = listener {
                    let _ = std::fs::remove_file(path);
                }
            }
            // A join since then gave this computer another credential: that one is asked.
            Err(Refused::Removed) if !joined(&store).is_some_and(|j| same_membership(&j, &m)) => {}
            Err(Refused::Removed) => {
                if let Err(e) = removed(&store, secrets.as_ref()) {
                    tracing::warn!("dial to {m}: removed there, but {e:#}");
                }
                continue;
            }
            Err(Refused::Other(e)) => tracing::info!("dial to {m}: {e:#}"),
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => backoff = longer(backoff),
            Ok(()) = woken.changed() => backoff = Duration::from_secs(1),
        }
    }
}

/// The person's agents on their other computers, through the runtime this computer joined
/// (ADR 0140). Without a membership there are none.
pub(crate) struct HubOthers {
    pub(crate) store: PathBuf,
    pub(crate) secrets: Arc<dyn Secrets>,
}

impl HubOthers {
    async fn reach(&self, body: serde_json::Value) -> Result<serde_json::Value, String> {
        let m = membership(&self.store, self.secrets.as_ref())
            .filter(|m| !m.removed)
            .ok_or("this computer has not joined a runtime")?;
        let res = ark_os::http::client()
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
        if joined(&self.store).is_none_or(|m| m.removed) {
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
            "objective": h.objective, "context": h.context, "mode": h.mode,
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

    /// The runtime side with nothing opened by the computer: version 1's behavior.
    fn hub_only(chan: &mut Chan) -> Ends<'_> {
        Ends {
            woken: None,
            carry: Some(chan),
            first: 2,
            serve: None,
        }
    }

    /// The computer side of version 1: it only serves what the runtime opens.
    fn computer_serving(to: mpsc::Sender<tokio::io::DuplexStream>) -> Ends<'static> {
        Ends {
            woken: None,
            carry: None,
            first: 1,
            serve: Some(Serve {
                to,
                most: usize::MAX,
                parity: None,
            }),
        }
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
            let _ = run(hub, hub_only(&mut chan)).await;
        });
        tokio::spawn(async move {
            let _ = run(computer, computer_serving(acc_tx)).await;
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
            let _ = run(hub, hub_only(&mut chan)).await;
        });
        tokio::spawn(async move {
            let _ = run(computer, computer_serving(acc_tx)).await;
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
            run(hub, hub_only(&mut chan)).await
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
        let ended = tokio::time::timeout(
            IDLE * 2,
            run(
                hub,
                Ends {
                    woken: None,
                    carry: None,
                    first: 2,
                    serve: None,
                },
            ),
        )
        .await;
        assert!(
            matches!(ended, Ok(Err(_))),
            "a silent peer ends the connection within the idle limit"
        );
    }

    /// The runtime side of version 2: it serves what the computer opens.
    fn hub_serving(
        chan: &mut Chan,
        to: mpsc::Sender<tokio::io::DuplexStream>,
        most: usize,
    ) -> Ends<'_> {
        Ends {
            woken: None,
            carry: Some(chan),
            first: 2,
            serve: Some(Serve {
                to,
                most,
                parity: Some(1),
            }),
        }
    }

    /// The computer side of version 2: it also opens streams (odd ids).
    fn computer_opening(chan: &mut Chan, to: mpsc::Sender<tokio::io::DuplexStream>) -> Ends<'_> {
        Ends {
            woken: None,
            carry: Some(chan),
            first: 1,
            serve: Some(Serve {
                to,
                most: usize::MAX,
                parity: None,
            }),
        }
    }

    /// A7: a computer opens streams, the runtime serves them (and the runtime still opens its
    /// own, even ids), and the 33rd one open at once is closed.
    #[tokio::test]
    async fn a_computer_opens_streams_the_runtime_serves_and_the_33rd_is_refused() {
        let (hub, computer) = pair().await;
        let (hub_open_tx, hub_open_rx) = mpsc::channel::<BoxConn>(4);
        let (member_tx, mut member_rx) = mpsc::channel(64);
        let (computer_open_tx, computer_open_rx) = mpsc::channel::<BoxConn>(64);
        let (acc_tx, mut acc_rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let mut chan = Chan(hub_open_rx);
            let _ = run(hub, hub_serving(&mut chan, member_tx, MEMBER_STREAMS)).await;
        });
        tokio::spawn(async move {
            let mut chan = Chan(computer_open_rx);
            let _ = run(computer, computer_opening(&mut chan, acc_tx)).await;
        });
        // Thirty-two streams the computer opens: all served, each carries both ways.
        let mut ends = Vec::new();
        for i in 0..MEMBER_STREAMS {
            let (mut here, there) = tokio::io::duplex(1024);
            computer_open_tx.send(Box::new(there)).await.unwrap();
            let mut served = tokio::time::timeout(Duration::from_secs(5), member_rx.recv())
                .await
                .expect("served")
                .unwrap();
            here.write_all(b"ask").await.unwrap();
            let mut got = [0u8; 3];
            served.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"ask", "stream {i}");
            served.write_all(b"yes").await.unwrap();
            here.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"yes", "stream {i}");
            ends.push((here, served));
        }
        // The 33rd is closed: the computer's end sees the end, the runtime serves nothing.
        let (mut extra, there) = tokio::io::duplex(1024);
        computer_open_tx.send(Box::new(there)).await.unwrap();
        let mut all = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), extra.read_to_end(&mut all))
            .await
            .expect("the 33rd is closed")
            .unwrap();
        assert!(all.is_empty());
        assert!(
            tokio::time::timeout(Duration::from_millis(300), member_rx.recv())
                .await
                .is_err(),
            "the runtime served nothing for it"
        );
        // One ends: the next is served again.
        drop(ends.pop());
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (_again, there) = tokio::io::duplex(1024);
        computer_open_tx.send(Box::new(there)).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(5), member_rx.recv())
                .await
                .expect("served after one ended")
                .is_some()
        );
        // The runtime opens its own as before.
        let (mut mine, there) = tokio::io::duplex(1024);
        hub_open_tx.send(Box::new(there)).await.unwrap();
        let mut theirs = acc_rx.recv().await.unwrap();
        mine.write_all(b"hi").await.unwrap();
        let mut got = [0u8; 2];
        theirs.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hi");
    }

    /// The computer's ids are odd; an even one, or one used twice, ends the connection.
    #[tokio::test]
    async fn a_computer_that_opens_the_runtimes_ids_or_one_twice_is_cut_off() {
        for ids in [vec![2u32], vec![1, 1]] {
            let (hub, mut computer) = pair().await;
            let (member_tx, _member_rx) = mpsc::channel(8);
            let (_open_tx, open_rx) = mpsc::channel::<BoxConn>(1);
            let ended = tokio::spawn(async move {
                let mut chan = Chan(open_rx);
                run(hub, hub_serving(&mut chan, member_tx, MEMBER_STREAMS)).await
            });
            for id in &ids {
                computer
                    .send(Message::binary(Frame::Open(*id).encode()))
                    .await
                    .unwrap();
            }
            let result = tokio::time::timeout(Duration::from_secs(5), ended)
                .await
                .expect("the runtime ends the connection")
                .unwrap();
            assert!(result.is_err(), "{ids:?}");
        }
    }

    /// A version 1 computer never opens a stream: a runtime that only serves what the computer
    /// opens, and a computer that does not, still carry the runtime's own.
    #[test]
    fn the_runtime_answers_two_and_the_computer_reads_it() {
        let answer = upgrade_answer("dGhlIHNhbXBsZSBub25jZQ==", false);
        assert!(!answer.contains(JOIN_HEADER), "{answer}");
        assert!(answer.contains("\r\nark-dial: 2\r\n"), "{answer}");
        let response = |value: Option<&str>| {
            let mut b = tokio_tungstenite::tungstenite::http::Response::builder().status(101);
            if let Some(v) = value {
                b = b.header("ark-dial", v);
            }
            b.body(None).unwrap()
        };
        assert!(Said::of(&response(Some("2"))).opens);
        assert!(!Said::of(&response(Some("1"))).opens);
        assert!(
            !Said::of(&response(None)).opens,
            "a version 1 runtime says nothing"
        );
        assert_eq!(VERSION, "1", "a computer asks as version 1 always");
    }

    /// A9: the wait before dialing again doubles and never passes 15 s.
    #[test]
    fn the_wait_before_a_redial_stops_growing_at_fifteen_seconds() {
        let mut wait = Duration::from_secs(1);
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.push(wait.as_secs());
            wait = longer(wait);
        }
        assert_eq!(seen, [1, 2, 4, 8, 15, 15, 15, 15]);
    }

    struct Seen {
        ups: Mutex<Vec<(String, PathBuf)>>,
        gone: std::sync::atomic::AtomicUsize,
        log: Mutex<Vec<&'static str>>,
    }

    impl Team for Seen {
        fn up(&self, name: &str, socket: &Path) {
            self.ups
                .lock()
                .unwrap()
                .push((name.to_string(), socket.to_path_buf()));
            self.log.lock().unwrap().push("up");
        }
        fn gone(&self) {
            self.log.lock().unwrap().push("gone");
            self.gone.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A runtime on `127.0.0.1` that answers a dial as version `two` or 1, and records the
    /// frames the computer sends. Its address, the frames, and how many dials it accepted.
    #[allow(clippy::result_large_err)]
    async fn fake_runtime(
        two: bool,
    ) -> (
        String,
        mpsc::Receiver<Frame>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel(8);
        let dials = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = dials.clone();
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let tx = tx.clone();
                let counted = counted.clone();
                tokio::spawn(async move {
                    let ws = tokio_tungstenite::accept_hdr_async(
                        tcp,
                        |req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                         mut res: tokio_tungstenite::tungstenite::handshake::server::Response| {
                            assert_eq!(
                                req.headers().get("ark-dial").and_then(|v| v.to_str().ok()),
                                Some("1"),
                                "a computer always asks as version 1"
                            );
                            if two {
                                res.headers_mut().insert("ark-dial", "2".parse().unwrap());
                            }
                            Ok(res)
                        },
                    )
                    .await;
                    let Ok(mut ws) = ws else { return };
                    counted.fetch_add(1, Ordering::SeqCst);
                    while let Some(Ok(Message::Binary(bytes))) = ws.next().await {
                        if let Some(frame) = Frame::decode(&bytes) {
                            let _ = tx.send(frame).await;
                        }
                    }
                });
            }
        });
        (url, rx, dials)
    }

    /// Keep a membership of the runtime at `url` in a store and its credential in secrets.
    fn joined_to(url: &str) -> (tempfile::TempDir, Arc<dyn Secrets>, String) {
        use ark_interact::ark_sdk::prelude::ark_connect::MemorySecrets;
        let dir = tempfile::tempdir().unwrap();
        let id = format!("c{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let m = Membership {
            url: url.to_string(),
            computer: id.clone(),
            credential: "kept-elsewhere".into(),
            token_name: "hub test".into(),
            removed: false,
            join_again: false,
        };
        let secrets: Arc<dyn Secrets> = Arc::new(MemorySecrets::default());
        secrets.set(&secret_name(&id), "kept-elsewhere").unwrap();
        keep(dir.path(), &m).unwrap();
        (dir, secrets, id)
    }

    /// A8: a computer opens streams only after the runtime said 2. A version 1 runtime says
    /// nothing, and the computer dials, stays connected and opens none; a version 2 runtime
    /// gets the computer's streams, with odd ids, and is told where they are made.
    #[tokio::test]
    async fn a_computer_opens_streams_only_when_the_runtime_answers_two() {
        for two in [false, true] {
            let (url, mut frames, dials) = fake_runtime(two).await;
            let (dir, secrets, _) = joined_to(&url);
            let team = Arc::new(Seen {
                ups: Mutex::new(Vec::new()),
                gone: Default::default(),
                log: Mutex::new(Vec::new()),
            });
            let (accept_tx, _accept_rx) = mpsc::channel(4);
            let task = tokio::spawn(member(
                dir.path().to_path_buf(),
                secrets,
                accept_tx,
                team.clone(),
                watch::Sender::new(0).subscribe(),
            ));
            for _ in 0..50 {
                if dials.load(Ordering::SeqCst) > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(dials.load(Ordering::SeqCst), 1, "two={two}: it dials once");
            tokio::time::sleep(Duration::from_millis(300)).await;
            if !two {
                assert!(
                    team.ups.lock().unwrap().is_empty(),
                    "no place for a version 1 runtime"
                );
                assert!(
                    tokio::time::timeout(Duration::from_millis(300), frames.recv())
                        .await
                        .is_err(),
                    "and no stream opened"
                );
            } else {
                let socket = team.ups.lock().unwrap().first().expect("a place").1.clone();
                let _conn = tokio::net::UnixStream::connect(&socket).await.unwrap();
                let Some(Frame::Open(id)) =
                    tokio::time::timeout(Duration::from_secs(5), frames.recv())
                        .await
                        .expect("an OPEN")
                else {
                    panic!("an OPEN first");
                };
                assert_eq!(id % 2, 1, "the computer's ids are odd");
            }
            task.abort();
        }
    }

    /// S7: a join after start is seen, and `start` runs once, without a restart.
    #[tokio::test]
    async fn a_join_after_start_starts_the_dial_without_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = started.clone();
        let task = tokio::spawn(once_joined(
            dir.path().to_path_buf(),
            Duration::from_millis(30),
            move || async move {
                counted.fetch_add(1, Ordering::SeqCst);
            },
        ));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(started.load(Ordering::SeqCst), 0, "nothing joined yet");
        let (url, _) = ("http://127.0.0.1:1".to_string(), ());
        let m = Membership {
            url,
            computer: "c000000000000".into(),
            credential: String::new(),
            token_name: "hub x".into(),
            removed: false,
            join_again: false,
        };
        keep(dir.path(), &m).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("it starts once a membership appears")
            .unwrap();
        assert_eq!(started.load(Ordering::SeqCst), 1);
    }

    /// Leaving, being removed, or joining another runtime clears the old team before anything
    /// new comes; leaving while this process was closed is found at the first look.
    #[tokio::test]
    async fn a_join_to_another_runtime_or_a_leave_clears_the_old_team() {
        let (first, _frames1, _) = fake_runtime(true).await;
        let (second, _frames2, _) = fake_runtime(true).await;
        let (dir, secrets, _) = joined_to(&first);
        let team = Arc::new(Seen {
            ups: Mutex::new(Vec::new()),
            gone: Default::default(),
            log: Mutex::new(Vec::new()),
        });
        let (accept_tx, _accept_rx) = mpsc::channel(4);
        let task = tokio::spawn(member(
            dir.path().to_path_buf(),
            secrets.clone(),
            accept_tx,
            team.clone(),
            watch::Sender::new(0).subscribe(),
        ));
        let waits = async |log: &[&'static str]| {
            for _ in 0..100 {
                if team.log.lock().unwrap().as_slice() == log {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("{:?}, wanted {log:?}", team.log.lock().unwrap());
        };
        waits(&["up"]).await;
        // A join to another runtime: its credential is kept, hub.json names it.
        let other = Membership {
            url: second,
            computer: "c0000000000b0".into(),
            credential: "other".into(),
            token_name: "hub other".into(),
            removed: false,
            join_again: false,
        };
        secrets.set(&secret_name(&other.computer), "other").unwrap();
        keep(dir.path(), &other).unwrap();
        waits(&["up", "gone", "up"]).await;
        // Then a leave: the team goes again.
        leave(dir.path(), secrets.as_ref()).unwrap();
        waits(&["up", "gone", "up", "gone"]).await;
        task.abort();

        // A leave while the process was closed: the first look finds nothing joined.
        let dir = tempfile::tempdir().unwrap();
        let team = Arc::new(Seen {
            ups: Mutex::new(Vec::new()),
            gone: Default::default(),
            log: Mutex::new(Vec::new()),
        });
        let (accept_tx, _accept_rx) = mpsc::channel(4);
        let task = tokio::spawn(member(
            dir.path().to_path_buf(),
            secrets,
            accept_tx,
            team.clone(),
            watch::Sender::new(0).subscribe(),
        ));
        for _ in 0..50 {
            if !team.log.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(team.log.lock().unwrap().as_slice(), ["gone"]);
        task.abort();
    }
}
