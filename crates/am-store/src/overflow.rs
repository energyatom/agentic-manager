//! Epic 3 story 10 (AD-8, AD-10, AD-15, AD-24, AD-25, AD-27, AD-28; plan
//! decision 1, decision 2, D7, D9): the context-overflow pause, the Human-only answer to its
//! Question and the engine's apply, once (migration 0018).
//!
//! - [`pause`]: a `running` attempt waits with one Question offering its
//!   choices and one `context_overflows` record, in one transaction.
//! - [`answer`]: a person's typed choice (and optional note, ticket 4's
//!   rules) on such a Question; AD-8's Human edge; `inbox.resolved` with the
//!   choice and the note's sha256, never its text.
//! - [`apply`]: the engine's apply of the committed answer, refused unless
//!   the committed resolver is a person, marked on the record in the same
//!   transaction as its effect, so it happens once.

use am_domain::local::WindowSource;
use am_domain::{Actor, Decision, InboxKind, QuestionChoice, StepStatus, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use crate::{
    Entry, NewInboxItem, StoreError, audit, check_note, create_item_with, finish_run, finish_step,
    flag, item_of, no_decision_on, require, resolver_words, run_open_for, step_of,
};

/// The record of one overflow pause, as the engine sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOverflow {
    pub id: String,
    /// The attempt's turn that did not fit (from 1).
    pub turn: i64,
    /// The link of the model chain it did not fit (0: the seat's model).
    pub link_index: i64,
    pub account: String,
    pub model: String,
    /// The assembled request's count (`count::prompt_tokens`).
    pub prompt_tokens: u64,
    /// The step's `max_output_tokens`: the room the answer needs.
    pub output_tokens: u32,
    /// The window it was checked against, and where it came from.
    pub window: u32,
    pub window_source: WindowSource,
    /// The read's D13 warning (review round 1, C2), if any.
    pub warning: Option<String>,
}

/// One `context_overflows` record, as committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverflowRow {
    pub id: String,
    pub step_run_id: String,
    pub turn: i64,
    pub link_index: i64,
    pub account: String,
    pub model: String,
    pub prompt_tokens: u64,
    pub output_tokens: u32,
    pub window: u32,
    pub window_source: WindowSource,
    /// The read's D13 warning (review round 1, C2).
    pub warning: Option<String>,
    /// How many calls the attempt had made when it paused (review round 1,
    /// C1): a later call is one made after the overflow.
    pub calls_before: i64,
    pub item_id: String,
    /// The answer's choice, filled by the apply.
    pub choice: Option<QuestionChoice>,
    /// When the engine applied the answer; `None` until then.
    pub applied_at: Option<String>,
    pub created_at: String,
}

/// The window a call was checked against, journaled with its reservation
/// (plan D7, D13): its size, its source and the read's warning, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallWindow {
    pub tokens: u32,
    pub source: WindowSource,
    pub warning: Option<String>,
}

/// A person's answer, as [`crate::Writer::answer_question`] sends it
/// (crate-private: no other caller can build one).
pub(crate) struct Answer {
    pub(crate) item_id: String,
    pub(crate) choice: QuestionChoice,
    pub(crate) note: Option<String>,
}

/// Choices as `inbox_items.choices` holds them: a JSON array of ids.
pub(crate) fn choices_json(choices: &[QuestionChoice]) -> String {
    json!(choices.iter().map(|c| c.as_str()).collect::<Vec<_>>()).to_string()
}

/// `inbox_items.choices` read back; an unknown id is an error, never a guess.
pub(crate) fn parse_choices(raw: Option<&str>) -> Result<Vec<QuestionChoice>, String> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let words: Vec<String> =
        serde_json::from_str(raw).map_err(|_| "its offered choices are not a list".to_string())?;
    words
        .iter()
        .map(|w| QuestionChoice::parse(w).ok_or_else(|| format!("the unknown choice `{w}`")))
        .collect()
}

fn refuse<T>(why: String) -> Result<T, StoreError> {
    Err(StoreError::Invalid(format!(
        "refused: {why}; nothing was changed"
    )))
}

