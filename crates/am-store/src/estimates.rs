//! What a run was estimated at (epic org-seats-ui story 7; R12; AD-9,
//! AD-37): written once by [`crate::WriteCommand::StartEstimated`] in the
//! transaction that starts the run, and the past runs an estimate is worked
//! out from.

use rusqlite::{OptionalExtension as _, params};

use crate::{Reader, StoreError, WriteCommand};

/// The range one run was estimated at when it started, in the company
/// currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEstimate {
    pub low_micro: i64,
    pub high_micro: i64,
    pub currency: String,
    /// How many past runs it was worked out from; 0 for a rough one.
    pub based_on_runs: u32,
    /// The price file's sha256 hex it was priced from, or `none`.
    pub rate_snapshot: String,
}

/// One of a workflow's past runs, with the calls it made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastRun {
    pub run_id: String,
    pub calls: Vec<PastCall>,
}

/// The tokens of one past call: as reported, or as it was charged when its
/// usage was not (counted in, the reply's limit out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastCall {
    pub step_key: String,
    pub branch_key: Option<String>,
    /// The seat the step journaled when it started.
    pub seat: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// The run of a workflow that ended last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastRun {
    pub run_id: String,
    /// `succeeded`, `failed` or `cancelled`.
    pub status: String,
    pub finished_at: Option<String>,
    pub estimate: Option<RunEstimate>,
    /// What its calls cost, in `currency`; `None` when that is not known in
    /// one currency.
    pub actual_micro: Option<i64>,
    /// `None` too for a run that made no call (0) and had no estimate: any.
    pub currency: Option<String>,
}

/// The run `start` starts, when it is a run's start.
pub(crate) fn run_started(start: &WriteCommand) -> Result<&str, StoreError> {
    match start {
        WriteCommand::CreateRun { run_id, .. }
        | WriteCommand::StartQueuedRun { run_id, .. }
        | WriteCommand::StartQueuedBranchedRun { run_id, .. } => Ok(run_id),
        _ => Err(StoreError::Invalid(
            "refused estimate: only a run's start carries one; nothing was written".into(),
        )),
    }
}

pub(crate) fn insert(
    tx: &rusqlite::Transaction<'_>,
    run_id: &str,
    e: &RunEstimate,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO run_estimates (run_id, low_micro, high_micro, currency, based_on_runs, rate_snapshot, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            run_id,
            e.low_micro,
            e.high_micro,
            e.currency,
            e.based_on_runs,
            e.rate_snapshot,
            now
        ],
    )?;
    Ok(())
}

/// Ledger tokens as counted; a negative one is no count.
fn tokens(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

impl Reader {
    /// What the run was estimated at when it started; `None` when it has not
    /// started, or started without one.
    pub fn run_estimate(&self, run_id: &str) -> Result<Option<RunEstimate>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT low_micro, high_micro, currency, based_on_runs, rate_snapshot
                 FROM run_estimates WHERE run_id = ?1",
                params![run_id],
                |r| {
                    Ok(RunEstimate {
                        low_micro: r.get(0)?,
                        high_micro: r.get(1)?,
                        currency: r.get(2)?,
                        based_on_runs: r.get(3)?,
                        rate_snapshot: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// The workflow's `limit` newest succeeded, real runs, newest first, each
    /// with its settled calls but those released, never sent, at zero.
    pub fn past_runs(&self, workflow: &str, limit: u32) -> Result<Vec<PastRun>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id FROM runs
             WHERE workflow = ?1 AND status = 'succeeded' AND mode = 'real' AND kind = 'workflow'
             ORDER BY created_at DESC, rowid DESC LIMIT ?2",
        )?;
        let ids = st
            .query_map(params![workflow, limit], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut calls = self.conn.prepare(
            "SELECT s.step_key, NULLIF(s.branch_key, ''), s.seat,
                    COALESCE(c.input_tokens, l.counted_input_tokens, 0),
                    COALESCE(c.output_tokens, l.max_output_tokens, 0)
             FROM step_runs s
             JOIN model_calls c ON c.step_run_id = s.id
             JOIN ledger l ON l.model_call_id = c.id
             WHERE s.run_id = ?1 AND l.state = 'settled' AND c.status IS NOT 'released'
             ORDER BY l.rowid",
        )?;
        let mut runs = Vec::new();
        for run_id in ids {
            let made = calls
                .query_map(params![run_id], |r| {
                    Ok(PastCall {
                        step_key: r.get(0)?,
                        branch_key: r.get(1)?,
                        seat: r.get(2)?,
                        input_tokens: tokens(r.get(3)?),
                        output_tokens: tokens(r.get(4)?),
                    })
                })?
                .collect::<Result<_, _>>()?;
            runs.push(PastRun {
                run_id,
                calls: made,
            });
        }
        Ok(runs)
    }

    /// The workflow's real run that ended last, with its estimate and what it
    /// cost; one cancelled while it was queued never started, so it is none.
    pub fn last_run(&self, workflow: &str) -> Result<Option<LastRun>, StoreError> {
        let found = self
            .conn
            .query_row(
                "SELECT id, status, finished_at FROM runs r
                 WHERE workflow = ?1 AND status IN ('succeeded', 'failed', 'cancelled')
                   AND mode = 'real' AND kind = 'workflow'
                   AND EXISTS (SELECT 1 FROM step_runs s WHERE s.run_id = r.id)
                 ORDER BY finished_at DESC, created_at DESC, rowid DESC LIMIT 1",
                params![workflow],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((run_id, status, finished_at)) = found else {
            return Ok(None);
        };
        let run_id: String = run_id;
        let estimate = self.run_estimate(&run_id)?;
        let mut st = self.conn.prepare(
            "SELECT currency, settled_micro_company FROM ledger
             WHERE run_id = ?1 AND state = 'settled'
             UNION ALL
             SELECT currency, settled_micro_company + excess_micro_company FROM service_spend
             WHERE run_id = ?1 AND state = 'settled'",
        )?;
        let rows = st
            .query_map(params![run_id], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // A run that made no call cost nothing, in whatever currency.
        let (mut currency, mut actual) = match rows.first() {
            Some((currency, _)) => (currency.clone(), currency.as_ref().map(|_| 0i64)),
            None => (estimate.as_ref().map(|e| e.currency.clone()), Some(0)),
        };
        for (of, micro) in &rows {
            actual = match (actual, micro) {
                (Some(sum), Some(micro)) if *of == currency => sum.checked_add(*micro),
                _ => None,
            };
        }
        if actual.is_none() {
            currency = None;
        }
        Ok(Some(LastRun {
            run_id,
            status,
            finished_at,
            estimate,
            actual_micro: actual,
            currency,
        }))
    }
}
