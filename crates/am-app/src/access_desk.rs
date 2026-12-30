//! Story 5.9 (R9, R10, R19; AD-9, AD-15, AD-16, AD-46): the seat sheet's
//! access desk, the `am_server::AccessDesk` behind Tools & connectors, Budget
//! and "What this seat can touch".
//!
//! - The read is [`crate::touch`]'s, over the project's config and this Mac's
//!   Accounts as they are now. No key is read and nobody is asked.
//! - A list of changes is one edit of the seat's file through the sheet's own
//!   editor ([`crate::config_edit`]): the config writer decides what widens
//!   and refuses it without the person's consent to exactly that. The desk
//!   only says each change in words. A widening none of the changes accounts
//!   for is shown in the writer's own words, never left out.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use am_api::{EditedDto, KeptFileDto, PastedLinksDto, SeatAccessDto, SeatBudgetDto, SeatChangeDto};
use am_config::{ConfigEdit, ConfigSnapshot, EditOp, OnBreach, Seat};
use am_connectors::LocalRepository;
use am_domain::capability::{BUILTIN_PROVIDER, Capability, capability_of_tool};
use am_domain::widening::{Widening, WideningConsent, WideningKind};
use am_domain::{Access, Actor, HostPattern, RuntimeLayout};
use am_server::{AccessDesk, EditRefusal, EditRefusalKind, SetAccessAsk, SetAccessPlan};
use am_store::Store;
use serde_json::Value;

use crate::accounts::one_line;
use crate::config_edit::{ACCESS, BUDGET, Editor, FOLDERS, HOSTS, KNOWLEDGE, LINKS, SKILLS, TOOLS};
use crate::run::PinnedAccounts;
use crate::runtime::Places;
use crate::seat_card::{self, Lists};
use crate::seat_files;
use crate::touch::{NAMED_TOOLS, View, capability_name, money, named_words, tool_name};

/// What the desk works with: the open project.
pub struct AccessDeskParts {
    pub places: Places,
    pub root: PathBuf,
    pub store: Arc<Store>,
    /// The sheet's editor, so a change shares its Undo.
    pub editor: Arc<Editor>,
}

/// The desk over `parts`.
pub fn desk(parts: AccessDeskParts) -> Arc<dyn AccessDesk> {
    Arc::new(Desk(parts))
}

struct Desk(AccessDeskParts);

/// The project's config and this Mac's Accounts, as they are now.
struct Project {
    snapshot: ConfigSnapshot,
    accounts: PinnedAccounts,
    here: BTreeSet<String>,
}

impl Project {
    fn view(&self) -> View<'_> {
        View {
            snapshot: &self.snapshot,
            accounts: &self.accounts.loaded,
            here: &self.here,
        }
    }
}

/// The edit a list of changes makes, and each change in words.
struct Drafted {
    edit: ConfigEdit,
    said: Vec<Said>,
}

/// One change: the widenings it accounts for, its effect in words when it
/// is one of them, and what it does when it gives nothing more.
pub(crate) struct Said {
    pub(crate) kinds: Vec<(WideningKind, String)>,
    pub(crate) effect: String,
    pub(crate) otherwise: String,
}

pub(crate) fn invalid(words: impl std::fmt::Display) -> EditRefusal {
    EditRefusal {
        kind: EditRefusalKind::Invalid,
        words: format!("{words} Nothing was written."),
    }
}

fn no_seat() -> EditRefusal {
    EditRefusal {
        kind: EditRefusalKind::NotFound,
        words: "There is no such seat in this project. Nothing was written.".into(),
    }
}

/// The caps a seat's file has: the key, and the period as a sentence says
/// it. With no cap of their own, runs a trigger starts have `per_run`'s.
const CAPS: [(&str, &str); 4] = [
    ("per_run", "in a run you start"),
    ("scheduled_per_run", "in a run a trigger starts"),
    ("per_week", "a week"),
    ("per_month", "a month"),
];

fn cap_of(seat: &Seat, key: &str) -> Option<i64> {
    let b = seat.budget.as_ref()?;
    match key {
        "per_run" => b.per_run,
        "scheduled_per_run" => b.scheduled_per_run,
        "per_week" => b.per_week,
        _ => b.per_month,
    }
}

pub(crate) fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

