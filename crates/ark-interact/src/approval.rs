//! Carrying approval questions from the runtime to a person and back. The runtime's
//! [`ApprovalGate`] decides *when* to ask and remembers grants; [`ChannelApprover`] only moves
//! each question to whichever front-end is listening. The terminal draws a menu, the GUI draws
//! a card; both answer through [`PendingApproval::answer`].
//!
//! [`ApprovalGate`]: ark_sdk::prelude::ApprovalGate

use ark_sdk::prelude::ark_runtime::per_agent::SIGN_IN_GRANT;
use ark_sdk::prelude::{ApprovalDecision, ApprovalRequest, Approver};
use tokio::sync::{mpsc, oneshot};

/// The question's headline, the same in every front-end: who asks, and for which task.
pub fn approval_title(req: &ApprovalRequest) -> String {
    approval_title_as(req, req.agent.as_deref())
}

/// The headline with the asking agent named `agent`: the title the person gave it, which the
/// request does not carry (it has the agent's name).
pub fn approval_title_as(req: &ApprovalRequest, agent: Option<&str>) -> String {
    // The same call was under way when the work stopped (ADR 0048): the question is whether to
    // make it again, not whether to make it.
    if req.cut_short {
        return CUT_SHORT_TITLE.into();
    }
    if req.action == "acquire_capability" {
        return match agent {
            Some(a) => format!("{a} needs this to finish:"),
            None => "ARK needs this to finish:".into(),
        };
    }
    // One answer lets it use the computer for the rest of the turn: the question says so, and
    // its first step follows.
    let what = if req.class == COMPUTER {
        " use your computer"
    } else {
        ""
    };
    match agent {
        Some(a) => format!("{a} wants to{what}:"),
        None => format!("ARK wants to{what}:"),
    }
}

/// The approval class every Computer action shares (`ark_computer::GRANT`).
const COMPUTER: &str = "computer";

/// The headline of a change asked again because it was cut short.
pub const CUT_SHORT_TITLE: &str = "This was cut short and may already have happened. Do it again?";

/// One answer a person can give, as both front-ends show it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Choice {
    pub label: String,
    pub decision: ApprovalDecision,
    /// A short note beside the label (what "for this session" covers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The answer a key press lands on: no other answer is marked as the default. A request that
    /// lists what it changes is never answered by a stray Enter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub safe_default: bool,
}

/// The answers to offer, in order; the first is the default. A request to connect a capability
/// gets "Connect" and "Not now": connecting is one sign-in, not a grant to remember.
pub fn approval_choices(req: &ApprovalRequest) -> Vec<Choice> {
    let choice = |label: &str, decision, hint: Option<String>| Choice {
        label: label.into(),
        decision,
        hint,
        safe_default: false,
    };
    if req.action == "acquire_capability" {
        // A source words its question ("Connect Google", "Install Node.js"); its first word is
        // the yes. A question no source worded keeps "Connect".
        let first = req.preview.split_whitespace().next();
        let yes = if req.input["failed"].is_string() {
            "Try again"
        } else {
            first.filter(|w| !w.contains('(')).unwrap_or("Connect")
        };
        return vec![
            choice(yes, ApprovalDecision::AllowOnce, None),
            choice("Not now", ApprovalDecision::Deny, None),
        ];
    }
    // It may already have happened: not doing it again is the default.
    if req.cut_short {
        return vec![
            choice("Skip", ApprovalDecision::Deny, None),
            choice("Do it again", ApprovalDecision::AllowOnce, None),
        ];
    }
    // Two answers: Allow and Not now. A lasting yes is the small third choice, "Always allow
    // this", never a default. The computer is asked once a turn, when an agent first takes it:
    // its yes covers the rest of the turn and is never remembered. Stop in the window takes it
    // back. A call that asks each time has nothing to remember either, and a command written for
    // one time would be remembered for nothing.
    let mut choices = vec![
        choice("Allow", ApprovalDecision::AllowOnce, None),
        Choice {
            safe_default: !req.items.is_empty(),
            ..choice("Not now", ApprovalDecision::Deny, None)
        },
    ];
    if req.class != COMPUTER && !req.ask_each_time && !req.is_one_off() {
        // A grant narrower than the action names what it covers: one command. The question
        // above already shows which.
        let what = grant_scope(req).unwrap_or_else(|| "this".into());
        let label = match req.class.split_once(':') {
            Some((SIGN_IN_GRANT, _)) => "Always for this agent".into(),
            _ => format!("Always allow {what}"),
        };
        choices.push(choice(
            &label,
            ApprovalDecision::AllowAlways,
            Some("until you remove it in /grants".into()),
        ));
    }
    choices
}

