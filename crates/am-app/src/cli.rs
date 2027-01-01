//! CLI commands that need no runtime. `agentic validate [--template]
//! [<folder>]` (AD-16, epic R1) prints every finding as `file:line: message`
//! with a `fix:` line, sorted by file and line, then a summary. `agentic
//! audit export|verify` (AD-25, story 1.7) exports a project's audit log as
//! JSON Lines and checks an export's hash chain. `agentic run` and `agentic
//! status` (epic 3 story 1) are in [`crate::run`] and re-exported here.
//!
//! Both find a project's runtime folder read-only (story 1.13, AD-32): no
//! lock, no write and no identity tool. `validate` on a project checks
//! reference files against its runtime folder (or skips that check when it
//! has none on this Mac) and never writes an id; `validate --template`
//! checks them against the folder's `runtime-seed/` and refuses a
//! `project_id`.

use std::io::Write;
use std::path::Path;

/// `agentic accounts change|list|test|probe|chips` (story 2.1, AD-15); see
/// [`crate::accounts`].
pub use crate::accounts::{AccountsContext, accounts};
/// `agentic gate [<item id>]` (epic 3 story 4); see [`crate::gate`].
pub use crate::gate::{GateContext, gate};
/// `agentic run <workflow>` and `agentic status` (epic 3 story 1); see
/// [`crate::run`].
pub use crate::run::{
    NoKeyInRuns, Providers, ProvidersFactory, RunContext, RunEgress, RunProviders, RunWiring,
    StopContext, fixed, fixed_with_discovery, run, status, stop, system_clock, wired_providers,
    wired_providers_with_keys,
};

/// `agentic stop --release` (epic 4 story 4); see [`crate::stop_hold`].
pub use crate::stop_hold::ReleaseContext;

/// `agentic export` and `agentic import` (epic 4 story 11); see
/// [`crate::department`].
pub use crate::department::{DepartmentContext, EXPORT_USAGE, IMPORT_USAGE};

/// `agentic golden-local` (epic 3 story 13); see [`crate::golden_local`].
pub use crate::golden_local::{GoldenContext, golden_local, seed_test_rows};

pub use crate::projects::ProjectsContext;

/// `agentic projects forget` (epic 4 story 51; see [`crate::projects`]);
/// `args` are the words after `projects`. Returns 0 (forgotten, or nothing
/// to forget), 1 (refused, or something was kept), 2 (usage) or 130
/// (Ctrl-C). `out`, `err` and the terminal pass through the redaction layer
/// (AD-17).
pub fn projects(
    args: &[String],
    mut ctx: ProjectsContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    ctx.terminal = crate::gate::redacting_terminal(ctx.terminal);
    crate::projects::projects_redacted(args, ctx, &mut out, &mut err)
}

/// `agentic smoke-local` (epic 3 story 26); see [`crate::smoke`].
pub use crate::smoke::{SmokeContext, discovery_egress, smoke_local};

/// What the `agentic` binary gives every CLI-class command (AD-15): this
/// platform's places, the OS identity adapter and the owner's real
/// terminal. `main` builds it in one place, so the binary builds one
/// terminal for every command (story 2.1's release guard counts them), and
/// each command's context ([`AccountsContext`], [`RunContext`]) takes its
/// parts from it.
pub struct OwnerSide {
    pub places: crate::runtime::Places,
    pub identity: std::sync::Arc<dyn am_domain::ProjectIdentity>,
    pub terminal: Box<dyn am_domain::Terminal>,
}

/// `agentic resume [--project <folder>]` (epic 3 story 9; see
/// [`crate::resume`]): `out` and `err` pass through the redaction layer
/// (AD-17), as every CLI command's do.
pub async fn resume(
    args: &[String],
    ctx: crate::run::RunContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    crate::resume::resume_redacted(args, ctx, &mut out, &mut err).await
}

/// `agentic stop --release [--project <folder>]` (epic 4 story 4; see
/// [`crate::stop_hold`]): `out` and `err` pass through the redaction layer
/// (AD-17), as every CLI command's do.
pub fn release(
    args: &[String],
    ctx: ReleaseContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    crate::stop_hold::release_redacted(args, ctx, &mut out, &mut err)
}

