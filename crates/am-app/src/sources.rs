//! `agentic sources load <id>` (story 4.7, AD-39, AD-30, AD-13): one load
//! of a Local Repository Source, now, as the owner's command.
//!
//! Checks, in order: usage; stdin and stdout an interactive terminal (a
//! load is the owner's decision; nothing is read and the project is not
//! opened otherwise); no enabled child that runs as the owner (a config
//! with an error fails closed); the project opens (its lock held); the
//! config loads, with no outside change waiting; the Source exists. The
//! load runs as the person, after the load runs a gone process left
//! running are ended. Every extractor of the load is built from the
//! isolated command through `checked_for(<drop folder>)`
//! ([`crate::extract::file_extract`]); when no isolated command could be
//! made, each file that needs parsing is refused in the Doctor's words.
//! The output passes the redaction layer (AD-17).

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use am_domain::{LoadLimits, ProjectIdentity, SourceSpec, Terminal};

use crate::extract::IsolatedCommand;
use crate::runtime::{OpenRequest, Places};

/// The command's entry (its redacting writers live in `cli.rs`).
pub use crate::cli::sources;

pub const SOURCES_USAGE: &str = "usage: agentic sources load <source-id> [--project <folder>]";

const NOT_LOADED: &str = "Nothing was loaded";

/// What `agentic sources` runs with: `main` builds it with the owner's
/// terminal, the OS identity adapter and the isolated extract command (or
/// the self-test's refusal); tests pass am-testkit's fakes.
pub struct SourcesContext {
    pub places: Places,
    pub identity: Arc<dyn ProjectIdentity>,
    pub terminal: Box<dyn Terminal>,
    /// The extract helper's command after the sandbox self-test, or why
    /// there is none (the Doctor's words).
    pub extract: Result<IsolatedCommand, String>,
}

pub(crate) async fn load(
    id: &str,
    project: &Path,
    ctx: SourcesContext,
    out: &mut dyn Write,
) -> Result<am_engine::sources::LoadOutcome, String> {
    if !ctx.terminal.interactive() {
        return Err(format!(
            "`agentic sources load` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because a load is your decision. {NOT_LOADED} and the project was not opened; run the command yourself in a terminal"
        ));
    }
    if !project.is_dir() {
        return Err(format!(
            "the project folder {} does not exist. {NOT_LOADED}",
            project.display()
        ));
    }
    let found = am_config::owner_children(project);
    if !found.enabled.is_empty() || !found.broken.is_empty() {
        return Err(format!(
            "`agentic sources load` does not run from the command line while the project enables, or may enable, a program that runs as you ({}). {NOT_LOADED}; remove or disable it first, or run `agentic validate {}`",
            found.words().unwrap_or_else(|| found.broken.join(", ")),
            project.display()
        ));
    }
    let req = OpenRequest {
        root: project.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = crate::runtime::open_project(
        &ctx.places,
        ctx.identity.as_ref(),
        &req,
        &mut crate::run::NoQuestion,
    )
    .map_err(|e| {
        format!(
            "cannot open the project {}: {e}. {NOT_LOADED}",
            project.display()
        )
    })?;
    for line in &opened.lines {
        let _ = writeln!(out, "agentic: project {}: {line}", project.display());
    }
    let root = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    crate::run::no_outside_change(&root, &opened.store, NOT_LOADED)?;
    let snapshot = crate::run::snapshot_of(&ctx.places, &root, project, NOT_LOADED)?;
    let source = snapshot.sources().get(id).ok_or_else(|| {
        format!("the project has no Source `{id}` (no sources/{id}.yaml). {NOT_LOADED}")
    })?;
    let limits = LoadLimits {
        max_items: source
            .limits
            .max_items_per_load
            .unwrap_or(LoadLimits::default().max_items),
        max_bytes: source
            .limits
            .max_bytes_per_load
            .unwrap_or(LoadLimits::default().max_bytes),
        max_loads_per_day: source.limits.max_loads_per_day,
    };
    let spec = SourceSpec {
        id: source.id.clone(),
        connector: source.source_type.clone(),
        owner_seat: source.owner_seat.clone(),
        cleanup: source.cleanup,
        table_output: matches!(source.output, am_config::SourceOutput::Table { .. }),
        limits,
    };
    am_engine::sources::end_interrupted_loads(&opened.store)
        .map_err(|e| format!("{e}. {NOT_LOADED}"))?;
    let connector = Arc::new(am_connectors::LocalRepository::new(&opened.layout, id));
    let extract = match &ctx.extract {
        Ok(isolated) => crate::extract::file_extract(isolated, &connector.drop_folder_made()?),
        Err(words) => crate::extract::refused_extract(words.clone()),
    };
    let deps = am_engine::sources::LoadDeps { connector, extract };
    let outcome =
        am_engine::sources::run_load(&opened.store, crate::runtime::owner(), &spec, &deps).await?;
    for line in &outcome.lines {
        let _ = writeln!(out, "agentic: {line}");
    }
    Ok(outcome)
}
