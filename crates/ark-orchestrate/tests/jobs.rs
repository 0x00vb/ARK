//! A job is a task with declared outputs (ADR 0159): the files it must leave, why it ended,
//! the model that answered and the files it wrote. Scripted models; no model or network.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Message, Provider, ProviderError, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use ark_tools::ProducedArtifact;
use serde_json::json;
use tokio::sync::Notify;

/// A scripted model: each call takes the next reply, and may wait for a gate first.
struct Script {
    name: &'static str,
    replies: Mutex<VecDeque<Completion>>,
    gate: Option<Arc<Notify>>,
}

impl Script {
    fn new(name: &'static str, replies: Vec<Completion>) -> Arc<Self> {
        Arc::new(Script {
            name,
            replies: Mutex::new(replies.into()),
            gate: None,
        })
    }
    fn gated(replies: Vec<Completion>, gate: Arc<Notify>) -> Arc<Self> {
        Arc::new(Script {
            name: "script",
            replies: Mutex::new(replies.into()),
            gate: Some(gate),
        })
    }
}

#[async_trait::async_trait]
impl Provider for Script {
    async fn complete(
        &self,
        _system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        if let Some(gate) = &self.gate {
            gate.notified().await;
        }
        let next = self.replies.lock().unwrap().pop_front();
        Ok(next.unwrap_or_else(|| answer("(no more script)")))
    }
    fn describe(&self) -> String {
        self.name.into()
    }
}

/// A model that is down.
struct Down(&'static str);

#[async_trait::async_trait]
impl Provider for Down {
    async fn complete(
        &self,
        _system: &str,
        _messages: &[Message],
        _tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        Err(ProviderError::Api {
            provider: self.0.into(),
            detail: "no reply".into(),
        })
    }
    fn describe(&self) -> String {
        self.0.into()
    }
}

fn answer(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::measured(100, 20),
    }
}

fn estimated(text: &str) -> Completion {
    Completion {
        usage: Usage {
            measured: false,
            ..Usage::measured(100, 20)
        },
        ..answer(text)
    }
}

fn call(name: &str, args: serde_json::Value) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c0".into(),
            name: name.into(),
            arguments: args,
        }],
        usage: Usage::measured(100, 20),
    }
}

fn put(path: &str) -> Completion {
    call(
        "files.put",
        json!({ "path": path, "text": format!("content of {path}") }),
    )
}

/// Writes a file into the project folder and says so, as the file tools do.
struct Put;

#[async_trait::async_trait]
impl Adapter for Put {
    fn name(&self) -> &str {
        "files"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new("files.put", "write a file", RiskTier::Mutate),
            ActionDescriptor::new("files.relink", "point a link elsewhere", RiskTier::Mutate),
        ]
    }
    async fn run(
        &self,
        action: &str,
        input: serde_json::Value,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let root = ctx.workspace.clone().expect("a folder");
        if action == "files.relink" {
            #[cfg(unix)]
            {
                let link = root.join("link");
                std::fs::remove_file(&link).unwrap();
                std::os::unix::fs::symlink(input["to"].as_str().unwrap(), &link).unwrap();
            }
            return Ok(ActionOutput::json(json!({ "relinked": true })));
        }
        let path = input["path"].as_str().unwrap().to_string();
        let to = root.join(&path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(&to, input["text"].as_str().unwrap()).unwrap();
        let mut out = ActionOutput::json(json!({ "wrote": path }));
        out.produced
            .push(ProducedArtifact::text(path.clone(), "x").at(path));
        Ok(out)
    }
}

struct App {
    _dir: tempfile::TempDir,
    ark: Ark,
    project: Project,
}

