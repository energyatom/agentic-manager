//! Trust test, RULE-11 (epic 4 story 2, "Caps reserve against every scope";
//! AD-8, AD-9; plan matrix rows "Under every cap", "Exactly at cap", "Each
//! scope breach", "Scheduled vs manual", "80% alert", "Uncheckable",
//! "Hand-off run"): the writer's `ReserveCall` checks the reservation
//! against every capped scope in its one transaction. A breach is
//! `StoreError::OverCap` naming the scope, its key and period, the spend,
//! the reservation and the cap, with no `model_calls` or `ledger` row
//! written; equal to the cap passes; a capped scope holding a row in another
//! currency is refused as `Unchecked`; the run cap follows the run's origin.
//!
//! Store level, on the rig `support/budget.rs` (its header pins the API).
//! Every reservation is exactly its `max_output_tokens` micro-EUR. Written
//! before the API exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;

use am_store::{BreachKind, CallCaps, CapScope};
use budget::*;

/// One reservation's size here: 0.1 EUR.
const R: u32 = 100_000;
const RI: i64 = R as i64;

fn caps(f: impl FnOnce(&mut CallCaps)) -> CallCaps {
    let mut c = no_caps();
    f(&mut c);
    c
}

/// A breach names its scope, key, period, numbers and currency; the words
/// say it was refused, name the scope's words and say nothing was written;
/// no row was written.
#[allow(clippy::too_many_arguments)]
fn assert_breach(
    r: &Rig,
    before: (i64, i64),
    result: Result<String, am_store::StoreError>,
    scope: CapScope,
    key: &str,
    period: &str,
    spend: i64,
    cap: i64,
) {
    let (b, words) = breach_of(result);
    assert_eq!(b.scope, scope, "{b:#?}");
    assert_eq!(b.scope_key, key, "{b:#?}");
    assert_eq!(b.period, period, "{b:#?}");
    assert_eq!(b.spend_micro, spend, "{b:#?}");
    assert_eq!(b.reservation_micro, RI, "{b:#?}");
    assert_eq!(b.cap_micro, cap, "{b:#?}");
    assert_eq!(b.currency, CURRENCY);
    assert!(matches!(b.kind, BreachKind::Over), "{b:#?}");
    assert!(words.contains("refused"), "{words}");
    assert!(words.contains(scope.words()), "{words}");
    assert!(words.contains("nothing was written"), "{words}");
    assert_eq!(r.rows(), before, "a refused reservation writes nothing");
}

#[test]
fn scope_names_and_words_are_fixed() {
    let all = [
        (CapScope::Call, "call", "call"),
        (CapScope::Step, "step", "step"),
        (CapScope::Run, "run", "run"),
        (CapScope::SeatRun, "seat_run", "seat per run"),
        (CapScope::SeatWeek, "seat_week", "seat week"),
        (CapScope::SeatMonth, "seat_month", "seat month"),
        (CapScope::WorkflowWeek, "workflow_week", "workflow week"),
        (CapScope::WorkflowMonth, "workflow_month", "workflow month"),
        (CapScope::CompanyWeek, "company_week", "company week"),
    ];
    for (scope, id, words) in all {
        assert_eq!(scope.as_str(), id);
        assert_eq!(scope.words(), words);
    }
}

/// Row "Under every cap" and "Exactly at cap": every scope capped at
/// spend + R reserves; the row is written as before, with its month.
#[test]
fn a_reservation_under_or_exactly_at_every_cap_is_made() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    r.spend(&step, R, WEEK);
    let at = 2 * RI;
    let c = caps(|c| {
        c.call = Some(RI);
        c.step = Some(at);
        c.run = Some(at);
        c.seat_run = Some(at);
        c.seat_week = Some(at);
        c.seat_month = Some(at);
        c.workflow_week = Some(at);
        c.workflow_month = Some(at);
        c.company_week = Some(at);
    });
    let call = r
        .reserve(&step, R, WEEK, c)
        .expect("equal to every cap passes");
    let ledger = r.reader().ledger_for_run(&run).unwrap();
    assert_eq!(ledger.len(), 2);
    assert!(ledger.iter().any(|l| l.model_call_id == call));
}

/// A 0-cost call passes at its cap.
#[test]
fn a_zero_reservation_passes_at_the_cap() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    r.spend(&step, R, WEEK);
    r.reserve(&step, 0, WEEK, caps(|c| c.run = Some(RI)))
        .expect("spend + 0 = cap passes");
}

