//! Epic 3 story 15, review round 1 (manager triage, 2026-12-02), at the
//! engine:
//!
//! - Item 2: one runtime accepts check, in `run_on` and `start_queued`
//!   under the start lock, covers the run's own declared hand-offs and the
//!   delivery that made it: a queued run that fails it is `cancelled` with
//!   one Failure item and one `handoff.refused` audit entry, and no step
//!   starts or calls a model; both for a run 3.8 queued and for one a
//!   hand-off queued. The receiving plan says what it accepts
//!   (`RunPlan.receiving`: its team and its `accepts:` entries).
//! - Item 3: a payload refusal fails a step in words, never the store: a
//!   rows hand-off whose attempt wrote no row commits the sender's success,
//!   and the receiving step fails before it starts. (A delivered row that
//!   cannot be read is words, not an error: `row_inputs`' own unit test,
//!   since the read site is `pub(crate)`, check-deps.)
//!
//! FakeLlm only. Written before the fixes (manager, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

use am_domain::InboxKind;
use am_engine::run::Receiving;
use am_store::{HandOffPayload, Reader, WriteCommand};
use handoff::*;
use support::*;

/// Item 2: the delivery's sending workflow is not in the receiving plan's
/// `accepts:`: the queued run is cancelled with a Failure item and one
/// `handoff.refused`; nothing starts.
#[tokio::test]
async fn a_queued_hand_off_run_its_receiving_plan_does_not_accept_is_cancelled_with_a_failure_item()
{
    let p = project();
    let send = step(SENDER, texts(&[SENT]));
    let sending = sending_to_workflow(send, None, HandOffPayload::Output);
    let out = drive(&p.store, &sending).await;
    assert_eq!(out.status, "succeeded", "{out:?}");
    let child = receiver_runs(&p.db);
    assert_eq!(child.len(), 1);
    assert_eq!(child[0].status, "queued");

    let take = texts(&[TAKEN]);
    let mut plan = receiving(vec![step(TAKER, take.clone())]);
    plan.receiving = Receiving {
        team: OTHER_TEAM.into(),
        accepts: vec![],
    };
    let started = start_receiver(&p.store, &plan).await.expect("an outcome");

    assert_eq!(started.status, "cancelled", "{started:?}");
    let reader = Reader::open(&p.db).unwrap();
    let run = reader.run(&child[0].id).unwrap().unwrap();
    assert_eq!(run.status, "cancelled");
    assert!(reader.steps(&run.id).unwrap().is_empty(), "no step run");
    assert_eq!(take.calls(), 0, "no model called");
    let items: Vec<_> = reader
        .inbox_items(&run.id)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(items.len(), 1, "{items:#?}");
    let d = delivery_from(&p.db, &sender_run(&p.db).id, SENDER);
    assert_eq!(d.status, "refused");
    assert_eq!(journal(&p.db).entries("handoff.refused").len(), 1);
}

/// Item 2: the same receiving plan accepting the sender starts the run.
#[tokio::test]
async fn a_queued_hand_off_run_its_receiving_plan_accepts_starts() {
    let p = project();
    let sending = sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output);
    drive(&p.store, &sending).await;
    let take = texts(&[TAKEN]);
    let plan = receiving(vec![step(TAKER, take.clone())]);
    let started = start_receiver(&p.store, &plan).await.expect("an outcome");
    assert_eq!(started.status, "succeeded", "{started:?}");
    assert_eq!(take.calls(), 1);
}

/// Item 2: a run 3.8 queued whose own declared hand-off the receiving team
/// no longer accepts when it starts is cancelled: its steps stay queued,
/// one Failure item on the declaring step, one `handoff.refused`.
#[tokio::test]
async fn a_queued_manual_run_whose_hand_off_is_no_longer_accepted_is_cancelled_with_a_failure_item()
{
    let p = project();
    let queued = am_store::new_id();
    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::QueueRun {
                run_id: queued.clone(),
                workflow: SEND_WF.into(),
                origin: "manual".into(),
            },
        )
        .unwrap();
    let send = texts(&[SENT]);
    let mut plan = sending_to_workflow(step(SENDER, send.clone()), None, HandOffPayload::Output);
    plan.hand_offs[0].unaccepted = vec![OTHER_TEAM.into()];

    let started =
        am_engine::run::start_queued(&p.store, &plan, tokio_util::sync::CancellationToken::new())
            .await
            .expect("journaled")
            .expect("an outcome");

    assert_eq!(started.status, "cancelled", "{started:?}");
    assert_eq!(send.calls(), 0);
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.run(&queued).unwrap().unwrap().status, "cancelled");
    let steps = reader.steps(&queued).unwrap();
    assert!(steps.iter().all(|s| s.started_at.is_none()), "{steps:#?}");
    let items = reader.inbox_items(&queued).unwrap();
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].kind, InboxKind::Failure);
    let declaring = steps.iter().find(|s| s.step_key == SENDER).unwrap();
    assert_eq!(items[0].step_run_id.as_deref(), Some(&declaring.id[..]));
    assert_eq!(journal(&p.db).entries("handoff.refused").len(), 1);
}

/// Item 3: a rows hand-off whose attempt wrote no row: the run is an
/// outcome (no store error), the sender succeeded, the delivery is refused
/// with a Failure item, and the receiving step never starts.
#[tokio::test]
async fn a_rows_hand_off_with_no_rows_fails_in_words_not_in_the_store() {
    let p = project();
    let send = writing(step(SENDER, texts(&[SENT])));
    let take = texts(&[TAKEN]);
    let plan = handing(
        plan(vec![send, received(step(TAKER, take.clone()))]),
        vec![into_step(SENDER, TAKER, &[OTHER_TEAM], rows_payload())],
    );
    let out = am_engine::run::run_plan(
        &p.store,
        owner(),
        "manual",
        &plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("an outcome, not a store error");
    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(SENDER, 1).status, "succeeded");
    let d = delivery_from(&p.db, &out.run_id, SENDER);
    assert_eq!(d.status, "refused");
    assert!(j.attempts(TAKER).iter().all(|t| t.started_at.is_none()));
    assert_eq!(take.calls(), 0);
}
