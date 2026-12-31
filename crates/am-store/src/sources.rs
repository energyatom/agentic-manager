//! Load runs and their records (story 4.7, AD-39, AD-30, AD-10): the
//! writer side of a Local Repository load, as [`LoadCommand`]s sent through
//! [`crate::WriteCommand::Load`], and the reads of what loads stored.
//!
//! A load run is a run of kind `load` with one step, `load`, and no model
//! call. A load claims a file's sha256 (`processed_files`) before it reads
//! the file; commits each file's record, its `source_items` row and the
//! claim's `loaded` state in one transaction; fails a claim with its reason
//! (the file stays); and finishes with one Failure item listing every file
//! it left. A claim whose load never committed (the process died) is
//! claimed once more by the next load, then failed. Records are untrusted
//! at rest (`taint` 1 on every row) and are never changed or deleted.
//!
//! The tables name a file's content by its sha256, to tell what was loaded;
//! the audit entries only by the project's keyed hash ([`ContentTag`], story
//! 5.55, DR-603), since a file can hold tokens. Whoever sends a command
//! makes that hash from the file's bytes, which the writer never has.

use std::collections::BTreeMap;

use am_domain::{
    Actor, ClaimState, InboxKind, SourceState, Taint, UntrustedContent, UntrustedData,
};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde_json::json;

use crate::audit::CONTENT_HMAC;
use crate::audit_key::ContentTag;
use crate::{Entry, NewInboxItem, Reader, Store, StoreError};

/// The one step of a load run.
pub const LOAD_STEP: &str = "load";

/// A Local Repository load's writes (System only, but `Begin`: the actor
/// who starts the load).
#[derive(Debug, Clone, PartialEq)]
pub enum LoadCommand {
    /// Ends every load run left `running` by a process that is gone (the
    /// project lock guarantees none other runs): its step and the run
    /// `failed`, its claims left `claimed` for the next load to retry.
    EndInterrupted,
    /// Ends the load run `run_id` the same way, if it is `running`: one that
    /// no part of the running app carries on (story 12.2, DR-531). Only the
    /// load runner knows that.
    EndLeft { run_id: String },
    /// A load run of `source_id` (`running`, its step `running`); refused
    /// while another load of the Source runs, and while Stop everything holds
    /// for anyone but a person.
    Begin {
        run_id: String,
        step_run_id: String,
        source_id: String,
        origin: String,
    },
    /// Story 12.26: the same for a fire of the Source's schedule, by the
    /// scheduler alone; refused too unless the schedule is `active`. Story
    /// 12.29: the fire is recorded in the same transaction, and one that was
    /// recorded before, or that the schedule is past, starts nothing.
    BeginScheduled {
        run_id: String,
        step_run_id: String,
        source_id: String,
        fire: am_domain::Fire,
    },
    /// Claims a file's content before it is read: a new claim, or the one
    /// retry of a claim whose load ended without committing it.
    Claim {
        run_id: String,
        source_id: String,
        sha256: String,
        /// The same content, as the entry names it; so in each command.
        content: ContentTag,
        file_name: String,
        size: u64,
    },
    /// The file's record, its item and its claim `loaded`, in one
    /// transaction.
    Commit {
        run_id: String,
        /// The Source's cleanup in force for this load, kept with the
        /// cleanup it owes.
        cleanup: am_domain::CleanupPolicy,
        /// The loaded file's identity, kept with its cleanup.
        stamp: am_domain::FileStamp,
        content: ContentTag,
        record: Box<NewSourceRecord>,
    },
    /// The claim `failed` with `reason` (fixed words; the file stays);
    /// `retry` when the cause was outside the file, so the next load claims
    /// the content again.
    Fail {
        run_id: String,
        source_id: String,
        sha256: String,
        content: ContentTag,
        reason: String,
        retry: bool,
        /// The parser failed to start on it: counted for this file
        /// (`stamp`), and the third time the file is held and a notice
        /// names it.
        start_failed: bool,
        stamp: am_domain::FileStamp,
    },
    /// The load's step and run finish: `failed` with one Failure item when
    /// `failure` is given, otherwise `succeeded`. `output` is the step's
    /// summary (counts).
    Finish {
        run_id: String,
        step_run_id: String,
        output: String,
        failure: Option<LoadFailure>,
    },
    /// The cleanup a committed load owed ran: `left` when the file stayed
    /// in place (kept, or the cleanup failed), otherwise it was moved.
    CleanupRan {
        run_id: String,
        source_id: String,
        sha256: String,
        content: ContentTag,
        left: bool,
    },
    /// A cleanup failed after its load committed: one notice (its detail,
    /// naming the file, untrusted).
    CleanupFailed {
        source_id: String,
        file_name: String,
        why: String,
    },
    /// A copy of loaded content could not be moved to the archive: one
    /// notice while an open one names the same file.
    DuplicateLeft {
        source_id: String,
        file_name: String,
        why: String,
    },
    /// Story 4.32 (owner, 2026-12-14, PR 184): a person releases every file
    /// of `source_id` held after [`START_FAILURES_MAX`] start failures
    /// (`agentic sources load <id> --retry-held` on an interactive
    /// terminal): each gets its own release, audited, on which its next
    /// [`START_FAILURES_MAX`] start failures are counted. 4.7's count is
    /// never reset or deleted. Human only.
    ReleaseHeld {
        source_id: String,
        /// By sha256, the hash the entry has for each held file that the drop
        /// folder still lists; one that is gone is audited with none.
        contents: BTreeMap<String, ContentTag>,
    },
    /// Story 12.1: a page's rows and its line in the ingest report, in one
    /// transaction. The Source's own `Actor::Import` only.
    CommitPage { page: Box<crate::NewLoadPage> },
    /// Story 12.1: a page that gave nothing: `skipped` (robots.txt) or
    /// failed, and why, in words that hold nothing of the page.
    PageNotLoaded {
        run_id: String,
        source_id: String,
        url: String,
        skipped: bool,
        why: String,
    },
}

