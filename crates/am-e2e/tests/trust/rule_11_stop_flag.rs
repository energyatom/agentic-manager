//! Trust test, epic 4 story 4 (R6; AD-8, AD-18, AD-20 as amended
//! 2026-12-12, AD-24; RULE-11 kill switch; owner 2026-12-12: "a manual
//! start runs only that run and never clears the global stop; releasing
//! Stop everything needs its own explicit command"): the persisted global
//! stop flag, its release, and what the writer refuses while it holds.
//!
//! - `SetGlobalStop` (a person only) persists the flag and pauses every
//!   `active` schedule with reason stop (`paused:stop`); a schedule paused
//!   for another reason keeps it; audited `stop.set` as the person.
//! - The flag survives a restart (the store reopened).
//! - `ReleaseGlobalStop` is a person's alone: every engine, scheduler or
//!   other non-Human actor is refused and the flag stays; the release
//!   resumes no schedule, is audited `stop.released` naming the person and
//!   skips (and logs) each fire that fell due during the hold; a second
//!   release is refused (nothing holds).
//! - While the flag holds, only a person's start is written: a scheduled
//!   (or any non-manual) create or queue is refused, and a queued run that
//!   is not a person's does not start; a manual run is created.
//! - Resuming one schedule during the hold leaves the flag set and the
//!   others paused; the list shows it held until the release.
//! - The loop: a restart with the flag set starts nothing past a fire
//!   time; a schedule resumed during the hold does not fire (skipped,
//!   logged); after the release the held fire is not caught up and the
//!   schedule fires at its next time.
//!
//! The API these tests pin (tester, 2026-12-13; the plan's Code Map):
//!
//! ```text
//! am_store::PAUSED_STOP: &str = "paused:stop"
//! am_store::WriteCommand::SetGlobalStop { nonce: Option<String> }          // Human only
//! am_store::WriteCommand::ReleaseGlobalStop { skipped: Vec<am_store::HeldFire> } // Human only
//! am_store::HeldFire { trigger_id: String, scheduled_for: String, next_fire: String }
//! am_store::Reader::global_stop(&self) -> Result<Option<am_store::GlobalStop>, StoreError>
//! am_store::GlobalStop { set_at: String, set_by: String /* actor JSON */, nonce: Option<String>, paused: u32 }
//! am_engine::scheduler::release_stop(&Store, by: Actor, now: jiff::Timestamp) -> Result<usize /* fires skipped */, ScheduleError>
//! am_engine::scheduler::ScheduleEntry.held: Option<String>   // words, while the flag holds an active schedule
//! ```
//!
//! FakeClock and FakeDriver only. Written before the flag exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/schedule.rs"]
mod schedule;

use am_domain::Actor;
use am_store::{Reader, Store, WriteCommand};
use am_testkit::FakeClock;
use schedule::*;
use support::*;

fn assistant() -> Actor {
    Actor::Assistant {
        proposal: uuid::Uuid::nil(),
    }
}

/// Three synced schedules: two `active` (`wf`, `wf-b`) and one left
/// `paused:owner` (`wf-c`); their ids in that order.
async fn three_schedules(s: &Shared) -> (String, String, String) {
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![
        spec(WF, 0, TUESDAY_8),
        spec("wf-b", 0, TUESDAY_8),
        spec("wf-c", 0, TUESDAY_8),
    ]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    let a = entry(&s.db, WF, 0).id;
    let b = entry(&s.db, "wf-b", 0).id;
    let c = entry(&s.db, "wf-c", 0).id;
    resume_trigger(&s.store, &a, MONDAY);
    resume_trigger(&s.store, &b, MONDAY);
    (a, b, c)
}

fn state(db: &std::path::Path, id: &str) -> String {
    Reader::open(db)
        .unwrap()
        .trigger(id)
        .unwrap()
        .unwrap()
        .state
}

fn set_stop(store: &Store) {
    store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .expect("the owner sets Stop everything");
}

fn audit_len(db: &std::path::Path) -> usize {
    journal(db).audit.len()
}

