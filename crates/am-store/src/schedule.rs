//! Schedules (epic 4 story 1; AD-8, AD-18, AD-19, AD-24, AD-28): the
//! writer's side of the scheduler loop. A trigger is its workflow id and its
//! index in that workflow's `triggers:` list; a new one starts
//! `paused:owner` (owner answer 1); only a person resumes one; a skipped
//! fire is audited; one schedule notice per (trigger, interrupted run); a
//! run start's idempotency key names the one run it started (owner answer
//! 5); a scheduled create is refused while the workflow has any unfinished
//! run, in the transaction that would create it.

use am_domain::{Actor, DroppedFires, Fire, InboxKind};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use crate::notice::{catch_up_skipped, fire_skipped};
use crate::{
    Entry, MissedFires, NewInboxItem, Reader, StoreError, WriteCommand, audit, create_item, step_of,
};

/// A new trigger's state (owner answer 1, 2026-12-12).
pub const PAUSED_OWNER: &str = "paused:owner";
/// The state of a trigger whose workflow or cron left the valid config.
pub const PAUSED_INVALID: &str = "paused:invalid-config";
/// A trigger that fires.
pub const ACTIVE: &str = "active";

/// The origin of a run a schedule started.
pub const ORIGIN_SCHEDULED: &str = "scheduled";
/// Story 4.5: the origin of a run a schedule started for a missed fire.
pub const ORIGIN_CATCH_UP: &str = "catch-up";

/// Whether a run of `origin` is a schedule's fire: it starts only when the
/// workflow has no unfinished run (AD-19, DR-239) and never queues on its
/// own start.
pub fn is_scheduler_origin(origin: &str) -> bool {
    origin == ORIGIN_SCHEDULED || origin == ORIGIN_CATCH_UP
}

/// One missed fire and the run it starts (story 4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchUpRun {
    pub run_id: String,
    pub scheduled_for: String,
}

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

fn time(t: &str) -> Result<jiff::Timestamp, StoreError> {
    t.parse()
        .map_err(|_| refused(format!("a schedule's fire names no time (`{t}`)")))
}

