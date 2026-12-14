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

pub const SOURCES_USAGE: &str =
    "usage: agentic sources load <source-id> [--retry-held] [--project <folder>]";

/// Story 4.32: the flag that releases the Source's held files before the
/// load (a person's decision, on an interactive terminal only).
pub const RETRY_HELD: &str = "--retry-held";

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
    retry_held: bool,
    ctx: SourcesContext,
    out: &mut dyn Write,
) -> Result<am_engine::sources::LoadOutcome, String> {
    if !ctx.terminal.interactive() {
        let released = if retry_held {
            " Nothing held was released."
        } else {
            ""
        };
        return Err(format!(
            "`agentic sources load` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because a load is your decision. {NOT_LOADED} and the project was not opened;{released} run the command yourself in a terminal"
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
    let spec = spec_of(source);
    am_engine::sources::end_interrupted_loads(&opened.store)
        .map_err(|e| format!("{e}. {NOT_LOADED}"))?;
    if retry_held {
        release_held(&opened.store, id, out)?;
    }
    let deps = deps_of(&opened.layout, id, &ctx.extract)?;
    let outcome =
        am_engine::sources::run_load(&opened.store, crate::runtime::owner(), &spec, &deps).await?;
    for line in &outcome.lines {
        let _ = writeln!(out, "agentic: {line}");
    }
    Ok(outcome)
}

/// Story 4.32 (owner, 2026-12-14, PR 184): releases every file of Source
/// `id` held after [`am_store::START_FAILURES_MAX`] start failures, as the
/// person, in one audited write; each released file gets that many more
/// starts. 4.7's counts are kept as they are.
fn release_held(store: &am_store::Store, id: &str, out: &mut dyn Write) -> Result<(), String> {
    let held = store
        .reader()
        .and_then(|r| r.held_files(id))
        .map_err(|e| format!("{e}. {NOT_LOADED}"))?;
    if held.is_empty() {
        let _ = writeln!(
            out,
            "agentic: no held file in Source `{id}`: nothing was released"
        );
        return Ok(());
    }
    store
        .writer()
        .exec(
            crate::runtime::owner(),
            am_store::WriteCommand::Load(am_store::LoadCommand::ReleaseHeld {
                source_id: id.to_string(),
            }),
        )
        .map_err(|e| format!("the held files could not be released: {e}. {NOT_LOADED}"))?;
    let n = held.len();
    let _ = writeln!(
        out,
        "agentic: released {n} held file{} of Source `{id}` (sha256 {}); each is tried at most {} more times",
        if n == 1 { "" } else { "s" },
        held.iter()
            .map(|h| format!("{}…", &h.sha256[..12]))
            .collect::<Vec<_>>()
            .join(", "),
        am_store::START_FAILURES_MAX
    );
    Ok(())
}

/// The engine's view of a Source (story 4.7): its connector, owner seat,
/// cleanup, output and limits from config.
pub(crate) fn spec_of(source: &am_config::Source) -> SourceSpec {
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
    SourceSpec {
        id: source.id.clone(),
        connector: source.source_type.clone(),
        owner_seat: source.owner_seat.clone(),
        cleanup: source.cleanup,
        table_output: matches!(source.output, am_config::SourceOutput::Table { .. }),
        limits,
    }
}

/// A load's connector and extractor for Source `id` (story 4.7): every
/// extractor built from the isolated command through `checked_for(<drop
/// folder>)`, or the Doctor's refusal when there is none.
pub(crate) fn deps_of(
    layout: &am_domain::RuntimeLayout,
    id: &str,
    extract: &Result<IsolatedCommand, String>,
) -> Result<am_engine::sources::LoadDeps, String> {
    let connector = Arc::new(am_connectors::LocalRepository::new(layout, id));
    let extract = match extract {
        Ok(isolated) => crate::extract::file_extract(isolated, &connector.drop_folder_made()?),
        Err(words) => crate::extract::refused_extract(words.clone()),
    };
    Ok(am_engine::sources::LoadDeps { connector, extract })
}

/// Story 4.32: how many files in Source `id`'s drop folder a load would
/// take now: listed (hashed) like a load lists them, whose content is
/// neither loaded nor failed for good, and not held.
/// Review round 1, item 3: a file over `max_bytes` (the Source's bytes a
/// load) can never be taken as it is, so it is not waiting; it is counted
/// as too large. Review round 2 (finding 3): told from its size, before it
/// is opened or hashed.
pub(crate) fn files_waiting(
    layout: &am_domain::RuntimeLayout,
    store: &am_store::Store,
    id: &str,
    max_bytes: u64,
) -> Result<Waiting, String> {
    use am_domain::{ClaimState, SourceState};
    let connector = am_connectors::LocalRepository::new(layout, id);
    let (found, too_large) = connector.acquire_up_to(max_bytes)?;
    let states = am_store::StoreSourceState::new(store);
    let mut out = Waiting {
        too_large,
        ..Waiting::default()
    };
    for item in &found.items {
        let (open, retry) = match states.claim_of(id, &item.sha256)? {
            None => (true, false),
            Some(ClaimState::Failed { retry, .. }) => (retry, retry),
            Some(ClaimState::Claimed { running, .. }) => (!running, false),
            Some(ClaimState::Loaded { .. }) => (false, false),
        };
        if !open || states.held(id, &item.sha256, &item.stamp)? {
            continue;
        }
        out.files.push(item.sha256.clone());
        out.retry |= retry;
        out.untried |= !retry;
    }
    out.files.sort();
    Ok(out)
}

/// The files of a drop folder a load would take now (their sha256,
/// sorted), whether one of them failed before for a cause outside it (to be
/// tried again), and how many are over the Source's bytes a load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) files: Vec<String>,
    pub(crate) retry: bool,
    /// Review round 2 (findings 1, 2): one of them was never tried (or a
    /// load stopped before taking it), so a load may take it now.
    pub(crate) untried: bool,
    pub(crate) too_large: u32,
}

/// Story 4.32 (AD-39): `GET /api/v1/sources/{id}/status` over the project:
/// its current config names the Source (a Local Repository), its drop
/// folder and store give the rest. File names are never given.
pub struct ProjectSourceStatus {
    places: Places,
    root: std::path::PathBuf,
    layout: am_domain::RuntimeLayout,
    store: am_store::Store,
}

impl ProjectSourceStatus {
    pub fn new(
        places: Places,
        root: std::path::PathBuf,
        layout: am_domain::RuntimeLayout,
        store: am_store::Store,
    ) -> ProjectSourceStatus {
        ProjectSourceStatus {
            places,
            root,
            layout,
            store,
        }
    }
}

impl am_server::SourceStatus for ProjectSourceStatus {
    fn status(&self, id: &str) -> Result<Option<am_api::SourceStatusDto>, String> {
        let snapshot = crate::run::snapshot_of(&self.places, &self.root, &self.root, "")?;
        let Some(source) = snapshot.sources().get(id) else {
            return Ok(None);
        };
        if source.source_type != am_connectors::LocalRepository::KIND {
            return Ok(None);
        }
        let connector = am_connectors::LocalRepository::new(&self.layout, id);
        let reader = self.store.reader().map_err(|e| e.to_string())?;
        let held = reader
            .held_files(id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|h| h.sha256)
            .collect();
        let last_load = reader
            .load_runs(id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .next_back()
            .map(|run| {
                let steps = reader.steps(&run.id).unwrap_or_default();
                let counts = steps
                    .iter()
                    .find(|s| s.step_key == am_store::LOAD_STEP)
                    .and_then(|s| s.output.as_deref())
                    .and_then(|o| serde_json::from_str::<serde_json::Value>(o).ok())
                    .unwrap_or_default();
                let n = |k: &str| {
                    counts
                        .get(k)
                        .and_then(serde_json::Value::as_u64)
                        .map_or(0, |v| u32::try_from(v).unwrap_or(u32::MAX))
                };
                am_api::LastLoadDto {
                    status: run.status.clone(),
                    started_at: run.created_at.clone(),
                    finished_at: run.finished_at.clone(),
                    loaded: n("loaded"),
                    skipped: n("skipped"),
                    failed: n("failed"),
                    left: n("left"),
                    run_id: run.id,
                }
            });
        let waiting = files_waiting(
            &self.layout,
            &self.store,
            id,
            spec_of(source).limits.max_bytes,
        )?;
        Ok(Some(am_api::SourceStatusDto {
            source: id.to_string(),
            files_waiting: u32::try_from(waiting.files.len()).unwrap_or(u32::MAX),
            too_large: waiting.too_large,
            held,
            leftovers: connector.leftovers()?,
            last_load,
        }))
    }
}