#[test]
fn the_call_cap_refuses_one_reservation_over_it() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.call = Some(RI - 1)));
    assert_breach(&r, before, res, CapScope::Call, "", "", 0, RI - 1);
}

#[test]
fn the_step_cap_counts_every_call_of_the_step() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    r.spend(&step, R, WEEK);
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.step = Some(2 * RI - 1)));
    let key = format!("{run}/work");
    assert_breach(&r, before, res, CapScope::Step, &key, &run, RI, 2 * RI - 1);
}

#[test]
fn the_run_cap_counts_every_step_of_the_run() {
    let r = rig();
    let run = r.run("wf", "manual", &["a", "b"]);
    let a = r.begin(&run, "a", "seat-a");
    r.spend(&a, R, WEEK);
    r.finish_step(&a);
    let b = r.begin(&run, "b", "seat-b");
    let before = r.rows();
    let res = r.reserve(&b, R, WEEK, caps(|c| c.run = Some(2 * RI - 1)));
    assert_breach(&r, before, res, CapScope::Run, &run, &run, RI, 2 * RI - 1);
}

/// A reserved (unsettled) row counts at its reservation.
#[test]
fn an_open_reservation_counts_toward_the_run_cap() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    r.reserve(&step, R, WEEK, no_caps()).unwrap();
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.run = Some(2 * RI - 1)));
    assert_breach(&r, before, res, CapScope::Run, &run, &run, RI, 2 * RI - 1);
}

/// A settled row counts at its settled amount, not its reservation.
#[test]
fn a_settled_row_counts_at_its_settled_amount() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let call = r.reserve(&step, R, WEEK, no_caps()).unwrap();
    r.settle(&call, Some(10_000));
    r.reserve(&step, R, WEEK, caps(|c| c.run = Some(RI + 10_000)))
        .expect("10,000 settled + R = cap");
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.run = Some(2 * RI + 10_000 - 1)));
    assert_breach(
        &r,
        before,
        res,
        CapScope::Run,
        &run,
        &run,
        RI + 10_000,
        2 * RI + 10_000 - 1,
    );
}

#[test]
fn the_seat_per_run_cap_counts_the_seat_in_this_run_only() {
    let r = rig();
    r.spent_run("wf-other", "seat-a", R, WEEK);
    let run = r.run("wf", "manual", &["a", "b", "c"]);
    let a = r.begin(&run, "a", "seat-a");
    r.spend(&a, R, WEEK);
    r.finish_step(&a);
    let b = r.begin(&run, "b", "seat-b");
    r.spend(&b, R, WEEK);
    r.finish_step(&b);
    let c = r.begin(&run, "c", "seat-a");
    let before = r.rows();
    let res = r.reserve(&c, R, WEEK, caps(|c| c.seat_run = Some(2 * RI - 1)));
    assert_breach(
        &r,
        before,
        res,
        CapScope::SeatRun,
        "seat-a",
        &run,
        RI,
        2 * RI - 1,
    );
}

#[test]
fn the_seat_week_cap_counts_the_seat_across_runs_and_workflows() {
    let r = rig();
    r.spent_run("wf-one", "seat-a", R, WEEK);
    r.spent_run("wf-two", "seat-b", R, WEEK);
    r.spent_run("wf-three", "seat-a", R, EARLY_WEEK);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.seat_week = Some(2 * RI - 1)));
    assert_breach(
        &r,
        before,
        res,
        CapScope::SeatWeek,
        "seat-a",
        WEEK,
        RI,
        2 * RI - 1,
    );
}

#[test]
fn the_seat_month_cap_counts_every_week_of_the_month() {
    let r = rig();
    r.spent_run("wf-one", "seat-a", R, EARLY_WEEK);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let before = r.rows();
    let res = r.reserve(
        &step,
        R,
        WEEK,
        caps(|c| {
            c.seat_week = Some(10 * RI);
            c.seat_month = Some(2 * RI - 1);
        }),
    );
    assert_breach(
        &r,
        before,
        res,
        CapScope::SeatMonth,
        "seat-a",
        MONTH,
        RI,
        2 * RI - 1,
    );
}

#[test]
fn the_workflow_week_cap_counts_every_run_of_the_workflow() {
    let r = rig();
    r.spent_run("wf", "seat-a", R, WEEK);
    r.spent_run("wf-other", "seat-a", R, WEEK);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-b");
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.workflow_week = Some(2 * RI - 1)));
    assert_breach(
        &r,
        before,
        res,
        CapScope::WorkflowWeek,
        "wf",
        WEEK,
        RI,
        2 * RI - 1,
    );
}

