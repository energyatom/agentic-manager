//! Schedules (epic 4 story 1; AD-8, AD-18, AD-19, AD-24, AD-28): the
//! writer's side of the scheduler loop. A trigger is its workflow id and its
//! index in that workflow's `triggers:` list; a new one starts
//! `paused:owner` (owner answer 1); only a person resumes one; a skipped
//! fire is audited; one schedule notice per (trigger, interrupted run); a
//! run start's idempotency key names the one run it started (owner answer
//! 5); a scheduled create is refused while the workflow has any unfinished
//! run, in the transaction that would create it.

use am_domain::{Actor, InboxKind};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use crate::{Entry, NewInboxItem, Reader, StoreError, audit, create_item, step_of};

/// A new trigger's state (owner answer 1, 2026-12-12).
pub const PAUSED_OWNER: &str = "paused:owner";
/// The state of a trigger whose workflow or cron left the valid config.
pub const PAUSED_INVALID: &str = "paused:invalid-config";
/// A trigger that fires.
pub const ACTIVE: &str = "active";

/// The origin of a run a schedule started.
pub const ORIGIN_SCHEDULED: &str = "scheduled";

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

fn known(tx: &Transaction, trigger_id: &str) -> Result<(), StoreError> {
    let known: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM triggers WHERE id = ?1)",
        params![trigger_id],
        |r| r.get(0),
    )?;
    if !known {
        return Err(refused(format!("there is no trigger {trigger_id}")));
    }
    Ok(())
}

/// A schedule's row as the loop and the list read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRow {
    pub id: String,
    pub workflow: String,
    pub index: u32,
    pub cron: String,
    pub tz: String,
    pub catch_up: String,
    pub state: String,
    pub next_fire: Option<String>,
    pub last_fired: Option<String>,
}

/// A fan-in waiting for its branches past its persisted deadline (DR-252),
/// with what the committed rows say of its join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueJoin {
    pub run_id: String,
    pub fan_in_step_run_id: String,
    pub fan_in_key: String,
    /// The fan-out step's key.
    pub fan_out_key: String,
    pub need: u32,
    /// `fail`, `continue` or `ask`, as persisted.
    pub on_branch_failure: String,
    /// Whether this fan-in attempt asked its Question already.
    pub asked: bool,
    /// The latest attempt of each branch, in declared order.
    pub branches: Vec<DueBranch>,
}

/// One branch of a [`DueJoin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueBranch {
    pub step_run_id: String,
    pub seat: String,
    pub status: String,
    pub cancel_reason: Option<String>,
}

/// [`crate::WriteCommand::SyncTrigger`]: the trigger at (`workflow`,
/// `index`) takes `cron`, `tz`, `catch_up` and `next_fire`, keeping its id
/// and state; a new one is inserted as `trigger_id`, `paused:owner`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync(
    tx: &Transaction,
    trigger_id: &str,
    workflow: &str,
    index: u32,
    cron: &str,
    tz: &str,
    catch_up: &str,
    next_fire: &Option<String>,
) -> Result<Entry, StoreError> {
    if !matches!(catch_up, "once" | "skip" | "all") {
        return Err(refused(format!(
            "a catch-up policy is once, skip or all, not `{catch_up}`"
        )));
    }
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM triggers WHERE workflow = ?1 AND trigger_index = ?2",
            params![workflow, index],
            |r| r.get(0),
        )
        .optional()?;
    let (id, new) = match existing {
        Some(id) => {
            tx.execute(
                "UPDATE triggers SET cron = ?2, tz = ?3, catch_up = ?4, next_fire = ?5 WHERE id = ?1",
                params![id, cron, tz, catch_up, next_fire],
            )?;
            (id, false)
        }
        None => {
            tx.execute(
                "INSERT INTO triggers (id, cron, tz, catch_up, state, next_fire, last_fired, workflow, trigger_index) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8)",
                params![trigger_id, cron, tz, catch_up, PAUSED_OWNER, next_fire, workflow, index],
            )?;
            (trigger_id.to_string(), true)
        }
    };
    Ok((
        "trigger.synced".into(),
        id,
        Some(json!({
            "catch_up": catch_up,
            "cron": cron,
            "index": index,
            "new": new,
            "next_fire": next_fire,
            "tz": tz,
            "workflow": workflow,
        })),
    ))
}

