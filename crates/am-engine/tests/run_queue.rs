//! Epic 3 story 8, the queue of manual starts (AD-8, AD-16, AD-19; owner
//! Q6 and its 2026-12-01 addition): a manual start while the same workflow
//! has an active run (running, or waiting at a gate) writes a `queued` run
//! (`WriteCommand::QueueRun`, audited `run.queued`) with no steps and no
//! snapshot pinned, and the outcome says `queued`. When the active run
//! ends, the process that ended it starts the oldest queued run with
//! `am_engine::run::start_queued(store, plan, cancel)` on a plan built
//! from the config as it is then: the queued run pins that snapshot and
//! runs with that plan's caps (re-checked when it starts, not when it was
//! queued). A queued run that is cancelled (`WriteCommand::CancelQueuedRun`,
//! `agentic stop`) never starts. Matrix row 13.
//!
//! The rig is `tests/common`. No network, no real model. Written before
//! the queue exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;

use am_domain::{Decision, HumanActor, REVIEWER_HAT};
use am_engine::run::{
    HandOff, RunOutcome, RunPlan, StepPlan, continue_run, run_plan, start_queued,
};
use am_store::{Reader, WriteCommand};
use common::*;
use tokio_util::sync::CancellationToken;

async fn start(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// `draft` on `writer`, the gate `approve`, `publish` on `writer`.
fn gated(
    writer: &Arc<Scripted>,
    never: &Arc<Scripted>,
    limits: Arc<am_engine::limits::ExecLimits>,
) -> RunPlan {
    let gate = StepPlan {
        hand_off: HandOff::Gate { max_returns: 1 },
        price: None,
        ..step_on("approve", never, local(), vec![])
    };
    plan_of(
        "gated",
        vec![
            step_on("draft", writer, local(), vec![]),
            gate,
            step_on("publish", writer, local(), vec![]),
        ],
        limits,
    )
}

/// R1 waits at its gate.
async fn waiting(p: &Project, plan: &RunPlan) -> RunOutcome {
    let r1 = start(p, plan).await;
    assert_eq!(r1.status, "waiting_human", "{r1:?}");
    r1
}

fn approve(p: &Project, item: &str) {
    p.store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            item,
            Decision::Approve,
            None,
        )
        .unwrap();
}

/// Row 13 (Q6): workflow `gated` waits at its gate; a second manual start
/// writes run R2 `queued`, with no step rows and no snapshot pinned yet,
/// makes no call, and the outcome says `queued`. R1 is still the active
/// run; R2 is the workflow's one queued run; `run.queued` is audited as the
/// person who started it.
#[tokio::test]
async fn second_manual_start_queues_behind_the_active_run() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("the draft"), ok("published")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    let r1 = waiting(&p, &plan).await;

    let r2 = start(&p, &plan).await;

    assert_eq!(r2.status, "queued", "{r2:?}");
    assert_ne!(r2.run_id, r1.run_id);
    assert_eq!((r2.reason.clone(), r2.item.clone()), (None, None));
    assert_eq!(writer.calls(), 1, "only R1's draft ran");
    let reader = Reader::open(&p.db).unwrap();
    let row = reader.run(&r2.run_id).unwrap().unwrap();
    assert_eq!(row.status, "queued");
    assert_eq!(row.workflow, "gated");
    assert_eq!(row.config_hash, None, "pinned when it starts, not now");
    assert!(reader.steps(&r2.run_id).unwrap().is_empty());
    assert_eq!(reader.run(&r1.run_id).unwrap().unwrap().status, "running");
    let queued: Vec<String> = reader
        .queued_runs("gated")
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(queued, vec![r2.run_id.clone()]);
    let j = journal(&p.db, &r2.run_id);
    let lines = j.audit_lines("run.queued");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&r2.run_id));
    assert!(lines[0].contains("\"kind\":\"human\""), "{}", lines[0]);
}

/// Row 13: a run of another workflow is never queued behind it.
#[tokio::test]
async fn another_workflow_is_not_queued() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("the draft")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let shared = limits_with(Zero);
    waiting(&p, &gated(&writer, &never, shared.clone())).await;
    let other = Scripted::new("local-b", vec![ok("other")]);

    let r = start(&p, &plan_of("other", vec![step(&other, vec![])], shared)).await;

    assert_eq!(r.status, "succeeded", "{r:?}");
}

