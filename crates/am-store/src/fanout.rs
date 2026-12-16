//! Parallel fan-out and fan-in at the store (epic 3 story 14; AD-8 as
//! amended 2026-12-02, AD-9, AD-10, AD-20, AD-24, AD-25, AD-28, AD-40;
//! owner answers 2026-12-02; migration 0020).
//!
//! - A fan-out step's branches are step runs of their own, one per seat
//!   (`branch_key`), inserted queued with the run ([`insert_steps`]).
//! - [`begin`]: the fan-in waits in `waiting_branches` with its persisted
//!   deadline, before the first branch starts.
//! - [`meet`] and [`end`]: one writer command commits each join outcome and
//!   re-checks it from the committed branch rows in its transaction (row
//!   32): a branch that committed `succeeded` is never cancelled, and every
//!   branch still unfinished is named and cancelled `cancelled_at_join`,
//!   its call settled or released by the owner's rule (Q2).
//! - [`retry`]: the engine's apply of a person's Retry (owner Q1): new
//!   attempts of only the failed and cancelled branches, and the fan-in
//!   waits again with a new deadline.
//! - [`apply_fail`]: the engine's apply of a person's Fail.
//! - Only `System(engine)` sends these; a fan-in Question is answered only
//!   by a person (`Writer::answer_question`).
//! - The audit holds ids, counts and outcomes, never an item's words.

use am_domain::{Actor, InboxKind, QuestionChoice, StepStatus};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::{
    Entry, NewInboxItem, StepState, StopCall, StoreError, create_item, create_item_with,
    finish_run, item_of, new_id, overflow, step_of,
};

/// One branch of a fan-out step: the step and the seat it runs on (its
/// `branch_key`), as [`crate::WriteCommand::CreateRun`] takes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBranch {
    pub step_key: String,
    pub branch_key: String,
}

/// One unfinished branch a join cancels: its step run and, when a call of
/// it was in flight, that call's settlement (as a stop's, D5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchCancel {
    pub step_run_id: String,
    pub call: Option<StopCall>,
}

/// How a join ends when it is not met: the run fails with a Failure item,
/// or a Question asks a person (D5, D9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinEnd {
    Fail { item: NewInboxItem },
    Ask { item: NewInboxItem },
}

/// What a branch failure does at the join (AD-40), as `BeginFanOut`
/// persists it (review round 1, item 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnBranchFailure {
    Fail,
    Continue,
    Ask,
}

impl OnBranchFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            OnBranchFailure::Fail => "fail",
            OnBranchFailure::Continue => "continue",
            OnBranchFailure::Ask => "ask",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Fail, Self::Continue, Self::Ask]
            .into_iter()
            .find(|p| p.as_str() == s)
    }
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was changed"))
}

/// Only the app's engine moves a fan-out on (AD-24, AD-28).
pub(crate) fn engine_only(actor: &Actor, what: &str) -> Result<(), StoreError> {
    if matches!(actor, Actor::System { component } if component == "engine") {
        return Ok(());
    }
    Err(refused(format!(
        "only the app's engine {what} (AD-40); {} cannot",
        actor.describe()
    )))
}

/// The run's step rows, `steps` in order, a fan-out step with one row per
/// branch (declared order, the step's one position) and no row with an
/// empty branch key. Each branch names a step of the run, once, by a
/// config id.
pub(crate) fn insert_steps(
    tx: &Transaction,
    run_id: &str,
    steps: &[String],
    branches: &[NewBranch],
    now: &str,
) -> Result<(), StoreError> {
    for (n, b) in branches.iter().enumerate() {
        if !steps.contains(&b.step_key) {
            return Err(refused(format!(
                "a branch names the step {:?}, which the run does not have",
                b.step_key
            )));
        }
        if !am_domain::config_names::is_config_id(&b.branch_key) {
            return Err(refused(format!(
                "a branch of step {:?} is named {:?}, and a branch is named by its seat's config id (lowercase letters and digits joined by hyphens)",
                b.step_key, b.branch_key
            )));
        }
        if branches[..n].contains(b) {
            return Err(refused(format!(
                "step {:?} has the branch {:?} twice",
                b.step_key, b.branch_key
            )));
        }
    }
    for (i, s) in steps.iter().enumerate() {
        let of_step: Vec<&NewBranch> = branches.iter().filter(|b| &b.step_key == s).collect();
        if of_step.is_empty() {
            tx.execute(
                "INSERT INTO step_runs (id, run_id, step_key, seq, status, updated_at) VALUES (?1, ?2, ?3, ?4, 'queued', ?5)",
                params![new_id(), run_id, s, i as i64, now],
            )?;
        }
        for b in of_step {
            tx.execute(
                "INSERT INTO step_runs (id, run_id, step_key, seq, status, updated_at, branch_key) VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?6)",
                params![new_id(), run_id, s, i as i64, now, b.branch_key],
            )?;
        }
    }
    Ok(())
}

