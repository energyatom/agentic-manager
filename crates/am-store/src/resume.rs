//! Crash resume's store slice (epic 3 story 9; AD-8, AD-9, AD-10, AD-24,
//! AD-25; owner answers 2026-12-01: Q1 option 1, Q5 option 1 with its three
//! conditions, Q6 option 1), migration 0016.
//!
//! - A settled tool turn's reply ([`TurnReply`]: its text and tool calls,
//!   never thinking text, DR-221) commits with the settlement, with at least
//!   the attempt's committed taint; an untrusted tool result
//!   ([`UntrustedText`]) commits with its call's finish, always tainted.
//! - Each journaled entry is at most [`JOURNAL_ENTRY_LIMIT`] bytes: one over
//!   it is refused in words naming the limit, and nothing is written (never
//!   cut short).
//! - `RecordResume` commits one record per resume naming the calls it marked
//!   lost, their amounts summed from the ledger; `CancelInterruptedRun` is a
//!   person's stop of an interrupted run, in one transaction.
//! - [`crate::Reader::interrupted_runs`] lists what `agentic resume` takes.

use am_domain::{Actor, Taint};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use crate::{Entry, Reader, RunRow, StoreError, flag, new_id, taint_of};

/// The most bytes one journaled entry (a reply's text, its tool calls, or a
/// tool result) may hold: 1 MiB, the documents' limit (owner Q5 (c)).
pub const JOURNAL_ENTRY_LIMIT: usize = 1_048_576;

/// The assistant message of a settled tool turn, journaled with its
/// settlement: its text, its tool calls as JSON and the attempt's taint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnReply {
    pub text: String,
    pub tool_calls_json: String,
    pub taint: Taint,
}

/// An untrusted tool result's text, journaled with its call's finish; its
/// taint is always `Tainted` (AD-10). Review round 2, R6: `label` is the
/// label the result had (`None`: `tool:<tool>`), journaled as the call's
/// result label so a resume rebuilds the result as it was. Story 4.33b
/// (PR 201 review L3): its `Debug` shows the label, the taint and the
/// length, never the text, so a `{:?}` cannot carry model text into a log.
#[derive(Clone, PartialEq, Eq)]
pub struct UntrustedText {
    pub text: String,
    pub taint: Taint,
    pub label: Option<String>,
}

impl std::fmt::Debug for UntrustedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UntrustedText")
            .field("label", &self.label)
            .field("taint", &self.taint)
            .field("bytes", &self.text.len())
            .finish()
    }
}

/// One journaled reply, as the reader returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnReplyRow {
    pub call_id: String,
    pub step_run_id: String,
    pub text: String,
    pub tool_calls_json: String,
    pub taint: Taint,
}

/// One resume's record: the calls it marked lost and their amounts (each
/// at its reservation) in micro-USD and the company currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeRow {
    pub id: String,
    pub run_id: String,
    pub at: String,
    pub lost_usd: i64,
    pub lost_company: i64,
    pub currency: String,
    pub lost: Vec<String>,
}

/// A lost call's status and its ledger settlement (USD, company, currency).
type LostRow = (String, Option<i64>, Option<i64>, Option<String>);

/// The words of an entry over the limit.
pub(crate) fn over_limit(what: &str, bytes: usize) -> StoreError {
    StoreError::Invalid(format!(
        "refused: {what} is {bytes} bytes, over the journal's limit of 1 MiB (1048576 bytes) per entry; it is never cut short, so nothing was written"
    ))
}

/// Checks a reply against the limit and the attempt's committed taint, then
/// journals it for `call_id` (in the settlement's transaction).
pub(crate) fn journal_reply(
    tx: &Transaction,
    call_id: &str,
    reply: &TurnReply,
    now: &str,
) -> Result<(), StoreError> {
    for (what, text) in [
        ("the reply's text", &reply.text),
        ("the reply's tool calls", &reply.tool_calls_json),
    ] {
        if text.len() > JOURNAL_ENTRY_LIMIT {
            return Err(over_limit(what, text.len()));
        }
    }
    let (step_run_id, step_taint): (String, i64) = tx
        .query_row(
            "SELECT c.step_run_id, s.taint FROM model_calls c JOIN step_runs s ON s.id = c.step_run_id WHERE c.id = ?1",
            params![call_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| StoreError::Invalid(format!("call {call_id} not found")))?;
    if taint_of(step_taint).is_tainted() && !reply.taint.is_tainted() {
        return Err(StoreError::Invalid(format!(
            "refused: the reply of call {call_id} is journaled clean, and its attempt is tainted; a reply keeps at least its attempt's taint (AD-10), so nothing was written"
        )));
    }
    tx.execute(
        "INSERT INTO turn_replies (call_id, step_run_id, text, tool_calls_json, taint, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            call_id,
            step_run_id,
            reply.text,
            reply.tool_calls_json,
            flag(reply.taint),
            now
        ],
    )?;
    Ok(())
}

