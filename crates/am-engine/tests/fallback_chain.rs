//! Epic 3 story 8, the fallback chain (AD-8, AD-9, AD-10, AD-19, AD-20,
//! AD-25; owner Q1, Q4, Q5; DR-110, DR-131, DR-179, DR-228, DR-231,
//! DR-232): the engine drives each turn through the seat's links (its
//! model, then its fallbacks) itself. An error, a per-call timeout (180 s,
//! or less when the wall clock has less left) or a refusal switches to the
//! next link; the switch is the run-log line kept as the left try's
//! `left_words` and one `model.fallback_used` audit entry. Never on
//! `Unsupported`, a cut reply, a cancel, or while the request holds a file
//! part (Q5). Each try is priced at its serving link (DR-179) and settles
//! once. A switch is sticky for the rest of the attempt; a new attempt
//! starts at link 0. When the last link fails, the step fails with one
//! Failure item in the engine's words (DR-110), never a response body
//! (DR-131). Matrix rows 3, 5, 6, 7, 14, 15, 16, 17 and 18.
//!
//! Story 2.6's wrapper tests (`am-providers/tests/fallback.rs`) move here
//! with its switch rules and its audit entry (owner Q1(a) of 3.8): the
//! entry is `model.fallback_used` by `System(engine)` on the seat,
//! outcome `switched`, args exactly `from_account`, `from_model`,
//! `to_account`, `to_model`, `reason` (`error`, `timeout`, `refusal` or
//! `breaker`) and `words` (redacted, one line, at most 300 characters).
//!
//! The rig is `tests/common`. Paused tokio time, no network, no real
//! model. Written before the chain exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use am_domain::{FilePart, Part, Taint, UntrustedData};
use am_engine::run::{HandOff, RunOutcome, RunPlan, run_plan, run_plan_with_tools};
use am_store::{LeftReason, TryKind};
use am_testkit::FixtureTool;
use common::*;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

async fn run_tools(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan_with_tools(
        &p.store,
        owner(),
        "manual",
        plan,
        CancellationToken::new(),
        // Story 4.9, round 2: a turn after a tool result is tainted, so the
        // fixture is a search of the step's instruction words.
        FixtureTool::searching(),
    )
    .await
    .unwrap()
}