/// One branch as the writer reads it: the latest attempt of its seat.
struct Branch {
    id: String,
    key: String,
    status: StepStatus,
}

/// The fan-in `fan_in` and the latest attempt of each branch of the
/// fan-out step right before it, in declared order. Refused when the step
/// before it has no branch.
fn branches_of(tx: &Transaction, fan_in: &StepState) -> Result<Vec<Branch>, StoreError> {
    let mut st = tx.prepare(
        "SELECT s.id, s.branch_key, s.status FROM step_runs s
         WHERE s.run_id = ?1 AND s.seq = ?2 AND s.branch_key <> ''
           AND s.attempt = (SELECT MAX(t.attempt) FROM step_runs t
                            WHERE t.run_id = s.run_id AND t.seq = s.seq AND t.branch_key = s.branch_key)
         ORDER BY (SELECT MIN(u.rowid) FROM step_runs u
                   WHERE u.run_id = s.run_id AND u.seq = s.seq AND u.branch_key = s.branch_key)",
    )?;
    let rows: Vec<(String, String, String)> = st
        .query_map(params![fan_in.run_id, fan_in.seq - 1], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    if rows.is_empty() {
        return Err(refused(format!(
            "step `{}` follows no fan-out step, so it is no fan-in",
            fan_in.step_key
        )));
    }
    rows.into_iter()
        .map(|(id, key, status)| {
            let status = StepStatus::parse(&status).ok_or_else(|| {
                StoreError::Invalid(format!("step run {id} has the unknown state `{status}`"))
            })?;
            Ok(Branch { id, key, status })
        })
        .collect()
}

/// How many branches of the fan-in `fan_in_step_run_id` succeeded (their
/// latest attempts), for the owner's rule that Continue needs at least one.
pub(crate) fn succeeded_branches(
    tx: &Transaction,
    fan_in_step_run_id: &str,
) -> Result<usize, StoreError> {
    let fan_in = known(tx, fan_in_step_run_id)?;
    Ok(branches_of(tx, &fan_in)?
        .iter()
        .filter(|b| b.status == StepStatus::Succeeded)
        .count())
}

/// Story 4.2 (AD-9, AD-40): a branch a cap paused (`waiting_human`, the
/// only way a branch waits) is unfinished too, and a join may cancel it.
fn unfinished(s: StepStatus) -> bool {
    matches!(
        s,
        StepStatus::Queued | StepStatus::Running | StepStatus::WaitingHuman
    )
}

/// [`crate::WriteCommand::BeginFanOut`].
pub(crate) fn begin(
    tx: &Transaction,
    actor: &Actor,
    fan_in_step_run_id: &str,
    timeout_ms: u64,
    (need, policy): (u32, OnBranchFailure),
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "starts a fan-out")?;
    let fan_in = known(tx, fan_in_step_run_id)?;
    crate::require(&fan_in, &[StepStatus::Queued], "waits for branches")?;
    crate::run_open_for(tx, &fan_in)?;
    let branches = branches_of(tx, &fan_in)?;
    let deadline = deadline_after(now, timeout_ms, now)?;
    if need == 0 || need as usize > branches.len() {
        return Err(refused(format!(
            "the join of `{}` needs {need} branch(es), and it needs 1 to {}",
            fan_in.step_key,
            branches.len()
        )));
    }
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_branches', join_deadline = ?2, updated_at = ?3, join_need = ?4, join_on_branch_failure = ?5 WHERE id = ?1",
        params![fan_in.id, deadline, now, need, policy.as_str()],
    )?;
    Ok(vec![(
        "fan_out.begun".into(),
        fan_in.id.clone(),
        Some(json!({
            "branches": branches.len(),
            "fan_in": fan_in.id,
            "run_id": fan_in.run_id,
        })),
    )])
}

fn known(tx: &Transaction, id: &str) -> Result<StepState, StoreError> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_runs WHERE id = ?1)",
        params![id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(refused(format!("there is no step run {id}")));
    }
    step_of(tx, id)
}

/// Review round 2 (items 1, 6): the join deadline, from the writer's own
/// clock: `timeout_ms` after the later of `from` and `now`, refused unless
/// it is after `now`.
fn deadline_after(from: &str, timeout_ms: u64, now: &str) -> Result<String, StoreError> {
    let at = |t: &str| t.parse::<jiff::Timestamp>().ok();
    let ms = i64::try_from(timeout_ms)
        .ok()
        .map(jiff::SignedDuration::from_millis);
    match (at(from), at(now), ms) {
        (Some(f), Some(n), Some(ms)) => match f.max(n).checked_add(ms) {
            Ok(d) if d > n => Ok(crate::ts(d)),
            _ => Err(refused(format!(
                "a join timeout of {timeout_ms} ms gives no deadline after the writer's now"
            ))),
        },
        _ => Err(refused(format!(
            "the times {from:?} and {now:?} are not UTC times"
        ))),
    }
}

