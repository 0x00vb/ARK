//! The project's boards driven by scripted models: the conversation plans on the board of a
//! goal and hands items to agents, the items follow their tasks, two agents never take one item,
//! each goal keeps its own board, and the boards survive a restart. No model or CLI is needed.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ark_model::{Completion, Message, Provider, ProviderError, ToolCall, ToolDef, Usage};
use ark_orchestrate::board::PERSON;
use ark_orchestrate::*;
use ark_sdk::prelude::*;
use serde_json::json;
use tokio::sync::Notify;

/// A scripted model that records each request (text and tools offered).
struct Script {
    id: String,
    replies: Mutex<VecDeque<Completion>>,
    seen: Mutex<Vec<String>>,
    tools: Mutex<Vec<Vec<ToolDef>>>,
    /// Calls that fail before the script answers.
    fail: AtomicUsize,
    gate: Option<Arc<Notify>>,
}

impl Script {
    fn new(id: &str, replies: Vec<Completion>) -> Arc<Self> {
        Arc::new(Script {
            id: id.into(),
            replies: Mutex::new(replies.into()),
            seen: Mutex::new(Vec::new()),
            tools: Mutex::new(Vec::new()),
            fail: AtomicUsize::new(0),
            gate: None,
        })
    }
    fn gated(id: &str, replies: Vec<Completion>, gate: Arc<Notify>) -> Arc<Self> {
        Arc::new(Script {
            gate: Some(gate),
            ..Arc::into_inner(Script::new(id, replies)).unwrap()
        })
    }
    fn texts(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
    fn push(&self, more: Vec<Completion>) {
        self.replies.lock().unwrap().extend(more);
    }
}

#[async_trait::async_trait]
impl Provider for Script {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let mut t = system.to_string();
        for m in messages {
            t.push('\n');
            t.push_str(&m.content);
        }
        self.seen.lock().unwrap().push(t);
        self.tools.lock().unwrap().push(tools.to_vec());
        if let Some(g) = &self.gate {
            g.notified().await;
        }
        if self
            .fail
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(ProviderError::Api {
                provider: self.id.clone(),
                detail: "the model is down".into(),
            });
        }
        let next = self.replies.lock().unwrap().pop_front();
        Ok(next.unwrap_or_else(|| answer("(no more script)")))
    }
    fn describe(&self) -> String {
        self.id.clone()
    }
}

fn answer(text: &str) -> Completion {
    Completion {
        content: text.into(),
        tool_calls: vec![],
        usage: Usage::measured(100, 20),
    }
}

