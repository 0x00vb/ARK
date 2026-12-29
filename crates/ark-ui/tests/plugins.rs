//! Plugins through the window's own calls (ADR 0174): the person installs and undoes, and the
//! code of an open one has a handle and nothing else.

use std::sync::Arc;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_model::{MockProvider, Provider};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};

struct Window {
    _dir: tempfile::TempDir,
    host: Arc<Host>,
    project: String,
    section: String,
}

impl Window {
    async fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let provider = Arc::new(MockProvider::new("mock", vec![])) as Arc<dyn Provider>;
        let ark = Ark::builder()
            .store_root(dir.path())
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
        let host = ArkUi::new(app).open().await.unwrap().0;
        let summary = host.call("summary", json!({})).await.unwrap();
        let mut window = Window {
            _dir: dir,
            host,
            project: summary["location"]["project"].as_str().unwrap().into(),
            section: String::new(),
        };
        let shape = json!({ "id": "x", "title": "Scenes", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "note", "label": "Private note", "kind": "text" },
            { "id": "fee", "label": "Fee", "kind": "money", "currency": "JPY" }] });
        let offer = json!({ "proposal": "new", "shape": shape });
        let offered = window.ask("folder_sections", "offer", offer).await;
        let save = json!({ "offer": offered["offer"]["id"] });
        let saved = window.ask("folder_sections", "save", save).await;
        window.section = saved["section"]["id"].as_str().unwrap().into();
        window
    }

    async fn ask(&self, method: &str, op: &str, input: Value) -> Value {
        let params = json!({ "project": self.project, "op": op, "input": input });
        self.host.call(method, params).await.unwrap()
    }

    async fn person(&self, op: &str, input: Value) -> Value {
        self.ask("folder_plugins", op, input).await
    }

    async fn install(&self, plugin: &Value) -> Value {
        let suggested = self.person("suggest", json!({ "plugin": plugin })).await;
        let links = &suggested["links"];
        self.person("install", json!({ "plugin": plugin, "links": links }))
            .await
    }

    async fn code(&self, handle: &Value, op: &str, input: Value) -> Value {
        let params = json!({ "handle": handle, "op": op, "input": input });
        self.host.call("plugin_call", params).await.unwrap()
    }
}

fn stage(version: &str) -> Value {
    json!({ "id": "stage", "name": "Stage", "version": version, "source": "here", "code": "ark.on(() => {})",
        "tables": [{ "role": "acts", "title": "Scenes", "access": "write", "fields": [
            { "name": "title", "label": "Name", "kind": "text" },
            { "name": "pay", "label": "Fee", "kind": "money" }] }] })
}

fn act(key: &str, title: &str) -> Value {
    json!({ "key": key, "ops": [{ "op": "add", "role": "acts", "values": {
        "title": { "is": { "text": title } }, "pay": { "is": { "money": 900 } } } }] })
}

#[tokio::test]
async fn it_is_installed_opened_and_undone_by_the_person() {
    let w = Window::open().await;
    let installed = w.install(&stage("1")).await;
    assert_eq!(installed["links"]["acts"]["section"], w.section);
    let open = w.person("open", json!({ "plugin": "stage" })).await;
    let handle = &open["handle"];
    assert_eq!(open["code"], stage("1")["code"]);
    assert_eq!(open["decimals"], json!({ "JPY": 0 }));
    assert!(!open["shapes"].to_string().contains("Private"), "{open}");

    let added = w.code(handle, "write", act("k", "Opening")).await;
    assert_eq!(added, w.code(handle, "write", act("k", "Opening")).await);
    let rows = w.code(handle, "rows", json!({ "role": "acts" })).await;
    assert_eq!(rows["rows"][0]["values"]["pay"], json!({ "money": 900 }));
    let section = json!({ "section": w.section });
    let seen = w.ask("folder_sections", "rows", section.clone()).await;
    assert_eq!(seen["rows"][0]["by"], "plugin: Stage");

    let changes = w.person("changes", json!({ "plugin": "stage" })).await;
    let change = &changes["changes"][0];
    assert_eq!(change["rows"][&w.section], 1);
    let undone = w
        .person(
            "undo_since",
            json!({ "plugin": "stage", "at": change["at"] }),
        )
        .await;
    assert_eq!(undone, json!({ "undone": 1, "stay": 0 }));
    let left = w.ask("folder_sections", "rows", section).await;
    assert_eq!(left["count"], 0);
}

