//! Sections in the store: offers, undo, rows written together, and what a restart keeps.

use ark_core::section::{Section, SectionError, Value};
use ark_store::sections::{Batch, Offer, Search, SectionsError, MAX_ROWS};
use ark_store::Store;
use serde_json::{json, Value as Json};

const SCOPE: &str = "book";

fn offer(store: &Store, value: Json) -> Result<Section, SectionsError> {
    let offer: Offer = serde_json::from_value(value).unwrap();
    store.put_offer(SCOPE, &offer)?;
    store.save_offer(SCOPE, &offer.id)
}

fn edit(rev: u64, changes: Json) -> Json {
    json!({ "id": "o", "by": "editor", "proposal": "edit", "section": "scenes", "base_rev": rev, "changes": changes })
}

fn batch(key: &str, ops: Json) -> Batch {
    serde_json::from_value(json!({ "key": key, "by": "user", "ops": ops })).unwrap()
}

fn search(text: &str, after: Option<&str>) -> Search {
    let (text, after) = (text.to_string(), after.map(str::to_string));
    let sort = None;
    Search {
        text,
        sort,
        after,
        ..Search::default()
    }
}

fn refused<T: std::fmt::Debug>(result: Result<T, SectionsError>) -> SectionError {
    match result {
        Err(SectionsError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Places, and scenes that happen in one.
fn book(store: &Store) {
    for shape in [
        json!({ "id": "places", "title": "Places", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "free", "label": "Free", "kind": "number", "min": "0" }] }),
        json!({ "id": "scenes", "title": "Scenes", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "place", "label": "Place", "kind": "link", "section": "places" },
            { "id": "fee", "label": "Fee", "kind": "money", "currency": "USD", "total": true }] }),
    ] {
        offer(
            store,
            json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape }),
        )
        .unwrap();
    }
    let ops = json!([
        { "op": "add", "section": "places", "row": "start-0", "values": { "name": { "text": "Pier" }, "free": { "number": "2" } } },
        { "op": "add", "section": "scenes", "row": "start-1", "values": { "name": { "text": "Opening" }, "place": { "link": "start-0" }, "fee": { "money": 1050 } } }]);
    store.write_rows(SCOPE, &batch("start", ops)).unwrap();
}

#[test]
fn an_offer_changes_nothing_until_it_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let before = store.sections(SCOPE).unwrap();
    let change = json!([{ "change": "add_field", "field": { "id": "mood", "label": "Mood", "kind": "text" } }]);
    let offered: Offer = serde_json::from_value(edit(0, change.clone())).unwrap();
    assert_eq!(store.put_offer(SCOPE, &offered).unwrap().fields.len(), 4);
    assert_eq!(store.sections(SCOPE).unwrap(), before);
    store.discard_offer(SCOPE, "o").unwrap();
    assert_eq!(store.sections(SCOPE).unwrap(), before);
    assert!(store.section_offers(SCOPE).unwrap().is_empty());

    offer(&store, edit(0, change.clone())).unwrap();
    assert_eq!(refused(offer(&store, edit(0, change))), SectionError::Stale);
}

#[test]
fn a_removed_field_comes_back_with_its_values_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = Store::open(dir.path()).unwrap();
        book(&store);
        offer(
            &store,
            edit(0, json!([{ "change": "remove_field", "id": "fee" }])),
        )
        .unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    let back = store.undo_section(SCOPE, "scenes").unwrap().unwrap();
    assert!(!back.field("fee").unwrap().removed);
    let row = store.section_row(SCOPE, "start-1").unwrap();
    assert_eq!(row.values["fee"], Value::Money(1050));
    assert_eq!(
        refused(store.undo_section(SCOPE, "scenes")),
        SectionError::NotEmpty
    );
}

#[test]
fn undoing_an_empty_new_section_takes_it_away() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let shape = json!({ "id": "songs", "title": "Songs", "fields": [{ "id": "name", "label": "Name", "kind": "text" }] });
    offer(
        &store,
        json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape }),
    )
    .unwrap();
    assert_eq!(store.undo_section(SCOPE, "songs").unwrap(), None);
    assert!(store.sections(SCOPE).unwrap().is_empty());
}

