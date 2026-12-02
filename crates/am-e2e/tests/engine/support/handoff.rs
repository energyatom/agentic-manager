//! Shared rig of epic 3 story 15's engine and trust tests (cross-department
//! hand-offs; AD-8, AD-10, AD-27, AD-41, AD-43, AD-44). Included by path,
//! next to `support/mod.rs` (which it uses as `crate::support`), from the
//! `handoff_cross_*` engine targets and the `taint_handoff_*` and
//! `handoff_access` trust targets only.
//!
//! Plans are built in code with generic ids (AD-23: no sample id in
//! `crates/`). The sending workflow is [`plan`]'s `wf` of team
//! [`TEAM`] (`core`); the receiving department is [`OTHER_TEAM`] (`side`):
//! a receiving step's seat is in it ([`received`]), and the receiving
//! workflow [`RECV_WF`] belongs to it.
//!
//! The API these helpers pin (tester, 2026-12-02; the plan's "Names the
//! red-run tests compile against"):
//!
//! ```text
//! RunPlan.hand_offs: Vec<HandOffPlan>
//! HandOffPlan { declared: am_store::NewHandOff, unaccepted: Vec<String> }
//! NewHandOff { from_step, from_team, to_teams, to_workflow, to_step: Option<String>, payload }
//! HandOffPayload::{Output, Document { document_id, team }, Rows { table_id }}
//! RunError::HandOffRefused { step, teams }
//! am_engine::handoff::deliver_pending(&Store) -> Result<Vec<String>, StoreError>
//! Reader::{deliveries_of_run, delivery, delivered_rows, pending_hand_offs, run_origin, started_hand_off_runs}
//! ```
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use am_engine::run::{CommitProbe, HandOffPlan, RunOutcome, RunPlan, StepPlan};
use am_store::{DeliveryRow, HandOffPayload, NewHandOff, Reader, RunRow, StepInput, Store};
use tokio_util::sync::CancellationToken;

use crate::support::*;

/// The sending workflow (`plan`'s) and its team.
pub const SEND_WF: &str = "wf";
/// The receiving workflow of an into-workflow hand-off (team `side`).
pub const RECV_WF: &str = "wf-recv";
/// The sending step and the receiving step of the plain two-step runs.
pub const SENDER: &str = "send";
pub const TAKER: &str = "take";
/// A step after the sender, so the sending run is still running after the
/// sending commit.
pub const AFTER: &str = "after";
/// What the sender says (its output).
pub const SENT: &str = "The sender's finding: the figures are complete.";
/// What the receiver says.
pub const TAKEN: &str = "The receiver's answer.";
/// The panic message of an in-process kill.
pub const KILLED: &str = "killed here (story 3.15 test probe)";

/// The label of a delivery from step `from` of [`SEND_WF`] (team [`TEAM`])
/// at version `n` (D3).
pub fn label(from: &str, n: i64) -> String {
    format!("handoff:{TEAM}/{SEND_WF}/{from}@{n}")
}

/// `step` with its seat in the receiving team [`OTHER_TEAM`].
pub fn received(step: StepPlan) -> StepPlan {
    StepPlan {
        seat_team: OTHER_TEAM.into(),
        ..step
    }
}

/// A declared hand-off from `from` into the next step `to` of
/// [`SEND_WF`], received by `to_teams`, carrying `payload`; accepted.
pub fn into_step(from: &str, to: &str, to_teams: &[&str], payload: HandOffPayload) -> HandOffPlan {
    HandOffPlan {
        declared: NewHandOff {
            from_step: from.into(),
            from_team: TEAM.into(),
            to_teams: to_teams.iter().map(|t| t.to_string()).collect(),
            to_workflow: SEND_WF.into(),
            to_step: Some(to.into()),
            payload,
            review: None,
        },
        unaccepted: vec![],
    }
}

/// A declared hand-off from `from` into the workflow [`RECV_WF`] (team
/// [`OTHER_TEAM`]), carrying `payload`; accepted.
pub fn into_workflow(from: &str, payload: HandOffPayload) -> HandOffPlan {
    HandOffPlan {
        declared: NewHandOff {
            from_step: from.into(),
            from_team: TEAM.into(),
            to_teams: vec![OTHER_TEAM.into()],
            to_workflow: RECV_WF.into(),
            to_step: None,
            payload,
            review: None,
        },
        unaccepted: vec![],
    }
}

