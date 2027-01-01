//! A run's prices (epic 3 story 7; AD-9, AD-16; owner Q6, Q8).
//!
//! `agentic run` (and `agentic gate`'s continue) prices each step of the
//! plan once, when the plan is built from the snapshot the run pins:
//!
//! - **Local or cloud (Q8; review M5, decided by endpoint; story 2.6,
//!   DR-185):** a call on this Mac costs 0 in both currencies whatever the
//!   price file says: a reserved local Account (`local-lmstudio`,
//!   `local-ollama`), or an Account of this Mac's Accounts file whose
//!   endpoint, as [`crate::accounts::endpoint_of`] gives it for its
//!   provider and `base_url`, is a server on this Mac
//!   (`http://127.0.0.1:<port>`). An entry `endpoint_of` refuses (a
//!   `base_url` on an `anthropic` Account, say) is refused in its words.
//!   Where the server is decides, never the provider's name, and the run
//!   calls the endpoint it priced. Every other call is priced by the
//!   snapshot's `models/prices.yaml` under (the Account's provider, the
//!   model); one it does not price refuses the run before any row (row 13).
//!   An Accounts file with an error (an id listed twice, say) decides
//!   nothing: a seat on an Account that is not reserved is refused before
//!   any row.
//! - **The rate (Q6):** the company currency from `company.yaml` and its
//!   `rates:` entry (a USD company needs none: rate 1); the snapshot id is
//!   the price file's sha256, or `none` without one, and its `updated:`
//!   date goes with it. A run with a cloud call and no rate is refused
//!   before any row (row 14); a run of calls on this Mac needs none.
//! - **The week:** the company's timezone and `week_start`.
//!
//! No currency, timezone or price is written here: each comes from config.

use am_config::user_accounts::LoadedAccounts;
use am_config::{ConfigSnapshot, ModelRef, Severity, Source};
use am_domain::capability::AccountKind;
use am_domain::money::{CallPrice, NO_SNAPSHOT, Rate, ServicePrice};
use am_domain::redaction::shown_model;
use am_engine::run::RunMoney;
use jiff::civil::Weekday;

use crate::accounts::AccountEndpoint;
use crate::runtime::Places;

/// The base currency of every price (`models/prices.yaml` is in USD).
/// Story 3.12 (DR-184): the spike, which has no company, prices in it too.
pub(crate) const USD: &str = "USD";

/// One USD in micro-USD: a USD company's rate.
pub(crate) const ONE_USD: i64 = 1_000_000;

const PRICES_FILE: &str = "models/prices.yaml";

/// This Mac's Accounts (AD-17) with their findings, as the run reads them
/// for each seat's provider and endpoint, and the sha256 of the bytes they
/// were read from (story 2.6, DR-092: the run's pin); an absent file gives
/// none and no hash, so a seat on an Account it does not hold is refused by
/// [`locality`] in words.
pub(crate) fn this_macs_accounts(places: &Places) -> (LoadedAccounts, Option<String>) {
    let path = places.user.accounts_file();
    match std::fs::read(&path) {
        Ok(bytes) => (
            am_config::user_accounts::load_bytes(&path.display().to_string(), &bytes),
            Some(am_config::sha256_hex(&bytes)),
        ),
        // Not found, or not readable: the loader says which, in words.
        Err(_) => (am_config::user_accounts::load(&path), None),
    }
}

/// Where calls on an Account go, as a run plans them (story 2.6): the
/// reserved local Accounts, or one of this Mac's with its endpoint.
pub(crate) enum Place {
    /// `local-lmstudio` or `local-ollama`.
    Reserved,
    /// One of this Mac's Accounts, with the endpoint `endpoint_of` gives
    /// for the bytes the run read (DR-185).
    Listed {
        account: am_config::Account,
        endpoint: AccountEndpoint,
    },
}

impl Place {
    /// Whether its calls stay on this Mac (owner Q8; DR-185): a reserved
    /// Account, or an endpoint at `http://127.0.0.1:<port>`; decided by
    /// [`crate::accounts::endpoint_of`], never by the provider's name.
    pub(crate) fn local(&self) -> bool {
        match self {
            Place::Reserved => true,
            Place::Listed { endpoint, .. } => endpoint.loopback,
        }
    }
}