/// [`crate::WriteCommand::PauseForOverflow`]: checks, the wait, the Question
/// with its choices and the record; its audit entries.
pub(crate) fn pause(
    tx: &Transaction,
    step_run_id: &str,
    overflow: &NewOverflow,
    choices: &[QuestionChoice],
    item: &NewInboxItem,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if choices.is_empty() {
        return refuse("an overflow's Question offers at least one choice".into());
    }
    for (n, c) in choices.iter().enumerate() {
        if choices[..n].contains(c) {
            return refuse(format!(
                "an overflow's Question offers `{}` twice",
                c.as_str()
            ));
        }
    }
    if item.kind != InboxKind::Question || item.payload.is_some() || item.max_returns.is_some() {
        return refuse(
            "an overflow raises a Question on its own attempt, with no payload and no max_returns"
                .into(),
        );
    }
    let in_range = |n: u64| (1..=16_777_216).contains(&n);
    if !in_range(u64::from(overflow.window)) || overflow.turn < 1 || overflow.link_index < 0 {
        return refuse(
            "an overflow names its turn (from 1), its link (from 0) and a window in 1..=16,777,216"
                .into(),
        );
    }
    let step = step_of(tx, step_run_id)?;
    require(&step, &[StepStatus::Running], "waits for a person")?;
    run_open_for(tx, &step)?;
    no_decision_on(tx, step_run_id)?;
    let already: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM context_overflows WHERE step_run_id = ?1)",
        params![step_run_id],
        |r| r.get(0),
    )?;
    if already {
        return refuse(format!(
            "step `{}` attempt {} has paused for its context window once already, and an attempt asks one Question",
            step.step_key, step.attempt
        ));
    }
    tx.execute(
        "UPDATE step_runs SET status = 'waiting_human', updated_at = ?2 WHERE id = ?1",
        params![step_run_id, now],
    )?;
    let attempt = step_of(tx, step_run_id)?;
    let waiting = (
        "step.waiting".to_string(),
        step_run_id.to_string(),
        Some(json!({
            "inputs": 0,
            "item": item.id,
            "taint": flag(attempt.taint),
        })),
    );
    let created = create_item_with(tx, &attempt, item, Some(&choices_json(choices)), now)?;
    tx.execute(
        "INSERT INTO context_overflows (id, step_run_id, turn, link_index, account, model, prompt_tokens, output_tokens, window, window_source, item_id, created_at, warning, calls_before) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, (SELECT COUNT(*) FROM model_calls WHERE step_run_id = ?2))",
        params![
            overflow.id,
            step_run_id,
            overflow.turn,
            overflow.link_index,
            overflow.account,
            overflow.model,
            i64::try_from(overflow.prompt_tokens).unwrap_or(i64::MAX),
            i64::from(overflow.output_tokens),
            i64::from(overflow.window),
            overflow.window_source.as_str(),
            item.id,
            now,
            overflow.warning
        ],
    )?;
    let recorded = (
        "context.overflowed".to_string(),
        overflow.id.clone(),
        Some(json!({
            "account": overflow.account,
            "item": item.id,
            "link_index": overflow.link_index,
            "model": overflow.model,
            "output_tokens": overflow.output_tokens,
            "prompt_tokens": overflow.prompt_tokens,
            "step_run_id": step_run_id,
            "turn": overflow.turn,
            "window": overflow.window,
            "window_source": overflow.window_source.as_str(),
        })),
    );
    Ok(vec![waiting, created, recorded])
}

/// [`crate::Writer::answer_question`], in its own transaction with its audit
/// entry; refused, with nothing written, unless `actor` is `Actor::Human`.
pub(crate) fn apply_answer(
    conn: &mut Connection,
    actor: &Actor,
    a: &Answer,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let (action, target, args) = answer(&tx, actor, a, &now)?;
    audit::append(&tx, actor, &action, &target, "ok", args.as_ref(), &now)?;
    tx.commit()?;
    Ok(())
}

