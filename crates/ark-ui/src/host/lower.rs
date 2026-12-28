//! Lowering the chats of the person's agents on another computer from Auto to Ask first (ADR
//! 0175). The asking computer sends one single-use operation through a chat it holds there; the
//! computer that holds the agents applies only that direction, so a broken asker can at worst
//! make agents ask more.

use super::persons::chat_title;
use super::placed::placed_read;
use super::*;
use crate::resource::ResourceOperationKind;
use ark_interact::ark_orchestrate::persons_agents::{AgentsError, Asker, Lowering};
use ark_interact::ark_orchestrate::{agent_change, AgentState, Orchestrator};
use ark_store::{scrub_text, RecordUpdate};
use std::collections::BTreeMap;

/// The store kind of an operation id this computer already applied.
const SEEN: &str = "agent_change_seen";

/// How far the time an operation says it was made may be from this computer's own clock.
const WINDOW_MS: u64 = 60_000;

/// Agents and chats one operation names at most.
const ITEMS: usize = ark_sdk::prelude::ark_core::ITEMS_MAX;
const CHATS: usize = 200;

/// Characters of an asking agent's or chat's title the operation carries.
const TITLE: usize = 64;

/// One operation: what to lower, and who asked.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Lower {
    /// 128 random bits as 32 lowercase hex characters, used once.
    id: String,
    by: By,
    issued_ms: u64,
    items: Vec<Item>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct By {
    agent: String,
    chat: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Item {
    agent: String,
    /// Chat titles as the computer listed them, never "all".
    chats: Vec<String>,
}

/// What the computer that holds the agents answers.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Lowered {
    /// Nothing was changed.
    Refused(Refusal),
    /// One answer per item, in order.
    Items(Vec<Done>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Refusal {
    /// The id was applied before.
    Seen,
    /// The time the operation says it was made is too far from this computer's clock.
    Clock,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Done {
    agent: String,
    /// What became of each chat the operation named, by title.
    chats: Vec<ChatDone>,
    /// The agent is not one of this computer's live agents.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ended: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ChatDone {
    title: String,
    outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    /// It was in Auto and is in Ask first now.
    Lowered,
    /// It was not in Auto, or the agent has no chat of that title.
    Unchanged,
    /// The chat could not be read or written, so it was left as it was.
    Unreadable,
}

/// An id this computer applied, kept so a repeat of the operation changes nothing. It is not an
/// `agent_change` record: it never shows in Undo.
#[derive(serde::Serialize, serde::Deserialize)]
struct Seen {
    id: String,
    at_ms: u64,
    by: By,
}

impl Host {
    /// The computer that holds the agents: apply `input` as [`Lower`].
    pub(super) async fn lower_agents(
        self: &Arc<Self>,
        o: &Orchestrator,
        project: &Project,
        input: Value,
    ) -> anyhow::Result<Value> {
        let lower: Lower = serde_json::from_value(input)?;
        anyhow::ensure!(
            lower.id.len() == 32
                && lower
                    .id
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "an operation id is 32 lowercase hex characters"
        );
        anyhow::ensure!(
            lower.items.len() <= ITEMS && lower.items.iter().all(|i| i.chats.len() <= CHATS),
            "too many agents or chats in one change"
        );
        let now = ark_os::time::now_ms();
        if now.abs_diff(lower.issued_ms) > WINDOW_MS {
            return Ok(serde_json::to_value(Lowered::Refused(Refusal::Clock))?);
        }
        self.seen_expire(now)?;
        let seen = Seen {
            id: lower.id.clone(),
            at_ms: now,
            by: lower.by.clone(),
        };
        let value = serde_json::to_value(&seen)?;
        let kept = self.engine.store.compare_put_records(
            &[RecordUpdate {
                kind: SEEN,
                id: &seen.id,
                scope: agent_change::SCOPE,
                expected: None,
                value: &value,
            }],
            4096,
            4096,
        )?;
        if !kept {
            return Ok(serde_json::to_value(Lowered::Refused(Refusal::Seen))?);
        }
        let mirror = ark_interact::held::is_mirror(&self.engine, project.id.as_str());
        let mut done = Vec::new();
        for item in lower.items {
            done.push(self.lower_item(o, mirror, item).await);
        }
        Ok(serde_json::to_value(Lowered::Items(done))?)
    }

    /// Each named chat of the agent that is in Auto goes to Ask first, and every named chat is
    /// answered: one in Ask first or Plan, or a title the agent has not got, is `Unchanged`; one
    /// that cannot be read or written is `Unreadable` and the others still apply.
    async fn lower_item(self: &Arc<Self>, o: &Orchestrator, mirror: bool, item: Item) -> Done {
        let live = o
            .agent(&item.agent)
            .filter(|a| a.state != AgentState::Terminated && a.is_colleague() && !mirror);
        let Some(agent) = live else {
            return Done {
                agent: item.agent,
                chats: Vec::new(),
                ended: true,
            };
        };
        let threads = match o.threads(&agent.name) {
            Ok(threads) => threads,
            Err(error) => {
                tracing::warn!(%error, agent = %agent.name, "could not list the chats of an agent to lower");
                let chats = item
                    .chats
                    .into_iter()
                    .map(|title| ChatDone {
                        title,
                        outcome: Outcome::Unreadable,
                    })
                    .collect();
                return Done {
                    agent: item.agent,
                    chats,
                    ended: false,
                };
            }
        };
        let mut chats = Vec::new();
        for title in &item.chats {
            let named: Vec<_> = threads.iter().filter(|t| t.title == *title).collect();
            if named.is_empty() {
                chats.push(ChatDone {
                    title: title.clone(),
                    outcome: Outcome::Unchanged,
                });
            }
            for thread in named {
                let outcome = self.lower_chat(&thread.id).await;
                chats.push(ChatDone {
                    title: title.clone(),
                    outcome,
                });
            }
        }
        Done {
            agent: item.agent,
            chats,
            ended: false,
        }
    }

    async fn lower_chat(self: &Arc<Self>, id: &str) -> Outcome {
        let record = match self.chat_record(id) {
            Ok(Some(record)) => record,
            Ok(None) => return Outcome::Unchanged,
            Err(error) => {
                tracing::warn!(%error, chat = id, "could not read a chat to lower");
                return Outcome::Unreadable;
            }
        };
        if record.mode() != ExecutionMode::Auto {
            return Outcome::Unchanged;
        }
        match self.set_chat_mode(id, &record, ExecutionMode::Manual).await {
            Ok(()) => Outcome::Lowered,
            Err(error) => {
                tracing::warn!(%error, chat = id, "could not lower a chat");
                Outcome::Unreadable
            }
        }
    }

    /// Forget the ids kept for longer than Undo is kept.
    fn seen_expire(&self, now: u64) -> anyhow::Result<()> {
        for value in self
            .engine
            .store
            .list_records(SEEN, Some(agent_change::SCOPE))?
        {
            let seen: Seen = serde_json::from_value(value)?;
            if now.saturating_sub(seen.at_ms) > agent_change::KEPT_MS {
                self.engine.store.delete_record(SEEN, &seen.id)?;
            }
        }
        Ok(())
    }

    /// The asking computer: send each computer the lowerings of its agents, and say for each
    /// agent how it went: the lowering with the chats that changed in `chats` and the ones that did
    /// not in `not_changed`. One call per held chat; an agent no longer there is not sent.
    pub(super) async fn lower_there(
        self: &Arc<Self>,
        by: &Asker,
        far: &[Lowering],
    ) -> Vec<Result<Lowering, AgentsError>> {
        let mut out: Vec<Option<Result<Lowering, AgentsError>>> = vec![None; far.len()];
        let mut sessions: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, l) in far.iter().enumerate() {
            match placed_read(&self.engine.store, &l.project, &l.agent) {
                None => {
                    out[at] = Some(Err(AgentsError::Ended {
                        agent: l.title.clone(),
                    }))
                }
                Some(p) if p.place != l.place => {
                    out[at] = Some(Err(AgentsError::MovedTo {
                        agent: l.title.clone(),
                        place: p.place,
                    }))
                }
                Some(p) if p.mirror => {
                    out[at] = Some(Err(AgentsError::NotThere {
                        agent: l.title.clone(),
                        place: l.place.clone(),
                    }))
                }
                Some(p) => sessions.entry(p.session).or_default().push(at),
            }
        }
        let by = self.lower_by(by);
        for (session, at) in sessions {
            let group: Vec<&Lowering> = at.iter().map(|i| &far[*i]).collect();
            let answered = self.lower_group(&by, &session, &group).await;
            for (i, result) in at.into_iter().zip(answered) {
                out[i] = Some(result);
            }
        }
        out.into_iter()
            .zip(far)
            .map(|(r, l)| {
                r.unwrap_or_else(|| {
                    Err(AgentsError::NotKnown {
                        agent: l.title.clone(),
                        place: l.place.clone(),
                    })
                })
            })
            .collect()
    }

    /// The asking agent and chat as the person names them, for the record the computer keeps.
    fn lower_by(&self, by: &Asker) -> By {
        let chat = match by.chat.as_deref().map(|id| self.chat_record(id)) {
            Some(Ok(Some(chat))) => chat_title(&chat),
            Some(Err(error)) => {
                tracing::warn!(%error, "could not read the title of the asking chat");
                String::new()
            }
            _ => String::new(),
        };
        By {
            agent: shorten(&self.title_of(&by.project, &by.agent)),
            chat: shorten(&chat),
        }
    }

    /// One operation for the agents that a held chat reaches.
    async fn lower_group(
        self: &Arc<Self>,
        by: &By,
        session: &str,
        group: &[&Lowering],
    ) -> Vec<Result<Lowering, AgentsError>> {
        let all = |error: &dyn Fn(&Lowering) -> AgentsError| -> Vec<Result<Lowering, AgentsError>> {
            group.iter().map(|l| Err(error(l))).collect()
        };
        let not_there = |l: &Lowering| AgentsError::NotThere {
            agent: l.title.clone(),
            place: l.place.clone(),
        };
        let no_answer = |l: &Lowering| AgentsError::NoAnswer {
            agent: l.title.clone(),
            place: l.place.clone(),
        };
        let not_known = |l: &Lowering| AgentsError::NotKnown {
            agent: l.title.clone(),
            place: l.place.clone(),
        };
        let Some(chat) = self.held_chat(session) else {
            return all(&no_answer);
        };
        let lower = Lower {
            id: operation_id(),
            by: by.clone(),
            issued_ms: ark_os::time::now_ms(),
            items: group
                .iter()
                .map(|l| Item {
                    agent: l.agent.clone(),
                    chats: l.chats.clone(),
                })
                .collect(),
        };
        let answer = match self
            .place_op(&chat, ResourceOperationKind::LowerAgents, json!(lower))
            .await
        {
            Ok(answer) => answer,
            Err(error) => {
                tracing::warn!(%error, place = %chat.place, "a lowering sent to a computer failed");
                return all(&not_known);
            }
        };
        match serde_json::from_value::<Lowered>(answer) {
            Ok(Lowered::Refused(Refusal::Clock)) => all(&|l| AgentsError::ClockOff {
                agent: l.title.clone(),
                place: l.place.clone(),
            }),
            Ok(Lowered::Refused(Refusal::Seen)) => all(&not_there),
            Ok(Lowered::Items(done)) => group
                .iter()
                .map(|l| match done.iter().find(|d| d.agent == l.agent) {
                    Some(d) if d.ended => Err(AgentsError::Ended {
                        agent: l.title.clone(),
                    }),
                    Some(d) => lowered(l, d),
                    None => Err(not_there(l)),
                })
                .collect(),
            Err(error) => {
                tracing::warn!(%error, place = %chat.place, "a computer's answer to a lowering does not read");
                all(&not_known)
            }
        }
    }
}

/// What an agent's answer says: the chats that went to Ask first, and the ones that did not.
/// Not one lowered is the reason the computer gave: every chat was not in Auto (changed since the
/// person was asked), or one could not be changed.
fn lowered(asked: &Lowering, done: &Done) -> Result<Lowering, AgentsError> {
    let titles = |outcome: fn(Outcome) -> bool| -> Vec<String> {
        done.chats
            .iter()
            .filter(|c| outcome(c.outcome))
            .map(|c| c.title.clone())
            .collect()
    };
    let chats = titles(|o| o == Outcome::Lowered);
    if chats.is_empty() {
        let unreadable = done.chats.iter().any(|c| c.outcome == Outcome::Unreadable);
        return Err(if unreadable {
            AgentsError::NotThere {
                agent: asked.title.clone(),
                place: asked.place.clone(),
            }
        } else {
            AgentsError::ChangedSince {
                agent: asked.title.clone(),
            }
        });
    }
    Ok(Lowering {
        chats,
        not_changed: titles(|o| o != Outcome::Lowered),
        ..asked.clone()
    })
}

/// 128 random bits as 32 hex characters.
fn operation_id() -> String {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system has random bytes");
    crate::copy::hex(&bytes)
}

fn shorten(title: &str) -> String {
    scrub_text(title).chars().take(TITLE).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked() -> Lowering {
        Lowering {
            agent: "redagro-ceo".into(),
            title: "Redagro CEO".into(),
            project: "p".into(),
            place: "macbook".into(),
            chats: vec!["Sales".into(), "Ops".into(), "Billing".into()],
            not_changed: Vec::new(),
        }
    }

    fn answer(outcomes: &[(&str, Outcome)]) -> Done {
        Done {
            agent: "redagro-ceo".into(),
            chats: outcomes
                .iter()
                .map(|(title, outcome)| ChatDone {
                    title: title.to_string(),
                    outcome: *outcome,
                })
                .collect(),
            ended: false,
        }
    }

    #[test]
    fn the_chats_that_changed_and_the_ones_that_did_not_are_each_kept_by_title() {
        let done = answer(&[
            ("Sales", Outcome::Lowered),
            ("Ops", Outcome::Unchanged),
            ("Billing", Outcome::Unreadable),
        ]);
        let lowered = lowered(&asked(), &done).unwrap();
        assert_eq!(lowered.chats, ["Sales"]);
        assert_eq!(lowered.not_changed, ["Ops", "Billing"]);
    }

    #[test]
    fn no_chat_lowered_is_said_by_the_reason_the_computer_gave() {
        let unchanged = answer(&[("Sales", Outcome::Unchanged)]);
        assert!(matches!(
            lowered(&asked(), &unchanged),
            Err(AgentsError::ChangedSince { .. })
        ));
        let unreadable = answer(&[("Sales", Outcome::Unchanged), ("Ops", Outcome::Unreadable)]);
        assert!(matches!(
            lowered(&asked(), &unreadable),
            Err(AgentsError::NotThere { .. })
        ));
    }
}
