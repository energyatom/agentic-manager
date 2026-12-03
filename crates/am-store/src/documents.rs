//! Document versions and their Draft items (epic 3 story 21; AD-10, AD-28,
//! AD-29, AD-35, AD-43; owner Q5 to Q8).
//!
//! - [`crate::WriteCommand::SettleAndFinishDocumentStep`] is a document
//!   step's success, in one transaction: the call settles, the attempt
//!   finishes `succeeded` with its Markdown as its output (kept once, there:
//!   AD-43), the version is numbered (the document's newest + 1, one per
//!   succeeded attempt: the owner's approved deviation from "one version per
//!   run", Q7) and stored, and one Draft item is raised on the attempt (its
//!   payload the attempt, AD-28).
//! - The writer refuses, with nothing written: an attempt that is not
//!   `running`, one whose journaled document is not the command's (or that
//!   journaled none), Markdown that [`markdown_refusal`] refuses, an
//!   expected version that is not the document's newest + 1
//!   ([`crate::StoreError::StaleVersion`]), and an item that is not a Draft
//!   on the attempt. Only an `Actor::System` sends it (AD-28: only the app
//!   itself raises an Inbox item).
//! - Review round 2: a document attempt never ends `succeeded` or
//!   `looped_back` any other way (it may fail or be cancelled): `FinishStep`,
//!   `SettleAndFinishStep`, a loop-back (`SettleAndLoopBack`, a gate's
//!   return) and, as a backstop, `ApplyResolution`'s approve all refuse
//!   it; and since round 3 it never waits on a Review (`PauseStep` refuses
//!   one), whose approve would finish it. A Draft is raised only on an
//!   attempt a version names; and once a version names an attempt, its
//!   output and status never change (0012's trigger).
//! - A version carries the attempt's taint at its finish, and its Draft at
//!   least that (AD-10: marked at rest; it never lowers).
//! - Audit (AD-25): the step's finish keeps 3.5's `output_sha256` through
//!   the existing entry; `document.versioned` holds ids, the version, the
//!   taint and the byte count, never the Markdown and no hash of it.
//!
//! A Draft is dismissed only by a person, through
//! [`crate::Writer::resolve_inbox_item`] (story 3.4's Human-only path).

use am_domain::documents::{DocumentFault, DocumentWrite, document_fault};
use am_domain::{Actor, InboxKind, StepStatus, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::{
    Entry, NewInboxItem, Reader, StepState, StoreError, audit, call_of_step, create_item,
    finish_step, flag, now_ts, require, run_open_to, settle, settled_and_finished, step_of,
    taint_of,
};

/// The most bytes a document version's Markdown may hold: 1 MiB (am-domain's
/// one document check, story 3.20's D9).
pub use am_domain::documents::DOCUMENT_MAX_BYTES;

/// Why `markdown` cannot be a document version, in words naming the rule
/// and never quoting the text; `None` when it can: am-domain's one document
/// check ([`document_fault`]: not empty after trimming, no NUL, at most
/// [`DOCUMENT_MAX_BYTES`] bytes). The engine's check and the writer's are
/// this one.
pub fn markdown_refusal(markdown: &str) -> Option<String> {
    document_fault(markdown).map(|fault| match fault {
        DocumentFault::Empty => {
            "its final message is empty or only whitespace, so it is no document".to_string()
        }
        DocumentFault::Nul => {
            "its final message holds a NUL character, which a document never holds".to_string()
        }
        DocumentFault::TooLarge { bytes } => format!(
            "its final message is {bytes} bytes, past the {DOCUMENT_MAX_BYTES} bytes (1 MiB) a document version may hold"
        ),
    })
}

/// One version of a document (AD-29, AD-35): the producing attempt names
/// its Markdown, which is never copied here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentVersionRecord {
    pub id: String,
    pub document_id: String,
    /// 1, 2, 3, … per document, in commit order.
    pub version: i64,
    pub run_id: String,
    pub attempt: i64,
    /// The producing attempt.
    pub step_run_id: String,
    /// The attempt's taint at its finish (AD-10 (c)).
    pub taint: Taint,
    /// The Markdown's size in bytes.
    pub bytes: i64,
    pub created_at: String,
    /// Story 3.20 (D3, D4): the call sequence of the attempt's `write_document`
    /// record that holds the Markdown, or `None` when the attempt made no
    /// write and its output is the Markdown (3.21).
    pub source_call_seq: Option<i64>,
    /// Story 3.16b (AD-29 "Held versions"): `unreviewed`, `awaiting_review`,
    /// `approved`, `returned` or `failed`; only `unreviewed` and `approved`
    /// are current and read.
    pub review: String,
}

