use super::*;

fn fixture() -> (tempfile::TempDir, Ark, Project) {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("test", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "test").unwrap();
    (dir, ark, project)
}

fn test_models() -> Arc<dyn ModelResolver> {
    let mut builder = crate::Models::builder().default_model("test");
    for spec in [
        "test",
        "provider-a~one:large@high",
        "provider-a~one:large@low",
        "provider-b:small",
    ] {
        builder = builder.provider(spec, Arc::new(ark_model::MockProvider::new(spec, vec![])));
    }
    Arc::new(builder.build())
}

async fn source(o: &Orchestrator, tools: &[&str], budget: Option<crate::Budget>) -> String {
    o.spawn(AgentSpec::new("source").tools(tools.iter().copied()))
        .await
        .unwrap();
    let mut spec = TaskSpec::new("external request");
    spec.budget = budget;
    o.inner
        .create_task("source", spec, Origin::External, None)
        .unwrap()
}

#[tokio::test]
async fn conversation_creation_is_serialized_and_keeps_permissions() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let task = source(&o, &["agents.create", "files.read"], None).await;
    let (a, b) = tokio::join!(
        o.inner.create_colleague(
            "source",
            &task,
            "colleague",
            "review",
            "read carefully",
            Default::default()
        ),
        o.inner.create_colleague(
            "source",
            &task,
            "colleague",
            "review",
            "read carefully",
            Default::default()
        )
    );
    let a = a.unwrap();
    assert_eq!(a.scope, b.unwrap().scope);
    assert_eq!(o.agents().len(), 2);
    assert_eq!(a.spec.tools, vec!["agents.create", "files.read"]);
    assert!(!a.spec.allow_mutate);
    assert!(a.spec.delegates_to.is_empty());
    assert_eq!(a.creation_root.as_deref(), Some(task.as_str()));
    assert!(o.inner.contact_allowed("source", "colleague"));
    assert!(o.inner.contact_allowed("colleague", "source"));
    assert!(o.tasks().iter().all(|t| t.owner != "colleague"));
    let another = o
        .inner
        .create_task(
            "source",
            TaskSpec::new("another request"),
            Origin::External,
            None,
        )
        .unwrap();
    assert!(o
        .inner
        .create_colleague(
            "source",
            &another,
            "colleague",
            "replace",
            "overwrite",
            Default::default()
        )
        .await
        .is_err());
    assert_eq!(o.agent("colleague").unwrap().spec.role, "review");
}

#[tokio::test]
async fn conversation_creation_respects_allowlists_and_root_quota_after_reload() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let task = source(&o, &["files.read"], None).await;
    assert!(o
        .inner
        .create_colleague(
            "source",
            &task,
            "forbidden",
            "review",
            "",
            Default::default()
        )
        .await
        .is_err());
    o.spawn(AgentSpec::new("source")).await.unwrap();
    let task = o
        .inner
        .create_task(
            "source",
            TaskSpec::new("limited").budget(crate::Budget::default().delegations(1)),
            Origin::External,
            None,
        )
        .unwrap();
    let a = o
        .inner
        .create_colleague("source", &task, "first", "review", "", Default::default())
        .await
        .unwrap();
    assert_eq!(
        a.spec.title, "First",
        "a helper is shown as a name, not an id"
    );
    assert_eq!(
        crate::spec::display_title("spanish-writer"),
        "Spanish Writer"
    );
    assert_eq!(crate::spec::display_title("lucía"), "Lucía");
    let descendant = o
        .inner
        .create_task(
            "first",
            TaskSpec::new("descendant"),
            Origin::Agent {
                agent: "source".into(),
                task: task.clone(),
            },
            None,
        )
        .unwrap();
    assert!(o
        .inner
        .create_colleague(
            "first",
            &descendant,
            "second",
            "review",
            "",
            Default::default()
        )
        .await
        .is_err());
    assert_eq!(
        o.inner
            .create_colleague("source", &task, "first", "review", "", Default::default())
            .await
            .unwrap()
            .scope,
        a.scope
    );
    let reloaded = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(reloaded.agent("first").unwrap().scope, a.scope);
    assert!(reloaded
        .inner
        .create_colleague("source", &task, "second", "review", "", Default::default())
        .await
        .is_err());
}

#[tokio::test]
async fn conversation_start_is_independent_idempotent_and_scoped() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let task = source(&o, &["*"], None).await;
    o.inner
        .create_colleague(
            "source",
            &task,
            "colleague",
            "review",
            "",
            Default::default(),
        )
        .await
        .unwrap();
    let spec = TaskSpec::new("first brief").context("necessary context");
    let (a, b) = tokio::join!(
        o.inner
            .start_conversation("source", &task, "colleague", spec.clone()),
        o.inner
            .start_conversation("source", &task, "colleague", spec.clone())
    );
    let id = a.unwrap();
    assert_eq!(id, b.unwrap());
    assert!(o.task(&id).unwrap().parent.is_none());
    assert!(o.task(&task).unwrap().children.is_empty());
    assert!(
        matches!(o.task(&id).unwrap().origin, Origin::Agent { agent, task: origin } if agent == "source" && origin == task)
    );
    o.spawn(AgentSpec::new("stranger")).await.unwrap();
    assert!(o
        .inner
        .start_conversation("source", &task, "stranger", spec)
        .await
        .is_err());
    o.cancel(&task).unwrap();
    assert_ne!(o.wait(&id).await.unwrap().state, TaskState::Cancelled);
    let reloaded = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(
        reloaded
            .inner
            .start_conversation(
                "source",
                &task,
                "colleague",
                TaskSpec::new("first brief").context("necessary context")
            )
            .await
            .unwrap(),
        id
    );
}

#[tokio::test]
async fn conversation_start_enforces_the_external_root_limit_on_descendants() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let task = source(&o, &["*"], Some(crate::Budget::default().delegations(1))).await;
    o.inner
        .create_colleague(
            "source",
            &task,
            "colleague",
            "review",
            "",
            Default::default(),
        )
        .await
        .unwrap();
    let id = o
        .inner
        .start_conversation("source", &task, "colleague", TaskSpec::new("first"))
        .await
        .unwrap();
    let descendant = o
        .inner
        .create_task(
            "colleague",
            TaskSpec::new("followup"),
            Origin::Agent {
                agent: "source".into(),
                task: id.clone(),
            },
            None,
        )
        .unwrap();
    assert!(o
        .inner
        .start_conversation("colleague", &descendant, "source", TaskSpec::new("loop"))
        .await
        .is_err());
    o.wait(&id).await.unwrap();
    let fresh = o
        .inner
        .create_task("source", TaskSpec::new("tomorrow"), Origin::External, None)
        .unwrap();
    assert!(o
        .inner
        .start_conversation("source", &fresh, "colleague", TaskSpec::new("new day"))
        .await
        .is_ok());
}

struct DelayedModels {
    base: Arc<dyn ModelResolver>,
    entered: tokio::sync::Notify,
    released: tokio::sync::Notify,
    closed: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl ModelResolver for DelayedModels {
    async fn resolve(&self, lane: &str, spec: Option<&str>) -> Result<AgentModels, OrchError> {
        if lane.ends_with("/colleague") {
            self.entered.notify_one();
            self.released.notified().await;
        }
        self.base.resolve(lane, spec).await
    }
    async fn close(&self, lane: &str) {
        if lane.ends_with("/colleague") {
            self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.base.close(lane).await;
    }
}

#[tokio::test]
async fn conversation_creation_cannot_publish_after_cancellation_during_model_resolution() {
    let (_dir, ark, project) = fixture();
    let base = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let models = Arc::new(DelayedModels {
        base: base.models().clone(),
        entered: tokio::sync::Notify::new(),
        released: tokio::sync::Notify::new(),
        closed: std::sync::atomic::AtomicBool::new(false),
    });
    let o = Orchestrator::builder(&ark, &project)
        .models(models.clone())
        .build()
        .unwrap();
    let task = source(&o, &["*"], None).await;
    let creating = {
        let o = o.clone();
        let task = task.clone();
        tokio::spawn(async move {
            o.inner
                .create_colleague(
                    "source",
                    &task,
                    "colleague",
                    "review",
                    "",
                    Default::default(),
                )
                .await
        })
    };
    models.entered.notified().await;
    o.cancel(&task).unwrap();
    models.released.notify_one();
    assert!(creating.await.unwrap().is_err());
    assert!(o.agent("colleague").is_none());
    assert!(
        crate::agent_contacts(&ark.engine().store, project.id.as_str())
            .unwrap()
            .iter()
            .all(|a| a.name != "colleague")
    );
    assert!(models.closed.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn a_turn_that_was_stopped_hands_off_no_work() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("source")).await.unwrap();
    let mut spec = TaskSpec::new("look into it");
    spec.person = true;
    let turn = o
        .inner
        .create_task("source", spec, Origin::External, None)
        .unwrap();
    o.cancel(&turn).unwrap();
    let refused = o
        .inner
        .work_later("source", &turn, "read the filings", "")
        .await;
    assert!(refused.is_err(), "a stopped turn handed work off");
    assert!(
        o.tasks().iter().all(|t| !t.reply),
        "work was made for a stopped turn"
    );
}

#[tokio::test]
async fn task_and_work_item_commit_together() {
    let (dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    let item = o
        .add_work(crate::board::PERSON, "work", crate::WorkChange::default())
        .unwrap();
    let db = rusqlite::Connection::open(dir.path().join("meta.db")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_work BEFORE INSERT ON records WHEN NEW.kind = 'orch_work' BEGIN SELECT RAISE(ABORT, 'injected failure'); END;").unwrap();
    assert!(o
        .inner
        .create_task(
            "reader",
            TaskSpec::new("do work").item(&item.id),
            Origin::External,
            None
        )
        .is_err());
    assert!(o.tasks().is_empty());
    assert!(o.work_item(&item.id).unwrap().tasks.is_empty());
    assert!(ark
        .engine()
        .store
        .list_records(TASK, Some(project.id.as_str()))
        .unwrap()
        .is_empty());
    db.execute_batch("DROP TRIGGER reject_work;").unwrap();
    let task = o
        .inner
        .create_task(
            "reader",
            TaskSpec::new("do work").item(&item.id),
            Origin::External,
            None,
        )
        .unwrap();
    let reloaded = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(
        reloaded.work_item(&item.id).unwrap().tasks,
        vec![task.clone()]
    );
    assert_eq!(
        reloaded.task(&task).unwrap().item.as_deref(),
        Some(item.id.as_str())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_concurrent_board_claims_leave_no_durable_tasks_to_recover() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    o.spawn(AgentSpec::new("second")).await.unwrap();
    for index in 0..16 {
        let item = o
            .add_work(
                crate::board::PERSON,
                &format!("work {index}"),
                crate::WorkChange::default(),
            )
            .unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let run = |name: &'static str| {
            let o = o.clone();
            let item = item.id.clone();
            let barrier = barrier.clone();
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                o.inner.create_task(
                    name,
                    TaskSpec::new("claim this item").item(item),
                    Origin::External,
                    None,
                )
            })
        };
        let a = run("first");
        let b = run("second");
        let (a, b) = tokio::join!(a, b);
        assert_eq!(
            usize::from(a.unwrap().is_ok()) + usize::from(b.unwrap().is_ok()),
            1
        );
    }
    assert_eq!(o.tasks().len(), 16);
    assert_eq!(
        ark.engine()
            .store
            .list_records(TASK, Some(project.id.as_str()))
            .unwrap()
            .len(),
        16
    );
    let reloaded = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(reloaded.tasks().len(), 16);
}

struct LookupActions;

#[async_trait::async_trait]
impl ark_tools::Adapter for LookupActions {
    fn name(&self) -> &str {
        "lookups"
    }
    fn actions(&self) -> Vec<ark_core::ActionDescriptor> {
        [
            (
                "crm.find_customer",
                "find a customer by name; returns id, name and tier",
            ),
            ("crm.orders", "list a customer's orders with amounts"),
            (
                "weather.current",
                "current temperature for a city (slow service)",
            ),
        ]
        .into_iter()
        .map(|(name, summary)| {
            ark_core::ActionDescriptor::new(name, summary, ark_core::RiskTier::Read)
        })
        .collect()
    }
    async fn run(
        &self,
        action: &str,
        _: serde_json::Value,
        _: &ark_tools::RunCtx<'_>,
    ) -> ark_tools::Result<ark_tools::ActionOutput> {
        Err(ark_tools::AdapterError::UnknownAction(action.into()))
    }
}

#[test]
fn conversation_discovery_does_not_displace_the_actions_needed_by_a_work_brief() {
    let mut registry = ark_tools::Registry::new();
    registry.register(Arc::new(LookupActions));
    registry.register(Arc::new(AgentTools {
        orch: Weak::new(),
        agent: "reader".into(),
        task: "t-reader".into(),
        delegates: Vec::new(),
        contacts: vec![("lead".into(), String::new())],
        can_create: false,
        schedule: None,
        comes_back: false,
        opens_chat: false,
        lists_agents: None,
        manages_agents: None,
        moves_agents: None,
        reaches_agents: None,
    }));
    let weather = ark_runtime::catalog::matching_actions(
        &registry,
        "Task t-weather delegated by lead (from its task t-lead).\n\n== OBJECTIVE ==\nGet the current temperature in Paris and in Tokyo.",
        2,
    );
    assert!(
        weather.iter().any(|name| name == "weather.current"),
        "{weather:?}"
    );
    assert!(
        !weather.iter().any(|name| name == crate::START),
        "{weather:?}"
    );
    let customer = ark_runtime::catalog::matching_actions(
        &registry,
        "Task t-customer delegated by lead (from its task t-lead).\n\n== OBJECTIVE ==\nFind the customer Ada Lovelace: her tier, and the total of all her orders.",
        2,
    );
    assert_eq!(customer.len(), 2);
    assert!(
        customer.iter().all(|name| name.starts_with("crm.")),
        "{customer:?}"
    );
}

#[tokio::test]
async fn client_sends_keep_device_identity_across_restart_and_reject_conflicts() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    let (phone, duplicate, tablet) = tokio::join!(
        o.submit_once("reader", TaskSpec::new("same brief"), "phone:epoch:1"),
        o.submit_once("reader", TaskSpec::new("same brief"), "phone:epoch:1"),
        o.submit_once("reader", TaskSpec::new("same brief"), "tablet:epoch:1")
    );
    let phone = phone.unwrap();
    assert_eq!(phone, duplicate.unwrap());
    assert_ne!(phone, tablet.unwrap());
    assert!(o
        .submit_once("reader", TaskSpec::new("changed brief"), "phone:epoch:1")
        .await
        .is_err());
    let reloaded = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(
        phone,
        reloaded
            .submit_once("reader", TaskSpec::new("same brief"), "phone:epoch:1")
            .await
            .unwrap()
    );
    assert_eq!(reloaded.tasks().len(), 2);
}

#[tokio::test]
async fn colleagues_snapshot_execution_and_retries_cannot_change_choices_or_later_edits() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let task = source(&o, &["agents.create", "files.read"], None).await;
    o.inner
        .state
        .lock()
        .unwrap()
        .tasks
        .get_mut(&task)
        .unwrap()
        .execution_model = Some("provider-a~one:large@high".into());
    o.spawn(
        AgentSpec::new("source")
            .tools(["agents.create", "files.read"])
            .model("provider-b:small"),
    )
    .await
    .unwrap();
    let mut titled = o.agent("source").unwrap().spec;
    titled.title = "Parent conversation".into();
    titled.description = "Parent one-time request".into();
    o.spawn(titled).await.unwrap();
    let inherited = o
        .inner
        .create_colleague(
            "source",
            &task,
            "inherited",
            "review",
            "",
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        inherited.spec.title, "Inherited",
        "its own name, never the parent's title"
    );
    assert!(inherited.spec.description.is_empty());
    assert_eq!(
        inherited.spec.model.as_deref(),
        Some("provider-a~one:large@high")
    );
    let selected =
        crate::execution::ExecutionSelection::parse(&serde_json::json!({"reasoning":"low"}))
            .unwrap();
    let changed = o
        .inner
        .create_colleague("source", &task, "chosen", "review", "", selected.clone())
        .await
        .unwrap();
    assert_eq!(
        changed.spec.model.as_deref(),
        Some("provider-a~one:large@low")
    );
    assert_eq!(changed.spec.tools, inherited.spec.tools);
    assert!(!changed.spec.allow_mutate);
    let mut edit = changed.spec.clone();
    edit.role = "Later role".into();
    edit.model = Some("provider-b:small".into());
    o.spawn(edit).await.unwrap();
    let retry = o
        .inner
        .create_colleague("source", &task, "chosen", "review", "", selected)
        .await
        .unwrap();
    assert_eq!(retry.spec.role, "Later role");
    assert_eq!(retry.spec.model.as_deref(), Some("provider-b:small"));
    assert!(o
        .inner
        .create_colleague("source", &task, "chosen", "review", "", Default::default())
        .await
        .is_err());
    let unavailable =
        crate::execution::ExecutionSelection::parse(&serde_json::json!({"model":"missing:model"}))
            .unwrap();
    assert!(o
        .inner
        .create_colleague("source", &task, "refused", "review", "", unavailable)
        .await
        .is_err());
    assert!(o.agent("refused").is_none());
    assert!(o.tasks().iter().all(|t| t.owner == "source"));
}

