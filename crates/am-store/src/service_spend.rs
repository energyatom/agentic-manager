//! What paid services cost (story 12.25; AD-7, AD-9, AD-39): the writer
//! side of `service_spend` (migration 0058), beside the ledger, which holds
//! model calls alone.
//!
//! A use is reserved at the most it can cost, against every cap a model
//! call meets ([`crate::budget::check_call`]); marked sent just before its
//! request; and settled once. What a service reports is untrusted: units
//! above the reservation settle at the reservation, with the excess in its
//! own columns, and a report that is missing or no amount of money settles
//! at the reservation. A use never sent is released at 0. Whatever ends a
//! load closes its open uses in the same transaction ([`close_run`]), so no
//! ended load holds a reservation.
//!
//! Its audit entries hold ids, units, amounts, the currency and the rate
//! snapshot, never a word of the service's.

use am_domain::Actor;
use am_domain::money::{Money, Rate, ServicePrice, service_cost, units as amount};
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::json;

use crate::budget::{self, CallCaps, CapBreach, refused};
use crate::sources::{self, LOAD_STEP};
use crate::{Entry, NewInboxItem, SpendRow, StepStatus, StoreError};

/// The most one use may cost, in micro-units of either currency: a billion;
/// and the most units a report may name. A reservation of more is refused
/// and a report of more is no report, which keeps the sums over the rows
/// far from overflowing.
const USE_MAX_MICRO: i64 = 1_000_000_000_000_000;

/// One use of a paid service, as the engine reserves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewServiceCall {
    pub id: String,
    pub step_run_id: String,
    /// The seat whose budget a load spends: its Source's owner. `None` for
    /// a workflow's step, whose seat is in the journal.
    pub load_seat: Option<String>,
    /// The Account's id, which is also its `services` entry's.
    pub service_id: String,
    pub unit: String,
    /// The most it can use.
    pub units: u64,
    pub price: ServicePrice,
    pub rate: Rate,
    /// The seat's team.
    pub team: String,
    /// The Monday of the budget week (`YYYY-MM-DD`); the month is in `caps`.
    pub week: String,
    pub caps: CallCaps,
}

/// The writes of a paid service's use. The app's engine only.
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceCommand {
    /// Refused with [`StoreError::OverCap`] when a cap would be passed.
    Reserve(Box<NewServiceCall>),
    /// Just before the request goes out.
    Sent { id: String },
    /// `units`: what the service says it used; `None` when it said nothing
    /// that can be read.
    Settle { id: String, units: Option<u64> },
    /// It was never sent.
    Release { id: String },
    /// Ends a running load whose next use would pass a cap: the load
    /// `failed`, its Budget ask (the open one of another load for the same
    /// cap, when there is one), the breach and the paused schedules, in one
    /// transaction.
    EndAtBudget {
        run_id: String,
        step_run_id: String,
        output: String,
        breach: Box<CapBreach>,
        item: Box<NewInboxItem>,
    },
}

/// The service side of a [`SpendRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceUse {
    /// `None` for a step's tool call.
    pub source_id: Option<String>,
    pub service_id: String,
    pub unit: String,
    /// What it reported; what was reserved while it is open, or when it
    /// reported nothing that can be read.
    pub units: i64,
    /// The part of the row's settled amounts above its reservation.
    pub excess_micro_usd: i64,
    pub excess_micro_company: i64,
}

pub(crate) fn apply(
    tx: &Transaction,
    actor: &Actor,
    cmd: &ServiceCommand,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app's engine pays for a service; {} cannot",
            actor.describe()
        )));
    }
    match cmd {
        ServiceCommand::Reserve(new) => reserve(tx, actor, new, now),
        ServiceCommand::Sent { id } => {
            let open = open_use(tx, id)?;
            if open.sent {
                return Err(refused(format!("service call {id} was sent already")));
            }
            tx.execute(
                "UPDATE service_spend SET sent = 'yes' WHERE id = ?1",
                params![id],
            )?;
            Ok(vec![(
                "service_call.sent".into(),
                id.clone(),
                Some(json!({"run_id": open.run_id})),
            )])
        }
        ServiceCommand::Settle { id, units } => {
            let open = open_use(tx, id)?;
            if !open.sent {
                return Err(refused(format!(
                    "service call {id} was never sent, so it is released, not settled"
                )));
            }
            settle(tx, actor, &open, *units, now)
        }
        ServiceCommand::Release { id } => {
            let open = open_use(tx, id)?;
            if open.sent {
                return Err(refused(format!(
                    "service call {id} was sent, so it may have cost: it is settled, not released"
                )));
            }
            Ok(vec![release(tx, &open, now)?])
        }
        ServiceCommand::EndAtBudget {
            run_id,
            step_run_id,
            output,
            breach,
            item,
        } => {
            let source: String = tx
                .query_row(
                    "SELECT source_id FROM runs WHERE id = ?1 AND kind = 'load'",
                    params![run_id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| refused(format!("run {run_id} is not a load run")))?;
            sources::running_load(tx, run_id, &source)?;
            let step = crate::step_of(tx, step_run_id)?;
            if step.run_id != *run_id || step.step_key != LOAD_STEP {
                return Err(refused(format!(
                    "step run {step_run_id} is not the step of load {run_id}"
                )));
            }
            let mut entries = close_run(tx, actor, run_id, now)?;
            entries.extend(budget::end_load(
                tx, &step, &source, breach, item, output, now,
            )?);
            Ok(entries)
        }
    }
}

