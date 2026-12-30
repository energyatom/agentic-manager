//! The rows a Source's pages give (story 12.1; AD-39, AD-10, AD-21): the
//! writer side of a page's load, as two [`crate::LoadCommand`]s, and the
//! reads of what it stored.
//!
//! One page is one transaction: its rows with their after-images and
//! provenance, what the Source has seen of them (`source_items`), and the
//! page's line in the ingest report. A row is found by its key. A row whose
//! mapped columns did not change since the Source last gave them is not
//! written; a changed one keeps the columns the Source does not map. Every
//! row written is tainted.

use std::collections::HashMap;

use am_domain::{Actor, MappedRow, Taint};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::rows::{current, merged, object, within_caps};
use crate::sources::{hash_ok, refused, running_load, see_item, system_only};
use crate::{Entry, Reader, StoreError, flag};

/// How many rejected rows a report names; the rest are only counted.
pub const PAGE_REASONS_MAX: usize = 20;

/// A page a load read, with the rows it gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLoadPage {
    pub run_id: String,
    pub source_id: String,
    pub connector: String,
    pub table_id: String,
    /// The table's key column.
    pub key: String,
    /// Every column the Source maps.
    pub columns: Vec<String>,
    /// The page as the Source file names it.
    pub url: String,
    /// The address that answered.
    pub from_url: String,
    pub fetched_at: String,
    /// The page's content, as it came.
    pub sha256: String,
    pub rows: Vec<MappedRow>,
    /// One line per row the connector left out, with no value in it.
    pub rejected: Vec<String>,
}

/// One page of a load's ingest report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadPageRow {
    pub url: String,
    /// `read`, `skipped` or `failed`.
    pub outcome: String,
    pub why: Option<String>,
    pub new: u32,
    pub changed: u32,
    pub unchanged: u32,
    /// Rows whose key the same load had met before.
    pub duplicate: u32,
    pub rejected: u32,
    /// The first [`PAGE_REASONS_MAX`] rejected rows.
    pub reasons: Vec<String>,
}

/// Where a row's after-image came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowProvenance {
    pub source_id: String,
    pub connector: String,
    pub url: String,
    pub fetched_at: String,
    pub sha256: String,
    pub load_run_id: String,
}

/// An item a Source has seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceItemRow {
    pub key: String,
    pub sha256: String,
    pub last_load_run: String,
}

/// A key's JSON text in one spelling, so `"é"` and `"\u00e9"` are one key.
fn same_spelling(json: &str) -> String {
    serde_json::from_str::<Value>(json).map_or_else(|_| json.to_string(), |v| v.to_string())
}

/// The rows of the table by their key's value; the oldest of two.
fn rows_by_key(
    tx: &Transaction,
    table: &str,
    key: &str,
) -> Result<HashMap<String, String>, StoreError> {
    let mut st = tx.prepare(
        "SELECT row_id, data -> ?2 FROM table_rows WHERE table_id = ?1 ORDER BY created_at, rowid",
    )?;
    let mut rows = st.query(params![table, key])?;
    let mut by_key = HashMap::new();
    while let Some(row) = rows.next()? {
        if let Some(value) = row.get::<_, Option<String>>(1)? {
            by_key.entry(same_spelling(&value)).or_insert(row.get(0)?);
        }
    }
    Ok(by_key)
}

