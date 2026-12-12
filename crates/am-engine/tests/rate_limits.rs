//! Epic 3 story 8, rate limits and the circuit breaker (AD-19, AD-40;
//! owner Q3): one registry of limiters and breakers per process
//! (`ExecLimits`, shared by every run through `RunPlan::limits`), keyed by
//! Account id. A local Account takes one call at a time ("three branches on
//! one local server queue there"), any other four; a turn waits on its
//! limiter before it reserves, so no reservation is held while it waits.
//! Five transient failures in a row on an Account, from any runs, open its
//! breaker: the next turn skips the link with no reservation and no ledger
//! row (switch reason `breaker`); after 30 s one probe goes through.
//! Matrix rows 10, 11, 12 and 17.
//!
//! The rig is `tests/common`. Paused tokio time, no network, no real
//! model. Written before the registry exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_engine::run::{RunOutcome, RunPlan, run_plan};
use am_store::LeftReason;
use common::*;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// Every call's `(start, end)` of the given providers, sorted by start.
fn spans(providers: &[&Arc<Scripted>]) -> Vec<(Instant, Instant)> {
    let mut all: Vec<(Instant, Instant)> = providers
        .iter()
        .flat_map(|p| p.seen())
        .map(|s| (s.started, s.ended.expect("the call ended")))
        .collect();
    all.sort();
    all
}

/// Row 11 (AD-19, AD-40): runs R1 and R2 of two workflows in one process,
/// both on `local-ollama` (one call at a time): R2's call starts only after
/// R1's ends; both succeed.
#[tokio::test(start_paused = true)]
async fn two_runs_share_one_local_accounts_concurrency() {
    let p = project();
    let shared = limits_with(Zero);
    let r1 = Scripted::new(
        "local-ollama",
        vec![after(Duration::from_secs(5), ok("one"))],
    );
    let r2 = Scripted::new(
        "local-ollama",
        vec![after(Duration::from_secs(5), ok("two"))],
    );
    let plan_1 = plan_of("wf-one", vec![step(&r1, vec![])], shared.clone());
    let plan_2 = plan_of("wf-two", vec![step(&r2, vec![])], shared.clone());
    let t0 = Instant::now();

    let (a, b) = tokio::join!(run(&p, &plan_1), run(&p, &plan_2));

    assert_eq!(a.status, "succeeded", "{a:?}");
    assert_eq!(b.status, "succeeded", "{b:?}");
    let s = spans(&[&r1, &r2]);
    assert_eq!(s.len(), 2);
    assert!(s[1].0 >= s[0].1, "the calls never overlap: {s:?}");
    assert!(Instant::now() - t0 >= Duration::from_secs(10));
    assert_settled_once(&p.db, &a.run_id);
    assert_settled_once(&p.db, &b.run_id);
}

/// Row 11 and owner Q3: a turn waits on its limiter before it reserves:
/// whenever either run's call is in flight, exactly one call is open in
/// the whole journal (its own), so the waiting run holds no reservation.
#[tokio::test(start_paused = true)]
async fn no_reservation_while_waiting() {
    let p = project();
    let shared = limits_with(Zero);
    let r1 = Scripted::new(
        "local-ollama",
        vec![after(Duration::from_secs(5), ok("one"))],
    );
    let r2 = Scripted::new(
        "local-ollama",
        vec![after(Duration::from_secs(5), ok("two"))],
    );
    let open_seen = Arc::new(Mutex::new(Vec::new()));
    for provider in [&r1, &r2] {
        let db = p.db.clone();
        let seen = open_seen.clone();
        provider.probe(move || seen.lock().unwrap().push(open_calls(&db)));
    }
    let plan_1 = plan_of("wf-one", vec![step(&r1, vec![])], shared.clone());
    let plan_2 = plan_of("wf-two", vec![step(&r2, vec![])], shared.clone());

    let (a, b) = tokio::join!(run(&p, &plan_1), run(&p, &plan_2));

    assert_eq!(
        (a.status.as_str(), b.status.as_str()),
        ("succeeded", "succeeded")
    );
    assert_eq!(
        *open_seen.lock().unwrap(),
        vec![1, 1],
        "only the call in flight is reserved"
    );
}

