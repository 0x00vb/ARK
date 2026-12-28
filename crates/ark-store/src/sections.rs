//! Where sections, their rows and what may be undone are kept, over the scoped records.
//!
//! A shape changes only through [`Store::save_offer`] and [`Store::undo_section`]; rows change
//! only through [`Store::write_rows`] and [`Store::undo_rows`]. Each is one transaction.

use std::collections::{BTreeMap, BTreeSet};

use ark_core::section::{
    self, Change, Decimal, FieldKind, Row, Section, SectionError, Value, Values,
};
use ark_core::ArtifactId;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::to_value;

use crate::{RecordTransaction, Store, StoreError};

const SECTION: &str = "section";
const PAST: &str = "section_past";
const OFFER: &str = "section_offer";
const ROW: &str = "section_row";
/// A batch that ran, for ever: the same one again changes nothing.
const RAN: &str = "section_ran";
/// The last batches, with what undoing them needs, by number.
const BATCH: &str = "section_batch";

pub const MAX_SECTIONS: usize = 40;
pub const MAX_ROWS: usize = 10_000;
pub const MAX_OPS: usize = 100;
const PAGE: usize = 200;
pub const MAX_OFFERS: usize = 20;
/// Of a batch, and of the rows as they were that it keeps for its undo.
const MAX_BATCH_BYTES: usize = 1 << 20;
const MAX_ROW_BYTES: usize = 64 << 10;
const PAST_KEPT: usize = 50;
const BATCHES_KEPT: u64 = 200;

#[derive(Debug, thiserror::Error)]
pub enum SectionsError {
    #[error(transparent)]
    Refused(#[from] SectionError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<serde_json::Error> for SectionsError {
    fn from(error: serde_json::Error) -> Self {
        Self::Store(error.into())
    }
}

type Result<T> = std::result::Result<T, SectionsError>;

/// An offer and the section it would give; `None` when that section changed since.
#[derive(Clone, Debug, Serialize)]
pub struct Offered {
    pub offer: Offer,
    pub shape: Option<Section>,
}

/// Rows found, and whether there are more after the last.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    pub rows: Vec<Row>,
    pub more: bool,
    /// The names of the rows these link to, by id.
    pub names: BTreeMap<String, String>,
}

/// A change someone proposes. Nothing changes until the person saves it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub by: String,
    #[serde(flatten)]
    pub what: Proposal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "proposal", rename_all = "snake_case")]
pub enum Proposal {
    New {
        shape: Section,
    },
    Edit {
        section: String,
        base_rev: u64,
        changes: Vec<Change>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RowOp {
    Add {
        section: String,
        /// The batch's key, `-` and a number. A key runs once, so no id ever names a second row.
        row: String,
        values: Values,
    },
    Set {
        row: String,
        rev: u64,
        values: Values,
    },
    Increase {
        row: String,
        field: String,
        by: Decimal,
    },
    Remove {
        row: String,
        rev: u64,
    },
}

/// Row changes made together or not at all, once for each `key`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub key: String,
    pub by: String,
    pub ops: Vec<RowOp>,
}

#[derive(Serialize, Deserialize)]
struct Ran {
    digest: String,
    seq: u64,
    undone: bool,
}

/// What a batch changed. Nothing once it is undone.
#[derive(Default, Serialize, Deserialize)]
struct Written {
    touched: Vec<Touched>,
}

/// A row a batch changed, and how it was. `None` is a row that was not there.
#[derive(Clone, Serialize, Deserialize)]
struct Touched {
    id: String,
    section: String,
    before: Option<Row>,
}

#[derive(Serialize, Deserialize)]
struct Past {
    section: String,
    #[serde(default)]
    shape: Option<Section>,
    rev: u64,
}

impl Store {
    pub fn sections(&self, scope: &str) -> Result<Vec<Section>> {
        self.transact_records(scope, |tx| tx.all(SECTION))
    }

    pub fn section_offers(&self, scope: &str) -> Result<Vec<Offered>> {
        self.transact_records(scope, |tx| {
            let offers: Vec<Offer> = tx.all(OFFER)?;
            let offered = offers.into_iter().map(|offer| {
                let shape = match tx.offered(&offer) {
                    Ok(shape) => Some(shape),
                    Err(SectionsError::Refused(_)) => None,
                    Err(error) => return Err(error),
                };
                Ok(Offered { offer, shape })
            });
            offered.collect()
        })
    }

