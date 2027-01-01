//! One reader per file kind of the project layout (Structural Seed). Each
//! reads a parsed node tree into its entity, reports problems at their line
//! and records the references it makes for the cross-file check.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use am_domain::CleanupPolicy;
use am_domain::capability::{
    self, AccountKind, BUILTIN_PROVIDER, Capability, FOLDER_WRITE_TOOL, LEGACY_FOLDER_ACCESS_KEY,
    SKILL_TOOL, capability_of_tool,
};
use am_domain::config_names::is_config_id;
use am_domain::tool_manifest::{ActionClass, builtin_tool, builtin_tool_ids};
use am_domain::workspace::Access;

use crate::checks;
use crate::cron;
use crate::direction::{GOAL_PERIODS, is_target, parse_day};
use crate::entities::*;
use crate::fields::{Fields, Text, fields, parse_duration, unique};
use crate::finding::Report;
use crate::hats::HatLine;
use crate::node::{self, Kind, Node};
use crate::refs::{HostTarget, RESERVED_ACCOUNTS, RefKind, Refs, StepWrites, Tree};

const WEEKDAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const MODEL_PROVIDERS: &[&str] = &[
    "anthropic",
    "openai",
    "openai-compatible",
    "lmstudio",
    "ollama",
];
const COLUMN_TYPES: &[&str] = &[
    "text", "number", "integer", "boolean", "date", "datetime", "url", "status", "json",
];

/// The top-level keys of `company.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const COMPANY_KEYS: &[&str] = &[
    "schema_version",
    "project_id",
    "name",
    "description",
    "timezone",
    "currency",
    "week_start",
    "max_chain_depth",
    "max_chain_spend",
    "budget",
    "default_model",
    "teams",
    "hats",
    "goals",
    "guidance",
];

/// The top-level keys of this Mac's user Accounts file (`accounts.yaml`), in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const ACCOUNTS_KEYS: &[&str] = &[
    "schema_version",
    "accounts",
    "local_windows",
    "call_timeouts",
];

/// The top-level keys of `models/prices.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const PRICES_KEYS: &[&str] =
    &["schema_version", "updated", "models", "services", "rates"];

/// The top-level keys of `models/capabilities.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const CAPABILITIES_KEYS: &[&str] = &["schema_version", "models"];

/// The top-level keys of `tools.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const TOOLS_KEYS: &[&str] = &["schema_version", "search", "builtin", "mcp_servers"];

/// The top-level keys of a skill's `SKILL.md` frontmatter, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const SKILL_KEYS: &[&str] = &[
    "name",
    "description",
    "license",
    "metadata",
    "allowed-tools",
];

/// The top-level keys of a seat file's frontmatter, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const SEAT_KEYS: &[&str] = &[
    "schema_version",
    "id",
    "name",
    "role",
    "team",
    "description",
    "reports_to",
    "goal",
    "backstory",
    "avatar",
    "model",
    "fallback",
    "capabilities",
    "skills",
    "tools",
    "tool_limits",
    "budget",
    "knowledge",
    "links",
    "allowed_hosts",
    "folders",
    "text_fallback",
];

/// The `tools.yaml` key retired by the schema_version 2 migration (story
/// 1.14, AD-48): each seat carries its own `allowed_hosts`.
pub(crate) const RETIRED_EGRESS_HOSTS: &str = "egress_hosts";

/// The top-level keys of `workflows/<id>.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const WORKFLOW_KEYS: &[&str] = &[
    "schema_version",
    "id",
    "name",
    "team",
    "description",
    "triggers",
    "caps",
    "steps",
];

/// The top-level keys of `tables/<id>.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const TABLE_KEYS: &[&str] = &[
    "schema_version",
    "id",
    "name",
    "team",
    "description",
    "key",
    "columns",
    "views",
    "grants",
];

/// The top-level keys of `dashboards/<id>.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const DASHBOARD_KEYS: &[&str] = &[
    "schema_version",
    "id",
    "name",
    "team",
    "description",
    "cards",
];

/// The top-level keys of `sources/<id>.yaml`, in schema order: the loader's allow-list
/// and the writer's canonical order (story 1.8).
pub(crate) const SOURCE_KEYS: &[&str] = &[
    "schema_version",
    "id",
    "name",
    "description",
    "type",
    "owner_seat",
    "account",
    "scope",
    "trigger",
    "limits",
    "cleanup",
    "output",
    "render",
    "terms_checked",
];

/// Story 4.31 (DR-324): a run count cap under a workflow's `caps:`, in
/// `range`; absent, `default`. An empty value is refused (it never
/// switches the cap off); a refused value leaves the default, and the
/// finding stops the load.
fn run_count(rep: &mut Report, c: &Fields, name: &str, (lo, hi): (u32, u32), default: u32) -> u32 {
    if let Some(node) = c.get(name)
        && matches!(node.kind, Kind::Null)
    {
        rep.error(
            node.line,
            format!("'{name}' is empty; it must be a whole number from {lo} to {hi} (this cap is always on)"),
            format!("set `{name}:` to a whole number from {lo} to {hi}, or remove the line for the default of {default}"),
        );
        return default;
    }
    c.int(rep, name, i64::from(lo), i64::from(hi))
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(default)
}

fn value(t: Option<Text>) -> Option<String> {
    t.map(|t| t.value)
}

/// Parses a YAML file (or a seat's frontmatter, shifted by `offset`) and runs
/// the checks every file gets: comments, a mapping at the top,
/// schema_version and secret-looking values.
pub(crate) fn yaml(rep: &mut Report, text: &str, offset: u32) -> Option<Node> {
    let root = match node::parse(text, offset) {
        Ok(root) => root,
        Err(e) => {
            rep.error(
                e.line,
                format!("not valid YAML: {}", e.message),
                "fix the YAML syntax at this line (indentation, a missing ':' or an unclosed quote or bracket)",
            );
            return None;
        }
    };
    checks::comments(rep, &node::comment_lines(text, offset));
    top(rep, root)
}

/// Parses YAML that carries no `schema_version` (a SKILL.md frontmatter in
/// the open Agent Skills format) and runs the comment and secret checks.
pub(crate) fn yaml_plain(rep: &mut Report, text: &str, offset: u32) -> Option<Node> {
    let root = match node::parse(text, offset) {
        Ok(root) => root,
        Err(e) => {
            rep.error(
                e.line,
                format!("not valid YAML: {}", e.message),
                "fix the YAML syntax at this line (indentation, a missing ':' or an unclosed quote or bracket)",
            );
            return None;
        }
    };
    checks::comments(rep, &node::comment_lines(text, offset));
    if root.as_map().is_none() {
        rep.error(
            root.line.max(1 + offset),
            "the frontmatter must hold key: value pairs",
            "write `name: <id>` and `description: …` between the two `---` lines",
        );
        return None;
    }
    checks::secrets(rep, &root);
    Some(root)
}

/// The checks on a parsed document's top level.
fn top(rep: &mut Report, root: Node) -> Option<Node> {
    if root.kind == Kind::Null {
        rep.error(
            1,
            "missing schema_version (the file is empty)",
            format!(
                "add `schema_version: {}` as the first line, then the file's fields",
                checks::SCHEMA_VERSION
            ),
        );
        return None;
    }
    let Some(entries) = root.as_map() else {
        rep.error(
            1 + root.line.saturating_sub(1),
            "the file must hold key: value pairs at the top level",
            format!(
                "start the file with `schema_version: {}`, then one `key: value` per line",
                checks::SCHEMA_VERSION
            ),
        );
        return None;
    };
    checks::schema_version(rep, entries);
    checks::secrets(rep, &root);
    Some(root)
}

/// A per-entity file's optional `id:` must equal its file stem.
fn id_is_stem(rep: &mut Report, f: &Fields, stem: &str, ext: &str) {
    if let Some(id) = f.text(rep, "id")
        && id.value != stem
    {
        rep.error(
            id.line,
            format!("id '{}' does not match the file name '{stem}'", id.value),
            format!(
                "remove `id:` (the file name is the id) or rename the file to {}.{ext}",
                id.value
            ),
        );
    }
}

fn timezone(rep: &mut Report, t: &Text) -> bool {
    if jiff::tz::TimeZone::get(&t.value).is_ok() {
        return true;
    }
    rep.error(
        t.line,
        format!("unknown time zone '{}'", t.value),
        "use an IANA time zone name such as UTC or Area/City",
    );
    false
}

/// An https URL, or plain http only to this Mac (host exactly `127.0.0.1`
/// or `localhost`); never with a user name or password in it.
fn web_url(rep: &mut Report, t: &Text, name: &str) -> bool {
    let ok = url::Url::parse(&t.value).is_ok_and(|u| {
        let no_userinfo = u.username().is_empty() && u.password().is_none();
        let host = u.host_str().unwrap_or("");
        no_userinfo
            && match u.scheme() {
                "https" => !host.is_empty(),
                "http" => host == "127.0.0.1" || host == "localhost",
                _ => false,
            }
    });
    if !ok {
        rep.error(
            t.line,
            format!(
                "'{name}' must be an https URL, or an http URL on 127.0.0.1 or localhost, with no user name or password"
            ),
            format!(
                "set `{name}:` to https://… (or http://127.0.0.1:<port> or http://localhost:<port> for a server on this Mac)"
            ),
        );
    }
    ok
}

/// An MCP server's `url` (AD-12, AD-26): `https://…`, or
/// `http://127.0.0.1:<port>[/path]` with an explicit port for a server on
/// this Mac. The egress client pins an MCP server to exactly that endpoint
/// and never reaches `localhost`, so `localhost` is not accepted. The error
/// does not repeat the URL (it may hold a password).
fn mcp_url(rep: &mut Report, t: &Text) -> bool {
    let ok = url::Url::parse(&t.value).is_ok_and(|u| {
        let no_userinfo = u.username().is_empty() && u.password().is_none();
        let host = u.host_str().unwrap_or("");
        no_userinfo
            && match u.scheme() {
                "https" => !host.is_empty(),
                "http" => host == "127.0.0.1" && u.port().is_some(),
                _ => false,
            }
    });
    if !ok {
        rep.error(
            t.line,
            "'url' of an MCP server must be an https URL, or http://127.0.0.1:<port> (an explicit port) for a server on this Mac, with no user name or password",
            "set `url:` to https://… or, for a server on this Mac, http://127.0.0.1:<port>/…",
        );
    }
    ok
}

/// The provider whose Account names its own endpoint.
const OPENAI_COMPATIBLE: &str = "openai-compatible";
/// Story 4.43: a user-added Ollama server, whose `base_url` is the one form
/// an add accepts for it ([`ollama_url`]).
const OLLAMA: &str = "ollama";

/// The one form of an `ollama` `base_url`, as a fix gives it.
const OLLAMA_FIX: &str = "http://127.0.0.1:<port> (an Ollama server on this Mac: an explicit port, no path, and not 11434 or 1234, the ports of the reserved local Accounts local-ollama and local-lmstudio)";

/// Story 4.43, review round 1 (L1): an `ollama` Account's `base_url`, read
/// as an add reads it: the compatible rule's
/// `http://127.0.0.1:<port>` form only, with no path and neither reserved
/// local port. The error does not repeat the URL.
fn ollama_url(rep: &mut Report, t: &Text) -> bool {
    let why = match crate::compatible_base_url(&t.value) {
        Err(why) => Some(why),
        Ok(u) if !u.loopback => {
            Some("an ollama account is only for an Ollama server on this Mac".to_string())
        }
        Ok(u)
            if am_domain::net::RESERVED_LOCAL_ACCOUNTS
                .iter()
                .filter_map(|id| am_domain::net::reserved_local_account(id))
                .any(|e| e.port == u.port) =>
        {
            Some(format!(
                "port {} belongs to a reserved local Account",
                u.port
            ))
        }
        // After `http://127.0.0.1:<port>`, at most one `/` (the rule
        // an add applies too).
        Ok(_) => (!crate::ollama_base_url_is_root(&t.value))
            .then(|| "it has a path; Ollama's API is at the server's root".to_string()),
    };
    match why {
        None => true,
        Some(why) => {
            rep.error(
                t.line,
                format!("'base_url' of an ollama account is not accepted: {why}"),
                format!("set `base_url:` to {OLLAMA_FIX}"),
            );
            false
        }
    }
}

/// The two forms of a compatible `base_url`, as a fix gives them.
const COMPATIBLE_FIX: &str = "https://<host>[/path] (a DNS name, port 443), or http://127.0.0.1:<port>[/path] for a server on this Mac";

/// An openai-compatible Account's `base_url`: one of the two forms
/// [`crate::compatible_base_url`] accepts. The error does not repeat the
/// URL (it may hold a password).
fn compatible_url(rep: &mut Report, t: &Text, provider: &str) -> bool {
    match crate::compatible_base_url(&t.value) {
        Ok(_) => true,
        Err(why) => {
            let article = if provider.starts_with('o') { "an" } else { "a" };
            rep.error(
                t.line,
                format!("'base_url' of {article} {provider} account is not accepted: {why}"),
                format!("set `base_url:` to {COMPATIBLE_FIX}"),
            );
            false
        }
    }
}

/// `company.yaml`. A `project_id` (AD-32) must be a UUIDv7; a template or
/// fixture (`template`) carries none.
/// An event-trigger chain's depth when `company.yaml` names none (AD-44).
pub(crate) const DEFAULT_MAX_CHAIN_DEPTH: u8 = 3;

pub(crate) fn company(
    rep: &mut Report,
    refs: &mut Refs,
    root: &Node,
    template: bool,
) -> Option<Company> {
    let f = fields(rep, root, "company.yaml")?;
    f.allow(rep, COMPANY_KEYS);
    let project_id = f.text(rep, "project_id").filter(|t| {
        if template {
            rep.error(
                t.line,
                "a template or fixture carries no project_id",
                "remove the `project_id:` line; the app gives each project its own id when it is first opened",
            );
            return false;
        }
        if am_domain::ProjectId::parse(&t.value).is_none() {
            rep.error(
                t.line,
                format!("project_id '{}' is not a project id", t.value),
                "write back the id this project had (its runtime folder's name), or remove the line to treat the folder as a new project",
            );
            return false;
        }
        true
    });
    let name = f.req_text(rep, "name", "My company");
    let description = value(f.text(rep, "description"));
    let tz = f
        .req_text(rep, "timezone", "UTC")
        .filter(|t| timezone(rep, t));
    let currency = f.req_text(rep, "currency", "<ISO 4217 code>").filter(|t| {
        let ok = t.value.len() == 3 && t.value.chars().all(|c| c.is_ascii_uppercase());
        if !ok {
            rep.error(
                t.line,
                format!("currency '{}' is not a three-letter ISO 4217 code", t.value),
                "use the code in capitals, e.g. `currency: USD`",
            );
        }
        ok
    });
    let week_start =
        value(f.choice(rep, "week_start", WEEKDAYS)).unwrap_or_else(|| "monday".into());
    let max_chain_depth = f
        .int(rep, "max_chain_depth", 1, 5)
        .unwrap_or(i64::from(DEFAULT_MAX_CHAIN_DEPTH)) as u8;
    // Story 4.15 (AD-9, AD-44): the chain cap, in company-currency units.
    let max_chain_spend = f.micros(rep, "max_chain_spend");
    // Story 4.2 (AD-9): the company week cap, in company-currency units.
    let budget = f.get("budget").and_then(|n| {
        let b = fields(rep, n, "budget")?;
        b.allow(rep, &["per_week"]);
        Some(CompanyBudget {
            per_week: b.micros(rep, "per_week"),
        })
    });
    // Story 2.6 (owner Q4(a)): the company default model.
    let default_model = f.get("default_model").and_then(|n| {
        model_ref_for(
            rep,
            refs,
            n,
            "default model",
            "the company default model".into(),
        )
    });

    let mut teams = Vec::new();
    let mut team_ids = Vec::new();
    for item in f.list(rep, "teams") {
        let Some(t) = fields(rep, item, "team") else {
            continue;
        };
        t.allow(rep, &["id", "name", "description", "parent", "accepts"]);
        let id = t.req_id(rep, "id");
        let name = t.req_text(rep, "name", "Team name");
        let parent = t.id(rep, "parent");
        if let Some(p) = &parent {
            refs.push(rep, p.line, RefKind::Team, &p.value);
            if let Some(id) = &id {
                refs.edge(rep, Tree::TeamParent, &id.value, &p.value, p.line);
            }
        }
        let mut accepts = Vec::new();
        for a in t.texts(rep, "accepts") {
            let shaped = a
                .value
                .split_once('/')
                .is_some_and(|(team, wf)| checks::is_kebab(team) && checks::is_kebab(wf));
            if shaped {
                refs.push(rep, a.line, RefKind::Accepts, &a.value);
                accepts.push(a.value);
            } else {
                rep.error(
                    a.line,
                    format!("accepts entry '{}' is not <team-id>/<workflow-id>", a.value),
                    "name the sending team and its workflow, e.g. `- other-team/its-workflow`",
                );
            }
        }
        if let Some(id) = &id {
            team_ids.push(id.clone());
        }
        if let (Some(id), Some(name)) = (id, name) {
            teams.push(Team {
                id: id.value,
                name: name.value,
                description: value(t.text(rep, "description")),
                parent: value(parent),
                accepts,
            });
        }
    }
    unique(rep, "team", &team_ids);

    let mut hats = Vec::new();
    let mut hat_ids = Vec::new();
    for item in f.list(rep, "hats") {
        let Some(h) = fields(rep, item, "hat") else {
            continue;
        };
        h.allow(rep, &["id", "name", "description", "seat"]);
        let seat = h.id(rep, "seat");
        if let Some(s) = &seat {
            refs.push(rep, s.line, RefKind::Seat, &s.value);
        }
        if let (Some(id), Some(name)) = (h.req_id(rep, "id"), h.req_text(rep, "name", "Hat name")) {
            hat_ids.push(id.clone());
            refs.hat_lines.push(HatLine {
                file: rep.file.clone(),
                hat: id.value.clone(),
                line: seat.as_ref().map_or(id.line, |s| s.line),
                seat: seat.as_ref().map(|s| s.value.clone()),
            });
            hats.push(Hat {
                id: id.value,
                name: name.value,
                description: value(h.text(rep, "description")),
                seat: value(seat),
            });
        }
    }
    unique(rep, "hat", &hat_ids);
    let goals = goals(rep, refs, &f);
    let guidance = guidance(rep, refs, &f);

    Some(Company {
        project_id: value(project_id),
        name: name?.value,
        description,
        timezone: tz?.value,
        currency: currency?.value,
        week_start,
        max_chain_depth,
        max_chain_spend,
        teams,
        hats,
        goals,
        guidance,
        default_model,
        budget,
    })
}

