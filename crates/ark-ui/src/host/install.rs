//! An Install card answered from a phone or another computer: it installs here, and whoever
//! pressed is told how it ended. A sign-in is not: it needs this computer's browser.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_interact::ark_orchestrate::{OrchError, TaskRecord};
use ark_interact::ark_sdk::prelude::ark_proc::install::install_ends;
use ark_interact::ark_sdk::prelude::{ApprovalDecision, ApprovalRequest};
use ark_interact::attention::Item;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::Host;

/// Ends the id of a waiting item that is its task's Install card.
const CARD: &str = ":install";

tokio::task_local! {
    static AWAY: bool;
}

/// Runs `call` as one from a phone or another computer (`away`) or from this computer.
pub(crate) async fn from_away<F: std::future::Future>(away: bool, call: F) -> F::Output {
    AWAY.scope(away, call).await
}

type Outcome = watch::Receiver<Option<(bool, String)>>;

#[derive(Default)]
pub(super) struct Installing {
    /// The tasks whose install runs now: nothing of theirs waits for the person.
    tasks: Arc<Mutex<HashSet<String>>>,
    outcomes: Mutex<HashMap<u64, Outcome>>,
}

fn is_install(request: &Value) -> bool {
    let preview = request["preview"].as_str().unwrap_or_default();
    request["action"] == "acquire_capability" && preview.starts_with("Install ")
}

/// A yes from elsewhere would open the provider's page on a screen the person is not at.
pub(super) fn sign_in_is_here(request: &Value, decision: ApprovalDecision) -> anyhow::Result<()> {
    let preview = request["preview"].as_str().unwrap_or_default();
    let connect = preview.strip_prefix("Connect ");
    if let Some(label) = connect.filter(|_| request["action"] == "acquire_capability") {
        if decision.allows() && AWAY.try_with(|a| *a).unwrap_or(false) {
            return Err(OrchError::NotAllowed(format!(
                "To connect {label}, press Connect in ARK on {} and sign in there.",
                ark_os::process::computer_name()
            ))
            .into());
        }
    }
    Ok(())
}

/// A yes to an Install, about to be sent: listens for the end before it starts.
pub(super) struct Watch {
    ends: tokio::sync::broadcast::Receiver<(String, Result<(), String>)>,
    need: String,
    label: String,
    task: Option<String>,
}

impl Watch {
    pub(super) fn of(request: &Value, decision: ApprovalDecision) -> Option<Watch> {
        (decision.allows() && is_install(request)).then(|| Watch {
            ends: install_ends(),
            need: request["input"]["need"].as_str().unwrap_or_default().into(),
            label: request["preview"].as_str().unwrap_or_default()["Install ".len()..].into(),
            task: request["task"].as_str().map(Into::into),
        })
    }
}