    /// Keeps an offer that could be saved now, and answers the section it would give.
    pub fn put_offer(&self, scope: &str, offer: &Offer) -> Result<Section> {
        section::check_id(&offer.id)?;
        self.transact_records(scope, |tx| {
            let shape = tx.offered(offer)?;
            if tx.list_records(OFFER)?.len() >= MAX_OFFERS {
                return Err(SectionError::TooMany {
                    what: "open offers",
                    max: MAX_OFFERS,
                }
                .into());
            }
            tx.put(OFFER, &offer.id, offer)?;
            Ok(shape)
        })
    }

    pub fn discard_offer(&self, scope: &str, id: &str) -> Result<()> {
        self.transact_records(scope, |tx| {
            tx.gone(OFFER, id)?;
            Ok(())
        })
    }

    pub fn save_offer(&self, scope: &str, id: &str) -> Result<Section> {
        self.transact_records(scope, |tx| {
            let offer: Offer = tx
                .one(OFFER, id)?
                .ok_or_else(|| SectionError::UnknownSection(id.to_string()))?;
            let shape = tx.offered(&offer)?;
            let past = Past {
                section: shape.id.clone(),
                shape: tx.one(SECTION, &shape.id)?,
                rev: shape.rev,
            };
            tx.put(PAST, &past_id(&past), &past)?;
            for old in tx.pasts(&shape.id, PAST_KEPT + 1)?.iter().skip(PAST_KEPT) {
                tx.gone(PAST, &past_id(old))?;
            }
            tx.put(SECTION, &shape.id, &shape)?;
            tx.gone(OFFER, id)?;
            Ok(shape)
        })
    }

    /// Takes back the last saved change. `None`: the section was new, and is gone.
    pub fn undo_section(&self, scope: &str, id: &str) -> Result<Option<Section>> {
        self.transact_records(scope, |tx| {
            let now = tx.section(id)?;
            let last = tx.pasts(id, 1)?.pop().ok_or(SectionError::Stale)?;
            let back = last.shape.as_ref().map(|past| section::revert(&now, past));
            match &back {
                Some(shape) => {
                    tx.check_title(shape)?;
                    tx.put(SECTION, id, shape)?
                }
                None if tx.count_rows(id)? > 0 => return Err(SectionError::NotEmpty.into()),
                None if tx.linking(id)?.iter().any(|s| s.id != id) => {
                    return Err(SectionError::Linked(now.title).into())
                }
                None => {
                    tx.gone(SECTION, id)?;
                }
            }
            tx.gone(PAST, &past_id(&last))?;
            Ok(back)
        })
    }

