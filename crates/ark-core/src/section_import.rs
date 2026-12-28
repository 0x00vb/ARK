//! A table someone brings from elsewhere, read as rows of a section. Every guess is in the
//! answer, so the person sees it before anything is written.

use std::collections::{BTreeMap, BTreeSet};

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
    /// A guess the values did not settle, so the person should look.
    pub unsure: bool,
    /// The first value under it.
    pub sample: String,
}

/// The field that says a line and a row are the same thing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// A text that no two rows share and no two lines repeat, when the section has some already.
    #[default]
    Guess,
    /// None: every line is a new row.
    Add,
    Field(String),
}

/// A row that is there, and what a line writes over it.
#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub row: Row,
    pub values: Values,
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
    /// Never `Guess`.
    pub by: By,
    /// The fields `by` can be: those with a line for a row that is there.
    pub keys: Vec<String>,
    /// New rows.
    pub rows: Vec<Values>,
    pub changes: Vec<Change>,
    /// Lines that say what their row holds.
    pub same: usize,
    pub wrong: Vec<Wrong>,
}

/// Rows of the linked sections, by section and name in lower case. `None`: several share it.
pub type Names = BTreeMap<String, BTreeMap<String, Option<String>>>;

/// Names of columns that mean the same in any list. Those of one trade come with the field
/// (`Field::also`).
const ALIKE: &[&[&str]] = &[
    &["name", "nombre", "nome", "nom"],
    &[
        "code",
        "código",
        "codigo",
        "cod",
        "codice",
        "référence",
        "referencia",
        "referência",
    ],
    &[
        "quantity",
        "qty",
        "cantidad",
        "quantidade",
        "quantité",
        "menge",
        "quantità",
    ],
    &["date", "fecha", "data", "datum"],
    &[
        "amount", "importe", "monto", "valor", "montant", "betrag", "importo",
    ],
    &[
        "phone",
        "teléfono",
        "telefono",
        "telefone",
        "téléphone",
        "telefon",
        "celular",
        "mobile",
    ],
    &[
        "email",
        "e-mail",
        "mail",
        "correo",
        "correo electrónico",
        "correo electronico",
    ],
    &[
        "address",
        "dirección",
        "direccion",
        "endereço",
        "endereco",
        "adresse",
        "indirizzo",
        "domicilio",
    ],
    &[
        "city",
        "ciudad",
        "cidade",
        "ville",
        "stadt",
        "città",
        "localidad",
    ],
    &[
        "notes",
        "notas",
        "note",
        "notizen",
        "observaciones",
        "observações",
    ],
];