/// The limit is per Account and per kind: two runs on a cloud Account
/// (four at a time) are not serialised.
#[tokio::test(start_paused = true)]
async fn a_cloud_account_takes_more_than_one_call_at_a_time() {
    let p = project();
    let shared = limits_with(Zero);
    let r1 = Scripted::new("cloud-x", vec![after(Duration::from_secs(5), ok("one"))]);
    let r2 = Scripted::new("cloud-x", vec![after(Duration::from_secs(5), ok("two"))]);
    let price = priced(3_000_000, 15_000_000);
    let plan_1 = plan_of(
        "wf-one",
        vec![step_on("work", &r1, price.clone(), vec![])],
        shared.clone(),
    );
    let plan_2 = plan_of(
        "wf-two",
        vec![step_on("work", &r2, price, vec![])],
        shared.clone(),
    );

    let (a, b) = tokio::join!(run(&p, &plan_1), run(&p, &plan_2));

    assert_eq!(
        (a.status.as_str(), b.status.as_str()),
        ("succeeded", "succeeded")
    );
    let s = spans(&[&r1, &r2]);
    assert!(s[1].0 < s[0].1, "the two calls overlap: {s:?}");
}

/// Two registries are two processes' (AD-19: no limit is shared across
/// processes); a run on its own registry is not held by another's.
#[tokio::test(start_paused = true)]
async fn each_registry_is_its_own_process() {
    let p = project();
    let r1 = Scripted::new(
        "local-ollama",
        vec![after(Duration::from_secs(5), ok("one"))],
    );
    let r2 = Scripted::new(
        "local-ollama",
        vec![after(Duration::from_secs(5), ok("two"))],
    );
    let plan_1 = plan_of("wf-one", vec![step(&r1, vec![])], limits_with(Zero));
    let plan_2 = plan_of("wf-two", vec![step(&r2, vec![])], limits_with(Zero));

    let (a, b) = tokio::join!(run(&p, &plan_1), run(&p, &plan_2));

    assert_eq!(
        (a.status.as_str(), b.status.as_str()),
        ("succeeded", "succeeded")
    );
    let s = spans(&[&r1, &r2]);
    assert!(s[1].0 < s[0].1, "{s:?}");
}

