//! Story 3.8 (AD-8, AD-9, AD-19, AD-25; owner Q1, Q6): the tries of a turn
//! and the queue of manual starts. Every try is its own `model_calls` row
//! (migration 0015): its Account, model, turn and kind are written by the
//! reservation and fixed; why it was left is written once, before or with
//! its settlement. A run is `queued` only as [`crate::WriteCommand::QueueRun`]
//! inserts it, and leaves the queue only by
//! [`crate::WriteCommand::StartQueuedRun`] or
//! [`crate::WriteCommand::CancelQueuedRun`].

use rusqlite::{Transaction, params};
use serde_json::{Value, json};

use crate::{RunDestination, StoreError};

/// What a try is to its turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TryKind {
    /// The turn's first try on the link it starts on.
    First,
    /// Another try on the same link after a transient error.
    Retry,
    /// The first try on the next link after a switch.
    Fallback,
}

impl TryKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TryKind::First => "first",
            TryKind::Retry => "retry",
            TryKind::Fallback => "fallback",
        }
    }

    pub(crate) fn parse(word: &str) -> Option<TryKind> {
        match word {
            "first" => Some(TryKind::First),
            "retry" => Some(TryKind::Retry),
            "fallback" => Some(TryKind::Fallback),
            _ => None,
        }
    }
}

/// Why a try was left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftReason {
    /// A transient error: retried on the same link (or, past the maximum,
    /// the end of the link).
    Transient,
    /// Any other error: no retry.
    Error,
    /// The per-call limit passed.
    Timeout,
    /// The model refused.
    Refusal,
    /// The Account's breaker was open (a skipped link has no row, so this
    /// is never on one).
    Breaker,
    /// Story 3.10: the link's context window could not be read and nothing
    /// is declared (owner Q4), or the owner chose Use fallback after an
    /// overflow; never on a row (the link made no call).
    Window,
}

impl LeftReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            LeftReason::Transient => "transient",
            LeftReason::Error => "error",
            LeftReason::Timeout => "timeout",
            LeftReason::Refusal => "refusal",
            LeftReason::Breaker => "breaker",
            LeftReason::Window => "window",
        }
    }

    pub(crate) fn parse(word: &str) -> Option<LeftReason> {
        match word {
            "transient" => Some(LeftReason::Transient),
            "error" => Some(LeftReason::Error),
            "timeout" => Some(LeftReason::Timeout),
            "refusal" => Some(LeftReason::Refusal),
            "breaker" => Some(LeftReason::Breaker),
            "window" => Some(LeftReason::Window),
            _ => None,
        }
    }
}

/// Why a try was left and its run-log line (the engine's words, never a
/// response body, AD-25).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub reason: LeftReason,
    pub words: String,
}

/// The most characters a run-log line keeps.
const MAX_WORDS: usize = 300;

/// Writes why the open call `call_id` was left, before its settlement in the
/// same transaction; nothing for `None`. The audit argument is the reason.
pub(crate) fn set_left(
    tx: &Transaction,
    call_id: &str,
    left: Option<&Left>,
    args: &mut serde_json::Map<String, Value>,
) -> Result<(), StoreError> {
    let Some(left) = left else {
        return Ok(());
    };
    let words: String = left
        .words
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_WORDS)
        .collect();
    // Review R9: no words yet (a retry not decided); written once later.
    let words = (!words.is_empty()).then_some(words);
    let n = tx.execute(
        "UPDATE model_calls SET left_reason = ?2, left_words = ?3 WHERE id = ?1 AND settled = 0",
        params![call_id, left.reason.as_str(), words],
    )?;
    if n != 1 {
        return Err(StoreError::Invalid(format!("call {call_id} is not open")));
    }
    args.insert("left_reason".into(), json!(left.reason.as_str()));
    Ok(())
}

/// Review R1 (AD-19): refused while `workflow` has an unfinished run that
/// is not queued.
pub(crate) fn no_active_run(tx: &Transaction, workflow: &str) -> Result<(), StoreError> {
    let active: Option<String> = tx
        .query_row(
            "SELECT id FROM runs WHERE workflow = ?1 AND status NOT IN ('succeeded', 'failed', 'cancelled', 'queued') LIMIT 1",
            params![workflow],
            |r| r.get(0),
        )
        .ok();
    match active {
        Some(id) => Err(StoreError::Invalid(format!(
            "refused: the workflow `{workflow}` has the active run {id}, and a workflow has one active run at a time (AD-19); queue the start instead; nothing was changed"
        ))),
        None => Ok(()),
    }
}

/// The engine's words as the journal keeps them: one bounded line.
fn kept(words: &str) -> String {
    words
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_WORDS)
        .collect()
}

/// [`crate::WriteCommand::CallCut`]: which limit ended a call, audited; and
/// the run-log line of one that has none, while it is open.
pub(crate) fn call_cut(
    tx: &Transaction,
    call_id: &str,
    words: &str,
    line: Option<&str>,
) -> Result<crate::Entry, StoreError> {
    let known: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM model_calls WHERE id = ?1)",
        params![call_id],
        |r| r.get(0),
    )?;
    if !known {
        return Err(StoreError::Invalid(format!(
            "refused: there is no model call {call_id}; nothing was written"
        )));
    }
    if let Some(line) = line {
        tx.execute(
            "UPDATE model_calls SET left_words = ?2 WHERE id = ?1 AND settled = 0 AND left_words IS NULL",
            params![call_id, kept(line)],
        )?;
    }
    Ok((
        "model_call.cut_off".into(),
        call_id.to_string(),
        Some(json!({"words": kept(words)})),
    ))
}

