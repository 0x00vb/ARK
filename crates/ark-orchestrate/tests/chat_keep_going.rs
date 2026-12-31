//! A chat turn is nudged once on a one-line note and has 40 steps (ADR 0125). Scheduled work is
//! bounded by time, tokens, model calls, progress and loops, not by a step count (ADR 0154).
//! Scripted model.

use std::sync::{Arc, Mutex};

use ark_model::{Completion, Message, Provider, Role, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_runtime::session::Session;
use ark_sdk::prelude::*;
use serde_json::{json, Value};

const NOTE: &str = "Next I'm updating the packaging script.";
const FINAL: &str = "The Spanish downloads are built.";
const NUDGE: &str = "Your last reply was one short line";

fn reply(text: &str, name: &str, args: Value) -> Completion {
    let tool_calls = if name.is_empty() {
        vec![]
    } else {
        vec![ToolCall {
            id: format!("c-{}", args),
            name: name.into(),
            arguments: args,
        }]
    };
    Completion {
        content: text.into(),
        tool_calls,
        usage: Usage::measured(10, 5),
    }
}

/// "zzkeep": note, nudge, call, answer. "zzclose <tool>": a call with text, then a short line.
/// "zzloop": varied reads without end. "zzwork": 30 varied reads, then the answer. "zzshort": 2
/// reads, then the answer. "zzsame": the same read without end. "zzwait": 8 identical waits, then
/// the answer. "zzchange" and "zzgo on": a change, then reads without end. "zzsplit": a "zzwork"
/// part ("zzsplit same": a "zzsame" part), then the answer. Any other request is background work.
struct Model {
    seen: Mutex<Vec<usize>>,
    loops: Mutex<usize>,
    /// What each call of "zzchange", "zzgo on" and "zzsplit" was given: for a "zzsplit" call
    /// after its part, what the part came back with.
    briefs: Mutex<Vec<String>>,
    /// Called at the start of each model call.
    probe: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        if let Some(probe) = &*self.probe.lock().unwrap() {
            probe();
        }
        let said = messages
            .iter()
            .filter(|m| m.role == Role::User && m.tool_name.is_none())
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let results = messages.iter().filter(|m| m.tool_name.is_some()).count();
        let nudged = said.contains(NUDGE);
        self.seen.lock().unwrap().push(messages.len());
        if said.contains("zzsame") {
            if tools.is_empty() {
                return Ok(reply("where I got to", "", json!({})));
            }
            *self.loops.lock().unwrap() += 1;
            return Ok(reply("", "look.read", json!({ "path": "same" })));
        }
        for (word, limit, tool) in [
            ("zzwork", 30, "look.read"),
            ("zzshort", 2, "look.read"),
            ("zzwait", 8, "look.pause"),
        ] {
            if said.contains(word) {
                let mut n = self.loops.lock().unwrap();
                *n += 1;
                return Ok(if *n > limit || tools.is_empty() {
                    reply("work done", "", json!({}))
                } else {
                    reply("", tool, json!({ "path": format!("p{}", *n) }))
                });
            }
        }
        if said.contains("zzsplit") {
            let objective = if said.contains("zzsplit same") {
                "zzsame part"
            } else {
                "zzwork part"
            };
            let told = messages.iter().rev().find(|m| m.tool_name.is_some());
            let given = told.map_or(said, |m| m.content.clone());
            self.briefs.lock().unwrap().push(given);
            let part = json!({ "to": "ceo", "objective": objective, "context": "all of it" });
            return Ok(match results {
                0 => reply("", "agents.delegate", part),
                _ => reply("work done", "", json!({})),
            });
        }
        if said.contains("zzchange") || said.contains("zzgo on") {
            self.briefs.lock().unwrap().push(said);
            return Ok(match results {
                0 => reply("", "look.change", json!({ "path": "report" })),
                _ => reply("", "look.read", json!({ "path": format!("p{results}") })),
            });
        }
        if said.contains("zzloop") {
            if tools.is_empty() {
                return Ok(reply("where I got to", "", json!({})));
            }
            let mut n = self.loops.lock().unwrap();
            *n += 1;
            return Ok(reply(
                "",
                "look.read",
                json!({ "path": format!("p{}", *n) }),
            ));
        }
        if said.contains("zzkeep") {
            return Ok(match (results, nudged) {
                (0, _) => reply("Reading the file.", "look.read", json!({"path": "a"})),
                (_, false) => reply(NOTE, "", json!({})),
                (1, true) => reply("", "look.read", json!({"path": "b"})),
                _ => reply(FINAL, "", json!({})),
            });
        }
        if let Some(tool) = said
            .split_once("zzclose ")
            .map(|(_, t)| t.split_whitespace().next().unwrap_or(""))
        {
            let args = match tool {
                "role.set" => json!({"instructions": "Be brief."}),
                "work.later" => json!({"brief": "look into it"}),
                "groups.set" => json!({"name": "Ops", "members": [{"name": "ops", "role": "Ops"}]}),
                "agents.schedule" => json!({"objective": "check", "at": "09:00"}),
                _ => json!({"schedule": "s-none"}),
            };
            return Ok(if results == 0 {
                reply("Setting it.", tool, args)
            } else {
                reply("I will.", "", json!({}))
            });
        }
        Ok(reply("background done", "", json!({})))
    }
    fn describe(&self) -> String {
        "m".into()
    }
}