    /// Rows of a section with `text` in them, newest first, at most `limit`, after the row
    /// `after`.
    pub fn find_rows(
        &self,
        scope: &str,
        id: &str,
        text: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Found> {
        let text = text.trim().to_lowercase();
        self.transact_records(scope, |tx| {
            let section = tx.section(id)?;
            let mut last = match after {
                Some(id) => Some(tx.one::<Row>(ROW, id)?.ok_or(SectionError::Stale)?),
                None => None,
            };
            let mut found = Found::default();
            let mut names = BTreeMap::new();
            loop {
                let page = tx.rows(id, last.as_ref(), PAGE)?;
                let ended = page.len() < PAGE;
                last = page.last().cloned();
                for row in page {
                    if text.is_empty()
                        || section.has(&row, &text)
                        || tx.link_names(&row, &mut names)?.contains(&text)
                    {
                        found.rows.push(row);
                    }
                }
                found.more = found.rows.len() > limit;
                if ended || found.more {
                    break;
                }
            }
            found.rows.truncate(limit);
            for row in &found.rows {
                tx.link_names(row, &mut found.names)?;
            }
            Ok(found)
        })
    }

    pub fn count_section_rows(&self, scope: &str, id: &str) -> Result<usize> {
        self.transact_records(scope, |tx| tx.count_rows(id))
    }

    pub fn section_row(&self, scope: &str, id: &str) -> Result<Row> {
        self.transact_records(scope, |tx| tx.row(id))
    }

    /// Runs a batch. The same batch again changes nothing.
    pub fn write_rows(&self, scope: &str, batch: &Batch) -> Result<()> {
        section::check_id(&batch.key)?;
        if batch.ops.len() > MAX_OPS {
            return Err(SectionError::TooMany {
                what: "changes at once",
                max: MAX_OPS,
            }
            .into());
        }
        let text = serde_json::to_vec(batch)?;
        if text.len() > MAX_BATCH_BYTES {
            return Err(SectionError::TooBig(MAX_BATCH_BYTES).into());
        }
        let digest = ArtifactId::of_bytes(&text).0;
        self.transact_records(scope, |tx| {
            if let Some(ran) = tx.one::<Ran>(RAN, &batch.key)? {
                return match (ran.digest == digest, ran.undone) {
                    (true, false) => Ok(()),
                    (true, true) => Err(SectionError::Stale.into()),
                    (false, _) => Err(SectionError::Taken(batch.key.clone()).into()),
                };
            }
            let mut written = Written::default();
            for op in &batch.ops {
                if let RowOp::Add { row, .. } = op {
                    let number = row.rsplit_once('-').filter(|(key, _)| *key == batch.key);
                    if number.is_none_or(|(_, n)| n.parse::<u16>().is_err()) {
                        return Err(SectionError::RowId.into());
                    }
                }
                let touched = tx.run(op, &batch.by)?;
                if !written.touched.iter().any(|t| t.id == touched.id) {
                    written.touched.push(touched);
                }
            }
            tx.check_whole(&written.touched)?;
            fits(&written, MAX_BATCH_BYTES)?;
            let seq = tx.last_batch()? + 1;
            tx.put(BATCH, &batch_id(seq), &written)?;
            if let Some(old) = seq.checked_sub(BATCHES_KEPT) {
                tx.gone(BATCH, &batch_id(old))?;
            }
            let ran = Ran {
                digest,
                seq,
                undone: false,
            };
            tx.put(RAN, &batch.key, &ran)
        })
    }

    /// Puts back every row a batch changed, or none when a later batch changed one of them.
    pub fn undo_rows(&self, scope: &str, key: &str) -> Result<()> {
        self.transact_records(scope, |tx| {
            let mut ran: Ran = tx.one(RAN, key)?.ok_or(SectionError::Stale)?;
            let written: Written = match ran.undone {
                false => tx.one(BATCH, &batch_id(ran.seq))?,
                true => None,
            }
            .ok_or(SectionError::Stale)?;
            let ids: BTreeSet<&str> = written.touched.iter().map(|t| t.id.as_str()).collect();
            for seq in ran.seq + 1..=tx.last_batch()? {
                let later: Written = tx.one(BATCH, &batch_id(seq))?.unwrap_or_default();
                if later.touched.iter().any(|t| ids.contains(t.id.as_str())) {
                    return Err(SectionError::Stale.into());
                }
            }
            for touched in &written.touched {
                let Some(before) = &touched.before else {
                    tx.gone(ROW, &touched.id)?;
                    continue;
                };
                // Above any revision a client can still hold.
                let now: Option<Row> = tx.one(ROW, &touched.id)?;
                let rev = now.map_or(before.rev, |row| row.rev) + 1;
                let row = Row {
                    rev,
                    ..before.clone()
                };
                tx.put(ROW, &row.id, &row)?;
            }
            tx.check_whole(&written.touched)?;
            tx.put(BATCH, &batch_id(ran.seq), &Written::default())?;
            ran.undone = true;
            tx.put(RAN, key, &ran)
        })
    }
}

fn past_id(past: &Past) -> String {
    format!("{}/{}", past.section, past.rev)
}

/// Sorts as the number does.
fn batch_id(seq: u64) -> String {
    format!("{seq:020}")
}

fn fits(value: &impl Serialize, max: usize) -> Result<()> {
    match serde_json::to_vec(value)?.len() > max {
        true => Err(SectionError::TooBig(max).into()),
        false => Ok(()),
    }
}

impl RecordTransaction<'_> {
    /// The store has one id space for all projects; two may use the same id for a row.
    fn key(&self, id: &str) -> String {
        format!("{}/{id}", self.scope)
    }

