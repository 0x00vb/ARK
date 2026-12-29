//! Where sections, their rows and what may be undone are kept, over the scoped records.
//!
//! A shape changes only through [`Store::save_offer`] and [`Store::undo_section`]; rows change
//! only through [`Store::write_rows`] and [`Store::undo_rows`]. Each is one transaction.

use std::collections::{BTreeMap, BTreeSet};

use ark_core::section::{
    self, Change, Decimal, FieldKind, Row, Section, SectionError, Value, Values, Wrote,
};
use ark_core::section_groups::{Grouping, Groups, Part, Within};
use ark_core::section_import::{self, Names};
use ark_core::ArtifactId;
use ark_os::text::plain;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::to_value;

use crate::{RecordTransaction, Store, StoreError};

pub(crate) const SECTION: &str = "section";
const PAST: &str = "section_past";
const OFFER: &str = "section_offer";
pub(crate) const ROW: &str = "section_row";
/// A batch that ran, for ever: the same one again changes nothing.
const RAN: &str = "section_ran";
/// The last batches, with what undoing them needs, by number.
const BATCH: &str = "section_batch";
/// The batches of plugins, by key.
pub(crate) const PLUGIN_BATCH: &str = "plugin_batch";

pub const MAX_SECTIONS: usize = 40;
pub const MAX_ROWS: usize = 10_000;
pub const MAX_OPS: usize = 100;
pub const MAX_OFFERS: usize = 20;
/// Of a batch, and of the rows as they were that it keeps for its undo.
const MAX_BATCH_BYTES: usize = 1 << 20;
/// Of rows brought in at once.
const MAX_IMPORT_BYTES: usize = 16 << 20;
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

pub(crate) type Result<T> = std::result::Result<T, SectionsError>;

/// An offer and the section it would give; `None` when that section changed since.
#[derive(Clone, Debug, Serialize)]
pub struct Offered {
    pub offer: Offer,
    pub shape: Option<Section>,
    /// The names of the rows its rows link to, by id.
    pub names: BTreeMap<String, String>,
}

/// Which rows, and in what order: newest first when nothing says.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Search {
    #[serde(default, rename = "search")]
    pub text: String,
    #[serde(default)]
    pub sort: Option<Sort>,
    /// The last row of the page before.
    #[serde(default)]
    pub after: Option<String>,
    /// Only rows with exactly these.
    #[serde(default)]
    pub equals: BTreeMap<String, Value>,
    /// Only the rows of one group of [`Store::group_rows`].
    #[serde(default)]
    pub part: Option<Within>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Sort {
    pub field: String,
    #[serde(default)]
    pub down: bool,
}

/// Rows of one section that link to a row, by one field.
#[derive(Clone, Debug, Serialize)]
pub struct Linking {
    pub section: String,
    pub field: String,
    pub count: usize,
    pub totals: BTreeMap<String, Value>,
    /// The newest.
    pub rows: Vec<Row>,
}

/// A page of the rows found, and what all of them add up to.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    pub rows: Vec<Row>,
    pub more: bool,
    /// How many files each row has in each field, for a plugin, which is told nothing else.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, BTreeMap<String, usize>>,
    /// The names of the rows these link to, by id.
    pub names: BTreeMap<String, String>,
    pub count: usize,
    pub totals: BTreeMap<String, Value>,
    pub counts: BTreeMap<String, BTreeMap<String, usize>>,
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
        /// Its first rows, saved with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rows: Vec<Values>,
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

impl Offer {
    fn first_rows(&self) -> &[Values] {
        match &self.what {
            Proposal::New { rows, .. } => rows,
            Proposal::Edit { .. } => &[],
        }
    }
}

impl RowOp {
    pub fn row(&self) -> &str {
        match self {
            Self::Add { row, .. }
            | Self::Set { row, .. }
            | Self::Increase { row, .. }
            | Self::Remove { row, .. } => row,
        }
    }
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
    /// Its number among the batches of the person and their agents. A plugin's has none.
    seq: Option<u64>,
    undone: bool,
}

/// What a batch changed.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Written {
    #[serde(default)]
    pub(crate) key: String,
    pub(crate) touched: Vec<Touched>,
    #[serde(flatten)]
    pub(crate) plugin: Option<ByPlugin>,
}

