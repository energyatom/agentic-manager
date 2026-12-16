//! Trust test, RULE-11 (epic 4 story 2; AD-9 "Branches", AD-40 "Budget";
//! plan matrix row "Branches"): N concurrent fan-out branches reserve
//! against their shared run, seat, workflow and company scopes in one
//! writer check each, so they are never jointly past a shared cap. On the
//! golden flow's fan-out shape (three seats, quorum 3, on branch failure ask), with
//! each branch reserving 40% of the run cap: the third reservation is
//! refused, only its branch waits (`waiting_human`) with one Budget ask for
//! the run, the other two finish, the run waits, and the settled spend is
//! within the cap. A second breaching branch of the same run, scope and
//! period links to that ask through `budget_breaches` (no second item).
//! Then 50 seeded interleavings on paused time with random FakeLlm delays:
//! no shared scope is ever jointly passed.
//!
//! The fan-out rig is `../engine/support/fanout.rs`; the budget API is
//! pinned in `support/budget.rs`. Written before the API exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/fanout.rs"]
mod fanout;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use am_engine::run::{BranchFailure, JoinWait, RunPlan, StepPlan};
use am_store::{Budgets, WorkflowCaps};
use am_testkit::{FakeLlm, ScriptedTurn};
use budget_run::*;
use fanout::*;
use support::{journal, project};

/// The run cap and each branch's reservation (40% of it).
const CAP: i64 = 250_000;
const BRANCH: u32 = 100_000;

fn run_cap(cap: i64) -> Budgets {
    workflow_caps(WorkflowCaps {
        per_run: Some(cap),
        ..no_workflow_caps()
    })
}

/// The golden flow's fan-out shape: `first` (local), the fan-out over the three seats
/// (quorum 3, ask), the fan-in `gather` (local); each branch priced at
/// `max` on its model.
fn fan_shape(models: [Arc<FakeLlm>; 3], max: u32, budgets: Budgets) -> RunPlan {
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
        money: money_with(budgets),
        steps,
        ..base
    }
}

fn three_models(usage: u64) -> [Arc<FakeLlm>; 3] {
    std::array::from_fn(|i| {
        Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text(says(SEATS[i])).usage(0, usage),
        ]))
    })
}

/// Matrix row "Branches": the third branch's reservation is refused, only
/// it waits, one Budget ask, the other two succeed, the run waits, settled
/// spend is within the cap and no reservation is left open.
#[tokio::test]
async fn the_third_branch_at_forty_percent_each_waits_alone_with_one_budget_ask() {
    let p = project();
    let models = three_models(BRANCH as u64);
    let plan = fan_shape(models.clone(), BRANCH, run_cap(CAP));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let made: usize = models.iter().map(|m| m.calls()).sum();
    assert_eq!(made, 2, "the third call is never made");
    let j = journal(&p.db);
    let states: Vec<String> = SEATS.iter().map(|s| branch_row(&j, s).status).collect();
    assert_eq!(
        states.iter().filter(|s| *s == "succeeded").count(),
        2,
        "{states:?}"
    );
    assert_eq!(
        states.iter().filter(|s| *s == "waiting_human").count(),
        1,
        "{states:?}"
    );
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    let waiting = SEATS
        .iter()
        .map(|s| branch_row(&j, s))
        .find(|b| b.status == "waiting_human")
        .unwrap();
    assert_eq!(asks[0].step_run_id.as_deref(), Some(&waiting.id[..]));
    assert!(
        j.calls_of(&waiting.id).is_empty(),
        "no call row for the refused branch"
    );
    assert!(
        // Story 3.14's BeginFanOut puts the fan-in in `waiting_branches`
        // before any branch starts; it never starts while a branch waits.
        j.attempts(FAN_IN)
            .iter()
            .all(|g| g.status == "waiting_branches"),
        "the fan-in does not start: {:#?}",
        j.shape()
    );
    assert!(settled_of(&j.ledger) <= CAP);
    assert_nothing_open(&p.db, &outcome.run_id);
}

/// A second breaching branch of the same run, scope and period is linked
/// to the open Budget ask in `budget_breaches`; no second item.
#[tokio::test]
async fn a_second_breaching_branch_links_to_the_same_budget_ask() {
    let p = project();
    let models = three_models(150_000);
    let plan = fan_shape(models.clone(), 150_000, run_cap(CAP));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let made: usize = models.iter().map(|m| m.calls()).sum();
    assert_eq!(made, 1, "only the first branch's call fits");
    let j = journal(&p.db);
    let waiting: Vec<_> = SEATS
        .iter()
        .map(|s| branch_row(&j, s))
        .filter(|b| b.status == "waiting_human")
        .collect();
    assert_eq!(waiting.len(), 2, "{:#?}", j.shape());
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "one ask for the run: {:#?}", j.items);
    let breaches = p
        .store
        .reader()
        .unwrap()
        .budget_breaches(&outcome.run_id)
        .unwrap();
    assert_eq!(breaches.len(), 2, "{breaches:#?}");
    assert!(breaches.iter().all(|b| b.item_id == asks[0].id));
    let mut linked: Vec<&str> = breaches.iter().map(|b| b.step_run_id.as_str()).collect();
    linked.sort();
    let mut ids: Vec<&str> = waiting.iter().map(|b| b.id.as_str()).collect();
    ids.sort();
    assert_eq!(linked, ids);
    assert!(settled_of(&j.ledger) <= CAP);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

