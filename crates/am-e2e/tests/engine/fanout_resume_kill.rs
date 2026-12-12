//! Epic 3 story 14, crash resume mid fan-out (AD-8, AD-9, AD-40 "Resume
//! after kill -9"; 3.9's rules; matrix rows 29 to 31; plan F18 to F20):
//! each unfinished branch resumes from its own last commit, a branch that
//! committed `succeeded` is never re-run, at most each branch's in-flight
//! call is re-issued (its loss settled at the reservation), the join is
//! recomputed from the journal (a deadline that passed while no process
//! ran included), and the ledger totals equal the call list.
//!
//! Kills are in process, as 3.9's rig does them (`support/resume.rs`): the
//! test-only commit probe panics right after the n-th journal commit of
//! the drive, so nothing after it runs. Every model is priced (EUR) and
//! reports [`USAGE`]. FakeLlm only. Written before the run graph exists
//! (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

#[path = "support/fanout.rs"]
mod fanout;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use am_engine::run::{BranchFailure, CommitProbe, JoinWait, RunPlan, StepPlan};
use am_store::{Reader, Store};
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use resume_rig::{USAGE, assert_ledger_reconciles, eur_money, priced};
use support::*;
use tokio_util::sync::CancellationToken;

/// A priced model that answers `text` with [`USAGE`].
fn paid(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(text).usage(USAGE.0, USAGE.1),
    ]))
}

/// A priced model that never answers until cancelled.
fn paid_hang() -> Arc<FakeLlm> {
    hangs()
}

/// The three-branch run of F18 on `models` (and `gather`), every step
/// priced, in EUR.
fn priced_three(
    models: [Arc<FakeLlm>; 3],
    gather: Arc<FakeLlm>,
    join: am_engine::run::JoinPlan,
) -> RunPlan {
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(models)
        .map(|(seat, m)| priced(branch(seat, m)))
        .collect();
    let base = fan_plan(branches, 4, Some((join, priced(fan_in(gather)))));
    RunPlan {
        money: eur_money(),
        steps: base
            .steps
            .iter()
            .map(|s| {
                priced(StepPlan {
                    provider: if s.key == FIRST {
                        paid(FIRST_SAYS)
                    } else {
                        s.provider.clone()
                    },
                    ..s.clone()
                })
            })
            .collect(),
        ..base
    }
}

fn fresh() -> ([Arc<FakeLlm>; 3], Arc<FakeLlm>) {
    (
        [
            paid(&says(SEATS[0])),
            paid(&says(SEATS[1])),
            paid(&says(SEATS[2])),
        ],
        paid(GATHERED),
    )
}

/// Runs `plan` on a store at `db`, killed right after its `n`-th journal
/// commit. `None` when the run ended before that commit.
async fn kill_at(db: &Path, plan: &RunPlan, n: u64) -> Option<String> {
    let db_path = db.to_path_buf();
    let plan = plan.clone();
    let probe: CommitProbe = Arc::new(move |k: u64| {
        if k == n {
            panic!("{}", resume_rig::KILLED);
        }
    });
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
        Err(e) if e.is_panic() => Some(resume_rig::the_run(db)),
        Ok(_) => None,
        Err(e) => panic!("{e}"),
    }
}

