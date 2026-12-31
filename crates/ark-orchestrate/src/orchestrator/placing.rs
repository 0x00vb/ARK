//! Which folder a task works in (ADR 0190): the person's, or a copy of its chat's own while
//! work of another chat is under way there.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ark_core::ProjectId;
use ark_runtime::engine::AtWork;
use ark_runtime::own_copy::{self, Attached, Look, OwnCopy, Ran, Whose};
use ark_runtime::session::Session;

use super::{now_ms, threads, Inner, State};
use crate::record::{Origin, TaskRecord};
use crate::OrchError;

/// A chat's own copy as the person sees it.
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
    /// The chat whose folder task `id` works in: the task's own, or, for work another agent
    /// handed on, the one the person asked in. One request is one piece of work.
    fn works_for(&self, id: &str) -> Option<(TaskRecord, Whose)> {
        let st = self.state.lock().unwrap();
        let task = st.tasks.get(id)?.record.clone();
        let own = chat_of(&st, &task)?;
        let of = chat_of(&st, first_request(&st, &task))?;
        drop(st);
        let same = matches!(
            (self.engine.home_dir(&own.scope), self.engine.home_dir(&of.scope)),
            (Ok(own), Ok(of)) if own == of
        );
        Some((task, if same { of } else { own }))
    }

    /// The agent whose first chat task `id` works for has that chat from now on, so its work is
    /// found by one name before and after the first run.
    fn name_chat(&self, id: &str) -> Result<(), OrchError> {
        let agents = {
            let st = self.state.lock().unwrap();
            let Some(task) = st.tasks.get(id) else {
                return Ok(());
            };
            [&task.record, first_request(&st, &task.record)]
                .into_iter()
                .filter(|task| task.conversation.is_none() && task.thread.is_none())
                .filter_map(|task| st.agents.get(&task.owner))
                .map(|agent| agent.record.clone())
                .filter(|agent| !agent.on_program())
                .collect::<Vec<_>>()
        };
        for mut agent in agents {
            if let Some(chat) = &agent.session {
                // A chat that was deleted: the next one is new work, with its own folder.
                if !matches!(Session::open(&self.engine, chat), Ok(None)) {
                    continue;
                }
                let _ = self.update_agent(&agent.name, |a| a.session = None);
                agent.session = None;
            }
            let chat = self.first_chat(&agent)?;
            self.state.lock().unwrap().unopened.insert(chat);
        }
        Ok(())
    }

    /// `chat` of `agent`, or its first one. An empty name is no chat: an agent on a program has
    /// none, and neither has a message that starts one.
    pub(super) fn whose(&self, agent: &str, chat: Option<&str>) -> Result<Whose, OrchError> {
        let st = self.state.lock().unwrap();
        let agent = st
            .agents
            .get(agent)
            .ok_or_else(|| OrchError::UnknownAgent(agent.into()))?;
        let chat = match chat {
            None => agent.record.session.clone().unwrap_or_default(),
            Some(chat) => chat.to_string(),
        };
        Ok(Whose {
            scope: ProjectId(agent.record.scope.clone()),
            chat,
        })
    }

    /// Choose the folder of task `id` and hold it until [`leave_folder`](Self::leave_folder).
    /// A folder that cannot be found fails the run itself.
    pub(super) async fn choose_folder(&self, id: &str) {
        if self.engine.folder_of(id).is_some() {
            return;
        }
        let _one = self.engine.placing().await;
        if let Err(error) = self.name_chat(id) {
            tracing::warn!(task = %id, %error, "the agent's first chat could not be made yet");
        }
        let Some((task, of)) = self.works_for(id) else {
            return;
        };
        let Ok(home) = self.engine.home_dir(&of.scope) else {
            return;
        };
        self.mend(&home).await;
        // Work of this chat that is in the person's folder now keeps the rest of it there.
        let shared = || {
            let others = self.under_way(&home);
            others.iter().all(|work| work.of != of) && !others.is_empty()
        };
        let folder = match self.engine.chat_dir(&of) {
            Ok(own) if own != home => own,
            // A run that goes on stays where its files are, and so does a chat. One the person
            // runs again (no start time) is placed anew.
            _ if (task.attempts > 0 && task.started_ms.is_some())
                || !shared()
                || self.left_work(&of, &home).await =>
            {
                home
            }
            _ => self.own_copy_for(&task, &of, home).await,
        };
        self.hold(id, &of, folder);
    }

    /// Whether what the runs of `of` did in `home` is still only there.
    async fn left_work(&self, of: &Whose, home: &Path) -> bool {
        let runs = self.runs_of(of);
        let ran: Vec<Ran> = runs
            .iter()
            .map(|run| {
                Ran {
                    // One asked to run again has no start: what its tools wrote still counts.
                    from: run.started_ms.unwrap_or_else(now_ms),
                    to: run.finished_ms.unwrap_or_else(now_ms),
                }
            })
            .collect();
        let (me, home) = (self.arc(), home.to_path_buf());
        let left = tokio::task::spawn_blocking(move || {
            own_copy::holds_work(&home, &ran, || me.files_of(&runs))
        });
        match left.await {
            Ok(Ok(left)) => left,
            // The person's folder is the one that cannot hide its work.
            Ok(Err(error)) => {
                tracing::warn!(chat = %of.chat, %error, "git did not say whether the chat left work");
                true
            }
            Err(error) => {
                tracing::warn!(chat = %of.chat, %error, "looking for the chat's work stopped");
                true
            }
        }
    }

    /// Every run of the chat `of`, and of the work it handed on.
    fn runs_of(&self, of: &Whose) -> Vec<TaskRecord> {
        let st = self.state.lock().unwrap();
        st.tasks
            .values()
            .map(|task| &task.record)
            .filter(|task| task.started_ms.is_some() || !task.tool_calls.is_empty())
            .filter(|task| chat_of(&st, first_request(&st, task)).as_ref() == Some(of))
            .cloned()
            .collect()
    }

    /// The files the tools of `runs` say they wrote.
    fn files_of(&self, runs: &[TaskRecord]) -> BTreeSet<String> {
        let store = &self.engine.store;
        let mut files = BTreeSet::new();
        for run in runs {
            let Some(scope) = self.scope_of(&run.owner) else {
                continue;
            };
            for call in run.tool_calls.iter().filter(|c| !c.invocation.is_empty()) {
                let Ok(Some(call)) = store.get_invocation(&scope, &call.invocation) else {
                    continue;
                };
                files.extend(call.produced.iter().filter_map(|made| {
                    let made = store.resolve_artifact(&scope, made.as_str()).ok()??;
                    made.meta["path"].as_str().map(str::to_string)
                }));
            }
        }
        files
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

    fn hold(&self, id: &str, of: &Whose, folder: PathBuf) {
        self.engine.hold_folder(AtWork {
            work: id.to_string(),
            of: of.clone(),
            folder,
        });
    }

    /// The folder of a new copy of `home`, or `home` when none can be made of it.
    async fn own_copy_for(&self, task: &TaskRecord, of: &Whose, home: PathBuf) -> PathBuf {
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
            own_copy::make(&copies, &of, &from, &name, attached)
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

    /// The folder task `id` works in, whose own scope is `scope`.
    pub(super) fn task_folder(
        &self,
        id: &str,
        scope: &ProjectId,
    ) -> Result<PathBuf, ark_runtime::AgentError> {
        match self.engine.folder_of(id) {
            Some(folder) => Ok(folder),
            None => match self.works_for(id) {
                Some((_, of)) => self.engine.chat_dir(&of),
                None => self.engine.home_dir(scope),
            },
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
            _ if self.under_way(&folder).iter().any(|work| work.of != of) => {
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
            if let Ok(folder) = self.engine.chat_dir(&of) {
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
            self.tidy(&of.scope).await;
        }
    }

    /// Remove each copy a chat of `scope` has when no work and no command is in it and nothing
    /// would be lost.
    async fn tidy(&self, scope: &ProjectId) {
        let _one = self.engine.placing().await;
        let Ok(home) = self.engine.home_dir(scope) else {
            return;
        };
        self.mend(&home).await;
        let mut free = self.engine.own_copies(scope).unwrap_or_default();
        free.retain(|copy| !self.in_use(copy));
        let (copies, of) = (self.engine.copies_dir(), scope.clone());
        let tidied = tokio::task::spawn_blocking(move || {
            own_copy::clear(&copies, &of, &home);
            for copy in free {
                if let Err(error) = copy.tidy() {
                    tracing::warn!(copy = %copy.folder().display(), %error, "a chat's copy of the folder stayed");
                }
            }
        });
        if let Err(error) = tidied.await {
            tracing::warn!(scope = %scope, %error, "removing the copies of an agent stopped");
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

    /// Why the copy of a chat of `scope` waits: work under way on either side of it.
    fn busy(&self, scope: &ProjectId, copy: &OwnCopy) -> Result<Option<&'static str>, OrchError> {
        if !self.under_way(&copy.folder()).is_empty() {
            return Ok(Some("The agent is still working."));
        }
        let home = self.engine.home_dir(scope)?;
        Ok((!self.under_way(&home).is_empty()).then_some("An agent is working in your folder."))
    }

    /// What the copy of a chat of `agent` holds that the person's folder does not. `None` when it
    /// works in the person's folder.
    pub(super) async fn agent_copy(
        &self,
        agent: &str,
        chat: Option<&str>,
    ) -> Result<Option<AgentCopy>, OrchError> {
        let whose = self.whose(agent, chat)?;
        let scope = &whose.scope;
        let Some(copy) = self.engine.own_copy(&whose)? else {
            return Ok(None);
        };
        let busy = self.busy(scope, &copy)?;
        if let Ok(home) = self.engine.home_dir(scope) {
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

    /// Put the work of a chat of `agent` into the person's folder, exactly as `seen` showed it.
    /// How many files changed there.
    pub(super) async fn bring_agent(
        &self,
        agent: &str,
        chat: Option<&str>,
        seen: &str,
    ) -> Result<usize, OrchError> {
        let whose = self.whose(agent, chat)?;
        let scope = &whose.scope;
        let copy = self.engine.own_copy(&whose)?;
        let copy =
            copy.ok_or_else(|| OrchError::NotAllowed("The agent has nothing to bring.".into()))?;
        let brought = {
            let _one = self.engine.placing().await;
            if let Some(busy) = self.busy(scope, &copy)? {
                return Err(OrchError::InProgress(busy.into()));
            }
            let (seen, agent) = (seen.to_string(), agent.to_string());
            tokio::task::spawn_blocking(move || copy.bring(&seen, &agent))
                .await
                .map_err(|error| OrchError::NotAllowed(error.to_string()))??
        };
        self.tidy(scope).await;
        Ok(brought)
    }
}

/// The task a person or a program outside asked for, that `task` is a part of.
fn first_request<'a>(st: &'a State, task: &'a TaskRecord) -> &'a TaskRecord {
    let mut first = task;
    for _ in 0..=st.tasks.len() {
        let Origin::Agent { task: from, .. } = &first.origin else {
            break;
        };
        let Some(from) = st.tasks.get(from) else {
            break;
        };
        first = &from.record;
    }
    first
}

/// The chat `task` runs in.
fn chat_of(st: &State, task: &TaskRecord) -> Option<Whose> {
    let agent = &st.agents.get(&task.owner)?.record;
    let scope = task.execution_scope.as_ref().unwrap_or(&agent.scope);
    let chat = task.conversation.clone();
    Some(Whose {
        scope: ProjectId(scope.clone()),
        chat: chat
            .or_else(|| threads::turn_chat(task, agent))
            .unwrap_or_default(),
    })
}