/// `agentic export <team-id> --out <new folder | new file.zip> [--project
/// <folder>]` (epic 4 story 11; see [`crate::department`]): with any
/// stdin, as it decides nothing and opens no store. Returns 0, 1 (a
/// refusal, in words; nothing written) or 2 (usage). `out` and `err` pass
/// through the redaction layer (AD-17).
pub fn export(
    args: &[String],
    ctx: DepartmentContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    crate::department::export_redacted(args, ctx, &mut out, &mut err)
}

/// `agentic import <folder | file.zip> [--project <folder>]` (epic 4 story
/// 11, part a; see [`crate::department`]): on an interactive terminal
/// only, it prints the import's diff and writes nothing. Returns 0 when
/// the import can be applied as it is, 1 on a refusal or when it cannot,
/// 2 (usage). `out` and `err` pass through the redaction layer (AD-17).
pub async fn import(
    args: &[String],
    ctx: DepartmentContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    crate::department::import_redacted(args, ctx, &mut out, &mut err).await
}

/// Exit codes of `agentic validate`.
pub const EXIT_OK: i32 = 0;
pub const EXIT_ERRORS: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

const USAGE: &str = "usage: agentic validate [--template] [<project or template folder>]  (default: the current folder)";

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// The root of every project recorded in this Mac's runtime base except
/// `root` itself (paths compared canonicalised, or as written when one
/// cannot be).
pub(crate) fn other_recorded_roots(
    places: &crate::runtime::Places,
    root: &Path,
) -> Vec<std::path::PathBuf> {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let own = canonical(root);
    crate::runtime::records(&places.base)
        .into_iter()
        .map(|r| r.root.path)
        .filter(|path| canonical(path) != own)
        .collect()
}

/// How a project (not a template) is loaded, by `agentic validate` and
/// `agentic run` alike: reference files are checked against its runtime
/// folder's `knowledge/` when it has one on this Mac, and a linked folder
/// that is, holds or lies inside another project this Mac has opened (a
/// recorded root) is refused (AD-30). With no `places`, neither is known.
pub(crate) fn project_load_options(
    places: Option<&crate::runtime::Places>,
    root: &Path,
) -> am_config::LoadOptions {
    let knowledge = places.and_then(|places| crate::runtime::knowledge_root(places, root));
    let recent_roots = places
        .map(|places| other_recorded_roots(places, root))
        .unwrap_or_default();
    am_config::LoadOptions {
        recent_roots,
        ..am_config::LoadOptions::project(knowledge)
    }
}

/// `agentic validate [<project>]`: `args` are the words after `validate`.
/// Returns the exit code: 0 with no errors (warnings allowed), 1 with any
/// error, 2 for bad usage or a missing project folder.
///
/// Story 2.5 (AD-17, matrix row 17): `out` and `err` pass through the
/// redaction layer.
pub fn validate(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    validate_redacted(args, &mut out, &mut err)
}

