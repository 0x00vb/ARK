//! A table someone brings from elsewhere, read as rows of a section. Every guess is in the
//! answer, so the person sees it before anything is written.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::section::{same_name, Day, Field, FieldKind, Row, Section, SectionError, Value, Values};

/// How a column writes what has more than one way to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// `1,234.50`
    DecimalPoint,
    /// `1.234,50`
    DecimalComma,
    /// `31/12/2026`
    DayFirst,
    /// `12/31/2026`
    MonthFirst,
}

/// What the person says about a column. `style: None` leaves it to the values.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pick {
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub style: Option<Style>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Column {
    pub head: String,
    /// `None`: the column is left out.
    pub field: Option<String>,
    pub style: Option<Style>,
    /// The values read well both ways, so the person should look.
    pub unsure: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Wrong {
    /// As a spreadsheet numbers them: the names are line 1.
    pub line: usize,
    pub why: SectionError,
}

#[derive(Clone, Debug, Serialize)]
pub struct Import {
    pub columns: Vec<Column>,
    pub rows: Vec<Values>,
    pub wrong: Vec<Wrong>,
}

/// Rows of the linked sections, by section and name in lower case. `None`: several share it.
pub type Names = BTreeMap<String, BTreeMap<String, Option<String>>>;

/// Reads `table`, whose first line has the names. With no `picks`, columns go to the fields
/// they are named after.
pub fn read(
    section: &Section,
    table: &[Vec<String>],
    picks: Option<&[Pick]>,
    names: &Names,
) -> Result<Import, SectionError> {
    let Some((heads, lines)) = table.split_first() else {
        return Err(SectionError::NameField);
    };
    // A cell past the last name is a column with no name, so it is seen to be left out.
    let width = table.iter().map(Vec::len).max().unwrap_or(0);
    let mut heads = heads.to_vec();
    heads.resize(width, String::new());
    let mut columns = Vec::new();
    let mut fields: Vec<Option<&Field>> = Vec::new();
    for (at, head) in heads.iter().enumerate() {
        let pick = picks.map(|picks| picks.get(at).cloned().unwrap_or_default());
        let field = match &pick {
            Some(pick) => pick
                .field
                .as_deref()
                .map(|id| section.named(id))
                .transpose()?,
            None => section.shown().find(|field| is_named(field, head)),
        };
        // Two columns cannot fill one field.
        let field = field.filter(|field| {
            let taken = |other: &Option<&Field>| other.is_some_and(|other| other.id == field.id);
            !fields.iter().any(taken)
        });
        let values = lines.iter().filter_map(|line| line.get(at));
        let (guess, unsure) = field.map_or((None, false), |field| style(field, values));
        let said = pick.and_then(|pick| pick.style);
        columns.push(Column {
            head: head.clone(),
            field: field.map(|field| field.id.clone()),
            style: said.or(guess),
            unsure: unsure && said.is_none(),
        });
        fields.push(field);
    }
    let mut import = Import {
        columns,
        rows: Vec::new(),
        wrong: Vec::new(),
    };
    for (at, line) in lines.iter().enumerate() {
        if line.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let cells = fields.iter().zip(&import.columns).zip(line);
        let values: Result<Values, SectionError> = cells
            .filter_map(|((field, column), cell)| Some(((*field)?, column.style, cell.trim())))
            .filter(|(_, _, cell)| !cell.is_empty())
            .map(|(field, style, cell)| {
                Ok((field.id.clone(), Some(value(field, style, cell, names)?)))
            })
            .collect();
        match values.and_then(|values| fits(section, values)) {
            Ok(values) => import.rows.push(values),
            Err(why) => import.wrong.push(Wrong { line: at + 2, why }),
        }
    }
    Ok(import)
}

/// `Fee`, or `Fee (USD)` as an export writes it.
fn is_named(field: &Field, head: &str) -> bool {
    let bare = head.rsplit_once(" (").map_or(head, |(name, _)| name);
    let money = matches!(field.kind, FieldKind::Money { .. });
    same_name(&field.label, head) || (money && same_name(&field.label, bare))
}

fn fits(section: &Section, values: Values) -> Result<Values, SectionError> {
    let mut row = Row {
        id: String::new(),
        section: section.id.clone(),
        seq: 0,
        values: BTreeMap::new(),
        rev: 0,
        by: String::new(),
        wrote: None,
    };
    section.write(&mut row, values.clone())?;
    Ok(values)
}

fn value(
    field: &Field,
    style: Option<Style>,
    cell: &str,
    names: &Names,
) -> Result<Value, SectionError> {
    let wrong = |wants| SectionError::WrongKind {
        field: field.label.clone(),
        wants,
    };
    match &field.kind {
        FieldKind::Number { .. } | FieldKind::Money { .. } => {
            let comma = style == Some(Style::DecimalComma);
            let plain = number(cell, comma).ok_or_else(|| wrong("a number"))?;
            field.read(&plain)
        }
        FieldKind::Date => date(cell, style != Some(Style::MonthFirst))
            .map(Value::Date)
            .ok_or_else(|| wrong("a date")),
        FieldKind::Link { section } => {
            let found = names.get(section).and_then(|n| n.get(&cell.to_lowercase()));
            match found {
                Some(Some(id)) => Ok(Value::Link(id.clone())),
                Some(None) => Err(wrong("a name that only one row has")),
                None => Err(SectionError::UnknownRow(cell.to_string())),
            }
        }
        FieldKind::Text | FieldKind::Choice { .. } | FieldKind::File => field.read(cell),
    }
}

/// `cell` with a point for decimals and nothing else. Groups have three digits, or a comma
/// read the wrong way would turn 1,50 into 150.
fn number(cell: &str, comma: bool) -> Option<String> {
    let bare = amount(cell);
    let (group, point) = if comma { ('.', ',') } else { (',', '.') };
    let (whole, part) = match bare.split_once(point) {
        Some((whole, part)) => (whole, Some(part)),
        None => (bare.as_str(), None),
    };
    let (sign, digits) = match whole.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", whole),
    };
    let mut groups = digits.split(group);
    let first = groups.next().filter(|first| !first.is_empty())?;
    let mut plain = format!("{sign}{first}");
    for next in groups {
        if next.len() != 3 || first.len() > 3 {
            return None;
        }
        plain.push_str(next);
    }
    if let Some(part) = part {
        plain.push('.');
        plain.push_str(part);
    }
    Some(plain)
}

