//! A project's sections, read and changed from any view of the window. Saving, discarding and
//! undoing are here and nowhere else: no agent action does them.

use ark_interact::ark_orchestrate::board::PERSON;
use ark_interact::ark_orchestrate::OrchError;
use ark_sdk::prelude::ark_core::section::{
    Currency, FieldKind, Row, Section, SectionError, Value as Cell,
};
use ark_sdk::prelude::ark_core::section_groups::Grouping;
use ark_sdk::prelude::ark_core::{self, section_import as import};
use ark_sdk::prelude::ark_files;
use ark_store::sections::{Batch, Offer, Proposal, RowOp, Search, SectionsError, MAX_ROWS};
use base64::Engine as _;
use serde::Deserialize;

use std::collections::BTreeMap;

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
    /// Those rows put together, for a chart.
    Groups {
        section: String,
        group: Grouping,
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
    /// What a table would add and change, before anything is written.
    Preview(Table),
    /// Writes the lines that fit, all or none. `undo_write` with `key` takes them all back.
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
    #[serde(flatten)]
    file: File,
    /// What the person changed about each column.
    #[serde(default)]
    columns: Option<Vec<import::Pick>>,
    /// Which lines change a row that is there.
    #[serde(default)]
    by: import::By,
}

/// The file a table is in.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum File {
    /// CSV.
    Text(String),
    /// An Excel workbook, in base64. With no `sheet`, its first with something in it.
    Book {
        data: String,
        #[serde(default)]
        sheet: Option<String>,
    },
}

/// A file as cells, and where it has several sheets their names and the one taken.
struct Lines {
    cells: ark_files::Table,
    sheets: Vec<String>,
    sheet: String,
}

impl File {
    fn lines(&self) -> Result<Lines, SectionError> {
        let (File::Text(sent) | File::Book { data: sent, .. }) = self;
        if sent.len() > MAX_TABLE {
            return Err(SectionError::TooBig(MAX_TABLE));
        }
        let mut tables = match self {
            File::Text(text) => vec![(String::new(), ark_files::csv_table(text))],
            File::Book { data, .. } => base64::engine::general_purpose::STANDARD
                .decode(data)
                .ok()
                .and_then(|bytes| ark_files::book_tables(&bytes).ok())
                .ok_or(SectionError::NoTable)?,
        };
        let sheets: Vec<String> = tables.iter().map(|(name, _)| name.clone()).collect();
        let at = match self {
            File::Book {
                sheet: Some(sheet), ..
            } => sheets.iter().position(|name| name == sheet),
            _ => (!sheets.is_empty()).then_some(0),
        };
        let (sheet, cells) = tables.swap_remove(at.ok_or(SectionError::NoTable)?);
        Ok(Lines {
            cells,
            sheets,
            sheet,
        })
    }
}

impl Table {
    /// The table as it reads now, and a digest of what it writes. How a column was matched is not
    /// in it: a guess the person accepts is sent as theirs, and is the same import.
    fn read(
        &self,
        lines: &Lines,
        store: &ark_store::Store,
        scope: &str,
    ) -> Result<(import::Import, String), SectionsError> {
        let section = find(store, scope, &self.section)?;
        let names = store.names_to_link(scope, &section)?;
        let rows = store
            .find_rows(scope, &section.id, &Search::default(), MAX_ROWS)?
            .rows;
        let import = import::read(
            &section,
            &lines.cells,
            self.columns.as_deref(),
            &names,
            &rows,
            &self.by,
        )?;
        let digest =
            ark_core::ArtifactId::of_bytes(&serde_json::to_vec(&(&import.rows, &import.changes))?)
                .0;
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
        let op = params["op"].as_str().unwrap_or_default();
        let input = params.get("input").cloned().unwrap_or_else(|| json!({}));
        if let Some(place) = params["place"].as_str().filter(|place| !place.is_empty()) {
            return self.placed_sections(project, place, op, input).await;
        }
        let top = self
            .engine
            .store
            .get_project(&ProjectId(project.to_string()))?
            .filter(|p| p.parent.is_none())
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
        let o = self.siblings.project_orchestrator(&top.id)?;
        on(&o, &self.engine, op, input)
    }
}

