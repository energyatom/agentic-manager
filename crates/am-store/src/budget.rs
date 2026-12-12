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
//! - The 80% alert is one record per (scope, key, period), never repeated.

use std::collections::BTreeMap;

use am_domain::money::{Money, Rate, units};
use am_domain::{Actor, InboxKind, StepStatus};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::json;

use crate::{Entry, NewInboxItem, Reader, StoreError, create_item_with, flag, new_id};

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
}

impl CapScope {
    /// Every scope, in the order the writer checks them.
    pub const ALL: [CapScope; 9] = [
        CapScope::Call,
        CapScope::Step,
        CapScope::Run,
        CapScope::SeatRun,
        CapScope::SeatWeek,
        CapScope::SeatMonth,
        CapScope::WorkflowWeek,
        CapScope::WorkflowMonth,
        CapScope::CompanyWeek,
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
        }
    }

    pub fn parse(word: &str) -> Option<CapScope> {
        CapScope::ALL.into_iter().find(|s| s.as_str() == word)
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
    pub seat_week: Option<i64>,
    pub seat_month: Option<i64>,
    pub workflow_week: Option<i64>,
    pub workflow_month: Option<i64>,
    pub company_week: Option<i64>,
    /// The workflows that use the call's seat: their schedules pause on a
    /// seat breach.
    pub seat_workflows: Vec<String>,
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
            seat_week: None,
            seat_month: None,
            workflow_week: None,
            workflow_month: None,
            company_week: None,
            seat_workflows: Vec::new(),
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

/// A workflow's caps (company-currency micro-units).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkflowCaps {
    pub per_run: Option<i64>,
    pub scheduled_per_run: Option<i64>,
    pub per_week: Option<i64>,
    pub per_month: Option<i64>,
}

/// A seat's caps and the workflows that use the seat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeatCaps {
    pub per_run: Option<i64>,
    pub per_week: Option<i64>,
    pub per_month: Option<i64>,
    pub workflows: Vec<String>,
}

/// Every configured cap of a project (the default: none).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Budgets {
    pub company_week: Option<i64>,
    pub workflows: BTreeMap<String, WorkflowCaps>,
    pub seats: BTreeMap<String, SeatCaps>,
}

impl Budgets {
    /// The caps a call of `seat` in a run of `workflow` reserves under, in
    /// `month`. Call and step have no config key yet: `None`.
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
            seat_week: st.per_week,
            seat_month: st.per_month,
            workflow_week: wf.per_week,
            workflow_month: wf.per_month,
            company_week: self.company_week,
            seat_workflows: st.workflows,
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
    if let Filter::CompanyWeek(week) = filter {
        let a: Sums = conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN currency = ?1 AND state = 'settled' THEN settled_micro_company ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN currency = ?1 AND state <> 'settled' THEN reserved_micro_company ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN currency IS NOT ?1 THEN 1 ELSE 0 END), 0)
             FROM assistant_spend WHERE week = ?2",
            params![currency, week],
            |r| {
                Ok(Sums {
                    settled: r.get(0)?,
                    reserved: r.get(1)?,
                    unchecked: r.get(2)?,
                })
            },
        )?;
        let add = |x: i64, y: i64| {
            x.checked_add(y)
                .ok_or_else(|| StoreError::Invalid("a scope's spend does not fit".into()))
        };
        out = Sums {
            settled: add(out.settled, a.settled)?,
            reserved: add(out.reserved, a.reserved)?,
            unchecked: add(out.unchecked, a.unchecked)?,
        };
    }
    Ok(out)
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

/// Checks `reservation` (company micro-units) of a call of `step_run_id`
/// against every capped scope, in order; the first breach refuses. On a
/// pass, the capped scopes (for the 80% alerts).
pub(crate) fn check_call(
    tx: &Transaction,
    step_run_id: &str,
    caps: &CallCaps,
    week: &str,
    rate: &Rate,
    reservation: i64,
) -> Result<Vec<Passed>, StoreError> {
    let a = attempt(tx, step_run_id)?;
    let month = caps.month.as_str();
    month_span(month)?;
    let run = a.run_id.as_str();
    let seat = a.seat.as_deref();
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
            caps.seat_run,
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
    let workflows = |scope: CapScope| -> Vec<String> {
        match scope {
            CapScope::CompanyWeek => Vec::new(),
            CapScope::SeatRun | CapScope::SeatWeek | CapScope::SeatMonth => {
                let mut w = caps.seat_workflows.clone();
                if !w.iter().any(|x| x == wf) {
                    w.push(wf.to_string());
                }
                w
            }
            _ => vec![wf.to_string()],
        }
    };
    check_scopes(tx, &scopes, &rate.currency, reservation, workflows)
}

