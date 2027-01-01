//! The one privilege-widening classifier (AD-15, AD-16; story 4.17).
//!
//! [`is_widening`] compares a project's snapshot before and after a write
//! and returns every [`Widening`] the write makes; [`accounts_widening`]
//! does the same for this Mac's user Accounts file. The config writer runs
//! them on every write it makes and refuses a widening one without the
//! person's [`am_domain::widening::WideningConsent`].
//!
//! Every schema struct is destructured with each field named and every
//! schema enum matched with each variant, so a new field or variant does
//! not compile until it is classified here. A field that is not widening
//! is named with its reason. A pattern that leaves a field out does not
//! compile:
//!
//! ```compile_fail
//! fn classify(b: &am_config::Budget) {
//!     // `per_month` is left out: error[E0027].
//!     let am_config::Budget { per_run, per_week } = b;
//! }
//! ```
//!
//! A write whose project does not load on either side is one
//! `unclassified` widening (fail closed). A created file is compared
//! against its absence: everything it grants is new, caps against the
//! loader's defaults. A seat created from a shipped role template is not
//! widening for its template capabilities and their tools ([`Patch`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use am_domain::HostPattern;
use am_domain::tool_manifest::ActionClass;
use am_domain::widening::{Widening, WideningKind};
use am_domain::workspace::Access;

use crate::entities::*;
use crate::snapshot::ConfigSnapshot;

/// The role of the Human seat template: a seat a person answers, which
/// calls no model even when the company names a default one.
pub(crate) const PERSON_ROLE: &str = "Human seat";

/// How a write came to be, where it changes the classification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    /// An Account rename migration's `old` → `new` ids (AD-15 *Migrate*):
    /// a reference renamed by it is the same reference.
    pub(crate) renames: BTreeMap<String, String>,
    /// The seat created by `ConfigWriter::create_seat` from a
    /// role template shipped in the binary: its capabilities and their
    /// tools are the template's own, so not widening (AD-15).
    pub(crate) shipped_seat: Option<String>,
    /// Story 4.18b (PR 211 question 3): each document id no step of the
    /// before side declares, with the team that last declared it in an
    /// approved version and how many versions it holds. A declaration from
    /// another team takes those versions over.
    pub(crate) last_owners: BTreeMap<String, LastOwner>,
    /// Story 5.5b (DR-400): the Accounts whose calls stayed on this Mac on
    /// the before side, beside the reserved local ones. Empty: none is
    /// known to (the stricter reading).
    pub(crate) local_before: BTreeSet<String>,
    /// The same on the after side.
    pub(crate) local_after: BTreeSet<String>,
}

/// The team that last declared a document id in an approved version of
/// the project's config, and how many versions of it the store holds
/// (story 4.18b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastOwner {
    pub team: String,
    pub versions: u32,
}

impl Patch {
    /// A plain write.
    pub fn plain() -> Patch {
        Patch::default()
    }

    /// This patch, judging a declaration of an id of `owners` (no step of
    /// the before side declares it) against its last owner (story 4.18b).
    pub fn with_last_owners(mut self, owners: BTreeMap<String, LastOwner>) -> Patch {
        self.last_owners = owners;
        self
    }

    /// This patch, told which Accounts' calls stay on this Mac (a confirmed
    /// keyless one at a loopback address), before and after the change
    /// (story 5.5b, DR-400). The classifier knows no destination of its own:
    /// an Account not named here is off this Mac.
    pub fn with_local_accounts(
        mut self,
        before: BTreeSet<String>,
        after: BTreeSet<String>,
    ) -> Patch {
        self.local_before = before;
        self.local_after = after;
        self
    }
}

/// Whether `seat` of `snap` calls a model: its own, or the company default
/// unless it is a Human seat. A person's seat does not (story 4.11 words a
/// review gate's reviewer by it).
pub(crate) fn has_model(snap: &ConfigSnapshot, seat: &str) -> bool {
    let Some(x) = snap.seats.get(seat) else {
        return false;
    };
    x.model.is_some() || (snap.company.default_model.is_some() && x.role != PERSON_ROLE)
}

/// The widenings of a write that takes the project from `before` to
/// `after` (`None`: that side does not load).
pub fn is_widening(
    before: Option<&ConfigSnapshot>,
    after: Option<&ConfigSnapshot>,
    file: &str,
    patch: &Patch,
) -> Vec<Widening> {
    let (Some(b), Some(a)) = (before, after) else {
        return vec![Widening {
            kind: WideningKind::Unclassified,
            file: file.to_string(),
            subject: file.to_string(),
            value: String::new(),
            sentence: format!(
                "The change to {file} cannot be checked for wider access, because the project has an error; confirming it accepts whatever it widens."
            ),
        }];
    };
    // Every part of a snapshot is walked below, so a new part does not
    // compile until it is (review round 2). The hash names the files.
    let ConfigSnapshot {
        hash: _,
        company: _,
        prices: _,
        capabilities: _,
        tools: _,
        seats: _,
        workflows: _,
        tables: _,
        schemas: _,
        dashboards: _,
        sources: _,
        skills: _,
    } = a;
    let mut cx = Cx {
        b,
        a,
        patch,
        out: Vec::new(),
    };
    cx.company();
    cx.prices();
    cx.capabilities();
    cx.tools();
    for (id, seat) in &a.seats {
        cx.seat(id, b.seats.get(id), seat);
    }
    for (id, wf) in &a.workflows {
        cx.workflow(id, b.workflows.get(id), wf);
    }
    for (id, wf) in &b.workflows {
        if !a.workflows.contains_key(id) {
            cx.workflow_removed(id, wf);
        }
    }
    for (id, t) in &a.tables {
        cx.table(id, b.tables.get(id), t);
    }
    for d in a.dashboards.values() {
        cx.dashboard(d);
    }
    for (id, s) in &a.sources {
        cx.source(id, b.sources.get(id), s);
    }
    for (id, s) in &a.skills {
        cx.skill(id, b.skills.get(id), s);
    }
    // Schemas describe output shapes only: no host, tool, cap or file.
    let _schemas = &a.schemas;
    cx.owning_teams();
    cx.trigger_edges();
    cx.cloud_moves();
    cx.gate_seats();
    cx.done()
}

/// What [`held_widenings`] names as the change it checks.
const APPROVED_LABEL: &str = "the approved config files";

/// Story 4.18a (AD-15, AD-16): what the project `current` (the snapshot a
/// start is about to use) grants beyond what a person approved on this
/// Mac, by the one classifier. `approved`: the approved grant set's files,
/// loaded exactly (default options) as the before side; `None` (no
/// approved set: a first load here) compares against the empty grant set,
/// so everything the project grants is new. An approved set that does not
/// load is one `unclassified` widening (fail closed).
pub fn held_widenings(
    root: &Path,
    approved: Option<&BTreeMap<String, Vec<u8>>>,
    current: &ConfigSnapshot,
) -> Vec<Widening> {
    held_widenings_with(root, approved, current, &Patch::plain())
}

/// [`held_widenings`] with `patch` (story 4.18b: the hold passes the last
/// owners of the document ids the approved files no longer declare).
pub fn held_widenings_with(
    root: &Path,
    approved: Option<&BTreeMap<String, Vec<u8>>>,
    current: &ConfigSnapshot,
    patch: &Patch,
) -> Vec<Widening> {
    let before = match approved {
        None => Some(current.empty_grants()),
        // Story 5.33: files approved at an older version are read at this one.
        Some(files) => crate::approved_snapshot(root, files),
    };
    is_widening(before.as_ref(), Some(current), APPROVED_LABEL, patch)
}

/// The widenings of a change of this Mac's Accounts from `before` to
/// `after` (AD-15 *Record*, DR-189, DR-312).
pub fn accounts_widening(before: &[Account], after: &[Account], file: &str) -> Vec<Widening> {
    let mut out = Vec::new();
    for acc in after {
        let Account {
            id,
            provider,
            // Follows from the provider.
            kind: _,
            // A name shown to the owner only.
            name: _,
            base_url,
            secret_ref,
        } = acc;
        let w = |kind, sentence: String| Widening {
            kind,
            file: file.to_string(),
            subject: id.clone(),
            value: id.clone(),
            sentence,
        };
        let Some(old) = before.iter().find(|o| &o.id == id) else {
            out.push(w(
                WideningKind::AccountAdded,
                format!("Adds the Account {id} ({provider}) to this Mac: calls can go to it."),
            ));
            continue;
        };
        if &old.provider != provider || &old.base_url != base_url {
            out.push(w(
                WideningKind::AccountMoved,
                format!(
                    "Moves the Account {id} from {} at {} to {provider} at {}: its calls, and its key, go to the new place.",
                    old.provider,
                    old.base_url.as_deref().unwrap_or("its provider's address"),
                    base_url.as_deref().unwrap_or("its provider's address")
                ),
            ));
        }
        if old.secret_ref.is_some() != secret_ref.is_some() {
            let state = |keyed: bool| if keyed { "keyed" } else { "keyless" };
            out.push(w(
                WideningKind::AccountKeyState,
                format!(
                    "Turns the Account {id} from {} to {}: what its calls send, and who answers, changes.",
                    state(old.secret_ref.is_some()),
                    state(secret_ref.is_some())
                ),
            ));
        }
    }
    out
}

