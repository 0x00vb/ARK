//! Web access for any agent: `web.search` finds pages and `web.fetch` reads one as text. Both
//! only observe ([`RiskTier::Observe`]): they run without asking.
//!
//! Search keeps no index of its own. It asks [`SearchBackend`]s in order and takes the first
//! that finds something: the model's own search when the app gives one
//! ([`WebAdapter::search_with`]), then keyless sources ([`DuckDuckGo`], [`ResultPage`],
//! [`Wikipedia`], ordered by [`SEARCH_ENV`]; their
//! limits are in `web/pages.rs`). Every model
//! sees the same tool, and its results are stored and cited like any other tool output.
//!
//! Fetch reads http(s) pages only, at most [`MAX_BYTES`], and turns HTML into lines of text with
//! the page's links apart. It refuses loopback, private and link-local addresses (also when a
//! name resolves to one, and on every redirect), so a page cannot send an agent to the
//! machine's own services. [`WebAdapter::allow_private`] lifts that for tests or an intranet app.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use ark_core::{ActionDescriptor, RiskTier};
use ark_os::text::cut as clip;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};

use crate::{ActionOutput, Adapter, AdapterError, Result, RunCtx};

mod html;
mod pages;

pub use html::{Link, Page};
pub use pages::{DuckDuckGo, ResultPage, Wikipedia};

pub const SEARCH: &str = "web.search";
pub const FETCH: &str = "web.fetch";

/// The most a fetch downloads; a longer body is cut there.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most text a fetch keeps, in characters.
const MAX_TEXT: usize = 200_000;
const MAX_LINKS: usize = 60;
const DEFAULT_RESULTS: usize = 6;
const MAX_RESULTS: usize = 10;
/// How much of a page its evidence card shows; the rest is read with `get_evidence`.
const CARD_TEXT: usize = 1500;

/// One search result.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// A place `web.search` gets results from.
#[async_trait]
pub trait SearchBackend: Send + Sync {
    /// Shown with the results (`brave`, `claude sonnet`).
    fn name(&self) -> String;
    /// Up to `limit` results. Empty: nothing found, or this backend cannot search; the next
    /// backend is tried either way.
    async fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>>;
}

/// The variable that orders the keyless search sources ([`WebAdapter::new`]).
pub const SEARCH_ENV: &str = "ARK_WEB_SEARCH";

/// The keyless search sources named in `order` (comma-separated), or all three when it names
/// none.
fn keyless(client: &reqwest::Client, order: &str) -> Vec<Arc<dyn SearchBackend>> {
    let picked: Vec<Arc<dyn SearchBackend>> = order
        .split(',')
        .map(|n| n.trim().to_ascii_lowercase())
        .filter_map(|n| -> Option<Arc<dyn SearchBackend>> {
            match n.as_str() {
                "duckduckgo" | "ddg" => Some(Arc::new(DuckDuckGo::new(client.clone()))),
                "brave" => Some(Arc::new(ResultPage::brave(client.clone()))),
                "wikipedia" => Some(Arc::new(Wikipedia::new(client.clone()))),
                _ => None,
            }
        })
        .collect();
    if !picked.is_empty() {
        return picked;
    }
    vec![
        Arc::new(DuckDuckGo::new(client.clone())),
        Arc::new(ResultPage::brave(client.clone())),
        Arc::new(Wikipedia::new(client.clone())),
    ]
}

/// The `web` adapter: `web.search` and `web.fetch`.
#[derive(Clone)]
pub struct WebAdapter {
    client: reqwest::Client,
    backends: Vec<Arc<dyn SearchBackend>>,
    private: bool,
    browser: bool,
}

impl Default for WebAdapter {
    fn default() -> Self {
        WebAdapter::new()
    }
}

impl WebAdapter {
    /// Fetch, and search with the keyless sources: DuckDuckGo, Brave's result page, then
    /// Wikipedia. [`SEARCH_ENV`] (`duckduckgo,brave,wikipedia`, any order or subset) picks
    /// them; an unknown name is skipped.
    pub fn new() -> Self {
        let client = client(false);
        let order = std::env::var(SEARCH_ENV).unwrap_or_default();
        WebAdapter {
            backends: keyless(&client, &order),
            client,
            private: false,
            browser: false,
        }
    }

    /// The caller also has `browser.open`: a refused fetch names it.
    pub fn beside_browser(mut self, yes: bool) -> Self {
        self.browser = yes;
        self
    }

