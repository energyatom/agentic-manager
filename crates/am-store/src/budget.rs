//! Caps reserve against every scope (epic 4 story 2; AD-8, AD-9, AD-40;
//! RULE-11; migration 0033).
//!
//! One check, two callers: the writer's refusal of a reservation and the
//! meters read the same sums ([`sums`]), so they cannot disagree (AD-9
//! "meters and caps from the same numbers").
//!
//! - Spend in a scope is the sum, over its ledger rows, of the settled
//!   company amount when the row settled, else its reservation. A
//!   reservation breaches a cap when spend + reservation > cap (equal is
//!   allowed).
//! - Fail closed: a capped scope holding a row in another currency or with
//!   no company amount cannot be checked, and the call is refused as a
//!   breach ([`BreachKind::Unchecked`]).
//! - The seat, the workflow and the origin come from the journal (the
//!   attempt's `seat`, the run's `workflow` and `origin`), never from the
//!   caller; the caller hands in only the caps.
//! - A ledger row from before 0033 has no month: it counts toward every
//!   month its week overlaps (the safe side).
//! - The 80% alert is one record per (scope, key, period) and cap, never
//!   repeated; a second needs a cap above every one alerted before (DR-328).

use std::collections::BTreeMap;

use am_domain::money::{Money, Rate, units};
use am_domain::{Actor, InboxKind, StepStatus};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::json;

use crate::{Entry, NewInboxItem, Reader, StoreError, create_item_with, flag, new_id};
use am_domain::{Decision, UntrustedData};

/// The state of a trigger a cap paused (story 4.2; resumed only by a
/// person, story 4.3).
pub const PAUSED_BUDGET: &str = "paused:budget";

/// A scope a cap applies to, from the narrowest to the widest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CapScope {
    Call,
    Step,
    Run,
    SeatRun,
    SeatWeek,
    SeatMonth,
    WorkflowWeek,
    WorkflowMonth,
    CompanyWeek,
    /// Story 4.15 (AD-9, AD-44): the runs a trigger or a hand-off started
    /// in one chain (every run, the root included), keyed by the chain id.
    Chain,
}

impl CapScope {
    /// Every scope, in the order the writer checks them.
    pub const ALL: [CapScope; 10] = [
        CapScope::Call,
        CapScope::Step,
        CapScope::Run,
        CapScope::SeatRun,
        CapScope::SeatWeek,
        CapScope::SeatMonth,
        CapScope::WorkflowWeek,
        CapScope::WorkflowMonth,
        CapScope::CompanyWeek,
        CapScope::Chain,
    ];

    /// The id the store and the API use.
    pub fn as_str(self) -> &'static str {
        match self {
            CapScope::Call => "call",
            CapScope::Step => "step",
            CapScope::Run => "run",
            CapScope::SeatRun => "seat_run",
            CapScope::SeatWeek => "seat_week",
            CapScope::SeatMonth => "seat_month",
            CapScope::WorkflowWeek => "workflow_week",
            CapScope::WorkflowMonth => "workflow_month",
            CapScope::CompanyWeek => "company_week",
            CapScope::Chain => "chain",
        }
    }

    /// The words people read.
    pub fn words(self) -> &'static str {
        match self {
            CapScope::Call => "call",
            CapScope::Step => "step",
            CapScope::Run => "run",
            CapScope::SeatRun => "seat per run",
            CapScope::SeatWeek => "seat week",
            CapScope::SeatMonth => "seat month",
            CapScope::WorkflowWeek => "workflow week",
            CapScope::WorkflowMonth => "workflow month",
            CapScope::CompanyWeek => "company week",
            CapScope::Chain => "chain",
        }
    }

    pub fn parse(word: &str) -> Option<CapScope> {
        CapScope::ALL.into_iter().find(|s| s.as_str() == word)
    }
}

/// Story 4.31: how a breach's numbers read. `Money`: micro-units of its
/// currency. `Count`: the call and step caps of a run (its count so far,
/// 1 for the call or attempt refused, and the cap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CapUnit {
    Money,
    Count,
}

impl CapUnit {
    /// The id the store keeps (`budget_breaches.unit`, migration 0040).
    pub fn as_str(self) -> &'static str {
        match self {
            CapUnit::Money => "money",
            CapUnit::Count => "count",
        }
    }

    fn parse(word: &str) -> Option<CapUnit> {
        match word {
            "money" => Some(CapUnit::Money),
            "count" => Some(CapUnit::Count),
            _ => None,
        }
    }
}

/// The config key of a count cap, by its scope (story 4.31).
fn count_key(scope: CapScope) -> &'static str {
    if scope == CapScope::Step {
        "max_steps_per_run"
    } else {
        "max_calls_per_run"
    }
}

/// The caps one call reserves under, in company-currency micro-units (a
/// `None` is no cap at that scope), and the budget month it is reserved in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallCaps {
    /// The company-local budget month (`YYYY-MM`) the call is reserved in.
    pub month: String,
    pub call: Option<i64>,
    pub step: Option<i64>,
    /// A manual run's cap.
    pub run: Option<i64>,
    /// Any other run's cap (the lower of this and `run` applies).
    pub scheduled_run: Option<i64>,
    pub seat_run: Option<i64>,
    /// Story 5.9: the seat's cap in a run no person started (the lower of
    /// this and `seat_run` applies).
    pub seat_scheduled_run: Option<i64>,
    pub seat_week: Option<i64>,
    pub seat_month: Option<i64>,
    pub workflow_week: Option<i64>,
    pub workflow_month: Option<i64>,
    pub company_week: Option<i64>,
    /// Story 4.15 (AD-9): the chain cap (`max_chain_spend`), reserved
    /// against by every run of a chain, the root included.
    pub chain: Option<i64>,
    /// The workflows that use the call's seat, and its Sources that cost
    /// money (`source:<id>`): their schedules pause on a seat breach.
    pub seat_workflows: Vec<String>,
    /// Story 4.31 (DR-324): model calls the run may make, a count (`None`
    /// only in [`CallCaps::none`]: a run's money always has one).
    pub max_calls: Option<i64>,
    /// Story 4.31: step attempts the run may start, a count.
    pub max_steps: Option<i64>,
    /// Story 12.38 (AD-9): whether the engine knows that this call's model
    /// runs on this Mac. Only such a call, at a cost of 0, goes on above a
    /// cap; false unless the engine sets it.
    pub on_this_mac: bool,
}

impl CallCaps {
    /// No cap at any scope.
    pub fn none(month: String) -> CallCaps {
        CallCaps {
            month,
            call: None,
            step: None,
            run: None,
            scheduled_run: None,
            seat_run: None,
            seat_scheduled_run: None,
            seat_week: None,
            seat_month: None,
            workflow_week: None,
            workflow_month: None,
            company_week: None,
            chain: None,
            seat_workflows: Vec::new(),
            max_calls: None,
            max_steps: None,
            on_this_mac: false,
        }
    }
}

/// Why a reservation was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreachKind {
    /// Spend + reservation would pass the cap.
    Over,
    /// The scope holds a row the cap cannot be checked against (another
    /// currency, or no company amount): refused as a breach.
    Unchecked(String),
}

/// A refused reservation: the scope, its key and period, the numbers and
/// the workflows whose schedules pause (empty for the company week: all).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapBreach {
    pub scope: CapScope,
    pub scope_key: String,
    pub period: String,
    pub spend_micro: i64,
    pub reservation_micro: i64,
    pub cap_micro: i64,
    pub currency: String,
    pub kind: BreachKind,
    pub workflows: Vec<String>,
    /// Story 4.31: how the numbers read (a count cap: the count so far, 1,
    /// the cap).
    pub unit: CapUnit,
}

impl CapBreach {
    /// The scope with its key, as people read it: `run cap of run <id>`.
    pub fn cap_words(&self) -> String {
        let mut words = format!("{} cap", self.scope.words());
        if !self.scope_key.is_empty() {
            words.push_str(&format!(" of `{}`", self.scope_key));
        }
        if !self.period.is_empty() && self.period != self.scope_key {
            words.push_str(&format!(" for {}", self.period));
        }
        words
    }

    /// [`crate::StoreError::OverCap`]'s words.
    pub fn words(&self) -> String {
        let cur = &self.currency;
        if self.unit == CapUnit::Count {
            return format!(
                "refused: {} would pass the {}: {} {} already and the cap is {}; nothing was written",
                if self.scope == CapScope::Step {
                    "this step attempt's call"
                } else {
                    "this model call"
                },
                self.cap_words(),
                self.spend_micro,
                count_noun(self.scope),
                self.cap_micro
            );
        }
        match &self.kind {
            BreachKind::Over => format!(
                "refused: this call's reservation of {cur} {} would pass the {}: {cur} {} is already settled or reserved there and the cap is {cur} {}; nothing was written",
                units(self.reservation_micro),
                self.cap_words(),
                units(self.spend_micro),
                units(self.cap_micro)
            ),
            BreachKind::Unchecked(why) => format!(
                "refused: the {} of {cur} {} cannot be checked: {why}; the call is refused as a breach would be; nothing was written",
                self.cap_words(),
                units(self.cap_micro)
            ),
        }
    }
}

/// A workflow's caps: money in company-currency micro-units, and story
/// 4.31's two counts per run. The default: no money cap, the count
/// defaults ([`am_domain::run_caps`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowCaps {
    pub per_run: Option<i64>,
    pub scheduled_per_run: Option<i64>,
    pub per_week: Option<i64>,
    pub per_month: Option<i64>,
    /// Model calls one run may make.
    pub max_calls: i64,
    /// Step attempts one run may start.
    pub max_steps: i64,
}

impl Default for WorkflowCaps {
    fn default() -> Self {
        WorkflowCaps {
            per_run: None,
            scheduled_per_run: None,
            per_week: None,
            per_month: None,
            max_calls: i64::from(am_domain::run_caps::DEFAULT_MAX_CALLS_PER_RUN),
            max_steps: i64::from(am_domain::run_caps::DEFAULT_MAX_STEPS_PER_RUN),
        }
    }
}

/// A seat's caps, and the workflows and paid Sources that use the seat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeatCaps {
    pub per_run: Option<i64>,
    pub per_week: Option<i64>,
    pub per_month: Option<i64>,
    pub workflows: Vec<String>,
    /// Story 5.9: the cap of a run no person started.
    pub scheduled_per_run: Option<i64>,
    /// Story 5.9: reaching one of these caps ends the step with a Failure
    /// item, where the default is a Budget ask.
    pub stop_on_breach: bool,
}

/// Every configured cap of a project (the default: none).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Budgets {
    pub company_week: Option<i64>,
    pub workflows: BTreeMap<String, WorkflowCaps>,
    pub seats: BTreeMap<String, SeatCaps>,
    /// Story 4.15 (AD-9, AD-44): `max_chain_spend`, the cap of one chain's
    /// runs started by a trigger or a hand-off.
    pub chain: Option<i64>,
}

impl Budgets {
    /// The caps a call of `seat` in a run of `workflow` reserves under, in
    /// `month`. The money call and step caps have no config key: `None`.
    /// Story 4.31: a workflow the map does not name has the count defaults.
    pub fn call_caps(&self, workflow: &str, seat: &str, month: String) -> CallCaps {
        let wf = self.workflows.get(workflow).cloned().unwrap_or_default();
        let st = self.seats.get(seat).cloned().unwrap_or_default();
        CallCaps {
            month,
            call: None,
            step: None,
            run: wf.per_run,
            scheduled_run: wf.scheduled_per_run,
            seat_run: st.per_run,
            seat_scheduled_run: st.scheduled_per_run,
            seat_week: st.per_week,
            seat_month: st.per_month,
            workflow_week: wf.per_week,
            workflow_month: wf.per_month,
            company_week: self.company_week,
            chain: self.chain,
            seat_workflows: st.workflows,
            max_calls: Some(wf.max_calls),
            max_steps: Some(wf.max_steps),
            on_this_mac: false,
        }
    }
}