/// Story 4.32, review round 1: where a trace through the journal starts
/// ([`Reader::records_upstream`]): step runs, hand-off deliveries and row
/// after-images (`row_history.seq`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraceSeeds {
    pub step_runs: Vec<String>,
    pub deliveries: Vec<String>,
    pub rows: Vec<i64>,
}

/// A file held after [`START_FAILURES_MAX`] start failures (and no open
/// release): its content and identity, and how many releases it had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFileRow {
    pub sha256: String,
    pub releases: u32,
    pub updated_at: String,
}

/// The Failure item of a load that left files in the drop folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    pub item_id: String,
    pub title: String,
    pub body: String,
}

/// A record to store.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSourceRecord {
    pub id: String,
    pub source_id: String,
    pub connector: String,
    /// `text` or `file`.
    pub kind: String,
    pub file_name: String,
    pub sha256: String,
    pub size: u64,
    pub media_type: String,
    pub text: Option<UntrustedData>,
    pub notice: Option<String>,
    /// A file record's copy, relative to the runtime folder.
    pub record_path: Option<String>,
}

/// A stored record.
#[derive(Debug, Clone)]
pub struct SourceRecordRow {
    pub seq: i64,
    pub id: String,
    pub source_id: String,
    pub connector: String,
    pub kind: String,
    pub file_name: String,
    pub sha256: String,
    pub size: u64,
    pub media_type: String,
    /// Labelled `record:<id>`.
    pub text: Option<UntrustedData>,
    pub notice: Option<String>,
    pub record_path: Option<String>,
    pub load_run_id: String,
    pub fetched_at: String,
    /// Always true: a record is untrusted at rest.
    pub tainted: bool,
}

/// A claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessedFileRow {
    pub source_id: String,
    pub sha256: String,
    pub file_name: String,
    pub size: u64,
    /// `claimed`, `loaded` or `failed`.
    pub state: String,
    pub claims: u32,
    pub load_run_id: String,
    pub reason: Option<String>,
}

/// The notice kind of a cleanup that failed after its load committed.
pub const NOTICE_LOAD_CLEANUP_FAILED: &str = "load_cleanup_failed";
/// The parser failed to start on one file's content [`START_FAILURES_MAX`]
/// times; it is not retried.
pub const NOTICE_LOAD_PARSER_NOT_STARTED: &str = "load_parser_not_started";
/// A copy of loaded content was left in the drop folder (its archive move
/// failed).
pub const NOTICE_LOAD_DUPLICATE_LEFT: &str = "load_duplicate_left";
/// Start failures on one content before it is no longer retried (owner,
/// 2026-12-14).
pub const START_FAILURES_MAX: u32 = 3;

pub(crate) fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

pub(crate) fn system_only(actor: &Actor, what: &str) -> Result<(), StoreError> {
    if matches!(actor, Actor::System { .. }) {
        Ok(())
    } else {
        Err(refused(format!(
            "only the app's load runner {what}; {} cannot",
            actor.describe()
        )))
    }
}

pub(crate) fn hash_ok(h: &str) -> Result<(), StoreError> {
    if crate::is_sha256_hex(h) {
        Ok(())
    } else {
        Err(refused(
            "a content hash is 64 lowercase hex characters (sha256)".into(),
        ))
    }
}

/// The running load run `run_id` of `source_id`.
pub(crate) fn running_load(
    tx: &Transaction,
    run_id: &str,
    source_id: &str,
) -> Result<(), StoreError> {
    let found: Option<(String, Option<String>, String)> = tx
        .query_row(
            "SELECT kind, source_id, status FROM runs WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match found {
        Some((kind, Some(source), status))
            if kind == "load" && source == source_id && status == "running" =>
        {
            Ok(())
        }
        _ => Err(refused(format!(
            "run {run_id} is not a running load of Source {source_id}"
        ))),
    }
}

