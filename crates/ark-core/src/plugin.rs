//! A plugin: code that shows and changes the rows of the sections a person links it to (ADR 0174).
//!
//! It names what it needs by its own words. [`Links`] says which section, field and option each
//! word is, and everything the code reads or writes passes through them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::section::{
    check_id, check_label, same_name, Currency, Decimal, Field, FieldKind, Row, Section,
    SectionError, Value, Values, ViewKind,
};

pub const MAX_CODE: usize = 256 << 10;
pub const MAX_TABLES: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "code", content = "about", rename_all = "snake_case")]
pub enum PluginError {
    #[error("a plugin needs code, of at most {MAX_CODE} bytes")]
    Code,
    #[error("a plugin needs between 1 and {MAX_TABLES} tables")]
    Tables,
    #[error("there is no plugin `{0}`")]
    UnknownPlugin(String),
    #[error("another plugin has the id `{0}`")]
    OtherSource(String),
    #[error("there is no table `{0}`")]
    UnknownTable(String),
    #[error("`{table}` has to be linked again{}", field.as_ref().map(|f| format!(": `{f}`")).unwrap_or_default())]
    NotLinked {
        table: String,
        field: Option<String>,
    },
    #[error("`{0}` may only be read")]
    ReadOnly(String),
    #[error("nothing before this is called `{0}`")]
    UnknownName(String),
    #[error("too many changes for today")]
    Full,
    #[error("too many calls at once")]
    TooFast,
    #[error("it has to be opened again")]
    Ended,
    #[error("that call is not one a plugin has")]
    Unreadable,
    #[error(transparent)]
    #[serde(untagged)]
    Refused(#[from] SectionError),
}

type Result<T> = std::result::Result<T, PluginError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    pub version: String,
    /// Who it comes from. The same id from another source is another plugin.
    pub source: String,
    /// What the screen of its own is called, beside the tabs of its lists.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub home: String,
    /// It is someone's changed version of this one. It keeps the id, so it takes over its place
    /// and its links, and the person can go back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Origin>,
    pub tables: Vec<Table>,
    pub code: String,
}

/// The plugin a changed one was made from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub source: String,
    pub version: String,
}

/// Rows it works with, of a section the person picks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub role: String,
    pub title: String,
    /// What its tab says, in the person's language, while its list still goes by `title`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tab: String,
    #[serde(default)]
    pub access: Access,
    /// Rows the plugin keeps for itself: the person is given no tab of them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    pub fields: Vec<Need>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    #[default]
    Read,
    Write,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    pub name: String,
    pub label: String,
    /// It only reads this one, in a table it may write.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    /// As `Field::also`, for a field that is made for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    #[serde(flatten)]
    pub kind: NeedKind,
}

/// The kinds of a section's field. A `file` one is only counted for the code: ARK shows the files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NeedKind {
    Text,
    /// `min` and `total` are for a field that is made for it, not asked of one there is.
    Number {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<Decimal>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        total: bool,
    },
    Money {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        total: bool,
    },
    Date,
    File,
    Choice {
        options: Vec<Named>,
    },
    /// A row of another of its tables.
    Link {
        role: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    pub label: String,
}

/// What each table of a plugin is, by role.
pub type Links = BTreeMap<String, Bound>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bound {
    pub section: String,
    /// The section's field for each name.
    pub fields: BTreeMap<String, String>,
    /// The field's option for each name, by the name of the field.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, BTreeMap<String, String>>,
}

