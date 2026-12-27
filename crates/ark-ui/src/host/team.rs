//! The `team` call (ADR 0163): a project's team set up and followed by a program the person
//! connected, or by the window. What it does is in [`ark_interact::team`].

use std::sync::Arc;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::ark_sdk::prelude::ProjectId;
use ark_interact::team::{self, TeamSchedule, TeamSetup, TeamTask};
use serde_json::{json, Value};

use super::Host;

/// The name window calls carry: they are bounded like a program's.
pub(super) const WINDOW: &str = "this window";

impl Host {
    /// A call from the operator socket: nothing but [`crate::operator_scope`] is served.
    pub(crate) async fn operator_call(
        self: &Arc<Self>,
        program: &str,
        method: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        anyhow::ensure!(
            crate::operator_scope::allowed(method),
            "a connected program cannot do that; the person does it in ARK"
        );
        match method {
            "team" => self.team(program, params).await,
            _ => {
                let projects = self.team_projects()?;
                Ok(json!(projects
                    .iter()
                    .map(|(id, name)| json!({ "id": id, "name": name }))
                    .collect::<Vec<_>>()))
            }
        }
    }

    fn team_projects(&self) -> anyhow::Result<Vec<(String, String)>> {
        let current = self.project()?.id;
        Ok(
            ark_interact::interaction::list_projects(&self.engine, &current)?
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect(),
        )
    }

    /// The project `named` (an id or a name; empty: the one the window shows), if it exists.
    fn team_project(&self, named: &str) -> anyhow::Result<Option<(String, String)>> {
        let projects = self.team_projects()?;
        if named.is_empty() {
            let current = self.project()?.id.as_str().to_string();
            return Ok(projects.into_iter().find(|(id, _)| *id == current));
        }
        if let Some(found) = projects.iter().find(|(id, _)| id == named) {
            return Ok(Some(found.clone()));
        }
        let mut same = projects
            .into_iter()
            .filter(|(_, name)| name.eq_ignore_ascii_case(named));
        let found = same.next();
        anyhow::ensure!(
            same.next().is_none(),
            "more than one project is named `{named}`: give its id"
        );
        Ok(found)
    }

    fn team_orchestrator(&self, id: &str) -> anyhow::Result<Orchestrator> {
        anyhow::ensure!(
            !ark_interact::held::is_mirror(&self.engine, id),
            "this project is on another computer: run its team there"
        );
        self.siblings
            .project_orchestrator(&ProjectId(id.to_string()))
    }

    pub(super) async fn team(
        self: &Arc<Self>,
        program: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let text = |k: &str| params[k].as_str().unwrap_or_default().trim().to_string();
        let op = text("op");
        let named = text("project");
        anyhow::ensure!(
            named.chars().count() <= 80,
            "the project's name is too long"
        );
        if op == "set" || op == "plan" || (op == "schedule" && text("schedule").is_empty()) {
            return self.team_change(program, &op, &named, params).await;
        }
        // A task id is enough to find its project.
        if op == "result" && named.is_empty() {
            let task = text("task");
            for (id, name) in self.team_projects()? {
                let Ok(o) = self.team_orchestrator(&id) else {
                    continue;
                };
                if o.task(&task).is_some() {
                    return self.team_result(&o, program, (id, name), params).await;
                }
            }
            anyhow::bail!("there is no task `{task}` of yours");
        }
        let (id, name) = self
            .team_project(&named)?
            .ok_or_else(|| anyhow::anyhow!("there is no project `{named}` here"))?;
        let o = self.team_orchestrator(&id)?;
        let project = json!({ "id": id, "name": name });
        match op.as_str() {
            "status" => {
                let mut out = team::status(&o, program)?;
                out["project"] = project;
                out["projects"] = json!(self
                    .team_projects()?
                    .into_iter()
                    .map(|(_, name)| name)
                    .collect::<Vec<_>>());
                Ok(out)
            }
            "send" => {
                let after = serde_json::from_value(params["after"].clone()).unwrap_or_default();
                let task = team::send(&o, program, &text("agent"), &text("task"), after)?;
                self.team_changed();
                Ok(json!({ "project": project, "task": task }))
            }
            "result" => self.team_result(&o, program, (id, name), params).await,
            "schedule" => {
                anyhow::ensure!(
                    text("action") == "pause",
                    "a program pauses its schedules; the person resumes them in ARK"
                );
                team::pause(&o, program, &text("schedule"))?;
                self.team_changed();
                Ok(json!({ "project": project, "paused": true }))
            }
            other => anyhow::bail!("there is no team operation `{other}`"),
        }
    }

    async fn team_result(
        &self,
        o: &Orchestrator,
        program: &str,
        (id, name): (String, String),
        params: &Value,
    ) -> anyhow::Result<Value> {
        let task = params["task"].as_str().unwrap_or_default();
        let wait = params["wait_secs"].as_u64().unwrap_or(0);
        let mut out = team::result(o, program, task, wait).await?;
        out["project"] = json!({ "id": id, "name": name });
        Ok(out)
    }

    /// Set up, plan or schedule: everything is checked before the first change.
    async fn team_change(
        self: &Arc<Self>,
        program: &str,
        op: &str,
        named: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let setup = match op {
            "set" => serde_json::from_value(params["input"].clone())?,
            "plan" => TeamSetup {
                tasks: serde_json::from_value::<Vec<TeamTask>>(params["tasks"].clone())?,
                ..Default::default()
            },
            _ => TeamSetup {
                schedules: vec![TeamSchedule {
                    agent: params["agent"].as_str().unwrap_or_default().into(),
                    task: params["task"].as_str().unwrap_or_default().into(),
                    when: serde_json::from_value(params["when"].clone())?,
                }],
                ..Default::default()
            },
        };
        // One change at a time: a second call with the same names sees the first.
        let _one = self.team_lock.lock().await;
        let found = self.team_project(named)?;
        anyhow::ensure!(
            found.is_some() || (op == "set" && !named.is_empty()),
            "there is no project `{named}` here"
        );
        let here = match &found {
            Some((id, _)) => Some(self.team_orchestrator(id)?),
            None => None,
        };
        let models = match &here {
            Some(o) => o.models().clone(),
            None => self
                .siblings
                .project_orchestrator(&self.project()?.id)?
                .models()
                .clone(),
        };
        let name = found.as_ref().map_or(named, |(_, n)| n.as_str());
        let checked =
            team::check(here.as_ref(), &models, &self.engine, name, program, setup).await?;
        let (id, name, made) = match found {
            Some((id, name)) => (id, name, false),
            None => {
                let p = self.engine.create_project(named, "")?;
                (p.id.as_str().to_string(), p.name, true)
            }
        };
        let o = self.team_orchestrator(&id)?;
        let report = team::apply(&o, &self.engine, program, checked).await;
        self.team_changed();
        let mut report = serde_json::to_value(report?)?;
        if made {
            report["made"]
                .as_array_mut()
                .expect("a list")
                .insert(0, json!(format!("project {name}")));
        }
        report["project"] = json!({ "id": id, "name": name });
        Ok(report)
    }

    /// The sidebar lists agents again.
    fn team_changed(&self) {
        self.emit(json!({ "kind": "attention", "linked": true }));
    }
}