impl App {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ark = Ark::builder()
            .store_root(dir.path())
            .tool(Arc::new(Put))
            .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let project = ark.create_project("p", "").unwrap();
        App {
            _dir: dir,
            ark,
            project,
        }
    }

    fn folder(&self) -> std::path::PathBuf {
        self.ark.engine().workspace_dir(&self.project.id).unwrap()
    }

    async fn agent(&self, model: Arc<dyn Provider>) -> Orchestrator {
        self.agent_capped(model, UNATTENDED_TOKENS_PER_DAY).await
    }

    async fn agent_capped(&self, model: Arc<dyn Provider>, daily: u64) -> Orchestrator {
        let o = Orchestrator::builder(&self.ark, &self.project)
            .configure_models(move |b| b.provider("m", model))
            .unattended_tokens_per_day(daily)
            .build()
            .unwrap();
        o.spawn(
            AgentSpec::new("w")
                .model("m")
                .tools(["files.*"])
                .allow_mutate(true),
        )
        .await
        .unwrap();
        o
    }
}

/// Past the clock's grain, so a file written before a task started is older than it.
async fn tick() {
    tokio::time::sleep(Duration::from_millis(30)).await;
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..400 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn a_job_that_leaves_its_file_ends_completed_with_what_it_wrote_and_the_model_that_answered()
{
    let app = App::new();
    let m = Script::new(
        "script",
        vec![
            put("out/report.md"),
            put("out/report.md"),
            answer("written"),
        ],
    );
    let o = app.agent(m).await;
    let done = o
        .run("w", TaskSpec::new("write the report").expect(["out/*.md"]))
        .await
        .unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    assert!(done.missing.is_empty());
    assert_eq!(done.end(), Some(End::Completed));
    assert_eq!(done.written, vec!["out/report.md"], "once, however often");
    assert_eq!(done.used_model, "script");
    let shown = o
        .graph()
        .tasks
        .into_iter()
        .find(|t| t.task == done.id)
        .unwrap();
    assert_eq!(shown.used_model, "script", "the answer's menu reads it");
    assert!(done.usage.measured);
}

#[tokio::test]
async fn a_job_that_ends_without_its_file_fails_and_says_which_is_missing() {
    let app = App::new();
    let o = app
        .agent(Script::new("script", vec![answer("all done, trust me")]))
        .await;
    let done = o
        .run(
            "w",
            TaskSpec::new("write the report").expect(["out/report.md", "notes.md"]),
        )
        .await
        .unwrap();
    assert_eq!(done.state, TaskState::Failed);
    assert_eq!(
        done.error.as_deref(),
        Some("expected output missing: out/report.md, notes.md")
    );
    assert_eq!(done.missing, vec!["out/report.md", "notes.md"]);
    assert_eq!(done.result.as_deref(), Some("all done, trust me"));
    assert_eq!(done.end(), Some(End::Incomplete));
    assert!(done.written.is_empty());
}

#[tokio::test]
async fn a_file_that_was_there_before_the_job_does_not_count() {
    let app = App::new();
    std::fs::write(app.folder().join("old.md"), "from yesterday").unwrap();
    tick().await;
    let o = app.agent(Script::new("script", vec![answer("done")])).await;
    let done = o
        .run("w", TaskSpec::new("update old.md").expect(["old.md"]))
        .await
        .unwrap();
    assert_eq!(done.end(), Some(End::Incomplete));
    assert_eq!(done.missing, vec!["old.md"]);
}

#[tokio::test]
async fn an_empty_file_does_not_count() {
    let app = App::new();
    let o = app
        .agent(Script::new(
            "script",
            vec![
                call("files.put", json!({ "path": "e.md", "text": "" })),
                answer("ok"),
            ],
        ))
        .await;
    let done = o
        .run("w", TaskSpec::new("write e.md").expect(["e.md"]))
        .await
        .unwrap();
    assert_eq!(done.end(), Some(End::Incomplete));
}

#[tokio::test]
async fn an_expected_path_outside_the_project_is_refused_when_the_job_is_admitted() {
    let app = App::new();
    let o = app.agent(Script::new("script", vec![])).await;
    let outside = tempfile::tempdir().unwrap();
    let mut bad: Vec<String> = vec![
        "../x.md".into(),
        "a/../../x.md".into(),
        "/etc/passwd".into(),
        "".into(),
        "**/../x".into(),
        "out/".into(),
        "out//a.md".into(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), app.folder().join("escape")).unwrap();
        bad.push("escape/out.md".into());
        bad.push("escape/*.md".into());
    }
    for pattern in bad {
        let e = o
            .submit("w", TaskSpec::new("x").expect([pattern.clone()]))
            .unwrap_err();
        assert!(
            e.to_string().contains("expected output refused"),
            "{pattern}: {e}"
        );
    }
    let many: Vec<String> = (0..40).map(|i| format!("f{i}.md")).collect();
    assert!(o.submit("w", TaskSpec::new("x").expect(many)).is_err());
    assert!(o.tasks().is_empty(), "nothing was admitted");
}