/// `micro` as the file's number, refused when a file's number cannot hold
/// it to the last digit.
fn amount(micro: i64) -> Option<Value> {
    if !(0..=1_000_000_000_000_000_000).contains(&micro) {
        return None;
    }
    if micro % 1_000_000 == 0 {
        return Some((micro / 1_000_000).into());
    }
    let number: f64 = am_domain::money::units(micro).parse().ok()?;
    ((number * 1_000_000.0).round() as i64 == micro).then(|| number.into())
}

/// `list` at `key`, or the key taken out when it is empty.
fn whole_list(key: &str, list: Vec<String>) -> EditOp {
    if list.is_empty() {
        EditOp::Remove { path: path(&[key]) }
    } else {
        EditOp::Set {
            path: path(&[key]),
            value: list.into(),
        }
    }
}

impl Desk {
    fn project(&self) -> Result<Project, String> {
        let AccessDeskParts {
            places,
            root,
            store,
            ..
        } = &self.0;
        Ok(Project {
            snapshot: crate::run::snapshot_of(places, root, root, "Nothing was changed")?,
            accounts: PinnedAccounts::read(places, store),
            here: crate::key_use::local_accounts(places),
        })
    }

    /// The project's runtime folder, when this Mac has one.
    fn layout(&self) -> Option<RuntimeLayout> {
        crate::runtime::find_runtime(&self.0.places, &self.0.root).ok()
    }

    /// The config and the runtime folder for a file `id` is given: a seat
    /// that is there and is no person's.
    fn for_files(&self, id: &str) -> Result<(Project, RuntimeLayout), EditRefusal> {
        let project = self
            .project()
            .map_err(|why| invalid(format!("The project's config cannot be read: {why}.")))?;
        let Some(seat) = project.snapshot.seats().get(id) else {
            return Err(no_seat());
        };
        if project.view().person(seat) {
            return Err(invalid("A person's seat keeps no files."));
        }
        let layout = self
            .layout()
            .ok_or_else(|| invalid("The project has no runtime folder on this Mac."))?;
        Ok((project, layout))
    }