/// [`crate::WriteCommand::PauseTrigger`]: `paused:<reason>`, by the app.
pub(crate) fn pause(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    reason: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app pauses a trigger for its config; {} cannot",
            actor.describe()
        )));
    }
    if reason != "invalid-config" {
        return Err(refused(format!(
            "the app pauses a trigger only for invalid-config, not `{reason}`"
        )));
    }
    known(tx, trigger_id)?;
    tx.execute(
        "UPDATE triggers SET state = ?2 WHERE id = ?1",
        params![trigger_id, PAUSED_INVALID],
    )?;
    Ok((
        "trigger.paused".into(),
        trigger_id.to_string(),
        Some(json!({"reason": reason})),
    ))
}

/// [`crate::WriteCommand::RemoveTrigger`]: the row and its fires go.
pub(crate) fn remove(tx: &Transaction, trigger_id: &str) -> Result<Entry, StoreError> {
    known(tx, trigger_id)?;
    tx.execute(
        "DELETE FROM fires WHERE trigger_id = ?1",
        params![trigger_id],
    )?;
    tx.execute("DELETE FROM triggers WHERE id = ?1", params![trigger_id])?;
    Ok(("trigger.removed".into(), trigger_id.to_string(), None))
}

/// [`crate::WriteCommand::ResumeTrigger`]: a person's resume (AD-8,
/// AD-15): `active`, its next fire `next_fire` (computed from now: no
/// catch-up of the paused time). Refused for anyone but a person.
pub(crate) fn resume(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    next_fire: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person resumes a schedule (AD-8, AD-15); {} cannot",
            actor.describe()
        )));
    }
    if next_fire.parse::<jiff::Timestamp>().is_err() {
        return Err(refused(format!("`{next_fire}` is not a UTC time")));
    }
    known(tx, trigger_id)?;
    tx.execute(
        "UPDATE triggers SET state = ?2, next_fire = ?3 WHERE id = ?1",
        params![trigger_id, ACTIVE, next_fire],
    )?;
    Ok((
        "trigger.resumed".into(),
        trigger_id.to_string(),
        Some(json!({"next_fire": next_fire})),
    ))
}

/// [`crate::WriteCommand::OwnerPauseTrigger`]: a person pauses an
/// `active` schedule (story 4.3; AD-8, AD-15). Refused for anyone but a
/// person and for a schedule that is not active.
pub(crate) fn owner_pause(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person pauses a schedule (AD-8, AD-15); {} cannot",
            actor.describe()
        )));
    }
    known(tx, trigger_id)?;
    let n = tx.execute(
        "UPDATE triggers SET state = ?2 WHERE id = ?1 AND state = 'active'",
        params![trigger_id, PAUSED_OWNER],
    )?;
    if n != 1 {
        return Err(refused(format!(
            "the schedule {trigger_id} is not active, so there is nothing to pause"
        )));
    }
    Ok((
        "trigger.paused".into(),
        trigger_id.to_string(),
        Some(json!({"reason": "owner"})),
    ))
}

/// [`crate::WriteCommand::SkipFire`]: a fire that started nothing, audited
/// with the run that blocked it (or the reason), its next fire moved on.
pub(crate) fn skip(
    tx: &Transaction,
    trigger_id: &str,
    scheduled_for: &str,
    next_fire: &str,
    blocking_run: &Option<String>,
    reason: &str,
) -> Result<Entry, StoreError> {
    known(tx, trigger_id)?;
    tx.execute(
        "UPDATE triggers SET next_fire = ?2 WHERE id = ?1",
        params![trigger_id, next_fire],
    )?;
    Ok((
        "trigger.skipped".into(),
        trigger_id.to_string(),
        Some(json!({
            "blocking_run": blocking_run,
            "next_fire": next_fire,
            "reason": reason,
            "scheduled_for": scheduled_for,
        })),
    ))
}