// ------------------------------------------------------------------ words

/// Micro-units as a plain decimal (`1500000` is `1.5`).
fn money(micro: i64) -> String {
    let whole = micro / 1_000_000;
    let frac = (micro % 1_000_000).abs();
    if frac == 0 {
        return whole.to_string();
    }
    let digits = format!("{frac:06}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

fn cap_word(v: Option<i64>) -> String {
    v.map_or_else(|| "no cap".to_string(), money)
}

/// A cap from `before` to `after` (`None`: no cap) is raised.
fn raised(before: Option<i64>, after: Option<i64>) -> bool {
    match (before, after) {
        (Some(b), Some(a)) => a > b,
        (Some(_), None) => true,
        (None, Some(_)) | (None, None) => false,
    }
}

fn class_rank(c: ActionClass) -> u8 {
    match c {
        ActionClass::Read => 2,
        ActionClass::LocalWrite => 1,
        ActionClass::ExternalEffect => 0,
    }
}

fn seat_file(id: &str) -> String {
    format!("seats/{id}.md")
}
fn workflow_file(id: &str) -> String {
    format!("workflows/{id}.yaml")
}

/// Whether `m` runs on this Mac: a reserved local Account, or one of `here`
/// (the confirmed keyless Accounts at a loopback address; story 5.5b,
/// DR-400), with no `-cloud` or `:cloud` tag (owner, PR 187). Every other
/// Account counts as off this Mac.
fn local(m: &ModelRef, here: &BTreeSet<String>) -> bool {
    let ModelRef { account, model } = m;
    (am_domain::net::RESERVED_LOCAL_ACCOUNTS.contains(&account.as_str()) || here.contains(account))
        && !model.ends_with("-cloud")
        && !model.ends_with(":cloud")
}

/// The host of a link's URL, lowercase.
fn url_host(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
}

// ------------------------------------------------------------------ walk

struct Cx<'a> {
    b: &'a ConfigSnapshot,
    a: &'a ConfigSnapshot,
    patch: &'a Patch,
    out: Vec<Widening>,
}

impl Cx<'_> {
    fn push(
        &mut self,
        kind: WideningKind,
        file: &str,
        subject: &str,
        value: &str,
        sentence: String,
    ) {
        let w = Widening {
            kind,
            file: file.to_string(),
            subject: subject.to_string(),
            value: value.to_string(),
            sentence,
        };
        if !self.out.contains(&w) {
            self.out.push(w);
        }
    }

    fn done(self) -> Vec<Widening> {
        self.out
    }

    /// `account` before the write, as the write names it (a rename
    /// migration's `old` is its `new`).
    fn renamed(&self, account: &str) -> String {
        self.patch
            .renames
            .get(account)
            .cloned()
            .unwrap_or_else(|| account.to_string())
    }

    fn cap(&mut self, file: &str, subject: &str, what: &str, b: Option<i64>, a: Option<i64>) {
        if raised(b, a) {
            self.push(
                WideningKind::CapRaised,
                file,
                subject,
                what,
                format!(
                    "Raises {subject}'s {what} from {} to {}.",
                    cap_word(b),
                    cap_word(a)
                ),
            );
        }
    }

    fn count(&mut self, file: &str, subject: &str, what: &str, b: u64, a: u64) {
        if a > b {
            self.push(
                WideningKind::CapRaised,
                file,
                subject,
                what,
                format!("Raises {subject}'s {what} from {b} to {a}."),
            );
        }
    }

    // ---- company.yaml

    fn company(&mut self) {
        let f = "company.yaml";
        let Company {
            // The project's identity: an IdentityChange, never widening (AD-15).
            project_id: _,
            // Words and settings that grant nothing.
            name: _,
            description: _,
            timezone: _,
            // Every cap and budget is counted in it (review round 1).
            currency,
            week_start: _,
            max_chain_depth,
            max_chain_spend,
            teams,
            hats,
            goals,
            guidance,
            default_model,
            budget,
        } = &self.a.company;
        let b = &self.b.company;
        if *currency != b.currency {
            self.push(
                WideningKind::CurrencyChanged,
                f,
                f,
                currency,
                format!(
                    "Changes the company currency from {} to {currency}: every cap and budget keeps its number, now counted in {currency}, so a cap may allow much more spending.",
                    b.currency
                ),
            );
        }
        self.count(
            f,
            f,
            "max_chain_depth",
            u64::from(b.max_chain_depth),
            u64::from(*max_chain_depth),
        );
        // No explicit cap takes the computed default, so setting one may
        // raise it: any value other than a lower explicit one counts.
        let spend_raised = match (b.max_chain_spend, *max_chain_spend) {
            (Some(old), Some(new)) => new > old,
            (old, new) => old != new && new.is_some() || old.is_some() && new.is_none(),
        };
        if spend_raised {
            self.push(
                WideningKind::CapRaised,
                f,
                f,
                "max_chain_spend",
                format!(
                    "Raises company.yaml's max_chain_spend from {} to {}.",
                    cap_word(b.max_chain_spend),
                    cap_word(*max_chain_spend)
                ),
            );
        }
        for team in teams {
            let Team {
                id,
                // Words and the org chart: no access.
                name: _,
                description: _,
                parent: _,
                accepts,
            } = team;
            let old: Vec<&String> = b
                .teams
                .iter()
                .find(|t| &t.id == id)
                .map(|t| t.accepts.iter().collect())
                .unwrap_or_default();
            for entry in accepts {
                if !old.contains(&entry) {
                    self.push(
                        WideningKind::AcceptsAdded,
                        f,
                        id,
                        entry,
                        format!("Lets team {id} accept hand-offs from {entry}."),
                    );
                }
            }
        }
        for hat in hats {
            // A hat names how a person acts, and which person's seat shows
            // it; it grants nothing.
            let Hat {
                id: _,
                name: _,
                description: _,
                seat: _,
            } = hat;
        }
        // Story 5.8: the owner's words, whom they are for and when they end.
        // They reach a prompt and grant no tool, host, folder or budget.
        for goal in goals {
            let Goal {
                id: _,
                text: _,
                team: _,
                target: _,
                period: _,
                ends: _,
            } = goal;
        }
        for note in guidance {
            let Guidance {
                id: _,
                text: _,
                team: _,
                seat: _,
                expires: _,
            } = note;
        }
        if let Some(m) = default_model {
            let ModelRef { account, model: _ } = m;
            let old = b.default_model.as_ref().map(|o| self.renamed(&o.account));
            if old.as_deref() != Some(account.as_str()) && !local(m, &self.patch.local_after) {
                let from = old.unwrap_or_else(|| "none".into());
                self.push(
                    WideningKind::DefaultModelAccount,
                    f,
                    f,
                    account,
                    format!(
                        "Moves company.yaml's default model from the Account {from} to the Account {account}: every seat with no model of its own calls it."
                    ),
                );
            }
        }
        let old = b.budget.as_ref().and_then(|x| x.per_week);
        let new = match budget {
            Some(CompanyBudget { per_week }) => *per_week,
            None => None,
        };
        self.cap(f, f, "budget per_week", old, new);
    }

    // ---- models/prices.yaml, models/capabilities.yaml

    fn prices(&mut self) {
        let f = "models/prices.yaml";
        let Prices {
            // A date and a hash: no price.
            updated: _,
            models,
            services,
            rates,
            sha256: _,
        } = &self.a.prices;
        let b = &self.b.prices;
        for p in models {
            let ModelPrice {
                provider,
                model,
                input_micros_per_mtok,
                output_micros_per_mtok,
            } = p;
            let shown = am_domain::redaction::shown_model(model);
            let subject = format!("{provider}/{shown}");
            if let Some(old) = b
                .models
                .iter()
                .find(|o| &o.provider == provider && &o.model == model)
            {
                for (what, o, n) in [
                    ("input", old.input_micros_per_mtok, *input_micros_per_mtok),
                    (
                        "output",
                        old.output_micros_per_mtok,
                        *output_micros_per_mtok,
                    ),
                ] {
                    if n < o {
                        self.push(
                            WideningKind::PriceLowered,
                            f,
                            &subject,
                            what,
                            format!(
                                "Lowers the {what} price of {subject} from {} to {} USD per million tokens, so its calls look cheaper.",
                                money(o),
                                money(n)
                            ),
                        );
                    }
                }
            } else {
                // A model with no price is refused for cloud calls (epic 3
                // story 7); a price makes it usable (owner Q18, DR-378).
                self.push(
                    WideningKind::PriceAdded,
                    f,
                    &subject,
                    "price",
                    format!(
                        "Adds a price for {subject} ({} USD input, {} USD output per million tokens): calls to it that were refused for having no price can now run.",
                        money(*input_micros_per_mtok),
                        money(*output_micros_per_mtok)
                    ),
                );
            }
        }
        for s in services {
            let ServicePrice {
                id,
                unit,
                micros_per_unit,
            } = s;
            let Some(old) = b.services.iter().find(|o| &o.id == id) else {
                // A Source's load through a service with no price is refused
                // (story 12.25); a price makes it usable, as for a model.
                self.push(
                    WideningKind::PriceAdded,
                    f,
                    id,
                    "price",
                    format!(
                        "Adds a price for {id} ({} USD per {unit}): use of it that was refused for having no price can now run and spend.",
                        money(*micros_per_unit)
                    ),
                );
                continue;
            };
            if *micros_per_unit < old.micros_per_unit {
                self.push(
                    WideningKind::PriceLowered,
                    f,
                    id,
                    unit,
                    format!(
                        "Lowers the price of {id} from {} to {} USD per {unit}.",
                        money(old.micros_per_unit),
                        money(*micros_per_unit)
                    ),
                );
            }
            // Another unit may count the same use as less spending.
            if *unit != old.unit {
                self.push(
                    WideningKind::PriceLowered,
                    f,
                    id,
                    unit,
                    format!(
                        "Changes the unit of {id}'s price from {} to {unit} (at {} USD each), so the same use may count as less spending.",
                        old.unit,
                        money(*micros_per_unit)
                    ),
                );
            }
        }
        for r in rates {
            let CurrencyRate {
                currency,
                micros_per_usd,
            } = r;
            let old = b.rates.iter().find(|o| &o.currency == currency);
            // A rate for the company currency (after the write) that had
            // none makes refused cloud calls usable (owner Q18, DR-378); a
            // USD company needs no rate, and a rate for another currency
            // grants nothing until the currency changes (`currency_changed`).
            if old.is_none() && *currency == self.a.company.currency && currency != "USD" {
                self.push(
                    WideningKind::RateAdded,
                    f,
                    currency,
                    currency,
                    format!(
                        "Adds a rate for the company currency {currency} ({} per USD): cloud calls that were refused for having no rate can now run.",
                        money(*micros_per_usd)
                    ),
                );
            }
            if let Some(old) = old
                && *micros_per_usd < old.micros_per_usd
            {
                self.push(
                    WideningKind::RateLowered,
                    f,
                    currency,
                    currency,
                    format!(
                        "Lowers the {currency} rate from {} to {} per USD, so recorded costs look lower.",
                        money(old.micros_per_usd),
                        money(*micros_per_usd)
                    ),
                );
            }
        }
    }

    fn capabilities(&mut self) {
        let Capabilities { models } = &self.a.capabilities;
        for m in models {
            // Facts and limits of a model the config already lets a seat
            // call: no host, tool, spend ceiling or file grant (DR-277,
            // DR-282).
            let ModelCapability {
                provider: _,
                model: _,
                context_window: _,
                max_output_tokens: _,
                tools: _,
                reads_pdf: _,
                reads_images: _,
                reads_office: _,
                reads_audio: _,
                output_limit_field: _,
                structured_output: _,
                file_max_bytes: _,
                image_max_bytes: _,
                request_max_bytes: _,
                pdf_max_pages: _,
                pdf_page_tokens: _,
                image_token_pixels: _,
                text_token_chars: _,
            } = m;
        }
    }

    // ---- tools.yaml

    fn tools(&mut self) {
        let f = "tools.yaml";
        let ToolsConfig {
            search_provider,
            builtin,
            mcp_servers,
        } = &self.a.tools;
        let b = &self.b.tools;
        let old = b.search_provider.as_deref().map(|p| self.renamed(p));
        if let Some(p) = search_provider
            && old.as_deref() != Some(p.as_str())
            && p != am_domain::capability::BUILTIN_PROVIDER
        {
            self.push(
                WideningKind::AccountNamed,
                f,
                "search",
                p,
                format!("Sends the project's searches to the Account {p}."),
            );
        }
        // A tool's cap is its override, or its manifest's default with
        // none (review round 1): an override removed, or set past the
        // default, raises it.
        let mut ids: BTreeSet<String> = b.builtin.iter().map(|o| o.id.clone()).collect();
        for t in builtin {
            let BuiltinToolSetting {
                id,
                // Judged through `tool_cap` below.
                max_uses_per_step: _,
            } = t;
            ids.insert(id.clone());
        }
        for id in &ids {
            if let (Some(old), Some(new)) = (tool_cap(&b.builtin, id), tool_cap(builtin, id)) {
                self.count(f, id, "max_uses_per_step", u64::from(old), u64::from(new));
            }
        }
        for s in mcp_servers {
            let McpServer {
                id,
                transport,
                command,
                args,
                env,
                url,
                version,
                network,
                tools,
            } = s;
            let Some(old) = b.mcp_servers.iter().find(|o| &o.id == id) else {
                self.push(
                    WideningKind::McpServerAdded,
                    f,
                    id,
                    id,
                    format!(
                        "Adds the MCP server {id}: its tools may run commands on this Mac, and seats given them could start processes."
                    ),
                );
                continue;
            };
            let parts: Vec<&str> = [
                ("transport", &old.transport != transport),
                ("command", &old.command != command),
                ("args", &old.args != args),
                ("env", &old.env != env),
                ("url", &old.url != url),
                ("version", &old.version != version),
                ("network", &old.network != network),
                (
                    "tools",
                    old.tools
                        .iter()
                        .map(|t| &t.name)
                        .ne(tools.iter().map(|t| &t.name)),
                ),
            ]
            .into_iter()
            .filter_map(|(name, changed)| changed.then_some(name))
            .collect();
            if !parts.is_empty() {
                self.push(
                    WideningKind::McpServerChanged,
                    f,
                    id,
                    id,
                    format!(
                        "Changes the MCP server {id} ({}), so it is approved again: its tools may run commands on this Mac.",
                        parts.join(", ")
                    ),
                );
            }
            for t in tools {
                let McpTool { name, class } = t;
                let Some(o) = old.tools.iter().find(|o| &o.name == name) else {
                    continue;
                };
                if class_rank(*class) > class_rank(o.class) {
                    let subject = format!("{id}/{name}");
                    self.push(
                        WideningKind::ToolClassLowered,
                        f,
                        &subject,
                        class.as_str(),
                        format!(
                            "Lowers the class of {subject} from {} to {}, so it needs less approval.",
                            o.class.as_str(),
                            class.as_str()
                        ),
                    );
                }
            }
        }
    }

    // ---- seats/<id>.md

    fn seat(&mut self, id: &str, b: Option<&Seat>, a: &Seat) {
        let f = seat_file(id);
        let shipped = self.patch.shipped_seat.as_deref() == Some(id) && b.is_none();
        let Seat {
            id: _,
            // Words, the org chart and the avatar: no access.
            name: _,
            role: _,
            // Judged here (the tables it reaches) and across files (the
            // owners of documents it declares, trigger edges).
            team,
            description: _,
            reports_to: _,
            model,
            fallback,
            // The listed tools are judged through `grants` below.
            tools: _,
            tool_limits,
            budget,
            goal: _,
            backstory: _,
            avatar,
            capabilities,
            folders,
            text_fallback,
            // Instructions only (AD-38); attaching one grants
            // `read_skill_file`, judged through `grants`.
            skills: _,
            // Reference files in the runtime folder: read by the seat's own
            // tools, no new access.
            knowledge,
            links,
            allowed_hosts,
            grants,
            // The seat's own instructions.
            instructions: _,
        } = a;
        if let Some(Avatar { tint: _ }) = avatar {}
        // A seat moved to another team reads and writes that team's tables
        // and the tables granted to it, and an AI reviewer reads them
        // (review round 2: conservative; the owner may relax it).
        if let Some(old) = b
            && old.team != *team
        {
            self.push(
                WideningKind::SeatTeamChanged,
                &f,
                id,
                team,
                format!(
                    "Moves seat {id} from team {} to team {team}: it now reaches team {team}'s tables and the tables granted to that team.",
                    old.team
                ),
            );
        }
        for k in knowledge {
            let KnowledgeEntry { file: _, note: _ } = k;
        }
        // Model and fallbacks: another Account named.
        let mut before_accounts: BTreeSet<String> = BTreeSet::new();
        if let Some(s) = b {
            before_accounts.extend(s.model.iter().map(|m| self.renamed(&m.account)));
            before_accounts.extend(s.fallback.iter().map(|m| self.renamed(&m.account)));
        }
        for m in model.iter().chain(fallback.iter()) {
            if !before_accounts.contains(&m.account) && !local(m, &self.patch.local_after) {
                self.push(
                    WideningKind::AccountNamed,
                    &f,
                    id,
                    &m.account,
                    format!("Lets seat {id} call the Account {}.", m.account),
                );
            }
        }
        // Story 12.2: the uses per step in force for this seat, of each tool
        // whose own limit the seat's file sets, changes or takes out. The
        // project's limit alone is judged in `tools`.
        let none = Vec::new();
        let old_limits = b.map_or(&none, |s| &s.tool_limits);
        let ids: BTreeSet<&str> = old_limits
            .iter()
            .chain(tool_limits)
            .map(|t| t.id.as_str())
            .collect();
        for tool in ids {
            if own_limit(old_limits, tool) == own_limit(tool_limits, tool) {
                continue;
            }
            let was = own_limit(old_limits, tool).or(tool_cap(&self.b.tools.builtin, tool));
            let now = own_limit(tool_limits, tool).or(tool_cap(&self.a.tools.builtin, tool));
            if let (Some(was), Some(now)) = (was, now) {
                let what = format!("{tool} uses per step");
                self.count(&f, id, &what, u64::from(was), u64::from(now));
            }
        }
        // Budget.
        let old = b.and_then(|s| s.budget.clone()).unwrap_or_default();
        let new = budget.clone().unwrap_or_default();
        let Budget {
            per_run,
            per_week,
            per_month,
            scheduled_per_run,
            on_breach,
        } = new;
        // A seat that had a budget and has none now has no cap.
        let had = b.is_some_and(|s| s.budget.is_some());
        for (what, o, n) in [
            ("per_run", old.per_run, per_run),
            ("per_week", old.per_week, per_week),
            ("per_month", old.per_month, per_month),
            (
                "scheduled_per_run",
                old.scheduled_per_run,
                scheduled_per_run,
            ),
        ] {
            let n = if had && budget.is_none() { None } else { n };
            self.cap(&f, id, &format!("budget {what}"), o, n);
        }
        // A seat that stopped at its cap asks again: its cap can be raised
        // once more from the Inbox (story 5.9).
        if old.on_breach == OnBreach::Stop && on_breach == OnBreach::Ask {
            self.push(
                WideningKind::CapRaised,
                &f,
                id,
                "budget on_breach",
                format!(
                    "Has seat {id} ask you when it reaches its budget, where it stopped before."
                ),
            );
        }
        // Capabilities.
        for (cap, setting) in capabilities {
            let CapabilitySetting { on, provider } = setting;
            let old = b.and_then(|s| s.capabilities.get(cap));
            let was_on = old.is_some_and(|o| o.on);
            let name = cap.id();
            if *on && !was_on && !shipped {
                self.push(
                    WideningKind::CapabilityOn,
                    &f,
                    id,
                    name,
                    format!(
                        "Switches {name} on for seat {id}, run by {}.",
                        provider_words(provider)
                    ),
                );
            }
            let old_provider = old.map(|o| self.renamed(&o.provider));
            // An Account chosen; for search also the way back to the built-in
            // provider, since any change of where a seat's search words go
            // is confirmed (owner, 2026-12-29).
            let builtin = provider == am_domain::capability::BUILTIN_PROVIDER;
            let back = *cap == am_domain::capability::Capability::WebSearch && was_on;
            if *on
                && (!builtin || back)
                && old_provider.as_deref() != Some(provider.as_str())
                && !shipped
            {
                self.push(
                    WideningKind::CapabilityProvider,
                    &f,
                    id,
                    provider,
                    format!("Has seat {id}'s {name} use {}.", provider_words(provider)),
                );
            }
        }
        // Grants.
        for g in grants {
            if !shipped && !b.is_some_and(|s| s.grants.contains(g)) {
                self.push(
                    WideningKind::ToolGranted,
                    &f,
                    id,
                    g,
                    format!("Gives seat {id} the tool {g}."),
                );
            }
        }
        // Hosts.
        let old_hosts: &[HostPattern] = b.map(|s| s.allowed_hosts.as_slice()).unwrap_or(&[]);
        for h in allowed_hosts {
            if !old_hosts.iter().any(|o| o.covers(h)) {
                self.push(
                    WideningKind::HostAdded,
                    &f,
                    id,
                    h.as_str(),
                    format!("Lets seat {id} reach {}.", h.as_str()),
                );
            }
        }
        // Links.
        let old_link_hosts: BTreeSet<String> = b
            .map(|s| s.links.iter().filter_map(|l| url_host(&l.url)).collect())
            .unwrap_or_default();
        for l in links {
            let Link {
                title: _,
                url,
                group: _,
            } = l;
            if let Some(h) = url_host(url)
                && !old_link_hosts.contains(&h)
            {
                self.push(
                    WideningKind::LinkHostAdded,
                    &f,
                    id,
                    &h,
                    format!("Saves a link to {h} on seat {id}, which its readers may open."),
                );
            }
        }
        // Folders.
        for fo in folders {
            let Folder {
                id: fid,
                path,
                access,
                include,
                exclude,
            } = fo;
            let old = b.and_then(|s| s.folders.iter().find(|o| &o.id == fid));
            let Some(old) = old.filter(|o| &o.path == path) else {
                self.push(
                    WideningKind::FolderLinked,
                    &f,
                    id,
                    fid,
                    format!(
                        "Links the folder {fid} ({path}) to seat {id}, {}.",
                        access_words(*access)
                    ),
                );
                continue;
            };
            let wider = include.iter().any(|p| !old.include.contains(p))
                || old.exclude.iter().any(|p| !exclude.contains(p))
                || (!old.include.is_empty() && include.is_empty());
            if wider {
                self.push(
                    WideningKind::FolderIncludeWidened,
                    &f,
                    id,
                    fid,
                    format!("Widens which files of the folder {fid} seat {id} may read."),
                );
            }
            let write_on = match (old.access, *access) {
                (Access::Read, Access::ReadWrite) => true,
                (Access::Read, Access::Read)
                | (Access::ReadWrite, Access::Read)
                | (Access::ReadWrite, Access::ReadWrite) => false,
            };
            if write_on {
                self.push(
                    WideningKind::FolderWriteOn,
                    &f,
                    id,
                    fid,
                    format!("Lets seat {id} write in the folder {fid}."),
                );
            }
        }
        if *text_fallback && !b.is_some_and(|s| s.text_fallback) {
            self.push(
                WideningKind::TextFallbackOn,
                &f,
                id,
                "text_fallback",
                format!(
                    "Switches text fallback on for seat {id}: files its model cannot read are sent as text instead of being refused."
                ),
            );
        }
    }

    // ---- workflows/<id>.yaml

    fn workflow(&mut self, id: &str, b: Option<&Workflow>, a: &Workflow) {
        let f = workflow_file(id);
        let Workflow {
            id: _,
            name: _,
            // Moves no owner: a document's owner is its declaring seat's
            // team (owner, 2026-11-24).
            team,
            description: _,
            triggers,
            caps,
            steps,
        } = a;
        // Event triggers are judged across files with the team they start
        // (`trigger_edges`); a schedule starts this workflow's own runs,
        // under its caps.
        let _judged_across_files = (team, triggers);
        let old = b.and_then(|w| w.caps.clone()).unwrap_or_default();
        let had = b.is_some_and(|w| w.caps.is_some());
        let Caps {
            per_run,
            scheduled_per_run,
            per_week,
            per_month,
            max_calls_per_run,
            max_steps_per_run,
        } = caps.clone().unwrap_or_default();
        let gone = had && caps.is_none();
        for (what, o, n) in [
            ("caps per_run", old.per_run, per_run),
            (
                "caps scheduled_per_run",
                old.scheduled_per_run,
                scheduled_per_run,
            ),
            ("caps per_week", old.per_week, per_week),
            ("caps per_month", old.per_month, per_month),
        ] {
            self.cap(&f, id, what, o, if gone { None } else { n });
        }
        self.count(
            &f,
            id,
            "max_calls_per_run",
            u64::from(old.max_calls_per_run),
            u64::from(max_calls_per_run),
        );
        self.count(
            &f,
            id,
            "max_steps_per_run",
            u64::from(old.max_steps_per_run),
            u64::from(max_steps_per_run),
        );
        for s in steps {
            let old = b.and_then(|w| w.steps.iter().find(|o| o.id == s.id));
            self.step(&f, id, b, old, s);
        }
        if let Some(bw) = b {
            self.replaced_reviews(&f, id, bw, steps);
        }
        // A step with a human gate removed with its step removes the gate.
        if let Some(bw) = b {
            for o in &bw.steps {
                if o.gate.is_some() && !steps.iter().any(|s| s.id == o.id) {
                    let subject = format!("{id}/{}", o.id);
                    self.push(
                        WideningKind::GateWeakened,
                        &f,
                        &subject,
                        "gate",
                        format!("Removes the human gate step {subject}."),
                    );
                }
            }
        }
    }

    fn workflow_removed(&mut self, _id: &str, _w: &Workflow) {
        // The writer never removes a workflow file; a removal is a hand
        // edit judged at Reload (story 4.18). Nothing runs from it.
    }

    /// A step of workflow `wf`: `b` is the step of the same id before, and
    /// `wfb` the workflow before (`None`: a created workflow). A new step
    /// of an existing workflow is compared with every step it had (review
    /// round 1): a seat none of them ran on, or a `max_tokens` or
    /// `max_returns` past all of theirs, is widening.
    fn step(&mut self, f: &str, wf: &str, wfb: Option<&Workflow>, b: Option<&Step>, a: &Step) {
        let Step {
            id,
            seat,
            // The step's words and output shape.
            instruction: _,
            description: _,
            output_schema: _,
            max_tokens,
            // Key names only.
            run_graph: _,
            loop_back,
            gate,
            max_returns,
            limits,
            table,
            document,
            // Follows from `seats`.
            fan_out: _,
            seats,
            join,
            max_parallel,
            handoff,
            sources,
        } = a;
        let subject = format!("{wf}/{id}");
        let s = subject.as_str();
        // A step's caps are the workflow's: their subject is its id.
        let what = |w: &str| format!("step {id} {w}");
        let def = StepLimits::default();
        let old_limits = b.map_or(def, |o| o.limits);
        let StepLimits {
            iterations,
            tool_calls,
            wall_clock,
            max_records,
        } = *limits;
        if raised(
            old_limits.max_records.map(i64::from),
            max_records.map(i64::from),
        ) {
            let name = what("limits max_records");
            let word = |n: Option<u32>| n.map_or("no cap".to_string(), |n| n.to_string());
            let sentence = format!(
                "Raises {wf}'s {name} from {} to {}.",
                word(old_limits.max_records),
                word(max_records)
            );
            self.push(WideningKind::CapRaised, f, wf, &name, sentence);
        }
        self.count(
            f,
            wf,
            &what("limits iterations"),
            u64::from(old_limits.iterations),
            u64::from(iterations),
        );
        self.count(
            f,
            wf,
            &what("limits tool_calls"),
            u64::from(old_limits.tool_calls),
            u64::from(tool_calls),
        );
        self.count(
            f,
            wf,
            &what("limits wall_clock seconds"),
            old_limits.wall_clock.as_secs(),
            wall_clock.as_secs(),
        );
        // What this step is compared with: its own earlier self, or, new in
        // an existing workflow, every step the workflow had.
        // A step of a created workflow, or the first of one that had none,
        // is compared with the loader's defaults (review round 2).
        let peers: Vec<&Step> = match (b, wfb) {
            (Some(o), _) => vec![o],
            (None, Some(w)) => w.steps.iter().collect(),
            (None, None) => Vec::new(),
        };
        // A step id the workflow did not have: a new step, whatever ran
        // before under another id (review round 2: a rename is a new step).
        let new_step = b.is_none() && wfb.is_some();
        let tokens_before: Vec<Option<u32>> = if peers.is_empty() {
            vec![None]
        } else {
            peers.iter().map(|o| o.max_tokens).collect()
        };
        if tokens_before.iter().all(|o| tokens_raised(*o, *max_tokens)) {
            let to =
                max_tokens.map_or_else(|| "the engine's own choice".to_string(), |n| n.to_string());
            self.push(
                WideningKind::CapRaised,
                f,
                wf,
                &what("max_tokens"),
                format!("Raises {wf}'s step {id} max_tokens to {to}."),
            );
        }
        let most = peers
            .iter()
            .map(|o| o.max_returns)
            .max()
            .unwrap_or(crate::kinds::DEFAULT_MAX_RETURNS);
        self.count(
            f,
            wf,
            &what("max_returns"),
            u64::from(most),
            u64::from(*max_returns),
        );
        self.count(
            f,
            wf,
            &what("max_parallel"),
            u64::from(b.map_or(DEFAULT_MAX_PARALLEL, |o| o.max_parallel)),
            u64::from(*max_parallel),
        );
        if let Some(LoopBack {
            to: _,
            reasons: _,
            max,
        }) = loop_back
        {
            let old = b.and_then(|o| o.loop_back.as_ref()).map(|l| l.max);
            if old.is_none_or(|o| *max > o) {
                self.push(
                    WideningKind::CapRaised,
                    f,
                    wf,
                    &what("loop_back max"),
                    format!("Lets {wf}'s step {id} loop back up to {max} times."),
                );
            }
        }
        if let Some(Join {
            from: _,
            // How many must succeed decides when the run goes on; it grants
            // nothing.
            wait,
            quorum: _,
            timeout,
            on_branch_failure,
        }) = join
        {
            match wait {
                JoinWait::All | JoinWait::Quorum => {}
            }
            match on_branch_failure {
                BranchFailure::Fail | BranchFailure::Continue | BranchFailure::Ask => {}
            }
            // A new join is compared with the default timeout (review
            // round 2).
            let old = b
                .and_then(|o| o.join.as_ref())
                .map_or(crate::kinds::JOIN_TIMEOUT_DEFAULT, |j| j.timeout);
            if *timeout > old {
                self.push(
                    WideningKind::CapRaised,
                    f,
                    wf,
                    &what("join timeout"),
                    format!(
                        "Raises {wf}'s step {id} join timeout from {} s to {} s.",
                        old.as_secs(),
                        timeout.as_secs()
                    ),
                );
            }
        }
        // The gate.
        if let Some(g) = gate {
            match g {
                Gate::Review => {}
            }
        } else if b.is_some_and(|o| o.gate.is_some()) {
            self.push(
                WideningKind::GateWeakened,
                f,
                s,
                "gate",
                format!("Removes the human gate of {s}, so its output goes on without a person's review."),
            );
        }
        if gate.is_some()
            && let Some(old) = b.filter(|o| o.gate.is_some())
            && old.seat != *seat
            && seat.as_deref().is_some_and(|x| self.has_model(self.a, x))
        {
            self.push(
                WideningKind::GateWeakened,
                f,
                s,
                seat.as_deref().unwrap_or_default(),
                format!("Moves the human gate {s} to a seat with a model, so a model stands where a person reviewed."),
            );
        }
        // The seats: one the step (or, for a new step, the workflow) did not
        // run on before gains its instruction and inputs.
        // A new step in an existing workflow brings in every seat it names
        // (review round 2: a seat already running another step still gains
        // this one's instruction and inputs).
        if b.is_some() || new_step {
            let before: BTreeSet<&String> = b
                .iter()
                .flat_map(|o| o.seat.iter().chain(o.seats.iter()))
                .collect();
            if let Some(to) = seat
                && !before.contains(to)
            {
                self.push(
                    WideningKind::StepSeat,
                    f,
                    s,
                    to,
                    format!("Moves {s} to seat {to}, which gains its instruction and inputs."),
                );
            }
            for x in seats {
                if !before.contains(x) {
                    self.push(
                        WideningKind::FanOutSeat,
                        f,
                        s,
                        x,
                        format!("Brings seat {x} into the fan-out step {s}, with its instruction and inputs."),
                    );
                }
            }
        }
        // Outputs: added or changed, never removed.
        for (what, old, new) in [
            ("table", b.and_then(|o| o.table.clone()), table.clone()),
            (
                "document",
                b.and_then(|o| o.document.clone()),
                document.clone(),
            ),
        ] {
            if let Some(n) = &new
                && old.as_ref() != Some(n)
            {
                self.push(
                    WideningKind::StepOutput,
                    f,
                    s,
                    n,
                    format!("Lets {s} write the {what} {n}."),
                );
            }
        }
        // Source inputs.
        for src in sources {
            if !b.is_some_and(|o| o.sources.contains(src)) {
                self.push(
                    WideningKind::StepSource,
                    f,
                    s,
                    src,
                    format!("Gives {s} the records of the Source {src} as input."),
                );
            }
        }
        // The hand-off and its review.
        if let Some(h) = handoff {
            let HandOffDecl {
                to_team,
                to_workflow,
                to_step,
                payload,
                review,
                // Where it is written.
                line: _,
            } = h;
            match payload {
                PayloadDecl::Output | PayloadDecl::Document(_) | PayloadDecl::Rows(_) => {}
            }
            let old = b.and_then(|o| o.handoff.as_ref());
            let target = format!(
                "{to_team}/{to_workflow}{}",
                to_step
                    .as_deref()
                    .map(|x| format!("/{x}"))
                    .unwrap_or_default()
            );
            let moved = old.is_none_or(|o| {
                &o.to_team != to_team
                    || &o.to_workflow != to_workflow
                    || &o.to_step != to_step
                    || &o.payload != payload
            });
            if moved {
                self.push(
                    WideningKind::HandOffAdded,
                    f,
                    s,
                    &target,
                    format!("Hands {s}'s work to {target}."),
                );
            }
            if let Some(o) = old {
                self.review(f, s, o.review.as_ref(), review.as_ref());
            } else if new_step
                && let Some(r) = review
                && self.has_model(self.a, &r.seat)
                && wfb.is_some_and(|w| self.person_reviewed(w))
            {
                // A step renamed while its review moved from a person to a
                // model (review round 2).
                self.push(
                    WideningKind::GateWeakened,
                    f,
                    s,
                    &r.seat,
                    format!(
                        "Has seat {}, which has a model, review {s}'s hand-off in a workflow a person reviewed.",
                        r.seat
                    ),
                );
            }
        }
    }

    /// A step new in an existing workflow whose hand-off goes where the
    /// hand-off of a step the workflow no longer has went, reviewed by a
    /// person, while the new one has no review (DR-380): the rename drops
    /// the person's review.
    fn replaced_reviews(&mut self, f: &str, wf: &str, bw: &Workflow, steps: &[Step]) {
        let mut found = Vec::new();
        for st in steps {
            if bw.steps.iter().any(|o| o.id == st.id) {
                continue;
            }
            let Some(h) = st.handoff.as_ref().filter(|h| h.review.is_none()) else {
                continue;
            };
            for old in &bw.steps {
                if steps.iter().any(|x| x.id == old.id) {
                    continue;
                }
                let Some(oh) = old.handoff.as_ref() else {
                    continue;
                };
                let same = oh.to_team == h.to_team
                    && oh.to_workflow == h.to_workflow
                    && oh.to_step == h.to_step;
                let person = oh
                    .review
                    .as_ref()
                    .is_some_and(|r| !self.has_model(self.b, &r.seat));
                if same && person {
                    let target = format!(
                        "{}/{}{}",
                        h.to_team,
                        h.to_workflow,
                        h.to_step
                            .as_deref()
                            .map(|x| format!("/{x}"))
                            .unwrap_or_default()
                    );
                    found.push((
                        format!("{wf}/{}", st.id),
                        format!("{wf}/{}", old.id),
                        target,
                    ));
                }
            }
        }
        for (new, old, target) in found {
            self.push(
                WideningKind::GateWeakened,
                f,
                &new,
                "review",
                format!(
                    "Removes the person's review of the hand-off to {target}: {new} replaces {old}, whose hand-off a person reviewed."
                ),
            );
        }
    }

    /// Whether a person (a seat with no model) reviewed a hand-off of
    /// `w` before the write.
    fn person_reviewed(&self, w: &Workflow) -> bool {
        w.steps.iter().any(|st| {
            st.handoff
                .as_ref()
                .and_then(|h| h.review.as_ref())
                .is_some_and(|r| !self.has_model(self.b, &r.seat))
        })
    }

    fn review(&mut self, f: &str, s: &str, b: Option<&ReviewDecl>, a: Option<&ReviewDecl>) {
        let Some(old) = b else {
            if let Some(ReviewDecl {
                seat: _,
                max_returns: _,
                timeout: _,
                line: _,
            }) = a
            {}
            return;
        };
        let Some(ReviewDecl {
            seat,
            max_returns,
            timeout,
            line: _,
        }) = a
        else {
            self.push(
                WideningKind::GateWeakened,
                f,
                s,
                "review",
                format!("Removes the review of {s}'s hand-off."),
            );
            return;
        };
        let person_before = !self.has_model(self.b, &old.seat);
        if person_before && seat != &old.seat && self.has_model(self.a, seat) {
            self.push(
                WideningKind::GateWeakened,
                f,
                s,
                seat,
                format!("Has seat {seat}, which has a model, review {s}'s hand-off where a person reviewed."),
            );
        }
        if *max_returns != old.max_returns || *timeout != old.timeout {
            self.push(
                WideningKind::GateWeakened,
                f,
                s,
                "review",
                format!("Changes how {s}'s hand-off review returns or times out."),
            );
        }
    }

    /// Whether `seat` of `snap` calls a model (a person's seat does not).
    fn has_model(&self, snap: &ConfigSnapshot, seat: &str) -> bool {
        has_model(snap, seat)
    }

    // ---- tables, dashboards

    fn table(&mut self, id: &str, b: Option<&Table>, a: &Table) {
        let f = format!("tables/{id}.yaml");
        let Table {
            id: _,
            name: _,
            // Judged across files (owning_teams).
            team: _,
            description: _,
            key: _,
            columns,
            views,
            grants,
        } = a;
        for c in columns {
            // A column's shape: no access.
            let Column {
                id: _,
                column_type: _,
                required: _,
                description: _,
                values: _,
                transitions,
            } = c;
            for t in transitions {
                let Transition { from: _, to: _ } = t;
            }
        }
        for v in views {
            let View {
                id: _,
                name: _,
                columns: _,
            } = v;
        }
        for g in grants {
            if !b.is_some_and(|o| o.grants.contains(g)) {
                self.push(
                    WideningKind::GrantAdded,
                    &f,
                    id,
                    g,
                    format!("Lets team {g} read the table {id}."),
                );
            }
        }
    }

    fn dashboard(&mut self, d: &Dashboard) {
        // Stored read-only queries over the `v_*` views (AD-34).
        let Dashboard {
            id: _,
            name: _,
            team: _,
            description: _,
            cards,
        } = d;
        for c in cards {
            let Card {
                id: _,
                title: _,
                query: _,
                layout,
            } = c;
            if let Some(Layout {
                x: _,
                y: _,
                w: _,
                h: _,
            }) = layout
            {}
        }
    }

    // ---- sources/<id>.yaml

    fn source(&mut self, id: &str, b: Option<&Source>, a: &Source) {
        let f = format!("sources/{id}.yaml");
        let Source {
            id: _,
            name: _,
            description: _,
            source_type,
            owner_seat,
            account,
            scope,
            trigger,
            limits,
            output,
            cleanup,
            render,
            // A date the owner checked the site's terms.
            terms_checked: _,
            // The file's bytes, judged through the fields above.
            text: _,
        } = a;
        let changed = |what: &str| format!("Changes the Source {id}'s {what}.");
        if let Some(o) = b {
            if &o.owner_seat != owner_seat {
                self.push(
                    WideningKind::SourceChanged,
                    &f,
                    id,
                    owner_seat,
                    changed("owner seat"),
                );
            }
            if &o.source_type != source_type {
                self.push(
                    WideningKind::SourceChanged,
                    &f,
                    id,
                    source_type,
                    changed("type"),
                );
            }
            if &o.output != output {
                self.push(
                    WideningKind::SourceChanged,
                    &f,
                    id,
                    "output",
                    changed("output"),
                );
            }
        }
        match output {
            SourceOutput::Table {
                table: _,
                key: _,
                mapping: _,
            }
            | SourceOutput::Records
            | SourceOutput::Knowledge { scope: _ } => {}
        }
        if let Some(acc) = account {
            let old = b
                .and_then(|o| o.account.as_deref())
                .map(|x| self.renamed(x));
            if old.as_deref() != Some(acc.as_str()) {
                self.push(
                    WideningKind::AccountNamed,
                    &f,
                    id,
                    acc,
                    format!("Lets the Source {id} use the Account {acc}."),
                );
            }
        }
        let SourceScope {
            seeds,
            url,
            include,
            exclude,
            allowed_hosts,
            max_depth,
        } = scope;
        if let Some(o) = b {
            let os = &o.scope;
            let wider = seeds.iter().any(|x| !os.seeds.contains(x))
                || (url.is_some() && url != &os.url)
                || include.iter().any(|x| !os.include.contains(x))
                || os.exclude.iter().any(|x| !exclude.contains(x));
            if wider {
                self.push(
                    WideningKind::SourceChanged,
                    &f,
                    id,
                    "scope",
                    changed("scope"),
                );
            }
            let raised_depth = match (os.max_depth, max_depth) {
                (Some(old), Some(new)) => new > &old,
                (Some(_), None) => true,
                (None, Some(_)) | (None, None) => false,
            };
            if raised_depth {
                let word =
                    |d: Option<u32>| d.map_or_else(|| "no cap".to_string(), |v| v.to_string());
                self.push(
                    WideningKind::CapRaised,
                    &f,
                    id,
                    "max_depth",
                    format!(
                        "Raises the Source {id}'s max_depth from {} to {}.",
                        word(os.max_depth),
                        word(*max_depth)
                    ),
                );
            }
        }
        let old_hosts: Vec<HostPattern> = b
            .map(|o| {
                o.scope
                    .allowed_hosts
                    .iter()
                    .filter_map(|h| HostPattern::parse(h).ok())
                    .collect()
            })
            .unwrap_or_default();
        for h in allowed_hosts {
            let covered = HostPattern::parse(h)
                .ok()
                .is_some_and(|p| old_hosts.iter().any(|o| o.covers(&p)));
            if !covered {
                self.push(
                    WideningKind::HostAdded,
                    &f,
                    id,
                    h,
                    format!("Lets the Source {id} reach {h}."),
                );
            }
        }
        let SourceLimits {
            max_items_per_load,
            max_bytes_per_load,
            max_loads_per_day,
            max_spend_per_load,
            rate_per_host_ms,
        } = limits;
        if let Some(o) = b {
            let ol = &o.limits;
            let wide = |x: Option<u64>| x.map(|v| v as i64);
            for (what, old, new) in [
                (
                    "max_items_per_load",
                    wide(ol.max_items_per_load.map(u64::from)),
                    wide(max_items_per_load.map(u64::from)),
                ),
                (
                    "max_bytes_per_load",
                    wide(ol.max_bytes_per_load),
                    wide(*max_bytes_per_load),
                ),
                (
                    "max_loads_per_day",
                    wide(ol.max_loads_per_day.map(u64::from)),
                    wide(max_loads_per_day.map(u64::from)),
                ),
                (
                    "max_spend_per_load",
                    ol.max_spend_per_load,
                    *max_spend_per_load,
                ),
            ] {
                if raised(old, new) {
                    // Spend is money; the other limits are counts.
                    let word = |v: Option<i64>| match v {
                        None => "no cap".to_string(),
                        Some(x) if what == "max_spend_per_load" => money(x),
                        Some(x) => x.to_string(),
                    };
                    self.push(
                        WideningKind::CapRaised,
                        &f,
                        id,
                        what,
                        format!(
                            "Raises the Source {id}'s {what} from {} to {}.",
                            word(old),
                            word(new)
                        ),
                    );
                }
            }
            // Fewer milliseconds between requests is a faster crawl.
            let faster = match (ol.rate_per_host_ms, *rate_per_host_ms) {
                (Some(old), Some(new)) => new < old,
                (Some(_), None) => true,
                (None, Some(_)) | (None, None) => false,
            };
            if faster {
                let word = |v: Option<u64>| {
                    v.map_or_else(|| "the default".to_string(), |ms| format!("{ms} ms"))
                };
                self.push(
                    WideningKind::CapRaised,
                    &f,
                    id,
                    "rate_per_host_ms",
                    format!(
                        "Lets the Source {id} send requests to a host more often: from one every {} to one every {}.",
                        word(ol.rate_per_host_ms),
                        word(*rate_per_host_ms)
                    ),
                );
            }
        }
        // An event trigger is judged across files with its owner seat's
        // team (`trigger_edges`).
        let _judged_across_files = trigger;
        let delete = match cleanup {
            am_domain::CleanupPolicy::Delete => true,
            am_domain::CleanupPolicy::Archive | am_domain::CleanupPolicy::Keep => false,
        };
        if delete && b.is_none_or(|o| o.cleanup != am_domain::CleanupPolicy::Delete) {
            self.push(
                WideningKind::CleanupDelete,
                &f,
                id,
                "delete",
                format!(
                    "Sets the Source {id} to delete each dropped file permanently after its load, instead of moving it to drop-archive/."
                ),
            );
        }
        if *render && !b.is_some_and(|o| o.render) {
            self.push(
                WideningKind::SourceChanged,
                &f,
                id,
                "render",
                format!("Has the Source {id} render pages in a browser started on this Mac."),
            );
        }
    }

    // ---- skills/<id>/

    fn skill(&mut self, id: &str, b: Option<&Skill>, a: &Skill) {
        // Instructions only (AD-38): a new skill folder is a skill import.
        let Skill {
            id: _,
            name: _,
            description: _,
            license: _,
            metadata: _,
            asks_for: _,
            body: _,
            references: _,
        } = a;
        if b.is_none() {
            self.push(
                WideningKind::SkillAdded,
                &format!("skills/{id}/SKILL.md"),
                id,
                id,
                format!("Adds the skill {id}, whose instructions seats may be given."),
            );
        }
    }

    // ---- across files

    /// Owning team (owner, 2026-11-24): a table's `team`, and the team of
    /// the seat of the step that declares a document.
    fn owning_teams(&mut self) {
        for (id, t) in &self.a.tables {
            if let Some(o) = self.b.tables.get(id)
                && o.team != t.team
            {
                self.push(
                    WideningKind::OwningTeam,
                    &format!("tables/{id}.yaml"),
                    id,
                    &t.team,
                    format!(
                        "Moves the table {id} from team {} to team {}, which may then write it.",
                        o.team, t.team
                    ),
                );
            }
        }
        let before = document_owners(self.b);
        let after = document_owners(self.a);
        let files = document_files(self.a);
        for (doc, team) in &after {
            if let Some(old) = before.get(doc)
                && old != team
            {
                let file = files.get(doc).cloned().unwrap_or_default();
                self.push(
                    WideningKind::OwningTeam,
                    &file,
                    doc,
                    team,
                    format!(
                        "Moves the document {doc} from team {old} to team {team}, which takes over its versions."
                    ),
                );
            } else if !before.contains_key(doc)
                && let Some(last) = self.patch.last_owners.get(doc)
                && last.versions > 0
                && &last.team != team
            {
                // Story 4.18b (PR 211 question 3): no step declared it
                // before, but its versions are kept; another team's
                // declaration takes them over.
                let file = files.get(doc).cloned().unwrap_or_default();
                let n = last.versions;
                let s = if n == 1 { "" } else { "s" };
                // An empty team: no approved version named its owner.
                let sentence = if last.team.is_empty() {
                    format!(
                        "Declares the document {doc} from team {team}; no step declared it, and no approved version of the config named its owner, so team {team} takes over its {n} version{s}."
                    )
                } else {
                    format!(
                        "Declares the document {doc} again from team {team}; no step declared it, and its last owner was team {}, so team {team} takes over its {n} version{s}.",
                        last.team
                    )
                };
                self.push(WideningKind::OwningTeam, &file, doc, team, sentence);
            }
        }
    }

    /// Every event trigger that starts one team's work from another's
    /// (review round 1), judged on both sides across files: a trigger
    /// added, a workflow's `team:` changed, the producing workflow's team
    /// changed or a Source's owner seat moved each counts when the edge
    /// crosses teams after the write and did not cross the same way before.
    fn trigger_edges(&mut self) {
        // An edge is known by its file too (DR-379 L5): a Source and a
        // workflow sharing an id do not mask each other's triggers.
        let before: BTreeSet<(String, Edge)> = edges(self.b).into_iter().collect();
        for fe in edges(self.a) {
            let (file, (subject, on, from, to)) = &fe;
            if from == to || before.contains(&fe) {
                continue;
            }
            self.push(
                WideningKind::TriggerIntoTeam,
                file,
                subject,
                on,
                format!("Lets {on}, work of team {from}, start {subject} of team {to}."),
            );
        }
    }

    /// Folder and drop-folder files that now leave this Mac (AD-15, AD-30,
    /// AD-39): a seat with linked folders, or a step reading a
    /// local-repository Source, whose seat's model or a fallback is off
    /// this Mac, where before it was not, or the folder or input is new.
    fn cloud_moves(&mut self) {
        let (before, after) = (&self.patch.local_before, &self.patch.local_after);
        let mut found: Vec<(String, String, String, String)> = Vec::new();
        for (id, seat) in &self.a.seats {
            if seat.folders.is_empty() || !off_mac(self.a, seat, after) {
                continue;
            }
            let old = self.b.seats.get(id);
            let was_off = old.is_some_and(|o| off_mac(self.b, o, before));
            for fo in &seat.folders {
                let had = old
                    .is_some_and(|o| o.folders.iter().any(|x| x.id == fo.id && x.path == fo.path));
                if !was_off || !had {
                    found.push((
                        seat_file(id),
                        id.clone(),
                        fo.id.clone(),
                        format!(
                            "The files of the folder {} linked to seat {id} leave this Mac for its model's Account.",
                            fo.id
                        ),
                    ));
                }
            }
        }
        for (wid, wf) in &self.a.workflows {
            for st in &wf.steps {
                let Some(seat_id) = &st.seat else { continue };
                let Some(seat) = self.a.seats.get(seat_id) else {
                    continue;
                };
                if !off_mac(self.a, seat, after) {
                    continue;
                }
                let old_step = self
                    .b
                    .workflows
                    .get(wid)
                    .and_then(|w| w.steps.iter().find(|o| o.id == st.id));
                // The step's seat before the write, in the before snapshot
                // (DR-379 L4): a step moved to a seat already on a cloud
                // model newly sends its records off this Mac.
                let was_off = old_step
                    .and_then(|o| o.seat.as_ref())
                    .and_then(|x| self.b.seats.get(x))
                    .is_some_and(|o| off_mac(self.b, o, before));
                for src in &st.sources {
                    let drop = self
                        .a
                        .sources
                        .get(src)
                        .is_some_and(|s| s.source_type == "local-repository");
                    let had = old_step.is_some_and(|o| o.sources.contains(src));
                    if drop && (!was_off || !had) {
                        let subject = format!("{wid}/{}", st.id);
                        found.push((
                            workflow_file(wid),
                            subject.clone(),
                            src.clone(),
                            format!(
                                "The files dropped in the Source {src}'s folder, read by {subject}, leave this Mac for its model's Account."
                            ),
                        ));
                    }
                }
            }
        }
        for (file, subject, value, sentence) in found {
            self.push(
                WideningKind::FolderToCloud,
                &file,
                &subject,
                &value,
                sentence,
            );
        }
    }

    /// A gate step's or a person reviewer's seat given a model.
    fn gate_seats(&mut self) {
        let mut found = Vec::new();
        for (wid, wf) in &self.a.workflows {
            for st in &wf.steps {
                let subject = format!("{wid}/{}", st.id);
                if st.gate.is_some()
                    && let Some(seat) = &st.seat
                    && self.b.seats.contains_key(seat)
                    && !self.has_model(self.b, seat)
                    && self.has_model(self.a, seat)
                {
                    found.push((workflow_file(wid), subject.clone(), seat.clone()));
                }
                if let Some(r) = st.handoff.as_ref().and_then(|h| h.review.as_ref())
                    && self.b.seats.contains_key(&r.seat)
                    && !self.has_model(self.b, &r.seat)
                    && self.has_model(self.a, &r.seat)
                {
                    found.push((workflow_file(wid), subject, r.seat.clone()));
                }
            }
        }
        for (file, subject, seat) in found {
            self.push(
                WideningKind::GateWeakened,
                &file,
                &subject,
                &seat,
                format!("Gives seat {seat}, a person's seat at {subject}'s human gate, a model, so a model stands where a person reviewed."),
            );
        }
    }
}

