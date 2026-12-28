//! The rows of a section put together by one field, as a chart shows them. A group says which rows
//! are in it as a [`Part`], and a search takes one back.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, Month};

use crate::section::{Day, FieldKind, Row, Section, SectionError, Value};

/// Dates past this many go by a longer step.
pub const MAX_DATES: usize = 60;
/// Options or linked rows with a group of their own. The rest are one.
pub const MAX_PARTS: usize = 12;

/// Some rows of a section, by what they have in one field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Both days are in it.
    Dates { from: Day, to: Day },
    /// This option or linked row.
    Is(String),
    /// An option or a linked row that is not one of these.
    Other(Vec<String>),
    /// Nothing there.
    None,
}

impl Part {
    pub fn has(&self, value: Option<&Value>) -> bool {
        match (self, value) {
            (Self::Dates { from, to }, Some(Value::Date(day))) => from <= day && day <= to,
            (Self::Is(id), Some(Value::Choice(has) | Value::Link(has))) => has == id,
            (Self::Other(ids), Some(Value::Choice(has) | Value::Link(has))) => !ids.contains(has),
            (Self::None, None) => true,
            _ => false,
        }
    }
}

/// A part of one field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Within {
    pub field: String,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Day,
    Month,
    Year,
}

/// How to put rows together: by a field, for dates in steps of at least `step`, with the sum of
/// `of`.
#[derive(Clone, Debug, Deserialize)]
pub struct Grouping {
    pub field: String,
    #[serde(default)]
    pub step: Option<Step>,
    #[serde(default)]
    pub of: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Group {
    pub part: Part,
    pub count: usize,
    /// The sum asked for. None when it is too big to be exact, as the total of a section.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<Value>,
}

/// Every row is in one group. Dates go in order, with the empty ones between; the others from the
/// largest. The rows with nothing there are last.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Groups {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<Step>,
    pub groups: Vec<Group>,
    /// Of all the rows, from the same reading as the groups.
    pub count: usize,
    pub totals: BTreeMap<String, Value>,
    /// The names of the linked rows, by id.
    pub names: BTreeMap<String, String>,
}

impl Step {
    fn start(self, date: Date) -> Date {
        let first = |month, date: Date| Date::from_calendar_date(date.year(), month, 1);
        match self {
            Self::Day => date,
            Self::Month => first(date.month(), date).unwrap_or(date),
            Self::Year => first(Month::January, date).unwrap_or(date),
        }
    }

    fn end(self, date: Date) -> Date {
        let last = |month: Month, date: Date| {
            Date::from_calendar_date(date.year(), month, month.length(date.year()))
        };
        match self {
            Self::Day => date,
            Self::Month => last(date.month(), date).unwrap_or(date),
            Self::Year => last(Month::December, date).unwrap_or(date),
        }
    }

    /// How many there are from one date to another.
    fn between(self, from: Date, to: Date) -> usize {
        let months = |date: Date| date.year() * 12 + i32::from(u8::from(date.month()));
        let steps = match self {
            Self::Day => to.to_julian_day() - from.to_julian_day(),
            Self::Month => months(to) - months(from),
            Self::Year => to.year() - from.year(),
        };
        usize::try_from(steps).unwrap_or(0) + 1
    }
}

type Parts<'a> = Vec<(Part, Vec<&'a Row>)>;

