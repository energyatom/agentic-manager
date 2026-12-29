//! Trust test, RULE-11 (epic 4 story 2; AD-9; plan acceptance "settled
//! spend at a scope never exceeds its cap"): 48 seeded runs on FakeLlm
//! with random caps at every configurable scope (workflow per run, week
//! and month; seat per run, week and month; company week) and random usage
//! at or below each reservation. After each run, the settled spend at each
//! scope is at most its cap, and nothing is left reserved.
//!
//! A seeded xorshift PRNG (no new crate). Engine level, on
//! `support/budget_run.rs`. Written before the API exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

use std::collections::BTreeMap;
use std::sync::Arc;

use am_engine::run::StepPlan;
use am_store::{Budgets, LedgerRow, SeatCaps, WorkflowCaps};
use am_testkit::{FakeLlm, ScriptedTurn};
use budget_run::*;
use support::{journal, project};

const SEEDS: u64 = 48;
const SEATS: [&str; 2] = ["seat-a", "seat-b"];

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// In `lo..=hi`.
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
    /// A cap in micro-EUR, or none one time in four.
    fn cap(&mut self) -> Option<i64> {
        if self.next().is_multiple_of(4) {
            None
        } else {
            Some(self.range(50_000, 900_000) as i64)
        }
    }
}

fn random_budgets(rng: &mut Rng) -> Budgets {
    let mut seats = BTreeMap::new();
    for seat in SEATS {
        seats.insert(
            seat.to_string(),
            SeatCaps {
                per_run: rng.cap(),
                per_week: rng.cap(),
                per_month: rng.cap(),
                workflows: vec![WF.into()],
                ..Default::default()
            },
        );
    }
    Budgets {
        company_week: rng.cap(),
        workflows: BTreeMap::from([(
            WF.to_string(),
            WorkflowCaps {
                per_run: rng.cap(),
                scheduled_per_run: None,
                per_week: rng.cap(),
                per_month: rng.cap(),
                ..Default::default()
            },
        )]),
        seats,
        chain: None,
    }
}

fn random_steps(rng: &mut Rng) -> Vec<StepPlan> {
    let n = rng.range(2, 5);
    (0..n)
        .map(|i| {
            let max = rng.range(10_000, 200_000);
            let usage = rng.range(0, max);
            let llm = Arc::new(FakeLlm::new(vec![
                ScriptedTurn::text("done").usage(0, usage),
            ]));
            let seat = SEATS[rng.range(0, 1) as usize];
            priced_step(&format!("s{i}"), seat, max as u32, llm)
        })
        .collect()
}

/// `run_of`: the run of each ledger row, by model call id.
fn check(
    seed: u64,
    budgets: &Budgets,
    ledger: &[LedgerRow],
    runs: &[String],
    run_of: &BTreeMap<String, String>,
) {
    let settled =
        |f: &dyn Fn(&LedgerRow) -> bool| -> i64 { settled_of(ledger.iter().filter(|l| f(l))) };
    assert!(
        ledger.iter().all(|l| l.state == "settled"),
        "seed {seed}: nothing left reserved"
    );
    let wf = &budgets.workflows[WF];
    if let Some(cap) = budgets.company_week {
        assert!(settled(&|_| true) <= cap, "seed {seed}: company week");
    }
    if let Some(cap) = wf.per_week {
        assert!(settled(&|_| true) <= cap, "seed {seed}: workflow week");
    }
    if let Some(cap) = wf.per_month {
        assert!(settled(&|_| true) <= cap, "seed {seed}: workflow month");
    }
    for run in runs {
        let in_run = |l: &LedgerRow| run_of.get(&l.model_call_id) == Some(run);
        if let Some(cap) = wf.per_run {
            assert!(settled(&in_run) <= cap, "seed {seed}: run {run}");
        }
        for seat in SEATS {
            if let Some(cap) = budgets.seats[seat].per_run {
                let s = settled(&|l| in_run(l) && l.seat.as_deref() == Some(seat));
                assert!(s <= cap, "seed {seed}: seat {seat} in run {run}");
            }
        }
    }
    for seat in SEATS {
        let s = settled(&|l| l.seat.as_deref() == Some(seat));
        let caps = &budgets.seats[seat];
        if let Some(cap) = caps.per_week {
            assert!(s <= cap, "seed {seed}: seat {seat} week");
        }
        if let Some(cap) = caps.per_month {
            assert!(s <= cap, "seed {seed}: seat {seat} month");
        }
    }
}

#[tokio::test]
async fn settled_spend_never_passes_a_cap_at_any_scope() {
    let mut waited = 0;
    for seed in 1..=SEEDS {
        let mut rng = Rng::new(seed);
        let budgets = random_budgets(&mut rng);
        let p = project();
        let mut runs = Vec::new();
        // Up to two runs of the workflow in the same week, the second only
        // when the first finished (a waiting run holds the workflow).
        for _ in 0..2 {
            let plan = capped_plan(random_steps(&mut rng), budgets.clone());
            let outcome = run_from(&p.store, &plan, "manual").await;
            runs.push(outcome.run_id.clone());
            if outcome.status != "succeeded" {
                assert_eq!(outcome.status, "waiting_human", "seed {seed}: {outcome:?}");
                waited += 1;
                break;
            }
        }
        let j = journal(&p.db);
        let reader = am_store::Reader::open(&p.db).unwrap();
        let mut run_of = BTreeMap::new();
        for run in &j.runs {
            for l in reader.ledger_for_run(&run.id).unwrap() {
                run_of.insert(l.model_call_id, run.id.clone());
            }
        }
        check(seed, &budgets, &j.ledger, &runs, &run_of);
        assert!(
            budget_asks(&j).len() <= 1,
            "seed {seed}: at most one Budget ask per waiting run"
        );
    }
    assert!(waited > 0, "some seed reaches a cap");
    assert!(waited < SEEDS, "some seed stays under every cap");
}
