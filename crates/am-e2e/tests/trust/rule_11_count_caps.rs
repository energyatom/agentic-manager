//! Trust test, RULE-11 (epic 4 story 31; AD-8, AD-9; DR-324): call and
//! step caps are counts per run, on by default. Local models cost 0, so no
//! money cap stops a run that keeps calling; these two do.
//!
//! - With no cap configured (`Budgets::default()`), a step whose model asks
//!   for a tool on every turn makes exactly the default number of model
//!   calls; the next call is refused before it is made, the step waits
//!   (`waiting_human`) with one Budget ask naming the call cap, and the
//!   breach is recorded with scope `call` and unit `count`.
//! - With no cap configured, a run of more steps than the default step cap
//!   stops before the first step past it makes its call, with a Budget ask
//!   naming the step cap.
//! - A configured value replaces the default, lower or higher.
//! - The workflow's active schedule pauses (`paused:budget`).
//! - A count cap is not raised once: refused, nothing written.
//!
//! The API these tests pin (tester, 2026-12-13; the plan's Code Map):
//!
//! ```text
//! am_domain::run_caps::{DEFAULT_MAX_CALLS_PER_RUN /* 200 */, DEFAULT_MAX_STEPS_PER_RUN /* 100 */}: u32
//! am_store::CapUnit { Money, Count }             // Debug, Clone, Copy, PartialEq, Eq; as_str
//! am_store::CapBreach { .., unit: CapUnit }      // count: spend = count so far, reservation 1
//! am_store::BudgetBreachRow { .., unit: CapUnit }
//! am_store::WorkflowCaps { .., max_calls: i64, max_steps: i64 }   // Default: the defaults
//! am_store::Writer::raise_once(&self, by, item_id, raise_to_micro: i64, retyped: Option<i64>)
//! ```
//!
//! Engine level, FakeLlm only (its last turn repeats, so a one-turn script
//! that asks for a tool asks forever). Written before the code exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "../engine/support/fanout.rs"]
mod fanout;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use am_domain::run_caps::{DEFAULT_MAX_CALLS_PER_RUN, DEFAULT_MAX_STEPS_PER_RUN};
use am_domain::tool_manifest::{ActionClass, NetworkNeed, ToolManifest};
use am_domain::{
    BoxFuture, CancelSignal, HumanActor, InboxKind, LlmProvider, ToolCall, ToolRunner,
    UntrustedData,
};
use am_engine::run::{
    HandOff, Limits, RunOutcome, RunPlan, StepPlan, run_plan, run_plan_with_tools,
};
use am_store::{Budgets, CapScope, CapUnit, PAUSED_BUDGET, Store, WorkflowCaps};
use am_testkit::{FakeLlm, ScriptedTurn};
use budget_run::*;
use support::{journal, owner, project, step, texts};
use tokio_util::sync::CancellationToken;

/// The test-local tool the looping model asks for on every turn.
const LOOP_TOOL: &str = "loop_read";

/// A runner with one read tool that never runs out of uses.
struct Looping;

impl ToolRunner for Looping {
    fn manifests(&self) -> Vec<ToolManifest> {
        vec![ToolManifest {
            id: LOOP_TOOL.to_string(),
            class: ActionClass::Read,
            // Story 4.9, round 2: every turn after the first is tainted by
            // the last result, so the loop is a search of the step's
            // instruction words (a tool declaring no network is checked as
            // a fetch there, and held).
            network: NetworkNeed::SearchProvider,
            max_uses_per_step: 1_000_000,
        }]
    }

    /// It sends nothing, so it honours a tainted place's recorded set.
    fn run_at(
        &self,
        call: ToolCall,
        _at: am_domain::tool_manifest::ToolPlace,
        cancel: Arc<dyn CancelSignal>,
    ) -> BoxFuture<Result<am_domain::tool_manifest::ToolReturn, String>> {
        let running = self.run(call, cancel);
        Box::pin(async move {
            running
                .await
                .map(|data| am_domain::tool_manifest::ToolReturn {
                    data,
                    returned_urls: Vec::new(),
                })
        })
    }

    fn run(
        &self,
        call: ToolCall,
        _cancel: Arc<dyn CancelSignal>,
    ) -> BoxFuture<Result<UntrustedData, String>> {
        Box::pin(async move {
            Ok(UntrustedData::text(
                format!("tool:{}", call.name),
                "the same text again".to_string(),
            ))
        })
    }
}