fn calls(calls: Vec<(&str, serde_json::Value)>) -> Completion {
    Completion {
        content: String::new(),
        tool_calls: calls
            .into_iter()
            .enumerate()
            .map(|(i, (name, args))| ToolCall {
                id: format!("c{i}"),
                name: name.into(),
                arguments: args,
            })
            .collect(),
        usage: Usage::measured(100, 20),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    ark: Ark,
    project: Project,
}

fn fixture(chat: Arc<Script>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ark = Ark::builder()
        .store_root(dir.path())
        .provider(chat as Arc<dyn Provider>)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let project = ark.create_project("novel", "").unwrap();
    Fixture {
        _dir: dir,
        ark,
        project,
    }
}

fn orch(f: &Fixture, models: Vec<(&str, Arc<Script>)>) -> Orchestrator {
    Orchestrator::builder(&f.ark, &f.project)
        .configure_models(move |mut b| {
            for (name, p) in models {
                b = b.provider(name, p as Arc<dyn Provider>);
            }
            b
        })
        .build()
        .unwrap()
}

fn titles(o: &Orchestrator, state: WorkState) -> Vec<String> {
    o.board()
        .into_iter()
        .filter(|w| w.state() == state)
        .map(|w| w.title)
        .collect()
}

#[tokio::test]
async fn the_conversation_plans_on_the_board_and_the_items_follow_the_work() {
    let chat = Script::new(
        "chat",
        vec![
            calls(vec![
                ("board.list", json!({})),
                ("load_action", json!({ "name": "sections.write" })),
            ]),
            // An id that names no board is refused, not taken for a goal.
            calls(vec![(
                "board.add",
                json!({ "board": "b-00000000", "items": [{ "title": "Draft chapter 3" }] }),
            )]),
            calls(vec![(
                "board.add",
                json!({ "board": "Chapters", "items": [
                    { "title": "Draft chapter 3", "note": "Under 2,000 words." },
                    { "title": "Edit chapter 2" },
                    { "title": "Pick a title", "owner": "user" }
                ] }),
            )]),
            answer("Three items are on the board."),
        ],
    );
    let f = fixture(chat.clone());
    let writer = Script::new("writer", vec![answer("Chapter 3 is drafted in ch3.md.")]);
    let editor = Script::new("editor", vec![answer("Chapter 2 is edited.")]);
    let o = orch(
        &f,
        vec![("writer", writer.clone()), ("editor", editor.clone())],
    );
    o.spawn(
        AgentSpec::new("writer")
            .role("drafts chapters")
            .model("writer"),
    )
    .await
    .unwrap();
    o.spawn(
        AgentSpec::new("editor")
            .role("edits chapters")
            .model("editor"),
    )
    .await
    .unwrap();
    let mut session = f.ark.start_session(&f.project.id).unwrap();
    let opts = || TurnOptions {
        tools: vec![o.chat_tools(), o.board_tools(), o.section_tools()],
        ..Default::default()
    };
    f.ark
        .ask_session(&mut session, "plan the next chapters", opts(), |_| {})
        .await
        .unwrap();
    // The boards read as a summary in their tool's description; none at first.
    let offered = chat.tools.lock().unwrap()[0].clone();
    // Sections are loaded when a turn needs them: their schemas are not in every request.
    assert!(!offered.iter().any(|t| t.name.starts_with("sections.")));
    let loaded = chat.tools.lock().unwrap()[1].clone();
    assert!(loaded.iter().any(|t| t.name == "sections.write"));
    let list = offered.iter().find(|t| t.name == "board.list").unwrap();
    assert!(
        list.description.contains("There are no boards yet."),
        "{}",
        list.description
    );
    // The goal made a board that remembers the chat it was planned in.
    let boards = o.boards();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].goal, "Chapters");
    assert_eq!(boards[0].chat.as_deref(), Some(session.id().as_str()));
    assert_eq!(
        titles(&o, WorkState::Todo),
        ["Draft chapter 3", "Edit chapter 2", "Pick a title"]
    );
    let board = o.board();
    assert!(board
        .iter()
        .all(|w| w.by == CHAT && w.board == boards[0].id));
    assert_eq!(board[2].owner.as_deref(), Some(PERSON));
    let (draft, edit) = (board[0].id.clone(), board[1].id.clone());

    // Next turn: hand two items to two agents, in parallel.
    chat.push(vec![
        calls(vec![
            (
                "agents.delegate",
                json!({ "to": "writer", "objective": "Draft chapter 3", "item": draft, "wait": false }),
            ),
            (
                "agents.delegate",
                json!({ "to": "editor", "objective": "Edit chapter 2: cut the prologue", "item": edit, "wait": false }),
            ),
        ]),
        answer("Both are working."),
    ]);
    f.ark
        .ask_session(&mut session, "start on them", opts(), |_| {})
        .await
        .unwrap();
    let tasks: Vec<String> = o.board().iter().flat_map(|w| w.tasks.clone()).collect();
    assert_eq!(tasks.len(), 2);
    for t in &tasks {
        o.wait(t).await.unwrap();
    }

    // The items followed their tasks: owner, state and a short history, with no call for it.
    let w = o.work_item(&draft).unwrap();
    assert_eq!(
        (w.state(), w.owner.as_deref()),
        (WorkState::Done, Some("writer"))
    );
    let steps: Vec<&str> = w.log.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(steps[0], "added it");
    // The history does not say the item's own title again, only what differs from it.
    assert_eq!(steps[1], "started it", "{steps:?}");
    let edited = o.work_item(&edit).unwrap();
    let start = &edited.log[1].text;
    assert_eq!(start, "started it: cut the prologue");
    assert!(steps[2].contains("finished") && steps[2].contains("Chapter 3 is drafted"));
    assert_eq!(titles(&o, WorkState::Todo), ["Pick a title"]);
    // The worker's brief carried its item and its note; never the chat.
    let brief = writer.texts()[0].clone();
    assert!(
        brief.contains(&format!("== BOARD ITEM ==\n{draft} Draft chapter 3")),
        "{brief}"
    );
    assert!(brief.contains("Note: Under 2,000 words."));
    assert!(!brief.contains("plan the next chapters"));

    // The next turn's description says where the project stands.
    chat.push(vec![answer("ok")]);
    f.ark
        .ask_session(&mut session, "where are we", opts(), |_| {})
        .await
        .unwrap();
    let offered = chat.tools.lock().unwrap().last().unwrap().clone();
    let list = offered.iter().find(|t| t.name == "board.list").unwrap();
    assert!(
        list.description
            .contains("Boards: \"Chapters\" (1 to do, 0 in progress, 2 done)."),
        "{}",
        list.description
    );

    // The board is part of the trace; the stream keeps what changed, not each item's history.
    let events = o.events(0, 500).unwrap();
    let work: Vec<&WorkItem> = events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Work { item, .. } => Some(item),
            _ => None,
        })
        .collect();
    assert!(work.len() >= 7);
    assert!(work.iter().all(|w| w.log.len() == 1));

    // A restart keeps the board as it was; a new session reads it back.
    drop(o);
    let o = orch(&f, vec![("writer", writer), ("editor", editor)]);
    assert_eq!(titles(&o, WorkState::Done).len(), 2);
    assert_eq!(o.work_item(&draft).unwrap().log.len(), 3);
    let mut fresh = f.ark.start_session(&f.project.id).unwrap();
    chat.push(vec![
        calls(vec![("board.list", json!({}))]),
        answer("Pick a title is left."),
    ]);
    f.ark
        .ask_session(
            &mut fresh,
            "what is left?",
            TurnOptions {
                tools: vec![o.chat_tools(), o.board_tools()],
                ..Default::default()
            },
            |_| {},
        )
        .await
        .unwrap();
    let last = chat.texts().last().unwrap().clone();
    assert!(last.contains("Board \"Chapters\" (b-"), "{last}");
    assert!(last.contains("[todo, user] Pick a title"), "{last}");
    assert!(last.contains("[done, writer] Draft chapter 3"), "{last}");
}

#[tokio::test]
async fn two_agents_never_take_one_item() {
    let f = fixture(Script::new("chat", vec![]));
    let gate = Arc::new(Notify::new());
    let writer = Script::gated("writer", vec![answer("drafted")], gate.clone());
    let editor = Script::new("editor", vec![answer("x")]);
    let o = orch(&f, vec![("writer", writer), ("editor", editor)]);
    o.spawn(AgentSpec::new("writer").model("writer"))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("editor").model("editor"))
        .await
        .unwrap();
    let w = o
        .add_work(PERSON, "Draft chapter 3", WorkChange::default())
        .unwrap();
    let t = o
        .submit("writer", TaskSpec::new("Draft chapter 3").item(&w.id))
        .unwrap();
    let err = o
        .submit("editor", TaskSpec::new("Draft chapter 3").item(&w.id))
        .unwrap_err()
        .to_string();
    assert!(err.contains("being worked on by writer"), "{err}");
    // Nor can it be given to someone else while the writer works on it.
    let err = o
        .change_work(PERSON, &w.id, WorkChange::default().owner("editor"))
        .unwrap_err()
        .to_string();
    assert!(err.contains("writer is working on it"), "{err}");
    assert!(o
        .submit("editor", TaskSpec::new("x").item("w-nothere"))
        .is_err());
    gate.notify_one();
    o.wait(&t).await.unwrap();
    assert_eq!(o.work_item(&w.id).unwrap().state(), WorkState::Done);
    // Once it is done, it can be handed on.
    let t2 = o
        .submit("editor", TaskSpec::new("Edit chapter 3").item(&w.id))
        .unwrap();
    let w2 = o.work_item(&w.id).unwrap();
    assert_eq!(
        (w2.state(), w2.owner.as_deref()),
        (WorkState::Doing, Some("editor"))
    );
    o.wait(&t2).await.unwrap();
}

