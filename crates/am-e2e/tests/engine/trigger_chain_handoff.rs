//! Epic 4 story 15 (ticket description: "Hand-off-started runs carry the
//! same chain context"; AD-41, AD-44; plan matrix rows "hand-off joins the
//! chain", Q6): a run a workflow hand-off starts joins its sending run's
//! chain one level deeper; inside a chain a trigger started, a hand-off
//! past that chain's `max_chain_depth` is refused like a trigger's hop.
//!
//! On story 3.15's hand-off rig (generic ids). FakeLlm only. Written
//! before the chain context exists (tester, 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

#[path = "support/trigger.rs"]
mod trigger;

#[path = "support/handoff.rs"]
mod handoff;

use am_store::HandOffPayload;
use am_testkit::FakeClock;
use handoff::*;
use schedule::{FakeDriver, MONDAY, names, schedule_loop, shared, tick};
use support::*;
use trigger::*;

/// A workflow hand-off's run: depth 2 of the sender's chain, its
/// workflows in order, the sender as its parent.
#[tokio::test]
async fn a_run_a_hand_off_starts_joins_the_senders_chain_one_level_deeper() {
    let p = project();
    let sent = drive(
        &p.store,
        &sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output),
    )
    .await;
    deliver(&p.db);
    let received = receiver_runs(&p.db);
    assert_eq!(received.len(), 1, "{received:#?}");

    let root = chain_of(&p.db, &sent.run_id);
    let child = chain_of(&p.db, &received[0].id);
    assert_eq!((root.depth, child.depth), (1, 2));
    assert_eq!(root.chain_id, child.chain_id);
    assert_eq!(
        child.workflows,
        vec![SEND_WF.to_string(), RECV_WF.to_string()]
    );
    assert_eq!(child.parent_run.as_deref(), Some(sent.run_id.as_str()));
}

/// Q6: in a chain a trigger started with `max_chain_depth` 2, the
/// triggered run (depth 2) hands off into another workflow (depth 3):
/// refused, no run, one Failure item.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hand_off_past_the_trigger_chains_depth_is_refused() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let sender = sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output);
    let driver = FakeDriver::new(&s.db)
        .with(sender)
        .with(receiving(vec![step(TAKER, texts(&[TAKEN]))]));
    let config = triggers(vec![event(SEND_WF, &completed("wf-start"))], 2);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    run_manual(&s.store, &plan_of("wf-start", "Start.")).await;
    for _ in 0..4 {
        tick(&mut l).await;
    }
    driver.settle();

    let sent = schedule::runs_of(&s.db, SEND_WF);
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(chain_of(&s.db, &sent[0].id).depth, 2);
    assert!(
        receiver_runs(&s.db).is_empty(),
        "depth 3 past the chain's 2 starts nothing"
    );
    let failures: Vec<_> = journal(&s.db)
        .items
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
}

/// Owner requirement (2026-12-13): A → B → A at run time, validation
/// bypassed, the hop back by a hand-off. A (`wf-recv`, started by a
/// person) completes; its event starts B (`wf`, depth 2); B hands off into
/// A: refused, because A is in the chain. The triggered run has no
/// hand-off parent, so only the chain row catches it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_to_b_by_event_then_back_to_a_by_hand_off_is_refused() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let sender = sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output);
    let driver = FakeDriver::new(&s.db)
        .with(sender)
        .with(receiving(vec![step(TAKER, texts(&[TAKEN]))]));
    let config = triggers(vec![event(SEND_WF, &completed(RECV_WF))], 5);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    let a = run_manual(&s.store, &plan_of(RECV_WF, "A, by a person.")).await;
    for _ in 0..5 {
        tick(&mut l).await;
    }
    driver.settle();

    assert_eq!(
        schedule::runs_of(&s.db, RECV_WF).len(),
        1,
        "A never starts again"
    );
    let b = schedule::runs_of(&s.db, SEND_WF);
    assert_eq!(b.len(), 1, "{b:#?}");
    let chain = chain_of(&s.db, &b[0].id);
    assert_eq!(chain.depth, 2);
    assert_eq!(chain.chain_id, chain_of(&s.db, &a).chain_id);
    assert_eq!(journal(&s.db).entries("handoff.refused").len(), 1);
    let failures: Vec<_> = journal(&s.db)
        .items
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
}

/// Owner requirement (2026-12-13): A → B → A, the first hop a hand-off
/// and the hop back an event trigger. A (`wf`) hands off into B
/// (`wf-recv`, depth 2); B's completion would start A again: refused,
/// one Failure item and one `trigger.refused` naming the chain. The
/// chain's rows cannot be deleted or rewritten to start it over at depth 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_to_b_by_hand_off_then_back_to_a_by_event_is_refused_and_the_chain_cannot_be_reset() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let sender = sending_to_workflow(step(SENDER, texts(&[SENT])), None, HandOffPayload::Output);
    let driver = FakeDriver::new(&s.db)
        .with(sender.clone())
        .with(receiving(vec![step(TAKER, texts(&[TAKEN]))]));
    let config = triggers(vec![event(SEND_WF, &completed(RECV_WF))], 5);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    let a = drive(&s.store, &sender).await;
    for _ in 0..5 {
        tick(&mut l).await;
    }
    driver.settle();

    assert_eq!(
        schedule::runs_of(&s.db, SEND_WF).len(),
        1,
        "A never starts again"
    );
    let b = receiver_runs(&s.db);
    assert_eq!(b.len(), 1, "{b:#?}");
    assert_eq!(b[0].status, "succeeded", "{b:#?}");
    let chain = chain_of(&s.db, &b[0].id);
    assert_eq!(
        chain.workflows,
        vec![SEND_WF.to_string(), RECV_WF.to_string()]
    );
    assert_eq!(chain.chain_id, chain_of(&s.db, &a.run_id).chain_id);
    let refused = journal(&s.db).entries("trigger.refused");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(names(&refused[0], &chain.chain_id), "{}", refused[0]);

    // A writable connection: only the schema's own triggers refuse.
    let conn = rusqlite::Connection::open(&s.db).unwrap();
    let refused_by = |sql: &str, words: &str| {
        let e = conn.execute(sql, []).expect_err(sql).to_string();
        assert!(e.contains(words), "{sql}: {e}");
    };
    refused_by("DELETE FROM trigger_chains", "never deleted");
    refused_by(
        "UPDATE trigger_chains SET depth = 1, parent_run = NULL",
        "never changes",
    );
    refused_by(
        "UPDATE trigger_chains SET chain_id = 'fresh'",
        "never changes",
    );
    refused_by(
        "UPDATE trigger_chains SET workflows = '[]'",
        "never changes",
    );
    // Taint may rise; once risen it never clears.
    conn.execute("UPDATE trigger_chains SET taint = 1", [])
        .unwrap();
    refused_by("UPDATE trigger_chains SET taint = 0", "never clears");
    assert_eq!(chain_of(&s.db, &b[0].id).depth, 2);
}
