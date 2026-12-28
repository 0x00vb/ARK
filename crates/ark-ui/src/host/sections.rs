//! A project's sections, read and changed from any view of the window. Saving, discarding and
//! undoing are here and nowhere else: no agent action does them.

use ark_interact::ark_orchestrate::board::PERSON;
use ark_interact::ark_orchestrate::OrchError;
use ark_sdk::prelude::ark_core::section::{
    Currency, FieldKind, Row, Section, SectionError, Value as Cell,
};
use ark_store::sections::{Batch, Offer, Proposal, RowOp, SectionsError, MAX_ROWS};
use serde::Deserialize;

use super::*;

const ROWS: usize = 200;

#[derive(Deserialize)]
#[serde(tag = "op", content = "input", rename_all = "snake_case")]
enum Operation {
    List {},
    Rows {
        section: String,
        #[serde(default)]
        search: String,
        #[serde(default)]
        after: Option<String>,
    },
    Offer(Proposal),
    Save {
        offer: String,
    },
    Discard {
        offer: String,
    },
    Undo {
        section: String,
    },
    /// `key` is the page's, so a write sent twice is one.
    Write {
        key: String,
        ops: Vec<RowOp>,
    },
    UndoWrite {
        key: String,
    },
    Export {
        section: String,
    },
}

impl Host {
    pub(super) async fn folder_sections(
        self: &Arc<Self>,
        project: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let top = self
            .engine
            .store
            .get_project(&ProjectId(project.to_string()))?
            .filter(|p| p.parent.is_none())
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
        let o = self.siblings.project_orchestrator(&top.id)?;
        let input = params.get("input").cloned().unwrap_or_else(|| json!({}));
        let operation = serde_json::from_value(json!({ "op": params["op"], "input": input }))?;
        let done = match operation {
            Operation::List {} => o.read_sections(|store, scope| {
                let mut listed = Vec::new();
                for section in store.sections(scope)? {
                    let rows = store.count_section_rows(scope, &section.id)?;
                    listed.push(json!({ "section": section, "rows": rows }));
                }
                Ok(json!({ "sections": listed, "offers": store.section_offers(scope)? }))
            }),
            Operation::Rows {
                section,
                search,
                after,
            } => o.read_sections(|store, scope| {
                let found = store.find_rows(scope, &section, &search, after.as_deref(), ROWS)?;
                Ok(serde_json::to_value(found)?)
            }),
            Operation::Offer(mut what) => {
                let id = uuid::Uuid::new_v4().to_string();
                if let Proposal::New { shape } = &mut what {
                    shape.id = uuid::Uuid::new_v4().to_string();
                }
                let by = PERSON.to_string();
                let offer = Offer { id, by, what };
                o.change_sections(PERSON, |store, scope| {
                    let shape = store.put_offer(scope, &offer)?;
                    Ok(json!({ "offer": offer, "shape": shape }))
                })
            }
            Operation::Save { offer } => o.change_sections(PERSON, |store, scope| {
                Ok(json!({ "section": store.save_offer(scope, &offer)? }))
            }),
            Operation::Discard { offer } => o.change_sections(PERSON, |store, scope| {
                store.discard_offer(scope, &offer)?;
                Ok(json!({}))
            }),
            Operation::Undo { section } => o.change_sections(PERSON, |store, scope| {
                Ok(json!({ "section": store.undo_section(scope, &section)? }))
            }),
            Operation::Write { key, ops } => {
                let by = PERSON.to_string();
                let batch = Batch { key, by, ops };
                o.change_sections(PERSON, |store, scope| {
                    store.write_rows(scope, &batch)?;
                    Ok(json!({}))
                })
            }
            Operation::UndoWrite { key } => o.change_sections(PERSON, |store, scope| {
                store.undo_rows(scope, &key)?;
                Ok(json!({}))
            }),
            Operation::Export { section } => o.read_sections(|store, scope| {
                let shape = store
                    .sections(scope)?
                    .into_iter()
                    .find(|s| s.id == section)
                    .ok_or(SectionError::UnknownSection(section))?;
                let found = store.find_rows(scope, &shape.id, "", None, MAX_ROWS)?;
                let name = format!("{}.csv", shape.title);
                Ok(json!({ "name": name, "text": csv(&shape, &found.rows, &found.names) }))
            }),
        };
        match done {
            // Someone changed it first. The page shows both and the person picks.
            Err(OrchError::Sections(SectionsError::Refused(SectionError::Stale))) => {
                Ok(json!({ "stale": true }))
            }
            done => Ok(done?),
        }
    }
}

/// The rows as a spreadsheet opens them: a column a field, no text that runs as a formula.
fn csv(
    section: &Section,
    rows: &[Row],
    names: &std::collections::BTreeMap<String, String>,
) -> String {
    let heads = section.shown().map(|field| match &field.kind {
        FieldKind::Money { currency } => text(&format!("{} ({})", field.label, code(currency))),
        _ => text(&field.label),
    });
    // The mark tells a spreadsheet the text is UTF-8.
    let mut out = format!("\u{feff}{}\r\n", heads.collect::<Vec<_>>().join(","));
    for row in rows.iter().rev() {
        let cells = section
            .shown()
            .map(|field| match row.values.get(&field.id) {
                None => String::new(),
                Some(value @ (Cell::Number(_) | Cell::Money(_) | Cell::Date(_))) => {
                    field.show(value)
                }
                Some(Cell::Link(id)) => text(names.get(id).map_or("", String::as_str)),
                Some(value) => text(&field.show(value)),
            });
        out.push_str(&cells.collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}

fn code(currency: &Currency) -> String {
    currency.clone().into()
}

fn text(value: &str) -> String {
    let runs = value.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let inert = if runs { "'" } else { "" };
    format!("\"{inert}{}\"", value.replace('"', "\"\""))
}
