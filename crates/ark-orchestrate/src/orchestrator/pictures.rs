//! The pictures a person attaches to a message (ADR 0121): read and fingerprinted when the
//! message is admitted, read again and compared when the turn starts.

use super::*;
use crate::record::TaskImage;

impl Inner {
    /// What was admitted for `spec` from the folder `root`, or why it is refused. Pictures belong to a message the
    /// person sent from their own chat: delegation, `agents.start`, schedules,
    /// group turns and results posted into a chat refuse them.
    pub(super) fn admit_images(
        &self,
        spec: &TaskSpec,
        origin: &Origin,
        root: impl FnOnce() -> Result<std::path::PathBuf, OrchError>,
    ) -> Result<Vec<TaskImage>, OrchError> {
        if spec.images.is_empty() {
            return Ok(Vec::new());
        }
        let from_person = matches!(origin, Origin::External)
            && spec.person
            && !spec.group_turn
            && !spec.reply
            && spec.report_to.is_none()
            && spec.work.is_none();
        if !from_person {
            return Err(OrchError::NotAllowed(
                "pictures go only with a message the person sends".into(),
            ));
        }
        let root = root()?;
        let paths = spec.images.clone();
        let read = off_the_runtime(|| ark_files::images(&root, &paths))
            .map_err(|error| OrchError::NotAllowed(error.to_string()))?;
        Ok(read
            .into_iter()
            .map(|image| TaskImage {
                path: image.path,
                sha256: image.sha256,
                size: image.size,
            })
            .collect())
    }

    /// The pictures of a run of `owner` that works in `folder`. Those of submitted work are the
    /// person's files; a chat's are where the chat works.
    pub(super) async fn run_pictures(
        &self,
        task: &TaskRecord,
        scope: &str,
        folder: std::path::PathBuf,
        owner: &str,
    ) -> Result<Vec<ark_model::Picture>, String> {
        let root = match task.submission {
            Some(_) => self
                .persons_folder(&ProjectId(scope.into()))
                .map_err(|error| error.to_string())?,
            None => folder,
        };
        let whose = format!("{owner}'s folder");
        self.start_pictures(&task.images, root, &whose).await
    }

    /// The person's folder of `scope`.
    pub(super) fn persons_folder(
        &self,
        scope: &ProjectId,
    ) -> Result<std::path::PathBuf, OrchError> {
        Ok(self.engine.home_dir(scope)?)
    }

    /// The admitted pictures as the model is shown them. A file that is not in the folder `root`
    /// (`whose`: how the failure names it) or is another file since admission fails the turn,
    /// naming it.
    pub(super) async fn start_pictures(
        &self,
        admitted: &[TaskImage],
        root: std::path::PathBuf,
        whose: &str,
    ) -> Result<Vec<ark_model::Picture>, String> {
        if admitted.is_empty() {
            return Ok(Vec::new());
        }
        let admitted = admitted.to_vec();
        let whose = whose.to_string();
        tokio::task::spawn_blocking(move || read_admitted(&root, &admitted, &whose))
            .await
            .map_err(|error| error.to_string())?
    }
}

/// Run file reads where they do not hold an async worker. On a multi-thread runtime the worker
/// hands its queue to another; a current-thread runtime or none has no other worker to free.
fn off_the_runtime<T>(read: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(read)
        }
        _ => read(),
    }
}

fn read_admitted(
    root: &std::path::Path,
    admitted: &[TaskImage],
    whose: &str,
) -> Result<Vec<ark_model::Picture>, String> {
    admitted
        .iter()
        .map(|was| {
            let there = ark_files::inside(root, &was.path).is_ok_and(|path| path.is_file());
            if !there {
                return Err(format!("The picture {} is not in {whose}.", was.path));
            }
            let changed = || {
                format!(
                    "The picture {} changed or was removed after it was sent.",
                    was.path
                )
            };
            let [now] = ark_files::images(root, std::slice::from_ref(&was.path))
                .map_err(|_| changed())?
                .try_into()
                .map_err(|_| changed())?;
            if now.sha256 != was.sha256 || now.size != was.size {
                return Err(changed());
            }
            Ok(ark_model::Picture {
                media_type: now.media_type,
                bytes: Arc::new(now.bytes),
            })
        })
        .collect()
}

impl Orchestrator {
    /// The pictures of an admitted General message, checked as a turn start checks them.
    pub async fn general_work_pictures(
        &self,
        receipt: &str,
    ) -> Result<(Vec<String>, Vec<ark_model::Picture>), OrchError> {
        let admitted = self.inner.engine.store.transact_records(
            self.project().id.as_str(),
            |tx| -> Result<Vec<TaskImage>, OrchError> {
                let value = tx
                    .get_record(admission::SUBMISSION, receipt)?
                    .ok_or_else(|| {
                        OrchError::NotAllowed("the admitted message is unavailable".into())
                    })?;
                Ok(serde_json::from_value::<admission::Submission>(value)?.images)
            },
        )?;
        let root = self.inner.engine.home_dir(&self.project().id)?;
        let pictures = self
            .inner
            .start_pictures(&admitted, root, "the project folder")
            .await
            .map_err(OrchError::NotAllowed)?;
        Ok((admitted.into_iter().map(|i| i.path).collect(), pictures))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pair() -> (tempfile::TempDir, Orchestrator, String) {
        let dir = tempfile::tempdir().unwrap();
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(ark_model::MockProvider::new("test", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("team", "test").unwrap();
        let o = Orchestrator::builder(&ark, &project).build().unwrap();
        o.spawn(AgentSpec::new("lead").delegates_to(["w"]))
            .await
            .unwrap();
        o.spawn(AgentSpec::new("w")).await.unwrap();
        let task = o
            .inner
            .create_task("lead", TaskSpec::new("lead's job"), Origin::External, None)
            .unwrap();
        (dir, o, task)
    }

    fn with_pictures() -> TaskSpec {
        let mut spec = TaskSpec::new("look").images(["shot.png"]);
        spec.person = true;
        spec
    }

    #[tokio::test]
    async fn delegation_and_agents_start_refuse_pictures_even_with_a_person_flag() {
        let (_dir, o, task) = pair().await;
        let delegated = o.inner.delegate("lead", &task, "w", with_pictures());
        assert!(delegated
            .unwrap_err()
            .to_string()
            .contains("only with a message the person sends"),);
        let started = o
            .inner
            .start_conversation("lead", &task, "w", with_pictures())
            .await;
        assert!(started
            .unwrap_err()
            .to_string()
            .contains("only with a message the person sends"),);
        assert_eq!(o.tasks().len(), 1, "only the lead's own task exists");
    }

    #[tokio::test]
    async fn a_refused_part_makes_no_chat_and_a_stopped_task_hands_nothing_over() {
        let (_dir, o, task) = pair().await;
        let scope = ProjectId(o.agent("lead").unwrap().scope);
        let chats = || {
            o.inner
                .engine
                .store
                .list_sessions(Some(&scope))
                .unwrap()
                .len()
        };
        let before = chats();
        let hand = |to: &str, spec| o.inner.delegate("lead", &task, to, spec);
        for spec in [TaskSpec::new(" "), TaskSpec::new("x").after(["t-none"])] {
            assert!(hand("lead", spec).is_err());
        }
        assert_eq!(chats(), before);

        // A stop that lands between the checks of a hand-over and its save.
        o.inner.stop(&task, Stop::Cancel);
        for to in ["lead", "w"] {
            assert!(hand(to, TaskSpec::new("x")).is_err(), "to {to}");
        }
        assert_eq!(o.tasks().len(), 1);
    }
}