/// Where `model`'s Account is (owner Q8; DR-185): a reserved local
/// Account, or one of this Mac's Accounts with the endpoint
/// `endpoint_of` gives. A file with an error, an Account it does not
/// hold, or an endpoint `endpoint_of` refuses is refused in words naming
/// the seat, the Account and the fix.
pub(crate) fn locality(
    loaded: &LoadedAccounts,
    seat: &str,
    model: &ModelRef,
    not_done: &str,
) -> Result<Place, String> {
    let account = &model.account;
    if am_domain::reserved_local_account(account).is_some() {
        return Ok(Place::Reserved);
    }
    // Review M5: a file with an error decides nothing for an Account that
    // is not reserved (an id listed twice is never decided by first match).
    if let Some(first) = loaded
        .findings
        .iter()
        .find(|f| f.severity == Severity::Error)
    {
        return Err(format!(
            "the seat `{seat}` runs on the Account `{account}`, and this Mac's Accounts file has an error ({}:{}: {}), so whether its calls cost money cannot be decided (AD-9); fix the file (`agentic accounts list` shows its problems). {not_done}",
            first.file, first.line, first.message
        ));
    }
    let Some(a) = loaded.accounts.get(account) else {
        return Err(format!(
            "the seat `{seat}` runs on the Account `{account}`, which is not one of this Mac's Accounts, so whether its calls cost money cannot be known and they cannot be reserved (AD-9); add the Account on the Account card in Models & Costs, or choose another Account in seats/{seat}.md. {not_done}"
        ));
    };
    let endpoint = crate::accounts::endpoint_of(&a.provider, a.base_url.as_deref(), "base_url")
        .map_err(|why| {
            format!(
                "the seat `{seat}` runs on the Account `{account}`, whose entry in this Mac's Accounts file cannot be called: {why}. {not_done}"
            )
        })?;
    Ok(Place::Listed {
        account: a.clone(),
        endpoint,
    })
}

/// The price terms of `model` at `place`, the model of the seat `seat`
/// (owner Q8): 0 on this Mac, else the snapshot's price for (its Account's
/// provider, the model), or a refusal naming the seat, the Account, the
/// model and the fix.
pub(crate) fn price_at(
    snapshot: &ConfigSnapshot,
    place: &Place,
    seat: &str,
    model: &ModelRef,
    not_done: &str,
) -> Result<CallPrice, String> {
    if place.local() {
        return Ok(CallPrice::local());
    }
    let account = &model.account;
    let provider = match place {
        Place::Listed { account, .. } => account.provider.as_str(),
        Place::Reserved => "",
    };
    snapshot
        .prices()
        .models
        .iter()
        .find(|p| p.provider == provider && p.model == model.model)
        .map(|p| CallPrice {
            input_micro_usd_per_mtok: p.input_micros_per_mtok,
            output_micro_usd_per_mtok: p.output_micros_per_mtok,
            local: false,
        })
        .ok_or_else(|| {
            let (why, fix) = no_price(snapshot, provider, &model.model);
            format!(
                "the seat `{seat}` runs the model `{}` on the cloud Account `{account}` (provider `{provider}`), and {why}, so its calls cannot be reserved (AD-9); {fix}. {not_done}",
                shown_model(&model.model)
            )
        })
}

/// Why `snapshot` has no price for (`provider`, `model`), and the fix, for
/// a run's refusal and the Account probe's. Story 4.54 (DR-430): a project
/// with no price file (it has no sha256) is told so, and where to copy one
/// from.
pub(crate) fn no_price(snapshot: &ConfigSnapshot, provider: &str, model: &str) -> (String, String) {
    let entry = format!(
        "(`provider: {provider}`, `model: {}`, `input_usd_per_mtok` and `output_usd_per_mtok`, from the provider's price page)",
        shown_model(model)
    );
    if snapshot.prices().sha256.is_none() {
        (
            format!("{PRICES_FILE} is missing from this project"),
            format!(
                "copy templates/prices.yaml to {PRICES_FILE} and check that it prices the model {entry}"
            ),
        )
    } else {
        (
            format!("{PRICES_FILE} has no price for it"),
            format!("add it to {PRICES_FILE} {entry}"),
        )
    }
}

