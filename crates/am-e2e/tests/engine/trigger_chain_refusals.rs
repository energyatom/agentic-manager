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

use am_domain::{Clock, InboxKind, RuntimeLayout};
use am_engine::scheduler::{EventSpec, StopWatch};
use am_store::{Reader, StopRequest, WriteCommand};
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
    assert!(
        !notices[0].body.contains("could not be saved"),
        "a saved stop: {:#?}",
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

/// The serve holder's start time in its lock record.
const STARTED: &str = "2026-12-14T11:00:00.000Z";

/// Leaves an `agentic stop` request for this process, whose flag cannot be
/// written while `db` holds the fault; the loop's next tick takes it.
fn ask_a_stop_that_cannot_be_saved(db: &std::path::Path, layout: &RuntimeLayout) {
    rusqlite::Connection::open(db)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        )
        .unwrap();
    let request = StopRequest {
        pid: std::process::id(),
        started_at: STARTED.into(),
        runs: vec![],
        nonce: "nonce-test-1".into(),
    };
    am_store::write_stop_request(layout, &request).unwrap();
}

/// The loop of `agentic serve`, watching for a stop request in `layout`.
fn serving_loop(
    store: &std::sync::Arc<am_store::Store>,
    clock: &std::sync::Arc<FakeClock>,
    driver: std::sync::Arc<FakeDriver>,
    config: &Config,
    layout: &RuntimeLayout,
) -> am_engine::scheduler::ScheduleLoop {
    let watch = StopWatch {
        layout: layout.clone(),
        pid: std::process::id(),
        started_at: STARTED.into(),
        owner: owner(),
    };
    watched_loop(store, clock, driver, config, watch)
}

fn stop_folder(dir: &std::path::Path) -> RuntimeLayout {
    let rt = dir.join("rt");
    std::fs::create_dir_all(&rt).unwrap();
    let layout = RuntimeLayout::at(rt);
    std::fs::write(layout.lock(), b"").unwrap();
    layout
}

/// Epic connectors-sources story 39 (DR-611; AD-20): `agentic stop` whose
/// flag cannot be written. An event that arrives while it holds is dropped
/// as under a saved stop: nothing is queued, one audit entry and one notice,
/// which says that the stop was not saved. After the restart no run starts
/// for it, and a new event starts its run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_event_during_a_stop_that_was_not_saved_is_dropped_and_never_starts_a_run() {
    let s = shared();
    let layout = stop_folder(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-b", "B."));
    let config = triggers(vec![event("wf-b", &completed("wf-a"))], 3);
    let mut l = serving_loop(&s.store, &clock, driver.clone(), &config, &layout);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    ask_a_stop_that_cannot_be_saved(&s.db, &layout);
    tick(&mut l).await;
    assert!(l.unsaved_stop().holds());
    let saved = Reader::open(&s.db).unwrap().global_stop().unwrap();
    assert_eq!(saved, None, "it was saved");
    assert_eq!(event_entry(&s.db, "wf-b").state, "active");

    // Two runs that a person starts during the hold.
    for text in ["A during the stop.", "A again."] {
        run_manual(&s.store, &plan_of("wf-a", text)).await;
        tick(&mut l).await;
    }
    let b = runs_of(&s.db, "wf-b");
    assert!(b.is_empty(), "nothing starts or queues: {b:#?}");
    let dropped = entries_of(&s.db, "trigger.event_dropped");
    assert_eq!(dropped.len(), 2, "each is audited: {dropped:#?}");
    assert_eq!(dropped[0]["args"]["reason"], "stopped", "{}", dropped[0]);
    let notices = event_notices(&s.db, "wf-b");
    assert_eq!(notices.len(), 1, "{notices:#?}");
    let notice = &notices[0];
    assert!(notice.title.contains("Stop everything"), "{notice:#?}");
    for words in [
        "does not run later",
        "in force now",
        "could not be saved",
        "will not hold after a restart",
    ] {
        assert!(notice.body.contains(words), "`{words}` in: {notice:#?}");
    }

    // The restart: every handle on the store goes, and with it the hold.
    drop(l);
    drop(s.store);
    let store = arc(am_store::Store::open(&s.db).unwrap());
    let mut l = serving_loop(&store, &clock, driver.clone(), &config, &layout);
    assert!(!l.unsaved_stop().holds());
    for _ in 0..3 {
        tick(&mut l).await;
    }
    assert!(
        runs_of(&s.db, "wf-b").is_empty(),
        "a dropped event started a run after the restart"
    );
    run_manual(&store, &plan_of("wf-a", "A after the restart.")).await;
    tick(&mut l).await;
    driver.settle();
    let b = runs_of(&s.db, "wf-b");
    assert_eq!(b.len(), 1, "{b:#?}");
    assert_eq!(chain_of(&s.db, &b[0].id).depth, 2);
    assert_eq!(driver.calls(), ["cancel_all", "queued:wf-b"]);
}