/// The commits of one whole run of `plan` (on a scratch store).
async fn commits_of(plan: &RunPlan) -> u64 {
    let p = project();
    let count = Arc::new(AtomicU64::new(0));
    let seen = count.clone();
    let probe: CommitProbe = Arc::new(move |k: u64| {
        seen.store(k, Ordering::SeqCst);
    });
    let outcome = am_engine::run::run_plan_probed(
        &p.store,
        owner(),
        "manual",
        plan,
        CancellationToken::new(),
        None,
        probe,
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    count.load(Ordering::SeqCst)
}

/// F18 (row 29; AD-40): kill -9 at every commit n of a three-branch run
/// with a fan-in. After each kill, resume completes the run; a branch that
/// had committed `succeeded` is never called again; each branch has at most
/// two calls and at most one lost (its in-flight call re-issued once); the
/// fan-in reads all three; the ledger reconciles (served calls at their
/// usage, lost ones at their reservation) and no reservation is open.
#[tokio::test]
async fn a_kill_at_every_commit_of_a_fan_out_run_resumes_to_completion_without_re_running_a_finished_branch()
 {
    let (models, gather) = fresh();
    let total = commits_of(&priced_three(models, gather, all(&SEATS))).await;
    assert!(total > 12, "a fan-out run commits often: {total}");

    for n in 1..total {
        let p = project();
        let (models, gather) = fresh();
        let plan = priced_three(models, gather, all(&SEATS));
        let Some(run) = kill_at(&p.db, &plan, n).await else {
            panic!("commit {n} of {total}: the run ended before it");
        };
        let at_kill = journal(&p.db);
        let done_at_kill: Vec<&str> = SEATS
            .iter()
            .copied()
            .filter(|s| {
                branch_attempts(&at_kill, s)
                    .iter()
                    .any(|b| b.status == "succeeded")
            })
            .collect();

        let (again, gather_again) = fresh();
        let resumed_plan = priced_three(again.clone(), gather_again.clone(), all(&SEATS));
        let resumed = resume_rig::resume(&p.db, &run, &resumed_plan)
            .await
            .unwrap_or_else(|e| panic!("commit {n}: resume: {e}"));

        assert_eq!(
            resumed.outcome.status, "succeeded",
            "commit {n}: {resumed:?}"
        );
        let j = journal(&p.db);
        for (seat, model) in SEATS.iter().zip(&again) {
            if done_at_kill.contains(seat) {
                assert_eq!(
                    model.calls(),
                    0,
                    "commit {n}: {seat} had succeeded: never re-run"
                );
            }
            let attempts = branch_attempts(&j, seat);
            assert_eq!(attempts.len(), 1, "commit {n}: {seat}: one attempt");
            assert_eq!(attempts[0].status, "succeeded", "commit {n}: {seat}");
            let calls = j.calls_of(&attempts[0].id);
            assert!(calls.len() <= 2, "commit {n}: {seat}: {calls:#?}");
            assert!(
                calls.iter().filter(|c| c.status == "lost").count() <= 1,
                "commit {n}: {seat}: at most its in-flight call lost"
            );
        }
        let g = gather_row(&j);
        assert_eq!(g.status, "succeeded", "commit {n}");
        assert_eq!(branch_labels(&j, &g.id).len(), 3, "commit {n}");
        assert!(gather_again.calls() <= 1, "commit {n}");
        assert_ledger_reconciles(&p.db, &run);
        assert_nothing_open(&p.db, &run);
    }
}

/// Whether every branch of the one run in `reader` is running with a call
/// marked sent, and the fan-in waits for branches.
fn all_in_flight(reader: &Reader) -> bool {
    let Some(run) = reader.runs().unwrap().into_iter().next() else {
        return false;
    };
    let steps = reader.steps(&run.id).unwrap();
    let calls = reader.calls_for_run(&run.id).unwrap();
    let waiting = steps
        .iter()
        .any(|s| s.step_key == FAN_IN && s.status == "waiting_branches");
    let branches: Vec<_> = steps.iter().filter(|s| s.step_key == FAN).collect();
    waiting
        && branches.len() == 3
        && branches.iter().all(|b| {
            b.status == "running"
                && calls
                    .iter()
                    .any(|c| c.step_run_id == b.id && c.sent.as_deref() == Some("yes"))
        })
}

/// F19 (row 30): killed with every branch in flight and the fan-in
/// waiting; resumed (under `fail`) when its clock is two hours past the
/// persisted deadline: the join is evaluated at once by its timeout policy,
/// before any call is re-issued: no model is called, the branches end
/// `cancelled_at_join` with their lost calls settled at the reservation,
/// the fan-in and the run `failed` with one Failure item "timed out".
#[tokio::test(start_paused = true)]
async fn a_deadline_that_passed_while_no_process_ran_applies_the_timeout_policy_on_resume() {
    let p = project();
    let plan = priced_three(
        [paid_hang(), paid_hang(), paid_hang()],
        paid("never"),
        all(&SEATS),
    );
    let run = resume_rig::kill_when(&p.db, &plan, None, all_in_flight).await;
    let deadline = gather_row(&journal(&p.db)).join_deadline.clone();
    assert!(
        deadline.is_some(),
        "the deadline was persisted before the kill"
    );

    let (again, gather_again) = fresh();
    let later = RunPlan {
        clock: am_testkit::FakeClock::at("2026-11-24T12:00:00Z"),
        ..priced_three(again.clone(), gather_again.clone(), all(&SEATS))
    };
    // Review round 2 (setup only): the writer sets the deadline from its own
    // clock, so the writer's clock is the one two hours past it.
    am_store::testing::set_writer_clock(Some(Box::new(|| {
        jiff::Timestamp::now() + jiff::SignedDuration::from_hours(2)
    })));
    let t0 = tokio::time::Instant::now();
    let resumed = resume_rig::resume(&p.db, &run, &later).await.unwrap();

    assert_eq!(resumed.outcome.status, "failed", "{resumed:?}");
    assert!(
        tokio::time::Instant::now() - t0 < std::time::Duration::from_secs(1),
        "at once"
    );
    for m in &again {
        assert_eq!(m.calls(), 0, "no call is re-issued past the deadline");
    }
    assert_eq!(gather_again.calls(), 0);
    let j = journal(&p.db);
    for seat in SEATS {
        let b = branch_row(&j, seat);
        assert_eq!(
            b.ended_reason.as_deref(),
            Some("cancelled_at_join"),
            "{seat}"
        );
        assert!(j.calls_of(&b.id).iter().all(|c| c.settled), "{seat}");
    }
    assert_eq!(gather_row(&j).status, "failed");
    let failure = j
        .items
        .iter()
        .find(|i| i.kind == am_domain::InboxKind::Failure)
        .expect("one Failure item");
    assert!(
        failure.body.words().contains("timed out"),
        "{}",
        failure.body.words()
    );
    assert_ledger_reconciles(&p.db, &run);
}

/// F20 (row 31): killed right after `MeetJoin` (quorum 2; the fan-in
/// `queued`, `seat-three` `cancelled_at_join`): resume starts the fan-in
/// and never resumes the cancelled branch (its model is never called, it
/// keeps its one attempt).
#[tokio::test(start_paused = true)]
async fn a_kill_after_the_join_met_never_resumes_a_branch_cancelled_at_join() {
    let p = project();
    let quorum = join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Fail);
    let plan = priced_three(
        [paid(&says(SEATS[0])), paid(&says(SEATS[1])), paid_hang()],
        paid(GATHERED),
        quorum.clone(),
    );
    let run = resume_rig::kill_when(&p.db, &plan, None, |reader: &Reader| {
        let Some(run) = reader.runs().unwrap().into_iter().next() else {
            return false;
        };
        let steps = reader.steps(&run.id).unwrap();
        steps
            .iter()
            .any(|s| s.step_key == FAN_IN && s.status == "queued")
            && steps
                .iter()
                .any(|s| s.ended_reason.as_deref() == Some("cancelled_at_join"))
    })
    .await;

    let (again, gather_again) = fresh();
    let resumed_plan = priced_three(again.clone(), gather_again.clone(), quorum);
    let resumed = resume_rig::resume(&p.db, &run, &resumed_plan)
        .await
        .unwrap();

    assert_eq!(resumed.outcome.status, "succeeded", "{resumed:?}");
    assert_eq!(gather_again.calls(), 1, "the fan-in ran");
    for m in &again {
        assert_eq!(m.calls(), 0, "no branch is resumed");
    }
    let j = journal(&p.db);
    let three = branch_attempts(&j, SEATS[2]);
    assert_eq!(three.len(), 1);
    assert_eq!(three[0].status, "cancelled");
    assert_eq!(three[0].ended_reason.as_deref(), Some("cancelled_at_join"));
    assert_eq!(gather_row(&j).status, "succeeded");
    assert_ledger_reconciles(&p.db, &run);
}

