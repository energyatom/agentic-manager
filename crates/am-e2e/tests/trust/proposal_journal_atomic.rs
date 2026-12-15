//! Trust test, story 4.33a, MUST-FIX (a) (DR-367; PR 195 question 22;
//! AD-8, AD-10, AD-28): a Proposal and its `propose_change` call are
//! journaled together, in one transaction, through the engine.
//!
//! - A fail point after the Proposal insert rolls back the Proposal, its
//!   item and the call's finish together: no Proposal, no item, and the
//!   call is never `succeeded` (the engine finishes it `failed`).
//! - The raise outlasting the step's wall clock leaves both (a Proposal
//!   and a `succeeded` call) or neither, never an open Proposal behind a
//!   failed call: the engine does not race `propose_change` against the
//!   deadline.
//! - A kill after the call was journaled `issued` (before the raise
//!   committed), then a resume, gives exactly one Proposal and a
//!   `succeeded` call: the resume keeps an issued `propose_change` issued
//!   and runs it once at its place.
//!
//! Test hooks pinned: `am_store::testing::fail_proposal_after_insert(bool)`
//! and `am_store::testing::delay_proposal_raise(Option<Duration>)`.
//! FakeLlm only; written before the code.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/resume.rs"]
mod resume_rig;

#[path = "support/proposal.rs"]
mod proposal;

use std::path::Path;
use std::time::Duration;

use am_engine::run::{Limits, RunPlan, run_plan};
use am_store::{Reader, Store, ToolCallRow};
use proposal::*;
use support::*;
use tokio_util::sync::CancellationToken;

fn propose_calls(reader: &Reader, key: &str) -> Vec<ToolCallRow> {
    resume_rig::tools_of_step(reader, key)
        .into_iter()
        .filter(|c| c.tool == PROPOSE)
        .collect()
}

/// Never an open Proposal behind a failed (or unfinished) call: every
/// Proposal's call is `succeeded`, and a call that is not has no Proposal.
fn assert_together(db: &Path, run: &str) -> (usize, Vec<ToolCallRow>) {
    let reader = Reader::open(db).unwrap();
    let made = reader.proposals(run).unwrap();
    let calls = propose_calls(&reader, "a");
    for p in &made {
        let call = calls
            .iter()
            .find(|c| {
                Some(c.step_run_id.as_str()) == p.step_run_id.as_deref()
                    && Some(c.call_seq) == p.call_seq
            })
            .expect("the Proposal's call");
        assert_eq!(
            call.status, "succeeded",
            "a Proposal behind a {} call",
            call.status
        );
        assert_eq!(call.result_kind.as_deref(), Some("untrusted"));
        assert_eq!(call.result_label.as_deref(), Some("tool:propose_change"));
        assert!(
            call.result_text
                .as_deref()
                .is_some_and(|t| t.contains(&p.id)),
            "the receipt names the Proposal: {call:?}"
        );
    }
    for c in &calls {
        if c.status != "succeeded" {
            assert!(
                made.iter().all(|p| p.call_seq != Some(c.call_seq)),
                "no Proposal behind call {} ({})",
                c.call_seq,
                c.status
            );
        }
    }
    let items = reader
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::Proposal)
        .count();
    assert_eq!(items, made.len(), "one item per Proposal");
    (made.len(), calls)
}

#[tokio::test]
async fn a_fail_point_after_the_insert_rolls_back_proposal_item_and_finish() {
    let p = project();
    am_store::testing::fail_proposal_after_insert(true);
    let llm = proposer(&[propose_args(&[])]);
    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![proposing(step("a", llm))]),
        CancellationToken::new(),
    )
    .await
    .expect("the run is journaled");
    am_store::testing::fail_proposal_after_insert(false);
    let (made, calls) = assert_together(&p.db, &outcome.run_id);
    assert_eq!(made, 0, "nothing of the raise committed");
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "failed", "the engine finished it failed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deadline_during_the_raise_leaves_both_or_neither() {
    let p = project();
    am_store::testing::delay_proposal_raise(Some(Duration::from_millis(1500)));
    let llm = proposer(&[propose_args(&[])]);
    let mut a = proposing(step("a", llm));
    a.limits = Limits {
        wall_clock: Duration::from_millis(700),
        ..a.limits
    };
    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![a]),
        CancellationToken::new(),
    )
    .await
    .expect("the run is journaled");
    am_store::testing::delay_proposal_raise(None);
    let (made, calls) = assert_together(&p.db, &outcome.run_id);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    // The raise is never raced: it committed whole, with its call.
    assert_eq!(made, 1);
    assert_eq!(calls[0].status, "succeeded");
}

/// True once `a`'s `propose_change` call is journaled `issued`.
fn issued(reader: &Reader) -> bool {
    propose_calls(reader, "a")
        .iter()
        .any(|c| c.status == "issued")
}

fn the_plan() -> RunPlan {
    plan(vec![proposing(step("a", proposer(&[propose_args(&[])])))])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kill_after_issued_then_a_resume_makes_exactly_one_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let run = resume_rig::kill_when(&db, &the_plan(), None, issued).await;
    {
        let reader = Reader::open(&db).unwrap();
        assert!(
            reader.proposals(&run).unwrap().is_empty(),
            "killed before the raise"
        );
        assert_eq!(propose_calls(&reader, "a")[0].status, "issued");
    }

    // The resumed attempt's model says it is done once its call is answered.
    let after = plan(vec![proposing(step("a", texts(&[PROPOSED])))]);
    let done = resume_rig::resumed(&db, &run, &after).await;
    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);

    let (made, calls) = assert_together(&db, &run);
    assert_eq!(made, 1, "exactly one Proposal");
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "succeeded");
    let store = Store::open(&db).unwrap();
    assert_eq!(proposal_items(&store, &run).len(), 1);
}