/// [`crate::WriteCommand::ScheduleNotice`]: the one notice of (trigger,
/// run), on the run's latest started step run, by the app (AD-28).
pub(crate) fn notice(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    run_id: &str,
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app's engine creates an Inbox item (AD-28); {} cannot",
            actor.describe()
        )));
    }
    if item.kind != InboxKind::Failure || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a schedule notice is a Failure item with no payload".into(),
        ));
    }
    known(tx, trigger_id)?;
    let raised: Option<String> = tx
        .query_row(
            "SELECT item_id FROM schedule_notices WHERE trigger_id = ?1 AND run_id = ?2",
            params![trigger_id, run_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(item_id) = raised {
        return Err(refused(format!(
            "the schedule {trigger_id} raised its notice {item_id} for run {run_id} already, and raises one per run"
        )));
    }
    let Some(step_run_id) = latest_started_step(tx, run_id)? else {
        return Err(refused(format!(
            "run {run_id} has no started step run to attach a notice to"
        )));
    };
    let step = step_of(tx, &step_run_id)?;
    let created = create_item(tx, &step, item, now)?;
    tx.execute(
        "INSERT INTO schedule_notices (trigger_id, run_id, item_id, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![trigger_id, run_id, item.id, now],
    )?;
    Ok(vec![
        created,
        (
            "schedule.notice".into(),
            trigger_id.to_string(),
            Some(json!({"item": item.id, "run_id": run_id})),
        ),
    ])
}

fn latest_started_step(tx: &Transaction, run_id: &str) -> Result<Option<String>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT id FROM step_runs WHERE run_id = ?1 AND started_at IS NOT NULL ORDER BY started_at DESC, rowid DESC LIMIT 1",
            params![run_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// A run start's idempotency key: 1 to 200 characters, no control
/// character; else why not, in words.
pub fn valid_start_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.chars().count() > 200 || key.chars().any(char::is_control) {
        return Err("an idempotency key is 1 to 200 characters with no control character".into());
    }
    Ok(())
}

/// [`crate::WriteCommand::ClaimRunStartKey`]: the key names the run
/// `run_id` of `workflow`, recorded once that run exists (a refused start
/// leaves no key); a key already recorded is refused.
pub(crate) fn claim_key(
    tx: &Transaction,
    actor: &Actor,
    key: &str,
    workflow: &str,
    run_id: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "a run start's key is a person's; {} cannot claim one",
            actor.describe()
        )));
    }
    valid_start_key(key).map_err(refused)?;
    let run_workflow: Option<String> = tx
        .query_row(
            "SELECT workflow FROM runs WHERE id = ?1",
            params![run_id],
            |r| r.get(0),
        )
        .optional()?;
    if run_workflow.as_deref() != Some(workflow) {
        return Err(refused(format!(
            "there is no run {run_id} of workflow `{workflow}` for the key to name"
        )));
    }
    let held: Option<String> = tx
        .query_row(
            "SELECT run_id FROM run_start_keys WHERE idempotency_key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(run) = held {
        return Err(refused(format!("the key names the run {run} already")));
    }
    tx.execute(
        "INSERT INTO run_start_keys (idempotency_key, workflow, run_id, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![key, workflow, run_id, now],
    )?;
    Ok((
        "run.start_key".into(),
        run_id.to_string(),
        Some(json!({"key_sha256": audit::sha256_hex(key), "workflow": workflow})),
    ))
}

/// The scheduled create's check (AD-19, DR-239): refused, naming the
/// blocking run, while `workflow` has any unfinished run.
pub(crate) fn no_unfinished_run(tx: &Transaction, workflow: &str) -> Result<(), StoreError> {
    let blocking: Option<String> = tx
        .query_row(
            "SELECT id FROM runs WHERE workflow = ?1 AND status NOT IN ('succeeded', 'failed', 'cancelled') ORDER BY status = 'queued', created_at, rowid LIMIT 1",
            params![workflow],
            |r| r.get(0),
        )
        .optional()?;
    match blocking {
        Some(run) => Err(StoreError::WorkflowBusy {
            workflow: workflow.to_string(),
            run,
        }),
        None => Ok(()),
    }
}