fn validate_redacted(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        let _ = writeln!(out, "{USAGE}");
        return EXIT_OK;
    }
    let template = args.iter().any(|a| a == "--template");
    let rest: Vec<&String> = args.iter().filter(|a| *a != "--template").collect();
    if rest.len() > 1 || rest.iter().any(|a| a.starts_with('-')) {
        let _ = writeln!(err, "agentic validate: {USAGE}");
        return EXIT_USAGE;
    }
    let project = rest.first().map(|s| s.as_str()).unwrap_or(".");
    let root = Path::new(project);
    // A project names Accounts by id only (story 2.12, AD-17): it is
    // checked against this Mac's user list (an empty one when the Mac has
    // none), whose own findings are reported too. A template is checked for
    // form only and never reads the app data dir.
    let mut user_findings = Vec::new();
    let opts = if template {
        am_config::LoadOptions::template(root)
    } else {
        let places = crate::runtime::Places::from_env().ok();
        let list = match &places {
            Some(places) => {
                let loaded = am_config::user_accounts::load(&places.user.accounts_file());
                user_findings = loaded.findings;
                loaded.accounts
            }
            None => am_config::UserAccounts::default(),
        };
        am_config::LoadOptions {
            user_accounts: Some(list),
            ..project_load_options(places.as_ref(), root)
        }
    };
    let loaded = match am_config::load_in(root, opts) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "agentic validate: {e}");
            return EXIT_USAGE;
        }
    };
    for finding in user_findings.iter().chain(&loaded.findings) {
        let _ = writeln!(out, "{finding}");
    }
    // Story 4.15 (owner answer (d) to PR 159): a trigger chain with no
    // chain cap that may run a paid model is warned (a template, read
    // without this Mac's Accounts, counts every model not reserved local
    // as paid).
    let accounts = (!template)
        .then(|| crate::runtime::Places::from_env().ok())
        .flatten()
        .map(|places| crate::prices::this_macs_accounts(&places).0);
    let mut chain_warnings = 0;
    if let Some(words) = loaded
        .snapshot
        .as_ref()
        .and_then(|snap| crate::prices::chain_cap_warning(snap, accounts.as_ref()))
    {
        let finding = am_config::Finding {
            file: "company.yaml".into(),
            line: 1,
            severity: am_config::Severity::Warning,
            message: words,
            fix: crate::prices::CHAIN_CAP_FIX.into(),
        };
        let _ = writeln!(out, "{finding}");
        chain_warnings = 1;
    }
    let user_errors = user_findings
        .iter()
        .filter(|f| f.severity == am_config::Severity::Error)
        .count();
    let errors = loaded.error_count() + user_errors;
    let warnings = loaded.warning_count() + user_findings.len() - user_errors + chain_warnings;
    let summary = format!(
        "{}, {}",
        plural(errors, "error"),
        plural(warnings, "warning")
    );
    match loaded.snapshot.as_ref().filter(|_| user_errors == 0) {
        Some(snap) => {
            let _ = writeln!(
                out,
                "agentic validate: {project}: {summary} (snapshot {})",
                &snap.hash()[..12]
            );
        }
        None => {
            let _ = writeln!(out, "agentic validate: {project}: {summary}");
        }
    }
    if errors == 0 { EXIT_OK } else { EXIT_ERRORS }
}

const AUDIT_USAGE: &str =
    "usage: agentic audit export <project folder> [--out <file>] | agentic audit verify <file>";

fn audit_usage(err: &mut dyn Write, why: &str) -> i32 {
    let _ = writeln!(err, "{AUDIT_USAGE}");
    let _ = writeln!(err, "agentic: {why}");
    EXIT_USAGE
}

fn entries(n: u64) -> String {
    if n == 1 {
        "1 entry".to_string()
    } else {
        format!("{n} entries")
    }
}

/// `agentic audit export|verify …`: `args` are the words after `audit`.
/// Returns the exit code: 0 done (export written, or the chain is OK), 1 a
/// failure or a broken chain (named by line and entry), 2 bad usage.
///
/// Story 2.5 (AD-17, matrix row 17): `out` and `err` pass through the
/// redaction layer (the audit log itself is stored redacted, row 12).
pub fn audit(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    audit_redacted(args, &mut out, &mut err)
}

fn audit_redacted(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match args.first().map(String::as_str) {
        Some("export") => audit_export(&args[1..], out, err),
        Some("verify") => audit_verify(&args[1..], out, err),
        Some(_) => audit_usage(
            err,
            &format!(
                "audit needs `export` or `verify`. {}",
                crate::run::NOT_REPEATED
            ),
        ),
        None => audit_usage(err, "audit needs `export` or `verify`"),
    }
}

