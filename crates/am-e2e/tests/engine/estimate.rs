//! Epic org-seats-ui story 7 (R12; AD-9, AD-37; prd SM-6): what a run may
//! cost, before it starts. A range with its basis from the plan's own prices
//! until three runs exist, then from the ledger's history; stored with the
//! run; read only, so no cap and no reservation is touched.
//!
//! Prices and rates are fake: 3.00 and 15.00 USD per million tokens, 1.00
//! EUR per USD. FakeLlm and FakeClock only. Written before the API exists.
#![forbid(unsafe_code)]

mod support;

use std::sync::Arc;

use am_domain::Instruction;
use am_domain::money::{CallPrice, Rate};
use am_engine::estimate::{CapWarning, Estimate, cap_warning, estimate};
use am_engine::run::{
    BudgetLine, Budgets, CapScope, FanOutPlan, RunMoney, RunOutcome, RunPlan, SeatCaps, StepPlan,
    WorkflowCaps, run_plan, start_queued,
};
use am_store::WriteCommand;
use am_testkit::{FakeLlm, ScriptedTurn};
use support::*;
use tokio_util::sync::CancellationToken;

fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

fn cloud_money() -> RunMoney {
    RunMoney {
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(1_000_000),
            snapshot: "c".repeat(64),
            prices_updated: Some("2026-12-01".into()),
        },
        ..money()
    }
}

fn priced(key: &str, turns: Vec<ScriptedTurn>) -> StepPlan {
    StepPlan {
        price: Some(cloud()),
        max_output_tokens: Some(4_000),
        ..step(key, Arc::new(FakeLlm::new(turns)))
    }
}

fn priced_plan(steps: Vec<StepPlan>) -> RunPlan {
    RunPlan {
        money: cloud_money(),
        ..plan(steps)
    }
}

/// A one-step plan whose call reports `output` tokens: `output` x 15 micro.
fn writes(output: u64) -> RunPlan {
    priced_plan(vec![priced(
        "work",
        vec![ScriptedTurn::text("A line.").usage(0, output)],
    )])
}

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    let done = run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .expect("the run is journaled");
    assert_eq!(done.status, "succeeded", "{done:?}");
    done
}

fn now(p: &Project, plan: &RunPlan) -> Estimate {
    estimate(plan, &p.store.reader().unwrap()).expect("an estimate")
}

fn spent(p: &Project, run: &str) -> i64 {
    p.store
        .reader()
        .unwrap()
        .ledger_for_run(run)
        .unwrap()
        .iter()
        .map(|l| l.settled_micro_company.unwrap())
        .sum()
}

/// The first estimate: the prompt once with an eighth of the reply budget,
/// to the prompt with half of it (a step with no tools takes one turn).
#[tokio::test]
async fn with_no_history_the_range_comes_from_the_plan() {
    let p = project();
    let e = now(&p, &writes(100));
    assert_eq!(e.based_on_runs, 0);
    assert_eq!(e.currency, "EUR");
    assert_eq!(e.rate_snapshot, "c".repeat(64));
    // The prompt is the same at both ends; only the reply differs.
    assert_eq!(e.high_micro - e.low_micro, (2_000 - 500) * 15);
    let prompt = e.low_micro - 500 * 15;
    assert!(prompt > 0 && prompt < 1_000 * 3, "{e:?}");

    // A longer instruction costs more.
    let mut longer = writes(100);
    longer.steps[0].instruction = Instruction::authored("x".repeat(3_000));
    let l = now(&p, &longer);
    assert!(l.low_micro >= e.low_micro + 900 * 3, "{l:?}");

    // A tool lets the step take more turns: only the top moves by much.
    let mut tools = writes(100);
    tools.steps[0].grants.insert("search".into());
    let t = now(&p, &tools);
    assert!(t.high_micro > 2 * e.high_micro, "{t:?}");
    assert!(t.low_micro < 2 * e.low_micro, "{t:?}");
}

/// Every branch counts, a gate costs nothing, and a later step pays to read
/// what came before.
#[tokio::test]
async fn every_model_step_counts_and_a_gate_does_not() {
    let p = project();
    let one = now(&p, &writes(1));
    let gated = priced_plan(vec![
        priced("work", vec![ScriptedTurn::text("x")]),
        gate("check", never()),
    ]);
    assert_eq!(now(&p, &gated).high_micro, one.high_micro);

    let two = priced_plan(vec![
        priced("work", vec![ScriptedTurn::text("x")]),
        priced("next", vec![ScriptedTurn::text("x")]),
    ]);
    let e = now(&p, &two);
    assert!(
        e.high_micro >= 2 * one.high_micro + 1_900 * 3,
        "{e:?} {one:?}"
    );

    let branch = |seat: &str| StepPlan {
        seat: seat.into(),
        ..priced("work", vec![ScriptedTurn::text("x")])
    };
    let fanned = RunPlan {
        fan_outs: vec![FanOutPlan {
            step: "work".into(),
            branches: vec![branch("a"), branch("b"), branch("c")],
            max_parallel: 3,
            join: None,
        }],
        ..priced_plan(vec![branch("a")])
    };
    let f = now(&p, &fanned);
    assert_eq!(f.seats.len(), 3, "{f:?}");
    assert!(f.high_micro >= 3 * (one.high_micro - 100), "{f:?} {one:?}");
}