/// One cap's meter: settled and reserved spend against the cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetLine {
    pub scope: CapScope,
    pub key: String,
    pub period: String,
    pub currency: String,
    pub settled_micro: i64,
    pub reserved_micro: i64,
    pub cap_micro: i64,
    /// Ledger rows in the scope in another currency or with no company
    /// amount: when non-zero the writer refuses every reservation there
    /// (`BreachKind::Unchecked`), whatever the sums show.
    pub unchecked: i64,
}

/// Story 5.6: the company's spend in one budget week, in the company
/// currency and in USD; `unchecked` as in [`BudgetLine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyWeek {
    pub settled_micro: i64,
    pub reserved_micro: i64,
    pub settled_micro_usd: i64,
    pub reserved_micro_usd: i64,
    pub unchecked: i64,
}

/// Story 5.6: an open Budget ask of the company's weekly cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyAsk {
    pub item_id: String,
    pub title: String,
    pub body: String,
}

/// One 80% alert as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetAlert {
    pub scope: CapScope,
    pub key: String,
    pub period: String,
    pub spend_micro: i64,
    pub cap_micro: i64,
    pub currency: String,
    pub created_at: String,
}

/// Owner answer Q3 on PR 145 (2026-12-12): how far a Raise once of the
/// breach's cap reaches, in plain words, for every place a person is asked
/// (the API's confirm step, `agentic gate`). A week or month cap is lifted
/// for all runs of its seat or workflow (or the whole company) until the
/// period's last day, named; a run, seat-per-run or step cap for that run
/// only. A period that cannot be read names no date.
pub fn raise_once_reach(b: &BudgetBreachRow) -> String {
    let Some(scope) = CapScope::parse(&b.scope) else {
        return format!("The breach has the unknown scope `{}`.", b.scope);
    };
    // Story 4.31 (conservative; owner question): a count cap is raised in
    // the workflow's file, for the runs started after the change.
    if b.unit == CapUnit::Count {
        return format!(
            "A {} count cap cannot be raised once: raise `caps.{}` in the workflow's file (it applies to runs started after the change), or leave the run stopped.",
            scope.words(),
            count_key(scope)
        );
    }
    let own = b
        .load_source
        .as_deref()
        .and_then(|source| load_cap_words(scope, &b.scope_key, source));
    if let Some(words) = own {
        return format!("Raise once is not offered: {words}.");
    }
    let whom = match scope {
        CapScope::Call => return "A call cap cannot be raised once.".to_string(),
        CapScope::Run | CapScope::SeatRun | CapScope::Step => {
            return format!(
                "Raise once lifts the {} cap for this run only.",
                scope.words()
            );
        }
        CapScope::SeatWeek | CapScope::SeatMonth => {
            format!("all runs of the seat `{}`", b.scope_key)
        }
        CapScope::WorkflowWeek | CapScope::WorkflowMonth => {
            format!("all runs of the workflow `{}`", b.scope_key)
        }
        CapScope::CompanyWeek => "all runs in the company".to_string(),
        CapScope::Chain => {
            return "A chain cap cannot be raised once: raise `max_chain_spend` in company.yaml, or leave the run stopped.".to_string();
        }
    };
    let last = match scope {
        CapScope::SeatMonth | CapScope::WorkflowMonth => {
            month_span(&b.period).ok().map(|(_, last)| last)
        }
        _ => b
            .period
            .parse::<jiff::civil::Date>()
            .ok()
            .and_then(|start| start.checked_add(jiff::Span::new().days(6)).ok())
            .map(|d| d.to_string()),
    };
    let mut reach = match last {
        Some(last) => format!(
            "Raise once lifts the {} cap for {whom} until the end of {last} (company time), not for this run alone.",
            scope.words()
        ),
        None => format!(
            "Raise once lifts the {} cap for {whom} until its period `{}` ends, not for this run alone.",
            scope.words(),
            b.period
        ),
    };
    if let Some(source) = &b.load_source {
        reach.push_str(&format!(
            " The load has ended, so the raise starts nothing: load the Source `{source}` again, and resume its schedule if it has one."
        ));
    }
    reach
}

/// One `budget_breaches` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetBreachRow {
    pub id: String,
    pub run_id: String,
    pub step_run_id: String,
    pub item_id: String,
    pub scope: String,
    pub scope_key: String,
    pub period: String,
    pub spend_micro: i64,
    pub reservation_micro: i64,
    pub cap_micro: i64,
    pub currency: String,
    pub created_at: String,
    /// Story 4.31 (0040): how the numbers read.
    pub unit: CapUnit,
    /// Story 12.25: the Source whose load it ended; `None` for a step.
    pub load_source: Option<String>,
}

/// Why a load's own cap is not raised once: the load has ended, so nothing
/// would be lifted. `None` for the caps that outlive it.
fn load_cap_words(scope: CapScope, key: &str, source: &str) -> Option<String> {
    let place = match scope {
        CapScope::Run => format!("`limits.max_spend_per_load` in sources/{source}.yaml"),
        CapScope::SeatRun => format!("the seat's cap for one run in seats/{key}.md"),
        _ => return None,
    };
    Some(format!(
        "the {} cap was that of one load, which has ended, so it cannot be raised once: raise {place} for the loads after it, or leave it stopped",
        scope.words()
    ))
}

/// The ledger rows (and, for the company week, the Assistant's) one scope
/// counts.
enum Filter<'a> {
    Step {
        run: &'a str,
        key: &'a str,
        branch: &'a str,
    },
    Run(&'a str),
    SeatRun {
        seat: &'a str,
        run: &'a str,
    },
    SeatWeek {
        seat: &'a str,
        week: &'a str,
    },
    SeatMonth {
        seat: &'a str,
        month: &'a str,
    },
    WorkflowWeek {
        workflow: &'a str,
        week: &'a str,
    },
    WorkflowMonth {
        workflow: &'a str,
        month: &'a str,
    },
    CompanyWeek(&'a str),
    /// Story 4.15: the ledger rows of every run of the chain.
    Chain(&'a str),
}

/// What one scope holds: checkable settled and reserved amounts, and the
/// rows that cannot be checked in the currency.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    settled: i64,
    reserved: i64,
    unchecked: i64,
}

impl Sums {
    fn spend(&self) -> Result<i64, StoreError> {
        self.settled
            .checked_add(self.reserved)
            .ok_or_else(|| StoreError::Invalid("a scope's spend does not fit".into()))
    }
}

/// `YYYY-MM`'s span as `(lo, hi)` week keys: a week starting within six
/// days before its first day, or inside it, overlaps it.
fn month_span(month: &str) -> Result<(String, String), StoreError> {
    let bad = || {
        StoreError::Invalid(format!(
            "refused: `{month}` is not a budget month (YYYY-MM); nothing was written"
        ))
    };
    let (y, m) = month.split_once('-').ok_or_else(bad)?;
    if y.len() != 4 || m.len() != 2 {
        return Err(bad());
    }
    let y: i16 = y.parse().map_err(|_| bad())?;
    let m: i8 = m.parse().map_err(|_| bad())?;
    let first = jiff::civil::Date::new(y, m, 1).map_err(|_| bad())?;
    let lo = first
        .checked_sub(jiff::Span::new().days(6))
        .map_err(|_| bad())?;
    let hi = first.last_of_month();
    Ok((lo.to_string(), hi.to_string()))
}

/// A real `YYYY-MM` month.
pub(crate) fn is_month(text: &str) -> bool {
    month_span(text).is_ok()
}

const LEDGER_FROM: &str = "FROM ledger l
     LEFT JOIN model_calls c ON c.id = l.model_call_id
     LEFT JOIN step_runs s ON s.id = c.step_run_id
     LEFT JOIN runs r ON r.id = l.run_id";

/// The sums of one scope in `currency`: one SQL for the writer's check and
/// the meters.
fn sums(conn: &Connection, filter: &Filter, currency: &str) -> Result<Sums, StoreError> {
    let mut args: Vec<Sql> = vec![Sql::Text(currency.to_string())];
    let mut arg = |v: &str| -> String {
        args.push(Sql::Text(v.to_string()));
        format!("?{}", args.len())
    };
    let month_where = |m: &str,
                       arg: &mut dyn FnMut(&str) -> String|
     -> Result<String, StoreError> {
        let (lo, hi) = month_span(m)?;
        Ok(format!(
            "(l.month = {} OR (l.month IS NULL AND l.week IS NOT NULL AND l.week >= {} AND l.week <= {}))",
            arg(m),
            arg(&lo),
            arg(&hi)
        ))
    };
    let filter_sql = match filter {
        Filter::Step { run, key, branch } => format!(
            "l.run_id = {} AND s.step_key = {} AND COALESCE(s.branch_key, '') = {}",
            arg(run),
            arg(key),
            arg(branch)
        ),
        Filter::Run(run) => format!("l.run_id = {}", arg(run)),
        Filter::SeatRun { seat, run } => {
            format!("l.run_id = {} AND s.seat = {}", arg(run), arg(seat))
        }
        Filter::SeatWeek { seat, week } => {
            format!("s.seat = {} AND l.week = {}", arg(seat), arg(week))
        }
        Filter::SeatMonth { seat, month } => {
            let s = format!("s.seat = {} AND ", arg(seat));
            s + &month_where(month, &mut arg)?
        }
        Filter::WorkflowWeek { workflow, week } => {
            format!("r.workflow = {} AND l.week = {}", arg(workflow), arg(week))
        }
        Filter::WorkflowMonth { workflow, month } => {
            let s = format!("r.workflow = {} AND ", arg(workflow));
            s + &month_where(month, &mut arg)?
        }
        Filter::CompanyWeek(week) => format!("l.week = {}", arg(week)),
        Filter::Chain(chain) => format!(
            "l.run_id IN (SELECT run_id FROM trigger_chains WHERE chain_id = {})",
            arg(chain)
        ),
    };
    let amount = "CASE WHEN l.state = 'settled' THEN l.settled_micro_company ELSE l.reserved_micro_company END";
    let sql = format!(
        "SELECT
            COALESCE(SUM(CASE WHEN l.currency = ?1 AND l.state = 'settled' AND l.settled_micro_company IS NOT NULL THEN l.settled_micro_company ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN l.currency = ?1 AND l.state <> 'settled' AND l.reserved_micro_company IS NOT NULL THEN l.reserved_micro_company ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN l.currency IS NOT ?1 OR ({amount}) IS NULL THEN 1 ELSE 0 END), 0)
         {LEDGER_FROM} WHERE {filter_sql}"
    );
    let mut out: Sums = conn.query_row(&sql, params_from_iter(args.iter()), |r| {
        Ok(Sums {
            settled: r.get(0)?,
            reserved: r.get(1)?,
            unchecked: r.get(2)?,
        })
    })?;
    let add = |x: i64, y: i64| {
        x.checked_add(y)
            .ok_or_else(|| StoreError::Invalid("a scope's spend does not fit".into()))
    };
    let services = service_sums(conn, filter, currency)?;
    out = Sums {
        settled: add(out.settled, services.settled)?,
        reserved: add(out.reserved, services.reserved)?,
        unchecked: add(out.unchecked, services.unchecked)?,
    };
    if let Filter::CompanyWeek(week) = filter {
        // The Assistant's spend (story 4.2) and a probe's (story 4.18d)
        // have no run, and count toward the company week.
        for table in ["assistant_spend", "probe_spend"] {
            let a: Sums = conn.query_row(
                &format!(
                    "SELECT
                    COALESCE(SUM(CASE WHEN currency = ?1 AND state = 'settled' THEN settled_micro_company ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN currency = ?1 AND state <> 'settled' THEN reserved_micro_company ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN currency IS NOT ?1 THEN 1 ELSE 0 END), 0)
                 FROM {table} WHERE week = ?2"
                ),
                params![currency, week],
                |r| {
                    Ok(Sums {
                        settled: r.get(0)?,
                        reserved: r.get(1)?,
                        unchecked: r.get(2)?,
                    })
                },
            )?;
            out = Sums {
                settled: add(out.settled, a.settled)?,
                reserved: add(out.reserved, a.reserved)?,
                unchecked: add(out.unchecked, a.unchecked)?,
            };
        }
    }
    Ok(out)
}

/// Story 12.25: what paid services hold of one scope: settled with what
/// they reported above their reservations, and reserved.
fn service_sums(conn: &Connection, filter: &Filter, currency: &str) -> Result<Sums, StoreError> {
    let (wher, args): (&str, Vec<&str>) = match filter {
        Filter::Step { run, key, branch } => (
            "p.run_id = ?2 AND EXISTS (SELECT 1 FROM step_runs s WHERE s.id = p.step_run_id
                 AND s.step_key = ?3 AND COALESCE(s.branch_key, '') = ?4)",
            vec![run, key, branch],
        ),
        Filter::Run(run) => ("p.run_id = ?2", vec![run]),
        Filter::SeatRun { seat, run } => ("p.run_id = ?2 AND p.seat = ?3", vec![run, seat]),
        Filter::SeatWeek { seat, week } => ("p.seat = ?2 AND p.week = ?3", vec![seat, week]),
        Filter::SeatMonth { seat, month } => ("p.seat = ?2 AND p.month = ?3", vec![seat, month]),
        Filter::WorkflowWeek { workflow, week } => {
            ("p.workflow = ?2 AND p.week = ?3", vec![workflow, week])
        }
        Filter::WorkflowMonth { workflow, month } => {
            ("p.workflow = ?2 AND p.month = ?3", vec![workflow, month])
        }
        Filter::CompanyWeek(week) => ("p.week = ?2", vec![week]),
        Filter::Chain(chain) => (
            "p.run_id IN (SELECT run_id FROM trigger_chains WHERE chain_id = ?2)",
            vec![chain],
        ),
    };
    let sql = format!(
        "SELECT
            COALESCE(SUM(CASE WHEN p.currency = ?1 AND p.state = 'settled' THEN p.settled_micro_company + p.excess_micro_company ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN p.currency = ?1 AND p.state <> 'settled' THEN p.reserved_micro_company ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN p.currency IS NOT ?1 THEN 1 ELSE 0 END), 0)
         FROM service_spend p WHERE {wher}"
    );
    let args = std::iter::once(currency).chain(args);
    Ok(conn.query_row(&sql, params_from_iter(args), |r| {
        Ok(Sums {
            settled: r.get(0)?,
            reserved: r.get(1)?,
            unchecked: r.get(2)?,
        })
    })?)
}

