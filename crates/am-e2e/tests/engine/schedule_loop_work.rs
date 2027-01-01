//! Epic 4 story 1, what the loop drives besides fires (ticket verify (7),
//! (8), (9); plan matrix rows "DR-252", "DR-264", "DR-261/262" and "Stop
//! request"; owner answer (2); AD-8, AD-18, AD-19, AD-20, AD-40, AD-41,
//! AD-42):
//!
//! - DR-252: a fan-in waiting for its branches whose process ended is
//!   decided by the loop once its persisted join deadline passed, by the
//!   same rules the driving process uses, with no `agentic resume`; the
//!   loop records the join outcome only (no model is called); a run this
//!   process drives is left to its driver.
//! - DR-264: a person reviewer's overdue Review item is expired by the
//!   loop at its `timeout` (the gate fails with a Failure item), with no
//!   `agentic gate`, `agentic resume` or driving process.
//! - DR-261, DR-262: a queued hand-off run is started by the loop whether
//!   its sending process ended, its sending run waits on a person, or the
//!   delivery was still pending when the sender was killed.
//! - Stop: a stop request for this process (the serve holder) is taken by
//!   the loop, which cancels every run it drives and from then on starts
//!   nothing until a restart: a due fire is skipped (audited, advanced,
//!   never caught up) and a person's queued run stays queued. One that a
//!   hand-off made is cancelled (epic connectors-sources story 46), and so is
//!   a hand-off that made none yet (story 65).
//!
//! API pinned in `support/schedule.rs`. FakeClock and FakeLlm only.
//! Written before the loop exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/review.rs"]
mod review;

#[path = "support/schedule.rs"]
mod schedule;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::{
    BoxFuture, Clock, InboxKind, RunDriver, RunDriverError, RunStartRequest, RunStarted,
    RuntimeLayout,
};
use am_engine::run::{BranchFailure, JoinPlan, JoinWait, RunPlan};
use am_engine::scheduler::StopWatch;
use am_store::{HandOffPayload, Reader, StopRequest, WriteCommand};
use am_testkit::{FakeClock, FakeLlm};
use fanout::*;
use handoff::{
    RECV_WF, SENDER, TAKEN, TAKER, deliver, into_workflow, kill_on, receiver_runs, receiving,
    sending_to_workflow,
};
use review::{
    PRODUCER, ai_review, approve, drafts, failures, gated_flow, person_review, returned,
    says_in_turn, verdicts, with_review,
};
use schedule::*;
use support::*;

/// No schedule at all: the loop does only its other work.
fn no_schedules() -> Config {
    Config::valid(vec![])
}

fn at(t: jiff::Timestamp) -> Arc<FakeClock> {
    FakeClock::at(&am_store::ts(t))
}

// ------------------------------------------------------------ DR-252

/// The three-branch run of `fanout_resume_kill` F19, every branch hanging,
/// the fan-in waiting; `join` decides.
fn hanging_three(join: JoinPlan, gather: Arc<FakeLlm>) -> RunPlan {
    let branches = SEATS.iter().map(|seat| branch(seat, hangs())).collect();
    fan_plan(branches, 4, Some((join, fan_in(gather))))
}

/// Whether every branch runs with its call sent and the fan-in waits.
fn all_in_flight(reader: &Reader) -> bool {
    let Some(run) = reader.runs().unwrap().into_iter().next() else {
        return false;
    };
    let steps = reader.steps(&run.id).unwrap();
    let calls = reader.calls_for_run(&run.id).unwrap();
    steps
        .iter()
        .any(|s| s.step_key == FAN_IN && s.status == "waiting_branches")
        && steps.iter().filter(|s| s.step_key == FAN).count() == 3
        && steps.iter().filter(|s| s.step_key == FAN).all(|b| {
            b.status == "running"
                && calls
                    .iter()
                    .any(|c| c.step_run_id == b.id && c.sent.as_deref() == Some("yes"))
        })
}

/// Killed with every branch in flight; returns the run and the persisted
/// deadline.
async fn killed_at_the_join(
    db: &Path,
    join: JoinPlan,
    gather: Arc<FakeLlm>,
) -> (String, jiff::Timestamp) {
    let run = resume_rig::kill_when(db, &hanging_three(join, gather), None, all_in_flight).await;
    let deadline = gather_row(&journal(db))
        .join_deadline
        .expect("the deadline was persisted before the kill")
        .parse()
        .unwrap();
    (run, deadline)
}

/// The time the item `item` was expired, if it was.
fn expired_at(db: &Path, item: &str) -> Option<String> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    c.query_row(
        "SELECT expired_at FROM inbox_items WHERE id = ?1",
        [item],
        |r| r.get(0),
    )
    .unwrap()
}

/// Both the loop's clock and the writer's at `t`.
fn clocks_at(t: jiff::Timestamp) -> Arc<FakeClock> {
    am_store::testing::set_writer_clock(Some(Box::new(move || t)));
    at(t)
}

/// Verify (7), policy `fail`: before the deadline the loop leaves the
/// waiting fan-in alone; past it, with no `agentic resume`, the loop
/// decides the join: every branch `cancelled_at_join`, the fan-in and the
/// run `failed` with one Failure item "timed out"; no model is called and
/// the driver is never asked to start or resume anything.
#[tokio::test(start_paused = true)]
async fn a_fan_in_whose_process_ended_is_decided_by_the_loop_at_its_persisted_deadline() {
    let s = shared();
    let gather = answers(GATHERED);
    let (run, deadline) = killed_at_the_join(&s.db, all(&SEATS), gather.clone()).await;
    let driver = FakeDriver::new(&s.db);
    let config = no_schedules();

    let clock = clocks_at(deadline - jiff::SignedDuration::from_secs(5));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    assert_eq!(
        gather_row(&journal(&s.db)).status,
        "waiting_branches",
        "not yet"
    );

    let clock = clocks_at(deadline + jiff::SignedDuration::from_secs(1));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;

    let j = journal(&s.db);
    for seat in SEATS {
        assert_eq!(
            branch_row(&j, seat).ended_reason.as_deref(),
            Some("cancelled_at_join"),
            "{seat}"
        );
    }
    assert_eq!(gather_row(&j).status, "failed");
    let r = Reader::open(&s.db).unwrap().run(&run).unwrap().unwrap();
    assert_eq!(r.status, "failed");
    let failure: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failure.len(), 1, "{:#?}", j.items);
    assert!(
        failure[0].body.words().contains("timed out"),
        "{}",
        failure[0].body.words()
    );
    assert_eq!(gather.calls(), 0);
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());
}