/// The `active` schedule of Source `source_id` (a Source has one schedule),
/// and whether its fire of `at` is not behind its next one.
fn active_schedule(
    conn: &rusqlite::Connection,
    source_id: &str,
    at: &str,
) -> Result<Option<(String, bool)>, StoreError> {
    let mut st = conn.prepare(
        "SELECT id, next_fire, state FROM triggers WHERE workflow = ?1 AND event_on IS NULL ORDER BY trigger_index",
    )?;
    let rows: Vec<(String, Option<String>, String)> = st
        .query_map(params![am_domain::source_workflow(source_id)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    let Some((id, next, _)) = rows.into_iter().find(|(_, _, state)| state == ACTIVE) else {
        return Ok(None);
    };
    Ok(Some((id, not_behind(next, at)?)))
}

/// Whether a fire of `at` is not behind the schedule's `next` one.
fn not_behind(next: Option<String>, at: &str) -> Result<bool, StoreError> {
    match next {
        Some(next) => Ok(time(&next)? <= time(at)?),
        None => Ok(false),
    }
}

/// The workflow of the schedule `trigger_id` if it is `active`, and whether
/// its fire of `at` is not behind its next one.
fn active_trigger(
    conn: &rusqlite::Connection,
    trigger_id: &str,
    at: &str,
) -> Result<Option<(String, bool)>, StoreError> {
    let row: Option<(String, Option<String>, String)> = conn
        .query_row(
            "SELECT workflow, next_fire, state FROM triggers WHERE id = ?1 AND workflow IS NOT NULL AND event_on IS NULL",
            params![trigger_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.filter(|(_, _, state)| state == ACTIVE)
        .map(|(workflow, next, _)| Ok((workflow, not_behind(next, at)?)))
        .transpose()
}

/// What a schedule starts, as a person reads it (story 12.26).
pub fn scheduled_words(workflow: &str) -> String {
    match am_domain::source_of_workflow(workflow) {
        Some(source) => format!("Source `{source}`"),
        None => format!("workflow `{workflow}`"),
    }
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
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(catch_up, "once" | "skip" | "all") {
        return Err(refused(format!(
            "a catch-up policy is once, skip or all, not `{catch_up}`"
        )));
    }
    let existing: Option<(String, Option<String>, String)> = tx
        .query_row(
            "SELECT id, event_on, state FROM triggers WHERE workflow = ?1 AND trigger_index = ?2",
            params![workflow, index],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let mut dropped = Vec::new();
    let (id, new) = match existing {
        Some((id, event_on, state)) => {
            tx.execute(
                "UPDATE triggers SET cron = ?2, tz = ?3, catch_up = ?4, next_fire = ?5, event_on = NULL, only_if = NULL, cross_team = 0, max_chain_depth = NULL WHERE id = ?1",
                params![id, cron, tz, catch_up, next_fire],
            )?;
            // Story 4.15: an event trigger that became a schedule starts
            // paused, as a new schedule does.
            if event_on.is_some() && state != PAUSED_OWNER {
                tx.execute(
                    "UPDATE triggers SET state = ?2 WHERE id = ?1",
                    params![id, PAUSED_OWNER],
                )?;
            }
            // Its runs queued by events start nothing now (Q7).
            if event_on.is_some() {
                dropped = drop_queued(tx, &id, now)?;
            }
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
    let mut entries = vec![(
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
    )];
    entries.extend(dropped);
    Ok(entries)
}

/// The one write that makes a trigger `active` (a person's resume of a
/// schedule, with its next fire, or of an event trigger, with none).
fn set_active(
    tx: &Transaction,
    trigger_id: &str,
    next_fire: Option<&str>,
) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE triggers SET state = ?2, next_fire = ?3 WHERE id = ?1",
        params![trigger_id, ACTIVE, next_fire],
    )?;
    Ok(())
}

/// [`crate::WriteCommand::ResumeEventTrigger`]: a person's resume of an
/// event trigger (AD-8, AD-15): `active`. One from another team's source
/// is privilege-widening (AD-15, AD-44): resumed only `confirmed` (the
/// app's confirm token). Refused for anyone but a person, for a schedule
/// and for an active trigger.
pub(crate) fn resume_event(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    confirmed: bool,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person resumes a trigger (AD-8, AD-15); {} cannot",
            actor.describe()
        )));
    }
    let row: Option<(Option<String>, i64, String)> = tx
        .query_row(
            "SELECT event_on, cross_team, state FROM triggers WHERE id = ?1",
            params![trigger_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((on, cross, state)) = row else {
        return Err(refused(format!("there is no trigger {trigger_id}")));
    };
    let Some(on) = on else {
        return Err(refused(format!(
            "{trigger_id} is a schedule; resume it as a schedule"
        )));
    };
    if state == ACTIVE {
        return Err(refused(format!(
            "the trigger {trigger_id} is active already"
        )));
    }
    if cross != 0 && !confirmed {
        return Err(refused(format!(
            "the trigger {trigger_id} starts a run from another department's event (`{on}`), which widens what it may start (AD-15, AD-44): resume it in the app, which asks you to confirm with a one-time token"
        )));
    }
    set_active(tx, trigger_id, None)?;
    Ok((
        "trigger.resumed".into(),
        trigger_id.to_string(),
        Some(json!({"confirmed": confirmed, "cross_team": cross != 0, "on": on, "was": state})),
    ))
}

/// [`crate::WriteCommand::PauseTrigger`]: `paused:<reason>`, by the app.
pub(crate) fn pause(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    reason: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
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
    let mut entries = vec![(
        "trigger.paused".into(),
        trigger_id.to_string(),
        Some(json!({"reason": reason})),
    )];
    entries.extend(drop_queued(tx, trigger_id, now)?);
    Ok(entries)
}

/// [`crate::WriteCommand::RemoveTrigger`]: the row and its fires go.
pub(crate) fn remove(
    tx: &Transaction,
    trigger_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    known(tx, trigger_id)?;
    let mut entries = drop_queued(tx, trigger_id, now)?;
    tx.execute(
        "DELETE FROM fires WHERE trigger_id = ?1",
        params![trigger_id],
    )?;
    tx.execute("DELETE FROM triggers WHERE id = ?1", params![trigger_id])?;
    entries.push(("trigger.removed".into(), trigger_id.to_string(), None));
    Ok(entries)
}

/// The queued runs [`drop_queued`] cancels: `trigger_id`'s catch-up runs
/// and (story 4.15, Q7) an event trigger's.
pub(crate) fn queued_of(
    conn: &rusqlite::Connection,
    trigger_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut st = conn.prepare(
        "SELECT r.id FROM fires f JOIN runs r ON r.id = f.run_id
         WHERE f.trigger_id = ?1 AND r.status = 'queued' AND r.origin = ?2
         ORDER BY f.id",
    )?;
    let mut queued: Vec<String> = st
        .query_map(params![trigger_id, ORIGIN_CATCH_UP], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    queued.extend(crate::chains::queued_runs_of(conn, trigger_id)?);
    Ok(queued)
}

/// Story 4.5: a paused trigger never catches up, so the catch-up runs of
/// `trigger_id` still waiting in the queue are cancelled (never started,
/// nothing spent). Every pause and the removal of a schedule call it.
pub(crate) fn drop_queued(
    tx: &Transaction,
    trigger_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    cancel_queued(tx, trigger_id, "schedule_paused", now)
}

/// [`drop_queued`], for the `reason` its entries name.
pub(crate) fn cancel_queued(
    tx: &Transaction,
    trigger_id: &str,
    reason: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    for run_id in queued_of(tx, trigger_id)? {
        tx.execute(
            "UPDATE runs SET status = 'cancelled', updated_at = ?2, finished_at = ?2 WHERE id = ?1 AND status = 'queued'",
            params![run_id, now],
        )?;
        entries.push((
            "run.finished".into(),
            run_id,
            Some(json!({"reason": reason, "status": "cancelled", "trigger": trigger_id})),
        ));
    }
    Ok(entries)
}

/// The fire of `trigger_id` due at `scheduled_for`, and its next one.
pub(crate) fn record_fire(
    tx: &Transaction,
    trigger_id: &str,
    scheduled_for: &str,
    kind: &str,
    next_fire: &str,
    now: &str,
) -> Result<(), StoreError> {
    known(tx, trigger_id)?;
    tx.execute(
        "INSERT INTO fires (trigger_id, scheduled_for, fired_at, kind) VALUES (?1, ?2, ?3, ?4)",
        params![trigger_id, scheduled_for, now, kind],
    )?;
    tx.execute(
        "UPDATE triggers SET last_fired = ?2, next_fire = ?3 WHERE id = ?1",
        params![trigger_id, scheduled_for, next_fire],
    )?;
    Ok(())
}

/// Story 12.29 (DR-578): `fire` of Source `source_id`'s schedule, recorded
/// in the transaction that starts its load `run_id`, so that a fire starts
/// at most one load however the app ends. Refused unless the schedule is
/// `active`; else as [`take`].
pub(crate) fn take_fire(
    tx: &Transaction,
    actor: &Actor,
    source_id: &str,
    run_id: &str,
    fire: &Fire,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !fire.later.is_empty() {
        return Err(refused(format!(
            "Source {source_id} starts one load for all the fires it missed"
        )));
    }
    let Some((trigger_id, due)) = active_schedule(tx, source_id, &fire.scheduled_for)? else {
        return Err(refused(format!(
            "the schedule of Source {source_id} is not active, so it starts no load"
        )));
    };
    // Nothing is queued behind a load, so there is nothing to hold.
    take(tx, actor, &trigger_id, due, run_id, fire, false, now)
}

/// Story 12.36 (DR-595), [`crate::WriteCommand::StartForFire`]: `fire` of the
/// schedule `trigger_id`, recorded in the transaction in which `start` created
/// its workflow's run, so that a fire starts at most one run however the app
/// ends. Refused, the run with it, unless the scheduler asks, the schedule is
/// that workflow's and `active`, and the run is one of its fires; else as
/// [`take`]. `unsaved`: as for [`record_catch_up`].
pub(crate) fn take_run_fire(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    start: &WriteCommand,
    fire: &Fire,
    unsaved: bool,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { component } if component == "scheduler") {
        return Err(refused(format!(
            "only the scheduler starts a schedule's run; {} cannot",
            actor.describe()
        )));
    }
    let Some((run_id, workflow, origin)) = created_run(start) else {
        return Err(refused("only a run's start takes a schedule's fire".into()));
    };
    let expected = if fire.missed.is_some() {
        ORIGIN_CATCH_UP
    } else {
        ORIGIN_SCHEDULED
    };
    if origin != expected {
        return Err(refused(format!(
            "a run of origin `{origin}` is not what this fire starts (`{expected}`)"
        )));
    }
    let Some((scheduled, due)) = active_trigger(tx, trigger_id, &fire.scheduled_for)? else {
        return Err(refused(format!(
            "the schedule {trigger_id} is not active, so it starts no run"
        )));
    };
    if scheduled != workflow {
        return Err(refused(format!(
            "the schedule {trigger_id} starts `{scheduled}`, not `{workflow}`"
        )));
    }
    take(tx, actor, trigger_id, due, run_id, fire, unsaved, now)
}

/// The run `start` creates: its id, workflow and origin.
fn created_run(start: &WriteCommand) -> Option<(&str, &str, &str)> {
    match start {
        WriteCommand::CreateRun {
            run_id,
            workflow,
            origin,
            ..
        } => Some((run_id, workflow, origin)),
        WriteCommand::StartEstimated { start, .. } => created_run(start),
        _ => None,
    }
}

/// Records `fire` of the active schedule `trigger_id`, which started
/// `run_id`, and queues the runs of its `later` ones. Refused unless the
/// schedule is not past it (`due`) and none of them was recorded before (a
/// fire comes round again when the clock is set back). That its time has
/// come is the loop's to know, on its own clock.
#[allow(clippy::too_many_arguments)]
fn take(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    due: bool,
    run_id: &str,
    fire: &Fire,
    unsaved: bool,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let at = &fire.scheduled_for;
    let last = fire.later.last().unwrap_or(at);
    if time(&fire.next_fire)? <= time(last)? {
        return Err(refused(format!(
            "the fire after the one of {last} cannot be at {}",
            fire.next_fire
        )));
    }
    let mut taken = !due;
    for at in std::iter::once(at).chain(&fire.later) {
        taken |= tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM fires WHERE trigger_id = ?1 AND scheduled_for = ?2)",
            params![trigger_id, at],
            |r| r.get::<_, bool>(0),
        )?;
    }
    if taken {
        return Err(refused(format!(
            "the fire of {at} of the schedule {trigger_id} is not due any more, so it starts nothing"
        )));
    }
    if let Some(missed) = &fire.missed {
        let first = CatchUpRun {
            run_id: run_id.to_string(),
            scheduled_for: at.clone(),
        };
        let queued: Vec<CatchUpRun> = fire
            .later
            .iter()
            .map(|at| CatchUpRun {
                run_id: crate::new_id(),
                scheduled_for: at.clone(),
            })
            .collect();
        return record_catch_up(
            tx,
            actor,
            trigger_id,
            &first,
            &queued,
            &fire.dropped,
            missed,
            &fire.next_fire,
            unsaved,
            now,
        );
    }
    if !fire.later.is_empty() {
        return Err(refused("a fire on time has no missed ones".into()));
    }
    record_fire(tx, trigger_id, at, "on_time", &fire.next_fire, now)?;
    Ok(vec![(
        "trigger.fired".into(),
        trigger_id.to_string(),
        Some(json!({"kind": "on_time", "next_fire": fire.next_fire, "scheduled_for": at})),
    )])
}

/// [`crate::WriteCommand::RecordCatchUp`] (story 4.5; AD-18, AD-19): the
/// fire whose run `first` the loop started, then (catch-up `all`) each
/// further missed fire's run queued behind it, in order, in one
/// transaction; `dropped` are the older fires over the limit, logged once.
/// Nothing is queued when the schedule is no longer active or Stop
/// everything holds (the first run's own budget pause, a person's stop),
/// saved or not (`unsaved`: one that could not be saved holds, story 12.39).
/// Only the app.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_catch_up(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    first: &CatchUpRun,
    queued: &[CatchUpRun],
    dropped: &Option<DroppedFires>,
    missed: &MissedFires,
    next_fire: &str,
    unsaved: bool,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app records a catch-up; {} cannot",
            actor.describe()
        )));
    }
    let (workflow, state) = workflow_of(tx, trigger_id)?;
    let goes_on = state == ACTIVE && !(crate::stop_flag::holds(tx)? || unsaved);
    let mut entries = Vec::new();
    if let Some(d) = dropped {
        entries.push(skipped_older(trigger_id, d, next_fire));
    }
    let mut last = first.scheduled_for.as_str();
    for (i, run) in std::iter::once(first).chain(queued).enumerate() {
        if i > 0 && !goes_on {
            entries.push((
                "trigger.skipped".into(),
                trigger_id.to_string(),
                Some(json!({
                    "blocking_run": null,
                    "next_fire": next_fire,
                    "reason": "not_active",
                    "scheduled_for": run.scheduled_for,
                })),
            ));
            continue;
        }
        if i > 0 {
            entries.push(crate::tries::queue_run(
                tx,
                &run.run_id,
                &workflow,
                ORIGIN_CATCH_UP,
                now,
            )?);
        }
        tx.execute(
            "INSERT INTO fires (trigger_id, scheduled_for, fired_at, kind, run_id) VALUES (?1, ?2, ?3, 'catch_up', ?4)",
            params![trigger_id, run.scheduled_for, now, run.run_id],
        )?;
        entries.push((
            "trigger.fired".into(),
            trigger_id.to_string(),
            Some(json!({
                "kind": "catch_up",
                "next_fire": next_fire,
                "run_id": run.run_id,
                "scheduled_for": run.scheduled_for,
            })),
        ));
        last = run.scheduled_for.as_str();
    }
    tx.execute(
        "UPDATE triggers SET last_fired = ?2, next_fire = ?3 WHERE id = ?1",
        params![trigger_id, last, next_fire],
    )?;
    let ran = if goes_on { 1 + queued.len() } else { 1 };
    let (newest, why) = if !goes_on && !queued.is_empty() {
        (
            false,
            "The schedule was paused after its first catch-up run started, so the others were not queued.".to_string(),
        )
    } else if dropped.is_some() {
        (
            true,
            format!(
                "Catch-up `all` runs at most the newest {ran} missed fires: the first started and the others are queued behind it."
            ),
        )
    } else if am_domain::source_of_workflow(&workflow).is_some() {
        (
            true,
            "A Source starts at most one load for all the fires it missed.".to_string(),
        )
    } else {
        (
            true,
            "Catch-up `once` runs only the latest missed fire.".to_string(),
        )
    };
    entries.extend(catch_up_skipped(
        tx,
        &workflow,
        missed,
        u32::try_from(ran).unwrap_or(u32::MAX),
        newest,
        &why,
        None,
        now,
    )?);
    Ok(entries)
}

