//! The load runner (story 4.7, AD-39, AD-30, AD-10): one load run of a
//! Local Repository Source, through the pipeline's stages for records.
//!
//! - **acquire**: the connector lists and hashes the drop folder's files.
//! - **claim** (dedupe): each file's sha256 is claimed before the file is
//!   read; content loaded already, or failed already, is skipped and said.
//! - **extract**: text files (txt, md, csv, tsv, json) are decoded and a
//!   PDF's text layer read, each in the isolated extract child through the
//!   [`FileExtract`] port; every other file is kept whole as a file record.
//! - **load**: the record, its item and its claim commit in one writer
//!   transaction; the record is untrusted at rest.
//! - **cleanup**: only after that commit, the Source's `cleanup` (archive
//!   by default, delete, keep). A cleanup that fails raises a notice; the
//!   file is never loaded again.
//!
//! A file whose read, extract or commit fails stays in the drop folder,
//! and the load ends `failed` with one Failure item naming each such file
//! and why. A Source with a table output is refused ("table loads come
//! later", epic 12). The load calls no model and reads no table, document
//! or prompt.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use am_domain::{
    Acquired, Actor, ClaimState, CleanupDone, CleanupPolicy, Connector, ExtractAs, FileExtract,
    Fire, KeptCopy, SourceSpec, SourceState,
};
use am_store::audit_key::{AuditKey, ContentTag, ContentTagger};
use am_store::{
    LoadCommand, LoadFailure, NewSourceRecord, Reader, START_FAILURES_MAX, Store, WriteCommand,
};
use serde_json::json;

/// The largest file a load decodes as text or reads a PDF's text layer
/// from (the extract child's own input limit, AD-30).
pub const PARSE_MAX: u64 = 32 * 1024 * 1024;

/// What a load runs with.
pub struct LoadDeps {
    pub connector: Arc<dyn Connector>,
    pub extract: Arc<dyn FileExtract>,
    /// The project's key, under which the audit log names a file's content
    /// (story 5.55, DR-603).
    pub key: AuditKey,
}

impl LoadDeps {
    /// The audit log's hash of `item`'s content, read from its file, which
    /// must still be the one listed.
    pub fn content_tag(&self, item: &Acquired) -> Result<ContentTag, String> {
        tagged(self.connector.as_ref(), item, self.key.content_tagger())
    }
}

fn tagged(
    connector: &dyn Connector,
    item: &Acquired,
    mut tagger: ContentTagger,
) -> Result<ContentTag, String> {
    connector.read_into(item, &mut tagger)?;
    Ok(tagger.finish())
}

/// [`LoadDeps::content_tag`], off the async workers.
async fn tag_of(deps: &LoadDeps, item: &Acquired) -> Result<ContentTag, String> {
    let (connector, item) = (deps.connector.clone(), item.clone());
    let tagger = deps.key.content_tagger();
    blocking(move || tagged(connector.as_ref(), &item, tagger)).await
}

/// How a load ended, with one line per file for the person who ran it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadOutcome {
    pub run_id: String,
    /// `succeeded` or `failed`.
    pub status: String,
    pub lines: Vec<String>,
    pub loaded: u32,
    pub skipped: u32,
    pub failed: u32,
    /// Files not claimed now (links, files still being written, past a
    /// limit): left for a later load or for the owner.
    pub left: u32,
    /// The sha256 of each file counted in `failed` that could not be read
    /// before its claim, so has none: the drop folder's watch waits before
    /// it tries them again (story 5.55). Never printed or stored.
    pub unread: Vec<String>,
}

pub(crate) fn system() -> Actor {
    Actor::System {
        component: "loader".into(),
    }
}

/// Ends the load runs a process that is gone left running (story 4.7: a
/// kill between claim and commit). Call it once a process holds the
/// project, before its first load.
pub fn end_interrupted_loads(store: &Store) -> Result<(), String> {
    let running = store
        .reader()
        .and_then(|r| r.running_loads())
        .map_err(|e| e.to_string())?;
    if running == 0 {
        return Ok(());
    }
    store
        .writer()
        .exec(system(), WriteCommand::Load(LoadCommand::EndInterrupted))
        .map_err(|e| e.to_string())
}

