//! The terminal side of an approval. The runtime's [`ApprovalGate`] decides *when* to ask and
//! remembers grants; `ark-interact`'s channel approver, or a runtime's events, carry the
//! question here ([`Question`]). This module only draws a [`Menu`] and returns the person's
//! pick.
//!
//! [`ApprovalGate`]: ark_sdk::prelude::ApprovalGate

use ark_sdk::prelude::{ApprovalDecision, ApprovalRequest};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::chat::Question;
use crate::theme::Theme;

/// What a key press did to the menu.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MenuKey {
    Redraw,
    Ignore,
    Decide(ApprovalDecision),
    /// Deny and stop the whole turn (Ctrl+C).
    DenyAndCancel,
}

/// The approval prompt: the choices `ark_interact::approval_choices` gives (usually allow
/// once, allow for the session, deny), arrow keys or a shortcut to pick.
pub(crate) struct Menu {
    pub question: Option<Question>,
    pub selected: usize,
    pub lines: usize,
}

impl Menu {
    pub(crate) fn new(question: Question) -> Self {
        Menu {
            question: Some(question),
            selected: 0,
            lines: 0,
        }
    }

    /// The question's id at the runtime that asked it, while it waits.
    pub(crate) fn id(&self) -> Option<u64> {
        self.question.as_ref().map(|q| q.id)
    }

    fn choices(&self) -> Vec<ark_interact::Choice> {
        self.request()
            .map(ark_interact::approval_choices)
            .unwrap_or_default()
    }

    pub(crate) fn key(&mut self, k: KeyEvent) -> MenuKey {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let choices = self.choices();
        let n = choices.len().max(1);
        let offered = |d: ApprovalDecision| {
            if choices.iter().any(|c| c.decision == d) {
                MenuKey::Decide(d)
            } else {
                MenuKey::Ignore
            }
        };
        match k.code {
            KeyCode::Char('c') if ctrl => MenuKey::DenyAndCancel,
            KeyCode::Up | KeyCode::BackTab => {
                self.selected = (self.selected + n - 1) % n;
                MenuKey::Redraw
            }
            KeyCode::Down | KeyCode::Tab => {
                self.selected = (self.selected + 1) % n;
                MenuKey::Redraw
            }
            KeyCode::Char('k') => self.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
            KeyCode::Char('j') => self.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
            KeyCode::Enter => choices
                .get(self.selected)
                .map_or(MenuKey::Ignore, |c| MenuKey::Decide(c.decision)),
            KeyCode::Char(d @ '1'..='9') => choices
                .get(d as usize - '1' as usize)
                .map_or(MenuKey::Ignore, |c| MenuKey::Decide(c.decision)),
            KeyCode::Char('y') => offered(ApprovalDecision::AllowOnce),
            KeyCode::Char('a') => offered(ApprovalDecision::AllowAlways),
            KeyCode::Char('n') | KeyCode::Esc => MenuKey::Decide(ApprovalDecision::Deny),
            _ => MenuKey::Ignore,
        }
    }

    /// Send the decision back to the gate.
    pub(crate) fn answer(&mut self, d: ApprovalDecision) {
        if let Some(q) = self.question.take() {
            q.answer(d);
        }
    }

    pub(crate) fn request(&self) -> Option<&ApprovalRequest> {
        self.question.as_ref().map(|q| &q.request)
    }

