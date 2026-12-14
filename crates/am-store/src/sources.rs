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

use am_domain::{
    Actor, ClaimState, InboxKind, SourceState, Taint, UntrustedContent, UntrustedData,
};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde_json::json;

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
    /// A load run of `source_id` (`running`, its step `running`); refused
    /// while another load of the Source runs, and while Stop everything
    /// holds for anyone but a person.
    Begin {
        run_id: String,
        step_run_id: String,
        source_id: String,
        origin: String,
    },
    /// Claims a file's content before it is read: a new claim, or the one
    /// retry of a claim whose load ended without committing it.
    Claim {
        run_id: String,
        source_id: String,
        sha256: String,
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
        record: Box<NewSourceRecord>,
    },
    /// The claim `failed` with `reason` (fixed words; the file stays);
    /// `retry` when the cause was outside the file, so the next load claims
    /// the content again.
    Fail {
        run_id: String,
        source_id: String,
        sha256: String,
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

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

fn system_only(actor: &Actor, what: &str) -> Result<(), StoreError> {
    if matches!(actor, Actor::System { .. }) {
        Ok(())
    } else {
        Err(refused(format!(
            "only the app's load runner {what}; {} cannot",
            actor.describe()
        )))
    }
}

fn hash_ok(h: &str) -> Result<(), StoreError> {
    if crate::is_sha256_hex(h) {
        Ok(())
    } else {
        Err(refused(
            "a content hash is 64 lowercase hex characters (sha256)".into(),
        ))
    }
}

/// The running load run `run_id` of `source_id`.
fn running_load(tx: &Transaction, run_id: &str, source_id: &str) -> Result<(), StoreError> {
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

/// Applies one load command in the writer's transaction.
pub(crate) fn apply(
    tx: &Transaction,
    actor: &Actor,
    cmd: &LoadCommand,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    match cmd {
        LoadCommand::EndInterrupted => {
            system_only(actor, "ends an interrupted load")?;
            let ids: Vec<(String, String)> = {
                let mut st = tx.prepare(
                    "SELECT r.id, s.id FROM runs r JOIN step_runs s ON s.run_id = r.id WHERE r.kind = 'load' AND r.status = 'running'",
                )?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?
            };
            let mut entries = Vec::new();
            for (run, step) in ids {
                tx.execute(
                    "UPDATE step_runs SET status = 'failed', output = ?2, finished_at = ?3, updated_at = ?3 WHERE id = ?1 AND status = 'running'",
                    params![step, "interrupted: the process ended before the load finished", now],
                )?;
                crate::finish_run(tx, &run, "failed", now)?;
                entries.push((
                    "load.interrupted".into(),
                    run,
                    Some(json!({"status": "failed"})),
                ));
            }
            Ok(entries)
        }
        LoadCommand::Begin {
            run_id,
            step_run_id,
            source_id,
            origin,
        } => {
            // The origin follows the actor: only a person's load is
            // `manual` (and passes Stop everything); the app's is `trigger`.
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
            tx.execute(
                "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, kind, source_id) VALUES (?1, ?2, ?3, 'running', ?4, ?4, 'load', ?5)",
                params![run_id, format!("source:{source_id}"), origin, now, source_id],
            )?;
            tx.execute(
                "INSERT INTO step_runs (id, run_id, step_key, seq, status, updated_at) VALUES (?1, ?2, ?3, 0, 'queued', ?4)",
                params![step_run_id, run_id, LOAD_STEP, now],
            )?;
            tx.execute(
                "UPDATE step_runs SET status = 'running', started_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![step_run_id, now],
            )?;
            Ok(vec![(
                "load.started".into(),
                run_id.clone(),
                Some(json!({"source": source_id, "origin": origin})),
            )])
        }
        LoadCommand::Claim {
            run_id,
            source_id,
            sha256,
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
                Some(json!({"sha256": sha256, "claims": claims})),
            )])
        }
        LoadCommand::Commit {
            run_id,
            cleanup,
            stamp,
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
            tx.execute(
                "INSERT INTO source_items (source_id, item_key, sha256, last_load_run, first_seen_at, last_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT (source_id, item_key) DO UPDATE SET sha256 = excluded.sha256, last_load_run = excluded.last_load_run, last_seen_at = excluded.last_seen_at",
                params![
                    record.source_id,
                    format!("file:{}", record.file_name),
                    record.sha256,
                    run_id,
                    now
                ],
            )?;
            Ok(vec![(
                "load.record_stored".into(),
                record.id.clone(),
                Some(json!({
                    "run": run_id,
                    "kind": record.kind,
                    "sha256": record.sha256,
                    "taint": 1,
                })),
            )])
        }
        LoadCommand::Fail {
            run_id,
            source_id,
            sha256,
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
                Some(json!({"sha256": sha256, "retry": retry, "start_failed": start_failed})),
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
            let failures: Option<u32> = tx.query_row(
                "INSERT INTO start_failures (source_id, sha256, file_dev, file_ino, file_mtime_ns, failures, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6) ON CONFLICT (source_id, sha256, file_dev, file_ino, file_mtime_ns) DO UPDATE SET failures = failures + 1, updated_at = ?6 WHERE failures < 3 RETURNING failures",
                file,
                |r| r.get(0),
            ).optional()?;
            entries.push((
                "load.start_failed".into(),
                run_id.clone(),
                Some(json!({"sha256": sha256, "failures": failures})),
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
            let mut entries = Vec::new();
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
                Some(json!({"sha256": sha256, "ran": ran})),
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
    }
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
            "SELECT EXISTS (SELECT 1 FROM start_failures WHERE source_id = ?1 AND sha256 = ?2 AND file_dev = ?3 AND file_ino = ?4 AND file_mtime_ns = ?5 AND failures >= ?6)",
            params![
                source,
                sha256,
                stamp.dev as i64,
                stamp.ino as i64,
                stamp.mtime_key(),
                START_FAILURES_MAX
            ],
            |r| r.get(0),
        )?)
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

    /// How many loads of `source` started at or after `since` (UTC RFC
    /// 3339, as the store writes times).
    pub fn loads_since(&self, source: &str, since: &str) -> Result<u32, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM runs WHERE kind = 'load' AND source_id = ?1 AND created_at >= ?2",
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
