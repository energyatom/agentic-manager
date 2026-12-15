//! Epic 3 story 8, retries (AD-8, AD-9, AD-19, AD-20, AD-25; owner Q2,
//! Q3): only transient classes retry, on the same link, with full-jitter
//! backoff `rand(0, min(30 s, 1 s × 2^n))`, at most 3 tries per link per
//! turn; `Retry-After` is honoured up to 60 s and pauses the Account for
//! every run; nothing waits past the step's wall clock; a cancel never
//! retries. Every try is its own `model_calls` row and ledger entry,
//! reserved before it is sent and settled once (a failure at its
//! reservation). Matrix rows 1, 2, 3, 4, 8, 9 and 17, and owner Q2's
//! addition (every try counts against the caps; none starts past one).
//!
//! The rig is `tests/common`; the API it pins is listed there. Paused
//! tokio time, no network, no real model. Written before the chain exists
//! (tester, 2026-12-01).
#![forbid(unsafe_code)]

mod common;

use std::time::Duration;

use am_domain::{ErrorClass, ProviderError};
use am_engine::run::run_plan;
use am_store::{LeftReason, Reader, TryKind};
use common::*;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

async fn run(p: &Project, plan: &am_engine::run::RunPlan) -> am_engine::run::RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// The one classification (plan, Design Notes): what retries, what only
/// switches, what does neither.
#[test]
fn only_the_transient_classes_retry() {
    for status in [408, 425, 429, 500, 502, 503, 504, 529] {
        let e = ProviderError::Http {
            status,
            body: String::new(),
            retry_after_ms: None,
        };
        assert_eq!(e.class(), ErrorClass::Transient, "HTTP {status}");
    }
    for status in [400, 401, 403, 404, 413, 422] {
        let e = ProviderError::Http {
            status,
            body: String::new(),
            retry_after_ms: None,
        };
        assert_eq!(e.class(), ErrorClass::Permanent, "HTTP {status}");
    }
    assert_eq!(
        ProviderError::Network("connection refused".into()).class(),
        ErrorClass::Transient
    );
    for e in [
        ProviderError::Egress("blocked".into()),
        ProviderError::Protocol("a stream error event".into()),
        ProviderError::unsupported("a.pdf", "application/pdf", "m"),
    ] {
        assert_eq!(e.class(), ErrorClass::Permanent, "{e:?}");
    }
}

