//! Story 4.11 part a (AD-16, AD-38, AD-15, AD-10): a department leaves a
//! project as its definition files ([`export`]) and an outside department
//! or template is shown as a diff before anything is written
//! ([`plan_import`]). Both only read: nothing here writes a file.
//!
//! [`export`] secret-scans every tracked file of the project first (the
//! writer's own scan), then takes one team's files byte for byte, with a
//! generated `department.yaml` (company.yaml's shape, that one team) and,
//! only when a seat names an MCP tool, a generated `tools.yaml`.
//!
//! [`plan_import`] lays the import's files over the project's tracked files
//! in memory (teams and MCP servers merged by id through the writer's
//! canonical emit), loads that overlay, classifies it with
//! [`crate::is_widening`] against the project's own snapshot, and lists by
//! name what it adds. Every instruction text it brings (seat bodies, goals
//! and backstories, SKILL.md and reference files, step instructions) is
//! listed in full: it was written outside this project, and the reader
//! shows it as untrusted text, never as an instruction.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use am_domain::model_keys::{names_a_model, without_names};
use am_domain::redaction::{MARKER, key_shaped_model, shown_model};
use am_domain::widening::Widening;

use crate::canon::{self, Doc, FileKind};
use crate::entities::{Trigger, Workflow};
use crate::node::{Key, Kind, Node};
use crate::snapshot::ConfigSnapshot;
use crate::writer::{added_errors, classify_project, secret_lines, sha256_hex};
use crate::{Finding, LoadOptions, Severity, linediff, load_exact, load_exact_parts, session};

/// The generated file an export holds its team in (company.yaml's shape).
pub const DEPARTMENT_FILE: &str = "department.yaml";
const COMPANY_FILE: &str = "company.yaml";
const TOOLS_FILE: &str = "tools.yaml";

// ------------------------------------------------------------------ export

/// One team's definition files, ready to be written out, and what the
/// export leaves behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedDepartment {
    pub team: String,
    /// Project-relative path to bytes, exactly as on disk (the generated
    /// `department.yaml` and `tools.yaml` aside).
    pub files: BTreeMap<String, Vec<u8>>,
    /// (seat, file) of every Knowledge reference file a seat names: they
    /// live in this Mac's runtime folder and are not included.
    pub reference_files: Vec<(String, String)>,
    /// The Account ids the exported seats and Sources name.
    pub accounts: Vec<String>,
    /// (seat, host pattern) of every exported seat's `allowed_hosts`.
    pub hosts: Vec<(String, String)>,
}

/// Why a team cannot be exported, in words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportRefusal {
    #[error("there is no project folder at {0}; nothing was exported")]
    NotFound(String),
    #[error(
        "{file} holds a secret-looking value on line {lines}, so nothing was exported: keys live in the Keychain, never in a project file. Remove it (reference an Account instead) and export again"
    )]
    Secret { file: String, lines: String },
    #[error(
        "the project has errors, so nothing was exported: run {} to see each error with its fix",
        am_domain::shell::agentic("validate", "", Path::new(.root), "")
    )]
    Invalid { root: String },
    #[error(
        "there is no team '{team}' in this project; its teams are: {teams}. Nothing was exported"
    )]
    NoTeam { team: String, teams: String },
    #[error("{0}; nothing was exported")]
    Unreadable(String),
    /// Story 4.11b: a name an import would refuse, in words naming it.
    #[error(
        "{0}; nothing was exported. Rename it with plain ASCII letters, digits, dots, hyphens and underscores, distinct once case is folded"
    )]
    Name(String),
}

/// The export's words for a name its import would refuse.
fn export_name(refusal: ImportRefusal) -> ExportRefusal {
    ExportRefusal::Name(match refusal {
        ImportRefusal::UnsafeName(n) => {
            format!("the department holds {n}, a name with a control or hidden character")
        }
        ImportRefusal::NotAscii(n) => format!(
            "the department holds {n}, a name with characters outside ASCII, which an import refuses"
        ),
        ImportRefusal::NameCollision { first, second }
        | ImportRefusal::ProjectCollision { first, second } => format!(
            "the department holds {first} and {second}, the same name once case and accents are folded, which an import refuses"
        ),
        other => other.to_string(),
    })
}

/// The definition files of `team` in the project at `root` (see the
/// module docs). Refused when any tracked file holds a secret-looking
/// value (naming the first file and its lines, never the value), when the
/// project has an error, or when there is no such team.
pub fn export(root: &Path, team: &str) -> Result<ExportedDepartment, ExportRefusal> {
    if !root.is_dir() {
        return Err(ExportRefusal::NotFound(root.display().to_string()));
    }
    let files = session::scan(root);
    for (file, bytes) in &files {
        let lines = secret_lines(file, bytes);
        if !lines.is_empty() {
            let lines: Vec<String> = lines.iter().map(u32::to_string).collect();
            return Err(ExportRefusal::Secret {
                file: file.clone(),
                lines: lines.join(", "),
            });
        }
    }
    let invalid = || ExportRefusal::Invalid {
        root: root.display().to_string(),
    };
    let snap = load_exact(root, files.clone(), LoadOptions::default())
        .map_err(|_| ExportRefusal::NotFound(root.display().to_string()))?
        .snapshot
        .ok_or_else(invalid)?;
    if !snap.company.teams.iter().any(|t| t.id == team) {
        let teams: Vec<&str> = snap.company.teams.iter().map(|t| t.id.as_str()).collect();
        return Err(ExportRefusal::NoTeam {
            team: team.to_string(),
            teams: teams.join(", "),
        });
    }
    let seats: BTreeSet<&String> = snap
        .seats
        .iter()
        .filter(|(_, s)| s.team == team)
        .map(|(id, _)| id)
        .collect();
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut skills: BTreeSet<&String> = BTreeSet::new();
    let mut servers: BTreeSet<String> = BTreeSet::new();
    let mut reference_files = Vec::new();
    let mut accounts: BTreeSet<String> = BTreeSet::new();
    let mut hosts = Vec::new();
    for id in &seats {
        let s = &snap.seats[*id];
        wanted.insert(format!("seats/{id}.md"));
        skills.extend(s.skills.iter());
        for tool in &s.tools {
            if let Some((server, _)) = tool.split_once('/') {
                servers.insert(server.to_string());
            }
        }
        for k in &s.knowledge {
            reference_files.push(((*id).clone(), k.file.clone()));
        }
        for m in s.model.iter().chain(s.fallback.iter()) {
            accounts.insert(m.account.clone());
        }
        for c in s.capabilities.values() {
            if c.provider != am_domain::capability::BUILTIN_PROVIDER {
                accounts.insert(c.provider.clone());
            }
        }
        for h in &s.allowed_hosts {
            hosts.push(((*id).clone(), h.to_string()));
        }
    }
    for skill in &skills {
        let prefix = format!("skills/{skill}/");
        wanted.extend(files.keys().filter(|f| f.starts_with(&prefix)).cloned());
    }
    for (id, w) in &snap.workflows {
        if w.team == team {
            wanted.insert(format!("workflows/{id}.yaml"));
            for step in &w.steps {
                if let Some(schema) = &step.output_schema {
                    wanted.insert(format!("schemas/{schema}.json"));
                }
            }
        }
    }
    for (id, t) in &snap.tables {
        if t.team == team {
            wanted.insert(format!("tables/{id}.yaml"));
        }
    }
    for (id, d) in &snap.dashboards {
        if d.team.as_deref() == Some(team) {
            wanted.insert(format!("dashboards/{id}.yaml"));
        }
    }
    for (id, s) in &snap.sources {
        if seats.contains(&s.owner_seat) {
            wanted.insert(format!("sources/{id}.yaml"));
            if let Some(a) = &s.account {
                accounts.insert(a.clone());
            }
        }
    }
    let mut out: BTreeMap<String, Vec<u8>> = wanted
        .into_iter()
        .filter_map(|f| files.get(&f).map(|b| (f, b.clone())))
        .collect();
    let company = files.get(COMPANY_FILE).ok_or_else(invalid)?;
    out.insert(
        DEPARTMENT_FILE.to_string(),
        picked(FileKind::Company, COMPANY_FILE, company, "teams", |id| {
            id == team
        })?,
    );
    if !servers.is_empty() {
        let tools = files.get(TOOLS_FILE).ok_or_else(invalid)?;
        out.insert(
            TOOLS_FILE.to_string(),
            picked(FileKind::Tools, TOOLS_FILE, tools, "mcp_servers", |id| {
                servers.contains(id)
            })?,
        );
    }
    // Story 4.11b: export refuses the names its import would refuse.
    check_names(&out, &BTreeMap::new(), |_| true).map_err(export_name)?;
    Ok(ExportedDepartment {
        team: team.to_string(),
        files: out,
        reference_files,
        accounts: accounts.into_iter().collect(),
        hosts,
    })
}

