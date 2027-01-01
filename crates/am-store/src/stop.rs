//! A person's stop of a run (epic 3 story 11; AD-8, AD-9, AD-10, AD-20,
//! AD-24, AD-25, AD-28 as amended 2026-12-02; owner answers 2026-12-02: Q1
//! a graceful stop only, Q2 release at zero only on the journal's proof, a
//! run waiting at a gate cancelled and its item closed "run cancelled"),
//! migration 0019.
//!
//! - [`stop_run`] is `WriteCommand::StopRun` (the engine's at a safe point,
//!   or `agentic stop`'s direct path): one transaction, `Actor::Human` only, that leaves no
//!   reservation of the run open. The call in flight settles from the usage
//!   the provider reported, else at its reservation, and is released at
//!   zero only when its `sent` mark is `no`; every other open call of the
//!   run is marked lost at its reservation; issued tool calls fail as
//!   untrusted; the item a waiting step waits on (or a decision a person
//!   recorded and the engine never applied) is closed `run_cancelled`,
//!   deciding nothing; the running and waiting steps and the run become
//!   `cancelled`. No taint, input, prompt part, row, document or tool
//!   result changes, and nothing is deleted.
//! - [`mark_sent`] is `WriteCommand::MarkSent`: the engine's journaled
//!   "about to send", committed before `provider.stream` (AD-8), so a call
//!   still at `no` is proven never sent. It writes no audit entry of its
//!   own (the call's reservation and settlement are each audited).
//! - The audit holds ids, amounts, counts and fixed words, never text
//!   (AD-25).

use am_domain::Actor;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::{Entry, Reader, StoreError};

/// The call in flight when a stop lands (plan D3): its id, the usage its
/// provider reported with the cancelled outcome, and whether the engine
/// asks to release it (only when the stop landed before its `sent` mark
/// committed; the writer and a trigger refuse a release otherwise).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopCall {
    pub call_id: String,
    pub usage: Option<am_domain::Usage>,
    pub release: bool,
}

/// How a stop was asked for (plan D4), audited as `by`: `agentic stop`
/// (its SIGTERM, or its direct path through the store), an interrupt
/// (SIGINT, SIGHUP, SIGQUIT, or a terminal's Ctrl-C), or a caller that
/// named none (a run's cancel token).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopBy {
    /// `agentic stop`'s SIGTERM, reaching the engine of the holder.
    AgenticStop,
    /// SIGINT, SIGHUP, SIGQUIT or a terminal's Ctrl-C, reaching the engine.
    Interrupt,
    /// The engine's run token, with no ask named.
    Token,
    /// `agentic stop`'s direct path through the store (no live holder, or a
    /// run waiting at a gate): audited as `agentic stop`.
    Direct,
}

impl StopBy {
    pub fn as_str(self) -> &'static str {
        match self {
            StopBy::AgenticStop | StopBy::Direct => "agentic stop",
            StopBy::Interrupt => "interrupt",
            StopBy::Token => "stop",
        }
    }
}

/// What [`stop_run`] did: its audit entries, or nothing at all for a run
/// already `cancelled` (story 3.18's `no change`: nothing is written).
pub(crate) enum Stopped {
    Done(Vec<Entry>),
    AlreadyCancelled,
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was changed"))
}

