//! Sections: typed lists of things a person keeps (each with its own fields), described as data.
//!
//! A section holds no code and no look. A person, an agent and an app change one through the
//! same [`apply`], and write its rows through the same [`Section::write`], so what one of them
//! may not do, none may.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const MAX_FIELDS: usize = 30;
/// Removed fields stay with the section, so their values can come back.
pub const MAX_FIELDS_KEPT: usize = 100;
pub const MAX_OPTIONS: usize = 50;
pub const MAX_LABEL: usize = 80;
pub const MAX_ALSO: usize = 20;
pub const MAX_TEXT: usize = 4000;
pub const MAX_ID: usize = 64;
pub const MAX_FILES: usize = 10;
/// The largest amount a page (IEEE doubles) reads exactly.
pub const MAX_MONEY: i64 = (1 << 53) - 1;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "code", content = "about", rename_all = "snake_case")]
pub enum SectionError {
    #[error("no section `{0}`")]
    UnknownSection(String),
    #[error("no field `{0}`")]
    UnknownField(String),
    #[error("rows go together by a date, a choice or a link")]
    GroupField,
    #[error("that field has no total")]
    NoTotal,
    #[error("no option `{0}`")]
    UnknownOption(String),
    #[error("no row `{0}`")]
    UnknownRow(String),
    #[error("`{0}` is used already")]
    Taken(String),
    #[error("a name has 1 to {MAX_LABEL} characters")]
    Label,
    #[error("an id has 1 to {MAX_ID} letters, digits, `-` or `_`")]
    Id,
    #[error("a new row's id is the key of its batch, `-` and a number")]
    RowId,
    #[error("the first field names each row: it is text, always filled and never removed")]
    NameField,
    #[error("`{field}` takes {wants}")]
    WrongKind { field: String, wants: &'static str },
    #[error("`{field}` cannot go below {min}")]
    BelowMinimum { field: String, min: Decimal },
    #[error("only a list of options can group a board")]
    BoardField,
    #[error("at most {max} {what}")]
    TooMany { what: &'static str, max: usize },
    #[error("it changed since you opened it")]
    Stale,
    #[error("it has no `{0}` to find its row by")]
    NoKey(String),
    #[error("a section with rows cannot be removed")]
    NotEmpty,
    #[error("`{0}` is linked from other rows or sections")]
    Linked(String),
    #[error("too much at once: at most {0} bytes")]
    TooBig(usize),
    #[error("there is no table to read in that file")]
    NoTable,
}

type Result<T> = std::result::Result<T, SectionError>;

/// An exact number with up to four decimals, written as text (`"1.25"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Decimal(i64);

const DECIMAL_ONE: i64 = 10_000;

impl Decimal {
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }
}

impl From<i32> for Decimal {
    fn from(whole: i32) -> Self {
        Self(i64::from(whole) * DECIMAL_ONE)
    }
}

impl FromStr for Decimal {
    type Err = &'static str;

    fn from_str(text: &str) -> std::result::Result<Self, Self::Err> {
        const BAD: &str = "a number has digits and up to four decimals";
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
        let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !plain(whole) || !plain(part) || part.len() > 4 {
            return Err(BAD);
        }
        let whole: i64 = whole.parse().map_err(|_| BAD)?;
        let part: i64 = format!("{part:0<4}").parse().map_err(|_| BAD)?;
        let value = whole
            .checked_mul(DECIMAL_ONE)
            .and_then(|w| w.checked_add(part))
            .ok_or(BAD)?;
        Ok(Self(if negative { -value } else { value }))
    }
}

impl TryFrom<String> for Decimal {
    type Error = &'static str;

