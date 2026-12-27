//! What a call that gets no answer says: each kind is a [`Failure`], with the words a person
//! reads, made by the real client against a runtime that answers one way.

use ark_client::{Client, Failure, ProtocolError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A runtime on loopback that answers its first connection with `raw` and closes it.
async fn answering(raw: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut chunk = [0u8; 4096];
        let _ = s.read(&mut chunk).await;
        let _ = s.write_all(raw.as_bytes()).await;
    });
    url
}

fn json(status: &str, body: &str) -> &'static str {
    Box::leak(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_boxed_str(),
    )
}

#[tokio::test]
async fn a_closed_port_is_unreachable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let e = Client::new(&url, "t")
        .call("hello", serde_json::json!({}))
        .await
        .unwrap_err();
    let failure = e.downcast_ref::<Failure>().expect("a Failure");
    assert!(matches!(failure, Failure::Unreachable { addr, .. } if *addr == url));
    assert!(failure.retryable());
    assert!(e
        .to_string()
        .starts_with(&format!("cannot reach the ARK runtime at {url}: ")));
}

#[tokio::test]
async fn a_401_is_a_refused_token_and_not_retried() {
    let url = answering(json("401 Unauthorized", "token")).await;
    let e = Client::new(&url, "t")
        .call("hello", serde_json::json!({}))
        .await
        .unwrap_err();
    let failure = e.downcast_ref::<Failure>().expect("a Failure");
    assert_eq!(*failure, Failure::TokenRefused { addr: url.clone() });
    assert!(!failure.retryable());
    assert_eq!(
        e.to_string(),
        format!("the ARK runtime at {url} refused the access token")
    );
}

#[tokio::test]
async fn a_5xx_is_a_status_and_retried_a_4xx_is_not() {
    for (line, status, retry) in [
        ("503 Service Unavailable", 503, true),
        ("404 Not Found", 404, false),
    ] {
        let url = answering(json(line, "no")).await;
        let e = Client::new(&url, "t")
            .call("hello", serde_json::json!({}))
            .await
            .unwrap_err();
        let failure = e.downcast_ref::<Failure>().expect("a Failure");
        assert_eq!(
            *failure,
            Failure::Status {
                addr: url.clone(),
                status
            }
        );
        assert_eq!(failure.retryable(), retry);
        assert_eq!(
            e.to_string(),
            format!("the ARK runtime at {url} answered HTTP {status}")
        );
    }
}

#[tokio::test]
async fn an_event_stream_that_closes_before_it_begins_says_so() {
    let url = answering(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )
    .await;
    let e = Client::new(&url, "t").events_alive().await.unwrap_err();
    assert_eq!(
        e.downcast_ref::<Failure>(),
        Some(&Failure::StreamClosed { addr: url.clone() })
    );
    assert_eq!(
        e.to_string(),
        format!("the ARK runtime at {url} closed the event stream")
    );
}

#[tokio::test]
async fn the_runtimes_own_words_are_read_only_here() {
    for (said, want) in [
        (
            "unknown method `computers`",
            Some(Failure::UnknownMethod("unknown method `computers`".into())),
        ),
        (
            "ARK started this program, so it cannot drive ARK",
            Some(Failure::FromInside(
                "ARK started this program, so it cannot drive ARK".into(),
            )),
        ),
        ("that is no longer waiting", None),
        ("timed out", None),
        ("the ARK runtime at http://x answered HTTP many", None),
        ("cannot reach the ARK runtime at http://x", None),
    ] {
        let body = serde_json::json!({ "ok": false, "error": said }).to_string();
        let url = answering(json("200 OK", &body)).await;
        let e = Client::new(&url, "t")
            .call("m", serde_json::json!({}))
            .await
            .unwrap_err();
        assert_eq!(e.downcast_ref::<Failure>(), want.as_ref(), "{said}");
        assert_eq!(e.to_string(), said);
        assert_eq!(format!("{e:#}"), said);
    }
}

/// A runtime that called another one relays that client's words in its own error. They read
/// back into the kind they were made from, with the same words.
#[tokio::test]
async fn words_a_runtime_relays_read_back_into_their_kind() {
    for (said, want) in [
        (
            "the ARK runtime at http://far:1 answered HTTP 503",
            Failure::Status {
                addr: "http://far:1".into(),
                status: 503,
            },
        ),
        (
            "the ARK runtime at http://far:1 answered HTTP 404",
            Failure::Status {
                addr: "http://far:1".into(),
                status: 404,
            },
        ),
        (
            "the ARK runtime at http://far:1 refused the access token",
            Failure::TokenRefused {
                addr: "http://far:1".into(),
            },
        ),
        (
            "the ARK runtime at http://far:1 closed the event stream",
            Failure::StreamClosed {
                addr: "http://far:1".into(),
            },
        ),
        (
            "cannot reach the ARK runtime at http://far:1: connection refused: os error 61",
            Failure::Unreachable {
                addr: "http://far:1".into(),
                cause: "connection refused: os error 61".into(),
            },
        ),
    ] {
        let body = serde_json::json!({ "ok": false, "error": said }).to_string();
        let url = answering(json("200 OK", &body)).await;
        let e = Client::new(&url, "t")
            .call("m", serde_json::json!({}))
            .await
            .unwrap_err();
        assert_eq!(e.downcast_ref::<Failure>(), Some(&want), "{said}");
        assert_eq!(e.to_string(), said);
    }
}

#[tokio::test]
async fn a_far_runtimes_code_does_not_make_its_error_transport() {
    let body = r#"{"code":"http_error","display":"No such project"}"#;
    let url = answering(json("404 Not Found", body)).await;
    let e = Client::new(&url, "t").client_hello().await.unwrap_err();
    let error = e.downcast_ref::<ProtocolError>().expect("a ProtocolError");
    assert_eq!(error.code, "http_error");
    assert!(!error.is_transport());
}

#[tokio::test]
async fn an_answer_that_is_not_the_protocols_error_is_transport() {
    let url = answering(json("502 Bad Gateway", "<html>")).await;
    let e = Client::new(&url, "t").client_hello().await.unwrap_err();
    let error = e.downcast_ref::<ProtocolError>().expect("a ProtocolError");
    assert!(error.is_transport());
    assert_eq!(error.status, 502);
    assert_eq!(
        e.to_string(),
        format!("the ARK runtime at {url} answered HTTP 502")
    );

    let body = r#"{"code":"not_found","display":"No such project"}"#;
    let url = answering(json("404 Not Found", body)).await;
    let e = Client::new(&url, "t").client_hello().await.unwrap_err();
    let error = e.downcast_ref::<ProtocolError>().expect("a ProtocolError");
    assert!(!error.is_transport());
    assert_eq!(e.to_string(), "No such project");
}
