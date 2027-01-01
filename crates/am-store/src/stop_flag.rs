//! Stop everything holds across restarts (epic 4 story 4; R6; AD-8, AD-20
//! as amended 2026-12-12, owner verbatim: "a manual start runs only that
//! run and never clears the global stop; releasing Stop everything needs
//! its own explicit command"), migration 0036.
//!
//! - [`set`] is `WriteCommand::SetGlobalStop`: a person's alone. The flag
//!   row is written (kept when it holds already: its first time stays),
//!   every `active` schedule moves to `paused:stop` (audited
//!   `trigger.paused` with reason stop) and the set is audited `stop.set`.
//!   Their queued runs are cancelled, and so is every queued run that a
//!   hand-off made (epic connectors-sources story 46, DR-628), and every
//!   hand-off that made none yet (story 65, DR-648), also one that a run
//!   which began before the stop sends later ([`cancel_sent`]); a run that a
//!   person queued stays.
//! - [`release`] is `WriteCommand::ReleaseGlobalStop`: a person's alone,
//!   refused while nothing holds. Each fire that fell due during the hold
//!   (the engine names them, with their next fire computed from now) is
//!   skipped and logged `trigger.skipped` with reason `stopped`, never
//!   caught up; no schedule is resumed; the flag row goes; audited
//!   `stop.released`.
//! - [`refuse_unless_a_persons`]: while the flag holds, the writer creates,
//!   queues or starts only a person's (`manual`) run; every other origin
//!   (scheduled, catch-up, triggered, hand-off) is refused in words.
//! - [`UnsavedStop`]: the hold after a stop whose flag could not be written.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use am_domain::Actor;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::json;

use crate::{Entry, MissedFires, Reader, StopBy, StoreError, WriteCommand};

/// The state of a schedule Stop everything paused.
pub const PAUSED_STOP: &str = "paused:stop";

/// The origin of a person's run (the one start that runs while the flag
/// holds).
const MANUAL: &str = "manual";

/// The persisted global stop flag, while it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalStop {
    /// When Stop everything was first set (UTC).
    pub set_at: String,
    /// The person who set it, as the actor's JSON.
    pub set_by: String,
    /// The stop request's nonce when it came through `agentic serve`, or
    /// when a load or a test in a terminal took it first (story 12.31).
    pub nonce: Option<String>,
    /// How many schedules the last set paused with reason stop.
    pub paused: u32,
}

/// One fire that fell due during the hold, skipped at the release: the
/// schedule, the fire time missed and its next fire (after the release).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFire {
    pub trigger_id: String,
    pub scheduled_for: String,
    pub next_fire: String,
    /// Story 4.5: every fire the hold made it miss, for the notice.
    pub missed: MissedFires,
}

/// Stories 12.30 and 12.32 (DR-579, DR-586, AD-20): whether this process took
/// a Stop everything (`agentic stop`, or Stop all in the app) whose flag could
/// not be written. The database says nothing of it, so whatever starts work by
/// itself in this process asks here too. Nothing clears it: it holds until the
/// server restarts, whatever is saved or released meanwhile.
///
/// Story 12.39 (DR-611): each opened store has one ([`crate::Store::unsaved_stop`]),
/// and its writer drops events while it holds. Story 12.42 (DR-621): it also
/// says whether the queued runs still wait for the cancel such a stop owes
/// them, which only that writer sets and clears. Story 12.65 (DR-648): so for
/// the hand-offs not delivered yet, and for the interrupted runs whose
/// hand-off is held for an AI review.
#[derive(Debug, Clone, Default)]
pub struct UnsavedStop(Arc<Unsaved>);

#[derive(Debug, Default)]
struct Unsaved {
    holds: AtomicBool,
    owed: Mutex<Owed>,
}

#[derive(Debug, Clone, Default)]
struct Owed {
    /// The person whose stop still owes the queued runs (and the hand-offs
    /// that made none yet) their cancel.
    queued: Option<Actor>,
    /// Story 12.65: the audit log's newest entry at the newest such stop,
    /// kept as long as the hold: a run that began by then is the stop's.
    mark: Option<i64>,
    /// Story 12.65: the interrupted runs held for an AI review whose cancel
    /// failed, each with the person who stops it.
    runs: Vec<(Actor, String)>,
}