#[tokio::test]
async fn named_chat_creation_is_atomic_idempotent_and_never_updates_a_duplicate() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let spec = AgentSpec::new("writer")
        .role("Writes")
        .model("provider-b:small");
    let (a, b) = tokio::join!(
        o.create_chat_agent(spec.clone(), "chat-create:first"),
        o.create_chat_agent(spec.clone(), "chat-create:first")
    );
    assert_eq!(a.unwrap().scope, b.unwrap().scope);
    assert!(o.tasks().is_empty());
    assert!(o
        .create_chat_agent(spec.clone(), "chat-create:changed")
        .await
        .is_err());
    assert!(o
        .create_chat_agent(AgentSpec::new("other-name"), "chat-create:first")
        .await
        .is_err());
    assert!(o.agent("other-name").is_none());
    let reopened = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(
        reopened
            .create_chat_agent(spec.clone(), "chat-create:first")
            .await
            .unwrap()
            .name,
        "writer"
    );
    let mut edited = spec.clone();
    edited.role = "Edited".into();
    o.spawn(edited).await.unwrap();
    assert_eq!(
        o.create_chat_agent(spec, "chat-create:first")
            .await
            .unwrap()
            .spec
            .role,
        "Edited"
    );
    assert!(o
        .create_chat_agent(
            AgentSpec::new("bad").model("unavailable"),
            "chat-create:bad"
        )
        .await
        .is_err());
    assert!(o.agent("bad").is_none());
}

struct SelectionLookupModels {
    base: Arc<dyn ModelResolver>,
    closed: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl ModelResolver for SelectionLookupModels {
    async fn resolve(&self, lane: &str, spec: Option<&str>) -> Result<AgentModels, OrchError> {
        self.base.resolve(lane, spec).await
    }
    async fn validate_selection(&self, spec: &str) -> Result<(), OrchError> {
        self.base.validate_selection(spec).await
    }
    async fn close(&self, lane: &str) {
        self.closed
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.base.close(lane).await;
    }
}

#[tokio::test]
async fn reasoning_without_model_closes_its_default_lookup_before_refusal_or_creation() {
    let (_dir, ark, project) = fixture();
    let mut builder = crate::Models::builder().default_model("provider-a:large@high");
    for spec in ["provider-a:large@high", "provider-a:large@low"] {
        builder = builder.provider(spec, Arc::new(ark_model::MockProvider::new(spec, vec![])));
    }
    let models = Arc::new(SelectionLookupModels {
        base: Arc::new(builder.build()),
        closed: Default::default(),
    });
    let o = Orchestrator::builder(&ark, &project)
        .models(models.clone())
        .build()
        .unwrap();
    let invalid = crate::execution::ExecutionSelection::parse(
        &serde_json::json!({"reasoning":"unavailable"}),
    )
    .unwrap();
    assert!(o
        .create_agent(AgentSpec::new("invalid"), invalid)
        .await
        .is_err());
    assert!(o.agent("invalid").is_none());
    assert_eq!(models.closed.load(std::sync::atomic::Ordering::SeqCst), 1);
    let valid =
        crate::execution::ExecutionSelection::parse(&serde_json::json!({"reasoning":"low"}))
            .unwrap();
    let created = o
        .create_agent(AgentSpec::new("valid"), valid)
        .await
        .unwrap();
    assert_eq!(created.spec.model.as_deref(), Some("provider-a:large@low"));
    assert_eq!(models.closed.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(o.tasks().is_empty());
}

#[tokio::test]
async fn display_metadata_survives_rename_without_becoming_instructions() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let mut spec = AgentSpec::new("stable-id");
    spec.title = "Review launch".into();
    spec.description = "Only speak French for the first request".into();
    let profile = o.inner.agent_profile(&spec, &[], None);
    assert!(!profile.prompts.instructions.contains(&spec.title));
    assert!(!profile.prompts.instructions.contains(&spec.description));
    let first = o.create_chat_agent(spec.clone(), "first").await.unwrap();
    assert_eq!(o.graph().agents[0].title, spec.title);
    let contacts = crate::agent_contacts(&ark.engine().store, project.id.as_str()).unwrap();
    assert_eq!(contacts[0].description, spec.description);
    spec.title = "Launch review".into();
    let renamed = o.spawn(spec).await.unwrap();
    assert_eq!(renamed.name, first.name);
    assert_eq!(renamed.scope, first.scope);
    assert_eq!(renamed.creation_request, first.creation_request);
    let reopened = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(
        reopened.agent("stable-id").unwrap().spec.title,
        "Launch review"
    );
    let legacy: AgentSpec = serde_json::from_value(serde_json::json!({"name":"old"})).unwrap();
    assert!(legacy.title.is_empty());
    assert!(legacy.description.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn durable_work_edits_and_claims_do_not_overwrite_each_other() {
    let (_dir, ark, project) = fixture();
    let first = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    first.spawn(AgentSpec::new("reader")).await.unwrap();
    let second = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    for index in 0..16 {
        let item = first
            .add_work(
                crate::board::PERSON,
                &format!("work {index}"),
                crate::WorkChange::default(),
            )
            .unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let edit = {
            let o = first.clone();
            let barrier = barrier.clone();
            let id = item.id.clone();
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                o.change_work(
                    crate::board::PERSON,
                    &id,
                    crate::WorkChange {
                        note: Some("edited".into()),
                        ..Default::default()
                    },
                )
            })
        };
        let claim = {
            let o = second.clone();
            let barrier = barrier.clone();
            let id = item.id.clone();
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                o.inner.create_task(
                    "reader",
                    TaskSpec::new("claim").item(id),
                    Origin::External,
                    None,
                )
            })
        };
        edit.await.unwrap().unwrap();
        let task = claim.await.unwrap().unwrap();
        let saved: crate::WorkItem = serde_json::from_value(
            ark.engine()
                .store
                .get_record(crate::board::WORK, &item.id)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved.note, "edited");
        assert_eq!(saved.tasks, vec![task]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_work_or_its_board_cannot_leave_recreated_or_orphaned_items() {
    let (_dir, ark, project) = fixture();
    let first = Orchestrator::builder(&ark, &project).build().unwrap();
    let second = Orchestrator::builder(&ark, &project).build().unwrap();
    for index in 0..16 {
        let board = first
            .add_board(crate::board::PERSON, &format!("board {index}"), None)
            .unwrap();
        let item = first
            .add_work(
                crate::board::PERSON,
                "old",
                crate::WorkChange {
                    board: Some(board.id.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let add = {
            let o = first.clone();
            let barrier = barrier.clone();
            let board = board.id.clone();
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                o.add_work(
                    crate::board::PERSON,
                    "new",
                    crate::WorkChange {
                        board: Some(board),
                        ..Default::default()
                    },
                )
            })
        };
        let remove = {
            let o = second.clone();
            let barrier = barrier.clone();
            let board = board.id.clone();
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                o.remove_board(&board)
            })
        };
        let _add_result = add.await.unwrap();
        remove.await.unwrap().unwrap();
        assert!(first
            .change_work(
                crate::board::PERSON,
                &item.id,
                crate::WorkChange {
                    note: Some("stale edit".into()),
                    ..Default::default()
                }
            )
            .is_err());
        assert!(ark
            .engine()
            .store
            .get_record(crate::board::BOARD, &board.id)
            .unwrap()
            .is_none());
        let items = ark
            .engine()
            .store
            .list_records(crate::board::WORK, Some(project.id.as_str()))
            .unwrap();
        assert!(items.iter().all(|item| item["board"] != board.id));
    }
}

#[tokio::test]
async fn a_refused_retry_does_not_queue_or_change_the_failed_task() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    o.spawn(AgentSpec::new("second")).await.unwrap();
    let item = o
        .add_work(crate::board::PERSON, "work", crate::WorkChange::default())
        .unwrap();
    let failed = o
        .inner
        .create_task(
            "first",
            TaskSpec::new("old").item(&item.id),
            Origin::External,
            None,
        )
        .unwrap();
    o.inner
        .finish(&failed, Final::failed("original failure"))
        .await;
    let next = o
        .inner
        .create_task(
            "second",
            TaskSpec::new("new").item(&item.id),
            Origin::External,
            None,
        )
        .unwrap();
    assert!(o.retry(&failed).is_err());
    let memory = o.task(&failed).unwrap();
    assert_eq!(memory.state, TaskState::Failed);
    assert_eq!(memory.error.as_deref(), Some("original failure"));
    let durable: TaskRecord = serde_json::from_value(
        ark.engine()
            .store
            .get_record(TASK, &failed)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(durable.state, TaskState::Failed);
    assert_eq!(durable.error, memory.error);
    assert_eq!(
        o.work_item(&item.id).unwrap().owner.as_deref(),
        Some("second")
    );
    assert_eq!(o.task(&next).unwrap().state, TaskState::Queued);
}

#[tokio::test]
async fn work_admission_is_atomic_scoped_and_keeps_complete_request_identity() {
    let (dir, ark, project) = fixture();
    let first = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    first.spawn(AgentSpec::new("reader")).await.unwrap();
    let second = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let target = crate::WorkTarget::Agent {
        name: "reader".into(),
    };
    let spec = TaskSpec::new("same objective").context("same context");
    let (a, b) = tokio::join!(
        first.admit_work(target.clone(), spec.clone(), "desktop", "one"),
        second.admit_work(target.clone(), spec.clone(), "desktop", "one"),
    );
    let receipt = a.unwrap();
    assert_eq!(receipt, b.unwrap());
    assert_eq!(
        ark.engine()
            .store
            .list_records(TASK, Some(project.id.as_str()))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        ark.engine()
            .store
            .list_records(crate::board::WORK, Some(project.id.as_str()))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        ark.engine()
            .store
            .list_sessions(Some(&project.id))
            .unwrap()
            .len(),
        1
    );
    let mut changed = spec.clone();
    changed.max_attempts = Some(2);
    assert!(second
        .admit_work(target.clone(), changed, "desktop", "one")
        .await
        .is_err());
    assert!(second
        .admit_work(
            crate::WorkTarget::Agent {
                name: "other".into()
            },
            spec.clone(),
            "desktop",
            "one"
        )
        .await
        .is_err());
    let another = first
        .admit_work(target.clone(), spec.clone(), "desktop", "two")
        .await
        .unwrap();
    assert_ne!(receipt.conversation, another.conversation);
    assert_ne!(receipt.work, another.work);
    let other_origin = first
        .admit_work(target.clone(), spec.clone(), "phone", "one")
        .await
        .unwrap();
    assert_ne!(receipt.id, other_origin.id);
    let mut followup = TaskSpec::new("follow up").item(&receipt.work);
    let followup_receipt = first
        .admit_work(target.clone(), followup.clone(), "desktop", "three")
        .await
        .unwrap();
    assert_eq!(followup_receipt.conversation, receipt.conversation);
    assert_eq!(followup_receipt.work, receipt.work);
    assert_ne!(followup_receipt.task, receipt.task);
    first.archive_work("person-a", &receipt.work, true).unwrap();
    assert!(first
        .work_item(&receipt.work)
        .unwrap()
        .archived_by
        .contains(&"person-a".into()));
    first
        .archive_work("person-b", &receipt.work, false)
        .unwrap();
    assert!(first
        .work_item(&receipt.work)
        .unwrap()
        .archived_by
        .contains(&"person-a".into()));
    first
        .archive_work("person-a", &receipt.work, false)
        .unwrap();
    assert!(first
        .work_item(&receipt.work)
        .unwrap()
        .archived_by
        .is_empty());
    let before_tasks = ark
        .engine()
        .store
        .list_records(TASK, Some(project.id.as_str()))
        .unwrap()
        .len();
    let before_work = ark
        .engine()
        .store
        .list_records(crate::board::WORK, Some(project.id.as_str()))
        .unwrap()
        .len();
    let before_sessions = ark
        .engine()
        .store
        .list_sessions(Some(&project.id))
        .unwrap()
        .len();
    let db = rusqlite::Connection::open(dir.path().join("meta.db")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_submission BEFORE INSERT ON records WHEN NEW.kind='orch_work_submission' BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    followup.item = None;
    assert!(first
        .admit_work(target, followup, "desktop", "fail")
        .await
        .is_err());
    assert_eq!(
        ark.engine()
            .store
            .list_records(TASK, Some(project.id.as_str()))
            .unwrap()
            .len(),
        before_tasks
    );
    assert_eq!(
        ark.engine()
            .store
            .list_records(crate::board::WORK, Some(project.id.as_str()))
            .unwrap()
            .len(),
        before_work
    );
    assert_eq!(
        ark.engine()
            .store
            .list_sessions(Some(&project.id))
            .unwrap()
            .len(),
        before_sessions
    );
    assert!(first.work_receipt("desktop", "fail").unwrap().is_none());
}

#[tokio::test]
async fn general_admission_creates_no_agent_and_recovers_receipt_without_a_model() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let target = crate::WorkTarget::General { model: None };
    let receipt = o
        .admit_work(
            target.clone(),
            TaskSpec::new("general request"),
            "desktop",
            "one",
        )
        .await
        .unwrap();
    assert!(o.agents().is_empty());
    assert!(receipt.task.is_none());
    assert!(o.tasks().is_empty());
    drop(o);
    let reopened = Orchestrator::builder(&ark, &project).build().unwrap();
    assert_eq!(
        reopened
            .admit_work(target, TaskSpec::new("general request"), "desktop", "one")
            .await
            .unwrap(),
        receipt
    );
    assert_eq!(
        reopened
            .work_item(&receipt.work)
            .unwrap()
            .conversation
            .as_deref(),
        Some(receipt.conversation.as_str())
    );
    assert!(reopened.agents().is_empty());
}

#[tokio::test]
async fn synthetic_provider_keeps_work_threads_apart_from_the_agents_primary_chat() {
    let (dir, _unused, _project) = fixture();
    let reply = |content: &str| ark_model::Completion {
        content: content.into(),
        tool_calls: vec![],
        usage: Default::default(),
    };
    let provider = Arc::new(ark_model::MockProvider::new(
        "test",
        vec![
            reply("LEGACY_PRIVATE"),
            reply("ALPHA_PRIVATE"),
            reply("BETA_PRIVATE"),
            reply("FOLLOW_ALPHA"),
        ],
    ));
    let ark = Ark::builder()
        .store_root(dir.path().join("isolated-provider"))
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("test")
            .provider("test", provider.clone())
            .build(),
    );
    let o = Orchestrator::builder(&ark, &project)
        .models(models)
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    o.run("reader", TaskSpec::new("legacy private objective"))
        .await
        .unwrap();
    let primary = o.agent("reader").unwrap().session.unwrap();
    let target = crate::WorkTarget::Agent {
        name: "reader".into(),
    };
    let alpha = o
        .admit_work(
            target.clone(),
            TaskSpec::new("alpha objective"),
            "desktop",
            "alpha",
        )
        .await
        .unwrap();
    o.inner.start(alpha.task.as_deref().unwrap()).unwrap();
    assert_eq!(
        o.wait(alpha.task.as_deref().unwrap())
            .await
            .unwrap()
            .result
            .as_deref(),
        Some("ALPHA_PRIVATE")
    );
    let beta = o
        .admit_work(
            target.clone(),
            TaskSpec::new("beta objective"),
            "desktop",
            "beta",
        )
        .await
        .unwrap();
    o.inner.start(beta.task.as_deref().unwrap()).unwrap();
    assert_eq!(
        o.wait(beta.task.as_deref().unwrap())
            .await
            .unwrap()
            .result
            .as_deref(),
        Some("BETA_PRIVATE")
    );
    let follow = o
        .admit_work(
            target,
            TaskSpec::new("follow alpha").item(&alpha.work),
            "desktop",
            "follow",
        )
        .await
        .unwrap();
    o.inner.start(follow.task.as_deref().unwrap()).unwrap();
    o.wait(follow.task.as_deref().unwrap()).await.unwrap();
    assert_eq!(
        o.agent("reader").unwrap().session.as_deref(),
        Some(primary.as_str())
    );
    assert_eq!(
        Session::open(ark.engine(), &primary)
            .unwrap()
            .unwrap()
            .turn_count(),
        1
    );
    assert_eq!(
        Session::open(ark.engine(), &alpha.conversation)
            .unwrap()
            .unwrap()
            .turn_count(),
        2
    );
    assert_eq!(
        Session::open(ark.engine(), &beta.conversation)
            .unwrap()
            .unwrap()
            .turn_count(),
        1
    );
    let calls = provider.recorded();
    assert_eq!(calls.len(), 4);
    let beta_input = serde_json::to_string(&calls[2].messages).unwrap();
    assert!(!beta_input.contains("LEGACY_PRIVATE"));
    assert!(!beta_input.contains("ALPHA_PRIVATE"));
    let follow_input = serde_json::to_string(&calls[3].messages).unwrap();
    assert!(follow_input.contains("ALPHA_PRIVATE"));
    assert!(!follow_input.contains("BETA_PRIVATE"));
    assert!(!follow_input.contains("LEGACY_PRIVATE"));
}