struct Look;

static CHANGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[async_trait::async_trait]
impl Adapter for Look {
    fn name(&self) -> &str {
        "look"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new("look.read", "read", RiskTier::Read),
            ActionDescriptor::new("look.change", "change", RiskTier::Mutate),
            ActionDescriptor::new("look.pause", "wait a moment", RiskTier::Read).waits(),
        ]
    }
    async fn run(&self, action: &str, _: Value, _: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        if action == "look.change" {
            CHANGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(ActionOutput::json(json!({ "text": "x" })))
    }
}

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
    m: Arc<Model>,
}

async fn world() -> World {
    world_with(None).await
}

async fn world_with(daily_tokens: Option<u64>) -> World {
    let m = Arc::new(Model {
        seen: Mutex::new(vec![]),
        loops: Mutex::new(0),
        briefs: Mutex::new(vec![]),
        probe: Mutex::new(None),
    });
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .tool(Arc::new(Look))
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let mm = m.clone();
    let mut builder = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| b.provider("m", mm as Arc<dyn Provider>));
    if let Some(n) = daily_tokens {
        builder = builder.unattended_tokens_per_day(n);
    }
    let o = builder.build().unwrap();
    o.spawn(AgentSpec::new("ceo").model("m")).await.unwrap();
    World {
        _dir: dir,
        ark,
        o,
        m,
    }
}

fn said(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.person = true;
    t
}

fn stored(w: &World, chat: &str) -> Vec<String> {
    Session::open(w.ark.engine(), chat)
        .unwrap()
        .unwrap()
        .transcript_page(w.ark.engine(), None, 10)
        .unwrap()
        .into_iter()
        .map(|t| t.answer)
        .collect()
}

#[tokio::test]
async fn a_chat_turn_and_a_group_turn_that_end_on_a_note_are_nudged_and_store_one_answer() {
    for group in [false, true] {
        let w = world().await;
        let chat = w.o.start_thread("ceo").unwrap();
        let mut spec = if group {
            let mut t = TaskSpec::new("zzkeep");
            t.group_turn = true;
            t
        } else {
            said("zzkeep")
        };
        spec = spec.thread(&chat);
        w.o.run("ceo", spec).await.unwrap();
        assert_eq!(
            w.m.seen.lock().unwrap().len(),
            5,
            "group={group}: note, nudge, call, a one-line answer sent back too (ADR 0127), answer"
        );
        assert_eq!(stored(&w, &chat), vec![FINAL.to_string()], "group={group}");
    }
}

#[tokio::test]
async fn the_tools_that_ask_for_a_short_closing_line_are_not_nudged() {
    for tool in [
        "role.set",
        "work.later",
        "groups.set",
        "agents.schedule",
        "agents.unschedule",
    ] {
        let w = world().await;
        let chat = w.o.start_thread("ceo").unwrap();
        let before = w.m.seen.lock().unwrap().len();
        w.o.run("ceo", said(&format!("zzclose {tool}")).thread(&chat))
            .await
            .unwrap();
        let answers = stored(&w, &chat);
        assert_eq!(
            answers,
            vec!["I will.".to_string()],
            "{tool}: {:?}",
            w.m.seen.lock().unwrap().len() - before
        );
    }
}

