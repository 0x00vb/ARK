//! Work the person's agent hands to colleagues is traced on the board (ADR 0134), ends once
//! (ADR 0135); the agent keeps what the person said across its chats (ADR 0136); a message
//! for work to an idle agent on the person's turn points to `agents.start` (ADR 0137).
//! Scripted models only.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Message, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::json;

const CONTINUED: &str = "colleagues you started from this chat have finished";

/// "zzsplit" starts h1 and h2; "zzmsg" messages h1; a helper answers from its brief; a
/// continuation answers "Combined."; anything else answers "ok". Every request is kept.
struct Model {
    requests: Mutex<Vec<String>>,
    results: Mutex<Vec<(String, String)>>,
    gate: tokio::sync::Notify,
}

fn reply(text: &str, calls: Vec<(&str, serde_json::Value)>) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: calls
            .into_iter()
            .enumerate()
            .map(|(n, (name, arguments))| ToolCall {
                id: format!("c{n}"),
                name: name.into(),
                arguments,
            })
            .collect(),
        usage: Usage::measured(10, 5),
    }
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let text = format!(
            "{system}\n{}",
            messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
        self.requests.lock().unwrap().push(text.clone());
        let called = |name: &str| {
            messages
                .iter()
                .any(|m| m.tool_name.as_deref() == Some(name))
        };
        for m in messages.iter().filter(|m| m.tool_name.is_some()) {
            self.results
                .lock()
                .unwrap()
                .push((m.tool_name.clone().unwrap_or_default(), m.content.clone()));
        }
        if text.contains("part slow") {
            self.gate.notified().await;
        }
        if text.contains("delegated by lead") || text.contains("started by lead") {
            return Ok(reply("helper result", vec![]));
        }
        if text.contains("zzrole") && !called("role.set") {
            return Ok(reply(
                "",
                vec![(
                    "role.set",
                    json!({ "text": "My manager is Rosa Vidal; reports go to her." }),
                )],
            ));
        }
        if text.contains("zzslow") && !called("agents.start") {
            return Ok(reply(
                "",
                vec![(
                    "agents.start",
                    json!({ "to": "h1", "objective": "Do part slow" }),
                )],
            ));
        }
        if text.contains(CONTINUED) {
            return Ok(reply("Combined.", vec![]));
        }
        // The newest message only: a later turn's history still carries an earlier "zzsplit".
        let newest = messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, ark_model::Role::User) && m.tool_name.is_none())
            .map(|m| m.content.as_str())
            .unwrap_or_default();
        if newest.contains("zzsplit") && !called("agents.start") {
            return Ok(reply(
                "",
                vec![
                    (
                        "agents.start",
                        json!({ "to": "h1", "objective": "Part one of the garden plan" }),
                    ),
                    (
                        "agents.start",
                        json!({ "to": "h2", "objective": "Part two of the garden plan" }),
                    ),
                ],
            ));
        }
        if newest.contains("zzcomment") && !called("board.update") {
            return Ok(reply(
                "",
                vec![(
                    "board.update",
                    json!({ "comment": "Reading the old plan." }),
                )],
            ));
        }
        if let Some((_, rest)) = newest.split_once("zzother:") {
            if !called("board.update") {
                let item = rest.split_whitespace().next().unwrap_or_default();
                return Ok(reply(
                    "",
                    vec![(
                        "board.update",
                        json!({ "item": item, "comment": "Not mine." }),
                    )],
                ));
            }
        }
        if text.contains("zzmsg") && !called("agents.message") {
            return Ok(reply(
                "",
                vec![(
                    "agents.message",
                    json!({ "to": "h1", "text": "Please do part one" }),
                )],
            ));
        }
        if called("agents.start") {
            return Ok(reply("When they report back, I will combine them.", vec![]));
        }
        Ok(reply("ok", vec![]))
    }

    fn describe(&self) -> String {
        "m".into()
    }
}

struct World {
    _dir: tempfile::TempDir,
    ark: Ark,
    o: Orchestrator,
    m: Arc<Model>,
}

