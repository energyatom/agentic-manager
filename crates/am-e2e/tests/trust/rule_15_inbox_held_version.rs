//! RULE-15 trust test for epic 4 story 29 (DR-315's interim part; AD-42
//! *Approving a held version in the UI*, AD-29 *UI reads*, AD-14, AD-28):
//! until epic 6 story 7 the UI never reads a held document version, so the
//! UI-class resolve route `POST /api/v1/inbox/{id}/resolve` refuses to
//! approve a Review item that holds one (a person's review of a
//! `document:` hand-off, or one an AI review escalated to the person),
//! with words that include "approve in the terminal for now", and changes
//! nothing: no decision, no verdict, no audit entry, the version still
//! `awaiting_review` and not current, the run as it was. A return and a
//! reject on such an item are answered as before (the route has never
//! resolved a hand-off's Review item: `not-waiting`; an owner question on
//! the PR), and an approve of a Review item with no held version (a step
//! gate after a document step) still goes through. `agentic
//! gate` still approves a held version (crates/am-app/tests/review_cli.rs
//! and review_escalation_cli.rs keep that path).
//!
//! Generic ids only (AD-23). FakeLlm only; no network beyond 127.0.0.1.
//! Written before the refusal exists (2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/handoff.rs"]
mod handoff;

#[path = "../engine/support/review.rs"]
mod review;

use std::path::PathBuf;
use std::sync::Arc;

use am_api::ResolutionDto;
use am_domain::{InboxKind, LlmProvider};
use am_engine::run::{ReviewPlan, RunOutcome, RunPlan};
use am_store::{DeliveryRow, InboxItemRow, Reader};
use handoff::{document_payload, drive, into_step, received, versions};
use inbox::{resolve, with_project_writer};
use review::{
    GATE, PRODUCER, ai_review, approve as ai_approve, drafts, gated_flow, person_review, returned,
    says_in_turn, with_review,
};
use server::{Rig, envelope};
use support::{
    DOCUMENT, Journal, OTHER_TEAM as SIDE, documenting, gate, journal, never, plan, step, texts,
};

/// The receiving step of the producer's document version.
const RECEIVER: &str = "take";
const NOTE: &str = "Name the source of each figure.";
const IN_THE_TERMINAL: &str = "approve in the terminal for now";

/// [`PRODUCER`] versions [`DOCUMENT`] and hands the version into
/// [`RECEIVER`] (team `side`) under `review`.
fn document_flow(
    producer: Arc<dyn LlmProvider>,
    receiver: Arc<dyn LlmProvider>,
    review: ReviewPlan,
) -> RunPlan {
    with_review(
        plan(vec![
            documenting(step(PRODUCER, producer), DOCUMENT),
            received(step(RECEIVER, receiver)),
        ]),
        into_step(PRODUCER, RECEIVER, &[SIDE], document_payload()),
        review,
    )
}

/// A person's review of the producer's held version.
fn person_held() -> RunPlan {
    document_flow(
        drafts(),
        texts(&["taken"]),
        person_review(PRODUCER, 2, None),
    )
}

/// An AI review that returns past `max_returns: 1`, so it escalates to a
/// person on the second draft's held version (story 4.26).
fn escalated_held() -> RunPlan {
    document_flow(
        drafts(),
        texts(&["taken"]),
        ai_review(
            PRODUCER,
            says_in_turn(&[returned("first"), returned("second"), ai_approve()]),
            1,
            None,
        ),
    )
}

fn db(rig: &Rig) -> PathBuf {
    rig.runtime.as_ref().unwrap().state_db()
}

/// The run waiting at the held item, and that item.
async fn waiting_at(rig: &Rig, plan: &RunPlan) -> (RunOutcome, InboxItemRow) {
    let outcome = drive(rig.store.as_ref().unwrap(), plan).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let id = outcome.item.clone().expect("a Review item");
    let item = journal(&db(rig))
        .items
        .into_iter()
        .find(|i| i.id == id)
        .unwrap();
    assert_eq!(item.kind, InboxKind::Review);
    assert_eq!(item.status, "open");
    (outcome, item)
}

/// Everything a refused approve must leave as it was.
#[derive(Debug, PartialEq)]
struct Kept {
    runs: Vec<String>,
    steps: Vec<String>,
    items: Vec<String>,
    audit: usize,
    resolved: usize,
    verdicts: usize,
    versions: Vec<(i64, String)>,
    current: Option<i64>,
    deliveries: Vec<Option<String>>,
}

fn kept(rig: &Rig, run: &str) -> Kept {
    let j: Journal = journal(&db(rig));
    let reader = Reader::open(&db(rig)).unwrap();
    Kept {
        runs: j.runs.iter().map(|r| format!("{r:?}")).collect(),
        steps: j.steps.iter().map(|s| format!("{s:?}")).collect(),
        items: j.items.iter().map(|i| format!("{i:?}")).collect(),
        audit: j.audit.len(),
        resolved: j.entries("inbox.resolved").len(),
        verdicts: reader.verdicts_of_run(run).unwrap().len(),
        versions: versions(&db(rig))
            .into_iter()
            .map(|v| (v.version, v.review))
            .collect(),
        current: reader.latest_document_version(DOCUMENT).unwrap(),
        deliveries: reader
            .deliveries_of_run(run)
            .unwrap()
            .into_iter()
            .map(|d: DeliveryRow| d.review)
            .collect(),
    }
}

fn approve_body(item: &InboxItemRow) -> String {
    // A tainted item's typed id is sent too, so the refusal seen is the
    // held version's and not `confirm-required`.
    serde_json::json!({"decision": "approve", "confirmItemId": item.id}).to_string()
}