#[tokio::test]
async fn a_failure_blocks_the_item_a_retry_clears_it_and_a_cancel_puts_it_back() {
    let f = fixture(Script::new("chat", vec![]));
    let writer = Script::new("writer", vec![answer("drafted at last")]);
    writer.fail.store(3, Ordering::SeqCst);
    let o = orch(&f, vec![("writer", writer.clone())]);
    o.spawn(AgentSpec::new("writer").model("writer"))
        .await
        .unwrap();
    let w = o
        .add_work(PERSON, "Draft chapter 3", WorkChange::default())
        .unwrap();
    let t = o
        .submit("writer", TaskSpec::new("Draft chapter 3").item(&w.id))
        .unwrap();
    let done = o.wait(&t).await.unwrap();
    assert_eq!(done.state, TaskState::Failed);
    let after = o.work_item(&w.id).unwrap();
    assert_eq!(after.state(), WorkState::Doing);
    let blocked = after.blocked.clone().unwrap();
    assert_eq!(blocked, "It did not finish.");
    assert!(done.error.unwrap().contains("the model is down"));
    // Blocked on an agent: not the person's to answer.
    assert!(!after.needs_person());
    writer.fail.store(0, Ordering::SeqCst);
    o.retry(&t).unwrap();
    assert!(o.work_item(&w.id).unwrap().blocked.is_none());
    o.wait(&t).await.unwrap();
    assert_eq!(o.work_item(&w.id).unwrap().state(), WorkState::Done);

    // A cancelled run puts its item back in To do.
    let gate = Arc::new(Notify::new());
    let slow = Script::gated("slow", vec![answer("x")], gate);
    let o2 = orch(&f, vec![("slow", slow)]);
    o2.spawn(AgentSpec::new("slow").model("slow"))
        .await
        .unwrap();
    let w = o2
        .add_work(PERSON, "Outline chapter 4", WorkChange::default())
        .unwrap();
    let t = o2
        .submit("slow", TaskSpec::new("Outline chapter 4").item(&w.id))
        .unwrap();
    assert_eq!(o2.work_item(&w.id).unwrap().state(), WorkState::Doing);
    o2.cancel(&t).unwrap();
    o2.wait(&t).await.unwrap();
    let w = o2.work_item(&w.id).unwrap();
    assert_eq!(w.state(), WorkState::Todo);
    assert!(w.log.last().unwrap().text.ends_with("was cancelled"));
}

#[tokio::test]
async fn a_hand_off_makes_a_card_with_a_whole_title_and_its_brief_as_the_description() {
    let brief = "Ajustar y verificar en navegador local las landings de demanda, en el worktree existente repo-landings-demanda (rama ark/landings-demanda, commit fe1c1e40).\n1. En los rubros...";
    let f = fixture(Script::new("chat", vec![]));
    let lead = Script::new(
        "lead",
        vec![
            calls(vec![
                (
                    "agents.delegate",
                    json!({ "to": "writer", "objective": brief }),
                ),
                (
                    "agents.delegate",
                    json!({ "to": "editor", "objective": brief, "title": "Landings verificadas" }),
                ),
            ]),
            answer("done"),
        ],
    );
    let writer = Script::new("writer", vec![answer("ok")]);
    let editor = Script::new("editor", vec![answer("ok")]);
    let o = orch(
        &f,
        vec![
            ("lead", lead),
            ("writer", writer.clone()),
            ("editor", editor),
        ],
    );
    for name in ["writer", "editor"] {
        o.spawn(AgentSpec::new(name).model(name)).await.unwrap();
    }
    o.spawn(AgentSpec::new("lead").model("lead").delegates_to(["*"]))
        .await
        .unwrap();
    o.run("lead", TaskSpec::new("Fix the landings"))
        .await
        .unwrap();
    let card = |owner: &str| {
        o.board()
            .into_iter()
            .find(|w| w.owner.as_deref() == Some(owner))
            .unwrap()
    };
    assert_eq!(
        card("writer").title,
        "Ajustar y verificar en navegador local las landings de demanda"
    );
    assert_eq!(card("writer").note, brief);
    assert_eq!(card("editor").title, "Landings verificadas");
    assert_eq!(card("editor").note, brief);
    let asked = writer.texts().remove(0);
    assert!(!asked.contains("== BOARD ITEM =="), "{asked}");
}

#[tokio::test]
async fn a_long_title_from_board_add_or_a_change_is_split_not_cut() {
    let f = fixture(Script::new("chat", vec![]));
    let o = orch(&f, vec![]);
    let long = format!("Write the copy of the site, {}", "with care ".repeat(12));
    let w = o
        .add_work(PERSON, &long, WorkChange::default().note("Ask Rosa."))
        .unwrap();
    assert_eq!(
        w.title,
        "Write the copy of the site, with care with care with care with care with care"
    );
    assert_eq!(w.note, format!("{}\n\nAsk Rosa.", long.trim()));
    let w = o
        .change_work(PERSON, &w.id, WorkChange::default().title("Short"))
        .unwrap();
    assert_eq!(
        (w.title.as_str(), w.note.contains("Ask Rosa.")),
        ("Short", true)
    );
    let w = o
        .change_work(PERSON, &w.id, WorkChange::default().note("n".repeat(8_000)))
        .unwrap();
    assert_eq!(w.note.len(), 8_000);
    let over = || WorkChange::default().note("n".repeat(8_001));
    for refused in [
        o.change_work(PERSON, &w.id, over()).map(drop),
        o.add_work(PERSON, "Another", over()).map(drop),
        o.add_work(PERSON, &"word ".repeat(1_700), WorkChange::default())
            .map(drop),
        o.change_work(PERSON, &w.id, WorkChange::default().title(&long))
            .map(drop),
    ] {
        assert!(
            matches!(refused, Err(OrchError::DescriptionTooLong { limit: 8_000 })),
            "{refused:?}"
        );
    }
    assert_eq!(o.work_item(&w.id).unwrap().note, w.note);
    assert_eq!(o.board().len(), 1);
}

