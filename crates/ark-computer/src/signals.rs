//! What on a screen needs the person, and what a click must not press (ADR 0157).
//!
//! A run nobody watches stops when a window asks for a pairing code, a login, a verification
//! code or a captcha, and never presses a button that deletes, removes or logs out. The phrases
//! are data (`signals.json`, English and Spanish). They are matched on short texts only: the
//! window's title and its controls, not the long messages a chat holds.

use serde::Deserialize;
use serde_json::Value;
use std::sync::OnceLock;

/// Texts longer than this are conversation, not interface.
const SHORT: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Qr,
    Login,
    TwoFactor,
    Captcha,
}

impl Stop {
    /// Why the person is needed, in a sentence.
    pub fn reason(self, app: &str) -> String {
        match self {
            Stop::Qr => format!("{app} is asking to scan the QR code"),
            Stop::Login => format!("{app} is asking to log in"),
            Stop::TwoFactor => format!("{app} is asking for a verification code"),
            Stop::Captcha => format!("{app} is showing a captcha"),
        }
    }
}

#[derive(Deserialize)]
struct Lists {
    stop: StopLists,
    destructive: Vec<String>,
}

#[derive(Deserialize)]
struct StopLists {
    qr: Vec<String>,
    login: Vec<String>,
    two_factor: Vec<String>,
    captcha: Vec<String>,
}

struct Folded {
    stops: Vec<(Stop, Vec<String>)>,
    destructive: Vec<String>,
}

fn lists() -> &'static Folded {
    static LISTS: OnceLock<Folded> = OnceLock::new();
    LISTS.get_or_init(|| {
        let raw: Lists = serde_json::from_str(include_str!("signals.json"))
            .expect("signals.json is checked by the tests");
        let fold_all = |v: Vec<String>| v.iter().map(|p| fold(p)).collect::<Vec<_>>();
        Folded {
            stops: vec![
                (Stop::Qr, fold_all(raw.stop.qr)),
                (Stop::Login, fold_all(raw.stop.login)),
                (Stop::TwoFactor, fold_all(raw.stop.two_factor)),
                (Stop::Captcha, fold_all(raw.stop.captcha)),
            ],
            destructive: fold_all(raw.destructive),
        }
    })
}

/// Lower case, no accents, straight apostrophes, single spaces.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        out.push(match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            '’' | '‘' | '`' => '\'',
            c if c.is_whitespace() => ' ',
            c => c,
        });
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first stop signal among these texts, QR before login before a code before a captcha.
pub fn stop_in<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<Stop> {
    let folded: Vec<String> = texts
        .into_iter()
        .filter(|t| t.chars().count() <= SHORT)
        .map(fold)
        .collect();
    lists().stops.iter().find_map(|(stop, phrases)| {
        folded
            .iter()
            .any(|text| phrases.iter().any(|p| text.contains(p.as_str())))
            .then_some(*stop)
    })
}

/// Whether a control's name says it deletes, removes or logs out: the phrase alone, or at the
/// start of the name (`Delete chat`, `Remove from list`).
pub fn destructive(name: &str) -> bool {
    let name = fold(name);
    let name = name.trim_matches(|c: char| !c.is_alphanumeric());
    lists().destructive.iter().any(|p| {
        name == p
            || name
                .strip_prefix(p.as_str())
                .is_some_and(|rest| rest.starts_with(' '))
    })
}

/// The stop signal in what `computer.look` returned: its window and the names and values of
/// its controls, and its text lines.
pub fn stop_in_look(output: &Value) -> Option<Stop> {
    let mut texts: Vec<&str> = Vec::new();
    texts.extend(output["window"].as_str());
    texts.extend(output["text"].as_str().into_iter().flat_map(str::lines));
    for element in output["elements"].as_array().into_iter().flatten() {
        texts.extend(element["name"].as_str());
        texts.extend(element["value"].as_str());
        texts.extend(element["description"].as_str());
    }
    stop_in(texts)
}

/// Whether the control that has the keyboard focus in what `computer.look` returned is a
/// destructive one: a key that presses it would press it.
pub fn destructive_focus(output: &Value) -> bool {
    output["elements"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|e| e["focused"] == true && e["name"].as_str().is_some_and(destructive))
}

/// Whether a key list presses a shortcut that quits, closes or deletes.
pub fn destructive_keys(keys: &str) -> bool {
    keys.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|combo| !combo.is_empty())
        .any(|combo| {
            let parts: Vec<String> = combo.split('+').map(|p| p.trim().to_lowercase()).collect();
            let command = parts
                .iter()
                .any(|p| matches!(p.as_str(), "cmd" | "command" | "⌘" | "super" | "meta"));
            command
                && parts
                    .last()
                    .is_some_and(|k| matches!(k.as_str(), "q" | "w" | "delete" | "backspace"))
        })
}

/// Whether a key list presses the focused control (`return`, `enter`, `space`) with no modifier.
pub fn presses_focus(keys: &str) -> bool {
    keys.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|combo| !combo.is_empty())
        .any(|combo| matches!(combo.to_lowercase().as_str(), "return" | "enter" | "space"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_parse_and_every_phrase_is_already_folded() {
        let lists = lists();
        assert_eq!(lists.stops.len(), 4);
        for (_, phrases) in &lists.stops {
            assert!(!phrases.is_empty());
        }
        let raw: Lists = serde_json::from_str(include_str!("signals.json")).unwrap();
        for phrase in raw
            .stop
            .qr
            .iter()
            .chain(&raw.stop.login)
            .chain(&raw.stop.two_factor)
            .chain(&raw.stop.captcha)
            .chain(&raw.destructive)
        {
            assert_eq!(
                &fold(phrase),
                phrase,
                "write `{phrase}` lower case, no accents"
            );
        }
    }

    #[test]
    fn keys_that_quit_close_or_delete_are_found_in_any_spelling() {
        for keys in [
            "cmd+q",
            "Cmd+W",
            "command+delete",
            "shift+cmd+q",
            "cmd+backspace",
            "return cmd+q",
        ] {
            assert!(destructive_keys(keys), "{keys}");
        }
        for keys in [
            "return",
            "cmd+s",
            "cmd+shift+n",
            "tab",
            "cmd+a cmd+c",
            "delete",
        ] {
            assert!(!destructive_keys(keys), "{keys}");
        }
    }

    #[test]
    fn a_destructive_name_is_the_phrase_or_starts_with_it() {
        for name in [
            "Delete",
            "Eliminar",
            "Remove",
            "Log out",
            "Cerrar sesión",
            "Vaciar chat",
            "Delete chat…",
            "Remove from list",
        ] {
            assert!(destructive(name), "{name}");
        }
        for name in ["Deleted items", "Send", "Open", "Reminders", ""] {
            assert!(!destructive(name), "{name}");
        }
    }

    #[test]
    fn long_texts_are_conversation_and_stop_nothing() {
        let message = format!("{} scan the QR code", "hola ".repeat(40));
        assert_eq!(stop_in([message.as_str()]), None);
        assert_eq!(stop_in(["Scan the QR code"]), Some(Stop::Qr));
    }
}
