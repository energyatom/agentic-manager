//! Epic 4 story 1, trigger identity (ticket verify (2); plan matrix row
//! "Edit / remove / invalid"; AD-18): a trigger is its workflow id and its
//! index in that workflow's `triggers:` list. A new one starts
//! `paused:owner`; an edited cron or catch-up updates its row in place,
//! keeping its state and recomputing its next fire; a removed one's row is
//! removed; a cron that cannot be computed, or no valid config at all,
//! leaves the row `paused:invalid-config`, never fired, and it stays paused
//! when the config is valid again until the person resumes it. am-app's
//! config source reads the project's workflows into the loop's specs (the
//! company timezone unless the trigger names one).
//!
//! API pinned in `support/schedule.rs`, plus
//! `am_app::schedules::schedule_config(root: &Path) -> ScheduleConfig`.
//! FakeClock only. Written before the loop exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

use std::collections::BTreeSet;

use am_engine::scheduler::{CatchUp, ScheduleConfig, ScheduleSpec};
use am_store::Reader;
use am_testkit::FakeClock;
use schedule::*;
use support::*;

const OTHER: &str = "wf-other";

/// Rows are keyed by workflow and index: three triggers in two workflows
/// make three rows, each `paused:owner`, and a second sync makes none more
/// and keeps every id.
#[tokio::test]
async fn rows_are_keyed_by_workflow_and_trigger_index() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![
        spec(WF, 0, TUESDAY_8),
        spec(WF, 1, "0 9 * * 3"),
        spec(OTHER, 0, TUESDAY_8),
    ]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    let first = schedule_entries(&s.db);
    let keys: Vec<(String, u32)> = first
        .iter()
        .map(|e| (e.workflow.clone(), e.index))
        .collect();
    let want: Vec<(String, u32)> = vec![
        (WF.to_string(), 0),
        (WF.to_string(), 1),
        (OTHER.to_string(), 0),
    ];
    assert_eq!(keys, want, "by workflow, then index");
    assert!(
        first.iter().all(|e| e.state == "paused:owner"),
        "{first:#?}"
    );
    let ids: BTreeSet<String> = first.iter().map(|e| e.id.clone()).collect();
    assert_eq!(ids.len(), 3);

    tick(&mut l).await;
    let again: BTreeSet<String> = schedule_entries(&s.db).into_iter().map(|e| e.id).collect();
    assert_eq!(again, ids, "no row added, every id kept");
}

/// An edited cron updates the row in place: the same id, the new cron, the
/// state kept (active stays active, paused stays paused) and the next fire
/// recomputed; an edited catch-up policy changes the row and its words.
#[tokio::test]
async fn an_edited_cron_or_catch_up_updates_its_row_in_place_and_keeps_its_state() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8), spec(WF, 1, TUESDAY_8)]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    let (a, b) = (entry(&s.db, WF, 0), entry(&s.db, WF, 1));
    resume_trigger(&s.store, &a.id, MONDAY);

    config.set_valid(vec![spec(WF, 0, "0 9 * * 3"), spec(WF, 1, "30 7 * * *")]);
    tick(&mut l).await;

    let a2 = entry(&s.db, WF, 0);
    assert_eq!(a2.id, a.id);
    assert_eq!(a2.cron, "0 9 * * 3");
    assert_eq!(a2.state, "active");
    assert_eq!(a2.next_fire.as_deref(), Some("2026-12-16T09:00:00.000Z"));
    let b2 = entry(&s.db, WF, 1);
    assert_eq!(b2.id, b.id);
    assert_eq!(b2.state, "paused:owner");
    assert_eq!(b2.next_fire.as_deref(), Some("2026-12-15T07:30:00.000Z"));

    config.set_valid(vec![
        ScheduleSpec {
            catch_up: CatchUp::Skip,
            ..spec(WF, 0, "0 9 * * 3")
        },
        spec(WF, 1, "30 7 * * *"),
    ]);
    tick(&mut l).await;
    let a3 = entry(&s.db, WF, 0);
    assert_eq!(a3.id, a.id);
    assert_eq!(a3.catch_up, CatchUp::Skip);
    assert_eq!(
        a3.words,
        "Every Wednesday at 09:00 · if the Mac was asleep, skip what was missed"
    );
    assert_eq!(a3.state, "active");
    let row = Reader::open(&s.db)
        .unwrap()
        .trigger(&a.id)
        .unwrap()
        .unwrap();
    assert_eq!(row.catch_up, "skip");
}

/// A trigger index no longer in a loaded workflow, and a workflow no
/// longer in the config, have their rows removed.
#[tokio::test]
async fn a_removed_trigger_or_workflow_removes_its_row() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![
        spec(WF, 0, TUESDAY_8),
        spec(WF, 1, "0 9 * * 3"),
        spec(OTHER, 0, TUESDAY_8),
    ]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    let (kept, gone, other) = (
        entry(&s.db, WF, 0).id,
        entry(&s.db, WF, 1).id,
        entry(&s.db, OTHER, 0).id,
    );

    config.set_valid(vec![spec(WF, 0, TUESDAY_8)]);
    tick(&mut l).await;

    let left: Vec<String> = schedule_entries(&s.db).into_iter().map(|e| e.id).collect();
    assert_eq!(left, vec![kept]);
    let r = Reader::open(&s.db).unwrap();
    assert!(r.trigger(&gone).unwrap().is_none());
    assert!(r.trigger(&other).unwrap().is_none());
}