    fn one<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let record = self.get_record(kind, &self.key(id))?;
        Ok(record.map(serde_json::from_value).transpose()?)
    }

    fn put(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        Ok(self.put_record(kind, &self.key(id), &to_value(value)?)?)
    }

    fn gone(&self, kind: &str, id: &str) -> Result<()> {
        self.delete_record(kind, &self.key(id))?;
        Ok(())
    }

    fn all<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        read(self.list_records(kind)?)
    }

    /// The number of the last batch, 0 before the first.
    fn last_batch(&self) -> Result<u64> {
        let id = self.last_record_id(BATCH)?;
        Ok(id
            .and_then(|id| id.rsplit('/').next()?.parse().ok())
            .unwrap_or(0))
    }

    fn check_title(&self, shape: &Section) -> Result<()> {
        let sections: Vec<Section> = self.all(SECTION)?;
        let same = |s: &Section| s.id != shape.id && section::same_name(&s.title, &shape.title);
        match sections.iter().any(same) {
            true => Err(SectionError::Taken(shape.title.clone()).into()),
            false => Ok(()),
        }
    }

    /// Sections with a field, shown or removed, that points to the section `id`.
    fn linking(&self, id: &str) -> Result<Vec<Section>> {
        let mut sections: Vec<Section> = self.all(SECTION)?;
        sections.retain(|s| {
            s.fields
                .iter()
                .any(|f| matches!(&f.kind, FieldKind::Link { section } if section == id))
        });
        Ok(sections)
    }

    /// What must hold once every row of a batch is in place: no link to a row that is gone, and
    /// no section over its limit.
    fn check_whole(&self, touched: &[Touched]) -> Result<()> {
        let mut gone: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut grown = BTreeSet::new();
        for touched in touched {
            let Some(row) = self.one::<Row>(ROW, &touched.id)? else {
                let ids = gone.entry(&touched.section).or_default();
                ids.insert(&touched.id);
                continue;
            };
            for value in row.values.values() {
                if let Value::Link(to) = value {
                    self.row(to)?;
                }
            }
            grown.insert(&touched.section);
        }
        for section in grown {
            self.section(section)?;
            if self.count_rows(section)? > MAX_ROWS {
                return Err(SectionError::TooMany {
                    what: "rows",
                    max: MAX_ROWS,
                }
                .into());
            }
        }
        for (section, ids) in gone {
            self.check_unlinked(section, &ids)?;
        }
        Ok(())
    }

    /// Refuses when a row still links to one of the rows `ids` of `section`.
    fn check_unlinked(&self, section: &str, ids: &BTreeSet<&str>) -> Result<()> {
        for from in self.linking(section)? {
            let mut last = None;
            loop {
                let page = self.rows(&from.id, last.as_ref(), PAGE)?;
                let mut values = page.iter().flat_map(|row| row.values.values());
                let linked = values.find_map(|value| match value {
                    Value::Link(id) if ids.contains(id.as_str()) => Some(id.clone()),
                    _ => None,
                });
                if let Some(id) = linked {
                    return Err(SectionError::Linked(id).into());
                }
                if page.len() < PAGE {
                    break;
                }
                last = page.into_iter().last();
            }
        }
        Ok(())
    }

    /// Adds the names of the rows `row` links to, and answers them in lower case.
    fn link_names(&self, row: &Row, names: &mut BTreeMap<String, String>) -> Result<String> {
        let mut said = String::new();
        for value in row.values.values() {
            let Value::Link(to) = value else { continue };
            if !names.contains_key(to) {
                let Some(row) = self.one::<Row>(ROW, to)? else {
                    continue;
                };
                names.insert(to.clone(), self.section(&row.section)?.name_of(&row));
            }
            said.push_str(&names[to].to_lowercase());
            said.push('\n');
        }
        Ok(said)
    }

    fn pasts(&self, id: &str, limit: usize) -> Result<Vec<Past>> {
        read(self.records_page_matching(PAST, "section", id, "rev", None, limit)?)
    }

    fn rows(&self, id: &str, after: Option<&Row>, limit: usize) -> Result<Vec<Row>> {
        let after = after.map(|row| (row.seq, self.key(&row.id)));
        read(self.section_rows(id, after, limit)?)
    }

    fn count_rows(&self, id: &str) -> Result<usize> {
        Ok(self.count_section_rows(id)?)
    }

    fn section(&self, id: &str) -> Result<Section> {
        Ok(self
            .one(SECTION, id)?
            .ok_or_else(|| SectionError::UnknownSection(id.to_string()))?)
    }

    fn row(&self, id: &str) -> Result<Row> {
        Ok(self
            .one(ROW, id)?
            .ok_or_else(|| SectionError::UnknownRow(id.to_string()))?)
    }

    fn offered(&self, offer: &Offer) -> Result<Section> {
        let shape = match &offer.what {
            Proposal::New { shape } => {
                shape.check()?;
                if self.one::<Section>(SECTION, &shape.id)?.is_some() {
                    return Err(SectionError::Taken(shape.title.clone()).into());
                }
                if self.list_records(SECTION)?.len() >= MAX_SECTIONS {
                    return Err(SectionError::TooMany {
                        what: "sections",
                        max: MAX_SECTIONS,
                    }
                    .into());
                }
                shape.clone()
            }
            Proposal::Edit {
                section,
                base_rev,
                changes,
            } => {
                let now = self.section(section)?;
                if now.rev != *base_rev {
                    return Err(SectionError::Stale.into());
                }
                section::apply(&now, changes)?
            }
        };
        self.check_title(&shape)?;
        for field in &shape.fields {
            if let FieldKind::Link { section } = &field.kind {
                if *section != shape.id {
                    self.section(section)?;
                }
            }
        }
        Ok(shape)
    }

    /// Runs one change, and answers the row as it was.
    fn run(&self, op: &RowOp, by: &str) -> Result<Touched> {
        let (before, mut row) = match op {
            RowOp::Add { section, row, .. } => {
                section::check_id(row)?;
                if self.one::<Row>(ROW, row)?.is_some() {
                    return Err(SectionError::Taken(row.clone()).into());
                }
                let last = self.rows(section, None, 1)?;
                let new = Row {
                    id: row.clone(),
                    section: section.clone(),
                    seq: last.first().map_or(1, |row| row.seq + 1),
                    values: Default::default(),
                    rev: 0,
                    by: by.to_string(),
                };
                (None, new)
            }
            RowOp::Set { row, .. } | RowOp::Increase { row, .. } | RowOp::Remove { row, .. } => {
                let now = self.row(row)?;
                (Some(now.clone()), now)
            }
        };
        if let RowOp::Set { rev, .. } | RowOp::Remove { rev, .. } = op {
            if row.rev != *rev {
                return Err(SectionError::Stale.into());
            }
        }
        let section = self.section(&row.section)?;
        let touched = Touched {
            id: row.id.clone(),
            section: section.id.clone(),
            before,
        };
        match op {
            RowOp::Add { values, .. } | RowOp::Set { values, .. } => {
                self.check_links(&section, values)?;
                section.write(&mut row, values.clone())?;
            }
            RowOp::Increase { field, by, .. } => section.increase(&mut row, field, *by)?,
            RowOp::Remove { .. } => {
                self.gone(ROW, &row.id)?;
                return Ok(touched);
            }
        }
        row.rev += 1;
        row.by = by.to_string();
        fits(&row, MAX_ROW_BYTES)?;
        self.put(ROW, &row.id, &row)?;
        Ok(touched)
    }

    fn check_links(&self, section: &Section, values: &Values) -> Result<()> {
        for (field, value) in values {
            if let (FieldKind::Link { section }, Some(Value::Link(id))) =
                (&section.field(field)?.kind, value)
            {
                if self.row(id)?.section != *section {
                    return Err(SectionError::UnknownRow(id.clone()).into());
                }
            }
        }
        Ok(())
    }
}

fn read<T: DeserializeOwned>(records: Vec<serde_json::Value>) -> Result<Vec<T>> {
    records
        .into_iter()
        .map(|record| Ok(serde_json::from_value(record)?))
        .collect()
}
