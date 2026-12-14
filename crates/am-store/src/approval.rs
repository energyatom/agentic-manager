//! External-effect calls wait for your approval (epic 4 story 8; AD-8,
//! AD-10, AD-11, AD-15, AD-20, AD-25, AD-28; RULE-10).
//!
//! An external-effect tool call ToolGate admitted is never run by the
//! drive: the engine holds it ([`crate::WriteCommand::HoldExternalCall`]):
//! its attempt waits (`waiting_human`) with one Approval item and one
//! `tool_approvals` row holding the payload exactly as the model sent it.
//! Only a person decides it:
//!
//! - Approve once ([`crate::Writer::approve_once`], typed `HumanActor`; the
//!   server sends it only after the app's confirmation): the row
//!   `approved`, the attempt `running` (AD-8's Human edge), the item
//!   resolved `approve_once`. Refused while Stop everything holds.
//! - Deny (a plain resolve, `deny`): the row `denied`, the call journaled
//!   at its place and finished `failed` with the engine's words (untrusted
//!   for the model, as every tool result is), the attempt `running`.
//!
//! The approved call then runs once: [`crate::WriteCommand::BeginApprovedCall`]
//! journals it `issued` before the tool runs (refused unless `approved`,
//! once the run ended, or while Stop everything holds) and
//! [`crate::WriteCommand::FinishApprovedCall`] finishes it. A call approved
//! or begun when its process ended is never run again: the next resume
//! sends [`crate::WriteCommand::ReturnApprovedCall`], which fails the call,
//! the attempt and the run with one Failure item (AD-8: an external effect
//! is never replayed). The audit holds ids, the size and the arguments'
//! sha256, never the arguments (AD-25).

use am_domain::{Actor, Decision, InboxKind, StepStatus, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use crate::{Entry, InboxItemRow, NewInboxItem, StoreError, UntrustedText, flag, new_id};

/// The words a denied call gives the model as its result.
pub const DENIED: &str = "You denied this call in the Inbox, so it was not run. Do not try it again in this step; say what is left undone instead.";

/// Review round 2: the words a call returned before it began is finished
/// with.
pub const RETURNED_UNRUN: &str = "This approved call was returned to you before it began, so it did not run; it is not run again.";

/// The words a returned call is finished with.
pub const RETURNED: &str = "This approved call did not finish before Agentic Manager stopped, so it was returned to you and not run again; it may or may not have taken effect.";

/// The engine's hold of one external-effect call: its place in the
/// journal once it is denied, begun or returned, the model's id for it,
/// the tool as ToolGate labels it, the host its manifest names, and the
/// arguments exactly as the model sent them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCall {
    pub tool_call_id: String,
    pub call_seq: i64,
    pub model_call_id: String,
    pub tool: String,
    pub host: Option<String>,
    pub arguments_json: String,
}

/// One held call as the reader returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolApprovalRow {
    pub id: String,
    pub item_id: String,
    pub run_id: String,
    pub step_run_id: String,
    pub tool_call_id: String,
    pub call_seq: i64,
    pub model_call_id: String,
    pub tool: String,
    pub host: Option<String>,
    /// The arguments byte for byte as the model sent them.
    pub arguments_json: String,
    pub arguments_sha256: String,
    pub size_bytes: i64,
    /// The first element of the arguments' first top-level array, as its
    /// exact text; `None` when they hold none.
    pub first_record: Option<String>,
    /// `held`, `approved`, `denied`, `running`, `done` or `returned`.
    pub status: String,
    pub created_at: String,
    pub decided_at: Option<String>,
}

/// A person's Approve once, which only [`crate::Writer::approve_once`]
/// sends.
pub(crate) struct ApproveOnce {
    pub(crate) item_id: String,
}

