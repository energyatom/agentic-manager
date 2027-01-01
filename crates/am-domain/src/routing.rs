//! Resolving a seat's model (story 2.6, R3; AD-19, AD-31; D3). Pure: facts
//! in, a [`SeatRoute`] out, no IO. am-app gathers the facts (the snapshot,
//! this Mac's Accounts, optional discovery, `models/capabilities.yaml`, the
//! role templates); epic 5 renders the picker from [`model_list`]; the
//! engine (3.8, 3.10) reads the same answer.
//!
//! Resolving never fails: every gap is a worded warning or note. Refusals
//! belong to `agentic run` and to the egress client.

use std::collections::{BTreeMap, BTreeSet};

use crate::local::{LocalHealth, LocalModel, LocalModelKind};
use crate::net::{LOCAL_LMSTUDIO, LOCAL_OLLAMA};
use crate::redaction::{MARKER, key_shaped_model, shown_model};
use crate::shell;

/// One Account › Model.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelChoice {
    pub account: String,
    pub model: String,
}

impl ModelChoice {
    pub fn new(account: &str, model: &str) -> ModelChoice {
        ModelChoice {
            account: account.to_string(),
            model: model.to_string(),
        }
    }
}

/// Where a seat's model came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Seat,
    CompanyDefault,
}

/// One of this Mac's Accounts (the reserved two are implied, never listed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountFact {
    pub id: String,
    pub provider: String,
    pub name: Option<String>,
    /// True for a keyless loopback Account: its models are free (local).
    pub local: bool,
}

/// What is known about one model. `None`: nothing is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelFact {
    pub tools: Option<bool>,
    pub thinks: Option<bool>,
    pub context: Option<u32>,
}

/// One priced model (`models/prices.yaml`), per million tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceFact {
    pub provider: String,
    pub model: String,
    pub input_micro_usd_per_mtok: i64,
    pub output_micro_usd_per_mtok: i64,
}

/// Everything resolution reads.
#[derive(Debug, Clone, Default)]
pub struct RouteFacts {
    pub accounts: Vec<AccountFact>,
    /// Discovery's answer by reserved Account id; empty: no facts.
    pub local: BTreeMap<String, LocalHealth>,
    /// `models/capabilities.yaml`; it wins over discovery, field by field.
    pub models: BTreeMap<ModelChoice, ModelFact>,
    /// Role → its preferred models, in order.
    pub roles: BTreeMap<String, Vec<ModelChoice>>,
    pub default_model: Option<ModelChoice>,
    pub prices: Vec<PriceFact>,
}

/// A seat, as resolution reads it.
#[derive(Debug, Clone)]
pub struct SeatInput {
    pub id: String,
    pub name: String,
    pub role: String,
    pub human: bool,
    pub model: Option<ModelChoice>,
    pub fallback: Vec<ModelChoice>,
    /// The shown names of the capabilities its tool grants use, in order.
    pub uses: Vec<String>,
}

/// The role's Recommended model.
#[derive(Debug, Clone, PartialEq)]
pub struct Recommended {
    pub role: String,
    pub choice: ModelChoice,
    pub on_this_mac: bool,
}

impl Recommended {
    pub fn words(&self, facts: &RouteFacts) -> String {
        let tail = if self.on_this_mac {
            ""
        } else {
            " (not on this Mac yet)"
        };
        format!(
            "Recommended for {}: {}{tail}",
            self.role,
            display(&self.choice, facts)
        )
    }
}

/// A seat's resolution. Never an error.
#[derive(Debug, Clone, PartialEq)]
pub struct SeatRoute {
    pub model: Option<ModelChoice>,
    pub source: Option<Source>,
    pub fallback: Vec<ModelChoice>,
    pub recommended: Option<Recommended>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

/// What a model costs, as the picker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cost {
    Local,
    Priced {
        input_micro_usd_per_mtok: i64,
        output_micro_usd_per_mtok: i64,
    },
    Unpriced,
}

