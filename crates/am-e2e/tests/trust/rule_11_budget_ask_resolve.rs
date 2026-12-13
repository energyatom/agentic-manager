//! Trust test, RULE-11 (epic 4 story 3; AD-8, AD-9, AD-15, AD-28; plan
//! matrix rows "Leave stopped", "Raise once, step 2", "Continue after
//! raise", "Raise ends with period", "Second breach same attempt"): only a
//! person answers a Budget ask, through two Human-only writer methods.
//!
//! - Leave stopped: the item resolved `leave_stopped`, the step still
//!   `waiting_human`, the paused schedules still `paused:budget`, audited
//!   as the person.
//! - Raise once: the amount must pass the cap and admit the stopped call;
//!   scope `call` and an unchecked breach are refused; one raise per item;
//!   every attempt linked to a shared ask goes `running`; refusals write
//!   nothing. After it, `resume_run` continues the same attempt under the
//!   raised cap and settles within it.
//! - The raise holds only for the breach's (scope, key, period).
//! - Owner decision (a): a second breach of the same attempt after its
//!   raise stops it: nothing called, the attempt `failed`, one Failure
//!   item, schedules `paused:budget`, no second Budget ask.
//!
//! API pinned in `support/budget_ask.rs`. FakeLlm only. Written before the
//! API exists (tester, 2026-12-12).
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

use std::sync::Arc;

use am_domain::{Decision, InboxKind};
use am_engine::run::{BranchFailure, JoinWait, RunPlan, StepPlan};
use am_store::{CallCaps, CapScope, PAUSED_BUDGET, WorkflowCaps, WriteCommand};
use am_testkit::{FakeLlm, ScriptedTurn};
use budget::{MONTH, NEXT_WEEK, WEEK, breach_of, no_caps, rig, usd};
use budget_ask::*;
use budget_run::*;
use fanout::*;
use support::{journal, line_schema, owner, project, with_schema};
use tokio_util::sync::CancellationToken;

/// One call's reservation: 0.1 EUR.
const R: u32 = 100_000;
const RI: i64 = R as i64;

fn run_cap(cap: i64) -> am_store::Budgets {
    workflow_caps(WorkflowCaps {
        per_run: Some(cap),
        ..no_workflow_caps()
    })
}

/// A one-step plan priced at [`R`] on `llm` under a run cap of `cap`.
fn one_step(llm: Arc<FakeLlm>, cap: i64) -> RunPlan {
    capped_plan(vec![priced_step("work", "seat-a", R, llm)], run_cap(cap))
}

/// Runs `plan` (manual) to its Budget ask: the run id and the ask.
async fn stopped(p: &support::Project, plan: &RunPlan) -> (String, am_store::InboxItemRow) {
    let outcome = run_from(&p.store, plan, "manual").await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let asks = budget_asks(&journal(&p.db));
    assert_eq!(asks.len(), 1, "{asks:#?}");
    (outcome.run_id, asks[0].clone())
}

fn item_of(p: &support::Project, id: &str) -> am_store::InboxItemRow {
    p.store.reader().unwrap().inbox_item(id).unwrap().unwrap()
}

fn resolved_by_person(item: &am_store::InboxItemRow) -> bool {
    item.resolved_by
        .as_deref()
        .is_some_and(|a| a.contains("\"kind\":\"human\""))
}

// ------------------------------------------------------------ Leave stopped

