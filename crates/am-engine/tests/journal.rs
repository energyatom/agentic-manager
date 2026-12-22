//! The spike-scope journaled executor (`am_engine::journal`): a run settles
//! from usage and a cancel settles at the reservation. Moved here from the
//! module's unit tests in story 3.5 (review T1): the module names no
//! `Instruction::authored`, so a test that needs an `Instruction` lives
//! outside it.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use am_domain::money::{CallPrice, Rate};
use am_domain::{Actor, Instruction};
use am_engine::journal::{LinearWorkflow, create_run, drive_run};
use am_engine::run::RunMoney;
use am_testkit::{FakeLlm, ScriptedTurn};
use tokio_util::sync::CancellationToken;

fn system(component: &str) -> Actor {
    Actor::System {
        component: component.into(),
    }
}

fn step_prompt(step_key: &str, workflow: &str) -> Instruction {
    Instruction::authored(format!(
        "Step {step_key} of workflow {workflow}. Reply with one short line."
    ))
}

fn wf() -> LinearWorkflow {
    LinearWorkflow {
        workflow: "wf".into(),
        steps: vec!["a".into(), "b".into()],
        model: "fake".into(),
        max_output_tokens: 100,
        // Story 3.7: the spike's price is am-domain's `CallPrice`, with a
        // USD rate (the spike's company is in USD).
        price: CallPrice {
            input_micro_usd_per_mtok: 3_000_000,
            output_micro_usd_per_mtok: 15_000_000,
            local: false,
        },
        // Story 3.12 (DR-184): the run's money, as the run driver takes it:
        // the rate and the timezone and `week_start` of its budget week.
        money: RunMoney {
            rate: Rate {
                currency: "USD".into(),
                company_micro_per_usd: Some(1_000_000),
                snapshot: "test".into(),
                prices_updated: None,
            },
            timezone: jiff::tz::TimeZone::UTC,
            week_start: jiff::civil::Weekday::Monday,
            budgets: Default::default(),
        },
        system: Instruction::authored("You are a step in a test workflow."),
        step_prompt,
    }
}

#[tokio::test]
async fn runs_to_success_and_settles_from_usage() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = am_store::Store::open(&db).unwrap();
    let w = store.writer();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("ok")
            .usage(1000, 100)
            .delay(Duration::from_millis(1)),
    ]));
    let run = create_run(&w, system("test"), &wf(), "manual").unwrap();
    let status = drive_run(&db, &w, llm.clone(), &wf(), &run, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(status, "succeeded");
    assert_eq!(llm.calls(), 2);
    let l = store.reader().unwrap().ledger_for_run(&run).unwrap();
    assert!(l.iter().all(|e| e.settled_micro_usd == Some(4500)));
}

/// Story 4.49 (AD-17; DR-421): a provider's error that echoes a masked key
/// is stored, and returned, redacted, whichever adapter made it.
#[tokio::test]
async fn a_provider_error_is_journaled_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = am_store::Store::open(&db).unwrap();
    let w = store.writer();
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        am_domain::ProviderError::Http {
            status: 401,
            body: "Incorrect API key provided: sk-proj-Q7z****w9Kx".into(),
            retry_after_ms: None,
        },
    )]));
    let wf = wf();
    let run = create_run(&w, system("test"), &wf, "manual").unwrap();
    let failed = drive_run(&db, &w, llm, &wf, &run, CancellationToken::new())
        .await
        .expect_err("the call is refused")
        .to_string();
    let steps = am_store::Reader::open(&db).unwrap().steps(&run).unwrap();
    let stored = steps[0].output.clone().expect("the failed step's words");
    for text in [&failed, &stored] {
        assert!(text.contains("401"), "{text}");
        assert!(text.contains("[redacted]"), "{text}");
        assert!(!text.contains("Q7z") && !text.contains("w9Kx"), "{text}");
    }
}

