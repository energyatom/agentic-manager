//! Event triggers and chain context (epic 4 story 15; AD-9, AD-10, AD-18,
//! AD-19, AD-20, AD-44; migration 0039).
//!
//! - An event trigger is a `triggers` row with `event_on`; a new one, and
//!   one whose `on`, `only_if`, team crossing or depth limit widened,
//!   starts `paused:owner`; only a person resumes one, and one whose
//!   source is another team's only confirmed (the app's confirm token).
//! - Events are decided in the writer, in the transaction that commits
//!   them ([`on_commit`]): a run reaching its end (`workflow_completed`), a
//!   step outside a fan-out reaching its end (`step_completed`) and a
//!   document version becoming current (`document_updated`). For each
//!   matching trigger: not active or Stop everything holds (saved or not,
//!   story 12.39) → dropped, audited; `only_if: succeeded` and another
//!   outcome → nothing; the target already in the source's chain, or one
//!   level past the chain's depth limit → refused, one Failure item on the
//!   source run and one `trigger.refused`; a triggered run of the target
//!   already queued → coalesced; else one run queued with origin `triggered` and its chain
//!   row. The scheduler loop's queued-run phase starts it (AD-19).
//! - A chain row is written for every run a trigger or a hand-off starts
//!   (and lazily for its root); rows are never deleted or rewritten, and
//!   their taint only rises (database triggers), so no chain restarts at
//!   depth 1. A run's chain taint taints each of its step attempts (AD-10).

use am_domain::{Actor, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::{Entry, Reader, StoreError, UnsavedStop, flag, new_id, taint_of};

/// The origin of a run an event trigger started.
pub const ORIGIN_TRIGGERED: &str = "triggered";

/// AD-44's default depth limit, when a trigger row holds none.
const DEFAULT_MAX_DEPTH: i64 = 3;

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

/// One run's place in a chain (AD-44's chain context).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRow {
    pub run_id: String,
    pub chain_id: String,
    /// 1 for the run that started the chain.
    pub depth: i64,
    /// The chain's workflows from the root to this run, in order.
    pub workflows: Vec<String>,
    pub parent_run: Option<String>,
    /// Whether anything upstream of this run read untrusted content.
    pub taint: Taint,
    /// The depth limit of a chain a trigger started (`None`: a chain of
    /// hand-offs only, bounded by its cycle refusal).
    pub max_depth: Option<i64>,
}

fn chain_row(r: &rusqlite::Row) -> rusqlite::Result<ChainRow> {
    let workflows: String = r.get(3)?;
    Ok(ChainRow {
        run_id: r.get(0)?,
        chain_id: r.get(1)?,
        depth: r.get(2)?,
        workflows: serde_json::from_str(&workflows).unwrap_or_default(),
        parent_run: r.get(4)?,
        taint: taint_of(r.get(5)?),
        max_depth: r.get(6)?,
    })
}

const CHAIN_COLUMNS: &str = "run_id, chain_id, depth, workflows, parent_run, taint, max_depth";

/// The chain row of `run_id`, if it has one, with every chain merged into
/// it by a coalesced event (their workflows added, the deepest depth, the
/// highest taint, the lowest depth limit).
pub(crate) fn of(conn: &Connection, run_id: &str) -> Result<Option<ChainRow>, StoreError> {
    of_within(conn, run_id, 0)
}

/// The most merge levels read (a merge's source ran before its target was
/// started, so merges make no cycle; this bounds a corrupt file).
const MERGE_LEVELS: u32 = 16;