/// Rows 1 and 17 (owner Q1, Q2): link 0 answers 503, 503, then OK: three
/// tries on link 0, the waits between them at the jitter's ceiling (1 s,
/// then 2 s); three `model_calls` rows (first, retry, retry), the two
/// failures left `transient` and settled at their reservation, the third
/// from its usage; the run succeeds; no switch.
#[tokio::test(start_paused = true)]
async fn transient_503_retries_to_the_maximum_with_jittered_backoff() {
    let p = project();
    let zero = Scripted::new(
        "cloud-a",
        vec![http(503), http(503), ok_usage("done", 100, 20)],
    );
    let spare = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![step_on(
            "work",
            &zero,
            priced(3_000_000, 15_000_000),
            vec![link(&spare, "model-1", "Link One", local())],
        )],
        limits_with(Ceiling),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 3);
    assert_eq!(spare.calls(), 0, "no switch");
    let starts = zero.starts(t0);
    assert_eq!(starts[1] - starts[0], Duration::from_secs(1), "{starts:?}");
    assert_eq!(starts[2] - starts[1], Duration::from_secs(2), "{starts:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 3, "{:#?}", j.calls);
    let kinds: Vec<_> = j.calls.iter().map(|c| c.try_kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            Some(TryKind::First),
            Some(TryKind::Retry),
            Some(TryKind::Retry)
        ]
    );
    assert!(j.calls.iter().all(|c| c.turn == Some(1)), "one turn");
    assert!(
        j.calls
            .iter()
            .all(|c| c.account.as_deref() == Some("cloud-a")
                && c.model.as_deref() == Some("model-0"))
    );
    // The run-log lines (Design Notes), kept as each left try's words.
    assert_eq!(
        j.calls[0].left_words.as_ref().map(am_store::person_words),
        Some("Link Zero failed (HTTP 503); retried in 1 s (try 2 of 3).")
    );
    assert_eq!(
        j.calls[1].left_words.as_ref().map(am_store::person_words),
        Some("Link Zero failed (HTTP 503); retried in 2 s (try 3 of 3).")
    );
    for failed in &j.calls[..2] {
        assert_eq!(
            failed.left_reason,
            Some(LeftReason::Transient),
            "{failed:#?}"
        );
        let entry = j.entry_of(&failed.id);
        assert_eq!(
            entry.settled_micro_usd,
            Some(entry.reserved_micro_usd),
            "a failed try settles at its reservation"
        );
        assert!(entry.reserved_micro_usd > 0, "{entry:#?}");
    }
    let served = &j.calls[2];
    assert_eq!(served.left_reason, None);
    assert_eq!(served.input_tokens, Some(100));
    let entry = j.entry_of(&served.id);
    assert!(
        entry.settled_micro_usd.unwrap() < entry.reserved_micro_usd,
        "the success settles from its usage: {entry:#?}"
    );
    assert!(switches(&p.db).is_empty());
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 1, the jitter itself: pinned at half its ceiling, the waits are
/// 0.5 s and 1 s; never more than the ceiling.
#[tokio::test(start_paused = true)]
async fn the_backoff_is_full_jitter_under_its_ceiling() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(502), Act::Network, ok("done")]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Half));
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let starts = zero.starts(t0);
    assert_eq!(starts.len(), 3, "a network cut is transient too");
    assert_eq!(starts[1] - starts[0], Duration::from_millis(500));
    assert_eq!(starts[2] - starts[1], Duration::from_secs(1));
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 2 (Q2): 503 on every try and no fallback: exactly three tries, then
/// the step and the run fail with one Failure item in the engine's words:
/// HTTP 503, three times, and the next action ("Re-run step", or add a
/// fallback); never the body.
#[tokio::test(start_paused = true)]
async fn transient_past_the_maximum_fails_with_a_failure_item() {
    let p = project();
    let zero = Scripted::new(
        "local-a",
        vec![http_body(503, "{\"error\":\"overloaded-body-text-2b7c\"}")],
    );
    let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 3, "three tries, never a fourth");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.run.status, "failed");
    assert_eq!(j.steps[0].status, "failed");
    assert_eq!(j.calls.len(), 3);
    let item = j.failure();
    assert_eq!(item.status, "open");
    assert_eq!(item.step_run_id.as_deref(), Some(&j.steps[0].id[..]));
    assert_eq!(outcome.item.as_deref(), Some(item.id.as_str()));
    assert!(
        item.body.words().contains("HTTP 503"),
        "{}",
        item.body.words()
    );
    assert!(
        item.body.words().contains("three times") || names_number(item.body.words(), 3),
        "{}",
        item.body.words()
    );
    assert!(
        item.body.words().contains("Re-run step"),
        "{}",
        item.body.words()
    );
    assert!(
        item.body.words().contains("fallback"),
        "{}",
        item.body.words()
    );
    let reason = outcome.reason.clone().unwrap();
    for words in [&item.body.words().to_string(), &item.title, &reason] {
        assert!(!words.contains("overloaded-body-text-2b7c"), "{words}");
    }
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 3: a non-transient error (400, 401) or a blocked egress is tried
/// once: no retry; with a fallback it switches at once.
#[tokio::test(start_paused = true)]
async fn non_transient_400_does_not_retry() {
    for (case, act) in [("400", http(400)), ("401", http(401))] {
        let p = project();
        let zero = Scripted::new("local-a", vec![act]);
        let one = Scripted::new("local-b", vec![ok("from the fallback")]);
        let plan = plan(
            vec![step(
                &zero,
                vec![link(&one, "model-1", "Link One", local())],
            )],
            limits_with(Ceiling),
        );

        let outcome = run(&p, &plan).await;

        assert_eq!(outcome.status, "succeeded", "{case}: {outcome:?}");
        assert_eq!(zero.calls(), 1, "{case}: exactly one try on link 0");
        assert_eq!(one.calls(), 1, "{case}");
        let j = journal(&p.db, &outcome.run_id);
        assert_eq!(j.calls.len(), 2, "{case}");
        assert_eq!(j.calls[0].left_reason, Some(LeftReason::Error), "{case}");
        assert_eq!(j.calls[1].try_kind, Some(TryKind::Fallback), "{case}");
        assert_settled_once(&p.db, &outcome.run_id);
    }
}