/// Story 12.42: what the words about such a stop add while it owes the queued
/// runs their cancel ([`UnsavedStop::can_start`]).
pub const QUEUED_CAN_START: &str = "Runs already in the queue can start after a restart until they are cancelled; the server keeps trying.";

/// Story 12.65: and while it owes an interrupted run its cancel.
pub const INTERRUPTED_CAN_START: &str = "`agentic resume` can still start an interrupted run again, whose hand-off waits for an AI review, until that run is cancelled; the server keeps trying.";

impl UnsavedStop {
    pub fn holds(&self) -> bool {
        self.0.holds.load(Ordering::SeqCst)
    }

    /// Set before the running work is told to stop: a start that did not see
    /// this then sees that.
    pub fn hold(&self) {
        self.0.holds.store(true, Ordering::SeqCst);
    }

    /// Story 12.42: the runs that were queued before the stop are not
    /// cancelled yet, so after a restart they start; or (story 12.65) an
    /// interrupted run that it stops is not.
    pub fn owes_cancel(&self) -> bool {
        let owed = self.owed();
        owed.queued.is_some() || !owed.runs.is_empty()
    }

    /// What can still start while [`Self::owes_cancel`], in words.
    pub fn can_start(&self) -> Option<String> {
        let owed = self.owed();
        let words: Vec<&str> = [
            owed.queued.as_ref().map(|_| QUEUED_CAN_START),
            owed.runs.first().map(|_| INTERRUPTED_CAN_START),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!words.is_empty()).then(|| words.join(" "))
    }

    /// Story 12.65: [`Self::owes_cancel`] for the queued runs and the
    /// hand-offs not delivered yet.
    pub fn owes_queued(&self) -> bool {
        self.owed().queued.is_some()
    }

    fn owed(&self) -> MutexGuard<'_, Owed> {
        self.0.owed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A stop of `by` could not be saved, with `mark` the audit log's newest
    /// entry.
    fn hold_for(&self, by: &Actor, mark: i64) {
        self.hold();
        let mut owed = self.owed();
        owed.queued = Some(by.clone());
        owed.mark = Some(mark);
    }

    /// The queued runs are cancelled, by [`cancel_owed`] or by a stop that
    /// was saved ([`set`]).
    fn cancelled(&self) {
        self.owed().queued = None;
    }

    /// Whether a run that began at the audit entry `began` did so before the
    /// stop that could not be saved. A hold with no mark covers every run.
    fn covers(&self, began: i64) -> bool {
        self.holds() && self.owed().mark.is_none_or(|mark| began <= mark)
    }
}

/// Story 12.65: what a person's command that was `done` leaves to the hold,
/// before the next command, so that no event is committed between a stop and
/// its hold. A stop that failed holds and owes the queued runs their cancel;
/// while it holds, so does the failed cancel of an interrupted run that it
/// stops.
pub(crate) fn after(
    conn: &Connection,
    actor: &Actor,
    cmd: &WriteCommand,
    done: &Result<(), StoreError>,
    unsaved: &UnsavedStop,
) {
    if !matches!(actor, Actor::Human { .. }) {
        return;
    }
    match (cmd, done) {
        (WriteCommand::SetGlobalStop { .. }, Ok(())) => unsaved.cancelled(),
        (WriteCommand::SetGlobalStop { .. }, Err(_)) => {
            // A log that cannot be read covers every run.
            unsaved.hold_for(actor, newest_entry(conn).unwrap_or(i64::MAX));
        }
        (
            WriteCommand::StopRun {
                run_id,
                by: StopBy::Direct,
                ..
            },
            Err(_),
        ) if is_owed(conn, run_id, unsaved).unwrap_or(false) => {
            let mut owed = unsaved.owed();
            if owed.runs.iter().all(|(_, id)| id != run_id) {
                owed.runs.push((actor.clone(), run_id.clone()));
            }
        }
        _ => {}
    }
}