/// Reads `table`, whose first line has the names. With no `picks`, columns go to the fields
/// they are named after. `rows` are the section's: `by` says which lines change one of them.
pub fn read(
    section: &Section,
    table: &[Vec<String>],
    picks: Option<&[Pick]>,
    names: &Names,
    rows: &[Row],
    by: &By,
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
    let guessed = match picks {
        Some(_) => None,
        None => guess_name(section, &heads, lines),
    };
    for (at, head) in heads.iter().enumerate() {
        let pick = picks.map(|picks| picks.get(at).cloned().unwrap_or_default());
        let field = match &pick {
            Some(pick) => pick
                .field
                .as_deref()
                .map(|id| section.named(id))
                .transpose()?,
            None if guessed == Some(at) => section.shown().next(),
            None => named_as(section, head),
        };
        // Two columns cannot fill one field.
        let field = field.filter(|field| {
            let taken = |other: &Option<&Field>| other.is_some_and(|other| other.id == field.id);
            !fields.iter().any(taken)
        });
        let values = lines.iter().filter_map(|line| line.get(at));
        let said = pick.and_then(|pick| pick.style);
        let sample = values.clone().find(|cell| !cell.trim().is_empty());
        let sample = sample.map_or(String::new(), |cell| cell.chars().take(80).collect());
        let (guess, unsure) = field.map_or((None, false), |field| style(field, values));
        columns.push(Column {
            head: head.clone(),
            field: field.map(|field| field.id.clone()),
            style: said.or(guess),
            unsure: (unsure && said.is_none()) || guessed == Some(at),
            sample,
        });
        fields.push(field);
    }
    let mut wrong = Vec::new();
    let mut read: Vec<(usize, Values)> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let cells = fields.iter().zip(&columns).zip(line);
        let values: Result<Values, SectionError> = cells
            .filter_map(|((field, column), cell)| Some(((*field)?, column.style, cell.trim())))
            .filter(|(_, _, cell)| !cell.is_empty())
            .map(|(field, style, cell)| {
                Ok((field.id.clone(), Some(value(field, style, cell, names)?)))
            })
            .collect();
        match values {
            Ok(values) => read.push((at + 2, values)),
            Err(why) => wrong.push(Wrong { line: at + 2, why }),
        }
    }
    let used = fields.iter().flatten().map(|field| field.id.as_str());
    let keys: Vec<Key> = section
        .shown()
        .filter(|field| field.kind == FieldKind::Text && used.clone().any(|id| id == field.id))
        .map(|field| Key::new(&field.id, &read, rows))
        .filter(|key| key.met > 0)
        .collect();
    let by = match by {
        By::Guess => guess_key(section, &keys, read.len()).map_or(By::Add, By::Field),
        By::Field(id) => By::Field(section.named(id)?.id.clone()),
        By::Add => By::Add,
    };
    let key = match &by {
        By::Field(id) => Some(Key::new(id, &read, rows)),
        By::Add | By::Guess => None,
    };
    let mut import = Import {
        columns,
        by: by.clone(),
        keys: keys.iter().map(|key| key.field.to_string()).collect(),
        rows: Vec::new(),
        changes: Vec::new(),
        same: 0,
        wrong,
    };
    let mut told: BTreeMap<String, usize> = BTreeMap::new();
    for word in key.iter().flat_map(|key| {
        read.iter()
            .filter_map(|(_, values)| word_of(values, key.field))
    }) {
        *told.entry(word).or_default() += 1;
    }
    for (line, values) in read {
        let word = key.as_ref().and_then(|key| word_of(&values, key.field));
        let there = match (&key, &word) {
            (Some(key), Some(word)) => key.rows.get(word),
            _ => None,
        };
        // Which of two is meant cannot be known.
        let twice = |word: &String| there == Some(&None) || told[word] > 1;
        let done = match (&key, word, there) {
            (Some(key), None, _) => section
                .field(key.field)
                .and_then(|field| Err(SectionError::NoKey(field.label.clone()))),
            (_, Some(word), _) if twice(&word) => Err(SectionError::Taken(word)),
            (_, _, Some(Some(row))) => over(section, row, values).map(|change| match change {
                Some(change) => import.changes.push(change),
                None => import.same += 1,
            }),
            _ => fits(section, values).map(|values| import.rows.push(values)),
        };
        if let Err(why) = done {
            import.wrong.push(Wrong { line, why });
        }
    }
    import.wrong.sort_by_key(|wrong| wrong.line);
    Ok(import)
}

/// A text field read as what tells rows apart.
struct Key<'a> {
    field: &'a str,
    /// The section's rows by what they hold there. `None`: several hold it.
    rows: BTreeMap<String, Option<&'a Row>>,
    /// Lines that hold what a row does.
    met: usize,
    /// No two rows and no two lines hold the same.
    sure: bool,
}

impl<'a> Key<'a> {
    fn new(field: &'a str, lines: &[(usize, Values)], all: &'a [Row]) -> Self {
        let mut rows = BTreeMap::new();
        for row in all {
            if let Some(Value::Text(text)) = row.values.get(field) {
                let held = rows.entry(word(text)).or_insert(Some(row));
                if held.is_some_and(|held| held.id != row.id) {
                    *held = None;
                }
            }
        }
        let words: Vec<String> = lines
            .iter()
            .filter_map(|(_, values)| word_of(values, field))
            .collect();
        let once = words.iter().collect::<BTreeSet<_>>().len() == words.len();
        Self {
            field,
            met: words.iter().filter(|word| rows.contains_key(*word)).count(),
            sure: once && rows.values().all(Option::is_some),
            rows,
        }
    }
}