/// The review states a version is current, handed off and read in.
const CURRENT: &str = "review IN ('unreviewed', 'approved')";

/// The words of a version's Draft item (AD-28): the engine's when it
/// writes an unreviewed version, the store's when an approve raises a
/// held version's Draft; ids, numbers and config ids only.
pub fn draft_words(document: &str, version: i64, step_key: &str, run_id: &str) -> (String, String) {
    (
        format!("Draft: {document} version {version}"),
        format!(
            "Step `{step_key}` wrote version {version} of {document} in run {run_id}. Drafts only: Agentic Manager never sends it."
        ),
    )
}

/// Story 3.16b: the held version of the producer `step_run_id` (if any)
/// leaves `awaiting_review` as its producer leaves `waiting_review` for
/// `status`: `succeeded` approves it and raises its Draft (the entry
/// returned), `looped_back` returns it, anything else fails it.
pub(crate) fn end_hold(
    tx: &Transaction,
    step_run_id: &str,
    status: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let review = match status {
        "succeeded" => "approved",
        "looped_back" => "returned",
        _ => "failed",
    };
    let held: Option<(String, i64, i64)> = tx
        .query_row(
            "SELECT document_id, version, taint FROM document_versions WHERE step_run_id = ?1 AND review = 'awaiting_review'",
            params![step_run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((document, version, taint)) = held else {
        return Ok(Vec::new());
    };
    tx.execute(
        "UPDATE document_versions SET review = ?2 WHERE step_run_id = ?1 AND review = 'awaiting_review'",
        params![step_run_id, review],
    )?;
    let mut entries: Vec<Entry> = vec![(
        "document.reviewed".into(),
        format!("document:{document}"),
        Some(json!({"review": review, "step_run_id": step_run_id, "version": version})),
    )];
    if review == "approved" {
        let step = step_of(tx, step_run_id)?;
        let (title, body) = draft_words(&document, version, &step.step_key, &step.run_id);
        let item = NewInboxItem {
            id: crate::new_id(),
            kind: InboxKind::Draft,
            payload: Some(step.id.clone()),
            taint: taint_of(taint),
            title,
            body,
            max_returns: None,
        };
        entries.push(create_item(tx, &step, &item, now)?);
    }
    Ok(entries)
}

/// Story 3.16b: every held version of the run `run_id` fails (a stop),
/// each audited `document.reviewed` as [`end_hold`] audits it.
pub(crate) fn fail_held(tx: &Transaction, run_id: &str) -> Result<Vec<Entry>, StoreError> {
    let held: Vec<(String, i64, String)> = tx
        .prepare(
            "SELECT document_id, version, step_run_id FROM document_versions WHERE run_id = ?1 AND review = 'awaiting_review' ORDER BY rowid",
        )?
        .query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    tx.execute(
        "UPDATE document_versions SET review = 'failed' WHERE run_id = ?1 AND review = 'awaiting_review'",
        params![run_id],
    )?;
    Ok(held
        .into_iter()
        .map(|(document, version, step_run_id)| {
            (
                "document.reviewed".into(),
                format!("document:{document}"),
                Some(json!({"review": "failed", "step_run_id": step_run_id, "version": version})),
            )
        })
        .collect())
}

/// What [`settle_and_finish`] takes: the command's fields.
pub(crate) struct DocumentFinish<'a> {
    pub call_id: &'a str,
    pub usage: Option<am_domain::Usage>,
    pub step_run_id: &'a str,
    pub output: &'a str,
    pub version_id: &'a str,
    pub document_id: &'a str,
    pub expected_version: i64,
    pub item: &'a NewInboxItem,
}

/// The document an attempt journaled when it started (`None`: none).
pub(crate) fn journaled_document(
    conn: &Connection,
    step_run_id: &str,
) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT writes_document FROM step_runs WHERE id = ?1",
            params![step_run_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// Review round 2 (AD-29): a document attempt ends `succeeded` only through
/// [`crate::WriteCommand::SettleAndFinishDocumentStep`], with its version,
/// and never `looped_back`; any other finish to `status` of the attempt
/// `step` that journaled a document is refused (`failed` and `cancelled`
/// stay allowed).
pub(crate) fn refuse_other_success(
    tx: &Transaction,
    step: &StepState,
    status: &str,
) -> Result<(), StoreError> {
    if !matches!(status, "succeeded" | "looped_back") {
        return Ok(());
    }
    let Some(document) = journaled_document(tx, &step.id)? else {
        return Ok(());
    };
    Err(StoreError::Invalid(format!(
        "refused: step run {} ({} attempt {}) versions the document `{document}`, so it succeeds only with its version and never ends `{status}` otherwise (it may fail); nothing was changed",
        step.id, step.step_key, step.attempt
    )))
}

/// Review round 3 (G1; AD-8, AD-28, AD-29): an attempt that journaled a
/// document never waits on a Review item, since a person's approve of it
/// would finish the attempt `succeeded` with no version. Any other kind
/// (a Question) is left to its own rules.
pub(crate) fn refuse_review_on_document(
    tx: &Transaction,
    step: &StepState,
    kind: InboxKind,
) -> Result<(), StoreError> {
    if kind != InboxKind::Review {
        return Ok(());
    }
    let Some(document) = journaled_document(tx, &step.id)? else {
        return Ok(());
    };
    Err(StoreError::Invalid(format!(
        "refused: step run {} ({} attempt {}) versions the document `{document}`, and a document step never waits on a Review (an approve would finish it with no version); nothing was changed",
        step.id, step.step_key, step.attempt
    )))
}

/// Review round 2 (AD-28, AD-29): a Draft item is raised only on an attempt
/// a version names, in the transaction that stored the version.
pub(crate) fn refuse_draft_without_version(
    tx: &Transaction,
    step: &StepState,
) -> Result<(), StoreError> {
    let versioned: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM document_versions WHERE step_run_id = ?1)",
        params![step.id],
        |r| r.get(0),
    )?;
    if versioned {
        return Ok(());
    }
    Err(StoreError::Invalid(format!(
        "refused: a Draft item is raised only with the document version its attempt wrote, and no version names step run {} ({} attempt {}); nothing was changed",
        step.id, step.step_key, step.attempt
    )))
}