/// A value a plugin writes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Put {
    Is(Value),
    /// The highest of the section plus one.
    Next,
    /// The row an earlier `add` of the same write named.
    Added(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PluginOp {
    Add {
        role: String,
        #[serde(default)]
        name: Option<String>,
        values: BTreeMap<String, Option<Put>>,
    },
    Set {
        row: String,
        rev: u64,
        values: BTreeMap<String, Option<Put>>,
    },
    Increase {
        row: String,
        field: String,
        by: Decimal,
    },
}

impl Plugin {
    pub fn check(&self) -> Result<()> {
        check_id(&self.id)?;
        check_label(&self.name)?;
        check_label(&self.version)?;
        check_label(&self.source)?;
        if !self.home.is_empty() {
            check_label(&self.home)?;
        }
        if let Some(from) = &self.from {
            check_label(&from.source)?;
            check_label(&from.version)?;
        }
        if !self.icon.is_empty() {
            check_id(&self.icon)?;
        }
        if self.code.trim().is_empty() || self.code.len() > MAX_CODE {
            return Err(PluginError::Code);
        }
        if self.tables.is_empty() || self.tables.len() > MAX_TABLES {
            return Err(PluginError::Tables);
        }
        let roles: BTreeSet<&str> = self.tables.iter().map(|t| t.role.as_str()).collect();
        for table in &self.tables {
            for need in &table.fields {
                if let NeedKind::Link { role } = &need.kind {
                    if !roles.contains(role.as_str()) {
                        return Err(PluginError::UnknownTable(role.clone()));
                    }
                }
            }
            table.shape().check()?;
            if !table.tab.is_empty() {
                check_label(&table.tab)?;
            }
        }
        match roles.len() == self.tables.len() {
            true => Ok(()),
            false => Err(SectionError::Taken(self.name.clone()).into()),
        }
    }

    /// Who it first came from. Only a plugin with the same may take the place of one.
    pub fn origin(&self) -> &str {
        self.from.as_ref().map_or(&self.source, |from| &from.source)
    }

    pub fn table(&self, role: &str) -> Result<&Table> {
        let mut tables = self.tables.iter();
        tables
            .find(|t| t.role == role)
            .ok_or_else(|| PluginError::UnknownTable(role.to_string()))
    }

    /// The table of `role` over the `section` it is linked to, when that still has all it needs.
    pub fn open<'a>(
        &'a self,
        links: &'a Links,
        role: &str,
        section: &Section,
    ) -> Result<Opened<'a>> {
        let table = self.table(role)?;
        let not_linked = |field: Option<&str>| PluginError::NotLinked {
            table: table.title.clone(),
            field: field.map(str::to_string),
        };
        let bound = links.get(role).ok_or_else(|| not_linked(None))?;
        if bound.section != section.id || section.removed {
            return Err(not_linked(None));
        }
        let mut used = BTreeSet::new();
        let mut fields = Vec::new();
        for need in &table.fields {
            let missing = || not_linked(Some(&need.label));
            let id = bound.fields.get(&need.name).ok_or_else(missing)?;
            let field = section.shown().find(|f| f.id == *id).ok_or_else(missing)?;
            let kind = need.over(field, bound, links).ok_or_else(missing)?;
            if !used.insert(id) {
                return Err(missing());
            }
            fields.push(Field {
                id: need.name.clone(),
                label: need.name.clone(),
                kind,
                removed: false,
                also: Vec::new(),
            });
        }
        let shape = Section {
            fields,
            ..table.shape()
        };
        Ok(Opened {
            table,
            bound,
            shape,
        })
    }
}

impl Table {
    /// The section it would like to have.
    pub fn shape(&self) -> Section {
        let field = |need: &Need| Field {
            id: need.name.clone(),
            label: need.label.clone(),
            kind: need.kind.wish(),
            removed: false,
            also: need.also.clone(),
        };
        Section {
            id: self.role.clone(),
            title: self.title.clone(),
            icon: String::new(),
            view: ViewKind::List,
            fields: self.fields.iter().map(field).collect(),
            rev: 0,
            removed: false,
        }
    }
}

impl Need {
    /// The kind of `field` in the plugin's words, when it can be this.
    fn over(&self, field: &Field, bound: &Bound, links: &Links) -> Option<FieldKind> {
        match (&self.kind, &field.kind) {
            (NeedKind::Text, FieldKind::Text)
            | (NeedKind::Number { .. }, FieldKind::Number { .. })
            | (NeedKind::Money { .. }, FieldKind::Money { .. })
            | (NeedKind::Date, FieldKind::Date)
            | (NeedKind::File, FieldKind::File) => Some(field.kind.clone()),
            (NeedKind::Link { role }, FieldKind::Link { section }) => {
                (links.get(role)?.section == *section).then(|| FieldKind::Link {
                    section: role.clone(),
                })
            }
            (NeedKind::Choice { options }, FieldKind::Choice { options: theirs }) => {
                let ids = bound.options.get(&self.name)?;
                let mut used = BTreeSet::new();
                let mut named = Vec::new();
                for option in options {
                    let id = ids.get(&option.name)?;
                    let theirs = theirs.iter().find(|o| o.id == *id && !o.removed)?;
                    if !used.insert(id) {
                        return None;
                    }
                    named.push(crate::section::ChoiceOption {
                        id: option.name.clone(),
                        ..theirs.clone()
                    });
                }
                Some(FieldKind::Choice { options: named })
            }
            _ => None,
        }
    }
}