fn reserve(
    tx: &Transaction,
    actor: &Actor,
    new: &NewServiceCall,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let step = crate::step_of(tx, &new.step_run_id)?;
    crate::require(&step, &[StepStatus::Running], "reserves a service call")?;
    let (kind, source, workflow, origin): (String, Option<String>, String, String) = tx.query_row(
        "SELECT kind, source_id, workflow, origin FROM runs WHERE id = ?1",
        params![step.run_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let journaled: Option<String> = tx.query_row(
        "SELECT seat FROM step_runs WHERE id = ?1",
        params![step.id],
        |r| r.get(0),
    )?;
    let seat = match (kind == "load", &new.load_seat, journaled) {
        (true, Some(seat), _) => seat.clone(),
        (false, None, Some(seat)) => seat,
        (true, None, _) => {
            return Err(refused("a load's service call names its owner seat".into()));
        }
        (false, _, _) => {
            return Err(refused(
                "a step's service call is its own seat's, as the journal has it".into(),
            ));
        }
    };
    crate::stop_flag::refuse_unless_a_persons(tx, &origin)?;
    let currency = &new.rate.currency;
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(refused(format!(
            "the currency `{currency}` is not a three-letter ISO 4217 code in capitals"
        )));
    }
    if new
        .week
        .parse::<jiff::civil::Date>()
        .map_or(true, |d| d.to_string() != new.week)
    {
        return Err(refused(format!(
            "the budget week `{}` is not a date",
            new.week
        )));
    }
    if [&seat, &new.team, &new.service_id, &new.unit]
        .iter()
        .any(|s| s.trim().is_empty())
    {
        return Err(refused(
            "a service call names its seat, team, service and unit".into(),
        ));
    }
    let no_price = |why: String| refused(format!("the service call cannot be reserved: {why}"));
    if new.price.micro_usd_per_unit < 0 {
        return Err(no_price("its price is below 0".into()));
    }
    let money =
        service_cost(&new.price, &new.rate, new.units).map_err(|e| no_price(e.to_string()))?;
    if money.usd_micro.max(money.company_micro) > USE_MAX_MICRO {
        return Err(no_price("one call would cost more than a billion".into()));
    }
    let units = i64::try_from(new.units).map_err(|_| no_price("its units do not fit".into()))?;
    let passed = budget::check_call(
        tx,
        &step.id,
        new.load_seat.as_deref(),
        &new.caps,
        &new.week,
        &new.rate,
        (&money, new.price.local),
    )?;
    let chain = crate::chains::of(tx, &step.run_id)?.map(|c| c.chain_id);
    tx.execute(
        "INSERT INTO service_spend (id, kind, source_id, service_id, run_id, step_run_id, seat, team, workflow,
             chain_id, unit, units_reserved, micro_usd_per_unit, company_micro_per_usd, local, currency,
             rate_snapshot, prices_updated, week, month, reserved_micro_usd, reserved_micro_company,
             state, sent, created_at)
         VALUES (?1, 'service', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19,
             ?20, ?21, 'reserved', 'no', ?22)",
        params![
            new.id,
            source,
            new.service_id,
            step.run_id,
            step.id,
            seat,
            new.team,
            workflow,
            chain,
            new.unit,
            units,
            new.price.micro_usd_per_unit,
            new.rate.company_micro_per_usd,
            new.price.local,
            currency,
            new.rate.snapshot,
            new.rate.prices_updated,
            new.week,
            new.caps.month,
            money.usd_micro,
            money.company_micro,
            now
        ],
    )?;
    let mut entries: Vec<Entry> = vec![(
        "service_call.reserved".into(),
        new.id.clone(),
        Some(json!({
            "currency": currency,
            "rate_snapshot": new.rate.snapshot,
            "reserved_micro_company": money.company_micro,
            "reserved_micro_usd": money.usd_micro,
            "run_id": step.run_id,
            "service": new.service_id,
            "source": source,
            "step_run_id": step.id,
            "units": new.units,
        })),
    )];
    entries.extend(budget::record_alerts(
        tx,
        actor,
        &passed,
        currency,
        Some(&step.run_id),
        now,
    )?);
    Ok(entries)
}

