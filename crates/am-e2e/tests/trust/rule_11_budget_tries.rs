//! Trust test, RULE-11 (epic 4 story 2; AD-9, AD-19, AD-40..AD-42; plan
//! matrix rows "Tries/fallback (DR-240)", "Review call (DR-265)", "Hand-off
//! run (DR-257)"): every try reserves through the same writer check, so a
//! retry or a fallback try that would pass a cap is not made and the step
//! waits with a Budget ask (no further try); a person's branch Retry is
//! checked the same way; a review call is checked like any call of the
//! review step's seat, against the sending run's workflow caps; a run that
//! a hand-off started is held to its own workflow's caps, at the lower
//! (scheduled) run cap.
//!
//! Engine level on the existing rigs (`../engine/support/{fanout,handoff,
//! review}.rs`) and `support/budget_run.rs`. Paused time for the retry
//! backoff; FakeLlm only. Written before the API exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/fanout.rs"]
mod fanout;

#[path = "../engine/support/handoff.rs"]
mod handoff;

#[path = "../engine/support/review.rs"]
mod review;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

use std::collections::BTreeMap;
use std::sync::Arc;

use am_domain::{LlmProvider, ProviderError, QuestionChoice};
use am_engine::run::{BranchFailure, JoinWait, ModelLink, RunPlan, continue_run};
use am_store::{Budgets, HandOffPayload, SeatCaps, WorkflowCaps};
use am_testkit::{FakeLlm, ScriptedTurn};
use budget_run::*;
use support::{journal, project, step, texts};
use tokio_util::sync::CancellationToken;

const R: u32 = 100_000;
const RI: i64 = R as i64;

fn http(status: u16) -> ScriptedTurn {
    ScriptedTurn::fail(ProviderError::Http {
        status,
        body: "test".into(),
        retry_after_ms: None,
    })
}

fn run_cap(cap: i64) -> Budgets {
    workflow_caps(WorkflowCaps {
        per_run: Some(cap),
        ..no_workflow_caps()
    })
}

/// DR-240, retries: link 0 answers 503 twice. Each failed try settles at
/// its reservation, so the third try (R more) would pass the run cap of
/// 2.5 R: it is not made, the step waits with one Budget ask, no further
/// try.
#[tokio::test(start_paused = true)]
async fn a_retry_that_would_pass_the_run_cap_is_not_made() {
    let p = project();
    let llm = Arc::new(FakeLlm::new(vec![
        http(503),
        http(503),
        ScriptedTurn::text("done").usage(0, R as u64),
    ]));
    let plan = capped_plan(
        vec![priced_step("work", "seat-a", R, llm.clone())],
        run_cap(2 * RI + RI / 2),
    );

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 2, "the third try is never made");
    let j = journal(&p.db);
    assert_eq!(j.calls.len(), 2, "{:#?}", j.calls);
    assert_eq!(j.attempt("work", 1).status, "waiting_human");
    assert_eq!(budget_asks(&j).len(), 1, "{:#?}", j.items);
    assert!(settled_of(&j.ledger) <= 2 * RI + RI / 2);
    assert!(j.ledger.iter().all(|l| l.state == "settled"), "no open try");
}

/// DR-240, fallbacks: link 0 fails for good (HTTP 400, settled at its
/// reservation); the fallback try would pass the run cap: it is not made.
#[tokio::test(start_paused = true)]
async fn a_fallback_try_that_would_pass_the_run_cap_is_not_made() {
    let p = project();
    let zero = Arc::new(FakeLlm::new(vec![http(400)]));
    let spare = paying("from the fallback", R as u64);
    let mut work = priced_step("work", "seat-a", R, zero.clone());
    work.fallbacks = vec![ModelLink {
        account: "spare".into(),
        model: "spare-model".into(),
        display: "Spare".into(),
        provider: spare.clone() as Arc<dyn LlmProvider>,
        price: budget::per_token(),
    }];
    let plan = capped_plan(vec![work], run_cap(RI + RI / 2));

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!((zero.calls(), spare.calls()), (1, 0));
    let j = journal(&p.db);
    assert_eq!(j.calls.len(), 1);
    assert_eq!(j.attempt("work", 1).status, "waiting_human");
    assert_eq!(budget_asks(&j).len(), 1);
    assert!(settled_of(&j.ledger) <= RI + RI / 2);
}