/// A new file of `kind` holding `schema_version` and only the items of the
/// list `key` of `bytes` whose `id` `keep` takes, emitted canonically.
fn picked(
    kind: FileKind,
    file: &str,
    bytes: &[u8],
    key: &str,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, ExportRefusal> {
    let unreadable = |why: String| ExportRefusal::Unreadable(format!("{file}: {why}"));
    let text = std::str::from_utf8(bytes).map_err(|_| unreadable("not UTF-8 text".into()))?;
    let doc = canon::parse(kind, text).map_err(unreadable)?;
    let items: Vec<Node> = list(&doc.tree, key)
        .iter()
        .filter(|n| id_of(n).is_some_and(&keep))
        .cloned()
        .collect();
    let out = Doc {
        kind,
        tree: map(vec![
            ("schema_version", int(crate::checks::SCHEMA_VERSION)),
            (key, seq(items)),
        ]),
        body: None,
    };
    canon::emit(&out)
        .map(String::into_bytes)
        .map_err(unreadable)
}

// ------------------------------------------------------------------ import

/// How an imported file compares with the project's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChange {
    New,
    Changed,
    Unchanged,
}

/// One file the import lays over the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFile {
    pub path: String,
    pub change: FileChange,
    /// Lowercase hex sha256 of the bytes the import would write.
    pub sha256: String,
    /// A changed file's unified line diff. A new file has one only when its
    /// text says a key that was typed as a model's name: the text to show in
    /// place of its bytes (story 12.66).
    pub diff: Option<String>,
}

/// One instruction text the import adds or changes, in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionText {
    pub file: String,
    /// What it is, in words (`the seat's instructions`, `step x`).
    pub what: String,
    pub text: String,
}

/// A `runtime-seed/knowledge/<dir>/<name>` file of a template: listed,
/// never laid over the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedFile {
    pub path: String,
    pub sha256: String,
}

/// Story 4.11b (AD-38): one file the apply writes, with the project's
/// bytes it was planned on (none: a new file) and the bytes it writes,
/// exactly. `Debug` names the path and the hashes, never the bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct ImportWrite {
    pub path: String,
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
}

impl fmt::Debug for ImportWrite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportWrite")
            .field("path", &self.path)
            .field("before", &self.before.as_deref().map(sha256_hex))
            .field("after", &sha256_hex(&self.after))
            .finish()
    }
}

/// What an import would change, read from the overlay; nothing written.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportPlan {
    pub files: Vec<ImportFile>,
    /// Story 4.11b: the new and changed files, in path order, as the apply
    /// writes them.
    pub writes: Vec<ImportWrite>,
    pub instructions: Vec<InstructionText>,
    pub runtime_seed: Vec<SeedFile>,
    /// (path, or `company.yaml: <key>`, and why it is not imported).
    pub not_imported: Vec<(String, String)>,
    pub widenings: Vec<Widening>,
    /// The overlay's errors the project does not have.
    pub errors: Vec<Finding>,
    pub teams: Vec<String>,
    pub tools: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub schedules: Vec<String>,
    pub hosts: Vec<String>,
    pub capabilities: Vec<String>,
    pub accounts: Vec<String>,
    pub accepts: Vec<String>,
    pub hand_offs: Vec<String>,
    pub event_triggers: Vec<String>,
    pub grants: Vec<String>,
    pub review_gates: Vec<String>,
    /// Story 4.38 (owner, PR 218 Q11): the workflows outside the import
    /// that run what it brings, sorted by workflow; the apply pauses their
    /// active schedules and event triggers too, and the fingerprint covers
    /// them. Story 12.27: and the Sources outside the import that have a
    /// schedule and whose owner seat or table it brings, each as
    /// `source:<id>`.
    pub outside_paused: Vec<OutsidePause>,
    /// Story 4.40 (owner, PR 220 Q4): the dashboards the import brings and
    /// the outside dashboards that show a table it brings, sorted by
    /// dashboard. A dashboard has no schedule or trigger, so nothing is
    /// paused for one; they are listed, and the fingerprint covers them.
    pub dashboards_shown: Vec<ShownDashboard>,
}

/// Story 4.40: a dashboard the import brings, or an outside one whose card
/// shows a table the import brings, and why, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownDashboard {
    pub dashboard: String,
    pub why: String,
}

/// Story 4.40: the table, schema, Source and dashboard ids the plan lists
/// (every such file, changed or not, as story 4.38).
#[derive(Debug, Clone, Default)]
struct Brought {
    tables: BTreeSet<String>,
    schemas: BTreeSet<String>,
    sources: BTreeSet<String>,
    dashboards: BTreeSet<String>,
}

/// Story 4.40: what the import reaches beyond story 4.38's seats and
/// hand-offs: seats (id to what it is, in words), workflows reached by
/// their own steps or team (id to why) and the dashboards listed.
#[derive(Debug, Clone, Default)]
struct Traced {
    seats: BTreeMap<String, String>,
    workflows: BTreeMap<String, String>,
    dashboards: Vec<ShownDashboard>,
}

/// Whether the card query `query` names the view of `table` (`v_<id>`,
/// a hyphen read as an underscore too), as a whole word, any case.
fn shows(query: &str, table: &str) -> bool {
    let q = query.to_ascii_lowercase();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    [
        format!("v_{table}"),
        format!("v_{}", table.replace('-', "_")),
    ]
    .iter()
    .any(|view| {
        let view = view.to_ascii_lowercase();
        q.match_indices(&view).any(|(at, _)| {
            let before = q[..at].chars().next_back().is_none_or(|c| !word(c));
            let after = q[at + view.len()..].chars().next().is_none_or(|c| !word(c));
            before && after
        })
    })
}

/// Story 4.40 (owner, PR 220 Q4): the trace from the project as it is
/// (`before`) and the overlay (`after`): every outside seat whose team owns
/// or is granted an imported table in either version, or is a team the
/// import merges with other settings; every workflow whose step writes an
/// imported table, checks its output against an imported schema or reads
/// an imported Source, or whose own team is merged; and the dashboards the
/// import brings or that show a table it brings. Refused when the overlay
/// cannot be read as a whole: then the trace cannot be computed.
fn traced(
    before: &ConfigSnapshot,
    after: Option<&ConfigSnapshot>,
    brought: &Brought,
) -> Result<Traced, String> {
    let after = after.ok_or_else(|| {
        "the project with the import laid over it cannot be read as a whole, so the workflows outside the import that read the tables, schemas, Sources and teams it brings cannot be traced".to_string()
    })?;
    // Team to the first imported table it owns or is granted.
    let mut readers: BTreeMap<&str, &str> = BTreeMap::new();
    for snap in [before, after] {
        for (id, t) in snap
            .tables
            .iter()
            .filter(|(id, _)| brought.tables.contains(*id))
        {
            for team in std::iter::once(&t.team).chain(&t.grants) {
                readers.entry(team.as_str()).or_insert(id.as_str());
            }
        }
    }
    let merged: BTreeSet<&str> = after
        .company
        .teams
        .iter()
        .filter(|t| before.company.teams.iter().any(|b| b.id == t.id && b != *t))
        .map(|t| t.id.as_str())
        .collect();
    let mut out = Traced::default();
    for (id, seat) in &before.seats {
        let team = seat.team.as_str();
        let what = if merged.contains(team) {
            format!("seat {id}, of the team {team} the import merges with other settings")
        } else if let Some(table) = readers.get(team) {
            format!("seat {id}, whose team {team} owns or is granted the imported table {table}")
        } else {
            continue;
        };
        out.seats.insert(id.clone(), what);
    }
    for (id, w) in &before.workflows {
        let by_step = w.steps.iter().find_map(|st| {
            let s = &st.id;
            if let Some(t) = st.table.as_ref().filter(|t| brought.tables.contains(*t)) {
                return Some(format!("its step {s} writes the imported table {t}"));
            }
            if let Some(h) = &st.handoff
                && let crate::entities::PayloadDecl::Rows(t) = &h.payload
                && brought.tables.contains(t)
            {
                return Some(format!(
                    "the hand-off of its step {s} carries rows of the imported table {t}"
                ));
            }
            if let Some(x) = st
                .output_schema
                .as_ref()
                .filter(|x| brought.schemas.contains(*x))
            {
                return Some(format!(
                    "its step {s} checks its output against the imported schema {x}"
                ));
            }
            st.sources
                .iter()
                .map(|x| x.strip_prefix("source:").unwrap_or(x))
                .find(|x| brought.sources.contains(*x))
                .map(|x| format!("its step {s} reads the imported Source {x}"))
        });
        let by_team = || {
            merged.contains(w.team.as_str()).then(|| {
                format!(
                    "it is a workflow of the team {} the import merges with other settings",
                    w.team
                )
            })
        };
        if let Some(why) = by_step.or_else(by_team) {
            out.workflows.insert(id.clone(), why);
        }
    }
    let mut shown: BTreeMap<String, String> = BTreeMap::new();
    for id in after
        .dashboards
        .keys()
        .filter(|d| brought.dashboards.contains(*d))
    {
        shown.insert(id.clone(), "the import brings it".into());
    }
    for (id, d) in before
        .dashboards
        .iter()
        .filter(|(d, _)| !brought.dashboards.contains(*d))
    {
        let found = d.cards.iter().find_map(|c| {
            brought
                .tables
                .iter()
                .find(|t| shows(&c.query, t))
                .map(|t| format!("its card {} shows the imported table {t}", c.id))
        });
        if let Some(why) = found {
            shown.insert(id.clone(), why);
        }
    }
    out.dashboards = shown
        .into_iter()
        .map(|(dashboard, why)| ShownDashboard { dashboard, why })
        .collect();
    Ok(out)
}

