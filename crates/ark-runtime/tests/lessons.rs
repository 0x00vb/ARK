use ark_core::{Lesson, LessonScope, MemorySource, MemoryState, ProjectId, SessionId};
use ark_model::{estimate_tokens, Completion, MockProvider, ToolCall, Usage};
use ark_runtime::{learn, memory, AgentProfile, Engine, Harness, ModelRouter};
use ark_tools::Registry;
use serde_json::json;
use std::sync::Arc;

fn open() -> (tempfile::TempDir, Engine, ProjectId, SessionId) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with(dir.path(), Registry::new()).unwrap();
    let project = engine.create_project("one", "").unwrap().id;
    let session = SessionId::new();
    engine
        .store
        .create_session(session.as_str(), &project, &json!({}))
        .unwrap();
    (dir, engine, project, session)
}

fn learn_it(
    engine: &Engine,
    project: &ProjectId,
    scope: LessonScope,
    topic: &str,
    when: &str,
    body: &str,
) -> ark_core::ProjectMemory {
    engine
        .store
        .record_lesson(
            project,
            "scribe",
            &format!("{}{topic}", memory::LESSON),
            body,
            Lesson {
                scope,
                when: when.into(),
                evidence: vec![],
                missed: 0,
            },
        )
        .unwrap()
}

fn done(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::default(),
    }
}

fn harness(model: Arc<MockProvider>) -> Harness {
    Harness::new(ModelRouter::single(model))
        .planner(false)
        .critic(false)
}

#[test]
fn a_lesson_is_chosen_without_a_model_by_its_words_or_always_and_placed_in_the_memory_section() {
    let (_dir, engine, p, s) = open();
    memory::keep_person_said(
        &engine.store,
        &p,
        None,
        &s,
        "My manager is Rosa Vidal.",
        true,
    )
    .unwrap();
    engine
        .store
        .record_memory(
            &p,
            "report",
            "Use a table for the report.",
            MemorySource::Person { session: s.clone() },
            None,
        )
        .unwrap();
    learn_it(
        &engine,
        &p,
        LessonScope::Person,
        "dates",
        "writing a date",
        "Write dates as YYYY-MM-DD.",
    );
    learn_it(
        &engine,
        &p,
        LessonScope::Person,
        "short",
        "always",
        "Keep answers short.",
    );
    learn_it(
        &engine,
        &p,
        LessonScope::Person,
        "stars",
        "stargazing",
        "Name the constellation.",
    );
    let task = "write the report and put the date on it";
    let lessons = memory::lessons(&engine.store, &p, None, Some("scribe"), task).unwrap();
    assert_eq!(lessons.len(), 2, "{lessons:?}");
    let section = memory::recall(&engine.store, &p, &lessons, task, 6000)
        .unwrap()
        .unwrap();
    assert!(section.contains("Write dates as YYYY-MM-DD."), "{section}");
    assert!(section.contains("- writing a date: "), "{section}");
    assert!(section.contains("- Keep answers short."), "{section}");
    assert!(!section.contains("constellation"), "{section}");
    let at = |needle: &str| section.find(needle).unwrap();
    assert!(
        at("Rosa Vidal") < at("What you learned") && at("What you learned") < at("\"citation\""),
        "what the person said, then lessons, then corrections:\n{section}"
    );
    let none = memory::lessons(
        &engine.store,
        &p,
        None,
        Some("scribe"),
        "unrelated astronomy",
    )
    .unwrap();
    assert_eq!(none.len(), 1, "only the one that applies always");
}