/// `agentic audit export <project> [--out <file>]`: finds the project's
/// runtime folder read-only (story 1.13: refused in words without a
/// `company.yaml`, a `project_id`, a runtime folder on this Mac, or with an
/// unmoved legacy folder) and reads its `state.db` through a read-only
/// connection (no project lock, so it works while `serve` holds the
/// project; a database newer than this app is refused). Without `--out` the
/// JSON Lines go to stdout and the summary to stderr; with it, the export
/// goes to an owner-only temporary file beside the target, renamed over it
/// only when the export succeeded, and the summary goes to stdout. A target
/// inside the runtime folder is refused as bad usage.
fn audit_export(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut project: Option<&str> = None;
    let mut file: Option<&str> = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--out" => match words.next() {
                Some(f) if !f.starts_with('-') => file = Some(f),
                _ => return audit_usage(err, "--out needs the file to write"),
            },
            w if w.starts_with('-') => {
                return audit_usage(err, &crate::run::unknown_option(w, &["--out"]));
            }
            w if project.is_none() => project = Some(w),
            _ => return audit_usage(err, "audit export takes one project folder"),
        }
    }
    let Some(project) = project else {
        return audit_usage(err, "audit export needs the project folder");
    };
    let layout = match crate::runtime::Places::from_env()
        .and_then(|places| crate::runtime::find_runtime(&places, Path::new(project)))
    {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(
                err,
                "agentic: cannot export the audit log of {project}: {e}"
            );
            return EXIT_ERRORS;
        }
    };
    if let Some(file) = file
        && inside(layout.dir(), Path::new(file))
    {
        return audit_usage(
            err,
            &format!(
                "--out {file} is inside the project's runtime folder {}; write the export elsewhere",
                layout.dir().display()
            ),
        );
    }
    let db = layout.state_db();
    if !db.is_file() {
        let _ = writeln!(
            err,
            "agentic: no project database at {}; is {project} a project folder?",
            db.display()
        );
        return EXIT_ERRORS;
    }
    let reader = match am_store::Reader::open(&db) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(err, "agentic: cannot read {}: {e}", db.display());
            return EXIT_ERRORS;
        }
    };
    match file {
        None => match reader.export_audit_jsonl(out) {
            Ok((count, head)) => {
                let _ = writeln!(
                    err,
                    "agentic: exported {} from {project}, head hash {head}",
                    entries(count)
                );
                EXIT_OK
            }
            Err(e) => {
                let _ = writeln!(
                    err,
                    "agentic: cannot export the audit log of {project}: {e}"
                );
                EXIT_ERRORS
            }
        },
        Some(file) => match export_to_file(&reader, Path::new(file)) {
            Ok((count, head)) => {
                let _ = writeln!(
                    out,
                    "agentic: exported {} from {project} to {file}, head hash {head}",
                    entries(count)
                );
                EXIT_OK
            }
            Err(e) => {
                let _ = writeln!(
                    err,
                    "agentic: cannot export the audit log of {project}: {e}"
                );
                EXIT_ERRORS
            }
        },
    }
}

/// The folder `path` sits in (`.` for a bare file name).
fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// `file`, or the folder it would be written in, is inside `dir` (compared
/// as canonical paths, so relative paths and links count).
fn inside(dir: &Path, file: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    let inside = |p: &Path| p.canonicalize().is_ok_and(|c| c.starts_with(&dir));
    inside(file) || inside(folder_of(file))
}