#[tokio::test]
async fn a_budget_stop_keeps_its_error_and_gains_what_is_missing() {
    let app = App::new();
    let o = app
        .agent(Script::new(
            "script",
            vec![put("a.md"), put("b.md"), answer("late")],
        ))
        .await;
    let done = o
        .run(
            "w",
            TaskSpec::new("write three files")
                .expect(["c.md"])
                .budget(Budget::default().model_calls(1)),
        )
        .await
        .unwrap();
    assert_eq!(done.state, TaskState::Failed);
    assert!(
        done.error
            .as_deref()
            .unwrap()
            .starts_with("budget exceeded: "),
        "{:?}",
        done.error
    );
    assert_eq!(done.missing, vec!["c.md"]);
    assert_eq!(done.stopped_early(), None, "a missing file is a failure");
    assert_eq!(done.end(), Some(End::Incomplete));
}

#[tokio::test]
async fn usage_says_whether_the_tokens_were_measured() {
    let app = App::new();
    let o = app.agent(Script::new("script", vec![answer("a")])).await;
    assert!(o.run("w", TaskSpec::new("x")).await.unwrap().usage.measured);
    let o = app.agent(Script::new("script", vec![estimated("a")])).await;
    let done = o.run("w", TaskSpec::new("x")).await.unwrap();
    assert!(!done.usage.measured);
    assert_eq!(done.usage.prompt_tokens, 100);
}

#[tokio::test]
async fn the_model_that_answered_is_the_one_of_the_chain_that_did() {
    let app = App::new();
    let chain = ark_model::Fallback::new(vec![
        Arc::new(Down("model-a")),
        Script::new("model-b", vec![answer("from b")]),
    ]);
    let o = app.agent(Arc::new(chain)).await;
    let done = o.run("w", TaskSpec::new("x")).await.unwrap();
    assert_eq!(done.state, TaskState::Done);
    assert_eq!(done.model, "m", "the model asked for");
    assert_eq!(done.used_model, "model-b", "the model that answered");
}

#[tokio::test]
async fn why_a_task_ended_is_null_while_it_runs_and_one_word_after() {
    let app = App::new();
    let gate = Arc::new(Notify::new());
    let o = app
        .agent(Script::gated(vec![answer("done")], gate.clone()))
        .await;
    let id = o.submit("w", TaskSpec::new("x")).unwrap();
    until("it runs", || {
        o.task(&id).is_some_and(|t| t.state == TaskState::Running)
    })
    .await;
    assert_eq!(o.task(&id).unwrap().end(), None);
    gate.notify_one();
    let done = o.wait(&id).await.unwrap();
    assert_eq!(done.end(), Some(End::Completed));
    assert_eq!(serde_json::to_value(End::RanOut).unwrap(), "ran_out");
    let cancelled = {
        let id = o.submit("w", TaskSpec::new("y")).unwrap();
        o.cancel_and_wait(&id).await.unwrap();
        o.task(&id).unwrap()
    };
    assert_eq!(cancelled.end(), Some(End::Cancelled));
    gate.notify_waiters();
}

