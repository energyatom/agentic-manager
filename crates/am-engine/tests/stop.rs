//! Epic 3 story 11 in the engine (AD-8, AD-9, AD-10, AD-19, AD-20, AD-24,
//! AD-25; owner answers of 2026-12-02: Q1 a graceful stop only, Q2 release
//! at zero only when the journal proves the call was never sent): a stop is
//! the run's cancel token cancelled; the engine commits one `StopRun` at the
//! next safe point (plan D5), so the step and the run end `cancelled` in one
//! transaction with no reservation left open:
//!
//! - a call in flight settles from the usage the provider reports with its
//!   cancelled outcome, else at its reservation (D6);
//! - a call reserved but not yet marked sent (`sent = no`) is released at 0
//!   and the provider is never called (Q2);
//! - a call marked sent (`sent = yes`) is uncertain and settles at its
//!   reservation, never released (Q2);
//! - each call commits `sent = yes` after its reservation and before
//!   `provider.stream` is called (D7, AD-8);
//! - a provider that ignores the cancel is cut off after `STOP_GRACE`
//!   (500 ms), so the step ends within 1 s;
//! - a stop during the window read, the limiter wait or a retry backoff
//!   reserves nothing more; before a fallback it never switches; between
//!   steps the next step stays `queued`; a `table_write` in flight commits
//!   once and no model call follows;
//! - the stop is audited as the plan's person (`RunPlan.stopped_by`);
//! - a stopped run is final: `resume_run` and `continue_run` send nothing.
//!
//! The API pinned here (tester, 2026-12-02; the plan's Code Map, "Names the
//! red-run tests compile against"):
//!
//! ```text
//! am_engine::run::RunPlan { .., stopped_by: Actor }
//! am_engine::run::RunOutcome { status: "cancelled", .. }          // a stopped run
//! am_engine::run::STOP_GRACE: Duration                           // 500 ms
//! am_store::CallRow { .., sent: Option<String> }                 // "no" | "yes" | None
//! CallRow.status == "released"                                   // Q2's release
//! audit: run.cancelled (args `was`, `by`), model_call.released
//! am_testkit::ScriptedTurn::usage_on_cancel(self, Usage) -> Self
//! am_testkit::ScriptedTurn::ignoring_cancel(self) -> Self
//! ```
//!
//! The rig is `tests/common`. Timing: the stream tests whose bound is the
//! ticket's wall-clock 1 s (E1, E3) run on real time (multi-threaded
//! runtime), since paused time would make the bound meaningless; the others
//! run on tokio's paused clock. No network, no real model. Written before
//! the stop exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::local::{ContextWindows, WindowRead};
use am_domain::rows::{ColumnKind, ColumnSpec, DeclaredTable, PreparedRow, RowTool};
use am_domain::{Actor, BoxFuture, StopReason, ToolSpec, Usage};
use am_engine::run::{
    CommitProbe, RunOutcome, RunPlan, STOP_GRACE, StepPlan, continue_run, run_plan, run_plan_probed,
};
use am_store::{CallRow, Reader};
use am_testkit::{FakeLlm, ScriptedTurn};
use common::*;
use tokio_util::sync::CancellationToken;

// ------------------------------------------------------------ the rig

/// The person the stops below are recorded as when the test does not say.
fn someone_else() -> Actor {
    Actor::Human {
        person: "someone-else".into(),
        hat: "Owner".into(),
    }
}

/// Cloud terms, so every reservation is above 0 in both currencies.
fn cloud() -> am_domain::money::CallPrice {
    priced(3_000_000, 15_000_000)
}

/// The step `key` on `llm` (Account `fake`), priced, with no fallback.
fn on_fake(key: &str, llm: &Arc<FakeLlm>) -> StepPlan {
    let unused = Scripted::new("unused", vec![ok("never")]);
    StepPlan {
        provider: llm.clone(),
        ..step_on(key, &unused, cloud(), vec![])
    }
}

/// A one-step plan on `llm`, stopped as the owner.
fn one_step(llm: &Arc<FakeLlm>) -> RunPlan {
    plan(vec![on_fake("work", llm)], limits_with(Zero))
}

/// A marker file in its own folder (kept alive by the returned dir).
fn marker() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("streaming");
    (dir, path)
}

/// Waits (real time) for `marker`, then cancels `stop`; returns when it
/// cancelled.
async fn stop_when(marker: &Path, stop: &CancellationToken) -> jiff::Timestamp {
    let started = std::time::Instant::now();
    while !marker.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the call never streamed"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let t0 = jiff::Timestamp::now();
    stop.cancel();
    t0
}

/// Cancels `stop` after `d` on tokio's clock.
fn stop_after(stop: &CancellationToken, d: Duration) {
    let stopper = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(d).await;
        stopper.cancel();
    });
}

fn the_call(j: &Journal) -> &CallRow {
    assert_eq!(j.calls.len(), 1, "one call: {:#?}", j.calls);
    &j.calls[0]
}