/// Story 4.38: a workflow outside the import that runs what the import
/// brings (it hands off to an imported workflow, directly or through other
/// outside workflows, or one of its steps runs an imported seat), and why,
/// in words. Story 12.27: or a Source outside it, as `source:<id>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsidePause {
    pub workflow: String,
    pub why: String,
}

/// Story 4.38: how a workflow's step runs a seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatUse {
    /// The step's `seat:`.
    Step,
    /// One of a fan-out step's `seats:` (a branch).
    Branch,
    /// The `review:` seat of the step's hand-off.
    Review,
}

/// Story 4.38: what one workflow reaches: (step, workflow it hands off to)
/// and (step, seat, how the step runs it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowUses {
    pub hand_offs: Vec<(String, String)>,
    pub seats: Vec<(String, String, SeatUse)>,
}

impl WorkflowUses {
    /// What `w`'s steps hand off to and which seats they run.
    pub fn of(w: &Workflow) -> WorkflowUses {
        let mut u = WorkflowUses::default();
        for st in &w.steps {
            if let Some(seat) = &st.seat {
                u.seats.push((st.id.clone(), seat.clone(), SeatUse::Step));
            }
            for seat in &st.seats {
                u.seats.push((st.id.clone(), seat.clone(), SeatUse::Branch));
            }
            if let Some(h) = &st.handoff {
                u.hand_offs.push((st.id.clone(), h.to_workflow.clone()));
                if let Some(r) = &h.review {
                    u.seats
                        .push((st.id.clone(), r.seat.clone(), SeatUse::Review));
                }
            }
        }
        u
    }
}

/// Story 4.38 (round 1 of PR 220): the seats that run what the import
/// brings, each with what it is in words: every seat the import lists;
/// every other seat that attaches a skill the import lists (any file under
/// `skills/<id>/`); every other seat that uses a tool of an MCP server the
/// import replaces with other settings. A server the import only adds
/// reaches no seat: a seat naming a tool of a server the project does not
/// declare fails validation, so such a project never gets to apply.
fn reached_seats(
    before: &ConfigSnapshot,
    after: &ConfigSnapshot,
    listed: &[ImportFile],
    imported_seats: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let skills: BTreeSet<&str> = listed
        .iter()
        .filter_map(|f| f.path.strip_prefix("skills/")?.split_once('/'))
        .map(|(id, _)| id)
        .collect();
    let servers: BTreeSet<&str> = after
        .tools
        .mcp_servers
        .iter()
        .filter(|s| {
            before
                .tools
                .mcp_servers
                .iter()
                .any(|b| b.id == s.id && b != *s)
        })
        .map(|s| s.id.as_str())
        .collect();
    let mut out: BTreeMap<String, String> = imported_seats
        .iter()
        .map(|s| (s.clone(), format!("the imported seat {s}")))
        .collect();
    for (id, seat) in &before.seats {
        if out.contains_key(id) {
            continue;
        }
        let by_skill = seat
            .skills
            .iter()
            .find(|k| skills.contains(k.as_str()))
            .map(|k| format!("seat {id}, which attaches the imported skill {k}"));
        let by_server = || {
            seat.tools.iter().find_map(|t| {
                let (server, _) = t.split_once('/')?;
                servers.contains(server).then(|| {
                    format!(
                        "seat {id}, which uses {t} of the MCP server {server} the import replaces"
                    )
                })
            })
        };
        if let Some(what) = by_skill.or_else(by_server) {
            out.insert(id.clone(), what);
        }
    }
    out
}

/// Story 4.38: every workflow of `uses` outside `imported_workflows` that
/// runs what the import brings, sorted by workflow: one with a step that
/// runs a seat of `reached_seats` (seat id to what it is, in words), or
/// that hands off to an imported workflow or to a workflow already found.
/// A fixpoint over the hand-off edges: each round adds at least one
/// workflow or stops, so a cycle ends.
///
/// Follow-up (round 1 of PR 220): when `ask_seat` gets its runtime, a step
/// that asks a seat must be added to [`WorkflowUses`] as a seat it runs.
pub fn outside_reach(
    uses: &BTreeMap<String, WorkflowUses>,
    imported_workflows: &BTreeSet<String>,
    reached_seats: &BTreeMap<String, String>,
) -> Vec<OutsidePause> {
    outside_reach_from(uses, imported_workflows, reached_seats, &BTreeMap::new())
}

/// [`outside_reach`], with story 4.40's `direct` workflows (id to why:
/// reached by their own steps or team) as starting points of the fixpoint
/// too, after a seat or a hand-off reason.
fn outside_reach_from(
    uses: &BTreeMap<String, WorkflowUses>,
    imported_workflows: &BTreeSet<String>,
    reached_seats: &BTreeMap<String, String>,
    direct: &BTreeMap<String, String>,
) -> Vec<OutsidePause> {
    let outside = || {
        uses.iter()
            .filter(|(id, _)| !imported_workflows.contains(*id))
    };
    let mut why: BTreeMap<String, String> = BTreeMap::new();
    for (id, u) in outside() {
        let by_seat = u.seats.iter().find_map(|(step, seat, how)| {
            reached_seats.get(seat).map(|what| match how {
                SeatUse::Step => format!("its step {step} runs {what}"),
                SeatUse::Branch => {
                    format!("its fan-out step {step} runs {what} in a branch")
                }
                SeatUse::Review => {
                    format!("the hand-off of its step {step} is reviewed by {what}")
                }
            })
        });
        let by_hand_off = || {
            u.hand_offs.iter().find_map(|(step, to)| {
                (to != id && imported_workflows.contains(to))
                    .then(|| format!("its step {step} hands off to the imported workflow {to}"))
            })
        };
        if let Some(w) = by_seat
            .or_else(by_hand_off)
            .or_else(|| direct.get(id).cloned())
        {
            why.insert(id.clone(), w);
        }
    }
    loop {
        let mut added = Vec::new();
        for (id, u) in outside().filter(|(id, _)| !why.contains_key(*id)) {
            if let Some((step, to)) = u
                .hand_offs
                .iter()
                .find(|(_, to)| to != id && why.contains_key(to))
            {
                added.push((
                    id.clone(),
                    format!("its step {step} hands off to {to}, which runs what the import brings"),
                ));
            }
        }
        if added.is_empty() {
            break;
        }
        why.extend(added);
    }
    why.into_iter()
        .map(|(workflow, why)| OutsidePause { workflow, why })
        .collect()
}

/// Story 12.27 (DR-564): every Source of the project the import does not
/// bring that has a schedule and whose owner seat or output table the import
/// lists, by the workflow its schedule goes by. One without a schedule is
/// left out, so that gaining one changes the plan's fingerprint.
fn outside_sources(
    before: &ConfigSnapshot,
    imported_seats: &BTreeSet<String>,
    brought: &Brought,
) -> Vec<OutsidePause> {
    before
        .sources
        .iter()
        .filter(|(id, s)| s.trigger.is_some() && !brought.sources.contains(*id))
        .filter_map(|(id, s)| {
            let mut why = Vec::new();
            if imported_seats.contains(&s.owner_seat) {
                why.push(format!(
                    "its owner seat is the imported seat {}",
                    s.owner_seat
                ));
            }
            if let crate::entities::SourceOutput::Table { table, .. } = &s.output
                && brought.tables.contains(table)
            {
                why.push(format!("it loads into the imported table {table}"));
            }
            (!why.is_empty()).then(|| OutsidePause {
                workflow: am_domain::source_workflow(id),
                why: why.join(" and "),
            })
        })
        .collect()
}