/// The workflow and state of the schedule `trigger_id`.
fn workflow_of(tx: &Transaction, trigger_id: &str) -> Result<(String, String), StoreError> {
    let row: Option<(Option<String>, String)> = tx
        .query_row(
            "SELECT workflow, state FROM triggers WHERE id = ?1",
            params![trigger_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        Some((Some(workflow), state)) => Ok((workflow, state)),
        _ => Err(refused(format!("there is no trigger {trigger_id}"))),
    }
}

/// [`crate::WriteCommand::SkipCatchUp`] (story 4.5; owner, 2026-12-13): no
/// missed fire runs. Each of `fires` is skipped with `reason` (and, over
/// the limit, `dropped` once), the next fire moves on and a notice says
/// so, in one transaction. Only the app.
#[allow(clippy::too_many_arguments)]
pub(crate) fn skip_catch_up(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    fires: &[String],
    dropped: &Option<DroppedFires>,
    missed: &MissedFires,
    reason: &str,
    blocking_run: &Option<String>,
    error: &Option<String>,
    next_fire: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app skips a catch-up; {} cannot",
            actor.describe()
        )));
    }
    let (workflow, _) = workflow_of(tx, trigger_id)?;
    let source = am_domain::source_of_workflow(&workflow).is_some();
    let why = match (reason, blocking_run) {
        ("catch_up_skip", _) => "The schedule's catch-up is `skip`.".to_string(),
        ("unfinished_run", Some(run)) if source => {
            format!("A load of the Source was running already (run {run}), so none was started.")
        }
        ("unfinished_run", Some(run)) => {
            format!("The workflow still had the unfinished run {run}, so nothing was started.")
        }
        ("stopped", _) => "Stop everything holds.".to_string(),
        ("not_started", _) if source => {
            "The load could not be started; the detail says why.".to_string()
        }
        ("not_started", _) => "The run could not be started; the detail says why.".to_string(),
        ("daily_limit", _) => {
            format!("Nothing was started: {}.", crate::notice::DAILY_LIMIT_WORDS)
        }
        ("not_active", _) => "The schedule was paused.".to_string(),
        _ => {
            return Err(refused(format!(
                "`{reason}` is not why a catch-up is skipped"
            )));
        }
    };
    let mut entries = Vec::new();
    if let Some(d) = dropped {
        entries.push(skipped_older(trigger_id, d, next_fire));
    }
    for at in fires {
        entries.push((
            "trigger.skipped".into(),
            trigger_id.to_string(),
            Some(json!({
                "blocking_run": blocking_run,
                "next_fire": next_fire,
                "reason": reason,
                "scheduled_for": at,
            })),
        ));
    }
    tx.execute(
        "UPDATE triggers SET next_fire = ?2 WHERE id = ?1",
        params![trigger_id, next_fire],
    )?;
    entries.extend(catch_up_skipped(
        tx,
        &workflow,
        missed,
        0,
        false,
        &why,
        error.as_deref(),
        now,
    )?);
    Ok(entries)
}