#[tokio::test]
async fn a_handle_ends_with_what_was_allowed_when_it_opened() {
    let w = Window::open().await;
    w.install(&stage("1")).await;
    let ended = json!({ "refused": { "code": "ended" } });
    let ask = json!({ "role": "acts" });
    for change in ["install", "restore", "remove"] {
        let open = w.person("open", json!({ "plugin": "stage" })).await;
        let rows = w.code(&open["handle"], "rows", ask.clone()).await;
        assert_eq!(rows["count"], 0);
        match change {
            "install" => w.install(&stage("2")).await,
            other => w.person(other, json!({ "plugin": "stage" })).await,
        };
        assert_eq!(
            w.code(&open["handle"], "rows", ask.clone()).await,
            ended,
            "{change}"
        );
    }
    w.install(&stage("1")).await;
    let first = w.person("open", json!({ "plugin": "stage" })).await;
    for _ in 0..32 {
        w.person("open", json!({ "plugin": "stage" })).await;
    }
    assert_eq!(
        w.code(&first["handle"], "rows", ask.clone()).await,
        ended,
        "the oldest goes"
    );
    assert_eq!(w.code(&json!("made up"), "rows", ask).await, ended);
}

#[tokio::test]
async fn it_asks_for_nothing_else_and_not_too_fast() {
    let w = Window::open().await;
    w.install(&stage("1")).await;
    let open = w.person("open", json!({ "plugin": "stage" })).await;
    let handle = &open["handle"];
    let unreadable = json!({ "refused": { "code": "unreadable" } });
    for (op, input) in [
        ("list", json!({})),
        ("install", json!({ "plugin": stage("9"), "links": {} })),
        (
            "write",
            json!({ "key": "k", "ops": [{ "op": "remove", "row": "x", "rev": 1 }] }),
        ),
        ("undo_write", json!({ "key": "k" })),
    ] {
        assert_eq!(w.code(handle, op, input).await, unreadable, "{op}");
    }
    let theirs = w.code(handle, "rows", json!({ "role": w.section })).await;
    assert_eq!(theirs["refused"]["code"], "unknown_table");
    let hidden = json!({ "role": "acts", "sort": { "field": "note" } });
    let hidden = w.code(handle, "rows", hidden).await;
    assert_eq!(
        hidden["refused"],
        json!({ "code": "unknown_field", "about": "note" })
    );

    let mut refused = 0;
    for n in 0..25 {
        let done = w.code(handle, "write", act(&format!("n{n}"), "Act")).await;
        refused += usize::from(done["refused"]["code"] == "too_fast");
    }
    assert_eq!(refused, 5);
}

#[tokio::test]
async fn one_whose_field_went_says_which_and_another_source_is_refused() {
    let w = Window::open().await;
    w.install(&stage("1")).await;
    let mut other = stage("2");
    other["source"] = json!("elsewhere");
    let refused = w.person("suggest", json!({ "plugin": other })).await;
    assert_eq!(refused["refused"]["code"], "other_source");

    let sections = w.ask("folder_sections", "list", json!({})).await;
    let rev = &sections["sections"][0]["section"]["rev"];
    let edit = json!({ "proposal": "edit", "section": w.section, "base_rev": rev,
        "changes": [{ "change": "remove_field", "id": "fee" }] });
    let offered = w.ask("folder_sections", "offer", edit).await;
    let save = json!({ "offer": offered["offer"]["id"] });
    w.ask("folder_sections", "save", save).await;
    let lost = json!({ "code": "not_linked", "about": { "table": "Scenes", "field": "Fee" } });
    let open = w.person("open", json!({ "plugin": "stage" })).await;
    assert_eq!(open["refused"], lost);
    let listed = w.person("list", json!({})).await;
    assert_eq!(listed["plugins"][0]["refused"], lost);
}