/// Story 39's limit: a run that an event queued before such a stop is
/// cancelled, as a saved stop cancels it; one that a person queued stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_an_event_queued_before_a_stop_that_was_not_saved_is_cancelled() {
    let s = shared();
    let layout = stop_folder(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-c", "C."));
    let config = triggers(vec![event("wf-b", &completed("wf-a"))], 3);
    let mut l = serving_loop(&s.store, &clock, driver.clone(), &config, &layout);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);
    run_manual(&s.store, &plan_of("wf-a", "A before the stop.")).await;
    let queued = runs_of(&s.db, "wf-b");
    assert_eq!(queued.len(), 1, "{queued:#?}");
    assert_eq!(queued[0].status, "queued");
    let mine = am_store::new_id();
    let queue = WriteCommand::QueueRun {
        run_id: mine.clone(),
        workflow: "wf-c".into(),
        origin: "manual".into(),
    };
    s.store.writer().exec(owner(), queue).unwrap();

    // At first the cancel cannot be written either: it is tried again after
    // the next command.
    let fault = rusqlite::Connection::open(&s.db).unwrap();
    fault
        .execute_batch(
            "CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        )
        .unwrap();
    ask_a_stop_that_cannot_be_saved(&s.db, &layout);
    tick(&mut l).await;
    assert!(l.unsaved_stop().holds());
    assert_eq!(runs_of(&s.db, "wf-b")[0].status, "queued");
    fault.execute_batch("DROP TRIGGER no_cancel").unwrap();
    run_manual(&s.store, &plan_of("wf-a", "A during the stop.")).await;
    drop(l);
    // The writer thread ends its work before the last handle is gone.
    drop(s.store);

    let r = Reader::open(&s.db).unwrap();
    assert_eq!(r.run(&queued[0].id).unwrap().unwrap().status, "cancelled");
    assert_eq!(r.run(&mine).unwrap().unwrap().status, "queued");
    let ended: Vec<Value> = entries_of(&s.db, "run.finished")
        .into_iter()
        .filter(|e| e["target"] == queued[0].id.as_str())
        .collect();
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0]["args"]["reason"], "stopped", "{}", ended[0]);
    assert_eq!(ended[0]["actor"], serde_json::to_value(owner()).unwrap());
}

/// What the log says of the queued runs while their cancel is owed (story 42).
const CAN_START: &str = "can start after a restart";

/// Story 42's rig: an event queued a run of `wf-b`, then an `agentic stop`
/// was taken while neither its flag nor the cancel could be written, then a
/// person queued a run of `wf-c`.
struct Owed {
    s: Shared,
    layout: RuntimeLayout,
    clock: std::sync::Arc<FakeClock>,
    driver: std::sync::Arc<FakeDriver>,
    config: Config,
    l: am_engine::scheduler::ScheduleLoop,
    queued: String,
    mine: String,
    fault: rusqlite::Connection,
}

