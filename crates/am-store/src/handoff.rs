//! Epic 3 story 15 (AD-8, AD-10, AD-24, AD-41, AD-43, AD-44's hand-off
//! half; DR-177, DR-246; owner answers of 2026-12-02): cross-department
//! hand-offs at the store.
//!
//! A run pins its hand-off declarations when it is created (or a queued run
//! starts): config ids only. On the success commit of an attempt of a
//! declaring step the store itself writes one `handoff_deliveries` row in
//! the same transaction, every provenance column read from the journal it
//! holds and the label built from them (C2): the command that finishes the
//! step supplies nothing of it. A delivery into a step of the same run is
//! read by the receiving attempt's `handoff` input; one into another
//! workflow becomes one queued run through [`deliver`], once (UNIQUE
//! `handoff_id`). A person's stop cancels the pending deliveries of the run
//! and the queued runs they made (DR-246, owner Q6).

use am_domain::config_names::is_config_id;
use am_domain::{Actor, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use crate::{Entry, NewBranch, StoreError, flag, taint_of};

/// What a hand-off carries (AD-41): the sending attempt's output, the
/// version of its own document it wrote (with the document's owning team,
/// from config, DR-177), or the rows of its own table it wrote (owner Q2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandOffPayload {
    Output,
    Document { document_id: String, team: String },
    Rows { table_id: String },
}

impl HandOffPayload {
    fn kind(&self) -> &'static str {
        match self {
            HandOffPayload::Output => "output",
            HandOffPayload::Document { .. } => "document",
            HandOffPayload::Rows { .. } => "rows",
        }
    }
}

/// One hand-off a run declares, pinned with the run (D6): config ids only.
/// `to_step` names a later step of the same run (a delivery into a step),
/// `None` the first step of `to_workflow` (a delivery into a workflow).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHandOff {
    pub from_step: String,
    pub from_team: String,
    pub to_teams: Vec<String>,
    pub to_workflow: String,
    pub to_step: Option<String>,
    pub payload: HandOffPayload,
    /// Story 3.16 (AD-42, AD-16): the hand-off's review, pinned with it;
    /// `None` for a hand-off that is not reviewed.
    pub review: Option<crate::NewReview>,
}

/// One delivery, as journaled (AD-41, AD-43).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRow {
    pub id: String,
    pub from_run: String,
    pub from_step_run: String,
    pub from_step: String,
    pub from_workflow: String,
    pub from_team: String,
    pub from_seat: String,
    pub payload_kind: String,
    pub payload_step_run: Option<String>,
    pub payload_document_version: Option<String>,
    pub payload_document: Option<String>,
    pub payload_table: Option<String>,
    pub snapshot_seq: Option<i64>,
    pub payload_version: i64,
    pub label: String,
    pub taint: Taint,
    pub to_teams: Vec<String>,
    pub to_workflow: String,
    pub to_step: Option<String>,
    pub to_run: Option<String>,
    pub status: String,
    pub created_at: String,
    /// Story 3.16 (plan decision 1): `held` while its review is open, then how the hold
    /// ended; `None` for a delivery that is not reviewed.
    pub review: Option<String>,
}

/// A row a `rows` payload carries, at the after-image it had at the
/// sending commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredRow {
    pub row_id: String,
    pub seq: i64,
}

/// How a run came to be (D14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOrigin {
    pub origin: String,
    pub parent_run: Option<String>,
    pub handoff_id: Option<String>,
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

/// Pins `hand_offs` with the run `run_id`, whose steps are `steps` and
/// whose fan-out steps have `branches` (D6, D13): each id a config id, a
/// sending step of the run that is not a fan-out step, at most one per
/// step, a step target later in the run, a receiving team named.
pub(crate) fn pin(
    tx: &Transaction,
    run_id: &str,
    steps: &[String],
    branches: &[NewBranch],
    hand_offs: &[NewHandOff],
) -> Result<(), StoreError> {
    let mut seen: Vec<&str> = Vec::new();
    for h in hand_offs {
        let mut ids: Vec<(&str, &str)> = vec![
            ("from_step", &h.from_step),
            ("from_team", &h.from_team),
            ("to_workflow", &h.to_workflow),
        ];
        ids.extend(h.to_teams.iter().map(|t| ("to_teams", t.as_str())));
        if let Some(s) = &h.to_step {
            ids.push(("to_step", s));
        }
        match &h.payload {
            HandOffPayload::Output => {}
            HandOffPayload::Document { document_id, team } => {
                ids.push(("document_id", document_id));
                ids.push(("team", team));
            }
            HandOffPayload::Rows { table_id } => ids.push(("table_id", table_id)),
        }
        // The value is never echoed (C2): only the field it was given in.
        if let Some((field, _)) = ids.iter().find(|(_, id)| !is_config_id(id)) {
            return Err(refused(format!(
                "a hand-off is declared with config ids only, and its `{field}` is not one"
            )));
        }
        if h.to_teams.is_empty() {
            return Err(refused(format!(
                "the hand-off of step `{}` names no receiving team",
                h.from_step
            )));
        }
        let Some(from) = steps.iter().position(|s| s == &h.from_step) else {
            return Err(refused(format!(
                "the hand-off names step `{}`, which the run does not have",
                h.from_step
            )));
        };
        if branches.iter().any(|b| b.step_key == h.from_step) {
            return Err(refused(format!(
                "step `{}` is a fan-out step, which sends no hand-off (its fan-in does)",
                h.from_step
            )));
        }
        if let Some(to) = &h.to_step {
            match steps.iter().position(|s| s == to) {
                Some(i) if i > from => {}
                _ => {
                    return Err(refused(format!(
                        "the hand-off of step `{}` names step `{to}`, which is not a later step of the run",
                        h.from_step
                    )));
                }
            }
        }
        if let Some(r) = &h.review {
            crate::review::check_pin(r)?;
        }
        if seen.contains(&h.from_step.as_str()) {
            return Err(refused(format!(
                "step `{}` declares a second hand-off, and a step declares at most one",
                h.from_step
            )));
        }
        seen.push(&h.from_step);
        let (doc, doc_team, table) = match &h.payload {
            HandOffPayload::Output => (None, None, None),
            HandOffPayload::Document { document_id, team } => {
                (Some(document_id.as_str()), Some(team.as_str()), None)
            }
            HandOffPayload::Rows { table_id } => (None, None, Some(table_id.as_str())),
        };
        let r = h.review.as_ref();
        tx.execute(
            "INSERT INTO run_hand_offs (run_id, from_step, from_team, to_teams, to_workflow, to_step, payload_kind, payload_document, payload_document_team, payload_table, review_seat, review_team, review_person, review_max_returns, review_timeout_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                run_id,
                h.from_step,
                h.from_team,
                serde_json::to_string(&h.to_teams).unwrap_or_else(|_| "[]".into()),
                h.to_workflow,
                h.to_step,
                h.payload.kind(),
                doc,
                doc_team,
                table,
                r.map(|r| r.seat.as_str()),
                r.map(|r| r.team.as_str()),
                r.map(|r| i64::from(r.person)),
                r.map(|r| i64::from(r.max_returns)),
                r.and_then(|r| r.timeout_ms)
            ],
        )?;
    }
    Ok(())
}

