//! Epic 3 story 16 (AD-8, AD-9, AD-10, AD-16, AD-24, AD-28, AD-36, AD-42;
//! DR-126, DR-247; owner answers of 2026-12-02, Q1 to Q5, conditions C1 to
//! C4): review gates on hand-offs, at the store.
//!
//! A hand-off declared with a review is pinned with its run. The success of
//! its producing attempt ends it `waiting_review` and writes its delivery
//! held ([`crate::handoff::on_success`]); nothing reads, delivers or starts
//! a held delivery. An AI reviewer's review step run (`<step>.review`)
//! reads that one delivery and commits one verdict, in one transaction with
//! its effect; a person reviewer's Review item is resolved only by 3.4's
//! Human resolve and applied by `ApplyResolution`. Every command here is
//! `System(engine)`'s, and none names an Inbox item to resolve (C1):
//!
//! ```compile_fail
//! // `CommitReview` has no field naming an item to resolve, answer or apply.
//! let _ = am_store::WriteCommand::CommitReview {
//!     review_step_run_id: String::new(),
//!     settle: None,
//!     output: None,
//!     outcome: am_store::ReviewOutcome::TimedOut,
//!     item: None,
//!     item_id: String::new(),
//! };
//! ```

use am_domain::config_names::is_config_id;
use am_domain::{Actor, InboxKind, StepStatus, Taint};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use crate::{
    CallSettlement, Entry, InboxItemRow, NewInboxItem, Reader, StepInput, StepState, StoreError,
    flag, taint_of,
};

/// A hand-off's review as a run pins it (AD-16): the reviewer seat and its
/// team (config ids), whether it is a person, `max_returns` (0 to 5) and
/// the timeout (1 s to 7 days, `None`: none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReview {
    pub seat: String,
    pub team: String,
    pub person: bool,
    pub max_returns: u32,
    pub timeout_ms: Option<i64>,
}

/// What a review step run's reply came to (C4, owner Q1 (a)): a verdict the
/// grammar read, an unclear reply after its one repair (a return with no
/// note, counted), the review's timeout or an infrastructure failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewOutcome {
    Approve {
        note: Option<String>,
    },
    Return {
        note: String,
        branch: Option<String>,
    },
    Reject {
        note: String,
    },
    Unclear {
        code: String,
    },
    TimedOut,
    Failed {
        code: String,
    },
}

/// One verdict, as journaled (`review_verdicts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerdictRow {
    pub id: String,
    pub run_id: String,
    pub producer_step_run_id: String,
    pub review_step_run_id: Option<String>,
    pub item_id: Option<String>,
    pub delivery_id: String,
    pub verdict: String,
    pub code: Option<String>,
    pub note: Option<String>,
    pub branch: Option<String>,
    pub actor: Actor,
    pub taint: Taint,
    pub return_no: i64,
    pub created_at: String,
    /// Story 3.16b (AD-42): the document version the reviewer was shown,
    /// the held delivery's; `None` for any other payload.
    pub version_id: Option<String>,
    /// Story 4.22 (AD-42 "Reviewer sees the producing step's inputs"):
    /// the producing attempt whose own edges the reviewer was shown, the
    /// kinds shown (sorted, joined by `,`; empty when none) and the bytes
    /// of payload plus inputs, copied from the review's shown record;
    /// `None` when it recorded none.
    pub shown_attempt: Option<String>,
    pub shown_kinds: Option<String>,
    pub shown_bytes: Option<i64>,
}

/// Story 4.26 (AD-42 *Escalation to a person*): one AI reviewer's return
/// shown on the escalated Review item: its return number, the producing
/// attempt it returned, `return` or `unclear`, the note (untrusted model
/// text; none on an unclear one) and the unclear code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscalationNote {
    pub return_no: i64,
    pub attempt: i64,
    pub verdict: String,
    pub note: Option<String>,
    pub code: Option<String>,
    pub taint: Taint,
}

/// A person reviewer's open Review item past its due time (Q3): journal
/// values and config ids only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverdueReview {
    pub item_id: String,
    pub run_id: String,
    pub step_key: String,
    pub reviewer: String,
    pub due_at: String,
}

/// The longest note a verdict carries (characters; the grammar's limit).
const NOTE_MAX_CHARS: usize = 4000;
/// The timeout's range, in milliseconds (1 s to 7 days).
const TIMEOUT_MS: std::ops::RangeInclusive<i64> = 1000..=604_800_000;

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

/// A declaration's review, checked when it is pinned (S13).
pub(crate) fn check_pin(r: &NewReview) -> Result<(), StoreError> {
    if !is_config_id(&r.seat) || !is_config_id(&r.team) {
        return Err(refused(
            "a hand-off's review names its seat and team by config ids, and one is not".into(),
        ));
    }
    if r.max_returns > 5 {
        return Err(refused(format!(
            "a review's max_returns is 0 to 5, not {}",
            r.max_returns
        )));
    }
    if let Some(t) = r.timeout_ms
        && !TIMEOUT_MS.contains(&t)
    {
        return Err(refused(format!(
            "a review's timeout is 1 s to 7 days, not {t} ms"
        )));
    }
    Ok(())
}

/// The review a run pinned for `step_key`.
struct Pin {
    seat: String,
    person: bool,
    max_returns: i64,
    timeout_ms: Option<i64>,
}

fn pin_of(tx: &Transaction, run_id: &str, step_key: &str) -> Result<Option<Pin>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT review_seat, review_person, review_max_returns, review_timeout_ms FROM run_hand_offs WHERE run_id = ?1 AND from_step = ?2 AND review_seat IS NOT NULL",
            params![run_id, step_key],
            |r| {
                Ok(Pin {
                    seat: r.get(0)?,
                    person: r.get::<_, i64>(1)? != 0,
                    max_returns: r.get(2)?,
                    timeout_ms: r.get(3)?,
                })
            },
        )
        .optional()?)
}

/// Story 4.26 (AD-42 *Escalation to a person*): the gate on `step_key` of
/// `run_id` escalated, derived from the journal, never stored: an AI
/// return or unclear verdict of it numbered past the pinned
/// `review_max_returns`. Only an escalation journals one (past the limit,
/// an AI return raises the person's Review item in the same transaction);
/// migration 0029's triggers read the same words.
const ESCALATED: &str = "SELECT EXISTS (SELECT 1 FROM review_verdicts v
      JOIN step_runs p ON p.id = v.producer_step_run_id
      JOIN run_hand_offs h ON h.run_id = v.run_id AND h.from_step = p.step_key AND h.review_seat IS NOT NULL
     WHERE v.run_id = ?1 AND p.step_key = ?2 AND v.review_step_run_id IS NOT NULL
       AND v.verdict IN ('return', 'unclear') AND v.return_no > h.review_max_returns)";

fn escalated(
    conn: &rusqlite::Connection,
    run_id: &str,
    step_key: &str,
) -> Result<bool, StoreError> {
    Ok(conn.query_row(ESCALATED, params![run_id, step_key], |r| r.get(0))?)
}

/// Whether a success of the attempt `step_run_id` is held (plan decision 2): an attempt
/// with no branch, not itself a review, whose pinned hand-off has a review.
pub(crate) fn holds(tx: &Transaction, step_run_id: &str) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_runs s JOIN run_hand_offs h ON h.run_id = s.run_id AND h.from_step = s.step_key
          WHERE s.id = ?1 AND s.branch_key = '' AND s.review_of IS NULL AND h.review_seat IS NOT NULL)",
        params![step_run_id],
        |r| r.get(0),
    )?)
}

/// A held success: the attempt `running → waiting_review`, its output
/// stored, not finished.
pub(crate) fn finish_held(
    tx: &Transaction,
    step_run_id: &str,
    output: &Option<String>,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_review', output = ?2, updated_at = ?3 WHERE id = ?1",
        params![step_run_id, output, now],
    )?;
    Ok(())
}

/// The producing attempt a review step run reviews; `None` for any other.
pub(crate) fn producer_of(
    tx: &Transaction,
    step_run_id: &str,
) -> Result<Option<String>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT review_of FROM step_runs WHERE id = ?1",
            params![step_run_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// A review step run ends only by its verdict ([`commit`]).
pub(crate) fn not_a_review(tx: &Transaction, step_run_id: &str) -> Result<(), StoreError> {
    if producer_of(tx, step_run_id)?.is_some() {
        return Err(refused(format!(
            "step run {step_run_id} is a review, which ends only by its verdict's commit (AD-42)"
        )));
    }
    Ok(())
}

/// The held delivery of the producing attempt: id, label, taint, kind.
struct Held {
    id: String,
    label: String,
    taint: Taint,
    kind: String,
    version: Option<String>,
}

fn held_of(tx: &Transaction, producer: &str) -> Result<Option<Held>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT id, label, taint, payload_kind, payload_document_version FROM handoff_deliveries WHERE from_step_run = ?1 AND review = 'held'",
            params![producer],
            |r| {
                Ok(Held {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    taint: taint_of(r.get(2)?),
                    kind: r.get(3)?,
                    version: r.get(4)?,
                })
            },
        )
        .optional()?)
}