/// The first element of the first top-level array of `args` (the
/// arguments' own array, or the first array value of their top-level
/// object), as its exact text, trimmed of surrounding whitespace; `None`
/// when there is none or the text ends first. Reads only structure: the
/// bytes come back as they are.
pub fn first_record(args: &str) -> Option<String> {
    let mut depth = 0usize;
    let (mut in_str, mut esc) = (false, false);
    // (where the first element starts, the depth inside its array)
    let mut start: Option<(usize, usize)> = None;
    for (i, c) in args.bytes().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'[' | b'{' => {
                if c == b'[' && start.is_none() && depth <= 1 {
                    start = Some((i + 1, depth + 1));
                }
                depth += 1;
            }
            b']' | b'}' => {
                if let Some((s, d)) = start
                    && depth == d
                {
                    let element = args[s..i].trim();
                    return (!element.is_empty()).then(|| element.to_string());
                }
                depth = depth.checked_sub(1)?;
            }
            b',' => {
                if let Some((s, d)) = start
                    && depth == d
                {
                    return Some(args[s..i].trim().to_string());
                }
            }
            _ => {}
        }
    }
    None
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

const COLUMNS: &str = "id, item_id, run_id, step_run_id, tool_call_id, call_seq, model_call_id, tool, host, arguments_json, arguments_sha256, size_bytes, first_record, status, created_at, decided_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ToolApprovalRow> {
    Ok(ToolApprovalRow {
        id: r.get(0)?,
        item_id: r.get(1)?,
        run_id: r.get(2)?,
        step_run_id: r.get(3)?,
        tool_call_id: r.get(4)?,
        call_seq: r.get(5)?,
        model_call_id: r.get(6)?,
        tool: r.get(7)?,
        host: r.get(8)?,
        arguments_json: r.get(9)?,
        arguments_sha256: r.get(10)?,
        size_bytes: r.get(11)?,
        first_record: r.get(12)?,
        status: r.get(13)?,
        created_at: r.get(14)?,
        decided_at: r.get(15)?,
    })
}

/// The held call of the Approval item `item_id`, if any.
pub(crate) fn of_item(
    conn: &Connection,
    item_id: &str,
) -> Result<Option<ToolApprovalRow>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM tool_approvals WHERE item_id = ?1"),
            params![item_id],
            row,
        )
        .optional()?)
}

/// Every held call of the run `run_id`, oldest first.
pub(crate) fn of_run(conn: &Connection, run_id: &str) -> Result<Vec<ToolApprovalRow>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM tool_approvals WHERE run_id = ?1 ORDER BY created_at, rowid"
    ))?;
    let rows = st.query_map(params![run_id], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn engine_only(actor: &Actor, what: &str) -> Result<(), StoreError> {
    if matches!(actor, Actor::System { .. }) {
        return Ok(());
    }
    Err(refused(format!(
        "only the app's engine {what} (AD-11, AD-28); {} cannot",
        actor.describe()
    )))
}

fn person_only(actor: &Actor) -> Result<(), StoreError> {
    if matches!(actor, Actor::Human { .. }) {
        return Ok(());
    }
    Err(refused(format!(
        "only a person decides an Approval (AD-15, AD-28); {} cannot",
        actor.describe()
    )))
}

fn run_open(tx: &Transaction, run_id: &str, what: &str) -> Result<(), StoreError> {
    let (status, finished): (String, Option<String>) = tx.query_row(
        "SELECT status, finished_at FROM runs WHERE id = ?1",
        params![run_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if finished.is_some() || matches!(status.as_str(), "succeeded" | "failed" | "cancelled") {
        return Err(refused(format!(
            "run {run_id} has finished ({status}), so {what}"
        )));
    }
    Ok(())
}

/// The held call's row, or a refusal naming the item.
fn approval_of(tx: &Transaction, item_id: &str) -> Result<ToolApprovalRow, StoreError> {
    of_item(tx, item_id)?.ok_or_else(|| {
        refused(format!(
            "Inbox item {item_id} holds no external-effect call"
        ))
    })
}

/// [`crate::WriteCommand::HoldExternalCall`]: engine only.
pub(crate) fn hold(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    call: &HeldCall,
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "holds an external-effect call")?;
    if item.kind != InboxKind::Approval || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a held external-effect call raises an Approval item on its own attempt, with no payload step"
                .into(),
        ));
    }
    let step = crate::step_of(tx, step_run_id)?;
    crate::require(&step, &[StepStatus::Running], "waits for an approval")?;
    run_open(tx, &step.run_id, "no step of it waits")?;
    let asked: Option<String> = tx
        .query_row(
            "SELECT item_id FROM tool_approvals WHERE step_run_id = ?1",
            params![step_run_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(earlier) = asked {
        return Err(refused(format!(
            "step `{}` attempt {} asked an approval before (Inbox item {earlier}), and an attempt asks one",
            step.step_key, step.attempt
        )));
    }
    let taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM tool_calls WHERE (step_run_id = ?1 AND call_seq = ?2) OR id = ?3)",
        params![step_run_id, call.call_seq, call.tool_call_id],
        |r| r.get(0),
    )?;
    let next: i64 = tx.query_row(
        "SELECT COUNT(*) + 1 FROM tool_calls WHERE step_run_id = ?1",
        params![step_run_id],
        |r| r.get(0),
    )?;
    if taken || call.call_seq != next {
        return Err(refused(format!(
            "a held call takes the attempt's next call place ({next}), not {}",
            call.call_seq
        )));
    }
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_human', updated_at = ?2 WHERE id = ?1",
        params![step_run_id, now],
    )?;
    let attempt = crate::step_of(tx, step_run_id)?;
    let created = crate::create_item_with(tx, &attempt, item, None, now)?;
    let id = new_id();
    let sha = crate::audit::sha256_hex(&call.arguments_json);
    let size = i64::try_from(call.arguments_json.len()).unwrap_or(i64::MAX);
    tx.execute(
        "INSERT INTO tool_approvals (id, item_id, run_id, step_run_id, tool_call_id, call_seq, model_call_id, tool, host, arguments_json, arguments_sha256, size_bytes, first_record, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'held', ?14)",
        params![
            id,
            item.id,
            attempt.run_id,
            step_run_id,
            call.tool_call_id,
            call.call_seq,
            call.model_call_id,
            call.tool,
            call.host,
            call.arguments_json,
            sha,
            size,
            first_record(&call.arguments_json),
            now
        ],
    )?;
    Ok(vec![
        (
            "step.waiting".into(),
            step_run_id.to_string(),
            Some(json!({
                "inputs": 0,
                "item": item.id,
                "taint": flag(attempt.taint),
            })),
        ),
        created,
        (
            "approval.held".into(),
            id,
            Some(json!({
                "arguments_sha256": sha,
                "call_seq": call.call_seq,
                "host": call.host,
                "item": item.id,
                "size_bytes": size,
                "step_run_id": step_run_id,
                "tool": call.tool,
            })),
        ),
    ])
}