#[test]
fn lessons_stop_at_400_tokens_and_a_stale_one_is_not_loaded() {
    let (_dir, engine, p, _) = open();
    for n in 0..20 {
        learn_it(
            &engine,
            &p,
            LessonScope::Agent,
            &format!("l{n}"),
            "always",
            &"Keep the same careful style in every file you touch. ".repeat(4),
        );
    }
    let lessons = memory::lessons(&engine.store, &p, None, Some("scribe"), "anything").unwrap();
    assert!(
        !lessons.is_empty() && lessons.len() < 20,
        "{}",
        lessons.len()
    );
    let tokens = estimate_tokens(&lessons.concat());
    assert!(tokens <= memory::LESSON_TOKENS, "{tokens}");
    let section = memory::recall(&engine.store, &p, &lessons, "anything", 64_000)
        .unwrap()
        .unwrap();
    assert!(estimate_tokens(&section) <= 1000);

    let (_dir, engine, p, _) = open();
    let old = learn_it(&engine, &p, LessonScope::Agent, "old", "always", "Old way.");
    let mut record = engine
        .store
        .get_record("project_memory", old.id.as_str())
        .unwrap()
        .unwrap();
    record["updated_at"] = json!("2020-01-01T00:00:00Z");
    engine
        .store
        .put_record("project_memory", old.id.as_str(), p.as_str(), &record)
        .unwrap();
    assert!(
        memory::lessons(&engine.store, &p, None, Some("scribe"), "anything")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_agent_reads_the_lessons_of_its_group_and_a_lesson_never_makes_a_tool_offer() {
    let (_dir, engine, own, _) = open();
    let group = engine.create_project("group", "").unwrap().id;
    learn_it(
        &engine,
        &group,
        LessonScope::Project,
        "tone",
        "always",
        "Be formal.",
    );
    learn_it(
        &engine,
        &own,
        LessonScope::Agent,
        "own",
        "always",
        "Use bullets.",
    );
    let task = "anything";
    assert_eq!(
        memory::lessons(&engine.store, &own, None, Some("scribe"), task)
            .unwrap()
            .len(),
        1
    );
    let both = memory::lessons(&engine.store, &own, Some(&group), Some("scribe"), task).unwrap();
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(
        !memory::offered(&engine.store, &own, task).unwrap(),
        "a lesson is not a correction to suggest against"
    );
}

#[test]
fn a_newer_sentence_on_a_lessons_subject_retires_the_lesson_and_the_persons_words_win() {
    let (_dir, engine, own, s) = open();
    let group = engine.create_project("group", "").unwrap().id;
    let lesson = learn_it(
        &engine,
        &group,
        LessonScope::Person,
        "manager",
        "always",
        "Copy the manager on every report.",
    );
    let unrelated = learn_it(
        &engine,
        &group,
        LessonScope::Person,
        "dates",
        "always",
        "Use ISO dates.",
    );
    memory::keep_person_said(
        &engine.store,
        &own,
        Some(&group),
        &s,
        "My manager is Ana Ruiz now.",
        true,
    )
    .unwrap();
    assert_eq!(
        engine
            .store
            .project_memory(&group, lesson.id.as_str())
            .unwrap()
            .state,
        MemoryState::Rejected
    );
    assert_eq!(
        engine
            .store
            .project_memory(&group, unrelated.id.as_str())
            .unwrap()
            .state,
        MemoryState::Active
    );
}

#[test]
fn forget_that_forgets_the_newest_sentence_else_the_newest_lesson_and_what_a_lesson_rested_on() {
    let (_dir, engine, p, s) = open();
    let signal = |task: &str| {
        learn::record(
            &engine.store,
            &p,
            learn::Signal::Stopped { task: task.into() },
        )
        .unwrap();
        learn::signals(&engine.store, &p)
            .unwrap()
            .into_iter()
            .find(|x| matches!(&x.signal, learn::Signal::Stopped { task: t } if t == task))
            .unwrap()
            .id
    };
    let (e1, e2) = (signal("t-1"), signal("t-2"));
    let lesson = engine
        .store
        .record_lesson(
            &p,
            "scribe",
            "lesson-dates",
            "Write dates as YYYY-MM-DD.",
            Lesson {
                scope: LessonScope::Agent,
                when: "writing a date".into(),
                evidence: vec![e1.clone(), e2.clone()],
                missed: 0,
            },
        )
        .unwrap();
    memory::keep_person_said(
        &engine.store,
        &p,
        None,
        &s,
        "I prefer reports in Spanish, thanks.",
        true,
    )
    .unwrap();
    let forget = |text: &str| {
        memory::forget_that(&engine.store, &p, None, Some("scribe"), &s, text).unwrap()
    };
    assert!(forget("Forget that.")
        .unwrap()
        .contains("reports in Spanish"));
    assert_eq!(
        engine
            .store
            .project_memory(&p, lesson.id.as_str())
            .unwrap()
            .state,
        MemoryState::Active,
        "the sentence went first"
    );
    assert_eq!(
        forget("Forget the weather.").as_deref(),
        Some("Nothing kept matches \"weather\".")
    );
    let line = forget("Forget that.").unwrap();
    assert!(line.starts_with("Forgot the lesson"), "{line}");
    let gone = engine.store.project_memory(&p, lesson.id.as_str()).unwrap();
    assert_eq!(gone.state, MemoryState::Forgotten);
    let left: Vec<String> = learn::signals(&engine.store, &p)
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    assert!(
        !left.contains(&e1) && !left.contains(&e2),
        "its evidence is not used again"
    );

    let again = learn_it(
        &engine,
        &p,
        LessonScope::Agent,
        "dates",
        "writing a date",
        "Write dates as YYYY-MM-DD.",
    );
    memory::keep_person_said(
        &engine.store,
        &p,
        None,
        &s,
        "I prefer tea in the morning.",
        true,
    )
    .unwrap();
    let both = forget("Please forget the dates and the tea.").unwrap();
    assert!(
        both.contains("Forgot \"I prefer tea") && both.contains("Forgot the lesson"),
        "{both}"
    );
    assert_eq!(
        engine
            .store
            .project_memory(&p, again.id.as_str())
            .unwrap()
            .state,
        MemoryState::Forgotten
    );
}

fn step_then_done(wrote: impl Fn() + Send + Sync + 'static) -> Arc<MockProvider> {
    let first = std::sync::atomic::AtomicBool::new(true);
    Arc::new(MockProvider::new("m", vec![]).with_fallback(move |_| {
        if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
            wrote();
            Completion {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "search_evidence".into(),
                    arguments: json!({"query":"report"}),
                }],
                usage: Usage::default(),
            }
        } else {
            done("Done.")
        }
    }))
}