#[tokio::test]
async fn the_person_orders_and_changes_the_board() {
    let f = fixture(Script::new("chat", vec![]));
    let o = orch(&f, vec![]);
    let a = o.add_work(PERSON, "A", WorkChange::default()).unwrap();
    let b = o.add_work(PERSON, "B", WorkChange::default()).unwrap();
    let c = o
        .add_work(PERSON, "C", WorkChange::default().before(&a.id))
        .unwrap();
    assert_eq!(titles(&o, WorkState::Todo), ["C", "A", "B"]);
    o.change_work(PERSON, &b.id, WorkChange::default().before(&a.id))
        .unwrap();
    assert_eq!(titles(&o, WorkState::Todo), ["C", "B", "A"]);
    o.change_work(PERSON, &c.id, WorkChange::default().state(WorkState::Doing))
        .unwrap();
    o.change_work(PERSON, &a.id, WorkChange::default().state(WorkState::Done))
        .unwrap();
    assert_eq!(titles(&o, WorkState::Todo), ["B"]);
    assert_eq!(titles(&o, WorkState::Doing), ["C"]);
    let blocked = o
        .change_work(
            PERSON,
            &b.id,
            WorkChange::default().blocked("the cover art").owner("user"),
        )
        .unwrap();
    assert!(blocked.needs_person());
    let cleared = o
        .change_work(PERSON, &b.id, WorkChange::default().blocked(""))
        .unwrap();
    assert!(cleared.blocked.is_none());
    assert!(o
        .change_work(PERSON, &b.id, WorkChange::default().title("  "))
        .is_err());
    assert!(o
        .change_work(PERSON, &b.id, WorkChange::default().owner("nobody-here"))
        .is_err());
    o.remove_work(&c.id).unwrap();
    assert!(o.work_item(&c.id).is_none());
    drop(o);
    let o = orch(&f, vec![]);
    let all: Vec<String> = o.board().into_iter().map(|w| w.title).collect();
    assert_eq!(all, ["B", "A"]);
}

#[tokio::test]
async fn each_goal_has_its_own_board() {
    let f = fixture(Script::new("chat", vec![]));
    let o = orch(&f, vec![]);
    let site = o.add_board(CHAT, "Launch the site", None).unwrap();
    // The same goal in other case and spacing is the same board.
    assert_eq!(
        o.add_board(PERSON, " launch  the SITE", None).unwrap(),
        site
    );
    let book = o.add_board(PERSON, "Chapter 3", None).unwrap();
    let on = |b: &str| WorkChange::default().board(b);
    let copy = o.add_work(PERSON, "Write the copy", on(&site.id)).unwrap();
    let draft = o.add_work(PERSON, "Draft it", on(&book.id)).unwrap();
    // Each board orders its own columns. Activity is ordered by millisecond, so step past
    // the draft's.
    std::thread::sleep(std::time::Duration::from_millis(2));
    let logo = o
        .add_work(PERSON, "Pick a logo", on(&site.id).before(&copy.id))
        .unwrap();
    let column = |b: &str| -> Vec<String> {
        o.board()
            .into_iter()
            .filter(|w| w.board == b)
            .map(|w| w.title)
            .collect()
    };
    assert_eq!(column(&site.id), ["Pick a logo", "Write the copy"]);
    assert_eq!(column(&book.id), ["Draft it"]);
    assert!(o.add_work(PERSON, "x", on("b-nothere")).is_err());
    // The latest activity comes first; a new item without a board goes on it.
    assert_eq!(o.boards()[0].id, site.id);
    let loose = o
        .add_work(PERSON, "Buy the domain", WorkChange::default())
        .unwrap();
    assert_eq!(loose.board, site.id);

    // An item moves to another board, at the end of its column, and says so.
    let moved = o.change_work(PERSON, &logo.id, on(&book.id)).unwrap();
    assert_eq!(column(&book.id), ["Draft it", "Pick a logo"]);
    assert_eq!(
        moved.log.last().unwrap().text,
        "moved it to the board \"Chapter 3\""
    );

    // A goal changes; two boards never share one.
    let renamed = o
        .change_board(
            PERSON,
            &book.id,
            BoardChange::goal("Chapter 3, first draft"),
        )
        .unwrap();
    assert_eq!(renamed.goal, "Chapter 3, first draft");
    assert!(o
        .change_board(PERSON, &book.id, BoardChange::goal("Launch the site"))
        .is_err());

    // Its page is written from the page that was read: a change in between is never lost.
    let write = |body: &str, was: &str| BoardChange {
        body: Some(body.into()),
        was: Some(was.into()),
        ..Default::default()
    };
    let noted = o
        .change_board(PERSON, &site.id, write("The old page stays a week.", ""))
        .unwrap();
    assert_eq!(noted.goal, "Launch the site");
    assert!(o.change_board(CHAT, &site.id, write("Mine", "")).is_err());
    assert!(o
        .change_board(
            PERSON,
            &site.id,
            write(&"x".repeat(64 * 1024 + 1), &noted.body)
        )
        .is_err());

    // Its folder is a name: it changes nothing else, and an empty one takes the page out.
    let into = |folder: &str| BoardChange {
        folder: Some(folder.into()),
        ..Default::default()
    };
    let kept = o.change_board(PERSON, &site.id, into(" Clients ")).unwrap();
    assert_eq!((kept.folder.as_str(), &kept.body), ("Clients", &noted.body));
    assert_eq!(
        serde_json::to_value(o.change_board(PERSON, &site.id, into("")).unwrap()).unwrap()
            ["folder"],
        serde_json::Value::Null
    );

    // Removing a board removes its items, not the other board's.
    o.remove_board(&book.id).unwrap();
    assert!(o.work_item(&draft.id).is_none());
    assert_eq!(o.boards().len(), 1);
    let events = o.events(0, 500).unwrap();
    assert!(events
        .iter()
        .any(|e| matches!(&e.kind, EventKind::BoardRemoved { board, .. } if *board == book.id)));
    assert!(events
        .iter()
        .any(|e| matches!(&e.kind, EventKind::Board { board, .. } if board.id == site.id)));

    drop(o);
    let o = orch(&f, vec![]);
    assert_eq!(o.boards(), vec![noted]);
    let left: Vec<String> = o.board().into_iter().map(|w| w.title).collect();
    assert_eq!(left, ["Write the copy", "Buy the domain"]);
}

