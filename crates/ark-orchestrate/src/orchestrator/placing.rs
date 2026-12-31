//! Which folder a task works in (ADR 0190): the person's, or a copy of its agent's own while
//! work of another agent is under way there.

use std::path::{Path, PathBuf};

use ark_core::ProjectId;
use ark_runtime::engine::AtWork;
use ark_runtime::own_copy::{self, Attached, Look, OwnCopy};

use super::Inner;
use crate::record::{Origin, TaskRecord};
use crate::OrchError;

/// An agent's own copy as the person sees it.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AgentCopy {
    #[serde(flatten)]
    pub look: Look,
    /// An agent works in it or in the person's folder now: it is brought when that ends.
    pub working: bool,
    /// Why it cannot be brought, for the person.
    pub says: Option<String>,
}

impl Inner {
    /// The scope whose folder task `id` works in: the agent's own, or, for work another agent
    /// handed on, that of the agent the person asked. One request is one piece of work.
    fn works_for(&self, id: &str) -> Option<(TaskRecord, ProjectId)> {
        let st = self.state.lock().unwrap();
        let scope = |t: &TaskRecord| {
            let own = t.execution_scope.clone();
            own.or_else(|| Some(st.agents.get(&t.owner)?.record.scope.clone()))
                .map(ProjectId)
        };
        let task = st.tasks.get(id)?.record.clone();
        let mut first = &task;
        for _ in 0..=st.tasks.len() {
            let Origin::Agent { task: from, .. } = &first.origin else {
                break;
            };
            let Some(from) = st.tasks.get(from) else {
                break;
            };
            first = &from.record;
        }
        let (own, of) = (scope(&task)?, scope(first)?);
        drop(st);
        let same = matches!(
            (self.engine.home_dir(&own), self.engine.home_dir(&of)),
            (Ok(own), Ok(of)) if own == of
        );
        Some((task, if same { of } else { own }))
    }

    /// Choose the folder of task `id` and hold it until [`leave_folder`](Self::leave_folder).
    /// A folder that cannot be found fails the run itself.
    pub(super) async fn place(&self, id: &str) {
        if self.engine.folder_of(id).is_some() {
            return;
        }
        let _one = self.engine.placing().await;
        let Some((task, of)) = self.works_for(id) else {
            return;
        };
        let Ok(home) = self.engine.home_dir(&of) else {
            return;
        };
        self.mend(&home).await;
        let shared = || {
            let others = self.under_way(&home);
            others.iter().any(|work| work.of != of.as_str())
        };
        let folder = match self.engine.workspace_dir(&of) {
            Ok(own) if own != home => own,
            // A run that goes on stays where its files are.
            _ if task.attempts > 0 || !shared() => home,
            _ => self.own_copy_for(&task, &of, home).await,
        };
        self.hold(id, &of, folder);
    }

    /// The work in the same checkout as `folder` that has not ended. A task says it ended a
    /// moment before it lets go of its folder.
    fn under_way(&self, folder: &Path) -> Vec<AtWork> {
        let held = self.engine.at_work(folder);
        let st = self.state.lock().unwrap();
        let ended = |work: &AtWork| {
            let task = st.tasks.get(&work.work);
            task.is_some_and(|task| task.record.state.is_final())
        };
        held.into_iter().filter(|work| !ended(work)).collect()
    }