/// A model that asks for [`LOOP_TOOL`] on every turn, forever.
fn forever() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("").tool_call(LOOP_TOOL, am_testkit::FixtureTool::QUERY_ARGS),
    ]))
}

/// The step `work` on `llm`, granted the tool, with per-attempt limits far
/// out of the way, so only a run cap can stop it.
fn loop_step(llm: Arc<dyn LlmProvider>) -> StepPlan {
    StepPlan {
        grants: BTreeSet::from([LOOP_TOOL.to_string()]),
        limits: Limits {
            iterations: 1_000_000,
            tool_calls: 1_000_000,
            wall_clock: Duration::from_secs(365 * 24 * 3600),
        },
        ..step("work", llm)
    }
}

fn plan_of(steps: Vec<StepPlan>, budgets: Budgets) -> RunPlan {
    RunPlan {
        workflow: WF.into(),
        money: am_engine::run::RunMoney {
            budgets,
            ..support::money()
        },
        ..support::plan(steps)
    }
}

async fn run_looping(store: &Store, plan: &RunPlan) -> RunOutcome {
    run_plan_with_tools(
        store,
        owner(),
        "manual",
        plan,
        CancellationToken::new(),
        Arc::new(Looping),
    )
    .await
    .expect("the run is journaled")
}

fn counts(max_calls: Option<i64>, max_steps: Option<i64>) -> Budgets {
    let d = WorkflowCaps::default();
    workflow_caps(WorkflowCaps {
        max_calls: max_calls.unwrap_or(d.max_calls),
        max_steps: max_steps.unwrap_or(d.max_steps),
        ..d
    })
}

/// `n` one-call steps `s001`.. on one model that always answers.
fn many_steps(n: usize, llm: Arc<FakeLlm>) -> Vec<StepPlan> {
    (1..=n)
        .map(|i| step(&format!("s{i:03}"), llm.clone()))
        .collect()
}

/// The one Budget ask of the journal and the run's one breach row.
fn the_ask(p: &support::Project, run: &str) -> (am_store::InboxItemRow, am_store::BudgetBreachRow) {
    let asks = budget_asks(&journal(&p.db));
    assert_eq!(asks.len(), 1, "one Budget ask: {asks:#?}");
    let breaches = p.store.reader().unwrap().budget_breaches(run).unwrap();
    assert_eq!(breaches.len(), 1, "{breaches:#?}");
    (asks[0].clone(), breaches[0].clone())
}

#[test]
fn the_defaults_are_two_hundred_calls_and_one_hundred_steps() {
    assert_eq!(DEFAULT_MAX_CALLS_PER_RUN, 200);
    assert_eq!(DEFAULT_MAX_STEPS_PER_RUN, 100);
    let d = WorkflowCaps::default();
    assert_eq!(d.max_calls, 200);
    assert_eq!(d.max_steps, 100);
    assert_eq!(d.per_run, None, "no money cap by default");
    assert_eq!(CapUnit::Count.as_str(), "count");
    assert_eq!(CapUnit::Money.as_str(), "money");
}