/// Whether two branches succeeded while the fan-in still waits (the
/// process dies before it commits the join).
fn quorum_met_uncommitted(reader: &Reader) -> bool {
    let Some(run) = reader.runs().unwrap().into_iter().next() else {
        return false;
    };
    let steps = reader.steps(&run.id).unwrap();
    steps
        .iter()
        .any(|s| s.step_key == FAN_IN && s.status == "waiting_branches")
        && steps
            .iter()
            .filter(|s| s.step_key == FAN && s.status == "succeeded")
            .count()
            == 2
}

/// Verify (7), policy `continue`, quorum met (plan owner, 2026-12-12: test
/// realigned to the plan's "same `decide` rules"): quorum 2 of 3, two
/// branches succeeded and the third in flight when the process died before
/// it committed the join. Past the deadline the loop commits the join
/// outcome only (Meet): the fan-in leaves `waiting_branches` (`queued`),
/// the unfinished branch is `cancelled_at_join`; the fan-in's own call
/// waits for a person's `agentic resume`, so its model is never called, the
/// run stays unfinished and the driver is never asked anything.
#[tokio::test(start_paused = true)]
async fn under_continue_a_met_quorum_is_committed_by_the_loop_and_the_fan_in_waits_for_a_person() {
    let s = shared();
    let gather = answers(GATHERED);
    let branches = vec![
        branch(SEATS[0], answers(&says(SEATS[0]))),
        branch(SEATS[1], answers(&says(SEATS[1]))),
        branch(SEATS[2], hangs()),
    ];
    let join = join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Continue);
    let plan = fan_plan(branches, 4, Some((join, fan_in(gather.clone()))));
    let run = resume_rig::kill_when(&s.db, &plan, None, quorum_met_uncommitted).await;
    let deadline: jiff::Timestamp = gather_row(&journal(&s.db))
        .join_deadline
        .expect("the deadline was persisted before the kill")
        .parse()
        .unwrap();
    let clock = clocks_at(deadline + jiff::SignedDuration::from_mins(10));
    let driver = FakeDriver::new(&s.db);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &no_schedules());

    tick(&mut l).await;
    tick(&mut l).await;

    let j = journal(&s.db);
    assert_eq!(gather_row(&j).status, "queued", "{:#?}", j.shape());
    for seat in &SEATS[..2] {
        assert_eq!(branch_row(&j, seat).status, "succeeded", "{seat}");
    }
    assert_eq!(
        branch_row(&j, SEATS[2]).ended_reason.as_deref(),
        Some("cancelled_at_join")
    );
    assert_eq!(gather.calls(), 0, "the fan-in's call waits for a person");
    let r = Reader::open(&s.db).unwrap().run(&run).unwrap().unwrap();
    assert!(r.finished_at.is_none(), "{r:?}");
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());
}

/// Verify (7), policy `continue`, every branch still in flight past the
/// deadline (plan owner, 2026-12-12: test realigned to the plan's "same
/// `decide` rules", story 3.14 D6): the loop commits `decide`'s outcome,
/// Fail "timed out": every branch `cancelled_at_join`, the fan-in and the
/// run `failed` with one Failure item; no model is called and the driver
/// is never asked anything.
#[tokio::test(start_paused = true)]
async fn under_continue_with_every_branch_unfinished_the_loop_commits_the_timed_out_failure() {
    let s = shared();
    let gather = answers(GATHERED);
    let join = join_of(&SEATS, JoinWait::All, 3, BranchFailure::Continue);
    let (run, deadline) = killed_at_the_join(&s.db, join, gather.clone()).await;
    let clock = clocks_at(deadline + jiff::SignedDuration::from_mins(10));
    let driver = FakeDriver::new(&s.db);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &no_schedules());

    tick(&mut l).await;
    tick(&mut l).await;

    let j = journal(&s.db);
    assert_eq!(gather_row(&j).status, "failed", "{:#?}", j.shape());
    for seat in SEATS {
        assert_eq!(
            branch_row(&j, seat).ended_reason.as_deref(),
            Some("cancelled_at_join")
        );
    }
    let r = Reader::open(&s.db).unwrap().run(&run).unwrap().unwrap();
    assert_eq!(r.status, "failed");
    let failure: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failure.len(), 1, "{:#?}", j.items);
    assert!(
        failure[0].body.words().contains("timed out"),
        "{}",
        failure[0].body.words()
    );
    assert_eq!(gather.calls(), 0);
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());
}

/// A run this process drives is its driver's: past the deadline the loop
/// leaves its fan-in waiting.
#[tokio::test(start_paused = true)]
async fn a_fan_in_of_a_run_this_process_drives_is_left_to_its_driver() {
    let s = shared();
    let (run, deadline) = killed_at_the_join(&s.db, all(&SEATS), answers(GATHERED)).await;
    let clock = clocks_at(deadline + jiff::SignedDuration::from_hours(1));
    let driver = FakeDriver::new(&s.db);
    driver.claim(&run);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &no_schedules());

    tick(&mut l).await;

    assert_eq!(gather_row(&journal(&s.db)).status, "waiting_branches");
}

// ------------------------------------------------------------ DR-264

/// Verify (8): a person's review with a 10-minute timeout waits; no
/// process drives the run. At 5 minutes the loop expires nothing; at 11
/// it expires the item: the gate fails (`timed_out`), one Failure item,
/// the run `failed`; the driver is never asked anything.
#[tokio::test]
async fn an_overdue_person_review_is_expired_by_the_loop_at_its_timeout() {
    let start: jiff::Timestamp = CLOCK.parse().unwrap();
    am_store::testing::set_writer_clock(Some(Box::new(move || start)));
    let s = shared();
    let plan = RunPlan {
        clock: FakeClock::at(CLOCK),
        ..gated_flow(
            drafts(),
            person_review(review::PRODUCER, 2, Some(Duration::from_secs(600))),
        )
    };
    let waiting = handoff::drive(&s.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().expect("the Review item");
    let driver = FakeDriver::new(&s.db);

    let clock = clocks_at(start + jiff::SignedDuration::from_mins(5));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &no_schedules());
    tick(&mut l).await;
    let r = Reader::open(&s.db).unwrap();
    assert_eq!(r.inbox_item(&item).unwrap().unwrap().status, "open");
    drop(r);

    let clock = clocks_at(start + jiff::SignedDuration::from_mins(11));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &no_schedules());
    tick(&mut l).await;

    // Plan owner, 2026-12-12 (test realigned to the plan's "Failure item
    // as today"): today's expiry sets `expired_at` at the timeout and
    // leaves the item unresolved.
    let r = Reader::open(&s.db).unwrap();
    assert_eq!(
        expired_at(&s.db, &item).as_deref(),
        Some("2026-11-24T10:11:00.000Z")
    );
    let row = r.inbox_item(&item).unwrap().unwrap();
    assert_ne!(row.status, "resolved", "{row:?}");
    assert_eq!(r.run(&waiting.run_id).unwrap().unwrap().status, "failed");
    drop(r);
    assert_eq!(failures(&journal(&s.db)).len(), 1);
    let v = verdicts(&s.db, &waiting.run_id);
    assert_eq!(v.last().unwrap().verdict, "timed_out", "{v:#?}");
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());
}

