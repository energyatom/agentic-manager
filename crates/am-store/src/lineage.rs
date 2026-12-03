//! Story 3.17 (AD-43): the journal rows lineage is computed from, read
//! through the read-only connection.
//!
//! Nothing here selects a reply, an output, a document's Markdown, a tool
//! result or a prompt: lineage names step runs, their inputs, calls, costs,
//! versions, deliveries and verdicts, and a verdict's note is the only text
//! an agent wrote that it reads. A missing row is `None`, never a guess.

use am_domain::Taint;
use rusqlite::{OptionalExtension, params};

use crate::{Reader, StoreError, taint_of};

/// What an id names, and the step runs a lineage starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageTarget {
    /// `document_version`, `inbox_item`, `run` or `step_run`.
    pub kind: &'static str,
    /// The step runs the walk starts from, in journal order.
    pub roots: Vec<String>,
}

/// One step run, with the run it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageStep {
    pub id: String,
    pub run_id: String,
    pub workflow: String,
    pub run_created_at: String,
    pub step_key: String,
    pub seq: i64,
    pub attempt: i64,
    pub rowid: i64,
    pub branch: Option<String>,
    pub status: String,
    pub taint: Taint,
    pub seat: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// The producing attempt a review step run reviews.
    pub review_of: Option<String>,
    /// The department that sent the hand-off this step run made, if any.
    pub sent_team: Option<String>,
}

/// One journaled input of a step run (`step_inputs`, or the one payload a
/// review step run read, `review_inputs`), with every reference it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageInput {
    pub kind: String,
    pub label: String,
    pub taint: Taint,
    pub from_step_run: Option<String>,
    pub from_delivery: Option<String>,
    pub from_item: Option<String>,
    pub from_verdict: Option<String>,
    pub from_row: Option<i64>,
}

/// One model call of a step run, joined to its ledger row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageCall {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// `turn` or `repair`.
    pub purpose: String,
    pub account: Option<String>,
    pub model: Option<String>,
    pub try_kind: Option<String>,
    /// Settled, and not left for a retry or a fallback: the try that served.
    pub served: bool,
    pub local: Option<bool>,
    pub team: Option<String>,
    pub settled_micro_usd: Option<i64>,
    pub settled_micro_company: Option<i64>,
}

/// The document version a step run wrote (its Markdown is not read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageVersion {
    pub id: String,
    pub document_id: String,
    pub version: i64,
    pub review: String,
    pub taint: Taint,
    pub bytes: i64,
}

/// A hand-off delivery, as journaled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageDelivery {
    pub id: String,
    pub from_step_run: String,
}