/// Checks an untrusted result: tainted (AD-10) and within the limit.
pub(crate) fn check_result(result: &UntrustedText) -> Result<(), StoreError> {
    if !result.taint.is_tainted() {
        return Err(StoreError::Invalid(
            "refused: a tool result is untrusted, so it is journaled tainted (AD-10); nothing was written".into(),
        ));
    }
    if result.text.len() > JOURNAL_ENTRY_LIMIT {
        return Err(over_limit("the tool result", result.text.len()));
    }
    Ok(())
}

/// `RecordResume`: one record naming `lost`, each a `lost` call of the run
/// that no record names yet; its amounts are their ledger settlements.
pub(crate) fn record(
    tx: &Transaction,
    actor: &Actor,
    run_id: &str,
    lost: &[String],
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { component } if component == "resume") {
        return Err(StoreError::Invalid(format!(
            "refused: only the app's resume records a resume; {} cannot, and nothing was written",
            actor.describe()
        )));
    }
    let known: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1)",
        params![run_id],
        |r| r.get(0),
    )?;
    if !known {
        return Err(StoreError::Invalid(format!(
            "refused: there is no run {run_id}; nothing was written"
        )));
    }
    let (mut usd, mut company) = (0i64, 0i64);
    let mut currency: Option<String> = None;
    for call in lost {
        let row: Option<LostRow> = tx
            .query_row(
                "SELECT c.status, l.settled_micro_usd, l.settled_micro_company, l.currency
                 FROM model_calls c JOIN step_runs s ON s.id = c.step_run_id
                 LEFT JOIN ledger l ON l.model_call_id = c.id
                 WHERE c.id = ?1 AND s.run_id = ?2",
                params![call, run_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((status, settled_usd, settled_company, cur)) = row else {
            return Err(StoreError::Invalid(format!(
                "refused: call {call} is not a call of run {run_id}; nothing was written"
            )));
        };
        if status != "lost" {
            return Err(StoreError::Invalid(format!(
                "refused: call {call} is {status}, not lost; a resume names only the calls it marked lost, and nothing was written"
            )));
        }
        usd += settled_usd.unwrap_or(0);
        company += settled_company.unwrap_or(0);
        currency = currency.or(cur);
    }
    let currency = match currency {
        Some(c) => c,
        None => tx
            .query_row(
                "SELECT l.currency FROM ledger l JOIN model_calls c ON c.id = l.model_call_id
                 JOIN step_runs s ON s.id = c.step_run_id
                 WHERE s.run_id = ?1 AND l.currency IS NOT NULL ORDER BY l.rowid DESC LIMIT 1",
                params![run_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default(),
    };
    // Review round 2, R2: the person who asked for this resume, as the
    // `run.resume_asked` entry the resume wrote as them names them.
    let by: Option<String> = tx
        .query_row(
            "SELECT actor FROM audit_log WHERE action = 'run.resume_asked' AND target = ?1 ORDER BY seq DESC LIMIT 1",
            params![run_id],
            |r| r.get(0),
        )
        .optional()?;
    let by: Option<serde_json::Value> = by.and_then(|a| serde_json::from_str(&a).ok());
    let id = new_id();
    tx.execute(
        "INSERT INTO run_resumes (id, run_id, at, lost_usd, lost_company, currency) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, run_id, now, usd, company, currency],
    )?;
    for call in lost {
        tx.execute(
            "INSERT INTO resume_lost_calls (resume_id, call_id) VALUES (?1, ?2)",
            params![id, call],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(..) => StoreError::Invalid(format!(
                "refused: call {call} is named lost by another resume already; nothing was written"
            )),
            other => other.into(),
        })?;
    }
    Ok(vec![(
        "run.resumed".into(),
        run_id.to_string(),
        Some(json!({
            "resume_id": id,
            "lost": lost,
            "lost_calls": lost.len(),
            "lost_micro_usd": usd,
            "lost_micro_company": company,
            "currency": currency,
            "by": by,
        })),
    )])
}

/// Whether run `?1` waits on a person: at an open gate, or at a person's
/// hand-off review not yet resolved (a resolved, unapplied one is resumed).
const WAITS: &str =
    "SELECT EXISTS (SELECT 1 FROM step_runs s WHERE s.run_id = ?1 AND (s.status = 'waiting_human'
            OR (s.status = 'waiting_review' AND EXISTS (SELECT 1 FROM run_hand_offs h
                WHERE h.run_id = s.run_id AND h.from_step = s.step_key AND h.review_person = 1)
            AND NOT EXISTS (SELECT 1 FROM inbox_items i WHERE i.step_run_id = s.id
                AND i.review_delivery IS NOT NULL AND i.status = 'resolved'))))";