// ------------------------------------------------------------ DR-261, DR-262

/// The receiving workflow's plan the driver starts a queued run on.
fn receiver_driver(db: &Path) -> Arc<FakeDriver> {
    FakeDriver::new(db).with(receiving(vec![step(TAKER, texts(&[TAKEN]))]))
}

/// Verify (9), DR-261: the sending run ended (succeeded; its process is
/// gone) and left one queued run of the receiving workflow; the loop
/// starts it through the driver and it runs.
#[tokio::test]
async fn a_queued_hand_off_run_whose_sender_ended_is_started_by_the_loop() {
    let s = shared();
    let sent = handoff::drive(
        &s.store,
        &sending_to_workflow(step(SENDER, texts(&["sent"])), None, HandOffPayload::Output),
    )
    .await;
    assert_eq!(sent.status, "succeeded");
    assert_eq!(receiver_runs(&s.db)[0].status, "queued");
    let driver = receiver_driver(&s.db);
    let mut l = schedule_loop(
        &s.store,
        &FakeClock::at(CLOCK),
        driver.clone(),
        &no_schedules(),
    );

    tick(&mut l).await;
    driver.settle();

    assert_eq!(driver.calls(), vec![format!("queued:{RECV_WF}")]);
    let got = receiver_runs(&s.db);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].status, "succeeded", "{got:#?}");
    tick(&mut l).await;
    assert_eq!(driver.calls().len(), 1, "nothing left to start");
}

/// Verify (9), DR-262: the sending run waits on a person at a gate after
/// its sending step; its queued receiving run is started by the loop all
/// the same, and the sender keeps waiting.
#[tokio::test]
async fn a_queued_hand_off_run_whose_sender_waits_on_a_person_is_started_by_the_loop() {
    let s = shared();
    let sent = handoff::drive(
        &s.store,
        &sending_to_workflow(
            step(SENDER, texts(&["sent"])),
            Some(gate("after", never())),
            HandOffPayload::Output,
        ),
    )
    .await;
    assert_eq!(sent.status, "waiting_human");
    let driver = receiver_driver(&s.db);
    let mut l = schedule_loop(
        &s.store,
        &FakeClock::at(CLOCK),
        driver.clone(),
        &no_schedules(),
    );

    tick(&mut l).await;
    driver.settle();

    assert_eq!(receiver_runs(&s.db)[0].status, "succeeded");
    let r = Reader::open(&s.db).unwrap();
    assert_eq!(r.run(&sent.run_id).unwrap().unwrap().status, "running");
    assert!(
        r.inbox_item(sent.item.as_deref().unwrap())
            .unwrap()
            .unwrap()
            .status
            == "open"
    );
}

/// DR-261: the sender was killed after its sending commit and before the
/// delivery: the loop delivers it (once), then starts the queued run.
#[tokio::test]
async fn a_pending_delivery_of_a_killed_sender_is_delivered_and_started_by_the_loop() {
    let s = shared();
    let plan = sending_to_workflow(
        step(SENDER, texts(&["sent"])),
        Some(step("after", hangs())),
        HandOffPayload::Output,
    );
    kill_on(&s.db, &plan, |r| !r.pending_hand_offs().unwrap().is_empty()).await;
    assert!(receiver_runs(&s.db).is_empty());
    let driver = receiver_driver(&s.db);
    let mut l = schedule_loop(
        &s.store,
        &FakeClock::at(CLOCK),
        driver.clone(),
        &no_schedules(),
    );

    tick(&mut l).await;
    driver.settle();

    let got = receiver_runs(&s.db);
    assert_eq!(got.len(), 1, "{got:#?}");
    assert_eq!(got[0].status, "succeeded");
    assert!(
        Reader::open(&s.db)
            .unwrap()
            .pending_hand_offs()
            .unwrap()
            .is_empty()
    );
}

// ------------------------------------------------------------ stop

/// The serve holder's start time in its lock record.
const STARTED: &str = "2026-12-14T11:00:00.000Z";

/// A runtime folder with a lock file (the stop request's owner check reads
/// it).
fn runtime(dir: &Path) -> RuntimeLayout {
    let rt = dir.join("rt");
    std::fs::create_dir_all(&rt).unwrap();
    let layout = RuntimeLayout::at(rt);
    std::fs::write(layout.lock(), b"").unwrap();
    layout
}

/// Story 12.26: a driver whose first start takes a while, as a Source's
/// checks do; `meanwhile` lands during it, and it answers what that gives.
struct SlowStart<F> {
    meanwhile: F,
    starts: Mutex<Vec<String>>,
}

impl<F> RunDriver for SlowStart<F>
where
    F: Fn() -> BoxFuture<Result<RunStarted, RunDriverError>> + Send + Sync,
{
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        let RunStartRequest::Scheduled { workflow, .. } = request else {
            panic!("{request:?}");
        };
        self.starts.lock().unwrap().push(workflow);
        (self.meanwhile)()
    }
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        panic!("a run of {workflow} was queued")
    }
    fn driving(&self) -> Vec<String> {
        Vec::new()
    }
    fn cancel_all(&self) {}
}

const SLOW: &str = "source:slow";