impl Cost {
    pub fn words(&self) -> String {
        match self {
            Cost::Local => "Free (local)".into(),
            Cost::Priced {
                input_micro_usd_per_mtok,
                output_micro_usd_per_mtok,
            } => format!(
                "{} in, {} out per million tokens (USD)",
                usd(*input_micro_usd_per_mtok),
                usd(*output_micro_usd_per_mtok)
            ),
            Cost::Unpriced => "No price known".into(),
        }
    }
}

fn usd(micro: i64) -> String {
    format!("${}.{:06}", micro / 1_000_000, (micro % 1_000_000).abs())
}

/// One model row of the picker.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub model: String,
    pub fact: ModelFact,
    pub cost: Cost,
    pub recommended_for: Vec<String>,
}

/// One Account's group of the picker.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountGroup {
    pub account: String,
    pub label: String,
    pub local: bool,
    pub models: Vec<ModelRow>,
}

fn reserved(account: &str) -> bool {
    account == LOCAL_LMSTUDIO || account == LOCAL_OLLAMA
}

/// An Account's shown name: the reserved two by their server, others by
/// their `name`, else their id.
fn account_label(account: &str, facts: &RouteFacts) -> String {
    match account {
        LOCAL_LMSTUDIO => "LM Studio".into(),
        LOCAL_OLLAMA => "Ollama".into(),
        other => facts
            .accounts
            .iter()
            .find(|a| a.id == other)
            .and_then(|a| a.name.clone())
            .unwrap_or_else(|| other.to_string()),
    }
}

/// `LM Studio › gpt-oss-20b`. Story 12.49: a name shaped as a key is shown
/// as the marker, as this label reaches Inbox items and a run's words.
pub fn display(choice: &ModelChoice, facts: &RouteFacts) -> String {
    format!(
        "{} › {}",
        account_label(&choice.account, facts),
        shown_model(&choice.model)
    )
}

fn on_this_mac(account: &str, facts: &RouteFacts) -> bool {
    reserved(account) || facts.accounts.iter().any(|a| a.id == account)
}

/// Whether the choice's server lists it: `None` when nothing is known (a
/// non-reserved Account, or no discovery for its server).
fn listed(choice: &ModelChoice, facts: &RouteFacts) -> Option<bool> {
    if !reserved(&choice.account) {
        return None;
    }
    match facts.local.get(&choice.account)? {
        LocalHealth::Healthy { models, .. } => Some(find_local(models, &choice.model).is_some()),
        LocalHealth::Unhealthy { .. } => Some(false),
    }
}

fn find_local<'a>(models: &'a [LocalModel], model: &str) -> Option<&'a LocalModel> {
    models
        .iter()
        .find(|m| m.kind == LocalModelKind::Chat && (m.id == model || m.call_id() == model))
}

fn local_fact(m: &LocalModel) -> ModelFact {
    ModelFact {
        tools: m.tools,
        thinks: m.thinks,
        context: m
            .loaded_contexts
            .iter()
            .flatten()
            .next()
            .copied()
            .or(m.max_context),
    }
}

/// The merged fact for one model: `models/capabilities.yaml` first, then
/// discovery, field by field.
fn fact_of(choice: &ModelChoice, facts: &RouteFacts) -> ModelFact {
    let found = match facts.local.get(&choice.account) {
        Some(LocalHealth::Healthy { models, .. }) => {
            find_local(models, &choice.model).map(local_fact)
        }
        _ => None,
    }
    .unwrap_or_default();
    let set = facts.models.get(choice).copied().unwrap_or_default();
    ModelFact {
        tools: set.tools.or(found.tools),
        thinks: set.thinks.or(found.thinks),
        context: set.context.or(found.context),
    }
}

fn recommended(role: &str, facts: &RouteFacts) -> Option<Recommended> {
    let prefs = facts.roles.get(role)?;
    let existing: Vec<&ModelChoice> = prefs
        .iter()
        .filter(|c| on_this_mac(&c.account, facts))
        .collect();
    if let Some(c) = existing.iter().find(|c| listed(c, facts) != Some(false)) {
        return Some(Recommended {
            role: role.to_string(),
            choice: (*c).clone(),
            on_this_mac: true,
        });
    }
    existing.first().map(|c| Recommended {
        role: role.to_string(),
        choice: (*c).clone(),
        on_this_mac: false,
    })
}

