//! Trust test, RULE-11 (epic 4 story 2; AD-8, AD-9, AD-18; plan matrix
//! rows "Each scope breach", "Scheduled vs manual", "Schedule pause",
//! "Seat / company breach", "80% alert"): a call whose reservation would
//! pass a cap is never made (the FakeLlm gets no request); the step waits
//! (`waiting_human`) with one Budget ask naming the scope, the spend and
//! the cap; the affected schedules go `paused:budget` (audited
//! `trigger.paused`, reason budget) while `paused:owner` ones are left as
//! they are; a scheduled run stops at its lower cap where a manual run
//! goes on; the 80% alert is recorded once per scope and period.
//!
//! Engine level: `am_engine::run::run_plan` with `RunMoney.budgets`
//! (`support/budget.rs` pins the API). FakeLlm only. Written before the API
//! exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

use std::collections::BTreeMap;

use am_store::{Budgets, CapScope, PAUSED_BUDGET, SeatCaps, WorkflowCaps};
use budget_run::*;
use support::{journal, project};

/// One call's reservation: 0.1 EUR.
const R: u32 = 100_000;
const RI: i64 = R as i64;

/// Matrix row "Each scope breach" (run scope): the call is not made, no
/// call or ledger row, the step and run wait, one open Budget ask whose
/// title and body name the step, the scope's cap, the cap, the spend, the
/// reservation, "Nothing was called" and the paused schedules; the breach
/// is recorded against the run.
#[tokio::test]
async fn a_breaching_call_is_not_made_and_the_step_waits_with_one_budget_ask() {
    let p = project();
    let llm = paying("never said", R as u64);
    let budgets = workflow_caps(WorkflowCaps {
        per_run: Some(RI / 2),
        ..no_workflow_caps()
    });
    let plan = capped_plan(vec![priced_step("work", "seat-a", R, llm.clone())], budgets);

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 0, "the breaching call is never made");
    let j = journal(&p.db);
    assert!(j.calls.is_empty(), "{:#?}", j.calls);
    assert!(j.ledger.is_empty(), "{:#?}", j.ledger);
    assert_eq!(j.attempts("work").len(), 1);
    assert_eq!(j.attempt("work", 1).status, "waiting_human");
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    let ask = &asks[0];
    assert_eq!(ask.status, "open");
    assert_eq!(
        ask.step_run_id.as_deref(),
        Some(&j.attempt("work", 1).id[..])
    );
    assert_eq!(ask.title, "Step work stopped at its budget");
    let body = ask.body.words();
    for needle in [
        "run cap",
        "EUR 0.05",
        "EUR 0",
        "0.1",
        "Nothing was called",
        "paused",
    ] {
        assert!(body.contains(needle), "the body names {needle:?}: {body}");
    }
    let breaches = p
        .store
        .reader()
        .unwrap()
        .budget_breaches(&outcome.run_id)
        .unwrap();
    assert_eq!(breaches.len(), 1, "{breaches:#?}");
    assert_eq!(breaches[0].item_id, ask.id);
    assert_eq!(
        Some(breaches[0].step_run_id.as_str()),
        ask.step_run_id.as_deref()
    );
    assert_eq!(breaches[0].cap_micro, RI / 2);
    assert_eq!(breaches[0].reservation_micro, RI);
}

/// The later steps of a waiting run never start, and their models are
/// never called.
#[tokio::test]
async fn the_steps_after_a_budget_pause_never_start() {
    let p = project();
    let first = paying("first", R as u64);
    let second = paying("second", R as u64);
    let budgets = workflow_caps(WorkflowCaps {
        per_run: Some(RI + RI / 2),
        ..no_workflow_caps()
    });
    let plan = capped_plan(
        vec![
            priced_step("one", "seat-a", R, first.clone()),
            priced_step("two", "seat-a", R, second.clone()),
            priced_step("three", "seat-a", R, second.clone()),
        ],
        budgets,
    );

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!((first.calls(), second.calls()), (1, 0));
    let j = journal(&p.db);
    assert_eq!(j.attempt("one", 1).status, "succeeded");
    assert_eq!(j.attempt("two", 1).status, "waiting_human");
    assert!(
        j.attempts("three").iter().all(|s| s.status == "queued"),
        "{:#?}",
        j.shape()
    );
    assert!(settled_of(&j.ledger) <= RI + RI / 2);
}