/// Without the currency and the spaces around it: `$ 1.500` is `1.500`.
fn amount(cell: &str) -> String {
    let mark = |c: char| c.is_alphabetic() || "$\u{20ac}\u{a3}\u{a5}".contains(c);
    let bare = cell.trim_matches(|c: char| mark(c) || c.is_whitespace());
    let (sign, bare) = match bare.strip_prefix('-') {
        Some(rest) => (
            "-",
            rest.trim_start_matches(|c: char| mark(c) || c.is_whitespace()),
        ),
        None => ("", bare),
    };
    format!("{sign}{bare}")
}

/// The three numbers of a date and whether the year comes first.
fn parts(cell: &str) -> Option<([u16; 3], bool)> {
    let day = cell.split(['T', ' ']).next()?;
    let mut numbers = day.split(['/', '-', '.']);
    let first = numbers.next()?;
    let year_first = first.len() == 4;
    let read = |text: &str| text.parse::<u16>().ok();
    let all = [read(first)?, read(numbers.next()?)?, read(numbers.next()?)?];
    numbers.next().is_none().then_some((all, year_first))
}

fn date(cell: &str, day_first: bool) -> Option<Day> {
    let (year, month, day) = match (parts(cell)?, day_first) {
        (([year, month, day], true), _) => (year, month, day),
        (([day, month, year], false), true) => (year, month, day),
        (([month, day, year], false), false) => (year, month, day),
    };
    let year = match year {
        0..70 => year + 2000,
        70..100 => year + 1900,
        _ => year,
    };
    Day::try_from(format!("{year:04}-{month:02}-{day:02}")).ok()
}