/// The stopped run's shape every test ends with (AD-8, owner): outcome,
/// run and the step `key` `cancelled`, the run finished, nothing reserved.
fn assert_stopped(p: &Project, outcome: &RunOutcome, key: &str) -> Journal {
    assert_eq!(outcome.status, "cancelled", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.run.status, "cancelled", "{:?}", j.run);
    assert!(j.run.finished_at.is_some(), "the run is finished");
    let step = j
        .steps
        .iter()
        .find(|s| s.step_key == key)
        .unwrap_or_else(|| panic!("no step {key}: {:#?}", j.steps));
    assert_eq!(step.status, "cancelled", "{step:#?}");
    assert!(step.finished_at.is_some(), "{step:#?}");
    assert!(
        j.calls.iter().all(|c| c.settled),
        "no call left open: {:#?}",
        j.calls
    );
    assert!(
        j.ledger.iter().all(|l| l.state != "reserved"),
        "no reservation left open: {:#?}",
        j.ledger
    );
    assert!(
        j.failures().is_empty(),
        "a stop raises no Failure item: {:#?}",
        j.items
    );
    // One `run.cancelled` for this run (counted per run id: E7's two runs
    // share one store; manager-approved fix, 2026-12-02).
    assert_eq!(
        j.audit_lines("run.cancelled")
            .iter()
            .filter(|l| l.contains(&format!("\"target\":\"{}\"", outcome.run_id)))
            .count(),
        1,
        "{}",
        j.audit
    );
    j
}

fn assert_at_reservation(j: &Journal, call: &CallRow) {
    let entry = j.entry_of(&call.id);
    assert!(entry.reserved_micro_usd > 0, "{entry:#?}");
    assert_eq!(entry.settled_micro_usd, Some(entry.reserved_micro_usd));
    assert_eq!(entry.settled_micro_company, entry.reserved_micro_company);
    assert_ne!(call.status, "released", "{call:#?}");
}

// ------------------------------------------------------------ E1

/// E1, matrix row 1 (ticket verify at the engine): a stop while the call
/// streams cancels the step and the run; the call (marked sent) settles at
/// its reservation; the step's `finished_at` is within 1 s of the stop; the
/// rows and the journal stay.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_mid_stream_cancels_the_step_and_the_run_with_the_call_settled() {
    let p = project();
    let (_dir, streaming) = marker();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("a partial answer").hang_after(1, &streaming),
    ]));
    let plan = one_step(&llm);
    let stop = CancellationToken::new();

    let (outcome, t0) = tokio::join!(
        run_plan(&p.store, owner(), "manual", &plan, stop.clone()),
        stop_when(&streaming, &stop)
    );
    let outcome = outcome.unwrap();

    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_eq!(call.sent.as_deref(), Some("yes"), "{call:#?}");
    assert_at_reservation(&j, call);
    let finished: jiff::Timestamp = j.steps[0].finished_at.as_deref().unwrap().parse().unwrap();
    let took = finished.duration_since(t0);
    assert!(
        took < jiff::SignedDuration::from_secs(1),
        "the step ends within 1 s of the stop: {took:?}"
    );
    assert_eq!(llm.calls(), 1, "nothing re-sent");
    assert_ne!(
        j.steps[0].output.as_deref(),
        Some("a "),
        "the partial text is not the step's output"
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E2

/// E2, matrix row 2 (D6, AD-9): usage the provider reports with its
/// cancelled outcome is priced: the call settles at that usage, not at the
/// reservation.
#[tokio::test(start_paused = true)]
async fn a_stop_mid_stream_settles_at_the_usage_the_provider_reports() {
    let p = project();
    let (_dir, streaming) = marker();
    let reported = Usage {
        input_tokens: 120,
        output_tokens: 7,
    };
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("a partial answer")
            .hang_after(1, &streaming)
            .usage_on_cancel(reported),
    ]));
    let plan = one_step(&llm);
    let stop = CancellationToken::new();
    stop_after(&stop, Duration::from_secs(1));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_eq!(call.input_tokens, Some(120), "{call:#?}");
    assert_eq!(call.output_tokens, Some(7), "{call:#?}");
    let entry = j.entry_of(&call.id);
    // 120 × 3 + 7 × 15 micro-USD per token: priced at the reported usage.
    assert_eq!(
        entry.settled_micro_usd,
        Some(120 * 3 + 7 * 15),
        "{entry:#?}"
    );
    assert!(entry.settled_micro_usd < Some(entry.reserved_micro_usd));
    assert_ne!(call.status, "released");
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E3