    /// The edit of `ask`, on the config as it is now. Every change is
    /// checked before any is written.
    fn draft(&self, ask: &SetAccessAsk) -> Result<Drafted, EditRefusal> {
        self.0.editor.seat_as_read(&ask.seat, &ask.before_sha256)?;
        let project = self
            .project()
            .map_err(|why| invalid(format!("The project's config cannot be read: {why}.")))?;
        let Some(seat) = project.snapshot.seats().get(&ask.seat) else {
            return Err(no_seat());
        };
        let view = project.view();
        if view.person(seat) {
            return Err(invalid("A person's seat has no tools and no budget."));
        }
        if ask.changes.is_empty() {
            return Err(invalid("There is no change to make."));
        }
        let mut tools = seat.tools.clone();
        let mut hosts: Vec<HostPattern> = seat.allowed_hosts.clone();
        let mut ops: Vec<EditOp> = Vec::new();
        let mut said: Vec<Said> = Vec::new();
        let mut lists = Lists::of(seat);
        let layout = self.layout();
        let after = with_hosts(seat, &ask.changes);
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for change in &ask.changes {
            let about = match change {
                SeatChangeDto::Capability { capability, .. } => format!("capability {capability}"),
                SeatChangeDto::Tool { tool, .. } => format!("tool {tool}"),
                SeatChangeDto::Host { host, .. } => format!("host {}", host.to_lowercase()),
                SeatChangeDto::Cap { cap, .. } => format!("cap {cap}"),
                SeatChangeDto::OnBreach { .. } => "on breach".into(),
                SeatChangeDto::LinkFolder { path } => format!("folder at {path}"),
                // Written in and taken off are one thing about a folder.
                SeatChangeDto::FolderAccess { folder, .. }
                | SeatChangeDto::UnlinkFolder { folder } => format!("folder {folder}"),
                SeatChangeDto::TextFallback { .. } => "text fallback".into(),
                SeatChangeDto::Skill { skill, .. } => format!("skill {skill}"),
                SeatChangeDto::AddLink { url, .. } | SeatChangeDto::RemoveLink { url } => {
                    format!("link {}", url.trim())
                }
                SeatChangeDto::Reference { file, .. } => format!("reference file {file}"),
            };
            if !seen.insert(about.clone()) {
                return Err(invalid(format!(
                    "The {} is changed twice.",
                    one_line(&about)
                )));
            }
            said.push(match change {
                SeatChangeDto::Capability {
                    capability,
                    on,
                    provider,
                } => capability_change(
                    &view,
                    (seat, &after),
                    capability,
                    *on,
                    provider.as_deref(),
                    &mut tools,
                    &mut ops,
                )?,
                SeatChangeDto::Tool { tool, on } => {
                    tool_change(&view, seat, tool, *on, &mut tools)?
                }
                SeatChangeDto::Host { host, on } => host_change(seat, host, *on, &mut hosts)?,
                SeatChangeDto::Cap { cap, micro } => {
                    cap_change(&view, seat, cap, *micro, &ask.changes, &mut ops)?
                }
                SeatChangeDto::OnBreach { stop } => {
                    ops.push(EditOp::Set {
                        path: path(&["budget", "on_breach"]),
                        value: if *stop { "stop" } else { "ask" }.into(),
                    });
                    Said {
                        kinds: vec![(WideningKind::CapRaised, "budget on_breach".into())],
                        effect: format!(
                            "{} asks you when it reaches its budget, where it stopped before.",
                            one_line(&seat.name)
                        ),
                        otherwise: format!(
                            "{} {} when it reaches its budget.",
                            one_line(&seat.name),
                            if *stop { "stops" } else { "asks you" }
                        ),
                    }
                }
                SeatChangeDto::LinkFolder { path } => {
                    seat_card::link_folder(&view, seat, &self.0.root, path, &mut lists)?
                }
                SeatChangeDto::FolderAccess { folder, write } => {
                    seat_card::folder_access(seat, &self.0.root, folder, *write, &mut lists)?
                }
                SeatChangeDto::UnlinkFolder { folder } => {
                    seat_card::unlink_folder(seat, folder, &mut lists)?
                }
                SeatChangeDto::TextFallback { on } => {
                    seat_card::text_fallback(&view, seat, *on, &mut ops)
                }
                SeatChangeDto::Skill { skill, on } => {
                    seat_card::skill(&view, seat, skill, *on, &mut lists)?
                }
                SeatChangeDto::AddLink { title, url, group } => {
                    seat_card::add_link(&after, title, url, group.as_deref(), &mut lists)?
                }
                SeatChangeDto::RemoveLink { url } => seat_card::remove_link(seat, url, &mut lists)?,
                SeatChangeDto::Reference { file, on } => {
                    seat_card::reference(layout.as_ref(), seat, file, *on, &mut lists)?
                }
            });
        }
        ops.extend(lists.ops());
        if tools != seat.tools {
            ops.push(whole_list("tools", tools));
        }
        if hosts != seat.allowed_hosts {
            let list = hosts.iter().map(|h| h.as_str().to_string()).collect();
            ops.push(whole_list("allowed_hosts", list));
        }
        if ops.is_empty() || !changes_something(seat, &ask.changes) {
            return Err(EditRefusal {
                kind: EditRefusalKind::NoChange,
                words: "The seat is like that already. Nothing was written.".into(),
            });
        }
        Ok(Drafted {
            edit: ConfigEdit {
                file: format!("seats/{}.md", ask.seat),
                ops,
                body: None,
            },
            said,
        })
    }
}

/// Whether any of `changes` is not how `seat` is already.
fn changes_something(seat: &Seat, changes: &[SeatChangeDto]) -> bool {
    changes.iter().any(|change| match change {
        SeatChangeDto::Capability {
            capability,
            on,
            provider,
        } => Capability::parse(capability)
            .and_then(|c| seat.capabilities.get(&c))
            .is_none_or(|now| {
                now.on != *on
                    || (*on && now.provider != provider.as_deref().unwrap_or(BUILTIN_PROVIDER))
            }),
        SeatChangeDto::Tool { tool, on } => seat.tools.contains(tool) != *on,
        SeatChangeDto::Host { host, on } => {
            seat.allowed_hosts
                .iter()
                .any(|h| h.as_str() == host.to_lowercase())
                != *on
        }
        SeatChangeDto::Cap { cap, micro } => cap_of(seat, cap) != *micro,
        SeatChangeDto::OnBreach { stop } => {
            let stops = seat
                .budget
                .as_ref()
                .is_some_and(|b| b.on_breach == OnBreach::Stop);
            stops != *stop
        }
        // Each was refused above when there is nothing to add or take off.
        SeatChangeDto::LinkFolder { .. }
        | SeatChangeDto::UnlinkFolder { .. }
        | SeatChangeDto::AddLink { .. }
        | SeatChangeDto::RemoveLink { .. } => true,
        SeatChangeDto::FolderAccess { folder, write } => seat
            .folders
            .iter()
            .any(|f| f.id == *folder && (f.access == Access::ReadWrite) != *write),
        SeatChangeDto::TextFallback { on } => seat.text_fallback != *on,
        SeatChangeDto::Skill { skill, on } => seat.skills.contains(skill) != *on,
        SeatChangeDto::Reference { file, on } => {
            seat.knowledge.iter().any(|k| k.file == *file) != *on
        }
    })
}

