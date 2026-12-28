//! Excel workbooks (`.xlsx`, `.xlsm`). An edit rewrites only the cells it changes, inside the
//! sheets it changes: every other byte of the file (styles, column widths, merged cells,
//! charts, macros, other sheets) is written back as it was. A changed cell keeps its style.
//! The file is marked to recalculate when a spreadsheet app opens it, and its calculation
//! chain, which Excel rebuilds, is dropped.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::formula;
use crate::model::{
    apply_sheet, cell_ref, parse_range, Cell, Chart, ChartKind, ChartSeries, Content, Edit, Fmt,
    Kind, Sheet, Value, Workbook,
};
use crate::package::{
    add_override, insert_before_close, next_rel_id, relationships, rels_of, remove_override,
    resolve, Package,
};
use crate::xml::{self, attr, escape, local, Lexer, Tok};
use crate::{Error, Format};

pub struct Xlsx;

const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL_SHEET: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
const CT_SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";

/// Every sheet with all its rows, where a read to show the file stops early.
pub(crate) fn whole_sheets(bytes: &[u8]) -> Result<Vec<Sheet>, Error> {
    let book = Book::read(Package::read(bytes)?, Keep::Bytes)?;
    Ok(book.sheets.into_iter().map(|sheet| sheet.model).collect())
}

impl Format for Xlsx {
    fn name(&self) -> &'static str {
        "xlsx"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["xlsx", "xlsm"]
    }
    fn kind(&self) -> Kind {
        Kind::Sheet
    }
    fn read(&self, bytes: &[u8]) -> Result<Content, Error> {
        let book = Book::read(Package::read(bytes)?, Keep::Values)?;
        Ok(Content::Sheet(book.into_model()))
    }
    fn edit(&self, bytes: &[u8], edits: &[Edit]) -> Result<Vec<u8>, Error> {
        let mut book = Book::read(Package::read(bytes)?, Keep::Bytes)?;
        let before = book.model();
        let mut after = before.clone();
        apply_sheet(&mut after, edits)?;
        book.check_deletions(&after)?;
        book.write(&before, &after)
    }
    fn create(&self, content: &Content) -> Result<Vec<u8>, Error> {
        let mut after = match content {
            Content::Sheet(b) => b.clone(),
            _ => {
                return Err(Error::Input(
                    "a spreadsheet takes `sheets` or `rows`".into(),
                ))
            }
        };
        if after.sheets.is_empty() {
            after.sheets.push(Sheet::new("Sheet1"));
        }
        for s in &mut after.sheets {
            s.origin = None;
        }
        formula::recalc(&mut after);
        let mut book = Book::read(template(), Keep::Bytes)?;
        book.write(&Workbook::default(), &after)
    }
}

/// An empty workbook: the parts every one needs, no sheet yet.
fn template() -> Package {
    let mut p = Package::new();
    p.set(
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#,
    );
    p.set(
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    );
    p.set(
        "xl/workbook.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><bookViews><workbookView/></bookViews><sheets></sheets><calcPr calcId="191029" fullCalcOnLoad="1"/></workbook>"#
        ),
    );
    p.set(
        "xl/_rels/workbook.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
    );
    p.set(
        "xl/styles.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="{NS_MAIN}"><fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font><font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
        ),
    );
    p
}

// ---- reading -----------------------------------------------------------------------------------

struct Book {
    pkg: Package,
    wb_part: String,
    /// The `<sheet>` elements of the workbook, in order; chart sheets included.
    entries: Vec<Entry>,
    sheets: Vec<SheetPart>,
    styles: Styles,
    date1904: bool,
}

struct Entry {
    /// The raw `<sheet .../>` element.
    raw: String,
    name: String,
    /// Index into `sheets` for a worksheet; `None` for a chart sheet or a missing part.
    sheet: Option<usize>,
}

struct SheetPart {
    name: String,
    part: String,
    xml: String,
    /// The prefix the part uses for its elements (`x:` or none).
    p: String,
    /// The `<sheetData>` element's byte range.
    data: (usize, usize),
    rows: BTreeMap<u32, String>,
    cells: BTreeMap<(u32, u32), RawCell>,
    model: Sheet,
}

struct RawCell {
    raw: String,
    style: Option<u32>,
    /// The shared-formula group the cell belongs to.
    shared: Option<String>,
    /// Whether the cell had a value or formula (an empty styled cell does not).
    content: bool,
}

/// What a read keeps of each sheet: only its values (a read for the agent or the window), or
/// also its bytes, which an edit rewrites in place. Keeping the bytes takes about twice the
/// memory of the values.
#[derive(Clone, Copy, PartialEq)]
enum Keep {
    Values,
    Bytes,
}

impl Book {
    fn read(pkg: Package, keep: Keep) -> Result<Book, Error> {
        let root_rels = pkg.text_opt("_rels/.rels").unwrap_or_default();
        let wb_part = relationships(&root_rels)
            .into_iter()
            .find(|r| r.1.ends_with("/officeDocument"))
            .map(|r| resolve("", &r.2))
            .unwrap_or_else(|| "xl/workbook.xml".into());
        let wb = pkg.text(&wb_part)?;
        let rels = relationships(&pkg.text_opt(&rels_of(&wb_part)).unwrap_or_default());
        let target = |id: &str| {
            rels.iter()
                .find(|r| r.0 == id)
                .map(|r| (r.1.clone(), resolve(&wb_part, &r.2)))
        };
        let date1904 = Lexer::new(&wb).any(|t| match t {
            Tok::Open { name, attrs, .. } if local(name) == "workbookPr" => {
                matches!(attr(attrs, "date1904").as_deref(), Some("1" | "true"))
            }
            _ => false,
        });
        let styles_part = rels
            .iter()
            .find(|r| r.1.ends_with("/styles"))
            .map(|r| resolve(&wb_part, &r.2));
        let styles = Styles::read(styles_part, &pkg);
        let shared = rels
            .iter()
            .find(|r| r.1.ends_with("/sharedStrings"))
            .and_then(|r| pkg.text_opt(&resolve(&wb_part, &r.2)))
            .map(|x| shared_strings(&x))
            .unwrap_or_default();

        let mut entries = Vec::new();
        let mut sheets = Vec::new();
        for t in Lexer::new(&wb) {
            let Tok::Open {
                name,
                attrs,
                start,
                end,
                ..
            } = t
            else {
                continue;
            };
            if local(name) != "sheet" {
                continue;
            }
            let sheet_name = attr(attrs, "name").unwrap_or_default().into_owned();
            let rid = xml::attrs(attrs)
                .into_iter()
                .find(|(k, _)| k.ends_with(":id"))
                .map(|(_, v)| v.to_string())
                .unwrap_or_default();
            let raw = wb[start..end].to_string();
            let sheet = match target(&rid) {
                Some((kind, part)) if kind.ends_with("/worksheet") && pkg.has(&part) => {
                    let xml = pkg.text(&part)?;
                    sheets.push(SheetPart::read(
                        &sheet_name,
                        part,
                        xml,
                        &shared,
                        &styles,
                        date1904,
                        sheets.len(),
                        keep,
                    )?);
                    Some(sheets.len() - 1)
                }
                _ => None,
            };
            entries.push(Entry {
                raw,
                name: sheet_name,
                sheet,
            });
        }
        if sheets.is_empty() && !entries.is_empty() {
            return Err(Error::Format(
                "the workbook has no worksheet ARK can read".into(),
            ));
        }
        let mut book = Book {
            pkg,
            wb_part,
            entries,
            sheets,
            styles,
            date1904,
        };
        // A sheet read only in part keeps the file's values: a formula over rows not read
        // would compute wrong.
        if book.sheets.iter().any(|s| s.model.unread > 0) {
            return Ok(book);
        }
        // Shared formulas reach their cells; then values the file left stale are computed.
        // The sheets move out and back rather than being copied: a large sheet is large.
        let mut model = Workbook {
            sheets: book
                .sheets
                .iter_mut()
                .map(|s| std::mem::replace(&mut s.model, Sheet::new("")))
                .collect(),
            ..Workbook::default()
        };
        formula::recalc(&mut model);
        for (s, m) in book.sheets.iter_mut().zip(model.sheets) {
            s.model = m;
        }
        Ok(book)
    }

    /// The workbook's values, without a copy.
    fn into_model(self) -> Workbook {
        let sheets: Vec<Sheet> = self.sheets.iter().map(|s| s.model.clone()).collect();
        let (charts, mut chart_warnings) = read_charts(&self.pkg, &self.sheets, &sheets);
        chart_warnings.extend(
            self.entries
                .iter()
                .filter(|entry| entry.sheet.is_none())
                .map(|entry| format!("{} is a chart sheet and is not shown here.", entry.name)),
        );
        Workbook {
            sheets,
            charts,
            chart_warnings,
        }
    }

    fn model(&self) -> Workbook {
        let sheets: Vec<Sheet> = self.sheets.iter().map(|s| s.model.clone()).collect();
        let (charts, mut chart_warnings) = read_charts(&self.pkg, &self.sheets, &sheets);
        chart_warnings.extend(
            self.entries
                .iter()
                .filter(|entry| entry.sheet.is_none())
                .map(|entry| format!("{} is a chart sheet and is not shown here.", entry.name)),
        );
        Workbook {
            sheets,
            charts,
            chart_warnings,
        }
    }