/// How a dropped file is stored, by its name's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Pdf,
    File,
}

fn kind_of(name: &str) -> (Kind, &'static str) {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "txt" => (Kind::Text, "text/plain"),
        "md" => (Kind::Text, "text/markdown"),
        "csv" => (Kind::Text, "text/csv"),
        "tsv" => (Kind::Text, "text/tab-separated-values"),
        "json" => (Kind::Text, "application/json"),
        "pdf" => (Kind::Pdf, "application/pdf"),
        "png" => (Kind::File, "image/png"),
        "jpg" | "jpeg" => (Kind::File, "image/jpeg"),
        "gif" => (Kind::File, "image/gif"),
        "webp" => (Kind::File, "image/webp"),
        "docx" => (
            Kind::File,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        "xlsx" => (
            Kind::File,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        "pptx" => (
            Kind::File,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        _ => (Kind::File, "application/octet-stream"),
    }
}

/// Runs `f` (file work) off the async workers.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("the file work stopped ({e})"))?
}

/// Reads, extracts and copies one claimed file into its record (and the
/// copy it made, to forget if the commit fails).
/// Why a file was not stored, and whether the cause was outside the file
/// (so the next load claims its content again), and whether the parser
/// failed to start on it (counted by the store).
type Refused = (String, bool, bool);

/// A failure outside the file: a read, a copy or the store.
fn outside(why: String) -> Refused {
    (why, true, false)
}

async fn record_of(
    spec: &SourceSpec,
    deps: &LoadDeps,
    item: &Acquired,
) -> Result<(NewSourceRecord, Option<KeptCopy>), Refused> {
    let (how, media) = kind_of(&item.name);
    let label = format!("source:{}/{}@{}", spec.id, item.name, item.sha256);
    let mut record = NewSourceRecord {
        id: am_store::new_id(),
        source_id: spec.id.clone(),
        connector: spec.connector.clone(),
        kind: "file".into(),
        file_name: item.name.clone(),
        sha256: item.sha256.clone(),
        size: item.size,
        media_type: media.into(),
        text: None,
        notice: None,
        record_path: None,
    };
    let read = |deps: &LoadDeps| {
        let connector = deps.connector.clone();
        let item = item.clone();
        blocking(move || connector.read(&item, PARSE_MAX))
    };
    // A file over the parse limit is refused for its size, not for a cause
    // outside it: it is not tried again as it is.
    if matches!(how, Kind::Text | Kind::Pdf) && item.size > PARSE_MAX {
        return Err((
            format!(
                "it is {} bytes, over the {PARSE_MAX}-byte limit for parsing",
                item.size
            ),
            false,
            false,
        ));
    }
    match how {
        Kind::Text => {
            let bytes = read(deps).await.map_err(outside)?;
            let got = deps
                .extract
                .extract(ExtractAs::Text, label, bytes)
                .await
                .map_err(|r| (r.words, r.retry, r.start_failed))?;
            record.kind = "text".into();
            record.text = Some(
                got.text
                    .ok_or_else(|| ("the parser gave no text for it".to_string(), false, false))?,
            );
            record.notice = got.notice;
            Ok((record, None))
        }
        Kind::Pdf | Kind::File => {
            let connector = deps.connector.clone();
            let it = item.clone();
            let copy = blocking(move || connector.keep_copy(&it))
                .await
                .map_err(outside)?;
            record.record_path = Some(copy.path.clone());
            if how == Kind::Pdf {
                let parsed = match read(deps).await {
                    Ok(bytes) => deps
                        .extract
                        .extract(ExtractAs::PdfText, label, bytes)
                        .await
                        .map_err(|r| (r.words, r.retry, r.start_failed)),
                    Err(e) => Err(outside(e)),
                };
                match parsed {
                    Ok(got) => {
                        record.text = got.text;
                        record.notice = got.notice;
                    }
                    Err(why) => {
                        let _ = deps.connector.forget_copy(&copy);
                        return Err(why);
                    }
                }
            }
            Ok((record, Some(copy)))
        }
    }
}

/// Whether `item` is the very file a committed load stored: its name,
/// device, inode and mtime.
fn is_the_loaded(c: &am_domain::LoadedCleanup, item: &Acquired) -> bool {
    c.file_name == item.name
        && c.dev == item.stamp.dev
        && c.ino == item.stamp.ino
        && c.modified_ns == i128::from(item.stamp.mtime_key())
}

/// The cleanup `policy` of `item`, after its load committed; a failure is
/// said and raises a notice, and the cleanup is recorded as run.
async fn cleanup(
    spec: &SourceSpec,
    deps: &LoadDeps,
    (item, content): (&Acquired, ContentTag),
    policy: CleanupPolicy,
    exec: &(dyn Fn(LoadCommand) -> Result<(), am_store::StoreError> + Sync),
    out: &mut LoadOutcome,
) {
    let run_id = out.run_id.clone();
    let name = &item.name;
    let connector = deps.connector.clone();
    let it = item.clone();
    let done = blocking(move || connector.cleanup(&it, policy)).await;
    let left = !matches!(done, Ok(CleanupDone::Archived(_) | CleanupDone::Deleted));
    match done {
        Ok(CleanupDone::Archived(to)) => out.lines.push(format!(
            "{name}: moved to the Source's archive folder as {to}"
        )),
        Ok(CleanupDone::Deleted) => out.lines.push(format!("{name}: deleted")),
        Ok(CleanupDone::Kept) => {}
        Err(why) => {
            out.lines
                .push(format!("{name}: left in the drop folder: {why}"));
            if let Err(e) = exec(LoadCommand::CleanupFailed {
                source_id: spec.id.clone(),
                file_name: name.clone(),
                why,
            }) {
                out.lines
                    .push(format!("{name}: the cleanup notice was not raised: {e}"));
            }
        }
    }
    if let Err(e) = exec(LoadCommand::CleanupRan {
        run_id: run_id.to_string(),
        source_id: spec.id.clone(),
        sha256: item.sha256.clone(),
        content,
        left,
    }) {
        out.lines
            .push(format!("{name}: the cleanup was not recorded: {e}"));
    }
}

/// The moment a load or a test was asked for (story 12.2, DR-538): Stop
/// everything pressed after it ends the load or the test, also while its
/// checks still run. One that held before does not: a person asked for the
/// load since (AD-20). Take it before the first check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopMark {
    audit: i64,
    told: u64,
}