#[test]
fn the_workflow_month_cap_counts_every_week_of_the_month() {
    let r = rig();
    r.spent_run("wf", "seat-a", R, EARLY_WEEK);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-b");
    let before = r.rows();
    let res = r.reserve(
        &step,
        R,
        WEEK,
        caps(|c| {
            c.workflow_week = Some(10 * RI);
            c.workflow_month = Some(2 * RI - 1);
        }),
    );
    assert_breach(
        &r,
        before,
        res,
        CapScope::WorkflowMonth,
        "wf",
        MONTH,
        RI,
        2 * RI - 1,
    );
}

#[test]
fn the_company_week_cap_counts_every_workflow_and_seat() {
    let r = rig();
    r.spent_run("wf-one", "seat-a", R, WEEK);
    r.spent_run("wf-two", "seat-b", R, WEEK);
    r.spent_run("wf-three", "seat-c", R, EARLY_WEEK);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-d");
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.company_week = Some(3 * RI - 1)));
    assert_breach(
        &r,
        before,
        res,
        CapScope::CompanyWeek,
        "",
        WEEK,
        2 * RI,
        3 * RI - 1,
    );
}

/// A month cap counts nothing from another month.
#[test]
fn a_month_cap_ignores_another_month() {
    let r = rig();
    r.spent_run("wf", "seat-a", R, WEEK);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let next = CallCaps {
        workflow_month: Some(RI),
        seat_month: Some(RI),
        ..CallCaps::none(NEXT_MONTH.to_string())
    };
    r.reserve(&step, R, NEXT_WEEK, next)
        .expect("November's spend is not December's");
}

/// Row "Scheduled vs manual": the same spend passes a manual run's cap and
/// stops a scheduled run at the lower `scheduled_run` cap.
#[test]
fn the_run_cap_follows_the_origin() {
    let both = |c: &mut CallCaps| {
        c.run = Some(10 * RI);
        c.scheduled_run = Some(2 * RI - 1);
    };
    let r = rig();
    let manual = r.run("wf-manual", "manual", &["work"]);
    let step = r.begin(&manual, "work", "seat-a");
    r.spend(&step, R, WEEK);
    r.reserve(&step, R, WEEK, caps(both))
        .expect("a manual run uses per_run");

    // `handoff` is not here: migration 0021 refuses a hand-off run with no
    // sending run, so its lower cap is proven at the engine
    // (rule_11_budget_tries, the hand-off run's own workflow caps).
    for origin in ["scheduled", "triggered", "catch-up"] {
        let r = rig();
        let run = r.run(&format!("wf-{origin}"), origin, &["work"]);
        let step = r.begin(&run, "work", "seat-a");
        r.spend(&step, R, WEEK);
        let before = r.rows();
        let res = r.reserve(&step, R, WEEK, caps(both));
        assert_breach(&r, before, res, CapScope::Run, &run, &run, RI, 2 * RI - 1);
    }
}

