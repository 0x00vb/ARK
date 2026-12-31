//! Who works with whom: the one rule the window's Agents canvas (the graph's `links`) and the
//! phone (`GET /client/v1/agents`) both draw.

use std::collections::{BTreeMap, HashMap, HashSet};

use ark_interact::ark_orchestrate::{
    project_handoffs, AgentRecord, EdgeKind, Graph, MessageEdge, Origin, TaskState,
};
use ark_interact::links::State;
use ark_interact::state_view;
use ark_protocol::{AgentFlow, AgentLink};
use serde_json::Value;

use super::Host;

/// The lines between a project's `agents` (name, whom it may hand work to), one per direction.
/// `may`: the list of `from` names `to` (one that hands work to every agent has no such lines:
/// they would say nothing). `flow`: live while `to` works on what `from` asked, past once they
/// have worked together or written.
fn agent_links<'a>(
    project: &str,
    agents: impl IntoIterator<Item = (&'a str, &'a [String])>,
    handed: impl IntoIterator<Item = (&'a Origin, &'a str, TaskState)>,
    wrote: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<AgentLink> {
    let agents: Vec<_> = agents.into_iter().collect();
    let known: HashSet<&str> = agents.iter().map(|(name, _)| *name).collect();
    let mut links: BTreeMap<(&str, &str), (bool, AgentFlow)> = BTreeMap::new();
    let mut link = |from: &'a str, to: &'a str, may: bool, flow: AgentFlow| {
        if from != to && known.contains(from) && known.contains(to) {
            let line = links.entry((from, to)).or_insert((false, AgentFlow::None));
            *line = (line.0 || may, line.1.max(flow));
        }
    };
    for &(from, list) in &agents {
        if !list.iter().any(|to| to == "*") {
            for to in list {
                link(from, to, true, AgentFlow::None);
            }
        }
    }
    for (from, to) in wrote {
        link(from, to, false, AgentFlow::Past);
    }
    for (origin, owner, state) in handed {
        if let Origin::Agent { agent, .. } = origin {
            let flow = match state_view::task(state).live {
                true => AgentFlow::Live,
                false => AgentFlow::Past,
            };
            link(agent, owner, false, flow);
        }
    }
    links
        .into_iter()
        .map(|((from, to), (may, flow))| AgentLink {
            project: project.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            may,
            flow,
        })
        .collect()
}

/// The links of an open project's graph.
pub(super) fn graph_links(g: &Graph) -> Vec<AgentLink> {
    let name = |id: &'_ str| id.strip_prefix("agent:").map(str::to_string);
    let wrote: Vec<(String, String)> = g
        .edges
        .iter()
        .filter(|e| matches!(e.kind, EdgeKind::Message))
        .filter_map(|e| Some((name(&e.from)?, name(&e.to)?)))
        .collect();
    agent_links(
        &g.project,
        g.agents
            .iter()
            .map(|a| (a.name.as_str(), a.delegates_to.as_slice())),
        g.tasks
            .iter()
            .map(|t| (&t.origin, t.owner.as_str(), t.state)),
        wrote.iter().map(|(a, b)| (a.as_str(), b.as_str())),
    )
}

impl Host {
    /// The links of a project of this computer, from the store: no orchestrator is opened.
    pub(super) fn stored_links(&self, project: &str) -> anyhow::Result<Vec<AgentLink>> {
        let store = &self.engine.store;
        let agents: Vec<AgentRecord> = store
            .list_records("orch_agent", Some(project))?
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        let wrote: Vec<MessageEdge> = store
            .list_records("orch_message", Some(project))?
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        let tasks = project_handoffs(&self.engine, project)?;
        Ok(agent_links(
            project,
            agents
                .iter()
                .map(|a| (a.name.as_str(), a.spec.delegates_to.as_slice())),
            tasks.iter().map(|t| (&t.origin, t.owner.as_str(), t.state)),
            wrote.iter().map(|m| (m.from.as_str(), m.to.as_str())),
        ))
    }