/// The flag set by a person: every active schedule `paused:stop`, the
/// owner-paused one unchanged, one `stop.set` entry as the person; any
/// other actor is refused with nothing written.
#[tokio::test]
async fn only_a_person_sets_stop_and_it_pauses_every_active_schedule() {
    let s = shared();
    let (a, b, c) = three_schedules(&s).await;
    for actor in [scheduler(), engine(), assistant()] {
        let before = audit_len(&s.db);
        let refused = s
            .store
            .writer()
            .exec(actor.clone(), WriteCommand::SetGlobalStop { nonce: None });
        assert!(refused.is_err(), "{actor:?} cannot set the stop");
        assert_eq!(audit_len(&s.db), before, "nothing written");
        assert!(
            Reader::open(&s.db)
                .unwrap()
                .global_stop()
                .unwrap()
                .is_none()
        );
    }
    s.store
        .writer()
        .exec(
            owner(),
            WriteCommand::SetGlobalStop {
                nonce: Some("n-1".into()),
            },
        )
        .unwrap();
    let flag = Reader::open(&s.db)
        .unwrap()
        .global_stop()
        .unwrap()
        .expect("the flag is set");
    assert_eq!(flag.nonce.as_deref(), Some("n-1"));
    assert_eq!(flag.paused, 2);
    assert!(flag.set_by.contains("human"), "{}", flag.set_by);
    assert_eq!(state(&s.db, &a), am_store::PAUSED_STOP);
    assert_eq!(state(&s.db, &b), "paused:stop");
    assert_eq!(state(&s.db, &c), "paused:owner", "its own reason kept");
    let set = journal(&s.db).entries("stop.set");
    assert_eq!(set.len(), 1, "{set:?}");
    assert_eq!(set[0]["actor"]["kind"], "human", "{}", set[0]);
    assert_eq!(set[0]["args"]["paused_schedules"], 2, "{}", set[0]);
    // Every pause is audited with reason stop.
    let paused: Vec<_> = journal(&s.db)
        .entries("trigger.paused")
        .into_iter()
        .filter(|e| e["args"]["reason"] == "stop")
        .collect();
    assert_eq!(paused.len(), 2, "{paused:?}");
}

/// A restart: the store reopened keeps the flag and the paused schedules.
#[tokio::test]
async fn a_restart_with_the_flag_set_keeps_it_set() {
    let s = shared();
    let (a, _, _) = three_schedules(&s).await;
    set_stop(&s.store);
    let Shared { dir, db, store } = s;
    drop(store);
    let reopened = Store::open(&db).unwrap();
    assert!(
        reopened.reader().unwrap().global_stop().unwrap().is_some(),
        "the flag holds after a restart"
    );
    assert_eq!(state(&db, &a), "paused:stop");
    drop(dir);
}

/// Only a person's release clears the flag; it resumes no schedule, is
/// audited as the person, and a second release is refused.
#[tokio::test]
async fn only_a_person_releases_and_the_release_resumes_no_schedule() {
    let s = shared();
    let (a, b, _) = three_schedules(&s).await;
    set_stop(&s.store);
    let now: jiff::Timestamp = MONDAY.parse().unwrap();
    for actor in [scheduler(), engine(), assistant()] {
        let before = audit_len(&s.db);
        assert!(
            s.store
                .writer()
                .exec(
                    actor.clone(),
                    WriteCommand::ReleaseGlobalStop { skipped: vec![] }
                )
                .is_err(),
            "{actor:?} cannot release"
        );
        assert!(
            am_engine::scheduler::release_stop(&s.store, actor.clone(), now).is_err(),
            "{actor:?} cannot release through the engine"
        );
        assert_eq!(audit_len(&s.db), before, "nothing written");
        assert!(
            Reader::open(&s.db)
                .unwrap()
                .global_stop()
                .unwrap()
                .is_some()
        );
    }
    am_engine::scheduler::release_stop(&s.store, owner(), now).expect("the owner releases");
    assert!(
        Reader::open(&s.db)
            .unwrap()
            .global_stop()
            .unwrap()
            .is_none()
    );
    assert_eq!(state(&s.db, &a), "paused:stop", "no schedule resumed");
    assert_eq!(state(&s.db, &b), "paused:stop", "no schedule resumed");
    let released = journal(&s.db).entries("stop.released");
    assert_eq!(released.len(), 1, "{released:?}");
    assert_eq!(released[0]["actor"]["kind"], "human", "{}", released[0]);
    assert!(
        am_engine::scheduler::release_stop(&s.store, owner(), now).is_err(),
        "nothing holds now, so a release is refused"
    );
    assert_eq!(journal(&s.db).entries("stop.released").len(), 1);
}

/// While the flag holds, the writer writes only a person's start: a
/// scheduled or triggered create, and a non-manual queue, are refused; a
/// queued run that is not a person's does not start; a manual run is
/// created and the flag stays set.
#[tokio::test]
async fn while_the_flag_holds_only_a_persons_start_is_written() {
    let p = project();
    // Queued before the stop: one that is not a person's (a hand-off's
    // queued run names its delivery, so a scheduled one stands in here;
    // the CLI test drives a real hand-off).
    let queued = am_store::new_id();
    p.store
        .writer()
        .exec(
            engine(),
            WriteCommand::QueueRun {
                run_id: queued.clone(),
                workflow: "wf-q".into(),
                origin: "scheduled".into(),
            },
        )
        .unwrap();
    set_stop(&p.store);
    let create = |origin: &str, workflow: &str| WriteCommand::CreateRun {
        run_id: am_store::new_id(),
        workflow: workflow.into(),
        origin: origin.into(),
        steps: vec!["work".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: vec![],
        branches: vec![],
        hand_offs: vec![],
    };
    for origin in ["scheduled", "triggered", "catch-up", "handoff"] {
        let before = audit_len(&p.db);
        let refused = p.store.writer().exec(scheduler(), create(origin, "wf-s"));
        let words = refused.expect_err(origin).to_string();
        assert!(words.contains("Stop everything"), "{origin}: {words}");
        let queue = p.store.writer().exec(
            engine(),
            WriteCommand::QueueRun {
                run_id: am_store::new_id(),
                workflow: "wf-s".into(),
                origin: origin.into(),
            },
        );
        assert!(queue.is_err(), "{origin}: no queue either");
        assert_eq!(audit_len(&p.db), before, "{origin}: nothing written");
    }
    let start = p.store.writer().exec(
        engine(),
        WriteCommand::StartQueuedRun {
            run_id: queued.clone(),
            steps: vec!["work".into()],
            config_hash: None,
            accounts_sha256: None,
            destinations: vec![],
            hand_offs: vec![],
        },
    );
    assert!(
        start.is_err(),
        "a queued run that is not a person's stays queued"
    );
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .run(&queued)
            .unwrap()
            .unwrap()
            .status,
        "queued"
    );
    p.store
        .writer()
        .exec(engine(), create("manual", "wf-m"))
        .expect("a person's run is created in the hold");
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .global_stop()
            .unwrap()
            .is_some(),
        "a manual start never clears the flag"
    );
}