/// Rows 10 and 17: five transient failures in a row on Account A, from
/// two runs, open A's breaker. R1 fails after its three tries; R2's two
/// tries make five, and its next turn skips A (no third try) and switches
/// to B with reason `breaker`. R3, on A then B, skips A with no
/// `model_calls` row and no ledger entry. After 30 s one probe reaches A
/// again and, answering, closes the breaker.
#[tokio::test(start_paused = true)]
async fn breaker_opens_for_every_run_and_half_opens() {
    let p = project();
    let shared = limits_with(Zero);
    let a1 = Scripted::new("acct-a", vec![http(503)]);
    let a2 = Scripted::new("acct-a", vec![http(503)]);
    let a3 = Scripted::new("acct-a", vec![ok("never")]);
    let a4 = Scripted::new("acct-a", vec![ok("the probe")]);
    let a5 = Scripted::new("acct-a", vec![ok("closed again")]);
    let b = Scripted::new("acct-b", vec![ok("from b")]);
    let to_b = || vec![link(&b, "model-b", "Link B", local())];

    let r1 = run(
        &p,
        &plan_of("wf-1", vec![step(&a1, vec![])], shared.clone()),
    )
    .await;
    assert_eq!(r1.status, "failed", "{r1:?}");
    assert_eq!(a1.calls(), 3);

    let r2 = run(
        &p,
        &plan_of("wf-2", vec![step(&a2, to_b())], shared.clone()),
    )
    .await;
    assert_eq!(r2.status, "succeeded", "{r2:?}");
    assert_eq!(a2.calls(), 2, "the fifth failure opens the breaker");
    let j2 = journal(&p.db, &r2.run_id);
    assert_eq!(j2.calls_on("acct-a").len(), 2);
    assert_eq!(j2.calls_on("acct-b").len(), 1);

    let r3 = run(
        &p,
        &plan_of("wf-3", vec![step(&a3, to_b())], shared.clone()),
    )
    .await;
    assert_eq!(r3.status, "succeeded", "{r3:?}");
    assert_eq!(a3.calls(), 0, "A is skipped while open");
    let j3 = journal(&p.db, &r3.run_id);
    assert!(
        j3.calls_on("acct-a").is_empty(),
        "no row for a skipped link"
    );
    assert_eq!(j3.calls.len(), 1);
    assert_eq!(j3.ledger.len(), 1, "no ledger entry for a skipped link");
    let breaker: Vec<_> = switches(&p.db)
        .into_iter()
        .filter(|e| e.get("reason").map(String::as_str) == Some("breaker"))
        .collect();
    assert!(!breaker.is_empty(), "a switch with reason breaker");
    assert!(
        breaker
            .iter()
            .all(|e| e["words"].contains("too many recent failures")),
        "{breaker:?}"
    );

    tokio::time::sleep(Duration::from_secs(30)).await;
    let r4 = run(
        &p,
        &plan_of("wf-4", vec![step(&a4, to_b())], shared.clone()),
    )
    .await;
    assert_eq!(r4.status, "succeeded", "{r4:?}");
    assert_eq!(a4.calls(), 1, "one probe after 30 s");
    let r5 = run(
        &p,
        &plan_of("wf-5", vec![step(&a5, to_b())], shared.clone()),
    )
    .await;
    assert_eq!(a5.calls(), 1, "the probe's answer closed the breaker");
    assert_eq!(r5.status, "succeeded");
    for r in [&r1, &r2, &r3, &r4, &r5] {
        assert_settled_once(&p.db, &r.run_id);
    }
}

/// Row 12: R1 trips A's breaker on its own (two links on one Account);
/// R2, with only A, sees it open: no call, no row, no ledger entry, and the
/// step fails with a Failure item saying A was skipped.
#[tokio::test(start_paused = true)]
async fn a_breaker_tripped_by_one_run_is_open_for_another() {
    let p = project();
    let shared = limits_with(Zero);
    let a1 = Scripted::new("acct-a", vec![http(503)]);
    let a2 = Scripted::new("acct-a", vec![ok("never")]);
    let r1_plan = plan_of(
        "wf-1",
        vec![step(&a1, vec![link(&a1, "model-1", "Link One", local())])],
        shared.clone(),
    );
    let r1 = run(&p, &r1_plan).await;
    assert_eq!(r1.status, "failed", "{r1:?}");
    assert_eq!(a1.calls(), 5, "three on link 0, two on link 1, then open");
    let j1 = journal(&p.db, &r1.run_id);
    assert_eq!(j1.calls.len(), 5);

    let r2 = run(
        &p,
        &plan_of("wf-2", vec![step(&a2, vec![])], shared.clone()),
    )
    .await;

    assert_eq!(r2.status, "failed", "{r2:?}");
    assert_eq!(a2.calls(), 0);
    let j2 = journal(&p.db, &r2.run_id);
    assert!(j2.calls.is_empty());
    assert!(j2.ledger.is_empty());
    let body = &j2.failure().body.words();
    assert!(body.contains("too many recent failures"), "{body}");
    assert_settled_once(&p.db, &r1.run_id);
}