impl NeedKind {
    fn wish(&self) -> FieldKind {
        match self {
            Self::Number { min, total } => FieldKind::Number {
                min: *min,
                total: *total,
            },
            // An amount's currency is the person's: it has none until it is linked.
            Self::Money { total } => FieldKind::Number {
                min: None,
                total: *total,
            },
            Self::Text => FieldKind::Text,
            Self::Date => FieldKind::Date,
            Self::File => FieldKind::File,
            Self::Link { role } => FieldKind::Link {
                section: role.clone(),
            },
            Self::Choice { options } => FieldKind::Choice {
                options: options
                    .iter()
                    .map(|o| crate::section::ChoiceOption {
                        id: o.name.clone(),
                        label: o.label.clone(),
                        tone: Default::default(),
                        removed: false,
                    })
                    .collect(),
            },
        }
    }
}

/// A table with its links, checked against the section as it is now.
#[derive(Clone, Debug)]
pub struct Opened<'a> {
    pub table: &'a Table,
    pub bound: &'a Bound,
    /// The section in the plugin's words: only what it named.
    pub shape: Section,
}

impl Opened<'_> {
    /// A row in the plugin's words. An option it did not name is left out, and files always: see
    /// [`Self::file_counts`].
    pub fn show(&self, row: &Row) -> Row {
        let mut values = BTreeMap::new();
        for (name, id) in &self.bound.fields {
            let known = self.shape.fields.iter().any(|f| f.id == *name);
            let Some(value) = row.values.get(id).filter(|_| known) else {
                continue;
            };
            let value = match value {
                Value::File(_) => continue,
                Value::Choice(option) => {
                    let mut named = self.bound.options.get(name).into_iter().flatten();
                    match named.find(|(_, id)| *id == option) {
                        Some((name, _)) => Value::Choice(name.clone()),
                        None => continue,
                    }
                }
                other => other.clone(),
            };
            values.insert(name.clone(), value);
        }
        Row {
            id: row.id.clone(),
            section: self.table.role.clone(),
            seq: row.seq,
            values,
            rev: row.rev,
            by: String::new(),
            wrote: None,
        }
    }

    /// How many files each file field of a row holds, by the plugin's names.
    pub fn file_counts(&self, row: &Row) -> BTreeMap<String, usize> {
        let held = |(name, id): (&String, &String)| match row.values.get(id) {
            Some(Value::File(files)) => Some((name.clone(), files.0.len())),
            _ => None,
        };
        self.bound.fields.iter().filter_map(held).collect()
    }

    /// Whether `name` is a field of files: the code neither reads it, looks by it, nor writes it.
    pub fn is_file(&self, name: &str) -> bool {
        let mut fields = self.shape.fields.iter();
        fields.any(|f| f.id == name && f.kind == FieldKind::File)
    }

    pub fn may_write(&self) -> Result<()> {
        match self.table.access {
            Access::Write => Ok(()),
            Access::Read => Err(PluginError::ReadOnly(self.table.role.clone())),
        }
    }

    /// The section's field for the plugin's `name`, when it may write that one.
    pub fn field_to_write(&self, name: &str) -> Result<&str> {
        match self.table.fields.iter().any(|n| n.name == name && n.fixed) {
            true => Err(PluginError::ReadOnly(name.to_string())),
            false => self.field(name),
        }
    }

    /// The section's field for the plugin's `name`.
    pub fn field(&self, name: &str) -> Result<&str> {
        self.shape.field(name)?;
        Ok(&self.bound.fields[name])
    }

    /// Values to write, in the section's words, each checked as the plugin's own.
    pub fn values(&self, values: BTreeMap<String, Option<Value>>) -> Result<Values> {
        let mut out = Values::new();
        for (name, value) in values {
            if self.is_file(&name) {
                return Err(PluginError::ReadOnly(name));
            }
            let id = self.field_to_write(&name)?.to_string();
            if let Some(value) = &value {
                self.shape.field(&name)?.check(value)?;
            }
            let value = value.map(|value| match value {
                Value::Choice(option) => Value::Choice(self.bound.options[&name][&option].clone()),
                other => other,
            });
            out.insert(id, value);
        }
        Ok(out)
    }

    /// A refusal of the section, told in the plugin's words.
    pub fn refusal(&self, why: SectionError, section: &Section) -> PluginError {
        let named = |said: String| {
            let mut fields = self.bound.fields.iter();
            let same = |id: &str| id == said || section.field(id).is_ok_and(|f| f.label == said);
            let name = fields
                .find(|(_, id)| same(id))
                .map(|(name, _)| name.clone());
            name.unwrap_or_default()
        };
        PluginError::Refused(match why {
            SectionError::WrongKind { field, wants } => SectionError::WrongKind {
                field: named(field),
                wants,
            },
            SectionError::BelowMinimum { field, min } => SectionError::BelowMinimum {
                field: named(field),
                min,
            },
            SectionError::UnknownField(field) => SectionError::UnknownField(named(field)),
            other => other,
        })
    }
}

