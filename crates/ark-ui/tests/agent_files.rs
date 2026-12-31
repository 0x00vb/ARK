//! Files in an agent's chat resolve in that agent's own folder (ADR 0124): a chat's file
//! location names the chat, and the host reads, lists, uploads and watches in the folder of the
//! agent whose chat it is. Anything that is not an agent chat of the location's project keeps
//! the refusal.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use base64::Engine as _;
use serde_json::{json, Value};

struct Notes;

#[async_trait::async_trait]
impl Adapter for Notes {
    fn name(&self) -> &str {
        "notes"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "notes.jot",
            "jot a line in the working folder",
            RiskTier::Read,
        )]
    }
    async fn run(&self, _: &str, _: Value, ctx: &RunCtx<'_>) -> ark_tools::Result<ActionOutput> {
        let dir = ctx.workspace.clone().expect("a working folder");
        std::fs::write(dir.join("jot.md"), "a line\n").unwrap();
        Ok(ActionOutput::json(json!({ "ok": true })))
    }
}

fn model() -> Arc<MockProvider> {
    let written = std::sync::Mutex::new(std::collections::HashSet::new());
    Arc::new(MockProvider::new("m", vec![]).with_fallback(move |req| {
        let called = req.messages.iter().any(|m| m.tool_call_id.is_some());
        let jot = req
            .messages
            .iter()
            .any(|m| m.content.contains("jot it down"));
        // "make main.txt say <word>": each word is written once, then the answer.
        let asked = |word: &str| {
            let want = format!("make main.txt say {word}");
            req.messages.iter().any(|m| m.content.contains(&want))
        };
        let write = ["three", "two"]
            .into_iter()
            .find(|word| asked(word))
            .filter(|word| written.lock().unwrap().insert(*word));
        if let Some(word) = write {
            Completion {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: format!("w-{word}"),
                    name: "files.write".into(),
                    arguments: json!({ "path": "main.txt", "text": format!("{word}\n") }),
                }],
                usage: Usage::default(),
            }
        } else if jot && !called {
            Completion {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: "c".into(),
                    name: "notes.jot".into(),
                    arguments: json!({}),
                }],
                usage: Usage::default(),
            }
        } else {
            Completion {
                content: "Done.".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            }
        }
    }))
}

async fn open(dir: &Path) -> Arc<Host> {
    let provider: Arc<dyn ark_model::Provider> = model();
    let ark = Ark::builder()
        .store_root(dir)
        .tool(Arc::new(Notes))
        .files(true)
        .allow_mutate(true)
        .profile(
            AgentProfile::builder()
                .core_actions(["notes.jot", "files.write"])
                .build(),
        )
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let app = App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
        Ok(Orchestrator::builder(ark, project)
            .approvals(gate)
            .build()?)
    });
    ArkUi::new(app).open().await.unwrap().0
}

async fn window(host: &Arc<Host>) -> Value {
    host.call("summary", json!({})).await.unwrap()["location"].clone()
}

async fn project_call(host: &Arc<Host>, operation: &str, input: Value) -> anyhow::Result<Value> {
    let location = window(host).await;
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "project", "id": "" },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
}

/// A new agent with its own folder (when `folder`), and a new chat of it. The chat's file
/// location is the window's, naming that chat.
async fn agent_chat(host: &Arc<Host>, name: &str, folder: Option<&Path>) -> Value {
    project_call(
        host,
        "spawn_agent",
        json!({ "spec": { "name": name, "allow_mutate": true } }),
    )
    .await
    .unwrap();
    if let Some(folder) = folder {
        let project = window(host).await["project"].clone();
        host.call(
            "agent_folder",
            json!({ "agent": name, "project": project, "path": folder }),
        )
        .await
        .unwrap();
    }
    let started = project_call(host, "agent_conversation_start", json!({ "agent": name }))
        .await
        .unwrap();
    at(
        &window(host).await,
        started["conversation"].as_str().unwrap(),
    )
}