/// Story 5.8: `company.yaml`'s `goals:`.
fn goals(rep: &mut Report, refs: &mut Refs, company: &Fields) -> Vec<Goal> {
    let mut out = Vec::new();
    let mut ids = Vec::new();
    for item in company.list(rep, "goals") {
        let Some(g) = fields(rep, item, "goal") else {
            continue;
        };
        g.allow(rep, &["id", "text", "team", "target", "period", "ends"]);
        let id = g.req_id(rep, "id");
        let text = g.req_text(rep, "text", "What the company should reach");
        let team = g.id(rep, "team");
        if let Some(t) = &team {
            refs.push(rep, t.line, RefKind::Team, &t.value);
        }
        let target = g.text(rep, "target").filter(|t| {
            let ok = is_target(&t.value);
            if !ok {
                rep.error(
                    t.line,
                    format!("the goal's target '{}' is not a plain number", t.value),
                    "write a number from 0 up, with at most 12 digits before the point and 6 after it, e.g. `target: 40`",
                );
            }
            ok
        });
        let period = g.choice(rep, "period", GOAL_PERIODS);
        let ends = day(rep, &g, "ends");
        ids.extend(id.clone());
        if let (Some(id), Some(text)) = (id, text) {
            out.push(Goal {
                id: id.value,
                text: text.value,
                team: value(team),
                target: value(target),
                period: value(period),
                ends,
            });
        }
    }
    unique(rep, "goal", &ids);
    out
}

/// Story 5.8: `company.yaml`'s `guidance:`.
fn guidance(rep: &mut Report, refs: &mut Refs, company: &Fields) -> Vec<Guidance> {
    let mut out = Vec::new();
    let mut ids = Vec::new();
    for item in company.list(rep, "guidance") {
        let Some(n) = fields(rep, item, "guidance note") else {
            continue;
        };
        n.allow(rep, &["id", "text", "team", "seat", "expires"]);
        let id = n.req_id(rep, "id");
        let text = n.req_text(rep, "text", "What the seats should do");
        let team = n.id(rep, "team");
        if let Some(t) = &team {
            refs.push(rep, t.line, RefKind::Team, &t.value);
        }
        let seat = n.id(rep, "seat");
        if let Some(s) = &seat {
            refs.push(rep, s.line, RefKind::Seat, &s.value);
        }
        match (n.absent("team"), n.absent("seat")) {
            (true, true) => rep.error(
                n.line,
                "the guidance note names no team and no seat",
                "add `team: <team-id>` or `seat: <seat-id>`",
            ),
            (false, false) => rep.error(
                n.line,
                "the guidance note names both a team and a seat",
                "keep only one of `team:` and `seat:`",
            ),
            _ => {}
        }
        let expires = day(rep, &n, "expires");
        ids.extend(id.clone());
        if let (Some(id), Some(text)) = (id, text) {
            out.push(Guidance {
                id: id.value,
                text: text.value,
                team: value(team),
                seat: value(seat),
                expires,
            });
        }
    }
    unique(rep, "guidance note", &ids);
    out
}

/// An optional day, written `YYYY-MM-DD`.
fn day(rep: &mut Report, f: &Fields, name: &str) -> Option<jiff::civil::Date> {
    let t = f.text(rep, name)?;
    let day = parse_day(&t.value);
    if day.is_none() {
        rep.error(
            t.line,
            format!(
                "'{name}' in {} is '{}', which is not a day",
                f.what, t.value
            ),
            format!("write a real day as `{name}: 2027-03-31`"),
        );
    }
    day
}

/// The one key `local_windows` takes (review round 2, owner 2026-12-04).
const LOCAL_OLLAMA_ID: &str = "local-ollama";
/// The built-in id `local_windows` refuses with its own words.
const LOCAL_LMSTUDIO_ID: &str = "local-lmstudio";

/// The largest `local_windows` value (16 Mi tokens), as the window reads
/// keep (`am_providers::local::MAX_CONTEXT`).
const MAX_LOCAL_WINDOW: i64 = 16_777_216;

/// The user Accounts file's `local_windows` map (story 4.20; AD-31 as
/// amended 2026-12-04): its one key `local-ollama` (review round 2, owner),
/// its value a whole number of tokens from 1 to [`MAX_LOCAL_WINDOW`];
/// `local-lmstudio` (its window is set in LM Studio itself), any other key
/// and any other value are Errors at their lines and set nothing.
pub(crate) fn local_windows(rep: &mut Report, root: &Node) -> BTreeMap<String, u32> {
    let mut out = BTreeMap::new();
    let Some(node) = root
        .as_map()
        .and_then(|m| m.iter().find(|(k, _)| k.name == "local_windows"))
        .map(|(_, v)| v)
    else {
        return out;
    };
    let Some(map) = node.as_map() else {
        if node.kind != Kind::Null {
            rep.error(
                node.line,
                format!("'local_windows' is {}; it must be key: value pairs", node.type_name()),
                "write `local_windows:` then one line per built-in local Account, such as `  local-ollama: 32768`",
            );
        }
        return out;
    };
    for (key, value) in map {
        // Review round 2 (owner, 2026-12-04): only `local-ollama`; LM
        // Studio's window is set in LM Studio itself.
        if key.name == LOCAL_LMSTUDIO_ID {
            rep.error(
                key.line,
                "'local-lmstudio' in local_windows is not used: its context window is set in LM Studio itself",
                "remove this line, and set the model's context length in LM Studio",
            );
            continue;
        }
        if key.name != LOCAL_OLLAMA_ID {
            rep.error(
                key.line,
                format!(
                    "'{}' in local_windows is not local-ollama, the one built-in local Account whose window is set here",
                    key.name
                ),
                "remove this line; local_windows sets only local-ollama's window",
            );
            continue;
        }
        match value.kind {
            Kind::Int(n) if (1..=MAX_LOCAL_WINDOW).contains(&n) => {
                if let Ok(n) = u32::try_from(n) {
                    out.insert(key.name.clone(), n);
                }
            }
            _ => rep.error(
                value.line,
                format!(
                    "the local_windows value of '{}' is not a whole number of tokens from 1 to {MAX_LOCAL_WINDOW}",
                    key.name
                ),
                format!("write `{}: 32768` (a number of tokens)", key.name),
            ),
        }
    }
    out
}

/// The shortest and longest `call_timeouts` value (story 4.25; AD-19).
const CALL_LIMIT_RANGE: std::ops::RangeInclusive<u64> = 30..=3600;

/// The user Accounts file's `call_timeouts` map (story 4.25; AD-19
/// *Per-call limit*, AD-31 *Call time limits*): a local Account's id to the
/// longest one model call on it may take, written as a step's `wall_clock`
/// is, from 30 seconds to 60 minutes. `accounts` is the file's own list.
/// Any other key or value is an Error at its line and sets nothing; a key
/// that names no listed or built-in Account is never repeated (AD-17).
pub(crate) fn call_timeouts(
    rep: &mut Report,
    root: &Node,
    accounts: &[Account],
) -> BTreeMap<String, Duration> {
    let mut out = BTreeMap::new();
    let Some(node) = root
        .as_map()
        .and_then(|m| m.iter().find(|(k, _)| k.name == "call_timeouts"))
        .map(|(_, v)| v)
    else {
        return out;
    };
    let Some(map) = node.as_map() else {
        if node.kind != Kind::Null {
            rep.error(
                node.line,
                format!("'call_timeouts' is {}; it must be key: value pairs", node.type_name()),
                "write `call_timeouts:` then one line per local Account, such as `  local-ollama: 20m`",
            );
        }
        return out;
    };
    for (key, value) in map {
        let id = key.name.as_str();
        if !crate::user_accounts::is_local(accounts, id) {
            if accounts.iter().any(|a| a.id == id) {
                rep.error(
                    key.line,
                    format!(
                        "'{id}' in call_timeouts is not a local Account, so its call limit cannot be set"
                    ),
                    "remove this line; only local-lmstudio, local-ollama or a keyless Account at http://127.0.0.1:<port> takes one",
                );
            } else {
                rep.error(
                    key.line,
                    "a key in call_timeouts is not the id of a local Account",
                    "remove this line, or use local-lmstudio, local-ollama or the id of a keyless Account at http://127.0.0.1:<port>",
                );
            }
            continue;
        }
        let limit = match &value.kind {
            Kind::Str(text) => parse_duration(text),
            _ => None,
        };
        match limit {
            Some(d) if d.subsec_nanos() == 0 && CALL_LIMIT_RANGE.contains(&d.as_secs()) => {
                out.insert(id.to_string(), d);
            }
            _ => rep.error(
                value.line,
                format!(
                    "the call_timeouts value of '{id}' is not a time from 30 seconds to 60 minutes"
                ),
                format!("write `{id}: 20m` (a whole number then s, m or h)"),
            ),
        }
    }
    out
}

/// The user Accounts file (`<app data dir>/accounts.yaml`, AD-17).
pub(crate) fn accounts(rep: &mut Report, root: &Node) -> Vec<Account> {
    let Some(f) = fields(rep, root, "accounts.yaml") else {
        return Vec::new();
    };
    f.allow(rep, ACCOUNTS_KEYS);
    let mut out = Vec::new();
    let mut ids = Vec::new();
    for item in f.list(rep, "accounts") {
        let Some(a) = fields(rep, item, "account") else {
            continue;
        };
        a.allow(
            rep,
            &[
                "id",
                "provider",
                "name",
                "description",
                "base_url",
                "secret_ref",
            ],
        );
        let id = a.req_id(rep, "id");
        if let Some(id) = &id
            && RESERVED_ACCOUNTS.contains(&id.value.as_str())
        {
            rep.error(
                id.line,
                format!(
                    "'{}' is a reserved local Account and is always available",
                    id.value
                ),
                "remove this entry; seats can name it without declaring it",
            );
        }
        let providers = capability::account_providers();
        let providers: Vec<&str> = providers.iter().map(String::as_str).collect();
        let provider = a.choice(rep, "provider", &providers);
        if a.absent("provider") {
            rep.error(
                a.line,
                "account is missing 'provider'",
                format!("add `provider:` with one of: {}", providers.join(", ")),
            );
        }
        // An openai-compatible Account's endpoint follows its own, stricter
        // rule (story 2.3): the one an add applies.
        // Story 4.43 (DR-274): an `ollama` Account's endpoint is read by the
        // same rule (the app calls it only at http://127.0.0.1:<port>).
        let compatible = provider
            .as_ref()
            .is_some_and(|p| p.value == OPENAI_COMPATIBLE || p.value == OLLAMA);
        let ollama = provider.as_ref().is_some_and(|p| p.value == OLLAMA);
        let base_url = a.text(rep, "base_url").filter(|t| {
            if ollama {
                ollama_url(rep, t)
            } else if compatible {
                compatible_url(
                    rep,
                    t,
                    provider
                        .as_ref()
                        .map_or(OPENAI_COMPATIBLE, |p| p.value.as_str()),
                )
            } else {
                web_url(rep, t, "base_url")
            }
        });
        if let Some(p) = &provider
            && capability::provider_needs_base_url(&p.value)
            && base_url.is_none()
            && a.absent("base_url")
        {
            let article = if p.value.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            rep.error(
                a.line,
                format!("{article} {} account needs 'base_url'", p.value),
                if ollama {
                    format!("add `base_url:` with {OLLAMA_FIX}")
                } else if compatible {
                    format!("add `base_url:` with {COMPATIBLE_FIX}")
                } else {
                    "add `base_url: https://…` (or http://127.0.0.1:<port> or http://localhost:<port> for a server on this Mac)".to_string()
                },
            );
        }
        // A key is read only from the entry named by the Account's own id
        // (AD-17): `secret_ref`, when present, must say so. The fix never
        // says to drop the line: without it the Account is keyless (story
        // 2.10, AD-15).
        let secret_ref = a.text(rep, "secret_ref");
        if let (Some(id), Some(entry)) = (&id, &secret_ref)
            && entry.value != id.value
        {
            // The value is never quoted: a key pasted here is not repeated
            // (AD-17).
            rep.error(
                entry.line,
                format!(
                    "secret_ref names another Keychain entry than the Account's own id '{}'; a key is only ever read from the entry named by the Account's id",
                    id.value
                ),
                format!(
                    "for an Account with a key, write `secret_ref: {0}`; for a keyless Account, confirm '{0}' keyless again on the Account card in Models & Costs",
                    id.value
                ),
            );
        }
        if let Some(id) = &id {
            ids.push(id.clone());
        }
        if let (Some(id), Some(provider)) = (id, provider)
            && let Some(kind) = AccountKind::of_provider(&provider.value)
        {
            out.push(Account {
                id: id.value,
                provider: provider.value,
                kind,
                name: value(a.text(rep, "name")),
                base_url: value(base_url),
                secret_ref: value(secret_ref),
            });
        }
    }
    unique(rep, "account", &ids);
    out
}

fn provider_and_model(rep: &mut Report, f: &Fields) -> Option<(String, String)> {
    let provider = f.choice(rep, "provider", MODEL_PROVIDERS);
    if f.absent("provider") {
        rep.error(
            f.line,
            format!("{} is missing 'provider'", f.what),
            format!(
                "add `provider:` with one of: {}",
                MODEL_PROVIDERS.join(", ")
            ),
        );
    }
    let model = f.req_text(rep, "model", "model-name");
    Some((provider?.value, model?.value))
}

/// `models/prices.yaml`.
pub(crate) fn prices(rep: &mut Report, root: &Node) -> Prices {
    let Some(f) = fields(rep, root, "models/prices.yaml") else {
        return Prices::default();
    };
    f.allow(rep, PRICES_KEYS);
    let updated = f.text(rep, "updated").filter(|t| {
        let ok = t.value.parse::<jiff::civil::Date>().is_ok();
        if !ok {
            rep.error(
                t.line,
                format!("'{}' is not a date", t.value),
                "write the date the prices were checked as YYYY-MM-DD",
            );
        }
        ok
    });
    let mut models = Vec::new();
    for item in f.list(rep, "models") {
        let Some(m) = fields(rep, item, "model price") else {
            continue;
        };
        m.allow(
            rep,
            &[
                "provider",
                "model",
                "input_usd_per_mtok",
                "output_usd_per_mtok",
            ],
        );
        let pm = provider_and_model(rep, &m);
        let input = m.micros(rep, "input_usd_per_mtok");
        let output = m.micros(rep, "output_usd_per_mtok");
        for (name, v) in [
            ("input_usd_per_mtok", &input),
            ("output_usd_per_mtok", &output),
        ] {
            if v.is_none() && m.absent(name) {
                rep.error(
                    m.line,
                    format!("model price is missing '{name}'"),
                    format!("add `{name}:` in USD per million tokens"),
                );
            }
        }
        // Story 3.7, review M4: one price per (provider, model); a repeat is
        // an error at its entry and the first is kept.
        if let Some((provider, model)) = &pm
            && models
                .iter()
                .any(|p: &ModelPrice| &p.provider == provider && &p.model == model)
        {
            rep.error(
                m.line,
                format!(
                    "the model `{}` of the provider `{provider}` is priced twice",
                    am_domain::redaction::shown_model(model)
                ),
                "keep one price per provider and model, and remove this entry",
            );
            continue;
        }
        if let (Some((provider, model)), Some(i), Some(o)) = (pm, input, output) {
            models.push(ModelPrice {
                provider,
                model,
                input_micros_per_mtok: i,
                output_micros_per_mtok: o,
            });
        }
    }
    let mut services: Vec<ServicePrice> = Vec::new();
    for item in f.list(rep, "services") {
        let Some(s) = fields(rep, item, "service price") else {
            continue;
        };
        s.allow(rep, &["id", "unit", "usd_per_unit"]);
        let id = s.req_id(rep, "id");
        let unit = s.req_text(rep, "unit", "credit");
        let price = s.micros(rep, "usd_per_unit");
        if price.is_none() && s.absent("usd_per_unit") {
            rep.error(
                s.line,
                "service price is missing 'usd_per_unit'",
                "add `usd_per_unit:` in USD",
            );
        }
        // Story 12.25: a price is never changed silently. Rounded down, a
        // paid service would be reserved too low, or as free. A whole number
        // of micro-USD divides back to the very number that was read.
        if let Some(micros) = price
            && let Some(node) = s.get("usd_per_unit")
            && matches!(node.kind, Kind::Float(f) if micros as f64 / 1_000_000.0 != f)
        {
            rep.error(
                node.line,
                if micros == 0 {
                    "'usd_per_unit' is below 0.000001 USD, the smallest price that can be counted"
                } else {
                    "'usd_per_unit' is not a whole number of 0.000001 USD, so it cannot be counted exactly"
                },
                "give the price with at most six decimal places, rounded up",
            );
            continue;
        }
        // Story 12.25: as for a model, money is reserved at one price.
        if let Some(id) = &id
            && services.iter().any(|p| p.id == id.value)
        {
            rep.error(
                id.line,
                format!("the service `{}` is priced twice", id.value),
                "keep one price per service, and remove this entry",
            );
            continue;
        }
        if let (Some(id), Some(unit), Some(p)) = (id, unit, price) {
            services.push(ServicePrice {
                id: id.value,
                unit: unit.value,
                micros_per_unit: p,
            });
        }
    }
    let rates = rates(rep, &f);
    if updated.is_none() && (!models.is_empty() || !services.is_empty()) {
        rep.warning(
            1,
            "these prices have no `updated:` date, so status cannot say when they were checked",
            "add `updated: YYYY-MM-DD`, the date you last checked the prices against the providers' pages",
        );
    }
    Prices {
        updated: value(updated),
        models,
        services,
        rates,
        sha256: None,
    }
}

/// `rates:` in `models/prices.yaml` (story 3.7, owner Q6): company-currency
/// units per USD, one entry per currency, never USD (prices are USD
/// already). A bad entry is reported at its line and not loaded.
fn rates(rep: &mut Report, f: &Fields) -> Vec<CurrencyRate> {
    let mut rates: Vec<CurrencyRate> = Vec::new();
    for item in f.list(rep, "rates") {
        let Some(r) = fields(rep, item, "rate") else {
            continue;
        };
        r.allow(rep, &["currency", "per_usd"]);
        let currency = r.req_text(rep, "currency", "<ISO 4217 code>").filter(|t| {
            let three = t.value.len() == 3 && t.value.chars().all(|c| c.is_ascii_uppercase());
            if !three {
                rep.error(
                    t.line,
                    format!("currency '{}' is not a three-letter ISO 4217 code", t.value),
                    "write the code in capitals, as in company.yaml's `currency:`",
                );
                return false;
            }
            if t.value == "USD" {
                rep.error(
                    t.line,
                    "a rate for USD is not needed: prices are in USD already",
                    "remove this entry; a USD company needs no rate",
                );
                return false;
            }
            if rates.iter().any(|known| known.currency == t.value) {
                rep.error(
                    t.line,
                    format!("currency '{}' has a rate already", t.value),
                    "keep one entry per currency and remove this one",
                );
                return false;
            }
            true
        });
        let per_usd = r.micros(rep, "per_usd").filter(|micros| {
            if *micros > 0 {
                return true;
            }
            let line = r.get("per_usd").map_or(r.line, |n| n.line);
            rep.error(
                line,
                "'per_usd' must be above 0",
                "set `per_usd:` to how many units of the currency one USD buys, such as 0.92",
            );
            false
        });
        if per_usd.is_none() && r.absent("per_usd") {
            rep.error(
                r.line,
                "rate is missing 'per_usd'",
                "add `per_usd:`, how many units of the currency one USD buys, such as 0.92",
            );
        }
        if let (Some(currency), Some(micros_per_usd)) = (currency, per_usd) {
            rates.push(CurrencyRate {
                currency: currency.value,
                micros_per_usd,
            });
        }
    }
    rates
}