#[tokio::test]
async fn a_run_missing_its_file_that_made_progress_continues_and_is_not_a_failure() {
    let app = App::new();
    let m = Script::new(
        "script",
        vec![
            put("draft.md"),
            answer("drafted"),
            put("out.md"),
            answer("finished"),
        ],
    );
    let o = app.agent(m).await;
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write out.md").expect(["out.md"]),
            When::every_minutes(60),
        )
        .unwrap();
    o.run_schedule_now(&s.id).await.unwrap();
    until("the continuation ends", || {
        let runs = o.schedule_runs(&s.id, 10);
        runs.len() == 2 && runs.iter().all(|r| r.state.is_final())
    })
    .await;
    let mut runs = o.schedule_runs(&s.id, 10);
    runs.sort_by_key(|r| r.created_ms);
    assert_eq!(runs[0].end(), Some(End::Incomplete));
    assert_eq!(runs[0].missing, vec!["out.md"]);
    assert_eq!(runs[1].end(), Some(End::Completed));
    assert_eq!(
        runs[1].previous_run.as_deref(),
        Some(runs[0].id.as_str()),
        "it carries on from the first"
    );
    let after = &o.schedules()[0];
    assert_eq!(after.failures(), 0);
    assert!(!after.paused());
}

#[tokio::test]
async fn a_run_stopped_by_the_daily_cap_with_a_file_missing_is_not_continued_and_does_not_count() {
    let app = App::new();
    let m = Script::new(
        "script",
        vec![put("draft.md"), put("more.md"), answer("finished")],
    );
    let o = app.agent_capped(m, 130).await;
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write out.md").expect(["out.md"]),
            When::every_minutes(60),
        )
        .unwrap();
    let id = o.run_schedule_now(&s.id).await.unwrap();
    let run = o.wait(&id).await.unwrap();
    assert_eq!(run.state, TaskState::Failed);
    assert!(
        run.error
            .as_deref()
            .is_some_and(|e| e.starts_with("Daily token limit reached")),
        "{:?}",
        run.error
    );
    assert_eq!(run.missing, vec!["out.md"]);
    assert!(
        run.tool_calls.iter().any(|c| c.ok == Some(true)),
        "it made progress before the cap, so a missing file alone would continue it"
    );
    assert_eq!(
        run.end(),
        Some(End::Failed),
        "the cap is the agent's, not an incomplete job"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(o.schedule_runs(&s.id, 10).len(), 1, "no continuation");
    let after = &o.schedules()[0];
    assert_eq!(after.failures(), 0, "not a failure of the schedule");
    assert!(!after.paused());
    assert_eq!(after.continuations(), 0);
}

#[tokio::test]
async fn a_run_that_stops_short_every_time_counts_when_its_third_continuation_stops() {
    let app = App::new();
    let replies = (0..8)
        .flat_map(|n| [put(&format!("draft{n}.md")), answer("drafted")])
        .collect();
    let o = app.agent(Script::new("script", replies)).await;
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write out.md").expect(["out.md"]),
            When::every_minutes(60),
        )
        .unwrap();
    o.run_schedule_now(&s.id).await.unwrap();
    until("the fourth run ends and counts", || {
        let runs = o.schedule_runs(&s.id, 10);
        runs.len() == 4
            && runs.iter().all(|r| r.state.is_final())
            && o.schedules()[0].failures() == 1
    })
    .await;
    let after = &o.schedules()[0];
    assert_eq!(after.continuations(), 3);
    assert!(
        after
            .partial()
            .is_some_and(|p| p.contains("not continued after 3 tries")),
        "{:?}",
        after.partial()
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(o.schedule_runs(&s.id, 10).len(), 4, "no fifth run");
}