fn of_within(conn: &Connection, run_id: &str, level: u32) -> Result<Option<ChainRow>, StoreError> {
    let Some(mut row) = conn
        .query_row(
            &format!("SELECT {CHAIN_COLUMNS} FROM trigger_chains WHERE run_id = ?1"),
            params![run_id],
            chain_row,
        )
        .optional()?
    else {
        return Ok(None);
    };
    if level >= MERGE_LEVELS {
        return Ok(Some(row));
    }
    let mut stmt = conn.prepare(
        "SELECT source_run FROM trigger_chain_merges WHERE run_id = ?1 ORDER BY created_at, rowid",
    )?;
    let sources: Vec<String> = stmt
        .query_map(params![run_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for source in sources {
        let Some(merged) = of_within(conn, &source, level + 1)? else {
            continue;
        };
        let own = row.workflows.pop();
        for w in merged.workflows {
            if !row.workflows.contains(&w) && own.as_ref() != Some(&w) {
                row.workflows.push(w);
            }
        }
        row.workflows.extend(own);
        row.depth = row.depth.max(merged.depth + 1);
        row.taint = row.taint.raise(merged.taint);
        row.max_depth = match (row.max_depth, merged.max_depth) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    Ok(Some(row))
}

/// The chain taint of `run_id` (clean when it is in no chain).
pub(crate) fn taint(conn: &Connection, run_id: &str) -> Result<Taint, StoreError> {
    Ok(of(conn, run_id)?.map_or(Taint::Clean, |c| c.taint))
}

/// The chain row of `run_id`, written as a chain's root (depth 1, a new
/// chain id) when it has none yet.
fn root_of(tx: &Transaction, run_id: &str, now: &str) -> Result<ChainRow, StoreError> {
    if let Some(row) = of(tx, run_id)? {
        return Ok(row);
    }
    let workflow: String = tx.query_row(
        "SELECT workflow FROM runs WHERE id = ?1",
        params![run_id],
        |r| r.get(0),
    )?;
    let row = ChainRow {
        run_id: run_id.to_string(),
        chain_id: new_id(),
        depth: 1,
        workflows: vec![workflow],
        parent_run: None,
        taint: Taint::Clean,
        max_depth: None,
    };
    insert(tx, &row, now)?;
    Ok(row)
}

fn insert(tx: &Transaction, row: &ChainRow, now: &str) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO trigger_chains (run_id, chain_id, depth, workflows, parent_run, taint, max_depth, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.run_id,
            row.chain_id,
            row.depth,
            serde_json::to_string(&row.workflows).unwrap_or_else(|_| "[]".into()),
            row.parent_run,
            flag(row.taint),
            row.max_depth,
            now
        ],
    )?;
    Ok(())
}

/// The chain row of a run `child_run` of `child_workflow` that `parent`
/// started: one level deeper, the parent's workflows and this one, the
/// higher of the parent's taint and `taint`, the parent's depth limit (or
/// `max_depth` when the parent has none).
fn join(
    tx: &Transaction,
    parent: &ChainRow,
    child_run: &str,
    child_workflow: &str,
    taint: Taint,
    max_depth: Option<i64>,
    now: &str,
) -> Result<ChainRow, StoreError> {
    let mut workflows = parent.workflows.clone();
    workflows.push(child_workflow.to_string());
    let row = ChainRow {
        run_id: child_run.to_string(),
        chain_id: parent.chain_id.clone(),
        depth: parent.depth + 1,
        workflows,
        parent_run: Some(parent.run_id.clone()),
        taint: parent.taint.raise(taint),
        max_depth: parent.max_depth.or(max_depth),
    };
    insert(tx, &row, now)?;
    Ok(row)
}

/// Why a run of `to_workflow` started from `source` would break AD-44: the
/// workflow is already in the chain, or one more level passes `max`.
fn loop_refusal(source: &ChainRow, to_workflow: &str, max: Option<i64>) -> Option<&'static str> {
    if source.workflows.iter().any(|w| w == to_workflow) {
        Some("cycle")
    } else if max.is_some_and(|m| source.depth + 1 > m) {
        Some("depth")
    } else {
        None
    }
}

/// The chain's workflows as people read them, with the next hop.
fn chain_words(source: &ChainRow, next: &str) -> String {
    let mut w: Vec<String> = source.workflows.iter().map(|x| format!("`{x}`")).collect();
    w.push(format!("`{next}`"));
    w.join(" → ")
}