/// Whether the run `run_id` is interrupted (Design Notes, "Interrupted,
/// defined"): unfinished, not queued, and no step waits for a person.
pub(crate) fn interrupted_in(tx: &Transaction, run_id: &str) -> Result<bool, StoreError> {
    let status: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT status, finished_at FROM runs WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((status, finished)) = status else {
        return Ok(false);
    };
    if finished.is_some()
        || matches!(
            status.as_str(),
            "succeeded" | "failed" | "cancelled" | "queued"
        )
    {
        return Ok(false);
    }
    let waits: bool = tx.query_row(WAITS, params![run_id], |r| r.get(0))?;
    Ok(!waits)
}

/// `CancelInterruptedRun` (Q6, a person's `agentic stop`): each open call
/// lost at its reservation, each issued tool call failed, each running step
/// and the run cancelled, in the caller's transaction. Queued steps stay
/// queued and never start.
pub(crate) fn cancel_interrupted(
    tx: &Transaction,
    actor: &Actor,
    run_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(StoreError::Invalid(format!(
            "refused: only a person stops an interrupted run; {} cannot, and nothing was changed",
            actor.describe()
        )));
    }
    if !interrupted_in(tx, run_id)? {
        return Err(StoreError::Invalid(format!(
            "refused: run {run_id} is not interrupted (it has finished, is queued, or waits for a person), so it is not stopped this way; nothing was changed"
        )));
    }
    let mut entries = Vec::new();
    let open: Vec<String> = {
        let mut st = tx.prepare(
            "SELECT c.id FROM model_calls c JOIN step_runs s ON s.id = c.step_run_id WHERE s.run_id = ?1 AND c.settled = 0 ORDER BY c.rowid",
        )?;
        st.query_map(params![run_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    for call in &open {
        let args = crate::ledger::mark_lost(tx, call, now)?;
        entries.push((
            "model_call.lost".into(),
            call.clone(),
            Some(serde_json::Value::Object(args)),
        ));
    }
    // Story 12.25: so are its open uses of a paid service.
    entries.extend(crate::service_spend::close_run(tx, actor, run_id, now)?);
    let tools = tx.execute(
        "UPDATE tool_calls SET status = 'failed', finished_at = ?2, result_kind = 'untrusted', result_label = 'tool:' || tool
         WHERE status = 'issued' AND step_run_id IN (SELECT id FROM step_runs WHERE run_id = ?1)",
        params![run_id, now],
    )?;
    let steps = tx.execute(
        "UPDATE step_runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE run_id = ?1 AND status = 'running'",
        params![run_id, now],
    )?;
    crate::finish_run(tx, run_id, "cancelled", now)?;
    entries.push((
        "run.cancelled".into(),
        run_id.to_string(),
        Some(json!({
            "was": "interrupted",
            "lost_calls": open.len(),
            "failed_tool_calls": tools,
            "cancelled_steps": steps,
        })),
    ));
    Ok(entries)
}

impl Reader {
    /// The runs `agentic resume` takes, oldest first: unfinished, not
    /// queued, and with no step waiting for a person (a run that only waits
    /// at an open gate is not interrupted).
    pub fn interrupted_runs(&self) -> Result<Vec<RunRow>, StoreError> {
        let mut out = Vec::new();
        for run in self.unfinished_runs()? {
            if run.status == "queued" {
                continue;
            }
            let waits: bool = self.conn.query_row(WAITS, params![run.id], |r| r.get(0))?;
            if !waits {
                out.push(run);
            }
        }
        Ok(out)
    }

    /// The journaled replies of one step attempt, in call order.
    pub fn turn_replies(&self, step_run_id: &str) -> Result<Vec<TurnReplyRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT r.call_id, r.step_run_id, r.text, r.tool_calls_json, r.taint
             FROM turn_replies r JOIN model_calls c ON c.id = r.call_id
             WHERE r.step_run_id = ?1 ORDER BY c.call_seq",
        )?;
        let rows = st.query_map(params![step_run_id], |r| {
            Ok(TurnReplyRow {
                call_id: r.get(0)?,
                step_run_id: r.get(1)?,
                text: r.get(2)?,
                tool_calls_json: r.get(3)?,
                taint: taint_of(r.get(4)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The resume records of a run, oldest first, each with its lost calls.
    pub fn resumes(&self, run_id: &str) -> Result<Vec<ResumeRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, run_id, at, lost_usd, lost_company, currency FROM run_resumes WHERE run_id = ?1 ORDER BY at, rowid",
        )?;
        let rows: Vec<ResumeRow> = st
            .query_map(params![run_id], |r| {
                Ok(ResumeRow {
                    id: r.get(0)?,
                    run_id: r.get(1)?,
                    at: r.get(2)?,
                    lost_usd: r.get(3)?,
                    lost_company: r.get(4)?,
                    currency: r.get(5)?,
                    lost: Vec::new(),
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for mut row in rows {
            let mut st = self.conn.prepare(
                "SELECT call_id FROM resume_lost_calls WHERE resume_id = ?1 ORDER BY rowid",
            )?;
            row.lost = st
                .query_map(params![row.id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            out.push(row);
        }
        Ok(out)
    }

    /// Review round 2, R9: how many `model.fallback_used` entries name the
    /// seat `seat` switching from the Account `from_account` at or after
    /// `since` (a switch's entry is written right after its settle).
    pub fn fallbacks_since(
        &self,
        seat: &str,
        from_account: &str,
        since: &str,
    ) -> Result<usize, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'model.fallback_used' AND target = ?1 AND json_extract(args, '$.from_account') = ?2 AND at >= ?3",
            params![seat, from_account, since],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// Review round 2, R4: when each resume of the run `run_id` began (its
    /// `run.resume_asked` entry, written as the person before anything
    /// else), oldest first.
    pub fn resume_asks(&self, run_id: &str) -> Result<Vec<String>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT at FROM audit_log WHERE action = 'run.resume_asked' AND target = ?1 ORDER BY seq",
        )?;
        let rows = st.query_map(params![run_id], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Review round 2, R4: every journal time of the attempt `step_run_id`
    /// (its own row, its calls' reservations and settlements, its tool
    /// calls' times), oldest first.
    pub fn write_times_of(&self, step_run_id: &str) -> Result<Vec<String>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT t FROM (
                 SELECT COALESCE(
                     (SELECT MIN(created_at) FROM prompt_parts WHERE step_run_id = ?1 AND call_seq = 0),
                     (SELECT started_at FROM step_runs WHERE id = ?1)) AS t
                 UNION ALL SELECT updated_at FROM step_runs WHERE id = ?1
                 UNION ALL SELECT created_at FROM model_calls WHERE step_run_id = ?1
                 UNION ALL SELECT settled_at FROM model_calls WHERE step_run_id = ?1
                 UNION ALL SELECT created_at FROM tool_calls WHERE step_run_id = ?1
                 UNION ALL SELECT finished_at FROM tool_calls WHERE step_run_id = ?1
             ) WHERE t IS NOT NULL ORDER BY t",
        )?;
        let rows = st.query_map(params![step_run_id], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 4.23 (AD-27 *Today line*, AD-8): when the attempt
    /// `step_run_id` started on the writer's clock: its
    /// prompt's journal time (its `call_seq` 0 parts are written by
    /// the start's own transaction, at the writer's time), else its
    /// `started_at` (an attempt journaled with no prompt). Since 4.23 `started_at`
    /// is the engine's instant (the run's `Clock`), so the wall clock an
    /// attempt has used is measured from this instead, on the one clock
    /// every other journal time of the attempt is written on. The two are
    /// the same clock in a shipped build. `None` for an unknown attempt.
    pub fn start_write_of(&self, step_run_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(
                 (SELECT MIN(created_at) FROM prompt_parts WHERE step_run_id = ?1 AND call_seq = 0),
                 (SELECT started_at FROM step_runs WHERE id = ?1))",
            params![step_run_id],
            |r| r.get(0),
        )?)
    }

    /// When the attempt `step_run_id` last wrote to the journal: the latest
    /// of its own row, its calls' reservations and settlements and its tool
    /// calls' times (Q4: a resumed attempt's wall clock counts from its start
    /// to this, never the time it was down). `None` for an unknown attempt.
    pub fn last_write_of(&self, step_run_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self.conn.query_row(
            "SELECT MAX(t) FROM (
                 SELECT updated_at AS t FROM step_runs WHERE id = ?1
                 UNION ALL SELECT created_at FROM model_calls WHERE step_run_id = ?1
                 UNION ALL SELECT settled_at FROM model_calls WHERE step_run_id = ?1
                 UNION ALL SELECT created_at FROM tool_calls WHERE step_run_id = ?1
                 UNION ALL SELECT finished_at FROM tool_calls WHERE step_run_id = ?1
             )",
            params![step_run_id],
            |r| r.get(0),
        )?)
    }
}