/// The producing attempt `producer`, waiting for its review: its held
/// delivery and its pin. A document attempt keeps the `succeeded` its
/// version fixed (0012), so its held delivery is what waits.
fn waiting(tx: &Transaction, producer: &StepState) -> Result<(Held, Pin), StoreError> {
    let held = held_of(tx, &producer.id)?;
    let ok = matches!(
        producer.status,
        StepStatus::WaitingReview | StepStatus::Succeeded
    );
    let (Some(held), true) = (held, ok) else {
        return Err(refused(format!(
            "step run {} ({} attempt {}) is {} with no held hand-off, so it waits for no review",
            producer.id,
            producer.step_key,
            producer.attempt,
            producer.status.as_str()
        )));
    };
    let Some(pin) = pin_of(tx, &producer.run_id, &producer.step_key)? else {
        return Err(refused(format!(
            "step `{}` pinned no review",
            producer.step_key
        )));
    };
    crate::run_open_to(tx, producer, "is reviewed")?;
    Ok((held, pin))
}

/// `StartReview`: one queued review step run of the held producer, for an
/// AI reviewer, once.
pub(crate) fn start(
    tx: &Transaction,
    actor: &Actor,
    producer_id: &str,
    review_id: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "starts a review")?;
    let producer = crate::step_of(tx, producer_id)?;
    let (held, pin) = waiting(tx, &producer)?;
    if pin.person {
        return Err(refused(format!(
            "step `{}` is reviewed by a person, whose Review item no review step resolves (C1)",
            producer.step_key
        )));
    }
    if escalated(tx, &producer.run_id, &producer.step_key)? {
        return Err(refused(format!(
            "the review of step `{}` escalated to a person, so no AI review of it starts (AD-42)",
            producer.step_key
        )));
    }
    if tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_runs WHERE review_of = ?1)",
        params![producer_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(refused(format!(
            "step run {producer_id} has its review already"
        )));
    }
    tx.execute(
        "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key, review_of) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', 0, ?6, '', ?7)",
        params![
            review_id,
            producer.run_id,
            format!("{}.review", producer.step_key),
            producer.seq,
            producer.attempt,
            now,
            producer_id
        ],
    )?;
    Ok(vec![(
        "review.started".into(),
        review_id.to_string(),
        Some(json!({
            "attempt": producer.attempt,
            "delivery": held.id,
            "producer": producer_id,
            "seat": pin.seat,
        })),
    )])
}

/// A review attempt's start (D4, D5): run by the pinned reviewer, writing
/// nothing, with exactly one `handoff` input naming its producer's held
/// delivery, journaled on `review_inputs`. Returns the attempt's taint and
/// the number of inputs.
pub(crate) fn journal_input(
    tx: &Transaction,
    step: &StepState,
    producer_id: &str,
    inputs: &[StepInput],
    writes: Option<&crate::AttemptWrites>,
    taint: Taint,
    now: &str,
) -> Result<(Taint, usize), StoreError> {
    let producer = crate::step_of(tx, producer_id)?;
    let (held, pin) = waiting(tx, &producer)?;
    let Some(w) = writes else {
        return Err(refused(
            "a review attempt starts as its reviewer seat, with its writes".into(),
        ));
    };
    if w.seat != pin.seat || w.table.is_some() || w.document.is_some() {
        return Err(refused(format!(
            "a review attempt runs as its pinned reviewer `{}` and writes nothing",
            pin.seat
        )));
    }
    let [input] = inputs else {
        return Err(refused(format!(
            "a review attempt reads exactly one input, the held hand-off `{}`, and {} were given",
            held.label,
            inputs.len()
        )));
    };
    if input.kind != "handoff"
        || input.from_step_run.is_some()
        || input.from_item.is_some()
        || input.from_row.is_some()
        || input.label != held.label
    {
        return Err(refused(format!(
            "a review attempt reads only the held hand-off `{}` of its producer, by its label",
            held.label
        )));
    }
    let mut input_taint = input.taint.raise(held.taint);
    if held.kind != "output" {
        input_taint = input_taint.raise(Taint::Tainted);
    }
    tx.execute(
        "INSERT INTO review_inputs (step_run_id, delivery_id, label, taint, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![step.id, held.id, held.label, flag(input_taint), now],
    )?;
    Ok((taint.raise(input_taint), 1))
}

/// D4: a review attempt's prompt holds instructions and its one payload
/// part, nothing else.
pub(crate) fn check_prompt(
    tx: &Transaction,
    step_run_id: &str,
    prompt: &[crate::NewPromptPart],
) -> Result<(), StoreError> {
    let held: Option<(String, String)> = tx
        .query_row(
            "SELECT label, delivery_id FROM review_inputs WHERE step_run_id = ?1",
            params![step_run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let label = held.as_ref().map(|(l, _)| l.clone());
    // Story 4.28 (DR-294; AD-10, AD-43): a held rows payload is shown one
    // fenced part per row, labelled after the row's held after-image.
    let mut rows: Vec<(String, bool)> = Vec::new();
    if let Some((_, delivery)) = &held {
        let mut st =
            tx.prepare("SELECT seq FROM handoff_rows WHERE delivery_id = ?1 ORDER BY seq")?;
        let seqs: Vec<i64> = st
            .query_map(params![delivery], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for seq in seqs {
            if let Some((row, _)) = crate::rows::image_label(tx, seq)? {
                rows.push((row, false));
            }
        }
    }
    for part in prompt {
        if part.kind == crate::PromptKind::Instruction || Some(&part.label) == label.as_ref() {
            continue;
        }
        if part.label.starts_with(ROW_PREFIX) {
            let Some(held_row) = rows.iter_mut().find(|(l, _)| *l == part.label) else {
                return Err(refused(format!(
                    "the prompt part `{}` names a row the held hand-off does not carry, and a review is shown only the held rows (AD-42, AD-43)",
                    part.label
                )));
            };
            if part.kind != crate::PromptKind::Untrusted || part.text.is_some() {
                return Err(refused(format!(
                    "the prompt part `{}` is a held row, which is fenced untrusted data with no text (its text stays on its after-image; AD-10, AD-43)",
                    part.label
                )));
            }
            if held_row.1 {
                return Err(refused(format!(
                    "the prompt part `{}` repeats a held row, and a review is shown each held row once (AD-42)",
                    part.label
                )));
            }
            held_row.1 = true;
            continue;
        }
        // Story 4.22 (AD-42, AD-10, AD-43): an input of the producing
        // attempt shown after the payload is fenced untrusted data, named
        // `input:<edge label>` after one of the producer's own edges of the
        // shown kinds, and carries no text.
        let shown = match part.label.strip_prefix(SHOWN_PREFIX) {
            Some(edge) if part.kind == crate::PromptKind::Untrusted && part.text.is_none() => {
                tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM step_inputs i JOIN step_runs r ON r.review_of = i.step_run_id
                      WHERE r.id = ?1 AND i.label = ?2
                        AND i.kind IN ('step_output', 'branch_output', 'handoff', 'row'))",
                    params![step_run_id, edge],
                    |r| r.get::<_, bool>(0),
                )?
            }
            _ => false,
        };
        if !shown {
            return Err(refused(format!(
                "the prompt part `{}` is not an instruction, the reviewed payload or a fenced input of the producing attempt, and a review's prompt holds nothing else (D4, AD-42)",
                part.label
            )));
        }
    }
    if !prompt.is_empty()
        && let Some((missing, _)) = rows.iter().find(|(_, shown)| !shown)
    {
        return Err(refused(format!(
            "the held row `{missing}` is not a part of the review's prompt, and a review is shown every held row (AD-42, AD-43)"
        )));
    }
    Ok(())
}

/// Story 4.30: the words of a review instruction that point "below". A
/// repair is a later message than the one that holds what they speak of.
const POINTS_BELOW: [&str; 4] = [
    "hand-off below",
    "listed below",
    "untrusted below",
    "given below",
];

/// Story 4.30 (DR-310; AD-42): a review's repair words name the first
/// message for what stands there, never "below". Refused on a review
/// attempt's repair alone.
pub(crate) fn check_repair_words(
    tx: &Transaction,
    step_run_id: &str,
    words: &str,
) -> Result<(), StoreError> {
    if producer_of(tx, step_run_id)?.is_some() && POINTS_BELOW.iter().any(|p| words.contains(p)) {
        return Err(refused(
            "a review's repair words say \"below\" for what stands in the first message (AD-42)"
                .into(),
        ));
    }
    Ok(())
}

/// Story 4.30 (DR-293, DR-320): whether `item_id` is the Review item a
/// refused review left behind: open, on a held hand-off whose gate failed,
/// with no verdict of its own. Only a person closes it
/// ([`close_leftover`]).
pub(crate) fn is_leftover(conn: &rusqlite::Connection, item_id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM inbox_items i
              JOIN handoff_deliveries d ON d.id = i.review_delivery AND d.review = 'failed'
              JOIN step_runs p ON p.id = i.step_run_id AND p.status = 'failed'
             WHERE i.id = ?1 AND i.kind = 'review' AND i.status = 'open' AND i.closed IS NULL
               AND i.closed_refused IS NULL AND i.expired_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM review_verdicts v WHERE v.item_id = i.id))",
        params![item_id],
        |r| r.get(0),
    )?)
}

/// Story 4.30 (AD-28): the leftover Review item `item_id` closed by the
/// person `by` (the actor as JSON); it decides nothing and changes nothing
/// else. The caller checked the actor and [`is_leftover`].
pub(crate) fn close_leftover(
    tx: &Transaction,
    item_id: &str,
    by: &str,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE inbox_items SET closed_refused = ?2, closed_refused_at = ?3, closed_refused_by = ?4 WHERE id = ?1",
        params![item_id, crate::CLOSED_REVIEW_REFUSED, now, by],
    )?;
    Ok(())
}

