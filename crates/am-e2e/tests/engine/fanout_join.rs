//! Epic 3 story 14, the join (AD-8, AD-9, AD-20, AD-27, AD-40; matrix
//! rows 1 to 5 and 8; plan F01 to F05): the fan-in waits in
//! `waiting_branches` and starts only when its join holds, decided from
//! committed branch rows; a quorum or a timeout cancels the branches it no
//! longer waits for at their safe point (`cancelled_at_join`, each call
//! settled by the owner's rule, Q2); the fan-in's prompt holds each finished
//! branch output labelled `branch:<seat>` in declared order, and each
//! missing branch as a fixed line in the step slot (Q3).
//!
//! The rig is `support/fanout.rs` (generic ids, one script per seat). Paused
//! tokio time for the timeouts; FakeLlm only. Written before the run graph
//! exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;
use std::time::Duration;

use am_domain::{InboxKind, LlmProvider, Part};
use am_engine::run::{BranchFailure, JoinPlan, JoinWait, MissingReason, RunPlan, run_plan};
use fanout::*;
use support::*;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// F01 (row 1; AD-40, AD-27): with every branch answering, the fan-in's
/// model is called only after the third branch committed `succeeded` (its
/// journal at that moment shows all three, and the fan-in started after the
/// last branch finished); its journaled prompt and its request hold
/// `branch:seat-one`, `branch:seat-two`, `branch:seat-three` in declared
/// order, each a trusted part with that branch's output; the run succeeds.
/// Each branch ran on its own seat with the shared instruction.
#[tokio::test]
async fn the_fan_in_starts_after_all_three_branches_and_reads_them_labelled_in_declared_order() {
    let p = project();
    let models: Vec<Arc<am_testkit::FakeLlm>> = SEATS.iter().map(|s| answers(&says(s))).collect();
    let spy = Spy::new(&p.db, answers(GATHERED));
    let plan = three(
        [models[0].clone(), models[1].clone(), models[2].clone()],
        all(&SEATS),
        spy.clone(),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let seen = spy.seen();
    assert_eq!(seen.len(), 1, "the fan-in is called once");
    for seat in SEATS {
        assert_eq!(
            branch_row(&seen[0], seat).status,
            "succeeded",
            "{seat} committed before the fan-in's call"
        );
    }
    let j = journal(&p.db);
    let gather = gather_row(&j);
    assert_eq!(gather.status, "succeeded");
    let last_branch_end = SEATS
        .iter()
        .map(|s| branch_row(&j, s).finished_at.unwrap())
        .max()
        .unwrap();
    // Story 4.23 (AD-27 *Today line*): `started_at` is the run's clock
    // (FakeClock here), so the order is read on the writer's clock, as
    // `finished_at` is (`Reader::start_write_of`).
    let gather_start = p
        .store
        .reader()
        .unwrap()
        .start_write_of(&gather.id)
        .unwrap()
        .unwrap();
    assert!(
        gather_start >= last_branch_end,
        "the fan-in started after the last branch finished: {:#?}",
        j.steps
    );
    assert_eq!(
        branch_labels(&j, &gather.id),
        SEATS
            .iter()
            .map(|s| format!("branch:{s}"))
            .collect::<Vec<_>>(),
        "labelled in declared order"
    );
    assert!(
        missing_lines(&j, &gather.id).is_empty(),
        "nothing is missing"
    );
    let request = &spy.requests()[0];
    let parts = user_parts(request);
    let order: Vec<String> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Trusted(t) if t.label().starts_with("branch:") => Some(t.label().to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(
        order,
        SEATS
            .iter()
            .map(|s| format!("branch:{s}"))
            .collect::<Vec<_>>()
    );
    for seat in SEATS {
        assert_eq!(
            trusted(&parts, &format!("branch:{seat}")).text(),
            says(seat)
        );
    }
    for (seat, model) in SEATS.iter().zip(&models) {
        assert_eq!(model.calls(), 1, "{seat} called once");
        let req = &model.requests()[0];
        assert!(
            carriers(req, &instruction_of(FAN)).len() == 1,
            "{seat} got the shared instruction"
        );
        assert!(
            carriers(req, &format!("You are the seat {seat}.")).len() == 1,
            "{seat} ran as its own seat"
        );
        assert_eq!(branch_row(&j, seat).attempt, 1);
    }
    assert_eq!(j.runs[0].status, "succeeded");
}

/// F2 (row 2; owner Q2): quorum 2 of 3 with `seat-three` hanging: the join
/// is met when two branches committed; `seat-three` ends `cancelled` with
/// `cancelled_at_join` at its safe point and its call is settled (sent, so
/// never released); the fan-in reads `branch:seat-one` and
/// `branch:seat-two` and lists `branch:seat-three` missing, "cancelled at
/// quorum", in the step slot; no reservation is left open.
#[tokio::test(start_paused = true)]
async fn with_quorum_two_a_hung_branch_ends_cancelled_at_join_with_its_call_settled() {
    let p = project();
    let spy = Spy::new(&p.db, answers(GATHERED));
    let plan = three(
        [answers(&says(SEATS[0])), answers(&says(SEATS[1])), hangs()],
        join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Fail),
        spy.clone(),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert!(
        Instant::now() - t0 < TIMEOUT,
        "met at quorum, not at the timeout"
    );
    let j = journal(&p.db);
    let three = branch_row(&j, SEATS[2]);
    assert_eq!(three.status, "cancelled");
    assert_eq!(three.ended_reason.as_deref(), Some("cancelled_at_join"));
    let calls = j.calls_of(&three.id);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert!(calls[0].settled);
    assert_ne!(calls[0].status, "released", "a sent call is never released");
    for seat in &SEATS[..2] {
        assert_eq!(branch_row(&j, seat).status, "succeeded");
        assert_eq!(branch_row(&j, seat).ended_reason, None);
    }
    let gather = gather_row(&j);
    assert_eq!(gather.status, "succeeded");
    assert_eq!(
        branch_labels(&j, &gather.id),
        vec![
            format!("branch:{}", SEATS[0]),
            format!("branch:{}", SEATS[1])
        ]
    );
    assert_eq!(
        missing_lines(&j, &gather.id),
        vec![missing_line(SEATS[2], MissingReason::CancelledAtQuorum)]
    );
    let parts = user_parts(&spy.requests()[0]);
    assert!(
        !parts
            .iter()
            .any(|p| matches!(p, Part::Trusted(t) if t.label() == format!("branch:{}", SEATS[2]))),
        "the cancelled branch gave no output"
    );
    assert_eq!(j.entries("join.met").len(), 1);
    assert_eq!(j.entries("branch.cancelled_at_join").len(), 1);
    assert_nothing_open(&p.db, &outcome.run_id);
}

/// F3 (rows 3 and 4): every branch hangs past the timeout. Under `fail`,
/// and under `continue` with a quorum not reached: at the deadline the
/// unfinished branches end `cancelled_at_join`, the fan-in `failed`, the
/// run `failed` with one Failure item on the fan-in naming each missing
/// branch "timed out"; the fan-in's model is never called; the deadline
/// was the timeout after the fan-out began (paused time).
#[tokio::test(start_paused = true)]
async fn all_branches_hung_the_timeout_fails_the_run_under_fail_naming_the_missing_branches() {
    // Review round 2 (setup only): the writer's clock follows tokio's paused
    // clock, as the engine's does, since the writer now sets the deadline.
    let (base, start) = (jiff::Timestamp::now(), Instant::now());
    let rt = tokio::runtime::Handle::current();
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        let _in = rt.enter();
        base + jiff::SignedDuration::try_from(Instant::now() - start).unwrap()
    })));
    for (what, wait, need, policy) in [
        ("fail", JoinWait::All, 3, BranchFailure::Fail),
        ("continue", JoinWait::Quorum, 2, BranchFailure::Continue),
    ] {
        let p = project();
        let gather = answers("never");
        let plan = three(
            [hangs(), hangs(), hangs()],
            join_of(&SEATS, wait, need, policy),
            gather.clone(),
        );
        let t0 = Instant::now();

        let outcome = run(&p, &plan).await;

        assert_eq!(outcome.status, "failed", "{what}: {outcome:?}");
        assert!(Instant::now() - t0 >= TIMEOUT, "{what}: at the deadline");
        assert_eq!(gather.calls(), 0, "{what}: the fan-in never runs");
        let j = journal(&p.db);
        for seat in SEATS {
            let b = branch_row(&j, seat);
            assert_eq!(b.status, "cancelled", "{what}: {seat}");
            assert_eq!(
                b.ended_reason.as_deref(),
                Some("cancelled_at_join"),
                "{what}"
            );
        }
        let g = gather_row(&j);
        assert_eq!(g.status, "failed", "{what}");
        assert!(
            g.join_deadline.is_some(),
            "{what}: the deadline was persisted"
        );
        assert_eq!(g.started_at, None, "{what}: the fan-in never started");
        assert_eq!(j.runs[0].status, "failed");
        let failures: Vec<_> = j
            .items
            .iter()
            .filter(|i| i.kind == InboxKind::Failure)
            .collect();
        assert_eq!(
            failures.len(),
            1,
            "{what}: one Failure item: {:#?}",
            j.items
        );
        assert_eq!(
            failures[0].step_run_id.as_deref(),
            Some(&g.id[..]),
            "{what}: on the fan-in"
        );
        for seat in SEATS {
            assert!(
                failures[0].body.words().contains(&format!("branch:{seat}")),
                "{what}: {}",
                failures[0].body.words()
            );
        }
        assert!(
            failures[0].body.words().contains("timed out"),
            "{what}: {}",
            failures[0].body.words()
        );
        assert_eq!(outcome.item.as_deref(), Some(failures[0].id.as_str()));
        assert_nothing_open(&p.db, &outcome.run_id);
    }
}

