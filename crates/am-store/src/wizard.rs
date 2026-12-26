//! The first-run wizard's progress (epic 5 story 16; AD-32), migration
//! 0054: one row per completed step, 1 to 4, in the project's own store.
//!
//! [`complete`] is `WriteCommand::CompleteWizardStep`: a person's alone, and
//! only after the step before it. Completing a step again changes nothing
//! and writes no second audit entry: who completed it first, and when, stay.

use am_domain::Actor;
use rusqlite::{Transaction, params};
use serde_json::json;

use crate::{Entry, Reader, StoreError};

const STEPS: std::ops::RangeInclusive<u8> = 1..=4;

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

fn is_done(tx: &Transaction, step: u8) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM wizard_steps WHERE step = ?1)",
        params![step],
        |r| r.get(0),
    )?)
}

/// [`crate::WriteCommand::CompleteWizardStep`]; `None` when the step was
/// complete already.
pub(crate) fn complete(
    tx: &Transaction,
    actor: &Actor,
    step: u8,
    now: &str,
) -> Result<Option<Entry>, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person completes a step of the first-run wizard (AD-32); {} cannot",
            actor.describe()
        )));
    }
    if !STEPS.contains(&step) {
        return Err(refused(format!("the first-run wizard has no step {step}")));
    }
    if is_done(tx, step)? {
        return Ok(None);
    }
    if step > *STEPS.start() && !is_done(tx, step - 1)? {
        return Err(refused(format!(
            "step {step} of the first-run wizard comes after step {}",
            step - 1
        )));
    }
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    tx.execute(
        "INSERT INTO wizard_steps (step, done_by, done_at) VALUES (?1, ?2, ?3)",
        params![step, by, now],
    )?;
    Ok(Some((
        "wizard.step_completed".into(),
        format!("wizard/{step}"),
        Some(json!({"step": step})),
    )))
}

impl Reader {
    /// The first-run wizard's completed steps, ascending; empty for a
    /// project that was never in it.
    pub fn wizard_steps(&self) -> Result<Vec<u8>, StoreError> {
        let mut st = self
            .conn
            .prepare("SELECT step FROM wizard_steps ORDER BY step")?;
        Ok(st
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<u8>, _>>()?)
    }
}