/// Export into a new owner-only temporary file beside `target`, then
/// rename it over `target`; on any failure the temporary file is removed
/// and `target` is left as it was.
fn export_to_file(reader: &am_store::Reader, target: &Path) -> Result<(u64, String), String> {
    let name = target
        .file_name()
        .ok_or_else(|| format!("{} is not a file name", target.display()))?;
    let tmp = folder_of(target).join(format!(
        ".{}.tmp-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let result = (|| {
        let f = create_private(&tmp)?;
        let mut w = std::io::BufWriter::new(f);
        let summary = reader
            .export_audit_jsonl(&mut w)
            .map_err(|e| e.to_string())?;
        let f = w
            .into_inner()
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        f.sync_all()
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, target)
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        Ok(summary)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// A new file (never an existing one), owner-only (0600) on Unix.
fn create_private(path: &Path) -> Result<std::fs::File, String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// `agentic audit verify <file>`: recomputes the chain of an export with no
/// database. OK prints the count and head hash (exit 0); a break names its
/// line and entry (exit 1).
fn audit_verify(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let file = match args {
        [f] if !f.starts_with('-') => f,
        [] => return audit_usage(err, "audit verify needs the export file"),
        _ => return audit_usage(err, "audit verify takes one export file"),
    };
    let input = match std::fs::File::open(file) {
        Ok(f) => std::io::BufReader::new(f),
        Err(e) => {
            let _ = writeln!(err, "agentic: cannot read {file}: {e}");
            return EXIT_ERRORS;
        }
    };
    match am_store::verify_jsonl(input) {
        Ok(ok) => {
            let _ = writeln!(
                out,
                "agentic: {file}: audit chain OK, {}, head hash {}",
                entries(ok.entries),
                ok.head
            );
            EXIT_OK
        }
        Err(brk) => {
            let _ = writeln!(out, "agentic: {file}: audit chain broken at {brk}");
            EXIT_ERRORS
        }
    }
}

/// `agentic lineage <id> [--project <folder>] [--format text|json|markdown]`
/// (epic 3 story 17; AD-43): `args` are the words after `lineage`. Only
/// reads; the output passes the redaction layer as `agentic status`'s does
/// (AD-17). Returns 0, 1 (an unknown id, no project database, an unreadable
/// store) or 2 (usage). See [`crate::lineage`].
pub fn lineage(
    args: &[String],
    places: &crate::runtime::Places,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    use crate::lineage::{Format, LINEAGE_USAGE, database};
    let refuse = |err: &mut dyn Write, why: &str| {
        let mut err = crate::logging::Redacting::new(err);
        crate::run::usage(&mut err, LINEAGE_USAGE, why)
    };
    let mut format = Format::Text;
    let mut rest = Vec::new();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == "--format" {
            match words.next().and_then(|v| Format::parse(v)) {
                Some(f) => format = f,
                None => return refuse(err, "--format is text, json or markdown"),
            }
        } else {
            rest.push(word.clone());
        }
    }
    let (id, project) = match crate::run::parse(&rest) {
        Ok((positional, project)) if positional.len() == 1 => (positional[0].clone(), project),
        Ok(_) => return refuse(err, "give exactly one id"),
        Err(why) => return refuse(err, &why),
    };
    match database(places, &project) {
        Ok(db) => lineage_from_db(&db, &id, format, out, err),
        Err(why) => {
            let mut err = crate::logging::Redacting::new(err);
            let _ = writeln!(
                err,
                "agentic: cannot read the lineage of {id} in {}: {why}",
                am_domain::shell::shown_path(&project)
            );
            EXIT_ERRORS
        }
    }
}

/// Prints the lineage of `id` from the project database at `db`, read-only,
/// through the redaction layer; the error words go to `err`.
pub fn lineage_from_db(
    db: &Path,
    id: &str,
    format: crate::lineage::Format,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    match crate::lineage::text_of(db, id, format) {
        Ok(text) => {
            let _ = out.write_all(text.as_bytes());
            EXIT_OK
        }
        Err(why) => {
            let _ = writeln!(err, "agentic: {why}");
            EXIT_ERRORS
        }
    }
}

/// Story 4.1: the usage of `agentic schedules`; story 4.3 adds `pause` and
/// `resume`.
pub const SCHEDULES_USAGE: &str =
    "usage: agentic schedules list | pause <id> | resume <id> [--project <folder>]";

/// Story 4.15: what a person types to resume an event trigger from another
/// department's source on a terminal.
const WIDEN: &str = "widen";

/// What `agentic schedules` runs with (story 4.3): `main` builds it with
/// the owner's real terminal, the OS identity adapter and the system
/// clock; tests pass am-testkit's fakes.
pub struct SchedulesContext {
    pub places: crate::runtime::Places,
    /// Supplies the open's identity checks (AD-32).
    pub identity: std::sync::Arc<dyn am_domain::ProjectIdentity>,
    /// The owner's terminal: `pause` and `resume` run only when it is one.
    pub terminal: Box<dyn am_domain::Terminal>,
    /// A resume's next fire is computed from it.
    pub clock: std::sync::Arc<dyn am_domain::Clock>,
}

/// `agentic schedules list | pause <id> | resume <id> [--project <folder>]`
/// (stories 4.1 and 4.3; AD-8, AD-15, AD-18). `list` reads without the
/// lock, as [`schedules`]. `pause` and `resume` change one schedule as the
/// person, checked in order: an interactive terminal (nothing read, the
/// project not opened), no enabled child that runs as the owner (a config
/// with an error fails closed), the project not held by `agentic serve`,
/// then the engine's `pause_trigger` / `resume_trigger` (a resume's next
/// fire from the clock; an `active` schedule is refused). Returns 0, 1 (a refusal, in words) or 2
/// (usage). The output passes the redaction layer (AD-17).
pub fn schedules_with(
    args: &[String],
    ctx: SchedulesContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let verb = args.first().map(String::as_str);
    if verb == Some("list") {
        return schedules(args, &ctx.places, out, err);
    }
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    let resume = match verb {
        Some("pause") => false,
        Some("resume") => true,
        _ => {
            return crate::run::usage(
                &mut err,
                SCHEDULES_USAGE,
                "give `list`, `pause <id>` or `resume <id>`",
            );
        }
    };
    let (id, project) = match crate::run::parse(&args[1..]) {
        Ok((positional, project)) => match positional.as_slice() {
            [id] => (id.clone(), project),
            _ => {
                return crate::run::usage(
                    &mut err,
                    SCHEDULES_USAGE,
                    "give exactly one schedule id (`agentic schedules list` shows them)",
                );
            }
        },
        Err(why) => return crate::run::usage(&mut err, SCHEDULES_USAGE, &why),
    };
    let mut ctx = ctx;
    match change_schedule(&id, &project, resume, &mut ctx) {
        Ok(words) => {
            let _ = writeln!(out, "agentic: {words}");
            EXIT_OK
        }
        Err(words) => {
            let _ = writeln!(err, "agentic: {words}");
            EXIT_ERRORS
        }
    }
}

/// Story 4.3: `agentic schedules pause|resume <id>`'s checks and change.
fn change_schedule(
    id: &str,
    project: &Path,
    resume: bool,
    ctx: &mut SchedulesContext,
) -> Result<String, String> {
    let verb = if resume { "resume" } else { "pause" };
    if !ctx.terminal.interactive() {
        return Err(format!(
            "`agentic schedules {verb}` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because a schedule is paused or resumed by you alone. Nothing was read and the project was not opened; run the command yourself in a terminal"
        ));
    }
    if !project.is_dir() {
        return Err(format!(
            "the project folder {} does not exist. Nothing was read",
            project.display()
        ));
    }
    let found = am_config::owner_children(project);
    if !found.enabled.is_empty() {
        return Err(format!(
            "`agentic schedules {verb}` changes nothing from the command line while {}: a program that runs as you could type here. Pause or resume it in the app instead, or remove or disable that first. Nothing was read or written",
            found.enabled.join("; ")
        ));
    }
    if !found.broken.is_empty() {
        return Err(format!(
            "{} {}, so `agentic schedules {verb}` cannot tell whether the project enables a program that runs as you, and changes nothing from the command line. Nothing was read or written; run {} to see each error with its fix",
            found.broken.join(", "),
            if found.broken.len() == 1 {
                "has an error"
            } else {
                "have errors"
            },
            am_domain::shell::agentic("validate", "", project, "")
        ));
    }
    let held = || {
        crate::runtime::find_runtime(&ctx.places, project)
            .ok()
            .is_some_and(|layout| am_store::lock_is_held(&layout))
    };
    let serve_words = || {
        format!(
            "the project {} is open in another process, as `agentic serve` holds it while it runs, so `agentic schedules {verb}` refuses: `agentic serve` must be stopped first (or {verb} the schedule in the app while it serves). Nothing was read or written",
            project.display()
        )
    };
    if held() {
        return Err(serve_words());
    }
    let req = crate::runtime::OpenRequest {
        root: project.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = match crate::runtime::open_project(
        &ctx.places,
        ctx.identity.as_ref(),
        &req,
        &mut crate::run::NoQuestion,
    ) {
        Ok(opened) => opened,
        Err(_) if held() => return Err(serve_words()),
        Err(e) => {
            return Err(format!(
                "cannot open the project {}: {e}. Nothing was read or written",
                project.display()
            ));
        }
    };
    let owner = am_domain::Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    };
    // Story 4.15 (owner answer (a) to PR 159, 2026-12-13; AD-15): an event
    // trigger from another department's source widens what runs may start,
    // so the person types the confirmation here, as `agentic stop
    // --release` asks it; the CLI token never resumes one (until 4.17).
    let cross = if resume {
        opened
            .store
            .reader()
            .and_then(|r| r.event_triggers())
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|e| e.id == id && e.cross_team && e.state != am_store::ACTIVE)
            .map(|e| e.on)
    } else {
        None
    };
    if let Some(on) = &cross {
        ctx.terminal.show(&format!(
            "The trigger {id} starts runs from another department's event (`{on}`). Resuming it widens what runs may start (AD-15, AD-44).\n"
        ));
        ctx.terminal.discard_typed_ahead();
        ctx.terminal.show(&format!("Type `{WIDEN}` to resume it: "));
        let typed = ctx
            .terminal
            .read_line(None)
            .map_err(|e| format!("nothing was typed ({e}). Nothing was written"))?;
        if typed.trim() != WIDEN {
            return Err(format!(
                "you did not type `{WIDEN}`, so the trigger {id} stays paused. Nothing was written"
            ));
        }
        if ctx.terminal.interrupted() {
            return Err("interrupted. Nothing was written".into());
        }
    }
    let changed = if cross.is_some() {
        am_engine::scheduler::resume_trigger_confirmed(&opened.store, owner, id)
    } else if resume {
        am_engine::scheduler::resume_trigger(&opened.store, owner, id, ctx.clock.now())
    } else {
        am_engine::scheduler::pause_trigger(&opened.store, owner, id)
    };
    changed.map_err(|e| e.to_string())?;
    let row = opened
        .store
        .reader()
        .and_then(|r| r.trigger(id))
        .map_err(|e| e.to_string())?;
    let state = row.as_ref().map_or("?", |r| r.state.as_str()).to_string();
    let next = row
        .and_then(|r| r.next_fire)
        .unwrap_or_else(|| "none".into());
    Ok(if let Some(on) = cross {
        format!(
            "trigger {id} resumed: {state}; it starts a run when `{on}` happens (events while it was paused are not run)"
        )
    } else if resume {
        format!(
            "schedule {id} resumed: {state}, next fire {next} (the paused time is not caught up)"
        )
    } else {
        format!("schedule {id} paused: {state}; `agentic schedules resume {id}` resumes it")
    })
}