/// Whether the interrupted run `run_id`, held for an AI review, is one that
/// the stop which could not be saved stops (not one started again since).
fn is_owed(conn: &Connection, run_id: &str, unsaved: &UnsavedStop) -> Result<bool, StoreError> {
    Ok(unsaved.covers(began(conn, run_id)?) && crate::stop::held_for_an_ai(conn, run_id)?)
}

/// The audit entry at which `run_id` last began: created, started from the
/// queue or resumed by a person. 0 when the log has none.
pub(crate) fn began(conn: &Connection, run_id: &str) -> Result<i64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT seq FROM audit_log
              WHERE target = ?1 AND action IN ('run.created', 'run.started', 'run.resumed')
              ORDER BY seq DESC LIMIT 1",
            params![run_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// Story 12.65: whether Stop everything was set after `run_id` began, saved
/// or not, and released since or not.
fn began_before_a_stop(
    conn: &Connection,
    run_id: &str,
    unsaved: &UnsavedStop,
) -> Result<bool, StoreError> {
    let began = began(conn, run_id)?;
    Ok(unsaved.covers(began) || stopped_since(conn, began)?)
}

fn stopped_since(conn: &Connection, mark: i64) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM audit_log WHERE seq > ?1 AND action = 'stop.set')",
        params![mark],
        |r| r.get(0),
    )?)
}

fn newest_entry(conn: &Connection) -> Result<i64, StoreError> {
    let newest = "SELECT COALESCE(MAX(seq), 0) FROM audit_log";
    Ok(conn.query_row(newest, [], |r| r.get(0))?)
}

/// Story 12.65 (owner: "a stop cancels a hand-off whose delivery is
/// pending"): in the commit of the step run `step_run_id` that sent a
/// hand-off into another workflow, or approved one: it is cancelled when its
/// run began before a stop. What a run that a person started since sends is
/// left.
pub(crate) fn cancel_sent(
    tx: &Transaction,
    unsaved: &UnsavedStop,
    step_run_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let run_id: String = tx.query_row(
        "SELECT run_id FROM step_runs WHERE id = ?1",
        params![step_run_id],
        |r| r.get(0),
    )?;
    let sent = crate::handoff::undelivered(tx, Some(&run_id))?;
    if sent.is_empty() || !began_before_a_stop(tx, &run_id, unsaved)? {
        return Ok(Vec::new());
    }
    sent.into_iter()
        .map(|(id, _)| crate::handoff::cancel_undelivered(tx, id, &run_id, now))
        .collect()
}

/// Stories 12.39 and 12.42: the cancel a stop that could not be saved still
/// owes, tried again; nothing when none is owed. Only the writer calls it.
/// Story 12.65: each interrupted run's too, in a transaction of its own; one
/// that fails does not keep the others from being tried.
pub(crate) fn cancel_owed(conn: &mut Connection, unsaved: &UnsavedStop) -> Result<(), StoreError> {
    let owed = unsaved.owed().clone();
    let mut first = Ok(());
    if let Some(by) = owed.queued {
        match cancel_queued(conn, &by, owed.mark) {
            Ok(()) => unsaved.cancelled(),
            Err(e) => first = Err(e),
        }
    }
    for (by, run_id) in owed.runs {
        match cancel_run(conn, &by, &run_id, unsaved) {
            Ok(()) => unsaved.owed().runs.retain(|(_, id)| *id != run_id),
            Err(e) => first = first.and(Err(e)),
        }
    }
    first
}

/// The stop of the interrupted run `run_id`, unless nothing is owed it any
/// more.
fn cancel_run(
    conn: &mut Connection,
    by: &Actor,
    run_id: &str,
    unsaved: &UnsavedStop,
) -> Result<(), StoreError> {
    if !is_owed(conn, run_id, unsaved)? {
        return Ok(());
    }
    let stop = WriteCommand::StopRun {
        run_id: run_id.to_string(),
        calls: vec![],
        by: StopBy::Direct,
        nonce: None,
    };
    crate::apply(conn, by, &stop, unsaved)
}

