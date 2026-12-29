//! A Source's declared fields taken from a page (story 12.1, AD-39): each
//! column names a table header or one of the page fields `url`, `title` and
//! `text`. A value is checked against its column's type and stored as read;
//! nothing is cleaned, converted or guessed. The words for a row left out
//! name its number, column and type, never its value.

use std::collections::BTreeMap;

use am_domain::rows::{ColumnKind, ColumnSpec};
use am_domain::{MappedRow, PageCell, PageContent, PageTable};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

/// The fields a page has beside its tables. A table's own header of the
/// same name wins.
pub const PAGE_FIELDS: [&str; 3] = ["url", "title", "text"];

/// The store's limit of one row. A page's title, text or `<base>` stands in
/// each of its rows, so a row is measured before it is built.
const ROW_MAX: usize = 64 * 1024;
/// A link and what it is relative to, together.
const ADDRESS_MAX: usize = 8 * 1024;
/// All rows of one page.
const PAGE_ROWS_MAX: usize = 64 * 1024 * 1024;
/// The digits a 64-bit float keeps of any decimal number.
const EXACT_DIGITS: usize = 15;

/// A Source's mapping, checked against its table.
#[derive(Debug, Clone)]
pub struct Mapping {
    /// Each mapped column and the field it takes.
    columns: Vec<(ColumnSpec, String)>,
    key: String,
}

/// The rows of one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped {
    pub rows: Vec<MappedRow>,
    /// One line per row left out.
    pub rejected: Vec<String>,
}

impl Mapping {
    /// `pairs` gives each column id its source field.
    pub fn new(
        columns: Vec<ColumnSpec>,
        pairs: Vec<(String, String)>,
        key: String,
    ) -> Result<Mapping, String> {
        let pairs: BTreeMap<String, String> = pairs.into_iter().collect();
        if let Some(unknown) = pairs.keys().find(|p| !columns.iter().any(|c| c.id == **p)) {
            return Err(format!(
                "the mapping names the column `{unknown}`, which the table does not have"
            ));
        }
        if !pairs.contains_key(&key) {
            return Err(format!("the mapping gives no field for the key `{key}`"));
        }
        let mut mapped = Vec::new();
        for column in columns {
            match pairs.get(&column.id) {
                Some(field) => mapped.push((column, field.clone())),
                None if column.required => {
                    return Err(format!(
                        "the mapping gives no field for the required column `{}`",
                        column.id
                    ));
                }
                None => {}
            }
        }
        Ok(Mapping {
            columns: mapped,
            key,
        })
    }

    /// The mapped columns' ids.
    pub fn columns(&self) -> Vec<String> {
        self.columns.iter().map(|(c, _)| c.id.clone()).collect()
    }

    /// The rows of `page`, read at `url`: those of the first table that has
    /// every mapped header, or one row when only page fields are mapped.
    pub fn apply(&self, page: &PageContent, url: &str) -> Result<Mapped, String> {
        let base = base_of(page, url);
        let headers: Vec<&str> = self
            .columns
            .iter()
            .map(|(_, field)| field.as_str())
            .filter(|f| !PAGE_FIELDS.contains(f))
            .collect();
        let has = |t: &PageTable, h: &str| t.headers.iter().any(|x| x == h);
        let table = match headers.is_empty() {
            true => None,
            false => Some(
                page.tables
                    .iter()
                    .find(|t| headers.iter().all(|h| has(t, h)))
                    .ok_or_else(|| {
                        format!(
                            "no table on the page has the mapped headers: {}",
                            headers.join(", ")
                        )
                    })?,
            ),
        };
        let page_field = |field: &str| PageCell {
            text: match field {
                "url" => url.to_string(),
                "title" => page.title.clone(),
                _ => page.markdown.clone(),
            },
            link: None,
        };
        // Where each column's cell comes from, once for the page.
        let places: Vec<Result<usize, PageCell>> = self
            .columns
            .iter()
            .map(|(_, field)| {
                table
                    .and_then(|t| t.headers.iter().position(|h| h == field))
                    .ok_or_else(|| page_field(field))
            })
            .collect();
        let one_row = [Vec::new()];
        let rows = table.map_or(&one_row[..], |t| &t.rows);
        let empty = PageCell::default();
        let mut out = Mapped {
            rows: Vec::new(),
            rejected: Vec::new(),
        };
        let mut bytes = 0;
        for (n, row) in rows.iter().enumerate() {
            let cells = places.iter().map(|place| match place {
                Ok(at) => row.get(*at).unwrap_or(&empty),
                Err(field) => field,
            });
            match self.row(cells, base.as_ref()) {
                Ok(row) => {
                    bytes += row.data_json.len() + row.key_json.len();
                    out.rows.push(row);
                }
                Err(why) => out.rejected.push(format!("row {}: {why}", n + 1)),
            }
            if bytes > PAGE_ROWS_MAX {
                return Err("its rows are more than 64 MiB together".into());
            }
        }
        Ok(out)
    }