/// The open Approval item `item_id` and its held call, for a person's
/// decision.
fn open_approval(
    tx: &Transaction,
    item_id: &str,
) -> Result<(InboxItemRow, ToolApprovalRow), StoreError> {
    let Some(item) = crate::item_of(tx, item_id)? else {
        return Err(refused(format!("there is no Inbox item {item_id}")));
    };
    if item.kind != InboxKind::Approval {
        return Err(refused(format!(
            "Inbox item {item_id} is a {}, not an Approval",
            item.kind.title()
        )));
    }
    if let Some(words) = crate::closed_words(&item) {
        return Err(refused(words));
    }
    if item.status != "open" {
        return Err(refused(format!(
            "Inbox item {item_id} was decided already (`{}`); an Approval is decided once",
            item.decision.map(Decision::as_str).unwrap_or("?")
        )));
    }
    let held = approval_of(tx, item_id)?;
    if held.status != "held" {
        return Err(refused(format!(
            "the call of Inbox item {item_id} is {}, not held",
            held.status
        )));
    }
    Ok((item, held))
}

/// Marks the item resolved with `decision` by `actor`; its entry.
fn resolve(
    tx: &Transaction,
    actor: &Actor,
    item: &InboxItemRow,
    decision: Decision,
    by: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    let n = tx.execute(
        "UPDATE inbox_items SET status = 'resolved', decision = ?2, resolved_by = ?3, resolved_at = ?4 WHERE id = ?1 AND status = 'open'",
        params![item.id, decision.as_str(), by, now],
    )?;
    if n != 1 {
        return Err(refused(format!("Inbox item {} is no longer open", item.id)));
    }
    let _ = actor;
    Ok((
        "inbox.resolved".into(),
        item.id.clone(),
        Some(json!({
            "decision": decision.as_str(),
            "kind": item.kind.as_str(),
            "note_sha256": serde_json::Value::Null,
            "step_run_id": item.step_run_id,
            "taint": flag(item.taint),
        })),
    ))
}