#[test]
fn rows_change_together_once_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let free = |store: &Store| store.section_row(SCOPE, "start-0").unwrap().values["free"].clone();
    let take = |key: &str, row: &str, by: &str| {
        batch(
            key,
            json!([
                { "op": "add", "section": "scenes", "row": row, "values": { "name": { "text": "Night" }, "place": { "link": "start-0" } } },
                { "op": "increase", "row": "start-0", "field": "free", "by": by }]),
        )
    };
    // The second change fails, so the first is not there either.
    let short = refused(store.write_rows(SCOPE, &take("k1", "k1-0", "-3")));
    assert!(matches!(short, SectionError::BelowMinimum { .. }));
    assert_eq!(store.count_section_rows(SCOPE, "scenes").unwrap(), 1);

    let sale = take("k2", "k2-0", "-1");
    store.write_rows(SCOPE, &sale).unwrap();
    store.write_rows(SCOPE, &sale).unwrap();
    assert_eq!(free(&store), Value::Number(1.into()));
    assert_eq!(
        refused(store.write_rows(SCOPE, &take("k2", "k2-1", "-1"))),
        SectionError::Taken("k2".into())
    );

    store.undo_rows(SCOPE, "k2").unwrap();
    assert_eq!(free(&store), Value::Number(2.into()));
    assert_eq!(store.count_section_rows(SCOPE, "scenes").unwrap(), 1);
    assert_eq!(refused(store.undo_rows(SCOPE, "k2")), SectionError::Stale);
}

#[test]
fn an_edit_of_an_old_row_is_told_and_undo_never_covers_a_later_one() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let set = |key: &str, rev: u64, name: &str| {
        batch(
            key,
            json!([{ "op": "set", "row": "start-1", "rev": rev, "values": { "name": { "text": name } } }]),
        )
    };
    store.write_rows(SCOPE, &set("a", 1, "Dawn")).unwrap();
    assert_eq!(
        refused(store.write_rows(SCOPE, &set("b", 1, "Dusk"))),
        SectionError::Stale
    );
    store.write_rows(SCOPE, &set("c", 2, "Dusk")).unwrap();
    assert_eq!(refused(store.undo_rows(SCOPE, "a")), SectionError::Stale);
    let remove = batch("d", json!([{ "op": "remove", "row": "start-1", "rev": 3 }]));
    store.write_rows(SCOPE, &remove).unwrap();
    store.undo_rows(SCOPE, "d").unwrap();
    let row = store.section_row(SCOPE, "start-1").unwrap();
    assert_eq!(row.values["name"], Value::Text("Dusk".into()));
}

#[test]
fn a_link_needs_a_row_of_its_section_and_projects_do_not_mix() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    for target in ["start-1", "nowhere"] {
        let ops = json!([{ "op": "set", "row": "start-1", "rev": 1, "values": { "place": { "link": target } } }]);
        assert_eq!(
            refused(store.write_rows(SCOPE, &batch("l", ops))),
            SectionError::UnknownRow(target.into())
        );
    }
    assert!(store.sections("other").unwrap().is_empty());
    assert!(store.section_row("other", "start-1").is_err());
}

#[test]
fn a_full_section_pages_in_order_and_refuses_one_more() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    store
        .transact_records(SCOPE, |tx| {
            for seq in 2..=MAX_ROWS as u64 {
                let id = format!("r{seq}");
                let row = json!({ "id": id, "section": "scenes", "seq": seq, "rev": 1, "by": "user", "values": { "name": { "text": id } } });
                tx.put_record("section_row", &format!("{SCOPE}/{id}"), &row)?;
            }
            Ok::<_, ark_store::StoreError>(())
        })
        .unwrap();
    let started = std::time::Instant::now();
    let first = store
        .find_rows(SCOPE, "scenes", &search("", None), 200)
        .unwrap();
    let after = first.rows.last().map(|row| row.id.as_str());
    let second = store
        .find_rows(SCOPE, "scenes", &search("", after), 200)
        .unwrap();
    eprintln!("two pages of {MAX_ROWS} rows: {:?}", started.elapsed());
    assert_eq!((first.rows.len(), first.more), (200, true));
    assert_eq!(first.rows[0].seq, MAX_ROWS as u64);
    assert_eq!(second.rows[0].seq, MAX_ROWS as u64 - 200);
    let started = std::time::Instant::now();
    let opening = store
        .find_rows(SCOPE, "scenes", &search("ÓPÉNÍNG", None), 200)
        .unwrap();
    eprintln!("a search of {MAX_ROWS} rows: {:?}", started.elapsed());
    assert_eq!((opening.rows.len(), opening.more), (1, false));
    assert_eq!(opening.names["start-0"], "Pier");
    let more = json!([{ "op": "add", "section": "scenes", "row": "m-0", "values": { "name": { "text": "x" } } }]);
    let started = std::time::Instant::now();
    assert!(matches!(
        refused(store.write_rows(SCOPE, &batch("m", more))),
        SectionError::TooMany { .. }
    ));
    eprintln!("one write: {:?}", started.elapsed());
    // A row put back counts too.
    let remove = json!([{ "op": "remove", "row": "r2", "rev": 1 }]);
    store.write_rows(SCOPE, &batch("out", remove)).unwrap();
    let more = json!([{ "op": "add", "section": "scenes", "row": "in-0", "values": { "name": { "text": "x" }, "place": { "link": "start-0" } } }]);
    store.write_rows(SCOPE, &batch("in", more)).unwrap();
    assert!(matches!(
        refused(store.undo_rows(SCOPE, "out")),
        SectionError::TooMany { .. }
    ));
    let at_pier = store
        .find_rows(SCOPE, "scenes", &search("pier", None), 200)
        .unwrap();
    assert_eq!(at_pier.rows.len(), 2, "a search finds a linked row's name");
}