/// What a lasting answer covers when a grant is narrower than the action, as a button names
/// it: `this command` for a process. `None`: the action.
pub fn grant_scope(req: &ApprovalRequest) -> Option<String> {
    match req.class.split_once(':') {
        Some(("process.start", _)) => Some("this command".into()),
        _ => None,
    }
}

/// A question waiting for a person. Dropping it answers "deny".
pub struct PendingApproval {
    pub request: ApprovalRequest,
    reply: oneshot::Sender<ApprovalDecision>,
}

impl PendingApproval {
    pub fn answer(self, d: ApprovalDecision) {
        let _ = self.reply.send(d);
    }
    /// Nobody waits for this answer any more: it was answered another way (from another
    /// client, through the task that keeps it) or its turn ended.
    pub fn is_closed(&self) -> bool {
        self.reply.is_closed()
    }
    /// Resolves when the turn stops waiting for this answer.
    pub async fn closed(&mut self) {
        self.reply.closed().await
    }
}

/// An [`Approver`] that forwards every question over a channel.
pub struct ChannelApprover {
    tx: mpsc::UnboundedSender<PendingApproval>,
}

impl ChannelApprover {
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<PendingApproval>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (ChannelApprover { tx }, rx)
    }
}

#[async_trait::async_trait]
impl Approver for ChannelApprover {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        let (reply, answer) = oneshot::channel();
        if self
            .tx
            .send(PendingApproval {
                request: request.clone(),
                reply,
            })
            .is_err()
        {
            return ApprovalDecision::Deny;
        }
        // A dropped question (turn cancelled, front-end gone) is a "no".
        answer.await.unwrap_or(ApprovalDecision::Deny)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_sdk::prelude::RiskTier;