/// How the values of a column are written, and whether they left it open.
fn style<'a>(field: &Field, values: impl Iterator<Item = &'a String>) -> (Option<Style>, bool) {
    // For and against the first of the two styles, and values that say nothing.
    let (mut first, mut second, mut open) = (0, 0, 0);
    // Values the style alone does not settle.
    let mut weak = 0;
    let mut short_year = false;
    let mut count = |says: Option<bool>| match says {
        Some(true) => first += 1,
        Some(false) => second += 1,
        None => open += 1,
    };
    let styles = match &field.kind {
        FieldKind::Number { .. } | FieldKind::Money { .. } => {
            let cents =
                matches!(&field.kind, FieldKind::Money { currency, .. } if currency.decimals() < 3);
            for value in values {
                let bare = amount(value.trim());
                if let Some(at) = bare.rfind([',', '.']) {
                    let point = bare[at..].starts_with('.');
                    let other = if point { ',' } else { '.' };
                    let same = bare.matches(if point { '.' } else { ',' }).count();
                    let three = bare.len() - at == 4;
                    count(match (bare.contains(other), same, three) {
                        (true, 1, _) | (false, 1, false) => Some(point),
                        // Several of one mark, or cents that would be three: they are groups.
                        (_, 2.., _) => Some(!point),
                        (false, _, true) if cents => {
                            weak += 1;
                            Some(!point)
                        }
                        _ => None,
                    });
                }
            }
            (Style::DecimalPoint, Style::DecimalComma)
        }
        FieldKind::Date => {
            for value in values {
                if let Some(([a, b, year], false)) = parts(value.trim()) {
                    short_year |= year < 100;
                    count(match (a > 12, b > 12) {
                        (true, false) => Some(true),
                        (false, true) => Some(false),
                        _ => None,
                    });
                }
            }
            (Style::DayFirst, Style::MonthFirst)
        }
        _ => return (None, false),
    };
    if first + second + open == 0 {
        return (None, false);
    }
    let style = if second > first { styles.1 } else { styles.0 };
    let split = first == second || (first > 0 && second > 0);
    let unsure = split || short_year || weak == first + second;
    (Some(style), unsure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn section() -> Section {
        serde_json::from_value(json!({ "id": "s", "title": "S", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "fee", "label": "Fee", "kind": "money", "currency": "USD" },
            { "id": "size", "label": "Size", "kind": "number" },
            { "id": "day", "label": "Day", "kind": "date" },
            { "id": "place", "label": "Place", "kind": "link", "section": "places" }] }))
        .unwrap()
    }

    fn table(lines: &[&[&str]]) -> Vec<Vec<String>> {
        let line = |line: &&[&str]| line.iter().map(|cell| cell.to_string()).collect();
        lines.iter().map(line).collect()
    }

    fn one(head: &str, cells: &[&str], picks: Option<&[Pick]>) -> Import {
        let mut lines = vec![vec!["Name".to_string(), head.to_string()]];
        lines.extend(
            cells
                .iter()
                .map(|cell| vec!["x".to_string(), cell.to_string()]),
        );
        read(&section(), &lines, picks, &Names::new()).unwrap()
    }

    fn values(import: &Import, field: &str) -> Vec<serde_json::Value> {
        let value = |row: &Values| serde_json::to_value(&row[field]).unwrap();
        import.rows.iter().map(value).collect()
    }

    #[test]
    fn an_amount_is_read_as_its_column_writes_it() {
        for (cells, style, cents) in [
            (
                ["1.234,50", "$ 1.500", "-3"],
                Style::DecimalComma,
                [123450, 150000, -300],
            ),
            (
                ["1,234.50", "USD 1,500", "2.5"],
                Style::DecimalPoint,
                [123450, 150000, 250],
            ),
            (
                ["1.230", "12.000", "1.000.000"],
                Style::DecimalComma,
                [123000, 1200000, 100000000],
            ),
            (
                ["-$1,50", "0,05 \u{20ac}", "7"],
                Style::DecimalComma,
                [-150, 5, 700],
            ),
        ] {
            let import = one("Fee (USD)", &cells, None);
            let column = &import.columns[1];
            assert_eq!(
                (column.style, column.unsure),
                (Some(style), false),
                "{cells:?}"
            );
            let read: Vec<_> = cents.iter().map(|n| json!({ "money": n })).collect();
            assert_eq!(values(&import, "fee"), read, "{cells:?}");
        }
    }

    #[test]
    fn what_reads_both_ways_is_said_and_the_person_decides() {
        let import = one("Size", &["1.234"], None);
        assert!(import.columns[1].unsure);
        assert_eq!(values(&import, "size"), [json!({ "number": "1.234" })]);
        let pick = |style| {
            let field = |id: &str| Some(id.to_string());
            [
                Pick {
                    field: field("name"),
                    style: None,
                },
                Pick {
                    field: field("size"),
                    style: Some(style),
                },
            ]
        };
        let import = one("Size", &["1.234"], Some(&pick(Style::DecimalComma)));
        assert!(!import.columns[1].unsure);
        assert_eq!(values(&import, "size"), [json!({ "number": "1234" })]);
        // Read the wrong way it is refused, not a hundred times more.
        let import = one("Size", &["1,50"], Some(&pick(Style::DecimalPoint)));
        assert_eq!((import.rows.len(), import.wrong[0].line), (0, 2));
    }

    #[test]
    fn an_amount_with_only_three_digits_after_its_mark_is_not_taken_for_sure() {
        for cells in [&["1.500"][..], &["0.125", "7"], &["1.500", "2.000"]] {
            let column = &one("Fee", cells, None).columns[1];
            assert!(column.unsure, "{cells:?}");
        }
        assert!(!one("Fee", &["1.500", "2,50"], None).columns[1].unsure);
        assert!(!one("Fee", &["1500", "7"], None).columns[1].unsure);
    }

    #[test]
    fn a_date_is_read_as_its_column_writes_it() {
        for (cells, style, unsure, first) in [
            (
                ["1/2/2026", "31/12/2026"],
                Style::DayFirst,
                false,
                "2026-02-01",
            ),
            (
                ["31/12/99", "31/12/26"],
                Style::DayFirst,
                true,
                "1999-12-31",
            ),
            (
                ["1/2/2026", "12/31/2026"],
                Style::MonthFirst,
                false,
                "2026-01-02",
            ),
            (
                ["1/2/2026", "3-4-2026"],
                Style::DayFirst,
                true,
                "2026-02-01",
            ),
        ] {
            let import = one("day", &cells, None);
            let column = &import.columns[1];
            assert_eq!(
                (column.style, column.unsure),
                (Some(style), unsure),
                "{cells:?}"
            );
            assert_eq!(values(&import, "day")[0], json!({ "date": first }));
        }
        let import = one("Day", &["2026-02-01 10:30", "31/2/2026"], None);
        assert_eq!(values(&import, "day"), [json!({ "date": "2026-02-01" })]);
        assert_eq!(import.wrong[0].line, 3);
    }

    #[test]
    fn a_line_that_does_not_fit_is_told_and_the_rest_come_in() {
        let lines = table(&[
            &["name", "Place", "Other", "Name"],
            &["One", "Pier", "x", "y", "extra"],
            &["", "", "", ""],
            &["Two", "Nowhere"],
            &["Three", "Twin"],
            &["", "Pier"],
            &["Four"],
        ]);
        let pier = [
            ("pier".to_string(), Some("p".to_string())),
            ("twin".to_string(), None),
        ];
        let names = Names::from([("places".to_string(), BTreeMap::from(pier))]);
        let import = read(&section(), &lines, None, &names).unwrap();
        let fields: Vec<_> = import.columns.iter().map(|c| c.field.as_deref()).collect();
        assert_eq!(fields, [Some("name"), Some("place"), None, None, None]);
        assert_eq!(import.rows.len(), 2);
        assert_eq!(import.rows[0]["place"], Some(Value::Link("p".into())));
        let wrong: Vec<_> = import.wrong.iter().map(|wrong| wrong.line).collect();
        assert_eq!(wrong, [4, 5, 6]);
        assert_eq!(
            import.wrong[0].why,
            SectionError::UnknownRow("Nowhere".into())
        );
    }
}