#[tokio::test]
async fn chat_and_started_work_go_past_40_steps_and_an_explicit_limit_wins() {
    let w = world().await;
    let chat = w.o.start_thread("ceo").unwrap();
    w.o.run("ceo", said("zzloop chat").thread(&chat))
        .await
        .unwrap();
    assert_eq!(
        *w.m.loops.lock().unwrap(),
        ark_runtime::DEFAULT_STEPS,
        "the person's chat turn"
    );
    *w.m.loops.lock().unwrap() = 0;
    w.o.run("ceo", TaskSpec::new("zzloop started"))
        .await
        .unwrap();
    assert_eq!(
        *w.m.loops.lock().unwrap(),
        ark_runtime::DEFAULT_STEPS,
        "started work"
    );
    *w.m.loops.lock().unwrap() = 0;
    w.o.run(
        "ceo",
        TaskSpec::new("zzloop capped").budget(Budget::default().steps(5)),
    )
    .await
    .unwrap();
    assert_eq!(*w.m.loops.lock().unwrap(), 5, "an explicit limit wins");
}

async fn scheduled(w: &World, agent: &str, spec: TaskSpec) -> (String, TaskRecord) {
    let s = w.o.schedule(agent, spec, When::every_minutes(10)).unwrap();
    let id = w.o.tick_schedules(s.next_ms().unwrap()).await.remove(0);
    (s.id, w.o.wait(&id).await.unwrap())
}