/// The cancels of a join, checked against the committed branches: each
/// names an unfinished branch of this fan-in, once; afterwards no branch is
/// unfinished.
fn check_cancels<'a>(
    branches: &'a [Branch],
    cancel: &[crate::BranchCancel],
) -> Result<Vec<&'a Branch>, StoreError> {
    let mut named = Vec::new();
    for (n, c) in cancel.iter().enumerate() {
        if cancel[..n].iter().any(|o| o.step_run_id == c.step_run_id) {
            return Err(refused(format!(
                "the join names branch step run {} twice",
                c.step_run_id
            )));
        }
        let Some(b) = branches.iter().find(|b| b.id == c.step_run_id) else {
            return Err(refused(format!(
                "step run {} is not a branch of this fan-out (the latest attempt of one of its seats)",
                c.step_run_id
            )));
        };
        if !unfinished(b.status) {
            return Err(refused(format!(
                "branch {} ({}) is {}, and a join cancels only a branch still queued, running or waiting at its budget; a branch that finished keeps its end",
                b.key,
                b.id,
                b.status.as_str()
            )));
        }
        named.push(b);
    }
    if let Some(b) = branches
        .iter()
        .find(|b| unfinished(b.status) && !named.iter().any(|n| n.id == b.id))
    {
        return Err(refused(format!(
            "branch {} ({}) is still {}, and the join neither waits for it nor cancels it",
            b.key,
            b.id,
            b.status.as_str()
        )));
    }
    Ok(named)
}

/// A fan-in's join as persisted (review round 1, item 1), and what the
/// committed rows say of it: S, F, U, whether the deadline passed at `now`
/// and whether this attempt asked its Question already.
struct Join {
    need: usize,
    policy: OnBranchFailure,
    passed: bool,
    asked: bool,
    succeeded: usize,
    failed: usize,
    unfinished: usize,
}

fn join_of(
    tx: &Transaction,
    fan_in: &StepState,
    branches: &[Branch],
    now: &str,
) -> Result<Join, StoreError> {
    let (need, policy, deadline): (Option<i64>, Option<String>, Option<String>) = tx.query_row(
        "SELECT join_need, join_on_branch_failure, join_deadline FROM step_runs WHERE id = ?1",
        params![fan_in.id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (Some(need), Some(policy)) = (need, policy.as_deref().and_then(OnBranchFailure::parse))
    else {
        return Err(refused(format!(
            "the fan-in `{}` has no persisted join",
            fan_in.step_key
        )));
    };
    let at = |t: &str| t.parse::<jiff::Timestamp>().ok();
    let passed = match (deadline.as_deref().and_then(at), at(now)) {
        (Some(d), Some(n)) => n >= d,
        _ => false,
    };
    let asked: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM inbox_items WHERE step_run_id = ?1 AND kind = 'question')",
        params![fan_in.id],
        |r| r.get(0),
    )?;
    let count = |f: fn(StepStatus) -> bool| branches.iter().filter(|b| f(b.status)).count();
    Ok(Join {
        need: usize::try_from(need).unwrap_or(usize::MAX),
        // After a Retry, `ask` acts as `fail` (row 12).
        policy: match policy {
            OnBranchFailure::Ask if asked => OnBranchFailure::Fail,
            p => p,
        },
        passed,
        asked,
        succeeded: count(|s| s == StepStatus::Succeeded),
        failed: count(|s| !unfinished(s) && s != StepStatus::Succeeded),
        unfinished: count(unfinished),
    })
}

impl Join {
    /// Whether the committed rows alone end the join unmet, with no
    /// deadline (D6 (2), (3)).
    fn ended_by_rows(&self) -> bool {
        let unreachable = self.succeeded + self.unfinished < self.need;
        match self.policy {
            OnBranchFailure::Fail => self.failed >= 1 || unreachable,
            OnBranchFailure::Continue => unreachable,
            OnBranchFailure::Ask => unreachable && self.unfinished == 0,
        }
    }
}