impl Section {
    pub fn groups(&self, rows: &[Row], how: &Grouping) -> Result<Groups, SectionError> {
        let shown = |id: &str| {
            let field = self.shown().find(|field| field.id == id);
            field.ok_or_else(|| SectionError::UnknownField(id.to_string()))
        };
        let field = shown(&how.field)?;
        let of = how.of.as_deref().map(shown).transpose()?;
        if of.is_some_and(|of| {
            !matches!(
                of.kind,
                FieldKind::Money { total: true, .. } | FieldKind::Number { total: true, .. }
            )
        }) {
            return Err(SectionError::NoTotal);
        }
        let group = |(part, rows): (Part, Vec<&Row>)| Group {
            part,
            count: rows.len(),
            total: of.and_then(|of| self.totals(rows.into_iter()).remove(&of.id)),
        };
        let (with, without): (Vec<&Row>, Vec<&Row>) = rows
            .iter()
            .partition(|row| row.values.contains_key(&field.id));
        let (step, mut groups) = match field.kind {
            FieldKind::Date => {
                let (step, parts) = by_date(&with, &field.id, how.step);
                (step, parts.into_iter().map(group).collect::<Vec<_>>())
            }
            FieldKind::Choice { .. } | FieldKind::Link { .. } => {
                let parts = by_id(&with, &field.id);
                let mut found: Vec<_> = parts
                    .into_iter()
                    .map(|(id, rows)| (id, group((Part::Is(String::new()), rows.clone())), rows))
                    .collect();
                let none = BTreeMap::new();
                // One order for all of them: by the sums when each has one.
                match of.filter(|_| found.iter().all(|(_, group, _)| group.total.is_some())) {
                    Some(of) => found.sort_by(|(_, a, _), (_, b, _)| match (&a.total, &b.total) {
                        (Some(a), Some(b)) => of.order(b, a, &none),
                        _ => std::cmp::Ordering::Equal,
                    }),
                    None => found.sort_by_key(|(_, group, _)| std::cmp::Reverse(group.count)),
                }
                let rest = found.split_off(found.len().min(MAX_PARTS));
                let ids = found.iter().map(|(id, ..)| id.to_string()).collect();
                let mut groups: Vec<_> = found
                    .into_iter()
                    .map(|(id, group, _)| Group {
                        part: Part::Is(id.to_string()),
                        ..group
                    })
                    .collect();
                if !rest.is_empty() {
                    let rows = rest.into_iter().flat_map(|(.., rows)| rows).collect();
                    groups.push(group((Part::Other(ids), rows)));
                }
                (None, groups)
            }
            _ => return Err(SectionError::GroupField),
        };
        if !without.is_empty() {
            groups.push(group((Part::None, without)));
        }
        Ok(Groups {
            step,
            groups,
            count: rows.len(),
            totals: self.totals(rows.iter()),
            names: BTreeMap::new(),
        })
    }
}

fn by_id<'a>(rows: &[&'a Row], field: &str) -> BTreeMap<&'a str, Vec<&'a Row>> {
    let mut parts: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        if let Some(Value::Choice(id) | Value::Link(id)) = row.values.get(field) {
            parts.entry(id).or_default().push(row);
        }
    }
    parts
}

fn by_date<'a>(rows: &[&'a Row], field: &str, least: Option<Step>) -> (Option<Step>, Parts<'a>) {
    let dated: Vec<(Date, &Row)> = rows
        .iter()
        .filter_map(|row| match row.values.get(field) {
            Some(Value::Date(day)) => Some((day.date()?, *row)),
            _ => None,
        })
        .collect();
    let dates = || dated.iter().map(|(date, _)| *date);
    let (Some(from), Some(to)) = (dates().min(), dates().max()) else {
        return (None, Vec::new());
    };
    let fits = |step: &Step| step.between(from, to) <= MAX_DATES;
    let step = [Step::Day, Step::Month]
        .into_iter()
        .filter(|step| Some(*step) >= least)
        .find(fits)
        .unwrap_or(Step::Year);
    let mut parts: BTreeMap<Date, Vec<&Row>> = BTreeMap::new();
    // One date typed with a wrong year does not fill the chart with empty years.
    if fits(&step) {
        let mut at = Some(step.start(from));
        while let Some(start) = at.filter(|start| *start <= to) {
            parts.insert(start, Vec::new());
            at = step.end(start).next_day();
        }
    }
    for (date, row) in dated {
        parts.entry(step.start(date)).or_default().push(row);
    }
    let mut parts: Vec<_> = parts
        .into_iter()
        .map(|(start, rows)| (start, step.end(start), rows))
        .collect();
    while parts.len() > MAX_DATES {
        let (start, _, mut rows) = parts.remove(0);
        rows.append(&mut parts[0].2);
        parts[0] = (start, parts[0].1, rows);
    }
    let part = |(from, to, rows): (Date, Date, _)| {
        let (from, to) = (from.into(), to.into());
        (Part::Dates { from, to }, rows)
    };
    (Some(step), parts.into_iter().map(part).collect())
}
