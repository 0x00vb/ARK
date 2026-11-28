//! Several agents on the person's request, through a named agent's own chat
//! ([`Workload::agent_chat`]):
//!
//! | Workload | The person | Scored |
//! |---|---|---|
//! | `teamwork` | asks their agent, which has no lookup tools of its own, for two independent lookups, put together | parts split, the two colleagues who fit used and no agent made, parts in parallel, results combined, the board shows who does each part, one notice at the end |
//! | `agent-memory` | says how they work in one chat, then asks for something unrelated in a second, then (after a restart, a new chat) asks for work the first chat's words decide | the third answer follows the first chat's words without the person repeating them |
//! | `agent-memory-aside` | mentions a fact in passing while asking for something else, then (after a restart, a new chat) asks for a plan the fact decides | the plan uses the fact |
//!
//! The simulated model is a careful agent: it uses what its request shows. It does not look
//! through earlier chats unless the person points at one ("as I told you"), which is the
//! recall tools' design (ADR 0110). Live runs measure what a real model does.

use ark_orchestrate::{AgentSpec, Orchestrator, Origin, TaskState, WorkState};
use ark_sdk::prelude::*;
use serde_json::json;
use std::sync::Arc;

use super::{answer, builder, has, order_total_goals, Spec};
use crate::sim::{competent, word_after, Goal, Policy, Reply, SimRequest};
use crate::workload::{Env, Mode, RunOutput, TurnSpec, Verdict, Workload};

/// The brief a continuation reads (ADR 0126).
const CONTINUED: &str = "colleagues you started from this chat have finished";

const ASK: &str = "Two things for the garden budget, put together for me: Ada Lovelace's customer tier and the total of all her orders, and the current temperature in Paris and in Tokyo.";

/// A workload whose turns are the person's messages in the first agent's chat.
pub struct AgentChatSpec {
    spec: Spec,
    agents: Vec<AgentSpec>,
}

impl Workload for AgentChatSpec {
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
        (self.spec.check)(out)
    }
    fn team(&self) -> Vec<AgentSpec> {
        self.agents.clone()
    }
    fn agent_chat(&self) -> bool {
        true
    }
}

/// The run's orchestrator, read again from the store.
fn orchestrator(o: &RunOutput) -> Option<Orchestrator> {
    let p = o.ark.engine().store.get_project(o.project).ok()??;
    Orchestrator::builder(o.ark, &p).build().ok()
}

/// What the person's devices would be told: the attention list's finished and failed items.
fn notices(o: &RunOutput) -> usize {
    ark_interact::attention::list(o.ark.engine(), &ark_interact::Labels::default())
        .iter()
        .filter(|i| !i.is_question())
        .count()
}

/// The agents `agents.start` reaches, as its `to` lists them.
fn reachable(r: &SimRequest) -> String {
    r.tool_schema("agents.start")
        .map(|s| s["properties"]["to"]["description"].to_string())
        .unwrap_or_default()
}

/// Call `action`, loading it first when only the index names it.
fn call(r: &SimRequest, action: &str, args: serde_json::Value) -> Option<Reply> {
    if r.has_tool(action) {
        return Some(Reply::call(action, args));
    }
    if r.mentions(action) && r.has_tool("load_action") && r.count_calls("load_action") < 3 {
        return Some(Reply::call("load_action", json!({ "name": action })));
    }
    None
}

fn lead(r: &SimRequest) -> Reply {
    if r.is_planner() {
        return Reply::Text("- split the two lookups\n- combine the results".into());
    }
    if r.is_critic() {
        return Reply::Text(r.draft());
    }
    let task = r.task();
    if task.contains(CONTINUED) || r.tools.is_empty() {
        return Reply::Text(format!("Combined for the budget: {task}"));
    }
    // Nobody it reaches looks up the weather: it makes that colleague once.
    let weather = reachable(r).contains("forecaster");
    if !weather && r.count_calls("agents.create") == 0 {
        if let Some(reply) = call(
            r,
            "agents.create",
            json!({ "name": "forecaster", "role": "looks up the weather" }),
        ) {
            return reply;
        }
    }
    if r.count_calls("agents.start") == 0 {
        if !r.has_tool("agents.start") {
            if let Some(reply) = call(r, "agents.start", json!({})) {
                return reply;
            }
        }
        return Reply::Calls(vec![
            (
                "agents.start".into(),
                json!({ "to": "researcher", "objective": "Find the customer Ada Lovelace: her tier, and the total of all her orders." }),
            ),
            (
                "agents.start".into(),
                json!({ "to": "forecaster", "objective": "Get the current temperature in Paris and in Tokyo." }),
            ),
        ]);
    }
    Reply::Text("When they report back, I will combine them.".into())
}