async fn runs_of(w: &World, schedule: &str, n: usize) -> Vec<TaskRecord> {
    for _ in 0..400 {
        let runs = w.o.schedule_runs(schedule, 20);
        if runs.len() >= n && runs.iter().all(|r| r.state.is_final()) {
            return runs;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the schedule did not reach {n} finished runs");
}

#[tokio::test]
async fn scheduled_work_runs_past_16_steps_with_the_unattended_budget() {
    let w = world().await;
    let (_, run) = scheduled(&w, "ceo", TaskSpec::new("zzwork scheduled")).await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert_eq!(run.result.as_deref(), Some("work done"));
    assert_eq!(
        *w.m.loops.lock().unwrap(),
        31,
        "30 steps of work, then the answer"
    );
    assert!(!run.ran_out);
    assert_eq!(run.budget, Budget::unattended());
    assert_eq!(run.budget.max_steps, Some(ark_runtime::DEFAULT_STEPS));
    assert_eq!(run.budget.max_tokens, Some(4_000_000));
    assert_eq!(run.budget.max_model_calls, Some(250));
    assert_eq!(run.budget.timeout_secs, Some(90 * 60));
}

#[tokio::test]
async fn a_tasks_budget_beats_its_agents_and_the_agents_beats_the_defaults() {
    let w = world().await;
    let mut spec = AgentSpec::new("ops").model("m");
    spec = spec.budget(Budget::default().steps(7).timeout_secs(60));
    w.o.spawn(spec).await.unwrap();
    let (_, run) = scheduled(&w, "ops", TaskSpec::new("zzloop agent")).await;
    assert_eq!(run.usage.steps, 7, "the agent's step limit");
    assert_eq!(run.budget.max_steps, Some(7));
    assert_eq!(run.budget.timeout_secs, Some(60));
    assert_eq!(
        run.budget.max_tokens,
        Some(4_000_000),
        "the default fills the rest"
    );
    let (_, run) = scheduled(
        &w,
        "ops",
        TaskSpec::new("zzloop task").budget(Budget::default().steps(5)),
    )
    .await;
    assert_eq!(run.usage.steps, 5, "the task's step limit");
    assert_eq!(run.budget.max_steps, Some(5));
    assert_eq!(run.budget.timeout_secs, Some(60));
}

#[tokio::test]
async fn the_same_call_again_and_again_ends_a_scheduled_run_with_a_reason() {
    let w = world().await;
    *w.m.loops.lock().unwrap() = 0;
    let (_, run) = scheduled(&w, "ceo", TaskSpec::new("zzsame scheduled")).await;
    assert_eq!(*w.m.loops.lock().unwrap(), 3, "a scheduled run");
    assert!(run.looped);
    assert_eq!(run.result.as_deref(), Some("where I got to"));
    let events: Vec<_> = w.o.task_trace(&run.id).unwrap();
    assert!(
        events
            .iter()
            .any(|e| format!("{e:?}").contains("the same call to look.read 3 times")),
        "the trace says why: {events:?}"
    );
}

#[tokio::test]
async fn waiting_steps_are_not_a_stall() {
    let w = world().await;
    let run =
        w.o.run("ceo", TaskSpec::new("zzwait started"))
            .await
            .unwrap();
    assert_eq!(run.result.as_deref(), Some("work done"));
    assert_eq!(*w.m.loops.lock().unwrap(), 9, "8 waits, then the answer");
    assert!(!run.ran_out && !run.looped);
}

#[tokio::test]
async fn a_run_that_stops_on_its_limit_continues_up_to_three_times() {
    let w = world().await;
    let (sid, first) = scheduled(
        &w,
        "ceo",
        TaskSpec::new("zzloop scheduled").budget(Budget::default().steps(4)),
    )
    .await;
    assert!(first.ran_out, "the step limit ended it before an answer");
    assert_eq!(first.state, TaskState::Done);
    let runs = runs_of(&w, &sid, 4).await;
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let runs_after = w.o.schedule_runs(&sid, 20);
    assert_eq!(runs.len(), 4, "the run and 3 continuations");
    assert_eq!(runs_after.len(), 4, "then it stops");
    let mut ordered = runs_after;
    ordered.sort_by_key(|r| r.created_ms);
    assert_eq!(ordered[0].previous_run, None);
    for pair in ordered.windows(2) {
        assert_eq!(pair[1].previous_run.as_deref(), Some(pair[0].id.as_str()));
    }
    assert!(
        ordered[1].context.contains("continues the one"),
        "{}",
        ordered[1].context
    );
    let schedule = w.o.schedules().remove(0);
    assert!(
        schedule
            .partial()
            .is_some_and(|p| p.contains("not continued")),
        "{:?}",
        schedule.partial()
    );
    assert_eq!(schedule.continuations(), 3);
    assert_eq!(schedule.failures(), 0, "a partial run is not a failure");
    assert!(!schedule.paused());
}

#[tokio::test]
async fn a_run_that_made_no_progress_is_not_continued() {
    let w = world().await;
    let (sid, first) = scheduled(
        &w,
        "ceo",
        TaskSpec::new("zzsame scheduled").budget(Budget::default().steps(4)),
    )
    .await;
    assert!(first.looped);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        w.o.schedule_runs(&sid, 20).len(),
        1,
        "a loop is not carried on"
    );
}

#[tokio::test]
async fn a_run_that_crosses_the_daily_cap_stops_there_and_is_not_continued() {
    let w = world_with(Some(100)).await;
    let (sid, run) = scheduled(&w, "ceo", TaskSpec::new("zzwork scheduled")).await;
    assert_eq!(run.state, TaskState::Failed);
    assert!(
        run.error
            .as_deref()
            .is_some_and(|e| e.starts_with("Daily token limit reached")),
        "{:?}",
        run.error
    );
    let calls = *w.m.loops.lock().unwrap();
    assert!(
        (7..=9).contains(&calls),
        "stopped after {calls} model calls"
    );
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(w.o.schedule_runs(&sid, 20).len(), 1, "no continuation");
    let schedule = w.o.schedules().remove(0);
    assert_eq!(schedule.failures(), 0, "not a failure of the schedule");
}

#[tokio::test]
async fn a_part_that_crosses_the_daily_cap_ends_the_run_it_was_split_from() {
    let w = world_with(Some(100)).await;
    let (_, run) = scheduled(&w, "ceo", TaskSpec::new("zzsplit scheduled")).await;
    assert!(
        run.error
            .as_deref()
            .is_some_and(|e| e.starts_with("Daily token limit reached")),
        "{:?}",
        run.error
    );
    assert_eq!(
        w.m.briefs.lock().unwrap().len(),
        1,
        "the run asks the model nothing more"
    );
}

#[tokio::test]
async fn a_part_does_not_start_once_the_daily_cap_is_reached_and_its_run_hears_why() {
    // The run's first call spends the whole day, without crossing it.
    let w = world_with(Some(15)).await;
    let (_, run) = scheduled(&w, "ceo", TaskSpec::new("zzsplit scheduled")).await;
    let part = w.o.wait(&run.children[0]).await.unwrap();
    assert_eq!(*w.m.loops.lock().unwrap(), 0, "the part asked the model");
    assert_eq!(part.state, TaskState::Failed);
    assert!(
        part.error
            .as_deref()
            .is_some_and(|e| e.starts_with("Daily token limit reached")),
        "{:?}",
        part.error
    );
    let told = w.m.briefs.lock().unwrap().last().cloned().unwrap();
    assert!(told.contains(&part.error.unwrap()), "{told}");
}

#[tokio::test]
async fn a_part_of_a_scheduled_run_is_watched_for_loops_within_what_the_run_has_left() {
    let w = world().await;
    let (_, run) = scheduled(&w, "ceo", TaskSpec::new("zzsplit same")).await;
    let part = w.o.wait(&run.children[0]).await.unwrap();
    assert_eq!(*w.m.loops.lock().unwrap(), 3, "as a scheduled run");
    assert!(part.looped);
    // No more than the run had left after the call that split it.
    let left = Budget::unattended();
    assert_eq!(part.budget.max_tokens, left.max_tokens.map(|n| n - 15));
    assert_eq!(
        part.budget.max_model_calls,
        left.max_model_calls.map(|n| n - 1)
    );
}

#[tokio::test]
async fn a_part_of_a_persons_task_is_not_ended_by_the_loop_check() {
    let w = world().await;
    let chat = w.o.start_thread("ceo").unwrap();
    let run =
        w.o.run("ceo", said("zzsplit same").thread(&chat))
            .await
            .unwrap();
    let part = w.o.wait(&run.children[0]).await.unwrap();
    assert_eq!(*w.m.loops.lock().unwrap(), 6);
    assert!(!part.looped);
}

#[tokio::test]
async fn the_days_tokens_are_stored_while_the_run_goes() {
    let w = world().await;
    let store = w.ark.engine().store.clone();
    let project = store
        .list_projects()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "team")
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (probe_store, probe_seen) = (store, seen.clone());
    *w.m.probe.lock().unwrap() = Some(Box::new(move || {
        let spent = probe_store
            .get_record("orch_agent", &format!("{}/ceo", project.id))
            .unwrap()
            .and_then(|v| v["unattended_tokens"].as_u64())
            .unwrap_or(0);
        probe_seen.lock().unwrap().push(spent);
    }));
    let (_, run) = scheduled(&w, "ceo", TaskSpec::new("zzshort scheduled")).await;
    assert_eq!(run.state, TaskState::Done, "{:?}", run.error);
    assert_eq!(
        *seen.lock().unwrap(),
        [0, 15, 30],
        "a crash before the run ends loses nothing already spent"
    );
}