    /// Ask `backend` before the ones already set (the model's own search goes first).
    pub fn search_with(mut self, backend: Arc<dyn SearchBackend>) -> Self {
        self.backends.insert(0, backend);
        self
    }

    /// Search with exactly these backends.
    pub fn backends(mut self, backends: Vec<Arc<dyn SearchBackend>>) -> Self {
        self.backends = backends;
        self
    }

    /// Let fetch read loopback and private addresses. Off by default.
    pub fn allow_private(mut self, yes: bool) -> Self {
        self.private = yes;
        self.client = client(yes);
        self
    }

    async fn search(&self, input: &Value) -> Result<ActionOutput> {
        let query = input
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if query.is_empty() {
            return Err(AdapterError::bad_input(
                SEARCH,
                "missing string field `query`",
            ));
        }
        let limit = input
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_RESULTS, |n| n as usize)
            .clamp(1, MAX_RESULTS);
        let mut tried = Vec::new();
        for b in &self.backends {
            match b.search(query, limit).await {
                Ok(hits) if !hits.is_empty() => {
                    return Ok(ActionOutput::json(json!({
                        "query": query,
                        "engine": b.name(),
                        "results": hits,
                    })));
                }
                Ok(_) => tried.push(format!("{}: no results", b.name())),
                Err(e) => tried.push(format!("{}: {e}", b.name())),
            }
        }
        if tried.is_empty() {
            return Err(AdapterError::Tool("web search has no engine".into()));
        }
        Ok(ActionOutput::json(json!({
            "query": query,
            "results": [],
            "note": format!("no engine returned results ({})", tried.join("; ")),
        })))
    }

    async fn fetch(&self, input: &Value) -> Result<ActionOutput> {
        let raw = input
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let url = reqwest::Url::parse(raw)
            .map_err(|e| AdapterError::bad_input(FETCH, format!("`{raw}` is not a URL: {e}")))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(AdapterError::bad_input(
                FETCH,
                "only http and https addresses can be read",
            ));
        }
        if !self.private {
            if let Some(why) = local_host(&url) {
                return Err(AdapterError::Tool(why));
            }
        }
        let mut resp = self
            .client
            .get(url.clone())
            .header("user-agent", pages::BROWSER_AGENT)
            .header(
                "accept",
                "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5",
            )
            .send()
            .await
            .map_err(|e| AdapterError::Tool(format!("{url}: {}", plain_error(&e))))?;
        let status = resp.status();
        if !status.is_success() {
            let next = next_step(status, "", self.browser);
            return Err(AdapterError::Tool(format!("{url} answered {status}{next}")));
        }
        let at = resp.url().clone();
        let kind = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("text/html")
            .to_ascii_lowercase();
        let html = kind.contains("html");
        if !html && !is_text(&kind) {
            let next = next_step(status, &kind, self.browser);
            return Err(AdapterError::Tool(format!("{at} is {kind}{next}")));
        }
        let mut body = Vec::new();
        let mut cut = false;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| AdapterError::Tool(format!("{at}: {}", plain_error(&e))))?
        {
            body.extend_from_slice(&chunk);
            if body.len() >= MAX_BYTES {
                body.truncate(MAX_BYTES);
                cut = true;
                break;
            }
        }
        let body = String::from_utf8_lossy(&body);
        let mut page = if html {
            html::read(&body, Some(&at))
        } else {
            Page {
                text: body.trim().to_string(),
                ..Page::default()
            }
        };
        if page.text.chars().count() > MAX_TEXT {
            page.text = page.text.chars().take(MAX_TEXT).collect();
            cut = true;
        }
        page.links.truncate(MAX_LINKS);
        let mut out = json!({
            "url": at.as_str(),
            "title": page.title,
            "lines": page.text.lines().count(),
            "text": page.text,
            "links": page.links,
        });
        if cut {
            out["truncated"] = json!(true);
        }
        Ok(ActionOutput::json(out))
    }
}

