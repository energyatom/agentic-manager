//! Seat resolution's facts (story 2.6, R3; AD-19, AD-31): what
//! `am_domain::routing` reads, gathered from the config snapshot, this
//! Mac's Accounts, optional discovery results, the shipped model list under
//! the project's `models/capabilities.yaml` (story 5.4, DR-278), and the
//! embedded role templates. The policy and its words are
//! `am_domain::routing`'s; this module only reads.
//!
//! `agentic run` resolves with no discovery (owner Q6(a)): nothing about a
//! server's health or list is said there. `agentic accounts list` and the
//! picker (epic 5) pass discovery's answer.

use std::collections::{BTreeMap, BTreeSet};

use am_config::user_accounts::LoadedAccounts;
use am_config::{ConfigSnapshot, KeyState, ModelRef, Seat};
use am_domain::capability::Capability;
use am_domain::local::LocalHealth;
use am_domain::net::{LOCAL_LMSTUDIO, LOCAL_OLLAMA};
use am_domain::routing::{
    AccountFact, ModelChoice, ModelFact, PriceFact, RouteFacts, SeatInput, SeatRoute, resolve_seat,
};

/// The role of the Human seat template: a person, never a model.
pub(crate) const HUMAN_ROLE: &str = "Human seat";

fn choice(m: &ModelRef) -> ModelChoice {
    ModelChoice::new(&m.account, &m.model)
}

/// A capability's shown name (EXPERIENCE.md's switches).
fn shown(capability: Capability) -> &'static str {
    match capability {
        Capability::WebSearch => "Web search",
        Capability::Browse => "Browse & read pages",
        Capability::Crawl => "Crawl",
        Capability::FolderAccess => "Folder access",
        Capability::Files => "Files",
        Capability::Tables => "Tables",
        Capability::WriteDocuments => "Write documents",
        Capability::Memory => "Memory",
        Capability::HandoffAsk => "Hand-off & Ask",
        Capability::Calculate => "Calculate & analyse",
    }
}

/// A seat as resolution reads it: its switched-on capabilities are what its
/// tool grants use.
pub(crate) fn seat_input(seat: &Seat) -> SeatInput {
    SeatInput {
        id: seat.id.clone(),
        name: seat.name.clone(),
        role: seat.role.clone(),
        human: seat.role == HUMAN_ROLE,
        model: seat.model.as_ref().map(choice),
        fallback: seat.fallback.iter().map(choice).collect(),
        uses: seat
            .capabilities
            .iter()
            .filter(|(_, setting)| setting.on)
            .map(|(c, _)| shown(*c).to_string())
            .collect(),
    }
}

/// The provider a capabilities or price entry names for `account`: the
/// reserved two by their server, others by their file entry.
pub(crate) fn provider_of<'a>(account: &str, accounts: &'a LoadedAccounts) -> Option<&'a str> {
    match account {
        LOCAL_LMSTUDIO => Some("lmstudio"),
        LOCAL_OLLAMA => Some("ollama"),
        other => accounts.accounts.get(other).map(|a| a.provider.as_str()),
    }
}

/// True for a keyless Account at `http://127.0.0.1:<port>`: its calls stay
/// on this Mac and carry no key.
pub(crate) fn keyless_loopback(account: &am_config::Account) -> bool {
    am_config::key_state(account) == KeyState::None
        && crate::accounts::endpoint_of(&account.provider, account.base_url.as_deref(), "base_url")
            .is_ok_and(|e| e.loopback)
}

/// Every fact resolution reads, from the snapshot and this Mac's Accounts;
/// `discovery` is what local discovery found (none in `agentic run`).
pub(crate) fn facts(
    snapshot: &ConfigSnapshot,
    accounts: &LoadedAccounts,
    discovery: Option<&BTreeMap<String, LocalHealth>>,
) -> RouteFacts {
    let account_facts: Vec<AccountFact> = accounts
        .accounts
        .accounts()
        .iter()
        .filter(|a| a.kind == am_domain::capability::AccountKind::Model)
        .map(|a| AccountFact {
            id: a.id.clone(),
            provider: a.provider.clone(),
            name: a.name.clone(),
            local: keyless_loopback(a),
        })
        .collect();
    let roles: BTreeMap<String, Vec<ModelChoice>> = am_config::role_templates::preferences()
        .into_iter()
        .map(|(role, prefs)| (role, prefs.iter().map(choice).collect()))
        .collect();
    let default_model = snapshot.company().default_model.as_ref().map(choice);
    // The known facts (the shipped list under the project's
    // `models/capabilities.yaml`, DR-278) of every model a seat, the default
    // or a role names, and of every known model of a listed Account's
    // provider (story 5.4: each is a row of the picker).
    let mut named: BTreeSet<ModelChoice> = BTreeSet::new();
    let shipped = am_config::shipped_capabilities();
    for account in &account_facts {
        for known in shipped.models.iter().chain(&snapshot.capabilities().models) {
            if known.provider == account.provider {
                named.insert(ModelChoice::new(&account.id, &known.model));
            }
        }
    }
    for seat in snapshot.seats().values() {
        named.extend(seat.model.iter().map(choice));
        named.extend(seat.fallback.iter().map(choice));
    }
    named.extend(default_model.iter().cloned());
    named.extend(roles.values().flatten().cloned());
    let mut models = BTreeMap::new();
    for c in named {
        let Some(provider) = provider_of(&c.account, accounts) else {
            continue;
        };
        if let Some(cap) = am_config::merged_capability(provider, &c.model, snapshot.capabilities())
        {
            models.insert(
                c,
                ModelFact {
                    tools: cap.tools.map(|f| f.value),
                    thinks: None,
                    context: cap.context_window.and_then(|f| u32::try_from(f.value).ok()),
                },
            );
        }
    }
    let prices = snapshot
        .prices()
        .models
        .iter()
        .map(|p| PriceFact {
            provider: p.provider.clone(),
            model: p.model.clone(),
            input_micro_usd_per_mtok: p.input_micros_per_mtok,
            output_micro_usd_per_mtok: p.output_micros_per_mtok,
        })
        .collect();
    RouteFacts {
        accounts: account_facts,
        local: discovery.cloned().unwrap_or_default(),
        models,
        roles,
        default_model,
        prices,
    }
}

/// Every seat of `snapshot` resolved, by seat id (the Human seat
/// included). Never fails: every gap is a worded warning or note.
pub fn resolve(
    snapshot: &ConfigSnapshot,
    accounts: &LoadedAccounts,
    discovery: Option<&BTreeMap<String, LocalHealth>>,
) -> BTreeMap<String, SeatRoute> {
    let facts = facts(snapshot, accounts, discovery);
    snapshot
        .seats()
        .iter()
        .map(|(id, seat)| (id.clone(), resolve_seat(&seat_input(seat), &facts)))
        .collect()
}