    /// The links between the agents `rows` lists: this computer's, then what each computer
    /// that answers said of its own.
    pub(crate) fn client_agent_links(&self, rows: &Value) -> anyhow::Result<Vec<AgentLink>> {
        // Where each listed agent runs: "" is here.
        let listed: HashMap<(&str, &str), &str> = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let key = (row["project"].as_str()?, row["name"].as_str()?);
                Some((key, row["place"].as_str().unwrap_or("")))
            })
            .collect();
        let on = |place: &str, l: &AgentLink| {
            [&l.from, &l.to]
                .iter()
                .all(|name| listed.get(&(l.project.as_str(), name.as_str())) == Some(&place))
        };
        let mut links = Vec::new();
        let projects: HashSet<&str> = listed
            .iter()
            .filter(|(_, place)| place.is_empty())
            .map(|((project, _), _)| *project)
            .collect();
        for project in projects {
            links.extend(
                self.stored_links(project)?
                    .into_iter()
                    .filter(|l| on("", l)),
            );
        }
        for (place, theirs) in self.place_links.lock().unwrap().iter() {
            if self.links.state(place) == Some(State::Ok) {
                links.extend(theirs.iter().filter(|l| on(place, l)).cloned());
            }
        }
        links.sort_by(|a, b| (&a.project, &a.from, &a.to).cmp(&(&b.project, &b.from, &b.to)));
        Ok(links)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::ark_orchestrate::{project_tasks, TaskRecord};
    use ark_sdk::prelude::{Engine, Registry};
    use ark_store::Store;
    use serde_json::json;

    #[test]
    fn one_task_per_hand_off_draws_the_lines_every_task_draws() {
        let root = tempfile::tempdir().unwrap();
        let engine = Engine::new(Store::open(root.path()).unwrap(), Registry::new());
        let names = ["lead", "dev", "qa", "writer", "gone"];
        let states = [
            "pending",
            "queued",
            "running",
            "waiting",
            "suspended",
            "done",
            "failed",
            "cancelled",
        ];
        for n in 0..2_000 {
            // Mostly finished work, as a used store has, with a few of every state.
            let state = if n % 97 == 0 {
                states[n / 97 % 8]
            } else {
                "done"
            };
            let origin = match n % 11 {
                0 => json!({ "by": "external" }),
                _ => json!({ "by": "agent", "agent": names[n % 4], "task": "t" }),
            };
            let mut task = json!({ "id": format!("t{n}"), "project": "p", "owner": names[n / 3 % 5],
                "objective": "work", "origin": origin, "state": state, "created_ms": n });
            // Records that do not read, first of their kind, and a kind that has only those.
            if n < 30 || (n % 97 == 0 && n / 97 % 8 == 2) {
                task.as_object_mut().unwrap().remove("objective");
            }
            engine
                .store
                .put_record("orch_task", &format!("t{n}"), "p", &task)
                .unwrap();
        }
        let lines = |tasks: &[TaskRecord]| {
            let none: &[String] = &[];
            let agents = names[..4].iter().map(|name| (*name, none));
            let handed = tasks.iter().map(|t| (&t.origin, t.owner.as_str(), t.state));
            let links = agent_links("p", agents, handed, [("qa", "lead")]);
            serde_json::to_string(&links).unwrap()
        };
        let every = project_tasks(&engine, "p").unwrap();
        let one_each = project_handoffs(&engine, "p").unwrap();
        assert_eq!(lines(&one_each), lines(&every));
        assert!(lines(&every).contains("live") && lines(&every).contains("past"));
        assert!(one_each.len() <= 4 * 5 * 8, "{}", one_each.len());
    }

    #[test]
    fn links_say_who_may_hand_work_and_what_went_between_them() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        // "all" reaches everyone: no line of its own, only the work it really handed.
        let (lead, all, none) = (names(&["dev"]), names(&["dev", "*"]), names(&[]));
        let by = |agent: &str| Origin::Agent {
            agent: agent.to_string(),
            task: "t".to_string(),
        };
        let (lead_asked, dev_asked, all_asked, person) =
            (by("lead"), by("dev"), by("all"), Origin::External);
        let of = |handed: Vec<(&Origin, &str, TaskState)>, wrote: Vec<(&str, &str)>| {
            let agents: [(&str, &[String]); 4] = [
                ("lead", &lead),
                ("dev", &none),
                ("qa", &none),
                ("all", &all),
            ];
            agent_links("p", agents, handed, wrote)
                .into_iter()
                .map(|l| (format!("{}>{}", l.from, l.to), l.may, l.flow))
                .collect::<Vec<_>>()
        };
        let line = |key: &str, may, flow| (key.to_string(), may, flow);
        // Allowed, and never did.
        assert_eq!(
            of(vec![], vec![]),
            [line("lead>dev", true, AgentFlow::None)]
        );
        assert_eq!(
            of(
                vec![
                    (&lead_asked, "dev", TaskState::Running),
                    // A later one that ended leaves the line live.
                    (&lead_asked, "dev", TaskState::Done),
                    (&dev_asked, "qa", TaskState::Done),
                    (&all_asked, "qa", TaskState::Queued),
                    (&dev_asked, "lead", TaskState::Suspended),
                    (&person, "qa", TaskState::Running),
                    (&lead_asked, "gone", TaskState::Running),
                    (&dev_asked, "dev", TaskState::Running),
                ],
                vec![("qa", "lead"), ("user", "dev")],
            ),
            [
                line("all>qa", false, AgentFlow::Live),
                line("dev>lead", false, AgentFlow::Past),
                line("dev>qa", false, AgentFlow::Past),
                line("lead>dev", true, AgentFlow::Live),
                line("qa>lead", false, AgentFlow::Past),
            ]
        );
    }
}