/// `seat` with the hosts `changes` allow and take away.
fn with_hosts(seat: &Seat, changes: &[SeatChangeDto]) -> Seat {
    let mut after = seat.clone();
    for change in changes {
        let SeatChangeDto::Host { host, on } = change else {
            continue;
        };
        // One that is no host refuses the whole list on its own.
        let Ok(pattern) = HostPattern::parse(host) else {
            continue;
        };
        after.allowed_hosts.retain(|h| *h != pattern);
        if *on {
            after.allowed_hosts.push(pattern);
        }
    }
    after
}

/// A capability switched on, handed to another provider, or switched off
/// with every tool of it the seat's file names (the config would not load
/// with one left). `after` is the seat with the hosts of the same list: its
/// readers reach those too.
fn capability_change(
    view: &View<'_>,
    (seat, after): (&Seat, &Seat),
    id: &str,
    on: bool,
    provider: Option<&str>,
    tools: &mut Vec<String>,
    ops: &mut Vec<EditOp>,
) -> Result<Said, EditRefusal> {
    let Some(c) = Capability::parse(id) else {
        return Err(invalid(format!("{} is not a capability.", one_line(id))));
    };
    let name = capability_name(c);
    let provider = provider.filter(|p| *p != BUILTIN_PROVIDER);
    if let Some(p) = provider {
        let known = c
            .provider_kind()
            .is_some_and(|kind| view.accounts_of(kind).contains(p));
        if !on || !known {
            return Err(invalid(format!(
                "The Account {} does not run {name}.",
                one_line(p)
            )));
        }
    }
    ops.push(EditOp::Set {
        path: path(&["capabilities", c.id(), "on"]),
        value: on.into(),
    });
    match provider {
        Some(p) => ops.push(EditOp::Set {
            path: path(&["capabilities", c.id(), "provider"]),
            value: p.into(),
        }),
        None if on && view.provider(seat, c).is_some() => ops.push(EditOp::Set {
            path: path(&["capabilities", c.id(), "provider"]),
            value: BUILTIN_PROVIDER.into(),
        }),
        None => {}
    }
    if !on {
        tools.retain(|t| capability_of_tool(t) != Some(c));
    }
    let mut kinds = vec![(WideningKind::CapabilityOn, c.id().to_string())];
    kinds.extend(
        c.grants()
            .into_iter()
            .chain((c == Capability::FolderAccess).then(|| "write_file".to_string()))
            .map(|t| (WideningKind::ToolGranted, t)),
    );
    kinds.push((
        WideningKind::CapabilityProvider,
        provider.unwrap_or(BUILTIN_PROVIDER).to_string(),
    ));
    let who = one_line(&seat.name);
    let gets = if view.is_on(seat, c) { "keeps" } else { "gets" };
    let words = view.capability_words(after, c, provider);
    let effect = match provider {
        Some(p) => format!(
            "{}{who} {gets} {name}, run by the Account {} ({}). {words}",
            seat_card::account_first(view, seat, c, provider),
            one_line(p),
            view.price(p)
        ),
        None => format!("{who} {gets} {name}. {words}"),
    };
    let otherwise = if on {
        effect.clone()
    } else {
        format!("{who} loses {name}.")
    };
    Ok(Said {
        kinds,
        effect,
        otherwise,
    })
}