/// [`crate::WriteCommand::SettleAndFinishDocumentStep`] in the caller's
/// transaction (the actor was checked: only the app's engine raises an
/// Inbox item); its audit entries.
pub(crate) fn settle_and_finish(
    tx: &Transaction,
    f: &DocumentFinish,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let refuse = |why: String| {
        Err(StoreError::Invalid(format!(
            "refused: {why}; nothing was changed"
        )))
    };
    let step = step_of(tx, f.step_run_id)?;
    require(&step, &[StepStatus::Running], "finishes")?;
    match journaled_document(tx, f.step_run_id)? {
        Some(declared) if declared == f.document_id => {}
        Some(declared) => {
            return refuse(format!(
                "step run {} ({} attempt {}) versions the document `{declared}`, journaled when it started, not `{}`",
                step.id, step.step_key, step.attempt, f.document_id
            ));
        }
        None => {
            return refuse(format!(
                "step run {} ({} attempt {}) journaled no document when it started, so it versions none",
                step.id, step.step_key, step.attempt
            ));
        }
    }
    // D4: the writer picks the source, the attempt's newest write of its
    // document; with none, the output with 3.21's check.
    let source: Option<(i64, i64, i64)> = tx
        .query_row(
            "SELECT call_seq, bytes, taint FROM document_writes WHERE step_run_id = ?1 AND document_id = ?2 ORDER BY call_seq DESC LIMIT 1",
            params![f.step_run_id, f.document_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if source.is_none()
        && let Some(why) = markdown_refusal(f.output)
    {
        return refuse(format!("step run {}: {why}", step.id));
    }
    // Review round 2: the number the Draft's words name is the one this
    // transaction gives (the document's newest + 1).
    let next: i64 = tx.query_row(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM document_versions WHERE document_id = ?1",
        params![f.document_id],
        |r| r.get(0),
    )?;
    if f.expected_version != next {
        return Err(StoreError::StaleVersion {
            document_id: f.document_id.to_string(),
            expected: f.expected_version,
            next,
        });
    }
    if f.item.kind != InboxKind::Draft || f.item.payload.as_deref() != Some(f.step_run_id) {
        return refuse(format!(
            "a document version raises one Draft item whose payload is its own attempt, step run {}",
            step.id
        ));
    }
    call_of_step(tx, f.call_id, f.step_run_id)?;
    let settled = settle(tx, f.call_id, f.usage, now)?;
    let output = Some(f.output.to_string());
    // Story 3.16b: a reviewed attempt waits, its version held and its Draft
    // raised only by the approve ([`end_hold`]).
    let held = crate::review::holds(tx, f.step_run_id)?;
    let (status, review) = if held {
        crate::review::finish_held(tx, f.step_run_id, &output, now)?;
        ("waiting_review", "awaiting_review")
    } else {
        finish_step(tx, f.step_run_id, "succeeded", &output, now)?;
        ("succeeded", "unreviewed")
    };
    // The attempt's taint at its finish, as committed (AD-10 (c)).
    let finished = step_of(tx, f.step_run_id)?;
    let version = next;
    // Review round 1, R2: the version carries at least its record's own
    // taint too (defence in depth; the record already holds the attempt's).
    let (source_call_seq, bytes, taint) = match source {
        Some((seq, bytes, record)) => (Some(seq), bytes, finished.taint.raise(taint_of(record))),
        None => (None, f.output.len() as i64, finished.taint),
    };
    tx.execute(
        "INSERT INTO document_versions (id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at, source_call_seq, review) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            f.version_id,
            f.document_id,
            version,
            finished.run_id,
            finished.attempt,
            f.step_run_id,
            flag(taint),
            bytes,
            now,
            source_call_seq,
            review
        ],
    )?;
    // The Draft carries at least the version's taint (`create_item` raises
    // it to the attempt's, which is the version's).
    let item = NewInboxItem {
        taint: f.item.taint.raise(taint),
        ..f.item.clone()
    };
    let mut entries: Vec<Entry> = vec![settled_and_finished(
        f.call_id,
        &settled,
        f.step_run_id,
        status,
        &output,
    )];
    let mut args = json!({
        "attempt": finished.attempt,
        "bytes": bytes,
        "document_id": f.document_id,
        "run_id": finished.run_id,
        "source": if source_call_seq.is_some() { "call" } else { "output" },
        "step_run_id": f.step_run_id,
        "review": review,
        "taint": flag(taint),
        "version": version,
        "version_id": f.version_id,
    });
    if let (Some(seq), Some(map)) = (source_call_seq, args.as_object_mut()) {
        map.insert("call_seq".into(), Value::from(seq));
    }
    entries.push((
        "document.versioned".into(),
        format!("document:{}", f.document_id),
        Some(args),
    ));
    if !held {
        entries.push(create_item(tx, &finished, &item, now)?);
    }
    Ok(entries)
}

const VERSION_COLUMNS: &str = "id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at, source_call_seq, review";

fn version_record(r: &rusqlite::Row) -> rusqlite::Result<DocumentVersionRecord> {
    Ok(DocumentVersionRecord {
        id: r.get(0)?,
        document_id: r.get(1)?,
        version: r.get(2)?,
        run_id: r.get(3)?,
        attempt: r.get(4)?,
        step_run_id: r.get(5)?,
        taint: taint_of(r.get(6)?),
        bytes: r.get(7)?,
        created_at: r.get(8)?,
        source_call_seq: r.get(9)?,
        review: r.get(10)?,
    })
}

impl Reader {
    /// Every version of `document_id`, in version order (story 3.21); empty
    /// for a document with none. Holds no Markdown: a version's text is its
    /// producing attempt's output.
    pub fn document_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionRecord>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {VERSION_COLUMNS} FROM document_versions WHERE document_id = ?1 ORDER BY version"
        ))?;
        let rows = st.query_map(params![document_id], version_record)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The newest current version number of `document_id` (story 3.16b:
    /// `unreviewed` or `approved`), `None` for a document with none.
    pub fn latest_document_version(&self, document_id: &str) -> Result<Option<i64>, StoreError> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT MAX(version) FROM document_versions WHERE document_id = ?1 AND {CURRENT}"
            ),
            params![document_id],
            |r| r.get(0),
        )?)
    }

    /// The number the next version of `document_id` takes: every version
    /// counts, held ones too (review round 2, story 3.16b): the engine words
    /// a Draft with it and sends it as the version it expects.
    pub fn next_document_version(&self, document_id: &str) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM document_versions WHERE document_id = ?1",
            params![document_id],
            |r| r.get(0),
        )?)
    }

    /// Story 3.16b: the run `run_id`'s version of `document_id`, its newest
    /// current one (`unreviewed` or `approved`); `None` while it has none.
    pub fn run_document_version(
        &self,
        run_id: &str,
        document_id: &str,
    ) -> Result<Option<DocumentVersionRecord>, StoreError> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {VERSION_COLUMNS} FROM document_versions WHERE run_id = ?1 AND document_id = ?2 AND {CURRENT} ORDER BY version DESC LIMIT 1"
                ),
                params![run_id, document_id],
                version_record,
            )
            .optional()?)
    }

    /// The version the attempt `step_run_id` wrote, if any (story 3.21):
    /// how `agentic gate` names a Draft's document and version.
    pub fn document_version_of(
        &self,
        step_run_id: &str,
    ) -> Result<Option<DocumentVersionRecord>, StoreError> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {VERSION_COLUMNS} FROM document_versions WHERE step_run_id = ?1"),
                params![step_run_id],
                version_record,
            )
            .optional()?)
    }

    /// The data-free receipt of the `write_document` record at (`step_run_id`,
    /// `call_seq`), `None` when there is none (story 3.20): what a result is
    /// rebuilt from. It holds no Markdown.
    pub fn document_write_receipt(
        &self,
        step_run_id: &str,
        call_seq: i64,
    ) -> Result<Option<DocumentWriteReceipt>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT tool_call_id, document_id, call_seq FROM document_writes WHERE step_run_id = ?1 AND call_seq = ?2",
                params![step_run_id, call_seq],
                |r| {
                    Ok(DocumentWriteReceipt {
                        tool_call_id: r.get(0)?,
                        document_id: r.get(1)?,
                        call_seq: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// True when the attempt `step_run_id` holds a `write_document` record
    /// (story 3.20, D4): the engine then skips its own check of the final
    /// message, which is no longer the version's source. Data-free.
    pub fn has_document_write(&self, step_run_id: &str) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM document_writes WHERE step_run_id = ?1)",
            params![step_run_id],
            |r| r.get(0),
        )?)
    }

    /// The Markdown of the version `version_id` (story 3.20): its source
    /// record's, or its attempt's output when it has none; `None` for an
    /// unknown version and (story 3.16b) one that is not current. A Markdown
    /// reader: shipped code names it only in am-store and `agentic gate`
    /// (`cargo xtask check-deps`).
    pub fn document_version_text(&self, version_id: &str) -> Result<Option<String>, StoreError> {
        self.version_markdown(version_id, CURRENT)
    }

    /// The Markdown of the version `version_id` while its review state
    /// meets `review` (a fixed condition on `review`, never a value read
    /// from a row).
    pub(crate) fn version_markdown(
        &self,
        version_id: &str,
        review: &str,
    ) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT CASE WHEN v.source_call_seq IS NULL THEN s.output ELSE w.markdown END
                 FROM document_versions v
                 JOIN step_runs s ON s.id = v.step_run_id
                 LEFT JOIN document_writes w
                   ON w.step_run_id = v.step_run_id AND w.call_seq = v.source_call_seq
                 WHERE v.id = ?1 AND v.{review}"
                ),
                params![version_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Story 3.15 (AD-29 as amended, owner 2026-12-02): the Markdown of the
    /// document version the delivery `delivery_id` carries, by the same
    /// join as [`Reader::document_version_text`]; `None` for a delivery
    /// that carries no version. Its one shipped caller outside am-store is
    /// the engine's hand-off input assembly (`cargo xtask check-deps`).
    pub fn delivered_document_text(&self, delivery_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT CASE WHEN v.source_call_seq IS NULL THEN s.output ELSE w.markdown END
                 FROM handoff_deliveries d
                 JOIN document_versions v ON v.id = d.payload_document_version
                 JOIN step_runs s ON s.id = v.step_run_id
                 LEFT JOIN document_writes w
                   ON w.step_run_id = v.step_run_id AND w.call_seq = v.source_call_seq
                 WHERE d.id = ?1",
                params![delivery_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }
}

/// The data-free receipt of one `write_document` record (story 3.20): ids
/// and the call sequence, never the Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentWriteReceipt {
    pub tool_call_id: String,
    pub document_id: String,
    pub call_seq: i64,
}

