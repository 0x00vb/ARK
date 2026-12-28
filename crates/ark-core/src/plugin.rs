//! A plugin: code that shows and changes the rows of the sections a person links it to (ADR 0174).
//!
//! It names what it needs by its own words. [`Links`] says which section, field and option each
//! word is, and everything the code reads or writes passes through them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::section::{
    check_id, check_label, same_name, Decimal, Field, FieldKind, Row, Section, SectionError, Value,
    Values, ViewKind,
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
    pub tables: Vec<Table>,
    pub code: String,
}

/// Rows it works with, of a section the person picks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub role: String,
    pub title: String,
    #[serde(default)]
    pub access: Access,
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
    #[serde(flatten)]
    pub kind: NeedKind,
}

/// The kinds of a section's field but `file`: a plugin reaches no files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NeedKind {
    Text,
    Number,
    Money,
    Date,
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
        }
        match roles.len() == self.tables.len() {
            true => Ok(()),
            false => Err(SectionError::Taken(self.name.clone()).into()),
        }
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
            | (NeedKind::Number, FieldKind::Number { .. })
            | (NeedKind::Money, FieldKind::Money { .. })
            | (NeedKind::Date, FieldKind::Date) => Some(field.kind.clone()),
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
        let number = FieldKind::Number {
            min: None,
            total: false,
        };
        match self {
            // An amount's currency is the person's: it has none until it is linked.
            Self::Number | Self::Money => number,
            Self::Text => FieldKind::Text,
            Self::Date => FieldKind::Date,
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
    /// A row in the plugin's words. An option it did not name is left out.
    pub fn show(&self, row: &Row) -> Row {
        let mut values = BTreeMap::new();
        for (name, id) in &self.bound.fields {
            let known = self.shape.fields.iter().any(|f| f.id == *name);
            let Some(value) = row.values.get(id).filter(|_| known) else {
                continue;
            };
            let value = match value {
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

    pub fn may_write(&self) -> Result<()> {
        match self.table.access {
            Access::Write => Ok(()),
            Access::Read => Err(PluginError::ReadOnly(self.table.role.clone())),
        }
    }

    /// The section's field for the plugin's `name`.
    pub fn field(&self, name: &str) -> Result<&str> {
        self.shape.field(name)?;
        Ok(&self.bound.fields[name])
    }

    /// Values in the section's words, each checked as the plugin's own.
    pub fn values(&self, values: BTreeMap<String, Option<Value>>) -> Result<Values> {
        let mut out = Values::new();
        for (name, value) in values {
            let id = self.field(&name)?.to_string();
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

/// A first guess of the links: for each table the section with most of its fields by name and
/// kind. What it does not find is left for the person.
pub fn suggest(plugin: &Plugin, sections: &[Section]) -> Links {
    let mut links = Links::new();
    let mut taken = BTreeSet::new();
    for table in &plugin.tables {
        let score = |section: &Section| {
            let named = same_name(&section.title, &table.title);
            (alike(table, section).len(), named)
        };
        let free = sections
            .iter()
            .filter(|s| !s.removed && !taken.contains(&s.id));
        let Some(best) = free
            .max_by_key(|s| score(s))
            .filter(|s| score(s) > (0, false))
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
        links.insert(table.role.clone(), bound);
    }
    links
}

/// The needs of `table` that `section` has a field for, by label and kind.
fn alike<'a>(table: &'a Table, section: &'a Section) -> Vec<(&'a Need, &'a Field)> {
    let kind = |need: &NeedKind, field: &FieldKind| {
        matches!(
            (need, field),
            (NeedKind::Text, FieldKind::Text)
                | (NeedKind::Number, FieldKind::Number { .. })
                | (NeedKind::Money, FieldKind::Money { .. })
                | (NeedKind::Date, FieldKind::Date)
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