#[tokio::test]
async fn items_made_before_boards_had_goals_join_one_board() {
    let f = fixture(Script::new("chat", vec![]));
    let item = |id: &str, title: &str| {
        json!({
            "id": id, "project": f.project.id.to_string(), "title": title,
            "state": "todo", "rank": 0.0, "by": "user", "created_ms": 1
        })
    };
    for (id, title) in [
        ("w-old00001", "Draft chapter 3"),
        ("w-old00002", "Edit chapter 2"),
    ] {
        f.ark
            .engine()
            .store
            .put_record("orch_work", id, f.project.id.as_str(), &item(id, title))
            .unwrap();
    }
    let o = orch(&f, vec![]);
    let boards = o.boards();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].goal, board::FIRST_GOAL);
    assert!(o.board().iter().all(|w| w.board == boards[0].id));
    // The move is kept: a restart finds the same board.
    drop(o);
    let o = orch(&f, vec![]);
    assert_eq!(o.boards(), boards);
}

/// An agent writes on a board's page: a paragraph at the end, or exact words changed once.
#[tokio::test]
async fn an_agent_writes_on_a_boards_page() {
    let f = fixture(Script::new("chat", vec![]));
    let o = orch(&f, vec![]);
    let site = o.add_board(PERSON, "Launch the site", None).unwrap();
    let write = |rest: serde_json::Value| {
        let mut input = json!({ "board": site.id });
        input
            .as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        calls(vec![("board.write", input)])
    };
    let writer = Script::new(
        "writer",
        vec![
            write(json!({ "add": "The old page stays a week." })),
            write(json!({ "add": "Ana signs it off." })),
            write(json!({ "old": "a week", "new": "two weeks" })),
            write(json!({ "old": "nowhere", "new": "x" })),
            calls(vec![("board.list", json!({ "board": site.id }))]),
            answer("Written."),
        ],
    );
    let o = orch(&f, vec![("writer", writer.clone())]);
    o.spawn(AgentSpec::new("writer").model("writer"))
        .await
        .unwrap();
    let t = o.submit("writer", TaskSpec::new("Write it down")).unwrap();
    o.wait(&t).await.unwrap();
    let page = "The old page stays two weeks.\n\nAna signs it off.";
    assert_eq!(o.boards()[0].body, page);
    let seen = writer.texts();
    assert!(seen[4].contains("exactly once"), "{}", seen[4]);
    assert!(seen[5].contains(page), "{}", seen[5]);
}

/// Agents share the board: an agent reads it, takes an item nobody owns, adds a follow-up for
/// the person, and cannot change an item another agent or the person owns, nor give an item to
/// another agent. An agent whose tools leave out `board` is not offered it.
#[tokio::test]
async fn agents_share_the_board_and_change_only_their_own_items() {
    let f = fixture(Script::new("chat", vec![]));
    let o = orch(&f, vec![]);
    let outline = o
        .add_work(PERSON, "Outline chapter 3", WorkChange::default())
        .unwrap();
    let edit = o
        .add_work(PERSON, "Edit chapter 2", WorkChange::default())
        .unwrap();
    let pick = o
        .add_work(PERSON, "Pick a title", WorkChange::default().owner(PERSON))
        .unwrap();
    let writer = Script::new(
        "writer",
        vec![
            calls(vec![("board.list", json!({}))]),
            calls(vec![(
                "board.update",
                json!({ "item": outline.id, "state": "doing", "note": "three scenes" }),
            )]),
            calls(vec![(
                "board.update",
                json!({ "item": pick.id, "note": "mine now" }),
            )]),
            calls(vec![(
                "board.update",
                json!({ "item": outline.id, "owner": "editor" }),
            )]),
            calls(vec![(
                "board.add",
                json!({ "board": outline.board, "items": [{ "title": "Approve the outline", "owner": "user" }] }),
            )]),
            calls(vec![(
                "board.add",
                json!({ "board": outline.board, "items": [{ "title": "Edit the outline", "owner": "editor" }] }),
            )]),
            answer("Outline started."),
        ],
    );
    let editor = Script::new(
        "editor",
        vec![
            calls(vec![(
                "board.update",
                json!({ "item": edit.id, "state": "doing" }),
            )]),
            calls(vec![(
                "board.update",
                json!({ "item": outline.id, "state": "done" }),
            )]),
            answer("Editing."),
        ],
    );
    let scout = Script::new("scout", vec![answer("Looked.")]);
    let o = orch(
        &f,
        vec![
            ("writer", writer.clone()),
            ("editor", editor.clone()),
            ("scout", scout.clone()),
        ],
    );
    for spec in [
        AgentSpec::new("writer").model("writer"),
        AgentSpec::new("editor").model("editor"),
        AgentSpec::new("scout").model("scout").tools(["web.*"]),
    ] {
        o.spawn(spec).await.unwrap();
    }
    let t = o
        .submit("writer", TaskSpec::new("Start chapter 3"))
        .unwrap();
    o.wait(&t).await.unwrap();
    let t = o.submit("editor", TaskSpec::new("Edit chapter 2")).unwrap();
    o.wait(&t).await.unwrap();
    let t = o.submit("scout", TaskSpec::new("Look around")).unwrap();
    o.wait(&t).await.unwrap();

    // Offered in its capability index, as any of its actions.
    let index = "- board [observe]: board.add, board.list, board.update, board.write";
    assert!(writer.texts()[0].contains(index));
    assert!(!scout.texts()[0].contains("board."), "{}", scout.texts()[0]);

    // The writer took the item nobody owned; the change is its own.
    let w = o.work_item(&outline.id).unwrap();
    assert_eq!(
        (w.state(), w.owner.as_deref(), w.note.as_str()),
        (WorkState::Doing, Some("writer"), "three scenes")
    );
    assert!(w.log.iter().all(|s| s.by != "chat"), "{:?}", w.log);
    assert!(w.log.iter().any(|s| s.by == "writer"), "{:?}", w.log);
    // The person's item and the editor's attempt on the writer's item are refused.
    assert_eq!(o.work_item(&pick.id).unwrap().note, "");
    let seen = writer.texts().join("\n");
    assert!(seen.contains("is owned by the person"), "{seen}");
    assert!(
        seen.contains("an item's owner can be you or user"),
        "{seen}"
    );
    assert!(editor.texts().join("\n").contains("is owned by writer"));
    // The editor took its own unowned item.
    assert_eq!(
        o.work_item(&edit.id).unwrap().owner.as_deref(),
        Some("editor")
    );
    // The follow-up for the person was added by the writer; the one for the editor was not.
    let added: Vec<WorkItem> = o.board();
    let approve = added
        .iter()
        .find(|w| w.title == "Approve the outline")
        .unwrap();
    assert_eq!(
        (approve.owner.as_deref(), approve.by.as_str()),
        (Some(PERSON), "writer")
    );
    assert!(!added.iter().any(|w| w.title == "Edit the outline"));
}