/// Stores a page's rows and its line in the report.
pub(crate) fn commit(
    tx: &Transaction,
    actor: &Actor,
    page: &NewLoadPage,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let by = format!("source:{}", page.source_id);
    if !matches!(actor, Actor::Import { source } if *source == by) {
        return Err(refused(format!(
            "only the import of Source {} stores its rows; {} cannot",
            page.source_id,
            actor.describe()
        )));
    }
    hash_ok(&page.sha256)?;
    running_load(tx, &page.run_id, &page.source_id)?;
    let actor_json =
        serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let by_key = rows_by_key(tx, &page.table_id, &page.key)?;
    let (mut new, mut changed, mut unchanged, mut duplicate) = (0u32, 0u32, 0u32, 0u32);
    let mut rejected = page.rejected.len();
    let mut reasons: Vec<String> = page
        .rejected
        .iter()
        .take(PAGE_REASONS_MAX)
        .cloned()
        .collect();
    let mut entries = Vec::new();
    for row in &page.rows {
        hash_ok(&row.sha256)?;
        let key = same_spelling(&row.key_json);
        let item = format!("row:{}/{key}", page.table_id);
        let seen: Option<(String, String)> = tx
            .query_row(
                "SELECT sha256, last_load_run FROM source_items WHERE source_id = ?1 AND item_key = ?2",
                params![page.source_id, item],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if seen.as_ref().is_some_and(|(_, run)| *run == page.run_id) {
            duplicate += 1;
            continue;
        }
        let there = match by_key.get(&key) {
            None => None,
            Some(id) => current(tx, &page.table_id, id)?.map(|row| (id.clone(), row)),
        };
        let same = seen.is_some_and(|(sha, _)| sha == row.sha256);
        let see = || see_item(tx, &page.source_id, &item, &row.sha256, &page.run_id, now);
        if same && there.is_some() {
            unchanged += 1;
            see()?;
            continue;
        }
        let (row_id, op, version, data) = match there {
            None => {
                let data = object(tx, &row.data_json, "the row's data")?;
                (crate::new_id(), "insert", 1, data)
            }
            Some((id, (was, version, _))) => {
                let patch = with_nulls(&row.data_json, &page.columns)?;
                let data = merged(tx, was.clone(), &patch)?;
                if data == was {
                    unchanged += 1;
                    see()?;
                    continue;
                }
                (id, "update", version + 1, data)
            }
        };
        let columns = match within_caps(tx, &data, None) {
            Ok(columns) => columns,
            Err(StoreError::RowRefused(why)) => {
                rejected += 1;
                if reasons.len() < PAGE_REASONS_MAX {
                    reasons.push(format!("a row was left out: {why}"));
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        let taint = flag(Taint::Tainted);
        // The after-image first: the row's triggers need it (AD-21, AD-24).
        tx.execute(
            "INSERT INTO row_history (table_id, row_id, version, data, taint, actor, op, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![page.table_id, row_id, version, data, taint, actor_json, op, now],
        )?;
        tx.execute(
            "INSERT INTO row_provenance (history_seq, source_id, connector, url, fetched_at, sha256, load_run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                tx.last_insert_rowid(),
                page.source_id,
                page.connector,
                page.from_url,
                page.fetched_at,
                page.sha256,
                page.run_id
            ],
        )?;
        if op == "insert" {
            new += 1;
            tx.execute(
                "INSERT INTO table_rows (table_id, row_id, data, version, taint, created_at, updated_at) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?5)",
                params![page.table_id, row_id, data, taint, now],
            )?;
        } else {
            changed += 1;
            tx.execute(
                "UPDATE table_rows SET data = ?3, version = ?4, taint = ?5, updated_at = ?6 WHERE table_id = ?1 AND row_id = ?2",
                params![page.table_id, row_id, data, version, taint, now],
            )?;
        }
        see()?;
        entries.push((
            "row.written".into(),
            format!("row:{}/{row_id}", page.table_id),
            Some(json!({
                "columns": columns,
                "op": op,
                "run": page.run_id,
                "taint": taint,
                "version": version,
            })),
        ));
    }
    let rejected = u32::try_from(rejected).unwrap_or(u32::MAX);
    tx.execute(
        "INSERT INTO load_pages (load_run_id, source_id, url, outcome, sha256, new_rows, changed_rows, unchanged_rows, duplicate_rows, rejected_rows, reasons, created_at) VALUES (?1, ?2, ?3, 'read', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            page.run_id,
            page.source_id,
            page.url,
            page.sha256,
            new,
            changed,
            unchanged,
            duplicate,
            rejected,
            json!(reasons).to_string(),
            now
        ],
    )?;
    entries.push((
        "load.page_read".into(),
        page.run_id.clone(),
        Some(json!({
            "sha256": page.sha256,
            "new": new,
            "changed": changed,
            "unchanged": unchanged,
            "duplicate": duplicate,
            "rejected": rejected,
        })),
    ));
    Ok(entries)
}

/// The row's mapped columns, a null for each it does not hold now, so an
/// update clears it.
fn with_nulls(data_json: &str, columns: &[String]) -> Result<String, StoreError> {
    let Ok(Value::Object(mut data)) = serde_json::from_str::<Value>(data_json) else {
        return Err(refused("a row's data is not a JSON object".into()));
    };
    for column in columns {
        data.entry(column.as_str()).or_insert(Value::Null);
    }
    Ok(Value::Object(data).to_string())
}

/// The report's line of a page that gave nothing.
pub(crate) fn not_loaded(
    tx: &Transaction,
    actor: &Actor,
    (run_id, source_id, url): (&str, &str, &str),
    skipped: bool,
    why: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    system_only(actor, "reports a page")?;
    running_load(tx, run_id, source_id)?;
    let outcome = if skipped { "skipped" } else { "failed" };
    tx.execute(
        "INSERT INTO load_pages (load_run_id, source_id, url, outcome, why, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![run_id, source_id, url, outcome, why, now],
    )?;
    Ok(vec![(
        format!("load.page_{outcome}"),
        run_id.to_string(),
        None,
    )])
}

impl Reader {
    /// The ingest report of a load, in the order its pages were read.
    pub fn load_pages(&self, run_id: &str) -> Result<Vec<LoadPageRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT url, outcome, why, new_rows, changed_rows, unchanged_rows, duplicate_rows, rejected_rows, reasons FROM load_pages WHERE load_run_id = ?1 ORDER BY seq",
        )?;
        let rows = st.query_map(params![run_id], |r| {
            let reasons: String = r.get(8)?;
            Ok(LoadPageRow {
                url: r.get(0)?,
                outcome: r.get(1)?,
                why: r.get(2)?,
                new: r.get(3)?,
                changed: r.get(4)?,
                unchanged: r.get(5)?,
                duplicate: r.get(6)?,
                rejected: r.get(7)?,
                reasons: serde_json::from_str(&reasons).unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 12.2 (DR-530): each page a load of `source` has reported, with
    /// the place of its newest line in the reports: the lower, the longer
    /// ago it was asked for.
    pub fn pages_last_asked(
        &self,
        source: &str,
    ) -> Result<std::collections::HashMap<String, i64>, StoreError> {
        let mut st = self
            .conn
            .prepare("SELECT url, MAX(seq) FROM load_pages WHERE source_id = ?1 GROUP BY url")?;
        let rows = st.query_map(params![source], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Where the after-image `seq` came from; `None` when no load wrote it.
    pub fn row_provenance(&self, seq: i64) -> Result<Option<RowProvenance>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT source_id, connector, url, fetched_at, sha256, load_run_id FROM row_provenance WHERE history_seq = ?1",
                params![seq],
                |r| {
                    Ok(RowProvenance {
                        source_id: r.get(0)?,
                        connector: r.get(1)?,
                        url: r.get(2)?,
                        fetched_at: r.get(3)?,
                        sha256: r.get(4)?,
                        load_run_id: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Every item `source` has seen, by key.
    pub fn source_items(&self, source: &str) -> Result<Vec<SourceItemRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT item_key, sha256, last_load_run FROM source_items WHERE source_id = ?1 ORDER BY item_key",
        )?;
        let rows = st.query_map(params![source], |r| {
            Ok(SourceItemRow {
                key: r.get(0)?,
                sha256: r.get(1)?,
                last_load_run: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