/// Verify: with no cap configured, a FakeLlm loop that would call forever
/// stops at the default call cap, with a Budget ask naming the scope.
#[tokio::test]
async fn with_no_cap_configured_a_calling_loop_stops_at_the_default_call_cap() {
    let p = project();
    let llm = forever();
    let plan = plan_of(vec![loop_step(llm.clone())], Budgets::default());

    let outcome = run_looping(&p.store, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(
        llm.calls(),
        200,
        "exactly the default number of calls is made"
    );
    let j = journal(&p.db);
    assert_eq!(j.calls.len(), 200, "no call row past the cap");
    assert_eq!(j.ledger.len(), 200, "no ledger row past the cap");
    assert_eq!(j.attempt("work", 1).status, "waiting_human");
    let (ask, breach) = the_ask(&p, &outcome.run_id);
    assert!(
        ask.body.words().contains("call cap"),
        "{}",
        ask.body.words()
    );
    assert!(ask.body.words().contains("200"), "{}", ask.body.words());
    assert!(
        ask.body.words().contains("Nothing was called"),
        "{}",
        ask.body.words()
    );
    assert!(
        ask.body.words().contains("max_calls_per_run"),
        "names the key that raises it: {}",
        ask.body.words()
    );
    assert!(
        !ask.body.words().contains("A cap of 0 refuses paid calls"),
        "a count cap is not money: {}",
        ask.body.words()
    );
    assert_eq!(breach.scope, CapScope::Call.as_str());
    assert_eq!(breach.unit, CapUnit::Count);
    assert_eq!(breach.scope_key, outcome.run_id);
    assert_eq!(breach.period, outcome.run_id);
    assert_eq!(breach.cap_micro, 200);
    assert_eq!(breach.spend_micro, 200);
    assert_eq!(breach.reservation_micro, 1);
    let breached = j.entries("budget.breached");
    assert_eq!(breached.len(), 1, "{breached:#?}");
    assert_eq!(breached[0]["args"]["unit"], "count");
    assert_eq!(breached[0]["args"]["scope"], "call");
}

/// Verify: with no cap configured, a run that keeps starting steps stops at
/// the default step cap, before the first step past it calls its model.
#[tokio::test]
async fn with_no_cap_configured_a_run_stops_at_the_default_step_cap() {
    let p = project();
    let llm = texts(&["done"]);
    let plan = plan_of(many_steps(101, llm.clone()), Budgets::default());

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 100, "the 101st step makes no call");
    let j = journal(&p.db);
    assert_eq!(j.attempt("s100", 1).status, "succeeded");
    assert_eq!(j.attempt("s101", 1).status, "waiting_human");
    assert!(j.calls_of(&j.attempt("s101", 1).id).is_empty());
    let (ask, breach) = the_ask(&p, &outcome.run_id);
    assert!(
        ask.body.words().contains("step cap"),
        "{}",
        ask.body.words()
    );
    assert!(ask.body.words().contains("100"), "{}", ask.body.words());
    assert!(
        ask.body.words().contains("max_steps_per_run"),
        "{}",
        ask.body.words()
    );
    assert_eq!(breach.scope, CapScope::Step.as_str());
    assert_eq!(breach.unit, CapUnit::Count);
    assert_eq!(breach.scope_key, outcome.run_id);
    assert_eq!(breach.cap_micro, 100);
    assert_eq!(breach.spend_micro, 100, "100 attempts started before it");
}

/// Verify: a configured value replaces the default (lower).
#[tokio::test]
async fn a_configured_lower_call_cap_replaces_the_default() {
    let p = project();
    let llm = forever();
    let plan = plan_of(vec![loop_step(llm.clone())], counts(Some(5), None));

    let outcome = run_looping(&p.store, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 5);
    let (_, breach) = the_ask(&p, &outcome.run_id);
    assert_eq!(breach.cap_micro, 5);
    assert_eq!(breach.unit, CapUnit::Count);
}

/// Verify: a configured value replaces the default (higher): the loop goes
/// past 200 and stops at its own cap.
#[tokio::test]
async fn a_configured_higher_call_cap_replaces_the_default() {
    let p = project();
    let llm = forever();
    let plan = plan_of(vec![loop_step(llm.clone())], counts(Some(250), None));

    let outcome = run_looping(&p.store, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 250);
}

/// Verify: a configured step cap replaces the default.
#[tokio::test]
async fn a_configured_step_cap_replaces_the_default() {
    let p = project();
    let llm = texts(&["done"]);
    let plan = plan_of(many_steps(5, llm.clone()), counts(None, Some(3)));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 3);
    let j = journal(&p.db);
    assert_eq!(j.attempt("s004", 1).status, "waiting_human");
    let (_, breach) = the_ask(&p, &outcome.run_id);
    assert_eq!(breach.scope, "step");
    assert_eq!(breach.cap_micro, 3);
}

/// Owner answer to PR 161, question 5 (2026-12-13): every step attempt
/// counts toward the step cap, with or without a model call. A person's
/// gate past the cap does not raise its Review item: it waits on one
/// Budget ask naming the step cap, and nothing is called.
#[tokio::test]
async fn a_gate_past_the_step_cap_waits_on_a_budget_ask_not_a_review() {
    let p = project();
    let llm = texts(&["done"]);
    let gate = StepPlan {
        hand_off: HandOff::Gate { max_returns: 1 },
        ..step("check", llm.clone())
    };
    let plan = plan_of(
        vec![step("draft", llm.clone()), gate],
        counts(None, Some(1)),
    );

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(llm.calls(), 1, "only the first step called its model");
    let j = journal(&p.db);
    assert_eq!(j.attempt("check", 1).status, "waiting_human");
    assert!(
        j.items.iter().all(|i| i.kind != InboxKind::Review),
        "no Review item past the cap: {:#?}",
        j.items
    );
    let (ask, breach) = the_ask(&p, &outcome.run_id);
    assert_eq!(breach.scope, CapScope::Step.as_str());
    assert_eq!(breach.unit, CapUnit::Count);
    assert_eq!(breach.step_run_id, j.attempt("check", 1).id);
    assert_eq!((breach.spend_micro, breach.cap_micro), (1, 1));
    let words = ask.body.words();
    assert!(words.contains("max_steps_per_run"), "{words}");
    assert!(words.contains("before it started"), "{words}");
    assert_eq!(outcome.item.as_deref(), Some(ask.id.as_str()));
}

