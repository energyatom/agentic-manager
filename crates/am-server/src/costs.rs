//! What the company spends (AD-9, AD-14; RULE-11), read only:
//!
//! - `GET /api/v1/budgets` (story 4.2): every configured cap's meter
//!   (settled and reserved against the cap) and every 80% alert, from the
//!   sums the writer checks reservations with; story 5.6: the company's
//!   week with or without a cap, and the Budget ask that stops it.
//! - `GET /api/v1/costs` (story 5.6): settled spend by seat, team, week and
//!   run, from the sums `agentic status` prints (`am_store::SpendSum`);
//!   story 12.25: paid services' calls in them, and by Source.
//!
//! Without a budget source, or with a config that does not load, refused
//! in words.

use am_api::{
    AmountDto, BudgetAlertDto, BudgetLineDto, BudgetsDto, CompanyAskDto, CompanyWeekDto, CostsDto,
    PeriodCostsDto, RunCostDto, SourceSpendDto, SpendDto, SpendLineDto,
};
use am_store::{Budgets, CapScope, SpendRow, SpendSum, StoreError, spend_by, spend_by_source};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::redacted;
use crate::runs::read;
use crate::state::AppState;

/// The caps, the company currency and the current budget week and month.
async fn periods(state: &AppState) -> Result<(Budgets, String, String, String), Box<Response>> {
    let Some(source) = state.budget_source() else {
        return Err(Box::new(envelope::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "no-budget-source",
            "this server has no project config to read the caps from, so it cannot show them",
            Some("open a project with `agentic serve --project <folder>`"),
        )));
    };
    // The config load reads files: off the executor, as the store read is.
    match tokio::task::spawn_blocking(move || source.budgets()).await {
        Ok(Ok(found)) => Ok(found),
        Ok(Err(why)) => Err(Box::new(envelope::error(
            StatusCode::CONFLICT,
            "config-unreadable",
            &format!("the caps cannot be shown: the project's config cannot be read: {why}"),
            Some("fix the project's config (`agentic validate`), then ask again"),
        ))),
        Err(_) => Err(Box::new(envelope::internal())),
    }
}

pub(crate) async fn budgets(State(state): State<AppState>) -> Response {
    let (budgets, currency, week, month) = match periods(&state).await {
        Ok(found) => found,
        Err(refused) => return *refused,
    };
    let read_out = read(&state, move |r| {
        let lines = r.budget_lines(&budgets, &currency, &week, &month)?;
        let company = r.company_week(&currency, &week)?;
        // With no company cap, no ask stops the company.
        let ask = match lines.iter().find(|l| l.scope == CapScope::CompanyWeek) {
            Some(line) => r.open_company_ask(&week, line.cap_micro)?,
            None => None,
        };
        Ok(BudgetsDto {
            caps: lines
                .into_iter()
                .map(|l| BudgetLineDto {
                    scope: l.scope.as_str().to_string(),
                    key: l.key,
                    period: l.period,
                    currency: l.currency,
                    settled_micro: l.settled_micro,
                    reserved_micro: l.reserved_micro,
                    cap_micro: l.cap_micro,
                    unchecked: l.unchecked,
                })
                .collect(),
            alerts: r
                .budget_alerts()?
                .into_iter()
                .map(|a| BudgetAlertDto {
                    scope: a.scope.as_str().to_string(),
                    key: a.key,
                    period: a.period,
                    currency: a.currency,
                    spend_micro: a.spend_micro,
                    cap_micro: a.cap_micro,
                    created_at: a.created_at,
                })
                .collect(),
            company_week: CompanyWeekDto {
                currency,
                settled_micro: company.settled_micro,
                reserved_micro: company.reserved_micro,
                settled_micro_usd: company.settled_micro_usd,
                reserved_micro_usd: company.reserved_micro_usd,
                unchecked: company.unchecked,
            },
            company_ask: ask.map(|a| CompanyAskDto {
                id: a.item_id,
                title: a.title,
                body: a.body,
            }),
            week,
        })
    })
    .await;
    match read_out {
        Ok(dto) => redacted::json(StatusCode::OK, &dto),
        Err(refused) => refused(),
    }
}

/// One that does not fit is refused, never cut.
fn fit(n: i128) -> Result<i64, StoreError> {
    i64::try_from(n).map_err(|_| StoreError::Invalid("a sum of spend does not fit".into()))
}