/// An event trigger's edge: (the workflow or Source it starts, its `on`,
/// the team whose work `on` names, the team it starts).
type Edge = (String, String, String, String);

/// Every event trigger of `snap` whose `on` names a team's work, with its
/// file.
fn edges(snap: &ConfigSnapshot) -> Vec<(String, Edge)> {
    let mut out = Vec::new();
    let mut add = |file: String, subject: &str, t: &Trigger, to: &str| match t {
        Trigger::Event { on, only_if: _ } => {
            if let Some(from) = event_team(snap, on) {
                out.push((
                    file,
                    (subject.to_string(), on.clone(), from, to.to_string()),
                ));
            }
        }
        // A schedule starts the workflow's own runs, under its caps.
        Trigger::Schedule {
            cron: _,
            timezone: _,
            catch_up: _,
        } => {}
    };
    for (id, wf) in &snap.workflows {
        for t in &wf.triggers {
            add(workflow_file(id), id, t, &wf.team);
        }
    }
    for (id, src) in &snap.sources {
        if let Some(t) = &src.trigger {
            let to = snap
                .seats
                .get(&src.owner_seat)
                .map(|x| x.team.clone())
                .unwrap_or_default();
            add(format!("sources/{id}.yaml"), id, t, &to);
        }
    }
    out
}