fn tool_change(
    view: &View<'_>,
    seat: &Seat,
    id: &str,
    on: bool,
    tools: &mut Vec<String>,
) -> Result<Said, EditRefusal> {
    let shown = one_line(id);
    if let Some(c) = capability_of_tool(id) {
        return Err(invalid(format!(
            "{} comes with {}: switch that instead.",
            tool_name(id),
            capability_name(c)
        )));
    }
    let words = match view.connector(id) {
        Some((server, tool)) => view.connector_words(server, tool),
        None if NAMED_TOOLS.contains(&id) => named_words(id).to_string(),
        // One the project no longer has can still be taken off.
        None if !on && tools.iter().any(|t| t == id) => String::new(),
        None => {
            return Err(invalid(format!(
                "There is no tool {shown} in this project."
            )));
        }
    };
    tools.retain(|t| t != id);
    if on {
        // Kept where it was when the seat has it.
        if seat.tools.iter().any(|t| t == id) {
            *tools = seat.tools.clone();
        } else {
            tools.push(id.to_string());
        }
    }
    Ok(Said {
        kinds: vec![(WideningKind::ToolGranted, id.to_string())],
        effect: format!("{} gets {}. {words}", one_line(&seat.name), tool_name(id)),
        otherwise: if on {
            format!("{} keeps {}. {words}", one_line(&seat.name), tool_name(id))
        } else {
            format!("{} loses {}.", one_line(&seat.name), tool_name(id))
        },
    })
}

fn host_change(
    seat: &Seat,
    host: &str,
    on: bool,
    hosts: &mut Vec<HostPattern>,
) -> Result<Said, EditRefusal> {
    let pattern = HostPattern::parse(host).map_err(|e| {
        let hint = e
            .host_hint()
            .map(|h| format!(" Write the host only: {h}."))
            .unwrap_or_default();
        invalid(format!(
            "{} is not a host the seat can be allowed: {e}.{hint}",
            one_line(host)
        ))
    })?;
    let has = hosts.contains(&pattern);
    if on && !has {
        hosts.push(pattern.clone());
    }
    if !on {
        if !has {
            return Err(invalid(format!(
                "{} is not one of the seat's allowed hosts.",
                pattern.as_str()
            )));
        }
        hosts.retain(|h| *h != pattern);
    }
    let every = if pattern.is_wildcard() {
        " That is every site under it."
    } else {
        ""
    };
    let who = one_line(&seat.name);
    let name = pattern.as_str();
    let effect =
        format!("{who}'s readers may open pages on {name}, and send it their addresses.{every}");
    Ok(Said {
        kinds: vec![(WideningKind::HostAdded, name.to_string())],
        otherwise: if on {
            effect.clone()
        } else {
            format!("{name} is taken off {who}'s allowed hosts.")
        },
        effect,
    })
}

/// The cap `key` once `changes` are made.
fn cap_after(seat: &Seat, changes: &[SeatChangeDto], key: &str) -> Option<i64> {
    changes
        .iter()
        .find_map(|c| match c {
            SeatChangeDto::Cap { cap, micro } if cap == key => Some(*micro),
            _ => None,
        })
        .unwrap_or_else(|| cap_of(seat, key))
}

fn cap_change(
    view: &View<'_>,
    seat: &Seat,
    key: &str,
    micro: Option<i64>,
    changes: &[SeatChangeDto],
    ops: &mut Vec<EditOp>,
) -> Result<Said, EditRefusal> {
    let Some((_, period)) = CAPS.iter().find(|(k, _)| *k == key) else {
        return Err(invalid(format!(
            "{} is not a cap of a seat.",
            one_line(key)
        )));
    };
    let now = cap_of(seat, key);
    let at = path(&["budget", key]);
    match micro {
        Some(micro) => {
            let value = amount(micro)
                .ok_or_else(|| invalid("A cap is an amount from 0 up, with at most 6 decimals."))?;
            ops.push(EditOp::Set { path: at, value });
        }
        None if now.is_some() => ops.push(EditOp::Remove { path: at }),
        None => {}
    }
    let who = one_line(&seat.name);
    let currency = &view.snapshot.company().currency;
    // What holds a run a trigger starts today is the lower run cap.
    let held = match key {
        "scheduled_per_run" => now.map(|n| cap_of(seat, "per_run").map_or(n, |run| run.min(n))),
        _ => now,
    };
    let effect = match (held, micro) {
        (Some(old), Some(new)) => format!(
            "{who} may spend up to {} {currency} {period}, {} {currency} more than now.",
            money(new),
            money(new.saturating_sub(old))
        ),
        (Some(old), None) => format!(
            "{who} has no cap on what it spends {period}; it was {} {currency}.",
            money(old)
        ),
        (None, _) => format!("{who} has a cap on what it spends {period}."),
    };
    // The two run caps meet in a run a trigger starts: it has the lower.
    let run = cap_after(seat, changes, "per_run");
    let triggered = cap_after(seat, changes, "scheduled_per_run");
    let lower = run.into_iter().chain(triggered).min();
    let effect = match (key, lower) {
        ("per_run", None) => format!("{effect} Nor has it one in a run a trigger starts."),
        ("per_run", Some(lower)) => format!(
            "{effect} A run a trigger starts may spend up to {} {currency}.",
            money(lower)
        ),
        // Its cap for every run holds it below what it is given here.
        ("scheduled_per_run", Some(lower)) if now.is_some() && micro != Some(lower) => format!(
            "In a run a trigger starts, {who} may spend up to {} {currency}, its cap for any run; the cap for those runs alone was {} {currency}.",
            money(lower),
            money(now.unwrap_or(0))
        ),
        _ => effect,
    };
    Ok(Said {
        kinds: vec![(WideningKind::CapRaised, format!("budget {key}"))],
        effect,
        otherwise: match micro {
            Some(micro) => format!("{who}'s cap is {} {currency} {period}.", money(micro)),
            None => format!("{who} has no cap of its own {period}, as now."),
        },
    })
}