    /// A sheet that formulas of other sheets read cannot go.
    fn check_deletions(&self, after: &Workbook) -> Result<(), Error> {
        let kept: BTreeSet<usize> = after.sheets.iter().filter_map(|s| s.origin).collect();
        for (i, gone) in self.sheets.iter().enumerate() {
            if kept.contains(&i) {
                continue;
            }
            for s in &after.sheets {
                for (k, c) in &s.cells {
                    if let Some(f) = &c.formula {
                        if formula::rename_sheet(f, &gone.name, "\u{1}") != *f {
                            return Err(Error::Input(format!(
                                "{}!{} reads sheet {}; change that formula before deleting the sheet",
                                s.name,
                                cell_ref(k.0, k.1),
                                gone.name
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn write(&mut self, before: &Workbook, after: &Workbook) -> Result<Vec<u8>, Error> {
        let mut wb = self.pkg.text(&self.wb_part)?;
        let rels_part = rels_of(&self.wb_part);
        let mut rels = self.pkg.text_opt(&rels_part).unwrap_or_else(|| {
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#.into()
        });
        let mut types = self.pkg.text("[Content_Types].xml")?;
        let mut changed_any = false;

        // Sheets that stay, in their order, with their new content.
        let mut kept: HashMap<usize, &Sheet> = HashMap::new();
        for s in &after.sheets {
            if let Some(o) = s.origin {
                kept.insert(o, s);
            }
        }
        for (i, part) in self.sheets.iter().enumerate() {
            match kept.get(&i) {
                Some(new) => {
                    let old = before.sheets.get(i).unwrap_or(&part.model);
                    if old.cells != new.cells {
                        let xml = part.rewrite(new, &mut self.styles, self.date1904);
                        self.pkg.set(&part.part, xml);
                        changed_any = true;
                    }
                }
                None => {
                    // A deleted sheet: its part, its relationships, its content type.
                    self.pkg.remove(&part.part);
                    self.pkg.remove(&rels_of(&part.part));
                    types = remove_override(&types, &part.part);
                    changed_any = true;
                }
            }
        }

        // The workbook's sheet list: kept entries (renamed), chart sheets, then new sheets.
        let mut list = String::new();
        let mut deleted_positions = Vec::new();
        let mut position = 0usize;
        for (pos, e) in self.entries.iter().enumerate() {
            match e.sheet {
                Some(i) => match kept.get(&i) {
                    Some(new) => {
                        if new.name != e.name {
                            list.push_str(&set_attr(&e.raw, "name", &new.name));
                            changed_any = true;
                        } else {
                            list.push_str(&e.raw);
                        }
                        position += 1;
                    }
                    None => {
                        deleted_positions.push(pos);
                        let rid = xml::attrs(&e.raw)
                            .into_iter()
                            .find(|(k, _)| k.ends_with(":id"))
                            .map(|(_, v)| v.to_string());
                        if let Some(rid) = rid {
                            rels = remove_relationship(&rels, &rid);
                        }
                    }
                },
                None => {
                    list.push_str(&e.raw);
                    position += 1;
                }
            }
        }
        let _ = position;
        let first_id = self
            .entries
            .iter()
            .filter_map(|e| attr(&e.raw, "sheetId").and_then(|v| v.parse::<u32>().ok()))
            .max()
            .unwrap_or(0)
            + 1;
        let wb_prefix = prefix_of(&wb, "workbook");
        for (next_id, new) in (first_id..).zip(after.sheets.iter().filter(|s| s.origin.is_none())) {
            let part = (1..)
                .map(|n| format!("{}/worksheets/sheet{n}.xml", dir_of(&self.wb_part)))
                .find(|p| !self.pkg.has(p))
                .unwrap_or_default();
            let rid = next_rel_id(&rels);
            let target = part
                .trim_start_matches(&format!("{}/", dir_of(&self.wb_part)))
                .to_string();
            rels = insert_before_close(
                &rels,
                "Relationships",
                &format!("<Relationship Id=\"{rid}\" Type=\"{REL_SHEET}\" Target=\"{target}\"/>"),
            )
            .unwrap_or(rels);
            types = add_override(&types, &part, CT_SHEET);
            list.push_str(&format!(
                "<{wb_prefix}sheet name=\"{}\" sheetId=\"{next_id}\" r:id=\"{rid}\"/>",
                escape(&new.name)
            ));
            let xml = new_sheet_xml(new, &mut self.styles, self.date1904);
            self.pkg.set(&part, xml);
            changed_any = true;
        }
        if !changed_any {
            return self.pkg.write();
        }
        let (s0, s1) = xml::find(&wb, &format!("{wb_prefix}sheets"), 0)
            .ok_or_else(|| Error::Format("the workbook has no sheet list".into()))?;
        let open_end = wb[s0..].find('>').map_or(s1, |i| s0 + i + 1);
        let open = wb[s0..open_end]
            .trim_end_matches("/>")
            .trim_end_matches('>')
            .to_string();
        wb = format!(
            "{}{open}>{list}</{wb_prefix}sheets>{}",
            &wb[..s0],
            &wb[s1..]
        );
        wb = fix_defined_names(&wb, &deleted_positions, before, after);
        if !wb.contains(" r:id=") || !wb.contains("xmlns:r=") {
            // New sheet elements use `r:`; make sure the prefix is declared.
            if !wb.contains("xmlns:r=") {
                let at = wb
                    .find(&format!("<{wb_prefix}workbook"))
                    .map(|i| i + 1 + wb_prefix.len() + "workbook".len());
                if let Some(at) = at {
                    wb.insert_str(at, &format!(" xmlns:r=\"{NS_REL}\""));
                }
            }
        }
        wb = full_calc_on_load(&wb, &wb_prefix);
        if let Some(active) = active_tab_fix(&wb, after.sheets.len()) {
            wb = active;
        }
        // The calculation chain names formula cells; after an edit it may name the wrong ones.
        if let Some(r) = relationships(&rels)
            .into_iter()
            .find(|r| r.1.ends_with("/calcChain"))
        {
            let part = resolve(&self.wb_part, &r.2);
            self.pkg.remove(&part);
            types = remove_override(&types, &part);
            rels = remove_relationship(&rels, &r.0);
        }
        if let Some(styles) = self.styles.changed() {
            self.pkg.set(&styles.0, styles.1);
        }
        self.pkg.set(&self.wb_part, wb);
        self.pkg.set(&rels_part, rels);
        self.pkg.set("[Content_Types].xml", types);
        self.pkg.write()
    }
}

// ---- charts -----------------------------------------------------------------------------------

/// Read charts through worksheet -> drawing -> chart relationships. A chart is only a view:
/// edits still leave every drawing and chart part byte for byte as it was.
fn read_charts(pkg: &Package, parts: &[SheetPart], sheets: &[Sheet]) -> (Vec<Chart>, Vec<String>) {
    let mut charts = Vec::new();
    let mut warnings = Vec::new();
    for (part, sheet) in parts.iter().zip(sheets) {
        let worksheet = pkg.text_opt(&part.part).unwrap_or_else(|| part.xml.clone());
        let rels = relationships(&pkg.text_opt(&rels_of(&part.part)).unwrap_or_default());
        for t in Lexer::new(&worksheet) {
            let Tok::Open { name, attrs, .. } = t else {
                continue;
            };
            if local(name) != "drawing" {
                continue;
            }
            let rid = xml::attrs(attrs)
                .into_iter()
                .find(|(k, _)| k.ends_with(":id") || local(k) == "id")
                .map(|(_, v)| v.to_string());
            let Some((_, _, target)) = rid
                .as_deref()
                .and_then(|id| rels.iter().find(|r| r.0 == id))
            else {
                warnings.push(format!("A chart on {} is unavailable", sheet.name));
                continue;
            };
            let drawing_part = resolve(&part.part, target);
            let Some(drawing) = pkg.text_opt(&drawing_part) else {
                warnings.push(format!("A chart on {} is unavailable", sheet.name));
                continue;
            };
            let drawing_rels =
                relationships(&pkg.text_opt(&rels_of(&drawing_part)).unwrap_or_default());
            for dt in Lexer::new(&drawing) {
                let Tok::Open { name, attrs, .. } = dt else {
                    continue;
                };
                if local(name) != "chart" {
                    continue;
                }
                let id = xml::attrs(attrs)
                    .into_iter()
                    .find(|(k, _)| k.ends_with(":id") || local(k) == "id")
                    .map(|(_, v)| v.to_string());
                let Some((_, _, target)) = id
                    .as_deref()
                    .and_then(|id| drawing_rels.iter().find(|r| r.0 == id))
                else {
                    warnings.push(format!("A chart on {} is unavailable", sheet.name));
                    continue;
                };
                let chart_part = resolve(&drawing_part, target);
                match pkg
                    .text_opt(&chart_part)
                    .and_then(|x| parse_chart(&x, &sheet.name, sheets))
                {
                    Some(chart) => charts.push(chart),
                    None => warnings.push(format!("A chart on {} is unavailable", sheet.name)),
                }
            }
        }
    }
    (charts, warnings)
}

fn parse_chart(raw: &str, sheet: &str, sheets: &[Sheet]) -> Option<Chart> {
    let mut kinds = Vec::new();
    for t in Lexer::new(raw) {
        let Tok::Open { name, attrs, .. } = t else {
            continue;
        };
        let kind = match local(name) {
            "barChart" => {
                let body = element(raw, "barChart")?;
                if value(body, "barDir").as_deref() == Some("bar") {
                    ChartKind::Bar
                } else {
                    ChartKind::Column
                }
            }
            "lineChart" => ChartKind::Line,
            "areaChart" => ChartKind::Area,
            "pieChart" => ChartKind::Pie,
            "doughnutChart" => ChartKind::Doughnut,
            "scatterChart" => ChartKind::Scatter,
            "radarChart" | "stockChart" | "surfaceChart" | "bubbleChart" | "ofPieChart" => {
                ChartKind::Unsupported
            }
            _ => continue,
        };
        let _ = attrs;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    let kind = if kinds.len() == 1 {
        kinds.remove(0)
    } else {
        ChartKind::Unsupported
    };
    let title = element(raw, "title")
        .map(all_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Chart".into());
    let mut series = Vec::new();
    let mut at = 0;
    while let Some((start, end)) = next_element(raw, "ser", at) {
        let body = &raw[start..end];
        let name = element(body, "tx")
            .map(all_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Series {}", series.len() + 1));
        let (categories, _) = source_strings(body, "cat", sheets);
        let (mut values, _) = source_numbers(body, "val", sheets);
        let (mut x_values, _) = source_numbers(body, "xVal", sheets);
        let (y_values, _) = source_numbers(body, "yVal", sheets);
        if !y_values.is_empty() {
            values = y_values;
        }
        if kind != ChartKind::Scatter {
            x_values.clear();
        }
        series.push(ChartSeries {
            name,
            categories,
            values,
            x_values,
        });
        at = end;
    }
    let mut sampled = false;
    for s in &mut series {
        if s.values.len() > 1000 {
            sampled = true;
            sample_series(s, 1000);
        }
    }
    Some(Chart {
        sheet: sheet.into(),
        title,
        kind,
        series,
        sampled,
    })
}

fn element<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    let (a, b) = next_element(raw, name, 0)?;
    Some(&raw[a..b])
}

fn value(raw: &str, name: &str) -> Option<String> {
    for t in Lexer::new(raw) {
        if let Tok::Open { name: n, attrs, .. } = t {
            if local(n) == name {
                return xml::attrs(attrs)
                    .into_iter()
                    .find(|(k, _)| local(k) == "val")
                    .map(|(_, v)| xml::unescape(v).into_owned());
            }
        }
    }
    None
}

fn all_text(raw: &str) -> String {
    let mut out = Vec::new();
    let mut in_text = 0usize;
    for t in Lexer::new(raw) {
        match t {
            Tok::Open {
                name, empty: false, ..
            } if matches!(local(name), "t" | "v") => in_text += 1,
            Tok::Close { name, .. } if matches!(local(name), "t" | "v") => {
                in_text = in_text.saturating_sub(1)
            }
            Tok::Text { raw, .. } if in_text > 0 => {
                let x = xml::unescape(raw).trim().to_string();
                if !x.is_empty() {
                    out.push(x);
                }
            }
            _ => {}
        }
    }
    out.join(" ")
}

fn formula(raw: &str) -> Option<String> {
    let f = element(raw, "f")?;
    let mut in_f = false;
    let mut out = String::new();
    for t in Lexer::new(f) {
        match t {
            Tok::Open {
                name, empty: false, ..
            } if local(name) == "f" => in_f = true,
            Tok::Close { name, .. } if local(name) == "f" => in_f = false,
            Tok::Text { raw, .. } if in_f => out.push_str(&xml::unescape(raw)),
            _ => {}
        }
    }
    (!out.trim().is_empty()).then(|| out.trim().to_string())
}

fn cached(raw: &str) -> Vec<String> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut at = 0;
    while let Some((a, b)) = next_element(raw, "pt", at) {
        let pt = &raw[a..b];
        let idx = Lexer::new(pt)
            .find_map(|t| match t {
                Tok::Open { name, attrs, .. } if local(name) == "pt" => {
                    value_from(attrs, "idx").and_then(|v| v.parse().ok())
                }
                _ => None,
            })
            .unwrap_or(out.len());
        let v = element(pt, "v").map(all_text).unwrap_or_default();
        out.push((idx, v));
        at = b;
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

fn value_from(attrs: &str, key: &str) -> Option<String> {
    xml::attrs(attrs)
        .into_iter()
        .find(|(k, _)| local(k) == key)
        .map(|(_, v)| v.to_string())
}

fn referred<'a>(f: &str, sheets: &'a [Sheet]) -> Option<Vec<&'a Cell>> {
    let f = f.trim().trim_start_matches('=');
    let (name, range) = f.rsplit_once('!')?;
    let name = name.trim_matches('\'').replace("''", "'");
    let sheet = sheets.iter().find(|s| s.name.eq_ignore_ascii_case(&name))?;
    // A view read can stop after READ_CELLS. Never let that partial prefix replace a complete
    // chart cache: either the full reference is live, or the cache wins.
    if sheet.unread > 0 {
        return None;
    }
    let ((r0, c0), (r1, c1)) = parse_range(range)?;
    let mut out = Vec::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            out.push(sheet.get(r, c)?);
        }
    }
    Some(out)
}

fn source_strings(raw: &str, wrapper: &str, sheets: &[Sheet]) -> (Vec<String>, bool) {
    let Some(src) = element(raw, wrapper) else {
        return (Vec::new(), false);
    };
    if let Some(v) = formula(src).and_then(|f| referred(&f, sheets)) {
        return (v.into_iter().map(Cell::display).collect(), true);
    }
    (cached(src), false)
}

fn source_numbers(raw: &str, wrapper: &str, sheets: &[Sheet]) -> (Vec<f64>, bool) {
    let Some(src) = element(raw, wrapper) else {
        return (Vec::new(), false);
    };
    if let Some(v) = formula(src).and_then(|f| referred(&f, sheets)) {
        let values: Vec<f64> = v
            .into_iter()
            .filter_map(|c| match c.value {
                Value::Number(n) => Some(n),
                _ => c.display().parse().ok(),
            })
            .collect();
        if !values.is_empty() {
            return (values, true);
        }
    }
    (
        cached(src)
            .into_iter()
            .filter_map(|v| v.parse().ok())
            .collect(),
        false,
    )
}

fn sample_series(series: &mut ChartSeries, limit: usize) {
    let len = series.values.len();
    if len <= limit || limit < 2 {
        return;
    }
    // Preserve the extrema of each time-ordered bucket so narrow spikes and dips remain visible.
    // Indices stay in source order, which keeps categories and scatter x-values aligned.
    let buckets = (limit / 2).max(1);
    let mut pick = Vec::with_capacity(limit);
    for bucket in 0..buckets {
        let start = bucket * len / buckets;
        let end = ((bucket + 1) * len / buckets).max(start + 1).min(len);
        let mut low = start;
        let mut high = start;
        for index in start + 1..end {
            if series.values[index] < series.values[low] {
                low = index;
            }
            if series.values[index] > series.values[high] {
                high = index;
            }
        }
        if low <= high {
            pick.push(low);
            if high != low {
                pick.push(high);
            }
        } else {
            pick.push(high);
            pick.push(low);
        }
    }
    pick.sort_unstable();
    pick.dedup();
    series.values = pick.iter().map(|i| series.values[*i]).collect();
    if !series.categories.is_empty() {
        series.categories = pick
            .iter()
            .filter_map(|i| series.categories.get(*i).cloned())
            .collect();
    }
    if !series.x_values.is_empty() {
        series.x_values = pick
            .iter()
            .filter_map(|i| series.x_values.get(*i).copied())
            .collect();
    }
}

fn dir_of(part: &str) -> &str {
    part.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The prefix (`x:`) of `<x:workbook>`, or none.
/// The index (from 0) of the last `<row>` in `data`, by its `r` attribute.
fn last_row(data: &str, prefix: &str) -> Option<u32> {
    let tag = format!("<{prefix}row");
    let mut end = data.len();
    while let Some(at) = data[..end].rfind(&tag) {
        let rest = &data[at + tag.len()..];
        if rest.starts_with([' ', '>', '/']) {
            let close = rest.find('>')?;
            let r = attr(&rest[..close], "r")?.parse::<u32>().ok()?;
            return r.checked_sub(1);
        }
        end = at;
    }
    None
}

fn prefix_of(xml: &str, root: &str) -> String {
    Lexer::new(xml)
        .find_map(|t| match t {
            Tok::Open { name, .. } if local(name) == root => {
                Some(name.strip_suffix(root).unwrap_or("").to_string())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// An element with attribute `key` set to `value` (added when missing).
fn set_attr(raw: &str, key: &str, value: &str) -> String {
    let v = escape(value);
    let pat = format!(" {key}=\"");
    if let Some(i) = raw.find(&pat) {
        let start = i + pat.len();
        if let Some(len) = raw[start..].find('"') {
            return format!("{}{v}{}", &raw[..start], &raw[start + len..]);
        }
    }
    // After the last attribute.
    let at = if raw.ends_with("/>") {
        raw.len() - 2
    } else {
        raw.len() - 1
    };
    let at = raw[..at].trim_end().len();
    format!("{} {key}=\"{v}\"{}", &raw[..at], &raw[at..])
}

fn remove_relationship(rels: &str, id: &str) -> String {
    for t in Lexer::new(rels) {
        if let Tok::Open {
            name,
            attrs,
            start,
            end,
            empty,
        } = t
        {
            if local(name) == "Relationship" && attr(attrs, "Id").as_deref() == Some(id) {
                let end = if empty {
                    end
                } else {
                    xml::element_end(rels, start)
                };
                return format!("{}{}", &rels[..start], &rels[end..]);
            }
        }
    }
    rels.to_string()
}

fn full_calc_on_load(wb: &str, p: &str) -> String {
    for t in Lexer::new(wb) {
        if let Tok::Open {
            name, start, end, ..
        } = t
        {
            if local(name) == "calcPr" {
                let raw = &wb[start..end];
                let new = set_attr(raw, "fullCalcOnLoad", "1");
                return format!("{}{new}{}", &wb[..start], &wb[end..]);
            }
        }
    }
    // calcPr follows these, in schema order.
    for after in [
        "definedNames",
        "externalReferences",
        "functionGroups",
        "sheets",
    ] {
        if let Some((_, end)) = xml::find(wb, &format!("{p}{after}"), 0) {
            return format!(
                "{}<{p}calcPr fullCalcOnLoad=\"1\"/>{}",
                &wb[..end],
                &wb[end..]
            );
        }
    }
    wb.to_string()
}

fn active_tab_fix(wb: &str, sheets: usize) -> Option<String> {
    for t in Lexer::new(wb) {
        if let Tok::Open {
            name,
            attrs,
            start,
            end,
            ..
        } = t
        {
            if local(name) == "workbookView" {
                let n: usize = attr(attrs, "activeTab")?.parse().ok()?;
                if n < sheets {
                    return None;
                }
                let raw = set_attr(&wb[start..end], "activeTab", "0");
                let raw = set_attr(&raw, "firstSheet", "0");
                return Some(format!("{}{raw}{}", &wb[..start], &wb[end..]));
            }
        }
    }
    None
}

/// Defined names (print areas, named ranges) follow renamed sheets; those local to a deleted
/// sheet go, and the sheet positions after it shift.
fn fix_defined_names(wb: &str, deleted: &[usize], before: &Workbook, after: &Workbook) -> String {
    let renames: Vec<(String, String)> = after
        .sheets
        .iter()
        .filter_map(|s| {
            let o = before.sheets.get(s.origin?)?;
            (o.name != s.name).then(|| (o.name.clone(), s.name.clone()))
        })
        .collect();
    if deleted.is_empty() && renames.is_empty() {
        return wb.to_string();
    }
    let mut out = String::new();
    let mut last = 0;
    let toks: Vec<Tok> = Lexer::new(wb).collect();
    let mut i = 0;
    while i < toks.len() {
        if let Tok::Open {
            name,
            attrs,
            start,
            empty: false,
            ..
        } = toks[i]
        {
            if local(name) == "definedName" {
                let end = xml::element_end(wb, start);
                let local_id = attr(attrs, "localSheetId").and_then(|v| v.parse::<usize>().ok());
                out.push_str(&wb[last..start]);
                last = end;
                let drop = local_id.is_some_and(|l| deleted.contains(&l));
                if !drop {
                    let raw = &wb[start..end];
                    let open_end = raw.find('>').map_or(raw.len(), |x| x + 1);
                    let mut open = raw[..open_end].to_string();
                    if let Some(l) = local_id {
                        let shift = deleted.iter().filter(|d| **d < l).count();
                        if shift > 0 {
                            open = set_attr(&open, "localSheetId", &(l - shift).to_string());
                        }
                    }
                    let close = raw.rfind("</").unwrap_or(raw.len());
                    let mut body = xml::unescape(&raw[open_end..close]).into_owned();
                    for (from, to) in &renames {
                        body = formula::rename_sheet(&body, from, to);
                    }
                    out.push_str(&format!("{open}{}{}", escape(&body), &raw[close..]));
                }
                while i < toks.len() && toks[i].end() <= end {
                    i += 1;
                }
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&wb[last..]);
    out
}

fn shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some((s, e)) = next_element(xml, "si", pos) {
        // Phonetic runs (`rPh`) are reading aids, not the text.
        let body = &xml[s..e];
        let mut text = String::new();
        let mut skip = 0usize;
        let mut in_t = 0usize;
        for t in Lexer::new(body) {
            match t {
                Tok::Open {
                    name, empty: false, ..
                } if local(name) == "rPh" => skip += 1,
                Tok::Close { name, .. } if local(name) == "rPh" => skip = skip.saturating_sub(1),
                Tok::Open {
                    name, empty: false, ..
                } if local(name) == "t" => in_t += 1,
                Tok::Close { name, .. } if local(name) == "t" => in_t = in_t.saturating_sub(1),
                Tok::Text { raw, .. } if in_t > 0 && skip == 0 => {
                    text.push_str(&xml::unescape(raw))
                }
                _ => {}
            }
        }
        out.push(text);
        pos = e;
    }
    out
}

/// The next element with local name `name` at or after `from`.
fn next_element(xml: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    Lexer::at(xml, from).find_map(|t| match t {
        Tok::Open {
            name: n,
            start,
            empty,
            end,
            ..
        } if local(n) == name => Some((
            start,
            if empty {
                end
            } else {
                xml::element_end(xml, start)
            },
        )),
        _ => None,
    })
}

impl SheetPart {
    #[allow(clippy::too_many_arguments)]
    fn read(
        name: &str,
        part: String,
        xml: String,
        shared: &[String],
        styles: &Styles,
        date1904: bool,
        index: usize,
        keep: Keep,
    ) -> Result<SheetPart, Error> {
        let p = prefix_of(&xml, "worksheet");
        let data = next_element(&xml, "sheetData", 0)
            .ok_or_else(|| Error::Format(format!("sheet {name} has no cell data")))?;
        let mut rows = BTreeMap::new();
        let mut cells = BTreeMap::new();
        let mut model = Sheet::new(name);
        model.origin = Some(index);
        let mut masters: HashMap<String, (u32, u32, String)> = HashMap::new();
        let mut dependents: Vec<((u32, u32), String)> = Vec::new();
        let (mut row, mut col) = (0u32, 0u32);
        let mut pos = data.0;
        let body_end = data.1;
        let mut first = true;
        while let Some(t) = Lexer::at(&xml, pos).next() {
            if t.start() >= body_end {
                break;
            }
            pos = t.end();
            let Tok::Open {
                name: tag,
                attrs,
                start,
                empty,
                end,
            } = t
            else {
                continue;
            };
            if first {
                // The `<sheetData>` tag itself.
                first = false;
                if empty {
                    break;
                }
                continue;
            }
            match local(tag) {
                "row" => {
                    row = attr(attrs, "r")
                        .and_then(|v| v.parse::<u32>().ok())
                        .map(|r| r - 1)
                        .unwrap_or(if rows.is_empty() { 0 } else { row + 1 });
                    col = 0;
                    if keep == Keep::Values && model.cells.len() >= crate::READ_CELLS {
                        // Enough to show the sheet: count the rest by the last row's number.
                        let last = last_row(&xml[..body_end], &p).unwrap_or(row);
                        model.unread = last.saturating_sub(row) + 1;
                        break;
                    }
                    let kept: Vec<String> = xml::attrs(attrs)
                        .into_iter()
                        .filter(|(k, _)| *k != "r" && *k != "spans")
                        .map(|(k, v)| format!("{k}=\"{v}\""))
                        .collect();
                    rows.insert(row, kept.join(" "));
                }
                "c" => {
                    let at = attr(attrs, "r")
                        .and_then(|v| crate::model::parse_ref(&v))
                        .map(|(_, c)| c)
                        .unwrap_or(col);
                    col = at + 1;
                    let cend = if empty {
                        end
                    } else {
                        xml::element_end(&xml, start)
                    };
                    pos = cend;
                    let raw = &xml[start..cend];
                    let style = attr(attrs, "s").and_then(|v| v.parse::<u32>().ok());
                    let typ = attr(attrs, "t").map(|t| t.into_owned());
                    let (v, f, fattrs, inline) = cell_parts(raw);
                    let fmt = style.map(|s| styles.fmt(s)).unwrap_or_default();
                    let mut value = match typ.as_deref() {
                        Some("s") => v
                            .as_deref()
                            .and_then(|i| i.trim().parse::<usize>().ok())
                            .and_then(|i| shared.get(i))
                            .map(|s| Value::Text(s.clone()))
                            .unwrap_or_default(),
                        Some("str") => v.map(Value::Text).unwrap_or_default(),
                        Some("inlineStr") => inline.map(Value::Text).unwrap_or_default(),
                        Some("b") => Value::Bool(v.as_deref().map(str::trim) == Some("1")),
                        Some("e") => v.map(Value::Error).unwrap_or_default(),
                        Some("d") => v
                            .as_deref()
                            .and_then(|d| crate::model::date_to_serial(&d[..d.len().min(10)]))
                            .map(Value::Number)
                            .unwrap_or_default(),
                        _ => v
                            .as_deref()
                            .and_then(|n| n.trim().parse::<f64>().ok())
                            .map(Value::Number)
                            .unwrap_or_default(),
                    };
                    if date1904 {
                        if let (Value::Number(n), Fmt::Date | Fmt::DateTime) = (&value, fmt) {
                            value = Value::Number(n + 1462.0);
                        }
                    }
                    let shared_si = fattrs
                        .as_deref()
                        .filter(|a| attr(a, "t").as_deref() == Some("shared"))
                        .and_then(|a| attr(a, "si").map(|s| s.into_owned()));
                    let array = fattrs
                        .as_deref()
                        .is_some_and(|a| attr(a, "t").as_deref() == Some("array"));
                    let mut formula = f.filter(|f| !f.trim().is_empty());
                    if let Some(si) = &shared_si {
                        match &formula {
                            Some(text) => {
                                masters.insert(si.clone(), (row, at, text.clone()));
                            }
                            None => dependents.push(((row, at), si.clone())),
                        }
                    }
                    if array {
                        // Array formulas are left to the spreadsheet app.
                        formula = None;
                    }
                    let content = value != Value::Empty || formula.is_some() || shared_si.is_some();
                    if content {
                        model.cells.insert(
                            (row, at),
                            Cell {
                                value,
                                formula,
                                fmt,
                            },
                        );
                    }
                    if keep == Keep::Bytes {
                        cells.insert(
                            (row, at),
                            RawCell {
                                raw: raw.to_string(),
                                style,
                                shared: shared_si,
                                content,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        for ((r, c), si) in dependents {
            if let Some((mr, mc, text)) = masters.get(&si) {
                let f = formula::shift(text, r as i64 - *mr as i64, c as i64 - *mc as i64);
                if let Some(cell) = model.cells.get_mut(&(r, c)) {
                    cell.formula = Some(f);
                }
            }
        }
        Ok(SheetPart {
            name: name.to_string(),
            part,
            xml: if keep == Keep::Bytes {
                xml
            } else {
                String::new()
            },
            p,
            data,
            rows,
            cells,
            model,
        })
    }

    /// The part with its cell data rewritten for `new`. Unchanged cells keep their bytes.
    fn rewrite(&self, new: &Sheet, styles: &mut Styles, date1904: bool) -> String {
        let old = &self.model;
        let changed: BTreeSet<(u32, u32)> = old
            .cells
            .keys()
            .chain(new.cells.keys())
            .filter(|k| old.cells.get(k) != new.cells.get(k))
            .copied()
            .collect();
        // A shared formula keeps its text in one cell; when any cell of the group changes,
        // every cell of it is written with its own formula.
        let broken: BTreeSet<&str> = changed
            .iter()
            .filter_map(|k| self.cells.get(k)?.shared.as_deref())
            .collect();
        let p = &self.p;
        let mut row_keys: BTreeSet<u32> = self.rows.keys().copied().collect();
        row_keys.extend(new.cells.keys().map(|k| k.0));
        let mut out = String::new();
        for r in row_keys {
            let mut cols: BTreeSet<u32> = self
                .cells
                .range((r, 0)..=(r, u32::MAX))
                .map(|(k, _)| k.1)
                .collect();
            cols.extend(new.cells.range((r, 0)..=(r, u32::MAX)).map(|(k, _)| k.1));
            let attrs = self
                .rows
                .get(&r)
                .map(|a| format!(" {a}"))
                .unwrap_or_default();
            let attrs = attrs.trim_end();
            if cols.is_empty() {
                out.push_str(&format!("<{p}row r=\"{}\"{attrs}/>", r + 1));
                continue;
            }
            out.push_str(&format!("<{p}row r=\"{}\"{attrs}>", r + 1));
            for c in cols {
                let key = (r, c);
                let raw = self.cells.get(&key);
                let regroup = raw
                    .and_then(|x| x.shared.as_deref())
                    .is_some_and(|s| broken.contains(s));
                if !changed.contains(&key) && !regroup {
                    if let Some(raw) = raw {
                        out.push_str(&raw.raw);
                        continue;
                    }
                }
                let style = raw.and_then(|x| x.style);
                match new.cells.get(&key) {
                    Some(cell) => {
                        let s = styles.style_for(style, cell.fmt);
                        out.push_str(&cell_xml(p, key, s, cell, date1904));
                    }
                    None => {
                        // Cleared: the cell keeps its look, not its value.
                        if let Some(s) = style {
                            out.push_str(&format!("<{p}c r=\"{}\" s=\"{s}\"/>", cell_ref(r, c)));
                        } else if let Some(raw) = raw.filter(|x| !x.content) {
                            out.push_str(&raw.raw);
                        }
                    }
                }
            }
            out.push_str(&format!("</{p}row>"));
        }
        let (s0, s1) = self.data;
        let mut xml = format!(
            "{}<{p}sheetData>{out}</{p}sheetData>{}",
            &self.xml[..s0],
            &self.xml[s1..]
        );
        xml = set_dimension(&xml, new);
        xml
    }
}

/// `(value, formula, formula attributes, inline string)` of a `<c>` element.
fn cell_parts(
    raw: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let (mut v, mut f, mut fa, mut inline) = (None, None, None, None);
    let mut pos = 0;
    let toks: Vec<Tok> = Lexer::new(raw).collect();
    while pos < toks.len() {
        if let Tok::Open {
            name,
            attrs,
            start,
            empty,
            ..
        } = toks[pos]
        {
            match local(name) {
                "v" if !empty => {
                    v = Some(xml::text_of(&raw[start..xml::element_end(raw, start)], "v"))
                }
                "f" => {
                    fa = Some(attrs.to_string());
                    f = if empty {
                        Some(String::new())
                    } else {
                        Some(xml::text_of(&raw[start..xml::element_end(raw, start)], "f"))
                    };
                }
                "is" if !empty => {
                    let body = &raw[start..xml::element_end(raw, start)];
                    inline = Some(xml::text_of(body, "t"));
                }
                _ => {}
            }
        }
        pos += 1;
    }
    (
        v,
        f.filter(|s| !s.is_empty())
            .or(if fa.is_some() {
                Some(String::new())
            } else {
                None
            })
            .filter(|s| !s.is_empty()),
        fa,
        inline,
    )
}

fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn cell_xml(
    p: &str,
    (r, c): (u32, u32),
    style: Option<u32>,
    cell: &Cell,
    date1904: bool,
) -> String {
    let at = cell_ref(r, c);
    let s = style.map(|s| format!(" s=\"{s}\"")).unwrap_or_default();
    let value = match (&cell.value, cell.fmt, date1904) {
        (Value::Number(n), Fmt::Date | Fmt::DateTime, true) => Value::Number(n - 1462.0),
        (v, _, _) => v.clone(),
    };
    let f = cell
        .formula
        .as_ref()
        .map(|f| format!("<{p}f>{}</{p}f>", escape(f)))
        .unwrap_or_default();
    match (&value, cell.formula.is_some()) {
        (Value::Empty, _) => format!("<{p}c r=\"{at}\"{s}>{f}</{p}c>"),
        (Value::Number(n), _) => format!("<{p}c r=\"{at}\"{s}>{f}<{p}v>{}</{p}v></{p}c>", number_text(*n)),
        (Value::Bool(b), _) => format!("<{p}c r=\"{at}\"{s} t=\"b\">{f}<{p}v>{}</{p}v></{p}c>", u8::from(*b)),
        (Value::Error(e), _) => format!("<{p}c r=\"{at}\"{s} t=\"e\">{f}<{p}v>{}</{p}v></{p}c>", escape(e)),
        (Value::Text(t), true) => format!("<{p}c r=\"{at}\"{s} t=\"str\">{f}<{p}v>{}</{p}v></{p}c>", escape(t)),
        (Value::Text(t), false) => format!(
            "<{p}c r=\"{at}\"{s} t=\"inlineStr\"><{p}is><{p}t xml:space=\"preserve\">{}</{p}t></{p}is></{p}c>",
            escape(t)
        ),
    }
}

fn set_dimension(xml: &str, sheet: &Sheet) -> String {
    for t in Lexer::new(xml) {
        if let Tok::Open {
            name, start, end, ..
        } = t
        {
            if local(name) == "dimension" {
                let raw = set_attr(&xml[start..end], "ref", &sheet.range());
                return format!("{}{raw}{}", &xml[..start], &xml[end..]);
            }
            if local(name) == "sheetData" {
                break;
            }
        }
    }
    xml.to_string()
}

/// A new sheet's part. Its first row is bold when it reads as a header, and its columns are
/// as wide as their text.
fn new_sheet_xml(sheet: &Sheet, styles: &mut Styles, date1904: bool) -> String {
    let (rows, cols) = sheet.size();
    let header = rows > 1
        && (0..cols).all(|c| {
            matches!(
                sheet.get(0, c).map(|x| &x.value),
                Some(Value::Text(_)) | None
            )
        })
        && (0..cols).any(|c| sheet.get(0, c).is_some());
    let bold = if header { styles.bold() } else { None };
    let mut widths: Vec<usize> = vec![0; cols as usize];
    for ((_, c), cell) in &sheet.cells {
        let w = cell.display().chars().count();
        if let Some(x) = widths.get_mut(*c as usize) {
            *x = (*x).max(w);
        }
    }
    let mut data = String::new();
    for r in 0..rows {
        let cells: Vec<(&(u32, u32), &Cell)> = sheet.cells.range((r, 0)..=(r, u32::MAX)).collect();
        if cells.is_empty() {
            continue;
        }
        data.push_str(&format!("<row r=\"{}\">", r + 1));
        for (k, cell) in cells {
            let base = if r == 0 { bold } else { None };
            let s = styles.style_for(base, cell.fmt);
            data.push_str(&cell_xml("", *k, s, cell, date1904));
        }
        data.push_str("</row>");
    }
    let cols_xml = if widths.iter().any(|w| *w > 8) {
        let list: String = widths
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let width = (*w as f64 * 1.1 + 2.0).clamp(8.43, 60.0);
                format!(
                    "<col min=\"{n}\" max=\"{n}\" width=\"{width:.2}\" customWidth=\"1\"/>",
                    n = i + 1
                )
            })
            .collect();
        format!("<cols>{list}</cols>")
    } else {
        String::new()
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><dimension ref="{}"/><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/>{cols_xml}<sheetData>{data}</sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#,
        sheet.range()
    )
}

// ---- styles ------------------------------------------------------------------------------------

/// The workbook's cell formats: how each style shows a number, and new styles for cells that
/// need one (a percentage, a date, a bold header).
struct Styles {
    part: Option<String>,
    xml: String,
    p: String,
    fmts: Vec<Fmt>,
    /// Each `<xf>` of `cellXfs`, raw.
    xfs: Vec<String>,
    codes: HashMap<u32, String>,
    made: HashMap<(Option<u32>, u32), u32>,
    bold: Option<Option<u32>>,
    dirty: bool,
}

impl Styles {
    fn read(part: Option<String>, pkg: &Package) -> Styles {
        let xml = part
            .as_deref()
            .and_then(|p| pkg.text_opt(p))
            .unwrap_or_default();
        let p = prefix_of(&xml, "styleSheet");
        let mut codes = HashMap::new();
        for t in Lexer::new(&xml) {
            if let Tok::Open { name, attrs, .. } = t {
                if local(name) == "numFmt" {
                    if let (Some(id), Some(code)) =
                        (attr(attrs, "numFmtId"), attr(attrs, "formatCode"))
                    {
                        if let Ok(id) = id.parse() {
                            codes.insert(id, code.into_owned());
                        }
                    }
                }
            }
        }
        let mut xfs = Vec::new();
        let mut fmts = Vec::new();
        if let Some((s, e)) = next_element(&xml, "cellXfs", 0) {
            let body = &xml[s..e];
            let mut depth = 0usize;
            let mut pos = 0;
            let toks: Vec<Tok> = Lexer::new(body).collect();
            while pos < toks.len() {
                match toks[pos] {
                    Tok::Open {
                        name,
                        attrs,
                        start,
                        empty,
                        end,
                    } => {
                        if depth == 1 && local(name) == "xf" {
                            let xend = if empty {
                                end
                            } else {
                                xml::element_end(body, start)
                            };
                            xfs.push(body[start..xend].to_string());
                            let id: u32 = attr(attrs, "numFmtId")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(0);
                            fmts.push(fmt_of(id, codes.get(&id).map(String::as_str)));
                            while pos < toks.len() && toks[pos].end() <= xend {
                                pos += 1;
                            }
                            continue;
                        }
                        if !empty {
                            depth += 1;
                        }
                    }
                    Tok::Close { .. } => depth = depth.saturating_sub(1),
                    _ => {}
                }
                pos += 1;
            }
        }
        Styles {
            part,
            xml,
            p,
            fmts,
            xfs,
            codes,
            made: HashMap::new(),
            bold: None,
            dirty: false,
        }
    }

    fn fmt(&self, s: u32) -> Fmt {
        self.fmts.get(s as usize).copied().unwrap_or_default()
    }

    /// The style for a cell that had `base` and now shows numbers as `fmt`.
    fn style_for(&mut self, base: Option<u32>, fmt: Fmt) -> Option<u32> {
        let current = base.map(|b| self.fmt(b)).unwrap_or_default();
        if current == fmt || fmt == Fmt::General || self.part.is_none() {
            return base;
        }
        let id = self.num_fmt_id(fmt);
        if let Some(s) = self.made.get(&(base, id)) {
            return Some(*s);
        }
        let template = base
            .and_then(|b| self.xfs.get(b as usize).cloned())
            .or_else(|| self.xfs.first().cloned())
            .unwrap_or_else(|| {
                format!(
                    "<{}xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>",
                    self.p
                )
            });
        let xf = set_attr(
            &set_attr(&template, "numFmtId", &id.to_string()),
            "applyNumberFormat",
            "1",
        );
        let s = self.push_xf(xf)?;
        self.fmts.push(fmt);
        self.made.insert((base, id), s);
        Some(s)
    }

    /// A bold style (for a header row), made once.
    fn bold(&mut self) -> Option<u32> {
        if let Some(b) = self.bold {
            return b;
        }
        let made = self.make_bold();
        self.bold = Some(made);
        made
    }

    fn make_bold(&mut self) -> Option<u32> {
        // An existing style that is only bold.
        let (fs, fe) = next_element(&self.xml, "fonts", 0)?;
        let fonts = self.xml[fs..fe].to_string();
        let mut list = Vec::new();
        let mut pos = 0;
        while let Some((s, e)) = next_element(&fonts, "font", pos) {
            list.push(fonts[s..e].to_string());
            pos = e;
        }
        let first = list.first()?.clone();
        let bold_font = list
            .iter()
            .position(|f| f.contains("<b/>") || f.contains(&format!("<{}b/>", self.p)));
        let font_id = match bold_font {
            Some(i) => i,
            None => {
                let open_end = first.find('>')? + 1;
                let font = if first.ends_with("/>") {
                    format!("<{p}font><{p}b/></{p}font>", p = self.p)
                } else {
                    format!("{}<{}b/>{}", &first[..open_end], self.p, &first[open_end..])
                };
                let new = insert_before_close(&fonts, &format!("{}fonts", self.p), &font)?;
                let new = set_attr(
                    &new[..new.find('>')? + 1],
                    "count",
                    &(list.len() + 1).to_string(),
                ) + &new[new.find('>')? + 1..];
                self.xml = format!("{}{new}{}", &self.xml[..fs], &self.xml[fe..]);
                self.dirty = true;
                list.len()
            }
        };
        let base = self.xfs.first().cloned().unwrap_or_else(|| {
            format!(
                "<{}xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>",
                self.p
            )
        });
        let xf = set_attr(
            &set_attr(&base, "fontId", &font_id.to_string()),
            "applyFont",
            "1",
        );
        let s = self.push_xf(xf)?;
        self.fmts.push(Fmt::General);
        Some(s)
    }

    fn push_xf(&mut self, xf: String) -> Option<u32> {
        let (s, e) = next_element(&self.xml, "cellXfs", 0)?;
        let body = &self.xml[s..e];
        let new = insert_before_close(body, &format!("{}cellXfs", self.p), &xf)?;
        let open_end = new.find('>')? + 1;
        let count = self.xfs.len() + 1;
        let new = format!(
            "{}{}",
            set_attr(&new[..open_end], "count", &count.to_string()),
            &new[open_end..]
        );
        self.xml = format!("{}{new}{}", &self.xml[..s], &self.xml[e..]);
        self.xfs.push(xf);
        self.dirty = true;
        Some((count - 1) as u32)
    }

    fn num_fmt_id(&mut self, fmt: Fmt) -> u32 {
        let code = match fmt {
            Fmt::General => return 0,
            Fmt::Percent(0) => return 9,
            Fmt::Percent(2) => return 10,
            Fmt::Decimals(0) => return 1,
            Fmt::Decimals(2) => return 2,
            Fmt::Grouped(0) => return 3,
            Fmt::Grouped(2) => return 4,
            Fmt::DateTime => return 22,
            Fmt::Date => "yyyy-mm-dd".to_string(),
            Fmt::Percent(d) => format!("0.{}%", "0".repeat(d as usize)),
            Fmt::Decimals(d) => format!("0.{}", "0".repeat(d as usize)),
            Fmt::Padded(d) => "0".repeat(d as usize),
            Fmt::Grouped(d) => format!("#,##0.{}", "0".repeat(d as usize)),
        };
        if let Some((id, _)) = self.codes.iter().find(|(_, c)| **c == code) {
            return *id;
        }
        let id = self.codes.keys().copied().max().unwrap_or(163).max(163) + 1;
        let el = format!(
            "<{}numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
            self.p,
            escape(&code)
        );
        if let Some((s, e)) = next_element(&self.xml, "numFmts", 0) {
            let body = &self.xml[s..e];
            let new = if body.ends_with("/>") {
                format!("<{p}numFmts count=\"1\">{el}</{p}numFmts>", p = self.p)
            } else {
                let new = insert_before_close(body, &format!("{}numFmts", self.p), &el)
                    .unwrap_or_else(|| body.to_string());
                let open_end = new.find('>').map_or(0, |i| i + 1);
                format!(
                    "{}{}",
                    set_attr(
                        &new[..open_end],
                        "count",
                        &(self.codes.len() + 1).to_string()
                    ),
                    &new[open_end..]
                )
            };
            self.xml = format!("{}{new}{}", &self.xml[..s], &self.xml[e..]);
        } else if let Some(open) = Lexer::new(&self.xml).find_map(|t| match t {
            Tok::Open { name, end, .. } if local(name) == "styleSheet" => Some(end),
            _ => None,
        }) {
            self.xml.insert_str(
                open,
                &format!("<{p}numFmts count=\"1\">{el}</{p}numFmts>", p = self.p),
            );
        }
        self.codes.insert(id, code);
        self.dirty = true;
        id
    }

    fn changed(&self) -> Option<(String, String)> {
        if !self.dirty {
            return None;
        }
        Some((self.part.clone()?, self.xml.clone()))
    }
}

/// How a number format shows numbers. Built-in ids first, then the format code.
fn fmt_of(id: u32, code: Option<&str>) -> Fmt {
    match id {
        1 => return Fmt::Decimals(0),
        2 => return Fmt::Decimals(2),
        3 | 37 | 38 => return Fmt::Grouped(0),
        4 | 39 | 40 => return Fmt::Grouped(2),
        9 => return Fmt::Percent(0),
        10 => return Fmt::Percent(2),
        14..=17 => return Fmt::Date,
        22 => return Fmt::DateTime,
        _ => {}
    }
    let Some(code) = code else {
        return Fmt::General;
    };
    // The positive section, without quoted text, escapes and [colour] or [locale] tags.
    let first = code.split(';').next().unwrap_or("");
    let mut clean = String::new();
    let mut chars = first.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                for d in chars.by_ref() {
                    if d == '"' {
                        break;
                    }
                }
            }
            '[' => {
                for d in chars.by_ref() {
                    if d == ']' {
                        break;
                    }
                }
            }
            '\\' | '_' | '*' => {
                chars.next();
            }
            c => clean.push(c.to_ascii_lowercase()),
        }
    }
    let decimals = clean
        .split_once('.')
        .map(|(_, d)| d.chars().take_while(|c| *c == '0' || *c == '#').count() as u8)
        .unwrap_or(0);
    // `#,##0.00 USD` has a d and is no date.
    if !clean.contains('#') && (clean.contains('y') || clean.contains('d')) {
        return if clean.contains('h') {
            Fmt::DateTime
        } else {
            Fmt::Date
        };
    }
    if clean.contains('%') {
        return Fmt::Percent(decimals);
    }
    if clean.len() > 1 && clean.bytes().all(|b| b == b'0') {
        return Fmt::Padded(clean.len().min(30) as u8);
    }
    if clean.contains('0') || clean.contains('#') {
        return if clean.contains(',') {
            Fmt::Grouped(decimals)
        } else {
            Fmt::Decimals(decimals)
        };
    }
    Fmt::General
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sheet_of(c: &Content, i: usize) -> &Sheet {
        let Content::Sheet(b) = c else { panic!() };
        &b.sheets[i]
    }

    /// A sheet of `rows` rows of three numbers, and a second small sheet.
    fn large_book(rows: u32) -> Vec<u8> {
        let mut big = Sheet::new("Data");
        for r in 0..rows {
            for c in 0..3 {
                big.cells.insert(
                    (r, c),
                    crate::model::Cell {
                        value: Value::Number(f64::from(r * 3 + c)),
                        ..Default::default()
                    },
                );
            }
        }
        let mut small = Sheet::new("Notes");
        small.cells.insert(
            (0, 0),
            crate::model::Cell {
                value: Value::Text("hello".into()),
                ..Default::default()
            },
        );
        Xlsx.create(&Content::Sheet(Workbook {
            sheets: vec![big, small],
            ..Workbook::default()
        }))
        .unwrap()
    }

    #[test]
    fn a_large_sheet_reads_its_start_and_counts_the_rest_but_an_edit_sees_all() {
        let rows = crate::READ_CELLS as u32 / 3 + 500;
        let bytes = large_book(rows);
        let read = Xlsx.read(&bytes).unwrap();
        let data = sheet_of(&read, 0);
        let (kept, _) = data.size();
        assert!(data.cells.len() >= crate::READ_CELLS);
        assert!(data.cells.len() < crate::READ_CELLS + 3);
        assert_eq!(kept + data.unread, rows, "every row is read or counted");
        assert_eq!(sheet_of(&read, 1).unread, 0);
        assert_eq!(
            sheet_of(&read, 1).get(0, 0).unwrap().value,
            Value::Text("hello".into())
        );
        // An edit of the last row works on the whole file, and keeps every row.
        let last = format!("A{rows}");
        let edited = Xlsx
            .edit(
                &bytes,
                &Edit::parse_all(&json!([{"cell": last, "value": "edited"}])).unwrap(),
            )
            .unwrap();
        let mut whole = Book::read(Package::read(&edited).unwrap(), Keep::Bytes).unwrap();
        let data = &whole.sheets.remove(0).model;
        assert_eq!(data.size().0, rows);
        assert_eq!(data.unread, 0);
        assert_eq!(
            data.get(rows - 1, 0).unwrap().value,
            Value::Text("edited".into())
        );
    }

    #[test]
    fn creates_reads_and_edits_in_place() {
        let mut s = Sheet::new("Sales");
        crate::model::apply_sheet(
            &mut Workbook {
                sheets: vec![],
                ..Workbook::default()
            },
            &[],
        )
        .unwrap();
        let mut book = Workbook {
            sheets: vec![Sheet::new("Sales")],
            ..Workbook::default()
        };
        crate::model::apply_sheet(
            &mut book,
            &Edit::parse_all(&json!([{"cell": "A1", "rows": [["Region", "Q1", "Share"], ["North", 120, "60%"], ["South", 80, "40%"], ["Total", "=SUM(B2:B3)"]]}])).unwrap(),
        )
        .unwrap();
        s.cells = book.sheets[0].cells.clone();
        let bytes = Xlsx
            .create(&Content::Sheet(Workbook {
                sheets: vec![s],
                ..Workbook::default()
            }))
            .unwrap();
        let read = Xlsx.read(&bytes).unwrap();
        let sh = sheet_of(&read, 0);
        assert_eq!(sh.name, "Sales");
        assert_eq!(sh.get(3, 1).unwrap().value, Value::Number(200.0));
        assert_eq!(sh.get(3, 1).unwrap().formula.as_deref(), Some("SUM(B2:B3)"));
        assert_eq!(
            sh.get(1, 2).unwrap().display(),
            "60%",
            "a typed percentage keeps its look"
        );

        let edits = Edit::parse_all(&json!([
            {"cell": "B2", "value": 150},
            {"add_sheet": "Summary", "rows": [["Best", "=Sales!A2"], ["Total", "=Sales!B4"]]}
        ]))
        .unwrap();
        let edited = Xlsx.edit(&bytes, &edits).unwrap();
        let read = Xlsx.read(&edited).unwrap();
        assert_eq!(
            sheet_of(&read, 0).get(3, 1).unwrap().value,
            Value::Number(230.0)
        );
        assert_eq!(
            sheet_of(&read, 1).get(1, 1).unwrap().value,
            Value::Number(230.0)
        );
        let pkg = Package::read(&edited).unwrap();
        let wb = pkg.text("xl/workbook.xml").unwrap();
        assert!(
            wb.contains("name=\"Summary\"") && wb.contains("fullCalcOnLoad=\"1\""),
            "{wb}"
        );
        assert!(pkg
            .text("[Content_Types].xml")
            .unwrap()
            .contains("/xl/worksheets/sheet2.xml"));

        let renamed = Xlsx
            .edit(
                &edited,
                &Edit::parse_all(&json!([{"rename_sheet": "Sales", "to": "Q1 Sales"}])).unwrap(),
            )
            .unwrap();
        let read = Xlsx.read(&renamed).unwrap();
        assert_eq!(
            sheet_of(&read, 1).get(1, 1).unwrap().formula.as_deref(),
            Some("'Q1 Sales'!B4")
        );
        let refused = Xlsx.edit(
            &renamed,
            &Edit::parse_all(&json!([{"delete_sheet": "Q1 Sales"}])).unwrap(),
        );
        assert!(refused.unwrap_err().to_string().contains("Summary!B1"));
    }

    /// A workbook as Excel writes it: shared strings, styles, a shared formula, a merged
    /// range and a styled empty cell. An edit changes one cell and nothing else.
    #[test]
    fn an_edit_keeps_what_it_does_not_touch() {
        let mut p = template();
        p.set("xl/workbook.xml", format!(r#"<?xml version="1.0"?><workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId9"/></sheets><definedNames><definedName name="_xlnm.Print_Area" localSheetId="0">Data!$A$1:$C$4</definedName></definedNames><calcPr calcId="1"/></workbook>"#));
        p.set("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/data.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/></Relationships>"#);
        p.set("xl/sharedStrings.xml", r#"<sst><si><t>Item</t></si><si><r><t>Pr</t></r><r><t>ice</t></r><rPh><t>x</t></rPh></si><si><t>Pen</t></si></sst>"#);
        p.set("xl/calcChain.xml", "<calcChain/>");
        p.set("xl/styles.xml", format!(r#"<styleSheet xmlns="{NS_MAIN}"><numFmts count="1"><numFmt numFmtId="164" formatCode="&quot;$&quot;#,##0.00"/></numFmts><fonts count="1"><font><sz val="11"/></font></fonts><cellXfs count="2"><xf numFmtId="0" fontId="0"/><xf numFmtId="164" fontId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#));
        let sheet = format!(
            r#"<worksheet xmlns="{NS_MAIN}"><dimension ref="A1:C3"/><cols><col min="1" max="1" width="30" customWidth="1"/></cols><sheetData><row r="1" spans="1:3" ht="20" customHeight="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" s="1"/></row><row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2" s="1"><v>2.5</v></c><c r="C2"><f t="shared" ref="C2:C3" si="0">B2*2</f><v>5</v></c></row><row r="3"><c r="B3" s="1"><v>4</v></c><c r="C3"><f t="shared" si="0"/><v>8</v></c></row></sheetData><mergeCells count="1"><mergeCell ref="A3:A4"/></mergeCells></worksheet>"#
        );
        p.set("xl/worksheets/data.xml", sheet.clone());
        p.set(
            "[Content_Types].xml",
            p.text("[Content_Types].xml").unwrap().replace(
                "</Types>",
                "<Override PartName=\"/xl/calcChain.xml\" ContentType=\"x\"/></Types>",
            ),
        );
        let bytes = p.write().unwrap();

        let read = Xlsx.read(&bytes).unwrap();
        let sh = sheet_of(&read, 0);
        assert_eq!(
            sh.get(0, 1).unwrap().value,
            Value::Text("Price".into()),
            "phonetic runs are not text"
        );
        assert_eq!(sh.get(1, 1).unwrap().display(), "2.50");
        assert_eq!(
            sh.get(2, 2).unwrap().formula.as_deref(),
            Some("B3*2"),
            "a shared formula reaches its cells"
        );

        let out = Xlsx
            .edit(
                &bytes,
                &Edit::parse_all(&json!([{"cell": "B3", "value": 10}])).unwrap(),
            )
            .unwrap();
        let pkg = Package::read(&out).unwrap();
        let x = pkg.text("xl/worksheets/data.xml").unwrap();
        assert!(
            x.contains(r#"<row r="1" ht="20" customHeight="1"><c r="A1" t="s"><v>0</v></c>"#),
            "{x}"
        );
        assert!(
            x.contains(r#"<c r="C1" s="1"/>"#),
            "a styled empty cell stays"
        );
        assert!(
            x.contains(r#"<c r="B3" s="1"><v>10</v></c>"#),
            "the edited cell keeps its style: {x}"
        );
        assert!(
            x.contains(r#"<c r="C3"><f>B3*2</f><v>20</v></c>"#),
            "the shared group is written out: {x}"
        );
        assert!(x.contains(r#"<c r="C2"><f>B2*2</f><v>5</v></c>"#), "{x}");
        assert!(
            x.contains("<cols><col min=\"1\" max=\"1\" width=\"30\" customWidth=\"1\"/></cols>")
        );
        assert!(x.contains("<mergeCell ref=\"A3:A4\"/>"));
        assert!(!pkg.has("xl/calcChain.xml"));
        assert!(!pkg
            .text("[Content_Types].xml")
            .unwrap()
            .contains("calcChain"));
        assert!(pkg
            .text("xl/workbook.xml")
            .unwrap()
            .contains(r#"<calcPr calcId="1" fullCalcOnLoad="1"/>"#));
        assert_eq!(
            pkg.text("xl/sharedStrings.xml").unwrap(),
            p.text("xl/sharedStrings.xml").unwrap()
        );

        let renamed = Xlsx
            .edit(
                &bytes,
                &Edit::parse_all(&json!([{"rename_sheet": "Data", "to": "My Data"}])).unwrap(),
            )
            .unwrap();
        let wb = Package::read(&renamed)
            .unwrap()
            .text("xl/workbook.xml")
            .unwrap();
        assert!(wb.contains("'My Data'!$A$1:$C$4"), "{wb}");
    }

    #[test]
    fn number_formats() {
        assert_eq!(fmt_of(164, Some("\"$\"#,##0.00")), Fmt::Grouped(2));
        assert_eq!(fmt_of(165, Some("dd/mm/yyyy")), Fmt::Date);
        assert_eq!(fmt_of(166, Some("0.0%")), Fmt::Percent(1));
        assert_eq!(fmt_of(167, Some("[Red]0.000;-0")), Fmt::Decimals(3));
        assert_eq!(fmt_of(168, Some("@")), Fmt::General);
        assert_eq!(fmt_of(169, Some("#,##0.00 USD")), Fmt::Grouped(2));
        assert_eq!(fmt_of(170, Some("0000")), Fmt::Padded(4));
        assert_eq!(fmt_of(171, Some("0")), Fmt::Decimals(0));
        let shown = |n, digits| crate::model::Cell {
            value: Value::Number(n),
            fmt: Fmt::Padded(digits),
            ..Default::default()
        };
        assert_eq!(shown(42.0, 4).display(), "0042");
        assert_eq!(shown(-7.0, 3).display(), "-007");
        assert_eq!(shown(12345.0, 4).display(), "12345");
    }

    #[test]
    fn embedded_charts_use_live_cells_and_survive_edits() {
        let mut book = Workbook {
            sheets: vec![Sheet::new("Sales")],
            ..Workbook::default()
        };
        apply_sheet(
            &mut book,
            &Edit::parse_all(
                &json!([{"cell":"A1","rows":[["Region","Q1"],["North",120],["South",80]]}]),
            )
            .unwrap(),
        )
        .unwrap();
        let bytes = Xlsx.create(&Content::Sheet(book)).unwrap();
        let mut p = Package::read(&bytes).unwrap();
        let sheet = p
            .text("xl/worksheets/sheet1.xml")
            .unwrap()
            .replace("</worksheet>", "<drawing r:id=\"rId9\"/></worksheet>");
        p.set("xl/worksheets/sheet1.xml", sheet);
        p.set("xl/worksheets/_rels/sheet1.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#);
        p.set("xl/drawings/drawing1.xml", r#"<xdr:wsDr xmlns:xdr="x" xmlns:c="c" xmlns:r="r"><xdr:twoCellAnchor><xdr:graphicFrame><c:chart r:id="rId1"/></xdr:graphicFrame></xdr:twoCellAnchor><xdr:oneCellAnchor><xdr:graphicFrame><c:chart r:id="rId2"/></xdr:graphicFrame></xdr:oneCellAnchor></xdr:wsDr>"#);
        p.set("xl/drawings/_rels/drawing1.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart2.xml"/></Relationships>"#);
        p.set("xl/charts/chart1.xml", r#"<c:chartSpace xmlns:c="c"><c:chart><c:title><c:tx><c:rich><a:p xmlns:a="a"><a:r><a:t>Quarterly sales</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:tx><c:v>Q1</c:v></c:tx><c:cat><c:strRef><c:f>Sales!$A$2:$A$3</c:f><c:strCache><c:pt idx="0"><c:v>stale</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Sales!$B$2:$B$3</c:f><c:numCache><c:pt idx="0"><c:v>999</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#);
        p.set("xl/charts/chart2.xml", r#"<c:chartSpace xmlns:c="c"><c:chart><c:title><c:tx><c:v>Radar</c:v></c:tx></c:title><c:plotArea><c:radarChart><c:ser><c:val><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser></c:radarChart></c:plotArea></c:chart></c:chartSpace>"#);
        p.set("xl/vbaProject.bin", b"macro bytes".to_vec());
        let bytes = p.write().unwrap();

        let Content::Sheet(read) = Xlsx.read(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(read.charts.len(), 2, "warnings: {:?}", read.chart_warnings);
        assert_eq!(read.charts[0].title, "Quarterly sales");
        assert_eq!(read.charts[0].kind, ChartKind::Column);
        assert_eq!(read.charts[0].series[0].categories, ["North", "South"]);
        assert_eq!(
            read.charts[0].series[0].values,
            [120.0, 80.0],
            "live cells beat stale caches"
        );
        assert_eq!(read.charts[1].kind, ChartKind::Unsupported);

        let edited = Xlsx
            .edit(
                &bytes,
                &Edit::parse_all(&json!([{"cell":"B2","value":150}])).unwrap(),
            )
            .unwrap();
        let pkg = Package::read(&edited).unwrap();
        assert_eq!(
            pkg.get("xl/vbaProject.bin"),
            Some(b"macro bytes".as_slice())
        );
        assert_eq!(
            pkg.text("xl/charts/chart1.xml").unwrap(),
            p.text("xl/charts/chart1.xml").unwrap()
        );
        assert_eq!(
            pkg.text("xl/charts/chart2.xml").unwrap(),
            p.text("xl/charts/chart2.xml").unwrap()
        );
        let Content::Sheet(read) = Xlsx.read(&edited).unwrap() else {
            panic!()
        };
        assert_eq!(read.charts[0].series[0].values, [150.0, 80.0]);
    }

    #[test]
    fn chart_cache_wins_when_live_range_is_partial() {
        let mut sheet = Sheet::new("Data");
        sheet.cells.insert(
            (0, 0),
            Cell {
                value: Value::Number(7.0),
                ..Cell::default()
            },
        );
        sheet.unread = 2;
        let raw = r#"<c:chartSpace xmlns:c="c"><c:chart><c:plotArea><c:lineChart><c:ser><c:val><c:numRef><c:f>Data!$A$1:$A$3</c:f><c:numCache><c:pt idx="0"><c:v>7</c:v></c:pt><c:pt idx="1"><c:v>80</c:v></c:pt><c:pt idx="2"><c:v>9</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:lineChart></c:plotArea></c:chart></c:chartSpace>"#;
        let chart = parse_chart(raw, "Data", &[sheet]).unwrap();
        assert_eq!(chart.series[0].values, [7.0, 80.0, 9.0]);

        let unsupported = raw.replace("lineChart", "radarChart");
        assert_eq!(
            parse_chart(&unsupported, "Data", &[]).unwrap().kind,
            ChartKind::Unsupported
        );
    }

    #[test]
    fn chart_sampling_preserves_bucket_spikes_and_alignment() {
        let mut series = ChartSeries {
            name: "Signal".into(),
            categories: (0..5000).map(|i| format!("P{i}")).collect(),
            values: vec![0.0; 5000],
            x_values: (0..5000).map(|i| i as f64).collect(),
        };
        series.values[1234] = 10_000.0;
        series.values[3456] = -8_000.0;
        sample_series(&mut series, 1000);
        assert!(series.values.len() <= 1000);
        assert!(series.values.contains(&10_000.0));
        assert!(series.values.contains(&-8_000.0));
        assert_eq!(series.values.len(), series.categories.len());
        assert_eq!(series.values.len(), series.x_values.len());
        let high = series.values.iter().position(|v| *v == 10_000.0).unwrap();
        assert_eq!(series.categories[high], "P1234");
        assert_eq!(series.x_values[high], 1234.0);
    }
}