/// A person's branch Retry: the retried branch's call is checked too; past
/// the run cap it is not made and the branch waits with a Budget ask.
#[tokio::test(start_paused = true)]
async fn a_persons_branch_retry_is_checked_against_the_run_cap() {
    let p = project();
    let one = paying("one", R as u64);
    let two = Arc::new(FakeLlm::new(vec![
        fanout::failing_turn(),
        ScriptedTurn::text("two").usage(0, R as u64),
    ]));
    let three = paying("three", R as u64);
    let gather = fanout::answers(fanout::GATHERED);
    let base = fanout::three(
        [
            one.clone() as Arc<dyn LlmProvider>,
            two.clone() as Arc<dyn LlmProvider>,
            three.clone() as Arc<dyn LlmProvider>,
        ],
        fanout::join_of(&fanout::SEATS, JoinWait::All, 3, BranchFailure::Ask),
        gather.clone(),
    );
    let plan = RunPlan {
        workflow: WF.into(),
        money: money_with(run_cap(3 * RI + RI / 2)),
        steps: base
            .steps
            .iter()
            .map(|s| {
                if s.key == fanout::FAN {
                    priced(s.clone(), R)
                } else {
                    s.clone()
                }
            })
            .collect(),
        fan_outs: base
            .fan_outs
            .iter()
            .map(|f| {
                let mut f = f.clone();
                f.branches = f.branches.into_iter().map(|b| priced(b, R)).collect();
                f
            })
            .collect(),
        ..base
    };
    let waiting = run_from(&p.store, &plan, "manual").await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().expect("the fan-in Question");
    assert!(
        budget_asks(&journal(&p.db)).is_empty(),
        "3 R spent of 3.5 R"
    );

    fanout::answer(&p.store, &item, QuestionChoice::RetryBranches);
    let outcome = continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(two.calls(), 1, "the retried branch's call is never made");
    assert_eq!(gather.calls(), 0);
    let j = journal(&p.db);
    let retried = fanout::branch_attempts(&j, fanout::SEATS[1]);
    assert_eq!(retried.len(), 2, "{:#?}", j.shape());
    assert_eq!(retried[1].status, "waiting_human");
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].step_run_id.as_deref(), Some(&retried[1].id[..]));
    assert!(settled_of(&j.ledger) <= 3 * RI + RI / 2);
}

/// The AI-reviewed flow: the producer and the reviewer each priced at R.
fn reviewed_flow(producer: Arc<FakeLlm>, checker: Arc<FakeLlm>, budgets: Budgets) -> RunPlan {
    let mut r = review::ai_review(review::PRODUCER, checker, 2, None);
    r.reviewer = r.reviewer.map(|s| priced(s, R));
    let mut plan = review::gated_flow(producer, r);
    plan.steps = plan
        .steps
        .iter()
        .map(|s| {
            if s.key == review::PRODUCER {
                priced(s.clone(), R)
            } else {
                s.clone()
            }
        })
        .collect();
    RunPlan {
        workflow: WF.into(),
        money: money_with(budgets),
        ..plan
    }
}

/// DR-265: the review call is checked against the sending run's workflow
/// caps; past the run cap it is not made and the review step waits.
#[tokio::test]
async fn a_review_call_past_the_sending_runs_cap_is_not_made() {
    let p = project();
    let producer = paying(review::FIRST_DRAFT, R as u64);
    let checker = paying(&review::approve(), R as u64);
    let plan = reviewed_flow(producer.clone(), checker.clone(), run_cap(RI + RI / 2));

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!((producer.calls(), checker.calls()), (1, 0));
    let j = journal(&p.db);
    let reviews = review::reviews_of(&j, review::PRODUCER);
    assert_eq!(reviews.len(), 1, "{:#?}", j.shape());
    assert_eq!(reviews[0].status, "waiting_human");
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    assert_eq!(asks[0].step_run_id.as_deref(), Some(&reviews[0].id[..]));
}