/// Story 3.15's hand-off into a workflow (AD-41, AD-44): the check of the
/// sending run's chain before the receiving run is queued. `Err(words)`
/// when the hop is refused (the workflow already in the chain, or past the
/// depth limit of a chain a trigger started).
pub(crate) fn handoff_check(
    tx: &Transaction,
    from_run: &str,
    to_workflow: &str,
    now: &str,
) -> Result<Result<(), (String, &'static str)>, StoreError> {
    let source = root_of(tx, from_run, now)?;
    Ok(match loop_refusal(&source, to_workflow, source.max_depth) {
        None => Ok(()),
        Some(why) => Err((refusal_words(&source, to_workflow, why), why)),
    })
}

/// The hand-off's receiving run joins the sending run's chain.
pub(crate) fn handoff_join(
    tx: &Transaction,
    from_run: &str,
    run_id: &str,
    to_workflow: &str,
    taint: Taint,
    now: &str,
) -> Result<(), StoreError> {
    let source = root_of(tx, from_run, now)?;
    join(tx, &source, run_id, to_workflow, taint, None, now)?;
    Ok(())
}

fn refusal_words(source: &ChainRow, next: &str, why: &str) -> String {
    let chain = chain_words(source, next);
    match why {
        "cycle" => format!(
            "`{next}` is already in this chain ({chain}), so starting it again would make a loop (AD-44). Chain {}.",
            source.chain_id
        ),
        _ => format!(
            "the chain ({chain}) would be {} runs deep, past its limit of {} (`max_chain_depth`, AD-44). Chain {}.",
            source.depth + 1,
            source.max_depth.unwrap_or(DEFAULT_MAX_DEPTH),
            source.chain_id
        ),
    }
}

// ------------------------------------------------------------ sync and resume

/// [`crate::WriteCommand::SyncEventTrigger`]: the event trigger at
/// (`workflow`, `index`) takes its `on`, `only_if`, team crossing and depth
/// limit; a new one is inserted `paused:owner`. A change that could start
/// more (another `on` or `only_if`, a source now in another team, a higher
/// depth limit) or a schedule row becoming an event one pauses it again
/// (`paused:owner`) and cancels its queued triggered runs. Only the app.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_event(
    tx: &Transaction,
    actor: &Actor,
    trigger_id: &str,
    workflow: &str,
    index: u32,
    on: &str,
    only_if: &str,
    cross_team: bool,
    max_chain_depth: u8,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app syncs a trigger from its config; {} cannot",
            actor.describe()
        )));
    }
    if !matches!(only_if, "succeeded" | "any") {
        return Err(refused(format!(
            "`only_if` is succeeded or any, not `{only_if}`"
        )));
    }
    if !(1..=5).contains(&max_chain_depth) {
        return Err(refused(format!(
            "`max_chain_depth` is 1 to 5, not {max_chain_depth}"
        )));
    }
    let Some((kind, subject)) = on.split_once(':') else {
        return Err(refused(format!("`{on}` is no event")));
    };
    if !matches!(
        kind,
        "document_updated" | "step_completed" | "workflow_completed"
    ) || subject.is_empty()
    {
        return Err(refused(format!("`{on}` is no event")));
    }
    type Existing = (
        String,
        Option<String>,
        Option<String>,
        i64,
        Option<i64>,
        String,
    );
    let existing: Option<Existing> = tx
        .query_row(
            "SELECT id, event_on, only_if, cross_team, max_chain_depth, state FROM triggers WHERE workflow = ?1 AND trigger_index = ?2",
            params![workflow, index],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?;
    let depth = i64::from(max_chain_depth);
    let mut entries = Vec::new();
    let (id, new) = match existing {
        Some((id, old_on, old_only_if, old_cross, old_depth, state)) => {
            let widened = old_on.as_deref() != Some(on)
                || old_only_if.as_deref() != Some(only_if)
                || (cross_team && old_cross == 0)
                || old_depth.is_none_or(|d| depth > d);
            tx.execute(
                "UPDATE triggers SET cron = '', tz = '', catch_up = 'once', next_fire = NULL, event_on = ?2, only_if = ?3, cross_team = ?4, max_chain_depth = ?5 WHERE id = ?1",
                params![id, on, only_if, i64::from(cross_team), depth],
            )?;
            if widened && state != crate::schedule::PAUSED_OWNER {
                tx.execute(
                    "UPDATE triggers SET state = ?2 WHERE id = ?1",
                    params![id, crate::schedule::PAUSED_OWNER],
                )?;
                entries.push((
                    "trigger.paused".into(),
                    id.clone(),
                    Some(json!({"reason": "changed", "was": state})),
                ));
                entries.extend(crate::schedule::drop_queued(tx, &id, now)?);
            }
            (id, false)
        }
        None => {
            tx.execute(
                "INSERT INTO triggers (id, cron, tz, catch_up, state, next_fire, last_fired, workflow, trigger_index, event_on, only_if, cross_team, max_chain_depth) VALUES (?1, '', '', 'once', ?2, NULL, NULL, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    trigger_id,
                    crate::schedule::PAUSED_OWNER,
                    workflow,
                    index,
                    on,
                    only_if,
                    i64::from(cross_team),
                    depth
                ],
            )?;
            (trigger_id.to_string(), true)
        }
    };
    entries.insert(
        0,
        (
            "trigger.synced".into(),
            id,
            Some(json!({
                "cross_team": cross_team,
                "index": index,
                "max_chain_depth": max_chain_depth,
                "new": new,
                "on": on,
                "only_if": only_if,
                "workflow": workflow,
            })),
        ),
    );
    Ok(entries)
}