/// `StopRun` in the caller's transaction. Every `by` but
/// [`StopBy::Direct`] is the engine's stop at its safe point (the run was
/// running in this process); `Direct` is a stop through the store
/// (`agentic stop`'s direct path).
pub(crate) fn stop_run(
    tx: &Transaction,
    actor: &Actor,
    run_id: &str,
    calls: &[crate::StopCall],
    by: StopBy,
    nonce: Option<&str>,
    now: &str,
) -> Result<Stopped, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person stops a run (AD-20, AD-24); {} cannot",
            actor.describe()
        )));
    }
    let row: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT status, finished_at FROM runs WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((status, finished)) = row else {
        return Err(refused(format!("there is no run {run_id}")));
    };
    if status == "cancelled" {
        return Ok(Stopped::AlreadyCancelled);
    }
    if finished.is_some() || matches!(status.as_str(), "succeeded" | "failed") {
        return Err(refused(format!(
            "run {run_id} has finished ({status}), so it is not stopped"
        )));
    }
    if status == "queued" {
        return Err(refused(format!(
            "run {run_id} is queued and never started; `agentic stop` cancels a queued run with its own command"
        )));
    }
    let waiting = waits(tx, run_id)?;
    let was = if waiting {
        "waiting"
    } else if by != StopBy::Direct || !calls.is_empty() {
        "running"
    } else {
        "interrupted"
    };
    let mut entries: Vec<Entry> = Vec::new();
    let actor_json =
        serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    // The calls in flight (one per branch, story 3.14): released on
    // proof, else settled.
    let mut released = 0usize;
    for c in calls {
        if settle_cancelled_call(tx, run_id, c, now, &mut entries)? {
            released += 1;
        }
    }
    // Every other open call of the run: lost at its reservation.
    let open: Vec<String> = {
        let mut st = tx.prepare(
            "SELECT c.id FROM model_calls c JOIN step_runs s ON s.id = c.step_run_id WHERE s.run_id = ?1 AND c.settled = 0 ORDER BY c.rowid",
        )?;
        st.query_map(params![run_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    for id in &open {
        let args = crate::ledger::mark_lost(tx, id, now)?;
        entries.push((
            "model_call.lost".into(),
            id.clone(),
            Some(Value::Object(args)),
        ));
    }
    // Story 12.25: so are its open uses of a paid service.
    entries.extend(crate::service_spend::close_run(tx, actor, run_id, now)?);
    // Story 4.8, review round 1 (M1): an approved or running
    // external-effect call goes back to the person, with its Failure item.
    entries.extend(crate::approval::return_on_stop(tx, run_id, now)?);
    // Issued tool calls fail, their result untrusted (AD-10); a finished
    // one keeps its status and result.
    let issued: Vec<String> = {
        let mut st = tx.prepare(
            "SELECT t.id FROM tool_calls t JOIN step_runs s ON s.id = t.step_run_id WHERE s.run_id = ?1 AND t.status = 'issued' ORDER BY t.rowid",
        )?;
        st.query_map(params![run_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    for id in &issued {
        tx.execute(
            "UPDATE tool_calls SET status = 'failed', finished_at = ?2, result_kind = 'untrusted', result_label = 'tool:' || tool WHERE id = ?1 AND status = 'issued'",
            params![id, now],
        )?;
        entries.push((
            "tool_call.finished".into(),
            id.clone(),
            Some(json!({"status": "failed"})),
        ));
    }
    // The item a waiting step waits on, and a decision a person recorded
    // that the engine never applied: closed `run_cancelled`, deciding
    // nothing (AD-28 as amended). No other item is touched.
    let mut to_close: Vec<(String, String)> = {
        let mut st = tx.prepare(&format!(
            "SELECT i.id, i.kind FROM inbox_items i JOIN step_runs s ON s.id = i.step_run_id
             WHERE i.run_id = ?1 AND i.closed IS NULL AND (
                   (i.status = 'open' AND s.status = 'waiting_human')
                OR (i.status = 'resolved' AND s.status = 'running'
                    AND (i.kind = 'review'
                         OR (i.kind = 'question' AND EXISTS (
                             SELECT 1 FROM context_overflows o WHERE o.item_id = i.id AND o.applied_at IS NULL))))
                OR {FAN_IN_UNAPPLIED}
                OR (i.review_delivery IS NOT NULL AND i.status IN ('open', 'resolved')
                    AND s.status IN ('waiting_review', 'succeeded') AND i.expired_at IS NULL
                    AND EXISTS (SELECT 1 FROM handoff_deliveries d
                                WHERE d.id = i.review_delivery AND d.review = 'held')))
             ORDER BY i.rowid"
        ))?;
        st.query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    // Story 4.33b (PR 201 builder question 3): every open Proposal item of
    // the run, a person's re-proposal's too (it names no step run), closes
    // with it, so a stopped run's Proposal is never applied.
    {
        let mut st = tx.prepare(
            "SELECT i.id, i.kind FROM inbox_items i
             WHERE i.run_id = ?1 AND i.kind = 'proposal' AND i.status = 'open'
               AND i.closed IS NULL
             ORDER BY i.rowid",
        )?;
        let proposals: Vec<(String, String)> = st
            .query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for p in proposals {
            if !to_close.contains(&p) {
                to_close.push(p);
            }
        }
    }
    for (item, kind) in &to_close {
        tx.execute(
            "UPDATE inbox_items SET closed = 'run_cancelled', closed_at = ?2, closed_by = ?3 WHERE id = ?1 AND closed IS NULL",
            params![item, now, actor_json],
        )?;
        entries.push((
            "inbox.closed".into(),
            item.clone(),
            Some(json!({
                "closed": "run_cancelled",
                "item": item,
                "kind": kind,
            })),
        ));
    }
    // The running and waiting steps end `cancelled` (AD-8's edges from
    // `running`, `waiting_human` and, story 3.14, `waiting_branches`);
    // queued steps (and queued branches) stay queued and never start.
    // Story 3.16 (DR-247): a producer waiting for its review and its review
    // step run, queued or running, end `cancelled` too.
    let steps: Vec<String> = {
        let mut st = tx.prepare(
            "SELECT id FROM step_runs WHERE run_id = ?1
               AND (status IN ('running', 'waiting_human', 'waiting_branches', 'waiting_review')
                    OR (status = 'queued' AND review_of IS NOT NULL))
             ORDER BY seq, attempt, rowid",
        )?;
        st.query_map(params![run_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    // Story 3.16b: a held document version of a stopped run fails, kept
    // (marked before its producer ends).
    entries.extend(crate::documents::fail_held(tx, run_id)?);
    for id in &steps {
        tx.execute(
            "UPDATE step_runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        entries.push((
            "step.finished".into(),
            id.clone(),
            Some(json!({"output_sha256": null, "status": "cancelled"})),
        ));
    }
    crate::finish_run(tx, run_id, "cancelled", now)?;
    entries.push((
        "run.cancelled".into(),
        run_id.to_string(),
        Some(json!({
            "by": by.as_str(),
            "cancelled_steps": steps.len(),
            "closed_items": to_close.len(),
            "failed_tool_calls": issued.len(),
            "lost_calls": open.len(),
            // Review round 2, N1: the stop request's nonce, as `agentic
            // stop` printed it (none for a stop with no request).
            "nonce": nonce,
            "released_calls": released,
            "settled_calls": calls.len() - released,
            "was": was,
        })),
    ));
    // Story 3.15 (DR-246; owner Q6): its pending deliveries and the queued
    // runs its hand-offs made end with it; a started one keeps going.
    entries.extend(crate::handoff::stop(tx, run_id, now)?);
    Ok(Stopped::Done(entries))
}

/// Whether a step of the run waits for a person, or a person's decision
/// on it waits for the engine's apply. Review round 1, item 16: a producer
/// `waiting_review` waits for a person only when its reviewer is one (as
/// resume.rs reads it); an AI review is running or interrupted.
fn waits(conn: &Connection, run_id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM step_runs s WHERE s.run_id = ?1 AND (s.status = 'waiting_human'
                OR (s.status = 'waiting_review' AND EXISTS (SELECT 1 FROM run_hand_offs h
                    WHERE h.run_id = s.run_id AND h.from_step = s.step_key AND h.review_person = 1))))
             OR EXISTS (SELECT 1 FROM inbox_items i JOIN step_runs s ON s.id = i.step_run_id
                        WHERE i.run_id = ?1 AND i.status = 'resolved' AND s.status = 'running' AND i.closed IS NULL
                          AND (i.kind = 'review'
                               OR (i.kind = 'question' AND EXISTS (
                                   SELECT 1 FROM context_overflows o WHERE o.item_id = i.id AND o.applied_at IS NULL))))
             OR EXISTS (SELECT 1 FROM inbox_items i JOIN step_runs s ON s.id = i.step_run_id
                        WHERE i.run_id = ?1 AND i.closed IS NULL AND {FAN_IN_UNAPPLIED})"
        ),
        params![run_id],
        |r| r.get(0),
    )?)
}

impl Reader {
    /// Story 5.6 (DR-248): the ids of the unfinished runs that wait for a
    /// person, oldest first, by the rule a stop audits `was: waiting` with.
    /// A run some process still drives in another branch may be among them.
    pub fn waiting_runs(&self) -> Result<Vec<String>, StoreError> {
        let mut waiting = Vec::new();
        for run in self.unfinished_runs()? {
            if run.status != "queued" && waits(&self.conn, &run.id)? {
                waiting.push(run.id);
            }
        }
        Ok(waiting)
    }

    /// Epic connectors-sources story 65 (owner, 2027-01-02): the ids of the
    /// unfinished runs whose hand-off is held for an AI review and that wait
    /// for no person, oldest first. One that a process drives is among them.
    pub fn runs_held_for_an_ai(&self) -> Result<Vec<String>, StoreError> {
        let mut held = Vec::new();
        for run in self.unfinished_runs()? {
            if held_for_an_ai(&self.conn, &run.id)? {
                held.push(run.id);
            }
        }
        Ok(held)
    }
}

/// Story 65: whether `run_id` is unfinished, waits for no person and has a
/// hand-off held for an AI review. One that the review passed on to a person
/// has an Inbox item, and is that person's.
pub(crate) fn held_for_an_ai(conn: &Connection, run_id: &str) -> Result<bool, StoreError> {
    let held: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM handoff_deliveries d JOIN runs r ON r.id = d.from_run
          WHERE r.id = ?1 AND d.review = 'held' AND r.finished_at IS NULL
            AND r.status NOT IN ('queued', 'succeeded', 'failed', 'cancelled'))
         AND NOT EXISTS (SELECT 1 FROM handoff_deliveries d JOIN inbox_items i ON i.review_delivery = d.id
          WHERE d.from_run = ?1 AND d.review = 'held')",
        params![run_id],
        |r| r.get(0),
    )?;
    Ok(held && !waits(conn, run_id)?)
}

/// Story 3.14 (D14): a fan-in Question a person answered and the engine
/// has not applied, as a condition on `i` (the item) and `s` (its step): a
/// Retry leaves the fan-in `waiting_human`; Continue and Fail move it to a
/// `running` that never started. Each is applied by the fan-in moving on.
pub(crate) const FAN_IN_UNAPPLIED: &str = "(i.kind = 'question' AND i.status = 'resolved'
    AND ((i.choice = 'retry_branches' AND s.status = 'waiting_human')
      OR (i.choice IN ('continue_with_finished', 'fail_run') AND s.status = 'running' AND s.started_at IS NULL)))";

/// One call a stop or a join cancel names (owner Q2; AD-9 as amended): released at
/// zero only when it asks to be and its `sent` mark is `no`, else settled
/// from the usage its provider reported, or at its reservation. Refused
/// for a call of another run or one settled already. Pushes its entry;
/// returns whether it was released.
pub(crate) fn settle_cancelled_call(
    tx: &Transaction,
    run_id: &str,
    c: &StopCall,
    now: &str,
    entries: &mut Vec<Entry>,
) -> Result<bool, StoreError> {
    let found: Option<(String, i64, Option<String>)> = tx
        .query_row(
            "SELECT s.run_id, c.settled, c.sent FROM model_calls c JOIN step_runs s ON s.id = c.step_run_id WHERE c.id = ?1",
            params![c.call_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((of_run, settled, sent)) = found else {
        return Err(refused(format!("there is no model call {}", c.call_id)));
    };
    if of_run != run_id {
        return Err(refused(format!(
            "model call {} is not a call of run {run_id}",
            c.call_id
        )));
    }
    if settled != 0 {
        return Err(refused(format!(
            "model call {} has settled already, so the stop does not settle it",
            c.call_id
        )));
    }
    if c.release {
        if sent.as_deref() != Some("no") {
            return Err(refused(format!(
                "model call {} may have been sent (its sent mark is {}), so it is never released at zero; it settles at its reservation (owner Q2)",
                c.call_id,
                sent.as_deref().unwrap_or("missing")
            )));
        }
        let args = crate::ledger::release(tx, &c.call_id, now)?;
        entries.push((
            "model_call.released".into(),
            c.call_id.clone(),
            Some(Value::Object(args)),
        ));
        Ok(true)
    } else {
        let settled = crate::ledger::settle(tx, &c.call_id, c.usage, now)?;
        entries.push((
            "model_call.settled".into(),
            c.call_id.clone(),
            Some(Value::Object(settled.args())),
        ));
        Ok(false)
    }
}

/// `MarkSent`: the engine journals that it is about to send the open call
/// `call_id` (`no → yes`, once); the writer audits it `model_call.sent`
/// in the same transaction (manager, 2026-12-02; DR-249).
pub(crate) fn mark_sent(tx: &Transaction, actor: &Actor, call_id: &str) -> Result<(), StoreError> {
    let refuse = |why: String| StoreError::Invalid(format!("refused: {why}; nothing was written"));
    if !matches!(actor, Actor::System { component } if component == "engine") {
        return Err(refuse(format!(
            "only the app's engine marks a model call sent; {} cannot",
            actor.describe()
        )));
    }
    let found: Option<(i64, Option<String>, String)> = tx
        .query_row(
            "SELECT settled, sent, status FROM model_calls WHERE id = ?1",
            params![call_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((settled, sent, status)) = found else {
        return Err(refuse(format!("there is no model call {call_id}")));
    };
    if settled != 0 {
        return Err(refuse(format!(
            "model call {call_id} is {status}, so it is never sent"
        )));
    }
    match sent.as_deref() {
        Some("no") => {}
        Some(mark) => {
            return Err(refuse(format!(
                "model call {call_id} is marked sent already ({mark})"
            )));
        }
        None => {
            return Err(refuse(format!(
                "model call {call_id} was reserved before the sent mark existed"
            )));
        }
    }
    tx.execute(
        "UPDATE model_calls SET sent = 'yes' WHERE id = ?1 AND sent = 'no' AND settled = 0",
        params![call_id],
    )?;
    Ok(())
}