/// Review round (owner answers to PR 161): a gate held at the step cap
/// begins with the inputs and taint its `PauseStep` would have journaled
/// (AD-10: taint at rest; AD-43: lineage from `step_inputs`), and its ask
/// says the input is untrusted.
#[tokio::test]
async fn a_held_gate_journals_its_inputs_and_keeps_their_taint() {
    let p = project();
    let llm = texts(&["done"]);
    let mut draft = step("draft", llm.clone());
    draft
        .inputs
        .push(UntrustedData::text("test:page", "a page the model read"));
    let gate = StepPlan {
        hand_off: HandOff::Gate { max_returns: 1 },
        ..step("check", llm.clone())
    };
    let plan = plan_of(vec![draft, gate], counts(None, Some(1)));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let j = journal(&p.db);
    let held = j.attempt("check", 1);
    assert!(held.taint.is_tainted(), "tainted at rest: {held:#?}");
    let inputs = j.inputs_of(&held.id);
    assert!(
        inputs
            .iter()
            .any(|i| i.from_step_run.as_deref() == Some(j.attempt("draft", 1).id.as_str())),
        "the edge from the previous attempt is journaled: {inputs:#?}"
    );
    let (ask, _) = the_ask(&p, &outcome.run_id);
    let words = ask.body.words();
    assert!(words.contains("input is untrusted"), "{words}");
    assert!(!words.contains("model call"), "{words}");
}

/// Review round: a fan-in that is a gate keeps the place it took when it
/// began waiting on its branches; it is not counted again when it starts,
/// so under the cap it raises its Review item.
#[tokio::test]
async fn a_fan_in_gate_is_counted_once() {
    let p = project();
    let mut plan = fanout::three(
        [
            fanout::answers("one"),
            fanout::answers("two"),
            fanout::answers("three"),
        ],
        fanout::all(&fanout::SEATS),
        fanout::answers("gathered"),
    );
    plan.steps.last_mut().unwrap().hand_off = HandOff::Gate { max_returns: 1 };
    // first, the fan-in, three branches: five attempts.
    plan.money = am_engine::run::RunMoney {
        budgets: counts(None, Some(5)),
        ..support::money()
    };
    plan.workflow = WF.into();

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let j = journal(&p.db);
    assert!(budget_asks(&j).is_empty(), "{:#?}", j.items);
    assert!(
        j.items.iter().any(|i| i.kind == InboxKind::Review),
        "{:#?}",
        j.items
    );
}

/// The same gate inside the cap raises its Review item as before.
#[tokio::test]
async fn a_gate_inside_the_step_cap_raises_its_review_item() {
    let p = project();
    let llm = texts(&["done"]);
    let gate = StepPlan {
        hand_off: HandOff::Gate { max_returns: 1 },
        ..step("check", llm.clone())
    };
    let plan = plan_of(
        vec![step("draft", llm.clone()), gate],
        counts(None, Some(2)),
    );

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let j = journal(&p.db);
    assert!(budget_asks(&j).is_empty(), "{:#?}", j.items);
    assert!(
        j.items.iter().any(|i| i.kind == InboxKind::Review),
        "{:#?}",
        j.items
    );
}

/// Under its caps a run is not touched by them.
#[tokio::test]
async fn a_run_under_both_caps_finishes() {
    let p = project();
    let llm = texts(&["done"]);
    let plan = plan_of(many_steps(3, llm.clone()), counts(Some(3), Some(3)));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(llm.calls(), 3, "equal to the cap is allowed");
    assert!(budget_asks(&journal(&p.db)).is_empty());
}