/// `agentic stop` in a terminal while a start gets ready is taken then, not
/// at the next tick: the start sees it, and nothing else of the tick starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_request_is_taken_while_a_start_gets_ready() {
    let s = shared();
    let layout = runtime(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(SLOW, 0, TUESDAY_8), spec(WF, 0, TUESDAY_8)]);
    let (store, asked) = (s.store.clone(), layout.clone());
    let driver = Arc::new(SlowStart {
        meanwhile: move || {
            let request = StopRequest {
                pid: std::process::id(),
                started_at: STARTED.into(),
                runs: vec![],
                nonce: "nonce-test-2".into(),
            };
            am_store::write_stop_request(&asked, &request).unwrap();
            let store = store.clone();
            Box::pin(async move {
                for _ in 0..500 {
                    if store.reader().unwrap().global_stop().unwrap().is_some() {
                        return Err(RunDriverError::stopped());
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Ok(RunStarted::Started {
                    run_id: am_store::new_id(),
                })
            }) as BoxFuture<_>
        },
        starts: Mutex::default(),
    });
    let watch = StopWatch {
        layout,
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    let mut l = watched_loop(&s.store, &clock, driver.clone(), &config, watch);
    tick(&mut l).await;
    for workflow in [SLOW, WF] {
        resume_trigger(&s.store, &entry(&s.db, workflow, 0).id, MONDAY);
    }
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    assert!(l.held(), "the stop was not taken during the start");
    assert_eq!(*driver.starts.lock().unwrap(), [SLOW]);
    assert_eq!(entry(&s.db, SLOW, 0).last_fired, None);
}

/// The same stop when its flag cannot be written: no Source could read it,
/// so the loop itself ends the start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cannot_be_written_ends_a_sources_start() {
    let s = shared();
    let layout = runtime(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(SLOW, 0, TUESDAY_8)]);
    let asked = layout.clone();
    let driver = Arc::new(SlowStart {
        meanwhile: move || {
            let request = StopRequest {
                pid: std::process::id(),
                started_at: STARTED.into(),
                runs: vec![],
                nonce: "nonce-test-3".into(),
            };
            am_store::write_stop_request(&asked, &request).unwrap();
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(RunStarted::Started {
                    run_id: am_store::new_id(),
                })
            }) as BoxFuture<_>
        },
        starts: Mutex::default(),
    });
    let watch = StopWatch {
        layout,
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    let mut l = watched_loop(&s.store, &clock, driver.clone(), &config, watch);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, SLOW, 0).id, MONDAY);
    rusqlite::Connection::open(&s.db)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        )
        .unwrap();
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    assert!(l.held());
    assert_eq!(entry(&s.db, SLOW, 0).last_fired, None, "it started");
}

/// Story 12.30 (DR-579): what else the loop starts by itself sees a stop
/// that could not be written: a due fire is skipped, a queued run stays where
/// it is, and a pending hand-off is not delivered (story 65: it is
/// cancelled).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cannot_be_written_holds_all_the_loop_starts() {
    let s = shared();
    let layout = runtime(s.dir.path());
    let plan = sending_to_workflow(
        step(SENDER, texts(&["sent"])),
        Some(step("after", hangs())),
        HandOffPayload::Output,
    );
    kill_on(&s.db, &plan, |r| !r.pending_hand_offs().unwrap().is_empty()).await;
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let watch = StopWatch {
        layout: layout.clone(),
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    let mut l = watched_loop(&s.store, &clock, driver.clone(), &config, watch);
    rusqlite::Connection::open(&s.db)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        )
        .unwrap();
    let request = StopRequest {
        pid: std::process::id(),
        started_at: STARTED.into(),
        runs: vec![],
        nonce: "nonce-test-4".into(),
    };
    am_store::write_stop_request(&layout, &request).unwrap();
    tick(&mut l).await;
    assert!(l.unsaved_stop().holds());
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    // Of a workflow with no other run, so that only the hold keeps it queued.
    let queued = am_store::new_id();
    let queue = WriteCommand::QueueRun {
        run_id: queued.clone(),
        workflow: "idle".into(),
        origin: "manual".into(),
    };
    s.store.writer().exec(owner(), queue).unwrap();

    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    clock.set("2026-12-15T08:00:01Z");
    tick(&mut l).await;
    driver.settle();
    assert_eq!(driver.calls(), ["cancel_all"]);
    assert_eq!(skips(&s.db).len(), 1, "the due fire is skipped");
    let r = Reader::open(&s.db).unwrap();
    assert_eq!(r.run(&queued).unwrap().unwrap().status, "queued");
    assert!(r.pending_hand_offs().unwrap().is_empty());
    assert!(receiver_runs(&s.db).is_empty(), "it was delivered");
}

/// Story 12.32 (DR-589): the log names `agentic stop --release` only for a
/// hold that it ends. After a stop that could not be written only a restart
/// ends it, also once a later stop is written.
#[tokio::test]
async fn the_log_of_a_stop_that_cannot_be_written_names_no_release() {
    let logs = capture();
    let s = shared();
    let layout = runtime(s.dir.path());
    let watch = StopWatch {
        layout: layout.clone(),
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    let driver = FakeDriver::new(&s.db);
    let clock = FakeClock::at(MONDAY);
    let mut l = watched_loop(&s.store, &clock, driver, &no_schedules(), watch);
    let stop = |nonce: &str| {
        let request = StopRequest {
            pid: std::process::id(),
            started_at: STARTED.into(),
            runs: vec![],
            nonce: nonce.into(),
        };
        am_store::write_stop_request(&layout, &request).unwrap();
    };
    let releases = || -> Vec<String> {
        let text = logs.text();
        let named = text.lines().filter(|l| l.contains("--release"));
        named.map(str::to_string).collect()
    };
    let db = rusqlite::Connection::open(&s.db).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    )
    .unwrap();
    stop("nonce-test-5");
    tick(&mut l).await;
    assert!(l.unsaved_stop().holds());
    assert_eq!(releases(), Vec::<String>::new());

    db.execute_batch("DROP TRIGGER no_stop").unwrap();
    stop("nonce-test-6");
    tick(&mut l).await;
    let both = releases();
    assert_eq!(both.len(), 1, "{both:#?}");
    assert!(both[0].contains("restart"), "{both:#?}");
}

/// Paused and resumed meanwhile: the paused time is not caught up.
#[tokio::test]
async fn a_schedule_resumed_while_an_earlier_start_gets_ready_does_not_fire() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(SLOW, 0, TUESDAY_8), spec(WF, 0, TUESDAY_8)]);
    let (store, db) = (s.store.clone(), s.db.clone());
    let driver = Arc::new(SlowStart {
        meanwhile: move || {
            let id = entry(&db, WF, 0).id;
            if entry(&db, WF, 0).next_fire.as_deref() < Some("2026-12-16") {
                am_engine::scheduler::pause_trigger(&store, owner(), &id).unwrap();
                resume_trigger(&store, &id, "2026-12-15T08:00:01Z");
            }
            Box::pin(async {
                Ok(RunStarted::Started {
                    run_id: am_store::new_id(),
                })
            }) as BoxFuture<_>
        },
        starts: Mutex::default(),
    });
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    for workflow in [SLOW, WF] {
        resume_trigger(&s.store, &entry(&s.db, workflow, 0).id, MONDAY);
    }
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    assert_eq!(*driver.starts.lock().unwrap(), [SLOW]);
    assert_eq!(entry(&s.db, WF, 0).last_fired, None);
}