/// Story 4.22: the label prefix of an input a review is shown.
pub(crate) const SHOWN_PREFIX: &str = "input:";

/// Story 4.28 (DR-294): the label prefix of a held row a review is shown
/// (`row:<table>/<row id>@<version>`).
pub(crate) const ROW_PREFIX: &str = "row:";

/// The kinds a review's shown record may name.
const SHOWN_KINDS: [&str; 3] = ["documents", "handoff", "rows"];

/// [`crate::WriteCommand::RecordReviewShown`]'s fields.
pub(crate) struct ShownRecord<'a> {
    pub review_step: Option<&'a str>,
    pub item: Option<&'a str>,
    pub producer: &'a str,
    pub kinds: &'a [String],
    pub bytes: i64,
}

/// What a review's shown record holds: the producing attempt, the kinds
/// joined and the bytes.
type Shown = (String, String, i64);

/// The shown record of the review step run `review_step` or the Review
/// item `item`, if one was recorded.
fn shown_of(
    tx: &Transaction,
    review_step: Option<&str>,
    item: Option<&str>,
) -> Result<Option<Shown>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT producer_step_run_id, kinds, bytes FROM review_shown
              WHERE (?1 IS NOT NULL AND review_step_run_id = ?1) OR (?2 IS NOT NULL AND item_id = ?2)",
            params![review_step, item],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

/// `RecordReviewShown` (story 4.22; AD-42, AD-43): what one review was
/// shown, once, by its review step run or its Review item. The `bool` is
/// true when the same record was there already (nothing written).
pub(crate) fn record_shown(
    tx: &Transaction,
    actor: &Actor,
    r: &ShownRecord,
    now: &str,
) -> Result<(Vec<Entry>, bool), StoreError> {
    crate::fanout::engine_only(actor, "records what a review was shown")?;
    let reviewed: Option<String> = match (r.review_step, r.item) {
        (Some(step), None) => producer_of(tx, step)?,
        (None, Some(item)) => tx
            .query_row(
                "SELECT step_run_id FROM inbox_items WHERE id = ?1 AND kind = 'review' AND review_delivery IS NOT NULL",
                params![item],
                |row| row.get(0),
            )
            .optional()?,
        _ => {
            return Err(refused(
                "a review's shown record is keyed by its review step run or by its Review item, exactly one".into(),
            ));
        }
    };
    let key = r.review_step.or(r.item).unwrap_or_default();
    let Some(reviewed) = reviewed else {
        return Err(refused(format!(
            "`{key}` is no hand-off review's step run or Review item"
        )));
    };
    let mut kinds: Vec<&str> = Vec::new();
    for k in r.kinds {
        let Some(known) = SHOWN_KINDS.iter().find(|s| **s == k.as_str()) else {
            return Err(refused(format!(
                "a review is shown inputs of the kinds {}, and `{k}` is none of them",
                SHOWN_KINDS.join(", ")
            )));
        };
        kinds.push(known);
    }
    kinds.sort_unstable();
    kinds.dedup();
    let kinds = kinds.join(",");
    if r.bytes < 0 {
        return Err(refused("a review's shown bytes are never negative".into()));
    }
    // AD-10: a person shown any input reviews on a tainted item.
    if let Some(item) = r.item
        && !kinds.is_empty()
    {
        let tainted: bool = tx.query_row(
            "SELECT taint = 1 FROM inbox_items WHERE id = ?1",
            params![item],
            |row| row.get(0),
        )?;
        if !tainted {
            return Err(refused(format!(
                "Review item {item} is clean, and a person shown an input of the step it reviews reviews on a tainted item (AD-10)"
            )));
        }
    }
    if r.bytes > 1_048_576 {
        return Err(refused(format!(
            "a review is shown at most 1 MiB (1,048,576 bytes), not {} bytes",
            r.bytes
        )));
    }
    let reviewed = crate::step_of(tx, &reviewed)?;
    let producer = crate::step_of(tx, r.producer)?;
    let same_step: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_runs WHERE id = ?1 AND branch_key = '' AND review_of IS NULL)",
        params![producer.id],
        |row| row.get(0),
    )?;
    if producer.run_id != reviewed.run_id || producer.step_key != reviewed.step_key || !same_step {
        return Err(refused(format!(
            "step run {} is no attempt of step `{}`, which the review reviews",
            producer.id, reviewed.step_key
        )));
    }
    let again = match shown_of(tx, r.review_step, r.item)? {
        Some((attempt, had, bytes))
            if attempt == producer.id && had == kinds && bytes == r.bytes =>
        {
            true
        }
        Some(_) => {
            return Err(refused(format!(
                "the review `{key}` recorded what it was shown already, and differently"
            )));
        }
        None => false,
    };
    let entry = (
        "review.shown".into(),
        key.to_string(),
        Some(json!({
            "bytes": r.bytes,
            "item": r.item,
            "kinds": kinds,
            "producer": producer.id,
            "review_step_run_id": r.review_step,
        })),
    );
    if again {
        return Ok((vec![entry], true));
    }
    tx.execute(
        "INSERT INTO review_shown (review_step_run_id, item_id, producer_step_run_id, kinds, bytes, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![r.review_step, r.item, producer.id, kinds, r.bytes, now],
    )?;
    Ok((vec![entry], false))
}

/// `FailReview` (story 4.22; AD-42 "Reviewer's reach", the 1 MiB bound):
/// the held attempt's gate fails before any review step or Review item,
/// through the one failure end ([`fail_gate`]); no verdict, nothing
/// counted.
pub(crate) fn fail_review(
    tx: &Transaction,
    actor: &Actor,
    producer_id: &str,
    failure: &NewInboxItem,
    item_id: Option<&str>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "fails a review gate before its review")?;
    let producer = crate::step_of(tx, producer_id)?;
    let (held, pin) = waiting(tx, &producer)?;
    match item_id {
        None => {
            let begun: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM step_runs WHERE review_of = ?1)
                     OR EXISTS (SELECT 1 FROM inbox_items WHERE review_delivery = ?2)",
                params![producer_id, held.id],
                |r| r.get(0),
            )?;
            if begun {
                return Err(refused(format!(
                    "the review of step run {producer_id} has begun, so it ends by its verdict"
                )));
            }
        }
        // Story 4.28 (DR-293; AD-42, AD-43): the held delivery's open Review
        // item whose shown record could not be written; the item stays as
        // it is, and its hold ending refuses its resolve.
        Some(item) => {
            let open: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM inbox_items
                  WHERE id = ?1 AND kind = 'review' AND status = 'open' AND closed IS NULL
                    AND review_delivery = ?2 AND step_run_id = ?3)",
                params![item, held.id, producer_id],
                |r| r.get(0),
            )?;
            if !open {
                return Err(refused(format!(
                    "item {item} is not the open Review item of the hand-off step run {producer_id} holds"
                )));
            }
            let decided: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM review_shown WHERE item_id = ?1)
                     OR EXISTS (SELECT 1 FROM review_verdicts WHERE item_id = ?1)
                     OR EXISTS (SELECT 1 FROM step_runs WHERE review_of = ?2 AND status IN ('queued', 'running'))",
                params![item, producer_id],
                |r| r.get(0),
            )?;
            if decided {
                return Err(refused(format!(
                    "the Review item {item} has what it was shown recorded, a verdict or a review step under way, so it ends by its verdict"
                )));
            }
        }
    }
    end_hold(tx, &held.id, "failed", now)?;
    let mut detail = json!({"delivery": held.id, "producer": producer_id, "seat": pin.seat});
    if let Some(item) = item_id {
        detail["item"] = json!(item);
    }
    let mut entries = vec![(
        "review.refused".into(),
        producer_id.to_string(),
        Some(detail),
    )];
    entries.extend(fail_gate(tx, &producer, failure, Taint::Clean, now)?);
    Ok(entries)
}

/// The returns of the gate on `step_key` of `run_id` so far (D9): every
/// return or unclear verdict, AI and person alike.
fn returns(tx: &Transaction, run_id: &str, step_key: &str) -> Result<i64, StoreError> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM review_verdicts v JOIN step_runs p ON p.id = v.producer_step_run_id
          WHERE v.run_id = ?1 AND p.step_key = ?2 AND v.verdict IN ('return', 'unclear')",
        params![run_id, step_key],
        |r| r.get(0),
    )?)
}

/// Story 4.26: a person's returns on the gate's Review items so far.
fn person_returns(tx: &Transaction, run_id: &str, step_key: &str) -> Result<i64, StoreError> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM review_verdicts v JOIN step_runs p ON p.id = v.producer_step_run_id
          WHERE v.run_id = ?1 AND p.step_key = ?2 AND v.item_id IS NOT NULL AND v.verdict = 'return'",
        params![run_id, step_key],
        |r| r.get(0),
    )?)
}

fn check_note(note: Option<&str>, required: bool) -> Result<(), StoreError> {
    match note {
        None if required => Err(refused("a return or a reject carries its note".into())),
        None => Ok(()),
        Some(n) if n.trim().is_empty() => Err(refused("a verdict's note is not blank".into())),
        Some(n) if n.chars().count() > NOTE_MAX_CHARS => Err(refused(format!(
            "a verdict's note is at most {NOTE_MAX_CHARS} characters"
        ))),
        Some(_) => Ok(()),
    }
}