/// The run's money from `snapshot` (owner Q6, Q11): the company currency's
/// rate, the price file's snapshot id and date, and the company's timezone
/// and week start. `cloud_seat` is a seat whose calls cost money, if any:
/// then a company currency with no rate refuses the run.
/// `accounts`: this Mac's, for [`budgets`].
pub(crate) fn run_money(
    snapshot: &ConfigSnapshot,
    accounts: Option<&LoadedAccounts>,
    cloud_seat: Option<&str>,
    not_done: &str,
) -> Result<RunMoney, String> {
    let company = snapshot.company();
    let prices = snapshot.prices();
    let currency = company.currency.clone();
    let per_usd = company_per_usd(snapshot);
    if let (None, Some(seat)) = (per_usd, cloud_seat) {
        return Err(format!(
            "the company's currency is {currency}, and {PRICES_FILE} has no `rates` entry for it, so the cloud calls of the seat `{seat}` cannot be priced in {currency} (AD-9); add `rates:` with `- currency: {currency}` and `per_usd:` (how many {currency} one USD buys, and its date in `updated:`) to {PRICES_FILE}. {not_done}"
        ));
    }
    let timezone = jiff::tz::TimeZone::get(&company.timezone).map_err(|e| {
        format!(
            "the company's timezone `{}` cannot be used: {e}. {not_done}",
            company.timezone
        )
    })?;
    let week_start = weekday(&company.week_start).ok_or_else(|| {
        format!(
            "the company's `week_start` `{}` is not a day of the week. {not_done}",
            company.week_start
        )
    })?;
    Ok(RunMoney {
        rate: Rate {
            currency,
            company_micro_per_usd: per_usd,
            snapshot: prices
                .sha256
                .clone()
                .unwrap_or_else(|| NO_SNAPSHOT.to_string()),
            prices_updated: prices.updated.clone(),
        },
        timezone,
        week_start,
        budgets: budgets(snapshot, accounts),
    })
}

/// Company micro-units per USD, if the price file has the company
/// currency's rate (a USD company needs none).
fn company_per_usd(snapshot: &ConfigSnapshot) -> Option<i64> {
    let currency = &snapshot.company().currency;
    if currency == USD {
        return Some(ONE_USD);
    }
    snapshot
        .prices()
        .rates
        .iter()
        .find(|r| &r.currency == currency)
        .map(|r| r.micros_per_usd)
}

/// The unit and price of the service `source` reads through (story 12.25;
/// AD-9): `None` when it reads through no Account. The price is the
/// `services` entry with the Account's id in the project's price file; a
/// service on this Mac costs nothing and needs none. `Err`: it cannot be
/// decided, so nothing may be asked for.
pub(crate) fn service_price(
    snapshot: &ConfigSnapshot,
    loaded: &LoadedAccounts,
    source: &Source,
) -> Result<Option<(String, ServicePrice)>, String> {
    let Some(account) = &source.account else {
        return Ok(None);
    };
    let id = &source.id;
    if let Some(first) = loaded
        .findings
        .iter()
        .find(|f| f.severity == Severity::Error)
    {
        return Err(format!(
            "Source {id} reads through the Account `{account}`, and this Mac's Accounts file has an error ({}:{}: {}), so whether its pages cost money cannot be decided (AD-9); fix the file (`agentic accounts list` shows its problems)",
            first.file, first.line, first.message
        ));
    }
    let listed = loaded.accounts.get(account).ok_or_else(|| {
        format!(
            "Source {id} reads through the Account `{account}`, which is not one of this Mac's Accounts, so what its pages cost cannot be known (AD-9); add the Account on the Account card in Models & Costs, or change `account` in sources/{id}.yaml"
        )
    })?;
    if listed.kind != AccountKind::CrawlService {
        return Err(format!(
            "Source {id} reads through the Account `{account}`, which is no crawl service; change `account` in sources/{id}.yaml"
        ));
    }
    let local = listed
        .base_url
        .as_deref()
        .is_some_and(am_config::service_is_on_this_mac);
    let priced = snapshot.prices().services.iter().find(|s| &s.id == account);
    let (unit, micro_usd_per_unit) = match priced {
        Some(p) => (p.unit.clone(), if local { 0 } else { p.micros_per_unit }),
        None if local => ("unit".to_string(), 0),
        None => {
            return Err(format!(
                "Source {id} reads through the paid service `{account}`, and models/prices.yaml has no `services` entry for it, so its pages cannot be reserved (AD-9); add one (`id: {account}`, `unit` and `usd_per_unit`, from the service's price page)"
            ));
        }
    };
    if !local && company_per_usd(snapshot).is_none() {
        let currency = &snapshot.company().currency;
        return Err(format!(
            "the company's currency is {currency}, and models/prices.yaml has no `rates` entry for it, so what Source {id} costs through `{account}` cannot be reserved in {currency} (AD-9); add `rates:` with `- currency: {currency}` and `per_usd:` (how many {currency} one USD buys)"
        ));
    }
    Ok(Some((
        unit,
        ServicePrice {
            micro_usd_per_unit,
            local,
        },
    )))
}

