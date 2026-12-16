//! The engine's side of the Owner gate (epic 3 story 4; AD-8, AD-15,
//! AD-28, AD-36): applying a decision a person committed on a gate's
//! Review item. The person resolved the item (the store's Human-only
//! command, which this crate never names: AD-15, `cargo xtask
//! check-deps`); the engine applies what they decided, as
//! `System(engine)`, in its own transaction, decided from committed rows:
//!
//! - approve: the gate attempt succeeds, and the step after it receives the
//!   Review's payload ([`crate::run`]);
//! - return: within the Review item's `max_returns`, the gate loops back to
//!   the producing step, whose new attempt receives the note; past it, the
//!   gate fails with one Failure item (the engine's words: the step,
//!   `max_returns` and its value, the Review item; never the note) and the
//!   run fails;
//! - reject: the gate and the run fail, with no Failure item; the reason
//!   names who rejected it.
//!
//! Story 3.10 (AD-8, AD-10 (b), AD-15; plan decision 1, decision 2, D8): the answer a
//! person committed on a context-overflow Question is applied the same way,
//! as `System(engine)`, once (`WriteCommand::ApplyAnswer`, which marks the
//! overflow record in the transaction of its effect), and refused before
//! any write when the committed resolver is not a person:
//!
//! - Use fallback: the attempt keeps running, with one `question_answer`
//!   input naming the item (the note stays there); the drive goes on at the
//!   overflow's turn on the next link ([`crate::resume`]);
//! - Split input (owner Q3 (a)): the step and the run fail in the engine's
//!   words; the engine splits nothing.
//!
//! The return count is the journal's (AD-36): this run's Review items on
//! attempts of the gate's step resolved `return`, this one included; the
//! writer counts it again inside its transaction and refuses an apply that
//! disagrees.

use am_domain::{Actor, Decision, InboxKind, QuestionChoice};
use am_store::{NewInboxItem, Reader, StoreError, WriteCommand, Writer, new_id};

/// What an apply did, for the caller's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The run of the item.
    pub run_id: String,
    /// The decision that was applied.
    pub decision: Decision,
    /// Whether the apply finished the run `failed` (a reject, a return past
    /// the maximum).
    pub run_failed: bool,
    /// Why the run failed, in words, when it did.
    pub reason: Option<String>,
    /// The Failure item a return past the maximum (or a held hand-off's
    /// reject) raised.
    pub item: Option<String>,
    /// Story 3.10: the choice applied, on an overflow's Question.
    pub choice: Option<QuestionChoice>,
}

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// Applies the decision a person committed on the Review item `item_id`
/// (story 3.4): reads the item, its gate attempt and the return count from
/// `reader`, then sends the one `WriteCommand::ApplyResolution` through
/// `writer` as `System(engine)`, with the Failure item when a return is
/// past the item's `max_returns`. Refused (and nothing changes) on an open
/// item, an item that is not a Review, and a decision applied already.
pub fn apply_resolution(
    writer: &Writer,
    reader: &Reader,
    item_id: &str,
) -> Result<Applied, StoreError> {
    apply_resolution_with(&|actor, cmd| writer.exec(actor, cmd), reader, item_id)
}