/// The tool a document write answers.
const DOCUMENT_TOOL: &str = "write_document";
/// The label of its engine result (AD-10 as amended 2026-12-01).
const ENGINE_LABEL: &str = "tool:write_document";

fn refused(words: String) -> StoreError {
    StoreError::Invalid(format!("refused: {words}; nothing was changed"))
}

/// The document command (story 3.20; AD-8, AD-10, AD-24, AD-25, AD-29), in
/// its own transaction: the record, the call's `succeeded` finish with its
/// `engine` result, and `document.written`. A key that holds this write
/// again is a replay and writes nothing; anything else at the key is
/// refused.
pub(crate) fn apply_document_write(
    conn: &mut Connection,
    actor: &Actor,
    write: &DocumentWrite,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let at: Option<(String, String, bool)> = tx
        .query_row(
            "SELECT tool_call_id, document_id, markdown = ?3 FROM document_writes WHERE step_run_id = ?1 AND call_seq = ?2",
            params![write.step_run_id, write.call_seq, write.markdown],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((tool_call_id, document, same_text)) = at {
        let step = step_of(&tx, &write.step_run_id)?;
        let seat = journaled_seat(&tx, &step.id)?;
        the_attempts_seat(actor, &step, seat.as_deref())?;
        if tool_call_id == write.tool_call_id && document == write.document_id && same_text {
            return Ok(());
        }
        return Err(refused(format!(
            "call {} of step run {} holds the write of tool call {tool_call_id}, and this write is not that write again (another tool call, document or text), so it is no replay of it",
            write.call_seq, write.step_run_id
        )));
    }
    let now = now_ts();
    let args = checked_write(&tx, actor, write, &now)?;
    audit::append(
        &tx,
        actor,
        "document.written",
        &format!("document:{}", write.document_id),
        "ok",
        Some(&args),
        &now,
    )?;
    tx.commit()?;
    Ok(())
}

/// Checks the write against the journal, then writes its record and its
/// call's finish; the audit entry's arguments.
fn checked_write(
    tx: &Transaction,
    actor: &Actor,
    write: &DocumentWrite,
    now: &str,
) -> Result<Value, StoreError> {
    let step = step_of(tx, &write.step_run_id)?;
    let seat = journaled_seat(tx, &step.id)?;
    the_attempts_seat(actor, &step, seat.as_deref())?;
    if step.status != StepStatus::Running {
        return Err(refused(format!(
            "step run {} ({} attempt {}) is {}, and only a running attempt writes a document",
            step.id,
            step.step_key,
            step.attempt,
            step.status.as_str()
        )));
    }
    run_open_to(tx, &step, "writes a document")?;
    issued_call(tx, write)?;
    // The words name the attempt's journaled document, never the write's.
    match journaled_document(tx, &step.id)? {
        Some(d) if d == write.document_id => {}
        Some(d) => {
            return Err(refused(format!(
                "step run {} writes only the document `{d}`, and this write names another (AD-29)",
                step.id
            )));
        }
        None => {
            return Err(refused(format!(
                "step run {} declares no document, so it writes none (AD-29)",
                step.id
            )));
        }
    }
    if let Some(fault) = document_fault(&write.markdown) {
        let rule = match fault {
            DocumentFault::Empty => "is empty or only whitespace".to_string(),
            DocumentFault::Nul => "holds a NUL character".to_string(),
            DocumentFault::TooLarge { bytes } => format!(
                "is {bytes} bytes, past the {DOCUMENT_MAX_BYTES} bytes (1 MiB) a document may hold"
            ),
        };
        return Err(StoreError::DocumentRefused(format!(
            "refused: the draft {rule}, so it is no document; nothing was changed"
        )));
    }
    let taint = step.taint.raise(write.taint);
    let bytes = write.markdown.len() as i64;
    tx.execute(
        "INSERT INTO document_writes (tool_call_id, step_run_id, call_seq, document_id, markdown, bytes, taint, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            write.tool_call_id,
            write.step_run_id,
            write.call_seq,
            write.document_id,
            write.markdown,
            bytes,
            flag(taint),
            now
        ],
    )?;
    let finished = tx.execute(
        "UPDATE tool_calls SET status = 'succeeded', finished_at = ?2, result_kind = 'engine', result_label = ?3 WHERE id = ?1 AND status = 'issued'",
        params![write.tool_call_id, now, ENGINE_LABEL],
    )?;
    if finished != 1 {
        return Err(refused(format!(
            "tool call {} is not an issued call",
            write.tool_call_id
        )));
    }
    Ok(json!({
        "bytes": bytes,
        "call_seq": write.call_seq,
        "document_id": write.document_id,
        "run_id": step.run_id,
        "step_run_id": write.step_run_id,
        "taint": flag(taint),
        "tool_call_id": write.tool_call_id,
    }))
}