/// How often this process was told to stop its loads.
static TOLD: AtomicU64 = AtomicU64::new(0);

/// Ends every load and test this process carries on or gets ready, as Stop
/// everything does (AD-20), also when its flag could not be written. One
/// asked for later runs.
pub fn stop_loads() {
    TOLD.fetch_add(1, Ordering::SeqCst);
}

impl StopMark {
    pub fn now(store: &Store) -> Result<StopMark, String> {
        let reader = store.reader().map_err(|e| e.to_string())?;
        StopMark::read(&reader)
    }

    /// The same, for a caller that has not opened the project.
    pub fn read(reader: &Reader) -> Result<StopMark, String> {
        let told = TOLD.load(Ordering::SeqCst);
        let audit = reader.audit_mark().map_err(|e| e.to_string())?;
        Ok(StopMark { audit, told })
    }

    /// Why nothing may go on; `None` while it may.
    pub(crate) fn stopped(self, store: &Store) -> Option<String> {
        const PRESSED: &str = "Stop everything was pressed";
        if TOLD.load(Ordering::SeqCst) != self.told {
            return Some(PRESSED.into());
        }
        match store.reader().and_then(|r| r.stopped_since(self.audit)) {
            Ok(false) => None,
            Ok(true) => Some(PRESSED.into()),
            Err(e) => Some(format!(
                "Whether Stop everything was pressed cannot be read: {e}"
            )),
        }
    }
}