fn check_code(code: &str) -> Result<(), StoreError> {
    if code.is_empty()
        || code.len() > 32
        || !code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        return Err(refused(
            "a verdict's code is a fixed id of lowercase letters and underscores".into(),
        ));
    }
    Ok(())
}

/// A new verdict row.
struct Verdict<'a> {
    producer: &'a StepState,
    review_step: Option<&'a str>,
    item: Option<&'a str>,
    delivery: &'a Held,
    verdict: &'a str,
    code: Option<&'a str>,
    note: Option<&'a str>,
    branch: Option<&'a str>,
    actor: &'a Actor,
    taint: Taint,
    return_no: i64,
}

fn insert_verdict(tx: &Transaction, v: &Verdict, now: &str) -> Result<String, StoreError> {
    let id = crate::new_id();
    let actor = serde_json::to_string(v.actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    // Story 4.22: the verdict copies its review's shown record.
    let (shown_attempt, shown_kinds, shown_bytes) = match shown_of(tx, v.review_step, v.item)? {
        Some((a, k, b)) => (Some(a), Some(k), Some(b)),
        None => (None, None, None),
    };
    tx.execute(
        "INSERT INTO review_verdicts (id, run_id, producer_step_run_id, review_step_run_id, item_id, delivery_id, verdict, code, note, branch, actor, taint, return_no, created_at, version_id, shown_attempt, shown_kinds, shown_bytes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![
            id,
            v.producer.run_id,
            v.producer.id,
            v.review_step,
            v.item,
            v.delivery.id,
            v.verdict,
            v.code,
            v.note,
            v.branch,
            actor,
            flag(v.taint),
            v.return_no,
            now,
            v.delivery.version,
            shown_attempt,
            shown_kinds,
            shown_bytes
        ],
    )?;
    Ok(id)
}

/// The delivery's hold ends with `end`, its status following (plan decision 1);
/// an approve then takes over from the earlier attempt's live delivery
/// (review round 1, item 6), whose entries it returns.
fn end_hold(
    tx: &Transaction,
    delivery: &str,
    end: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if end == "approved" {
        return crate::handoff::approve_hold(tx, delivery, now);
    }
    let status = match end {
        "returned" | "unclear" => "superseded",
        _ => "cancelled",
    };
    tx.execute(
        "UPDATE handoff_deliveries SET review = ?2, status = ?3, ended_at = CASE WHEN ?3 = status THEN ended_at ELSE ?4 END WHERE id = ?1 AND review = 'held'",
        params![delivery, end, status, now],
    )?;
    Ok(Vec::new())
}

/// The producer leaves `waiting_review` for `status`, and its held
/// document version (story 3.16b) with it: approved with its Draft,
/// returned or failed.
fn end_producer(
    tx: &Transaction,
    producer: &str,
    status: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let waits: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_runs WHERE id = ?1 AND status = 'waiting_review')",
        params![producer],
        |r| r.get(0),
    )?;
    if !waits {
        return Ok(Vec::new());
    }
    // The version first: 0023 lets a held producer succeed only once its
    // version is `approved`.
    let entries = crate::documents::end_hold(tx, producer, status, now)?;
    tx.execute(
        "UPDATE step_runs SET status = ?2, finished_at = ?3, updated_at = ?3 WHERE id = ?1 AND status = 'waiting_review'",
        params![producer, status, now],
    )?;
    Ok(entries)
}

/// A return within `max_returns`: the producer `looped_back`, its attempt
/// n+1 queued (with a branch, that branch's next attempt first, D10); the
/// id of the attempt the note goes to and the count queued.
fn queue_again(
    tx: &Transaction,
    producer: &StepState,
    branch: Option<&str>,
    now: &str,
) -> Result<(String, usize, Vec<Entry>), StoreError> {
    let ended = end_producer(tx, &producer.id, "looped_back", now)?;
    let mut note_to = None;
    let mut queued = 0;
    if let Some(b) = branch {
        let (key, seq, attempt): (String, i64, i64) = tx.query_row(
            "SELECT step_key, seq, MAX(attempt) FROM step_runs WHERE run_id = ?1 AND seq = ?2 AND branch_key = ?3 GROUP BY step_key, seq",
            params![producer.run_id, producer.seq - 1, b],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let id = crate::new_id();
        tx.execute(
            "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', 0, ?6, ?7)",
            params![id, producer.run_id, key, seq, attempt + 1, now, b],
        )?;
        note_to = Some(id);
        queued += 1;
    }
    let next: i64 = tx.query_row(
        "SELECT MAX(attempt) FROM step_runs WHERE run_id = ?1 AND step_key = ?2 AND branch_key = ''",
        params![producer.run_id, producer.step_key],
        |r| r.get(0),
    )?;
    let id = crate::new_id();
    tx.execute(
        "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', 0, ?6)",
        params![id, producer.run_id, producer.step_key, producer.seq, next + 1, now],
    )?;
    Ok((note_to.unwrap_or(id), queued + 1, ended))
}

/// D10 (review round 1, item 10): a branch return names a branch the
/// fan-in producer's join counted (a `branch_output` input of that
/// attempt), and none is taken once a person answered the fan-in's
/// Question (3.14's `on_branch_failure: ask`).
fn check_branch(tx: &Transaction, producer: &StepState, branch: &str) -> Result<(), StoreError> {
    let answered: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM inbox_items i JOIN step_runs s ON s.id = i.step_run_id
          WHERE s.run_id = ?1 AND s.step_key = ?2 AND s.branch_key = '' AND i.kind = 'question'
            AND i.status = 'resolved' AND i.choice IN ('retry_branches', 'continue_with_finished', 'fail_run'))",
        params![producer.run_id, producer.step_key],
        |r| r.get(0),
    )?;
    if answered {
        return Err(refused(format!(
            "a person answered the Question of fan-in `{}` about its branches, so a review returns no branch of it (D10)",
            producer.step_key
        )));
    }
    let counted: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM step_inputs i JOIN step_runs b ON b.id = i.from_step_run
          WHERE i.step_run_id = ?1 AND i.kind = 'branch_output' AND b.branch_key = ?2)",
        params![producer.id, branch],
        |r| r.get(0),
    )?;
    if !counted {
        return Err(refused(format!(
            "step `{}` is not a fan-in whose join counted a branch `{branch}` (D10)",
            producer.step_key
        )));
    }
    Ok(())
}

/// The failure end of a gate: the producer `failed`, its Failure item (at
/// least the verdict's taint), the run `failed`.
fn fail_gate(
    tx: &Transaction,
    producer: &StepState,
    item: &NewInboxItem,
    taint: Taint,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if item.kind != InboxKind::Failure {
        return Err(refused(format!(
            "a failed review gate raises a Failure item, not a {}",
            item.kind.title()
        )));
    }
    let mut entries = end_producer(tx, &producer.id, "failed", now)?;
    // The item's payload is always the producing attempt the gate failed.
    let raised = NewInboxItem {
        taint: item.taint.raise(taint),
        payload: Some(producer.id.clone()),
        ..item.clone()
    };
    let at = crate::step_of(tx, &producer.id)?;
    let created = crate::create_item(tx, &at, &raised, now)?;
    crate::finish_run(tx, &producer.run_id, "failed", now)?;
    entries.push(created);
    entries.push((
        "run.finished".into(),
        producer.run_id.clone(),
        Some(json!({"status": "failed"})),
    ));
    Ok(entries)
}

/// The code of the verdict an approve becomes when its reviewer was not
/// shown the held version.
const UNSHOWN: &str = "unshown_version";

/// Story 3.16b (AD-42 "Approve makes current what was seen"): an approve
/// whose reviewer was shown something other than the producer's held
/// document version (a reviewed `payload: output` hand-off from a document
/// step) never approves: the Failure item, in the store's words, that
/// fails the gate instead; `None` when what was shown is what is held.
fn unshown(
    tx: &Transaction,
    producer: &StepState,
    held: &Held,
    verdict: &str,
) -> Result<Option<NewInboxItem>, StoreError> {
    if verdict != "approve" {
        return Ok(None);
    }
    let document: Option<String> = tx
        .query_row(
            "SELECT document_id FROM document_versions WHERE step_run_id = ?1 AND review = 'awaiting_review' AND id IS NOT ?2",
            params![producer.id, held.version],
            |r| r.get(0),
        )
        .optional()?;
    // Round 2, item 3: what the reviewer was shown, by payload kind.
    let shown = match held.kind.as_str() {
        "rows" => "the rows it hands off",
        "document" => "another document version",
        _ => "its output",
    };
    Ok(document.map(|doc| NewInboxItem {
        id: crate::new_id(),
        kind: InboxKind::Failure,
        payload: Some(producer.id.clone()),
        taint: Taint::Clean,
        title: "A reviewed hand-off did not show its document".into(),
        body: format!(
            "The review of step `{}` (attempt {}) was shown {shown}, not its held version of {doc}, so the approve makes nothing current and the gate fails (AD-42). Hand off `payload: document:{doc}` to review the document itself.",
            producer.step_key, producer.attempt
        ),
        max_returns: None,
    }))
}

/// Story 4.22: the code of the verdict an approve becomes when its
/// reviewer was shown another attempt's inputs.
const UNSHOWN_INPUTS: &str = "unshown_inputs";

