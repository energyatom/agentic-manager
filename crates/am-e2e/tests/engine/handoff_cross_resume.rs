//! Epic 3 story 15, crash between the sending commit and the receiving
//! start (AD-8, AD-41; plan matrix row 13, D8: exactly once by one
//! delivery per sending attempt and a UNIQUE `handoff_id`).
//!
//! Kills are in process, as 3.9's rig does them: the test-only commit
//! probe panics right after a journal commit, so nothing after it runs.
//! The sending run is resumed with `am_engine::resume::resume_run`, and
//! pending into-workflow deliveries are delivered with
//! `am_engine::handoff::deliver_pending`, called twice (the second call
//! changes nothing).
//!
//! FakeLlm only. Written before the hand-off exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

use std::sync::Arc;

use am_engine::run::RunPlan;
use am_store::{HandOffPayload, Reader};
use am_testkit::FakeLlm;
use handoff::*;
use support::*;

/// A delivery exists for some run.
fn delivered_any(r: &Reader) -> bool {
    r.runs()
        .unwrap()
        .iter()
        .any(|run| !r.deliveries_of_run(&run.id).unwrap().is_empty())
}

/// E12 (matrix row 13, the ticket): into a step. Killed right after the
/// sending commit: the delivery is there, `take` has no input yet. Resume
/// completes the run without re-running `send`; `take` journals exactly
/// one `handoff` input; there is still one delivery; delivering again
/// changes nothing.
#[tokio::test]
async fn kill_between_the_sending_commit_and_the_receiving_start_delivers_exactly_once_into_a_step()
{
    let p = project();
    let run = kill_on(
        &p.db,
        &two(step(SENDER, texts(&[SENT])), step(TAKER, texts(&[TAKEN]))),
        delivered_any,
    )
    .await;
    let at_kill = journal(&p.db);
    let taker = at_kill.attempt(TAKER, 1);
    assert!(handoff_inputs(&at_kill, &taker.id).is_empty(), "not yet");
    assert_eq!(deliveries(&p.db, &run)[0].status, "pending");

    let send = texts(&["never again"]);
    let take = texts(&[TAKEN]);
    let outcome = resume(
        &p.db,
        &run,
        &two(step(SENDER, send.clone()), step(TAKER, take.clone())),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(send.calls(), 0, "the sender committed: never re-run");
    let j = journal(&p.db);
    assert_eq!(j.attempts(TAKER).len(), 1);
    let input = the_handoff_input(&j, &j.attempt(TAKER, 1).id);
    assert_eq!(input.label, label(SENDER, 1));
    let sent = deliveries(&p.db, &run);
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(sent[0].status, "delivered");
    assert!(deliver(&p.db).is_empty());
    let after = journal(&p.db);
    assert_eq!(after.runs, j.runs);
    assert_eq!(after.inputs, j.inputs);
    assert_eq!(after.audit, j.audit, "a second delivery writes nothing");
}

/// E13 (matrix row 13, the ticket): into a workflow. Killed right after
/// the sending commit (the delivery `pending`, no receiving run). Resume
/// and `deliver_pending` (twice) leave exactly one queued run of
/// `wf-recv`, whose `handoff_id` is the delivery; it starts once.
#[tokio::test]
async fn kill_between_the_sending_commit_and_the_receiving_start_delivers_exactly_once_into_a_workflow()
 {
    let p = project();
    let build = |send: Arc<FakeLlm>| {
        sending_to_workflow(
            step(SENDER, send),
            Some(step(AFTER, texts(&["after"]))),
            HandOffPayload::Output,
        )
    };
    let run = kill_on(&p.db, &build(texts(&[SENT])), delivered_any).await;
    assert!(receiver_runs(&p.db).is_empty(), "no receiving run yet");
    let d = delivery_from(&p.db, &run, SENDER);
    assert_eq!(d.status, "pending");
    let pending = Reader::open(&p.db).unwrap().pending_hand_offs().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, d.id);

    let send = texts(&["never again"]);
    let outcome = resume(&p.db, &run, &build(send.clone())).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(send.calls(), 0);
    let first = deliver(&p.db);
    let second = deliver(&p.db);

    assert!(second.is_empty(), "the second call changes nothing");
    let runs = receiver_runs(&p.db);
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert!(
        first.is_empty() || first == vec![runs[0].id.clone()],
        "{first:?}"
    );
    let origin = Reader::open(&p.db)
        .unwrap()
        .run_origin(&runs[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(origin.handoff_id.as_deref(), Some(d.id.as_str()));
    assert_eq!(origin.parent_run.as_deref(), Some(run.as_str()));
    assert_eq!(delivery_from(&p.db, &run, SENDER).status, "delivered");
    assert_eq!(deliveries(&p.db, &run).len(), 1);

    let take = texts(&[TAKEN]);
    let got = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("it starts");
    assert_eq!(got.status, "succeeded", "{got:?}");
    assert!(
        start_receiver(&p.store, &receiving(vec![step(TAKER, never())]))
            .await
            .is_none()
    );
    assert_eq!(take.calls(), 1);
}

/// The hand-off run of E14: `send` hands its output into `take` (team
/// side), which hands its output to the workflow `wf-recv`.
fn chain(send: &str, take: &str) -> RunPlan {
    handing(
        plan(vec![
            step(SENDER, texts(&[send])),
            received(step(TAKER, texts(&[take]))),
        ]),
        vec![
            into_step(SENDER, TAKER, &[OTHER_TEAM], HandOffPayload::Output),
            into_workflow(TAKER, HandOffPayload::Output),
        ],
    )
}

/// E14: a kill at every commit n of the hand-off run, then resume (when
/// the run had not ended) and `deliver_pending` twice: at most one
/// delivery per sending attempt, every delivery delivered once, each
/// receiving attempt journals at most one `handoff` input, and exactly one
/// run of `wf-recv` exists, its `handoff_id` the delivery's.
#[tokio::test]
async fn a_kill_at_every_commit_of_a_hand_off_run_never_delivers_twice() {
    let total = commits_of(&chain(SENT, TAKEN)).await;
    assert!(total > 4, "a hand-off run commits often: {total}");

    for n in 1..=total {
        let p = project();
        let Some(run) = kill_at(&p.db, &chain(SENT, TAKEN), n).await else {
            continue;
        };
        if Reader::open(&p.db)
            .unwrap()
            .run(&run)
            .unwrap()
            .unwrap()
            .status
            == "running"
        {
            let outcome = resume(&p.db, &run, &chain("again", "again")).await;
            assert_eq!(outcome.status, "succeeded", "commit {n}: {outcome:?}");
        }
        deliver(&p.db);
        assert!(
            deliver(&p.db).is_empty(),
            "commit {n}: the second changes nothing"
        );

        let sent = deliveries(&p.db, &run);
        assert_eq!(sent.len(), 2, "commit {n}: one per sending step: {sent:#?}");
        let mut attempts: Vec<&str> = sent.iter().map(|d| d.from_step_run.as_str()).collect();
        attempts.sort();
        attempts.dedup();
        assert_eq!(attempts.len(), 2, "commit {n}: one per sending attempt");
        assert!(
            sent.iter().all(|d| d.status == "delivered"),
            "commit {n}: {sent:#?}"
        );
        let j = journal(&p.db);
        for t in j.attempts(TAKER) {
            assert!(
                handoff_inputs(&j, &t.id).len() <= 1,
                "commit {n}: {:#?}",
                j.inputs_of(&t.id)
            );
        }
        let received_runs = receiver_runs(&p.db);
        assert_eq!(received_runs.len(), 1, "commit {n}: {received_runs:#?}");
        let to_workflow = sent.iter().find(|d| d.from_step == TAKER).unwrap();
        let origin = Reader::open(&p.db)
            .unwrap()
            .run_origin(&received_runs[0].id)
            .unwrap()
            .unwrap();
        assert_eq!(
            origin.handoff_id.as_deref(),
            Some(to_workflow.id.as_str()),
            "commit {n}"
        );
    }
}