#[tokio::test]
async fn the_daily_token_cap_stops_the_agents_next_scheduled_run() {
    let w = world_with(Some(45)).await;
    let (sid, first) = scheduled(&w, "ceo", TaskSpec::new("zzshort scheduled")).await;
    assert_eq!(first.state, TaskState::Done, "{:?}", first.error);
    *w.m.loops.lock().unwrap() = 0;
    let id = w.o.run_schedule_now(&sid).await.unwrap();
    let second = w.o.wait(&id).await.unwrap();
    assert_eq!(second.state, TaskState::Failed);
    assert!(
        second
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with("Daily token limit reached")),
        "{:?}",
        second.error
    );
    assert_eq!(*w.m.loops.lock().unwrap(), 0, "the model was not called");
    let schedule = w.o.schedules().remove(0);
    assert_eq!(schedule.failures(), 0, "not a failure of the schedule");
    assert!(!schedule.paused());
    let chat =
        w.o.run("ceo", TaskSpec::new("zzshort started"))
            .await
            .unwrap();
    assert_eq!(
        chat.state,
        TaskState::Done,
        "work that is not scheduled is not capped"
    );
}

#[tokio::test]
async fn a_schedule_saved_before_continuations_loads() {
    let w = world().await;
    let s =
        w.o.schedule("ceo", TaskSpec::new("check"), When::every_minutes(10))
            .unwrap();
    let mut old = serde_json::to_value(&s).unwrap();
    for key in ["continuations", "continue_next", "partial"] {
        old.as_object_mut().unwrap().remove(key);
    }
    let loaded: ScheduleRecord = serde_json::from_value(old).unwrap();
    assert_eq!(loaded.continuations(), 0);
    assert!(!loaded.continue_next());
    assert_eq!(loaded.partial(), None);
    assert_eq!(loaded.id, s.id);
}

#[tokio::test]
async fn a_chat_turn_that_stopped_early_goes_on_from_what_it_did() {
    let w = world().await;
    w.o.spawn(AgentSpec::new("maker").model("m").allow_mutate(true))
        .await
        .unwrap();
    let chat = w.o.start_thread("maker").unwrap();
    let turn = |text: &str| {
        said(text)
            .thread(&chat)
            .budget(Budget::default().model_calls(2))
    };
    let first = w.o.run("maker", turn("zzchange the report")).await.unwrap();
    assert!(first.stopped_early().is_some(), "{:?}", first.error);
    assert_eq!(CHANGES.load(std::sync::atomic::Ordering::SeqCst), 1);
    w.m.briefs.lock().unwrap().clear();

    w.o.run("maker", turn("zzgo on")).await.unwrap();
    let given = w.m.briefs.lock().unwrap()[0].clone();
    assert!(given.contains("zzchange the report"), "{given}");
    assert!(
        given.contains("already done: look.change"),
        "it knows what it did: {given}"
    );
    assert_eq!(
        CHANGES.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the same call is still allowed: it may be the tests again"
    );
}