    fn try_from(text: String) -> std::result::Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Decimal> for String {
    fn from(value: Decimal) -> Self {
        value.to_string()
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let one = DECIMAL_ONE.unsigned_abs();
        let (whole, part) = (self.0.unsigned_abs() / one, self.0.unsigned_abs() % one);
        let sign = if self.0 < 0 { "-" } else { "" };
        if part == 0 {
            return write!(f, "{sign}{whole}");
        }
        let part = format!("{part:04}");
        write!(f, "{sign}{whole}.{}", part.trim_end_matches('0'))
    }
}

const DAY: &[time::format_description::BorrowedFormatItem<'_>] =
    time::macros::format_description!("[year]-[month]-[day]");

/// A calendar day, `YYYY-MM-DD`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Day(String);

impl TryFrom<String> for Day {
    type Error = &'static str;

    fn try_from(text: String) -> std::result::Result<Self, Self::Error> {
        time::Date::parse(&text, DAY).map_err(|_| "a date is YYYY-MM-DD")?;
        Ok(Self(text))
    }
}

impl Day {
    pub fn date(&self) -> Option<time::Date> {
        time::Date::parse(&self.0, DAY).ok()
    }
}

impl From<time::Date> for Day {
    fn from(date: time::Date) -> Self {
        let (year, month) = (date.year(), u8::from(date.month()));
        Self(format!("{year:04}-{month:02}-{:02}", date.day()))
    }
}

impl From<Day> for String {
    fn from(day: Day) -> Self {
        day.0
    }
}

/// An ISO 4217 code, `USD`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Currency(String);

impl TryFrom<String> for Currency {
    type Error = &'static str;

    fn try_from(code: String) -> std::result::Result<Self, Self::Error> {
        if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
            Ok(Self(code))
        } else {
            Err("a currency is three capital letters")
        }
    }
}

impl Currency {
    /// Decimals of its minor unit (ISO 4217).
    pub fn decimals(&self) -> u32 {
        match self.0.as_str() {
            "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF"
            | "UGX" | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
            "CLF" | "UYW" => 4,
            "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
            _ => 2,
        }
    }
}

impl From<Currency> for String {
    fn from(currency: Currency) -> Self {
        currency.0
    }
}

/// What an option means. A front-end's theme gives it a colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Neutral,
    Good,
    Waiting,
    Bad,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub tone: Tone,
    /// Not offered any more. Rows that have it still show it.
    #[serde(default)]
    pub removed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Number {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<Decimal>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        total: bool,
    },
    Money {
        currency: Currency,
        /// Whether the sum of all rows means something: of sales it does, of prices it does not.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        total: bool,
    },
    Date,
    Choice {
        options: Vec<ChoiceOption>,
    },
    /// A row of another section.
    Link {
        section: String,
    },
    /// Up to [`MAX_FILES`] files of the project, in order.
    File,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: FieldKind,
    /// Not shown any more. Its values stay in the rows.
    #[serde(default)]
    pub removed: bool,
    /// Other names a list from elsewhere may give its column.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum ViewKind {
    #[default]
    List,
    Board {
        by: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// Unique across projects, so the host makes it; a template's own id is never stored.
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub view: ViewKind,
    pub fields: Vec<Field>,
    #[serde(default)]
    pub rev: u64,
    /// Out of sight with its rows, until it is brought back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Text(String),
    Number(Decimal),
    /// Minor units (cents) of the field's currency.
    Money(i64),
    Date(Day),
    Choice(String),
    Link(String),
    File(Files),
}

/// The files of one field, by their paths in the project, in order: never none, none twice.
/// One is kept as a text, as it was before a field held several, so an older ARK reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Paths", into = "Paths")]
pub struct Files(pub Vec<String>);

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Paths {
    One(String),
    Several(Vec<String>),
}

impl From<Paths> for Files {
    fn from(paths: Paths) -> Self {
        match paths {
            Paths::One(path) => Self(vec![path]),
            Paths::Several(paths) => Self(paths),
        }
    }
}

impl From<Files> for Paths {
    fn from(Files(mut paths): Files) -> Self {
        match paths.len() {
            1 => Self::One(paths.remove(0)),
            _ => Self::Several(paths),
        }
    }
}

impl Files {
    /// One path a line: how a list is written and read as text.
    pub fn from_lines(text: &str) -> Self {
        let lines = text.lines().filter(|line| !line.is_empty());
        Self(lines.map(str::to_string).collect())
    }