#[tokio::test]
async fn lessons_stay_fixed_within_a_run() {
    let (_dir, engine, p, s) = open();
    learn_it(
        &engine,
        &p,
        LessonScope::Person,
        "first",
        "always",
        "FIRST_LESSON.",
    );
    let (store, project) = (engine.store.clone(), p.clone());
    let session = s.clone();
    let model = step_then_done(move || {
        store
            .record_memory(
                &project,
                "report",
                "CORRECTION_ADDED for the report.",
                MemorySource::Person {
                    session: session.clone(),
                },
                None,
            )
            .unwrap();
        store
            .record_lesson(
                &project,
                "scribe",
                "lesson-second",
                "SECOND_LESSON.",
                Lesson {
                    scope: LessonScope::Person,
                    when: "always".into(),
                    evidence: vec![],
                    missed: 0,
                },
            )
            .unwrap();
    });
    harness(model.clone())
        .ask(
            &engine,
            &AgentProfile::default(),
            &p,
            "write the report",
            |_| {},
        )
        .await
        .unwrap();
    let requests = model.recorded();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].messages[0].content.contains("FIRST_LESSON."));
    let second = &requests[1].messages[0].content;
    assert!(
        second.contains("CORRECTION_ADDED"),
        "the first message was refreshed at step 2: {second}"
    );
    assert!(second.contains("FIRST_LESSON."));
    assert!(
        !second.contains("SECOND_LESSON."),
        "a lesson waits for the next run"
    );

    let next = Arc::new(MockProvider::new("m", vec![done("Done.")]));
    harness(next.clone())
        .ask(
            &engine,
            &AgentProfile::default(),
            &p,
            "write the report",
            |_| {},
        )
        .await
        .unwrap();
    assert!(
        next.recorded()[0].messages[0]
            .content
            .contains("SECOND_LESSON."),
        "the next run has it"
    );
}