#[test]
fn a_batch_sent_again_long_after_still_runs_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let take = |key: &str, by: &str| {
        batch(
            key,
            json!([{ "op": "increase", "row": "start-0", "field": "free", "by": by }]),
        )
    };
    store.write_rows(SCOPE, &take("first", "-1")).unwrap();
    for i in 0..201 {
        store
            .write_rows(SCOPE, &take(&format!("n{i}"), "1"))
            .unwrap();
    }
    store.write_rows(SCOPE, &take("first", "-1")).unwrap();
    let row = store.section_row(SCOPE, "start-0").unwrap();
    assert_eq!(row.values["free"], Value::Number(202.into()));
    assert_eq!(
        refused(store.undo_rows(SCOPE, "first")),
        SectionError::Stale
    );
    store.undo_rows(SCOPE, "n200").unwrap();
    for i in 0..201 {
        assert_eq!(
            refused(store.write_rows(SCOPE, &take("n200", "1"))),
            SectionError::Stale,
            "undone, {i} batches ago"
        );
        store
            .write_rows(SCOPE, &take(&format!("m{i}"), "1"))
            .unwrap();
    }
}

#[test]
fn an_undo_never_touches_what_a_later_batch_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let write = |key: &str, op: Json| store.write_rows(SCOPE, &batch(key, json!([op])));
    let add = |row: &str| json!({ "op": "add", "section": "scenes", "row": row, "values": { "name": { "text": "First" } } });
    let set =
        json!({ "op": "set", "row": "a-0", "rev": 1, "values": { "name": { "text": "Second" } } });
    write("a", add("a-0")).unwrap();
    write("b", set).unwrap();
    assert_eq!(refused(store.undo_rows(SCOPE, "a")), SectionError::Stale);
    // Newest first, each one goes back.
    store.undo_rows(SCOPE, "b").unwrap();
    let row = store.section_row(SCOPE, "a-0").unwrap();
    assert_eq!(row.values["name"], Value::Text("First".into()));
    assert_eq!(row.rev, 3, "a revision is never seen twice");
    store.undo_rows(SCOPE, "a").unwrap();
    // The id of a row that is gone names no other one.
    for row in ["a-0", "c", "c-x", "-0"] {
        assert_eq!(refused(write("c", add(row))), SectionError::RowId);
    }
}

#[test]
fn a_row_does_not_come_back_without_its_section() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let shape = json!({ "id": "cast", "title": "Cast", "fields": [{ "id": "name", "label": "Name", "kind": "text" }] });
    offer(
        &store,
        json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape }),
    )
    .unwrap();
    let add = json!([{ "op": "add", "section": "cast", "row": "in-0", "values": { "name": { "text": "Ana" } } }]);
    store.write_rows(SCOPE, &batch("in", add)).unwrap();
    let remove = json!([{ "op": "remove", "row": "in-0", "rev": 1 }]);
    store.write_rows(SCOPE, &batch("out", remove)).unwrap();
    store.undo_section(SCOPE, "cast").unwrap();
    assert_eq!(
        refused(store.undo_rows(SCOPE, "out")),
        SectionError::UnknownSection("cast".into())
    );
}

