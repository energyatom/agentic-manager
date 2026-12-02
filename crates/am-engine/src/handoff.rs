//! Epic 3 story 15 (AD-41, D8): delivering hand-offs into other workflows.
//!
//! The store writes each delivery in the sending attempt's success commit;
//! the engine turns a pending delivery into another workflow into one
//! queued run right after that commit. [`deliver_pending`] does the same
//! for every delivery still pending (a crash between the commit and the
//! delivery, `agentic resume`), exactly once: the store's UNIQUE
//! `handoff_id` makes a second delivery change nothing.

use am_domain::Actor;
use am_store::{Store, StoreError, WriteCommand, new_id};

/// Delivers every pending hand-off into another workflow, as
/// `System(engine)`, in the order written: the ids of the runs it queued.
/// A delivery the store refuses (its sending run was stopped) stays as the
/// store left it.
pub fn deliver_pending(store: &Store) -> Result<Vec<String>, StoreError> {
    let pending = store.reader()?.pending_hand_offs()?;
    let writer = store.writer();
    let mut queued = Vec::new();
    for d in pending {
        let run_id = new_id();
        let done = writer.exec(
            Actor::System {
                component: "engine".into(),
            },
            WriteCommand::DeliverHandOff {
                delivery_id: d.id.clone(),
                run_id: run_id.clone(),
            },
        );
        if let Err(e) = &done {
            // Round 2, item 2: never swallowed; the store commits every
            // refusal it knows of, so this is its own error, and the
            // delivery stays for the next resume.
            tracing::warn!(delivery = %d.id, "a hand-off was not delivered: {e}");
        }
        if done.is_ok()
            && store
                .reader()?
                .delivery(&d.id)?
                .is_some_and(|now| now.to_run.as_deref() == Some(run_id.as_str()))
        {
            queued.push(run_id);
        }
    }
    Ok(queued)
}