/// Matrix row "Leave stopped": the item is resolved `leave_stopped` by the
/// person; the attempt still waits; the schedule paused by the breach stays
/// `paused:budget`; `inbox.resolved` is audited as the person.
#[tokio::test]
async fn leave_stopped_resolves_the_ask_and_keeps_the_step_waiting_and_the_schedule_paused() {
    let p = project();
    let sched = trigger(&p.store, WF, 0, true);
    let llm = paying("never said", R as u64);
    let (run, ask) = stopped(&p, &one_step(llm.clone(), RI / 2)).await;
    assert_eq!(trigger_states(&p.db)[&sched], PAUSED_BUDGET);

    p.store
        .writer()
        .leave_stopped(person(), &ask.id)
        .expect("a person leaves it stopped");

    let item = item_of(&p, &ask.id);
    assert_eq!(item.status, "resolved", "{item:?}");
    assert_eq!(item.decision, Some(Decision::LeaveStopped));
    assert!(resolved_by_person(&item), "{item:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt("work", 1).status, "waiting_human");
    // Manager fix: the run row stays `running` while a step waits on a
    // person (run.rs's design; `fanout_join.rs` expects it too).
    assert_eq!(
        j.runs.iter().find(|r| r.id == run).unwrap().status,
        "running"
    );
    assert_eq!(trigger_states(&p.db)[&sched], PAUSED_BUDGET);
    let resolved = j.entries("inbox.resolved");
    assert_eq!(resolved.len(), 1, "{resolved:#?}");
    assert_eq!(resolved[0]["actor"]["kind"], "human");
    assert_eq!(resolved[0]["args"]["decision"], "leave_stopped");
    assert!(
        p.store
            .reader()
            .unwrap()
            .budget_raises()
            .unwrap()
            .is_empty()
    );
    assert_eq!(llm.calls(), 0);
    // Resolved once: a second answer of either kind is refused.
    assert!(p.store.writer().leave_stopped(person(), &ask.id).is_err());
    assert!(
        p.store
            .writer()
            .raise_once(person(), &ask.id, 10 * RI, Some(10 * RI))
            .is_err()
    );
}

/// The decisions a Budget ask takes, as the domain spells them.
#[test]
fn a_budget_ask_takes_leave_stopped_and_raise_once() {
    assert_eq!(
        Decision::allowed_for(InboxKind::BudgetAsk),
        &[Decision::LeaveStopped, Decision::RaiseOnce]
    );
    assert_eq!(Decision::LeaveStopped.as_str(), "leave_stopped");
    assert_eq!(Decision::RaiseOnce.as_str(), "raise_once");
    assert_eq!(Decision::parse("raise_once"), Some(Decision::RaiseOnce));
    assert!(Decision::ALL.contains(&Decision::LeaveStopped));
    assert!(!Decision::allowed_for(InboxKind::Review).contains(&Decision::RaiseOnce));
}

/// The generic resolve takes Leave stopped (the same handler) and refuses
/// Raise once, which carries its amount and its confirmation.
#[tokio::test]
async fn the_generic_resolve_refuses_raise_once_and_takes_leave_stopped() {
    let p = project();
    let (_run, ask) = stopped(&p, &one_step(paying("x", R as u64), RI / 2)).await;
    let before = journal(&p.db).audit;
    let refused = p
        .store
        .writer()
        .resolve_inbox_item(person(), &ask.id, Decision::RaiseOnce, None);
    let words = refused
        .expect_err("raise once is not a plain resolve")
        .to_string();
    assert!(words.contains("Raise once"), "{words}");
    assert_eq!(journal(&p.db).audit, before, "nothing written");
    assert_eq!(item_of(&p, &ask.id).status, "open");

    p.store
        .writer()
        .resolve_inbox_item(person(), &ask.id, Decision::LeaveStopped, None)
        .expect("leave stopped through the generic resolve");
    assert_eq!(item_of(&p, &ask.id).decision, Some(Decision::LeaveStopped));
    assert_eq!(journal(&p.db).attempt("work", 1).status, "waiting_human");
}

// ------------------------------------------------------------ Raise once

/// Matrix row "Raise once, step 2" (amount rules): at or under the cap and
/// under spend + reservation are refused with nothing written; the least
/// admitting amount is taken: the item resolved `raise_once`, one raise
/// row for the breach's scope, key and period, the attempt `running`,
/// audited as the person; a second raise of the item is refused.
#[tokio::test]
async fn raise_once_checks_its_amount_records_one_raise_and_moves_the_step_to_running() {
    let p = project();
    let (run, ask) = stopped(&p, &one_step(paying("x", R as u64), RI / 2)).await;
    let before = journal(&p.db);
    for bad in [RI / 2, RI / 2 - 1, RI - 1, 0, -RI] {
        let r = p
            .store
            .writer()
            .raise_once(person(), &ask.id, bad, Some(bad));
        assert!(r.is_err(), "raise to {bad} must be refused");
        let after = journal(&p.db);
        assert_eq!(after.audit, before.audit, "{bad}: nothing written");
        assert_eq!(after.shape(), before.shape(), "{bad}");
        assert_eq!(item_of(&p, &ask.id).status, "open", "{bad}");
    }
    assert!(
        p.store
            .reader()
            .unwrap()
            .budget_raises()
            .unwrap()
            .is_empty()
    );

    p.store
        .writer()
        .raise_once(person(), &ask.id, RI, Some(RI))
        .expect("spend 0 + reservation 0.1 fits a cap of 0.1");

    let item = item_of(&p, &ask.id);
    assert_eq!(item.status, "resolved");
    assert_eq!(item.decision, Some(Decision::RaiseOnce));
    assert!(resolved_by_person(&item), "{item:?}");
    let raises = p.store.reader().unwrap().budget_raises().unwrap();
    assert_eq!(raises.len(), 1, "{raises:#?}");
    let r = &raises[0];
    assert_eq!(r.item_id, ask.id);
    assert_eq!(r.run_id, run);
    assert_eq!(r.scope, CapScope::Run);
    assert_eq!(
        (r.scope_key.as_str(), r.period.as_str()),
        (run.as_str(), run.as_str())
    );
    assert_eq!((r.cap_micro, r.raised_to_micro), (RI / 2, RI));
    assert_eq!(r.currency, "EUR");
    assert!(
        r.raised_by.contains("\"kind\":\"human\""),
        "{}",
        r.raised_by
    );
    let j = journal(&p.db);
    assert_eq!(j.attempt("work", 1).status, "running");
    for action in ["budget.raised", "inbox.resolved"] {
        let e = j.entries(action);
        assert_eq!(e.len(), 1, "{action}: {:#?}", j.audit);
        assert_eq!(e[0]["actor"]["kind"], "human", "{action}");
    }
    assert!(
        p.store
            .writer()
            .raise_once(person(), &ask.id, 2 * RI, Some(2 * RI))
            .is_err(),
        "one raise per item"
    );
    assert_eq!(p.store.reader().unwrap().budget_raises().unwrap().len(), 1);
}

/// Scope `call` (no config key: the raise would never end) and an
/// unchecked breach (a cap that cannot be checked stays refused) cannot be
/// raised; nothing is written.
#[test]
fn raise_once_is_refused_for_the_call_scope_and_for_an_unchecked_breach() {
    // Call scope.
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let caps = CallCaps {
        call: Some(RI / 2),
        ..no_caps()
    };
    let (b, _) = breach_of(r.reserve(&step, R, WEEK, caps));
    assert_eq!(b.scope, CapScope::Call);
    let item = r.pause_at(&run, &step, b);
    let before = r.audit();
    let refused = r.raise(&item, 10 * RI);
    assert!(refused.is_err(), "a call cap cannot be raised");
    assert!(r.raises().is_empty());
    assert_eq!(r.audit(), before, "nothing written");
    assert_eq!(r.item(&item).status, "open");
    assert_eq!(r.status_of_step(&run, &step), "waiting_human");

    // Unchecked: a capped scope holds a row in another currency.
    let r = rig();
    let old = r.run("wf", "manual", &["work"]);
    let s = r.begin(&old, "work", "seat-a");
    let call = r.reserve_at(&s, R, WEEK, usd(), no_caps()).unwrap();
    r.settle(&call, None);
    r.finish_step(&s);
    r.finish_run(&old);
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-b");
    let caps = CallCaps {
        workflow_week: Some(100 * RI),
        ..no_caps()
    };
    let (b, _) = breach_of(r.reserve(&step, R, WEEK, caps));
    assert!(
        matches!(b.kind, am_store::BreachKind::Unchecked(_)),
        "{b:#?}"
    );
    let item = r.pause_at(&run, &step, b);
    let before = r.audit();
    assert!(
        r.raise(&item, 1000 * RI).is_err(),
        "unchecked stays refused"
    );
    assert!(r.raises().is_empty());
    assert_eq!(r.audit(), before);
    assert_eq!(r.item(&item).status, "open");
}

/// The golden flow's fan-out shape (three branches, quorum 3, ask), each
/// branch reserving 0.15 against a run cap of 0.25: two branches wait on
/// one shared ask.
fn fan_shape(models: [Arc<FakeLlm>; 3], max: u32, cap: i64) -> RunPlan {
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(models)
        .map(|(seat, m)| priced(branch(seat, m), max))
        .collect();
    let base = fan_plan(
        branches,
        4,
        Some((
            join_of(&SEATS, JoinWait::Quorum, 3, BranchFailure::Ask),
            fan_in(answers(GATHERED)),
        )),
    );
    let steps = base
        .steps
        .iter()
        .map(|s| {
            if s.key == FAN {
                priced(s.clone(), max)
            } else {
                s.clone()
            }
        })
        .collect();
    RunPlan {
        workflow: WF.into(),
        money: money_with(run_cap(cap)),
        steps,
        ..base
    }
}

/// A shared ask: Raise once moves every attempt linked to it that still
/// waits to `running`, with one raise row.
#[tokio::test]
async fn raise_once_on_a_shared_ask_moves_every_waiting_branch_to_running() {
    let p = project();
    let models: [Arc<FakeLlm>; 3] = std::array::from_fn(|i| {
        Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text(says(SEATS[i])).usage(0, 150_000),
        ]))
    });
    let outcome = run(&p, &fan_shape(models, 150_000, 250_000)).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let j = journal(&p.db);
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    let waiting: Vec<String> = SEATS
        .iter()
        .map(|s| branch_row(&j, s))
        .filter(|b| b.status == "waiting_human")
        .map(|b| b.id)
        .collect();
    assert_eq!(waiting.len(), 2, "{:#?}", j.shape());

    // Review: the raise must admit every waiting attempt's stopped call:
    // the largest spend plus the sum of the waiting reservations; one
    // below it is refused and writes nothing.
    let breaches: Vec<_> = p
        .store
        .reader()
        .unwrap()
        .budget_breaches(&asks[0].run_id)
        .unwrap()
        .into_iter()
        .filter(|b| b.item_id == asks[0].id && waiting.contains(&b.step_run_id))
        .collect();
    let needed = breaches.iter().map(|b| b.spend_micro).max().unwrap()
        + breaches.iter().map(|b| b.reservation_micro).sum::<i64>();
    let before = journal(&p.db);
    p.store
        .writer()
        .raise_once(person(), &asks[0].id, needed - 1, Some(needed - 1))
        .expect_err("a raise below every waiting call's sum");
    let after = journal(&p.db);
    assert_eq!(after.steps, before.steps, "nothing written");
    assert!(
        p.store
            .reader()
            .unwrap()
            .budget_raises()
            .unwrap()
            .is_empty()
    );

    p.store
        .writer()
        .raise_once(person(), &asks[0].id, 1_000_000, Some(1_000_000))
        .expect("a raise that admits both stopped calls");

    let j = journal(&p.db);
    for id in &waiting {
        let row = j.steps.iter().find(|s| &s.id == id).unwrap();
        assert_eq!(row.status, "running", "{:#?}", j.shape());
    }
    assert_eq!(p.store.reader().unwrap().budget_raises().unwrap().len(), 1);
}