#[test]
fn two_projects_may_use_the_same_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let shape = json!({ "id": "scenes", "title": "Scenes", "fields": [{ "id": "name", "label": "Name", "kind": "text" }] });
    let offer: Offer = serde_json::from_value(
        json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape }),
    )
    .unwrap();
    store.put_offer("other", &offer).unwrap();
    store.save_offer("other", "new").unwrap();
    let ops = json!([{ "op": "add", "section": "scenes", "row": "start-1", "values": { "name": { "text": "Theirs" } } }]);
    store.write_rows("other", &batch("start", ops)).unwrap();
    store.undo_rows("other", "start").unwrap();
    let mine = store.section_row(SCOPE, "start-1").unwrap();
    assert_eq!(mine.values["name"], Value::Text("Opening".into()));
}

#[test]
fn other_full_sections_do_not_slow_one_down() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    // 40 is the most a project has; it takes a while to fill.
    let full = std::env::var("ARK_FULL_SECTIONS").map_or(3, |n| n.parse().unwrap());
    store
        .transact_records(SCOPE, |tx| {
            for section in 0..full {
                let of = match section {
                    0 => "scenes".to_string(),
                    n => format!("full{n}"),
                };
                for seq in 2..MAX_ROWS as u64 {
                    let id = format!("{of}-{seq}");
                    let row = json!({ "id": id, "section": of, "seq": seq, "rev": 1, "by": "user", "values": { "name": { "text": id }, "place": { "link": "start-0" } } });
                    tx.insert_record("section_row", &format!("{SCOPE}/{id}"), &row)?;
                }
            }
            Ok::<_, ark_store::StoreError>(())
        })
        .unwrap();
    let timed = |what: &str, run: &dyn Fn()| {
        let started = std::time::Instant::now();
        run();
        let took = started.elapsed();
        eprintln!("{what}: {took:?}");
        assert!(took.as_secs() < 2, "{what} took {took:?}");
    };
    timed("a page", &|| {
        store
            .find_rows(SCOPE, "scenes", &search("", None), 200)
            .unwrap();
    });
    timed("a search of every row", &|| {
        store
            .find_rows(SCOPE, "scenes", &search("zzz", None), 200)
            .unwrap();
    });
    timed("a write", &|| {
        let ops = json!([{ "op": "set", "row": "start-1", "rev": 1, "values": { "name": { "text": "x" } } }]);
        store.write_rows(SCOPE, &batch("w", ops)).unwrap();
    });
    timed("100 rows added, removed and put back", &|| {
        let rows = |op: fn(usize) -> Json| Json::Array((0..100).map(op).collect());
        let add = rows(
            |i| json!({ "op": "add", "section": "places", "row": format!("in-{i}"), "values": { "name": { "text": "p" } } }),
        );
        let remove = rows(|i| json!({ "op": "remove", "row": format!("in-{i}"), "rev": 1 }));
        store.write_rows(SCOPE, &batch("in", add)).unwrap();
        store.write_rows(SCOPE, &batch("out", remove)).unwrap();
        store.undo_rows(SCOPE, "out").unwrap();
    });
}

#[test]
fn nothing_is_left_pointing_at_what_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let linked = SectionError::Linked("start-0".into());
    let pier = json!({ "op": "remove", "row": "start-0", "rev": 1 });
    let scene = json!({ "op": "remove", "row": "start-1", "rev": 1 });
    assert_eq!(
        refused(store.write_rows(SCOPE, &batch("a", json!([pier])))),
        linked
    );
    // Both together are fine, in any order, and come back together.
    store
        .write_rows(SCOPE, &batch("b", json!([pier, scene])))
        .unwrap();
    store.undo_rows(SCOPE, "b").unwrap();
    assert_eq!(store.count_section_rows(SCOPE, "scenes").unwrap(), 1);
    // The place came with "start"; a scene written since needs it.
    let empty = tempfile::tempdir().unwrap();
    let store = Store::open(empty.path()).unwrap();
    book(&store);
    let ops = json!([{ "op": "add", "section": "scenes", "row": "night-0", "values": { "name": { "text": "Night" }, "place": { "link": "start-0" } } }]);
    store.write_rows(SCOPE, &batch("night", ops)).unwrap();
    assert_eq!(refused(store.undo_rows(SCOPE, "start")), linked);

    let empty = tempfile::tempdir().unwrap();
    let store = Store::open(empty.path()).unwrap();
    book(&store);
    store.undo_rows(SCOPE, "start").unwrap();
    assert_eq!(
        refused(store.undo_section(SCOPE, "places")),
        SectionError::Linked("Places".into())
    );
}