/// `agentic schedules list [--project <folder>]` (epic 4 story 1; AD-18):
/// every schedule of the project, read-only (no lock), with its id, state,
/// words, zone, last and next fire, and how to resume it while it is
/// paused ([`schedules_with`] takes `pause` and `resume`). The output passes
/// the redaction layer (AD-17). Returns 0, 1 (no project database, an
/// unreadable store) or 2 (usage).
pub fn schedules(
    args: &[String],
    places: &crate::runtime::Places,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    if args.first().map(String::as_str) != Some("list") {
        return crate::run::usage(&mut err, SCHEDULES_USAGE, "give `list`");
    }
    let project = match crate::run::parse(&args[1..]) {
        Ok((positional, project)) if positional.is_empty() => project,
        Ok(_) => return crate::run::usage(&mut err, SCHEDULES_USAGE, "`list` takes no word"),
        Err(why) => return crate::run::usage(&mut err, SCHEDULES_USAGE, &why),
    };
    let listed = crate::lineage::database(places, &project).and_then(|db| {
        let reader = am_store::Reader::open(&db).map_err(|e| e.to_string())?;
        am_engine::scheduler::list(&reader).map_err(|e| e.to_string())
    });
    let entries = match listed {
        Ok(entries) => entries,
        Err(why) => {
            let _ = writeln!(
                err,
                "agentic: cannot read the schedules of {}: {why}",
                am_domain::shell::shown_path(&project)
            );
            return EXIT_ERRORS;
        }
    };
    if entries.is_empty() {
        let _ = writeln!(out, "no schedules");
    }
    for e in entries {
        // Story 4.15: an event trigger has no cron, zone or next fire.
        if let Some(on) = &e.event {
            let _ = writeln!(
                out,
                "{}  {} trigger {}  {}\n  {}  (event `{}`)\n  last fired: {}",
                e.id,
                e.workflow,
                e.index,
                e.state,
                e.words,
                on,
                e.last_fired.as_deref().unwrap_or("never"),
            );
            if let Some(resume) = &e.resume {
                let _ = writeln!(out, "  paused: to resume it, {resume}");
            }
            if let Some(held) = &e.held {
                let _ = writeln!(out, "  {held}");
            }
            continue;
        }
        let _ = writeln!(
            out,
            "{}  {} trigger {}  {}\n  {}  ({}, cron `{}`)\n  last fired: {}  next fire: {}",
            e.id,
            e.workflow,
            e.index,
            e.state,
            e.words,
            e.timezone,
            e.cron,
            e.last_fired.as_deref().unwrap_or("never"),
            e.next_fire.as_deref().unwrap_or("none"),
        );
        if let Some(resume) = &e.resume {
            let _ = writeln!(out, "  paused: to resume it, run {resume}");
        }
        // Story 4.4: an active schedule Stop everything holds.
        if let Some(held) = &e.held {
            let _ = writeln!(out, "  {held}");
        }
    }
    EXIT_OK
}

