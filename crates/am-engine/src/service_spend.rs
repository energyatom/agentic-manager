//! A load's use of a paid service (story 12.25; AD-9, AD-39): the most a
//! page can use is reserved before it is asked for, marked sent just before
//! the request, and settled from what the service says it used, which is
//! untrusted. A reservation that would pass a cap ends the load with a
//! Budget ask, and nothing is called.

use am_domain::InboxKind;
use am_domain::Taint;
use am_domain::money::{ServicePrice, reported_units, units};
use am_domain::week::{budget_month, budget_week};
use am_store::{
    BreachKind, CapBreach, CapScope, NewInboxItem, NewServiceCall, ServiceCommand, Store,
    StoreError, WriteCommand,
};

use crate::run::RunMoney;
use crate::sources::system;

/// What a load of a Source pays with: the service's price, the seat whose
/// budget it spends, and every cap.
#[derive(Debug, Clone)]
pub struct PaidService {
    /// The Account's id.
    pub service_id: String,
    pub unit: String,
    pub price: ServicePrice,
    /// The Source's owner seat, and its team.
    pub seat: String,
    pub team: String,
    pub money: RunMoney,
}

/// The load that spends.
pub(crate) struct Load<'a> {
    pub(crate) store: &'a Store,
    pub(crate) run_id: &'a str,
    pub(crate) step_run_id: &'a str,
    pub(crate) source: &'a str,
}

/// A reservation, or the cap it would pass.
pub(crate) enum Reserved {
    Call(String),
    OverCap(Box<CapBreach>),
}

impl Load<'_> {
    fn exec(&self, cmd: ServiceCommand) -> Result<(), StoreError> {
        self.store
            .writer()
            .exec(system(), WriteCommand::Service(cmd))
    }

    pub(crate) fn reserve(&self, paid: &PaidService, most: u64) -> Result<Reserved, String> {
        let now = jiff::Timestamp::now();
        let money = &paid.money;
        let id = am_store::new_id();
        let workflow = format!("source:{}", self.source);
        let month = budget_month(now, &money.timezone);
        let new = NewServiceCall {
            id: id.clone(),
            step_run_id: self.step_run_id.into(),
            load_seat: Some(paid.seat.clone()),
            service_id: paid.service_id.clone(),
            unit: paid.unit.clone(),
            units: most,
            price: paid.price.clone(),
            rate: money.rate.clone(),
            team: paid.team.clone(),
            week: budget_week(now, &money.timezone, money.week_start).key(),
            caps: money.budgets.call_caps(&workflow, &paid.seat, month),
        };
        match self.exec(ServiceCommand::Reserve(Box::new(new))) {
            Ok(()) => Ok(Reserved::Call(id)),
            Err(StoreError::OverCap(breach)) => Ok(Reserved::OverCap(breach)),
            Err(e) => Err(format!("a paid page could not be reserved: {e}")),
        }
    }

    pub(crate) fn sent(&self, id: &str) -> Result<(), String> {
        self.exec(ServiceCommand::Sent { id: id.into() })
            .map_err(|e| format!("a paid page could not be marked as asked for: {e}"))
    }

    /// `used`: the service's own words.
    pub(crate) fn settle(&self, id: &str, used: Option<&str>) -> Result<(), String> {
        self.exec(ServiceCommand::Settle {
            id: id.into(),
            units: used.and_then(reported_units),
        })
        .map_err(|e| format!("what a paid page cost could not be recorded: {e}"))
    }

    /// Ends the load at `breach`; the id of the Budget ask a person
    /// answers, which another load may have raised. `failed`: the pages that
    /// could not be read, in the load's report and missing from it.
    pub(crate) fn end(
        &self,
        breach: Box<CapBreach>,
        failed: (usize, usize),
        output: String,
    ) -> Result<String, String> {
        let stays_active = self.stays_active(&breach)?;
        let item = NewInboxItem {
            id: am_store::new_id(),
            kind: InboxKind::BudgetAsk,
            payload: None,
            taint: Taint::Clean,
            title: format!("A load of Source `{}` stopped at its budget", self.source),
            body: ask_words(self.source, &breach, failed, stays_active),
            max_returns: None,
        };
        self.exec(ServiceCommand::EndAtBudget {
            run_id: self.run_id.into(),
            step_run_id: self.step_run_id.into(),
            output,
            breach,
            item: Box::new(item),
        })
        .map_err(|e| format!("the load could not be ended at its budget: {e}"))?;
        self.store
            .reader()
            .and_then(|r| r.budget_breaches(self.run_id))
            .map_err(|e| format!("the load's Budget ask cannot be read: {e}"))?
            .pop()
            .map(|b| b.item_id)
            .ok_or_else(|| "the load ended at its budget with no Budget ask".into())
    }

    /// Story 12.38 (DR-601 (2)): whether this Source has an active schedule
    /// that `breach`, of its seat's cap, does not pause.
    fn stays_active(&self, breach: &CapBreach) -> Result<bool, String> {
        let own = format!("source:{}", self.source);
        if !matches!(
            breach.scope,
            CapScope::SeatRun | CapScope::SeatWeek | CapScope::SeatMonth
        ) || breach.workflows.contains(&own)
        {
            return Ok(false);
        }
        let schedules = self
            .store
            .reader()
            .and_then(|r| r.schedules())
            .map_err(|e| format!("the Source's schedule cannot be read: {e}"))?;
        Ok(schedules
            .iter()
            .any(|s| s.workflow == own && s.state == "active"))
    }
}

