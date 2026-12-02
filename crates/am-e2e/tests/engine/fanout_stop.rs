//! Epic 3 story 14, stop and interrupt with branches running (AD-8, AD-9,
//! AD-20 as amended 2026-12-02, AD-40; DR-245; 3.11's owner rules: a stop
//! is one Human `StopRun`, a call is released only on the journal's proof
//! it was never sent, any other signal writes nothing; matrix rows 25, 27
//! and 28; plan F14 to F17).
//!
//! The run's cancel token is the stop (as 3.11's watcher cancels it on
//! `agentic stop`'s SIGTERM); a run driven under a `StopAsk` asked
//! `Interrupt` is an interrupt. The rig is `support/fanout.rs`. FakeLlm
//! only. Written before the run graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use am_domain::Usage;
use am_engine::run::{CommitProbe, RunError, StepPlan, run_plan, run_plan_probed};
use am_engine::stop::{StopAsk, StopBy, asked_through};
use am_store::Reader;
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use support::*;
use tokio_util::sync::CancellationToken;

const WITHIN: Duration = Duration::from_secs(1);
const STREAMED: &str = "partial words of a branch that streams";

fn reported() -> Usage {
    Usage {
        input_tokens: 700,
        output_tokens: 3,
    }
}

/// A model that streams one delta, writes `marker`, then waits until
/// cancelled (reporting [`reported`] usage then).
fn streaming(marker: &Path) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(STREAMED)
            .hang_after(1, marker)
            .usage_on_cancel(reported()),
    ]))
}

/// Waits (real time, at most 30 s) until every marker exists.
async fn all_hang(markers: &[PathBuf]) {
    let started = Instant::now();
    while !markers.iter().all(|m| m.exists()) {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the branches never hung"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Cancels `token` (the stop) once every marker exists; answers when.
fn stop_when_hung(
    token: &CancellationToken,
    markers: Vec<PathBuf>,
) -> tokio::task::JoinHandle<Instant> {
    let token = token.clone();
    tokio::spawn(async move {
        all_hang(&markers).await;
        let at = Instant::now();
        token.cancel();
        at
    })
}

/// F14 (row 25; DR-245, D14): `agentic stop`'s cancel with three branches
/// streaming: the run ends `cancelled` within 1 s; one `run.cancelled`
/// entry as the person; every branch and the waiting fan-in `cancelled`
/// (none `cancelled_at_join`); each branch's call settled from the usage
/// it reported (sent, so never released); no reservation open; the fan-in's
/// model never called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_mid_fan_out_ends_every_branch_within_one_second_at_a_safe_point() {
    let p = project();
    let markers: Vec<PathBuf> = SEATS
        .iter()
        .map(|s| p.dir.path().join(format!("{s}.hung")))
        .collect();
    let models: Vec<Arc<FakeLlm>> = markers.iter().map(|m| streaming(m)).collect();
    let gather = answers("never");
    let plan = three(
        [models[0].clone(), models[1].clone(), models[2].clone()],
        all(&SEATS),
        gather.clone(),
    );
    let token = CancellationToken::new();
    let stopper = stop_when_hung(&token, markers.clone());

    let status = run_plan(&p.store, owner(), "manual", &plan, token)
        .await
        .map(|o| o.status)
        .unwrap();

    let asked = stopper.await.unwrap();
    assert!(
        asked.elapsed() < WITHIN,
        "ended within 1 s: {:?}",
        asked.elapsed()
    );
    assert_eq!(status, "cancelled");
    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "cancelled");
    for seat in SEATS {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "cancelled", "{seat}");
        assert_eq!(b.ended_reason, None, "{seat}: a stop, not a join");
        let calls = j.calls_of(&b.id);
        assert_eq!(calls.len(), 1, "{seat}");
        assert!(calls[0].settled);
        assert_ne!(calls[0].status, "released", "{seat}: it was sent");
        assert_eq!(calls[0].input_tokens, Some(700), "{seat}: from its usage");
    }
    assert_eq!(gather_row(&j).status, "cancelled");
    assert_eq!(gather.calls(), 0);
    let cancelled = j.entries("run.cancelled");
    assert_eq!(cancelled.len(), 1, "one StopRun");
    assert!(
        cancelled[0]["actor"]
            .to_string()
            .contains("\"person\":\"owner\"")
    );
    assert!(j.entries("branch.cancelled_at_join").is_empty());
    assert_nothing_open(&p.db, &j.runs[0].id);
}

