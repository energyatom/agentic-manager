//! Capability probe results (epic 2 story 7; AD-31, AD-35): written by
//! [`crate::WriteCommand::RecordProbe`], read here. The table is
//! append-only; the latest row per Account and model wins. Story 2.9: the
//! file probes, one row per judged file chip, the latest per Account, model
//! and chip winning.

use rusqlite::params;

use crate::{Reader, StoreError};

/// One stored probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeRow {
    pub id: String,
    pub account_id: String,
    pub model: String,
    /// `<provider> <base_url>` of the Account when it was probed.
    pub destination: String,
    pub tool_call_passed: bool,
    pub schema_output_passed: bool,
    pub passed: bool,
    /// The app's own words for a failed part; never model text.
    pub why: Option<String>,
    pub probed_at: String,
}

/// One file probe of a [`crate::WriteCommand::RecordProbe`] (story 2.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProbe {
    /// `pdf`, `images`, `office` or `audio`.
    pub chip: String,
    pub passed: bool,
    /// The app's or the adapter's own words; never model text.
    pub why: Option<String>,
}

/// One stored file probe (story 2.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProbeRow {
    pub id: String,
    pub account_id: String,
    pub model: String,
    pub destination: String,
    pub chip: String,
    pub passed: bool,
    pub why: Option<String>,
    pub probed_at: String,
}

/// Inserts one file probe row (inside the writer's transaction).
pub(crate) fn insert_file(
    tx: &rusqlite::Transaction<'_>,
    account_id: &str,
    model: &str,
    destination: &str,
    file: &FileProbe,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO capability_file_probes (id, account_id, model, destination, chip, passed, why, probed_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            crate::new_id(),
            account_id,
            model,
            destination,
            file.chip,
            i64::from(file.passed),
            file.why,
            now
        ],
    )?;
    Ok(())
}

/// Inserts one probe row (inside the writer's transaction).
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert(
    tx: &rusqlite::Transaction<'_>,
    account_id: &str,
    model: &str,
    destination: &str,
    tool_call_passed: bool,
    schema_output_passed: bool,
    why: &Option<String>,
    now: &str,
) -> Result<(), StoreError> {
    let part = |p: bool| if p { "passed" } else { "failed" };
    tx.execute(
        "INSERT INTO capability_probes (id, account_id, model, destination, tool_call, schema_output, passed, why, probed_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            crate::new_id(),
            account_id,
            model,
            destination,
            part(tool_call_passed),
            part(schema_output_passed),
            i64::from(tool_call_passed && schema_output_passed),
            why,
            now
        ],
    )?;
    Ok(())
}

impl Reader {
    /// The latest probe per Account and model, ordered by Account, then
    /// model. A later row (by time, then by its UUIDv7 id) wins.
    pub fn latest_probes(&self) -> Result<Vec<ProbeRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, account_id, model, destination, tool_call, schema_output, passed, why, probed_at \
             FROM capability_probes p \
             WHERE NOT EXISTS (SELECT 1 FROM capability_probes q \
                 WHERE q.account_id = p.account_id AND q.model = p.model \
                 AND (q.probed_at > p.probed_at OR (q.probed_at = p.probed_at AND q.id > p.id))) \
             ORDER BY account_id, model",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ProbeRow {
                id: r.get(0)?,
                account_id: r.get(1)?,
                model: r.get(2)?,
                destination: r.get(3)?,
                tool_call_passed: r.get::<_, String>(4)? == "passed",
                schema_output_passed: r.get::<_, String>(5)? == "passed",
                passed: r.get::<_, i64>(6)? == 1,
                why: r.get(7)?,
                probed_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The latest file probe per Account, model and chip (story 2.9),
    /// ordered by Account, model, then chip. A later row (by time, then by
    /// its UUIDv7 id) wins.
    pub fn latest_file_probes(&self) -> Result<Vec<FileProbeRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, account_id, model, destination, chip, passed, why, probed_at \
             FROM capability_file_probes p \
             WHERE NOT EXISTS (SELECT 1 FROM capability_file_probes q \
                 WHERE q.account_id = p.account_id AND q.model = p.model AND q.chip = p.chip \
                 AND (q.probed_at > p.probed_at OR (q.probed_at = p.probed_at AND q.id > p.id))) \
             ORDER BY account_id, model, chip",
        )?;
        let rows = st.query_map([], |r| {
            Ok(FileProbeRow {
                id: r.get(0)?,
                account_id: r.get(1)?,
                model: r.get(2)?,
                destination: r.get(3)?,
                chip: r.get(4)?,
                passed: r.get::<_, i64>(5)? == 1,
                why: r.get(6)?,
                probed_at: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