/// [`apply_resolution`] through `exec` (a drive's counted writer).
pub(crate) fn apply_resolution_with(
    exec: &(dyn Fn(Actor, WriteCommand) -> Result<(), StoreError> + Send + Sync),
    reader: &Reader,
    item_id: &str,
) -> Result<Applied, StoreError> {
    let item = reader.inbox_item(item_id)?.ok_or_else(|| {
        StoreError::Invalid(format!(
            "refused: there is no Inbox item {item_id}; nothing was changed"
        ))
    })?;
    let Some(decision) = item.decision.filter(|_| item.status == "resolved") else {
        return Err(StoreError::Invalid(format!(
            "refused: Inbox item {item_id} is open: no person has decided on it, so there is nothing to apply (AD-15); nothing was changed"
        )));
    };
    if item.kind == InboxKind::Question && !item.choices.is_empty() {
        return apply_answer(exec, reader, item);
    }
    if item.kind != InboxKind::Review {
        return Err(StoreError::Invalid(format!(
            "refused: the decision on {} item {item_id} has nothing for the engine to apply in this version; nothing was changed",
            item.kind.title()
        )));
    }
    let gate = reader
        .steps(&item.run_id)?
        .into_iter()
        .find(|s| Some(s.id.as_str()) == item.step_run_id.as_deref())
        .ok_or_else(|| {
            StoreError::Invalid(format!(
                "refused: the step run {} of Inbox item {item_id} is not in its run; nothing was changed",
                item.step_run_id.as_deref().unwrap_or("none")
            ))
        })?;
    let who = item
        .resolver()
        .map(|by| by.describe())
        .unwrap_or_else(|| "an unknown resolver".into());
    let mut applied = Applied {
        run_id: item.run_id.clone(),
        decision,
        run_failed: false,
        reason: None,
        item: None,
        choice: None,
    };
    let mut past_max = None;
    match decision {
        Decision::Reject => {
            applied.run_failed = true;
            applied.reason = Some(format!(
                "rejected at step `{}` by {who} (Review item {item_id})",
                gate.step_key
            ));
            // Review round 2, item 5b: a held hand-off's reject raises one
            // Failure item, and the outcome names it.
            if crate::review::holds(reader, &item.run_id, &gate.id)? {
                let failure = NewInboxItem {
                    id: new_id(),
                    kind: InboxKind::Failure,
                    payload: Some(gate.id.clone()),
                    taint: item.taint,
                    title: "A reviewed hand-off was rejected".into(),
                    body: format!(
                        "The hand-off of step `{}` (attempt {}) did not pass its review.",
                        gate.step_key, gate.attempt
                    ),
                    max_returns: None,
                };
                applied.item = Some(failure.id.clone());
                past_max = Some(failure);
            }
        }
        Decision::Return => {
            let max = item.max_returns.unwrap_or(0);
            // Story 3.16 (D9): a hand-off's Review item counts on its review
            // gate's returns, this one included.
            let held = crate::review::holds(reader, &item.run_id, &gate.id)?;
            let returns = if held {
                reader.returns_of_gate(&item.run_id, &gate.step_key)? + 1
            } else {
                reader.returns_at(&item.run_id, &gate.step_key)?
            };
            // Story 4.26 (AD-42 *Escalation to a person*): a person's return
            // on a gate whose AI review escalated is never counted.
            let escalated = held && reader.review_escalated(&item.run_id, &gate.step_key)?;
            if returns > max && !escalated {
                let failure = NewInboxItem {
                    id: new_id(),
                    kind: InboxKind::Failure,
                    payload: Some(gate.id.clone()),
                    taint: item.taint,
                    title: format!("Step {} was returned too often", gate.step_key),
                    body: format!(
                        "Step `{}` was returned {returns} times, past its max_returns of {max}, so the step failed and the run failed. The last return was on Review item {item_id}.",
                        gate.step_key
                    ),
                    max_returns: None,
                };
                applied.run_failed = true;
                applied.reason = Some(format!(
                    "step `{}` failed: it was returned {returns} times, past its max_returns of {max}",
                    gate.step_key
                ));
                applied.item = Some(failure.id.clone());
                past_max = Some(failure);
            }
        }
        // Every other decision (story 4.10: a Proposal's too, which the
        // engine never applies) raises no Failure item here.
        _ => {}
    }
    exec(
        engine(),
        WriteCommand::ApplyResolution {
            item_id: item_id.to_string(),
            past_max,
        },
    )?;
    Ok(applied)
}

/// The words a run ends with when the owner chose Split input at `key`
/// (owner Q3 (a)): the engine splits nothing.
pub fn split_input_words(key: &str) -> String {
    format!(
        "you chose Split input at step `{key}`: split its input (for example across steps) and run it again; nothing was cut"
    )
}

/// The words a run ends with when the owner chose Fail at the fan-in
/// `key` (story 3.14, D9).
pub fn fail_run_words(key: &str) -> String {
    format!("you chose to fail the run at the fan-in `{key}`; no branch is run again")
}

/// Story 3.10: applies the answer a person committed on the overflow
/// Question `item` (see the module docs). The resolver is read as committed
/// and must be a person before anything is written.
fn apply_answer(
    exec: &(dyn Fn(Actor, WriteCommand) -> Result<(), StoreError> + Send + Sync),
    reader: &Reader,
    item: am_store::InboxItemRow,
) -> Result<Applied, StoreError> {
    let Some(choice) = item.choice else {
        return Err(StoreError::Invalid(format!(
            "refused: Inbox item {} holds no choice, so there is nothing to apply; nothing was changed",
            item.id
        )));
    };
    // R3 (AD-10 (b), AD-15): a forged resolver is refused before any write.
    if !matches!(item.resolver(), Some(Actor::Human { .. })) {
        return Err(StoreError::Invalid(format!(
            "refused: Inbox item {} was not answered by a person, and the engine applies only a person's answer (AD-15); nothing was changed",
            item.id
        )));
    }
    let step = reader
        .steps(&item.run_id)?
        .into_iter()
        .find(|s| Some(s.id.as_str()) == item.step_run_id.as_deref())
        .ok_or_else(|| {
            StoreError::Invalid(format!(
                "refused: the step run {} of Inbox item {} is not in its run; nothing was changed",
                item.step_run_id.as_deref().unwrap_or("none"),
                item.id
            ))
        })?;
    let mut applied = Applied {
        run_id: item.run_id.clone(),
        decision: Decision::Answer,
        run_failed: false,
        reason: None,
        item: None,
        choice: Some(choice),
    };
    let words = match choice {
        QuestionChoice::UseFallback => None,
        QuestionChoice::SplitInput => {
            let words = split_input_words(&step.step_key);
            applied.run_failed = true;
            applied.reason = Some(words.clone());
            Some(words)
        }
        // Story 3.14 (D7, D8): a fan-in's Continue is applied by its start,
        // and its Retry by the drive's `RetryBranches` (once config and caps
        // are re-checked); nothing is written here.
        QuestionChoice::ContinueWithFinished | QuestionChoice::RetryBranches => {
            return Ok(applied);
        }
        QuestionChoice::FailRun => {
            let words = fail_run_words(&step.step_key);
            applied.run_failed = true;
            applied.reason = Some(words.clone());
            Some(words)
        }
    };
    exec(
        engine(),
        WriteCommand::ApplyAnswer {
            item_id: item.id.clone(),
            words,
        },
    )?;
    Ok(applied)
}