/// One scope a call is checked against.
struct Scope<'a> {
    scope: CapScope,
    key: String,
    period: String,
    cap: i64,
    filter: Option<Filter<'a>>,
}

/// A capped scope a reservation passed: what an 80% alert records.
pub(crate) struct Passed {
    scope: CapScope,
    key: String,
    period: String,
    spend: i64,
    cap: i64,
}

/// The journal's facts about a reserving attempt.
struct Attempt {
    run_id: String,
    step_key: String,
    branch: String,
    seat: Option<String>,
    workflow: String,
    origin: String,
}

fn attempt(tx: &Transaction, step_run_id: &str) -> Result<Attempt, StoreError> {
    Ok(tx.query_row(
        "SELECT s.run_id, s.step_key, COALESCE(s.branch_key, ''), s.seat, r.workflow, r.origin
         FROM step_runs s JOIN runs r ON r.id = s.run_id WHERE s.id = ?1",
        params![step_run_id],
        |r| {
            Ok(Attempt {
                run_id: r.get(0)?,
                step_key: r.get(1)?,
                branch: r.get(2)?,
                seat: r.get(3)?,
                workflow: r.get(4)?,
                origin: r.get(5)?,
            })
        },
    )?)
}

/// A manual run's cap is `per_run`; any other origin's the lower of the
/// two that are set.
fn run_cap(origin: &str, run: Option<i64>, scheduled: Option<i64>) -> Option<i64> {
    if origin == "manual" {
        run
    } else {
        match (run, scheduled) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// What a count cap counts, as people read it.
fn count_noun(scope: CapScope) -> &'static str {
    if scope == CapScope::Step {
        "step attempts begun before it in this run"
    } else {
        "model calls made in this run"
    }
}

/// Story 4.31 (AD-9, RULE-11; DR-324): the run's two count caps, checked
/// in `ReserveCall`'s transaction before the money scopes and before any
/// row. The call cap counts the run's `model_calls` (every try, repair and
/// review call, branches included): this call is the next. The step cap
/// reads this attempt's place among the run's begun attempts
/// (`step_runs.begun_seq`, migration 0041: every attempt counts, with or
/// without a model call, once, when it first leaves `queued`), so N
/// attempts fit. A gate, which calls no model, is checked before it starts
/// ([`step_breach_before_start`]). A breach writes nothing.
pub(crate) fn check_counts(
    tx: &Transaction,
    step_run_id: &str,
    caps: &CallCaps,
    currency: &str,
) -> Result<(), StoreError> {
    if caps.max_calls.is_none() && caps.max_steps.is_none() {
        return Ok(());
    }
    let a = attempt(tx, step_run_id)?;
    let run = a.run_id.as_str();
    let breach = |scope: CapScope, so_far: i64, cap: i64| {
        StoreError::OverCap(Box::new(CapBreach {
            scope,
            scope_key: run.to_string(),
            period: run.to_string(),
            spend_micro: so_far,
            reservation_micro: 1,
            cap_micro: cap,
            currency: currency.to_string(),
            kind: BreachKind::Over,
            workflows: vec![a.workflow.clone()],
            unit: CapUnit::Count,
        }))
    };
    if let Some(cap) = caps.max_calls {
        let made: i64 = tx.query_row(
            "SELECT COUNT(*) FROM model_calls m JOIN step_runs s ON s.id = m.step_run_id
             WHERE s.run_id = ?1",
            params![run],
            |r| r.get(0),
        )?;
        if made.saturating_add(1) > cap {
            return Err(breach(CapScope::Call, made, cap));
        }
    }
    if let Some(cap) = caps.max_steps {
        let place = begun_place(tx, step_run_id)?;
        if place > cap {
            return Err(breach(CapScope::Step, place - 1, cap));
        }
    }
    Ok(())
}

/// This attempt's place among its run's begun attempts (migration 0041),
/// or a refusal when it has not begun.
fn begun_place(conn: &rusqlite::Connection, step_run_id: &str) -> Result<i64, StoreError> {
    let place: Option<i64> = conn.query_row(
        "SELECT begun_seq FROM step_runs WHERE id = ?1",
        params![step_run_id],
        |r| r.get(0),
    )?;
    place.ok_or_else(|| {
        refused(format!(
            "step run {step_run_id} has not begun, so its place in the run cannot be counted"
        ))
    })
}

/// Owner answer to PR 161, question 5 (2026-12-13): the step-cap breach a
/// queued attempt would make by beginning, if any: its place is its own
/// when it began before (a fan-in), else the run's begun attempts plus one.
/// The engine asks before a gate starts (a gate calls no model, so
/// [`check_counts`] never sees it); `cap` is the run's `max_steps`.
/// `PauseForBudget` decides again in its own transaction. No other attempt
/// of the run can begin in between: a gate is never a branch, so it starts
/// only when no other attempt of its run is running.
pub(crate) fn step_breach_before_start(
    conn: &rusqlite::Connection,
    step_run_id: &str,
    cap: i64,
    currency: &str,
) -> Result<Option<CapBreach>, StoreError> {
    // An attempt that began already (a fan-in, re-queued after waiting on
    // its branches) keeps its place; a fresh one would be the next.
    let (run, workflow, place): (String, String, i64) = conn.query_row(
        "SELECT s.run_id, r.workflow,
                COALESCE(s.begun_seq,
                         (SELECT COALESCE(MAX(b.begun_seq), 0) + 1 FROM step_runs b WHERE b.run_id = s.run_id))
         FROM step_runs s JOIN runs r ON r.id = s.run_id WHERE s.id = ?1",
        params![step_run_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if place <= cap {
        return Ok(None);
    }
    let begun = place - 1;
    Ok(Some(CapBreach {
        scope: CapScope::Step,
        scope_key: run.clone(),
        period: run,
        spend_micro: begun,
        reservation_micro: 1,
        cap_micro: cap,
        currency: currency.to_string(),
        kind: BreachKind::Over,
        workflows: vec![workflow],
        unit: CapUnit::Count,
    }))
}

/// Checks the reservation `cost` of a call of `step_run_id` against every
/// capped scope, in order; the first breach refuses. On a pass, the capped
/// scopes (for the 80% alerts). `load_seat`: the seat a load spends for,
/// whose step journals none (story 12.25).
///
/// Story 12.38 (AD-9; owner, 2026-12-31): a use that costs 0 and runs
/// `on_this_mac` goes on where spend is over a cap, except the cap of one
/// call or step and a load's own limit. A cap that cannot be checked
/// refuses it too.
pub(crate) fn check_call(
    tx: &Transaction,
    step_run_id: &str,
    load_seat: Option<&str>,
    caps: &CallCaps,
    week: &str,
    rate: &Rate,
    (cost, on_this_mac): (&Money, bool),
) -> Result<Vec<Passed>, StoreError> {
    let reservation = cost.company_micro;
    let free_here = on_this_mac && cost.usd_micro == 0 && reservation == 0;
    let a = attempt(tx, step_run_id)?;
    let month = caps.month.as_str();
    month_span(month)?;
    let run = a.run_id.as_str();
    let seat = load_seat.or(a.seat.as_deref());
    let mut step_key = format!("{run}/{}", a.step_key);
    if !a.branch.is_empty() {
        step_key.push('/');
        step_key.push_str(&a.branch);
    }
    let mut scopes: Vec<Scope> = Vec::new();
    if let Some(cap) = caps.call {
        scopes.push(Scope {
            scope: CapScope::Call,
            key: String::new(),
            period: String::new(),
            cap,
            filter: None,
        });
    }
    if let Some(cap) = caps.step {
        scopes.push(Scope {
            scope: CapScope::Step,
            key: step_key.clone(),
            period: run.to_string(),
            cap,
            filter: Some(Filter::Step {
                run,
                key: &a.step_key,
                branch: &a.branch,
            }),
        });
    }
    if let Some(cap) = run_cap(&a.origin, caps.run, caps.scheduled_run) {
        scopes.push(Scope {
            scope: CapScope::Run,
            key: run.to_string(),
            period: run.to_string(),
            cap,
            filter: Some(Filter::Run(run)),
        });
    }
    let seat_caps: [(CapScope, Option<i64>, &str, Option<Filter>); 3] = [
        (
            CapScope::SeatRun,
            run_cap(&a.origin, caps.seat_run, caps.seat_scheduled_run),
            run,
            seat.map(|seat| Filter::SeatRun { seat, run }),
        ),
        (
            CapScope::SeatWeek,
            caps.seat_week,
            week,
            seat.map(|seat| Filter::SeatWeek { seat, week }),
        ),
        (
            CapScope::SeatMonth,
            caps.seat_month,
            month,
            seat.map(|seat| Filter::SeatMonth { seat, month }),
        ),
    ];
    for (scope, cap, period, filter) in seat_caps {
        if let Some(cap) = cap {
            scopes.push(Scope {
                scope,
                key: seat.unwrap_or_default().to_string(),
                period: period.to_string(),
                cap,
                filter,
            });
        }
    }
    let wf = a.workflow.as_str();
    if let Some(cap) = caps.workflow_week {
        scopes.push(Scope {
            scope: CapScope::WorkflowWeek,
            key: wf.to_string(),
            period: week.to_string(),
            cap,
            filter: Some(Filter::WorkflowWeek { workflow: wf, week }),
        });
    }
    if let Some(cap) = caps.workflow_month {
        scopes.push(Scope {
            scope: CapScope::WorkflowMonth,
            key: wf.to_string(),
            period: month.to_string(),
            cap,
            filter: Some(Filter::WorkflowMonth {
                workflow: wf,
                month,
            }),
        });
    }
    if let Some(cap) = caps.company_week {
        scopes.push(Scope {
            scope: CapScope::CompanyWeek,
            key: String::new(),
            period: week.to_string(),
            cap,
            filter: Some(Filter::CompanyWeek(week)),
        });
    }
    // Story 4.15 (AD-9, AD-44; owner answer (c) to PR 159): every run of a
    // chain, its root included, reserves against the chain's cap. A root
    // gets its chain row when an active trigger hears its event or a
    // hand-off from it is checked (even when that hop is then refused or
    // folded); its calls before then count in the chain's spend but are
    // not checked against it.
    let chain = crate::chains::of(tx, run)?;
    if let (Some(cap), Some(c)) = (caps.chain, chain.as_ref()) {
        scopes.push(Scope {
            scope: CapScope::Chain,
            key: c.chain_id.clone(),
            period: c.workflows.join(" → "),
            cap,
            filter: Some(Filter::Chain(&c.chain_id)),
        });
    }
    let workflows = |scope: CapScope| -> Vec<String> {
        match scope {
            CapScope::CompanyWeek => Vec::new(),
            CapScope::Chain => chain
                .as_ref()
                .map(|c| c.workflows.clone())
                .unwrap_or_default(),
            CapScope::SeatRun | CapScope::SeatWeek | CapScope::SeatMonth => {
                let mut w = caps.seat_workflows.clone();
                // Story 12.28: a load that would cost nothing pauses its own
                // Source only when the list has it as one that costs money.
                let free_load = load_seat.is_some() && reservation == 0;
                if !free_load && !w.iter().any(|x| x == wf) {
                    w.push(wf.to_string());
                }
                w
            }
            _ => vec![wf.to_string()],
        }
    };
    let goes_on = |scope: CapScope| {
        free_here
            && match scope {
                CapScope::Call | CapScope::Step => false,
                CapScope::Run => load_seat.is_none(),
                CapScope::SeatRun
                | CapScope::SeatWeek
                | CapScope::SeatMonth
                | CapScope::WorkflowWeek
                | CapScope::WorkflowMonth
                | CapScope::CompanyWeek
                | CapScope::Chain => true,
            }
    };
    check_scopes(tx, &scopes, &rate.currency, reservation, workflows, goes_on)
}

/// Checks each scope in order: the first breach refuses; else the scopes
/// passed. `goes_on`: whether the use may go on above that scope's cap.
fn check_scopes(
    conn: &Connection,
    scopes: &[Scope],
    currency: &str,
    reservation: i64,
    workflows: impl Fn(CapScope) -> Vec<String>,
    goes_on: impl Fn(CapScope) -> bool,
) -> Result<Vec<Passed>, StoreError> {
    let mut passed = Vec::new();
    for s in scopes {
        // Story 4.3: a person's Raise once holds for its exact scope, key
        // and period, in its currency; the higher of it and the config cap.
        let cap = match s.scope {
            CapScope::Call => s.cap,
            _ => s
                .cap
                .max(raised_cap(conn, s.scope, &s.key, &s.period, currency)?.unwrap_or(i64::MIN)),
        };
        let breach = |spend: i64, kind: BreachKind| {
            StoreError::OverCap(Box::new(CapBreach {
                scope: s.scope,
                scope_key: s.key.clone(),
                period: s.period.clone(),
                spend_micro: spend,
                reservation_micro: reservation,
                cap_micro: cap,
                currency: currency.to_string(),
                kind,
                workflows: workflows(s.scope),
                unit: CapUnit::Money,
            }))
        };
        let spend = match &s.filter {
            None if s.scope == CapScope::Call => 0,
            // A seat scope of an attempt that journaled no seat.
            None => {
                return Err(breach(
                    0,
                    BreachKind::Unchecked(
                        "the attempt journaled no seat, so its seat's spend cannot be found".into(),
                    ),
                ));
            }
            Some(filter) => {
                let sums = sums(conn, filter, currency)?;
                let spend = sums.spend()?;
                if sums.unchecked > 0 {
                    return Err(breach(
                        spend,
                        BreachKind::Unchecked(format!(
                            "it holds {} ledger row(s) in another currency than {currency} or with no company amount",
                            sums.unchecked
                        )),
                    ));
                }
                spend
            }
        };
        let after = spend
            .checked_add(reservation)
            .ok_or_else(|| breach(spend, BreachKind::Unchecked("the sum does not fit".into())))?;
        if after > cap && !goes_on(s.scope) {
            return Err(breach(spend, BreachKind::Over));
        }
        if s.scope != CapScope::Call {
            passed.push(Passed {
                scope: s.scope,
                key: s.key.clone(),
                period: s.period.clone(),
                spend: after,
                cap,
            });
        }
    }
    Ok(passed)
}

/// The highest Raise once recorded for (`scope`, `key`, `period`) in
/// `currency`, if any (story 4.3).
fn raised_cap(
    conn: &Connection,
    scope: CapScope,
    key: &str,
    period: &str,
    currency: &str,
) -> Result<Option<i64>, StoreError> {
    Ok(conn.query_row(
        "SELECT MAX(raised_to_micro) FROM budget_raises
         WHERE scope = ?1 AND scope_key = ?2 AND period = ?3 AND currency = ?4",
        params![scope.as_str(), key, period, currency],
        |r| r.get(0),
    )?)
}

/// Story 4.3 (AD-9, AD-10): the notice of a new 80% alert: the app's words
/// with the amounts; the scope's key (a seat, a workflow, a run) only in
/// the untrusted detail.
fn alert_notice(p: &Passed, currency: &str) -> crate::NewNotice {
    let id = new_id();
    let scope = p.scope.words();
    let detail = format!(
        "scope: {}\nkey: {}\nperiod: {}",
        p.scope.as_str(),
        p.key,
        p.period
    );
    crate::NewNotice {
        detail: UntrustedData::text(format!("notice:{id}"), detail),
        title: format!("Budget at 80%: the {scope} cap for {}", p.period),
        body: format!(
            "The {scope} cap for {} is {currency} {}, and {currency} {} of it is settled or reserved. A call that would pass the cap stops before it is made and waits for your decision. This is said once for this cap and period.",
            p.period,
            units(p.cap),
            units(p.spend)
        ),
        kind: crate::NOTICE_BUDGET_ALERT.into(),
        id,
    }
}

/// Records the 80% alert of each passed scope at or past 80% of its cap,
/// once per (scope, key, period) and cap; its `budget.alerted` entries.
/// Story 4.3: a new alert also raises its notice, in the same transaction.
/// DR-328 (migration 0055): a raised cap alerts again; a cap at or under
/// one alerted before never does.
pub(crate) fn record_alerts(
    tx: &Transaction,
    actor: &Actor,
    passed: &[Passed],
    currency: &str,
    run_id: Option<&str>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    for p in passed {
        let at_80 = i128::from(p.spend) * 5 >= i128::from(p.cap) * 4;
        // Story 4.15: no 80% alert of a chain cap (its table's scopes do
        // not hold one; the breach still asks).
        if !at_80 || p.spend == 0 || p.scope == CapScope::Chain {
            continue;
        }
        let id = new_id();
        let n = tx.execute(
            "INSERT INTO budget_alerts (id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
             WHERE NOT EXISTS (SELECT 1 FROM budget_alerts
                 WHERE scope = ?2 AND scope_key = ?3 AND period = ?4 AND cap_micro >= ?6)",
            params![id, p.scope.as_str(), p.key, p.period, p.spend, p.cap, currency, run_id, now],
        )?;
        if n == 1 {
            entries.push((
                "budget.alerted".into(),
                id,
                Some(json!({
                    "cap_micro": p.cap,
                    "currency": currency,
                    "key": p.key,
                    "period": p.period,
                    "run_id": run_id,
                    "scope": p.scope.as_str(),
                    "spend_micro": p.spend,
                })),
            ));
            entries.push(crate::notice::raise(
                tx,
                actor,
                &alert_notice(p, currency),
                now,
            )?);
        }
    }
    Ok(entries)
}

pub(crate) fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

/// Which earlier breaches a refused use may share the ask of (story 12.38).
struct SameCap<'a> {
    /// Loads, or runs of a workflow.
    loads: bool,
    /// Only this workflow's (a load's is its Source's).
    workflow: Option<&'a str>,
    /// Only the same key and period; else any run's.
    same_period: bool,
}

/// Story 12.38 (DR-601; owner, 2026-12-31): the Budget ask a person answered
/// with 'Leave stopped' when it is the latest one at `breach`'s cap and the
/// cap is still the same. Repeated refused fires share it instead of asking
/// again. A use that a person started (`origin`) never does: it asks, so
/// that they can raise the cap once (owner, 2027-01-01). An ask at the same
/// cap that got no answer does not let a fire ask again.
fn left_stopped(
    tx: &Transaction,
    breach: &CapBreach,
    origin: &str,
    same: &SameCap,
) -> Result<Option<String>, StoreError> {
    if origin == "manual" || breach.unit != CapUnit::Money {
        return Ok(None);
    }
    Ok(tx
        .query_row(
            "SELECT b.item_id, i.status = 'resolved' AND i.decision = ?6 AND b.cap_micro = ?7 AND b.currency = ?8
             FROM budget_breaches b
             JOIN inbox_items i ON i.id = b.item_id
             JOIN runs r ON r.id = b.run_id
             WHERE i.kind = 'budget_ask' AND b.unit = 'money' AND b.scope = ?1 AND (r.kind = 'load') = ?2
               AND (?3 IS NULL OR r.workflow = ?3)
               AND (?4 IS NULL OR (b.scope_key = ?4 AND b.period = ?5))
               AND (i.status = 'resolved' OR b.cap_micro <> ?7 OR b.currency <> ?8)
             ORDER BY b.created_at DESC, b.rowid DESC LIMIT 1",
            params![
                breach.scope.as_str(),
                same.loads,
                same.workflow,
                same.same_period.then_some(breach.scope_key.as_str()),
                breach.period,
                Decision::LeaveStopped.as_str(),
                breach.cap_micro,
                breach.currency
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<bool>>(1)?)),
        )
        .optional()?
        .and_then(|(item, left)| (left == Some(true)).then_some(item)))
}

/// [`crate::WriteCommand::PauseForBudget`]: the attempt waits on a Budget
/// ask (a new one, the run's open one for the same scope, key and period,
/// or, for a run no person started, the one of its workflow that was left
/// stopped at the same week, month or company cap), the breach is recorded,
/// and the affected `active` schedules go `paused:budget`. Engine only.
pub(crate) fn pause(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    breach: &CapBreach,
    item: &NewInboxItem,
    start: Option<&crate::GateStart>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app's engine pauses a step at its budget (AD-28); {} cannot",
            actor.describe()
        )));
    }
    if item.kind != InboxKind::BudgetAsk || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a budget pause raises a Budget ask on its own attempt, with no payload".into(),
        ));
    }
    let mut step = crate::step_of(tx, step_run_id)?;
    // Owner answer to PR 161, question 5: a queued gate past the step cap
    // begins here and waits, in this one transaction, with the inputs and
    // taint its `PauseStep` would have journaled. The store decides the
    // breach from the attempt's own place (a fan-in keeps the one it took
    // when it began waiting on its branches); nothing else holds a queued
    // attempt.
    let mut started = None;
    if let Some(start) = start {
        if step.status != StepStatus::Queued
            || breach.unit != CapUnit::Count
            || breach.scope != CapScope::Step
        {
            return Err(refused(format!(
                "only a queued gate past the step cap begins at its budget; step `{}` is {} and this is the {}",
                step.step_key,
                step.status.as_str(),
                breach.cap_words()
            )));
        }
        started = Some(crate::start_attempt(
            tx,
            step_run_id,
            &start.inputs,
            start.taint,
            &[],
            None,
            None,
            now,
        )?);
        let place = begun_place(tx, step_run_id)?;
        if place <= breach.cap_micro || place - 1 != breach.spend_micro {
            return Err(refused(format!(
                "step `{}` is attempt {place} of its run, which does not match this step-cap breach (cap {}, {} before it)",
                step.step_key, breach.cap_micro, breach.spend_micro
            )));
        }
        step = crate::step_of(tx, step_run_id)?;
    }
    crate::require(&step, &[StepStatus::Running], "waits at its budget")?;
    // Story 4.3, owner decision (a): an attempt waits at its budget once;
    // its second breach is a stop ([`stop_again`]).
    if breach_of_attempt(tx, step_run_id)?.is_some() {
        return Err(refused(format!(
            "step `{}` attempt {} stopped at its budget before, and an attempt asks once; its second breach stops it",
            step.step_key, step.attempt
        )));
    }
    let (status, finished): (String, Option<String>) = tx.query_row(
        "SELECT status, finished_at FROM runs WHERE id = ?1",
        params![step.run_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if finished.is_some() || matches!(status.as_str(), "succeeded" | "failed" | "cancelled") {
        return Err(refused(format!(
            "run {} has finished ({status}), so no step of it waits",
            step.run_id
        )));
    }
    let open: Option<String> = tx
        .query_row(
            "SELECT b.item_id FROM budget_breaches b JOIN inbox_items i ON i.id = b.item_id
             WHERE b.run_id = ?1 AND b.scope = ?2 AND b.scope_key = ?3 AND b.period = ?4
               AND b.unit = ?5 AND i.status = 'open' AND i.kind = 'budget_ask'
             ORDER BY b.created_at LIMIT 1",
            params![
                step.run_id,
                breach.scope.as_str(),
                breach.scope_key,
                breach.period,
                breach.unit.as_str()
            ],
            |r| r.get(0),
        )
        .optional()?;
    // The other caps have a new period with each run, or are one call's.
    let lasts = matches!(
        breach.scope,
        CapScope::SeatWeek
            | CapScope::SeatMonth
            | CapScope::WorkflowWeek
            | CapScope::WorkflowMonth
            | CapScope::CompanyWeek
    );
    let shared = match open {
        None if lasts => {
            let a = attempt(tx, step_run_id)?;
            let same = SameCap {
                loads: false,
                workflow: Some(&a.workflow),
                same_period: true,
            };
            left_stopped(tx, breach, &a.origin, &same)?
        }
        open => open,
    };
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_human', updated_at = ?2 WHERE id = ?1",
        params![step_run_id, now],
    )?;
    let attempt = crate::step_of(tx, step_run_id)?;
    let mut entries = Vec::new();
    let item_id = match shared {
        Some(id) => id,
        None => {
            entries.push(create_item_with(tx, &attempt, item, None, now)?);
            item.id.clone()
        }
    };
    entries.insert(
        0,
        (
            "step.waiting".into(),
            step_run_id.to_string(),
            Some(json!({
                "inputs": 0,
                "item": item_id,
                "taint": flag(attempt.taint),
            })),
        ),
    );
    if let Some(entry) = started {
        entries.insert(0, entry);
    }
    entries.push(record_breach(tx, &step, breach, &item_id, now)?);
    entries.extend(pause_triggers(tx, breach, now)?);
    Ok(entries)
}