/// One Budget ask per scope: each of the nine scopes but `call` and `step`
/// (filled by am-app as `None` in this story, but checked by the writer)
/// is reached from the plan's budgets; each pause names its scope's words.
#[tokio::test]
async fn each_configured_scope_pauses_with_its_words() {
    let cases: Vec<(&str, Budgets)> = vec![
        (
            "run cap",
            workflow_caps(WorkflowCaps {
                per_run: Some(RI - 1),
                ..no_workflow_caps()
            }),
        ),
        (
            "workflow week cap",
            workflow_caps(WorkflowCaps {
                per_week: Some(RI - 1),
                ..no_workflow_caps()
            }),
        ),
        (
            "workflow month cap",
            workflow_caps(WorkflowCaps {
                per_month: Some(RI - 1),
                ..no_workflow_caps()
            }),
        ),
        (
            "seat per run cap",
            seat_budget(SeatCaps {
                per_run: Some(RI - 1),
                ..no_seat_caps(&[WF])
            }),
        ),
        (
            "seat week cap",
            seat_budget(SeatCaps {
                per_week: Some(RI - 1),
                ..no_seat_caps(&[WF])
            }),
        ),
        (
            "seat month cap",
            seat_budget(SeatCaps {
                per_month: Some(RI - 1),
                ..no_seat_caps(&[WF])
            }),
        ),
        (
            "company week cap",
            Budgets {
                company_week: Some(RI - 1),
                ..Budgets::default()
            },
        ),
    ];
    for (words, budgets) in cases {
        let p = project();
        let llm = paying("never said", R as u64);
        let plan = capped_plan(vec![priced_step("work", "seat-a", R, llm.clone())], budgets);
        let outcome = run_from(&p.store, &plan, "manual").await;
        assert_eq!(outcome.status, "waiting_human", "{words}: {outcome:?}");
        assert_eq!(llm.calls(), 0, "{words}");
        let j = journal(&p.db);
        let asks = budget_asks(&j);
        assert_eq!(asks.len(), 1, "{words}: {:#?}", j.items);
        assert!(
            asks[0].body.words().contains(words),
            "{words}: {}",
            asks[0].body.words()
        );
        assert!(j.ledger.is_empty(), "{words}");
    }
}

fn seat_budget(caps: SeatCaps) -> Budgets {
    Budgets {
        company_week: None,
        workflows: BTreeMap::new(),
        seats: BTreeMap::from([("seat-a".to_string(), caps)]),
        chain: None,
    }
}

/// `Budgets::call_caps` fills the call's caps from the plan: the
/// workflow's, the seat's (with the workflows that use it) and the
/// company's; call and step stay `None`.
#[test]
fn call_caps_come_from_the_workflow_the_seat_and_the_company() {
    let budgets = Budgets {
        company_week: Some(9),
        workflows: BTreeMap::from([(
            WF.to_string(),
            WorkflowCaps {
                per_run: Some(1),
                scheduled_per_run: Some(2),
                per_week: Some(3),
                per_month: Some(4),
                ..Default::default()
            },
        )]),
        seats: BTreeMap::from([(
            "seat-a".to_string(),
            SeatCaps {
                per_run: Some(5),
                per_week: Some(6),
                per_month: Some(7),
                workflows: vec![WF.into(), "wf-other".into()],
                scheduled_per_run: Some(8),
                stop_on_breach: true,
            },
        )]),
        chain: None,
    };
    let c = budgets.call_caps(WF, "seat-a", "2026-11".to_string());
    assert_eq!(c.month, "2026-11");
    assert_eq!((c.call, c.step), (None, None));
    assert_eq!((c.run, c.scheduled_run), (Some(1), Some(2)));
    assert_eq!((c.workflow_week, c.workflow_month), (Some(3), Some(4)));
    assert_eq!(
        (c.seat_run, c.seat_week, c.seat_month),
        (Some(5), Some(6), Some(7))
    );
    assert_eq!(c.seat_scheduled_run, Some(8));
    assert_eq!(c.company_week, Some(9));
    assert_eq!(
        c.seat_workflows,
        vec![WF.to_string(), "wf-other".to_string()]
    );
    let none = budgets.call_caps("wf-unknown", "seat-b", "2026-11".to_string());
    assert_eq!((none.run, none.seat_week), (None, None));
    assert_eq!(none.company_week, Some(9));
    assert!(
        Budgets::default()
            .call_caps(WF, "seat-a", "2026-11".to_string())
            .company_week
            .is_none()
    );
}