/// `A`, `A and B`, `A, B and C`.
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// The warning of a seat whose tool grants its model may not serve.
pub fn struggles(seat: &SeatInput) -> String {
    format!(
        "May struggle with tool calls — {} uses {}.",
        seat.name,
        and_list(&seat.uses)
    )
}

/// Resolve one seat. Never fails.
pub fn resolve_seat(seat: &SeatInput, facts: &RouteFacts) -> SeatRoute {
    let mut route = SeatRoute {
        model: None,
        source: None,
        fallback: Vec::new(),
        recommended: None,
        warnings: Vec::new(),
        notes: Vec::new(),
    };
    if seat.human {
        return route;
    }
    let name = &seat.name;
    route.fallback = seat.fallback.clone();
    route.recommended = recommended(&seat.role, facts);
    match (&seat.model, &facts.default_model) {
        (Some(m), _) => {
            route.model = Some(m.clone());
            route.source = Some(Source::Seat);
        }
        (None, Some(d)) => {
            route.model = Some(d.clone());
            route.source = Some(Source::CompanyDefault);
            route.notes.push(format!(
                "{name} has no model of its own, so it uses the company default model, {}.",
                display(d, facts)
            ));
        }
        (None, None) => route.warnings.push(format!(
            "{name} has no model and the company has no default model; choose one for it."
        )),
    }

    let missing = |what: &str, account: &str| {
        format!(
            "{name}'s {what} names the Account {account}, which is not on this Mac. Add that Account on this Mac: the Account card in Models & Costs."
        )
    };
    if let Some(m) = &route.model
        && !on_this_mac(&m.account, facts)
    {
        route.warnings.push(missing("model", &m.account));
    }
    let mut told = BTreeSet::new();
    for f in &route.fallback {
        if !on_this_mac(&f.account, facts) && told.insert(f.account.clone()) {
            route.warnings.push(missing("fallback", &f.account));
        }
    }

    if let Some(m) = route.model.clone() {
        match facts.local.get(&m.account) {
            Some(LocalHealth::Unhealthy { .. }) if reserved(&m.account) => {
                let server = account_label(&m.account, facts);
                route.warnings.push(match route.fallback.first() {
                    Some(next) => format!(
                        "{server} is not running. {name} will use its fallback, {}.",
                        display(next, facts)
                    ),
                    None => format!(
                        "{server} is not running. Start it, or choose another model for {name}."
                    ),
                });
            }
            Some(LocalHealth::Healthy { models, .. })
                if reserved(&m.account) && find_local(models, &m.model).is_none() =>
            {
                route.warnings.push(if m.account == LOCAL_LMSTUDIO {
                    format!(
                        "LM Studio does not list {}. Load it in LM Studio, or choose another model for {name}.",
                        shown_model(&m.model)
                    )
                } else if key_shaped_model(&m.model) {
                    // Story 12.49: no command with a key in it.
                    format!(
                        "Ollama does not list {MARKER}. Correct the name where it is set, or choose another model for {name}."
                    )
                } else {
                    let shown = shell::shown(&m.model);
                    match shell::shell_value(&m.model) {
                        Some(model) => format!(
                            "Ollama does not list {shown}. Pull it with `ollama pull {model}`, or choose another model for {name}."
                        ),
                        None => format!(
                            "Ollama does not list {shown} ({}). Correct the name where it is set, or choose another model for {name}.",
                            shell::NO_MODEL_COMMAND
                        ),
                    }
                });
            }
            _ => {}
        }
        let fact = fact_of(&m, facts);
        if fact.tools == Some(false) && !seat.uses.is_empty() {
            route.warnings.push(struggles(seat));
        }
        if fact.thinks == Some(true) {
            route.notes.push(format!(
                "{} thinks before it answers; its thinking is kept apart from the answer and counts toward each step's output limit (max_tokens).",
                shown_model(&m.model)
            ));
        }
    }
    route
}

