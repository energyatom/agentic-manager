//! Epic 4 story 15 (ticket verify; AD-15, AD-16, AD-19, AD-20, AD-44;
//! plan matrix rows "hop back", "depth 4 with max 3", "three document
//! updates", "`agentic stop`", "manual run's event while Stop holds",
//! "cross-department trigger"): the loop's runtime guard, with validation
//! bypassed by handing the loop its triggers directly. A hop back into a
//! workflow already in the chain, and a hop past `max_chain_depth`, start
//! nothing and raise one Failure item and one `trigger.refused` entry
//! naming the chain. Events while the target runs queue one run and
//! coalesce the rest. While Stop everything holds, events are dropped,
//! never queued and never fired after the release; only a person's resume
//! of the trigger lets a new event start a run. A cross-department trigger
//! is resumed only with the confirm token.
//!
//! Generic workflow ids; FakeClock and FakeLlm only. API pinned in
//! `support/trigger.rs`. Written before the event triggers exist (tester,
//! 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

#[path = "support/trigger.rs"]
mod trigger;

use am_domain::{Clock, InboxKind};
use am_engine::scheduler::EventSpec;
use am_store::{Reader, WriteCommand};
use am_testkit::FakeClock;
use schedule::*;
use serde_json::Value;
use support::*;
use tokio_util::sync::CancellationToken;
use trigger::*;

fn entries_of(db: &std::path::Path, action: &str) -> Vec<Value> {
    journal(db).entries(action)
}

/// Owner answer (b) to PR 159 (2026-12-13): the open notices of events
/// that started no run of their own (`fire_skipped`, 4.5's kind).
fn event_notices(db: &std::path::Path, workflow: &str) -> Vec<am_store::NoticeRow> {
    Reader::open(db)
        .unwrap()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == "fire_skipped" && n.title.contains(&format!("`{workflow}`")))
        .collect()
}

fn failures(db: &std::path::Path) -> Vec<am_store::InboxItemRow> {
    journal(db)
        .items
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect()
}

/// Verify: the hop back into a workflow already in the chain starts
/// nothing, and raises one Failure item and one audit entry naming the
/// chain.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hop_back_into_a_workflow_in_the_chain_starts_nothing_and_raises_one_failure_and_one_entry()
 {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db)
        .with(plan_of("wf-a", "A again."))
        .with(plan_of("wf-b", "B."));
    let config = triggers(
        vec![
            event("wf-b", &completed("wf-a")),
            event("wf-a", &completed("wf-b")),
        ],
        3,
    );
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    let a = run_manual(&s.store, &plan_of("wf-a", "A.")).await;
    for _ in 0..4 {
        tick(&mut l).await;
    }
    driver.settle();

    assert_eq!(
        runs_of(&s.db, "wf-a").len(),
        1,
        "the hop back starts nothing"
    );
    let b = runs_of(&s.db, "wf-b");
    assert_eq!(b.len(), 1);
    assert_eq!(chain_of(&s.db, &b[0].id).depth, 2);
    let refused = entries_of(&s.db, "trigger.refused");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0]["target"], event_entry(&s.db, "wf-a").id.as_str());
    let chain = chain_of(&s.db, &a).chain_id;
    assert!(
        names(&refused[0], &chain),
        "names the chain: {}",
        refused[0]
    );
    let items = failures(&s.db);
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(
        items[0].run_id, b[0].id,
        "on the run whose event was refused"
    );
    let words = format!("{} {}", items[0].title, items[0].body.words());
    assert!(
        words.contains("wf-a") && words.contains("wf-b"),
        "names the chain's workflows: {words}"
    );
}

/// Verify: a chain at depth 4 with `max_chain_depth` 3 starts nothing,
/// one Failure item, one audit entry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hop_past_max_chain_depth_starts_nothing_and_raises_one_failure_and_one_entry() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db)
        .with(plan_of("wf-b", "B."))
        .with(plan_of("wf-c", "C."))
        .with(plan_of("wf-d", "D."));
    let config = triggers(
        vec![
            event("wf-b", &completed("wf-a")),
            event("wf-c", &completed("wf-b")),
            event("wf-d", &completed("wf-c")),
        ],
        3,
    );
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    run_manual(&s.store, &plan_of("wf-a", "A.")).await;
    for _ in 0..5 {
        tick(&mut l).await;
    }
    driver.settle();

    let c = runs_of(&s.db, "wf-c");
    assert_eq!(c.len(), 1);
    assert_eq!(chain_of(&s.db, &c[0].id).depth, 3);
    assert!(runs_of(&s.db, "wf-d").is_empty(), "depth 4 starts nothing");
    let refused = entries_of(&s.db, "trigger.refused");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0]["target"], event_entry(&s.db, "wf-d").id.as_str());
    let items = failures(&s.db);
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].run_id, c[0].id);
}