/// Row 10: a link skipped by an open breaker writes no `model_calls` row
/// and no ledger entry, and the left reason `breaker` never appears on a
/// row (there is none to carry it).
#[tokio::test(start_paused = true)]
async fn breaker_skip_writes_no_ledger_row() {
    let p = project();
    let shared = limits_with(Zero);
    let a = Scripted::new("acct-a", vec![Act::Network]);
    let b = Scripted::new("acct-b", vec![ok("from b")]);
    // Two runs of three and two tries on A (the second switches to B).
    let r1 = run(&p, &plan_of("wf-1", vec![step(&a, vec![])], shared.clone())).await;
    let r2 = run(
        &p,
        &plan_of(
            "wf-2",
            vec![step(&a, vec![link(&b, "model-b", "Link B", local())])],
            shared.clone(),
        ),
    )
    .await;
    assert_eq!(a.calls(), 5);
    let before = a.calls();
    let r3 = run(
        &p,
        &plan_of(
            "wf-3",
            vec![step(&a, vec![link(&b, "model-b", "Link B", local())])],
            shared.clone(),
        ),
    )
    .await;

    assert_eq!(r3.status, "succeeded", "{r3:?}");
    assert_eq!(a.calls(), before);
    let j3 = journal(&p.db, &r3.run_id);
    assert_eq!(j3.calls.len(), 1);
    assert_eq!(j3.calls[0].account.as_deref(), Some("acct-b"));
    for r in [&r1, &r2, &r3] {
        let j = journal(&p.db, &r.run_id);
        assert!(
            j.calls
                .iter()
                .all(|c| c.left_reason != Some(LeftReason::Breaker)),
            "{:#?}",
            j.calls
        );
        assert_settled_once(&p.db, &r.run_id);
    }
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R3, R9 and
// R13. Written before the fixes (tester, 2026-12-01).

/// Opens `account`'s breaker on `shared` (priced as `price`): a run of
/// three transient failures, then one of two (the fifth opens it; that
/// run's third try is skipped). Both runs fail.
async fn open_breaker(
    p: &Project,
    shared: &Arc<am_engine::limits::ExecLimits>,
    account: &str,
    price: am_domain::money::CallPrice,
) {
    let a1 = Scripted::new(account, vec![http(503)]);
    let a2 = Scripted::new(account, vec![http(503)]);
    for (wf, a) in [("wf-open-1", &a1), ("wf-open-2", &a2)] {
        let r = run(
            p,
            &plan_of(
                wf,
                vec![step_on("work", a, price.clone(), vec![])],
                shared.clone(),
            ),
        )
        .await;
        assert_eq!(r.status, "failed", "{r:?}");
    }
    assert_eq!((a1.calls(), a2.calls()), (3, 2), "five failures in a row");
}

/// Review round 2, R3: a half-open probe whose future is dropped (the run
/// that sent it went away while it was in flight) does not leave the
/// Account skipped for ever: once the breaker's 30 s pass again, a later
/// run on the Account is let through.
#[tokio::test(start_paused = true)]
async fn a_dropped_probe_does_not_skip_the_account_for_ever() {
    let p = project();
    let shared = limits_with(Zero);
    let price = priced(3_000_000, 15_000_000);
    open_breaker(&p, &shared, "cloud-x", price.clone()).await;
    tokio::time::sleep(Duration::from_secs(31)).await;
    let probe = Scripted::new("cloud-x", vec![Act::Hang]);
    let dropped = tokio::time::timeout(
        Duration::from_secs(5),
        run(
            &p,
            &plan_of(
                "wf-probe",
                vec![step_on("work", &probe, price.clone(), vec![])],
                shared.clone(),
            ),
        ),
    )
    .await;
    assert!(dropped.is_err(), "the probe's run was dropped in flight");
    assert_eq!(probe.calls(), 1, "the probe was sent");
    tokio::time::sleep(Duration::from_secs(31)).await;
    let later = Scripted::new("cloud-x", vec![ok("let through")]);

    let r = run(
        &p,
        &plan_of(
            "wf-later",
            vec![step_on("work", &later, price, vec![])],
            shared.clone(),
        ),
    )
    .await;

    assert_eq!(later.calls(), 1, "the Account is not skipped for ever");
    assert_eq!(r.status, "succeeded", "{r:?}");
}

/// Review round 2, R3: an answer to a call that was in flight before the
/// breaker opened (not the probe) does not close the open breaker. Run A's
/// call starts at 0 s and answers at 10 s; meanwhile runs B and C open the
/// breaker (until 30 s); a run D at 11 s still finds the Account skipped.
#[tokio::test(start_paused = true)]
async fn a_stale_answer_does_not_close_an_open_breaker() {
    let p = project();
    let shared = limits_with(Zero);
    let price = priced(3_000_000, 15_000_000);
    let a = Scripted::new("cloud-x", vec![after(Duration::from_secs(10), ok("late"))]);
    let d = Scripted::new("cloud-x", vec![ok("never")]);
    let plan_a = plan_of(
        "wf-a",
        vec![step_on("work", &a, price.clone(), vec![])],
        shared.clone(),
    );

    let (ra, rd) = tokio::join!(run(&p, &plan_a), async {
        while a.calls() == 0 {
            tokio::task::yield_now().await;
        }
        open_breaker(&p, &shared, "cloud-x", price.clone()).await;
        tokio::time::sleep(Duration::from_secs(11)).await;
        run(
            &p,
            &plan_of(
                "wf-d",
                vec![step_on("work", &d, price.clone(), vec![])],
                shared.clone(),
            ),
        )
        .await
    });

    assert_eq!(ra.status, "succeeded", "{ra:?}");
    assert_eq!(d.calls(), 0, "the breaker is still open at 11 s");
    assert_eq!(rd.status, "failed", "{rd:?}");
    let body = journal(&p.db, &rd.run_id)
        .failure()
        .body
        .words()
        .to_string();
    assert!(body.contains("too many recent failures"), "{body}");
}

/// Review round 2, R9: the run log never claims a retry that was not sent.
/// The fifth transient failure opens the breaker before its retry, so the
/// retry is never sent (the link is skipped): that try's words do not say
/// "retried in … (try 3 of 3)".
#[tokio::test(start_paused = true)]
async fn a_retry_the_breaker_stopped_is_not_claimed() {
    let p = project();
    let shared = limits_with(Zero);
    let a1 = Scripted::new("acct-a", vec![http(503)]);
    let a2 = Scripted::new("acct-a", vec![http(503)]);
    let b = Scripted::new("acct-b", vec![ok("from b")]);
    run(
        &p,
        &plan_of("wf-1", vec![step(&a1, vec![])], shared.clone()),
    )
    .await;

    let r2 = run(
        &p,
        &plan_of(
            "wf-2",
            vec![step(&a2, vec![link(&b, "model-b", "Link B", local())])],
            shared.clone(),
        ),
    )
    .await;

    assert_eq!(a2.calls(), 2, "the third try was never sent");
    let j = journal(&p.db, &r2.run_id);
    let on_a = j.calls_on("acct-a");
    assert_eq!(on_a.len(), 2);
    let words = on_a[1]
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap_or_default();
    assert!(
        !words.contains("retried in"),
        "no retry was sent, so none is claimed: {words}"
    );
}

/// Review round 2, R13: a link skipped by an open breaker takes no token
/// from its Account's bucket (and no slot): with the breaker open, eight
/// runs that skip the cloud Account and serve on a local fallback wait for
/// nothing, though the bucket (a burst of 10, one a second) has fewer than
/// eight tokens left after the five failures.
#[tokio::test(start_paused = true)]
async fn a_breaker_skip_takes_no_token_or_slot() {
    let p = project();
    let shared = limits_with(Zero);
    let price = priced(3_000_000, 15_000_000);
    open_breaker(&p, &shared, "cloud-x", price.clone()).await;
    let t0 = Instant::now();
    let b = Scripted::new("local-b", vec![ok("from b")]);
    for n in 0..8 {
        let skipped = Scripted::new("cloud-x", vec![ok("never")]);
        let r = run(
            &p,
            &plan_of(
                &format!("wf-skip-{n}"),
                vec![step_on(
                    "work",
                    &skipped,
                    price.clone(),
                    vec![link(&b, "model-b", "Link B", local())],
                )],
                shared.clone(),
            ),
        )
        .await;
        assert_eq!(r.status, "succeeded", "{r:?}");
        assert_eq!(skipped.calls(), 0, "skipped while open");
    }

    let took = Instant::now() - t0;
    assert!(
        took < Duration::from_millis(500),
        "a skip waits for no token: {took:?}"
    );
}
