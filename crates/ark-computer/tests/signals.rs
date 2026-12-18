//! What a screen shows that stops a run nobody watches, read from fixture windows in the shape
//! `computer.look` returns (ADR 0157).

use ark_computer::signals::{destructive, destructive_focus, stop_in_look, Stop};
use serde_json::Value;

fn screen(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/screens/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn a_pairing_qr_a_login_a_code_and_a_captcha_stop_the_run_with_their_reason() {
    let cases = [
        ("qr-en", Stop::Qr, "WhatsApp is asking to scan the QR code"),
        ("qr-es", Stop::Qr, "WhatsApp is asking to scan the QR code"),
        ("login-es", Stop::Login, "Slack is asking to log in"),
        (
            "two-factor",
            Stop::TwoFactor,
            "Mail is asking for a verification code",
        ),
        ("captcha", Stop::Captcha, "Chrome is showing a captcha"),
    ];
    for (name, stop, reason) in cases {
        let look = screen(name);
        assert_eq!(stop_in_look(&look), Some(stop), "{name}");
        assert_eq!(stop.reason(look["app"].as_str().unwrap()), reason, "{name}");
    }
}

#[test]
fn a_normal_window_stops_nothing_even_when_a_message_mentions_a_code() {
    assert_eq!(stop_in_look(&screen("chats")), None);
    assert_eq!(stop_in_look(&screen("delete-dialog")), None);
}

#[test]
fn a_delete_button_is_destructive_and_the_one_in_focus_is_found() {
    let dialog = screen("delete-dialog");
    let names: Vec<&str> = dialog["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| destructive(e["name"].as_str().unwrap()))
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Delete chat"]);
    assert!(destructive_focus(&dialog));
    assert!(!destructive_focus(&screen("chats")));
}
