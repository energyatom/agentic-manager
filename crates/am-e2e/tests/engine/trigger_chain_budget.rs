//! Epic 4 story 15 (ticket verify, "(chain budget)"; AD-9, AD-44; plan
//! matrix row "chain budget 1.5 × one run"): with `max_chain_spend` at
//! 1.5 × one run's spend, a → b → c: the chain scope counts the runs a
//! trigger or a hand-off started (depth 2 and on), so the third run's
//! first reservation is refused, with one Budget ask naming the chain,
//! and the settled chain spend never exceeds the cap.
//!
//! Generic ids; every priced step reserves exactly its `max_output_tokens`
//! micro-EUR and settles at the tokens its FakeLlm reports (the RULE-11
//! rigs, `../trust/support/budget*.rs`). Written before the chain scope
//! exists (tester, 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

#[path = "support/trigger.rs"]
mod trigger;

#[path = "../trust/support/budget.rs"]
mod budget;

#[path = "../trust/support/budget_run.rs"]
mod budget_run;

use am_engine::run::RunPlan;
use am_store::{Budgets, Reader};
use am_testkit::FakeClock;
use budget_run::*;
use schedule::{FakeDriver, MONDAY, runs_of, schedule_loop, shared, tick};
use trigger::*;

/// One call's reservation and settlement (0.1 EUR).
const R: u32 = 100_000;

fn chain_budgets() -> Budgets {
    Budgets {
        // Owner answer (c) to PR 159 (2026-12-13, AD-44): every run of the
        // chain counts, the root included, so two and a half runs' worth
        // lets the root and the second run spend and refuses the third.
        chain: Some(i64::from(R) * 5 / 2),
        ..Budgets::default()
    }
}

/// A one-step plan of `workflow`, priced at [`R`], under the chain cap.
fn priced_plan(workflow: &str) -> RunPlan {
    let mut p = capped_plan(
        vec![priced_step(
            "work",
            "seat-work",
            R,
            paying(&format!("{workflow} done"), u64::from(R)),
        )],
        chain_budgets(),
    );
    p.workflow = workflow.into();
    p
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_third_run_of_a_chain_capped_at_two_and_a_half_runs_is_refused_with_one_budget_ask_naming_the_chain()
 {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db)
        .with(priced_plan("wf-b"))
        .with(priced_plan("wf-c"));
    let config = triggers(
        vec![
            event("wf-b", &completed("wf-a")),
            event("wf-c", &completed("wf-b")),
        ],
        3,
    );
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    let a = run_manual(&s.store, &priced_plan("wf-a")).await;
    for _ in 0..4 {
        tick(&mut l).await;
    }
    driver.settle();

    let reader = Reader::open(&s.db).unwrap();
    let b = runs_of(&s.db, "wf-b");
    let c = runs_of(&s.db, "wf-c");
    assert_eq!((b.len(), c.len()), (1, 1), "{b:#?} {c:#?}");
    assert_eq!(b[0].status, "succeeded", "{b:#?}");
    assert!(
        reader.ledger_for_run(&c[0].id).unwrap().is_empty(),
        "the third run's first reservation is refused"
    );
    let asks: Vec<_> = reader
        .inbox_items(&c[0].id)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::BudgetAsk)
        .collect();
    assert_eq!(asks.len(), 1, "{asks:#?}");
    let words = format!("{} {}", asks[0].title, asks[0].body.words());
    for wf in ["wf-a", "wf-b", "wf-c"] {
        assert!(
            words.contains(wf),
            "the ask names the chain ({wf}): {words}"
        );
    }
    assert!(
        words.to_lowercase().contains("chain"),
        "the ask says it is the chain's cap: {words}"
    );

    // Settled spend of every run of the chain, the root included, never
    // passes the cap.
    let chain = chain_of(&s.db, &a).chain_id;
    let root_spent = settled_of(&reader.ledger_for_run(&a).unwrap());
    assert!(root_spent > 0, "the root spent");
    let mut settled = root_spent;
    for r in [&b[0], &c[0]] {
        assert_eq!(chain_of(&s.db, &r.id).chain_id, chain);
        settled += settled_of(&reader.ledger_for_run(&r.id).unwrap());
    }
    assert!(settled > 0, "the second run spent");
    assert!(
        settled <= chain_budgets().chain.unwrap(),
        "settled chain spend {settled} within the cap"
    );
}

/// Story 12.38 (AD-9 as amended 2026-12-31): a chain over its cap still
/// starts and runs a workflow on a model of this Mac.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_the_chains_cap_a_model_on_this_mac_goes_on() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    // Reserves one run's worth and reports three: the chain is over.
    let mut over = priced_plan("wf-b");
    over.steps = vec![priced_step(
        "work",
        "seat-work",
        R,
        paying("wf-b done", 3 * u64::from(R)),
    )];
    let mut here = priced_plan("wf-c");
    here.steps = vec![support::step("work", support::texts(&["done here"]))];
    let driver = FakeDriver::new(&s.db).with(over).with(here);
    let config = triggers(
        vec![
            event("wf-b", &completed("wf-a")),
            event("wf-c", &completed("wf-b")),
        ],
        3,
    );
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    run_manual(&s.store, &priced_plan("wf-a")).await;
    for _ in 0..4 {
        tick(&mut l).await;
    }
    driver.settle();

    let reader = Reader::open(&s.db).unwrap();
    let c = runs_of(&s.db, "wf-c");
    assert_eq!(c.len(), 1, "{c:#?}");
    assert_eq!(c[0].status, "succeeded", "{c:#?}");
    let ledger = reader.ledger_for_run(&c[0].id).unwrap();
    assert_eq!((ledger.len(), settled_of(&ledger)), (1, 0));
}