/// Row 3: an egress refusal (blocked, keychain, missing secret, too large)
/// never retries; with no fallback the step fails with a Failure item.
#[tokio::test(start_paused = true)]
async fn blocked_egress_never_retries() {
    let p = project();
    let zero = Scripted::new("local-a", vec![Act::Blocked]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Ceiling));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 1, "no retry");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1);
    assert_eq!(j.failures().len(), 1, "{:#?}", j.items);
    assert_settled_once(&p.db, &outcome.run_id);
}

/// DR-205: a Keychain refusal is named in the run's words (the left try's
/// line and the Failure item), in the engine's own fixed words: not as a
/// network failure, and without the store's words.
#[tokio::test(start_paused = true)]
async fn a_keychain_refusal_is_named_in_the_run_words() {
    const NAMED: &str =
        "could not be called (the Keychain did not give the key, so nothing was sent)";
    for fallback in [true, false] {
        let p = project();
        let zero = Scripted::new("local-a", vec![Act::Keychain]);
        let spare = Scripted::new("local-b", vec![ok("done")]);
        let fallbacks = if fallback {
            vec![link(&spare, "model-1", "Link One", local())]
        } else {
            vec![]
        };
        let plan = plan(vec![step(&zero, fallbacks)], limits_with(Ceiling));

        let outcome = run(&p, &plan).await;

        assert_eq!(zero.calls(), 1, "no retry");
        let j = journal(&p.db, &outcome.run_id);
        let left = j.calls[0].left_words.as_ref().map(am_store::person_words);
        assert!(left.is_some_and(|w| w.contains(NAMED)), "{left:?}");
        if !fallback {
            let item = format!("{:?}", j.failure());
            assert!(item.contains(NAMED), "{item}");
        }
        let said = format!("{left:?} {:?} {:?}", j.items, outcome.reason);
        assert!(!said.contains("network"), "{said}");
        assert!(!said.contains("canary-store-words"), "{said}");
    }
}

/// Row 4: `retry-after: 7` makes the next try wait at least 7 s (the
/// jitter is zero here, so the wait is the header's); a 120 s header is
/// capped at 60 s.
#[tokio::test(start_paused = true)]
async fn retry_after_is_honoured_and_capped() {
    for (header_ms, want) in [
        (7_000, Duration::from_secs(7)),
        (120_000, Duration::from_secs(60)),
    ] {
        let p = project();
        let zero = Scripted::new("local-a", vec![retry_after(429, header_ms), ok("done")]);
        let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));
        let t0 = Instant::now();

        let outcome = run(&p, &plan).await;

        assert_eq!(outcome.status, "succeeded", "{outcome:?}");
        let starts = zero.starts(t0);
        assert_eq!(starts.len(), 2);
        assert!(
            starts[1] - starts[0] >= want,
            "{header_ms} ms: waited {:?}",
            starts[1] - starts[0]
        );
        assert!(
            starts[1] - starts[0] <= want + Duration::from_secs(1),
            "{header_ms} ms: capped, waited {:?}",
            starts[1] - starts[0]
        );
        assert_settled_once(&p.db, &outcome.run_id);
    }
}