/// E3, matrix row 3 (D5): a provider that ignores the cancel is cut off
/// after `STOP_GRACE` (500 ms): the call settles at its reservation and the
/// run returns within 1 s of the stop, on real time.
#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_ignores_the_stop_is_cut_off_within_one_second() {
    assert_eq!(STOP_GRACE, Duration::from_millis(500));
    let p = project();
    let (_dir, streaming) = marker();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("never ends")
            .hang_after(1, &streaming)
            .ignoring_cancel(),
    ]));
    let plan = one_step(&llm);
    let stop = CancellationToken::new();

    let run = async {
        let outcome = run_plan(&p.store, owner(), "manual", &plan, stop.clone()).await;
        (outcome, std::time::Instant::now())
    };
    let stopper = async {
        let t0 = stop_when(&streaming, &stop).await;
        (t0, std::time::Instant::now())
    };
    let ((outcome, ended), (t0, stopped)) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(run, stopper)
    })
    .await
    .expect("the stop cuts a deaf provider off; without it the run never ends");
    let outcome = outcome.unwrap();

    let took = ended - stopped;
    assert!(
        took >= STOP_GRACE && took < Duration::from_secs(1),
        "cut off after the grace, within 1 s: {took:?}"
    );
    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_at_reservation(&j, call);
    let finished: jiff::Timestamp = j.steps[0].finished_at.as_deref().unwrap().parse().unwrap();
    assert!(finished.duration_since(t0) < jiff::SignedDuration::from_secs(1));
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E4, E5

/// A probe that cancels `stop` (once) right after the first commit whose
/// journal holds an open call whose `sent` is `want`.
fn stop_at_sent(db: &Path, stop: &CancellationToken, want: &'static str) -> CommitProbe {
    let db = db.to_path_buf();
    let stop = stop.clone();
    let fired = Arc::new(AtomicBool::new(false));
    Arc::new(move |_n: u64| {
        if fired.load(Ordering::SeqCst) {
            return;
        }
        let reader = Reader::open(&db).unwrap();
        let open = reader
            .runs()
            .unwrap()
            .iter()
            .flat_map(|r| reader.calls_for_run(&r.id).unwrap())
            .any(|c| !c.settled && c.sent.as_deref() == Some(want));
        if open {
            fired.store(true, Ordering::SeqCst);
            stop.cancel();
        }
    })
}

/// E4, matrix row 4 (Q2): stopped right after the reservation commits and
/// before the `sent` mark: the journal proves the call was never sent, so
/// it is `released` at 0 in both currencies (`model_call.released`) and the
/// provider is never called.
#[tokio::test(start_paused = true)]
async fn a_stop_after_the_reservation_and_before_the_sent_mark_releases_it_and_sends_nothing() {
    let p = project();
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("never sent")]));
    let plan = one_step(&llm);
    let stop = CancellationToken::new();

    let outcome = run_plan_probed(
        &p.store,
        owner(),
        "manual",
        &plan,
        stop.clone(),
        None,
        stop_at_sent(&p.db, &stop, "no"),
    )
    .await
    .unwrap();

    assert_eq!(llm.calls(), 0, "the provider is never called");
    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_eq!(call.status, "released", "{call:#?}");
    assert_eq!(call.sent.as_deref(), Some("no"), "{call:#?}");
    assert!(call.settled && call.settled_at.is_some(), "{call:#?}");
    let entry = j.entry_of(&call.id);
    assert!(entry.reserved_micro_usd > 0, "{entry:#?}");
    assert_eq!(entry.settled_micro_usd, Some(0), "{entry:#?}");
    assert_eq!(entry.settled_micro_company, Some(0), "{entry:#?}");
    let released = j.audit_lines("model_call.released");
    assert_eq!(released.len(), 1, "{}", j.audit);
    assert!(released[0].contains(&call.id), "{}", released[0]);
    assert!(j.audit_lines("model_call.lost").is_empty(), "{}", j.audit);
}

/// E5, matrix row 5 (Q2, uncertain): stopped right after the `sent` mark
/// commits and before `stream`: the call may have been sent, so it settles
/// at its reservation and is never released.
#[tokio::test(start_paused = true)]
async fn a_stop_after_the_sent_mark_settles_at_the_reservation() {
    let p = project();
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("never sent")]));
    let plan = one_step(&llm);
    let stop = CancellationToken::new();

    let outcome = run_plan_probed(
        &p.store,
        owner(),
        "manual",
        &plan,
        stop.clone(),
        None,
        stop_at_sent(&p.db, &stop, "yes"),
    )
    .await
    .unwrap();

    assert_eq!(llm.calls(), 0, "the stop lands before `stream`");
    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_eq!(call.sent.as_deref(), Some("yes"), "{call:#?}");
    assert_at_reservation(&j, call);
    assert!(
        j.audit_lines("model_call.released").is_empty(),
        "never released: {}",
        j.audit
    );
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E6

