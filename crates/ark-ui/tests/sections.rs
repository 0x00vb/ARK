//! Sections through the window's own call: what an agent offers, only the person saves.

use std::sync::Arc;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_core::ArtifactId;
use ark_sdk::prelude::ark_model::{MockProvider, Provider};
use ark_sdk::prelude::ark_tools::{self, BlobResolver, RunCtx};
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};

struct NoBlobs;
impl BlobResolver for NoBlobs {
    fn path(&self, _: &ArtifactId) -> Option<std::path::PathBuf> {
        None
    }
    fn read(&self, id: &ArtifactId) -> ark_tools::Result<Vec<u8>> {
        Err(ark_tools::AdapterError::ArtifactNotFound(id.to_string()))
    }
}

struct Window {
    _dir: tempfile::TempDir,
    host: Arc<Host>,
    project: String,
    orch: Orchestrator,
}

impl Window {
    async fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ark = Ark::builder()
            .store_root(dir.path())
            .provider(Arc::new(MockProvider::new("mock", vec![])) as Arc<dyn Provider>)
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let kept: Arc<std::sync::Mutex<Option<Orchestrator>>> = Default::default();
        let keep = kept.clone();
        let app = App::new("Test")
            .ark(ark)
            .orchestrate(move |ark, project, gate| {
                let o = Orchestrator::builder(ark, project)
                    .approvals(gate)
                    .build()?;
                *keep.lock().unwrap() = Some(o.clone());
                Ok(o)
            });
        let host = ArkUi::new(app).open().await.unwrap().0;
        let summary = host.call("summary", json!({})).await.unwrap();
        let project = summary["location"]["project"].as_str().unwrap().to_string();
        let list = json!({ "project": project, "op": "list" });
        host.call("folder_sections", list).await.unwrap();
        let orch = kept.lock().unwrap().clone().unwrap();
        Window {
            _dir: dir,
            host,
            project,
            orch,
        }
    }

    async fn person(&self, op: &str, input: Value) -> anyhow::Result<Value> {
        let call = json!({ "project": self.project, "op": op, "input": input });
        self.host.call("folder_sections", call).await
    }

    async fn agent(&self, action: &str, input: Value) -> Result<Value, String> {
        self.call(&uuid::Uuid::new_v4().to_string(), action, input)
            .await
    }

    /// The call `id`, as the runtime runs it.
    async fn call(&self, id: &str, action: &str, input: Value) -> Result<Value, String> {
        let ctx = RunCtx::new(&NoBlobs).with_invocation(id);
        let tools = self.orch.section_tools();
        let run = tools.adapter.run(action, input, &ctx).await;
        run.map(|out| out.output).map_err(|e| e.to_string())
    }

    async fn scenes(&self) -> Value {
        let shape = json!({ "id": "x", "title": "Scenes", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "fee", "label": "Fee", "kind": "money", "currency": "USD", "total": true }] });
        let offered = self
            .person("offer", json!({ "proposal": "new", "shape": shape }))
            .await
            .unwrap();
        let saved = self
            .person("save", json!({ "offer": offered["offer"]["id"] }))
            .await
            .unwrap();
        saved["section"].clone()
    }
}

#[tokio::test]
async fn an_agent_offers_and_only_the_person_saves() {
    let w = Window::open().await;
    let scenes = w.scenes().await;
    assert_ne!(scenes["id"], "x", "the host makes the id");
    let offered = w
        .agent(
            "sections.offer",
            json!({ "section": "scenes", "add": [{ "label": "State", "kind": "choice", "options": [{ "label": "Draft", "tone": "waiting" }, { "label": "Final" }] }], "view": "State" }),
        )
        .await
        .unwrap();
    let listed = w.person("list", json!({})).await.unwrap();
    assert_eq!(listed["sections"][0]["section"], scenes);
    assert_eq!(listed["offers"][0]["shape"]["fields"][2]["label"], "State");
    for action in ["sections.save", "sections.undo", "sections.remove"] {
        assert!(w.agent(action, json!({})).await.is_err(), "{action}");
    }
    let saved = w.person("save", json!({ "offer": offered["offer"] })).await;
    let saved = saved.unwrap()["section"].clone();
    assert_eq!(saved["view"]["by"], saved["fields"][2]["id"]);
    let back = w.person("undo", json!({ "section": scenes["id"] })).await;
    assert_eq!(back.unwrap()["section"]["view"]["view"], "list");
}