/// The load runs this process carries on now.
static CARRIED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Keeps its run in [`CARRIED`] while it lives.
pub(crate) struct Carried(String);

impl Carried {
    fn new(run_id: &str) -> Carried {
        carried().insert(run_id.to_string());
        Carried(run_id.to_string())
    }
}

impl Drop for Carried {
    fn drop(&mut self) {
        carried().remove(&self.0);
    }
}

fn carried() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    CARRIED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A load run that has started.
pub struct Begun {
    pub run_id: String,
    pub(crate) step_run_id: String,
    pub(crate) mark: StopMark,
    /// Let go of only once the run's end is written, or could not be.
    pub(crate) carried: Carried,
}

/// Ends a load of Source `id` that nothing carries on (DR-531): its own end
/// could not be written, and left `running` it would refuse every later
/// load. This process holds the project, so no other process has one.
fn end_left(store: &Store, id: &str) -> Result<(), String> {
    let running = || {
        store
            .reader()
            .and_then(|r| r.running_load_of(id))
            .map_err(|e| e.to_string())
    };
    let Some(run_id) = running()?.filter(|run| !carried().contains(run)) else {
        return Ok(());
    };
    // One that ended since the first look is let go of only after its end was
    // written, so a second look tells it from one that was left.
    if running()?.as_ref() != Some(&run_id) {
        return Ok(());
    }
    tracing::warn!("load {run_id} of Source {id} broke off without an end; it is ended now");
    store
        .writer()
        .exec(
            system(),
            WriteCommand::Load(LoadCommand::EndLeft { run_id }),
        )
        .map_err(|e| format!("an earlier load of Source {id} could not be ended: {e}"))
}

/// Who starts a load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadStart {
    /// A person, or the app for a file that waits.
    By(Actor),
    /// The Source's schedule (story 12.26, AD-18), whose fire is recorded
    /// with the load's start (story 12.29).
    Schedule(Fire),
}

impl LoadStart {
    fn actor(&self) -> Actor {
        match self {
            LoadStart::By(actor) => actor.clone(),
            LoadStart::Schedule(_) => Actor::System {
                component: "scheduler".into(),
            },
        }
    }

    /// The loads of Source `id` that count towards its limit a day.
    fn loads_today(&self, reader: &Reader, id: &str) -> Result<u32, am_store::StoreError> {
        match self {
            LoadStart::By(_) => {
                let since = am_store::now() - jiff::SignedDuration::from_hours(24);
                reader.loads_since(id, &am_store::ts(since))
            }
            LoadStart::Schedule(fire) => reader.loads_since_by_fire(id, &fire.day_from),
        }
    }

    fn command(&self, run_id: String, step_run_id: String, source_id: String) -> LoadCommand {
        match self {
            LoadStart::By(actor) => LoadCommand::Begin {
                run_id,
                step_run_id,
                source_id,
                origin: match actor {
                    Actor::Human { .. } => "manual".into(),
                    _ => "trigger".into(),
                },
            },
            LoadStart::Schedule(fire) => LoadCommand::BeginScheduled {
                run_id,
                step_run_id,
                source_id,
                fire: fire.clone(),
            },
        }
    }
}

impl From<Actor> for LoadStart {
    fn from(by: Actor) -> LoadStart {
        LoadStart::By(by)
    }
}

/// Why a load did not start: nothing was written or asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotStarted {
    pub cause: NotStartedCause,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStartedCause {
    /// Stop everything holds, or was pressed since the load was asked for.
    Stopped,
    DailyLimit,
    /// The Source's schedule, which asked for it, is paused.
    NotActive,
    /// Another load of the Source runs.
    Busy {
        run_id: String,
    },
    Other,
}

impl NotStarted {
    fn because(cause: NotStartedCause, words: String) -> NotStarted {
        NotStarted { cause, words }
    }
}

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl From<String> for NotStarted {
    fn from(words: String) -> NotStarted {
        NotStarted::because(NotStartedCause::Other, words)
    }
}