/// Cancels each named branch at the join: its call settled or released by
/// the rule, its other open calls lost at their reservation, its issued
/// tool calls failed as untrusted, the branch `cancelled` with
/// `cancelled_at_join` and `reason` (review round 1, item 4).
fn cancel_branches(
    tx: &Transaction,
    run_id: &str,
    cancel: &[crate::BranchCancel],
    reason: &str,
    now: &str,
    entries: &mut Vec<Entry>,
) -> Result<(), StoreError> {
    for c in cancel {
        let mut settled_call = None;
        if let Some(call) = &c.call {
            let of_step: Option<String> = tx
                .query_row(
                    "SELECT step_run_id FROM model_calls WHERE id = ?1",
                    params![call.call_id],
                    |r| r.get(0),
                )
                .optional()?;
            if of_step.as_deref() != Some(c.step_run_id.as_str()) {
                return Err(refused(format!(
                    "model call {} is not a call of branch step run {}",
                    call.call_id, c.step_run_id
                )));
            }
            if call.release || call.usage.is_some() {
                crate::stop::settle_cancelled_call(tx, run_id, call, now, entries)?;
                settled_call = Some(call.call_id.clone());
            }
            // A sent call the join cut with no usage reported: lost at its
            // reservation, as a call cut by a kill (AD-9), below.
        }
        let open: Vec<String> = {
            let mut st = tx.prepare(
                "SELECT id FROM model_calls WHERE step_run_id = ?1 AND settled = 0 ORDER BY rowid",
            )?;
            st.query_map(params![c.step_run_id], |r| r.get(0))?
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
        let issued: Vec<String> = {
            let mut st = tx.prepare(
                "SELECT id FROM tool_calls WHERE step_run_id = ?1 AND status = 'issued' ORDER BY rowid",
            )?;
            st.query_map(params![c.step_run_id], |r| r.get(0))?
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
        tx.execute(
            "UPDATE step_runs SET status = 'cancelled', ended_reason = 'cancelled_at_join', cancel_reason = ?3, finished_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![c.step_run_id, now, reason],
        )?;
        entries.push((
            "branch.cancelled_at_join".into(),
            c.step_run_id.clone(),
            Some(json!({
                "failed_tool_calls": issued.len(),
                "lost_calls": open.len(),
                "reason": reason,
                "settled_call": settled_call,
            })),
        ));
    }
    Ok(())
}

/// The fan-in, checked: known, `waiting_branches`, its run open.
fn waiting_fan_in(tx: &Transaction, id: &str) -> Result<StepState, StoreError> {
    let fan_in = known(tx, id)?;
    crate::require(
        &fan_in,
        &[StepStatus::WaitingBranches],
        "ends its wait for branches",
    )?;
    // Story 4.2: a branch waiting at its budget does not hold its own join.
    let branches = branches_of(tx, &fan_in)?;
    if branches
        .iter()
        .any(|b| b.status == StepStatus::WaitingHuman)
    {
        // Review round 2: only a branch paused at its budget (its attempt
        // holds a `budget_breaches` row) is exempt, as in `run_open_to`.
        for b in branches
            .iter()
            .filter(|b| b.status == StepStatus::WaitingHuman)
        {
            let at_budget: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM budget_breaches WHERE step_run_id = ?1)",
                params![b.id],
                |r| r.get(0),
            )?;
            if !at_budget {
                return Err(refused(format!(
                    "branch {} ({}) waits for a person, not at its budget, so the join does not end",
                    b.key, b.id
                )));
            }
        }
        let (status, finished): (String, Option<String>) = tx.query_row(
            "SELECT status, finished_at FROM runs WHERE id = ?1",
            params![fan_in.run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if finished.is_some() || matches!(status.as_str(), "succeeded" | "failed" | "cancelled") {
            return Err(refused(format!(
                "run {} has finished ({status}), so its join does not end",
                fan_in.run_id
            )));
        }
        let mut st = tx.prepare(
            "SELECT id, step_key FROM step_runs WHERE run_id = ?1 AND status = 'waiting_human' AND id <> ?2",
        )?;
        let waiting: Vec<(String, String)> = st
            .query_map(params![fan_in.run_id, fan_in.id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<_, _>>()?;
        if let Some((_, key)) = waiting
            .iter()
            .find(|(id, _)| !branches.iter().any(|b| &b.id == id))
        {
            return Err(refused(format!(
                "step `{key}` of run {} waits for a person, so the join does not end until its Inbox item is resolved",
                fan_in.run_id
            )));
        }
        // As `run_open_to`: a decision a person made that the engine has
        // not applied yet holds the join too.
        if let Some((key, item)) = crate::unapplied_decision(tx, &fan_in.run_id, Some(&fan_in.id))?
        {
            return Err(refused(format!(
                "a person resolved Inbox item {item} of step `{key}` of run {}, and the engine has not applied that decision yet, so the join does not end",
                fan_in.run_id
            )));
        }
    } else {
        crate::run_open_for(tx, &fan_in)?;
    }
    Ok(fan_in)
}

/// [`crate::WriteCommand::MeetJoin`]: the join is met from the committed
/// rows: at least one branch succeeded and every branch finished, once the
/// named ones are cancelled. The fan-in `waiting_branches → queued`.
pub(crate) fn meet(
    tx: &Transaction,
    actor: &Actor,
    fan_in_step_run_id: &str,
    cancel: &[crate::BranchCancel],
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "meets a join")?;
    let fan_in = waiting_fan_in(tx, fan_in_step_run_id)?;
    let branches = branches_of(tx, &fan_in)?;
    check_cancels(&branches, cancel)?;
    let join = join_of(tx, &fan_in, &branches, now)?;
    let succeeded = join.succeeded;
    if succeeded < join.need {
        return Err(refused(format!(
            "{succeeded} branch(es) of the fan-in `{}` succeeded and its join needs {}, so it is not met",
            fan_in.step_key, join.need
        )));
    }
    let mut entries = Vec::new();
    cancel_branches(
        tx,
        &fan_in.run_id,
        cancel,
        "cancelled_at_quorum",
        now,
        &mut entries,
    )?;
    tx.execute(
        "UPDATE step_runs SET status = 'queued', updated_at = ?2 WHERE id = ?1",
        params![fan_in.id, now],
    )?;
    entries.insert(
        0,
        (
            "join.met".into(),
            fan_in.id.clone(),
            Some(json!({
                "branches": branches.len(),
                "cancelled": cancel.len(),
                "succeeded": succeeded,
            })),
        ),
    );
    Ok(entries)
}

/// [`crate::WriteCommand::EndJoin`]: the join ends unmet. Fail: the fan-in
/// `waiting_branches → failed`, its Failure item, the run `failed`. Ask:
/// the fan-in `waiting_branches → waiting_human` with one Question offering
/// the three fan-in choices, once per fan-in attempt.
pub(crate) fn end(
    tx: &Transaction,
    actor: &Actor,
    fan_in_step_run_id: &str,
    outcome: &JoinEnd,
    cancel: &[crate::BranchCancel],
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "ends a join")?;
    let fan_in = waiting_fan_in(tx, fan_in_step_run_id)?;
    let branches = branches_of(tx, &fan_in)?;
    check_cancels(&branches, cancel)?;
    // Review round 1 (item 1; D6): the outcome is the one the persisted
    // join and the committed rows give.
    let join = join_of(tx, &fan_in, &branches, now)?;
    if join.succeeded >= join.need {
        return Err(refused(format!(
            "{} branch(es) of the fan-in `{}` succeeded and its join needs {}, so it is met and does not end unmet",
            join.succeeded, fan_in.step_key, join.need
        )));
    }
    let by_rows = join.ended_by_rows();
    let fits = match (outcome, join.policy) {
        (JoinEnd::Fail { .. }, OnBranchFailure::Fail | OnBranchFailure::Continue) => {
            by_rows || join.passed
        }
        (JoinEnd::Ask { .. }, OnBranchFailure::Ask) => !join.asked && (by_rows || join.passed),
        _ => false,
    };
    if !fits {
        return Err(refused(format!(
            "the join of `{}` (`on_branch_failure: {}`; {} succeeded, {} failed, {} unfinished of {} needed; deadline {}) does not end that way now",
            fan_in.step_key,
            join.policy.as_str(),
            join.succeeded,
            join.failed,
            join.unfinished,
            join.need,
            if join.passed { "passed" } else { "ahead" }
        )));
    }
    let reason = if by_rows { "cancelled" } else { "timed_out" };
    let item = match outcome {
        JoinEnd::Fail { item } | JoinEnd::Ask { item } => item,
    };
    if item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a join's item is raised on the fan-in, with no payload and no max_returns".into(),
        ));
    }
    let mut entries = Vec::new();
    cancel_branches(tx, &fan_in.run_id, cancel, reason, now, &mut entries)?;
    let (word, mut tail) = match outcome {
        JoinEnd::Fail { item } => {
            if item.kind != InboxKind::Failure {
                return Err(refused(format!(
                    "a join that fails raises a Failure item, not a {}",
                    item.kind.title()
                )));
            }
            tx.execute(
                "UPDATE step_runs SET status = 'failed', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![fan_in.id, now],
            )?;
            let created = create_item(tx, &fan_in, item, now)?;
            finish_run(tx, &fan_in.run_id, "failed", now)?;
            (
                "failed",
                vec![
                    created,
                    (
                        "run.finished".into(),
                        fan_in.run_id.clone(),
                        Some(json!({"status": "failed"})),
                    ),
                ],
            )
        }
        JoinEnd::Ask { item } => {
            if item.kind != InboxKind::Question {
                return Err(refused(format!(
                    "a join that asks raises a Question, not a {}",
                    item.kind.title()
                )));
            }
            let asked: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM inbox_items WHERE step_run_id = ?1 AND kind = 'question')",
                params![fan_in.id],
                |r| r.get(0),
            )?;
            if asked {
                return Err(refused(format!(
                    "the fan-in `{}` attempt {} asked its Question once already; a branch that fails after a Retry fails the run",
                    fan_in.step_key, fan_in.attempt
                )));
            }
            tx.execute(
                "UPDATE step_runs SET status = 'waiting_human', updated_at = ?2 WHERE id = ?1",
                params![fan_in.id, now],
            )?;
            let created = create_item_with(
                tx,
                &fan_in,
                item,
                Some(&overflow::choices_json(&QuestionChoice::FAN_IN)),
                now,
            )?;
            ("asked", vec![created])
        }
    };
    let mut out = vec![(
        "join.ended".into(),
        fan_in.id.clone(),
        Some(json!({
            "branches": branches.len(),
            "cancelled": cancel.len(),
            "item": item.id,
            "outcome": word,
        })),
    )];
    out.append(&mut entries);
    out.append(&mut tail);
    Ok(out)
}