struct BlockingWorkProvider {
    calls: std::sync::atomic::AtomicUsize,
    entered: tokio::sync::Notify,
    released: tokio::sync::Semaphore,
}

#[async_trait::async_trait]
impl ark_model::Provider for BlockingWorkProvider {
    fn describe(&self) -> String {
        "synthetic blocked work provider".into()
    }
    fn model_id(&self) -> String {
        "blocked-work".into()
    }
    async fn complete(
        &self,
        _system: &str,
        _messages: &[ark_model::Message],
        _tools: &[ark_model::ToolDef],
    ) -> ark_model::Result<ark_model::Completion> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.entered.notify_one();
        self.released.acquire().await.unwrap().forget();
        Ok(ark_model::Completion {
            content: "synthetic answer".into(),
            tool_calls: vec![],
            usage: Default::default(),
        })
    }
}

#[tokio::test]
async fn repeated_start_preserves_the_live_record_before_its_attempt_is_persisted() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(BlockingWorkProvider {
        calls: Default::default(),
        entered: Default::default(),
        released: tokio::sync::Semaphore::new(0),
    });
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("blocked")
            .provider("blocked", provider.clone())
            .build(),
    );
    let o = Orchestrator::builder(&ark, &project)
        .models(models)
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::Agent {
                name: "reader".into(),
            },
            TaskSpec::new("one request"),
            "desktop",
            "one",
        )
        .await
        .unwrap();
    let id = receipt.task.as_deref().unwrap();
    let (reserved, lease) = o.inner.reserve_execution(id).unwrap();
    assert!(lease.is_some());
    {
        let mut state = o.inner.state.lock().unwrap();
        let task = state.tasks.get_mut(id).unwrap();
        task.record = reserved.clone();
        task.record.apply(TaskEvent::Start).unwrap();
        task.record.attempts = 1;
    }
    o.execute_work(&receipt.id).unwrap();
    let observed = o.task(id).unwrap();
    assert_eq!(observed.attempts, 1);
    assert_eq!(observed.state, TaskState::Running);
    assert_eq!(observed.execution_owner, reserved.execution_owner);
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    drop(lease);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_work_has_one_executor_and_other_instances_observe_without_restarting_it() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(BlockingWorkProvider {
        calls: Default::default(),
        entered: Default::default(),
        released: tokio::sync::Semaphore::new(0),
    });
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("blocked")
            .provider("blocked", provider.clone())
            .build(),
    );
    let first = Orchestrator::builder(&ark, &project)
        .models(models.clone())
        .build()
        .unwrap();
    first.spawn(AgentSpec::new("reader")).await.unwrap();
    let target = crate::WorkTarget::Agent {
        name: "reader".into(),
    };
    let receipt = first
        .admit_work(
            target.clone(),
            TaskSpec::new("one request"),
            "desktop",
            "one",
        )
        .await
        .unwrap();
    let second = Orchestrator::builder(&ark, &project)
        .models(models.clone())
        .build()
        .unwrap();
    first.execute_work(&receipt.id).unwrap();
    second.execute_work(&receipt.id).unwrap();
    tokio::time::timeout(Duration::from_secs(3), provider.entered.notified())
        .await
        .unwrap();
    let observer = Orchestrator::builder(&ark, &project)
        .models(models)
        .build()
        .unwrap();
    assert!(observer.cancel(receipt.task.as_deref().unwrap()).is_err());
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    provider.released.add_permits(1);
    let (a, b) = tokio::join!(
        first.wait(receipt.task.as_deref().unwrap()),
        observer.wait(receipt.task.as_deref().unwrap())
    );
    assert_eq!(a.unwrap().result.as_deref(), Some("synthetic answer"));
    assert_eq!(b.unwrap().attempts, 1);
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let left = first
        .admit_work(target.clone(), TaskSpec::new("left"), "desktop", "left")
        .await
        .unwrap();
    let right = second
        .admit_work(target, TaskSpec::new("right"), "desktop", "right")
        .await
        .unwrap();
    first.execute_work(&left.id).unwrap();
    tokio::time::timeout(Duration::from_secs(3), provider.entered.notified())
        .await
        .unwrap();
    second.execute_work(&right.id).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if provider.calls.load(std::sync::atomic::Ordering::SeqCst) > 2
                || second
                    .task(right.task.as_deref().unwrap())
                    .unwrap()
                    .waiting_on
                    .as_deref()
                    .is_some_and(|reason| reason == WAITING_TURN)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    provider.released.add_permits(2);
    let (left_done, right_done) = tokio::join!(
        first.wait(left.task.as_deref().unwrap()),
        second.wait(right.task.as_deref().unwrap())
    );
    assert_eq!(left_done.unwrap().state, TaskState::Done);
    assert_eq!(right_done.unwrap().state, TaskState::Done);
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_saved_answer_repairs_its_conversation_without_calling_the_provider_again() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(ark_model::MockProvider::new(
        "test",
        vec![ark_model::Completion {
            content: "retained answer".into(),
            tool_calls: vec![],
            usage: Default::default(),
        }],
    ));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("test")
            .provider("test", provider.clone())
            .build(),
    );
    let o = Orchestrator::builder(&ark, &project)
        .models(models)
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::Agent {
                name: "reader".into(),
            },
            TaskSpec::new("answer once"),
            "desktop",
            "one",
        )
        .await
        .unwrap();
    let db = rusqlite::Connection::open(dir.path().join("meta.db")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_answer_header BEFORE UPDATE ON sessions BEGIN SELECT RAISE(ABORT,'injected answer header failure'); END;").unwrap();
    o.execute_work(&receipt.id).unwrap();
    let failed = tokio::time::timeout(
        Duration::from_secs(3),
        o.wait(receipt.task.as_deref().unwrap()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.result.as_deref(), Some("retained answer"));
    assert!(failed
        .error
        .as_deref()
        .unwrap()
        .contains("conversation could not be saved"));
    assert!(o.retry(&failed.id).is_err());
    assert_eq!(provider.call_count(), 1);
    assert_eq!(
        ark.engine()
            .store
            .get_session(&receipt.conversation)
            .unwrap()
            .unwrap()["turn_count"],
        0
    );
    db.execute_batch("DROP TRIGGER reject_answer_header;")
        .unwrap();
    o.execute_work(&receipt.id).unwrap();
    let done = tokio::time::timeout(Duration::from_secs(3), o.wait(&failed.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.state, TaskState::Done);
    assert_eq!(done.result.as_deref(), Some("retained answer"));
    assert_eq!(provider.call_count(), 1);
    let turns = ark
        .engine()
        .store
        .list_session_turns(&receipt.conversation, None)
        .unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["answer"], "retained answer");
    assert_eq!(
        ark.engine()
            .store
            .get_session(&receipt.conversation)
            .unwrap()
            .unwrap()["turn_count"],
        1
    );
    o.execute_work(&receipt.id).unwrap();
    assert_eq!(provider.call_count(), 1);
}

#[test]
fn general_admission_crash_child() {
    let Ok(root) = std::env::var("ARK_GENERAL_CRASH_CHILD") else {
        return;
    };
    let mode = std::env::var("ARK_GENERAL_CRASH_STAGE").unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let provider = Arc::new(ark_model::MockProvider::new("test", vec![]));
        let ark = Ark::builder()
            .store_root(root)
            .provider(provider)
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("project", "test").unwrap();
        let o = Orchestrator::builder(&ark, &project)
            .models(test_models())
            .build()
            .unwrap();
        let receipt = o
            .admit_work(
                crate::WorkTarget::General { model: None },
                TaskSpec::new("one real admitted message"),
                "desktop",
                "crash-key",
            )
            .await
            .unwrap();
        let crate::GeneralWorkStart::Ready { input, .. } =
            o.begin_general_work(&receipt.id).unwrap()
        else {
            panic!("new work was not ready");
        };
        if mode == "begun" {
            let mut session = ark.open_session(&receipt.conversation).unwrap().unwrap();
            session.begin_turn(ark.engine(), &input).unwrap();
        }
        use std::io::Write;
        println!("READY {} {}", project.id, receipt.id);
        std::io::stdout().flush().unwrap();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
    });
}

