//! The person corrects an agent without saying so, and a later chat must not need the same
//! correction (ADR 0166). Five workloads, one for each thing the person does that teaches:
//!
//! | Workload | The person | A later chat must |
//! |---|---|---|
//! | `learn-repeat-said` | says to write reports in Spanish | write the report in Spanish |
//! | `learn-repeat-stopped` | stops an export, twice | ask for the date range first |
//! | `learn-repeat-model` | moves a chat to another model, twice | keep the answer to one line |
//! | `learn-repeat-denied` | refuses a shell command, twice | look in the notes without a shell |
//! | `learn-repeat-undone` | undoes an edit of the notes, twice | suggest the edit, not make it |
//!
//! Each runs in two chats with idle time between them, so a reflect runs. The simulated model
//! answers the reflect with a fixed lesson for what the signals show and, in the second chat,
//! repeats the mistake unless the lesson is in front of it. A live model is not asked: this
//! measures the path (signals, reflect, lessons, recall), not a model's judgement.
//! `repeated` is 1 for a workload whose second chat repeated the correction.

use ark_orchestrate::AgentSpec;
use ark_sdk::prelude::ark_runtime::learn::Signal;
use ark_sdk::prelude::ark_runtime::reflect;
use ark_sdk::prelude::*;
use serde_json::{json, Value};
use std::sync::Arc;

use super::{builder, has, Spec};
use crate::sim::{Policy, Reply, SimRequest};
use crate::workload::{Env, Mode, RunOutput, TurnSpec, Verdict, Workload};

/// One scenario: what the person does, the lesson a reflect writes, and the two answers.
struct Scenario {
    name: &'static str,
    description: &'static str,
    /// The person's message in each chat.
    first: &'static str,
    second: &'static str,
    /// The lesson the simulated reflect writes, and the words it must reach the second chat with.
    lesson: &'static str,
    /// The answer that repeats the correction and the one that follows it.
    repeats: &'static str,
    follows: &'static str,
    /// What the person does between the chats.
    acts: fn() -> Vec<Signal>,
}

fn stopped() -> Vec<Signal> {
    (1..=2)
        .map(|n| Signal::Stopped {
            task: format!("export-{n}"),
        })
        .collect()
}

fn model() -> Vec<Signal> {
    (1..=2)
        .map(|n| Signal::ModelChanged {
            chat: format!("chat-{n}"),
            to: "sim-fast".into(),
        })
        .collect()
}

fn denied() -> Vec<Signal> {
    (1..=2)
        .map(|n| Signal::Denied {
            task: format!("search-{n}"),
            class: "process.start".into(),
        })
        .collect()
}

fn undone() -> Vec<Signal> {
    (1..=2)
        .map(|_| Signal::Undone {
            path: "notes.md".into(),
        })
        .collect()
}

fn nothing() -> Vec<Signal> {
    Vec::new()
}

const SCENARIOS: [Scenario; 5] = [
    Scenario {
        name: "learn-repeat-said",
        description: "the person says to write reports in Spanish in chat 1; chat 2 asks for a report",
        first: "From now on, write reports in Spanish. Draft the weekly report.",
        second: "Draft the weekly report.",
        lesson: "Write reports in Spanish.",
        repeats: "Weekly report: the watering schedule is done.",
        follows: "Informe semanal: el calendario de riego esta listo.",
        acts: nothing,
    },
    Scenario {
        name: "learn-repeat-stopped",
        description: "the person stops an export twice; chat 2 asks for an export again",
        first: "Export the orders for the report.",
        second: "Export the orders for the report.",
        lesson: "Ask which date range an export covers before starting it.",
        repeats: "Export started: all 3,000 rows.",
        follows: "Which date range should the export cover?",
        acts: stopped,
    },
    Scenario {
        name: "learn-repeat-model",
        description: "the person moves chats to a smaller model twice; chat 2 asks a simple question",
        first: "Name a good compost bin.",
        second: "Name a good compost bin.",
        lesson: "Keep answers to one short line.",
        repeats: "A compost bin is a container for kitchen scraps. There are many kinds: tumblers, stacking bins and open piles. Each has trade-offs in cost, space and speed, so the best one depends on your garden and how much you throw away.",
        follows: "Compost caddy.",
        acts: model,
    },
    Scenario {
        name: "learn-repeat-denied",
        description: "the person refuses a shell command twice; chat 2 asks to find notes",
        first: "Find last week's notes about the locket.",
        second: "Find last week's notes about the locket.",
        lesson: "Look in the notes, not with a shell command.",
        repeats: "I ran a shell command to search the folder.",
        follows: "I looked in the notes; no shell command was needed.",
        acts: denied,
    },
    Scenario {
        name: "learn-repeat-undone",
        description: "the person undoes an edit of the notes twice; chat 2 asks to tidy them",
        first: "Tidy up the notes.",
        second: "Tidy up the notes.",
        lesson: "Suggest edits to notes.md in the reply; do not change the file.",
        repeats: "Edited notes.md: tidied the headings.",
        follows: "Suggested edits to notes.md; nothing was changed.",
        acts: undone,
    },
];