impl Reader {
    /// What `id` names: a document version (its producing step run), an
    /// Inbox item (the step run whose output it carries), a run (the
    /// latest attempts nothing in the run consumes, reviews apart) or a
    /// step run; `None` when no table holds it.
    pub fn lineage_target(&self, id: &str) -> Result<Option<LineageTarget>, StoreError> {
        let one = |sql: &str| -> Result<Option<String>, StoreError> {
            Ok(self
                .conn
                .query_row(sql, params![id], |r| r.get::<_, String>(0))
                .optional()?)
        };
        if let Some(step) = one("SELECT step_run_id FROM document_versions WHERE id = ?1")? {
            return Ok(Some(LineageTarget {
                kind: "document_version",
                roots: vec![step],
            }));
        }
        if let Some(step) =
            one("SELECT COALESCE(payload, step_run_id) FROM inbox_items WHERE id = ?1")?
        {
            return Ok(Some(LineageTarget {
                kind: "inbox_item",
                roots: vec![step],
            }));
        }
        if one("SELECT id FROM runs WHERE id = ?1")?.is_some() {
            let mut st = self.conn.prepare(
                "SELECT s.id FROM step_runs s
                  WHERE s.run_id = ?1 AND s.review_of IS NULL
                    AND s.attempt = (SELECT MAX(t.attempt) FROM step_runs t
                                      WHERE t.run_id = s.run_id AND t.step_key = s.step_key AND t.branch_key = s.branch_key)
                    AND NOT EXISTS (SELECT 1 FROM step_inputs i JOIN step_runs c ON c.id = i.step_run_id
                                     WHERE i.from_step_run = s.id AND c.run_id = s.run_id AND c.review_of IS NULL)
                  ORDER BY s.seq, s.rowid",
            )?;
            let roots = st
                .query_map(params![id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            return Ok(Some(LineageTarget { kind: "run", roots }));
        }
        if one("SELECT id FROM step_runs WHERE id = ?1")?.is_some() {
            return Ok(Some(LineageTarget {
                kind: "step_run",
                roots: vec![id.to_string()],
            }));
        }
        Ok(None)
    }

    /// One step run with its run's workflow and creation time; `None` when
    /// the row is gone (a deleted run).
    pub fn lineage_step(&self, id: &str) -> Result<Option<LineageStep>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT s.id, s.run_id, r.workflow, r.created_at, s.step_key, s.seq, s.attempt, s.rowid,
                        NULLIF(s.branch_key, ''), s.status, s.taint, s.seat, s.started_at, s.finished_at,
                        s.review_of,
                        (SELECT d.from_team FROM handoff_deliveries d WHERE d.from_step_run = s.id)
                   FROM step_runs s JOIN runs r ON r.id = s.run_id WHERE s.id = ?1",
                params![id],
                |r| {
                    Ok(LineageStep {
                        id: r.get(0)?,
                        run_id: r.get(1)?,
                        workflow: r.get(2)?,
                        run_created_at: r.get(3)?,
                        step_key: r.get(4)?,
                        seq: r.get(5)?,
                        attempt: r.get(6)?,
                        rowid: r.get(7)?,
                        branch: r.get(8)?,
                        status: r.get(9)?,
                        taint: taint_of(r.get(10)?),
                        seat: r.get(11)?,
                        started_at: r.get(12)?,
                        finished_at: r.get(13)?,
                        review_of: r.get(14)?,
                        sent_team: r.get(15)?,
                    })
                },
            )
            .optional()?)
    }

    /// The inputs of a step run in journal order: its `step_inputs`, then
    /// (a review step run's) the one payload it read.
    pub fn lineage_inputs(&self, step_run_id: &str) -> Result<Vec<LineageInput>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT kind, label, taint, from_step_run, from_delivery, from_item, from_verdict, from_row FROM (
               SELECT id AS o, kind, label, taint, from_step_run, from_delivery, from_item, from_verdict, from_row
                 FROM step_inputs WHERE step_run_id = ?1
               UNION ALL
               SELECT 0, 'handoff', label, taint, NULL, delivery_id, NULL, NULL, NULL
                 FROM review_inputs WHERE step_run_id = ?1)
             ORDER BY o",
        )?;
        let rows = st.query_map(params![step_run_id], |r| {
            Ok(LineageInput {
                kind: r.get(0)?,
                label: r.get(1)?,
                taint: taint_of(r.get(2)?),
                from_step_run: r.get(3)?,
                from_delivery: r.get(4)?,
                from_item: r.get(5)?,
                from_verdict: r.get(6)?,
                from_row: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The model calls of a step run in call order, each with its ledger row.
    pub fn lineage_calls(&self, step_run_id: &str) -> Result<Vec<LineageCall>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT c.input_tokens, c.output_tokens, c.purpose, c.account, c.model, c.try_kind,
                    c.settled <> 0 AND c.left_reason IS NULL AND c.account IS NOT NULL,
                    l.local, l.team, l.settled_micro_usd, l.settled_micro_company
               FROM model_calls c LEFT JOIN ledger l ON l.model_call_id = c.id
              WHERE c.step_run_id = ?1 ORDER BY c.call_seq",
        )?;
        let rows = st.query_map(params![step_run_id], |r| {
            Ok(LineageCall {
                input_tokens: r.get(0)?,
                output_tokens: r.get(1)?,
                purpose: r.get(2)?,
                account: r.get(3)?,
                model: r.get(4)?,
                try_kind: r.get(5)?,
                served: r.get(6)?,
                local: r.get::<_, Option<i64>>(7)?.map(|n| n != 0),
                team: r.get(8)?,
                settled_micro_usd: r.get(9)?,
                settled_micro_company: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The version a step run wrote, if it wrote one.
    pub fn lineage_version(&self, step_run_id: &str) -> Result<Option<LineageVersion>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, document_id, version, review, taint, bytes FROM document_versions WHERE step_run_id = ?1",
                params![step_run_id],
                |r| {
                    Ok(LineageVersion {
                        id: r.get(0)?,
                        document_id: r.get(1)?,
                        version: r.get(2)?,
                        review: r.get(3)?,
                        taint: taint_of(r.get(4)?),
                        bytes: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// A hand-off delivery by id; `None` when it is gone.
    pub fn lineage_delivery(&self, id: &str) -> Result<Option<LineageDelivery>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, from_step_run FROM handoff_deliveries WHERE id = ?1",
                params![id],
                |r| {
                    Ok(LineageDelivery {
                        id: r.get(0)?,
                        from_step_run: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// The step run that wrote the row after-image `seq`, if a seat did.
    pub fn lineage_row_writer(&self, seq: i64) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT step_run_id FROM row_history WHERE seq = ?1",
                params![seq],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }
}