/// [`crate::WriteCommand::LeftWords`]: a left try's run-log line, once.
pub(crate) fn left_words(
    tx: &Transaction,
    call_id: &str,
    words: &str,
) -> Result<crate::Entry, StoreError> {
    let words = kept(words);
    let n = tx.execute(
        "UPDATE model_calls SET left_words = ?2 WHERE id = ?1 AND left_reason IS NOT NULL AND left_words IS NULL",
        params![call_id, words],
    )?;
    if n != 1 {
        return Err(StoreError::Invalid(format!(
            "refused: call {call_id} was not left, or has its words already; nothing was changed"
        )));
    }
    Ok((
        "model_call.left_words".into(),
        call_id.to_string(),
        Some(json!({})),
    ))
}

/// Story 5.5a: how the latest settled call of an Account ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastCall {
    /// UTC RFC 3339 with ms and `Z`.
    pub settled_at: String,
    /// Why the try was left, with its run-log words ([`crate::person_words`]);
    /// `None` for a call that served.
    pub left_words: Option<am_domain::UntrustedData>,
}

impl crate::Reader {
    /// The latest settled call of `account` in this project's journal: what
    /// the provider last said to it. A call with no known answer (`lost`)
    /// says nothing and is not one.
    pub fn last_call_of(&self, account: &str) -> Result<Option<LastCall>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, settled_at, left_words FROM model_calls \
             WHERE account = ?1 AND settled <> 0 AND settled_at IS NOT NULL AND status <> 'lost' \
             ORDER BY settled_at DESC, id DESC LIMIT 1",
        )?;
        let mut rows = st.query(params![account])?;
        let Some(r) = rows.next()? else {
            return Ok(None);
        };
        let call: String = r.get(0)?;
        Ok(Some(LastCall {
            settled_at: r.get(1)?,
            left_words: r
                .get::<_, Option<String>>(2)?
                .map(|w| am_domain::UntrustedData::text(format!("model_call:{call}"), w)),
        }))
    }
}

/// [`crate::WriteCommand::QueueRun`]: the run `queued`, with no steps and no
/// snapshot.
pub(crate) fn queue_run(
    tx: &Transaction,
    run_id: &str,
    workflow: &str,
    origin: &str,
    now: &str,
) -> Result<crate::Entry, StoreError> {
    tx.execute(
        "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at) VALUES (?1, ?2, ?3, 'queued', ?4, ?4)",
        params![run_id, workflow, origin, now],
    )?;
    Ok((
        "run.queued".into(),
        run_id.to_string(),
        Some(json!({"origin": origin, "workflow": workflow})),
    ))
}

fn status_of(tx: &Transaction, run_id: &str) -> Result<String, StoreError> {
    tx.query_row(
        "SELECT status FROM runs WHERE id = ?1",
        params![run_id],
        |r| r.get(0),
    )
    .map_err(|_| StoreError::Invalid(format!("refused: there is no run {run_id}")))
}

/// [`crate::WriteCommand::StartQueuedRun`]: a `queued` run `running`, its
/// snapshot pinned and its steps queued now.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_queued(
    tx: &Transaction,
    run_id: &str,
    steps: &[String],
    branches: &[crate::NewBranch],
    config_hash: &Option<String>,
    accounts_sha256: &Option<String>,
    destinations: &[RunDestination],
    now: &str,
) -> Result<crate::Entry, StoreError> {
    let status = status_of(tx, run_id)?;
    if status != "queued" {
        return Err(StoreError::Invalid(format!(
            "refused: run {run_id} is {status}, not queued, so it does not start from the queue; nothing was changed"
        )));
    }
    let workflow: String = tx.query_row(
        "SELECT workflow FROM runs WHERE id = ?1",
        params![run_id],
        |r| r.get(0),
    )?;
    no_active_run(tx, &workflow)?;
    tx.execute(
        "UPDATE runs SET status = 'running', config_hash = ?2, accounts_sha256 = ?3, updated_at = ?4 WHERE id = ?1",
        params![run_id, config_hash, accounts_sha256, now],
    )?;
    for d in destinations {
        tx.execute(
            "INSERT INTO run_accounts (run_id, account_id, provider, scheme, host, port, key_state, path) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![run_id, d.account_id, d.provider, d.scheme, d.host, i64::from(d.port), d.key_state, d.path],
        )?;
    }
    crate::fanout::insert_steps(tx, run_id, steps, branches, now)?;
    let mut args = json!({"config_hash": config_hash, "steps": steps.len()});
    if !branches.is_empty() {
        args["branches"] = json!(branches.len());
    }
    if let Some(h) = accounts_sha256 {
        args["accounts_sha256"] = json!(h);
    }
    Ok(("run.started".into(), run_id.to_string(), Some(args)))
}

/// [`crate::WriteCommand::CancelQueuedRun`]: a `queued` run `cancelled`
/// and finished; any other is refused.
pub(crate) fn cancel_queued(
    tx: &Transaction,
    run_id: &str,
    now: &str,
) -> Result<crate::Entry, StoreError> {
    let status = status_of(tx, run_id)?;
    if status != "queued" {
        return Err(StoreError::Invalid(format!(
            "refused: run {run_id} is {status}, not queued; only a queued run is cancelled this way, and nothing was changed"
        )));
    }
    tx.execute(
        "UPDATE runs SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![run_id, now],
    )?;
    Ok((
        "run.cancelled".into(),
        run_id.to_string(),
        Some(json!({"was": "queued"})),
    ))
}
