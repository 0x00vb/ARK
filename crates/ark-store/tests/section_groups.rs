//! The rows of a section put together for a chart: they add up to its total, and each group finds
//! its own rows again.

use std::time::{Duration, Instant};

use ark_core::section::{SectionError, Value};
use ark_core::section_groups::{Grouping, Groups, Part, Within, MAX_DATES, MAX_PARTS};
use ark_store::sections::{Batch, Offer, Search, SectionsError};
use ark_store::Store;
use serde_json::{json, Value as Json};

const SCOPE: &str = "book";

/// Chapters with a day, a state, a place and pages. `rows`: `[day, state, place, pages]`.
fn chapters(rows: &[[Option<&str>; 4]]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let options: Vec<Json> = (0..20)
        .map(|n| json!({ "id": format!("s{n}"), "label": format!("State {n}") }))
        .collect();
    for shape in [
        json!({ "id": "places", "title": "Places", "fields": [{ "id": "name", "label": "Name", "kind": "text" }] }),
        json!({ "id": "chapters", "title": "Chapters", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "day", "label": "Day", "kind": "date" },
            { "id": "state", "label": "State", "kind": "choice", "options": options },
            { "id": "place", "label": "Place", "kind": "link", "section": "places" },
            { "id": "pages", "label": "Pages", "kind": "number", "total": true },
            { "id": "size", "label": "Size", "kind": "number" }] }),
    ] {
        let offer = json!({ "id": "new", "by": "user", "proposal": "new", "shape": shape });
        let offer: Offer = serde_json::from_value(offer).unwrap();
        store.put_offer(SCOPE, &offer).unwrap();
        store.save_offer(SCOPE, "new").unwrap();
    }
    let places = json!([
        { "op": "add", "section": "places", "row": "p-0", "values": { "name": { "text": "Pier" } } },
        { "op": "add", "section": "places", "row": "p-1", "values": { "name": { "text": "Pier" } } }]);
    write(&store, "p", places);
    for (n, rows) in rows.chunks(100).enumerate() {
        let key = format!("c{n}");
        let ops: Vec<Json> = rows
            .iter()
            .enumerate()
            .map(|(at, [day, state, place, pages])| {
                let mut values = json!({ "name": { "text": format!("Chapter {n} {at}") } });
                for (field, kind, value) in [
                    ("day", "date", day),
                    ("state", "choice", state),
                    ("place", "link", place),
                    ("pages", "number", pages),
                ] {
                    if let Some(value) = value {
                        values[field] = json!({ kind: value });
                    }
                }
                json!({ "op": "add", "section": "chapters", "row": format!("{key}-{at}"), "values": values })
            })
            .collect();
        write(&store, &key, json!(ops));
    }
    (dir, store)
}

fn write(store: &Store, key: &str, ops: Json) {
    let batch: Batch =
        serde_json::from_value(json!({ "key": key, "by": "user", "ops": ops })).unwrap();
    store.write_rows(SCOPE, &batch).unwrap();
}

fn ask(store: &Store, search: &Search, how: Json) -> Result<Groups, SectionsError> {
    let how: Grouping = serde_json::from_value(how).unwrap();
    store.group_rows(SCOPE, "chapters", search, &how)
}

/// Each group finds as many rows as it says, with the sum it says; together they are the total.
fn adds_up(store: &Store, search: &Search, how: &Json) -> Groups {
    let got = ask(store, search, how.clone()).unwrap();
    let all = store.find_rows(SCOPE, "chapters", search, 1).unwrap();
    let mut count = 0;
    for group in &got.groups {
        let part = Some(Within {
            field: how["field"].as_str().unwrap().to_string(),
            part: group.part.clone(),
        });
        let search = Search {
            part,
            ..search.clone()
        };
        let found = store.find_rows(SCOPE, "chapters", &search, 1).unwrap();
        assert_eq!(found.count, group.count, "{group:?}");
        if how.get("of").is_some() {
            assert_eq!(found.totals.get("pages"), group.total.as_ref(), "{group:?}");
        }
        count += group.count;
    }
    assert_eq!((count, got.count), (all.count, all.count));
    assert_eq!(got.totals, all.totals);
    got
}

fn number(value: &str) -> Option<Value> {
    serde_json::from_value(json!({ "number": value })).unwrap()
}

fn dates(from: &str, to: &str) -> Part {
    serde_json::from_value(json!({ "dates": { "from": from, "to": to } })).unwrap()
}

#[test]
fn dates_go_in_order_with_the_empty_ones_and_what_has_none() {
    let (_dir, store) = chapters(&[
        [Some("2026-03-31"), Some("s1"), Some("p-0"), Some("10.25")],
        [Some("2026-03-01"), Some("s1"), Some("p-1"), Some("1.5")],
        [Some("2026-05-02"), Some("s2"), None, None],
        [None, None, None, Some("-3")],
    ]);
    let how = json!({ "field": "day", "step": "month", "of": "pages" });
    let got = adds_up(&store, &Search::default(), &how);
    let shown: Vec<_> = got
        .groups
        .iter()
        .map(|g| (g.part.clone(), g.count, g.total.clone()))
        .collect();
    assert_eq!(
        shown,
        [
            (dates("2026-03-01", "2026-03-31"), 2, number("11.75")),
            (dates("2026-04-01", "2026-04-30"), 0, number("0")),
            (dates("2026-05-01", "2026-05-31"), 1, number("0")),
            (Part::None, 1, number("-3")),
        ]
    );
    // By day it is 63 days, so it goes by month by itself.
    assert_eq!(
        serde_json::to_value(adds_up(&store, &Search::default(), &json!({ "field": "day" })).step)
            .unwrap(),
        "month"
    );
    let search = Search {
        text: "chapter 0 1".into(),
        ..Search::default()
    };
    let one = adds_up(&store, &search, &how);
    assert_eq!(one.groups.len(), 1);
    assert_eq!(one.groups[0].total, number("1.5"));
}

