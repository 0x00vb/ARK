//! An agent's own copy of the person's folder (ADR 0190), as the window asks for it: what it
//! holds, bringing it, and the commands that run in it.

use std::path::{Path, PathBuf};

use ark_interact::ark_orchestrate::Orchestrator;
use ark_sdk::prelude::ark_proc::Processes;
use ark_sdk::prelude::ProjectId;
use serde_json::{json, Value};

use super::Host;

impl Host {
    /// The `agent_folder` operation of `agent`. With `path` it changes the folder. With `copy`
    /// it also answers what the agent's own copy holds (each file's diff with `diffs`), and with
    /// `bring`, the `seen` of that answer, puts exactly that into the person's folder first.
    pub(super) async fn agent_folder_op(
        &self,
        o: &Orchestrator,
        agent: &str,
        input: &Value,
    ) -> anyhow::Result<Value> {
        let change = Self::folder_change(input.get("path"), false)?;
        let brought = match input.get("bring") {
            None => None,
            Some(Value::String(seen)) if change.is_none() => {
                Some(o.bring_agent(agent, seen).await?)
            }
            Some(_) => anyhow::bail!("`bring` is the `seen` of the copy, and comes without `path`"),
        };
        let mut answer = self.agent_folder_of(o, agent, change)?;
        if let Some(files) = brought {
            answer["brought"] = json!(files);
        }
        if input["copy"].as_bool() == Some(true) {
            let mut copy = o.agent_copy(agent).await?;
            if input["diffs"].as_bool() != Some(true) {
                let files = copy.iter_mut().flat_map(|copy| &mut copy.look.files);
                files.for_each(|file| file.diff = None);
            }
            answer["copy"] = serde_json::to_value(copy)?;
        }
        Ok(answer)
    }

    /// Where the commands of a project run: its folder, and the copies its agents have of it.
    fn process_folders(&self, project: &ProjectId, workspace: &Path) -> Vec<PathBuf> {
        let mut folders = vec![workspace.to_path_buf()];
        let agents = self.engine.store.list_projects().unwrap_or_default();
        folders.extend(
            agents
                .iter()
                .filter(|agent| agent.parent.as_ref() == Some(project))
                .filter(|agent| {
                    self.engine
                        .home_dir(&agent.id)
                        .is_ok_and(|home| home == workspace)
                })
                .filter_map(|agent| Some(self.engine.own_copy(&agent.id).ok()??.folder())),
        );
        folders
    }

    /// The commands of a project, those that run first.
    pub(super) fn project_processes(
        &self,
        processes: &Processes,
        project: &ProjectId,
        workspace: &Path,
    ) -> Vec<ark_sdk::prelude::ark_proc::Info> {
        use ark_sdk::prelude::ark_proc::State;
        let mut all: Vec<_> = self
            .process_folders(project, workspace)
            .iter()
            .flat_map(|folder| processes.list_for(folder))
            .collect();
        all.sort_by_key(|i| !matches!(i.state, State::Running | State::Ready));
        all
    }

    /// The folder of `project` that command `id` runs in, else `workspace`.
    pub(super) fn process_folder(
        &self,
        id: &str,
        project: &ProjectId,
        workspace: &Path,
    ) -> PathBuf {
        let processes = self.processes.as_ref();
        let root = processes.and_then(|p| p.get(id)).map(|info| info.project);
        self.process_folders(project, workspace)
            .into_iter()
            .find(|folder| root.as_deref() == folder.to_str())
            .unwrap_or_else(|| workspace.to_path_buf())
    }

    /// The projects that show the commands of folder `root`: the one it is the folder of, and
    /// for an agent's copy also the one it is a copy of.
    pub(super) fn projects_of_folder(&self, root: &Path) -> Vec<ProjectId> {
        let projects = self.engine.store.list_projects().unwrap_or_default();
        let Some(at) = projects.iter().find(|p| {
            self.engine
                .workspace_dir(&p.id)
                .is_ok_and(|folder| folder == root)
        }) else {
            return Vec::new();
        };
        let copied = at
            .parent
            .clone()
            .filter(|_| self.engine.home_dir(&at.id).is_ok_and(|home| home != root));
        std::iter::once(at.id.clone()).chain(copied).collect()
    }
}
