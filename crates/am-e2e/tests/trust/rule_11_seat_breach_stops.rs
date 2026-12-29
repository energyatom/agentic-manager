//! Trust test, RULE-11 (story 5.9; AD-8, AD-9): a seat's own lower cap for
//! the runs nobody started by hand, and a seat whose budget says `stop`.
//!
//! - `scheduled_per_run` on a seat applies to a run a person did not start,
//!   as the lower of it and `per_run`; a manual run keeps `per_run`.
//! - `on_breach: stop` covers the seat's own caps: the call is not made, the
//!   step and its run fail with one Failure item, no Budget ask is raised
//!   and the schedules pause. Another scope's cap still asks.
//! - Only the engine sends that stop, only for a seat's cap, and it raises
//!   nothing.
//!
//! FakeLlm only. Written before the behaviour exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/fanout.rs"]
mod fanout;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/budget_ask.rs"]
mod budget_ask;

use std::collections::BTreeMap;

use am_domain::InboxKind;
use am_engine::run::{BranchFailure, JoinWait, RunPlan};
use am_store::{Budgets, CallCaps, CapScope, SeatCaps, WorkflowCaps, WriteCommand};
use budget::{WEEK, breach_of, no_caps, rig};
use budget_ask::*;
use budget_run::*;
use fanout::{GATHERED, SEATS, answers, branch, branch_row, fan_in, fan_plan, join_of, says};
use support::{journal, owner, project};

/// One call's reservation: 0.1 EUR.
const R: u32 = 100_000;
const RI: i64 = R as i64;

fn seat_only(caps: SeatCaps) -> Budgets {
    Budgets {
        seats: BTreeMap::from([("seat-a".to_string(), caps)]),
        ..Budgets::default()
    }
}

#[tokio::test]
async fn a_run_nobody_started_by_hand_takes_the_seats_lower_cap() {
    let caps = || SeatCaps {
        per_run: Some(2 * RI),
        scheduled_per_run: Some(RI - 1),
        ..no_seat_caps(&[WF])
    };
    for (origin, status, calls) in [
        ("manual", "succeeded", 1),
        ("scheduled", "waiting_human", 0),
    ] {
        let p = project();
        let llm = paying("said", R as u64);
        let plan = capped_plan(
            vec![priced_step("work", "seat-a", R, llm.clone())],
            seat_only(caps()),
        );
        let outcome = run_from(&p.store, &plan, origin).await;
        assert_eq!(outcome.status, status, "{origin}: {outcome:?}");
        assert_eq!(llm.calls(), calls, "{origin}");
    }
    // A scheduled cap above per_run does not lift per_run.
    let p = project();
    let llm = paying("never said", R as u64);
    let plan = capped_plan(
        vec![priced_step("work", "seat-a", R, llm.clone())],
        seat_only(SeatCaps {
            per_run: Some(RI - 1),
            scheduled_per_run: Some(5 * RI),
            ..no_seat_caps(&[WF])
        }),
    );
    let outcome = run_from(&p.store, &plan, "scheduled").await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
}

#[tokio::test]
async fn a_seat_that_stops_fails_with_no_budget_ask() {
    let stops = || SeatCaps {
        stop_on_breach: true,
        ..no_seat_caps(&[WF])
    };
    let cases = [
        SeatCaps {
            per_run: Some(RI - 1),
            ..stops()
        },
        SeatCaps {
            per_week: Some(RI - 1),
            ..stops()
        },
        SeatCaps {
            per_month: Some(RI - 1),
            ..stops()
        },
    ];
    for caps in cases {
        let p = project();
        let ours = trigger(&p.store, WF, 0, true);
        let apart = trigger(&p.store, "wf-apart", 0, true);
        let llm = paying("never said", R as u64);
        let plan = capped_plan(
            vec![
                priced_step("work", "seat-a", R, llm.clone()),
                priced_step("after", "seat-a", R, llm.clone()),
            ],
            seat_only(caps.clone()),
        );
        let outcome = run_from(&p.store, &plan, "manual").await;
        assert_eq!(outcome.status, "failed", "{caps:?}: {outcome:?}");
        assert_eq!(llm.calls(), 0, "nothing was called");
        let j = journal(&p.db);
        assert!(budget_asks(&j).is_empty(), "{:#?}", j.items);
        let failures: Vec<_> = j
            .items
            .iter()
            .filter(|i| i.kind == InboxKind::Failure)
            .collect();
        assert_eq!(failures.len(), 1, "{:#?}", j.items);
        let body = failures[0].body.words();
        for needle in ["seat", "Nothing was called", "stop"] {
            assert!(body.contains(needle), "{needle}: {body}");
        }
        assert!(!body.contains("until you decide"), "{body}");
        assert_eq!(j.attempt("work", 1).status, "failed");
        assert!(j.ledger.is_empty(), "{:#?}", j.ledger);
        assert_eq!(j.entries("budget.breached").len(), 1);
        let states = trigger_states(&p.db);
        assert_eq!(states[&ours], "paused:budget", "{caps:?}");
        assert_eq!(states[&apart], "active", "{caps:?}");
    }
}