/// Story 4.22 (AD-42 "Approve makes current what was seen"): a verdict
/// (any verdict) whose review recorded the inputs of another attempt than
/// the held delivery's producer fails the gate: the Failure item that
/// fails it instead; `None` when the record names the producer, or there
/// is none.
fn unshown_inputs(
    tx: &Transaction,
    producer: &StepState,
    review_step: Option<&str>,
    item: Option<&str>,
    verdict: &str,
) -> Result<Option<NewInboxItem>, StoreError> {
    let Some((attempt, _, _)) = shown_of(tx, review_step, item)? else {
        return Ok(None);
    };
    if attempt == producer.id {
        return Ok(None);
    }
    Ok(Some(NewInboxItem {
        id: crate::new_id(),
        kind: InboxKind::Failure,
        payload: Some(producer.id.clone()),
        taint: Taint::Clean,
        title: "A reviewed hand-off was not shown its own inputs".into(),
        body: format!(
            "The review of step `{}` (attempt {}) was shown the inputs of step run {attempt}, not of the attempt it reviews, so its `{verdict}` counts for nothing, nothing is made current and the gate fails (AD-42).",
            producer.step_key, producer.attempt
        ),
        max_returns: None,
    }))
}

/// [`crate::WriteCommand::CommitReview`]'s fields.
pub(crate) struct Commit<'a> {
    pub review_id: &'a str,
    pub settle: Option<&'a CallSettlement>,
    pub output: &'a Option<String>,
    pub outcome: &'a ReviewOutcome,
    pub item: Option<&'a NewInboxItem>,
}

/// `CommitReview` (AD-42, DR-126, C1, C3): the review attempt's final
/// settle, its finish, one verdict row and its effect, in one transaction.
pub(crate) fn commit(
    tx: &Transaction,
    actor: &Actor,
    c: &Commit,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "commits a review's verdict")?;
    let Some(producer_id) = producer_of(tx, c.review_id)? else {
        return Err(refused(format!(
            "step run {} is not a review step run",
            c.review_id
        )));
    };
    let review = crate::step_of(tx, c.review_id)?;
    // Review round 1, item 7: a review that could not read its payload
    // never started (no call was made), and fails its gate from `queued`.
    // Story 4.22: or that a resume found out of the reviewer's reach or
    // over the 1 MiB bound (codes `reach`, `size`). Story 4.23: or whose
    // Today line could not be built (the company zone has no IANA name,
    // code `today`).
    let unread = c.settle.is_none()
        && review.status == StepStatus::Queued
        && matches!(c.outcome, ReviewOutcome::Failed { code } if matches!(code.as_str(), "payload" | "reach" | "size" | "today"));
    if !unread {
        crate::require(&review, &[StepStatus::Running], "commits its verdict")?;
    }
    let producer = crate::step_of(tx, &producer_id)?;
    let (held, pin) = waiting(tx, &producer)?;
    if pin.person {
        return Err(refused(format!(
            "step `{}` is reviewed by a person, whose decision no review step commits (C1)",
            producer.step_key
        )));
    }
    if escalated(tx, &producer.run_id, &producer.step_key)? {
        return Err(refused(format!(
            "the review of step `{}` escalated to a person, so no AI verdict of it is taken (AD-42)",
            producer.step_key
        )));
    }
    if unread {
        // It starts and fails here as the pinned reviewer (AD-24): the seat
        // comes from the run's pinned review, never from the command.
        tx.execute(
            "UPDATE step_runs SET status = 'running', started_at = COALESCE(started_at, ?2), updated_at = ?2, seat = ?3 WHERE id = ?1 AND status = 'queued'",
            params![c.review_id, now, pin.seat],
        )?;
    }
    // AD-24 (review round 1, item 14): the actor is the review attempt's
    // journaled seat, read once, never taken from the command or the
    // reply; a review step run with none commits no verdict.
    let seat: Option<String> = tx.query_row(
        "SELECT seat FROM step_runs WHERE id = ?1",
        params![c.review_id],
        |r| r.get(0),
    )?;
    let Some(seat) = seat.filter(|s| !s.is_empty()) else {
        return Err(refused(format!(
            "review step run {} journaled no reviewer seat, so it commits no verdict (AD-24)",
            c.review_id
        )));
    };
    // Review round 1, item 15: the output is journaled whole or not at all.
    if let Some(out) = c.output
        && out.len() > crate::JOURNAL_ENTRY_LIMIT
    {
        return Err(crate::resume::over_limit("the review's output", out.len()));
    }
    // Validate the outcome before anything is written. Story 4.26: a
    // return (or unclear) past `max_returns` escalates to a person instead
    // of failing the gate.
    let n = returns(tx, &producer.run_id, &producer.step_key)? + 1;
    let past = n > pin.max_returns;
    let (verdict, end, return_no, fails, note, code, branch) = match c.outcome {
        ReviewOutcome::Approve { note } => {
            check_note(note.as_deref(), false)?;
            ("approve", "approved", 0, false, note.as_deref(), None, None)
        }
        ReviewOutcome::Return { note, branch } => {
            check_note(Some(note), true)?;
            if let Some(b) = branch {
                check_branch(tx, &producer, b)?;
            }
            (
                "return",
                "returned",
                n,
                false,
                Some(note.as_str()),
                None,
                branch.as_deref(),
            )
        }
        ReviewOutcome::Unclear { code } => {
            check_code(code)?;
            (
                "unclear",
                "unclear",
                n,
                false,
                None,
                Some(code.as_str()),
                None,
            )
        }
        ReviewOutcome::Reject { note } => {
            check_note(Some(note), true)?;
            (
                "reject",
                "rejected",
                0,
                true,
                Some(note.as_str()),
                None,
                None,
            )
        }
        ReviewOutcome::TimedOut => ("timed_out", "timed_out", 0, true, None, None, None),
        ReviewOutcome::Failed { code } => {
            check_code(code)?;
            ("failed", "failed", 0, true, None, Some(code.as_str()), None)
        }
    };
    let escalates = return_no > 0 && past;
    match (fails, escalates, c.item) {
        (true, _, None) => {
            return Err(refused(format!(
                "the verdict `{verdict}` (return {n} of at most {}) fails the gate with a Failure item, and none was given",
                pin.max_returns
            )));
        }
        (false, true, Some(item))
            if item.kind == InboxKind::Review
                && item.payload.as_deref() == Some(producer.id.as_str())
                && item.max_returns.map(i64::from) == Some(pin.max_returns) => {}
        (false, true, _) => {
            return Err(refused(format!(
                "the verdict `{verdict}` (return {n} of at most {}) escalates to a person with a Review item of its producing attempt, with the pinned max_returns (AD-42)",
                pin.max_returns
            )));
        }
        (false, false, Some(_)) => {
            return Err(refused(format!(
                "the verdict `{verdict}` (return {n} of at most {}) does not fail the gate, so it raises no item",
                pin.max_returns
            )));
        }
        _ => {}
    }
    let unshown = match unshown(tx, &producer, &held, verdict)? {
        Some(item) => Some((item, UNSHOWN)),
        None => unshown_inputs(tx, &producer, Some(c.review_id), None, verdict)?
            .map(|item| (item, UNSHOWN_INPUTS)),
    };
    let (verdict, end, code) = match &unshown {
        Some((_, why)) => ("failed", "failed", Some(*why)),
        None => (verdict, end, code),
    };
    let unshown = unshown.map(|(item, _)| item);
    // A verdict that counts for nothing (unshown) fails the gate; it never
    // escalates.
    let escalation = c.item.filter(|_| escalates && unshown.is_none());
    let failure = if escalates { None } else { c.item };
    let mut entries = Vec::new();
    if let Some(s) = c.settle {
        crate::call_of_step(tx, &s.call_id, c.review_id)?;
        let settled = crate::ledger::settle(tx, &s.call_id, s.usage, now)?;
        entries.push((
            "model_call.settled".into(),
            s.call_id.clone(),
            Some(serde_json::Value::Object(settled.args())),
        ));
    }
    let open: i64 = tx.query_row(
        "SELECT COUNT(*) FROM model_calls WHERE step_run_id = ?1 AND settled = 0",
        params![c.review_id],
        |r| r.get(0),
    )?;
    if open > 0 {
        return Err(refused(format!(
            "review step run {} has a call still open, and its verdict commits with its final settle (AD-9)",
            c.review_id
        )));
    }
    let review_status = if matches!(
        c.outcome,
        ReviewOutcome::TimedOut | ReviewOutcome::Failed { .. }
    ) {
        "failed"
    } else {
        "succeeded"
    };
    crate::finish_step(tx, c.review_id, review_status, c.output, now)?;
    let run = uuid::Uuid::parse_str(&producer.run_id)
        .map_err(|_| refused(format!("run {} has no UUID id", producer.run_id)))?;
    let seat_actor = Actor::Seat {
        seat: seat.clone(),
        run,
        step: review.step_key.clone(),
    };
    let taint = crate::step_of(tx, c.review_id)?.taint;
    let verdict_id = insert_verdict(
        tx,
        &Verdict {
            producer: &producer,
            review_step: Some(c.review_id),
            item: None,
            delivery: &held,
            verdict,
            code,
            note,
            branch,
            actor: &seat_actor,
            taint,
            return_no,
        },
        now,
    )?;
    // An escalation keeps the hold: the person's decision ends it.
    let took_over = if escalation.is_some() {
        Vec::new()
    } else {
        end_hold(tx, &held.id, end, now)?
    };
    let mut effect = json!({});
    if let Some(item) = escalation {
        let raised = insert_review_item(tx, &producer, &held, &pin, item, Taint::Tainted, now)?;
        effect = json!({"escalated": item.id});
        entries.extend(raised);
        entries.push((
            "review.escalated".into(),
            item.id.clone(),
            Some(json!({
                "delivery": held.id,
                "max_returns": pin.max_returns,
                "producer": producer.id,
                "return_no": return_no,
                "seat": seat,
            })),
        ));
    } else if let Some(item) = failure.or(unshown.as_ref()) {
        entries.extend(fail_gate(tx, &producer, item, taint, now)?);
    } else if verdict == "approve" {
        entries.extend(end_producer(tx, &producer.id, "succeeded", now)?);
    } else {
        let (to, queued, ended) = queue_again(tx, &producer, branch, now)?;
        entries.extend(ended);
        effect = json!({"queued": queued});
        if let (ReviewOutcome::Return { .. }, Some(_)) = (c.outcome, note) {
            tx.execute(
                "INSERT INTO step_inputs (step_run_id, kind, from_verdict, label, taint, created_at) VALUES (?1, 'review_note', ?2, ?3, ?4, ?5)",
                params![
                    to,
                    verdict_id,
                    format!("review-note:{}@{}", producer.step_key, producer.attempt),
                    flag(taint),
                    now
                ],
            )?;
        }
    }
    entries.insert(
        usize::from(c.settle.is_some()),
        (
            "review.verdict".into(),
            verdict_id,
            Some(json!({
                "branch": branch,
                "code": code,
                "delivery": held.id,
                "effect": effect,
                "max_returns": pin.max_returns,
                "output_sha256": c.output.as_deref().map(crate::audit::sha256_hex),
                "producer": producer.id,
                "return_no": return_no,
                "review_step_run_id": c.review_id,
                "run": review.run_id,
                "seat": seat,
                "step": review.step_key,
                "taint": flag(taint),
                "verdict": verdict,
            })),
        ),
    );
    entries.extend(took_over);
    Ok(entries)
}