/// Verify: three document updates while the target workflow runs queue
/// exactly one more run (the other two coalesce, audited).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_document_updates_while_the_target_runs_queue_exactly_one_more_run() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-b", "B."));
    let config = triggers(
        vec![event("wf-b", &format!("document_updated:{DOCUMENT}"))],
        3,
    );
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    // wf-b runs (its model hangs) while the document changes three times.
    let hanging_plan = am_engine::run::RunPlan {
        workflow: "wf-b".into(),
        ..plan(vec![step("work", hanging())])
    };
    let cancel = CancellationToken::new();
    let running = {
        let (db, cancel) = (s.db.clone(), cancel.clone());
        tokio::spawn(async move {
            let store = am_store::Store::open(&db).unwrap();
            am_engine::run::run_plan(&store, owner(), "manual", &hanging_plan, cancel).await
        })
    };
    while runs_of(&s.db, "wf-b").is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let writer = am_engine::run::RunPlan {
        workflow: "wf-writer".into(),
        ..plan(vec![documenting(
            step("write", texts(&["# Note"])),
            DOCUMENT,
        )])
    };
    for _ in 0..3 {
        run_manual(&s.store, &writer).await;
    }
    let versions = Reader::open(&s.db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap();
    assert_eq!(versions.len(), 3, "three updates: {versions:#?}");
    tick(&mut l).await;
    tick(&mut l).await;

    let b = runs_of(&s.db, "wf-b");
    let queued: Vec<_> = b.iter().filter(|r| r.status == "queued").collect();
    assert_eq!(b.len(), 2, "the running one and exactly one more: {b:#?}");
    assert_eq!(queued.len(), 1, "{b:#?}");
    assert_eq!(origin_of(&s.db, &queued[0].id), "triggered");
    assert_eq!(entries_of(&s.db, "trigger.coalesced").len(), 2);
    // Owner answer (b): no folded event is log-only; one open notice
    // says events were folded into the queued run (later ones while it is
    // open add to it in words, not a second notice).
    let notices = event_notices(&s.db, "wf-b");
    assert_eq!(notices.len(), 1, "{notices:#?}");
    assert!(notices[0].title.contains("folded"), "{:#?}", notices[0]);
    assert!(notices[0].body.contains("queued run"), "{:#?}", notices[0]);

    cancel.cancel();
    running.await.unwrap().unwrap();
    driver.settle();
}

/// Review round 1 (finding 1): an event coalesced into a queued run of
/// another chain merges its chain into that run's, so the loop it would
/// close later is still refused: Y → B is queued; A's event coalesces into
/// it; when B ends, A (already in the merged chain) does not start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_event_coalesced_into_another_chains_run_keeps_its_chain_so_its_loop_is_still_refused() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db)
        .with(plan_of("wf-b", "B."))
        .with(plan_of("wf-a", "A."));
    let config = triggers(
        vec![
            event("wf-b", &completed("wf-y")),
            EventSpec {
                index: 1,
                ..event("wf-b", &completed("wf-a"))
            },
            event("wf-a", &completed("wf-b")),
        ],
        5,
    );
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    // wf-b runs (its model hangs), so the triggered wf-b stays queued.
    let hanging_plan = am_engine::run::RunPlan {
        workflow: "wf-b".into(),
        ..plan(vec![step("work", hanging())])
    };
    let cancel = CancellationToken::new();
    let running = {
        let (db, cancel) = (s.db.clone(), cancel.clone());
        tokio::spawn(async move {
            let store = am_store::Store::open(&db).unwrap();
            am_engine::run::run_plan(&store, owner(), "manual", &hanging_plan, cancel).await
        })
    };
    while runs_of(&s.db, "wf-b").is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    run_manual(&s.store, &plan_of("wf-y", "Y.")).await;
    let a = run_manual(&s.store, &plan_of("wf-a", "A.")).await;
    let queued: Vec<_> = runs_of(&s.db, "wf-b")
        .into_iter()
        .filter(|r| r.status == "queued")
        .collect();
    assert_eq!(queued.len(), 1, "{queued:#?}");
    assert_eq!(entries_of(&s.db, "trigger.coalesced").len(), 1);
    let merged = chain_of(&s.db, &queued[0].id);
    assert!(
        merged.workflows.contains(&"wf-a".to_string()),
        "the merged chain holds wf-a: {merged:?}"
    );

    cancel.cancel();
    running.await.unwrap().unwrap();
    tick(&mut l).await;
    tick(&mut l).await;

    assert!(
        runs_of(&s.db, "wf-a").iter().all(|r| r.id == a),
        "no triggered wf-a run: {:#?}",
        runs_of(&s.db, "wf-a")
    );
    let refused = entries_of(&s.db, "trigger.refused");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0]["args"]["reason"], "cycle", "{}", refused[0]);
    driver.settle();
}