/// A plugin's batches are kept apart and by time, so none of its writes ends the person's undo.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ByPlugin {
    pub(crate) plugin: String,
    pub(crate) at: u64,
}

/// A row a batch changed, and how it was. `None` is a row that was not there.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Touched {
    id: String,
    pub(crate) section: String,
    before: Option<Row>,
    /// Whether the batch left it there.
    #[serde(default)]
    left: bool,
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
        self.transact_records(scope, |tx| tx.sections())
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
                let links = offer.first_rows().iter().flat_map(BTreeMap::values);
                let names = tx.names_of(links.filter_map(|value| match value {
                    Some(Value::Link(id)) => Some(id.as_str()),
                    _ => None,
                }))?;
                Ok(Offered {
                    offer,
                    shape,
                    names,
                })
            });
            offered.collect()
        })
    }

    /// Keeps an offer that could be saved now, and answers the section it would give. One of a new
    /// section takes the place of an earlier one with the same id.
    pub fn put_offer(&self, scope: &str, offer: &Offer) -> Result<Section> {
        section::check_id(&offer.id)?;
        self.transact_records(scope, |tx| {
            let shape = tx.offered(offer)?;
            fits(offer, MAX_BATCH_BYTES)?;
            for earlier in tx.all::<Offer>(OFFER)? {
                if matches!(&earlier.what, Proposal::New { shape: old, .. } if old.id == shape.id) {
                    tx.gone(OFFER, &earlier.id)?;
                }
            }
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
            tx.reshape(&shape)?;
            tx.gone(OFFER, id)?;
            if let Proposal::New { rows, .. } = offer.what {
                if !rows.is_empty() {
                    // Named by the section, so taking the section back finds them.
                    let batch = adding(&shape.id, &shape.id, &offer.by, rows);
                    tx.run_batch(&batch, MAX_OPS, MAX_BATCH_BYTES)?;
                }
            }
            Ok(shape)
        })
    }

    /// Takes a section and its rows out of sight. [`undo_section`](Self::undo_section) brings
    /// all of it back.
    pub fn remove_section(&self, scope: &str, id: &str) -> Result<()> {
        self.transact_records(scope, |tx| {
            let now = tx.section(id)?;
            if tx.linking(id)?.iter().any(|s| s.id != id) {
                return Err(SectionError::Linked(now.title).into());
            }
            tx.reshape(&Section {
                rev: now.rev + 1,
                removed: true,
                ..now
            })
        })
    }

    /// Takes back the last saved change. `None`: the section was new, and is gone with the rows it
    /// was saved with.
    pub fn undo_section(&self, scope: &str, id: &str) -> Result<Option<Section>> {
        self.transact_records(scope, |tx| {
            let now: Section = tx
                .one(SECTION, id)?
                .ok_or_else(|| SectionError::UnknownSection(id.to_string()))?;
            let last = tx.pasts(id, 1)?.pop().ok_or(SectionError::Stale)?;
            let back = last.shape.as_ref().map(|past| section::revert(&now, past));
            if back.is_none() && tx.one::<Ran>(RAN, id)?.is_some_and(|ran| !ran.undone) {
                tx.undo_batch(id)?;
            }
            match &back {
                Some(shape) => {
                    tx.check_title(shape)?;
                    tx.check_targets(shape)?;
                    if now.removed {
                        tx.check_room()?;
                    }
                    tx.put(SECTION, id, shape)?;
                    if now.removed {
                        tx.drop_lost_links(id)?;
                    }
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

    /// Rows of a section, at most `limit`, with the totals and counts of all that were found.
    pub fn find_rows(&self, scope: &str, id: &str, by: &Search, limit: usize) -> Result<Found> {
        self.transact_records(scope, |tx| {
            let section = tx.section(id)?;
            let rows = tx.all_rows(id)?;
            tx.find(&section, rows, by, limit)
        })
    }

    /// Every row that `by` finds, put together. Their sum is the total of the same search.
    pub fn group_rows(
        &self,
        scope: &str,
        section: &str,
        by: &Search,
        how: &Grouping,
    ) -> Result<Groups> {
        self.transact_records(scope, |tx| {
            let section = tx.section(section)?;
            let rows = tx.matching(
                &section,
                tx.all_rows(&section.id)?,
                by,
                &mut BTreeMap::new(),
            )?;
            let mut groups = section.groups(&rows, how)?;
            if matches!(section.field(&how.field)?.kind, FieldKind::Link { .. }) {
                let ids = groups.groups.iter().filter_map(|group| match &group.part {
                    Part::Is(id) => Some(id.as_str()),
                    _ => None,
                });
                groups.names = tx.names_of(ids)?;
            }
            Ok(groups)
        })
    }

    /// What links to the row `id`, at most `limit` rows of each section and field.
    pub fn linking_rows(&self, scope: &str, id: &str, limit: usize) -> Result<Vec<Linking>> {
        self.transact_records(scope, |tx| {
            let row = tx.row(id)?;
            let mut linking = Vec::new();
            for from in tx.linking(&row.section)? {
                let rows = tx.all_rows(&from.id)?;
                for field in from.shown() {
                    let links = |row: &&Row| {
                        matches!(row.values.get(&field.id), Some(Value::Link(to)) if to == id)
                    };
                    if !matches!(&field.kind, FieldKind::Link { section } if *section == row.section)
                    {
                        continue;
                    }
                    let found: Vec<&Row> = rows.iter().filter(links).collect();
                    linking.push(Linking {
                        section: from.id.clone(),
                        field: field.id.clone(),
                        count: found.len(),
                        totals: from.totals(found.iter().copied()),
                        rows: found.into_iter().take(limit).cloned().collect(),
                    });
                }
            }
            Ok(linking)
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
        self.transact_records(scope, |tx| tx.run_batch(batch, MAX_OPS, MAX_BATCH_BYTES))
    }

    /// Whether the batch of `key` is in: sent again, what it was read from may read otherwise.
    pub fn has_batch(&self, scope: &str, key: &str) -> Result<bool> {
        self.transact_records(scope, |tx| {
            Ok(tx.one::<Ran>(RAN, key)?.is_some_and(|ran| !ran.undone))
        })
    }

    /// Rows read from elsewhere, new and changed, as one batch with one undo.
    pub fn import_rows(
        &self,
        scope: &str,
        section: &str,
        key: &str,
        by: &str,
        rows: Vec<Values>,
        changes: Vec<section_import::Change>,
    ) -> Result<()> {
        let mut batch = adding(section, key, by, rows);
        batch
            .ops
            .extend(changes.into_iter().map(|change| RowOp::Set {
                row: change.row.id,
                rev: change.row.rev,
                values: change.values,
            }));
        self.transact_records(scope, |tx| tx.run_batch(&batch, MAX_ROWS, MAX_IMPORT_BYTES))
    }

    /// The rows the links of `section` may point to, by name.
    pub fn names_to_link(&self, scope: &str, section: &Section) -> Result<Names> {
        self.transact_records(scope, |tx| {
            let mut names = Names::new();
            for field in section.shown() {
                let FieldKind::Link { section: to } = &field.kind else {
                    continue;
                };
                let to = tx.section(to)?;
                let mut known: BTreeMap<String, Option<String>> = BTreeMap::new();
                for row in tx.all_rows(&to.id)? {
                    let id = Some(row.id.clone());
                    let name = to.name_of(&row).trim().to_lowercase();
                    known.entry(name).and_modify(|id| *id = None).or_insert(id);
                }
                names.insert(to.id, known);
            }
            Ok(names)
        })
    }

    /// The names of `rows`, by id. One that is gone has none.
    pub fn row_names(
        &self,
        scope: &str,
        rows: impl IntoIterator<Item = String>,
    ) -> Result<BTreeMap<String, String>> {
        let rows: Vec<String> = rows.into_iter().collect();
        self.transact_records(scope, |tx| tx.names_of(rows.iter().map(String::as_str)))
    }

    /// Puts back every row a batch changed, or none when a later batch changed one of them.
    pub fn undo_rows(&self, scope: &str, key: &str) -> Result<()> {
        self.transact_records(scope, |tx| tx.undo_batch(key))
    }
}

/// `rows` added to `section` as one batch.
fn adding(section: &str, key: &str, by: &str, rows: Vec<Values>) -> Batch {
    let add = |(at, values)| RowOp::Add {
        section: section.to_string(),
        row: format!("{key}-{at}"),
        values,
    };
    Batch {
        key: key.to_string(),
        by: by.to_string(),
        ops: rows.into_iter().enumerate().map(add).collect(),
    }
}

fn past_id(past: &Past) -> String {
    format!("{}/{}", past.section, past.rev)
}

/// Sorts as the number does.
fn batch_id(seq: u64) -> String {
    format!("{seq:020}")
}

/// What a plugin is held to leaves out the files of a row: by running into a size it would learn
/// how long their paths are. The person's and the agents' writes count them.
fn without_files(row: &Row) -> Row {
    let mut row = row.clone();
    row.values.retain(|_, v| !matches!(v, Value::File(_)));
    row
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

    pub(crate) fn one<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let record = self.get_record(kind, &self.key(id))?;
        Ok(record.map(serde_json::from_value).transpose()?)
    }

    pub(crate) fn put(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        Ok(self.put_record(kind, &self.key(id), &to_value(value)?)?)
    }

    pub(crate) fn gone(&self, kind: &str, id: &str) -> Result<()> {
        self.delete_record(kind, &self.key(id))?;
        Ok(())
    }

    pub(crate) fn all<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        read(self.list_records(kind)?)
    }

    /// The number of the last batch, 0 before the first.
    fn last_batch(&self) -> Result<u64> {
        let id = self.last_record_id(BATCH)?;
        Ok(id
            .and_then(|id| id.rsplit('/').next()?.parse().ok())
            .unwrap_or(0))
    }

    fn check_room(&self) -> Result<()> {
        match self.sections()?.len() < MAX_SECTIONS {
            true => Ok(()),
            false => Err(SectionError::TooMany {
                what: "sections",
                max: MAX_SECTIONS,
            }
            .into()),
        }
    }

    /// Refuses a shape that links to a section that is not there.
    fn check_targets(&self, shape: &Section) -> Result<()> {
        for field in &shape.fields {
            if let FieldKind::Link { section } = &field.kind {
                if *section != shape.id {
                    self.section(section)?;
                }
            }
        }
        Ok(())
    }

    fn check_title(&self, shape: &Section) -> Result<()> {
        let sections = self.sections()?;
        let same = |s: &Section| s.id != shape.id && section::same_name(&s.title, &shape.title);
        match sections.iter().any(same) {
            true => Err(SectionError::Taken(shape.title.clone()).into()),
            false => Ok(()),
        }
    }

    /// Sections with a field, shown or removed, that points to the section `id`.
    fn linking(&self, id: &str) -> Result<Vec<Section>> {
        let mut sections = self.sections()?;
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
            let rows = self.all_rows(&from.id)?;
            let mut values = rows.iter().flat_map(|row| row.values.values());
            let linked = values.find_map(|value| match value {
                Value::Link(id) if ids.contains(id.as_str()) => Some(id.clone()),
                _ => None,
            });
            if let Some(id) = linked {
                return Err(SectionError::Linked(id).into());
            }
        }
        Ok(())
    }

    /// Adds the names of the rows `row` links to, and answers them as a search compares them.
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
            said.push_str(&plain(&names[to]));
            said.push('\n');
        }
        Ok(said)
    }

    fn pasts(&self, id: &str, limit: usize) -> Result<Vec<Past>> {
        read(self.records_page_matching(PAST, "section", id, "rev", None, limit)?)
    }

    /// Every row of a section, newest first.
    pub(crate) fn all_rows(&self, id: &str) -> Result<Vec<Row>> {
        read(self.section_rows(id, MAX_ROWS)?)
    }

    fn count_rows(&self, id: &str) -> Result<usize> {
        Ok(self.count_section_rows(id)?)
    }

    /// By title, so an edit does not move one in a list.
    pub(crate) fn sections(&self) -> Result<Vec<Section>> {
        let mut sections: Vec<Section> = self.all(SECTION)?;
        sections.retain(|section| !section.removed);
        sections.sort_by_key(|section| section.title.to_lowercase());
        Ok(sections)
    }

    /// Writes a section's new shape and keeps the one it had.
    fn reshape(&self, shape: &Section) -> Result<()> {
        let past = Past {
            section: shape.id.clone(),
            shape: self.one(SECTION, &shape.id)?,
            rev: shape.rev,
        };
        self.put(PAST, &past_id(&past), &past)?;
        for old in self.pasts(&shape.id, PAST_KEPT + 1)?.iter().skip(PAST_KEPT) {
            self.gone(PAST, &past_id(old))?;
        }
        self.put(SECTION, &shape.id, shape)
    }

    /// Saves shapes that may link to each other.
    pub(crate) fn save_shapes(&self, shapes: &[Section]) -> Result<()> {
        for shape in shapes {
            if self.one::<Section>(SECTION, &shape.id)?.is_none() {
                self.check_room()?;
            }
            self.check_title(shape)?;
            self.reshape(shape)?;
        }
        shapes.iter().try_for_each(|s| self.check_targets(s))
    }

    /// Empties the links of a section to rows that went while it was out of sight.
    fn drop_lost_links(&self, id: &str) -> Result<()> {
        for mut row in self.all_rows(id)? {
            let mut lost = Vec::new();
            for (field, value) in &row.values {
                if let Value::Link(to) = value {
                    if self.one::<Row>(ROW, to)?.is_none() {
                        lost.push(field.clone());
                    }
                }
            }
            if !lost.is_empty() {
                row.values.retain(|field, _| !lost.contains(field));
                row.rev += 1;
                self.put(ROW, &row.id, &row)?;
            }
        }
        Ok(())
    }

    pub(crate) fn section(&self, id: &str) -> Result<Section> {
        Ok(self
            .one::<Section>(SECTION, id)?
            .filter(|section| !section.removed)
            .ok_or_else(|| SectionError::UnknownSection(id.to_string()))?)
    }

    pub(crate) fn row(&self, id: &str) -> Result<Row> {
        Ok(self
            .one(ROW, id)?
            .ok_or_else(|| SectionError::UnknownRow(id.to_string()))?)
    }

    fn offered(&self, offer: &Offer) -> Result<Section> {
        let shape = match &offer.what {
            Proposal::New { shape, rows } => {
                shape.check()?;
                if self.one::<Section>(SECTION, &shape.id)?.is_some() {
                    return Err(SectionError::Taken(shape.title.clone()).into());
                }
                self.check_room()?;
                self.check_first(shape, rows)?;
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
        self.check_targets(&shape)?;
        Ok(shape)
    }

    /// Refuses rows that could not be saved with the new section `shape`.
    fn check_first(&self, shape: &Section, rows: &[Values]) -> Result<()> {
        if rows.len() > MAX_OPS {
            return Err(SectionError::TooMany {
                what: "rows at once",
                max: MAX_OPS,
            }
            .into());
        }
        for values in rows {
            self.check_links(shape, values)?;
            let mut row = Row {
                id: String::new(),
                section: shape.id.clone(),
                seq: 0,
                values: Default::default(),
                rev: 0,
                by: String::new(),
                wrote: None,
            };
            shape.write(&mut row, values.clone())?;
            fits(&row, MAX_ROW_BYTES)?;
        }
        Ok(())
    }

    fn names_of<'a>(
        &self,
        rows: impl Iterator<Item = &'a str>,
    ) -> Result<BTreeMap<String, String>> {
        let mut names = BTreeMap::new();
        for id in rows {
            let Some(row) = self.one::<Row>(ROW, id)? else {
                continue;
            };
            // One out of sight still has its name.
            if let Some(section) = self.one::<Section>(SECTION, &row.section)? {
                names.insert(id.to_string(), section.name_of(&row));
            }
        }
        Ok(names)
    }

    fn matching(
        &self,
        section: &Section,
        mut rows: Vec<Row>,
        by: &Search,
        names: &mut BTreeMap<String, String>,
    ) -> Result<Vec<Row>> {
        for (field, value) in &by.equals {
            section.field(field)?;
            rows.retain(|row| row.values.get(field) == Some(value));
        }
        if let Some(Within { field, part }) = &by.part {
            section.field(field)?;
            rows.retain(|row| part.has(row.values.get(field)));
        }
        let text = plain(by.text.trim());
        if text.is_empty() {
            return Ok(rows);
        }
        let mut found = Vec::new();
        for row in rows {
            if section.has(&row, |shown| plain(shown).contains(&text))
                || self.link_names(&row, names)?.contains(&text)
            {
                found.push(row);
            }
        }
        Ok(found)
    }

    /// The `rows` that `by` asks for, as `section` shows them.
    pub(crate) fn find(
        &self,
        section: &Section,
        rows: Vec<Row>,
        by: &Search,
        limit: usize,
    ) -> Result<Found> {
        let mut names = BTreeMap::new();
        let mut rows = self.matching(section, rows, by, &mut names)?;
        if let Some(sort) = &by.sort {
            let field = section.field(&sort.field)?;
            if matches!(field.kind, FieldKind::Link { .. }) {
                for row in &rows {
                    self.link_names(row, &mut names)?;
                }
            }
            // Rows with nothing there go last both ways; equal ones stay newest first.
            rows.sort_by(
                |a, b| match (a.values.get(&field.id), b.values.get(&field.id)) {
                    (Some(a), Some(b)) if sort.down => field.order(b, a, &names),
                    (Some(a), Some(b)) => field.order(a, b, &names),
                    (a, b) => b.is_some().cmp(&a.is_some()),
                },
            );
        }
        let mut found = Found {
            count: rows.len(),
            totals: section.totals(rows.iter()),
            counts: section.counts(rows.iter()),
            ..Found::default()
        };
        if let Some(after) = &by.after {
            let last = rows.iter().position(|row| row.id == *after);
            rows.drain(..=last.ok_or(SectionError::Stale)?);
        }
        found.more = rows.len() > limit;
        rows.truncate(limit);
        for row in &rows {
            self.link_names(row, &mut found.names)?;
        }
        found.rows = rows;
        Ok(found)
    }

    fn run_batch(&self, batch: &Batch, max: usize, max_bytes: usize) -> Result<()> {
        section::check_id(&batch.key)?;
        if batch.ops.len() > max {
            return Err(SectionError::TooMany {
                what: "changes at once",
                max,
            }
            .into());
        }
        let text = serde_json::to_vec(batch)?;
        if text.len() > max_bytes {
            return Err(SectionError::TooBig(max_bytes).into());
        }
        let Some(digest) = self.new_batch(&batch.key, &text)? else {
            return Ok(());
        };
        let mut touched = Vec::new();
        for op in &batch.ops {
            if let RowOp::Add { row, .. } = op {
                let number = row.rsplit_once('-').filter(|(key, _)| *key == batch.key);
                if number.is_none_or(|(_, n)| n.parse::<u16>().is_err()) {
                    return Err(SectionError::RowId.into());
                }
            }
            let wrote = Wrote {
                batch: batch.key.clone(),
                plugin: None,
            };
            touched.push(self.run(op, &batch.by, wrote)?);
        }
        self.keep_batch(&batch.key, digest, touched, None, max_bytes)?;
        Ok(())
    }

    /// The digest of a batch that did not run yet; none when the same one ran.
    pub(crate) fn new_batch(&self, key: &str, text: &[u8]) -> Result<Option<String>> {
        let digest = ArtifactId::of_bytes(text).0;
        let Some(ran) = self.one::<Ran>(RAN, key)? else {
            return Ok(Some(digest));
        };
        match (ran.digest == digest, ran.undone) {
            (true, false) => Ok(None),
            (true, true) => Err(SectionError::Stale.into()),
            (false, _) => Err(SectionError::Taken(key.to_string()).into()),
        }
    }

    /// Checks what a batch left and keeps what its undo needs. Answers the size of that.
    pub(crate) fn keep_batch(
        &self,
        key: &str,
        digest: String,
        mut touched: Vec<Touched>,
        plugin: Option<ByPlugin>,
        max_bytes: usize,
    ) -> Result<usize> {
        // How each row was before the first change to it.
        let mut seen = BTreeSet::new();
        touched.retain(|touched| seen.insert(touched.id.clone()));
        for touched in &mut touched {
            touched.left = self.one::<Row>(ROW, &touched.id)?.is_some();
        }
        self.check_whole(&touched)?;
        let written = Written {
            key: key.to_string(),
            touched,
            plugin,
        };
        let mut measured = written.clone();
        if measured.plugin.is_some() {
            for row in measured
                .touched
                .iter_mut()
                .filter_map(|t| t.before.as_mut())
            {
                *row = without_files(row);
            }
        }
        fits(&measured, max_bytes)?;
        let seq = match written.plugin {
            Some(_) => {
                self.put(PLUGIN_BATCH, key, &written)?;
                None
            }
            None => {
                let seq = self.last_batch()? + 1;
                self.put(BATCH, &batch_id(seq), &written)?;
                if let Some(old) = seq.checked_sub(BATCHES_KEPT) {
                    self.gone(BATCH, &batch_id(old))?;
                }
                Some(seq)
            }
        };
        let ran = Ran {
            digest,
            seq,
            undone: false,
        };
        self.put(RAN, key, &ran)?;
        Ok(serde_json::to_vec(&measured)?.len())
    }

    fn undo_batch(&self, key: &str) -> Result<()> {
        let mut ran: Ran = self.one(RAN, key)?.ok_or(SectionError::Stale)?;
        let (kind, id) = match ran.seq {
            Some(seq) => (BATCH, batch_id(seq)),
            None => (PLUGIN_BATCH, key.to_string()),
        };
        let written: Written = match ran.undone {
            false => self.one(kind, &id)?,
            true => None,
        }
        .ok_or(SectionError::Stale)?;
        for touched in &written.touched {
            let now: Option<Row> = self.one(ROW, &touched.id)?;
            let same = match &now {
                Some(row) => row.wrote.as_ref().is_some_and(|wrote| wrote.batch == key),
                None => !touched.left,
            };
            if !same {
                return Err(SectionError::Stale.into());
            }
            let Some(before) = &touched.before else {
                self.gone(ROW, &touched.id)?;
                continue;
            };
            // Above any revision a client can still hold.
            let rev = now.map_or(before.rev, |row| row.rev) + 1;
            let row = Row {
                rev,
                ..before.clone()
            };
            self.put(ROW, &row.id, &row)?;
        }
        self.check_whole(&written.touched)?;
        match kind {
            PLUGIN_BATCH => self.gone(kind, &id)?,
            // The number of the last one is the next one's start, so its record stays.
            _ => {
                let touched = Vec::new();
                self.put(kind, &id, &Written { touched, ..written })?;
            }
        }
        ran.undone = true;
        self.put(RAN, key, &ran)
    }

    /// Runs one change, and answers the row as it was.
    pub(crate) fn run(&self, op: &RowOp, by: &str, wrote: Wrote) -> Result<Touched> {
        let (before, mut row) = match op {
            RowOp::Add { section, row, .. } => {
                section::check_id(row)?;
                if self.one::<Row>(ROW, row)?.is_some() {
                    return Err(SectionError::Taken(row.clone()).into());
                }
                let last: Vec<Row> = read(self.section_rows(section, 1)?)?;
                let new = Row {
                    id: row.clone(),
                    section: section.clone(),
                    seq: last.first().map_or(1, |row| row.seq + 1),
                    values: Default::default(),
                    rev: 0,
                    by: by.to_string(),
                    wrote: None,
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
            left: true,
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
        let by_plugin = wrote.plugin.is_some();
        row.wrote = Some(wrote);
        match by_plugin {
            true => fits(&without_files(&row), MAX_ROW_BYTES)?,
            // A plugin's text and the paths may together pass it: the person can still change
            // such a row, as long as they do not make it larger.
            false => {
                let was = match &touched.before {
                    Some(before) => serde_json::to_vec(&before.values)?.len(),
                    None => 0,
                };
                if serde_json::to_vec(&row.values)?.len() > was {
                    fits(&row, MAX_ROW_BYTES)?;
                }
            }
        }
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

pub(crate) fn read<T: DeserializeOwned>(records: Vec<serde_json::Value>) -> Result<Vec<T>> {
    records
        .into_iter()
        .map(|record| Ok(serde_json::from_value(record)?))
        .collect()
}
