//! What a plugin's code can reach through the store, as the hostile code it may be.

use std::collections::BTreeMap;

use ark_core::plugin::{suggest, Links, Origin, Plugin, PluginError};
use ark_core::section::{SectionError, Value};
use ark_store::plugins::{
    Installed, PluginOffer, PluginWrite, PluginsError, MAX_PLUGIN_OFFERS, TRIED, WRITES_A_DAY,
};
use ark_store::sections::{Batch, Found, Offer, Search};
use ark_store::Store;
use serde_json::{json, Value as Json};

const SCOPE: &str = "library";
const NOW: u64 = 1_800_000_000_000;

/// A store and the folder it is in.
struct Kept(Store, #[allow(dead_code)] tempfile::TempDir);

impl std::ops::Deref for Kept {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.0
    }
}

/// Books, loans of them, and members the plugin never asks for.
fn library() -> Kept {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    for shape in [
        json!({ "id": "s-members", "title": "Members", "fields": [
            { "id": "m1", "label": "Name", "kind": "text" }] }),
        json!({ "id": "s-books", "title": "Books", "fields": [
            { "id": "b1", "label": "Name", "kind": "text" },
            { "id": "b2", "label": "Copies", "kind": "number", "min": "0" },
            { "id": "b3", "label": "Paid to", "kind": "text" },
            { "id": "b4", "label": "State", "kind": "choice", "options": [
                { "id": "o1", "label": "Out" }, { "id": "o2", "label": "Lost" }] }] }),
        json!({ "id": "s-loans", "title": "Loans", "fields": [
            { "id": "l1", "label": "Name", "kind": "text" },
            { "id": "l2", "label": "Number", "kind": "number" },
            { "id": "l3", "label": "Book", "kind": "link", "section": "s-books" },
            { "id": "l4", "label": "After", "kind": "link", "section": "s-loans" }] }),
    ] {
        let offer = json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape });
        let offer: Offer = serde_json::from_value(offer).unwrap();
        store.put_offer(SCOPE, &offer).unwrap();
        store.save_offer(SCOPE, "new").unwrap();
    }
    person(
        &store,
        "start",
        json!([
        { "op": "add", "section": "s-members", "row": "start-0", "values": { "m1": { "text": "Ada" } } },
        { "op": "add", "section": "s-books", "row": "start-1", "values": { "b1": { "text": "Atlas" }, "b2": { "number": "2" }, "b3": { "text": "secret" }, "b4": { "choice": "o2" } } },
        { "op": "add", "section": "s-books", "row": "start-2", "values": { "b1": { "text": "Birds" }, "b2": { "number": "1" }, "b4": { "choice": "o1" } } }]),
    );
    Kept(store, dir)
}

fn person(store: &Store, key: &str, ops: Json) {
    let batch: Batch =
        serde_json::from_value(json!({ "key": key, "by": "user", "ops": ops })).unwrap();
    store.write_rows(SCOPE, &batch).unwrap();
}

fn desk() -> Plugin {
    serde_json::from_value(json!({
        "id": "desk", "name": "Desk", "version": "1", "source": "here", "code": "ark.send(1)",
        "tables": [
            { "role": "books", "title": "Books", "access": "write", "fields": [
                { "name": "title", "label": "Name", "kind": "text" },
                { "name": "copies", "label": "Copies", "kind": "number" },
                { "name": "state", "label": "State", "kind": "choice", "options": [{ "name": "out", "label": "Out" }] }] },
            { "role": "loans", "title": "Loans", "access": "write", "fields": [
                { "name": "who", "label": "Name", "kind": "text" },
                { "name": "number", "label": "Number", "kind": "number" },
                { "name": "book", "label": "Book", "kind": "link", "role": "books" },
                { "name": "after", "label": "After", "kind": "link", "role": "loans" }] }] }))
    .unwrap()
}

fn installed() -> Kept {
    let store = library();
    let links = suggest(&desk(), &store.sections(SCOPE).unwrap());
    store.install_plugin(SCOPE, desk(), links, None).unwrap();
    store
}

fn write(store: &Store, key: &str, ops: Json) -> Result<BTreeMap<usize, String>, PluginsError> {
    write_at(store, key, ops, NOW)
}

fn write_at(
    store: &Store,
    key: &str,
    ops: Json,
    at: u64,
) -> Result<BTreeMap<usize, String>, PluginsError> {
    let write: PluginWrite = serde_json::from_value(json!({ "key": key, "ops": ops })).unwrap();
    store.write_plugin_rows(SCOPE, "desk", &write, at)
}