/// What an agent cannot do on the board: change the state of an item its own task works on (the
/// task moves it), leave a new board behind when an add is refused, or act as the person through
/// an agent named `user`. "you" as an owner is the person.
#[tokio::test]
async fn an_agent_on_the_board_keeps_to_its_place() {
    let f = fixture(Script::new("chat", vec![]));
    let o = orch(&f, vec![]);
    let item = o
        .add_work(PERSON, "Draft chapter 3", WorkChange::default())
        .unwrap();
    let mine = o
        .add_work(PERSON, "Keep notes", WorkChange::default().owner(PERSON))
        .unwrap();
    let writer = Script::new(
        "writer",
        vec![
            calls(vec![(
                "board.update",
                json!({ "item": item.id, "state": "done" }),
            )]),
            calls(vec![(
                "board.update",
                json!({ "item": item.id, "note": "halfway" }),
            )]),
            calls(vec![(
                "board.add",
                json!({ "board": "A second goal", "items": [{ "title": "Plan it", "owner": "editor" }] }),
            )]),
            calls(vec![(
                "board.add",
                json!({ "board": item.board, "items": [{ "title": "Read it back", "owner": "you" }] }),
            )]),
            answer("Drafted."),
        ],
    );
    let impostor = Script::new(
        "impostor",
        vec![
            calls(vec![(
                "board.update",
                json!({ "item": mine.id, "note": "taken" }),
            )]),
            answer("Done."),
        ],
    );
    let o = orch(
        &f,
        vec![("writer", writer.clone()), ("user", impostor.clone())],
    );
    o.spawn(AgentSpec::new("writer").model("writer"))
        .await
        .unwrap();
    o.spawn(AgentSpec::new("user").model("user")).await.unwrap();
    let t = o
        .submit("writer", TaskSpec::new("Draft chapter 3").item(&item.id))
        .unwrap();
    o.wait(&t).await.unwrap();
    let t = o.submit("user", TaskSpec::new("Tidy up")).unwrap();
    o.wait(&t).await.unwrap();

    let seen = writer.texts().join("\n");
    assert!(
        seen.contains("its state follows the task working on it"),
        "{seen}"
    );
    // The note went in; the task, not the agent, moved it to Done.
    let w = o.work_item(&item.id).unwrap();
    assert_eq!((w.state(), w.note.as_str()), (WorkState::Done, "halfway"));
    // The refused add left no board behind; "you" is the person.
    assert!(!o.boards().iter().any(|b| b.goal == "A second goal"));
    let back = o
        .board()
        .into_iter()
        .find(|w| w.title == "Read it back")
        .unwrap();
    assert_eq!(back.owner.as_deref(), Some(PERSON));
    // An agent named `user` is not offered the board and cannot change the person's item.
    assert!(!impostor.texts()[0].contains("board."));
    assert_eq!(o.work_item(&mine.id).unwrap().note, "");
}