fn args(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// One `model.fallback_used` entry's args, checked: exactly the pinned
/// keys, and its words one line of at most 300 characters. Returns them.
fn assert_switch(
    entry: &BTreeMap<String, String>,
    from: (&str, &str),
    to: (&str, &str),
    reason: &str,
) -> String {
    let mut rest = entry.clone();
    let words = rest.remove("words").expect("the entry has its words");
    assert_eq!(
        rest,
        args(&[
            ("from_account", from.0),
            ("from_model", from.1),
            ("to_account", to.0),
            ("to_model", to.1),
            ("reason", reason),
        ]),
        "exactly the pinned args"
    );
    assert!(!words.is_empty());
    assert!(!words.contains('\n') && !words.contains('\r'), "{words:?}");
    assert!(words.chars().count() <= 300, "{words:?}");
    words
}

/// The switch entry's actor, target and outcome, from the export.
fn assert_switch_lines(j: &Journal, n: usize) {
    let lines = j.audit_lines("model.fallback_used");
    assert_eq!(lines.len(), n, "{lines:#?}");
    for l in lines {
        assert!(l.contains("\"component\":\"engine\""), "{l}");
        assert!(l.contains(&format!("\"target\":\"{SEAT}\"")), "{l}");
        assert!(l.contains("\"outcome\":\"switched\""), "{l}");
    }
}

// ------------------------------------------------------------------ row 3

/// Row 3 (2.6's row 10): link 0 answers HTTP 500 past its retries (here a
/// 400, tried once); link 1 gets the same request but for its model and
/// serves; one switch entry, `reason: error`, whose words name the status.
#[tokio::test(start_paused = true)]
async fn an_error_switches_to_the_fallback_and_is_audited() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![http(400)]);
    let one = Scripted::new("local-lmstudio", vec![ok("ok")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(
                &one,
                "gpt-oss-20b",
                "LM Studio › gpt-oss-20b",
                local(),
            )],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let sent_zero = zero.seen()[0].request.clone();
    let sent_one = one.seen()[0].request.clone();
    assert_eq!(sent_zero.model, "model-0");
    assert_eq!(sent_one.model, "gpt-oss-20b", "each link names its model");
    assert_eq!(
        am_domain::ChatRequest {
            model: sent_zero.model.clone(),
            ..sent_one
        },
        sent_zero,
        "the fallback gets the same request but for its model"
    );
    let all = switches(&p.db);
    assert_eq!(all.len(), 1, "{all:?}");
    let words = assert_switch(
        &all[0],
        ("local-ollama", "model-0"),
        ("local-lmstudio", "gpt-oss-20b"),
        "error",
    );
    assert!(words.contains("400"), "{words}");
    let j = journal(&p.db, &outcome.run_id);
    assert_switch_lines(&j, 1);
    assert_eq!(j.calls[0].left_reason, Some(LeftReason::Error));
    assert_eq!(
        j.calls[0].left_words.as_ref().map(am_store::person_words),
        Some("Link Zero failed (HTTP 400); used fallback LM Studio › gpt-oss-20b.")
    );
    assert_eq!(j.calls[1].try_kind, Some(TryKind::Fallback));
    assert_eq!(j.calls[1].account.as_deref(), Some("local-lmstudio"));
    assert_eq!(j.calls[1].model.as_deref(), Some("gpt-oss-20b"));
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------------ row 5

/// Row 5: link 0 hangs past the per-call limit (180 s, the wall clock being
/// 600 s): the try is cancelled at 180 s and settles at its reservation;
/// the switch is not retried; the run-log line names the limit (story 4.25:
/// "<from> timed out at this Account's call limit of 3 minutes; used fallback
/// <to>."); one entry with `reason: timeout`.
#[tokio::test(start_paused = true)]
async fn timeout_switches_with_the_run_log_line() {
    let p = project();
    let zero = Scripted::new("cloud-a", vec![Act::Hang]);
    let one = Scripted::new("local-b", vec![ok("ok")]);
    let plan = plan(
        vec![step_on(
            "work",
            &zero,
            priced(3_000_000, 15_000_000),
            vec![link(&one, "qwen3-14b", "qwen3-14b", local())],
        )],
        limits_with(Ceiling),
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 1, "a timeout is not retried");
    let switched_at = one.starts(t0)[0];
    assert!(
        switched_at >= Duration::from_secs(180) && switched_at < Duration::from_secs(181),
        "the per-call limit is 180 s: {switched_at:?}"
    );
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 2);
    let left = &j.calls[0];
    assert_eq!(left.left_reason, Some(LeftReason::Timeout));
    assert_eq!(
        left.left_words.as_ref().map(am_store::person_words),
        Some(
            "Link Zero timed out at this Account's call limit of 3 minutes; used fallback qwen3-14b."
        )
    );
    let entry = j.entry_of(&left.id);
    assert_eq!(
        entry.settled_micro_usd,
        Some(entry.reserved_micro_usd),
        "the cancelled try settles at its reservation"
    );
    let all = switches(&p.db);
    assert_eq!(all.len(), 1);
    assert_switch(
        &all[0],
        ("cloud-a", "model-0"),
        ("local-b", "qwen3-14b"),
        "timeout",
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 5 and the Design Notes: the per-call limit is the smaller of 180 s
/// and the wall clock left: with a 60 s wall clock, a hang meets the
/// wall-clock cap (row 8's Failure item), and no fallback starts.
#[tokio::test(start_paused = true)]
async fn the_per_call_limit_never_outlasts_the_wall_clock() {
    let p = project();
    let zero = Scripted::new("local-a", vec![Act::Hang]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![wall(
            step(&zero, vec![link(&one, "model-1", "Link One", local())]),
            Duration::from_secs(60),
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(one.calls(), 0, "no switch at the wall clock");
    let j = journal(&p.db, &outcome.run_id);
    assert!(
        j.failure().body.words().contains("wall_clock"),
        "{}",
        j.failure().body.words()
    );
    assert!(switches(&p.db).is_empty());
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------------ row 6

/// Row 6 (2.6's row 12): a refusal switches with `reason: refusal`; the
/// refusal's usage settles its own entry (not at the reservation).
#[tokio::test(start_paused = true)]
async fn refusal_switches_and_its_usage_settles() {
    let p = project();
    let zero = Scripted::new("cloud-a", vec![refusal(120, 3)]);
    let one = Scripted::new("local-b", vec![ok("ok")]);
    let plan = plan(
        vec![step_on(
            "work",
            &zero,
            priced(3_000_000, 15_000_000),
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls()), (1, 1));
    let j = journal(&p.db, &outcome.run_id);
    let left = &j.calls[0];
    assert_eq!(left.left_reason, Some(LeftReason::Refusal));
    assert_eq!(
        left.left_words.as_ref().map(am_store::person_words),
        Some("Link Zero refused; used fallback Link One.")
    );
    assert_eq!(
        (left.input_tokens, left.output_tokens),
        (Some(120), Some(3))
    );
    let entry = j.entry_of(&left.id);
    // 120 in at 3.00 and 3 out at 15.00 USD per million: 360 + 45.
    assert_eq!(entry.settled_micro_usd, Some(405), "{entry:#?}");
    let all = switches(&p.db);
    assert_switch(
        &all[0],
        ("cloud-a", "model-0"),
        ("local-b", "model-1"),
        "refusal",
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------------ row 7

/// Row 7 (2.6's row 13): links 0 and 1 both fail: both switches are logged
/// (one entry per switch, none for the last failure); the step and the run
/// fail with one Failure item that says what happened, which fallback was
/// tried, what was spent and the next action.
#[tokio::test(start_paused = true)]
async fn failing_fallback_fails_with_a_failure_item_naming_the_next_action() {
    let p = project();
    let zero = Scripted::new("cloud-a", vec![http(400)]);
    let one = Scripted::new("local-b", vec![http(401)]);
    let two = Scripted::new("local-c", vec![Act::Blocked]);
    let plan = plan(
        vec![step_on(
            "work",
            &zero,
            priced(3_000_000, 15_000_000),
            vec![
                link(&one, "model-1", "Link One", local()),
                link(&two, "model-2", "Link Two", local()),
            ],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls(), two.calls()), (1, 1, 1));
    let all = switches(&p.db);
    assert_eq!(all.len(), 2, "one entry per switch: {all:?}");
    assert_switch(
        &all[0],
        ("cloud-a", "model-0"),
        ("local-b", "model-1"),
        "error",
    );
    assert_switch(
        &all[1],
        ("local-b", "model-1"),
        ("local-c", "model-2"),
        "error",
    );
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.run.status, "failed");
    let item = j.failure();
    for named in ["Link One", "Link Two", "spent"] {
        assert!(
            item.body.words().contains(named),
            "names {named}: {}",
            item.body.words()
        );
    }
    assert!(
        item.body.words().contains("Re-run step")
            || item.body.words().contains("Check the Account in Accounts")
            || item.body.words().contains("Choose another fallback"),
        "a next action: {}",
        item.body.words()
    );
    assert_eq!(outcome.item.as_deref(), Some(item.id.as_str()));
    assert_settled_once(&p.db, &outcome.run_id);
}

// -------------------------------------------------------------- DR-179

/// DR-179 and Q1: each try is reserved and settled at the price of the
/// link that served it: link 0's terms on link 0's entry, link 1's on
/// link 1's; both in the run's rate snapshot.
#[tokio::test(start_paused = true)]
async fn each_try_is_priced_at_its_serving_link() {
    let p = project();
    let zero = Scripted::new("cloud-a", vec![http(400)]);
    let one = Scripted::new("cloud-b", vec![ok_usage("ok", 1_000, 100)]);
    let plan = plan(
        vec![step_on(
            "work",
            &zero,
            priced(3_000_000, 15_000_000),
            vec![link(
                &one,
                "model-1",
                "Link One",
                priced(1_000_000, 5_000_000),
            )],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    let first = j.entry_of(&j.calls[0].id);
    let second = j.entry_of(&j.calls[1].id);
    assert_eq!(
        (
            first.input_micro_usd_per_mtok,
            first.output_micro_usd_per_mtok
        ),
        (Some(3_000_000), Some(15_000_000))
    );
    assert_eq!(
        (
            second.input_micro_usd_per_mtok,
            second.output_micro_usd_per_mtok
        ),
        (Some(1_000_000), Some(5_000_000))
    );
    // 1,000 in at 1.00 and 100 out at 5.00 USD per million: 1,000 + 500.
    assert_eq!(second.settled_micro_usd, Some(1_500));
    for e in [first, second] {
        assert_eq!(e.rate_snapshot, SNAPSHOT);
        assert_eq!(e.company_micro_per_usd, Some(920_000));
    }
    assert_settled_once(&p.db, &outcome.run_id);
}

// ----------------------------------------------------------------- row 14

/// Row 14 (Q5, DR-231): while the request holds a file part, link 0's error
/// never switches: link 1 is never called, and the step fails with a
/// Failure item naming the file rule.
#[tokio::test(start_paused = true)]
async fn file_part_refuses_the_switch() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(400)]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let mut s = step(&zero, vec![link(&one, "model-1", "Link One", local())]);
    s.inputs = vec![UntrustedData::file(
        "file:notes.txt@0000",
        FilePart {
            name: "notes.txt".into(),
            media_type: "text/plain".into(),
            bytes: b"a short note".to_vec(),
        },
    )];
    let plan = plan(vec![s], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 1);
    assert_eq!(one.calls(), 0, "no switch with a file part");
    assert!(switches(&p.db).is_empty());
    let j = journal(&p.db, &outcome.run_id);
    assert!(
        j.failure().body.words().contains("file"),
        "{}",
        j.failure().body.words()
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 14 (Q5) and 2.6's rows 14 and 15: a link's `check_file_parts` runs
/// before its reservation: a file link 0 cannot read is refused with no
/// `model_calls` row and no ledger entry, and never switches.
#[tokio::test(start_paused = true)]
async fn unsupported_file_reserves_nothing_and_never_switches() {
    let p = project();
    let zero = Scripted::new("local-a", vec![ok("never")]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let mut s = step(&zero, vec![link(&one, "model-1", "Link One", local())]);
    s.inputs = vec![UntrustedData::file(
        "file:scan.pdf@0000",
        FilePart {
            name: "scan.pdf".into(),
            media_type: "application/pdf".into(),
            bytes: b"%PDF-1.7".to_vec(),
        },
    )];
    let plan = plan(vec![s], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(one.calls(), 0);
    let j = journal(&p.db, &outcome.run_id);
    assert!(j.calls.is_empty(), "nothing reserved: {:#?}", j.calls);
    assert!(j.ledger.is_empty());
    assert!(switches(&p.db).is_empty());
}

/// 2.6's row 15: a reply cut at `max_tokens` never switches.
#[tokio::test(start_paused = true)]
async fn a_cut_reply_never_switches() {
    let p = project();
    let zero = Scripted::new(
        "local-a",
        vec![Act::Reply {
            text: "one\ntw".into(),
            tool: None,
            usage: None,
            stop: am_domain::StopReason::MaxTokens,
        }],
    );
    let one = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(one.calls(), 0);
    assert!(switches(&p.db).is_empty());
    assert_settled_once(&p.db, &outcome.run_id);
}

// ----------------------------------------------------------------- row 15

/// Row 15: once turn 2 switches to link 1, turn 3 of the same attempt
/// starts on link 1 (link 0 is not asked again).
#[tokio::test(start_paused = true)]
async fn sticky_link_within_an_attempt() {
    let p = project();
    let zero = Scripted::new("local-a", vec![asks_tool(), http(400), ok("never")]);
    let one = Scripted::new("local-b", vec![asks_tool(), ok("done")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run_tools(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 2, "turns 1 and 2 only");
    assert_eq!(one.calls(), 2, "turn 2's switch and turn 3");
    let j = journal(&p.db, &outcome.run_id);
    let turns: Vec<Option<i64>> = j.calls.iter().map(|c| c.turn).collect();
    assert_eq!(turns, vec![Some(1), Some(2), Some(2), Some(3)]);
    assert_eq!(j.calls[3].account.as_deref(), Some("local-b"));
    assert_eq!(
        j.calls[3].try_kind,
        Some(TryKind::First),
        "a sticky link's first try of a turn is a first try"
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Row 15: a new attempt (a loop-back) starts at link 0 again.
#[tokio::test(start_paused = true)]
async fn a_new_attempt_starts_at_link_zero() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(400), ok("version two")]);
    let one = Scripted::new("local-b", vec![ok("version one")]);
    let checker = Scripted::new(
        "local-c",
        vec![ok("{\"reasons\":[\"tighten it\"]}"), ok("{\"reasons\":[]}")],
    );
    let draft = step_on(
        "draft",
        &zero,
        local(),
        vec![link(&one, "model-1", "Link One", local())],
    );
    let check = am_engine::run::StepPlan {
        hand_off: HandOff::LoopBack {
            to: "draft".into(),
            field: "reasons".into(),
            max: 1,
        },
        ..step_on("check", &checker, local(), vec![])
    };
    let plan = plan(vec![draft, check], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 2, "attempt 2 of draft starts on link 0");
    assert_eq!(one.calls(), 1, "only attempt 1 used the fallback");
    assert_settled_once(&p.db, &outcome.run_id);
}

// ----------------------------------------------------------------- row 16

/// Row 16: three tries in one turn count as one turn against
/// `limits.iterations`: with 2 iterations, a turn of three tries and a
/// second turn succeed.
#[tokio::test(start_paused = true)]
async fn retries_do_not_use_up_iterations() {
    let p = project();
    let zero = Scripted::new(
        "local-a",
        vec![http(503), http(503), asks_tool(), ok("done")],
    );
    let plan = plan(vec![iterations(step(&zero, vec![]), 2)], limits_with(Zero));

    let outcome = run_tools(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 4);
    let turns: Vec<Option<i64>> = j.calls.iter().map(|c| c.turn).collect();
    assert_eq!(turns, vec![Some(1), Some(1), Some(1), Some(2)]);
    assert!(j.failures().is_empty());
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Owner Q2: no try or fallback starts once the iterations cap is reached:
/// with 1 iteration, a turn that asks for a tool ends the attempt at the
/// cap; neither link is asked again.
#[tokio::test(start_paused = true)]
async fn no_try_or_fallback_starts_past_the_iterations_cap() {
    let p = project();
    let zero = Scripted::new("local-a", vec![asks_tool()]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![iterations(
            step(&zero, vec![link(&one, "model-1", "Link One", local())]),
            1,
        )],
        limits_with(Zero),
    );

    let outcome = run_tools(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls()), (1, 0));
    let j = journal(&p.db, &outcome.run_id);
    assert!(
        j.failure().body.words().contains("iterations"),
        "{}",
        j.failure().body.words()
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ AD-10

/// AD-10: the attempt's taint is carried onto every link; a switch never
/// clears it: link 1's request still holds the fenced untrusted input, and
/// the attempt stays tainted.
#[tokio::test(start_paused = true)]
async fn a_switch_never_clears_taint() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(400)]);
    let one = Scripted::new("local-b", vec![ok("ok")]);
    let mut s = step(&zero, vec![link(&one, "model-1", "Link One", local())]);
    s.inputs = vec![UntrustedData::text("test:page", "untrusted page text")];
    let plan = plan(vec![s], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let sent = one.seen()[0].request.clone();
    assert!(
        sent.messages
            .iter()
            .flat_map(|m| m.parts.iter())
            .any(|part| matches!(part, Part::Untrusted(_))),
        "the fallback's request keeps the fenced input"
    );
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.steps[0].taint, Taint::Tainted);
}

// ----------------------------------------------------------------- row 17

/// Row 17: a run that retries, switches on a refusal, switches on a
/// timeout and serves, over two steps: every `model_calls` row has exactly
/// one settlement and the ledger reconciles.
#[tokio::test(start_paused = true)]
async fn no_call_settles_twice() {
    let p = project();
    let a0 = Scripted::new("cloud-a", vec![http(503), refusal(50, 1)]);
    let a1 = Scripted::new("local-b", vec![ok("first done")]);
    let b0 = Scripted::new("local-c", vec![Act::Hang]);
    let b1 = Scripted::new("local-d", vec![Act::Network, ok("second done")]);
    let plan = plan(
        vec![
            step_on(
                "first",
                &a0,
                priced(3_000_000, 15_000_000),
                vec![link(&a1, "model-1", "Link One", local())],
            ),
            step_on(
                "second",
                &b0,
                local(),
                vec![link(&b1, "model-1", "Link One", local())],
            ),
        ],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 6, "{:#?}", j.calls);
    assert_settled_once(&p.db, &outcome.run_id);
}

// ----------------------------------------------------------------- row 18

/// Row 18 (DR-131, AD-25; 2.6's row 16 and review W2): a 500 whose body
/// holds a canary, past its retries and with no fallback: the canary is in
/// no step reason, no Failure item, no left words and no audit entry. A
/// stream error event's text never reaches the switch words either: they
/// are exactly "the provider's stream reported an error".
#[tokio::test(start_paused = true)]
async fn provider_body_canary_reaches_no_words() {
    const CANARY: &str = "provider-body-canary-8d1f";
    let p = project();
    let zero = Scripted::new(
        "local-a",
        vec![http_body(
            500,
            &format!("{{\"error\":\"{CANARY} prompt-fragment-5e1d\"}}\nsecond line"),
        )],
    );
    let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    let mut words = vec![outcome.reason.clone().unwrap_or_default()];
    words.push(j.failure().body.words().to_string());
    words.push(j.failure().title.clone());
    words.extend(j.calls.iter().filter_map(|c| {
        c.left_words
            .as_ref()
            .map(|w| am_store::person_words(w).to_string())
    }));
    words.extend(j.steps.iter().filter_map(|s| s.output.clone()));
    words.push(j.audit.clone());
    for w in &words {
        assert!(!w.contains(CANARY), "the canary leaked: {w}");
        assert!(!w.contains("second line"), "{w}");
    }

    // A stream error event, then a switch.
    let p = project();
    let server_text = format!("model crashed while reading {CANARY}");
    let zero = Scripted::new("local-a", vec![Act::Protocol(server_text)]);
    let one = Scripted::new("local-b", vec![ok("ok")]);
    let plan = common::plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let all = switches(&p.db);
    let w = assert_switch(
        &all[0],
        ("local-a", "model-0"),
        ("local-b", "model-1"),
        "error",
    );
    assert_eq!(w, "the provider's stream reported an error");
    let j = journal(&p.db, &outcome.run_id);
    assert!(!j.audit.contains(CANARY));
    assert!(!j.audit.contains("model crashed"));
    for c in &j.calls {
        assert!(
            !c.left_words
                .as_ref()
                .map(|w| am_store::person_words(w).to_string())
                .unwrap_or_default()
                .contains(CANARY)
        );
    }
}

/// 2.6's row 16 (AD-25): a 401 whose body holds a registered secret and a
/// prompt fragment: the switch words name 401 and hold none of it.
#[tokio::test(start_paused = true)]
async fn the_switch_entry_holds_no_content() {
    let canary = "sk-canary-fallback-entry-3b8e61d0c4a29f75";
    am_domain::redaction::register(canary);
    let p = project();
    let zero = Scripted::new(
        "local-a",
        vec![http_body(
            401,
            &format!("{{\"error\":\"bad key {canary} for: Do the work.\"}}"),
        )],
    );
    let one = Scripted::new("local-b", vec![ok("ok")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let all = switches(&p.db);
    let words = assert_switch(
        &all[0],
        ("local-a", "model-0"),
        ("local-b", "model-1"),
        "error",
    );
    assert!(words.contains("401"), "{words}");
    let j = journal(&p.db, &outcome.run_id);
    for leaked in [canary, &canary[..20], "bad key", "Do the work."] {
        assert!(
            !j.audit_lines("model.fallback_used")
                .concat()
                .contains(leaked),
            "{leaked}"
        );
    }
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R2 and R6.
// Written before the fixes (tester, 2026-12-01).

/// The fixture tool's id, answering with a file part (a tool result that
/// holds a `File`; DR-231 across turns).
struct FileTool;

impl am_domain::ToolRunner for FileTool {
    fn manifests(&self) -> Vec<am_domain::tool_manifest::ToolManifest> {
        vec![am_domain::tool_manifest::ToolManifest {
            id: FixtureTool::NAME.to_string(),
            class: am_domain::tool_manifest::ActionClass::Read,
            network: am_domain::tool_manifest::NetworkNeed::None,
            max_uses_per_step: 100,
        }]
    }

    fn run(
        &self,
        _call: am_domain::ToolCall,
        _cancel: std::sync::Arc<dyn am_domain::CancelSignal>,
    ) -> am_domain::BoxFuture<Result<UntrustedData, String>> {
        Box::pin(async {
            Ok(UntrustedData::file(
                format!("tool:{}", FixtureTool::NAME),
                FilePart {
                    name: "notes.txt".into(),
                    media_type: "text/plain".into(),
                    bytes: b"a short note".to_vec(),
                },
            ))
        })
    }
}

/// Review round 2, R2 (Q5, DR-231 across turns): turn 1 switches from link
/// 0 to link 1 (a 400, no file yet); link 1 asks for a tool whose result is
/// a file part; turn 2's request holds that `File` part, so it is never
/// sent to the fallback link 1 (the step is refused, or goes back to link
/// 0; either way link 1 never sees a file).
#[tokio::test(start_paused = true)]
async fn a_later_turn_with_a_file_is_never_sent_to_the_fallback() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(400)]);
    let one = Scripted::new("local-b", vec![asks_tool(), ok("never")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run_plan_with_tools(
        &p.store,
        owner(),
        "manual",
        &plan,
        CancellationToken::new(),
        std::sync::Arc::new(FileTool),
    )
    .await
    .unwrap();

    assert!(one.calls() >= 1, "turn 1 switched to link 1: {outcome:?}");
    let with_file: Vec<usize> = one
        .seen()
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.request.file_parts().is_empty())
        .map(|(i, _)| i)
        .collect();
    assert!(
        with_file.is_empty(),
        "no request holding a file part reaches the fallback (calls {with_file:?}): {outcome:?}"
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

/// Review round 2, R6: a failure on the sticky fallback in a later turn
/// names every link tried in the attempt. Turn 1 switches from link 0 (a
/// 400) to link 1, which asks for a tool; turn 2 on link 1 fails (a 400)
/// with no link left. The Failure item names link 0 and link 1 and never
/// says "No fallback was tried".
#[tokio::test(start_paused = true)]
async fn a_later_turn_failure_names_every_link_of_the_attempt() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(400)]);
    let one = Scripted::new("local-b", vec![asks_tool(), http(400)]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run_tools(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls()), (1, 2));
    let j = journal(&p.db, &outcome.run_id);
    let body = &j.failure().body.words();
    assert!(
        body.contains("Link Zero") && body.contains("Link One"),
        "names every link tried: {body}"
    );
    assert!(!body.contains("No fallback was tried"), "{body}");
    assert_settled_once(&p.db, &outcome.run_id);
}