fn answer(tx: &Transaction, actor: &Actor, a: &Answer, now: &str) -> Result<Entry, StoreError> {
    let refuse_w = |why: String| -> Result<Entry, StoreError> {
        Err(StoreError::Invalid(format!(
            "refused: {why}; nothing was written"
        )))
    };
    // The parameter's type already makes it a person; checked again.
    if !matches!(actor, Actor::Human { .. }) {
        return refuse_w(format!(
            "only a person answers a Question (AD-15, AD-28); {} cannot",
            actor.describe()
        ));
    }
    let Some(item) = item_of(tx, &a.item_id)? else {
        return refuse_w(format!("there is no Inbox item {}", a.item_id));
    };
    // Story 3.11 (AD-28 as amended): a closed Question is never answered.
    if let Some(words) = crate::closed_words(&item) {
        return refuse_w(words);
    }
    if item.status == "resolved" {
        return refuse_w(format!(
            "Inbox item {} was resolved already: `{}` by {} at {}; an item is resolved once",
            item.id,
            item.decision.map(Decision::as_str).unwrap_or("?"),
            resolver_words(item.resolved_by.as_deref()),
            item.resolved_at.as_deref().unwrap_or("?")
        ));
    }
    if item.kind != InboxKind::Question || item.choices.is_empty() {
        return refuse_w(format!(
            "Inbox item {} is not a Question that offers choices, so it is not answered with one",
            item.id
        ));
    }
    if !item.choices.contains(&a.choice) {
        let offered: Vec<&str> = item.choices.iter().map(|c| c.as_str()).collect();
        return refuse_w(format!(
            "Inbox item {} offers {}, not `{}` ({})",
            item.id,
            offered.join(", "),
            a.choice.as_str(),
            a.choice.label()
        ));
    }
    if a.note.is_some() {
        check_note(Decision::Answer, a.note.as_deref())?;
    }
    // AD-8's Human edge `waiting_human → running`; story 3.14 (D8, owner
    // Q1): a fan-in's Retry leaves it waiting, and the engine's apply moves
    // it back to `waiting_branches` once it re-checked config and caps.
    // Owner, 2026-12-02 (verbatim): "Refuse Continue when no branch
    // succeeded; the message names Retry and Stop as the options."
    if a.choice == QuestionChoice::ContinueWithFinished
        && crate::fanout::succeeded_branches(tx, &item.step_run_id)? == 0
    {
        return refuse_w(format!(
            "no branch succeeded, so Inbox item {} cannot continue with the finished branches: there are none to read; answer Retry to run the branches again, or Stop the run with `agentic stop`",
            item.id
        ));
    }
    let moved = if a.choice == QuestionChoice::RetryBranches {
        tx.execute(
            "UPDATE step_runs SET updated_at = ?2 WHERE id = ?1 AND status = 'waiting_human'",
            params![item.step_run_id, now],
        )?
    } else {
        tx.execute(
            "UPDATE step_runs SET status = 'running', updated_at = ?2 WHERE id = ?1 AND status = 'waiting_human'",
            params![item.step_run_id, now],
        )?
    };
    if moved != 1 {
        let step = step_of(tx, &item.step_run_id)?;
        return refuse_w(format!(
            "step `{}` attempt {} of Inbox item {} is {}, not waiting_human, so the Question has nothing to answer (AD-8)",
            step.step_key,
            step.attempt,
            item.id,
            step.status.as_str()
        ));
    }
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let n = tx.execute(
        "UPDATE inbox_items SET status = 'resolved', decision = 'answer', choice = ?2, note = ?3, resolved_by = ?4, resolved_at = ?5 WHERE id = ?1 AND status = 'open'",
        params![item.id, a.choice.as_str(), a.note, by, now],
    )?;
    if n != 1 {
        return refuse_w(format!("Inbox item {} is no longer open", item.id));
    }
    Ok((
        "inbox.resolved".into(),
        item.id.clone(),
        Some(json!({
            "choice": a.choice.as_str(),
            "decision": Decision::Answer.as_str(),
            "kind": item.kind.as_str(),
            "note_sha256": a.note.as_deref().map(audit::sha256_hex),
            "step_run_id": item.step_run_id,
            "taint": flag(item.taint),
        })),
    ))
}

