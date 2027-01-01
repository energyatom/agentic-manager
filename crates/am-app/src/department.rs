//! Story 4.11 part a (AD-16, AD-38, AD-13, AD-30): `agentic export
//! <team-id> --out <folder|file.zip>` and `agentic import <folder|file.zip>`.
//!
//! Export picks one team's definition files through
//! `am_config::department::export` (secret-scanned first) and writes them
//! to a new folder, or to one zip made by `am_extract::pack_zip`, outside
//! the project, its runtime folder and the app data dir.
//!
//! Import reads the source under the extract caps: a folder walked with no
//! link allowed anywhere, each file read through a `WorkspacePath`
//! (`am_extract::read_confined`); a zip parsed only by the isolated extract
//! child. It then prints `am_config::department::plan_import`'s diff. Every
//! piece of imported text is printed behind `  | ` with hidden characters
//! escaped, as `agentic gate` shows model text: it is untrusted data, never
//! an instruction. It writes nothing to the project or its runtime folder.
//!
//! Story 4.11b (AD-15, AD-16, AD-38): an import that can be applied, into
//! a project opened on this Mac before, is recorded in the project's store
//! as one import Proposal holding the exact bytes of every file the plan
//! reads, and its id is printed. It is applied only in the app, through
//! the UI-class route and its confirm token; there is no terminal
//! confirmation (owner, 2026-12-17).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use am_config::department::{ExportedDepartment, FileChange, ImportPlan};
use am_domain::Terminal;

use crate::cli::{EXIT_ERRORS, EXIT_OK};
use crate::extract::IsolatedCommand;
use crate::runtime::Places;

/// The usage of `agentic export`.
pub const EXPORT_USAGE: &str =
    "usage: agentic export <team-id> --out <new folder | new file.zip> [--project <folder>]";

/// The usage of `agentic import`.
pub const IMPORT_USAGE: &str = "usage: agentic import <folder | file.zip> [--project <folder>]";

/// The last line of every `agentic import` (it writes nothing to the
/// project; story 4.11b).
pub const NOTHING_WRITTEN: &str = "Nothing was written to the project: an import is applied only in the app, which asks you to confirm.";

/// The heading of the instruction texts an import brings (AD-38).
pub const OUTSIDE_HEADING: &str =
    "Instructions written outside this project: read them before applying";

/// What `agentic export` and `agentic import` run with: `main` builds it
/// with this Mac's places, the owner's terminal, the isolated extract
/// command (only for an interactive terminal) and the default caps; tests
/// pass am-testkit's fakes, the tests' extract child and lowered caps.
pub struct DepartmentContext {
    pub places: Places,
    /// Story 4.11b: opens the project (never minting an id or a runtime
    /// folder) to record the import Proposal.
    pub identity: std::sync::Arc<dyn am_domain::ProjectIdentity>,
    /// Import runs only when it is an interactive terminal.
    pub terminal: Box<dyn Terminal>,
    /// The zip's reader; its error is the refusal's words.
    pub extract: Result<IsolatedCommand, String>,
    /// The caps of the folder walk and of the zip.
    pub caps: am_extract::ExtractCaps,
}

fn usage(err: &mut dyn Write, usage: &str, why: &str) -> i32 {
    crate::run::usage(err, usage, why)
}

/// Imported text as the terminal shows it: redacted, hidden characters
/// escaped, every line behind `  | `.
fn untrusted(text: &str) -> String {
    crate::gate::untrusted_lines(text)
}

/// An imported name in one line of words: every hidden or control
/// character, newline and tab included, written as `\u{XXXX}`.
fn shown(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\n' | '\t' => format!("\\u{{{:04X}}}", u32::from(c)),
            c => crate::gate::neutralised(&c.to_string()),
        })
        .collect()
}

// ------------------------------------------------------------------ export

/// The words of `agentic export`: (team, out, project).
fn export_args(args: &[String]) -> Result<(String, PathBuf, PathBuf), String> {
    let mut team = None;
    let mut out: Option<String> = None;
    let mut project: Option<String> = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let slot = match word.as_str() {
            "--out" => &mut out,
            "--project" => &mut project,
            w if w.starts_with('-') => {
                return Err(crate::run::unknown_option(w, &["--out", "--project"]));
            }
            _ => {
                if team.replace(word.clone()).is_some() {
                    return Err("give exactly one team id".into());
                }
                continue;
            }
        };
        match words.next() {
            Some(v) if !v.is_empty() && !v.starts_with("--") => {
                if slot.replace(v.clone()).is_some() {
                    return Err(format!("{word} is given twice"));
                }
            }
            _ => return Err(format!("{word} needs a path")),
        }
    }
    let team = team.ok_or("give the team id to export")?;
    let out = out.ok_or("give --out <new folder | new file.zip>")?;
    Ok((
        team,
        PathBuf::from(out),
        PathBuf::from(project.unwrap_or_else(|| ".".into())),
    ))
}