#[test]
fn names_offers_and_sizes_have_limits() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let new = |id: &str, title: &str, icon: &str| {
        json!({ "id": format!("o-{id}"), "by": "user", "proposal": "new", "shape":
            { "id": id, "title": title, "icon": icon, "fields": [{ "id": "name", "label": "Name", "kind": "text" }] } })
    };
    assert_eq!(
        refused(offer(&store, new("p2", " PLACES ", ""))),
        SectionError::Taken(" PLACES ".into())
    );
    let long = "x".repeat(65);
    assert_eq!(
        refused(offer(&store, new("p3", "Songs", &long))),
        SectionError::Id
    );
    for i in 0..20 {
        let offer: Offer =
            serde_json::from_value(new(&format!("n{i}"), &format!("Song {i}"), "")).unwrap();
        store.put_offer(SCOPE, &offer).unwrap();
    }
    assert!(matches!(
        refused(offer(&store, new("last", "Last", ""))),
        SectionError::TooMany { .. }
    ));
    let text = "x".repeat(4000);
    let ops: Vec<Json> = (0..100)
        .map(|i| json!({ "op": "add", "section": "places", "row": format!("big-{i}"), "values": { "name": { "text": text.repeat(3) } } }))
        .collect();
    assert!(matches!(
        refused(store.write_rows(SCOPE, &batch("big", json!(ops)))),
        SectionError::TooBig(_)
    ));
}

#[test]
fn a_row_has_a_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let fields: Vec<Json> = (0..30)
        .map(|i| json!({ "id": format!("f{i}"), "label": format!("F{i}"), "kind": "text" }))
        .collect();
    let shape = json!({ "id": "long", "title": "Long", "fields": fields });
    offer(
        &store,
        json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape }),
    )
    .unwrap();
    let row = |key: &str, fields: usize| {
        let values: serde_json::Map<String, Json> = (0..fields)
            .map(|i| (format!("f{i}"), json!({ "text": "x".repeat(4000) })))
            .collect();
        json!([{ "op": "add", "section": "long", "row": format!("{key}-0"), "values": values }])
    };
    assert!(matches!(
        refused(store.write_rows(SCOPE, &batch("big", row("big", 30)))),
        SectionError::TooBig(_)
    ));
    store
        .write_rows(SCOPE, &batch("fits", row("fits", 15)))
        .unwrap();
}

#[test]
fn rows_come_sorted_with_totals_counts_and_what_links_to_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let state = json!([{ "change": "add_field", "field": { "id": "state", "label": "State", "kind": "choice", "options": [
        { "id": "draft", "label": "Draft" }, { "id": "final", "label": "Final" }] } }]);
    offer(&store, edit(0, state)).unwrap();
    let ops = json!([
        { "op": "add", "section": "places", "row": "more-0", "values": { "name": { "text": "attic" } } },
        { "op": "add", "section": "scenes", "row": "more-1", "values": { "name": { "text": "Night" }, "place": { "link": "more-0" }, "fee": { "money": 50 }, "state": { "choice": "final" } } },
        { "op": "add", "section": "scenes", "row": "more-2", "values": { "name": { "text": "Dawn" }, "place": { "link": "start-0" }, "state": { "choice": "draft" } } },
        { "op": "add", "section": "scenes", "row": "more-3", "values": { "name": { "text": "Fall" }, "fee": { "money": 7 }, "state": { "choice": "draft" } } }]);
    store.write_rows(SCOPE, &batch("more", ops)).unwrap();
    let find = |by: Json, limit: usize| {
        let by: Search = serde_json::from_value(by).unwrap();
        store.find_rows(SCOPE, "scenes", &by, limit).unwrap()
    };
    let ids =
        |by: Json| -> Vec<String> { find(by, 10).rows.into_iter().map(|row| row.id).collect() };
    assert_eq!(ids(json!({})), ["more-3", "more-2", "more-1", "start-1"]);
    let by = |field: &str, down: bool| json!({ "sort": { "field": field, "down": down } });
    assert_eq!(
        ids(by("name", false)),
        ["more-2", "more-3", "more-1", "start-1"]
    );
    // Nothing there goes last, both ways.
    assert_eq!(
        ids(by("fee", false)),
        ["more-3", "more-1", "start-1", "more-2"]
    );
    assert_eq!(
        ids(by("fee", true)),
        ["start-1", "more-1", "more-3", "more-2"]
    );
    assert_eq!(
        ids(by("place", false)),
        ["more-1", "more-2", "start-1", "more-3"]
    );
    assert_eq!(
        ids(by("state", true)),
        ["more-1", "more-3", "more-2", "start-1"]
    );

    // The totals are of all rows found, not of the page.
    let page = find(json!({ "sort": { "field": "fee" }, "after": "more-3" }), 1);
    assert_eq!(
        (page.rows[0].id.as_str(), page.more, page.count),
        ("more-1", true, 4)
    );
    assert_eq!(page.totals["fee"], Value::Money(1107));
    assert_eq!(page.counts["state"]["draft"], 2);
    let some = find(json!({ "search": "pier" }), 10);
    assert_eq!((some.count, &some.totals["fee"]), (2, &Value::Money(1050)));

    let linking = store.linking_rows(SCOPE, "start-0", 1).unwrap();
    assert_eq!(
        (linking.len(), linking[0].count, linking[0].rows.len()),
        (1, 2, 1)
    );
    assert_eq!(linking[0].totals["fee"], Value::Money(1050));
    assert!(store.linking_rows(SCOPE, "more-1", 1).unwrap().is_empty());
}