/// The seat the attempt journaled when it started.
fn journaled_seat(conn: &Connection, step_run_id: &str) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT seat FROM step_runs WHERE id = ?1",
            params![step_run_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// AD-24, AD-29: only the attempt's own seat writes its document.
fn the_attempts_seat(
    actor: &Actor,
    step: &StepState,
    seat: Option<&str>,
) -> Result<(), StoreError> {
    let Actor::Seat {
        seat: by,
        run,
        step: key,
    } = actor
    else {
        return Err(refused(format!(
            "only the seat running step run {} writes its document (AD-29), and {} is not a seat",
            step.id,
            actor.describe()
        )));
    };
    if run.to_string() != step.run_id || *key != step.step_key || Some(by.as_str()) != seat {
        return Err(refused(format!(
            "{} is not the seat running step run {} ({} attempt {} of run {}), which alone writes its document (AD-29)",
            actor.describe(),
            step.id,
            step.step_key,
            step.attempt,
            step.run_id
        )));
    }
    Ok(())
}

/// The call at the write's key is an `issued` `write_document` call with
/// the write's tool call id.
fn issued_call(conn: &Connection, write: &DocumentWrite) -> Result<(), StoreError> {
    let call: Option<(String, String, String)> = conn
        .query_row(
            "SELECT id, tool, status FROM tool_calls WHERE step_run_id = ?1 AND call_seq = ?2",
            params![write.step_run_id, write.call_seq],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let at = format!("call {} of step run {}", write.call_seq, write.step_run_id);
    let Some((id, tool, status)) = call else {
        return Err(refused(format!("{at} journaled no tool call")));
    };
    if id != write.tool_call_id {
        return Err(refused(format!(
            "the tool call at {at} is {id}, not {}",
            write.tool_call_id
        )));
    }
    if tool != DOCUMENT_TOOL {
        return Err(refused(format!(
            "the tool call at {at} is not a {DOCUMENT_TOOL} call"
        )));
    }
    if status != "issued" {
        return Err(refused(format!(
            "the tool call at {at} is {status}, and a document is written only for an issued call"
        )));
    }
    Ok(())
}