/// E6 (D7, AD-8: the transition commits before the side effect): every
/// call of a run, retries and fallback tries included, is journaled
/// `sent = yes` before its provider's `stream` is called; a finished call
/// keeps `yes`.
#[tokio::test(start_paused = true)]
async fn each_call_is_marked_sent_before_its_stream_starts() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(503), http(400)]);
    let one = Scripted::new("local-b", vec![ok("from the fallback"), ok("second")]);
    let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
    for provider in [&zero, &one] {
        let db = p.db.clone();
        let seen = seen.clone();
        provider.probe(move || {
            let reader = Reader::open(&db).unwrap();
            let open: Vec<CallRow> = reader
                .runs()
                .unwrap()
                .iter()
                .flat_map(|r| reader.calls_for_run(&r.id).unwrap())
                .filter(|c| !c.settled)
                .collect();
            assert_eq!(open.len(), 1, "the call in flight: {open:#?}");
            seen.lock().unwrap().push(open[0].sent.clone());
        });
    }
    let plan = plan(
        vec![
            step_on(
                "work",
                &zero,
                local(),
                vec![link(&one, "model-1", "Link One", local())],
            ),
            step_on("next", &one, local(), vec![]),
        ],
        limits_with(Zero),
    );

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 4, "503, 400, the fallback, then `next`");
    assert!(
        seen.iter().all(|s| s.as_deref() == Some("yes")),
        "each call is marked sent before its stream: {seen:?}"
    );
    let j = journal(&p.db, &outcome.run_id);
    assert!(
        j.calls.iter().all(|c| c.sent.as_deref() == Some("yes")),
        "{:#?}",
        j.calls
    );
}

// ------------------------------------------------------------ E7

/// A window read that never answers (only the stop ends the wait).
struct NeverAnswers;

impl ContextWindows for NeverAnswers {
    fn window(&self, _account: String, _model: String) -> BoxFuture<WindowRead> {
        Box::pin(std::future::pending())
    }
}

/// E7, matrix row 7 (D5): a stop during the window read, or while the turn
/// waits on its Account's limiter, ends the step `cancelled` with no call
/// row and no reservation; the provider is never called.
#[tokio::test(start_paused = true)]
async fn a_stop_during_a_window_read_or_a_limiter_wait_reserves_nothing() {
    // The window read.
    let p = project();
    let model = Scripted::new("local-lmstudio", vec![ok("never")]);
    let plan_w = RunPlan {
        windows: Some(Arc::new(NeverAnswers) as Arc<dyn ContextWindows>),
        ..plan(vec![step(&model, vec![])], limits_with(Zero))
    };
    let stop = CancellationToken::new();
    stop_after(&stop, Duration::from_secs(1));

    let outcome = run_plan(&p.store, owner(), "manual", &plan_w, stop)
        .await
        .unwrap();

    let j = assert_stopped(&p, &outcome, "work");
    assert!(j.calls.is_empty(), "no call row: {:#?}", j.calls);
    assert!(j.ledger.is_empty(), "no reservation: {:#?}", j.ledger);
    assert_eq!(model.calls(), 0);

    // The limiter: R1 holds the one local slot with a hanging call; R2
    // waits for it and is stopped while it waits.
    let p = project();
    let shared = limits_with(Zero);
    let holder = Scripted::new("local-ollama", vec![Act::Hang]);
    let waiter = Scripted::new("local-ollama", vec![ok("never")]);
    let plan_1 = plan_of("wf-one", vec![step(&holder, vec![])], shared.clone());
    let plan_2 = plan_of("wf-two", vec![step(&waiter, vec![])], shared.clone());
    let (stop_1, stop_2) = (CancellationToken::new(), CancellationToken::new());
    stop_after(&stop_2, Duration::from_secs(1));
    stop_after(&stop_1, Duration::from_secs(5));

    let (r1, r2) = tokio::join!(
        run_plan(&p.store, owner(), "manual", &plan_1, stop_1),
        run_plan(&p.store, owner(), "manual", &plan_2, stop_2)
    );
    let (r1, r2) = (r1.unwrap(), r2.unwrap());

    let j2 = assert_stopped(&p, &r2, "work");
    assert!(j2.calls.is_empty(), "R2 reserved nothing: {:#?}", j2.calls);
    assert!(j2.ledger.is_empty(), "{:#?}", j2.ledger);
    assert_eq!(waiter.calls(), 0);
    let j1 = assert_stopped(&p, &r1, "work");
    // R1's call is on a local Account, so its reservation is 0 and
    // `assert_at_reservation`'s "above 0" cannot hold (2026-12-02, found
    // after E7's run-id fix): it settles at its reservation, sent, never
    // released.
    let call = the_call(&j1);
    let entry = j1.entry_of(&call.id);
    assert_eq!(entry.settled_micro_usd, Some(entry.reserved_micro_usd));
    assert_eq!(entry.settled_micro_company, entry.reserved_micro_company);
    assert_eq!(call.sent.as_deref(), Some("yes"), "{call:#?}");
    assert_ne!(call.status, "released", "{call:#?}");
}

// ------------------------------------------------------------ E8