#[tokio::test]
async fn a_run_that_stops_short_after_the_person_paused_the_schedule_is_not_counted() {
    let app = App::new();
    let gate = Arc::new(Notify::new());
    let m = Script::gated(vec![put("draft.md"), answer("drafted")], gate.clone());
    let o = app.agent(m).await;
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write out.md").expect(["out.md"]),
            When::every_minutes(60),
        )
        .unwrap();
    let id = o.run_schedule_now(&s.id).await.unwrap();
    o.pause_schedule(&s.id).unwrap();
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        gate.notify_one();
    }
    let run = o.wait(&id).await.unwrap();
    assert_eq!(run.end(), Some(End::Incomplete));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = &o.schedules()[0];
    assert_eq!(after.failures(), 0, "their choice, not a failure");
    assert!(after.paused());
    assert_eq!(o.schedule_runs(&s.id, 10).len(), 1, "not continued");
}

#[cfg(unix)]
#[tokio::test]
async fn a_continuation_that_cannot_start_counts_as_a_failure() {
    let app = App::new();
    let real = app.folder().join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, app.folder().join("link")).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let m = Script::new(
        "script",
        vec![
            call("files.relink", json!({ "to": elsewhere.path() })),
            answer("stopped"),
        ],
    );
    let o = app.agent(m).await;
    let w = o
        .add_work("user", "The report", WorkChange::default())
        .unwrap();
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write link/out.md")
                .expect(["link/out.md"])
                .item(&w.id),
            When::every_minutes(60),
        )
        .unwrap();
    o.run_schedule_now(&s.id).await.unwrap();
    // The run made progress, so it is to continue; the link now leaves the folder, so the
    // continuation is refused at admission.
    until("the failure is counted", || {
        o.schedules()[0].failures() == 1
    })
    .await;
    let after = &o.schedules()[0];
    assert!(
        after
            .partial()
            .is_some_and(|p| p.starts_with("could not continue")),
        "{:?}",
        after.partial()
    );
    assert_eq!(o.schedule_runs(&s.id, 10).len(), 1);
    until("its card says it did not finish", || {
        o.work_item(&w.id).unwrap().blocked.as_deref() == Some("It did not finish.")
    })
    .await;
}

#[tokio::test]
async fn the_card_of_a_run_that_goes_on_by_itself_carries_no_line() {
    let app = App::new();
    let m = Script::new("script", vec![put("a.md"), put("b.md"), answer("finished")]);
    let o = app.agent(m).await;
    let w = o
        .add_work("user", "The report", WorkChange::default())
        .unwrap();
    let mut events = o.subscribe();
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write it")
                .item(&w.id)
                .budget(Budget::default().model_calls(1)),
            When::every_minutes(60),
        )
        .unwrap();
    o.run_schedule_now(&s.id).await.unwrap();
    until("the continuation ends", || {
        o.work_item(&w.id).unwrap().state() == ark_orchestrate::WorkState::Done
    })
    .await;
    assert_eq!(o.schedule_runs(&s.id, 10).len(), 2);
    while let Ok(event) = events.try_recv() {
        if let EventKind::Work { item, .. } = event.kind {
            assert_eq!(item.blocked, None);
        }
    }
}

#[tokio::test]
async fn a_missing_file_with_no_progress_is_a_failure_not_a_continuation() {
    let app = App::new();
    let o = app
        .agent(Script::new("script", vec![answer("nothing done")]))
        .await;
    let s = o
        .schedule(
            "w",
            TaskSpec::new("write out.md").expect(["out.md"]),
            When::every_minutes(60),
        )
        .unwrap();
    o.run_schedule_now(&s.id).await.unwrap();
    until("the run ends", || o.schedules()[0].failures() == 1).await;
    assert_eq!(
        o.schedule_runs(&s.id, 10).len(),
        1,
        "nothing to carry on from"
    );
}

