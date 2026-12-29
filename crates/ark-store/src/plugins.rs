//! Plugins a person installed, and what each may read and write (ADR 0174).
//!
//! The code of a plugin is never trusted: every call finds the plugin, its links and the section
//! again, in the transaction that reads or writes.

use std::collections::{BTreeMap, BTreeSet};

use ark_core::plugin::{make, Links, Opened, Plugin, PluginError, PluginOp, Put};
use ark_core::section::{Currency, Decimal, Row, Section, SectionError, Value, Values, Wrote};
use ark_core::ArtifactId;
use serde::{Deserialize, Serialize};

use crate::sections::{read, ByPlugin, Found, RowOp, Search, SectionsError, Written, ROW, SECTION};
use crate::{RecordTransaction, Store, StoreError};

const PLUGIN: &str = "plugin";
/// What was removed, by id, so that putting it back keeps the version it could go back to.
const REMOVED: &str = "plugin_removed";
/// Plugins that wait for the person, by the plugin's id: one of each.
const OFFER: &str = "plugin_offer";
/// What a plugin wrote today and how much its undo holds, by plugin.
const USE: &str = "plugin_use";

pub const MAX_PLUGINS: usize = 20;
pub const MAX_PLUGIN_OFFERS: usize = 5;
/// Rows of each list a trial has.
pub const TRIED: usize = 2_000;
pub const MAX_WRITES: usize = 100;
pub const WRITES_A_DAY: u32 = 5_000;
const DAY: u64 = 24 * 60 * 60 * 1000;
/// How long what a plugin replaced can be put back.
const KEPT: u64 = 30 * DAY;
/// Of what the undo of one plugin holds. It stops writing before it loses any of that.
const MAX_KEPT_BYTES: u64 = 64 << 20;
const MAX_WRITE_BYTES: usize = 1 << 20;

#[derive(Debug, thiserror::Error)]
pub enum PluginsError {
    #[error(transparent)]
    Refused(#[from] PluginError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<SectionsError> for PluginsError {
    fn from(error: SectionsError) -> Self {
        match error {
            SectionsError::Refused(why) => Self::Refused(why.into()),
            SectionsError::Store(error) => Self::Store(error),
        }
    }
}

impl From<SectionError> for PluginsError {
    fn from(error: SectionError) -> Self {
        Self::Refused(error.into())
    }
}

type Result<T> = std::result::Result<T, PluginsError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    #[serde(flatten)]
    pub now: Version,
    /// The version it can go back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Version>,
}

/// A version with what the person allowed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub plugin: Plugin,
    pub links: Links,
}

/// A plugin someone proposes. It cannot run and has no links until the person installs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOffer {
    /// Who the person is told it comes from. `plugin.source` is who may offer another version.
    pub by: String,
    /// When, in milliseconds. Past [`MAX_PLUGIN_OFFERS`] the oldest of who made it goes.
    pub at: u64,
    pub plugin: Plugin,
}

/// Changes a plugin makes together or not at all, once for each `key`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginWrite {
    pub key: String,
    pub ops: Vec<PluginOp>,
}

/// A field of files of one row, as the person sees it.
#[derive(Clone, Debug)]
pub struct PluginFiles {
    /// The ids of the section and its field.
    pub section: String,
    pub field: String,
    pub rev: u64,
    pub files: Vec<String>,
    /// The plugin was allowed to change them.
    pub edit: bool,
}

/// One write of a plugin. `key` undoes it, like any other batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PluginChange {
    pub key: String,
    pub at: u64,
    /// How many rows, by section.
    pub rows: BTreeMap<String, usize>,
}

#[derive(Default, Serialize, Deserialize)]
struct Use {
    day: u64,
    writes: u32,
    bytes: u64,
    /// When it wrote last. The next is always later, so its changes have an order.
    last: u64,
}