/// E8, matrix row 8 (D5): a stop during a retry backoff makes no further
/// try: the failed try stays settled at its reservation, its words claim no
/// retry, and the step and the run are `cancelled`.
#[tokio::test(start_paused = true)]
async fn a_stop_during_a_retry_backoff_cancels_without_another_try() {
    let p = project();
    let zero = Scripted::new("cloud-a", vec![http(503), ok("never")]);
    let plan = plan(
        vec![step_on("work", &zero, cloud(), vec![])],
        limits_with(Ceiling),
    );
    let stop = CancellationToken::new();
    // The first try fails at once; the backoff is 1 s.
    stop_after(&stop, Duration::from_millis(500));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert_eq!(zero.calls(), 1, "no further try");
    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_at_reservation(&j, call);
    let words = call
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap_or_default();
    assert!(!words.contains("retried in"), "{words}");
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E9

/// E9, matrix row 9 (D5): stopped while link 0's try fails with a
/// permanent error, the step is about to switch: no `model.fallback_used`,
/// the fallback is never called, and the step ends `cancelled`.
#[tokio::test(start_paused = true)]
async fn a_stop_before_a_fallback_never_switches() {
    let p = project();
    let zero = Scripted::new("local-a", vec![http(400)]);
    let one = Scripted::new("local-b", vec![ok("never")]);
    let stop = CancellationToken::new();
    {
        let stop = stop.clone();
        // The stop lands while link 0's try is in flight; its answer is a
        // permanent error that would switch.
        zero.probe(move || stop.cancel());
    }
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert_eq!(zero.calls(), 1);
    assert_eq!(one.calls(), 0, "the fallback is never called");
    assert!(switches(&p.db).is_empty(), "no model.fallback_used");
    let j = assert_stopped(&p, &outcome, "work");
    for c in &j.calls {
        let words = c
            .left_words
            .as_ref()
            .map(|w| am_store::person_words(w).to_string())
            .unwrap_or_default();
        assert!(!words.contains("used fallback"), "{words}");
    }
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E10

/// E10, matrix row 10 (plan decision 1): stopped right after step 1 succeeded, before
/// step 2 starts: the run is `cancelled`, step 1 keeps `succeeded` and its
/// output, step 2 stays `queued` (never started) and its model is never
/// called.
#[tokio::test(start_paused = true)]
async fn a_stop_between_steps_starts_no_next_step() {
    let p = project();
    let first = Scripted::new("local-a", vec![ok("step one's answer")]);
    let second = Scripted::new("local-b", vec![ok("never")]);
    let plan = plan(
        vec![
            step_on("one", &first, local(), vec![]),
            step_on("two", &second, local(), vec![]),
        ],
        limits_with(Zero),
    );
    let stop = CancellationToken::new();
    let probe: CommitProbe = {
        let db = p.db.clone();
        let stop = stop.clone();
        Arc::new(move |_n: u64| {
            let reader = Reader::open(&db).unwrap();
            let done = reader.runs().unwrap().iter().any(|r| {
                reader
                    .steps(&r.id)
                    .unwrap()
                    .iter()
                    .any(|s| s.step_key == "one" && s.status == "succeeded")
            });
            if done {
                stop.cancel();
            }
        })
    };

    let outcome = run_plan_probed(&p.store, owner(), "manual", &plan, stop, None, probe)
        .await
        .unwrap();

    assert_eq!(outcome.status, "cancelled", "{outcome:?}");
    assert_eq!(second.calls(), 0);
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.run.status, "cancelled");
    assert!(j.run.finished_at.is_some());
    let one = j.steps.iter().find(|s| s.step_key == "one").unwrap();
    assert_eq!(one.status, "succeeded");
    assert_eq!(one.output.as_deref(), Some("step one's answer"));
    let two = j.steps.iter().find(|s| s.step_key == "two").unwrap();
    assert_eq!(two.status, "queued", "{two:#?}");
    assert_eq!(two.started_at, None);
    assert_eq!(j.audit_lines("run.cancelled").len(), 1, "{}", j.audit);
    assert!(j.ledger.iter().all(|l| l.state != "reserved"));
}

// ------------------------------------------------------------ E11

/// A row tool (test-local: am-engine does not depend on am-tools) that
/// cancels the run's token while it prepares the write (the stop lands
/// while `table_write` is in flight), then inserts one row.
struct StopsWhileWriting(CancellationToken);

impl RowTool for StopsWhileWriting {
    fn spec(&self, table: &DeclaredTable) -> ToolSpec {
        ToolSpec {
            name: "table_write".into(),
            description: format!("Writes a row of {}.", table.id),
            input_schema_json: "{\"type\":\"object\"}".into(),
        }
    }
    fn prepare(
        &self,
        _arguments_json: &str,
        _table: &DeclaredTable,
    ) -> Result<PreparedRow, String> {
        self.0.cancel();
        Ok(PreparedRow::Insert {
            data_json: r#"{"ref":"r-1"}"#.into(),
        })
    }
}

/// E11, matrix row 11 (D5: an engine write is never raced): a stop while
/// `table_write` runs lets the write commit once (one row, one after-image,
/// the tool call `succeeded`); no model call follows, and the step and the
/// run end `cancelled`.
#[tokio::test(start_paused = true)]
async fn a_stop_during_a_table_write_commits_it_once_and_calls_no_model_after() {
    let p = project();
    let writer = Scripted::new(
        "local-a",
        vec![
            Act::Reply {
                text: "recording".into(),
                tool: Some((
                    "table_write".into(),
                    r#"{"table":"entries","data":{"ref":"r-1"}}"#.into(),
                )),
                usage: Some(Usage {
                    input_tokens: 10,
                    output_tokens: 2,
                }),
                stop: StopReason::ToolUse,
            },
            ok("never"),
        ],
    );
    let stop = CancellationToken::new();
    let step = StepPlan {
        table: Some(DeclaredTable {
            id: "entries".into(),
            team: "core".into(),
            columns: vec![ColumnSpec {
                id: "ref".into(),
                kind: ColumnKind::Text,
                required: false,
                values: vec![],
            }],
        }),
        grants: ["table_write".to_string()].into_iter().collect(),
        ..step(&writer, vec![])
    };
    let plan = RunPlan {
        row_tool: Some(Arc::new(StopsWhileWriting(stop.clone()))),
        ..plan(vec![step], limits_with(Zero))
    };

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert_eq!(writer.calls(), 1, "no model call after the write");
    let j = assert_stopped(&p, &outcome, "work");
    let reader = Reader::open(&p.db).unwrap();
    let rows = reader.table_rows_of("entries").unwrap();
    assert_eq!(rows.len(), 1, "the write committed once");
    let tools = reader.tool_calls(&j.steps[0].id).unwrap();
    assert_eq!(tools.len(), 1, "{tools:#?}");
    assert_eq!(tools[0].status, "succeeded", "{tools:#?}");
    assert_settled_once(&p.db, &outcome.run_id);
}

// ------------------------------------------------------------ E12

/// E12 (D4, AD-24, AD-25): the stop is committed as the plan's person
/// (`RunPlan.stopped_by`), not the person who started the run and never as
/// `System`; `run.cancelled` holds `was` (`running`) and `by`, ids only.
#[tokio::test(start_paused = true)]
async fn a_stop_is_recorded_as_the_plans_person() {
    let p = project();
    let (_dir, streaming) = marker();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("a partial answer").hang_after(1, &streaming),
    ]));
    let plan = RunPlan {
        stopped_by: someone_else(),
        ..one_step(&llm)
    };
    let stop = CancellationToken::new();
    stop_after(&stop, Duration::from_secs(1));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    let j = assert_stopped(&p, &outcome, "work");
    let line = j.audit_lines("run.cancelled")[0];
    assert!(line.contains("\"person\":\"someone-else\""), "{line}");
    assert!(line.contains("\"kind\":\"human\""), "{line}");
    assert!(line.contains("\"was\":\"running\""), "{line}");
    assert!(line.contains("\"by\":"), "{line}");
    assert!(!line.contains("partial"), "no text in the audit: {line}");
    let created = j.audit_lines("run.created");
    assert!(
        created.iter().all(|l| !l.contains("someone-else")),
        "the start stays the owner's: {created:?}"
    );
}