#[tokio::test]
async fn a_plan_whose_models_all_run_here_is_free() {
    let p = project();
    let local = plan(vec![step("work", texts(&["x"]))]);
    let e = now(&p, &local);
    assert_eq!((e.low_micro, e.high_micro), (0, 0));
    for _ in 0..3 {
        run(&p, &local).await;
    }
    let e = now(&p, &local);
    assert_eq!((e.low_micro, e.high_micro, e.based_on_runs), (0, 0, 3));
}

/// SM-6: three runs change the basis; from the third on, each run's actual
/// is within 30% of the estimate it stored when it started.
#[tokio::test]
async fn from_the_third_run_the_actual_is_within_thirty_percent() {
    let p = project();
    let mut stored = Vec::new();
    for (i, tokens) in [1_000, 1_150, 900, 1_050, 1_200, 950]
        .into_iter()
        .enumerate()
    {
        let plan = writes(tokens);
        let before = now(&p, &plan);
        assert_eq!(before.based_on_runs, if i < 3 { 0 } else { i as u32 });
        assert!(before.low_micro < before.high_micro, "always a range");
        let done = run(&p, &plan).await;
        let kept = p
            .store
            .reader()
            .unwrap()
            .run_estimate(&done.run_id)
            .unwrap()
            .expect("stored at start");
        assert_eq!(
            (kept.low_micro, kept.high_micro, kept.based_on_runs),
            (before.low_micro, before.high_micro, before.based_on_runs)
        );
        assert_eq!(kept.rate_snapshot, "c".repeat(64));
        stored.push((kept, spent(&p, &done.run_id)));
    }
    for (e, actual) in &stored[3..] {
        assert!(*actual * 10 >= e.low_micro * 7, "{actual} under {e:?}");
        assert!(*actual * 10 <= e.high_micro * 13, "{actual} over {e:?}");
    }
}

/// p50 to p90, nearest rank, of the runs' totals; equal runs widen to 10%
/// each way.
#[tokio::test]
async fn history_gives_the_middle_to_the_ninetieth_percentile() {
    let p = project();
    for _ in 0..3 {
        run(&p, &writes(1_000)).await;
    }
    let e = now(&p, &writes(1));
    assert_eq!((e.low_micro, e.high_micro), (13_500, 16_500));

    for tokens in [2_000, 3_000, 4_000, 4_000, 4_000, 4_000, 5_000] {
        run(&p, &writes(tokens)).await;
    }
    // Ten: 1000 x3, 2000, 3000, 4000 x4, 5000.
    let e = now(&p, &writes(1));
    assert_eq!(e.based_on_runs, 10);
    assert_eq!((e.low_micro, e.high_micro), (45_000, 60_000));
    // Only the last ten count: the three oldest leave.
    for _ in 0..3 {
        run(&p, &writes(4_000)).await;
    }
    let e = now(&p, &writes(1));
    assert_eq!(e.based_on_runs, 10);
    assert_eq!((e.low_micro, e.high_micro), (54_000, 66_000));
}

/// A model change shows at once although no run used the new model.
#[tokio::test]
async fn history_is_priced_at_the_plans_own_prices() {
    let p = project();
    for _ in 0..3 {
        run(&p, &writes(1_000)).await;
    }
    let mut dearer = writes(1);
    dearer.steps[0].price = Some(CallPrice {
        output_micro_usd_per_mtok: 30_000_000,
        ..cloud()
    });
    let e = now(&p, &dearer);
    assert_eq!(
        (e.low_micro, e.high_micro, e.based_on_runs),
        (27_000, 33_000, 3)
    );
    let mut here = writes(1);
    here.steps[0].price = Some(CallPrice::local());
    assert_eq!(now(&p, &here).high_micro, 0);

    // A step no run has made yet adds its own rough range.
    let mut more = writes(1);
    more.steps
        .push(priced("new", vec![ScriptedTurn::text("x")]));
    let e = now(&p, &more);
    assert!(e.low_micro > 13_500 + 500 * 15, "{e:?}");
    assert!(e.high_micro > 16_500 + 2_000 * 15, "{e:?}");
}