/// The `budget_breaches` row of an attempt whose Budget ask is `item_id`,
/// and its audit entry.
fn record_breach(
    tx: &Transaction,
    step: &crate::StepState,
    breach: &CapBreach,
    item_id: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    let breach_id = new_id();
    tx.execute(
        "INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at, unit)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            breach_id,
            step.run_id,
            step.id,
            item_id,
            breach.scope.as_str(),
            breach.scope_key,
            breach.period,
            breach.spend_micro,
            breach.reservation_micro,
            breach.cap_micro,
            breach.currency,
            now,
            breach.unit.as_str()
        ],
    )?;
    Ok((
        "budget.breached".into(),
        breach_id,
        Some(json!({
            "cap_micro": breach.cap_micro,
            "currency": breach.currency,
            "item": item_id,
            "key": breach.scope_key,
            "period": breach.period,
            "reservation_micro": breach.reservation_micro,
            "scope": breach.scope.as_str(),
            "spend_micro": breach.spend_micro,
            "step_run_id": step.id,
            "unchecked": matches!(breach.kind, BreachKind::Unchecked(_)),
            "unit": breach.unit.as_str(),
        })),
    ))
}

/// Story 12.25: ends the running load of `source` whose next paid use met
/// `breach`: its Budget ask stands in for the Failure item. A cap another
/// load met already is asked about once, while its ask is open and, for a
/// load no person started, after it was left stopped ([`left_stopped`]); of
/// a cap that is one load's own, once a Source. The caller checked the actor
/// and the run.
pub(crate) fn end_load(
    tx: &Transaction,
    step: &crate::StepState,
    source: &str,
    breach: &CapBreach,
    item: &NewInboxItem,
    output: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if item.kind != InboxKind::BudgetAsk || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a load that ends at its budget raises a Budget ask, with no payload".into(),
        ));
    }
    if breach.unit != CapUnit::Money {
        return Err(refused("a paid use meets no count cap".into()));
    }
    let open: Option<String> = tx
        .query_row(
            "SELECT b.item_id FROM budget_breaches b
             JOIN inbox_items i ON i.id = b.item_id
             JOIN runs r ON r.id = b.run_id
             WHERE r.kind = 'load' AND b.scope = ?1 AND b.unit = 'money' AND b.currency = ?2 AND b.cap_micro = ?3
               AND (CASE WHEN ?1 IN ('run', 'seat_run', 'step') THEN r.source_id = ?4
                    ELSE b.scope_key = ?5 AND b.period = ?6 END)
               AND i.status = 'open' AND i.closed IS NULL AND i.kind = 'budget_ask'
             ORDER BY b.created_at, b.rowid LIMIT 1",
            params![
                breach.scope.as_str(),
                breach.currency,
                breach.cap_micro,
                source,
                breach.scope_key,
                breach.period
            ],
            |r| r.get(0),
        )
        .optional()?;
    let shared = match open {
        None => {
            let a = attempt(tx, &step.id)?;
            let own = matches!(
                breach.scope,
                CapScope::Run | CapScope::SeatRun | CapScope::Step
            );
            let same = SameCap {
                loads: true,
                workflow: own.then_some(a.workflow.as_str()),
                same_period: !own,
            };
            left_stopped(tx, breach, &a.origin, &same)?
        }
        open => open,
    };
    crate::finish_step(tx, &step.id, "failed", &Some(output.to_string()), now)?;
    let mut entries = Vec::new();
    let item_id = match shared {
        Some(id) => id,
        None => {
            entries.push(create_item_with(tx, step, item, None, now)?);
            item.id.clone()
        }
    };
    entries.push(record_breach(tx, step, breach, &item_id, now)?);
    crate::finish_run(tx, &step.run_id, "failed", now)?;
    entries.push((
        "load.finished".into(),
        step.run_id.clone(),
        Some(json!({"status": "failed", "output_sha256": crate::audit::sha256_hex(output)})),
    ));
    entries.extend(pause_triggers(tx, breach, now)?);
    Ok(entries)
}