// ------------------------------------------------------------ E13

/// E13, matrix row 17 (plan decision 1, AD-8: `cancelled` is terminal): after a stop
/// mid-stream, `resume_run` and `continue_run` send nothing and change
/// nothing: the run stays `cancelled`, the provider is not called again and
/// the call rows are as the stop left them.
#[tokio::test(start_paused = true)]
async fn a_stopped_run_is_never_resumed_or_continued() {
    let p = project();
    let (_dir, streaming) = marker();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("a partial answer").hang_after(1, &streaming),
        ScriptedTurn::text("never sent again"),
    ]));
    let plan = one_step(&llm);
    let stop = CancellationToken::new();
    stop_after(&stop, Duration::from_secs(1));
    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();
    let before = assert_stopped(&p, &outcome, "work");
    assert_eq!(llm.calls(), 1);

    let resumed = am_engine::resume::resume_run(
        &p.store,
        &outcome.run_id,
        &plan,
        CancellationToken::new(),
        owner(),
    )
    .await;
    match &resumed {
        Err(_) => {}
        Ok(r) => assert_eq!(r.outcome.status, "cancelled", "{r:?}"),
    }
    let continued = continue_run(&p.store, &outcome.run_id, &plan, CancellationToken::new()).await;
    assert!(
        continued.is_err() || continued.as_ref().unwrap().status == "cancelled",
        "{continued:?}"
    );

    assert_eq!(llm.calls(), 1, "nothing sent after the stop");
    let after = journal(&p.db, &outcome.run_id);
    assert_eq!(after.run.status, "cancelled");
    assert_eq!(after.calls, before.calls, "the call rows are unchanged");
    assert_eq!(after.steps, before.steps, "the steps are unchanged");
    assert_eq!(after.ledger, before.ledger);
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .interrupted_runs()
            .unwrap()
            .iter()
            .all(|r| r.id != outcome.run_id),
        "a stopped run is not interrupted"
    );
}