/// The one `trigger.skipped` of the fires over the catch-up limit.
fn skipped_older(trigger_id: &str, d: &DroppedFires, next_fire: &str) -> Entry {
    (
        "trigger.skipped".into(),
        trigger_id.to_string(),
        Some(json!({
            "blocking_run": null,
            "next_fire": next_fire,
            "reason": "catch_up_limit",
            "scheduled_for": d.first,
            "skipped": d.count,
        })),
    )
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
    // Story 4.15: an event trigger resumes as one (its cross-department
    // confirmation is checked there).
    if crate::chains::is_cross_team_event(tx, trigger_id)?.is_some() {
        return Err(refused(format!(
            "{trigger_id} is an event trigger; resume it as an event trigger"
        )));
    }
    set_active(tx, trigger_id, Some(next_fire))?;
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
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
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
    let mut entries = vec![(
        "trigger.paused".into(),
        trigger_id.to_string(),
        Some(json!({"reason": "owner"})),
    )];
    entries.extend(drop_queued(tx, trigger_id, now)?);
    Ok(entries)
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
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    known(tx, trigger_id)?;
    tx.execute(
        "UPDATE triggers SET next_fire = ?2 WHERE id = ?1",
        params![trigger_id, next_fire],
    )?;
    let mut entries = vec![(
        "trigger.skipped".into(),
        trigger_id.to_string(),
        Some(json!({
            "blocking_run": blocking_run,
            "next_fire": next_fire,
            "reason": reason,
            "scheduled_for": scheduled_for,
        })),
    )];
    let workflow: Option<String> = tx.query_row(
        "SELECT workflow FROM triggers WHERE id = ?1",
        params![trigger_id],
        |r| r.get(0),
    )?;
    if let Some(workflow) = workflow {
        entries.extend(fire_skipped(
            tx,
            &workflow,
            scheduled_for,
            reason,
            blocking_run.as_deref(),
            now,
        )?);
    }
    Ok(entries)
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
/// `run_id` of `workflow`, which its start made earlier in the same
/// transaction; a key already recorded is refused, and the start with it.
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

/// A run a person started in the app's own window (epic org-seats-ui story
/// 7), as the audit log holds it.
const STARTED_FROM_APP: &str = "run.started_from_app";

/// The audit entry of such a start.
pub(crate) fn app_start(run_id: &str, workflow: &str) -> Entry {
    (
        STARTED_FROM_APP.into(),
        run_id.to_string(),
        Some(json!({"workflow": workflow})),
    )
}

/// One such start, for Settings › History.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppStart {
    pub run_id: String,
    pub workflow: String,
    pub actor: Actor,
    pub at: String,
}