/// `models/capabilities.yaml`.
pub(crate) fn capabilities(rep: &mut Report, root: &Node) -> Capabilities {
    let Some(f) = fields(rep, root, "models/capabilities.yaml") else {
        return Capabilities::default();
    };
    f.allow(rep, CAPABILITIES_KEYS);
    let mut models = Vec::new();
    for item in f.list(rep, "models") {
        let Some(m) = fields(rep, item, "model capabilities") else {
            continue;
        };
        m.allow(
            rep,
            &[
                "provider",
                "model",
                "context_window",
                "max_output_tokens",
                "tools",
                "reads_pdf",
                "reads_images",
                "reads_office",
                "reads_audio",
                "output_limit_field",
                "structured_output",
                "file_max_bytes",
                "image_max_bytes",
                "request_max_bytes",
                "pdf_max_pages",
                "pdf_page_tokens",
                "image_token_pixels",
                "text_token_chars",
            ],
        );
        let pm = provider_and_model(rep, &m);
        // Story 2.9: byte limits 1..=10^12, page ceilings and estimates
        // 1..=10^6.
        let bytes =
            |rep: &mut Report, name: &str| m.int(rep, name, 1, 1_000_000_000_000).map(|v| v as u64);
        let count = |rep: &mut Report, name: &str| m.int(rep, name, 1, 1_000_000).map(|v| v as u64);
        let output_limit_field = m.text(rep, "output_limit_field").and_then(|t| {
            let parsed = am_domain::OutputLimitField::parse(&t.value);
            if parsed.is_none() {
                rep.error(
                    t.line,
                    format!(
                        "'{}' is not a valid output_limit_field: use max_tokens or max_completion_tokens",
                        t.value
                    ),
                    "use one of: max_tokens, max_completion_tokens",
                );
            }
            parsed
        });
        let cap = ModelCapability {
            provider: String::new(),
            model: String::new(),
            context_window: m
                .int(rep, "context_window", 1, 100_000_000)
                .map(|v| v as u64),
            max_output_tokens: m
                .int(rep, "max_output_tokens", 1, 100_000_000)
                .map(|v| v as u64),
            tools: m.bool(rep, "tools"),
            reads_pdf: m.bool(rep, "reads_pdf"),
            reads_images: m.bool(rep, "reads_images"),
            reads_office: m.bool(rep, "reads_office"),
            reads_audio: m.bool(rep, "reads_audio"),
            output_limit_field,
            structured_output: m.bool(rep, "structured_output"),
            file_max_bytes: bytes(rep, "file_max_bytes"),
            image_max_bytes: bytes(rep, "image_max_bytes"),
            request_max_bytes: bytes(rep, "request_max_bytes"),
            pdf_max_pages: count(rep, "pdf_max_pages"),
            pdf_page_tokens: count(rep, "pdf_page_tokens"),
            image_token_pixels: count(rep, "image_token_pixels"),
            text_token_chars: count(rep, "text_token_chars"),
        };
        if let Some((provider, model)) = pm {
            models.push(ModelCapability {
                provider,
                model,
                ..cap
            });
        }
    }
    Capabilities { models }
}

/// `tools.yaml`.
pub(crate) fn tools(rep: &mut Report, refs: &mut Refs, root: &Node) -> ToolsConfig {
    let Some(f) = fields(rep, root, "tools.yaml") else {
        return ToolsConfig::default();
    };
    // A file still at an older schema_version waits for its migration,
    // which moves the list (its version finding says so); only a file at
    // schema_version 2 or later holding the key is an error here.
    let older = matches!(
        f.get("schema_version").map(|v| &v.kind),
        Some(Kind::Int(n)) if *n < checks::SCHEMA_VERSION
    );
    if !older
        && let Some((key, _)) = f
            .entries
            .iter()
            .find(|(k, _)| k.name == RETIRED_EGRESS_HOSTS)
    {
        rep.error(
            key.line,
            "unknown key 'egress_hosts' in tools.yaml: the project-wide host list is retired; each seat lists the hosts it may reach",
            "move each host into `allowed_hosts:` of every seat that fetches (seats/<seat-id>.md), then remove `egress_hosts` from tools.yaml",
        );
    }
    f.allow_except(rep, TOOLS_KEYS, &[RETIRED_EGRESS_HOSTS]);
    let mut search_provider = None;
    if let Some(node) = f.get("search")
        && let Some(s) = fields(rep, node, "search")
    {
        s.allow(rep, &["provider"]);
        if let Some(p) = s.text(rep, "provider") {
            if p.value != BUILTIN_PROVIDER {
                refs.push(
                    rep,
                    p.line,
                    RefKind::AccountOfKind {
                        want: AccountKind::Search,
                        user: "search".into(),
                        alternative: Some("set `provider: builtin` (Local search)".into()),
                    },
                    &p.value,
                );
            }
            search_provider = Some(p.value);
        }
    }
    let builtin = builtin_settings(rep, &f, "builtin", "built-in tool setting", false);
    let mut mcp_servers = Vec::new();
    let mut server_ids = Vec::new();
    for item in f.list(rep, "mcp_servers") {
        if let Some(server) = mcp_server(rep, item) {
            server_ids.push(Text {
                value: server.id.clone(),
                line: item.line,
            });
            mcp_servers.push(server);
        }
    }
    unique(rep, "MCP server", &server_ids);
    ToolsConfig {
        search_provider,
        builtin,
        mcp_servers,
    }
}

/// The list `key` of built-in tools and their uses per step: `builtin` in
/// `tools.yaml`, and a seat's `tool_limits` (story 12.2), where the number
/// must be there (`required`): without one the entry would say nothing.
fn builtin_settings(
    rep: &mut Report,
    f: &Fields,
    key: &str,
    what: &'static str,
    required: bool,
) -> Vec<BuiltinToolSetting> {
    const LIMIT: &str = "max_uses_per_step";
    let mut settings = Vec::new();
    let mut ids = Vec::new();
    for item in f.list(rep, key) {
        let Some(b) = fields(rep, item, what) else {
            continue;
        };
        b.allow(rep, &["id", LIMIT]);
        let Some(id) = b.req_text(rep, "id", "web_search") else {
            continue;
        };
        ids.push(id.clone());
        if builtin_tool(&id.value).is_none() {
            rep.error(
                id.line,
                format!("unknown tool '{}'", id.value),
                format!("use a built-in tool id: {}", builtin_tool_ids().join(", ")),
            );
            continue;
        }
        if required && b.absent(LIMIT) {
            rep.error(
                id.line,
                format!("{what} '{}' is missing '{LIMIT}'", id.value),
                format!("add `{LIMIT}:` with a whole number from 0 to 10000"),
            );
            continue;
        }
        settings.push(BuiltinToolSetting {
            id: id.value,
            max_uses_per_step: b.int(rep, LIMIT, 0, 10_000).map(|v| v as u32),
        });
    }
    unique(rep, what, &ids);
    settings
}

fn mcp_server(rep: &mut Report, item: &Node) -> Option<McpServer> {
    let s = fields(rep, item, "MCP server")?;
    s.allow(
        rep,
        &[
            "id",
            "description",
            "transport",
            "command",
            "args",
            "env",
            "url",
            "version",
            "network",
            "tools",
        ],
    );
    let id = s.req_id(rep, "id");
    let transport = s.choice(rep, "transport", &["stdio", "http"]);
    if s.absent("transport") {
        rep.error(
            s.line,
            "MCP server is missing 'transport'",
            "add `transport: stdio` or `transport: http`",
        );
    }
    let command = s.text(rep, "command");
    let url = s.text(rep, "url").filter(|t| mcp_url(rep, t));
    match transport.as_ref().map(|t| t.value.as_str()) {
        Some("stdio") if command.is_none() => rep.error(
            s.line,
            "a stdio MCP server needs 'command'",
            "add `command:` with the program to start",
        ),
        Some("http") if url.is_none() && s.absent("url") => rep.error(
            s.line,
            "an http MCP server needs 'url'",
            "add `url: https://…`",
        ),
        _ => {}
    }
    let env: Vec<String> = s
        .texts(rep, "env")
        .into_iter()
        .filter(|t| {
            let ok = t
                .value
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
                && t.value
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            if !ok {
                rep.error(
                    t.line,
                    format!("'{}' is not an environment variable name", t.value),
                    "list variable names only (e.g. `- NOTES_ROOT`); values never go in this file",
                );
            }
            ok
        })
        .map(|t| t.value)
        .collect();
    let mut tools = Vec::new();
    let mut names = Vec::new();
    for t in s.list(rep, "tools") {
        let Some(tf) = fields(rep, t, "MCP tool") else {
            continue;
        };
        tf.allow(rep, &["name", "class", "description"]);
        let name = tf.req_text(rep, "name", "tool_name").filter(|n| {
            let ok = !n.value.contains('/') && !n.value.contains(char::is_whitespace);
            if !ok {
                rep.error(
                    n.line,
                    format!("MCP tool name '{}' may not contain '/' or spaces", n.value),
                    "use the name the server reports",
                );
            }
            ok
        });
        let class = tf
            .choice(rep, "class", &["read", "local-write", "external-effect"])
            .and_then(|c| ActionClass::parse(&c.value))
            .unwrap_or(ActionClass::ExternalEffect);
        if let Some(name) = name {
            names.push(name.clone());
            tools.push(McpTool {
                name: name.value,
                class,
            });
        }
    }
    unique(rep, "MCP tool", &names);
    Some(McpServer {
        id: id?.value,
        transport: transport?.value,
        command: value(command),
        args: s.texts(rep, "args").into_iter().map(|t| t.value).collect(),
        env,
        url: value(url),
        version: value(s.text(rep, "version")),
        network: value(s.text(rep, "network")),
        tools,
    })
}

fn model_ref(
    rep: &mut Report,
    refs: &mut Refs,
    node: &Node,
    what: &'static str,
) -> Option<ModelRef> {
    model_ref_for(rep, refs, node, what, format!("a seat's {what}"))
}

/// An `{account, model}` pair; `user` names what refers to the Account in
/// a finding about its kind.
fn model_ref_for(
    rep: &mut Report,
    refs: &mut Refs,
    node: &Node,
    what: &'static str,
    user: String,
) -> Option<ModelRef> {
    let m = fields(rep, node, what)?;
    m.allow(rep, &["account", "model"]);
    let account = m.req_id(rep, "account");
    if let Some(a) = &account {
        refs.push(
            rep,
            a.line,
            RefKind::AccountOfKind {
                want: AccountKind::Model,
                user,
                alternative: None,
            },
            &a.value,
        );
    }
    let model = m.req_text(rep, "model", "model-name");
    Some(ModelRef {
        account: account?.value,
        model: model?.value,
    })
}

/// `skills/<id>/SKILL.md` (AD-38): its frontmatter (already parsed) and
/// body. `allowed-tools` is kept as "asks for" only.
pub(crate) fn skill(
    rep: &mut Report,
    id: &str,
    root: &Node,
    body: &str,
    body_line: u32,
) -> Option<Skill> {
    let f = fields(rep, root, "SKILL.md")?;
    f.allow(rep, SKILL_KEYS);
    let name = f.req_text(rep, "name", id).filter(|n| {
        let ok = n.value == id;
        if !ok {
            rep.error(
                n.line,
                format!("skill name '{}' does not match its folder '{id}'", n.value),
                format!(
                    "set `name: {id}` (the folder name is the skill id), or rename the folder to skills/{}/",
                    n.value
                ),
            );
        }
        ok
    });
    let description = f.req_text(rep, "description", "What this skill helps with");
    let mut metadata = BTreeMap::new();
    if let Some(node) = f.get("metadata").filter(|n| n.kind != Kind::Null)
        && let Some(m) = fields(rep, node, "metadata")
    {
        for (key, _) in m.entries {
            if let Some(v) = m.text(rep, &key.name) {
                metadata.insert(key.name.clone(), v.value);
            }
        }
    }
    let asks_for: Vec<String> = match f.get("allowed-tools").map(|n| &n.kind) {
        None | Some(Kind::Null) => Vec::new(),
        Some(Kind::Str(s)) => s
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect(),
        Some(_) => f
            .texts(rep, "allowed-tools")
            .into_iter()
            .map(|t| t.value)
            .collect(),
    };
    if body.len() > SKILL_BODY_MAX_BYTES {
        rep.error(
            body_line,
            format!(
                "the SKILL.md body is {} bytes; the limit is 64 KB ({SKILL_BODY_MAX_BYTES} bytes)",
                body.len()
            ),
            "shorten the instructions, or move reference material into files under references/",
        );
        return None;
    }
    Some(Skill {
        id: id.to_string(),
        name: name?.value,
        description: description?.value,
        license: value(f.text(rep, "license")),
        metadata,
        asks_for,
        body: body.to_string(),
        references: BTreeMap::new(),
    })
}

const SKILL_BODY_MAX_BYTES: usize = 64 * 1024;

/// The six DESIGN avatar tints.
const TINTS: &[&str] = &["slate", "steel", "sage", "stone", "plum", "clay"];
const GOAL_MAX_CHARS: usize = 500;
const BACKSTORY_MAX_CHARS: usize = 2_000;
const FOLDER_FIX: &str = "link a folder under your home folder outside the project (e.g. `path: ~/Documents/notes`), or a project subfolder whose path holds no config name, read-only (e.g. `path: files/in`); never /, ~, ~/Library or a runtime folder";
const LIBRARY_FIX: &str = "in ~/Library only a folder in a cloud-storage provider's folder (`~/Library/CloudStorage/<provider>/…`) or in iCloud Drive (`~/Library/Mobile Documents/com~apple~CloudDocs/…`) may be linked; link one of those, or a folder outside ~/Library";
const CONFIG_NAME_FIX: &str = "link a folder outside the project, or a project subfolder whose path holds none of the config names (models, seats, skills, workflows, tables, schemas, dashboards, sources, company.yaml, tools.yaml, runtime-seed, .git and the runtime names), read-only";
const ENTRY_FIX: &str = "rename or move that entry out of the folder, or link a narrower subfolder or one outside the project";
const WALK_FIX: &str = "link a narrower subfolder, or a folder outside the project";
const READ_ONLY_FIX: &str = "use `access: read` (a folder inside a project is linked read-only), or link a folder outside every project for write access";
const RECENT_FIX: &str = "link a folder outside every project the app has opened recently";
/// At most this many entries are read when a project subfolder is checked
/// for config names (AD-30); past it the link is refused in words.
const WALK_CAP: usize = 100_000;

/// Where a seat's relative paths resolve: the project folder and the
/// owner's home folder (when known). Resolution is lexical: nothing follows
/// a symlink at validate time. Reference files are looked for in
/// `knowledge_root` (a runtime folder's `knowledge/`, or a template's
/// `runtime-seed/knowledge/`); with none, their existence is not checked.
#[derive(Default)]
pub(crate) struct Places {
    pub project: PathBuf,
    pub home: Option<PathBuf>,
    pub knowledge_root: Option<PathBuf>,
    /// Other recent projects' roots (AD-30), passed in by the caller.
    pub recent_roots: Vec<PathBuf>,
}

/// Plain text of at most `max` characters (counted as chars).
fn max_chars(rep: &mut Report, t: &Text, name: &str, max: usize) -> bool {
    let n = t.value.chars().count();
    if n <= max {
        return true;
    }
    rep.error(
        t.line,
        format!("{name} is {n} characters; the limit is {max}"),
        format!("shorten {name} to at most {max} characters"),
    );
    false
}

/// How a glob compares case (Consistency Conventions: Globs).
#[derive(Clone, Copy)]
enum GlobCase {
    /// Linked-folder `include`/`exclude`: the path relative to the root.
    Folder,
    /// Source URL-path scopes.
    UrlPath,
}

/// Compiles a path glob through am-glob, the one matcher (anchored, `*`
/// stays within one path segment).
fn glob(rep: &mut Report, t: &Text, case: GlobCase) -> bool {
    let compiled = match case {
        GlobCase::Folder => am_glob::Glob::case_insensitive(&t.value),
        GlobCase::UrlPath => am_glob::Glob::case_sensitive(&t.value),
    };
    match compiled {
        Ok(_) => true,
        Err(e) => {
            rep.error(
                t.line,
                format!("glob '{}' does not compile: {e}", t.value),
                "fix the pattern: `*` matches within a folder, `**` across folders, `[abc]` needs its closing `]`",
            );
            false
        }
    }
}

/// The globs listed under `name`, each checked.
fn globs(rep: &mut Report, f: &Fields, name: &str, case: GlobCase) -> Vec<String> {
    f.texts(rep, name)
        .into_iter()
        .filter(|t| glob(rep, t, case))
        .map(|t| t.value)
        .collect()
}

/// Lexically normalised components of `path` (split on `/`), and how many
/// `..` steps climbed above its start.
fn normalise(path: &str) -> (Vec<String>, usize) {
    let mut stack: Vec<String> = Vec::new();
    let mut ups = 0;
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    ups += 1;
                }
            }
            p => stack.push(p.to_string()),
        }
    }
    (stack, ups)
}