// ------------------------------------------------------------ review round 1
//
// Story 3.11 review round 1 (manager triage, 2026-12-02): R6, R8, R11.
// Written before the fixes (tests first).

/// Review R6: a `StopRun` the store refuses leaves the run unfinished
/// (interrupted: its call open, its step running); the engine never
/// finishes it as the System in separate transactions. A person's stop
/// through the store then ends it whole.
#[tokio::test(start_paused = true)]
async fn a_refused_stop_leaves_the_run_unfinished_and_writes_nothing_as_the_system() {
    let p = project();
    let model = Scripted::new("cloud-a", vec![Act::Hang]);
    // A plan whose stopper is not a person: the store refuses its StopRun.
    let plan = RunPlan {
        stopped_by: Actor::System {
            component: "engine".into(),
        },
        ..plan(
            vec![step_on("work", &model, cloud(), vec![])],
            limits_with(Zero),
        )
    };
    let stop = CancellationToken::new();
    stop_after(&stop, Duration::from_secs(1));

    let refused = run_plan(&p.store, owner(), "manual", &plan, stop).await;

    let Err(am_engine::run::RunError::Stopped { run_id, status, .. }) = refused else {
        panic!("the refused stop is an error: {refused:?}");
    };
    assert_eq!(status, "running", "the run is left unfinished");
    let j = journal(&p.db, &run_id);
    assert_eq!(j.run.status, "running", "{:?}", j.run);
    assert!(j.run.finished_at.is_none(), "{:?}", j.run);
    assert_eq!(j.steps[0].status, "running", "{:?}", j.steps);
    let call = the_call(&j);
    assert!(!call.settled, "the call stays open for the person's stop");
    assert_eq!(call.sent.as_deref(), Some("yes"));
    for action in [
        "run.finished",
        "step.finished",
        "model_call.lost",
        "run.cancelled",
    ] {
        assert!(j.audit_lines(action).is_empty(), "no {action}: {}", j.audit);
    }

    // The person's stop through the store (`agentic stop`'s direct path).
    p.store
        .writer()
        .exec(
            owner(),
            am_store::WriteCommand::StopRun {
                run_id: run_id.clone(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap();
    let j = journal(&p.db, &run_id);
    assert_eq!(j.run.status, "cancelled");
    assert_at_reservation(&j, the_call(&j));
}

/// A provider whose `stream` cancels the run's token before it returns
/// its future, and records whether that future was ever polled.
struct CancelsOnStream {
    run: CancellationToken,
    polled: Arc<AtomicBool>,
}

impl am_domain::LlmProvider for CancelsOnStream {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        "cloud-a".into()
    }
    fn capabilities(&self, _model: &str) -> am_domain::ModelCapabilities {
        am_domain::ModelCapabilities::default()
    }
    fn check_file_parts(
        &self,
        _request: &am_domain::ChatRequest,
    ) -> Result<(), am_domain::ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        _request: am_domain::ChatRequest,
        cancel: Arc<dyn am_domain::CancelSignal>,
        _sink: Arc<dyn am_domain::EventSink>,
    ) -> BoxFuture<Result<am_domain::ChatOutcome, am_domain::ProviderError>> {
        self.run.cancel();
        let polled = self.polled.clone();
        Box::pin(async move {
            polled.store(true, Ordering::SeqCst);
            cancel.cancelled().await;
            Ok(am_domain::ChatOutcome {
                text: String::new(),
                tool_calls: vec![],
                usage: None,
                stop: StopReason::Cancelled,
                reasoning_chars: 0,
            })
        })
    }
}

/// Review R8: a call the stop reaches before its future was ever polled is
/// dropped without being polled (nothing more is sent); it was marked
/// sent, so it settles at its reservation, never released (Q2).
#[tokio::test(start_paused = true)]
async fn a_call_stopped_before_its_first_poll_is_never_polled() {
    let p = project();
    let stop = CancellationToken::new();
    let polled = Arc::new(AtomicBool::new(false));
    let provider = Arc::new(CancelsOnStream {
        run: stop.clone(),
        polled: polled.clone(),
    });
    let unused = Scripted::new("unused", vec![ok("never")]);
    let plan = plan(
        vec![StepPlan {
            provider,
            ..step_on("work", &unused, cloud(), vec![])
        }],
        limits_with(Zero),
    );

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    assert!(
        !polled.load(Ordering::SeqCst),
        "the call's future is dropped unpolled"
    );
    let j = assert_stopped(&p, &outcome, "work");
    let call = the_call(&j);
    assert_eq!(call.sent.as_deref(), Some("yes"));
    assert_at_reservation(&j, call);
}

/// A window read that cancels the run's token and answers a window too
/// small for any request: without a check, the engine would raise the
/// overflow Question after the stop.
struct StopsThenTooSmall {
    run: CancellationToken,
}

impl ContextWindows for StopsThenTooSmall {
    fn window(&self, _account: String, _model: String) -> BoxFuture<WindowRead> {
        let run = self.run.clone();
        Box::pin(async move {
            run.cancel();
            WindowRead::Known(am_domain::local::KnownWindow {
                tokens: 8,
                source: am_domain::local::WindowSource::Loaded,
                warning: None,
                thinks: false,
            })
        })
    }
}

/// Review R11: the cancel token is checked right before a gate item is
/// created; a stop that landed there ends the step `cancelled` with no
/// Question (or Review) item.
#[tokio::test(start_paused = true)]
async fn a_stop_just_before_a_question_is_raised_raises_no_item() {
    let p = project();
    let model = Scripted::new("local-lmstudio", vec![ok("never")]);
    let stop = CancellationToken::new();
    let plan = RunPlan {
        windows: Some(Arc::new(StopsThenTooSmall { run: stop.clone() }) as Arc<dyn ContextWindows>),
        ..plan(vec![step(&model, vec![])], limits_with(Zero))
    };

    let outcome = run_plan(&p.store, owner(), "manual", &plan, stop)
        .await
        .unwrap();

    let j = assert_stopped(&p, &outcome, "work");
    assert!(
        j.items.is_empty(),
        "no item is raised after a stop: {:#?}",
        j.items
    );
    assert!(j.calls.is_empty(), "{:#?}", j.calls);
    assert_eq!(model.calls(), 0);
}

// ------------------------------------------------------------ owner answer
//
// Owner, 2026-12-02 (verbatim): "Only a signal sent by agentic stop ends a
// run for good and is recorded as my stop. Any other signal, including
// Ctrl-C, SIGHUP and plain SIGTERM, leaves the run interrupted and
// resumable, as in 3.9, and prints how to resume or stop it." In the
// engine: a run driven under a `StopAsk` asked `Interrupt` is left exactly
// as a kill leaves it (3.9's interrupted run): nothing is written at its
// safe point. Written before the change (tests first).

/// An interrupt (not `agentic stop`'s marked stop) mid-stream: the engine
/// answers `RunError::Interrupted` and writes nothing: the run and the step
/// stay `running`, the call stays open (resume settles it as 3.9 does), no
/// `run.cancelled`, `run.finished` or settlement is written.
#[tokio::test(start_paused = true)]
async fn an_interrupt_leaves_the_run_interrupted_and_writes_nothing() {
    let p = project();
    let model = Scripted::new("cloud-a", vec![Act::Hang]);
    let plan = plan(
        vec![step_on("work", &model, cloud(), vec![])],
        limits_with(Zero),
    );
    let stop = CancellationToken::new();
    let ask = am_engine::stop::StopAsk::new();
    {
        let (stop, ask) = (stop.clone(), ask.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            ask.ask(am_engine::stop::StopBy::Interrupt);
            stop.cancel();
        });
    }

    let interrupted =
        am_engine::stop::asked_through(ask, run_plan(&p.store, owner(), "manual", &plan, stop))
            .await;

    let Err(am_engine::run::RunError::Interrupted { run_id }) = interrupted else {
        panic!("an interrupt leaves the run interrupted: {interrupted:?}");
    };
    let j = journal(&p.db, &run_id);
    assert_eq!(j.run.status, "running", "{:?}", j.run);
    assert!(j.run.finished_at.is_none());
    assert_eq!(j.steps[0].status, "running");
    let call = the_call(&j);
    assert!(!call.settled, "the call stays open, as after a kill");
    assert_eq!(call.sent.as_deref(), Some("yes"));
    for action in [
        "run.cancelled",
        "run.finished",
        "step.finished",
        "model_call.settled",
        "model_call.lost",
        "model_call.released",
    ] {
        assert!(j.audit_lines(action).is_empty(), "no {action}: {}", j.audit);
    }
}

// ------------------------------------------------------------ review round 2

/// Review round 2, N2: once the drive returns, the ask names no run as
/// driven any more (a stop request for the finished run is not taken).
#[tokio::test(start_paused = true)]
async fn the_driven_run_is_cleared_when_the_drive_returns() {
    let p = project();
    let model = Scripted::new("cloud-a", vec![ok("done")]);
    let plan = plan(
        vec![step_on("work", &model, cloud(), vec![])],
        limits_with(Zero),
    );
    let ask = am_engine::stop::StopAsk::new();

    let outcome = am_engine::stop::asked_through(
        ask.clone(),
        run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new()),
    )
    .await
    .unwrap();

    assert_eq!(outcome.status, "succeeded");
    assert_eq!(ask.driving(), None, "no run is driven after the drive");
}