/// Whether `trigger_id` is an event trigger from another team's source
/// (the plain schedule resume refuses it).
pub(crate) fn is_cross_team_event(
    tx: &Transaction,
    trigger_id: &str,
) -> Result<Option<bool>, StoreError> {
    let row: Option<(Option<String>, i64)> = tx
        .query_row(
            "SELECT event_on, cross_team FROM triggers WHERE id = ?1",
            params![trigger_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.and_then(|(on, cross)| on.map(|_| cross != 0)))
}

// ------------------------------------------------------------ events

/// One event a commit made.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Event {
    kind: &'static str,
    subject: String,
    run_id: String,
    outcome: String,
    taint: Taint,
}

impl Event {
    fn on(&self) -> String {
        format!("{}:{}", self.kind, self.subject)
    }
}

fn terminal(status: &str) -> bool {
    matches!(status, "succeeded" | "failed" | "cancelled")
}

fn run_taint(tx: &Transaction, run_id: &str) -> Result<Taint, StoreError> {
    let steps: i64 = tx.query_row(
        "SELECT COALESCE(MAX(taint), 0) FROM step_runs WHERE run_id = ?1",
        params![run_id],
        |r| r.get(0),
    )?;
    Ok(taint_of(steps).raise(taint(tx, run_id)?))
}