/// `RaiseReviewItem` (AD-28, Q3): a person reviewer's one Review item on
/// the held producer, naming its delivery, with the pinned `max_returns`.
pub(crate) fn raise_item(
    tx: &Transaction,
    actor: &Actor,
    producer_id: &str,
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "raises a review's Inbox item")?;
    let producer = crate::step_of(tx, producer_id)?;
    let (held, pin) = waiting(tx, &producer)?;
    // Story 4.26: once an AI review escalated, every later draft of the
    // gate goes to the person, on a tainted item.
    let escalated = !pin.person && escalated(tx, &producer.run_id, &producer.step_key)?;
    if !pin.person && !escalated {
        return Err(refused(format!(
            "step `{}` is reviewed by a seat, whose verdict is no Inbox item (AD-28)",
            producer.step_key
        )));
    }
    if item.kind != InboxKind::Review
        || item.payload.as_deref() != Some(producer_id)
        || item.max_returns.map(i64::from) != Some(pin.max_returns)
    {
        return Err(refused(
            "a review's item is a Review of its producing attempt, with the pinned max_returns"
                .into(),
        ));
    }
    if tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM inbox_items WHERE review_delivery = ?1 OR (step_run_id = ?2 AND kind = 'review'))",
        params![held.id, producer_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(refused(format!(
            "step run {producer_id} has its Review item already"
        )));
    }
    let floor = if escalated {
        Taint::Tainted
    } else {
        Taint::Clean
    };
    insert_review_item(tx, &producer, &held, &pin, item, floor, now)
}

/// The hand-off Review item `item` on the held `producer`, naming its
/// delivery, with the pinned `max_returns` and at least `floor`, the
/// producer's and the delivery's taint.
fn insert_review_item(
    tx: &Transaction,
    producer: &StepState,
    held: &Held,
    pin: &Pin,
    item: &NewInboxItem,
    floor: Taint,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let taint = item
        .taint
        .raise(floor)
        .raise(producer.taint)
        .raise(held.taint);
    tx.execute(
        "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, max_returns, review_delivery, body_untrusted) VALUES (?1, 'review', 'open', ?2, ?3, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
        params![
            item.id,
            producer.run_id,
            producer.id,
            flag(taint),
            item.title,
            item.body,
            now,
            pin.max_returns,
            held.id
        ],
    )?;
    Ok(vec![
        (
            "inbox.created".into(),
            item.id.clone(),
            Some(json!({"kind": "review", "step_run_id": producer.id, "taint": flag(taint)})),
        ),
        (
            "review.item".into(),
            item.id.clone(),
            Some(json!({"delivery": held.id, "producer": producer.id, "seat": pin.seat})),
        ),
    ])
}

