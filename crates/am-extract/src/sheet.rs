//! Rows for table imports (AD-30, R40): csv and tsv through the csv crate
//! after text decoding, and xlsx through calamine's xlsx reader only
//! (docs/crate-notes/calamine.md). calamine 0.40.0 has no feature that
//! switches its xls, xlsb and ods readers off, so the input is checked here
//! first: it must be a zip package holding `xl/workbook.xml` (an xlsx), and
//! it must pass the archive caps, before `calamine::Xlsx::new` sees it. The
//! auto-detecting opener is never called. Cells come back as their text;
//! nothing is cleaned or converted (a seat's job).

use std::collections::BTreeMap;
use std::io::Cursor;

use calamine::Reader;

use crate::{Deadline, ExtractCaps, Output, Refusal, Sheet, archive, text};

pub(crate) fn delimited(
    input: &[u8],
    delimiter: u8,
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Output, Refusal> {
    let (decoded, _) = text::decode(input, caps)?;
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(decoded.as_bytes());
    let mut rows = Vec::new();
    let mut budget = Budget::new(caps);
    budget.sheet("")?;
    for record in reader.records() {
        deadline.check()?;
        let record = record.map_err(|_| Refusal::Unreadable {
            reason: format!("row {} could not be read", budget.rows + 1),
        })?;
        budget.row()?;
        let mut row = Vec::with_capacity(record.len());
        for field in record.iter() {
            budget.cell(field.len())?;
            row.push(field.to_string());
        }
        rows.push(row);
    }
    Ok(Output::Sheets(vec![Sheet {
        name: String::new(),
        rows,
    }]))
}

/// The magic bytes of a zip's first local header.
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

pub(crate) fn xlsx(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Output, Refusal> {
    if !input.starts_with(ZIP_MAGIC) {
        return Err(Refusal::NotXlsx);
    }
    let names = archive::check(input, caps, deadline).map_err(|e| match e {
        Refusal::Unreadable { .. } => Refusal::NotXlsx,
        other => other,
    })?;
    if !names.iter().any(|n| n == "xl/workbook.xml") {
        return Err(Refusal::NotXlsx);
    }
    // The library's error text can quote the file, so it is not kept.
    let unreadable = |_: calamine::XlsxError| Refusal::Unreadable {
        reason: "the workbook could not be read".into(),
    };
    let mut book = calamine::Xlsx::new(Cursor::new(input)).map_err(unreadable)?;
    // Cells are streamed (never `worksheet_range`, which allocates the
    // whole rectangle a sheet claims), placed by position, and every cell,
    // padding included, counts against the byte limit and every row
    // against the row limit.
    let mut sheets = Vec::new();
    let mut budget = Budget::new(caps);
    for name in book.sheet_names() {
        deadline.check()?;
        budget.sheet(&name)?;
        let mut cells: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
        let mut reader = book.worksheet_cells_reader(&name).map_err(unreadable)?;
        while let Some(cell) = reader.next_cell().map_err(unreadable)? {
            deadline.check()?;
            let (row, col) = cell.get_position();
            let value = calamine::Data::from(cell.get_value().clone()).to_string();
            budget.cell(value.len())?;
            cells.entry(row).or_default().insert(col, value);
        }
        let mut rows = Vec::new();
        if let (Some(first), Some(last)) = (cells.keys().next(), cells.keys().next_back()) {
            let (first, last) = (*first, *last);
            for r in first..=last {
                deadline.check()?;
                budget.row()?;
                let mut row = Vec::new();
                if let Some(line) = cells.remove(&r) {
                    let width = line.keys().next_back().map_or(0, |c| c + 1);
                    let mut line = line;
                    for c in 0..width {
                        match line.remove(&c) {
                            Some(v) => row.push(v),
                            None => {
                                budget.cell(0)?;
                                row.push(String::new());
                            }
                        }
                    }
                }
                rows.push(row);
            }
        }
        sheets.push(Sheet { name, rows });
    }
    Ok(Output::Sheets(sheets))
}

/// Rows and bytes produced so far. A cell costs its length plus
/// [`CELL_COST`], about what holding it costs, so a line of empty cells
/// cannot grow past the byte limit either.
pub(crate) const CELL_COST: u64 = 64;
/// What a sheet costs before its cells (its name and framing).
pub(crate) const SHEET_COST: u64 = 4 * CELL_COST;
/// The longest sheet name kept (Excel's own limit is 31 characters).
pub(crate) const MAX_SHEET_NAME: usize = 255;

pub(crate) struct Budget {
    rows: u64,
    bytes: u64,
    max_rows: u64,
    max_bytes: u64,
}

impl Budget {
    pub(crate) fn new(caps: &ExtractCaps) -> Budget {
        Budget {
            rows: 0,
            bytes: 0,
            max_rows: caps.max_rows,
            max_bytes: caps.max_expanded_bytes,
        }
    }
    pub(crate) fn row(&mut self) -> Result<(), Refusal> {
        self.rows += 1;
        if self.rows > self.max_rows {
            return Err(Refusal::TooManyRows { cap: self.max_rows });
        }
        Ok(())
    }
    fn sheet(&mut self, name: &str) -> Result<(), Refusal> {
        if name.chars().count() > MAX_SHEET_NAME {
            return Err(Refusal::Unreadable {
                reason: "a sheet name is too long".into(),
            });
        }
        self.charge(SHEET_COST + name.len() as u64)
    }
    pub(crate) fn cell(&mut self, len: usize) -> Result<(), Refusal> {
        self.charge(len as u64 + CELL_COST)
    }
    pub(crate) fn charge(&mut self, cost: u64) -> Result<(), Refusal> {
        self.bytes += cost;
        if self.bytes > self.max_bytes {
            return Err(Refusal::ExpandedTooLarge {
                cap: self.max_bytes,
            });
        }
        Ok(())
    }
}