/// `path` with its longest existing ancestor resolved (links followed) and
/// the rest appended, so a path that does not exist yet compares with the
/// folders it would land in.
fn resolved(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut rest = Vec::new();
    let mut at = absolute.as_path();
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut out = real;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                at = parent;
            }
            _ => return absolute,
        }
    }
}

/// The refusal of an `--out` that exists or lies where an export may not
/// go: inside the project, the runtime base or the app data dir.
fn out_refusal(out: &Path, project: &Path, places: &Places) -> Option<String> {
    let target = resolved(out);
    let places_of = [
        (resolved(project), "the project folder"),
        (resolved(places.base.dir()), "this Mac's runtime folders"),
        (resolved(&places.app_data), "the app's data folder"),
    ];
    for (dir, what) in places_of {
        if target.starts_with(&dir) {
            return Some(format!(
                "{} is inside {what} ({}); an export goes to a new folder or zip outside it. Nothing was written",
                out.display(),
                dir.display()
            ));
        }
    }
    if std::fs::symlink_metadata(out).is_ok() {
        return Some(format!(
            "{} exists; give a new folder or zip name, as an export never writes over anything. Nothing was written",
            out.display()
        ));
    }
    match out.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) if !parent.is_dir() => Some(format!(
            "the folder {} does not exist; make it first. Nothing was written",
            parent.display()
        )),
        _ => None,
    }
}

