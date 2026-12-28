//! The real fetch: the pinned archive from Google into a temporary store, then a page opened
//! in it. Run by hand on a computer with no Chrome:
//!
//!   ARK_BROWSER_LIVE_GET=1 cargo test -p ark-browser --test get_live -- --ignored --nocapture

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ark_browser::{BrowserService, OPEN};
use ark_tools::{Adapter, BlobResolver, RunCtx};
use serde_json::json;

struct NoBlobs;
impl BlobResolver for NoBlobs {
    fn path(&self, _: &ark_core::ArtifactId) -> Option<PathBuf> {
        None
    }
    fn read(&self, id: &ark_core::ArtifactId) -> ark_tools::Result<Vec<u8>> {
        Err(ark_tools::AdapterError::ArtifactNotFound(id.to_string()))
    }
}

#[tokio::test]
#[ignore = "downloads the pinned Chrome for Testing from Google"]
async fn the_pinned_browser_is_fetched_from_google_and_opens_a_page() {
    if std::env::var("ARK_BROWSER_LIVE_GET").as_deref() != Ok("1") {
        eprintln!("skipped: set ARK_BROWSER_LIVE_GET=1");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten().take(4) {
            let mut request = [0; 1024];
            let _ = stream.read(&mut request);
            let body = "<title>Opened in the fetched browser</title><h1>hello</h1>";
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });

    let store = tempfile::tempdir().unwrap();
    let store_path = store.path().to_path_buf();
    // No installed browser may answer instead of the fetched one.
    let service = BrowserService::new(store.path().join("browser"))
        .allow_private(true)
        .installed_at(store.path().join("no-installed-browser"));
    assert!(service.browser().is_none(), "nothing fetched yet");
    let started = Instant::now();
    let opened = service
        .for_owner("live")
        .run(
            OPEN,
            json!({ "url": format!("http://{address}/") }),
            &RunCtx::new(&NoBlobs),
        )
        .await
        .map_err(|e| e.to_string())
        .expect("the page opens in the fetched browser")
        .output;
    println!("fetched and opened in {:?}", started.elapsed());

    let program = service.browser().expect("the copy is in place");
    let version = std::process::Command::new(&program)
        .arg("--version")
        .output()
        .unwrap();
    println!(
        "browser: {}",
        String::from_utf8_lossy(&version.stdout).trim()
    );
    println!("program: {}", program.display());
    println!("page title: {}", opened["title"]);
    assert_eq!(opened["title"], "Opened in the fetched browser");
    assert!(program.starts_with(store.path()));

    drop(service);
    tokio::time::sleep(Duration::from_millis(500)).await;
    store.close().unwrap();
    assert!(!store_path.exists(), "the temporary store is deleted");
}