/// The fan-in Question `item_id` on `fan_in`, answered `want` by a person
/// (as committed), not closed.
fn answered_by_a_person(
    tx: &Transaction,
    item_id: &str,
    fan_in: &StepState,
    want: QuestionChoice,
) -> Result<crate::InboxItemRow, StoreError> {
    let Some(item) = item_of(tx, item_id)? else {
        return Err(refused(format!("there is no Inbox item {item_id}")));
    };
    if let Some(words) = crate::closed_words(&item) {
        return Err(refused(words));
    }
    if item.step_run_id.as_deref() != Some(fan_in.id.as_str()) || item.kind != InboxKind::Question {
        return Err(refused(format!(
            "Inbox item {item_id} is not the Question of the fan-in `{}`",
            fan_in.step_key
        )));
    }
    if item.status != "resolved" || item.choice != Some(want) {
        return Err(refused(format!(
            "Inbox item {item_id} was not answered `{}` ({}), so there is nothing to apply (AD-15)",
            want.as_str(),
            want.label()
        )));
    }
    if !matches!(item.resolver(), Some(Actor::Human { .. })) {
        return Err(refused(format!(
            "Inbox item {item_id} was not answered by a person ({}), and the engine applies only a person's answer (AD-15)",
            crate::resolver_words(item.resolved_by.as_deref())
        )));
    }
    Ok(item)
}