/// Row 4: `Retry-After` never waits past the wall clock: with 20 s left and
/// a 60 s header there is no second try, and (review round 2, R5) the step
/// fails at once, with no idle wait to the deadline.
#[tokio::test(start_paused = true)]
async fn retry_after_never_waits_past_the_wall_clock() {
    let p = project();
    let zero = Scripted::new("local-a", vec![retry_after(429, 60_000), ok("late")]);
    let plan = plan(
        vec![wall(step(&zero, vec![]), Duration::from_secs(20))],
        limits_with(Zero),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 1, "no try starts past the wall clock");
    assert!(Instant::now() - t0 < Duration::from_secs(1), "no idle wait");
    let j = journal(&p.db, &outcome.run_id);
    assert!(
        j.failure().body.words().contains("no time was left"),
        "{}",
        j.failure().body.words()
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 4: a `Retry-After` pauses the Account's bucket for every run in the
/// process: a second run on the same Account (another workflow) that starts
/// during the pause sends nothing until it ends.
#[tokio::test(start_paused = true)]
async fn retry_after_pauses_the_account_for_every_run() {
    let p = project();
    let shared = limits_with(Zero);
    let first = Scripted::new("local-a", vec![retry_after(429, 7_000), ok("first")]);
    let second = Scripted::new("local-a", vec![ok("second")]);
    let plan_a = plan_of("wf-a", vec![step(&first, vec![])], shared.clone());
    let plan_b = plan_of("wf-b", vec![step(&second, vec![])], shared.clone());
    let t0 = Instant::now();

    let (a, b) = tokio::join!(run(&p, &plan_a), async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        run(&p, &plan_b).await
    });

    assert_eq!(a.status, "succeeded", "{a:?}");
    assert_eq!(b.status, "succeeded", "{b:?}");
    let started = second.starts(t0)[0];
    assert!(
        started >= Duration::from_secs(7),
        "the second run waited out the pause: {started:?}"
    );
    assert_settled_once(&p.db, &a.run_id);
    assert_settled_once(&p.db, &b.run_id);
}

/// Row 8 and owner Q2: no try waits past the step's wall clock. Review
/// round 2, R5: the backoff after the second try (2 s, ending at 3 s) cannot
/// fit the 2 s wall clock, so the engine switches to the fallback at once
/// (at 1 s), never waiting to the deadline and never trying past it.
#[tokio::test(start_paused = true)]
async fn wall_clock_during_backoff_fails_with_its_cap() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(503)]);
    let one = Scripted::new("local-b", vec![ok("from the fallback")]);
    let plan = plan(
        vec![wall(
            step(&zero, vec![link(&one, "model-1", "Link One", local())]),
            Duration::from_secs(2),
        )],
        limits_with(Ceiling),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    // Tries at 0 s and 1 s; the next backoff (2 s) would end at 3 s.
    assert_eq!(zero.calls(), 2, "no try past the wall clock");
    assert_eq!(one.calls(), 1, "the switch is made at once");
    assert!(
        one.starts(t0)[0] < Duration::from_secs(2),
        "inside the wall clock"
    );
    assert_eq!(switches(&p.db).len(), 1);
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Owner Q2 (2026-12-01): every try (first, retry, fallback) counts against
/// the step's and the run's caps: each is reserved in the ledger with the
/// run's budget week and team (what epic 4's caps read) and takes the
/// step's wall clock; once a cap is reached no try and no fallback starts.
/// Here the wall clock (5 s) is reached by the third try's hang: it is
/// cancelled at the cap, settles at its reservation, and the fallback never
/// starts.
#[tokio::test(start_paused = true)]
async fn every_try_counts_against_the_caps_and_none_starts_past_one() {
    let p = project();
    let zero = Scripted::new("cloud-a", vec![http(503), http(503), Act::Hang]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![wall(
            step_on(
                "work",
                &zero,
                priced(3_000_000, 15_000_000),
                vec![link(&one, "model-1", "Link One", local())],
            ),
            Duration::from_secs(5),
        )],
        limits_with(Ceiling),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 3);
    assert_eq!(one.calls(), 0, "no fallback starts once the cap is reached");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.ledger.len(), 3, "every try is in the ledger");
    for entry in &j.ledger {
        assert_eq!(entry.week.as_deref(), Some("2026-11-30"), "{entry:#?}");
        assert_eq!(entry.team.as_deref(), Some("core"), "{entry:#?}");
        assert!(entry.reserved_micro_usd > 0);
    }
    let spend = Reader::open(&p.db).unwrap().spend().unwrap();
    assert_eq!(
        spend.iter().filter(|s| s.run_id == outcome.run_id).count(),
        3,
        "the spend roll-up counts every try"
    );
    assert!(
        j.failure().body.words().contains("wall_clock"),
        "{}",
        j.failure().body.words()
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 9 (AD-20): Stop mid-try: the call is cancelled and settles once; no
/// retry and no switch.
#[tokio::test(start_paused = true)]
async fn cancel_never_retries() {
    let p = project();
    let zero = Scripted::new("local-a", vec![Act::Hang]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );
    let stop = CancellationToken::new();
    let stopper = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        stopper.cancel();
    });

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert_ne!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 1, "no retry after a cancel");
    assert_eq!(one.calls(), 0, "no switch after a cancel");
    assert!(switches(&p.db).is_empty());
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1);
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 9: a cancel during a backoff starts no further try.
#[tokio::test(start_paused = true)]
async fn cancel_during_a_backoff_starts_nothing() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(503), ok("never")]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Ceiling));
    let stop = CancellationToken::new();
    let stopper = stop.clone();
    tokio::spawn(async move {
        // The first try fails at once; the backoff is 1 s.
        tokio::time::sleep(Duration::from_millis(500)).await;
        stopper.cancel();
    });

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert_ne!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 1);
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R4, R5 and
// R9. Written before the fixes (tester, 2026-12-01).