/// Writes the export to `out`: one zip when it ends in `.zip`, otherwise
/// a new folder. Nothing is written over; a folder left half-written is
/// removed.
fn write_export(out: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    let zip = out
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if zip {
        let bytes = am_extract::pack_zip(files)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(out)
            .map_err(|e| format!("cannot create {}: {e}", out.display()))?;
        return file.write_all(&bytes).map_err(|e| {
            let _ = std::fs::remove_file(out);
            format!("cannot write {}: {e}", out.display())
        });
    }
    std::fs::create_dir(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let written = files.iter().try_for_each(|(rel, bytes)| {
        let path = out.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(bytes)
    });
    written.map_err(|e| {
        let _ = std::fs::remove_dir_all(out);
        format!("cannot write the export into {}: {e}", out.display())
    })
}

/// What the export holds and leaves behind, in words.
fn export_summary(out: &mut dyn Write, to: &Path, ex: &ExportedDepartment) {
    let _ = writeln!(
        out,
        "Exported team {} to {}: {} files.",
        ex.team,
        to.display(),
        ex.files.len()
    );
    for path in ex.files.keys() {
        let _ = writeln!(out, "  {path}");
    }
    if !ex.reference_files.is_empty() {
        let _ = writeln!(
            out,
            "Not included: the seats' Knowledge reference files, which live in this Mac's runtime folder (add them again where it is imported):"
        );
        for (seat, file) in &ex.reference_files {
            let _ = writeln!(out, "  seat {seat}: {file}");
        }
    }
    if !ex.accounts.is_empty() {
        let _ = writeln!(
            out,
            "Accounts the seats name (the Mac that imports it needs Accounts with these ids):"
        );
        for a in &ex.accounts {
            let _ = writeln!(out, "  {a}");
        }
    }
    if !ex.hosts.is_empty() {
        let _ = writeln!(out, "Hosts the seats may reach:");
        for (seat, host) in &ex.hosts {
            let _ = writeln!(out, "  seat {seat}: {host}");
        }
    }
}

/// `agentic export` behind the redaction layer (see [`crate::cli::export`]).
pub(crate) fn export_redacted(
    args: &[String],
    ctx: DepartmentContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (team, to, project) = match export_args(args) {
        Ok(words) => words,
        Err(why) => return usage(err, EXPORT_USAGE, &why),
    };
    if let Some(words) = out_refusal(&to, &project, &ctx.places) {
        let _ = writeln!(err, "agentic: {words}");
        return EXIT_ERRORS;
    }
    let ex = match am_config::department::export(&project, &team) {
        Ok(ex) => ex,
        Err(refusal) => {
            let _ = writeln!(err, "agentic: {refusal}");
            return EXIT_ERRORS;
        }
    };
    if let Err(words) = write_export(&to, &ex.files) {
        let _ = writeln!(err, "agentic: {words}. Nothing was exported");
        return EXIT_ERRORS;
    }
    export_summary(out, &to, &ex);
    EXIT_OK
}

// ------------------------------------------------------------------ import

/// Every regular file under the folder `source`, read through a
/// `WorkspacePath` under the caps; any link refuses the whole import.
fn read_folder(
    source: &Path,
    caps: &am_extract::ExtractCaps,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let canonical = source
        .canonicalize()
        .map_err(|e| format!("{} cannot be resolved: {e}", source.display()))?;
    let root = am_domain::GrantRoot::new("import", canonical.clone(), am_domain::Access::Read);
    let mut found: Vec<String> = Vec::new();
    let mut stack: Vec<(PathBuf, String, u32)> = vec![(canonical, String::new(), 0)];
    while let Some((dir, rel, depth)) = stack.pop() {
        let read = std::fs::read_dir(&dir)
            .map_err(|e| format!("{} cannot be listed: {e}", dir.display()))?;
        for entry in read {
            let entry = entry.map_err(|e| format!("{} cannot be listed: {e}", dir.display()))?;
            let raw = entry.file_name();
            let lossy = raw.to_string_lossy().into_owned();
            let at = |name: &str| {
                if rel.is_empty() {
                    name.to_string()
                } else {
                    format!("{rel}/{name}")
                }
            };
            // As the zip reader's `check_name` does: a name that is not
            // UTF-8, or holds a control or hidden character or a backslash,
            // refuses the whole import (it could drive the terminal).
            let Some(name) = raw.to_str().map(str::to_string) else {
                return Err(format!(
                    "the import holds {}, a name that is not UTF-8 text; nothing was read. Rename it",
                    shown(&at(&lossy))
                ));
            };
            if name.contains('\\')
                || name
                    .chars()
                    .any(|c| c.is_control() || am_domain::text::is_hidden(c))
            {
                return Err(format!(
                    "the import holds {}, a name with a control or hidden character or a backslash that could change what the terminal shows; nothing was read. Rename it with plain characters",
                    shown(&at(&name))
                ));
            }
            let child = at(&name);
            let meta = std::fs::symlink_metadata(entry.path())
                .map_err(|e| format!("{child} cannot be read: {e}"))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "the import holds a link, {child}; a link could reach outside it, so nothing was read. Replace the link with the file itself"
                ));
            }
            if meta.is_dir() {
                if depth + 1 > caps.max_entry_depth {
                    return Err(format!(
                        "{child} is nested deeper than {} folders, the limit; nothing was read",
                        caps.max_entry_depth
                    ));
                }
                stack.push((entry.path(), child, depth + 1));
            } else if meta.is_file() {
                found.push(child);
                if found.len() as u64 > u64::from(caps.max_entries) {
                    return Err(format!(
                        "the folder holds more than {} files, the limit; nothing was read",
                        caps.max_entries
                    ));
                }
            } else {
                return Err(format!(
                    "{child} is not a regular file or folder, so nothing was read"
                ));
            }
        }
    }
    let mut files = BTreeMap::new();
    let mut total: u64 = 0;
    for rel in found {
        let bytes = am_extract::read_confined(&root, &rel, caps.max_input_bytes)
            .map_err(|e| format!("{rel}: {e}"))?;
        total += bytes.len() as u64;
        if total > caps.max_expanded_bytes {
            return Err(format!(
                "the folder holds more than {} bytes, the limit; nothing was read",
                caps.max_expanded_bytes
            ));
        }
        files.insert(rel, bytes);
    }
    Ok(files)
}

/// The import's files: a folder walked, or a zip read by the extract child.
async fn read_source(
    source: &Path,
    ctx: &DepartmentContext,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let meta = std::fs::symlink_metadata(source)
        .map_err(|e| format!("{} cannot be read: {e}", source.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a link; give the folder or zip itself",
            source.display()
        ));
    }
    if meta.is_dir() {
        return read_folder(source, &ctx.caps);
    }
    let zip = source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if !meta.is_file() || !zip {
        return Err(format!(
            "{} is neither a folder nor a .zip file",
            source.display()
        ));
    }
    let isolated = ctx.extract.as_ref().map_err(String::clone)?;
    let entries = crate::extract::zip_entries(isolated, source, ctx.caps).await?;
    Ok(entries.into_iter().collect())
}

/// One section: a heading, then its imported lines behind `  | `.
fn section(out: &mut dyn Write, heading: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let _ = writeln!(out, "{heading}:");
    let _ = write!(out, "{}", untrusted(&lines.join("\n")));
}