    /// Put back what a Bring that was cut left in `home`, before anyone works there. Under the
    /// placing lock.
    async fn mend(&self, home: &Path) {
        if !self.under_way(home).is_empty() {
            return;
        }
        let home = home.to_path_buf();
        match tokio::task::spawn_blocking(move || own_copy::mend(&home)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "a Bring that was cut was not put back"),
            Err(error) => tracing::warn!(%error, "putting back a Bring stopped"),
        }
    }

    fn hold(&self, id: &str, of: &ProjectId, folder: PathBuf) {
        self.engine.hold_folder(AtWork {
            work: id.to_string(),
            of: of.to_string(),
            folder,
        });
    }

    /// The folder of a new copy of `home`, or `home` when none can be made of it.
    async fn own_copy_for(&self, task: &TaskRecord, of: &ProjectId, home: PathBuf) -> PathBuf {
        let (copies, of) = (self.engine.copies_dir(), of.clone());
        let name = task.owner.clone();
        let text = format!("{}\n{}", task.objective, task.context);
        let files: Vec<String> = task.images.iter().map(|image| image.path.clone()).collect();
        let from = home.clone();
        let made = tokio::task::spawn_blocking(move || {
            let attached = Attached {
                text: &text,
                files: &files,
            };
            own_copy::make(&copies, of.as_str(), &from, &name, attached)
        })
        .await;
        match made {
            Ok(Ok(Some(copy))) => copy.folder(),
            Ok(Ok(None)) => home,
            Ok(Err(error)) => {
                tracing::warn!(task = %task.id, %error, "no copy of the folder could be made: the agent shares it");
                home
            }
            Err(error) => {
                tracing::warn!(task = %task.id, %error, "making a copy of the folder stopped");
                home
            }
        }
    }

    /// The folder task `id` works in, whose scope is `scope`.
    pub(super) fn task_folder(
        &self,
        id: &str,
        scope: &ProjectId,
    ) -> Result<PathBuf, ark_runtime::AgentError> {
        match self.engine.folder_of(id) {
            Some(folder) => Ok(folder),
            None => self.engine.workspace_dir(scope),
        }
    }

    /// `brief` with where task `id` works, when that is not the person's folder alone.
    pub(super) fn with_folder_line(&self, id: &str, brief: String) -> String {
        let Some((_, of)) = self.works_for(id) else {
            return brief;
        };
        let Some(folder) = self.engine.folder_of(id) else {
            return brief;
        };
        let told = match self.engine.own_copy(&of) {
            Ok(Some(copy)) if copy.folder() == folder => copy.told(),
            _ if self
                .under_way(&folder)
                .iter()
                .any(|work| work.of != of.as_str()) =>
            {
                own_copy::SHARED.to_string()
            }
            _ => return brief,
        };
        format!("{brief}\n\n{told}")
    }

    /// Tasks a stopped process left go on where they were: they hold their folders before any
    /// other work chooses one.
    pub(super) fn hold_left(&self, ids: &[String]) {
        for id in ids {
            let Some((task, of)) = self.works_for(id) else {
                continue;
            };
            if task.attempts == 0 {
                continue;
            }
            if let Ok(folder) = self.engine.workspace_dir(&of) {
                if let Err(error) = own_copy::mend(&folder) {
                    tracing::warn!(%error, "a Bring that was cut was not put back");
                }
                self.hold(id, &of, folder);
            }
        }
    }

    /// Task `id` ended: its folder is free, and a copy nobody needs goes.
    pub(super) async fn leave_folder(&self, id: &str) {
        let of = self.works_for(id).map(|(_, of)| of);
        self.engine.free_folder(id);
        if let Some(of) = of {
            self.tidy(&of).await;
        }
    }

    /// Remove the copy of `scope` when no work and no command is in it and nothing would be
    /// lost.
    async fn tidy(&self, scope: &ProjectId) {
        let _one = self.engine.placing().await;
        let Ok(home) = self.engine.home_dir(scope) else {
            return;
        };
        self.mend(&home).await;
        let copy = self.engine.own_copy(scope).ok().flatten();
        let copy = copy.filter(|copy| !self.in_use(copy));
        let (copies, of) = (self.engine.copies_dir(), scope.clone());
        let tidied = tokio::task::spawn_blocking(move || {
            own_copy::clear(&copies, of.as_str(), &home);
            copy.map_or(Ok(false), |copy| copy.tidy())
        });
        match tidied.await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(scope = %scope, %error, "an agent's copy of the folder stayed")
            }
            Err(error) => {
                tracing::warn!(scope = %scope, %error, "removing an agent's copy stopped")
            }
        }
    }

    fn in_use(&self, copy: &OwnCopy) -> bool {
        let folder = copy.folder();
        let serves = self.processes.as_ref().is_some_and(|processes| {
            processes.list_for(&folder).iter().any(|process| {
                use ark_sdk::prelude::ark_proc::State;
                matches!(process.state, State::Running | State::Ready)
            })
        });
        serves || !self.under_way(&folder).is_empty()
    }

    /// Remove the copies of this project's agents that nobody needs.
    pub(super) async fn tidy_copies(&self) {
        for scope in own_copy::scopes(&self.engine.copies_dir()) {
            let scope = ProjectId(scope);
            let ours = self.engine.store.get_project(&scope).ok().flatten();
            if ours.is_some_and(|p| p.parent.as_ref() == Some(&self.project.id)) {
                self.tidy(&scope).await;
            }
        }
    }

    fn copy_of(&self, agent: &str) -> Result<(ProjectId, Option<OwnCopy>), OrchError> {
        let scope = self
            .scope_of(agent)
            .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
        let copy = self.engine.own_copy(&scope)?;
        Ok((scope, copy))
    }

    /// Why the copy of `scope` waits: work under way on either side of it.
    fn busy(&self, scope: &ProjectId, copy: &OwnCopy) -> Result<Option<&'static str>, OrchError> {
        if !self.under_way(&copy.folder()).is_empty() {
            return Ok(Some("The agent is still working."));
        }
        let home = self.engine.home_dir(scope)?;
        Ok((!self.under_way(&home).is_empty())
            .then_some("Another agent is working in your folder."))
    }

    /// What `agent`'s own copy holds that the person's folder does not. `None` when it works in
    /// the person's folder.
    pub(super) async fn agent_copy(&self, agent: &str) -> Result<Option<AgentCopy>, OrchError> {
        let (scope, copy) = self.copy_of(agent)?;
        let Some(copy) = copy else {
            return Ok(None);
        };
        let busy = self.busy(&scope, &copy)?;
        if let Ok(home) = self.engine.home_dir(&scope) {
            let _one = self.engine.placing().await;
            self.mend(&home).await;
        }
        let looked = tokio::task::spawn_blocking(move || copy.look());
        let look = looked
            .await
            .map_err(|error| OrchError::NotAllowed(error.to_string()))?
            .map_err(|error| OrchError::NotAllowed(error.to_string()))?;
        let says = busy.map(str::to_string).or_else(|| look.bring.refusal());
        Ok(Some(AgentCopy {
            look,
            working: busy.is_some(),
            says,
        }))
    }

    /// Put `agent`'s work into the person's folder, exactly as `seen` showed it. How many files
    /// changed there.
    pub(super) async fn bring_agent(&self, agent: &str, seen: &str) -> Result<usize, OrchError> {
        let (scope, copy) = self.copy_of(agent)?;
        let copy =
            copy.ok_or_else(|| OrchError::NotAllowed("The agent has nothing to bring.".into()))?;
        let brought = {
            let _one = self.engine.placing().await;
            if let Some(busy) = self.busy(&scope, &copy)? {
                return Err(OrchError::InProgress(busy.into()));
            }
            let (seen, agent) = (seen.to_string(), agent.to_string());
            tokio::task::spawn_blocking(move || copy.bring(&seen, &agent))
                .await
                .map_err(|error| OrchError::NotAllowed(error.to_string()))??
        };
        self.tidy(&scope).await;
        Ok(brought)
    }
}