/// The affected schedules of `breach` go `paused:budget`: every active one
/// for the company week, else those of the breach's workflows. A person
/// resumes them (story 4.3).
fn pause_triggers(
    tx: &Transaction,
    breach: &CapBreach,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    let ids: Vec<String> = {
        let mut st = tx.prepare(
            "SELECT id, workflow FROM triggers WHERE state = 'active' ORDER BY workflow, trigger_index, id",
        )?;
        st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|(_, wf)| {
            breach.scope == CapScope::CompanyWeek
                || wf
                    .as_deref()
                    .is_some_and(|w| breach.workflows.iter().any(|x| x == w))
        })
        .map(|(id, _)| id)
        .collect()
    };
    for id in ids {
        tx.execute(
            "UPDATE triggers SET state = ?2 WHERE id = ?1 AND state = 'active'",
            params![id, PAUSED_BUDGET],
        )?;
        entries.push((
            "trigger.paused".into(),
            id.clone(),
            Some(json!({"reason": "budget"})),
        ));
        // Story 4.5: a paused schedule never catches up.
        entries.extend(crate::schedule::drop_queued(tx, &id, now)?);
    }
    Ok(entries)
}

/// The Assistant's reservation (no seat, no run): checked against the call
/// cap and the company week, then journaled in `assistant_spend`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn reserve_assistant(
    tx: &Transaction,
    actor: &Actor,
    call_id: &str,
    price: &am_domain::money::CallPrice,
    rate: &Rate,
    counted_input_tokens: u64,
    max_output_tokens: u32,
    (week, month): (&str, &str),
    (call_cap, company_week): (Option<i64>, Option<i64>),
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app reserves the Assistant's spend; {} cannot",
            actor.describe()
        )));
    }
    let currency = &rate.currency;
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(refused(format!(
            "the currency `{currency}` is not a three-letter ISO 4217 code in capitals"
        )));
    }
    if week
        .parse::<jiff::civil::Date>()
        .map_or(true, |d| d.to_string() != week)
    {
        return Err(refused(format!("the budget week `{week}` is not a date")));
    }
    month_span(month)?;
    let money: Money = am_domain::money::cost(
        price,
        rate,
        counted_input_tokens,
        u64::from(max_output_tokens),
    )
    .map_err(|e| refused(format!("the Assistant's call cannot be reserved: {e}")))?;
    let mut scopes = Vec::new();
    if let Some(cap) = call_cap {
        scopes.push(Scope {
            scope: CapScope::Call,
            key: String::new(),
            period: String::new(),
            cap,
            filter: None,
        });
    }
    if let Some(cap) = company_week {
        scopes.push(Scope {
            scope: CapScope::CompanyWeek,
            key: String::new(),
            period: week.to_string(),
            cap,
            filter: Some(Filter::CompanyWeek(week)),
        });
    }
    let passed = check_scopes(
        tx,
        &scopes,
        currency,
        money.company_micro,
        |_| Vec::new(),
        |_| false,
    )?;
    let counted = i64::try_from(counted_input_tokens)
        .map_err(|_| refused("the counted prompt tokens do not fit".into()))?;
    tx.execute(
        "INSERT INTO assistant_spend (id, state, currency, reserved_micro_usd, reserved_micro_company, rate_snapshot,
             input_micro_usd_per_mtok, output_micro_usd_per_mtok, company_micro_per_usd, prices_updated,
             counted_input_tokens, max_output_tokens, local, week, month, created_at)
         VALUES (?1, 'reserved', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            call_id,
            currency,
            money.usd_micro,
            money.company_micro,
            rate.snapshot,
            price.input_micro_usd_per_mtok,
            price.output_micro_usd_per_mtok,
            rate.company_micro_per_usd,
            rate.prices_updated,
            counted,
            i64::from(max_output_tokens),
            i64::from(price.local),
            week,
            month,
            now
        ],
    )?;
    let mut entries = vec![(
        "assistant_call.reserved".into(),
        call_id.to_string(),
        Some(json!({
            "currency": currency,
            "max_output_tokens": max_output_tokens,
            "counted_input_tokens": counted,
            "month": month,
            "rate_snapshot": rate.snapshot,
            "reserved_micro_company": money.company_micro,
            "reserved_micro_usd": money.usd_micro,
            "week": week,
        })),
    )];
    entries.extend(record_alerts(tx, actor, &passed, currency, None, now)?);
    Ok(entries)
}