#[test]
fn a_task_stored_before_jobs_loads_and_reads_as_before() {
    let spec = TaskSpec::new("x");
    let record = serde_json::json!({
        "id": "t-1", "project": "p", "owner": "w", "objective": "x",
        "origin": { "by": "external" }, "state": "done", "created_ms": 1
    });
    let old: TaskRecord = serde_json::from_value(record).unwrap();
    assert!(old.expect.is_empty() && old.missing.is_empty() && old.written.is_empty());
    assert_eq!(old.used_model, "");
    assert_eq!(old.end(), Some(End::Completed));
    let stored = serde_json::to_value(&old).unwrap();
    for field in ["expect", "missing", "written", "used_model"] {
        assert!(stored.get(field).is_none(), "{field} is not written empty");
    }
    assert!(serde_json::to_value(&spec).unwrap().get("expect").is_none());
}

#[test]
fn the_written_list_has_no_repeats_and_stops_at_its_limit() {
    let mut written = Vec::new();
    let files: Vec<String> = (0..300).map(|n| format!("f{}.md", n % 250)).collect();
    ark_orchestrate::keep_written(&mut written, &files);
    ark_orchestrate::keep_written(&mut written, &["f0.md".to_string()]);
    assert_eq!(written.len(), 200);
    assert_eq!(written[0], "f0.md");
    assert_eq!(written.iter().filter(|f| *f == "f0.md").count(), 1);
}

