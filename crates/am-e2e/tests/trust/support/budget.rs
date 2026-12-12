//! Shared rig of epic 4 story 2's RULE-11 trust tests ("Caps reserve against
//! every scope"; AD-8, AD-9, AD-40). Included by path from the
//! `rule_11_budget_*` targets. It stands alone (no `crate::support`): a
//! store on a temporary path driven by writer commands, fake price terms
//! whose reservation is exactly `max_output_tokens` micro-units of EUR, and
//! builders for the caps.
//!
//! The API these tests pin (tester, 2026-12-12; the story plan's Code Map).
//! The implementer builds exactly these names, re-exported from `am_store`:
//!
//! ```text
//! am_store::CapScope { Call, Step, Run, SeatRun, SeatWeek, SeatMonth, WorkflowWeek,
//!     WorkflowMonth, CompanyWeek }   // Debug, Clone, Copy, PartialEq, Eq; as_str(), words()
//! am_store::CallCaps { month: String, call, step, run, scheduled_run, seat_run, seat_week,
//!     seat_month, workflow_week, workflow_month, company_week: Option<i64>,
//!     seat_workflows: Vec<String> }  // Debug, Clone; CallCaps::none(month: String)
//! am_store::BreachKind { Over, Unchecked(String) }
//! am_store::CapBreach { scope, scope_key, period, spend_micro, reservation_micro, cap_micro,
//!     currency, kind, workflows }    // Debug, Clone
//! am_store::StoreError::OverCap(Box<CapBreach>)
//! WriteCommand::ReserveCall { .., caps: CallCaps }
//! WriteCommand::PauseForBudget { step_run_id: String, breach: CapBreach, item: NewInboxItem }
//! WriteCommand::ReserveAssistantCall { call_id, price, rate, counted_input_tokens: u64,
//!     max_output_tokens: u32, week: String, month: String, call_cap: Option<i64>,
//!     company_week: Option<i64> }
//! WriteCommand::SettleAssistantCall { call_id: String, usage: Option<Usage> }
//! am_store::Budgets { company_week: Option<i64>, workflows: BTreeMap<String, WorkflowCaps>,
//!     seats: BTreeMap<String, SeatCaps> }   // Default = no caps; Clone, Debug
//! am_store::WorkflowCaps { per_run, scheduled_per_run, per_week, per_month: Option<i64> }
//! am_store::SeatCaps { per_run, per_week, per_month: Option<i64>, workflows: Vec<String> }
//! Budgets::call_caps(&self, workflow: &str, seat: &str, month: String) -> CallCaps
//! am_store::BudgetLine { scope: CapScope, key, period, currency: String, settled_micro,
//!     reserved_micro, cap_micro: i64 }
//! am_store::BudgetAlert { scope: CapScope, key, period, spend_micro, cap_micro: i64,
//!     currency, created_at: String }
//! am_store::BudgetBreachRow { id, run_id, step_run_id, item_id, scope, scope_key, period,
//!     spend_micro, reservation_micro, cap_micro, currency, created_at }
//! Reader::budget_lines(&self, &Budgets, currency: &str, week: &str, month: &str)
//!     -> Result<Vec<BudgetLine>, StoreError>
//! Reader::budget_alerts(&self) -> Result<Vec<BudgetAlert>, StoreError>
//! Reader::budget_breaches(&self, run_id: &str) -> Result<Vec<BudgetBreachRow>, StoreError>
//! am_store::PAUSED_BUDGET = "paused:budget"
//! am_domain::week::budget_month(at: Timestamp, tz: &TimeZone) -> String   // YYYY-MM
//! am_domain::money::units(micro: i64) -> String
//! audit `budget.alerted`; `trigger.paused` with {"reason":"budget"}
//! ```
//!
//! No network, no real model. Written before the API exists.
#![allow(dead_code)]

use std::path::PathBuf;

use am_domain::money::{CallPrice, Rate};
use am_domain::{Actor, Taint, Usage};
use am_store::{
    AttemptWrites, CallCaps, CallPurpose, Reader, Store, StoreError, WriteCommand, new_id,
};
use rusqlite::{Connection, OpenFlags};

/// The budget week (a Monday) and month every store row here is in.
pub const WEEK: &str = "2026-11-23";
pub const MONTH: &str = "2026-11";
/// An earlier week of the same month, and a week of the next month.
pub const EARLY_WEEK: &str = "2026-11-02";
pub const NEXT_WEEK: &str = "2026-11-30";
pub const NEXT_MONTH: &str = "2026-12";
pub const CURRENCY: &str = "EUR";
/// The pinned config snapshot's hash.
pub const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";

pub fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// Fake terms: input free, output 1.00 USD per million tokens. With
/// [`eur`] (1.00 EUR per USD) a call reserves exactly `max_output_tokens`
/// micro-EUR and settles at its reported output tokens.
pub fn per_token() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 0,
        output_micro_usd_per_mtok: 1_000_000,
        local: false,
    }
}

/// The company currency EUR at 1.00 per USD (fake).
pub fn eur() -> Rate {
    Rate {
        currency: CURRENCY.into(),
        company_micro_per_usd: Some(1_000_000),
        snapshot: "b".repeat(64),
        prices_updated: Some("2026-11-20".into()),
    }
}

/// Another company currency (a row the EUR caps cannot check).
pub fn usd() -> Rate {
    Rate {
        currency: "USD".into(),
        ..eur()
    }
}