/// The Assistant's settlement: priced at its reservation's terms, or at
/// the reservation when there is no usage; once.
pub(crate) fn settle_assistant(
    tx: &Transaction,
    actor: &Actor,
    call_id: &str,
    usage: Option<am_domain::Usage>,
    now: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app settles the Assistant's spend; {} cannot",
            actor.describe()
        )));
    }
    type Row = (String, i64, i64, i64, i64, Option<i64>, i64, String);
    let row: Option<Row> = tx
        .query_row(
            "SELECT currency, reserved_micro_usd, reserved_micro_company, input_micro_usd_per_mtok,
                    output_micro_usd_per_mtok, company_micro_per_usd, local, rate_snapshot
             FROM assistant_spend WHERE id = ?1 AND state = 'reserved'",
            params![call_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((currency, r_usd, r_company, input_price, output_price, per_usd, local, snapshot)) =
        row
    else {
        return Err(refused(format!(
            "the Assistant's call {call_id} is not an open reservation"
        )));
    };
    let (usd, company) = match usage {
        Some(u) => {
            let price = am_domain::money::CallPrice {
                input_micro_usd_per_mtok: input_price,
                output_micro_usd_per_mtok: output_price,
                local: local == 1,
            };
            let rate = Rate {
                currency: currency.clone(),
                company_micro_per_usd: per_usd,
                snapshot,
                prices_updated: None,
            };
            let m = am_domain::money::cost(&price, &rate, u.input_tokens, u.output_tokens)
                .map_err(|e| refused(format!("the Assistant's call cannot be settled: {e}")))?;
            (m.usd_micro, m.company_micro)
        }
        None => (r_usd, r_company),
    };
    let tokens = |n: u64| {
        i64::try_from(n).map_err(|_| {
            refused(format!(
                "the Assistant's call {call_id} reports a token count that does not fit"
            ))
        })
    };
    let (input_tokens, output_tokens) = match usage {
        Some(u) => (
            Some(tokens(u.input_tokens)?),
            Some(tokens(u.output_tokens)?),
        ),
        None => (None, None),
    };
    tx.execute(
        "UPDATE assistant_spend SET state = 'settled', settled_micro_usd = ?2, settled_micro_company = ?3,
             input_tokens = ?4, output_tokens = ?5, settled_at = ?6 WHERE id = ?1 AND state = 'reserved'",
        params![
            call_id,
            usd,
            company,
            input_tokens,
            output_tokens,
            now
        ],
    )?;
    Ok((
        "assistant_call.settled".into(),
        call_id.to_string(),
        Some(json!({
            "at_reservation": usage.is_none(),
            "currency": currency,
            "settled_micro_company": company,
            "settled_micro_usd": usd,
        })),
    ))
}

/// Story 4.18d (AD-9; DR-276, DR-285): a capability probe's call on an
/// Account off this Mac, reserved in `probe_spend` after the company week
/// is checked. Only a person reserves it: the probe is the owner's
/// command.
#[allow(clippy::too_many_arguments)]
pub(crate) fn reserve_probe(
    tx: &Transaction,
    actor: &Actor,
    (call_id, account_id, model): (&str, &str, &str),
    price: &am_domain::money::CallPrice,
    rate: &Rate,
    (counted_input_tokens, max_output_tokens): (u64, u32),
    (week, month): (&str, &str),
    company_week: Option<i64>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person's probe reserves its spend; {} cannot",
            actor.describe()
        )));
    }
    // Review round 1 (low 3; AD-20): no probe call is reserved, so none is
    // sent, while Stop everything holds.
    if crate::stop_flag::holds(tx)? {
        return Err(refused(
            "Stop everything holds, so the probe's call is not reserved and is not sent; release it with `agentic stop --release`".into(),
        ));
    }
    let currency = &rate.currency;
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(refused(format!(
            "the currency `{currency}` is not a three-letter ISO 4217 code in capitals"
        )));
    }
    if week
        .parse::<jiff::civil::Date>()
        .map_or(true, |d| d.to_string() != week)
    {
        return Err(refused(format!("the budget week `{week}` is not a date")));
    }
    month_span(month)?;
    let money: Money = am_domain::money::cost(
        price,
        rate,
        counted_input_tokens,
        u64::from(max_output_tokens),
    )
    .map_err(|e| refused(format!("the probe's call cannot be reserved: {e}")))?;
    let mut scopes = Vec::new();
    if let Some(cap) = company_week {
        scopes.push(Scope {
            scope: CapScope::CompanyWeek,
            key: String::new(),
            period: week.to_string(),
            cap,
            filter: Some(Filter::CompanyWeek(week)),
        });
    }
    let passed = check_scopes(
        tx,
        &scopes,
        currency,
        money.company_micro,
        |_| Vec::new(),
        |_| false,
    )?;
    let counted = i64::try_from(counted_input_tokens)
        .map_err(|_| refused("the counted prompt tokens do not fit".into()))?;
    tx.execute(
        "INSERT INTO probe_spend (id, account_id, model, state, currency, reserved_micro_usd, reserved_micro_company,
             rate_snapshot, input_micro_usd_per_mtok, output_micro_usd_per_mtok, company_micro_per_usd, prices_updated,
             counted_input_tokens, max_output_tokens, local, week, month, created_at)
         VALUES (?1, ?2, ?3, 'reserved', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            call_id,
            account_id,
            model,
            currency,
            money.usd_micro,
            money.company_micro,
            rate.snapshot,
            price.input_micro_usd_per_mtok,
            price.output_micro_usd_per_mtok,
            rate.company_micro_per_usd,
            rate.prices_updated,
            counted,
            i64::from(max_output_tokens),
            i64::from(price.local),
            week,
            month,
            now
        ],
    )?;
    let mut entries = vec![(
        "probe_call.reserved".into(),
        call_id.to_string(),
        Some(json!({
            "account": account_id,
            "currency": currency,
            "counted_input_tokens": counted,
            "max_output_tokens": max_output_tokens,
            "model": model,
            "month": month,
            "rate_snapshot": rate.snapshot,
            "reserved_micro_company": money.company_micro,
            "reserved_micro_usd": money.usd_micro,
            "week": week,
        })),
    )];
    // The 80% alert is the app's notice (AD-28), raised by the ledger, not
    // by the person whose probe passed the cap check.
    let app = Actor::System {
        component: "ledger".into(),
    };
    entries.extend(record_alerts(tx, &app, &passed, currency, None, now)?);
    Ok(entries)
}

/// Story 4.18d: a probe's settlement, priced at its reservation's terms,
/// or at the reservation when there is no usage; once; by a person.
pub(crate) fn settle_probe(
    tx: &Transaction,
    actor: &Actor,
    call_id: &str,
    usage: Option<am_domain::Usage>,
    now: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person's probe settles its spend; {} cannot",
            actor.describe()
        )));
    }
    type Row = (
        String,
        i64,
        i64,
        i64,
        i64,
        Option<i64>,
        i64,
        String,
        String,
        String,
    );
    let row: Option<Row> = tx
        .query_row(
            "SELECT currency, reserved_micro_usd, reserved_micro_company, input_micro_usd_per_mtok,
                    output_micro_usd_per_mtok, company_micro_per_usd, local, rate_snapshot, account_id, model
             FROM probe_spend WHERE id = ?1 AND state = 'reserved'",
            params![call_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )
        .optional()?;
    let Some((
        currency,
        r_usd,
        r_company,
        input_price,
        output_price,
        per_usd,
        local,
        snapshot,
        account,
        model,
    )) = row
    else {
        return Err(refused(format!(
            "the probe's call {call_id} is not an open reservation"
        )));
    };
    let (usd, company) = match usage {
        Some(u) => {
            let price = am_domain::money::CallPrice {
                input_micro_usd_per_mtok: input_price,
                output_micro_usd_per_mtok: output_price,
                local: local == 1,
            };
            let rate = Rate {
                currency: currency.clone(),
                company_micro_per_usd: per_usd,
                snapshot,
                prices_updated: None,
            };
            let m = am_domain::money::cost(&price, &rate, u.input_tokens, u.output_tokens)
                .map_err(|e| refused(format!("the probe's call cannot be settled: {e}")))?;
            (m.usd_micro, m.company_micro)
        }
        None => (r_usd, r_company),
    };
    // Review round 1 (low 2): a probe settles at most at its reservation,
    // which the cap check passed; any excess is said in the audit.
    let (excess_usd, excess_company) = ((usd - r_usd).max(0), (company - r_company).max(0));
    let (usd, company) = (usd.min(r_usd), company.min(r_company));
    let tokens = |n: u64| {
        i64::try_from(n).map_err(|_| {
            refused(format!(
                "the probe's call {call_id} reports a token count that does not fit"
            ))
        })
    };
    let (input_tokens, output_tokens) = match usage {
        Some(u) => (
            Some(tokens(u.input_tokens)?),
            Some(tokens(u.output_tokens)?),
        ),
        None => (None, None),
    };
    tx.execute(
        "UPDATE probe_spend SET state = 'settled', settled_micro_usd = ?2, settled_micro_company = ?3,
             input_tokens = ?4, output_tokens = ?5, settled_at = ?6 WHERE id = ?1 AND state = 'reserved'",
        params![
            call_id,
            usd,
            company,
            input_tokens,
            output_tokens,
            now
        ],
    )?;
    Ok((
        "probe_call.settled".into(),
        call_id.to_string(),
        Some(json!({
            "account": account,
            "at_reservation": usage.is_none(),
            "currency": currency,
            "excess_micro_company": excess_company,
            "excess_micro_usd": excess_usd,
            "model": model,
            "settled_micro_company": company,
            "settled_micro_usd": usd,
        })),
    ))
}

impl Reader {
    /// The meter of every configured cap in `currency`, `week` and
    /// `month`: the company week; each capped workflow's week and month;
    /// each capped seat's week and month; and, for each unfinished run, its
    /// run cap (by origin) and its seats' per-run caps.
    pub fn budget_lines(
        &self,
        budgets: &Budgets,
        currency: &str,
        week: &str,
        month: &str,
    ) -> Result<Vec<BudgetLine>, StoreError> {
        let conn = &self.conn;
        let mut lines = Vec::new();
        let mut line = |scope: CapScope,
                        key: &str,
                        period: &str,
                        cap: i64,
                        filter: Filter|
         -> Result<(), StoreError> {
            let s = sums(conn, &filter, currency)?;
            // Story 4.3: a Raise once in force is the line's cap.
            let cap = cap.max(raised_cap(conn, scope, key, period, currency)?.unwrap_or(cap));
            lines.push(BudgetLine {
                scope,
                key: key.to_string(),
                period: period.to_string(),
                currency: currency.to_string(),
                settled_micro: s.settled,
                reserved_micro: s.reserved,
                cap_micro: cap,
                unchecked: s.unchecked,
            });
            Ok(())
        };
        if let Some(cap) = budgets.company_week {
            line(
                CapScope::CompanyWeek,
                "",
                week,
                cap,
                Filter::CompanyWeek(week),
            )?;
        }
        for (wf, c) in &budgets.workflows {
            if let Some(cap) = c.per_week {
                let f = Filter::WorkflowWeek { workflow: wf, week };
                line(CapScope::WorkflowWeek, wf, week, cap, f)?;
            }
            if let Some(cap) = c.per_month {
                let f = Filter::WorkflowMonth {
                    workflow: wf,
                    month,
                };
                line(CapScope::WorkflowMonth, wf, month, cap, f)?;
            }
        }
        for (seat, c) in &budgets.seats {
            if let Some(cap) = c.per_week {
                line(
                    CapScope::SeatWeek,
                    seat,
                    week,
                    cap,
                    Filter::SeatWeek { seat, week },
                )?;
            }
            if let Some(cap) = c.per_month {
                line(
                    CapScope::SeatMonth,
                    seat,
                    month,
                    cap,
                    Filter::SeatMonth { seat, month },
                )?;
            }
        }
        let runs: Vec<(String, String, String)> = {
            let mut st = conn.prepare(
                "SELECT id, workflow, origin FROM runs
                 WHERE finished_at IS NULL AND status NOT IN ('succeeded', 'failed', 'cancelled')
                 ORDER BY created_at, id",
            )?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?
        };
        for (run, wf, origin) in &runs {
            let c = budgets.workflows.get(wf).cloned().unwrap_or_default();
            if let Some(cap) = run_cap(origin, c.per_run, c.scheduled_per_run) {
                line(CapScope::Run, run, run, cap, Filter::Run(run))?;
            }
            let seats: Vec<String> = {
                let mut st = conn.prepare(
                    "SELECT seat FROM step_runs WHERE run_id = ?1 AND seat IS NOT NULL
                     UNION SELECT seat FROM service_spend WHERE run_id = ?1 ORDER BY 1",
                )?;
                st.query_map(params![run], |r| r.get(0))?
                    .collect::<Result<_, _>>()?
            };
            for seat in &seats {
                let caps = budgets.seats.get(seat);
                if let Some(cap) =
                    caps.and_then(|s| run_cap(origin, s.per_run, s.scheduled_per_run))
                {
                    let f = Filter::SeatRun { seat, run };
                    line(CapScope::SeatRun, seat, run, cap, f)?;
                }
            }
        }
        Ok(lines)
    }