/// 50 seeded interleavings (random delays on paused time, random sizes and
/// caps): the run, workflow-week and company-week scopes are never jointly
/// passed, by settled plus reserved spend, and nothing stays reserved.
#[tokio::test(start_paused = true)]
async fn fifty_seeded_interleavings_never_pass_a_shared_scope_jointly() {
    let mut refused = 0;
    for seed in 1..=50u64 {
        let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
        let max = rng.range(50_000, 150_000) as u32;
        let models: [Arc<FakeLlm>; 3] = std::array::from_fn(|i| {
            let delay = Duration::from_millis(rng.range(0, 2_000));
            let usage = rng.range(0, max as u64);
            Arc::new(FakeLlm::new(vec![
                ScriptedTurn::text(says(SEATS[i]))
                    .usage(0, usage)
                    .delay(delay),
            ]))
        });
        let run_cap = rng.range(100_000, 400_000) as i64;
        let week_cap = rng.range(100_000, 400_000) as i64;
        let company = rng.range(100_000, 400_000) as i64;
        let budgets = Budgets {
            company_week: Some(company),
            workflows: BTreeMap::from([(
                WF.to_string(),
                WorkflowCaps {
                    per_run: Some(run_cap),
                    scheduled_per_run: None,
                    per_week: Some(week_cap),
                    per_month: None,
                    ..Default::default()
                },
            )]),
            seats: BTreeMap::new(),
            chain: None,
        };
        let p = project();
        let outcome = run(&p, &fan_shape(models, max, budgets)).await;
        assert!(
            ["succeeded", "waiting_human"].contains(&outcome.status.as_str()),
            "seed {seed}: {outcome:?}"
        );
        let j = journal(&p.db);
        let spent = spend_of(&j.ledger);
        let lowest = run_cap.min(week_cap).min(company);
        assert!(spent <= lowest, "seed {seed}: {spent} > {lowest}");
        assert_nothing_open(&p.db, &outcome.run_id);
        let asks = budget_asks(&j);
        if outcome.status == "waiting_human" {
            refused += 1;
            assert_eq!(asks.len(), 1, "seed {seed}: one ask: {:#?}", j.items);
        } else {
            assert!(asks.is_empty(), "seed {seed}");
        }
    }
    assert!(refused > 0, "some interleaving reaches a cap");
}

/// Owner answer (5), 2026-12-12: a branch waiting at its budget that its
/// join cancels (quorum met) keeps its open Budget ask, labelled "branch
/// cancelled" in the item's words; nothing else changes.
#[tokio::test(start_paused = true)]
async fn a_budget_ask_of_a_branch_cancelled_at_its_join_says_branch_cancelled() {
    let p = project();
    let slow = |seat: &str| -> Arc<FakeLlm> {
        Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text(says(seat))
                .usage(0, BRANCH as u64)
                .delay(Duration::from_secs(5)),
        ]))
    };
    let one = slow(SEATS[0]);
    let two = slow(SEATS[1]);
    // Reserves more than the whole run cap: always refused, at once.
    let three = Arc::new(FakeLlm::new(vec![ScriptedTurn::text(says(SEATS[2]))]));
    let branches = vec![
        priced(branch(SEATS[0], one), BRANCH),
        priced(branch(SEATS[1], two), BRANCH),
        priced(branch(SEATS[2], three.clone()), 300_000),
    ];
    let base = fan_plan(
        branches,
        4,
        Some((
            join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Ask),
            fan_in(answers(GATHERED)),
        )),
    );
    let plan = RunPlan {
        workflow: WF.into(),
        money: money_with(run_cap(CAP)),
        ..base
    };

    let outcome = run(&p, &plan).await;

    assert_eq!(three.calls(), 0, "{outcome:?}");
    let j = journal(&p.db);
    let third = branch_row(&j, SEATS[2]);
    assert_eq!(third.status, "cancelled", "{:#?}", j.shape());
    assert_eq!(third.ended_reason.as_deref(), Some("cancelled_at_join"));
    let asks = budget_asks(&j);
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    assert_eq!(asks[0].step_run_id.as_deref(), Some(&third.id[..]));
    assert!(
        asks[0].title.contains("branch cancelled"),
        "{}",
        asks[0].title
    );
    // The other branches' items, had they any, are not labelled.
    assert!(
        j.items
            .iter()
            .filter(|i| i.step_run_id.as_deref() != Some(&third.id[..]))
            .all(|i| !i.title.contains("branch cancelled"))
    );
}