/// A branch whose seat stops fails alone, with no ask: its fan-in goes on
/// with the others as its join says.
#[tokio::test]
async fn a_branch_whose_seat_stops_fails_alone() {
    let p = project();
    let [one, two, three] = SEATS.map(|seat| paying(&says(seat), R as u64));
    let base = fan_plan(
        vec![
            priced(branch(SEATS[0], one), R),
            priced(branch(SEATS[1], two), R),
            priced(branch(SEATS[2], three.clone()), R),
        ],
        4,
        Some((
            join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Continue),
            fan_in(answers(GATHERED)),
        )),
    );
    let plan = RunPlan {
        workflow: WF.into(),
        money: money_with(Budgets {
            seats: BTreeMap::from([(
                SEATS[2].to_string(),
                SeatCaps {
                    per_run: Some(RI - 1),
                    stop_on_breach: true,
                    ..no_seat_caps(&[WF])
                },
            )]),
            ..Budgets::default()
        }),
        ..base
    };
    let outcome = run_from(&p.store, &plan, "manual").await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(three.calls(), 0, "nothing was called");
    let j = journal(&p.db);
    assert!(budget_asks(&j).is_empty(), "{:#?}", j.items);
    assert_eq!(branch_row(&j, SEATS[2]).status, "failed");
    for seat in &SEATS[..2] {
        assert_eq!(branch_row(&j, seat).status, "succeeded", "{seat}");
    }
}

/// The choice is the seat's: a workflow's cap still asks.
#[tokio::test]
async fn another_scopes_cap_still_asks() {
    let p = project();
    let llm = paying("never said", R as u64);
    let budgets = Budgets {
        workflows: BTreeMap::from([(
            WF.to_string(),
            WorkflowCaps {
                per_run: Some(RI - 1),
                ..no_workflow_caps()
            },
        )]),
        ..seat_only(SeatCaps {
            per_run: Some(9 * RI),
            stop_on_breach: true,
            ..no_seat_caps(&[WF])
        })
    };
    let plan = capped_plan(vec![priced_step("work", "seat-a", R, llm)], budgets);
    let outcome = run_from(&p.store, &plan, "manual").await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(budget_asks(&journal(&p.db)).len(), 1);
}

/// The command holds its own preconditions: the engine alone, a seat's
/// scope, a Failure item. A refusal writes nothing.
#[test]
fn only_the_engine_stops_a_step_at_a_seats_cap() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let breach = |f: &dyn Fn(&mut CallCaps)| {
        let mut caps = no_caps();
        f(&mut caps);
        breach_of(r.reserve(&step, R, WEEK, caps)).0
    };
    let seat = breach(&|c| c.seat_run = Some(RI / 2));
    let whole = breach(&|c| c.run = Some(RI / 2));
    assert_eq!(seat.scope, CapScope::SeatRun);
    let failure = || am_store::NewInboxItem {
        kind: InboxKind::Failure,
        ..ask_item("work")
    };
    let stop = |breach: &am_store::CapBreach, item| WriteCommand::StopAtBudget {
        step_run_id: step.clone(),
        breach: breach.clone(),
        item,
    };
    let before = r.audit();
    let writer = r.store.writer();
    assert!(writer.exec(owner(), stop(&seat, failure())).is_err());
    assert!(r.exec(stop(&whole, failure())).is_err(), "a run's cap asks");
    assert!(r.exec(stop(&seat, ask_item("work"))).is_err(), "not an ask");
    assert_eq!(r.audit(), before, "nothing written");
    r.exec(stop(&seat, failure())).expect("the engine stops it");
    assert_eq!(r.status_of_step(&run, &step), "failed");
    assert!(r.raises().is_empty());
}