/// A schedule paused while an earlier start of the same tick got ready does
/// not fire.
#[tokio::test]
async fn a_schedule_paused_while_an_earlier_start_gets_ready_does_not_fire() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(SLOW, 0, TUESDAY_8), spec(WF, 0, TUESDAY_8)]);
    let (store, db) = (s.store.clone(), s.db.clone());
    let driver = Arc::new(SlowStart {
        meanwhile: move || {
            let id = entry(&db, WF, 0).id;
            am_engine::scheduler::pause_trigger(&store, owner(), &id).unwrap();
            Box::pin(async {
                Ok(RunStarted::Started {
                    run_id: am_store::new_id(),
                })
            }) as BoxFuture<_>
        },
        starts: Mutex::default(),
    });
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    for workflow in [SLOW, WF] {
        resume_trigger(&s.store, &entry(&s.db, workflow, 0).id, MONDAY);
    }
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    assert_eq!(*driver.starts.lock().unwrap(), [SLOW]);
    assert_eq!(entry(&s.db, WF, 0).last_fired, None);
}

/// Matrix "Stop request": `agentic stop` against the serve holder writes
/// the stop request for this process; the loop takes it, persists the
/// global stop flag as the owner (story 4.4, AD-20: with the request's
/// nonce), pauses the schedule with reason stop, cancels the run it drives
/// at a safe point, and then starts nothing: a schedule resumed in the hold
/// has its due fire skipped (audited, its next fire moved on, never caught
/// up) and a queued run stays queued. Story 4.4: a new loop (a restart) is
/// still held; only the owner's release lets the queued run start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_request_cancels_the_driven_run_and_holds_the_loop_until_release() {
    let s = shared();
    let layout = runtime(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(hanging()));
    let watch = || StopWatch {
        layout: layout.clone(),
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    let mut l = watched_loop(&s.store, &clock, driver.clone(), &config, watch());
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    resume_trigger(&s.store, &id, MONDAY);
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    let run = runs_of(&s.db, WF)[0].id.clone();
    let queued = am_store::new_id();
    s.store
        .writer()
        .exec(
            owner(),
            WriteCommand::QueueRun {
                run_id: queued.clone(),
                workflow: WF.into(),
                origin: "manual".into(),
            },
        )
        .unwrap();

    am_store::write_stop_request(
        &layout,
        &StopRequest {
            pid: std::process::id(),
            started_at: STARTED.into(),
            runs: vec![run.clone()],
            nonce: "nonce-test-1".into(),
        },
    )
    .unwrap();
    clock.set("2026-12-15T08:00:02Z");
    tick(&mut l).await;
    driver.settle();

    assert!(l.held(), "the loop holds after the stop");
    assert!(driver.calls().contains(&"cancel_all".to_string()));
    let r = Reader::open(&s.db).unwrap();
    assert_eq!(r.run(&run).unwrap().unwrap().status, "cancelled");
    // Story 4.4: the flag is persisted as the owner, with the nonce, and
    // the schedule is paused with reason stop.
    let flag = r.global_stop().unwrap().expect("the flag is persisted");
    assert_eq!(flag.nonce.as_deref(), Some("nonce-test-1"));
    assert!(flag.set_by.contains("human"), "{}", flag.set_by);
    assert_eq!(r.trigger(&id).unwrap().unwrap().state, "paused:stop");
    drop(r);
    // A person resumes the schedule in the hold: shown active, still held.
    resume_trigger(&s.store, &id, "2026-12-15T08:00:02Z");

    clock.set("2026-12-22T08:00:00Z");
    tick(&mut l).await;
    clock.set("2026-12-22T09:00:00Z");
    tick(&mut l).await;
    let starts: Vec<String> = driver
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("start:") || c.starts_with("queued:"))
        .collect();
    assert_eq!(
        starts,
        vec![format!("start:{WF}")],
        "nothing started in the hold"
    );
    assert_eq!(
        Reader::open(&s.db)
            .unwrap()
            .run(&queued)
            .unwrap()
            .unwrap()
            .status,
        "queued"
    );
    assert!(
        skips(&s.db).iter().any(|e| e["target"] == id.as_str()),
        "the held fire is audited"
    );
    assert_eq!(entry(&s.db, WF, 0).next_fire.as_deref(), Some(THIRD_FIRE));

    // Story 4.4: a restart is still held: nothing starts.
    let driver2 = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut fresh = watched_loop(&s.store, &clock, driver2.clone(), &config, watch());
    tick(&mut fresh).await;
    driver2.settle();
    assert!(fresh.held(), "the flag holds across a restart");
    assert!(driver2.calls().is_empty(), "{:?}", driver2.calls());
    // The owner's release: the loop then starts the queued run (no
    // catch-up of the held fire).
    am_engine::scheduler::release_stop(&s.store, owner(), clock.now()).unwrap();
    tick(&mut fresh).await;
    driver2.settle();
    assert!(!fresh.held());
    assert_eq!(driver2.calls(), vec![format!("queued:{WF}")]);
}

// ------------------------------------------------------------ story 46

/// Epic connectors-sources story 46's rig: `agentic serve`'s loop, and in the
/// queue of the receiving workflow, behind a run of it that goes on, one run
/// that a hand-off made and then one that a person queued.
struct HandedOff {
    s: Shared,
    layout: RuntimeLayout,
    clock: Arc<FakeClock>,
    driver: Arc<FakeDriver>,
    l: am_engine::scheduler::ScheduleLoop,
    sender: String,
    handed: String,
    mine: String,
    ahead: tokio::task::JoinHandle<()>,
    end_ahead: tokio_util::sync::CancellationToken,
}