/// [`crate::WriteCommand::RetryBranches`] (owner Q1; AD-8 as amended): the
/// engine's apply of a person's Retry: attempt + 1 of each branch that
/// failed or was cancelled (never a succeeded one), queued under its own
/// branch key, and the fan-in `waiting_human → waiting_branches` with the
/// new deadline, in one transaction.
pub(crate) fn retry(
    tx: &Transaction,
    actor: &Actor,
    fan_in_step_run_id: &str,
    (item_id, config_hash): (&str, &str),
    timeout_ms: u64,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "applies a Retry")?;
    let fan_in = known(tx, fan_in_step_run_id)?;
    let item = answered_by_a_person(tx, item_id, &fan_in, QuestionChoice::RetryBranches)?;
    crate::require(&fan_in, &[StepStatus::WaitingHuman], "retries its branches")?;
    // Review round 1 (items 2, 7): on the run's pinned snapshot only
    // (AD-16), and never on a run that has finished.
    crate::run_open_for(tx, &fan_in)?;
    let pinned: Option<String> = tx.query_row(
        "SELECT config_hash FROM runs WHERE id = ?1",
        params![fan_in.run_id],
        |r| r.get(0),
    )?;
    if pinned.as_deref() != Some(config_hash) {
        return Err(refused(format!(
            "the Retry is applied on the configuration run {} pinned, and the project's has changed since",
            fan_in.run_id
        )));
    }
    let started: Option<String> = tx.query_row(
        "SELECT started_at FROM step_runs WHERE id = ?1",
        params![fan_in.id],
        |r| r.get(0),
    )?;
    if started.is_some() {
        return Err(refused(format!(
            "the fan-in `{}` attempt {} has started, so its branches are not retried",
            fan_in.step_key, fan_in.attempt
        )));
    }
    let from = item.resolved_at.as_deref().unwrap_or(now);
    let deadline = deadline_after(from, timeout_ms, now)?;
    let branches = branches_of(tx, &fan_in)?;
    let again: Vec<&Branch> = branches
        .iter()
        .filter(|b| matches!(b.status, StepStatus::Failed | StepStatus::Cancelled))
        .collect();
    if again.is_empty() {
        return Err(refused(format!(
            "no branch of the fan-in `{}` failed or was cancelled, so there is nothing to retry",
            fan_in.step_key
        )));
    }
    for b in &again {
        let (seq, attempt): (i64, i64) = tx.query_row(
            "SELECT seq, attempt FROM step_runs WHERE id = ?1",
            params![b.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let key: String = tx.query_row(
            "SELECT step_key FROM step_runs WHERE id = ?1",
            params![b.id],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', 0, ?6, ?7)",
            params![new_id(), fan_in.run_id, key, seq, attempt + 1, now, b.key],
        )?;
    }
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_branches', join_deadline = ?2, updated_at = ?3 WHERE id = ?1",
        params![fan_in.id, deadline, now],
    )?;
    Ok(vec![(
        "join.retried".into(),
        fan_in.id.clone(),
        Some(json!({
            "item": item_id,
            "retried": again.len(),
            "run_id": fan_in.run_id,
        })),
    )])
}