/// Resuming one schedule in the hold: the flag stays, the others stay
/// paused, and the list says it is held until the release.
#[tokio::test]
async fn resuming_one_schedule_in_the_hold_leaves_the_flag_and_shows_it_held() {
    let s = shared();
    let (a, b, _) = three_schedules(&s).await;
    set_stop(&s.store);
    resume_trigger(&s.store, &a, MONDAY);
    assert!(
        Reader::open(&s.db)
            .unwrap()
            .global_stop()
            .unwrap()
            .is_some()
    );
    assert_eq!(state(&s.db, &a), "active");
    assert_eq!(state(&s.db, &b), "paused:stop");
    let shown = entry(&s.db, WF, 0);
    let held = shown.held.expect("shown held");
    assert!(held.contains("agentic stop --release"), "{held}");
    assert!(
        entry(&s.db, "wf-b", 0).held.is_none(),
        "a paused one is not 'held'"
    );
    am_engine::scheduler::release_stop(&s.store, owner(), MONDAY.parse().unwrap()).unwrap();
    assert!(entry(&s.db, WF, 0).held.is_none());
}

/// `agentic stop` with no server, then `agentic serve` with the clock past
/// a fire time: the loop holds and starts nothing; a schedule resumed in
/// the hold is skipped (logged `stopped`) and never fired.
#[tokio::test]
async fn a_restart_with_the_flag_set_starts_nothing_past_a_fire_time() {
    let s = shared();
    let (a, _, _) = three_schedules(&s).await;
    set_stop(&s.store);
    let clock = FakeClock::at("2026-12-15T09:00:00Z");
    let config = Config::valid(vec![
        spec(WF, 0, TUESDAY_8),
        spec("wf-b", 0, TUESDAY_8),
        spec("wf-c", 0, TUESDAY_8),
    ]);
    let driver = FakeDriver::new(&s.db);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    assert!(l.held(), "the loop reads the flag at a restart");
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());

    resume_trigger(&s.store, &a, MONDAY);
    tick(&mut l).await;
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());
    assert!(runs_of(&s.db, WF).is_empty());
    let skipped: Vec<_> = skips(&s.db)
        .into_iter()
        .filter(|e| e["target"] == a.as_str())
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0]["args"]["reason"], "stopped");
}

/// A schedule resumed during the hold (no server running) whose fire fell
/// due: the release skips and logs that fire (not caught up) and moves its
/// next fire on; the loop then fires it at its next time, not before.
#[tokio::test]
async fn the_release_skips_the_held_fire_and_the_schedule_fires_at_its_next_time() {
    let s = shared();
    let (a, _, _) = three_schedules(&s).await;
    set_stop(&s.store);
    resume_trigger(&s.store, &a, MONDAY);
    assert_eq!(
        entry(&s.db, WF, 0).next_fire.as_deref(),
        Some(FIRST_FIRE),
        "due on Tuesday"
    );
    let skipped = am_engine::scheduler::release_stop(
        &s.store,
        owner(),
        "2026-12-15T09:00:00Z".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(skipped, 1);
    let logged: Vec<_> = skips(&s.db)
        .into_iter()
        .filter(|e| e["target"] == a.as_str())
        .collect();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0]["args"]["reason"], "stopped");
    assert_eq!(logged[0]["args"]["scheduled_for"], FIRST_FIRE);
    assert_eq!(entry(&s.db, WF, 0).next_fire.as_deref(), Some(SECOND_FIRE));

    let clock = FakeClock::at("2026-12-15T09:00:01Z");
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    assert!(!l.held());
    assert!(
        driver.calls().is_empty(),
        "not caught up: {:?}",
        driver.calls()
    );
    clock.set("2026-12-22T08:00:00Z");
    tick(&mut l).await;
    driver.settle();
    assert_eq!(driver.calls(), vec![format!("start:{WF}")]);
}