fn at(location: &Value, session: &str) -> Value {
    let mut location = location.clone();
    location["session"] = json!(session);
    location
}

async fn file_op(
    host: &Arc<Host>,
    location: &Value,
    operation: &str,
    id: &str,
    input: Value,
) -> anyhow::Result<Value> {
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "file", "id": id },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
}

fn folder(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::canonicalize(path).unwrap()
}

async fn until(what: &str, mut f: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_of_an_agent_chat_open_list_and_upload_in_the_agents_folder() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "ec");
    let host = open(&dir.path().join("store")).await;
    std::fs::write(own.join("clients.csv"), "name,city\nAda,London\n").unwrap();
    let chat = agent_chat(&host, "scout", Some(&own)).await;

    let read = file_op(&host, &chat, "file_read", "clients.csv", json!({}))
        .await
        .unwrap();
    assert_eq!(read["kind"], "sheet", "{read}");

    let listed = file_op(&host, &chat, "files", "", json!({})).await.unwrap();
    assert_eq!(listed["root"], json!(own), "{listed}");
    assert!(listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["path"] == "clients.csv"));

    let upload = "up-agent-chat-1";
    let data = base64::engine::general_purpose::STANDARD.encode("a,b\n1,2\n");
    file_op(
        &host,
        &chat,
        "upload_parts",
        "",
        json!({ "upload": upload, "parts": [] }),
    )
    .await
    .unwrap();
    file_op(
        &host,
        &chat,
        "upload_parts",
        "",
        json!({ "upload": upload, "parts": [{ "path": "orders.csv", "offset": 0, "data": data }] }),
    )
    .await
    .unwrap();
    let added = file_op(&host, &chat, "upload_add", "", json!({ "upload": upload }))
        .await
        .unwrap();
    assert_eq!(added["added"], json!(["orders.csv"]), "{added}");
    assert!(
        own.join("orders.csv").is_file(),
        "the upload landed in the agent's folder"
    );
    let top = host.call("summary", json!({})).await.unwrap()["project"]["workspace"]
        .as_str()
        .map(PathBuf::from);
    if let Some(top) = top {
        assert!(!top.join("orders.csv").exists(), "not in the top folder");
    }

    let hello = host.call("hello", json!({})).await.unwrap();
    assert_eq!(hello["agent_chat_files"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_without_a_folder_works_in_the_project_folder() {
    let dir = tempfile::tempdir().unwrap();
    let top = folder(dir.path(), "top");
    let host = open(&dir.path().join("store")).await;
    let window_location = window(&host).await;
    host.call(
        "resource",
        json!({
            "ref": { "location": window_location, "kind": "project", "id": "" },
            "operation": { "kind": "workspace", "input": { "path": top } },
        }),
    )
    .await
    .unwrap();
    std::fs::write(top.join("plan.md"), "plan\n").unwrap();
    let chat = agent_chat(&host, "plain", None).await;
    let read = file_op(&host, &chat, "file_read", "plan.md", json!({}))
        .await
        .unwrap();
    assert_eq!(read["text"], "plan\n", "{read}");
    let listed = file_op(&host, &chat, "files", "", json!({})).await.unwrap();
    assert_eq!(listed["root"], json!(top));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_agent_chat_of_the_locations_project_names_an_agent_folder() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "own");
    let host = open(&dir.path().join("store")).await;
    std::fs::write(own.join("secret.txt"), "own\n").unwrap();
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    let read = |location: &Value| {
        let (host, location) = (host.clone(), location.clone());
        async move {
            file_op(&host, &location, "file_read", "secret.txt", json!({}))
                .await
                .map_err(|e| e.to_string())
        }
    };
    assert!(read(&chat).await.is_ok());

    // A chat of another project, with an agent of its own, names nothing here.
    let first = window(&host).await;
    host.call("add_project", json!({ "name": "Second" }))
        .await
        .unwrap();
    let second = window(&host).await;
    let foreign = agent_chat(&host, "other", Some(&folder(dir.path(), "foreign"))).await;
    std::fs::write(dir.path().join("foreign/secret.txt"), "foreign\n").unwrap();
    host.call("open_project", json!({ "id": first["project"] }))
        .await
        .unwrap();
    let crossed = at(&first, foreign["session"].as_str().unwrap());
    let e = read(&crossed).await.unwrap_err();
    assert!(e.contains("does not match"), "{e}");
    let again = at(&second, foreign["session"].as_str().unwrap());
    assert!(read(&again).await.is_ok(), "its own project still reads it");

    // A chat that does not exist, a runtime that is not this one.
    let e = read(&at(&first, "no-such-chat")).await.unwrap_err();
    assert!(e.contains("no chat"), "{e}");
    let mut elsewhere = chat.clone();
    elsewhere["runtime"] = json!("another-runtime");
    let e = read(&elsewhere).await.unwrap_err();
    assert!(
        e.contains("no linked chat owns") || e.contains("another runtime"),
        "{e}"
    );

    // A work item's conversation in the agent's scope is not a chat of it.
    let store = ark_store::Store::open(dir.path().join("store")).unwrap();
    let id = chat["session"].as_str().unwrap();
    let mut record = store.get_session(id).unwrap().unwrap();
    for field in [
        ("work_item", json!("item-1")),
        ("execution_scope", json!("some-project")),
        ("execution_managed", json!(true)),
    ] {
        let original = record.clone();
        record[field.0] = field.1;
        let scope = ProjectId(record["project"].as_str().unwrap().to_string());
        store.put_session(id, &scope, &record).unwrap();
        let e = read(&chat).await.unwrap_err();
        assert!(e.contains("does not match"), "{}: {e}", field.0);
        store.put_session(id, &scope, &original).unwrap();
        record = original;
    }
    assert!(read(&chat).await.is_ok(), "restored");

    // An agent that was ended has no chat to read files for.
    project_call(&host, "terminate_agent", json!({ "agent": "scout" }))
        .await
        .unwrap();
    let e = read(&chat).await.unwrap_err();
    assert!(e.contains("does not match"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_in_an_agent_chat_refreshes_the_views_of_that_chat() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "own");
    let host = open(&dir.path().join("store")).await;
    std::fs::write(own.join("notes.md"), "one\n").unwrap();
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    file_op(&host, &chat, "file_read", "notes.md", json!({}))
        .await
        .unwrap();
    let mut events = host.subscribe();
    file_op(
        &host,
        &chat,
        "file_write",
        "notes.md",
        json!({ "text": "two\n" }),
    )
    .await
    .unwrap();
    let mut seen = false;
    until("a files_changed event for the chat", async || {
        while let Ok(event) = events.try_recv() {
            if event["kind"] == "files_changed" && event["ref"]["location"] == chat {
                seen = true;
            }
        }
        seen
    })
    .await;
    assert_eq!(
        std::fs::read_to_string(own.join("notes.md")).unwrap(),
        "two\n"
    );

    // What the agent itself writes in its turn is in the folder the chat reads.
    let task = project_call(
        &host,
        "submit_task",
        json!({ "agent": "scout", "task": { "objective": "jot it down", "thread": chat["session"] } }),
    )
    .await
    .unwrap();
    assert!(task["task"].is_string());
    until("the agent's jot", async || own.join("jot.md").is_file()).await;
    let read = file_op(&host, &chat, "file_read", "jot.md", json!({}))
        .await
        .unwrap();
    assert_eq!(read["text"], "a line\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_not_in_the_agents_folder_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "ec");
    let host = open(&dir.path().join("store")).await;
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    for (operation, id) in [
        ("file_read", "04-client-crm.xlsx"),
        ("file_media", "logo.png"),
        ("file_version", "brand/BRAND-GUIDE.md"),
        ("file_open", "dist/report.pdf"),
    ] {
        let e = file_op(&host, &chat, operation, id, json!({}))
            .await
            .unwrap_err()
            .to_string();
        let name = id.rsplit('/').next().unwrap();
        assert_eq!(e, format!("{name} is not in ec"), "{operation}: {e}");
    }
}

async fn artifact_op(
    host: &Arc<Host>,
    location: &Value,
    operation: &str,
    id: &str,
) -> anyhow::Result<Value> {
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "artifact", "id": id },
            "operation": { "kind": operation, "input": { "id": id } },
        }),
    )
    .await
}