/// F15 (owner Q2): a stop that lands after `seat-two`'s call is reserved
/// and before it is marked sent releases that call at zero and sends
/// nothing (its model is never called); the run ends `cancelled` with no
/// reservation open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_before_a_branch_marks_its_call_sent_releases_it_and_sends_nothing() {
    let p = project();
    let markers: Vec<PathBuf> = [SEATS[0], SEATS[2]]
        .iter()
        .map(|s| p.dir.path().join(format!("{s}.hung")))
        .collect();
    let two = answers("never sent");
    let plan = three(
        [streaming(&markers[0]), two.clone(), streaming(&markers[1])],
        all(&SEATS),
        answers("never"),
    );
    let token = CancellationToken::new();
    let probe_db = p.db.clone();
    let stop = token.clone();
    let probe: CommitProbe = Arc::new(move |_n: u64| {
        let j = journal(&probe_db);
        let Some(b) = j
            .steps
            .iter()
            .find(|s| s.step_key == FAN && s.branch_key.as_deref() == Some(SEATS[1]))
        else {
            return;
        };
        if j.calls_of(&b.id)
            .iter()
            .any(|c| c.sent.as_deref() == Some("no"))
        {
            stop.cancel();
        }
    });

    let outcome = run_plan_probed(&p.store, owner(), "manual", &plan, token, None, probe)
        .await
        .unwrap();

    assert_eq!(outcome.status, "cancelled", "{outcome:?}");
    assert_eq!(two.calls(), 0, "nothing was sent for seat-two");
    let j = journal(&p.db);
    let b = branch_row(&j, SEATS[1]);
    let calls = j.calls_of(&b.id);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "released");
    assert_eq!(calls[0].sent.as_deref(), Some("no"));
    let l = j
        .ledger
        .iter()
        .find(|l| l.model_call_id == calls[0].id)
        .unwrap();
    assert_eq!(l.settled_micro_usd, Some(0));
    assert_nothing_open(&p.db, &outcome.run_id);
}

/// F16 (row 28): an interrupt (SIGINT, SIGHUP or a plain SIGTERM; a
/// `StopAsk` asked `Interrupt`) with branches streaming writes nothing at
/// any branch's safe point: the drive answers `Interrupted`, the run, the
/// branches and their calls stay as a kill leaves them; `agentic resume`'s
/// engine path then completes the run, re-issuing at most each branch's
/// call, and the fan-in reads all three.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupt_mid_fan_out_writes_nothing_and_resume_completes_the_run() {
    let p = project();
    let markers: Vec<PathBuf> = SEATS
        .iter()
        .map(|s| p.dir.path().join(format!("{s}.hung")))
        .collect();
    let models: Vec<Arc<FakeLlm>> = markers.iter().map(|m| streaming(m)).collect();
    let plan = three(
        [models[0].clone(), models[1].clone(), models[2].clone()],
        all(&SEATS),
        answers(GATHERED),
    );
    let token = CancellationToken::new();
    let ask = StopAsk::new();
    let interrupter = {
        let (token, ask, markers, db) = (token.clone(), ask.clone(), markers.clone(), p.db.clone());
        tokio::spawn(async move {
            all_hang(&markers).await;
            let before = journal(&db);
            ask.ask(StopBy::Interrupt);
            token.cancel();
            before
        })
    };

    let ended = asked_through(ask, run_plan(&p.store, owner(), "manual", &plan, token)).await;
    let before = interrupter.await.unwrap();

    let Err(RunError::Interrupted { run_id }) = ended else {
        panic!("an interrupt leaves the run interrupted: {ended:?}");
    };
    let after = journal(&p.db);
    assert_eq!(after.shape(), before.shape(), "no step moved");
    assert_eq!(after.calls, before.calls, "no call settled");
    assert_eq!(after.audit.len(), before.audit.len(), "nothing written");
    assert_eq!(after.runs[0].status, "running");

    let resumed_plan = three(
        [
            answers(&says(SEATS[0])),
            answers(&says(SEATS[1])),
            answers(&says(SEATS[2])),
        ],
        all(&SEATS),
        answers(GATHERED),
    );
    let resumed = am_engine::resume::resume_run(
        &p.store,
        &run_id,
        &resumed_plan,
        CancellationToken::new(),
        owner(),
    )
    .await
    .unwrap();

    assert_eq!(resumed.outcome.status, "succeeded", "{resumed:?}");
    let j = journal(&p.db);
    for seat in SEATS {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "succeeded", "{seat}");
        assert!(
            j.calls_of(&b.id).len() <= 2,
            "{seat}: at most its call re-issued"
        );
    }
    assert_eq!(
        resumed.lost.len(),
        3,
        "each branch's open call was lost once"
    );
    assert_eq!(branch_labels(&j, &gather_row(&j).id).len(), 3);
    assert_nothing_open(&p.db, &run_id);
}