/// A first guess of the links: for each table the section of its name, or one that has all of its
/// fields by label and kind. What it does not find is left for the person.
pub fn suggest(plugin: &Plugin, sections: &[Section]) -> Links {
    let mut links = Links::new();
    let mut taken = BTreeSet::new();
    for table in &plugin.tables {
        let score = |section: &Section| {
            let named = same_name(&section.title, &table.title);
            (named, alike(table, section).len())
        };
        let free = sections
            .iter()
            .filter(|s| !s.removed && !taken.contains(&s.id));
        let Some(best) = free
            // A name alone says nothing: every section has one.
            .filter(|s| score(s).0 || score(s).1 == table.fields.len().max(2))
            .max_by_key(|s| score(s))
        else {
            continue;
        };
        taken.insert(best.id.clone());
        let mut bound = Bound {
            section: best.id.clone(),
            ..Bound::default()
        };
        for (need, field) in alike(table, best) {
            if let (NeedKind::Choice { options }, FieldKind::Choice { options: theirs }) =
                (&need.kind, &field.kind)
            {
                let same = |o: &Named| {
                    let mut shown = theirs.iter().filter(|t| !t.removed);
                    let found = shown.find(|t| same_name(&t.label, &o.label))?;
                    Some((o.name.clone(), found.id.clone()))
                };
                let named = options.iter().filter_map(same).collect();
                bound.options.insert(need.name.clone(), named);
            }
            bound.fields.insert(need.name.clone(), field.id.clone());
        }
        // The first field of both names the row, whatever each calls it.
        if let (Some(need), Some(field)) = (table.fields.first(), best.fields.first()) {
            let taken = bound.fields.values().any(|id| *id == field.id);
            if need.kind == NeedKind::Text && !taken {
                let names = bound.fields.entry(need.name.clone());
                names.or_insert_with(|| field.id.clone());
            }
        }
        links.insert(table.role.clone(), bound);
    }
    links
}

