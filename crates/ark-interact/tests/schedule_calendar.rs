use ark_interact::orchestration::schedule_calendar;
use ark_orchestrate::{AgentSpec, Orchestrator, ScheduleChange, When};
use ark_sdk::prelude::*;

#[tokio::test]
async fn calendar_reads_persisted_occurrences_dst_revisions_and_pause_without_starting_runs() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Calendar", "test").unwrap();
    let when = When::daily_at("01:30")
        .in_zone("America/New_York")
        .normalized()
        .unwrap();
    let stored: ark_orchestrate::ScheduleRecord = serde_json::from_value(serde_json::json!({
        "id":"s-fixed", "project":project.id, "agent":"helper", "task":{"objective":"Review draft"},
        "when":when, "next_ms":1793424600000u64, "created_ms":1793420000000u64
    }))
    .unwrap();
    ark.engine()
        .store
        .put_record(
            "orch_schedule",
            &stored.id,
            project.id.as_str(),
            &serde_json::to_value(&stored).unwrap(),
        )
        .unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    o.spawn(AgentSpec::new("helper")).await.unwrap();
    let rec = stored;
    let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64;
    let from = ms("2026-11-01T00:00:00Z");
    let to = ms("2026-11-03T00:00:00Z");
    let first = schedule_calendar(&o, from, to, "America/New_York").unwrap();
    let events = first["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["start"], "2026-11-01T05:30:00Z");
    assert_eq!(events[1]["start"], "2026-11-02T06:30:00Z");
    assert_eq!(events[0]["state"], "planned");
    assert_eq!(events[0]["end_known"], false);
    assert_eq!(events[0]["delivery"], "agent_run");
    assert_eq!(events[0]["source_record"], rec.id);
    let again = schedule_calendar(&o, from, to, "America/New_York").unwrap();
    assert_eq!(first["events"], again["events"]);
    o.change_schedule(
        &rec.id,
        ScheduleChange {
            objective: Some("Changed draft".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let changed = schedule_calendar(&o, from, to, "America/New_York").unwrap();
    assert_eq!(events[0]["id"], changed["events"][0]["id"]);
    assert_ne!(
        events[0]["source_revision"],
        changed["events"][0]["source_revision"]
    );
    o.pause_schedule(&rec.id).unwrap();
    assert!(
        schedule_calendar(&o, from, to, "America/New_York").unwrap()["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(o.tasks().is_empty());
    assert!(schedule_calendar(&o, from, from + 63 * 86_400_000, "UTC").is_err());
    assert!(schedule_calendar(&o, from, to, "Bad/Zone").is_err());
}

#[tokio::test]
async fn completed_runs_survive_their_removed_schedule_and_dense_ranges_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("History", "test").unwrap();
    let at = "2026-11-01T05:30:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond() as u64;
    let task = serde_json::json!({"id":"t-history", "project":project.id, "owner":"helper", "objective":"😀".repeat(240), "origin":{"by":"external"}, "state":"done", "created_ms":at, "started_ms":at, "finished_ms":at+30000, "schedule":"s-removed"});
    let parsed: ark_orchestrate::TaskRecord = serde_json::from_value(task.clone()).unwrap();
    assert_eq!(parsed.objective.encode_utf16().count(), 480);
    ark.engine()
        .store
        .put_record("orch_task", "t-history", project.id.as_str(), &task)
        .unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    assert!(o.schedules().is_empty());
    let snapshot = schedule_calendar(&o, at - 1, at + 60000, "UTC").unwrap();
    assert_eq!(snapshot["events"][0]["state"], "completed");
    assert_eq!(snapshot["events"][0]["end_known"], true);
    assert_eq!(
        snapshot["events"][0]["title"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .count(),
        240
    );
    assert_eq!(snapshot["events"][0]["source_record"], "s-removed");
    assert_eq!(snapshot["events"][0]["end"], "2026-11-01T05:30:30Z");
}

#[tokio::test]
async fn board_items_with_a_due_day_are_all_day_deadlines_in_the_calendars_zone() {
    use ark_orchestrate::board::PERSON;
    use ark_orchestrate::{WorkChange, WorkState};
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Board", "test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    o.spawn(AgentSpec::new("writer")).await.unwrap();
    let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64;
    let due = |day: &str| WorkChange::default().due(day);
    let post = o
        .add_work(
            PERSON,
            "Publish the post",
            due("2026-11-02").owner("writer"),
        )
        .unwrap();
    o.add_work(PERSON, "No date", WorkChange::default())
        .unwrap();
    o.add_work(PERSON, "Next week", due("2026-11-09")).unwrap();
    assert!(o.change_work(PERSON, &post.id, due("next friday")).is_err());

    // Nov 1 and 2 in Buenos Aires; the range ends as Nov 3 starts there.
    let zone = "America/Argentina/Buenos_Aires";
    let (from, to) = (ms("2026-11-01T03:00:00Z"), ms("2026-11-03T03:00:00Z"));
    let read = || schedule_calendar(&o, from, to, zone).unwrap()["events"].clone();
    let events = read();
    assert_eq!(events.as_array().unwrap().len(), 1, "{events}");
    let event = &events[0];
    assert_eq!(event["title"], "Publish the post");
    assert_eq!(event["start"], "2026-11-02");
    assert_eq!(event["end"], "2026-11-03");
    assert_eq!(event["all_day"], true);
    assert_eq!(event["delivery"], "deadline");
    assert_eq!(event["agent"], "writer");
    assert_eq!(event["source_record"], post.id);

    let done = WorkChange::default().state(WorkState::Done);
    o.change_work(PERSON, &post.id, done).unwrap();
    assert_eq!(read()[0]["state"], "completed");
    o.change_work(PERSON, &post.id, due("")).unwrap();
    assert!(read().as_array().unwrap().is_empty());
}

/// An item with a time that an agent owns starts at that time, through one schedule that follows
/// the item: moved with it, gone with its owner, its time or the item.
#[tokio::test]
async fn an_agents_item_with_a_time_starts_then() {
    use ark_interact::orchestration::{control, Control, ControlOutcome};
    use ark_orchestrate::{TaskSpec, WorkChange, WorkState};
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Board", "test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    for name in ["writer", "editor"] {
        o.spawn(AgentSpec::new(name)).await.unwrap();
    }
    let zone = "Europe/Madrid";
    let day = jiff::Zoned::now()
        .date()
        .checked_add(jiff::Span::new().days(3))
        .unwrap();
    let at = |time: &str| format!("{day}T{time}[{zone}]");
    let change = |change: WorkChange| {
        let o = &o;
        move |item: String| async move { control(o, Control::ChangeWork { item, change }).await }
    };
    let made = control(
        &o,
        Control::AddWork {
            title: "Call the supplier".into(),
            change: WorkChange::default().due(at("15:00")).owner("writer"),
        },
    )
    .await
    .unwrap();
    let ControlOutcome::Work(work) = made else {
        panic!("not an item")
    };
    assert!(work
        .due
        .as_deref()
        .unwrap()
        .starts_with(&format!("{day}T15:00")));
    let start = o.schedules();
    assert_eq!(start.len(), 1);
    assert_eq!(start[0].agent, "writer");
    assert_eq!(start[0].when.at.as_deref(), Some("15:00"));
    assert_eq!(start[0].when.tz.as_deref(), Some(zone));

    // On the calendar once, as the start and not also as a deadline.
    let from = start[0].next_ms().unwrap() - 60_000;
    let read = || schedule_calendar(&o, from, from + 86_400_000, zone).unwrap()["events"].clone();
    assert_eq!(read().as_array().unwrap().len(), 1, "{}", read());
    assert_eq!(read()[0]["delivery"], "agent_run");

    // A note changes nothing; a move and another owner carry it along.
    let id = work.id.clone();
    change(WorkChange::default().note("ask for the invoice"))(id.clone())
        .await
        .unwrap();
    assert_eq!(o.schedules()[0].id, start[0].id);
    change(WorkChange::default().due(at("16:30")).owner("editor"))(id.clone())
        .await
        .unwrap();
    let moved = o.schedules();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].agent, "editor");
    assert_eq!(moved[0].when.at.as_deref(), Some("16:30"));

    // Mine: a timed item of the person starts nothing and shows as a deadline at its time.
    change(WorkChange::default().owner("user"))(id.clone())
        .await
        .unwrap();
    assert!(o.schedules().is_empty());
    assert_eq!(read()[0]["delivery"], "deadline");
    assert_eq!(read()[0]["all_day"], false);
    change(WorkChange::default().owner("writer"))(id.clone())
        .await
        .unwrap();
    assert_eq!(o.schedules().len(), 1);
    // Under way by the person's hand: nothing starts it a second time.
    change(WorkChange::default().state(WorkState::Doing))(id.clone())
        .await
        .unwrap();
    assert!(o.schedules().is_empty());
    change(WorkChange::default().state(WorkState::Todo))(id.clone())
        .await
        .unwrap();
    assert_eq!(o.schedules().len(), 1);
    // A change that does not pass through the window's controls drops it too.
    o.change_work("chat", &id, WorkChange::default().owner("user"))
        .unwrap();
    assert!(o.schedules().is_empty());
    change(WorkChange::default().owner("writer"))(id.clone())
        .await
        .unwrap();
    o.change_work("chat", &id, WorkChange::default().due(day.to_string()))
        .unwrap();
    assert!(o.schedules().is_empty());

    // A start that is refused leaves the item as it was, and adds none.
    let gone = change(WorkChange::default().due(at("15:00")).owner("nobody-here"))(id.clone());
    assert!(gone.await.is_err());
    let kept = o.work_item(&id).unwrap();
    assert_eq!(kept.due.as_deref(), Some(day.to_string().as_str()));
    assert_eq!(kept.owner.as_deref(), Some("writer"));
    // The rest of the same change is taken back with it.
    let title = kept.title.clone();
    o.schedule_within(
        "editor",
        TaskSpec::new("Tidy up"),
        ark_orchestrate::When::every_minutes(60),
        Default::default(),
        100,
    )
    .unwrap();
    for n in o.schedules().len()..50 {
        o.schedule_within(
            "editor",
            TaskSpec::new(format!("Job {n}")),
            ark_orchestrate::When::every_minutes(60),
            Default::default(),
            100,
        )
        .unwrap();
    }
    let mut full = WorkChange::default().due(at("15:00")).note("new words");
    full.title = Some("Another name".into());
    let error = change(full)(id.clone()).await.unwrap_err();
    assert!(error.to_string().contains("at most 50"), "{error}");
    let same = o.work_item(&id).unwrap();
    assert_eq!(
        (same.title, same.note, same.due),
        (title, kept.note.clone(), kept.due.clone())
    );
    for schedule in o.schedules() {
        o.unschedule(&schedule.id).unwrap();
    }

    let count = o.board().len();
    let add = Control::AddWork {
        title: "Nobody does this".into(),
        change: WorkChange::default().due(at("15:00")).owner("nobody-here"),
    };
    assert!(control(&o, add).await.is_err());
    assert_eq!(o.board().len(), count);

    // Work that began some other way: when the time comes, nothing starts it again.
    change(WorkChange::default().due(at("15:00")))(id.clone())
        .await
        .unwrap();
    let start = o.schedules().remove(0);
    o.submit("writer", TaskSpec::new("Call now").item(id.clone()))
        .unwrap();
    assert_eq!(o.work_item(&id).unwrap().state(), WorkState::Doing);
    let started = o.tick_schedules(start.next_ms().unwrap()).await;
    assert!(started.is_empty(), "{started:?}");
    assert!(o.schedules().is_empty());

    control(&o, Control::RemoveWork { item: id }).await.unwrap();
    assert!(o.schedules().is_empty());
}

/// What the chat does to a ticket does not pass through the window's controls.
#[tokio::test]
async fn a_timed_ticket_the_chat_gives_away_or_reopens_starts_at_its_time() {
    use ark_orchestrate::{WorkChange, WorkState};
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Board", "test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    o.spawn(AgentSpec::new("writer")).await.unwrap();
    o.spawn(AgentSpec::new("editor")).await.unwrap();
    let starts = || -> Vec<String> { o.schedules().into_iter().map(|s| s.agent).collect() };
    let timed = WorkChange::default()
        .owner("writer")
        .due("2030-01-02T09:00[UTC]");
    let id = o.add_work("chat", "Call", timed).unwrap().id;
    assert_eq!(starts(), ["writer"]);
    let change = |c: WorkChange| o.change_work("chat", &id, c).unwrap();
    change(WorkChange::default().owner("editor"));
    assert_eq!(starts(), ["editor"]);
    change(WorkChange::default().state(WorkState::Done));
    assert!(starts().is_empty());
    change(WorkChange::default().state(WorkState::Todo));
    assert_eq!(starts(), ["editor"]);
}

#[tokio::test]
async fn a_timed_start_makes_no_second_run_while_one_waits() {
    use ark_interact::orchestration::{control, Control, ControlOutcome};
    use ark_orchestrate::{TaskSpec, WorkChange};
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder().store_root(dir.path()).build().unwrap();
    let project = ark.create_project("Board", "test").unwrap();
    let o = Orchestrator::builder(&ark, &project).build().unwrap();
    o.spawn(AgentSpec::new("writer")).await.unwrap();
    o.suspend("writer").unwrap();
    let due = |day: &str| WorkChange::default().due(format!("{day}T09:00[UTC]"));
    let add = Control::AddWork {
        title: "Call".into(),
        change: due("2030-01-02").owner("writer"),
    };
    let ControlOutcome::Work(item) = control(&o, add).await.unwrap() else {
        panic!("not an item")
    };
    let at = o.schedules()[0].next_ms().unwrap();
    o.submit("writer", TaskSpec::new("Call now").item(item.id.clone()))
        .unwrap();
    o.change_work("chat", &item.id, due("2030-01-03")).unwrap();
    let moved = Control::ChangeWork {
        item: item.id,
        change: due("2030-01-04"),
    };
    control(&o, moved).await.unwrap();
    let started = o.tick_schedules(at + 7 * 86_400_000).await;
    assert!(started.is_empty(), "{started:?}");
    assert_eq!(o.tasks().len(), 1);
}
