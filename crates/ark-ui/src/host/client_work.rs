use super::*;
use ark_interact::ark_orchestrate::{OrchError, WorkReceipt, WorkTarget};

struct ClientWork {
    orchestrator: Orchestrator,
    target: WorkTarget,
    previous: WorkReceipt,
}

impl Host {
    /// The chats that only stand for another computer's project (ADR 0139).
    pub(crate) fn client_mirror_sessions(&self) -> impl Iterator<Item = String> {
        let held = ark_interact::held::list(&self.engine, None).into_iter();
        held.filter(|c| c.mirror).map(|c| c.session)
    }

    pub(crate) fn client_internal_execution_sessions(
        &self,
    ) -> anyhow::Result<std::collections::HashSet<String>> {
        Ok(
            ark_sdk::prelude::ark_runtime::session::Session::list(&self.engine, None)?
                .into_iter()
                .filter(|session| session.execution_managed)
                .map(|session| session.id.to_string())
                .collect(),
        )
    }

    fn client_work(&self, conversation: &str) -> anyhow::Result<Option<ClientWork>> {
        let Some(header) = self.engine.store.get_session(conversation)? else {
            return Ok(None);
        };
        let header: ark_sdk::prelude::ark_runtime::session::SessionRecord =
            serde_json::from_value(header)?;
        let Some(work) = header.work_item else {
            return Ok(None);
        };
        let orchestrator = self.siblings.project_orchestrator(&header.project)?;
        let mut detail =
            orchestrator.work_detail(ark_interact::ark_orchestrate::board::PERSON, &work)?;
        let entry = detail
            .entries
            .pop()
            .ok_or_else(|| anyhow::anyhow!("the conversation's work is unavailable"))?;
        let Some(previous) = entry
            .receipts
            .iter()
            .filter(|receipt| receipt.conversation == conversation)
            .max_by_key(|receipt| receipt.sequence)
            .cloned()
        else {
            return Ok(None);
        };
        let target = entry
            .targets
            .get(&previous.id)
            .ok_or_else(|| anyhow::anyhow!("the conversation's admitted target is unavailable"))?
            .clone();
        anyhow::ensure!(
            previous.project == header.project.as_str() && previous.work == work,
            "the conversation's work belongs to another project"
        );
        Ok(Some(ClientWork {
            orchestrator,
            target,
            previous,
        }))
    }

    pub(super) fn client_has_work_binding(&self, conversation: &str) -> anyhow::Result<bool> {
        Ok(self.client_work(conversation)?.is_some())
    }

