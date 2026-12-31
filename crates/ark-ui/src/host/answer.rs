//! Answering an approval: the one function for the window, a chat card and a ticket.

use ark_interact::ark_orchestrate::{OrchError, Orchestrator, TaskRecord};
use ark_interact::ark_sdk::prelude::ark_runtime::learn::Signal;
use ark_interact::ark_sdk::prelude::ark_runtime::per_agent::{serving_peer, SIGN_IN_GRANT};
use ark_interact::ark_sdk::prelude::{ApprovalDecision, ApprovalRequest};
use ark_protocol::MutationRequest;
use serde_json::{json, Value};

use super::install::{from_away, sign_in_is_here, Watch};
use super::{ClientMutationError, Host};

/// Which question is answered.
pub(super) enum Asked<'a> {
    /// A run here waits on it.
    Live(u64),
    /// A task keeps it.
    Kept(&'a str),
}

/// What the question must belong to for this caller to answer it.
pub(super) enum Within<'a> {
    Anywhere,
    /// A run's question of this chat.
    Conversation(&'a str),
    /// A question of these tasks, or of the run in this conversation.
    Ticket {
        orchestrator: &'a Orchestrator,
        tasks: &'a [TaskRecord],
        conversation: Option<&'a str>,
    },
}

/// A sign-in with a kept login is answered on this computer or by the person's own signed-in
/// client, never by another computer's hub or team (ADR 0179).
fn answered_here(class: Option<&str>) -> anyhow::Result<()> {
    anyhow::ensure!(
        !serving_peer() || !class.is_some_and(|c| c.starts_with(SIGN_IN_GRANT)),
        "a sign-in with a kept login is answered on this computer"
    );
    Ok(())
}

fn gone() -> anyhow::Error {
    anyhow::anyhow!("that approval is no longer pending")
}