/// The team whose work an event names.
fn event_team(snap: &ConfigSnapshot, on: &str) -> Option<String> {
    let (kind, rest) = on.split_once(':')?;
    match kind {
        "workflow_completed" => snap.workflows.get(rest).map(|w| w.team.clone()),
        "step_completed" => {
            let (wf, _) = rest.split_once('/')?;
            snap.workflows.get(wf).map(|w| w.team.clone())
        }
        "document_updated" => document_owners(snap).get(rest).cloned(),
        // Another event names no team's work.
        _other => None,
    }
}

/// The uses per step `settings` themselves set for tool `id`.
fn own_limit(settings: &[BuiltinToolSetting], id: &str) -> Option<u32> {
    settings
        .iter()
        .find(|o| o.id == id)
        .and_then(|o| o.max_uses_per_step)
}

/// A built-in tool's `max_uses_per_step` under `settings`: its override,
/// or its manifest's default (`None`: not a built-in tool).
fn tool_cap(settings: &[BuiltinToolSetting], id: &str) -> Option<u32> {
    own_limit(settings, id)
        .or_else(|| am_domain::tool_manifest::builtin_tool(id).map(|m| m.max_uses_per_step))
}

/// A step's `max_tokens` from `old` to `new` is raised: a larger number,
/// or one set or unset where the engine's own choice (`None`) may be
/// larger or smaller.
fn tokens_raised(old: Option<u32>, new: Option<u32>) -> bool {
    match (old, new) {
        (Some(o), Some(n)) => n > o,
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => false,
    }
}