    fn row<'a>(
        &self,
        cells: impl Iterator<Item = &'a PageCell>,
        base: Option<&Url>,
    ) -> Result<MappedRow, String> {
        let mut data: BTreeMap<&str, Value> = BTreeMap::new();
        let mut bytes = 0;
        for ((column, _), cell) in self.columns.iter().zip(cells) {
            let id = column.id.as_str();
            bytes += match (&cell.link, base) {
                (Some(link), Some(base)) if column.kind == ColumnKind::Url => {
                    let address = base.as_str().len() + link.len();
                    if address > ADDRESS_MAX {
                        return Err(format!("the column `{id}` has an address over 8 KiB"));
                    }
                    address
                }
                _ => cell.text.len(),
            };
            if bytes > ROW_MAX {
                return Err("it is larger than 64 KiB".into());
            }
            if cell.text.is_empty() && (column.kind != ColumnKind::Url || cell.link.is_none()) {
                if column.required || id == self.key {
                    return Err(format!("the required column `{id}` is empty"));
                }
                continue;
            }
            let value = typed(column, cell, base).ok_or_else(|| {
                format!(
                    "the column `{id}` holds {} values, and the page's is not one",
                    column.kind.as_str()
                )
            })?;
            data.insert(id, value);
        }
        let words = |e: serde_json::Error| format!("it cannot be written as JSON ({e})");
        let data_json = serde_json::to_string(&data).map_err(words)?;
        Ok(MappedRow {
            key_json: data
                .get(self.key.as_str())
                .map(Value::to_string)
                .unwrap_or_default(),
            sha256: hex::encode(Sha256::digest(data_json.as_bytes())),
            data_json,
        })
    }
}

/// What the page's links are relative to: its `<base>` when that is a
/// website's address, else its own.
fn base_of(page: &PageContent, url: &str) -> Option<Url> {
    let own = Url::parse(url).ok()?;
    let base = page.base.as_ref().and_then(|b| own.join(b).ok());
    Some(base.filter(is_web).unwrap_or(own))
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

/// The cell as its column's type, or `None` when it is not written as one.
fn typed(column: &ColumnSpec, cell: &PageCell, base: Option<&Url>) -> Option<Value> {
    let text = cell.text.as_str();
    let as_text = || Value::String(text.to_string());
    match column.kind {
        ColumnKind::Text => Some(as_text()),
        ColumnKind::Status => column.values.iter().any(|v| v == text).then(as_text),
        ColumnKind::Integer => {
            let n = text.parse::<i64>().ok()?;
            (n.to_string() == text).then(|| n.into())
        }
        ColumnKind::Number => {
            let value: Value = serde_json::from_str(text).ok()?;
            (value.is_number() && is_exact(text)).then_some(value)
        }
        ColumnKind::Boolean => text.parse::<bool>().ok().map(Value::Bool),
        ColumnKind::Date => {
            let date: jiff::civil::Date = text.parse().ok()?;
            (date.to_string() == text).then(as_text)
        }
        ColumnKind::Datetime => {
            let plain = text.contains('T') && !text.contains('[');
            (plain && text.parse::<jiff::Timestamp>().is_ok()).then(as_text)
        }
        ColumnKind::Url => match &cell.link {
            Some(link) => base?
                .join(link)
                .ok()
                .filter(is_web)
                .map(|u| Value::String(u.to_string())),
            None => Url::parse(text).ok().filter(is_web).map(|_| as_text()),
        },
        ColumnKind::Json => {
            let value = serde_json::from_str(text).ok()?;
            numbers_in(text).all(is_exact).then_some(value)
        }
    }
}

/// Whether a JSON number is kept as written, not rounded to the nearest
/// value a 64-bit integer or float holds.
fn is_exact(number: &str) -> bool {
    if !number.contains(['.', 'e', 'E']) {
        return number.parse::<i64>().is_ok() || number.parse::<u64>().is_ok();
    }
    let digits: String = number
        .split(['e', 'E'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let digits = digits.trim_matches('0');
    // Below the smallest normal float the digits kept grow fewer, to none.
    let small = number
        .parse::<f64>()
        .is_ok_and(|n| n.abs() < f64::MIN_POSITIVE);
    digits.len() <= EXACT_DIGITS && (digits.is_empty() || !small)
}

/// The numbers of a valid JSON text: what stands outside its strings and
/// begins with a digit or a minus sign.
fn numbers_in(json: &str) -> impl Iterator<Item = &str> {
    let (mut in_string, mut escaped) = (false, false);
    json.split(move |c: char| {
        let was_in = in_string;
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = in_string,
            '"' => in_string = !in_string,
            _ => {}
        }
        was_in || !(c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '.'))
    })
    .filter(|word| word.starts_with(|c: char| c == '-' || c.is_ascii_digit()))
}