/// One sentence for each change, in order, when any of them widens: one that
/// does not is marked so. Then every widening none of them accounts for, in
/// the classifier's own words; with one there, no change is said to give
/// nothing more, since it may be the cause.
fn effects(seat: &str, said: Vec<Said>, widenings: &[Widening]) -> Vec<String> {
    if widenings.is_empty() {
        return Vec::new();
    }
    let explains = |s: &Said, w: &Widening| {
        w.subject == seat
            && s.kinds
                .iter()
                .any(|(kind, value)| *kind == w.kind && *value == w.value)
    };
    let left: Vec<String> = widenings
        .iter()
        .filter(|w| !said.iter().any(|s| explains(s, w)))
        .map(|w| w.sentence.clone())
        .collect();
    let mark = if left.is_empty() {
        " This gives nothing more."
    } else {
        ""
    };
    let mut out: Vec<String> = said
        .into_iter()
        .map(|s| {
            if widenings.iter().any(|w| explains(&s, w)) {
                s.effect
            } else {
                s.otherwise + mark
            }
        })
        .collect();
    out.extend(left);
    out
}

/// What the toast and Undo call the changes.
fn label(changes: &[SeatChangeDto]) -> &'static str {
    let of = |change: &SeatChangeDto| match change {
        SeatChangeDto::Capability { .. } | SeatChangeDto::Tool { .. } => TOOLS,
        SeatChangeDto::Host { .. } => HOSTS,
        SeatChangeDto::Cap { .. } | SeatChangeDto::OnBreach { .. } => BUDGET,
        SeatChangeDto::LinkFolder { .. }
        | SeatChangeDto::FolderAccess { .. }
        | SeatChangeDto::UnlinkFolder { .. }
        | SeatChangeDto::TextFallback { .. } => FOLDERS,
        SeatChangeDto::Skill { .. } => SKILLS,
        SeatChangeDto::AddLink { .. } | SeatChangeDto::RemoveLink { .. } => LINKS,
        SeatChangeDto::Reference { .. } => KNOWLEDGE,
    };
    let first = changes.first().map_or(ACCESS, of);
    if changes.iter().all(|c| of(c) == first) {
        first
    } else {
        ACCESS
    }
}

impl AccessDesk for Desk {
    fn access(&self, id: &str) -> Result<Option<SeatAccessDto>, String> {
        if !crate::config_edit::plain_id(id) {
            return Ok(None);
        }
        // Hashed before the load, so the hash is never newer than what is
        // shown: a change between the two refuses the next change.
        let bytes = std::fs::read(self.0.root.join(format!("seats/{id}.md")));
        let project = self.project()?;
        let Some(seat) = project.snapshot.seats().get(id) else {
            return Ok(None);
        };
        let bytes = bytes.map_err(|e| format!("seats/{id}.md cannot be read: {e}"))?;
        let view = project.view();
        let budget = seat.budget.clone().unwrap_or_default();
        Ok(Some(SeatAccessDto {
            seat: seat.id.clone(),
            seat_name: seat.name.clone(),
            human: view.person(seat),
            before_sha256: am_config::sha256_hex(&bytes),
            groups: view.groups(seat),
            library: view.library(seat),
            hosts: seat
                .allowed_hosts
                .iter()
                .map(|h| h.as_str().to_string())
                .collect(),
            budget: SeatBudgetDto {
                currency: project.snapshot.company().currency.clone(),
                per_run: budget.per_run,
                scheduled_per_run: budget.scheduled_per_run,
                per_week: budget.per_week,
                per_month: budget.per_month,
                stop_on_breach: budget.on_breach == OnBreach::Stop,
            },
            touch: view.touch(seat),
            card: seat_card::card(&view, seat, &self.0.root, self.layout().as_ref()),
        }))
    }