#[tokio::test]
async fn an_agent_writes_plain_words_and_a_wrong_one_writes_nothing() {
    let w = Window::open().await;
    let scenes = w.scenes().await;
    let rows = json!([{ "values": { "Name": "Opening", "Fee": "10.50" } }, { "values": { "Name": "Night", "Fee": "ten" } }]);
    let why = w
        .agent(
            "sections.write",
            json!({ "section": "Scenes", "rows": rows }),
        )
        .await
        .unwrap_err();
    assert!(why.contains("`Fee` takes an amount"), "{why}");
    let all = json!({ "section": scenes["id"] });
    let found = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(found["rows"], json!([]));

    let rows = json!([{ "values": { "Name": "Opening", "Fee": "10.50" } }]);
    let wrote = w
        .agent(
            "sections.write",
            json!({ "section": "Scenes", "rows": rows }),
        )
        .await
        .unwrap();
    let read = w
        .agent(
            "sections.read",
            json!({ "section": "Scenes", "search": "OPEN" }),
        )
        .await
        .unwrap();
    assert_eq!(read["rows"][0]["values"]["Fee"], "10.50");
    assert_eq!(
        (&read["count"], &read["totals"]["Fee"]),
        (&json!(1), &json!("10.50"))
    );
    let found = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(found["rows"][0]["values"]["fee"], json!({ "money": 1050 }));
    assert_eq!(found["rows"][0]["by"], "chat");
    w.person("undo_write", json!({ "key": wrote["undo"] }))
        .await
        .unwrap();
    assert_eq!(w.person("rows", all).await.unwrap()["rows"], json!([]));
}

#[tokio::test]
async fn a_second_edit_is_told_and_an_export_runs_nothing() {
    let w = Window::open().await;
    let scenes = w.scenes().await;
    let add = json!([{ "op": "add", "section": scenes["id"], "row": "k1-0", "values": { "name": { "text": "=1+1, \"x\"" }, "fee": { "money": -5 } } }]);
    w.person("write", json!({ "key": "k1", "ops": add }))
        .await
        .unwrap();
    let set = |name: &str| json!([{ "op": "set", "row": "k1-0", "rev": 1, "values": { "name": { "text": name } } }]);
    let first = json!({ "key": "k2", "ops": set("=2") });
    assert_eq!(w.person("write", first).await.unwrap(), json!({}));
    let second = json!({ "key": "k3", "ops": set("Dusk") });
    let told = w.person("write", second).await.unwrap();
    assert_eq!(told["refused"], json!({ "code": "stale" }));
    assert_eq!(told["rows"][0]["values"]["name"], json!({ "text": "=2" }));
    let wrong =
        json!([{ "op": "set", "row": "k1-0", "rev": 2, "values": { "fee": { "text": "ten" } } }]);
    let told = w
        .person("write", json!({ "key": "k4", "ops": wrong }))
        .await
        .unwrap();
    let about = json!({ "field": "Fee", "wants": "an amount" });
    assert_eq!(
        told,
        json!({ "refused": { "code": "wrong_kind", "about": about } })
    );
    let row = w.person("row", json!({ "row": "k1-0" })).await.unwrap();
    assert_eq!(
        (&row["row"]["rev"], &row["linking"]),
        (&json!(2), &json!([]))
    );
    let file = w
        .person("export", json!({ "section": scenes["id"] }))
        .await
        .unwrap();
    assert_eq!(file["name"], "Scenes.csv");
    assert_eq!(
        file["text"],
        "\u{feff}\"Name\",\"Fee (USD)\"\r\n\"'=2\",-0.05\r\n"
    );
    assert!(w.person("drop_everything", json!({})).await.is_err());
}

#[tokio::test]
async fn a_call_run_twice_writes_once_and_a_wrong_one_says_what_to_give() {
    let w = Window::open().await;
    let scenes = w.scenes().await;
    let write = |rows: Value| json!({ "section": "scenes", "rows": rows });
    let add = write(json!([{ "values": { "Name": "Opening" } }]));
    let first = w.call("one", "sections.write", add.clone()).await.unwrap();
    assert_eq!(w.call("one", "sections.write", add).await.unwrap(), first);
    let all = json!({ "section": scenes["id"] });
    let found = w.person("rows", all).await.unwrap();
    assert_eq!(found["rows"].as_array().unwrap().len(), 1);

    let row = &first["written"][0];
    for (rows, says) in [
        (json!([{ "row": row, "values": {} }]), "give the `rev`"),
        (json!([{ "rev": 1, "values": {} }]), "give `row`"),
        (json!([{ "values": { "Name": ["a"] } }]), "one value"),
    ] {
        let why = w.agent("sections.write", write(rows)).await.unwrap_err();
        assert!(why.contains(says), "{why}");
    }
}