/// Story 4.7: `agentic sources load <source-id> [--retry-held] [--project
/// <folder>]` (story 4.32 adds `--retry-held`): 0 when the
/// load succeeded, 1 for a load that left files and for every refusal, 2
/// for bad usage. Prints one line per file, then `load <run-id> <status>:
/// <counts>`. Story 12.1: `test <source-id>` (1 when a page failed), `list`
/// and `status <source-id>`.
pub async fn sources(
    args: &[String],
    ctx: crate::sources::SourcesContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mark = crate::sources::stop_mark(args, &ctx.places, ctx.terminal.as_ref());
    sources_since(args, ctx, mark, out, err).await
}

/// [`sources`], asked for at `mark` ([`crate::sources::stop_mark`]): Stop
/// everything pressed since then ends a load or a test (story 12.2).
pub async fn sources_since(
    args: &[String],
    ctx: crate::sources::SourcesContext,
    mark: crate::sources::Asked,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    let verb = args.first().map_or("", String::as_str);
    if !["load", "test", "list", "status"].contains(&verb) {
        return crate::run::usage(
            &mut err,
            crate::sources::SOURCES_USAGE,
            "give `load <source-id>`, `test <source-id>`, `list` or `status <source-id>`",
        );
    }
    let mut rest: Vec<String> = args[1..].to_vec();
    if verb == "list" {
        let project = match crate::run::parse(&rest) {
            Ok((positional, project)) if positional.is_empty() => project,
            Ok(_) => {
                return crate::run::usage(
                    &mut err,
                    crate::sources::SOURCES_USAGE,
                    "`list` takes no word",
                );
            }
            Err(why) => return crate::run::usage(&mut err, crate::sources::SOURCES_USAGE, &why),
        };
        let listed = crate::sources::list(&project, &ctx.places, &mut out);
        return ended(listed.map(|()| true), &mut err);
    }
    // Story 4.32: `--retry-held`, once, anywhere after `load`.
    let before = rest.len();
    if verb == "load" {
        rest.retain(|a| a != crate::sources::RETRY_HELD);
    }
    let retry_held = rest.len() < before;
    if before - rest.len() > 1 {
        return crate::run::usage(
            &mut err,
            crate::sources::SOURCES_USAGE,
            "give `--retry-held` once",
        );
    }
    let (id, project) = match crate::run::parse(&rest) {
        Ok((positional, project)) => match positional.as_slice() {
            [id] => (id.clone(), project),
            _ => {
                return crate::run::usage(
                    &mut err,
                    crate::sources::SOURCES_USAGE,
                    "give exactly one Source id",
                );
            }
        },
        Err(why) => return crate::run::usage(&mut err, crate::sources::SOURCES_USAGE, &why),
    };
    match verb {
        "test" => {
            let tested = crate::sources::test(&id, &project, ctx, mark, &mut out).await;
            return ended(tested, &mut err);
        }
        "status" => {
            let shown = crate::sources::status(&id, &project, &ctx.places, &mut out);
            return ended(shown.map(|()| true), &mut err);
        }
        _ => {}
    }
    match crate::sources::load(&id, &project, retry_held, ctx, mark, &mut out).await {
        Ok(outcome) => {
            let _ = writeln!(
                out,
                "load {} {}: {}",
                outcome.run_id, outcome.status, outcome.counts
            );
            if outcome.status == "succeeded" {
                EXIT_OK
            } else {
                let _ = writeln!(err, "agentic: {}", outcome.failed);
                EXIT_ERRORS
            }
        }
        Err(words) => ended(Err(words), &mut err),
    }
}

/// The exit code of a command that ended well or not, or was refused in
/// words.
fn ended(result: Result<bool, String>, err: &mut dyn Write) -> i32 {
    match result {
        Ok(true) => EXIT_OK,
        Ok(false) => EXIT_ERRORS,
        Err(words) => {
            let _ = writeln!(err, "agentic: {words}");
            EXIT_ERRORS
        }
    }
}