impl Store {
    /// Installs a plugin, another version of it, or other links for it. Only for the person.
    /// Each section, field and option `links` leaves out is made with it, all of it or nothing;
    /// new amounts are in `currency`.
    pub fn install_plugin(
        &self,
        scope: &str,
        plugin: Plugin,
        mut links: Links,
        currency: Option<Currency>,
    ) -> Result<Installed> {
        plugin.check()?;
        self.transact_records(scope, |tx| {
            let made = make(&plugin, &mut links, &tx.sections()?, currency)?;
            tx.save_shapes(&made)?;
            let before = match tx.replaced(&plugin)? {
                Some(old) if old.now.plugin == plugin => old.before,
                // A changed one over a changed one: what to go back to is still the original.
                Some(old) if old.now.plugin.from.is_some() && plugin.from.is_some() => {
                    old.before.or(Some(old.now))
                }
                Some(old) => Some(old.now),
                None => {
                    let gone: Option<Installed> = tx.one(REMOVED, &plugin.id)?;
                    let same = gone.filter(|gone| gone.now.plugin == plugin);
                    same.and_then(|gone| gone.before)
                }
            };
            tx.gone(REMOVED, &plugin.id)?;
            // One offered since the person looked is another, and still waits.
            let offered: Option<PluginOffer> = tx.one(OFFER, &plugin.id)?;
            if offered.is_some_and(|offer| offer.plugin == plugin) {
                tx.gone(OFFER, &plugin.id)?;
            }
            let now = Version { plugin, links };
            tx.open_all(&now)?;
            let installed = Installed { now, before };
            tx.put(PLUGIN, &installed.now.plugin.id, &installed)?;
            Ok(installed)
        })
    }

    /// Keeps a plugin for the person to look at. It takes the place of an earlier one with its
    /// id and origin, whoever offered that.
    pub fn offer_plugin(&self, scope: &str, offer: &PluginOffer) -> Result<()> {
        let plugin = &offer.plugin;
        plugin.check()?;
        self.transact_records(scope, |tx| {
            if tx
                .replaced(plugin)?
                .is_some_and(|old| old.now.plugin == *plugin)
            {
                return Err(SectionError::Taken(plugin.name.clone()).into());
            }
            let mut others: Vec<PluginOffer> = tx.all(OFFER)?;
            if let Some(at) = others.iter().position(|o| o.plugin.id == plugin.id) {
                if others.remove(at).plugin.origin() != plugin.origin() {
                    return Err(PluginError::OtherSource(plugin.id.clone()).into());
                }
            }
            // One who offers a lot drops their own, never another's.
            others.retain(|other| other.plugin.source == plugin.source);
            others.sort_by_key(|other| std::cmp::Reverse(other.at));
            for old in others.iter().skip(MAX_PLUGIN_OFFERS - 1) {
                tx.gone(OFFER, &old.plugin.id)?;
            }
            Ok(tx.put(OFFER, &plugin.id, offer)?)
        })
    }

    pub fn plugin_offers(&self, scope: &str) -> Result<Vec<PluginOffer>> {
        self.transact_records(scope, |tx| Ok(tx.all(OFFER)?))
    }

    /// Installs a plugin in `trial`, an empty store, over a copy of the lists it is linked to.
    /// Nothing comes back from there. Answers whether a list has more rows than the copy.
    pub fn try_plugin(
        &self,
        scope: &str,
        plugin: Plugin,
        links: Links,
        currency: Option<Currency>,
        trial: &Store,
    ) -> Result<bool> {
        plugin.check()?;
        let mut part = false;
        let (sections, rows) = self.transact_records::<_, PluginsError>(scope, |tx| {
            tx.replaced(&plugin)?;
            let sections = tx.sections()?;
            let mut rows: Vec<Row> = Vec::new();
            for section in &sections {
                if links.values().any(|bound| bound.section == section.id) {
                    let mut some = tx.section_rows(&section.id, TRIED + 1)?;
                    part |= some.len() > TRIED;
                    some.truncate(TRIED);
                    rows.extend(read::<Row>(some)?);
                }
            }
            Ok((sections, rows))
        })?;
        trial.transact_records::<_, PluginsError>(scope, |tx| {
            for section in &sections {
                tx.put(SECTION, &section.id, section)?;
            }
            for row in &rows {
                tx.put(ROW, &row.id, row)?;
            }
            Ok(())
        })?;
        trial.install_plugin(scope, plugin, links, currency)?;
        Ok(part)
    }

    /// Links an installed plugin again, as an install does.
    pub fn link_plugin(
        &self,
        scope: &str,
        id: &str,
        links: Links,
        currency: Option<Currency>,
    ) -> Result<Installed> {
        let installed = self.transact_records(scope, |tx| tx.plugin(id))?;
        self.install_plugin(scope, installed.now.plugin, links, currency)
    }

    /// Goes back to the version before, with what that one was allowed.
    pub fn restore_plugin(&self, scope: &str, id: &str) -> Result<Installed> {
        self.transact_records(scope, |tx| {
            let now = tx.plugin(id)?.before.ok_or(SectionError::Stale)?;
            let installed = Installed { now, before: None };
            tx.put(PLUGIN, id, &installed)?;
            Ok(installed)
        })
    }