/// The events of the audit entries one command committed.
fn events_of(tx: &Transaction, entries: &[Entry]) -> Result<Vec<Event>, StoreError> {
    let mut out: Vec<Event> = Vec::new();
    for (action, target, args) in entries {
        let arg = |k: &str| args.as_ref().and_then(|a| a.get(k)).cloned();
        let s = |v: Option<Value>| v.and_then(|v| v.as_str().map(String::from));
        let event = match action.as_str() {
            "run.finished" | "run.cancelled" => {
                let row: Option<(String, String)> = tx
                    .query_row(
                        "SELECT workflow, status FROM runs WHERE id = ?1",
                        params![target],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let started: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM step_runs WHERE run_id = ?1 AND started_at IS NOT NULL)",
                    params![target],
                    |r| r.get(0),
                )?;
                match row {
                    Some((workflow, status)) if terminal(&status) && started => Some(Event {
                        kind: "workflow_completed",
                        subject: workflow,
                        run_id: target.clone(),
                        outcome: status,
                        taint: run_taint(tx, target)?,
                    }),
                    _ => None,
                }
            }
            a if a == "step.finished" || a.ends_with("+step.finished") => {
                let id = s(arg("step_run_id")).unwrap_or_else(|| target.clone());
                type Step = (String, String, String, String, i64, String);
                let row: Option<Step> = tx
                    .query_row(
                        "SELECT s.run_id, s.step_key, COALESCE(s.branch_key, ''), s.status, s.taint, r.workflow FROM step_runs s JOIN runs r ON r.id = s.run_id WHERE s.id = ?1",
                        params![id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                    )
                    .optional()?;
                match row {
                    Some((run, key, branch, status, t, workflow))
                        if branch.is_empty() && terminal(&status) =>
                    {
                        Some(Event {
                            kind: "step_completed",
                            subject: format!("{workflow}/{key}"),
                            taint: taint_of(t).raise(taint(tx, &run)?),
                            run_id: run,
                            outcome: status,
                        })
                    }
                    _ => None,
                }
            }
            "document.versioned" if s(arg("review")).as_deref() != Some("awaiting_review") => {
                match (s(arg("document_id")), s(arg("run_id"))) {
                    (Some(document), Some(run)) => {
                        let t = arg("taint").and_then(|v| v.as_i64()).unwrap_or(1);
                        Some(Event {
                            kind: "document_updated",
                            subject: document,
                            taint: taint_of(t).raise(taint(tx, &run)?),
                            run_id: run,
                            outcome: "succeeded".into(),
                        })
                    }
                    _ => None,
                }
            }
            "document.reviewed" if s(arg("review")).as_deref() == Some("approved") => {
                let document = target
                    .strip_prefix("document:")
                    .unwrap_or(target)
                    .to_string();
                let step = s(arg("step_run_id")).unwrap_or_default();
                let row: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT run_id, taint FROM document_versions WHERE step_run_id = ?1 AND document_id = ?2 ORDER BY version DESC LIMIT 1",
                        params![step, document],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                match row {
                    Some((run, t)) => Some(Event {
                        kind: "document_updated",
                        subject: document,
                        taint: taint_of(t).raise(taint(tx, &run)?),
                        run_id: run,
                        outcome: "succeeded".into(),
                    }),
                    None => None,
                }
            }
            _ => None,
        };
        if let Some(e) = event
            && !out.contains(&e)
        {
            out.push(e);
        }
    }
    Ok(out)
}

/// The writer's hook (AD-44): every event the command's own entries made
/// is decided here, in its transaction; the entries it adds.
pub(crate) fn on_commit(
    tx: &Transaction,
    entries: &[Entry],
    unsaved: &UnsavedStop,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut out = Vec::new();
    for event in events_of(tx, entries)? {
        out.extend(fire(tx, &event, unsaved, now)?);
    }
    Ok(out)
}

struct Listener {
    id: String,
    workflow: String,
    state: String,
    only_if: String,
    max_depth: i64,
}