/// A reservation not settled yet, with the terms it settles on.
struct OpenUse {
    id: String,
    run_id: String,
    source: Option<String>,
    service: String,
    sent: bool,
    price: ServicePrice,
    rate: Rate,
    reserved: Money,
}

const OPEN_SELECT: &str = "SELECT id, run_id, source_id, service_id, sent = 'yes', micro_usd_per_unit, local,
        currency, company_micro_per_usd, rate_snapshot, prices_updated, reserved_micro_usd, reserved_micro_company
     FROM service_spend WHERE state = 'reserved'";

fn open_row(r: &rusqlite::Row) -> rusqlite::Result<OpenUse> {
    Ok(OpenUse {
        id: r.get(0)?,
        run_id: r.get(1)?,
        source: r.get(2)?,
        service: r.get(3)?,
        sent: r.get(4)?,
        price: ServicePrice {
            micro_usd_per_unit: r.get(5)?,
            local: r.get(6)?,
        },
        rate: Rate {
            currency: r.get(7)?,
            company_micro_per_usd: r.get(8)?,
            snapshot: r.get(9)?,
            prices_updated: r.get(10)?,
        },
        reserved: Money {
            usd_micro: r.get(11)?,
            company_micro: r.get(12)?,
        },
    })
}

fn open_use(tx: &Transaction, id: &str) -> Result<OpenUse, StoreError> {
    tx.query_row(&format!("{OPEN_SELECT} AND id = ?1"), params![id], open_row)
        .optional()?
        .ok_or_else(|| {
            refused(format!(
                "service call {id} holds no open reservation (it is settled, or there is none)"
            ))
        })
}

fn settle(
    tx: &Transaction,
    actor: &Actor,
    open: &OpenUse,
    units: Option<u64>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let reported = units.and_then(|units| {
        let cost = service_cost(&open.price, &open.rate, units).ok()?;
        // The units too: they are summed, and may cost nothing.
        let units = i64::try_from(units).ok()?;
        let most = cost.usd_micro.max(cost.company_micro).max(units);
        (most <= USE_MAX_MICRO).then_some((units, cost))
    });
    let cost = reported.map_or(open.reserved, |(_, cost)| cost);
    let settled = Money {
        usd_micro: cost.usd_micro.min(open.reserved.usd_micro),
        company_micro: cost.company_micro.min(open.reserved.company_micro),
    };
    let excess = Money {
        usd_micro: cost.usd_micro - settled.usd_micro,
        company_micro: cost.company_micro - settled.company_micro,
    };
    let units = reported.map(|(units, _)| units);
    tx.execute(
        "UPDATE service_spend SET state = 'settled', ended_as = ?2, units_reported = ?3, settled_micro_usd = ?4,
             settled_micro_company = ?5, excess_micro_usd = ?6, excess_micro_company = ?7, settled_at = ?8
         WHERE id = ?1",
        params![
            open.id,
            if units.is_some() { "usage" } else { "reservation" },
            units,
            settled.usd_micro,
            settled.company_micro,
            excess.usd_micro,
            excess.company_micro,
            now
        ],
    )?;
    let mut entries: Vec<Entry> = vec![(
        "service_call.settled".into(),
        open.id.clone(),
        Some(json!({
            "at_reservation": units.is_none(),
            "currency": open.rate.currency,
            "excess_micro_company": excess.company_micro,
            "excess_micro_usd": excess.usd_micro,
            "run_id": open.run_id,
            "settled_micro_company": settled.company_micro,
            "settled_micro_usd": settled.usd_micro,
            "units": units,
        })),
    )];
    if excess.usd_micro > 0 || excess.company_micro > 0 {
        let with_excess: i64 = tx.query_row(
            "SELECT COUNT(*) FROM service_spend
             WHERE run_id = ?1 AND (excess_micro_usd > 0 OR excess_micro_company > 0)",
            params![open.run_id],
            |r| r.get(0),
        )?;
        // Said once a run, at its first.
        if with_excess == 1 {
            let notice = excess_notice(open, excess.company_micro);
            entries.push(crate::notice::raise(tx, actor, &notice, now)?);
        }
    }
    Ok(entries)
}