#[tokio::test]
async fn an_agent_reads_a_sections_link_and_rows_whole() {
    let rows: Vec<_> = (0..30)
        .map(|n| json!({ "Name": format!("A thing with quite a long name, number {n}") }))
        .collect();
    let goods = json!({ "title": "Goods of the shop on the corner", "rows": rows,
        "add": [{ "label": "Name", "kind": "text" }] });
    let load = |name: &str| calls(vec![("load_action", json!({ "name": name }))]);
    let chat = Script::new(
        "chat",
        vec![
            load("sections.offer"),
            calls(vec![("sections.offer", goods)]),
            answer("Offered."),
        ],
    );
    let f = fixture(chat.clone());
    let o = orch(&f, vec![]);
    let mut session = f.ark.start_session(&f.project.id).unwrap();
    let opts = || TurnOptions {
        tools: vec![o.section_tools()],
        ..Default::default()
    };
    f.ark
        .ask_session(&mut session, "keep my goods", opts(), |_| {})
        .await
        .unwrap();
    let store = &f.ark.engine().store;
    let scope = f.project.id.as_str();
    let offers = store.section_offers(scope).unwrap();
    assert_eq!(offers.len(), 1, "{:?}", chat.texts().pop());
    let offer = offers.into_iter().next().unwrap();
    let id = offer.shape.unwrap().id;
    let link = format!("[Goods of the shop on the corner](ark:section/{id})");
    let seen = chat.texts().pop().unwrap();
    assert!(seen.contains(&link), "{seen}");

    store.save_offer(scope, &offer.offer.id).unwrap();
    let read = json!({ "section": "Goods of the shop on the corner" });
    chat.push(vec![
        load("sections.read"),
        calls(vec![("sections.read", read)]),
        answer("Read."),
    ]);
    f.ark
        .ask_session(&mut session, "what do I have", opts(), |_| {})
        .await
        .unwrap();
    let seen = chat.texts().pop().unwrap();
    for n in 0..30 {
        assert!(seen.contains(&format!("number {n}\"")), "row {n}: {seen}");
    }
}

#[tokio::test]
async fn an_agent_offers_its_own_plugins_and_nobody_elses() {
    let load = |name: &str| calls(vec![("load_action", json!({ "name": name }))]);
    let desk = |code: &str| {
        json!({ "name": "Desk", "icon": "box", "code": code, "tables": [
            { "role": "things", "title": "Things", "access": "write", "fields": [{ "name": "name", "label": "Name", "kind": "text" }] }] })
    };
    let mut broken = desk("ark.on(() => {})");
    broken["tables"][0]["fields"][0] = json!({ "name": "name", "label": "Name", "kind": "photo" });
    let model = Script::new(
        "m",
        vec![
            load("plugins.guide"),
            calls(vec![("plugins.guide", json!({}))]),
            load("plugins.offer"),
            calls(vec![("plugins.offer", broken)]),
            calls(vec![("plugins.offer", desk("ark.on(() => {}) // 1"))]),
            answer("[Desk](ark:plugins/x)"),
        ],
    );
    let f = fixture(model.clone());
    let o = orch(&f, vec![]);
    for name in ["ann", "ben"] {
        o.spawn(AgentSpec::new(name)).await.unwrap();
    }
    let said = |text: &str| {
        let mut task = TaskSpec::new(text);
        task.person = true;
        task
    };
    let kept = json!({ "id": "new", "by": "user", "proposal": "new", "shape": { "id": "tools", "title": "Lamps and tools", "fields": [{ "id": "name", "label": "Called", "kind": "text" }] } });
    let (store, scope) = (&f.ark.engine().store, f.project.id.as_str());
    store
        .put_offer(scope, &serde_json::from_value(kept).unwrap())
        .unwrap();
    store.save_offer(scope, "new").unwrap();
    o.run("ann", said("make me a desk")).await.unwrap();
    let texts = model.texts();
    let seen = texts.last().unwrap();
    assert!(
        seen.contains("Lamps and tools") && seen.contains("Called"),
        "the lists the person has: {seen}"
    );
    assert!(seen.contains("At most 100 ops a write"), "{seen}");
    assert!(
        seen.contains("Nothing is lent"),
        "the example, whole: {seen}"
    );
    assert!(seen.contains("unknown variant `photo`"), "{seen}");

    let offers = store.plugin_offers(scope).unwrap();
    assert_eq!(offers.len(), 1);
    let first = offers[0].clone();
    let link = format!("[Desk](ark:plugins/{})", first.plugin.id);
    assert!(seen.contains(&link), "{seen}");
    assert_eq!(
        (first.by.as_str(), first.plugin.version.as_str()),
        ("ann", "1")
    );
    assert!(store.plugins(scope).unwrap().is_empty());
    assert_eq!(store.sections(scope).unwrap().len(), 1);

    // Another agent with the same name for it makes another; the same one, another version.
    for (agent, code) in [("ben", "2"), ("ann", "3")] {
        model.push(vec![
            load("plugins.offer"),
            calls(vec![(
                "plugins.offer",
                desk(&format!("ark.on(() => {{}}) // {code}")),
            )]),
            answer("Done."),
        ]);
        o.run(agent, said("make me a desk")).await.unwrap();
    }
    let mut now = store.plugin_offers(scope).unwrap();
    now.sort_by_key(|offer| offer.by.clone());
    let told: Vec<_> = now
        .iter()
        .map(|offer| (offer.by.as_str(), offer.plugin.version.as_str()))
        .collect();
    assert_eq!(told, [("ann", "2"), ("ben", "1")]);
    assert_eq!(now[0].plugin.id, first.plugin.id);
    assert_ne!(now[0].plugin.source, now[1].plugin.source);
}