/// Review round 2, R4 (AD-20): a Stop is checked before the error is
/// classified. The provider answers the Stop with a non-transient error
/// (not `Cancelled`): with a fallback there is no switch (no
/// `model.fallback_used`, no "used fallback" words, the fallback is never
/// called); with or without one, the step ends as a stop, not with a
/// provider-cap Failure item.
#[tokio::test(start_paused = true)]
async fn a_stop_answered_with_an_error_is_a_stop_not_a_switch() {
    for with_fallback in [true, false] {
        let p = project();
        let zero = Scripted::new("local-a", vec![Act::FailOnCancel(Box::new(http(400)))]);
        let one = Scripted::new("local-b", vec![ok("never")]);
        let fallbacks = if with_fallback {
            vec![link(&one, "model-1", "Link One", local())]
        } else {
            vec![]
        };
        let plan = plan(vec![step(&zero, fallbacks)], limits_with(Zero));
        let stop = CancellationToken::new();
        let stopper = stop.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            stopper.cancel();
        });

        let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
            .await
            .unwrap();

        let case = if with_fallback { "fallback" } else { "none" };
        assert_ne!(outcome.status, "succeeded", "{case}: {outcome:?}");
        assert_eq!(zero.calls(), 1, "{case}: no retry after a Stop");
        assert_eq!(one.calls(), 0, "{case}: no switch after a Stop");
        assert!(switches(&p.db).is_empty(), "{case}");
        let j = journal(&p.db, &outcome.run_id);
        for c in &j.calls {
            let words = c
                .left_words
                .as_ref()
                .map(|w| am_store::person_words(w).to_string())
                .unwrap_or_default();
            assert!(!words.contains("used fallback"), "{case}: {words}");
        }
        assert!(
            j.failures().is_empty(),
            "{case}: a stop, not a provider-cap Failure item: {:#?}",
            j.items
        );
        let reason = outcome.reason.clone().unwrap_or_default();
        assert!(
            !reason.contains("the model call failed"),
            "{case}: the step ends as a stop: {reason}"
        );
        assert_settled_once(&p.db, &outcome.run_id);
    }
}