impl Reader {
    /// Every schedule's row, by workflow, then index.
    pub fn schedules(&self) -> Result<Vec<ScheduleRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, workflow, trigger_index, cron, tz, catch_up, state, next_fire, last_fired FROM triggers WHERE workflow IS NOT NULL ORDER BY workflow, trigger_index",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ScheduleRow {
                id: r.get(0)?,
                workflow: r.get(1)?,
                index: r.get(2)?,
                cron: r.get(3)?,
                tz: r.get(4)?,
                catch_up: r.get(5)?,
                state: r.get(6)?,
                next_fire: r.get(7)?,
                last_fired: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The notice the schedule `trigger_id` raised for `run_id`, if any.
    pub fn schedule_notice(
        &self,
        trigger_id: &str,
        run_id: &str,
    ) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT item_id FROM schedule_notices WHERE trigger_id = ?1 AND run_id = ?2",
                params![trigger_id, run_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Whether `run_id` has a started step run a notice can attach to.
    pub fn has_started_step(&self, run_id: &str) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM step_runs WHERE run_id = ?1 AND started_at IS NOT NULL)",
            params![run_id],
            |r| r.get(0),
        )?)
    }

    /// The run the idempotency key `key` started and its workflow.
    pub fn run_start_key(&self, key: &str) -> Result<Option<(String, String)>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT run_id, workflow FROM run_start_keys WHERE idempotency_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Every fan-in waiting for its branches whose persisted join deadline
    /// is at or before `now` (DR-252), oldest run first.
    pub fn due_joins(&self, now: &str) -> Result<Vec<DueJoin>, StoreError> {
        let now: jiff::Timestamp = now
            .parse()
            .map_err(|_| StoreError::Invalid(format!("`{now}` is not a UTC time")))?;
        let mut st = self.conn.prepare(
            "SELECT s.id, s.run_id, s.step_key, s.seq, s.join_deadline, s.join_need, s.join_on_branch_failure
             FROM step_runs s JOIN runs r ON r.id = s.run_id
             WHERE s.status = 'waiting_branches' AND s.join_deadline IS NOT NULL
               AND r.status NOT IN ('succeeded', 'failed', 'cancelled')
             ORDER BY r.created_at, s.rowid",
        )?;
        type Waiting = (
            String,
            String,
            String,
            i64,
            String,
            Option<i64>,
            Option<String>,
        );
        let waiting: Vec<Waiting> = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (id, run_id, key, seq, deadline, need, policy) in waiting {
            let passed = deadline.parse::<jiff::Timestamp>().is_ok_and(|d| now >= d);
            let (Some(need), Some(policy)) = (need, policy) else {
                continue;
            };
            if !passed {
                continue;
            }
            let mut st = self.conn.prepare(
                "SELECT s.id, s.step_key, s.branch_key, s.status, s.cancel_reason FROM step_runs s
                 WHERE s.run_id = ?1 AND s.seq = ?2 AND s.branch_key <> ''
                   AND s.attempt = (SELECT MAX(t.attempt) FROM step_runs t
                                    WHERE t.run_id = s.run_id AND t.seq = s.seq AND t.branch_key = s.branch_key)
                 ORDER BY (SELECT MIN(u.rowid) FROM step_runs u
                           WHERE u.run_id = s.run_id AND u.seq = s.seq AND u.branch_key = s.branch_key)",
            )?;
            let rows: Vec<(String, String, String, String, Option<String>)> = st
                .query_map(params![run_id, seq - 1], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<_, _>>()?;
            let Some(fan_out_key) = rows.first().map(|r| r.1.clone()) else {
                continue;
            };
            let asked: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM inbox_items WHERE step_run_id = ?1 AND kind = 'question')",
                params![id],
                |r| r.get(0),
            )?;
            out.push(DueJoin {
                run_id,
                fan_in_step_run_id: id,
                fan_in_key: key,
                fan_out_key,
                need: u32::try_from(need).unwrap_or(u32::MAX),
                on_branch_failure: policy,
                asked,
                branches: rows
                    .into_iter()
                    .map(|(step_run_id, _, seat, status, cancel_reason)| DueBranch {
                        step_run_id,
                        seat,
                        status,
                        cancel_reason,
                    })
                    .collect(),
            });
        }
        Ok(out)
    }
}