#[test]
fn a_date_with_a_wrong_year_does_not_make_a_thousand_years() {
    let mut days: Vec<String> = (0..80).map(|n| format!("{}-06-15", 1900 + n)).collect();
    days.push("0202-01-01".into());
    let rows: Vec<_> = days
        .iter()
        .map(|day| [Some(day.as_str()), None, None, Some("1")])
        .collect();
    let (_dir, store) = chapters(&rows);
    let how = json!({ "field": "day", "of": "pages" });
    let got = adds_up(&store, &Search::default(), &how);
    assert_eq!(got.groups.len(), MAX_DATES);
    assert_eq!(got.groups[0].part, dates("0202-01-01", "1920-12-31"));

    let (_dir, store) = chapters(&[
        [Some("0202-01-01"), None, None, Some("1")],
        [Some("2026-01-01"), None, None, Some("1")],
    ]);
    let got = adds_up(&store, &Search::default(), &how);
    assert_eq!(got.groups.len(), 2, "only the years with rows");
}

#[test]
fn the_largest_come_first_and_the_rest_are_one() {
    let states: Vec<String> = (0..15).map(|n| format!("s{n}")).collect();
    let pages: Vec<String> = (0..15).map(|n| n.to_string()).collect();
    let rows: Vec<_> = (0..15)
        .map(|n| [None, Some(&*states[n]), Some("p-1"), Some(&*pages[n])])
        .collect();
    let (_dir, store) = chapters(&rows);
    let how = json!({ "field": "state", "of": "pages" });
    let got = adds_up(&store, &Search::default(), &how);
    assert_eq!(got.groups.len(), MAX_PARTS + 1);
    assert_eq!(got.groups[0].part, Part::Is("s14".into()));
    let other = &got.groups[MAX_PARTS];
    assert!(matches!(&other.part, Part::Other(ids) if ids.len() == MAX_PARTS));
    assert_eq!((other.count, other.total.clone()), (3, number("3")));

    // Two rows with one name are two groups.
    let extra = json!([{ "op": "add", "section": "chapters", "row": "x-0", "values": { "name": { "text": "More" }, "place": { "link": "p-0" } } }]);
    write(&store, "x", extra);
    let got = adds_up(&store, &Search::default(), &json!({ "field": "place" }));
    let parts: Vec<_> = got.groups.iter().map(|g| g.part.clone()).collect();
    assert_eq!(parts, [Part::Is("p-1".into()), Part::Is("p-0".into())]);
    assert_eq!((&*got.names["p-0"], &*got.names["p-1"]), ("Pier", "Pier"));
}

#[test]
fn a_sum_too_big_leaves_the_order_to_how_many() {
    let big = "900000000000000";
    let rows: Vec<_> = [("s1", "5"), ("s2", big), ("s2", big), ("s3", "9")]
        .into_iter()
        .flat_map(|(state, pages)| {
            let times = if state == "s3" { 3 } else { 1 };
            std::iter::repeat_n([None, Some(state), None, Some(pages)], times)
        })
        .collect();
    let (_dir, store) = chapters(&rows);
    let how = json!({ "field": "state", "of": "pages" });
    let got = adds_up(&store, &Search::default(), &how);
    let parts: Vec<_> = got
        .groups
        .iter()
        .map(|g| (g.part.clone(), g.total.is_some()))
        .collect();
    let is = |id: &str| Part::Is(id.into());
    assert_eq!(
        parts,
        [(is("s3"), true), (is("s2"), false), (is("s1"), true)]
    );
}

#[test]
fn only_what_means_something_is_put_together() {
    let (_dir, store) = chapters(&[]);
    let refused = |how: Json| match ask(&store, &Search::default(), how) {
        Err(SectionsError::Refused(why)) => why,
        other => panic!("{other:?}"),
    };
    let by = |field: &str| json!({ "field": field });
    assert_eq!(refused(by("name")), SectionError::GroupField);
    assert_eq!(
        refused(by("gone")),
        SectionError::UnknownField("gone".into())
    );
    assert_eq!(
        refused(json!({ "field": "day", "of": "size" })),
        SectionError::NoTotal
    );
    assert!(adds_up(&store, &Search::default(), &by("day"))
        .groups
        .is_empty());
}

#[test]
fn a_full_section_is_put_together_in_time() {
    let days: Vec<String> = (0..10_000)
        .map(|n| format!("{}-{:02}-{:02}", 2023 + n % 4, 1 + n % 12, 1 + (n * 7) % 28))
        .collect();
    let rows: Vec<_> = days
        .iter()
        .map(|day| [Some(day.as_str()), Some("s1"), None, Some("1.25")])
        .collect();
    let (_dir, store) = chapters(&rows);
    let how = json!({ "field": "day", "step": "day", "of": "pages" });
    let start = Instant::now();
    let got = ask(&store, &Search::default(), how.clone()).unwrap();
    let took = start.elapsed();
    eprintln!("10,000 rows in {took:?}");
    assert_eq!(got.groups.len(), 48);
    assert!(took < Duration::from_secs(3), "{took:?}");
}