fn the_held_refusal(rig: &Rig, run: &str, item: &InboxItemRow, before: &Kept, r: &server::Resp) {
    let e = envelope(r, 422, "decision-not-allowed");
    assert!(
        e.message.contains(IN_THE_TERMINAL),
        "the words name the terminal: {}",
        e.message
    );
    let after = kept(rig, run);
    assert_eq!(&after, before, "a refused approve changes nothing");
    assert_eq!(
        after.versions.last().map(|v| v.1.as_str()),
        Some("awaiting_review")
    );
    let now = journal(&db(rig))
        .items
        .into_iter()
        .find(|i| i.id == item.id)
        .unwrap();
    assert_eq!(now.status, "open");
    assert_eq!(now.decision, None);
}

/// Verify (1), (5): a person's held version is not approved from the UI;
/// nothing is written or audited, and the version stays held.
#[tokio::test]
async fn approving_a_persons_held_version_from_the_ui_is_refused_and_changes_nothing() {
    let rig = with_project_writer().await;
    let (run, item) = waiting_at(&rig, &person_held()).await;
    let before = kept(&rig, &run.run_id);
    assert_eq!(before.versions, vec![(1, "awaiting_review".to_string())]);
    assert_eq!(before.current, None);
    let s = rig.sign_in().await;

    for body in [r#"{"decision":"approve"}"#.to_string(), approve_body(&item)] {
        let r = resolve(&rig, &s, &item.id, &body).await;
        the_held_refusal(&rig, &run.run_id, &item, &before, &r);
    }
}

/// Verify (1), (5): an item an AI review escalated to the person holds a
/// version too, and is refused the same way, its typed id sent or not.
#[tokio::test]
async fn approving_an_escalated_held_version_from_the_ui_is_refused_and_changes_nothing() {
    let rig = with_project_writer().await;
    let (run, item) = waiting_at(&rig, &escalated_held()).await;
    assert!(item.taint.is_tainted(), "an escalated item is tainted");
    let before = kept(&rig, &run.run_id);
    assert_eq!(
        before.versions.last().map(|v| v.1.as_str()),
        Some("awaiting_review")
    );
    let s = rig.sign_in().await;

    let r = resolve(&rig, &s, &item.id, &approve_body(&item)).await;
    the_held_refusal(&rig, &run.run_id, &item, &before, &r);
}

/// Verify (2), as before: the route has never resolved a hand-off's
/// Review item (its producer is `waiting_review`, not `waiting_human`), so
/// a return or a reject of a held item is refused `not-waiting` as it was
/// before this story, and changes nothing; only the approve's refusal is
/// new. Whether the UI should return or reject a hand-off's Review item
/// is an owner question on the story's PR; `agentic gate` does both.
#[tokio::test]
async fn a_return_or_reject_of_a_held_version_from_the_ui_is_answered_as_before() {
    let rig = with_project_writer().await;
    let (run, item) = waiting_at(&rig, &person_held()).await;
    let before = kept(&rig, &run.run_id);
    let s = rig.sign_in().await;

    for body in [
        serde_json::json!({"decision": "return", "note": NOTE}).to_string(),
        r#"{"decision":"reject"}"#.to_string(),
    ] {
        let r = resolve(&rig, &s, &item.id, &body).await;
        let e = envelope(&r, 409, "not-waiting");
        assert!(!e.message.contains(IN_THE_TERMINAL), "{}", e.message);
        assert_eq!(kept(&rig, &run.run_id), before, "{body}");
    }
}

/// Verify (2), (3), as before: an approve of an output hand-off's Review
/// item (no held version) is answered as before (`not-waiting`), never
/// with the held version's words.
#[tokio::test]
async fn approving_an_output_hand_off_review_from_the_ui_is_answered_as_before() {
    let rig = with_project_writer().await;
    let (run, item) = waiting_at(
        &rig,
        &gated_flow(drafts(), person_review(PRODUCER, 2, None)),
    )
    .await;
    assert!(versions(&db(&rig)).is_empty(), "no document version");
    let before = kept(&rig, &run.run_id);
    let s = rig.sign_in().await;

    let r = resolve(&rig, &s, &item.id, &approve_body(&item)).await;

    let e = envelope(&r, 409, "not-waiting");
    assert!(!e.message.contains(IN_THE_TERMINAL), "{}", e.message);
    assert_eq!(kept(&rig, &run.run_id), before);
}

/// Verify (3): an approve of a Review item that holds no version still goes
/// through: a step gate after a document step, whose version is
/// `unreviewed` (current), is approved from the UI, and the version stays
/// as it was.
#[tokio::test]
async fn approving_a_review_with_no_held_version_from_the_ui_still_goes_through() {
    let rig = with_project_writer().await;
    let flow = plan(vec![
        documenting(step(PRODUCER, drafts()), DOCUMENT),
        gate(GATE, never()),
        step("after", texts(&["done"])),
    ]);
    let (run, item) = waiting_at(&rig, &flow).await;
    assert_eq!(
        versions(&db(&rig))
            .into_iter()
            .map(|v| v.review)
            .collect::<Vec<_>>(),
        ["unreviewed"]
    );
    let s = rig.sign_in().await;

    let r = resolve(&rig, &s, &item.id, &approve_body(&item)).await;

    assert_eq!(r.status, 200, "{}", r.text());
    let done: ResolutionDto = serde_json::from_str(&r.body).unwrap();
    assert!(done.applied, "{}", r.body);
    assert_eq!(done.item.decision.as_deref(), Some("approve"));
    assert_eq!(done.run.id, run.run_id);
    assert_eq!(
        Reader::open(&db(&rig))
            .unwrap()
            .latest_document_version(DOCUMENT)
            .unwrap(),
        Some(1)
    );
}