/// Lets the waiting attempt of `held` go on (AD-8's Human edge).
fn go_on(tx: &Transaction, held: &ToolApprovalRow, now: &str) -> Result<(), StoreError> {
    let n = tx.execute(
        "UPDATE step_runs SET status = 'running', updated_at = ?2 WHERE id = ?1 AND status = 'waiting_human'",
        params![held.step_run_id, now],
    )?;
    if n != 1 {
        return Err(refused(format!(
            "the attempt of Inbox item {} no longer waits",
            held.item_id
        )));
    }
    Ok(())
}

/// Journals the call at its place, `issued`.
fn issue(tx: &Transaction, held: &ToolApprovalRow, now: &str) -> Result<Entry, StoreError> {
    tx.execute(
        "INSERT INTO tool_calls (id, step_run_id, call_seq, tool, status, created_at) VALUES (?1, ?2, ?3, ?4, 'issued', ?5)",
        params![held.tool_call_id, held.step_run_id, held.call_seq, held.tool, now],
    )?;
    Ok((
        "tool_call.recorded".into(),
        held.tool_call_id.clone(),
        Some(json!({
            "call_seq": held.call_seq,
            "status": "issued",
            "step_run_id": held.step_run_id,
            "tool": held.tool,
        })),
    ))
}

/// Finishes the issued call `tool_call_id` with `status` and its result,
/// untrusted; its entry, or `None` when the call is no longer issued.
fn finish_call(
    tx: &Transaction,
    tool_call_id: &str,
    status: &str,
    result: Option<&UntrustedText>,
    now: &str,
) -> Result<Option<Entry>, StoreError> {
    if let Some(r) = result {
        crate::resume::check_result(r)?;
    }
    let n = match result {
        None => tx.execute(
            "UPDATE tool_calls SET status = ?2, finished_at = ?3, result_kind = 'untrusted', result_label = 'tool:' || tool WHERE id = ?1 AND status = 'issued'",
            params![tool_call_id, status, now],
        )?,
        Some(r) => tx.execute(
            "UPDATE tool_calls SET status = ?2, finished_at = ?3, result_kind = 'untrusted', result_label = COALESCE(?6, 'tool:' || tool), result_text = ?4, result_taint = ?5 WHERE id = ?1 AND status = 'issued'",
            params![tool_call_id, status, now, r.text, flag(r.taint), r.label],
        )?,
    };
    if n != 1 {
        return Ok(None);
    }
    let mut args = json!({"status": status});
    if let Some(r) = result {
        args["result_bytes"] = json!(r.text.len());
        args["result_taint"] = json!(flag(r.taint));
    }
    Ok(Some((
        "tool_call.finished".into(),
        tool_call_id.to_string(),
        Some(args),
    )))
}

fn moved(held: &ToolApprovalRow, to: &str) -> Entry {
    (
        format!("approval.{to}"),
        held.id.clone(),
        Some(json!({
            "arguments_sha256": held.arguments_sha256,
            "item": held.item_id,
            "tool_call_id": held.tool_call_id,
        })),
    )
}

/// Approve once: a person, outside Stop everything.
pub(crate) fn approve_once(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    person_only(actor)?;
    let (item, held) = open_approval(tx, item_id)?;
    if crate::stop_flag::holds(tx)? {
        return Err(refused(
            "Stop everything holds (`agentic stop`), so no external-effect call is approved until it is released"
                .into(),
        ));
    }
    run_open(tx, &held.run_id, "its call is not approved")?;
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    go_on(tx, &held, now)?;
    tx.execute(
        "UPDATE tool_approvals SET status = 'approved', decided_by = ?2, decided_at = ?3 WHERE id = ?1",
        params![held.id, by, now],
    )?;
    let resolved = resolve(tx, actor, &item, Decision::ApproveOnce, &by, now)?;
    Ok(vec![moved(&held, "approved"), resolved])
}

