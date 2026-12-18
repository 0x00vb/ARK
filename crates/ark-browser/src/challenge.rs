//! A page that needs the person: a sign-in, a checkpoint, a captcha, a block. ARK stops there
//! and never types into any of them. The words are in `signals.json`, in English and Spanish.
//!
//! Text counts only inside a dialog, or in the address, so a post that says "enter the code"
//! is not a stop. The one exception is the sign-in wall (WhatsApp Web's QR page), which is not
//! a dialog and says so in a few fixed phrases.

use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

use crate::cdp::ResponseNote;

pub const PROBE_JS: &str = include_str!("challenge.js");
const SIGNALS: &str = include_str!("signals.json");

#[derive(Deserialize)]
struct Login {
    url_contains: Vec<String>,
    password_input: bool,
    page_text: Vec<String>,
}

#[derive(Deserialize)]
struct Checkpoint {
    url_contains: Vec<String>,
    dialog_text: Vec<String>,
}

#[derive(Deserialize)]
struct Blocked {
    dialog_text: Vec<String>,
}

#[derive(Deserialize)]
struct Captcha {
    iframe_src_contains: Vec<String>,
}

#[derive(Deserialize)]
struct Signals {
    login: Login,
    checkpoint: Checkpoint,
    blocked: Blocked,
    captcha: Captcha,
    http_status: Vec<u16>,
}

fn signals() -> &'static Signals {
    static S: OnceLock<Signals> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(SIGNALS).expect("signals.json is valid"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Login,
    Checkpoint,
    Captcha,
    /// The site refused or limited the account: a cooldown of hours, not "until cleared".
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub kind: Kind,
    pub reason: String,
}

impl Signal {
    /// A block ends by itself in time; the others wait for the person.
    pub fn is_block(&self) -> bool {
        self.kind == Kind::Blocked
    }
}

fn lower(s: &str) -> String {
    s.to_lowercase().replace('\u{2019}', "'")
}

fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()?
        .host_str()
        .map(|h| h.trim_start_matches("www.").to_ascii_lowercase())
}

/// Whether two addresses are one site: the same host, or hosts sharing their last two labels.
fn same_site(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (host_of(a), host_of(b)) else {
        return false;
    };
    let tail = |h: &str| {
        let labels: Vec<&str> = h.split('.').collect();
        if labels.len() > 2 && h.parse::<std::net::IpAddr>().is_err() {
            labels[labels.len() - 2..].join(".")
        } else {
            h.to_string()
        }
    };
    tail(&a) == tail(&b)
}