#[tokio::test]
async fn cancel_settles_at_reservation_when_usage_missing() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = am_store::Store::open(&db).unwrap();
    let w = store.writer();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("slow").delay(Duration::from_secs(30)),
    ]));
    let run = create_run(&w, system("test"), &wf(), "manual").unwrap();
    let token = CancellationToken::new();
    let t2 = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        t2.cancel();
    });
    let status = drive_run(&db, &w, llm, &wf(), &run, token).await.unwrap();
    assert_eq!(status, "cancelled");
    let l = store.reader().unwrap().ledger_for_run(&run).unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].settled_micro_usd, Some(l[0].reserved_micro_usd));
}

/// Review triage round 1, R7 (the store slice of story 3.6): the spike's
/// linear workflow runs no seat, so each attempt journals no writes:
/// `attempt_writes` gives `None` (a NULL seat, never an empty one).
#[tokio::test]
async fn a_spike_attempt_journals_no_seat() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = am_store::Store::open(&db).unwrap();
    let w = store.writer();
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let run = create_run(&w, system("test"), &wf(), "manual").unwrap();

    let status = drive_run(&db, &w, llm, &wf(), &run, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(status, "succeeded");
    let reader = store.reader().unwrap();
    let steps = reader.steps(&run).unwrap();
    assert_eq!(steps.len(), 2);
    for step in steps {
        assert_eq!(
            reader.attempt_writes(&step.id).unwrap(),
            None,
            "{}: no seat, so no writes",
            step.step_key
        );
    }
}

/// Story 3.11 review R7 (D7, AD-8): the spike's executor also commits each
/// call's `sent` mark (audited `model_call.sent`) after its reservation and
/// before the provider is called, so no call it made reads as unsent.
#[tokio::test]
async fn the_spike_marks_each_call_sent_before_it_streams() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = am_store::Store::open(&db).unwrap();
    let w = store.writer();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("ok").usage(1000, 100),
    ]));
    let run = create_run(&w, system("test"), &wf(), "manual").unwrap();
    let status = drive_run(&db, &w, llm.clone(), &wf(), &run, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(status, "succeeded");
    let calls = store.reader().unwrap().calls_for_run(&run).unwrap();
    assert_eq!(calls.len(), 2);
    for call in &calls {
        assert_eq!(call.sent.as_deref(), Some("yes"), "{call:#?}");
    }
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    let audit = String::from_utf8(out).unwrap();
    let sent = audit
        .lines()
        .filter(|l| l.contains("\"action\":\"model_call.sent\""))
        .count();
    assert_eq!(sent, 2, "{audit}");
}

/// Story 3.12 (DR-184; AGENTS.md: never hard-code a timezone): the spike's
/// reservations take their budget week in the workflow's timezone and
/// `week_start`, as the run driver's do, not from the UTC week. The
/// timezone here is UTC+14 and the week starts on a day whose week differs
/// from the UTC Monday week now.
#[tokio::test]
async fn the_reserved_week_is_the_workflows_timezone_and_week_start() {
    use am_domain::week::budget_week;
    use jiff::civil::Weekday;
    let tz = jiff::tz::TimeZone::fixed(jiff::tz::offset(14));
    let utc_week = |at| budget_week(at, &jiff::tz::TimeZone::UTC, Weekday::Monday).key();
    let now = jiff::Timestamp::now();
    let week_start = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ]
    .into_iter()
    .find(|ws| budget_week(now, &tz, *ws).key() != utc_week(now))
    .expect("six of seven week starts differ from the UTC Monday week");
    let mut w = wf();
    w.steps = vec!["a".into()];
    w.money.timezone = tz.clone();
    w.money.week_start = week_start;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = am_store::Store::open(&db).unwrap();
    let writer = store.writer();
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok").usage(10, 1)]));
    let before = budget_week(jiff::Timestamp::now(), &tz, week_start).key();
    let run = create_run(&writer, system("test"), &w, "manual").unwrap();
    let status = drive_run(&db, &writer, llm, &w, &run, CancellationToken::new())
        .await
        .unwrap();
    let after = budget_week(jiff::Timestamp::now(), &tz, week_start).key();

    assert_eq!(status, "succeeded");
    let ledger = store.reader().unwrap().ledger_for_run(&run).unwrap();
    assert_eq!(ledger.len(), 1);
    let week = ledger[0].week.clone().expect("a week");
    assert!(
        week == before || week == after,
        "the week in UTC+14 from {week_start:?} ({before}), not {week}"
    );
}
