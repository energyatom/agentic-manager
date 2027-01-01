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
//!
//! Story 12.1 adds `test <id>` (a load's checks and requests, nothing
//! stored), `list` and `status <id>` (read-only, no lock, no request), and
//! the load of an http-reader Source ([`crate::web_sources`]).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::{LoadLimits, PageConnector, ProjectIdentity, SourceSpec, Terminal};
use am_engine::sources::StopMark;
use am_store::HolderRole;

use crate::extract::IsolatedCommand;
use crate::runtime::{OpenRequest, Places};

/// The command's entry (its redacting writers live in `cli.rs`).
pub use crate::cli::{sources, sources_since};

pub const SOURCES_USAGE: &str = "usage: agentic sources load <source-id> [--retry-held] [--project <folder>] | agentic sources test <source-id> | agentic sources list | agentic sources status <source-id>";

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
    /// Makes the egress client of a Source that reads the web.
    pub egress: crate::cli::RunEgress,
}

/// The moment `agentic sources <args>` was asked for (story 12.2, DR-538),
/// read from the project's database with no lock: `main` takes it before the
/// parser's self-test, which comes before the project is opened. Nothing is
/// read, and there is none, for a command that is no load or test, and away
/// from an interactive terminal (which refuses both).
pub fn stop_mark(args: &[String], places: &Places, terminal: &dyn Terminal) -> Asked {
    let asks = matches!(args.first().map(String::as_str), Some("load" | "test"));
    if !asks || !terminal.interactive() {
        return Ok(None);
    }
    let words: Vec<String> = args[1..]
        .iter()
        .filter(|a| *a != RETRY_HELD)
        .cloned()
        .collect();
    let Ok((_, project)) = crate::run::parse(&words) else {
        return Ok(None);
    };
    let db = match crate::runtime::find_runtime(places, &project) {
        Ok(layout) => layout.state_db(),
        Err(_) => return Ok(None),
    };
    if !db.is_file() {
        return Ok(None);
    }
    let reader = am_store::Reader::open(&db).map_err(|e| e.to_string())?;
    StopMark::read(&reader).map(Some)
}

/// What [`stop_mark`] found. `None`: the project was never opened on this
/// Mac, so there was nothing to stop; the mark is then taken once it is
/// open. An error (a database that is there and cannot be read) refuses the
/// load or the test: a stop pressed meanwhile could be missed.
pub type Asked = Result<Option<StopMark>, String>;

/// The mark asked for, or now.
fn mark_or_now(asked: Asked, store: &am_store::Store, not_done: &str) -> Result<StopMark, String> {
    asked
        .and_then(|mark| mark.map_or_else(|| StopMark::now(store), Ok))
        .map_err(|e| {
            format!("whether Stop everything is pressed meanwhile cannot be told: {e}. {not_done}")
        })
}

/// How a load ended, as the command says it.
pub(crate) struct Ended {
    pub(crate) run_id: String,
    pub(crate) status: String,
    pub(crate) counts: String,
    /// What to say of a load that failed.
    pub(crate) failed: &'static str,
}

/// A project opened by its owner for one command.
struct OpenedByOwner {
    opened: crate::runtime::Opened,
    root: PathBuf,
    snapshot: am_config::ConfigSnapshot,
    mark: StopMark,
}

/// The checks before `role` (a load or a test) of Source `id` reads
/// anything; see the module's list. `not_done` says what did not happen.
/// Once the project is open, `agentic stop` can name it and ask it to stop
/// (story 12.31).
fn open_by_owner(
    (role, id): (HolderRole, &str),
    project: &Path,
    released: &str,
    not_done: &str,
    (ctx, asked): (&SourcesContext, Asked),
    out: &mut dyn Write,
) -> Result<OpenedByOwner, String> {
    let verb = role.as_str();
    if !ctx.terminal.interactive() {
        return Err(format!(
            "`agentic sources {verb}` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because a {verb} is your decision. {not_done} and the project was not opened;{released} run the command yourself in a terminal"
        ));
    }
    if !project.is_dir() {
        return Err(format!(
            "the project folder {} does not exist. {not_done}",
            project.display()
        ));
    }
    let found = am_config::owner_children(project);
    if !found.enabled.is_empty() || !found.broken.is_empty() {
        return Err(format!(
            "`agentic sources {verb}` does not run from the command line while the project enables, or may enable, a program that runs as you ({}). {not_done}; remove or disable it first, or run {}",
            found.words().unwrap_or_else(|| found.broken.join(", ")),
            am_domain::shell::agentic("validate", "", project, "")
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
            "cannot open the project {}: {e}. {not_done}",
            project.display()
        )
    })?;
    let mark = mark_or_now(asked, &opened.store, not_done)?;
    crate::stop_watch::watch_a_load(&opened.layout, role, id);
    for line in &opened.lines {
        let _ = writeln!(out, "agentic: project {}: {line}", project.display());
    }
    let root = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let snapshot =
        crate::run::held_snapshot_of(&ctx.places, &root, project, &opened.store, not_done)?;
    Ok(OpenedByOwner {
        opened,
        root,
        snapshot,
        mark,
    })
}