/// A hand-off Review item's open state, checked before a person resolves
/// it: its producer still waits and it never expired. `Ok(false)` for an
/// item that is no hand-off's.
pub(crate) fn resolvable(tx: &Transaction, item_id: &str, now: &str) -> Result<bool, StoreError> {
    type Found = (Option<String>, Option<String>, Option<String>, String);
    let found: Option<Found> = tx
        .query_row(
            "SELECT review_delivery, expired_at, step_run_id, created_at FROM inbox_items WHERE id = ?1",
            params![item_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((Some(_), expired, producer, created)) = found else {
        return Ok(false);
    };
    if expired.is_some() {
        return Err(refused(format!(
            "Inbox item {item_id} expired: its review's time ran out, so it is never resolved (Q3)"
        )));
    }
    // Story 4.33a: only a re-proposal's item has no step run, and it is no
    // hand-off's.
    let Some(producer) = producer else {
        return Err(refused(format!(
            "the hand-off Inbox item {item_id} names no producing step run"
        )));
    };
    if held_of(tx, &producer)?.is_none() {
        return Err(refused(format!(
            "the hand-off Inbox item {item_id} reviews is no longer held"
        )));
    }
    in_time(tx, item_id, &created, &crate::step_of(tx, &producer)?, now)?;
    Ok(true)
}

/// Review round 1, item 1 (Q3, lazy expiry): a hand-off Review item whose
/// due time (made + the pinned timeout) is at or before the writer's `now`
/// is never resolved or applied, even before `ExpireReview` ran.
fn in_time(
    tx: &Transaction,
    item_id: &str,
    created: &str,
    producer: &StepState,
    now: &str,
) -> Result<(), StoreError> {
    // Story 4.26, review round 1 (manager default): on a gate an AI
    // reviews, a Review item exists only after the escalation, and the AI
    // review's timeout never bounds the person's decision on it.
    let Some(timeout) = pin_of(tx, &producer.run_id, &producer.step_key)?
        .filter(|p| p.person)
        .and_then(|p| p.timeout_ms)
    else {
        return Ok(());
    };
    let due_at = due(created, timeout)?;
    let now: jiff::Timestamp = now
        .parse()
        .map_err(|_| StoreError::Invalid(format!("`{now}` is not a timestamp")))?;
    if now >= due_at {
        return Err(refused(format!(
            "Inbox item {item_id} was due by {}: its review's time ran out, so it is not resolved or applied, and it expires (Q3)",
            crate::ts(due_at)
        )));
    }
    Ok(())
}

/// The deadline of an item created at `created` with `timeout_ms`.
fn due(created: &str, timeout_ms: i64) -> Result<jiff::Timestamp, StoreError> {
    let t: jiff::Timestamp = created
        .parse()
        .map_err(|_| StoreError::Invalid(format!("`{created}` is not a timestamp")))?;
    t.checked_add(jiff::SignedDuration::from_millis(timeout_ms))
        .map_err(|e| StoreError::Invalid(e.to_string()))
}

/// The item `item_id` when it is a hand-off's Review: its producer.
fn hand_off_item(
    tx: &Transaction,
    item_id: &str,
) -> Result<Option<(InboxItemRow, StepState)>, StoreError> {
    let Some(item) = crate::item_of(tx, item_id)? else {
        return Ok(None);
    };
    let delivery: Option<String> = tx.query_row(
        "SELECT review_delivery FROM inbox_items WHERE id = ?1",
        params![item_id],
        |r| r.get(0),
    )?;
    if delivery.is_none() {
        return Ok(None);
    }
    let producer = crate::step_of(tx, item.step_run()?)?;
    Ok(Some((item, producer)))
}

/// `ExpireReview` (Q3): a person's Review item past its due time is
/// expired, the gate fails with its Failure item.
pub(crate) fn expire(
    tx: &Transaction,
    actor: &Actor,
    item_id: &str,
    at: &str,
    failure: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    crate::fanout::engine_only(actor, "expires a review")?;
    let Some((item, producer)) = hand_off_item(tx, item_id)? else {
        return Err(refused(format!(
            "Inbox item {item_id} is no hand-off's Review item"
        )));
    };
    let expired: Option<String> = tx.query_row(
        "SELECT expired_at FROM inbox_items WHERE id = ?1",
        params![item_id],
        |r| r.get(0),
    )?;
    if item.status != "open" || item.closed.is_some() || expired.is_some() {
        return Err(refused(format!(
            "Inbox item {item_id} is not open, so it does not expire"
        )));
    }
    let (held, pin) = waiting(tx, &producer)?;
    // Story 4.26, review round 1: an item an AI review escalated to has no
    // due time; the AI review's timeout bounds only the AI's own review.
    if !pin.person {
        return Err(refused(format!(
            "Inbox item {item_id} is the person's on the escalated review of step `{}`, which has no due time, so it never expires",
            producer.step_key
        )));
    }
    let Some(timeout) = pin.timeout_ms else {
        return Err(refused(format!(
            "the review of step `{}` has no timeout, so its item never expires",
            producer.step_key
        )));
    };
    let at: jiff::Timestamp = at
        .parse()
        .map_err(|_| refused(format!("`{at}` is not a timestamp")))?;
    if at < due(&item.created_at, timeout)? {
        return Err(refused(format!("Inbox item {item_id} is not due yet")));
    }
    tx.execute(
        "UPDATE inbox_items SET expired_at = ?2 WHERE id = ?1",
        params![item_id, now],
    )?;
    let verdict_id = insert_verdict(
        tx,
        &Verdict {
            producer: &producer,
            review_step: None,
            item: Some(item_id),
            delivery: &held,
            verdict: "timed_out",
            code: None,
            note: None,
            branch: None,
            actor,
            taint: item.taint,
            return_no: 0,
        },
        now,
    )?;
    end_hold(tx, &held.id, "timed_out", now)?;
    let mut entries = vec![(
        "review.expired".into(),
        item_id.to_string(),
        Some(json!({"delivery": held.id, "producer": producer.id, "verdict": verdict_id})),
    )];
    entries.extend(fail_gate(tx, &producer, failure, item.taint, now)?);
    Ok(entries)
}

/// `ApplyResolution` of a hand-off's Review item a person resolved (3.4's
/// path, AD-15): approve releases, return loops the producer back with
/// 3.4's `gate_note` (the same counter, D9), reject fails the gate; the
/// verdict row names the item's committed Human resolver.
pub(crate) fn apply_person(
    tx: &Transaction,
    item_id: &str,
    past_max: Option<&NewInboxItem>,
    now: &str,
) -> Result<Option<Vec<Entry>>, StoreError> {
    let Some((item, producer)) = hand_off_item(tx, item_id)? else {
        return Ok(None);
    };
    let Some(resolver) = item.resolver().filter(|a| matches!(a, Actor::Human { .. })) else {
        return Err(refused(format!(
            "Inbox item {item_id} was not resolved by a person, and only a person's decision is applied (AD-15)"
        )));
    };
    let Some(decision) = item.decision else {
        return Err(refused(format!("Inbox item {item_id} has no decision")));
    };
    if held_of(tx, &producer.id)?.is_none() {
        return Err(refused(format!(
            "the decision on Inbox item {item_id} was applied already"
        )));
    }
    // Review round 2, item 1: the resolve was judged against the due time
    // already; the apply is judged by when it was resolved, not by now.
    let resolved = item.resolved_at.as_deref().unwrap_or(now);
    in_time(tx, item_id, &item.created_at, &producer, resolved)?;
    let (held, pin) = waiting(tx, &producer)?;
    // Story 4.26: on a gate that escalated to the person, the person's
    // returns are numbered on their own and never counted against
    // `max_returns`.
    let escalated = !pin.person && escalated(tx, &producer.run_id, &producer.step_key)?;
    let n = if escalated {
        person_returns(tx, &producer.run_id, &producer.step_key)? + 1
    } else {
        returns(tx, &producer.run_id, &producer.step_key)? + 1
    };
    let reject = decision == am_domain::Decision::Reject;
    let (verdict, end, return_no, fails) = match decision {
        am_domain::Decision::Approve => ("approve", "approved", 0, false),
        am_domain::Decision::Reject => ("reject", "rejected", 0, true),
        am_domain::Decision::Return if !escalated && n > pin.max_returns => {
            ("return", "past_max", n, true)
        }
        am_domain::Decision::Return => ("return", "returned", n, false),
        other => {
            return Err(refused(format!(
                "a Review item is not decided `{}`",
                other.as_str()
            )));
        }
    };
    match (fails, past_max) {
        // Review round 1, item 8: a person's reject raises its one Failure
        // item here, naming the reviewer seat and carrying the note.
        (true, None) if reject => {}
        (true, None) => {
            return Err(refused(format!(
                "return {n} is past its max_returns of {}, so the gate fails with a Failure item, and an apply without one is refused",
                pin.max_returns
            )));
        }
        (false, Some(_)) => {
            return Err(refused(format!(
                "the decision `{}` on Inbox item {item_id} raises no Failure item",
                decision.as_str()
            )));
        }
        _ => {}
    }
    let unshown = match unshown(tx, &producer, &held, verdict)? {
        Some(item) => Some((item, UNSHOWN)),
        None => unshown_inputs(tx, &producer, None, Some(item_id), verdict)?
            .map(|item| (item, UNSHOWN_INPUTS)),
    };
    let (verdict, end, code) = match &unshown {
        Some((_, why)) => ("failed", "failed", Some(*why)),
        None => (verdict, end, None),
    };
    let unshown = unshown.map(|(item, _)| item);
    let verdict_id = insert_verdict(
        tx,
        &Verdict {
            producer: &producer,
            review_step: None,
            item: Some(item_id),
            delivery: &held,
            verdict,
            code,
            note: item.note.as_deref(),
            branch: None,
            actor: &resolver,
            taint: item.taint,
            return_no,
        },
        now,
    )?;
    let took_over = end_hold(tx, &held.id, end, now)?;
    let mut entries = vec![(
        "review.verdict".into(),
        verdict_id,
        Some(json!({
            "delivery": held.id,
            "item": item_id,
            "max_returns": pin.max_returns,
            "producer": producer.id,
            "return_no": return_no,
            "taint": flag(item.taint),
            "verdict": verdict,
        })),
    )];
    match (decision, past_max) {
        _ if let Some(failure) = &unshown => {
            entries.extend(fail_gate(tx, &producer, failure, item.taint, now)?);
        }
        (am_domain::Decision::Reject, given) => {
            let failure =
                reject_failure(given, &producer, &pin.seat, escalated, item.note.as_deref());
            entries.extend(fail_gate(tx, &producer, &failure, item.taint, now)?);
        }
        (_, Some(failure)) => entries.extend(fail_gate(tx, &producer, failure, item.taint, now)?),
        (am_domain::Decision::Approve, None) => {
            entries.extend(end_producer(tx, &producer.id, "succeeded", now)?);
        }
        (_, None) => {
            let (to, _, ended) = queue_again(tx, &producer, None, now)?;
            entries.extend(ended);
            let input = StepInput {
                kind: "gate_note".into(),
                from_step_run: None,
                from_item: Some(item_id.to_string()),
                from_row: None,
                label: format!("gate-note:{}@{}", producer.step_key, producer.attempt),
                taint: Taint::Clean,
            };
            crate::gate_note_input(tx, &crate::step_of(tx, &to)?, &input)?;
            tx.execute(
                "INSERT INTO step_inputs (step_run_id, kind, from_step_run, from_item, label, taint, created_at) VALUES (?1, 'gate_note', NULL, ?2, ?3, 0, ?4)",
                params![to, item_id, input.label, now],
            )?;
        }
    }
    entries.extend(took_over);
    Ok(Some(entries))
}

/// Review round 1, item 8: the one Failure item of a person's reject,
/// naming the reviewer seat (a config id) and carrying the person's note;
/// an item the engine gave keeps its id and title.
fn reject_failure(
    given: Option<&NewInboxItem>,
    producer: &StepState,
    seat: &str,
    escalated: bool,
    note: Option<&str>,
) -> NewInboxItem {
    let base = given.map(|g| g.body.clone()).unwrap_or_else(|| {
        format!(
            "The hand-off of step `{}` (attempt {}) did not pass its review.",
            producer.step_key, producer.attempt
        )
    });
    // Story 4.26: on an escalated gate the person rejected it, not the
    // AI reviewer `seat`.
    let said = match (escalated, note) {
        (true, Some(n)) => {
            format!("You rejected it after reviewer `{seat}` returned it past its limit: {n}")
        }
        (true, None) => {
            format!("You rejected it after reviewer `{seat}` returned it past its limit.")
        }
        (false, Some(n)) => format!("Reviewer `{seat}` rejected it: {n}"),
        (false, None) => format!("Reviewer `{seat}` rejected it."),
    };
    NewInboxItem {
        id: given.map(|g| g.id.clone()).unwrap_or_else(crate::new_id),
        kind: InboxKind::Failure,
        payload: Some(producer.id.clone()),
        taint: given.map(|g| g.taint).unwrap_or(Taint::Clean),
        title: given
            .map(|g| g.title.clone())
            .unwrap_or_else(|| "A reviewed hand-off was rejected".into()),
        body: format!("{base}\n\n{said}"),
        max_returns: None,
    }
}

const VERDICT_COLUMNS: &str = "id, run_id, producer_step_run_id, review_step_run_id, item_id, delivery_id, verdict, code, note, branch, actor, taint, return_no, created_at, version_id, shown_attempt, shown_kinds, shown_bytes";

fn verdict_row(r: &rusqlite::Row) -> rusqlite::Result<VerdictRow> {
    let actor: String = r.get(10)?;
    let actor = serde_json::from_str(&actor).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(VerdictRow {
        id: r.get(0)?,
        run_id: r.get(1)?,
        producer_step_run_id: r.get(2)?,
        review_step_run_id: r.get(3)?,
        item_id: r.get(4)?,
        delivery_id: r.get(5)?,
        verdict: r.get(6)?,
        code: r.get(7)?,
        note: r.get(8)?,
        branch: r.get(9)?,
        actor,
        taint: taint_of(r.get(11)?),
        return_no: r.get(12)?,
        created_at: r.get(13)?,
        version_id: r.get(14)?,
        shown_attempt: r.get(15)?,
        shown_kinds: r.get(16)?,
        shown_bytes: r.get(17)?,
    })
}

impl Reader {
    /// Review round 2, item 3 (D10): the branch keys a review of the fan-in
    /// attempt `producer` may return: those its join counted (its
    /// `branch_output` inputs), none once a person answered the fan-in's
    /// Question.
    pub fn counted_branches(&self, producer: &str) -> Result<Vec<String>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT b.branch_key FROM step_inputs i JOIN step_runs b ON b.id = i.from_step_run
               JOIN step_runs p ON p.id = i.step_run_id
              WHERE i.step_run_id = ?1 AND i.kind = 'branch_output' AND NOT EXISTS (
                SELECT 1 FROM inbox_items q JOIN step_runs s ON s.id = q.step_run_id
                 WHERE s.run_id = p.run_id AND s.step_key = p.step_key AND s.branch_key = ''
                   AND q.kind = 'question' AND q.status = 'resolved'
                   AND q.choice IN ('retry_branches', 'continue_with_finished', 'fail_run'))
              ORDER BY i.rowid",
        )?;
        let keys = st.query_map(params![producer], |r| r.get(0))?;
        Ok(keys.collect::<Result<_, _>>()?)
    }

    /// Story 4.30: whether `item_id` is a Review item a refused review left
    /// behind, which a person only closes.
    pub fn review_refused_leftover(&self, item_id: &str) -> Result<bool, StoreError> {
        is_leftover(&self.conn, item_id)
    }

    /// Story 4.22: whether the review step run or Review item `key` has
    /// its shown record (the producing attempt, kinds and bytes).
    pub fn review_shown_recorded(&self, key: &str) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM review_shown WHERE review_step_run_id = ?1 OR item_id = ?1)",
            params![key],
            |r| r.get(0),
        )?)
    }

    /// Story 3.16: the verdicts of a run, oldest first.
    pub fn verdicts_of_run(&self, run_id: &str) -> Result<Vec<VerdictRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {VERDICT_COLUMNS} FROM review_verdicts WHERE run_id = ?1 ORDER BY created_at, rowid"
        ))?;
        let rows = st.query_map(params![run_id], verdict_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 3.16 (D9, DR-126): the returns of the review gate on `step_key`
    /// of `run_id` so far (return and unclear verdicts, AI and person).
    pub fn returns_of_gate(&self, run_id: &str, step_key: &str) -> Result<u32, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM review_verdicts v JOIN step_runs p ON p.id = v.producer_step_run_id
              WHERE v.run_id = ?1 AND p.step_key = ?2 AND v.verdict IN ('return', 'unclear')",
            params![run_id, step_key],
            |r| r.get(0),
        )?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    /// Story 4.26 (AD-42 *Escalation to a person*): whether the review gate
    /// on `step_key` of `run_id` escalated to a person (derived from the
    /// journal, never stored).
    pub fn review_escalated(&self, run_id: &str, step_key: &str) -> Result<bool, StoreError> {
        escalated(&self.conn, run_id, step_key)
    }

    /// Story 4.26 (AD-42, AD-10): the AI reviewer's notes a person sees on
    /// the escalated Review item `item_id`: every AI return or unclear
    /// verdict of its gate, oldest first, with its return number and the
    /// attempt it returned. Untrusted model text, for display as data
    /// only. Empty for any other item.
    pub fn escalation_notes(&self, item_id: &str) -> Result<Vec<EscalationNote>, StoreError> {
        let gate: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT p.run_id, p.step_key FROM inbox_items i JOIN step_runs p ON p.id = i.step_run_id
                  WHERE i.id = ?1 AND i.review_delivery IS NOT NULL",
                params![item_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((run_id, step_key)) = gate else {
            return Ok(Vec::new());
        };
        if !escalated(&self.conn, &run_id, &step_key)? {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(
            "SELECT v.return_no, p.attempt, v.verdict, v.note, v.code, v.taint
               FROM review_verdicts v JOIN step_runs p ON p.id = v.producer_step_run_id
              WHERE v.run_id = ?1 AND p.step_key = ?2 AND v.review_step_run_id IS NOT NULL
                AND v.verdict IN ('return', 'unclear')
              ORDER BY v.return_no, v.created_at, v.rowid",
        )?;
        let rows = st.query_map(params![run_id, step_key], |r| {
            Ok(EscalationNote {
                return_no: r.get(0)?,
                attempt: r.get(1)?,
                verdict: r.get(2)?,
                note: r.get(3)?,
                code: r.get(4)?,
                taint: taint_of(r.get(5)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 3.16 (D3): the review step run of a producing attempt, if any.
    pub fn review_step_of(&self, producer_step_run_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM step_runs WHERE review_of = ?1",
                params![producer_step_run_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Story 3.16 (AD-16): the reviewer seat `run_id` pinned for the
    /// hand-off of `step_key`, if that hand-off is reviewed.
    pub fn review_seat_of(
        &self,
        run_id: &str,
        step_key: &str,
    ) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT review_seat FROM run_hand_offs WHERE run_id = ?1 AND from_step = ?2 AND review_seat IS NOT NULL",
                params![run_id, step_key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Story 3.16b (AD-29 "Person review reads", owner item (a)): the text
    /// of the held document version the hand-off Review item `item_id`
    /// names, for `agentic gate`'s review display alone (`cargo xtask
    /// check-deps`): only while the item is open, unclosed, unexpired and
    /// before its due time by the writer's clock, and its version still
    /// `awaiting_review`; refused in words otherwise. It writes nothing.
    pub fn held_version_text_for_review(&self, item_id: &str) -> Result<String, StoreError> {
        let no = |why: &str| {
            refused(format!(
                "Inbox item {item_id} {why}, so no held version is read for its review (AD-29)"
            ))
        };
        type Item = (String, String, Option<String>, Option<String>, String);
        type Found = (Item, Option<i64>, Option<String>, Option<String>);
        let found: Option<Found> = self
            .conn
            .query_row(
                "SELECT i.kind, i.status, i.closed, i.expired_at, i.created_at, CASE WHEN h.review_person = 1 THEN h.review_timeout_ms END, v.id, v.review
                   FROM inbox_items i
                   JOIN handoff_deliveries d ON d.id = i.review_delivery AND d.review = 'held'
                   JOIN step_runs p ON p.id = i.step_run_id
                   LEFT JOIN run_hand_offs h ON h.run_id = p.run_id AND h.from_step = p.step_key AND h.review_seat IS NOT NULL
                   LEFT JOIN document_versions v ON v.id = d.payload_document_version
                  WHERE i.id = ?1",
                params![item_id],
                |r| {
                    Ok((
                        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )
            .optional()?;
        let Some(((kind, status, closed, expired, created), timeout, version, review)) = found
        else {
            return Err(no("is no held hand-off's Review item"));
        };
        if kind != "review" || status != "open" || closed.is_some() || expired.is_some() {
            return Err(no("is not open"));
        }
        if let Some(t) = timeout
            && crate::now() >= due(&created, t)?
        {
            return Err(no("is past its due time"));
        }
        let (Some(version), Some("awaiting_review")) = (version, review.as_deref()) else {
            return Err(no("names no document version awaiting review"));
        };
        self.version_markdown(&version, "review = 'awaiting_review'")?
            .ok_or_else(|| no("names a version with no text"))
    }

    /// Story 3.16 (Q3): the open person Review items of hand-offs whose due
    /// time (made + the pinned timeout) is at or before `now`, oldest first.
    /// Story 4.26, review round 1: never an item an AI review escalated to
    /// (it has no due time).
    pub fn overdue_reviews(&self, now: &str) -> Result<Vec<OverdueReview>, StoreError> {
        let now: jiff::Timestamp = now
            .parse()
            .map_err(|_| StoreError::Invalid(format!("`{now}` is not a timestamp")))?;
        let mut st = self.conn.prepare(
            "SELECT i.id, i.run_id, p.step_key, h.review_seat, i.created_at, h.review_timeout_ms
               FROM inbox_items i
               JOIN step_runs p ON p.id = i.step_run_id
               JOIN run_hand_offs h ON h.run_id = p.run_id AND h.from_step = p.step_key
               JOIN handoff_deliveries d ON d.id = i.review_delivery AND d.review = 'held'
              WHERE i.review_delivery IS NOT NULL AND i.status = 'open' AND i.closed IS NULL
                AND i.expired_at IS NULL AND h.review_timeout_ms IS NOT NULL
                AND h.review_person = 1
              ORDER BY i.created_at, i.rowid",
        )?;
        let rows: Vec<(String, String, String, String, String, i64)> = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (item_id, run_id, step_key, reviewer, created, timeout) in rows {
            let due_at = due(&created, timeout)?;
            if due_at <= now {
                out.push(OverdueReview {
                    item_id,
                    run_id,
                    step_key,
                    reviewer,
                    due_at: crate::ts(due_at),
                });
            }
        }
        Ok(out)
    }
}