    fn req() -> ApprovalRequest {
        ApprovalRequest {
            invocation: None,
            project: None,
            action: "notes.save".into(),
            summary: "save".into(),
            risk: RiskTier::Mutate,
            input: serde_json::json!({}),
            class: "notes.save".into(),
            preview: "notes.save()".into(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        }
    }

    #[tokio::test]
    async fn answers_travel_back_and_drops_deny() {
        let (approver, mut rx) = ChannelApprover::channel();
        let approver = std::sync::Arc::new(approver);
        let a2 = approver.clone();
        let task = tokio::spawn(async move { a2.decide(&req()).await });
        rx.recv()
            .await
            .unwrap()
            .answer(ApprovalDecision::AllowSession);
        assert_eq!(task.await.unwrap(), ApprovalDecision::AllowSession);

        let task = tokio::spawn(async move { approver.decide(&req()).await });
        drop(rx.recv().await.unwrap());
        assert_eq!(task.await.unwrap(), ApprovalDecision::Deny);
    }

    /// A question answered another way while it sat in the channel (the terminal between turns,
    /// answered with `/waiting`) says so, and a front-end skips it instead of asking again.
    #[tokio::test]
    async fn a_question_nobody_waits_for_is_closed() {
        let (approver, mut rx) = ChannelApprover::channel();
        let ask = tokio::spawn(async move { approver.decide(&req()).await });
        let p = rx.recv().await.unwrap();
        assert!(!p.is_closed());
        ask.abort();
        let _ = ask.await;
        assert!(p.is_closed());
    }

    /// A grant narrower than the action names it on the button; the question says which.
    #[test]
    fn a_change_cut_short_asks_whether_to_do_it_again_and_skipping_is_the_default() {
        let mut r = req();
        r.cut_short = true;
        r.ask_each_time = true;
        assert_eq!(approval_title(&r), CUT_SHORT_TITLE);
        let choices = approval_choices(&r);
        assert_eq!(
            choices
                .iter()
                .map(|c| (c.label.as_str(), c.decision))
                .collect::<Vec<_>>(),
            [
                ("Skip", ApprovalDecision::Deny),
                ("Do it again", ApprovalDecision::AllowOnce)
            ]
        );
    }

    #[test]
    fn a_narrow_grant_names_what_it_covers_on_its_button() {
        let labels = |r: &ApprovalRequest| {
            approval_choices(r)
                .into_iter()
                .map(|c| c.label)
                .collect::<Vec<_>>()
        };
        let mut app = req();
        app.action = "computer.click".into();
        app.class = COMPUTER.into();
        app.ask_each_time = true;
        app.input = serde_json::json!({ "app": "WhatsApp", "ref": 3, "name": "Send" });
        assert_eq!(approval_title(&app), "ARK wants to use your computer:");
        assert_eq!(
            approval_choices(&app)
                .into_iter()
                .map(|c| (c.label, c.decision))
                .collect::<Vec<_>>(),
            [
                ("Allow".to_string(), ApprovalDecision::AllowOnce),
                ("Not now".to_string(), ApprovalDecision::Deny)
            ]
        );
        let mut cmd = req();
        cmd.class = "process.start:npm run dev@".into();
        assert_eq!(
            labels(&cmd),
            ["Allow", "Not now", "Always allow this command"]
        );
        let mut each = req();
        each.ask_each_time = true;
        assert_eq!(labels(&each), ["Allow", "Not now"]);
    }

    #[test]
    fn a_one_off_command_offers_no_lasting_yes() {
        let offered = |command: &str| {
            let mut r = req();
            r.action = "process.start".into();
            r.class = format!("process.start:{command}@");
            r.input = serde_json::json!({ "command": command });
            approval_choices(&r)
                .into_iter()
                .map(|c| c.label)
                .collect::<Vec<_>>()
        };
        for command in ["npm run dev", "npx tsc --noEmit"] {
            assert_eq!(
                offered(command),
                ["Allow", "Not now", "Always allow this command"],
                "{command}"
            );
        }
        for command in [
            "df -h ~; git status --short",
            "python3 -c \"print('ok')\"",
            "cat <<EOF > a.txt\nhello\nEOF",
        ] {
            assert_eq!(offered(command), ["Allow", "Not now"], "{command}");
        }
    }

    /// Two answers and a small lasting one, in plain words: no "session" (live audit L7).
    #[test]
    fn an_approval_offers_allow_and_not_now_with_always_as_the_small_third() {
        assert_eq!(
            approval_choices(&req())
                .into_iter()
                .map(|c| (c.label, c.decision))
                .collect::<Vec<_>>(),
            [
                ("Allow".to_string(), ApprovalDecision::AllowOnce),
                ("Not now".to_string(), ApprovalDecision::Deny),
                (
                    "Always allow this".to_string(),
                    ApprovalDecision::AllowAlways
                )
            ]
        );
    }

    /// A request that lists what it changes has no key default: Not now is the answer a key
    /// press lands on, and the others are not marked.
    #[test]
    fn a_request_that_lists_what_it_changes_defaults_to_not_now() {
        use ark_sdk::prelude::ark_core::ApprovalItem;
        let mut listed = req();
        listed.ask_each_time = true;
        assert!(approval_choices(&listed).iter().all(|c| !c.safe_default));
        listed.items = vec![ApprovalItem {
            agent: "redagro-cmo".into(),
            title: String::new(),
            look: String::new(),
            place: None,
            chats: Vec::new(),
            more: 0,
            note: None,
        }];
        let safe: Vec<_> = approval_choices(&listed)
            .into_iter()
            .map(|c| (c.label, c.safe_default))
            .collect();
        assert_eq!(
            safe,
            [("Allow".to_string(), false), ("Not now".to_string(), true)]
        );
    }
}