fn source_of<'a>(
    snapshot: &'a am_config::ConfigSnapshot,
    id: &str,
    not_done: &str,
) -> Result<&'a am_config::Source, String> {
    snapshot.sources().get(id).ok_or_else(|| {
        format!("the project has no Source `{id}` (no sources/{id}.yaml). {not_done}")
    })
}

pub(crate) async fn load(
    id: &str,
    project: &Path,
    retry_held: bool,
    ctx: SourcesContext,
    mark: Asked,
    out: &mut dyn Write,
) -> Result<Ended, String> {
    let released = if retry_held {
        " Nothing held was released."
    } else {
        ""
    };
    let what = (HolderRole::Load, id);
    let OpenedByOwner {
        opened,
        root,
        snapshot,
        mark,
    } = open_by_owner(what, project, released, NOT_LOADED, (&ctx, mark), out)?;
    let source = source_of(&snapshot, id, NOT_LOADED)?;
    am_engine::sources::end_interrupted_loads(&opened.store)
        .map_err(|e| format!("{e}. {NOT_LOADED}"))?;
    if source.source_type == am_connectors::HttpReader::KIND {
        if retry_held {
            return Err(format!(
                "Source {id} reads web pages and holds no file. {NOT_LOADED}"
            ));
        }
        let say = |e: String| format!("{e}. {NOT_LOADED}");
        let paid = crate::web_sources::paid_service(&ctx.places, &snapshot, source).map_err(say)?;
        let (plan, connector) = web_source(&snapshot, source, &root, &opened, &ctx).map_err(say)?;
        let begun = am_engine::web_load::begin_load(
            &opened.store,
            crate::runtime::owner(),
            &plan.spec,
            mark,
        )?;
        let outcome = am_engine::web_load::finish_load(
            &opened.store,
            begun,
            &plan.spec,
            connector,
            &plan.target,
            paid.as_ref(),
        )
        .await?;
        for line in crate::web_sources::report_lines(&outcome.pages) {
            let _ = writeln!(out, "agentic: {line}");
        }
        return Ok(Ended {
            counts: format!(
                "{}{}",
                am_engine::web_load::PageCounts::of(&outcome.pages).words(),
                match &outcome.stopped {
                    None => String::new(),
                    Some(stopped) => format!(
                        "; {} pages left. {stopped}; the next load goes on with them",
                        outcome.left
                    ),
                }
            ),
            run_id: outcome.run_id,
            status: outcome.status,
            failed: if outcome.ask.is_some() {
                "the load stopped at a cap on spend; its Budget ask in the Inbox says which"
            } else {
                "the load could not read every page; its Failure item names each and why"
            },
        });
    }
    let spec = spec_of(source);
    // First, so that nothing is released when the load cannot start.
    let deps = deps_of(&opened.layout, id, &ctx.extract)?;
    if retry_held {
        release_held(&opened.store, id, &deps, out)?;
    }
    let outcome =
        am_engine::sources::run_load(&opened.store, crate::runtime::owner(), &spec, &deps, mark)
            .await?;
    for line in &outcome.lines {
        let _ = writeln!(out, "agentic: {line}");
    }
    Ok(Ended {
        counts: format!(
            "{} loaded, {} skipped, {} failed, {} left for later",
            outcome.loaded, outcome.skipped, outcome.failed, outcome.left
        ),
        run_id: outcome.run_id,
        status: outcome.status,
        failed: "the load left files in the drop folder; its Failure item names each and why",
    })
}