impl ImportPlan {
    /// The workflows of [`ImportPlan::outside_paused`].
    pub fn outside_workflows(&self) -> Vec<&OutsidePause> {
        self.outside_paused
            .iter()
            .filter(|o| am_domain::source_of_workflow(&o.workflow).is_none())
            .collect()
    }

    /// Story 12.27: the Sources of [`ImportPlan::outside_paused`], each as
    /// (the Source's own id, why).
    pub fn outside_sources(&self) -> Vec<(&str, &str)> {
        self.outside_paused
            .iter()
            .filter_map(|o| {
                am_domain::source_of_workflow(&o.workflow).map(|id| (id, o.why.as_str()))
            })
            .collect()
    }

    /// True when the import adds or changes any instruction text.
    pub fn outside_instructions(&self) -> bool {
        !self.instructions.is_empty()
    }

    /// True when the import widens what the project may do, or brings
    /// instructions written outside it (AD-38).
    pub fn privilege_widening(&self) -> bool {
        !self.widenings.is_empty() || self.outside_instructions()
    }

    /// True when the overlay has no error the project does not have.
    pub fn can_apply(&self) -> bool {
        self.errors.is_empty()
    }

    /// Story 4.11b: what a person confirms, as 64 hex characters: the
    /// sha256 over every write (path, the before and after hashes), every
    /// seed file (path, hash) and the widening fingerprint. A token is
    /// bound to it, so any change to the project, the stored bytes or what
    /// the import widens makes another plan.
    pub fn fingerprint(&self) -> String {
        let mut text = String::new();
        for w in &self.writes {
            let before = w.before.as_deref().map_or_else(|| "-".into(), sha256_hex);
            text.push_str(&format!(
                "w\0{}\0{before}\0{}\n",
                w.path,
                sha256_hex(&w.after)
            ));
        }
        for s in &self.runtime_seed {
            text.push_str(&format!("s\0{}\0{}\n", s.path, s.sha256));
        }
        text.push_str(&format!(
            "x\0{}\n",
            am_domain::widening::fingerprint(&self.widenings)
        ));
        // Story 4.38: the outside workflows the apply also pauses (no line
        // when there is none, so such a plan keeps 4.11b's fingerprint).
        for o in &self.outside_paused {
            text.push_str(&format!("o\0{}\0{}\n", o.workflow, o.why));
        }
        // Story 4.40: the dashboards listed (none: 4.38's fingerprint).
        for d in &self.dashboards_shown {
            text.push_str(&format!("d\0{}\0{}\n", d.dashboard, d.why));
        }
        // Epic org-seats-ui story 11: each gate's line says whether a person
        // or an AI decides it (none: 4.40's fingerprint).
        for gate in &self.review_gates {
            text.push_str(&format!("g\0{gate}\n"));
        }
        sha256_hex(text.as_bytes())
    }
}

/// Story 4.11b: the files of `files` an import plan reads (every path it
/// does not list as not imported): what an import Proposal records.
pub fn taken_files(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .filter(|(p, _)| !matches!(take(p), Take::Not(_)))
        .map(|(p, b)| (p.clone(), b.clone()))
        .collect()
}

/// Why an import cannot be planned at all, in words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportRefusal {
    #[error("there is no project folder at {0}")]
    NotFound(String),
    #[error(
        "the project has errors, so an import cannot be compared with it: run {} to see each error with its fix",
        am_domain::shell::agentic("validate", "", Path::new(.root), "")
    )]
    Invalid { root: String },
    #[error(
        "the import holds both department.yaml and company.yaml; an import brings its teams from one of them"
    )]
    BothCompanyFiles,
    /// Story 5.73 (DR-649): how many of the import's files have a key in
    /// their path. It never says which, as the path is the key.
    #[error("{}", key_in_name(.0))]
    KeyInName(usize),
    /// The name, with every hidden or control character escaped.
    #[error(
        "the import holds {0}, a name with a control or hidden character that could change what the terminal shows; nothing was planned. Rename it with plain characters"
    )]
    UnsafeName(String),
    /// Two names (escaped) that one macOS folder holds as the same file.
    #[error(
        "the import's {first} and {second} are the same name once case and accents are folded, so on this Mac one would replace the other; nothing was planned. Give each a distinct name"
    )]
    NameCollision { first: String, second: String },
    /// The name, escaped. No fold table can be shown to match the Mac's,
    /// so an import path must be ASCII (review round 2).
    #[error(
        "the import holds {0}, a name with characters outside ASCII; a Mac folder can hold two such names as one file, so nothing was planned. Rename it with ASCII letters, digits, dots, hyphens and underscores"
    )]
    NotAscii(String),
    #[error(
        "the import's {first} is this project's {second} under another spelling (case or accents), so on this Mac it would replace that file; nothing was planned. Spell it as the project does"
    )]
    ProjectCollision { first: String, second: String },
    #[error(
        "the import's {file} gives the id {id} more than once, so which one is meant is unclear; nothing was planned. Keep one entry per id"
    )]
    DuplicateId { file: String, id: String },
    /// Story 4.11b: an id that is the project's under another spelling.
    #[error(
        "the import's {file} gives the id {id}, which is this project's {existing} under another spelling (case or accents), so it would be added beside it; nothing was planned. Spell it as the project does"
    )]
    IdCollision {
        file: String,
        id: String,
        existing: String,
    },
}

fn key_in_name(count: &usize) -> String {
    let what = if *count == 1 {
        "1 file in the import has a name, or is in a folder with a name, that looks like a key"
            .to_string()
    } else {
        format!(
            "{count} files in the import have names, or are in folders with names, that look like a key"
        )
    };
    format!(
        "{what}, so nothing was planned; the names are not shown. Keys live in the Keychain, never in a file's name: rename what holds one and import again"
    )
}

/// Story 5.73 (DR-649): refuses an import with a key in any path, also one
/// that is not taken, by the rule the content is looked at by. A path is
/// stored in the import's record and in History, and named in the review.
fn check_keys(files: &BTreeMap<String, Vec<u8>>) -> Result<(), ImportRefusal> {
    match files
        .keys()
        .filter(|p| crate::checks::has_secret_prefix(p))
        .count()
    {
        0 => Ok(()),
        count => Err(ImportRefusal::KeyInName(count)),
    }
}