#[test]
fn a_removed_section_comes_back_whole() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    assert_eq!(
        refused(store.remove_section(SCOPE, "places")),
        SectionError::Linked("Places".into())
    );
    let before = store.sections(SCOPE).unwrap();
    store.remove_section(SCOPE, "scenes").unwrap();
    assert_eq!(store.sections(SCOPE).unwrap().len(), 1);
    let gone = SectionError::UnknownSection("scenes".into());
    let set = json!([{ "op": "set", "row": "start-1", "rev": 1, "values": {} }]);
    assert_eq!(refused(store.write_rows(SCOPE, &batch("s", set))), gone);
    assert_eq!(
        refused(store.find_rows(SCOPE, "scenes", &search("", None), 9)),
        gone
    );
    // Its place goes meanwhile, so that link comes back empty.
    let pier = json!([{ "op": "remove", "row": "start-0", "rev": 1 }]);
    store.write_rows(SCOPE, &batch("p", pier)).unwrap();
    store.undo_section(SCOPE, "scenes").unwrap();
    assert_eq!(store.sections(SCOPE).unwrap()[1].fields, before[1].fields);
    let row = store.section_row(SCOPE, "start-1").unwrap();
    assert_eq!(row.values["name"], Value::Text("Opening".into()));
    assert!(!row.values.contains_key("place"));
}

#[test]
fn a_full_table_comes_in_and_goes_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let row = |i: usize| {
        let name = Some(Value::Text(format!("Place {i}")));
        std::collections::BTreeMap::from([("name".to_string(), name)])
    };
    let rows: Vec<_> = (0..MAX_ROWS - 1).map(row).collect();
    let started = std::time::Instant::now();
    let import = || store.import_rows(SCOPE, "places", "all", "user", rows.clone(), Vec::new());
    import().unwrap();
    import().unwrap();
    eprintln!("{} rows in: {:?}", rows.len(), started.elapsed());
    assert_eq!(store.count_section_rows(SCOPE, "places").unwrap(), MAX_ROWS);
    let started = std::time::Instant::now();
    store.undo_rows(SCOPE, "all").unwrap();
    eprintln!("and out: {:?}", started.elapsed());
    assert_eq!(store.count_section_rows(SCOPE, "places").unwrap(), 1);
}

#[test]
fn a_section_comes_back_only_when_there_is_room_and_what_it_links_to_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    store.remove_section(SCOPE, "scenes").unwrap();
    store.remove_section(SCOPE, "places").unwrap();
    assert_eq!(
        refused(store.undo_section(SCOPE, "scenes")),
        SectionError::UnknownSection("places".into())
    );
    store.undo_section(SCOPE, "places").unwrap();
    for i in 0..39 {
        let shape = json!({ "id": format!("s{i}"), "title": format!("S{i}"), "fields": [{ "id": "name", "label": "Name", "kind": "text" }] });
        let new = json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape });
        offer(&store, new).unwrap();
    }
    assert!(matches!(
        refused(store.undo_section(SCOPE, "scenes")),
        SectionError::TooMany { .. }
    ));
    store.remove_section(SCOPE, "s0").unwrap();
    store.undo_section(SCOPE, "scenes").unwrap();
    assert!(store
        .find_rows(SCOPE, "scenes", &search("", None), 9)
        .is_ok());
}