#[tokio::test]
async fn a_trial_is_seen_in_the_plugin_and_nowhere_else() {
    let w = Window::open().await;
    let suggested = w.person("suggest", json!({ "plugin": stage("1") })).await;
    let trial = json!({ "plugin": stage("1"), "links": suggested["links"] });
    let open = w.person("try", trial.clone()).await;
    assert_eq!(open["part"], false);
    let handle = &open["handle"];
    let added = w.code(handle, "write", act("k", "Opening")).await;
    assert!(added["added"]["0"].is_string(), "{added}");
    let ask = json!({ "role": "acts" });
    assert_eq!(w.code(handle, "rows", ask.clone()).await["count"], 1);

    let section = json!({ "section": w.section });
    let seen = w.ask("folder_sections", "rows", section.clone()).await;
    assert_eq!(seen["count"], 0);
    let list = w.person("list", json!({})).await;
    assert_eq!(list, json!({ "plugins": [] }));

    // Added after it was tried: the trial ends, and what it wrote is not there.
    w.install(&stage("1")).await;
    let ended = json!({ "refused": { "code": "ended" } });
    assert_eq!(w.code(handle, "rows", ask.clone()).await, ended);
    let kept = w.person("open", json!({ "plugin": "stage" })).await;
    let kept = &kept["handle"];
    assert_eq!(w.code(kept, "rows", ask.clone()).await["count"], 0);

    // Closed, a trial is over. What is installed is not closed like that.
    let closed = w.person("try", trial.clone()).await;
    for handle in [&closed["handle"], kept] {
        w.person("close", json!({ "handle": handle })).await;
    }
    assert_eq!(w.code(&closed["handle"], "rows", ask.clone()).await, ended);
    assert_eq!(w.code(kept, "rows", ask.clone()).await["count"], 0);

    // Trials end each other, never what is installed.
    let first = w.person("try", trial.clone()).await;
    for _ in 0..4 {
        w.person("try", trial.clone()).await;
    }
    assert_eq!(w.code(&first["handle"], "rows", ask.clone()).await, ended);
    assert_eq!(w.code(kept, "rows", ask).await["count"], 0);
}

fn social() -> Value {
    json!({ "id": "social", "name": "Social", "version": "1", "source": "here", "code": "ark.on(() => {})",
        "tables": [{ "role": "posts", "title": "Posts", "access": "write", "fields": [
            { "name": "caption", "label": "Name", "kind": "text" },
            { "name": "photos", "label": "Photos", "kind": "file" }] }] })
}

/// A list of posts, one with two photos, and the plugin installed over it. Answers the handle,
/// the section and the row.
async fn posts(w: &Window) -> (Value, String, String) {
    let shape = json!({ "id": "p", "title": "Posts", "fields": [
        { "id": "name", "label": "Name", "kind": "text" },
        { "id": "photos", "label": "Photos", "kind": "file" }] });
    let offer = json!({ "proposal": "new", "shape": shape });
    let offered = w.ask("folder_sections", "offer", offer).await;
    let save = json!({ "offer": offered["offer"]["id"] });
    let saved = w.ask("folder_sections", "save", save).await;
    let section = saved["section"]["id"].as_str().unwrap().to_string();
    let row = "first-0".to_string();
    let values = json!({ "name": { "text": "Launch" },
        "photos": { "file": ["shop/zebra.jpg", "shop/yak.mp4"] } });
    let add = json!({ "key": "first", "ops": [
        { "op": "add", "section": section, "row": row, "values": values }] });
    w.ask("folder_sections", "write", add).await;
    w.install(&social()).await;
    let open = w.person("open", json!({ "plugin": "social" })).await;
    assert!(!open.to_string().contains("zebra"), "{open}");
    (open["handle"].clone(), section, row)
}

#[tokio::test]
async fn a_plugin_hears_how_many_files_and_nothing_else() {
    let w = Window::open().await;
    let (handle, _, row) = posts(&w).await;
    let all = w.code(&handle, "rows", json!({ "role": "posts" })).await;
    assert_eq!(all["files"], json!({ &row: { "photos": 2 } }));
    assert_eq!(all["rows"][0]["values"].get("photos"), None);
    assert!(!all.to_string().contains("zebra"), "{all}");
    for text in ["zebra", "shop", "jpg"] {
        let by = json!({ "role": "posts", "search": text });
        assert_eq!(w.code(&handle, "rows", by).await["count"], 0, "{text}");
    }
    let file = json!({ "file": ["shop/zebra.jpg", "shop/yak.mp4"] });
    for by in [
        json!({ "role": "posts", "equals": { "photos": file } }),
        json!({ "role": "posts", "part": { "field": "photos", "part": "none" } }),
        json!({ "role": "posts", "sort": { "field": "photos" } }),
    ] {
        let got = w.code(&handle, "rows", by.clone()).await;
        assert_eq!(got["refused"]["code"], "wrong_kind", "{by} {got}");
    }
}

