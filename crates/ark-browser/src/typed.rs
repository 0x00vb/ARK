//! The passwords ARK typed since this process started. Nothing a browser tool gives back holds
//! one (ADR 0179): a string that does, once spaces, case and percent escapes are set aside, is
//! replaced as a whole. A page that rewrites a value some other way is not caught.

use std::sync::Mutex;

use serde_json::Value;

pub(crate) const HIDDEN: &str = "[hidden: it held a kept password]";

#[derive(Default)]
pub(crate) struct Typed(Mutex<Vec<String>>);

fn flat(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_whitespace() && !matches!(c, '\u{200b}'..='\u{200d}' | '\u{feff}' | '\u{ad}')
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = bytes
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match escaped {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Typed {
    pub(crate) fn note(&self, value: &str) {
        let mut all = self.0.lock().unwrap();
        let value = match flat(value) {
            flat if flat.is_empty() => value.to_string(),
            flat => flat,
        };
        if !all.contains(&value) {
            all.push(value);
        }
    }

    pub(crate) fn any(&self) -> bool {
        !self.0.lock().unwrap().is_empty()
    }

    pub(crate) fn in_text(&self, text: &str) -> bool {
        let all = self.0.lock().unwrap();
        if all.is_empty() {
            return false;
        }
        [
            flat(text),
            flat(&decoded(text)),
            flat(&decoded(&text.replace('+', " "))),
        ]
        .iter()
        .any(|form| all.iter().any(|value| form.contains(value.as_str())))
    }

    pub(crate) fn in_value(&self, value: &Value) -> bool {
        match value {
            Value::String(s) => self.in_text(s),
            Value::Array(all) => all.iter().any(|v| self.in_value(v)),
            Value::Object(all) => all.values().any(|v| self.in_value(v)),
            _ => false,
        }
    }

    pub(crate) fn hide(&self, value: &mut Value) {
        match value {
            Value::String(s) if self.in_text(s) => *s = HIDDEN.into(),
            Value::Array(all) => all.iter_mut().for_each(|v| self.hide(v)),
            Value::Object(all) => all.values_mut().for_each(|v| self.hide(v)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_typed_value_is_hidden_however_a_page_spells_it() {
        let typed = Typed::default();
        typed.note("Pa ss&word+1");
        for shown in [
            "your password is Pa ss&word+1.",
            "PA SS&WORD+1",
            "P a s s & w o r d + 1",
            "https://a.test/?p=Pa%20ss%26word%2B1",
            "https://a.test/?p=Pa+ss%26word%2B1",
            "Pa\nss\u{200b}&word+1",
        ] {
            let mut v = json!({ "a": [shown, "fine"], "n": 1 });
            typed.hide(&mut v);
            assert_eq!(v, json!({ "a": [HIDDEN, "fine"], "n": 1 }), "{shown}");
        }
        assert!(!typed.in_text("pass word"));
    }
}