    fn check(&self) -> bool {
        let mut seen = BTreeSet::new();
        (1..=MAX_FILES).contains(&self.0.len())
            && self
                .0
                .iter()
                .all(|path| is_inside(path) && seen.insert(path))
    }
}

/// Values to write, by field. `None` clears one.
pub type Values = BTreeMap<String, Option<Value>>;

/// The write that left a row as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wrote {
    pub batch: String,
    /// The plugin that wrote it. Its text is not the person's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub section: String,
    /// The order rows were added in. It never changes, so a page of rows has a stable end.
    pub seq: u64,
    pub values: BTreeMap<String, Value>,
    pub rev: u64,
    /// Who wrote it last: `user`, `chat`, or an agent's name.
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrote: Option<Wrote>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    AddField { field: Field },
    RemoveField { id: String },
    RestoreField { id: String },
    RenameField { id: String, label: String },
    AddOption { field: String, option: ChoiceOption },
    SetTotal { id: String, total: bool },
    SetView { view: ViewKind },
    SetTitle { title: String },
}

/// The section after `changes`, or why it cannot be. The section given is not touched.
pub fn apply(section: &Section, changes: &[Change]) -> Result<Section> {
    let mut next = section.clone();
    for change in changes {
        match change.clone() {
            Change::AddField { field } => next.fields.push(field),
            Change::RemoveField { id } => {
                next.field_mut(&id)?.removed = true;
                if next.view == (ViewKind::Board { by: id }) {
                    next.view = ViewKind::List;
                }
            }
            Change::RestoreField { id } => next.field_mut(&id)?.removed = false,
            Change::RenameField { id, label } => next.field_mut(&id)?.label = label,
            Change::AddOption { field, option } => match &mut next.field_mut(&field)?.kind {
                FieldKind::Choice { options } => options.push(option),
                _ => return Err(SectionError::UnknownOption(option.id)),
            },
            Change::SetTotal { id, total: on } => {
                let field = next.field_mut(&id)?;
                match &mut field.kind {
                    FieldKind::Number { total, .. } | FieldKind::Money { total, .. } => *total = on,
                    _ => {
                        return Err(SectionError::WrongKind {
                            field: field.label.clone(),
                            wants: "no total: only a number or an amount has one",
                        })
                    }
                }
            }
            Change::SetView { view } => next.view = view,
            Change::SetTitle { title } => next.title = title,
        }
    }
    next.rev += 1;
    next.check()?;
    Ok(next)
}

/// `current` with the shape it had in `past`. A field or option added since is removed, not
/// dropped: rows may hold its values.
pub fn revert(current: &Section, past: &Section) -> Section {
    let mut next = past.clone();
    next.rev = current.rev + 1;
    for field in &current.fields {
        match next.fields.iter_mut().find(|f| f.id == field.id) {
            None => next.fields.push(Field {
                removed: true,
                ..field.clone()
            }),
            Some(kept) => {
                if let (FieldKind::Choice { options }, FieldKind::Choice { options: now }) =
                    (&mut kept.kind, &field.kind)
                {
                    for option in now {
                        if !options.iter().any(|o| o.id == option.id) {
                            options.push(ChoiceOption {
                                removed: true,
                                ..option.clone()
                            });
                        }
                    }
                }
            }
        }
    }
    next
}

pub fn check_id(id: &str) -> Result<()> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if id.is_empty() || id.len() > MAX_ID || !id.bytes().all(plain) {
        return Err(SectionError::Id);
    }
    Ok(())
}

pub(crate) fn check_label(label: &str) -> Result<()> {
    if label.trim().is_empty() || label.chars().count() > MAX_LABEL {
        return Err(SectionError::Label);
    }
    Ok(())
}

/// Whether `path` stays in the folder it starts from. It may name no file: one can go later.
fn is_inside(path: &str) -> bool {
    let plain = |part: &str| !["", ".", ".."].contains(&part);
    path.chars().count() <= MAX_TEXT
        && !path.contains(['\\', '\0', ':', '\n', '\r'])
        && path.split('/').all(plain)
}

/// Whether two names read the same to a person.
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Ids are unique among all; names are unique among those shown.
fn check_names<'a>(items: impl Iterator<Item = (&'a str, &'a str, bool)>) -> Result<()> {
    let (mut ids, mut labels) = (BTreeSet::new(), BTreeSet::new());
    for (id, label, removed) in items {
        check_id(id)?;
        check_label(label)?;
        if !ids.insert(id) || (!removed && !labels.insert(label.trim().to_lowercase())) {
            return Err(SectionError::Taken(label.to_string()));
        }
    }
    Ok(())
}