/// A cron that cannot be computed leaves an active row
/// `paused:invalid-config`; it never fires as time passes; a valid cron
/// again leaves it paused (no auto-resume); the person's resume makes it
/// fire at its next time.
#[tokio::test]
async fn an_unparsable_cron_pauses_its_row_invalid_config_and_only_a_person_resumes_it() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    resume_trigger(&s.store, &id, MONDAY);

    config.set_valid(vec![spec(WF, 0, "61 * * * *")]);
    tick(&mut l).await;
    let e = entry(&s.db, WF, 0);
    assert_eq!(e.id, id);
    assert_eq!(e.state, "paused:invalid-config");
    for at in ["2026-12-15T08:00:00Z", "2026-12-22T08:00:00Z"] {
        clock.set(at);
        tick(&mut l).await;
    }
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());

    config.set_valid(vec![spec(WF, 0, TUESDAY_8)]);
    tick(&mut l).await;
    assert_eq!(entry(&s.db, WF, 0).state, "paused:invalid-config");
    assert!(driver.calls().is_empty());

    resume_trigger(&s.store, &id, "2026-12-22T08:00:00Z");
    clock.set("2026-12-29T08:00:00Z");
    tick(&mut l).await;
    driver.settle();
    assert_eq!(entry(&s.db, WF, 0).state, "active");
    assert_eq!(runs_of(&s.db, WF).len(), 1, "it fires after the resume");
}

/// No valid config at all (a workflow file that does not load): every row
/// `paused:invalid-config`, none removed, none fired.
#[tokio::test]
async fn no_valid_config_pauses_every_row_invalid_config_and_removes_none() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8), spec(OTHER, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(never()));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    let ids: Vec<String> = schedule_entries(&s.db).into_iter().map(|e| e.id).collect();
    resume_trigger(&s.store, &ids[0], MONDAY);

    config.set(invalid("workflows/wf.yaml", "the file does not parse"));
    tick(&mut l).await;
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;

    let after = schedule_entries(&s.db);
    assert_eq!(after.iter().map(|e| e.id.clone()).collect::<Vec<_>>(), ids);
    assert!(
        after.iter().all(|e| e.state == "paused:invalid-config"),
        "{after:#?}"
    );
    assert!(driver.calls().is_empty());
}

/// am-app's config source: the fixture's one trigger in the company
/// timezone (UTC); a second trigger naming its own timezone and `all`;
/// the company timezone changed; a workflow that no longer loads gives no
/// valid config.
#[test]
fn the_project_config_gives_the_loop_its_schedules() {
    let cli = cli();
    let root = cli.copy_of("scheduled");
    let want = |specs: Vec<ScheduleSpec>| ScheduleConfig::Valid(specs);
    assert_eq!(
        am_app::schedules::schedule_config(&root),
        want(vec![spec("hello", 0, TUESDAY_8)])
    );

    let wf = root.join("workflows/hello.yaml");
    let text = std::fs::read_to_string(&wf).unwrap();
    let two = text.replace(
        "steps:",
        "  - schedule:\n      cron: \"30 9 * * 1-5\"\n      timezone: Asia/Kolkata\n      catch_up: all\nsteps:",
    );
    std::fs::write(&wf, &two).unwrap();
    let company = root.join("company.yaml");
    let c = std::fs::read_to_string(&company).unwrap();
    std::fs::write(
        &company,
        c.replace("timezone: UTC", "timezone: Europe/Berlin"),
    )
    .unwrap();
    assert_eq!(
        am_app::schedules::schedule_config(&root),
        want(vec![
            ScheduleSpec {
                timezone: "Europe/Berlin".into(),
                ..spec("hello", 0, TUESDAY_8)
            },
            ScheduleSpec {
                timezone: "Asia/Kolkata".into(),
                catch_up: CatchUp::All,
                ..spec("hello", 1, "30 9 * * 1-5")
            },
        ])
    );

    std::fs::write(&wf, two.replace("seat: alpha", "seat: nobody-here")).unwrap();
    // Q8 addendum: `Invalid` carries the loader's problems, file by file.
    match am_app::schedules::schedule_config(&root) {
        ScheduleConfig::Invalid(problems) => assert!(
            problems
                .iter()
                .any(|p| p.file == "workflows/hello.yaml" && p.message.contains("nobody-here")),
            "{problems:#?}"
        ),
        other => panic!("a broken workflow gives Invalid: {other:?}"),
    }
}

/// Story 12.26 (DR-529): a Source's schedule is trigger 0 of `source:<id>`,
/// in the company's timezone unless it names one; a Source without one has
/// none.
#[test]
fn the_project_config_gives_the_loop_its_sources_schedules() {
    let cli = cli();
    let root = cli.copy_of("web-pages");
    let add = |source: &str, more: &str| {
        let file = root.join(format!("sources/{source}.yaml"));
        let text = std::fs::read_to_string(&file).unwrap();
        let cron = "trigger:\n  schedule:\n    cron: \"0 8 * * 2\"\n";
        std::fs::write(&file, format!("{text}{cron}{more}")).unwrap();
    };
    add("listing", "");
    add("whole", "    timezone: Asia/Kolkata\n    catch_up: skip\n");
    assert_eq!(
        am_app::schedules::schedule_config(&root),
        ScheduleConfig::Valid(vec![
            spec("source:listing", 0, TUESDAY_8),
            ScheduleSpec {
                timezone: "Asia/Kolkata".into(),
                catch_up: CatchUp::Skip,
                ..spec("source:whole", 0, TUESDAY_8)
            },
        ])
    );
}