/// Gives every table, field and option `links` leaves out a new one. Answers the sections to save,
/// new or with what was added. New amounts are in `currency`.
pub fn make(
    plugin: &Plugin,
    links: &mut Links,
    sections: &[Section],
    currency: Option<Currency>,
) -> Result<Vec<Section>> {
    let id = || uuid::Uuid::new_v4().to_string();
    let mut seen = BTreeSet::new();
    for bound in links.values().filter(|b| !b.section.is_empty()) {
        if !seen.insert(&bound.section) {
            let twice = sections.iter().find(|s| s.id == bound.section);
            let title = twice.map(|s| s.title.clone()).unwrap_or_default();
            return Err(SectionError::Taken(title).into());
        }
    }
    // The sections first, so a link has where to go.
    let mut fresh = BTreeSet::new();
    for table in &plugin.tables {
        let bound = links.entry(table.role.clone()).or_default();
        if bound.section.is_empty() {
            bound.section = id();
            fresh.insert(table.role.as_str());
        }
    }
    let target = links.clone();
    let mut titles: Vec<String> = sections
        .iter()
        .filter(|s| !s.removed)
        .map(|s| s.title.clone())
        .collect();
    let mut made = Vec::new();
    for table in &plugin.tables {
        let Some(bound) = links.get_mut(&table.role) else {
            continue;
        };
        let mut section = if fresh.contains(table.role.as_str()) {
            let title = free(&table.title, &plugin.name, &titles);
            titles.push(title.clone());
            Section {
                id: bound.section.clone(),
                title,
                fields: Vec::new(),
                ..table.shape()
            }
        } else {
            let mut known = sections.iter();
            let found = known.find(|s| s.id == bound.section && !s.removed);
            found.cloned().ok_or_else(|| PluginError::NotLinked {
                table: table.title.clone(),
                field: None,
            })?
        };
        let before = section.clone();
        for need in &table.fields {
            if !bound.fields.contains_key(&need.name) {
                let labels: Vec<String> = section.shown().map(|f| f.label.clone()).collect();
                let kind = match &need.kind {
                    NeedKind::Money { total } => FieldKind::Money {
                        currency: currency.clone().ok_or_else(|| PluginError::NotLinked {
                            table: table.title.clone(),
                            field: Some(need.label.clone()),
                        })?,
                        total: *total,
                    },
                    NeedKind::Link { role } => FieldKind::Link {
                        section: target[role].section.clone(),
                    },
                    // Its options come below.
                    NeedKind::Choice { .. } => FieldKind::Choice {
                        options: Vec::new(),
                    },
                    other => other.wish(),
                };
                let field = Field {
                    id: id(),
                    label: free(&need.label, &plugin.name, &labels),
                    kind,
                    removed: false,
                    also: need.also.clone(),
                };
                bound.fields.insert(need.name.clone(), field.id.clone());
                section.fields.push(field);
            }
            let NeedKind::Choice { options } = &need.kind else {
                continue;
            };
            let field = &bound.fields[&need.name];
            let Some(FieldKind::Choice { options: theirs }) = section
                .fields
                .iter_mut()
                .find(|f| f.id == *field)
                .map(|f| &mut f.kind)
            else {
                continue;
            };
            let named = bound.options.entry(need.name.clone()).or_default();
            for option in options {
                if named.contains_key(&option.name) {
                    continue;
                }
                let labels: Vec<String> = theirs.iter().map(|o| o.label.clone()).collect();
                let new = id();
                named.insert(option.name.clone(), new.clone());
                theirs.push(crate::section::ChoiceOption {
                    id: new,
                    label: free(&option.label, &plugin.name, &labels),
                    tone: Default::default(),
                    removed: false,
                });
            }
        }
        if section != before || fresh.contains(table.role.as_str()) {
            section.rev += 1;
            section.check()?;
            made.push(section);
        }
    }
    Ok(made)
}

/// `label`, or with whose it is when something has that name.
fn free(label: &str, whose: &str, taken: &[String]) -> String {
    match taken.iter().any(|t| same_name(t, label)) {
        true => format!("{label} ({whose})"),
        false => label.to_string(),
    }
}

/// The needs of `table` that `section` has a field for, by label and kind.
fn alike<'a>(table: &'a Table, section: &'a Section) -> Vec<(&'a Need, &'a Field)> {
    let kind = |need: &NeedKind, field: &FieldKind| {
        matches!(
            (need, field),
            (NeedKind::Text, FieldKind::Text)
                | (NeedKind::Number { .. }, FieldKind::Number { .. })
                | (NeedKind::Money { .. }, FieldKind::Money { .. })
                | (NeedKind::Date, FieldKind::Date)
                | (NeedKind::File, FieldKind::File)
                | (NeedKind::Choice { .. }, FieldKind::Choice { .. })
                | (NeedKind::Link { .. }, FieldKind::Link { .. })
        )
    };
    let find = |need: &'a Need| {
        let mut shown = section.shown();
        let field =
            shown.find(|f| same_name(&f.label, &need.label) && kind(&need.kind, &f.kind))?;
        Some((need, field))
    };
    table.fields.iter().filter_map(find).collect()
}