/// No cap at any scope, in [`MONTH`].
pub fn no_caps() -> CallCaps {
    CallCaps::none(MONTH.to_string())
}

/// Output-token usage only.
pub fn out(tokens: u64) -> Option<Usage> {
    Some(Usage {
        input_tokens: 0,
        output_tokens: tokens,
    })
}

pub struct Rig {
    pub dir: tempfile::TempDir,
    pub db: PathBuf,
    pub store: Store,
}

pub fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig { dir, db, store }
}

impl Rig {
    pub fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    pub fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    /// A run of `workflow` from `origin` with the steps `steps`: its id.
    pub fn run(&self, workflow: &str, origin: &str, steps: &[&str]) -> String {
        let id = new_id();
        self.exec(WriteCommand::CreateRun {
            run_id: id.clone(),
            workflow: workflow.into(),
            origin: origin.into(),
            steps: steps.iter().map(|s| s.to_string()).collect(),
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap_or_else(|e| panic!("create run of {workflow}: {e}"));
        id
    }

    /// Starts the latest attempt of `key` in `run` as `seat`: its step-run id.
    pub fn begin(&self, run: &str, key: &str, seat: &str) -> String {
        let row = self
            .reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap_or_else(|| panic!("no step {key}"));
        self.exec(WriteCommand::StartAttempt {
            step_run_id: row.id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: seat.into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap_or_else(|e| panic!("start {key}: {e}"));
        row.id
    }

    /// The command reserving the attempt's next call of `max` output
    /// tokens (`max` micro-units at [`per_token`]) in `week` at `rate`.
    pub fn reserve_cmd(
        &self,
        step: &str,
        call: &str,
        max: u32,
        week: &str,
        rate: Rate,
        caps: CallCaps,
    ) -> WriteCommand {
        let seq = self.reader().calls_for_step(step).unwrap().len() as i64 + 1;
        WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.into(),
            call_seq: seq,
            price: per_token(),
            rate,
            counted_input_tokens: 0,
            max_output_tokens: max,
            week: week.into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: seq,
            try_kind: am_store::TryKind::First,
            window: None,
            caps,
        }
    }

    /// Reserves `max` micro-EUR on `step` in `week` under `caps`: the call id.
    pub fn reserve(
        &self,
        step: &str,
        max: u32,
        week: &str,
        caps: CallCaps,
    ) -> Result<String, StoreError> {
        self.reserve_at(step, max, week, eur(), caps)
    }

    pub fn reserve_at(
        &self,
        step: &str,
        max: u32,
        week: &str,
        rate: Rate,
        caps: CallCaps,
    ) -> Result<String, StoreError> {
        let call = new_id();
        self.exec(self.reserve_cmd(step, &call, max, week, rate, caps))?;
        Ok(call)
    }

    /// Settles `call` at `usage` output tokens (`None`: at its reservation).
    pub fn settle(&self, call: &str, usage: Option<u64>) {
        self.exec(WriteCommand::SettleCall {
            call_id: call.into(),
            usage: usage.and_then(out),
            left: None,
            reply: None,
        })
        .unwrap_or_else(|e| panic!("settle {call}: {e}"));
    }

    /// One call of `max` reserved and settled at its reservation on `step`.
    pub fn spend(&self, step: &str, max: u32, week: &str) {
        let call = self.reserve(step, max, week, no_caps()).unwrap();
        self.settle(&call, None);
    }

    /// Finishes the attempt `step` `succeeded`.
    pub fn finish_step(&self, step: &str) {
        self.exec(WriteCommand::FinishStep {
            step_run_id: step.into(),
            status: "succeeded".into(),
            output: Some("done".into()),
        })
        .unwrap_or_else(|e| panic!("finish step {step}: {e}"));
    }

    /// Finishes `run` `succeeded` (its steps finished already).
    pub fn finish_run(&self, run: &str) {
        self.exec(WriteCommand::FinishRun {
            run_id: run.into(),
            status: "succeeded".into(),
        })
        .unwrap_or_else(|e| panic!("finish run {run}: {e}"));
    }

    /// A finished run of `workflow` (manual) whose one step `work`, on
    /// `seat`, spent `micro` settled in `week`.
    pub fn spent_run(&self, workflow: &str, seat: &str, micro: u32, week: &str) -> String {
        let run = self.run(workflow, "manual", &["work"]);
        let step = self.begin(&run, "work", seat);
        self.spend(&step, micro, week);
        self.finish_step(&step);
        self.finish_run(&run);
        run
    }

    /// Rows of a table, read through a raw read-only connection.
    pub fn count(&self, table: &str) -> i64 {
        let conn = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    /// `(model_calls, ledger)` row counts.
    pub fn rows(&self) -> (i64, i64) {
        (self.count("model_calls"), self.count("ledger"))
    }

    /// The audit export without the migrations' entries.
    pub fn audit(&self) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|e| e["action"] != "store.migrated")
            .collect()
    }

    pub fn actions(&self, action: &str) -> Vec<serde_json::Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action)
            .collect()
    }
}

/// The breach a refused reservation carries.
pub fn breach_of(result: Result<String, StoreError>) -> (am_store::CapBreach, String) {
    match result {
        Err(StoreError::OverCap(b)) => {
            let words = StoreError::OverCap(b.clone()).to_string();
            (*b, words)
        }
        Err(other) => panic!("refused, but not over a cap: {other}"),
        Ok(call) => panic!("reserved {call}; a cap should have refused it"),
    }
}