    /// Story 5.6: the company's spend in `week`, capped or not: the sums
    /// the writer checks a company cap against ([`sums`]), with their USD
    /// amounts.
    pub fn company_week(&self, currency: &str, week: &str) -> Result<CompanyWeek, StoreError> {
        let s = sums(&self.conn, &Filter::CompanyWeek(week), currency)?;
        let (settled_usd, reserved_usd) = self.conn.query_row(
            "SELECT COALESCE(SUM(CASE WHEN state = 'settled' THEN settled ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN state <> 'settled' THEN reserved ELSE 0 END), 0)
             FROM (SELECT state, settled_micro_usd AS settled, reserved_micro_usd AS reserved FROM ledger WHERE week = ?1
                   UNION ALL
                   SELECT state, settled_micro_usd, reserved_micro_usd FROM assistant_spend WHERE week = ?1
                   UNION ALL
                   SELECT state, settled_micro_usd, reserved_micro_usd FROM probe_spend WHERE week = ?1
                   UNION ALL
                   SELECT state, settled_micro_usd + excess_micro_usd, reserved_micro_usd FROM service_spend WHERE week = ?1)",
            params![week],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(CompanyWeek {
            settled_micro: s.settled,
            reserved_micro: s.reserved,
            settled_micro_usd: settled_usd,
            reserved_micro_usd: reserved_usd,
            unchecked: s.unchecked,
        })
    }

    /// Story 5.6: the oldest open Budget ask of the company's cap in
    /// `week`, the one a person answers to let the stopped run go on. One
    /// raised at a cap under `cap`, the one in force, no longer stands: a
    /// person's higher cap has overtaken it.
    pub fn open_company_ask(&self, week: &str, cap: i64) -> Result<Option<CompanyAsk>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT i.id, i.title, i.body
                 FROM budget_breaches b JOIN inbox_items i ON i.id = b.item_id
                 WHERE b.scope = ?1 AND b.period = ?2 AND b.cap_micro >= ?3
                   AND i.status = 'open' AND i.closed IS NULL
                 ORDER BY b.created_at, b.rowid LIMIT 1",
                params![CapScope::CompanyWeek.as_str(), week, cap],
                |r| {
                    Ok(CompanyAsk {
                        item_id: r.get(0)?,
                        title: r.get(1)?,
                        body: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// Every 80% alert, oldest first.
    pub fn budget_alerts(&self) -> Result<Vec<BudgetAlert>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT scope, scope_key, period, spend_micro, cap_micro, currency, created_at
             FROM budget_alerts ORDER BY created_at, rowid",
        )?;
        let rows: Vec<(String, String, String, i64, i64, String, String)> = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(|(scope, key, period, spend, cap, currency, created_at)| {
                let scope = CapScope::parse(&scope).ok_or_else(|| {
                    StoreError::Invalid(format!("a budget alert has the unknown scope `{scope}`"))
                })?;
                Ok(BudgetAlert {
                    scope,
                    key,
                    period,
                    spend_micro: spend,
                    cap_micro: cap,
                    currency,
                    created_at,
                })
            })
            .collect()
    }

    /// The breach records of `run_id`, oldest first.
    pub fn budget_breaches(&self, run_id: &str) -> Result<Vec<BudgetBreachRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "{BREACH_SELECT} WHERE run_id = ?1 ORDER BY created_at, rowid"
        ))?;
        let rows = st
            .query_map(params![run_id], breach_row)?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Story 4.31 (owner answer to PR 161, question 5): the step-cap breach
    /// the queued attempt `step_run_id` would make by beginning, if any
    /// (`cap`: the run's `max_steps`).
    pub fn step_breach_before_start(
        &self,
        step_run_id: &str,
        cap: i64,
        currency: &str,
    ) -> Result<Option<CapBreach>, StoreError> {
        step_breach_before_start(&self.conn, step_run_id, cap, currency)
    }
}

// ------------------------------------------------------------------ story 4.3
//
// Budget asks and schedule resume, by you only (AD-8, AD-9, AD-15, AD-28;
// RULE-11): a person answers a Budget ask with Leave stopped or Raise once;
// a raise holds for the breach's exact scope, key and period; after it, a
// second breach of the same attempt stops it.

/// A person's Raise once, as recorded (never changed, never deleted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetRaiseRow {
    pub id: String,
    pub item_id: String,
    pub run_id: String,
    pub scope: CapScope,
    pub scope_key: String,
    pub period: String,
    pub cap_micro: i64,
    pub raised_to_micro: i64,
    pub currency: String,
    /// The person, as the Actor's JSON.
    pub raised_by: String,
    pub created_at: String,
}

/// A person's answer to a Budget ask, which only
/// [`crate::Writer::leave_stopped`] and [`crate::Writer::raise_once`] send
/// (crate-private: no other caller can build one).
pub(crate) enum BudgetAnswer {
    Leave {
        item_id: String,
    },
    Raise {
        item_id: String,
        raise_to_micro: i64,
        /// Story 4.31 (DR-327): the amount typed a second time.
        retyped: Option<i64>,
    },
}

/// The breach row of an attempt, if it waited at its budget before.
fn breach_of_attempt(
    tx: &Transaction,
    step_run_id: &str,
) -> Result<Option<BudgetBreachRow>, StoreError> {
    Ok(tx
        .query_row(
            &format!("{BREACH_SELECT} WHERE step_run_id = ?1 ORDER BY created_at, rowid LIMIT 1"),
            params![step_run_id],
            breach_row,
        )
        .optional()?)
}

const BREACH_SELECT: &str =
    "SELECT id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro,
        reservation_micro, cap_micro, currency, created_at, unit,
        (SELECT r.source_id FROM runs r WHERE r.id = budget_breaches.run_id AND r.kind = 'load')
     FROM budget_breaches";

fn breach_row(r: &rusqlite::Row) -> rusqlite::Result<BudgetBreachRow> {
    Ok(BudgetBreachRow {
        id: r.get(0)?,
        run_id: r.get(1)?,
        step_run_id: r.get(2)?,
        item_id: r.get(3)?,
        scope: r.get(4)?,
        scope_key: r.get(5)?,
        period: r.get(6)?,
        spend_micro: r.get(7)?,
        reservation_micro: r.get(8)?,
        cap_micro: r.get(9)?,
        currency: r.get(10)?,
        created_at: r.get(11)?,
        unit: {
            let unit: String = r.get(12)?;
            CapUnit::parse(&unit).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    12,
                    rusqlite::types::Type::Text,
                    format!("a budget breach has the unknown unit `{unit}`").into(),
                )
            })?
        },
        load_source: r.get(13)?,
    })
}

/// Whether the breach `breach_id` was one the cap could not check (its
/// `budget.breached` entry says so; the row has no column for it).
fn unchecked(tx: &Connection, breach_id: &str) -> Result<bool, StoreError> {
    let flags: Vec<Option<bool>> = {
        let mut st = tx.prepare(
            "SELECT json_extract(args, '$.unchecked') FROM audit_log
             WHERE action = 'budget.breached' AND target = ?1",
        )?;
        st.query_map(params![breach_id], |r| r.get::<_, Option<bool>>(0))?
            .collect::<Result<_, _>>()?
    };
    // No entry, or one that does not say: the safe side.
    Ok(flags.is_empty() || flags.iter().any(|f| *f != Some(false)))
}

fn only_a_person(actor: &Actor, what: &str) -> Result<(), StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person {what} (AD-15, AD-28); {} cannot",
            actor.describe()
        )));
    }
    Ok(())
}

/// The open Budget ask `item_id` a person answers, or why not.
fn open_ask(tx: &Connection, item_id: &str) -> Result<crate::InboxItemRow, StoreError> {
    let Some(item) = crate::item_of(tx, item_id)? else {
        return Err(refused(format!("there is no Inbox item {item_id}")));
    };
    if let Some(words) = crate::closed_words(&item) {
        return Err(refused(words));
    }
    if item.kind != InboxKind::BudgetAsk {
        return Err(refused(format!(
            "Inbox item {item_id} is a {}, not a Budget ask",
            item.kind.title()
        )));
    }
    if item.status != "open" {
        return Err(refused(format!(
            "Inbox item {item_id} was resolved already (`{}`); a Budget ask is answered once",
            item.decision.map(Decision::as_str).unwrap_or("?")
        )));
    }
    Ok(item)
}

/// Marks the ask resolved with `decision` by `actor`: its `inbox.resolved`
/// entry.
fn resolve_ask(
    tx: &Transaction,
    actor: &Actor,
    item: &crate::InboxItemRow,
    decision: Decision,
    now: &str,
) -> Result<Entry, StoreError> {
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let n = tx.execute(
        "UPDATE inbox_items SET status = 'resolved', decision = ?2, resolved_by = ?3, resolved_at = ?4 WHERE id = ?1 AND status = 'open'",
        params![item.id, decision.as_str(), by, now],
    )?;
    if n != 1 {
        return Err(refused(format!("Inbox item {} is no longer open", item.id)));
    }
    Ok((
        "inbox.resolved".into(),
        item.id.clone(),
        Some(json!({
            "decision": decision.as_str(),
            "kind": item.kind.as_str(),
            "note_sha256": serde_json::Value::Null,
            "step_run_id": item.step_run_id,
            "taint": flag(item.taint),
        })),
    ))
}

/// Leave stopped: the ask resolved; its attempts keep waiting and the
/// schedules it paused stay paused. A person only.
pub(crate) fn leave(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    only_a_person(actor, "answers a Budget ask")?;
    let item = open_ask(tx, item_id)?;
    resolve_ask(tx, actor, &item, Decision::LeaveStopped, now)
}