async fn a_stop_whose_cancel_is_owed() -> Owed {
    let s = shared();
    let layout = stop_folder(s.dir.path());
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db)
        .with(plan_of("wf-b", "B."))
        .with(plan_of("wf-c", "C."));
    let config = triggers(vec![event("wf-b", &completed("wf-a"))], 3);
    let mut l = serving_loop(&s.store, &clock, driver.clone(), &config, &layout);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);
    run_manual(&s.store, &plan_of("wf-a", "A before the stop.")).await;
    let queued = runs_of(&s.db, "wf-b")[0].id.clone();

    let fault = rusqlite::Connection::open(&s.db).unwrap();
    fault
        .execute_batch(
            "CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        )
        .unwrap();
    ask_a_stop_that_cannot_be_saved(&s.db, &layout);
    tick(&mut l).await;
    assert!(l.unsaved_stop().holds());
    let mine = am_store::new_id();
    let queue = WriteCommand::QueueRun {
        run_id: mine.clone(),
        workflow: "wf-c".into(),
        origin: "manual".into(),
    };
    s.store.writer().exec(owner(), queue).unwrap();
    let owed = Owed {
        s,
        layout,
        clock,
        driver,
        config,
        l,
        queued,
        mine,
        fault,
    };
    assert_eq!(owed.status(&owed.queued), "queued");
    owed
}

impl Owed {
    fn status(&self, run: &str) -> String {
        let r = Reader::open(&self.s.db).unwrap();
        r.run(run).unwrap().unwrap().status
    }

    fn writes_work_again(&self) {
        self.fault
            .execute_batch("DROP TRIGGER no_cancel; DROP TRIGGER no_stop")
            .unwrap();
    }

    /// The queued run is cancelled as a saved stop cancels it: one entry, the
    /// person's.
    fn is_cancelled_once_by_the_person(&self) {
        assert_eq!(self.status(&self.queued), "cancelled");
        let ended: Vec<Value> = entries_of(&self.s.db, "run.finished")
            .into_iter()
            .filter(|e| e["target"] == self.queued.as_str())
            .collect();
        assert_eq!(ended.len(), 1, "{ended:#?}");
        assert_eq!(ended[0]["args"]["reason"], "stopped", "{}", ended[0]);
        assert_eq!(ended[0]["actor"], serde_json::to_value(owner()).unwrap());
    }
}

/// Epic connectors-sources story 42 (DR-621; AD-20): a run waits in the
/// queue, a person's stop cannot be written and neither can the cancel of
/// that run. Writes work again, no other command comes and the server ends:
/// the writer cancels the run before it closes the database, so it does not
/// start after the restart. The run that a person queued after the stop does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_queued_before_an_unsaved_stop_does_not_start_after_the_restart() {
    let mut o = a_stop_whose_cancel_is_owed().await;
    o.writes_work_again();

    // The restart: every handle on the store goes, then it is opened anew.
    drop(o.l);
    drop(o.s.store);
    let store = arc(am_store::Store::open(&o.s.db).unwrap());
    o.s.store = store.clone();
    o.l = serving_loop(&store, &o.clock, o.driver.clone(), &o.config, &o.layout);
    for _ in 0..3 {
        tick(&mut o.l).await;
    }
    o.driver.settle();
    assert_eq!(
        o.driver.calls(),
        ["cancel_all", "queued:wf-c"],
        "the run queued before the stop started after the restart"
    );
    o.is_cancelled_once_by_the_person();
    assert_eq!(o.status(&o.mine), "succeeded");
}

/// Story 42: while the server runs, the cancel is tried again every five
/// seconds with no other command; until it is done the log says what it
/// means.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cancel_an_unsaved_stop_owes_is_tried_again_while_the_server_runs() {
    let log = capture();
    let mut o = a_stop_whose_cancel_is_owed().await;
    let second = jiff::SignedDuration::from_secs(1);
    for _ in 0..12 {
        o.clock.advance(second);
        tick(&mut o.l).await;
    }
    assert_eq!(o.status(&o.queued), "queued", "no write can cancel it yet");
    let said = log.text();
    assert!(said.contains(CAN_START), "{said}");

    o.writes_work_again();
    let before = log.text().len();
    for _ in 0..5 {
        o.clock.advance(second);
        tick(&mut o.l).await;
    }
    o.is_cancelled_once_by_the_person();
    assert_eq!(o.status(&o.mine), "queued", "a person's run is left alone");
    for _ in 0..12 {
        o.clock.advance(second);
        tick(&mut o.l).await;
    }
    o.is_cancelled_once_by_the_person();
    let after = log.text()[before..].to_string();
    assert!(!after.contains(CAN_START), "{after}");
    assert!(after.contains("are cancelled"), "{after}");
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