// ------------------------------------------------------------ review round 1
//
// Manager triage 2026-12-02, item 3 (the plan's "Round 1"; owner Q2):
// an engine error path never drops a branch's call. Written before the fix
// and seen failing (the plan's "Round 1 red run").
//
// The error is a fault planted in the database by the test-only commit
// probe: once the journal holds the row it names, a trigger is created
// that aborts one later commit, so the store refuses it and the drive
// returns an error. (Between a branch's reservation and its sent mark
// there is no await, so a sibling is never caught reserved and unsent at
// that point; the siblings here have sent their calls.)

/// A probe that, after each commit, plants the trigger `fault` gives for
/// the journal (once), in the database at `db`.
fn planting(
    db: &Path,
    fault: impl Fn(&rusqlite::Connection) -> Option<String> + Send + Sync + 'static,
) -> CommitProbe {
    let db = db.to_path_buf();
    let planted = Arc::new(std::sync::atomic::AtomicBool::new(false));
    Arc::new(move |_k: u64| {
        if planted.load(Ordering::SeqCst) {
            return;
        }
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        if let Some(sql) = fault(&conn) {
            conn.execute_batch(&sql).unwrap();
            planted.store(true, Ordering::SeqCst);
        }
    })
}

/// The id of the first step run of `step_key` (and `branch_key`).
fn row_id(conn: &rusqlite::Connection, step_key: &str, branch_key: &str) -> Option<String> {
    conn.query_row(
        "SELECT id FROM step_runs WHERE step_key = ?1 AND branch_key = ?2 ORDER BY rowid LIMIT 1",
        rusqlite::params![step_key, branch_key],
        |r| r.get(0),
    )
    .ok()
}

