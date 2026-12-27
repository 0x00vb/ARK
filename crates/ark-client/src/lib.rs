//! Transport client for a served ARK runtime.
//!
//! This crate depends on wire and transport libraries, never on ARK interaction or UI code.

use futures::StreamExt;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::mpsc;

/// A stable error returned by the versioned client protocol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtocolError {
    pub status: u16,
    pub code: String,
    pub display: String,
    pub retry_after_seconds: Option<u64>,
    /// Set only by this crate, for an answer that was not the protocol's error envelope. The
    /// `code` is the far runtime's word and says nothing about that.
    transport: bool,
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.display)
    }
}

impl std::error::Error for ProtocolError {}

/// The `code` of a [`ProtocolError`] made from an answer that was not the protocol's own error.
const HTTP_ERROR: &str = "http_error";

impl ProtocolError {
    /// The answer was not the protocol's error envelope (a proxy, an older runtime): about the
    /// way there, not what the runtime decided. A runtime's own error is never this, whatever
    /// code it carries.
    pub fn is_transport(&self) -> bool {
        self.transport
    }
}

/// Why a call or a stream did not get an answer from the runtime at `addr`, or what the runtime
/// said in words the caller must tell apart. The words are the ones people read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Failure {
    /// The connection did not open or broke.
    Unreachable { addr: String, cause: String },
    /// The runtime answered 401: it does not take this token.
    TokenRefused { addr: String },
    /// The runtime answered with a status that is not success.
    Status { addr: String, status: u16 },
    /// The event stream closed before it began.
    StreamClosed { addr: String },
    /// The runtime has no such method: it is an older version. Holds its words.
    UnknownMethod(String),
    /// The runtime refused because this program is one ARK started. Holds its words.
    FromInside(String),
}

impl Failure {
    /// A failure on the way there, worth another try. The runtime's own answers are not.
    pub fn retryable(&self) -> bool {
        match self {
            Failure::Unreachable { .. } => true,
            Failure::Status { status, .. } => (500..600).contains(status),
            _ => false,
        }
    }

    /// The words of a runtime's own error, which only this boundary reads. A runtime that
    /// called another one relays that client's words in its own error: they are read back into
    /// the kind they were made from.
    fn said(text: String) -> anyhow::Error {
        if text.starts_with("unknown method `") {
            Failure::UnknownMethod(text).into()
        } else if text.contains("cannot drive ARK") {
            Failure::FromInside(text).into()
        } else if let Some(relayed) = Failure::relayed(&text) {
            relayed.into()
        } else {
            anyhow::anyhow!(text)
        }
    }

    /// A [`Failure`] whose words are exactly `text`, or none. Only well-formed words count.
    fn relayed(text: &str) -> Option<Failure> {
        if let Some(rest) = text.strip_prefix("cannot reach the ARK runtime at ") {
            let (addr, cause) = rest.split_once(": ")?;
            return Some(Failure::Unreachable {
                addr: addr.into(),
                cause: cause.into(),
            });
        }
        let rest = text.strip_prefix("the ARK runtime at ")?;
        if let Some(addr) = rest.strip_suffix(" refused the access token") {
            return Some(Failure::TokenRefused { addr: addr.into() });
        }
        if let Some(addr) = rest.strip_suffix(" closed the event stream") {
            return Some(Failure::StreamClosed { addr: addr.into() });
        }
        let (addr, status) = rest.split_once(" answered HTTP ")?;
        Some(Failure::Status {
            addr: addr.into(),
            status: status.parse().ok()?,
        })
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Unreachable { addr, cause } => {
                write!(formatter, "cannot reach the ARK runtime at {addr}: {cause}")
            }
            Failure::TokenRefused { addr } => {
                write!(
                    formatter,
                    "the ARK runtime at {addr} refused the access token"
                )
            }
            Failure::Status { addr, status } => {
                write!(
                    formatter,
                    "the ARK runtime at {addr} answered HTTP {status}"
                )
            }
            Failure::StreamClosed { addr } => {
                write!(
                    formatter,
                    "the ARK runtime at {addr} closed the event stream"
                )
            }
            Failure::UnknownMethod(text) | Failure::FromInside(text) => formatter.write_str(text),
        }
    }
}