/// The diff of an import, in words.
pub(crate) fn print_plan(out: &mut dyn Write, plan: &ImportPlan) {
    let _ = writeln!(out, "Files:");
    for f in &plan.files {
        let _ = write!(out, "{}", untrusted(&format!("{} ({})", f.path, f.change)));
        let _ = writeln!(out, "    sha256 {}", f.sha256);
        if f.change == FileChange::Changed
            && let Some(diff) = &f.diff
        {
            let _ = write!(out, "{}", untrusted(diff.trim_end()));
        }
    }
    if !plan.runtime_seed.is_empty() {
        let _ = writeln!(
            out,
            "Runtime-seed reference files (for this Mac's runtime folder, never the project):"
        );
        for s in &plan.runtime_seed {
            let _ = write!(out, "{}", untrusted(&s.path));
            let _ = writeln!(out, "    sha256 {}", s.sha256);
        }
    }
    if !plan.not_imported.is_empty() {
        let lines: Vec<String> = plan
            .not_imported
            .iter()
            .map(|(p, why)| format!("{p}: {why}"))
            .collect();
        section(out, "Taken from the import but not imported", &lines);
    }
    section(out, "Teams", &plan.teams);
    section(out, "Tools granted", &plan.tools);
    section(out, "MCP servers", &plan.mcp_servers);
    section(out, "Schedules (they arrive paused)", &plan.schedules);
    section(out, "Hosts the seats and Sources may reach", &plan.hosts);
    section(out, "Capabilities switched on", &plan.capabilities);
    section(out, "Accounts named", &plan.accounts);
    section(out, "Hand-offs accepted", &plan.accepts);
    section(out, "Hand-offs", &plan.hand_offs);
    section(out, "Event triggers", &plan.event_triggers);
    section(out, "Table grants", &plan.grants);
    section(out, "Review gates", &plan.review_gates);
    // Story 4.38: what the apply also pauses outside the import.
    let outside: Vec<String> = plan
        .outside_workflows()
        .into_iter()
        .map(|o| format!("{}: {}", o.workflow, o.why))
        .collect();
    section(
        out,
        "Workflows outside the import that run what it brings (their active schedules and event triggers are paused too, until you resume them)",
        &outside,
    );
    // Story 12.27 (DR-564): and the Sources outside it.
    let sources: Vec<String> = plan
        .outside_sources()
        .into_iter()
        .map(|(id, why)| format!("{id}: {why}"))
        .collect();
    section(
        out,
        "Sources outside the import whose owner seat or table it brings (their active schedules are paused too, until you resume them)",
        &sources,
    );
    // Story 4.40: the dashboards listed; nothing is paused for them.
    let dashboards: Vec<String> = plan
        .dashboards_shown
        .iter()
        .map(|d| format!("{}: {}", d.dashboard, d.why))
        .collect();
    section(
        out,
        "Dashboards the import brings or that show a table it brings (a dashboard has no schedule or trigger, so nothing is paused for it)",
        &dashboards,
    );
    let verdict = if !plan.privilege_widening() {
        "no"
    } else if !plan.errors.is_empty() {
        // The classifier cannot read an overlay with errors (it fails
        // closed as `unclassified`): say so on the line itself.
        "yes (the project with the import laid over it has errors, listed below, so what it would widen cannot be told)"
    } else {
        "yes"
    };
    let _ = writeln!(out, "Privilege-widening: {verdict}");
    let sentences: Vec<String> = plan.widenings.iter().map(|w| w.sentence.clone()).collect();
    if !sentences.is_empty() {
        let _ = write!(out, "{}", untrusted(&sentences.join("\n")));
    }
    if plan.outside_instructions() {
        let _ = writeln!(out, "{OUTSIDE_HEADING}");
        for i in &plan.instructions {
            // The file and what it is come from the import: behind the
            // untrusted rule like the text itself.
            let _ = writeln!(out, "Instruction text:");
            let _ = write!(out, "{}", untrusted(&format!("{} ({})", i.file, i.what)));
            let _ = write!(out, "{}", untrusted(i.text.trim_end()));
        }
    }
    if !plan.errors.is_empty() {
        let _ = writeln!(
            out,
            "Errors in the project with the import laid over it ({}):",
            plan.errors.len()
        );
        let lines: Vec<String> = plan.errors.iter().map(|f| f.to_string()).collect();
        let _ = write!(out, "{}", untrusted(&lines.join("\n")));
        let _ = writeln!(
            out,
            "This import cannot be applied as it is: the errors above must be fixed first."
        );
    } else {
        let _ = writeln!(out, "This import can be applied as it is.");
    }
}