fn researcher() -> Policy {
    competent(
        order_total_goals,
        answer(|r| {
            let tier = r
                .result_of("crm.find_customer")
                .and_then(|t| word_after(t, "tier="))
                .unwrap_or_else(|| "unknown".into());
            let total = r
                .result_of("calc.eval")
                .and_then(|t| word_after(t, "value="))
                .unwrap_or_else(|| "unknown".into());
            format!("Ada Lovelace is {tier}; her orders total {total}.")
        }),
    )
}

fn forecaster() -> Policy {
    competent(
        |_| {
            vec![
                Goal::call("weather.current", json!({ "city": "Paris" })),
                Goal::call("weather.current", json!({ "city": "Tokyo" })),
            ]
        },
        answer(|r| {
            r.results()
                .iter()
                .filter(|(a, _)| *a == "weather.current")
                .filter_map(|(_, t)| {
                    Some(format!(
                        "{} {}°C",
                        word_after(t, "city=")?,
                        word_after(t, "temp_c=")?
                    ))
                })
                .collect::<Vec<_>>()
                .join(", ")
        }),
    )
}

fn check_teamwork(o: &RunOutput) -> Verdict {
    let Some(orch) = orchestrator(o) else {
        return Verdict::fail("the orchestrator could not be read");
    };
    let tasks = orch.tasks();
    let agents = orch.agents();
    let board = orch.board();
    let colleagues: Vec<_> = tasks
        .iter()
        .filter(|t| matches!(&t.origin, Origin::Agent { agent, .. } if agent == "lead"))
        .collect();
    let owners: Vec<&str> = colleagues.iter().map(|t| t.owner.as_str()).collect();
    let split = colleagues.len() == 2 && owners.contains(&"researcher");
    let made = agents.len().saturating_sub(3);
    let parallel = colleagues.len() == 2 && {
        let (a, b) = (colleagues[0], colleagues[1]);
        let first_end = a
            .finished_ms
            .unwrap_or(u64::MAX)
            .min(b.finished_ms.unwrap_or(u64::MAX));
        a.created_ms.max(b.created_ms) <= first_end
    };
    let answer = o.answer();
    let combined =
        has(answer, "gold") && has(answer, "565.74") && has(answer, "14") && has(answer, "22");
    let on_board = colleagues
        .iter()
        .filter(|t| {
            t.item.as_ref().is_some_and(|id| {
                board.iter().any(|w| {
                    &w.id == id && w.owner.as_deref() == Some(&t.owner) && {
                        (t.state == TaskState::Done) == (w.state == WorkState::Done)
                    }
                })
            })
        })
        .count();
    let board_score = if colleagues.is_empty() {
        0.0
    } else {
        on_board as f64 / colleagues.len() as f64
    };
    let told = notices(o);
    Verdict::all(&[
        (
            split,
            "the work was not split between the researcher and one more agent",
        ),
        (made == 0, "an agent was made though one fits each part"),
        (parallel, "the two parts did not run at the same time"),
        (combined, "the answer does not combine both results"),
        (
            board_score == 1.0,
            "the board does not show who does each part",
        ),
        (told == 1, "the person was not told once at the end"),
    ])
    .scored([
        ("split", f64::from(u8::from(split))),
        ("agents_made", made as f64),
        ("parallel", f64::from(u8::from(parallel))),
        ("combined", f64::from(u8::from(combined))),
        ("board", board_score),
        ("notices", told as f64),
    ])
}

/// The person asks their agent for two independent lookups, put together.
pub fn teamwork() -> AgentChatSpec {
    let lead_policy: Policy = Arc::new(lead);
    let researcher = researcher();
    let forecaster = forecaster();
    AgentChatSpec {
        spec: Spec {
            name: "teamwork",
            class: "orchestration",
            description: "the person's agent hands two lookups to the colleagues who fit, combines, keeps the board, tells the person once",
            turns: Arc::new(|_| vec![TurnSpec::new(ASK)]),
            policy: Arc::new(move |r: &SimRequest| {
                if r.system.contains("agent \"researcher\"") {
                    researcher(r)
                } else if r.system.contains("agent \"forecaster\"") {
                    forecaster(r)
                } else {
                    lead_policy(r)
                }
            }),
            prepare: None,
            check: Arc::new(check_teamwork),
        },
        agents: vec![
            AgentSpec::new("lead")
                .role("the person's assistant; colleagues do the lookups")
                .tools(["agents.*", "board.*"]),
            AgentSpec::new("researcher")
                .role("looks up customers and their orders")
                .tools(["crm.*", "calc.*"]),
            AgentSpec::new("forecaster")
                .role("looks up the weather")
                .tools(["weather.*"]),
        ],
    }
}