impl std::error::Error for Failure {}

/// A file a runtime sent: the name it gave and the bytes.
pub struct Download {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Calls a served runtime's methods and follows its events.
#[derive(Clone)]
pub struct Client {
    /// The address as given, for `url()` and errors.
    addr: String,
    /// Where requests go: `addr`, or `http://localhost` on a Unix socket.
    base: String,
    token: String,
    http: reqwest::Client,
    terminal_writes: Arc<tokio::sync::Mutex<()>>,
}

impl Client {
    /// A runtime at `url` (`https://ark.example.com`), reached with an access token.
    /// `unix:/path/to.sock` reaches a runtime serving on a Unix socket (ADR 0052), such as the
    /// near end of an SSH tunnel.
    pub fn new(url: &str, token: &str) -> Client {
        let addr = url.trim_end_matches('/').to_string();
        let builder = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none());
        let (base, builder) = match addr.strip_prefix("unix:") {
            Some(path) => unix_socket(builder, path),
            // This computer is never behind a proxy, and the token must not go to one.
            None if on_this_computer(&addr) => (addr.clone(), builder.no_proxy()),
            None => (addr.clone(), builder),
        };
        Client {
            addr,
            base,
            token: token.to_string(),
            http: builder.build().unwrap_or_default(),
            terminal_writes: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// The runtime's address as given, without a trailing slash.
    pub fn url(&self) -> &str {
        &self.addr
    }

    /// One protocol call: what `ark.call(method, params)` does in the page.
    pub async fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let r = self
            .http
            .post(format!("{}/rpc", self.base))
            .bearer_auth(&self.token)
            .json(&json!({ "method": method, "params": params }))
            .send()
            .await
            .map_err(|e| self.unreachable(e))?;
        self.status(r.status().as_u16())?;
        let v: Value = r.json().await?;
        if v["ok"].as_bool() == Some(true) {
            Ok(v["result"].clone())
        } else {
            Err(Failure::said(
                v["error"].as_str().unwrap_or("the call failed").to_string(),
            ))
        }
    }

    /// The runtime's `hello`: its version, current session and running turn. Checks that the
    /// address and the token work.
    pub async fn hello(&self) -> anyhow::Result<Value> {
        self.call("hello", json!({})).await
    }

    /// A connection to loopback port `port` on the runtime's computer (ADR 0164).
    pub async fn port(&self, port: u16) -> anyhow::Result<reqwest::Upgraded> {
        // An upgrade is HTTP/1.1.
        let r = self
            .port_request(port)
            .version(reqwest::Version::HTTP_11)
            .header(reqwest::header::CONNECTION, "Upgrade")
            .header(reqwest::header::UPGRADE, "ark-port")
            .send()
            .await
            .map_err(|e| self.unreachable(e))?;
        anyhow::ensure!(
            r.status() == reqwest::StatusCode::SWITCHING_PROTOCOLS,
            "the port did not open ({})",
            r.status()
        );
        Ok(r.upgrade().await?)
    }

    /// What the runtime says about loopback port `port` there: `{listening, ark}`.
    pub async fn port_probe(&self, port: u16) -> anyhow::Result<Value> {
        let r = self
            .port_request(port)
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await
            .map_err(|e| self.unreachable(e))?;
        let status = r.status();
        // A refused port says why in its body; a refused token does not.
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.status(status.as_u16())?;
        }
        let v: Value = r.json().await?;
        anyhow::ensure!(
            status.is_success(),
            "{}",
            v["error"].as_str().unwrap_or("the port is not open there")
        );
        Ok(v)
    }