/// Matrix row "Schedule pause": a run-scope breach pauses every `active`
/// schedule of the workflow to `paused:budget`, audited `trigger.paused`
/// with reason budget; a `paused:owner` schedule of it and another
/// workflow's active schedule are untouched.
#[tokio::test]
async fn a_run_breach_pauses_the_workflows_active_schedules_only() {
    let p = project();
    let active = trigger(&p.store, WF, 0, true);
    let owner_paused = trigger(&p.store, WF, 1, false);
    let other = trigger(&p.store, "wf-other", 0, true);
    let budgets = workflow_caps(WorkflowCaps {
        per_run: Some(RI - 1),
        ..no_workflow_caps()
    });
    let plan = capped_plan(
        vec![priced_step("work", "seat-a", R, paying("x", R as u64))],
        budgets,
    );

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human");
    let states = trigger_states(&p.db);
    assert_eq!(states[&active], PAUSED_BUDGET);
    assert_eq!(PAUSED_BUDGET, "paused:budget");
    assert_eq!(states[&owner_paused], "paused:owner");
    assert_eq!(states[&other], "active");
    let j = journal(&p.db);
    let paused: Vec<_> = j
        .entries("trigger.paused")
        .into_iter()
        .filter(|e| e["target"] == active.as_str())
        .collect();
    assert_eq!(paused.len(), 1, "{:#?}", j.audit);
    assert_eq!(paused[0]["args"]["reason"], "budget");
    assert!(
        j.entries("trigger.paused")
            .iter()
            .all(|e| e["target"] == active.as_str()),
        "only the active schedule of the workflow"
    );
    let asks = budget_asks(&j);
    assert!(
        asks[0].body.words().contains("paused"),
        "{}",
        asks[0].body.words()
    );
}

/// Matrix row "Seat / company breach": a seat breach pauses the schedules
/// of every workflow that uses the seat; a company-week breach pauses all
/// active schedules.
#[tokio::test]
async fn a_seat_breach_pauses_the_seats_workflows_and_a_company_breach_pauses_all() {
    let p = project();
    let ours = trigger(&p.store, WF, 0, true);
    let sharing = trigger(&p.store, "wf-sharing", 0, true);
    let apart = trigger(&p.store, "wf-apart", 0, true);
    let budgets = seat_budget(SeatCaps {
        per_week: Some(RI - 1),
        ..no_seat_caps(&[WF, "wf-sharing"])
    });
    let plan = capped_plan(
        vec![priced_step("work", "seat-a", R, paying("x", R as u64))],
        budgets,
    );
    assert_eq!(
        run_from(&p.store, &plan, "manual").await.status,
        "waiting_human"
    );
    let states = trigger_states(&p.db);
    assert_eq!(states[&ours], PAUSED_BUDGET);
    assert_eq!(states[&sharing], PAUSED_BUDGET);
    assert_eq!(states[&apart], "active");

    let p = project();
    let ids: Vec<String> = ["wf", "wf-two", "wf-three"]
        .iter()
        .map(|w| trigger(&p.store, w, 0, true))
        .collect();
    let owner_paused = trigger(&p.store, "wf-four", 0, false);
    let budgets = Budgets {
        company_week: Some(RI - 1),
        ..Budgets::default()
    };
    let plan = capped_plan(
        vec![priced_step("work", "seat-a", R, paying("x", R as u64))],
        budgets,
    );
    assert_eq!(
        run_from(&p.store, &plan, "manual").await.status,
        "waiting_human"
    );
    let states = trigger_states(&p.db);
    for id in &ids {
        assert_eq!(states[id], PAUSED_BUDGET, "{states:#?}");
    }
    assert_eq!(states[&owner_paused], "paused:owner");
}

/// Matrix row "Scheduled vs manual": with the same spend, a scheduled run
/// stops at the lower `scheduled_per_run` while a manual run goes on.
#[tokio::test]
async fn a_scheduled_run_stops_at_its_lower_cap_while_a_manual_run_continues() {
    let caps = || {
        workflow_caps(WorkflowCaps {
            per_run: Some(10 * RI),
            scheduled_per_run: Some(RI + RI / 2),
            ..no_workflow_caps()
        })
    };
    let steps = |llm: std::sync::Arc<am_testkit::FakeLlm>| {
        vec![
            priced_step("one", "seat-a", R, llm.clone()),
            priced_step("two", "seat-a", R, llm),
        ]
    };

    let p = project();
    let llm = paying("done", R as u64);
    let manual = run_from(&p.store, &capped_plan(steps(llm.clone()), caps()), "manual").await;
    assert_eq!(manual.status, "succeeded", "{manual:?}");
    assert_eq!(llm.calls(), 2);

    let p = project();
    let llm = paying("done", R as u64);
    let scheduled = run_from(
        &p.store,
        &capped_plan(steps(llm.clone()), caps()),
        "scheduled",
    )
    .await;
    assert_eq!(scheduled.status, "waiting_human", "{scheduled:?}");
    assert_eq!(llm.calls(), 1);
    let j = journal(&p.db);
    assert_eq!(j.attempt("two", 1).status, "waiting_human");
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1);
    assert!(
        asks[0].body.words().contains("EUR 0.15"),
        "{}",
        asks[0].body.words()
    );
}