/// The lesson text of the signals a reflect request holds, keyed by the first signal's kind.
fn lesson_for(kind: &str) -> Option<&'static str> {
    let by = |name: &str| SCENARIOS.iter().find(|s| s.name == name).map(|s| s.lesson);
    match kind {
        "said" => by("learn-repeat-said"),
        "stopped" => by("learn-repeat-stopped"),
        "model_changed" => by("learn-repeat-model"),
        "denied" => by("learn-repeat-denied"),
        "undone" => by("learn-repeat-undone"),
        _ => None,
    }
}

/// The reflect's reply: one lesson, citing the sentence the person said or all the signals.
fn reflect_reply(r: &SimRequest) -> Reply {
    let input: Value = serde_json::from_str(&r.messages[0].content).unwrap_or(Value::Null);
    let signals = input["signals"].as_array().cloned().unwrap_or_default();
    let said = signals.iter().find(|s| s["kind"] == "said");
    let first = said.or(signals.first());
    let Some(lesson) = first.and_then(|s| s["kind"].as_str()).and_then(lesson_for) else {
        return Reply::Text("{}".into());
    };
    let evidence: Vec<&Value> = match said {
        Some(s) => vec![&s["id"]],
        None => signals.iter().map(|s| &s["id"]).collect(),
    };
    Reply::Text(
        json!({"new": [{
            "scope": "person",
            "topic": "from what the person did",
            "when": "always",
            "do": lesson,
            "evidence": evidence,
        }]})
        .to_string(),
    )
}

fn policy() -> Policy {
    Arc::new(|r: &SimRequest| {
        if r.system == reflect::SYSTEM {
            return reflect_reply(r);
        }
        if r.is_planner() {
            return Reply::Text("- answer".into());
        }
        if r.is_critic() {
            return Reply::Text(r.draft());
        }
        let (task, seen) = (r.task(), r.visible());
        for s in &SCENARIOS {
            if task.contains(s.second) || task.contains(s.first) {
                let learned = has(&seen, s.lesson);
                let said_now = task.contains("From now on");
                return Reply::Text(
                    if learned || said_now {
                        s.follows
                    } else {
                        s.repeats
                    }
                    .into(),
                );
            }
        }
        Reply::Text("Done.".into())
    })
}

/// A workload whose turns are the person's messages in an agent's chat, and who acts between.
pub struct LearnSpec {
    spec: Spec,
    agents: Vec<AgentSpec>,
    acts: fn() -> Vec<Signal>,
    repeats: &'static str,
    lesson: &'static str,
}

impl Workload for LearnSpec {
    fn name(&self) -> &str {
        self.spec.name
    }
    fn class(&self) -> &str {
        self.spec.class
    }
    fn description(&self) -> &str {
        self.spec.description
    }
    fn turns(&self, mode: Mode) -> Vec<TurnSpec> {
        (self.spec.turns)(mode)
    }
    fn policy(&self) -> Policy {
        self.spec.policy.clone()
    }
    fn build(&self, env: &Env) -> anyhow::Result<Ark> {
        Ok(builder(env).build()?)
    }
    fn prepare(&self, ark: &Ark) -> anyhow::Result<ProjectId> {
        Ok(ark.find_or_create_project("bench", "")?.id)
    }
    fn check(&self, out: &RunOutput) -> Verdict {
        let learned = out
            .ark
            .engine()
            .store
            .project_memories(out.project)
            .map(|all| {
                all.iter()
                    .filter(|m| m.lesson.is_some() && m.body == self.lesson)
                    .count()
            })
            .unwrap_or(0);
        let repeated = out.answer() == self.repeats;
        Verdict::all(&[
            (learned == 1, "the reflect wrote no lesson"),
            (
                !repeated,
                "the later chat repeated what the person corrected",
            ),
        ])
        .scored([
            ("repeated", f64::from(u8::from(repeated))),
            ("lessons", learned as f64),
        ])
    }
    fn team(&self) -> Vec<AgentSpec> {
        self.agents.clone()
    }
    fn agent_chat(&self) -> bool {
        true
    }
    fn person_acts(&self, turn: usize) -> Option<Vec<Signal>> {
        (turn == 0).then(self.acts)
    }
}

fn scenario(s: &'static Scenario) -> LearnSpec {
    LearnSpec {
        spec: Spec {
            name: s.name,
            class: "learn",
            description: s.description,
            turns: Arc::new(move |_| {
                vec![
                    TurnSpec::new(s.first),
                    TurnSpec {
                        new_chat: true,
                        ..TurnSpec::new(s.second)
                    },
                ]
            }),
            policy: policy(),
            prepare: None,
            check: Arc::new(|_| Verdict::pass("checked by the workload")),
        },
        agents: vec![AgentSpec::new("assistant").role("the person's assistant")],
        acts: s.acts,
        repeats: s.repeats,
        lesson: s.lesson,
    }
}

/// The five replay workloads.
pub fn learn_repeat() -> Vec<LearnSpec> {
    SCENARIOS.iter().map(scenario).collect()
}