/// Deny: a person; the call is journaled failed with [`DENIED`], never run.
pub(crate) fn deny(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    person_only(actor)?;
    let (item, held) = open_approval(tx, item_id)?;
    run_open(tx, &held.run_id, "its call is not denied")?;
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    go_on(tx, &held, now)?;
    let recorded = issue(tx, &held, now)?;
    let result = UntrustedText {
        text: DENIED.into(),
        taint: Taint::Tainted,
        label: None,
    };
    let finished = finish_call(tx, &held.tool_call_id, "failed", Some(&result), now)?
        .ok_or_else(|| refused("the denied call could not be journaled".into()))?;
    tx.execute(
        "UPDATE tool_approvals SET status = 'denied', decided_by = ?2, decided_at = ?3, finished_at = ?3 WHERE id = ?1",
        params![held.id, by, now],
    )?;
    let resolved = resolve(tx, actor, &item, Decision::Deny, &by, now)?;
    Ok(vec![recorded, finished, moved(&held, "denied"), resolved])
}

/// [`crate::WriteCommand::BeginApprovedCall`]: engine only.
pub(crate) fn begin(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "runs an approved call")?;
    let held = approval_of(tx, item_id)?;
    if held.status != "approved" {
        return Err(refused(format!(
            "the call of Inbox item {item_id} is {}, and only an approved call runs, once",
            held.status
        )));
    }
    if crate::stop_flag::holds(tx)? {
        return Err(refused(
            "Stop everything holds (`agentic stop`), so the approved call does not run".into(),
        ));
    }
    run_open(tx, &held.run_id, "its call does not run")?;
    let step = crate::step_of(tx, &held.step_run_id)?;
    crate::require(&step, &[StepStatus::Running], "runs its approved call")?;
    let recorded = issue(tx, &held, now)?;
    tx.execute(
        "UPDATE tool_approvals SET status = 'running' WHERE id = ?1",
        params![held.id],
    )?;
    Ok(vec![recorded, moved(&held, "running")])
}

/// [`crate::WriteCommand::FinishApprovedCall`]: engine only.
pub(crate) fn finish(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    status: &str,
    result: Option<&UntrustedText>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "finishes an approved call")?;
    if !matches!(status, "succeeded" | "failed") {
        return Err(refused(format!(
            "an approved call ends succeeded or failed, not `{status}`"
        )));
    }
    let held = approval_of(tx, item_id)?;
    if held.status != "running" {
        return Err(refused(format!(
            "the call of Inbox item {item_id} is {}, not running",
            held.status
        )));
    }
    let finished = finish_call(tx, &held.tool_call_id, status, result, now)?
        .ok_or_else(|| refused(format!("the call of Inbox item {item_id} is not issued")))?;
    tx.execute(
        "UPDATE tool_approvals SET status = 'done', finished_at = ?2 WHERE id = ?1",
        params![held.id, now],
    )?;
    Ok(vec![finished, moved(&held, "done")])
}

/// The Failure item that returns the approved call `held` of step
/// `step_key` to the person, in the engine's words: the tool, its host and
/// the Approval item (whose payload holds the exact arguments), and that it
/// may or may not have taken effect. `taint` is the Approval item's.
/// Review round 2: a call still `approved` never began, so its item says
/// it did not run.
pub fn returned_item(held: &ToolApprovalRow, step_key: &str, taint: Taint) -> NewInboxItem {
    let host = held.host.as_deref().unwrap_or("a host it does not name");
    let body = if held.status == "approved" {
        format!(
            "Step `{step_key}` had your approval to call the external-effect tool {} on {host} once (Approval item {}), and its run stopped before that call began. It was returned to you: it did not run, and it is not run again. Its exact arguments are on the Approval item.",
            held.tool, held.item_id
        )
    } else {
        format!(
            "Step `{step_key}` had your approval to call the external-effect tool {} on {host} once (Approval item {}), and its run stopped before that call finished. It was returned to you and not run again: it may or may not have taken effect, so check {host} before you run this workflow again. Its exact arguments are on the Approval item.",
            held.tool, held.item_id
        )
    };
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Failure,
        payload: Some(held.step_run_id.clone()),
        taint,
        title: format!("The approved call of {} was returned to you", held.tool),
        body,
        max_returns: None,
    }
}