/// The components of an absolute path, without the root, normalised
/// lexically (`std::path::absolute` keeps `..` on Unix): `..` pops.
fn components(path: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            std::path::Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            std::path::Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// True for a legacy runtime folder's path component, ignoring case (APFS
/// does).
fn is_agentic(component: &str) -> bool {
    am_domain::runtime::is_legacy_component(component)
}

const PROJECT_REFUSED: &str = "it is the project folder itself, which holds its configuration";
const ANCESTOR_REFUSED: &str = "it holds the project folder, which holds its configuration";

/// `base` (absolute components) climbed by `ups` then extended by `rest`.
fn climb(base: &[String], ups: usize, rest: &[String]) -> Vec<String> {
    let keep = base.len().saturating_sub(ups);
    let mut out = base[..keep].to_vec();
    out.extend(rest.iter().cloned());
    out
}

/// Why a folder may not be linked, and what to do instead.
struct Refusal {
    why: String,
    fix: &'static str,
}

fn refusal(why: impl Into<String>, fix: &'static str) -> Option<Refusal> {
    Some(Refusal {
        why: why.into(),
        fix,
    })
}

/// The places a location is judged against, as absolute components (all
/// lexical, or all canonical).
struct Frame {
    home: Option<Vec<String>>,
    project: Vec<String>,
    recent: Vec<Vec<String>>,
}

/// True when `inner` lies strictly inside `outer`.
fn strictly_inside(inner: &[String], outer: &[String]) -> bool {
    inner.len() > outer.len() && inner[..outer.len()] == *outer
}

fn path_of(components: &[String]) -> PathBuf {
    PathBuf::from(format!("/{}", components.join("/")))
}

/// AD-30's rule inside `~/Library` (`rest` follows `Library`): only a folder
/// at or below a cloud-storage provider's folder, or below iCloud Drive's
/// own container, may be linked. Names compare ignoring case (APFS does).
fn library_rule(rest: &[String]) -> Option<Refusal> {
    let is = |i: usize, name: &str| rest.get(i).is_some_and(|c| c.eq_ignore_ascii_case(name));
    let library = "~/Library holds the app data folder and system files";
    if rest.is_empty() {
        return refusal(library, LIBRARY_FIX);
    }
    if is(0, "CloudStorage") {
        if rest.len() == 1 {
            return refusal(
                "~/Library/CloudStorage itself holds every cloud-storage provider's folder; link a folder in one provider's folder",
                LIBRARY_FIX,
            );
        }
        return None;
    }
    if is(0, "Mobile Documents") {
        if is(1, "com~apple~CloudDocs") {
            if rest.len() >= 3 {
                return None;
            }
            return refusal(
                "link a folder inside iCloud Drive (~/Library/Mobile Documents/com~apple~CloudDocs/), not the container itself",
                LIBRARY_FIX,
            );
        }
        return refusal(
            "~/Library/Mobile Documents holds every iCloud app's container; only iCloud Drive's own container (com~apple~CloudDocs) may be linked",
            LIBRARY_FIX,
        );
    }
    if is(0, "Application Support") {
        if is(1, am_domain::runtime::RUNTIME_BASE_NAME) {
            return refusal(
                "it holds the app's per-project runtime folders (the runtime base)",
                LIBRARY_FIX,
            );
        }
        if is(1, am_domain::runtime::APP_DATA_NAME) {
            return refusal("it is the app's data folder", LIBRARY_FIX);
        }
    }
    refusal(library, LIBRARY_FIX)
}

/// Why the absolute location `abs` may not be linked with `access`, judged
/// in `frame`, if it may not.
fn refused_location(abs: &[String], frame: &Frame, access: Access) -> Option<Refusal> {
    if abs.is_empty() {
        return refusal("it is the filesystem root", FOLDER_FIX);
    }
    if abs.iter().any(|c| is_agentic(c)) {
        return refusal(
            "a .agentic folder holds the app's runtime files",
            FOLDER_FIX,
        );
    }
    if let Some(home) = &frame.home {
        if abs == home.as_slice() {
            return refusal("it is the home folder itself", FOLDER_FIX);
        }
        if strictly_inside(abs, home)
            && abs[home.len()].eq_ignore_ascii_case("library")
            && let Some(r) = library_rule(&abs[home.len() + 1..])
        {
            return Some(r);
        }
    }
    let project = &frame.project;
    if !project.is_empty() && abs.len() <= project.len() && project[..abs.len()] == *abs {
        let why = if abs.len() == project.len() {
            PROJECT_REFUSED
        } else {
            ANCESTOR_REFUSED
        };
        return refusal(why, FOLDER_FIX);
    }
    for recent in frame.recent.iter().filter(|r| *r != project) {
        let shown = path_of(recent).display().to_string();
        if abs == recent.as_slice() {
            return refusal(
                format!("it is the root of the recent project {shown}"),
                RECENT_FIX,
            );
        }
        if strictly_inside(abs, recent) {
            return refusal(
                format!("it lies inside the recent project {shown}"),
                RECENT_FIX,
            );
        }
        if strictly_inside(recent, abs) {
            return refusal(format!("it holds the recent project {shown}"), RECENT_FIX);
        }
    }
    if !project.is_empty() && strictly_inside(abs, project) {
        let rel = abs[project.len()..].join("/");
        if let Some(name) = am_domain::config_name_in(&rel) {
            return refusal(
                format!(
                    "its path in the project bears the config name '{name}'; config and runtime files are never linked"
                ),
                CONFIG_NAME_FIX,
            );
        }
        if access == Access::ReadWrite {
            return refusal(
                "it lies inside the project, and a folder inside a project is linked read-only",
                READ_ONLY_FIX,
            );
        }
    }
    None
}

/// What the name-only walk of a project subfolder found (AD-30).
enum Walk {
    Clean,
    /// An entry (path relative to the folder) bearing a config name.
    Named(String, &'static str),
    /// A folder (relative path, `""` for the folder itself) that cannot be
    /// read, and why.
    Unreadable(String, std::io::Error),
    TooMany,
}

/// Reads the names in `root`'s subtree through `lstat` only: a link is never
/// followed, and the walk stops at the first config-named entry, at a folder
/// it cannot read, or past [`WALK_CAP`] entries.
fn walk_names(root: &Path) -> Walk {
    let mut stack = vec![(root.to_path_buf(), String::new())];
    let mut count = 0usize;
    while let Some((dir, rel)) = stack.pop() {
        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(e) => return Walk::Unreadable(rel, e),
        };
        for entry in read {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => return Walk::Unreadable(rel, e),
            };
            count += 1;
            if count > WALK_CAP {
                return Walk::TooMany;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let entry_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if let Some(config) = am_domain::config_name_of(&name) {
                return Walk::Named(entry_rel, config);
            }
            // `DirEntry::file_type` does not follow a link.
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push((entry.path(), entry_rel)),
                Ok(_) => {}
                Err(e) => return Walk::Unreadable(entry_rel, e),
            }
        }
    }
    Walk::Clean
}

/// The nearest folder at or above `path` that holds `company.yaml`.
fn project_root_above(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|a| a.join("company.yaml").is_file())
        .map(Path::to_path_buf)
}

/// The canonical components of `path`, or its lexical ones when it cannot
/// be canonicalised (it does not exist).
fn canonical_components(path: &Path) -> Vec<String> {
    match std::fs::canonicalize(path) {
        Ok(c) => components(&c),
        Err(_) => std::path::absolute(path)
            .map(|p| components(&p))
            .unwrap_or_default(),
    }
}

/// Checks a linked folder's path (AD-30 as amended 2026-11-20 and
/// 2026-11-22) and returns where it resolves to on disk when that can be
/// known, for the existence check. `None` (with an error at the path's line)
/// when the path is refused. The location is judged as written (lexically)
/// and, when it exists, as canonicalised; a project subfolder's subtree is
/// then read for config names.
fn folder_location(
    rep: &mut Report,
    places: &Places,
    t: &Text,
    access: Access,
) -> Option<Option<PathBuf>> {
    let written = t.value.as_str();
    let refuse = |rep: &mut Report, r: Refusal| {
        rep.error(
            t.line,
            format!("folder path '{written}' is not allowed: {}", r.why),
            r.fix,
        );
    };
    if written.split('/').any(is_agentic) {
        refuse(
            rep,
            Refusal {
                why: "a .agentic folder holds the app's runtime files".into(),
                fix: FOLDER_FIX,
            },
        );
        return None;
    }
    if written.starts_with('/') {
        refuse(
            rep,
            Refusal {
                why: "an absolute path; write it relative to the project or to ~/".into(),
                fix: FOLDER_FIX,
            },
        );
        return None;
    }
    let (home_relative, rest) = if written == "~" {
        (true, "")
    } else if let Some(rest) = written.strip_prefix("~/") {
        (true, rest)
    } else if written.starts_with('~') {
        refuse(
            rep,
            Refusal {
                why: "write ~/ for your own home folder".into(),
                fix: FOLDER_FIX,
            },
        );
        return None;
    } else {
        (false, written)
    };
    let lexical = |p: &Path| {
        std::path::absolute(p)
            .map(|p| components(&p))
            .unwrap_or_default()
    };
    // Without a known home folder, `~/` paths are judged against a stand-in
    // home (`~`), which no other place can equal.
    let home = places.home.as_deref().map(lexical);
    let frame = Frame {
        home: Some(home.clone().unwrap_or_else(|| vec!["~".to_string()])),
        project: lexical(&places.project),
        recent: places.recent_roots.iter().map(|r| lexical(r)).collect(),
    };
    let (parts, ups) = normalise(rest);
    if home_relative && home.is_none() && ups > 0 {
        refuse(
            rep,
            Refusal {
                why: "it climbs above the home folder".into(),
                fix: FOLDER_FIX,
            },
        );
        return None;
    }
    let base = if home_relative {
        frame.home.clone().unwrap_or_default()
    } else {
        frame.project.clone()
    };
    let abs = climb(&base, ups, &parts);
    if let Some(r) = refused_location(&abs, &frame, access) {
        refuse(rep, r);
        return None;
    }
    if home_relative && home.is_none() {
        return Some(None);
    }
    let location = path_of(&abs);
    let Ok(canonical) = std::fs::canonicalize(&location) else {
        // Not on disk yet (the caller warns): only the lexical judgement,
        // plus the write rule for whatever project holds where it would be.
        if access == Access::ReadWrite
            && let Some(root) = project_root_above(&location)
        {
            refuse(rep, project_write_refusal(&root));
            return None;
        }
        return Some(Some(location));
    };
    let canon = components(&canonical);
    let canon_frame = Frame {
        home: places.home.as_deref().map(canonical_components),
        project: canonical_components(&places.project),
        recent: places
            .recent_roots
            .iter()
            .map(|r| canonical_components(r))
            .collect(),
    };
    if let Some(r) = refused_location(&canon, &canon_frame, access) {
        refuse(rep, r);
        return None;
    }
    if access == Access::ReadWrite
        && let Some(root) = project_root_above(&canonical)
    {
        refuse(rep, project_write_refusal(&root));
        return None;
    }
    if strictly_inside(&canon, &canon_frame.project) && canonical.is_dir() {
        let shown = |rel: &str| {
            if rel.is_empty() {
                written.to_string()
            } else {
                format!("{}/{rel}", written.trim_end_matches('/'))
            }
        };
        let found = match walk_names(&canonical) {
            Walk::Clean => None,
            Walk::Named(entry, name) => Some(Refusal {
                why: format!(
                    "it holds '{}', which bears the config name '{name}'; config and runtime files are never linked",
                    shown(&entry)
                ),
                fix: ENTRY_FIX,
            }),
            Walk::Unreadable(rel, e) => Some(Refusal {
                why: format!(
                    "the app cannot read '{}' ({e}), so it cannot check the folder for config names",
                    shown(&rel)
                ),
                fix: WALK_FIX,
            }),
            Walk::TooMany => Some(Refusal {
                why: "it holds more than 100,000 entries, so the app cannot check them all for config names".into(),
                fix: WALK_FIX,
            }),
        };
        if let Some(r) = found {
            refuse(rep, r);
            return None;
        }
    }
    Some(Some(location))
}

/// The refusal of write access to a folder inside the project at `root`
/// (any folder holding `company.yaml`, AD-30).
fn project_write_refusal(root: &Path) -> Refusal {
    Refusal {
        why: format!(
            "it lies inside a project ({} holds company.yaml), and a folder inside a project is linked read-only",
            root.display()
        ),
        fix: READ_ONLY_FIX,
    }
}

/// A seat's `capabilities:` with the defaults filled in (AD-46).
fn seat_capabilities(
    rep: &mut Report,
    refs: &mut Refs,
    f: &Fields,
) -> BTreeMap<Capability, CapabilitySetting> {
    let mut out: BTreeMap<Capability, CapabilitySetting> = Capability::all()
        .into_iter()
        .map(|c| {
            (
                c,
                CapabilitySetting {
                    on: c.default_on(),
                    provider: BUILTIN_PROVIDER.to_string(),
                },
            )
        })
        .collect();
    let Some(node) = f.get("capabilities") else {
        return out;
    };
    if node.kind == Kind::Null {
        return out;
    }
    let Some(c) = fields(rep, node, "capabilities") else {
        return out;
    };
    let ids: Vec<&str> = Capability::all().iter().map(|c| c.id()).collect();
    let mut allowed = ids.clone();
    allowed.push(LEGACY_FOLDER_ACCESS_KEY);
    c.allow(rep, &allowed);
    let both = c.get("folder_access").is_some();
    for (key, value) in c.entries {
        let cap = if key.name == LEGACY_FOLDER_ACCESS_KEY {
            if both {
                rep.error(
                    key.line,
                    "both 'documents' and 'folder_access' are set; 'documents' is the old name of folder_access",
                    "remove `documents:` and keep `folder_access:`",
                );
                continue;
            }
            Capability::FolderAccess
        } else if let Some(cap) = Capability::parse(&key.name) {
            cap
        } else {
            continue; // reported by allow()
        };
        let Some(e) = fields(rep, value, "capability") else {
            continue;
        };
        e.allow(rep, &["on", "provider"]);
        let on = e.bool(rep, "on");
        if e.absent("on") {
            rep.error(
                key.line,
                format!("capability '{}' is missing 'on'", key.name),
                format!("add `on: true` or `on: false` under `{}:`", key.name),
            );
        }
        let mut provider = BUILTIN_PROVIDER.to_string();
        if let Some(p) = e.text(rep, "provider")
            && p.value != BUILTIN_PROVIDER
        {
            match cap.provider_kind() {
                None => rep.error(
                    p.line,
                    format!(
                        "{} offers the built-in provider only, not '{}'",
                        cap.id(),
                        p.value
                    ),
                    "set `provider: builtin` or remove the provider line",
                ),
                Some(kind) => {
                    refs.push(
                        rep,
                        p.line,
                        RefKind::AccountOfKind {
                            want: kind,
                            user: cap.id().to_string(),
                            alternative: Some("set `provider: builtin`".into()),
                        },
                        &p.value,
                    );
                    provider = p.value;
                }
            }
        }
        out.insert(
            cap,
            CapabilitySetting {
                on: on.unwrap_or(cap.default_on()),
                provider,
            },
        );
    }
    out
}

/// A seat's `folders:` (AD-30).
fn seat_folders(rep: &mut Report, places: &Places, f: &Fields) -> Vec<Folder> {
    let mut out = Vec::new();
    let mut ids = Vec::new();
    for item in f.list(rep, "folders") {
        let Some(fo) = fields(rep, item, "folder") else {
            continue;
        };
        fo.allow(rep, &["id", "path", "access", "include", "exclude"]);
        let id = fo.req_id(rep, "id");
        let path = fo.req_text(rep, "path", "notes");
        let access = match fo.choice(rep, "access", &["read", "read_write"]) {
            Some(a) if a.value == "read_write" => Access::ReadWrite,
            _ => Access::Read,
        };
        let include = globs(rep, &fo, "include", GlobCase::Folder);
        let exclude = globs(rep, &fo, "exclude", GlobCase::Folder);
        let mut path_ok = false;
        if let Some(p) = &path
            && let Some(location) = folder_location(rep, places, p, access)
        {
            path_ok = true;
            if let Some(location) = location {
                match std::fs::metadata(&location) {
                    Ok(m) if m.is_dir() => {}
                    Ok(_) => {
                        path_ok = false;
                        rep.error(
                            p.line,
                            format!("folder path '{}' is not a folder", p.value),
                            "link a folder, not a file",
                        );
                    }
                    Err(_) => rep.warning(
                        p.line,
                        format!("folder '{}' does not exist yet", p.value),
                        "create the folder or fix the path; the app checks it again when it links the folder",
                    ),
                }
            }
        }
        if let Some(id) = &id {
            ids.push(id.clone());
        }
        if let (Some(id), Some(path), true) = (id, path, path_ok) {
            out.push(Folder {
                id: id.value,
                path: path.value,
                access,
                include,
                exclude,
            });
        }
    }
    unique(rep, "folder", &ids);
    out
}

/// A seat's `knowledge:` entries, relative to its knowledge folder
/// (`knowledge/<seat-id>/` in the project's runtime folder, AD-32). A file
/// missing from the folder the caller names is a warning; with none (a
/// project not yet opened on this Mac) it is not checked.
fn seat_knowledge(
    rep: &mut Report,
    places: &Places,
    stem: &str,
    f: &Fields,
) -> Vec<KnowledgeEntry> {
    let mut out = Vec::new();
    let mut files = Vec::new();
    for item in f.list(rep, "knowledge") {
        let Some(k) = fields(rep, item, "knowledge entry") else {
            continue;
        };
        k.allow(rep, &["file", "note"]);
        let Some(file) = k.req_text(rep, "file", "reference.md") else {
            continue;
        };
        let bad = file.value.starts_with('/')
            || file.value.starts_with('~')
            || file.value.contains('\\')
            || file.value.split('/').any(|c| c == ".." || c.is_empty());
        if bad {
            rep.error(
                file.line,
                format!(
                    "reference file '{}' must be a name inside the seat's knowledge folder (knowledge/{stem}/)",
                    file.value
                ),
                format!(
                    "write the file name relative to knowledge/{stem}/, without `..`, `~` or a leading /"
                ),
            );
            continue;
        }
        if let Some(root) = &places.knowledge_root {
            let folder = root.join(stem);
            if !folder.join(&file.value).is_file() {
                rep.warning(
                    file.line,
                    format!(
                        "reference file '{}' is not in {}",
                        file.value,
                        folder.display()
                    ),
                    "copy the file there (reference files live in the project's runtime folder, not in the project), or remove the entry",
                );
            }
        }
        files.push(file.clone());
        out.push(KnowledgeEntry {
            file: file.value,
            note: value(k.text(rep, "note")),
        });
    }
    unique(rep, "reference file", &files);
    out
}

/// Where an http or https URL goes: scheme, host (lowercase) and port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UrlTarget {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

/// The target of an http or https URL, or `None`.
fn http_target(text: &str) -> Option<UrlTarget> {
    let u = url::Url::parse(text).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str().filter(|h| !h.is_empty())?.to_ascii_lowercase();
    Some(UrlTarget {
        scheme: u.scheme().to_string(),
        host,
        port: u.port_or_known_default()?,
    })
}

/// True when one of `patterns` admits a request to `target` (AD-48:
/// `HostPattern` is the only matcher).
pub(crate) fn admitted(patterns: &[am_domain::HostPattern], target: &UrlTarget) -> bool {
    patterns
        .iter()
        .any(|p| p.admits(&target.scheme, &target.host, target.port))
}

/// The fix for a refused host pattern.
fn host_fix(e: &am_domain::HostPatternError) -> String {
    match e.host_hint() {
        Some(host) => format!("write the host only, e.g. {host}"),
        None => "write a host name such as docs.example.org, or `*.` and a domain of at least two labels such as *.example.org".into(),
    }
}

/// The fix of a host a seat's allow-list does not admit (AD-48).
pub(crate) fn allow_host_fix(seat: &str, host: &str, or: &str) -> String {
    format!(
        "add {host} (or a pattern covering it) to `allowed_hosts:` in seats/{seat}.md (the app confirms a new host), or {or}"
    )
}

/// A seat's `allowed_hosts:` (AD-48), each parsed by `HostPattern`.
fn seat_hosts(rep: &mut Report, f: &Fields) -> Vec<am_domain::HostPattern> {
    let mut out: Vec<am_domain::HostPattern> = Vec::new();
    for t in f.texts(rep, "allowed_hosts") {
        match am_domain::HostPattern::parse(&t.value) {
            Ok(p) if out.contains(&p) => rep.error(
                t.line,
                format!("host pattern '{}' appears twice", t.value),
                format!("remove the second '{}'", t.value),
            ),
            Ok(p) => out.push(p),
            Err(e) => rep.error(
                t.line,
                format!("host pattern '{}' is not allowed: {e}", t.value),
                host_fix(&e),
            ),
        }
    }
    out
}