    /// The menu as lines, ready to print.
    pub(crate) fn render(&self, theme: &Theme) -> Vec<String> {
        let Some(q) = &self.question else {
            return Vec::new();
        };
        let req = &q.request;
        let labels: Vec<String> = ark_interact::approval_choices(req)
            .into_iter()
            .map(|c| match c.hint {
                Some(h) => format!("{} {}", c.label, theme.dim(&format!("({h})"))),
                None => c.label,
            })
            .collect();
        let mut lines = vec![
            String::new(),
            format!(
                "{} {}",
                theme.yellow(&theme.glyphs.warn),
                theme.bold(&ark_interact::approval_title(req))
            ),
            String::new(),
            format!("    {}", theme.accented(&q.line)),
            format!("    {}", theme.dim(&req.summary)),
            String::new(),
        ];
        for (i, label) in labels.iter().enumerate() {
            let marker = if i == self.selected {
                theme.accented("›")
            } else {
                " ".into()
            };
            let text = if i == self.selected {
                theme.bold(label)
            } else {
                label.clone()
            };
            lines.push(format!(
                "  {marker} {} {text}",
                theme.dim(&format!("{}.", i + 1))
            ));
        }
        lines.push(theme.dim("    ↑/↓ to choose · enter to confirm · esc to deny"));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::ChannelApprover;
    use ark_sdk::prelude::ark_core::RiskTier;
    use ark_sdk::prelude::Approver;
    use std::sync::Arc;

    fn request() -> ApprovalRequest {
        ApprovalRequest {
            invocation: None,
            project: None,
            action: "manuscript.save".into(),
            summary: "write text to a chapter".into(),
            risk: RiskTier::Mutate,
            input: serde_json::json!({ "file": "ch4.md" }),
            class: "manuscript.save".into(),
            preview: "manuscript.save(file=\"ch4.md\")".into(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        }
    }

    /// A menu wired to a real approver, and the task waiting for its answer.
    async fn menu() -> (Menu, tokio::task::JoinHandle<ApprovalDecision>) {
        let (approver, mut rx) = ChannelApprover::channel();
        let approver = Arc::new(approver);
        let task = tokio::spawn(async move { approver.decide(&request()).await });
        let pending = rx.recv().await.unwrap();
        let line = "manuscript.save(file=\"ch4.md\")".to_string();
        (Menu::new(Question::local(pending, line)), task)
    }

    #[tokio::test]
    async fn arrows_move_and_enter_confirms() {
        let (mut m, task) = menu().await;
        assert_eq!(
            m.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
            MenuKey::Redraw
        );
        let MenuKey::Decide(d) = m.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) else {
            panic!()
        };
        assert_eq!(d, ApprovalDecision::Deny);
        m.answer(d);
        assert_eq!(task.await.unwrap(), ApprovalDecision::Deny);
    }

    #[tokio::test]
    async fn shortcuts_and_escape() {
        let (mut m, _task) = menu().await;
        assert_eq!(
            m.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE)),
            MenuKey::Decide(ApprovalDecision::AllowOnce)
        );
        assert_eq!(
            m.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            MenuKey::Decide(ApprovalDecision::Deny)
        );
        assert_eq!(
            m.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            MenuKey::DenyAndCancel
        );
        assert_eq!(
            m.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
            MenuKey::Redraw
        );
        assert_eq!(m.selected, 2, "up from the top wraps to Always allow this");
    }

    #[tokio::test]
    async fn a_request_to_connect_offers_connect_or_not_now() {
        let (approver, mut rx) = ChannelApprover::channel();
        let approver = Arc::new(approver);
        let mut req = request();
        req.action = "acquire_capability".into();
        req.class = "acquire_capability:mail".into();
        req.summary = "Connect Google so ARK can send email from your account.".into();
        let task = tokio::spawn(async move { approver.decide(&req).await });
        let mut m = Menu::new(Question::local(
            rx.recv().await.unwrap(),
            "Connect Mail".into(),
        ));
        let text = m.render(&Theme::default().with_color(false)).join("\n");
        assert!(text.contains("ARK needs this to finish:"), "{text}");
        assert!(
            text.contains("› 1. Connect") && text.contains("2. Not now"),
            "{text}"
        );
        assert!(!text.contains("session"), "{text}");
        assert_eq!(
            m.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)),
            MenuKey::Ignore,
            "there is no lasting grant to give"
        );
        let MenuKey::Decide(d) = m.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) else {
            panic!()
        };
        m.answer(d);
        assert_eq!(task.await.unwrap(), ApprovalDecision::AllowOnce);
    }

    #[tokio::test]
    async fn a_one_off_command_is_numbered_one_and_two() {
        let (approver, mut rx) = ChannelApprover::channel();
        let approver = Arc::new(approver);
        let mut req = request();
        req.action = "process.start".into();
        req.class = "process.start:git status; df -h@".into();
        req.input = serde_json::json!({ "command": "git status; df -h" });
        let task = tokio::spawn(async move { approver.decide(&req).await });
        let mut m = Menu::new(Question::local(
            rx.recv().await.unwrap(),
            "git status; df -h".into(),
        ));
        let text = m.render(&Theme::default().with_color(false)).join("\n");
        assert!(
            text.contains("1. Allow") && text.contains("2. Not now"),
            "{text}"
        );
        assert!(!text.contains("3.") && !text.contains("Always"), "{text}");
        for key in ['a', '3'] {
            let press = KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE);
            assert_eq!(m.key(press), MenuKey::Ignore, "{key}");
        }
        let second = KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE);
        assert_eq!(m.key(second), MenuKey::Decide(ApprovalDecision::Deny));
        task.abort();
    }

    #[tokio::test]
    async fn render_shows_call_and_choices() {
        let (m, _task) = menu().await;
        let theme = Theme::default().with_color(false);
        let text = m.render(&theme).join("\n");
        assert!(text.contains("ARK wants to:"));
        assert!(text.contains("manuscript.save(file=\"ch4.md\")"));
        assert!(text.contains("› 1. Allow"));
        assert!(text.contains("2. Not now"));
        assert!(text.contains("3. Always allow this"));
        assert!(!text.contains("session"));
    }
}