/// F4 (row 5): every branch hangs under `ask`: at the deadline the
/// branches end `cancelled_at_join` and the fan-in waits (`waiting_human`)
/// on one Question naming each missing branch, offering
/// `continue_with_finished`, `retry_branches` and `fail_run`; the run waits
/// (`waiting_human`) and the fan-in's model is not called.
#[tokio::test(start_paused = true)]
async fn all_branches_hung_the_timeout_raises_a_question_under_ask_naming_the_missing_branches() {
    // Review round 2 (setup only): the writer's clock follows tokio's paused
    // clock, as the engine's does, since the writer now sets the deadline.
    let (base, start) = (jiff::Timestamp::now(), Instant::now());
    let rt = tokio::runtime::Handle::current();
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        let _in = rt.enter();
        base + jiff::SignedDuration::try_from(Instant::now() - start).unwrap()
    })));
    let p = project();
    let gather = answers("never");
    let plan = three(
        [hangs(), hangs(), hangs()],
        join_of(&SEATS, JoinWait::All, 3, BranchFailure::Ask),
        gather.clone(),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(gather.calls(), 0);
    let j = journal(&p.db);
    for seat in SEATS {
        assert_eq!(
            branch_row(&j, seat).ended_reason.as_deref(),
            Some("cancelled_at_join")
        );
    }
    let g = gather_row(&j);
    assert_eq!(g.status, "waiting_human");
    assert_eq!(g.started_at, None);
    let questions: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .collect();
    assert_eq!(questions.len(), 1, "{:#?}", j.items);
    let q = questions[0];
    assert_eq!(q.step_run_id.as_deref(), Some(&g.id[..]));
    assert_eq!(q.status, "open");
    assert_eq!(q.choices, fan_in_choices());
    for seat in SEATS {
        assert!(
            q.body.words().contains(&format!("branch:{seat}")),
            "{}",
            q.body.words()
        );
    }
    assert!(q.body.words().contains("timed out"), "{}", q.body.words());
    assert_eq!(outcome.item.as_deref(), Some(q.id.as_str()));
    assert_eq!(j.runs[0].status, "running", "the run waits on a person");
    assert_nothing_open(&p.db, &outcome.run_id);
}