/// Row 13 (Q6): when R1 ends (its gate approved, the run continued to its
/// end), `start_queued` starts R2 on the plan given then: R2 pins that
/// plan's snapshot and runs to its end. Two queued runs start oldest
/// first, one at a time.
#[tokio::test]
async fn queued_run_starts_when_the_gate_run_ends() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("text")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    let r1 = waiting(&p, &plan).await;
    let r2 = start(&p, &plan).await;
    let r3 = start(&p, &plan).await;
    assert_eq!(
        (r2.status.as_str(), r3.status.as_str()),
        ("queued", "queued")
    );
    approve(&p, r1.item.as_deref().unwrap());
    let done = continue_run(&p.store, &r1.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(done.status, "succeeded", "{done:?}");

    let started = start_queued(&p.store, &plan, CancellationToken::new())
        .await
        .unwrap()
        .expect("the oldest queued run starts");

    assert_eq!(started.run_id, r2.run_id, "oldest first");
    assert_eq!(started.status, "waiting_human", "{started:?}");
    let reader = Reader::open(&p.db).unwrap();
    let row = reader.run(&r2.run_id).unwrap().unwrap();
    assert_eq!(row.status, "running");
    assert_eq!(row.config_hash.as_deref(), Some(HASH));
    assert_eq!(reader.steps(&r2.run_id).unwrap().len(), 3);
    assert_eq!(reader.run(&r3.run_id).unwrap().unwrap().status, "queued");
    assert!(
        start_queued(&p.store, &plan, CancellationToken::new())
            .await
            .unwrap()
            .is_none(),
        "R2 is active now, so R3 waits"
    );
    let j = journal(&p.db, &r2.run_id);
    let lines = j.audit_lines("run.started");
    assert!(lines.iter().any(|l| l.contains(&r2.run_id)), "{lines:?}");
}

/// Owner Q6 addition: a queued run re-checks config and caps when it
/// starts. R2 was queued under snapshot `HASH` with 8 iterations; when it
/// starts, the config is `HASH2` and its step's wall clock is 1 s: R2 pins
/// `HASH2` and fails at the wall-clock cap of 1 s, the cap of the plan it
/// started on (queued, it had 600 s).
#[tokio::test(start_paused = true)]
async fn queued_run_rechecks_config_and_caps_when_it_starts() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("text")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    let r1 = waiting(&p, &plan).await;
    let r2 = start(&p, &plan).await;
    assert_eq!(r2.status, "queued");
    approve(&p, r1.item.as_deref().unwrap());
    continue_run(&p.store, &r1.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    let slow = Scripted::new("local-a", vec![Act::Hang]);
    let now = RunPlan {
        config_hash: HASH2.into(),
        steps: vec![wall(
            step_on("draft", &slow, local(), vec![]),
            std::time::Duration::from_secs(1),
        )],
        ..gated(&writer, &never, limits_with(Zero))
    };

    let started = start_queued(&p.store, &now, CancellationToken::new())
        .await
        .unwrap()
        .expect("R2 starts");

    assert_eq!(started.run_id, r2.run_id);
    assert_eq!(started.status, "failed", "{started:?}");
    let j = journal(&p.db, &r2.run_id);
    assert_eq!(j.run.config_hash.as_deref(), Some(HASH2));
    assert_eq!(j.steps.len(), 1, "the steps of the plan it started on");
    let body = &j.failure().body.words();
    assert!(
        body.contains("wall_clock") && names_number(body, 1),
        "{body}"
    );
}

/// Row 13: `start_queued` while the workflow still has an active run
/// starts nothing and changes nothing.
#[tokio::test]
async fn start_queued_while_a_run_is_active_starts_nothing() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("text")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    waiting(&p, &plan).await;
    let r2 = start(&p, &plan).await;

    let started = start_queued(&p.store, &plan, CancellationToken::new())
        .await
        .unwrap();

    assert!(started.is_none());
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.run(&r2.run_id).unwrap().unwrap().status, "queued");
    assert_eq!(writer.calls(), 1);
}