fn serving(
    store: &Arc<am_store::Store>,
    clock: &Arc<FakeClock>,
    driver: &Arc<FakeDriver>,
    layout: &RuntimeLayout,
) -> am_engine::scheduler::ScheduleLoop {
    let watch = StopWatch {
        layout: layout.clone(),
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    watched_loop(store, clock, driver.clone(), &no_schedules(), watch)
}

/// `agentic stop`, which the loop takes at this tick.
async fn ask_to_stop(layout: &RuntimeLayout, l: &mut am_engine::scheduler::ScheduleLoop) {
    let request = StopRequest {
        pid: std::process::id(),
        started_at: STARTED.into(),
        runs: vec![],
        nonce: "nonce-test-46".into(),
    };
    am_store::write_stop_request(layout, &request).unwrap();
    tick(l).await;
    assert!(l.held());
}

async fn a_hand_offs_run_behind_another() -> HandedOff {
    let s = shared();
    let layout = runtime(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let end_ahead = tokio_util::sync::CancellationToken::new();
    let ahead = {
        let (db, cancel) = (s.db.clone(), end_ahead.clone());
        let plan = receiving(vec![step(TAKER, hanging())]);
        tokio::spawn(async move {
            let store = am_store::Store::open(&db).unwrap();
            am_engine::run::run_plan(&store, owner(), "manual", &plan, cancel)
                .await
                .unwrap();
        })
    };
    while receiver_runs(&s.db).is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let sent = handoff::drive(
        &s.store,
        &sending_to_workflow(step(SENDER, texts(&["sent"])), None, HandOffPayload::Output),
    )
    .await;
    let handed = receiver_runs(&s.db)
        .into_iter()
        .find(|r| r.status == "queued")
        .expect("the hand-off queued its run")
        .id;
    let mine = am_store::new_id();
    let queue = WriteCommand::QueueRun {
        run_id: mine.clone(),
        workflow: RECV_WF.into(),
        origin: "manual".into(),
    };
    s.store.writer().exec(owner(), queue).unwrap();
    let driver = receiver_driver(&s.db);
    let mut l = serving(&s.store, &clock, &driver, &layout);
    tick(&mut l).await;
    assert!(driver.calls().is_empty(), "both wait behind the first run");
    HandedOff {
        s,
        layout,
        clock,
        driver,
        l,
        sender: sent.run_id,
        handed,
        mine,
        ahead,
        end_ahead,
    }
}

impl HandedOff {
    fn sql(&self, text: &str) {
        let db = rusqlite::Connection::open(&self.s.db).unwrap();
        db.execute_batch(text).unwrap();
    }

    fn status(&self, run: &str) -> String {
        let r = Reader::open(&self.s.db).unwrap();
        r.run(run).unwrap().unwrap().status
    }

    /// `agentic stop`, which the loop takes at this tick.
    async fn stop(&mut self) {
        ask_to_stop(&self.layout, &mut self.l).await;
    }

    /// The same, with neither its flag nor any cancel written.
    async fn stop_unsaved(&mut self) {
        self.sql(
            "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;
             CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        );
        self.stop().await;
        assert!(self.l.unsaved_stop().holds());
        assert_eq!(self.status(&self.handed), "queued");
    }

    fn writes_work_again(&self) {
        self.sql("DROP TRIGGER no_cancel; DROP TRIGGER no_stop");
    }

    async fn seconds(&mut self, n: u32) {
        for _ in 0..n {
            self.clock.advance(jiff::SignedDuration::from_secs(1));
            tick(&mut self.l).await;
        }
    }

    /// The run ahead ends, so that the queue of its workflow moves on.
    async fn the_run_ahead_ends(&mut self) {
        self.end_ahead.cancel();
        (&mut self.ahead).await.unwrap();
    }

    /// Cancelled once, by the person; never started; its delivery and its
    /// payload are as they were, and made no other run.
    fn is_cancelled_by_the_person(&self, delivery: &am_store::DeliveryRow) {
        assert_eq!(self.status(&self.handed), "cancelled");
        let mut ended = journal(&self.s.db).entries("run.finished");
        ended.retain(|e| e["target"] == self.handed.as_str());
        assert_eq!(ended.len(), 1, "{ended:#?}");
        assert_eq!(ended[0]["args"]["reason"], "stopped", "{}", ended[0]);
        assert_eq!(ended[0]["actor"], serde_json::to_value(owner()).unwrap());
        let r = Reader::open(&self.s.db).unwrap();
        assert!(r.steps(&self.handed).unwrap().is_empty());
        assert_eq!(self.delivery(), *delivery);
        assert_eq!(receiver_runs(&self.s.db).len(), 3);
    }

    fn delivery(&self) -> am_store::DeliveryRow {
        handoff::delivery_from(&self.s.db, &self.sender, SENDER)
    }
}

/// Story 46 (DR-628; AD-20; owner, 2027-01-01): a run that a hand-off made
/// waits in the queue behind another one. Stop everything cancels it with its
/// audit entry, and it does not start after the release; the run that a
/// person queued does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_hand_off_run_is_cancelled_by_a_stop_and_does_not_start_after_the_release() {
    let mut h = a_hand_offs_run_behind_another().await;
    let delivery = h.delivery();

    h.stop().await;
    h.the_run_ahead_ends().await;
    h.seconds(3).await;
    assert_eq!(h.driver.calls(), ["cancel_all"], "nothing starts in it");
    am_engine::scheduler::release_stop(&h.s.store, owner(), h.clock.now()).unwrap();
    for _ in 0..3 {
        h.seconds(1).await;
        h.driver.settle();
    }

    let started = Reader::open(&h.s.db).unwrap().steps(&h.handed).unwrap();
    assert!(
        started.is_empty(),
        "the hand-off's run started after the release: {started:#?}"
    );
    h.is_cancelled_by_the_person(&delivery);
    assert_eq!(h.status(&h.mine), "succeeded");
    assert_eq!(h.driver.calls(), ["cancel_all", "queued:wf-recv"]);
}

/// Story 46 with a stop that cannot be saved: the cancel is owed, tried again
/// while the server runs, and made once writes work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cancel_of_a_hand_off_run_is_owed_by_an_unsaved_stop_until_writes_work() {
    let mut h = a_hand_offs_run_behind_another().await;
    let delivery = h.delivery();
    h.stop_unsaved().await;
    h.seconds(12).await;
    assert_eq!(h.status(&h.handed), "queued", "no write can cancel it yet");
    assert!(h.l.unsaved_stop().owes_cancel(), "its cancel is not owed");

    h.writes_work_again();
    h.seconds(5).await;

    h.is_cancelled_by_the_person(&delivery);
    assert!(!h.l.unsaved_stop().owes_cancel());
    assert_eq!(h.status(&h.mine), "queued", "a person's run is left alone");
    h.the_run_ahead_ends().await;
}