    pub(super) async fn apply_client_work_send(
        self: &Arc<Self>,
        record_id: &str,
        device: &str,
        request: &ark_protocol::MutationRequest,
        record: &mut Value,
    ) -> Result<Option<(&'static str, &'static str)>, ClientMutationError> {
        let Some(work) = self
            .client_work(&request.target)
            .map_err(ClientMutationError::Store)?
        else {
            return Ok(None);
        };
        let request_key = format!("native:{record_id}");
        // Until the message is admitted or queued, the chat's turn cannot end unseen.
        let _quiet = self.switching.lock().await;
        let conv = self
            .chat_conv(&request.target, "", true)
            .await
            .map_err(ClientMutationError::Store)?;
        // A turn still holds the chat: the message waits in the chat's queue, as one typed
        // here does. The phone does not ask again, so nothing else would start it.
        if conv.is_running() {
            let message = super::send::Message {
                text: request.input["body"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                ask: true,
                model: String::new(),
                mode: None,
                images: Value::Null,
                request: Some(record_id.to_string()),
                queue: true,
            };
            return Ok(Some(match self.send_message(conv, message).await {
                Ok(_) => ("completed", "Sent"),
                Err(_) => ("no_longer_applicable", "Nothing changed"),
            }));
        }
        let receipt = match work
            .orchestrator
            .work_receipt("manual", &request_key)
            .map_err(|error| ClientMutationError::Store(error.into()))?
        {
            Some(receipt) => receipt,
            None => match work
                .orchestrator
                .try_admit_work_followup(
                    work.target,
                    TaskSpec::new(request.input["body"].as_str().unwrap_or_default())
                        .item(work.previous.work.clone()),
                    "manual",
                    &request_key,
                    &work.previous.id,
                )
                .await
            {
                Ok(Some(receipt)) => receipt,
                Ok(None) => return Ok(Some(("accepted", "Accepted"))),
                Err(
                    OrchError::Terminated(_)
                    | OrchError::UnknownAgent(_)
                    | OrchError::NotAllowed(_),
                ) => {
                    return Ok(Some(("no_longer_applicable", "Nothing changed")));
                }
                Err(error) => return Err(ClientMutationError::Store(error.into())),
            },
        };
        if receipt.conversation != request.target
            || receipt.work != work.previous.work
            || receipt.project != work.previous.project
        {
            return Err(ClientMutationError::CounterConflict);
        }
        record["effect"] = json!({"workReceipt":receipt.id,"conversation":receipt.conversation});
        self.engine
            .store
            .put_record("client_mutation", record_id, device, record)
            .map_err(|error| ClientMutationError::Store(error.into()))?;
        if let Some(task_id) = &receipt.task {
            let task: ark_interact::ark_orchestrate::TaskRecord = serde_json::from_value(
                self.engine
                    .store
                    .get_record("orch_task", task_id)
                    .map_err(|error| ClientMutationError::Store(error.into()))?
                    .ok_or_else(|| {
                        ClientMutationError::Store(anyhow::anyhow!(
                            "the admitted task is unavailable"
                        ))
                    })?,
            )
            .map_err(|error| ClientMutationError::Store(error.into()))?;
            if task.submission.as_deref() != Some(receipt.id.as_str())
                || task.conversation.as_deref() != Some(receipt.conversation.as_str())
                || task.item.as_deref() != Some(receipt.work.as_str())
            {
                return Err(ClientMutationError::CounterConflict);
            }
            if !task.state.is_final() {
                work.orchestrator
                    .execute_work(&receipt.id)
                    .map_err(|error| ClientMutationError::Store(error.into()))?;
            }
        } else if work
            .orchestrator
            .general_work_state(&receipt.id)
            .map_err(|error| ClientMutationError::Store(error.into()))?
            == ark_interact::ark_orchestrate::GeneralWorkState::Pending
        {
            let conv = self
                .chat_conv(&receipt.conversation, "", true)
                .await
                .map_err(ClientMutationError::Store)?;
            if !conv.is_running() {
                self.start_turn_on(
                    conv,
                    work.orchestrator
                        .general_work_input(&receipt.id)
                        .map_err(|error| ClientMutationError::Store(error.into()))?,
                    true,
                )
                .map_err(ClientMutationError::Store)?;
            }
        }
        Ok(Some(("completed", "Sent")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::ark_sdk::prelude::ark_model::{Completion, MockProvider, Usage};

    async fn until(what: &str, mut ok: impl FnMut() -> bool) {
        for _ in 0..1000 {
            if ok() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("never: {what}");
    }

    #[tokio::test]
    async fn a_follow_up_sent_while_it_answers_runs_after() {
        follow_up(false).await;
    }

    /// A turn stores its answer a moment before it lets go of its chat.
    #[tokio::test]
    async fn a_follow_up_sent_as_an_answer_ends_still_runs() {
        follow_up(true).await;
    }

    /// A phone's follow-up was answered "Sent", or "accepted", and never ran.
    async fn follow_up(as_it_ends: bool) {
        let dir = tempfile::tempdir().unwrap();
        let answer = |content: &str| Completion {
            content: content.into(),
            tool_calls: vec![],
            usage: Usage::default(),
        };
        let ark = ark_sdk::prelude::Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(MockProvider::new(
                "m",
                vec![answer("First"), answer("Second")],
            )))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let app = ark_interact::App::new("Test")
            .ark(ark)
            .orchestrate(|ark, project, gate| {
                Ok(Orchestrator::builder(ark, project)
                    .approvals(gate)
                    .build()?)
            });
        let (host, _) = crate::ArkUi::new(app).open().await.unwrap();
        let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
        let resource = |operation: &str, input: Value| {
            json!({ "ref": { "location": location, "kind": "project", "id": "" },
                    "operation": { "kind": operation, "input": input } })
        };
        let first = json!({ "request_id": "first", "target": { "kind": "general", "model": null },
                            "task": { "objective": "Initial work" } });
        let receipt = host
            .call("resource", resource("work_admit", first))
            .await
            .unwrap();
        let conversation = receipt["conversation"].as_str().unwrap().to_string();
        let run = resource("work_execute", json!({ "receipt": receipt["id"] }));
        host.call("resource", run).await.unwrap();
        let turns = || {
            host.engine
                .store
                .list_session_turns(&conversation, None)
                .unwrap()
        };
        // Held, the turn stores its answer and cannot let go of the chat.
        let held = match as_it_ends {
            true => Some(host.switching.lock().await),
            false => None,
        };
        if as_it_ends {
            until("the first answer", || {
                let header = host.engine.store.get_session(&conversation).unwrap();
                header.unwrap()["turn_count"] == 1
            })
            .await;
        }
        let request = ark_protocol::MutationRequest {
            epoch: "e".into(),
            counter: ark_protocol::DecimalString::new("1").unwrap(),
            operation: "chat.send".into(),
            target: conversation.clone(),
            input_digest: "d".into(),
            input: json!({ "body": "And then?", "attachmentIds": [] }),
        };
        let phone = host.clone();
        let sent = tokio::spawn(async move {
            phone
                .apply_client_mutation("phone", &request)
                .await
                .unwrap()
        });
        if let Some(held) = held {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            drop(held);
        }
        assert_eq!(sent.await.unwrap().status, "completed");
        until("the follow-up's answer", || turns().len() == 2).await;
        assert_eq!(
            turns().iter().filter(|t| t["input"] == "And then?").count(),
            1
        );
    }
}