fn fire(
    tx: &Transaction,
    event: &Event,
    unsaved: &UnsavedStop,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let on = event.on();
    let listeners: Vec<Listener> = {
        let mut st = tx.prepare(
            "SELECT id, workflow, state, COALESCE(only_if, 'succeeded'), COALESCE(max_chain_depth, ?2) FROM triggers WHERE event_on = ?1 AND workflow IS NOT NULL ORDER BY workflow, trigger_index",
        )?;
        st.query_map(params![on, DEFAULT_MAX_DEPTH], |r| {
            Ok(Listener {
                id: r.get(0)?,
                workflow: r.get(1)?,
                state: r.get(2)?,
                only_if: r.get(3)?,
                max_depth: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?
    };
    if listeners.is_empty() {
        return Ok(Vec::new());
    }
    // Story 12.39 (DR-611): a stop that could not be saved drops them too.
    let saved = crate::stop_flag::holds(tx)?;
    let stopped = saved || unsaved.holds();
    let mut entries = Vec::new();
    for t in listeners {
        if t.only_if == "succeeded" && event.outcome != "succeeded" {
            continue;
        }
        if stopped || t.state != crate::schedule::ACTIVE {
            // AD-20 (owner, 2026-12-13, PR 152 item 4): never queued,
            // never fired later.
            entries.push((
                "trigger.event_dropped".into(),
                t.id.clone(),
                Some(json!({
                    "event": on,
                    "reason": if stopped { "stopped" } else { "paused" },
                    "run_id": event.run_id,
                    "state": t.state,
                })),
            ));
            // Owner answer (b) to PR 159: never log-only.
            let reason = match (stopped, saved) {
                (true, true) => "stopped",
                (true, false) => "stopped_unsaved",
                (false, _) => "paused",
            };
            entries.extend(crate::notice::event_skipped(
                tx,
                &t.workflow,
                &on,
                reason,
                now,
            )?);
            continue;
        }
        let source = root_of(tx, &event.run_id, now)?;
        // The chain's own limit when it has one (a hand-off chain has
        // none); a trigger's hop is checked against the lower of the two.
        let max = source.max_depth.map_or(t.max_depth, |m| m.min(t.max_depth));
        if let Some(why) = loop_refusal(&source, &t.workflow, Some(max)) {
            let limited = ChainRow {
                max_depth: Some(max),
                ..source.clone()
            };
            entries.extend(refuse(tx, &t, event, &limited, why, now)?);
            continue;
        }
        let queued: Option<String> = tx
            .query_row(
                "SELECT id FROM runs WHERE workflow = ?1 AND status = 'queued' AND origin = ?2 ORDER BY created_at, rowid LIMIT 1",
                params![t.workflow, ORIGIN_TRIGGERED],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(run) = queued {
            // The queued run keeps the chain it was queued in; it reads
            // the latest state when it starts. Its chain taint rises with
            // this event's (taint never clears by coalescing).
            if event.taint.is_tainted() {
                tx.execute(
                    "UPDATE trigger_chains SET taint = 1 WHERE run_id = ?1",
                    params![run],
                )?;
            }
            // The queued run takes the source's chain too: a later hop
            // from it is refused for any workflow either chain holds, and
            // counts depth from the deeper (no loop restarts by a merge).
            tx.execute(
                "INSERT OR IGNORE INTO trigger_chain_merges (run_id, source_run, created_at) VALUES (?1, ?2, ?3)",
                params![run, event.run_id, now],
            )?;
            entries.push((
                "trigger.coalesced".into(),
                t.id.clone(),
                Some(json!({
                    "chain_id": source.chain_id,
                    "event": on,
                    "into_run": run,
                    "run_id": event.run_id,
                    "taint": flag(event.taint),
                })),
            ));
            entries.extend(crate::notice::event_skipped(
                tx,
                &t.workflow,
                &on,
                "folded",
                now,
            )?);
            continue;
        }
        let run_id = new_id();
        entries.push(crate::tries::queue_run(
            tx,
            &run_id,
            &t.workflow,
            ORIGIN_TRIGGERED,
            now,
        )?);
        let row = join(
            tx,
            &source,
            &run_id,
            &t.workflow,
            event.taint,
            Some(max),
            now,
        )?;
        tx.execute(
            "INSERT INTO fires (trigger_id, scheduled_for, fired_at, kind, run_id) VALUES (?1, ?2, ?2, 'event', ?3)",
            params![t.id, now, run_id],
        )?;
        tx.execute(
            "UPDATE triggers SET last_fired = ?2 WHERE id = ?1",
            params![t.id, now],
        )?;
        entries.push((
            "trigger.fired".into(),
            t.id.clone(),
            Some(json!({
                "chain_id": row.chain_id,
                "depth": row.depth,
                "event": on,
                "kind": "event",
                "run_id": run_id,
                "source_run": event.run_id,
                "taint": flag(row.taint),
                "workflows": row.workflows,
            })),
        ));
    }
    Ok(entries)
}

fn refuse(
    tx: &Transaction,
    t: &Listener,
    event: &Event,
    source: &ChainRow,
    why: &'static str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let words = format!(
        "The event trigger of `{}` (on `{}`) started no run: {}",
        t.workflow,
        event.on(),
        refusal_words(source, &t.workflow, why)
    );
    let mut entries = Vec::new();
    let step: Option<String> = tx
        .query_row(
            "SELECT id FROM step_runs WHERE run_id = ?1 AND started_at IS NOT NULL ORDER BY started_at DESC, rowid DESC LIMIT 1",
            params![event.run_id],
            |r| r.get(0),
        )
        .optional()?;
    let mut item = None;
    // EXPERIENCE ("Starts when…"): a skipped start raises one Inbox item
    // per chain, never more; each refusal is still audited.
    let raised: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM inbox_items WHERE kind = 'failure' AND title = 'Trigger refused' AND instr(body, ?1) > 0)",
        params![format!("Chain {}.", source.chain_id)],
        |r| r.get(0),
    )?;
    if let Some(step) = step.filter(|_| !raised) {
        let id = new_id();
        crate::handoff::insert_failure(
            tx,
            &id,
            &event.run_id,
            &step,
            event.taint,
            "Trigger refused",
            &words,
            now,
        )?;
        entries.push((
            "inbox.created".into(),
            id.clone(),
            Some(json!({"kind": "failure", "step_run_id": step, "taint": flag(event.taint)})),
        ));
        item = Some(id);
    }
    entries.push((
        "trigger.refused".into(),
        t.id.clone(),
        Some(json!({
            "chain_id": source.chain_id,
            "depth": source.depth + 1,
            "event": event.on(),
            "item": item,
            "max_chain_depth": source.max_depth,
            "reason": why,
            "run_id": event.run_id,
            "to_workflow": t.workflow,
            "workflows": source.workflows,
        })),
    ));
    Ok(entries)
}

/// Story 4.15 (Q7): the queued runs `trigger_id` started by an event,
/// cancelled when it is paused or removed (never started, nothing spent).
pub(crate) fn queued_runs_of(
    conn: &rusqlite::Connection,
    trigger_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut st = conn.prepare(
        "SELECT r.id FROM fires f JOIN runs r ON r.id = f.run_id
         WHERE f.trigger_id = ?1 AND r.status = 'queued' AND r.origin = ?2 ORDER BY f.id",
    )?;
    let rows = st
        .query_map(params![trigger_id, ORIGIN_TRIGGERED], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// An event trigger's row as the list reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTriggerRow {
    pub id: String,
    pub workflow: String,
    pub index: u32,
    pub on: String,
    pub only_if: String,
    pub cross_team: bool,
    pub max_chain_depth: Option<u8>,
    pub state: String,
    pub last_fired: Option<String>,
}

impl Reader {
    /// The chain row of `run_id` (AD-44's chain context), if it has one.
    pub fn run_chain(&self, run_id: &str) -> Result<Option<ChainRow>, StoreError> {
        of(&self.conn, run_id)
    }

    /// Every event trigger, by workflow, then index.
    pub fn event_triggers(&self) -> Result<Vec<EventTriggerRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, workflow, trigger_index, event_on, COALESCE(only_if, 'succeeded'), cross_team, state, last_fired, max_chain_depth FROM triggers WHERE workflow IS NOT NULL AND event_on IS NOT NULL ORDER BY workflow, trigger_index",
        )?;
        let rows = st.query_map([], |r| {
            Ok(EventTriggerRow {
                id: r.get(0)?,
                workflow: r.get(1)?,
                index: r.get(2)?,
                on: r.get(3)?,
                only_if: r.get(4)?,
                cross_team: r.get::<_, i64>(5)? != 0,
                state: r.get(6)?,
                last_fired: r.get(7)?,
                max_chain_depth: r
                    .get::<_, Option<i64>>(8)?
                    .and_then(|d| u8::try_from(d).ok()),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