/// What a Raise once of `item_id` to `raise_to_micro` (typed a second time
/// as `retyped`) would act on, or why it is refused: the ask, its breaches
/// (oldest first) and their scope. Reads only.
fn raise_checks(
    tx: &Connection,
    item_id: &str,
    raise_to_micro: i64,
    retyped: Option<i64>,
) -> Result<(crate::InboxItemRow, Vec<BudgetBreachRow>, CapScope), StoreError> {
    let item = open_ask(tx, item_id)?;
    let raised: Option<String> = tx
        .query_row(
            "SELECT id FROM budget_raises WHERE item_id = ?1",
            params![item_id],
            |r| r.get(0),
        )
        .optional()?;
    if raised.is_some() {
        return Err(refused(format!(
            "Inbox item {item_id} had its one Raise once already"
        )));
    }
    let breaches: Vec<BudgetBreachRow> = {
        let mut st = tx.prepare(&format!(
            "{BREACH_SELECT} WHERE item_id = ?1 ORDER BY created_at, rowid"
        ))?;
        st.query_map(params![item_id], breach_row)?
            .collect::<Result<_, _>>()?
    };
    let Some(first) = breaches.first() else {
        return Err(refused(format!(
            "Inbox item {item_id} records no breach, so there is no cap to raise"
        )));
    };
    let scope = CapScope::parse(&first.scope).ok_or_else(|| {
        refused(format!(
            "the breach has the unknown scope `{}`",
            first.scope
        ))
    })?;
    // Story 4.31 (conservative; owner question): a run's call or step
    // count cap is raised in the workflow's file, never once.
    if first.unit == CapUnit::Count {
        return Err(refused(format!(
            "a {} count cap cannot be raised once: raise `caps.{}` in the workflow's file (it applies to runs started after the change), or leave the run stopped",
            scope.words(),
            count_key(scope)
        )));
    }
    if scope == CapScope::Call {
        return Err(refused(
            "a call cap cannot be raised once: it has no period, so the raise would never end"
                .into(),
        ));
    }
    // Story 4.15 (conservative; owner question): a chain's cap is raised in
    // company.yaml (`max_chain_spend`), never once.
    if scope == CapScope::Chain {
        return Err(refused(
            "a chain cap cannot be raised once: raise `max_chain_spend` in company.yaml, or leave the run stopped"
                .into(),
        ));
    }
    let own = first
        .load_source
        .as_deref()
        .and_then(|source| load_cap_words(scope, &first.scope_key, source));
    if let Some(words) = own {
        return Err(refused(words));
    }
    for b in &breaches {
        if unchecked(tx, &b.id)? {
            return Err(refused(format!(
                "the {} cap could not be checked, so it cannot be raised; it stays refused until the spend in it can be checked",
                scope.words()
            )));
        }
    }
    let cur = &first.currency;
    if raise_to_micro <= first.cap_micro {
        return Err(refused(format!(
            "Raise once raises the cap: {cur} {} is not above the cap of {cur} {}",
            units(raise_to_micro),
            units(first.cap_micro)
        )));
    }
    // Story 4.31 (DR-327; owner, 2026-12-13): a raise larger than the cap
    // it replaces (every raise: an amount at or under it was refused just
    // above) needs its amount typed a second time, and the two must match.
    match retyped {
        None => {
            return Err(refused(format!(
                "a Raise once to {cur} {} lifts the cap of {cur} {}, so the amount must be typed a second time to confirm it, and it was not",
                units(raise_to_micro),
                units(first.cap_micro)
            )));
        }
        Some(again) if again != raise_to_micro => {
            return Err(refused(format!(
                "the amount was typed as {cur} {} and then as {cur} {}; a Raise once is taken only when both are typed the same",
                units(raise_to_micro),
                units(again)
            )));
        }
        Some(_) => {}
    }
    // Review: a shared ask's raise admits every waiting attempt's stopped
    // call: the largest spend plus the sum of the waiting reservations.
    let mut waiting = 0i64;
    let mut reserved = 0i64;
    let mut spend = 0i64;
    let load = first.load_source.is_some();
    for b in &breaches {
        spend = spend.max(b.spend_micro);
        if load {
            // Story 12.25: an ended load waits for nothing, and the next one
            // makes one call at a time.
            reserved = reserved.max(b.reservation_micro);
            continue;
        }
        let w = tx.query_row(
            "SELECT count(*) FROM step_runs WHERE id = ?1 AND status = 'waiting_human'",
            params![b.step_run_id],
            |r| r.get::<_, i64>(0),
        )?;
        if w > 0 {
            waiting += w;
            reserved = reserved
                .checked_add(b.reservation_micro)
                .ok_or_else(|| refused("the stopped calls' sum does not fit".into()))?;
        }
    }
    let needed = spend
        .checked_add(reserved)
        .ok_or_else(|| refused("the stopped calls' sum does not fit".into()))?;
    if load && raise_to_micro < needed {
        return Err(refused(format!(
            "a raise to {cur} {} does not admit the call that was stopped: {cur} {} is needed (what is settled or reserved there plus that call)",
            units(raise_to_micro),
            units(needed)
        )));
    }
    if raise_to_micro < needed {
        return Err(refused(format!(
            "a raise to {cur} {} does not admit the stopped call of every waiting attempt: {cur} {needed_u} is needed (what is settled or reserved there plus each waiting attempt's stopped call)",
            units(raise_to_micro),
            needed_u = units(needed)
        )));
    }
    if waiting == 0 && !load {
        return Err(refused(format!(
            "no attempt waits on Inbox item {item_id}, so a raise has nothing to let go on"
        )));
    }
    Ok((item, breaches, scope))
}

/// Raise once: the ask resolved, one raise for its breach's scope, key and
/// period, and every attempt linked to it that still waits goes `running`
/// (AD-8's Human edge). A person only; every refusal writes nothing.
pub(crate) fn raise(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    raise_to_micro: i64,
    retyped: Option<i64>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    only_a_person(actor, "raises a cap")?;
    let (item, breaches, scope) = raise_checks(tx, item_id, raise_to_micro, retyped)?;
    let first = &breaches[0];
    let cur = &first.currency;
    let mut moved = Vec::new();
    for b in &breaches {
        let n = tx.execute(
            "UPDATE step_runs SET status = 'running', updated_at = ?2 WHERE id = ?1 AND status = 'waiting_human'",
            params![b.step_run_id, now],
        )?;
        if n == 1 && !moved.contains(&b.step_run_id) {
            moved.push(b.step_run_id.clone());
        }
    }
    if moved.is_empty() && first.load_source.is_none() {
        return Err(refused(format!(
            "no attempt waits on Inbox item {item_id}, so a raise has nothing to let go on"
        )));
    }
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let raise_id = new_id();
    tx.execute(
        "INSERT INTO budget_raises (id, item_id, run_id, scope, scope_key, period, cap_micro, raised_to_micro, currency, raised_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            raise_id,
            item_id,
            first.run_id,
            scope.as_str(),
            first.scope_key,
            first.period,
            first.cap_micro,
            raise_to_micro,
            cur,
            by,
            now
        ],
    )?;
    let raised_entry = (
        "budget.raised".to_string(),
        raise_id,
        Some(json!({
            "cap_micro": first.cap_micro,
            "currency": cur,
            "item": item_id,
            "key": first.scope_key,
            "period": first.period,
            "raised_to_micro": raise_to_micro,
            "run_id": first.run_id,
            "scope": scope.as_str(),
            "steps": moved,
        })),
    );
    let resolved = resolve_ask(tx, actor, &item, Decision::RaiseOnce, now)?;
    Ok(vec![raised_entry, resolved])
}

/// The writer's apply of a [`BudgetAnswer`], in its own transaction with
/// its audit entries.
pub(crate) fn apply_answer(
    conn: &mut Connection,
    actor: &Actor,
    answer: &BudgetAnswer,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let entries = match answer {
        BudgetAnswer::Leave { item_id } => vec![leave(&tx, actor, item_id, &now)?],
        BudgetAnswer::Raise {
            item_id,
            raise_to_micro,
            retyped,
        } => raise(&tx, actor, item_id, *raise_to_micro, *retyped, &now)?,
    };
    for (action, target, args) in &entries {
        crate::audit::append(&tx, actor, action, target, "ok", args.as_ref(), &now)?;
    }
    tx.commit()?;
    Ok(())
}

/// [`crate::WriteCommand::StopAtBudgetAgain`] (owner decision (a)): the
/// attempt's second breach after its Budget ask was answered: nothing is
/// called, the attempt `failed` with its Failure item, and the affected
/// schedules go `paused:budget`. Engine only. The run is the engine's to
/// finish (a branch fails as a branch).
pub(crate) fn stop_again(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    breach: &CapBreach,
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app's engine stops a step at its budget (AD-28); {} cannot",
            actor.describe()
        )));
    }
    if item.kind != InboxKind::Failure || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a second breach raises a Failure item on its own attempt, with no payload".into(),
        ));
    }
    let Some(first) = breach_of_attempt(tx, step_run_id)? else {
        return Err(refused(format!(
            "step run {step_run_id} never waited at its budget, so this is its first breach: it raises a Budget ask"
        )));
    };
    let asked = crate::item_of(tx, &first.item_id)?;
    if asked.as_ref().is_none_or(|i| i.status != "resolved") {
        return Err(refused(format!(
            "the Budget ask {} of step run {step_run_id} is not answered yet",
            first.item_id
        )));
    }
    end_at_budget(tx, step_run_id, breach, item, Some(&first.id), now)
}

/// [`crate::WriteCommand::StopAtBudget`] (story 5.9): the attempt's first
/// breach, of a cap of a seat that stops there: as [`stop_again`], with no
/// Budget ask before it. Engine only, and only at a seat's own cap.
pub(crate) fn stop(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    breach: &CapBreach,
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app's engine stops a step at its budget (AD-28); {} cannot",
            actor.describe()
        )));
    }
    if item.kind != InboxKind::Failure || item.payload.is_some() || item.max_returns.is_some() {
        return Err(refused(
            "a seat that stops at its cap raises a Failure item on its own attempt, with no payload"
                .into(),
        ));
    }
    if !matches!(
        breach.scope,
        CapScope::SeatRun | CapScope::SeatWeek | CapScope::SeatMonth
    ) {
        return Err(refused(format!(
            "only a seat's own cap stops a step without asking; the {} asks",
            breach.cap_words()
        )));
    }
    if breach_of_attempt(tx, step_run_id)?.is_some() {
        return Err(refused(format!(
            "step run {step_run_id} waited at its budget before, so this is its second breach"
        )));
    }
    end_at_budget(tx, step_run_id, breach, item, None, now)
}

/// Ends a `running` attempt at its budget with its Failure item and pauses
/// the schedules the cap covers. `first`: the breach its answered Budget
/// ask was for, on a second one.
fn end_at_budget(
    tx: &Transaction,
    step_run_id: &str,
    breach: &CapBreach,
    item: &NewInboxItem,
    first: Option<&str>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let step = crate::step_of(tx, step_run_id)?;
    crate::require(&step, &[StepStatus::Running], "stops at its budget")?;
    crate::finish_step(tx, step_run_id, "failed", &None, now)?;
    let attempt = crate::step_of(tx, step_run_id)?;
    let mut entries = vec![(
        "step.finished".to_string(),
        step_run_id.to_string(),
        Some(json!({"output_sha256": serde_json::Value::Null, "status": "failed"})),
    )];
    entries.push(create_item_with(tx, &attempt, item, None, now)?);
    entries.push((
        "budget.breached".into(),
        first.unwrap_or(step_run_id).to_string(),
        Some(json!({
            "again": first.is_some(),
            "cap_micro": breach.cap_micro,
            "currency": breach.currency,
            "item": item.id,
            "key": breach.scope_key,
            "period": breach.period,
            "reservation_micro": breach.reservation_micro,
            "scope": breach.scope.as_str(),
            "spend_micro": breach.spend_micro,
            "step_run_id": step_run_id,
            "unchecked": matches!(breach.kind, BreachKind::Unchecked(_)),
            "unit": breach.unit.as_str(),
        })),
    ));
    entries.extend(pause_triggers(tx, breach, now)?);
    Ok(entries)
}

impl Reader {
    /// Story 4.3: whether a person's Raise once of `item_id` to
    /// `raise_to_micro`, typed a second time as `retyped` (story 4.31,
    /// DR-327), would be taken now (the writer checks again): `Ok`, or its
    /// refusal in the writer's words. Reads only.
    pub fn check_raise_once(
        &self,
        item_id: &str,
        raise_to_micro: i64,
        retyped: Option<i64>,
    ) -> Result<(), StoreError> {
        raise_checks(&self.conn, item_id, raise_to_micro, retyped).map(|_| ())
    }

    /// Every Raise once, oldest first.
    pub fn budget_raises(&self) -> Result<Vec<BudgetRaiseRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, item_id, run_id, scope, scope_key, period, cap_micro, raised_to_micro,
                    currency, raised_by, created_at
             FROM budget_raises ORDER BY created_at, rowid",
        )?;
        type Raw = (
            String,
            String,
            String,
            String,
            String,
            String,
            i64,
            i64,
            String,
            String,
            String,
        );
        let rows: Vec<Raw> = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(
                |(id, item_id, run_id, scope, scope_key, period, cap, raised, currency, by, at)| {
                    let scope = CapScope::parse(&scope).ok_or_else(|| {
                        StoreError::Invalid(format!(
                            "a budget raise has the unknown scope `{scope}`"
                        ))
                    })?;
                    Ok(BudgetRaiseRow {
                        id,
                        item_id,
                        run_id,
                        scope,
                        scope_key,
                        period,
                        cap_micro: cap,
                        raised_to_micro: raised,
                        currency,
                        raised_by: by,
                        created_at: at,
                    })
                },
            )
            .collect()
    }
}