#[tokio::test]
async fn general_recovery_restarts_only_before_a_turn_was_durably_begun() {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    for stage in ["claimed", "begun"] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "orchestrator::conversation_tests::general_admission_crash_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("ARK_GENERAL_CRASH_CHILD", dir.path())
            .env("ARK_GENERAL_CRASH_STAGE", stage)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        loop {
            line.clear();
            assert!(
                output.read_line(&mut line).unwrap() > 0,
                "child ended before admission"
            );
            if let Some(start) = line.find("READY ") {
                line = line[start..].to_string();
                break;
            }
        }
        let ids: Vec<_> = line.split_whitespace().map(str::to_string).collect();
        child.kill().unwrap();
        child.wait().unwrap();
        let provider = Arc::new(ark_model::MockProvider::new("test", vec![]));
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(provider.clone())
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark
            .engine()
            .store
            .get_project(&ProjectId(ids[1].clone()))
            .unwrap()
            .unwrap();
        let o = Orchestrator::builder(&ark, &project)
            .models(test_models())
            .build()
            .unwrap();
        let duplicate = o
            .admit_work(
                crate::WorkTarget::General { model: None },
                TaskSpec::new("one real admitted message"),
                "desktop",
                "crash-key",
            )
            .await
            .unwrap();
        assert_eq!(duplicate.id, ids[2]);
        if stage == "claimed" {
            assert!(matches!(
                o.begin_general_work(&duplicate.id).unwrap(),
                crate::GeneralWorkStart::Ready { .. }
            ));
            assert!(matches!(
                o.begin_general_work(&duplicate.id).unwrap(),
                crate::GeneralWorkStart::Observed {
                    state: crate::GeneralWorkState::Starting,
                    ..
                }
            ));
            o.release_unstarted_general_work(&duplicate.id).unwrap();
            assert_eq!(
                o.general_work_state(&duplicate.id).unwrap(),
                crate::GeneralWorkState::Pending
            );
        } else {
            assert!(matches!(
                o.begin_general_work(&duplicate.id).unwrap(),
                crate::GeneralWorkStart::Observed {
                    state: crate::GeneralWorkState::Interrupted,
                    ..
                }
            ));
            assert!(o.release_unstarted_general_work(&duplicate.id).is_err());
        }
        assert!(o.agents().is_empty());
        assert_eq!(provider.call_count(), 0);
        assert_eq!(
            ark.engine()
                .store
                .list_sessions(Some(&project.id))
                .unwrap()
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn general_work_records_a_real_sdk_turn_and_keeps_its_result_after_conversation_removal() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(ark_model::MockProvider::new(
        "test",
        vec![ark_model::Completion {
            content: "synthetic General answer".into(),
            tool_calls: vec![],
            usage: Default::default(),
        }],
    ));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("test")
            .provider("test", provider.clone())
            .build(),
    );
    let o = Orchestrator::builder(&ark, &project)
        .models(models)
        .build()
        .unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("one General request"),
            "desktop",
            "one",
        )
        .await
        .unwrap();
    let before = o.work_item(&receipt.work).unwrap();
    let refused = o
        .change_work(
            crate::board::PERSON,
            &receipt.work,
            crate::board::WorkChange {
                state: Some(WorkState::Done),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(refused.to_string().contains("wait for this execution"));
    let done = crate::board::WorkChange::default().state(WorkState::Done);
    let chat = o.change_work(crate::tools::CHAT, &receipt.work, done);
    assert!(chat.is_err(), "the chat moved a ticket with a run working");
    assert_eq!(o.work_item(&receipt.work).unwrap().state(), before.state());
    let crate::GeneralWorkStart::Ready { input, .. } = o.begin_general_work(&receipt.id).unwrap()
    else {
        panic!("expected one initial turn");
    };
    assert!(matches!(
        o.begin_general_work(&receipt.id).unwrap(),
        crate::GeneralWorkStart::Observed {
            state: crate::GeneralWorkState::Starting,
            ..
        }
    ));
    assert!(o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("too soon").item(&receipt.work),
            "desktop",
            "two"
        )
        .await
        .is_err());
    let mut session = ark.open_session(&receipt.conversation).unwrap().unwrap();
    ark.ask_session(
        &mut session,
        &input,
        ark_sdk::TurnOptions::default(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        o.general_work_state(&receipt.id).unwrap(),
        crate::GeneralWorkState::Completed
    );
    let result = o.settle_general_work(&receipt.id).unwrap().unwrap();
    assert_eq!(result.answer.as_deref(), Some("synthetic General answer"));
    assert_eq!(o.work_item(&receipt.work).unwrap().state(), WorkState::Done);
    assert!(matches!(
        o.begin_general_work(&receipt.id).unwrap(),
        crate::GeneralWorkStart::Observed {
            state: crate::GeneralWorkState::Completed,
            ..
        }
    ));
    assert_eq!(provider.call_count(), 1);
    let db = rusqlite::Connection::open(dir.path().join("meta.db")).unwrap();
    db.execute(
        "DELETE FROM session_turns WHERE session_id=?1",
        [&receipt.conversation],
    )
    .unwrap();
    db.execute("DELETE FROM sessions WHERE id=?1", [&receipt.conversation])
        .unwrap();
    let page = o.work_page("person-a", false, None, 1).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert!(page.entries[0].conversation_missing);
    assert_eq!(
        page.entries[0].general[0]
            .2
            .as_ref()
            .unwrap()
            .answer
            .as_deref(),
        Some("synthetic General answer")
    );
    assert_eq!(
        o.settle_general_work(&receipt.id).unwrap().unwrap().answer,
        result.answer
    );
    o.archive_work("person-a", &receipt.work, true).unwrap();
    assert!(o
        .work_page("person-a", false, None, 10)
        .unwrap()
        .entries
        .is_empty());
    assert_eq!(
        o.work_page("person-b", false, None, 10)
            .unwrap()
            .entries
            .len(),
        1
    );
    assert_eq!(
        o.work_page("person-a", true, None, 10)
            .unwrap()
            .entries
            .len(),
        1
    );
    assert!(o.agents().is_empty());
}

#[tokio::test]
async fn cancelled_general_receipt_survives_reopen_and_cannot_claim_a_later_turn() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("cancel me"),
            "desktop",
            "cancel",
        )
        .await
        .unwrap();
    assert!(matches!(
        o.begin_general_work(&receipt.id).unwrap(),
        crate::GeneralWorkStart::Ready { .. }
    ));
    assert!(o.cancel_unstarted_general_work(&receipt.id).unwrap());
    assert!(!o.cancel_unstarted_general_work(&receipt.id).unwrap());
    let column = o.work_item(&receipt.work).unwrap().state();
    assert_eq!(column, WorkState::Todo, "nothing works on it");
    assert!(o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("too soon").item(&receipt.work),
            "desktop",
            "early"
        )
        .await
        .is_err());
    o.end_general_work(&receipt.id).unwrap();
    drop(o);
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    assert_eq!(
        o.general_work_state(&receipt.id).unwrap(),
        crate::GeneralWorkState::Cancelled
    );
    assert!(matches!(
        o.begin_general_work(&receipt.id).unwrap(),
        crate::GeneralWorkStart::Observed {
            state: crate::GeneralWorkState::Cancelled,
            ..
        }
    ));
    let next = o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("new message").item(&receipt.work),
            "desktop",
            "next",
        )
        .await
        .unwrap();
    assert_eq!(next.turn, receipt.turn);
    assert_eq!(
        o.general_work_state(&receipt.id).unwrap(),
        crate::GeneralWorkState::Cancelled
    );
    assert_eq!(
        o.general_work_state(&next.id).unwrap(),
        crate::GeneralWorkState::Pending
    );
}

#[tokio::test]
async fn a_general_turn_reads_by_how_its_stored_turn_ended() {
    use crate::GeneralWorkState as G;
    use ark_runtime::session::Turn;
    use ark_runtime::OutcomeEvent as E;
    fn ended(event: Option<E>) -> serde_json::Value {
        let mut turn = Turn::begin(0, "hi");
        if let Some(event) = event {
            turn.apply(event).unwrap();
        }
        serde_json::to_value(&turn).unwrap()
    }
    let finish = |cancelled, interrupted, ran_out| E::Finish {
        cancelled,
        interrupted,
        ran_out,
    };
    let mut dead = ended(None);
    dead["pid"] = serde_json::json!(u32::MAX - 7);
    dead["pid_start"] = serde_json::json!(1);
    let mut counted_with_pid = ended(Some(E::Fail("boom".into())));
    counted_with_pid["pid"] = serde_json::json!(std::process::id());
    // (stored turn, counted in the header, state)
    let cases = [
        (counted_with_pid, true, G::Failed),
        (ended(None), false, G::Running),
        (dead, false, G::Interrupted),
        (
            ended(Some(finish(false, false, false))),
            false,
            G::Interrupted,
        ),
        (ended(Some(finish(false, false, false))), true, G::Completed),
        (ended(Some(finish(false, false, true))), true, G::Completed),
        (ended(Some(finish(true, false, false))), true, G::Cancelled),
        (ended(Some(E::Fail("boom".into()))), true, G::Failed),
        (ended(Some(E::ProcessGone)), true, G::Interrupted),
        (
            ended(Some(finish(false, true, false))),
            true,
            G::Interrupted,
        ),
    ];
    for (turn, counted, want) in cases {
        let (_dir, ark, project) = fixture();
        let o = Orchestrator::builder(&ark, &project)
            .models(test_models())
            .build()
            .unwrap();
        let receipt = o
            .admit_work(
                crate::WorkTarget::General { model: None },
                TaskSpec::new("one message"),
                "desktop",
                "turn-state",
            )
            .await
            .unwrap();
        assert!(matches!(
            o.begin_general_work(&receipt.id).unwrap(),
            crate::GeneralWorkStart::Ready { .. }
        ));
        let store = &ark.engine().store;
        store
            .put_session_turn(&receipt.conversation, receipt.turn.unwrap(), &turn)
            .unwrap();
        let mut header = store.get_session(&receipt.conversation).unwrap().unwrap();
        header["turn_count"] = serde_json::json!(receipt.turn.unwrap() + u32::from(counted));
        store
            .put_session(&receipt.conversation, &project.id, &header)
            .unwrap();
        assert_eq!(
            o.general_work_state(&receipt.id).unwrap(),
            want,
            "{turn} counted: {counted}"
        );
    }
}

#[tokio::test]
async fn a_cancelled_general_item_goes_back_to_todo_without_a_done_time() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(ark_model::MockProvider::new(
        "test",
        vec![ark_model::Completion {
            content: "never read".into(),
            tool_calls: vec![],
            usage: Default::default(),
        }],
    ));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("test")
            .provider("test", provider.clone())
            .build(),
    );
    let o = Orchestrator::builder(&ark, &project)
        .models(models)
        .build()
        .unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("cancel me"),
            "desktop",
            "cancel",
        )
        .await
        .unwrap();
    let crate::GeneralWorkStart::Ready { input, .. } = o.begin_general_work(&receipt.id).unwrap()
    else {
        panic!("expected one initial turn");
    };
    let cancel = ark_runtime::CancelToken::new();
    cancel.cancel();
    let mut session = ark.open_session(&receipt.conversation).unwrap().unwrap();
    ark.ask_session(
        &mut session,
        &input,
        ark_sdk::TurnOptions {
            cancel: Some(cancel),
            ..Default::default()
        },
        |_| {},
    )
    .await
    .unwrap();
    let result = o.settle_general_work(&receipt.id).unwrap().unwrap();
    assert_eq!(result.state, crate::GeneralWorkState::Cancelled);
    let item = o.work_item(&receipt.work).unwrap();
    assert_eq!((item.state(), item.done_ms()), (WorkState::Todo, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_legacy_schedule_dispatch_cannot_cross_adopted_target() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("worker")).await.unwrap();
    let mut record = o
        .schedule("worker", TaskSpec::new("old work"), When::every_minutes(5))
        .unwrap();
    ark.engine()
        .store
        .transact_records::<_, OrchError>(project.id.as_str(), |tx| {
            let mut changed = record.clone();
            changed.target = Some("adopted-definition".into());
            changed.version += 1;
            tx.put_record(SCHEDULE, &changed.id, &serde_json::to_value(&changed)?)?;
            Ok(())
        })
        .unwrap();
    let slot = record.next_ms().unwrap();
    assert!(o
        .inner
        .start_run(&mut record, slot, slot, true, None)
        .await
        .is_err());
    assert!(o.tasks().is_empty());
    let durable: ScheduleRecord = serde_json::from_value(
        ark.engine()
            .store
            .get_record(SCHEDULE, &record.id)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(durable.next_ms(), Some(slot));
    assert_eq!(durable.runs, 0);
    assert_eq!(durable.target.as_deref(), Some("adopted-definition"));
}

#[tokio::test(flavor = "multi_thread")]
async fn work_contexts_isolate_state_and_explicit_files_and_survive_reopen_and_compaction() {
    use ark_core::{ArtifactKind, Claim, ClaimType, Provenance, ResearchState};
    for agent_work in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let reply = |text: &str| ark_model::Completion {
            content: text.into(),
            tool_calls: vec![],
            usage: Default::default(),
        };
        let provider = Arc::new(ark_model::MockProvider::new(
            "test",
            vec![
                reply("ALPHA_ANSWER"),
                reply("BETA_ANSWER"),
                reply("ALPHA_FOLLOWUP"),
            ],
        ));
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(provider.clone())
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("isolation", "").unwrap();
        let models = || -> Arc<dyn ModelResolver> {
            Arc::new(
                crate::Models::builder()
                    .default_model("test")
                    .provider("test", provider.clone())
                    .build(),
            )
        };
        let o = Orchestrator::builder(&ark, &project)
            .models(models())
            .build()
            .unwrap();
        let target = if agent_work {
            o.spawn(AgentSpec::new("reader")).await.unwrap();
            WorkTarget::Agent {
                name: "reader".into(),
            }
        } else {
            WorkTarget::General {
                model: Some("test".into()),
            }
        };
        let seeded = |text: &str| {
            let mut state = ResearchState::new("other objective");
            state.findings.push(Claim::new(text, ClaimType::Fact));
            state
        };
        ark.engine()
            .store
            .put_research_state(&project.id, "", &seeded("ROOT_PRIVATE_FINDING"))
            .unwrap();
        if agent_work {
            ark.engine()
                .store
                .put_research_state(
                    &ProjectId(o.agent("reader").unwrap().scope),
                    "",
                    &seeded("PRIMARY_AGENT_FINDING"),
                )
                .unwrap();
        }
        let file = ark
            .engine()
            .ingest_bytes(
                &project.id,
                "ALPHA_EXPLICIT_INPUT.txt",
                ArtifactKind::Text,
                b"Alpha explicit file",
                Provenance::Ingested {
                    path: "alpha.txt".into(),
                },
            )
            .unwrap();
        let alpha_text = format!("Inspect the supplied art:{}", file.id);
        let alpha = o
            .admit_work(
                target.clone(),
                TaskSpec::new(&alpha_text),
                "desktop",
                "alpha",
            )
            .await
            .unwrap();
        let alpha_session = Session::open(ark.engine(), &alpha.conversation)
            .unwrap()
            .unwrap();
        let alpha_scope = alpha_session.execution_project(ark.engine()).unwrap();
        assert_ne!(alpha_scope, project.id);
        ark.engine()
            .store
            .put_research_state(
                &alpha_scope,
                alpha_session.id().as_str(),
                &seeded("ALPHA_PRIVATE_FINDING"),
            )
            .unwrap();
        if agent_work {
            o.execute_work(&alpha.id).unwrap();
            o.wait(alpha.task.as_deref().unwrap()).await.unwrap();
        } else {
            let mut session = alpha_session;
            ark.ask_session(&mut session, &alpha_text, Default::default(), |_| {})
                .await
                .unwrap();
        }
        let beta = o
            .admit_work(
                target.clone(),
                TaskSpec::new("Independent beta objective"),
                "desktop",
                "beta",
            )
            .await
            .unwrap();
        let beta_scope = Session::open(ark.engine(), &beta.conversation)
            .unwrap()
            .unwrap()
            .execution_project(ark.engine())
            .unwrap();
        assert_ne!(alpha_scope, beta_scope);
        if agent_work {
            o.execute_work(&beta.id).unwrap();
            o.wait(beta.task.as_deref().unwrap()).await.unwrap();
        } else {
            let mut session = Session::open(ark.engine(), &beta.conversation)
                .unwrap()
                .unwrap();
            ark.ask_session(
                &mut session,
                "Independent beta objective",
                Default::default(),
                |_| {},
            )
            .await
            .unwrap();
        }
        assert!(ark
            .engine()
            .store
            .get_artifact(&alpha_scope, &file.id)
            .unwrap()
            .is_some());
        assert!(ark
            .engine()
            .store
            .get_artifact(&beta_scope, &file.id)
            .unwrap()
            .is_none());
        let o = Orchestrator::builder(&ark, &project)
            .models(models())
            .build()
            .unwrap();
        let mut reopened = Session::open(ark.engine(), &alpha.conversation)
            .unwrap()
            .unwrap();
        assert_eq!(
            reopened.execution_project(ark.engine()).unwrap(),
            alpha_scope
        );
        reopened.compact(ark.engine()).unwrap();
        let follow = o
            .admit_work(
                target,
                TaskSpec::new("Continue alpha").item(&alpha.work),
                "desktop",
                "follow",
            )
            .await
            .unwrap();
        assert_eq!(follow.conversation, alpha.conversation);
        if agent_work {
            o.execute_work(&follow.id).unwrap();
            o.wait(follow.task.as_deref().unwrap()).await.unwrap();
        } else {
            ark.ask_session(&mut reopened, "Continue alpha", Default::default(), |_| {})
                .await
                .unwrap();
        }
        let calls = provider.recorded();
        assert_eq!(calls.len(), 3);
        let request = |index: usize| format!("{} {:?}", calls[index].system, calls[index].messages);
        assert!(request(0).contains("ALPHA_PRIVATE_FINDING"));
        assert!(request(0).contains("ALPHA_EXPLICIT_INPUT.txt"));
        assert!(!request(1).contains("ALPHA_PRIVATE_FINDING"));
        assert!(!request(1).contains("ALPHA_EXPLICIT_INPUT.txt"));
        assert!(request(2).contains("ALPHA_PRIVATE_FINDING"));
        for index in 0..3 {
            assert!(!request(index).contains("ROOT_PRIVATE_FINDING"));
            assert!(!request(index).contains("PRIMARY_AGENT_FINDING"));
        }
        let mut forged = Session::open(ark.engine(), &beta.conversation)
            .unwrap()
            .unwrap()
            .record()
            .clone();
        forged.execution_scope = Some(alpha_scope);
        ark.engine()
            .store
            .put_session(
                &beta.conversation,
                &project.id,
                &serde_json::to_value(forged).unwrap(),
            )
            .unwrap();
        let mut forged = Session::open(ark.engine(), &beta.conversation)
            .unwrap()
            .unwrap();
        assert!(ark
            .ask_session(&mut forged, "must refuse", Default::default(), |_| {})
            .await
            .is_err());
        assert_eq!(provider.recorded().len(), 3);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_schedule_runs_keep_one_item_and_independent_conversations_with_exact_followups() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(ark_model::MockProvider::new(
        "test",
        [
            "First scheduled result",
            "Second scheduled result",
            "Follow up on first",
        ]
        .into_iter()
        .map(|answer| ark_model::Completion {
            content: answer.into(),
            tool_calls: vec![],
            usage: Default::default(),
        })
        .collect(),
    ));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("legacy scheduled work", "").unwrap();
    let o = Orchestrator::builder(&ark, &project)
        .models(Arc::new(
            crate::Models::builder()
                .default_model("test")
                .provider("test", provider.clone())
                .build(),
        ))
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("scheduled").model("test"))
        .await
        .unwrap();
    let item = o
        .add_work("person", "Recurring report", Default::default())
        .unwrap();
    let destination = Session::start(ark.engine(), &project.id).unwrap();
    let mut spec = TaskSpec::new("Report")
        .context("Preserve the full context")
        .budget(crate::Budget::default().steps(4).tokens(20_000));
    spec.item = Some(item.id.clone());
    spec.report_to = Some(destination.id().to_string());
    spec.work = Some("original-caller-work".into());
    let schedule = o
        .schedule("scheduled", spec.clone(), When::every_minutes(5))
        .unwrap();
    let first = o
        .run_schedule_now_with_key(&schedule.id, "first")
        .await
        .unwrap();
    assert_eq!(o.wait(&first).await.unwrap().state, TaskState::Done);
    let second = o
        .run_schedule_now_with_key(&schedule.id, "second")
        .await
        .unwrap();
    assert_eq!(o.wait(&second).await.unwrap().state, TaskState::Done);
    assert_eq!(
        o.run_schedule_now_with_key(&schedule.id, "first")
            .await
            .unwrap(),
        first
    );
    let one = o.task(&first).unwrap();
    let two = o.task(&second).unwrap();
    assert_ne!(one.conversation, two.conversation);
    assert_ne!(one.execution_scope, two.execution_scope);
    assert_eq!(one.item.as_deref(), Some(item.id.as_str()));
    assert_eq!(two.item, one.item);
    assert_eq!(one.report_to, spec.report_to);
    assert_eq!(two.report_to, spec.report_to);
    assert_eq!(one.work, spec.work);
    assert_eq!(one.budget.max_tokens, Some(20_000));
    assert!(one.context.contains(&spec.context));
    assert_eq!(o.board().len(), 1);
    let page = o.work_detail("person", &item.id).unwrap();
    let entry = &page.entries[0];
    assert_eq!(entry.receipts.len(), 2);
    let receipt = entry
        .receipts
        .iter()
        .find(|receipt| receipt.task.as_deref() == Some(&first))
        .unwrap();
    o.spawn(AgentSpec::new("other").model("test"))
        .await
        .unwrap();
    let occupied = o
        .admit_work(
            WorkTarget::Agent {
                name: "other".into(),
            },
            TaskSpec::new("Other agent owns the next turn").item(item.id.clone()),
            "manual",
            "other-agent-hold",
        )
        .await
        .unwrap();
    let blocked = o
        .try_admit_work_followup(
            WorkTarget::Agent {
                name: "scheduled".into(),
            },
            TaskSpec::new("Continue the first execution").item(item.id.clone()),
            "manual",
            "followup-first",
            &receipt.id,
        )
        .await
        .unwrap();
    assert!(blocked.is_none());
    assert!(o
        .work_receipt("manual", "followup-first")
        .unwrap()
        .is_none());
    o.execute_work(&occupied.id).unwrap();
    o.cancel(occupied.task.as_ref().unwrap()).unwrap();
    assert_eq!(
        o.wait(occupied.task.as_ref().unwrap()).await.unwrap().state,
        TaskState::Cancelled
    );
    let before_followup_turns = Session::open(ark.engine(), one.conversation.as_ref().unwrap())
        .unwrap()
        .unwrap()
        .turn_count();
    assert_eq!(provider.calls.lock().unwrap().len(), 2);
    let mut followup = TaskSpec::new("Continue the first execution");
    followup.item = Some(item.id.clone());
    let followup = o
        .admit_work_followup(
            WorkTarget::Agent {
                name: "scheduled".into(),
            },
            followup,
            "manual",
            "followup-first",
            &receipt.id,
        )
        .await
        .unwrap();
    assert_eq!(followup.conversation, one.conversation.clone().unwrap());
    o.execute_work(&followup.id).unwrap();
    let continued = o.wait(followup.task.as_ref().unwrap()).await.unwrap();
    assert_eq!(continued.state, TaskState::Done, "{:?}", continued.error);
    assert_eq!(continued.execution_scope, one.execution_scope);
    assert_eq!(provider.calls.lock().unwrap().len(), 3);
    assert_eq!(
        Session::open(ark.engine(), one.conversation.as_ref().unwrap())
            .unwrap()
            .unwrap()
            .turn_count(),
        before_followup_turns + 1
    );
    assert_eq!(
        Session::open(ark.engine(), two.conversation.as_ref().unwrap())
            .unwrap()
            .unwrap()
            .turn_count(),
        1
    );
    let posts =
        ark_runtime::session::posts(ark.engine(), destination.id().as_str(), 0, 100).unwrap();
    assert_eq!(posts.len(), 2);
    let other = o
        .add_work("person", "Other report", Default::default())
        .unwrap();
    let mut wrong = TaskSpec::new("Cross context");
    wrong.item = Some(other.id);
    let before = o.tasks().len();
    assert!(o
        .admit_work_followup(
            WorkTarget::Agent {
                name: "scheduled".into()
            },
            wrong,
            "manual",
            "wrong-scope",
            &receipt.id
        )
        .await
        .is_err());
    assert_eq!(o.tasks().len(), before);
    assert_eq!(
        o.schedule_record(&schedule.id).unwrap().next_ms(),
        schedule.next_ms()
    );
}