/// The document payload of [`DOCUMENT`], owned by [`TEAM`].
pub fn document_payload() -> HandOffPayload {
    HandOffPayload::Document {
        document_id: DOCUMENT.into(),
        team: TEAM.into(),
    }
}

/// The rows payload of [`TABLE`].
pub fn rows_payload() -> HandOffPayload {
    HandOffPayload::Rows {
        table_id: TABLE.into(),
    }
}

/// `base` declaring `hand_offs`.
pub fn handing(base: RunPlan, hand_offs: Vec<HandOffPlan>) -> RunPlan {
    RunPlan { hand_offs, ..base }
}

/// The plain run `send` (team core) → `take` (team side), `send`'s output
/// handed into `take`.
pub fn two(send: StepPlan, take: StepPlan) -> RunPlan {
    handing(
        plan(vec![send, received(take)]),
        vec![into_step(
            SENDER,
            TAKER,
            &[OTHER_TEAM],
            HandOffPayload::Output,
        )],
    )
}

/// The receiving workflow's own plan: [`RECV_WF`] with `steps` (each seat
/// in [`OTHER_TEAM`]), no hand-off of its own.
pub fn receiving(steps: Vec<StepPlan>) -> RunPlan {
    RunPlan {
        workflow: RECV_WF.into(),
        // Review round 1, item 2: the receiving team accepts the sender.
        receiving: am_engine::run::Receiving {
            team: OTHER_TEAM.into(),
            accepts: vec![format!("{TEAM}/{SEND_WF}")],
        },
        ..plan(steps.into_iter().map(received).collect())
    }
}

/// A sending run of `send` (handing its output to [`RECV_WF`]) and,
/// when given, a step `after` on `after`.
pub fn sending_to_workflow(
    send: StepPlan,
    after: Option<StepPlan>,
    payload: HandOffPayload,
) -> RunPlan {
    let mut steps = vec![send];
    steps.extend(after);
    handing(plan(steps), vec![into_workflow(SENDER, payload)])
}

// ------------------------------------------------------------ running

pub async fn drive(store: &Store, plan: &RunPlan) -> RunOutcome {
    am_engine::run::run_plan(store, owner(), "manual", plan, CancellationToken::new())
        .await
        .expect("the run is journaled")
}

/// Starts the receiving workflow's oldest queued run on its own plan.
pub async fn start_receiver(store: &Store, plan: &RunPlan) -> Option<RunOutcome> {
    am_engine::run::start_queued(store, plan, CancellationToken::new())
        .await
        .expect("the queued start is journaled")
}

/// The pending into-workflow deliveries, delivered (exactly once).
pub fn deliver(db: &Path) -> Vec<String> {
    let store = Store::open(db).unwrap();
    am_engine::handoff::deliver_pending(&store).expect("deliver_pending")
}

/// Resumes `run` on a fresh store at `db` on `plan`.
pub async fn resume(db: &Path, run: &str, plan: &RunPlan) -> RunOutcome {
    let store = Store::open(db).unwrap();
    am_engine::resume::resume_run(&store, run, plan, CancellationToken::new(), owner())
        .await
        .unwrap_or_else(|e| panic!("resume of {run}: {e}"))
        .outcome
}

/// Runs `plan` on a store at `db` with `probe` after each commit, inside a
/// local task so a probe's panic is a kill: nothing after it runs. `true`
/// when the probe killed it, `false` when the run ended first.
async fn probed(db: &Path, plan: &RunPlan, probe: CommitProbe) -> bool {
    let db_path = db.to_path_buf();
    let plan = plan.clone();
    let local = tokio::task::LocalSet::new();
    let ended = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                let store = Store::open(&db_path).unwrap();
                am_engine::run::run_plan_probed(
                    &store,
                    owner(),
                    "manual",
                    &plan,
                    CancellationToken::new(),
                    None,
                    probe,
                )
                .await
                .map(|o| o.status)
            })
            .await
        })
        .await;
    match ended {
        Err(e) if e.is_panic() => true,
        Ok(_) => false,
        Err(e) => panic!("{e}"),
    }
}

/// Runs `plan` and kills it right after the first commit whose journal
/// satisfies `when`. Panics when the run ends first. Returns the sending
/// run's id.
pub async fn kill_on(
    db: &Path,
    plan: &RunPlan,
    when: impl Fn(&Reader) -> bool + Send + Sync + 'static,
) -> String {
    let probe_db = db.to_path_buf();
    let probe: CommitProbe = Arc::new(move |_n: u64| {
        let reader = Reader::open(&probe_db).unwrap();
        if when(&reader) {
            panic!("{KILLED}");
        }
    });
    assert!(
        probed(db, plan, probe).await,
        "the run never reached the hold"
    );
    sender_run(db).id
}