    /// Takes a plugin away. The rows it wrote stay, and can still be undone.
    pub fn remove_plugin(&self, scope: &str, id: &str) -> Result<()> {
        self.transact_records(scope, |tx| {
            let installed = tx.plugin(id)?;
            tx.put(REMOVED, id, &installed)?;
            Ok(tx.gone(PLUGIN, id)?)
        })
    }

    pub fn plugins(&self, scope: &str) -> Result<Vec<Installed>> {
        self.transact_records(scope, |tx| {
            let mut plugins: Vec<Installed> = tx.all(PLUGIN)?;
            plugins.sort_by_key(|p| p.now.plugin.name.to_lowercase());
            Ok(plugins)
        })
    }

    /// The tables of a plugin in its own words, when every link still holds.
    pub fn plugin_tables(&self, scope: &str, id: &str) -> Result<Vec<Section>> {
        self.transact_records(scope, |tx| tx.open_all(&tx.plugin(id)?.now))
    }

    pub fn plugin_rows(
        &self,
        scope: &str,
        id: &str,
        role: &str,
        by: &Search,
        limit: usize,
    ) -> Result<Found> {
        self.transact_records(scope, |tx| {
            let version = tx.plugin(id)?.now;
            let (open, section) = tx.open(&version, role)?;
            let looked = by.equals.keys().map(String::as_str);
            let looked = looked.chain(by.part.iter().map(|within| within.field.as_str()));
            let mut looked = looked.chain(by.sort.iter().map(|sort| sort.field.as_str()));
            if let Some(field) = looked.find(|field| open.is_file(field)) {
                let (field, wants) = (field.to_string(), "files, which cannot be looked by");
                return Err(PluginError::from(SectionError::WrongKind { field, wants }).into());
            }
            let kept = tx.all_rows(&section.id)?;
            let rows = kept.iter().map(|row| open.show(row)).collect();
            let mut found = tx.find(&open.shape, rows, by, limit)?;
            let given: BTreeSet<&str> = found.rows.iter().map(|row| row.id.as_str()).collect();
            found.files = kept
                .iter()
                .filter(|row| given.contains(row.id.as_str()))
                .map(|row| (row.id.clone(), open.file_counts(row)))
                .filter(|(_, counts)| !counts.is_empty())
                .collect();
            Ok(found)
        })
    }

    /// The files of one field of a row, for the page that draws them. Never for the code.
    pub fn plugin_files(
        &self,
        scope: &str,
        id: &str,
        row: &str,
        field: &str,
    ) -> Result<PluginFiles> {
        self.transact_records(scope, |tx| {
            let version = tx.plugin(id)?.now;
            let (open, section) = tx.open_row(&version, row)?;
            if !open.is_file(field) {
                let (field, wants) = (field.to_string(), "something other than files");
                return Err(PluginError::from(SectionError::WrongKind { field, wants }).into());
            }
            let held = open.field(field)?.to_string();
            let found: Row = tx
                .one(ROW, row)?
                .ok_or_else(|| PluginsError::from(SectionError::UnknownRow(row.to_string())))?;
            let files = match found.values.get(&held) {
                Some(Value::File(files)) => files.0.clone(),
                _ => Vec::new(),
            };
            Ok(PluginFiles {
                section: section.id,
                rev: found.rev,
                files,
                edit: open.may_write().is_ok() && open.field_to_write(field).is_ok(),
                field: held,
            })
        })
    }

    /// Answers the ids of the rows added, by the place of each `add` among the changes.
    pub fn write_plugin_rows(
        &self,
        scope: &str,
        id: &str,
        write: &PluginWrite,
        now: u64,
    ) -> Result<BTreeMap<usize, String>> {
        self.transact_records(scope, |tx| tx.plugin_write(id, write, now))
    }

    /// What a plugin wrote before `at` and can still be undone, newest first.
    pub fn plugin_changes(
        &self,
        scope: &str,
        id: &str,
        at: u64,
        limit: usize,
    ) -> Result<Vec<PluginChange>> {
        self.transact_records(scope, |tx| {
            let page = tx.plugin_batches(id, at, limit)?;
            let changes = read::<Written>(page)?.into_iter().filter_map(|written| {
                let mut rows = BTreeMap::new();
                for touched in &written.touched {
                    *rows.entry(touched.section.clone()).or_default() += 1;
                }
                let at = written.plugin?.at;
                let key = written.key;
                Some(PluginChange { key, at, rows })
            });
            Ok(changes.collect())
        })
    }