#[tokio::test]
async fn legacy_schedule_preflight_failure_retains_due_occurrence_and_durable_backoff() {
    struct Offline(Arc<std::sync::atomic::AtomicUsize>);
    #[async_trait::async_trait]
    impl ModelResolver for Offline {
        async fn resolve(&self, _: &str, _: Option<&str>) -> Result<crate::AgentModels, OrchError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(OrchError::NotAllowed(
                "the selected account is offline".into(),
            ))
        }
    }
    let (_dir, ark, project) = fixture();
    let initial = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    initial.spawn(AgentSpec::new("scheduled")).await.unwrap();
    drop(initial);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let o = Orchestrator::builder(&ark, &project)
        .models(Arc::new(Offline(calls.clone())))
        .build()
        .unwrap();
    let mut task = TaskSpec::new("Report");
    let chat = Session::start(ark.engine(), &project.id)
        .unwrap()
        .id()
        .to_string();
    task.report_to = Some(chat.clone());
    let schedule = o
        .schedule("scheduled", task, When::every_minutes(5))
        .unwrap();
    let slot = schedule.next_ms().unwrap();
    assert!(o.tick_schedules(slot).await.is_empty());
    let retained = o.schedule_record(&schedule.id).unwrap();
    assert_eq!(retained.next_ms(), Some(slot));
    assert_eq!(retained.runs, 0);
    assert_eq!(retained.skipped, 0);
    assert_eq!(retained.admission_failures, 1);
    assert!(retained
        .admission_error
        .as_deref()
        .unwrap()
        .contains("offline"));
    assert!(retained.admission_retry_ms.unwrap() > slot);
    let resolutions = calls.load(std::sync::atomic::Ordering::SeqCst);
    assert!(o.tick_schedules(slot + 1).await.is_empty());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), resolutions);
    assert!(o.tasks().is_empty());
    assert!(o.board().is_empty());
    assert_eq!(
        Session::list(ark.engine(), Some(&project.id))
            .unwrap()
            .len(),
        1
    );
    let observer = Orchestrator::builder(&ark, &project)
        .models(Arc::new(Offline(calls)))
        .build()
        .unwrap();
    let persisted = observer.schedule_record(&schedule.id).unwrap();
    assert_eq!(persisted.admission_retry_ms, retained.admission_retry_ms);
    assert_eq!(persisted.next_ms(), Some(slot));
    assert!(observer
        .tick_schedules(persisted.admission_retry_ms.unwrap())
        .await
        .is_empty());
    let second = observer.schedule_record(&schedule.id).unwrap();
    assert!(observer
        .tick_schedules(second.admission_retry_ms.unwrap())
        .await
        .is_empty());
    let paused = observer.schedule_record(&schedule.id).unwrap();
    assert!(paused.paused());
    assert_eq!(paused.admission_slot_ms, Some(slot));
    assert_eq!(paused.admission_failures, 3);
    let said = ark_runtime::session::posts(ark.engine(), &chat, 0, 100).unwrap();
    assert_eq!(said.len(), 1);
    assert!(said[0].1.text.contains("account is offline"), "{said:?}");
    let reopened = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let resumed = reopened.resume_schedule(&schedule.id).unwrap();
    assert!(!resumed.paused());
    assert_eq!(resumed.next_ms(), Some(slot));
    assert_eq!(resumed.admission_failures, 0);
    assert!(resumed.admission_error.is_none());
}

#[tokio::test]
async fn context_messages_cannot_control_another_live_execution() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::Agent {
                name: "reader".into(),
            },
            TaskSpec::new("request"),
            "desktop",
            "context-owner",
        )
        .await
        .unwrap();
    let task = receipt.task.as_deref().unwrap();
    let mut record = o.task(task).unwrap();
    record.execution_owner = Some("another-runtime".into());
    record.pid = Some(std::process::id());
    record.pid_start = process::own_start();
    ark.engine()
        .store
        .put_record(
            TASK,
            task,
            project.id.as_str(),
            &serde_json::to_value(&record).unwrap(),
        )
        .unwrap();
    assert!(o
        .message("user", "reader", "plain")
        .unwrap_err()
        .to_string()
        .contains("another live runtime"));
    assert!(o
        .message_with_context("user", "reader", "selected", "{selection}")
        .unwrap_err()
        .to_string()
        .contains("another live runtime"));
    assert!(o.agent("reader").unwrap().inbox.is_empty());
}

#[tokio::test]
async fn an_agent_does_not_see_a_schedule_the_person_made_that_reports_into_its_chat() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("ceo")).await.unwrap();
    let chat = o.start_thread("ceo").unwrap();
    let person = o
        .schedule(
            "ceo",
            TaskSpec::new("the person's").report_to(&chat),
            crate::When::every_minutes(120),
        )
        .unwrap();
    let view = crate::tools::Scheduling {
        orch: &o,
        chat: Some(&chat),
        zone: None,
        by: Some("ceo"),
        auto: true,
        turn: None,
    };
    assert!(!view.sees(&person));
}

#[tokio::test]
async fn a_chat_whose_mode_cannot_be_read_is_offered_no_schedule_tools() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("ceo")).await.unwrap();
    let chat = o.start_thread("ceo").unwrap();
    let agent = o.agent("ceo").unwrap();
    let mut spec = TaskSpec::new("hello").thread(&chat);
    spec.person = true;
    let task = TaskRecord::queued(
        "t-1".into(),
        project.id.to_string(),
        "ceo".into(),
        &spec,
        crate::record::Origin::External,
        crate::Budget::default(),
        Vec::new(),
    );
    assert!(o
        .inner
        .schedule_offer(&agent.spec, &task, &agent)
        .is_some_and(|offer| offer.schedule));
    // The chat's record no longer reads.
    ark.engine()
        .store
        .put_session(
            &chat,
            &ProjectId(agent.scope.clone()),
            &serde_json::json!("not a session"),
        )
        .unwrap();
    assert!(o.inner.schedule_offer(&agent.spec, &task, &agent).is_none());
}

/// ADR 0130: the owner's chat asked its agent to hand work to "Engineer censu", then
/// "Censu-Engineer" and "Censu -Enginner"; each was refused ("you may not message"), the agent
/// had no contacts, and the stored name was `censu---engineer`.
#[tokio::test]
async fn on_the_persons_turn_an_agent_reaches_any_of_their_agents_by_the_name_they_wrote() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("censu-ceo").tools(["agents.*"]))
        .await
        .unwrap();
    let mut engineer = AgentSpec::new("censu---engineer");
    engineer.title = "Censu - Engineer".into();
    o.spawn(engineer).await.unwrap();
    o.spawn(AgentSpec::new("engineer")).await.unwrap();

    let mut asked = TaskSpec::new("delegate the magic link work to Engineer censu");
    asked.person = true;
    let turn = o
        .inner
        .create_task("censu-ceo", asked, Origin::External, None)
        .unwrap();
    for name in ["Engineer censu", "Censu-Engineer", "Censu -Enginner"] {
        assert_eq!(
            o.inner.agent_named("censu-ceo", &turn, name),
            Ok("censu---engineer".to_string()),
            "{name}"
        );
    }
    assert_eq!(
        o.inner.agent_named("censu-ceo", &turn, "engineer"),
        Ok("engineer".to_string())
    );
    let e = o
        .inner
        .agent_named("censu-ceo", &turn, "designer")
        .unwrap_err();
    assert!(e.contains("censu---engineer (Censu - Engineer)"), "{e}");
    o.inner
        .start_conversation(
            "censu-ceo",
            &turn,
            "censu---engineer",
            TaskSpec::new("plan, build, test and ship the magic link"),
        )
        .await
        .unwrap();

    // Work nobody asked for in a chat keeps the contacts the agent was given.
    let scheduled = o
        .inner
        .create_task(
            "censu-ceo",
            TaskSpec::new("a scheduled run"),
            Origin::External,
            None,
        )
        .unwrap();
    assert!(!o
        .inner
        .reach_allowed("censu-ceo", &scheduled, "censu---engineer"));
    assert!(o
        .inner
        .agent_named("censu-ceo", &scheduled, "Censu - Engineer")
        .is_err());
}