/// A seat's `allowed_hosts`, read from the node without reporting (for the
/// cross-file Source scope check, so a local error does not cascade).
pub(crate) fn declared_hosts(root: &Node) -> Vec<am_domain::HostPattern> {
    root.as_map()
        .and_then(|m| m.iter().find(|(k, _)| k.name == "allowed_hosts"))
        .and_then(|(_, v)| match &v.kind {
            Kind::Seq(items) => Some(items),
            _ => None,
        })
        .map(|items| {
            items
                .iter()
                .filter_map(|i| match &i.kind {
                    Kind::Str(t) => am_domain::HostPattern::parse(t).ok(),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A seat's saved `links:`; a link its own `allowed_hosts` does not admit is
/// a warning.
fn seat_links(
    rep: &mut Report,
    stem: &str,
    f: &Fields,
    hosts: &[am_domain::HostPattern],
) -> Vec<Link> {
    let mut out = Vec::new();
    for item in f.list(rep, "links") {
        let Some(l) = fields(rep, item, "link") else {
            continue;
        };
        l.allow(rep, &["title", "url", "group"]);
        let title = l.req_text(rep, "title", "Link title");
        let url = l.req_text(rep, "url", "https://…");
        let url = url.filter(|u| match http_target(&u.value) {
            Some(target) => {
                if !admitted(hosts, &target) {
                    rep.warning(
                        u.line,
                        format!(
                            "link host '{}' is not on the allow-list of seat '{stem}'",
                            target.host
                        ),
                        allow_host_fix(stem, &target.host, "remove the link"),
                    );
                }
                true
            }
            None => {
                rep.error(
                    u.line,
                    format!("link '{}' is not an http or https URL", u.value),
                    "use a web address starting with https:// (or http://)",
                );
                false
            }
        });
        if let (Some(title), Some(url)) = (title, url) {
            out.push(Link {
                title: title.value,
                url: url.value,
                group: value(l.text(rep, "group")),
            });
        }
    }
    out
}

/// A seat's frontmatter (already parsed) plus its body.
pub(crate) fn seat(
    rep: &mut Report,
    refs: &mut Refs,
    places: &Places,
    stem: &str,
    root: &Node,
    body: &str,
) -> Option<Seat> {
    let f = fields(rep, root, "seat")?;
    f.allow(rep, SEAT_KEYS);
    id_is_stem(rep, &f, stem, "md");
    let name = f.req_text(rep, "name", "Seat name");
    let role = f.req_text(rep, "role", "Analyst");
    let team = f.req_id(rep, "team");
    if let Some(t) = &team {
        refs.push(rep, t.line, RefKind::Team, &t.value);
    }
    let reports_to = f.id(rep, "reports_to");
    if let Some(r) = &reports_to {
        refs.push(rep, r.line, RefKind::Seat, &r.value);
        refs.edge(rep, Tree::ReportsTo, stem, &r.value, r.line);
    }
    let goal = f
        .text(rep, "goal")
        .filter(|t| max_chars(rep, t, "goal", GOAL_MAX_CHARS));
    let backstory = f
        .text(rep, "backstory")
        .filter(|t| max_chars(rep, t, "backstory", BACKSTORY_MAX_CHARS));
    let avatar = f.get("avatar").and_then(|n| {
        let a = fields(rep, n, "avatar")?;
        a.allow(rep, &["tint"]);
        if a.absent("tint") {
            rep.error(
                a.line,
                "avatar is missing 'tint'",
                format!("add `tint:` with one of: {}", TINTS.join(", ")),
            );
        }
        Some(Avatar {
            tint: a.choice(rep, "tint", TINTS)?.value,
        })
    });
    let model = f
        .get("model")
        .and_then(|n| model_ref(rep, refs, n, "model"));
    let fallback: Vec<ModelRef> = f
        .list(rep, "fallback")
        .into_iter()
        .filter_map(|n| model_ref(rep, refs, n, "fallback model"))
        .collect();
    let capabilities = seat_capabilities(rep, refs, &f);
    let folders = seat_folders(rep, places, &f);
    if !folders.is_empty()
        && !capabilities[&Capability::FolderAccess].on
        && let Some((key, _)) = f.entries.iter().find(|(k, _)| k.name == "folders")
    {
        rep.warning(
            key.line,
            "folders are linked but folder_access is off, so this seat cannot read them",
            "switch on folder_access, or remove the folders",
        );
    }
    let text_fallback = f.bool(rep, "text_fallback").unwrap_or(false);
    let skills = f.ids(rep, "skills");
    for s in &skills {
        refs.push(rep, s.line, RefKind::Skill, &s.value);
    }
    unique(rep, "skill", &skills);
    let knowledge = seat_knowledge(rep, places, stem, &f);
    let allowed_hosts = seat_hosts(rep, &f);
    let links = seat_links(rep, stem, &f, &allowed_hosts);

    // Grants: the capability expansion, read_skill_file with a skill, then
    // the listed tools that belong to no capability (`draft_message`,
    // `propose_change`). A listed tool of a capability grants nothing: it
    // is an error while its capability is off (story 3.20: `write_document`
    // comes only from Write documents). Never a skill's allowed-tools
    // (AD-38).
    let on: Vec<Capability> = capabilities
        .iter()
        .filter(|(_, s)| s.on)
        .map(|(c, _)| *c)
        .collect();
    let read_write = folders.iter().any(|f| f.access == Access::ReadWrite);
    let mut grants: BTreeSet<String> = capability::expand(&on, read_write);
    if !skills.is_empty() {
        grants.insert(SKILL_TOOL.to_string());
    }
    let tools = f.texts(rep, "tools");
    for t in &tools {
        refs.push(rep, t.line, RefKind::Tool, &t.value);
        if builtin_tool(&t.value).is_none() {
            grants.insert(t.value.clone()); // an MCP tool (or unknown, reported)
            continue;
        }
        match capability_of_tool(&t.value) {
            None if t.value == SKILL_TOOL && skills.is_empty() => rep.error(
                t.line,
                "read_skill_file comes with an attached skill",
                "attach a skill under `skills:`, or remove read_skill_file from tools",
            ),
            None => {
                grants.insert(t.value.clone());
            }
            Some(cap) if !on.contains(&cap) => rep.error(
                t.line,
                format!(
                    "tool '{}' needs the {} capability, which is off",
                    t.value,
                    cap.id()
                ),
                format!(
                    "switch on {0} in capabilities (`{0}: {{ on: true }}`), or remove {1} from tools",
                    cap.id(),
                    t.value
                ),
            ),
            Some(_) if t.value == FOLDER_WRITE_TOOL && !read_write => rep.error(
                t.line,
                "tool 'write_file' needs a folder linked read_write",
                "link a folder with `access: read_write` under folders:, or remove write_file from tools",
            ),
            Some(_) => {}
        }
    }
    unique(rep, "tool", &tools);
    let tool_limits = builtin_settings(rep, &f, "tool_limits", "tool limit", true);
    let budget = f.get("budget").and_then(|n| {
        let b = fields(rep, n, "budget")?;
        b.allow(
            rep,
            &[
                "per_run",
                "scheduled_per_run",
                "per_week",
                "per_month",
                "on_breach",
            ],
        );
        let on_breach = b.choice(rep, "on_breach", &["ask", "stop"]);
        Some(Budget {
            per_run: b.micros(rep, "per_run"),
            per_week: b.micros(rep, "per_week"),
            per_month: b.micros(rep, "per_month"),
            scheduled_per_run: b.micros(rep, "scheduled_per_run"),
            on_breach: match on_breach {
                Some(t) if t.value == "stop" => OnBreach::Stop,
                _ => OnBreach::Ask,
            },
        })
    });
    Some(Seat {
        id: stem.to_string(),
        name: name?.value,
        role: role?.value,
        team: team?.value,
        description: value(f.text(rep, "description")),
        reports_to: value(reports_to),
        model,
        fallback,
        tools: tools.into_iter().map(|t| t.value).collect(),
        tool_limits,
        budget,
        goal: value(goal),
        backstory: value(backstory),
        avatar,
        capabilities,
        folders,
        text_fallback,
        skills: skills.into_iter().map(|s| s.value).collect(),
        knowledge,
        links,
        allowed_hosts,
        grants,
        instructions: body.to_string(),
    })
}

/// True when a seat's frontmatter switches `crawl` on, read from the node
/// so that one local error does not cascade into Source errors.
pub(crate) fn declared_crawl_on(root: &Node) -> bool {
    root.as_map()
        .and_then(|m| m.iter().find(|(k, _)| k.name == "capabilities"))
        .and_then(|(_, caps)| caps.as_map())
        .and_then(|m| m.iter().find(|(k, _)| k.name == Capability::Crawl.id()))
        .and_then(|(_, c)| c.as_map())
        .and_then(|m| m.iter().find(|(k, _)| k.name == "on"))
        .is_some_and(|(_, v)| v.kind == Kind::Bool(true))
}

/// A step's run-graph keys (AD-40) that `agentic run` cannot honour yet,
/// declared in `workflows/*.yaml` and checked by their stories (4.15 and
/// 12.23). `Step::run_graph` names the ones a step declares. Story 3.14
/// checks and runs `seats`, `join` and `max_parallel` ([`FAN_OUT_KEYS`]),
/// as 3.3 did for `loop_back`; 3.16 moved `review` into `handoff:`.
const RUN_GRAPH_KEYS: &[&str] = &["over_folder", "routes", "files"];

/// Story 3.15 (AD-41): a step's cross-department hand-off, `handoff: { to,
/// payload, review? }`; `agentic run` honours it, and its `review:` (story
/// 3.16, AD-42).
const HAND_OFF_KEY: &str = "handoff";

/// Story 3.16 (AD-42): a review's longest `timeout`.
const REVIEW_TIMEOUT_MAX: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// Story 3.16 (AD-36): a review's `max_returns` when absent, and its most.
const REVIEW_MAX_RETURNS_DEFAULT: u32 = 2;
const REVIEW_MAX_RETURNS_MAX: i64 = 5;

/// Story 3.14 (AD-40): a fan-out step's `seats` and `max_parallel`, and a
/// fan-in's `join`.
const FAN_OUT_KEYS: &[&str] = &["seats", "join", "max_parallel"];

/// How many seats a fan-out step names (AD-40).
const FAN_OUT_SEATS: std::ops::RangeInclusive<usize> = 2..=8;

/// A join's longest `timeout` (AD-40), and its default.
const JOIN_TIMEOUT_MAX: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
pub(crate) const JOIN_TIMEOUT_DEFAULT: std::time::Duration =
    std::time::Duration::from_secs(30 * 60);

/// A step's hand-off and loop keys (story 3.3, AD-36, AD-11): `loop_back`,
/// `gate` and `limits`, and story 3.4's `max_returns` beside `gate`. They
/// are not run-graph keys: `agentic run` honours them.
const STEP_LOOP_KEYS: &[&str] = &["loop_back", "gate", "limits", "max_returns"];

/// How many returns a gate takes when it names no `max_returns` (story
/// 3.4, Decision 1).
pub(crate) const DEFAULT_MAX_RETURNS: u32 = 2;

/// Story 3.14 (AD-40; Q3's owner condition): a fan-out step's `seats:`, 2
/// to 8 distinct config ids, each a known seat with a model (checked once
/// every seat is read). Each problem is an error at the `seats:` line or
/// its entry's, with its fix. The ids in declared order (only the ones
/// that are config ids).
fn fan_out_seats(rep: &mut Report, refs: &mut Refs, s: &Fields, step: &str) -> Vec<String> {
    let Some(line) = line_of_key(s, "seats").filter(|_| !s.absent("seats")) else {
        return Vec::new();
    };
    let ids = s.ids(rep, "seats");
    let written = s.list(rep, "seats").len();
    if !FAN_OUT_SEATS.contains(&written) {
        rep.error(
            line,
            format!(
                "fan-out step '{step}' names {written} seat(s) in `seats:`; a fan-out step runs on 2 to 8 seats"
            ),
            "list 2 to 8 seats under `seats:`, or give the step one `seat:` instead",
        );
    }
    let mut out: Vec<String> = Vec::new();
    for t in &ids {
        if out.contains(&t.value) {
            rep.error(
                line,
                format!(
                    "fan-out step '{step}' names the seat '{}' twice in `seats:`; each branch is one seat",
                    t.value
                ),
                format!("remove the second '{}' from `seats:`", t.value),
            );
            continue;
        }
        refs.push(rep, t.line, RefKind::Seat, &t.value);
        refs.push(rep, t.line, RefKind::ModelSeat, &t.value);
        out.push(t.value.clone());
    }
    out
}

/// A fan-in's `join:` as the checks across steps read it: its line, `from`,
/// and `quorum` with its line (story 3.14).
type JoinPlace = (u32, Text, Option<(u32, u32)>);

/// What the checks across a workflow's fan-out steps need of one step
/// (story 3.14).
struct FanOutPlace {
    id: Option<String>,
    line: u32,
    /// A fan-out step (`seats:` or `over_folder:`), and how many seats it
    /// names (`None` for a folder fan-out).
    fan_out: bool,
    seats: Option<usize>,
    /// A fan-in's `join:` as read: its line, `from`, and `quorum` with its
    /// line.
    join: Option<JoinPlace>,
}

/// Story 3.14 (AD-40): a fan-in's `join:` on a step that is not a fan-out
/// step. Every problem is an error at its line with its fix. Returns the
/// join and, for the checks across steps, its line, `from` and quorum.
fn step_join(
    rep: &mut Report,
    s: &Fields,
    fan_out: bool,
    step: &str,
) -> (Option<Join>, Option<JoinPlace>) {
    let Some(node) = s.get("join").filter(|n| n.kind != Kind::Null) else {
        return (None, None);
    };
    if fan_out {
        rep.error(
            node.line.min(line_of_key(s, "join").unwrap_or(node.line)),
            format!(
                "fan-out step '{step}' declares `join:`; a join belongs to the fan-in, the step right after the fan-out, which runs on one seat"
            ),
            "move `join:` to the step after this one, which names one `seat:`",
        );
        return (None, None);
    }
    let join_line = line_of_key(s, "join").unwrap_or(node.line);
    let Some(j) = fields(rep, node, "join") else {
        return (None, None);
    };
    j.allow(
        rep,
        &["from", "wait", "quorum", "timeout", "on_branch_failure"],
    );
    let from = j.req_id(rep, "from");
    let wait = j.choice(rep, "wait", &["all", "quorum"]);
    let bad_wait = !j.absent("wait") && wait.is_none();
    let wait_value = match wait.as_ref().map(|t| t.value.as_str()) {
        Some("quorum") => JoinWait::Quorum,
        _ => JoinWait::All,
    };
    let quorum = j.int(rep, "quorum", 1, 8).map(|q| q as u32);
    let quorum_line = line_of_key(&j, "quorum");
    let bad_quorum = !j.absent("quorum") && quorum.is_none();
    let mut ok = from.is_some() && !bad_wait && !bad_quorum;
    match (wait_value, quorum, bad_quorum) {
        (JoinWait::Quorum, None, false) => {
            rep.error(
                wait.as_ref().map_or(join_line, |t| t.line),
                format!(
                    "the join of step '{step}' waits for a quorum and names none; `wait: quorum` needs `quorum:`"
                ),
                "add `quorum:` with how many branches must succeed (1 to the number of seats), or set `wait: all`",
            );
            ok = false;
        }
        (JoinWait::All, Some(_), _) => {
            rep.error(
                quorum_line.unwrap_or(join_line),
                format!(
                    "the join of step '{step}' names a quorum and waits for all branches; a quorum is read only with `wait: quorum`"
                ),
                "set `wait: quorum`, or remove `quorum:`",
            );
            ok = false;
        }
        _ => {}
    }
    let timeout = j.duration(
        rep,
        "timeout",
        std::time::Duration::from_secs(1),
        JOIN_TIMEOUT_MAX,
    );
    if !j.absent("timeout") && timeout.is_none() {
        ok = false;
    }
    let policy = j.choice(rep, "on_branch_failure", &["fail", "continue", "ask"]);
    if !j.absent("on_branch_failure") && policy.is_none() {
        ok = false;
    }
    let on_branch_failure = match policy.as_ref().map(|t| t.value.as_str()) {
        Some("continue") => BranchFailure::Continue,
        Some("ask") => BranchFailure::Ask,
        _ => BranchFailure::Fail,
    };
    if on_branch_failure == BranchFailure::Continue && wait_value != JoinWait::Quorum {
        rep.error(
            policy.as_ref().map_or(join_line, |t| t.line),
            format!(
                "the join of step '{step}' continues after a branch failure and waits for all branches; `on_branch_failure: continue` needs a quorum"
            ),
            "set `wait: quorum` with a `quorum:`, or choose `on_branch_failure: fail` or `ask`",
        );
        ok = false;
    }
    let place = from
        .clone()
        .map(|f| (join_line, f, quorum.zip(quorum_line)));
    let join = from.filter(|_| ok).map(|f| Join {
        from: f.value,
        wait: wait_value,
        quorum,
        timeout: timeout.unwrap_or(JOIN_TIMEOUT_DEFAULT),
        on_branch_failure,
    });
    (join, place)
}

/// Story 3.14 (AD-40, D10, D13): the checks across a workflow's fan-out
/// steps. A fan-out step is followed by its fan-in or is the last step; a
/// join's `from` is the fan-out step right before it; its quorum is at most
/// the number of seats.
fn fan_out_checks(rep: &mut Report, steps: &[FanOutPlace]) {
    for (i, step) in steps.iter().enumerate() {
        let name = step.id.as_deref().unwrap_or("?");
        if step.fan_out
            && let Some(next) = steps.get(i + 1)
        {
            let joins_this = next
                .join
                .as_ref()
                .is_some_and(|(_, from, _)| Some(from.value.as_str()) == step.id.as_deref());
            if !joins_this {
                let next_name = next.id.as_deref().unwrap_or("?");
                rep.error(
                    step.line,
                    format!(
                        "fan-out step '{name}' is followed by step '{next_name}', which is not its fan-in; a fan-out step is followed by the step that joins it (`join: {{ from: {name} }}`) or is the workflow's last step"
                    ),
                    format!(
                        "add `join:` with `from: {name}` to step '{next_name}', or make '{name}' the last step"
                    ),
                );
            }
        }
        let Some((join_line, from, quorum)) = &step.join else {
            continue;
        };
        let before = i.checked_sub(1).map(|b| &steps[b]);
        match before {
            Some(b) if b.fan_out && b.id.as_deref() == Some(from.value.as_str()) => {
                if let (Some(n), Some((q, line))) = (b.seats, quorum)
                    && (*q as usize) > n
                {
                    rep.error(
                        *line,
                        format!(
                            "the join of step '{name}' needs a quorum of {q}, and '{}' fans out to {n} seats; a quorum is 1 to the number of branches",
                            from.value
                        ),
                        format!("set `quorum:` to a number from 1 to {n}"),
                    );
                }
            }
            _ => {
                let _ = join_line;
                rep.error(
                    from.line,
                    format!(
                        "step '{name}' joins '{}', which is not the fan-out step right before it; a fan-in joins the fan-out step (`seats:`) just before it",
                        from.value
                    ),
                    match before.and_then(|b| b.id.as_deref()) {
                        Some(prev) => format!(
                            "set `from:` to the fan-out step before '{name}', or make '{prev}' a fan-out step with `seats:`"
                        ),
                        None => "remove `join:`; the first step has no fan-out before it".to_string(),
                    },
                );
            }
        }
    }
}

/// Story 3.15: what a step's hand-off is checked against within its step.
struct HandOffPlace<'a> {
    fan_out: bool,
    gate: bool,
    loop_back: bool,
    document: Option<&'a str>,
    table: Option<&'a str>,
}

/// A value for a message: printable, never a raw control character (C2).
fn shown(v: &str) -> String {
    v.escape_debug().to_string()
}

/// Story 3.15 (AD-41; V1, V2's form, V5, V7): `handoff: { to, payload,
/// review? }`. `to` is `<team>/<workflow>` or `<team>/<workflow>/<step>`,
/// config ids; `payload` is `output`, `document:<the step's document>` or
/// `rows:<the step's table>`; not on a fan-out step, a gate or a step that
/// loops back. The declaration when its shape is sound; its `to:` and
/// `payload:` lines go to `refs` for the checks across files.
fn step_hand_off(
    rep: &mut Report,
    refs: &mut Refs,
    s: &Fields,
    step: &str,
    place: HandOffPlace,
) -> Option<HandOffDecl> {
    let line = line_of_key(s, HAND_OFF_KEY)?;
    let node = s.get(HAND_OFF_KEY)?;
    for (yes, what, fix) in [
        (
            place.fan_out,
            "a fan-out step sends no hand-off; its fan-in (the step after it) sends one",
            "move `handoff:` to the fan-in step after it",
        ),
        (
            place.gate,
            "a gate makes no model call and has no output of its own to hand off",
            "move `handoff:` to the step before the gate, or remove it",
        ),
        (
            place.loop_back,
            "a step that loops back hands its work back inside the workflow, not to another department",
            "remove `loop_back:` or `handoff:` from the step",
        ),
    ] {
        if yes {
            rep.error(
                line,
                format!("step '{step}' declares `handoff`; {what}"),
                fix,
            );
            return None;
        }
    }
    let h = fields(rep, node, "handoff")?;
    h.allow(rep, &["to", "payload", "review"]);
    let review = hand_off_review(rep, &h, step);
    let to = match h.text(rep, "to") {
        Some(t) => Some(t),
        None => {
            rep.error(
                line,
                format!("the hand-off of step '{step}' has no `to:`"),
                "add `to: <team-id>/<workflow-id>` (another workflow) or `to: <team-id>/<workflow-id>/<step-id>` (the next step)",
            );
            None
        }
    };
    let payload = match h.text(rep, "payload") {
        Some(t) => Some(t),
        None => {
            rep.error(
                line,
                format!("the hand-off of step '{step}' has no `payload:`"),
                "add `payload: output`, `payload: document:<the step's document>` or `payload: rows:<the step's table>`",
            );
            None
        }
    };
    let to_parts = to.as_ref().and_then(|t| {
        let parts: Vec<&str> = t.value.split('/').collect();
        if (2..=3).contains(&parts.len()) && parts.iter().all(|p| is_config_id(p)) {
            Some((
                parts[0].to_string(),
                parts[1].to_string(),
                parts.get(2).map(|p| p.to_string()),
            ))
        } else {
            rep.error(
                t.line,
                format!(
                    "the hand-off `to` '{}' of step '{step}' is not <team-id>/<workflow-id> or <team-id>/<workflow-id>/<step-id>",
                    shown(&t.value)
                ),
                "name the receiving team and workflow by their ids (lowercase words joined by hyphens), and the next step's id to hand off into a step of this workflow",
            );
            None
        }
    });
    let payload_decl = payload.as_ref().and_then(|p| {
        let v = p.value.as_str();
        let bad = |rep: &mut Report, why: String, fix: String| {
            rep.error(p.line, why, fix);
            None
        };
        if v == "output" {
            return Some(PayloadDecl::Output);
        }
        if let Some(id) = v.strip_prefix("document:") {
            return match place.document {
                Some(own) if own == id && is_config_id(id) => {
                    Some(PayloadDecl::Document(id.to_string()))
                }
                Some(own) => bad(
                    rep,
                    format!(
                        "the hand-off payload '{}' of step '{step}' is not the document the step writes ('{own}')",
                        shown(v)
                    ),
                    format!("write `payload: document:{own}`, or `payload: output`"),
                ),
                None => bad(
                    rep,
                    format!(
                        "the hand-off payload '{}' of step '{step}' names a document, and the step writes none",
                        shown(v)
                    ),
                    "declare `document:` on the step, or write `payload: output`".to_string(),
                ),
            };
        }
        if let Some(id) = v.strip_prefix("rows:") {
            return match place.table {
                Some(own) if own == id && is_config_id(id) => {
                    Some(PayloadDecl::Rows(id.to_string()))
                }
                Some(own) => bad(
                    rep,
                    format!(
                        "the hand-off payload '{}' of step '{step}' is not the table the step writes ('{own}')",
                        shown(v)
                    ),
                    format!("write `payload: rows:{own}`, or `payload: output`"),
                ),
                None => bad(
                    rep,
                    format!(
                        "the hand-off payload '{}' of step '{step}' names rows of a table, and the step writes none",
                        shown(v)
                    ),
                    "declare `table:` on the step, or write `payload: output`".to_string(),
                ),
            };
        }
        bad(
            rep,
            format!(
                "the hand-off payload '{}' of step '{step}' is not output, document:<id> or rows:<table-id>",
                shown(v)
            ),
            "write `payload: output`, `payload: document:<the step's document>` or `payload: rows:<the step's table>`".to_string(),
        )
    });
    let (to_team, to_workflow, to_step) = to_parts?;
    let payload = payload_decl?;
    let review_seat_line = review.as_ref().map(|(_, l)| *l);
    refs.hand_off_line(
        rep,
        step,
        to.map_or(line, |t| t.line),
        line,
        review_seat_line,
    );
    Some(HandOffDecl {
        to_team,
        to_workflow,
        to_step,
        payload,
        review: review.map(|(r, _)| r),
        line: line as usize,
    })
}

/// Story 3.16 (AD-42, R1, R4, R5): a hand-off's `review: { seat,
/// max_returns?, timeout? }`. Every finding on its shape and values sits at
/// the `review:` line. The declaration and the line of its `seat:` (for
/// the checks across files) when it is sound.
fn hand_off_review(rep: &mut Report, h: &Fields, step: &str) -> Option<(ReviewDecl, u32)> {
    let line = line_of_key(h, "review")?;
    let node = h.get("review")?;
    let entries = match &node.kind {
        Kind::Map(m) if !m.is_empty() => m,
        other => {
            let what = if matches!(other, Kind::Map(_)) {
                "an empty mapping"
            } else {
                node.type_name()
            };
            rep.error(
                line,
                format!(
                    "the `review` of the hand-off of step '{step}' must be key: value pairs naming its `seat`, not {what}"
                ),
                "write `review:` with `seat: <seat-id>` under it, and `max_returns:` (0 to 5) and `timeout:` (such as 10m) when wanted",
            );
            return None;
        }
    };
    let r = Fields {
        entries,
        line,
        what: "review",
    };
    r.allow(rep, &["seat", "max_returns", "timeout"]);
    let value_of = |n: &Node| -> String {
        match &n.kind {
            Kind::Str(s) => format!("'{}'", shown(s)),
            _ => n
                .raw
                .as_ref()
                .map_or_else(|| n.type_name().to_string(), |raw| shown(raw)),
        }
    };
    let seat_line = line_of_key(&r, "seat").unwrap_or(line);
    let seat = match r.get("seat") {
        Some(Node {
            kind: Kind::Str(s), ..
        }) if !s.trim().is_empty() => Some(s.clone()),
        None
        | Some(Node {
            kind: Kind::Null, ..
        }) => {
            rep.error(
                line,
                format!("the `review` of the hand-off of step '{step}' names no `seat`"),
                "add `seat: <seat-id>` under `review:`, the seat that reviews the payload before it is delivered",
            );
            None
        }
        Some(n) => {
            rep.error(
                line,
                format!(
                    "the `seat` of the review of the hand-off of step '{step}' is {}, not a seat id",
                    value_of(n)
                ),
                "set `seat:` under `review:` to the id of a seat (its file name in seats/ without .md)",
            );
            None
        }
    };
    let max_returns = match r.get("max_returns") {
        None
        | Some(Node {
            kind: Kind::Null, ..
        }) => Some(REVIEW_MAX_RETURNS_DEFAULT),
        Some(Node {
            kind: Kind::Int(i), ..
        }) if (0..=REVIEW_MAX_RETURNS_MAX).contains(i) => Some(*i as u32),
        Some(n) => {
            rep.error(
                line,
                format!(
                    "the `max_returns` of the review of the hand-off of step '{step}' is {}; it must be a whole number from 0 to {REVIEW_MAX_RETURNS_MAX}",
                    value_of(n)
                ),
                format!(
                    "set `max_returns:` under `review:` to a whole number from 0 to {REVIEW_MAX_RETURNS_MAX}, or remove it for {REVIEW_MAX_RETURNS_DEFAULT}"
                ),
            );
            None
        }
    };
    let min = std::time::Duration::from_secs(1);
    let timeout = match r.get("timeout") {
        None
        | Some(Node {
            kind: Kind::Null, ..
        }) => Some(None),
        Some(n) => {
            let parsed = match &n.kind {
                Kind::Str(s) => crate::fields::parse_duration(s),
                _ => None,
            };
            match parsed {
                Some(d) if (min..=REVIEW_TIMEOUT_MAX).contains(&d) => Some(Some(d)),
                _ => {
                    rep.error(
                        line,
                        format!(
                            "the `timeout` of the review of the hand-off of step '{step}' is {}; it must be a duration from {} to {}",
                            value_of(n),
                            crate::fields::duration_words(min),
                            crate::fields::duration_words(REVIEW_TIMEOUT_MAX)
                        ),
                        format!(
                            "set `timeout:` under `review:` to a duration from {} to {}, such as 30s, 10m or 24h, or remove it for no timeout",
                            crate::fields::duration_words(min),
                            crate::fields::duration_words(REVIEW_TIMEOUT_MAX)
                        ),
                    );
                    None
                }
            }
        }
    };
    Some((
        ReviewDecl {
            seat: seat?,
            max_returns: max_returns?,
            timeout: timeout?,
            line: line as usize,
        },
        seat_line,
    ))
}

/// What the checks across a workflow's steps need of one step (story 3.3).
struct StepHandOff {
    id: Option<String>,
    /// `loop_back.to`, with its line.
    loop_back_to: Option<Text>,
    /// The line of `gate:`, when the step is a gate.
    gate_line: Option<u32>,
}

/// The line of `key` in the mapping `f`, if it is there.
fn line_of_key(f: &Fields, key: &str) -> Option<u32> {
    f.entries
        .iter()
        .find(|(k, _)| k.name == key)
        .map(|(k, _)| k.line)
}

/// `loop_back: { to, reasons, max }` (AD-36): `to` is required, `reasons`
/// defaults to `reasons`, `max` is 0 to 5 (default 2). The parsed hand-off
/// and its target with its line.
fn step_loop_back(rep: &mut Report, s: &Fields) -> (Option<LoopBack>, Option<Text>) {
    let Some(node) = s.get("loop_back").filter(|n| n.kind != Kind::Null) else {
        return (None, None);
    };
    let Some(l) = fields(rep, node, "loop_back") else {
        return (None, None);
    };
    l.allow(rep, &["to", "reasons", "max"]);
    let to = l.req_id(rep, "to");
    let reasons = match l.text(rep, "reasons") {
        Some(t) if t.value.trim().is_empty() => {
            rep.error(
                t.line,
                "'reasons' in loop_back is empty",
                "set `reasons:` to the field of the step's JSON output that lists the reasons, such as `reasons`",
            );
            None
        }
        Some(t) => Some(t.value),
        None => Some("reasons".to_string()),
    };
    let max = if l.get("max").is_some_and(|n| n.kind != Kind::Null) {
        l.int(rep, "max", 0, 5).map(|v| v as u32)
    } else {
        Some(2)
    };
    let parsed = match (&to, reasons, max) {
        (Some(to), Some(reasons), Some(max)) => Some(LoopBack {
            to: to.value.clone(),
            reasons,
            max,
        }),
        _ => None,
    };
    (parsed, to)
}

/// `gate: review` (AD-36): `review` is the one kind.
fn step_gate(rep: &mut Report, s: &Fields) -> Option<Gate> {
    let t = s.text(rep, "gate")?;
    if t.value == "review" {
        return Some(Gate::Review);
    }
    rep.error(
        t.line,
        format!(
            "'{}' is not a kind of gate; the one kind of gate is 'review'",
            t.value
        ),
        "write `gate: review` for a step a person reviews in the Inbox, or remove `gate:`",
    );
    None
}

/// `max_returns` (story 3.4, AD-36): only beside `gate:`, a whole number
/// 0 to 5; [`DEFAULT_MAX_RETURNS`] when absent.
fn step_max_returns(rep: &mut Report, s: &Fields, gated: bool) -> u32 {
    let Some(line) = s
        .get("max_returns")
        .filter(|n| n.kind != Kind::Null)
        .and_then(|_| line_of_key(s, "max_returns"))
    else {
        return DEFAULT_MAX_RETURNS;
    };
    if !gated {
        rep.error(
            line,
            "a step without `gate: review` declares `max_returns`; max_returns counts the returns of a human gate, so it is written only beside `gate:`",
            "remove `max_returns:` from this step, or add `gate: review` to make it a human gate",
        );
        return DEFAULT_MAX_RETURNS;
    }
    s.int(rep, "max_returns", 0, 5)
        .map_or(DEFAULT_MAX_RETURNS, |v| v as u32)
}

/// `limits: { iterations, tool_calls, wall_clock }` (AD-11, RULE-11), each
/// in its range, the defaults where a key is absent.
fn step_limits(rep: &mut Report, s: &Fields) -> StepLimits {
    let defaults = StepLimits::default();
    let Some(node) = s.get("limits").filter(|n| n.kind != Kind::Null) else {
        return defaults;
    };
    let Some(l) = fields(rep, node, "limits") else {
        return defaults;
    };
    l.allow(
        rep,
        &["iterations", "tool_calls", "wall_clock", "max_records"],
    );
    StepLimits {
        iterations: l
            .int(rep, "iterations", 1, 50)
            .map_or(defaults.iterations, |v| v as u32),
        tool_calls: l
            .int(rep, "tool_calls", 0, 200)
            .map_or(defaults.tool_calls, |v| v as u32),
        wall_clock: l
            .duration(
                rep,
                "wall_clock",
                std::time::Duration::from_secs(10),
                std::time::Duration::from_secs(2 * 3600),
            )
            .unwrap_or(defaults.wall_clock),
        max_records: l.int(rep, "max_records", 1, 10_000).map(|v| v as u32),
    }
}

/// The checks across steps (story 3.3): a loop-back goes to an earlier
/// step of the same workflow, and a gate is not the first step.
fn hand_off_checks(rep: &mut Report, steps: &[StepHandOff]) {
    for (i, step) in steps.iter().enumerate() {
        let name = step.id.as_deref().unwrap_or("?");
        if let (0, Some(line)) = (i, step.gate_line) {
            rep.error(
                line,
                format!(
                    "step '{name}' is a gate and the first step of the workflow; a gate reviews the output of the step before it, so it cannot come first"
                ),
                "move the gate after the step whose output it reviews, or remove `gate:`",
            );
        }
        let Some(to) = &step.loop_back_to else {
            continue;
        };
        match steps.iter().position(|s| s.id.as_deref() == Some(to.value.as_str())) {
            None => rep.error(
                to.line,
                format!(
                    "the loop_back of step '{name}' goes to '{}', which is not a step of this workflow",
                    to.value
                ),
                format!(
                    "set `to:` to the id of an earlier step of this workflow: {}",
                    earlier_ids(steps, i)
                ),
            ),
            Some(target) if target >= i => rep.error(
                to.line,
                format!(
                    "the loop_back of step '{name}' goes to '{}', which is not an earlier step; a loop-back returns to an earlier step of the same workflow",
                    to.value
                ),
                format!(
                    "set `to:` to the id of an earlier step: {}",
                    earlier_ids(steps, i)
                ),
            ),
            Some(_) => {}
        }
    }
}

/// Story 3.21 (AD-29, AD-36, AD-40): a document step's version is its final
/// message as written, so the step takes no `output_schema` (a JSON reply
/// is no Markdown note) and no `loop_back` (whose reply is its reasons);
/// a gate makes no model call, so it writes no document; and a fan-out
/// step versions none (one version per succeeded attempt). Each is an error at the `document:` line, with its fix.
fn document_checks(rep: &mut Report, s: &Fields, document: &Text, gate: bool, fan_out: bool) {
    let id = &document.value;
    let clash = |key: &str, why: &str| -> (String, String) {
        (
            format!(
                "a step with `document: {id}` declares `{key}`; {why}, so a document step takes no `{key}:`"
            ),
            format!(
                "remove `{key}:` from the step, or remove `document:` and version the document from a step of its own"
            ),
        )
    };
    let mut found = Vec::new();
    if gate {
        found.push((
            format!(
                "a step with `gate: review` declares `document: {id}`; a gate makes no model call, so it writes no document"
            ),
            "remove `document:` from the gate step, and declare it on the step whose output the gate reviews".to_string(),
        ));
    } else {
        if !s.absent("output_schema") {
            found.push(clash(
                "output_schema",
                "the document's version is the step's final message as written, in Markdown, not a JSON object a schema checks",
            ));
        }
        if !s.absent("loop_back") {
            found.push(clash(
                "loop_back",
                "a loop-back step's final message is its reasons, not the document's text",
            ));
        }
    }
    if fan_out {
        found.push((
            format!(
                "a fan-out step (`seats:` or `over_folder:`) declares `document: {id}`; a fan-out step versions no document (one version per succeeded attempt, and its branches are many)"
            ),
            "remove `document:` from the fan-out step, and version the document from a step with one `seat:`".to_string(),
        ));
    }
    for (message, fix) in found {
        rep.error(document.line, message, fix);
    }
}

/// The ids of the steps before step `i`, for a fix.
fn earlier_ids(steps: &[StepHandOff], i: usize) -> String {
    let ids: Vec<&str> = steps[..i].iter().filter_map(|s| s.id.as_deref()).collect();
    if ids.is_empty() {
        "this step has none, so it cannot loop back; remove `loop_back:`".into()
    } else {
        ids.join(", ")
    }
}

/// `workflows/<id>.yaml`.
pub(crate) fn workflow(
    rep: &mut Report,
    refs: &mut Refs,
    stem: &str,
    root: &Node,
) -> Option<Workflow> {
    let f = fields(rep, root, "workflow")?;
    f.allow(rep, WORKFLOW_KEYS);
    id_is_stem(rep, &f, stem, "yaml");
    let name = f.req_text(rep, "name", "Workflow name");
    let team = f.req_id(rep, "team");
    if let Some(t) = &team {
        refs.push(rep, t.line, RefKind::Team, &t.value);
    }
    let triggers: Vec<Trigger> = f
        .list(rep, "triggers")
        .into_iter()
        .filter_map(|n| trigger(rep, refs, n))
        .collect();
    let caps = f.get("caps").and_then(|n| {
        let c = fields(rep, n, "caps")?;
        c.allow(
            rep,
            &[
                "per_run",
                "scheduled_per_run",
                "per_week",
                "per_month",
                "max_calls_per_run",
                "max_steps_per_run",
            ],
        );
        Some(Caps {
            per_run: c.micros(rep, "per_run"),
            scheduled_per_run: c.micros(rep, "scheduled_per_run"),
            per_week: c.micros(rep, "per_week"),
            per_month: c.micros(rep, "per_month"),
            max_calls_per_run: run_count(
                rep,
                &c,
                "max_calls_per_run",
                am_domain::run_caps::MAX_CALLS_PER_RUN_RANGE,
                am_domain::run_caps::DEFAULT_MAX_CALLS_PER_RUN,
            ),
            max_steps_per_run: run_count(
                rep,
                &c,
                "max_steps_per_run",
                am_domain::run_caps::MAX_STEPS_PER_RUN_RANGE,
                am_domain::run_caps::DEFAULT_MAX_STEPS_PER_RUN,
            ),
        })
    });
    let items = f.list(rep, "steps");
    if items.is_empty()
        && f.get("steps")
            .is_none_or(|n| matches!(n.kind, Kind::Null | Kind::Seq(_)))
    {
        rep.error(
            f.line,
            "workflow has no steps",
            "add `steps:` with at least one `- id: …` step naming a seat and an instruction",
        );
    }
    let mut steps = Vec::new();
    let mut step_ids = Vec::new();
    // Story 3.3: each step's place, its loop-back target and its gate, for
    // the checks across steps below.
    let mut hand_offs: Vec<StepHandOff> = Vec::new();
    // Story 3.14: each step's place in the run graph.
    let mut fan_out_places: Vec<FanOutPlace> = Vec::new();
    for item in items {
        let Some(s) = fields(rep, item, "step") else {
            continue;
        };
        let mut allowed = vec![
            "id",
            "seat",
            "instruction",
            "description",
            "output_schema",
            "max_tokens",
            "table",
            "document",
        ];
        allowed.extend_from_slice(STEP_LOOP_KEYS);
        allowed.extend_from_slice(RUN_GRAPH_KEYS);
        allowed.extend_from_slice(FAN_OUT_KEYS);
        allowed.push(HAND_OFF_KEY);
        allowed.push("inputs");
        s.allow_except(rep, &allowed, &["review"]);
        // Story 3.16 (D12, AD-41): a review belongs to the hand-off it
        // gates, never to the step.
        if let Some(line) = line_of_key(&s, "review") {
            rep.error(
                line,
                format!(
                    "step '{}' declares `review:` beside its other keys; a review gates a hand-off and is written inside it",
                    s.get("id")
                        .and_then(|n| match &n.kind {
                            Kind::Str(v) => Some(shown(v)),
                            _ => None,
                        })
                        .unwrap_or_else(|| "?".to_string())
                ),
                "put `review:` inside the step's `handoff:`, under `to:` and `payload:`",
            );
        }
        // The run-graph keys the step declares (a key with no value counts:
        // it is written down), names only.
        let mut run_graph: Vec<String> = RUN_GRAPH_KEYS
            .iter()
            .filter(|key| s.get(key).is_some())
            .map(|key| key.to_string())
            .collect();
        run_graph.sort();
        let id = s.req_id(rep, "id");
        // A fan-out step names its seats (or its folder routes) instead.
        let fan_out = !s.absent("seats") || !s.absent("over_folder");
        let step_name = id.as_ref().map_or("?", |t| t.value.as_str()).to_string();
        // Story 3.14 (AD-40, D13): a fan-out step runs on its seats, has no
        // seat of its own, and neither loops back, gates nor versions a
        // document (that is `document_checks`'s, below).
        if fan_out {
            for (key, why) in [
                (
                    "seat",
                    "it runs on the seats `seats:` names, one branch each",
                ),
                (
                    "loop_back",
                    "each branch is one attempt, counted on its own",
                ),
                ("gate", "a gate makes no model call and reviews one output"),
                ("max_returns", "it is no gate, so nothing returns to it"),
            ] {
                if let Some(line) = line_of_key(&s, key).filter(|_| !s.absent(key)) {
                    // At the `seats:` line, which says what the step is.
                    rep.error(
                        line_of_key(&s, "seats").unwrap_or(line),
                        format!(
                            "fan-out step '{step_name}' declares `{key}`; a fan-out step takes no `{key}:`, as {why}"
                        ),
                        format!(
                            "remove `{key}:` from the fan-out step, or give it one `seat:` instead of `seats:`"
                        ),
                    );
                }
            }
        }
        let seat = if fan_out { None } else { s.req_id(rep, "seat") };
        if let Some(seat) = &seat {
            refs.push(rep, seat.line, RefKind::Seat, &seat.value);
        }
        let instruction = s.req_text(rep, "instruction", "What this step does");
        let output_schema = s.id(rep, "output_schema");
        if let Some(o) = &output_schema {
            refs.push(rep, o.line, RefKind::Schema, &o.value);
        }
        let max_tokens = s.int(rep, "max_tokens", 1, 10_000_000).map(|v| v as u32);
        // Story 3.6 (AD-21): the one table the step writes, checked to
        // exist here and, once every file is read, against its seat's team
        // and Tables capability (or, on a fan-out step, warned about).
        let table = s.id(rep, "table");
        if let Some(t) = &table {
            refs.push(rep, t.line, RefKind::Table, &t.value);
        }
        // Story 3.21 (AD-29, owner Q3): the one document the step versions,
        // a kebab-case id; checked below against the step's other keys and,
        // once every file is read, for one team per document.
        let document = s.id(rep, "document");
        let fan_out_seats = fan_out_seats(rep, refs, &s, &step_name);
        // Story 3.14 (AD-40): `max_parallel`, 1 to 8 (4 when absent), only on
        // a fan-out step.
        let max_parallel = if fan_out {
            s.int(rep, "max_parallel", 1, 8)
                .map_or(DEFAULT_MAX_PARALLEL, |v| v as u32)
        } else {
            if let Some(line) = line_of_key(&s, "max_parallel") {
                rep.error(
                    line,
                    format!(
                        "step '{step_name}' declares `max_parallel` and runs on one seat; `max_parallel` bounds the branches of a fan-out step (`seats:`)"
                    ),
                    "remove `max_parallel:`, or make the step a fan-out step with `seats:`",
                );
            }
            DEFAULT_MAX_PARALLEL
        };
        let (join, join_place) = step_join(rep, &s, fan_out, &step_name);
        fan_out_places.push(FanOutPlace {
            id: id.as_ref().map(|t| t.value.clone()),
            line: s.line,
            fan_out,
            seats: (!s.absent("seats")).then_some(fan_out_seats.len()),
            join: join_place,
        });
        let (loop_back, to) = step_loop_back(rep, &s);
        let gate = step_gate(rep, &s);
        let max_returns = step_max_returns(rep, &s, gate.is_some() || !s.absent("gate"));
        let limits = step_limits(rep, &s);
        if gate.is_some() {
            // A gate makes no model call (AD-36): it neither loops back nor
            // has caps, and writes no table.
            for key in ["loop_back", "limits", "table"] {
                if let Some(line) = line_of_key(&s, key) {
                    rep.error(
                        line,
                        format!(
                            "a step with `gate: review` declares `{key}`; a gate makes no model call, so it neither loops back, has limits nor writes a table"
                        ),
                        format!(
                            "remove `{key}:` from the gate step, or remove `gate:` to make it a step a seat's model runs"
                        ),
                    );
                }
            }
        }
        if let Some(d) = &document {
            document_checks(rep, &s, d, gate.is_some() || !s.absent("gate"), fan_out);
        }
        // Story 4.32 (AD-39): the Sources whose records the step reads,
        // checked against the Sources once every file is read.
        let sources = step_sources(
            rep,
            refs,
            &s,
            &step_name,
            gate.is_some() || !s.absent("gate"),
            fan_out,
            seat.as_ref().map(|t| t.value.as_str()),
        );
        // Story 3.15 (AD-41): the hand-off's own shape, here; its target,
        // its receiving teams' `accepts` and the cycle check once every
        // file is read.
        let handoff = step_hand_off(
            rep,
            refs,
            &s,
            &step_name,
            HandOffPlace {
                fan_out,
                gate: gate.is_some() || !s.absent("gate"),
                loop_back: !s.absent("loop_back"),
                document: document.as_ref().map(|d| d.value.as_str()),
                table: table.as_ref().map(|t| t.value.as_str()),
            },
        );
        hand_offs.push(StepHandOff {
            id: id.as_ref().map(|t| t.value.clone()),
            loop_back_to: to,
            gate_line: gate.and_then(|_| line_of_key(&s, "gate")),
        });
        if let (Some(id), None) = (&id, gate) {
            refs.step_write(
                rep,
                StepWrites {
                    step: id.value.clone(),
                    table: table.clone(),
                    document: document.clone(),
                    seat: if fan_out {
                        None
                    } else {
                        seat.as_ref().map(|t| t.value.clone())
                    },
                    seats: fan_out_seats.clone(),
                    fan_out,
                },
            );
        }
        if let Some(id) = &id {
            step_ids.push(id.clone());
        }
        if let (Some(id), true, Some(instruction)) = (id, seat.is_some() || fan_out, instruction) {
            steps.push(Step {
                id: id.value,
                seat: value(seat),
                instruction: instruction.value,
                description: value(s.text(rep, "description")),
                output_schema: value(output_schema),
                max_tokens,
                run_graph,
                loop_back,
                gate,
                max_returns,
                limits,
                table: value(table),
                document: value(document),
                fan_out,
                seats: fan_out_seats,
                join,
                max_parallel,
                handoff,
                sources,
            });
        }
    }
    unique(rep, "step", &step_ids);
    hand_off_checks(rep, &hand_offs);
    fan_out_checks(rep, &fan_out_places);
    Some(Workflow {
        id: stem.to_string(),
        name: name?.value,
        team: team?.value,
        description: value(f.text(rep, "description")),
        triggers,
        caps,
        steps,
    })
}

/// Story 4.32 (AD-39): a step's `inputs:`, each `source:<id>`. A gate or a
/// fan-out step reads no Source (an error at the `inputs:` line); an entry
/// of another form is an error at its line. The rest are recorded for the
/// check across files (`crate::step_sources`).
fn step_sources(
    rep: &mut Report,
    refs: &mut Refs,
    s: &Fields,
    step: &str,
    gate: bool,
    fan_out: bool,
    seat: Option<&str>,
) -> Vec<String> {
    let Some(line) = line_of_key(s, "inputs") else {
        return Vec::new();
    };
    let entries = s.texts(rep, "inputs");
    for (place, why) in [
        (
            gate,
            "a gate step makes no model call, so it reads no Source's records",
        ),
        (
            fan_out,
            "a fan-out step's branches would each read the records; v1 reads them on one seat",
        ),
    ] {
        if place {
            rep.error(
                line,
                format!("step '{step}' declares `inputs:`; {why}"),
                "remove `inputs:`, or read the Source in a step with one `seat:` and no `gate:`",
            );
            return Vec::new();
        }
    }
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        let Some(id) = e
            .value
            .strip_prefix("source:")
            .filter(|id| crate::checks::is_kebab(id))
        else {
            rep.error(
                e.line,
                format!(
                    "step '{step}' lists the input '{}'; an input is written `source:<id>`, naming a Source in sources/",
                    shown(&e.value)
                ),
                "write the input as `source:<source-id>`",
            );
            continue;
        };
        if out.iter().any(|o| o == id) {
            rep.error(
                e.line,
                format!("step '{step}' lists the Source '{id}' twice in `inputs:`"),
                "list each Source once",
            );
            continue;
        }
        out.push(id.to_string());
        if let Some(seat) = seat {
            refs.step_source(rep, e.line, step, seat, id);
        }
    }
    out
}

fn trigger(rep: &mut Report, refs: &mut Refs, node: &Node) -> Option<Trigger> {
    let t = fields(rep, node, "trigger")?;
    t.allow(rep, &["schedule", "event"]);
    match (t.get("schedule"), t.get("event")) {
        (Some(s), None) => {
            let s = fields(rep, s, "schedule")?;
            s.allow(rep, &["cron", "timezone", "catch_up"]);
            let cron = s.req_text(rep, "cron", "\"0 9 * * 1-5\"").filter(|c| {
                match cron::check(&c.value) {
                    Ok(()) => true,
                    Err(why) => {
                        rep.error(
                            c.line,
                            format!("invalid cron \"{}\": {why}", c.value),
                            cron::CRON_FIX,
                        );
                        false
                    }
                }
            });
            let tz = s.text(rep, "timezone").filter(|z| timezone(rep, z));
            let catch_up = value(s.choice(rep, "catch_up", &["once", "skip", "all"]))
                .unwrap_or_else(|| "once".into());
            Some(Trigger::Schedule {
                cron: cron?.value,
                timezone: value(tz),
                catch_up,
            })
        }
        (None, Some(e)) => {
            let e = fields(rep, e, "event")?;
            e.allow(rep, &["on", "only_if"]);
            let on = e.req_text(rep, "on", "workflow_completed:<workflow-id>")?;
            let only_if = value(e.choice(rep, "only_if", &["succeeded", "any"]))
                .unwrap_or_else(|| "succeeded".into());
            let ok = match on.value.split_once(':') {
                Some(("workflow_completed", wf)) if checks::is_kebab(wf) => {
                    refs.push(rep, on.line, RefKind::Workflow, wf);
                    true
                }
                Some(("step_completed", target)) => match target.split_once('/') {
                    Some((wf, step)) if checks::is_kebab(wf) && checks::is_kebab(step) => {
                        refs.push(rep, on.line, RefKind::Step(wf.to_string()), step);
                        true
                    }
                    _ => false,
                },
                Some(("document_updated", doc)) => checks::is_kebab(doc),
                _ => false,
            };
            if !ok {
                rep.error(
                    on.line,
                    format!("event '{}' is not a known event", on.value),
                    "use document_updated:<document-id>, step_completed:<workflow-id>/<step-id> or workflow_completed:<workflow-id>",
                );
                return None;
            }
            refs.event_line(rep, &on.value, on.line);
            Some(Trigger::Event {
                on: on.value,
                only_if,
            })
        }
        _ => {
            rep.error(
                t.line,
                "a trigger is either `schedule:` or `event:`",
                "write `- schedule: { cron: \"0 9 * * 1-5\" }` or `- event: { on: workflow_completed:<id> }`",
            );
            None
        }
    }
}

fn is_column_id(id: &str) -> bool {
    id.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `tables/<id>.yaml`.
pub(crate) fn table(rep: &mut Report, refs: &mut Refs, stem: &str, root: &Node) -> Option<Table> {
    let f = fields(rep, root, "table")?;
    f.allow(rep, TABLE_KEYS);
    id_is_stem(rep, &f, stem, "yaml");
    let name = f.req_text(rep, "name", "Table name");
    let team = f.req_id(rep, "team");
    if let Some(t) = &team {
        refs.push(rep, t.line, RefKind::Team, &t.value);
    }
    let mut columns = Vec::new();
    let mut column_ids = Vec::new();
    let items = f.list(rep, "columns");
    if items.is_empty()
        && f.get("columns")
            .is_none_or(|n| matches!(n.kind, Kind::Null | Kind::Seq(_)))
    {
        rep.error(
            f.line,
            "table has no columns",
            "add `columns:` with at least one `- id: …` and `type: …`",
        );
    }
    for item in items {
        let Some(c) = fields(rep, item, "column") else {
            continue;
        };
        c.allow(
            rep,
            &[
                "id",
                "type",
                "required",
                "description",
                "values",
                "transitions",
            ],
        );
        let id = c.req_text(rep, "id", "column_name").filter(|t| {
            let ok = is_column_id(&t.value);
            if !ok {
                rep.error(
                    t.line,
                    format!("column id '{}' must be snake_case", t.value),
                    "use lowercase letters, digits and underscores, starting with a letter",
                );
            }
            ok
        });
        let column_type = c.choice(rep, "type", COLUMN_TYPES);
        if c.absent("type") {
            rep.error(
                c.line,
                "column is missing 'type'",
                format!("add `type:` with one of: {}", COLUMN_TYPES.join(", ")),
            );
        }
        let values = c.texts(rep, "values");
        let is_status = column_type.as_ref().is_some_and(|t| t.value == "status");
        if is_status && values.is_empty() {
            rep.error(
                c.line,
                "a status column needs 'values'",
                "add `values:` listing each status",
            );
        }
        if !is_status && !values.is_empty() {
            rep.error(
                values[0].line,
                "only a status column takes 'values'",
                "set `type: status` or remove `values:`",
            );
        }
        unique(rep, "value", &values);
        let mut transitions = Vec::new();
        for t in c.list(rep, "transitions") {
            let Some(tf) = fields(rep, t, "transition") else {
                continue;
            };
            tf.allow(rep, &["from", "to"]);
            let from = tf.req_text(rep, "from", "a-status");
            let to = tf.req_text(rep, "to", "a-status");
            for end in [&from, &to].into_iter().flatten() {
                if !values.iter().any(|v| v.value == end.value) {
                    let known: Vec<&str> = values.iter().map(|v| v.value.as_str()).collect();
                    rep.error(
                        end.line,
                        format!("'{}' is not one of this column's values", end.value),
                        format!("use one of: {}", known.join(", ")),
                    );
                }
            }
            if let (Some(from), Some(to)) = (from, to) {
                transitions.push(Transition {
                    from: from.value,
                    to: to.value,
                });
            }
        }
        if let Some(id) = &id {
            column_ids.push(id.clone());
        }
        if let (Some(id), Some(column_type)) = (id, column_type) {
            columns.push(Column {
                id: id.value,
                column_type: column_type.value,
                required: c.bool(rep, "required").unwrap_or(false),
                description: value(c.text(rep, "description")),
                values: values.into_iter().map(|v| v.value).collect(),
                transitions,
            });
        }
    }
    unique(rep, "column", &column_ids);
    let known: Vec<&str> = column_ids.iter().map(|c| c.value.as_str()).collect();
    let column_ref = |rep: &mut Report, t: &Text| {
        if !known.contains(&t.value.as_str()) {
            rep.error(
                t.line,
                format!("unknown column '{}'", t.value),
                format!("use one of this table's columns: {}", known.join(", ")),
            );
        }
    };
    let key = f.text(rep, "key");
    if let Some(k) = &key {
        column_ref(rep, k);
    }
    let mut views = Vec::new();
    let mut view_ids = Vec::new();
    for item in f.list(rep, "views") {
        let Some(v) = fields(rep, item, "view") else {
            continue;
        };
        v.allow(rep, &["id", "name", "columns"]);
        let id = v.req_id(rep, "id");
        let name = v.req_text(rep, "name", "View name");
        let cols = v.texts(rep, "columns");
        for c in &cols {
            column_ref(rep, c);
        }
        unique(rep, "view column", &cols);
        if let Some(id) = &id {
            view_ids.push(id.clone());
        }
        if let (Some(id), Some(name)) = (id, name) {
            views.push(View {
                id: id.value,
                name: name.value,
                columns: cols.into_iter().map(|c| c.value).collect(),
            });
        }
    }
    unique(rep, "view", &view_ids);
    let grants = f.ids(rep, "grants");
    unique(rep, "grant", &grants);
    for g in &grants {
        if team.as_ref().is_some_and(|t| t.value == g.value) {
            rep.error(
                g.line,
                format!(
                    "team '{}' owns this table; a grant is for another team",
                    g.value
                ),
                "remove this grant",
            );
        } else {
            refs.push(rep, g.line, RefKind::Team, &g.value);
        }
    }
    Some(Table {
        id: stem.to_string(),
        name: name?.value,
        team: team?.value,
        description: value(f.text(rep, "description")),
        key: value(key),
        columns,
        views,
        grants: grants.into_iter().map(|g| g.value).collect(),
    })
}

/// `dashboards/<id>.yaml`.
pub(crate) fn dashboard(
    rep: &mut Report,
    refs: &mut Refs,
    stem: &str,
    root: &Node,
) -> Option<Dashboard> {
    let f = fields(rep, root, "dashboard")?;
    f.allow(rep, DASHBOARD_KEYS);
    id_is_stem(rep, &f, stem, "yaml");
    let name = f.req_text(rep, "name", "Dashboard name");
    let team = f.id(rep, "team");
    if let Some(t) = &team {
        refs.push(rep, t.line, RefKind::Team, &t.value);
    }
    let mut cards = Vec::new();
    let mut card_ids = Vec::new();
    for item in f.list(rep, "cards") {
        let Some(c) = fields(rep, item, "card") else {
            continue;
        };
        c.allow(rep, &["id", "title", "query", "layout"]);
        let id = c.req_id(rep, "id");
        let title = c.req_text(rep, "title", "Card title");
        let query = c
            .req_text(rep, "query", "SELECT … FROM v_<table>")
            .filter(|q| {
                let first = q
                    .value
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let ok = first == "SELECT" || first == "WITH";
                if !ok {
                    rep.error(
                        q.line,
                        "a card query must be one read-only SELECT",
                        "start the query with SELECT (or WITH … SELECT) over the v_* views",
                    );
                }
                ok
            });
        let layout = c.get("layout").and_then(|n| {
            let l = fields(rep, n, "layout")?;
            l.allow(rep, &["x", "y", "w", "h"]);
            Some(Layout {
                x: l.int(rep, "x", 0, 1000).unwrap_or(0) as u32,
                y: l.int(rep, "y", 0, 1000).unwrap_or(0) as u32,
                w: l.int(rep, "w", 1, 1000).unwrap_or(1) as u32,
                h: l.int(rep, "h", 1, 1000).unwrap_or(1) as u32,
            })
        });
        if let Some(id) = &id {
            card_ids.push(id.clone());
        }
        if let (Some(id), Some(title), Some(query)) = (id, title, query) {
            cards.push(Card {
                id: id.value,
                title: title.value,
                query: query.value,
                layout,
            });
        }
    }
    unique(rep, "card", &card_ids);
    Some(Dashboard {
        id: stem.to_string(),
        name: name?.value,
        team: value(team),
        description: value(f.text(rep, "description")),
        cards,
    })
}

const SOURCE_TYPES: &[&str] = &[
    "web-search",
    "http-reader",
    "crawler",
    "api",
    "feed",
    "local-repository",
    "knowledge",
    "database",
    "mcp",
    "action",
];
/// Source types that read websites: they carry `terms_checked`.
const WEBSITE_TYPES: &[&str] = &["http-reader", "crawler", "feed"];
/// Source types that may render pages built by scripts (AD-39).
const RENDER_TYPES: &[&str] = &["http-reader", "crawler"];

/// An http or https URL in a Source's scope; its target, when it is one.
fn scope_url(rep: &mut Report, t: &Text) -> Option<UrlTarget> {
    let target = http_target(&t.value);
    if target.is_none() {
        rep.error(
            t.line,
            format!("'{}' is not an http or https URL", t.value),
            "use a web address starting with https:// (or http://)",
        );
    }
    target
}

/// Records a scope host or pattern for the owner seat's allow-list warning.
fn scope_host(
    rep: &mut Report,
    refs: &mut Refs,
    owner: Option<&Text>,
    line: u32,
    host: HostTarget,
) {
    if let Some(owner) = owner {
        refs.host(rep, line, host, &owner.value, "scope");
    }
}

/// The line of `key` in `f`, or the mapping's line.
fn key_line(f: &Fields, key: &str) -> u32 {
    f.entries
        .iter()
        .find(|(k, _)| k.name == key)
        .map_or(f.line, |(k, _)| k.line)
}

fn source_scope(
    rep: &mut Report,
    refs: &mut Refs,
    owner: Option<&Text>,
    node: &Node,
) -> SourceScope {
    let Some(s) = fields(rep, node, "scope") else {
        return SourceScope::default();
    };
    s.allow(
        rep,
        &[
            "seeds",
            "url",
            "include",
            "exclude",
            "allowed_hosts",
            "max_depth",
        ],
    );
    let mut seeds = Vec::new();
    for t in s.texts(rep, "seeds") {
        if let Some(target) = scope_url(rep, &t) {
            scope_host(rep, refs, owner, t.line, HostTarget::Url(target));
            seeds.push(t.value);
        }
    }
    let url = s.text(rep, "url").filter(|t| match scope_url(rep, t) {
        Some(target) => {
            scope_host(rep, refs, owner, t.line, HostTarget::Url(target));
            true
        }
        None => false,
    });
    let include = globs(rep, &s, "include", GlobCase::UrlPath);
    let exclude = globs(rep, &s, "exclude", GlobCase::UrlPath);
    let mut allowed_hosts = Vec::new();
    for h in s.texts(rep, "allowed_hosts") {
        match am_domain::HostPattern::parse(&h.value) {
            Ok(p) => {
                allowed_hosts.push(p.to_string());
                scope_host(rep, refs, owner, h.line, HostTarget::Pattern(p));
            }
            Err(e) => rep.error(
                h.line,
                format!("scope host pattern '{}' is not allowed: {e}", h.value),
                host_fix(&e),
            ),
        }
    }
    SourceScope {
        seeds,
        url: value(url),
        include,
        exclude,
        allowed_hosts,
        max_depth: s.int(rep, "max_depth", 0, 10).map(|v| v as u32),
    }
}

fn source_limits(rep: &mut Report, node: &Node) -> SourceLimits {
    let Some(l) = fields(rep, node, "limits") else {
        return SourceLimits::default();
    };
    l.allow(
        rep,
        &[
            "max_items_per_load",
            "max_bytes_per_load",
            "max_loads_per_day",
            "max_spend_per_load",
            "rate_per_host",
        ],
    );
    let rate_per_host_ms = l.get("rate_per_host").and_then(|n| {
        let seconds =
            match n.kind {
                Kind::Int(i) => i as f64,
                Kind::Float(f) => f,
                Kind::Null => return None,
                _ => {
                    rep.error(
                    n.line,
                    format!("'rate_per_host' must be a number of seconds, not {}", n.type_name()),
                    "set `rate_per_host:` to the seconds between requests to one host, at least 1",
                );
                    return None;
                }
            };
        if !(1.0..=86_400.0).contains(&seconds) {
            rep.error(
                n.line,
                format!("'rate_per_host' is {seconds} seconds; it must be from 1 to 86400 seconds"),
                "set `rate_per_host:` to the seconds between requests to one host, from 1 to 86400",
            );
            return None;
        }
        Some((seconds * 1000.0).round() as u64)
    });
    SourceLimits {
        max_items_per_load: l
            .int(rep, "max_items_per_load", 1, 10_000)
            .map(|v| v as u32),
        max_bytes_per_load: l
            .int(rep, "max_bytes_per_load", 1, 1_000_000_000)
            .map(|v| v as u64),
        max_loads_per_day: l.int(rep, "max_loads_per_day", 1, 96).map(|v| v as u32),
        max_spend_per_load: l.micros(rep, "max_spend_per_load"),
        rate_per_host_ms,
    }
}

const OUTPUT_FIX: &str = "write exactly one of `table: <table-id>` (with `key:` and `mapping:`), `records: true` or `knowledge: seat` (or team)";

fn source_output(rep: &mut Report, refs: &mut Refs, f: &Fields) -> Option<SourceOutput> {
    if f.absent("output") {
        rep.error(f.line, "source is missing 'output'", OUTPUT_FIX);
        return None;
    }
    let line = key_line(f, "output");
    let o = fields(rep, f.get("output")?, "output")?;
    o.allow(rep, &["table", "key", "mapping", "records", "knowledge"]);
    let forms = ["table", "records", "knowledge"]
        .iter()
        .filter(|k| !o.absent(k))
        .count();
    if forms != 1 {
        rep.error(
            line,
            "output must have exactly one of table, records or knowledge",
            OUTPUT_FIX,
        );
        return None;
    }
    if o.absent("table") {
        for k in ["key", "mapping"] {
            if !o.absent(k) {
                rep.error(
                    key_line(&o, k),
                    format!("'{k}' goes with a table output"),
                    format!("remove `{k}:`, or write the output as `table: <table-id>`"),
                );
            }
        }
    }
    if !o.absent("records") {
        return match o.bool(rep, "records") {
            Some(true) => Some(SourceOutput::Records),
            Some(false) => {
                rep.error(
                    key_line(&o, "records"),
                    "'records: false' gives the Source nowhere to put its items",
                    OUTPUT_FIX,
                );
                None
            }
            None => None,
        };
    }
    if !o.absent("knowledge") {
        let scope = o.choice(rep, "knowledge", &["seat", "team"])?;
        return Some(SourceOutput::Knowledge { scope: scope.value });
    }
    let table = o.id(rep, "table");
    if let Some(t) = &table {
        refs.push(rep, t.line, RefKind::Table, &t.value);
    }
    let key = o.req_text(rep, "key", "column_id");
    if let (Some(t), Some(k)) = (&table, &key) {
        refs.push(rep, k.line, RefKind::TableColumn(t.value.clone()), &k.value);
    }
    let mut mapping = BTreeMap::new();
    match o.get("mapping") {
        None => rep.error(
            o.line,
            "a table output needs 'mapping'",
            "add `mapping:` with one `<column>: <source field>` line per column",
        ),
        Some(node) => {
            if let Some(m) = fields(rep, node, "mapping") {
                for (column, field) in m.entries {
                    if let Some(t) = &table {
                        refs.push(
                            rep,
                            column.line,
                            RefKind::TableColumn(t.value.clone()),
                            &column.name,
                        );
                    }
                    match &field.kind {
                        Kind::Str(s) if !s.trim().is_empty() => {
                            mapping.insert(column.name.clone(), s.clone());
                        }
                        _ => rep.error(
                            field.line,
                            format!(
                                "mapping for column '{}' must name a source field",
                                column.name
                            ),
                            format!("write `{}: <source field>`", column.name),
                        ),
                    }
                }
            }
        }
    }
    Some(SourceOutput::Table {
        table: table?.value,
        key: key?.value,
        mapping,
    })
}

/// A Source's trigger: a schedule. Story 12.2 (owner, 2026-12-30): an event
/// is refused, since a load is no link of a chain and AD-44's limits on
/// loops could not hold for one.
fn source_trigger(rep: &mut Report, refs: &mut Refs, node: &Node) -> Option<Trigger> {
    let event = node
        .as_map()
        .and_then(|m| m.iter().find(|(k, _)| k.name == "event"));
    if let Some((key, _)) = event {
        rep.error(
            key.line,
            "a Source takes no event trigger",
            "write `schedule: { cron: \"0 9 * * 1-5\" }` under `trigger:`, or remove `trigger:`",
        );
        return None;
    }
    trigger(rep, refs, node)
}

/// `sources/<id>.yaml` (AD-39).
pub(crate) fn source(
    rep: &mut Report,
    refs: &mut Refs,
    stem: &str,
    root: &Node,
    text: &str,
) -> Option<Source> {
    let f = fields(rep, root, "source")?;
    f.allow(rep, SOURCE_KEYS);
    id_is_stem(rep, &f, stem, "yaml");
    let source_type = f.choice(rep, "type", SOURCE_TYPES);
    if f.absent("type") {
        rep.error(
            f.line,
            "source is missing 'type'",
            format!("add `type:` with one of: {}", SOURCE_TYPES.join(", ")),
        );
    }
    let kind = source_type
        .as_ref()
        .map(|t| t.value.clone())
        .unwrap_or_default();
    let owner = f.req_id(rep, "owner_seat");
    if let Some(o) = &owner {
        refs.push(rep, o.line, RefKind::Seat, &o.value);
        if kind == "crawler" {
            refs.push(rep, o.line, RefKind::CrawlOwner, &o.value);
        }
    }
    let account = f.id(rep, "account");
    if let Some(a) = &account {
        let want = match kind.as_str() {
            "crawler" | "http-reader" => Some(Some((
                AccountKind::CrawlService,
                "remove `account:` to use the built-in reader",
            ))),
            "web-search" => Some(Some((
                AccountKind::Search,
                "remove `account:` to use Local search",
            ))),
            "api" => Some(None),
            "" => Some(None),
            _ => None,
        };
        match want {
            Some(Some((want, alternative))) => refs.push(
                rep,
                a.line,
                RefKind::AccountOfKind {
                    want,
                    user: format!("a {kind} Source"),
                    alternative: Some(alternative.into()),
                },
                &a.value,
            ),
            Some(None) => refs.push(rep, a.line, RefKind::Account, &a.value),
            None => rep.error(
                a.line,
                format!("a {kind} Source takes no account"),
                "remove `account:`",
            ),
        }
    }
    let scope = f
        .get("scope")
        .filter(|n| n.kind != Kind::Null)
        .map(|n| source_scope(rep, refs, owner.as_ref(), n))
        .unwrap_or_default();
    let trigger = f
        .get("trigger")
        .filter(|n| n.kind != Kind::Null)
        .and_then(|n| source_trigger(rep, refs, n));
    let limits = f
        .get("limits")
        .filter(|n| n.kind != Kind::Null)
        .map(|n| source_limits(rep, n))
        .unwrap_or_default();
    let output = source_output(rep, refs, &f);
    let cleanup = source_cleanup(rep, &f, &kind);
    let render = f.bool(rep, "render").unwrap_or(false);
    if render && !kind.is_empty() && !RENDER_TYPES.contains(&kind.as_str()) {
        rep.error(
            key_line(&f, "render"),
            format!("render: true is only for http-reader and crawler Sources, not {kind}"),
            "remove `render: true`; only http-reader and crawler Sources render pages built by scripts",
        );
    }
    let terms_fix =
        "check that the site's terms allow automated access, then set `terms_checked: YYYY-MM-DD`";
    let terms = f.text(rep, "terms_checked");
    let terms_checked = match terms {
        Some(t) if !t.value.trim().is_empty() => {
            if t.value.parse::<jiff::civil::Date>().is_ok() {
                Some(t.value)
            } else {
                rep.error(
                    t.line,
                    format!("'{}' is not a date", t.value),
                    "write the date you checked the site's terms as YYYY-MM-DD",
                );
                None
            }
        }
        Some(t) => {
            if WEBSITE_TYPES.contains(&kind.as_str()) {
                rep.warning(t.line, "terms_checked is empty", terms_fix);
            }
            None
        }
        None => {
            if WEBSITE_TYPES.contains(&kind.as_str()) {
                rep.warning(
                    1,
                    format!("a {kind} Source has no terms_checked date"),
                    terms_fix,
                );
            }
            None
        }
    };
    Some(Source {
        id: stem.to_string(),
        name: value(f.text(rep, "name")),
        description: value(f.text(rep, "description")),
        source_type: source_type?.value,
        owner_seat: owner?.value,
        account: value(account),
        scope,
        trigger,
        limits,
        output: output?,
        cleanup,
        render,
        terms_checked,
        text: text.to_string(),
    })
}

/// Story 4.7 (AD-30, AD-39, AD-15; owner, 2026-12-14): a Local
/// Repository's `cleanup`, `archive` when absent. Story 4.18c (owner,
/// 2026-12-17): `delete` loads; setting it is the `cleanup_delete`
/// widening, held at Reload and startup and confirmed only with the Source
/// id typed, and no app write's consent covers it, so no file is deleted
/// unconfirmed.
fn source_cleanup(rep: &mut Report, f: &Fields, kind: &str) -> CleanupPolicy {
    let Some(t) = f.choice(rep, "cleanup", &["archive", "delete", "keep"]) else {
        return CleanupPolicy::Archive;
    };
    if !kind.is_empty() && kind != "local-repository" {
        rep.error(
            t.line,
            format!("cleanup is only for local-repository Sources, not {kind}"),
            "remove `cleanup:`",
        );
        return CleanupPolicy::Archive;
    }
    CleanupPolicy::parse(&t.value).unwrap_or(CleanupPolicy::Archive)
}

/// `schemas/<id>.json`: valid JSON, a JSON Schema, `schema_version`.
pub(crate) fn schema(rep: &mut Report, text: &str) -> Option<serde_json::Value> {
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            rep.error(
                u32::try_from(e.line()).unwrap_or(1),
                format!("not valid JSON: {e}"),
                "fix the JSON syntax at this line (a missing comma, quote or closing bracket)",
            );
            return None;
        }
    };
    // The same text through the YAML reader gives each key its line.
    let tree = node::parse(text, 0).ok();
    let Some(tree) = tree else {
        rep.error(
            1,
            "the file could not be read for line numbers",
            "keep the file plain JSON",
        );
        return None;
    };
    let tree = top(rep, tree)?;
    let before = rep.findings.len();
    crate::schema_check::check(rep, &tree, true);
    if rep.findings.len() > before {
        return None;
    }
    Some(value)
}

/// Text of `node[key]` when it is a plain string.
fn str_at(node: &Node, key: &str) -> Option<String> {
    node.as_map()?
        .iter()
        .find(|(k, _)| k.name == key)
        .and_then(|(_, v)| match &v.kind {
            Kind::Str(s) => Some(s.clone()),
            _ => None,
        })
}

/// The items of the list `node[key]`, or nothing.
fn items_at<'n>(node: &'n Node, key: &str) -> Vec<&'n Node> {
    let Some(entries) = node.as_map() else {
        return Vec::new();
    };
    match entries
        .iter()
        .find(|(k, _)| k.name == key)
        .map(|(_, v)| &v.kind)
    {
        Some(Kind::Seq(items)) => items.iter().collect(),
        _ => Vec::new(),
    }
}

/// The `id`s declared in the list `root[key]`, whether or not each entry
/// passed its other checks, so one local error does not turn every
/// reference to it into an "unknown" error elsewhere.
pub(crate) fn declared_ids(root: &Node, key: &str) -> Vec<String> {
    items_at(root, key)
        .into_iter()
        .filter_map(|item| str_at(item, "id"))
        .collect()
}

/// A table's declared column ids.
pub(crate) fn declared_columns(root: &Node) -> Vec<String> {
    declared_ids(root, "columns")
}

/// A workflow's declared team and step ids.
pub(crate) fn declared_workflow(root: &Node) -> (Option<String>, Vec<String>) {
    (str_at(root, "team"), declared_ids(root, "steps"))
}

/// The `<server-id>/<tool-name>` MCP tools declared in tools.yaml.
pub(crate) fn declared_mcp_tools(root: &Node) -> Vec<String> {
    let mut out = Vec::new();
    for server in items_at(root, "mcp_servers") {
        if let Some(id) = str_at(server, "id") {
            for tool in items_at(server, "tools") {
                if let Some(name) = str_at(tool, "name") {
                    out.push(format!("{id}/{name}"));
                }
            }
        }
    }
    out
}
