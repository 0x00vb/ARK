//! A file as a table of cells, to be read as rows of something else.

use ark_core::section::Day;
use ark_core::section_import::Cell;

use crate::format::{csv, xlsx};
use crate::model::{serial_to_date, Fmt, Sheet, Value};
use crate::Error;

/// The most places in one sheet's table, empty ones included: one cell in a far corner makes a
/// table of nothing but them.
const MAX_PLACES: usize = 2_000_000;

pub type Table = Vec<Vec<Cell>>;

/// CSV text, by line.
pub fn csv_table(text: &str) -> Table {
    let lines = csv::rows(text).into_iter();
    lines
        .map(|line| line.into_iter().map(Cell::Written).collect())
        .collect()
}

/// The sheets of an Excel workbook that hold something, whole and in order. Row 1 of a sheet is
/// the first line of its table.
pub fn book_tables(bytes: &[u8]) -> Result<Vec<(String, Table)>, Error> {
    let sheets = xlsx::whole_sheets(bytes)?.into_iter();
    sheets
        .filter(|sheet| !sheet.cells.is_empty())
        .map(|sheet| Ok((sheet.name.clone(), table(sheet)?)))
        .collect()
}

fn table(sheet: Sheet) -> Result<Table, Error> {
    let mut widths = vec![0; sheet.size().0 as usize];
    for (row, column) in sheet.cells.keys() {
        widths[*row as usize] = *column as usize + 1;
    }
    if widths.len() + widths.iter().sum::<usize>() > MAX_PLACES {
        return Err(Error::Format(format!("sheet {} is too large", sheet.name)));
    }
    let empty = |width: &usize| vec![Cell::Written(String::new()); *width];
    let mut lines: Table = widths.iter().map(empty).collect();
    for ((row, column), cell) in &sheet.cells {
        lines[*row as usize][*column as usize] = match (&cell.value, cell.fmt) {
            (Value::Number(n), Fmt::Date | Fmt::DateTime) => {
                let day = serial_to_date(*n).and_then(|day| Day::try_from(day).ok());
                day.map_or(Cell::Number(*n), Cell::Day)
            }
            // What a person sees in it, 21%, is another number than the one it holds.
            // The zeros of 0042 are part of a code.
            (Value::Number(_), Fmt::Percent(_) | Fmt::Padded(_)) => Cell::Written(cell.display()),
            (Value::Number(n), _) => Cell::Number(*n),
            // A formula nobody computed is not an empty cell.
            (Value::Empty, _) => Cell::Written(cell.input()),
            _ => Cell::Written(cell.display()),
        };
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Content, Workbook};
    use crate::Format as _;

    fn cell(value: Value, fmt: Fmt) -> crate::Cell {
        crate::Cell {
            value,
            fmt,
            ..Default::default()
        }
    }

    fn read(sheets: Vec<Sheet>) -> Result<Vec<(String, Table)>, Error> {
        let book = Workbook {
            sheets,
            ..Workbook::default()
        };
        book_tables(&crate::format::Xlsx.create(&Content::Sheet(book)).unwrap())
    }

    #[test]
    fn a_sheet_reads_by_the_type_of_its_cells() {
        let mut sheet = Sheet::new("Prices");
        for (column, one) in [
            cell(Value::Text("1.234,50".into()), Fmt::General),
            cell(Value::Number(1.234), Fmt::Grouped(2)),
            cell(Value::Number(46054.0), Fmt::Date),
            cell(Value::Number(46054.5), Fmt::DateTime),
            cell(Value::Number(0.21), Fmt::Percent(0)),
            cell(Value::Number(42.0), Fmt::Padded(4)),
        ]
        .into_iter()
        .enumerate()
        {
            sheet.cells.insert((1, column as u32 + 1), one);
        }
        let tables = read(vec![Sheet::new("Empty"), sheet]).unwrap();
        let day = Cell::Day(Day::try_from("2026-02-01".to_string()).unwrap());
        let line = vec![
            Cell::Written(String::new()),
            Cell::Written("1.234,50".into()),
            Cell::Number(1.234),
            day.clone(),
            day,
            Cell::Written("21%".into()),
            Cell::Written("0042".into()),
        ];
        assert_eq!(tables, [("Prices".to_string(), vec![vec![], line])]);
    }

    #[test]
    fn every_row_of_a_large_sheet_is_read_and_a_far_corner_takes_no_memory() {
        let mut large = Sheet::new("Large");
        let rows = crate::READ_CELLS as u32 / 2 + 10;
        for row in 0..rows {
            for column in 0..2 {
                let one = cell(Value::Number(f64::from(row)), Fmt::General);
                large.cells.insert((row, column), one);
            }
        }
        let tables = read(vec![large]).unwrap();
        assert_eq!(tables[0].1.len(), rows as usize);
        assert_eq!(
            tables[0].1[rows as usize - 1][1],
            Cell::Number(f64::from(rows - 1))
        );

        let mut far = Sheet::new("Far");
        for row in 0..200 {
            let one = cell(Value::Number(1.0), Fmt::General);
            far.cells.insert((row, 16_000), one);
        }
        assert!(read(vec![far]).is_err());
    }
}
