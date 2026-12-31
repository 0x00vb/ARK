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
            // The turn before is stored but has not left the chat: the next look starts this one.
            if conv.is_running() {
                return Ok(Some(("accepted", "Accepted")));
            }
            self.start_turn_on(
                conv,
                work.orchestrator
                    .general_work_input(&receipt.id)
                    .map_err(|error| ClientMutationError::Store(error.into()))?,
                true,
            )
            .map_err(ClientMutationError::Store)?;
        }
        Ok(Some(("completed", "Sent")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::ark_orchestrate::GeneralWorkState;
    use ark_sdk::prelude::ark_model::{Completion, MockProvider, Usage};

    /// The turn is stored as done and the chat is closed here.
    async fn ended(host: &Arc<Host>, work: &Orchestrator, receipt: &str, chat: &str) {
        let ends = async {
            while work.general_work_state(receipt).unwrap() != GeneralWorkState::Completed
                || host.conv_of(chat).is_some()
            {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), ends)
            .await
            .expect("the turn ends");
    }

    /// A turn is stored as done a moment before it leaves its chat.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_message_that_meets_a_turn_on_its_way_out_runs_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let says = |content: &str| Completion {
            content: content.into(),
            tool_calls: vec![],
            usage: Usage::default(),
        };
        let model = Arc::new(MockProvider::new("m", vec![says("First"), says("Second")]));
        let ark = ark_sdk::prelude::Ark::builder()
            .store_root(dir.path())
            .provider(model.clone())
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let app = ark_interact::App::new("Test").ark(ark);
        let app = app.orchestrate(|ark, project, gate| {
            Ok(Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?)
        });
        let host = crate::ArkUi::new(app).open().await.unwrap().0;
        let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
        let project = async |kind: &str, input: Value| {
            let call = json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": kind, "input": input },
            });
            host.call("resource", call).await.unwrap()
        };
        let task = json!({
            "request_id": "one",
            "target": { "kind": "general", "model": null },
            "task": { "objective": "first" },
        });
        let first = project("work_admit", task).await;
        project("work_execute", json!({ "receipt": first["id"] })).await;
        let chat = first["conversation"].as_str().unwrap();
        let work = host.client_work(chat).unwrap().unwrap().orchestrator;
        ended(&host, &work, first["id"].as_str().unwrap(), chat).await;
        let conv = host.chat_conv(chat, "", true).await.unwrap();

        turn::occupy(&conv.running, true);
        let send = ark_protocol::MutationRequest {
            epoch: "e".into(),
            counter: ark_protocol::DecimalString::new("1").unwrap(),
            operation: "chat.send".into(),
            target: chat.into(),
            input_digest: "d".into(),
            input: json!({ "body": "second", "attachmentIds": [] }),
        };
        let told = host.apply_client_mutation("phone", &send).await.unwrap();
        assert_eq!(told.status, "accepted", "it is not sent until it runs");

        turn::occupy(&conv.running, false);
        host.resume_client_mutations().await.unwrap();
        let told = host.apply_client_mutation("phone", &send).await.unwrap();
        assert_eq!(told.status, "completed");
        let second = work.work_receipt("manual", "native:phone:e:1").unwrap();
        ended(&host, &work, &second.unwrap().id, chat).await;
        assert_eq!(model.calls.lock().unwrap().len(), 2);
    }
}