/// Runs `plan` on the store at `p` with `probe`; the drive's result.
async fn run_probed(p: &Project, plan: &RunPlan, probe: CommitProbe) -> Result<String, String> {
    am_engine::run::run_plan_probed(
        &p.store,
        owner(),
        "manual",
        plan,
        CancellationToken::new(),
        None,
        probe,
    )
    .await
    .map(|o| o.status)
    .map_err(|e| e.to_string())
}

/// Every call of the branches `seats` is settled and no ledger row of
/// theirs is left `reserved`; each has at least one call.
fn assert_settled(db: &Path, seats: &[&str]) {
    let j = journal(db);
    for seat in seats {
        let b = branch_row(&j, seat);
        let calls = j.calls_of(&b.id);
        assert!(!calls.is_empty(), "{seat} made its call");
        for c in &calls {
            assert!(c.settled, "{seat}: call {} left open: {c:#?}", c.id);
            let l = j
                .ledger
                .iter()
                .find(|l| l.model_call_id == c.id)
                .unwrap_or_else(|| panic!("{seat}: no ledger row for {}", c.id));
            assert_ne!(l.state, "reserved", "{seat}: {l:#?}");
        }
    }
}

/// Item 3 (owner Q2; fanout.rs's branch error path): when one branch's
/// commit fails (here `seat-two`'s finish, refused by a planted fault), the
/// coordinator cancels every other branch, drains them to their safe
/// point and commits their calls (sent: settled at the reservation or from
/// usage) before it returns the error: no sibling's reservation is left
/// open for a resume to charge as lost.
#[tokio::test(start_paused = true)]
async fn a_branch_error_settles_every_sibling_call_before_the_error_returns() {
    let p = project();
    let late = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(says(SEATS[1]))
            .usage(USAGE.0, USAGE.1)
            .delay(std::time::Duration::from_secs(5)),
    ]));
    let plan = priced_three([paid_hang(), late, paid_hang()], paid("never"), all(&SEATS));
    let probe = planting(&p.db, |conn| {
        row_id(conn, FAN, SEATS[1]).map(|id| {
            format!(
                "CREATE TRIGGER test_fault_branch_finish BEFORE UPDATE OF status ON step_runs \
                 WHEN OLD.id = '{id}' AND NEW.status = 'succeeded' \
                 BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;"
            )
        })
    });

    let ended = run_probed(&p, &plan, probe).await;

    assert!(
        ended.as_ref().is_err_and(|e| e.contains("test fault")),
        "the drive returns the store's error: {ended:?}"
    );
    assert_settled(&p.db, &[SEATS[0], SEATS[2]]);
}

