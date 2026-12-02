//! Epic 3 story 15, hand-offs into another workflow (AD-8, AD-9, AD-19,
//! AD-41; plan matrix rows 3 and 18, D8, D14; owner Q4 (a): the receiving
//! run's spend is proven by scope now, caps are enforced in 4.2).
//!
//! The sender's step hands its output to the workflow `wf-recv` of team
//! side: the engine sends `DeliverHandOff` right after the sending commit,
//! which creates one queued run of `wf-recv` (origin `handoff`, its parent
//! run and the delivery's id). That run starts through 3.8's queued start
//! on the receiving workflow's own plan, and its first step reads the
//! payload. The receiving plan's equality to its workflow's plan (E11) is
//! am-app's (the plan is built from config there).
//!
//! FakeLlm only. Written before the hand-off exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

#[path = "support/handoff.rs"]
mod handoff;

use std::sync::Arc;

use am_domain::Taint;
use am_engine::run::RunPlan;
use am_store::{HandOffPayload, Reader};
use am_testkit::{FakeLlm, ScriptedTurn};
use handoff::*;
use resume_rig::{USAGE, eur_money, priced};
use support::*;

/// E9 (matrix row 3): one queued run of `wf-recv` with origin `handoff`,
/// the sending run as its parent and the delivery as its `handoff_id`; the
/// delivery is `delivered`; the sending run's own origin is `manual`. The
/// queued start on the receiving plan runs it, and its first step journals
/// one `handoff` input with the delivery's label, from a clean producer a
/// trusted part carrying the sender's output. A second queued start finds
/// nothing.
#[tokio::test]
async fn a_workflow_hand_off_starts_one_run_of_the_receiving_workflow_with_origin_parent_and_handoff_id()
 {
    let p = project();
    let sent = drive(
        &p.store,
        &sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output),
    )
    .await;
    assert_eq!(sent.status, "succeeded", "{sent:?}");

    let d = delivery_from(&p.db, &sent.run_id, SENDER);
    assert_eq!(d.status, "delivered");
    assert_eq!(d.to_workflow, RECV_WF);
    assert_eq!(d.to_step, None);
    assert_eq!(d.to_teams, vec![OTHER_TEAM.to_string()]);
    assert_eq!(d.label, label(SENDER, 1));
    assert_eq!(d.taint, Taint::Clean);
    let queued = receiver_runs(&p.db);
    assert_eq!(queued.len(), 1, "{queued:#?}");
    assert_eq!(queued[0].status, "queued");
    let reader = Reader::open(&p.db).unwrap();
    let origin = reader.run_origin(&queued[0].id).unwrap().unwrap();
    assert_eq!(origin.origin, "handoff");
    assert_eq!(origin.parent_run.as_deref(), Some(sent.run_id.as_str()));
    assert_eq!(origin.handoff_id.as_deref(), Some(d.id.as_str()));
    let own = reader.run_origin(&sent.run_id).unwrap().unwrap();
    assert_eq!(own.origin, "manual");
    assert_eq!((own.parent_run, own.handoff_id), (None, None));
    assert!(reader.pending_hand_offs().unwrap().is_empty());
    drop(reader);

    let take = texts(&[TAKEN]);
    let started = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("the queued hand-off run starts");

    assert_eq!(started.run_id, queued[0].id);
    assert_eq!(started.status, "succeeded", "{started:?}");
    let j = journal(&p.db);
    let t = attempt_in(&p.db, &started.run_id, TAKER);
    let input = the_handoff_input(&j, &t.id);
    assert_eq!(input.label, d.label);
    assert_eq!(input.taint, Taint::Clean);
    assert_eq!(t.taint, Taint::Clean);
    assert_eq!(
        trusted(&user_parts(&take.requests()[0]), &d.label).text(),
        SENT
    );
    let again = start_receiver(&p.store, &receiving(vec![step(TAKER, never())])).await;
    assert!(again.is_none(), "one run per delivery: {again:?}");
    assert_eq!(receiver_runs(&p.db).len(), 1);
    assert!(deliver(&p.db).is_empty(), "nothing left to deliver");
}

/// A priced model answering `text` with [`USAGE`].
fn paid(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(text).usage(USAGE.0, USAGE.1),
    ]))
}

/// E10 (matrix row 18, the ticket, C3, Q4 (a)): every ledger row of the
/// receiving run is reserved on a step run of that run, under its own
/// workflow and team; the sending run's ledger is the same before and
/// after the receiving run ran.
#[tokio::test]
async fn the_receiving_runs_spend_lands_on_its_own_run_and_workflow_and_none_on_the_sender() {
    let p = project();
    let sender = RunPlan {
        money: eur_money(),
        ..sending_to_workflow(
            priced(step(SENDER, paid(SENT))),
            None,
            HandOffPayload::Output,
        )
    };
    let sent = drive(&p.store, &sender).await;
    assert_eq!(sent.status, "succeeded", "{sent:?}");
    let reader = Reader::open(&p.db).unwrap();
    let sender_ledger = reader.ledger_for_run(&sent.run_id).unwrap();
    drop(reader);
    assert!(!sender_ledger.is_empty());

    let receiver = RunPlan {
        money: eur_money(),
        ..receiving(vec![
            priced(step(TAKER, paid(TAKEN))),
            priced(step("check", paid("checked"))),
        ])
    };
    let got = start_receiver(&p.store, &receiver)
        .await
        .expect("it starts");
    assert_eq!(got.status, "succeeded", "{got:?}");

    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(
        reader.ledger_for_run(&sent.run_id).unwrap(),
        sender_ledger,
        "the sender's ledger is unchanged"
    );
    let own: Vec<String> = reader
        .steps(&got.run_id)
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    let spent = reader.ledger_for_run(&got.run_id).unwrap();
    assert_eq!(spent.len(), 2, "{spent:#?}");
    for row in &spent {
        assert!(own.contains(&row.step_run_id), "{row:#?}");
        assert_eq!(row.workflow, RECV_WF, "{row:#?}");
        assert_eq!(row.team.as_deref(), Some(OTHER_TEAM), "{row:#?}");
        assert!(row.settled_micro_usd.unwrap_or(0) > 0, "{row:#?}");
    }
    let sender_steps: Vec<String> = reader
        .steps(&sent.run_id)
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert!(
        spent.iter().all(|r| !sender_steps.contains(&r.step_run_id)),
        "none on the sender"
    );
}