/// Checks each scope in order: the first breach refuses; else the scopes
/// passed.
fn check_scopes(
    conn: &Connection,
    scopes: &[Scope],
    currency: &str,
    reservation: i64,
    workflows: impl Fn(CapScope) -> Vec<String>,
) -> Result<Vec<Passed>, StoreError> {
    let mut passed = Vec::new();
    for s in scopes {
        let breach = |spend: i64, kind: BreachKind| {
            StoreError::OverCap(Box::new(CapBreach {
                scope: s.scope,
                scope_key: s.key.clone(),
                period: s.period.clone(),
                spend_micro: spend,
                reservation_micro: reservation,
                cap_micro: s.cap,
                currency: currency.to_string(),
                kind,
                workflows: workflows(s.scope),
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
        if after > s.cap {
            return Err(breach(spend, BreachKind::Over));
        }
        if s.scope != CapScope::Call {
            passed.push(Passed {
                scope: s.scope,
                key: s.key.clone(),
                period: s.period.clone(),
                spend: after,
                cap: s.cap,
            });
        }
    }
    Ok(passed)
}

/// Records the 80% alert of each passed scope at or past 80% of its cap,
/// once per (scope, key, period); its `budget.alerted` entries.
pub(crate) fn record_alerts(
    tx: &Transaction,
    passed: &[Passed],
    currency: &str,
    run_id: Option<&str>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    for p in passed {
        let at_80 = i128::from(p.spend) * 5 >= i128::from(p.cap) * 4;
        if !at_80 || p.spend == 0 {
            continue;
        }
        let id = new_id();
        let n = tx.execute(
            "INSERT OR IGNORE INTO budget_alerts (id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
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
        }
    }
    Ok(entries)
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

/// [`crate::WriteCommand::PauseForBudget`]: the attempt waits on a Budget
/// ask (a new one, or the run's open one for the same scope, key and
/// period), the breach is recorded, and the affected `active` schedules go
/// `paused:budget`. Engine only.
pub(crate) fn pause(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    breach: &CapBreach,
    item: &NewInboxItem,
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
    let step = crate::step_of(tx, step_run_id)?;
    crate::require(&step, &[StepStatus::Running], "waits at its budget")?;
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
               AND i.status = 'open' AND i.kind = 'budget_ask'
             ORDER BY b.created_at LIMIT 1",
            params![
                step.run_id,
                breach.scope.as_str(),
                breach.scope_key,
                breach.period
            ],
            |r| r.get(0),
        )
        .optional()?;
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_human', updated_at = ?2 WHERE id = ?1",
        params![step_run_id, now],
    )?;
    let attempt = crate::step_of(tx, step_run_id)?;
    let mut entries = Vec::new();
    let item_id = match open {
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
    let breach_id = new_id();
    tx.execute(
        "INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            breach_id,
            step.run_id,
            step_run_id,
            item_id,
            breach.scope.as_str(),
            breach.scope_key,
            breach.period,
            breach.spend_micro,
            breach.reservation_micro,
            breach.cap_micro,
            breach.currency,
            now
        ],
    )?;
    entries.push((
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
            "step_run_id": step_run_id,
            "unchecked": matches!(breach.kind, BreachKind::Unchecked(_)),
        })),
    ));
    // The affected schedules: every active one for the company week, else
    // those of the breach's workflows. A person resumes them (story 4.3).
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
            id,
            Some(json!({"reason": "budget"})),
        ));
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
    let passed = check_scopes(tx, &scopes, currency, money.company_micro, |_| Vec::new())?;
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
    entries.extend(record_alerts(tx, &passed, currency, None, now)?);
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
                    "SELECT DISTINCT seat FROM step_runs WHERE run_id = ?1 AND seat IS NOT NULL ORDER BY seat",
                )?;
                st.query_map(params![run], |r| r.get(0))?
                    .collect::<Result<_, _>>()?
            };
            for seat in &seats {
                if let Some(cap) = budgets.seats.get(seat).and_then(|s| s.per_run) {
                    let f = Filter::SeatRun { seat, run };
                    line(CapScope::SeatRun, seat, run, cap, f)?;
                }
            }
        }
        Ok(lines)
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
        let mut st = self.conn.prepare(
            "SELECT id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro,
                    reservation_micro, cap_micro, currency, created_at
             FROM budget_breaches WHERE run_id = ?1 ORDER BY created_at, rowid",
        )?;
        let rows = st
            .query_map(params![run_id], |r| {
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
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
}