    /// Undoes what a plugin wrote from `at` on, newest first. Answers how many went back, and how
    /// many stay because someone changed one of their rows since.
    pub fn undo_plugin_since(&self, scope: &str, id: &str, at: u64) -> Result<(usize, usize)> {
        let (mut undone, mut stay) = (0, 0);
        let mut before = u64::MAX;
        loop {
            let page = self.plugin_changes(scope, id, before, 100)?;
            let Some(last) = page.last() else {
                return Ok((undone, stay));
            };
            before = last.at;
            for change in page {
                if change.at < at {
                    return Ok((undone, stay));
                }
                match self.undo_rows(scope, &change.key) {
                    Ok(()) => undone += 1,
                    Err(SectionsError::Refused(_)) => stay += 1,
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
}

impl RecordTransaction<'_> {
    fn plugin(&self, id: &str) -> Result<Installed> {
        let found = self.one(PLUGIN, id)?;
        Ok(found.ok_or_else(|| PluginError::UnknownPlugin(id.to_string()))?)
    }

    /// What `plugin` would take the place of, when it may be installed.
    fn replaced(&self, plugin: &Plugin) -> Result<Option<Installed>> {
        let old: Option<Installed> = self.one(PLUGIN, &plugin.id)?;
        match &old {
            Some(old) if old.now.plugin.origin() != plugin.origin() => {
                Err(PluginError::OtherSource(plugin.id.clone()).into())
            }
            None if self.list_records(PLUGIN)?.len() >= MAX_PLUGINS => {
                let (what, max) = ("plugins", MAX_PLUGINS);
                Err(SectionError::TooMany { what, max }.into())
            }
            _ => Ok(old),
        }
    }

    fn open<'a>(&self, version: &'a Version, role: &str) -> Result<(Opened<'a>, Section)> {
        let table = version.plugin.table(role)?;
        let not_linked = || PluginError::NotLinked {
            table: table.title.clone(),
            field: None,
        };
        let bound = version.links.get(role).ok_or_else(not_linked)?;
        let section = match self.section(&bound.section) {
            Err(SectionsError::Refused(_)) => return Err(not_linked().into()),
            other => other?,
        };
        Ok((
            version.plugin.open(&version.links, role, &section)?,
            section,
        ))
    }

    fn open_all(&self, version: &Version) -> Result<Vec<Section>> {
        let mut shapes = Vec::new();
        let mut linked = Vec::new();
        for table in &version.plugin.tables {
            let (open, section) = self.open(version, &table.role)?;
            // A row must say which table it is of.
            if linked.contains(&section.id) {
                return Err(SectionError::Taken(section.title).into());
            }
            linked.push(section.id);
            shapes.push(open.shape);
        }
        Ok(shapes)
    }

    fn plugin_write(
        &self,
        id: &str,
        write: &PluginWrite,
        now: u64,
    ) -> Result<BTreeMap<usize, String>> {
        if write.ops.len() > MAX_WRITES {
            let (what, max) = ("changes at once", MAX_WRITES);
            return Err(SectionError::TooMany { what, max }.into());
        }
        let text = serde_json::to_vec(write).map_err(StoreError::from)?;
        if text.len() > MAX_WRITE_BYTES {
            return Err(SectionError::TooBig(MAX_WRITE_BYTES).into());
        }
        let version = self.plugin(id)?.now;
        if write.ops.is_empty() {
            return Ok(BTreeMap::new());
        }
        // A key of its own space: it can neither meet nor guess one of the person's.
        let key = ArtifactId::of_bytes(format!("plugin\n{id}\n{}", write.key).as_bytes()).0;
        let key = key[..40].to_string();
        let row_of = |at: usize| format!("{key}-{at}");
        let adds = |(at, op): (usize, &PluginOp)| {
            matches!(op, PluginOp::Add { .. }).then(|| (at, row_of(at)))
        };
        let added = write.ops.iter().enumerate().filter_map(adds).collect();
        let Some(digest) = self.new_batch(&key, &text)? else {
            return Ok(added);
        };
        let mut used = self.plugin_use(id, now)?;
        let by = format!("plugin: {}", version.plugin.name);
        let linked: BTreeSet<&str> = write
            .ops
            .iter()
            .filter_map(|op| match op {
                PluginOp::Add { values, .. } | PluginOp::Set { values, .. } => Some(values),
                PluginOp::Increase { .. } => None,
            })
            .flat_map(|values| values.values().flatten())
            .filter_map(|put| match put {
                Put::Added(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let mut names = BTreeMap::new();
        let mut touched = Vec::new();
        for (at, op) in write.ops.iter().enumerate() {
            let (open, section) = match op {
                PluginOp::Add { role, .. } => self.open(&version, role)?,
                PluginOp::Set { row, .. } | PluginOp::Increase { row, .. } => {
                    self.open_row(&version, row)?
                }
            };
            open.may_write()?;
            let op = match op {
                PluginOp::Add { name, values, .. } => {
                    let mut values = self.put_values(&open, &section, values, &names)?;
                    // A row the code gives no name has one, so what the person did is kept.
                    let first = section.fields.first().map(|f| f.id.as_str());
                    let mut own = open.bound.fields.keys();
                    if let Some(id) = own.find_map(|need| {
                        let id = open.field_to_write(need).ok()?;
                        (Some(id) == first).then(|| id.to_string())
                    }) {
                        // A name another op links to is a word of the code, not of the person.
                        let called = name.as_ref().filter(|name| !linked.contains(name.as_str()));
                        let called = called.unwrap_or(&open.table.title);
                        let called = || Some(Value::Text(called.clone()));
                        let own = values.entry(id).or_default();
                        *own = own.take().or_else(called);
                    }
                    if let Some(name) = name {
                        names.insert(name.as_str(), row_of(at));
                    }
                    RowOp::Add {
                        section: section.id.clone(),
                        row: row_of(at),
                        values,
                    }
                }
                PluginOp::Set { row, rev, values } => RowOp::Set {
                    row: row.clone(),
                    rev: *rev,
                    values: self.put_values(&open, &section, values, &names)?,
                },
                PluginOp::Increase { row, field, by } => RowOp::Increase {
                    row: row.clone(),
                    field: open.field_to_write(field)?.to_string(),
                    by: *by,
                },
            };
            let wrote = Wrote {
                batch: key.clone(),
                plugin: Some(id.to_string()),
            };
            touched.push(self.run(&op, &by, wrote).map_err(|error| match error {
                SectionsError::Refused(why) => open.refusal(why, &section).into(),
                other => PluginsError::from(other),
            })?);
        }
        let by = ByPlugin {
            plugin: id.to_string(),
            at: now.max(used.last + 1),
        };
        used.last = by.at;
        used.writes += 1;
        used.bytes += self.keep_batch(&key, digest, touched, Some(by), MAX_WRITE_BYTES)? as u64;
        if used.writes > WRITES_A_DAY || used.bytes > MAX_KEPT_BYTES {
            return Err(PluginError::Full.into());
        }
        self.put(USE, id, &used)?;
        Ok(added)
    }

    /// The table a row is of. One of no table of the plugin reads as not there.
    fn open_row<'a>(&self, version: &'a Version, row: &str) -> Result<(Opened<'a>, Section)> {
        let unknown = || SectionError::UnknownRow(row.to_string());
        let found: Row = self.one(ROW, row)?.ok_or_else(unknown)?;
        let mut links = version.links.iter();
        let role = links.find(|(_, bound)| bound.section == found.section);
        self.open(version, role.ok_or_else(unknown)?.0)
    }

    fn put_values(
        &self,
        open: &Opened<'_>,
        section: &Section,
        values: &BTreeMap<String, Option<Put>>,
        names: &BTreeMap<&str, String>,
    ) -> Result<Values> {
        let mut out = BTreeMap::new();
        for (field, put) in values {
            let value = match put {
                None => None,
                Some(Put::Is(value)) => Some(value.clone()),
                Some(Put::Added(name)) => {
                    let row = names.get(name.as_str());
                    let row = row.ok_or_else(|| PluginError::UnknownName(name.clone()))?;
                    Some(Value::Link(row.clone()))
                }
                Some(Put::Next) => {
                    let id = open.field(field)?;
                    let highest = self.all_rows(&section.id)?.iter().fold(
                        Decimal::default(),
                        |highest, row| match row.values.get(id) {
                            Some(Value::Number(number)) => highest.max(*number),
                            _ => highest,
                        },
                    );
                    let next = highest.checked_add(Decimal::from(1));
                    Some(Value::Number(next.ok_or(SectionError::Stale)?))
                }
            };
            out.insert(field.clone(), value);
        }
        Ok(open.values(out)?)
    }

    /// What it used today. The first of a day lets go of what is too old to undo.
    fn plugin_use(&self, id: &str, now: u64) -> Result<Use> {
        let used: Use = self.one(USE, id)?.unwrap_or_default();
        let day = now / DAY;
        if used.day == day {
            return Ok(used);
        }
        let bytes = self.trim_plugin_batches(id, now.saturating_sub(KEPT))?;
        Ok(Use {
            day,
            writes: 0,
            bytes,
            last: used.last,
        })
    }
}
