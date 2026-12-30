//! Story 5.9 (R9, R10, R19; AD-9, AD-11, AD-46, AD-48): what a seat has, can
//! be given and can touch, computed from what ToolGate and the egress client
//! use: the seat's grants as the loader expanded them, the built-in tools'
//! manifests, the connectors' declared classes and addresses, the seat's
//! allowed hosts and where its Accounts send their calls. Nothing here
//! decides: a tool is refused or run by ToolGate alone.
//!
//! What is not known is said, never left out: an Account this Mac does not
//! have still counts as a way off it.

use std::collections::BTreeSet;

use am_api::{
    LeaveDto, LibraryRowDto, SeatChangeDto, SeatTouchDto, SendDto, ToolChipDto, ToolGroupDto,
};
use am_config::user_accounts::LoadedAccounts;
use am_config::{ConfigSnapshot, McpServer, McpTool, ModelRef, Seat};
use am_domain::capability::{
    AccountKind, BUILTIN_PROVIDER, Capability, FOLDER_WRITE_TOOL, SKILL_TOOL, capability_of_tool,
};
use am_domain::tool_manifest::{ActionClass, NetworkNeed, builtin_tool};
use am_domain::{Access, ModelCapabilities};

use crate::accounts::one_line;
use crate::prices::Place;

/// What a seat never does with no tool that sends or posts (EXPERIENCE.md).
const NEVER_SENDS: [&str; 2] = ["email", "posts"];
/// What a seat with one never does: each call waits for a person.
const NEVER_UNASKED: &str = "sending or posting before you approve the call";
/// What a seat never does, whatever it is given (EXPERIENCE.md).
const NEVER: [&str; 2] = [
    "files outside the project and its linked folders",
    "deleting or moving a file in a linked folder",
];
/// The built-in tools a seat's file grants by naming them.
pub(crate) const NAMED_TOOLS: [&str; 2] = ["draft_message", "propose_change"];
const READERS: [&str; 4] = ["read_website", "read_url", "read_file", "arxiv"];
/// Every built-in tool in the order its chips are drawn, and its name.
const NAMES: [(&str, &str); 21] = [
    ("read_website", "Read website"),
    ("read_url", "Read URL"),
    ("read_file", "Read file"),
    ("arxiv", "arXiv"),
    ("web_search", "Web search"),
    ("list_files", "List files"),
    ("search_knowledge", "Search knowledge"),
    ("write_file", "Write file"),
    ("workspace_read", "Read workspace"),
    ("workspace_write", "Write workspace"),
    ("table_read", "Read tables"),
    ("table_write", "Write tables"),
    ("write_document", "Write document"),
    ("remember", "Remember"),
    ("ask_seat", "Ask a seat"),
    ("calculate", "Calculate"),
    ("stats", "Statistics"),
    ("query_table", "Query a table"),
    ("draft_message", "Draft message"),
    ("propose_change", "Propose a change"),
    ("read_skill_file", "Read skill file"),
];

/// A project's config and this Mac's Accounts, as they are now.
pub(crate) struct View<'a> {
    pub(crate) snapshot: &'a ConfigSnapshot,
    pub(crate) accounts: &'a LoadedAccounts,
    /// The keyless Accounts of this Mac that stay on it (story 5.5b).
    pub(crate) here: &'a BTreeSet<String>,
}

pub(crate) fn tool_name(id: &str) -> String {
    NAMES
        .iter()
        .find(|(t, _)| *t == id)
        .map_or_else(|| one_line(id), |(_, name)| name.to_string())
}

/// A capability as the library and its confirmation name it.
pub(crate) fn capability_name(c: Capability) -> &'static str {
    match c {
        Capability::WebSearch => "Web search",
        Capability::Browse => "Browse & read pages",
        Capability::Crawl => "Crawl",
        Capability::FolderAccess => "Folder access",
        Capability::Files => "Files workspace",
        Capability::Tables => "Tables",
        Capability::WriteDocuments => "Write documents",
        Capability::Memory => "Memory",
        Capability::HandoffAsk => "Hand-off & ask",
        Capability::Calculate => "Calculate & analyse",
    }
}