#[async_trait]
impl Adapter for WebAdapter {
    fn name(&self) -> &str {
        "web"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new(
                SEARCH,
                "search the web: titles, links and a sentence from each page",
                RiskTier::Observe,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "what to look for, as typed in a search box" },
                    "limit": { "type": "integer", "description": "results to return, 1 to 10 (default 6)" }
                }
            })),
            ActionDescriptor::new(
                FETCH,
                "read a web page as text, with its title and links",
                RiskTier::Observe,
            )
            .with_input_schema(json!({
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string", "description": "an http or https address" }
                }
            })),
        ]
    }

    async fn run(&self, action: &str, input: Value, _ctx: &RunCtx<'_>) -> Result<ActionOutput> {
        match action {
            SEARCH => self.search(&input).await,
            FETCH => self.fetch(&input).await,
            other => Err(AdapterError::UnknownAction(other.into())),
        }
    }
}

/// The evidence card of a web result: search results whole (title, link, snippet), and the
/// start of a fetched page with how to read the rest. `None` for any other action.
pub fn distill(action: &str, out: &Value) -> Option<(String, Vec<String>)> {
    let s = |k: &str| out.get(k).and_then(Value::as_str).unwrap_or("");
    match action {
        SEARCH => {
            let hits = out.get("results").and_then(Value::as_array)?;
            if hits.is_empty() {
                let note = s("note");
                return Some((format!("no results for \"{}\". {note}", s("query")), vec![]));
            }
            let mut text = format!(
                "{} result(s) for \"{}\" ({}):",
                hits.len(),
                s("query"),
                s("engine")
            );
            let mut urls = Vec::new();
            for (i, h) in hits.iter().enumerate() {
                let f = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or("");
                text.push_str(&format!("\n{}. {} {}", i + 1, f("title"), f("url")));
                if !f("snippet").is_empty() {
                    text.push_str(&format!("\n   {}", clip(f("snippet"), 200)));
                }
                urls.push(f("url").to_string());
            }
            Some((text, urls))
        }
        FETCH => {
            let body = s("text");
            let lines = out.get("lines").and_then(Value::as_u64).unwrap_or(0);
            let mut text = format!("\"{}\" {} ({lines} lines):\n", s("title"), s("url"));
            text.push_str(&clip(body, CARD_TEXT));
            if body.chars().count() > CARD_TEXT {
                text.push_str(
                    "\n(the rest: get_evidence on this result, path \"text\", with `match` for a passage)",
                );
            }
            Some((text, vec![s("url").to_string()]))
        }
        _ => None,
    }
}

/// The end of a failed fetch's message: what the model that asked should do next. `kind` is
/// the content type of a page that answered but is not one to read; `browser`, whether that
/// model has `browser.open`.
fn next_step(status: reqwest::StatusCode, kind: &str, browser: bool) -> &'static str {
    match status.as_u16() {
        404 | 410 => ": there is nothing at this address; do not try it again",
        401 | 403 | 429 if browser => ": the site refuses this request; try browser.open",
        401 | 403 | 429 => ": the site refuses this request; use another source",
        _ if status.is_success() && !kind.is_empty() => {
            "; web.fetch reads HTML and text pages and cannot save files"
        }
        _ => "",
    }
}

fn is_text(kind: &str) -> bool {
    kind.starts_with("text/") || kind.contains("json") || kind.contains("xml")
}

/// A reqwest error without its URL (the caller adds it), with its causes.
fn plain_error(e: &reqwest::Error) -> String {
    let mut msg = e.to_string();
    if let Some(u) = e.url() {
        msg = msg.replace(&format!(" for url ({u})"), "");
    }
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    msg
}

/// Refuse `url` when its host is this machine or a private network, by name, literal address
/// or what the name resolves to. For tools that open addresses with another client (a browser).
pub async fn check_public(url: &reqwest::Url) -> std::result::Result<(), String> {
    if let Some(why) = local_host(url) {
        return Err(why);
    }
    let host = url.host_str().unwrap_or("");
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("{host}: {e}"))?
        .collect();
    if addrs.iter().any(|a| private_ip(a.ip())) {
        return Err(format!(
            "refused: {host} is this machine or a private network"
        ));
    }
    Ok(())
}

/// Why `url` names this machine or a private network, when it does by its host alone (no DNS).
pub fn local_host(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str()?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let blocked = match bare.parse::<IpAddr>() {
        Ok(ip) => private_ip(ip),
        Err(_) => {
            let d = bare.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
    };
    blocked.then(|| format!("refused: {host} is this machine or a private network"))
}

/// Loopback, private, link-local, shared (CGNAT) and unspecified addresses.
pub fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || o[0] == 0
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return private_ip(IpAddr::V4(v4));
            }
            let seg = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || (seg & 0xfe00) == 0xfc00
                || (seg & 0xffc0) == 0xfe80
        }
    }
}