/// Matrix row "80% alert" at engine level: crossing 80% of the workflow's
/// week cap records one alert (scope, key, period); later calls of the
/// same week, in this run or the next, record no other.
#[tokio::test]
async fn the_eighty_percent_alert_is_recorded_once_per_scope_and_period() {
    let p = project();
    let caps = || {
        workflow_caps(WorkflowCaps {
            per_week: Some(10 * RI),
            ..no_workflow_caps()
        })
    };
    let four = |llm: std::sync::Arc<am_testkit::FakeLlm>| {
        ["a", "b", "c", "d"]
            .iter()
            .map(|k| priced_step(k, "seat-a", R, llm.clone()))
            .collect::<Vec<_>>()
    };
    let llm = paying("done", R as u64);
    assert_eq!(
        run_from(&p.store, &capped_plan(four(llm.clone()), caps()), "manual")
            .await
            .status,
        "succeeded"
    );
    assert!(
        p.store
            .reader()
            .unwrap()
            .budget_alerts()
            .unwrap()
            .is_empty(),
        "40%"
    );
    assert_eq!(
        run_from(&p.store, &capped_plan(four(llm.clone()), caps()), "manual")
            .await
            .status,
        "succeeded"
    );
    let alerts = p.store.reader().unwrap().budget_alerts().unwrap();
    assert_eq!(alerts.len(), 1, "{alerts:#?}");
    assert_eq!(alerts[0].scope, CapScope::WorkflowWeek);
    assert_eq!(alerts[0].key, WF);
    assert_eq!(alerts[0].period, "2026-11-23");
    let one = vec![priced_step("e", "seat-a", R, llm.clone())];
    assert_eq!(
        run_from(&p.store, &capped_plan(one, caps()), "manual")
            .await
            .status,
        "succeeded"
    );
    assert_eq!(
        p.store.reader().unwrap().budget_alerts().unwrap().len(),
        1,
        "90%: no repeat"
    );
    assert_eq!(journal(&p.db).entries("budget.alerted").len(), 1);
    assert!(
        budget_asks(&journal(&p.db)).is_empty(),
        "an alert is no Inbox item"
    );
}

/// Owner answer (3), 2026-12-12: usage above a reservation settles as
/// reported, the breach blocks the very next call, and the Budget ask's
/// body states the overshoot in the company currency. Answer (8): the
/// refusal words say a cap of 0 refuses paid calls and allows free ones.
#[tokio::test]
async fn usage_above_its_reservation_settles_and_the_next_call_is_refused_naming_the_overshoot() {
    let p = project();
    // Reserves 0.1, reports 0.3: settled as reported, 0.15 past the cap.
    let first = paying("over", 3 * R as u64);
    let second = paying("never said", R as u64);
    let budgets = workflow_caps(WorkflowCaps {
        per_run: Some(150_000),
        ..no_workflow_caps()
    });
    let plan = capped_plan(
        vec![
            priced_step("first", "seat-a", R, first.clone()),
            priced_step("second", "seat-a", R, second.clone()),
        ],
        budgets,
    );

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(first.calls(), 1);
    assert_eq!(second.calls(), 0, "the next call is refused at once");
    let j = journal(&p.db);
    assert_eq!(j.attempt("first", 1).status, "succeeded");
    assert_eq!(j.attempt("second", 1).status, "waiting_human");
    assert_eq!(j.ledger.len(), 1, "{:#?}", j.ledger);
    assert_eq!(spend_of(&j.ledger), 3 * RI, "settled as reported");
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    let body = asks[0].body.words();
    for needle in [
        "EUR 0.15 over the cap",
        "A cap of 0 refuses paid calls and allows free ones.",
    ] {
        assert!(body.contains(needle), "the body names {needle:?}: {body}");
    }
}

/// Answer (3): a breach with spend still within the cap names no overshoot.
#[tokio::test]
async fn a_breach_within_the_cap_names_no_overshoot() {
    let p = project();
    let llm = paying("never said", R as u64);
    let budgets = workflow_caps(WorkflowCaps {
        per_run: Some(RI / 2),
        ..no_workflow_caps()
    });
    let plan = capped_plan(vec![priced_step("work", "seat-a", R, llm)], budgets);

    run_from(&p.store, &plan, "manual").await;

    let j = journal(&p.db);
    let asks = budget_asks(&j);
    let body = asks[0].body.words();
    assert!(!body.contains("Spend is already"), "{body}");
    assert!(body.contains("A cap of 0 refuses paid calls"), "{body}");
    assert!(
        body.contains(
            "Once spend is over the cap, only a use that costs nothing and runs on this Mac goes on."
        ),
        "{body}"
    );
}