/// [`crate::WriteCommand::ApplyAnswer`] for a fan-in Question (D9): Fail
/// fails the fan-in that never started and the run, with the engine's
/// words as its output. Continue is applied by the fan-in's start
/// (`StartAttempt`) and Retry by [`retry`], never here.
pub(crate) fn apply_fail(
    tx: &Transaction,
    item: &crate::InboxItemRow,
    words: Option<&str>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let fan_in = step_of(tx, item.step_run()?)?;
    let choice = item.choice;
    match choice {
        Some(QuestionChoice::FailRun) => {}
        Some(c) => {
            return Err(refused(format!(
                "the answer `{}` to Inbox item {} is applied by the fan-in moving on (its start, or its Retry), not here",
                c.as_str(),
                item.id
            )));
        }
        None => {
            return Err(refused(format!(
                "Inbox item {} is open: no person has answered it, so there is nothing to apply (AD-15)",
                item.id
            )));
        }
    }
    answered_by_a_person(tx, &item.id, &fan_in, QuestionChoice::FailRun)?;
    crate::run_open_for(tx, &fan_in)?;
    let started: Option<String> = tx.query_row(
        "SELECT started_at FROM step_runs WHERE id = ?1",
        params![fan_in.id],
        |r| r.get(0),
    )?;
    if fan_in.status != StepStatus::Running || started.is_some() {
        return Err(refused(format!(
            "the fan-in `{}` attempt {} is {}, so the answer to Inbox item {} was applied already or cannot be",
            fan_in.step_key,
            fan_in.attempt,
            fan_in.status.as_str(),
            item.id
        )));
    }
    let Some(words) = words.filter(|w| !w.trim().is_empty()) else {
        return Err(refused(
            "Fail ends the fan-in and the run, and needs the engine's words for it".into(),
        ));
    };
    let output = Some(words.to_string());
    crate::finish_step(tx, &fan_in.id, "failed", &output, now)?;
    finish_run(tx, &fan_in.run_id, "failed", now)?;
    Ok(vec![
        (
            "question.applied".into(),
            item.id.clone(),
            Some(json!({
                "choice": QuestionChoice::FailRun.as_str(),
                "item": item.id,
                "step_run_id": fan_in.id,
            })),
        ),
        (
            "step.finished".into(),
            fan_in.id.clone(),
            Some(json!({
                "output_sha256": crate::audit::sha256_hex(words),
                "status": "failed",
            })),
        ),
        (
            "run.finished".into(),
            fan_in.run_id.clone(),
            Some(json!({"status": "failed"})),
        ),
    ])
}

/// Whether `step` is a fan-in a person answered Continue that never
/// started (D7): `running`, no start time, its Question resolved
/// `continue_with_finished` by a person (as committed), not closed.
pub(crate) fn continued(tx: &Transaction, step: &StepState) -> Result<bool, StoreError> {
    if step.status != StepStatus::Running {
        return Ok(false);
    }
    let found: Option<(Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT s.started_at, i.resolved_by FROM step_runs s JOIN inbox_items i ON i.step_run_id = s.id
             WHERE s.id = ?1 AND i.kind = 'question' AND i.status = 'resolved'
               AND i.choice = 'continue_with_finished' AND i.closed IS NULL
             LIMIT 1",
            params![step.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((started, by)) = found else {
        return Ok(false);
    };
    let person = by
        .as_deref()
        .and_then(|b| serde_json::from_str::<Actor>(b).ok())
        .is_some_and(|a| matches!(a, Actor::Human { .. }));
    Ok(started.is_none() && person)
}

/// [`crate::WriteCommand::EndFanOut`] (D10).
pub(crate) fn end_fan_out(
    tx: &Transaction,
    actor: &Actor,
    branch_step_run_id: &str,
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    engine_only(actor, "ends a fan-out")?;
    let branch = known(tx, branch_step_run_id)?;
    let key: String = tx.query_row(
        "SELECT branch_key FROM step_runs WHERE id = ?1",
        params![branch.id],
        |r| r.get(0),
    )?;
    if key.is_empty() {
        return Err(refused(format!(
            "step run {} is not a branch of a fan-out step",
            branch.id
        )));
    }
    crate::require(
        &branch,
        &[StepStatus::Failed, StepStatus::Cancelled],
        "ends its fan-out",
    )?;
    let open: Option<String> = tx
        .query_row(
            "SELECT s.branch_key FROM step_runs s
             WHERE s.run_id = ?1 AND s.seq = ?2 AND s.branch_key <> '' AND s.status IN ('queued', 'running')
               AND s.attempt = (SELECT MAX(t.attempt) FROM step_runs t
                                WHERE t.run_id = s.run_id AND t.seq = s.seq AND t.branch_key = s.branch_key)
             LIMIT 1",
            params![branch.run_id, branch.seq],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(open) = open {
        return Err(refused(format!(
            "branch {open} of step `{}` is still unfinished, so the fan-out has not ended",
            branch.step_key
        )));
    }
    if item.kind != InboxKind::Failure || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a fan-out that fails raises a Failure item with no payload and no max_returns".into(),
        ));
    }
    let created = create_item(tx, &branch, item, now)?;
    finish_run(tx, &branch.run_id, "failed", now)?;
    Ok(vec![
        (
            "fan_out.failed".into(),
            branch.id.clone(),
            Some(json!({"item": item.id, "run_id": branch.run_id})),
        ),
        created,
        (
            "run.finished".into(),
            branch.run_id.clone(),
            Some(json!({"status": "failed"})),
        ),
    ])
}