/// Story 4.11b: records the import as one import Proposal in the store of
/// the project at `project`, opened read-only (no id minted, no runtime
/// folder made; refused while `agentic serve` holds it), as the owner.
/// Only the files the plan reads are recorded. Returns its id.
fn record(
    source: &Path,
    project: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    ctx: &DepartmentContext,
) -> Result<String, String> {
    let opened =
        crate::runtime::open_project_unchanged(&ctx.places, ctx.identity.as_ref(), project)
            .map_err(|r| r.to_string())?;
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.display().to_string());
    let new = am_store::NewImportProposal {
        source: crate::import_desk::named_safely(&name),
        files: am_config::department::taken_files(files),
    };
    opened
        .store
        .writer()
        .propose_import(crate::runtime::owner(), new)
        .map_err(|e| format!("the import could not be recorded: {e}"))
}

/// `agentic import`'s checks before anything is read, in order.
fn import_refusal(project: &Path, ctx: &DepartmentContext) -> Option<String> {
    if !ctx.terminal.interactive() {
        return Some(
            "`agentic import` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because an import is read and decided by you alone. Nothing was read; run the command yourself in a terminal".into(),
        );
    }
    if !project.is_dir() {
        return Some(format!(
            "the project folder {} does not exist. Nothing was read",
            project.display()
        ));
    }
    let found = am_config::owner_children(project);
    if !found.enabled.is_empty() {
        return Some(format!(
            "`agentic import` reads nothing from the command line while {}: a program that runs as you could type here. Import in the app instead, or remove or disable that first. Nothing was read",
            found.enabled.join("; ")
        ));
    }
    if !found.broken.is_empty() {
        return Some(format!(
            "{} {}, so `agentic import` cannot tell whether the project enables a program that runs as you, and reads nothing. Run {} to see each error with its fix",
            found.broken.join(", "),
            if found.broken.len() == 1 {
                "has an error"
            } else {
                "have errors"
            },
            am_domain::shell::agentic("validate", "", project, "")
        ));
    }
    None
}

/// `agentic import` behind the redaction layer (see [`crate::cli::import`]).
pub(crate) async fn import_redacted(
    args: &[String],
    ctx: DepartmentContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (source, project) = match crate::run::parse(args) {
        Ok((positional, project)) => match positional.as_slice() {
            [source] => (PathBuf::from(source), project),
            _ => {
                return usage(
                    err,
                    IMPORT_USAGE,
                    "give exactly one folder or .zip file to import",
                );
            }
        },
        Err(why) => return usage(err, IMPORT_USAGE, &why),
    };
    let code = import_checked(&source, &project, &ctx, out, err).await;
    let _ = writeln!(out, "{NOTHING_WRITTEN}");
    code
}

async fn import_checked(
    source: &Path,
    project: &Path,
    ctx: &DepartmentContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Some(words) = import_refusal(project, ctx) {
        let _ = writeln!(err, "agentic: {words}");
        return EXIT_ERRORS;
    }
    let files = match read_source(source, ctx).await {
        Ok(files) => files,
        Err(words) => {
            // The words may quote a name from the import: escaped again.
            let _ = writeln!(
                err,
                "agentic: the import was refused: {}",
                crate::gate::neutralised(&words)
            );
            return EXIT_ERRORS;
        }
    };
    let plan = match am_config::department::plan_import(project, &files) {
        Ok(plan) => plan,
        Err(refusal) => {
            let _ = writeln!(
                err,
                "agentic: {}",
                crate::gate::neutralised(&refusal.to_string())
            );
            return EXIT_ERRORS;
        }
    };
    let _ = writeln!(
        out,
        "Import of {} into {}:",
        source.display(),
        project.display()
    );
    print_plan(out, &plan);
    if plan.can_apply() {
        match record(source, project, &files, ctx) {
            Ok(id) => {
                let _ = writeln!(
                    out,
                    "Recorded as import Proposal {id}: apply it in the app, which shows this diff again and asks you to confirm."
                );
                EXIT_OK
            }
            Err(words) => {
                let _ = writeln!(out, "Not recorded: {}", crate::gate::neutralised(&words));
                EXIT_ERRORS
            }
        }
    } else {
        let _ = writeln!(
            err,
            "agentic: the import cannot be applied as it is; its errors are listed above"
        );
        EXIT_ERRORS
    }
}
