//! Engine-level helpers of epic 4 story 2's RULE-11 trust tests. Included
//! by path next to `../../engine/support/mod.rs` (as `crate::support`) and
//! `support/budget.rs` (as `crate::budget`), whose header pins the API.
//!
//! Every priced step reserves exactly its `max_output_tokens` micro-EUR
//! (input free, output 1.00 USD per million, 1.00 EUR per USD) and settles
//! at the output tokens its FakeLlm reports. Plans run as workflow `wf` at
//! the rig's clock (2026-11-24T10:00Z: week 2026-11-23, month 2026-11).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use am_domain::{Actor, InboxKind, LlmProvider};
use am_engine::run::{RunMoney, RunOutcome, RunPlan, StepPlan, run_plan};
use am_store::{
    Budgets, InboxItemRow, LedgerRow, Reader, SeatCaps, Store, WorkflowCaps, WriteCommand,
};
use am_testkit::{FakeLlm, ScriptedTurn};
use tokio_util::sync::CancellationToken;

use crate::budget::{eur, per_token};
use crate::support::{Journal, owner, plan, step};

pub const WF: &str = "wf";

/// The money of a plan in EUR at 1.00 per USD (fake) with `budgets`.
pub fn money_with(budgets: Budgets) -> RunMoney {
    RunMoney {
        rate: eur(),
        timezone: jiff::tz::TimeZone::UTC,
        week_start: jiff::civil::Weekday::Monday,
        budgets,
    }
}

/// `step` priced so each call reserves `max` micro-EUR.
pub fn priced(step: StepPlan, max: u32) -> StepPlan {
    StepPlan {
        price: Some(per_token()),
        max_output_tokens: Some(max),
        ..step
    }
}

/// The step `key` on `seat`, priced at `max`, played by `provider`.
pub fn priced_step(key: &str, seat: &str, max: u32, provider: Arc<dyn LlmProvider>) -> StepPlan {
    StepPlan {
        seat: seat.into(),
        ..priced(step(key, provider), max)
    }
}

/// A model that answers `text`, reporting `out` output tokens (so it
/// settles at `out` micro-EUR).
pub fn paying(text: &str, out: u64) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::text(text).usage(0, out)]))
}

/// A run of `steps` of [`WF`] with `budgets`.
pub fn capped_plan(steps: Vec<StepPlan>, budgets: Budgets) -> RunPlan {
    RunPlan {
        workflow: WF.into(),
        money: money_with(budgets),
        ..plan(steps)
    }
}

/// [`WF`]'s caps only.
pub fn workflow_caps(caps: WorkflowCaps) -> Budgets {
    Budgets {
        company_week: None,
        workflows: BTreeMap::from([(WF.to_string(), caps)]),
        seats: BTreeMap::new(),
        chain: None,
    }
}

/// No money cap; story 4.31's count caps at their defaults.
pub fn no_workflow_caps() -> WorkflowCaps {
    WorkflowCaps {
        per_run: None,
        scheduled_per_run: None,
        per_week: None,
        per_month: None,
        ..WorkflowCaps::default()
    }
}

pub fn no_seat_caps(workflows: &[&str]) -> SeatCaps {
    SeatCaps {
        per_run: None,
        per_week: None,
        per_month: None,
        workflows: workflows.iter().map(|w| w.to_string()).collect(),
        ..SeatCaps::default()
    }
}

/// The scheduler's actor.
pub fn scheduler() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

/// Runs `plan` from `origin` (`manual` as the owner, any other as the
/// scheduler).
pub async fn run_from(store: &Store, plan: &RunPlan, origin: &str) -> RunOutcome {
    let by = if origin == "manual" {
        owner()
    } else {
        scheduler()
    };
    run_plan(store, by, origin, plan, CancellationToken::new())
        .await
        .expect("the run is journaled")
}

/// The Budget asks of the journal.
pub fn budget_asks(j: &Journal) -> Vec<InboxItemRow> {
    j.items
        .iter()
        .filter(|i| i.kind == InboxKind::BudgetAsk)
        .cloned()
        .collect()
}

/// Spend of `rows` (settled amount when settled, else the reservation).
pub fn spend_of<'a>(rows: impl IntoIterator<Item = &'a LedgerRow>) -> i64 {
    rows.into_iter()
        .map(|l| {
            if l.state == "settled" {
                l.settled_micro_company.expect("a company amount")
            } else {
                l.reserved_micro_company.expect("a company amount")
            }
        })
        .sum()
}

/// Settled company amounts of `rows`.
pub fn settled_of<'a>(rows: impl IntoIterator<Item = &'a LedgerRow>) -> i64 {
    rows.into_iter()
        .filter_map(|l| l.settled_micro_company)
        .sum()
}

// ------------------------------------------------------------ triggers

/// A schedule of `workflow` at `index`, synced by the app (`paused:owner`)
/// and, when `active`, resumed by the owner: its id.
pub fn trigger(store: &Store, workflow: &str, index: u32, active: bool) -> String {
    let id = am_store::new_id();
    store
        .writer()
        .exec(
            scheduler(),
            WriteCommand::SyncTrigger {
                trigger_id: id.clone(),
                workflow: workflow.into(),
                index,
                cron: "0 8 * * 2".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some("2026-12-01T08:00:00Z".into()),
            },
        )
        .unwrap();
    if active {
        store
            .writer()
            .exec(
                owner(),
                WriteCommand::ResumeTrigger {
                    trigger_id: id.clone(),
                    next_fire: "2026-12-01T08:00:00Z".into(),
                },
            )
            .unwrap();
    }
    id
}

/// The state of every schedule, by id.
pub fn trigger_states(db: &Path) -> BTreeMap<String, String> {
    Reader::open(db)
        .unwrap()
        .schedules()
        .unwrap()
        .into_iter()
        .map(|s| (s.id, s.state))
        .collect()
}