impl Section {
    pub fn field(&self, id: &str) -> Result<&Field> {
        self.fields
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| SectionError::UnknownField(id.to_string()))
    }

    /// A field shown now, by its name or id.
    pub fn named(&self, name: &str) -> Result<&Field> {
        self.shown()
            .find(|f| f.id == name || same_name(&f.label, name))
            .ok_or_else(|| SectionError::UnknownField(name.to_string()))
    }

    pub fn shown(&self) -> impl Iterator<Item = &Field> {
        self.fields.iter().filter(|f| !f.removed)
    }

    fn field_mut(&mut self, id: &str) -> Result<&mut Field> {
        self.fields
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or_else(|| SectionError::UnknownField(id.to_string()))
    }

    pub fn check(&self) -> Result<()> {
        check_id(&self.id)?;
        check_label(&self.title)?;
        if !self.icon.is_empty() {
            check_id(&self.icon)?;
        }
        let shown = self.shown().count();
        for (count, max) in [(shown, MAX_FIELDS), (self.fields.len(), MAX_FIELDS_KEPT)] {
            if count > max {
                return Err(SectionError::TooMany {
                    what: "fields",
                    max,
                });
            }
        }
        if !matches!(self.fields.first(), Some(f) if !f.removed && f.kind == FieldKind::Text) {
            return Err(SectionError::NameField);
        }
        check_names(
            self.fields
                .iter()
                .map(|f| (f.id.as_str(), f.label.as_str(), f.removed)),
        )?;
        for field in &self.fields {
            if field.also.len() > MAX_ALSO {
                return Err(SectionError::TooMany {
                    what: "names of a column",
                    max: MAX_ALSO,
                });
            }
            field.also.iter().try_for_each(|name| check_label(name))?;
            match &field.kind {
                FieldKind::Choice { options } => {
                    if options.len() > MAX_OPTIONS {
                        return Err(SectionError::TooMany {
                            what: "options",
                            max: MAX_OPTIONS,
                        });
                    }
                    check_names(
                        options
                            .iter()
                            .map(|o| (o.id.as_str(), o.label.as_str(), o.removed)),
                    )?;
                }
                FieldKind::Link { section } => check_id(section)?,
                FieldKind::Text
                | FieldKind::Number { .. }
                | FieldKind::Money { .. }
                | FieldKind::Date
                | FieldKind::File => {}
            }
        }
        if let ViewKind::Board { by } = &self.view {
            let field = self.field(by)?;
            if field.removed || !matches!(field.kind, FieldKind::Choice { .. }) {
                return Err(SectionError::BoardField);
            }
        }
        Ok(())
    }

    /// What a row is called: its first field.
    pub fn name_of(&self, row: &Row) -> String {
        let value = self.fields.first().and_then(|f| row.values.get(&f.id));
        match value {
            Some(Value::Text(name)) => name.clone(),
            _ => String::new(),
        }
    }

    /// The sum over `rows` of each field shown that has a total. One too big to be exact is left
    /// out.
    pub fn totals<'a>(&self, rows: impl Iterator<Item = &'a Row>) -> BTreeMap<String, Value> {
        let mut sums: BTreeMap<&str, Option<Value>> = BTreeMap::new();
        for field in self.shown() {
            match field.kind {
                FieldKind::Money { total: true, .. } => {
                    sums.insert(&field.id, Some(Value::Money(0)))
                }
                FieldKind::Number { total: true, .. } => {
                    sums.insert(&field.id, Some(Value::Number(Decimal::default())))
                }
                _ => None,
            };
        }
        for row in rows {
            for (id, sum) in &mut sums {
                let Some(value) = row.values.get(*id) else {
                    continue;
                };
                *sum = match (sum.take(), value) {
                    (Some(Value::Money(sum)), Value::Money(value)) => sum
                        .checked_add(*value)
                        .filter(|sum| (-MAX_MONEY..=MAX_MONEY).contains(sum))
                        .map(Value::Money),
                    (Some(Value::Number(sum)), Value::Number(value)) => {
                        sum.checked_add(*value).map(Value::Number)
                    }
                    _ => None,
                };
            }
        }
        let known = |(id, sum): (&str, Option<Value>)| Some((id.to_string(), sum?));
        sums.into_iter().filter_map(known).collect()
    }

    /// How many `rows` have each option, by field and option.
    pub fn counts<'a>(
        &self,
        rows: impl Iterator<Item = &'a Row>,
    ) -> BTreeMap<String, BTreeMap<String, usize>> {
        let choices = |f: &&Field| matches!(f.kind, FieldKind::Choice { .. });
        let mut counts: BTreeMap<String, BTreeMap<String, usize>> = self
            .shown()
            .filter(choices)
            .map(|f| (f.id.clone(), BTreeMap::new()))
            .collect();
        for row in rows {
            for (id, counts) in &mut counts {
                if let Some(Value::Choice(option)) = row.values.get(id) {
                    *counts.entry(option.clone()).or_default() += 1;
                }
            }
        }
        counts
    }

    /// Whether something a row shows is `wanted`. A link shows its row's id.
    pub fn has(&self, row: &Row, wanted: impl Fn(&str) -> bool) -> bool {
        self.shown()
            .any(|f| row.values.get(&f.id).is_some_and(|v| wanted(&f.show(v))))
    }

    /// Writes `values` into `row`, all or none. Fields not named keep what they have.
    pub fn write(&self, row: &mut Row, values: Values) -> Result<()> {
        let mut next = row.values.clone();
        for (id, value) in values {
            let field = self.field(&id)?;
            if field.removed {
                return Err(SectionError::UnknownField(id));
            }
            match value {
                Some(value) => {
                    field.check(&value)?;
                    next.insert(id, value);
                }
                None => {
                    next.remove(&id);
                }
            }
        }
        let name = self.fields.first().and_then(|f| next.get(&f.id));
        if !matches!(name, Some(Value::Text(text)) if !text.trim().is_empty()) {
            return Err(SectionError::NameField);
        }
        row.values = next;
        Ok(())
    }

    /// Adds `by` to a number of `row`; an empty one counts from zero.
    pub fn increase(&self, row: &mut Row, field: &str, by: Decimal) -> Result<()> {
        let now = match row.values.get(field) {
            Some(Value::Number(now)) => *now,
            _ => Decimal::default(),
        };
        let sum = now.checked_add(by).ok_or(SectionError::WrongKind {
            field: field.to_string(),
            wants: "a smaller number",
        })?;
        self.write(
            row,
            Values::from([(field.to_string(), Some(Value::Number(sum)))]),
        )
    }
}

