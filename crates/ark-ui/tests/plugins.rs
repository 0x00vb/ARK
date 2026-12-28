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