/// Review round 2, R5: a retry that cannot fit before the step's wall clock
/// (a `Retry-After` of 20 s with 10 s on the clock) is not waited for: with
/// a fallback the engine switches at once; the fallback starts at once, not
/// at the deadline.
#[tokio::test(start_paused = true)]
async fn no_time_to_retry_switches_to_the_fallback_at_once() {
    let p = project();
    let zero = Scripted::new("local-a", vec![retry_after(503, 20_000), ok("never")]);
    let one = Scripted::new("local-b", vec![ok("from the fallback")]);
    let plan = plan(
        vec![wall(
            step(&zero, vec![link(&one, "model-1", "Link One", local())]),
            Duration::from_secs(10),
        )],
        limits_with(Zero),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 1, "no retry that cannot fit");
    assert_eq!(one.calls(), 1, "the switch is made");
    let started = one.starts(t0)[0];
    assert!(
        started < Duration::from_secs(1),
        "the fallback starts at once, not after an idle wait: {started:?}"
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Review round 2, R5: with no fallback, a retry that cannot fit before the
/// wall clock fails the step at once; nothing waits idle to the deadline.
#[tokio::test(start_paused = true)]
async fn no_time_to_retry_and_no_fallback_fails_at_once() {
    let p = project();
    let zero = Scripted::new("local-a", vec![retry_after(503, 20_000), ok("never")]);
    let plan = plan(
        vec![wall(step(&zero, vec![]), Duration::from_secs(10))],
        limits_with(Zero),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 1);
    let took = Instant::now() - t0;
    assert!(
        took < Duration::from_secs(1),
        "fails at once, no idle wait to the deadline: {took:?}"
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Review round 2, R9: the run log never claims a retry that was not sent.
/// A Stop during the backoff starts no second try, so the first try's words
/// do not say "retried in 1 s (try 2 of 3)".
#[tokio::test(start_paused = true)]
async fn a_stop_during_the_backoff_claims_no_retry() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(503), ok("never")]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Ceiling));
    let stop = CancellationToken::new();
    let stopper = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        stopper.cancel();
    });

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert_eq!(zero.calls(), 1, "no retry was sent");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1);
    let words = j.calls[0]
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap_or_default();
    assert!(
        !words.contains("retried in"),
        "no retry was sent, so none is claimed: {words}"
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------------ local memory words

/// Owner, 2026-12-07: a `local-ollama` call answered HTTP 500 may be a model
/// too big for memory.
const MEMORY: &str = "the model may not fit in this computer's memory; try a smaller model";

/// A `local-ollama` 500 on every try: the Failure item, the step's reason
/// and the left try's run-log line keep the status and say the model may not
/// fit; the server's body is in none of them.
#[tokio::test(start_paused = true)]
async fn a_local_ollama_500_says_the_model_may_not_fit_in_memory() {
    let p = project();
    let zero = Scripted::new(
        "local-ollama",
        vec![http_body(500, "{\"error\":\"oom-body-text-9d1e\"}")],
    );
    let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    let item = j.failure();
    let reason = outcome.reason.clone().unwrap();
    let line = j.calls[2]
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap();
    for words in [&item.body.words().to_string(), &reason, &line] {
        assert!(words.contains("HTTP 500"), "{words}");
        assert!(words.contains(MEMORY), "{words}");
        assert!(!words.contains("oom-body-text-9d1e"), "{words}");
    }
}

/// Only `local-ollama` and only HTTP 500: LM Studio's and a cloud
/// Account's 500, and Ollama's other statuses, keep their words.
#[tokio::test(start_paused = true)]
async fn no_other_account_or_status_says_the_model_may_not_fit() {
    for (account, status) in [
        ("local-lmstudio", 500),
        ("cloud-a", 500),
        ("local-ollama", 503),
        ("local-ollama", 400),
    ] {
        let p = project();
        let zero = Scripted::new(account, vec![http(status)]);
        let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

        let outcome = run(&p, &plan).await;

        assert_eq!(outcome.status, "failed", "{account} {status}");
        let j = journal(&p.db, &outcome.run_id);
        let words = format!("{} {}", j.failure().body.words(), outcome.reason.unwrap());
        assert!(words.contains(&format!("HTTP {status}")), "{words}");
        assert!(!words.contains("memory"), "{account} {status}: {words}");
    }
}