/// What `choice` costs, as the picker and the Cost chip (story 2.7) show it.
pub fn cost_of(choice: &ModelChoice, facts: &RouteFacts) -> Cost {
    if reserved(&choice.account) {
        return Cost::Local;
    }
    let Some(account) = facts.accounts.iter().find(|a| a.id == choice.account) else {
        return Cost::Unpriced;
    };
    if account.local {
        return Cost::Local;
    }
    facts
        .prices
        .iter()
        .find(|p| p.provider == account.provider && p.model == choice.model)
        .map(|p| Cost::Priced {
            input_micro_usd_per_mtok: p.input_micro_usd_per_mtok,
            output_micro_usd_per_mtok: p.output_micro_usd_per_mtok,
        })
        .unwrap_or(Cost::Unpriced)
}

/// What a person should know before choosing `choice` for `seat` (story
/// 5.4), in words; the row stays selectable. `tools` is what is known of its
/// tool calls, and `tested` whether a passed probe says they work here.
pub fn row_warnings(
    seat: &SeatInput,
    choice: &ModelChoice,
    tools: Option<bool>,
    tested: bool,
    facts: &RouteFacts,
) -> Vec<String> {
    let cost = cost_of(choice, facts);
    let mut warnings = Vec::new();
    // A model on this Mac is trusted with tools only once it passed here.
    let unproven = tools == Some(false) || cost == Cost::Local;
    if !seat.uses.is_empty() && !tested && unproven {
        warnings.push(struggles(seat));
    }
    // DR-181: a run reserves each cloud call at its price.
    if cost == Cost::Unpriced && on_this_mac(&choice.account, facts) {
        warnings.push("Runs refuse this model until models/prices.yaml has a price for it.".into());
    }
    warnings
}

/// The picker's list: one group per Account, the reserved two first, then
/// this Mac's other local Accounts by id, then the cloud ones by id (story
/// 5.4). A listed Account's rows are the models a seat, the company default
/// or a price names, and those `facts.models` knows for it.
pub fn model_list(seats: &[SeatInput], facts: &RouteFacts) -> Vec<AccountGroup> {
    // Each role's Recommended choice, for the marks.
    let mut marks: BTreeMap<ModelChoice, BTreeSet<String>> = BTreeMap::new();
    for role in facts.roles.keys() {
        if let Some(r) = recommended(role, facts) {
            marks.entry(r.choice).or_default().insert(role.clone());
        }
    }
    let row = |choice: ModelChoice| ModelRow {
        fact: fact_of(&choice, facts),
        cost: cost_of(&choice, facts),
        recommended_for: marks
            .get(&choice)
            .map(|r| r.iter().cloned().collect())
            .unwrap_or_default(),
        model: choice.model,
    };

    let mut groups = Vec::new();
    for id in [LOCAL_LMSTUDIO, LOCAL_OLLAMA] {
        let models = match facts.local.get(id) {
            Some(LocalHealth::Healthy { models, .. }) => models
                .iter()
                .filter(|m| m.kind == LocalModelKind::Chat)
                .map(|m| row(ModelChoice::new(id, &m.id)))
                .collect(),
            _ => Vec::new(),
        };
        groups.push(AccountGroup {
            account: id.to_string(),
            label: account_label(id, facts),
            local: true,
            models,
        });
    }

    let mut accounts: Vec<&AccountFact> =
        facts.accounts.iter().filter(|a| !reserved(&a.id)).collect();
    accounts.sort_by(|a, b| (!a.local, &a.id).cmp(&(!b.local, &b.id)));
    for account in accounts {
        let mut names: BTreeSet<String> = BTreeSet::new();
        for seat in seats {
            for c in seat.model.iter().chain(seat.fallback.iter()) {
                if c.account == account.id {
                    names.insert(c.model.clone());
                }
            }
        }
        if let Some(d) = &facts.default_model
            && d.account == account.id
        {
            names.insert(d.model.clone());
        }
        names.extend(
            facts
                .models
                .keys()
                .filter(|c| c.account == account.id)
                .map(|c| c.model.clone()),
        );
        if !account.local {
            for p in &facts.prices {
                if p.provider == account.provider {
                    names.insert(p.model.clone());
                }
            }
        }
        groups.push(AccountGroup {
            account: account.id.clone(),
            label: account_label(&account.id, facts),
            local: account.local,
            models: names
                .into_iter()
                .map(|m| row(ModelChoice::new(&account.id, &m)))
                .collect(),
        });
    }
    groups
}