/// Owner Q6 addition (`agentic stop`'s store side): a queued run can be
/// cancelled (`cancelled`, finished, audited `run.cancelled` as the
/// person); it never starts afterwards. A running run is not cancelled by
/// this command (refused in words; the cancellation tree stops running
/// steps).
#[tokio::test]
async fn a_cancelled_queued_run_never_starts() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("text")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    let r1 = waiting(&p, &plan).await;
    let r2 = start(&p, &plan).await;

    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::CancelQueuedRun {
                run_id: r2.run_id.clone(),
            },
        )
        .unwrap();
    let refused = p.store.writer().exec(
        owner(),
        WriteCommand::CancelQueuedRun {
            run_id: r1.run_id.clone(),
        },
    );

    assert!(refused.is_err(), "only a queued run: {refused:?}");
    let reader = Reader::open(&p.db).unwrap();
    let row = reader.run(&r2.run_id).unwrap().unwrap();
    assert_eq!(row.status, "cancelled");
    assert!(row.finished_at.is_some());
    assert_eq!(reader.run(&r1.run_id).unwrap().unwrap().status, "running");
    assert!(reader.queued_runs("gated").unwrap().is_empty());
    let j = journal(&p.db, &r2.run_id);
    let lines = j.audit_lines("run.cancelled");
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("\"kind\":\"human\""));
    approve(&p, r1.item.as_deref().unwrap());
    continue_run(&p.store, &r1.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert!(
        start_queued(&p.store, &plan, CancellationToken::new())
            .await
            .unwrap()
            .is_none(),
        "the cancelled run never starts"
    );
    assert_eq!(writer.calls(), 2, "R1's draft and publish only");
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R1 and R14.
// Written before the fixes (tester, 2026-12-01).

/// Review round 2, R1 (AD-19, Q6): the queue keeps its order. R2 is queued
/// behind R1; R1 ends and nothing starts R2 (the process that ended it
/// went away), so the workflow has a queued run and no active one. A new
/// start R3 never starts ahead of R2: R3 is `queued`, and the oldest
/// queued run, R2, is the one `start_queued` starts.
#[tokio::test]
async fn a_new_start_never_overtakes_a_queued_run() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("text")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    let r1 = waiting(&p, &plan).await;
    let r2 = start(&p, &plan).await;
    assert_eq!(r2.status, "queued");
    approve(&p, r1.item.as_deref().unwrap());
    let done = continue_run(&p.store, &r1.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(done.status, "succeeded");

    let r3 = start(&p, &plan).await;

    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(
        reader.run(&r3.run_id).unwrap().unwrap().status,
        "queued",
        "the new start queues behind the older queued run: {r3:?}"
    );
    assert_eq!(r3.status, "queued", "{r3:?}");
    let r2_now = reader.run(&r2.run_id).unwrap().unwrap().status;
    if r2_now == "queued" {
        let started = start_queued(&p.store, &plan, CancellationToken::new())
            .await
            .unwrap()
            .expect("a queued run starts");
        assert_eq!(started.run_id, r2.run_id, "the oldest queued run first");
    }
    let queued: Vec<String> = Reader::open(&p.db)
        .unwrap()
        .queued_runs("gated")
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(queued, vec![r3.run_id.clone()], "R3 waits behind R2");
}

/// Review round 2, R14 (AD-9, story 3.7): a step whose own model has no
/// price is refused, never reserved as free, on every way a run starts: a
/// new start, a queued run's start (R2 stays queued, no call is made) and a
/// continuation.
#[tokio::test]
async fn an_unpriced_own_model_is_refused_on_every_start() {
    let p = project();
    let writer = Scripted::new("local-a", vec![ok("text")]);
    let never = Scripted::new("none", vec![ok("never")]);
    let plan = gated(&writer, &never, limits_with(Zero));
    let unpriced = |plan: &RunPlan| {
        let mut plan = plan.clone();
        for s in plan.steps.iter_mut() {
            if !matches!(s.hand_off, HandOff::Gate { .. }) {
                s.price = None;
            }
        }
        plan
    };

    let refused = run_plan(
        &p.store,
        owner(),
        "manual",
        &unpriced(&plan),
        CancellationToken::new(),
    )
    .await;
    assert!(
        matches!(refused, Err(am_engine::run::RunError::Unpriced(_))),
        "{refused:?}"
    );
    assert!(Reader::open(&p.db).unwrap().runs().unwrap().is_empty());

    let r1 = waiting(&p, &plan).await;
    let r2 = start(&p, &plan).await;
    approve(&p, r1.item.as_deref().unwrap());
    let cont = continue_run(
        &p.store,
        &r1.run_id,
        &unpriced(&plan),
        CancellationToken::new(),
    )
    .await;
    assert!(
        matches!(cont, Err(am_engine::run::RunError::Unpriced(_))),
        "{cont:?}"
    );
    continue_run(&p.store, &r1.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    let calls = writer.calls();

    let queued = start_queued(&p.store, &unpriced(&plan), CancellationToken::new()).await;

    assert!(
        matches!(queued, Err(am_engine::run::RunError::Unpriced(_))),
        "{queued:?}"
    );
    assert_eq!(writer.calls(), calls, "no call was made");
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.run(&r2.run_id).unwrap().unwrap().status, "queued");
    assert!(reader.calls_for_run(&r2.run_id).unwrap().is_empty());
}