/// Who runs a capability, for its sentence.
fn provider_words(provider: &str) -> String {
    if provider == am_domain::capability::BUILTIN_PROVIDER {
        "the app's built-in provider".to_string()
    } else {
        format!("the Account {provider}")
    }
}

/// A linked folder's access, for its sentence.
fn access_words(access: Access) -> &'static str {
    match access {
        Access::Read => "to read only (access: read)",
        Access::ReadWrite => "to read and write (access: read_write)",
    }
}

/// Whether `seat`'s model (its own or the company default) or a fallback
/// runs off this Mac; `here`: the Accounts that stay on it (see [`local`]).
fn off_mac(snap: &ConfigSnapshot, seat: &Seat, here: &BTreeSet<String>) -> bool {
    let primary = seat.model.as_ref().or(snap.company.default_model.as_ref());
    primary.is_some_and(|m| !local(m, here)) || seat.fallback.iter().any(|m| !local(m, here))
}

/// Each declared document id → the team of its declaring step's seat.
pub fn document_owners(snap: &ConfigSnapshot) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for wf in snap.workflows.values() {
        for st in &wf.steps {
            if let (Some(doc), Some(seat)) = (&st.document, &st.seat)
                && let Some(x) = snap.seats.get(seat)
            {
                out.insert(doc.clone(), x.team.clone());
            }
        }
    }
    out
}