impl From<NotStarted> for String {
    fn from(not: NotStarted) -> String {
        not.words
    }
}

/// Why the writer refused `start` a load of Source `id`, read after it did.
fn refused_because(store: &Store, id: &str, start: &LoadStart) -> NotStartedCause {
    let Ok(reader) = store.reader() else {
        return NotStartedCause::Other;
    };
    let a_persons = matches!(start, LoadStart::By(Actor::Human { .. }));
    if !a_persons && matches!(reader.global_stop(), Ok(Some(_))) {
        return NotStartedCause::Stopped;
    }
    // One paused, and also resumed since: then the fire is behind its next.
    if let LoadStart::Schedule(fire) = start
        && matches!(reader.fire_is_due(id, &fire.scheduled_for), Ok(false))
    {
        return NotStartedCause::NotActive;
    }
    match reader.running_load_of(id) {
        Ok(Some(run_id)) => NotStartedCause::Busy { run_id },
        _ => NotStartedCause::Other,
    }
}

/// Starts a load run of `spec`, within its loads a day, unless Stop
/// everything was pressed since `mark`.
pub(crate) fn begin(
    store: &Store,
    start: LoadStart,
    spec: &SourceSpec,
    mark: StopMark,
) -> Result<Begun, NotStarted> {
    let id = &spec.id;
    if let Some(why) = mark.stopped(store) {
        return Err(NotStarted::because(
            NotStartedCause::Stopped,
            format!("{why}; nothing was loaded"),
        ));
    }
    end_left(store, id)?;
    if let Some(max) = spec.limits.max_loads_per_day {
        let n = store
            .reader()
            .and_then(|r| start.loads_today(&r, id))
            .map_err(|e| e.to_string())?;
        if n >= max {
            return Err(NotStarted::because(
                NotStartedCause::DailyLimit,
                format!(
                    "Source {id} has started {n} loads in the last 24 hours, its limit of {max} a day; nothing was loaded"
                ),
            ));
        }
    }
    let run_id = am_store::new_id();
    let begun = Begun {
        // Before the run is written, so that no other load takes it for one
        // that was left.
        carried: Carried::new(&run_id),
        run_id,
        step_run_id: am_store::new_id(),
        mark,
    };
    let command = start.command(begun.run_id.clone(), begun.step_run_id.clone(), id.clone());
    store
        .writer()
        .exec(start.actor(), WriteCommand::Load(command))
        .map_err(|e| {
            NotStarted::because(
                refused_because(store, id, &start),
                format!("the load of Source {id} did not start: {e}"),
            )
        })?;
    Ok(begun)
}

/// One load of `spec` by `by` (a person's `agentic sources load`, or the
/// app for a trigger). Stop everything pressed after `mark` leaves the files
/// not started yet where they are.
pub async fn run_load(
    store: &Store,
    by: Actor,
    spec: &SourceSpec,
    deps: &LoadDeps,
    mark: StopMark,
) -> Result<LoadOutcome, String> {
    let begun = begin_files(store, by.into(), spec, deps, mark)?;
    finish_files(store, begun, spec, deps).await
}

/// Starts a load of the drop folder of `spec`, asked for at `mark`;
/// [`finish_files`] loads its files (story 12.26).
pub fn begin_files(
    store: &Store,
    start: LoadStart,
    spec: &SourceSpec,
    deps: &LoadDeps,
    mark: StopMark,
) -> Result<Begun, NotStarted> {
    let id = &spec.id;
    if spec.table_output {
        return Err(format!(
            "Source {id} writes to a table, and table loads come later (epic 12); nothing was loaded"
        )
        .into());
    }
    if spec.connector != "local-repository" || deps.connector.kind() != spec.connector {
        return Err(format!(
            "Source {id} is a {} Source; only local-repository and http-reader Sources load in this version, so nothing was loaded",
            spec.connector
        )
        .into());
    }
    begin(store, start, spec, mark)
}