/// Story 12.28 (owner, 2026-12-30, DR-554): whether `source` costs money, as
/// its loads are priced. One whose price cannot be decided does, and so does
/// every one that reads through an Account when `accounts` was not read.
fn is_paid(snapshot: &ConfigSnapshot, accounts: Option<&LoadedAccounts>, source: &Source) -> bool {
    let Some(accounts) = accounts else {
        return source.account.is_some();
    };
    match service_price(snapshot, accounts, source) {
        Ok(None) => false,
        Ok(Some((_, price))) => price.micro_usd_per_unit != 0,
        Err(_) => true,
    }
}

/// The seats a step runs: its `seat`, a fan-out's `seats`, a hand-off
/// review's `seat`.
pub(crate) fn step_seats(step: &am_config::Step) -> impl Iterator<Item = &String> {
    step.seat.iter().chain(step.seats.iter()).chain(
        step.handoff
            .iter()
            .filter_map(|h| h.review.as_ref().map(|r| &r.seat)),
    )
}

/// Story 4.2 (AD-9, RULE-11): every cap the snapshot declares: the company
/// week, each workflow's `caps:` and each seat's `budget:` with the
/// workflows that use the seat ([`step_seats`]). Story 12.25: a Source is
/// the workflow `source:<id>`, whose run cap is its `max_spend_per_load`;
/// one that costs money ([`is_paid`]) is among its owner seat's, so the
/// seat's cap pauses its schedule (story 12.28).
pub(crate) fn budgets(
    snapshot: &ConfigSnapshot,
    accounts: Option<&LoadedAccounts>,
) -> am_store::Budgets {
    let mut uses: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for (id, wf) in snapshot.workflows() {
        for step in &wf.steps {
            for seat in step_seats(step) {
                let list = uses.entry(seat.as_str()).or_default();
                if !list.contains(id) {
                    list.push(id.clone());
                }
            }
        }
    }
    let paid = |s: &&Source| is_paid(snapshot, accounts, s);
    for s in snapshot.sources().values().filter(paid) {
        uses.entry(s.owner_seat.as_str())
            .or_default()
            .push(format!("source:{}", s.id));
    }
    let loads = snapshot.sources().values().map(|s| {
        (
            format!("source:{}", s.id),
            am_store::WorkflowCaps {
                per_run: s.limits.max_spend_per_load,
                ..Default::default()
            },
        )
    });
    am_store::Budgets {
        company_week: snapshot.company().budget.as_ref().and_then(|b| b.per_week),
        // Story 4.31 (DR-324): every workflow, with or without `caps:`,
        // has its call and step count caps (the defaults when unset).
        workflows: snapshot
            .workflows()
            .iter()
            .map(|(id, wf)| {
                let c = wf.caps.clone().unwrap_or_default();
                (
                    id.clone(),
                    am_store::WorkflowCaps {
                        per_run: c.per_run,
                        scheduled_per_run: c.scheduled_per_run,
                        per_week: c.per_week,
                        per_month: c.per_month,
                        max_calls: i64::from(c.max_calls_per_run),
                        max_steps: i64::from(c.max_steps_per_run),
                    },
                )
            })
            .chain(loads)
            .collect(),
        seats: snapshot
            .seats()
            .iter()
            .filter_map(|(id, seat)| {
                seat.budget.as_ref().map(|b| {
                    (
                        id.clone(),
                        am_store::SeatCaps {
                            per_run: b.per_run,
                            per_week: b.per_week,
                            per_month: b.per_month,
                            workflows: uses.get(id.as_str()).cloned().unwrap_or_default(),
                            scheduled_per_run: b.scheduled_per_run,
                            stop_on_breach: b.on_breach == am_config::OnBreach::Stop,
                        },
                    )
                })
            })
            .collect(),
        chain: chain_cap(snapshot),
    }
}