/// One turn of `scout` in `chat` that writes `word` into main.txt. Returns the version kept of
/// the file as it was before, as the chat's page reads it from the turn.
async fn turn_writing(host: &Arc<Host>, chat: &Value, word: &str) -> String {
    let sent = project_call(
        host,
        "submit_task",
        json!({ "agent": "scout", "task": {
            "objective": format!("make main.txt say {word}"), "thread": chat["session"] } }),
    )
    .await
    .unwrap();
    let mut before = None;
    until("the turn's write", async || {
        let task = project_call(host, "task", json!({ "task": sent["task"] }))
            .await
            .unwrap();
        before = task["feed"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row["activity"]["before"].as_array().into_iter().flatten())
            .find(|kept| kept["path"] == "main.txt")
            .and_then(|kept| kept["artifact"].as_str().map(str::to_string));
        task["task"]["state"] == "done" && before.is_some()
    })
    .await;
    before.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_changes_of_an_agent_chat_are_read_and_put_back_also_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "own");
    let store = dir.path().join("store");
    let host = open(&store).await;
    std::fs::write(own.join("main.txt"), "one\n").unwrap();
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    let before = turn_writing(&host, &chat, "two").await;
    let file = |name: &str| std::fs::read_to_string(own.join(name)).unwrap();
    assert_eq!(file("main.txt"), "two\n");

    let read = artifact_op(&host, &chat, "artifact", &before)
        .await
        .unwrap();
    assert_eq!(read["text"], "one\n", "{read}");

    // A second turn in the same chat, as a comment on a line asks for.
    let second = turn_writing(&host, &chat, "three").await;
    let read = artifact_op(&host, &chat, "artifact", &second)
        .await
        .unwrap();
    assert_eq!(read["text"], "two\n", "{read}");

    let again = open(&store).await;
    let read = artifact_op(&again, &chat, "artifact", &second)
        .await
        .unwrap();
    assert_eq!(read["text"], "two\n", "after a restart: {read}");
    let restore = |input: Value| file_op(&again, &chat, "file_restore", "", input);
    let kept = artifact_op(&again, &chat, "artifacts", "").await;
    assert!(
        kept.unwrap_err().to_string().contains("does not match"),
        "one version by id, never the list"
    );
    let done = restore(json!({ "artifact": second, "force": true }))
        .await
        .unwrap();
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(file("main.txt"), "two\n");
    let undo = done["undo"].clone();
    let done = restore(json!({ "artifact": undo, "expect": second }))
        .await
        .unwrap();
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(file("main.txt"), "three\n", "undone");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_chat_reads_no_kept_version_of_a_project_it_is_not_part_of() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "own");
    let host = open(&dir.path().join("store")).await;
    std::fs::write(own.join("main.txt"), "one\n").unwrap();
    let first = window(&host).await;
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    let before = turn_writing(&host, &chat, "two").await;

    host.call("add_project", json!({ "name": "Second" }))
        .await
        .unwrap();
    let second = window(&host).await;
    // From the other project: its own chat finds no such version, and this agent's chat is
    // refused under its location.
    let e = artifact_op(&host, &second, "artifact", &before)
        .await
        .unwrap_err()
        .to_string();
    assert!(!e.contains("one"), "{e}");
    let crossed = at(&second, chat["session"].as_str().unwrap());
    let e = artifact_op(&host, &crossed, "artifact", &before)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("does not match"), "{e}");
    // A chat of this project keeps reading nothing of the other one through the agent.
    let other = agent_chat(&host, "other", Some(&folder(dir.path(), "foreign"))).await;
    let crossed = at(&first, other["session"].as_str().unwrap());
    let e = artifact_op(&host, &crossed, "artifact", &before)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("does not match"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_files_and_their_kept_versions_may_name_an_agent_chat() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(&dir.path().join("store")).await;
    let chat = agent_chat(&host, "scout", Some(&folder(dir.path(), "own"))).await;
    for (kind, operation) in [
        ("project", "agents"),
        ("project", "agent_conversations"),
        ("terminal", "terminal_open"),
        ("artifact", "artifacts"),
    ] {
        let e = host
            .call(
                "resource",
                json!({
                    "ref": { "location": chat, "kind": kind, "id": "" },
                    "operation": { "kind": operation, "input": { "agent": "scout" } },
                }),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("does not match"), "{kind} {operation}: {e}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_agents_chat_and_a_chat_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "own");
    let store = dir.path().join("store");
    let host = open(&store).await;
    std::fs::write(own.join("notes.md"), "kept\n").unwrap();
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    project_call(
        &host,
        "submit_task",
        json!({ "agent": "scout", "task": { "objective": "hello", "thread": chat["session"] } }),
    )
    .await
    .unwrap();
    let id = chat["session"].as_str().unwrap();
    let turns = ark_store::Store::open(&store).unwrap();
    until("the chat to hold a turn", async || {
        turns.get_session(id).unwrap().unwrap()["turn_count"] == 1
    })
    .await;

    // A chat that already ran a turn, read by a runtime started again on the same store.
    let again = open(&store).await;
    let read = file_op(&again, &chat, "file_read", "notes.md", json!({}))
        .await
        .unwrap();
    assert_eq!(read["text"], "kept\n");

    // The agent's record is gone: its chat names no folder.
    let project = chat["project"].as_str().unwrap();
    assert!(turns
        .delete_record("orch_agent", &format!("{project}/scout"))
        .unwrap());
    let e = file_op(&again, &chat, "file_read", "notes.md", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("does not match"), "{e}");
}

/// A project mirrored from a joined runtime (ARK Cloud) can also hold this computer's own
/// agents. The Terminal of such an agent opens here, in its folder: the project's other place
/// is not asked, also when it does not answer.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_of_a_local_agent_in_a_mirrored_project_opens_here_in_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "own");
    let store = dir.path().join("store");
    let host = open(&store).await;
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    let project = chat["project"].as_str().unwrap().to_string();
    ark_store::Store::open(&store)
        .unwrap()
        .put_record(
            "held_chat",
            "anchor",
            &project,
            &json!({ "session": "anchor", "place": "ARK Cloud", "runtime": "cloud",
                     "project": project, "remote_project": "theirs", "mirror": true }),
        )
        .unwrap();

    let open_for = |agent: &str, place: &str| {
        json!({ "project": project, "agent": agent, "place": place, "here": "This computer",
                "cols": 80, "rows": 24 })
    };
    {
        let opened = host
            .call("project_terminal_open", open_for("scout", ""))
            .await
            .unwrap();
        assert_eq!(opened["place"], "This computer");
        host.call(
            "resource",
            json!({ "ref": opened["ref"], "operation": { "kind": "terminal_write",
                    "input": { "data": "pwd -P\n", "sequence": 1 } } }),
        )
        .await
        .unwrap();
        let mut seen = String::new();
        until("the shell to print its folder", async || {
            let read = host
                .call(
                    "resource",
                    json!({ "ref": opened["ref"], "operation": { "kind": "terminal_read",
                            "input": { "generation": opened["generation"], "after": 0 } } }),
                )
                .await
                .unwrap();
            seen = read["data"].as_str().unwrap_or("").to_string();
            seen.contains(own.to_str().unwrap())
        })
        .await;
        host.call(
            "resource",
            json!({ "ref": opened["ref"], "operation": { "kind": "terminal_close", "input": {} } }),
        )
        .await
        .unwrap();
    }

    // An agent of this computer without a folder of its own: the project's folder is on the
    // other computer, so it says what to do here.
    project_call(
        &host,
        "spawn_agent",
        json!({ "spec": { "name": "helper" } }),
    )
    .await
    .unwrap();
    let e = host
        .call("project_terminal_open", open_for("helper", ""))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(e, "choose a folder for helper first");

    // Without an agent of this computer, or asked for the other place, the project's shell is
    // still its home's.
    for (agent, place) in [("", ""), ("nobody", ""), ("scout", "ARK Cloud")] {
        let e = host
            .call("project_terminal_open", open_for(agent, place))
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(e, "ARK Cloud is not set up here", "{agent} {place}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_documents_of_a_project_are_its_own_and_its_agents_and_each_opens() {
    let dir = tempfile::tempdir().unwrap();
    let own = folder(dir.path(), "ec");
    let host = open(&dir.path().join("store")).await;
    let chat = agent_chat(&host, "scout", Some(&own)).await;
    let top = file_op(&host, &window(&host).await, "files", "", json!({}))
        .await
        .unwrap()["root"]
        .clone();
    std::fs::write(own.join("clients.csv"), "name\nAda\n").unwrap();
    std::fs::write(own.join("script.rs"), "fn main() {}").unwrap();
    std::fs::write(Path::new(top.as_str().unwrap()).join("offer.csv"), "a\n1\n").unwrap();

    let ask = async |search: &str| {
        host.call(
            "folder_documents",
            json!({ "project": chat["project"], "search": search }),
        )
        .await
        .unwrap()
    };
    let all = ask("").await;
    let listed = all["documents"].as_array().unwrap();
    assert_eq!(listed.len(), 2, "{all}");
    for document in listed {
        let mut location = chat.clone();
        location["session"] = document["session"].clone();
        let path = document["path"].as_str().unwrap();
        let read = file_op(&host, &location, "file_read", path, json!({})).await;
        assert_eq!(read.unwrap()["kind"], "sheet", "{document}");
    }
    let folder = Path::new(top.as_str().unwrap()).join("designs");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("shop.html"), "<h1>Shop</h1>").unwrap();
    let designs = host
        .call(
            "folder_documents",
            json!({ "project": chat["project"], "search": "", "designs": true }),
        )
        .await
        .unwrap();
    assert_eq!(designs["documents"][0]["path"], "designs/shop.html");
    assert_eq!(
        designs["documents"].as_array().unwrap().len(),
        1,
        "{designs}"
    );
    let found = ask("CLIENTS").await;
    assert_eq!(found["documents"][0]["path"], "clients.csv", "{found}");
    assert_eq!(found["documents"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_project_where_nobody_chatted_shows_its_documents_and_opens_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let ark = Ark::builder().store_root(&store).provider(model()).build();
    let project = json!(ark.unwrap().create_project("Shop", "").unwrap().id);
    let host = open(&store).await;
    let sections = json!({ "project": project, "op": "list" });
    let chat = host.call("folder_sections", sections).await.unwrap()["chat"].clone();
    let mut location = at(&window(&host).await, chat.as_str().unwrap());
    location["project"] = project.clone();
    let text = json!({ "text": "# Offer" });
    file_op(&host, &location, "file_write", "offer.md", text)
        .await
        .unwrap();

    let ask = json!({ "project": project, "search": "" });
    let found = host.call("folder_documents", ask).await.unwrap();
    assert_eq!(found["documents"][0]["path"], "offer.md", "{found}");
    assert_eq!(found["documents"][0]["session"], chat, "one chat, not two");
    let ark = Ark::builder().store_root(&store).provider(model()).build();
    let stored = ark.unwrap().engine().store.list_sessions(None).unwrap();
    assert_eq!(stored, Vec::<Value>::new(), "nothing was said, no chat");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_asked_for_by_its_id_names_its_agent() {
    let dir = tempfile::tempdir().unwrap();
    let host = open(&dir.path().join("store")).await;
    let first = agent_chat(&host, "Mia", None).await;
    let whose = |id: Value| {
        let host = host.clone();
        async move {
            host.call("session_agent", json!({ "session": id }))
                .await
                .unwrap()
        }
    };
    let mia = whose(first["session"].clone()).await;
    assert_eq!(mia["agent"], "Mia");
    assert_eq!(mia["project"], first["project"]);
    let plain = host.call("new_session", json!({})).await.unwrap()["session"]["id"].clone();
    assert_eq!(whose(plain).await, Value::Null);
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_window_reads_an_agents_own_copy_and_brings_it() {
    let dir = tempfile::tempdir().unwrap();
    let shop = folder(dir.path(), "shop");
    git(&shop, &["init", "-q", "-b", "main"]);
    git(&shop, &["config", "user.name", "Ana"]);
    git(&shop, &["config", "user.email", "ana@example.com"]);
    std::fs::write(shop.join("cart.md"), "one\n").unwrap();
    git(&shop, &["add", "-A"]);
    git(&shop, &["commit", "-q", "-m", "start"]);
    let store = dir.path().join("store");
    let host = open(&store).await;
    let chat = agent_chat(&host, "scout", Some(&shop)).await;
    let session = chat["session"].clone();
    let look = json!({ "agent": "scout", "session": session, "copy": true, "diffs": true });

    let alone = project_call(&host, "agent_folder", look.clone())
        .await
        .unwrap();
    assert_eq!(alone["copy"], Value::Null, "{alone}");

    let agents = project_call(&host, "agents", json!({})).await.unwrap();
    let scope = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "scout")
        .and_then(|a| a["scope"].as_str())
        .unwrap_or_else(|| panic!("{agents}"))
        .to_string();
    let copy = ark_sdk::prelude::ark_runtime::own_copy::make(
        &std::fs::canonicalize(&store).unwrap().join("copies"),
        &ark_sdk::prelude::ark_runtime::own_copy::Whose {
            scope: ProjectId(scope),
            chat: chat["session"].as_str().unwrap().into(),
        },
        &shop,
        "scout",
        Default::default(),
    )
    .unwrap()
    .unwrap();
    std::fs::write(copy.folder().join("cart.md"), "one\ntwo\n").unwrap();

    let read = file_op(&host, &chat, "file_read", "cart.md", json!({}))
        .await
        .unwrap();
    assert!(read.to_string().contains("two"), "{read}");
    let other = json!({ "agent": "scout", "copy": true });
    let other = project_call(&host, "agent_folder", other).await.unwrap();
    assert_eq!(other["copy"], Value::Null, "another chat's: {other}");
    let seen = project_call(&host, "agent_folder", look).await.unwrap();
    assert_eq!(seen["folder"], json!(shop), "the person's folder: {seen}");
    assert_eq!(seen["copy"]["branch"], "ark/scout");
    assert_eq!(seen["copy"]["into"], "main");
    assert_eq!(seen["copy"]["state"], "ready");
    assert_eq!(seen["copy"]["files"][0]["path"], "cart.md");
    let diff = seen["copy"]["files"][0]["diff"].as_str().unwrap();
    assert!(diff.contains("+two"), "{diff}");

    let bring = |seen: Value| {
        project_call(
            &host,
            "agent_folder",
            json!({ "agent": "scout", "session": session, "bring": seen }),
        )
    };
    let refused = bring(json!("something else")).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The files changed since you looked. Look again."
    );
    assert_eq!(
        std::fs::read_to_string(shop.join("cart.md")).unwrap(),
        "one\n"
    );
    let brought = bring(seen["copy"]["seen"].clone()).await.unwrap();
    assert_eq!(brought["brought"], 1, "{brought}");
    assert_eq!(
        std::fs::read_to_string(shop.join("cart.md")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(git(&shop, &["status", "--porcelain"]), "");
    assert!(!copy.folder().exists(), "a brought copy goes");
}