/// F17 (row 27): `max_parallel: 1` with `seat-one` streaming: a stop
/// cancels `seat-one`; `seat-two` and `seat-three` stay `queued` under the
/// cancelled run and never start (their models are never called).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_with_queued_branches_starts_none_of_them() {
    let p = project();
    let marker = p.dir.path().join("one.hung");
    let two = answers("never");
    let three_m = answers("never");
    let branches: Vec<StepPlan> = vec![
        branch(SEATS[0], streaming(&marker)),
        branch(SEATS[1], two.clone()),
        branch(SEATS[2], three_m.clone()),
    ];
    let plan = fan_plan(branches, 1, Some((all(&SEATS), fan_in(answers("never")))));
    let token = CancellationToken::new();
    let stopper = stop_when_hung(&token, vec![marker]);

    let status = run_plan(&p.store, owner(), "manual", &plan, token)
        .await
        .map(|o| o.status)
        .unwrap();
    stopper.await.unwrap();

    assert_eq!(status, "cancelled");
    assert_eq!((two.calls(), three_m.calls()), (0, 0));
    let j = journal(&p.db);
    assert_eq!(branch_row(&j, SEATS[0]).status, "cancelled");
    for seat in &SEATS[1..] {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "queued", "{seat} stays queued");
        assert_eq!(b.started_at, None, "{seat} never started");
    }
    assert_eq!(j.runs[0].status, "cancelled");
    let reader = Reader::open(&p.db).unwrap();
    assert!(
        reader.interrupted_runs().unwrap().is_empty(),
        "a cancelled run is not resumable"
    );
}

// ------------------------------------------------------------ review round 2 (item 3)
//
// Manager triage 2026-12-02, round 2 (the plan's "Round 2"): written
// before the fix and seen failing (the plan's "Round 2 red run").

/// Round 2, item 3 (owner Q2: released at zero only on the journal's
/// proof; a dropped call is never left reserved): as F15, the stop lands
/// after `seat-two`'s call is reserved and before it is marked sent, but
/// the stop's own commit is refused (a fault planted in the database), so
/// the drive returns the store's error. `seat-two`'s call, which the
/// journal shows was never sent, is released at zero before the error
/// returns, not left reserved for a resume to charge. (No other path hands
/// the engine's error-path settle an unsent call: there is no await
/// between a reservation and its sent mark.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unsent_call_dropped_on_an_error_path_is_released_at_zero() {
    let p = project();
    let markers: Vec<PathBuf> = [SEATS[0], SEATS[2]]
        .iter()
        .map(|s| p.dir.path().join(format!("{s}.hung")))
        .collect();
    let two = answers("never sent");
    let plan = three(
        [streaming(&markers[0]), two.clone(), streaming(&markers[1])],
        all(&SEATS),
        answers("never"),
    );
    let token = CancellationToken::new();
    let probe_db = p.db.clone();
    let stop = token.clone();
    let probe: CommitProbe = Arc::new(move |_n: u64| {
        if stop.is_cancelled() {
            return;
        }
        let j = journal(&probe_db);
        let Some(b) = j
            .steps
            .iter()
            .find(|s| s.step_key == FAN && s.branch_key.as_deref() == Some(SEATS[1]))
        else {
            return;
        };
        if j.calls_of(&b.id)
            .iter()
            .any(|c| c.sent.as_deref() == Some("no"))
        {
            let conn = rusqlite::Connection::open(&probe_db).unwrap();
            conn.busy_timeout(Duration::from_secs(5)).unwrap();
            conn.execute_batch(
                "CREATE TRIGGER test_fault_stop BEFORE UPDATE OF status ON runs \
                 WHEN NEW.status = 'cancelled' \
                 BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
            )
            .unwrap();
            stop.cancel();
        }
    });

    let ended = run_plan_probed(&p.store, owner(), "manual", &plan, token, None, probe)
        .await
        .map(|o| o.status)
        .map_err(|e| e.to_string());

    assert!(
        ended.as_ref().is_err_and(|e| e.contains("test fault")),
        "the stop's commit was refused: {ended:?}"
    );
    assert_eq!(two.calls(), 0, "nothing was sent for seat-two");
    let j = journal(&p.db);
    let b = branch_row(&j, SEATS[1]);
    let calls = j.calls_of(&b.id);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].sent.as_deref(), Some("no"));
    assert!(
        calls[0].settled,
        "the unsent call is not left open: {calls:#?}"
    );
    assert_eq!(calls[0].status, "released");
    let l = j
        .ledger
        .iter()
        .find(|l| l.model_call_id == calls[0].id)
        .unwrap();
    assert_ne!(l.state, "reserved", "{l:#?}");
    assert_eq!(l.settled_micro_usd, Some(0), "released at zero: {l:#?}");
}