async fn world() -> World {
    let m = Arc::new(Model {
        requests: Mutex::new(Vec::new()),
        results: Mutex::new(Vec::new()),
        gate: tokio::sync::Notify::new(),
    });
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(Arc::new(ark_model::MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("team", "a test").unwrap();
    let mm = m.clone();
    let o = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| b.provider("m", mm as Arc<dyn Provider>))
        .build()
        .unwrap();
    for name in ["lead", "h1", "h2"] {
        o.spawn(AgentSpec::new(name).model("m")).await.unwrap();
    }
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

async fn settled(o: &Orchestrator) {
    for _ in 0..500 {
        if o.tasks().iter().all(|t| t.state.is_final()) {
            tokio::time::sleep(Duration::from_millis(60)).await;
            if o.tasks().iter().all(|t| t.state.is_final()) {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never settled: {:?}", o.tasks());
}

#[tokio::test]
async fn work_handed_to_colleagues_is_on_the_board_owned_by_each_and_done_with_it() {
    let w = world().await;
    w.o.run("lead", said("zzsplit Plan the garden.\nMore detail here."))
        .await
        .unwrap();
    settled(&w.o).await;
    let started: Vec<TaskRecord> =
        w.o.tasks()
            .into_iter()
            .filter(|t| matches!(&t.origin, Origin::Agent { agent, .. } if agent == "lead"))
            .collect();
    assert_eq!(started.len(), 2);
    let board = w.o.board();
    assert_eq!(board.len(), 2, "one card per part: {board:?}");
    for t in &started {
        let card = board
            .iter()
            .find(|c| Some(&c.id) == t.item.as_ref())
            .expect("the task names its card");
        assert_eq!(card.owner.as_deref(), Some(t.owner.as_str()));
        assert_eq!(card.state(), WorkState::Done);
        assert!(card.title.starts_with("Part "), "{}", card.title);
        assert_eq!(card.tasks, vec![t.id.clone()]);
    }
    assert_eq!(board[0].board, board[1].board, "one board for the request");
    let boards = w.o.boards();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].goal, "zzsplit Plan the garden");
}

#[tokio::test]
async fn a_request_that_went_to_colleagues_ends_once_on_its_last_answer() {
    let w = world().await;
    let turn = w.o.run("lead", said("zzsplit the plan")).await.unwrap();
    // `run` returns when the turn is done; what continues it is made after. Wait for that.
    for _ in 0..500 {
        let tasks = w.o.tasks();
        let ended = tasks
            .iter()
            .any(|t| t.continues.as_deref() == Some(turn.id.as_str()) && t.state.is_final());
        if ended {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    settled(&w.o).await;
    let tasks = w.o.tasks();
    let ends: Vec<&TaskRecord> = tasks.iter().filter(|t| t.ends_request(&tasks)).collect();
    assert_eq!(ends.len(), 1, "{tasks:?}");
    assert_eq!(ends[0].continues.as_deref(), Some(turn.id.as_str()));
    assert_eq!(ends[0].result.as_deref(), Some("Combined."));
    // A plain turn with no colleagues ends nothing to be told about.
    w.o.run("lead", said("hello")).await.unwrap();
    settled(&w.o).await;
    let tasks = w.o.tasks();
    assert_eq!(
        tasks.iter().filter(|t| t.ends_request(&tasks)).count(),
        1,
        "{tasks:?}"
    );
}

#[tokio::test]
async fn the_agent_keeps_what_the_person_said_for_its_other_chats_and_only_that() {
    let w = world().await;
    let one = w.o.start_thread("lead").unwrap();
    w.o.run(
        "lead",
        said("By the way, my manager is Rosa Vidal. What time is it?").thread(&one),
    )
    .await
    .unwrap();
    let two = w.o.start_thread("lead").unwrap();
    w.o.run("lead", said("Write the weekly note.").thread(&two))
        .await
        .unwrap();
    let last = w.m.requests.lock().unwrap().last().cloned().unwrap();
    assert!(last.contains("my manager is Rosa Vidal"), "{last}");
    assert!(!last.contains("What time is it"), "a question is not kept");
    // Kept with the agent, not with its colleagues, and not from a brief it sends.
    let lead = w.o.agent("lead").unwrap();
    let memories = w
        .ark
        .engine()
        .store
        .project_memories(&ProjectId(lead.scope))
        .unwrap();
    assert_eq!(memories.len(), 1, "{memories:?}");
    w.o.run("lead", said("zzsplit remember the plan"))
        .await
        .unwrap();
    settled(&w.o).await;
    let h1 = w.o.agent("h1").unwrap();
    assert!(w
        .ark
        .engine()
        .store
        .project_memories(&ProjectId(h1.scope))
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_message_to_an_idle_agent_on_the_persons_turn_says_how_to_start_it() {
    let w = world().await;
    w.o.run("lead", said("zzmsg do part one")).await.unwrap();
    let results = w.m.results.lock().unwrap().clone();
    let (_, text) = results
        .iter()
        .find(|(a, _)| a == "agents.message")
        .expect("the message's result");
    assert!(text.contains("call agents.start"), "{text}");
    assert_eq!(
        w.o.agent("h1").unwrap().inbox.len(),
        1,
        "kept for its next task"
    );
}

#[tokio::test]
async fn a_cancelled_hand_off_ends_its_card() {
    let w = world().await;
    w.o.run("lead", said("zzslow the plan")).await.unwrap();
    let helper =
        w.o.tasks()
            .into_iter()
            .find(|t| t.owner == "h1")
            .expect("started");
    w.o.cancel_and_wait(&helper.id).await.unwrap();
    settled(&w.o).await;
    let card =
        w.o.board()
            .into_iter()
            .find(|c| Some(&c.id) == helper.item.as_ref());
    assert_eq!(
        card.expect("its card").state(),
        WorkState::Done,
        "not back to do"
    );
}

#[tokio::test]
async fn what_role_set_kept_in_a_turn_is_not_kept_again_as_memory() {
    let w = world().await;
    w.o.run("lead", said("zzrole My manager is Rosa Vidal."))
        .await
        .unwrap();
    let lead = w.o.agent("lead").unwrap();
    assert!(
        lead.spec.standing.contains("Rosa Vidal"),
        "role.set read `text`"
    );
    assert!(w
        .ark
        .engine()
        .store
        .project_memories(&ProjectId(lead.scope))
        .unwrap()
        .is_empty());
}

fn outside(text: &str) -> TaskSpec {
    let mut t = TaskSpec::new(text);
    t.outside = "claude-code".into();
    t
}

fn card_of(o: &Orchestrator, task: &str) -> WorkItem {
    let item = o.task(task).unwrap().item;
    o.board()
        .into_iter()
        .find(|c| Some(&c.id) == item.as_ref())
        .expect("its ticket")
}

fn status(o: &Orchestrator, card: &WorkItem) -> board::TaskStatus {
    let runs: Vec<TaskRecord> = card.tasks.iter().filter_map(|id| o.task(id)).collect();
    card.status(runs.iter())
}

fn started(card: &WorkItem) -> usize {
    let lines = card.log.iter();
    lines.filter(|s| s.text.starts_with("started it")).count()
}

async fn until(what: impl Fn() -> bool) {
    for _ in 0..500 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never");
}

#[tokio::test]
async fn work_sent_to_a_busy_agent_is_to_do_until_its_turn() {
    let w = world().await;
    w.o.spawn(AgentSpec::new("one").model("m")).await.unwrap();
    let chat = w.o.start_thread("one").unwrap();
    // Both in one conversation, so the second waits for the first.
    let first =
        w.o.submit("one", outside("Do part slow").thread(&chat))
            .unwrap();
    until(|| started(&card_of(&w.o, &first)) == 1).await;
    let second =
        w.o.submit("one", outside("And then this").thread(&chat))
            .unwrap();
    let waiting = card_of(&w.o, &second);
    assert_eq!(waiting.state(), WorkState::Todo);
    assert_eq!(status(&w.o, &waiting), board::TaskStatus::Todo);
    // Both read the same chat, so the model holds each at the gate once.
    w.m.gate.notify_one();
    until(|| w.o.task(&first).unwrap().state.is_final()).await;
    w.m.gate.notify_one();
    settled(&w.o).await;
    let done = card_of(&w.o, &second);
    assert_eq!((done.state(), started(&done)), (WorkState::Done, 1));
}

#[tokio::test]
async fn a_ticket_cancelled_before_its_run_started_is_done() {
    let w = world().await;
    let first = w.o.submit("h1", outside("Do part slow")).unwrap();
    let second =
        w.o.submit("h2", outside("Later").after([first.clone()]))
            .unwrap();
    w.o.cancel_and_wait(&second).await.unwrap();
    assert_eq!(card_of(&w.o, &second).state(), WorkState::Done);
    w.m.gate.notify_one();
    settled(&w.o).await;
}

#[tokio::test]
async fn work_from_outside_has_a_ticket_that_waits_works_and_ends() {
    let w = world().await;
    let first = w.o.submit("h1", outside("Do part slow")).unwrap();
    let second =
        w.o.submit(
            "h2",
            outside("Then the rest")
                .title("The rest")
                .after([first.clone()]),
        )
        .unwrap();
    until(|| card_of(&w.o, &first).state() == WorkState::Doing).await;
    let (one, two) = (card_of(&w.o, &first), card_of(&w.o, &second));
    assert_eq!(one.title, "Do part slow");
    assert_eq!(two.title, "The rest");
    assert_eq!(one.owner.as_deref(), Some("h1"));
    assert_eq!(one.board, two.board);
    assert_eq!(w.o.boards().len(), 1);
    assert_eq!(w.o.boards()[0].goal, board::FIRST_GOAL);
    assert_eq!(status(&w.o, &one), board::TaskStatus::Doing);
    assert_eq!(status(&w.o, &two), board::TaskStatus::Todo);
    assert_eq!(two.state(), WorkState::Todo);
    assert_eq!(started(&two), 0, "{two:?}");
    w.m.gate.notify_one();
    settled(&w.o).await;
    for task in [&first, &second] {
        let card = card_of(&w.o, task);
        assert_eq!(card.state(), WorkState::Done);
        assert_eq!(started(&card), 1, "{card:?}");
    }
}

#[tokio::test]
async fn an_agent_comments_on_its_own_ticket_and_no_other() {
    let w = world().await;
    let task = w.o.submit("h1", outside("zzcomment on the plan")).unwrap();
    settled(&w.o).await;
    let card = card_of(&w.o, &task);
    let said: Vec<_> = card
        .log
        .iter()
        .filter(|s| s.kind == StepKind::Comment)
        .map(|s| (s.by.as_str(), s.text.as_str()))
        .collect();
    assert_eq!(said, [("h1", "Reading the old plan.")]);
    let briefs = w.m.requests.lock().unwrap().join("\n");
    assert!(briefs.contains("Your ticket: use board.update `comment`"));

    w.o.submit("h2", outside(&format!("zzother:{}", card.id)))
        .unwrap();
    settled(&w.o).await;
    let results = w.m.results.lock().unwrap().clone();
    assert!(
        results.iter().any(|(_, text)| text.contains("owned by h1")),
        "{results:?}"
    );
    let person = WorkChange::default().comment("Thanks.");
    let after = w.o.change_work(board::PERSON, &card.id, person).unwrap();
    assert_eq!(after.log.len(), card.log.len() + 1);
    assert_eq!(after.state(), WorkState::Done);
    assert_eq!(after.owner, card.owner);
}

#[tokio::test]
async fn a_comment_of_the_person_reaches_the_run_at_work_on_the_ticket() {
    let w = world().await;
    let card =
        w.o.add_work(board::PERSON, "The price list", WorkChange::default())
            .unwrap();
    let task =
        w.o.submit("h1", TaskSpec::new("Do part slow").item(&card.id))
            .unwrap();
    for _ in 0..500 {
        if !w.m.requests.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let comment = WorkChange::default().comment("Use the winter prices.");
    w.o.change_work(board::PERSON, &card.id, comment).unwrap();
    while !w.o.tasks().iter().all(|t| t.state.is_final()) {
        w.m.gate.notify_waiters();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    w.o.wait(&task).await.unwrap();
    let requests = w.m.requests.lock().unwrap().clone();
    assert!(
        !requests[0].contains("winter prices")
            && requests.last().unwrap().contains("winter prices"),
        "{requests:?}"
    );
}

#[tokio::test]
async fn a_comment_with_nobody_at_work_is_read_by_the_next_run() {
    let w = world().await;
    let card =
        w.o.add_work(board::PERSON, "The price list", WorkChange::default())
            .unwrap();
    let comment = WorkChange::default().comment("Use the winter prices.");
    w.o.change_work(board::PERSON, &card.id, comment).unwrap();
    for day in 1..=4 {
        let due = WorkChange::default().due(format!("2031-01-0{day}"));
        w.o.change_work(board::PERSON, &card.id, due).unwrap();
    }
    w.o.submit("h1", TaskSpec::new("Update the prices").item(&card.id))
        .unwrap();
    settled(&w.o).await;
    let requests = w.m.requests.lock().unwrap().clone();
    assert!(
        requests[0].contains("- user: Use the winter prices."),
        "{requests:?}"
    );
}
