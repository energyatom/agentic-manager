//! Story 4.3, owner answer Q3 (2026-12-12): every place a person is asked
//! to Raise once says plainly how far the raise reaches. A week or month cap
//! is lifted for ALL runs of that seat or workflow (or the whole company)
//! until the period's last day, named as a date; a run or step cap only for
//! that run. `am_store::raise_once_reach` is the one source of those words
//! (the API's confirm answer and `agentic gate` both use it).
#![forbid(unsafe_code)]

use am_store::{BudgetBreachRow, CapUnit, raise_once_reach};

fn breach(scope: &str, key: &str, period: &str) -> BudgetBreachRow {
    BudgetBreachRow {
        id: "b".into(),
        run_id: "run-1".into(),
        step_run_id: "s".into(),
        item_id: "i".into(),
        scope: scope.into(),
        scope_key: key.into(),
        period: period.into(),
        spend_micro: 0,
        reservation_micro: 0,
        cap_micro: 1,
        currency: "EUR".into(),
        created_at: "2026-11-25T10:00:00.000Z".into(),
        unit: CapUnit::Money,
        load_source: None,
    }
}

#[test]
fn a_week_or_month_cap_is_lifted_for_all_runs_until_the_period_ends() {
    let w = raise_once_reach(&breach("workflow_week", "wf", "2026-11-23"));
    assert!(w.contains("all runs of the workflow `wf`"), "{w}");
    assert!(w.contains("until the end of 2026-11-29"), "{w}");

    let w = raise_once_reach(&breach("workflow_month", "wf", "2026-11"));
    assert!(w.contains("all runs of the workflow `wf`"), "{w}");
    assert!(w.contains("until the end of 2026-11-30"), "{w}");

    let w = raise_once_reach(&breach("seat_week", "seat-a", "2026-12-28"));
    assert!(w.contains("all runs of the seat `seat-a`"), "{w}");
    assert!(w.contains("until the end of 2027-01-03"), "{w}");

    let w = raise_once_reach(&breach("seat_month", "seat-a", "2028-02"));
    assert!(w.contains("all runs of the seat `seat-a`"), "{w}");
    assert!(w.contains("until the end of 2028-02-29"), "{w}");

    let w = raise_once_reach(&breach("company_week", "", "2026-11-23"));
    assert!(w.contains("all runs in the company"), "{w}");
    assert!(w.contains("until the end of 2026-11-29"), "{w}");
}

#[test]
fn a_run_or_step_cap_is_lifted_for_that_run_only() {
    for scope in ["run", "seat_run", "step"] {
        let w = raise_once_reach(&breach(scope, "k", "run-1"));
        assert!(w.contains("this run only"), "{scope}: {w}");
        assert!(!w.contains("all runs"), "{scope}: {w}");
    }
}

#[test]
fn a_period_that_cannot_be_read_never_claims_a_date() {
    let w = raise_once_reach(&breach("workflow_week", "wf", "not-a-date"));
    assert!(w.contains("all runs of the workflow `wf`"), "{w}");
    assert!(!w.contains("until the end of"), "{w}");
}

/// Story 4.31: a call or step count cap is not raised once; the words name
/// the workflow file's key.
#[test]
fn a_count_cap_is_not_raised_once_and_names_its_key() {
    for (scope, key) in [("call", "max_calls_per_run"), ("step", "max_steps_per_run")] {
        let w = raise_once_reach(&BudgetBreachRow {
            unit: CapUnit::Count,
            ..breach(scope, "run-1", "run-1")
        });
        assert!(w.contains("cannot be raised once"), "{w}");
        assert!(w.contains(key), "{w}");
    }
}