// ------------------------------------------------------------ Continue

/// Matrix row "Continue after raise": a person's `resume_run` continues the
/// same attempt: it re-reserves under the raised cap, the call is made,
/// the run finishes, and the settled spend is within the raised cap.
#[tokio::test]
async fn after_a_raise_resume_continues_the_same_attempt_within_the_raised_cap() {
    let p = project();
    let llm = paying("done", R as u64);
    let plan = one_step(llm.clone(), RI / 2);
    let (run, ask) = stopped(&p, &plan).await;
    p.store
        .writer()
        .raise_once(person(), &ask.id, RI, Some(RI))
        .unwrap();

    let resumed =
        am_engine::resume::resume_run(&p.store, &run, &plan, CancellationToken::new(), owner())
            .await
            .expect("the person's resume goes on");

    assert_eq!(resumed.outcome.status, "succeeded", "{resumed:?}");
    assert_eq!(llm.calls(), 1, "the stopped call is made once");
    let j = journal(&p.db);
    assert_eq!(
        j.attempts("work").len(),
        1,
        "the same attempt: {:#?}",
        j.shape()
    );
    assert_eq!(j.attempt("work", 1).status, "succeeded");
    assert!(settled_of(&j.ledger) <= RI, "{:#?}", j.ledger);
    assert_eq!(settled_of(&j.ledger), RI);
    assert_eq!(budget_asks(&j).len(), 1, "no second ask");
}