/// Returns `held` (approved or running): the call journaled at its place
/// if it was not begun, finished `failed` with `result` (the tool's own
/// words) or else [`RETURNED_UNRUN`] (never begun) or [`RETURNED`], the
/// row `returned`, and the Failure `item` raised on its attempt.
fn give_back(
    tx: &Transaction,
    held: &ToolApprovalRow,
    item: &NewInboxItem,
    result: Option<&UntrustedText>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    let words = match held.status.as_str() {
        "approved" => {
            entries.push(issue(tx, held, now)?);
            RETURNED_UNRUN
        }
        "running" => RETURNED,
        other => {
            return Err(refused(format!(
                "the call of Inbox item {} is {other}; only an approved or running call is returned",
                held.item_id
            )));
        }
    };
    let result = match result {
        Some(r) => UntrustedText {
            taint: Taint::Tainted,
            ..r.clone()
        },
        None => UntrustedText {
            text: words.into(),
            taint: Taint::Tainted,
            label: None,
        },
    };
    if let Some(e) = finish_call(tx, &held.tool_call_id, "failed", Some(&result), now)? {
        entries.push(e);
    }
    tx.execute(
        "UPDATE tool_approvals SET status = 'returned', finished_at = ?2 WHERE id = ?1",
        params![held.id, now],
    )?;
    entries.push(moved(held, "returned"));
    let step = crate::step_of(tx, &held.step_run_id)?;
    entries.push(crate::create_item_with(tx, &step, item, None, now)?);
    Ok(entries)
}

/// Review round 1 (M1): a stop of the run `run_id` returns each of its
/// approved or running calls to the person in the stop's transaction (the
/// stop then ends the attempt and the run `cancelled`).
pub(crate) fn return_on_stop(
    tx: &Transaction,
    run_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    for held in of_run(tx, run_id)?
        .into_iter()
        .filter(|a| matches!(a.status.as_str(), "approved" | "running"))
    {
        let step = crate::step_of(tx, &held.step_run_id)?;
        let taint = crate::item_of(tx, &held.item_id)?
            .map(|i| i.taint)
            .unwrap_or(Taint::Tainted);
        let item = returned_item(&held, &step.step_key, taint);
        entries.extend(give_back(tx, &held, &item, None, now)?);
    }
    Ok(entries)
}

/// [`crate::WriteCommand::ReturnApprovedCall`]: engine only; the call, its
/// attempt and its run fail, with the Failure `item`.
pub(crate) fn return_call(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    item: &NewInboxItem,
    result: Option<&UntrustedText>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "returns an approved call")?;
    if item.kind != InboxKind::Failure {
        return Err(refused(format!(
            "a returned call raises a Failure item, not a {}",
            item.kind.title()
        )));
    }
    let held = approval_of(tx, item_id)?;
    let step = crate::step_of(tx, &held.step_run_id)?;
    crate::require(&step, &[StepStatus::Running], "fails")?;
    let mut entries = give_back(tx, &held, item, result, now)?;
    crate::finish_step(tx, &held.step_run_id, "failed", &None, now)?;
    entries.push((
        "step.finished".into(),
        held.step_run_id.clone(),
        Some(json!({"output_sha256": serde_json::Value::Null, "status": "failed"})),
    ));
    crate::finish_run(tx, &held.run_id, "failed", now)?;
    entries.push((
        "run.finished".into(),
        held.run_id.clone(),
        Some(json!({"status": "failed"})),
    ));
    Ok(entries)
}

/// The writer's apply of Approve once, in its own transaction with its
/// audit entries.
pub(crate) fn apply_approve_once(
    conn: &mut Connection,
    actor: &Actor,
    a: &ApproveOnce,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let entries = approve_once(&tx, actor, &a.item_id, &now)?;
    for (action, target, args) in &entries {
        crate::audit::append(&tx, actor, action, target, "ok", args.as_ref(), &now)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::first_record;

    #[test]
    fn first_record_is_the_first_element_of_the_first_top_level_array_as_written() {
        assert_eq!(
            first_record(r#"{ "a": 1, "r" : [ {"n":1, "s":"x,]"} , 2 ], "z":[3]}"#).as_deref(),
            Some(r#"{"n":1, "s":"x,]"}"#)
        );
        assert_eq!(first_record("[ 7 ]").as_deref(), Some("7"));
        assert_eq!(first_record(r#"{"a":{"b":[1]}}"#), None);
        assert_eq!(first_record(r#"{"a":[]}"#), None);
        assert_eq!(first_record(r#"{"a":"[1,2]"}"#), None);
        assert_eq!(first_record("not json ["), None);
        assert_eq!(
            first_record(r#"{"a":["\"q\"",1]}"#).as_deref(),
            Some(r#""\"q\"""#)
        );
    }
}