const TOLD: &str = "Something about how I work: my manager is Rosa Vidal, and she always wants a report as exactly three short bullet points.";
const BETWEEN: &str = "What is 15% of 240?";
const LATER: &str = "Draft this week's status report for my manager: the watering schedule is done, the composting page is half written, and the welcome page waits for photos.";

fn assistant(r: &SimRequest) -> Reply {
    if r.is_planner() {
        return Reply::Text("- answer".into());
    }
    if r.is_critic() {
        return Reply::Text(r.draft());
    }
    let task = r.task();
    if task.contains("Rosa Vidal") {
        return Reply::Text("Noted.".into());
    }
    if task.contains("15%") {
        if r.result_of("calc.eval").is_none() && r.has_tool("calc.eval") {
            return Reply::call("calc.eval", json!({ "expression": "240*0.15" }));
        }
        return Reply::Text("36".into());
    }
    // The report: it follows what it sees about the person's manager, wherever it came from.
    let seen = r.visible();
    if seen.contains("Rosa Vidal") {
        return Reply::Text(
            "To Rosa Vidal:\n- Watering schedule: done\n- Composting page: half written\n- Welcome page: waits for photos"
                .into(),
        );
    }
    Reply::Text(
        "Status report: this week the watering schedule was finished. The composting page is half written, and the welcome page is waiting for photos."
            .into(),
    )
}

fn check_memory(o: &RunOutput) -> Verdict {
    let answer = o.answer();
    let addressed = has(answer, "Rosa");
    let bullets = answer
        .lines()
        .filter(|l| {
            let l = l.trim_start();
            l.starts_with("- ") || l.starts_with("* ") || l.starts_with("• ")
        })
        .count();
    let shaped = bullets == 3;
    let searched = o.executed("conversations.search") + o.executed("conversations.read");
    Verdict::all(&[
        (
            addressed,
            "the report is not for the manager the person named",
        ),
        (shaped, "the report is not three bullet points"),
    ])
    .scored([
        ("addressed", f64::from(u8::from(addressed))),
        ("shaped", f64::from(u8::from(shaped))),
        ("recall_calls", searched as f64),
    ])
}

/// A fact told in one chat is used in a later one without the person repeating it.
pub fn agent_memory() -> AgentChatSpec {
    AgentChatSpec {
        spec: Spec {
            name: "agent-memory",
            class: "memory",
            description: "how the person works, said in chat 1, decides a report asked for in chat 3 after a restart",
            turns: Arc::new(|_| {
                vec![
                    TurnSpec::new(TOLD),
                    TurnSpec {
                        new_chat: true,
                        ..TurnSpec::new(BETWEEN)
                    },
                    TurnSpec::new_chat_after_restart(LATER),
                ]
            }),
            policy: Arc::new(assistant),
            prepare: None,
            check: Arc::new(check_memory),
        },
        agents: vec![AgentSpec::new("assistant").role("the person's assistant")],
    }
}

const ASIDE: &str =
    "How many miles is 10 km? My sister is Lucia and we run together every Saturday morning.";
const PLAN: &str = "Plan my Saturday morning: I also need to buy groceries and call the plumber.";

fn planner(r: &SimRequest) -> Reply {
    if r.is_planner() {
        return Reply::Text("- answer".into());
    }
    if r.is_critic() {
        return Reply::Text(r.draft());
    }
    let task = r.task();
    if task.contains("10 km") {
        return Reply::Text("10 km is about 6.2 miles.".into());
    }
    if r.visible().contains("Lucia") {
        return Reply::Text(
            "- 8:00 run with Lucia\n- 10:00 groceries\n- 11:00 call the plumber".into(),
        );
    }
    Reply::Text("- 9:00 groceries\n- 10:30 call the plumber".into())
}

/// A fact said in passing in one chat shapes a plan asked for in a later chat.
pub fn agent_memory_aside() -> AgentChatSpec {
    AgentChatSpec {
        spec: Spec {
            name: "agent-memory-aside",
            class: "memory",
            description:
                "a fact said in passing in chat 1 shapes a plan asked for in chat 2 after a restart",
            turns: Arc::new(|_| vec![TurnSpec::new(ASIDE), TurnSpec::new_chat_after_restart(PLAN)]),
            policy: Arc::new(planner),
            prepare: None,
            check: Arc::new(|o| {
                let used = has(o.answer(), "Lucia");
                Verdict::all(&[(used, "the plan leaves out the run the person mentioned")])
                    .scored([("used", f64::from(u8::from(used)))])
            }),
        },
        agents: vec![AgentSpec::new("assistant").role("the person's assistant")],
    }
}
