//! Epic 3 story 17, lineage and the review gate (AD-42, AD-43, AD-29
//! "Held versions"; owner requirements 2026-12-03): lineage reads
//! `review_inputs` as well as `step_inputs`, and covers the held versions
//! of story 3.16b, the verdicts with the version each reviewer was shown,
//! and the hand-off deliveries.
//!
//! FakeLlm only; generic ids (AD-23). Written before `am_engine::lineage`
//! exists.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/review.rs"]
mod review;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/lineage.rs"]
mod rig;

use std::sync::Arc;

use am_domain::LlmProvider;
use am_engine::run::{ReviewPlan, RunPlan};
use handoff::*;
use review::*;
use rig::*;
use support::*;

const RECEIVER: &str = "take";
const NOTE: &str = "fix the totals before this goes on";

/// [`PRODUCER`] versions [`DOCUMENT`] and hands the version into
/// [`RECEIVER`] (team [`OTHER_TEAM`]) under `review`.
fn document_flow(
    producer: Arc<dyn LlmProvider>,
    receiver: Arc<dyn LlmProvider>,
    review: ReviewPlan,
) -> RunPlan {
    let base = plan(vec![
        documenting(cloudy(step(PRODUCER, producer)), DOCUMENT),
        received(step(RECEIVER, receiver)),
    ]);
    with_review(
        RunPlan {
            money: eur(),
            ..base
        },
        into_step(PRODUCER, RECEIVER, &[OTHER_TEAM], document_payload()),
        review,
    )
}

/// An AI reviewer returns the first draft, then approves the second: the
/// lineage of the approved version lists, producers first, draft 1, its
/// reviewer, draft 2 (which reads the return note from the first verdict)
/// and its reviewer. The first version stays in history as `returned`, the
/// second is `approved`; each verdict names the version its reviewer was
/// shown; each reviewer is a node of its own with its Account, model and
/// cost; each reviewer's input is the held delivery; the whole walk equals
/// the journal and its costs sum to the ledger.
#[tokio::test]
async fn a_returned_then_approved_document_shows_both_versions_both_verdicts_and_both_reviewers() {
    let p = project();
    let checker = says_in_turn(&[returned(NOTE), approve()]);
    let plan = document_flow(
        drafts(),
        texts(&[TAKEN]),
        ai_review(PRODUCER, checker, 2, None),
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "succeeded", "{out:?}");
    let v = versions(&p.db);
    assert_eq!(v.len(), 2, "{v:#?}");

    let l = lineage(&p.db, &v[1].id);

    let keys: Vec<(String, i64)> = l
        .nodes
        .iter()
        .map(|n| (n.step_key.clone(), n.attempt))
        .collect();
    assert_eq!(
        keys,
        vec![
            (PRODUCER.to_string(), 1),
            (review_key(PRODUCER), 1),
            (PRODUCER.to_string(), 2),
            (review_key(PRODUCER), 2),
        ]
    );
    let (first_draft, first_review, second_draft, second_review) =
        (&l.nodes[0], &l.nodes[1], &l.nodes[2], &l.nodes[3]);
    assert_eq!(first_draft.version.as_ref().unwrap().review, "returned");
    assert_eq!(first_draft.version.as_ref().unwrap().id, v[0].id);
    assert_eq!(second_draft.version.as_ref().unwrap().review, "approved");
    assert_eq!(second_draft.version.as_ref().unwrap().id, v[1].id);
    assert_eq!(first_draft.verdicts.len(), 1);
    assert_eq!(first_draft.verdicts[0].verdict, "return");
    assert_eq!(first_draft.verdicts[0].note.as_deref(), Some(NOTE));
    assert_eq!(
        first_draft.verdicts[0].shown_version.as_deref(),
        Some(v[0].id.as_str())
    );
    assert_eq!(
        first_draft.verdicts[0].review_step.as_deref(),
        Some(first_review.id.as_str())
    );
    assert_eq!(second_draft.verdicts.len(), 1);
    assert_eq!(second_draft.verdicts[0].verdict, "approve");
    assert_eq!(
        second_draft.verdicts[0].shown_version.as_deref(),
        Some(v[1].id.as_str())
    );
    assert_eq!(
        second_draft.verdicts[0].review_step.as_deref(),
        Some(second_review.id.as_str())
    );
    assert_eq!(
        first_review.review_of.as_deref(),
        Some(first_draft.id.as_str())
    );
    assert_eq!(
        second_review.review_of.as_deref(),
        Some(second_draft.id.as_str())
    );
    assert_eq!(first_review.seat.as_deref(), Some(CHECKER));
    assert_eq!(first_review.department.as_deref(), Some(OTHER_TEAM));
    assert!(!first_review.models.is_empty() && !second_review.models.is_empty());

    // The review step's one read is the held delivery (review_inputs).
    let d = deliveries_from(&p.db, &out.run_id, PRODUCER);
    for (r, producer) in [(first_review, first_draft), (second_review, second_draft)] {
        let read: Vec<_> = r.inputs.iter().filter(|i| i.kind == "handoff").collect();
        assert_eq!(read.len(), 1, "{:#?}", r.inputs);
        assert_eq!(read[0].from.as_deref(), Some(producer.id.as_str()));
        let id = read[0].delivery.clone().expect("the delivery it read");
        assert!(d.iter().any(|x| x.id == id), "{id} in {d:#?}");
    }
    // The second draft reads the first verdict's return note.
    let note = second_draft
        .inputs
        .iter()
        .find(|i| i.kind == "review_note")
        .expect("the return note input");
    assert_eq!(
        note.verdict.as_deref(),
        Some(first_draft.verdicts[0].id.as_str())
    );
    assert_eq!(note.from.as_deref(), Some(first_review.id.as_str()));

    equals_journal(&p.db, &l, &[out.run_id.as_str()], false);
    let usd: i64 = l.nodes.iter().map(|n| n.cost_micro_usd).sum();
    let ledger: i64 = ledger_sum(&p.db, &[out.run_id.as_str()]);
    assert!(usd > 0);
    assert!(usd <= ledger, "{usd} of {ledger}");
}

/// A person's review holds the version: the lineage of the held version
/// (and of the open Review item) shows it `awaiting_review`, the producer
/// `waiting_review`, no verdict yet and no document text anywhere, and the
/// hand-off delivery as held. The held text appears in no part of the
/// lineage or its exports.
#[tokio::test]
async fn a_held_version_is_shown_awaiting_review_with_no_text() {
    let p = project();
    let plan = document_flow(
        texts(&[FIRST_DRAFT]),
        texts(&[TAKEN]),
        person_review(PRODUCER, 2, None),
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    let v = versions(&p.db).remove(0);
    let item = journal(&p.db)
        .items
        .into_iter()
        .find(|i| i.kind == am_domain::InboxKind::Review)
        .expect("the open Review item");

    for id in [v.id.clone(), item.id.clone()] {
        let l = lineage(&p.db, &id);

        assert_eq!(l.nodes.len(), 1, "{:#?}", shape_of(&l));
        let n = &l.nodes[0];
        assert_eq!(n.status, "waiting_review");
        assert_eq!(n.version.as_ref().unwrap().review, "awaiting_review");
        assert_eq!(n.version.as_ref().unwrap().id, v.id);
        assert!(n.verdicts.is_empty(), "{:#?}", n.verdicts);
        let text = format!("{l:?}{}", l.to_json());
        assert!(!text.contains("canary-draft-one"), "no held text: {text}");
    }
}
