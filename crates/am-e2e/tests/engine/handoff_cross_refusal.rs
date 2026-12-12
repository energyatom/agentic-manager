//! Epic 3 story 15, refused hand-offs (AD-8, AD-24, AD-41; plan matrix
//! rows 5 and 6, D10).
//!
//! - E7: a plan whose hand-off a receiving team does not accept (built
//!   with validation bypassed) is refused by `run_plan` before
//!   `CreateRun`: `RunError::HandOffRefused`, zero runs and step runs,
//!   exactly one `handoff.refused` audit entry, no model called.
//! - E8: at engine level the queued start's accepts re-check is am-app's
//!   (`plan_of` builds the receiving plan from config, D10); what the
//!   engine owns is the refusal it sends, `RefuseDelivery` as
//!   `System(engine)`: the queued receiving run `cancelled`, the delivery
//!   `refused`, one Failure item, one `handoff.refused` entry, zero step
//!   runs, and nothing left to start. The config edit itself (removing the
//!   `accepts:` entry between delivery and start) is the app tester's
//!   (`am-app/tests/handoff_cli.rs`).
//!
//! FakeLlm only. Written before the hand-off exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

use am_domain::InboxKind;
use am_engine::run::{HandOffPlan, RunError, run_plan};
use am_store::{HandOffPayload, Reader, WriteCommand, new_id};
use handoff::*;
use support::*;
use tokio_util::sync::CancellationToken;

/// E7 (matrix row 5, the ticket): both forms (into a step, into a
/// workflow) refused before any run row: the error names the step and the
/// team; nothing but one audit entry is written; no model is called.
#[tokio::test]
async fn a_forced_run_with_an_unaccepted_hand_off_starts_nothing_and_writes_one_audit_entry() {
    for form in ["step", "workflow"] {
        let p = project();
        let send = texts(&[SENT]);
        let take = texts(&[TAKEN]);
        let declared = match form {
            "step" => into_step(SENDER, TAKER, &[OTHER_TEAM], HandOffPayload::Output),
            _ => into_workflow(SENDER, HandOffPayload::Output),
        };
        let forced = HandOffPlan {
            unaccepted: vec![OTHER_TEAM.into()],
            ..declared
        };
        let steps = match form {
            "step" => vec![
                step(SENDER, send.clone()),
                received(step(TAKER, take.clone())),
            ],
            _ => vec![step(SENDER, send.clone())],
        };
        let forced_plan = handing(plan(steps), vec![forced]);

        let refused = run_plan(
            &p.store,
            owner(),
            "manual",
            &forced_plan,
            CancellationToken::new(),
        )
        .await;

        match refused {
            Err(RunError::HandOffRefused { step, teams }) => {
                assert_eq!(step, SENDER, "{form}");
                assert_eq!(teams, vec![OTHER_TEAM.to_string()], "{form}");
            }
            other => panic!("{form}: refused before CreateRun: {other:?}"),
        }
        let j = journal(&p.db);
        assert!(j.runs.is_empty(), "{form}: zero runs: {:#?}", j.runs);
        assert!(j.steps.is_empty(), "{form}: zero step runs");
        let entries = j.entries("handoff.refused");
        assert_eq!(entries.len(), 1, "{form}: {:#?}", j.audit);
        assert_eq!(j.audit.len(), 1, "{form}: nothing else: {:#?}", j.audit);
        let entry = entries[0].to_string();
        assert!(entry.contains(SENDER), "{form}: {entry}");
        assert!(entry.contains(OTHER_TEAM), "{form}: {entry}");
        assert!(!entry.contains(SENT), "{form}: ids only");
        assert_eq!(send.calls(), 0, "{form}");
        assert_eq!(take.calls(), 0, "{form}");
        assert!(
            Reader::open(&p.db)
                .unwrap()
                .pending_hand_offs()
                .unwrap()
                .is_empty()
        );
    }
}

/// E8 (matrix row 6, D10): the engine's refusal of a queued hand-off run
/// (sent when the queued start's accepts re-check fails): the run
/// `cancelled`, the delivery `refused`, one Failure item on the receiving
/// run, one `handoff.refused` audit entry as the engine, zero step runs;
/// the receiving workflow then has nothing to start.
#[tokio::test]
async fn a_queued_hand_off_run_whose_accepts_entry_was_removed_is_refused_with_a_failure_item() {
    let p = project();
    let outcome = drive(
        &p.store,
        &sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    let queued = receiver_runs(&p.db);
    assert_eq!(queued.len(), 1, "{queued:#?}");
    assert_eq!(queued[0].status, "queued");
    let before = journal(&p.db).entries("handoff.refused").len();

    let item = new_id();
    p.store
        .writer()
        .exec(
            engine(),
            WriteCommand::RefuseDelivery {
                delivery_id: d.id.clone(),
                item_id: item.clone(),
            },
        )
        .unwrap();

    let reader = Reader::open(&p.db).unwrap();
    let recv = reader.run(&queued[0].id).unwrap().unwrap();
    assert_eq!(recv.status, "cancelled");
    assert_eq!(reader.delivery(&d.id).unwrap().unwrap().status, "refused");
    assert!(reader.steps(&recv.id).unwrap().is_empty(), "zero step runs");
    let items = reader.inbox_items(&recv.id).unwrap();
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].id, item);
    assert_eq!(items[0].kind, InboxKind::Failure);
    assert!(items[0].body.words().contains(TEAM), "{:?}", items[0]);
    assert!(items[0].body.words().contains(SEND_WF), "{:?}", items[0]);
    let j = journal(&p.db);
    let refused = j.entries("handoff.refused");
    assert_eq!(refused.len(), before + 1, "{:#?}", j.audit);
    assert!(
        refused
            .last()
            .unwrap()
            .to_string()
            .contains("\"component\":\"engine\""),
        "{}",
        refused.last().unwrap()
    );
    let take = texts(&[TAKEN]);
    let started = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())])).await;
    assert!(started.is_none(), "nothing left to start: {started:?}");
    assert_eq!(take.calls(), 0);
    assert!(deliver(&p.db).is_empty(), "nothing re-delivered");
}