/// ADR 0130, review findings: a name two live agents could have is not guessed even when the
/// sender reaches only one of them, and a Work item or a scheduled run the person admitted is
/// not their own chat turn.
#[tokio::test]
async fn a_tied_name_is_not_resolved_to_the_one_agent_reached_and_only_a_chat_turn_reaches_all() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("lead").delegates_to(["engineer-censu"]))
        .await
        .unwrap();
    let mut a = AgentSpec::new("censu---engineer");
    a.title = "Censu - Engineer".into();
    o.spawn(a).await.unwrap();
    let mut b = AgentSpec::new("engineer-censu");
    b.title = "Engineer censu".into();
    o.spawn(b).await.unwrap();

    let mut scheduled = TaskSpec::new("a scheduled run the person made");
    scheduled.person = true;
    let run = o
        .inner
        .create_task("lead", scheduled, Origin::External, None)
        .unwrap();
    o.inner
        .state
        .lock()
        .unwrap()
        .tasks
        .get_mut(&run)
        .unwrap()
        .record
        .schedule = Some("s1".into());
    let e = o
        .inner
        .agent_named("lead", &run, "Censu Engineer")
        .unwrap_err();
    assert!(e.contains("could be"), "{e}");
    assert!(!o.inner.reach_allowed("lead", &run, "censu---engineer"));
    assert!(o.inner.reach_allowed("lead", &run, "engineer-censu"));

    // `agents.delegate` reads the name the same way: a tie is not settled by its delegates.
    let delegates = vec!["engineer-censu".to_string()];
    let e = o
        .inner
        .delegate_named("lead", &delegates, "Censu Engineer")
        .unwrap_err();
    assert!(e.contains("could be"), "{e}");
    assert_eq!(
        o.inner.delegate_named("lead", &delegates, "Engineer-Censu"),
        Ok("engineer-censu".to_string())
    );
    assert!(o
        .inner
        .delegate_named("lead", &delegates, "censu---engineer")
        .unwrap_err()
        .contains("may not reach `censu---engineer`"));
}

async fn ended_task(o: &Orchestrator, end: Final) -> String {
    let id = o
        .inner
        .create_task("first", TaskSpec::new("work"), Origin::External, None)
        .unwrap();
    o.inner.finish(&id, end).await;
    id
}

#[tokio::test]
async fn a_person_runs_a_failed_or_cancelled_task_again_and_not_a_done_one() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    for end in [Final::failed("no"), Final::cancelled("stopped")] {
        let id = ended_task(&o, end).await;
        o.inner.retry_record(&id).unwrap();
        assert_eq!(o.task(&id).unwrap().state, TaskState::Queued);
    }
    let done = ended_task(&o, Final::done("yes".into())).await;
    assert!(o.inner.retry_record(&done).is_err());
    assert_eq!(o.task(&done).unwrap().state, TaskState::Done);
}

#[tokio::test]
async fn a_kept_result_reopens_a_failed_or_cancelled_task_and_not_a_done_one() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    for (end, reopened) in [
        (Final::failed("no"), TaskState::Queued),
        (Final::cancelled("stopped"), TaskState::Queued),
        (Final::done("yes".into()), TaskState::Done),
    ] {
        let id = ended_task(&o, end).await;
        ark.engine()
            .store
            .put_record(
                crate::orchestrator::results::RESULT,
                &id,
                project.id.as_str(),
                &serde_json::json!({}),
            )
            .unwrap();
        let (record, _lease) = o.inner.reserve_execution(&id).unwrap();
        assert_eq!(record.state, reopened);
    }
}

async fn moves_fixture() -> (tempfile::TempDir, Orchestrator, String) {
    let (dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    let id = o
        .inner
        .create_task("first", TaskSpec::new("work"), Origin::External, None)
        .unwrap();
    (dir, o, id)
}

fn queued_reasons(o: &Orchestrator, id: &str) -> Vec<String> {
    o.inner
        .events_after(0, 1000)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.kind {
            EventKind::TaskQueued { task, reason } if task == id => Some(reason),
            _ => None,
        })
        .collect()
}