/// Ends the running load `only`, or every one, as failed.
fn end_running(
    tx: &Transaction,
    actor: &Actor,
    only: Option<&str>,
    why: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    system_only(actor, "ends an interrupted load")?;
    let ids: Vec<(String, String)> = {
        let mut st = tx.prepare(
            "SELECT r.id, s.id FROM runs r JOIN step_runs s ON s.run_id = r.id WHERE r.kind = 'load' AND r.status = 'running' AND (?1 IS NULL OR r.id = ?1)",
        )?;
        st.query_map(params![only], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    let mut entries = Vec::new();
    for (run, step) in ids {
        tx.execute(
            "UPDATE step_runs SET status = 'failed', output = ?2, finished_at = ?3, updated_at = ?3 WHERE id = ?1 AND status = 'running'",
            params![step, why, now],
        )?;
        entries.extend(crate::service_spend::close_run(tx, actor, &run, now)?);
        crate::finish_run(tx, &run, "failed", now)?;
        entries.push((
            "load.interrupted".into(),
            run,
            Some(json!({"status": "failed"})),
        ));
    }
    Ok(entries)
}

/// Writes the run and the step of a load that starts, unless another load of
/// the Source runs.
fn started(
    tx: &Transaction,
    (run_id, step_run_id): (&str, &str),
    source_id: &str,
    origin: &str,
    now: &str,
) -> Result<(), StoreError> {
    let busy: Option<String> = tx
        .query_row(
            "SELECT id FROM runs WHERE kind = 'load' AND source_id = ?1 AND status = 'running'",
            params![source_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(busy) = busy {
        return Err(refused(format!(
            "a load of Source {source_id} is running already (run {busy})"
        )));
    }
    let workflow = am_domain::source_workflow(source_id);
    tx.execute(
        "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, kind, source_id) VALUES (?1, ?2, ?3, 'running', ?4, ?4, 'load', ?5)",
        params![run_id, workflow, origin, now, source_id],
    )?;
    tx.execute(
        "INSERT INTO step_runs (id, run_id, step_key, seq, status, updated_at) VALUES (?1, ?2, ?3, 0, 'queued', ?4)",
        params![step_run_id, run_id, LOAD_STEP, now],
    )?;
    tx.execute(
        "UPDATE step_runs SET status = 'running', started_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![step_run_id, now],
    )?;
    Ok(())
}

/// Applies one load command in the writer's transaction.
pub(crate) fn apply(
    tx: &Transaction,
    actor: &Actor,
    cmd: &LoadCommand,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    match cmd {
        LoadCommand::EndInterrupted => {
            let why = "interrupted: the process ended before the load finished";
            end_running(tx, actor, None, why, now)
        }
        LoadCommand::EndLeft { run_id } => {
            let why = "interrupted: the load broke off and its end was not written";
            end_running(tx, actor, Some(run_id), why, now)
        }
        LoadCommand::Begin {
            run_id,
            step_run_id,
            source_id,
            origin,
        } => {
            // The origin follows the actor: only a person's load is
            // `manual` (and passes Stop everything), the app's is `trigger`.
            match (actor, origin.as_str()) {
                (Actor::Human { .. }, "manual") | (Actor::System { .. }, "trigger") => {}
                _ => {
                    return Err(refused(format!(
                        "{} cannot start a load with origin `{origin}`: a person's load is manual, the app's is trigger",
                        actor.describe()
                    )));
                }
            }
            crate::stop_flag::refuse_unless_a_persons(tx, origin)?;
            started(tx, (run_id, step_run_id), source_id, origin, now)?;
            Ok(vec![(
                "load.started".into(),
                run_id.clone(),
                Some(json!({"source": source_id, "origin": origin})),
            )])
        }
        LoadCommand::BeginScheduled {
            run_id,
            step_run_id,
            source_id,
            fire,
        } => {
            if !matches!(actor, Actor::System { component } if component == "scheduler") {
                return Err(refused(format!(
                    "{} cannot start a schedule's load: only the scheduler does",
                    actor.describe()
                )));
            }
            let origin = if fire.missed.is_some() {
                crate::ORIGIN_CATCH_UP
            } else {
                crate::ORIGIN_SCHEDULED
            };
            crate::stop_flag::refuse_unless_a_persons(tx, origin)?;
            // The schedule is read here, not before: the checks of a load
            // take a while, and a pause (a person's, a cap's) may land
            // meanwhile.
            let fired = crate::schedule::take_fire(tx, actor, source_id, run_id, fire, now)?;
            started(tx, (run_id, step_run_id), source_id, origin, now)?;
            let mut entries = vec![(
                "load.started".into(),
                run_id.clone(),
                Some(
                    json!({"source": source_id, "origin": origin, "scheduled_for": fire.scheduled_for}),
                ),
            )];
            entries.extend(fired);
            Ok(entries)
        }
        LoadCommand::Claim {
            run_id,
            source_id,
            sha256,
            content,
            file_name,
            size,
        } => {
            system_only(actor, "claims a file")?;
            hash_ok(sha256)?;
            running_load(tx, run_id, source_id)?;
            let size = i64::try_from(*size).map_err(|_| refused("the file is too large".into()))?;
            let prior: Option<(String, u32, String, bool)> = tx
                .query_row(
                    "SELECT p.state, p.claims, r.status, p.retry FROM processed_files p JOIN runs r ON r.id = p.load_run_id WHERE p.source_id = ?1 AND p.sha256 = ?2",
                    params![source_id, sha256],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let claims = match prior {
                None => {
                    tx.execute(
                        "INSERT INTO processed_files (source_id, sha256, file_name, size, state, claims, load_run_id, claimed_at, updated_at) VALUES (?1, ?2, ?3, ?4, 'claimed', 1, ?5, ?6, ?6)",
                        params![source_id, sha256, file_name, size, run_id, now],
                    )?;
                    1
                }
                Some((state, _, _, true)) if state == "failed" => {
                    tx.execute(
                        "UPDATE processed_files SET state = 'claimed', claims = 1, retry = 0, reason = NULL, load_run_id = ?3, file_name = ?4, size = ?5, updated_at = ?6 WHERE source_id = ?1 AND sha256 = ?2",
                        params![source_id, sha256, run_id, file_name, size, now],
                    )?;
                    1
                }
                Some((state, 1, status, _)) if state == "claimed" && status != "running" => {
                    tx.execute(
                        "UPDATE processed_files SET claims = 2, load_run_id = ?3, file_name = ?4, updated_at = ?5 WHERE source_id = ?1 AND sha256 = ?2",
                        params![source_id, sha256, run_id, file_name, now],
                    )?;
                    2
                }
                Some((state, claims, _, _)) => {
                    return Err(refused(format!(
                        "this content of Source {source_id} is {state} already (claimed {claims} times)"
                    )));
                }
            };
            Ok(vec![(
                "load.claimed".into(),
                run_id.clone(),
                Some(json!({(CONTENT_HMAC): content.as_str(), "claims": claims})),
            )])
        }
        LoadCommand::Commit {
            run_id,
            cleanup,
            stamp,
            content,
            record,
        } => {
            system_only(actor, "stores a record")?;
            hash_ok(&record.sha256)?;
            #[cfg(feature = "test-support")]
            if crate::testing::fails_load_commit(&record.sha256) {
                return Err(StoreError::Invalid(
                    "refused: the test failed this commit before it wrote; nothing was written"
                        .into(),
                ));
            }
            running_load(tx, run_id, &record.source_id)?;
            let n = tx.execute(
                "UPDATE processed_files SET state = 'loaded', updated_at = ?4 WHERE source_id = ?1 AND sha256 = ?2 AND load_run_id = ?3 AND state = 'claimed'",
                params![record.source_id, record.sha256, run_id, now],
            )?;
            if n != 1 {
                return Err(refused(format!(
                    "the load {run_id} holds no claim on this content of Source {}",
                    record.source_id
                )));
            }
            let text = match &record.text {
                None => None,
                Some(data) => match data.content() {
                    UntrustedContent::Text(t) => Some(t.clone()),
                    UntrustedContent::File(_) => {
                        return Err(refused("a record's text is text, not a file".into()));
                    }
                },
            };
            let size =
                i64::try_from(record.size).map_err(|_| refused("the file is too large".into()))?;
            tx.execute(
                "INSERT INTO source_records (id, source_id, connector, kind, file_name, sha256, size, media_type, text, notice, record_path, load_run_id, fetched_at, taint) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 1)",
                params![
                    record.id,
                    record.source_id,
                    record.connector,
                    record.kind,
                    record.file_name,
                    record.sha256,
                    size,
                    record.media_type,
                    text,
                    record.notice,
                    record.record_path,
                    run_id,
                    now
                ],
            )?;
            tx.execute(
                "INSERT INTO pending_cleanups (source_id, sha256, file_name, cleanup, file_dev, file_ino, file_mtime_ns, load_run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    record.source_id,
                    record.sha256,
                    record.file_name,
                    cleanup.as_str(),
                    stamp.dev as i64,
                    stamp.ino as i64,
                    stamp.mtime_key(),
                    run_id
                ],
            )?;
            see_item(
                tx,
                &record.source_id,
                &format!("file:{}", record.file_name),
                &record.sha256,
                run_id,
                now,
            )?;
            Ok(vec![(
                "load.record_stored".into(),
                record.id.clone(),
                Some(json!({
                    "run": run_id,
                    "kind": record.kind,
                    (CONTENT_HMAC): content.as_str(),
                    "taint": 1,
                })),
            )])
        }
        LoadCommand::Fail {
            run_id,
            source_id,
            sha256,
            content,
            reason,
            retry,
            start_failed,
            stamp,
        } => {
            system_only(actor, "fails a claim")?;
            hash_ok(sha256)?;
            running_load(tx, run_id, source_id)?;
            let file_name: Option<String> = tx
                .query_row(
                    "SELECT file_name FROM processed_files WHERE source_id = ?1 AND sha256 = ?2 AND state = 'claimed'",
                    params![source_id, sha256],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(file_name) = file_name else {
                return Err(refused(format!(
                    "there is no open claim on this content of Source {source_id}"
                )));
            };
            tx.execute(
                "UPDATE processed_files SET state = 'failed', reason = ?4, retry = ?6, load_run_id = ?3, updated_at = ?5 WHERE source_id = ?1 AND sha256 = ?2 AND state = 'claimed'",
                params![source_id, sha256, run_id, reason, now, retry],
            )?;
            let mut entries = vec![(
                "load.claim_failed".into(),
                run_id.clone(),
                Some(
                    json!({(CONTENT_HMAC): content.as_str(), "retry": retry, "start_failed": start_failed}),
                ),
            )];
            if !*start_failed {
                return Ok(entries);
            }
            // Counted for this file only; a held file (3) is never counted
            // again (the engine does not start the parser on it).
            let file = params![
                source_id,
                sha256,
                stamp.dev as i64,
                stamp.ino as i64,
                stamp.mtime_key(),
                now
            ];
            let mut failures: Option<u32> = tx.query_row(
                "INSERT INTO start_failures (source_id, sha256, file_dev, file_ino, file_mtime_ns, failures, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6) ON CONFLICT (source_id, sha256, file_dev, file_ino, file_mtime_ns) DO UPDATE SET failures = failures + 1, updated_at = ?6 WHERE failures < 3 RETURNING failures",
                file,
                |r| r.get(0),
            ).optional()?;
            // Story 4.32: a released file's start failures are counted on
            // its open release (the count above stays 3).
            if failures.is_none() {
                failures = tx
                    .query_row(
                        "UPDATE start_failure_releases SET failures = failures + 1, updated_at = ?6 WHERE id = (SELECT MAX(id) FROM start_failure_releases WHERE source_id = ?1 AND sha256 = ?2 AND file_dev = ?3 AND file_ino = ?4 AND file_mtime_ns = ?5) AND failures < 3 RETURNING failures",
                        file,
                        |r| r.get(0),
                    )
                    .optional()?;
            }
            entries.push((
                "load.start_failed".into(),
                run_id.clone(),
                Some(json!({(CONTENT_HMAC): content.as_str(), "failures": failures})),
            ));
            // The notice once, as the count reaches 3 (a held file's count
            // never changes again, so never a second one).
            if failures == Some(START_FAILURES_MAX) {
                let id = crate::new_id();
                let notice = crate::notice::NewNotice {
                    detail: UntrustedData::text(
                        format!("notice:{id}"),
                        format!(
                            "file: {file_name}\nsha256: {sha256}\nparser failed to start {START_FAILURES_MAX} times"
                        ),
                    ),
                    id,
                    kind: NOTICE_LOAD_PARSER_NOT_STARTED.into(),
                    title: format!("A file in Source `{source_id}` is no longer tried by loads"),
                    // Every sentence true in every case (owner's verify
                    // check): a move through another disk is a new file,
                    // and a held file whose content loads from another file
                    // becomes a copy of loaded content.
                    body: "The parser could not start on this file three times, so no load tries this file again. While its content has neither loaded nor failed for good, a copy of the file put in the drop folder is tried. Moving or renaming this file on the same disk does not make it a new file. The file is left in the drop folder; if the same content is later loaded from another file, this file is handled as a copy of loaded content (moved to the archive folder when the Source archives, otherwise left). Check the Doctor first. The detail names the file and the reason.".into(),
                };
                entries.push(crate::notice::raise(tx, actor, &notice, now)?);
            }
            Ok(entries)
        }
        LoadCommand::Finish {
            run_id,
            step_run_id,
            output,
            failure,
        } => {
            system_only(actor, "finishes a load")?;
            let step = crate::step_of(tx, step_run_id)?;
            if step.run_id != *run_id || step.step_key != LOAD_STEP {
                return Err(refused(format!(
                    "step run {step_run_id} is not the step of load {run_id}"
                )));
            }
            let source: String = tx
                .query_row(
                    "SELECT source_id FROM runs WHERE id = ?1 AND kind = 'load'",
                    params![run_id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| refused(format!("run {run_id} is not a load run")))?;
            running_load(tx, run_id, &source)?;
            let status = if failure.is_some() {
                "failed"
            } else {
                "succeeded"
            };
            let mut entries = crate::service_spend::close_run(tx, actor, run_id, now)?;
            crate::finish_step(tx, step_run_id, status, &Some(output.clone()), now)?;
            if let Some(f) = failure {
                let item = NewInboxItem {
                    id: f.item_id.clone(),
                    kind: InboxKind::Failure,
                    payload: None,
                    // The body names dropped files: untrusted words.
                    taint: Taint::Tainted,
                    title: f.title.clone(),
                    body: f.body.clone(),
                    max_returns: None,
                };
                entries.push(crate::create_item(tx, &step, &item, now)?);
            }
            crate::finish_run(tx, run_id, status, now)?;
            entries.push((
                "load.finished".into(),
                run_id.clone(),
                Some(json!({"status": status, "output_sha256": crate::audit::sha256_hex(output)})),
            ));
            Ok(entries)
        }
        LoadCommand::CleanupRan {
            run_id,
            source_id,
            sha256,
            content,
            left,
        } => {
            system_only(actor, "records a cleanup")?;
            running_load(tx, run_id, source_id)?;
            let ran = if *left { "left" } else { "moved" };
            tx.execute(
                "UPDATE pending_cleanups SET ran = ?3 WHERE source_id = ?1 AND sha256 = ?2 AND ran IS NULL",
                params![source_id, sha256, ran],
            )?;
            Ok(vec![(
                "load.cleanup_ran".into(),
                run_id.clone(),
                Some(json!({(CONTENT_HMAC): content.as_str(), "ran": ran})),
            )])
        }
        LoadCommand::CleanupFailed {
            source_id,
            file_name,
            why,
        } => {
            system_only(actor, "raises a cleanup notice")?;
            let id = crate::new_id();
            let notice = crate::notice::NewNotice {
                // The file's name, and the words that may hold it, only in
                // the untrusted detail.
                detail: UntrustedData::text(
                    format!("notice:{id}"),
                    format!("file: {file_name}\nwhy: {why}"),
                ),
                id,
                kind: NOTICE_LOAD_CLEANUP_FAILED.into(),
                title: format!("A loaded file was left in the drop folder of Source `{source_id}`"),
                body: "The file's records were stored, then its cleanup failed. The file was left where it was and is not loaded again; move or remove it yourself. The detail names the file and why.".into(),
            };
            Ok(vec![crate::notice::raise(tx, actor, &notice, now)?])
        }
        LoadCommand::DuplicateLeft {
            source_id,
            file_name,
            why,
        } => {
            system_only(actor, "raises a duplicate notice")?;
            let names = format!("file: {file_name}\n");
            let open: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM notices WHERE kind = ?1 AND status = 'open' AND title = ?2 AND detail = ?3)",
                params![
                    NOTICE_LOAD_DUPLICATE_LEFT,
                    duplicate_title(source_id),
                    format!("{names}why: {why}")
                ],
                |r| r.get(0),
            )?;
            if open {
                return Ok(vec![(
                    "load.duplicate_left".into(),
                    source_id.clone(),
                    Some(json!({"notice": "open already"})),
                )]);
            }
            let id = crate::new_id();
            let notice = crate::notice::NewNotice {
                detail: UntrustedData::text(format!("notice:{id}"), format!("{names}why: {why}")),
                id,
                kind: NOTICE_LOAD_DUPLICATE_LEFT.into(),
                title: duplicate_title(source_id),
                body: "A file whose content was loaded already could not be moved to the Source's archive folder. It was left in the drop folder and is not loaded again; move or remove it yourself. The detail names the file and why.".into(),
            };
            Ok(vec![crate::notice::raise(tx, actor, &notice, now)?])
        }
        LoadCommand::ReleaseHeld {
            source_id,
            contents,
        } => {
            if !matches!(actor, Actor::Human { .. }) {
                return Err(refused(format!(
                    "only a person releases a held file, on an interactive terminal; {} cannot",
                    actor.describe()
                )));
            }
            let held: Vec<(String, i64, i64, i64)> = {
                let mut st = tx.prepare(&format!(
                    "SELECT f.sha256, f.file_dev, f.file_ino, f.file_mtime_ns FROM start_failures f WHERE f.source_id = ?1 AND {HELD_WHERE} ORDER BY f.updated_at, f.rowid"
                ))?;
                st.query_map(params![source_id, START_FAILURES_MAX], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<Result<_, _>>()?
            };
            let mut entries = Vec::new();
            for (sha256, dev, ino, mtime) in held {
                tx.execute(
                    "INSERT INTO start_failure_releases (source_id, sha256, file_dev, file_ino, file_mtime_ns, failures, released_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6)",
                    params![source_id, sha256, dev, ino, mtime, now],
                )?;
                let content = contents.get(&sha256).map(ContentTag::as_str);
                entries.push((
                    "load.held_released".into(),
                    source_id.clone(),
                    Some(json!({(CONTENT_HMAC): content, "tries": START_FAILURES_MAX})),
                ));
            }
            Ok(entries)
        }
        LoadCommand::CommitPage { page } => crate::pages::commit(tx, actor, page, now),
        LoadCommand::PageNotLoaded {
            run_id,
            source_id,
            url,
            skipped,
            why,
        } => crate::pages::not_loaded(tx, actor, (run_id, source_id, url), *skipped, why, now),
    }
}

/// Records what the load `run_id` saw of an item.
pub(crate) fn see_item(
    tx: &Transaction,
    source_id: &str,
    item_key: &str,
    sha256: &str,
    run_id: &str,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO source_items (source_id, item_key, sha256, last_load_run, first_seen_at, last_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT (source_id, item_key) DO UPDATE SET sha256 = excluded.sha256, last_load_run = excluded.last_load_run, last_seen_at = excluded.last_seen_at",
        params![source_id, item_key, sha256, run_id, now],
    )?;
    Ok(())
}

/// A `start_failures` row `f` (with `?2` = [`START_FAILURES_MAX`]) that is
/// held: its count is full and it has no open release.
const HELD_WHERE: &str = "f.failures >= ?2 AND NOT EXISTS (SELECT 1 FROM start_failure_releases x WHERE x.source_id = f.source_id AND x.sha256 = f.sha256 AND x.file_dev = f.file_dev AND x.file_ino = f.file_ino AND x.file_mtime_ns = f.file_mtime_ns AND x.failures < ?2)";

/// Story 4.32 (AD-43): the `seq` of the Source record a `record` input
/// names by its own label; it comes from nothing else.
pub(crate) fn record_input(tx: &Transaction, input: &crate::StepInput) -> Result<i64, StoreError> {
    if input.from_step_run.is_some() || input.from_item.is_some() || input.from_row.is_some() {
        return Err(refused(
            "a `record` input names its Source record by its label only, with no producer, item or row".into(),
        ));
    }
    let Some((source, name, sha)) = am_domain::parse_record_label(&input.label) else {
        return Err(refused(
            "a `record` input's label is `source:<source id>/<file name>@<sha256>`".into(),
        ));
    };
    let found: Option<(i64, String)> = tx
        .query_row(
            "SELECT seq, file_name FROM source_records WHERE source_id = ?1 AND sha256 = ?2",
            params![source, sha],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match found {
        Some((seq, stored)) if stored == name => Ok(seq),
        _ => Err(refused(format!(
            "Source {source} holds no record of the content {sha}"
        ))),
    }
}

/// Story 4.32: the label prefix of a file record's description part.
pub const ABOUT_PREFIX: &str = "about:";

/// Whether `label` is `about:<label>` of a `record` input the attempt
/// `step_run_id` journaled.
pub(crate) fn about_a_record(
    tx: &Transaction,
    step_run_id: &str,
    label: &str,
) -> Result<bool, StoreError> {
    let Some(record) = label.strip_prefix(ABOUT_PREFIX) else {
        return Ok(false);
    };
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_inputs WHERE step_run_id = ?1 AND label = ?2 AND kind = 'record' AND taint = 1)",
        params![step_run_id, record],
        |r| r.get(0),
    )?)
}

fn duplicate_title(source_id: &str) -> String {
    format!("A copy of loaded content was left in the drop folder of Source `{source_id}`")
}

const RECORD_COLUMNS: &str = "seq, id, source_id, connector, kind, file_name, sha256, size, media_type, text, notice, record_path, load_run_id, fetched_at, taint";

fn record_of(r: &Row) -> rusqlite::Result<SourceRecordRow> {
    let id: String = r.get(1)?;
    let text: Option<String> = r.get(9)?;
    let size: i64 = r.get(7)?;
    let taint: i64 = r.get(14)?;
    Ok(SourceRecordRow {
        seq: r.get(0)?,
        text: text.map(|t| UntrustedData::text(format!("record:{id}"), t)),
        id,
        source_id: r.get(2)?,
        connector: r.get(3)?,
        kind: r.get(4)?,
        file_name: r.get(5)?,
        sha256: r.get(6)?,
        size: u64::try_from(size).unwrap_or(0),
        media_type: r.get(8)?,
        notice: r.get(10)?,
        record_path: r.get(11)?,
        load_run_id: r.get(12)?,
        fetched_at: r.get(13)?,
        tainted: taint == 1,
    })
}

fn claim_row(r: &Row) -> rusqlite::Result<ProcessedFileRow> {
    let size: i64 = r.get(3)?;
    Ok(ProcessedFileRow {
        source_id: r.get(0)?,
        sha256: r.get(1)?,
        file_name: r.get(2)?,
        size: u64::try_from(size).unwrap_or(0),
        state: r.get(4)?,
        claims: r.get(5)?,
        load_run_id: r.get(6)?,
        reason: r.get(7)?,
    })
}

impl Reader {
    /// The records of `source`, oldest first.
    pub fn source_records(&self, source: &str) -> Result<Vec<SourceRecordRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RECORD_COLUMNS} FROM source_records WHERE source_id = ?1 ORDER BY seq"
        ))?;
        let rows = st.query_map(params![source], record_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The claims of `source`, by claim time.
    pub fn processed_files(&self, source: &str) -> Result<Vec<ProcessedFileRow>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT source_id, sha256, file_name, size, state, claims, load_run_id, reason FROM processed_files WHERE source_id = ?1 ORDER BY claimed_at, rowid",
        )?;
        let rows = st.query_map(params![source], claim_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The claim of `sha256` in `source`, with whether its load runs.
    pub fn claim_of(&self, source: &str, sha256: &str) -> Result<Option<ClaimState>, StoreError> {
        let row: Option<(String, u32, Option<String>, String, bool, String)> = self
            .conn
            .query_row(
                "SELECT p.state, p.claims, p.reason, r.status, p.retry, p.file_name FROM processed_files p JOIN runs r ON r.id = p.load_run_id WHERE p.source_id = ?1 AND p.sha256 = ?2",
                params![source, sha256],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        Ok(row.map(
            |(state, claims, reason, status, retry, file_name)| match state.as_str() {
                "loaded" => ClaimState::Loaded { file_name },
                "failed" => ClaimState::Failed {
                    reason: reason.unwrap_or_default(),
                    retry,
                },
                _ => ClaimState::Claimed {
                    claims,
                    running: status == "running",
                },
            },
        ))
    }

    /// The cleanup of a committed load of `source`'s content `sha256`.
    pub fn cleanup_of(
        &self,
        source: &str,
        sha256: &str,
    ) -> Result<Option<am_domain::LoadedCleanup>, StoreError> {
        type Row = (String, String, Option<String>, i64, i64, i64);
        let row: Option<Row> = self
            .conn
            .query_row(
                "SELECT file_name, cleanup, ran, file_dev, file_ino, file_mtime_ns FROM pending_cleanups WHERE source_id = ?1 AND sha256 = ?2",
                params![source, sha256],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        Ok(row.map(
            |(file_name, cleanup, ran, dev, ino, mtime)| am_domain::LoadedCleanup {
                file_name,
                dev: dev as u64,
                ino: ino as u64,
                modified_ns: i128::from(mtime),
                // The CHECK allows only the three words; an unknown one would
                // be read as the least destructive.
                policy: am_domain::CleanupPolicy::parse(&cleanup)
                    .unwrap_or(am_domain::CleanupPolicy::Keep),
                ran: ran.map(|r| r == "left"),
            },
        ))
    }

    /// Whether the parser failed to start [`START_FAILURES_MAX`] times on
    /// this very file (content and identity).
    pub fn held(
        &self,
        source: &str,
        sha256: &str,
        stamp: &am_domain::FileStamp,
    ) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM start_failures f WHERE f.source_id = ?1 AND f.sha256 = ?3 AND f.file_dev = ?4 AND f.file_ino = ?5 AND f.file_mtime_ns = ?6 AND {HELD_WHERE})"
            ),
            params![
                source,
                START_FAILURES_MAX,
                sha256,
                stamp.dev as i64,
                stamp.ino as i64,
                stamp.mtime_key(),
            ],
            |r| r.get(0),
        )?)
    }

    /// Story 4.32: the files of `source` held now (no open release), oldest
    /// first.
    pub fn held_files(&self, source: &str) -> Result<Vec<HeldFileRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT f.sha256, (SELECT COUNT(*) FROM start_failure_releases x WHERE x.source_id = f.source_id AND x.sha256 = f.sha256 AND x.file_dev = f.file_dev AND x.file_ino = f.file_ino AND x.file_mtime_ns = f.file_mtime_ns), f.updated_at FROM start_failures f WHERE f.source_id = ?1 AND {HELD_WHERE} ORDER BY f.updated_at, f.rowid"
        ))?;
        let rows = st.query_map(params![source, START_FAILURES_MAX], |r| {
            Ok(HeldFileRow {
                sha256: r.get(0)?,
                releases: r.get(1)?,
                updated_at: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 4.32: the last record `seq` of `source` the step `step_key` of
    /// `workflow` read in an attempt that succeeded; 0 when none did.
    pub fn source_cursor(
        &self,
        workflow: &str,
        step_key: &str,
        source: &str,
    ) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT last_seq FROM source_cursors WHERE workflow = ?1 AND step_key = ?2 AND source_id = ?3",
                params![workflow, step_key, source],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// Story 4.32: the records of `source` after `seq`, oldest first.
    pub fn records_after(
        &self,
        source: &str,
        seq: i64,
    ) -> Result<Vec<SourceRecordRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RECORD_COLUMNS} FROM source_records WHERE source_id = ?1 AND seq > ?2 ORDER BY seq"
        ))?;
        let rows = st.query_map(params![source, seq], record_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 4.32, review round 1 (item 2): the `record` labels the first
    /// started attempt of step `step_key` in run `run_id` journaled, in
    /// journal order; `None` when no attempt of it started in the run.
    pub fn records_of_first_attempt(
        &self,
        run_id: &str,
        step_key: &str,
    ) -> Result<Option<Vec<String>>, StoreError> {
        let first: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM step_runs WHERE run_id = ?1 AND step_key = ?2 AND started_at IS NOT NULL ORDER BY attempt, rowid LIMIT 1",
                params![run_id, step_key],
                |r| r.get(0),
            )
            .optional()?;
        let Some(first) = first else {
            return Ok(None);
        };
        let mut st = self.conn.prepare(
            "SELECT label FROM step_inputs WHERE step_run_id = ?1 AND kind = 'record' ORDER BY id",
        )?;
        let labels = st.query_map(params![first], |r| r.get(0))?;
        Ok(Some(labels.collect::<Result<_, _>>()?))
    }

    /// Story 4.32, review round 1 (item 1; AD-10, AD-43): the records
    /// (Source id, sha256), oldest first, that anything in `seeds` comes
    /// from, computed on read from the journal: each step run's inputs (a
    /// producer's output, a loop-back, a branch, a review note's review step
    /// run, the step run that wrote a row it read, a hand-off it read), a
    /// review step run's producer and payload, and a hand-off's sender and
    /// payload (its output, the step run that wrote its document version,
    /// the step runs that wrote its table's rows up to its snapshot).
    pub fn records_upstream(
        &self,
        seeds: &TraceSeeds,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let json = |v: serde_json::Value| v.to_string();
        let mut st = self.conn.prepare(
            "WITH RECURSIVE walk(kind, id) AS (
               SELECT 's', value FROM json_each(?1)
               UNION SELECT 'd', value FROM json_each(?2)
               UNION SELECT 's', step_run_id FROM row_history
                      WHERE seq IN (SELECT value FROM json_each(?3)) AND step_run_id IS NOT NULL
               UNION SELECT 's', i.from_step_run FROM walk w JOIN step_inputs i ON i.step_run_id = w.id
                      WHERE w.kind = 's' AND i.from_step_run IS NOT NULL
               UNION SELECT 'd', i.from_delivery FROM walk w JOIN step_inputs i ON i.step_run_id = w.id
                      WHERE w.kind = 's' AND i.from_delivery IS NOT NULL
               UNION SELECT 's', h.step_run_id FROM walk w JOIN step_inputs i ON i.step_run_id = w.id
                      JOIN row_history h ON h.seq = i.from_row
                      WHERE w.kind = 's' AND h.step_run_id IS NOT NULL
               UNION SELECT 's', v.review_step_run_id FROM walk w JOIN step_inputs i ON i.step_run_id = w.id
                      JOIN review_verdicts v ON v.id = i.from_verdict
                      WHERE w.kind = 's' AND v.review_step_run_id IS NOT NULL
               UNION SELECT 'd', r.delivery_id FROM walk w JOIN review_inputs r ON r.step_run_id = w.id
                      WHERE w.kind = 's'
               UNION SELECT 's', s.review_of FROM walk w JOIN step_runs s ON s.id = w.id
                      WHERE w.kind = 's' AND s.review_of IS NOT NULL
               UNION SELECT 's', d.from_step_run FROM walk w JOIN handoff_deliveries d ON d.id = w.id
                      WHERE w.kind = 'd'
               UNION SELECT 's', d.payload_step_run FROM walk w JOIN handoff_deliveries d ON d.id = w.id
                      WHERE w.kind = 'd' AND d.payload_step_run IS NOT NULL
               UNION SELECT 's', v.step_run_id FROM walk w JOIN handoff_deliveries d ON d.id = w.id
                      JOIN document_versions v ON v.id = d.payload_document_version
                      WHERE w.kind = 'd'
               UNION SELECT 's', h.step_run_id FROM walk w JOIN handoff_deliveries d ON d.id = w.id
                      JOIN row_history h ON h.table_id = d.payload_table AND h.seq <= d.snapshot_seq
                      WHERE w.kind = 'd' AND h.step_run_id IS NOT NULL
             )
             SELECT source_id, sha256 FROM source_records WHERE seq IN (
               SELECT i.from_record FROM walk w JOIN step_inputs i ON i.step_run_id = w.id
                WHERE w.kind = 's' AND i.from_record IS NOT NULL)
             ORDER BY seq",
        )?;
        let rows = st.query_map(
            params![
                json(serde_json::json!(seeds.step_runs)),
                json(serde_json::json!(seeds.deliveries)),
                json(serde_json::json!(seeds.rows)),
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 4.32: the record a `record` input's label names.
    pub fn record_named(&self, label: &str) -> Result<Option<SourceRecordRow>, StoreError> {
        let Some((source, name, sha)) = am_domain::parse_record_label(label) else {
            return Ok(None);
        };
        let row = self
            .conn
            .query_row(
                &format!(
                    "SELECT {RECORD_COLUMNS} FROM source_records WHERE source_id = ?1 AND sha256 = ?2"
                ),
                params![source, sha],
                record_of,
            )
            .optional()?;
        Ok(row.filter(|r| r.file_name == name))
    }

    /// The load runs of `source`, oldest first.
    pub fn load_runs(&self, source: &str) -> Result<Vec<crate::RunRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {} FROM runs WHERE kind = 'load' AND source_id = ?1 ORDER BY created_at, rowid",
            crate::RUN_COLUMNS
        ))?;
        let rows = st.query_map(params![source], crate::run_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many load runs are `running` (in a process that holds the
    /// project, none but its own).
    pub fn running_loads(&self) -> Result<u32, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM runs WHERE kind = 'load' AND status = 'running'",
            [],
            |r| r.get(0),
        )?)
    }

    /// The load run of `source` that is `running`, if there is one.
    pub fn running_load_of(&self, source: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM runs WHERE kind = 'load' AND source_id = ?1 AND status = 'running'",
                params![source],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// How many loads of `source` started at or after `since` (UTC RFC
    /// 3339, as the store writes times).
    pub fn loads_since(&self, source: &str, since: &str) -> Result<u32, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM runs WHERE kind = 'load' AND source_id = ?1 AND created_at >= ?2",
            params![source, since],
            |r| r.get(0),
        )?)
    }

    /// Story 12.26: the same for a fire of the schedule. A load that a fire
    /// started counts at the time the fire was due, not when its checks
    /// ended: one due at `since` or before is not counted.
    pub fn loads_since_by_fire(&self, source: &str, since: &str) -> Result<u32, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM runs WHERE kind = 'load' AND source_id = ?1 AND created_at >= ?2 AND id NOT IN (SELECT target FROM audit_log WHERE action = 'load.started' AND json_extract(args, '$.scheduled_for') <= ?2)",
            params![source, since],
            |r| r.get(0),
        )?)
    }
}

/// [`SourceState`] over the project's store (AD-39): each lookup on a
/// fresh read-only connection.
pub struct StoreSourceState {
    store: Store,
}

impl StoreSourceState {
    pub fn new(store: &Store) -> StoreSourceState {
        StoreSourceState {
            store: store.handle(),
        }
    }
}

impl SourceState for StoreSourceState {
    fn claim_of(&self, source: &str, sha256: &str) -> Result<Option<ClaimState>, String> {
        self.store
            .reader()
            .and_then(|r| r.claim_of(source, sha256))
            .map_err(|e| e.to_string())
    }
    fn cleanup_of(
        &self,
        source: &str,
        sha256: &str,
    ) -> Result<Option<am_domain::LoadedCleanup>, String> {
        self.store
            .reader()
            .and_then(|r| r.cleanup_of(source, sha256))
            .map_err(|e| e.to_string())
    }
    fn held(
        &self,
        source: &str,
        sha256: &str,
        stamp: &am_domain::FileStamp,
    ) -> Result<bool, String> {
        self.store
            .reader()
            .and_then(|r| r.held(source, sha256, stamp))
            .map_err(|e| e.to_string())
    }
}