/// The lower of the two run caps applies to a non-manual run, whichever
/// is lower; an unset one is no cap.
#[test]
fn a_scheduled_run_takes_the_lower_cap_and_an_unset_one_is_no_cap() {
    let r = rig();
    let run = r.run("wf", "scheduled", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    r.spend(&step, R, WEEK);
    let before = r.rows();
    let res = r.reserve(
        &step,
        R,
        WEEK,
        caps(|c| {
            c.run = Some(2 * RI - 1);
            c.scheduled_run = Some(10 * RI);
        }),
    );
    assert_breach(&r, before, res, CapScope::Run, &run, &run, RI, 2 * RI - 1);
    r.reserve(&step, R, WEEK, caps(|c| c.run = Some(2 * RI)))
        .expect("no scheduled_run: per_run applies");
    let r2 = rig();
    let run = r2.run("wf", "scheduled", &["work"]);
    let step = r2.begin(&run, "work", "seat-a");
    r2.spend(&step, R, WEEK);
    let before = r2.rows();
    let res = r2.reserve(&step, R, WEEK, caps(|c| c.scheduled_run = Some(2 * RI - 1)));
    assert_breach(&r2, before, res, CapScope::Run, &run, &run, RI, 2 * RI - 1);
}

/// Row "Uncheckable": a capped scope holding a row in another currency is
/// refused, `Unchecked`, nothing written; with that scope uncapped the
/// same reservation passes.
#[test]
fn a_capped_scope_holding_another_currency_is_refused_unchecked() {
    let r = rig();
    let old = r.run("wf", "manual", &["work"]);
    let s = r.begin(&old, "work", "seat-a");
    let call = r.reserve_at(&s, R, WEEK, usd(), no_caps()).unwrap();
    r.settle(&call, None);
    r.finish_step(&s);
    r.finish_run(&old);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-b");
    let before = r.rows();
    let res = r.reserve(&step, R, WEEK, caps(|c| c.workflow_week = Some(100 * RI)));
    let (b, words) = breach_of(res);
    assert_eq!(b.scope, CapScope::WorkflowWeek, "{b:#?}");
    assert!(matches!(b.kind, BreachKind::Unchecked(_)), "{b:#?}");
    assert!(words.contains("nothing was written"), "{words}");
    assert_eq!(r.rows(), before);
    // Review round 1: the meter says the scope cannot be checked, in the
    // status words too, instead of showing headroom.
    let mut declared = am_store::Budgets::default();
    declared.workflows.insert(
        "wf".into(),
        am_store::WorkflowCaps {
            per_week: Some(100 * RI),
            ..Default::default()
        },
    );
    let lines = r
        .reader()
        .budget_lines(&declared, "EUR", WEEK, MONTH)
        .unwrap();
    let line = lines
        .iter()
        .find(|l| l.scope == CapScope::WorkflowWeek)
        .expect("the workflow week's meter");
    assert_eq!(line.unchecked, 1, "{line:#?}");
    assert!(
        am_app::budgets::cap_line(line).ends_with(
            "; cannot be checked: 1 ledger row(s) in another currency or with no company amount"
        ),
        "{}",
        am_app::budgets::cap_line(line)
    );
    r.reserve(&step, R, WEEK, caps(|c| c.seat_week = Some(100 * RI)))
        .expect("the seat's own rows are all EUR");
}

/// Row "80% alert": one `budget_alerts` record per (scope, key, period),
/// audited `budget.alerted`, never repeated in that period; a new week
/// gives a new one; the call scope never alerts.
#[test]
fn an_alert_is_recorded_once_per_scope_and_period_at_eighty_percent() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let c = || {
        caps(|c| {
            c.call = Some(RI);
            c.workflow_week = Some(10 * RI);
        })
    };
    for _ in 0..7 {
        let call = r.reserve(&step, R, WEEK, c()).unwrap();
        r.settle(&call, None);
    }
    assert!(
        r.reader().budget_alerts().unwrap().is_empty(),
        "70% alerts nothing"
    );
    let call = r.reserve(&step, R, WEEK, c()).unwrap();
    r.settle(&call, None);
    let alerts = r.reader().budget_alerts().unwrap();
    assert_eq!(alerts.len(), 1, "{alerts:#?}");
    let a = &alerts[0];
    assert_eq!(a.scope, CapScope::WorkflowWeek);
    assert_eq!((a.key.as_str(), a.period.as_str()), ("wf", WEEK));
    assert_eq!(a.spend_micro, 8 * RI);
    assert_eq!(a.cap_micro, 10 * RI);
    assert_eq!(a.currency, CURRENCY);
    assert_eq!(r.actions("budget.alerted").len(), 1);
    let call = r.reserve(&step, R, WEEK, c()).unwrap();
    r.settle(&call, None);
    assert_eq!(r.reader().budget_alerts().unwrap().len(), 1, "never twice");

    let next = CallCaps {
        workflow_week: Some(RI),
        ..CallCaps::none(NEXT_MONTH.to_string())
    };
    r.reserve(&step, R, NEXT_WEEK, next).unwrap();
    let alerts = r.reader().budget_alerts().unwrap();
    assert_eq!(alerts.len(), 2, "a new week, a new alert: {alerts:#?}");
    assert!(alerts.iter().all(|a| a.scope != CapScope::Call));
}

/// A refused reservation records no alert either.
#[test]
fn a_refused_reservation_records_no_alert() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let res = r.reserve(&step, R, WEEK, caps(|c| c.run = Some(RI - 1)));
    breach_of(res);
    assert!(r.reader().budget_alerts().unwrap().is_empty());
    assert!(r.actions("budget.alerted").is_empty());
}