fn open_question() -> Question {
    Question {
        id: "q-1".into(),
        request: ApprovalRequest {
            invocation: None,
            project: None,
            action: "write.once".into(),
            summary: "Write it".into(),
            risk: ark_core::RiskTier::Mutate,
            input: serde_json::json!({}),
            class: "write.once".into(),
            preview: "write.once()".into(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        },
        asked_ms: 1,
        answer: None,
        yes: Default::default(),
    }
}

/// The person's No and the agent set to Auto at once: one of them wins, never both.
#[tokio::test]
async fn a_question_that_auto_closed_takes_no_answer_and_one_answered_is_not_closed() {
    let (_dir, o, id) = moves_fixture().await;
    let request = open_question().request;
    o.inner.move_task(&id, TaskEvent::Start, |_| {}).unwrap();
    let (_, _answer) = o.inner.ask(&id, "first", &request).await;
    assert!(o.inner.close_question(&id));
    assert!(o.answer(&id, ApprovalDecision::Deny).is_err());

    let (_, answer) = o.inner.ask(&id, "first", &request).await;
    o.answer(&id, ApprovalDecision::Deny).unwrap();
    assert!(!o.inner.close_question(&id));
    assert_eq!(answer.await.unwrap(), ApprovalDecision::Deny);
}

#[tokio::test]
async fn a_task_that_waits_is_pending_for_tasks_and_queued_for_capacity() {
    let (_dir, o, id) = moves_fixture().await;
    o.inner.queued(&id, TaskEvent::Block, "tasks t-1".into());
    let t = o.task(&id).unwrap();
    assert_eq!(t.state, TaskState::Pending);
    assert_eq!(t.waiting_on.as_deref(), Some("tasks t-1"));
    o.inner
        .queued(&id, TaskEvent::Queue, "agent first is busy".into());
    let t = o.task(&id).unwrap();
    assert_eq!(t.state, TaskState::Queued);
    assert_eq!(t.waiting_on.as_deref(), Some("agent first is busy"));
    o.inner
        .queued(&id, TaskEvent::Queue, "agent first is busy".into());
    assert_eq!(
        queued_reasons(&o, &id),
        ["tasks t-1", "agent first is busy"]
    );
}

#[tokio::test]
async fn a_run_that_delegates_waits_then_runs_again() {
    let (_dir, o, id) = moves_fixture().await;
    o.inner.move_task(&id, TaskEvent::Start, |_| {}).unwrap();
    assert_eq!(o.task(&id).unwrap().state, TaskState::Running);
    let children = vec!["t-child".to_string()];
    o.inner.park(&id, &children).await;
    let t = o.task(&id).unwrap();
    assert_eq!(t.state, TaskState::Waiting);
    assert_eq!(t.waiting_on.as_deref(), Some("tasks t-child"));
    o.inner.unpark(&id, &children).await;
    let t = o.task(&id).unwrap();
    assert_eq!(t.state, TaskState::Running);
    assert_eq!(t.waiting_on, None);
}

#[tokio::test]
async fn a_run_that_starts_is_running_with_its_attempt_counted() {
    let (_dir, o, id) = moves_fixture().await;
    o.inner.queued(&id, TaskEvent::Queue, "later".into());
    let t = o
        .inner
        .move_task(&id, TaskEvent::Start, |t| {
            t.waiting_on = None;
            t.attempts += 1;
        })
        .unwrap();
    assert_eq!((t.state, t.attempts), (TaskState::Running, 1));
    assert_eq!(o.task(&id).unwrap().state, TaskState::Running);
}

#[tokio::test]
async fn a_process_that_stops_leaves_a_task_by_whether_it_asks() {
    let (_dir, o, asking) = moves_fixture().await;
    let quiet = o
        .inner
        .create_task("first", TaskSpec::new("quiet"), Origin::External, None)
        .unwrap();
    let suspended = o
        .inner
        .create_task("first", TaskSpec::new("held"), Origin::External, None)
        .unwrap();
    for id in [&asking, &quiet, &suspended] {
        o.inner.move_task(id, TaskEvent::Start, |_| {}).unwrap();
    }
    o.inner
        .update_task(&asking, |t| t.question = Some(open_question()));
    o.inner
        .move_task(&suspended, TaskEvent::Suspend, |_| {})
        .unwrap();
    for id in [&asking, &quiet, &suspended] {
        o.inner.leave(id);
    }
    let a = o.task(&asking).unwrap();
    assert_eq!(a.state, TaskState::Waiting);
    assert_eq!(a.waiting_on.as_deref(), Some(WAITING_PERSON));
    let q = o.task(&quiet).unwrap();
    assert_eq!(q.state, TaskState::Queued);
    assert_eq!(q.waiting_on.as_deref(), Some(RESTARTED));
    assert_eq!(o.task(&suspended).unwrap().state, TaskState::Suspended);
}

#[tokio::test]
async fn leave_reads_its_question_in_the_same_lock_that_moves_the_task() {
    let (_dir, o, id) = moves_fixture().await;
    o.inner.move_task(&id, TaskEvent::Start, |_| {}).unwrap();
    o.inner
        .update_task(&id, |t| t.question = Some(open_question()));
    let mut seen = None;
    o.inner
        .move_task_with(
            &id,
            |t| {
                seen = Some(t.asking());
                TaskEvent::Restart { asking: t.asking() }
            },
            |_| {},
        )
        .unwrap();
    assert_eq!(seen, Some(true));
    assert_eq!(o.task(&id).unwrap().state, TaskState::Waiting);
}

#[tokio::test]
async fn a_task_that_cannot_store_its_end_waits_and_then_ends() {
    let (_dir, o, id) = moves_fixture().await;
    let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let lifecycle = Arc::new(ark_tools::TurnLifecycle {
        key: "project".into(),
        initialize: Arc::new(|| Ok(())),
        on_stop: {
            let failed = failed.clone();
            Arc::new(move || {
                if failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err("injected stop failure".into())
                }
            })
        },
        on_finish: Arc::new(|| Ok(())),
    });
    let token = o.inner.cancel_token(&id);
    ark_tools::CommitFence::register_lifecycle(&token, lifecycle).unwrap();
    o.inner.stop(&id, Stop::Cancel);
    let inner = o.inner.clone();
    let task = id.clone();
    let finishing = tokio::spawn(async move {
        inner.finish(&task, Final::cancelled("cancelled")).await;
    });
    let waiting = async {
        loop {
            let t = o.task(&id).unwrap();
            if t.state == TaskState::Waiting {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let t = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap();
    assert_eq!(
        t.waiting_on.as_deref(),
        Some("Could not finish this task. Retrying.")
    );
    finishing.await.unwrap();
    assert_eq!(o.task(&id).unwrap().state, TaskState::Cancelled);
}

#[tokio::test]
async fn a_task_ends_in_the_state_its_outcome_names() {
    let (_dir, o, _) = moves_fixture().await;
    for (end, state) in [
        (Final::done("yes".into()), TaskState::Done),
        (Final::failed("no"), TaskState::Failed),
        (Final::cancelled("stopped"), TaskState::Cancelled),
    ] {
        let id = ended_task(&o, end).await;
        assert_eq!(o.task(&id).unwrap().state, state);
    }
}

#[tokio::test]
async fn a_refused_move_runs_nothing_and_saves_nothing() {
    let (_dir, o, id) = moves_fixture().await;
    o.inner.finish(&id, Final::done("yes".into())).await;
    let stored = |o: &Orchestrator| o.inner.engine.store.get_record(TASK, &id).unwrap();
    let before = stored(&o);
    let before_events = queued_reasons(&o, &id);
    let mut picked = false;
    let mut ran = false;
    let moved = o.inner.try_move(
        &id,
        |_| {
            picked = true;
            TaskEvent::Queue
        },
        |t| {
            ran = true;
            t.waiting_on = Some("never".into());
        },
    );
    assert!(matches!(moved, Err(NotMoved::Refused(_))));
    assert!(picked && !ran);
    let t = o.task(&id).unwrap();
    assert_eq!((t.state, t.waiting_on), (TaskState::Done, None));
    assert_eq!(stored(&o), before);
    assert_eq!(queued_reasons(&o, &id), before_events);
    assert!(matches!(
        o.inner
            .try_move("no-such-task", |_| TaskEvent::Queue, |_| {}),
        Err(NotMoved::Unknown)
    ));
}

#[tokio::test]
async fn a_store_with_automation_records_opens_and_runs_only_plain_schedules() {
    let (_dir, ark, project) = fixture();
    let pid = project.id.as_str().to_string();
    let first = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    first.spawn(AgentSpec::new("first")).await.unwrap();
    let plain = first
        .schedule("first", TaskSpec::new("plain"), When::every_minutes(5))
        .unwrap();
    let retired = first
        .schedule(
            "first",
            TaskSpec::new("automation's"),
            When::every_minutes(5),
        )
        .unwrap();
    first
        .inner
        .change(&retired.id, |s| {
            s.target = Some("a-1".into());
            Ok(())
        })
        .unwrap();
    let legacy = first
        .inner
        .create_task(
            "first",
            TaskSpec::new("a run's task"),
            Origin::External,
            None,
        )
        .unwrap();
    first
        .inner
        .update_task(&legacy, |t| t.run = Some("r-1".into()));
    first
        .inner
        .save_task(&first.inner.state.lock().unwrap().tasks[&legacy].record);
    let store = &first.inner.engine.store;
    store
        .put_record(
            "automation_definition",
            "a-1",
            &pid,
            &serde_json::json!({"id": "a-1", "name": "old"}),
        )
        .unwrap();
    store
        .put_record(
            "automation_run",
            "r-1",
            &pid,
            &serde_json::json!({"id": "r-1", "automation": "a-1", "phase": "running"}),
        )
        .unwrap();
    store
        .append_event(
            &first.inner.stream,
            &serde_json::json!({
                "seq": 0, "at_ms": 1, "project": pid,
                "type": "automation", "automation": "a-1", "run": "r-1"
            }),
        )
        .unwrap();
    let target = crate::WorkTarget::Agent {
        name: "first".into(),
    };
    let receipt = first
        .admit_work(target.clone(), TaskSpec::new("old step"), "desktop", "one")
        .await
        .unwrap();
    let mut submission = store
        .get_record("orch_work_submission", &receipt.id)
        .unwrap()
        .unwrap();
    submission["receipt"]["parent"] = serde_json::json!({"kind": "automation", "run": "r-1"});
    store
        .put_record("orch_work_submission", &receipt.id, &pid, &submission)
        .unwrap();
    store
        .put_record(
            "orch_work_resolution",
            "wf-old",
            &pid,
            &serde_json::json!({
                "work": receipt.work, "user": "me",
                "run": {"kind": "automation", "run": "r-1"},
                "digest": "v1:x", "at_ms": 1
            }),
        )
        .unwrap();
    let failed_work = first
        .admit_work(
            target.clone(),
            TaskSpec::new("failed step"),
            "desktop",
            "two",
        )
        .await
        .unwrap();
    let failed_id = failed_work.task.clone().unwrap();
    let mut task = store.get_record(TASK, &failed_id).unwrap().unwrap();
    task["run"] = serde_json::json!("r-1");
    task["state"] = serde_json::json!("failed");
    task["error"] = serde_json::json!("old failure");
    store.put_record(TASK, &failed_id, &pid, &task).unwrap();
    let retired_key = crate::schedule::manual_receipt_id(&pid, &retired.id, "k").unwrap();
    store
        .put_record(
            crate::schedule::MANUAL_RECEIPT,
            &retired_key,
            &pid,
            &serde_json::json!({
                "schedule": retired.id, "request": "k", "execution": "t-old",
                "created_ms": 1
            }),
        )
        .unwrap();
    let due = plain.next_ms().unwrap().max(retired.next_ms().unwrap());
    drop(first);

    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    assert!(o.events(0, 1000).unwrap().len() >= 2);
    assert!(!o.task_trace(&legacy).unwrap().is_empty());
    assert!(
        o.task(&legacy).is_none(),
        "a task of an automation run is not loaded"
    );
    let ids: Vec<String> = o.schedules().into_iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        std::slice::from_ref(&plain.id),
        "an automation's schedule is not loaded"
    );
    let started = o.tick_schedules(due).await;
    assert_eq!(started.len(), 1);
    assert_eq!(
        o.task(&started[0]).unwrap().schedule.as_deref(),
        Some(plain.id.as_str())
    );
    assert!(o.run_schedule_now(&retired.id).await.is_err());
    assert!(o.run_schedule_now_with_key(&retired.id, "k").await.is_err());
    let window = o.calendar_snapshot(0, 62 * 86_400_000).unwrap();
    let in_calendar: Vec<&str> = window.schedules.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(in_calendar, [plain.id.as_str()]);
    let page = o.work_page("me", false, None, 50).unwrap();
    assert!(!page.entries.is_empty());
    assert!(page.entries.iter().all(|e| e.failures.is_empty()));
    let work = o
        .admit_work(target, TaskSpec::new("new work"), "desktop", "three")
        .await
        .unwrap();
    assert!(o.execute_work(&work.id).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_schedule_run_now_key_is_shared_across_concurrent_instances_and_restart() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("worker")).await.unwrap();
    let schedule = o
        .schedule_with(
            "worker",
            TaskSpec::new("legacy run"),
            When::every_minutes(5),
            ScheduleChange {
                overlap: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let other = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let left = o.clone();
    let right = other.clone();
    let one_id = schedule.id.clone();
    let two_id = one_id.clone();
    let b1 = barrier.clone();
    let b2 = barrier;
    let h1 = tokio::runtime::Handle::current();
    let h2 = h1.clone();
    let first = std::thread::spawn(move || {
        let _entered = h1.enter();
        b1.wait();
        h1.block_on(left.run_schedule_now_with_key(&one_id, "same click"))
    });
    let second = std::thread::spawn(move || {
        let _entered = h2.enter();
        b2.wait();
        h2.block_on(right.run_schedule_now_with_key(&two_id, "same click"))
    });
    let id = first.join().unwrap().unwrap();
    assert_eq!(id, second.join().unwrap().unwrap());
    let owner = if o.task(&id).is_some() { &o } else { &other };
    tokio::time::timeout(Duration::from_secs(5), owner.wait(&id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        o.run_schedule_now_with_key(&schedule.id, "same click")
            .await
            .unwrap(),
        id
    );
    let reopened = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    assert_eq!(
        reopened
            .run_schedule_now_with_key(&schedule.id, "same click")
            .await
            .unwrap(),
        id
    );
    let receipt = reopened
        .schedule_run_receipt(&schedule.id, "same click")
        .unwrap()
        .unwrap();
    assert_eq!(receipt.request, "same click");
    assert_eq!(
        reopened.schedule_record(&schedule.id).unwrap().next_ms(),
        schedule.next_ms()
    );
    assert_eq!(reopened.schedule_record(&schedule.id).unwrap().runs, 1);
    assert_eq!(reopened.tasks().len(), 1);
}

async fn schedule_fixture() -> (tempfile::TempDir, Orchestrator, String) {
    let (dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    let schedule = o
        .schedule("first", TaskSpec::new("work"), When::every_minutes(5))
        .unwrap();
    (dir, o, schedule.id)
}

async fn run_of(o: &Orchestrator, schedule: &str, end: Final) -> String {
    let id = o
        .inner
        .create_task("first", TaskSpec::new("work"), Origin::External, None)
        .unwrap();
    o.inner
        .update_task(&id, |t| t.schedule = Some(schedule.to_string()));
    o.inner
        .change(schedule, |s| {
            s.last_task = Some(id.clone());
            Ok(())
        })
        .unwrap();
    o.inner.finish(&id, end).await;
    id
}

#[tokio::test]
async fn a_task_a_schedule_made_for_one_run_ends_with_it_and_the_persons_own_waits() {
    let (_dir, o, id) = schedule_fixture().await;
    let own = o.add_work("person", "work", Default::default()).unwrap();
    for (item, made_by_run) in [(None, true), (Some(own.id.clone()), false)] {
        o.inner
            .change(&id, |s| {
                s.task.item = item.clone();
                Ok(())
            })
            .unwrap();
        let work = match &item {
            Some(id) => id.clone(),
            None => o.add_work("person", "work", Default::default()).unwrap().id,
        };
        let run = o
            .inner
            .create_task(
                "first",
                TaskSpec::new("work").item(work.clone()),
                Origin::External,
                None,
            )
            .unwrap();
        o.inner.update_task(&run, |t| t.schedule = Some(id.clone()));
        o.inner.finish(&run, Final::failed("stopped")).await;
        let after = o.work_item(&work).unwrap();
        assert_eq!(
            (after.state() == WorkState::Done, after.blocked.is_none()),
            (made_by_run, made_by_run),
            "{after:?}"
        );
        assert!(after
            .log
            .iter()
            .any(|step| step.text == "It did not finish."));
    }
}

#[tokio::test]
async fn a_pause_keeps_the_schedule_without_a_next_time_and_a_resume_runs_it_again() {
    let (_dir, o, id) = schedule_fixture().await;
    o.inner
        .change(&id, |s| {
            s.admission_slot_ms = Some(5);
            Ok(())
        })
        .unwrap();
    let paused = o.pause_schedule(&id).unwrap();
    assert!(paused.paused() && paused.next_ms().is_none());
    assert_eq!(paused.admission_slot_ms, None);
    assert!(o.schedule_record(&id).unwrap().paused());
    let resumed = o.resume_schedule(&id).unwrap();
    assert!(!resumed.paused() && resumed.next_ms().is_some());
    assert_eq!(resumed.failures(), 0);
}

#[tokio::test]
async fn a_run_that_fails_counts_and_one_that_succeeds_clears_the_count() {
    let (_dir, o, id) = schedule_fixture().await;
    let failed = run_of(&o, &id, Final::failed("no")).await;
    let s = o.schedule_record(&id).unwrap();
    assert_eq!((s.failures(), s.counted()), (1, Some(failed.as_str())));
    let done = run_of(&o, &id, Final::done("yes".into())).await;
    let s = o.schedule_record(&id).unwrap();
    assert_eq!((s.failures(), s.counted()), (0, Some(done.as_str())));
    assert_eq!(s.partial(), None);
    assert!(!s.paused() && s.next_ms().is_some());
}

#[tokio::test]
async fn three_failed_runs_in_a_row_pause_the_schedule_and_a_resume_forgets_them() {
    let (_dir, o, id) = schedule_fixture().await;
    for failures in 1..=3 {
        run_of(&o, &id, Final::failed("no")).await;
        assert_eq!(o.schedule_record(&id).unwrap().failures(), failures);
    }
    let s = o.schedule_record(&id).unwrap();
    assert!(s.paused() && s.next_ms().is_none());
    let resumed = o.resume_schedule(&id).unwrap();
    assert!(!resumed.paused() && resumed.failures() == 0);
}

#[tokio::test]
async fn a_run_that_ends_while_the_schedule_is_paused_is_counted_and_keeps_it_paused() {
    let (_dir, o, id) = schedule_fixture().await;
    o.pause_schedule(&id).unwrap();
    let done = run_of(&o, &id, Final::done("yes".into())).await;
    let s = o.schedule_record(&id).unwrap();
    assert_eq!(s.counted(), Some(done.as_str()));
    assert!(s.paused() && s.next_ms().is_none());
}

#[tokio::test]
async fn a_retimed_schedule_gets_its_next_time_and_a_paused_one_stays_paused() {
    let (_dir, o, id) = schedule_fixture().await;
    let change = || ScheduleChange {
        when: Some(When::every_minutes(10)),
        ..Default::default()
    };
    let moved = o.change_schedule(&id, change()).unwrap();
    assert!(moved.next_ms().is_some() && !moved.paused());
    o.pause_schedule(&id).unwrap();
    let still = o.change_schedule(&id, change()).unwrap();
    assert!(still.paused() && still.next_ms().is_none());
}

fn fail_twice(s: &mut ScheduleRecord) -> Result<(), OrchError> {
    for run in ["seed-1", "seed-2"] {
        s.apply(ScheduleEvent::RunEnded {
            run: run.into(),
            count: Count::Failure,
            first: false,
            partial: Partial::Unchanged,
        })?;
    }
    Ok(())
}

/// A run that ended before the schedule named it, as when a process died in between: only the
/// tick and the admission count it.
async fn unseen_run(o: &Orchestrator, schedule: &str, end: Final) {
    let id = o
        .inner
        .create_task("first", TaskSpec::new("work"), Origin::External, None)
        .unwrap();
    o.inner
        .update_task(&id, |t| t.schedule = Some(schedule.to_string()));
    o.inner.finish(&id, end).await;
    o.inner
        .change(schedule, |s| {
            s.last_task = Some(id.clone());
            Ok(())
        })
        .unwrap();
}

fn failing(o: &Orchestrator, schedule: &str) {
    o.inner.change(schedule, fail_twice).unwrap();
}

fn schedule_changes(o: &Orchestrator) -> usize {
    o.events(0, 5000)
        .unwrap()
        .iter()
        .filter(|e| matches!(e.kind, EventKind::ScheduleChanged { .. }))
        .count()
}

#[tokio::test]
async fn q1_resuming_a_schedule_that_is_not_paused_moves_its_time_and_clears_failures() {
    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    o.inner
        .change(&id, |s| {
            Ok(s.apply(ScheduleEvent::Retime { next: Some(1) })?)
        })
        .unwrap();
    let s = o.resume_schedule(&id).unwrap();
    assert!(!s.paused());
    assert_eq!((s.failures(), s.next_ms() > Some(1)), (0, true));
}

#[tokio::test]
async fn q2_a_cancelled_run_clears_failures_in_the_tick_and_admission_not_when_it_ends() {
    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    run_of(&o, &id, Final::cancelled("stopped")).await;
    assert_eq!(o.schedule_record(&id).unwrap().failures(), 2);

    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    unseen_run(&o, &id, Final::cancelled("stopped")).await;
    let slot = o.schedule_record(&id).unwrap().next_ms().unwrap();
    o.tick_schedules(slot).await;
    assert_eq!(o.schedule_record(&id).unwrap().failures(), 0);

    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    unseen_run(&o, &id, Final::cancelled("stopped")).await;
    o.run_schedule_now(&id).await.unwrap();
    assert_eq!(o.schedule_record(&id).unwrap().failures(), 0);
}

#[tokio::test]
async fn q3_pausing_a_spent_one_time_schedule_keeps_it_paused_with_no_time() {
    let (_dir, o, id) = schedule_fixture().await;
    o.inner
        .change(&id, |s| {
            s.when.once = true;
            Ok(s.apply(ScheduleEvent::Fire { next: None })?)
        })
        .unwrap();
    let spent = o.schedule_record(&id).unwrap();
    assert!(!spent.paused() && spent.next_ms().is_none());
    let p = o.pause_schedule(&id).unwrap();
    assert!(p.paused() && p.next_ms().is_none());
    assert!(o.schedule_record(&id).unwrap().paused());
}

#[tokio::test]
async fn q4_only_pause_schedule_clears_the_admission_slot() {
    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    o.inner
        .change(&id, |s| {
            s.admission_slot_ms = Some(5);
            Ok(())
        })
        .unwrap();
    let mut automatic = o.schedule_record(&id).unwrap();
    o.inner.pause_failing(&mut automatic).unwrap();
    assert!(automatic.paused() && automatic.next_ms().is_none());
    assert_eq!(automatic.admission_slot_ms, Some(5));
    let p = o.pause_schedule(&id).unwrap();
    assert_eq!((p.admission_slot_ms, p.failures()), (None, 2));
}

#[tokio::test]
async fn q6_the_tick_pauses_at_three_failures_but_a_run_ending_leaves_a_paused_one_alone() {
    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    o.inner
        .change(&id, |s| {
            Ok(s.apply(ScheduleEvent::RunEnded {
                run: "seed-3".into(),
                count: Count::Failure,
                first: false,
                partial: Partial::Unchanged,
            })?)
        })
        .unwrap();
    let slot = o.schedule_record(&id).unwrap().next_ms().unwrap();
    assert!(o.tick_schedules(slot).await.is_empty());
    assert!(o.schedule_record(&id).unwrap().paused());

    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    let before = schedule_changes(&o);
    run_of(&o, &id, Final::failed("no")).await;
    let s = o.schedule_record(&id).unwrap();
    assert!(s.paused() && s.failures() == 3);
    let paused_by_the_run = schedule_changes(&o) - before;

    let (_dir, o, id) = schedule_fixture().await;
    failing(&o, &id);
    o.pause_schedule(&id).unwrap();
    let before = schedule_changes(&o);
    run_of(&o, &id, Final::failed("no")).await;
    assert_eq!(o.schedule_record(&id).unwrap().failures(), 3);
    assert_eq!(
        schedule_changes(&o) - before,
        paused_by_the_run - 1,
        "no second pause"
    );
    let before = schedule_changes(&o);
    o.inner.end_continuation(&id, "stopped".into(), true);
    assert_eq!(o.schedule_record(&id).unwrap().failures(), 4);
    assert_eq!(schedule_changes(&o) - before, 1, "no second pause");
}

/// A program's item stays its own however work starts for it (ADR 0163).
#[tokio::test]
async fn work_for_a_programs_item_is_from_outside_by_every_road() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    for name in ["lead", "reader"] {
        o.spawn(AgentSpec::new(name).delegates_to(["reader"]))
            .await
            .unwrap();
    }
    let plain = || crate::WorkChange::default();
    let item = o
        .add_work_from("planner-app", "planner-app", "look", plain())
        .unwrap();
    let mine = o.add_work("reader", "mine", plain()).unwrap();
    assert_eq!(mine.outside, "");

    // Handed on by an agent on the person's own work.
    let own = o
        .inner
        .create_task("lead", TaskSpec::new("plan"), Origin::External, None)
        .unwrap();
    let origin = Origin::Agent {
        agent: "lead".into(),
        task: own,
    };
    let handed = o
        .inner
        .create_task("reader", TaskSpec::new("look").item(&item.id), origin, None)
        .unwrap();
    assert_eq!(o.task(&handed).unwrap().outside, "planner-app");

    // Only an agent that works for the program makes an item the program's, and by its words.
    let noted = |note: &str| crate::WorkChange {
        note: Some(note.into()),
        ..Default::default()
    };
    let kept = o
        .change_work_as_agent("reader", "", &mine.id, noted("a"))
        .unwrap();
    assert_eq!(kept.outside, "");
    let turned = o
        .change_work_as_agent("reader", "planner-app", &mine.id, noted("b"))
        .unwrap();
    assert_eq!(turned.outside, "planner-app");

    let refused = o
        .admit_work(
            WorkTarget::General { model: None },
            TaskSpec::new("look").item(&mine.id),
            "window",
            "one",
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("comes from planner-app"), "{refused}");
}

/// An item kept before `outside` was is read by who made it.
#[tokio::test]
async fn an_old_item_of_a_program_is_read_as_its_own() {
    let (_dir, ark, project) = fixture();
    let build = || {
        Orchestrator::builder(&ark, &project)
            .models(test_models())
            .build()
            .unwrap()
    };
    let o = build();
    o.spawn(AgentSpec::new("reader")).await.unwrap();
    let ids: Vec<String> = ["planner-app", "reader", crate::board::PERSON, crate::CHAT]
        .iter()
        .map(|by| o.add_work(by, "look", Default::default()).unwrap().id)
        .collect();
    drop(o);
    let o = build();
    let read: Vec<String> = ids
        .iter()
        .map(|id| o.work_item(id).unwrap().outside)
        .collect();
    assert_eq!(read, ["planner-app", "", "", ""]);
}

#[tokio::test]
async fn saving_another_field_of_an_old_record_keeps_its_stored_words() {
    let (_dir, o, _) = schedule_fixture().await;
    let brief = "Check every page of the shop and every button on each, then say what is broken in one list";
    let task = o
        .inner
        .create_task("first", TaskSpec::new(brief), Origin::External, None)
        .unwrap();
    let id = o.add_work("person", "work", Default::default()).unwrap().id;
    let cut = "Check every page of the shop and every…";
    {
        let mut st = o.inner.state.lock().unwrap();
        let item = st.work.get_mut(&id).unwrap();
        item.title = cut.into();
        item.handed = true;
        item.tasks = vec![task];
        o.inner
            .engine
            .store
            .transact_records::<_, OrchError>(o.project().id.as_str(), |tx| {
                tx.put_record(crate::board::WORK, &id, &serde_json::to_value(&item)?)?;
                Ok(())
            })
            .unwrap();
    }
    let shown = o.work_item(&id).unwrap();
    assert_eq!(shown.note, brief);
    let sent_back = crate::WorkChange::default()
        .title(shown.title)
        .note(shown.note)
        .due("2027-01-02");
    o.change_work("person", &id, sent_back).unwrap();
    let st = o.inner.state.lock().unwrap();
    assert_eq!(
        (st.work[&id].title.as_str(), st.work[&id].note.as_str()),
        (cut, "")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_stays_doing_while_the_persons_own_run_is_still_going() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(ark_model::MockProvider::new(
        "test",
        vec![ark_model::Completion {
            content: "my part is done".into(),
            tool_calls: vec![],
            usage: Default::default(),
        }],
    ));
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = crate::Models::builder()
        .default_model("test")
        .provider("test", provider)
        .build();
    let o = Orchestrator::builder(&ark, &project)
        .models(Arc::new(models))
        .build()
        .unwrap();
    let receipt = o
        .admit_work(
            crate::WorkTarget::General { model: None },
            TaskSpec::new("the person's part"),
            "desktop",
            "one",
        )
        .await
        .unwrap();
    o.spawn(AgentSpec::new("writer")).await.unwrap();
    let spec = TaskSpec::new("the agent's part").item(&receipt.work);
    let task = o.submit("writer", spec).unwrap();
    assert_eq!(
        o.wait(&task).await.unwrap().state,
        crate::record::TaskState::Done
    );
    let column = o.work_item(&receipt.work).unwrap().state();
    assert_eq!(column, crate::board::WorkState::Doing);
}

const WAIT: u64 = unanswered::AFTER_MS;

/// A running task that asked, the answer its run waits for, and when it asked.
async fn asked(
    o: &Orchestrator,
    id: &str,
) -> (tokio::sync::oneshot::Receiver<ApprovalDecision>, u64) {
    o.inner.move_task(id, TaskEvent::Start, |_| {}).unwrap();
    let (_, answer) = o.inner.ask(id, "first", &open_question().request).await;
    (answer, o.task(id).unwrap().question.unwrap().asked_ms)
}

#[tokio::test]
async fn a_question_nobody_answers_closes_and_nothing_is_allowed() {
    let (_dir, o, id) = moves_fixture().await;
    let (mut answer, at) = asked(&o, &id).await;
    o.inner.close_unanswered(at + WAIT - 1);
    assert!(o.task(&id).unwrap().question.is_some());
    o.tick_schedules(at + WAIT).await;
    assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::Unanswered);
    let t = o.task(&id).unwrap();
    assert!(t.question.is_none() && t.decisions.is_empty());
    assert_eq!(t.missed.len(), 1);
    let late = o.answer(&id, ApprovalDecision::AllowOnce).unwrap_err();
    assert!(late.to_string().contains(unanswered::CLOSED), "{late}");
}

#[tokio::test]
async fn an_answer_in_the_last_moment_stands() {
    let (_dir, o, id) = moves_fixture().await;
    let (mut answer, at) = asked(&o, &id).await;
    o.inner.close_unanswered(at + WAIT - 1);
    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    o.inner.close_unanswered(at + WAIT);
    assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::AllowOnce);
    assert!(o.task(&id).unwrap().missed.is_empty());
}

/// `/task answer <task> always` and an old client, for a command written for one time.
#[tokio::test]
async fn always_for_a_one_off_command_is_refused_and_the_task_still_asks() {
    let (_dir, o, id) = moves_fixture().await;
    let mut request = open_question().request;
    request.action = "process.start".into();
    request.input = serde_json::json!({ "command": "git status; df -h" });
    o.inner.move_task(&id, TaskEvent::Start, |_| {}).unwrap();
    let (_, mut answer) = o.inner.ask(&id, "first", &request).await;
    let refused = o.answer(&id, ApprovalDecision::AllowAlways).unwrap_err();
    assert!(
        refused.to_string().contains("cannot be always allowed"),
        "{refused}"
    );
    assert!(answer.try_recv().is_err());
    o.answer(&id, ApprovalDecision::AllowOnce).unwrap();
    assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::AllowOnce);
}

#[tokio::test]
async fn a_question_for_work_from_another_computer_closes_too() {
    let (_dir, o, id) = moves_fixture().await;
    o.inner.update_task(&id, |t| t.from_computer = true);
    let (mut answer, at) = asked(&o, &id).await;
    o.inner.close_unanswered(at + WAIT);
    assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::Unanswered);
}

#[tokio::test]
async fn a_question_does_not_close_under_a_person_who_writes_in_its_chat() {
    let (_dir, o, id) = moves_fixture().await;
    let (mut answer, at) = asked(&o, &id).await;
    let later = o
        .inner
        .create_task("first", TaskSpec::new("and also"), Origin::External, None)
        .unwrap();
    o.inner.update_task(&later, |t| {
        t.person = true;
        t.created_ms = at + WAIT - 2 * 60 * 1000;
    });
    o.inner.close_unanswered(at + WAIT);
    assert!(answer.try_recv().is_err());
    o.inner.close_unanswered(at + 2 * WAIT - 2 * 60 * 1000);
    assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::Unanswered);
}

#[tokio::test]
async fn a_scheduled_runs_question_waits_for_the_next_time() {
    let (_dir, o, id) = moves_fixture().await;
    let schedule = o
        .schedule(
            "first",
            TaskSpec::new("daily"),
            crate::When::every_minutes(120),
        )
        .unwrap();
    let (mut answer, at) = asked(&o, &id).await;
    o.inner
        .update_task(&id, |t| t.schedule = Some(schedule.id.clone()));
    o.inner.close_unanswered(at + WAIT);
    assert!(answer.try_recv().is_err());
    o.inner.close_unanswered(at + 120 * 60 * 1000);
    assert_eq!(answer.try_recv().unwrap(), ApprovalDecision::Unanswered);
}

#[tokio::test]
async fn after_one_miss_the_run_is_not_asked_again() {
    let (_dir, o, id) = moves_fixture().await;
    let (_answer, at) = asked(&o, &id).await;
    o.inner.close_unanswered(at + WAIT);
    let on_behalf = OnBehalf {
        orch: o.inner.clone(),
        agent: "first".into(),
        task: id.clone(),
        gate: Arc::new(ApprovalGate::new(Arc::new(ark_runtime::FixedApprover(
            ApprovalDecision::AllowOnce,
        )))),
        outside: false,
        follows_auto: None,
    };
    let same = open_question().request;
    let mut other = same.clone();
    other.input = serde_json::json!({"n": 2});
    for request in [&same, &other] {
        assert_eq!(
            on_behalf.decide(request).await,
            ApprovalDecision::Unanswered
        );
    }
    let t = o.task(&id).unwrap();
    assert_eq!((t.missed.len(), t.usage.asked), (2, 1));
    let mut capability = same.clone();
    capability.action = "acquire_capability".into();
    assert!(!o.inner.refuse_missed(&id, &capability));
}

#[tokio::test]
async fn a_question_older_than_a_restart_closes() {
    let (_dir, ark, project) = fixture();
    let build = || {
        Orchestrator::builder(&ark, &project)
            .models(test_models())
            .build()
            .unwrap()
    };
    let o = build();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    let id = o
        .inner
        .create_task("first", TaskSpec::new("work"), Origin::External, None)
        .unwrap();
    let (_, at) = asked(&o, &id).await;
    drop(o);
    let o = build();
    o.tick_schedules(at + WAIT).await;
    let t = o.task(&id).unwrap();
    assert!(t.question.is_none());
    assert_eq!(t.missed.len(), 1);
}

#[tokio::test]
async fn a_window_answer_is_not_stored_before_its_work_is_done() {
    let (_dir, ark, project) = fixture();
    let build = || {
        Orchestrator::builder(&ark, &project)
            .models(test_models())
            .build()
            .unwrap()
    };
    let o = build();
    o.spawn(AgentSpec::new("first")).await.unwrap();
    let id = o
        .inner
        .create_task("first", TaskSpec::new("work"), Origin::External, None)
        .unwrap();
    let _waiting = asked(&o, &id).await;
    let card = serde_json::to_value(open_question().request).unwrap();
    assert!(o.answer_card(&id, &card, ApprovalDecision::AllowOnce));
    // A later write of the record, while the sign-in or install still runs.
    o.inner.update_task(&id, |_| {});
    drop(o);
    let question = build().task(&id).unwrap().question.unwrap();
    assert_eq!(question.answer, None);
}

/// A run whose question closed, then ended with `end`.
async fn ended_unanswered(o: &Orchestrator, id: &str, action: &str, end: Final) {
    let (_answer, at) = asked(o, id).await;
    o.inner.close_unanswered(at + WAIT);
    o.inner.update_task(id, |t| {
        t.missed[0].request.action = action.to_string();
    });
    o.inner.finish(id, end).await;
}

#[tokio::test]
async fn a_run_says_first_what_did_not_run() {
    let (_dir, o, id) = moves_fixture().await;
    let end = Final::done("I did the rest.".into());
    ended_unanswered(&o, &id, "write.once", end).await;
    assert_eq!(
        o.task(&id).unwrap().result.unwrap(),
        "Not done: nobody answered in time.\n- write.once()\n\nI did the rest."
    );
}

#[tokio::test]
async fn a_message_nobody_allowed_is_listed_as_not_sent() {
    let (_dir, o, id) = moves_fixture().await;
    ended_unanswered(&o, &id, "computer.send", Final::failed("no reply")).await;
    let error = o.task(&id).unwrap().error.unwrap();
    assert!(error.starts_with("no reply"), "{error}");
    assert!(error.contains("- Not sent: write.once()"), "{error}");
}

#[tokio::test]
async fn a_call_allowed_later_is_not_listed() {
    let (_dir, o, id) = moves_fixture().await;
    let (_answer, at) = asked(&o, &id).await;
    o.inner.close_unanswered(at + WAIT);
    o.inner.update_task(&id, |t| {
        t.decisions.push(crate::record::Decision {
            key: t.missed[0].call.clone(),
            decision: ApprovalDecision::AllowOnce,
            attempt: t.attempts,
            carry: false,
        });
    });
    o.inner.finish(&id, Final::done("Done.".into())).await;
    assert_eq!(o.task(&id).unwrap().result.unwrap(), "Done.");
}

#[tokio::test]
async fn a_scheduled_run_nobody_answered_is_not_one_of_the_failures() {
    let (_dir, o, schedule) = schedule_fixture().await;
    for _ in 0..3 {
        let id = o
            .inner
            .create_task("first", TaskSpec::new("work"), Origin::External, None)
            .unwrap();
        o.inner
            .update_task(&id, |t| t.schedule = Some(schedule.clone()));
        o.inner
            .change(&schedule, |s| {
                s.last_task = Some(id.clone());
                Ok(())
            })
            .unwrap();
        let (_answer, at) = asked(&o, &id).await;
        // Past the schedule's next time, which is when a run's question closes.
        o.inner.close_unanswered(at + 1000 * WAIT);
        o.inner.finish(&id, Final::failed("no report")).await;
    }
    let s = o.schedule_record(&schedule).unwrap();
    assert_eq!(s.failures(), 0);
    assert!(!s.paused());
}

#[tokio::test]
async fn a_record_without_unanswered_questions_loads() {
    let (_dir, o, id) = moves_fixture().await;
    let stored = serde_json::to_value(o.task(&id).unwrap()).unwrap();
    assert!(stored.get("missed").is_none());
    let read: TaskRecord = serde_json::from_value(stored).unwrap();
    assert!(read.missed.is_empty());
}

/// A message a client sent, whose run died inside a command: it goes on, as other work does.
#[tokio::test]
async fn a_sent_message_cut_in_a_command_by_a_restart_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(BlockingWorkProvider {
        calls: Default::default(),
        entered: Default::default(),
        released: tokio::sync::Semaphore::new(1),
    });
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(provider.clone())
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("project", "test").unwrap();
    let models = Arc::new(
        crate::Models::builder()
            .default_model("blocked")
            .provider("blocked", provider.clone())
            .build(),
    );
    let open = || {
        Orchestrator::builder(&ark, &project)
            .models(models.clone())
            .build()
            .unwrap()
    };
    let (id, receipt) = {
        let o = open();
        o.spawn(AgentSpec::new("reader")).await.unwrap();
        let receipt = o
            .admit_work(
                crate::WorkTarget::Agent {
                    name: "reader".into(),
                },
                TaskSpec::new("run the tests"),
                "desktop",
                "one",
            )
            .await
            .unwrap();
        let id = receipt.task.clone().unwrap();
        let scope = ProjectId(o.agent("reader").unwrap().scope);
        let mut record = o.task(&id).unwrap();
        record.apply(TaskEvent::Start).unwrap();
        record.attempts = 1;
        record.started_ms = Some(1);
        ark.engine()
            .store
            .put_record(
                "orch_task",
                &id,
                project.id.as_str(),
                &serde_json::json!(record),
            )
            .unwrap();
        let mut call = ark_core::Invocation::new(
            "process.start",
            ark_core::RiskTier::Mutate,
            serde_json::json!({"command": "cargo test"}),
        );
        call.status = ark_core::InvocationStatus::Running;
        call.pid = Some(999_999);
        call.work = Some(id.clone());
        ark.engine().store.put_invocation(&scope, &call).unwrap();
        (id, receipt.id)
    };
    let o = open();
    o.execute_work(&receipt).unwrap();
    let task = o.wait(&id).await.unwrap();
    assert_eq!(task.state, TaskState::Done, "{:?}", task.error);
}

#[tokio::test]
async fn a_task_asked_for_again_is_added_once() {
    let (_dir, ark, project) = fixture();
    let o = Orchestrator::builder(&ark, &project)
        .models(test_models())
        .build()
        .unwrap();
    let add = |request: &str| {
        o.add_work_once("Call the bank", Default::default(), request)
            .unwrap()
            .id
    };
    let first = add("mutation-1");
    assert_eq!(add("mutation-1"), first);
    assert_ne!(add("mutation-2"), first);
}