struct Declared {
    from_team: String,
    to_teams: String,
    to_workflow: String,
    to_step: Option<String>,
    kind: String,
    document: Option<String>,
    document_team: Option<String>,
    table: Option<String>,
    reviewed: bool,
}

/// On the success commit of the attempt `step_run_id`: when its step
/// declares a hand-off and it is not a branch, the one delivery, written
/// here from the journal (D6, C2), with its `handoff.delivered` entry.
/// Review round 1, item 3: a payload that cannot be formed never refuses
/// the success (the attempt's work and its money are committed, AD-8,
/// AD-9): the delivery is recorded `refused` with a fixed reason and no
/// payload, with one Failure item on the attempt and a `handoff.refused`
/// entry; the receiving step then has nothing to read and fails before it
/// starts, in words.
pub(crate) fn on_success(
    tx: &Transaction,
    step_run_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let (run_id, step_key, branch_key, attempt, status, seat, taint, output): (
        String,
        String,
        String,
        i64,
        String,
        Option<String>,
        i64,
        Option<String>,
    ) = tx.query_row(
        "SELECT run_id, step_key, branch_key, attempt, status, seat, taint, output FROM step_runs WHERE id = ?1",
        params![step_run_id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        },
    )?;
    // Story 3.16 (plan decision 2): a reviewed attempt's success is `waiting_review`.
    if !matches!(status.as_str(), "succeeded" | "waiting_review") || !branch_key.is_empty() {
        return Ok(Vec::new());
    }
    let declared: Option<Declared> = tx
        .query_row(
            "SELECT from_team, to_teams, to_workflow, to_step, payload_kind, payload_document, payload_document_team, payload_table, review_seat IS NOT NULL FROM run_hand_offs WHERE run_id = ?1 AND from_step = ?2",
            params![run_id, step_key],
            |r| {
                Ok(Declared {
                    from_team: r.get(0)?,
                    to_teams: r.get(1)?,
                    to_workflow: r.get(2)?,
                    to_step: r.get(3)?,
                    kind: r.get(4)?,
                    document: r.get(5)?,
                    document_team: r.get(6)?,
                    table: r.get(7)?,
                    reviewed: r.get(8)?,
                })
            },
        )
        .optional()?;
    let Some(d) = declared else {
        return Ok(Vec::new());
    };
    let workflow: String = tx.query_row(
        "SELECT workflow FROM runs WHERE id = ?1",
        params![run_id],
        |r| r.get(0),
    )?;
    let attempt_taint = taint_of(taint);
    let refusal = |reason: &'static str| Refused {
        reason,
        run_id: run_id.clone(),
        step_key: step_key.clone(),
        workflow: workflow.clone(),
        seat: seat.clone(),
        taint: attempt_taint,
    };
    if seat.is_none() {
        return refuse_at_commit(tx, step_run_id, &d, refusal("no_seat"), now);
    }
    // Owner, 2026-12-02 (re-runs): one receiving run per sending step,
    // carrying the final successful attempt's version. The live delivery
    // of an earlier attempt is superseded; one that already made a
    // receiving run that started is not, and this attempt's is refused.
    // Round 2, items 2 and 3: a sending step starts one receiving run; once
    // that run was refused, stopped or started, a later attempt starts
    // nothing more, and says why.
    if let Some(why) = made_run_refusal(tx, &run_id, &step_key)? {
        return refuse_at_commit(tx, step_run_id, &d, refusal(why), now);
    }
    let prior: Option<(String, String, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT id, status, to_run, to_step FROM handoff_deliveries WHERE from_run = ?1 AND from_step = ?2 AND status IN ('pending', 'delivered') AND review IS NOT 'held'",
            params![run_id, step_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let mut reach: Option<String> = None;
    if let Some((_, prior_status, prior_run, prior_step)) = &prior
        && prior_status == "delivered"
        && prior_step.is_none()
        && !d.reviewed
    {
        // A run made and not refused, stopped or started (checked above):
        // still queued, so this attempt's payload reaches it.
        reach = prior_run.clone();
    }
    let mut taint = attempt_taint;
    let mut payload_step_run = None;
    let mut version_id: Option<String> = None;
    let mut snapshot: Option<i64> = None;
    let mut rows: Vec<(String, i64)> = Vec::new();
    let version: i64 = match d.kind.as_str() {
        "output" => {
            if output.is_none() {
                return refuse_at_commit(tx, step_run_id, &d, refusal("no_output"), now);
            }
            payload_step_run = Some(step_run_id.to_string());
            attempt
        }
        "document" => {
            let document = d.document.clone().unwrap_or_default();
            let found: Option<(String, i64, i64)> = tx
                .query_row(
                    "SELECT id, version, taint FROM document_versions WHERE step_run_id = ?1 AND document_id = ?2",
                    params![step_run_id, document],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((id, version, version_taint)) = found else {
                return refuse_at_commit(tx, step_run_id, &d, refusal("no_version"), now);
            };
            // DR-177 (review round 1, item 4): the document's owning team
            // (config, pinned with the run) is the team behind every
            // version of it: this one's and each earlier one's, each read
            // as the team its writing attempt's calls were reserved
            // against (with no call, this attempt's own seat, which the
            // run pinned in the owning team).
            let owner = d.document_team.clone().unwrap_or_default();
            let mut teams = tx.prepare(
                "SELECT DISTINCT l.team FROM document_versions v
                   JOIN model_calls c ON c.step_run_id = v.step_run_id
                   JOIN ledger l ON l.model_call_id = c.id
                  WHERE v.document_id = ?1",
            )?;
            let writers: Vec<Option<String>> = teams
                .query_map(params![document], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            if writers.iter().any(|t| t.as_deref() != Some(owner.as_str())) {
                return refuse_at_commit(tx, step_run_id, &d, refusal("team_mismatch"), now);
            }
            taint = taint.raise(taint_of(version_taint));
            version_id = Some(id);
            version
        }
        _ => {
            let table = d.table.clone().unwrap_or_default();
            // Owner Q2 (review round 1, item 5): only this attempt's own
            // writes, each at the last image this attempt wrote.
            let mut written = tx.prepare(
                "SELECT h.row_id, MAX(h.seq) FROM row_history h WHERE h.step_run_id = ?1 AND h.table_id = ?2 GROUP BY h.row_id ORDER BY MIN(h.seq)",
            )?;
            rows = written
                .query_map(params![step_run_id, table], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            if rows.is_empty() {
                return refuse_at_commit(tx, step_run_id, &d, refusal("no_rows"), now);
            }
            for (_, seq) in &rows {
                let t: i64 = tx.query_row(
                    "SELECT taint FROM row_history WHERE seq = ?1",
                    params![seq],
                    |r| r.get(0),
                )?;
                taint = taint.raise(taint_of(t));
            }
            let seq: i64 =
                tx.query_row("SELECT COALESCE(MAX(seq), 0) FROM row_history", [], |r| {
                    r.get(0)
                })?;
            snapshot = Some(seq);
            seq
        }
    };
    // The payload is formed: the earlier attempt's live delivery gives way
    // (a payload refused above leaves it as it was). Review round 1, item
    // 6: a held one gives way only at its approve ([`approve_hold`]), so a
    // reject, a timeout or a failure leaves the live delivery as it was.
    let prior = if d.reviewed { None } else { prior };
    if let Some((prior_id, ..)) = &prior {
        tx.execute(
            "UPDATE handoff_deliveries SET status = 'superseded', ended_at = ?2 WHERE id = ?1",
            params![prior_id, now],
        )?;
    }
    let id = crate::new_id();
    let label = format!("handoff:{}/{workflow}/{step_key}@{version}", d.from_team);
    let to_run = d.to_step.as_ref().map(|_| run_id.clone());
    // Story 3.16 (plan decision 1): a reviewed hand-off is written held; nothing reads,
    // delivers or starts it before its approve commits.
    let held = d.reviewed.then_some("held");
    tx.execute(
        "INSERT INTO handoff_deliveries (id, from_run, from_step_run, from_step, from_workflow, from_team, from_seat, payload_kind, payload_step_run, payload_document_version, payload_document, payload_document_team, payload_table, snapshot_seq, payload_version, label, taint, to_teams, to_workflow, to_step, to_run, status, created_at, review) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, 'pending', ?22, ?23)",
        params![
            id,
            run_id,
            step_run_id,
            step_key,
            workflow,
            d.from_team,
            seat,
            d.kind,
            payload_step_run,
            version_id,
            d.document,
            d.document_team,
            d.table,
            snapshot,
            version,
            label,
            flag(taint),
            d.to_teams,
            d.to_workflow,
            d.to_step,
            to_run,
            now,
            held
        ],
    )?;
    for (row_id, seq) in &rows {
        tx.execute(
            "INSERT INTO handoff_rows (delivery_id, row_id, seq) VALUES (?1, ?2, ?3)",
            params![id, row_id, seq],
        )?;
    }
    // The receiving run an earlier attempt's delivery made, still queued,
    // now carries this attempt's payload instead (one run per sending step).
    if let Some(child) = &reach {
        tx.execute(
            "UPDATE handoff_deliveries SET status = 'delivered', to_run = ?2, ended_at = ?3 WHERE id = ?1",
            params![id, child, now],
        )?;
    }
    let reached = reach.clone();
    let mut entries: Vec<Entry> = Vec::new();
    if let Some((prior_id, ..)) = &prior {
        entries.push((
            "handoff.superseded".into(),
            prior_id.clone(),
            Some(json!({"by": id, "to_run": reach})),
        ));
    }
    entries.extend(vec![(
        "handoff.delivered".into(),
        id,
        Some(json!({
            "from_step_run": step_run_id,
            "kind": d.kind,
            "rows": rows.len(),
            "taint": flag(taint),
            "to_step": d.to_step,
            "to_workflow": d.to_workflow,
            "version": version,
            // Round 2, item 4: the queued run this delivery now feeds (a
            // re-point), if any.
            "reached_run": reached,
            "review": held,
        })),
    )]);
    Ok(entries)
}

/// Review round 1, item 6 (3.15's re-run rule with a review): the approve
/// of the held delivery `delivery_id` ends its hold. The earlier attempt's
/// live delivery is superseded first and, when it made a receiving run
/// still queued, that run is re-pointed to this delivery. When that run was
/// refused, stopped or started while this one was held, the earlier one
/// stays as it is, this one ends `cancelled` with one Failure item (a
/// sending step starts one receiving run, owner, 2026-12-02).
pub(crate) fn approve_hold(
    tx: &Transaction,
    delivery_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let (run_id, step_key, from_step_run, taint, workflow): (String, String, String, i64, String) =
        tx.query_row(
            "SELECT from_run, from_step, from_step_run, taint, to_workflow FROM handoff_deliveries WHERE id = ?1",
            params![delivery_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
    if let Some(why) = made_run_refusal(tx, &run_id, &step_key)? {
        tx.execute(
            "UPDATE handoff_deliveries SET review = 'cancelled', status = 'cancelled', ended_at = ?2 WHERE id = ?1 AND review = 'held'",
            params![delivery_id, now],
        )?;
        let item = crate::new_id();
        let words = format!(
            "The approved hand-off from step {step_key} into the workflow {workflow} was not delivered ({why}): a sending step starts one receiving run (owner, 2026-12-02). The step's own work is kept."
        );
        insert_failure(
            tx,
            &item,
            &run_id,
            &from_step_run,
            taint_of(taint),
            "Hand-off refused",
            &words,
            now,
        )?;
        return Ok(vec![
            (
                "inbox.created".into(),
                item,
                Some(json!({"kind": "failure", "step_run_id": from_step_run, "taint": taint})),
            ),
            (
                "handoff.refused".into(),
                delivery_id.to_string(),
                Some(json!({"reason": why})),
            ),
        ]);
    }
    let prior: Option<(String, String, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT id, status, to_run, to_step FROM handoff_deliveries WHERE from_run = ?1 AND from_step = ?2 AND status IN ('pending', 'delivered') AND review IS NOT 'held'",
            params![run_id, step_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let mut entries = Vec::new();
    let mut reach = None;
    if let Some((prior_id, prior_status, prior_run, prior_step)) = prior {
        tx.execute(
            "UPDATE handoff_deliveries SET status = 'superseded', ended_at = ?2 WHERE id = ?1",
            params![prior_id, now],
        )?;
        if let ("delivered", Some(child), None) = (prior_status.as_str(), prior_run, prior_step) {
            reach = Some(child);
        }
        entries.push((
            "handoff.superseded".into(),
            prior_id,
            Some(json!({"by": delivery_id, "to_run": reach})),
        ));
    }
    tx.execute(
        "UPDATE handoff_deliveries SET review = 'approved' WHERE id = ?1 AND review = 'held'",
        params![delivery_id],
    )?;
    if let Some(child) = &reach {
        tx.execute(
            "UPDATE handoff_deliveries SET status = 'delivered', to_run = ?2, ended_at = ?3 WHERE id = ?1",
            params![delivery_id, child, now],
        )?;
    }
    Ok(entries)
}

/// What a hand-off refused at its sending commit records (journal values).
struct Refused {
    reason: &'static str,
    run_id: String,
    step_key: String,
    workflow: String,
    seat: Option<String>,
    taint: Taint,
}

/// Review round 1, item 3: the delivery `refused` with its reason and no
/// payload, one Failure item on the sending attempt in fixed words, and its
/// `inbox.created` and `handoff.refused` entries.
fn refuse_at_commit(
    tx: &Transaction,
    step_run_id: &str,
    d: &Declared,
    r: Refused,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    // Round 2, item 1 (owner: "carrying the final successful attempt's
    // version"): a re-run whose payload is refused ends the earlier
    // attempt's live delivery, so no receiver reads it after a later
    // success: one into a step is superseded; one that made a run still
    // queued is refused and that run cancelled before it starts.
    let mut ended: Vec<Entry> = Vec::new();
    // Story 3.16b review (owner: "on fail it stays in history marked as
    // such"): a held document version nobody will review fails (kept,
    // never current), marked before its producer, which fails with the
    // run; nothing later reads it.
    let held_version: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM document_versions v JOIN step_runs s ON s.id = v.step_run_id
          WHERE v.step_run_id = ?1 AND v.review = 'awaiting_review' AND s.status = 'waiting_review')",
        params![step_run_id],
        |row| row.get(0),
    )?;
    let fails = if held_version {
        ended.extend(crate::documents::end_hold(tx, step_run_id, "failed", now)?);
        "failed"
    } else {
        // Story 3.16: a reviewed attempt whose payload is refused has
        // nothing to review; its own work is kept, as for any refused
        // hand-off.
        "succeeded"
    };
    tx.execute(
        "UPDATE step_runs SET status = ?3, finished_at = ?2, updated_at = ?2 WHERE id = ?1 AND status = 'waiting_review'",
        params![step_run_id, now, fails],
    )?;
    if PAYLOAD_REASONS.contains(&r.reason) {
        let prior: Option<(String, String, Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT id, status, to_run, to_step FROM handoff_deliveries WHERE from_run = ?1 AND from_step = ?2 AND status IN ('pending', 'delivered') AND review IS NOT 'held'",
                params![r.run_id, r.step_key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if let Some((prior_id, status, to_run, to_step)) = prior {
            match (status.as_str(), to_run, to_step) {
                ("delivered", Some(child), None) => {
                    tx.execute(
                        "UPDATE handoff_deliveries SET status = 'refused', ended_at = ?2 WHERE id = ?1",
                        params![prior_id, now],
                    )?;
                    tx.execute(
                        "UPDATE runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1 AND status = 'queued'",
                        params![child, now],
                    )?;
                    ended.push((
                        "handoff.refused".into(),
                        prior_id,
                        Some(json!({"reason": "superseded_by_refused_re_run", "run_id": child})),
                    ));
                }
                _ => {
                    tx.execute(
                        "UPDATE handoff_deliveries SET status = 'superseded', ended_at = ?2 WHERE id = ?1",
                        params![prior_id, now],
                    )?;
                    ended.push((
                        "handoff.superseded".into(),
                        prior_id,
                        Some(json!({"by_refused_attempt": step_run_id})),
                    ));
                }
            }
        }
    }
    let id = crate::new_id();
    let label = format!("handoff:{}/{}/{}@0", d.from_team, r.workflow, r.step_key);
    tx.execute(
        "INSERT INTO handoff_deliveries (id, from_run, from_step_run, from_step, from_workflow, from_team, from_seat, payload_kind, payload_document, payload_document_team, payload_table, payload_version, label, taint, to_teams, to_workflow, to_step, status, reason, created_at, ended_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?13, ?14, ?15, ?16, 'refused', ?17, ?18, ?18)",
        params![
            id,
            r.run_id,
            step_run_id,
            r.step_key,
            r.workflow,
            d.from_team,
            r.seat,
            d.kind,
            d.document,
            d.document_team,
            d.table,
            label,
            flag(r.taint),
            d.to_teams,
            d.to_workflow,
            d.to_step,
            r.reason,
            now
        ],
    )?;
    let why = match r.reason {
        "no_seat" => "the attempt that finished it journaled no seat",
        "no_output" => "its output payload has no text",
        "no_version" => "it wrote no version of the document it hands off",
        "team_mismatch" => {
            "a version of the document it hands off was written by another team than the document's owner (DR-177)"
        }
        "receiver_refused" => {
            "the run its earlier attempt's hand-off made was refused before it started, and a sending step starts one receiving run (owner, 2026-12-02); this attempt's version was not delivered"
        }
        "receiver_cancelled" => {
            "the run its earlier attempt's hand-off made was stopped by a person, and a sending step starts one receiving run (owner, 2026-12-02); this attempt's version was not delivered"
        }
        "already_started" => {
            "the run its earlier attempt's hand-off started is already under way, and a sending step starts one receiving run (owner, 2026-12-02); this attempt's version was not delivered"
        }
        _ => "it wrote no row of the table it hands off",
    };
    let target = match &d.to_step {
        Some(step) => format!("step {step} of {}", d.to_workflow),
        None => format!("the workflow {}", d.to_workflow),
    };
    // Round 2, item 4: a held version this refusal fails is not kept.
    let after = if held_version {
        "The step's held document version is marked failed and the run failed."
    } else {
        "The step's own work is kept; nothing was delivered."
    };
    let words = format!(
        "The hand-off from {}/{} step {} into {target} was refused: {why}. {after}",
        d.from_team, r.workflow, r.step_key
    );
    let item = crate::new_id();
    insert_failure(
        tx,
        &item,
        &r.run_id,
        step_run_id,
        r.taint,
        "Hand-off refused",
        &words,
        now,
    )?;
    ended.extend(vec![
        (
            "inbox.created".into(),
            item,
            Some(json!({"kind": "failure", "step_run_id": step_run_id, "taint": flag(r.taint)})),
        ),
        (
            "handoff.refused".into(),
            id,
            Some(json!({"from_step_run": step_run_id, "reason": r.reason})),
        ),
    ]);
    if held_version {
        crate::finish_run(tx, &r.run_id, "failed", now)?;
        ended.push((
            "run.finished".into(),
            r.run_id.clone(),
            Some(json!({"status": "failed"})),
        ));
    }
    Ok(ended)
}

/// The reasons a payload is refused at its sending commit (round 2,
/// item 1): each ends the earlier attempt's live delivery.
const PAYLOAD_REASONS: [&str; 5] = [
    "no_seat",
    "no_output",
    "no_version",
    "team_mismatch",
    "no_rows",
];

/// Round 2, items 2 and 3: when an earlier delivery of the sending step
/// (`run_id`, `step_key`) already made a receiving run, why this attempt
/// can start none: that run was refused (`receiver_refused`), a person
/// stopped it (`receiver_cancelled`) or it started (`already_started`).
/// `None` when no run was made, or the run is still queued and fed by a
/// live delivery (a later success reaches it instead).
fn made_run_refusal(
    tx: &Transaction,
    run_id: &str,
    step_key: &str,
) -> Result<Option<&'static str>, StoreError> {
    let made: Option<(String, String, bool)> = tx
        .query_row(
            "SELECT d.status, r.status, EXISTS (SELECT 1 FROM step_runs s WHERE s.run_id = r.id)
               FROM handoff_deliveries d JOIN runs r ON r.id = d.to_run
              WHERE d.from_run = ?1 AND d.from_step = ?2 AND d.to_step IS NULL AND d.to_run IS NOT NULL
              ORDER BY d.created_at DESC, d.rowid DESC LIMIT 1",
            params![run_id, step_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(match made {
        None => None,
        Some((delivery, _, _)) if delivery == "refused" => Some("receiver_refused"),
        Some((_, child, _)) if child == "cancelled" => Some("receiver_cancelled"),
        Some((_, child, steps)) if child != "queued" || steps => Some("already_started"),
        Some(_) => None,
    })
}

/// The delivery a `handoff` input of the attempt (`run_id`, `step_key`)
/// names by `label`: one into that step of the run, or the one that made
/// the run. Its id, taint and payload kind.
pub(crate) fn input_delivery(
    tx: &Transaction,
    run_id: &str,
    step_key: &str,
    label: &str,
) -> Result<Option<(String, Taint, String)>, StoreError> {
    let found: Option<(String, i64, String)> = tx
        .query_row(
            "SELECT id, taint, payload_kind FROM handoff_deliveries
             WHERE label = ?3 AND status IN ('pending', 'delivered') AND review IS NOT 'held'
               AND ((to_run = ?1 AND to_step = ?2)
                    OR (to_step IS NULL AND to_run = ?1
                        AND ?2 = (SELECT step_key FROM step_runs WHERE run_id = ?1 ORDER BY seq LIMIT 1)))
             ORDER BY created_at DESC LIMIT 1",
            params![run_id, step_key, label],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(found.map(|(id, t, k)| (id, taint_of(t), k)))
}

/// A step delivery is `delivered` when its receiver first journals it.
pub(crate) fn mark_read(tx: &Transaction, delivery_id: &str, now: &str) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE handoff_deliveries SET status = 'delivered', ended_at = ?2 WHERE id = ?1 AND status = 'pending' AND to_step IS NOT NULL",
        params![delivery_id, now],
    )?;
    Ok(())
}

/// Whether the after-image `seq` is one a delivery into the attempt's step
/// (or, for the run's first step only, the one that made its run) carries,
/// pending or delivered (review round 1, item 8): a hand-off row is read as it was
/// at the sending commit, even after the row moved on (owner Q2).
pub(crate) fn carries_row(
    tx: &Transaction,
    run_id: &str,
    step_key: &str,
    seq: i64,
) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM handoff_rows r JOIN handoff_deliveries d ON d.id = r.delivery_id
          WHERE r.seq = ?3 AND d.status IN ('pending', 'delivered') AND d.review IS NOT 'held'
            AND ((d.to_run = ?1 AND d.to_step = ?2)
                OR (d.to_step IS NULL AND d.to_run = ?1
                    AND ?2 = (SELECT step_key FROM step_runs WHERE run_id = ?1 ORDER BY seq LIMIT 1))))",
        params![run_id, step_key, seq],
        |r| r.get(0),
    )?)
}

/// [`crate::WriteCommand::DeliverHandOff`] (D8, D11): a pending delivery
/// into a workflow becomes one queued run `run_id`, once. A delivered one
/// changes nothing (`Ok(None)`: no change). A workflow already in the
/// sending run's chain is refused: the delivery `refused`, a Failure item
/// on the sending attempt, audited `handoff.refused`.
pub(crate) fn deliver(
    tx: &Transaction,
    actor: &Actor,
    delivery_id: &str,
    run_id: &str,
    now: &str,
) -> Result<Option<Vec<Entry>>, StoreError> {
    crate::fanout::engine_only(actor, "delivers a hand-off")?;
    let Some(d) = delivery_in(tx, delivery_id)? else {
        return Err(refused(format!("there is no delivery {delivery_id}")));
    };
    if d.to_step.is_some() {
        return Err(refused(format!(
            "delivery {delivery_id} goes into a step of its own run, which its receiving attempt reads"
        )));
    }
    // Story 3.16 (plan decision 1): a held delivery is never delivered.
    if d.review.as_deref() == Some("held") {
        return Err(refused(format!(
            "delivery {delivery_id} is held for its review, and nothing is delivered before its approve commits (AD-42)"
        )));
    }
    match d.status.as_str() {
        "pending" => {}
        "delivered" => return Ok(None),
        other => {
            return Err(refused(format!(
                "delivery {delivery_id} is {other}, and nothing is delivered after that (DR-246)"
            )));
        }
    }
    let sender: String = tx.query_row(
        "SELECT status FROM runs WHERE id = ?1",
        params![d.from_run],
        |r| r.get(0),
    )?;
    if sender == "cancelled" {
        return Err(refused(format!(
            "the run {} that sent delivery {delivery_id} was stopped, and a stopped run delivers nothing (DR-246)",
            d.from_run
        )));
    }
    // Round 2, item 2: a sending step starts one receiving run; when an
    // earlier delivery of it already made one, this one is refused in
    // words (committed), never left pending.
    if tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM handoff_deliveries WHERE from_run = ?1 AND from_step = ?2 AND id <> ?3 AND to_run IS NOT NULL AND to_step IS NULL)",
        params![d.from_run, d.from_step, delivery_id],
        |r| r.get::<_, bool>(0),
    )? {
        let why = made_run_refusal(tx, &d.from_run, &d.from_step)?.unwrap_or("already_started");
        return Ok(Some(refuse_pending(tx, &d, why, now)?));
    }
    // D11 (AD-44, the hand-off half): never into a workflow already in the
    // chain of runs that led here.
    let mut chain = Vec::new();
    let mut at = Some(d.from_run.clone());
    while let Some(run) = at {
        if chain.iter().any(|(r, _): &(String, String)| r == &run) {
            break;
        }
        let (workflow, parent): (String, Option<String>) = tx.query_row(
            "SELECT workflow, parent_run FROM runs WHERE id = ?1",
            params![run],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        chain.push((run, workflow));
        at = parent;
    }
    // Story 4.15 (AD-44): the sending run's chain too (a run a trigger
    // started has no hand-off parent), and the depth limit of a chain a
    // trigger started.
    let in_parents = chain.iter().any(|(_, w)| w == &d.to_workflow);
    let by_chain = crate::chains::handoff_check(tx, &d.from_run, &d.to_workflow, now)?;
    if in_parents || by_chain.is_err() {
        let item = crate::new_id();
        tx.execute(
            "UPDATE handoff_deliveries SET status = 'refused', ended_at = ?2 WHERE id = ?1",
            params![delivery_id, now],
        )?;
        let (reason, words) = match by_chain {
            Err((why_words, "depth")) if !in_parents => (
                "depth",
                format!(
                    "The hand-off from {}/{} step {} into the workflow {} was refused: {why_words}",
                    d.from_team, d.from_workflow, d.from_step, d.to_workflow
                ),
            ),
            _ => (
                "cycle",
                format!(
                    "The hand-off from {}/{} step {} into the workflow {} was refused: that workflow is already in this chain of runs, so starting it would make a cycle (AD-44).",
                    d.from_team, d.from_workflow, d.from_step, d.to_workflow
                ),
            ),
        };
        insert_failure(
            tx,
            &item,
            &d.from_run,
            &d.from_step_run,
            d.taint,
            "Hand-off refused",
            &words,
            now,
        )?;
        return Ok(Some(vec![
            (
                "inbox.created".into(),
                item.clone(),
                Some(
                    json!({"kind": "failure", "step_run_id": d.from_step_run, "taint": flag(d.taint)}),
                ),
            ),
            (
                "handoff.refused".into(),
                delivery_id.to_string(),
                Some(json!({"reason": reason, "to_workflow": d.to_workflow})),
            ),
        ]));
    }
    tx.execute(
        "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, parent_run, handoff_id) VALUES (?1, ?2, 'handoff', 'queued', ?3, ?3, ?4, ?5)",
        params![run_id, d.to_workflow, now, d.from_run, delivery_id],
    )?;
    tx.execute(
        "UPDATE handoff_deliveries SET status = 'delivered', to_run = ?2, ended_at = ?3 WHERE id = ?1",
        params![delivery_id, run_id, now],
    )?;
    crate::chains::handoff_join(tx, &d.from_run, run_id, &d.to_workflow, d.taint, now)?;
    Ok(Some(vec![(
        "handoff.started".into(),
        delivery_id.to_string(),
        Some(json!({"run_id": run_id, "workflow": d.to_workflow, "parent_run": d.from_run})),
    )]))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_failure(
    tx: &Transaction,
    item: &str,
    run_id: &str,
    step_run_id: &str,
    taint: Taint,
    title: &str,
    body: &str,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, body_untrusted) VALUES (?1, 'failure', 'open', ?2, ?3, NULL, ?4, ?5, ?6, ?7, 1)",
        params![item, run_id, step_run_id, flag(taint), title, body, now],
    )?;
    Ok(())
}

/// [`crate::WriteCommand::RefuseDelivery`] (D10): a delivered hand-off
/// whose queued run the receiving config no longer accepts: the run
/// `cancelled`, the delivery `refused`, one Failure item on the run.
pub(crate) fn refuse_delivery(
    tx: &Transaction,
    actor: &Actor,
    delivery_id: &str,
    item_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "refuses a hand-off")?;
    let Some(d) = delivery_in(tx, delivery_id)? else {
        return Err(refused(format!("there is no delivery {delivery_id}")));
    };
    let Some(run) = d.to_run.clone().filter(|_| d.status == "delivered") else {
        return Err(refused(format!(
            "delivery {delivery_id} is {}, and only a delivered hand-off's queued run is refused",
            d.status
        )));
    };
    let status: String =
        tx.query_row("SELECT status FROM runs WHERE id = ?1", params![run], |r| {
            r.get(0)
        })?;
    if status != "queued" {
        return Err(refused(format!(
            "the run {run} of delivery {delivery_id} is {status}, and only a queued one is refused"
        )));
    }
    tx.execute(
        "UPDATE runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![run, now],
    )?;
    tx.execute(
        "UPDATE handoff_deliveries SET status = 'refused', ended_at = ?2 WHERE id = ?1",
        params![delivery_id, now],
    )?;
    let words = format!(
        "The hand-off from {}/{} step {} into the workflow {} was refused when its run was to start: the receiving team no longer accepts hand-offs from {}/{} in company.yaml. The run did not start.",
        d.from_team, d.from_workflow, d.from_step, d.to_workflow, d.from_team, d.from_workflow
    );
    insert_failure(
        tx,
        item_id,
        &run,
        &d.from_step_run,
        d.taint,
        "Hand-off refused",
        &words,
        now,
    )?;
    Ok(vec![
        (
            "inbox.created".into(),
            item_id.to_string(),
            Some(
                json!({"kind": "failure", "step_run_id": d.from_step_run, "taint": flag(d.taint)}),
            ),
        ),
        (
            "handoff.refused".into(),
            delivery_id.to_string(),
            Some(json!({"reason": "not_accepted", "run_id": run})),
        ),
    ])
}

/// DR-246 (owner, 2026-12-02; Q6): a person's stop of `run_id` cancels its
/// pending deliveries and every queued run its hand-offs made; a receiving
/// run that already started keeps going. Its `handoff.cancelled` entries.
pub(crate) fn stop(tx: &Transaction, run_id: &str, now: &str) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    let pending: Vec<String> = {
        let mut st = tx.prepare(
            "SELECT id FROM handoff_deliveries WHERE from_run = ?1 AND status = 'pending' ORDER BY created_at, id",
        )?;
        st.query_map(params![run_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    for id in pending {
        tx.execute(
            "UPDATE handoff_deliveries SET status = 'cancelled', ended_at = ?2, review = CASE WHEN review = 'held' THEN 'cancelled' ELSE review END WHERE id = ?1",
            params![id, now],
        )?;
        entries.push((
            "handoff.cancelled".into(),
            id,
            Some(json!({"run_id": run_id})),
        ));
    }
    let queued: Vec<(String, String)> = {
        let mut st = tx.prepare(
            "SELECT id, handoff_id FROM runs WHERE parent_run = ?1 AND status = 'queued' ORDER BY created_at, id",
        )?;
        st.query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    for (run, delivery) in queued {
        tx.execute(
            "UPDATE runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![run, now],
        )?;
        entries.push((
            "handoff.cancelled".into(),
            delivery,
            Some(json!({"queued_run": run, "run_id": run_id})),
        ));
    }
    Ok(entries)
}

/// Epic connectors-sources story 46 (DR-628): every run that a hand-off made
/// and that still waits in the queue, with its delivery and the run that
/// sent it.
fn queued_runs(conn: &Connection) -> Result<Vec<(String, String, String)>, StoreError> {
    let mut st = conn.prepare(
        "SELECT id, handoff_id, COALESCE(parent_run, '') FROM runs WHERE origin = 'handoff' AND status = 'queued' ORDER BY created_at, id",
    )?;
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Story 65 (DR-648): every delivery into another workflow that made no run
/// yet (of `sender` only, when given), with the run that sent it. One held
/// for its review is not among them.
pub(crate) fn undelivered(
    conn: &Connection,
    sender: Option<&str>,
) -> Result<Vec<(String, String)>, StoreError> {
    let mut st = conn.prepare(
        "SELECT id, from_run FROM handoff_deliveries
          WHERE status = 'pending' AND to_step IS NULL AND review IS NOT 'held'
            AND (?1 IS NULL OR from_run = ?1)
          ORDER BY created_at, rowid",
    )?;
    let rows = st
        .query_map(params![sender], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// How many hand-offs [`cancel_queued`] cancels: each is, or would become,
/// one queued run.
pub(crate) fn queued_count(conn: &Connection) -> Result<usize, StoreError> {
    Ok(queued_runs(conn)?.len() + undelivered(conn, None)?.len())
}

/// Story 65: the delivery `id`, sent by `from_run` and made no run, ends
/// `cancelled` by a Stop everything. Its payload is kept.
pub(crate) fn cancel_undelivered(
    tx: &Transaction,
    id: String,
    from_run: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    tx.execute(
        "UPDATE handoff_deliveries SET status = 'cancelled', ended_at = ?2 WHERE id = ?1 AND status = 'pending'",
        params![id, now],
    )?;
    let args = json!({"reason": "stopped", "run_id": from_run});
    Ok(("handoff.cancelled".into(), id, Some(args)))
}

/// Story 46 (AD-20; owner, 2027-01-01): Stop everything cancels
/// [`queued_runs`] (never started, nothing spent). Each delivery stays
/// `delivered`, with its payload, so nothing is delivered again. Story 65:
/// and every one of [`undelivered`]. `mark`: the audit log's newest entry at
/// a stop whose cancel comes late, which leaves what a run that began after
/// it sent; `None` for a stop that is made now.
pub(crate) fn cancel_queued(
    tx: &Transaction,
    mark: Option<i64>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let left = |sender: &str| -> Result<bool, StoreError> {
        Ok(match mark {
            Some(mark) => crate::stop_flag::began(tx, sender)? > mark,
            None => false,
        })
    };
    let mut entries = Vec::new();
    for (id, sender) in undelivered(tx, None)? {
        if !left(&sender)? {
            entries.push(cancel_undelivered(tx, id, &sender, now)?);
        }
    }
    for (run, delivery, sender) in queued_runs(tx)? {
        if left(&sender)? {
            continue;
        }
        tx.execute(
            "UPDATE runs SET status = 'cancelled', updated_at = ?2, finished_at = ?2 WHERE id = ?1 AND status = 'queued'",
            params![run, now],
        )?;
        entries.push((
            "run.finished".into(),
            run,
            Some(json!({"handoff": delivery, "reason": "stopped", "status": "cancelled"})),
        ));
    }
    Ok(entries)
}

pub(crate) const DELIVERY_COLUMNS: &str = "id, from_run, from_step_run, from_step, from_workflow, from_team, COALESCE(from_seat, ''), payload_kind, payload_step_run, payload_document_version, payload_document, payload_table, snapshot_seq, payload_version, label, taint, to_teams, to_workflow, to_step, to_run, status, created_at, review";

pub(crate) fn delivery_row(r: &rusqlite::Row) -> rusqlite::Result<DeliveryRow> {
    let teams: String = r.get(16)?;
    Ok(DeliveryRow {
        id: r.get(0)?,
        from_run: r.get(1)?,
        from_step_run: r.get(2)?,
        from_step: r.get(3)?,
        from_workflow: r.get(4)?,
        from_team: r.get(5)?,
        from_seat: r.get(6)?,
        payload_kind: r.get(7)?,
        payload_step_run: r.get(8)?,
        payload_document_version: r.get(9)?,
        payload_document: r.get(10)?,
        payload_table: r.get(11)?,
        snapshot_seq: r.get(12)?,
        payload_version: r.get(13)?,
        label: r.get(14)?,
        taint: taint_of(r.get(15)?),
        to_teams: serde_json::from_str(&teams).unwrap_or_default(),
        to_workflow: r.get(17)?,
        to_step: r.get(18)?,
        to_run: r.get(19)?,
        status: r.get(20)?,
        created_at: r.get(21)?,
        review: r.get(22)?,
    })
}

fn delivery_in(tx: &Transaction, id: &str) -> Result<Option<DeliveryRow>, StoreError> {
    Ok(tx
        .query_row(
            &format!("SELECT {DELIVERY_COLUMNS} FROM handoff_deliveries WHERE id = ?1"),
            params![id],
            delivery_row,
        )
        .optional()?)
}

/// Review round 1, item 2 (D10): a queued run whose own declared hand-off
/// from `from_step` is no longer accepted by `teams` when it is to start:
/// its steps are queued as a start would queue them (none starts), one
/// Failure item on the declaring step, the run `cancelled`, audited
/// `handoff.refused`. Only `System(engine)` sends it; a run that is not
/// queued is refused.
pub(crate) fn refuse_queued_run(
    tx: &Transaction,
    actor: &Actor,
    cmd: &RefuseQueued,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "refuses a queued run")?;
    let status: Option<String> = tx
        .query_row(
            "SELECT status FROM runs WHERE id = ?1",
            params![cmd.run_id],
            |r| r.get(0),
        )
        .optional()?;
    if status.as_deref() != Some("queued") {
        return Err(refused(format!(
            "run {} is not queued, and only a queued run is refused before it starts",
            cmd.run_id
        )));
    }
    if !cmd.steps.contains(cmd.from_step) {
        return Err(refused(format!(
            "the refused hand-off names step `{}`, which the run does not have",
            cmd.from_step
        )));
    }
    let ids: Vec<&str> = std::iter::once(cmd.from_step.as_str())
        .chain(cmd.teams.iter().map(String::as_str))
        .chain(cmd.document.map(String::as_str))
        .collect();
    if ids.iter().any(|id| !is_config_id(id)) {
        return Err(refused(
            "a refused hand-off is recorded with config ids only".to_string(),
        ));
    }
    crate::fanout::insert_steps(tx, cmd.run_id, cmd.steps, cmd.branches, now)?;
    let declaring: String = tx.query_row(
        "SELECT id FROM step_runs WHERE run_id = ?1 AND step_key = ?2 AND branch_key = '' ORDER BY attempt LIMIT 1",
        params![cmd.run_id, cmd.from_step],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![cmd.run_id, now],
    )?;
    let words = match cmd.document {
        Some(doc) => format!(
            "The queued run was cancelled before it started: step {} versions document {doc} and hands off its output under a review, which would never be shown that version (AD-42). Hand off `payload: document:{doc}` instead.",
            cmd.from_step
        ),
        None => format!(
            "The queued run was cancelled before it started: step {} hands off to team(s) {} that no longer accept it in company.yaml.",
            cmd.from_step,
            cmd.teams.join(", ")
        ),
    };
    let audit = match cmd.document {
        Some(doc) => {
            json!({"document": doc, "from_step": cmd.from_step, "reason": "review_not_shown_document"})
        }
        None => json!({"from_step": cmd.from_step, "reason": "not_accepted", "teams": cmd.teams}),
    };
    insert_failure(
        tx,
        cmd.item_id,
        cmd.run_id,
        &declaring,
        Taint::Clean,
        "Hand-off refused",
        &words,
        now,
    )?;
    Ok(vec![
        (
            "inbox.created".into(),
            cmd.item_id.to_string(),
            Some(json!({"kind": "failure", "step_run_id": declaring, "taint": 0})),
        ),
        (
            "handoff.refused".into(),
            cmd.run_id.to_string(),
            Some(audit),
        ),
    ])
}

/// [`refuse_queued_run`]'s arguments.
pub(crate) struct RefuseQueued<'a> {
    pub run_id: &'a str,
    pub item_id: &'a str,
    pub from_step: &'a String,
    pub teams: &'a [String],
    pub document: Option<&'a String>,
    pub steps: &'a [String],
    pub branches: &'a [NewBranch],
}

/// Round 2, item 2: a pending delivery into a workflow that cannot be
/// delivered is refused, committed, with `reason`, one Failure item on the
/// sending attempt and `handoff.refused`; never left pending for good.
pub(crate) fn refuse_pending(
    tx: &Transaction,
    d: &DeliveryRow,
    reason: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    tx.execute(
        "UPDATE handoff_deliveries SET status = 'refused', reason = ?2, ended_at = ?3 WHERE id = ?1 AND status = 'pending'",
        params![d.id, reason, now],
    )?;
    let item = crate::new_id();
    let words = format!(
        "The hand-off from {}/{} step {} into the workflow {} was not delivered ({reason}); nothing was started.",
        d.from_team, d.from_workflow, d.from_step, d.to_workflow
    );
    insert_failure(
        tx,
        &item,
        &d.from_run,
        &d.from_step_run,
        d.taint,
        "Hand-off refused",
        &words,
        now,
    )?;
    Ok(vec![
        (
            "inbox.created".into(),
            item,
            Some(
                json!({"kind": "failure", "step_run_id": d.from_step_run, "taint": flag(d.taint)}),
            ),
        ),
        (
            "handoff.refused".into(),
            d.id.clone(),
            Some(json!({"reason": reason})),
        ),
    ])
}