// ------------------------------------------------------------ Period

/// Matrix row "Raise ends with period": a seat-week raise in week W lets a
/// later call in W through; in W+1 the config cap alone applies and the
/// same call is refused (a new breach).
#[test]
fn a_seat_week_raise_ends_with_its_week() {
    let r = rig();
    let caps = || CallCaps {
        seat_week: Some(RI / 2),
        seat_workflows: vec!["wf".into()],
        ..no_caps()
    };
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let (b, _) = breach_of(r.reserve(&step, R, WEEK, caps()));
    assert_eq!(b.scope, CapScope::SeatWeek);
    assert_eq!((b.scope_key.as_str(), b.period.as_str()), ("seat-a", WEEK));
    let item = r.pause_at(&run, &step, b);
    r.raise(&item, 3 * RI).expect("raised for the week");
    assert_eq!(r.status_of_step(&run, &step), "running");
    // Review: the meters show the raised cap while it is in force.
    let budgets = am_store::Budgets {
        seats: [(
            "seat-a".to_string(),
            am_store::SeatCaps {
                per_week: Some(RI / 2),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    let lines = r
        .reader()
        .budget_lines(&budgets, budget::CURRENCY, WEEK, MONTH)
        .unwrap();
    let seat_week = lines
        .iter()
        .find(|l| l.scope == CapScope::SeatWeek)
        .expect("the seat-week line");
    assert_eq!(seat_week.cap_micro, 3 * RI, "the line shows the raised cap");

    // Week W: the raised cap holds, for this run and any other.
    let call = r.reserve(&step, R, WEEK, caps()).expect("fits the raise");
    r.settle(&call, None);
    r.finish_step(&step);
    r.finish_run(&run);
    let other = r.run("wf", "manual", &["work"]);
    let s2 = r.begin(&other, "work", "seat-a");
    let call = r
        .reserve(&s2, R, WEEK, caps())
        .expect("another run of the same week fits the raise");
    r.settle(&call, None);
    r.finish_step(&s2);
    r.finish_run(&other);

    // Week W+1: the config cap only.
    let next = r.run("wf", "manual", &["work"]);
    let s3 = r.begin(&next, "work", "seat-a");
    let (b, _) = breach_of(r.reserve(&s3, R, NEXT_WEEK, caps()));
    assert_eq!(b.cap_micro, RI / 2, "the config cap, not the raise");
    assert_eq!(b.period, NEXT_WEEK);
    let _ = MONTH;
}

// ------------------------------------------------------------ Second breach

/// Matrix row "Second breach same attempt" (owner decision (a)): after its
/// one raise, the attempt's next call passes the raised cap: nothing is
/// called, the attempt ends `failed` with one Failure item naming the
/// scope, the spend, the cap and that its one Raise once was used; the
/// workflow's schedules go `paused:budget`; no second Budget ask.
#[tokio::test]
async fn a_second_breach_of_the_same_attempt_after_its_raise_stops_it() {
    let p = project();
    let sched = trigger(&p.store, WF, 0, true);
    // First reply fails the schema (a repair call follows in the same
    // attempt); each call reserves 0.1 and settles 0.1.
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("not the schema").usage(0, R as u64),
        ScriptedTurn::text(r#"{"line":"done"}"#).usage(0, R as u64),
    ]));
    let step = with_schema(priced_step("work", "seat-a", R, llm.clone()), line_schema());
    let plan = capped_plan(vec![step], run_cap(RI / 2));
    let (run, ask) = stopped(&p, &plan).await;
    // Admits exactly the stopped call.
    p.store
        .writer()
        .raise_once(person(), &ask.id, RI, Some(RI))
        .unwrap();
    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::ResumeTrigger {
                trigger_id: sched.clone(),
                next_fire: "2026-12-01T08:00:00Z".into(),
            },
        )
        .unwrap();
    assert_eq!(trigger_states(&p.db)[&sched], "active");

    let resumed =
        am_engine::resume::resume_run(&p.store, &run, &plan, CancellationToken::new(), owner())
            .await
            .expect("the resume runs");

    assert_eq!(llm.calls(), 1, "the repair call is never made");
    let j = journal(&p.db);
    assert_eq!(j.attempts("work").len(), 1);
    assert_eq!(j.attempt("work", 1).status, "failed", "{:#?}", j.shape());
    assert_ne!(resumed.outcome.status, "succeeded", "{resumed:?}");
    assert_eq!(budget_asks(&j).len(), 1, "no second Budget ask");
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{:#?}", j.items);
    let body = failures[0].body.words();
    for needle in [
        "run cap",
        "EUR 0.1",
        "Raise once was used",
        "Nothing was called",
    ] {
        assert!(
            body.contains(needle),
            "the Failure names {needle:?}: {body}"
        );
    }
    assert_eq!(trigger_states(&p.db)[&sched], PAUSED_BUDGET);
    assert!(settled_of(&j.ledger) <= RI, "{:#?}", j.ledger);
    let again: Vec<_> = j
        .entries("budget.breached")
        .into_iter()
        .filter(|e| e["args"]["again"] == true)
        .collect();
    assert_eq!(again.len(), 1, "{:#?}", j.audit);
}

/// The engine's second-breach stop is refused unless the attempt's Budget
/// ask was resolved; a pause is refused when the attempt already holds a
/// breach row. Both write nothing.
#[test]
fn the_second_breach_commands_hold_their_preconditions() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let caps = || CallCaps {
        run: Some(RI / 2),
        ..no_caps()
    };
    let (b, _) = breach_of(r.reserve(&step, R, WEEK, caps()));
    let failure = || am_store::NewInboxItem {
        kind: InboxKind::Failure,
        ..ask_item("work")
    };
    // Before any breach row: refused.
    let before = r.audit();
    assert!(
        r.exec(WriteCommand::StopAtBudgetAgain {
            step_run_id: step.clone(),
            breach: b.clone(),
            item: failure(),
        })
        .is_err()
    );
    assert_eq!(r.audit(), before);
    let item = r.pause_at(&run, &step, b.clone());
    // The ask still open: refused.
    let before = r.audit();
    assert!(
        r.exec(WriteCommand::StopAtBudgetAgain {
            step_run_id: step.clone(),
            breach: b.clone(),
            item: failure(),
        })
        .is_err()
    );
    assert_eq!(r.audit(), before);
    r.raise(&item, RI).unwrap();
    // A second pause of the same attempt: refused.
    let before = r.audit();
    assert!(
        r.exec(WriteCommand::PauseForBudget {
            step_run_id: step.clone(),
            breach: b.clone(),
            item: ask_item("work"),
            start: None,
        })
        .is_err()
    );
    assert_eq!(r.audit(), before);
    // A person cannot send the stop.
    assert!(
        r.store
            .writer()
            .exec(
                owner(),
                WriteCommand::StopAtBudgetAgain {
                    step_run_id: step.clone(),
                    breach: b.clone(),
                    item: failure(),
                },
            )
            .is_err()
    );
    // The engine can, once the ask is resolved.
    r.exec(WriteCommand::StopAtBudgetAgain {
        step_run_id: step.clone(),
        breach: b,
        item: failure(),
    })
    .expect("the second-breach stop");
    assert_eq!(r.status_of_step(&run, &step), "failed");
}