/// The workflow's active schedule pauses at a count cap, as at a money cap.
#[tokio::test]
async fn a_count_cap_pauses_the_workflows_active_schedule() {
    let p = project();
    let sched = trigger(&p.store, WF, 0, true);
    let llm = forever();
    let plan = plan_of(vec![loop_step(llm.clone())], counts(Some(2), None));

    let outcome = run_looping(&p.store, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(trigger_states(&p.db)[&sched], PAUSED_BUDGET);
}

/// Conservative (owner question): a count cap is not raised once; the
/// refusal names the key and writes nothing.
#[tokio::test]
async fn a_count_cap_is_not_raised_once() {
    let p = project();
    let llm = forever();
    let plan = plan_of(vec![loop_step(llm.clone())], counts(Some(2), None));
    let outcome = run_looping(&p.store, &plan).await;
    let (ask, _) = the_ask(&p, &outcome.run_id);
    let before = journal(&p.db);

    let refused = p
        .store
        .writer()
        .raise_once(HumanActor::new("owner", "Owner"), &ask.id, 10, Some(10))
        .expect_err("a count cap is not raised once");

    let words = refused.to_string();
    assert!(words.contains("max_calls_per_run"), "{words}");
    assert!(words.contains("nothing was written"), "{words}");
    let after = journal(&p.db);
    assert_eq!(after.actions(), before.actions(), "nothing written");
    assert!(
        p.store
            .reader()
            .unwrap()
            .budget_raises()
            .unwrap()
            .is_empty()
    );
    assert_eq!(after.attempt("work", 1).status, "waiting_human");
    assert_eq!(llm.calls(), 2);
    let item = p
        .store
        .reader()
        .unwrap()
        .inbox_item(&ask.id)
        .unwrap()
        .unwrap();
    assert_eq!(item.status, "open");
}

/// The step cap counts attempts in the order they begin: a fan-in begins
/// when it starts waiting on its branches, before they start, so with a cap
/// of four (first, the fan-in, three branches: five attempts) a branch is
/// stopped, not the fan-in.
#[tokio::test]
async fn a_fan_in_takes_its_place_when_it_begins_waiting_on_its_branches() {
    let p = project();
    let mut plan = fanout::three(
        [
            fanout::answers("one"),
            fanout::answers("two"),
            fanout::answers("three"),
        ],
        fanout::all(&fanout::SEATS),
        fanout::answers("gathered"),
    );
    plan.money = am_engine::run::RunMoney {
        budgets: counts(None, Some(4)),
        ..support::money()
    };
    plan.workflow = WF.into();

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    let j = journal(&p.db);
    let breaches = p
        .store
        .reader()
        .unwrap()
        .budget_breaches(&outcome.run_id)
        .unwrap();
    assert_eq!(breaches.len(), 1, "{breaches:#?}");
    assert_eq!(breaches[0].scope, CapScope::Step.as_str());
    assert_eq!((breaches[0].spend_micro, breaches[0].cap_micro), (4, 4));
    assert_ne!(
        breaches[0].step_run_id,
        fanout::gather_row(&j).id,
        "the fan-in began second, inside the cap"
    );
    assert!(
        j.attempts(fanout::FAN)
            .iter()
            .any(|b| b.id == breaches[0].step_run_id),
        "a branch, the fifth attempt to begin, is stopped: {breaches:#?}"
    );
}

/// A gate held at the step cap begins there: its start is journaled
/// (`step.started`, with its inputs) before it waits on the Budget ask.
#[tokio::test]
async fn a_held_gates_start_is_journaled() {
    let p = project();
    let llm = texts(&["done"]);
    let gate = StepPlan {
        hand_off: HandOff::Gate { max_returns: 1 },
        ..step("check", llm.clone())
    };
    let plan = plan_of(
        vec![step("draft", llm.clone()), gate],
        counts(None, Some(1)),
    );

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let j = journal(&p.db);
    let held = j.attempt("check", 1);
    let started: Vec<_> = j
        .entries("step.started")
        .into_iter()
        .filter(|e| e["target"] == held.id.as_str())
        .collect();
    assert_eq!(started.len(), 1, "{:#?}", j.audit);
    assert_eq!(
        started[0]["args"]["inputs"], 1,
        "its input edge is journaled: {}",
        started[0]
    );
}

/// The ask of an attempt past the step cap counts the attempts begun before
/// it (every attempt counts, with or without a model call), not those
/// started.
#[tokio::test]
async fn a_step_cap_ask_counts_the_attempts_begun_before_it() {
    let p = project();
    let llm = texts(&["done"]);
    let plan = plan_of(many_steps(2, llm.clone()), counts(None, Some(1)));

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .expect("the run is journaled");

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let (ask, _) = the_ask(&p, &outcome.run_id);
    let words = ask.body.words();
    assert!(
        words.contains("this run has 1 step attempts begun before this one"),
        "{words}"
    );
}