/// Story 12.39: after a person's stop that could not be saved, the queued
/// runs that [`set`] would have cancelled are cancelled, in a transaction of
/// their own. None of them started, so no event comes of it. Story 12.65: not
/// what a run that began after `mark` handed off.
fn cancel_queued(
    conn: &mut Connection,
    actor: &Actor,
    mark: Option<i64>,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let mut entries: Vec<Entry> = Vec::new();
    for id in active(&tx)? {
        entries.extend(crate::schedule::cancel_queued(&tx, &id, "stopped", &now)?);
    }
    entries.extend(crate::handoff::cancel_queued(&tx, mark, &now)?);
    for (action, target, args) in &entries {
        crate::audit::append(&tx, actor, action, target, "ok", args.as_ref(), &now)?;
    }
    tx.commit()?;
    Ok(())
}

/// The triggers a stop pauses.
fn active(tx: &Transaction) -> Result<Vec<String>, StoreError> {
    let mut st = tx.prepare("SELECT id FROM triggers WHERE state = 'active' ORDER BY rowid")?;
    let ids = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

fn person_only(actor: &Actor, what: &str) -> Result<(), StoreError> {
    if matches!(actor, Actor::Human { .. }) {
        return Ok(());
    }
    Err(refused(format!(
        "only a person {what} Stop everything (AD-20); {} cannot",
        actor.describe()
    )))
}

/// Whether the flag holds, in the writer's transaction.
pub(crate) fn holds(tx: &Transaction) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM global_stop WHERE id = 1)",
        [],
        |r| r.get(0),
    )?)
}

/// While the flag holds, only a person's run (`manual`) is created, queued
/// or started; `origin` names the run's.
pub(crate) fn refuse_unless_a_persons(tx: &Transaction, origin: &str) -> Result<(), StoreError> {
    if origin == MANUAL || !holds(tx)? {
        return Ok(());
    }
    Err(refused(format!(
        "Stop everything holds (`agentic stop`), so a run of origin `{origin}` does not start: while it holds only a person's own start runs, until `agentic stop --release`"
    )))
}