impl Field {
    /// The value `text` means in this field: an option by its name, an amount in whole units.
    pub fn read(&self, text: &str) -> Result<Value> {
        let text = text.trim();
        let wrong = |wants| SectionError::WrongKind {
            field: self.label.clone(),
            wants,
        };
        Ok(match &self.kind {
            FieldKind::Text => Value::Text(text.to_string()),
            FieldKind::Number { .. } => {
                Value::Number(text.parse().map_err(|_| wrong("a number, like 12.5"))?)
            }
            FieldKind::Money { currency, .. } => {
                let bad = || wrong("an amount, like 12.50");
                let amount: Decimal = text.parse().map_err(|_| bad())?;
                let unit = DECIMAL_ONE / 10_i64.pow(currency.decimals());
                if amount.0 % unit != 0 {
                    return Err(bad());
                }
                Value::Money(amount.0 / unit)
            }
            FieldKind::Date => Value::Date(
                Day::try_from(text.to_string()).map_err(|_| wrong("a date, YYYY-MM-DD"))?,
            ),
            FieldKind::Choice { options } => Value::Choice(
                options
                    .iter()
                    .find(|o| !o.removed && (o.id == text || same_name(&o.label, text)))
                    .map(|o| o.id.clone())
                    .ok_or_else(|| SectionError::UnknownOption(text.to_string()))?,
            ),
            FieldKind::Link { .. } => Value::Link(text.to_string()),
            FieldKind::File => Value::File(Files::from_lines(text)),
        })
    }