fn amounts(sums: &std::collections::BTreeMap<String, i128>) -> Result<Vec<AmountDto>, StoreError> {
    sums.iter()
        .map(|(currency, micro)| {
            Ok(AmountDto {
                currency: currency.clone(),
                micro: fit(*micro)?,
            })
        })
        .collect()
}

/// A sum as the API gives it.
fn spend(sum: &SpendSum) -> Result<SpendDto, StoreError> {
    Ok(SpendDto {
        company: amounts(&sum.company)?,
        unknown: sum.unknown,
        usd_micro: fit(sum.usd)?,
        input_tokens: fit(sum.input)?,
        output_tokens: fit(sum.output)?,
        millis: sum.millis.map(fit).transpose()?,
        calls: u32::try_from(sum.calls).unwrap_or(u32::MAX),
        service_calls: u32::try_from(sum.service_calls).unwrap_or(u32::MAX),
        local: sum.local(),
    })
}

fn lines(sums: Vec<(String, SpendSum)>) -> Result<Vec<SpendLineDto>, StoreError> {
    sums.into_iter()
        .map(|(key, sum)| {
            Ok(SpendLineDto {
                key,
                spend: spend(&sum)?,
            })
        })
        .collect()
}

fn period(rows: &[&SpendRow]) -> Result<PeriodCostsDto, StoreError> {
    Ok(PeriodCostsDto {
        total: spend(&SpendSum::settled(rows.iter().copied()))?,
        seats: lines(spend_by(rows.iter().copied(), |r| r.seat.clone()))?,
        teams: lines(spend_by(rows.iter().copied(), |r| r.team.clone()))?,
        sources: spend_by_source(rows.iter().copied())
            .into_iter()
            .map(|s| {
                Ok(SourceSpendDto {
                    units: fit(s.units)?,
                    spend: spend(&s.spend)?,
                    excess: amounts(&s.excess_company)?,
                    excess_micro_usd: fit(s.excess_usd)?,
                    source: s.source,
                    service: s.service,
                    unit: s.unit,
                })
            })
            .collect::<Result<_, StoreError>>()?,
    })
}

/// The row's budget month; a row from before months were recorded counts in
/// the month its week begins in.
fn month_of(row: &SpendRow) -> Option<&str> {
    row.month
        .as_deref()
        .or_else(|| row.week.as_deref().and_then(|w| w.get(..7)))
}

/// The most runs `GET /api/v1/costs` lists (story 5.38, DR-495): the newest;
/// the sums are over every run, and `runs_total` says how many there are.
const RUNS_LIMIT: usize = 100;

pub(crate) async fn costs(State(state): State<AppState>) -> Response {
    let (_, currency, week, month) = match periods(&state).await {
        Ok(found) => found,
        Err(refused) => return *refused,
    };
    let read_out = read(&state, move |r| {
        let rows = r.spend()?;
        let in_week: Vec<&SpendRow> = rows
            .iter()
            .filter(|r| r.week.as_deref() == Some(week.as_str()))
            .collect();
        let in_month: Vec<&SpendRow> = rows
            .iter()
            .filter(|r| month_of(r) == Some(month.as_str()))
            .collect();
        let mut by_run: std::collections::HashMap<&str, Vec<&SpendRow>> = Default::default();
        for row in &rows {
            by_run.entry(&row.run_id).or_default().push(row);
        }
        let all_runs = r.runs()?;
        let runs_total = u32::try_from(all_runs.len()).unwrap_or(u32::MAX);
        let runs = all_runs
            .into_iter()
            .take(RUNS_LIMIT)
            .map(|run| {
                let own = by_run.remove(run.id.as_str()).unwrap_or_default();
                Ok(RunCostDto {
                    spend: spend(&SpendSum::settled(own))?,
                    id: run.id,
                    workflow: run.workflow,
                    status: run.status,
                    created_at: run.created_at,
                })
            })
            .collect::<Result<_, StoreError>>()?;
        Ok(CostsDto {
            this_week: period(&in_week)?,
            this_month: period(&in_month)?,
            weeks: lines(spend_by(&rows, |r| r.week.clone()))?,
            runs,
            runs_total,
            reserved: spend(&SpendSum::reserved(&rows))?,
            currency,
            week,
            month,
        })
    })
    .await;
    match read_out {
        Ok(dto) => redacted::json(StatusCode::OK, &dto),
        Err(refused) => refused(),
    }
}