/// Each declared document id → the workflow file that declares it.
fn document_files(snap: &ConfigSnapshot) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (id, wf) in &snap.workflows {
        for st in &wf.steps {
            if let Some(doc) = &st.document {
                out.insert(doc.clone(), workflow_file(id));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_reads_as_a_decimal() {
        assert_eq!(money(1_500_000), "1.5");
        assert_eq!(money(3_000_000), "3");
        assert_eq!(money(920_000), "0.92");
    }

    #[test]
    fn a_cap_removed_is_raised_and_one_set_where_none_was_is_not() {
        assert!(raised(Some(1), None));
        assert!(raised(Some(1), Some(2)));
        assert!(!raised(Some(2), Some(1)));
        assert!(!raised(None, Some(1)));
    }

    #[test]
    fn a_cloud_tag_on_a_local_account_is_off_this_mac() {
        let m = |a: &str, m: &str| ModelRef {
            account: a.into(),
            model: m.into(),
        };
        let none = BTreeSet::new();
        assert!(local(&m("local-ollama", "small"), &none));
        assert!(!local(&m("local-ollama", "big:cloud"), &none));
        assert!(!local(&m("local-ollama", "big-cloud"), &none));
        assert!(!local(&m("cloud", "x"), &none));
        let here = BTreeSet::from(["bench".to_string()]);
        assert!(local(&m("bench", "small"), &here));
        assert!(!local(&m("bench", "big:cloud"), &here));
        assert!(!local(&m("cloud", "x"), &here));
    }
}