    /// How two values of this field sort. `names` has the rows links point to.
    pub fn order(&self, a: &Value, b: &Value, names: &BTreeMap<String, String>) -> Ordering {
        let place = |id: &str| match &self.kind {
            FieldKind::Choice { options } => options.iter().position(|o| o.id == id),
            _ => None,
        };
        let name = |id: &str| names.get(id).map(|name| name.to_lowercase());
        match (a, b) {
            (Value::Text(a), Value::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Value::File(a), Value::File(b)) => {
                a.0.join("\n")
                    .to_lowercase()
                    .cmp(&b.0.join("\n").to_lowercase())
            }
            (Value::Number(a), Value::Number(b)) => a.cmp(b),
            (Value::Money(a), Value::Money(b)) => a.cmp(b),
            (Value::Date(a), Value::Date(b)) => a.0.cmp(&b.0),
            (Value::Choice(a), Value::Choice(b)) => place(a).cmp(&place(b)),
            (Value::Link(a), Value::Link(b)) => name(a).cmp(&name(b)),
            _ => Ordering::Equal,
        }
    }

    /// `value` as [`read`](Self::read) takes it.
    pub fn show(&self, value: &Value) -> String {
        match (&self.kind, value) {
            (FieldKind::Money { currency, .. }, Value::Money(minor)) => {
                let digits = currency.decimals() as usize;
                let one = 10_u64.pow(currency.decimals());
                let sign = if *minor < 0 { "-" } else { "" };
                let (whole, part) = (minor.unsigned_abs() / one, minor.unsigned_abs() % one);
                match digits {
                    0 => format!("{sign}{whole}"),
                    _ => format!("{sign}{whole}.{part:0digits$}"),
                }
            }
            (FieldKind::Choice { options }, Value::Choice(id)) => options
                .iter()
                .find(|o| o.id == *id)
                .map_or_else(|| id.clone(), |o| o.label.clone()),
            (_, Value::Number(number)) => number.to_string(),
            (_, Value::Money(minor)) => minor.to_string(),
            (_, Value::Date(day)) => day.0.clone(),
            (_, Value::Text(text) | Value::Choice(text) | Value::Link(text)) => text.clone(),
            (_, Value::File(files)) => files.0.join("\n"),
        }
    }