/// `name` as the terminal may show it: every hidden or control character,
/// newline and tab included, written as `\u{XXXX}`.
fn shown(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c == '\n' || c == '\t' || am_domain::text::is_hidden(c) {
                format!("\\u{{{:04X}}}", u32::from(c))
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Refuses a path holding a hidden or control character (any path: it is
/// shown in the terminal), and, among the paths `taken` takes (an import's
/// files it reads; every exported file), one that is not ASCII, two with
/// one [`am_glob::name_key`], and one whose key is a project file's under
/// another spelling (the project's names may be any Unicode, so the key
/// still matters). A path only listed as not imported is never written,
/// so its spelling refuses nothing (story 4.11b, PR 212's low).
fn check_names(
    files: &BTreeMap<String, Vec<u8>>,
    project: &BTreeMap<String, Vec<u8>>,
    taken: impl Fn(&str) -> bool,
) -> Result<(), ImportRefusal> {
    if let Some(bad) = files.keys().find(|p| {
        p.chars()
            .any(|c| c.is_control() || am_domain::text::is_hidden(c))
    }) {
        return Err(ImportRefusal::UnsafeName(shown(bad)));
    }
    let taken: Vec<&String> = files.keys().filter(|p| taken(p)).collect();
    if let Some(wide) = taken.iter().find(|p| !p.is_ascii()) {
        return Err(ImportRefusal::NotAscii(shown(wide)));
    }
    let mut seen: BTreeMap<String, &String> = BTreeMap::new();
    for path in taken.iter().copied() {
        if let Some(first) = seen.insert(am_glob::name_key(path), path) {
            return Err(ImportRefusal::NameCollision {
                first: shown(first),
                second: shown(path),
            });
        }
    }
    let on_disk: BTreeMap<String, &String> =
        project.keys().map(|p| (am_glob::name_key(p), p)).collect();
    for path in taken {
        if let Some(existing) = on_disk.get(&am_glob::name_key(path))
            && *existing != path
        {
            return Err(ImportRefusal::ProjectCollision {
                first: shown(path),
                second: shown(existing),
            });
        }
    }
    Ok(())
}

/// What `plan_import` does with one imported path.
enum Take {
    /// Laid over the project as it is.
    File,
    /// Its `teams` merged into `company.yaml`.
    Company,
    /// Its `mcp_servers` merged into `tools.yaml`.
    Tools,
    Seed,
    Not(&'static str),
}

fn take(path: &str) -> Take {
    let parts: Vec<&str> = path.split('/').collect();
    if parts
        .iter()
        .any(|p| p.starts_with('.') || p.is_empty() || p.contains(['\\', '\0']))
    {
        return Take::Not("a hidden file or a path that is not plain is not imported");
    }
    match parts.as_slice() {
        [DEPARTMENT_FILE] | [COMPANY_FILE] => return Take::Company,
        [TOOLS_FILE] => return Take::Tools,
        ["models", ..] => {
            return Take::Not(
                "model prices and capabilities stay this project's own: a price or cap never arrives by import",
            );
        }
        ["files", ..] => {
            return Take::Not(
                "files of a folder are not imported: link a folder to a seat in the app instead",
            );
        }
        ["runtime-seed", "knowledge", _, _] => return Take::Seed,
        ["runtime-seed", ..] => {
            return Take::Not(
                "only runtime-seed/knowledge/<folder>/<file> is read from a template",
            );
        }
        _ => {}
    }
    let file = matches!(
        canon::kind_of(path),
        Some(
            FileKind::Seat
                | FileKind::Skill
                | FileKind::Workflow
                | FileKind::Table
                | FileKind::Dashboard
                | FileKind::Source
                | FileKind::Schema
        )
    );
    let reference =
        matches!(parts.as_slice(), ["skills", _, "references", _]) && crate::tracked(path);
    if file || reference {
        Take::File
    } else {
        Take::Not("not a definition file an import takes")
    }
}

/// The diff of laying the import `files` (project-relative path to bytes)
/// over the project at `root` (see the module docs). Nothing is written.
/// Refused when a path of the import holds a key, when the project has an
/// error, or when the import holds both `department.yaml` and
/// `company.yaml`.
pub fn plan_import(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<ImportPlan, ImportRefusal> {
    if !root.is_dir() {
        return Err(ImportRefusal::NotFound(root.display().to_string()));
    }
    let invalid = || ImportRefusal::Invalid {
        root: root.display().to_string(),
    };
    // First: a later refusal may quote a path.
    check_keys(files)?;
    if files.contains_key(DEPARTMENT_FILE) && files.contains_key(COMPANY_FILE) {
        return Err(ImportRefusal::BothCompanyFiles);
    }
    let base = session::scan(root);
    check_names(files, &base, |p| !matches!(take(p), Take::Not(_)))?;
    let loaded = load_exact(root, base.clone(), LoadOptions::default())
        .map_err(|_| ImportRefusal::NotFound(root.display().to_string()))?;
    let before = loaded.snapshot.clone().ok_or_else(invalid)?;

    let mut overlay = base.clone();
    let mut taken: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut runtime_seed = Vec::new();
    let mut not_imported = Vec::new();
    let mut read_errors = Vec::new();
    let mut merged: Vec<String> = Vec::new();
    for (path, bytes) in files {
        match take(path) {
            Take::File => {
                taken.insert(path.clone(), bytes.clone());
            }
            Take::Seed => runtime_seed.push(SeedFile {
                path: path.clone(),
                sha256: sha256_hex(bytes),
            }),
            Take::Not(why) => not_imported.push((path.clone(), why.to_string())),
            Take::Company => {
                let into = MergeInto {
                    kind: FileKind::Company,
                    target: COMPANY_FILE,
                    key: "teams",
                    why: "a company setting stays this project's own: an import brings only its teams",
                };
                into.merge(
                    path,
                    bytes,
                    &mut overlay,
                    &mut not_imported,
                    &mut read_errors,
                )?;
                merged.push(COMPANY_FILE.to_string());
            }
            Take::Tools => {
                let into = MergeInto {
                    kind: FileKind::Tools,
                    target: TOOLS_FILE,
                    key: "mcp_servers",
                    why: "a tools setting stays this project's own: an import brings only its MCP servers",
                };
                if into.merge(
                    path,
                    bytes,
                    &mut overlay,
                    &mut not_imported,
                    &mut read_errors,
                )? {
                    merged.push(TOOLS_FILE.to_string());
                }
            }
        }
    }
    for (path, bytes) in &taken {
        overlay.insert(path.clone(), bytes.clone());
    }

    let (after_findings, parts) =
        load_exact_parts(root, overlay.clone(), LoadOptions::default())
            .map_err(|_| ImportRefusal::NotFound(root.display().to_string()))?;
    let empty = before.empty_grants();
    let after = parts.as_ref().unwrap_or(&empty);

    // No key may reach the project, an import record or History: a file the
    // import writes, or one that is recorded as it came (also what is dropped
    // of it), holding a secret-looking value is an error.
    let recorded = taken_files(files);
    let mut keyed: BTreeMap<&String, Vec<u32>> = BTreeMap::new();
    for (path, bytes) in recorded.iter().chain(
        merged
            .iter()
            .filter(|p| overlay.get(*p) != base.get(*p))
            .filter_map(|p| overlay.get_key_value(p)),
    ) {
        // `department.yaml` is read as the `company.yaml` it is merged into.
        let read_as = if path == DEPARTMENT_FILE {
            COMPANY_FILE
        } else {
            path
        };
        let lines = secret_lines(read_as, bytes);
        if !lines.is_empty() {
            keyed.entry(path).or_insert(lines);
        }
    }
    for (path, lines) in &keyed {
        read_errors.push(Finding {
            file: path.to_string(),
            line: lines[0],
            severity: Severity::Error,
            message: format!("the import's {path} {}", secret_note(lines)),
            fix: "remove the value from the import (reference an Account instead) and import again"
                .into(),
        });
    }
    // An import must not choose what its own review hides (AD-38): a name it
    // brings is hidden only when it is refused just above.
    let mut hidden = key_names(&base);
    if !keyed.is_empty() {
        hidden.extend(key_names(&recorded));
    }

    // Files: the imported ones, and the merged company.yaml / tools.yaml.
    let mut listed: Vec<ImportFile> = Vec::new();
    // The files with a text of the import that a note stands for.
    let mut withheld: BTreeSet<String> = BTreeSet::new();
    for path in taken.keys().chain(merged.iter()) {
        let Some(after) = overlay.get(path) else {
            continue;
        };
        let (change, diff) = match base.get(path) {
            None => {
                let text = String::from_utf8_lossy(after);
                let shown = if can_hide(path, &text, &hidden) {
                    marked(&text, &hidden)
                } else {
                    withheld.insert(path.clone());
                    SPELLED_NOTE.to_string()
                };
                (FileChange::New, (shown != text).then_some(shown))
            }
            Some(b) if b == after => (FileChange::Unchanged, None),
            Some(b) => {
                let mut lines = secret_lines(path, after);
                lines.extend(unread_key_lines(path, after));
                lines.sort_unstable();
                lines.dedup();
                let diff = if !lines.is_empty() {
                    withheld.insert(path.clone());
                    secret_note(&lines)
                } else if !can_hide(path, &String::from_utf8_lossy(after), &hidden) {
                    withheld.insert(path.clone());
                    SPELLED_NOTE.to_string()
                } else {
                    shown_diff(path, b, after, &hidden)
                };
                (FileChange::Changed, Some(diff))
            }
        };
        listed.push(ImportFile {
            path: path.clone(),
            change,
            sha256: sha256_hex(after),
            diff,
        });
    }
    listed.sort_by(|a, b| a.path.cmp(&b.path));
    listed.dedup_by(|a, b| a.path == b.path);
    // Story 4.11b: the exact bytes of each file the apply writes.
    let writes: Vec<ImportWrite> = listed
        .iter()
        .filter(|f| f.change != FileChange::Unchanged)
        .filter_map(|f| {
            overlay.get(&f.path).map(|after| ImportWrite {
                path: f.path.clone(),
                before: base.get(&f.path).cloned(),
                after: after.clone(),
            })
        })
        .collect();
    let mut errors: Vec<Finding> = added_errors(loaded.findings.clone(), after_findings)
        .into_iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    errors.extend(read_errors);
    let widenings = classify_project(
        root,
        "the import",
        base.clone(),
        overlay.clone(),
        &crate::widening::Patch::plain(),
    )
    .map_err(|_| ImportRefusal::NotFound(root.display().to_string()))?;

    let was = Lists::of(&before);
    let now = Lists::of(after);
    let instructions = instructions(&before, after, &taken, &base, &hidden, &mut withheld);
    // A person approves only what the review shows (AD-38): no text of the
    // import is both withheld and applied.
    for path in withheld {
        if !errors.iter().any(|f| f.file == path) {
            errors.push(Finding {
                message: format!(
                    "the import's {path} cannot be shown in full: a text in it holds, or is read as holding, a model's name that looks like a key"
                ),
                file: path,
                line: 1,
                severity: Severity::Error,
                fix: "take the name out of the file, or write it without a YAML escape, and import again"
                    .into(),
            });
        }
    }
    // Story 4.38: imported is every workflow and seat file the plan lists,
    // changed or not (as 4.11b's pause); the outside workflows are read
    // from the project as it is (the import does not write them).
    let stems = |folder: &str, ext: &str| -> BTreeSet<String> {
        listed
            .iter()
            .filter_map(|f| {
                f.path
                    .strip_prefix(folder)
                    .and_then(|r| r.strip_suffix(ext))
                    .map(str::to_string)
            })
            .collect()
    };
    let imported_workflows = stems("workflows/", ".yaml");
    let uses: BTreeMap<String, WorkflowUses> = before
        .workflows
        .iter()
        .map(|(id, w)| (id.clone(), WorkflowUses::of(w)))
        .collect();
    let mut reached = reached_seats(&before, after, &listed, &stems("seats/", ".md"));
    // Story 4.40: tables, schemas, Sources, dashboards and merged teams.
    let brought = Brought {
        tables: stems("tables/", ".yaml"),
        schemas: stems("schemas/", ".json"),
        sources: stems("sources/", ".yaml"),
        dashboards: stems("dashboards/", ".yaml"),
    };
    let trace = traced(&before, parts.as_ref(), &brought).unwrap_or_else(|why| {
        errors.push(Finding {
            file: COMPANY_FILE.to_string(),
            line: 1,
            severity: Severity::Error,
            message: why,
            fix: "fix the errors the import brings and import it again".into(),
        });
        Traced::default()
    });
    for (seat, what) in trace.seats {
        reached.entry(seat).or_insert(what);
    }
    let mut outside_paused =
        outside_reach_from(&uses, &imported_workflows, &reached, &trace.workflows);
    outside_paused.extend(outside_sources(&before, &stems("seats/", ".md"), &brought));
    outside_paused.sort_by(|a, b| a.workflow.cmp(&b.workflow));
    Ok(ImportPlan {
        outside_paused,
        dashboards_shown: trace.dashboards,
        files: listed,
        writes,
        instructions,
        runtime_seed,
        not_imported,
        widenings,
        errors,
        teams: replaced(
            before.company.teams.iter().map(|t| (&t.id, (&t.name, t))),
            after.company.teams.iter().map(|t| (&t.id, (&t.name, t))),
            "team",
        ),
        tools: new_lines(&was.tools, &now.tools),
        mcp_servers: replaced(
            before
                .tools
                .mcp_servers
                .iter()
                .map(|s| (&s.id, (&s.transport, s))),
            after
                .tools
                .mcp_servers
                .iter()
                .map(|s| (&s.id, (&s.transport, s))),
            "MCP server",
        ),
        schedules: new_lines(&was.schedules, &now.schedules),
        hosts: new_lines(&was.hosts, &now.hosts),
        capabilities: new_lines(&was.capabilities, &now.capabilities),
        // By the real names: a key swapped for another is still listed.
        accounts: now
            .accounts
            .into_iter()
            .filter(|(real, _)| !was.accounts.contains_key(real))
            .map(|(_, shown)| shown)
            .collect(),
        accepts: new_lines(&was.accepts, &now.accepts),
        hand_offs: new_lines(&was.hand_offs, &now.hand_offs),
        event_triggers: new_lines(&was.event_triggers, &now.event_triggers),
        grants: new_lines(&was.grants, &now.grants),
        review_gates: new_lines(&was.review_gates, &now.review_gates),
    })
}

/// The note that stands for a diff or a text holding a secret-looking
/// value (the value is never shown).
fn secret_note(lines: &[u32]) -> String {
    let at: Vec<String> = lines.iter().map(|l| format!("line {l}")).collect();
    format!(
        "not shown: it holds a secret-looking value ({}); keys live in the Keychain, never in a project file",
        at.join(", ")
    )
}

/// Stands for a text that says a name of [`key_names`] in another spelling.
const SPELLED_NOTE: &str = "not shown: it holds a model's name that looks like a key, spelled so that it cannot be hidden alone";

/// Story 12.66: the models' names in `files` that are shaped as keys, which
/// the plan never shows. They are read from the YAML, by the rule of
/// `key_models`: a seat that does not load has them, too.
fn key_names(files: &BTreeMap<String, Vec<u8>>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (path, bytes) in files {
        let kind = match canon::kind_of(path) {
            None if path == DEPARTMENT_FILE => FileKind::Company,
            Some(
                kind @ (FileKind::Company
                | FileKind::Seat
                | FileKind::Prices
                | FileKind::Capabilities),
            ) => kind,
            _ => continue,
        };
        if let Ok(doc) = canon::parse(kind, &String::from_utf8_lossy(bytes)) {
            each_text(&doc.tree, &mut Vec::new(), &mut |place, text| {
                if names_a_model(place) && key_shaped_model(text) {
                    names.insert(text.to_string());
                }
            });
        }
    }
    names
}

/// Calls `found` with each key and each value of `node`, and its place.
fn each_text(node: &Node, place: &mut Vec<String>, found: &mut dyn FnMut(&[String], &str)) {
    match &node.kind {
        Kind::Map(entries) => {
            for (key, value) in entries {
                place.push(key.name.clone());
                found(place, &key.name);
                each_text(value, place, found);
                place.pop();
            }
        }
        Kind::Seq(items) => items.iter().for_each(|item| each_text(item, place, found)),
        Kind::Str(text) => found(place, text),
        // A name of digits alone is a number to YAML.
        _ => node.raw.iter().for_each(|raw| found(place, raw)),
    }
}

/// Whether the marker can take the place of each of `hidden` in `text`, of
/// the file `path`: not when the file spells one in another way than it is
/// read (a YAML escape).
fn can_hide(path: &str, text: &str, hidden: &BTreeSet<String>) -> bool {
    let Some(kind) = canon::kind_of(path) else {
        return true;
    };
    if hidden.is_empty() || canon::parse(kind, text).is_err() {
        return true;
    }
    // A plain word in the marker's place, as its bracket begins a list in
    // YAML. The text may say the marker or any word itself, so the word is
    // one it does not have, and its own markers are put back.
    let unused = |taken: &str| {
        (0u32..)
            .map(|n| format!("word{n}x"))
            .find(|w| w != taken && !text.contains(w.as_str()))
            .unwrap_or_default()
    };
    let own = unused("");
    let word = unused(&own);
    let clean = without_names(&text.replace(MARKER, &own), hidden)
        .replace(MARKER, &word)
        .replace(&own, MARKER);
    let Ok(doc) = canon::parse(kind, &clean) else {
        return false;
    };
    let mut hides = true;
    each_text(&doc.tree, &mut Vec::new(), &mut |_, text| {
        hides &= without_names(text, hidden) == text;
    });
    hides
}

/// `text` with the marker in place of each of `hidden`, said in words above.
fn marked(text: &str, hidden: &BTreeSet<String>) -> String {
    let shown = without_names(text, hidden);
    if shown == text {
        return shown;
    }
    format!("{MARKER} stands for a model's name that looks like a key\n{shown}")
}

/// Story 12.66: the diff of `before` to `after`, without `hidden`. The marker
/// is put in the finished diff: in the files it could make two different
/// lines the same. A note stands for it when the project's own side cannot be
/// shown; the caller has looked at the import's.
fn shown_diff(path: &str, before: &[u8], after: &[u8], hidden: &BTreeSet<String>) -> String {
    if !can_hide(path, &String::from_utf8_lossy(before), hidden) {
        return SPELLED_NOTE.to_string();
    }
    marked(&linediff::unified(path, before, after), hidden)
}

/// The lines of a seat file that is no YAML with a word shaped as a key, or
/// with an escape that could spell one: no model can be read there, so each
/// word is looked at. Such an import is always refused.
fn unread_key_lines(path: &str, bytes: &[u8]) -> Vec<u32> {
    let text = String::from_utf8_lossy(bytes);
    if canon::kind_of(path) != Some(FileKind::Seat) || canon::parse(FileKind::Seat, &text).is_ok() {
        return Vec::new();
    }
    let apart = |c: char| c.is_whitespace() || "\"'`,;()[]{}<>".contains(c);
    (1..)
        .zip(text.lines())
        .filter(|(_, line)| {
            ["\\x", "\\u", "\\U"].iter().any(|e| line.contains(e))
                || line.split(apart).any(key_shaped_model)
        })
        .map(|(at, _)| at)
        .collect()
}

/// Where an imported `company.yaml`/`department.yaml` or `tools.yaml` is
/// merged, and what of it is taken.
struct MergeInto {
    kind: FileKind,
    target: &'static str,
    key: &'static str,
    why: &'static str,
}

impl MergeInto {
    /// Merges the items of `key` from the imported `path` into the
    /// overlay's `target` by id (replaced or appended; nothing removed);
    /// every other key is listed as not imported. False when the import
    /// brings no item (the target is left as it is). Refused when one id
    /// is given twice (case and accents folded).
    fn merge(
        &self,
        path: &str,
        bytes: &[u8],
        overlay: &mut BTreeMap<String, Vec<u8>>,
        not_imported: &mut Vec<(String, String)>,
        errors: &mut Vec<Finding>,
    ) -> Result<bool, ImportRefusal> {
        let mut error = |message: String| {
            errors.push(Finding {
                file: path.to_string(),
                line: 1,
                severity: Severity::Error,
                message: format!("the import's {path} cannot be read: {message}"),
                fix: "fix the file in the import and import it again".into(),
            });
        };
        let Ok(text) = std::str::from_utf8(bytes) else {
            error("it is not UTF-8 text".into());
            return Ok(false);
        };
        let doc = match canon::parse(self.kind, text) {
            Ok(doc) => doc,
            Err(why) => {
                error(why);
                return Ok(false);
            }
        };
        for (k, _) in doc.tree.as_map().unwrap_or(&[]) {
            if k.name != "schema_version" && k.name != self.key {
                not_imported.push((format!("{path}: {}", k.name), self.why.to_string()));
            }
        }
        let items = list(&doc.tree, self.key);
        if items.is_empty() {
            return Ok(false);
        }
        let mut ids = BTreeSet::new();
        for id in items.iter().filter_map(id_of) {
            if !ids.insert(am_glob::name_key(id)) {
                return Err(ImportRefusal::DuplicateId {
                    file: shown(path),
                    id: shown(id),
                });
            }
        }
        let current = overlay.get(self.target).cloned();
        let mut target = match current
            .as_deref()
            .map(|b| canon::parse(self.kind, &String::from_utf8_lossy(b)))
        {
            Some(Ok(doc)) => doc,
            Some(Err(why)) => {
                error(format!(
                    "this project's {} cannot be read: {why}",
                    self.target
                ));
                return Ok(false);
            }
            None => Doc {
                kind: self.kind,
                tree: map(vec![("schema_version", int(crate::checks::SCHEMA_VERSION))]),
                body: None,
            },
        };
        let original = canon::emit(&target).ok();
        let mut merged = list(&target.tree, self.key).to_vec();
        for item in items {
            let id = id_of(item);
            match merged.iter_mut().find(|n| id.is_some() && id_of(n) == id) {
                Some(existing) => *existing = item.clone(),
                None => {
                    // Story 4.11b: a folded spelling of a project id is
                    // refused, never appended beside it.
                    if let Some(id) = id {
                        let key = am_glob::name_key(id);
                        if let Some(existing) = merged
                            .iter()
                            .filter_map(id_of)
                            .find(|e| am_glob::name_key(e) == key)
                        {
                            return Err(ImportRefusal::IdCollision {
                                file: shown(path),
                                id: shown(id),
                                existing: shown(existing),
                            });
                        }
                    }
                    merged.push(item.clone());
                }
            }
        }
        set_list(&mut target.tree, self.key, merged);
        match canon::emit(&target) {
            // The same canonical text keeps the project's own bytes.
            Ok(text) if Some(&text) == original.as_ref() => {}
            Ok(text) => {
                overlay.insert(self.target.to_string(), text.into_bytes());
            }
            Err(why) => {
                error(why);
                return Ok(false);
            }
        }
        Ok(true)
    }
}

// ------------------------------------------------------------------ trees

fn node(kind: Kind) -> Node {
    Node {
        line: 0,
        kind,
        raw: None,
    }
}

fn int(i: i64) -> Node {
    node(Kind::Int(i))
}

fn seq(items: Vec<Node>) -> Node {
    node(Kind::Seq(items))
}

fn map(entries: Vec<(&str, Node)>) -> Node {
    node(Kind::Map(
        entries
            .into_iter()
            .map(|(name, n)| {
                (
                    Key {
                        name: name.to_string(),
                        line: 0,
                    },
                    n,
                )
            })
            .collect(),
    ))
}

/// The items of the list at the top-level `key` of `tree` (none when it is
/// absent or not a list).
fn list<'t>(tree: &'t Node, key: &str) -> &'t [Node] {
    let found = tree
        .as_map()
        .and_then(|m| m.iter().find(|(k, _)| k.name == key));
    match found.map(|(_, v)| &v.kind) {
        Some(Kind::Seq(items)) => items,
        _ => &[],
    }
}

/// Sets the top-level `key` of `tree` (key: value pairs) to the list
/// `items`, added when it is absent.
fn set_list(tree: &mut Node, key: &str, items: Vec<Node>) {
    if let Kind::Map(entries) = &mut tree.kind {
        match entries.iter_mut().find(|(k, _)| k.name == key) {
            Some((_, v)) => *v = seq(items),
            None => entries.push((
                Key {
                    name: key.to_string(),
                    line: 0,
                },
                seq(items),
            )),
        }
    }
}

/// An item's `id`, when it has a text one.
fn id_of(item: &Node) -> Option<&str> {
    item.as_map()?
        .iter()
        .find(|(k, _)| k.name == "id")
        .and_then(|(_, v)| match &v.kind {
            Kind::Str(s) => Some(s.as_str()),
            _ => None,
        })
}

// ------------------------------------------------------------------ lists

/// Every named thing of a snapshot, one display line each: what is new or
/// different is the after lines the before does not have.
#[derive(Default)]
struct Lists {
    tools: BTreeSet<String>,
    schedules: BTreeSet<String>,
    hosts: BTreeSet<String>,
    capabilities: BTreeSet<String>,
    /// Each line with a model's real name, to compare by, to the line as it
    /// is shown (story 12.66).
    accounts: BTreeMap<String, String>,
    accepts: BTreeSet<String>,
    hand_offs: BTreeSet<String>,
    event_triggers: BTreeSet<String>,
    grants: BTreeSet<String>,
    review_gates: BTreeSet<String>,
}

/// How a review gate's reviewer is worded.
fn reviewer(snap: &ConfigSnapshot, seat: &str) -> &'static str {
    if crate::widening::has_model(snap, seat) {
        "an AI seat"
    } else {
        "a person"
    }
}

impl Lists {
    fn of(snap: &ConfigSnapshot) -> Lists {
        let mut l = Lists::default();
        for t in &snap.company.teams {
            for entry in &t.accepts {
                l.accepts
                    .insert(format!("team {} accepts hand-offs from {entry}", t.id));
            }
        }
        for (id, s) in &snap.seats {
            for tool in s.tools.iter().chain(s.grants.iter()) {
                l.tools.insert(format!("seat {id}: {tool}"));
            }
            for h in &s.allowed_hosts {
                l.hosts.insert(format!("seat {id}: {h}"));
            }
            for (cap, setting) in &s.capabilities {
                if setting.on {
                    l.capabilities.insert(format!(
                        "seat {id}: {} on, provider {}",
                        cap.id(),
                        setting.provider
                    ));
                    if setting.provider != am_domain::capability::BUILTIN_PROVIDER {
                        let line = format!(
                            "{} (seat {id}, the provider of {})",
                            setting.provider,
                            cap.id()
                        );
                        l.accounts.insert(line.clone(), line);
                    }
                }
            }
            let named = s.model.iter().map(|m| ("its model", m));
            for (what, m) in named.chain(s.fallback.iter().map(|m| ("a fallback model", m))) {
                let line = |model: &str| format!("{} (seat {id}, {what} {model})", m.account);
                l.accounts
                    .insert(line(&m.model), line(&shown_model(&m.model)));
            }
        }
        for (id, w) in &snap.workflows {
            for t in &w.triggers {
                match t {
                    Trigger::Schedule {
                        cron,
                        timezone,
                        catch_up,
                    } => {
                        l.schedules.insert(format!(
                            "workflow {id}: `{cron}` ({}, catch-up {catch_up}); schedules arrive paused",
                            timezone.as_deref().unwrap_or("the company's time zone")
                        ));
                    }
                    Trigger::Event { on, only_if } => {
                        l.event_triggers
                            .insert(format!("workflow {id} starts when `{on}` ({only_if})"));
                    }
                }
            }
            for st in &w.steps {
                if st.gate.is_some()
                    && let Some(seat) = &st.seat
                {
                    l.review_gates.insert(format!(
                        "{id}/{}: a review gate decided by seat {seat}, {}",
                        st.id,
                        reviewer(snap, seat)
                    ));
                }
                if let Some(h) = &st.handoff {
                    let to_step = h
                        .to_step
                        .as_deref()
                        .map(|s| format!("/{s}"))
                        .unwrap_or_default();
                    l.hand_offs.insert(format!(
                        "{id}/{} hands off to {}/{}{to_step}",
                        st.id, h.to_team, h.to_workflow
                    ));
                    if let Some(r) = &h.review {
                        l.review_gates.insert(format!(
                            "{id}/{}: its hand-off reviewed by seat {}, {}",
                            st.id,
                            r.seat,
                            reviewer(snap, &r.seat)
                        ));
                    }
                }
            }
        }
        for (id, s) in &snap.sources {
            match &s.trigger {
                Some(Trigger::Schedule {
                    cron,
                    timezone,
                    catch_up,
                }) => {
                    l.schedules.insert(format!(
                        "Source {id}: `{cron}` ({}, catch-up {catch_up}); schedules arrive paused",
                        timezone.as_deref().unwrap_or("the company's time zone")
                    ));
                }
                Some(Trigger::Event { on, only_if }) => {
                    l.event_triggers
                        .insert(format!("Source {id} loads when `{on}` ({only_if})"));
                }
                None => {}
            }
            for h in &s.scope.allowed_hosts {
                l.hosts.insert(format!("Source {id}: {h}"));
            }
            if let Some(a) = &s.account {
                let line = format!("{a} (Source {id})");
                l.accounts.insert(line.clone(), line);
            }
        }
        for (id, t) in &snap.tables {
            for g in &t.grants {
                l.grants.insert(format!("table {id}: {g}"));
            }
        }
        l
    }
}

/// The lines of `now` that `was` does not have, in order.
fn new_lines(was: &BTreeSet<String>, now: &BTreeSet<String>) -> Vec<String> {
    now.difference(was).cloned().collect()
}

/// Items by id with a word to show: new ones, and ones that differ from
/// the project's entry of the same id.
fn replaced<'a, T: PartialEq + 'a>(
    before: impl Iterator<Item = (&'a String, (&'a String, &'a T))>,
    after: impl Iterator<Item = (&'a String, (&'a String, &'a T))>,
    what: &str,
) -> Vec<String> {
    let before: BTreeMap<&String, &T> = before.map(|(id, (_, t))| (id, t)).collect();
    after
        .filter_map(|(id, (word, t))| match before.get(id) {
            None => Some(format!("{what} {id} ({word}): new")),
            Some(b) if *b != t => Some(format!(
                "{what} {id} ({word}): replaces this project's {what} {id}"
            )),
            Some(_) => None,
        })
        .collect()
}

// ------------------------------------------------------------ instructions

/// Every instruction text the import adds or changes, in full (AD-38):
/// seat bodies, goals and backstories, SKILL.md and skill reference files,
/// step instructions. A text holding a secret-looking value is not shown;
/// the marker stands in place of each of `hidden` (story 12.66). A file with
/// a text that is not shown is put in `withheld`.
fn instructions(
    before: &ConfigSnapshot,
    after: &ConfigSnapshot,
    taken: &BTreeMap<String, Vec<u8>>,
    base: &BTreeMap<String, Vec<u8>>,
    hidden: &BTreeSet<String>,
    withheld: &mut BTreeSet<String>,
) -> Vec<InstructionText> {
    let mut out = Vec::new();
    let changed = |path: &str| taken.get(path).is_some_and(|b| base.get(path) != Some(b));
    let mut push = |file: &str, what: String, text: &str| {
        if text.trim().is_empty() {
            return;
        }
        let lines = secret_lines(file, text.as_bytes());
        let text = if lines.is_empty() && can_hide(file, text, hidden) {
            without_names(text, hidden)
        } else {
            withheld.insert(file.to_string());
            if lines.is_empty() {
                SPELLED_NOTE.to_string()
            } else {
                secret_note(&lines)
            }
        };
        out.push(InstructionText {
            file: file.to_string(),
            what,
            text,
        });
    };
    for path in taken.keys().filter(|p| changed(p)) {
        let parts: Vec<&str> = path.split('/').collect();
        match parts.as_slice() {
            ["seats", name] => {
                let id = name.trim_end_matches(".md");
                match after.seats.get(id) {
                    Some(s) => {
                        let b = before.seats.get(id);
                        if b.map(|b| &b.instructions) != Some(&s.instructions) {
                            push(path, "the seat's instructions".into(), &s.instructions);
                        }
                        if let Some(goal) = &s.goal
                            && b.and_then(|b| b.goal.as_ref()) != Some(goal)
                        {
                            push(path, "the seat's goal".into(), goal);
                        }
                        if let Some(story) = &s.backstory
                            && b.and_then(|b| b.backstory.as_ref()) != Some(story)
                        {
                            push(path, "the seat's backstory".into(), story);
                        }
                    }
                    None => {
                        let lines = unread_key_lines(path, &taken[path]);
                        let text = if lines.is_empty() {
                            String::from_utf8_lossy(&taken[path]).into_owned()
                        } else {
                            secret_note(&lines)
                        };
                        push(
                            path,
                            "the seat file (it does not load as it is)".into(),
                            &text,
                        );
                    }
                }
            }
            ["skills", _, "SKILL.md"] => push(
                path,
                "a skill's instructions (SKILL.md)".into(),
                &String::from_utf8_lossy(&taken[path]),
            ),
            ["skills", _, "references", _] => push(
                path,
                "a skill's reference file".into(),
                &String::from_utf8_lossy(&taken[path]),
            ),
            ["workflows", name] => {
                let id = name.trim_end_matches(".yaml");
                let Some(w) = after.workflows.get(id) else {
                    continue;
                };
                let old = before.workflows.get(id);
                for st in &w.steps {
                    let was = old
                        .and_then(|o| o.steps.iter().find(|x| x.id == st.id))
                        .map(|x| &x.instruction);
                    if was != Some(&st.instruction) {
                        push(
                            path,
                            format!("step {}'s instruction", st.id),
                            &st.instruction,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    out
}

impl fmt::Display for FileChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FileChange::New => "new",
            FileChange::Changed => "changed",
            FileChange::Unchanged => "unchanged",
        })
    }
}

#[cfg(test)]
mod trace_tests {
    //! Story 4.40: a trace that cannot be computed is refused (the plan
    //! then holds an error, so the apply refuses); a card names a table's
    //! view only as a whole word.
    use super::{Brought, shows, traced};

    #[test]
    fn a_trace_without_the_overlay_is_refused() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/projects/import-outside");
        let before = crate::load(&root)
            .unwrap()
            .snapshot
            .expect("the fixture loads");
        let brought = Brought {
            tables: ["tally".to_string()].into(),
            ..Brought::default()
        };
        let refused = traced(&before, None, &brought).unwrap_err();
        assert!(refused.contains("cannot be traced"), "{refused}");
        let found = traced(&before, Some(&before), &brought).unwrap();
        assert!(
            found.workflows.contains_key("kept"),
            "{:?}",
            found.workflows
        );
    }

    #[test]
    fn a_card_names_a_view_only_as_a_whole_word() {
        assert!(shows("SELECT count(*) FROM v_tally", "tally"));
        assert!(shows("select * from V_TALLY where x = 1", "tally"));
        assert!(shows("SELECT * FROM v_open_items", "open-items"));
        assert!(!shows("SELECT * FROM v_tally_old", "tally"));
        assert!(!shows("SELECT * FROM xv_tally", "tally"));
    }
}