/// What a seat's cap pauses (story 12.28), in a load's Budget ask and in a
/// step's.
pub(crate) const SEAT_PAUSED: &str = "The active schedules of the seat's workflows, and of its Sources that cost money or whose price cannot be decided, are paused (budget)";

/// What still goes on above a cap (story 12.38, AD-9), in a load's Budget
/// ask and in a step's.
pub(crate) const ONLY_FREE_HERE: &str =
    " Once spend is over the cap, only a use that costs nothing and runs on this Mac goes on.";

/// The Budget ask's words, as a step's has them. `stays_active`: the
/// Source's own schedule is not one that this breach pauses.
fn ask_words(
    source: &str,
    breach: &CapBreach,
    failed: (usize, usize),
    stays_active: bool,
) -> String {
    let cur = &breach.currency;
    let mut body = match &breach.kind {
        BreachKind::Over => format!(
            "The load of Source `{source}` stopped before its next paid page: the {} is {cur} {}, {cur} {} is already settled or reserved there, and this page would reserve {cur} {} more.",
            breach.cap_words(),
            units(breach.cap_micro),
            units(breach.spend_micro),
            units(breach.reservation_micro)
        ),
        BreachKind::Unchecked(why) => format!(
            "The load of Source `{source}` stopped before its next paid page: the {} of {cur} {} cannot be checked ({why}), and this page would reserve {cur} {}.",
            breach.cap_words(),
            units(breach.cap_micro),
            units(breach.reservation_micro)
        ),
    };
    if breach.kind == BreachKind::Over && breach.spend_micro > breach.cap_micro {
        body.push_str(&format!(
            " Spend is already {cur} {} over the cap.",
            units(breach.spend_micro.saturating_sub(breach.cap_micro))
        ));
    }
    body.push_str(" Nothing was called. A cap of 0 refuses a paid page.");
    if breach.kind == BreachKind::Over {
        body.push_str(ONLY_FREE_HERE);
    }
    body.push_str(&match breach.scope {
        CapScope::CompanyWeek => {
            " Every active schedule is paused (budget) until you resume it.".to_string()
        }
        CapScope::SeatRun | CapScope::SeatWeek | CapScope::SeatMonth => {
            format!(" {SEAT_PAUSED} until you resume them.")
        }
        _ => " This Source's active schedule is paused (budget) until you resume it.".to_string(),
    });
    if stays_active {
        body.push_str(" This Source's schedule stays active: its next loads are refused again, under this same ask, until the cap or its period changes.");
    }
    body.push_str(" The load has ended; the pages it had stored stay, and the next load goes on with the pages it had not asked for.");
    let (reported, missing) = failed;
    if reported > 0 {
        body.push_str(&format!(
            " {reported} of its pages could not be read: the load's report says why."
        ));
    }
    if missing > 0 {
        body.push_str(&format!(
            " {missing} of its pages could not be stored, nor written to the load's report."
        ));
    }
    body
}

/// Why a paid Source is not tested yet (AD-39: a test shows its cost before
/// it runs).
pub fn no_paid_test(source: &str) -> String {
    format!(
        "Source {source} reads through a service that costs money, so it cannot be tested in this version: a test must first show what it costs and ask you"
    )
}