fn web_source(
    snapshot: &am_config::ConfigSnapshot,
    source: &am_config::Source,
    root: &Path,
    opened: &crate::runtime::Opened,
    ctx: &SourcesContext,
) -> Result<(crate::web_sources::WebPlan, Arc<dyn PageConnector>), String> {
    let plan = crate::web_sources::plan(snapshot, source)?;
    let connector = crate::web_sources::connector(
        &plan,
        root,
        opened.store.writer(),
        crate::web_sources::Net {
            places: &ctx.places,
            egress: &ctx.egress,
            hosts: crate::web_sources::hosts(&ctx.places),
            extract: &ctx.extract,
        },
    )?;
    Ok((plan, connector))
}

/// `agentic sources test <id>` (story 12.1): what a load would take now.
/// It stores no row, record or run; each request is audited.
pub(crate) async fn test(
    id: &str,
    project: &Path,
    ctx: SourcesContext,
    mark: Asked,
    out: &mut dyn Write,
) -> Result<bool, String> {
    const NOT_READ: &str = "Nothing was read";
    let what = (HolderRole::Test, id);
    let OpenedByOwner {
        opened,
        root,
        snapshot,
        mark,
    } = open_by_owner(what, project, "", NOT_READ, (&ctx, mark), out)?;
    let source = source_of(&snapshot, id, NOT_READ)?;
    if source.source_type != am_connectors::HttpReader::KIND {
        return Err(format!(
            "Source {id} is a {} Source; only an http-reader Source can be tested. {NOT_READ}",
            source.source_type
        ));
    }
    let (plan, connector) = crate::web_sources::test_is_free(&ctx.places, &snapshot, source)
        .and_then(|()| web_source(&snapshot, source, &root, &opened, &ctx))
        .map_err(|e| format!("{e}. {NOT_READ}"))?;
    let tested = am_engine::web_load::test_page(&opened.store, &plan.spec, &connector, mark)
        .await
        .map_err(|e| format!("{e}. Nothing was stored"))?
        .ok_or_else(|| format!("Source {id} names no page. {NOT_READ}"))?;
    for line in crate::web_sources::test_lines(&tested) {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "test of Source {id}: nothing was stored");
    Ok(tested.page.outcome != "failed")
}

/// The project's Sources and its database, read with no lock; no database
/// before the project was first opened.
fn read_only(
    places: &Places,
    project: &Path,
) -> Result<(am_config::ConfigSnapshot, Option<am_store::Reader>), String> {
    let snapshot = crate::run::snapshot_of(places, project, project, "Nothing was shown")?;
    let opened = crate::runtime::find_runtime(places, project)
        .is_ok_and(|layout| layout.state_db().is_file());
    let reader = if opened {
        let db = crate::lineage::database(places, project)?;
        Some(am_store::Reader::open(&db).map_err(|e| e.to_string())?)
    } else {
        None
    };
    Ok((snapshot, reader))
}

/// `agentic sources list` (story 12.1).
pub(crate) fn list(project: &Path, places: &Places, out: &mut dyn Write) -> Result<(), String> {
    let (snapshot, reader) = read_only(places, project)?;
    let sources = crate::web_sources::listed(&snapshot, reader.as_ref())?;
    if sources.is_empty() {
        let _ = writeln!(out, "no Sources");
    }
    for s in sources {
        let _ = writeln!(out, "{}", head(&s));
        let _ = writeln!(out, "  {}", loaded_words(s.last_load.as_ref()));
    }
    Ok(())
}

/// `agentic sources status <id>` (story 12.1): the last load, with its
/// ingest report.
pub(crate) fn status(
    id: &str,
    project: &Path,
    places: &Places,
    out: &mut dyn Write,
) -> Result<(), String> {
    let (snapshot, reader) = read_only(places, project)?;
    source_of(&snapshot, id, "Nothing was shown")?;
    let sources = crate::web_sources::listed(&snapshot, reader.as_ref())?;
    for s in sources.iter().filter(|s| s.id == id) {
        let _ = writeln!(out, "{}", head(s));
        let _ = writeln!(out, "  {}", loaded_words(s.last_load.as_ref()));
        if let (Some(reader), Some(last)) = (&reader, &s.last_load) {
            let pages = reader.load_pages(&last.run_id).map_err(|e| e.to_string())?;
            for line in crate::web_sources::report_lines(&pages) {
                let _ = writeln!(out, "  {line}");
            }
        }
    }
    Ok(())
}

