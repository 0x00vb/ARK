//! A project's sections, read and changed from any view of the window. Saving, discarding and
//! undoing are here and nowhere else: no agent action does them.

use ark_interact::ark_orchestrate::board::PERSON;
use ark_interact::ark_orchestrate::OrchError;
use ark_sdk::prelude::ark_core::section::{
    Currency, FieldKind, Row, Section, SectionError, Value as Cell,
};
use ark_sdk::prelude::ark_core::{self, section_import as import};
use ark_sdk::prelude::ark_files;
use ark_store::sections::{Batch, Offer, Proposal, RowOp, Search, SectionsError, MAX_ROWS};
use serde::Deserialize;

use super::*;

const ROWS: usize = 200;
/// Rows of each section shown inside a row they link to.
const LINKING: usize = 20;
/// Lines of a table shown before it comes in, and lines told that do not fit.
const PREVIEW: usize = 50;
const MAX_TABLE: usize = 16 << 20;

#[derive(Deserialize)]
#[serde(tag = "op", content = "input", rename_all = "snake_case")]
enum Operation {
    List {},
    Rows {
        section: String,
        #[serde(flatten)]
        by: Search,
    },
    /// One row as it is now, and what links to it.
    Row {
        row: String,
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
    Remove {
        section: String,
    },
    /// What `text` (CSV) would add, before anything is written.
    Preview(Table),
    /// Adds the lines that fit, all or none. `undo_write` with `key` takes them all back.
    Import {
        key: String,
        /// The preview's. When the lines read otherwise now, nothing comes in.
        digest: String,
        #[serde(flatten)]
        table: Table,
    },
}

#[derive(Deserialize)]
struct Table {
    section: String,
    text: String,
    /// What the person changed about each column.
    #[serde(default)]
    columns: Option<Vec<import::Pick>>,
}

impl Table {
    /// The table as it reads now, and a digest of that.
    fn read(
        &self,
        store: &ark_store::Store,
        scope: &str,
    ) -> Result<(import::Import, String), SectionsError> {
        if self.text.len() > MAX_TABLE {
            return Err(SectionError::TooBig(MAX_TABLE).into());
        }
        let section = find(store, scope, &self.section)?;
        let names = store.names_to_link(scope, &section)?;
        let table = ark_files::csv_rows(&self.text);
        let import = import::read(&section, &table, self.columns.as_deref(), &names)?;
        let digest = ark_core::ArtifactId::of_bytes(&serde_json::to_vec(&import)?).0;
        Ok((import, digest))
    }
}

fn find(store: &ark_store::Store, scope: &str, id: &str) -> Result<Section, SectionsError> {
    let mut sections = store.sections(scope)?.into_iter();
    Ok(sections
        .find(|section| section.id == id)
        .ok_or_else(|| SectionError::UnknownSection(id.to_string()))?)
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
        let touched: Vec<String> = match &operation {
            Operation::Write { ops, .. } => ops.iter().map(|op| op.row().to_string()).collect(),
            _ => Vec::new(),
        };
        let done = match operation {
            Operation::List {} => o.read_sections(|store, scope| {
                let mut listed = Vec::new();
                for section in store.sections(scope)? {
                    let rows = store.count_section_rows(scope, &section.id)?;
                    listed.push(json!({ "section": section, "rows": rows }));
                }
                Ok(json!({ "sections": listed, "offers": store.section_offers(scope)? }))
            }),
            Operation::Rows { section, by } => o.read_sections(|store, scope| {
                let found = store.find_rows(scope, &section, &by, ROWS)?;
                Ok(serde_json::to_value(found)?)
            }),
            Operation::Row { row } => o.read_sections(|store, scope| {
                let linking = store.linking_rows(scope, &row, LINKING)?;
                Ok(json!({ "row": store.section_row(scope, &row)?, "linking": linking }))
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
                let shape = find(store, scope, &section)?;
                let found = store.find_rows(scope, &shape.id, &Search::default(), MAX_ROWS)?;
                let name = format!("{}.csv", shape.title);
                Ok(json!({ "name": name, "text": csv(&shape, &found.rows, &found.names) }))
            }),
            Operation::Remove { section } => o.change_sections(PERSON, |store, scope| {
                store.remove_section(scope, &section)?;
                Ok(json!({}))
            }),
            Operation::Preview(table) => o.read_sections(|store, scope| {
                let (mut import, digest) = table.read(store, scope)?;
                let (fits, wrong) = (import.rows.len(), import.wrong.len());
                import.rows.truncate(PREVIEW);
                import.wrong.truncate(PREVIEW);
                let mut told = serde_json::to_value(import)?;
                told["count"] = json!(fits);
                told["wrong_count"] = json!(wrong);
                told["digest"] = json!(digest);
                Ok(told)
            }),
            Operation::Import { key, digest, table } => {
                o.change_sections(PERSON, |store, scope| {
                    let (import, now) = table.read(store, scope)?;
                    if now != digest {
                        return Err(SectionError::Stale.into());
                    }
                    let (count, wrong) = (import.rows.len(), import.wrong.len());
                    store.import_rows(scope, &table.section, &key, PERSON, import.rows)?;
                    Ok(json!({ "count": count, "wrong_count": wrong }))
                })
            }
        };
        match done {
            // The page has its own words for each code. When someone changed a row first, it shows
            // both and the person picks.
            Err(OrchError::Sections(SectionsError::Refused(why))) => {
                let mut told = json!({ "refused": why });
                if why == SectionError::Stale {
                    let now = |row: &String| {
                        o.read_sections(|store, scope| store.section_row(scope, row))
                            .ok()
                    };
                    told["rows"] = json!(touched.iter().filter_map(now).collect::<Vec<_>>());
                }
                Ok(told)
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