fn excess_notice(open: &OpenUse, excess: i64) -> crate::NewNotice {
    let id = crate::new_id();
    let currency = &open.rate.currency;
    let whose = match &open.source {
        Some(source) => format!("Source `{source}`"),
        None => "a paid tool".to_string(),
    };
    crate::NewNotice {
        detail: am_domain::UntrustedData::text(
            format!("notice:{id}"),
            format!("run: {}\nservice: {}", open.run_id, open.service),
        ),
        title: format!("{whose} cost more than was reserved for it"),
        body: format!(
            "The paid service `{}` says one call used more than the most it was expected to: {currency} {} above the {currency} {} reserved. The excess counts in every cap, and is shown apart in the costs. This is said once for each run.",
            open.service,
            amount(excess),
            amount(open.reserved.company_micro)
        ),
        kind: crate::NOTICE_BUDGET_ALERT.into(),
        id,
    }
}

fn release(tx: &Transaction, open: &OpenUse, now: &str) -> Result<Entry, StoreError> {
    tx.execute(
        "UPDATE service_spend SET state = 'settled', ended_as = 'released', settled_micro_usd = 0,
             settled_micro_company = 0, settled_at = ?2
         WHERE id = ?1",
        params![open.id, now],
    )?;
    Ok((
        "service_call.released".into(),
        open.id.clone(),
        Some(json!({"run_id": open.run_id})),
    ))
}

/// Closes what the ending run `run_id` left open: released when it was
/// never sent, else settled at its reservation.
pub(crate) fn close_run(
    tx: &Transaction,
    actor: &Actor,
    run_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let open: Vec<OpenUse> = {
        let mut st = tx.prepare(&format!("{OPEN_SELECT} AND run_id = ?1 ORDER BY rowid"))?;
        st.query_map(params![run_id], open_row)?
            .collect::<Result<_, _>>()?
    };
    let mut entries = Vec::new();
    for one in &open {
        if one.sent {
            entries.extend(settle(tx, actor, one, None, now)?);
        } else {
            entries.push(release(tx, one, now)?);
        }
    }
    Ok(entries)
}

/// A [`SpendRow`]'s place: its run's start, the run, the step, the attempt.
pub(crate) type SpendPlace = (String, i64, i64, i64);

/// Every service use but those released, as spend, each with its place
/// among the model calls'.
pub(crate) fn spend_rows(conn: &Connection) -> Result<Vec<(SpendPlace, SpendRow)>, StoreError> {
    let mut st = conn.prepare(
        "SELECT r.created_at, r.rowid, s.seq, s.attempt,
                p.id, p.run_id, p.workflow, p.step_run_id, s.step_key, p.seat, p.team, p.week, p.month, p.local,
                p.state, p.currency, p.reserved_micro_usd, p.settled_micro_usd + p.excess_micro_usd,
                p.reserved_micro_company, p.settled_micro_company + p.excess_micro_company,
                p.rate_snapshot, p.prices_updated, p.company_micro_per_usd, p.created_at, p.settled_at,
                p.source_id, p.service_id, p.unit, COALESCE(p.units_reported, p.units_reserved),
                p.excess_micro_usd, p.excess_micro_company
         FROM service_spend p
         JOIN step_runs s ON s.id = p.step_run_id
         JOIN runs r ON r.id = p.run_id
         WHERE p.ended_as IS NOT 'released'
         ORDER BY p.rowid",
    )?;
    let rows = st.query_map([], |r| {
        let place: SpendPlace = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        let row = SpendRow {
            model_call_id: r.get(4)?,
            run_id: r.get(5)?,
            workflow: r.get(6)?,
            step_run_id: r.get(7)?,
            step_key: r.get(8)?,
            attempt: place.3,
            seat: r.get(9)?,
            team: r.get(10)?,
            week: r.get(11)?,
            month: r.get(12)?,
            local: r.get(13)?,
            state: r.get(14)?,
            currency: r.get(15)?,
            reserved_micro_usd: r.get(16)?,
            settled_micro_usd: r.get(17)?,
            reserved_micro_company: r.get(18)?,
            settled_micro_company: r.get(19)?,
            rate_snapshot: r.get(20)?,
            prices_updated: r.get(21)?,
            company_micro_per_usd: r.get(22)?,
            input_tokens: None,
            output_tokens: None,
            created_at: r.get(23)?,
            settled_at: r.get(24)?,
            service: Some(ServiceUse {
                source_id: r.get(25)?,
                service_id: r.get(26)?,
                unit: r.get(27)?,
                units: r.get(28)?,
                excess_micro_usd: r.get(29)?,
                excess_micro_company: r.get(30)?,
            }),
        };
        Ok((place, row))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