    pub(crate) fn check(&self, value: &Value) -> Result<()> {
        let wrong = |wants| {
            Err(SectionError::WrongKind {
                field: self.label.clone(),
                wants,
            })
        };
        match (&self.kind, value) {
            (FieldKind::Text, Value::Text(text)) if text.chars().count() <= MAX_TEXT => Ok(()),
            (FieldKind::Text, _) => wrong("text of up to 4000 characters"),
            (FieldKind::Number { min, .. }, Value::Number(number)) => match min {
                Some(min) if number < min => Err(SectionError::BelowMinimum {
                    field: self.label.clone(),
                    min: *min,
                }),
                _ => Ok(()),
            },
            (FieldKind::Number { .. }, _) => wrong("a number"),
            (FieldKind::Money { .. }, Value::Money(n)) if (-MAX_MONEY..=MAX_MONEY).contains(n) => {
                Ok(())
            }
            (FieldKind::Money { .. }, _) => wrong("an amount"),
            (FieldKind::Date, Value::Date(_)) => Ok(()),
            (FieldKind::Date, _) => wrong("a date"),
            (FieldKind::Choice { options }, Value::Choice(id)) => {
                match options.iter().any(|o| o.id == *id && !o.removed) {
                    true => Ok(()),
                    false => Err(SectionError::UnknownOption(id.clone())),
                }
            }
            (FieldKind::Choice { .. }, _) => wrong("one of its options"),
            (FieldKind::Link { .. }, Value::Link(id)) => check_id(id),
            (FieldKind::Link { .. }, _) => wrong("a row of its section"),
            (FieldKind::File, Value::File(files)) if files.check() => Ok(()),
            (FieldKind::File, _) => wrong("up to 10 files of the project, each once"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scenes() -> Section {
        serde_json::from_value(json!({
            "id": "scenes", "title": "Scenes", "fields": [
                { "id": "name", "label": "Name", "kind": "text" },
                { "id": "state", "label": "State", "kind": "choice", "options": [
                    { "id": "draft", "label": "Draft", "tone": "waiting" },
                    { "id": "final", "label": "Final", "tone": "good" }] },
                { "id": "pages", "label": "Pages", "kind": "number", "min": "0" },
                { "id": "fee", "label": "Fee", "kind": "money", "currency": "USD" }]
        }))
        .unwrap()
    }

    #[test]
    fn a_file_is_named_by_its_path_in_the_project() {
        let field = Field {
            id: "f".into(),
            label: "Draft".into(),
            kind: FieldKind::File,
            removed: false,
            also: Vec::new(),
        };
        let takes = |path: &str| field.check(&field.read(path).unwrap()).is_ok();
        assert!(takes("drafts/Chapter 1.docx"));
        for path in [
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "C:\\x",
            "~\0",
            "",
        ] {
            assert!(!takes(path), "{path}");
        }
        let held = |paths: &[&str]| {
            let value = Value::File(Files(paths.iter().map(|p| p.to_string()).collect()));
            field.check(&value).is_ok()
        };
        let many: Vec<String> = (0..11).map(|n| format!("p/{n}.jpg")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(held(&many[..10]));
        for paths in [&many[..], &[], &["a.jpg", "a.jpg"], &["a.jpg", "b\nc.jpg"]] {
            assert!(!held(paths), "{paths:?}");
        }
    }

    #[test]
    fn one_file_is_kept_as_before_and_several_are_one_path_a_line() {
        let field = Field {
            id: "f".into(),
            label: "Photos".into(),
            kind: FieldKind::File,
            removed: false,
            also: Vec::new(),
        };
        for (text, stored) in [
            ("a.jpg", json!({ "file": "a.jpg" })),
            ("b.jpg\na.jpg", json!({ "file": ["b.jpg", "a.jpg"] })),
        ] {
            let value = field.read(text).unwrap();
            assert_eq!(serde_json::to_value(&value).unwrap(), stored);
            assert_eq!(serde_json::from_value::<Value>(stored).unwrap(), value);
            assert_eq!(field.show(&value), text);
        }
        assert_eq!(
            field.read("b.jpg\r\na.jpg\n").unwrap(),
            field.read("b.jpg\na.jpg").unwrap()
        );
    }

    fn row(section: &Section) -> Row {
        let mut row = Row {
            id: "r1".into(),
            section: section.id.clone(),
            seq: 1,
            values: BTreeMap::new(),
            rev: 1,
            by: "user".into(),
            wrote: None,
        };
        let name = Value::Text("Opening".into());
        section
            .write(&mut row, Values::from([("name".into(), Some(name))]))
            .unwrap();
        row
    }

    fn field(id: &str, label: &str) -> Field {
        Field {
            id: id.into(),
            label: label.into(),
            kind: FieldKind::Text,
            removed: false,
            also: Vec::new(),
        }
    }

    #[test]
    fn a_change_leaves_the_section_it_started_from_alone() {
        let before = scenes();
        let after = apply(
            &before,
            &[Change::AddField {
                field: field("place", "Place"),
            }],
        )
        .unwrap();
        assert_eq!(before, scenes());
        assert_eq!((after.fields.len(), after.rev), (5, 1));
    }

    #[test]
    fn a_shape_that_cannot_work_is_refused() {
        let cases = [
            (
                Change::RemoveField { id: "name".into() },
                SectionError::NameField,
            ),
            (
                Change::AddField {
                    field: field("other", " STATE "),
                },
                SectionError::Taken(" STATE ".into()),
            ),
            (
                Change::AddField {
                    field: field("a b", "Place"),
                },
                SectionError::Id,
            ),
            (
                Change::SetView {
                    view: ViewKind::Board { by: "pages".into() },
                },
                SectionError::BoardField,
            ),
            (
                Change::RenameField {
                    id: "gone".into(),
                    label: "X".into(),
                },
                SectionError::UnknownField("gone".into()),
            ),
        ];
        for (change, why) in cases {
            assert_eq!(apply(&scenes(), std::slice::from_ref(&change)), Err(why));
        }
    }

    #[test]
    fn removing_the_field_a_board_groups_by_shows_a_list() {
        let board = apply(
            &scenes(),
            &[Change::SetView {
                view: ViewKind::Board { by: "state".into() },
            }],
        )
        .unwrap();
        let after = apply(&board, &[Change::RemoveField { id: "state".into() }]).unwrap();
        assert_eq!(after.view, ViewKind::List);
    }

    #[test]
    fn going_back_keeps_what_rows_may_hold() {
        let before = scenes();
        let option = ChoiceOption {
            id: "cut".into(),
            label: "Cut".into(),
            tone: Tone::Bad,
            removed: false,
        };
        let after = apply(
            &before,
            &[
                Change::AddField {
                    field: field("place", "Place"),
                },
                Change::AddOption {
                    field: "state".into(),
                    option,
                },
                Change::RemoveField { id: "fee".into() },
            ],
        )
        .unwrap();
        let back = revert(&after, &before);
        back.check().unwrap();
        assert!(back.field("place").unwrap().removed && !back.field("fee").unwrap().removed);
        let FieldKind::Choice { options } = &back.field("state").unwrap().kind else {
            panic!("state is a choice");
        };
        assert!(options.iter().any(|o| o.id == "cut" && o.removed));
        assert_eq!(back.rev, 2);
    }

    #[test]
    fn a_bad_value_changes_nothing_in_the_row() {
        let section = scenes();
        let mut row = row(&section);
        let before = row.clone();
        for (id, value) in [
            ("pages", Some(Value::Text("ten".into()))),
            ("pages", Some(Value::Number("-1".parse().unwrap()))),
            ("state", Some(Value::Choice("lost".into()))),
            ("fee", Some(Value::Money(MAX_MONEY + 1))),
            ("name", None),
            ("gone", None),
        ] {
            let values = Values::from([
                ("name".into(), Some(Value::Text("Changed".into()))),
                (id.into(), value),
            ]);
            assert!(section.write(&mut row, values).is_err(), "{id}");
            assert_eq!(row, before);
        }
    }

    #[test]
    fn a_number_stops_at_its_minimum_and_adds_exactly() {
        let section = scenes();
        let mut row = row(&section);
        for _ in 0..10 {
            section
                .increase(&mut row, "pages", "0.1".parse().unwrap())
                .unwrap();
        }
        assert_eq!(row.values["pages"], Value::Number(1.into()));
        assert!(matches!(
            section.increase(&mut row, "pages", "-1.0001".parse().unwrap()),
            Err(SectionError::BelowMinimum { .. })
        ));
        assert_eq!(row.values["pages"], Value::Number(1.into()));
    }

    #[test]
    fn plain_words_become_typed_values_and_back() {
        let section = scenes();
        let fee = section.named(" fee ").unwrap();
        assert_eq!(fee.read("10.5").unwrap(), Value::Money(1050));
        assert_eq!(fee.show(&Value::Money(-5)), "-0.05");
        assert!(fee.read("10.505").is_err() && fee.read("10,50").is_err());
        let state = section.named("State").unwrap();
        assert_eq!(state.read("final").unwrap(), Value::Choice("final".into()));
        assert!(state.read("lost").is_err());
        let yen = Field {
            kind: FieldKind::Money {
                currency: Currency("JPY".into()),
                total: false,
            },
            ..fee.clone()
        };
        assert_eq!(yen.read("300").unwrap(), Value::Money(300));
        assert_eq!(yen.show(&Value::Money(300)), "300");
    }

    #[test]
    fn values_read_back_as_written_and_bad_ones_do_not_parse() {
        for text in ["0", "-0.5", "1.25", "120", "-3.0001"] {
            assert_eq!(text.parse::<Decimal>().unwrap().to_string(), text);
        }
        for text in [
            "",
            "-",
            "1.",
            ".5",
            "1e3",
            "1.00001",
            "+1",
            "99999999999999999999",
        ] {
            assert!(text.parse::<Decimal>().is_err(), "{text}");
        }
        for bad in [
            json!({ "date": "2026-02-30" }),
            json!({ "number": 1.5 }),
            json!({ "money": 1.5 }),
            json!({ "photo": "x" }),
        ] {
            assert!(serde_json::from_value::<Value>(bad).is_err());
        }
        assert!(serde_json::from_value::<Currency>(json!("usd")).is_err());
    }
}