fn rows(store: &Store, role: &str, by: Json) -> Result<Found, PluginsError> {
    let by: Search = serde_json::from_value(by).unwrap();
    store.plugin_rows(SCOPE, "desk", role, &by, 100)
}

fn refused<T: std::fmt::Debug>(result: Result<T, PluginsError>) -> PluginError {
    match result {
        Err(PluginsError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn number(store: &Store, row: &str, field: &str) -> Option<Value> {
    let row = store.section_row(SCOPE, row).unwrap();
    row.values.get(field).cloned()
}

#[test]
fn it_reads_only_what_it_named_and_in_its_own_words() {
    let store = installed();
    let found = rows(&store, "books", json!({})).unwrap();
    let said = serde_json::to_string(&found).unwrap();
    for hidden in [
        "secret", "Paid", "b1", "b3", "o1", "o2", "Lost", "s-books", "user", "Ada",
    ] {
        assert!(!said.contains(hidden), "{hidden} in {said}");
    }
    assert_eq!(found.rows[0].values["title"], Value::Text("Birds".into()));
    assert_eq!(found.rows[0].values["state"], Value::Choice("out".into()));
    assert!(
        !found.rows[1].values.contains_key("state"),
        "an option it did not name"
    );

    assert_eq!(
        rows(&store, "books", json!({ "search": "atlas" }))
            .unwrap()
            .count,
        1
    );
    assert_eq!(
        rows(&store, "books", json!({ "search": "secret" }))
            .unwrap()
            .count,
        0,
        "a search must not tell what a hidden field holds"
    );
    let exact = json!({ "equals": { "title": { "text": "Atlas" } } });
    assert_eq!(rows(&store, "books", exact).unwrap().count, 1);
    for by in [
        json!({ "sort": { "field": "b3" } }),
        json!({ "equals": { "b3": { "text": "secret" } } }),
    ] {
        let why = refused(rows(&store, "books", by));
        assert_eq!(why, SectionError::UnknownField("b3".into()).into());
    }
    let why = refused(rows(&store, "s-members", json!({})));
    assert_eq!(why, PluginError::UnknownTable("s-members".into()));
}

#[test]
fn it_adds_rows_that_link_to_each_other_with_the_next_number_once() {
    let store = installed();
    let ops = json!([
        { "op": "add", "role": "loans", "name": "first", "values": { "who": { "is": { "text": "Ada" } }, "number": "next", "book": { "is": { "link": "start-1" } } } },
        { "op": "add", "role": "loans", "values": { "who": { "is": { "text": "Bo" } }, "number": "next", "after": { "added": "first" } } },
        { "op": "increase", "row": "start-1", "field": "copies", "by": "-1" }]);
    let added = write(&store, "k", ops.clone()).unwrap();
    assert_eq!(
        write(&store, "k", ops).unwrap(),
        added,
        "sent again, it runs once"
    );
    assert_eq!(
        number(&store, &added[&0], "l2"),
        Some(Value::Number(1.into()))
    );
    assert_eq!(
        number(&store, &added[&1], "l2"),
        Some(Value::Number(2.into()))
    );
    assert_eq!(
        number(&store, &added[&1], "l4"),
        Some(Value::Link(added[&0].clone()))
    );
    assert_eq!(
        number(&store, "start-1", "b2"),
        Some(Value::Number(1.into()))
    );
    let row = store.section_row(SCOPE, &added[&0]).unwrap();
    assert_eq!(row.by, "plugin: Desk");
    assert_eq!(row.wrote.unwrap().plugin.as_deref(), Some("desk"));

    let again = json!([{ "op": "add", "role": "loans", "values": { "who": { "is": { "text": "Cy" } }, "number": "next" } }]);
    let third = write(&store, "k2", again).unwrap();
    assert_eq!(
        number(&store, &third[&0], "l2"),
        Some(Value::Number(3.into()))
    );
}

#[test]
fn it_changes_nothing_it_was_not_given() {
    let store = installed();
    let member = json!([{ "op": "set", "row": "start-0", "rev": 1, "values": { "who": { "is": { "text": "x" } } } }]);
    assert_eq!(
        refused(write(&store, "a", member)),
        SectionError::UnknownRow("start-0".into()).into(),
        "a row of a section it has no table for reads as not there"
    );
    let cases = [
        json!([{ "op": "set", "row": "start-1", "rev": 1, "values": { "b3": { "is": { "text": "x" } } } }]),
        json!([{ "op": "set", "row": "start-1", "rev": 1, "values": { "state": { "is": { "choice": "o2" } } } }]),
        json!([{ "op": "set", "row": "start-1", "rev": 1, "values": { "title": { "is": { "file": "a.md" } } } }]),
        json!([{ "op": "add", "role": "loans", "values": { "who": { "is": { "text": "x" } }, "book": { "is": { "link": "start-0" } } } }]),
        json!([{ "op": "add", "role": "loans", "values": { "who": { "is": { "text": "x" } }, "book": { "added": "later" } } }]),
        // The second is refused, so the first is not kept.
        json!([{ "op": "increase", "row": "start-1", "field": "copies", "by": "5" },
               { "op": "increase", "row": "start-2", "field": "copies", "by": "-9" }]),
    ];
    for (at, ops) in cases.into_iter().enumerate() {
        refused(write(&store, &format!("b{at}"), ops));
    }
    assert_eq!(
        number(&store, "start-1", "b2"),
        Some(Value::Number(2.into()))
    );
    let below = json!([{ "op": "increase", "row": "start-2", "field": "copies", "by": "-9" }]);
    let min = 0.into();
    let field = "copies".to_string();
    assert_eq!(
        refused(write(&store, "c", below)),
        SectionError::BelowMinimum { field, min }.into(),
        "told in its own words"
    );
    let remove = json!({ "key": "d", "ops": [{ "op": "remove", "row": "start-1", "rev": 1 }] });
    assert!(serde_json::from_value::<PluginWrite>(remove).is_err());

    let mut reader = desk();
    reader.tables[0].access = Default::default();
    let links = suggest(&reader, &store.sections(SCOPE).unwrap());
    store.install_plugin(SCOPE, reader, links, None).unwrap();
    let ops = json!([{ "op": "increase", "row": "start-1", "field": "copies", "by": "1" }]);
    assert_eq!(
        refused(write(&store, "e", ops)),
        PluginError::ReadOnly("books".into())
    );
}

#[test]
fn what_it_does_never_ends_the_undo_of_the_person_and_all_of_it_can_go_back() {
    let store = installed();
    person(
        &store,
        "mine",
        json!([{ "op": "increase", "row": "start-2", "field": "b2", "by": "4" }]),
    );
    for at in 0..250 {
        let ops = json!([{ "op": "increase", "row": "start-1", "field": "copies", "by": "1" }]);
        write_at(&store, &format!("w{at}"), ops, NOW + at).unwrap();
    }
    store.undo_rows(SCOPE, "mine").unwrap();
    assert_eq!(
        number(&store, "start-2", "b2"),
        Some(Value::Number(1.into()))
    );

    let changes = store.plugin_changes(SCOPE, "desk", u64::MAX, 1000).unwrap();
    assert_eq!(changes.len(), 250);
    assert_eq!(
        changes[0].rows,
        BTreeMap::from([("s-books".to_string(), 1)])
    );
    assert!(
        store.undo_rows(SCOPE, &changes[1].key).is_err(),
        "one with a later change over it waits for that one"
    );
    let half = changes[124].at;
    assert_eq!(
        store.undo_plugin_since(SCOPE, "desk", half).unwrap(),
        (125, 0)
    );
    assert_eq!(
        number(&store, "start-1", "b2"),
        Some(Value::Number(127.into()))
    );
    assert_eq!(store.undo_plugin_since(SCOPE, "desk", 0).unwrap(), (125, 0));
    assert_eq!(
        number(&store, "start-1", "b2"),
        Some(Value::Number(2.into()))
    );
    assert!(store
        .plugin_changes(SCOPE, "desk", u64::MAX, 1000)
        .unwrap()
        .is_empty());
}

#[test]
fn a_change_of_the_person_over_one_of_the_plugin_stands() {
    let store = installed();
    let ops =
        json!([{ "op": "add", "role": "loans", "values": { "who": { "is": { "text": "Ada" } } } }]);
    let added = write(&store, "k", ops).unwrap();
    let key = store.plugin_changes(SCOPE, "desk", u64::MAX, 9).unwrap()[0]
        .key
        .clone();
    let row = &added[&0];
    person(
        &store,
        "gone",
        json!([{ "op": "remove", "row": row, "rev": 1 }]),
    );
    assert!(store.undo_rows(SCOPE, &key).is_err());
    store.undo_rows(SCOPE, "gone").unwrap();
    store.undo_rows(SCOPE, &key).unwrap();
    assert!(store.section_row(SCOPE, row).is_err());
}

#[test]
fn it_stops_at_its_limit_for_the_day_and_old_changes_are_let_go_after_thirty() {
    let store = installed();
    let one = || json!([{ "op": "increase", "row": "start-1", "field": "copies", "by": "1" }]);
    for at in 0..WRITES_A_DAY {
        write(&store, &format!("w{at}"), one()).unwrap();
    }
    assert_eq!(refused(write(&store, "more", one())), PluginError::Full);
    let day = 24 * 60 * 60 * 1000;
    write_at(&store, "more", one(), NOW + day).unwrap();
    let newest = |n| store.plugin_changes(SCOPE, "desk", u64::MAX, n).unwrap();
    let kept = newest(9)[0].key.clone();
    let old = newest(9)[1].key.clone();
    write_at(&store, "last", one(), NOW + 31 * day).unwrap();
    assert_eq!(newest(9).len(), 2, "the day before is gone");
    assert!(store.undo_rows(SCOPE, &old).is_err());
    store.undo_rows(SCOPE, &newest(1)[0].key).unwrap();
    store.undo_rows(SCOPE, &kept).unwrap();
}

#[test]
fn a_link_that_no_longer_holds_stops_it_and_says_which() {
    let store = installed();
    let edit = json!({ "id": "e", "by": "user", "proposal": "edit", "section": "s-books", "base_rev": store.sections(SCOPE).unwrap()[0].rev, "changes": [{ "change": "remove_field", "id": "b2" }] });
    let offer: Offer = serde_json::from_value(edit).unwrap();
    store.put_offer(SCOPE, &offer).unwrap();
    store.save_offer(SCOPE, "e").unwrap();
    let lost = PluginError::NotLinked {
        table: "Books".into(),
        field: Some("Copies".into()),
    };
    assert_eq!(refused(store.plugin_tables(SCOPE, "desk")), lost);
    assert_eq!(refused(rows(&store, "books", json!({}))), lost);
    assert_eq!(rows(&store, "loans", json!({})).unwrap().count, 0);
}

#[test]
fn links_of_the_wrong_kind_or_twice_the_same_are_refused() {
    let store = library();
    let good = suggest(&desk(), &store.sections(SCOPE).unwrap());
    let wrong = |change: &dyn Fn(&mut Links)| {
        let mut links = good.clone();
        change(&mut links);
        refused(store.install_plugin(SCOPE, desk(), links, None))
    };
    let field = |role: &'static str, name: &'static str, id: &'static str| {
        move |links: &mut Links| {
            let fields = &mut links.get_mut(role).unwrap().fields;
            fields.insert(name.into(), id.into());
        }
    };
    wrong(&field("books", "copies", "b1"));
    wrong(&field("loans", "book", "l4"));
    wrong(&|links| {
        let options = &mut links.get_mut("books").unwrap().options;
        options
            .get_mut("state")
            .unwrap()
            .insert("out".into(), "nope".into());
    });
    assert!(store.plugins(SCOPE).unwrap().is_empty());
}

#[test]
fn another_version_keeps_the_one_before_and_another_source_is_another_plugin() {
    let store = installed();
    let mut next = desk();
    next.version = "2".into();
    let links = store.plugins(SCOPE).unwrap()[0].now.links.clone();
    let now = store
        .install_plugin(SCOPE, next.clone(), links.clone(), None)
        .unwrap();
    assert_eq!(now.before.unwrap().plugin.version, "1");
    let mut other = next;
    other.source = "elsewhere".into();
    let why = refused(store.install_plugin(SCOPE, other, links, None));
    assert_eq!(why, PluginError::OtherSource("desk".into()));
    let back = store.restore_plugin(SCOPE, "desk").unwrap();
    assert_eq!(back.now.plugin.version, "1");
    refused(store.restore_plugin(SCOPE, "desk"));

    assert!(refused_scope(&store), "another project does not have it");
    store.remove_plugin(SCOPE, "desk").unwrap();
    assert_eq!(
        refused(rows(&store, "books", json!({}))),
        PluginError::UnknownPlugin("desk".into())
    );
}

fn refused_scope(store: &Store) -> bool {
    let by = Search::default();
    store
        .plugin_rows("elsewhere", "desk", "books", &by, 1)
        .is_err()
}

#[test]
fn a_write_sent_again_after_a_new_install_is_still_the_same_write() {
    let store = installed();
    let ops =
        json!([{ "op": "add", "role": "loans", "values": { "who": { "is": { "text": "Ada" } } } }]);
    let added = write(&store, "sale-1", ops.clone()).unwrap();
    let links = store.plugins(SCOPE).unwrap()[0].now.links.clone();
    store.remove_plugin(SCOPE, "desk").unwrap();
    store.install_plugin(SCOPE, desk(), links, None).unwrap();
    assert_eq!(write(&store, "sale-1", ops.clone()).unwrap(), added);
    assert_eq!(rows(&store, "loans", json!({})).unwrap().count, 1);
    let key = store.plugin_changes(SCOPE, "desk", u64::MAX, 1).unwrap()[0]
        .key
        .clone();
    store.undo_rows(SCOPE, &key).unwrap();
    let why = refused(write(&store, "sale-1", ops));
    assert_eq!(
        why,
        SectionError::Stale.into(),
        "undone, it is not said to be there"
    );
}

/// A stall that needs what a library does not have, and a field and an option it lacks.
fn stall() -> Plugin {
    serde_json::from_value(json!({
        "id": "stall", "name": "Stall", "version": "1", "source": "here", "code": "ark.send(1)",
        "tables": [
            { "role": "lines", "title": "Lines", "access": "write", "fields": [
                { "name": "what", "label": "Name", "kind": "text" },
                { "name": "of", "label": "Ticket", "kind": "link", "role": "tickets" },
                { "name": "book", "label": "Book", "kind": "link", "role": "books" }] },
            { "role": "books", "title": "Books", "access": "write", "fields": [
                { "name": "title", "label": "Name", "kind": "text" },
                { "name": "price", "label": "Price", "kind": "money" },
                { "name": "state", "label": "State", "kind": "choice", "options": [
                    { "name": "out", "label": "Out" }, { "name": "sold", "label": "Sold" }] }] },
            { "role": "tickets", "title": "Members", "access": "write", "fields": [
                { "name": "name", "label": "Name", "kind": "text" },
                { "name": "left", "label": "Left", "kind": "number", "min": "0", "total": true }] }] }))
    .unwrap()
}

#[test]
fn an_install_makes_what_is_missing_or_nothing() {
    let store = library();
    let before = store.sections(SCOPE).unwrap();
    let mut links = suggest(&stall(), &before);
    // The person wants new tickets, not their members.
    links.remove("tickets");
    let euros = || Some("EUR".to_string().try_into().unwrap());

    let why = refused(store.install_plugin(SCOPE, stall(), links.clone(), None));
    let price = PluginError::NotLinked {
        table: "Books".into(),
        field: Some("Price".into()),
    };
    assert_eq!(why, price, "an amount needs its currency");
    let mut twice = links.clone();
    twice.insert("tickets".into(), links["books"].clone());
    let why = refused(store.install_plugin(SCOPE, stall(), twice, euros()));
    assert_eq!(why, SectionError::Taken("Books".into()).into());
    assert_eq!(
        store.sections(SCOPE).unwrap(),
        before,
        "nothing is left half made"
    );
    assert!(store.plugins(SCOPE).unwrap().is_empty());

    store
        .install_plugin(SCOPE, stall(), links, euros())
        .unwrap();
    let now = store.sections(SCOPE).unwrap();
    let titles: Vec<&str> = now.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles.len(), before.len() + 2);
    assert!(titles.contains(&"Lines") && titles.contains(&"Members (Stall)"));
    let books = serde_json::to_value(now.iter().find(|s| s.id == "s-books").unwrap()).unwrap();
    assert_eq!(books["fields"][4]["currency"], "EUR");
    assert_eq!(books["fields"][3]["options"][2]["label"], "Sold");
    assert_eq!(books["fields"].as_array().unwrap().len(), 5);
    let tickets = now.iter().find(|s| s.title == "Members (Stall)").unwrap();
    let tickets = serde_json::to_value(tickets).unwrap();
    assert_eq!(tickets["fields"][1]["min"], "0");

    let ops = json!([
        { "op": "add", "role": "tickets", "name": "t", "values": { "name": { "is": { "text": "1" } }, "left": { "is": { "number": "3" } } } },
        { "op": "add", "role": "lines", "values": { "what": { "is": { "text": "Atlas" } }, "of": { "added": "t" } } }]);
    let write = serde_json::from_value(json!({ "key": "k", "ops": ops })).unwrap();
    assert_eq!(
        store
            .write_plugin_rows(SCOPE, "stall", &write, NOW)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_field_it_only_reads_is_never_written() {
    let store = library();
    let mut plugin = serde_json::to_value(desk()).unwrap();
    plugin["tables"][0]["fields"][0]["fixed"] = json!(true);
    let plugin: Plugin = serde_json::from_value(plugin).unwrap();
    let links = suggest(&plugin, &store.sections(SCOPE).unwrap());
    store.install_plugin(SCOPE, plugin, links, None).unwrap();
    let fixed = PluginError::ReadOnly("title".into());
    for op in [
        json!({ "op": "set", "row": "start-1", "rev": 1, "values": { "title": { "is": { "text": "x" } } } }),
        json!({ "op": "set", "row": "start-1", "rev": 1, "values": { "title": null } }),
        json!({ "op": "add", "role": "books", "values": { "title": { "is": { "text": "x" } } } }),
        json!({ "op": "increase", "row": "start-1", "field": "title", "by": "1" }),
        json!({ "op": "add", "role": "books", "values": { "title": "next" } }),
    ] {
        assert_eq!(refused(write(&store, "k", json!([op]))), fixed);
    }
    let less = json!([{ "op": "increase", "row": "start-1", "field": "copies", "by": "-1" }]);
    write(&store, "k", less).unwrap();
}

fn offered(id: &str, version: &str, source: &str) -> PluginOffer {
    let plugin = Plugin {
        id: id.into(),
        version: version.into(),
        source: source.into(),
        ..desk()
    };
    let by = "Clerk".into();
    PluginOffer { by, at: 0, plugin }
}

#[test]
fn a_changed_version_takes_the_place_of_the_original_which_stays_to_go_back_to() {
    let store = installed();
    let links = store.plugins(SCOPE).unwrap()[0].now.links.clone();
    let install = |plugin: Plugin| store.install_plugin(SCOPE, plugin, links.clone(), None);
    let changed = |source: &str, version: &str, origin: &str| Plugin {
        source: source.into(),
        version: version.into(),
        from: Some(Origin {
            source: origin.into(),
            version: "1".into(),
        }),
        ..desk()
    };
    let before = |done: Installed| done.before.unwrap().plugin.source;
    assert_eq!(
        before(install(changed("ann", "1", "here")).unwrap()),
        "here"
    );
    // Changed again, by the same or another: going back is still to the original.
    assert_eq!(
        before(install(changed("ann", "2", "here")).unwrap()),
        "here"
    );
    assert_eq!(
        before(install(changed("ben", "1", "here")).unwrap()),
        "here"
    );
    let back = store.restore_plugin(SCOPE, "desk").unwrap();
    assert_eq!(back.now.plugin, desk());
    // The original's next version takes the place of a changed one.
    install(changed("ann", "3", "here")).unwrap();
    let next = Plugin {
        version: "2".into(),
        ..desk()
    };
    assert_eq!(before(install(next).unwrap()), "ann");
    // One made from another plugin is not a changed one of this.
    let why = refused(install(changed("eve", "1", "elsewhere")));
    assert_eq!(why, PluginError::OtherSource("desk".into()));
}

#[test]
fn the_newest_offer_of_a_change_takes_the_place_of_the_one_that_waits() {
    let store = library();
    let changed = |source: &str, origin: &str| {
        let mut offer = offered("desk", "1", source);
        offer.plugin.from = Some(Origin {
            source: origin.into(),
            version: "1".into(),
        });
        offer
    };
    store.offer_plugin(SCOPE, &changed("ann", "here")).unwrap();
    store.offer_plugin(SCOPE, &changed("ben", "here")).unwrap();
    let waiting = store.plugin_offers(SCOPE).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].plugin.source, "ben");
    let other = store.offer_plugin(SCOPE, &changed("eve", "elsewhere"));
    assert_eq!(refused(other), PluginError::OtherSource("desk".into()));
}

#[test]
fn what_is_removed_and_put_back_keeps_the_version_to_go_back_to() {
    let store = installed();
    let links = store.plugins(SCOPE).unwrap()[0].now.links.clone();
    let next = Plugin {
        version: "2".into(),
        ..desk()
    };
    let install = |plugin: Plugin| store.install_plugin(SCOPE, plugin, links.clone(), None);
    install(next.clone()).unwrap();
    store.remove_plugin(SCOPE, "desk").unwrap();
    let back = install(next.clone()).unwrap();
    assert_eq!(back.before.unwrap().plugin, desk());
    // Another version added after a removal has nothing behind it.
    store.remove_plugin(SCOPE, "desk").unwrap();
    assert_eq!(install(desk()).unwrap().before, None);
}

#[test]
fn an_offered_plugin_does_nothing_until_the_person_installs_what_they_saw() {
    let store = library();
    let sections = store.sections(SCOPE).unwrap();
    let first = offered("desk", "1", "agent-1");
    store.offer_plugin(SCOPE, &first).unwrap();
    assert!(store.plugins(SCOPE).unwrap().is_empty());
    assert_eq!(
        refused(rows(&store, "books", json!({}))),
        PluginError::UnknownPlugin("desk".into())
    );
    assert_eq!(store.sections(SCOPE).unwrap(), sections);
    assert!(store.plugin_offers("elsewhere").unwrap().is_empty());

    // The agent changed it while the person was looking at the first.
    let second = offered("desk", "2", "agent-1");
    store.offer_plugin(SCOPE, &second).unwrap();
    assert_eq!(
        store.plugin_offers(SCOPE).unwrap(),
        std::slice::from_ref(&second)
    );
    let links = suggest(&first.plugin, &sections);
    let installed = store
        .install_plugin(SCOPE, first.plugin, links.clone(), None)
        .unwrap();
    assert_eq!(installed.now.plugin.version, "1");
    assert_eq!(
        store.plugin_offers(SCOPE).unwrap(),
        std::slice::from_ref(&second)
    );

    store
        .install_plugin(SCOPE, second.plugin.clone(), links, None)
        .unwrap();
    assert!(store.plugin_offers(SCOPE).unwrap().is_empty());
    let again = refused(store.offer_plugin(SCOPE, &second));
    assert_eq!(again, SectionError::Taken("Desk".into()).into());
}

#[test]
fn only_who_made_a_plugin_offers_another_version_of_it() {
    let store = installed();
    let other = PluginError::OtherSource("desk".into());
    let stolen = offered("desk", "2", "agent-2");
    assert_eq!(refused(store.offer_plugin(SCOPE, &stolen)), other);

    store
        .offer_plugin(SCOPE, &offered("shelf", "1", "agent-1"))
        .unwrap();
    let other = PluginError::OtherSource("shelf".into());
    let stolen = offered("shelf", "2", "agent-2");
    assert_eq!(refused(store.offer_plugin(SCOPE, &stolen)), other);
    assert_eq!(store.plugin_offers(SCOPE).unwrap()[0].plugin.version, "1");
}

#[test]
fn offers_have_an_end_and_a_plugin_that_does_not_hold_is_not_one() {
    let store = library();
    let mut broken = offered("desk", "1", "agent-1");
    broken.plugin.code = " ".into();
    assert_eq!(
        refused(store.offer_plugin(SCOPE, &broken)),
        PluginError::Code
    );
    let put = |id: &str, at: usize| {
        let offer = PluginOffer {
            at: at as u64,
            ..offered(id, "1", "agent-1")
        };
        store.offer_plugin(SCOPE, &offer).unwrap();
    };
    let theirs = offered("theirs", "1", "agent-2");
    store.offer_plugin(SCOPE, &theirs).unwrap();
    for at in 0..MAX_PLUGIN_OFFERS {
        put(&format!("p{at}"), at);
    }
    // Offered again, it is not the oldest.
    put("p0", 100);
    put("more", 101);
    let mut kept: Vec<_> = store.plugin_offers(SCOPE).unwrap();
    kept.sort_by_key(|offer| offer.at);
    let kept: Vec<_> = kept.iter().map(|offer| offer.plugin.id.as_str()).collect();
    assert_eq!(kept, ["theirs", "p2", "p3", "p4", "p0", "more"]);
}

#[test]
fn a_list_made_for_a_plugin_knows_the_other_names_of_its_columns() {
    let store = library();
    let mut desk = desk();
    desk.tables.truncate(1);
    desk.tables[0].title = "Shelf".into();
    desk.tables[0].fields[1].also = vec!["Ejemplares".into()];
    store
        .install_plugin(SCOPE, desk.clone(), Links::new(), None)
        .unwrap();
    let sections = store.sections(SCOPE).unwrap();
    let shelf = sections.iter().find(|s| s.title == "Shelf").unwrap();
    assert_eq!(shelf.fields[1].also, ["Ejemplares"]);

    desk.tables[0].fields[1].also = vec!["Ejemplares".into(); 21];
    let why = refused(store.install_plugin(SCOPE, desk, Links::new(), None));
    let (what, max) = ("names of a column", 20);
    assert_eq!(why, SectionError::TooMany { what, max }.into());
}

#[test]
fn a_trial_writes_on_a_copy_and_nothing_comes_back() {
    let store = library();
    let loans = json!([{ "op": "add", "section": "s-loans", "row": "loan-0", "values": { "l1": { "text": "Ada" }, "l2": { "number": "7" }, "l3": { "link": "start-1" } } }]);
    person(&store, "loan", loans);
    let sections = store.sections(SCOPE).unwrap();
    let all = |store: &Store, id: &str| {
        let found = store.find_rows(SCOPE, id, &Search::default(), 10);
        serde_json::to_value(found.unwrap()).unwrap()
    };
    let before = ["s-members", "s-books", "s-loans"].map(|id| all(&store, id));

    let dir = tempfile::tempdir().unwrap();
    let trial = Store::open(dir.path()).unwrap();
    let mut plugin = desk();
    // It asks for a column the list does not have: a trial adds it to the copy.
    plugin.tables[0].fields.push(
        serde_json::from_value(json!({ "name": "shelf", "label": "Shelf", "kind": "text" }))
            .unwrap(),
    );
    let links = suggest(&plugin, &sections);
    let part = store
        .try_plugin(SCOPE, plugin, links, None, &trial)
        .unwrap();
    assert!(!part);
    let ops = json!([
        { "op": "add", "role": "loans", "values": { "who": { "is": { "text": "Bo" } }, "number": "next" } },
        { "op": "increase", "row": "start-1", "field": "copies", "by": "-1" }]);
    write(&trial, "try", ops).unwrap();
    let tried = rows(&trial, "loans", json!({})).unwrap();
    assert_eq!(tried.rows[0].values["number"], Value::Number(8.into()));
    assert_eq!(
        number(&trial, "start-1", "b2"),
        Some(Value::Number(1.into()))
    );

    assert_eq!(store.sections(SCOPE).unwrap(), sections);
    let after = ["s-members", "s-books", "s-loans"].map(|id| all(&store, id));
    assert_eq!(after, before);
    assert!(store.plugins(SCOPE).unwrap().is_empty());
    assert!(store
        .plugin_changes(SCOPE, "desk", u64::MAX, 9)
        .unwrap()
        .is_empty());
    assert_eq!(all(&trial, "s-members")["count"], 0, "it is not linked");
}

#[test]
fn a_trial_has_the_newest_rows_and_a_link_out_of_it_reads_as_blank() {
    let store = library();
    let ops = (0..=TRIED).map(|at| json!({ "op": "add", "section": "s-loans", "row": format!("many{}-{}", at / 100, at % 100), "values": { "l1": { "text": format!("Loan {at}") }, "l3": { "link": "start-1" } } }));
    let ops: Vec<Json> = ops.collect();
    for (at, some) in ops.chunks(100).enumerate() {
        person(&store, &format!("many{at}"), json!(some));
    }
    let mut plugin = desk();
    plugin.tables.remove(0);
    plugin.tables[0].fields.remove(2);
    let links = suggest(&plugin, &store.sections(SCOPE).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let trial = Store::open(dir.path()).unwrap();
    assert!(store
        .try_plugin(SCOPE, plugin, links, None, &trial)
        .unwrap());
    let found = rows(&trial, "loans", json!({})).unwrap();
    assert_eq!(found.count, TRIED);
    let by = Search::default();
    let whole = trial.find_rows(SCOPE, "s-loans", &by, 1).unwrap();
    assert_eq!(
        whole.rows[0].id,
        format!("many{}-{}", TRIED / 100, TRIED % 100)
    );
    assert!(whole.names.is_empty());
}

#[test]
fn the_field_that_names_a_row_is_the_same_one_whatever_it_is_called() {
    let store = library();
    let mut plugin = desk();
    plugin.tables[0].fields[0].label = "Nombre".into();
    let links = suggest(&plugin, &store.sections(SCOPE).unwrap());
    let known = suggest(&desk(), &store.sections(SCOPE).unwrap());
    assert!(links["books"].fields.contains_key("title"));
    assert_eq!(links["books"], known["books"]);
}

#[test]
fn a_name_it_may_not_write_is_not_given_for_it() {
    let store = library();
    let mut plugin = desk();
    plugin.tables[0].fields[0].fixed = true;
    let links = suggest(&plugin, &store.sections(SCOPE).unwrap());
    store.install_plugin(SCOPE, plugin, links, None).unwrap();
    let before = rows(&store, "books", json!({})).unwrap().count;
    let add = json!([{ "op": "add", "role": "books", "name": "Dune", "values": {} }]);
    let why = refused(write(&store, "k", add));
    assert_eq!(why, PluginError::Refused(SectionError::NameField));
    assert_eq!(rows(&store, "books", json!({})).unwrap().count, before);
}

#[test]
fn a_row_the_code_gives_no_name_is_kept_with_one() {
    let store = installed();
    let added = write(
        &store,
        "k",
        json!([
            { "op": "add", "role": "loans", "values": { "number": { "is": { "number": "7" } } } },
            { "op": "add", "role": "loans", "name": "Ana", "values": { "who": null } },
            { "op": "add", "role": "loans", "name": "handle", "values": { "who": { "is": { "text": "Eva" } } } },
            { "op": "add", "role": "loans", "name": "s", "values": {} },
            { "op": "add", "role": "loans", "values": { "who": { "is": { "text": "Leo" } }, "after": { "added": "s" } } }]),
    )
    .unwrap();
    let names = [0, 1, 2, 3].map(|at| {
        let row = store.section_row(SCOPE, &added[&at]).unwrap();
        let section = store.sections(SCOPE).unwrap();
        let section = section.iter().find(|s| s.id == row.section).unwrap();
        row.values[&section.fields[0].id].clone()
    });
    assert_eq!(
        names,
        ["Loans", "Ana", "Eva", "Loans"].map(|name| Value::Text(name.into()))
    );
}