impl Reader {
    /// The runs a person started in the app's own window, newest first, read
    /// from the audit log.
    pub fn app_starts(&self) -> Result<Vec<AppStart>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT a.target, r.workflow, a.actor, a.at FROM audit_log a
             JOIN runs r ON r.id = a.target
             WHERE a.action = ?1 ORDER BY a.seq DESC",
        )?;
        let rows = st.query_map(params![STARTED_FROM_APP], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?))
        })?;
        let mut starts = Vec::new();
        for row in rows {
            let (run_id, workflow, actor, at) = row?;
            starts.push(AppStart {
                run_id,
                workflow,
                actor: serde_json::from_str(&actor)
                    .map_err(|e| refused(format!("an audit entry's actor is unreadable: {e}")))?,
                at,
            });
        }
        Ok(starts)
    }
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
    /// Whether the schedule of Source `source_id` is `active` and its next
    /// fire is not after the one of `at`.
    pub fn fire_is_due(&self, source_id: &str, at: &str) -> Result<bool, StoreError> {
        Ok(active_schedule(&self.conn, source_id, at)?.is_some_and(|(_, due)| due))
    }

    /// The same for the schedule `trigger_id` (story 12.36).
    pub fn trigger_fire_is_due(&self, trigger_id: &str, at: &str) -> Result<bool, StoreError> {
        Ok(active_trigger(&self.conn, trigger_id, at)?.is_some_and(|(_, due)| due))
    }

    /// Every schedule's row, by workflow, then index.
    pub fn schedules(&self) -> Result<Vec<ScheduleRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, workflow, trigger_index, cron, tz, catch_up, state, next_fire, last_fired FROM triggers WHERE workflow IS NOT NULL AND event_on IS NULL ORDER BY workflow, trigger_index",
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