/// Resolves names to their public addresses only.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let all: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let public: Vec<SocketAddr> = all.into_iter().filter(|a| !private_ip(a.ip())).collect();
            if public.is_empty() {
                return Err(format!("refused: {host} is this machine or a private network").into());
            }
            Ok(Box::new(public.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// A client that only ever connects to public addresses: names resolve to public addresses only
/// (so a name cannot be checked as public and then connect to this machine), and redirects to
/// this machine or a private network fail. For a runtime that fetches an address someone named.
pub fn public_client() -> reqwest::Client {
    client(false)
}

/// A credential-bearing request must not be redirected away from its configured endpoint.
pub fn public_client_no_redirect() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .https_only(true)
        .build()
        .expect("fixed public HTTPS client configuration")
}

fn client(private: bool) -> reqwest::Client {
    let mut b = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10));
    if !private {
        b = b
            .dns_resolver(Arc::new(PublicOnly))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 8 {
                    attempt.error("too many redirects")
                } else if let Some(why) = local_host(attempt.url()) {
                    attempt.error(why)
                } else {
                    attempt.follow()
                }
            }));
    }
    b.build().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BlobResolver;
    use ark_core::ArtifactId;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct NoBlobs;
    impl BlobResolver for NoBlobs {
        fn path(&self, _id: &ArtifactId) -> Option<PathBuf> {
            None
        }
        fn read(&self, id: &ArtifactId) -> Result<Vec<u8>> {
            Err(AdapterError::ArtifactNotFound(id.to_string()))
        }
    }

    /// A one-request HTTP server on loopback that answers with `kind` and `body`.
    async fn serve(kind: &'static str, body: &'static str) -> String {
        serve_as("200 OK", kind, body).await
    }

    async fn serve_as(status: &'static str, kind: &'static str, body: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
            }
        });
        format!("http://{addr}/page")
    }

    struct Fixed(&'static str, Vec<Hit>);
    #[async_trait]
    impl SearchBackend for Fixed {
        fn name(&self) -> String {
            self.0.into()
        }
        async fn search(&self, _q: &str, limit: usize) -> Result<Vec<Hit>> {
            Ok(self.1.iter().take(limit).cloned().collect())
        }
    }

    struct Broken;
    #[async_trait]
    impl SearchBackend for Broken {
        fn name(&self) -> String {
            "broken".into()
        }
        async fn search(&self, _q: &str, _l: usize) -> Result<Vec<Hit>> {
            Err(AdapterError::Tool("challenge page".into()))
        }
    }

    fn hit(n: u8) -> Hit {
        Hit {
            title: format!("Page {n}"),
            url: format!("https://example.org/{n}"),
            snippet: format!("About {n}."),
        }
    }

    #[tokio::test]
    async fn a_page_is_read_as_text_with_its_links() {
        let url = serve(
            "text/html; charset=utf-8",
            "<html><head><title>Notes</title></head><body><h2>Kettle</h2><p>Boil &amp; wait.</p><a href=\"/next\">Next page</a></body></html>",
        )
        .await;
        let web = WebAdapter::new().allow_private(true);
        let ctx = RunCtx::new(&NoBlobs);
        let out = web
            .run(FETCH, json!({ "url": url }), &ctx)
            .await
            .unwrap()
            .output;
        assert_eq!(out["title"], "Notes");
        assert_eq!(out["text"], "## Kettle\nBoil & wait.\nNext page");
        assert_eq!(out["links"][0]["text"], "Next page");
        assert!(out["links"][0]["url"].as_str().unwrap().ends_with("/next"));
        let (card, ids) = distill(FETCH, &out).unwrap();
        assert!(card.starts_with("\"Notes\" http://127.0.0.1:"), "{card}");
        assert!(
            card.ends_with("## Kettle\nBoil & wait.\nNext page"),
            "{card}"
        );
        assert_eq!(ids, vec![url]);
    }

    #[tokio::test]
    async fn this_machine_and_private_networks_are_refused() {
        let url = serve("text/plain", "secret").await;
        let web = WebAdapter::new();
        let ctx = RunCtx::new(&NoBlobs);
        for target in [
            url.as_str(),
            "http://localhost:9/",
            "http://10.0.0.1/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data",
        ] {
            let e = web
                .run(FETCH, json!({ "url": target }), &ctx)
                .await
                .err()
                .unwrap()
                .to_string();
            assert!(e.contains("refused"), "{target}: {e}");
        }
        let e = web
            .run(FETCH, json!({ "url": "file:///etc/passwd" }), &ctx)
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("http and https"), "{e}");
    }

    #[tokio::test]
    async fn a_binary_page_is_refused_by_its_type() {
        let url = serve("application/pdf", "%PDF-1.4").await;
        let web = WebAdapter::new().allow_private(true);
        let e = web
            .run(FETCH, json!({ "url": url }), &RunCtx::new(&NoBlobs))
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("application/pdf"), "{e}");
    }

    async fn failure(web: &WebAdapter, status: &'static str, kind: &'static str) -> String {
        let url = serve_as(status, kind, "x").await;
        web.run(FETCH, json!({ "url": url }), &RunCtx::new(&NoBlobs))
            .await
            .err()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn a_failed_fetch_says_what_to_do_next() {
        let web = WebAdapter::new().allow_private(true);
        for status in ["404 Not Found", "410 Gone"] {
            let e = failure(&web, status, "text/html").await;
            assert!(e.contains("do not try it again"), "{e}");
        }
        for status in ["401 Unauthorized", "403 Forbidden", "429 Too Many Requests"] {
            let e = failure(&web, status, "text/html").await;
            assert!(e.contains("refuses"), "{e}");
            assert!(!e.contains("browser.open"), "no browser here: {e}");
        }
        let e = failure(&web, "200 OK", "video/mp4").await;
        assert!(e.contains("video/mp4"), "{e}");
        assert!(e.contains("cannot save files"), "{e}");
        let web = web.beside_browser(true);
        let e = failure(&web, "403 Forbidden", "text/html").await;
        assert!(e.contains("try browser.open"), "{e}");
    }

    #[test]
    fn the_keyless_order_follows_the_variable() {
        let client = reqwest::Client::new();
        let names = |order: &str| -> Vec<String> {
            keyless(&client, order).iter().map(|b| b.name()).collect()
        };
        assert_eq!(names(""), ["duckduckgo", "brave", "wikipedia"]);
        assert_eq!(names("brave, ddg"), ["brave", "duckduckgo"]);
        assert_eq!(names("nope"), ["duckduckgo", "brave", "wikipedia"]);
    }

    #[tokio::test]
    async fn search_takes_the_first_engine_that_finds_something() {
        let web = WebAdapter::new().backends(vec![
            Arc::new(Broken),
            Arc::new(Fixed("empty", vec![])),
            Arc::new(Fixed("second", vec![hit(1), hit(2), hit(3)])),
        ]);
        let ctx = RunCtx::new(&NoBlobs);
        let out = web
            .run(SEARCH, json!({ "query": "kettles", "limit": 2 }), &ctx)
            .await
            .unwrap()
            .output;
        assert_eq!(out["engine"], "second");
        assert_eq!(out["results"].as_array().unwrap().len(), 2);
        let (card, ids) = distill(SEARCH, &out).unwrap();
        assert_eq!(
            card,
            "2 result(s) for \"kettles\" (second):\n1. Page 1 https://example.org/1\n   About 1.\n2. Page 2 https://example.org/2\n   About 2."
        );
        assert_eq!(ids, vec!["https://example.org/1", "https://example.org/2"]);
    }

    #[tokio::test]
    async fn a_search_nothing_answers_says_what_each_engine_did() {
        let web =
            WebAdapter::new().backends(vec![Arc::new(Broken), Arc::new(Fixed("empty", vec![]))]);
        let out = web
            .run(
                SEARCH,
                json!({ "query": "kettles" }),
                &RunCtx::new(&NoBlobs),
            )
            .await
            .unwrap()
            .output;
        assert_eq!(out["results"], json!([]));
        assert_eq!(
            out["note"],
            "no engine returned results (broken: tool error: challenge page; empty: no results)"
        );
        assert!(web
            .run(SEARCH, json!({ "query": " " }), &RunCtx::new(&NoBlobs))
            .await
            .is_err());
    }

    #[test]
    fn private_addresses_are_recognized() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(private_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "1.1.1.1", "2606:4700::1111", "100.128.0.1"] {
            assert!(!private_ip(ip.parse().unwrap()), "{ip}");
        }
    }
}