/// Loads the files of a load that has started, and ends it.
pub async fn finish_files(
    store: &Store,
    begun: Begun,
    spec: &SourceSpec,
    deps: &LoadDeps,
) -> Result<LoadOutcome, String> {
    let id = &spec.id;
    let states = am_store::StoreSourceState::new(store);
    let Begun {
        run_id,
        step_run_id,
        mark,
        carried: _carried,
    } = begun;
    let w = store.writer();
    let exec = |cmd: LoadCommand| w.exec(system(), WriteCommand::Load(cmd));

    let mut out = LoadOutcome {
        run_id: run_id.clone(),
        status: String::new(),
        lines: Vec::new(),
        loaded: 0,
        skipped: 0,
        failed: 0,
        left: 0,
        unread: Vec::new(),
    };
    let mut failures: Vec<(String, String)> = Vec::new();
    let connector = deps.connector.clone();
    let found = match blocking(move || connector.acquire()).await {
        Ok(found) => found,
        Err(why) => {
            failures.push(("(the drop folder)".into(), why));
            Default::default()
        }
    };
    for p in &found.passed {
        out.left += 1;
        out.lines
            .push(format!("{}: not loaded now: {}", p.name, p.why));
    }
    let (mut claimed, mut bytes) = (0u32, 0u64);
    let mut stopped = None;
    for (n, item) in found.items.iter().enumerate() {
        if let Some(why) = mark.stopped(store) {
            // Files no later load would take are not what the stop left.
            let rest = found.items[n..]
                .iter()
                .filter(|item| {
                    !matches!(
                        states.claim_of(id, &item.sha256),
                        Ok(Some(
                            ClaimState::Loaded { .. } | ClaimState::Failed { retry: false, .. }
                        ))
                    )
                })
                .count();
            if rest > 0 {
                out.left += u32::try_from(rest).unwrap_or(u32::MAX);
                out.lines
                    .push(format!("{why}: {rest} more in the drop folder left there"));
                stopped = Some(why);
            }
            break;
        }
        let name = &item.name;
        let state = states.claim_of(id, &item.sha256)?;
        let short = &item.sha256[..12];
        match state {
            Some(ClaimState::Loaded { .. }) => {
                out.skipped += 1;
                // The very file whose load committed and whose cleanup is
                // still owed (the process stopped between the commit and
                // it): that cleanup runs now. A cleanup that ran (archived,
                // kept, or failed with its notice) is never run again.
                // Its policy is the less destructive of the one it was
                // loaded under and today's: a switch to `delete` never
                // reaches a file loaded before it (owner, 2026-12-14).
                let done = states.cleanup_of(id, &item.sha256)?;
                match done {
                    // The loaded file is told by its name and identity: a
                    // later file with its name and content is a copy.
                    Some(c) if is_the_loaded(&c, item) && c.ran.is_none() => {
                        // Before the cleanup, which may take the file away.
                        let content = match tag_of(deps, item).await {
                            Ok(content) => content,
                            Err(why) => {
                                out.lines.push(format!(
                                    "{name}: loaded already (sha256 {short}…); its cleanup waits for the next load: {why}"
                                ));
                                continue;
                            }
                        };
                        out.lines.push(format!(
                            "{name}: loaded already (sha256 {short}…); its cleanup runs now"
                        ));
                        let policy = c.policy.least_destructive(spec.cleanup);
                        cleanup(spec, deps, (item, content), policy, &exec, &mut out).await;
                    }
                    // The loaded file itself, left in place (kept, or its
                    // cleanup failed with its notice): never touched again.
                    Some(c) if is_the_loaded(&c, item) && c.ran == Some(true) => {
                        out.lines.push(format!(
                            "{name}: skipped: it was loaded already (sha256 {short}…) and stays"
                        ));
                    }
                    _ => {
                        out.lines.push(format!(
                            "{name}: skipped: its content was loaded already (sha256 {short}…)"
                        ));
                        // A copy of loaded content: moved to the archive
                        // under `archive`, left under `delete` or `keep`
                        // (owner, 2026-12-14); never deleted, as it was not
                        // itself loaded.
                        // A same-name file after the loaded one was moved
                        // is a copy too.
                        if spec.cleanup == CleanupPolicy::Archive {
                            let connector = deps.connector.clone();
                            let it = item.clone();
                            let moved =
                                blocking(move || connector.cleanup(&it, CleanupPolicy::Archive))
                                    .await;
                            let mut note = None;
                            let line = match moved {
                                Ok(CleanupDone::Archived(to)) => {
                                    format!("{name}: moved to the Source's archive folder as {to}")
                                }
                                Ok(_) => format!("{name}: left in the drop folder"),
                                Err(why) => {
                                    // A Notice, not only this line (owner,
                                    // 2026-12-14); one while it is open.
                                    if let Err(e) = exec(LoadCommand::DuplicateLeft {
                                        source_id: id.clone(),
                                        file_name: name.clone(),
                                        why: why.clone(),
                                    }) {
                                        note = Some(format!(
                                            "{name}: its notice could not be raised: {e}"
                                        ));
                                    }
                                    format!("{name}: left in the drop folder: {why}")
                                }
                            };
                            out.lines.push(line);
                            out.lines.extend(note);
                        }
                    }
                }
                continue;
            }
            Some(ClaimState::Failed { retry: true, .. }) => {}
            Some(ClaimState::Failed { reason, .. }) => {
                out.skipped += 1;
                out.lines.push(format!(
                    "{name}: skipped: this content failed before ({reason}); it stays in the drop folder"
                ));
                continue;
            }
            Some(ClaimState::Claimed { running: true, .. }) => {
                out.skipped += 1;
                out.lines
                    .push(format!("{name}: skipped: another load is reading it"));
                continue;
            }
            _ => {}
        }
        // A file the parser failed to start on three times is held: no
        // load starts the parser on it again (a copy is another file).
        match states.held(id, &item.sha256, &item.stamp) {
            Ok(false) => {}
            Ok(true) => {
                out.skipped += 1;
                out.lines.push(format!(
                    "{name}: skipped: the parser failed to start {START_FAILURES_MAX} times on this file; it stays in the drop folder (a copy of it put there is tried)"
                ));
                continue;
            }
            Err(e) => {
                out.skipped += 1;
                out.lines.push(format!("{name}: skipped: {e}"));
                continue;
            }
        }
        if claimed >= spec.limits.max_items
            || bytes.saturating_add(item.size) > spec.limits.max_bytes
        {
            out.left += 1;
            out.lines.push(format!(
                "{name}: left for a later load: it would pass the Source's limit of {} files or {} bytes a load",
                spec.limits.max_items, spec.limits.max_bytes
            ));
            continue;
        }
        // Before the claim, whose entry names the content by it.
        let content = match tag_of(deps, item).await {
            Ok(content) => content,
            Err(why) => {
                out.failed += 1;
                out.lines.push(format!("{name}: failed: {why}"));
                failures.push((name.clone(), why));
                out.unread.push(item.sha256.clone());
                continue;
            }
        };
        if let Some(ClaimState::Claimed { claims, .. }) = state
            && claims >= 2
        {
            let why = "its load was interrupted twice before it committed".to_string();
            match exec(LoadCommand::Fail {
                run_id: run_id.clone(),
                source_id: id.clone(),
                sha256: item.sha256.clone(),
                content,
                reason: why.clone(),
                retry: false,
                start_failed: false,
                stamp: item.stamp,
            }) {
                Ok(()) => {
                    out.failed += 1;
                    out.lines.push(format!("{name}: failed: {why}"));
                    failures.push((name.clone(), why));
                }
                Err(e) => {
                    out.skipped += 1;
                    out.lines.push(format!("{name}: skipped: {e}"));
                }
            }
            continue;
        }
        if let Err(e) = exec(LoadCommand::Claim {
            run_id: run_id.clone(),
            source_id: id.clone(),
            sha256: item.sha256.clone(),
            content: content.clone(),
            file_name: name.clone(),
            size: item.size,
        }) {
            out.skipped += 1;
            out.lines.push(format!("{name}: skipped: {e}"));
            continue;
        }
        claimed += 1;
        bytes = bytes.saturating_add(item.size);
        let stored = match record_of(spec, deps, item).await {
            Ok((record, copy)) => {
                let kind = record.kind.clone();
                let notice = record.notice.clone();
                match exec(LoadCommand::Commit {
                    run_id: run_id.clone(),
                    cleanup: spec.cleanup,
                    stamp: item.stamp,
                    content: content.clone(),
                    record: Box::new(record),
                }) {
                    Ok(()) => Ok((kind, notice)),
                    // The writer may answer with an error after its
                    // transaction committed (its reply lost): the copy goes
                    // only when the claim is not loaded.
                    Err(e) => match states.claim_of(id, &item.sha256) {
                        Ok(Some(ClaimState::Loaded { .. })) => Ok((kind, notice)),
                        Ok(_) => {
                            if let Some(copy) = &copy {
                                let _ = deps.connector.forget_copy(copy);
                            }
                            Err(outside(format!("its record could not be stored ({e})")))
                        }
                        Err(_) => Err(outside(format!(
                            "its record may not have been stored ({e}); its copy was kept"
                        ))),
                    },
                }
            }
            Err(why) => Err(why),
        };
        match stored {
            Ok((kind, notice)) => {
                out.loaded += 1;
                let mut line = format!("{name}: loaded as a {kind} record");
                if let Some(n) = notice {
                    line.push_str(&format!("; {n}"));
                }
                out.lines.push(line);
                let loaded = (item, content);
                cleanup(spec, deps, loaded, spec.cleanup, &exec, &mut out).await;
            }
            Err((why, retry, start_failed)) => {
                out.failed += 1;
                out.lines.push(format!("{name}: failed: {why}"));
                if let Err(e) = exec(LoadCommand::Fail {
                    run_id: run_id.clone(),
                    source_id: id.clone(),
                    sha256: item.sha256.clone(),
                    content,
                    reason: why.clone(),
                    retry,
                    start_failed,
                    stamp: item.stamp,
                }) {
                    out.lines
                        .push(format!("{name}: its failure could not be recorded: {e}"));
                }
                failures.push((name.clone(), why));
            }
        }
    }
    let stopped = stopped.map(|why| {
        format!("{why}. The files it had not reached stay in the drop folder for a later load.")
    });
    let only_stopped = failures.is_empty().then(|| stopped.clone()).flatten();
    let failure = only_stopped.map(|body| LoadFailure {
        item_id: am_store::new_id(),
        title: format!("A load of Source `{id}` was stopped"),
        body,
    });
    let failure = failure.or((!failures.is_empty()).then(|| {
        let n = failures.len();
        let files = if n == 1 { "file" } else { "files" };
        let mut body = failures
            .iter()
            .map(|(name, why)| format!("{name}: {why}"))
            .collect::<Vec<_>>()
            .join("\n");
        body.push_str(&format!(
            "\n\nEach stays in the drop folder of Source `{id}` and is not loaded again as it is; fix or replace it, then load again."
        ));
        if let Some(stopped) = &stopped {
            body.push_str(&format!("\n\n{stopped}"));
        }
        LoadFailure {
            item_id: am_store::new_id(),
            title: format!("A load of Source `{id}` left {n} {files} in its drop folder"),
            body,
        }
    }));
    out.status = if failure.is_some() {
        "failed".into()
    } else {
        "succeeded".into()
    };
    let output = json!({
        "loaded": out.loaded,
        "skipped": out.skipped,
        "failed": out.failed,
        "left": out.left,
    })
    .to_string();
    exec(LoadCommand::Finish {
        run_id,
        step_run_id,
        output,
        failure,
    })
    .map_err(|e| format!("the load could not be finished: {e}"))?;
    Ok(out)
}