fn minutes_and_tokens(minutes: Option<u64>, tokens: Option<u64>) -> ScheduleChange {
    ScheduleChange {
        budget: Some(ScheduleBudget {
            max_minutes: minutes,
            max_tokens: tokens,
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_schedules_limits_and_files_are_cut_checked_and_carried_into_each_run() {
    let app = App::new();
    let o = app
        .agent(Script::new("script", vec![answer("hi"), answer("hi")]))
        .await;
    let s = o
        .schedule("w", TaskSpec::new("write out.md"), When::every_minutes(60))
        .unwrap();
    let kept = o
        .change_schedule(
            &s.id,
            ScheduleChange {
                expect: Some(vec!["out.md".into()]),
                ..minutes_and_tokens(Some(999), Some(99_000_000_000))
            },
        )
        .unwrap();
    let budget = kept.task.budget.clone().unwrap();
    assert_eq!(budget.timeout_secs, Some(90 * 60), "cut to the ceiling");
    assert_eq!(budget.max_tokens, Some(4_000_000));
    assert_eq!(kept.task.expect, ["out.md"]);

    let kept = o
        .change_schedule(&s.id, minutes_and_tokens(Some(30), None))
        .unwrap();
    let budget = kept.task.budget.clone().unwrap();
    assert_eq!(budget.timeout_secs, Some(30 * 60));
    assert_eq!(
        budget.max_tokens,
        Some(4_000_000),
        "a field left out is kept"
    );

    let id = o.run_schedule_now(&s.id).await.unwrap();
    let run = o.wait(&id).await.unwrap();
    assert_eq!(run.budget.timeout_secs, Some(30 * 60), "the run has it");
    assert_eq!(run.expect, ["out.md"]);
    assert_eq!(
        run.end(),
        Some(End::Incomplete),
        "and its files are checked"
    );

    let before = o.schedule_record(&s.id).unwrap().version;
    for bad in [vec!["../x"], vec!["out/"], vec!["/etc/x"]] {
        let e = o
            .change_schedule(
                &s.id,
                ScheduleChange {
                    expect: Some(bad.iter().map(|p| p.to_string()).collect()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(
            e.to_string().contains("expected output refused"),
            "{bad:?}: {e}"
        );
    }
    assert_eq!(
        o.schedule_record(&s.id).unwrap().version,
        before,
        "nothing changed"
    );

    let cleared = o
        .change_schedule(
            &s.id,
            ScheduleChange {
                expect: Some(vec![]),
                ..minutes_and_tokens(Some(0), Some(0))
            },
        )
        .unwrap();
    assert_eq!(cleared.task.budget, None, "0 clears a limit");
    assert!(cleared.task.expect.is_empty());
}

#[tokio::test]
async fn a_schedule_made_with_limits_and_files_has_them_and_a_bad_path_makes_none() {
    let app = App::new();
    let o = app.agent(Script::new("script", vec![])).await;
    let made = o
        .schedule_with(
            "w",
            TaskSpec::new("write out.md"),
            When::every_minutes(60),
            ScheduleChange {
                expect: Some(vec!["out.md".into()]),
                ..minutes_and_tokens(Some(20), None)
            },
        )
        .unwrap();
    assert_eq!(made.task.budget.unwrap().timeout_secs, Some(20 * 60));
    assert_eq!(made.task.expect, ["out.md"]);
    let e = o
        .schedule_with(
            "w",
            TaskSpec::new("x"),
            When::every_minutes(60),
            ScheduleChange {
                expect: Some(vec!["a//b".into()]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(e.to_string().contains("expected output refused"), "{e}");
    assert_eq!(o.schedules().len(), 1, "the refused one was not made");
}

#[tokio::test]
async fn a_run_already_started_keeps_its_limit_when_the_schedules_limit_changes() {
    let app = App::new();
    let gate = Arc::new(Notify::new());
    let o = app
        .agent(Script::gated(
            vec![answer("one"), answer("two")],
            gate.clone(),
        ))
        .await;
    let s = o
        .schedule("w", TaskSpec::new("check"), When::every_minutes(60))
        .unwrap();
    o.change_schedule(&s.id, minutes_and_tokens(Some(45), None))
        .unwrap();
    let first = o.run_schedule_now(&s.id).await.unwrap();
    o.change_schedule(&s.id, minutes_and_tokens(Some(15), None))
        .unwrap();
    gate.notify_one();
    let run = o.wait(&first).await.unwrap();
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert_eq!(
        run.budget.timeout_secs,
        Some(45 * 60),
        "the run that had started keeps the limit it started with"
    );

    let next = o.run_schedule_now(&s.id).await.unwrap();
    gate.notify_one();
    let run = o.wait(&next).await.unwrap();
    assert_eq!(
        run.budget.timeout_secs,
        Some(15 * 60),
        "the next run has the new one"
    );
}

#[tokio::test]
async fn a_schedule_saved_before_limits_and_files_loads_and_runs_as_before() {
    let app = App::new();
    let o = app.agent(Script::new("script", vec![answer("hi")])).await;
    let s = o
        .schedule("w", TaskSpec::new("check"), When::every_minutes(60))
        .unwrap();
    let mut old = serde_json::to_value(&s).unwrap();
    let task = old["task"].as_object_mut().unwrap();
    task.remove("budget");
    task.remove("expect");
    app.ark
        .engine()
        .store
        .put_record("orch_schedule", &s.id, app.project.id.as_str(), &old)
        .unwrap();
    drop(o);

    let o = app.agent(Script::new("script", vec![answer("hi")])).await;
    let loaded = o.schedule_record(&s.id).expect("the old record loads");
    assert!(loaded.task.expect.is_empty());
    assert_eq!(loaded.task.budget, None);
    let id = o.run_schedule_now(&s.id).await.unwrap();
    let run = o.wait(&id).await.unwrap();
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert_eq!(run.end(), Some(End::Completed));
    assert_eq!(
        run.budget.timeout_secs,
        Some(UNATTENDED_MINUTES * 60),
        "it has the unattended default, as it did"
    );
}

#[tokio::test]
async fn a_schedule_made_with_no_files_is_made_as_before_and_one_with_a_bad_file_is_refused() {
    let app = App::new();
    let o = app.agent(Script::new("script", vec![])).await;
    let plain = o
        .schedule("w", TaskSpec::new("check"), When::every_minutes(60))
        .unwrap();
    assert!(plain.task.expect.is_empty(), "no files: nothing to admit");
    let e = o
        .schedule(
            "w",
            TaskSpec::new("check").expect(["../x"]),
            When::every_minutes(60),
        )
        .unwrap_err();
    assert!(
        e.to_string().contains("expected output refused"),
        "a caller that sets `expect` on its task is checked now, as a job is: {e}"
    );
}