#[tokio::test]
async fn lessons_do_not_change_the_system_prompt() {
    let run = |with_lesson: bool| async move {
        let (_dir, engine, p, _) = open();
        if with_lesson {
            learn_it(
                &engine,
                &p,
                LessonScope::Person,
                "style",
                "always",
                "LEARNED_STYLE.",
            );
        }
        let model = Arc::new(MockProvider::new("m", vec![done("Done.")]));
        harness(model.clone())
            .ask(
                &engine,
                &AgentProfile::default(),
                &p,
                "write the report",
                |_| {},
            )
            .await
            .unwrap();
        model.recorded().remove(0)
    };
    let (with, without) = (run(true).await, run(false).await);
    assert_eq!(
        with.system, without.system,
        "the cached prefix is the same bytes"
    );
    assert!(!with.system.contains("LEARNED_STYLE."));
    assert!(with.messages[0].content.contains("LEARNED_STYLE."));
    assert!(!without.messages[0].content.contains("LEARNED_STYLE."));
    assert_eq!(with.tools.len(), without.tools.len());
}

#[tokio::test]
async fn what_the_person_asked_to_forget_is_told_after_the_memory_section() {
    let (_dir, engine, p, s) = open();
    memory::keep_person_said(
        &engine.store,
        &p,
        None,
        &s,
        "I prefer reports in Spanish, thanks.",
        true,
    )
    .unwrap();
    let model = Arc::new(MockProvider::new("m", vec![done("Done.")]));
    harness(model.clone())
        .forgot(Some("Forgot \"a thing\".".into()))
        .ask(
            &engine,
            &AgentProfile::default(),
            &p,
            "write the report",
            |_| {},
        )
        .await
        .unwrap();
    let first = &model.recorded()[0].messages[0].content;
    let at = |needle: &str| {
        first
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} in {first}"))
    };
    assert!(at("== PROJECT MEMORY ==") < at("== FORGOTTEN =="));
    assert!(first.contains("Tell them plainly: Forgot \"a thing\"."));
    assert!(at("== FORGOTTEN ==") < at("write the report"));
}

#[test]
fn an_agents_own_lesson_is_read_and_forgotten_only_by_that_agent_and_another_project_is_not_read() {
    let (_dir, engine, own, s) = open();
    let group = engine.create_project("group", "").unwrap().id;
    let elsewhere = engine.create_project("elsewhere", "").unwrap().id;
    learn_it(
        &engine,
        &group,
        LessonScope::Agent,
        "mine",
        "always",
        "Use bullets.",
    );
    learn_it(
        &engine,
        &group,
        LessonScope::Project,
        "tone",
        "always",
        "Be formal.",
    );
    learn_it(
        &engine,
        &elsewhere,
        LessonScope::Project,
        "far",
        "always",
        "Say hello.",
    );
    let task = "anything";
    let read = |agent: Option<&str>| {
        memory::lessons(&engine.store, &own, Some(&group), agent, task)
            .unwrap()
            .concat()
    };
    let scribe = read(Some("scribe"));
    assert!(
        scribe.contains("Use bullets.") && scribe.contains("Be formal."),
        "{scribe}"
    );
    let other = read(Some("other"));
    assert!(
        !other.contains("Use bullets.") && other.contains("Be formal."),
        "{other}"
    );
    let plain = read(None);
    assert!(!plain.contains("Use bullets."), "{plain}");
    assert!(!scribe.contains("Say hello.") && !other.contains("Say hello."));

    let said = memory::forget_that(
        &engine.store,
        &own,
        Some(&group),
        Some("other"),
        &s,
        "Forget the bullets.",
    )
    .unwrap()
    .unwrap();
    assert!(said.starts_with("Nothing kept matches"), "{said}");
    assert!(
        read(Some("scribe")).contains("Use bullets."),
        "another agent forgot it"
    );
    let said = memory::forget_that(
        &engine.store,
        &own,
        Some(&group),
        Some("scribe"),
        &s,
        "Forget the bullets.",
    )
    .unwrap()
    .unwrap();
    assert!(said.contains("Use bullets."), "{said}");
    assert!(!read(Some("scribe")).contains("Use bullets."));
}