/// One operation on the sections of `o`'s project, asked here or from another of the person's
/// computers.
pub(super) fn on(
    o: &Orchestrator,
    engine: &Engine,
    op: &str,
    input: Value,
) -> anyhow::Result<Value> {
    let operation = serde_json::from_value(json!({ "op": op, "input": input }))?;
    let touched: Vec<String> = match &operation {
        Operation::Write { ops, .. } => ops.iter().map(|op| op.row().to_string()).collect(),
        _ => Vec::new(),
    };
    let done = match operation {
        Operation::List {} => {
            // The chat that opens the files its rows name.
            let chat = super::documents::chat_of(engine, &o.project().id)?;
            o.read_sections(|store, scope| {
            let mut listed = Vec::new();
            for section in store.sections(scope)? {
                let rows = store.count_section_rows(scope, &section.id)?;
                listed.push(json!({ "section": section, "rows": rows }));
            }
            let offers = store.section_offers(scope)?;
            let shapes = store.sections(scope)?.into_iter();
            let offered = offers.iter().filter_map(|offered| offered.shape.clone());
            let decimals = decimals(shapes.chain(offered));
            Ok(json!({ "sections": listed, "offers": offers, "decimals": decimals, "chat": chat }))
        })
        }
        Operation::Rows { section, by } => o.read_sections(|store, scope| {
            let found = store.find_rows(scope, &section, &by, ROWS)?;
            Ok(serde_json::to_value(found)?)
        }),
        Operation::Groups { section, group, by } => o.read_sections(|store, scope| {
            let groups = store.group_rows(scope, &section, &by, &group)?;
            Ok(serde_json::to_value(groups)?)
        }),
        Operation::Row { row } => o.read_sections(|store, scope| {
            let linking = store.linking_rows(scope, &row, LINKING)?;
            let row = store.section_row(scope, &row)?;
            let names = store.row_names(scope, row.values.values().filter_map(linked))?;
            Ok(json!({ "row": row, "names": names, "linking": linking }))
        }),
        Operation::Offer(mut what) => {
            let id = uuid::Uuid::new_v4().to_string();
            if let Proposal::New { shape, .. } = &mut what {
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
        Operation::Preview(table) => {
            // Read before the store is held: a large workbook takes a second.
            let lines = match table.file.lines() {
                Ok(lines) => lines,
                Err(why) => return Ok(json!({ "refused": why })),
            };
            o.read_sections(|store, scope| {
                let (mut import, digest) = table.read(&lines, store, scope)?;
                let (fits, wrong) = (import.rows.len(), import.wrong.len());
                let changed = import.changes.len();
                import.rows.truncate(PREVIEW);
                import.changes.truncate(PREVIEW);
                import.wrong.truncate(PREVIEW);
                let mut told = serde_json::to_value(&import)?;
                told["count"] = json!(fits);
                told["change_count"] = json!(changed);
                told["wrong_count"] = json!(wrong);
                told["digest"] = json!(digest);
                let over = import.changes.iter().map(|change| &change.values);
                let cells = import
                    .rows
                    .iter()
                    .chain(over)
                    .flat_map(BTreeMap::values)
                    .flatten();
                let held = import
                    .changes
                    .iter()
                    .flat_map(|change| change.row.values.values());
                told["names"] =
                    json!(store.row_names(scope, cells.chain(held).filter_map(linked))?);
                if lines.sheets.len() > 1 {
                    told["sheets"] = json!(lines.sheets);
                    told["sheet"] = json!(lines.sheet);
                }
                Ok(told)
            })
        }
        Operation::Import { key, digest, table } => {
            let lines = match table.file.lines() {
                Ok(lines) => lines,
                Err(why) => return Ok(json!({ "refused": why })),
            };
            o.change_sections(PERSON, |store, scope| {
                if store.has_batch(scope, &key)? {
                    return Ok(json!({}));
                }
                let (import, now) = table.read(&lines, store, scope)?;
                if now != digest {
                    return Err(SectionError::Stale.into());
                }
                store.import_rows(
                    scope,
                    &table.section,
                    &key,
                    PERSON,
                    import.rows,
                    import.changes,
                )?;
                Ok(json!({}))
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

fn linked(value: &Cell) -> Option<String> {
    match value {
        Cell::Link(row) => Some(row.clone()),
        _ => None,
    }
}

/// How many decimals each currency of these sections has. A browser's own table differs.
pub(super) fn decimals(sections: impl Iterator<Item = Section>) -> BTreeMap<String, u32> {
    let fields = sections.flat_map(|section| section.fields);
    let currencies = fields.filter_map(|field| match field.kind {
        FieldKind::Money { currency, .. } => Some((code(&currency), currency.decimals())),
        _ => None,
    });
    currencies.collect()
}

/// The rows as a spreadsheet opens them: a column a field, no text that runs as a formula.
fn csv(section: &Section, rows: &[Row], names: &BTreeMap<String, String>) -> String {
    let heads = section.shown().map(|field| match &field.kind {
        FieldKind::Money { currency, .. } => text(&format!("{} ({})", field.label, code(currency))),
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