/// Story 3.14 (D17): checks a fan-in's `branch_output` or `branch_missing`
/// input of the attempt `fan_in`; returns the input's taint.
pub(crate) fn branch_input(
    tx: &Transaction,
    fan_in: &StepState,
    input: &crate::StepInput,
) -> Result<am_domain::Taint, StoreError> {
    let Some(from) = &input.from_step_run else {
        return Err(refused(format!(
            "a `{}` input names the branch attempt it comes from",
            input.kind
        )));
    };
    let found: Option<(String, i64, String, String, i64)> = tx
        .query_row(
            "SELECT run_id, seq, branch_key, status, taint FROM step_runs WHERE id = ?1",
            params![from],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((run, seq, key, status, taint)) = found else {
        return Err(refused(format!("there is no step run {from}")));
    };
    if run != fan_in.run_id || seq != fan_in.seq - 1 || key.is_empty() {
        return Err(refused(format!(
            "step run {from} is not a branch of the fan-out step right before `{}`",
            fan_in.step_key
        )));
    }
    if input.label != format!("branch:{key}") {
        return Err(refused(format!(
            "the input of branch {key} is labelled `branch:{key}`, not `{}`",
            input.label
        )));
    }
    let succeeded = status == "succeeded";
    match input.kind.as_str() {
        "branch_output" if succeeded => {
            Ok(input.taint.raise(am_domain::Taint::of_flag(taint != 0)))
        }
        "branch_missing" if matches!(status.as_str(), "failed" | "cancelled") => {
            if input.taint.is_tainted() {
                return Err(refused(
                    "a missing branch gives no output, so its edge carries no taint".into(),
                ));
            }
            Ok(am_domain::Taint::Clean)
        }
        kind => Err(refused(format!(
            "branch {key} is {status}, and a `{kind}` input comes from a branch that {}",
            if kind == "branch_output" {
                "succeeded"
            } else {
                "failed or was cancelled"
            }
        ))),
    }
}

/// Review round 1 (items 1, 5, 6): the checks on a step's start that a
/// fan-out adds. A branch journals only its own seat. A fan-in (the step
/// after a fan-out step) starts only once `MeetJoin` requeued it (it is
/// `queued` with a deadline) or a person's Continue let it run, and names
/// the latest attempt of every branch once, as a `branch_output` or a
/// `branch_missing` input.
pub(crate) fn check_start(
    tx: &Transaction,
    step: &StepState,
    inputs: &[crate::StepInput],
    seat: Option<&str>,
) -> Result<(), StoreError> {
    let (key, deadline): (String, Option<String>) = tx.query_row(
        "SELECT branch_key, join_deadline FROM step_runs WHERE id = ?1",
        params![step.id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if !key.is_empty() && seat != Some(key.as_str()) {
        return Err(refused(format!(
            "branch {key} of step `{}` runs as its own seat, not as {seat:?}",
            step.step_key
        )));
    }
    let fan_in: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_runs WHERE run_id = ?1 AND seq = ?2 AND branch_key <> '')",
        params![step.run_id, step.seq - 1],
        |r| r.get(0),
    )?;
    if !fan_in {
        return Ok(());
    }
    if step.status == StepStatus::Queued && deadline.is_none() {
        return Err(refused(format!(
            "the fan-in `{}` starts only once its join is met or a person answers Continue",
            step.step_key
        )));
    }
    let branches = branches_of(tx, step)?;
    let mut named: Vec<&str> = Vec::new();
    for input in inputs
        .iter()
        .filter(|i| matches!(i.kind.as_str(), "branch_output" | "branch_missing"))
    {
        let from = input.from_step_run.as_deref().unwrap_or_default();
        if !branches.iter().any(|b| b.id == from) || named.contains(&from) {
            return Err(refused(format!(
                "the fan-in `{}` names each branch's latest attempt once, and step run {from} is not one or is named twice",
                step.step_key
            )));
        }
        named.push(from);
    }
    if let Some(b) = branches.iter().find(|b| !named.contains(&b.id.as_str())) {
        return Err(refused(format!(
            "the fan-in `{}` names every branch, and leaves out branch {}",
            step.step_key, b.key
        )));
    }
    Ok(())
}