#[tokio::test]
async fn a_plugin_never_writes_a_file_field() {
    let w = Window::open().await;
    let (handle, section, row) = posts(&w).await;
    let rev = w.code(&handle, "rows", json!({ "role": "posts" })).await["rows"][0]["rev"].clone();
    let file = json!({ "is": { "file": "keys/id_rsa" } });
    for (at, op) in [
        json!({ "op": "add", "role": "posts", "values": { "photos": file } }),
        json!({ "op": "set", "row": row, "rev": rev, "values": { "photos": file } }),
        json!({ "op": "set", "row": row, "rev": rev, "values": { "photos": null } }),
    ]
    .into_iter()
    .enumerate()
    {
        let write = json!({ "key": format!("w{at}"), "ops": [op] });
        let refused = w.code(&handle, "write", write).await;
        let wanted = json!({ "code": "read_only", "about": "photos" });
        assert_eq!(refused["refused"], wanted, "{at}");
    }
    let kept = w
        .ask("folder_sections", "rows", json!({ "section": section }))
        .await;
    assert_eq!(kept["count"], 1);
    assert_eq!(
        kept["rows"][0]["values"]["photos"],
        json!({ "file": ["shop/zebra.jpg", "shop/yak.mp4"] })
    );
}

#[tokio::test]
async fn files_of_a_row_it_is_not_linked_to_are_unknown() {
    let w = Window::open().await;
    let (handle, _, _) = posts(&w).await;
    let add = json!({ "key": "other", "ops": [{ "op": "add", "section": w.section,
        "row": "other-0", "values": { "name": { "text": "Scene" } } }] });
    w.ask("folder_sections", "write", add).await;
    let input = json!({ "handle": handle, "row": "other-0", "field": "photos" });
    let got = w.person("files", input).await;
    assert_eq!(got["refused"]["code"], "unknown_row", "{got}");
}

#[tokio::test]
async fn the_person_changes_the_files_from_the_plugins_page_and_undoes_it() {
    let w = Window::open().await;
    let (handle, section, row) = posts(&w).await;
    let ask = json!({ "handle": handle, "row": row, "field": "photos" });
    let held = w.person("files", ask.clone()).await;
    assert_eq!(held["files"], json!(["shop/zebra.jpg", "shop/yak.mp4"]));
    assert_eq!(held["edit"], true);
    let order = json!(["shop/yak.mp4", "shop/zebra.jpg"]);
    let mut put = ask.clone();
    put["rev"] = held["rev"].clone();
    put["key"] = json!("moved");
    put["files"] = order.clone();
    assert_eq!(w.person("put_files", put.clone()).await["section"], section);
    assert_eq!(w.person("files", ask.clone()).await["files"], order);
    // What it was read from is old now.
    put["key"] = json!("late");
    assert_eq!(w.person("put_files", put).await["refused"]["code"], "stale");
    w.ask("folder_sections", "undo_write", json!({ "key": "moved" }))
        .await;
    assert_eq!(w.person("files", ask).await["files"], held["files"]);
}