impl Host {
    /// `attention.answer`: the receipt's status, its words, and words of its own to show.
    pub(super) async fn client_attention_answer(
        self: &std::sync::Arc<Self>,
        request: &MutationRequest,
    ) -> Result<(&'static str, &'static str, Option<String>), ClientMutationError> {
        let id = request
            .target
            .parse::<u64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(request.target.clone()));
        let answer = json!({ "id": id, "decision": request.input["choiceId"] });
        // A client of the protocol is a phone or another computer.
        Ok(match from_away(true, self.call("approve", answer)).await {
            Ok(reply) => {
                let said = reply["installing"].as_str().map(Into::into);
                ("completed", "Recorded", said)
            }
            Err(error)
                if error.chain().any(|cause| {
                    cause.is::<ark_store::StoreError>()
                        || cause.is::<serde_json::Error>()
                        || cause
                            .downcast_ref::<ark_interact::ark_orchestrate::OrchError>()
                            .is_some_and(|error| {
                                matches!(
                                    error,
                                    ark_interact::ark_orchestrate::OrchError::Store(_)
                                        | ark_interact::ark_orchestrate::OrchError::Json(_)
                                )
                            })
                }) =>
            {
                return Err(ClientMutationError::Store(error));
            }
            Err(error) => match error.downcast_ref() {
                // Not from here: the words say where to press it.
                Some(ark_interact::ark_orchestrate::OrchError::NotAllowed(why)) => {
                    ("refused", "", Some(why.clone()))
                }
                _ => {
                    tracing::info!(%error, "approval answer was no longer applicable");
                    ("no_longer_applicable", "Nothing changed", None)
                }
            },
        })
    }

    /// Answer one question, for every caller. A late answer (another client was first) is
    /// refused and teaches nothing.
    pub(super) fn answer_approval(
        &self,
        asked: Asked<'_>,
        within: Within<'_>,
        decision: ApprovalDecision,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        let asked = match asked {
            Asked::Kept(id) => self.install_card(id)?.map_or(Asked::Kept(id), Asked::Live),
            live => live,
        };
        let mut installing = None;
        // The task and approval class a denial is learned for, when a task asked.
        let (asker, id) = match asked {
            Asked::Kept(question) => {
                // Not found, or answered: the card is dead in every window.
                let closed = || self.emit(json!({ "kind": "approval_closed", "id": question }));
                let asker = match &within {
                    Within::Anywhere => self.kept_question(question),
                    Within::Conversation(_) => return Err(gone()),
                    Within::Ticket { tasks, .. } => Some(
                        tasks
                            .iter()
                            .find_map(|task| {
                                let q = task.question.as_ref()?;
                                (q.id == question && q.open())
                                    .then(|| (task.id.clone(), q.request.class.clone()))
                            })
                            .ok_or_else(|| {
                                closed();
                                gone()
                            })?,
                    ),
                };
                answered_here(asker.as_ref().map(|(_, class)| class.as_str()))?;
                let answered = match (within, &asker) {
                    (Within::Ticket { orchestrator, .. }, Some((task, _))) => orchestrator
                        .answer_question(task, question, decision)
                        .map_err(anyhow::Error::from),
                    _ => self.orchs.answer(question, decision),
                };
                answered.inspect_err(|e| {
                    if e.downcast_ref::<OrchError>()
                        .is_none_or(|e| matches!(e, OrchError::AlreadyAnswered))
                    {
                        closed();
                    }
                })?;
                (asker, json!(question))
            }
            Asked::Live(id) => {
                let (shown, reply) = {
                    let mut approvals = self.approvals.lock().unwrap();
                    let (shown, _) = approvals.get(&id).ok_or_else(gone)?;
                    match within {
                        Within::Anywhere => {}
                        Within::Conversation(session) => {
                            anyhow::ensure!(shown["session"].as_str() == Some(session), gone())
                        }
                        Within::Ticket { conversation, .. } => anyhow::ensure!(
                            shown["session"].as_str() == conversation,
                            "that approval belongs to another conversation"
                        ),
                    }
                    answered_here(shown["request"]["class"].as_str())?;
                    if decision == ApprovalDecision::AllowAlways {
                        let request: ApprovalRequest =
                            serde_json::from_value(shown["request"].clone())?;
                        request.check_answer(decision).map_err(anyhow::Error::msg)?;
                    }
                    sign_in_is_here(&shown["request"], decision)?;
                    approvals.remove(&id).ok_or_else(gone)?
                };
                let request = &shown["request"];
                let asker = request["task"]
                    .as_str()
                    .zip(request["class"].as_str())
                    .map(|(task, class)| (task.to_string(), class.to_string()));
                let watch = Watch::of(request, decision);
                self.send_answer(id, &shown, reply, decision)?;
                installing = watch.map(|watch| self.watch_install(id, watch));
                (asker, json!(id))
            }
        };
        if let Some((task, class)) = asker.filter(|_| decision == ApprovalDecision::Deny) {
            let denied = Signal::Denied {
                task: task.clone(),
                class,
            };
            self.learn_in_task(&task, denied);
        }
        self.emit(json!({ "kind": "approval_closed", "id": id }));
        Ok(installing)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ark_interact::ark_orchestrate::{Models, Orchestrator};
    use ark_interact::ark_sdk::prelude::ark_model::MockProvider;
    use ark_interact::ark_sdk::prelude::ark_runtime::per_agent::{serving, SIGN_IN_GRANT};
    use ark_interact::ark_sdk::prelude::{ApprovalDecision, Ark};
    use ark_interact::App;
    use serde_json::{json, Value};

    use crate::{ArkUi, Host};

    async fn ticket(host: &Arc<Host>, operation: &str, input: Value) -> anyhow::Result<Value> {
        let location = host.call("summary", json!({})).await?["location"].clone();
        host.call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": operation, "input": input },
            }),
        )
        .await
    }

    /// An old client can still send "always" where only two answers were offered.
    #[tokio::test(flavor = "multi_thread")]
    async fn always_for_a_one_off_command_is_refused_and_the_question_stays() {
        let dir = tempfile::tempdir().unwrap();
        let provider = Arc::new(MockProvider::new("test", vec![]));
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(provider)
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("work", "test").unwrap();
        let app = App::new("one-off")
            .ark(ark)
            .project(move |_| Ok(project.clone()));
        let host = ArkUi::new(app).open().await.unwrap().0;
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        let shown = json!({ "request": {
            "action": "process.start", "summary": "run", "risk": "mutate",
            "input": { "command": "npm install && npm run dev" },
            "class": "process.start:npm install && npm run dev@", "preview": "",
        } });
        host.approvals.lock().unwrap().insert(7, (shown, reply));
        let approve = |decision| host.call("approve", json!({ "id": 7, "decision": decision }));

        let refused = approve("allow_always").await.unwrap_err().to_string();
        assert!(refused.contains("cannot be always allowed"), "{refused}");
        assert!(answer.try_recv().is_err());

        approve("allow_once").await.unwrap();
        assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::AllowOnce);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn another_computer_cannot_answer_a_sign_in_from_a_ticket() {
        let dir = tempfile::tempdir().unwrap();
        let provider = Arc::new(MockProvider::new("test", vec![]));
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(provider.clone())
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("work", "test").unwrap();
        let models = Models::builder()
            .default_model("test")
            .provider("test", provider)
            .build();
        let orchestrator = Orchestrator::builder(&ark, &project)
            .models(Arc::new(models))
            .build()
            .unwrap();
        let app = App::new("sign-ins")
            .ark(ark)
            .project(move |_| Ok(project.clone()))
            .orchestrator(orchestrator);
        let host = ArkUi::new(app).open().await.unwrap().0;
        let receipt = ticket(
            &host,
            "work_admit",
            json!({ "request_id": "one", "target": { "kind": "general", "model": null },
                "task": { "objective": "sign in" } }),
        )
        .await
        .unwrap();
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        let shown = json!({
            "session": receipt["conversation"],
            "request": { "class": format!("{SIGN_IN_GRANT}:item@site@who") },
        });
        host.approvals.lock().unwrap().insert(7, (shown, reply));
        let input = json!({ "work": receipt["work"], "id": 7, "decision": "allow_once" });

        let refused = serving(true, ticket(&host, "work_answer", input.clone())).await;
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("on this computer"), "{refused}");
        assert!(answer.try_recv().is_err());

        ticket(&host, "work_answer", input).await.unwrap();
        assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::AllowOnce);
    }
}