fn word(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

fn word_of(values: &Values, field: &str) -> Option<String> {
    match values.get(field) {
        Some(Some(Value::Text(text))) => Some(word(text)),
        _ => None,
    }
}

/// What rows are told apart by, only where it is plain. Names repeat by chance, so they count
/// when at least half of the lines are there already.
fn guess_key(section: &Section, keys: &[Key], lines: usize) -> Option<String> {
    let name = section.shown().next().map(|field| field.id.as_str());
    let sure = keys.iter().filter(|key| key.sure);
    let (names, others): (Vec<_>, Vec<_>) = sure.partition(|key| Some(key.field) == name);
    let other = others.into_iter().max_by_key(|key| key.met);
    let named = names.into_iter().find(|key| key.met * 2 >= lines);
    other.or(named).map(|key| key.field.to_string())
}

/// What `values` change in `row`. An empty cell says nothing, so it takes nothing out.
fn over(section: &Section, row: &Row, values: Values) -> Result<Option<Change>, SectionError> {
    let differs = |(id, value): &(String, Option<Value>)| row.values.get(id) != value.as_ref();
    let values: Values = values.into_iter().filter(differs).collect();
    section.write(&mut row.clone(), values.clone())?;
    let change = Change {
        row: row.clone(),
        values,
    };
    Ok((!change.values.is_empty()).then_some(change))
}

/// The field a column is named after, or one whose name means the same.
fn named_as<'a>(section: &'a Section, head: &str) -> Option<&'a Field> {
    let has = |group: &[&str], name: &str| group.iter().any(|one| same_name(one, name));
    let bare = head.rsplit_once(" (").map_or(head, |(name, _)| name);
    let alike = |field: &&Field| {
        let mut groups = ALIKE.iter();
        groups.any(|group| has(group, bare) && has(group, &field.label))
    };
    section
        .shown()
        .find(|field| is_named(field, head))
        .or_else(|| {
            let also = |field: &&Field| field.also.iter().any(|one| same_name(one, bare));
            section.shown().find(also)
        })
        .or_else(|| section.shown().find(alike))
}