    fn port_request(&self, port: u16) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}/ports/v1/{port}", self.base))
            .bearer_auth(&self.token)
    }

    /// The version-independent contract offered at this address.
    pub async fn bootstrap(&self) -> anyhow::Result<ark_protocol::Bootstrap> {
        self.client_get("/client/bootstrap", false).await
    }

    /// A read of the runtime's `client/v1` surface as its owner (`/client/v1/...` only).
    pub async fn client_read(&self, path: &str) -> anyhow::Result<Value> {
        anyhow::ensure!(path.starts_with("/client/v1/"), "not a client read");
        self.client_get(path, true).await
    }

    /// A file from the runtime's `client/v1` surface as its owner, at most `max_bytes` long.
    pub async fn client_read_bytes(&self, path: &str, max_bytes: u64) -> anyhow::Result<Download> {
        anyhow::ensure!(path.starts_with("/client/v1/"), "not a client read");
        let mut response = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| self.unreachable(error))?;
        if !response.status().is_success() {
            return Err(self.protocol_error(response).await);
        }
        anyhow::ensure!(
            response.content_length().is_none_or(|n| n <= max_bytes),
            "the file is too large"
        );
        let name = response
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split("filename=\"").nth(1))
            .and_then(|rest| rest.split('"').next())
            .unwrap_or_default()
            .to_string();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            bytes.extend_from_slice(&chunk);
            anyhow::ensure!(bytes.len() as u64 <= max_bytes, "the file is too large");
        }
        Ok(Download { name, bytes })
    }

    pub async fn client_hello(&self) -> anyhow::Result<ark_protocol::Hello> {
        self.client_get("/client/v1/hello", true).await
    }

    pub async fn projects(&self) -> anyhow::Result<ark_protocol::ProjectsSnapshot> {
        self.client_get("/client/v1/projects", true).await
    }

    pub async fn computers(&self) -> anyhow::Result<ark_protocol::ComputersSnapshot> {
        self.client_get("/client/v1/computers", true).await
    }

    pub async fn terminal_open(
        &self,
        request: &ark_protocol::TerminalOpenRequest,
    ) -> anyhow::Result<ark_protocol::TerminalOpenResponse> {
        self.client_post("/client/v1/terminals/open", request).await
    }

    pub async fn terminal_read(
        &self,
        request: &ark_protocol::TerminalReadRequest,
    ) -> anyhow::Result<ark_protocol::TerminalReadResponse> {
        self.client_post("/client/v1/terminals/read", request).await
    }

    /// One bounded, non-retrying Terminal write. Clones of a client still send one at a time.
    pub async fn terminal_write(
        &self,
        request: &ark_protocol::TerminalWriteRequest,
    ) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
        let _serial = self.terminal_writes.lock().await;
        self.client_post("/client/v1/terminals/write", request)
            .await
    }

    pub async fn terminal_resize(
        &self,
        request: &ark_protocol::TerminalResizeRequest,
    ) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
        self.client_post("/client/v1/terminals/resize", request)
            .await
    }

    pub async fn terminal_end(
        &self,
        request: &ark_protocol::TerminalEndRequest,
    ) -> anyhow::Result<ark_protocol::TerminalOperationResponse> {
        self.client_post("/client/v1/terminals/end", request).await
    }

    /// One bounded, resumable v1 event stream. Reconnect policy belongs to the consumer.
    pub async fn client_events(
        &self,
        after: Option<&ark_protocol::DecimalString>,
    ) -> anyhow::Result<mpsc::Receiver<anyhow::Result<ark_protocol::EventEnvelope>>> {
        let mut request = self
            .http
            .get(format!("{}/client/v1/events", self.base))
            .bearer_auth(&self.token);
        if let Some(after) = after {
            request = request.query(&[("after", after.as_str())]);
        }
        let response = request
            .send()
            .await
            .map_err(|error| self.unreachable(error))?;
        if !response.status().is_success() {
            return Err(self.protocol_error(response).await);
        }
        let mut body = response.bytes_stream();
        let mut lines = SseLines::default();
        let mut first = Vec::new();
        loop {
            let chunk = body.next().await.ok_or_else(|| self.stream_closed())??;
            let (ready, events) = lines.push(&chunk);
            first.extend(events);
            if ready {
                break;
            }
        }
        let (sender, receiver) = mpsc::channel(64);
        for value in first {
            let event = serde_json::from_value(value).map_err(anyhow::Error::from);
            if sender.send(event).await.is_err() {
                return Ok(receiver);
            }
        }
        tokio::spawn(async move {
            while let Some(chunk) = body.next().await {
                let chunk = match chunk {
                    Ok(chunk) => chunk,
                    Err(error) => {
                        let _ = sender.send(Err(error.into())).await;
                        return;
                    }
                };
                let (_, events) = lines.push(&chunk);
                for value in events {
                    let event = serde_json::from_value(value).map_err(anyhow::Error::from);
                    if sender.send(event).await.is_err() {
                        return;
                    }
                }
            }
        });
        Ok(receiver)
    }

    /// POST `body` to `path` and follow the event stream it answers: each `data:` line as a
    /// value, and `{"alive": true}` for each ping. The channel closes when the stream ends;
    /// dropping the receiver closes the connection.
    pub async fn post_events(
        &self,
        path: &str,
        body: &Value,
    ) -> anyhow::Result<mpsc::Receiver<Value>> {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .map_err(|error| self.unreachable(error))?;
        if !response.status().is_success() {
            return Err(self.protocol_error(response).await);
        }
        let (sender, receiver) = mpsc::channel(64);
        let mut body = response.bytes_stream();
        let mut lines = SseLines::default();
        tokio::spawn(async move {
            loop {
                let chunk = tokio::select! {
                    _ = sender.closed() => return,
                    chunk = body.next() => match chunk {
                        Some(Ok(chunk)) => chunk,
                        _ => return,
                    },
                };
                let (ping, events) = lines.push(&chunk);
                if ping && sender.send(json!({ "alive": true })).await.is_err() {
                    return;
                }
                for value in events {
                    if sender.send(value).await.is_err() {
                        return;
                    }
                }
            }
        });
        Ok(receiver)
    }

    async fn client_get<T: DeserializeOwned>(&self, path: &str, auth: bool) -> anyhow::Result<T> {
        let request = self.http.get(format!("{}{path}", self.base));
        let request = if auth {
            request.bearer_auth(&self.token)
        } else {
            request
        };
        self.client_response(
            request
                .send()
                .await
                .map_err(|error| self.unreachable(error))?,
        )
        .await
    }

    async fn client_post<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> anyhow::Result<T> {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .map_err(|error| self.unreachable(error))?;
        self.client_response(response).await
    }

    async fn client_response<T: DeserializeOwned>(
        &self,
        response: reqwest::Response,
    ) -> anyhow::Result<T> {
        if response.status().is_success() {
            return Ok(response.json().await?);
        }
        Err(self.protocol_error(response).await)
    }

    async fn protocol_error(&self, response: reqwest::Response) -> anyhow::Error {
        let status = response.status().as_u16();
        match response.json::<ark_protocol::ErrorEnvelope>().await {
            Ok(error) => ProtocolError {
                status,
                code: error.code,
                display: error.display,
                retry_after_seconds: error.retry_after_seconds,
                transport: false,
            }
            .into(),
            Err(_) => ProtocolError {
                status,
                code: HTTP_ERROR.into(),
                display: Failure::Status {
                    addr: self.addr.clone(),
                    status,
                }
                .to_string(),
                retry_after_seconds: None,
                transport: true,
            }
            .into(),
        }
    }

    /// Every event the runtime sends from now on, in order, each with its `seq`. Returns once
    /// the runtime has started sending, so nothing that happens after this call is missed. The
    /// channel closes when the connection does; a `{"kind":"resync"}` event means some were
    /// dropped because this client read too slowly.
    pub async fn events(&self) -> anyhow::Result<mpsc::UnboundedReceiver<Value>> {
        self.stream(false).await
    }

    /// [`events`](Self::events), with `{"kind": "alive"}` for each of the runtime's pings (every
    /// 15 s): a follower that hears nothing for longer knows the stream is gone.
    pub async fn events_alive(&self) -> anyhow::Result<mpsc::UnboundedReceiver<Value>> {
        self.stream(true).await
    }

    async fn stream(&self, alive: bool) -> anyhow::Result<mpsc::UnboundedReceiver<Value>> {
        let r = self
            .http
            .get(format!("{}/events", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| self.unreachable(e))?;
        self.status(r.status().as_u16())?;
        let mut body = r.bytes_stream();
        let mut lines = SseLines::default();
        // The runtime writes a comment as soon as it subscribed; wait for it.
        let mut first = Vec::new();
        loop {
            let chunk = body.next().await.ok_or_else(|| self.stream_closed())??;
            let (ready, events) = lines.push(&chunk);
            first.extend(events);
            if ready {
                break;
            }
        }
        let (tx, rx) = mpsc::unbounded_channel();
        for v in first {
            let _ = tx.send(v);
        }
        tokio::spawn(async move {
            while let Some(Ok(chunk)) = body.next().await {
                let (ping, events) = lines.push(&chunk);
                if alive && ping && tx.send(json!({ "kind": "alive" })).is_err() {
                    return;
                }
                for v in events {
                    if tx.send(v).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(rx)
    }

    /// The page's address with the token, for a window or a browser to open. The page keeps
    /// the token for the tab and removes it from the address bar. A runtime on a Unix socket
    /// has no address a browser opens.
    pub fn page_url(&self) -> String {
        format!("{}/?token={}", self.base, self.token)
    }

    fn unreachable(&self, e: reqwest::Error) -> Failure {
        Failure::Unreachable {
            addr: self.addr.clone(),
            cause: e.to_string(),
        }
    }

    fn stream_closed(&self) -> Failure {
        Failure::StreamClosed {
            addr: self.addr.clone(),
        }
    }

    fn status(&self, code: u16) -> Result<(), Failure> {
        let addr = self.addr.clone();
        match code {
            200 => Ok(()),
            401 => Err(Failure::TokenRefused { addr }),
            status => Err(Failure::Status { addr, status }),
        }
    }
}

/// Whether `addr` names this computer's loopback, such as the near end of a tunnel.
fn on_this_computer(addr: &str) -> bool {
    reqwest::Url::parse(addr)
        .is_ok_and(|u| matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
}

/// Requests go to the Unix socket at `path`; the URL's host only fills the `Host` header.
#[cfg(unix)]
fn unix_socket(builder: reqwest::ClientBuilder, path: &str) -> (String, reqwest::ClientBuilder) {
    let builder = builder.unix_socket(std::path::Path::new(path));
    ("http://localhost".to_string(), builder)
}

/// No Unix sockets on this system: requests go to a name that never resolves (`.invalid`), so
/// each fails like an address that does not answer, and the error names the socket.
#[cfg(not(unix))]
fn unix_socket(builder: reqwest::ClientBuilder, _path: &str) -> (String, reqwest::ClientBuilder) {
    ("http://unix-socket.invalid".to_string(), builder)
}

/// Server-sent events cut into JSON values. Chunks may split a line anywhere.
#[derive(Default)]
struct SseLines {
    buf: Vec<u8>,
}

impl SseLines {
    /// Whether a comment line (the stream's `: ready`) was seen, and the events completed by
    /// `chunk`.
    fn push(&mut self, chunk: &[u8]) -> (bool, Vec<Value>) {
        self.buf.extend_from_slice(chunk);
        let (mut comment, mut out) = (false, Vec::new());
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if line.starts_with(':') {
                comment = true;
            } else if let Some(data) = line.strip_prefix("data:") {
                if let Ok(v) = serde_json::from_str(data.trim_start()) {
                    out.push(v);
                }
            }
        }
        (comment, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_split_across_chunks_are_put_back_together() {
        let mut s = SseLines::default();
        assert_eq!(s.push(b": ready\n\n"), (true, vec![]));
        let (_, a) = s.push(b"data: {\"kind\":\"te");
        assert!(a.is_empty());
        let (comment, b) = s.push(b"xt\",\"seq\":3}\n\ndata: {\"seq\":4}\n\n: ping\n\n");
        assert!(comment, "a ping is a comment too");
        assert_eq!(b, vec![json!({"kind":"text","seq":3}), json!({"seq":4})]);
    }
}