/// Story 46: the server ends with that cancel still owed, and writes work
/// again: the run does not start after the restart; the person's does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hand_off_run_queued_before_an_unsaved_stop_does_not_start_after_the_restart() {
    let mut h = a_hand_offs_run_behind_another().await;
    let delivery = h.delivery();
    h.stop_unsaved().await;
    h.writes_work_again();
    h.the_run_ahead_ends().await;

    // The restart: every handle on the store goes, then it is opened anew.
    drop(h.l);
    drop(h.s.store);
    h.s.store = Arc::new(am_store::Store::open(&h.s.db).unwrap());
    h.l = serving(&h.s.store, &h.clock, &h.driver, &h.layout);
    assert!(!h.l.held());
    for _ in 0..3 {
        h.seconds(1).await;
        h.driver.settle();
    }

    let started = Reader::open(&h.s.db).unwrap().steps(&h.handed).unwrap();
    assert!(
        started.is_empty(),
        "the hand-off's run started after the restart: {started:#?}"
    );
    h.is_cancelled_by_the_person(&delivery);
    assert_eq!(h.status(&h.mine), "succeeded");
}

// ------------------------------------------------------------ story 65

/// Epic connectors-sources story 65's rig: `agentic serve`'s loop beside one
/// run of the sending workflow, whose hand-off made no run yet.
struct Undelivered {
    s: Shared,
    layout: RuntimeLayout,
    clock: Arc<FakeClock>,
    driver: Arc<FakeDriver>,
    l: am_engine::scheduler::ScheduleLoop,
    sender: String,
    /// The receiver's model.
    taker: Arc<FakeLlm>,
}

impl Undelivered {
    fn new(s: Shared, sender: String) -> Undelivered {
        let layout = runtime(s.dir.path());
        let clock = FakeClock::at(MONDAY);
        let taker = texts(&[TAKEN]);
        let driver = FakeDriver::new(&s.db).with(receiving(vec![step(TAKER, taker.clone())]));
        let l = serving(&s.store, &clock, &driver, &layout);
        Undelivered {
            s,
            layout,
            clock,
            driver,
            l,
            sender,
            taker,
        }
    }

    /// The run was killed before its one delivery made a run.
    async fn pending() -> Undelivered {
        let s = shared();
        let plan = sending_to_workflow(
            step(SENDER, texts(&["sent"])),
            Some(step("after", hangs())),
            HandOffPayload::Output,
        );
        let sender = kill_on(&s.db, &plan, |r| !r.pending_hand_offs().unwrap().is_empty()).await;
        Undelivered::new(s, sender)
    }

    /// The run was killed while an AI seat was to review its hand-off.
    async fn held_for_an_ai() -> Undelivered {
        let s = shared();
        let sender = kill_on(&s.db, &ai_reviewed(approve(), 2), |r| {
            r.runs().unwrap().iter().any(|run| {
                let sent = r.deliveries_of_run(&run.id).unwrap();
                sent.iter().any(|d| d.review.as_deref() == Some("held"))
            })
        })
        .await;
        Undelivered::new(s, sender)
    }

    fn sql(&self, text: &str) {
        let db = rusqlite::Connection::open(&self.s.db).unwrap();
        db.execute_batch(text).unwrap();
    }

    fn reader(&self) -> Reader {
        Reader::open(&self.s.db).unwrap()
    }

    fn sent(&self) -> am_store::DeliveryRow {
        let mut sent = self.reader().deliveries_of_run(&self.sender).unwrap();
        assert_eq!(sent.len(), 1, "{sent:#?}");
        sent.remove(0)
    }

    fn status(&self) -> String {
        self.reader().run(&self.sender).unwrap().unwrap().status
    }

    async fn stop(&mut self) {
        ask_to_stop(&self.layout, &mut self.l).await;
    }

    /// `agentic stop`, with neither its flag nor any cancel written.
    async fn stop_unsaved(&mut self) {
        self.sql(
            "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;
             CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;
             CREATE TRIGGER no_drop BEFORE UPDATE ON handoff_deliveries WHEN NEW.status = 'cancelled'
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        );
        self.stop().await;
        assert!(self.l.unsaved_stop().holds());
        assert_eq!(self.sent().status, "pending");
    }

    fn writes_work_again(&self) {
        self.sql("DROP TRIGGER no_drop; DROP TRIGGER no_cancel; DROP TRIGGER no_stop");
    }

    async fn seconds(&mut self, n: u32) {
        for _ in 0..n {
            self.clock.advance(jiff::SignedDuration::from_secs(1));
            tick(&mut self.l).await;
            self.driver.settle();
        }
    }

    /// Every handle on the store goes, then it is opened anew.
    fn restart(&mut self) {
        let spare = tempfile::tempdir().unwrap();
        let other = Arc::new(am_store::Store::open(&spare.path().join("state.db")).unwrap());
        self.l = serving(&other, &self.clock, &self.driver, &self.layout);
        self.s.store = other;
        self.s.store = Arc::new(am_store::Store::open(&self.s.db).unwrap());
        self.l = serving(&self.s.store, &self.clock, &self.driver, &self.layout);
        assert!(!self.l.held());
    }

    fn release(&self) {
        am_engine::scheduler::release_stop(&self.s.store, owner(), self.clock.now()).unwrap();
    }

    /// What `agentic resume` and the loop do next: nothing comes of the
    /// hand-off, and no model is called for it.
    async fn nothing_starts(&mut self) {
        assert!(deliver(&self.s.db).is_empty(), "it was delivered");
        self.seconds(3).await;
        let runs = receiver_runs(&self.s.db);
        assert!(runs.is_empty(), "the hand-off made a run: {runs:#?}");
        assert_eq!(self.taker.calls(), 0);
    }

    /// The hand-off is cancelled once, by the person, and its payload kept.
    fn is_cancelled(&self, was: &am_store::DeliveryRow) {
        let mut cancelled = journal(&self.s.db).entries("handoff.cancelled");
        cancelled.retain(|e| e["target"] == was.id.as_str());
        assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
        let entry = &cancelled[0];
        assert_eq!(entry["actor"], serde_json::to_value(owner()).unwrap());
        assert_eq!(entry["args"]["run_id"], self.sender.as_str(), "{entry}");
        let review = was.review.as_ref().map(|_| "cancelled".to_string());
        let want = am_store::DeliveryRow {
            status: "cancelled".into(),
            review,
            ..was.clone()
        };
        assert_eq!(self.sent(), want);
    }
}

/// A run whose output goes into the receiving workflow once an AI seat,
/// which answers `verdict`, approved it.
fn ai_reviewed(verdict: String, max_returns: u32) -> RunPlan {
    with_review(
        plan(vec![step(PRODUCER, drafts())]),
        into_workflow(PRODUCER, HandOffPayload::Output),
        ai_review(PRODUCER, says_in_turn(&[verdict]), max_returns, None),
    )
}