#[tokio::test]
async fn a_title_reads_the_same_in_any_case_and_a_number_may_have_a_lowest() {
    let w = Window::open().await;
    let add = json!([{ "label": "Name", "kind": "text" }, { "label": "Copies", "kind": "number", "min": "0" }]);
    let offered = w
        .agent(
            "sections.offer",
            json!({ "title": "\u{d1}and\u{fa}", "add": add }),
        )
        .await
        .unwrap();
    w.person("save", json!({ "offer": offered["offer"] }))
        .await
        .unwrap();
    let rows = json!([{ "values": { "Name": "One", "Copies": -1 } }]);
    let why = w
        .agent(
            "sections.write",
            json!({ "section": "\u{f1}and\u{fa}", "rows": rows }),
        )
        .await
        .unwrap_err();
    assert!(why.contains("cannot go below 0"), "{why}");
}

#[tokio::test]
async fn a_table_is_shown_before_it_comes_in_and_goes_with_one_undo() {
    let w = Window::open().await;
    let id = w.scenes().await["id"].clone();
    let text = "name;Fee\nOpening;1.230\nNight;$ 12,50\nDawn;ten\n";
    let shown = w
        .person("preview", json!({ "section": id, "text": text }))
        .await
        .unwrap();
    assert_eq!(
        (&shown["count"], &shown["wrong_count"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(shown["columns"][1]["style"], "decimal_comma");
    assert_eq!(shown["rows"][0]["fee"], json!({ "money": 123000 }));
    assert_eq!(shown["wrong"][0]["line"], 4);
    let all = json!({ "section": id });
    let rows = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(rows["count"], 0, "a preview writes nothing");

    let import =
        |digest: &str| json!({ "section": id, "text": text, "key": "in", "digest": digest });
    let told = w.person("import", import("other")).await.unwrap();
    assert_eq!(
        told["refused"],
        json!({ "code": "stale" }),
        "it reads otherwise than shown"
    );
    let import = import(shown["digest"].as_str().unwrap());
    for _ in 0..2 {
        let done = w.person("import", import.clone()).await.unwrap();
        assert_eq!(done, json!({}));
    }
    let rows = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(rows["totals"]["fee"], json!({ "money": 124250 }));
    let listed = w.person("list", json!({})).await.unwrap();
    assert_eq!(listed["sections"][0]["section"]["id"], id);
    assert_eq!(listed["decimals"], json!({ "USD": 2 }));
    // An export comes back in as it went out.
    let file = w.person("export", all.clone()).await.unwrap();
    let again = json!({ "section": id, "text": file["text"] });
    let shown = w.person("preview", again).await.unwrap();
    assert_eq!(
        (&shown["count"], &shown["same"]),
        (&json!(0), &json!(2)),
        "nothing comes in twice"
    );
    // The same list with one amount more changes that row, and one Undo takes only that back.
    let next = json!({ "section": id, "text": "Name;Fee\nOpening;1.300\nNight;12,50\n", "by": { "field": "name" } });
    let shown = w.person("preview", next.clone()).await.unwrap();
    assert_eq!(
        (&shown["count"], &shown["change_count"], &shown["same"]),
        (&json!(0), &json!(1), &json!(1)),
        "{shown}"
    );
    let mut import = next;
    import["key"] = json!("next");
    import["digest"] = shown["digest"].clone();
    for _ in 0..2 {
        w.person("import", import.clone()).await.unwrap();
    }
    let rows = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(
        (&rows["count"], &rows["totals"]["fee"]),
        (&json!(2), &json!({ "money": 131250 }))
    );
    w.person("undo_write", json!({ "key": "next" }))
        .await
        .unwrap();
    let rows = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(rows["totals"]["fee"], json!({ "money": 124250 }));
    w.person("undo_write", json!({ "key": "in" }))
        .await
        .unwrap();
    assert_eq!(w.person("rows", all.clone()).await.unwrap()["count"], 0);

    w.person("remove", all.clone()).await.unwrap();
    assert!(w
        .agent("sections.read", json!({ "section": "Scenes" }))
        .await
        .is_err());
    w.person("undo", all.clone()).await.unwrap();
    assert_eq!(w.person("rows", all).await.unwrap()["count"], 0);
}

#[tokio::test]
async fn a_guessed_column_comes_in_at_the_first_press() {
    let w = Window::open().await;
    let id = w.scenes().await["id"].clone();
    let table = json!({ "section": id, "text": "Scene;Fee\nOpening;10.00\n" });
    let shown = w.person("preview", table.clone()).await.unwrap();
    assert_eq!(shown["columns"][0]["unsure"], true, "{shown}");
    let mut import = table;
    import["key"] = json!("in");
    import["digest"] = shown["digest"].clone();
    import["by"] = shown["by"].clone();
    let picks = shown["columns"].as_array().unwrap().iter();
    import["columns"] = picks
        .map(|c| json!({ "field": c["field"], "style": c["style"] }))
        .collect();
    let mut other = import.clone();
    other["text"] = json!("Scene;Fee\nOpening;11.00\n");
    let told = w.person("import", other).await.unwrap();
    assert_eq!(
        told["refused"],
        json!({ "code": "stale" }),
        "not what was shown"
    );
    let told = w.person("import", import).await.unwrap();
    assert_eq!(told["refused"], Value::Null, "{told}");
    let kept = w.person("rows", json!({ "section": id })).await.unwrap();
    assert_eq!(kept["rows"][0]["values"], shown["rows"][0]);
}

#[tokio::test]
async fn a_workbook_comes_in_by_the_type_of_its_cells_and_one_undo_takes_it_back() {
    use ark_files::{Cell, Content, Fmt, Sheet, Workbook};
    use base64::Engine as _;
    let cell = |value, fmt| Cell {
        value,
        fmt,
        ..Cell::default()
    };
    let text = |words: &str| cell(ark_files::Value::Text(words.into()), Fmt::General);
    let number = |n| cell(ark_files::Value::Number(n), Fmt::Grouped(2));
    let mut list = Sheet::new("List");
    for (at, cell) in [
        ((0, 0), text("Prices of January")),
        ((2, 1), text("Name")),
        ((2, 2), text("Fee")),
        ((3, 1), text("Opening")),
        ((3, 2), number(1.234)),
        ((4, 1), text("Night")),
        ((4, 2), number(1493.745)),
        ((5, 1), text("Dawn")),
        ((5, 2), text("ten")),
    ] {
        list.cells.insert(at, cell);
    }
    let mut other = Sheet::new("Other");
    other.cells.insert((0, 0), text("Name"));
    other.cells.insert((1, 0), text("Noon"));
    let book = Workbook {
        sheets: vec![Sheet::new("Empty"), list, other],
        ..Workbook::default()
    };
    let format = ark_files::format_for("a.xlsx").unwrap();
    let bytes = format.create(&Content::Sheet(book)).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);

    let w = Window::open().await;
    let id = w.scenes().await["id"].clone();
    let table = json!({ "section": id, "book": { "data": data } });
    let shown = w.person("preview", table.clone()).await.unwrap();
    assert_eq!(shown["sheets"], json!(["List", "Other"]));
    assert_eq!(shown["sheet"], "List");
    assert_eq!(shown["rows"][0]["fee"], json!({ "money": 123 }));
    assert_eq!(shown["columns"][2]["unsure"], false);
    assert_eq!(shown["wrong"][0]["line"], 6);
    let mut import = table;
    import["key"] = json!("in");
    import["digest"] = shown["digest"].clone();
    w.person("import", import).await.unwrap();
    let all = json!({ "section": id });
    let rows = w.person("rows", all.clone()).await.unwrap();
    assert_eq!(rows["totals"]["fee"], json!({ "money": 123 + 149375 }));
    w.person("undo_write", json!({ "key": "in" }))
        .await
        .unwrap();
    assert_eq!(w.person("rows", all).await.unwrap()["count"], 0);

    let other = json!({ "section": id, "book": { "data": data, "sheet": "Other" } });
    let shown = w.person("preview", other).await.unwrap();
    assert_eq!(shown["rows"][0]["name"], json!({ "text": "Noon" }));
    let old = base64::engine::general_purpose::STANDARD.encode(b"\xd0\xcf\x11\xe0 an old .xls");
    for file in [
        json!({ "data": old }),
        json!({ "data": "not base64!" }),
        json!({ "data": data, "sheet": "Gone" }),
    ] {
        let told = w
            .person("preview", json!({ "section": id, "book": file }))
            .await;
        assert_eq!(told.unwrap()["refused"], json!({ "code": "no_table" }));
    }
}

#[tokio::test]
async fn a_new_section_is_offered_whole_and_one_save_keeps_it() {
    let w = Window::open().await;
    let goods = |rows: Value| {
        json!({ "title": "Goods\n\n[2027]", "rows": rows, "add": [
            { "label": "Name", "kind": "text" },
            { "label": "Price", "kind": "money", "currency": "ARS" },
            { "label": "Stock", "kind": "number", "total": true }] })
    };
    let pear = json!({ "Name": "Pear", "Price": "1500", "Stock": 12 });
    let none = json!({ "section": "Goods", "rows": [{ "values": pear.clone() }] });
    let why = w.agent("sections.write", none).await.unwrap_err();
    assert!(
        why.contains("sections.offer"),
        "it says how to start one: {why}"
    );
    let first = w.agent("sections.offer", goods(json!([pear]))).await;
    let first = first.unwrap();
    let row = json!([{ "values": { "Name": "Bread" } }]);
    let early = json!({ "section": "goods\n\n[2027]", "rows": row });
    let why = w.agent("sections.write", early).await.unwrap_err();
    assert!(why.contains("offer it again whole"), "{why}");

    let both = goods(json!([pear, { "Name": "Bread", "Price": "900", "Stock": 0 }]));
    let offered = w.agent("sections.offer", both).await.unwrap();
    assert_eq!(
        offered["link"], first["link"],
        "the link already given still opens it"
    );
    assert_eq!(offered["rows"], 2);
    let listed = w.person("list", json!({})).await.unwrap();
    assert_eq!(listed["sections"], json!([]));
    assert_eq!(listed["offers"].as_array().unwrap().len(), 1);
    assert_eq!(
        listed["offers"][0]["offer"]["rows"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let saved = w.person("save", json!({ "offer": offered["offer"] })).await;
    let id = saved.unwrap()["section"]["id"].clone();
    let link = format!("[Goods 2027](ark:section/{})", id.as_str().unwrap());
    assert_eq!(offered["link"], link);
    let read = w
        .agent("sections.read", json!({ "section": "goods\n\n[2027]" }))
        .await;
    let read = read.unwrap();
    assert_eq!(
        (&read["count"], &read["totals"]),
        (&json!(2), &json!({ "Stock": "12" }))
    );
    let more = json!({ "section": "goods\n\n[2027]", "rows": [pear], "title": "Goods" });
    let why = w.agent("sections.offer", more).await.unwrap_err();
    assert!(why.contains("sections.write"), "{why}");
    w.person("undo", json!({ "section": id })).await.unwrap();
    assert_eq!(
        w.person("list", json!({})).await.unwrap()["sections"],
        json!([])
    );
}

#[tokio::test]
async fn a_list_of_files_goes_out_and_comes_back_as_it_was() {
    let w = Window::open().await;
    let shape = json!({ "id": "x", "title": "Cabins", "fields": [
        { "id": "name", "label": "Name", "kind": "text" },
        { "id": "photos", "label": "Photos", "kind": "file" }] });
    let offered = w
        .person("offer", json!({ "proposal": "new", "shape": shape }))
        .await
        .unwrap();
    let saved = w
        .person("save", json!({ "offer": offered["offer"]["id"] }))
        .await
        .unwrap();
    let (section, photos) = (
        &saved["section"]["id"],
        &saved["section"]["fields"][1]["id"],
    );
    let name = &saved["section"]["fields"][0]["id"];
    let list = json!({ "file": ["p/b.jpg", "p/a, 2.jpg"] });
    let one = json!({ "file": "p/a.jpg" });
    let add = json!([
        { "op": "add", "section": section, "row": "k-0", "values": { name.as_str().unwrap(): { "text": "Lake" }, photos.as_str().unwrap(): list } },
        { "op": "add", "section": section, "row": "k-1", "values": { name.as_str().unwrap(): { "text": "Farm" }, photos.as_str().unwrap(): one } }]);
    let wrote = w
        .person("write", json!({ "key": "k", "ops": add }))
        .await
        .unwrap();
    assert_eq!(wrote, json!({}));
    let all = json!({ "section": section });
    let before = w.person("rows", all.clone()).await.unwrap()["rows"].clone();

    let file = w.person("export", all.clone()).await.unwrap();
    let again = json!({ "section": section, "text": file["text"] });
    let shown = w.person("preview", again).await.unwrap();
    assert_eq!(
        (&shown["count"], &shown["change_count"], &shown["same"]),
        (&json!(0), &json!(0), &json!(2)),
        "{shown}"
    );

    let read = w
        .agent("sections.read", json!({ "section": "Cabins" }))
        .await
        .unwrap();
    let rows = read["rows"].clone();
    w.agent(
        "sections.write",
        json!({ "section": "Cabins", "rows": rows }),
    )
    .await
    .unwrap();
    let after = w.person("rows", all).await.unwrap()["rows"].clone();
    for (before, after) in before
        .as_array()
        .unwrap()
        .iter()
        .zip(after.as_array().unwrap())
    {
        assert_eq!(before["values"], after["values"]);
    }
    assert_eq!(after[1]["values"][photos.as_str().unwrap()], list);
}
