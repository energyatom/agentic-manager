//! Shared rig of epic 4 story 3's RULE-11 trust tests ("Budget asks and
//! schedule resume, by you only"; AD-8, AD-9, AD-15, AD-28). Included by
//! path next to `support/budget.rs` (as `crate::budget`); the engine-level
//! helpers also need `../engine/support/mod.rs` (as `crate::support`) and
//! `support/budget_run.rs` (as `crate::budget_run`), so they sit behind
//! the `engine` half below, which a target includes only with those.
//!
//! The API these tests pin (tester, 2026-12-12; the story plan's Code Map).
//! The implementer builds exactly these names:
//!
//! ```text
//! am_domain::Decision::{LeaveStopped /* "leave_stopped" */, RaiseOnce /* "raise_once" */}
//!     Decision::ALL holds both; Decision::allowed_for(BudgetAsk) == [LeaveStopped, RaiseOnce]
//! am_store::Writer::leave_stopped(&self, by: HumanActor, item_id: &str) -> Result<(), StoreError>
//! am_store::Writer::raise_once(&self, by: HumanActor, item_id: &str, raise_to_micro: i64)
//!     -> Result<(), StoreError>
//!     // refused, nothing written: amount <= cap, amount < spend + reservation of the item's
//!     // breach, scope `call`, BreachKind::Unchecked, a second raise of the item, an item
//!     // not open; accepted: item resolved `raise_once`, one budget_raises row, every step
//!     // linked to the item in budget_breaches still `waiting_human` -> `running`,
//!     // audited `budget.raised` and `inbox.resolved` as the person
//! Writer::resolve_inbox_item(by, item, Decision::RaiseOnce, _) -> refused (no amount, no
//!     confirmation); Decision::LeaveStopped -> the leave handler
//! am_store::BudgetRaiseRow { id, item_id, run_id: String, scope: CapScope, scope_key,
//!     period: String, cap_micro, raised_to_micro: i64, currency, raised_by /* Actor JSON */,
//!     created_at: String }                                  // Debug, Clone, PartialEq
//! am_store::Reader::budget_raises(&self) -> Result<Vec<BudgetRaiseRow>, StoreError>
//! am_store::WriteCommand::StopAtBudgetAgain { step_run_id: String, breach: CapBreach,
//!     item: NewInboxItem /* a Failure */ }                  // System only
//! am_store::WriteCommand::OwnerPauseTrigger { trigger_id: String }   // Human only;
//!     // `active` -> `paused:owner`, audit `trigger.paused` {"reason":"owner"}
//! am_store::WriteCommand::RecordRefusal { method: String, path: String, code: String }
//!     // System(server) only; audit `api.refused` (args: method, path/route, code), nothing else
//! am_store::NOTICE_BUDGET_ALERT = "budget_alert"
//!     // raised by the store in the transaction that records a budget_alerts row
//! migrations 0034_budget_raises.sql (table `budget_raises`), 0035_notice_kinds.sql;
//!     SCHEMA_VERSION == 35 (37 since story 4.30)
//! am_engine::scheduler::pause_trigger(store: &Store, by: Actor, trigger_id: &str)
//!     -> Result<(), ScheduleError>   // Human only; refuses unknown / not active
//! am_engine::scheduler::resume_trigger: refuses `active` and `paused:invalid-config`
//! ```
//!
//! No network, no real model. Written before the API exists.
#![allow(dead_code)]

use am_domain::{HumanActor, InboxKind, Taint};
use am_store::{BudgetRaiseRow, CapBreach, NewInboxItem, Reader, StoreError, WriteCommand, new_id};

use crate::budget::Rig;

/// The person who answers a Budget ask in these tests.
pub fn person() -> HumanActor {
    HumanActor::new("owner", "Owner")
}

/// The Budget ask the engine would raise (no payload, no returns).
pub fn ask_item(step_key: &str) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::BudgetAsk,
        payload: None,
        taint: Taint::Clean,
        title: format!("Step {step_key} stopped at its budget"),
        body: format!("Step `{step_key}` stopped at its budget. Nothing was called."),
        max_returns: None,
    }
}

impl Rig {
    /// Pauses the running attempt `step` of `run` at `breach` with a new
    /// Budget ask, as the engine does: the ask's id (an open ask of the
    /// same run, scope, key and period is shared, as the store decides).
    pub fn pause_at(&self, run: &str, step: &str, breach: CapBreach) -> String {
        self.exec(WriteCommand::PauseForBudget {
            step_run_id: step.into(),
            breach,
            item: ask_item("work"),
            start: None,
        })
        .unwrap_or_else(|e| panic!("pause at the budget: {e}"));
        self.reader()
            .budget_breaches(run)
            .unwrap()
            .into_iter()
            .find(|b| b.step_run_id == step)
            .expect("the breach row")
            .item_id
    }

    pub fn raises(&self) -> Vec<BudgetRaiseRow> {
        self.reader().budget_raises().unwrap()
    }

    pub fn raise(&self, item: &str, to: i64) -> Result<(), StoreError> {
        self.store.writer().raise_once(person(), item, to, Some(to))
    }

    pub fn leave(&self, item: &str) -> Result<(), StoreError> {
        self.store.writer().leave_stopped(person(), item)
    }

    /// The status of the attempt `step` of `run`.
    pub fn status_of_step(&self, run: &str, step: &str) -> String {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .find(|s| s.id == step)
            .expect("the attempt")
            .status
    }

    pub fn item(&self, id: &str) -> am_store::InboxItemRow {
        self.reader().inbox_item(id).unwrap().expect("the item")
    }
}

/// Every raise recorded in the store at `db`.
pub fn raises_at(db: &std::path::Path) -> Vec<BudgetRaiseRow> {
    Reader::open(db).unwrap().budget_raises().unwrap()
}