/// F5 (row 8): `continue` with a quorum of 3 of 3 and `seat-two` failing:
/// succeeded plus unfinished can no longer reach the quorum, so the run
/// fails at once (before the timeout) with one Failure item worded "the
/// quorum can no longer be met"; the branches still running end
/// `cancelled_at_join`.
#[tokio::test(start_paused = true)]
async fn a_quorum_that_can_no_longer_be_met_fails_the_run_under_continue() {
    let p = project();
    let gather = answers("never");
    let models: [Arc<dyn LlmProvider>; 3] = [hangs(), fails(), hangs()];
    let plan = three(
        models,
        join_of(&SEATS, JoinWait::Quorum, 3, BranchFailure::Continue),
        gather.clone(),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert!(
        Instant::now() - t0 < TIMEOUT,
        "at once, not at the deadline"
    );
    assert_eq!(gather.calls(), 0);
    let j = journal(&p.db);
    assert_eq!(branch_row(&j, SEATS[1]).status, "failed");
    for seat in [SEATS[0], SEATS[2]] {
        assert_eq!(
            branch_row(&j, seat).ended_reason.as_deref(),
            Some("cancelled_at_join")
        );
    }
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{:#?}", j.items);
    assert!(
        failures[0]
            .body
            .words()
            .contains("the quorum can no longer be met"),
        "{}",
        failures[0].body.words()
    );
    assert!(
        failures[0]
            .body
            .words()
            .contains(&format!("branch:{}", SEATS[1]))
    );
    assert_eq!(gather_row(&j).status, "failed");
    assert_nothing_open(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ review round 2 (item 2)
//
// Manager triage 2026-12-02, round 2 (the plan's "Round 2"): written
// before the fix and seen failing (the plan's "Round 2 red run").

/// A join timeout short in real time, so the writer's clock (the wall
/// clock) reaches the deadline soon after the engine's clock does.
const SHORT: Duration = Duration::from_millis(300);

/// Round 2, item 2 ("deadline not reached yet" is not a refusal; AD-40,
/// D4): the engine's clock reaches the join deadline before the writer's.
/// Here the run's clock is a day ahead of the wall clock the writer reads,
/// and tokio's paused clock reaches the timeout at once. The writer refuses
/// the timeout while its own deadline has not passed; the engine waits the
/// time left and decides again, never giving up, and the run ends by its
/// policy (`fail`): every branch cut `cancelled_at_join`, the fan-in failed
/// and never run, one Failure item naming each branch "timed out", and no
/// call left open.
#[tokio::test(start_paused = true)]
async fn the_engine_reaching_the_deadline_before_the_writer_waits_and_ends_the_run_by_its_policy() {
    let p = project();
    let gather = answers("never");
    let ahead = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(24))
        .unwrap();
    let plan = RunPlan {
        clock: am_testkit::FakeClock::at(&am_store::ts(ahead)),
        ..three(
            [hangs(), hangs(), hangs()],
            JoinPlan {
                timeout: SHORT,
                ..all(&SEATS)
            },
            gather.clone(),
        )
    };

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run ends by its timeout policy, not on the writer's refusal");

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(gather.calls(), 0, "the fan-in never runs");
    let j = journal(&p.db);
    for seat in SEATS {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "cancelled", "{seat}");
        assert_eq!(
            b.ended_reason.as_deref(),
            Some("cancelled_at_join"),
            "{seat}"
        );
    }
    let g = gather_row(&j);
    assert_eq!(g.status, "failed");
    assert_eq!(g.started_at, None);
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{:#?}", j.items);
    for seat in SEATS {
        assert!(
            failures[0].body.words().contains(&format!("branch:{seat}")),
            "{seat}: {}",
            failures[0].body.words()
        );
    }
    assert!(
        failures[0].body.words().contains("timed out"),
        "{}",
        failures[0].body.words()
    );
    assert_nothing_open(&p.db, &outcome.run_id);
}