/// DR-265: the review call is checked against the reviewer seat's caps.
#[tokio::test]
async fn a_review_call_past_the_reviewer_seats_cap_is_not_made() {
    let p = project();
    let producer = paying(review::FIRST_DRAFT, R as u64);
    let checker = paying(&review::approve(), R as u64);
    let budgets = Budgets {
        company_week: None,
        workflows: BTreeMap::new(),
        seats: BTreeMap::from([(
            review::CHECKER.to_string(),
            SeatCaps {
                per_week: Some(RI - 1),
                ..no_seat_caps(&[WF])
            },
        )]),
        chain: None,
    };
    let plan = reviewed_flow(producer.clone(), checker.clone(), budgets);

    let outcome = run_from(&p.store, &plan, "manual").await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!((producer.calls(), checker.calls()), (1, 0));
    let j = journal(&p.db);
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1);
    assert!(
        asks[0].body.words().contains("seat week cap"),
        "{}",
        asks[0].body.words()
    );
}

/// DR-257: a run that a hand-off started is held to its own workflow's
/// caps, at the lower (scheduled) run cap.
#[tokio::test]
async fn a_handoff_run_takes_its_own_workflows_lower_run_cap() {
    let p = project();
    let budgets = Budgets {
        company_week: None,
        workflows: BTreeMap::from([(
            handoff::RECV_WF.to_string(),
            WorkflowCaps {
                per_run: Some(10 * RI),
                scheduled_per_run: Some(RI - 1),
                per_week: None,
                per_month: None,
                ..Default::default()
            },
        )]),
        seats: BTreeMap::new(),
        chain: None,
    };
    let sender = RunPlan {
        money: money_with(budgets.clone()),
        ..handoff::sending_to_workflow(
            step(handoff::SENDER, texts(&[handoff::SENT])),
            None,
            HandOffPayload::Output,
        )
    };
    let taker = paying(handoff::TAKEN, R as u64);
    let receiver = RunPlan {
        money: money_with(budgets),
        ..handoff::receiving(vec![priced(step(handoff::TAKER, taker.clone()), R)])
    };

    assert_eq!(handoff::drive(&p.store, &sender).await.status, "succeeded");
    handoff::deliver(&p.db);
    let outcome = handoff::start_receiver(&p.store, &receiver)
        .await
        .expect("the hand-off queued a run");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(taker.calls(), 0);
    let j = journal(&p.db);
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    assert!(
        asks[0].body.words().contains("run cap"),
        "{}",
        asks[0].body.words()
    );
}

/// DR-257: the sending workflow's caps never apply to the run its hand-off
/// started.
#[tokio::test]
async fn a_handoff_run_is_not_held_to_the_senders_caps() {
    let p = project();
    let budgets = Budgets {
        company_week: None,
        workflows: BTreeMap::from([(
            WF.to_string(),
            WorkflowCaps {
                per_run: Some(0),
                scheduled_per_run: Some(0),
                per_week: Some(0),
                per_month: Some(0),
                ..Default::default()
            },
        )]),
        seats: BTreeMap::new(),
        chain: None,
    };
    let sender = RunPlan {
        money: money_with(budgets.clone()),
        ..handoff::sending_to_workflow(
            step(handoff::SENDER, texts(&[handoff::SENT])),
            None,
            HandOffPayload::Output,
        )
    };
    let taker = paying(handoff::TAKEN, R as u64);
    let receiver = RunPlan {
        money: money_with(budgets),
        ..handoff::receiving(vec![priced(step(handoff::TAKER, taker.clone()), R)])
    };

    assert_eq!(handoff::drive(&p.store, &sender).await.status, "succeeded");
    handoff::deliver(&p.db);
    let outcome = handoff::start_receiver(&p.store, &receiver)
        .await
        .expect("the hand-off queued a run");

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(taker.calls(), 1);
}