/// The column of the names when none is called that: the first with words in every line.
fn guess_name(section: &Section, heads: &[String], lines: &[Vec<String>]) -> Option<usize> {
    let name = &section.shown().next()?.id;
    let of = |head: &String| named_as(section, head).map(|field| &field.id);
    if heads.iter().any(|head| of(head) == Some(name)) {
        return None;
    }
    let full = |line: &&Vec<String>| line.iter().any(|cell| !cell.trim().is_empty());
    let words = |at: usize| {
        let mut lines = lines.iter().filter(full).peekable();
        let reads = |line: &Vec<String>| {
            let cell = line.get(at).map_or("", |cell| cell.trim());
            cell.chars().any(char::is_alphabetic)
        };
        lines.peek().is_some() && lines.all(reads)
    };
    (0..heads.len()).find(|at| of(&heads[*at]).is_none() && words(*at))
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
        read(&section(), &lines, picks, &Names::new(), &[], &By::Guess).unwrap()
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
        let import = read(&section(), &lines, None, &names, &[], &By::Guess).unwrap();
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

    fn goods(rows: &[(&str, &str, &str, i64)]) -> (Section, Vec<Row>) {
        let section = serde_json::from_value(json!({ "id": "s", "title": "S", "fields": [
            { "id": "name", "label": "Name", "kind": "text" },
            { "id": "code", "label": "Code", "kind": "text", "also": ["SKU"] },
            { "id": "price", "label": "Price", "kind": "money", "currency": "USD", "also": ["Precio"] }] }))
        .unwrap();
        let row = |(id, name, code, price): &(&str, &str, &str, i64)| {
            serde_json::from_value(json!({ "id": id, "section": "s", "seq": 1, "rev": 3, "by": "user",
                "values": { "name": { "text": name }, "code": { "text": code }, "price": { "money": price } } }))
            .unwrap()
        };
        (section, rows.iter().map(row).collect())
    }

    #[test]
    fn a_second_list_changes_the_rows_with_its_codes_and_adds_the_rest() {
        let (section, rows) = goods(&[("a", "Lamp", "A1", 100), ("b", "Desk", "B2", 200)]);
        let lines = table(&[
            &["C\u{f3}digo", "Precio"],
            &["a1", "1.50"],
            &["B2", "2.00"],
            &["C3", "9.00"],
            &[" A1 ", "7.00"],
            &["", "3.00"],
            &["0B2", "4.00"],
        ]);
        let read = |lines: &[Vec<String>], by| {
            super::read(&section, lines, None, &Names::new(), &rows, &by).unwrap()
        };
        // A code twice in the file is not taken for sure, but the person can say so.
        assert_eq!(read(&lines, By::Guess).by, By::Add);
        let import = read(&lines, By::Field("code".into()));
        assert_eq!(import.keys, ["code"]);
        // Which of the two A1 is meant is not known, so neither changes the row.
        assert_eq!((import.changes.len(), import.same), (0, 1));
        let wrong: Vec<_> = import.wrong.iter().map(|w| (w.line, &w.why)).collect();
        let twice = SectionError::Taken("a1".into());
        let none = SectionError::NoKey("Code".into());
        let name = SectionError::NameField;
        assert_eq!(
            wrong,
            [(2, &twice), (4, &name), (5, &twice), (6, &none), (7, &name)]
        );
        let import = read(&lines[..4], By::Guess);
        assert_eq!(import.by, By::Field("code".into()));
        assert_eq!(import.changes[0].row.id, "a");
        let values = serde_json::to_value(&import.changes[0].values).unwrap();
        assert_eq!(values["price"], json!({ "money": 150 }));
        let two = [
            rows[0].clone(),
            Row {
                id: "z".into(),
                ..rows[0].clone()
            },
        ];
        let import = super::read(&section, &lines[..3], None, &Names::new(), &two, &By::Guess);
        assert_eq!(import.unwrap().by, By::Add);
    }

    #[test]
    fn a_name_that_is_there_by_chance_is_a_new_row() {
        let (section, rows) = goods(&[("a", "Rent", "A1", 100), ("b", "Food", "B2", 200)]);
        let by = |lines: &[&[&str]]| {
            let read = super::read(
                &section,
                &table(lines),
                None,
                &Names::new(),
                &rows,
                &By::Guess,
            );
            read.unwrap().by
        };
        let one = by(&[
            &["Name", "Price"],
            &["Rent", "9"],
            &["Bus", "2"],
            &["Tea", "1"],
        ]);
        assert_eq!(one, By::Add);
        let most = by(&[
            &["Name", "Price"],
            &["Rent", "9"],
            &["Food", "2"],
            &["Tea", "1"],
        ]);
        assert_eq!(most, By::Field("name".into()));
    }

    #[test]
    fn columns_in_other_words_find_their_field() {
        let (section, _) = goods(&[]);
        let lines = table(&[
            &["Ref", "SKU", "Art\u{ed}culo", "PRECIO (ARS)"],
            &["9", "A1", "Mate 1", "1.500,50"],
        ]);
        let import = super::read(&section, &lines, None, &Names::new(), &[], &By::Guess).unwrap();
        let read: Vec<_> = import
            .columns
            .iter()
            .map(|c| (c.field.as_deref(), c.unsure))
            .collect();
        let price = (Some("price"), false);
        assert_eq!(
            read,
            [
                (None, false),
                (Some("code"), false),
                (Some("name"), true),
                price
            ]
        );
        assert_eq!(import.columns[3].sample, "1.500,50");
        assert_eq!(import.rows.len(), 1);
    }
}