    fn plan(&self, ask: &SetAccessAsk) -> Result<SetAccessPlan, EditRefusal> {
        let Drafted { edit, said } = self.draft(ask)?;
        let (diff, widenings) = self
            .0
            .editor
            .plan_access(&ask.seat, edit, &ask.before_sha256)?;
        let words = match ask.changes.len() {
            1 => format!("Makes 1 change to what the seat {} can touch.", ask.seat),
            n => format!(
                "Makes {n} changes to what the seat {} can touch, all or none.",
                ask.seat
            ),
        };
        Ok(SetAccessPlan {
            diff,
            words,
            effects: effects(&ask.seat, said, &widenings),
            widenings,
        })
    }

    fn set(
        &self,
        by: Actor,
        ask: SetAccessAsk,
        consent: Option<WideningConsent>,
    ) -> Result<EditedDto, EditRefusal> {
        by_a_person(&by)?;
        let edit = self.draft(&ask)?.edit;
        self.0.editor.set_access(
            by,
            &ask.seat,
            edit,
            &ask.before_sha256,
            consent.as_ref(),
            label(&ask.changes),
        )
    }

    fn keep_file(
        &self,
        by: Actor,
        seat: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<KeptFileDto, EditRefusal> {
        by_a_person(&by)?;
        let (project, layout) = self.for_files(seat)?;
        let seat = &project.snapshot.seats()[seat];
        seat_files::keep(&self.0.store, &layout, by, seat, name, bytes)
    }

    fn paste_links(
        &self,
        by: Actor,
        seat: &str,
        source: &str,
        text: &str,
    ) -> Result<PastedLinksDto, EditRefusal> {
        by_a_person(&by)?;
        let (project, layout) = self.for_files(seat)?;
        let owned = project
            .snapshot
            .sources()
            .get(source)
            .is_some_and(|s| s.owner_seat == seat && s.source_type == LocalRepository::KIND);
        if !owned {
            return Err(invalid(format!(
                "{} is not a drop folder of this seat.",
                one_line(source)
            )));
        }
        let seat = &project.snapshot.seats()[seat];
        seat_files::paste(&self.0.store, &layout, by, seat, source, text)
    }
}

fn by_a_person(by: &Actor) -> Result<(), EditRefusal> {
    if matches!(by, Actor::Human { .. }) {
        return Ok(());
    }
    Err(EditRefusal {
        kind: EditRefusalKind::Refused,
        words: "Only a person changes what a seat can touch. Nothing was written.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amount_is_written_to_the_last_digit_or_refused() {
        assert_eq!(amount(52_500_000), Some(52.5.into()));
        assert_eq!(amount(40_000_000), Some(40.into()));
        assert_eq!(amount(1), Some(0.000001.into()));
        assert_eq!(amount(0), Some(0.into()));
        assert_eq!(amount(-1), None);
        assert_eq!(amount(i64::MAX), None);
    }

    /// A widening no change accounts for is still shown.
    #[test]
    fn an_unexplained_widening_is_shown_in_the_classifiers_words() {
        let w = |kind, value: &str, sentence: &str| Widening {
            kind,
            file: "seats/a.md".into(),
            subject: "a".into(),
            value: value.into(),
            sentence: sentence.into(),
        };
        let said = vec![
            Said {
                kinds: vec![(WideningKind::ToolGranted, "x/y".into())],
                effect: "A gets x/y.".into(),
                otherwise: "A keeps x/y.".into(),
            },
            Said {
                kinds: vec![(WideningKind::HostAdded, "site.example".into())],
                effect: "not a widening".into(),
                otherwise: "The host is taken off.".into(),
            },
        ];
        let found = [
            w(
                WideningKind::ToolGranted,
                "x/y",
                "Gives seat a the tool x/y.",
            ),
            w(WideningKind::FolderToCloud, "docs", "The files leave."),
        ];
        assert_eq!(
            effects("a", said, &found),
            ["A gets x/y.", "The host is taken off.", "The files leave."]
        );
    }
}