/// [`crate::WriteCommand::ApplyAnswer`]: the engine's apply of a committed
/// answer, once; its audit entries.
pub(crate) fn apply(
    tx: &Transaction,
    item_id: &str,
    words: Option<&str>,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let Some(item) = item_of(tx, item_id)? else {
        return refuse(format!("there is no Inbox item {item_id}"));
    };
    // Story 3.11 (AD-28 as amended): a closed Question's answer is never
    // applied.
    if let Some(words) = crate::closed_words(&item) {
        return refuse(words);
    }
    if item.kind != InboxKind::Question || item.choices.is_empty() {
        return refuse(format!(
            "Inbox item {item_id} is not a Question that offers choices, so there is no answer to apply"
        ));
    }
    // Story 3.14 (D9): a fan-in Question's answer.
    if item.choices.iter().all(|c| c.is_fan_in()) {
        return crate::fanout::apply_fail(tx, &item, words, now);
    }
    let (Some(Decision::Answer), Some(choice), "resolved") =
        (item.decision, item.choice, item.status.as_str())
    else {
        return refuse(format!(
            "Inbox item {item_id} is open: no person has answered it, so there is nothing to apply (AD-15)"
        ));
    };
    // R3 (AD-15): only a person's committed answer is applied.
    if !matches!(item.resolver(), Some(Actor::Human { .. })) {
        return refuse(format!(
            "Inbox item {item_id} was not answered by a person ({}), and the engine applies only a person's answer (AD-15)",
            resolver_words(item.resolved_by.as_deref())
        ));
    }
    let Some(record) = overflow_where(tx, "item_id = ?1", item_id)? else {
        return refuse(format!(
            "Inbox item {item_id} has no overflow record, so its answer has nothing to apply"
        ));
    };
    if let Some(at) = &record.applied_at {
        return refuse(format!(
            "the answer `{}` to Inbox item {item_id} was applied already, at {at}",
            choice.as_str()
        ));
    }
    let step = step_of(tx, &item.step_run_id)?;
    if step.status != StepStatus::Running {
        return refuse(format!(
            "step `{}` attempt {} is {}, so the answer to Inbox item {item_id} cannot be applied",
            step.step_key,
            step.attempt,
            step.status.as_str()
        ));
    }
    let mark = |tx: &Transaction| -> Result<(), StoreError> {
        tx.execute(
            "UPDATE context_overflows SET choice = ?2, applied_at = ?3 WHERE id = ?1 AND applied_at IS NULL",
            params![record.id, choice.as_str(), now],
        )?;
        Ok(())
    };
    let applied = |extra: serde_json::Value| -> Entry {
        let mut args = json!({
            "choice": choice.as_str(),
            "item": item_id,
            "step_run_id": step.id,
        });
        if let (Some(a), Some(e)) = (args.as_object_mut(), extra.as_object()) {
            a.extend(e.clone());
        }
        ("question.applied".into(), record.id.clone(), Some(args))
    };
    match choice {
        QuestionChoice::UseFallback => {
            if words.is_some() {
                return refuse(
                    "Use fallback continues the attempt and carries no words of the engine's"
                        .into(),
                );
            }
            let label = format!("answer:{}@{}", step.step_key, step.attempt);
            tx.execute(
                "INSERT INTO step_inputs (step_run_id, kind, from_step_run, from_item, label, taint, created_at) VALUES (?1, 'question_answer', NULL, ?2, ?3, ?4, ?5)",
                params![step.id, item_id, label, flag(Taint::Clean), now],
            )?;
            mark(tx)?;
            Ok(vec![applied(json!({
                "from_link": record.link_index,
                "to_link": record.link_index + 1,
            }))])
        }
        QuestionChoice::ContinueWithFinished
        | QuestionChoice::RetryBranches
        | QuestionChoice::FailRun => refuse(format!(
            "the answer `{}` to Inbox item {item_id} belongs to a fan-in Question, not an overflow's",
            choice.as_str()
        )),
        QuestionChoice::SplitInput => {
            let Some(words) = words.filter(|w| !w.trim().is_empty()) else {
                return refuse(
                    "Split input ends the step and the run, and needs the engine's words for it"
                        .into(),
                );
            };
            mark(tx)?;
            let output = Some(words.to_string());
            finish_step(tx, &step.id, "failed", &output, now)?;
            finish_run(tx, &step.run_id, "failed", now)?;
            Ok(vec![
                applied(json!({})),
                (
                    "step.finished".into(),
                    step.id.clone(),
                    Some(json!({
                        "output_sha256": audit::sha256_hex(words),
                        "status": "failed",
                    })),
                ),
                (
                    "run.finished".into(),
                    step.run_id.clone(),
                    Some(json!({"status": "failed"})),
                ),
            ])
        }
    }
}

/// The record `filter` selects (with `id` as its one parameter).
pub(crate) fn overflow_where(
    conn: &Connection,
    filter: &str,
    id: &str,
) -> Result<Option<OverflowRow>, StoreError> {
    let raw = conn
        .query_row(
            &format!(
                "SELECT id, step_run_id, turn, link_index, account, model, prompt_tokens, output_tokens, window, window_source, item_id, choice, applied_at, created_at, warning, calls_before FROM context_overflows WHERE {filter}"
            ),
            params![id],
            |r| {
                Ok((
                    (
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                    ),
                    (
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, String>(9)?,
                        r.get::<_, String>(10)?,
                        r.get::<_, Option<String>>(11)?,
                        r.get::<_, Option<String>>(12)?,
                        r.get::<_, String>(13)?,
                    ),
                    (r.get::<_, Option<String>>(14)?, r.get::<_, i64>(15)?),
                ))
            },
        )
        .optional()?;
    let Some((
        (id, step_run_id, turn, link_index, account, model, prompt_tokens),
        (output_tokens, window, source, item_id, choice, applied_at, created_at),
        (warning, calls_before),
    )) = raw
    else {
        return Ok(None);
    };
    let window_source = WindowSource::parse(&source).ok_or_else(|| {
        StoreError::Invalid(format!(
            "overflow record {id} has the unknown window source `{source}`"
        ))
    })?;
    let choice = match choice {
        None => None,
        Some(c) => Some(QuestionChoice::parse(&c).ok_or_else(|| {
            StoreError::Invalid(format!("overflow record {id} has the unknown choice `{c}`"))
        })?),
    };
    Ok(Some(OverflowRow {
        id,
        step_run_id,
        turn,
        link_index,
        account,
        model,
        prompt_tokens: u64::try_from(prompt_tokens).unwrap_or_default(),
        output_tokens: u32::try_from(output_tokens).unwrap_or_default(),
        window: u32::try_from(window).unwrap_or_default(),
        window_source,
        warning,
        calls_before,
        item_id,
        choice,
        applied_at,
        created_at,
    }))
}