fn head(s: &am_api::SourceDto) -> String {
    let mut words = format!("{}  {}  owner seat {}", s.id, s.connector, s.owner_seat);
    if let Some(table) = &s.table {
        words.push_str(&format!("  table {table}"));
    }
    if let Some(date) = &s.terms_checked {
        words.push_str(&format!("  terms checked {date}"));
    }
    words
}

fn loaded_words(last: Option<&am_api::LastLoadDto>) -> String {
    let Some(l) = last else {
        return "never loaded".into();
    };
    let when = match &l.finished_at {
        Some(at) => format!("finished {at}"),
        None => format!("started {}", l.started_at),
    };
    let mut words = format!(
        "last load {} {}, {when}: {} loaded, {} skipped, {} failed, {} left",
        l.run_id,
        l.status,
        l.loaded,
        l.skipped,
        l.failed,
        l.left.map_or("an unknown number".into(), |n| n.to_string())
    );
    if let Some(stopped) = &l.stopped {
        words.push_str(&format!(". {stopped}"));
    }
    if let Some(r) = &l.rows {
        words.push_str(&format!(
            "; rows: {} new, {} changed, {} unchanged, {} duplicate, {} rejected",
            r.new, r.changed, r.unchanged, r.duplicate, r.rejected
        ));
    }
    words
}

/// Story 4.32 (owner, 2026-12-14, PR 184): releases every file of Source
/// `id` held after [`am_store::START_FAILURES_MAX`] start failures, as the
/// person, in one audited write; each released file gets that many more
/// starts. 4.7's counts are kept as they are. Its audit entry names the file
/// by the project's keyed hash (story 5.55), made from the file as it lies in
/// the drop folder; a held file that is gone has none.
fn release_held(
    store: &am_store::Store,
    id: &str,
    deps: &am_engine::sources::LoadDeps,
    out: &mut dyn Write,
) -> Result<(), String> {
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
    let not_released =
        |e: String| format!("the held files could not be released: {e}. {NOT_LOADED}");
    let waiting = deps.connector.acquire().map_err(not_released)?.items;
    let mut contents = BTreeMap::new();
    for item in waiting {
        if held.iter().any(|h| h.sha256 == item.sha256) {
            let content = deps.content_tag(&item).map_err(not_released)?;
            contents.insert(item.sha256, content);
        }
    }
    store
        .writer()
        .exec(
            crate::runtime::owner(),
            am_store::WriteCommand::Load(am_store::LoadCommand::ReleaseHeld {
                source_id: id.to_string(),
                contents,
            }),
        )
        .map_err(|e| not_released(e.to_string()))?;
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
/// folder>)`, or the Doctor's refusal when there is none. The project's key
/// for the audit log's hashes (story 5.55) is opened here, before anything is
/// claimed: without it no load starts.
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
    let key = am_store::audit_key::AuditKey::open(layout).map_err(|e| {
        format!("the project's key for its audit log could not be used: {e}. {NOT_LOADED}")
    })?;
    Ok(am_engine::sources::LoadDeps {
        connector,
        extract,
        key,
    })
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
        if !retry {
            out.untried.push(item.sha256.clone());
        }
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
    /// Review round 2 (findings 1, 2): those of them never tried (or a load
    /// stopped before taking them), so a load may take them now. A file that
    /// a load could not read before its claim is among them too: only that
    /// load's outcome names it (story 5.55).
    pub(crate) untried: Vec<String>,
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
        let reader = self.store.reader().map_err(|e| e.to_string())?;
        // Story 12.1: a Source of pages has no drop folder.
        if source.source_type == am_connectors::HttpReader::KIND {
            return Ok(Some(am_api::SourceStatusDto {
                source: id.to_string(),
                files_waiting: 0,
                too_large: 0,
                held: Vec::new(),
                leftovers: Vec::new(),
                last_load: crate::web_sources::last_load(&reader, id)?,
            }));
        }
        if source.source_type != am_connectors::LocalRepository::KIND {
            return Ok(None);
        }
        let connector = am_connectors::LocalRepository::new(&self.layout, id);
        let held = reader
            .held_files(id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|h| h.sha256)
            .collect();
        let last_load = crate::web_sources::last_load(&reader, id)?;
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