/// Story 65 (DR-648; AD-20; owner: "a stop cancels a hand-off whose delivery
/// is pending"): after the release, `agentic resume` ends the sending run and
/// no run comes of its hand-off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_pending_at_a_stop_makes_no_run_after_the_release() {
    let mut u = Undelivered::pending().await;
    let was = u.sent();

    u.stop().await;
    u.seconds(2).await;
    u.release();
    let again = sending_to_workflow(
        step(SENDER, texts(&["sent"])),
        Some(step("after", texts(&["done"]))),
        HandOffPayload::Output,
    );
    let ended = handoff::resume(&u.s.db, &u.sender, &again).await;

    assert_eq!(ended.status, "succeeded", "{ended:?}");
    u.nothing_starts().await;
    u.is_cancelled(&was);
}

/// Story 65 with a stop that cannot be saved: the cancel is owed until writes
/// work, and is made without a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cancel_of_a_pending_delivery_is_owed_by_an_unsaved_stop() {
    let mut u = Undelivered::pending().await;
    let was = u.sent();
    u.stop_unsaved().await;
    u.seconds(6).await;
    assert!(u.l.unsaved_stop().owes_cancel(), "its cancel is not owed");

    u.writes_work_again();
    u.seconds(5).await;

    assert!(!u.l.unsaved_stop().owes_cancel());
    u.is_cancelled(&was);
    u.restart();
    u.nothing_starts().await;
}

/// Story 65: the server ends with that cancel still owed, and writes work
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_pending_at_an_unsaved_stop_makes_no_run_after_the_restart() {
    let mut u = Undelivered::pending().await;
    let was = u.sent();
    u.stop_unsaved().await;
    u.writes_work_again();

    u.restart();

    u.nothing_starts().await;
    u.is_cancelled(&was);
}

/// Story 65, option B (owner, 2027-01-02): Stop everything through the server
/// also cancels an interrupted run whose hand-off is held for an AI review;
/// after the release `agentic resume` finds nothing to restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_run_held_for_an_ai_review_is_cancelled_by_a_stop_through_the_server() {
    let mut u = Undelivered::held_for_an_ai().await;
    let was = u.sent();

    u.stop().await;
    u.release();

    assert_eq!(u.status(), "cancelled");
    let left = u.reader().interrupted_runs().unwrap();
    assert!(left.is_empty(), "`agentic resume` restarts {left:#?}");
    u.nothing_starts().await;
    u.is_cancelled(&was);
}

/// Option B with a stop that cannot be saved: owed for longer than the loop
/// itself tries, and made once writes work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cancel_of_a_run_held_for_an_ai_review_is_owed_by_an_unsaved_stop() {
    let mut u = Undelivered::held_for_an_ai().await;
    let was = u.sent();
    u.stop_unsaved().await;
    u.seconds(12).await;
    assert_ne!(u.status(), "cancelled", "no write can cancel it yet");
    assert!(u.l.unsaved_stop().owes_cancel(), "its cancel is not owed");

    u.writes_work_again();
    u.seconds(5).await;

    assert_eq!(u.status(), "cancelled");
    assert!(!u.l.unsaved_stop().owes_cancel());
    u.is_cancelled(&was);
}

/// Option B: the server ends with that cancel still owed, and writes work
/// again: `agentic resume` finds nothing to restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_held_for_an_ai_review_at_an_unsaved_stop_is_cancelled_by_the_restart() {
    let mut u = Undelivered::held_for_an_ai().await;
    let was = u.sent();
    u.stop_unsaved().await;
    u.writes_work_again();

    u.restart();

    assert_eq!(u.status(), "cancelled");
    assert!(u.reader().interrupted_runs().unwrap().is_empty());
    u.nothing_starts().await;
    u.is_cancelled(&was);
}

/// Story 65: a run that was at work at the stop ends its AI review after it:
/// the hand-off that this approves is cancelled in the approval's own commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hand_off_an_ai_approves_after_the_stop_is_never_delivered() {
    let s = shared();
    let stopper = am_store::Store::open(&s.db).unwrap();
    let (db, pending) = (s.db.clone(), Arc::new(Mutex::new(Vec::new())));
    let seen = pending.clone();
    let probe: am_engine::run::CommitProbe = Arc::new(move |_n: u64| {
        let r = Reader::open(&db).unwrap();
        seen.lock()
            .unwrap()
            .push(r.pending_hand_offs().unwrap().len());
        let run = &r.runs().unwrap()[0].id;
        let sent = r.deliveries_of_run(run).unwrap();
        if sent.iter().any(|d| d.review.as_deref() == Some("held"))
            && r.global_stop().unwrap().is_none()
        {
            let stop = WriteCommand::SetGlobalStop { nonce: None };
            stopper.writer().exec(owner(), stop).unwrap();
        }
    });
    let ended = am_engine::run::run_plan_probed(
        &s.store,
        owner(),
        "manual",
        &ai_reviewed(approve(), 2),
        tokio_util::sync::CancellationToken::new(),
        None,
        probe,
    )
    .await
    .unwrap();

    let mut u = Undelivered::new(s, ended.run_id.clone());
    assert!(u.reader().global_stop().unwrap().is_some(), "no stop");
    let verdicts = verdicts(&u.s.db, &ended.run_id);
    assert_eq!(verdicts.len(), 1, "the review did not end: {ended:?}");
    assert_eq!(u.sent().status, "cancelled");
    let pending = pending.lock().unwrap().clone();
    assert!(pending.iter().all(|n| *n == 0), "{pending:?}");
    u.release();
    u.nothing_starts().await;
}

/// Option B stops at what the server drives (its driver stops that at a safe
/// point) and at a hand-off that a person reviews, which an AI review passed
/// on to one is too: both stay as they are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_driven_run_and_one_passed_on_to_a_person_are_not_cancelled_as_interrupted() {
    let mut u = Undelivered::held_for_an_ai().await;
    u.driver.claim(&u.sender);
    let was = (u.status(), u.sent());
    u.stop().await;
    assert_eq!((u.status(), u.sent()), was, "the driver's to stop");

    let s = shared();
    let asked = handoff::drive(&s.store, &ai_reviewed(returned("Not yet."), 0)).await;
    assert!(asked.item.is_some(), "no person was asked: {asked:?}");
    let mut u = Undelivered::new(s, asked.run_id);
    let was = (u.status(), u.sent());
    u.stop().await;
    assert_eq!((u.status(), u.sent()), was, "a person's to decide");
}