/// Item 3 (owner Q2; fanout.rs's refused join commit): a join commit the
/// store refuses (here `MeetJoin` on a quorum of 2, refused by a planted
/// fault) never discards the calls the coordinator collected from the
/// branches it cut: `seat-three`'s call is settled, not left open.
#[tokio::test(start_paused = true)]
async fn a_refused_join_commit_never_drops_the_calls_it_collected() {
    let p = project();
    let quorum = join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Continue);
    let plan = priced_three(
        [paid(&says(SEATS[0])), paid(&says(SEATS[1])), paid_hang()],
        paid("never"),
        quorum,
    );
    let probe = planting(&p.db, |conn| {
        row_id(conn, FAN_IN, "").map(|id| {
            format!(
                "CREATE TRIGGER test_fault_join_met BEFORE UPDATE OF status ON step_runs \
                 WHEN OLD.id = '{id}' AND OLD.status = 'waiting_branches' AND NEW.status = 'queued' \
                 BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;"
            )
        })
    });

    let _ended = run_probed(&p, &plan, probe).await;

    let j = journal(&p.db);
    assert_ne!(
        gather_row(&j).status,
        "queued",
        "the planted fault refused the join"
    );
    assert_settled(&p.db, &[SEATS[2]]);
}

// ------------------------------------------------------------ review round 2 (item 4)
//
// Manager triage 2026-12-02, round 2 (the plan's "Round 2"): written
// before the fix and seen failing (the plan's "Round 2 red run").

/// Round 2, item 4 (owner Q2): the failing branch's own call settles from
/// the usage its provider reported. As round 1's item-3 test, `seat-two`'s
/// model answers with [`USAGE`] and its finish is refused by a planted
/// fault, so the drive returns the store's error; `seat-two`'s call is
/// then settled from that usage (its tokens and their price), not left
/// reserved for a resume to charge at the reservation.
#[tokio::test(start_paused = true)]
async fn a_failing_branch_s_own_call_settles_from_its_reported_usage() {
    let p = project();
    let late = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(says(SEATS[1]))
            .usage(USAGE.0, USAGE.1)
            .delay(std::time::Duration::from_secs(5)),
    ]));
    let plan = priced_three([paid_hang(), late, paid_hang()], paid("never"), all(&SEATS));
    let probe = planting(&p.db, |conn| {
        row_id(conn, FAN, SEATS[1]).map(|id| {
            format!(
                "CREATE TRIGGER test_fault_branch_finish BEFORE UPDATE OF status ON step_runs \
                 WHEN OLD.id = '{id}' AND NEW.status = 'succeeded' \
                 BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;"
            )
        })
    });

    let ended = run_probed(&p, &plan, probe).await;

    assert!(
        ended.as_ref().is_err_and(|e| e.contains("test fault")),
        "the drive returns the store's error: {ended:?}"
    );
    let j = journal(&p.db);
    let b = branch_row(&j, SEATS[1]);
    let calls = j.calls_of(&b.id);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    let c = &calls[0];
    assert!(c.settled, "seat-two's own call is not left open: {c:#?}");
    assert_eq!(
        (c.input_tokens, c.output_tokens),
        (Some(USAGE.0 as i64), Some(USAGE.1 as i64)),
        "settled from the usage its provider reported: {c:#?}"
    );
    let l = j.ledger.iter().find(|l| l.model_call_id == c.id).unwrap();
    assert_eq!(l.state, "settled", "{l:#?}");
    // The rig's cloud terms: 3 and 15 micro-USD per token in and out.
    assert_eq!(
        l.settled_micro_usd,
        Some(USAGE.0 as i64 * 3 + USAGE.1 as i64 * 15),
        "{l:#?}"
    );
}