#[test]
fn a_new_section_is_saved_with_its_first_rows_and_undone_with_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let props = |id: &str, rows: Json| {
        json!({ "id": id, "by": "chat", "proposal": "new", "rows": rows, "shape": { "id": "props", "title": "Props", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "scene", "label": "Scene", "kind": "link", "section": "scenes" },
            { "id": "price", "label": "Price", "kind": "money", "currency": "USD" }] } })
    };
    let lamp = json!({ "name": { "text": "Lamp" }, "scene": { "link": "start-1" }, "price": { "money": 900 } });
    let nameless = props("a", json!([lamp, { "price": { "money": 1 } }]));
    let nameless: Offer = serde_json::from_value(nameless).unwrap();
    let why = refused(store.put_offer(SCOPE, &nameless));
    assert_eq!(why, SectionError::NameField);

    let first: Offer = serde_json::from_value(props("a", json!([lamp]))).unwrap();
    store.put_offer(SCOPE, &first).unwrap();
    let rows = json!([lamp, { "name": { "text": "Rope" } }]);
    let again: Offer = serde_json::from_value(props("b", rows)).unwrap();
    store.put_offer(SCOPE, &again).unwrap();
    let waiting = store.section_offers(SCOPE).unwrap();
    assert_eq!(waiting.len(), 1, "the same section offered again");
    assert_eq!(waiting[0].names["start-1"], "Opening");
    assert_eq!(store.sections(SCOPE).unwrap().len(), 2);

    store.save_offer(SCOPE, "b").unwrap();
    let found = store
        .find_rows(SCOPE, "props", &search("", None), 10)
        .unwrap();
    assert_eq!(found.count, 2);
    assert_eq!(found.rows[0].by, "chat");
    assert!(found.totals.is_empty(), "nobody asked to add prices up");
    assert!(store.undo_section(SCOPE, "props").unwrap().is_none());
    assert_eq!(store.sections(SCOPE).unwrap().len(), 2);
    assert!(store.section_row(SCOPE, "props-0").is_err());

    // What the person wrote after keeps it.
    let mut third = props("c", json!([lamp]));
    third["shape"]["id"] = json!("tools");
    offer(&store, third).unwrap();
    let add = json!([{ "op": "add", "section": "tools", "row": "mine-0", "values": { "name": { "text": "Saw" } } }]);
    store.write_rows(SCOPE, &batch("mine", add)).unwrap();
    let why = refused(store.undo_section(SCOPE, "tools"));
    assert_eq!(why, SectionError::NotEmpty);
    let kept = store.find_rows(SCOPE, "tools", &search("", None), 10);
    assert_eq!(kept.unwrap().count, 2);
}

#[test]
fn an_offer_that_links_to_a_removed_section_does_not_hide_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let props = json!({ "id": "a", "by": "chat", "proposal": "new", "rows": [{ "name": { "text": "Lamp" }, "scene": { "link": "start-1" } }],
        "shape": { "id": "props", "title": "Props", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "scene", "label": "Scene", "kind": "link", "section": "scenes" }] } });
    let props: Offer = serde_json::from_value(props).unwrap();
    store.put_offer(SCOPE, &props).unwrap();
    store.remove_section(SCOPE, "scenes").unwrap();
    assert!(store.section_offers(SCOPE).unwrap()[0].shape.is_none());
    store.undo_section(SCOPE, "scenes").unwrap();
    assert!(store.section_offers(SCOPE).unwrap()[0].shape.is_some());
    store.save_offer(SCOPE, "a").unwrap();
}

#[test]
fn a_field_adds_up_only_when_it_is_told_to() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    book(&store);
    let set =
        |field: &str, total: bool| json!([{ "change": "set_total", "id": field, "total": total }]);
    offer(&store, edit(0, set("fee", false))).unwrap();
    let found = |store: &Store| store.find_rows(SCOPE, "scenes", &search("", None), 10);
    assert!(found(&store).unwrap().totals.is_empty());
    let why = refused(offer(&store, edit(1, set("place", true))));
    assert!(matches!(why, SectionError::WrongKind { .. }));
    store.undo_section(SCOPE, "scenes").unwrap();
    assert_eq!(found(&store).unwrap().totals["fee"], Value::Money(1050));
}
