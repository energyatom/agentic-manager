//! Epic 3 story 14, parallelism (AD-19, AD-40 "Parallelism"; matrix rows 16
//! to 18; plan F21 to F23): branches run concurrently up to `max_parallel`
//! (4 when absent), and each call still waits on its Account's limiter
//! (a local Account takes one call at a time).
//!
//! Each branch's model is a [`Timed`] provider on its own Account id that
//! records when each call started and ended (paused tokio time: the FakeLlm
//! delays advance it). The rig is `support/fanout.rs`. Written before the
//! run graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;
use std::time::Duration;

use am_engine::run::StepPlan;
use fanout::*;
use support::*;
use tokio::time::Instant;

const WORK: Duration = Duration::from_secs(5);

/// F21 (row 18): three branches on three different Accounts: their calls
/// overlap in time (each starts before any ends), and the run takes about
/// one call's time, not three.
#[tokio::test(start_paused = true)]
async fn branch_calls_on_different_accounts_overlap_in_time() {
    let p = project();
    let models: Vec<Arc<Timed>> = SEATS
        .iter()
        .enumerate()
        .map(|(i, s)| Timed::new(&format!("local-{i}"), slow(&says(s), WORK)))
        .collect();
    let plan = three(
        [models[0].clone(), models[1].clone(), models[2].clone()],
        all(&SEATS),
        answers(GATHERED),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let spans = spans_of(&models.iter().collect::<Vec<_>>());
    assert_eq!(spans.len(), 3);
    let first_end = spans.iter().map(|s| s.ended.unwrap()).min().unwrap();
    assert!(
        spans.iter().all(|s| s.started < first_end),
        "every call started before any ended: {spans:?}"
    );
    assert_eq!(most_at_once(&spans), 3);
    assert!(Instant::now() - t0 < WORK * 2, "about one call's time");
}

/// F22 (row 17): three branches on one local Account (one call at a time,
/// AD-19): their calls never overlap; each starts only after the one before
/// ended; the run takes three calls' time; all succeed.
#[tokio::test(start_paused = true)]
async fn three_branches_on_one_account_respect_its_concurrency_limit() {
    let p = project();
    let models: Vec<Arc<Timed>> = SEATS
        .iter()
        .map(|s| Timed::new("local-shared", slow(&says(s), WORK)))
        .collect();
    let plan = three(
        [models[0].clone(), models[1].clone(), models[2].clone()],
        all(&SEATS),
        answers(GATHERED),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let spans = spans_of(&models.iter().collect::<Vec<_>>());
    assert_eq!(spans.len(), 3);
    for pair in spans.windows(2) {
        assert!(
            pair[1].started >= pair[0].ended.unwrap(),
            "the calls never overlap: {spans:?}"
        );
    }
    assert_eq!(most_at_once(&spans), 1);
    assert!(Instant::now() - t0 >= WORK * 3);
}

/// F23 (row 16): four branches on four Accounts with `max_parallel: 2`: at
/// most two branches are `running` at once (in the journal at each call,
/// and by the calls' spans), the others start as permits free; the run
/// takes two rounds.
#[tokio::test(start_paused = true)]
async fn max_parallel_bounds_the_branches_running_at_once() {
    let p = project();
    let models: Vec<Arc<Timed>> = FOUR
        .iter()
        .enumerate()
        .map(|(i, s)| Timed::watching(&format!("local-{i}"), slow(&says(s), WORK), &p.db))
        .collect();
    let branches: Vec<StepPlan> = FOUR
        .iter()
        .zip(&models)
        .map(|(seat, m)| branch(seat, m.clone()))
        .collect();
    let plan = fan_plan(branches, 2, Some((all(&FOUR), fan_in(answers(GATHERED)))));
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let spans = spans_of(&models.iter().collect::<Vec<_>>());
    assert_eq!(spans.len(), 4);
    assert_eq!(most_at_once(&spans), 2, "{spans:?}");
    assert!(
        spans.iter().all(|s| s.running <= 2),
        "never more than two branches running: {spans:?}"
    );
    assert!(Instant::now() - t0 >= WORK * 2, "two rounds");
    let j = journal(&p.db);
    for seat in FOUR {
        assert_eq!(branch_row(&j, seat).status, "succeeded", "{seat}");
    }
}