/// The signal a page and the blocking responses its action caused show, if any. `probe` is
/// what [`PROBE_JS`] returned. Answers are in the order a person would need them: a block
/// first, then a captcha, a checkpoint, a sign-in.
pub fn detect(probe: &Value, responses: &[ResponseNote]) -> Option<Signal> {
    let s = signals();
    let url = probe["url"].as_str().unwrap_or("");
    for r in responses {
        let site = same_site(&r.url, url);
        let main_or_xhr = matches!(r.kind.as_str(), "Document" | "XHR" | "Fetch");
        if site && main_or_xhr && s.http_status.contains(&r.status) {
            return Some(Signal {
                kind: Kind::Blocked,
                reason: format!("the site answered HTTP {} ({})", r.status, r.kind),
            });
        }
    }
    let url_l = lower(url);
    let dialogs: Vec<String> = probe["dialogs"]
        .as_array()
        .map(|d| d.iter().filter_map(Value::as_str).map(lower).collect())
        .unwrap_or_default();
    let in_dialogs = |phrases: &[String]| -> Option<String> {
        phrases
            .iter()
            .find(|p| dialogs.iter().any(|d| d.contains(&lower(p))))
            .cloned()
    };
    if let Some(p) = in_dialogs(&s.blocked.dialog_text) {
        return Some(Signal {
            kind: Kind::Blocked,
            reason: format!("the site says \"{p}\""),
        });
    }
    let frames = probe["frames"].as_array();
    if let Some(f) = frames.and_then(|f| {
        f.iter().filter_map(Value::as_str).find(|f| {
            let f = f.to_lowercase();
            s.captcha.iframe_src_contains.iter().any(|k| f.contains(k))
        })
    }) {
        let host = host_of(f).unwrap_or_default();
        return Some(Signal {
            kind: Kind::Captcha,
            reason: format!("a captcha is asked ({host})"),
        });
    }
    if let Some(u) = s
        .checkpoint
        .url_contains
        .iter()
        .find(|u| url_l.contains(*u))
    {
        return Some(Signal {
            kind: Kind::Checkpoint,
            reason: format!("the site asks to verify the account ({u})"),
        });
    }
    if let Some(p) = in_dialogs(&s.checkpoint.dialog_text) {
        return Some(Signal {
            kind: Kind::Checkpoint,
            reason: format!("the site asks to verify the account (\"{p}\")"),
        });
    }
    if s.login.url_contains.iter().any(|u| url_l.contains(u)) {
        return Some(Signal {
            kind: Kind::Login,
            reason: "the account is signed out: the page asks to sign in".into(),
        });
    }
    if s.login.password_input && probe["password"].as_bool() == Some(true) {
        return Some(Signal {
            kind: Kind::Login,
            reason: "the account is signed out: the page asks for a password".into(),
        });
    }
    let text = lower(probe["text"].as_str().unwrap_or(""));
    if s.login.page_text.iter().any(|p| text.contains(&lower(p))) {
        return Some(Signal {
            kind: Kind::Login,
            reason: "the account is signed out: the page shows a QR code to link a phone".into(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn probe(url: &str) -> Value {
        json!({ "url": url, "password": false, "dialogs": [], "frames": [], "text": "" })
    }

    fn note(status: u16, url: &str, kind: &str) -> ResponseNote {
        ResponseNote {
            session: "s".into(),
            status,
            url: url.into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn signals_json_parses_and_has_both_languages() {
        let s = signals();
        assert!(s.login.page_text.iter().any(|p| p.contains("teléfono")));
        assert!(s.login.page_text.iter().any(|p| p.contains("your phone")));
        assert!(s
            .checkpoint
            .dialog_text
            .iter()
            .any(|p| p.contains("ingresa el código")));
        assert!(s
            .blocked
            .dialog_text
            .iter()
            .any(|p| p.contains("try again later")));
        assert!(s
            .blocked
            .dialog_text
            .iter()
            .any(|p| p.contains("inténtalo más tarde")));
    }

    #[test]
    fn a_login_address_a_password_field_or_a_qr_page_is_a_login() {
        let a = detect(&probe("https://www.instagram.com/accounts/login/"), &[]).unwrap();
        assert_eq!(a.kind, Kind::Login);
        let mut p = probe("https://x.test/");
        p["password"] = json!(true);
        assert_eq!(detect(&p, &[]).unwrap().kind, Kind::Login);
        let mut wa = probe("https://web.whatsapp.com/");
        wa["text"] = json!("Use WhatsApp on your phone to scan");
        assert_eq!(detect(&wa, &[]).unwrap().kind, Kind::Login);
        wa["text"] = json!("Usá WhatsApp en tu teléfono");
        assert_eq!(detect(&wa, &[]).unwrap().kind, Kind::Login);
    }

    #[test]
    fn a_checkpoint_by_address_or_by_a_dialog_but_never_by_a_post() {
        assert_eq!(
            detect(&probe("https://www.instagram.com/challenge/abc/"), &[])
                .unwrap()
                .kind,
            Kind::Checkpoint
        );
        assert_eq!(
            detect(
                &probe("https://www.instagram.com/accounts/two_factor_login/"),
                &[]
            )
            .unwrap()
            .kind,
            Kind::Checkpoint
        );
        let mut p = probe("https://www.instagram.com/p/1/");
        p["dialogs"] = json!(["Confirmá que sos vos. Ingresá el código que te enviamos"]);
        assert_eq!(detect(&p, &[]).unwrap().kind, Kind::Checkpoint);
        let mut post = probe("https://www.instagram.com/p/1/");
        post["text"] =
            json!("Enter the code to win! confirm it's you try again later action blocked");
        assert_eq!(
            detect(&post, &[]),
            None,
            "text outside a dialog is not a signal"
        );
    }

    #[test]
    fn a_blocked_dialog_in_either_language_is_a_block() {
        for text in [
            "Action Blocked. We limit how often",
            "Inténtalo más tarde",
            "Try again later",
        ] {
            let mut p = probe("https://www.instagram.com/");
            p["dialogs"] = json!([text]);
            assert!(detect(&p, &[]).unwrap().is_block(), "{text}");
        }
    }

    #[test]
    fn a_captcha_frame_stops() {
        let mut p = probe("https://x.test/");
        p["frames"] = json!(["https://www.google.com/recaptcha/api2/anchor?k=1"]);
        assert_eq!(detect(&p, &[]).unwrap().kind, Kind::Captcha);
        p["frames"] = json!(["https://client-api.arkoselabs.com/fc/gc/"]);
        assert_eq!(detect(&p, &[]).unwrap().kind, Kind::Captcha);
        p["frames"] = json!(["https://www.youtube.com/embed/x"]);
        assert_eq!(detect(&p, &[]), None);
    }

    #[test]
    fn a_403_or_429_of_the_site_blocks_and_one_of_a_third_party_does_not() {
        let p = probe("https://www.instagram.com/");
        let xhr = note(403, "https://www.instagram.com/api/v1/x", "XHR");
        assert!(detect(&p, &[xhr]).unwrap().is_block());
        let subdomain = note(429, "https://i.instagram.com/api/v1/x", "Fetch");
        assert!(detect(&p, &[subdomain]).unwrap().is_block());
        let doc = note(403, "https://www.instagram.com/", "Document");
        assert!(detect(&p, &[doc]).unwrap().is_block());
        assert_eq!(
            detect(&p, &[note(403, "https://ads.example.com/t", "XHR")]),
            None
        );
        assert_eq!(
            detect(&p, &[note(403, "https://www.instagram.com/a.png", "Image")]),
            None
        );
    }

    #[test]
    fn loopback_hosts_compare_whole() {
        assert!(same_site("http://127.0.0.1:1/a", "http://127.0.0.1:2/b"));
        assert!(!same_site("http://127.0.0.1/a", "http://127.0.0.2/b"));
    }
}