/// Runs `plan` killed right after its `n`-th commit; `None` when the run
/// ended before it.
pub async fn kill_at(db: &Path, plan: &RunPlan, n: u64) -> Option<String> {
    let probe: CommitProbe = Arc::new(move |k: u64| {
        if k == n {
            panic!("{KILLED}");
        }
    });
    if probed(db, plan, probe).await {
        Some(sender_run(db).id)
    } else {
        None
    }
}

/// The commits of one whole run of `plan`, on a scratch store.
pub async fn commits_of(plan: &RunPlan) -> u64 {
    let p = project();
    let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = count.clone();
    let probe: CommitProbe = Arc::new(move |k: u64| {
        seen.store(k, std::sync::atomic::Ordering::SeqCst);
    });
    assert!(!probed(&p.db, plan, probe).await);
    count.load(std::sync::atomic::Ordering::SeqCst)
}

// ------------------------------------------------------------ the journal

/// The one run of the sending workflow.
pub fn sender_run(db: &Path) -> RunRow {
    let runs: Vec<RunRow> = Reader::open(db)
        .unwrap()
        .runs()
        .unwrap()
        .into_iter()
        .filter(|r| r.workflow == SEND_WF)
        .collect();
    assert_eq!(runs.len(), 1, "one sending run: {runs:#?}");
    runs[0].clone()
}

/// Every run of the receiving workflow.
pub fn receiver_runs(db: &Path) -> Vec<RunRow> {
    Reader::open(db)
        .unwrap()
        .runs()
        .unwrap()
        .into_iter()
        .filter(|r| r.workflow == RECV_WF)
        .collect()
}

/// The deliveries the run `run` sent.
pub fn deliveries(db: &Path, run: &str) -> Vec<DeliveryRow> {
    Reader::open(db).unwrap().deliveries_of_run(run).unwrap()
}

/// The one delivery `run` sent from step `from`.
pub fn delivery_from(db: &Path, run: &str, from: &str) -> DeliveryRow {
    let found: Vec<DeliveryRow> = deliveries(db, run)
        .into_iter()
        .filter(|d| d.from_step == from)
        .collect();
    assert_eq!(found.len(), 1, "one delivery from {from}: {found:#?}");
    found[0].clone()
}

/// The `handoff` inputs a step attempt journaled.
pub fn handoff_inputs(j: &Journal, step_run_id: &str) -> Vec<StepInput> {
    j.inputs_of(step_run_id)
        .into_iter()
        .filter(|i| i.kind == "handoff")
        .collect()
}

/// The one `handoff` input of a step attempt.
pub fn the_handoff_input(j: &Journal, step_run_id: &str) -> StepInput {
    let found = handoff_inputs(j, step_run_id);
    assert_eq!(
        found.len(),
        1,
        "one handoff input: {:#?}",
        j.inputs_of(step_run_id)
    );
    found[0].clone()
}

/// The steps of run `run`.
pub fn steps_of(db: &Path, run: &str) -> Vec<am_store::StepRow> {
    Reader::open(db).unwrap().steps(run).unwrap()
}

/// The latest attempt of step `key` of run `run`.
pub fn attempt_in(db: &Path, run: &str, key: &str) -> am_store::StepRow {
    steps_of(db, run)
        .into_iter()
        .filter(|s| s.step_key == key)
        .max_by_key(|s| s.attempt)
        .unwrap_or_else(|| panic!("no step {key} in run {run}"))
}

/// Every part of `parts` labelled `label`.
pub fn labelled_parts(parts: &[am_domain::Part], label: &str) -> Vec<am_domain::Part> {
    parts
        .iter()
        .filter(|p| match p {
            am_domain::Part::Trusted(t) => t.label() == label,
            am_domain::Part::Untrusted(d) => d.label() == label,
            _ => false,
        })
        .cloned()
        .collect()
}

/// The text of the document version `id`.
pub fn version_text(db: &Path, id: &str) -> String {
    Reader::open(db)
        .unwrap()
        .document_version_text(id)
        .unwrap()
        .unwrap_or_else(|| panic!("version {id} has a text"))
}

/// Every version of [`DOCUMENT`], in version order.
pub fn versions(db: &Path) -> Vec<am_store::DocumentVersionRecord> {
    Reader::open(db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()
}

/// A raw read-only connection on the journal.
pub fn raw(db: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}