impl Host {
    /// The yes was taken: what to tell whoever pressed, and where to ask how it ended.
    pub(super) fn watch_install(&self, id: u64, mut watch: Watch) -> Value {
        let computer = ark_os::process::computer_name();
        let said = format!("Installing {} on {computer}.", watch.label);
        let (tx, rx) = watch::channel(None);
        self.installing.outcomes.lock().unwrap().insert(id, rx);
        let tasks = self.installing.tasks.clone();
        if let Some(task) = &watch.task {
            tasks.lock().unwrap().insert(task.clone());
        }
        tokio::spawn(async move {
            let outcome = loop {
                match watch.ends.recv().await {
                    Ok((need, ended)) if need == watch.need => {
                        break match ended {
                            Ok(()) => {
                                (true, format!("{} is installed on {computer}.", watch.label))
                            }
                            Err(why) => (false, why),
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break (false, format!("{} did not finish.", watch.label)),
                }
            };
            if let Some(task) = &watch.task {
                tasks.lock().unwrap().remove(task);
            }
            let _ = tx.send(Some(outcome));
        });
        json!({ "installing": said, "watch": id })
    }

    /// How the install a yes started ended; `running` after a while, to ask again.
    pub(super) async fn install_outcome(&self, id: u64) -> anyhow::Result<Value> {
        let outcome = self.installing.outcomes.lock().unwrap().get(&id).cloned();
        let mut outcome = outcome.ok_or_else(|| anyhow::anyhow!("nothing is installing"))?;
        let ended =
            tokio::time::timeout(Duration::from_secs(20), outcome.wait_for(Option::is_some))
                .await
                .map(|ended| ended.map(|value| value.clone()));
        Ok(match ended {
            Ok(ended) => {
                let (ok, said) = ended?.unwrap_or_default();
                json!({ "ok": ok, "said": said })
            }
            Err(_) => json!({ "running": true }),
        })
    }

    /// What waits on this runtime; with `done`, what was done and read too.
    pub(super) fn attention_list(&self, done: bool) -> anyhow::Result<Value> {
        let mut items = if done {
            ark_interact::attention::try_done(&self.engine, &self.labels)?
        } else {
            ark_interact::attention::try_list(&self.engine, &self.labels)?
        };
        self.with_installs(&mut items);
        Ok(serde_json::to_value(items)?)
    }

    /// `install_outcome`, here or on the linked computer the yes went to.
    pub(super) async fn install_ended(&self, params: &Value) -> anyhow::Result<Value> {
        let watch = &params["watch"];
        match params["runtime"].as_str() {
            Some(runtime) => self.links().install_outcome(runtime, watch).await,
            None => self.install_outcome(watch.as_u64().unwrap_or(0)).await,
        }
    }

    /// The Install cards a run waits on now, by task.
    fn install_cards(&self) -> HashMap<String, (u64, Value)> {
        let approvals = self.approvals.lock().unwrap();
        approvals
            .iter()
            .filter(|(_, (shown, _))| is_install(&shown["request"]))
            .filter_map(|(id, (shown, _))| {
                let task = shown["request"]["task"].as_str()?;
                Some((task.to_string(), (*id, shown.clone())))
            })
            .collect()
    }

    /// A task that waits on an Install card shows that card, not the call behind it, so a yes
    /// from a phone or another computer is a yes to the install.
    pub(super) fn with_installs(&self, items: &mut Vec<Item>) {
        let cards = self.install_cards();
        let installing = self.installing.tasks.lock().unwrap();
        items.retain_mut(|item| {
            let Some(task) = item.task.as_ref() else {
                return true;
            };
            if item.runtime.is_some() || !item.is_question() {
                return true;
            }
            let Some((_, shown)) = cards.get(task) else {
                return !installing.contains(task);
            };
            let Ok(request) = serde_json::from_value::<ApprovalRequest>(shown["request"].clone())
            else {
                return true;
            };
            item.id.push_str(CARD);
            item.title = shown["line"].as_str().unwrap_or_default().into();
            let head = shown["title"].as_str().unwrap_or_default();
            item.line = format!("{head} {}", item.title);
            item.choices = ark_interact::approval_choices(&request);
            true
        });
    }

    /// The card behind a waiting item's id, when the item is an Install card.
    pub(super) fn install_card(&self, id: &str) -> anyhow::Result<Option<u64>> {
        let Some(question) = id.strip_suffix(CARD) else {
            return Ok(None);
        };
        // Answered or not: after a failed install the question still holds the first yes, and
        // the card asked again is what waits.
        let asked = |t: &TaskRecord| t.question.as_ref().is_some_and(|q| q.id == question);
        let task = self
            .orchs
            .list()
            .iter()
            .find_map(|o| o.tasks().into_iter().find(asked));
        let card = task.and_then(|t| self.install_cards().remove(&t.id));
        let (id, _) = card.ok_or_else(|| anyhow::anyhow!("that approval is no longer pending"))?;
        Ok(Some(id))
    }
}
