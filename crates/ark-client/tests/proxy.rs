//! A runtime on this computer's loopback, such as the near end of a tunnel (ADR 0052), is
//! called directly: a proxy set for the person's web traffic never gets the token. A test
//! file of its own, because it sets the process's environment.

use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn a_loopback_runtime_is_never_reached_through_a_proxy() {
    // Nothing listens on the discard port: a call that goes there fails.
    std::env::set_var("HTTP_PROXY", "http://127.0.0.1:9");
    std::env::set_var("http_proxy", "http://127.0.0.1:9");
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut chunk = [0u8; 4096];
        let _ = s.read(&mut chunk).await;
        let body = r#"{"ok":true,"result":{"version":"here"}}"#;
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = s.write_all(answer.as_bytes()).await;
    });
    let hello = ark_client::Client::new(&url, "token")
        .hello()
        .await
        .unwrap();
    assert_eq!(hello["version"], "here");
}