/// Story 4.15 (AD-9, AD-44): `max_chain_spend`, or by default the lowest
/// workflow `scheduled_per_run` × `max_chain_depth` (owner question Q4: the
/// lowest, so a chain spends less); none when no workflow sets one.
fn chain_cap(snapshot: &ConfigSnapshot) -> Option<i64> {
    let company = snapshot.company();
    if let Some(cap) = company.max_chain_spend {
        return Some(cap);
    }
    snapshot
        .workflows()
        .values()
        .filter_map(|wf| wf.caps.as_ref().and_then(|c| c.scheduled_per_run))
        .min()
        .map(|cap| cap.saturating_mul(i64::from(company.max_chain_depth)))
}

/// Story 4.15 (owner answer (d) to PR 159, 2026-12-13; AD-9, AD-44): the
/// warning `agentic validate` and `agentic status` give when the config
/// has a trigger chain with no chain cap (`max_chain_spend` unset and no
/// workflow `scheduled_per_run` to derive one from) and a seat of a chain
/// workflow may run a paid model. A chain workflow is one an event trigger
/// starts or listens to (a document's: every workflow that versions it),
/// and every workflow that hands off to or from one of those. A model is free only when it is
/// on this Mac (a reserved local Account, or an Account of `accounts`
/// whose endpoint is a server on this Mac) or `models/prices.yaml` prices
/// it at 0 in and out for its Account's provider; any other model, an
/// Account `accounts` does not hold, no `accounts` (a template) or no
/// price counts as paid. A seat's fallbacks count, and a seat with no
/// model runs the company default.
pub(crate) fn chain_cap_warning(
    snapshot: &ConfigSnapshot,
    accounts: Option<&LoadedAccounts>,
) -> Option<String> {
    if chain_cap(snapshot).is_some() {
        return None;
    }
    let workflows = snapshot.workflows();
    let mut chain: Vec<String> = Vec::new();
    let add = |w: &str, chain: &mut Vec<String>| {
        if workflows.contains_key(w) && !chain.iter().any(|c| c == w) {
            chain.push(w.to_string());
        }
    };
    for (id, wf) in workflows {
        for trigger in &wf.triggers {
            let am_config::Trigger::Event { on, .. } = trigger else {
                continue;
            };
            add(id, &mut chain);
            match on.split_once(':') {
                Some(("workflow_completed", source)) => add(source, &mut chain),
                Some(("step_completed", at)) => {
                    if let Some((source, _)) = at.split_once('/') {
                        add(source, &mut chain);
                    }
                }
                Some(("document_updated", doc)) => {
                    for (other, w) in workflows {
                        if w.steps.iter().any(|s| s.document.as_deref() == Some(doc)) {
                            add(other, &mut chain);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if chain.is_empty() {
        return None;
    }
    // Hand-offs join a chain both ways: a workflow a chain workflow hands
    // off to, and one that hands off into a chain workflow (its run is then
    // the chain's root, and its spend counts, owner answer (c)).
    loop {
        let before = chain.len();
        for (id, wf) in workflows {
            for target in wf
                .steps
                .iter()
                .filter_map(|s| s.handoff.as_ref().map(|h| h.to_workflow.as_str()))
            {
                if chain.iter().any(|c| c == id) {
                    add(target, &mut chain);
                } else if chain.iter().any(|c| c == target) {
                    add(id, &mut chain);
                }
            }
        }
        if chain.len() == before {
            break;
        }
    }
    let company_default = snapshot.company().default_model.clone();
    for wf_id in &chain {
        let Some(wf) = workflows.get(wf_id) else {
            continue;
        };
        for step in &wf.steps {
            for seat_id in step_seats(step) {
                let Some(seat) = snapshot.seats().get(seat_id) else {
                    continue;
                };
                let models = seat
                    .model
                    .clone()
                    .or_else(|| company_default.clone())
                    .into_iter()
                    .chain(seat.fallback.iter().cloned());
                for model in models {
                    if !free(snapshot, accounts, seat_id, &model) {
                        return Some(format!(
                            "the trigger chain through {} has no chain cap (`max_chain_spend` is not set and no workflow sets `caps.scheduled_per_run`), and the seat `{seat_id}` of `{wf_id}` may run the paid model `{}` on the Account `{}` (a model not on this Mac, or one with no price, counts as paid), so the chain's spend is bounded only by its other caps (AD-9, AD-44)",
                            chain
                                .iter()
                                .map(|w| format!("`{w}`"))
                                .collect::<Vec<_>>()
                                .join(", "),
                            shown_model(&model.model),
                            model.account
                        ));
                    }
                }
            }
        }
    }
    None
}

/// The fix of [`chain_cap_warning`].
pub(crate) const CHAIN_CAP_FIX: &str = "set `max_chain_spend` in company.yaml (company-currency units), or set `caps.scheduled_per_run` on a workflow so a chain cap is derived from it";

/// Whether `model` costs nothing (see [`chain_cap_warning`]).
fn free(
    snapshot: &ConfigSnapshot,
    accounts: Option<&LoadedAccounts>,
    seat: &str,
    model: &ModelRef,
) -> bool {
    if am_domain::reserved_local_account(&model.account).is_some() {
        return true;
    }
    let Some(accounts) = accounts else {
        return false;
    };
    let Ok(place) = locality(accounts, seat, model, "") else {
        return false;
    };
    price_at(snapshot, &place, seat, model, "").is_ok_and(|p| {
        p.local || (p.input_micro_usd_per_mtok == 0 && p.output_micro_usd_per_mtok == 0)
    })
}

/// `company.yaml`'s `week_start` word as a weekday.
pub(crate) fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "monday" => Weekday::Monday,
        "tuesday" => Weekday::Tuesday,
        "wednesday" => Weekday::Wednesday,
        "thursday" => Weekday::Thursday,
        "friday" => Weekday::Friday,
        "saturday" => Weekday::Saturday,
        "sunday" => Weekday::Sunday,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_config::Account;

    fn account(id: &str, provider: &str, base_url: Option<&str>) -> Account {
        Account {
            id: id.into(),
            provider: provider.into(),
            kind: AccountKind::Model,
            name: None,
            base_url: base_url.map(str::to_string),
            secret_ref: None,
        }
    }

    fn loaded(accounts: Vec<Account>) -> LoadedAccounts {
        LoadedAccounts {
            findings: Vec::new(),
            accounts: am_config::UserAccounts::new(accounts),
        }
    }

    fn model(account: &str) -> ModelRef {
        ModelRef {
            account: account.into(),
            model: "m".into(),
        }
    }

    /// Review M5 (owner Q8): where the server is decides, never the
    /// provider's name. Story 2.6 (DR-185): the endpoint is
    /// `endpoint_of`'s, so an entry it refuses is refused in its words
    /// (before 2.6 it was priced as a cloud call).
    #[test]
    fn a_call_is_local_only_on_a_reserved_account_or_a_loopback_endpoint() {
        let accounts = loaded(vec![
            account("box", "openai-compatible", Some("http://127.0.0.1:8080/v1")),
            account(
                "hosted",
                "openai-compatible",
                Some("https://models.example/v1"),
            ),
            account("named-local", "ollama", Some("https://ollama.example")),
            account("bare", "ollama", None),
            account("cloud", "anthropic", None),
            account(
                "spoof",
                "openai-compatible",
                Some("http://localhost.example:8080"),
            ),
            account("pinned", "anthropic", Some("http://127.0.0.1:9000")),
        ]);
        let local = |id: &str| locality(&accounts, "s", &model(id), "x").map(|p| p.local());
        for reserved in am_domain::net::RESERVED_LOCAL_ACCOUNTS {
            assert_eq!(local(reserved), Ok(true), "{reserved}");
        }
        assert_eq!(local("box"), Ok(true));
        for cloud in ["hosted", "cloud"] {
            assert_eq!(local(cloud), Ok(false), "{cloud}");
        }
        for refused in ["named-local", "bare", "spoof", "pinned"] {
            assert!(local(refused).is_err(), "{refused}");
        }
        assert!(
            local("pinned")
                .unwrap_err()
                .contains("is not accepted for an anthropic Account")
        );
        assert!(
            local("unknown")
                .unwrap_err()
                .contains("not one of this Mac's Accounts")
        );
    }
}