/// A queued run is estimated when it starts, from its plan of that moment.
#[tokio::test]
async fn a_queued_run_stores_its_estimate_when_it_starts() {
    let p = project();
    let id = am_store::new_id();
    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::QueueRun {
                run_id: id.clone(),
                workflow: "wf".into(),
                origin: "manual".into(),
            },
        )
        .unwrap();
    let plan = writes(100);
    let expected = now(&p, &plan);
    start_queued(&p.store, &plan, CancellationToken::new())
        .await
        .unwrap()
        .expect("it started");
    let kept = p.store.reader().unwrap().run_estimate(&id).unwrap();
    assert_eq!(kept.unwrap().high_micro, expected.high_micro);
}

/// A run whose estimate cannot be worked out still runs.
#[tokio::test]
async fn an_estimate_that_does_not_fit_stops_no_run() {
    let p = project();
    let mut huge = plan(vec![step("work", texts(&["x"])), gate("wait", never())]);
    // Only the plan's gate has no price; the estimate skips it.
    huge.steps[1].price = None;
    let done = run_plan(&p.store, owner(), "manual", &huge, CancellationToken::new())
        .await
        .unwrap();
    assert!(
        p.store
            .reader()
            .unwrap()
            .run_estimate(&done.run_id)
            .unwrap()
            .is_some()
    );

    // Terms no amount fits: no estimate, in words.
    let mut over = writes(1);
    over.steps[0].price = Some(CallPrice {
        output_micro_usd_per_mtok: i64::MAX,
        ..cloud()
    });
    over.money.rate.company_micro_per_usd = Some(i64::MAX);
    over.workflow = "over".into();
    let words = estimate(&over, &p.store.reader().unwrap()).unwrap_err();
    assert!(!words.is_empty());
    // It is started all the same, with none; how it ends is the ledger's to say.
    let _ = run_plan(&p.store, owner(), "manual", &over, CancellationToken::new()).await;
    let reader = p.store.reader().unwrap();
    let run = reader
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.workflow == "over")
        .expect("started");
    assert_eq!(reader.run_estimate(&run.id).unwrap(), None);
}

fn est(high: i64, seats: &[(&str, i64)]) -> Estimate {
    Estimate {
        low_micro: high / 2,
        high_micro: high,
        currency: "EUR".into(),
        based_on_runs: 0,
        rate_snapshot: "none".into(),
        seats: seats.iter().map(|(s, m)| (s.to_string(), *m)).collect(),
    }
}

fn line(scope: CapScope, key: &str, spent: i64, reserved: i64, cap: i64) -> BudgetLine {
    BudgetLine {
        scope,
        key: key.into(),
        period: "2026-12-28".into(),
        currency: "EUR".into(),
        settled_micro: spent,
        reserved_micro: reserved,
        cap_micro: cap,
        unchecked: 0,
    }
}

/// The warning names the tightest cap the top may pass, and only then.
#[test]
fn the_cap_warning_names_the_tightest_cap_the_top_may_pass() {
    let budgets = Budgets {
        workflows: [(
            "wf".to_string(),
            WorkflowCaps {
                per_run: Some(150),
                ..Default::default()
            },
        )]
        .into(),
        seats: [(
            "a".to_string(),
            SeatCaps {
                per_run: Some(40),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    let warn = |e: &Estimate, lines: &[BudgetLine]| cap_warning(e, "wf", &budgets, lines);
    let run_cap = CapWarning {
        scope: CapScope::Run,
        key: String::new(),
        cap_micro: 150,
        left_micro: 150,
    };

    assert_eq!(warn(&est(150, &[]), &[]), None, "at the cap is not over it");
    assert_eq!(warn(&est(151, &[]), &[]), Some(run_cap.clone()));

    // What is left counts what is spent and what is held.
    let company = line(CapScope::CompanyWeek, "", 300, 100, 500);
    let w = warn(&est(120, &[]), std::slice::from_ref(&company)).unwrap();
    assert_eq!(
        (w.scope, w.cap_micro, w.left_micro),
        (CapScope::CompanyWeek, 500, 100)
    );
    assert_eq!(warn(&est(100, &[]), &[company]), None);

    // Spent past a cap: nothing is left, never less than nothing.
    let gone = line(CapScope::WorkflowWeek, "wf", 90, 0, 80);
    assert_eq!(warn(&est(1, &[]), &[gone]).unwrap().left_micro, 0);

    // Another workflow's cap says nothing; a seat's counts its own part.
    let other = line(CapScope::WorkflowMonth, "other", 90, 0, 80);
    assert_eq!(warn(&est(100, &[]), &[other]), None);
    let w = warn(&est(100, &[("a", 41), ("b", 59)]), &[]).unwrap();
    assert_eq!((w.scope, w.key.as_str()), (CapScope::SeatRun, "a"));
    let week = line(CapScope::SeatWeek, "b", 50, 0, 100);
    assert_eq!(warn(&est(100, &[("a", 40), ("b", 50)]), &[week]), None);

    // No spend passes no cap.
    let gone = line(CapScope::WorkflowWeek, "wf", 90, 0, 80);
    assert_eq!(warn(&est(0, &[]), &[gone]), None);
}