/// `a`, `a and b`, `a, b and c`.
pub(crate) fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// `micro` with at least two decimals (`52.50`), and more only when it has
/// them.
pub(crate) fn money(micro: i64) -> String {
    let text = am_domain::money::units(micro);
    match text.split_once('.') {
        None => format!("{text}.00"),
        Some((_, d)) if d.len() == 1 => format!("{text}0"),
        Some(_) => text,
    }
}

impl View<'_> {
    pub(crate) fn person(&self, seat: &Seat) -> bool {
        seat.role == crate::routing::HUMAN_ROLE
    }

    /// The Account that runs `c` for `seat`; `None` for the built-in one.
    pub(crate) fn provider<'s>(&self, seat: &'s Seat, c: Capability) -> Option<&'s str> {
        seat.capabilities
            .get(&c)
            .map(|s| s.provider.as_str())
            .filter(|p| *p != BUILTIN_PROVIDER)
    }

    pub(crate) fn is_on(&self, seat: &Seat, c: Capability) -> bool {
        seat.capabilities.get(&c).is_some_and(|s| s.on)
    }

    /// The connector tool `<server>/<tool>`.
    pub(crate) fn connector(&self, id: &str) -> Option<(&McpServer, &McpTool)> {
        let (server, tool) = id.split_once('/')?;
        let server = self
            .snapshot
            .tools()
            .mcp_servers
            .iter()
            .find(|s| s.id == server)?;
        Some((server, server.tools.iter().find(|t| t.name == tool)?))
    }

    /// Where a connector's calls go: its address, or the program itself when
    /// it runs here. What a program says of its network use is its own word:
    /// nothing holds it to that, so it is always a way out.
    fn connector_host(&self, server: &McpServer) -> String {
        let id = &server.id;
        if server.transport == "http" {
            let endpoint = server
                .url
                .as_deref()
                .and_then(|url| am_net::url_endpoint(url).ok());
            return endpoint.map_or_else(|| format!("the connector {id}"), |e| e.host);
        }
        match server.network.as_deref().map(str::trim) {
            Some("none") => format!(
                "the connector {id} (it says it uses no network; the app does not check that)"
            ),
            Some(says) => format!("the connector {id} ({})", one_line(says)),
            None => format!("the connector {id} (it does not say where)"),
        }
    }

    /// Where a model's calls go off this Mac; `None` when they stay on it.
    fn off_mac(&self, m: &ModelRef) -> Option<String> {
        let named = || format!("the Account {}", one_line(&m.account));
        match crate::prices::locality(self.accounts, "", m, "") {
            Ok(place) => {
                if place.local() && am_domain::net::forwards_off_this_mac(&m.model) {
                    return Some("Ollama's cloud service".into());
                }
                match place {
                    Place::Reserved => None,
                    Place::Listed { endpoint, .. } => (!endpoint.loopback
                        || !self.here.contains(&m.account))
                    .then_some(endpoint.host),
                }
            }
            // Not on this Mac: its id may still name a provider with one
            // fixed address.
            Err(_) if self.accounts.accounts.get(&m.account).is_none() => Some(
                crate::accounts::endpoint_of(&m.account, None, "base_url")
                    .map_or_else(|_| named(), |e| e.host),
            ),
            Err(_) => Some(named()),
        }
    }

    /// The seat's models: its own (or the company's default) and its
    /// fallbacks.
    fn models<'s>(&'s self, seat: &'s Seat) -> impl Iterator<Item = &'s ModelRef> {
        self.model(seat).into_iter().chain(&seat.fallback)
    }

    /// The model it asks first.
    pub(crate) fn model<'s>(&'s self, seat: &'s Seat) -> Option<&'s ModelRef> {
        seat.model
            .as_ref()
            .or(self.snapshot.company().default_model.as_ref())
    }

    /// The provider an Account calls; its own id when this Mac does not have
    /// the Account.
    fn provider_id<'s>(&'s self, account: &'s str) -> &'s str {
        crate::routing::provider_of(account, self.accounts).unwrap_or(account)
    }

    /// [`Self::model_hosts`], each with its provider's name when it has one:
    /// `Anthropic (api.anthropic.com)`.
    pub(crate) fn model_places(&self, seat: &Seat) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for m in self.models(seat) {
            let Some(host) = self.off_mac(m) else {
                continue;
            };
            let place = match self.provider_id(&m.account) {
                "anthropic" => format!("Anthropic ({host})"),
                "openai" => format!("OpenAI ({host})"),
                _ => host,
            };
            if !out.contains(&place) {
                out.push(place);
            }
        }
        out
    }

    /// Which files the seat's model gets as they are (AD-31): what the
    /// capability files say, else what its adapter goes by.
    pub(crate) fn file_reads(&self, seat: &Seat) -> ModelCapabilities {
        let Some(m) = self.model(seat) else {
            return ModelCapabilities::default();
        };
        let provider = self.provider_id(&m.account);
        let known = am_config::merged_file_inputs(provider, &m.model, self.snapshot.capabilities())
            .filter(|k| {
                k.reads_pdf.is_some()
                    || k.reads_images.is_some()
                    || k.reads_office.is_some()
                    || k.reads_audio.is_some()
            });
        match known {
            Some(known) => known.inputs().reads,
            None => ModelCapabilities {
                reads_pdf: provider == "anthropic",
                reads_images: provider == "anthropic",
                ..ModelCapabilities::default()
            },
        }
    }

    /// An Account by the name this Mac has for it, else its id.
    pub(crate) fn account_name(&self, id: &str) -> String {
        let named = self
            .accounts
            .accounts
            .get(id)
            .and_then(|a| a.name.as_deref());
        one_line(named.unwrap_or(id))
    }

    /// The host an Account of a search or crawl service calls, or the
    /// Account itself when its address is not known here.
    pub(crate) fn service_host(&self, id: &str) -> String {
        self.accounts
            .accounts
            .get(id)
            .and_then(|a| a.base_url.as_deref())
            .and_then(|url| am_net::url_endpoint(url).ok())
            .map(|e| e.host)
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| format!("the provider of the Account {}", one_line(id)))
    }

    /// Every way off this Mac of the seat's models.
    pub(crate) fn model_hosts(&self, seat: &Seat) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for host in self.models(seat).filter_map(|m| self.off_mac(m)) {
            if !out.contains(&host) {
                out.push(host);
            }
        }
        out
    }

    /// What the panel cannot see: a model server on this Mac may pass its
    /// calls on (a plainly named Ollama model can run elsewhere). Only the
    /// server knows, and this read calls nobody.
    fn unseen(&self, seat: &Seat) -> Option<String> {
        let here: BTreeSet<String> = self
            .models(seat)
            .filter(|m| self.off_mac(m).is_none())
            .map(|m| one_line(&m.account))
            .collect();
        (!here.is_empty()).then(|| {
            format!(
                "Counted as staying on this Mac: models of {}. If the program that serves them passes calls on to another computer, that is not shown here.",
                listed(&here.into_iter().collect::<Vec<_>>())
            )
        })
    }

    fn page_hosts(&self, seat: &Seat) -> Vec<String> {
        seat.allowed_hosts
            .iter()
            .map(|h| h.as_str().to_string())
            .collect()
    }

    /// Where search words go with `provider` running the search. A seat's own
    /// Account wins over the project's (owner, 2026-12-29). With none, the
    /// project's is named beside the built-in one: the loaded seat does not
    /// tell `provider: builtin` from no provider.
    fn search_by(&self, provider: Option<&str>) -> String {
        let account = |a: &str| format!("the Account {}", one_line(a));
        match provider {
            Some(p) => account(p),
            None => match self.snapshot.tools().search_provider.as_deref() {
                Some(p) if p != BUILTIN_PROVIDER => {
                    format!(
                        "search engines, or {}, the project's search provider",
                        account(p)
                    )
                }
                _ => "search engines".into(),
            },
        }
    }

    /// Where `seat`'s search words go.
    fn search_host(&self, seat: &Seat) -> String {
        self.search_by(self.provider(seat, Capability::WebSearch))
    }

    // ------------------------------------------------------------ the chips

    /// The seat's tools: exactly its grants.
    pub(crate) fn groups(&self, seat: &Seat) -> Vec<ToolGroupDto> {
        let mut groups = [
            ("built-in", "Built-in", Vec::new()),
            ("connectors", "Connectors", Vec::new()),
            ("readers", "Readers", Vec::new()),
        ];
        if !self.person(seat) {
            let at = |id: &str| NAMES.iter().position(|(t, _)| *t == id);
            let mut grants: Vec<&String> = seat.grants.iter().collect();
            grants.sort_by_key(|id| (at(id).unwrap_or(NAMES.len()), id.as_str()));
            for id in grants {
                let i = match id.as_str() {
                    t if READERS.contains(&t) => 2,
                    t if builtin_tool(t).is_none() => 1,
                    _ => 0,
                };
                groups[i].2.push(self.chip(seat, id));
            }
        }
        groups
            .into_iter()
            .map(|(id, name, chips)| ToolGroupDto {
                id: id.into(),
                name: name.into(),
                chips,
            })
            .collect()
    }

    fn chip(&self, seat: &Seat, id: &str) -> ToolChipDto {
        let (class, hosts) = match builtin_tool(id) {
            Some(m) => (
                m.class,
                match m.network {
                    NetworkNeed::None => Vec::new(),
                    NetworkNeed::SearchProvider => vec![self.search_host(seat)],
                    NetworkNeed::AllowListedHosts => self.page_hosts(seat),
                },
            ),
            // A connector the project does not have is held to the strictest
            // class, as ToolGate holds it.
            None => match self.connector(id) {
                Some((server, tool)) => (tool.class, vec![self.connector_host(server)]),
                None => (ActionClass::ExternalEffect, Vec::new()),
            },
        };
        let (note, remove) = match capability_of_tool(id) {
            _ if id == FOLDER_WRITE_TOOL => (
                "Comes with a linked folder that may be written.".to_string(),
                None,
            ),
            Some(c) => {
                let others: Vec<String> = c
                    .grants()
                    .iter()
                    .filter(|t| *t != id)
                    .map(|t| tool_name(t))
                    .collect();
                let name = capability_name(c);
                (
                    if others.is_empty() {
                        format!("Comes with {name}. Removing it switches {name} off.")
                    } else {
                        format!(
                            "Comes with {name}. Removing it switches {name} off, and {} with it.",
                            listed(&others)
                        )
                    },
                    Some(SeatChangeDto::Capability {
                        capability: c.id().into(),
                        on: false,
                        provider: None,
                    }),
                )
            }
            None if id == SKILL_TOOL => ("Comes with the seat's skills.".into(), None),
            None => (
                "Named in the seat's file.".into(),
                Some(SeatChangeDto::Tool {
                    tool: id.to_string(),
                    on: false,
                }),
            ),
        };
        ToolChipDto {
            id: id.to_string(),
            name: tool_name(id),
            class: class.as_str().into(),
            hosts,
            note,
            remove,
        }
    }

    // ---------------------------------------------------------- the library

    /// This Mac's Accounts of `kind` and the ones the project names.
    pub(crate) fn accounts_of(&self, kind: AccountKind) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self
            .accounts
            .accounts
            .accounts()
            .iter()
            .filter(|a| a.kind == kind)
            .map(|a| a.id.clone())
            .collect();
        if kind == AccountKind::Search {
            out.extend(self.snapshot.tools().search_provider.clone());
        }
        for seat in self.snapshot.seats().values() {
            for (c, setting) in &seat.capabilities {
                if c.provider_kind() == Some(kind) {
                    out.insert(setting.provider.clone());
                }
            }
        }
        out.remove(BUILTIN_PROVIDER);
        out
    }

    /// What one use of `account` costs (AD-9), in the company's currency, or
    /// that it is not known.
    pub(crate) fn price(&self, account: &str) -> String {
        let prices = self.snapshot.prices();
        let provider = self
            .accounts
            .accounts
            .get(account)
            .map_or(account, |a| a.provider.as_str());
        let Some(p) = prices
            .services
            .iter()
            .find(|s| s.id == account)
            .or_else(|| prices.services.iter().find(|s| s.id == provider))
        else {
            return "price not known".into();
        };
        let currency = &self.snapshot.company().currency;
        let rate = prices
            .rates
            .iter()
            .find(|r| r.currency == *currency)
            .map(|r| r.micros_per_usd);
        let (amount, currency) = match rate {
            Some(rate) if currency != "USD" => {
                let micro = i128::from(p.micros_per_unit) * i128::from(rate) / 1_000_000;
                (i64::try_from(micro).unwrap_or(i64::MAX), currency.as_str())
            }
            _ => (p.micros_per_unit, "USD"),
        };
        // Whole hundredths when it is at least one; a smaller price keeps
        // its digits rather than read as nothing.
        let shown = if amount >= 10_000 {
            amount.saturating_add(5_000) / 10_000 * 10_000
        } else {
            amount
        };
        format!("≈ {} {currency} per {}", money(shown), one_line(&p.unit))
    }

    /// What switching `c` on gives, with `provider` running it, as the
    /// library row and the confirmation say it.
    pub(crate) fn capability_words(
        &self,
        seat: &Seat,
        c: Capability,
        provider: Option<&str>,
    ) -> String {
        let through = |to: &str| match provider {
            Some(p) => format!("{to} the Account {}", one_line(p)),
            None => String::new(),
        };
        match c {
            Capability::WebSearch => {
                format!("Search words go to {}.", self.search_by(provider))
            }
            Capability::Browse => {
                let hosts = self.page_hosts(seat);
                let reach = if hosts.is_empty() {
                    "They open no page until a host is allowed".to_string()
                } else {
                    format!("They reach {}", listed(&hosts))
                };
                format!(
                    "Gives Read website, Read URL and arXiv. {reach}{}.",
                    through(", through")
                )
            }
            Capability::Crawl => "Lets its Sources crawl.".into(),
            Capability::FolderAccess => {
                let mut paths: Vec<String> =
                    seat.folders.iter().map(|f| one_line(&f.path)).collect();
                if !seat.knowledge.is_empty() {
                    paths.push("its reference files".into());
                }
                let written = written(seat);
                let gives = if written.is_empty() {
                    "Gives Read file, List files and Search knowledge."
                } else {
                    "Gives Read file, List files, Search knowledge and Write file."
                };
                let mut which = if paths.is_empty() {
                    "It has no linked folder yet".to_string()
                } else {
                    format!("It reads {}", listed(&paths))
                };
                if !written.is_empty() {
                    which.push_str(&format!(", and writes in {}", listed(&written)));
                }
                let hosts = self.model_hosts(seat);
                let leaves = if paths.is_empty() || hosts.is_empty() {
                    String::new()
                } else {
                    format!(" The files it reads go to {}.", listed(&hosts))
                };
                format!("{gives} {which}.{leaves}")
            }
            Capability::Files => "Reads and writes files in its own workspace.".into(),
            Capability::Tables => {
                let names = self.tables(seat);
                if names.is_empty() {
                    "Reads its team's tables and writes the one a step names.".into()
                } else {
                    format!(
                        "Reads {} and writes the table a step names.",
                        listed(&names)
                    )
                }
            }
            Capability::WriteDocuments => "Writes the document a step names.".into(),
            Capability::Memory => "Keeps notes for its later runs.".into(),
            Capability::HandoffAsk => "Asks another seat a question, at that seat's cost.".into(),
            Capability::Calculate => {
                "Gives Calculate, Statistics and Query a table, on this Mac.".into()
            }
        }
    }

    pub(crate) fn connector_words(&self, server: &McpServer, tool: &McpTool) -> String {
        let host = self.connector_host(server);
        let does = match tool.class {
            ActionClass::Read => "Reads.",
            ActionClass::LocalWrite => "Writes on this Mac.",
            ActionClass::ExternalEffect => {
                "Acts outside the app, so each call asks you first and shows what it sends."
            }
        };
        format!("{does} What it is given goes to {host}.")
    }

    /// What the seat can be given: a row for each capability that is off
    /// (the built-in, free provider first), for each Account that could run
    /// one, and for each tool it does not name yet.
    pub(crate) fn library(&self, seat: &Seat) -> Vec<LibraryRowDto> {
        let mut out = Vec::new();
        if self.person(seat) {
            return out;
        }
        for c in Capability::all() {
            // Crawl gives a seat no tool: it is a Source's.
            if c.grants().is_empty() {
                continue;
            }
            let on = self.is_on(seat, c);
            let runs = self.provider(seat, c);
            let class = |c: Capability| {
                let writes = (c == Capability::FolderAccess && !written(seat).is_empty())
                    || c.grants().iter().any(|t| {
                        builtin_tool(t).is_some_and(|m| m.class == ActionClass::LocalWrite)
                    });
                if writes { "local-write" } else { "read" }
            };
            let name = match c {
                Capability::Browse => "Read website, Read URL and arXiv",
                Capability::FolderAccess => "Read file, List files and Search knowledge",
                other => capability_name(other),
            };
            let group = match c {
                Capability::Browse | Capability::FolderAccess => "readers",
                _ => "built-in",
            };
            let row = |provider: Option<&str>| LibraryRowDto {
                id: provider.map_or_else(|| c.id().to_string(), |p| format!("{}:{p}", c.id())),
                group: group.into(),
                name: provider.map_or_else(
                    || name.to_string(),
                    |p| format!("{name}, by {}", one_line(p)),
                ),
                words: self.capability_words(seat, c, provider),
                class: class(c).into(),
                price: provider.map(|p| self.price(p)),
                action: match provider {
                    Some(p) => format!("Use {} for {}", one_line(p), capability_name(c)),
                    None => format!("Switch on {}", capability_name(c)),
                },
                change: SeatChangeDto::Capability {
                    capability: c.id().into(),
                    on: true,
                    provider: provider.map(str::to_string),
                },
            };
            if !on || runs.is_some() {
                out.push(row(None));
            }
            for account in c
                .provider_kind()
                .map(|kind| self.accounts_of(kind))
                .unwrap_or_default()
            {
                if !on || runs != Some(account.as_str()) {
                    out.push(row(Some(&account)));
                }
            }
        }
        let tool = |id: String, group: &str, words: String, class: ActionClass| LibraryRowDto {
            group: group.into(),
            name: tool_name(&id),
            words,
            class: class.as_str().into(),
            price: None,
            action: format!("Add {}", tool_name(&id)),
            change: SeatChangeDto::Tool {
                tool: id.clone(),
                on: true,
            },
            id,
        };
        for id in NAMED_TOOLS {
            if !seat.grants.contains(id) {
                out.push(tool(
                    id.into(),
                    "built-in",
                    named_words(id).into(),
                    ActionClass::LocalWrite,
                ));
            }
        }
        for server in &self.snapshot.tools().mcp_servers {
            for t in &server.tools {
                let id = format!("{}/{}", server.id, t.name);
                if !seat.grants.contains(&id) {
                    out.push(tool(
                        id,
                        "connectors",
                        self.connector_words(server, t),
                        t.class,
                    ));
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ the panel

    /// The tables its team owns or is granted (AD-21).
    fn tables(&self, seat: &Seat) -> Vec<String> {
        self.snapshot
            .tables()
            .values()
            .filter(|t| t.team == seat.team || t.grants.contains(&seat.team))
            .map(|t| one_line(&t.name))
            .collect()
    }

    pub(crate) fn touch(&self, seat: &Seat) -> SeatTouchDto {
        let person = self.person(seat);
        let can_send = !person
            && seat.grants.iter().any(|id| {
                builtin_tool(id)
                    .map(|m| m.class)
                    .or_else(|| self.connector(id).map(|(_, t)| t.class))
                    == Some(ActionClass::ExternalEffect)
            });
        let sending: &[&str] = if can_send {
            &[NEVER_UNASKED]
        } else {
            &NEVER_SENDS
        };
        let never = sending
            .iter()
            .chain(&NEVER)
            .map(|n| (*n).to_string())
            .collect();
        if person {
            return SeatTouchDto {
                reads: Vec::new(),
                writes: Vec::new(),
                sends_out: Vec::new(),
                leaves: Vec::new(),
                never,
                note: None,
                summary: "A person's seat has no tools and no model.".into(),
            };
        }
        let has = |tool: &str| seat.grants.contains(tool);
        let steps: Vec<&am_config::Step> = self
            .snapshot
            .workflows()
            .values()
            .flat_map(|w| &w.steps)
            .filter(|s| s.seat.as_ref() == Some(&seat.id) || s.seats.contains(&seat.id))
            .collect();
        let add = |list: &mut Vec<String>, line: String| {
            if !list.contains(&line) {
                list.push(line);
            }
        };
        let mut sends: Vec<SendDto> = Vec::new();
        let mut send = |host: String, what: String| match sends.iter_mut().find(|s| s.host == host)
        {
            Some(s) if s.what.contains(&what) => {}
            Some(s) => s.what = format!("{}; {what}", s.what),
            None => sends.push(SendDto { host, what }),
        };

        let mut reads = vec!["What its steps are given".to_string()];
        let mut writes = vec!["The result of its steps".to_string()];
        let mut tables = 0;
        let models = self.model_hosts(seat);
        for host in &models {
            send(
                host.clone(),
                "the conversation, with everything it read".into(),
            );
        }
        let pages = seat
            .grants
            .iter()
            .filter_map(|t| builtin_tool(t))
            .any(|m| m.network == NetworkNeed::AllowListedHosts);
        let page_hosts = if pages {
            self.page_hosts(seat)
        } else {
            Vec::new()
        };
        for host in &page_hosts {
            add(&mut reads, format!("Pages on {host}"));
            send(host.clone(), "the addresses of the pages it reads".into());
        }
        if pages && let Some(account) = self.provider(seat, Capability::Browse) {
            send(
                format!("the Account {}", one_line(account)),
                "the addresses of the pages it reads".into(),
            );
        }
        if has("web_search") {
            add(&mut reads, "Search results".into());
            send(self.search_host(seat), "its search words".into());
        }
        // A reviewer is shown what it reviews and what that was made from,
        // rows of the tables it may read included, with no tool (AD-42).
        let reviews = self
            .snapshot
            .workflows()
            .values()
            .flat_map(|w| &w.steps)
            .filter_map(|s| s.handoff.as_ref()?.review.as_ref())
            .any(|r| r.seat == seat.id);
        if reviews {
            add(
                &mut reads,
                "The hand-offs it reviews, with what they were made from".into(),
            );
        }
        let asks_tables = has("table_read") || has("query_table");
        if asks_tables || reviews {
            for name in self.tables(seat) {
                tables += 1;
                add(&mut reads, format!("Table {name}"));
            }
            if tables == 0 && asks_tables {
                add(&mut reads, "Its team's tables, once there is one".into());
            }
        }
        if has("read_file") {
            for f in &seat.folders {
                add(&mut reads, format!("Folder {}", one_line(&f.path)));
            }
            if !seat.knowledge.is_empty() {
                add(&mut reads, "Its reference files".into());
            }
        }
        if has(SKILL_TOOL) {
            add(&mut reads, "Its skills' files".into());
        }
        if has("workspace_read") {
            add(&mut reads, "Its workspace".into());
        }

        // The files that leave this Mac with a cloud model: a linked
        // folder's and its reference files while it may read them, a drop
        // folder's in its steps.
        let mut files: Vec<String> = Vec::new();
        if has("read_file") {
            for f in &seat.folders {
                add(&mut files, format!("Files in {}", one_line(&f.path)));
            }
            if !seat.knowledge.is_empty() {
                add(&mut files, "Its reference files".into());
            }
        }
        for step in &steps {
            for source in &step.sources {
                add(&mut reads, format!("Records of the Source {source}"));
                add(&mut files, format!("Files in the drop folder of {source}"));
            }
            if let Some(id) = step.table.as_ref().filter(|_| has("table_write")) {
                let name = self
                    .snapshot
                    .tables()
                    .get(id)
                    .map_or_else(|| id.clone(), |t| one_line(&t.name));
                add(&mut writes, format!("Table {name}"));
            }
            if let Some(id) = &step.document {
                add(&mut writes, format!("Document {id}"));
            }
        }
        if has(FOLDER_WRITE_TOOL) {
            for folder in written(seat) {
                add(&mut writes, format!("Folder {folder}"));
            }
        }
        for (tool, what) in [
            ("workspace_write", "Its workspace"),
            ("remember", "Its memory"),
            (
                "draft_message",
                "Drafts, which nobody receives until you send them",
            ),
            ("propose_change", "Proposals, which wait for you"),
            ("ask_seat", "Questions to other seats"),
        ] {
            if has(tool) {
                add(&mut writes, what.into());
            }
        }
        for id in seat.grants.iter().filter(|t| builtin_tool(t).is_none()) {
            let Some((server, tool)) = self.connector(id) else {
                continue;
            };
            let id = one_line(id);
            match tool.class {
                ActionClass::Read => add(&mut reads, format!("What {id} returns")),
                ActionClass::LocalWrite => add(&mut writes, format!("What {id} changes")),
                ActionClass::ExternalEffect => {}
            }
            let what = if tool.class == ActionClass::ExternalEffect {
                format!("what it gives {id}, which can send or post, after you approve the call")
            } else {
                format!("what it gives {id}")
            };
            send(self.connector_host(server), what);
        }

        let leaves: Vec<LeaveDto> = files
            .iter()
            .flat_map(|files| {
                models.iter().map(|host| LeaveDto {
                    files: files.clone(),
                    host: host.clone(),
                })
            })
            .collect();
        let count = |n: usize, one: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {one}s"),
        };
        let summary = format!(
            "Can touch · reads {}, {} · writes {} · sends to {} · {}",
            count(page_hosts.len(), "host"),
            count(tables, "table"),
            count(writes.len(), "place"),
            count(sends.len(), "host"),
            if can_send {
                "sends or posts only after you approve the call"
            } else {
                "never email or posts"
            },
        );
        SeatTouchDto {
            reads,
            writes,
            sends_out: sends,
            leaves,
            never,
            note: self.unseen(seat),
            summary,
        }
    }
}

/// The linked folders `seat` may write in.
fn written(seat: &Seat) -> Vec<String> {
    seat.folders
        .iter()
        .filter(|f| f.access == Access::ReadWrite)
        .map(|f| one_line(&f.path))
        .collect()
}

/// What a built-in tool a seat's file names does.
pub(crate) fn named_words(id: &str) -> &'static str {
    match id {
        "draft_message" => "Writes a message as a draft; the app sends nothing.",
        _ => "Suggests a change to the project; it waits for you in the Inbox.",
    }
}