/// The size a row may have counts the paths of its files. A plugin that could run into that limit
/// by writing text would learn how long they are.
#[tokio::test]
async fn a_plugin_cannot_tell_how_long_the_paths_of_a_row_are() {
    let w = Window::open().await;
    let texts = ["a", "b", "c", "d"];
    let fields: Vec<Value> = texts
        .iter()
        .map(|id| json!({ "id": id, "label": id, "kind": "text" }))
        .collect();
    let mut shape = json!({ "id": "p", "title": "Posts", "fields": fields });
    let all = shape["fields"].as_array_mut().unwrap();
    all.push(json!({ "id": "photos", "label": "Photos", "kind": "file" }));
    let offer = json!({ "proposal": "new", "shape": shape });
    let offered = w.ask("folder_sections", "offer", offer).await;
    let save = json!({ "offer": offered["offer"]["id"] });
    let saved = w.ask("folder_sections", "save", save).await;
    let section = saved["section"]["id"].clone();
    let long: Vec<String> = (0..10)
        .map(|at| format!("shop/{at}{}.jpg", "x".repeat(3900)))
        .collect();
    let id = |at: usize| format!("first{}-{at}", at / 10);
    let ops: Vec<Value> = (0..60)
        .map(|at| {
            let files = if at < 30 {
                long.clone()
            } else {
                vec!["a.jpg".to_string()]
            };
            json!({ "op": "add", "section": section, "row": id(at), "values": {
                "a": { "text": "A" }, "photos": { "file": files } } })
        })
        .collect();
    for (at, ops) in ops.chunks(10).enumerate() {
        let write = json!({ "key": format!("first{at}"), "ops": ops });
        let written = w.ask("folder_sections", "write", write).await;
        assert_eq!(written["refused"], Value::Null, "{written}");
    }
    let need: Vec<Value> = texts
        .iter()
        .map(|id| json!({ "name": id, "label": id, "kind": "text" }))
        .collect();
    let mut plugin = social();
    plugin["tables"][0]["fields"] = json!(need);
    plugin["tables"][0]["fields"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "photos", "label": "Photos", "kind": "file" }));
    w.install(&plugin).await;
    let open = w.person("open", json!({ "plugin": "social" })).await;
    let handle = &open["handle"];
    let rows = w.code(handle, "rows", json!({ "role": "posts" })).await;
    let rev = rows["rows"][0]["rev"].clone();
    // 4000 characters of four bytes: three of them nearly fill what a row may be.
    let big = json!({ "is": { "text": "\u{1F600}".repeat(4000) } });
    let set = |row: usize| {
        json!({ "op": "set", "row": id(row), "rev": rev,
            "values": { "b": big, "c": big, "d": big } })
    };
    for (key, row) in [("long", 0), ("short", 30)] {
        let got = w
            .code(handle, "write", json!({ "key": key, "ops": [set(row)] }))
            .await;
        assert_eq!(got["refused"], Value::Null, "{key} {got}");
    }
    // Nor by what one write leaves to undo, which holds each row as it was.
    for (key, from) in [("many-long", 1), ("many-short", 31)] {
        let ops: Vec<Value> = (from..from + 29)
            .map(|row| {
                json!({ "op": "set", "row": id(row), "rev": rev,
                    "values": { "b": { "is": { "text": "B" } } } })
            })
            .collect();
        let got = w
            .code(handle, "write", json!({ "key": key, "ops": ops }))
            .await;
        assert_eq!(got["refused"], Value::Null, "{key} {got}");
    }
    // The person's own writes keep the check, on the files too.
    let add = json!({ "key": "person", "ops": [{ "op": "set", "row": id(0), "rev": 2,
        "section": section, "values": { "a": { "text": "A2" } } }] });
    let refused = w.ask("folder_sections", "write", add).await;
    assert_eq!(refused["refused"]["code"], "too_big", "{refused}");
    // What does not make such a row larger is accepted: the person can empty it again.
    let fewer = json!({ "key": "fewer", "ops": [{ "op": "set", "row": id(0), "rev": 2,
        "section": section, "values": { "photos": { "file": long[1..] } } }] });
    let got = w.ask("folder_sections", "write", fewer).await;
    assert_eq!(got["refused"], Value::Null, "{got}");
}

#[tokio::test]
async fn files_stay_as_they_are_in_a_trial_a_fixed_field_and_another_project() {
    let w = Window::open().await;
    let (handle, _, row) = posts(&w).await;
    let ask = json!({ "handle": handle, "row": row, "field": "photos" });
    let held = w.person("files", ask.clone()).await;
    let put = |handle: &Value| {
        json!({ "handle": handle, "row": row, "field": "photos", "key": "k", "rev": held["rev"],
            "files": [] })
    };

    let elsewhere = json!({ "project": "nowhere", "op": "put_files", "input": put(&handle) });
    let got = w.host.call("folder_plugins", elsewhere).await;
    assert!(
        got.as_ref()
            .map_or(true, |got| got["refused"]["code"] == "ended"),
        "{got:?}"
    );

    let mut fixed = social();
    fixed["id"] = json!("fixed");
    fixed["tables"][0]["fields"][1]["fixed"] = json!(true);
    w.install(&fixed).await;
    let open = w.person("open", json!({ "plugin": "fixed" })).await;
    let mut read = ask.clone();
    read["handle"] = open["handle"].clone();
    assert_eq!(w.person("files", read).await["edit"], false);
    let refused = w.person("put_files", put(&open["handle"])).await;
    assert_eq!(refused["refused"]["code"], "read_only", "{refused}");

    let mut again = social();
    again["id"] = json!("tried");
    let suggested = w.person("suggest", json!({ "plugin": again })).await;
    let trial = json!({ "plugin": again, "links": suggested["links"] });
    let tried = w.person("try", trial).await;
    let mut read = ask.clone();
    read["handle"] = tried["handle"].clone();
    let seen = w.person("files", read).await;
    assert_eq!(
        (&seen["edit"], &seen["trial"]),
        (&json!(false), &json!(true)),
        "{seen}"
    );
    let refused = w.person("put_files", put(&tried["handle"])).await;
    assert_eq!(refused["refused"]["code"], "read_only", "{refused}");

    assert_eq!(w.person("files", ask).await["files"], held["files"]);
}