/// The queued run `run_id`'s origin, for [`refuse_unless_a_persons`].
pub(crate) fn origin_of(tx: &Transaction, run_id: &str) -> Result<String, StoreError> {
    Ok(tx
        .query_row(
            "SELECT origin FROM runs WHERE id = ?1",
            params![run_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default())
}

/// [`crate::WriteCommand::SetGlobalStop`].
pub(crate) fn set(
    tx: &Transaction,
    actor: &Actor,
    nonce: &Option<String>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    person_only(actor, "sets")?;
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let already = holds(tx)?;
    let active = active(tx)?;
    let mut entries: Vec<Entry> = Vec::new();
    for id in &active {
        tx.execute(
            "UPDATE triggers SET state = ?2 WHERE id = ?1 AND state = 'active'",
            params![id, PAUSED_STOP],
        )?;
        entries.push((
            "trigger.paused".into(),
            id.clone(),
            Some(json!({"reason": "stop"})),
        ));
        // Story 4.5: a paused schedule never catches up.
        entries.extend(crate::schedule::drop_queued(tx, id, now)?);
    }
    entries.extend(crate::handoff::cancel_queued(tx, None, now)?);
    let paused = i64::try_from(active.len()).unwrap_or(i64::MAX);
    tx.execute(
        "INSERT INTO global_stop (id, set_at, set_by, nonce, paused) VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET set_by = excluded.set_by, nonce = excluded.nonce, paused = excluded.paused",
        params![now, by, nonce, paused],
    )?;
    entries.push((
        "stop.set".into(),
        "global".into(),
        Some(json!({
            "already_set": already,
            "nonce": nonce,
            "paused_schedules": paused,
        })),
    ));
    Ok(entries)
}

/// [`crate::WriteCommand::ReleaseGlobalStop`].
pub(crate) fn release(
    tx: &Transaction,
    actor: &Actor,
    skipped: &[HeldFire],
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    person_only(actor, "releases")?;
    let set_at: Option<String> = tx
        .query_row("SELECT set_at FROM global_stop WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(set_at) = set_at else {
        return Err(refused(
            "Stop everything is not set, so there is nothing to release".into(),
        ));
    };
    let mut entries: Vec<Entry> = Vec::new();
    for f in skipped {
        for (what, t) in [
            ("missed fire", &f.scheduled_for),
            ("next fire", &f.next_fire),
        ] {
            if t.parse::<jiff::Timestamp>().is_err() {
                return Err(refused(format!("the {what} `{t}` is not a UTC time")));
            }
        }
        let n = tx.execute(
            "UPDATE triggers SET next_fire = ?2 WHERE id = ?1 AND state = 'active'",
            params![f.trigger_id, f.next_fire],
        )?;
        if n != 1 {
            return Err(refused(format!(
                "the schedule {} is not an active schedule, so no held fire of it is skipped",
                f.trigger_id
            )));
        }
        let workflow: Option<String> = tx.query_row(
            "SELECT workflow FROM triggers WHERE id = ?1",
            params![f.trigger_id],
            |r| r.get(0),
        )?;
        if let Some(workflow) = workflow {
            entries.extend(crate::notice::catch_up_skipped(
                tx,
                &workflow,
                &f.missed,
                0,
                false,
                "Stop everything held them, and its release does not run them.",
                None,
                now,
            )?);
        }
        entries.push((
            "trigger.skipped".into(),
            f.trigger_id.clone(),
            Some(json!({
                "blocking_run": null,
                "next_fire": f.next_fire,
                "reason": "stopped",
                "scheduled_for": f.scheduled_for,
            })),
        ));
    }
    tx.execute("DELETE FROM global_stop WHERE id = 1", [])?;
    entries.push((
        "stop.released".into(),
        "global".into(),
        Some(json!({
            "set_at": set_at,
            "skipped_fires": skipped.len(),
        })),
    ));
    Ok(entries)
}

impl Reader {
    /// Story 5.6: how many schedules and triggers are in `state`
    /// ([`crate::ACTIVE`]: those a stop pauses; [`PAUSED_STOP`]: those it
    /// paused).
    pub fn triggers_in(&self, state: &str) -> Result<u32, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM triggers WHERE state = ?1",
            params![state],
            |r| r.get(0),
        )?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    /// Story 5.6: how many queued runs a stop would cancel: those of every
    /// active schedule and trigger (`schedule::drop_queued`'s own choice) and
    /// (story 12.46) those that a hand-off made, and (story 12.65) the
    /// hand-offs that made none yet.
    pub fn queued_that_a_stop_cancels(&self) -> Result<u32, StoreError> {
        let mut st = self
            .conn
            .prepare("SELECT id FROM triggers WHERE state = 'active'")?;
        let active: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let mut queued = crate::handoff::queued_count(&self.conn)?;
        for id in active {
            queued += crate::schedule::queued_of(&self.conn, &id)?.len();
        }
        Ok(u32::try_from(queued).unwrap_or(u32::MAX))
    }

    /// Story 12.1: the newest audit entry, for [`Self::stopped_since`].
    pub fn audit_mark(&self) -> Result<i64, StoreError> {
        newest_entry(&self.conn)
    }

    /// Story 12.65: whether a stop, saved or (`unsaved`) not, was made after
    /// `run_id` began, so that the run is that stop's to end.
    pub fn began_before_a_stop(
        &self,
        run_id: &str,
        unsaved: &UnsavedStop,
    ) -> Result<bool, StoreError> {
        began_before_a_stop(&self.conn, run_id, unsaved)
    }

    /// Story 12.1 (AD-20): whether Stop everything was pressed after `mark`,
    /// by any process, and also while it held already.
    pub fn stopped_since(&self, mark: i64) -> Result<bool, StoreError> {
        stopped_since(&self.conn, mark)
    }

    /// The global stop flag, while Stop everything holds.
    pub fn global_stop(&self) -> Result<Option<GlobalStop>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT set_at, set_by, nonce, paused FROM global_stop WHERE id = 1",
                [],
                |r| {
                    Ok(GlobalStop {
                        set_at: r.get(0)?,
                        set_by: r.get(1)?,
                        nonce: r.get(2)?,
                        paused: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(u32::MAX),
                    })
                },
            )
            .optional()?)
    }
}