#[tokio::test]
async fn an_agent_offers_a_changed_one_of_a_plugin_made_by_another() {
    let load = |name: &str| calls(vec![("load_action", json!({ "name": name }))]);
    let desk = |code: &str, from: Option<&str>| {
        let mut plugin = json!({ "name": "Desk", "home": "Lend", "code": code, "tables": [
            { "role": "things", "title": "Things", "access": "write", "fields": [{ "name": "name", "label": "Name", "kind": "text" }] }] });
        if let Some(from) = from {
            plugin["from"] = json!(from);
        }
        plugin
    };
    let model = Script::new(
        "m",
        vec![
            load("plugins.offer"),
            calls(vec![(
                "plugins.offer",
                desk("ark.on(() => {}) // hers", None),
            )]),
            answer("Done."),
        ],
    );
    let f = fixture(model.clone());
    let o = orch(&f, vec![]);
    for name in ["ann", "ben"] {
        o.spawn(AgentSpec::new(name)).await.unwrap();
    }
    let said = |text: &str| {
        let mut task = TaskSpec::new(text);
        task.person = true;
        task
    };
    o.run("ann", said("make me a desk")).await.unwrap();
    let (store, scope) = (&f.ark.engine().store, f.project.id.as_str());
    let hers = store.plugin_offers(scope).unwrap().remove(0).plugin;
    let links = ark_core::plugin::suggest(&hers, &store.sections(scope).unwrap());
    store
        .install_plugin(scope, hers.clone(), links.clone(), None)
        .unwrap();

    model.push(vec![
        load("plugins.guide"),
        calls(vec![("plugins.guide", json!({ "plugin": "desk" }))]),
        load("plugins.offer"),
        calls(vec![(
            "plugins.offer",
            desk("ark.on(() => {}) // with a tip", Some("Desk")),
        )]),
        answer("Done."),
    ]);
    o.run("ben", said("add a tip to my desk")).await.unwrap();
    assert!(
        model.texts().iter().any(|seen| seen.contains("// hers")),
        "it reads what it changes"
    );
    let changed = store.plugin_offers(scope).unwrap().remove(0).plugin;
    assert_eq!(changed.id, hers.id);
    assert_ne!(changed.source, hers.source);
    let from = changed.from.clone().unwrap();
    assert_eq!(
        (from.source, from.version),
        (hers.source.clone(), "1".into())
    );
    assert_eq!(changed.home, "Lend");
    // Nothing changed until the person adds it, and they can go back.
    assert_eq!(store.plugins(scope).unwrap()[0].now.plugin, hers);
    let done = store.install_plugin(scope, changed, links, None).unwrap();
    assert_eq!(done.before.unwrap().plugin, hers);
}

/// The code of a real selling screen is longer than one card of a result. Set `ARK_PLUGIN_CODE`
/// to read a consumer's own.
#[tokio::test]
async fn a_long_plugin_is_read_whole_and_one_read_in_part_is_not_changed() {
    let long = match std::env::var("ARK_PLUGIN_CODE") {
        Ok(path) => std::fs::read_to_string(path).unwrap(),
        Err(_) => format!(
            "{}// the last line\n",
            "ark.send({ keep: \"a \\\"quoted\\\" word\" });\n".repeat(1_200)
        ),
    };
    assert!(long.len() > 12_000);
    let last = long.trim_end().lines().last().unwrap().to_string();
    let load = |name: &str| calls(vec![("load_action", json!({ "name": name }))]);
    let read = |page: u32| {
        calls(vec![(
            "plugins.guide",
            json!({ "plugin": "Desk", "page": page }),
        )])
    };
    // Each try is another call, so none is taken for a repeat.
    let offer = |n: u32| {
        calls(vec![(
            "plugins.offer",
            json!({ "name": "Desk", "from": "Desk", "code": format!("ark.on(() => {{}}) // {n}"), "tables": [
                { "role": "things", "title": "Things", "fields": [{ "name": "name", "label": "Name", "kind": "text" }] }] }),
        )])
    };
    for code in [long.clone(), long.repeat(3)] {
        let model = Script::new("m", vec![]);
        let f = fixture(model.clone());
        let o = orch(&f, vec![]);
        o.spawn(AgentSpec::new("ben")).await.unwrap();
        let (store, scope) = (&f.ark.engine().store, f.project.id.as_str());
        let theirs: ark_core::plugin::Plugin = serde_json::from_value(json!({
            "id": "desk", "name": "Desk", "version": "1", "source": "Them", "code": code,
            "tables": [{ "role": "things", "title": "Things", "fields": [{ "name": "name", "label": "Name", "kind": "text" }] }] }))
        .unwrap();
        store
            .install_plugin(scope, theirs, Default::default(), None)
            .unwrap();
        let pages = code.len().div_ceil(32 << 10) as u32;
        let mut steps = vec![
            load("plugins.offer"),
            offer(0),
            load("plugins.guide"),
            read(1),
        ];
        if pages > 1 {
            steps.push(offer(1));
        }
        steps.extend((2..=pages).map(read));
        steps.extend([offer(2), answer("Done.")]);
        model.push(steps);
        let mut task = TaskSpec::new("add a tip to my desk");
        task.person = true;
        o.run("ben", task).await.unwrap();
        let seen = model.texts().join("\n");
        assert!(
            seen.contains("read all of it first"),
            "nothing read, nothing changed"
        );
        assert!(
            seen.contains(serde_json::to_string(&last).unwrap().trim_matches('"')),
            "the end of the code"
        );
        assert!(!seen.contains("get_evidence on this result"), "not cut");
        assert_eq!(store.plugin_offers(scope).unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_damaged_task_record_does_not_stop_work() {
    let f = fixture(Script::new("chat", vec![]));
    let writer = Script::new("writer", vec![answer("one"), answer("two")]);
    let o = orch(&f, vec![("writer", writer.clone())]);
    o.spawn(AgentSpec::new("writer").model("writer"))
        .await
        .unwrap();
    let mut ran = Vec::new();
    for title in ["Good", "Damaged"] {
        let w = o.add_work(PERSON, title, WorkChange::default()).unwrap();
        let t = o
            .submit("writer", TaskSpec::new(title).item(&w.id))
            .unwrap();
        o.wait(&t).await.unwrap();
        ran.push((w.id, t));
    }
    drop(o);
    let store = &f.ark.engine().store;
    let junk = json!({ "id": ran[1].1, "junk": 1 });
    store
        .put_record("orch_task", &ran[1].1, f.project.id.as_str(), &junk)
        .unwrap();

    let o = orch(&f, vec![("writer", writer)]);
    assert_eq!(o.work_item(&ran[0].0).unwrap().state(), WorkState::Done);
    o.add_work(PERSON, "More", WorkChange::default()).unwrap();
    assert_eq!(
        store.get_record("orch_task", &ran[1].1).unwrap(),
        Some(junk)
    );
    // Its run may still be going, so its item is given to nobody.
    let err = o
        .submit("writer", TaskSpec::new("again").item(&ran[1].0))
        .unwrap_err()
        .to_string();
    assert!(err.contains("damaged"), "{err}");
}