/// Verify: after `agentic stop` no event starts a run until a person
/// resumes the trigger; (owner, 2026-12-13, PR 152 item 4) an event from a
/// manual run while Stop everything holds starts and queues nothing, is
/// dropped, and does not fire after the release.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn while_stop_holds_an_event_is_dropped_and_only_a_persons_resume_lets_a_new_event_start_a_run()
 {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-b", "B."));
    let config = triggers(vec![event("wf-b", &completed("wf-a"))], 3);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);
    let id = event_entry(&s.db, "wf-b").id;

    s.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    assert_eq!(event_entry(&s.db, "wf-b").state, "paused:stop");

    // A person's manual run while Stop holds.
    run_manual(&s.store, &plan_of("wf-a", "A during the stop.")).await;
    tick(&mut l).await;
    assert!(
        runs_of(&s.db, "wf-b").is_empty(),
        "nothing starts or queues"
    );
    let dropped = entries_of(&s.db, "trigger.event_dropped");
    assert_eq!(dropped.len(), 1, "{dropped:#?}");
    assert_eq!(dropped[0]["args"]["reason"], "stopped", "{}", dropped[0]);
    // Owner answer (b): a dropped event is never log-only.
    let notices = event_notices(&s.db, "wf-b");
    assert_eq!(notices.len(), 1, "{notices:#?}");
    assert!(
        notices[0].title.contains("Stop everything"),
        "{:#?}",
        notices[0]
    );

    s.store
        .writer()
        .exec(owner(), WriteCommand::ReleaseGlobalStop { skipped: vec![] })
        .unwrap();
    tick(&mut l).await;
    tick(&mut l).await;
    assert!(
        runs_of(&s.db, "wf-b").is_empty(),
        "the dropped event never fires after the release"
    );
    assert_eq!(event_entry(&s.db, "wf-b").state, "paused:stop");

    // An event after the release, the trigger still paused: nothing.
    run_manual(&s.store, &plan_of("wf-a", "A after the release.")).await;
    tick(&mut l).await;
    assert!(
        runs_of(&s.db, "wf-b").is_empty(),
        "a paused trigger starts nothing"
    );
    let notices = event_notices(&s.db, "wf-b");
    assert_eq!(
        notices.len(),
        2,
        "one more for a paused trigger: {notices:#?}"
    );
    assert!(
        notices.iter().any(|n| n.title.contains("paused")),
        "{notices:#?}"
    );

    // The person resumes the trigger: the next event starts a run.
    resume_trigger(&s.store, &id, MONDAY);
    assert_eq!(event_entry(&s.db, "wf-b").state, "active");
    tick(&mut l).await;
    assert!(
        runs_of(&s.db, "wf-b").is_empty(),
        "an event from before the resume never fires late"
    );
    run_manual(&s.store, &plan_of("wf-a", "A after the resume.")).await;
    tick(&mut l).await;
    driver.settle();
    let b = runs_of(&s.db, "wf-b");
    assert_eq!(b.len(), 1, "{b:#?}");
    assert_eq!(origin_of(&s.db, &b[0].id), "triggered");
}

/// Verify: adding a cross-department event trigger without the confirm
/// token is refused. A new event trigger starts `paused:owner` (Q1); one
/// from another team is resumed only confirmed (the API after its
/// confirm token, Q2): the plain resume, the CLI's engine path and an
/// unconfirmed command are refused and write nothing; the engine never
/// resumes a trigger.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cross_department_event_trigger_resumes_only_confirmed_and_only_by_a_person() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-b", "B."));
    let mut cross = event("wf-b", &completed("wf-a"));
    cross.cross_team = true;
    let config = triggers(vec![cross, event("wf-c", &completed("wf-a"))], 3);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;

    let e = event_entry(&s.db, "wf-b");
    assert_eq!(e.state, "paused:owner");
    assert!(e.cross_team);
    assert_eq!(event_entry(&s.db, "wf-c").state, "paused:owner");
    let before = journal(&s.db).audit;

    let refused = [
        s.store.writer().exec(
            owner(),
            WriteCommand::ResumeTrigger {
                trigger_id: e.id.clone(),
                next_fire: "2026-12-15T08:00:00Z".into(),
            },
        ),
        s.store.writer().exec(
            owner(),
            WriteCommand::ResumeEventTrigger {
                trigger_id: e.id.clone(),
                confirmed: false,
            },
        ),
        s.store.writer().exec(
            scheduler(),
            WriteCommand::ResumeEventTrigger {
                trigger_id: e.id.clone(),
                confirmed: true,
            },
        ),
    ];
    for r in refused {
        assert!(r.is_err(), "refused: {r:?}");
    }
    let words = am_engine::scheduler::resume_trigger(&s.store, owner(), &e.id, clock.now())
        .expect_err("the CLI's path refuses a cross-team trigger")
        .to_string();
    assert!(
        words.contains("confirm"),
        "says it needs the app's confirm: {words}"
    );
    assert_eq!(event_entry(&s.db, "wf-b").state, "paused:owner");
    assert_eq!(journal(&s.db).audit, before, "nothing written");

    // The same-team trigger resumes on the plain path.
    resume_trigger(&s.store, &event_entry(&s.db, "wf-c").id, MONDAY);
    assert_eq!(event_entry(&s.db, "wf-c").state, "active");

    am_engine::scheduler::resume_trigger_confirmed(&s.store, owner(), &e.id)
        .expect("the person's confirmed resume");
    assert_eq!(event_entry(&s.db, "wf-b").state, "active");
    let last = journal(&s.db).audit.last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.resumed", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["args"]["confirmed"], true, "{last}");
}
